//! Our own copy and move engine (instead of the Windows window): progress with speed and time, pause, cancel, the
//! “File already exists” dialog. It runs in the thread of the queue `jobs.rs`; the main window reads `current()` and
//! shows the progress and the questions. Files — `CopyFileExW` (keeps attributes and times, reports progress);
//! moving within a volume is an instant rename. Speed-ups (0.46.16): big files (from 256 MB) — without the Windows
//! cache (`COPY_FILE_NO_BUFFERING`), between SSDs and network folders — several files at once (`Pool`,
//! `win::copy_threads_auto`). Questions about conflicts stay in the queue thread: it decides where to put a file,
//! and the pool threads copy. Errors (0.46.16): for a file that was not copied there is a question “Retry / Skip /
//! Skip all like this / Cancel” (`Failure`, one at a time — `ask_lock`; “Retry” also repeats the files of other
//! threads that failed meanwhile); before the start — a check of the free space; skipped files go to the summary
//! (`take_summary`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::jobs::Undo;
use crate::win::wide;

/// What to do with a file that already exists.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer {
    Replace,
    Skip,
    /// The new copy gets the name “name (2).ext”.
    RenameNew,
    /// Replace only if the new file is newer.
    KeepNewer,
    /// The new copy gets the name from `Progress::rename_to` (renaming by hand).
    RenameTo,
    Cancel,
}

/// What to do with a file that could not be copied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OnError {
    Retry,
    Skip,
    /// Skip all files with the same reason (error code).
    SkipAll,
    Cancel,
}

/// The “could not copy” question (`space` — before the start: not enough space).
#[derive(Clone)]
pub struct Failure {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub msg: String,
    pub code: i32,
    pub space: bool,
}

/// Summary of an operation with skipped files: (from, to, reason) and other errors.
pub struct Summary {
    pub mv: bool,
    pub failed: Vec<(PathBuf, PathBuf, String)>,
    pub other: Vec<String>,
}

static SUMMARY: Mutex<Option<Summary>> = Mutex::new(None);

/// Summary of the last operation if something was skipped (taken once — for the summary window).
pub fn take_summary() -> Option<Summary> {
    SUMMARY.lock().unwrap().take()
}

/// A question about a name conflict.
#[derive(Clone)]
pub struct Conflict {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub src_size: u64,
    pub dst_size: u64,
    pub src_time: Option<SystemTime>,
    pub dst_time: Option<SystemTime>,
}

/// What the operation does.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Copy,
    Move,
    /// Files are written over and deleted (`erase`).
    Erase,
    /// The free space of a drive is written over.
    Wipe,
}

pub struct Progress {
    pub kind: Kind,
    pub mv: bool,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub files_total: AtomicU64,
    pub files_done: AtomicU64,
    pub paused: AtomicBool,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    /// Files being copied now (several with several threads).
    pub active: Mutex<Vec<String>>,
    /// How many threads are copying (1 — file by file).
    pub threads: AtomicU64,
    /// From where and to where (for the progress window).
    pub from: String,
    pub to: String,
    started: Instant,
    /// Time spent paused or waiting for an answer (not counted in the speed).
    idle_ms: AtomicU64,
    /// Mark (ms from the start) of the last pause accounting: several paused threads count the time once.
    idle_mark: AtomicU64,
    /// The last speed outside a pause (the bits of an f64): while paused the idle time is added in jumps, and the
    /// speed would “creep”.
    last_speed: AtomicU64,
    pub conflict: Mutex<Option<Conflict>>,
    answer: Mutex<Option<(Answer, bool)>>,
    cv: Condvar,
    /// The own name for `Answer::RenameTo`.
    pub rename_to: Mutex<Option<String>>,
    /// The question about an error and the answer to it (a `Condvar` of its own: one condition variable — one
    /// mutex).
    pub failure: Mutex<Option<Failure>>,
    err_answer: Mutex<Option<OnError>>,
    err_cv: Condvar,
    /// One question about an error at a time (the pool threads wait their turn).
    ask_lock: Mutex<()>,
    /// Counter of answers and the last answer: a thread that failed while another was being asked about repeats
    /// without a question.
    err_gen: AtomicU64,
    last_err: AtomicU8,
    /// Error codes that were decided to be skipped (“Skip all like this”).
    skip_codes: Mutex<Vec<i32>>,
    /// Skipped files: (from, to, reason).
    pub failed: Mutex<Vec<(PathBuf, PathBuf, String)>>,
}

static CURRENT: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
/// “Settings → Copying”: the default answer to a conflict (0 — ask) and removing “read-only”.
static CONFLICT: AtomicU8 = AtomicU8::new(0);
static CLEAR_RO: AtomicBool = AtomicBool::new(false);
/// Big files without the Windows cache.
static UNBUFFERED: AtomicBool = AtomicBool::new(true);
/// How many files to copy at once: 0 — depending on the drives, 1 — one by one, 2…8.
static THREADS: AtomicU8 = AtomicU8::new(0);
/// Threshold for copying without the cache.
const BIG: u64 = 256 << 20;

pub fn set_prefs(conflict: u8, clear_ro: bool, unbuffered: bool, threads: u8) {
    CONFLICT.store(conflict, Ordering::Relaxed);
    CLEAR_RO.store(clear_ro, Ordering::Relaxed);
    UNBUFFERED.store(unbuffered, Ordering::Relaxed);
    THREADS.store(threads, Ordering::Relaxed);
}

fn default_answer() -> Option<Answer> {
    match CONFLICT.load(Ordering::Relaxed) {
        1 => Some(Answer::Replace),
        2 => Some(Answer::Skip),
        3 => Some(Answer::RenameNew),
        4 => Some(Answer::KeepNewer),
        _ => None,
    }
}
static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// The context for repainting the window from the copy thread.
pub fn set_ctx(ctx: eframe::egui::Context) {
    let _ = CTX.set(ctx);
}

pub fn repaint() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// The current operation (for the status bar and the dialog). Tests that call `run` cannot go in parallel: there is
/// one `CURRENT` per process.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn current() -> Option<Arc<Progress>> {
    CURRENT.lock().unwrap().clone()
}

impl Progress {
    /// Start an operation: it is the current one until `end`.
    pub fn begin(kind: Kind, from: String, to: String) -> Arc<Progress> {
        let p = Arc::new(Progress {
            kind,
            mv: kind == Kind::Move,
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            current: Mutex::new(crate::i18n::t("підрахунок…").into()),
            active: Mutex::new(Vec::new()),
            threads: AtomicU64::new(1),
            from,
            to,
            started: Instant::now(),
            idle_ms: AtomicU64::new(0),
            idle_mark: AtomicU64::new(0),
            last_speed: AtomicU64::new(0),
            conflict: Mutex::new(None),
            answer: Mutex::new(None),
            rename_to: Mutex::new(None),
            cv: Condvar::new(),
            failure: Mutex::new(None),
            err_answer: Mutex::new(None),
            err_cv: Condvar::new(),
            ask_lock: Mutex::new(()),
            err_gen: AtomicU64::new(0),
            last_err: AtomicU8::new(0),
            skip_codes: Mutex::new(Vec::new()),
            failed: Mutex::new(Vec::new()),
        });
        *CURRENT.lock().unwrap() = Some(p.clone());
        repaint();
        p
    }

    /// The operation is over.
    pub fn end(&self) {
        *CURRENT.lock().unwrap() = None;
        repaint();
    }

    /// Name of the operation for the progress window.
    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::Copy => crate::i18n::t("Копіювання"),
            Kind::Move => crate::i18n::t("Переміщення"),
            Kind::Erase => crate::i18n::t("Стирання"),
            Kind::Wipe => crate::i18n::t("Стирання вільного місця"),
        }
    }

    /// Answer a question about a conflict (`all` — for all the next ones). The answer “rename the new one to …” with
    /// an own name.
    pub fn answer_rename(&self, name: String) {
        *self.rename_to.lock().unwrap() = Some(name);
        self.answer(Answer::RenameTo, false);
    }

    /// Answer a question about an error.
    pub fn answer_error(&self, a: OnError) {
        *self.err_answer.lock().unwrap() = Some(a);
        *self.failure.lock().unwrap() = None;
        self.err_cv.notify_all();
    }

    pub fn answer(&self, a: Answer, all: bool) {
        *self.answer.lock().unwrap() = Some((a, all));
        *self.conflict.lock().unwrap() = None;
        self.cv.notify_all();
    }

    /// Bytes per second (without pauses). The copying stands still: a pause or the question “file already exists”.
    pub fn waiting(&self) -> bool {
        self.paused.load(Ordering::Relaxed) || self.conflict.lock().unwrap().is_some() || self.failure.lock().unwrap().is_some()
    }

    pub fn speed(&self) -> f64 {
        if self.waiting() {
            let v = f64::from_bits(self.last_speed.load(Ordering::Relaxed));
            if v > 0.0 {
                return v;
            }
        }
        let active = self.started.elapsed().as_millis() as u64 - self.idle_ms.load(Ordering::Relaxed).min(self.started.elapsed().as_millis() as u64);
        if active < 300 {
            return 0.0;
        }
        let v = self.done.load(Ordering::Relaxed) as f64 / (active as f64 / 1000.0);
        if !self.waiting() {
            self.last_speed.store(v.to_bits(), Ordering::Relaxed);
        }
        v
    }

    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            0.0
        } else {
            (self.done.load(Ordering::Relaxed) as f64 / t as f64) as f32
        }
    }

    /// Seconds left (an estimate).
    pub fn eta(&self) -> Option<u64> {
        let s = self.speed();
        (s > 1.0).then(|| ((self.total.load(Ordering::Relaxed).saturating_sub(self.done.load(Ordering::Relaxed))) as f64 / s) as u64)
    }

    pub fn wait_if_paused(&self) {
        while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            // every thread adds only the time since the previous mark of any thread
            let now = self.started.elapsed().as_millis() as u64;
            let prev = self.idle_mark.swap(now, Ordering::Relaxed);
            self.idle_ms.fetch_add(now.saturating_sub(prev).min(150), Ordering::Relaxed);
        }
    }
}

struct Run {
    p: Arc<Progress>,
    /// The “for all” decision.
    all: Option<Answer>,
    errors: Vec<String>,
    /// The copy threads (None — copy here, file by file).
    pool: Option<Pool>,
    /// The “something failed” mark for the current top-level item (the pool sets it later).
    top_fail: Arc<AtomicBool>,
    /// Source folders of a move: removed at the end, when the pool finishes copying (empty ones — `remove_dir`).
    rm_dirs: Vec<PathBuf>,
    /// What stands in the target now: the topmost new items and the replaced files (for the undo).
    items: Vec<Item>,
    /// Files to be put in place of existing ones: after all the others, when the old ones are in the Recycle Bin.
    replace: Vec<Task>,
}

/// One thing the copy has put into the target.
struct Item {
    dst: PathBuf,
    src: PathBuf,
    /// It stands in place of an older file.
    replaced: bool,
    fail: Arc<AtomicBool>,
}

/// A file for a pool thread.
struct Task {
    src: PathBuf,
    dst: PathBuf,
    mv: bool,
    /// It takes the place of an older file that goes into the Recycle Bin first.
    keep: bool,
    fail: Arc<AtomicBool>,
}

struct Pool {
    tx: Option<std::sync::mpsc::Sender<Task>>,
    hs: Vec<std::thread::JoinHandle<()>>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl Pool {
    fn new(p: &Arc<Progress>, n: usize) -> Pool {
        let (tx, rx) = std::sync::mpsc::channel::<Task>();
        let rx = Arc::new(Mutex::new(rx));
        let errors: Arc<Mutex<Vec<String>>> = Arc::default();
        let hs = (0..n)
            .map(|i| {
                let (rx, p, errors) = (rx.clone(), p.clone(), errors.clone());
                std::thread::Builder::new()
                    .name(format!("copy-{i}"))
                    .spawn(move || loop {
                        let t = match rx.lock().unwrap().recv() {
                            Ok(t) => t,
                            Err(_) => break,
                        };
                        if p.cancel.load(Ordering::Relaxed) {
                            t.fail.store(true, Ordering::Relaxed);
                            continue;
                        }
                        match copy_one(&p, &t.src, &t.dst, t.keep) {
                            None => {
                                if t.mv {
                                    let _ = std::fs::remove_file(&t.src);
                                }
                            }
                            Some(e) => {
                                t.fail.store(true, Ordering::Relaxed);
                                if !e.is_empty() {
                                    errors.lock().unwrap().push(e);
                                }
                            }
                        }
                    })
                    .expect("thread")
            })
            .collect();
        Pool { tx: Some(tx), hs, errors }
    }

    /// Wait for all files; errors of the threads.
    fn finish(mut self) -> Vec<String> {
        drop(self.tx.take());
        for h in self.hs.drain(..) {
            let _ = h.join();
        }
        std::mem::take(&mut *self.errors.lock().unwrap())
    }
}

/// Ask what to do about an error and wait for the answer (or a cancel).
fn ask_error(p: &Arc<Progress>, f: Failure) -> OnError {
    if !f.space && p.skip_codes.lock().unwrap().contains(&f.code) {
        return OnError::Skip;
    }
    let code = f.code;
    *p.err_answer.lock().unwrap() = None;
    *p.failure.lock().unwrap() = Some(f);
    repaint();
    let t = Instant::now();
    let mut g = p.err_answer.lock().unwrap();
    while g.is_none() && !p.cancel.load(Ordering::Relaxed) {
        g = p.err_cv.wait_timeout(g, Duration::from_millis(200)).unwrap().0;
    }
    p.idle_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
    let a = g.take().unwrap_or(OnError::Cancel);
    drop(g);
    *p.failure.lock().unwrap() = None;
    match a {
        OnError::SkipAll => p.skip_codes.lock().unwrap().push(code),
        OnError::Cancel => p.cancel.store(true, Ordering::Relaxed),
        _ => {}
    }
    p.last_err.store(a as u8, Ordering::Relaxed);
    p.err_gen.fetch_add(1, Ordering::Relaxed);
    a
}

impl Run {
    fn ask(&mut self, src: &Path, dst: &Path) -> Answer {
        if let Some(a) = self.all {
            return a;
        }
        let ms = |p: &Path| std::fs::metadata(p).ok();
        let (sm, dm) = (ms(src), ms(dst));
        *self.p.conflict.lock().unwrap() = Some(Conflict {
            src: src.to_path_buf(),
            dst: dst.to_path_buf(),
            src_size: sm.as_ref().map_or(0, |m| m.len()),
            dst_size: dm.as_ref().map_or(0, |m| m.len()),
            src_time: sm.and_then(|m| m.modified().ok()),
            dst_time: dm.and_then(|m| m.modified().ok()),
        });
        repaint();
        let t = Instant::now();
        let mut g = self.p.answer.lock().unwrap();
        while g.is_none() && !self.p.cancel.load(Ordering::Relaxed) {
            g = self.p.cv.wait_timeout(g, Duration::from_millis(200)).unwrap().0;
        }
        self.p.idle_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        let (a, all) = g.take().unwrap_or((Answer::Cancel, false));
        if all && a != Answer::RenameTo {
            self.all = Some(a);
        }
        if a == Answer::Cancel {
            self.p.cancel.store(true, Ordering::Relaxed);
        }
        a
    }
}

/// A free name: “name (2).ext”, “name (3).ext”…
pub fn unique_name(p: &Path) -> PathBuf {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new(""));
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| !c.exists()).unwrap()
}

fn scan(p: &Path, files: &mut u64, bytes: &mut u64) {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    scan(&e.path(), files, bytes);
                }
            }
        }
        Ok(m) => {
            *files += 1;
            *bytes += m.len();
        }
        Err(_) => {}
    }
}

struct Cb {
    p: Arc<Progress>,
    /// How many bytes of this file are already counted in `done`.
    last: AtomicU64,
}

unsafe extern "system" fn progress_cb(
    _total: i64,
    transferred: i64,
    _ss: i64,
    _st: i64,
    _n: u32,
    _reason: u32,
    _h1: windows_sys::Win32::Foundation::HANDLE,
    _h2: windows_sys::Win32::Foundation::HANDLE,
    data: *const core::ffi::c_void,
) -> u32 {
    let cb = &*(data as *const Cb);
    if cfg!(debug_assertions) && std::env::var_os("TEKA_COPY_SLOW").is_some() {
        std::thread::sleep(Duration::from_millis(25)); // check of the progress window: artificially slow copying
    }
    let t = transferred as u64;
    let prev = cb.last.swap(t, Ordering::Relaxed);
    cb.p.done.fetch_add(t.saturating_sub(prev), Ordering::Relaxed);
    cb.p.wait_if_paused();
    if cb.p.cancel.load(Ordering::Relaxed) {
        1 // PROGRESS_CANCEL
    } else {
        0 // PROGRESS_CONTINUE
    }
}

/// Copy one file (in any thread). None — done; Some("") — cancelled; otherwise the error text.
fn copy_one(p: &Arc<Progress>, src: &Path, dst: &Path, keep: bool) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::CopyFileExW;
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    *p.current.lock().unwrap() = name.clone();
    p.active.lock().unwrap().push(name.clone());
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let attempt = |flags: u32| -> (bool, std::io::Error, u64) {
        let cb = Cb { p: p.clone(), last: AtomicU64::new(0) };
        let ok = unsafe { CopyFileExW(wide(src).as_ptr(), wide(dst).as_ptr(), Some(progress_cb), &cb as *const Cb as *const _, std::ptr::null_mut(), flags) } != 0;
        (ok, std::io::Error::last_os_error(), cb.last.load(Ordering::Relaxed))
    };
    // big files — without the Windows cache (COPY_FILE_NO_BUFFERING): they do not push everything else out of memory
    // and go more evenly
    let big = UNBUFFERED.load(Ordering::Relaxed) && size >= BIG;
    let undo = |counted: u64| {
        p.done.fetch_sub(counted.min(p.done.load(Ordering::Relaxed)), Ordering::Relaxed);
    };
    let (ok, err, counted) = loop {
        // before every attempt: a file that was in use may be free by now, and “Retry” wrote over it past the bin
        if keep && dst.is_file() {
            let _ = to_bin(&[dst.to_path_buf()]);
        }
        let (mut ok, mut err, mut counted) = attempt(if big { 0x1000 } else { 0 });
        if !ok && big && !p.cancel.load(Ordering::Relaxed) {
            // some file systems and network folders cannot do without the cache — once more in the ordinary way
            undo(counted);
            (ok, err, counted) = attempt(0);
        }
        if ok || p.cancel.load(Ordering::Relaxed) {
            break (ok, err, counted);
        }
        // failed: ask (one question at a time); if meanwhile another error was answered with “Retry” (e.g. space was
        // freed), repeat this file too without a new question
        let code = err.raw_os_error().unwrap_or(0);
        let g0 = p.err_gen.load(Ordering::Relaxed);
        let a = {
            let _one = p.ask_lock.lock().unwrap_or_else(|e| e.into_inner());
            if p.err_gen.load(Ordering::Relaxed) != g0 && p.last_err.load(Ordering::Relaxed) == OnError::Retry as u8 {
                OnError::Retry
            } else {
                ask_error(p, Failure { src: src.to_path_buf(), dst: dst.to_path_buf(), msg: crate::model::io_err(&err), code, space: false })
            }
        };
        if a == OnError::Retry {
            undo(counted);
            continue;
        }
        break (ok, err, counted);
    };
    p.done.fetch_add(size.saturating_sub(counted), Ordering::Relaxed);
    p.files_done.fetch_add(1, Ordering::Relaxed);
    {
        let mut a = p.active.lock().unwrap();
        if let Some(i) = a.iter().position(|n| *n == name) {
            a.remove(i);
        }
    }
    if ok && CLEAR_RO.load(Ordering::Relaxed) {
        if let Ok(m) = std::fs::metadata(dst) {
            let mut pm = m.permissions();
            if pm.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                pm.set_readonly(false);
                let _ = std::fs::set_permissions(dst, pm);
            }
        }
    }
    repaint();
    if ok {
        None
    } else if p.cancel.load(Ordering::Relaxed) {
        Some(String::new())
    } else {
        p.failed.lock().unwrap().push((src.to_path_buf(), dst.to_path_buf(), crate::model::io_err(&err)));
        Some(crate::tr!("«{}»: {}", src.display(), crate::model::io_err(&err)))
    }
}

/// A file: into the pool (if there is one) or right here. When moving, the source is deleted after a successful
/// copy.
fn send(run: &mut Run, task: Task) -> bool {
    if let Some(tx) = run.pool.as_ref().and_then(|p| p.tx.as_ref()) {
        let _ = tx.send(task);
        return true;
    }
    match copy_one(&run.p, &task.src, &task.dst, task.keep) {
        None => {
            if task.mv {
                let _ = std::fs::remove_file(&task.src);
            }
            true
        }
        Some(e) => {
            task.fail.store(true, Ordering::Relaxed);
            if !e.is_empty() {
                run.errors.push(e);
            }
            false
        }
    }
}

/// Remember what has been put into the target; everything inside of a new folder belongs to that folder.
fn note(run: &mut Run, src: &Path, dst: &Path, replaced: bool, fail: &Arc<AtomicBool>) {
    run.items.push(Item { dst: dst.to_path_buf(), src: src.to_path_buf(), replaced, fail: fail.clone() });
}

/// A file in its place: a new one at once, one in place of another later (`replace_all`).
fn copy_file(run: &mut Run, src: &Path, dst: &Path, mv: bool, inside: bool) -> bool {
    let old = std::fs::metadata(dst).is_ok_and(|m| m.is_file());
    let fail = if inside { run.top_fail.clone() } else { Arc::default() };
    let task = Task { src: src.to_path_buf(), dst: dst.to_path_buf(), mv, keep: false, fail: fail.clone() };
    // two files of the same name in one copy: the first one is ours, there is nothing to keep
    let ours = run.items.iter().any(|i| i.dst == dst);
    if !inside && !ours {
        note(run, src, dst, old, &fail);
    }
    if old {
        run.replace.push(task);
        return true;
    }
    send(run, task)
}

/// `cargo test` must not fill the real Recycle Bin: there it is a drive without one.
fn to_bin(v: &[PathBuf]) -> Result<(), String> {
    if cfg!(test) { Err(String::new()) } else { crate::win::recycle_only(v) }
}

/// The files that take the place of others. The old ones go into the Recycle Bin first, all at once: until 0.56.2 they were
/// written over, and neither Ctrl+Z nor the bin could bring them back. Returns the old files that are in the bin (as they are
/// called there) and since when.
fn replace_all(run: &mut Run, threads: usize) -> (Vec<PathBuf>, SystemTime) {
    let mut since = SystemTime::now() - Duration::from_secs(2);
    let tasks = std::mem::take(&mut run.replace);
    if tasks.is_empty() || run.p.cancel.load(Ordering::Relaxed) {
        tasks.iter().for_each(|t| t.fail.store(true, Ordering::Relaxed));
        return (Vec::new(), since);
    }
    let old: Vec<PathBuf> = run.items.iter().filter(|i| i.replaced).map(|i| i.dst.clone()).collect();
    let same = |a: &Path, b: &Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    // the same place emptied a moment ago: that entry of the bin is not ours
    if let Some(t) = crate::recycle::deleted_since(since).iter().filter(|i| old.iter().any(|o| same(o, &i.orig))).filter_map(|i| i.deleted).max() {
        since = t + Duration::from_millis(1);
    }
    // both versions need room; on a full drive the new one is written over the old one, as before
    let need: u64 = tasks.iter().filter(|t| !(t.mv && same_volume(&t.src, &t.dst))).filter_map(|t| std::fs::metadata(&t.src).ok()).map(|m| m.len()).sum();
    let room = tasks.first().and_then(|t| t.dst.parent()).and_then(crate::win::free_bytes).is_none_or(|free| need < free);
    if room {
        // together too much for the bin, or one of them is in use: then each by itself, below and in `copy_one`
        let _ = to_bin(&old);
    }
    if threads > 1 && tasks.len() > 1 {
        run.pool = Some(Pool::new(&run.p, threads));
    }
    for mut t in tasks {
        t.keep = room && run.items.iter().any(|i| i.replaced && i.dst == t.dst);
        let near = t.mv && same_volume(&t.src, &t.dst);
        if near && t.keep && t.dst.exists() {
            let _ = to_bin(std::slice::from_ref(&t.dst));
        }
        if near && !t.dst.exists() && crate::win::rename_new(&t.src, &t.dst).is_ok() {
            continue;
        }
        send(run, t);
    }
    if let Some(pool) = run.pool.take() {
        run.errors.extend(pool.finish());
    }
    // no new file after all (an error, a cancel): the old one comes back
    let binned = crate::recycle::deleted_since(since);
    let name = |o: &PathBuf| binned.iter().find(|i| same(o, &i.orig)).map(|i| i.orig.clone());
    let lost: Vec<PathBuf> = old.iter().filter(|o| !o.exists()).filter_map(name).collect();
    if !lost.is_empty() {
        if let Err(e) = crate::recycle::restore_deleted(&lost, since) {
            run.errors.push(e);
        }
    }
    (old.iter().filter_map(name).filter(|o| !lost.contains(o)).collect(), since)
}

/// Where to put a file with regard to a conflict; None — skip.
fn resolve(run: &mut Run, src: &Path, dst: PathBuf) -> Option<PathBuf> {
    if !dst.exists() {
        return Some(dst);
    }
    if src == dst {
        return Some(unique_name(&dst)); // a copy into the same folder
    }
    match run.ask(src, &dst) {
        Answer::Replace => Some(dst),
        Answer::RenameNew => Some(unique_name(&dst)),
        Answer::RenameTo => {
            let name = run.p.rename_to.lock().unwrap().take().unwrap_or_default();
            let name = name.trim();
            if name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                return Some(unique_name(&dst));
            }
            let t = dst.with_file_name(name);
            Some(if t.exists() { unique_name(&t) } else { t })
        }
        Answer::KeepNewer => {
            let when = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            (when(src) > when(&dst)).then_some(dst)
        }
        Answer::Skip | Answer::Cancel => None,
    }
}

/// Copy (or move by copying) a tree; returns whether everything succeeded.
/// `inside` — in a folder that is new itself.
fn copy_tree(run: &mut Run, src: &Path, dst: &Path, mv: bool, inside: bool) -> bool {
    if run.p.cancel.load(Ordering::Relaxed) {
        return false;
    }
    // within a volume: at once, also in a folder that is merged with an existing one
    if mv && same_volume(src, dst) && !dst.exists() && crate::win::rename_new(src, dst).is_ok() {
        if !inside {
            note(run, src, dst, false, &Arc::default());
        }
        return true;
    }
    let is_dir = std::fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false);
    if is_dir {
        let new = !dst.exists();
        if let Err(e) = std::fs::create_dir_all(dst) {
            run.errors.push(crate::tr!("«{}»: {}", dst.display(), crate::model::io_err(&e)));
            return false;
        }
        let above = (new && !inside).then(|| std::mem::take(&mut run.top_fail));
        if above.is_some() {
            let fail = run.top_fail.clone();
            note(run, src, dst, false, &fail);
        }
        let mut all_ok = true;
        if let Ok(rd) = std::fs::read_dir(src) {
            for e in rd.flatten() {
                let s = e.path();
                let d = dst.join(e.file_name());
                let sub_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let target = if sub_dir { Some(d) } else { resolve(run, &s, d) };
                match target {
                    Some(t) => all_ok &= copy_tree(run, &s, &t, mv, inside || new),
                    None => {
                        all_ok = false;
                        let mut f = 0;
                        let mut b = 0;
                        scan(&s, &mut f, &mut b);
                        run.p.done.fetch_add(b, Ordering::Relaxed);
                        run.p.files_done.fetch_add(f, Ordering::Relaxed);
                    }
                }
            }
        }
        if let Some(above) = above {
            if !all_ok {
                run.top_fail.store(true, Ordering::Relaxed);
            }
            run.top_fail = above;
        }
        if mv && all_ok {
            run.rm_dirs.push(src.to_path_buf()); // after the content — the order is “nested ones first”
        }
        all_ok
    } else {
        copy_file(run, src, dst, mv, inside)
    }
}

pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase());
    root(a).is_some() && root(a) == root(b)
}

/// How to take back what a copy had done before it was stopped or failed (its answer is an error then); `jobs` takes it.
pub static PART: Mutex<Option<Undo>> = Mutex::new(None);

/// How to take the copy back: the new things go away, the replaced ones come out of the bin. What cannot come back is said
/// (`Undo::Lost`), not passed over.
fn undo_of(items: &[Item], mv: bool, kept: Vec<PathBuf>, since: SystemTime, gone: Vec<PathBuf>) -> Option<Undo> {
    let kept_low: std::collections::HashSet<String> = kept.iter().map(|k| k.to_string_lossy().to_lowercase()).collect();
    let has_old = |i: &Item| kept_low.contains(&i.dst.to_string_lossy().to_lowercase());
    let mut steps = Vec::new();
    if mv {
        let from = |i: &Item| i.src.parent().unwrap_or(Path::new("")).to_path_buf();
        let went = || items.iter().filter(|i| !i.fail.load(Ordering::Relaxed));
        let moved: Vec<_> = went().map(|i| (i.dst.clone(), from(i))).collect();
        // moved under another name (“keep both”): the old name too
        let names: Vec<_> = went().filter(|i| i.dst.file_name() != i.src.file_name()).filter_map(|i| Some((from(i).join(i.dst.file_name()?), i.src.clone()))).collect();
        // merged folders are not among the items, and an empty one would not come back by itself
        let dirs: Vec<PathBuf> = gone.into_iter().filter(|d| !items.iter().any(|i| d.starts_with(&i.src))).collect();
        if !moved.is_empty() {
            steps.push(Undo::MoveBack(moved));
        }
        if !names.is_empty() {
            steps.push(Undo::Rename(names));
        }
        if !dirs.is_empty() {
            steps.push(Undo::Folders(dirs));
        }
    } else {
        // a new file whose old version is lost stays: better this one than none
        let made: Vec<_> = items.iter().filter(|i| !i.replaced || has_old(i)).map(|i| i.dst.clone()).collect();
        if !made.is_empty() {
            steps.push(Undo::Recycle(made));
        }
    }
    let lost: Vec<PathBuf> = items.iter().filter(|i| i.replaced && !has_old(i) && !i.fail.load(Ordering::Relaxed)).map(|i| i.dst.clone()).collect();
    if !kept.is_empty() {
        steps.push(Undo::Restore(kept, since));
    }
    if !lost.is_empty() {
        steps.push(Undo::Lost(lost));
    }
    if steps.len() > 1 { Some(Undo::Steps(steps)) } else { steps.pop() }
}

/// Copy or move `paths` to the folder `dest`. Returns the undo (for the log).
pub fn run(paths: Vec<PathBuf>, dest: PathBuf, mv: bool) -> Result<Option<Undo>, String> {
    go(paths, dest, mv, false)
}

/// What stands ready in the folder `stage` (made by Teka in the same drive) goes to `dest` in place of what is there: the
/// question has been asked already. The old files go into the Recycle Bin, the undo takes the new ones away.
pub fn settle(stage: &Path, dest: &Path) -> Result<Option<Undo>, String> {
    let all: Vec<PathBuf> = std::fs::read_dir(stage).map_err(|e| crate::model::io_err(&e))?.flatten().map(|e| e.path()).collect();
    go(all, dest.to_path_buf(), true, true)
}

/// Old files that a download has put away: (into the bin, or nowhere). Downloads go one after another (`submit_net`).
static ASIDE: Mutex<(Vec<PathBuf>, Vec<PathBuf>)> = Mutex::new((Vec::new(), Vec::new()));

/// A finished file `new` takes the name of `old`, which goes into the Recycle Bin.
pub fn take_place(new: &Path, old: &Path) -> std::io::Result<()> {
    if !old.exists() {
        return std::fs::rename(new, old);
    }
    let since = SystemTime::now() - Duration::from_secs(2);
    let kept = to_bin(&[old.to_path_buf()]).is_ok();
    if !kept {
        std::fs::remove_file(old)?;
    }
    if let Err(e) = std::fs::rename(new, old) {
        if kept {
            let _ = crate::recycle::restore_deleted(&[old.to_path_buf()], since);
        }
        return Err(e);
    }
    let mut a = ASIDE.lock().unwrap();
    if kept { &mut a.0 } else { &mut a.1 }.push(old.to_path_buf());
    Ok(())
}

/// Runs a download and makes its undo: `work` returns what was not there before. What it had done before an error can be taken
/// back too (`PART`).
pub fn with_old_kept(work: impl FnOnce() -> Result<Vec<PathBuf>, String>) -> Result<Option<Undo>, String> {
    *ASIDE.lock().unwrap() = Default::default();
    let since = SystemTime::now() - Duration::from_secs(2);
    let r = work();
    let (kept, lost) = std::mem::take(&mut *ASIDE.lock().unwrap());
    let (new, err) = match r {
        Ok(v) => (v, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let away: Vec<PathBuf> = new.into_iter().chain(kept.iter().cloned()).collect();
    let mut steps = Vec::new();
    if !away.is_empty() {
        steps.push(Undo::Recycle(away));
    }
    if !kept.is_empty() {
        steps.push(Undo::Restore(kept, since));
    }
    if !lost.is_empty() {
        steps.push(Undo::Lost(lost));
    }
    let undo = if steps.len() > 1 { Some(Undo::Steps(steps)) } else { steps.pop() };
    match err {
        Some(e) => {
            *PART.lock().unwrap() = undo;
            Err(e)
        }
        None => Ok(undo),
    }
}

fn go(paths: Vec<PathBuf>, dest: PathBuf, mv: bool, staged: bool) -> Result<Option<Undo>, String> {
    let from = match paths.first() {
        // the temporary folder would say nothing
        Some(p) if crate::virtdrop::is_ours(p) => crate::i18n::t("інша програма").into(),
        p => p.and_then(|s| s.parent()).map(|d| d.display().to_string()).unwrap_or_default(),
    };
    let p = Progress::begin(if mv { Kind::Move } else { Kind::Copy }, from, dest.display().to_string());
    let mut run = Run { p: p.clone(), all: if staged { Some(Answer::Replace) } else { default_answer() }, errors: Vec::new(), pool: None, top_fail: Arc::default(), rm_dirs: Vec::new(), items: Vec::new(), replace: Vec::new() };
    // what to move instantly (moving within a volume) and what to copy
    let (mut files, mut bytes) = (0u64, 0u64);
    for s in &paths {
        if !(mv && same_volume(s, &dest)) {
            scan(s, &mut files, &mut bytes);
        }
    }
    p.files_total.store(files, Ordering::Relaxed);
    p.total.store(bytes, Ordering::Relaxed);
    // free space — before the start, not at 90 % (replacing existing files will free some, so this is only a
    // warning)
    if bytes > 0 {
        loop {
            let Some(free) = crate::win::free_bytes(&dest) else { break };
            if bytes <= free {
                break;
            }
            let f = Failure {
                src: paths.first().cloned().unwrap_or_default(),
                dst: dest.clone(),
                msg: crate::tr!("Потрібно {}, а вільно лише {}", crate::model::fmt_size(bytes), crate::model::fmt_size(free)),
                code: 112,
                space: true,
            };
            if ask_error(&p, f) != OnError::Retry {
                break; // “Copy anyway” or a cancel
            }
        }
    }
    let n = match THREADS.load(Ordering::Relaxed) {
        0 => paths.first().map_or(1, |s| crate::win::copy_threads_auto(s, &dest)),
        k => k as usize,
    }
    .clamp(1, 8);
    let n = if files > 1 { n } else { 1 };
    p.threads.store(n as u64, Ordering::Relaxed);
    if n > 1 {
        run.pool = Some(Pool::new(&p, n));
    }
    for s in &paths {
        if p.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(name) = s.file_name() else { continue };
        let d = dest.join(name);
        if mv && s.parent() == Some(dest.as_path()) {
            continue; // moving into the same folder — do nothing
        }
        if dest.starts_with(s) {
            run.errors.push(crate::tr!("Не можна скопіювати «{}» саму в себе", s.display()));
            continue;
        }
        let is_dir = s.is_dir();
        let existed = d.exists();
        // folders are merged, files — a question
        let target = if is_dir && existed && s != &d { Some(d.clone()) } else { resolve(&mut run, s, d.clone()) };
        let Some(t) = target else { continue };
        if mv && same_volume(s, &dest) && !t.exists() {
            *p.current.lock().unwrap() = name.to_string_lossy().into_owned();
            match crate::win::rename_new(s, &t) {
                Ok(()) => {
                    note(&mut run, s, &t, false, &Arc::default());
                    continue;
                }
                Err(_) => {
                    let (mut f, mut b) = (0, 0);
                    scan(s, &mut f, &mut b);
                    p.files_total.fetch_add(f, Ordering::Relaxed);
                    p.total.fetch_add(b, Ordering::Relaxed);
                }
            }
        }
        copy_tree(&mut run, s, &t, mv, false);
    }
    if let Some(pool) = run.pool.take() {
        run.errors.extend(pool.finish());
    }
    let (kept, since) = replace_all(&mut run, n);
    // source folders of a move — only empty ones (a file that was not copied leaves its folder in place)
    let gone: Vec<PathBuf> = run.rm_dirs.iter().filter(|d| std::fs::remove_dir(d).is_ok()).cloned().collect();
    *CURRENT.lock().unwrap() = None;
    // the summary for the “Not everything was copied” window (not after a cancel: the user stopped it themselves)
    let failed = std::mem::take(&mut *p.failed.lock().unwrap());
    if !p.cancel.load(Ordering::Relaxed) && !failed.is_empty() && !staged {
        let shown: Vec<String> = failed.iter().map(|(s, _, e)| crate::tr!("«{}»: {}", s.display(), e)).collect();
        let other = run.errors.iter().filter(|e| !shown.contains(e)).cloned().collect();
        *SUMMARY.lock().unwrap() = Some(Summary { mv, failed, other });
    }
    repaint();
    if p.cancel.load(Ordering::Relaxed) && run.errors.is_empty() {
        run.errors.push(crate::i18n::t("Скасовано").into());
    }
    let undo = undo_of(&run.items, mv && !staged, kept, since, gone);
    if !run.errors.is_empty() {
        *PART.lock().unwrap() = undo;
        let n = run.errors.len();
        let first: Vec<String> = run.errors.into_iter().take(3).collect();
        return Err(if n > 3 { crate::tr!("{} … і ще {} помилок", first.join("; "), n - 3) } else { first.join("; ") });
    }
    Ok(undo)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder merged with an existing one: the undo takes back what came, never what had been there; an old version that is
    /// nowhere is named. (With the Recycle Bin: `live/replaceundo.py`.)
    #[test]
    fn undo_of_a_merged_folder() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-merge-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        for (p, s) in [("a/d/x", "new"), ("b/d/x", "old"), ("a/d/y", "y"), ("a/d/sub/z", "z"), ("b/d/mine", "mine")] {
            let p = base.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        }
        std::fs::create_dir_all(a.join("d").join("empty")).unwrap();
        for mv in [false, true] {
            set_prefs(1, false, true, 1); // replace without a question
            let u = run(vec![a.join("d")], b.clone(), mv);
            set_prefs(0, false, true, 0);
            assert_eq!(std::fs::read_to_string(b.join("d").join("x")).unwrap(), "new");
            assert_eq!(a.join("d").exists(), !mv);
            let mut v = match u {
                Ok(Some(Undo::Steps(v))) => v,
                Ok(u) => panic!("one step or none: {}", u.is_some()),
                Err(e) => panic!("mv {mv}: {e}"),
            };
            assert!(matches!(v.pop(), Some(Undo::Lost(l)) if l.contains(&b.join("d").join("x")) && l.len() == if mv { 3 } else { 1 }));
            match &v[0] {
                Undo::Recycle(l) if !mv => assert!(l.len() == 3 && l.contains(&b.join("d").join("sub")) && !l.contains(&b.join("d").join("x"))),
                // copied the first time, so all of them take the place of others now
                Undo::MoveBack(l) if mv => assert!(l.iter().all(|(n, f)| *f != a && !n.ends_with("mine") && *n != b.join("d"))),
                _ => panic!("another undo"),
            }
        }
        assert_eq!(std::fs::read_to_string(b.join("d").join("mine")).unwrap(), "mine");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn copy_move_conflicts() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-copier-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("тека").join("глибше")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("1.txt"), "новий").unwrap();
        std::fs::write(a.join("тека").join("глибше").join("2.txt"), "два").unwrap();
        std::fs::write(b.join("1.txt"), "старий").unwrap();
        // a conflict: answer “rename” from another thread
        let h = std::thread::spawn(|| loop {
            if let Some(p) = current() {
                if p.conflict.lock().unwrap().is_some() {
                    p.answer(Answer::RenameNew, false);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        let undo = run(vec![a.join("1.txt"), a.join("тека")], b.clone(), false).unwrap();
        h.join().unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1.txt")).unwrap(), "старий");
        assert_eq!(std::fs::read_to_string(b.join("1 (2).txt")).unwrap(), "новий");
        assert_eq!(std::fs::read_to_string(b.join("тека").join("глибше").join("2.txt")).unwrap(), "два");
        assert!(matches!(undo, Some(Undo::Recycle(ref v)) if v.len() == 2));
        // renaming by hand in the replace dialog
        let h = std::thread::spawn(|| loop {
            if let Some(p) = current() {
                if p.conflict.lock().unwrap().is_some() {
                    p.answer_rename("власна.txt".into());
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        run(vec![a.join("1.txt")], b.clone(), false).unwrap();
        h.join().unwrap();
        assert_eq!(std::fs::read_to_string(b.join("власна.txt")).unwrap(), "новий");
        // a copy into the same folder
        run(vec![a.join("1.txt")], a.clone(), false).unwrap();
        assert!(a.join("1 (2).txt").exists());
        // moving within a volume — by renaming
        std::fs::create_dir_all(b.join("sub")).unwrap();
        let u = run(vec![a.join("тека")], b.join("sub"), true).unwrap();
        assert!(!a.join("тека").exists() && b.join("sub").join("тека").join("глибше").join("2.txt").exists());
        assert!(matches!(u, Some(Undo::MoveBack(_))));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn locked_file_asks_retry_and_skip() {
        use std::os::windows::fs::OpenOptionsExt;
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-copier-err-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let f = a.join("busy.txt");
        std::fs::write(&f, "дані").unwrap();
        // the answerer: waits for a question about an error and answers in turn
        let wait_failure = || {
            for _ in 0..200 {
                if let Some(p) = current() {
                    if p.failure.lock().unwrap().is_some() {
                        return p;
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("немає питання про помилку");
        };
        // 1) the file is busy (no shared access) → a question → released → “Retry” → copied
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let (f2, b2) = (f.clone(), b.clone());
        let h = std::thread::spawn(move || run(vec![f2], b2, false));
        let p = wait_failure();
        assert!(!p.failure.lock().unwrap().as_ref().unwrap().msg.is_empty());
        drop(lock);
        p.answer_error(OnError::Retry);
        h.join().unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(b.join("busy.txt")).unwrap(), "дані");
        assert!(take_summary().is_none());
        // 2) busy again → “Skip” → an error and a summary with this file
        std::fs::remove_file(b.join("busy.txt")).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let (f2, b2) = (f.clone(), b.clone());
        let h = std::thread::spawn(move || run(vec![f2], b2, false));
        wait_failure().answer_error(OnError::Skip);
        assert!(h.join().unwrap().is_err());
        let s = take_summary().expect("підсумок");
        assert_eq!(s.failed.len(), 1);
        assert_eq!(s.failed[0].0, f);
        drop(lock);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn default_conflict_answer_and_readonly() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-copier-prefs-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("1.txt"), "новий").unwrap();
        std::fs::write(b.join("1.txt"), "старий").unwrap();
        let ro = a.join("ro.txt");
        std::fs::write(&ro, "r").unwrap();
        let mut pm = std::fs::metadata(&ro).unwrap().permissions();
        pm.set_readonly(true);
        std::fs::set_permissions(&ro, pm).unwrap();
        // “skip” — without a dialog; remove “read-only”
        set_prefs(2, true, true, 0);
        let r = run(vec![a.join("1.txt"), ro.clone()], b.clone(), false);
        set_prefs(0, false, true, 0);
        r.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1.txt")).unwrap(), "старий");
        assert!(!std::fs::metadata(b.join("ro.txt")).unwrap().permissions().readonly());
        // “rename the new one”
        set_prefs(3, false, true, 0);
        let r = run(vec![a.join("1.txt")], b.clone(), false);
        set_prefs(0, false, true, 0);
        r.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1 (2).txt")).unwrap(), "новий");
        let mut pm = std::fs::metadata(&ro).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        pm.set_readonly(false);
        std::fs::set_permissions(&ro, pm).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Measuring the speed (not a part of the ordinary tests): TEKA_BENCH_SRC=<folder> TEKA_BENCH_DST=<folder> cargo
    /// test --release bench_copy -- --ignored --nocapture. Copies the content of SRC to DST (default settings).
    #[test]
    #[ignore]
    fn bench_copy() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (Some(src), Some(dst)) = (std::env::var_os("TEKA_BENCH_SRC"), std::env::var_os("TEKA_BENCH_DST")) else { return };
        let paths: Vec<PathBuf> = std::fs::read_dir(&src).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        std::fs::create_dir_all(&dst).unwrap();
        let t = std::time::Instant::now();
        run(paths, PathBuf::from(&dst), false).unwrap();
        println!("TEKA_BENCH {:.3} s", t.elapsed().as_secs_f64());
    }
}
