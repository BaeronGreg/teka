//! Власний рушій копіювання й переміщення (замість вікна Windows): прогрес із швидкістю й часом,
//! пауза, скасування, діалог «Файл уже існує».
//! Працює в потоці черги `jobs.rs`; головне вікно читає `current()` і показує прогрес і питання.
//! Файли — `CopyFileExW` (зберігає атрибути й час, звітує про прогрес); переміщення в межах тома —
//! миттєве перейменування.
//! Пришвидшення (0.46.16): великі файли (від 256 МБ) — без кешу Windows (`COPY_FILE_NO_BUFFERING`),
//! між SSD і мережевими теками — кілька файлів водночас (`Pool`, `win::copy_threads_auto`). Питання про
//! конфлікти лишаються в потоці черги: він вирішує, куди класти файл, а копіюють потоки пулу.
//! Помилки (0.46.16): файл, що не скопіювався, — питання «Повторити / Пропустити / Пропускати всі такі /
//! Скасувати» (`Failure`, одне водночас — `ask_lock`; «Повторити» повторює й файли інших потоків, що впали
//! тим часом); перед стартом — перевірка вільного місця; пропущені файли — у підсумок (`take_summary`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::jobs::Undo;
use crate::win::wide;

/// Що робити з файлом, який уже є.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer {
    Replace,
    Skip,
    /// Нова копія отримає назву «назва (2).ext».
    RenameNew,
    /// Замінити, лише якщо новий файл новіший.
    KeepNewer,
    /// Нова копія отримає назву з `Progress::rename_to` (ручне перейменування).
    RenameTo,
    Cancel,
}

/// Що робити з файлом, який не вдалося скопіювати.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OnError {
    Retry,
    Skip,
    /// Пропускати всі файли з тією самою причиною (кодом помилки).
    SkipAll,
    Cancel,
}

/// Питання «не вдалося скопіювати» (`space` — перед стартом: не вистачає місця).
#[derive(Clone)]
pub struct Failure {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub msg: String,
    pub code: i32,
    pub space: bool,
}

/// Підсумок операції з пропущеними файлами: (звідки, куди, причина) і інші помилки.
pub struct Summary {
    pub mv: bool,
    pub failed: Vec<(PathBuf, PathBuf, String)>,
    pub other: Vec<String>,
}

static SUMMARY: Mutex<Option<Summary>> = Mutex::new(None);

/// Підсумок останньої операції, якщо щось пропущено (забирається один раз — для вікна підсумку).
pub fn take_summary() -> Option<Summary> {
    SUMMARY.lock().unwrap().take()
}

/// Питання про конфлікт назв.
#[derive(Clone)]
pub struct Conflict {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub src_size: u64,
    pub dst_size: u64,
    pub src_time: Option<SystemTime>,
    pub dst_time: Option<SystemTime>,
}

pub struct Progress {
    pub mv: bool,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub files_total: AtomicU64,
    pub files_done: AtomicU64,
    pub paused: AtomicBool,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    /// Файли, що копіюються зараз (у кількох потоках — кілька).
    pub active: Mutex<Vec<String>>,
    /// Скільки потоків копіюють (1 — по одному файлу).
    pub threads: AtomicU64,
    /// Звідки й куди (для вікна прогресу).
    pub from: String,
    pub to: String,
    started: Instant,
    /// Час, проведений на паузі або в очікуванні відповіді (не рахується у швидкість).
    idle_ms: AtomicU64,
    /// Мітка (мс від початку) останнього обліку паузи: кілька потоків на паузі рахують час один раз.
    idle_mark: AtomicU64,
    /// Остання швидкість поза паузою (біти f64): на паузі час простою додається стрибками, і швидкість «повзала» б.
    last_speed: AtomicU64,
    pub conflict: Mutex<Option<Conflict>>,
    answer: Mutex<Option<(Answer, bool)>>,
    cv: Condvar,
    /// Власна назва для `Answer::RenameTo`.
    pub rename_to: Mutex<Option<String>>,
    /// Питання про помилку й відповідь на нього (своя `Condvar`: одна змінна умови — один м'ютекс).
    pub failure: Mutex<Option<Failure>>,
    err_answer: Mutex<Option<OnError>>,
    err_cv: Condvar,
    /// Одне питання про помилку водночас (потоки пулу чекають черги).
    ask_lock: Mutex<()>,
    /// Лічильник відповідей і остання відповідь: потік, що впав, поки питали інший, повторює без питання.
    err_gen: AtomicU64,
    last_err: AtomicU8,
    /// Коди помилок, які вирішено пропускати («Пропускати всі такі»).
    skip_codes: Mutex<Vec<i32>>,
    /// Пропущені файли: (звідки, куди, причина).
    pub failed: Mutex<Vec<(PathBuf, PathBuf, String)>>,
}

static CURRENT: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
/// «Налаштування → Копіювання»: типова відповідь на конфлікт (0 — питати) і зняття «лише читання».
static CONFLICT: AtomicU8 = AtomicU8::new(0);
static CLEAR_RO: AtomicBool = AtomicBool::new(false);
/// Великі файли без кешу Windows.
static UNBUFFERED: AtomicBool = AtomicBool::new(true);
/// Скільки файлів копіювати водночас: 0 — залежно від дисків, 1 — по одному, 2…8.
static THREADS: AtomicU8 = AtomicU8::new(0);
/// Поріг для копіювання без кешу.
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

/// Контекст для перемальовування вікна з потоку копіювання.
pub fn set_ctx(ctx: eframe::egui::Context) {
    let _ = CTX.set(ctx);
}

fn repaint() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Поточна операція (для рядка стану й діалогу).
/// Тести, що запускають `run`, не можуть іти паралельно: `CURRENT` один на процес.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn current() -> Option<Arc<Progress>> {
    CURRENT.lock().unwrap().clone()
}

impl Progress {
    /// Відповісти на питання про конфлікт (`all` — для всіх наступних).
    /// Відповідь «перейменувати новий на …» з власною назвою.
    pub fn answer_rename(&self, name: String) {
        *self.rename_to.lock().unwrap() = Some(name);
        self.answer(Answer::RenameTo, false);
    }

    /// Відповісти на питання про помилку.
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

    /// Байт за секунду (без пауз).
    /// Копіювання стоїть: пауза або питання «файл уже існує».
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

    /// Залишилось секунд (оцінка).
    pub fn eta(&self) -> Option<u64> {
        let s = self.speed();
        (s > 1.0).then(|| ((self.total.load(Ordering::Relaxed).saturating_sub(self.done.load(Ordering::Relaxed))) as f64 / s) as u64)
    }

    fn wait_if_paused(&self) {
        while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            // кожен потік додає лише час від попередньої мітки будь-якого потоку
            let now = self.started.elapsed().as_millis() as u64;
            let prev = self.idle_mark.swap(now, Ordering::Relaxed);
            self.idle_ms.fetch_add(now.saturating_sub(prev).min(150), Ordering::Relaxed);
        }
    }
}

struct Run {
    p: Arc<Progress>,
    /// Рішення «для всіх».
    all: Option<Answer>,
    errors: Vec<String>,
    /// Потоки копіювання (None — копіювати тут, по одному файлу).
    pool: Option<Pool>,
    /// Позначка «щось не вдалося» для поточного елемента верхнього рівня (пул ставить її пізніше).
    top_fail: Arc<AtomicBool>,
    /// Теки-джерела переміщення: прибираються в кінці, коли пул докопіює (порожні — `remove_dir`).
    rm_dirs: Vec<PathBuf>,
}

/// Файл для потоку пулу.
struct Task {
    src: PathBuf,
    dst: PathBuf,
    mv: bool,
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
                        match copy_one(&p, &t.src, &t.dst) {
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

    /// Дочекатися всіх файлів; помилки потоків.
    fn finish(mut self) -> Vec<String> {
        drop(self.tx.take());
        for h in self.hs.drain(..) {
            let _ = h.join();
        }
        std::mem::take(&mut *self.errors.lock().unwrap())
    }
}

/// Спитати, що робити з помилкою, і дочекатися відповіді (або скасування).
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

/// Вільна назва: «назва (2).ext», «назва (3).ext»…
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
    /// Скільки байтів цього файлу вже враховано в `done`.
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
        std::thread::sleep(Duration::from_millis(25)); // перевірка вікна ходу: штучно повільне копіювання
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

/// Скопіювати один файл (у будь-якому потоці). None — вдалося; Some("") — скасовано; інакше текст помилки.
fn copy_one(p: &Arc<Progress>, src: &Path, dst: &Path) -> Option<String> {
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
    // великі файли — без кешу Windows (COPY_FILE_NO_BUFFERING): не витісняють з пам'яті все інше й ідуть рівніше
    let big = UNBUFFERED.load(Ordering::Relaxed) && size >= BIG;
    let undo = |counted: u64| {
        p.done.fetch_sub(counted.min(p.done.load(Ordering::Relaxed)), Ordering::Relaxed);
    };
    let (ok, err, counted) = loop {
        let (mut ok, mut err, mut counted) = attempt(if big { 0x1000 } else { 0 });
        if !ok && big && !p.cancel.load(Ordering::Relaxed) {
            // деякі файлові системи й мережеві теки не вміють без кешу — ще раз звичайно
            undo(counted);
            (ok, err, counted) = attempt(0);
        }
        if ok || p.cancel.load(Ordering::Relaxed) {
            break (ok, err, counted);
        }
        // не вдалося: спитати (одне питання водночас); якщо тим часом на іншу помилку відповіли
        // «Повторити» (напр. звільнили місце), повторити й цей файл без нового питання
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
        Some(format!("«{}»: {}", src.display(), crate::model::io_err(&err)))
    }
}

/// Файл: у пул (якщо є) або тут же. Під час переміщення джерело видаляється після вдалого копіювання.
fn copy_file(run: &mut Run, src: &Path, dst: &Path, mv: bool) -> bool {
    if let Some(tx) = run.pool.as_ref().and_then(|p| p.tx.as_ref()) {
        let _ = tx.send(Task { src: src.to_path_buf(), dst: dst.to_path_buf(), mv, fail: run.top_fail.clone() });
        return true;
    }
    match copy_one(&run.p, src, dst) {
        None => {
            if mv {
                let _ = std::fs::remove_file(src);
            }
            true
        }
        Some(e) => {
            if !e.is_empty() {
                run.errors.push(e);
            }
            false
        }
    }
}

/// Куди класти файл з урахуванням конфлікту; None — пропустити.
fn resolve(run: &mut Run, src: &Path, dst: PathBuf) -> Option<PathBuf> {
    if !dst.exists() {
        return Some(dst);
    }
    if src == dst {
        return Some(unique_name(&dst)); // копія в ту саму теку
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
            let t = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            (t(src) > t(&dst)).then_some(dst)
        }
        Answer::Skip | Answer::Cancel => None,
    }
}

/// Скопіювати (або перемістити копіюванням) дерево; повертає, чи вдалося все.
fn copy_tree(run: &mut Run, src: &Path, dst: &Path, mv: bool) -> bool {
    if run.p.cancel.load(Ordering::Relaxed) {
        return false;
    }
    let is_dir = std::fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false);
    if is_dir {
        if let Err(e) = std::fs::create_dir_all(dst) {
            run.errors.push(format!("«{}»: {}", dst.display(), crate::model::io_err(&e)));
            return false;
        }
        let mut all_ok = true;
        if let Ok(rd) = std::fs::read_dir(src) {
            for e in rd.flatten() {
                let s = e.path();
                let d = dst.join(e.file_name());
                let sub_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let target = if sub_dir { Some(d) } else { resolve(run, &s, d) };
                match target {
                    Some(t) => all_ok &= copy_tree(run, &s, &t, mv),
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
        if mv && all_ok {
            run.rm_dirs.push(src.to_path_buf()); // після вмісту — порядок «спершу вкладені»
        }
        all_ok
    } else {
        copy_file(run, src, dst, mv)
    }
}

fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase());
    root(a).is_some() && root(a) == root(b)
}

/// Копіювати або перемістити `paths` у теку `dest`. Повертає відміну (для журналу).
pub fn run(paths: Vec<PathBuf>, dest: PathBuf, mv: bool) -> Result<Option<Undo>, String> {
    let p = Arc::new(Progress {
        mv,
        total: AtomicU64::new(0),
        done: AtomicU64::new(0),
        files_total: AtomicU64::new(0),
        files_done: AtomicU64::new(0),
        paused: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
        current: Mutex::new("підрахунок…".into()),
        active: Mutex::new(Vec::new()),
        threads: AtomicU64::new(1),
        from: paths.first().and_then(|s| s.parent()).map(|d| d.display().to_string()).unwrap_or_default(),
        to: dest.display().to_string(),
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
    let mut run = Run { p: p.clone(), all: default_answer(), errors: Vec::new(), pool: None, top_fail: Arc::default(), rm_dirs: Vec::new() };
    // що переносити миттєво (переміщення в межах тома), а що копіювати
    let (mut files, mut bytes) = (0u64, 0u64);
    for s in &paths {
        if !(mv && same_volume(s, &dest)) {
            scan(s, &mut files, &mut bytes);
        }
    }
    p.files_total.store(files, Ordering::Relaxed);
    p.total.store(bytes, Ordering::Relaxed);
    // вільне місце — до початку, а не на 90 % (заміна наявних файлів звільнить трохи, тож це лише попередження)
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
                break; // «Копіювати все одно» або скасування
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
    let mut created: Vec<PathBuf> = Vec::new();
    // переміщене: (куди, звідки, чи вдалося тут, позначка помилок пулу)
    let mut moved_pending: Vec<(PathBuf, PathBuf, bool, Arc<AtomicBool>)> = Vec::new();
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for s in &paths {
        if p.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(name) = s.file_name() else { continue };
        let d = dest.join(name);
        if mv && s.parent() == Some(dest.as_path()) {
            continue; // переміщення в ту саму теку — нічого не робити
        }
        if dest.starts_with(s) {
            run.errors.push(format!("Не можна скопіювати «{}» саму в себе", s.display()));
            continue;
        }
        let is_dir = s.is_dir();
        let existed = d.exists();
        // теки зливаються, файли — питання
        let target = if is_dir && existed && s != &d { Some(d.clone()) } else { resolve(&mut run, s, d.clone()) };
        let Some(t) = target else { continue };
        if mv && same_volume(s, &dest) && !t.exists() {
            *p.current.lock().unwrap() = name.to_string_lossy().into_owned();
            match std::fs::rename(s, &t) {
                Ok(()) => {
                    moved.push((t, s.parent().unwrap_or(Path::new("")).to_path_buf()));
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
        if t.exists() && !is_dir {
            // замінюємо існуючий файл
        }
        let new_top = !t.exists();
        run.top_fail = Arc::default();
        let ok = copy_tree(&mut run, s, &t, mv);
        if mv {
            moved_pending.push((t, s.parent().unwrap_or(Path::new("")).to_path_buf(), ok, run.top_fail.clone()));
        } else if new_top {
            created.push(t);
        }
    }
    if let Some(pool) = run.pool.take() {
        run.errors.extend(pool.finish());
    }
    // теки-джерела переміщення — лише порожні (файл, що не скопіювався, лишає теку на місці)
    for d in &run.rm_dirs {
        let _ = std::fs::remove_dir(d);
    }
    for (t, from, ok, fail) in moved_pending {
        if ok && !fail.load(Ordering::Relaxed) {
            moved.push((t, from));
        }
    }
    *CURRENT.lock().unwrap() = None;
    // підсумок для вікна «Не все скопійовано» (після скасування — ні: користувач сам зупинив)
    let failed = std::mem::take(&mut *p.failed.lock().unwrap());
    if !p.cancel.load(Ordering::Relaxed) && !failed.is_empty() {
        let shown: Vec<String> = failed.iter().map(|(s, _, e)| format!("«{}»: {}", s.display(), e)).collect();
        let other = run.errors.iter().filter(|e| !shown.contains(e)).cloned().collect();
        *SUMMARY.lock().unwrap() = Some(Summary { mv, failed, other });
    }
    repaint();
    if p.cancel.load(Ordering::Relaxed) && run.errors.is_empty() {
        run.errors.push("Скасовано".into());
    }
    if !run.errors.is_empty() {
        let n = run.errors.len();
        let first: Vec<String> = run.errors.into_iter().take(3).collect();
        return Err(if n > 3 { format!("{} … і ще {} помилок", first.join("; "), n - 3) } else { first.join("; ") });
    }
    Ok(if mv {
        (!moved.is_empty()).then_some(Undo::MoveBack(moved))
    } else {
        (!created.is_empty()).then_some(Undo::Recycle(created))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // конфлікт: відповідаємо з іншого потоку «перейменувати»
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
        // ручне перейменування в діалозі заміни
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
        // копія в ту саму теку
        run(vec![a.join("1.txt")], a.clone(), false).unwrap();
        assert!(a.join("1 (2).txt").exists());
        // переміщення в межах тома — перейменуванням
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
        // відповідач: чекає питання про помилку й відповідає по черзі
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
        // 1) файл зайнятий (без спільного доступу) → питання → звільнили → «Повторити» → скопійовано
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
        // 2) знову зайнятий → «Пропустити» → помилка й підсумок з цим файлом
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
        // «пропускати» — без діалогу; знімати «лише читання»
        set_prefs(2, true, true, 0);
        let r = run(vec![a.join("1.txt"), ro.clone()], b.clone(), false);
        set_prefs(0, false, true, 0);
        r.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1.txt")).unwrap(), "старий");
        assert!(!std::fs::metadata(b.join("ro.txt")).unwrap().permissions().readonly());
        // «перейменовувати новий»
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

    /// Замір швидкості (не входить у звичайні тести): TEKA_BENCH_SRC=<тека> TEKA_BENCH_DST=<тека>
    /// cargo test --release bench_copy -- --ignored --nocapture. Копіює вміст SRC у DST (типові налаштування).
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
