//! Reading of Excel workbooks (.xlsx, .xlsm, .xltx) for a readable view. Cells are kept as small records (16 bytes)
//! and turned into text only when they are shown, so a sheet with millions of cells opens in a moment.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::office::numfmt::{general, Format, Locale, Shown};
use crate::office::ooxml::{local, rgb, Ev, Fault, Package, Rel, Tag, Xml, MAX_PART, MAX_TOTAL, MAX_XML};

/// Rows of one sheet; more is reported as `Sheet::cut`.
pub const MAX_ROWS: usize = 200_000;
/// Cells of a whole workbook.
const MAX_CELLS: usize = 6_000_000;
const MAX_SHEETS: usize = 500;
/// The last possible row and column of the format.
const LAST_ROW: u32 = 1_048_575;
const LAST_COL: u32 = 16_383;

pub type Rgb = [u8; 3];

#[derive(Default)]
pub struct Book {
    pub sheets: Vec<Sheet>,
    /// The sheet that was open when the file was saved.
    pub active: usize,
    texts: Texts,
    pub styles: Vec<CellStyle>,
    from_1904: bool,
}

/// Many short texts in one piece of memory.
#[derive(Default)]
struct Texts {
    all: String,
    ends: Vec<u32>,
}

impl Texts {
    fn add(&mut self, s: &str) -> Option<u32> {
        let end = u32::try_from(self.all.len() + s.len()).ok()?;
        self.all.push_str(s);
        self.ends.push(end);
        Some(self.ends.len() as u32 - 1)
    }

    fn get(&self, i: u32) -> &str {
        let i = i as usize;
        let from = i.checked_sub(1).and_then(|p| self.ends.get(p)).map_or(0, |e| *e as usize);
        self.ends.get(i).and_then(|e| self.all.get(from..*e as usize)).unwrap_or("")
    }
}

#[derive(Default)]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    /// A sheet that is only a chart.
    pub chart: bool,
    /// Not everything was read because of a limit.
    pub cut: bool,
    /// Rows with cells, by their numbers from zero.
    rows: Vec<RowAt>,
    cells: Vec<Cell>,
    texts: Texts,
    /// Width of a column in letters: (from, to, width; 0 — hidden).
    pub cols: Vec<(u32, u32, f32)>,
    pub usual_width: Option<f32>,
    /// Rows with a height of their own, in points (0 — hidden), sorted.
    pub tall: Vec<(u32, f32)>,
    /// Joined cells: first row, first column, last row, last column; sorted.
    pub joined: Vec<[u32; 4]>,
    /// So many rows and columns stay in place.
    pub frozen: (u32, u32),
    /// The number of rows and columns in use.
    pub size: (u32, u32),
    pub no_grid: bool,
}

#[derive(Clone, Copy)]
struct RowAt {
    row: u32,
    first: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub col: u16,
    style: u16,
    kind: Kind,
    /// Bits of a number, or the number of a text.
    v: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Empty,
    Number,
    /// In the table of texts of the workbook, or of the sheet.
    Shared,
    Own,
    Bool,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// Texts to the left, numbers to the right, true/false in the middle.
    #[default]
    ByKind,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct CellStyle {
    /// Shared: a hostile file repeats one long format 65 000 times.
    format: std::sync::Arc<Format>,
    /// Of the letters: 1.0 — as in the usual cells of the workbook.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Rgb>,
    pub fill: Option<Rgb>,
    /// Left, right, top, bottom: how thick and its colour (None — the one of letters).
    pub lines: [Option<(u8, Option<Rgb>)>; 4],
    pub side: Side,
    /// 0 — top, 1 — middle, 2 — bottom.
    pub vertical: u8,
    pub wrap: bool,
    pub indent: u8,
}

impl Default for CellStyle {
    fn default() -> Self {
        CellStyle { format: Default::default(), size: 1.0, bold: false, italic: false, underline: false, strike: false, color: None, fill: None, lines: [None; 4], side: Side::ByKind, vertical: 2, wrap: false, indent: 0 }
    }
}

impl Sheet {
    /// Cells of a row, from left to right.
    pub fn row(&self, row: u32) -> &[Cell] {
        let Ok(i) = self.rows.binary_search_by_key(&row, |r| r.row) else { return &[] };
        let to = self.rows.get(i + 1).map_or(self.cells.len(), |r| r.first as usize);
        self.cells.get(self.rows[i].first as usize..to).unwrap_or(&[])
    }

    pub fn cell(&self, row: u32, col: u32) -> Option<&Cell> {
        let r = self.row(row);
        r.binary_search_by_key(&col, |c| c.col as u32).ok().map(|i| &r[i])
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}

impl Cell {
    pub fn is_empty(&self) -> bool {
        self.kind == Kind::Empty
    }

    pub fn is_number(&self) -> bool {
        self.kind == Kind::Number
    }

    /// True/false and errors stand in the middle.
    pub fn is_centered(&self) -> bool {
        matches!(self.kind, Kind::Bool | Kind::Error)
    }
}

impl Book {
    pub fn style(&self, c: &Cell) -> &CellStyle {
        static USUAL: std::sync::OnceLock<CellStyle> = std::sync::OnceLock::new();
        self.styles.get(c.style as usize).unwrap_or_else(|| USUAL.get_or_init(CellStyle::default))
    }

    /// The text of a cell as it is without a format; empty for numbers.
    pub fn raw_text<'a>(&'a self, s: &'a Sheet, c: &Cell) -> &'a str {
        match c.kind {
            Kind::Shared => self.texts.get(c.v as u32),
            Kind::Own | Kind::Error => s.texts.get(c.v as u32),
            _ => "",
        }
    }

    /// What the cell shows.
    pub fn shown(&self, s: &Sheet, c: &Cell, l: &Locale) -> Shown {
        let f = &self.style(c).format;
        match c.kind {
            Kind::Empty => Shown::default(),
            Kind::Number => f.number(f64::from_bits(c.v), self.from_1904, l),
            Kind::Bool => Shown { text: l.truth[(c.v != 0) as usize].clone(), ..Default::default() },
            Kind::Error => Shown { text: self.raw_text(s, c).into(), ..Default::default() },
            Kind::Shared | Kind::Own => f.text(self.raw_text(s, c)),
        }
    }

    /// A number in the usual look with at most `room` signs, when it does not fit into its column; None — it has a
    /// format of its own and must not be changed.
    pub fn shorter(&self, c: &Cell, room: usize, l: &Locale) -> Option<String> {
        if c.kind != Kind::Number || !self.style(c).format.is_general() {
            return None;
        }
        let v = f64::from_bits(c.v);
        let full = general(v, l);
        if full.contains('E') {
            return None;
        }
        let whole = full.find(l.decimal)?;
        if whole > room {
            return None;
        }
        let places = room.saturating_sub(whole + 1);
        let s = Format::new(&if places == 0 { "0".into() } else { format!("0.{}", "#".repeat(places)) }).number(v, false, l).text;
        Some(s.trim_end_matches(l.decimal).to_owned())
    }

    /// The whole number of a cell for the line above the table: not rounded by its format.
    pub fn exact(&self, s: &Sheet, c: &Cell, l: &Locale) -> String {
        if c.kind == Kind::Number && !self.style(c).format.is_date() {
            return format!("{}", f64::from_bits(c.v)).replace('.', &l.decimal.to_string());
        }
        self.shown(s, c, l).text
    }

}

/// “A”, “Z”, “AA”…
pub fn col_name(mut c: u32) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (c % 26) as u8) as char);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.iter().rev().collect()
}

/// “B12” → row 11, column 1.
fn place(r: &[u8]) -> Option<(u32, u32)> {
    let (mut col, mut row, mut digits) = (0u32, 0u32, false);
    for c in r {
        match c {
            b'A'..=b'Z' if !digits => col = col.checked_mul(26)?.checked_add((c - b'A') as u32 + 1)?,
            b'a'..=b'z' if !digits => col = col.checked_mul(26)?.checked_add((c - b'a') as u32 + 1)?,
            b'0'..=b'9' => {
                digits = true;
                row = row.checked_mul(10)?.checked_add((c - b'0') as u32)?;
            }
            b'$' => {}
            _ => return None,
        }
    }
    let (row, col) = (row.checked_sub(1)?, col.checked_sub(1)?);
    (row <= LAST_ROW && col <= LAST_COL).then_some((row, col))
}

fn area(r: &[u8]) -> Option<[u32; 4]> {
    let i = r.iter().position(|c| *c == b':')?;
    let (a, b) = (place(&r[..i])?, place(&r[i + 1..])?);
    Some([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)])
}

pub fn parse(bytes: &[u8]) -> Result<Book, Fault> {
    let mut pack = Package::open(bytes)?;
    let main = pack.main_part("xl/workbook.xml");
    let Some((wb, _)) = pack.xml(&main, MAX_XML).filter(|_| !main.ends_with(".bin")) else {
        return Err(if pack.has("xl/workbook.bin") || !pack.has("[Content_Types].xml") || pack.has("word/document.xml") { Fault::NotThis } else { Fault::Damaged });
    };
    let rels = pack.rels(&main);
    let part = |kind: &str| rels.values().find(|r: &&Rel| !r.external && r.kind == kind).map(|r| r.target.clone());

    let mut book = Book::default();
    let mut parts = Vec::new();
    let mut root = "";
    let mut x = Xml::new(&wb);
    while let Some(ev) = x.next() {
        let Ev::Open(t) = ev else { continue };
        if root.is_empty() {
            root = t.name;
        }
        match t.name {
            "workbookPr" => book.from_1904 = t.flag("date1904").unwrap_or(false),
            "workbookView" => book.active = t.num("activeTab").unwrap_or(0.0).clamp(0.0, 1e6) as usize,
            "sheet" if parts.len() < MAX_SHEETS => {
                // “id” with a prefix is the relation, “sheetId” is another attribute
                let to = t.get("id").and_then(|id| rels.get(id.as_ref())).filter(|r| !r.external);
                book.sheets.push(Sheet {
                    name: t.get("name").unwrap_or_default().chars().take(200).collect(),
                    hidden: !matches!(t.raw("state"), None | Some(b"visible")),
                    chart: to.is_some_and(|r| r.kind != "worksheet"),
                    ..Default::default()
                });
                parts.push(to.map(|r| r.target.clone()));
            }
            _ => {}
        }
    }
    if root != "workbook" {
        return Err(if root == "document" || root == "presentation" { Fault::NotThis } else { Fault::Damaged });
    }
    if book.sheets.is_empty() {
        return Err(Fault::Damaged);
    }
    let theme = part("theme").and_then(|n| pack.xml(&n, MAX_XML)).map(|(b, _)| read_theme(&b)).unwrap_or_default();
    if let Some((b, _)) = part("styles").and_then(|n| pack.xml(&n, MAX_XML)) {
        book.styles = read_styles(&b, &theme);
    }
    let mut texts_cut = false;
    if let Some((b, cut)) = part("sharedStrings").and_then(|n| pack.xml(&n, MAX_PART)) {
        texts_cut = cut;
        book.texts = read_texts(&b);
    }
    let left = AtomicUsize::new(MAX_CELLS);
    // sheets are independent: big workbooks are read by several threads, each with its own look at the archive;
    // the first sheet waits for nothing
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4).min(parts.len());
    let next = AtomicUsize::new(0);
    let room = AtomicUsize::new(MAX_TOTAL);
    let (parts, styles) = (&parts, &book.styles);
    let mut read: Vec<(usize, Sheet)> = Vec::new();
    std::thread::scope(|sc| {
        let work = || {
            let mut out = Vec::new();
            let Ok(mut pack) = Package::open(bytes) else { return out };
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(p) = parts.get(i) else { return out };
                let Some((b, cut)) = p.as_deref().and_then(|p| pack.xml(p, MAX_PART.min(room.load(Ordering::Relaxed)))) else {
                    // no room left for it: said so, not shown as an empty sheet
                    if p.as_deref().is_some_and(|p| pack.has(p)) {
                        out.push((i, Sheet { cut: true, ..Default::default() }));
                    }
                    continue;
                };
                room.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| Some(r.saturating_sub(b.len()))).ok();
                let mut s = read_sheet(&b, styles, &left);
                s.cut |= cut;
                out.push((i, s));
            }
        };
        let more: Vec<_> = (1..threads).map(|_| sc.spawn(work)).collect();
        read = work();
        for t in more {
            read.extend(t.join().unwrap_or_default());
        }
    });
    for (i, s) in read {
        let old = std::mem::replace(&mut book.sheets[i], s);
        let new = &mut book.sheets[i];
        (new.name, new.hidden, new.chart) = (old.name, old.hidden, old.chart);
        new.cut |= texts_cut;
    }
    if book.sheets.get(book.active).map_or(true, |s| s.hidden) {
        book.active = book.sheets.iter().position(|s| !s.hidden).unwrap_or(0);
    }
    Ok(book)
}

/// Texts of one element: parts with different looks one after another, without the reading aid of Japanese (rPh).
fn rich(x: &mut Xml, out: &mut String) {
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        if let Ev::Open(t) = ev {
            match t.name {
                "t" => {
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        if let Ev::Text(t) = ev {
                            out.push_str(&t);
                        }
                    }
                }
                "rPh" | "rPr" | "phoneticPr" => x.skip(),
                _ => {}
            }
        }
    }
    unescape(out);
}

/// Signs XML cannot hold are written as “_x000D_”.
fn unescape(s: &mut String) {
    if !s.contains("_x") {
        return;
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let c = tail.get(2..6).filter(|_| tail.as_bytes().get(6) == Some(&b'_')).and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32);
        match c {
            Some(c) => {
                if c != '\r' {
                    out.push(c);
                }
                rest = &tail[7..];
            }
            None => {
                out.push_str("_x");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    *s = out;
}

fn read_texts(b: &[u8]) -> Texts {
    let mut t = Texts::default();
    t.all.reserve(b.len() / 2);
    let mut x = Xml::new(b);
    let mut buf = String::new();
    while let Some(ev) = x.next() {
        if matches!(&ev, Ev::Open(e) if e.name == "si") {
            buf.clear();
            rich(&mut x, &mut buf);
            if t.add(&buf).is_none() {
                break;
            }
        }
    }
    t
}

// ---------------------------------------------------------------- a sheet

fn read_sheet(b: &[u8], styles: &[CellStyle], left: &AtomicUsize) -> Sheet {
    let mut s = Sheet::default();
    let mut x = Xml::new(b);
    let mut next_row = 0u32;
    let mut seen = 0u32;
    while let Some(ev) = x.next() {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "sheetFormatPr" => s.usual_width = t.num("defaultColWidth").map(|v| v.clamp(0.0, 255.0) as f32),
            "sheetView" => s.no_grid = t.flag("showGridLines") == Some(false),
            "pane" if matches!(t.raw("state"), Some(b"frozen" | b"frozenSplit")) => {
                let n = |k: &str, max: u32| t.num(k).unwrap_or(0.0).clamp(0.0, max as f64) as u32;
                s.frozen = (n("ySplit", LAST_ROW), n("xSplit", LAST_COL));
            }
            "col" => {
                let (Some(a), Some(b)) = (t.num("min"), t.num("max")) else { continue };
                let w = if t.flag("hidden") == Some(true) { Some(0.0) } else { t.num("width").map(|w| w.clamp(0.0, 255.0) as f32) };
                if let Some(w) = w.filter(|_| s.cols.len() < 20_000) {
                    s.cols.push(((a.max(1.0) as u32 - 1).min(LAST_COL), (b.max(1.0) as u32 - 1).min(LAST_COL), w));
                }
            }
            "row" => {
                seen += 1;
                let mut own = None;
                let mut hidden = false;
                let mut row = next_row;
                for (n, v) in t.attrs() {
                    match local(n) {
                        b"r" => row = number(v).filter(|r| *r >= 1.0).map_or(row, |r| (r as u32 - 1).min(LAST_ROW)),
                        b"ht" => own = number(v),
                        b"hidden" => hidden = v == b"1" || v == b"true",
                        _ => {}
                    }
                }
                next_row = (row + 1).min(LAST_ROW);
                // rows go downwards; others would break the search
                if s.rows.last().is_some_and(|r| r.row >= row) {
                    x.skip();
                    continue;
                }
                if s.rows.len() >= MAX_ROWS || seen > LAST_ROW + 1 || left.load(Ordering::Relaxed) == 0 {
                    s.cut = true;
                    // what comes after the cells (joined cells) is still wanted
                    x.jump_past(b"</sheetData>");
                    continue;
                }
                let first = s.cells.len();
                let lines = read_row(&mut x, &mut s, row, styles);
                left.try_update(Ordering::Relaxed, Ordering::Relaxed, |l| Some(l.saturating_sub(s.cells.len() - first))).ok();
                let height = if hidden { Some(0.0) } else { own.map(|h| h.clamp(0.0, 409.0) as f32).or((lines > 1).then_some(lines.min(20) as f32 * 15.0)) };
                // the usual height needs no record
                if let Some(h) = height.filter(|h| (*h - 15.0).abs() > 1.5) {
                    s.tall.push((row, h));
                }
                if s.cells.len() > first {
                    s.rows.push(RowAt { row, first: first as u32 });
                    s.size.0 = s.size.0.max(row + 1);
                }
            }
            "mergeCell" => {
                if let Some(a) = t.raw("ref").and_then(area).filter(|_| s.joined.len() < 200_000) {
                    s.joined.push(a);
                }
            }
            // rules, checks, links, drawings: not shown
            "conditionalFormatting" | "dataValidations" | "extLst" => x.skip(),
            _ => {}
        }
    }
    s.joined.sort_unstable();
    for j in &s.joined {
        s.size.1 = s.size.1.max(j[3] + 1);
        s.size.0 = s.size.0.max(j[2] + 1);
    }
    s.cells.shrink_to_fit();
    s
}

fn number(v: &[u8]) -> Option<f64> {
    // most numbers of a table are short whole ones
    let t = v.trim_ascii();
    if !t.is_empty() && t.len() <= 15 && t.iter().all(u8::is_ascii_digit) {
        return Some(t.iter().fold(0u64, |a, c| a * 10 + (c - b'0') as u64) as f64);
    }
    std::str::from_utf8(t).ok()?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Cells of a row; the greatest number of lines in a wrapped cell.
fn read_row(x: &mut Xml, s: &mut Sheet, row: u32, styles: &[CellStyle]) -> usize {
    let mut lines = 1;
    let mut next = 0u32;
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        if t.name != "c" {
            continue;
        }
        let (mut col, mut style, mut kind) = (next, 0u16, &b"n"[..]);
        for (n, v) in t.attrs() {
            match n {
                b"r" => col = place(v).filter(|p| p.0 == row).map_or(col, |p| p.1),
                b"s" => style = number(v).map_or(0, |v| v as u16),
                b"t" => kind = v,
                _ => {}
            }
        }
        let c = read_cell(x, s, kind);
        if col > LAST_COL || (next > 0 && col < next) {
            continue;
        }
        next = col + 1;
        let st = styles.get(style as usize);
        let (kind, v) = c.unwrap_or((Kind::Empty, 0));
        // an empty cell is worth a record only when it is painted
        if kind == Kind::Empty && st.map_or(true, |s| s.fill.is_none() && s.lines.iter().all(Option::is_none)) {
            continue;
        }
        if kind == Kind::Own && st.is_some_and(|s| s.wrap) {
            lines = lines.max(s.texts.get(v as u32).lines().count());
        }
        s.size.1 = s.size.1.max(col + 1);
        s.cells.push(Cell { col: col as u16, style, kind, v });
    }
    lines
}

fn read_cell(x: &mut Xml, s: &mut Sheet, kind: &[u8]) -> Option<(Kind, u64)> {
    let mut got = None;
    let mut formula = None;
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "v" => {
                let d = x.depth();
                let mut text = Cow::Borrowed("");
                while let Some(ev) = x.inside(d) {
                    if let Ev::Text(t) = ev {
                        text = if text.is_empty() { t } else { Cow::Owned(text.into_owned() + t.as_ref()) };
                    }
                }
                let own = |s: &mut Sheet, k: Kind, text: &str| s.texts.add(text).map(|i| (k, i as u64));
                got = match kind {
                    b"s" => number(text.as_bytes()).map(|v| (Kind::Shared, v as u64)),
                    b"b" => Some((Kind::Bool, (text.trim() == "1" || text.trim() == "true") as u64)),
                    b"e" => own(s, Kind::Error, &text),
                    b"str" | b"d" | b"inlineStr" => {
                        let mut t = text.into_owned();
                        unescape(&mut t);
                        own(s, Kind::Own, &t)
                    }
                    _ => match number(text.as_bytes()) {
                        Some(v) => Some((Kind::Number, v.to_bits())),
                        None if text.trim().is_empty() => None,
                        None => own(s, Kind::Own, &text),
                    },
                };
            }
            "is" => {
                let mut text = String::new();
                rich(x, &mut text);
                got = s.texts.add(&text).map(|i| (Kind::Own, i as u64));
            }
            "f" => formula = Some(x.text()),
            _ => x.skip(),
        }
    }
    // a file written by a script has formulas without results: better the formula than an empty cell
    match (got, formula) {
        (None, Some(f)) if !f.is_empty() => s.texts.add(&format!("={f}")).map(|i| (Kind::Own, i as u64)),
        (g, _) => g,
    }
}

// ---------------------------------------------------------------- looks

/// Colours of the theme in the order the cells count them.
fn read_theme(b: &[u8]) -> Vec<Rgb> {
    let mut found = Vec::new();
    let mut x = Xml::new(b);
    while let Some(ev) = x.next() {
        if !matches!(&ev, Ev::Open(t) if t.name == "clrScheme") {
            continue;
        }
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            if let Ev::Open(t) = ev {
                match t.name {
                    "sysClr" => found.push(t.raw("lastClr").and_then(rgb).unwrap_or(if t.raw("val") == Some(b"window") { [255; 3] } else { [0; 3] })),
                    "srgbClr" => found.push(t.raw("val").and_then(rgb).unwrap_or_default()),
                    _ => {}
                }
            }
        }
        break;
    }
    // written: dark 1, light 1, dark 2, light 2; counted: light first
    if found.len() >= 4 {
        found.swap(0, 1);
        found.swap(2, 3);
    }
    found
}

/// The palette of the old Excel, still used by its number.
const OLD: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000, 0x008000, 0x000080, 0x808000, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366, 0xFFFFCC, 0xCCFFFF,
    0x660066, 0xFF8080, 0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF, 0xFFFF00, 0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF, 0xCCFFFF, 0xCCFFCC, 0xFFFF99, 0x99CCFF, 0xFF99CC, 0xCC99FF, 0xFFCC99,
    0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00, 0xFF9900, 0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366, 0x333399, 0x333333,
];

fn color(t: &Tag, theme: &[Rgb], own: &[Rgb]) -> Option<Rgb> {
    if t.flag("auto") == Some(true) {
        return None;
    }
    let base = if let Some(c) = t.raw("rgb").and_then(rgb) {
        c
    } else if let Some(i) = t.num("theme") {
        *theme.get(i as usize)?
    } else {
        let i = t.num("indexed")? as usize;
        // 0–7 repeat 8–15; 64 and 65 are the colours of the system
        let i = if i < 8 { i } else { i - 8 };
        own.get(i).copied().or_else(|| OLD.get(i).map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]))?
    };
    Some(tint(base, t.num("tint").unwrap_or(0.0).clamp(-1.0, 1.0) as f32))
}

/// Lighter (above zero) or darker; the hue stays.
fn tint(c: Rgb, by: f32) -> Rgb {
    if by == 0.0 {
        return c;
    }
    let f = c.map(|v| v as f32 / 255.0);
    let (max, min) = (f[0].max(f[1]).max(f[2]), f[0].min(f[1]).min(f[2]));
    let l = (max + min) / 2.0;
    let new = if by < 0.0 { l * (1.0 + by) } else { l + (1.0 - l) * by };
    // in the HSL cone every channel lies at a fixed place between the edges for its lightness
    let room = |l: f32| 1.0 - (2.0 * l - 1.0).abs();
    let k = if room(l) > 0.001 { room(new) / room(l) } else { 0.0 };
    f.map(|v| ((new + (v - l) * k).clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn read_styles(b: &[u8], theme: &[Rgb]) -> Vec<CellStyle> {
    let mut formats: Vec<(u32, std::sync::Arc<Format>)> = Vec::new();
    let mut fonts: Vec<CellStyle> = Vec::new();
    let mut usual = 0.0_f32;
    let mut fills: Vec<Option<Rgb>> = Vec::new();
    let mut borders: Vec<[Option<(u8, Option<Rgb>)>; 4]> = Vec::new();
    let mut out = Vec::new();
    // an own palette stands at the end of the part, but colours are needed before
    let mut own = Vec::new();
    let mut x = Xml::new(b);
    while let Some(ev) = x.next() {
        if matches!(&ev, Ev::Open(t) if t.name == "indexedColors") {
            let d = x.depth();
            while let Some(ev) = x.inside(d) {
                if let Ev::Open(t) = ev {
                    own.push(t.raw("rgb").and_then(rgb).unwrap_or_default());
                }
            }
            // the first eight are written twice
            own.drain(..8.min(own.len()));
        }
    }
    let mut x = Xml::new(b);
    while let Some(ev) = x.next() {
        let Ev::Open(t) = ev else { continue };
        let d = x.depth();
        match t.name {
            "numFmts" => {
                while let Some(ev) = x.inside(d) {
                    if let Ev::Open(t) = ev {
                        if let (Some(id), Some(code)) = (t.num("numFmtId"), t.get("formatCode")) {
                            if formats.len() < 20_000 {
                                formats.push((id as u32, std::sync::Arc::new(Format::new(&code))));
                            }
                        }
                    }
                }
                formats.sort_by_key(|f| f.0);
            }
            "fonts" => {
                while let Some(ev) = x.inside(d) {
                    if !matches!(&ev, Ev::Open(t) if t.name == "font") {
                        continue;
                    }
                    let mut f = CellStyle::default();
                    let mut size = 0.0;
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        let on = t.flag("val").unwrap_or(true);
                        match t.name {
                            "b" => f.bold = on,
                            "sz" => size = t.num("val").unwrap_or(0.0) as f32,
                            "i" => f.italic = on,
                            "u" => f.underline = on,
                            "strike" => f.strike = on,
                            // the text colour of the system (theme 1) is ours
                            "color" if t.num("theme") != Some(1.0) || t.raw("tint").is_some() => f.color = color(&t, theme, &own),
                            _ => {}
                        }
                    }
                    // the first font is the one of usual cells
                    if usual <= 0.0 {
                        usual = if size > 0.0 { size } else { 11.0 };
                    }
                    f.size = if size > 0.0 { (size / usual).clamp(0.6, 4.0) } else { 1.0 };
                    fonts.push(f);
                }
            }
            "fills" => {
                while let Some(ev) = x.inside(d) {
                    if !matches!(&ev, Ev::Open(t) if t.name == "fill") {
                        continue;
                    }
                    let (mut solid, mut fill) = (false, None);
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        match t.name {
                            "patternFill" => solid = !matches!(t.raw("patternType"), None | Some(b"none" | b"gray125")),
                            "fgColor" if solid => fill = color(&t, theme, &own),
                            // a gradient: its first colour
                            "gradientFill" => solid = true,
                            "color" if solid && fill.is_none() => fill = color(&t, theme, &own),
                            _ => {}
                        }
                    }
                    fills.push(fill);
                }
            }
            "borders" => {
                while let Some(ev) = x.inside(d) {
                    if !matches!(&ev, Ev::Open(t) if t.name == "border") {
                        continue;
                    }
                    let (mut b, mut at) = ([None; 4], None);
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        if t.name == "color" {
                            if let Some(Some((_, c))) = at.map(|i: usize| &mut b[i]) {
                                *c = color(&t, theme, &own);
                            }
                            continue;
                        }
                        at = match t.name {
                            "left" | "start" => Some(0),
                            "right" | "end" => Some(1),
                            "top" => Some(2),
                            "bottom" => Some(3),
                            _ => None,
                        };
                        if let Some(i) = at {
                            b[i] = match t.raw("style") {
                                None | Some(b"none") => None,
                                Some(b"thick" | b"double") => Some((3, None)),
                                Some(s) if s.starts_with(b"medium") => Some((2, None)),
                                _ => Some((1, None)),
                            };
                        }
                    }
                    borders.push(b);
                }
            }
            "cellXfs" => {
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(t) = ev else { continue };
                    let n = |k: &str| t.num(k).unwrap_or(0.0).clamp(0.0, 1e6) as usize;
                    match t.name {
                        "xf" if out.len() < 65_535 => {
                            let mut s = fonts.get(n("fontId")).cloned().unwrap_or_default();
                            let id = n("numFmtId") as u32;
                            s.format = match formats.binary_search_by_key(&id, |f| f.0) {
                                Ok(i) => formats[i].1.clone(),
                                Err(_) => Format::builtin(id).into(),
                            };
                            s.fill = fills.get(n("fillId")).copied().flatten();
                            s.lines = borders.get(n("borderId")).copied().unwrap_or_default();
                            s.vertical = 2;
                            out.push(s);
                        }
                        "alignment" => {
                            let Some(s) = out.last_mut() else { continue };
                            s.side = match t.raw("horizontal") {
                                Some(b"left" | b"justify" | b"fill" | b"distributed") => Side::Left,
                                Some(b"center" | b"centerContinuous") => Side::Center,
                                Some(b"right") => Side::Right,
                                _ => Side::ByKind,
                            };
                            s.vertical = match t.raw("vertical") {
                                Some(b"top") => 0,
                                Some(b"center" | b"justify" | b"distributed") => 1,
                                _ => 2,
                            };
                            s.wrap = t.flag("wrapText").unwrap_or(false);
                            s.indent = n("indent").min(50) as u8;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::office::ooxml::tests::pack;

    fn build(sheet: &str, more: &[(&str, &str)]) -> Vec<u8> {
        let mut parts = vec![
            ("[Content_Types].xml", "<Types/>"),
            ("xl/workbook.xml", r#"<workbook xmlns:r="x"><workbookPr/><sheets><sheet name="Дані &amp; звіт" sheetId="7" r:id="a"/><sheet name="Сховано" sheetId="1" state="hidden" r:id="b"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="a" Type="x/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="b" Type="x/worksheet" Target="/xl/worksheets/sheet2.xml"/><Relationship Id="c" Type="x/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="d" Type="x/styles" Target="styles.xml"/><Relationship Id="e" Type="x/theme" Target="theme/theme1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", sheet),
            ("xl/worksheets/sheet2.xml", "<worksheet><sheetData/></worksheet>"),
        ];
        parts.extend(more);
        let parts: Vec<_> = parts.iter().map(|(n, b)| (*n, b.as_bytes())).collect();
        pack(&parts)
    }

    fn at(b: &Book, r: u32, c: u32) -> String {
        let s = &b.sheets[0];
        s.cell(r, c).map(|c| b.shown(s, c, &Locale::default()).text).unwrap_or_default()
    }

    const STYLES: &str = r##"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;грн&quot;"/><numFmt numFmtId="165" formatCode="dd/mm/yyyy"/></numFmts>
        <fonts><font><color theme="1"/></font><font><b/><i val="0"/><color rgb="FFFF0000"/></font></fonts>
        <fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor theme="4" tint="0.5"/></patternFill></fill></fills>
        <borders><border><left/><right/></border><border><left style="thin"><color rgb="FF00FF00"/></left><right/><top/><bottom style="medium"><color auto="1"/></bottom></border></borders>
        <cellXfs><xf/><xf numFmtId="164" fontId="1" fillId="2" borderId="1"><alignment horizontal="center" wrapText="1"/></xf><xf numFmtId="165"/><xf numFmtId="10"/></cellXfs></styleSheet>"##;

    #[test]
    fn cells() {
        let sheet = r#"<x:worksheet><x:sheetViews><x:sheetView showGridLines="0"><x:pane ySplit="1" state="frozen"/></x:sheetView></x:sheetViews><x:cols><x:col min="2" max="3" width="20.5"/><x:col min="4" max="4" hidden="1"/></x:cols><x:sheetData>
            <x:row r="1" ht="40"><x:c r="A1" t="s"><x:v>1</x:v></x:c><x:c r="C1" t="inlineStr"><x:is><x:r><x:t>в </x:t></x:r><x:r><x:t>рядку</x:t></x:r></x:is></x:c><x:c t="b"><x:v>1</x:v></x:c></x:row>
            <x:row r="3" hidden="1"><x:c r="A3" s="1"><x:f>B1*2</x:f><x:v>1234.5</x:v></x:c><x:c r="B3" s="2"><x:v>45285</x:v></x:c><x:c r="C3" s="3"><x:v>0.125</x:v></x:c><x:c r="D3" t="e"><x:v>#DIV/0!</x:v></x:c><x:c r="E3"><x:f>SUM(A1:A2)</x:f></x:c><x:c r="F3" s="1"/><x:c r="G3" s="2"/><x:c r="H3" t="str"><x:f>x</x:f><x:v>так</x:v></x:c></x:row>
            </x:sheetData><x:mergeCells><x:mergeCell ref="A5:C6"/></x:mergeCells></x:worksheet>"#;
        let texts = "<sst><si><t>нуль</t></si><si><r><t xml:space=\"preserve\">од </t></r><r><rPr/><t>ин_x000D_</t></r><rPh><t>ні</t></rPh></si></sst>";
        let theme = r#"<a:theme><a:clrScheme><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window"/></a:lt1><a:dk2><a:srgbClr val="111111"/></a:dk2><a:lt2><a:srgbClr val="222222"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme></a:theme>"#;
        let b = parse(&build(sheet, &[("xl/sharedStrings.xml", texts), ("xl/styles.xml", STYLES), ("xl/theme/theme1.xml", theme)])).unwrap();
        assert_eq!(b.sheets.iter().map(|s| (s.name.as_str(), s.hidden)).collect::<Vec<_>>(), [("Дані & звіт", false), ("Сховано", true)]);
        let row = |r| (0..8).map(|c| at(&b, r, c)).collect::<Vec<_>>();
        assert_eq!(row(0), ["од ин", "", "в рядку", "TRUE", "", "", "", ""]);
        assert_eq!(row(2), ["1,234.50 грн", "25/12/2023", "12.50%", "#DIV/0!", "=SUM(A1:A2)", "", "", "так"]);
        let s = &b.sheets[0];
        let st = b.style(s.cell(2, 0).unwrap());
        assert_eq!(st.lines, [Some((1, Some([0, 255, 0]))), None, None, Some((2, None))]);
        assert_eq!((st.bold, st.italic, st.color, st.fill, st.side, st.wrap), (true, false, Some([255, 0, 0]), Some([162, 185, 226]), Side::Center, true));
        // painted and empty is kept, only empty is not
        assert!(s.cell(2, 5).is_some_and(Cell::is_empty) && s.cell(2, 6).is_none());
        assert_eq!((s.cols.clone(), s.tall.clone()), (vec![(1, 2, 20.5), (3, 3, 0.0)], vec![(0, 40.0), (2, 0.0)]));
        assert_eq!((s.joined.clone(), s.frozen, s.size, s.no_grid), (vec![[4, 0, 5, 2]], (1, 0), (6, 8), true));
    }

    #[test]
    fn names_of_columns() {
        for (c, n) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA"), (16_383, "XFD")] {
            assert_eq!(col_name(c), n);
            assert_eq!(place(format!("{n}7").as_bytes()), Some((6, c)));
        }
        for bad in ["", "A", "7", "A0", "7A", "ZZZZZZZZZZZ1", "A99999999999", "Ї1", "XFE1"] {
            assert_eq!(place(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn shorter_numbers() {
        let b = parse(&build("<worksheet><sheetData><row><c><v>3.14159265</v></c><c><v>123456</v></c></row></sheetData></worksheet>", &[])).unwrap();
        let c = b.sheets[0].row(0);
        let l = Locale::default();
        assert_eq!(b.shorter(&c[0], 4, &l).as_deref(), Some("3.14"));
        assert_eq!(b.shorter(&c[0], 1, &l).as_deref(), Some("3"));
        assert_eq!(b.shorter(&c[1], 3, &l), None);
        assert_eq!(b.exact(&b.sheets[0], &c[0], &l), "3.14159265");
    }

    #[test]
    fn too_many_rows() {
        let rows: String = (1..=MAX_ROWS + 5).map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c></row>")).collect();
        let z = build(&format!("<worksheet><sheetData>{rows}</sheetData><mergeCells><mergeCell ref=\"A1:B2\"/></mergeCells></worksheet>"), &[]);
        let b = parse(&z).unwrap();
        assert!(b.sheets[0].cut && b.sheets[0].size.0 as usize == MAX_ROWS && b.sheets[0].joined.len() == 1);
        assert_eq!(at(&b, 199_999, 0), "200000");
    }

    #[test]
    fn damaged_sheets() {
        let sheet = r#"<worksheet><cols><col min="-1" max="9e99" width="NaN"/></cols><sheetData><row r="5"><c r="ЇЇ" s="-1" t="s"><v>9999999999</v></c><c r="B5" s="77777"><v>1e999</v></c><c r="A5"><v>1</v></c></row><row r="2"><c><v>3</v></c></row></sheetData><mergeCells><mergeCell ref="B2:A1"/><mergeCell ref=":"/></mergeCells></worksheet>"#;
        let l = Locale::default();
        let show = |z: &[u8]| {
            if let Ok(b) = parse(z) {
                for s in &b.sheets {
                    for r in 0..10 {
                        for c in s.row(r) {
                            b.shown(s, c, &l);
                        }
                    }
                }
            }
        };
        for i in 0..sheet.len() {
            if sheet.is_char_boundary(i) {
                show(&build(&sheet[..i], &[("xl/styles.xml", STYLES)]));
            }
        }
        for i in 0..STYLES.len() {
            if STYLES.is_char_boundary(i) {
                show(&build(sheet, &[("xl/styles.xml", &STYLES[..i])]));
            }
        }
        // the archive itself torn or changed
        let z = build(sheet, &[]);
        for i in 0..z.len() {
            show(&z[..i]);
            let mut c = z.clone();
            c[i] ^= 0x55;
            show(&c);
        }
        assert_eq!(parse(&pack(&[("xl/workbook.bin", b"x")])).err(), Some(Fault::NotThis));
        assert_eq!(parse(&pack(&[("word/document.xml", b"<w:document/>")])).err(), Some(Fault::NotThis));
    }
}
