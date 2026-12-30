//! The print window of Teka: the pages at the left, the printer and its settings at the right. The pages are painted by the same code
//! and with the measures of the same printer as on paper (`print::Work`), so what is seen is what comes out. Everything that asks a
//! printer or paints goes on in a thread of its own: a printer in the network that is off answers after many seconds.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use eframe::egui::{self, pos2, vec2, Align, Color32, ColorImage, Key, Layout, Rect, RichText, TextureHandle, Ui, Vec2};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::Printing::*;
use windows_sys::Win32::Storage::Xps::*;

use crate::i18n::t;
use crate::print::{Chosen, Job, Running, State, Stop, What, Work};
use crate::win::wide;

/// The pages in the window are so many pixels wide. They are painted `FINE` times bigger first: letters made for few pixels are wider
/// than those of the printer, and their last ones were cut off.
const SHOWN: i32 = 1100;
const FINE: i32 = 2;
/// So many of them are kept.
const KEPT: usize = 14;

/// What the user has chosen; nothing — as the printer has it.
#[derive(Clone, Default, PartialEq)]
struct Set {
    printer: String,
    landscape: Option<bool>,
    paper: Option<i16>,
    /// 1 — one side, 2 — both, turned over the long edge, 3 — over the short one.
    sides: Option<i16>,
    color: Option<bool>,
    copies: u16,
    /// The margins in millimetres.
    edge: Option<i32>,
    /// The sheet of a workbook, None — all of them.
    sheet: Option<usize>,
    /// Everything else, from the window of the printer's own settings.
    base: Option<Arc<Vec<u64>>>,
}

/// What the printer can do and how it stands.
#[derive(Clone, Default)]
struct Caps {
    papers: Vec<(i16, String)>,
    paper: i16,
    sides: i16,
    both_sides: bool,
    colors: bool,
    color: bool,
    /// More copies than one are made by the printer itself.
    copies: bool,
    /// Width and height of the sheet in tenths of a millimetre.
    sheet: (i32, i32),
}

enum Go {
    /// To the chosen printer, these pages.
    Print(Running, Vec<(u32, u32)>),
    /// The window of Windows asks for everything.
    Windows(Running, isize),
}

#[derive(Default)]
struct Shared {
    set: Set,
    /// Grows with every change of `set`: answers to an older one are thrown away.
    turn: u64,
    want: Vec<usize>,
    go: Option<Go>,
    /// Open the settings of the printer over this window.
    props: Option<isize>,
    /// What has been chosen there, for which printer; the sheet lies; copies.
    base: Option<(String, Arc<Vec<u64>>, bool, u16)>,
    props_open: bool,
    closed: bool,
    // answers
    printers: Option<Vec<String>>,
    sheets: Vec<(usize, String)>,
    lies: bool,
    caps: Option<(u64, Caps)>,
    pages: Vec<(u64, usize, ColorImage)>,
    /// How many pages are known, and whether these are all.
    count: (u64, usize, bool),
    wrong: Option<(u64, String)>,
    /// The printer of this turn has not answered for a while.
    slow: Option<u64>,
}

/// An error for any settings: the file itself cannot be printed.
const ALWAYS: u64 = u64::MAX;

type Link = Arc<(Mutex<Shared>, Condvar)>;

fn lock(l: &Link) -> MutexGuard<'_, Shared> {
    l.0.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct PrintWin {
    link: Link,
    title: String,
    owner: isize,
    pub viewer: Option<isize>,
    set: Set,
    turn: u64,
    /// The printers, the one of last time first chosen.
    printers: Vec<String>,
    sheets: Vec<(usize, String)>,
    only: bool,
    ranges: String,
    /// 1.0 — the usual size of the pages in the window.
    zoom: f32,
    /// The page in view, and the one to go to.
    page: usize,
    go_to: Option<usize>,
    typed: Option<String>,
    tex: HashMap<usize, (TextureHandle, u64)>,
    frame: u64,
    asked: Vec<usize>,
    hwnd: isize,
    frames: u8,
    cloaked: isize,
    /// The settings have been changed by the window of the printer.
    fresh: bool,
}

/// The printer and the look of last time, until Teka is closed.
static LAST: Mutex<Option<Set>> = Mutex::new(None);

impl PrintWin {
    pub fn new(what: What, owner: isize, viewer: Option<isize>, ctx: egui::Context) -> PrintWin {
        let link: Link = Arc::default();
        let title = format!("{} — {}", t("Друк"), what.name());
        let (l, c) = (link.clone(), ctx);
        let run = std::thread::Builder::new().name("print".into()).spawn(move || {
            crate::pdfview::com();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker(what, &l, &c)));
            let mut s = lock(&l);
            if r.is_err() {
                s.wrong = Some((ALWAYS, crate::errtext::os(31)));
            }
            // (a press that came while the thread was ending: `Running` ends that job)
            let late = s.go.take();
            drop(s);
            drop(late);
            c.request_repaint();
        });
        if let Err(e) = run {
            lock(&link).wrong = Some((ALWAYS, crate::errtext::io(&e)));
        }
        PrintWin { link, title, owner, viewer, set: Set { copies: 1, ..Default::default() }, turn: 0, printers: Vec::new(), sheets: Vec::new(), only: false, ranges: String::new(), zoom: 1.0, page: 0, go_to: None, typed: None, tex: HashMap::new(), frame: 0, asked: Vec::new(), hwnd: 0, frames: 0, cloaked: 0, fresh: false }
    }

    /// Draws the window. `Some(None)` — closed, `Some(job)` — the printing has begun, and the window is no longer needed.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Option<Job>> {
        let builder = egui::ViewportBuilder::default()
            .with_title(&self.title)
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([660.0, 460.0])
            // hidden until the first frame is drawn (otherwise — a white flash)
            .with_visible(false)
            .with_icon(egui::IconData { rgba: crate::icons::app_icon(64), width: 64, height: 64 });
        #[cfg(debug_assertions)]
        let builder = crate::testapi::builder(builder);
        let vid = egui::ViewportId::from_hash_of("teka-print");
        let out = ctx.show_viewport_immediate(vid, builder, |ui, _| {
            let vctx = ui.ctx().clone();
            crate::app::note_popups(&vctx);
            self.take(&vctx);
            let mut out = self.body(ui);
            let list = crate::app::popup_has_keys(&vctx);
            let (esc, system) = vctx.input(|i| (i.key_pressed(Key::Escape), i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::P)));
            if vctx.input(|i| i.viewport().close_requested()) || esc && !list {
                out = Some(Press::Close);
            } else if system && !self.printers.is_empty() {
                out = Some(Press::Windows);
            }
            out
        });
        self.uncover(ctx, vid);
        let job = match out? {
            Press::Close => return Some(None),
            Press::Print => {
                *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Set { copies: 1, ..self.set.clone() });
                let j = Job::new(State::Ready);
                lock(&self.link).go = Some(Go::Print(Running::new(j.clone(), ctx.clone()), if self.only { ranges(&self.ranges).unwrap_or_default() } else { Vec::new() }));
                j
            }
            Press::Windows => {
                let j = Job::new(State::Asking);
                lock(&self.link).go = Some(Go::Windows(Running::new(j.clone(), ctx.clone()), self.owner));
                j
            }
        };
        self.link.1.notify_all();
        Some(Some(job))
    }

    /// The first frames of a window are white: it is shown when it has been drawn (as `ImgView::show` does).
    fn uncover(&mut self, ctx: &egui::Context, vid: egui::ViewportId) {
        if self.frames >= 7 {
            return;
        }
        self.frames += 1;
        if self.hwnd == 0 {
            let h = crate::system::window_by_title(&self.title);
            if h.is_null() {
                self.frames = self.frames.min(2);
            } else {
                self.hwnd = h as isize;
                crate::win::set_dark_titlebar(h, crate::theme::is_dark());
                #[cfg(debug_assertions)]
                let place = !crate::testapi::enabled();
                #[cfg(not(debug_assertions))]
                let place = true;
                if let Some(m) = crate::win::monitor_of(self.owner as *mut c_void).filter(|_| place && self.owner != 0) {
                    crate::win::move_to_monitor(h, m.0);
                }
            }
        }
        if self.frames == 4 && self.hwnd != 0 {
            crate::win::cloak(self.hwnd as *mut c_void, true);
            self.cloaked = self.hwnd;
            if crate::win::is_topmost(self.owner as *mut c_void) {
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            }
            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
        }
        if self.frames == 7 && self.cloaked != 0 {
            crate::win::cloak(self.cloaked as *mut c_void, false);
            self.cloaked = 0;
        }
        ctx.request_repaint();
    }

    /// The answers of the thread.
    fn take(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let mut s = lock(&self.link);
        if self.printers.is_empty() {
            if let Some(p) = &s.printers {
                self.printers = p.clone();
                self.sheets = s.sheets.clone();
                // (the thread has chosen the usual one of Windows, or the one of last time)
                self.set = s.set.clone();
                self.turn = s.turn;
            }
        }
        if let Some((p, base, lies, copies)) = s.base.take().filter(|b| b.0 == self.set.printer) {
            self.set = Set { printer: p, copies, edge: self.set.edge, sheet: self.set.sheet, landscape: Some(lies), base: Some(base), ..Default::default() };
            self.fresh = true;
        }
        for (turn, n, img) in std::mem::take(&mut s.pages) {
            if turn == self.turn {
                self.tex.insert(n, (ctx.load_texture(format!("print:{n}"), img, egui::TextureOptions::LINEAR), self.frame));
                self.asked.retain(|a| *a != n);
            }
        }
        drop(s);
        while self.tex.len() > KEPT {
            let Some(old) = self.tex.iter().filter(|t| t.1 .1 + 2 < self.frame).min_by_key(|t| t.1 .1).map(|t| *t.0) else { break };
            self.tex.remove(&old);
        }
    }

    fn body(&mut self, ui: &mut Ui) -> Option<Press> {
        let pl = crate::theme::pal();
        let (caps, count, wrong, lies) = {
            let s = lock(&self.link);
            let now = |t: u64| t == self.turn;
            (s.caps.clone().filter(|c| now(c.0)).map(|c| c.1), if now(s.count.0) { (s.count.1, s.count.2) } else { (0, false) }, s.wrong.clone().filter(|w| now(w.0) || w.0 == ALWAYS).map(|w| w.1), s.lies)
        };
        let before = self.set.clone();
        let mut out = None;
        egui::Panel::right("print-set")
            .resizable(false)
            .exact_size(370.0)
            .frame(egui::Frame::default().fill(pl.panel).inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| out = self.settings(ui, caps.as_ref(), count, wrong.as_deref(), lies));
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(if crate::theme::is_dark() { Color32::from_gray(24) } else { Color32::from_gray(205) }))
            .show(ui, |ui| {
                let all = ui.max_rect();
                let foot = Rect::from_min_max(pos2(all.left(), all.bottom() - 36.0), all.max);
                let list = Rect::from_min_max(all.min, pos2(all.right(), foot.top()));
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| self.sheets(ui, caps.as_ref(), count, wrong.as_deref()));
                ui.painter().rect_filled(foot, 0.0, pl.toolbar);
                ui.scope_builder(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(12.0, 4.0))).layout(Layout::left_to_right(Align::Center)), |ui| self.foot(ui, count));
            });
        // (what came from the window of the printer is in `before` already)
        let fresh = std::mem::take(&mut self.fresh);
        if self.set != before || fresh {
            // another printer has papers and sides of its own
            if self.set.printer != before.printer {
                (self.set.paper, self.set.sides, self.set.color, self.set.base) = (None, None, None, None);
            }
            // (the number of copies does not change the pages)
            let same = !fresh && Set { copies: before.copies, ..self.set.clone() } == before && self.set.base == before.base;
            let mut s = lock(&self.link);
            s.set = self.set.clone();
            if !same {
                s.turn += 1;
                self.turn = s.turn;
                s.want.clear();
                self.asked.clear();
                self.tex.clear();
            }
            drop(s);
            self.link.1.notify_all();
            ui.ctx().request_repaint();
        }
        out
    }

    fn settings(&mut self, ui: &mut Ui, caps: Option<&Caps>, (count, all): (usize, bool), wrong: Option<&str>, lies: bool) -> Option<Press> {
        let mut out = None;
        crate::app::dialog_style(ui);
        let picked = if self.only { ranges(&self.ranges) } else { Some(Vec::new()) };
        let pages = picked.as_ref().map_or(0, |r| crate::print::chosen(r, count));
        let sides = self.set.sides.or(caps.map(|c| c.sides)).unwrap_or(1);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Друк")).size(20.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let dim = crate::theme::pal().dim;
                if count > 0 && all {
                    let sheets = if sides > 1 { pages.div_ceil(2) } else { pages } * self.set.copies as usize;
                    ui.label(RichText::new(crate::tr!("Аркушів: {}", sheets)).color(dim));
                } else if wrong.is_none() {
                    ui.label(RichText::new(if count > 1 { crate::tr!("Сторінок: {}…", count) } else { t("Готую сторінки…").into() }).color(dim));
                }
            });
        });
        ui.add_space(8.0);
        const NAME: f32 = 100.0;
        let foot = 28.0 + 28.0 + 24.0;
        let high = (ui.available_height() - foot).max(120.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), high), Layout::top_down(Align::Min), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                let row = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui, f32)| {
                    ui.horizontal(|ui| {
                        crate::app::label_in(ui, [NAME, 28.0], egui::Label::new(name).truncate());
                        let w = ui.available_width() - 14.0;
                        // (a long name of a printer made its field wider than the others)
                        ui.scope(|ui| {
                            ui.set_max_width(w);
                            add(ui, w);
                        });
                    });
                    ui.add_space(4.0);
                };
                row(ui, t("Принтер"), &mut |ui, w| {
                    let set = &mut self.set.printer;
                    let shown = if set.is_empty() && !self.printers.is_empty() { t("Принтерів немає").to_string() } else { set.clone() };
                    let r = egui::ComboBox::from_id_salt("print-printer").width(w).truncate().selected_text(shown).show_ui(ui, |ui| {
                        for p in self.printers.iter().filter(|p| !p.is_empty()) {
                            ui.selectable_value(set, p.clone(), p);
                        }
                    }).response;
                        named(&r, t("Принтер"));
                });
                let busy = lock(&self.link).props_open;
                ui.horizontal(|ui| {
                    ui.add_space(NAME + 8.0);
                    if ui.add_enabled(caps.is_some() && !busy, egui::Link::new(t("Властивості принтера…"))).clicked() {
                        lock(&self.link).props = Some(self.hwnd);
                        self.link.1.notify_all();
                    }
                });
                if self.sheets.len() > 1 {
                    row(ui, t("Аркуш"), &mut |ui, w| {
                        let name = self.set.sheet.and_then(|n| self.sheets.iter().find(|s| s.0 == n)).map_or(t("Усі аркуші"), |s| s.1.as_str());
                        let r = egui::ComboBox::from_id_salt("print-sheet").width(w).truncate().selected_text(name).show_ui(ui, |ui| {
                            for (n, name) in &self.sheets {
                                ui.selectable_value(&mut self.set.sheet, Some(*n), name);
                            }
                            ui.separator();
                            ui.selectable_value(&mut self.set.sheet, None, t("Усі аркуші"));
                        }).response;
                        named(&r, t("Аркуш"));
                    });
                }
                row(ui, t("Сторінки"), &mut |ui, w| {
                    let r = egui::ComboBox::from_id_salt("print-pages").width(w).selected_text(if self.only { t("Вибрані") } else { t("Усі") }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.only, false, t("Усі"));
                        ui.selectable_value(&mut self.only, true, t("Вибрані"));
                    }).response;
                        named(&r, t("Сторінки"));
                });
                if self.only {
                    row(ui, "", &mut |ui, w| {
                        let bad = picked.is_none() && !self.ranges.trim().is_empty();
                        let mut e = egui::TextEdit::singleline(&mut self.ranges).desired_width(w).hint_text("1-5, 8").margin(egui::Margin::symmetric(8, 5));
                        if bad {
                            e = e.text_color(crate::theme::pal().error);
                        }
                        if ui.add(e).changed() {
                            // what is typed is brought into view
                            self.go_to = ranges(&self.ranges).and_then(|r| r.iter().map(|x| x.0 as usize - 1).min()).filter(|n| *n < count);
                        }
                    });
                }
                row(ui, t("Копії"), &mut |ui, _| {
                    ui.add(egui::DragValue::new(&mut self.set.copies).range(1..=999));
                });
                row(ui, t("Орієнтація"), &mut |ui, w| {
                    let mut on = self.set.landscape.unwrap_or(lies);
                    let name = |on| if on { t("Горизонтальна") } else { t("Вертикальна") };
                    let r = egui::ComboBox::from_id_salt("print-lies").width(w).selected_text(name(on)).show_ui(ui, |ui| {
                        for v in [false, true] {
                            if ui.selectable_value(&mut on, v, name(v)).clicked() {
                                self.set.landscape = Some(v);
                            }
                        }
                    }).response;
                        named(&r, t("Орієнтація"));
                });
                row(ui, t("Поля"), &mut |ui, w| {
                    let mut v = self.set.edge.unwrap_or(crate::print::EDGE);
                    let name = |v: i32| match v {
                        0 => t("Найменші").to_string(),
                        5 => crate::tr!("Вузькі, {} мм", v),
                        20 => crate::tr!("Широкі, {} мм", v),
                        _ => crate::tr!("Звичайні, {} мм", v),
                    };
                    let r = egui::ComboBox::from_id_salt("print-edge").width(w).selected_text(name(v)).show_ui(ui, |ui| {
                        for x in [crate::print::EDGE, 5, 20, 0] {
                            if ui.selectable_value(&mut v, x, name(x)).clicked() {
                                self.set.edge = Some(x);
                            }
                        }
                    }).response;
                        named(&r, t("Поля"));
                });
                let Some(c) = caps else { return };
                if !c.papers.is_empty() {
                    row(ui, t("Папір"), &mut |ui, w| {
                        let mut p = self.set.paper.unwrap_or(c.paper);
                        let name = c.papers.iter().find(|x| x.0 == p).map_or("", |x| x.1.as_str());
                        let r = egui::ComboBox::from_id_salt("print-paper").width(w).truncate().selected_text(name).show_ui(ui, |ui| {
                            for (id, name) in &c.papers {
                                if ui.selectable_value(&mut p, *id, name).clicked() {
                                    self.set.paper = Some(*id);
                                }
                            }
                        }).response;
                        named(&r, t("Папір"));
                    });
                }
                if c.both_sides {
                    row(ui, t("Двосторонній"), &mut |ui, w| {
                        let mut v = sides;
                        let name = |v| match v {
                            2 => t("За довгим краєм"),
                            3 => t("За коротким краєм"),
                            _ => t("Ні"),
                        };
                        let r = egui::ComboBox::from_id_salt("print-sides").width(w).truncate().selected_text(name(v)).show_ui(ui, |ui| {
                            for x in 1..=3 {
                                if ui.selectable_value(&mut v, x, name(x)).clicked() {
                                    self.set.sides = Some(x);
                                }
                            }
                        }).response;
                        named(&r, t("Двосторонній"));
                    });
                }
                if c.colors {
                    row(ui, t("Колір"), &mut |ui, w| {
                        let mut v = self.set.color.unwrap_or(c.color);
                        let name = |v| if v { t("Кольоровий") } else { t("Чорно-білий") };
                        let r = egui::ComboBox::from_id_salt("print-color").width(w).selected_text(name(v)).show_ui(ui, |ui| {
                            for x in [true, false] {
                                if ui.selectable_value(&mut v, x, name(x)).clicked() {
                                    self.set.color = Some(x);
                                }
                            }
                        }).response;
                        named(&r, t("Колір"));
                    });
                }
            });
        });
        if ui.add_enabled(!self.printers.is_empty(), egui::Link::new(t("Вікно друку Windows…"))).on_hover_text("Ctrl+Shift+P").clicked() {
            out = Some(Press::Windows);
        }
        let ready = wrong.is_none() && !lock(&self.link).props_open && caps.is_some() && count > 0 && picked.is_some() && (pages > 0 || !all) && !self.set.printer.is_empty();
        let list = crate::app::popup_has_keys(ui.ctx());
        let enter = !list && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any());
        match crate::app::dialog_buttons(ui, Some((t("Друкувати"), ready)), t("Скасувати"), |_| {}) {
            Some(true) => out = Some(Press::Print),
            Some(false) => out = Some(Press::Close),
            // (Enter in the field with the number of the page goes to that page)
            None if enter && ready && self.typed.is_none() && self.frames >= 7 => out = Some(Press::Print),
            None => {}
        }
        out
    }

    /// Under the pages: which one is in view, and how big they are.
    fn foot(&mut self, ui: &mut Ui, (count, all): (usize, bool)) {
        if count == 0 {
            return;
        }
        let button = |ui: &mut Ui, on: bool, icon: &'static str, tip: &str| {
            let i = crate::menuicons::icon(ui.ctx(), icon, crate::menuicons::Tone::Text);
            let b = i.map_or(egui::Button::new(tip), |i| egui::Button::image(egui::Image::new((i, vec2(16.0, 16.0)))));
            let r = ui.add_enabled(on, b.min_size(vec2(28.0, 26.0))).on_hover_text(tip);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, tip));
            r.clicked()
        };
        if button(ui, self.page > 0, "arrow-left", t("Попередня сторінка")) {
            self.go_to = Some(self.page - 1);
        }
        let mut s = self.typed.clone().unwrap_or_else(|| (self.page + 1).to_string());
        let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(36.0).align(egui::Align2::CENTER_CENTER).margin(egui::Margin::symmetric(6, 4)));
        if r.has_focus() {
            self.typed = Some(s.clone());
        }
        if r.lost_focus() {
            if let Some(n) = self.typed.take().and_then(|s| s.trim().parse::<usize>().ok()).filter(|n| *n > 0) {
                self.go_to = Some((n - 1).min(count - 1));
            }
        }
        ui.label(format!("/ {count}{}", if all { "" } else { "…" }));
        if button(ui, self.page + 1 < count, "arrow-right", t("Наступна сторінка")) {
            self.go_to = Some(self.page + 1);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, self.zoom < 3.0, "zoom-in", t("Збільшити")) {
                self.zoom = (self.zoom * 1.25).min(3.0);
            }
            // (a narrow window)
            if ui.available_width() > 90.0 {
                ui.label(format!("{:.0}%", self.zoom * 100.0));
            }
            if button(ui, self.zoom > 0.4, "zoom-out", t("Зменшити")) {
                self.zoom = (self.zoom * 0.8).max(0.4);
            }
        });
    }

    fn sheets(&mut self, ui: &mut Ui, caps: Option<&Caps>, (count, all): (usize, bool), wrong: Option<&str>) {
        let mid = ui.max_rect().center();
        if let Some(w) = wrong {
            let r = Rect::from_center_size(mid, vec2((ui.max_rect().width() - 40.0).min(420.0), 80.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Center)), |ui| ui.add(egui::Label::new(RichText::new(w).size(15.0)).wrap()));
            return;
        }
        let Some(c) = caps.filter(|c| count > 0 && c.sheet.0 > 0 && c.sheet.1 > 0) else {
            ui.put(Rect::from_center_size(mid, Vec2::splat(28.0)), egui::Spinner::new());
            if caps.is_none() && lock(&self.link).slow == Some(self.turn) {
                let r = Rect::from_center_size(mid + vec2(0.0, 60.0), vec2((ui.max_rect().width() - 40.0).min(420.0), 60.0));
                let text = crate::tr!("Принтер «{}» ще не відповів: можливо, він спить або вимкнений. Зачекайте або виберіть інший.", self.set.printer);
                ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Center)), |ui| ui.add(egui::Label::new(text).wrap()));
            }
            return;
        };
        // no shade over the white pages at the edges
        ui.spacing_mut().scroll.fade.strength = 0.0;
        const GAP: f32 = 16.0;
        let ratio = c.sheet.1 as f32 / c.sheet.0 as f32;
        // a sheet that lies takes the width, one that stands not more than is easy to read
        let w = (ui.available_width() - 2.0 * GAP - 14.0).min(760.0).min((ui.available_height() - 2.0 * GAP).max(200.0) * 1.35 / ratio).max(120.0);
        let w = (w * self.zoom).floor();
        let step = (w * ratio).round() + GAP;
        let picked = if self.only { ranges(&self.ranges).unwrap_or_default() } else { Vec::new() };
        let mut want = Vec::new();
        let mut area = egui::ScrollArea::both().auto_shrink([false; 2]);
        if let Some(n) = self.go_to.take() {
            area = area.vertical_scroll_offset(n as f32 * step);
        }
        area.show_viewport(ui, |ui, view| {
            ui.set_height(step * count as f32 + GAP);
            ui.set_width((w + 2.0 * GAP).max(ui.available_width()));
            // the page that takes the middle of the view
            self.page = (((view.center().y - GAP) / step).max(0.0) as usize).min(count - 1);
            let at = ui.min_rect().min;
            let left = ((ui.available_width() - w) / 2.0).max(GAP).round();
            let first = ((view.min.y - GAP) / step).max(0.0) as usize;
            for n in first..count {
                let top = GAP + n as f32 * step;
                if top > view.max.y {
                    break;
                }
                let r = Rect::from_min_size(at + vec2(left, top), vec2(w, step - GAP));
                ui.painter().rect_filled(r.translate(vec2(2.0, 3.0)), 0.0, Color32::from_black_alpha(60));
                ui.painter().rect_filled(r, 0.0, Color32::WHITE);
                want.push(n);
                match self.tex.get_mut(&n) {
                    Some((t, seen)) => {
                        *seen = self.frame;
                        ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => egui::Spinner::new().paint_at(ui, Rect::from_center_size(r.center(), Vec2::splat(28.0))),
                }
                // what will not be printed
                if self.only && !(crate::print::in_ranges(&picked, n) && !picked.is_empty()) {
                    ui.painter().rect_filled(r, 0.0, Color32::from_gray(128).gamma_multiply(0.6));
                }
                let resp = ui.interact(r, ui.scope_id().with(("sheet", n)), egui::Sense::hover());
                let name = crate::tr!("Сторінка {}", n + 1);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
            }
        });
        // the next one is ready before it is reached
        if let Some(l) = want.last().copied().filter(|l| l + 1 < count) {
            want.push(l + 1);
        }
        want.retain(|n| !self.tex.contains_key(n));
        if want != self.asked {
            self.asked = want.clone();
            lock(&self.link).want = want;
            self.link.1.notify_all();
        }
        let _ = all;
    }
}

impl Drop for PrintWin {
    fn drop(&mut self) {
        lock(&self.link).closed = true;
        self.link.1.notify_all();
    }
}

/// The name of a list for those who hear the window.
fn named(r: &egui::Response, name: &str) {
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
}

#[derive(Clone, Copy)]
enum Press {
    Close,
    Print,
    Windows,
}

/// “1-5, 8, 11-” as pairs; None — it cannot be understood.
fn ranges(s: &str) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::new();
    // “2 - 3”
    let mut s = s.replace(['–', '—'], "-");
    while s.contains(" -") || s.contains("- ") {
        s = s.replace(" -", "-").replace("- ", "-");
    }
    for p in s.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = p.split_once('-').unwrap_or((p, p));
        let num = |s: &str, none: u32| if s.is_empty() { Some(none) } else { s.parse::<u32>().ok().filter(|n| *n > 0) };
        if a.is_empty() && b.is_empty() {
            return None;
        }
        let (a, b) = (num(a, 1)?, num(b, 99_999)?);
        out.push((a.min(b), a.max(b)));
    }
    (!out.is_empty()).then_some(out)
}

// ---------------------------------------------------------------- the thread

fn worker(what: What, link: &Link, ctx: &egui::Context) {
    // (for the settings it was counted with: they may be others by now)
    let wrong = |turn: u64, s: String| {
        let mut l = lock(link);
        l.wrong = Some((turn, s));
        drop(l);
        ctx.request_repaint();
    };
    let mut work = match Work::open(what) {
        Ok(w) => w,
        Err(Stop::Wrong(e)) => return wrong(ALWAYS, e),
        Err(Stop::Cancelled) => return,
    };
    {
        let (names, usual) = printers();
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|l| names.contains(&l.printer));
        let mut s = lock(link);
        s.lies = work.lies();
        let (sheets, sheet) = work.sheets();
        s.sheets = sheets;
        s.set = match last {
            Some(l) => Set { landscape: None, base: None, copies: 1, sheet, ..l },
            None => Set { printer: if usual.is_empty() { names.first().cloned().unwrap_or_default() } else { usual }, copies: 1, sheet, ..Default::default() },
        };
        s.turn = 1;
        s.printers = Some(if names.is_empty() { vec![String::new()] } else { names });
    }
    ctx.request_repaint();
    let mut turn = 0;
    // the measures of the printer that is chosen now
    let mut dc: Option<Measure> = None;
    let mut mono = false;
    // pages counted so far
    let mut known = 0;
    let mut over = true;
    loop {
        enum Do {
            Props(Set, isize, bool),
            Lay(Set, bool),
            Go(Go, Set, bool),
            Page(usize),
            Count,
        }
        let what = {
            let mut s = lock(link);
            loop {
                if let Some(g) = s.go.take() {
                    break Do::Go(g, s.set.clone(), s.lies);
                }
                if s.closed {
                    drop(s);
                    // the letters are let go before the DC they are chosen in
                    work.clear();
                    return;
                }
                if let Some(h) = s.props.take() {
                    s.props_open = true;
                    break Do::Props(s.set.clone(), h, s.lies);
                }
                if s.turn != turn {
                    turn = s.turn;
                    break Do::Lay(s.set.clone(), s.lies);
                }
                // (nothing to ask for when the printer has failed)
                if dc.is_some() && !s.want.is_empty() {
                    break Do::Page(s.want.remove(0));
                }
                if dc.is_some() && !over {
                    break Do::Count;
                }
                s = link.1.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        match what {
            Do::Props(set, owner, lies) => {
                // the driver opens its window here: it wants a thread of the kind that windows have
                let new = std::thread::scope(|s| s.spawn(|| {
                    crate::win::com_init();
                    properties(&set, owner, lies)
                }).join()).ok().flatten();
                let mut s = lock(link);
                s.props_open = false;
                s.base = new.map(|(b, lies, copies)| (set.printer.clone(), Arc::new(b), lies, copies));
                drop(s);
                ctx.request_repaint();
            }
            Do::Lay(set, lies) => {
                work.clear();
                work.edge = set.edge.unwrap_or(crate::print::EDGE);
                work.choose(set.sheet);
                dc = None;
                (known, over) = (0, true);
                if set.printer.is_empty() {
                    wrong(turn, t("У Windows немає жодного принтера").into());
                    continue;
                }
                // a printer that sleeps took 49 s: meanwhile another one can be chosen, so it is asked beside
                let (tx, rx) = std::sync::mpsc::channel();
                let asked = set.clone();
                let run = std::thread::Builder::new().name("print-ask".into()).spawn(move || {
                    #[cfg(debug_assertions)]
                    if let Some(ms) = std::env::var("TEKA_TEST_PRINTER_MS").ok().filter(|_| crate::testapi::enabled()).and_then(|v| v.parse().ok()) {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                    }
                    let got = mode(&asked, lies).and_then(|(mode, caps)| {
                        // SAFETY: the name and the settings live through the call
                        let m = Measure(unsafe { CreateICW(null(), wide(&asked.printer).as_ptr(), null(), mode.as_ptr() as *const DEVMODEW) });
                        (!m.0.is_null()).then_some((m, caps))
                    });
                    // (nobody waits any more: the DC goes with the answer)
                    let _ = tx.send(got);
                });
                let since = std::time::Instant::now();
                let answer = loop {
                    use std::sync::mpsc::RecvTimeoutError;
                    if run.is_err() {
                        break Some(None);
                    }
                    match rx.recv_timeout(std::time::Duration::from_millis(40)) {
                        Ok(a) => break Some(a),
                        Err(RecvTimeoutError::Disconnected) => break Some(None),
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    let mut s = lock(link);
                    if s.closed || s.go.is_some() || s.turn != turn {
                        break None;
                    }
                    if s.slow != Some(turn) && since.elapsed().as_millis() > 1500 {
                        s.slow = Some(turn);
                        drop(s);
                        ctx.request_repaint();
                    }
                };
                let Some(answer) = answer else { continue };
                let Some((m, caps)) = answer else {
                    wrong(turn, crate::tr!("Принтер «{}» не відповідає", set.printer));
                    continue;
                };
                mono = !set.color.unwrap_or(caps.color) || !caps.colors;
                let caps = Caps { sheet: sheet(m.0), ..caps };
                {
                    let mut s = lock(link);
                    if s.turn == turn {
                        s.caps = Some((turn, caps));
                    }
                }
                // SAFETY: the DC lives until `work.clear()`
                if let Err(e) = unsafe { work.lay(m.0) } {
                    if let Stop::Wrong(e) = e {
                        wrong(turn, e);
                    }
                    work.clear();
                    continue;
                }
                dc = Some(m);
                over = false;
            }
            Do::Count => {
                // page after page without painting: how many there are, and the first ones are asked for meanwhile
                let dc = dc.as_ref().map_or(null_mut(), |d| d.0);
                match work.count() {
                    Some(n) => (known, over) = (n, true),
                    None => match unsafe { work.page(dc, known, false, &mut || Ok(())) } {
                        Ok(true) => known += 1,
                        Ok(false) => over = true,
                        Err(Stop::Wrong(e)) => {
                            wrong(turn, e);
                            over = true;
                        }
                        Err(Stop::Cancelled) => over = true,
                    },
                }
                lock(link).count = (turn, known, over);
                ctx.request_repaint();
            }
            Do::Page(n) => {
                let Some(d) = &dc else { continue };
                match shown(&mut work, d.0, n, mono) {
                    Ok(Some(img)) => {
                        lock(link).pages.push((turn, n, img));
                        ctx.request_repaint();
                    }
                    Ok(None) | Err(Stop::Cancelled) => {}
                    Err(Stop::Wrong(e)) => wrong(turn, e),
                }
            }
            Do::Go(Go::Windows(job, owner), set, _) => {
                work.clear();
                // (what was changed a moment ago has not been laid out yet)
                work.edge = set.edge.unwrap_or(crate::print::EDGE);
                work.choose(set.sheet);
                crate::print::by_windows(work, owner, &job.job, ctx);
                return;
            }
            Do::Go(Go::Print(job, ranges), set, lies) => {
                work.clear();
                let r = match mode(&set, lies) {
                    Some((mode, caps)) => {
                        // the printer makes the copies, or each is printed as a whole
                        let times = if caps.copies { 1 } else { set.copies.max(1) };
                        // SAFETY: the name and the settings live through the call
                        let dc = unsafe { CreateDCW(null(), wide(&set.printer).as_ptr(), null(), mode.as_ptr() as *const DEVMODEW) };
                        match Chosen::new(dc, ranges) {
                            Some(to) => crate::print::send(work, to, times, &job.job, ctx),
                            None => Err(Stop::Wrong(crate::tr!("Принтер «{}» не відповідає", set.printer))),
                        }
                    }
                    None => Err(Stop::Wrong(crate::tr!("Принтер «{}» не відповідає", set.printer))),
                };
                job.job.end(r, ctx);
                return;
            }
        }
    }
}

/// Width and height of the sheet: not in dots, which some printers have closer in one direction than in the other.
fn sheet(dc: HDC) -> (i32, i32) {
    let g = |i: u32| unsafe { GetDeviceCaps(dc, i as i32) } as i64;
    let mm = |dots: i64, dpi: i64| (dots * 254 / dpi.max(36)).clamp(1, 1_000_000) as i32;
    (mm(g(PHYSICALWIDTH), g(LOGPIXELSX)), mm(g(PHYSICALHEIGHT), g(LOGPIXELSY)))
}

struct Measure(HDC);
// SAFETY: one thread at a time uses it
unsafe impl Send for Measure {}

impl Drop for Measure {
    fn drop(&mut self) {
        unsafe { DeleteDC(self.0) };
    }
}

/// The printers of this user and the usual one.
fn printers() -> (Vec<String>, String) {
    // a test copy knows only the printer that writes files
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() {
        let p = "Microsoft Print to PDF".to_string();
        return (vec![p.clone()], p);
    }
    unsafe {
        let text = |p: *const u16| if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..1024).take_while(|i| *p.add(*i) != 0).count())) };
        let (mut need, mut n) = (0u32, 0u32);
        let kinds = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        EnumPrintersW(kinds, null(), 4, null_mut(), 0, &mut need, &mut n);
        // (of eight bytes each: the records hold pointers)
        let mut buf = vec![0u64; (need as usize).div_ceil(8) + 1];
        let mut names = Vec::new();
        if EnumPrintersW(kinds, null(), 4, buf.as_mut_ptr() as *mut u8, need, &mut need, &mut n) != 0 {
            let all = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, n as usize);
            names = all.iter().map(|p| text(p.pPrinterName)).filter(|p| !p.is_empty()).collect();
        }
        names.sort_by_key(|n| n.to_lowercase());
        let mut b = [0u16; 1024];
        let mut len = b.len() as u32;
        let usual = if GetDefaultPrinterW(b.as_mut_ptr(), &mut len) != 0 { text(b.as_ptr()) } else { String::new() };
        (names, usual)
    }
}

/// The settings of the printer with what the user has chosen, and what it can do. None — it does not answer.
fn mode(set: &Set, lies: bool) -> Option<(Vec<u64>, Caps)> {
    let name = wide(&set.printer);
    unsafe {
        let mut h = null_mut();
        if OpenPrinterW(name.as_ptr(), &mut h, null()) == 0 {
            return None;
        }
        struct Close(*mut c_void);
        impl Drop for Close {
            fn drop(&mut self) {
                unsafe { ClosePrinter(self.0) };
            }
        }
        let _close = Close(h);
        let size = DocumentPropertiesW(null_mut(), h, name.as_ptr(), null_mut(), null(), 0);
        if size < size_of::<DEVMODEW>() as i32 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
        let m = buf.as_mut_ptr() as *mut DEVMODEW;
        match &set.base {
            Some(b) if b.len() == buf.len() => buf.copy_from_slice(b),
            _ if DocumentPropertiesW(null_mut(), h, name.as_ptr(), m, null(), DM_OUT_BUFFER) < 0 => return None,
            _ => {}
        }
        let m = buf.as_mut_ptr() as *mut DEVMODEW;
        let can = |what| DeviceCapabilitiesW(name.as_ptr(), null(), what, null_mut(), m);
        let mut caps = Caps { both_sides: can(DC_DUPLEX) == 1, colors: can(DC_COLORDEVICE) == 1, copies: can(DC_COPIES) >= set.copies as i32, ..Default::default() };
        let n = can(DC_PAPERS).clamp(0, 2000) as usize;
        if n > 0 && can(DC_PAPERNAMES) as usize == n {
            // (room for papers that somebody adds between two of these questions: the driver writes as many as it has)
            let (mut ids, mut names) = (vec![0u16; n + 256], vec![0u16; (n + 256) * 64]);
            let a = DeviceCapabilitiesW(name.as_ptr(), null(), DC_PAPERS, ids.as_mut_ptr(), m);
            let b = DeviceCapabilitiesW(name.as_ptr(), null(), DC_PAPERNAMES, names.as_mut_ptr(), m);
            ids.truncate(a.min(b).max(0) as usize);
            let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(64)]);
            caps.papers = ids.iter().zip(names.chunks_exact(64)).map(|(id, b)| (*id as i16, text(b))).filter(|p| !p.1.trim().is_empty()).collect();
        }
        {
            let d = &mut *m;
            d.Anonymous1.Anonymous1.dmOrientation = if set.landscape.unwrap_or(lies) { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT } as i16;
            d.dmFields |= DM_ORIENTATION;
            if let Some(p) = set.paper {
                d.Anonymous1.Anonymous1.dmPaperSize = p;
                d.dmFields = d.dmFields & !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME) | DM_PAPERSIZE;
            }
            if let Some(s) = set.sides.filter(|_| caps.both_sides) {
                d.dmDuplex = s;
                d.dmFields |= DM_DUPLEX;
            }
            if let Some(c) = set.color.filter(|_| caps.colors) {
                d.dmColor = if c { DMCOLOR_COLOR } else { DMCOLOR_MONOCHROME };
                d.dmFields |= DM_COLOR;
            }
            // always: the settings of the driver may hold another number than the window shows
            d.Anonymous1.Anonymous1.dmCopies = if caps.copies { set.copies.max(1) as i16 } else { 1 };
            d.dmFields |= DM_COPIES;
            if caps.copies && set.copies > 1 {
                d.dmCollate = DMCOLLATE_TRUE;
                d.dmFields |= DM_COLLATE;
            }
        }
        // the driver looks through it: what does not go together it puts right
        if DocumentPropertiesW(null_mut(), h, name.as_ptr(), m, m, DM_IN_BUFFER | DM_OUT_BUFFER) < 0 {
            return None;
        }
        let d = &*m;
        caps.paper = d.Anonymous1.Anonymous1.dmPaperSize;
        caps.sides = if caps.both_sides { d.dmDuplex.clamp(1, 3) } else { 1 };
        caps.color = d.dmColor != DMCOLOR_MONOCHROME;
        Some((buf, caps))
    }
}

/// The settings of the printer in the window of its driver; None — cancelled. True — the sheet lies.
fn properties(set: &Set, owner: isize, lies: bool) -> Option<(Vec<u64>, bool, u16)> {
    let (mut buf, caps) = mode(set, lies)?;
    // where Teka makes the copies the driver has been told of one, and that says nothing
    let number = |n: i16| if caps.copies { n.clamp(1, 999) as u16 } else { set.copies };
    // a test copy opens no windows of others
    // (`TEKA_TEST_PROPS=1`: as if A3, lying, and three copies had been chosen there)
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() {
        std::env::var_os("TEKA_TEST_PROPS")?;
        // SAFETY: `mode` has filled it
        let d = unsafe { &mut *(buf.as_mut_ptr() as *mut DEVMODEW) };
        (d.Anonymous1.Anonymous1.dmPaperSize, d.Anonymous1.Anonymous1.dmOrientation, d.Anonymous1.Anonymous1.dmCopies) = (8, DMORIENT_LANDSCAPE as i16, 3);
        d.dmFields = d.dmFields & !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME) | DM_PAPERSIZE | DM_ORIENTATION | DM_COPIES;
        return Some((buf, true, number(3)));
    }
    let name = wide(&set.printer);
    unsafe {
        let mut h = null_mut();
        if OpenPrinterW(name.as_ptr(), &mut h, null()) == 0 {
            return None;
        }
        let m = buf.as_mut_ptr() as *mut DEVMODEW;
        let look = crate::print::Look::new();
        let r = DocumentPropertiesW(owner as _, h, name.as_ptr(), m, m, DM_IN_BUFFER | DM_OUT_BUFFER | DM_IN_PROMPT);
        drop(look);
        ClosePrinter(h);
        // IDOK
        (r == 1).then(|| {
            let d = (*m).Anonymous1.Anonymous1;
            (buf, d.dmOrientation == DMORIENT_LANDSCAPE as i16, number(d.dmCopies))
        })
    }
}

/// A page as it will stand on the sheet, small. `dc` gives the measures of the printer.
fn shown(work: &mut Work, dc: HDC, n: usize, mono: bool) -> Result<Option<ColorImage>, Stop> {
    unsafe {
        let g = |i: u32| GetDeviceCaps(dc, i as i32);
        let (pw, ph) = (g(PHYSICALWIDTH).max(1), g(PHYSICALHEIGHT).max(1));
        let (mw, mh) = sheet(dc);
        // (paper from a roll may be fifty times longer than wide)
        let k = (SHOWN as f64 / mw as f64).min(4.0 * SHOWN as f64 / mh as f64);
        let (sw, sh) = (((mw as f64 * k) as i32).max(1), ((mh as f64 * k) as i32).max(1));
        let (w, h) = (sw * FINE, sh * FINE);
        struct Canvas(HDC, HBITMAP, HGDIOBJ);
        impl Drop for Canvas {
            fn drop(&mut self) {
                unsafe {
                    SelectObject(self.0, self.2);
                    DeleteObject(self.1 as _);
                    DeleteDC(self.0);
                }
            }
        }
        let mem = CreateCompatibleDC(null_mut());
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut bits: *mut c_void = null_mut();
        let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            DeleteDC(mem);
            return Err(Stop::Wrong(crate::errtext::os(8)));
        }
        let canvas = Canvas(mem, bmp, SelectObject(mem, bmp as _));
        let len = (w * h * 4) as usize;
        std::ptr::write_bytes(bits as *mut u8, 255, len);
        // the dots of the printer are the measure here too; its corner is not the corner of the paper
        SetGraphicsMode(mem, GM_ADVANCED);
        SetMapMode(mem, MM_ANISOTROPIC);
        SetWindowExtEx(mem, pw, ph, null_mut());
        SetViewportExtEx(mem, w, h, null_mut());
        SetWindowOrgEx(mem, -g(PHYSICALOFFSETX), -g(PHYSICALOFFSETY), null_mut());
        if !work.page(mem, n, true, &mut || Ok(()))? {
            return Ok(None);
        }
        SelectObject(mem, GetStockObject(SYSTEM_FONT));
        GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u8, len);
        let mut img = Vec::with_capacity((sw * sh) as usize);
        let line = (w * 4) as usize;
        for y in 0..sh as usize {
            for x in 0..sw as usize {
                let mut sum = [0u32; 3];
                for row in 0..FINE as usize {
                    let at = (y * FINE as usize + row) * line + x * FINE as usize * 4;
                    px[at..at + FINE as usize * 4].chunks_exact(4).for_each(|p| (0..3).for_each(|i| sum[i] += p[i] as u32));
                }
                let [b, g, r] = sum.map(|s| s / (FINE * FINE) as u32);
                img.push(if mono { Color32::from_gray(((r * 77 + g * 151 + b * 28) >> 8) as u8) } else { Color32::from_rgb(r as u8, g as u8, b as u8) });
            }
        }
        drop(canvas);
        Ok(Some(ColorImage::new([sw as usize, sh as usize], img)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the printers of this PC say; nothing is printed: `cargo test ask_printers -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ask_printers() {
        let (all, usual) = printers();
        println!("usual: {usual}");
        for printer in all {
            for (landscape, sides, color, copies) in [(None, None, None, 1), (Some(true), Some(2), Some(false), 3)] {
                let t0 = std::time::Instant::now();
                let set = Set { printer: printer.clone(), landscape, sides, color, copies, ..Default::default() };
                let Some((m, c)) = mode(&set, false) else {
                    println!("{printer}: no answer in {:.1} s", t0.elapsed().as_secs_f32());
                    continue;
                };
                let dc = Measure(unsafe { CreateICW(null(), wide(&printer).as_ptr(), null(), m.as_ptr() as *const DEVMODEW) });
                assert!(!dc.0.is_null());
                let mut w = Work::open(What::List(crate::printdoc::plain("a".into(), "b".into(), &"рядок\n".repeat(200)))).ok().unwrap();
                assert!(unsafe { w.lay(dc.0) }.is_ok());
                let img = shown(&mut w, dc.0, 0, false).ok().unwrap().unwrap();
                println!("{printer}: papers {}, paper {}, sides {} of {}, colour {} of {}, copies {}, {} pages, {:?}, {:.1} s", c.papers.len(), c.paper, c.sides, c.both_sides, c.color, c.colors, c.copies, w.count().unwrap(), img.size, t0.elapsed().as_secs_f32());
                w.clear();
            }
        }
    }

    #[test]
    fn typed_pages() {
        assert_eq!(ranges("1-5, 8"), Some(vec![(1, 5), (8, 8)]));
        assert_eq!(ranges(" 7–3; 11-"), Some(vec![(3, 7), (11, 99_999)]));
        assert_eq!(ranges("-4"), Some(vec![(1, 4)]));
        assert_eq!(ranges("2 - 3, 5  –  7"), Some(vec![(2, 3), (5, 7)]));
        for bad in ["", " , ", "a", "0", "1-b", "-", "1--3", "99999999999"] {
            assert_eq!(ranges(bad), None, "{bad}");
        }
    }
}
