//! Власний рушій копіювання й переміщення (замість вікна Windows): прогрес із швидкістю й часом,
//! пауза, скасування, діалог «Файл уже існує».
//! Працює в потоці черги `jobs.rs`; головне вікно читає `current()` і показує прогрес і питання.
//! Файли — `CopyFileExW` (зберігає атрибути й час, звітує про прогрес); переміщення в межах тома —
//! миттєве перейменування.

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
    started: Instant,
    /// Час, проведений на паузі або в очікуванні відповіді (не рахується у швидкість).
    idle_ms: AtomicU64,
    pub conflict: Mutex<Option<Conflict>>,
    answer: Mutex<Option<(Answer, bool)>>,
    cv: Condvar,
    /// Власна назва для `Answer::RenameTo`.
    pub rename_to: Mutex<Option<String>>,
}

static CURRENT: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
/// «Налаштування → Копіювання»: типова відповідь на конфлікт (0 — питати) і зняття «лише читання».
static CONFLICT: AtomicU8 = AtomicU8::new(0);
static CLEAR_RO: AtomicBool = AtomicBool::new(false);

pub fn set_prefs(conflict: u8, clear_ro: bool) {
    CONFLICT.store(conflict, Ordering::Relaxed);
    CLEAR_RO.store(clear_ro, Ordering::Relaxed);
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

    pub fn answer(&self, a: Answer, all: bool) {
        *self.answer.lock().unwrap() = Some((a, all));
        *self.conflict.lock().unwrap() = None;
        self.cv.notify_all();
    }

    /// Байт за секунду (без пауз).
    pub fn speed(&self) -> f64 {
        let active = self.started.elapsed().as_millis() as u64 - self.idle_ms.load(Ordering::Relaxed).min(self.started.elapsed().as_millis() as u64);
        if active < 300 {
            return 0.0;
        }
        self.done.load(Ordering::Relaxed) as f64 / (active as f64 / 1000.0)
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
            self.idle_ms.fetch_add(100, Ordering::Relaxed);
        }
    }
}

struct Run {
    p: Arc<Progress>,
    /// Рішення «для всіх».
    all: Option<Answer>,
    errors: Vec<String>,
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
    base: u64,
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
    cb.p.done.store(cb.base + transferred as u64, Ordering::Relaxed);
    cb.p.wait_if_paused();
    if cb.p.cancel.load(Ordering::Relaxed) {
        1 // PROGRESS_CANCEL
    } else {
        0 // PROGRESS_CONTINUE
    }
}

fn copy_file(run: &mut Run, src: &Path, dst: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::CopyFileExW;
    *run.p.current.lock().unwrap() = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let base = run.p.done.load(Ordering::Relaxed);
    let cb = Cb { p: run.p.clone(), base };
    let ok = unsafe { CopyFileExW(wide(src).as_ptr(), wide(dst).as_ptr(), Some(progress_cb), &cb as *const Cb as *const _, std::ptr::null_mut(), 0) } != 0;
    run.p.done.store(base + size, Ordering::Relaxed);
    run.p.files_done.fetch_add(1, Ordering::Relaxed);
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
    if !ok && !run.p.cancel.load(Ordering::Relaxed) {
        let e = std::io::Error::last_os_error();
        run.errors.push(format!("«{}»: {}", src.display(), crate::model::io_err(&e)));
    }
    ok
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
            let _ = std::fs::remove_dir(src);
        }
        all_ok
    } else {
        let ok = copy_file(run, src, dst);
        if mv && ok {
            let _ = std::fs::remove_file(src);
        }
        ok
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
        started: Instant::now(),
        idle_ms: AtomicU64::new(0),
        conflict: Mutex::new(None),
        answer: Mutex::new(None),
        rename_to: Mutex::new(None),
        cv: Condvar::new(),
    });
    *CURRENT.lock().unwrap() = Some(p.clone());
    repaint();
    let mut run = Run { p: p.clone(), all: default_answer(), errors: Vec::new() };
    // що переносити миттєво (переміщення в межах тома), а що копіювати
    let (mut files, mut bytes) = (0u64, 0u64);
    for s in &paths {
        if !(mv && same_volume(s, &dest)) {
            scan(s, &mut files, &mut bytes);
        }
    }
    p.files_total.store(files, Ordering::Relaxed);
    p.total.store(bytes, Ordering::Relaxed);
    let mut created: Vec<PathBuf> = Vec::new();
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
        let ok = copy_tree(&mut run, s, &t, mv);
        if mv {
            if ok {
                moved.push((t, s.parent().unwrap_or(Path::new("")).to_path_buf()));
            }
        } else if new_top {
            created.push(t);
        }
    }
    *CURRENT.lock().unwrap() = None;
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
        set_prefs(2, true);
        let r = run(vec![a.join("1.txt"), ro.clone()], b.clone(), false);
        set_prefs(0, false);
        r.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1.txt")).unwrap(), "старий");
        assert!(!std::fs::metadata(b.join("ro.txt")).unwrap().permissions().readonly());
        // «перейменовувати новий»
        set_prefs(3, false);
        let r = run(vec![a.join("1.txt")], b.clone(), false);
        set_prefs(0, false);
        r.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("1 (2).txt")).unwrap(), "новий");
        let mut pm = std::fs::metadata(&ro).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        pm.set_readonly(false);
        std::fs::set_permissions(&ro, pm).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
