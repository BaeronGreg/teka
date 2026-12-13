//! Розміри тек: обчислюються у фоновому потоці, результати кешуються.
//! Головний потік задає «бажаний» набір тек (`set_wanted`); робота над текою, що випала з набору, переривається.

use std::collections::{HashMap, HashSet, VecDeque};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

#[derive(Default)]
struct State {
    queue: VecDeque<PathBuf>,
    wanted: HashSet<PathBuf>,
    cache: HashMap<PathBuf, (u64, Instant)>,
}

pub struct DirSizes {
    st: Arc<(Mutex<State>, Condvar)>,
    /// Збільшується з кожним новим результатом — щоб знати, коли оновити списки.
    pub version: Arc<AtomicU64>,
    seen_version: u64,
}

impl DirSizes {
    pub fn new(ctx: egui::Context) -> Self {
        let st: Arc<(Mutex<State>, Condvar)> = Arc::default();
        let version = Arc::new(AtomicU64::new(0));
        let (st2, v2) = (st.clone(), version.clone());
        std::thread::Builder::new()
            .name("dir-sizes".into())
            .spawn(move || worker(st2, v2, ctx))
            .expect("thread");
        DirSizes { st, version, seen_version: 0 }
    }

    pub fn get(&self, p: &Path) -> Option<u64> {
        self.st.0.lock().ok()?.cache.get(p).map(|x| x.0)
    }

    /// Чи пораховано давніше ніж `age` тому (або не пораховано).
    pub fn older(&self, p: &Path, age: Duration) -> bool {
        self.st.0.lock().map_or(true, |s| s.cache.get(p).is_none_or(|x| x.1.elapsed() > age))
    }

    /// Забути розміри — наступний запит порахує заново.
    pub fn forget<'a>(&self, dirs: impl IntoIterator<Item = &'a PathBuf>) {
        if let Ok(mut s) = self.st.0.lock() {
            for d in dirs {
                s.cache.remove(d);
            }
        }
    }

    /// Лишити в кеші лише теки, для яких `keep` — так (0.46.7).
    pub fn retain(&self, keep: impl Fn(&Path) -> bool) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|d, _| keep(d));
        }
    }

    /// Чи є нові результати з минулого виклику.
    pub fn take_changed(&mut self) -> bool {
        let v = self.version.load(Ordering::Relaxed);
        let ch = v != self.seen_version;
        self.seen_version = v;
        ch
    }

    /// Задати набір тек, розміри яких зараз потрібні (без уже обчислених).
    pub fn set_wanted(&self, dirs: Vec<PathBuf>) {
        let (m, cv) = &*self.st;
        let mut s = m.lock().unwrap();
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !s.cache.contains_key(d)).collect();
        s.wanted = dirs.iter().cloned().collect();
        s.queue = dirs.into();
        cv.notify_all();
    }

    pub fn is_wanted(&self, p: &Path) -> bool {
        self.st.0.lock().map(|s| s.wanted.contains(p)).unwrap_or(false)
    }

    /// Скинути кеш для тек, що містять змінені теки (вони самі або їхні предки).
    pub fn invalidate(&self, changed: &HashSet<PathBuf>) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|k, _| !changed.iter().any(|c| c.starts_with(k)));
        }
    }

    /// Скинути кеш для всього, що лежить у `dir` (оновлення F5).
    pub fn clear_under(&self, dir: &Path) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|k, _| !k.starts_with(dir) && !dir.starts_with(k));
        }
    }
}

fn worker(st: Arc<(Mutex<State>, Condvar)>, version: Arc<AtomicU64>, ctx: egui::Context) {
    let (m, cv) = &*st;
    loop {
        let job = {
            let mut s = m.lock().unwrap();
            loop {
                if let Some(j) = s.queue.pop_front() {
                    if s.cache.contains_key(&j) {
                        continue; // уже пораховано, поки набір задавали знову
                    }
                    break j;
                }
                s = cv.wait(s).unwrap();
            }
        };
        let still_wanted = || m.lock().map(|s| s.wanted.contains(&job)).unwrap_or(false);
        if let Some(total) = dir_size(&job, &still_wanted) {
            let mut s = m.lock().unwrap();
            s.wanted.remove(&job);
            s.cache.insert(job, (total, Instant::now()));
            drop(s);
            version.fetch_add(1, Ordering::Relaxed);
            ctx.request_repaint();
        }
    }
}

/// Сумарний розмір файлів у теці (рекурсивно, без переходу за посиланнями/junction).
/// None — якщо роботу скасовано.
fn dir_size(root: &Path, still_wanted: &dyn Fn() -> bool) -> Option<u64> {
    const REPARSE: u32 = 0x400;
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    let mut n = 0u32;
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            n += 1;
            if n % 2048 == 0 && !still_wanted() {
                return None;
            }
            let Ok(md) = e.metadata() else { continue };
            let a = md.file_attributes();
            if a & 0x10 != 0 {
                if a & REPARSE == 0 {
                    stack.push(e.path());
                }
            } else {
                total += md.len();
            }
        }
    }
    Some(total)
}
