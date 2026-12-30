//! Thumbnails and big images of files through Windows (IShellItemImageFactory) in a background thread. The cache key
//! is (path, size, modification time), so a changed file gets a new thumbnail by itself.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};

type Key = (PathBuf, u32, u64);
type Img = Option<(usize, usize, Vec<u8>, bool)>;

#[derive(Default)]
struct State {
    queue: Vec<Key>,
    /// The last field: whether this is the answer, or only the icon until the thumbnail is ready.
    done: Vec<(Key, Img, bool)>,
}

pub struct Thumbs {
    st: Arc<(Mutex<State>, Condvar)>,
    /// The texture and the number of the frame when it was last shown.
    tex: HashMap<Key, (Option<TextureHandle>, u64)>,
    /// Ready but not yet turned into textures (no more than `PER_FRAME` per frame).
    ready: std::collections::VecDeque<(Key, Img, bool)>,
    frame: u64,
    pending: HashSet<Key>,
}

const MAX_QUEUE: usize = 300;
const MAX_CACHE: usize = 1500;
/// After an overflow this many of the last shown ones stay.
const KEEP_CACHE: usize = 1000;
const PER_FRAME: usize = 6;

pub fn mtime_key(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

impl Thumbs {
    pub fn new(ctx: egui::Context) -> Self {
        let st: Arc<(Mutex<State>, Condvar)> = Arc::default();
        let st2 = st.clone();
        std::thread::Builder::new()
            .name("thumbs".into())
            .spawn(move || worker(st2, ctx))
            .expect("thread");
        Thumbs { st, tex: HashMap::new(), ready: Default::default(), frame: 0, pending: HashSet::new() }
    }

    /// Take the ready results and load the textures (once per frame).
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        self.ready.extend(std::mem::take(&mut self.st.0.lock().unwrap_or_else(|e| e.into_inner()).done));
        for _ in 0..PER_FRAME {
            let Some((k, img, last)) = self.ready.pop_front() else { break };
            // (the key of an icon shown meanwhile stays in `pending`: the thumbnail is still asked for)
            if last {
                self.pending.remove(&k);
            }
            let t = img.map(|(w, h, px, premul)| {
                let ci = if premul {
                    ColorImage::from_rgba_premultiplied([w, h], &px)
                } else {
                    ColorImage::from_rgba_unmultiplied([w, h], &px)
                };
                ctx.load_texture(format!("thumb:{}:{}", k.0.display(), k.1), ci, TextureOptions::LINEAR)
            });
            self.tex.insert(k, (t, self.frame));
        }
        if !self.ready.is_empty() {
            ctx.request_repaint();
        }
        // remove those not shown for long instead of all at once: visible thumbnails disappeared and were read again
        if self.tex.len() > MAX_CACHE {
            let mut used: Vec<u64> = self.tex.values().map(|v| v.1).collect();
            let i = used.len() - KEEP_CACHE;
            let oldest = *used.select_nth_unstable(i).1;
            let now = self.frame;
            self.tex.retain(|_, v| v.1 >= oldest || v.1 + 2 >= now);
        }
    }

    /// The files of an archive are read anew: there is a password now.
    pub fn forget(&mut self, arc: &Path) {
        self.tex.retain(|k, _| !k.0.starts_with(arc));
    }

    /// There will be no picture: the file is gone or damaged. (While it is only not ready — false.)
    pub fn none(&self, path: &Path, size: u32, mtime: u64) -> bool {
        self.tex.get(&(path.to_path_buf(), size, mtime)).is_some_and(|t| t.0.is_none())
    }

    /// The texture and its size in pixels; None — not ready yet (the request is in the queue) or not available.
    pub fn get(&mut self, path: &Path, size: u32, mtime: u64) -> Option<(TextureId, egui::Vec2)> {
        let k = (path.to_path_buf(), size, mtime);
        if let Some((t, used)) = self.tex.get_mut(&k) {
            *used = self.frame;
            return t.as_ref().map(|t| (t.id(), t.size_vec2()));
        }
        if self.pending.insert(k.clone()) {
            let (m, cv) = &*self.st;
            let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
            s.queue.push(k);
            if s.queue.len() > MAX_QUEUE {
                let n = s.queue.len() - MAX_QUEUE;
                for old in s.queue.drain(..n) {
                    self.pending.remove(&old);
                }
            }
            cv.notify_one();
        }
        None
    }
}

/// How long a thumbnail that Windows is still making is asked for again, each pause twice as long as the one before.
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const TRIES: u32 = 7;
/// Of files in a cloud folder that never have a thumbnail (music, programs, archives) Windows says “not yet” without end, so the icon
/// is shown meanwhile: at once, and for a photo only after so many tries, or the icon of a program would flash before each photo.
const PHOTO_ICON: u32 = 4;

fn icon_now(path: &Path, tries: u32) -> bool {
    tries == if crate::imaging::is_image(path) { PHOTO_ICON } else { 0 }
}

/// The thumbnail of a file on a drive. `Err(())` — Windows is still making it: until then it gives the icon of the program that opens
/// such files, and that icon stayed instead of the photo (until 0.60; mostly in a folder of a cloud). A photo that lies on the drive
/// Teka reads itself then, but not one that is only in a cloud: it would be downloaded for it. `last` — no more waiting.
fn of_file(path: &Path, size: u32, last: bool) -> Result<Img, ()> {
    use std::os::windows::fs::MetadataExt;
    let here = |m: &std::fs::Metadata| m.file_attributes() & crate::erase::ATTR_CLOUD == 0;
    // (a check without a cloud; Windows makes no thumbnails of files with the attribute “offline”)
    #[cfg(debug_assertions)]
    let here = |m: &std::fs::Metadata| here(m) && !(crate::testapi::enabled() && std::env::var_os("TEKA_TEST_CLOUD").is_some());
    let read = || crate::imaging::decode_file(path, Some(size)).ok().map(|i| (i.width as usize, i.height as usize, i.rgba, false));
    // formats that Teka or an outer decoder reads better than Windows
    let own = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) || crate::decoders::handles(path) || crate::decoders::ext_for(path).is_some();
    if own && std::fs::metadata(path).is_ok_and(|m| here(&m)) {
        // (a damaged one has the icon, as a damaged photo has)
        return Ok(read().or_else(|| crate::win::big_icon(path, size as i32)));
    }
    let found = crate::win::thumbnail(path, size as i32);
    if let crate::win::Thumb::Got(t) = found {
        return Ok(Some(t));
    }
    // gone, or a server that is off: it is not asked for the icon as well, thumbnails of other drives wait behind it
    let Ok(md) = std::fs::metadata(path) else { return Ok(None) };
    if crate::imaging::is_image(path) && here(&md) {
        if let Some(t) = read() {
            return Ok(Some(t));
        }
    }
    if matches!(found, crate::win::Thumb::Later) && !last {
        return Err(());
    }
    Ok(if md.is_dir() { crate::win::thumbnail_or_icon(path, size as i32) } else { crate::win::big_icon(path, size as i32) })
}

/// The same for a thread that has the time to wait; `meanwhile` gets the icon until the thumbnail is ready.
pub fn of_file_wait(path: &Path, size: u32, stop: &AtomicBool, meanwhile: impl Fn(Img)) -> Img {
    for n in 0..TRIES {
        if let Ok(t) = of_file(path, size, stop.load(Ordering::Relaxed)) {
            return t;
        }
        if n == 0 {
            meanwhile(crate::win::big_icon(path, size as i32));
        }
        std::thread::sleep(FIRST_PAUSE * 2u32.pow(n));
    }
    of_file(path, size, true).ok()?
}

fn worker(st: Arc<(Mutex<State>, Condvar)>, ctx: egui::Context) {
    crate::win::com_init();
    let (m, cv) = &*st;
    // thumbnails that are not ready yet: when to ask again, how many times it has been done
    let mut later: Vec<(Instant, Key, u32)> = Vec::new();
    loop {
        let (k, tries) = {
            let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                // LIFO: the freshest requests (those visible now) go first
                if let Some(k) = s.queue.pop() {
                    break (k, 0);
                }
                let next = later.iter().enumerate().min_by_key(|x| x.1 .0).map(|(i, x)| (i, x.0));
                s = match next {
                    None => cv.wait(s).unwrap_or_else(|e| e.into_inner()),
                    Some((i, at)) => {
                        let left = at.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            let (_, k, n) = later.swap_remove(i);
                            break (k, n);
                        }
                        cv.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0
                    }
                };
            }
        };
        // a damaged picture must not take the thumbnails of all the others with it
        let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match crate::archive::virtual_parts(&k.0) {
            // a photo inside an archive: read into memory and decode downscaled
            Some((arc, inner)) if crate::imaging::is_image(&k.0) && !crate::archive::slow_files(&arc) => Ok(crate::archive::read_bytes(&arc, &inner)
                .ok()
                .and_then(|b| crate::imaging::decode_for(&k.0, &b, Some(k.1)).ok())
                .map(|i| (i.width as usize, i.height as usize, i.rgba, false))),
            Some(_) => Ok(None),
            None => of_file(&k.0, k.1, tries >= TRIES),
        }))
        .unwrap_or(Ok(None));
        let Ok(img) = img else {
            if icon_now(&k.0, tries) {
                let icon = crate::win::big_icon(&k.0, k.1 as i32);
                if icon.is_some() {
                    m.lock().unwrap_or_else(|e| e.into_inner()).done.push((k.clone(), icon, false));
                    ctx.request_repaint();
                }
            }
            later.push((Instant::now() + FIRST_PAUSE * 2u32.pow(tries), k, tries + 1));
            continue;
        };
        m.lock().unwrap_or_else(|e| e.into_inner()).done.push((k, img, true));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Music in a cloud folder showed a wheel for half a minute (0.60.1): its icon comes at once, that of a photo only when Windows
    /// takes long; and an icon shown meanwhile does not end the waiting for the thumbnail.
    #[test]
    fn an_icon_does_not_wait() {
        assert!(icon_now(Path::new("a.mp3"), 0) && !icon_now(Path::new("a.mp3"), 1));
        assert!(!icon_now(Path::new("a.jpg"), 0) && icon_now(Path::new("a.jpg"), PHOTO_ICON));
        const { assert!(PHOTO_ICON < TRIES) };
        let ctx = egui::Context::default();
        let mut t = Thumbs { st: Arc::default(), tex: HashMap::new(), ready: Default::default(), frame: 0, pending: HashSet::new() };
        let p = Path::new("a.mp3");
        let answer = |t: &mut Thumbs, w: usize, last| {
            t.st.0.lock().unwrap().done.push(((p.to_path_buf(), 64, 1), Some((w, 1, vec![255; w * 4], false)), last));
            t.poll(&ctx);
            (t.get(p, 64, 1).map(|x| x.1.x as usize), t.pending.len())
        };
        assert!(t.get(p, 64, 1).is_none());
        assert_eq!(answer(&mut t, 2, false), (Some(2), 1), "the icon");
        assert_eq!(answer(&mut t, 3, true), (Some(3), 0), "the thumbnail in its place");
        assert_eq!(t.st.0.lock().unwrap().queue.len(), 1, "asked for once");
        // no answer yet and “there will be none” are not the same: the wheel turned without end
        let gone = Path::new("gone.jpg");
        assert!(t.get(gone, 64, 1).is_none() && !t.none(gone, 64, 1));
        t.st.0.lock().unwrap().done.push(((gone.to_path_buf(), 64, 1), None, true));
        t.poll(&ctx);
        assert!(t.get(gone, 64, 1).is_none() && t.none(gone, 64, 1));
    }

    /// A photo gives a picture of itself in its own proportions, whatever program opens photos on this PC; a file that is no picture
    /// still has its icon.
    #[test]
    fn a_photo_is_a_photo() {
        crate::win::com_init();
        let d = std::env::temp_dir().join(format!("teka-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let px: Vec<u8> = (0..600 * 200).flat_map(|_| [200u8, 30, 30, 255]).collect();
        for n in ["a.jpg", "b.png"] {
            crate::imaging::save_rgba(600, 200, &px, &d.join(n)).unwrap();
            for size in [96u32, 256, 1024] {
                let (w, h, rgba, _) = of_file(&d.join(n), size, true).unwrap().unwrap();
                assert!((w as f32 / h as f32 - 3.0).abs() < 0.15, "{n} {size}: {w}×{h}");
                let mid = &rgba[(h / 2 * w + w / 2) * 4..][..3];
                assert!(mid[0] > 170 && mid[1] < 70, "{n} {size}: {mid:?}");
            }
        }
        std::fs::write(d.join("c.jpg"), "not a picture").unwrap();
        std::fs::write(d.join("d.xyz"), "x").unwrap();
        // (whether Windows has an icon for them depends on the PC)
        for n in ["c.jpg", "d.xyz"] {
            let _ = of_file(&d.join(n), 96, true);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
