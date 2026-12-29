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
    /// Folders left half-way (the user went to the other pane): counted on from there, not from the start.
    paused: HashMap<PathBuf, Part>,
}

/// What is counted of a folder so far, and its subfolders not looked into yet.
struct Part {
    total: u64,
    stack: Vec<PathBuf>,
    /// When the count began.
    since: Instant,
}

/// A count begun longer ago than this is not gone on with: the files may be others by now.
const KEEP_PART: Duration = Duration::from_secs(900);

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
                s.paused.remove(d);
            }
        }
    }

    /// Keep in the cache only the folders for which `keep` says yes (0.46.7).
    pub fn retain(&self, keep: impl Fn(&Path) -> bool) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|d, _| keep(d));
            s.paused.retain(|d, _| keep(d));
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
        let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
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
            s.paused.retain(|k, _| !changed.iter().any(|c| c.starts_with(k)));
        }
    }

    /// Drop the cache for everything in `dir` (F5 refresh).
    pub fn clear_under(&self, dir: &Path) {
        if let Ok(mut s) = self.st.0.lock() {
            s.cache.retain(|k, _| !k.starts_with(dir) && !dir.starts_with(k));
            s.paused.retain(|k, _| !k.starts_with(dir) && !dir.starts_with(k));
        }
    }
}

fn worker(st: Arc<(Mutex<State>, Condvar)>, version: Arc<AtomicU64>, ctx: egui::Context) {
    let (m, cv) = &*st;
    loop {
        let (job, part) = {
            let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = s.queue.pop_front() {
                    if s.cache.contains_key(&j) {
                        continue; // already counted while the set was being given again
                    }
                    let part = s.paused.remove(&j).filter(|p| p.since.elapsed() < KEEP_PART);
                    let part = part.unwrap_or_else(|| Part { total: 0, stack: vec![j.clone()], since: Instant::now() });
                    break (j, part);
                }
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        let still_wanted = || m.lock().map(|s| s.wanted.contains(&job)).unwrap_or(false);
        match dir_size(part, &still_wanted) {
            Ok(total) => {
                let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
                s.wanted.remove(&job);
                s.cache.insert(job, (total, Instant::now()));
                drop(s);
                version.fetch_add(1, Ordering::Relaxed);
                ctx.request_repaint();
            }
            Err(part) => {
                m.lock().unwrap_or_else(|e| e.into_inner()).paused.insert(job, part);
            }
        }
    }
}

/// Total size of the files in a folder (recursively, without following links/junctions). `Err` — the work was
/// interrupted: what is left of it. The folder being read at that moment is read anew as a whole.
fn dir_size(part: Part, still_wanted: &dyn Fn() -> bool) -> Result<u64, Part> {
    const REPARSE: u32 = 0x400;
    const STEP: u32 = if cfg!(test) { 4 } else { 2048 };
    let Part { mut total, mut stack, since } = part;
    let mut n = 0u32;
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let before = (total, stack.len());
        for e in rd.flatten() {
            n += 1;
            if n % STEP == 0 && !still_wanted() {
                stack.truncate(before.1);
                stack.push(d);
                return Err(Part { total: before.0, stack, since });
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
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A count that is interrupted again and again comes to the same sum and does not start anew.
    #[test]
    fn counted_on_after_a_break() {
        let root = std::env::temp_dir().join(format!("teka-sizes-{}", std::process::id()));
        for d in 0..10 {
            let p = root.join(format!("d{d}")).join("in");
            std::fs::create_dir_all(&p).unwrap();
            for f in 0..3 {
                std::fs::write(p.join(f.to_string()), vec![0u8; 100 + d]).unwrap();
            }
        }
        let whole = (0..10).map(|d| 3 * (100 + d as u64)).sum::<u64>();
        let new = || Part { total: 0, stack: vec![root.clone()], since: Instant::now() };
        assert_eq!(dir_size(new(), &|| true).ok(), Some(whole));
        let (mut part, mut breaks, mut last) = (new(), 0, 0);
        let sum = loop {
            // every fourth question is answered with “no longer needed”
            let asked = Cell::new(0);
            let wanted = || {
                asked.set(asked.get() + 1);
                asked.get() < 4
            };
            match dir_size(part, &wanted) {
                Ok(t) => break t,
                Err(p) => {
                    assert!(p.total >= last, "started anew");
                    last = p.total;
                    part = p;
                }
            }
            breaks += 1;
            assert!(breaks < 50, "never comes to the end");
        };
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(sum, whole);
        assert!(breaks > 1 && last > 0);
    }
}
