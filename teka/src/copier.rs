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

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::jobs::{Source, Undo};
use crate::win::file_id;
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
    /// Those that have been copied, only the original could not go: (original, copy).
    pub twice: Vec<(PathBuf, PathBuf)>,
}

static SUMMARY: Mutex<Option<Summary>> = Mutex::new(None);

/// Summary of the last operation if something was skipped (taken once — for the summary window).
pub fn take_summary() -> Option<Summary> {
    SUMMARY.lock().unwrap_or_else(|e| e.into_inner()).take()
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
    /// The old file could not be brought back: it is said before the answer.
    pub lost: Option<crate::win::NoWayBack>,
    /// The “old” file has come here by this same move, its original is gone already: replaced, it is nowhere.
    pub own: bool,
}

/// What the operation does.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Copy,
    Move,
    /// Files are written over and deleted (`erase`).
    Erase,
    /// To the Recycle Bin or for good (`delete`).
    Delete,
    /// The free space of a drive is written over.
    Wipe,
    /// Files are taken out of an archive (`archive`).
    Extract,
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
    /// Another program does the work (7-Zip): it can be stopped, but not paused.
    pub no_pause: AtomicBool,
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
    /// Moved files whose original could not be deleted: (the copy, the original, it took the place of an older file).
    twice: Mutex<Vec<(PathBuf, PathBuf, bool)>>,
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
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

impl Progress {
    /// Start an operation: it is the current one until `end`.
    pub fn begin(kind: Kind, from: String, to: String) -> Arc<Progress> {
        // one progress for the whole program: a test that does not wait for its turn takes the question of another one away, and
        // that one waits without end (the push of 0.57 stood still)
        #[cfg(test)]
        assert!(TEST_LOCK.try_lock().is_err());
        let p = Arc::new(Progress {
            kind,
            mv: kind == Kind::Move,
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            no_pause: AtomicBool::new(false),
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
            twice: Mutex::new(Vec::new()),
        });
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
        repaint();
        p
    }

    /// The operation is over.
    pub fn end(&self) {
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        repaint();
    }

    /// Name of the operation for the progress window.
    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::Copy => crate::i18n::t("Копіювання"),
            Kind::Move => crate::i18n::t("Переміщення"),
            Kind::Delete => crate::i18n::t("Видалення"),
            Kind::Erase => crate::i18n::t("Стирання"),
            Kind::Wipe => crate::i18n::t("Стирання вільного місця"),
            Kind::Extract => crate::i18n::t("Розпакування"),
        }
    }

    /// Answer a question about a conflict (`all` — for all the next ones). The answer “rename the new one to …” with
    /// an own name.
    pub fn answer_rename(&self, name: String) {
        *self.rename_to.lock().unwrap_or_else(|e| e.into_inner()) = Some(name);
        self.answer(Answer::RenameTo, false);
    }

    /// Answer a question about an error.
    pub fn answer_error(&self, a: OnError) {
        *self.err_answer.lock().unwrap_or_else(|e| e.into_inner()) = Some(a);
        *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.err_cv.notify_all();
    }

    pub fn answer(&self, a: Answer, all: bool) {
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = Some((a, all));
        *self.conflict.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.cv.notify_all();
    }

    /// Bytes per second (without pauses). The copying stands still: a pause or the question “file already exists”.
    pub fn waiting(&self) -> bool {
        self.paused.load(Ordering::Relaxed) || self.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() || self.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some()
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

    /// Another program tells only how many bytes are done: the number of files goes with them.
    pub fn done_by_others(&self, bytes: u64) {
        let total = self.total.load(Ordering::Relaxed).max(1);
        self.done.fetch_max(bytes.min(total), Ordering::Relaxed);
        self.files_done.fetch_max((bytes.min(total) as f64 / total as f64 * self.files_total.load(Ordering::Relaxed) as f64) as u64, Ordering::Relaxed);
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
    /// That decision was made knowing that old files may be gone for good.
    all_lost: bool,
    /// … and that files of this same move are among them.
    all_own: bool,
    /// Moving, not copying.
    mv: bool,
    /// What has come into the target (in lowercase), folders as a whole.
    came: HashSet<String>,
    errors: Vec<String>,
    /// The copy threads (None — copy here, file by file).
    pool: Option<Pool>,
    /// The “something failed” mark for the current top-level item (the pool sets it later).
    top_fail: Arc<AtomicBool>,
    /// Source folders of a move: removed at the end, when the pool finishes copying (empty ones — `remove_dir`).
    rm_dirs: Vec<PathBuf>,
    /// What stands in the target now: the topmost new items and the replaced files (for the undo).
    items: Vec<Item>,
    /// The real places of the folder being copied and of the links gone through (`enter`).
    links: Vec<PathBuf>,
    /// Files to be put in place of existing ones: after all the others, when the old ones are in the Recycle Bin.
    replace: Vec<Task>,
    /// Places that files of this copy have taken (in lowercase) and whether they have come there. A file that still waits for a
    /// thread is not on the drive yet: the next one of the same name was written over it, and both originals were deleted
    /// (until 0.56.5).
    claimed: HashMap<String, Arc<AtomicBool>>,
}

fn low(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Whether both paths lead to one folder. Some servers (WebDAV) give no numbers: then a file made in one is looked for in the other.
fn one_folder(a: &Path, b: &Path) -> bool {
    if low(a) == low(b) {
        return true;
    }
    if let (Some(x), Some(y)) = (file_id(a), file_id(b)) {
        return x == y;
    }
    same_by_trying(a, b)
}

/// `one_folder` where the numbers say nothing.
pub fn same_by_trying(a: &Path, b: &Path) -> bool {
    static SEEN: Mutex<Vec<(PathBuf, PathBuf, bool, Instant)>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.retain(|s| s.3.elapsed().as_secs() < 60);
    if let Some(s) = seen.iter().find(|s| s.0 == a && s.1 == b) {
        return s.2;
    }
    let name = format!("~teka{}.tmp", std::process::id());
    let same = !b.join(&name).exists() && std::fs::File::create_new(a.join(&name)).is_ok() && {
        let there = b.join(&name).exists();
        let _ = std::fs::remove_file(a.join(&name));
        there
    };
    seen.push((a.to_path_buf(), b.to_path_buf(), same, Instant::now()));
    same
}

/// Whether both are the same file or folder, by the folder it is in: links to a file are different files.
fn same_place(a: &Path, b: &Path) -> bool {
    a == b
        || a.file_name().map(|n| n.to_string_lossy().to_lowercase()) == b.file_name().map(|n| n.to_string_lossy().to_lowercase())
            && a.parent().zip(b.parent()).is_some_and(|(a, b)| a == b || a.is_dir() && b.is_dir() && one_folder(a, b))
}

/// One thing the copy has put into the target.
struct Item {
    dst: PathBuf,
    src: PathBuf,
    /// It stands in place of an older file.
    replaced: bool,
    fail: Arc<AtomicBool>,
}

/// Says that a file has been worked on, whatever came of it.
#[derive(Default)]
struct Done(Arc<AtomicBool>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A file for a pool thread.
struct Task {
    /// Goes with the task: another file of the same name waits for it (`Run::claimed`).
    #[allow(dead_code)]
    done: Done,
    src: PathBuf,
    dst: PathBuf,
    mv: bool,
    /// It takes the place of an older file. `Some(true)` — there is room for both: the old one goes into the Recycle Bin first.
    old: Option<bool>,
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
                        let t = match rx.lock().unwrap_or_else(|e| e.into_inner()).recv() {
                            Ok(t) => t,
                            Err(_) => break,
                        };
                        if p.cancel.load(Ordering::Relaxed) {
                            t.fail.store(true, Ordering::Relaxed);
                            continue;
                        }
                        match copy_one(&p, &t).or_else(|| leave(&p, &t)) {
                            None => {}
                            Some(e) => {
                                t.fail.store(true, Ordering::Relaxed);
                                if !e.is_empty() {
                                    errors.lock().unwrap_or_else(|e| e.into_inner()).push(e);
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
        std::mem::take(&mut *self.errors.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The file that keeps `p` from being deleted, and the code of the error: in a folder — the first one found. It is opened as
/// for a deletion, nothing is changed.
pub fn in_the_way(p: &Path, left: &mut usize) -> Option<(PathBuf, i32)> {
    use std::os::windows::fs::OpenOptionsExt;
    // DELETE; everything shared; a folder and a link by themselves (BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
    let e = std::fs::OpenOptions::new().access_mode(0x1_0000).share_mode(7).custom_flags(0x0220_0000).open(p).err();
    if let Some(c) = e.and_then(|e| e.raw_os_error()) {
        return Some((p.to_path_buf(), c));
    }
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            *left = left.saturating_sub(1);
            if *left == 0 {
                return None;
            }
            if let Some(x) = in_the_way(&e.path(), left) {
                return Some(x);
            }
        }
    }
    None
}

/// Deletes: to the Recycle Bin, or for good (`for_good`, and what the bin does not take; that has been said before,
/// `app::recycle_question`). A file in use is asked about in a window of Teka, as in copying; the one of Windows used to come
/// up, in its own language, and Teka waited behind it (until 0.56.4). Windows is left with what needs its rights or its own
/// question.
pub fn delete(v: &[PathBuf], for_good: bool) -> Result<(), String> {
    use crate::win::{bin_or_away, file_op, no_way_back, recycle_only, FileOp};
    if cfg!(test) {
        return if for_good { file_op(FileOp::Delete, v, None) } else { bin_or_away(v) };
    }
    // a server that does not answer: not deleted
    let there = |p: &Path| !crate::win::gone(p);
    let bin: Vec<PathBuf> = if for_good { Vec::new() } else { v.iter().filter(|p| no_way_back(p).is_none()).cloned().collect() };
    if !bin.is_empty() && recycle_only(&bin).is_ok() && bin.len() == v.len() {
        return Ok(());
    }
    let from = v.first().and_then(|p| p.parent()).map(|d| d.display().to_string()).unwrap_or_default();
    let p = Progress::begin(Kind::Delete, from, String::new());
    let mut kept: Vec<PathBuf> = Vec::new();
    let mut err = None;
    for f in v {
        let binned = bin.contains(f);
        while there(f) && !p.cancel.load(Ordering::Relaxed) {
            // looked at before: a folder deleted for good must not lose half of its files to one that is in use
            let way = in_the_way(f, &mut 100_000);
            if let Some((file, code @ (32 | 33))) = way {
                let msg = crate::model::io_err(&std::io::Error::from_raw_os_error(code));
                match ask_error(&p, Failure { src: file, dst: f.clone(), msg, code, space: false }) {
                    OnError::Retry => continue,
                    _ => break,
                }
            }
            let r = if binned { recycle_only(std::slice::from_ref(f)) } else { crate::win::remove(f).map_err(|e| crate::model::io_err(&e)) };
            if r.is_ok() || !there(f) {
                break;
            }
            // administrator rights, a folder too big for the bin…: Windows has its questions for these
            if let Err(e) = file_op(if binned { FileOp::Recycle } else { FileOp::Delete }, std::slice::from_ref(f), None) {
                err.get_or_insert(e);
            }
            break;
        }
        if there(f) {
            kept.push(f.clone());
        }
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    repaint();
    if kept.is_empty() {
        return Ok(());
    }
    let what = crate::tr!("Не видалено: {}", crate::app::what_of(&kept));
    Err(err.map_or(what.clone(), |e| format!("{what}; {e}")))
}

/// Ask what to do about an error and wait for the answer (or a cancel).
fn ask_error(p: &Arc<Progress>, f: Failure) -> OnError {
    if !f.space && p.skip_codes.lock().unwrap_or_else(|e| e.into_inner()).contains(&f.code) {
        return OnError::Skip;
    }
    let code = f.code;
    *p.err_answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *p.failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    repaint();
    let t = Instant::now();
    let mut g = p.err_answer.lock().unwrap_or_else(|e| e.into_inner());
    while g.is_none() && !p.cancel.load(Ordering::Relaxed) {
        g = p.err_cv.wait_timeout(g, Duration::from_millis(200)).unwrap().0;
    }
    p.idle_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
    let a = g.take().unwrap_or(OnError::Cancel);
    drop(g);
    *p.failure.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match a {
        OnError::SkipAll => p.skip_codes.lock().unwrap_or_else(|e| e.into_inner()).push(code),
        OnError::Cancel => p.cancel.store(true, Ordering::Relaxed),
        _ => {}
    }
    p.last_err.store(a as u8, Ordering::Relaxed);
    p.err_gen.fetch_add(1, Ordering::Relaxed);
    a
}

impl Run {
    fn ask(&mut self, src: &Path, dst: &Path) -> Answer {
        let ms = |p: &Path| std::fs::metadata(p).ok();
        let (sm, dm) = (ms(src), ms(dst));
        let newer = || sm.as_ref().and_then(|m| m.modified().ok()) > dm.as_ref().and_then(|m| m.modified().ok());
        // moved here a moment ago: “the existing file” sounds like an old one, but it is one of those being moved, and the last one
        let own = self.mv && (self.claimed.contains_key(&low(dst)) || dst.ancestors().any(|a| self.came.contains(&low(a))));
        let known = self.all_lost && (self.all_own || !own);
        let lost = if known { None } else { crate::win::no_way_back(dst) };
        if let Some(a) = self.all {
            // “for all” was said about files that can be brought back: one that cannot is a question of its own
            if lost.is_none() || !(a == Answer::Replace || a == Answer::KeepNewer && newer()) {
                return a;
            }
        }
        *self.p.conflict.lock().unwrap_or_else(|e| e.into_inner()) = Some(Conflict {
            src: src.to_path_buf(),
            dst: dst.to_path_buf(),
            src_size: sm.as_ref().map_or(0, |m| m.len()),
            dst_size: dm.as_ref().map_or(0, |m| m.len()),
            src_time: sm.and_then(|m| m.modified().ok()),
            dst_time: dm.and_then(|m| m.modified().ok()),
            lost,
            own,
        });
        repaint();
        let t = Instant::now();
        let mut g = self.p.answer.lock().unwrap_or_else(|e| e.into_inner());
        while g.is_none() && !self.p.cancel.load(Ordering::Relaxed) {
            g = self.p.cv.wait_timeout(g, Duration::from_millis(200)).unwrap().0;
        }
        self.p.idle_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
        let (a, all) = g.take().unwrap_or((Answer::Cancel, false));
        if all && a != Answer::RenameTo {
            self.all = Some(a);
            self.all_lost |= lost.is_some();
            self.all_own |= lost.is_some() && own;
        }
        if a == Answer::Cancel {
            self.p.cancel.store(true, Ordering::Relaxed);
        }
        a
    }
}

/// A free name: “name (2).ext”, “name (3).ext”…
pub fn unique_name(p: &Path) -> PathBuf {
    unique_where(p, |_| false)
}

fn unique_where(p: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new(""));
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| !c.exists() && !taken(c)).unwrap()
}

/// A link to a folder (a junction, a symbolic link). It is copied as Windows does it: the contents, into an ordinary folder.
fn dir_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) && p.is_dir()
}

/// Goes into a link: `None` — it leads to a folder we are in already, that would never end. `stack` — the real places of the
/// folder being copied and of the links on the way.
fn enter(stack: &[PathBuf], link: &Path) -> Option<PathBuf> {
    let to = std::fs::canonicalize(link).ok()?;
    (!stack.iter().any(|s| s.starts_with(&to))).then_some(to)
}

/// The beginning of such a stack.
fn way(src: &Path) -> Vec<PathBuf> {
    if dir_link(src) { Vec::new() } else { std::fs::canonicalize(src).into_iter().collect() }
}

fn scan(p: &Path, files: &mut u64, bytes: &mut u64) {
    scan_in(p, files, bytes, &mut way(p));
}

fn scan_in(p: &Path, files: &mut u64, bytes: &mut u64, stack: &mut Vec<PathBuf>) {
    if dir_link(p) {
        let Some(to) = enter(stack, p) else { return };
        stack.push(to);
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            scan_in(&e.path(), files, bytes, stack);
        }
        stack.pop();
        return;
    }
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    scan_in(&e.path(), files, bytes, stack);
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

/// Windows takes longer paths than 260 letters only in this form.
fn long(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\") {
        _ if s.len() < 240 || s.starts_with(r"\\?\") || s.contains('/') => p.to_path_buf(),
        Some(rest) => format!(r"\\?\UNC\{rest}").into(),
        None if s.as_bytes().get(1) == Some(&b':') => format!(r"\\?\{s}").into(),
        None => p.to_path_buf(),
    }
}

/// The whole new file `new` takes the place of `old`, which goes into the Recycle Bin (`true`); where there is none, in one step. If the new one
/// cannot take the place (an antivirus holds it), the old one comes back.
fn swap_in(new: &Path, old: &Path) -> std::io::Result<bool> {
    let since = SystemTime::now() - Duration::from_secs(2);
    let kept = to_bin(&[old.to_path_buf()]).is_ok();
    // the old one is never deleted first: whatever fails, one of the two is there under its name
    let put = || {
        let was = std::fs::metadata(old).ok().map(|m| m.permissions()).filter(|p| !kept && p.readonly());
        if let Some(p) = &was {
            // (a read-only one is not replaced)
            let mut free = p.clone();
            #[allow(clippy::permissions_set_readonly_false)]
            free.set_readonly(false);
            let _ = std::fs::set_permissions(old, free);
        }
        let r = std::fs::rename(new, old);
        if let (Some(p), true) = (was, r.is_err()) {
            let _ = std::fs::set_permissions(old, p);
        }
        r
    };
    let mut r = put();
    for _ in 0..10 {
        if r.is_ok() || !new.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        r = put();
    }
    if r.is_err() && kept && !old.exists() {
        let _ = crate::recycle::restore_deleted(&[old.to_path_buf()], since);
    }
    r.map(|_| kept)
}

/// Copy one file (in any thread). None — done; Some("") — cancelled; otherwise the error text.
fn copy_one(p: &Arc<Progress>, t: &Task) -> Option<String> {
    let (src, dst, old) = (t.src.as_path(), t.dst.as_path(), t.old);
    use windows_sys::Win32::Storage::FileSystem::CopyFileExW;
    // stopped while it waited: Windows would open the target, and the old file in it would be gone
    if p.cancel.load(Ordering::Relaxed) {
        return Some(String::new());
    }
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    *p.current.lock().unwrap_or_else(|e| e.into_inner()) = name.clone();
    p.active.lock().unwrap_or_else(|e| e.into_inner()).push(name.clone());
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let attempt = |to: &Path, flags: u32| -> (bool, std::io::Error, u64) {
        let cb = Cb { p: p.clone(), last: AtomicU64::new(0) };
        let ok = unsafe { CopyFileExW(wide(&long(src)).as_ptr(), wide(&long(to)).as_ptr(), Some(progress_cb), &cb as *const Cb as *const _, std::ptr::null_mut(), flags) } != 0;
        (ok, std::io::Error::last_os_error(), cb.last.load(Ordering::Relaxed))
    };
    // big files — without the Windows cache (COPY_FILE_NO_BUFFERING): they do not push everything else out of memory
    // and go more evenly
    let big = UNBUFFERED.load(Ordering::Relaxed) && size >= BIG;
    let undo = |counted: u64| {
        p.done.fetch_sub(counted.min(p.done.load(Ordering::Relaxed)), Ordering::Relaxed);
    };
    // a file that has come to this place since the question about it (another program, a cloud) is not written over: 1 is
    // COPY_FILE_FAIL_IF_EXISTS. Only what an attempt of ours has left there may be
    let mut ours = false;
    let (ok, err, counted) = loop {
        // moved, but a program holds it and lets it only be read: it would be copied and stay here too, without a word
        // (until 0.56.5). Asked before anything is written or put into the bin
        let held = if t.mv { in_the_way(src, &mut 1).map(|x| x.1).filter(|c| matches!(c, 32 | 33)) } else { None };
        // before every attempt: a file that was in use may be free by now, and “Retry” wrote over it past the bin
        if held.is_none() && old == Some(true) && dst.is_file() {
            let _ = to_bin(&[dst.to_path_buf()]);
        }
        // the old file is still there (no room for both, no bin): never write over it. The new one is made beside it and takes
        // its place only when it is whole; an error or a stop in the middle used to take the old one along (until 0.56.3)
        let side = (old.is_some() && dst.is_file()).then(|| unique_name(&dst.with_file_name(format!("{}.teka-new", dst.file_name().unwrap_or_default().to_string_lossy()))));
        let to = side.as_deref().unwrap_or(dst);
        let (mut ok, mut err, mut counted) = match held {
            Some(c) => (false, std::io::Error::from_raw_os_error(c), 0),
            None => attempt(to, if big { 0x1000 } else { 0 } | !ours as u32),
        };
        let there = |e: &std::io::Error| matches!(e.raw_os_error(), Some(80 | 183));
        if !ok && held.is_none() && big && !there(&err) && !p.cancel.load(Ordering::Relaxed) {
            // some file systems and network folders cannot do without the cache — once more in the ordinary way
            undo(counted);
            (ok, err, counted) = attempt(to, 0);
        }
        ours |= !ok && held.is_none() && side.is_none() && !there(&err);
        if let Some(s) = &side {
            if ok {
                // whole: into the bin with the old one (that takes no room on the drive), or away with it where there is no bin
                if let Err(e) = swap_in(s, dst) {
                    (ok, err) = (false, e);
                }
            }
            if !ok && dst.exists() {
                let _ = crate::win::remove_file(s);
            }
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
                // “in use”: name the file that is, not the one that is copied over it
                let busy = if held.is_none() && code == 32 && dst.exists() && std::fs::File::open(src).is_ok() { dst } else { src };
                ask_error(p, Failure { src: busy.to_path_buf(), dst: dst.to_path_buf(), msg: crate::model::io_err(&err), code, space: false })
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
        let mut a = p.active.lock().unwrap_or_else(|e| e.into_inner());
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
        p.failed.lock().unwrap_or_else(|e| e.into_inner()).push((src.to_path_buf(), dst.to_path_buf(), crate::model::io_err(&err)));
        Some(crate::tr!("«{}»: {}", src.display(), crate::model::io_err(&err)))
    }
}

/// The original of a moved file goes, now that the copy is whole. If it cannot be deleted, the file is in two places, and that
/// is said.
fn leave(p: &Progress, t: &Task) -> Option<String> {
    if !t.mv {
        return None;
    }
    let e = crate::win::remove_file(&t.src).err()?;
    if !t.src.exists() || crate::win::read_only_drive(&t.src) {
        return None;
    }
    p.twice.lock().unwrap_or_else(|e| e.into_inner()).push((t.dst.clone(), t.src.clone(), t.old.is_some()));
    let why = crate::tr!("скопійовано, але оригінал теж лишився, видалити його не вдалося: {}", crate::model::io_err(&e));
    p.failed.lock().unwrap_or_else(|e| e.into_inner()).push((t.src.clone(), t.dst.clone(), why.clone()));
    Some(crate::tr!("«{}»: {}", t.src.display(), why))
}

/// A file: into the pool (if there is one) or right here. When moving, the source is deleted after a successful
/// copy.
fn send(run: &mut Run, task: Task) -> bool {
    if let Some(tx) = run.pool.as_ref().and_then(|p| p.tx.as_ref()) {
        let _ = tx.send(task);
        return true;
    }
    match copy_one(&run.p, &task).or_else(|| leave(&run.p, &task)) {
        None => true,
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
    run.came.insert(low(dst));
    run.items.push(Item { dst: dst.to_path_buf(), src: src.to_path_buf(), replaced, fail: fail.clone() });
}

/// A file in its place: a new one at once, one in place of another later (`replace_all`).
fn copy_file(run: &mut Run, src: &Path, dst: &Path, mv: bool, inside: bool) -> bool {
    // a folder stands there: nothing is written, and above all it is not ours. “Undo” took it away with all that was in it
    // (0.56.2)
    if dst.is_dir() {
        run.errors.push(crate::tr!("«{}»: тут уже є тека з такою назвою", dst.display()));
        return false;
    }
    let old = std::fs::metadata(dst).is_ok_and(|m| m.is_file());
    let fail = if inside { run.top_fail.clone() } else { Arc::default() };
    let mut task = Task { done: Done::default(), src: src.to_path_buf(), dst: dst.to_path_buf(), mv, old: None, fail: fail.clone() };
    if !inside {
        note(run, src, dst, old, &fail);
    }
    if old {
        run.replace.push(task);
        return true;
    }
    task.done = Done(Arc::default());
    run.claimed.insert(low(dst), task.done.0.clone());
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
    let old_low: HashSet<String> = old.iter().map(|o| low(o)).collect();
    // the same place emptied a moment ago: that entry of the bin is not ours
    if let Some(t) = crate::recycle::deleted_since(since).iter().filter(|i| old_low.contains(&low(&i.orig))).filter_map(|i| i.deleted).max() {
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
        // “Cancel all” about one of them stops the rest too: a move within a drive went on (until 0.56.5)
        if run.p.cancel.load(Ordering::Relaxed) {
            t.fail.store(true, Ordering::Relaxed);
            continue;
        }
        t.old = Some(room);
        let near = t.mv && same_volume(&t.src, &t.dst);
        if near && t.old.is_some() && t.dst.exists() {
            let _ = to_bin(std::slice::from_ref(&t.dst));
        }
        if near && !t.dst.exists() && crate::win::rename_new(&t.src, &t.dst).is_ok() {
            continue;
        }
        wait_for(run, &t.dst);
        t.done = Done(Arc::default());
        run.claimed.insert(low(&t.dst), t.done.0.clone());
        send(run, t);
    }
    if let Some(pool) = run.pool.take() {
        run.errors.extend(pool.finish());
    }
    // no new file after all (an error, a cancel): the old one comes back
    let binned = crate::recycle::deleted_since(since);
    let mut there: HashMap<String, PathBuf> = HashMap::new();
    for i in &binned {
        there.entry(low(&i.orig)).or_insert_with(|| i.orig.clone());
    }
    let name = |o: &PathBuf| there.get(&low(o)).cloned();
    let lost: Vec<PathBuf> = old.iter().filter(|o| !o.exists()).filter_map(name).collect();
    if !lost.is_empty() {
        if let Err(e) = crate::recycle::restore_deleted(&lost, since) {
            run.errors.push(e);
        }
    }
    (old.iter().filter_map(name).filter(|o| !lost.contains(o)).collect(), since)
}

/// Until the file of this copy that goes there has come, or has failed.
fn wait_for(run: &Run, dst: &Path) {
    if let Some(d) = run.claimed.get(&low(dst)) {
        while !d.load(Ordering::Relaxed) && !run.p.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}

/// Where to put a file with regard to a conflict; None — skip.
fn resolve(run: &mut Run, src: &Path, dst: PathBuf) -> Option<PathBuf> {
    // another file of this copy goes there: it has to arrive first, then it is asked about like any other
    wait_for(run, &dst);
    if !dst.exists() {
        return Some(dst);
    }
    let free = |run: &Run, p: &Path| unique_where(p, |c| run.claimed.contains_key(&low(c)));
    if same_place(src, &dst) {
        return Some(free(run, &dst)); // a copy into the same folder
    }
    match run.ask(src, &dst) {
        Answer::Replace => Some(dst),
        Answer::RenameNew => Some(free(run, &dst)),
        Answer::RenameTo => {
            let name = run.p.rename_to.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
            let name = name.trim();
            if name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                return Some(free(run, &dst));
            }
            let t = dst.with_file_name(name);
            Some(if t.exists() || run.claimed.contains_key(&low(&t)) { free(run, &t) } else { t })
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
    if dir_link(src) {
        // moved to another drive, its contents would have to be deleted in the place it points to
        if mv && same_volume(src, dst) {
            run.errors.push(crate::tr!("«{}»: тут уже є тека з такою назвою", dst.display()));
            return false;
        }
        if mv {
            run.errors.push(crate::tr!("«{}»: посилання на теку можна лише скопіювати на інший диск, не перемістити", src.display()));
            return false;
        }
        let into = dst.ancestors().find_map(|a| std::fs::canonicalize(a).ok());
        let Some(to) = enter(&run.links, src).filter(|to| !into.is_some_and(|d| d.starts_with(to))) else {
            run.errors.push(crate::tr!("Не можна скопіювати «{}» саму в себе", src.display()));
            return false;
        };
        run.links.push(to);
        let ok = copy_dir(run, src, dst, mv, inside);
        run.links.pop();
        return ok;
    }
    if std::fs::symlink_metadata(src).is_ok_and(|m| m.is_dir()) { copy_dir(run, src, dst, mv, inside) } else { copy_file(run, src, dst, mv, inside) }
}

fn copy_dir(run: &mut Run, src: &Path, dst: &Path, mv: bool, inside: bool) -> bool {
    {
        let new = !dst.exists();
        // the same folder by another address: every file would be replaced by itself
        if !new && file_id(src).is_some_and(|i| file_id(dst) == Some(i)) {
            run.errors.push(crate::tr!("Не можна скопіювати «{}» саму в себе", src.display()));
            return false;
        }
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
        // what cannot be read has not been copied: an empty folder in its place looked like a whole one, and “done” was said
        let mut unread = |run: &mut Run, e: std::io::Error| {
            let why = crate::model::io_err(&e);
            run.p.failed.lock().unwrap_or_else(|e| e.into_inner()).push((src.to_path_buf(), dst.to_path_buf(), why.clone()));
            run.errors.push(crate::tr!("«{}»: {}", src.display(), why));
            all_ok = false;
        };
        let mut found = Vec::new();
        match std::fs::read_dir(src) {
            Ok(rd) => {
                for e in rd {
                    match e {
                        Ok(e) => found.push(e),
                        Err(e) => unread(run, e),
                    }
                }
            }
            Err(e) => unread(run, e),
        }
        {
            for e in found {
                let s = e.path();
                let d = dst.join(e.file_name());
                let sub_dir = e.file_type().is_ok_and(|t| t.is_dir()) || dir_link(&s);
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
    }
}

pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase());
    root(a).is_some() && root(a) == root(b)
}

/// How to take back what a copy had done before it was stopped or failed (its answer is an error then); `jobs` takes it.
pub static PART: Mutex<Option<Undo>> = Mutex::new(None);

/// Whether the user has stopped the last copy (its answer may be another error).
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Before a step that asks `stopped` after it: a stop of an earlier copy says nothing about it.
pub fn go_on() {
    STOPPED.store(false, Ordering::Relaxed);
}

pub fn stopped() -> bool {
    STOPPED.load(Ordering::Relaxed)
}

/// “Retry skipped” for files that are in two places: the copy is whole, only the original has to go.
pub fn finish_move(v: Vec<(PathBuf, PathBuf)>) -> Result<Option<Undo>, String> {
    let (done, left): (Vec<_>, Vec<_>) = v.into_iter().partition(|(orig, copy)| !crate::win::gone(copy) && crate::jobs::one_of_two(orig, copy));
    let back: Vec<_> = done.into_iter().filter_map(|(o, c)| Some((c, o.parent()?.to_path_buf()))).collect();
    let undo = (!back.is_empty()).then_some(Undo::MoveBack(back));
    if left.is_empty() {
        return Ok(undo);
    }
    *PART.lock().unwrap_or_else(|e| e.into_inner()) = undo;
    Err(crate::tr!("Не видалено: {}", crate::app::what_of(&left.into_iter().map(|x| x.0).collect::<Vec<_>>())))
}

/// How to take the copy back: the new things go away, the replaced ones come out of the bin. What cannot come back is said
/// (`Undo::Lost`), not passed over.
fn undo_of(items: &[Item], mv: bool, kept: Vec<PathBuf>, since: SystemTime, gone: Vec<PathBuf>) -> Option<Undo> {
    let kept_low: std::collections::HashSet<String> = kept.iter().map(|k| k.to_string_lossy().to_lowercase()).collect();
    let has_old = |i: &Item| kept_low.contains(&i.dst.to_string_lossy().to_lowercase());
    let mut steps = Vec::new();
    if mv {
        let from = |i: &Item| i.src.parent().unwrap_or(Path::new("")).to_path_buf();
        // a folder that went only in part (a file in use, a link) comes back too: it is merged with what has stayed. Without it
        // “Undo” said “nothing” or took back an older action
        let went = || items.iter().filter(|i| !i.fail.load(Ordering::Relaxed) || !i.replaced && i.dst.is_dir());
        // moved under another name (“keep both”): back right under the old one
        let (names, moved): (Vec<&Item>, Vec<&Item>) = went().partition(|i| i.dst.file_name() != i.src.file_name());
        let names: Vec<_> = names.into_iter().map(|i| (i.dst.clone(), i.src.clone())).collect();
        let moved: Vec<_> = moved.into_iter().map(|i| (i.dst.clone(), from(i))).collect();
        // merged folders are not among the items, and an empty one would not come back by itself
        let dirs: Vec<PathBuf> = gone.into_iter().filter(|d| !items.iter().any(|i| d.starts_with(&i.src))).collect();
        if !moved.is_empty() {
            steps.push(Undo::MoveBack(moved));
        }
        if !names.is_empty() {
            steps.push(Undo::MoveTo(names));
        }
        if !dirs.is_empty() {
            steps.push(Undo::Folders(dirs));
        }
    } else {
        // a new file whose old version is lost stays: better this one than none
        let made: Vec<_> = items.iter().filter(|i| !i.replaced || has_old(i)).map(|i| i.dst.clone()).filter(|d| d.exists()).collect();
        if !made.is_empty() {
            // what came through a temporary folder of Teka has no original here
            let set: HashSet<&PathBuf> = made.iter().collect();
            // several files of one name, one in place of another: what stands there came from the last one that arrived. The
            // earlier ones are other files, and “the last copy” was said of an original that is there (until 0.57)
            let mut of: HashMap<String, usize> = HashMap::new();
            for (k, i) in items.iter().enumerate() {
                if !i.fail.load(Ordering::Relaxed) || !of.contains_key(&low(&i.dst)) {
                    of.insert(low(&i.dst), k);
                }
            }
            let from = items.iter().enumerate().filter(|(k, i)| of[&low(&i.dst)] == *k).map(|x| x.1).filter(|i| i.dst.ancestors().any(|a| set.contains(&a.to_path_buf())) && !crate::archive::is_temp(&i.src)).map(|i| Source { made: i.dst.clone(), src: i.src.clone(), same: true }).collect();
            steps.push(Undo::Copies { made, from });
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
    go(into(paths, &dest), dest, mv, false)
}

/// Every one to its place in the folder.
fn into(paths: Vec<PathBuf>, dest: &Path) -> Vec<(PathBuf, PathBuf)> {
    paths.into_iter().filter_map(|p| p.file_name().map(|n| dest.join(n)).map(|d| (p, d))).collect()
}

/// Every file or folder to its own place, over what is there (synchronization: the actions have been chosen already).
pub fn run_pairs(pairs: Vec<(PathBuf, PathBuf)>, to: &Path) -> Result<Option<Undo>, String> {
    if pairs.is_empty() { Ok(None) } else { go(pairs, to.to_path_buf(), false, true) }
}

/// One file back to its place, where nothing stands now.
pub fn back(from: &Path, to: &Path) -> Result<Option<Undo>, String> {
    go(vec![(from.to_path_buf(), to.to_path_buf())], to.parent().unwrap_or(to).to_path_buf(), true, false)
}

/// What stands ready in the folder `stage` (made by Teka in the same drive) goes to `dest` in place of what is there: the
/// question has been asked already. The old files go into the Recycle Bin, the undo takes the new ones away.
pub fn settle(stage: &Path, dest: &Path) -> Result<Option<Undo>, String> {
    let all: Vec<PathBuf> = crate::model::kids(stage)?.into_iter().map(|e| e.path()).collect();
    go(into(all, dest), dest.to_path_buf(), true, true)
}

/// Old files that a download has put away: (into the bin, or nowhere). Downloads go one after another (`submit_net`).
static ASIDE: Mutex<(Vec<PathBuf>, Vec<PathBuf>)> = Mutex::new((Vec::new(), Vec::new()));

/// A finished file `new` takes the name of `old`, which goes into the Recycle Bin.
pub fn take_place(new: &Path, old: &Path) -> std::io::Result<()> {
    if !old.exists() {
        return std::fs::rename(new, old);
    }
    let kept = swap_in(new, old)?;
    let mut a = ASIDE.lock().unwrap_or_else(|e| e.into_inner());
    if kept { &mut a.0 } else { &mut a.1 }.push(old.to_path_buf());
    Ok(())
}

/// Runs a download and makes its undo: `work` returns what was not there before. What it had done before an error can be taken
/// back too (`PART`).
pub fn with_old_kept(work: impl FnOnce() -> Result<Vec<PathBuf>, String>) -> Result<Option<Undo>, String> {
    *ASIDE.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
    let since = SystemTime::now() - Duration::from_secs(2);
    let r = work();
    let (kept, lost) = std::mem::take(&mut *ASIDE.lock().unwrap_or_else(|e| e.into_inner()));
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
            *PART.lock().unwrap_or_else(|e| e.into_inner()) = undo;
            Err(e)
        }
        None => Ok(undo),
    }
}

/// `dest` — the folder that is shown and whose drive is looked at.
fn go(paths: Vec<(PathBuf, PathBuf)>, dest: PathBuf, mv: bool, staged: bool) -> Result<Option<Undo>, String> {
    let from = match paths.first().map(|p| &p.0) {
        // the temporary folder would say nothing
        Some(p) if crate::virtdrop::is_ours(p) => crate::i18n::t("інша програма").into(),
        p => p.and_then(|s| s.parent()).map(|d| d.display().to_string()).unwrap_or_default(),
    };
    let p = Progress::begin(if mv { Kind::Move } else { Kind::Copy }, from, dest.display().to_string());
    let mut run = Run { p: p.clone(), all: if staged { Some(Answer::Replace) } else { default_answer() }, all_lost: staged || default_answer().is_some(), all_own: staged, mv, came: HashSet::new(), errors: Vec::new(), pool: None, top_fail: Arc::default(), rm_dirs: Vec::new(), items: Vec::new(), links: Vec::new(), replace: Vec::new(), claimed: HashMap::new() };
    // what to move instantly (moving within a volume) and what to copy
    let (mut files, mut bytes) = (0u64, 0u64);
    for (s, _) in &paths {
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
                src: paths.first().map(|p| p.0.clone()).unwrap_or_default(),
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
        0 => paths.first().map_or(1, |(s, _)| crate::win::copy_threads_auto(s, &dest)),
        k => k as usize,
    }
    .clamp(1, 8);
    let n = if files > 1 { n } else { 1 };
    p.threads.store(n as u64, Ordering::Relaxed);
    // files of the same name go in turns: the second one finds the first whole in its place, is asked about, and what it takes
    // the place of gets into the Recycle Bin and comes back by the undo
    let mut turns: Vec<Vec<(PathBuf, PathBuf)>> = Vec::new();
    let (mut seen, mut times) = (HashSet::new(), HashMap::<String, usize>::new());
    for x in paths.into_iter().filter(|x| seen.insert(x.clone())) {
        let k = times.entry(low(&x.1)).or_default();
        if turns.len() <= *k {
            turns.push(Vec::new());
        }
        turns[*k].push(x);
        *k += 1;
    }
    let mut ids: HashMap<PathBuf, Option<(u32, u64)>> = HashMap::new();
    let mut id = |d: &Path| match ids.get(d) {
        Some(i) => *i,
        None => {
            let i = file_id(d);
            // one that is not there may be made on the way
            if i.is_some() {
                ids.insert(d.to_path_buf(), i);
            }
            i
        }
    };
    let mut undos = Vec::new();
    let mut in_two: Vec<(PathBuf, PathBuf)> = Vec::new();
    for turn in turns {
        if p.cancel.load(Ordering::Relaxed) {
            break;
        }
        if n > 1 {
            run.pool = Some(Pool::new(&p, n));
        }
        for (s, d) in &turn {
            if p.cancel.load(Ordering::Relaxed) {
                break;
            }
            let Some(name) = s.file_name() else { continue };
            let Some(dir) = d.parent() else { continue };
            // the numbers alone are not enough: on some servers the roots of two volumes have the same
            if mv && s.parent().is_some_and(|f| low(f) == low(dir) || d.exists() && id(f).map_or_else(|| one_folder(f, dir), |i| id(dir) == Some(i))) {
                continue; // moving into the same folder, also by another address of it — do nothing
            }
            let is_dir = s.is_dir();
            if Path::new(&low(dir)).starts_with(low(s)) || is_dir && !dir_link(s) && file_id(s).is_some_and(|i| dir.ancestors().any(|a| id(a) == Some(i))) {
                run.errors.push(crate::tr!("Не можна скопіювати «{}» саму в себе", s.display()));
                continue;
            }
            if !dir.exists() {
                let _ = std::fs::create_dir_all(dir);
            }
            let existed = d.exists();
            // folders are merged, files — a question
            let target = if is_dir && existed && !same_place(s, d) { Some(d.clone()) } else { resolve(&mut run, s, d.clone()) };
            let Some(t) = target else { continue };
            if mv && same_volume(s, &dest) && !t.exists() {
                *p.current.lock().unwrap_or_else(|e| e.into_inner()) = name.to_string_lossy().into_owned();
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
            run.links = way(s);
            copy_tree(&mut run, s, &t, mv, false);
        }
        if let Some(pool) = run.pool.take() {
            run.errors.extend(pool.finish());
        }
        let (kept, since) = replace_all(&mut run, n);
        // source folders of a move — only empty ones (a file that was not copied leaves its folder in place)
        let gone: Vec<PathBuf> = std::mem::take(&mut run.rm_dirs).into_iter().filter(|d| std::fs::remove_dir(d).is_ok()).collect();
        // the second copies of files that did not go: away first, or a folder coming back would meet its own files
        let mut lost: Vec<PathBuf> = Vec::new();
        let twice: Vec<(PathBuf, PathBuf)> = std::mem::take(&mut *p.twice.lock().unwrap_or_else(|e| e.into_inner())).into_iter().map(|(d, s, old)| {
            // the old version is nowhere: said at the end
            if old && !kept.iter().any(|k| k.to_string_lossy().to_lowercase() == d.to_string_lossy().to_lowercase()) {
                lost.push(d.clone());
            }
            in_two.push((s.clone(), d.clone()));
            (d, s)
        }).collect();
        let mut undo = undo_of(&std::mem::take(&mut run.items), mv && !staged, kept, since, gone);
        if !twice.is_empty() && !staged {
            let mut more = match undo.take() {
                Some(Undo::Steps(v)) => v,
                u => u.into_iter().collect(),
            };
            match more.last_mut() {
                _ if lost.is_empty() => {}
                Some(Undo::Lost(v)) => v.extend(lost),
                _ => more.push(Undo::Lost(lost)),
            }
            undo = Some(Undo::Steps(std::iter::once(Undo::Twice(twice)).chain(more).collect()));
        }
        undos.extend(undo);
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // the summary for the “Not everything was copied” window (not after a cancel: the user stopped it themselves)
    let failed = std::mem::take(&mut *p.failed.lock().unwrap_or_else(|e| e.into_inner()));
    if !p.cancel.load(Ordering::Relaxed) && !failed.is_empty() && !staged {
        let shown: Vec<String> = failed.iter().map(|(s, _, e)| crate::tr!("«{}»: {}", s.display(), e)).collect();
        let other = run.errors.iter().filter(|e| !shown.contains(e)).cloned().collect();
        *SUMMARY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Summary { mv, failed, other, twice: in_two });
    }
    repaint();
    if p.cancel.load(Ordering::Relaxed) && run.errors.is_empty() {
        run.errors.push(crate::i18n::t("Скасовано").into());
    }
    STOPPED.store(p.cancel.load(Ordering::Relaxed), Ordering::Relaxed);
    let undo = Undo::chain(undos);
    if !run.errors.is_empty() {
        *PART.lock().unwrap_or_else(|e| e.into_inner()) = undo;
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
    /// The new file is held by a program (an antivirus): the old one stays as it was; a read-only one is replaced when nothing is in the way.
    #[test]
    fn the_old_one_stays_until_the_new_one_is_there() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("teka-swap-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (new, old) = (d.join("x.teka-new"), d.join("x"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        let mut ro = std::fs::metadata(&old).unwrap().permissions();
        ro.set_readonly(true);
        std::fs::set_permissions(&old, ro).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&new).unwrap();
        assert!(super::swap_in(&new, &old).is_err());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
        assert!(std::fs::metadata(&old).unwrap().permissions().readonly() && new.exists());
        drop(held);
        assert!(!super::swap_in(&new, &old).unwrap());
        assert_eq!((std::fs::read_to_string(&old).unwrap(), new.exists()), ("new".into(), false));
        std::fs::remove_dir_all(&d).unwrap();
    }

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
                Undo::Copies { made: l, .. } if !mv => assert!(l.len() == 3 && l.contains(&b.join("d").join("sub")) && !l.contains(&b.join("d").join("x"))),
                // copied the first time, so all of them take the place of others now
                Undo::MoveBack(l) if mv => assert!(l.iter().all(|(n, f)| *f != a && !n.ends_with("mine") && *n != b.join("d"))),
                _ => panic!("another undo"),
            }
        }
        assert_eq!(std::fs::read_to_string(b.join("d").join("mine")).unwrap(), "mine");
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// What the copy has not made is not taken away by its undo; a link is copied as a folder, also one that leads back.
    #[test]
    fn links_and_a_folder_in_the_way() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-links-{}", std::process::id()));
        let (a, b, t) = (base.join("a"), base.join("b"), base.join("t"));
        for d in [&a, &b.join("x"), &t.join("in"), &a.join("sub")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("x"), "a file").unwrap();
        std::fs::write(b.join("x").join("mine"), "mine").unwrap();
        std::fs::write(t.join("in").join("f"), "f").unwrap();
        // a file over a folder: refused, and nothing to undo
        *PART.lock().unwrap_or_else(|e| e.into_inner()) = None;
        set_prefs(1, false, true, 1);
        let r = run(vec![a.join("x")], b.clone(), false);
        assert!(r.is_err() && PART.lock().unwrap_or_else(|e| e.into_inner()).take().is_none());
        assert_eq!(std::fs::read_to_string(b.join("x").join("mine")).unwrap(), "mine");
        // a link to a folder, and in the target one that leads back to it
        crate::tools::make_links(crate::tools::LinkKind::Junction, vec![t.clone()], a.clone()).unwrap();
        crate::tools::make_links(crate::tools::LinkKind::Junction, vec![a.clone()], t.clone()).unwrap();
        let r = run(vec![a.clone()], b.clone(), false);
        set_prefs(0, false, true, 0);
        let text = r.unwrap_err();
        assert!(text.contains("саму в себе") || !text.is_empty());
        let c = b.join("a");
        assert_eq!(std::fs::read_to_string(c.join("t").join("in").join("f")).unwrap(), "f");
        assert!(!dir_link(&c.join("t")) && dir_link(&a.join("t")) && t.join("in").join("f").exists());
        assert!(matches!(PART.lock().unwrap_or_else(|e| e.into_inner()).take(), Some(Undo::Copies { made: v, .. }) if v == [c]));
        for l in [a.join("t"), t.join("a")] {
            std::fs::remove_dir(l).unwrap();
        }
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
                if p.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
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
        assert!(matches!(undo, Some(Undo::Copies { made: ref v, .. }) if v.len() == 2));
        // renaming by hand in the replace dialog
        let h = std::thread::spawn(|| loop {
            if let Some(p) = current() {
                if p.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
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
                    if p.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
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
        assert!(!p.failure.lock().unwrap_or_else(|e| e.into_inner()).as_ref().unwrap().msg.is_empty());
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

/// Files that were lost although “done” was said, found by reading the code (0.56.5). “Another drive” is the same one by `\\?\`.
#[cfg(test)]
mod review {
    use super::*;
    fn base(n: &str) -> PathBuf {
        let b = std::env::temp_dir().join(format!("teka-review-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(&b).unwrap();
        b
    }
    fn other(p: &Path) -> PathBuf { PathBuf::from(format!("\\\\?\\{}", p.display())) }
    fn answerer(a: Answer, stop: Arc<AtomicBool>, n: Arc<AtomicU64>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || while !stop.load(Ordering::Relaxed) {
            if let Some(p) = current() {
                if p.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() { n.fetch_add(1, Ordering::Relaxed); p.answer(a, false); }
                if p.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some() { p.answer_error(OnError::Skip); }
            }
            std::thread::sleep(Duration::from_millis(5));
        })
    }
    fn go_with(a: Answer, paths: Vec<PathBuf>, to: PathBuf, mv: bool) -> (Result<Option<Undo>, String>, u64) {
        let (stop, n) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let h = answerer(a, stop.clone(), n.clone());
        let r = run(paths, to, mv);
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
        (r, n.load(Ordering::Relaxed))
    }

    #[test]
    fn r2_same_folder_two_addresses() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("alias");
        let f = b.join("a.txt");
        std::fs::write(&f, "only one").unwrap();
        let (r, asked) = go_with(Answer::Replace, vec![f.clone()], other(&b), true);
assert!(r.is_ok() && asked == 0);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "only one");
        // the folder into itself by the other address
        std::fs::create_dir_all(b.join("d")).unwrap();
        std::fs::write(b.join("d/x"), "x").unwrap();
        for mv in [true, false] {
            let (r, _) = go_with(Answer::Replace, vec![b.join("d")], other(&b.join("d")), mv);
            assert!(r.is_err() && b.join("d/x").exists() && !b.join("d/d").exists());
        }
        // a copy into the same folder: beside it
        let (r, asked) = go_with(Answer::Replace, vec![f.clone()], other(&b), false);
        assert!(r.is_ok() && asked == 0 && b.join("a (2).txt").exists() && f.exists());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn r3_second_replaces_first() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("second");
        for d in ["1", "2", "to"] { std::fs::create_dir_all(b.join(d)).unwrap(); }
        std::fs::write(b.join("1/a.txt"), "first").unwrap();
        std::fs::write(b.join("2/a.txt"), "second").unwrap();
        let (r, asked) = go_with(Answer::Replace, vec![b.join("1/a.txt"), b.join("2/a.txt")], b.join("to"), true);
        assert!(r.is_ok() && asked == 1);
        assert_eq!(std::fs::read_to_string(b.join("to/a.txt")).unwrap(), "second");
        // tests have no bin: the first one is named as lost, the second one goes back to where it was
        let Ok(Some(Undo::Steps(v))) = r else { panic!("{r:?}") };
        assert!(matches!(&v[0], Undo::MoveBack(m) if m[0] == (b.join("to/a.txt"), b.join("2"))), "{v:?}");
        assert!(matches!(v.last(), Some(Undo::Lost(l)) if *l == [b.join("to/a.txt")]), "{v:?}");
        // both stay
        std::fs::write(b.join("1/a.txt"), "first").unwrap();
        std::fs::write(b.join("2/A.txt"), "second").unwrap();
        std::fs::remove_file(b.join("to/a.txt")).unwrap();
        let (r, asked) = go_with(Answer::RenameNew, vec![b.join("1/a.txt"), b.join("2/A.txt")], b.join("to"), true);
        assert!(asked == 1 && b.join("to/a.txt").exists() && b.join("to/A (2).txt").exists());
        // a file of the user under the name that the second one had meanwhile, and a stop of an earlier copy
        std::fs::write(b.join("2/A (2).txt"), "mine").unwrap();
        STOPPED.store(true, Ordering::Relaxed);
        r.unwrap().unwrap().run().unwrap();
        assert_eq!(std::fs::read_to_string(b.join("2/A (2).txt")).unwrap(), "mine");
        assert_eq!((std::fs::read_to_string(b.join("1/a.txt")).unwrap().as_str(), std::fs::read_to_string(b.join("2/A.txt")).unwrap().as_str()), ("first", "second"));
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn r4_unreadable_folder() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("unread");
        let s = b.join("src").join("closed");
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(s.join("x"), "x").unwrap();
        std::fs::create_dir_all(b.join("to")).unwrap();
        let me = std::env::var("USERNAME").unwrap();
        let i = |a: &[&str]| std::process::Command::new("icacls").arg(&s).args(a).output().unwrap();
        i(&["/deny", &format!("{me}:(RD)")]);
        assert!(std::fs::read_dir(&s).is_err());
        let (r, _) = go_with(Answer::Skip, vec![b.join("src")], b.join("to"), false);
        assert!(r.is_err_and(|e| e.contains("closed")) && take_summary().is_some_and(|s| s.failed.len() == 1));
        std::fs::create_dir_all(b.join("mv")).unwrap();
        let (r, _) = go_with(Answer::Skip, vec![b.join("src")], other(&b.join("mv")), true);
        assert!(r.is_err() && s.exists() && take_summary().is_some());
        let f = crate::copyfilter::CopyFilter::new(false).collect(&[b.join("src")], &b.join("to"));
        assert!(f.is_err_and(|e| e.contains("closed")));
        i(&["/remove:d", &me]);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Two threads can both see no folder entry yet: the second file finds the first one finished.
    #[test]
    fn r6_flat_filtered_move() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("flat");
        let to = b.join("to");
        std::fs::create_dir_all(&to).unwrap();
        let mut v = Vec::new();
        for i in 0..8 {
            let p = b.join(format!("video{i}.mp4"));
            std::fs::write(&p, vec![b'v'; 20_000_000]).unwrap();
            v.push(p);
        }
        for f in 0..20 { for d in 0..2 {
            let p = b.join(format!("card{d}"));
            std::fs::create_dir_all(&p).unwrap();
            let p = p.join(format!("DSC_{f:04}.jpg"));
            std::fs::write(&p, vec![b'0' + d as u8; 1_000_000]).unwrap();
            v.push(p);
        } }
        THREADS.store(4, Ordering::Relaxed);
        let (r, asked) = go_with(Answer::Skip, v.clone(), other(&to), true);
        THREADS.store(0, Ordering::Relaxed);
        let left = v.iter().filter(|p| p.exists()).count();
        let there = std::fs::read_dir(&to).unwrap().count();
        let _ = r;
        assert_eq!((left, there, asked), (20, 28, 20));
        // two files that differ in nothing but the case of the name, one place still on its way
        let (r, _) = (0..1).map(|_| go_with(Answer::RenameNew, v.iter().filter(|p| p.exists()).cloned().collect(), other(&to), true)).next().unwrap();
        assert!(r.is_ok());
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 48);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn z1_two_folders_of_one_name() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("z1");
        for (f, t) in [("1/d/x", "one"), ("2/d/y", "two")] {
            std::fs::create_dir_all(b.join(f).parent().unwrap()).unwrap();
            std::fs::write(b.join(f), t).unwrap();
        }
        std::fs::create_dir_all(b.join("to")).unwrap();
        let (r, _) = go_with(Answer::Replace, vec![b.join("1/d"), b.join("2/d")], b.join("to"), false);
        let mut j = crate::jobs::Jobs::new(eframe::egui::Context::default());
        j.record("x", r.unwrap());
        let c = j.check(0);
        assert!(c.all && c.bin && c.last.is_empty() && c.changed.is_empty(), "{c:?}");
        // changed with the same length and date
        let f = b.join("1/d/x");
        let t = std::fs::metadata(&f).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(2300));
        std::fs::write(&f, "ONE").unwrap();
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        // touched only: the contents are the same
        std::fs::write(b.join("2/d/y"), "two").unwrap();
        assert_eq!(j.check(0).last, [b.join("to/d/x")]);
        let _ = std::fs::remove_dir_all(&b);
    }
    /// Files of one name and of different sizes, each in place of the one before: the original of what stands there is there.
    #[test]
    fn z3_last_one_only_when_it_is() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("z3");
        let v: Vec<PathBuf> = (1..4).map(|k| b.join(format!("{k}/a.txt"))).collect();
        for (k, p) in v.iter().enumerate() {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x".repeat(k + 1)).unwrap();
        }
        let to = b.join("to/a.txt");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        // the file that was there is in the bin; what came first failed or was replaced
        let item = |p: &PathBuf, fail: bool| Item { dst: to.clone(), src: p.clone(), replaced: true, fail: Arc::new(AtomicBool::new(fail)) };
        std::fs::copy(&v[1], &to).unwrap();
        let undo = undo_of(&[item(&v[0], false), item(&v[1], false), item(&v[2], true)], false, vec![to.clone()], SystemTime::now(), Vec::new());
        let mut j = crate::jobs::Jobs::new(eframe::egui::Context::default());
        j.record("x", undo);
        assert!(j.check(0).last.is_empty(), "{:?}", j.check(0));
        // the original of this very one goes: now it is the last
        std::fs::remove_file(&v[1]).unwrap();
        assert_eq!(j.check(0).last, [to.clone()]);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn z2_undo_of_a_replacing_move() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let b = base("z2");
        for (f, t) in [("1/a", "one"), ("2/a", "two"), ("0/b", "b")] {
            std::fs::create_dir_all(b.join(f).parent().unwrap()).unwrap();
            std::fs::write(b.join(f), t).unwrap();
        }
        std::fs::create_dir_all(b.join("to")).unwrap();
        // the order: 1/a, 2/a, 0/b
        let (r, _) = go_with(Answer::Replace, vec![b.join("1/a"), b.join("2/a"), b.join("0/b")], b.join("to"), true);
        let u = r.unwrap().unwrap();
        let (stop, q) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let (s2, q2) = (stop.clone(), q.clone());
        let h = std::thread::spawn(move || while !s2.load(Ordering::Relaxed) {
            if let Some(p) = current() {
                if p.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some() { q2.fetch_add(1, Ordering::Relaxed); p.answer_error(OnError::Skip); }
                if p.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() { q2.fetch_add(1, Ordering::Relaxed); p.answer(Answer::Skip, false); }
            }
            std::thread::sleep(Duration::from_millis(3));
        });
        let r = u.run();
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
assert_eq!(q.load(Ordering::Relaxed), 0);
        // the first one has been replaced past the bin (tests have none), and that is said
        assert!(r.is_err());
        assert_eq!((b.join("2/a").exists(), b.join("0/b").exists(), std::fs::read_dir(b.join("to")).unwrap().count()), (true, true, 0));
        let _ = std::fs::remove_dir_all(&b);
    }
}
