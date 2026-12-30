//! What the viewer prints: a photo as it is shown, the pages of a PDF, slides, and the documents that Teka draws itself (`paper.rs`).
//! Everything is made page by page: a long document never lies in memory as a whole.

use std::path::PathBuf;

use eframe::egui::{self, pos2, Rect};
use windows_sys::Win32::Graphics::Gdi::*;

use crate::i18n::t;
use crate::paper::{Page, Sheet};
use crate::print::{Paper, Stop};

/// More dots than this nobody sees, and a printer of 1200 would want half a gigabyte for a page.
const DPI: i32 = 300;
/// No page has more dots: paper from a roll, fifteen metres of it, would want gigabytes.
const MOST: f64 = 40e6;
/// Points of egui across an ordinary sheet, for Markdown and Excel.
const WIDE: f32 = 780.0;

pub enum What {
    Photo { name: String, w: u32, h: u32, rgba: Vec<u8> },
    Pdf { path: PathBuf, slides: bool },
    Word(PathBuf),
    /// The number of the sheet that is shown; None — the one the file opens with.
    Excel(PathBuf, Option<usize>),
    Markdown(PathBuf, String),
}

impl What {
    /// The name for the queue of the printer.
    pub fn name(&self) -> String {
        match self {
            What::Photo { name, .. } => name.clone(),
            What::Pdf { path, .. } | What::Word(path) | What::Excel(path, _) | What::Markdown(path, _) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }
}

/// The document while it is being printed.
pub enum Source {
    Photo(Box<(u32, u32, Vec<u8>)>),
    Pages(crate::pdfview::Paged, bool),
    Word { doc: Box<crate::office::view::DocUi>, sheet: Option<Sheet>, next: Next },
    /// `chosen` — the sheet that is printed (None — all of them); `parts` — pages: the sheet, its width, the cells.
    Excel { book: Box<crate::office::view::BookUi>, chosen: Option<usize>, sheet: Option<Sheet>, parts: Vec<(usize, f32, [u32; 4])> },
    Markdown { text: String, pics: crate::mdpics::Pics, sheet: Option<Sheet>, next: Next },
}

/// Pages that follow from one another.
pub struct Next {
    /// Where the pages begin that are known by now.
    starts: Vec<f64>,
    /// These are all.
    over: bool,
}

impl Default for Next {
    fn default() -> Self {
        Next { starts: vec![0.0], over: false }
    }
}

fn bytes(path: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
    crate::archive::virtual_parts(path).map(|(arc, inner)| crate::archive::read_bytes(&arc, &inner)).transpose()
}

impl Source {
    pub fn open(what: What) -> Result<Source, String> {
        Ok(match what {
            What::Photo { w, h, rgba, .. } => Source::Photo(Box::new((w, h, rgba))),
            What::Pdf { path, slides } => {
                let src = match bytes(&path)? {
                    Some(b) => b.into(),
                    None => path.into(),
                };
                Source::Pages(crate::pdfview::Paged::open(src, slides).map_err(|e| crate::docview::pdf_fault(&e))?, slides)
            }
            What::Word(path) => match crate::office::for_print(path.clone(), bytes(&path)?, false)? {
                crate::office::Shown::Doc(doc) => Source::Word { doc, sheet: None, next: Next::default() },
                crate::office::Shown::Book(_) => return Err(t("Немає чого друкувати").into()),
            },
            What::Excel(path, index) => match crate::office::for_print(path.clone(), bytes(&path)?, true)? {
                crate::office::Shown::Book(book) => Source::Excel { chosen: Some(index.unwrap_or(book.sheet())), book, sheet: None, parts: Vec::new() },
                crate::office::Shown::Doc(_) => return Err(t("Немає чого друкувати").into()),
            },
            What::Markdown(path, text) => {
                let pics = if crate::archive::virtual_parts(&path).is_none() { crate::mdpics::Pics::beside(&path) } else { Default::default() };
                Source::Markdown { text, pics, sheet: None, next: Next::default() }
            }
        })
    }

    /// How many pages there are, when that is known beforehand.
    pub fn count(&self) -> Option<usize> {
        match self {
            Source::Photo(_) => Some(1),
            Source::Pages(p, _) => Some(p.len()),
            Source::Excel { parts, .. } => Some(parts.len()),
            Source::Word { next, .. } | Source::Markdown { next, .. } => next.over.then_some(next.starts.len()),
        }
    }

    /// The sheets of a workbook: their numbers and names, when there is something to choose from.
    pub fn sheets(&self) -> Vec<(usize, String)> {
        match self {
            // (hidden ones too if the file opens with one)
            Source::Excel { book, chosen, .. } => book.sheets().filter(|s| !s.2 || Some(s.0) == *chosen).map(|s| (s.0, s.1.to_string())).collect(),
            _ => Vec::new(),
        }
    }

    pub fn chosen(&self) -> Option<usize> {
        if let Source::Excel { chosen, .. } = self { *chosen } else { None }
    }

    /// Which sheet to print, None — all; before `lay`.
    pub fn choose(&mut self, n: Option<usize>) {
        if let Source::Excel { chosen, .. } = self {
            *chosen = n;
        }
    }

    /// A wide picture or wide pages.
    pub fn lies(&self) -> bool {
        match self {
            Source::Photo(p) => p.0 > p.1,
            Source::Pages(p, _) => p.size(0).x > p.size(0).y,
            _ => false,
        }
    }

    /// Lays the document out for this paper; the pages are counted anew.
    pub fn lay(&mut self, paper: &Paper) -> Result<(), Stop> {
        let px = dots(paper);
        let across = (paper.room.2 - paper.room.0) as f32 / paper.dpi.0 as f32;
        // (the same egui: the pictures of the document are its textures)
        let set = |sheet: &mut Option<Sheet>, wide: f32| match sheet {
            Some(s) => s.resize(px, wide),
            None => *sheet = Some(Sheet::new(px, wide)),
        };
        match self {
            Source::Photo(_) | Source::Pages(..) => {}
            Source::Word { doc, sheet, next } => {
                // the letters as big as in Word
                set(sheet, doc.true_width(across * 72.0));
                *next = Next::default();
            }
            Source::Markdown { text, sheet, next, .. } => {
                // a table of many columns: everything becomes smaller, down to a half
                let usual = WIDE * across / 7.3;
                set(sheet, crate::docview::table_room(text).clamp(usual, usual * 2.0));
                *next = Next::default();
            }
            Source::Excel { book, chosen, sheet, parts } => {
                let usual = WIDE * across / 7.3;
                let which: Vec<usize> = chosen.map_or_else(|| book.sheets().filter(|s| !s.2).map(|s| s.0).collect(), |n| vec![n]);
                parts.clear();
                for n in which {
                    // a wide sheet is made smaller, down to a half; what is still too wide goes on more pages
                    let Some(wide) = book.print_width(n).map(|w| w.clamp(usual, usual * 2.0)) else { continue };
                    set(sheet, wide);
                    let Some(s) = sheet.as_ref() else { continue };
                    let new = book.print_parts(n, s.size());
                    let all = parts.len() + new.as_ref().map_or_else(|n| *n, Vec::len);
                    let Some(new) = new.ok().filter(|_| all <= 20_000) else {
                        return Err(crate::tr!("Вийшло б {} сторінок: мабуть, далеко внизу чи праворуч аркуша є зайва клітинка", all).into());
                    };
                    parts.extend(new.into_iter().map(|p| (n, wide, p)));
                }
                if parts.is_empty() {
                    return Err(t("Порожній аркуш").to_string().into());
                }
            }
        }
        Ok(())
    }

    /// Makes the page `n`; `wanted` — print it (otherwise it is only counted), after `begin`. False — there is no such page.
    /// # Safety
    /// `dc` is the DC of the printer, and `begin` begins a page in it.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn page(&mut self, dc: HDC, paper: &Paper, whole: &Paper, turn: bool, n: usize, wanted: bool, begin: &mut dyn FnMut() -> Result<(), Stop>) -> Result<bool, Stop> {
        let (l, top, r, b) = paper.room;
        let room = (r - l, b - top);
        match self {
            Source::Photo(p) => {
                if n > 0 {
                    return Ok(false);
                }
                if !wanted {
                    return Ok(true);
                }
                let (w, h, rgba) = &**p;
                let up = if turn { turned(*w, *h, rgba, room) } else { None };
                let (w, h, rgba) = up.as_ref().map_or((*w, *h, rgba), |u| (u.0, u.1, &u.2));
                // a small picture is not blown up beyond 72 points to an inch
                let (dx, dy) = (paper.dpi.0 as f32, paper.dpi.1 as f32);
                // inches for a pixel
                let k = (room.0 as f32 / dx / w as f32).min(room.1 as f32 / dy / h as f32).min(1.0 / 72.0);
                let (pw, ph) = (((w as f32 * k * dx) as i32).max(1), ((h as f32 * k * dy) as i32).max(1));
                let small = |v: i32, dpi: i32| if dpi > DPI { (v as i64 * DPI as i64 / dpi as i64) as i32 } else { v }.max(1) as usize;
                let page = shrunk(w as usize, h as usize, rgba, (small(pw, paper.dpi.0), small(ph, paper.dpi.1)));
                begin()?;
                put(dc, &page, (l + (room.0 - pw) / 2, top + (room.1 - ph) / 2, pw, ph))
            }
            Source::Pages(doc, slides) => {
                if n >= doc.len() {
                    return Ok(false);
                }
                if !wanted {
                    return Ok(true);
                }
                // a page of a PDF has margins of its own, so it gets the whole sheet; it is made smaller, never bigger
                let paper = if *slides { paper } else { whole };
                let (l, top, r, b) = paper.room;
                let room = (r - l, b - top);
                let size = doc.size(n);
                // a page that lies among those that stand is turned, or all of them, if nobody has asked how the sheet is to be
                let lies = |s: egui::Vec2| s.x > s.y * 1.05;
                let turn = if turn { lies(size) != (room.0 > room.1) && (size.x - size.y).abs() > size.y * 0.05 } else { lies(size) != lies(doc.size(0)) };
                let (sx, sy) = if turn { (size.y, size.x) } else { (size.x, size.y) };
                let (dx, dy) = (paper.dpi.0 as f32, paper.dpi.1 as f32);
                // inches for a point
                let mut k = (room.0 as f32 / dx / sx).min(room.1 as f32 / dy / sy);
                if !*slides {
                    k = k.min(1.0 / 96.0);
                }
                let (pw, ph) = ((sx * k * dx).max(1.0) as i32, (sy * k * dy).max(1.0) as i32);
                let fine = (k * dx.min(dy).min(DPI as f32)).min((MOST as f32 / (size.x * size.y)).sqrt());
                let px = [((size.x * fine) as u32).clamp(1, 8000), ((size.y * fine) as u32).clamp(1, 8000)];
                let img = doc.draw(n, px).ok_or_else(|| crate::tr!("сторінку {} не вдалося намалювати", n + 1))?;
                let mut page = Page { w: img.size[0], h: img.size[1], rgb: img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect() };
                if turn {
                    page = quarter(page);
                }
                begin()?;
                put(dc, &page, (l + (room.0 - pw) / 2, top + (room.1 - ph) / 2, pw, ph))
            }
            Source::Word { doc, sheet, next } => {
                let Some(sheet) = sheet else { return Ok(false) };
                let c = crate::office::colors(false);
                flow(dc, paper, sheet, next, n, wanted, begin, &mut |ui, from| doc.printed(ui, from, &c))
            }
            Source::Markdown { text, pics, sheet, next } => {
                let Some(sheet) = sheet else { return Ok(false) };
                let _light = crate::theme::on_paper();
                flow(dc, paper, sheet, next, n, wanted, begin, &mut |ui, from| {
                    let r = ui.max_rect();
                    let all = Rect::from_min_max(pos2(r.left(), r.top() - from as f32), pos2(r.right(), r.top() - from as f32 + 1e6));
                    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(all).layout(egui::Layout::top_down(egui::Align::Min)));
                    crate::docview::markdown_ui(&mut u, text, pics);
                    (from + (u.min_rect().bottom() - r.top()) as f64, pics.waits())
                })
            }
            Source::Excel { book, sheet, parts, .. } => {
                let c = crate::office::colors(false);
                let (Some(sheet), Some((index, wide, part))) = (sheet.as_mut(), parts.get(n).copied()) else { return Ok(false) };
                if !wanted {
                    return Ok(true);
                }
                sheet.resize(dots(paper), wide);
                let (page, _) = sheet.page(false, true, &mut |ui| book.printed(ui, index, part, &c));
                begin()?;
                page.map_or(Ok(true), |p| put(dc, &p, (l, top, room.0, room.1)))
            }
        }
    }
}

/// A document without pages of its own: each page begins where the one before has ended. `add` draws from a height on and says how high
/// the whole is and whether something is still to come.
#[allow(clippy::too_many_arguments)]
unsafe fn flow(dc: HDC, paper: &Paper, sheet: &mut Sheet, next: &mut Next, n: usize, wanted: bool, begin: &mut dyn FnMut() -> Result<(), Stop>, add: &mut dyn FnMut(&mut egui::Ui, f64) -> (f64, bool)) -> Result<bool, Stop> {
    let mut one = |sheet: &mut Sheet, k: usize, wanted: bool, next: &mut Next| {
        let (from, mut end) = (next.starts[k], 0.0);
        let (page, used) = sheet.page(true, wanted, &mut |ui| {
            let (e, waits) = add(ui, from);
            end = e;
            waits
        });
        if k + 1 == next.starts.len() && !next.over {
            let to = from + used as f64;
            if to + 4.0 >= end { next.over = true } else { next.starts.push(to) }
        }
        page
    };
    // the pages before this one say where it begins
    while next.starts.len() <= n && !next.over {
        one(sheet, next.starts.len() - 1, false, next);
    }
    if n >= next.starts.len() {
        return Ok(false);
    }
    if !wanted && (next.over || n + 1 < next.starts.len()) {
        return Ok(true);
    }
    let (l, t, r, b) = paper.room;
    match one(sheet, n, wanted, next) {
        Some(p) => {
            begin()?;
            put(dc, &p, (l, t, r - l, b - t))
        }
        None => Ok(true),
    }
}

/// The room of a page in pixels of a picture.
fn dots(paper: &Paper) -> (usize, usize) {
    let (l, t, r, b) = paper.room;
    let inch = ((r - l) as f64 / paper.dpi.0 as f64, (b - t) as f64 / paper.dpi.1 as f64);
    // the same in both directions, also where the printer has more dots in one of them
    let fine = (paper.dpi.0.min(paper.dpi.1).min(DPI) as f64).min((MOST / (inch.0 * inch.1).max(0.01)).sqrt());
    (((inch.0 * fine) as usize).max(50), ((inch.1 * fine) as usize).max(50))
}

/// Stands a picture up or lays it down, as the sheet is; None — it is so already.
fn turned(w: u32, h: u32, rgba: &[u8], room: (i32, i32)) -> Option<(u32, u32, Vec<u8>)> {
    let square = w.abs_diff(h) * 20 < w.max(h);
    if square || (w > h) == (room.0 > room.1) {
        return None;
    }
    Some(crate::imaging::transform_crop(w, h, rgba, 1, false, false, None))
}

/// A quarter of a turn by the clock.
fn quarter(p: Page) -> Page {
    let mut rgb = vec![0u8; p.rgb.len()];
    for y in 0..p.h {
        for x in 0..p.w {
            let (a, b) = ((y * p.w + x) * 3, (x * p.h + (p.h - 1 - y)) * 3);
            rgb[b..b + 3].copy_from_slice(&p.rgb[a..a + 3]);
        }
    }
    Page { w: p.h, h: p.w, rgb }
}

/// On white, and no more pixels than the printer shows: each is the average of those it stands for.
fn shrunk(w: usize, h: usize, rgba: &[u8], (mw, mh): (usize, usize)) -> Page {
    let (tw, th) = (w.min(mw).max(1), h.min(mh).max(1));
    let mut rgb = Vec::with_capacity(tw * th * 3);
    for y in 0..th {
        let ys = y * h / th..((y + 1) * h / th).max(y * h / th + 1);
        for x in 0..tw {
            let xs = x * w / tw..((x + 1) * w / tw).max(x * w / tw + 1);
            let (mut sum, mut n) = ([0u64; 3], 0u64);
            for sy in ys.clone() {
                for p in rgba[(sy * w + xs.start) * 4..(sy * w + xs.end) * 4].chunks_exact(4) {
                    let a = p[3] as u64;
                    (0..3).for_each(|i| sum[i] += p[i] as u64 * a + 255 * (255 - a));
                    n += 255;
                }
            }
            rgb.extend(sum.map(|s| (s / n.max(1)) as u8));
        }
    }
    Page { w: tw, h: th, rgb }
}

/// The picture into its place (left, top, width, height) in dots.
unsafe fn put(dc: HDC, p: &Page, (x, y, w, h): (i32, i32, i32, i32)) -> Result<bool, Stop> {
    let line = (p.w * 3).next_multiple_of(4);
    let mut bits = vec![0u8; line * p.h];
    for (to, from) in bits.chunks_exact_mut(line).zip(p.rgb.chunks_exact(p.w * 3)) {
        for (t, f) in to.chunks_exact_mut(3).zip(from.chunks_exact(3)) {
            t.copy_from_slice(&[f[2], f[1], f[0]]);
        }
    }
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w as i32, biHeight: -(p.h as i32), biPlanes: 1, biBitCount: 24, ..std::mem::zeroed() };
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
    match StretchDIBits(dc, x, y, w, h, 0, 0, p.w as i32, p.h as i32, bits.as_ptr() as *const _, &bi, DIB_RGB_COLORS, SRCCOPY) {
        n if n > 0 => Ok(true),
        _ => Err(crate::errtext::os(31).into()),
    }
}

/// A text with the numbers of its lines, for `print::Table`.
pub fn plain(title: String, note: String, text: &str) -> crate::print::Table {
    let mut rows = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.replace('\t', "    ");
        let mut left = line.as_str();
        let mut no = (i + 1).to_string();
        loop {
            // a line of a megabyte goes on over many rows
            let at = left.char_indices().nth(1000).map_or(left.len(), |c| c.0);
            rows.push((false, vec![std::mem::take(&mut no), left[..at].trim_end().to_string()]));
            left = &left[at..];
            if left.is_empty() {
                break;
            }
        }
    }
    crate::print::Table { title, note, heads: vec![(String::new(), true), (String::new(), false)], rows, plain: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pages of printed files as pictures: `TEKA_PRINT_PAGES=<folder with .pdf> cargo test pages_of_pdf -- --ignored`.
    #[test]
    #[ignore]
    fn pages_of_pdf() {
        let dir = PathBuf::from(std::env::var_os("TEKA_PRINT_PAGES").unwrap());
        crate::pdfview::com();
        for f in std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "pdf")) {
            let p = crate::pdfview::Paged::open(f.clone().into(), false).ok().unwrap();
            println!("{} {} pages {:?}", f.file_name().unwrap().to_string_lossy(), p.len(), p.size(0));
            for n in 0..p.len().min(4) {
                let s = p.size(n);
                let i = p.draw(n, [(s.x * 0.8) as u32, (s.y * 0.8) as u32]).unwrap();
                let px: Vec<u8> = i.pixels.iter().flat_map(|c| c.to_array()).collect();
                crate::imaging::save_rgba(i.size[0] as u32, i.size[1] as u32, &px, &f.with_extension(format!("{n}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn odd_measures() {
        // twice as many dots across: the pixels of the picture are square all the same
        assert_eq!(dots(&Paper { dpi: (1200, 600), room: (0, 0, 9600, 6000) }), (2400, 3000));
        assert_eq!(dots(&Paper { dpi: (360, 180), room: (0, 0, 3600, 1800) }), (1800, 1800));
        // 44 inches from a roll, 15 metres long
        let (w, h) = dots(&Paper { dpi: (1200, 1200), room: (0, 0, 52_800, 708_000) });
        assert!(w * h <= MOST as usize && w > 1000 && (h as f64 / w as f64 - 13.4).abs() < 0.1, "{w}×{h}");
    }

    #[test]
    fn small_steps() {
        // 2×1: red and a transparent one; turned by the clock the left one is on top
        let p = Page { w: 2, h: 1, rgb: vec![9, 0, 0, 0, 7, 0] };
        let q = quarter(p);
        assert_eq!((q.w, q.h, q.rgb), (1, 2, vec![9, 0, 0, 0, 7, 0]));
        let p = shrunk(2, 2, &[0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0], (1, 1));
        assert_eq!(p.rgb, [191; 3], "transparent is white");
        assert_eq!(shrunk(2, 1, &[1, 2, 3, 255, 4, 5, 6, 255], (9, 9)).rgb, [1, 2, 3, 4, 5, 6]);
        assert_eq!(turned(4, 1, &[0; 16], (100, 200)).unwrap().0, 1);
        assert_eq!(turned(4, 1, &[0; 16], (200, 100)), None);
        let t = plain(String::new(), String::new(), &format!("\tab\n\n{}", "ж".repeat(2500)));
        assert_eq!(t.rows.iter().map(|r| r.1[0].as_str()).collect::<Vec<_>>(), ["1", "2", "3", "", ""]);
        assert_eq!(t.rows[0].1[1], "    ab");
    }

}
