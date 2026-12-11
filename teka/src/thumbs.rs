//! Мініатюри й великі зображення файлів через Windows (IShellItemImageFactory) у фоновому потоці.
//! Ключ кешу — (шлях, розмір, час зміни), тож змінений файл отримує нову мініатюру сам.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};

type Key = (PathBuf, u32, u64);
type Img = Option<(usize, usize, Vec<u8>, bool)>;

#[derive(Default)]
struct State {
    queue: Vec<Key>,
    done: Vec<(Key, Img)>,
}

pub struct Thumbs {
    st: Arc<(Mutex<State>, Condvar)>,
    /// Текстура й номер кадру, коли її востаннє показували.
    tex: HashMap<Key, (Option<TextureHandle>, u64)>,
    /// Готові, але ще не перетворені на текстури (не більше `PER_FRAME` за кадр).
    ready: std::collections::VecDeque<(Key, Img)>,
    frame: u64,
    pending: HashSet<Key>,
}

const MAX_QUEUE: usize = 300;
const MAX_CACHE: usize = 1500;
/// Після переповнення лишаються стільки останніх показаних.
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

    /// Забрати готові результати й завантажити текстури (раз на кадр).
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        self.ready.extend(std::mem::take(&mut self.st.0.lock().unwrap().done));
        for _ in 0..PER_FRAME {
            let Some((k, img)) = self.ready.pop_front() else { break };
            self.pending.remove(&k);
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
        // прибрати давно не показані, а не все одразу: видимі мініатюри зникали й читалися знову
        if self.tex.len() > MAX_CACHE {
            let mut used: Vec<u64> = self.tex.values().map(|v| v.1).collect();
            let i = used.len() - KEEP_CACHE;
            let oldest = *used.select_nth_unstable(i).1;
            let now = self.frame;
            self.tex.retain(|_, v| v.1 >= oldest || v.1 + 2 >= now);
        }
    }

    /// Текстура й її розмір у пікселях; None — ще не готова (запит поставлено в чергу) або недоступна.
    pub fn get(&mut self, path: &Path, size: u32, mtime: u64) -> Option<(TextureId, egui::Vec2)> {
        let k = (path.to_path_buf(), size, mtime);
        if let Some((t, used)) = self.tex.get_mut(&k) {
            *used = self.frame;
            return t.as_ref().map(|t| (t.id(), t.size_vec2()));
        }
        if self.pending.insert(k.clone()) {
            let (m, cv) = &*self.st;
            let mut s = m.lock().unwrap();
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

fn worker(st: Arc<(Mutex<State>, Condvar)>, ctx: egui::Context) {
    crate::win::com_init();
    let (m, cv) = &*st;
    loop {
        let k = {
            let mut s = m.lock().unwrap();
            loop {
                // LIFO: найсвіжіші запити (видимі зараз) — першими
                if let Some(k) = s.queue.pop() {
                    break k;
                }
                s = cv.wait(s).unwrap();
            }
        };
        let img = match crate::archive::virtual_parts(&k.0) {
            // фото всередині архіву: читаємо в пам'ять і декодуємо зменшеним
            Some((arc, inner)) if crate::imaging::is_image(&k.0) && !crate::archive::slow_files(&arc) => crate::archive::read_bytes(&arc, &inner)
                .ok()
                .and_then(|b| crate::imaging::decode_for(&k.0, &b, Some(k.1)).ok())
                .map(|i| (i.width as usize, i.height as usize, i.rgba, false)),
            Some(_) => None,
            None if k.0.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) || crate::decoders::handles(&k.0) || crate::decoders::ext_for(&k.0).is_some() => crate::imaging::decode_file(&k.0, Some(k.1))
                .ok()
                .map(|i| (i.width as usize, i.height as usize, i.rgba, false)),
            None => crate::win::thumbnail(&k.0, k.1 as i32),
        };
        m.lock().unwrap().done.push((k, img));
        ctx.request_repaint();
    }
}
