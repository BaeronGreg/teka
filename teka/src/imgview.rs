//! Вбудований переглядач зображень: власне вікно з панеллю
//! інструментів і рядком стану, перехід між фото теки або архіву, масштаб, повний екран.
//! Фото з архівів читаються в пам'ять і декодуються без розпакування на диск (`archive::read_bytes`).
//! Декодування — у фонових потоках (WIC, `imaging.rs`); сусідні фото завантажуються наперед.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Align, Button, Color32, Key, Layout, Margin, RichText, Sense, TextEdit, TextureHandle, TextureOptions, Vec2};

use crate::imaging::Image;
use crate::model::fmt_size;

/// Що переглядач просить зробити головне вікно.
pub enum ViewOut {
    /// Видалити в Кошик.
    Delete(PathBuf),
    /// Перейменувати (шлях, нова назва).
    Rename(PathBuf, String),
    /// Показати файл у панелі («Тека»).
    Reveal(PathBuf),
    /// Відкрити програмою Windows.
    OpenExternal(PathBuf),
    /// Зробити шпалерами робочого столу.
    Wallpaper(PathBuf),
    /// Змінено фон / «поверх усіх вікон» / накладку (зберегти в налаштуваннях).
    Prefs(u8, bool, bool),
}

/// Фон переглядача: 0 — темний, 1 — чорний, 2 — білий, 3 — шахівка.
const BG_NAMES: [&str; 4] = ["темний", "чорний", "білий", "шахівка"];

struct Loaded {
    path: PathBuf,
    img: Result<Arc<Image>, String>,
    bytes: u64,
    ms: u128,
    /// Файл з архіву (без розпакування): з'ясовано у фоні, разом із завантаженням.
    virt: bool,
    modified: Option<std::time::SystemTime>,
}

pub struct ImgView {
    pub open: bool,
    /// Номер вікна (кожен переглядач — окреме вікно ОС) і лічильник кадрів: вікно створюється
    /// схованим і показується, коли вже намальоване (без білого спалаху).
    id: u64,
    frames: u8,
    born: Instant,
    /// Вікно, «накрите» на перші кадри після показу (0 — немає).
    cloaked: isize,
    /// Для чого вже підігнано розмір вікна: (файл, поворот, масштаб). Вікно набуває розміру
    /// зображення (без смуг навколо) і змінюється разом з масштабом; ручна зміна розміру лишається.
    sized_for: Option<(PathBuf, u8, Option<u32>)>,
    files: Vec<PathBuf>,
    idx: usize,
    tex: Option<(PathBuf, TextureHandle)>,
    shown: Option<(Arc<Image>, u64, u128)>,
    error: Option<String>,
    /// None — вмістити у вікно.
    zoom: Option<f32>,
    pan: Vec2,
    full: bool,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    cache: VecDeque<(PathBuf, Arc<Image>, u64, u128)>,
    requested: Vec<PathBuf>,
    /// Про завантажені файли: чи це файл з архіву і коли змінено. Панель і накладка питають це на кожному
    /// кадрі: перевірка файлу на диску там зупиняла вікно, коли фото на мережевому чи повільному диску (0.46.4).
    facts: std::collections::HashMap<PathBuf, (bool, Option<std::time::SystemTime>)>,
    rename: Option<String>,
    focus_rename: bool,
    /// Масштаб «вмістити» в останньому кадрі.
    last_fit: f32,
    /// Анімація: поточний кадр і коли показати наступний.
    frame: usize,
    next_frame: Instant,
    /// Поворот на 90° (0–3) і віддзеркалення — лише для показу, файл не змінюється.
    rot: u8,
    flip_h: bool,
    flip_v: bool,
    /// Слайд-шоу: коли показати наступне фото.
    slideshow: Option<Instant>,
    slide_secs: f32,
    /// Неграфічний файл (документ, текст).
    doc: Option<crate::docview::DocView>,
    ctx: egui::Context,
    /// Фон (див. BG_NAMES), поверх усіх вікон, накладка з даними файлу (F10).
    bg: u8,
    on_top: bool,
    info: bool,
    /// Який рівень вікна вже задано (щоб не слати команду щокадру).
    top_applied: Option<bool>,
    /// Змінено користувачем у цьому кадрі — повідомити головне вікно.
    prefs_changed: bool,
    /// Виділена область: частки показаного (поверненого) зображення 0…1.
    sel: Option<egui::Rect>,
    /// Початок виділення під час перетягування (частки).
    sel_drag: Option<egui::Pos2>,
    /// Перетягування мишею виділяє (інакше — з Shift).
    sel_mode: bool,
    /// Поворот/віддзеркалення, для яких зроблено виділення.
    sel_tf: (u8, bool, bool),
    /// Повідомлення в рядку стану (копіювання, збереження).
    note: Option<(String, Instant)>,
    /// Шістнадцятковий перегляд (Ctrl+H), зберігається при переході між файлами.
    hex: bool,
}

const CACHE: usize = 5;

/// Команди меню й кнопок переглядача.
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
    Info,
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
    Close,
}

fn is_virtual(p: &Path) -> bool {
    !p.exists()
}

fn load(path: &Path) -> Loaded {
    crate::win::com_init();
    let t = Instant::now();
    let parts = crate::archive::virtual_parts(path);
    let virt = parts.is_some();
    let (img, bytes, modified) = match parts {
        Some((arc, inner)) => match crate::archive::read_bytes(&arc, &inner) {
            Ok(b) => (crate::imaging::decode_for(path, &b, None), b.len() as u64, None),
            Err(e) => (Err(e), 0, None),
        },
        None => {
            let m = std::fs::metadata(path).ok();
            (crate::imaging::decode_file(path, None), m.as_ref().map_or(0, |m| m.len()), m.and_then(|m| m.modified().ok()))
        }
    };
    Loaded { path: path.to_path_buf(), img: img.map(Arc::new), bytes, ms: t.elapsed().as_millis(), virt, modified }
}

impl ImgView {
    /// `files` — усі зображення теки/архіву в порядку показу; `start` — з якого почати.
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
            sized_for: None,
            files,
            idx,
            tex: None,
            shown: None,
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
            slide_secs: 3.0,
            doc: None,
            ctx: ctx.clone(),
            bg: 0,
            on_top: false,
            info: false,
            top_applied: None,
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

    /// Чи це вікно зараз показує файл.
    pub fn shows(&self, p: &Path) -> bool {
        self.current().is_some_and(|c| c == p)
    }

    /// Вивести вікно наперед.
    pub fn focus(&self) {
        self.ctx.send_viewport_cmd_to(self.vid(), egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd_to(self.vid(), egui::ViewportCommand::Focus);
    }

    fn vid(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("teka-image-viewer", self.id))
    }

    /// Параметри з налаштувань.
    pub fn set_prefs(&mut self, bg: u8, on_top: bool, info: bool) {
        self.bg = bg.min(3);
        self.on_top = on_top;
        self.info = info;
    }

    fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.idx)
    }

    /// Поточний файл уже на екрані (або його не буде: помилка, не зображення).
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
        std::thread::spawn(move || {
            let _ = tx.send(load(&p));
            ctx.request_repaint();
        });
    }

    /// Поточне й сусідні файли — їх із кешу не викидати.
    fn near(&self) -> Vec<PathBuf> {
        let n = self.files.len();
        if n == 0 {
            return Vec::new();
        }
        [self.idx, (self.idx + 1) % n, (self.idx + n - 1) % n].iter().filter_map(|&i| self.files.get(i).cloned()).collect()
    }

    /// Поточне й сусідні (наперед).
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

    /// Прибрати поточний файл зі списку (після видалення).
    pub fn remove_current(&mut self) {
        if self.idx < self.files.len() {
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

    /// Після перейменування.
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
                t.0 = new;
            }
        }
    }

    fn poll(&mut self) {
        while let Ok(l) = self.rx.try_recv() {
            self.requested.retain(|p| *p != l.path);
            self.facts.insert(l.path.clone(), (l.virt, l.modified));
            match l.img {
                Ok(img) => {
                    self.cache.push_back((l.path, img, l.bytes, l.ms));
                    // викидати найстаріше, але не поточне й не сусідні: коли швидко гортати туди-назад,
                    // за кадр приходить кілька фото, і поточне витіснялося ще до показу — на екрані
                    // лишалося попереднє, а колесо й стрілки чекали його без кінця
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
        // поточного немає ні в кеші, ні в черзі (витіснили) — попросити знову
        if self.error.is_none() && crate::imaging::is_image(&cur) && !self.cache.iter().any(|c| c.0 == cur) && !self.requested.contains(&cur) {
            self.request(cur.clone());
        }
        if let Some((_, img, bytes, ms)) = self.cache.iter().find(|c| c.0 == cur).cloned() {
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
            let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            let t = self.ctx.load_texture("imgview", ci, opts);
            self.tex = Some((cur, t));
            self.shown = Some((img, bytes, ms));
            self.error = None;
            self.frame = 0;
            self.next_frame = Instant::now() + std::time::Duration::from_millis(self.shown.as_ref().and_then(|s| s.0.anim.first()).map_or(100, |f| f.1 as u64));
        }
    }

    /// Наступний кадр GIF, якщо час.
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

    /// Підігнати вікно під зображення: типово — рівно за розміром фото (зменшеного, якщо воно
    /// більше за екран), після зміни масштабу — за новим розміром, доки вміщається на екрані.
    fn size_window(&mut self, ui: &egui::Ui, canvas: egui::Rect, img: Vec2) {
        let Some(path) = self.current().cloned() else { return };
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
        // рядки меню й стану та рамка вікна
        let chrome = (inner.size() - canvas.size()).max(Vec2::ZERO);
        let frame = outer.map_or(Vec2::new(16.0, 40.0), |o| (o.size() - inner.size()).max(Vec2::ZERO));
        let room = (mon * 0.94 - chrome - frame).max(Vec2::new(200.0, 150.0));
        let scale = match self.zoom {
            None => (room.x / img.x).min(room.y / img.y).min(1.0),
            Some(z) => z,
        };
        // не менше за найменше вікно: у дуже малих фото смуги лишаються
        let want = (img * scale).min(room).max(Vec2::new(480.0, 320.0) - chrome) + chrome;
        if (want - inner.size()).abs().max_elem() < 1.0 {
            return;
        }
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
        // вікно росте й стискається від свого центру (уперше — від центру екрана) і не виходить за екран;
        // на іншому моніторі (координати поза головним) місце не чіпаємо
        if let Some(o) = outer {
            let size = want + frame;
            let area = Vec2::new(mon.x, mon.y - 48.0); // без панелі задач
            if o.min.x >= -8.0 && o.min.y >= -8.0 && o.min.x < mon.x && o.min.y < mon.y {
                let c = if first { (area / 2.0).to_pos2() } else { o.center() };
                let x = (c.x - size.x / 2.0).min(area.x - size.x).max(0.0).round();
                let y = (c.y - size.y / 2.0).min(area.y - size.y).max(0.0).round();
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
            }
        }
        ui.ctx().request_repaint();
    }

    fn fit_scale(&self, avail: Vec2) -> f32 {
        let Some((img, ..)) = &self.shown else { return 1.0 };
        let (w, h) = (img.orig.0 as f32, img.orig.1 as f32);
        (avail.x / w).min(avail.y / h).min(1.0)
    }

    /// Показати вікно. Повертає дії для головного вікна.
    pub fn show(&mut self, ctx: &egui::Context) -> Vec<ViewOut> {
        self.poll();
        self.animate();
        if let Some(t) = self.slideshow {
            let now = Instant::now();
            if now >= t {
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
            // схованим, доки не намальовано перший кадр (інакше — білий спалах)
            .with_visible(false)
            .with_icon(egui::IconData { rgba: crate::icons::app_icon(64), width: 64, height: 64 });
        let vid = self.vid();
        ctx.show_viewport_immediate(vid, builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if vctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
            }
            vctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            if self.top_applied != Some(self.on_top) {
                self.top_applied = Some(self.on_top);
                let lvl = if self.on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
                vctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(lvl));
            }
            self.keys(&vctx, &mut out);
            let pl = crate::theme::pal();
            if !self.full {
                egui::Panel::top("iv-tools")
                    .frame(egui::Frame::default().fill(pl.toolbar).inner_margin(Margin::symmetric(6, 3)))
                    .show(ui, |ui| self.toolbar(ui, &mut out));
                egui::Panel::bottom("iv-status")
                    .frame(egui::Frame::default().fill(pl.toolbar).inner_margin(Margin::symmetric(6, 2)))
                    .show(ui, |ui| self.status(ui));
            }
            let fill = match self.bg {
                1 => Color32::BLACK,
                2 => Color32::WHITE,
                _ if self.full => Color32::BLACK,
                _ if crate::theme::is_own() => crate::theme::pal().list_bg,
                _ => Color32::from_gray(24),
            };
            egui::CentralPanel::default().frame(egui::Frame::default().fill(fill)).show(ui, |ui| self.canvas(ui));
        });
        if self.frames < 7 {
            // показати, коли вікно вже має розмір зображення (або це документ / помилка / довге завантаження)
            let ready = self.doc.is_some() || self.error.is_some() || self.sized_for.is_some() || self.born.elapsed().as_millis() > 600;
            if self.frames < 2 {
                self.frames += 1;
            } else if self.frames >= 3 {
                // показане, але ще «накрите»: відкрити, коли кілька кадрів уже намальовано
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
        if std::mem::take(&mut self.prefs_changed) {
            out.push(ViewOut::Prefs(self.bg, self.on_top, self.info));
        }
        out
    }

    fn keys(&mut self, ctx: &egui::Context, out: &mut Vec<ViewOut>) {
        if self.rename.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.rename = None;
            }
            return;
        }
        // модифікатори — з самої події: швидке Ctrl+2 відпускає Ctrl у тому ж кадрі
        let keys: Vec<(Key, egui::Modifiers, bool)> = ctx.input(|i| {
            i.events.iter().filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, repeat, .. } => Some((*key, *modifiers, *repeat)),
                egui::Event::Copy => Some((Key::C, egui::Modifiers::CTRL, false)),
                _ => None,
            }).collect()
        });
        for (k, mods, repeat) in keys {
            // утримана стрілка: повтор клавіші (~30 разів на секунду) швидший за читання фото (0,1 с і
            // більше) — номер біжив, а на екрані не мінялося нічого. Повтор перегортає лише показане фото.
            if repeat && matches!(k, Key::ArrowRight | Key::PageDown | Key::Space | Key::ArrowLeft | Key::PageUp | Key::Backspace) && !self.current_shown() {
                continue;
            }
            // Ctrl+1…8 — масштаб 100…800 %
            if mods.ctrl {
                let n = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8].iter().position(|x| *x == k);
                if let Some(n) = n {
                    self.zoom = Some((n + 1) as f32);
                    continue;
                }
            }
            match k {
                Key::H if mods.ctrl => self.toggle_hex(),
                Key::C if mods.ctrl => self.copy(),
                Key::S if mods.ctrl => self.crop_save(),
                Key::C => self.sel_mode = !self.sel_mode,
                Key::Escape if self.sel.is_some() => self.sel = None,
                Key::F10 => {
                    self.info = !self.info;
                    self.prefs_changed = true;
                }
                Key::B => self.cycle_bg(),
                Key::T => self.toggle_top(),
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
                        out.push(ViewOut::Delete(p.clone()));
                    }
                }
                Key::Escape if self.full => self.toggle_full(ctx),
                Key::Escape => self.open = false,
                Key::W if mods.ctrl => self.open = false,
                _ => {}
            }
        }
    }

    /// Документ, текст або hex для поточного файлу (для фото без hex — None).
    fn load_doc(&mut self) {
        self.doc = None; // спершу закрити попередній обробник
        let Some(cur) = self.files.get(self.idx).cloned() else { return };
        if self.hex {
            self.doc = Some(crate::docview::hex(&cur));
        } else if !crate::imaging::is_image(&cur) {
            self.doc = Some(crate::docview::open(&cur));
        }
    }

    fn toggle_hex(&mut self) {
        self.hex = !self.hex;
        self.load_doc();
    }

    /// Виділення в пікселях поверненого зображення: (x, y, ширина, висота).
    fn sel_px(&self) -> Option<(u32, u32, u32, u32)> {
        let (img, ..) = self.shown.as_ref()?;
        let s = self.sel?;
        let (dw, dh) = if self.rot % 2 == 1 { (img.height, img.width) } else { (img.width, img.height) };
        let (x0, y0) = ((s.min.x * dw as f32).round() as u32, (s.min.y * dh as f32).round() as u32);
        let (x1, y1) = ((s.max.x * dw as f32).round() as u32, (s.max.y * dh as f32).round() as u32);
        (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
    }

    /// Поточний кадр з поворотом, віддзеркаленням і обрізкою за виділенням.
    fn rendered(&self) -> Option<(u32, u32, Vec<u8>)> {
        let (img, ..) = self.shown.as_ref()?;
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

    /// Ctrl+C: виділене (або все фото) — у буфер обміну.
    fn copy(&mut self) {
        if self.doc.is_some() {
            return;
        }
        let Some((w, h, px)) = self.rendered() else { return };
        let what = if self.sel.is_some() { crate::i18n::t("виділене") } else { crate::i18n::t("фото") };
        let m = if crate::win::clipboard_set_image(w, h, &px) { crate::tr!("Скопійовано в буфер обміну {what}: {w} × {h}", what, w, h) } else { crate::i18n::t("Буфер обміну зайнятий іншою програмою").into() };
        self.set_note(m);
    }

    /// Ctrl+S: зберегти виділене новим файлом поруч з оригіналом (для архіву — поруч з архівом).
    fn crop_save(&mut self) {
        if self.doc.is_some() || self.sel.is_none() {
            return;
        }
        let Some(src) = self.current().cloned() else { return };
        let Some((w, h, px)) = self.rendered() else { return };
        let dir = if is_virtual(&src) { src.ancestors().find(|a| a.is_file()).and_then(Path::parent) } else { src.parent() };
        let Some(dir) = dir.map(Path::to_path_buf) else { return };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| crate::imaging::save_fmt(e).is_some()).unwrap_or_else(|| "png".into());
        let mut out = dir.join(crate::tr!("{stem} (обрізано).{ext}", stem, ext));
        let mut n = 2;
        while out.exists() {
            out = dir.join(crate::tr!("{stem} (обрізано {n}).{ext}", stem, n, ext));
            n += 1;
        }
        let m = match crate::imaging::save_rgba(w, h, &px, &out) {
            Ok(()) => crate::tr!("Збережено «{}» ({w} × {h})", out.file_name().unwrap_or_default().to_string_lossy(), w, h),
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
        let cur = self.zoom.unwrap_or(self.last_fit);
        self.zoom = Some((cur * k).clamp(0.02, 32.0));
    }

    fn start_rename(&mut self) {
        if let Some(p) = self.current().filter(|p| !is_virtual(p)) {
            self.rename = Some(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            self.focus_rename = true;
        }
    }

    /// Виконати команду меню чи кнопки.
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
            Cmd::Info => {
                self.info = !self.info;
                self.prefs_changed = true;
            }
            Cmd::Top => self.toggle_top(),
            Cmd::Slideshow => self.toggle_slideshow(),
            Cmd::Select => self.sel_mode = !self.sel_mode,
            Cmd::Copy => self.copy(),
            Cmd::Crop => self.crop_save(),
            Cmd::Rename => self.start_rename(),
            Cmd::Delete => out.extend(cur.map(ViewOut::Delete)),
            Cmd::Reveal => out.extend(cur.map(ViewOut::Reveal)),
            Cmd::External => out.extend(cur.map(ViewOut::OpenExternal)),
            Cmd::Wallpaper => out.extend(cur.map(ViewOut::Wallpaper)),
            Cmd::Close => self.open = false,
        }
    }

    /// Верхній рядок: меню «Файл / Правка / Вигляд» і кнопки з кольоровими значками.
    fn toolbar(&mut self, ui: &mut egui::Ui, out: &mut Vec<ViewOut>) {
        use crate::menuicons::Tone;
        let virt = self.current().is_some_and(|p| self.facts.get(p).is_some_and(|f| f.0));
        let doc = self.doc.is_some();
        let many = self.files.len() > 1;
        let mut cmd: Option<Cmd> = None;
        // пункт меню: значок, підпис, клавіша
        let mi = |ui: &mut egui::Ui, cmd: &mut Option<Cmd>, icon: &'static str, tone: Tone, label: &str, key: &str, enabled: bool, c: Cmd| {
            let ic = if icon.is_empty() { None } else { crate::menuicons::icon(ui.ctx(), icon, tone) };
            if crate::menuicons::item(ui, enabled, ic, label, key).clicked() {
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
                    crate::menuicons::submenu(ui, crate::i18n::t("Колір фону"), |ui| {
                        for (i, n) in BG_NAMES.iter().enumerate() {
                            mi(ui, &mut cmd, on(self.bg as usize == i), Tone::Text, n, if i == 0 { crate::i18n::t("B — наступний") } else { "" }, true, Cmd::Bg(i as u8));
                        }
                    });
                    mi(ui, &mut cmd, if self.info { "check" } else { "info" }, Tone::Blue, crate::i18n::t("Дані файла поверх фото"), "F10", true, Cmd::Info);
                }
                mi(ui, &mut cmd, if self.hex { "check" } else { "binary" }, Tone::Purple, crate::i18n::t("Шістнадцятковий перегляд"), "Ctrl+H", true, Cmd::Hex);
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
            // кнопки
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
            if let Some((img, bytes, ms)) = self.shown.as_ref().filter(|_| self.doc.is_none()) {
                let frames = match (img.frames, img.anim.len()) {
                    (_, n) if n > 1 => crate::tr!(" · анімація, кадр {}/{n}", self.frame + 1, n),
                    (n, _) if n > 1 => crate::tr!(" · {n} кадрів (показано перший)", n),
                    _ => String::new(),
                };
                ui.label(RichText::new(format!("{} × {} · {ext}{frames}", img.orig.0, img.orig.1)).small().color(dim));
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

    fn canvas(&mut self, ui: &mut egui::Ui) {
        if let Some(d) = &mut self.doc {
            let title = self.files.get(self.idx).map(|p| p.display().to_string()).unwrap_or_default();
            let hwnd = crate::system::window_by_title(&title);
            d.ui(ui, hwnd, self.rename.is_some());
            return;
        }
        let rect = ui.max_rect();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        if let Some(e) = &self.error {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("⚠ {e}"), egui::FontId::proportional(16.0), crate::theme::pal().error);
            return;
        }
        let Some(tex_id) = self.tex.as_ref().map(|t| t.1.id()) else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Завантаження…"), egui::FontId::proportional(15.0), Color32::GRAY);
            return;
        };
        let Some(orig) = self.shown.as_ref().map(|s| s.0.orig) else { return };
        // поки вантажиться наступний файл, на екрані ще попередній — розмір вікна за ним не міняти
        let fresh = self.tex.as_ref().map(|t| &t.0) == self.current();
        let fit = self.fit_scale(rect.size());
        self.last_fit = fit;
        // колесо: без Ctrl — наступне/попереднє, з Ctrl — масштаб
        let (raw, zd, ctrl) = ui.input(|i| {
            let wheel: f32 = i.events.iter().filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                _ => None,
            }).sum();
            (wheel, i.zoom_delta(), i.modifiers.ctrl)
        });
        if resp.hovered() {
            if (zd - 1.0).abs() > 0.001 {
                self.zoom_by(zd);
            } else if !ctrl && raw.abs() > 0.5 {
                // як і стрілки: далі — лише коли поточне фото вже на екрані, інакше швидке колесо
                // проскакує файли, що не встигли завантажитися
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
        if self.sel_tf != (self.rot, self.flip_h, self.flip_v) {
            self.sel_tf = (self.rot, self.flip_h, self.flip_v);
            self.sel = None;
        }
        let selecting = self.sel_mode || ui.input(|i| i.modifiers.shift);
        if resp.dragged() && !selecting && self.sel_drag.is_none() && (size.x > rect.width() || size.y > rect.height()) {
            self.pan += resp.drag_delta();
        }
        if resp.double_clicked() {
            self.toggle_full(&ui.ctx().clone());
        }
        // не відпускати зображення за межі вікна
        let max = ((size - rect.size()) * 0.5).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-max, max);
        let r = egui::Rect::from_center_size(rect.center() + self.pan, size);
        // кути екрана TL, TR, BR, BL отримують кути текстури з урахуванням повороту й віддзеркалення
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
            // шахівка лише під видимою частиною зображення (прозорі ділянки PNG/GIF)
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
        // виділення області
        let to_n = |p: egui::Pos2| egui::pos2(((p.x - r.left()) / r.width()).clamp(0.0, 1.0), ((p.y - r.top()) / r.height()).clamp(0.0, 1.0));
        if resp.drag_started() && selecting {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) {
                self.sel_drag = Some(to_n(p));
                self.sel = None;
            }
        }
        if let Some(a) = self.sel_drag {
            if let Some(p) = resp.interact_pointer_pos() {
                self.sel = Some(egui::Rect::from_two_pos(a, to_n(p)));
            }
            if !resp.dragged() {
                self.sel_drag = None;
                if self.sel_px().is_none_or(|(_, _, w, h)| w < 2 || h < 2) {
                    self.sel = None;
                }
            }
        } else if resp.clicked() && self.sel.is_some() {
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

    /// Накладка з даними файлу (F10).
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
    /// Ручна перевірка декодування одного файла: `TEKA_IMG=шлях cargo test imgview -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn decode_env() {
        let Ok(p) = std::env::var("TEKA_IMG") else { return };
        let l = super::load(std::path::Path::new(&p));
        println!("ms={} bytes={} ok={} err={:?}", l.ms, l.bytes, l.img.is_ok(), l.img.as_ref().err());
        if let Ok(i) = &l.img {
            println!("size={}x{}", i.width, i.height);
        }
    }
}
