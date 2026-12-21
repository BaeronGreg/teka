//! Folder sizes: counted in a background thread, the results are cached. The main thread sets the wanted set of
//! folders (`set_wanted`); work on a folder that dropped out of the set is interrupted.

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
    /// Grows with every new result — to know when to update the lists.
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

    /// Whether it was counted longer than `age` ago (or not counted).
    pub fn older(&self, p: &Path, age: Duration) -> bool {
        self.st.0.lock().map_or(true, |s| s.cache.get(p).is_none_or(|x| x.1.elapsed() > age))
    }

    /// Forget the sizes — the next request counts anew.
    pub fn forget<'a>(&self, dirs: impl IntoIterator<Item = &'a PathBuf>) {
        if let Ok(mut s) = self.st.0.lock() {
            for d in dirs {
                s.cache.remove(d);
            }
        }
    }

    /// Keep in the cache only the folders for which `keep` says yes (0.46.7).
    pub fn retain(&self, keep: impl Fn(&Path) -> bool) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|d, _| keep(d));
        }
    }

    /// Whether there are new results since the previous call.
    pub fn take_changed(&mut self) -> bool {
        let v = self.version.load(Ordering::Relaxed);
        let ch = v != self.seen_version;
        self.seen_version = v;
        ch
    }

    /// Set the folders whose sizes are needed now (without those already counted).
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

    /// Drop the cache for folders that contain changed folders (themselves or their ancestors).
    pub fn invalidate(&self, changed: &HashSet<PathBuf>) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|k, _| !changed.iter().any(|c| c.starts_with(k)));
        }
    }

    /// Drop the cache for everything in `dir` (F5 refresh).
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
                        continue; // already counted while the set was being given again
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

/// Total size of the files in a folder (recursively, without following links/junctions). None — if the work was
/// cancelled.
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
