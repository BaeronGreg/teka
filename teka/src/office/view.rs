//! Word and Excel documents drawn by egui: a page of text to read, and a table. Only what is near the view is laid
//! out; the colours of a document are changed as much as is needed to read them on the background of the theme.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, ColorImage, CursorIcon, FontFamily, FontId, Galley, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use eframe::egui::text::{LayoutJob, TextFormat};

use crate::office::cond::{Icon, Look as RuleLook};
use crate::office::docx::{Align, Block, Cell as WordCell, Doc, Drawing, Look, Para, Piece, Raise, Rgb, Table};
use crate::office::numfmt::Locale;
use crate::office::xlsx::{col_name, Book, Side};

/// Colours and the bold font of the program around the view.
#[derive(Clone, PartialEq)]
pub struct Colors {
    /// The sheet of paper.
    pub back: Color32,
    /// Around the sheet, when there is room.
    pub desk: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub line: Color32,
    pub link: Color32,
    /// Behind the letters of columns and the numbers of rows.
    pub head: Color32,
    pub accent: Color32,
    /// The family of bold letters; egui has no bold of its own.
    pub bold: FontFamily,
}

/// Words the view writes itself: the caller gives them in the language of the program.
#[derive(Clone)]
pub struct Words {
    pub notes: String,
    pub picture: String,
    pub chart: String,
    pub diagram: String,
    pub cut: String,
    pub empty: String,
    pub chart_sheet: String,
    pub partly: String,
    /// By the bits of `Sheet::missing`.
    pub lacks: [String; 4],
    /// By the bits of `Doc::missing`.
    pub doc_lacks: [String; 3],
}

impl Default for Words {
    fn default() -> Self {
        Words {
            notes: "Виноски".into(),
            picture: "Зображення".into(),
            chart: "Діаграма".into(),
            diagram: "Схема".into(),
            cut: "Документ завеликий: показано лише початок".into(),
            empty: "Порожній аркуш".into(),
            chart_sheet: "На цьому аркуші лише діаграма".into(),
            partly: String::new(),
            lacks: Default::default(),
            doc_lacks: Default::default(),
        }
    }
}

/// Decodes a picture (called in a background thread): its bytes and the longest side worth having.
pub type Decode = Arc<dyn Fn(&[u8], u32) -> Option<ColorImage> + Send + Sync>;

// ---------------------------------------------------------------- colours

fn light(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// The colour of letters on a background: moved to white or black until it can be read.
fn readable(c: Color32, on: Color32) -> Color32 {
    if contrast(c, on) >= 3.5 {
        return c;
    }
    let to = if light(on) < 0.18 { Color32::WHITE } else { Color32::BLACK };
    (1..=10).map(|i| mix(c, to, i as f32 / 10.0)).find(|m| contrast(*m, on) >= 4.5).unwrap_or(to)
}

/// Letters of the document: black and automatic ones take the colour of the theme.
fn ink(c: Option<Rgb>, on: Color32, usual: Color32) -> Color32 {
    if let Some([r, g, b]) = c.filter(|_| light(usual) < 0.18) {
        // dark letters on white paper: everything is as the author chose it, but pure yellow and the like, which cannot be
        // told from the paper, become deeper (yellow goes to gold, not to olive)
        let own = Color32::from_rgb(r, g, b);
        if contrast(own, on) >= 1.5 || r.max(g).max(b) - r.min(g).min(b) < 60 || light(on) < 0.18 {
            return own;
        }
        let to = if r > 200 && g > 180 { Color32::from_rgb(170, 110, 0) } else { Color32::BLACK };
        return (1..=10).map(|i| mix(own, to, i as f32 / 10.0)).find(|m| contrast(*m, on) >= 2.4).unwrap_or(to);
    }
    let c = match c {
        Some([r, g, b]) if r.max(g).max(b) > 70 || r.abs_diff(g).max(g.abs_diff(b)) > 25 => Color32::from_rgb(r, g, b),
        _ => usual,
    };
    let grey = c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b()) < 30;
    if grey && c != usual && light(on) < 0.18 && light(c) < 0.18 {
        // dark grey on paper is a strong colour: as strong on the dark page, not the weakest that can be read
        let want = contrast(c, Color32::WHITE).min(contrast(usual, on));
        return (0..=10).map(|i| mix(c, usual, i as f32 / 10.0)).find(|m| contrast(*m, on) >= want).unwrap_or(usual);
    }
    readable(c, on)
}

/// A border: as in the file on white paper; on the dark sheet a black one is not white but grey, and a pale one is weaker still.
fn border(c: Option<Rgb>, back: Color32, usual: Color32) -> Color32 {
    let v = c.unwrap_or_default();
    let (max, min) = (v[0].max(v[1]).max(v[2]), v[0].min(v[1]).min(v[2]));
    if light(back) > 0.18 || max - min >= 30 {
        return ink(c, back, usual);
    }
    mix(back, usual, 0.18 + 0.37 * (1.0 - max as f32 / 255.0))
}

/// A filling of the document: in a dark theme light ones become dark with the same hue.
fn fill(c: Rgb, back: Color32) -> Color32 {
    let col = Color32::from_rgb(c[0], c[1], c[2]);
    if light(back) > 0.18 {
        return col;
    }
    let f = c.map(|v| v as f32 / 255.0);
    let (max, min) = (f[0].max(f[1]).max(f[2]), f[0].min(f[1]).min(f[2]));
    let l = (max + min) / 2.0;
    if max - min < 0.04 && l > 0.97 {
        return back;
    }
    if l <= 0.45 {
        return col;
    }
    let new = 0.16 + (1.0 - l) * 0.4;
    let room = |l: f32| 1.0 - (2.0 * l - 1.0).abs();
    let k = if room(l) > 0.001 { (room(new) / room(l)).min(1.5) * 0.75 } else { 0.0 };
    let v = f.map(|v| ((new + (v - l) * k).clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgb(v[0], v[1], v[2])
}

fn fair_zoom(z: f32) -> f32 {
    if z.is_finite() { z.clamp(0.4, 4.0) } else { 1.0 }
}

// ---------------------------------------------------------------- pictures

enum Pic {
    Ready(TextureHandle, u64),
    Failed,
}

struct Pics {
    decode: Decode,
    map: HashMap<u32, Pic>,
    busy: Option<(u32, Receiver<Option<ColorImage>>)>,
    frame: u64,
}

/// Textures out of view are given back above this.
const MAX_TEXTURES: usize = 192 << 20;

impl Pics {
    fn new(decode: Decode) -> Self {
        Pics { decode, map: HashMap::new(), busy: None, frame: 0 }
    }

    fn begin(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let Some((i, rx)) = &self.busy else { return };
        let got = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            got => got.ok().flatten(),
        };
        let max = ctx.input(|i| i.max_texture_side);
        let pic = got.filter(|c| c.size[0] > 0 && c.size[1] > 0 && c.size[0].max(c.size[1]) <= max);
        let pic = pic.map_or(Pic::Failed, |c| Pic::Ready(ctx.load_texture("document-picture", c, Default::default()), self.frame));
        self.map.insert(*i, pic);
        self.busy = None;
        let size = |p: &Pic| if let Pic::Ready(t, _) = p { t.byte_size() } else { 0 };
        while self.map.values().map(size).sum::<usize>() > MAX_TEXTURES {
            let old = self.map.iter().filter_map(|(k, p)| if let Pic::Ready(_, f) = p { Some((*f, *k)) } else { None }).min();
            match old {
                Some((f, k)) if f + 1 < self.frame => self.map.remove(&k),
                _ => break,
            };
        }
    }

    /// One at a time: a document may have hundreds of photos.
    fn get(&mut self, ctx: &egui::Context, i: u32, doc: &Doc) -> Option<&Pic> {
        if !self.map.contains_key(&i) {
            if self.busy.is_none() {
                let bytes = doc.pics.get(i as usize)?.bytes.clone();
                let (tx, rx) = channel();
                let (decode, ctx) = (self.decode.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(decode(&bytes, 2048));
                    ctx.request_repaint();
                });
                self.busy = Some((i, rx));
            }
            return None;
        }
        let p = self.map.get_mut(&i)?;
        if let Pic::Ready(_, f) = p {
            *f = self.frame;
        }
        Some(p)
    }
}

// ---------------------------------------------------------------- Word: laying out

/// The size most text of a document gets.
const BODY: f32 = 16.0;
const PAGE: f32 = 820.0;
/// From the edge of the sheet to the text.
const EDGE: f32 = 48.0;
/// As in Word: 0.19 cm at the sides and nothing above.
const CELL: Vec2 = vec2(8.0, 1.0);
/// A longer paragraph is shown in parts: laying it out in one frame would be seen.
const LONG: usize = 12_000;

/// Something ready to be painted, relative to the corner of its unit.
enum Item {
    Text { pos: Pos2, galley: Arc<Galley>, links: Vec<(Range<usize>, u32)> },
    /// Not for selecting: marks of lists.
    Mark { pos: Pos2, galley: Arc<Galley> },
    Fill(Rect, Color32),
    Line(Pos2, Pos2, Stroke),
    Dots(Pos2, f32, Color32),
    Pic { rect: Rect, pic: Option<u32>, crop: [f32; 4], what: Drawing, link: Option<u32> },
}

impl Item {
    fn shift(&mut self, by: Vec2) {
        match self {
            Item::Text { pos, .. } | Item::Mark { pos, .. } | Item::Dots(pos, ..) => *pos += by,
            Item::Fill(r, _) | Item::Pic { rect: r, .. } => *r = r.translate(by),
            Item::Line(a, b, _) => {
                *a += by;
                *b += by;
            }
        }
    }
}

struct Laid {
    items: Vec<Item>,
}

/// A piece of the document that is laid out at once.
#[derive(Clone, Debug)]
enum Unit {
    Block(usize),
    /// Some rows of a table.
    Rows(usize, Range<usize>),
    NotesHead,
    Note(usize, usize),
    Cut,
}

/// Enough to guess the height of a unit without laying it out.
#[derive(Clone, Copy, Default)]
struct Guess {
    letters: f32,
    lines: f32,
    fixed: f32,
}

struct Lay<'a> {
    /// Which links lead out of the document.
    outside: &'a [bool],
    ui: &'a Ui,
    c: &'a Colors,
    /// Points of the screen for a point of the paper.
    scale: f32,
    /// The same for the widths of tables: they take as much of the page as on the paper.
    wide: f32,
    zoom: f32,
}

impl Lay<'_> {
    fn size(&self, pt: f32) -> f32 {
        ((pt * self.scale * 2.0).round() / 2.0).clamp(9.0 * self.zoom, 44.0 * self.zoom)
    }

    /// The size of the usual text.
    fn body(&self) -> f32 {
        BODY * self.zoom
    }

    fn pad(&self) -> Vec2 {
        CELL * self.zoom
    }

    fn line_height(&self, size: f32) -> f32 {
        (size * if size > self.body() * 1.12 { 1.25 } else { 1.5 }).round()
    }

    fn format(&self, l: &Look, on: Color32, link: bool) -> TextFormat {
        let full = self.size(l.size);
        let size = if l.raise == Raise::None { full } else { (full * 0.7).round().max(8.0 * self.zoom) };
        let family = match (l.mono, l.bold) {
            (true, _) => FontFamily::Monospace,
            (_, true) => self.c.bold.clone(),
            _ => FontFamily::Proportional,
        };
        let back = l.back.map(|b| fill(b, self.c.back));
        let on = back.unwrap_or(on);
        let color = if link { readable(self.c.link, on) } else { ink(l.color, on, self.c.text) };
        let mut f = TextFormat::simple(FontId::new(size, family), color);
        // a smaller line at the top or the bottom of the row makes an index
        f.line_height = Some(match l.raise {
            Raise::None => self.line_height(full),
            _ => (self.line_height(full) * 0.72).round(),
        });
        f.valign = match l.raise {
            Raise::Super => egui::Align::TOP,
            Raise::Sub => egui::Align::BOTTOM,
            Raise::None => egui::Align::Center,
        };
        f.italics = l.italic;
        f.background = back.unwrap_or(Color32::TRANSPARENT);
        if l.strike {
            f.strikethrough = Stroke::new(1.0_f32, color);
        }
        f
    }

    fn galley(&self, job: LayoutJob) -> Arc<Galley> {
        self.ui.fonts_mut(|f| f.layout_job(job))
    }

    /// Blocks one under another; the height.
    fn blocks(&self, blocks: &[Block], at: Pos2, width: f32, on: Color32, out: &mut Vec<Item>, deep: u32) -> f32 {
        let mut y = at.y;
        for b in blocks {
            y += self.block(b, pos2(at.x, y), width, on, out, deep);
        }
        y - at.y
    }

    fn block(&self, b: &Block, at: Pos2, width: f32, on: Color32, out: &mut Vec<Item>, deep: u32) -> f32 {
        match b {
            Block::Para(p) => self.para(p, at, width, on, out),
            Block::Table(t) => {
                let cols = self.columns(t, width);
                self.rows(t, 0..t.rows.len(), &cols, at + vec2(0.0, 2.0), width, on, out, deep) + 6.0
            }
            Block::PageBreak => {
                let y = at.y + 14.0;
                out.push(Item::Line(pos2(at.x, y), pos2(at.x + width, y), Stroke::new(1.0_f32, self.c.line)));
                29.0
            }
        }
    }

    fn para(&self, p: &Para, at: Pos2, width: f32, on: Color32, out: &mut Vec<Item>) -> f32 {
        let k = self.scale;
        let on = p.back.map_or(on, |b| fill(b, self.c.back));
        let behind = out.len();
        let mut left = (p.indent * k).clamp(0.0, width * 0.5);
        let right = (p.indent_right * k).clamp(0.0, width * 0.3);
        let mut first = p.first * k;
        let mut y = at.y + (p.before * k).min(40.0 * self.zoom);
        let top = y;
        let look = p.pieces.iter().find_map(|p| if let Piece::Text { look, .. } = p { Some(*look) } else { None });
        let marker = p.marker.as_ref().map(|m| {
            let l = Look { back: None, underline: false, strike: false, raise: Raise::None, ..look.unwrap_or(Look { size: self.body() / k, ..Default::default() }) };
            (m, self.format(&l, on, false))
        });
        let halign = match p.align {
            Align::Center => egui::Align::Center,
            Align::Right => egui::Align::RIGHT,
            // rows of equal width need the breaking of words that egui does not have
            _ => egui::Align::LEFT,
        };
        let mut lead = 0.0;
        let mut job = LayoutJob::default();
        match marker {
            Some((m, f)) if halign == egui::Align::LEFT => {
                let g = self.galley(LayoutJob::single_section(m.clone(), f));
                let mark_x = (left + first).max(0.0);
                lead = (mark_x + g.size().x + 8.0 - left).max(0.0);
                if left < 1.0 && lead > 0.0 {
                    // a list without a place of its own: the text stands beside its mark
                    left = lead;
                    lead = 0.0;
                }
                out.push(Item::Mark { pos: pos2(at.x + mark_x, y), galley: g });
            }
            Some((m, f)) => job.append(&format!("{m}\u{A0}"), 0.0, f),
            None => {
                if first < 0.0 {
                    left = (left + first).max(0.0);
                    first = 0.0;
                }
                lead = first.min(width * 0.3);
            }
        }
        let width_in = (width - left - right).max(40.0);
        let x = at.x + left;
        // the number of the page in a table of contents stands at the right edge
        let tail = (p.right_tab && halign == egui::Align::LEFT).then(|| p.pieces.iter().rposition(|p| matches!(p, Piece::Text { text, .. } if text.contains('\t')))).flatten();
        let mut tail_job = LayoutJob::default();

        let mut links: Vec<(Range<usize>, u32)> = Vec::new();
        // egui puts its line at the bottom of the row, far below the letters when rows are high
        let mut under: Vec<(Range<usize>, Color32)> = Vec::new();
        let mut letters = job.text.chars().count();
        // small pictures inside the line: (letter that keeps the place, piece)
        let mut small: Vec<(usize, usize)> = Vec::new();
        let mut row: Vec<usize> = Vec::new();
        let flush_text = |job: &mut LayoutJob, links: &mut Vec<_>, under: &mut Vec<(Range<usize>, Color32)>, small: &mut Vec<(usize, usize)>, letters: &mut usize, y: &mut f32, out: &mut Vec<Item>, wrap: f32| -> Option<Arc<Galley>> {
            if job.text.is_empty() {
                return None;
            }
            let mut j = std::mem::take(job);
            j.wrap.max_width = wrap;
            j.halign = halign;
            let g = self.galley(j);
            let px = match halign {
                egui::Align::Center => x + width_in / 2.0,
                egui::Align::RIGHT => x + width_in,
                _ => x,
            };
            for (at, piece) in small.drain(..) {
                let Piece::Pic { pic, width, height, crop, what, link } = &p.pieces[piece] else { continue };
                let size = vec2(width * k, height * k);
                // the letter stands after the empty place
                let r = g.pos_from_cursor(egui::text::CCursor::new(at));
                let rect = Rect::from_min_size(pos2(px + r.left() - size.x, *y + r.center().y - size.y / 2.0), size);
                out.push(Item::Pic { rect, pic: *pic, crop: *crop, what: *what, link: *link });
            }
            underlines(&g, pos2(px, *y), under, out);
            under.clear();
            out.push(Item::Text { pos: pos2(px, *y), galley: g.clone(), links: std::mem::take(links) });
            *y += g.size().y;
            *letters = 0;
            Some(g)
        };
        let flush_row = |row: &mut Vec<usize>, y: &mut f32, out: &mut Vec<Item>| {
            let mut from = 0;
            while from < row.len() {
                let (mut w, mut h, mut to) = (0.0_f32, 0.0_f32, from);
                while let Some(Piece::Pic { width, height, .. }) = row.get(to).map(|i| &p.pieces[*i]) {
                    let s = pic_size(*width, *height, k, width_in);
                    if to > from && w + s.x > width_in + 0.5 {
                        break;
                    }
                    w += s.x + 6.0;
                    h = h.max(s.y);
                    to += 1;
                }
                let free = width_in - (w - 6.0);
                let mut px = x + match p.align {
                    Align::Center => free / 2.0,
                    Align::Right => free,
                    _ => 0.0,
                }.max(0.0);
                for i in &row[from..to] {
                    if let Piece::Pic { pic, width, height, crop, what, link } = &p.pieces[*i] {
                        let s = pic_size(*width, *height, k, width_in);
                        out.push(Item::Pic { rect: Rect::from_min_size(pos2(px, *y + 4.0), s), pic: *pic, crop: *crop, what: *what, link: *link });
                        px += s.x + 6.0;
                    }
                }
                *y += h + 8.0;
                from = to;
            }
            row.clear();
        };

        for (i, piece) in p.pieces.iter().enumerate() {
            match piece {
                Piece::Text { text, look, link } => {
                    if !row.is_empty() {
                        if text.trim().is_empty() {
                            continue;
                        }
                        flush_row(&mut row, &mut y, out);
                    }
                    let f = self.format(look, on, link.is_some());
                    let (mut text, mut after) = (text.as_str(), None);
                    if let Some(t) = tail.filter(|t| i >= *t) {
                        if i > t {
                            (text, after) = ("", Some(text));
                        } else if let Some((a, b)) = text.rsplit_once('\t') {
                            (text, after) = (a, Some(b));
                        }
                    }
                    if let Some(a) = after.filter(|a| !a.is_empty()) {
                        tail_job.append(a, 0.0, f.clone());
                    }
                    if text.is_empty() {
                        continue;
                    }
                    let n = text.chars().count();
                    if let Some(l) = link {
                        links.push((letters..letters + n, *l));
                    }
                    // links inside the document (a table of contents) are told by their colour only
                    if look.underline && link.is_none() || link.is_some_and(|l| self.outside.get(l as usize) == Some(&true)) {
                        under.push((letters..letters + n, f.color));
                    }
                    let lead = if job.text.is_empty() { std::mem::take(&mut lead) } else { 0.0 };
                    job.append(text, lead, f);
                    letters += n;
                }
                Piece::Pic { width, height, .. } if *height > 0.0 && height * k <= 44.0 * self.zoom && width * k < width_in * 0.6 && (job.text.len() > 1 || p.pieces.len() > i + 1) => {
                    // two hard spaces with the place between them: the row can break before them but not inside
                    let mut f = self.format(&look.unwrap_or(Look { size: self.body() / k, ..Default::default() }), on, false);
                    f.background = Color32::TRANSPARENT;
                    f.line_height = f.line_height.map(|h| h.max((height * k + 4.0).round()));
                    f.font_id.size = 4.0;
                    let lead = if job.text.is_empty() { std::mem::take(&mut lead) } else { 0.0 };
                    job.append("\u{A0}", lead, f.clone());
                    job.append("\u{A0}", width * k, f);
                    small.push((letters + 1, i));
                    letters += 2;
                }
                Piece::Pic { .. } => {
                    // a picture is a row of its own: an end of the line before it adds nothing
                    if job.text.trim().is_empty() && small.is_empty() {
                        job = LayoutJob::default();
                        links.clear();
                        under.clear();
                        letters = 0;
                    }
                    flush_text(&mut job, &mut links, &mut under, &mut small, &mut letters, &mut y, out, width_in);
                    row.push(i);
                }
            }
        }
        flush_row(&mut row, &mut y, out);
        if !tail_job.text.is_empty() {
            let t = self.galley(tail_job);
            let room = (width_in - t.size().x - 16.0).max(60.0);
            let g = flush_text(&mut job, &mut links, &mut under, &mut small, &mut letters, &mut y, out, room);
            let last = g.as_ref().and_then(|g| g.rows.last()).map_or(0.0, |r| r.rect().right());
            let pos = pos2(x + width_in - t.size().x, y - if g.is_some() { t.size().y } else { 0.0 });
            if pos.x - x - last > 24.0 {
                out.push(Item::Dots(pos2(x + last + 8.0, pos.y + t.size().y * 0.68), pos.x - 8.0, self.c.dim));
            }
            if g.is_none() {
                y += t.size().y;
            }
            out.push(Item::Text { pos, galley: t, links: Vec::new() });
        } else {
            flush_text(&mut job, &mut links, &mut under, &mut small, &mut letters, &mut y, out, width_in);
        }
        if y == top {
            // an empty paragraph is a distance; a row of them must not make an empty page
            y += if p.back.is_some() || p.marker.is_some() { self.line_height(self.body()) } else { self.body() * 0.9 };
        }
        if let Some(b) = p.back {
            out.insert(behind, Item::Fill(Rect::from_min_max(pos2(at.x, top - 2.0), pos2(at.x + width, y + 2.0)), fill(b, self.c.back)));
        }
        if p.rule {
            y += 4.0;
            out.push(Item::Line(pos2(at.x + left, y), pos2(at.x + width - right, y), Stroke::new(1.0_f32, self.c.line)));
            y += 1.0;
        }
        y + (p.after * k).min(40.0 * self.zoom) - at.y
    }

    /// Widths of the columns: as in the file, made narrower to the page, but no column narrower than its longest word.
    fn columns(&self, t: &Table, width: f32) -> Vec<f32> {
        let (n, cell) = (t.cols.len().max(1), self.pad());
        let known = t.cols.iter().filter(|w| **w > 0.0).count() * 2 > n;
        // letters of the longest word and of the whole text
        let (mut word, mut all) = (vec![0.0_f32; n], vec![0.0_f32; n]);
        for r in t.rows.iter().take(200) {
            for c in r.cells.iter().filter(|c| c.cols == 1 && c.col < n) {
                let (w, a) = measure(&c.blocks, self.scale);
                word[c.col] = word[c.col].max(w);
                all[c.col] = all[c.col].max(a);
            }
        }
        let pad = 2.0 * cell.x;
        let least: Vec<f32> = word.iter().map(|w| (w + pad).min(width * 0.5).max(24.0)).collect();
        let mut w: Vec<f32> = if known {
            let some = t.cols.iter().filter(|w| **w > 0.0).fold(0.0, |a, b| a + b) / t.cols.iter().filter(|w| **w > 0.0).count().max(1) as f32;
            t.cols.iter().map(|w| if *w > 0.0 { w * self.wide } else { some * self.wide }).collect()
        } else {
            all.iter().zip(&least).map(|(a, l)| (a + pad + 2.0).min(width * 0.6).max(*l)).collect()
        };
        w.resize(n, 40.0);
        for (w, l) in w.iter_mut().zip(&least) {
            *w = w.max(*l);
        }
        let sum: f32 = w.iter().sum();
        if sum > width {
            // what is above the least width is given back in equal shares
            let low: f32 = least.iter().sum();
            if low < width {
                let k = (width - low) / (sum - low).max(0.001);
                for (w, l) in w.iter_mut().zip(&least) {
                    *w = l + (*w - l) * k;
                }
            } else {
                let k = width / sum;
                w.iter_mut().for_each(|w| *w *= k);
            }
        }
        w
    }

    #[allow(clippy::too_many_arguments)]
    fn rows(&self, t: &Table, rows: Range<usize>, cols: &[f32], at: Pos2, width: f32, on: Color32, out: &mut Vec<Item>, deep: u32) -> f32 {
        let pad = self.pad();
        let full: f32 = cols.iter().sum();
        let x0 = at.x
            + match t.align {
                Align::Center => (width - full).max(0.0) / 2.0,
                Align::Right => (width - full).max(0.0),
                _ => 0.0,
            };
        let mut xs = vec![x0];
        for w in cols {
            xs.push(xs[xs.len() - 1] + w);
        }
        let edge = |c: usize| xs[c.min(xs.len() - 1)];
        let n = rows.len();
        let mut heights = vec![0.0_f32; n];
        struct Placed<'a> {
            cell: &'a WordCell,
            row: usize,
            items: Vec<Item>,
            height: f32,
        }
        let mut cells = Vec::new();
        for (i, r) in t.rows[rows.clone()].iter().enumerate() {
            for cell in &r.cells {
                let w = edge(cell.col + cell.cols) - edge(cell.col);
                let back = cell.back.map_or(on, |b| fill(b, self.c.back));
                let mut items = Vec::new();
                let height = if deep < 6 { self.blocks(&cell.blocks, Pos2::ZERO, (w - 2.0 * pad.x).max(16.0), back, &mut items, deep + 1) } else { 0.0 } + 2.0 * pad.y;
                if cell.rows <= 1 {
                    heights[i] = heights[i].max(height);
                }
                cells.push(Placed { cell, row: i, items, height });
            }
        }
        for h in &mut heights {
            *h = h.max(20.0 * self.zoom).round();
        }
        // a cell over several rows makes the last of them higher
        for p in cells.iter().filter(|p| p.cell.rows > 1) {
            let to = (p.row + p.cell.rows).min(n);
            let have: f32 = heights[p.row..to].iter().sum();
            if have < p.height {
                heights[to - 1] += (p.height - have).round();
            }
        }
        let mut ys = vec![at.y];
        for h in &heights {
            ys.push(ys[ys.len() - 1] + h);
        }
        let mut lines = Vec::new();
        for p in cells {
            let rect = Rect::from_min_max(pos2(edge(p.cell.col), ys[p.row]), pos2(edge(p.cell.col + p.cell.cols), ys[(p.row + p.cell.rows).min(n)]));
            if let Some(b) = p.cell.back {
                out.push(Item::Fill(rect, fill(b, self.c.back)));
            }
            let (up, down) = (rows.start + p.row, rows.start + p.row + p.cell.rows >= t.rows.len());
            let usual = [
                t.lines[if up == 0 { 0 } else { 4 }],
                t.lines[if p.cell.col == 0 { 1 } else { 5 }],
                t.lines[if down { 2 } else { 4 }],
                t.lines[if p.cell.col + p.cell.cols >= cols.len() { 3 } else { 5 }],
            ];
            let ends = [(rect.left_top(), rect.right_top()), (rect.left_top(), rect.left_bottom()), (rect.left_bottom(), rect.right_bottom()), (rect.right_top(), rect.right_bottom())];
            for i in 0..4 {
                if let Some(color) = p.cell.lines[i].unwrap_or(usual[i]) {
                    lines.push(Item::Line(ends[i].0, ends[i].1, Stroke::new(1.0_f32, border(color, self.c.back, self.c.text))));
                }
            }
            let free = (rect.height() - p.height).max(0.0);
            let down = [0.0, free / 2.0, free][p.cell.valign.min(2) as usize].round();
            let by = rect.min.to_vec2() + vec2(pad.x, pad.y + down);
            out.extend(p.items.into_iter().map(|mut i| {
                i.shift(by);
                i
            }));
        }
        // over the fillings of all cells
        out.append(&mut lines);
        ys[n] - at.y
    }
}

/// Lines a little below the letters.
fn underlines(g: &Galley, at: Pos2, parts: &[(Range<usize>, Color32)], out: &mut Vec<Item>) {
    if parts.is_empty() {
        return;
    }
    let mut n = 0;
    for r in &g.rows {
        let from = n;
        n += r.glyphs.len() + r.ends_with_newline as usize;
        for (p, color) in parts.iter().filter(|p| p.0.start < n && p.0.end > from) {
            let end = (p.end - from).min(r.glyphs.len());
            let Some(row) = r.glyphs.get((p.start.saturating_sub(from)).min(end)..end) else { continue };
            // not under the space at the end of a row
            let last = row.iter().rposition(|g| !g.chr.is_whitespace());
            if let (Some(a), Some(b)) = (row.first(), last.map(|l| &row[l])) {
                let y = (at.y + r.pos.y + a.pos.y).round() + 2.5;
                out.push(Item::Line(pos2(at.x + r.pos.x + a.pos.x, y), pos2(at.x + r.pos.x + b.max_x(), y), Stroke::new(1.0_f32, *color)));
            }
        }
    }
}

/// A picture as large as on the paper beside its text, but never wider than the page.
fn pic_size(w: f32, h: f32, k: f32, room: f32) -> Vec2 {
    let s = if w > 0.0 && h > 0.0 { vec2(w * k, h * k) } else { vec2(240.0, 160.0) };
    let shrink = (room / s.x).min(1.0);
    vec2((s.x * shrink).max(2.0), (s.y * shrink).max(2.0))
}

/// Widths by the number of letters: the longest word and everything in one line.
fn measure(blocks: &[Block], scale: f32) -> (f32, f32) {
    let (mut word, mut all) = (0.0_f32, 0.0_f32);
    for b in blocks {
        match b {
            Block::Para(p) => {
                let (mut line, mut w) = (0.0, 0.0);
                for piece in &p.pieces {
                    match piece {
                        Piece::Text { text, look, .. } => {
                            let one = look.size * scale * if look.bold { 0.6 } else { 0.56 };
                            for c in text.chars().take(4000) {
                                line += one;
                                // egui breaks rows after these
                                w = if c.is_whitespace() || c == '-' || c == '/' { 0.0 } else { w + one };
                                word = word.max(w);
                            }
                        }
                        Piece::Pic { width, .. } => {
                            line += width * scale;
                            word = word.max((width * scale).min(160.0));
                        }
                    }
                }
                all = all.max(line + if p.marker.is_some() { 24.0 } else { 0.0 });
            }
            Block::Table(t) => {
                all = all.max(t.cols.iter().sum::<f32>() * scale);
                word = word.max(t.cols.len() as f32 * 30.0);
            }
            Block::PageBreak => {}
        }
    }
    (word, all)
}

/// The height of blocks in letters, lines and what does not depend on the width.
fn guess(blocks: &[Block], scale: f32) -> Guess {
    let mut g = Guess::default();
    for b in blocks {
        match b {
            Block::Para(p) => {
                g.lines += 0.7;
                g.fixed += ((p.before + p.after) * scale).min(60.0);
                for piece in &p.pieces {
                    match piece {
                        Piece::Text { text, look, .. } => {
                            // bytes and not letters: exact enough, and the text need not be walked through
                            let big = look.size * scale / BODY;
                            g.letters += text.len() as f32 * if text.is_ascii() { 1.0 } else { 0.55 } * big * big;
                        }
                        Piece::Pic { width, height, .. } => g.fixed += pic_size(*width, *height, scale, PAGE).y,
                    }
                }
            }
            Block::Table(t) => {
                let r = guess_rows(t, 0..t.rows.len(), scale);
                g.letters += r.letters;
                g.lines += r.lines;
                g.fixed += r.fixed;
            }
            Block::PageBreak => g.fixed += 29.0,
        }
    }
    g
}

fn guess_rows(t: &Table, rows: Range<usize>, scale: f32) -> Guess {
    let mut g = Guess::default();
    let n = t.cols.len().max(1) as f32;
    for r in &t.rows[rows] {
        let mut most = Guess { lines: 1.0, ..Default::default() };
        for c in &r.cells {
            let one = guess(&c.blocks, scale);
            // a cell is so many times narrower than the page
            most.letters = most.letters.max(one.letters * n / c.cols as f32);
            most.lines = most.lines.max(one.lines);
            most.fixed = most.fixed.max(one.fixed);
        }
        g.letters += most.letters;
        g.lines += most.lines;
        g.fixed += most.fixed + 2.0 * CELL.y;
    }
    g
}

// ---------------------------------------------------------------- Word: the view

pub struct DocUi {
    doc: Doc,
    pub words: Words,
    units: Vec<Unit>,
    guesses: Vec<Guess>,
    /// Where every unit begins; one more than there are units.
    tops: Vec<f64>,
    known: Vec<bool>,
    laid: HashMap<usize, Laid>,
    /// Widths of columns of tables, by their block.
    cols: HashMap<usize, Vec<f32>>,
    width: f32,
    zoom: f32,
    /// Give the selected text to the clipboard in the next frame.
    copy: bool,
    ppp: f32,
    colors: Option<Colors>,
    /// The offset for the next frame.
    jump: Option<f64>,
    offset: f64,
    view: f32,
    pics: Pics,
    link: Option<String>,
    outside: Vec<bool>,
}

impl DocUi {
    pub fn new(mut doc: Doc, decode: Decode) -> Self {
        split_long(&mut doc);
        let scale = BODY / doc.body_pt;
        let mut units = Vec::new();
        for (i, b) in doc.blocks.iter().enumerate() {
            match b {
                Block::Table(t) if t.rows.len() > 24 => units.extend(chunks(t).into_iter().map(|r| Unit::Rows(i, r))),
                _ => units.push(Unit::Block(i)),
            }
        }
        if !doc.notes.is_empty() {
            units.push(Unit::NotesHead);
            for (i, n) in doc.notes.iter().enumerate() {
                units.extend((0..n.blocks.len()).map(|b| Unit::Note(i, b)));
            }
        }
        if doc.cut || doc.missing != 0 {
            units.push(Unit::Cut);
        }
        let guesses = units
            .iter()
            .map(|u| match u {
                Unit::Block(i) => guess(std::slice::from_ref(&doc.blocks[*i]), scale),
                Unit::Rows(i, r) => match &doc.blocks[*i] {
                    Block::Table(t) => guess_rows(t, r.clone(), scale),
                    _ => Guess::default(),
                },
                Unit::Note(n, b) => guess(std::slice::from_ref(&doc.notes[*n].blocks[*b]), scale),
                Unit::NotesHead | Unit::Cut => Guess { fixed: 50.0, ..Default::default() },
            })
            .collect();
        let n = units.len();
        DocUi {
            outside: doc.links.iter().map(|l| !l.starts_with('#')).collect(),
            doc,
            words: Words::default(),
            units,
            guesses,
            tops: vec![0.0; n + 1],
            known: vec![false; n],
            laid: HashMap::new(),
            cols: HashMap::new(),
            width: 0.0,
            zoom: 1.0,
            copy: false,
            ppp: 0.0,
            colors: None,
            jump: None,
            offset: 0.0,
            view: 0.0,
            pics: Pics::new(decode),
            link: None,
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// 1.0 is the usual size. What is being read stays at its place.
    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = fair_zoom(zoom);
        if zoom != self.zoom {
            self.zoom = zoom;
            // laid out anew in the next frame
            self.colors = None;
        }
    }

    /// The whole text of the document, with its notes.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.doc.plain()
    }

    /// For a menu item or a button: what is selected by the mouse goes to the clipboard, as with Ctrl+C.
    #[cfg(test)]
    pub fn copy_selection(&mut self) {
        self.copy = true;
    }

    #[cfg(test)]
    pub fn has_selection(ctx: &egui::Context) -> bool {
        ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection()
    }

    /// The link that was clicked, as it stands in the document. It is written by a stranger: the caller decides what
    /// may be opened. Links inside the document are followed here.
    pub fn take_link(&mut self) -> Option<String> {
        self.link.take()
    }

    /// For keys: moves the page by so many points; ±infinity — to the edge.
    pub fn scroll_by(&mut self, by: f32) {
        let end = (self.tops.last().copied().unwrap_or(0.0) + 48.0 - self.view as f64).max(0.0);
        self.jump = Some((self.jump.unwrap_or(self.offset) + by as f64).clamp(0.0, end));
    }

    /// The height of the visible part, for PageUp and PageDown.
    pub fn page(&self) -> f32 {
        self.view
    }

    fn follow(&mut self, link: u32) {
        let Some(to) = self.doc.links.get(link as usize) else { return };
        match to.strip_prefix('#') {
            Some(name) => {
                if let Some(b) = self.doc.anchors.get(name) {
                    let unit = self.units.iter().position(|u| matches!(u, Unit::Block(i) | Unit::Rows(i, _) if i >= b));
                    self.jump = unit.map(|u| self.tops[u]);
                }
            }
            None => self.link = Some(to.clone()),
        }
    }

    fn lay(&mut self, i: usize, ui: &Ui, c: &Colors) -> f32 {
        let z = self.zoom;
        let l = Lay { outside: &self.outside, ui, c, scale: BODY * z / self.doc.body_pt, wide: (self.width / self.doc.text_pt).clamp(0.5 * z, 2.5 * z), zoom: z };
        let mut items = Vec::new();
        let (w, at) = (self.width, Pos2::ZERO);
        let label = |text: &str, size: f32, color: Color32, family: FontFamily| {
            let mut j = LayoutJob::simple(text.to_owned(), FontId::new(size * z, family), color, w);
            j.break_on_newline = true;
            l.galley(j)
        };
        let h = match self.units[i].clone() {
            Unit::Block(b) => l.block(&self.doc.blocks[b], at, w, c.back, &mut items, 0),
            Unit::Rows(b, rows) => match &self.doc.blocks[b] {
                Block::Table(t) => {
                    let cols = self.cols.entry(b).or_insert_with(|| l.columns(t, w));
                    let (top, end) = (if rows.start == 0 { 2.0 } else { 0.0 }, if rows.end == t.rows.len() { 4.0 } else { 0.0 });
                    top + l.rows(t, rows, cols, at + vec2(0.0, top), w, c.back, &mut items, 0) + end
                }
                _ => 0.0,
            },
            Unit::NotesHead => {
                items.push(Item::Line(pos2(0.0, 18.0), pos2(w.min(240.0), 18.0), Stroke::new(1.0_f32, c.line)));
                let g = label(&self.words.notes, 14.0, c.dim, c.bold.clone());
                let h = g.size().y;
                items.push(Item::Mark { pos: pos2(0.0, 26.0), galley: g });
                26.0 + h + 6.0
            }
            Unit::Note(n, b) => {
                let note = &self.doc.notes[n];
                if b == 0 {
                    let g = label(&note.mark, 12.0, c.dim, FontFamily::Proportional);
                    items.push(Item::Mark { pos: pos2(0.0, 2.0), galley: g });
                }
                l.block(&note.blocks[b], pos2(28.0 * z, 0.0), w - 28.0 * z, c.back, &mut items, 0)
            }
            Unit::Cut => {
                let missing = self.doc.missing;
                let mut t = if self.doc.cut { self.words.cut.clone() } else { self.words.partly.clone() };
                for (_, s) in self.words.doc_lacks.iter().enumerate().filter(|(i, _)| missing >> i & 1 == 1) {
                    t += "\n";
                    t += s;
                }
                let g = label(&t, 13.0, c.dim, FontFamily::Proportional);
                let h = g.size().y;
                items.push(Item::Mark { pos: pos2(0.0, 16.0), galley: g });
                h + 32.0
            }
        };
        self.laid.insert(i, Laid { items });
        h.round().max(1.0)
    }

    /// Everything depends on the width: heights are guessed anew and the unit at the top keeps its place.
    fn renew(&mut self, width: f32, ppp: f32, c: &Colors) {
        let (i, part) = self.place(self.offset);
        let first = self.width == 0.0;
        self.width = width;
        self.ppp = ppp;
        self.colors = Some(c.clone());
        self.laid.clear();
        self.cols.clear();
        self.known.fill(false);
        let mut y = 0.0;
        for (i, g) in self.guesses.iter().enumerate() {
            self.tops[i] = y;
            // a letter is about half as wide as it is high
            let lines = g.letters * BODY * self.zoom * 0.52 / width + g.lines;
            y += ((lines * BODY * 1.5 + g.fixed) * self.zoom).round().max(1.0) as f64;
        }
        if let Some(t) = self.tops.last_mut() {
            *t = y;
        }
        if !first && self.offset > 0.0 && i < self.units.len() {
            self.jump = Some(self.tops[i] + part * (self.tops[i + 1] - self.tops[i]));
        }
    }

    /// The unit at a height and how far into it.
    fn place(&self, y: f64) -> (usize, f64) {
        let i = self.tops.partition_point(|t| *t <= y).saturating_sub(1).min(self.units.len().saturating_sub(1));
        let h = self.tops.get(i + 1).copied().unwrap_or(0.0) - self.tops[i];
        (i, if h > 0.0 { ((y - self.tops[i]) / h).clamp(0.0, 1.0) } else { 0.0 })
    }

    /// How wide the text has to be in points of egui for so many points of paper, if the letters are to have their true size.
    pub fn true_width(&self, paper: f32) -> f32 {
        (paper * BODY / self.doc.body_pt.max(1.0)).clamp(200.0, 4000.0)
    }

    /// Draws the document from a height on, as high as the place is: for the printer (pages go one after another). Returns the whole
    /// height and whether pictures are still to come.
    pub fn printed(&mut self, ui: &mut Ui, from: f64, c: &Colors) -> (f64, bool) {
        self.pics.begin(ui.ctx());
        let r = ui.max_rect();
        let (width, ppp) = (r.width().floor(), ui.pixels_per_point());
        if self.width != width || self.ppp != ppp || self.colors.as_ref() != Some(c) {
            self.renew(width, ppp, c);
        }
        let n = self.units.len();
        let first = if n == 0 { 0 } else { self.place(from).0 };
        let mut i = first;
        while i < n && self.tops[i] < from + r.height() as f64 {
            if !self.known[i] || !self.laid.contains_key(&i) {
                let by = self.lay(i, ui, c) as f64 - (self.tops[i + 1] - self.tops[i]);
                self.known[i] = true;
                if by != 0.0 {
                    self.tops[i + 1..].iter_mut().for_each(|t| *t += by);
                }
            }
            i += 1;
        }
        let id = ui.scope_id();
        let mut clicked = None;
        for k in first..i {
            if let Some(l) = self.laid.get(&k) {
                let y = r.top() + (self.tops[k] - from) as f32;
                paint(ui, l, vec2(r.left(), (y * ppp).round() / ppp), id.with(k), c, &self.doc, &self.words, &mut self.pics, &mut clicked);
            }
        }
        self.laid.retain(|k, _| *k >= first);
        (self.tops[n], self.pics.busy.is_some())
    }

    pub fn ui(&mut self, ui: &mut Ui, c: &Colors) {
        self.pics.begin(ui.ctx());
        if std::mem::take(&mut self.copy) {
            // egui keeps the selection to itself and gives it out only for this event
            ui.input_mut(|i| i.events.push(egui::Event::Copy));
        }
        let whole = ui.available_rect_before_wrap();
        ui.painter().rect_filled(whole, 0.0, c.back);
        let room = whole.width() - ui.spacing().scroll.bar_width;
        let sheet = PAGE * self.zoom.max(1.0) + 2.0 * EDGE;
        if room > sheet + 2.0 * EDGE {
            let side = ((room - sheet) / 2.0).round();
            for x in [whole.left()..=whole.left() + side, whole.left() + side + sheet..=whole.right()] {
                ui.painter().rect_filled(Rect::from_x_y_ranges(x, whole.y_range()), 0.0, c.desk);
            }
        }
        let margin = if room > 500.0 { 32.0 } else { 14.0 };
        let width = (room - 2.0 * margin).clamp(80.0, PAGE * self.zoom.max(1.0)).floor();
        let ppp = ui.pixels_per_point();
        if self.width != width || self.ppp != ppp || self.colors.as_ref() != Some(c) {
            self.renew(width, ppp, c);
        }
        const TOP: f64 = 24.0;
        let mut area = egui::ScrollArea::vertical().auto_shrink(false).content_margin(0).id_salt("word");
        if let Some(j) = self.jump.take() {
            area = area.vertical_scroll_offset(j as f32);
        }
        let mut clicked = None;
        let out = area.show_viewport(ui, |ui, view| {
            let corner = ui.max_rect().min;
            let n = self.units.len();
            // heights near the view become exact; what grows above it must not move what is being read
            let (from, to) = (view.min.y as f64 - TOP, view.max.y as f64 - TOP);
            let mut first = if n == 0 { 0 } else { self.place((from - 200.0).max(0.0)).0 };
            let mut last = first;
            let mut shift = 0.0;
            loop {
                let mut grown: Vec<(usize, f64)> = Vec::new();
                let (mut i, mut y) = (first, self.tops.get(first).copied().unwrap_or(0.0) - shift);
                let mut more = 0.0;
                while i < n && y < to + 200.0 {
                    let mut h = self.tops[i + 1] - self.tops[i];
                    if !self.known[i] || !self.laid.contains_key(&i) {
                        let new = self.lay(i, ui, c) as f64;
                        if !self.known[i] {
                            self.known[i] = true;
                            if y < from && i > 0 {
                                more += new - h;
                                y -= new - h;
                            }
                            grown.push((i, new - h));
                            h = new;
                        }
                    }
                    y += h;
                    i += 1;
                }
                last = last.max(i);
                if !grown.is_empty() {
                    let mut by = 0.0;
                    let mut g = grown.iter().peekable();
                    for k in first..n {
                        self.tops[k] += by;
                        if let Some((_, d)) = g.next_if(|g| g.0 == k) {
                            by += d;
                        }
                    }
                    self.tops[n] += by;
                }
                shift += more;
                // units above became smaller than guessed: the place they leave is filled with the ones before
                if first > 0 && self.tops[first] - shift > from {
                    first -= 1;
                    continue;
                }
                break;
            }
            let end = self.tops[n];
            if shift != 0.0 {
                self.jump = Some((view.min.y as f64 + shift).max(0.0));
            }
            ui.set_width(ui.available_width());
            ui.allocate_space(vec2(1.0, (end + 2.0 * TOP) as f32));
            let left = (corner.x + ((room - width) / 2.0).max(margin)).round();
            // counted from the view: positions of long documents are too big for f32
            let base = corner.y as f64 + view.min.y as f64;
            let id = ui.scope_id();
            for i in first..last {
                let y = base + self.tops[i] + TOP - shift - view.min.y as f64;
                let origin = vec2(left, (y as f32 * ppp).round() / ppp);
                if let Some(l) = self.laid.get(&i) {
                    paint(ui, l, origin, id.with(i), c, &self.doc, &self.words, &mut self.pics, &mut clicked);
                }
            }
            // what was laid out stays a little longer: the wheel goes back and forth
            if self.laid.len() > 2 * (last - first) + 60 {
                self.laid.retain(|k, _| *k + 30 >= first && *k < last + 30);
            }
        });
        self.offset = out.state.clamped_offset().y as f64;
        self.view = out.inner_rect.height();
        if let Some(l) = clicked {
            self.follow(l);
        }
        if self.jump.is_some() {
            ui.ctx().request_repaint();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(ui: &Ui, laid: &Laid, by: Vec2, id: egui::Id, c: &Colors, doc: &Doc, words: &Words, pics: &mut Pics, clicked: &mut Option<u32>) {
    let clip = ui.clip_rect();
    let p = ui.painter();
    for (k, item) in laid.items.iter().enumerate() {
        match item {
            Item::Fill(r, col) => {
                let r = r.translate(by);
                if clip.intersects(r) {
                    p.rect_filled(r, 0.0, *col);
                }
            }
            Item::Line(a, b, s) => {
                p.line_segment([*a + by, *b + by], *s);
            }
            Item::Dots(a, to, col) => {
                let a = *a + by;
                if clip.y_range().contains(a.y) {
                    p.extend(Shape::dotted_line(&[a, pos2(to + by.x, a.y)], *col, 5.0, 0.6));
                }
            }
            Item::Mark { pos, galley } => {
                if clip.intersects(galley.rect.translate(pos.to_vec2() + by)) {
                    p.galley(*pos + by, galley.clone(), c.text);
                }
            }
            Item::Text { pos, galley, links } => {
                let pos = *pos + by;
                let rect = galley.rect.translate(pos.to_vec2());
                if !clip.intersects(rect) {
                    continue;
                }
                let r = ui.interact(rect, id.with(k), Sense::click_and_drag());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, galley.text()));
                egui::text_selection::LabelSelectionState::label_text_selection(ui, &r, pos, galley.clone(), c.text, Stroke::NONE);
                if links.is_empty() {
                    continue;
                }
                let over = r.hover_pos().and_then(|p| {
                    let at = p - pos;
                    // the empty end of a row belongs to no link
                    galley.rows.iter().find(|r| r.rect().contains(at.to_pos2()))?;
                    let n = galley.cursor_from_pos(at).index.0;
                    links.iter().find(|l| l.0.contains(&n)).map(|l| l.1)
                });
                if let Some(l) = over {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    if r.clicked() {
                        *clicked = Some(l);
                    }
                    if let Some(to) = doc.links.get(l as usize).filter(|t| !t.starts_with('#')) {
                        r.on_hover_text_at_pointer(to.chars().take(300).collect::<String>());
                    }
                }
            }
            Item::Pic { rect, pic, crop, what, link } => {
                let r = rect.translate(by);
                if !clip.intersects(r) {
                    continue;
                }
                match pic.and_then(|i| pics.get(ui.ctx(), i, doc)) {
                    Some(Pic::Ready(t, _)) => {
                        let uv = Rect::from_min_max(pos2(crop[0], crop[1]), pos2(1.0 - crop[2], 1.0 - crop[3]));
                        p.image(t.id(), r, uv, Color32::WHITE);
                    }
                    got => {
                        p.rect_stroke(r, 4.0, Stroke::new(1.0_f32, c.line), StrokeKind::Inside);
                        // nothing is written while it is being decoded
                        let no = pic.is_none() || got.is_some();
                        if no && r.height() > 18.0 && r.width() > 60.0 {
                            let word = match what {
                                Drawing::Picture => &words.picture,
                                Drawing::Chart => &words.chart,
                                Drawing::Diagram => &words.diagram,
                            };
                            p.with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, word, FontId::proportional(13.0), c.dim);
                        }
                    }
                }
                if let Some(l) = link {
                    let r = ui.interact(r, id.with(k), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    if r.clicked() {
                        *clicked = Some(*l);
                    }
                    if let Some(to) = doc.links.get(*l as usize).filter(|t| !t.starts_with('#')) {
                        r.on_hover_text_at_pointer(to.chars().take(300).collect::<String>());
                    }
                }
            }
        }
    }
}

/// Rows of a long table in parts of about 15; cells joined downwards are not torn when it can be helped.
fn chunks(t: &Table) -> Vec<Range<usize>> {
    let (mut out, mut from, mut busy) = (Vec::new(), 0, 0);
    for (i, r) in t.rows.iter().enumerate() {
        if i - from >= 15 && (i >= busy || i - from >= 150) {
            out.push(from..i);
            from = i;
        }
        busy = busy.max(r.cells.iter().map(|c| i + c.rows).max().unwrap_or(0));
    }
    out.push(from..t.rows.len());
    out
}

/// A paragraph of a million letters (a dump pasted into Word) becomes several.
fn split_long(doc: &mut Doc) {
    let long = |p: &Para| p.pieces.iter().map(|p| if let Piece::Text { text, .. } = p { text.len() } else { 0 }).sum::<usize>() > 4 * LONG;
    if !doc.blocks.iter().any(|b| matches!(b, Block::Para(p) if long(p))) {
        return;
    }
    let mut moved = Vec::with_capacity(doc.blocks.len());
    let mut out = Vec::with_capacity(doc.blocks.len());
    for b in std::mem::take(&mut doc.blocks) {
        moved.push(out.len());
        match b {
            Block::Para(p) if long(&p) => out.extend(p.split(LONG).into_iter().map(Block::Para)),
            b => out.push(b),
        }
    }
    doc.blocks = out;
    for a in doc.anchors.values_mut() {
        *a = moved.get(*a).copied().unwrap_or(0);
    }
}

// ---------------------------------------------------------------- Excel

const ROW: f32 = 22.0;
const HEAD: f32 = 24.0;
const PAD: f32 = 5.0;
const FONT: f32 = 14.0;
const TABS: f32 = 32.0;
const LINE: f32 = 28.0;

/// Places of rows and columns of one sheet on the screen.
struct Grid {
    zoom: f32,
    /// Widths at the usual zoom, with those changed by the user.
    widths: Vec<f32>,
    /// Left edges; one more than there are columns.
    xs: Vec<f64>,
    /// Rows with a height of their own: number, height, how much all before them differ from usual rows.
    tall: Vec<(u32, f32, f64)>,
    more: f64,
    rows: u32,
}

impl Grid {
    fn new(s: &crate::office::xlsx::Sheet) -> Self {
        // the width is given in digits of the font
        let px = |w: f32| if w <= 0.0 { 0.0 } else { (w * 7.7 + 6.0).round() };
        let usual = px(s.usual_width.filter(|w| *w > 0.0).unwrap_or(9.0));
        let n = (s.size.1 as usize).max(1);
        let mut w = vec![usual; n];
        for (a, b, v) in &s.cols {
            for w in w.iter_mut().take(*b as usize + 1).skip(*a as usize) {
                *w = px(*v);
            }
        }
        let mut g = Grid { zoom: 1.0, widths: w, xs: Vec::new(), tall: Vec::new(), more: 0.0, rows: s.size.0.max(1) };
        g.set_zoom(s, 1.0);
        g
    }

    fn set_zoom(&mut self, s: &crate::office::xlsx::Sheet, zoom: f32) {
        self.zoom = zoom;
        self.place();
        self.more = 0.0;
        self.tall.clear();
        let usual = self.row();
        for (r, h) in &s.tall {
            let h = (h * ROW * zoom / 15.0).round();
            self.tall.push((*r, h, self.more));
            self.more += (h - usual) as f64;
        }
    }

    fn place(&mut self) {
        self.xs = vec![0.0];
        let mut x = 0.0;
        for w in &self.widths {
            x += (w * self.zoom).round() as f64;
            self.xs.push(x);
        }
    }

    /// The height of a usual row; whole points, so lines stay sharp.
    fn row(&self) -> f32 {
        (ROW * self.zoom).round()
    }

    fn empty(&self) -> f64 {
        (75.0 * self.zoom).round() as f64
    }

    fn cols(&self) -> u32 {
        self.xs.len() as u32 - 1
    }

    /// Empty columns after the last one are as wide as usual ones.
    fn x(&self, c: u32) -> f64 {
        let n = self.cols();
        if c <= n { self.xs[c as usize] } else { self.xs[n as usize] + (c - n) as f64 * self.empty() }
    }

    fn width(&self, c: u32) -> f32 {
        (self.x(c + 1) - self.x(c)) as f32
    }

    fn col_at(&self, x: f64) -> u32 {
        let end = self.xs[self.xs.len() - 1];
        if x >= end {
            return self.cols() + ((x - end) / self.empty()) as u32;
        }
        (self.xs.partition_point(|v| *v <= x) as u32).saturating_sub(1)
    }

    fn y(&self, r: u32) -> f64 {
        let i = self.tall.partition_point(|t| t.0 < r);
        let more = self.tall.get(i).map_or(self.more, |t| t.2);
        r as f64 * self.row() as f64 + more
    }

    /// Left, top, right, bottom of an object: the cells here are not as big as in Excel, so it keeps to its cells.
    fn object(&self, s: &crate::office::xlsx::Sheet, o: &crate::office::xlsx::Object) -> [f64; 4] {
        let x = |col: u32, off: f64| self.x(col) + (off / s.wide(col).max(1.0)).min(1.0) * self.width(col) as f64;
        let y = |row: u32, off: f64| self.y(row) + (off / s.high(row).max(1.0)).min(1.0) * (self.y(row + 1) - self.y(row));
        [x(o.from.2, o.from.3), y(o.from.0, o.from.1), x(o.to.2, o.to.3), y(o.to.0, o.to.1)]
    }

    fn row_at(&self, y: f64) -> u32 {
        // tops of rows only grow, so they can be halved
        let (mut a, mut b) = (0u32, 2_000_000u32);
        while a + 1 < b {
            let m = (a + b) / 2;
            if self.y(m) <= y { a = m } else { b = m }
        }
        a
    }
}

type At = (u32, u32);

/// A chart, a picture or a shape to be drawn.
#[derive(Clone, PartialEq, Debug)]
pub struct Wanted {
    pub sheet: usize,
    pub index: usize,
    /// Points.
    pub size: (f64, f64),
    pub margin: f64,
    /// Pixels, with the margins.
    pub width: u32,
    pub paper: bool,
}

/// The drawn objects of the sheets.
pub struct Pieces {
    ask: std::sync::mpsc::Sender<Wanted>,
    told: std::sync::mpsc::Receiver<(Wanted, Option<ColorImage>)>,
    /// The last picture and what has been asked for since.
    have: HashMap<(usize, usize), Drawn>,
    now: u64,
}

struct Drawn {
    asked: Wanted,
    tex: Option<egui::TextureHandle>,
    /// Drawn, also when nothing came out of it.
    done: bool,
    seen: u64,
}

impl Pieces {
    pub fn new(ask: std::sync::mpsc::Sender<Wanted>, told: std::sync::mpsc::Receiver<(Wanted, Option<ColorImage>)>) -> Self {
        Pieces { ask, told, have: HashMap::new(), now: 0 }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.now += 1;
        while let Ok((w, image)) = self.told.try_recv() {
            let Some(p) = self.have.get_mut(&(w.sheet, w.index)) else { continue };
            if let Some(i) = image {
                p.tex = Some(ctx.load_texture("sheet-object", i, egui::TextureOptions::LINEAR));
            }
            p.done = p.asked == w;
        }
        // pictures out of view go when there are too many of them
        let bytes = |p: &Drawn| p.tex.as_ref().map_or(0, |t| t.size()[0] * t.size()[1] * 4);
        let mut all: usize = self.have.values().map(bytes).sum();
        while all > MAX_TEXTURES {
            let Some(k) = self.have.iter().filter(|p| p.1.seen + 2 < self.now && p.1.tex.is_some()).min_by_key(|p| p.1.seen).map(|p| *p.0) else { break };
            all -= self.have.remove(&k).as_ref().map_or(0, bytes);
        }
    }

    /// The picture of an object for this size; an older one, stretched, until the new one is ready. `false` — still to come.
    fn get(&mut self, w: Wanted) -> (Option<(egui::TextureId, [usize; 2])>, bool) {
        let now = self.now;
        let p = self.have.entry((w.sheet, w.index)).or_insert_with(|| {
            let _ = self.ask.send(w.clone());
            Drawn { asked: w.clone(), tex: None, done: false, seen: now }
        });
        p.seen = now;
        // one at a time: while the zoom goes on, the sizes between are left out
        if p.asked != w && p.done {
            let _ = self.ask.send(w.clone());
            (p.asked, p.done) = (w, false);
        }
        (p.tex.as_ref().map(|t| (t.id(), t.size())), p.done)
    }
}

pub struct BookUi {
    book: Book,
    pub words: Words,
    pub locale: Locale,
    /// Ctrl+C copies the cells: not beside the list of files, where it copies files.
    pub keys: bool,
    sheet: usize,
    /// Hidden sheets stand among the others.
    pub show_hidden: bool,
    grids: HashMap<usize, Grid>,
    /// Selected cells by sheets: where it began and where it ends.
    chosen: HashMap<usize, (At, At)>,
    offset: Vec2,
    jump: Option<Vec2>,
    view: Vec2,
    zoom: f32,
    /// Bring the selected tab into view once.
    reveal: bool,
    pub pieces: Option<Pieces>,
    /// The end of the columns that are printed, by sheets.
    last_col: HashMap<usize, u32>,
}

/// Where a part of the table lies: the rectangle on the screen and the place of the sheet at its corner.
struct Part {
    rect: Rect,
    x: f64,
    y: f64,
}

impl BookUi {
    pub fn new(book: Book) -> Self {
        BookUi {
            sheet: book.active,
            book,
            keys: true,
            words: Words::default(),
            locale: Locale::default(),
            show_hidden: false,
            grids: HashMap::new(),
            chosen: HashMap::new(),
            offset: Vec2::ZERO,
            jump: None,
            view: Vec2::ZERO,
            zoom: 1.0,
            reveal: true,
            pieces: None,
            last_col: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub fn book(&self) -> &Book {
        &self.book
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// 1.0 is the usual size; the cell at the corner stays there.
    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = fair_zoom(zoom);
        if zoom != self.zoom {
            self.jump = Some(self.jump.unwrap_or(self.offset) * zoom / self.zoom);
            self.zoom = zoom;
        }
    }

    /// Sheets in their order: number, name, hidden. Hidden ones are here too: the caller decides about them.
    pub fn sheets(&self) -> impl Iterator<Item = (usize, &str, bool)> {
        self.book.sheets.iter().enumerate().map(|(i, s)| (i, s.name.as_str(), s.hidden))
    }

    /// Rows and columns with something in them, also under pictures and charts.
    fn used(&self, si: usize) -> Option<(u32, u32)> {
        let s = self.book.sheets.get(si)?;
        let (mut rows, mut cols) = (0, 0);
        for row in 0..s.size.0 {
            for x in s.row(row).iter().filter(|x| !x.is_empty() || self.book.style(x).fill.is_some()) {
                (rows, cols) = (row + 1, cols.max(x.col as u32 + 1));
            }
        }
        let (r, c) = (rows, cols);
        for j in s.joined.iter().filter(|j| j[0] < r && j[1] < c) {
            (rows, cols) = (rows.max(j[2] + 1), cols.max(j[3] + 1));
        }
        for o in &s.objects {
            (rows, cols) = (rows.max(o.to.0 + 1), cols.max(o.to.2 + 1));
        }
        (rows > 0 && cols > 0).then_some((rows, cols))
    }

    /// How wide a sheet is in points; None — it is empty.
    pub fn print_width(&self, si: usize) -> Option<f32> {
        let (rows, cols) = self.used(si)?;
        let s = &self.book.sheets[si];
        let g = Grid::new(s);
        let cells = g.x(cols) as f32;
        // a long text of the last cell in a row goes on past the table; one endless text must not make all the rest tiny
        let mut most = cells;
        for row in 0..rows {
            let Some(x) = s.row(row).iter().rfind(|x| !x.is_empty()) else { continue };
            let st = self.book.style(x);
            if !st.wrap && !x.is_number() {
                let n = self.book.shown(s, x, &self.locale).text.lines().next().unwrap_or("").chars().count();
                most = most.max(g.x(x.col as u32) as f32 + n as f32 * FONT * 0.56 * st.size + 2.0 * PAD);
            }
        }
        Some(most.min(cells * 1.5))
    }

    /// The pages of a sheet: first row, first column, the ones after the last. Rows and columns are not cut in two.
    /// Too many pages (one cell at the end of the sheet makes millions) — their number.
    pub fn print_parts(&mut self, si: usize, page: Vec2) -> Result<Vec<[u32; 4]>, usize> {
        let Some((rows, cols)) = self.used(si) else { return Ok(Vec::new()) };
        self.last_col.insert(si, cols);
        let g = Grid::new(&self.book.sheets[si]);
        let split = |n: u32, room: f32, at: &dyn Fn(u32) -> f64| {
            let mut out = Vec::new();
            let mut from = 0;
            for i in 1..=n {
                if at(i) - at(from) > room as f64 + 0.5 && i > from + 1 {
                    out.push((from, i - 1));
                    from = i - 1;
                }
            }
            out.push((from, n));
            out
        };
        let down = split(rows, page.y, &|r| g.y(r));
        let across = split(cols, page.x, &|c| g.x(c));
        let n = across.len() * down.len();
        if n > 20_000 {
            return Err(n);
        }
        // as Excel: all the way down, then the next columns
        Ok(across.into_iter().flat_map(|c| down.iter().map(move |r| [r.0, c.0, r.1, c.1])).collect())
    }

    /// Draws one of these pages; true — charts or pictures are still to come. No lines between the cells, as Excel does it.
    pub fn printed(&mut self, ui: &mut Ui, si: usize, [r0, c0, r1, c1]: [u32; 4], c: &Colors) -> bool {
        let s = &mut self.book.sheets[si];
        s.no_grid = true;
        let g = self.grids.entry(si).or_insert_with(|| Grid::new(s));
        let all = ui.max_rect();
        let (x, y) = (g.x(c0), g.y(r0));
        // a long text of the last column goes on over the empty ones
        let w = if self.last_col.get(&si).is_some_and(|l| c1 >= *l) { all.width() } else { (g.x(c1) - x) as f32 };
        let rect = Rect::from_min_size(all.min, vec2(w, (g.y(r1) - y) as f32)).intersect(all);
        let part = Part { rect, x, y };
        let s = &self.book.sheets[si];
        cells(ui, &self.book, s, g, &part, &self.locale, None, c);
        let Some(pieces) = self.pieces.as_mut().filter(|_| !s.objects.is_empty()) else { return false };
        pieces.poll(ui.ctx());
        let p = ui.painter().with_clip_rect(rect);
        for o in &s.objects {
            let r = g.object(s, o);
            let r = Rect::from_min_max(rect.min + vec2((r[0] - x) as f32, (r[1] - y) as f32), rect.min + vec2((r[2] - x) as f32, (r[3] - y) as f32));
            if r.expand(o.margin as f32 * 2.0).intersects(rect) {
                object(&p, pieces, si, o, r, c, &self.words);
            }
        }
        pieces.have.values().any(|p| !p.done && p.seen == pieces.now)
    }

    /// The number of the sheet in view.
    pub fn sheet(&self) -> usize {
        self.sheet
    }

    pub fn set_sheet(&mut self, i: usize) {
        if i < self.book.sheets.len() && i != self.sheet {
            self.sheet = i;
            self.reveal = true;
            self.jump = None;
        }
    }

    /// The sheet in view as text with tabs.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.part((0, 0), (u32::MAX, u32::MAX)).unwrap_or_default()
    }

    /// The selected cells as text with tabs, for the clipboard.
    pub fn copy(&self) -> Option<String> {
        let (a, b) = *self.chosen.get(&self.sheet)?;
        self.part(a, b)
    }

    fn part(&self, a: At, b: At) -> Option<String> {
        const MAX: usize = 32 << 20;
        let s = self.book.sheets.get(self.sheet)?;
        let (r0, r1, c0, c1) = (a.0.min(b.0), a.0.max(b.0).min(s.size.0.max(1) - 1), a.1.min(b.1), a.1.max(b.1).min(s.size.1.max(1) - 1));
        let mut out = String::new();
        for r in r0..=r1 {
            if r > r0 {
                out.push_str("\r\n");
            }
            let row = s.row(r);
            let mut at = c0;
            for c in row.iter().filter(|c| (c0..=c1).contains(&(c.col as u32))) {
                while at < c.col as u32 {
                    out.push('\t');
                    at += 1;
                }
                let t = self.book.shown(s, c, &self.locale).text;
                if t.contains(['\t', '\n', '"']) {
                    out.push('"');
                    out.push_str(&t.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(&t);
                }
            }
            if out.len() > MAX {
                break;
            }
        }
        Some(out)
    }

    /// For the arrow keys: the selection goes to another cell and is brought into view.
    pub fn move_cell(&mut self, rows: i32, cols: i32) {
        let grid = &self.grids;
        let Some(g) = grid.get(&self.sheet) else { return };
        let (r, c) = self.chosen.get(&self.sheet).map_or((0, 0), |s| s.1);
        let to = (r.saturating_add_signed(rows).min(g.rows - 1), c.saturating_add_signed(cols).min(g.cols() - 1));
        let s = &self.book.sheets[self.sheet];
        // the same as in `table`: a frozen part bigger than most of the window is not frozen
        let mut frozen = s.frozen;
        if frozen.0 > 0 && g.y(frozen.0) > (self.view.y as f64 + g.y(frozen.0)) * 0.6 {
            frozen.0 = 0;
        }
        if frozen.1 > 0 && g.x(frozen.1) > (self.view.x as f64 + g.x(frozen.1)) * 0.6 {
            frozen.1 = 0;
        }
        let (fx, fy) = (g.x(frozen.1), g.y(frozen.0));
        let near = |from: f64, to: f64, off: f32, view: f32| if from < off as f64 { from as f32 } else if to > (off + view) as f64 { (to - view as f64) as f32 } else { off };
        let old = self.jump.unwrap_or(self.offset);
        let x = if to.1 < frozen.1 { old.x } else { near(g.x(to.1) - fx, g.x(to.1 + 1) - fx, old.x, self.view.x) };
        let y = if to.0 < frozen.0 { old.y } else { near(g.y(to.0) - fy, g.y(to.0 + 1) - fy, old.y, self.view.y) };
        self.jump = Some(vec2(x.max(0.0), y.max(0.0)));
        self.chosen.insert(self.sheet, (to, to));
    }

    pub fn ui(&mut self, ui: &mut Ui, c: &Colors) {
        self.sheet = self.sheet.min(self.book.sheets.len().saturating_sub(1));
        if self.book.sheets.is_empty() {
            return;
        }
        let all = ui.available_rect_before_wrap();
        ui.allocate_rect(all, Sense::hover());
        let p = ui.painter_at(all);
        p.rect_filled(all, 0.0, c.back);
        let (line, rest) = all.split_top_bottom_at_y(all.top() + LINE);
        let (table, tabs) = rest.split_top_bottom_at_y(rest.bottom() - TABS);
        self.line(ui, line, c);
        self.tabs(ui, tabs, c);
        let s = &self.book.sheets[self.sheet];
        if let Some(p) = &mut self.pieces {
            p.poll(ui.ctx());
        }
        if let (true, Some(o), Some(all)) = (s.chart, s.objects.first().filter(|o| !o.unknown), &mut self.pieces) {
            // a sheet that is only a chart: as big as the window lets it
            let room = table.shrink(12.0);
            let k = (room.width() / o.size.0 as f32).min(room.height() / o.size.1 as f32).max(0.05);
            let r = Rect::from_center_size(table.center(), vec2(o.size.0 as f32, o.size.1 as f32) * k);
            object(&ui.painter_at(table), all, self.sheet, o, r, c, &self.words);
            return;
        }
        if s.chart || (s.is_empty() && s.joined.is_empty()) {
            let word = if s.chart { &self.words.chart_sheet } else { &self.words.empty };
            p.text(table.center(), Align2::CENTER_CENTER, word, FontId::proportional(FONT), c.dim);
            return;
        }
        self.table(ui, table, c);
        let copy = self.keys
            && self.chosen.contains_key(&self.sheet)
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            // letters selected in the line above are copied by egui itself
            && !ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
        if copy {
            if let Some(t) = self.copy() {
                ui.ctx().copy_text(t);
            }
        }
    }

    /// The address and the whole text of the selected cell.
    fn line(&self, ui: &mut Ui, r: Rect, c: &Colors) {
        let p = ui.painter_at(r);
        p.rect_filled(r, 0.0, c.head);
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0_f32, c.line));
        let Some((_, at)) = self.chosen.get(&self.sheet) else { return };
        let s = &self.book.sheets[self.sheet];
        let name = format!("{}{}", col_name(at.1), at.0 + 1);
        p.text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, name, FontId::new(13.0, c.bold.clone()), c.dim);
        let Some(cell) = s.cell(at.0, at.1) else { return };
        let text: String = self.book.exact(s, cell, &self.locale).chars().take(2000).map(|c| if c == '\n' { ' ' } else { c }).collect();
        if !text.is_empty() {
            let place = Rect::from_min_max(pos2(r.left() + 80.0, r.top()), r.max - vec2(8.0, 1.0));
            let mut u = ui.new_child(egui::UiBuilder::new().id_salt("cell-text").max_rect(place).layout(egui::Layout::left_to_right(egui::Align::Center)));
            u.add(egui::Label::new(egui::RichText::new(text).size(FONT).color(c.text)).truncate().selectable(true));
        }
    }

    fn tabs(&mut self, ui: &mut Ui, r: Rect, c: &Colors) {
        ui.painter().rect_filled(r, 0.0, c.head);
        ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0_f32, c.line));
        let mut place = r.shrink2(vec2(8.0, 0.0));
        let (cut, missing) = (self.book.sheets[self.sheet].cut, self.book.sheets[self.sheet].missing);
        if cut || missing != 0 {
            // what of the sheet is not here, or not as in Excel: said, not kept quiet
            let word = if cut { &self.words.cut } else { &self.words.partly };
            let g = ui.painter().layout_no_wrap(word.clone(), FontId::proportional(12.0), c.dim);
            let x = place.right() - g.size().x - if missing != 0 { 20.0 } else { 0.0 };
            if x > place.left() + 160.0 {
                let at = Rect::from_min_max(pos2(x - 6.0, r.top() + 3.0), pos2(place.right(), r.bottom() - 3.0));
                if missing != 0 {
                    let more: Vec<&str> = self.words.lacks.iter().enumerate().filter(|(i, _)| missing >> i & 1 == 1).map(|(_, w)| w.as_str()).collect();
                    let h = ui.interact(at, ui.scope_id().with("partly"), Sense::click());
                    h.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, word));
                    if h.hovered() {
                        ui.painter().rect_filled(at, 4.0, c.text.gamma_multiply(0.07));
                    }
                    // a sign that there is something to read
                    let m = pos2(place.right() - 8.0, r.center().y);
                    ui.painter().circle_stroke(m, 5.5, Stroke::new(1.0_f32, c.dim));
                    ui.painter().text(m, Align2::CENTER_CENTER, "?", FontId::proportional(9.0), c.dim);
                    let list = more.join("\n");
                    let show = |ui: &mut Ui| {
                        ui.set_max_width(420.0);
                        ui.label(&list);
                    };
                    egui::Popup::from_toggle_button_response(&h).show(show);
                    if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&h)) {
                        h.on_hover_ui(show);
                    }
                }
                ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, c.dim);
                place.max.x = x - 12.0;
            }
        }
        let mut u = ui.new_child(egui::UiBuilder::new().id_salt("sheets").max_rect(place));
        let mut go = None;
        let reveal = std::mem::take(&mut self.reveal);
        egui::ScrollArea::horizontal().auto_shrink(false).content_margin(0).id_salt("sheets").show(&mut u, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, s) in self.book.sheets.iter().enumerate() {
                    if s.hidden && !self.show_hidden && i != self.sheet {
                        continue;
                    }
                    let on = i == self.sheet;
                    let col = if s.hidden { c.dim } else { c.text };
                    let g = ui.painter().layout_no_wrap(s.name.clone(), FontId::new(13.0, if on { c.bold.clone() } else { FontFamily::Proportional }), col);
                    let (rect, r) = ui.allocate_exact_size(vec2(g.size().x + 24.0, TABS - 1.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, &s.name));
                    if on {
                        ui.painter().rect_filled(rect, 0.0, c.back);
                        ui.painter().rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.max), 0.0, c.accent);
                    } else if r.hovered() {
                        ui.painter().rect_filled(rect, 0.0, c.text.gamma_multiply(0.07));
                    }
                    ui.painter().galley(rect.center() - g.size() / 2.0, g, col);
                    if on && reveal {
                        ui.scroll_to_rect(rect, None);
                    }
                    if r.clicked() {
                        go = Some(i);
                    }
                }
            });
        });
        if let Some(i) = go.filter(|i| *i != self.sheet) {
            self.set_sheet(i);
            ui.ctx().request_repaint();
        }
    }

    fn table(&mut self, ui: &mut Ui, r: Rect, c: &Colors) {
        let si = self.sheet;
        let s = &self.book.sheets[si];
        let g = self.grids.entry(si).or_insert_with(|| Grid::new(s));
        let z = self.zoom;
        if g.zoom != z {
            g.set_zoom(s, z);
        }
        let head = (HEAD * z).round();
        let ppp = ui.pixels_per_point();
        let digits = g.rows.max(100).to_string().len() as f32;
        let side = ((digits * 7.5 + 14.0) * z).round();
        let body = Rect::from_min_max(r.min + vec2(side, head), r.max);
        if body.width() < 20.0 || body.height() < 20.0 {
            return;
        }
        // rows and columns that stay in place, unless they leave no room for the others
        let mut frozen = s.frozen;
        if g.y(frozen.0) > body.height() as f64 * 0.6 {
            frozen.0 = 0;
        }
        if g.x(frozen.1) > body.width() as f64 * 0.6 {
            frozen.1 = 0;
        }
        let (fx, fy) = (g.x(frozen.1), g.y(frozen.0));
        let main = Rect::from_min_max(body.min + vec2(fx as f32, fy as f32), body.max);
        let id = ui.scope_id().with(("table", si));
        // under the scroll bars, so they are pressed first
        let whole = ui.interact(body, id, Sense::click_and_drag());

        let mut u = ui.new_child(egui::UiBuilder::new().id_salt(("scroll", si)).max_rect(main));
        let mut area = egui::ScrollArea::both().auto_shrink(false).content_margin(0).id_salt("cells");
        if let Some(j) = self.jump.take() {
            area = area.scroll_offset(j);
        }
        let size = vec2((g.x(g.cols()) - fx) as f32 + 40.0, (g.y(g.rows) - fy) as f32 + 40.0);
        let mut off = Vec2::ZERO;
        let out = area.show_viewport(&mut u, |ui, view| {
            ui.allocate_space(size);
            // whole pixels, or lines and letters tremble while scrolling
            off = (view.min.to_vec2() * ppp).round() / ppp;
        });
        let inner = out.inner_rect.intersect(main);
        self.offset = out.state.clamped_offset();
        self.view = inner.size();

        let (x, y) = (fx + off.x as f64, fy + off.y as f64);
        let right = inner.right();
        let bottom = inner.bottom();
        let mut parts = vec![Part { rect: Rect::from_min_max(main.min, pos2(right, bottom)), x, y }];
        if frozen.0 > 0 {
            parts.push(Part { rect: Rect::from_min_max(pos2(main.left(), body.top()), pos2(right, main.top())), x, y: 0.0 });
        }
        if frozen.1 > 0 {
            parts.push(Part { rect: Rect::from_min_max(pos2(body.left(), main.top()), pos2(main.left(), bottom)), x: 0.0, y });
        }
        if frozen.0 > 0 && frozen.1 > 0 {
            parts.push(Part { rect: Rect::from_min_max(body.min, main.min), x: 0.0, y: 0.0 });
        }
        let chosen = self.chosen.get(&si).copied();
        for p in &parts {
            cells(ui, &self.book, s, g, p, &self.locale, chosen, c);
            if let Some(all) = self.pieces.as_mut().filter(|_| !s.objects.is_empty()) {
                let painter = ui.painter().with_clip_rect(p.rect);
                for o in &s.objects {
                    let r = g.object(s, o);
                    let r = Rect::from_min_max(p.rect.min + vec2((r[0] - p.x) as f32, (r[1] - p.y) as f32), p.rect.min + vec2((r[2] - p.x) as f32, (r[3] - p.y) as f32));
                    if r.expand(o.margin as f32 * 2.0 * g.zoom).intersects(painter.clip_rect()) {
                        object(&painter, all, si, o, r, c, &self.words);
                    }
                }
            }
        }
        let painter = ui.painter_at(r);
        let strong = Stroke::new(1.0_f32, mix(c.line, c.text, 0.35));
        if frozen.0 > 0 {
            painter.hline(body.left()..=right, main.top() - 0.5, strong);
        }
        if frozen.1 > 0 {
            painter.vline(main.left() - 0.5, body.top()..=bottom, strong);
        }

        // the letters and the numbers at the edges
        painter.rect_filled(Rect::from_min_max(r.min, pos2(r.right(), body.top())), 0.0, c.head);
        painter.rect_filled(Rect::from_min_max(r.min, pos2(body.left(), r.bottom())), 0.0, c.head);
        let edge = Stroke::new(1.0_f32, c.line);
        let small = FontId::proportional(12.0 * z);
        let marked = Color32::from(c.accent).gamma_multiply(0.22);
        let (cs, rs) = chosen.map_or((1..=0, 1..=0), |(a, b)| (a.1.min(b.1)..=a.1.max(b.1), a.0.min(b.0)..=a.0.max(b.0)));
        let mut widths = None;
        // the part that moves, then the one that stays; without the latter both begin at the same place (until 0.56 the letters and
        // the numbers were then drawn twice, one over another, as soon as the sheet was scrolled)
        for (moves, from, x0, lo) in [(true, main.left(), x, frozen.1), (false, body.left(), 0.0, 0)] {
            let to = if moves { right } else { main.left() };
            if to <= from {
                continue;
            }
            let clip = painter.with_clip_rect(Rect::from_min_max(pos2(from, r.top()), pos2(to, body.top())));
            let mut col = g.col_at(x0).max(lo);
            loop {
                let l = from + (g.x(col) - x0) as f32;
                if l >= to || col > 16_383 {
                    break;
                }
                let w = g.width(col);
                if w > 0.0 {
                    let cell = Rect::from_min_size(pos2(l, r.top()), vec2(w, head));
                    if cs.contains(&col) {
                        clip.rect_filled(cell, 0.0, marked);
                    }
                    clip.text(cell.center(), Align2::CENTER_CENTER, col_name(col), small.clone(), c.dim);
                    clip.vline(cell.right() - 0.5, cell.y_range(), edge);
                    // the border is dragged; a double click makes the column as wide as its visible texts
                    if col < g.cols() && cell.right() < to {
                        let handle = Rect::from_center_size(pos2(cell.right(), cell.center().y), vec2(8.0, head));
                        let h = ui.interact(handle, id.with(("border", col)), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
                        if h.double_clicked() {
                            widths = Some((col, None));
                        } else if h.dragged() {
                            if let Some(p) = h.interact_pointer_pos() {
                                widths = Some((col, Some((p.x - cell.left()).clamp(12.0 * z, 1500.0 * z).round())));
                            }
                        }
                    }
                }
                col += 1;
            }
        }
        for (moves, from, y0, lo) in [(true, main.top(), y, frozen.0), (false, body.top(), 0.0, 0)] {
            let to = if moves { bottom } else { main.top() };
            if to <= from {
                continue;
            }
            let clip = painter.with_clip_rect(Rect::from_min_max(pos2(r.left(), from), pos2(body.left(), to)));
            let mut row = g.row_at(y0).max(lo);
            let mut t = from + (g.y(row) - y0) as f32;
            while t < to && row <= 1_048_575 {
                let h = (g.y(row + 1) - g.y(row)) as f32;
                if h > 0.0 {
                    let cell = Rect::from_min_size(pos2(r.left(), t), vec2(side, h));
                    if rs.contains(&row) {
                        clip.rect_filled(cell, 0.0, marked);
                    }
                    clip.text(cell.center(), Align2::CENTER_CENTER, (row + 1).to_string(), small.clone(), c.dim);
                    clip.hline(cell.x_range(), cell.bottom() - 0.5, edge);
                }
                t += h;
                row += 1;
            }
        }
        painter.hline(r.x_range(), body.top() - 0.5, edge);
        painter.vline(body.left() - 0.5, r.y_range(), edge);

        if let Some((col, w)) = widths {
            let w = w.unwrap_or_else(|| {
                let rows = g.row_at(y)..g.row_at(y + inner.height() as f64) + 1;
                let mut most = 24.0_f32;
                for row in rows.chain(0..frozen.0) {
                    if let Some(cell) = s.cell(row, col).filter(|c| !c.is_empty()) {
                        let st = self.book.style(cell);
                        let t: String = self.book.shown(s, cell, &self.locale).text.lines().next().unwrap_or("").chars().take(200).collect();
                        let f = FontId::new(FONT * z * st.size, if st.bold { c.bold.clone() } else { FontFamily::Proportional });
                        most = most.max(ui.painter().layout_no_wrap(t, f, c.text).size().x + 2.0 * PAD * z + 2.0);
                    }
                }
                most.min(800.0).ceil()
            });
            if let Some(old) = g.widths.get_mut(col as usize) {
                *old = w / z;
            }
            g.place();
            ui.ctx().request_repaint();
        }

        // choosing cells
        let cell_at = |p: Pos2| {
            let x = if p.x < main.left() { (p.x - body.left()).max(0.0) as f64 } else { x + (p.x - main.left()) as f64 };
            let y = if p.y < main.top() { (p.y - body.top()).max(0.0) as f64 } else { y + (p.y - main.top()) as f64 };
            (g.row_at(y).min(g.rows - 1), g.col_at(x).min(g.cols() - 1))
        };
        let pressed = whole.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        if let Some(p) = whole.interact_pointer_pos().filter(|_| whole.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())) {
            let mut at = cell_at(p);
            if let Some(j) = s.joined.iter().find(|j| (j[0]..=j[2]).contains(&at.0) && (j[1]..=j[3]).contains(&at.1)) {
                at = (j[0], j[1]);
            }
            let shift = ui.input(|i| i.modifiers.shift);
            let new = match chosen {
                Some((a, _)) if !pressed || shift => (a, at),
                _ => (at, at),
            };
            if Some(new) != chosen {
                self.chosen.insert(si, new);
                ui.ctx().request_repaint();
            }
        }
    }
}

/// Paints a chart, a picture or a shape into its place.
fn object(p: &egui::Painter, all: &mut Pieces, sheet: usize, o: &crate::office::xlsx::Object, r: Rect, c: &Colors, words: &Words) {
    if r.width() < 1.0 && r.height() < 1.0 {
        return;
    }
    let named = |p: &egui::Painter| {
        p.rect(r, 0.0, mix(c.back, c.text, 0.04), Stroke::new(1.0_f32, c.line), StrokeKind::Inside);
        p.with_clip_rect(r.intersect(p.clip_rect())).text(r.center(), Align2::CENTER_CENTER, &words.chart, FontId::proportional(FONT), c.dim);
    };
    if o.unknown {
        return named(p);
    }
    let ppp = p.ctx().pixels_per_point();
    let m = o.margin as f32;
    // points of Excel in the place on the screen, which has other proportions
    let (kx, ky) = (r.width() / o.size.0.max(0.1) as f32, r.height() / o.size.1.max(0.1) as f32);
    let k = kx.max(ky).max(0.05);
    let width = ((o.size.0 as f32 + 2.0 * m) * k * ppp).round().clamp(8.0, 4096.0) as u32;
    let size = ((r.width() / k) as f64, (r.height() / k) as f64);
    let w = Wanted { sheet, index: o.index, size: (size.0.max(0.1), size.1.max(0.1)), margin: o.margin, width: ((size.0 as f32 + 2.0 * m) * k * ppp).round().clamp(8.0, width.max(8) as f32) as u32, paper: !o.bare && light(c.back) < 0.18 };
    let (tex, done) = all.get(w);
    let place = r.expand(m * k);
    match tex {
        Some((t, size)) => {
            // pixel on pixel, or the letters are blurred
            let real = vec2(size[0] as f32, size[1] as f32) / ppp;
            let place = if done && (real - place.size()).abs().max_elem() < 1.5 { Rect::from_min_size((place.min * ppp).round() / ppp, real) } else { place };
            p.image(t, place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None if !done && !o.bare => {
            p.rect_filled(r, 0.0, mix(c.back, c.text, 0.04));
        }
        None => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn cells(ui: &Ui, book: &Book, s: &crate::office::xlsx::Sheet, g: &Grid, part: &Part, l: &Locale, chosen: Option<(At, At)>, c: &Colors) {
    let clip = part.rect;
    if clip.width() < 1.0 || clip.height() < 1.0 {
        return;
    }
    let p = ui.painter().with_clip_rect(clip);
    let clip = p.clip_rect();
    let sx = |col: u32| part.rect.left() + (g.x(col) - part.x) as f32;
    let sy = |row: u32| part.rect.top() + (g.y(row) - part.y) as f32;
    let (c0, r0) = (g.col_at(part.x), g.row_at(part.y));
    let c1 = g.col_at(part.x + part.rect.width() as f64);
    let r1 = g.row_at(part.y + part.rect.height() as f64);
    let area = |a: At, b: At| Rect::from_min_max(pos2(sx(a.1), sy(a.0)), pos2(sx(b.1 + 1), sy(b.0 + 1)));
    let rows: Vec<(u32, f32, f32)> = (r0..=r1).map(|r| (r, sy(r), sy(r + 1))).filter(|r| r.2 > r.1).collect();

    if !s.no_grid {
        let line = Stroke::new(1.0_f32, c.line.gamma_multiply(0.6));
        for col in c0..=c1 {
            p.vline(sx(col + 1) - 0.5, clip.y_range(), line);
        }
        for r in &rows {
            p.hline(clip.x_range(), r.2 - 0.5, line);
        }
    }
    let joined: Vec<&[u32; 4]> = s.joined.iter().take_while(|j| j[0] <= r1).filter(|j| j[2] >= r0 && j[3] >= c0 && j[1] <= c1).take(3000).collect();
    let covered = |r: u32, col: u32| joined.iter().any(|j| (j[0]..=j[2]).contains(&r) && (j[1]..=j[3]).contains(&col));

    // what the rules of the sheet do to the cells in view, also to empty ones. In the order of rows and columns: the
    // fills lie one point over each other, and in a chance order the seams were different in every frame
    let looks: BTreeMap<(u32, u32), std::sync::Arc<RuleLook>> = match &s.rules {
        Some(_) => rows.iter().flat_map(|r| (c0..=c1).map(move |c| (r.0, c))).take(20_000).filter_map(|(r, c)| Some(((r, c), book.look(s, r, c)?))).collect(),
        None => BTreeMap::new(),
    };
    let look_at = |r: u32, col: u32| looks.get(&(r, col)).map(|l| &**l);
    let fill_at = |r: u32, col: u32| look_at(r, col).and_then(|l| l.dxf.fill).or_else(|| s.cell(r, col).and_then(|x| book.style(x).fill));
    for (r, top, bottom) in &rows {
        let row = s.row(*r);
        let from = row.partition_point(|x| (x.col as u32) < c0);
        for cell in row[from..].iter().take_while(|x| x.col as u32 <= c1) {
            let (st, col) = (book.style(cell), cell.col as u32);
            if let Some(f) = st.fill.filter(|_| slope(st, bottom - top) == 0.0) {
                p.rect_filled(Rect::from_min_max(pos2(sx(col) - 1.0, top - 1.0), pos2(sx(col + 1), *bottom)), 0.0, fill(f, c.back));
            }
        }
    }
    for ((r, col), l) in &looks {
        if let Some(f) = l.dxf.fill {
            p.rect_filled(Rect::from_min_max(pos2(sx(*col) - 1.0, sy(*r) - 1.0), pos2(sx(col + 1), sy(r + 1))), 0.0, fill(f, c.back));
        }
        if let Some(b) = l.bar.as_ref().filter(|_| !covered(*r, *col)) {
            bar(&p, b, Rect::from_min_max(pos2(sx(*col), sy(*r)), pos2(sx(col + 1), sy(r + 1))), c, g.zoom);
        }
    }
    for j in &joined {
        let r = area((j[0], j[1]), (j[2], j[3]));
        let back = fill_at(j[0], j[1]).map_or(c.back, |f| fill(f, c.back));
        p.rect_filled(Rect::from_min_max(r.min - Vec2::splat(1.0), r.max), 0.0, back);
        if let Some(b) = look_at(j[0], j[1]).and_then(|l| l.bar.as_ref()) {
            bar(&p, b, r, c, g.zoom);
        }
        if !s.no_grid {
            p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0_f32, c.line.gamma_multiply(0.6)));
            p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0_f32, c.line.gamma_multiply(0.6)));
        }
    }
    for (r, top, bottom) in &rows {
        let row = s.row(*r);
        let from = row.partition_point(|x| (x.col as u32) < c0);
        for cell in row[from..].iter().take_while(|x| x.col as u32 <= c1) {
            let (st, col) = (book.style(cell), cell.col as u32);
            if st.lines.iter().all(Option::is_none) || g.width(col) <= 0.0 {
                continue;
            }
            let l = &st.lines;
            // borders and the fill of a cell go along with a sloping text
            let lean = slope(st, bottom - top);
            if lean != 0.0 {
                let at = |x: f32, y: f32| pos2(x + if y == *top { lean } else { 0.0 }, y - 0.5);
                let (left, right) = (sx(col) - 0.5, sx(col + 1) - 0.5);
                let over = ui.painter().with_clip_rect(Rect::from_min_max(pos2(part.rect.left(), *top - 1.0), pos2(part.rect.right(), *bottom)).intersect(clip));
                if let Some(f) = st.fill {
                    over.add(Shape::convex_polygon(vec![at(left, *bottom), at(right, *bottom), at(right, *top), at(left, *top)], fill(f, c.back), Stroke::NONE));
                }
                for (l, a, b) in [(l[0], at(left, *bottom), at(left, *top)), (l[1], at(right, *bottom), at(right, *top)), (l[2], at(left, *top), at(right, *top)), (l[3], at(left, *bottom), at(right, *bottom))] {
                    if let Some((wide, color)) = l {
                        over.line_segment([a, b], Stroke::new(wide as f32, border(color, c.back, c.text)));
                    }
                }
                continue;
            }
            let (left, right, top, bottom) = (sx(col) - 0.5, sx(col + 1) - 0.5, top - 0.5, bottom - 0.5);
            // joined cells keep the borders they had before: only those around the whole are seen
            let whole = joined.iter().find(|j| (j[0]..=j[2]).contains(r) && (j[1]..=j[3]).contains(&col));
            let inner = whole.map_or([false; 4], |j| [col > j[1], col < j[3], *r > j[0], *r < j[2]]);
            for (i, l) in l.iter().enumerate() {
                let Some((wide, color)) = l.as_ref().filter(|_| !inner[i]) else { continue };
                let line = Stroke::new(*wide as f32, border(*color, c.back, c.text));
                match i {
                    0 => p.vline(left, top..=bottom, line),
                    1 => p.vline(right, top..=bottom, line),
                    2 => p.hline(left..=right, top, line),
                    _ => p.hline(left..=right, bottom, line),
                };
            }
        }
    }
    let first = s.sparks.partition_point(|k| k.at.0 < r0);
    for k in s.sparks[first..].iter().take_while(|k| k.at.0 <= r1).filter(|k| (c0..=c1).contains(&k.at.1)) {
        let (r, col) = k.at;
        let whole = joined.iter().find(|j| (j[0], j[1]) == (r, col)).map_or((r, col), |j| (j[2], j[3]));
        let v = book.spark(s, k);
        spark(&p, &v, book.spark_ends(s, k, &v), &k.look, area((r, col), whole), c, g.zoom);
    }
    let chosen = chosen.map(|(a, b)| {
        let (a, b) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
        let end = joined.iter().find(|j| (j[0], j[1]) == b).map_or(b, |j| (j[2], j[3]));
        area(a, end)
    });
    if let Some(r) = chosen {
        p.rect_filled(r, 0.0, c.accent.gamma_multiply(0.16));
    }

    for (r, top, bottom) in &rows {
        let row = s.row(*r);
        // the last text before the view may reach into it
        let mut from = row.partition_point(|x| (x.col as u32) < c0);
        while from > 0 {
            from -= 1;
            if !row[from].is_empty() {
                break;
            }
        }
        for (i, cell) in row.iter().enumerate().skip(from) {
            let col = cell.col as u32;
            if col > c1 {
                break;
            }
            if cell.is_empty() || g.width(col) <= 0.0 || covered(*r, col) {
                continue;
            }
            let rect = Rect::from_min_max(pos2(sx(col), *top), pos2(sx(col + 1), *bottom));
            // a text goes over the empty cells beside it
            let free = |i: usize| {
                let next = row[i + 1..].iter().find(|x| !x.is_empty()).map_or(c1 + 1, |x| (x.col as u32).min(c1 + 1));
                sx(next)
            };
            let before = || {
                let prev = row[..i].iter().rev().find(|x| !x.is_empty()).map_or(c0, |x| (x.col as u32 + 1).max(c0));
                sx(prev)
            };
            let look = look_at(*r, col);
            if let Some(i) = look.and_then(|l| l.icon) {
                icon(&p, i, rect, c, g.zoom);
            }
            if look.is_some_and(|l| l.no_value) {
                continue;
            }
            let below = p.add(Shape::Noop);
            let Some((from, to)) = text(&p, book, s, cell, rect, (&before, &|| free(i)), l, c, g.zoom, look) else { continue };
            // lines between cells are not drawn through a text that goes over them
            let gaps = (c0..=c1 + 1).map(|k| (k, sx(k))).filter(|(_, x)| *x > from && *x < to && (*x <= rect.left() || *x >= rect.right()));
            let gaps = gaps.map(|(k, x)| {
                let back = fill_at(*r, k).map_or(c.back, |f| fill(f, c.back));
                Shape::rect_filled(Rect::from_min_max(pos2(x - 1.5, top + 0.5), pos2(x + 0.5, bottom - 1.5)), 0.0, back)
            });
            let gaps: Vec<Shape> = if to > rect.right() || from < rect.left() { gaps.collect() } else { Vec::new() };
            if !gaps.is_empty() {
                p.set(below, Shape::Vec(gaps));
            }
        }
    }
    for j in &joined {
        if let Some(cell) = s.cell(j[0], j[1]).filter(|x| !x.is_empty()) {
            let r = area((j[0], j[1]), (j[2], j[3]));
            let look = look_at(j[0], j[1]);
            if let Some(i) = look.and_then(|l| l.icon) {
                icon(&p, i, r, c, g.zoom);
            }
            if !look.is_some_and(|l| l.no_value) {
                text(&p, book, s, cell, r, (&|| r.left(), &|| r.right()), l, c, g.zoom, look);
            }
        }
    }
    if let Some(r) = chosen {
        p.rect_stroke(r.translate(vec2(-0.5, -0.5)), 0.0, Stroke::new(2.0_f32, c.accent), StrokeKind::Middle);
    }
}

/// How far the top of a cell with a sloping text stands to the right of its bottom; only a cell with borders leans.
fn slope(st: &crate::office::xlsx::CellStyle, height: f32) -> f32 {
    if matches!(st.turn, 0 | 90 | -90 | 255) || st.lines.iter().all(Option::is_none) {
        return 0.0;
    }
    height / (st.turn as f32).to_radians().tan()
}

/// A text that goes up, down, along a slope, or letter under letter.
#[allow(clippy::too_many_arguments)]
fn turned(p: &egui::Painter, t: &str, f: TextFormat, color: Color32, st: &crate::office::xlsx::CellStyle, side: Side, r: Rect, pad: f32) {
    let t: String = t.chars().take(400).map(|c| if c == '\n' { ' ' } else { c }).collect();
    let inside = p.with_clip_rect(r.intersect(p.clip_rect()));
    let top_of = |h: f32| match st.vertical {
        0 => r.top() + 2.0,
        1 => r.center().y - h / 2.0,
        _ => r.bottom() - h - 2.0,
    };
    if st.turn == 255 {
        let mut j = LayoutJob::single_section(t.chars().take(100).flat_map(|c| [c, '\n']).collect::<String>().trim_end().to_owned(), f);
        j.halign = egui::Align::Center;
        let g = p.layout_job(j);
        inside.galley(pos2(r.center().x, top_of(g.size().y)), g, color);
        return;
    }
    let mut j = LayoutJob::single_section(t, f);
    j.wrap.max_width = f32::INFINITY;
    let g = p.layout_job(j);
    let (w, h) = (g.size().x, g.size().y);
    let a = -(st.turn as f32).to_radians();
    let (sin, cos) = (a.sin().abs(), a.cos());
    // the box around the turned text; its corner that the text begins from
    let (bw, bh) = (w * cos + h * sin, w * sin + h * cos);
    let up = st.turn > 0;
    let straight = st.turn.abs() == 90;
    let left = match (straight, side) {
        // what goes up stands at the right edge, what goes down at the left one, unless the cell says otherwise
        (true, Side::Center) => r.center().x - bw / 2.0,
        (true, Side::Left) if st.side == Side::Left => r.left() + pad * 0.5,
        (true, _) if st.side == Side::Right || up => r.right() - bw - pad * 0.5,
        (true, _) => r.left() + pad * 0.5,
        // a slope has its lower end in the middle of the cell
        (false, _) if up => r.center().x - h * sin,
        (false, _) => r.center().x + h * sin - bw,
    };
    let top = top_of(bh);
    let pos = if up { pos2(left, top + w * sin) } else { pos2(left + h * sin, top) };
    let on = if straight { inside } else { p.with_clip_rect(Rect::from_x_y_ranges(p.clip_rect().x_range(), r.y_range()).intersect(p.clip_rect())) };
    on.add(egui::epaint::TextShape::new(pos, g, color).with_angle(a));
}

/// A small chart inside of a cell; `ends` — the scale.
fn spark(p: &egui::Painter, v: &[Option<f64>], ends: (f64, f64), k: &crate::office::xlsx::SparkLook, cell: Rect, c: &Colors, z: f32) {
    let r = cell.shrink2(vec2(4.0, 3.0) * z);
    let (mut lo, mut hi) = ends;
    let Some((least, most)) = v.iter().flatten().fold(None, |e: Option<(f64, f64)>, n| Some(e.map_or((*n, *n), |e| (e.0.min(*n), e.1.max(*n))))) else { return };
    if r.width() < 4.0 || r.height() < 3.0 {
        return;
    }
    let mut v = v.to_vec();
    if k.kind != 2 && k.empty == 0 && v.iter().any(Option::is_none) {
        // empty cells are zeros: the scale has room for them, and the line goes down to them
        let own = crate::office::xlsx::SparkEnd::Own;
        (lo, hi) = (if k.min == own { lo.min(0.0) } else { lo }, if k.max == own { hi.max(0.0) } else { hi });
        if k.kind == 0 {
            v.iter_mut().for_each(|n| *n = Some(n.unwrap_or(0.0)));
        }
    }
    let col = |v: Rgb| if light(c.back) > 0.18 { Color32::from_rgb(v[0], v[1], v[2]) } else { ink(Some(v), c.back, c.text) };
    // the stronger mark wins: the highest over the first, the first over what is below zero (as in Excel)
    let (first, last) = (v.iter().position(Option::is_some), v.iter().rposition(Option::is_some));
    let mark = |i: usize, n: f64| {
        let is = [n == most, n == least, Some(i) == first, Some(i) == last, n < 0.0, true];
        k.points.iter().zip(is).find_map(|(c, on)| c.filter(|_| on))
    };
    let place = |i: usize| (if k.back { v.len() - 1 - i } else { i }) as f32;
    if k.kind == 2 {
        (lo, hi) = (-1.0, 1.0);
    } else if k.kind == 1 && k.min == crate::office::xlsx::SparkEnd::Own {
        // the columns stand on zero when some of them go down
        hi = if lo < 0.0 { hi.max(0.0) } else { hi };
    }
    let y = |n: f64| match (((n - lo) / (hi - lo)) as f32).clamp(0.0, 1.0) {
        t if hi > lo => r.bottom() - t * r.height(),
        _ if k.kind == 0 => r.center().y,
        _ => r.top(),
    };
    let axis = || {
        if let Some(a) = k.axis.filter(|_| lo <= 0.0 && hi >= 0.0 && hi > lo) {
            p.hline(cell.x_range(), y(0.0), Stroke::new(1.0_f32.max(z), col(a)));
        }
    };
    if k.kind == 0 {
        let step = r.width() / (v.len().max(2) - 1) as f32;
        let at = |i: usize, n: f64| pos2(r.left() + step * place(i), y(n));
        let line = Stroke::new((k.wide * 1.4).max(0.8) * z, col(k.color));
        let mut run = Vec::new();
        for (i, n) in v.iter().enumerate() {
            match n {
                Some(n) => run.push(at(i, *n)),
                None if k.empty == 2 => {}
                None if run.len() > 1 => {
                    p.add(Shape::line(std::mem::take(&mut run), line));
                }
                None => run.clear(),
            }
        }
        if run.len() > 1 {
            p.add(Shape::line(run, line));
        }
        for (i, n) in v.iter().enumerate() {
            if let Some((n, m)) = n.and_then(|n| Some((n, mark(i, n)?))) {
                p.circle_filled(at(i, n), (1.4 + k.wide * 0.7) * z, col(m));
            }
        }
        return axis();
    }
    let step = r.width() / v.len().max(1) as f32;
    let base = lo.max(0.0).min(hi);
    for (i, n) in v.iter().enumerate() {
        let Some(n) = n.filter(|n| *n != 0.0 || k.kind == 1) else { continue };
        let to = if k.kind == 2 { n.signum() } else { n };
        let x = r.left() + step * place(i);
        let gap = (step * 0.14).min(3.0 * z);
        let (a, b) = (y(base), y(to));
        // the least number has no height: a thin line stands for it
        let b = if (a - b).abs() < 1.0 { a - if n < 0.0 { -1.0 } else { 1.0 } } else { b };
        p.rect_filled(Rect::from_two_pos(pos2(x + gap, a), pos2(x + step - gap, b)), 0.0, col(mark(i, n).unwrap_or(k.color)));
    }
    axis();
}

/// A bar of a rule behind the number.
fn bar(p: &egui::Painter, b: &crate::office::cond::Bar, r: Rect, c: &Colors, z: f32) {
    let r = Rect::from_min_max(r.min + Vec2::splat(1.5 * z), r.max - vec2(2.5 * z, 2.5 * z));
    if b.to <= b.from {
        return axis(p, b, r, c);
    }
    let (x0, x1) = (r.left() + r.width() * b.from.clamp(0.0, 1.0), r.left() + r.width() * b.to.clamp(0.0, 1.0));
    let own = Color32::from_rgb(b.color[0], b.color[1], b.color[2]);
    // on a dark paper a strong colour lies behind light letters
    let own = if light(c.back) > 0.18 { own } else { mix(c.back, own, 0.6) };
    let to = Rect::from_min_max(pos2(x0, r.top()), pos2(x1.max(x0 + 1.0), r.bottom()));
    if b.solid {
        p.rect_filled(to, 0.0, own);
    } else {
        // it fades away from the axis
        let (near, far) = (own, mix(own, c.back, 0.85));
        let (a, z) = if b.axis.is_some_and(|x| b.to <= x) { (far, near) } else { (near, far) };
        let mut m = egui::Mesh::default();
        for (at, col) in [(to.left_top(), a), (to.right_top(), z), (to.right_bottom(), z), (to.left_bottom(), a)] {
            m.colored_vertex(at, col);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        p.add(Shape::mesh(m));
    }
    if let Some(l) = b.border {
        p.rect_stroke(to, 0.0, Stroke::new(1.0_f32, border(Some(l), c.back, c.text)), StrokeKind::Inside);
    }
    axis(p, b, r, c);
}

/// The line between the bars above and below zero.
fn axis(p: &egui::Painter, b: &crate::office::cond::Bar, r: Rect, c: &Colors) {
    if let Some(x) = b.axis {
        p.extend(Shape::dashed_line(&[pos2(r.left() + r.width() * x, r.top() - 1.0), pos2(r.left() + r.width() * x, r.bottom() + 1.0)], Stroke::new(1.0_f32, c.text), 2.0, 2.0));
    }
}

/// An icon of a rule at the left edge of a cell.
fn icon(p: &egui::Painter, i: Icon, r: Rect, c: &Colors, z: f32) {
    let s = (FONT * 1.15 * z).min(r.height() - 2.0).min(r.width()).max(3.0);
    let m = pos2(r.left() + 2.0 * z + s / 2.0, r.center().y);
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let col = |v: Rgb| Color32::from_rgb(v[0], v[1], v[2]);
    // a place in the icon: −1…1 from its middle
    let at = |x: f32, y: f32| m + vec2(x, y) * s / 2.0;
    let poly = |v: &[(f32, f32)], f: Color32| {
        p.add(Shape::convex_polygon(v.iter().map(|(x, y)| at(*x, *y)).collect(), f, Stroke::NONE));
    };
    let sign = |k: u8, f: Color32, w: f32, big: f32| {
        let at = |x: f32, y: f32| at(x * big, y * big);
        let line = Stroke::new((s * w).max(1.2), f);
        match k {
            0 => {
                p.add(Shape::line(vec![at(-0.5, 0.05), at(-0.12, 0.42), at(0.52, -0.42)], line));
            }
            1 => {
                p.line_segment([at(0.0, -0.55), at(0.0, 0.15)], line);
                p.circle_filled(at(0.0, 0.48), s * w * 0.6, f);
            }
            _ => {
                p.line_segment([at(-0.4, -0.4), at(0.4, 0.4)], line);
                p.line_segment([at(-0.4, 0.4), at(0.4, -0.4)], line);
            }
        }
    };
    let gray = Color32::from_gray(if light(c.back) > 0.18 { 200 } else { 90 });
    let blue = Color32::from_rgb(66, 124, 180);
    match i {
        Icon::Arrow(turn, f) => {
            let (sin, cos) = turn.to_radians().sin_cos();
            let on = |v: &[(f32, f32)]| v.iter().map(|(x, y)| (x * cos - y * sin, x * sin + y * cos)).collect::<Vec<_>>();
            poly(&on(&[(-0.22, -0.2), (0.22, -0.2), (0.22, 0.9), (-0.22, 0.9)]), col(f));
            poly(&on(&[(0.0, -0.9), (0.8, 0.0), (0.45, 0.3), (0.0, -0.2)]), col(f));
            poly(&on(&[(0.0, -0.9), (0.0, -0.2), (-0.45, 0.3), (-0.8, 0.0)]), col(f));
        }
        Icon::Light(f) => {
            p.circle_filled(m, s * 0.45, col(f));
        }
        Icon::Lamp(f) => {
            p.rect_filled(Rect::from_center_size(m, Vec2::splat(s * 0.95)), s * 0.12, Color32::from_gray(if light(c.back) > 0.18 { 64 } else { 100 }));
            p.circle_filled(m, s * 0.34, col(f));
        }
        Icon::Flag(f) => {
            p.line_segment([at(-0.6, -0.85), at(-0.6, 0.9)], Stroke::new((s * 0.1).max(1.0), c.dim));
            poly(&[(-0.5, -0.8), (0.8, -0.3), (-0.5, 0.25)], col(f));
        }
        Icon::Triangle(f) => {
            poly(&[(0.0, -0.85), (0.95, 0.8), (-0.95, 0.8)], col(f));
        }
        Icon::Diamond(f) => poly(&[(0.0, -0.95), (0.95, 0.0), (0.0, 0.95), (-0.95, 0.0)], col(f)),
        Icon::Sign(k, f, round) => {
            if round {
                p.circle_filled(m, s * 0.47, col(f));
            }
            sign(k, if round { Color32::WHITE } else { col(f) }, if round { 0.11 } else { 0.18 }, if round { 1.0 } else { 1.6 });
        }
        Icon::Bars(n, of) => {
            for k in 0..of {
                let x = -0.9 + 1.8 * k as f32 / of as f32;
                let h = 1.6 * (k + 1) as f32 / of as f32;
                p.rect_filled(Rect::from_min_max(at(x, 0.8 - h), at(x + 1.5 / of as f32, 0.8)), 0.0, if k < n { blue } else { gray });
            }
        }
        Icon::Pie(empty) => {
            // so many quarters are white, from the top along the clock
            p.circle_filled(m, s * 0.45, Color32::from_gray(if light(c.back) > 0.18 { 90 } else { 200 }));
            for k in 0..empty.min(4) {
                let from = k as f32 * std::f32::consts::FRAC_PI_2;
                let mut v = vec![m];
                v.extend((0..=8).map(|i| {
                    let a = from + i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
                    m + vec2(a.sin(), -a.cos()) * s * 0.37
                }));
                p.add(Shape::convex_polygon(v, c.back, Stroke::NONE));
            }
        }
        Icon::Boxes(n) => {
            for k in 0..4u8 {
                let (x, y) = ([-0.8, 0.05, -0.8, 0.05][k as usize], [0.05, 0.05, -0.8, -0.8][k as usize]);
                p.rect_filled(Rect::from_min_max(at(x, y), at(x + 0.75, y + 0.75)), 0.0, if k < n { blue } else { gray });
            }
        }
        Icon::Star(n) => {
            let v: Vec<Pos2> = (0..10).map(|k| (k as f32 * std::f32::consts::PI / 5.0, if k % 2 == 0 { 0.95 } else { 0.4 })).map(|(a, d)| at(a.sin() * d, -a.cos() * d)).collect();
            let gold = Color32::from_rgb(234, 194, 130);
            for k in 0..10 {
                let on = n == 2 || n == 1 && k >= 5;
                p.add(Shape::convex_polygon(vec![m, v[k], v[(k + 1) % 10]], if on { gold } else { gray }, Stroke::NONE));
            }
        }
        Icon::Wedge(0) => poly(&[(-0.8, -0.5), (0.8, -0.5), (0.0, 0.6)], col([214, 85, 50])),
        Icon::Wedge(1) => poly(&[(-0.8, -0.18), (0.8, -0.18), (0.8, 0.18), (-0.8, 0.18)], col([234, 194, 130])),
        Icon::Wedge(_) => poly(&[(0.0, -0.6), (0.8, 0.5), (-0.8, 0.5)], col([104, 163, 144])),
    }
}

/// Paints the text of a cell; from where to where it goes.
#[allow(clippy::too_many_arguments)]
fn text(p: &egui::Painter, book: &Book, s: &crate::office::xlsx::Sheet, cell: &crate::office::xlsx::Cell, r: Rect, room: (&dyn Fn() -> f32, &dyn Fn() -> f32), l: &Locale, c: &Colors, z: f32, look: Option<&RuleLook>) -> Option<(f32, f32)> {
    let pad = PAD * z;
    let changed = look.map(|l| l.dxf.on(book.style(cell)));
    let st = changed.as_ref().unwrap_or_else(|| book.style(cell));
    let mut shown = book.shown(s, cell, l);
    if shown.text.is_empty() && !shown.bad {
        return None;
    }
    let on = st.fill.map_or(c.back, |f| fill(f, c.back));
    let color = ink(shown.color.or(st.color), on, c.text);
    let family = if st.bold { c.bold.clone() } else { FontFamily::Proportional };
    let mut f = TextFormat::simple(FontId::new((FONT * z * st.size * 2.0).round() / 2.0, family), color);
    f.italics = st.italic;
    if st.underline {
        f.underline = Stroke::new(1.0_f32, color);
    }
    if st.strike {
        f.strikethrough = Stroke::new(1.0_f32, color);
    }
    let mut indent = st.indent as f32 * 9.0 * z;
    if look.is_some_and(|l| l.icon.is_some()) && (st.side == Side::Left || st.side == Side::ByKind && !cell.is_number()) {
        indent += FONT * 1.3 * z;
    }
    let inner = (r.width() - 2.0 * pad - indent).max(1.0);
    let side = match st.side {
        Side::ByKind if cell.is_number() => Side::Right,
        Side::ByKind if cell.is_centered() => Side::Center,
        Side::ByKind => Side::Left,
        s => s,
    };
    if st.turn != 0 {
        turned(p, &shown.text, f, color, st, side, r, pad);
        return Some((r.left(), r.right()));
    }
    // the end of a very long text cannot be seen anyway
    let most = if st.wrap { 3000 } else { 400 };
    if shown.text.len() > most {
        shown.text = shown.text.chars().take(most).collect();
    }
    let wrap = st.wrap && !cell.is_number();
    if !wrap && shown.text.contains('\n') {
        shown.text = shown.text.replace('\n', " ");
    }
    let lay = |t: String, wrap: bool| {
        let mut j = LayoutJob::single_section(t, f.clone());
        if wrap {
            j.wrap.max_width = inner;
            j.halign = match side {
                Side::Center => egui::Align::Center,
                Side::Right => egui::Align::RIGHT,
                _ => egui::Align::LEFT,
            };
        }
        p.layout_job(j)
    };
    // laying out is the dearest part of a frame: whether a number fits is known from the widths of its signs
    let fits = |t: &str| {
        let w: f32 = p.fonts_mut(|x| t.chars().map(|c| x.glyph_width(&f.font_id, c)).sum());
        w <= r.width() - pad - 1.0
    };
    if shown.bad || (cell.is_number() && !fits(&shown.text)) {
        // a number is never cut: a part of it would be another number
        let short = book.shorter(cell, (inner / (7.7 * z * st.size)) as usize, l).filter(|t| !shown.bad && fits(t));
        shown.text = short.unwrap_or_else(|| "#".repeat((inner / (8.0 * z * st.size)).clamp(1.0, 200.0) as usize));
    }
    let galley = lay(shown.text, wrap);
    let size = galley.size();
    let y = match st.vertical {
        _ if size.y > r.height() && wrap => r.top() + 1.0,
        0 => r.top() + 1.0,
        1 => r.center().y - size.y / 2.0,
        _ => r.bottom() - size.y - 1.5,
    };
    let (x, left) = match side {
        Side::Center => (r.center().x, r.center().x - size.x / 2.0),
        Side::Right => (r.right() - pad - indent, r.right() - pad - indent - size.x),
        _ => (r.left() + pad + indent, r.left() + pad + indent),
    };
    let x = if wrap { x } else { left };
    let ink_rect = Rect::from_min_size(pos2(left, y), size);
    let mut edge = r;
    if !wrap && !cell.is_number() {
        if ink_rect.right() > r.right() {
            edge.max.x = room.1().max(r.right());
        }
        if ink_rect.left() < r.left() {
            edge.min.x = room.0().min(r.left());
        }
    }
    let pos = pos2(x, y);
    if edge.contains_rect(ink_rect) || size.x <= 1.0 {
        // every clipping is a drawing call of its own: only where the text is really too long
        p.galley(pos, galley, color);
    } else {
        p.with_clip_rect(edge.shrink2(vec2(1.0, 0.0))).galley(pos, galley, color);
    }
    Some((ink_rect.left().max(edge.left()), ink_rect.right().min(edge.right())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_can_be_read() {
        let (dark, white) = (Color32::from_rgb(25, 25, 25), Color32::WHITE);
        let text = Color32::from_rgb(230, 230, 230);
        assert_eq!(ink(Some([0, 0, 0]), dark, text), text);
        assert_eq!(ink(None, white, Color32::BLACK), Color32::BLACK);
        for c in [[255, 255, 0], [0, 0, 255], [31, 56, 100], [255, 255, 255], [127, 127, 127], [192, 0, 0]] {
            for back in [dark, white, fill([255, 242, 204], dark), fill([68, 114, 196], dark)] {
                assert!(contrast(ink(Some(c), back, text), back) >= 3.4, "{c:?} {back:?}");
            }
        }
        let paper = |c: Rgb| ink(Some(c), white, Color32::BLACK);
        for c in [[237, 125, 49], [157, 195, 230], [0, 0, 255], [255, 255, 255], [127, 127, 127], [192, 0, 0]] {
            assert_eq!(paper(c), Color32::from_rgb(c[0], c[1], c[2]));
        }
        let gold = paper([255, 255, 0]);
        assert!(contrast(gold, white) >= 2.4 && gold.r() > gold.g() && gold.b() < 60, "{gold:?}");
        assert_eq!(fill([255, 255, 255], dark), dark);
        assert!(light(fill([255, 242, 204], dark)) < 0.1);
        assert_eq!(fill([255, 242, 204], white), Color32::from_rgb(255, 242, 204));
    }

    #[test]
    fn grid_places() {
        let mut s = crate::office::xlsx::Sheet::default();
        s.size = (1000, 5);
        s.cols = vec![(1, 2, 0.0), (3, 90, 20.0)];
        s.tall = vec![(0, 30.0), (5, 0.0), (6, 0.0), (900, 60.0)];
        let g = Grid::new(&s);
        for r in [0, 1, 4, 7, 8, 899, 900, 901, 999] {
            assert_eq!(g.row_at(g.y(r)), r);
            assert_eq!(g.row_at(g.y(r + 1) - 0.5), r);
        }
        assert_eq!((g.y(1), g.y(7) - g.y(5)), (44.0, 0.0));
        for c in [0, 3, 4, 5, 9] {
            assert_eq!(g.col_at(g.x(c)), c);
        }
        assert_eq!(g.width(1), 0.0);
    }

    #[test]
    fn table_parts() {
        let mut t = Table::default();
        for i in 0..100 {
            let rows = if i == 10 { 20 } else { 1 };
            t.rows.push(crate::office::docx::Row { cells: vec![WordCell { cols: 1, rows, ..Default::default() }], head: false });
        }
        let c = chunks(&t);
        assert_eq!((c[0].clone(), c[1].clone(), c.last().unwrap().end), (0..30, 30..45, 100));
    }

    // ---- the view without a window: events are made here, nothing real is pressed

    struct Bench {
        ctx: egui::Context,
        time: f64,
        size: Vec2,
        c: Colors,
    }

    impl Bench {
        fn new() -> Self {
            let g = Color32::from_gray;
            let c = Colors { back: g(255), desk: g(225), text: g(20), dim: g(110), line: g(200), link: Color32::from_rgb(0, 95, 184), head: g(240), accent: Color32::from_rgb(0, 100, 190), bold: FontFamily::Proportional };
            Bench { ctx: egui::Context::default(), time: 0.0, size: vec2(900.0, 700.0), c }
        }

        fn frame(&mut self, events: Vec<egui::Event>, mut f: impl FnMut(&mut Ui, &Colors)) -> egui::FullOutput {
            self.time += 0.02;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.time), events, focused: true, ..Default::default() };
            let c = self.c.clone();
            let mut o = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| f(ui, &c));
            });
            // there is no graphics card here to take them
            o.textures_delta.clear();
            o
        }

        fn drag(&mut self, a: Pos2, b: Pos2, mut f: impl FnMut(&mut Ui, &Colors)) {
            let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [vec![egui::Event::PointerMoved(a)], vec![press(a, true)], vec![egui::Event::PointerMoved(b)], vec![], vec![press(b, false)], vec![]] {
                self.frame(e, &mut f);
            }
        }
    }

    fn copied(o: &egui::FullOutput) -> Option<String> {
        o.platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None })
    }

    fn rests(o: &egui::FullOutput) -> bool {
        o.viewport_output.values().all(|v| v.repaint_delay > std::time::Duration::from_secs(1))
    }

    fn para(text: &str, link: Option<u32>) -> Block {
        Block::Para(Para { pieces: vec![Piece::Text { text: text.into(), look: Look { size: 11.0, ..Default::default() }, link }], ..Default::default() })
    }

    fn doc(blocks: Vec<Block>) -> DocUi {
        let mut d = Doc { blocks, body_pt: 11.0, text_pt: 468.0, ..Default::default() };
        d.links = vec!["https://example.org/".into(), "#кінець".into()];
        d.anchors.insert("кінець".into(), d.blocks.len() - 1);
        DocUi::new(d, Arc::new(|_: &[u8], _: u32| None))
    }

    #[test]
    fn selecting_and_links() {
        let mut b = Bench::new();
        let mut many = vec![para("Перший рядок", None), para("Другий рядок", None), para("назовні", Some(0)), para("усередину", Some(1))];
        many.extend((0..500).map(|i| para(&format!("абзац {i}"), None)));
        let mut d = doc(many);
        for _ in 0..3 {
            b.frame(vec![], |ui, c| d.ui(ui, c));
        }
        let at = |d: &DocUi, i: usize, x: f32| pos2((900.0 - 820.0) / 2.0 + x, (d.tops[i] + 24.0 + 12.0) as f32);
        // from the first letter to the end of the second paragraph
        let (from, to) = (at(&d, 0, -5.0), at(&d, 1, 70.0));
        b.drag(from, to, |ui, c| d.ui(ui, c));
        assert!(DocUi::has_selection(&b.ctx));
        d.copy_selection();
        let o = b.frame(vec![], |ui, c| d.ui(ui, c));
        let got = copied(&o).unwrap();
        assert!(got.starts_with("Перший рядок\n") && got.contains("Другий"), "{got:?}");
        let p = at(&d, 2, 20.0);
        b.drag(p, p, |ui, c| d.ui(ui, c));
        assert_eq!(d.take_link().as_deref(), Some("https://example.org/"));
        let p = at(&d, 3, 20.0);
        b.drag(p, p, |ui, c| d.ui(ui, c));
        assert_eq!(d.take_link(), None);
        assert!(d.offset > 5000.0, "{}", d.offset);
    }

    /// Going up through heights that were only guessed must not make the text jump.
    #[test]
    fn steady_upwards() {
        let mut b = Bench::new();
        let blocks = (0..3000).map(|i| para(&"слово ".repeat(1 + i * 37 % 400), None)).collect();
        let mut d = doc(blocks);
        b.frame(vec![], |ui, c| d.ui(ui, c));
        d.scroll_by(100_000.0);
        for _ in 0..4 {
            b.frame(vec![], |ui, c| d.ui(ui, c));
        }
        for _ in 0..400 {
            let (i, _) = d.place(d.offset);
            let before = d.tops[i] - d.offset;
            d.scroll_by(-55.0);
            b.frame(vec![], |ui, c| d.ui(ui, c));
            // the correction of the offset comes with the next frame
            b.frame(vec![], |ui, c| d.ui(ui, c));
            let moved = d.tops[i] - d.offset - before;
            assert!((moved - 55.0).abs() < 1.5, "{moved}");
        }
        // a rested view asks for nothing
        for _ in 0..60 {
            b.frame(vec![], |ui, c| d.ui(ui, c));
        }
        assert!(rests(&b.frame(vec![], |ui, c| d.ui(ui, c))));
        // a new width and a new zoom keep the place
        let (i, _) = d.place(d.offset);
        b.size.x = 500.0;
        d.set_zoom(1.5);
        for _ in 0..5 {
            b.frame(vec![], |ui, c| d.ui(ui, c));
        }
        assert!(d.place(d.offset).0.abs_diff(i) <= 1);
        // to the ends and back
        for _ in 0..3 {
            d.scroll_by(f32::INFINITY);
            b.frame(vec![], |ui, c| d.ui(ui, c));
            b.frame(vec![], |ui, c| d.ui(ui, c));
        }
        assert_eq!(d.place(d.offset + 660.0).0, 2999);
        d.scroll_by(f32::NEG_INFINITY);
        b.frame(vec![], |ui, c| d.ui(ui, c));
        assert_eq!(d.offset, 0.0);
    }

    #[test]
    fn cells_are_chosen_and_copied() {
        let rows: String = (1..=500).map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"C{r}\" t=\"inlineStr\"><is><t>а&#9;{r}</t></is></c></row>")).collect();
        let sheet = format!("<worksheet><sheetData>{rows}</sheetData></worksheet>");
        let z = crate::office::ooxml::tests::pack(&[
            ("xl/workbook.xml", &b"<workbook><sheets><sheet name=\"One\" id=\"a\"/><sheet name=\"Two\" id=\"b\"/></sheets></workbook>"[..]),
            ("xl/_rels/workbook.xml.rels", &b"<Relationships><Relationship Id=\"a\" Type=\"x/worksheet\" Target=\"s.xml\"/></Relationships>"[..]),
            ("xl/s.xml", sheet.as_bytes()),
        ]);
        let mut v = BookUi::new(crate::office::xlsx::parse(&z).unwrap());
        let mut b = Bench::new();
        for _ in 0..3 {
            b.frame(vec![], |ui, c| v.ui(ui, c));
        }
        let top = LINE + HEAD;
        b.drag(pos2(60.0, top + 5.0), pos2(60.0 + 75.0 * 2.0, top + ROW + 5.0), |ui, c| v.ui(ui, c));
        assert_eq!(v.chosen[&0], ((0, 0), (1, 2)));
        let o = b.frame(vec![egui::Event::Copy], |ui, c| v.ui(ui, c));
        assert_eq!(copied(&o).unwrap(), "1\t\t\"а\t1\"\r\n2\t\t\"а\t2\"");
        // the keys bring the cell into view, also at another zoom
        v.set_zoom(2.0);
        b.frame(vec![], |ui, c| v.ui(ui, c));
        v.move_cell(400, 0);
        b.frame(vec![], |ui, c| v.ui(ui, c));
        let g = &v.grids[&0];
        assert_eq!(v.chosen[&0].1, (401, 2));
        assert!(g.y(402) <= (v.offset.y + v.view.y) as f64 + 1.0 && g.y(401) >= v.offset.y as f64);
        assert_eq!(v.sheets().map(|s| s.1).collect::<Vec<_>>(), ["One", "Two"]);
        v.set_sheet(1);
        b.frame(vec![], |ui, c| v.ui(ui, c));
        assert_eq!((v.sheet(), v.text()), (1, String::new()));
        for _ in 0..60 {
            b.frame(vec![], |ui, c| v.ui(ui, c));
        }
        assert!(rests(&b.frame(vec![], |ui, c| v.ui(ui, c))));
    }

    /// Sizes nobody expects: a pane of a few points, huge zoom, an empty document.
    #[test]
    fn strange_sizes() {
        let mut b = Bench::new();
        let mut table = Table { cols: vec![0.0, 9000.0, 1.0], lines: [Some(None); 6], ..Default::default() };
        for i in 0..40 {
            table.rows.push(crate::office::docx::Row { cells: vec![WordCell { col: 1, cols: 7, rows: 9 - i % 9, blocks: vec![para("дуже-довге/слово", None)], ..Default::default() }], head: false });
        }
        let pic = Piece::Pic { pic: Some(77), width: 0.0, height: 0.0, crop: [0.0; 4], what: Drawing::Picture, link: Some(99) };
        let long = "довгий текст без кінця ".repeat(20_000);
        let mut docs = vec![DocUi::new(Doc { body_pt: 11.0, text_pt: 468.0, ..Default::default() }, Arc::new(|_: &[u8], _: u32| None))];
        docs.push(doc(vec![Block::Table(table), Block::Para(Para { pieces: vec![pic], marker: Some("•".into()), right_tab: true, first: -900.0, ..Default::default() }), para(&long, None), para("\t", Some(7))]));
        for d in &mut docs {
            for (w, h, z) in [(900.0, 700.0, 1.0), (30.0, 20.0, 1.0), (1.0, 1.0, 4.0), (3000.0, 2000.0, 0.1), (900.0, 700.0, f32::NAN)] {
                b.size = vec2(w, h);
                d.set_zoom(z);
                for by in [0.0, 3000.0, f32::INFINITY, -100.0] {
                    d.scroll_by(by);
                    b.frame(vec![], |ui, c| d.ui(ui, c));
                }
            }
        }
        assert!(docs[1].text().len() >= long.len());
        assert!(docs[1].units.len() > 30);
    }

    /// Real files: `TEKA_OFFICE=<folder>;<folder> cargo test real_files -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_files() {
        let mut todo: Vec<std::path::PathBuf> = std::env::var("TEKA_OFFICE").unwrap().split(';').map(Into::into).collect();
        let mut n = 0;
        while let Some(p) = todo.pop() {
            if p.is_dir() {
                todo.extend(std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()));
                continue;
            }
            let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            if !["docx", "docm", "dotx", "dotm", "xlsx", "xlsm", "xltx", "xltm"].contains(&ext.as_str()) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else { continue };
            let mut b = Bench::new();
            if let Ok(d) = crate::office::docx::parse(&bytes) {
                n += 1;
                let mut d = DocUi::new(d, Arc::new(|_: &[u8], _: u32| None));
                for i in 0..60 {
                    b.size.x = 300.0 + (i / 15) as f32 * 300.0;
                    d.scroll_by(if i % 15 == 14 { f32::NEG_INFINITY } else { 400.0 });
                    b.frame(vec![], |ui, c| d.ui(ui, c));
                }
            } else if let Ok(d) = crate::office::xlsx::parse(&bytes) {
                n += 1;
                let mut d = BookUi::new(d);
                for s in 0..d.book().sheets.len() {
                    d.set_sheet(s);
                    for i in 0..16 {
                        d.set_zoom(0.5 + (i % 8) as f32 * 0.3);
                        b.frame(vec![], |ui, c| d.ui(ui, c));
                        d.move_cell(17, 1);
                    }
                }
            } else {
                println!("not read: {}", p.display());
            }
        }
        println!("{n} files");
    }
}
