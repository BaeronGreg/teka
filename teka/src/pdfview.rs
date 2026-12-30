//! PDF files without any other program: the pages are drawn by Windows itself (`Windows.Data.Pdf`, in every Windows 10
//! and 11) and shown by egui as pictures. Everything slow runs in one thread per document; the window thread only says
//! which parts of pages it needs next and uploads what is ready. Pages are only pictures here: links and scripts of a
//! document do nothing.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, ColorImage, Key, Modifiers, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Ui, Vec2};
use windows::core::{Interface, GUID};
use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
use windows::Foundation::{IClosable, Rect as WinRect};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::Com::CoIncrementMTAUsage;

/// The widest column of pages at 100 %, in points.
const COLUMN: f32 = 1000.0;
/// Between two pages, and between the pages and the edges.
const GAP: f32 = 12.0;
const ZOOM: std::ops::RangeInclusive<f32> = 0.5..=4.0;
/// A page bigger than this is drawn in parts: only those in view are needed at 400 %.
const TILE: u32 = 2048;
/// What the textures may take, and what may be drawn ahead of the view.
const BUDGET: usize = 200 << 20;
const AHEAD: usize = 150 << 20;
/// A bigger file is not opened: it is kept in memory as a whole.
const MAX_FILE: u64 = 512 << 20;
/// New sizes are drawn only when the zoom has been still for this long; the old pictures are stretched meanwhile.
const SETTLE: Duration = Duration::from_millis(150);
/// Paper in the dark look.
pub const DARK_PAPER: Color32 = Color32::from_rgb(30, 30, 30);

/// `BitmapEncoder.BmpEncoderId`: the default, PNG, spends most of the time on packing.
const BMP: GUID = GUID::from_u128(0x69be8bb4_d66d_47c8_865a_ed1589433782);
const WRONG_PASSWORD: i32 = 0x8007052B_u32 as i32;

pub enum Source {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

impl From<Vec<u8>> for Source {
    fn from(v: Vec<u8>) -> Self {
        Source::Bytes(v)
    }
}

impl From<PathBuf> for Source {
    fn from(p: PathBuf) -> Self {
        Source::Path(p)
    }
}

impl From<&Path> for Source {
    fn from(p: &Path) -> Self {
        Source::Path(p.into())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    /// The file could not be read; the text is from the system.
    Read(String),
    Empty,
    TooBig,
    Password,
    /// Not a PDF, or broken; the code is from Windows.
    Damaged(i32),
    /// This Windows has no PDF renderer (some Server editions).
    NoRenderer(i32),
}

pub enum State {
    Loading,
    Failed(Reason),
    /// Sizes of the pages, in points at the true size (96 to an inch).
    Ready(Vec<Vec2>),
}

/// One part of a page in one size and look.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TileId {
    page: u32,
    /// Width of the whole page in pixels.
    w: u32,
    dark: bool,
    ix: u16,
    iy: u16,
}

#[derive(Clone, Copy)]
struct Job {
    id: TileId,
    /// The whole page in pixels.
    size: [u32; 2],
}

struct Tile {
    /// None — Windows could not draw this page.
    tex: Option<TextureHandle>,
    bytes: usize,
    /// The place in the page, 0..1.
    part: Rect,
}

#[derive(Default)]
struct Shared {
    want: Vec<Job>,
    busy: Option<TileId>,
    done: Vec<(Job, Option<ColorImage>)>,
    opened: Option<Result<Vec<Vec2>, Reason>>,
    stop: bool,
    /// The window to wake up: a document may be shown in a window of its own.
    viewport: egui::ViewportId,
}

type Link = Arc<(Mutex<Shared>, Condvar)>;

fn lock(l: &Link) -> MutexGuard<'_, Shared> {
    l.0.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Pdf {
    link: Link,
    state: State,
    since: Instant,
    tiles: HashMap<TileId, Tile>,
    zoom: f32,
    /// Home, End, PgUp, PgDn: switch off while something else has the keyboard.
    pub keys: bool,
    lay: Layout,
    /// The size of the pages has been changing since; None — it is settled.
    changed: Option<Instant>,
    offset: Vec2,
    view: Vec2,
    page: usize,
    /// A page to go to in the next frame.
    go: Option<usize>,
    /// Slides of PowerPoint: one fills the view, and the keys go from one to the next.
    slides: bool,
}

impl Drop for Pdf {
    fn drop(&mut self) {
        let mut s = lock(&self.link);
        s.stop = true;
        s.want.clear();
        s.done.clear();
        drop(s);
        // not waited for: a heavy page may take seconds, and the thread owns all it uses
        self.link.1.notify_all();
    }
}

impl Pdf {
    /// Returns at once; the file is read to its end and closed by the thread of the document.
    pub fn open(src: impl Into<Source>, ctx: egui::Context) -> Pdf {
        Self::open_as(src.into(), ctx, false)
    }

    /// A presentation (.pptx): its slides are drawn by `office::pptx`, the rest is the same.
    pub fn open_slides(src: impl Into<Source>, ctx: egui::Context) -> Pdf {
        Self::open_as(src.into(), ctx, true)
    }

    fn open_as(src: Source, ctx: egui::Context, slides: bool) -> Pdf {
        let link: Link = Arc::new((Mutex::new(Shared { viewport: egui::ViewportId::ROOT, ..Default::default() }), Condvar::new()));
        let l = link.clone();
        let run = std::thread::Builder::new().name("pdf".into()).spawn(move || {
            com();
            if slides {
                work_slides(src, &l, &ctx);
            } else {
                work(src, &l, &ctx);
            }
        });
        let state = match run {
            Ok(_) => State::Loading,
            Err(e) => State::Failed(Reason::Read(crate::errtext::io(&e))),
        };
        Pdf {
            link,
            state,
            since: Instant::now(),
            tiles: HashMap::new(),
            zoom: 1.0,
            keys: true,
            lay: Layout::default(),
            changed: None,
            offset: Vec2::ZERO,
            view: Vec2::ZERO,
            page: 0,
            go: None,
            slides,
        }
    }

    pub fn state(&mut self) -> &State {
        if let State::Loading = self.state {
            match lock(&self.link).opened.take() {
                Some(Ok(p)) => self.state = State::Ready(p),
                Some(Err(e)) => self.state = State::Failed(e),
                None => {}
            }
        }
        &self.state
    }

    /// Whether there is no page after (or before) the one in view: the arrows go on to the next file then.
    pub fn at_end(&self, forward: bool) -> bool {
        match &self.state {
            State::Ready(p) if forward => self.page + 1 >= p.len(),
            _ => self.page == 0 || !matches!(self.state, State::Ready(_)),
        }
    }

    /// The page in view and the number of pages, "3 / 12"; empty until the document is open.
    pub fn page_text(&self) -> String {
        match &self.state {
            State::Ready(p) => format!("{} / {}", self.page + 1, p.len()),
            _ => String::new(),
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The page in view, from 0, and the number of pages.
    pub fn page(&self) -> Option<(usize, usize)> {
        match &self.state {
            State::Ready(p) => Some((self.page, p.len())),
            _ => None,
        }
    }

    pub fn go_to(&mut self, page: usize) {
        self.go = Some(page);
    }

    /// 1.0 — fit to width.
    pub fn set_zoom(&mut self, z: f32) {
        self.zoom = z.clamp(*ZOOM.start(), *ZOOM.end());
    }

    /// Memory of the textures, in bytes.
    pub fn texture_bytes(&self) -> usize {
        self.tiles.values().map(|t| t.bytes).sum()
    }

    /// Is everything in view and around it drawn?
    #[cfg(test)]
    pub fn at_rest(&self) -> bool {
        let s = lock(&self.link);
        !matches!(self.state, State::Loading) && self.changed.is_none() && s.want.is_empty() && s.busy.is_none() && s.done.is_empty()
    }

    /// Draws the document in all the room that is left. While the state is `Failed` nothing is drawn: the caller says why
    /// in the language of the user.
    pub fn ui(&mut self, ui: &mut Ui, dark: bool) {
        self.state();
        let sizes = match &mut self.state {
            State::Ready(p) => std::mem::take(p),
            State::Loading => {
                lock(&self.link).viewport = ui.ctx().viewport_id();
                // most files open sooner: no flash of a spinner
                match Duration::from_millis(300).checked_sub(self.since.elapsed()) {
                    Some(left) => ui.ctx().request_repaint_after(left),
                    None => {
                        ui.centered_and_justified(|ui| ui.spinner());
                    }
                }
                return;
            }
            State::Failed(_) => return,
        };
        self.pages(ui, dark, &sizes);
        self.state = State::Ready(sizes);
    }

    fn pages(&mut self, ui: &mut Ui, dark: bool, sizes: &[Vec2]) {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let area = ui.available_rect_before_wrap();
        // the room of the bar is always left free, or the pages would change their size when it comes and goes
        let room = vec2(area.width() - ui.spacing().scroll.allocated_width(), area.height());
        if room.x < 1.0 || room.y < 1.0 {
            return;
        }
        let mut jump = self.view == Vec2::ZERO; // a new document starts at its top, whatever was here before
        if jump {
            self.view = room;
        }

        // Ctrl+wheel; the place under the mouse stays where it is
        let mut pivot = Vec2::ZERO;
        if let Some(p) = ui.rect_contains_pointer(area).then(|| ctx.pointer_hover_pos()).flatten() {
            let by = ui.input(|i| i.zoom_delta());
            if by != 1.0 {
                self.set_zoom(self.zoom * by);
                pivot = p - area.min;
            }
        }
        let column = match sizes.first().filter(|_| self.slides) {
            Some(s) => ((room.y - 2.0 * GAP) * s.x / s.y.max(1.0)).min(room.x - 2.0 * GAP),
            None => (room.x - 2.0 * GAP).min(COLUMN),
        }
        .max(50.0);
        if !self.lay.is_for(room.x, self.zoom, ppp) || (self.lay.column - column).abs() > 0.5 {
            let old = std::mem::replace(&mut self.lay, Layout::new(sizes, room.x, column, self.zoom, ppp));
            if !old.pages.is_empty() {
                self.offset = self.lay.same_place(&old, self.offset + pivot) - pivot;
                self.changed = Some(Instant::now());
                jump = true;
            }
        }
        if self.keys && self.slides {
            let by = ui.input_mut(|i| {
                let mut hit = |keys: &[Key]| keys.iter().any(|k| i.consume_key(Modifiers::NONE, *k));
                if hit(&[Key::PageDown, Key::ArrowDown, Key::ArrowRight, Key::Space]) {
                    Some(self.page + 1)
                } else if hit(&[Key::PageUp, Key::ArrowUp, Key::ArrowLeft, Key::Backspace]) {
                    Some(self.page.saturating_sub(1))
                } else if hit(&[Key::Home]) {
                    Some(0)
                } else if hit(&[Key::End]) {
                    Some(sizes.len())
                } else {
                    None
                }
            });
            if let Some(p) = by {
                self.go = Some(p.min(sizes.len().saturating_sub(1)));
            }
        } else if self.keys {
            let step = (self.view.y - 40.0).max(self.view.y * 0.5);
            let y = ui.input_mut(|i| {
                let mut hit = |k| i.consume_key(Modifiers::NONE, k);
                if hit(Key::Home) {
                    Some(0.0)
                } else if hit(Key::End) {
                    Some(f32::INFINITY)
                } else if hit(Key::PageUp) {
                    Some(self.offset.y - step)
                } else if hit(Key::PageDown) {
                    Some(self.offset.y + step)
                } else if hit(Key::ArrowUp) {
                    Some(self.offset.y - 60.0)
                } else if hit(Key::ArrowDown) {
                    Some(self.offset.y + 60.0)
                } else {
                    None
                }
            });
            if let Some(y) = y {
                self.offset.y = y;
                jump = true;
            }
        }

        if let Some(r) = self.go.take().and_then(|i| self.lay.pages.get(i)) {
            self.offset.y = r.top() - GAP;
            jump = true;
        }

        let content = self.lay.size;
        let mut scroll = egui::ScrollArea::both().id_salt("pdf").auto_shrink(false);
        if jump {
            self.offset = self.offset.min(content - self.view).max(Vec2::ZERO);
            scroll = scroll.scroll_offset(self.offset);
        }
        // egui still has the limits of the last frame: a place beyond them (the zoom has just grown) counts as pulled over
        // the edge, and it would spring back and coast for seconds
        let kinetic = ui.spacing().scroll.kinetic;
        if jump {
            let k = &mut ui.spacing_mut().scroll.kinetic;
            (k.decay_time, k.rubber_band) = (0.0, false);
        }
        let out = scroll.show_viewport(ui, |ui, view| {
            ui.set_min_size(content);
            let origin = ui.min_rect().min;
            self.draw(ui, dark, sizes, view, origin, ppp);
        });
        ui.spacing_mut().scroll.kinetic = kinetic;
        self.offset = out.state.clamped_offset();
        self.view = out.inner_rect.size();
    }

    fn draw(&mut self, ui: &mut Ui, dark: bool, sizes: &[Vec2], view: Rect, origin: Pos2, ppp: f32) {
        let ctx = ui.ctx().clone();
        let moving = match self.changed.map(|t| SETTLE.checked_sub(t.elapsed())) {
            Some(Some(left)) if !left.is_zero() => {
                ctx.request_repaint_after(left);
                true
            }
            _ => {
                self.changed = None;
                false
            }
        };
        self.upload(&ctx);

        // what is needed: the parts in view, then those around it, the nearest first and rather below than above
        let near = view.expand2(vec2(view.width() * 0.25, view.height()));
        let mut want: Vec<(bool, f32, Job)> = Vec::new();
        for i in self.lay.between(near.top(), near.bottom()) {
            let place = self.lay.pages[i];
            let px = self.lay.pixels(i, ppp);
            for (id, part) in tiles(i as u32, px, dark) {
                let r = inside(place, part);
                if r.intersects(near) {
                    let far = r.center().y - view.center().y;
                    want.push((!r.intersects(view), if far < 0.0 { -1.5 * far } else { far }, Job { id, size: px }));
                }
            }
        }
        want.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut sum = 0;
        want.retain(|(ahead, _, j)| {
            let [w, h] = j.size;
            sum += w.div_ceil(w.div_ceil(TILE)) as usize * h.div_ceil(h.div_ceil(TILE)) as usize * 4;
            !*ahead || sum <= AHEAD
        });
        self.forget(&want, view, dark, moving);

        let mut s = lock(&self.link);
        s.viewport = ctx.viewport_id();
        s.want.clear();
        if !moving {
            // (what is being drawn or waits for its upload would be drawn twice)
            let todo = want.iter().map(|w| w.2).filter(|j| !self.tiles.contains_key(&j.id) && s.busy != Some(j.id) && !s.done.iter().any(|d| d.0.id == j.id)).collect();
            s.want = todo;
        }
        let wake = !s.want.is_empty();
        drop(s);
        if wake {
            self.link.1.notify_all();
        }

        let seen = self.lay.between(view.top(), view.bottom());
        self.page = self.lay.current(view);
        let paper = if dark { DARK_PAPER } else { Color32::WHITE };
        let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
        for i in seen {
            // on whole pixels, or every letter would be smeared over two of them
            let place = self.lay.pages[i].translate(origin.to_vec2());
            let min = pos2((place.left() * ppp).round() / ppp, (place.top() * ppp).round() / ppp);
            let place = Rect::from_min_size(min, place.size());
            let p = ui.painter();
            p.rect_filled(place, 0.0, paper);
            let now = self.lay.pixels(i, ppp)[0];
            let mut mine: Vec<(&TileId, &Tile)> = self.tiles.iter().filter(|(id, _)| id.page == i as u32).collect();
            // pictures of an earlier size lie under the new ones until those are there
            mine.sort_by_key(|(id, _)| (id.w == now && id.dark == dark, id.dark == dark, id.w));
            let mut bad = false;
            for (id, t) in mine {
                match &t.tex {
                    Some(tex) => {
                        p.image(tex.id(), inside(place, t.part), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => bad |= id.w == now,
                }
            }
            if bad {
                p.text(place.center(), egui::Align2::CENTER_CENTER, "⚠", egui::FontId::proportional(32.0), Color32::GRAY);
            }
            p.rect_stroke(place, 0.0, Stroke::new(1.0 / ppp, line), egui::StrokeKind::Outside);
            // a name for screen readers and for tests
            let name = format!("{} / {}", i + 1, sizes.len());
            let r = ui.interact(place, ui.scope_id().with(("page", i)), egui::Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
        }
    }

    /// Pictures from the thread to the graphics card. At most two in a frame: a big one takes some milliseconds.
    fn upload(&mut self, ctx: &egui::Context) {
        let mut s = lock(&self.link);
        let n = s.done.len().min(2);
        let new: Vec<_> = s.done.drain(..n).collect();
        let more = !s.done.is_empty();
        drop(s);
        if more {
            ctx.request_repaint();
        }
        for (job, img) in new {
            let part = tiles(job.id.page, job.size, job.id.dark).find(|t| t.0 == job.id).map_or(Rect::ZERO, |t| t.1);
            let bytes = img.as_ref().map_or(0, |i| i.pixels.len() * 4);
            let tex = img.map(|i| ctx.load_texture("pdf", i, TextureOptions::LINEAR));
            self.tiles.insert(job.id, Tile { tex, bytes, part });
        }
    }

    /// Drops pictures of other sizes once they are covered, and the farthest ones when there are too many.
    fn forget(&mut self, want: &[(bool, f32, Job)], view: Rect, dark: bool, moving: bool) {
        if !moving {
            let missing: Vec<u32> = want.iter().filter(|w| !w.0 && !self.tiles.contains_key(&w.2.id)).map(|w| w.2.id.page).collect();
            let lay = &self.lay;
            // (pages out of view as well: a white one coming into view in the dark look would flash)
            self.tiles.retain(|id, _| (id.dark == dark && id.w == lay.pixels(id.page as usize, lay.ppp)[0]) || missing.contains(&id.page));
        }
        let mut sum = self.texture_bytes();
        if sum <= BUDGET {
            return;
        }
        let keep: std::collections::HashSet<TileId> = want.iter().map(|w| w.2.id).collect();
        let mut rest: Vec<(f32, TileId, usize)> = self
            .tiles
            .iter()
            .filter(|(id, _)| !keep.contains(id) && !moving)
            .filter_map(|(id, t)| Some(((inside(*self.lay.pages.get(id.page as usize)?, t.part).center() - view.center()).length(), *id, t.bytes)))
            .collect();
        rest.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, id, bytes) in rest {
            if sum <= BUDGET {
                break;
            }
            self.tiles.remove(&id);
            sum -= bytes;
        }
    }
}

/// Places of the pages for one width of the view and one zoom, in points from the top left corner of the content.
#[derive(Default)]
struct Layout {
    room: f32,
    column: f32,
    zoom: f32,
    ppp: f32,
    pages: Vec<Rect>,
    size: Vec2,
}

impl Layout {
    fn is_for(&self, room: f32, zoom: f32, ppp: f32) -> bool {
        !self.pages.is_empty() && (self.room - room).abs() < 0.5 && self.zoom == zoom && self.ppp == ppp
    }

    fn new(sizes: &[Vec2], room: f32, column: f32, zoom: f32, ppp: f32) -> Self {
        // the usual page fills the column; narrower ones keep their proportion to it, wider ones are made to fit
        let mut widths: Vec<f32> = sizes.iter().map(|s| s.x).collect();
        widths.sort_by(f32::total_cmp);
        let usual = widths.get(widths.len() / 2).copied().unwrap_or(1.0);
        let whole = |v: f32| (v * ppp).round().max(1.0) / ppp;
        let sized: Vec<Vec2> = sizes
            .iter()
            .map(|s| {
                let w = whole((s.x / usual).min(1.0) * column * zoom);
                vec2(w, whole(w * s.y / s.x))
            })
            .collect();
        let widest = sized.iter().fold(0.0_f32, |a, s| a.max(s.x));
        // (no wider than the view when the pages fit: half a pixel more would bring a bar)
        let width = if widest + 2.0 * GAP <= room + 1.0 { room } else { widest + 2.0 * GAP };
        let mut y = GAP as f64;
        let pages = sized
            .iter()
            .map(|s| {
                let r = Rect::from_min_size(pos2((width - s.x) / 2.0, y as f32), *s);
                y += (s.y + GAP) as f64;
                r
            })
            .collect();
        Layout { room, column, zoom, ppp, pages, size: vec2(width, y as f32) }
    }

    fn pixels(&self, i: usize, ppp: f32) -> [u32; 2] {
        let s = self.pages[i].size() * ppp;
        [s.x.round().max(1.0) as u32, s.y.round().max(1.0) as u32]
    }

    /// Pages that reach into this stretch of the content.
    fn between(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let a = self.pages.partition_point(|r| r.bottom() < top);
        a..self.pages.partition_point(|r| r.top() < bottom).max(a)
    }

    /// The page to name in the status bar.
    fn current(&self, view: Rect) -> usize {
        let last = self.pages.len().saturating_sub(1);
        if view.top() <= 0.5 {
            0 // a short document may show several pages at once: the first at the top, the last at the end
        } else if view.bottom() >= self.size.y - 0.5 {
            last
        } else {
            self.pages.partition_point(|r| r.bottom() < view.center().y).min(last)
        }
    }

    /// Where a point of another layout is in this one.
    fn same_place(&self, old: &Layout, p: Vec2) -> Vec2 {
        let i = old.pages.partition_point(|r| r.bottom() + GAP < p.y).min(old.pages.len().saturating_sub(1));
        let (Some(a), Some(b)) = (old.pages.get(i), self.pages.get(i)) else { return p };
        // gaps do not grow with the zoom
        let y = p.y - a.top();
        let y = if y < 0.0 { y } else if y > a.height() { b.height() + y - a.height() } else { y / a.height() * b.height() };
        vec2(b.left() + (p.x - a.left()) / a.width() * b.width(), b.top() + y)
    }
}

/// The parts a page of this size is drawn in, with their places in it (0..1).
fn tiles(page: u32, [w, h]: [u32; 2], dark: bool) -> impl Iterator<Item = (TileId, Rect)> {
    let (nx, ny) = (w.div_ceil(TILE).max(1), h.div_ceil(TILE).max(1));
    (0..ny).flat_map(move |iy| {
        (0..nx).map(move |ix| {
            let id = TileId { page, w, dark, ix: ix as u16, iy: iy as u16 };
            let r = cut([w, h], &id);
            let at = |x: u32, y: u32| pos2(x as f32 / w as f32, y as f32 / h as f32);
            (id, Rect::from_min_max(at(r[0], r[1]), at(r[2], r[3])))
        })
    })
}

/// The part of a page in whole pixels: left, top, right, bottom.
fn cut([w, h]: [u32; 2], id: &TileId) -> [u32; 4] {
    let (nx, ny) = (w.div_ceil(TILE).max(1) as u64, h.div_ceil(TILE).max(1) as u64);
    let at = |len: u32, i: u64, n: u64| (len as u64 * i / n) as u32;
    let (x, y) = (id.ix as u64, id.iy as u64);
    [at(w, x, nx), at(h, y, ny), at(w, x + 1, nx), at(h, y + 1, ny)]
}

fn inside(r: Rect, part: Rect) -> Rect {
    Rect::from_min_max(r.min + part.min.to_vec2() * r.size(), r.min + part.max.to_vec2() * r.size())
}

// ---- the thread of a document ----

/// COM for the threads of this module. The multithreaded apartment is entered once for the whole process and never left:
/// `windows` keeps the class factories for good, and when the last such thread had called `CoUninitialize`, their DLL was
/// unloaded and the next document ended in an access violation.
pub fn com() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

fn work(src: Source, link: &Link, ctx: &egui::Context) {
    let opened = load(src, &|| lock(link).stop);
    let (doc, sizes, stream) = match opened {
        Ok(d) => d,
        Err(e) => return fail(link, ctx, e),
    };
    // parts of one page come one after another
    let mut last: Option<(u32, PdfPage)> = None;
    serve(link, ctx, sizes.clone(), |job| {
        let i = job.id.page;
        if last.as_ref().is_none_or(|l| l.0 != i) {
            if let Some((_, p)) = last.take() {
                let _ = p.Close();
            }
            last = doc.GetPage(i).ok().map(|p| (i, p));
        }
        let size = sizes.get(i as usize).copied().unwrap_or(vec2(1.0, 1.0));
        last.as_ref().and_then(|(_, p)| render(p, size, job.size, cut(job.size, &job.id)).ok().flatten())
    });
    if let Some((_, p)) = last {
        let _ = p.Close();
    }
    drop(doc);
    let _ = stream.Close();
}

fn read(src: Source) -> Result<Vec<u8>, Reason> {
    match src {
        Source::Bytes(b) => Ok(b),
        Source::Path(p) => {
            let text = |e: std::io::Error| Reason::Read(crate::model::io_err(&e));
            if std::fs::metadata(&p).map_err(text)?.len() > MAX_FILE {
                return Err(Reason::TooBig);
            }
            std::fs::read(&p).map_err(text)
        }
    }
}

fn load_slides(src: Source) -> Result<(crate::office::pptx::Deck, Vec2), Reason> {
    use crate::office::{ooxml::Fault, pptx};
    let deck = pptx::open_vec(read(src)?).map_err(|f| match f {
        Fault::Password => Reason::Password,
        Fault::TooBig => Reason::TooBig,
        _ => Reason::Damaged(0),
    })?;
    if deck.is_empty() {
        return Err(Reason::Empty);
    }
    let (w, h) = deck.size_emu();
    let size = vec2((w / 9525.0).clamp(1.0, 20_000.0) as f32, (h / 9525.0).clamp(1.0, 20_000.0) as f32);
    Ok((deck, size))
}

/// The pages for the printer: whole ones, one after another, in the thread that asks (`com` first).
pub enum Paged {
    Pdf(Opened),
    Slides(Box<crate::office::pptx::Deck>, Vec2),
}

impl Paged {
    pub fn open(src: Source, slides: bool) -> Result<Paged, Reason> {
        if slides {
            load_slides(src).map(|(d, s)| Paged::Slides(Box::new(d), s))
        } else {
            load(src, &|| false).map(Paged::Pdf)
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Paged::Pdf(o) => o.1.len(),
            Paged::Slides(d, _) => d.len(),
        }
    }

    /// In points, 96 to an inch.
    pub fn size(&self, n: usize) -> Vec2 {
        match self {
            Paged::Pdf(o) => o.1[n],
            Paged::Slides(_, s) => *s,
        }
    }

    pub fn draw(&self, n: usize, px: [u32; 2]) -> Option<ColorImage> {
        match self {
            Paged::Pdf((doc, sizes, _)) => {
                let p = doc.GetPage(n as u32).ok()?;
                let r = render(&p, sizes[n], px, [0, 0, px[0], px[1]]).ok().flatten();
                let _ = p.Close();
                r
            }
            Paged::Slides(d, _) => {
                let (w, h, rgba) = d.render(n, px[0]).ok()?;
                Some(ColorImage::new([w as usize, h as usize], rgba.chunks_exact(4).map(|p| Color32::from_rgb(p[0], p[1], p[2])).collect()))
            }
        }
    }
}

/// The same for a presentation.
fn work_slides(src: Source, link: &Link, ctx: &egui::Context) {
    let (deck, size) = match load_slides(src) {
        Ok(d) => d,
        Err(e) => return fail(link, ctx, e),
    };
    // a slide is drawn as a whole; big ones are asked for in parts
    let mut last: Option<(u32, u32, (u32, u32, Vec<u8>))> = None;
    serve(link, ctx, vec![size; deck.len()], |job| {
        let (i, w) = (job.id.page, job.size[0]);
        if last.as_ref().is_none_or(|l| (l.0, l.1) != (i, w)) {
            last = deck.render(i as usize, w).ok().map(|r| (i, w, r));
        }
        let (_, _, (w, h, px)) = last.as_ref()?;
        let (w, h) = (*w as usize, *h as usize);
        let [l, t, r, b] = cut([w as u32, h as u32], &job.id).map(|v| v as usize);
        let mut part = Vec::with_capacity((r - l) * (b - t));
        for y in t..b {
            part.extend(px.get((y * w + l) * 4..(y * w + r) * 4)?.chunks_exact(4).map(|p| Color32::from_rgb(p[0], p[1], p[2])));
        }
        Some(ColorImage::new([r - l, b - t], part))
    });
}

fn fail(link: &Link, ctx: &egui::Context, why: Reason) {
    let mut s = lock(link);
    s.opened = Some(Err(why));
    let v = s.viewport;
    drop(s);
    ctx.request_repaint_of(v);
}

/// Hands out the sizes, then draws what the window asks for until the document is closed.
fn serve(link: &Link, ctx: &egui::Context, sizes: Vec<Vec2>, mut draw: impl FnMut(&Job) -> Option<ColorImage>) {
    let wake = |v| ctx.request_repaint_of(v);
    let mut s = lock(link);
    s.opened = Some(Ok(sizes));
    let v = s.viewport;
    drop(s);
    wake(v);
    loop {
        let mut s = lock(link);
        while !s.stop && s.want.is_empty() {
            s = link.1.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        if s.stop {
            return;
        }
        let job = s.want.remove(0);
        s.busy = Some(job.id);
        drop(s);

        let mut img = draw(&job);
        if let Some(i) = img.as_mut().filter(|_| job.id.dark) {
            // photos and headings with light text stay as they are, as in the other documents
            let [w, h] = i.size;
            let bgr: Vec<u32> = i.pixels.iter().map(|c| (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32).collect();
            let kinds = crate::darkdoc::find_kinds(&bgr, w, w, h, false);
            let was = i.pixels.clone();
            darken(&mut i.pixels);
            for ((c, old), k) in i.pixels.iter_mut().zip(&was).zip(&kinds) {
                if *k == 1 {
                    *c = *old;
                } else if let Some(v) = light_ink(*old).filter(|_| *k == 0) {
                    *c = v;
                }
            }
        }

        let mut s = lock(link);
        s.busy = None;
        if s.stop {
            return;
        }
        s.done.push((job, img));
        let v = s.viewport;
        drop(s);
        wake(v);
    }
}

pub type Opened = (PdfDocument, Vec<Vec2>, InMemoryRandomAccessStream);

fn load(src: Source, stop: &dyn Fn() -> bool) -> Result<Opened, Reason> {
    let broken = |e: windows::core::Error| match e.code().0 {
        WRONG_PASSWORD => Reason::Password,
        c => Reason::Damaged(c),
    };
    let stream = InMemoryRandomAccessStream::new().map_err(|e| Reason::NoRenderer(e.code().0))?;
    // Windows reads from a copy in memory: the file can be renamed, changed and deleted while it is shown
    let read = |r: &mut dyn Read| -> Result<u64, Reason> {
        let text = |e: windows::core::Error| Reason::Read(crate::errtext::com(&e));
        let out = DataWriter::CreateDataWriter(&stream).map_err(text)?;
        let mut buf = vec![0u8; 4 << 20];
        let mut sum = 0u64;
        loop {
            let n = match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Reason::Read(crate::errtext::io(&e))),
            };
            sum += n as u64;
            if sum > MAX_FILE {
                return Err(Reason::TooBig);
            }
            if stop() {
                return Err(Reason::Empty); // nobody will see it
            }
            out.WriteBytes(&buf[..n]).map_err(text)?;
            out.StoreAsync().and_then(|a| a.join()).map_err(text)?;
        }
        let _ = out.DetachStream();
        Ok(sum)
    };
    let len = match src {
        Source::Bytes(v) => read(&mut v.as_slice())?,
        Source::Path(p) => {
            let mut f = std::fs::File::open(p).map_err(|e| Reason::Read(crate::errtext::io(&e)))?;
            if f.metadata().is_ok_and(|m| m.len() > MAX_FILE) {
                return Err(Reason::TooBig);
            }
            read(&mut f)?
        }
    };
    if len == 0 {
        return Err(Reason::Empty);
    }
    stream.Seek(0).map_err(broken)?;
    let load = PdfDocument::LoadFromStreamAsync(&stream).map_err(|e| match e.code().0 {
        // REGDB_E_CLASSNOTREG, ERROR_MOD_NOT_FOUND
        c if c == 0x80040154_u32 as i32 || c == 0x8007007E_u32 as i32 => Reason::NoRenderer(c),
        _ => broken(e),
    })?;
    let doc = load.join().map_err(broken)?;
    let n = doc.PageCount().map_err(broken)?;
    if n == 0 {
        return Err(Reason::Damaged(0));
    }
    let mut sizes = Vec::with_capacity(n.min(100_000) as usize);
    for i in 0..n {
        if i % 64 == 0 && stop() {
            return Err(Reason::Empty);
        }
        // one broken page must not hide the others: it gets the size of the page before it
        let s = doc.GetPage(i).and_then(|p| {
            let s = p.Size();
            let _ = p.Close();
            s
        });
        let good = s.ok().map(|s| vec2(s.Width, s.Height)).filter(|s| s.x.is_finite() && s.y.is_finite() && s.x >= 1.0 && s.y >= 1.0 && s.y / s.x < 5000.0);
        sizes.push(good.or(sizes.last().copied()).unwrap_or(vec2(794.0, 1123.0)));
    }
    Ok((doc, sizes, stream))
}

/// One part of a page as a picture; None — Windows gave something unexpected.
fn render(page: &PdfPage, size: Vec2, [w, h]: [u32; 2], [l, t, r, b]: [u32; 4]) -> windows::core::Result<Option<ColorImage>> {
    let o = PdfPageRenderOptions::new()?;
    o.SetBitmapEncoderId(BMP)?;
    // the look is made here: the high contrast of Windows would be turned over once more
    o.SetIsIgnoringHighContrast(true)?;
    if [l, t, r, b] != [0, 0, w, h] {
        let (kx, ky) = (size.x / w as f32, size.y / h as f32);
        o.SetSourceRect(WinRect { X: l as f32 * kx, Y: t as f32 * ky, Width: (r - l) as f32 * kx, Height: (b - t) as f32 * ky })?;
    }
    o.SetDestinationWidth(r - l)?;
    o.SetDestinationHeight(b - t)?;
    let out = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&out, &o)?.join()?;
    let len = u32::try_from(out.Size()?).unwrap_or(0);
    let from = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
    let got = from.LoadAsync(len)?.join()?;
    let mut data = vec![0u8; got as usize];
    from.ReadBytes(&mut data)?;
    let _ = out.cast::<IClosable>().and_then(|c| c.Close());
    Ok(bmp(&data))
}

/// The pixels of an uncompressed BMP of 24 or 32 bits, the two kinds the encoder of Windows writes here.
fn bmp(d: &[u8]) -> Option<ColorImage> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?));
    if d.get(..2)? != b"BM" {
        return None;
    }
    let start = u32_at(10)? as usize;
    let (w, h) = (u32_at(18)? as i32, u32_at(22)? as i32);
    let step = match u32_at(28)? & 0xFFFF {
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let (wide, high) = (usize::try_from(w).ok()?, h.unsigned_abs() as usize);
    if wide == 0 || high == 0 || wide > 16384 || high > 16384 {
        return None;
    }
    let row = (wide * step).next_multiple_of(4);
    let all = d.get(start..)?.get(..row * high)?;
    let mut px = Vec::with_capacity(wide * high);
    for y in 0..high {
        let y = if h > 0 { high - 1 - y } else { y }; // usually from the bottom up
        px.extend(all[y * row..][..wide * step].chunks_exact(step).map(|c| Color32::from_rgb(c[2], c[1], c[0])));
    }
    Some(ColorImage::new([wide, high], px))
}

// ---- the dark look ----

/// Yellow, lime or cyan letters are as light as paper: turned over they could not be read. The point is taken apart into white
/// paper and ink, how much of it the ink covers (the smooth edges of letters too), and the same ink is laid on dark paper.
fn light_ink(p: Color32) -> Option<Color32> {
    let c = [p.r(), p.g(), p.b()].map(|v| v as f32 / 255.0);
    let cover = 1.0 - c[0].min(c[1]).min(c[2]);
    let high = c[0].max(c[1]).max(c[2]);
    if high < 0.75 || high - (1.0 - cover) < 0.10 {
        return None;
    }
    let ink = c.map(|v| ((v - (1.0 - cover)) / cover).clamp(0.0, 1.0));
    if 0.2126 * ink[0] + 0.7152 * ink[1] + 0.0722 * ink[2] < 0.6 {
        return None;
    }
    let paper = [DARK_PAPER.r(), DARK_PAPER.g(), DARK_PAPER.b()];
    let [r, g, b] = [0, 1, 2].map(|i| (paper[i] as f32 * (1.0 - cover) + ink[i] * 255.0 * cover).round() as u8);
    Some(Color32::from_rgb(r, g, b))
}

/// Turns the lightness over and keeps the hue: white paper becomes `DARK_PAPER`, black letters light ones.
pub fn darken(px: &mut [Color32]) {
    // six bits a channel are enough for the eye; greys, most of any page, are exact
    static TABLE: OnceLock<(Vec<Color32>, Vec<Color32>)> = OnceLock::new();
    let (grey, table) = TABLE.get_or_init(|| {
        let full = |v: usize| ((v << 2) | (v >> 4)) as u8;
        (
            (0..256).map(|v| dark_of([v as u8; 3])).collect(),
            (0..1 << 18).map(|i| dark_of([full(i >> 12), full(i >> 6 & 63), full(i & 63)])).collect(),
        )
    });
    for p in px {
        let [r, g, b, _] = p.to_array();
        *p = if r == g && g == b { grey[r as usize] } else { table[(r as usize >> 2) << 12 | (g as usize >> 2) << 6 | b as usize >> 2] };
    }
}

/// The same rule as the dark look of other documents (`darkdoc.rs`), in OKLab: in HSL pure blue has the same lightness
/// turned over and would be unreadable.
fn dark_of(c: [u8; 3]) -> Color32 {
    let lab = |c: [f32; 3]| {
        let [r, g, b] = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
    };
    let unit = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    let [r, g, b, _] = DARK_PAPER.to_array();
    let (o, back) = (lab(unit(c)), lab(unit([r, g, b])));
    let k = ((o[1].hypot(o[2])) / 0.12).clamp(0.0, 1.0);
    let up = (1.0 - o[0]).clamp(0.0, 1.0).powf(0.8);
    let mut l = back[0] + (0.92 - back[0]) * up;
    // coloured letters get lighter still, or they could not be read; pale fills stay dark
    l += (l.max(0.70) - l) * k * ((0.93 - o[0]) / 0.25).clamp(0.0, 1.0);
    let (a, b) = (o[1] * (1.0 - 0.12 * k) + back[1] * (1.0 - up), o[2] * (1.0 - 0.12 * k) + back[2] * (1.0 - up));
    let cube = |v: f32| v * v * v;
    let (x, y, z) = (cube(l + 0.396_337_78 * a + 0.215_803_76 * b), cube(l - 0.105_561_346 * a - 0.063_854_17 * b), cube(l - 0.089_484_18 * a - 1.291_485_5 * b));
    let out = [4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z, -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z, -0.004_196_086 * x - 0.703_418_6 * y + 1.707_614_7 * z];
    let [r, g, b] = out.map(|v| {
        let v = v.clamp(0.0, 1.0);
        ((if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
    });
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
#[path = "pdfview_tests.rs"]
mod tests;
