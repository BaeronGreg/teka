//! The built-in image viewer: its own window with a toolbar and a status bar, moving between the photos of a folder
//! or archive, zoom, full screen. Photos from archives are read into memory and decoded without extracting to disk
//! (`archive::read_bytes`). Decoding goes in background threads (WIC, `imaging.rs`); neighbouring photos are loaded
//! ahead. A photo bigger than the screen is read in the size of the screen (0.49.5); all its pixels (`whole`) are read
//! only for zooming in, copying and cropping.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Align, Button, Color32, Key, Layout, Margin, RichText, Sense, TextEdit, TextureHandle, TextureOptions, Vec2};

use crate::imaging::Image;
use crate::model::fmt_size;

/// What the viewer asks the main window to do.
pub enum ViewOut {
    /// Delete to the Recycle Bin.
    Delete(PathBuf),
    /// Rename (path, new name).
    Rename(PathBuf, String),
    /// Show the file in a pane (Teka).
    Reveal(PathBuf),
    /// Open with the Windows program.
    OpenExternal(PathBuf),
    /// Set as the desktop wallpaper.
    Wallpaper(PathBuf),
    /// The background / “on top of all windows” / overlay changed (save in the settings).
    Prefs(u8, bool, bool),
    /// The window keeps its size, or follows the photos again.
    Fixed(bool),
    /// Print; the window it belongs to.
    Print(Box<crate::print::What>, isize),
}

/// Viewer background: 0 — dark, 1 — black, 2 — white, 3 — checkerboard.
const BG_NAMES: [crate::i18n::TextKey; 4] = [k!("темний"), k!("чорний"), k!("білий"), k!("шахівка")];

/// A decoded picture and the same pixels ready for the graphics card (converted in the background).
#[derive(Clone)]
struct Pic {
    img: Arc<Image>,
    tex: Arc<egui::ColorImage>,
}

impl Pic {
    fn new(img: Image) -> Self {
        let tex = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
        Pic { img: Arc::new(img), tex: Arc::new(tex) }
    }

    /// Smaller than the file: there are more pixels to read.
    #[cfg(test)]
    fn partial(&self) -> bool {
        self.img.width.max(self.img.height) < self.img.orig.0.max(self.img.orig.1).min(8192)
    }
}

/// What waits for all the pixels of the current photo.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Copy,
    Crop,
    Print,
}

struct Loaded {
    path: PathBuf,
    img: Result<Pic, String>,
    /// All the pixels were asked for (otherwise — the size of the screen).
    full: bool,
    bytes: u64,
    ms: u128,
    /// A file from an archive (without extracting): found out in the background, together with the loading.
    virt: bool,
    modified: Option<std::time::SystemTime>,
}

pub struct ImgView {
    pub open: bool,
    /// Number of the window (each viewer is a separate OS window) and the frame counter: the window is created
    /// hidden and shown when it has already been drawn (without a white flash).
    id: u64,
    frames: u8,
    born: Instant,
    /// The window cloaked for the first frames after showing (0 — none).
    cloaked: isize,
    /// Encodings chosen by hand in this window.
    /// The OS window (0 — not found yet) and the monitor: where to open it, later — where it is.
    hwnd: isize,
    pub monitor: Option<[i32; 2]>,
    /// What the window size has already been fitted to: (file, rotation, scale). The window takes the size of the
    /// image (without bands around it) and changes together with the scale; a manual resize stays.
    sized_for: Option<(PathBuf, u8, Option<u32>)>,
    /// The window keeps its size; the size to open with and later the one it has.
    fixed: bool,
    fixed_changed: bool,
    pub size: [f32; 2],
    files: Vec<PathBuf>,
    idx: usize,
    tex: Option<(PathBuf, TextureHandle)>,
    shown: Option<(Arc<Image>, u64, u128)>,
    /// All the pixels of the current photo when `shown` has fewer: being read or ready.
    whole: Option<(PathBuf, Option<Arc<Image>>)>,
    after: Option<After>,
    /// Goes to the printer with this frame.
    to_print: Option<Box<crate::print::What>>,
    /// The greatest side of the monitor in pixels.
    screen: u32,
    error: Option<String>,
    /// None — fit into the window.
    zoom: Option<f32>,
    pan: Vec2,
    full: bool,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    cache: VecDeque<(PathBuf, Pic, u64, u128)>,
    requested: Vec<PathBuf>,
    /// About the loaded files: whether it is a file from an archive and when it was changed. The panel and the
    /// overlay ask for this every frame: checking the file on disk there stopped the window when the photo was on a
    /// network or slow drive (0.46.4).
    facts: std::collections::HashMap<PathBuf, (bool, Option<std::time::SystemTime>)>,
    rename: Option<String>,
    focus_rename: bool,
    /// The “fit” scale in the last frame.
    last_fit: f32,
    /// Animation: the current frame and when to show the next one.
    frame: usize,
    next_frame: Instant,
    /// Rotation by 90° (0–3) and mirroring — only for showing, the file does not change.
    rot: u8,
    flip_h: bool,
    flip_v: bool,
    /// Slideshow: when to show the next photo.
    slideshow: Option<Instant>,
    /// “Ask before moving to the Recycle Bin” of the settings; set before every frame.
    pub confirm: bool,
    /// The file the question about the Recycle Bin is open for.
    ask: Option<PathBuf>,
    /// A menu is open in this window: the keys belong to it, and the slide show waits (the menu acts on the photo in view).
    menu_open: bool,
    apps: Option<Apps>,
    slide_secs: f32,
    /// A file that is not an image (a document, text).
    doc: Option<crate::docview::DocView>,
    ctx: egui::Context,
    /// Background (see BG_NAMES), on top of all windows, the overlay with the file's information (F10).
    bg: u8,
    on_top: bool,
    info: bool,
    /// Which window level is already set (not to send the command every frame).
    top_applied: Option<bool>,
    title_applied: String,
    /// Changed by the user in this frame — tell the main window.
    prefs_changed: bool,
    /// The selected area: shares of the shown (rotated) image 0…1.
    sel: Option<egui::Rect>,
    /// Start of the selection while dragging (shares).
    sel_drag: Option<egui::Pos2>,
    /// Dragging with the mouse selects (otherwise — with Shift).
    sel_mode: bool,
    /// The rotation/mirroring the selection was made for.
    sel_tf: (u8, bool, bool),
    /// A message in the status bar (copying, saving).
    note: Option<(String, Instant)>,
    /// Hex view (Ctrl+H), kept when moving between files.
    hex: bool,
}

const CACHE: usize = 5;

/// Commands of the viewer's menu and buttons.
enum Cmd {
    Prev,
    Next,
    First,
    Last,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    Full,
    RotL,
    RotR,
    FlipH,
    FlipV,
    Bg(u8),
    Hex,
    Dark,
    /// Read the text in this encoding (`textenc`); None — in the one that seems right.
    Encoding(Option<u32>),
    Info,
    Fixed,
    Top,
    Slideshow,
    Select,
    Copy,
    Crop,
    Rename,
    Delete,
    Reveal,
    External,
    Wallpaper,
    CopyPath,
    Print,
    Props,
    Close,
}

/// What was chosen in the menu of the right mouse button.
enum Pick {
    Cmd(Cmd),
    /// Open with this program (`AppHandler::id`).
    App(String),
    /// “Choose another app”.
    OtherApp,
}

/// Programs for “Open with ▸”: the extension they are for; they are collected in the background (the first time takes a
/// noticeable while).
struct Apps {
    ext: String,
    found: Arc<std::sync::Mutex<Option<Vec<crate::win::AppHandler>>>>,
    shown: Option<Vec<(String, String, Option<TextureHandle>)>>,
}

fn is_virtual(p: &Path) -> bool {
    crate::archive::virtual_parts(p).is_some()
}

/// `side` — the greatest side that is enough, None — all the pixels.
fn load(path: &Path, side: Option<u32>) -> Loaded {
    crate::win::com_init();
    let t = Instant::now();
    let full = side.is_none();
    let side = side.filter(|_| crate::imaging::scales(path));
    let parts = crate::archive::virtual_parts(path);
    let virt = parts.is_some();
    let (img, bytes, modified) = match parts {
        Some((arc, inner)) => match crate::archive::read_bytes(&arc, &inner) {
            Ok(b) => (crate::imaging::decode_for(path, &b, side), b.len() as u64, None),
            Err(e) => (Err(e), 0, None),
        },
        None => {
            let m = std::fs::metadata(path).ok();
            (crate::imaging::decode_file(path, side), m.as_ref().map_or(0, |m| m.len()), m.and_then(|m| m.modified().ok()))
        }
    };
    Loaded { path: path.to_path_buf(), img: img.map(Pic::new), full, bytes, ms: t.elapsed().as_millis(), virt, modified }
}

impl ImgView {
    /// `files` — all images of the folder/archive in display order; `start` — which one to start with.
    pub fn new(ctx: &egui::Context, files: Vec<PathBuf>, start: &Path) -> Self {
        let idx = files.iter().position(|f| f == start).unwrap_or(0);
        let files = if files.is_empty() { vec![start.to_path_buf()] } else { files };
        let (tx, rx) = channel();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut v = ImgView {
            open: true,
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            frames: 0,
            born: Instant::now(),
            cloaked: 0,
            hwnd: 0,
            monitor: None,
            sized_for: None,
            fixed: false,
            fixed_changed: false,
            size: [0.0; 2],
            files,
            idx,
            tex: None,
            shown: None,
            whole: None,
            after: None,
            to_print: None,
            screen: crate::win::largest_monitor_side(),
            error: None,
            zoom: None,
            pan: Vec2::ZERO,
            full: false,
            tx,
            rx,
            cache: VecDeque::new(),
            requested: Vec::new(),
            facts: Default::default(),
            rename: None,
            focus_rename: false,
            last_fit: 1.0,
            frame: 0,
            next_frame: Instant::now(),
            rot: 0,
            flip_h: false,
            flip_v: false,
            slideshow: None,
            confirm: false,
            ask: None,
            menu_open: false,
            apps: None,
            slide_secs: 3.0,
            doc: None,
            ctx: ctx.clone(),
            bg: 0,
            on_top: false,
            info: false,
            top_applied: None,
            title_applied: String::new(),
            prefs_changed: false,
            sel: None,
            sel_drag: None,
            sel_mode: false,
            sel_tf: (0, false, false),
            note: None,
            hex: false,
        };
        v.go(idx);
        v
    }

    /// Whether this window shows the file now.
    pub fn shows(&self, p: &Path) -> bool {
        self.current().is_some_and(|c| c == p)
    }

    /// Bring the window to the front.
    pub fn focus(&self) {
        self.ctx.send_viewport_cmd_to(self.vid(), egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd_to(self.vid(), egui::ViewportCommand::Focus);
    }

    fn vid(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("teka-image-viewer", self.id))
    }

    /// Parameters from the settings.
    pub fn set_prefs(&mut self, bg: u8, on_top: bool, info: bool) {
        self.bg = bg.min(3);
        self.on_top = on_top;
        self.info = info;
    }

    pub fn set_fixed(&mut self, on: bool) {
        self.fixed = on;
        if !on {
            // follow the photo that is shown now
            self.sized_for = self.sized_for.take().map(|k| (PathBuf::new(), k.1, k.2));
        }
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed
    }

    fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.idx)
    }

    /// The current file is already on the screen (or it will not be: an error, not an image).
    fn current_shown(&self) -> bool {
        let Some(cur) = self.current() else { return true };
        self.error.is_some() || !crate::imaging::is_image(cur) || self.tex.as_ref().is_some_and(|t| &t.0 == cur)
    }

    fn request(&mut self, p: PathBuf) {
        if self.cache.iter().any(|c| c.0 == p) || self.requested.contains(&p) {
            return;
        }
        self.requested.push(p.clone());
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let side = self.screen;
        std::thread::spawn(move || {
            let _ = tx.send(load(&p, Some(side)));
            ctx.request_repaint();
        });
    }

    /// Read all the pixels of the current photo in the background, if the shown ones are fewer. False — they are all
    /// here already.
    fn need_full(&mut self) -> bool {
        let Some(cur) = self.current().cloned() else { return false };
        let less = self.shown.as_ref().is_some_and(|(i, ..)| i.width.max(i.height) < i.orig.0.max(i.orig.1).min(8192));
        // a drawing or a file of another decoder is always read whole, whatever its declared size
        if !less || !crate::imaging::scales(&cur) {
            return false;
        }
        match &self.whole {
            Some((p, img)) if *p == cur => return img.is_none(),
            _ => {}
        }
        self.whole = Some((cur.clone(), None));
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(load(&cur, None));
            ctx.request_repaint();
        });
        true
    }

    /// The picture with the most pixels there are now.
    fn best(&self) -> Option<&Arc<Image>> {
        let cur = self.current();
        self.whole.as_ref().filter(|f| Some(&f.0) == cur).and_then(|f| f.1.as_ref()).or(self.shown.as_ref().map(|s| &s.0))
    }

    fn set_texture(&mut self, path: PathBuf, pic: &Pic) {
        let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
        self.tex = Some((path, self.ctx.load_texture("imgview", pic.tex.clone(), opts)));
    }

    /// All the pixels have arrived.
    fn got_full(&mut self, l: Loaded) {
        if self.current() != Some(&l.path) || self.whole.as_ref().is_none_or(|f| f.0 != l.path) {
            return;
        }
        match l.img {
            Ok(pic) => {
                self.set_texture(l.path.clone(), &pic);
                self.whole = Some((l.path, Some(pic.img)));
                match self.after.take() {
                    Some(After::Copy) => self.copy(),
                    Some(After::Crop) => self.crop_save(),
                    Some(After::Print) => self.print(),
                    None => {}
                }
            }
            // stays asked for: do not try again every frame
            Err(e) => {
                if self.after.take().is_some() {
                    self.set_note(e);
                }
            }
        }
    }

    /// The current and neighbouring files — do not drop them from the cache.
    fn near(&self) -> Vec<PathBuf> {
        let n = self.files.len();
        if n == 0 {
            return Vec::new();
        }
        [self.idx, (self.idx + 1) % n, (self.idx + n - 1) % n].iter().filter_map(|&i| self.files.get(i).cloned()).collect()
    }

    /// The current and neighbouring ones (ahead).
    fn request_around(&mut self) {
        let n = self.files.len();
        if n == 0 {
            return;
        }
        let order = [self.idx, (self.idx + 1) % n, (self.idx + n - 1) % n];
        for i in order {
            let p = self.files[i].clone();
            if crate::imaging::is_image(&p) {
                self.request(p);
            }
        }
    }

    fn go(&mut self, i: usize) {
        if self.files.is_empty() {
            return;
        }
        self.idx = i.min(self.files.len() - 1);
        self.whole = None;
        self.after = None;
        self.zoom = None;
        self.rot = 0;
        self.flip_h = false;
        self.flip_v = false;
        self.pan = Vec2::ZERO;
        self.rename = None;
        self.error = None;
        self.sel = None;
        self.sel_drag = None;
        self.load_doc();
        self.request_around();
    }

    fn step(&mut self, d: i64) {
        let n = self.files.len() as i64;
        if n > 0 {
            self.go(((self.idx as i64 + d).rem_euclid(n)) as usize);
        }
    }

    /// Remove the current file from the list (after deleting).
    pub fn remove_current(&mut self) {
        if self.idx < self.files.len() {
            self.doc = None; // the file must be free
            let p = self.files.remove(self.idx);
            self.cache.retain(|c| c.0 != p);
            if self.files.is_empty() {
                self.open = false;
                return;
            }
            let i = self.idx.min(self.files.len() - 1);
            self.go(i);
        }
    }

    /// After renaming.
    pub fn renamed(&mut self, old: &Path, new: PathBuf) {
        if let Some(f) = self.files.iter_mut().find(|f| f.as_path() == old) {
            *f = new.clone();
        }
        for c in &mut self.cache {
            if c.0 == old {
                c.0 = new.clone();
            }
        }
        if let Some(t) = &mut self.tex {
            if t.0 == old {
                t.0 = new.clone();
            }
        }
    }

    fn poll(&mut self) {
        while let Ok(l) = self.rx.try_recv() {
            if l.full {
                self.got_full(l);
                continue;
            }
            self.requested.retain(|p| *p != l.path);
            self.facts.insert(l.path.clone(), (l.virt, l.modified));
            match l.img {
                Ok(img) => {
                    self.cache.push_back((l.path, img, l.bytes, l.ms));
                    // drop the oldest one but not the current or neighbouring ones: when flipping quickly back and
                    // forth several photos arrive per frame, and the current one was pushed out before it was shown
                    // — the previous one stayed on the screen, and the wheel and arrows waited for it forever
                    let near = self.near();
                    while self.cache.len() > CACHE {
                        match self.cache.iter().position(|c| !near.contains(&c.0)) {
                            Some(i) => {
                                self.cache.remove(i);
                            }
                            None => {
                                self.cache.pop_front();
                            }
                        }
                    }
                }
                Err(e) => {
                    if self.current() == Some(&l.path) {
                        self.error = Some(e);
                    }
                }
            }
        }
        let Some(cur) = self.current().cloned() else { return };
        if self.tex.as_ref().is_some_and(|t| t.0 == cur) {
            return;
        }
        // the current one is neither in the cache nor in the queue (pushed out) — ask for it again
        if self.error.is_none() && crate::imaging::is_image(&cur) && !self.cache.iter().any(|c| c.0 == cur) && !self.requested.contains(&cur) {
            self.request(cur.clone());
        }
        if let Some((_, img, bytes, ms)) = self.cache.iter().find(|c| c.0 == cur).cloned() {
            self.set_texture(cur, &img);
            self.shown = Some((img.img, bytes, ms));
            self.error = None;
            self.frame = 0;
            self.next_frame = Instant::now() + std::time::Duration::from_millis(self.shown.as_ref().and_then(|s| s.0.anim.first()).map_or(100, |f| f.1 as u64));
        }
    }

    /// The next GIF frame, if it is time.
    fn animate(&mut self) {
        let Some((img, ..)) = &self.shown else { return };
        if img.anim.len() < 2 {
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame {
            self.frame = (self.frame + 1) % img.anim.len();
            let (px, delay) = &img.anim[self.frame];
            if let Some((_, t)) = &mut self.tex {
                t.set(egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], px), TextureOptions::LINEAR);
            }
            self.next_frame = now + std::time::Duration::from_millis(*delay as u64);
        }
        self.ctx.request_repaint_after(self.next_frame.saturating_duration_since(now));
    }

    /// Fit the window to the image: by default exactly to the size of the photo (reduced if it is bigger than the
    /// screen), after a change of the scale — to the new size, as long as it fits the screen.
    fn size_window(&mut self, ui: &egui::Ui, canvas: egui::Rect, img: Vec2) {
        let Some(path) = self.current().cloned() else { return };
        if self.hwnd == 0 && self.born.elapsed().as_millis() < 500 {
            return; // first onto its monitor: the size depends on it
        }
        if self.frames >= 7 && !self.full {
            // (asked here, inside the window of the viewer: outside `input` tells about the main one)
            let now = ui.input(|i| {
                let v = i.viewport();
                let usual = !(v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false) || v.minimized.unwrap_or(false));
                v.inner_rect.filter(|_| usual)
            });
            if let Some(r) = now {
                self.size = r.size().into();
            }
        }
        let key = (path, self.rot, self.zoom.map(f32::to_bits));
        if self.sized_for.as_ref() == Some(&key) {
            return;
        }
        let (inner, outer, mon, busy) = ui.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.monitor_size, v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false) || v.minimized.unwrap_or(false))
        });
        let (Some(inner), Some(mon)) = (inner, mon) else { return };
        let first = self.sized_for.is_none();
        self.sized_for = Some(key);
        if busy || self.full {
            return;
        }
        // the menu and status rows and the window frame
        let chrome = (inner.size() - canvas.size()).max(Vec2::ZERO);
        let frame = outer.map_or(Vec2::new(16.0, 40.0), |o| (o.size() - inner.size()).max(Vec2::ZERO));
        let room = (mon * 0.94 - chrome - frame).max(Vec2::new(200.0, 150.0));
        let scale = match self.zoom {
            None => (room.x / img.x).min(room.y / img.y).min(1.0),
            Some(z) => z,
        };
        // no smaller than the smallest window: very small photos keep the bands
        let mut want = (img * scale).min(room).max(Vec2::new(480.0, 320.0) - chrome) + chrome;
        if self.fixed {
            if !first {
                return;
            }
            let last = if self.size[0] > 0.0 { Vec2::from(self.size) } else { Vec2::new(1280.0, 820.0) };
            want = last.min(room + chrome).max(Vec2::new(480.0, 320.0));
        }
        if !(first && self.fixed) && (want - inner.size()).abs().max_elem() < 1.0 {
            return;
        }
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
        // the window grows and shrinks from its centre (the first time — from the centre of the screen) and does not go
        // beyond its monitor, whichever it is
        if let (Some(o), Some((_, w))) = (outer, crate::win::monitor_of(self.hwnd as *mut std::ffi::c_void).filter(|_| self.hwnd != 0)) {
            let size = want + frame;
            let k = ui.ctx().pixels_per_point();
            let area = egui::Rect::from_min_max(egui::pos2(w[0] as f32 / k, w[1] as f32 / k), egui::pos2(w[2] as f32 / k, w[3] as f32 / k));
            let c = if first { area.center() } else { o.center() };
            let x = (c.x - size.x / 2.0).min(area.max.x - size.x).max(area.min.x).round();
            let y = (c.y - size.y / 2.0).min(area.max.y - size.y).max(area.min.y).round();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        }
        ui.ctx().request_repaint();
    }

    fn fit_scale(&self, avail: Vec2) -> f32 {
        let Some((img, ..)) = &self.shown else { return 1.0 };
        let (w, h) = (img.orig.0 as f32, img.orig.1 as f32);
        (avail.x / w).min(avail.y / h).min(1.0)
    }

    /// Show the window. Returns actions for the main window.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<ViewOut> {
        self.poll();
        self.animate();
        if let Some(t) = self.slideshow {
            let now = Instant::now();
            if self.menu_open {
                self.slideshow = Some(now + std::time::Duration::from_secs_f32(self.slide_secs));
            } else if now >= t {
                self.step(1);
                self.slideshow = Some(now + std::time::Duration::from_secs_f32(self.slide_secs));
            }
            ctx.request_repaint_after(self.slideshow.unwrap().saturating_duration_since(now));
        }
        let mut out = Vec::new();
        let title = self.current().map(|p| p.display().to_string()).unwrap_or_default();
        let builder = egui::ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([480.0, 320.0])
            // hidden until the first frame is drawn (otherwise — a white flash)
            .with_visible(false)
            .with_icon(egui::IconData { rgba: crate::icons::app_icon(64), width: 64, height: 64 });
        // debug: `TEKA_VIEW_AT=x,y` — where the viewer opens, so that tests do not get in the way on the main monitor
        #[cfg(debug_assertions)]
        let builder = match std::env::var("TEKA_VIEW_AT").ok().and_then(|s| s.split_once(',').and_then(|(x, y)| Some(egui::pos2(x.parse().ok()?, y.parse().ok()?)))) {
            Some(p) => builder.with_position(p),
            None => builder,
        };
        #[cfg(debug_assertions)]
        let builder = crate::testapi::builder(builder);
        let vid = self.vid();
        ctx.show_viewport_immediate(vid, builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if vctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
            }
            // only a new title: every command asks for another frame, so an open viewer painted itself without end and
            // took more than a processor core (until 0.50.1)
            if self.title_applied != title {
                self.title_applied = title.clone();
                vctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            }
            if self.top_applied != Some(self.on_top) {
                self.top_applied = Some(self.on_top);
                let lvl = if self.on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
                vctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(lvl));
            }
            crate::app::note_popups(&vctx);
            self.menu_open = egui::Popup::is_any_open(&vctx) || self.ask.is_some();
            if !self.menu_open {
                self.keys(&vctx, &mut out);
            }
            let pl = crate::theme::pal();
            if !self.full {
                egui::Panel::top("iv-tools")
                    .frame(egui::Frame::default().fill(pl.toolbar).inner_margin(Margin::symmetric(6, 3)))
                    .show(ui, |ui| self.toolbar(ui, &mut out));
                egui::Panel::bottom("iv-status")
                    .frame(egui::Frame::default().fill(pl.toolbar).inner_margin(Margin::symmetric(6, 2)))
                    .show(ui, |ui| self.status(ui));
            }
            let fill = self.fill();
            egui::CentralPanel::default().frame(egui::Frame::default().fill(fill)).show(ui, |ui| self.canvas(ui, &mut out));
            self.question(&vctx, &mut out);
        });
        if self.hwnd == 0 {
            // still hidden: onto the monitor where the last viewer was closed
            let h = crate::system::window_by_title(&title);
            if !h.is_null() {
                self.hwnd = h as isize;
                if let Some(at) = self.monitor {
                    crate::win::move_to_monitor(h, at);
                }
                ctx.request_repaint();
            }
        } else if self.frames >= 7 {
            self.monitor = crate::win::monitor_of(self.hwnd as *mut std::ffi::c_void).map(|m| m.0).or(self.monitor);
        }
        if self.frames < 7 {
            // show it when the window already has the size of the image (or it is a document / an error / a long
            // load)
            let ready = self.doc.is_some() || self.error.is_some() || self.sized_for.is_some() || self.born.elapsed().as_millis() > 600;
            if self.frames < 2 {
                self.frames += 1;
            } else if self.frames >= 3 {
                // shown but still cloaked: uncover it when a few frames have been drawn
                self.frames += 1;
                if self.frames == 7 && self.cloaked != 0 {
                    crate::win::cloak(self.cloaked as *mut std::ffi::c_void, false);
                    self.cloaked = 0;
                }
            } else if ready {
                self.frames = 3;
                let h = crate::system::window_by_title(&title);
                if !h.is_null() {
                    crate::win::set_dark_titlebar(h, crate::theme::is_dark());
                    crate::win::cloak(h, true);
                    self.cloaked = h as isize;
                }
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
            }
            ctx.request_repaint();
        }
        if let Some(w) = self.to_print.take() {
            out.push(ViewOut::Print(w, self.hwnd));
        }
        if std::mem::take(&mut self.prefs_changed) {
            out.push(ViewOut::Prefs(self.bg, self.on_top, self.info));
        }
        if std::mem::take(&mut self.fixed_changed) {
            out.push(ViewOut::Fixed(self.fixed));
        }
        out
    }

    /// To the Recycle Bin: at once, or after the question if the settings want it.
    fn delete(&mut self, p: PathBuf, out: &mut Vec<ViewOut>) {
        // where there is no bin it is always asked: the file would be gone for good
        if self.confirm || !crate::win::lost_of(std::slice::from_ref(&p)).is_empty() {
            self.ask = Some(p);
        } else {
            out.push(ViewOut::Delete(p));
        }
    }

    /// The question before moving to the Recycle Bin. It stands in the window of the viewer: the main one may lie behind it.
    fn question(&mut self, ctx: &egui::Context, out: &mut Vec<ViewOut>) {
        let Some(p) = self.ask.clone() else { return };
        // the file is no longer the one in view (deleted or renamed elsewhere)
        if self.current() != Some(&p) {
            self.ask = None;
            return;
        }
        if let Some(yes) = crate::app::ask_recycle(ctx, "viewer-recycle", std::slice::from_ref(&p), "") {
            self.ask = None;
            if yes {
                out.push(ViewOut::Delete(p));
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context, out: &mut Vec<ViewOut>) {
        // the number of a page is being typed: Delete, Backspace and Esc are for the field, not for the file
        if self.rename.is_none() && ctx.text_edit_focused() {
            return;
        }
        if self.rename.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.rename = None;
            }
            return;
        }
        // the modifiers come from the event itself: a quick Ctrl+2 releases Ctrl in the same frame
        let keys: Vec<(Key, egui::Modifiers, bool)> = ctx.input(|i| {
            i.events.iter().filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, repeat, .. } => Some((*key, *modifiers, *repeat)),
                egui::Event::Copy => Some((Key::C, egui::Modifiers::CTRL, false)),
                _ => None,
            }).collect()
        });
        for (k, mods, repeat) in keys {
            // an arrow held down: the key repeat (~30 times a second) is faster than reading a photo (0.1 s and
            // more) — the number ran, and nothing changed on the screen. A repeat flips only a photo that is shown.
            if repeat && matches!(k, Key::ArrowRight | Key::PageDown | Key::Space | Key::ArrowLeft | Key::PageUp | Key::Backspace) && !self.current_shown() {
                continue;
            }
            // Ctrl+1…8 — zoom 100…800 %
            if mods.ctrl {
                let n = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8].iter().position(|x| *x == k);
                if let Some(n) = n {
                    self.zoom = Some((n + 1) as f32);
                    continue;
                }
            }
            // a document with pages of its own: the keys go through it, not through the files (`Pdf::ui` reads them)
            if let Some(z) = self.doc.as_ref().and_then(|d| d.zoom()) {
                let table = self.doc.as_ref().is_some_and(|d| d.is_table());
                let by = match k {
                    Key::ArrowLeft | Key::ArrowRight if table => continue,
                    // past the last slide (and back from the first) — the next file
                    Key::ArrowLeft | Key::ArrowRight | Key::Space | Key::Backspace
                        if self.doc.as_ref().is_some_and(|d| d.is_slides() && !d.slides_end(matches!(k, Key::ArrowRight | Key::Space))) =>
                    {
                        continue
                    }
                    Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::ArrowUp | Key::ArrowDown => continue,
                    Key::Plus | Key::Equals => z * 1.25,
                    Key::Minus => z * 0.8,
                    Key::Num0 | Key::Num1 => 1.0,
                    _ => 0.0,
                };
                if by > 0.0 {
                    self.doc.iter_mut().for_each(|d| d.set_zoom(by));
                    continue;
                }
            }
            match k {
                Key::H if mods.ctrl => self.toggle_hex(),
                Key::C if mods.ctrl => self.copy(),
                Key::S if mods.ctrl => self.crop_save(),
                Key::P if mods.ctrl => self.print(),
                Key::C => self.sel_mode = !self.sel_mode,
                Key::Escape if self.sel.is_some() => self.sel = None,
                Key::F10 => {
                    self.info = !self.info;
                    self.prefs_changed = true;
                }
                Key::B => self.cycle_bg(),
                Key::T => self.toggle_top(),
                Key::D if self.doc_dark().is_some() => self.toggle_dark(),
                Key::ArrowRight | Key::PageDown | Key::Space => self.step(1),
                Key::ArrowLeft | Key::PageUp | Key::Backspace => self.step(-1),
                Key::Home => self.go(0),
                Key::End => self.go(self.files.len().saturating_sub(1)),
                Key::Plus | Key::Equals => self.zoom_by(1.25),
                Key::Minus => self.zoom_by(0.8),
                Key::Num0 => self.zoom = None,
                Key::Num1 => self.zoom = Some(1.0),
                Key::F11 | Key::Enter => self.toggle_full(ctx),
                Key::F2 => self.start_rename(),
                Key::R => self.rot = (self.rot + 1) % 4,
                Key::L => self.rot = (self.rot + 3) % 4,
                Key::H => self.flip_h = !self.flip_h,
                Key::V => self.flip_v = !self.flip_v,
                Key::S => self.toggle_slideshow(),
                Key::Delete => {
                    if let Some(p) = self.current().filter(|p| !is_virtual(p)) {
                        self.delete(p.clone(), out);
                    }
                }
                Key::Escape if self.full => self.toggle_full(ctx),
                Key::Escape => self.open = false,
                Key::W if mods.ctrl => self.open = false,
                _ => {}
            }
        }
    }

    /// A document, text or hex for the current file (None for a photo without hex).
    fn load_doc(&mut self) {
        let mut old = self.doc.take();
        old.iter_mut().for_each(|d| d.leave());
        let Some(cur) = self.files.get(self.idx).cloned() else { return };
        if self.hex {
            self.doc = Some(crate::docview::hex(&cur));
        } else if !crate::imaging::is_image(&cur) {
            let mut d = crate::docview::open(&cur);
            d.after(old);
            self.doc = Some(d);
        }
    }

    /// Whether the document is shown dark; None — the dark look is not for this file.
    fn doc_dark(&self) -> Option<bool> {
        let cur = self.current().filter(|_| self.doc.is_some() && !self.hex)?;
        crate::preview::darkens(cur).then(crate::preview::is_dark)
    }

    fn toggle_dark(&mut self) {
        crate::preview::set_dark(!crate::preview::is_dark());
        self.prefs_changed = true;
    }

    /// Read the text in another encoding (None — the one that seems right) and remember it for this file.
    fn read_as(&mut self, to: Option<u32>) {
        let Some(cur) = self.current().cloned() else { return };
        self.doc.iter_mut().for_each(|d| d.read_as(to, &cur));
        crate::textenc::change(Some(to), &cur, 0, true);
    }

    fn toggle_hex(&mut self) {
        self.hex = !self.hex;
        self.load_doc();
    }

    /// The selection in pixels of the rotated image: (x, y, width, height).
    fn sel_px(&self) -> Option<(u32, u32, u32, u32)> {
        let img = self.best()?;
        let s = self.sel?;
        let (dw, dh) = if self.rot % 2 == 1 { (img.height, img.width) } else { (img.width, img.height) };
        let (x0, y0) = ((s.min.x * dw as f32).round() as u32, (s.min.y * dh as f32).round() as u32);
        let (x1, y1) = ((s.max.x * dw as f32).round() as u32, (s.max.y * dh as f32).round() as u32);
        (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
    }

    /// The current frame with the rotation, mirroring and cropping by the selection.
    fn rendered(&self) -> Option<(u32, u32, Vec<u8>)> {
        let img = self.best()?;
        let px: &[u8] = img.anim.get(self.frame).map_or(&img.rgba, |f| &f.0);
        if px.len() != (img.width * img.height * 4) as usize {
            return None;
        }
        Some(crate::imaging::transform_crop(img.width, img.height, px, self.rot, self.flip_h, self.flip_v, self.sel_px()))
    }

    fn set_note(&mut self, s: String) {
        self.note = Some((s, Instant::now()));
        self.ctx.request_repaint_after(std::time::Duration::from_secs(4));
    }

    /// Ctrl+C: the selected area (or the whole photo) — to the clipboard.
    fn copy(&mut self) {
        if self.doc.is_some() {
            return;
        }
        if self.need_full() {
            self.after = Some(After::Copy);
            return;
        }
        let Some((w, h, px)) = self.rendered() else { return };
        let what = if self.sel.is_some() { crate::i18n::t("виділене") } else { crate::i18n::t("фото") };
        let m = if crate::win::clipboard_set_image(w, h, &px) { crate::tr!("Скопійовано в буфер обміну {what}: {w} × {h}", what, w, h) } else { crate::i18n::t("Буфер обміну зайнятий іншою програмою").into() };
        self.set_note(m);
    }

    /// Ctrl+P: the selected area, the whole photo as it is shown, or the document.
    fn print(&mut self) {
        let Some(cur) = self.current().cloned() else { return };
        if let Some(d) = &self.doc {
            match d.to_print(&cur) {
                Ok(w) => self.to_print = Some(Box::new(w)),
                Err(e) => self.set_note(e),
            }
            return;
        }
        if self.need_full() {
            self.after = Some(After::Print);
            return;
        }
        // (the photo before this one may still be on the screen)
        if !self.current_shown() {
            self.set_note(crate::i18n::t("Зачекайте, доки файл відкриється").into());
            return;
        }
        let Some((w, h, rgba)) = self.rendered() else { return };
        let name = cur.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.to_print = Some(Box::new(crate::print::What::Doc(crate::printdoc::What::Photo { name, w, h, rgba })));
    }

    /// What the printing says: this window has asked for it.
    pub fn told(&mut self, hwnd: isize, s: &str) -> bool {
        if self.hwnd != hwnd {
            return false;
        }
        self.set_note(s.into());
        true
    }

    /// Ctrl+S: save the selected area as a new file next to the original (for an archive — next to the archive).
    fn crop_save(&mut self) {
        if self.doc.is_some() || self.sel.is_none() {
            return;
        }
        if self.need_full() {
            self.after = Some(After::Crop);
            return;
        }
        let Some(src) = self.current().cloned() else { return };
        let Some((w, h, px)) = self.rendered() else { return };
        let dir = if is_virtual(&src) { crate::archive::holder(&src).as_deref().and_then(Path::parent).map(Path::to_path_buf) } else { src.parent().map(Path::to_path_buf) };
        let Some(dir) = dir else { return };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| crate::imaging::save_fmt(e).is_some()).unwrap_or_else(|| "png".into());
        let free = crate::win::free_name(|n| dir.join(if n == 1 { crate::tr!("{stem} (обрізано).{ext}", stem, ext) } else { crate::tr!("{stem} (обрізано {n}).{ext}", stem, n, ext) }));
        // the picture is written right into this name: without an answer it could be over another one
        let Some(out) = free else {
            self.set_note(crate::tr!("«{}» не відповідає", dir.display()));
            return;
        };
        let m = match crate::imaging::save_rgba(w, h, &px, &out) {
            Ok(()) => {
                // the new file is next to this one in the row, and the counter knows of it
                if self.files.get(self.idx) == Some(&src) && !is_virtual(&src) {
                    self.files.insert(self.idx + 1, out.clone());
                }
                crate::tr!("Збережено «{}» ({w} × {h})", out.file_name().unwrap_or_default().to_string_lossy(), w, h)
            }
            Err(e) => crate::tr!("Не вдалося зберегти: {e}", e),
        };
        self.set_note(m);
    }

    fn cycle_bg(&mut self) {
        self.bg = (self.bg + 1) % 4;
        self.prefs_changed = true;
    }

    fn toggle_top(&mut self) {
        self.on_top = !self.on_top;
        self.prefs_changed = true;
    }

    /// The button “Slide show” of the main window: the show goes at once.
    pub fn start_slideshow(&mut self) {
        if self.slideshow.is_none() && self.files.len() > 1 {
            self.toggle_slideshow();
        }
    }

    fn toggle_slideshow(&mut self) {
        self.slideshow = match self.slideshow {
            Some(_) => None,
            None => Some(Instant::now() + std::time::Duration::from_secs_f32(self.slide_secs)),
        };
    }

    fn toggle_full(&mut self, ctx: &egui::Context) {
        self.full = !self.full;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full));
    }

    fn zoom_by(&mut self, k: f32) {
        if let Some((d, z)) = self.doc.as_mut().and_then(|d| d.zoom().map(|z| (d, z))) {
            return d.set_zoom(z * k);
        }
        let cur = self.zoom.unwrap_or(self.last_fit);
        self.zoom = Some((cur * k).clamp(0.02, 32.0));
    }

    fn start_rename(&mut self) {
        if let Some(p) = self.current().filter(|p| !is_virtual(p)) {
            self.rename = Some(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            self.focus_rename = true;
        }
    }

    /// Run a command of the menu or a button.
    fn run(&mut self, c: Cmd, ctx: &egui::Context, out: &mut Vec<ViewOut>) {
        let cur = self.current().cloned();
        match c {
            Cmd::Prev => self.step(-1),
            Cmd::Next => self.step(1),
            Cmd::First => self.go(0),
            Cmd::Last => self.go(self.files.len().saturating_sub(1)),
            Cmd::ZoomIn => self.zoom_by(1.25),
            Cmd::ZoomOut => self.zoom_by(0.8),
            Cmd::Fit => {
                self.doc.iter_mut().for_each(|d| d.set_zoom(1.0));
                self.zoom = None;
                self.pan = Vec2::ZERO;
            }
            Cmd::Actual => self.zoom = Some(1.0),
            Cmd::Full => self.toggle_full(ctx),
            Cmd::RotL => self.rot = (self.rot + 3) % 4,
            Cmd::RotR => self.rot = (self.rot + 1) % 4,
            Cmd::FlipH => self.flip_h = !self.flip_h,
            Cmd::FlipV => self.flip_v = !self.flip_v,
            Cmd::Bg(b) => {
                self.bg = b;
                self.prefs_changed = true;
            }
            Cmd::Hex => self.toggle_hex(),
            Cmd::Dark => self.toggle_dark(),
            Cmd::Encoding(to) => self.read_as(to),
            Cmd::Info => {
                self.info = !self.info;
                self.prefs_changed = true;
            }
            Cmd::Top => self.toggle_top(),
            Cmd::Fixed => {
                self.set_fixed(!self.fixed);
                self.fixed_changed = true;
            }
            Cmd::Slideshow => self.toggle_slideshow(),
            Cmd::Select => self.sel_mode = !self.sel_mode,
            Cmd::Copy => self.copy(),
            Cmd::Crop => self.crop_save(),
            Cmd::Rename => self.start_rename(),
            Cmd::Delete => {
                if let Some(p) = cur {
                    self.delete(p, out);
                }
            }
            Cmd::Reveal => out.extend(cur.map(ViewOut::Reveal)),
            Cmd::Print => self.print(),
            Cmd::External => out.extend(cur.map(ViewOut::OpenExternal)),
            Cmd::Wallpaper => out.extend(cur.map(ViewOut::Wallpaper)),
            Cmd::CopyPath => {
                if let Some(p) = cur {
                    ctx.copy_text(p.display().to_string());
                    self.note = Some((crate::i18n::t("Шлях скопійовано").into(), Instant::now()));
                }
            }
            Cmd::Props => {
                if let Some(p) = cur {
                    crate::win::properties(&p);
                }
            }
            Cmd::Close => self.open = false,
        }
    }

    /// Start collecting the programs for the current file, unless they are known for this extension.
    fn find_apps(&mut self) {
        let Some(p) = self.current().cloned() else { return };
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if self.apps.as_ref().is_some_and(|a| a.ext == ext) {
            return;
        }
        let found = Arc::new(std::sync::Mutex::new(None));
        let slot = found.clone();
        std::thread::spawn(move || {
            let v = crate::win::open_with_apps(&p);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
            crate::win::wake();
        });
        self.apps = Some(Apps { ext, found, shown: None });
    }

    /// The menu of the right mouse button on a photo.
    fn photo_menu(&mut self, ui: &mut egui::Ui, pick: &mut Option<Pick>) {
        use crate::menuicons::Tone;
        let t = crate::i18n::t;
        let virt = self.current().is_some_and(|p| self.facts.get(p).is_some_and(|f| f.0));
        let seen = self.error.is_none() && self.shown.is_some();
        let many = self.files.len() > 1;
        let mi = |ui: &mut egui::Ui, pick: &mut Option<Pick>, icon: &'static str, tone: Tone, label: &str, key: &str, enabled: bool, c: Cmd| {
            if crate::menuicons::item(ui, enabled, crate::menuicons::icon(ui.ctx(), icon, tone), crate::menuicons::raw(label), key).clicked() {
                *pick = Some(Pick::Cmd(c));
                ui.close();
            }
        };
        mi(ui, pick, if self.zoom.is_none() { "check" } else { "scan" }, Tone::Blue, t("Вмістити у вікно"), "0", seen, Cmd::Fit);
        mi(ui, pick, if self.zoom == Some(1.0) { "check" } else { "expand" }, Tone::Blue, t("Справжній розмір"), "1", seen, Cmd::Actual);
        mi(ui, pick, if self.full { "check" } else { "maximize" }, Tone::Green, t("На весь екран"), "F11", true, Cmd::Full);
        mi(ui, pick, if self.slideshow.is_some() { "pause" } else { "play" }, Tone::Green, t("Слайд-шоу"), "S", many, Cmd::Slideshow);
        ui.separator();
        mi(ui, pick, "rotate-ccw", Tone::Green, t("Повернути ліворуч"), "L", seen, Cmd::RotL);
        mi(ui, pick, "rotate-cw", Tone::Green, t("Повернути праворуч"), "R", seen, Cmd::RotR);
        mi(ui, pick, if self.flip_h { "check" } else { "flip-horizontal" }, Tone::Green, t("Віддзеркалити по горизонталі"), "H", seen, Cmd::FlipH);
        ui.separator();
        mi(ui, pick, "copy", Tone::Blue, t("Копіювати (виділене або все)"), "Ctrl+C", seen, Cmd::Copy);
        if self.sel.is_some() {
            mi(ui, pick, "crop", Tone::Purple, t("Обрізати й зберегти"), "Ctrl+S", seen, Cmd::Crop);
        }
        mi(ui, pick, "clipboard-list", Tone::Text, t("Копіювати шлях"), "", true, Cmd::CopyPath);
        mi(ui, pick, "printer", Tone::Text, t("Друкувати…"), "Ctrl+P", seen, Cmd::Print);
        ui.separator();
        // a picture inside an archive is not a file yet: nothing for other programs
        if !virt {
            crate::menuicons::submenu(ui, k!("Відкрити за допомогою"), |ui| {
                let ctx = ui.ctx().clone();
                let Some(a) = &mut self.apps else { return };
                if a.shown.is_none() {
                    a.shown = a.found.lock().unwrap_or_else(|e| e.into_inner()).take().map(|v| {
                        v.into_iter()
                            .map(|h| {
                                let tex = h.icon.map(|(w, h, px)| ctx.load_texture("open-with", egui::ColorImage::from_rgba_unmultiplied([w, h], &px), Default::default()));
                                (h.id, h.name, tex)
                            })
                            .collect()
                    });
                }
                match &a.shown {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak(t("Завантаження…"));
                        });
                    }
                    Some(v) => {
                        for (id, name, tex) in v {
                            if crate::menuicons::item(ui, true, tex.as_ref().map(|x| x.id()), crate::menuicons::raw(name), "").clicked() {
                                *pick = Some(Pick::App(id.clone()));
                                ui.close();
                            }
                        }
                        if !v.is_empty() {
                            ui.separator();
                        }
                    }
                }
                if crate::menuicons::item(ui, true, None, k!("Вибрати іншу програму"), "").clicked() {
                    *pick = Some(Pick::OtherApp);
                    ui.close();
                }
            });
        }
        mi(ui, pick, "folder-open", Tone::Yellow, t("Показати в теці"), "", true, Cmd::Reveal);
        mi(ui, pick, "wallpaper", Tone::Blue, t("Зробити шпалерами"), "", seen, Cmd::Wallpaper);
        ui.separator();
        // the field for the name is in the top row, which a full screen does not have
        if !self.full {
            mi(ui, pick, "pencil", Tone::Blue, t("Перейменувати"), "F2", !virt, Cmd::Rename);
        }
        mi(ui, pick, "trash-2", Tone::Red, t("Видалити в Кошик"), "Del", !virt, Cmd::Delete);
        mi(ui, pick, "info", Tone::Blue, t("Властивості"), "", !virt, Cmd::Props);
    }

    /// The top row: the menus “File / Edit / View” and buttons with coloured icons.
    fn toolbar(&mut self, ui: &mut egui::Ui, out: &mut Vec<ViewOut>) {
        use crate::menuicons::Tone;
        let virt = self.current().is_some_and(|p| self.facts.get(p).is_some_and(|f| f.0));
        let doc = self.doc.is_some();
        let many = self.files.len() > 1;
        let mut cmd: Option<Cmd> = None;
        // a menu item: icon, label, key
        let mi = |ui: &mut egui::Ui, cmd: &mut Option<Cmd>, icon: &'static str, tone: Tone, label: &str, key: &str, enabled: bool, c: Cmd| {
            let ic = if icon.is_empty() { None } else { crate::menuicons::icon(ui.ctx(), icon, tone) };
            if crate::menuicons::item(ui, enabled, ic, crate::menuicons::raw(label), key).clicked() {
                *cmd = Some(c);
                ui.close();
            }
        };
        let on = |b: bool| if b { "check" } else { "" };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.menu_button(crate::i18n::t("Файл"), |ui| {
                mi(ui, &mut cmd, "arrow-right", Tone::Green, crate::i18n::t("Наступний"), "→", many, Cmd::Next);
                mi(ui, &mut cmd, "arrow-left", Tone::Green, crate::i18n::t("Попередній"), "←", many, Cmd::Prev);
                mi(ui, &mut cmd, "arrow-left-to-line", Tone::Green, crate::i18n::t("Перший"), "Home", many, Cmd::First);
                mi(ui, &mut cmd, "arrow-right-to-line", Tone::Green, crate::i18n::t("Останній"), "End", many, Cmd::Last);
                ui.separator();
                mi(ui, &mut cmd, "folder-open", Tone::Yellow, crate::i18n::t("Показати в теці"), "", true, Cmd::Reveal);
                mi(ui, &mut cmd, "external-link", Tone::Blue, crate::i18n::t("Відкрити в програмі Windows"), "", !virt, Cmd::External);
                mi(ui, &mut cmd, "printer", Tone::Text, crate::i18n::t("Друкувати…"), "Ctrl+P", true, Cmd::Print);
                if !doc {
                    ui.separator();
                    mi(ui, &mut cmd, "crop", Tone::Purple, crate::i18n::t("Зберегти виділене як файл"), "Ctrl+S", self.sel.is_some(), Cmd::Crop);
                    mi(ui, &mut cmd, "wallpaper", Tone::Blue, crate::i18n::t("Зробити шпалерами"), "", true, Cmd::Wallpaper);
                }
                ui.separator();
                mi(ui, &mut cmd, "x", Tone::Text, crate::i18n::t("Закрити"), "Esc", true, Cmd::Close);
            });
            ui.menu_button(crate::i18n::t("Правка"), |ui| {
                mi(ui, &mut cmd, "pencil", Tone::Blue, crate::i18n::t("Перейменувати"), "F2", !virt, Cmd::Rename);
                mi(ui, &mut cmd, "trash-2", Tone::Red, crate::i18n::t("Видалити в Кошик"), "Del", !virt, Cmd::Delete);
                if !doc {
                    ui.separator();
                    mi(ui, &mut cmd, if self.sel_mode { "check" } else { "square-dashed" }, Tone::Yellow, crate::i18n::t("Виділяти область мишею"), "C", true, Cmd::Select);
                    mi(ui, &mut cmd, "copy", Tone::Blue, crate::i18n::t("Копіювати (виділене або все)"), "Ctrl+C", true, Cmd::Copy);
                    mi(ui, &mut cmd, "crop", Tone::Purple, crate::i18n::t("Обрізати й зберегти"), "Ctrl+S", self.sel.is_some(), Cmd::Crop);
                }
            });
            ui.menu_button(crate::i18n::t("Вигляд"), |ui| {
                if !doc {
                    mi(ui, &mut cmd, "zoom-in", Tone::Blue, crate::i18n::t("Збільшити"), "+", true, Cmd::ZoomIn);
                    mi(ui, &mut cmd, "zoom-out", Tone::Blue, crate::i18n::t("Зменшити"), "−", true, Cmd::ZoomOut);
                    mi(ui, &mut cmd, if self.zoom.is_none() { "check" } else { "scan" }, Tone::Blue, crate::i18n::t("Вмістити у вікно"), "0", true, Cmd::Fit);
                    mi(ui, &mut cmd, if self.zoom == Some(1.0) { "check" } else { "expand" }, Tone::Blue, crate::i18n::t("Справжній розмір"), "1", true, Cmd::Actual);
                    ui.separator();
                    mi(ui, &mut cmd, "rotate-ccw", Tone::Green, crate::i18n::t("Повернути ліворуч"), "L", true, Cmd::RotL);
                    mi(ui, &mut cmd, "rotate-cw", Tone::Green, crate::i18n::t("Повернути праворуч"), "R", true, Cmd::RotR);
                    mi(ui, &mut cmd, if self.flip_h { "check" } else { "flip-horizontal" }, Tone::Green, crate::i18n::t("Віддзеркалити по горизонталі"), "H", true, Cmd::FlipH);
                    mi(ui, &mut cmd, if self.flip_v { "check" } else { "flip-vertical" }, Tone::Green, crate::i18n::t("Віддзеркалити по вертикалі"), "V", true, Cmd::FlipV);
                    ui.separator();
                    crate::menuicons::submenu(ui, k!("Колір фону"), |ui| {
                        for (i, n) in BG_NAMES.iter().enumerate() {
                            mi(ui, &mut cmd, on(self.bg as usize == i), Tone::Text, n.t(), if i == 0 { crate::i18n::t("B — наступний") } else { "" }, true, Cmd::Bg(i as u8));
                        }
                    });
                    mi(ui, &mut cmd, if self.info { "check" } else { "info" }, Tone::Blue, crate::i18n::t("Дані файла поверх фото"), "F10", true, Cmd::Info);
                }
                mi(ui, &mut cmd, if self.hex { "check" } else { "binary" }, Tone::Purple, crate::i18n::t("Шістнадцятковий перегляд"), "Ctrl+H", true, Cmd::Hex);
                if let Some(on) = self.doc_dark() {
                    mi(ui, &mut cmd, if on { "check" } else { "contrast" }, Tone::Blue, crate::i18n::t("Темний документ"), "D", true, Cmd::Dark);
                }
                if let Some((page, by_hand)) = self.doc.as_ref().and_then(|d| d.encoding()) {
                    crate::menuicons::submenu(ui, k!("Кодування"), |ui| {
                        if let Some(to) = crate::textenc::menu(ui, page, by_hand) {
                            cmd = Some(Cmd::Encoding(to));
                        }
                    });
                }
                if !doc {
                    mi(ui, &mut cmd, if self.fixed { "check" } else { "lock" }, Tone::Blue, crate::i18n::t("Не змінювати розмір вікна"), "", true, Cmd::Fixed);
                }
                mi(ui, &mut cmd, if self.on_top { "check" } else { "pin" }, Tone::Yellow, crate::i18n::t("Поверх усіх вікон"), "T", true, Cmd::Top);
                ui.separator();
                if !doc {
                    mi(ui, &mut cmd, if self.slideshow.is_some() { "pause" } else { "play" }, Tone::Green, crate::i18n::t("Слайд-шоу"), "S", many, Cmd::Slideshow);
                    ui.horizontal(|ui| {
                        ui.add_space(26.0);
                        ui.label(crate::i18n::t("Інтервал:"));
                        ui.add(egui::DragValue::new(&mut self.slide_secs).range(1.0..=60.0).speed(0.2).suffix(crate::i18n::t(" с")));
                    });
                }
                mi(ui, &mut cmd, if self.full { "check" } else { "maximize" }, Tone::Green, crate::i18n::t("На весь екран"), "F11", true, Cmd::Full);
            });
            ui.add_space(6.0);
            // buttons
            let tb = |ui: &mut egui::Ui, cmd: &mut Option<Cmd>, icon: &'static str, tone: Tone, text: &str, tip: &str, sel: bool, enabled: bool, c: Cmd| {
                let b = match crate::menuicons::icon(ui.ctx(), icon, tone) {
                    Some(t) => {
                        let im = egui::Image::new(egui::load::SizedTexture::new(t, Vec2::splat(18.0)));
                        if text.is_empty() { Button::image(im) } else { Button::image_and_text(im, text) }
                    }
                    None => Button::new(if text.is_empty() { icon } else { text }),
                };
                if ui.add_enabled(enabled, b.selected(sel).frame_when_inactive(sel).min_size(Vec2::new(28.0, 26.0))).on_hover_text(tip).clicked() {
                    *cmd = Some(c);
                }
            };
            let gap = |ui: &mut egui::Ui| {
                ui.add_space(5.0);
            };
            tb(ui, &mut cmd, "arrow-left", Tone::Green, "", crate::i18n::t("Попередній (←, PgUp)"), false, many, Cmd::Prev);
            tb(ui, &mut cmd, "arrow-right", Tone::Green, "", crate::i18n::t("Наступний (→, PgDn, пробіл)"), false, many, Cmd::Next);
            if let Some(z) = self.doc.as_ref().and_then(|d| d.zoom()) {
                gap(ui);
                tb(ui, &mut cmd, "zoom-out", Tone::Blue, "", crate::i18n::t("Зменшити (−)"), false, true, Cmd::ZoomOut);
                tb(ui, &mut cmd, "scan", Tone::Blue, &format!("{:.0} %", z * 100.0), crate::i18n::t("За шириною вікна (0)"), z == 1.0, true, Cmd::Fit);
                tb(ui, &mut cmd, "zoom-in", Tone::Blue, "", crate::i18n::t("Збільшити (+)"), false, true, Cmd::ZoomIn);
                if let Some((d, (at, n))) = self.doc.as_mut().and_then(|d| d.page().map(|p| (d, p))) {
                    gap(ui);
                    let mut to = at + 1;
                    let r = ui.add_enabled(n > 1, egui::DragValue::new(&mut to).range(1..=n).suffix(format!(" / {n}")));
                    if r.on_hover_text(crate::i18n::t("Сторінка: клацніть і введіть номер (PgUp, PgDn, Home, End)")).changed() {
                        d.go_to(to - 1);
                    }
                }
                if let Some(on) = self.doc_dark() {
                    gap(ui);
                    tb(ui, &mut cmd, "contrast", Tone::Blue, "", crate::i18n::t("Темний документ (D)"), on, true, Cmd::Dark);
                }
            }
            if !doc {
                gap(ui);
                tb(ui, &mut cmd, "zoom-in", Tone::Blue, "", crate::i18n::t("Збільшити (+)"), false, true, Cmd::ZoomIn);
                tb(ui, &mut cmd, "zoom-out", Tone::Blue, "", crate::i18n::t("Зменшити (−)"), false, true, Cmd::ZoomOut);
                tb(ui, &mut cmd, "expand", Tone::Blue, "", crate::i18n::t("Справжній розмір (1)"), self.zoom == Some(1.0), true, Cmd::Actual);
                tb(ui, &mut cmd, "scan", Tone::Blue, "", crate::i18n::t("Вмістити у вікно (0)"), self.zoom.is_none(), true, Cmd::Fit);
                gap(ui);
                tb(ui, &mut cmd, "rotate-ccw", Tone::Green, "", crate::i18n::t("Повернути ліворуч (L)"), false, true, Cmd::RotL);
                tb(ui, &mut cmd, "rotate-cw", Tone::Green, "", crate::i18n::t("Повернути праворуч (R)"), false, true, Cmd::RotR);
            }
            gap(ui);
            tb(ui, &mut cmd, "maximize", Tone::Green, crate::i18n::t("На весь екран"), crate::i18n::t("F11, Enter, подвійний клік; Esc — вийти"), false, true, Cmd::Full);
            if !doc {
                gap(ui);
                tb(ui, &mut cmd, "square-dashed", Tone::Yellow, crate::i18n::t("Виділити"), crate::i18n::t("Виділяти область перетягуванням (C); без цього — Shift+перетягування. Esc — зняти виділення"), self.sel_mode, true, Cmd::Select);
                tb(ui, &mut cmd, "copy", Tone::Blue, "", crate::i18n::t("Копіювати виділене або все фото, як показано (Ctrl+C)"), false, true, Cmd::Copy);
                tb(ui, &mut cmd, "crop", Tone::Purple, "", crate::i18n::t("Зберегти виділене новим файлом «… (обрізано)» (Ctrl+S)"), false, self.sel.is_some(), Cmd::Crop);
                tb(ui, &mut cmd, if self.slideshow.is_some() { "pause" } else { "play" }, Tone::Green, "", crate::i18n::t("Слайд-шоу (S); інтервал — у меню «Вигляд»"), self.slideshow.is_some(), many, Cmd::Slideshow);
            }
            gap(ui);
            let cur = self.current().cloned();
            if let Some(t) = &mut self.rename {
                let r = ui.add(TextEdit::singleline(t).desired_width(260.0));
                if std::mem::take(&mut self.focus_rename) {
                    r.request_focus();
                }
                if r.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        if let Some(p) = cur {
                            out.push(ViewOut::Rename(p, t.trim().to_string()));
                        }
                    }
                    self.rename = None;
                }
            } else {
                tb(ui, &mut cmd, "pencil", Tone::Blue, crate::i18n::t("Перейменувати"), "F2", false, !virt, Cmd::Rename);
            }
            tb(ui, &mut cmd, "trash-2", Tone::Red, crate::i18n::t("Видалити"), crate::i18n::t("У Кошик (Del)"), false, !virt, Cmd::Delete);
            gap(ui);
            tb(ui, &mut cmd, "folder-open", Tone::Yellow, crate::i18n::t("Показати в теці"), crate::i18n::t("Виділити файл у панелі «Теки»"), false, true, Cmd::Reveal);
        });
        if let Some(c) = cmd {
            self.run(c, &ui.ctx().clone(), out);
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        let name = self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = self.current().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let dim = crate::theme::pal().dim;
            ui.label(RichText::new(&name).small());
            ui.label(RichText::new(format!("{}/{}", self.idx + 1, self.files.len())).small().color(dim));
            if let Some(d) = &self.doc {
                ui.label(RichText::new(d.describe()).small().color(dim));
            }
            if let Some((page, by_hand)) = self.doc.as_ref().and_then(|d| d.encoding()) {
                // chosen before the user went to another file and back, or in the panel
                let clicked = crate::textenc::button(ui, page, by_hand);
                if let Some(to) = self.current().and_then(|c| crate::textenc::change(clicked, c, page, by_hand)) {
                    self.read_as(to);
                }
            }
            if let Some((img, bytes, ms)) = self.shown.as_ref().filter(|_| self.doc.is_none()) {
                let frames = match (img.frames, img.anim.len()) {
                    (_, n) if n > 1 => crate::tr!(" · анімація, кадр {}/{n}", self.frame + 1, n),
                    (n, _) if n > 1 => crate::tr!(" · {n} кадрів (показано перший)", n),
                    _ => String::new(),
                };
                let (w, h) = if self.rot % 2 == 1 { (img.orig.1, img.orig.0) } else { img.orig };
                ui.label(RichText::new(format!("{w} × {h} · {ext}{frames}")).small().color(dim));
                let z = match self.zoom {
                    None => crate::tr!("ВМІСТИТИ ({:.0}%)", self.last_fit * 100.0),
                    Some(z) => format!("{:.0}%", z * 100.0),
                };
                ui.label(RichText::new(z).small().color(dim));
                ui.label(RichText::new(fmt_size(*bytes)).small().color(dim));
                ui.label(RichText::new(crate::tr!("{:.2} с", *ms as f32 / 1000.0)).small().color(dim));
            }
            if let Some((_, _, w, h)) = self.sel_px() {
                ui.label(RichText::new(crate::tr!("виділено {w} × {h}", w, h)).small().color(crate::theme::pal().accent));
            }
            if let Some((m, t)) = &self.note {
                if t.elapsed().as_secs() < 4 {
                    ui.label(RichText::new(m).small().strong());
                }
            }
            if self.current().is_some_and(|p| self.facts.get(p).is_some_and(|f| f.0)) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(crate::i18n::t("з архіву (без розпакування)")).small().color(dim));
                });
            }
        });
    }

    /// The background around a photo or a document.
    fn fill(&self) -> Color32 {
        match self.bg {
            1 => Color32::BLACK,
            2 => Color32::WHITE,
            _ if self.full => Color32::BLACK,
            _ if crate::theme::is_own() => crate::theme::pal().list_bg,
            _ => Color32::from_gray(24),
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui, out: &mut Vec<ViewOut>) {
        let on = self.fill();
        if let Some(d) = &mut self.doc {
            let title = self.files.get(self.idx).map(|p| p.display().to_string()).unwrap_or_default();
            let hwnd = crate::system::window_by_title(&title);
            d.ui(ui, hwnd, self.rename.is_some() || self.ask.is_some(), on);
            match d.take_instead() {
                Some(crate::docview::Instead::Program) => out.extend(self.files.get(self.idx).cloned().map(ViewOut::OpenExternal)),
                Some(crate::docview::Instead::Hex) => {
                    self.hex = true;
                    self.load_doc();
                    return;
                }
                None => {}
            }
            // a link to another document of this folder
            if let Some(p) = d.take_link() {
                let same = |a: &Path| a.canonicalize().ok();
                if let Some(i) = same(&p).and_then(|p| self.files.iter().position(|f| f.file_name() == p.file_name() && same(f).as_ref() == Some(&p))) {
                    self.go(i);
                }
            }
            return;
        }
        let rect = ui.max_rect();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        if resp.secondary_clicked() {
            self.find_apps();
        }
        let mut pick = None;
        resp.context_menu(|ui| self.photo_menu(ui, &mut pick));
        match pick {
            Some(Pick::Cmd(c)) => self.run(c, &ui.ctx().clone(), out),
            Some(Pick::App(id)) => {
                if let Some(p) = self.current() {
                    crate::win::open_with_app(p.clone(), id);
                }
            }
            Some(Pick::OtherApp) => {
                if let Some(p) = self.current() {
                    crate::win::choose_default_app(p.clone());
                }
            }
            None => {}
        }
        // a click or the wheel beside an open menu only closes it
        let menu = self.menu_open;
        if let Some(e) = &self.error {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("⚠ {e}"), egui::FontId::proportional(16.0), crate::theme::pal().error);
            return;
        }
        let Some(tex_id) = self.tex.as_ref().map(|t| t.1.id()) else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Завантаження…"), egui::FontId::proportional(15.0), Color32::GRAY);
            return;
        };
        let Some(orig) = self.shown.as_ref().map(|s| s.0.orig) else { return };
        // while the next file is loading, the previous one is still on the screen — do not change the window size
        // for it
        let fresh = self.tex.as_ref().map(|t| &t.0) == self.current();
        let fit = self.fit_scale(rect.size());
        self.last_fit = fit;
        // the wheel: without Ctrl — next/previous, with Ctrl — zoom
        let (raw, zd, ctrl) = ui.input(|i| {
            let wheel: f32 = i.events.iter().filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                _ => None,
            }).sum();
            (wheel, i.zoom_delta(), i.modifiers.ctrl)
        });
        if resp.hovered() && !menu {
            if (zd - 1.0).abs() > 0.001 {
                self.zoom_by(zd);
            } else if !ctrl && raw.abs() > 0.5 {
                // like the arrows: go on only when the current photo is already on the screen, otherwise a fast
                // wheel skips files that have not loaded in time
                if self.current_shown() {
                    self.step(if raw > 0.0 { -1 } else { 1 });
                }
                return;
            }
        }
        let orig = if self.rot % 2 == 1 { (orig.1, orig.0) } else { orig };
        if fresh {
            self.size_window(ui, rect, Vec2::new(orig.0 as f32, orig.1 as f32));
        }
        let fit = {
            let r = ui.max_rect().size();
            (r.x / orig.0 as f32).min(r.y / orig.1 as f32).min(1.0)
        };
        self.last_fit = fit;
        let scale = self.zoom.unwrap_or(fit);
        let size = Vec2::new(orig.0 as f32, orig.1 as f32) * scale;
        // more pixels on the screen than were read: read them all
        if fresh && self.shown.as_ref().is_some_and(|(i, ..)| size.max_elem() * ui.ctx().pixels_per_point() > i.width.max(i.height) as f32 * 1.02) {
            self.need_full();
        }
        if self.sel_tf != (self.rot, self.flip_h, self.flip_v) {
            self.sel_tf = (self.rot, self.flip_h, self.flip_v);
            self.sel = None;
        }
        let selecting = self.sel_mode || ui.input(|i| i.modifiers.shift);
        let dragged = resp.dragged_by(egui::PointerButton::Primary);
        if dragged && !selecting && self.sel_drag.is_none() && (size.x > rect.width() || size.y > rect.height()) {
            self.pan += resp.drag_delta();
        }
        if resp.double_clicked() && !menu {
            self.toggle_full(&ui.ctx().clone());
        }
        // do not let the image go beyond the window
        let max = ((size - rect.size()) * 0.5).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-max, max);
        let r = egui::Rect::from_center_size(rect.center() + self.pan, size);
        // the screen corners TL, TR, BR, BL get the texture corners with regard to the rotation and mirroring
        let mut uv = [egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.0), egui::pos2(1.0, 1.0), egui::pos2(0.0, 1.0)];
        for u in &mut uv {
            if self.flip_h {
                u.x = 1.0 - u.x;
            }
            if self.flip_v {
                u.y = 1.0 - u.y;
            }
        }
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
        let mut mesh = egui::Mesh::with_texture(tex_id);
        for (k, c) in corners.iter().enumerate() {
            mesh.vertices.push(egui::epaint::Vertex { pos: *c, uv: uv[(k + 4 - self.rot as usize) % 4], color: Color32::WHITE });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        let painter = ui.painter().with_clip_rect(rect);
        if self.bg == 3 {
            // the checkerboard only under the visible part of the image (transparent areas of PNG/GIF)
            let vis = r.intersect(rect);
            let t = 12.0;
            painter.rect_filled(vis, 0.0, Color32::from_gray(204));
            let (x0, y0) = (((vis.left() - r.left()) / t).floor(), ((vis.top() - r.top()) / t).floor());
            let mut iy = y0;
            while r.top() + iy * t < vis.bottom() {
                let mut ix = x0;
                while r.left() + ix * t < vis.right() {
                    if (ix as i64 + iy as i64) % 2 == 0 {
                        let cell = egui::Rect::from_min_size(egui::pos2(r.left() + ix * t, r.top() + iy * t), Vec2::splat(t)).intersect(vis);
                        painter.rect_filled(cell, 0.0, Color32::from_gray(255));
                    }
                    ix += 1.0;
                }
                iy += 1.0;
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        // selecting an area
        let to_n = |p: egui::Pos2| egui::pos2(((p.x - r.left()) / r.width()).clamp(0.0, 1.0), ((p.y - r.top()) / r.height()).clamp(0.0, 1.0));
        if resp.drag_started_by(egui::PointerButton::Primary) && selecting && !menu {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) {
                self.sel_drag = Some(to_n(p));
                self.sel = None;
            }
        }
        if let Some(a) = self.sel_drag {
            if let Some(p) = resp.interact_pointer_pos() {
                self.sel = Some(egui::Rect::from_two_pos(a, to_n(p)));
            }
            if !dragged {
                self.sel_drag = None;
                if self.sel_px().is_none_or(|(_, _, w, h)| w < 2 || h < 2) {
                    self.sel = None;
                }
            }
        } else if resp.clicked() && !menu && self.sel.is_some() {
            self.sel = None;
        }
        if let Some(s) = self.sel {
            let sr = egui::Rect::from_min_max(r.min + s.min.to_vec2() * r.size(), r.min + s.max.to_vec2() * r.size());
            let shade = Color32::from_black_alpha(130);
            for part in [
                egui::Rect::from_min_max(r.min, egui::pos2(r.right(), sr.top())),
                egui::Rect::from_min_max(egui::pos2(r.left(), sr.bottom()), r.max),
                egui::Rect::from_min_max(egui::pos2(r.left(), sr.top()), egui::pos2(sr.left(), sr.bottom())),
                egui::Rect::from_min_max(egui::pos2(sr.right(), sr.top()), egui::pos2(r.right(), sr.bottom())),
            ] {
                painter.rect_filled(part, 0.0, shade);
            }
            painter.rect_stroke(sr, 0.0, egui::Stroke::new(3.0, Color32::from_black_alpha(160)), egui::StrokeKind::Outside);
            painter.rect_stroke(sr, 0.0, egui::Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
            if let Some((_, _, w, h)) = self.sel_px() {
                let t = format!("{w} × {h}");
                let pos = egui::pos2(sr.left(), (sr.top() - 4.0).max(rect.top() + 16.0));
                let g = painter.layout_no_wrap(t, egui::FontId::proportional(13.0), Color32::WHITE);
                let bg = egui::Rect::from_min_size(pos - Vec2::new(0.0, g.size().y), g.size()).expand(3.0);
                painter.rect_filled(bg, 3.0, Color32::from_black_alpha(170));
                painter.galley(bg.min + Vec2::splat(3.0), g, Color32::WHITE);
            }
        }
        if selecting && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if self.info {
            self.overlay(ui, rect);
        }
    }

    /// The overlay with the file's information (F10).
    fn overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(p) = self.current() else { return };
        let mut lines = vec![p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()];
        if let Some((img, bytes, _)) = &self.shown {
            lines.push(crate::tr!("{} × {} пікс. · {}", img.orig.0, img.orig.1, fmt_size(*bytes)));
        }
        if let Some(t) = self.facts.get(p).and_then(|f| f.1) {
            lines.push(crate::tr!("Змінено: {}", crate::model::fmt_time(Some(t))));
        }
        let z = match self.zoom {
            None => crate::tr!("вмістити ({:.0}%)", self.last_fit * 100.0),
            Some(z) => format!("{:.0}%", z * 100.0),
        };
        lines.push(crate::tr!("{} з {} · масштаб {z}", self.idx + 1, self.files.len(), z));
        if let Some(d) = p.parent() {
            lines.push(d.display().to_string());
        }
        let font = egui::FontId::proportional(13.0);
        let painter = ui.painter().with_clip_rect(rect);
        let galleys: Vec<_> = lines.into_iter().map(|l| painter.layout_no_wrap(l, font.clone(), Color32::WHITE)).collect();
        let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 20.0;
        let h = galleys.iter().map(|g| g.size().y + 2.0).sum::<f32>() + 14.0;
        let bx = egui::Rect::from_min_size(rect.left_top() + Vec2::new(12.0, 12.0), Vec2::new(w, h));
        painter.rect_filled(bx, 6.0, Color32::from_black_alpha(170));
        let mut y = bx.top() + 7.0;
        for g in galleys {
            let gh = g.size().y;
            painter.galley(egui::pos2(bx.left() + 10.0, y), g, Color32::WHITE);
            y += gh + 2.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A big photo is shown in the size of the screen, and copying and cropping take all its pixels.
    #[test]
    fn all_pixels_on_demand() {
        crate::win::com_init();
        let dir = std::env::temp_dir().join("teka-view-test");
        std::fs::create_dir_all(&dir).unwrap();
        let (big, small) = (dir.join("big.png"), dir.join("small.png"));
        // the left half is red, the right one is blue
        let px = |w: u32, h: u32| -> Vec<u8> { (0..w * h).flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect() };
        crate::imaging::save_rgba(2000, 1000, &px(2000, 1000), &big).unwrap();
        crate::imaging::save_rgba(300, 200, &px(300, 200), &small).unwrap();
        let ctx = egui::Context::default();
        let mut v = ImgView::new(&ctx, vec![small.clone(), big.clone()], &small);
        v.screen = 1000;
        v.cache.clear();
        let wait = |v: &mut ImgView, ok: &dyn Fn(&ImgView) -> bool| {
            for _ in 0..400 {
                v.poll();
                if ok(v) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the photo did not load");
        };
        wait(&mut v, &|v| v.current_shown());
        assert!(!v.need_full(), "a small photo is here whole");
        assert_eq!(v.rendered().map(|r| (r.0, r.1)), Some((300, 200)));
        while !v.requested.is_empty() {
            v.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        v.cache.clear();
        v.step(1);
        wait(&mut v, &|v| v.current_shown());
        let s = v.shown.as_ref().unwrap().0.clone();
        assert_eq!(((s.width, s.height), s.orig), ((1000, 500), (2000, 1000)));
        assert!(v.need_full());
        wait(&mut v, &|v| v.whole.as_ref().is_some_and(|w| w.1.is_some()));
        assert!(!v.need_full());
        v.sel = Some(egui::Rect::from_min_max(egui::pos2(0.5, 0.0), egui::pos2(1.0, 1.0)));
        let (w, h, p) = v.rendered().unwrap();
        assert_eq!((w, h, &p[..4]), (1000, 1000, &[0, 0, 255, 255][..]));
        assert_eq!(v.tex.as_ref().unwrap().1.size(), [2000, 1000]);
        // the next photo lets the pixels go
        v.step(-1);
        assert!(v.whole.is_none());
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let _ = std::fs::remove_file(&big);
        let _ = std::fs::remove_file(&small);
        let _ = std::fs::remove_dir(&dir);
    }

    /// A manual check of decoding one file: `TEKA_IMG=path cargo test imgview -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn decode_env() {
        let Ok(p) = std::env::var("TEKA_IMG") else { return };
        let l = super::load(std::path::Path::new(&p), std::env::var("TEKA_IMG_SIDE").ok().and_then(|s| s.parse().ok()));
        println!("ms={} bytes={} ok={} err={:?}", l.ms, l.bytes, l.img.is_ok(), l.img.as_ref().err());
        if let Ok(i) = &l.img {
            println!("size={}x{} partial={}", i.img.width, i.img.height, i.partial());
        }
    }
}
