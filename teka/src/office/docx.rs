//! Reading of Word documents (.docx, .docm, .dotx) into blocks for a readable view: text with its looks, lists,
//! tables, pictures, notes. No program is needed for it and nothing is taken from outside the file.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::office::ooxml::{rgb, Ev, Fault, Ns, Package, Rel, Tag, Xml, MAX_XML};

/// Paragraphs of one document; more is reported as `Doc::cut`.
const MAX_PARAS: usize = 300_000;
/// Tables inside tables, text boxes inside text boxes.
const MAX_NEST: u32 = 6;
const MAX_PIC: usize = 64 << 20;
const MAX_PICS: usize = 256 << 20;

pub type Rgb = [u8; 3];

#[derive(Default, Debug)]
pub struct Doc {
    pub blocks: Vec<Block>,
    /// Footnotes and then endnotes, in the order of their marks.
    pub notes: Vec<Note>,
    pub pics: Vec<Pic>,
    /// Targets of links; “#name” is a place inside the document (`anchors`).
    pub links: Vec<String>,
    /// Bookmark → number of the block.
    pub anchors: HashMap<String, usize>,
    /// The size most of the text has, in points.
    pub body_pt: f32,
    /// Width of the text on the paper, in points.
    pub text_pt: f32,
    /// Something was left out because of a limit.
    pub cut: bool,
    /// What is not shown: bits `SHAPE`…
    pub missing: u8,
}

/// Arrows, frames and other shapes without a text.
pub const SHAPE: u8 = 1;
/// A chart or a diagram has a frame in its place.
pub const CHART: u8 = 2;
/// Headers and footers of the pages.
pub const EDGE: u8 = 4;

#[derive(Debug)]
pub struct Note {
    pub mark: String,
    pub blocks: Vec<Block>,
}

/// A picture of the package as it is; formats Windows does not decode (EMF, WMF) are here too.
pub struct Pic {
    pub name: String,
    pub bytes: Arc<[u8]>,
}

impl std::fmt::Debug for Pic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} bytes)", self.name, self.bytes.len())
    }
}

#[derive(Debug)]
pub enum Block {
    Para(Para),
    Table(Table),
    PageBreak,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Default)]
pub struct Para {
    /// 1–9 for headings, 0 for the usual text.
    pub level: u8,
    pub align: Align,
    /// All lengths are in points: the left edge, the first line relative to it, the right edge.
    pub indent: f32,
    pub first: f32,
    pub indent_right: f32,
    pub before: f32,
    pub after: f32,
    /// The bullet or the number of a list item.
    pub marker: Option<String>,
    pub back: Option<Rgb>,
    /// A line under the paragraph.
    pub rule: bool,
    /// What stands after the last tab belongs to the right edge (a table of contents).
    pub right_tab: bool,
    pub pieces: Vec<Piece>,
    /// No distance to neighbours of the same style (0 — no style).
    pub close: bool,
    pub style: u64,
}

#[derive(Debug)]
pub enum Piece {
    Text { text: String, look: Look, link: Option<u32> },
    Pic { pic: Option<u32>, width: f32, height: f32, crop: [f32; 4], what: Drawing, link: Option<u32> },
}

/// What a drawing is, when it is not a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
    Picture,
    Chart,
    Diagram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Raise {
    #[default]
    None,
    Super,
    Sub,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub mono: bool,
    pub raise: Raise,
    /// In points.
    pub size: f32,
    pub color: Option<Rgb>,
    pub back: Option<Rgb>,
}

/// A border: None — not drawn; otherwise its colour, Some(None) — the one of letters.
pub type Line = Option<Option<Rgb>>;

/// Top, left, bottom, right, between the rows, between the columns; None — nothing is said about it.
type Lines = [Option<Line>; 6];

#[derive(Debug, Default)]
pub struct Table {
    /// Widths of the columns in points; zeros — the file does not say.
    pub cols: Vec<f32>,
    pub rows: Vec<Row>,
    /// Top, left, bottom, right, between the rows, between the columns.
    pub lines: [Line; 6],
    pub align: Align,
}

#[derive(Debug, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Repeated on every page: the head of the table.
    pub head: bool,
}

#[derive(Debug, Default)]
pub struct Cell {
    pub col: usize,
    pub cols: usize,
    pub rows: usize,
    pub back: Option<Rgb>,
    /// 0 — top, 1 — middle, 2 — bottom.
    pub valign: u8,
    /// Its own borders over those of the table: top, left, bottom, right.
    pub lines: [Option<Line>; 4],
    pub blocks: Vec<Block>,
}

// ---------------------------------------------------------------- styles

/// Properties of letters as written at one place: None — not said there.
#[derive(Clone, Default, Debug)]
struct Rp {
    style: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    strike: Option<bool>,
    caps: Option<bool>,
    hidden: Option<bool>,
    underline: Option<bool>,
    mono: Option<bool>,
    raise: Option<Raise>,
    size: Option<f32>,
    color: Option<Option<Rgb>>,
    back: Option<Option<Rgb>>,
    /// The font of bullets: its letters are little pictures.
    symbol: Option<Symbol>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Symbol {
    No,
    Symbol,
    Wingdings,
}

impl Rp {
    /// `o` lies over `self`.
    fn over(&mut self, o: &Rp) {
        macro_rules! take { ($($f:ident),*) => { $(if o.$f.is_some() { self.$f = o.$f; })* } }
        take!(bold, italic, strike, caps, hidden, underline, mono, raise, size, color, back, symbol);
    }

    /// A character style over a paragraph style: “bold” twice is not bold any more (the rule of the format).
    fn toggle(&mut self, o: &Rp) {
        let was = (self.bold, self.italic, self.strike, self.caps);
        self.over(o);
        let both = |a: Option<bool>, b: Option<bool>| if a == Some(true) && b == Some(true) { Some(false) } else { b.or(a) };
        self.bold = both(was.0, o.bold);
        self.italic = both(was.1, o.italic);
        self.strike = both(was.2, o.strike);
        self.caps = both(was.3, o.caps);
    }

    fn look(&self) -> Look {
        Look {
            bold: self.bold.unwrap_or(false),
            italic: self.italic.unwrap_or(false),
            underline: self.underline.unwrap_or(false),
            strike: self.strike.unwrap_or(false),
            mono: self.mono.unwrap_or(false),
            raise: self.raise.unwrap_or_default(),
            size: self.size.unwrap_or(10.0),
            color: self.color.flatten(),
            back: self.back.flatten(),
        }
    }
}

#[derive(Clone, Default, Debug)]
struct Pp {
    style: Option<String>,
    align: Option<Align>,
    left: Option<f32>,
    right: Option<f32>,
    first: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    /// 0–8; 9 — usual text.
    outline: Option<u8>,
    num: Option<u32>,
    num_level: Option<u8>,
    back: Option<Option<Rgb>>,
    rule: Option<bool>,
    right_tab: Option<bool>,
    page_before: Option<bool>,
    /// No distance between paragraphs of one style.
    close: Option<bool>,
}

impl Pp {
    fn over(&mut self, o: &Pp) {
        macro_rules! take { ($($f:ident),*) => { $(if o.$f.is_some() { self.$f = o.$f; })* } }
        take!(align, left, right, first, before, after, outline, num, num_level, back, rule, right_tab, page_before, close);
    }
}

/// How cells of a table style look: all, the first row, odd rows, the first column.
#[derive(Clone, Default, Debug)]
struct Tp {
    back: Option<Option<Rgb>>,
    lines: Lines,
    rp: Rp,
}

#[derive(Clone, Default, Debug)]
struct Style {
    based: Option<String>,
    heading: Option<u8>,
    pp: Pp,
    rp: Rp,
    lines: Lines,
    whole: Tp,
    first_row: Tp,
    first_col: Tp,
    band: Tp,
}

#[derive(Default)]
struct Styles {
    map: HashMap<String, Style>,
    /// The paragraph style of paragraphs that name none.
    usual: Option<String>,
    pp: Pp,
    rp: Rp,
    /// With everything taken over from the styles they are based on.
    done: HashMap<String, Arc<Style>>,
}

impl Styles {
    fn get(&mut self, id: &str) -> Option<Arc<Style>> {
        if let Some(s) = self.done.get(id) {
            return Some(s.clone());
        }
        // from the style down to its base; a ring or an endless chain ends at the limit
        let mut chain = vec![self.map.get(id)?];
        while let Some(b) = chain.last().and_then(|s| s.based.as_deref()).and_then(|b| self.map.get(b)) {
            if chain.len() > 30 {
                break;
            }
            chain.push(b);
        }
        let mut out = Style::default();
        for s in chain.iter().rev() {
            out.pp.over(&s.pp);
            out.rp.over(&s.rp);
            for (o, s) in [(&mut out.whole, &s.whole), (&mut out.first_row, &s.first_row), (&mut out.first_col, &s.first_col), (&mut out.band, &s.band)] {
                o.rp.over(&s.rp);
                o.back = s.back.or(o.back);
                over(&mut o.lines, &s.lines);
            }
            over(&mut out.lines, &s.lines);
            out.heading = s.heading.or(out.heading);
        }
        let out = Arc::new(out);
        self.done.insert(id.to_owned(), out.clone());
        Some(out)
    }

    fn read(b: &[u8]) -> Self {
        let mut st = Styles::default();
        let mut x = Xml::new(b);
        while let Some(ev) = x.next() {
            let Ev::Open(t) = ev else { continue };
            match t.name {
                "rPrDefault" => {
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        if matches!(&ev, Ev::Open(t) if t.name == "rPr") {
                            st.rp = read_rp(&mut x);
                        }
                    }
                }
                "pPrDefault" => {
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        if matches!(&ev, Ev::Open(t) if t.name == "pPr") {
                            st.pp = read_pp(&mut x).0;
                        }
                    }
                }
                "latentStyles" => x.skip(),
                "style" => {
                    let id = t.get("styleId").unwrap_or_default().into_owned();
                    if t.get("type").as_deref() == Some("paragraph") && t.flag("default") == Some(true) {
                        st.usual = Some(id.clone());
                    }
                    let s = read_style(&mut x);
                    if st.map.len() < 20_000 {
                        st.map.insert(id, s);
                    }
                }
                _ => {}
            }
        }
        st
    }
}

fn read_style(x: &mut Xml) -> Style {
    let mut s = Style::default();
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            // the names of built-in styles are English in every language of Word, only the ids are translated
            "name" => {
                let n = t.get("val").unwrap_or_default().to_lowercase();
                s.heading = match n.strip_prefix("heading ").and_then(|l| l.trim().parse::<u8>().ok()) {
                    Some(l) if (1..=9).contains(&l) => Some(l),
                    _ if n == "title" => Some(1),
                    _ => None,
                };
            }
            "basedOn" => s.based = t.get("val").map(|v| v.into_owned()),
            "pPr" => s.pp = read_pp(x).0,
            "rPr" => s.rp = read_rp(x),
            "tblPr" => s.lines = read_lines(x),
            "tcPr" => (s.whole.back, s.whole.lines) = read_tc(x),
            "tblStylePr" => {
                let kind = t.get("type").unwrap_or_default();
                let mut tp = Tp::default();
                let d = x.depth();
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(t) = ev else { continue };
                    match t.name {
                        "rPr" => tp.rp = read_rp(x),
                        "tcPr" => (tp.back, tp.lines) = read_tc(x),
                        "tblPr" => over(&mut tp.lines, &read_lines(x)),
                        _ => x.skip(),
                    }
                }
                match kind.as_ref() {
                    "firstRow" => s.first_row = tp,
                    "firstCol" => s.first_col = tp,
                    "band1Horz" => s.band = tp,
                    "wholeTable" => s.whole = tp,
                    _ => {}
                }
            }
            _ => x.skip(),
        }
    }
    s
}

fn over(o: &mut Lines, s: &Lines) {
    for (o, s) in o.iter_mut().zip(s) {
        *o = s.or(*o);
    }
}

/// The insides of `tblBorders` and `tcBorders`.
fn read_borders(x: &mut Xml) -> Lines {
    let mut out = Lines::default();
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        let i = match t.name {
            "top" => 0,
            "left" | "start" => 1,
            "bottom" => 2,
            "right" | "end" => 3,
            "insideH" => 4,
            "insideV" => 5,
            _ => continue,
        };
        out[i] = Some((!matches!(t.raw("val"), Some(b"nil" | b"none"))).then(|| t.raw("color").and_then(rgb)));
    }
    out
}

/// The borders of a table from its properties.
fn read_lines(x: &mut Xml) -> Lines {
    let d = x.depth();
    let mut lines = Lines::default();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "tblBorders" => lines = read_borders(x),
            "tblPrChange" => x.skip(),
            _ => {}
        }
    }
    lines
}

/// The filling and the borders of cells in a style.
fn read_tc(x: &mut Xml) -> (Option<Option<Rgb>>, Lines) {
    let d = x.depth();
    let (mut back, mut lines) = (None, Lines::default());
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "shd" => back = Some(shade(&t)),
            "tcBorders" => lines = read_borders(x),
            _ => {}
        }
    }
    (back, lines)
}

fn shade(t: &Tag) -> Option<Rgb> {
    let fill = t.raw("fill").and_then(rgb);
    match t.raw("val") {
        Some(b"solid") => t.raw("color").and_then(rgb).or(fill),
        _ => fill,
    }
}

fn on(t: &Tag) -> bool {
    t.flag("val").unwrap_or(true)
}

/// A length: twentieths of a point, or with a unit in the “strict” files.
fn length(t: &Tag, name: &str) -> Option<f32> {
    let v = t.get(name)?;
    let v = v.trim();
    let unit = |u: &str, k: f64| v.strip_suffix(u).and_then(|n| n.trim().parse::<f64>().ok()).map(|n| n * k);
    let pt = unit("pt", 1.0).or_else(|| unit("cm", 28.35)).or_else(|| unit("mm", 2.835)).or_else(|| unit("in", 72.0)).or_else(|| v.parse::<f64>().ok().map(|n| n / 20.0))?;
    pt.is_finite().then_some(pt.clamp(-4000.0, 4000.0) as f32)
}

fn read_rp(x: &mut Xml) -> Rp {
    let mut p = Rp::default();
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "rStyle" => p.style = t.get("val").map(|v| v.into_owned()),
            "b" => p.bold = Some(on(&t)),
            "i" => p.italic = Some(on(&t)),
            "strike" | "dstrike" => p.strike = Some(on(&t) || p.strike == Some(true)),
            "caps" => p.caps = Some(on(&t)),
            "vanish" => p.hidden = Some(on(&t)),
            "u" => p.underline = Some(t.flag("val").unwrap_or(false)),
            "sz" => p.size = t.num("val").map(|v| (v / 2.0).clamp(1.0, 400.0) as f32),
            "color" => p.color = Some(t.raw("val").and_then(rgb)),
            "highlight" => p.back = Some(t.raw("val").and_then(highlight)),
            "shd" if p.back.flatten().is_none() => p.back = Some(shade(&t)),
            "vertAlign" => {
                p.raise = Some(match t.raw("val") {
                    Some(b"superscript") => Raise::Super,
                    Some(b"subscript") => Raise::Sub,
                    _ => Raise::None,
                })
            }
            "rFonts" => {
                if let Some(f) = t.get("ascii").or_else(|| t.get("hAnsi")) {
                    let f = f.to_lowercase();
                    p.mono = Some(["courier", "consolas", "mono", "lucida console", "cascadia code"].iter().any(|m| f.contains(m)));
                    p.symbol = Some(match f.as_str() {
                        "symbol" => Symbol::Symbol,
                        _ if f.starts_with("wingdings") => Symbol::Wingdings,
                        _ => Symbol::No,
                    });
                }
            }
            _ => {}
        }
        // also skips what the properties were before a tracked change (rPrChange)
        x.skip();
    }
    p
}

fn highlight(v: &[u8]) -> Option<Rgb> {
    Some(match v {
        b"yellow" => [255, 255, 0],
        b"green" => [0, 255, 0],
        b"cyan" => [0, 255, 255],
        b"magenta" => [255, 0, 255],
        b"blue" => [0, 0, 255],
        b"red" => [255, 0, 0],
        b"darkBlue" => [0, 0, 128],
        b"darkCyan" => [0, 128, 128],
        b"darkGreen" => [0, 128, 0],
        b"darkMagenta" => [128, 0, 128],
        b"darkRed" => [128, 0, 0],
        b"darkYellow" => [128, 128, 0],
        b"darkGray" => [128, 128, 128],
        b"lightGray" => [192, 192, 192],
        b"black" => [0, 0, 0],
        b"white" => [255, 255, 255],
        _ => return None,
    })
}

fn align(v: Option<&[u8]>) -> Align {
    match v {
        Some(b"center") => Align::Center,
        Some(b"right" | b"end") => Align::Right,
        Some(b"both" | b"distribute") => Align::Justify,
        _ => Align::Left,
    }
}

/// Properties of a paragraph; also whether a new page begins after it (the end of a section) and the width of the
/// text on that page.
fn read_pp(x: &mut Xml) -> (Pp, Option<Section>) {
    let mut p = Pp::default();
    let mut section = None;
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "pStyle" => p.style = t.get("val").map(|v| v.into_owned()),
            "jc" => p.align = Some(align(t.raw("val"))),
            "ind" => {
                p.left = length(&t, "left").or_else(|| length(&t, "start"));
                p.right = length(&t, "right").or_else(|| length(&t, "end"));
                p.first = length(&t, "hanging").map(|h| -h).or_else(|| length(&t, "firstLine"));
            }
            "spacing" => {
                p.before = if t.flag("beforeAutospacing") == Some(true) { Some(14.0) } else { length(&t, "before") };
                p.after = if t.flag("afterAutospacing") == Some(true) { Some(14.0) } else { length(&t, "after") };
            }
            "contextualSpacing" => p.close = Some(on(&t)),
            "outlineLvl" => p.outline = t.num("val").map(|v| v.clamp(0.0, 9.0) as u8),
            "pageBreakBefore" => p.page_before = Some(on(&t)),
            "shd" => p.back = Some(shade(&t)),
            "numPr" => {
                let d = x.depth();
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(t) = ev else { continue };
                    match t.name {
                        "numId" => p.num = t.num("val").map(|v| v.clamp(0.0, 1e9) as u32),
                        "ilvl" => p.num_level = t.num("val").map(|v| v.clamp(0.0, 8.0) as u8),
                        _ => {}
                    }
                }
                continue;
            }
            "tabs" => {
                let d = x.depth();
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(t) = ev else { continue };
                    if t.name == "tab" && matches!(t.raw("val"), Some(b"right" | b"end")) {
                        p.right_tab = Some(true);
                    }
                }
                continue;
            }
            "pBdr" => {
                let d = x.depth();
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(t) = ev else { continue };
                    if t.name == "bottom" {
                        p.rule = Some(!matches!(t.raw("val"), Some(b"nil" | b"none")));
                    }
                }
                continue;
            }
            "sectPr" => {
                section = Some(read_section(x));
                continue;
            }
            _ => {}
        }
        x.skip();
    }
    (p, section)
}

struct Section {
    /// The next section begins on the same page.
    same_page: bool,
    text_pt: Option<f32>,
}

fn read_section(x: &mut Xml) -> Section {
    let mut s = Section { same_page: false, text_pt: None };
    let (mut page, mut left, mut right) = (None, 72.0, 72.0);
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "type" => s.same_page = t.raw("val") == Some(b"continuous"),
            "pgSz" => page = length(&t, "w"),
            "pgMar" => {
                left = length(&t, "left").unwrap_or(left);
                right = length(&t, "right").unwrap_or(right);
            }
            _ => {}
        }
        x.skip();
    }
    s.text_pt = page.map(|p| p - left - right).filter(|w| *w > 100.0);
    s
}

// ---------------------------------------------------------------- lists

#[derive(Clone, Default)]
struct Level {
    format: String,
    text: String,
    start: i32,
    pp: Pp,
    symbol: Option<Symbol>,
    /// All numbers of the item are written with usual digits (“II.1” → “2.1”).
    legal: bool,
}

#[derive(Default)]
struct Num {
    base: u32,
    /// Levels that begin again or look different in this list.
    starts: HashMap<u8, i32>,
    levels: HashMap<u8, Level>,
}

#[derive(Default)]
struct Lists {
    bases: HashMap<u32, Vec<Level>>,
    /// Definitions that only point to a list style.
    by_style: HashMap<u32, String>,
    nums: HashMap<u32, Num>,
    /// Numbers reached so far, for every definition.
    count: HashMap<u32, [Option<i32>; 9]>,
    begun: HashSet<(u32, u8)>,
}

impl Lists {
    fn read(b: &[u8]) -> Self {
        let mut l = Lists::default();
        let mut x = Xml::new(b);
        while let Some(ev) = x.next() {
            let Ev::Open(t) = ev else { continue };
            let id = |n: &str| t.num(n).map(|v| v.clamp(0.0, 4e9) as u32);
            match t.name {
                "abstractNum" => {
                    let Some(id) = id("abstractNumId") else { continue };
                    let mut levels = vec![Level::default(); 9];
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        match t.name {
                            "lvl" => {
                                let i = t.num("ilvl").unwrap_or(0.0).clamp(0.0, 8.0) as usize;
                                levels[i] = read_level(&mut x);
                            }
                            "numStyleLink" => {
                                if let Some(s) = t.get("val") {
                                    l.by_style.insert(id, s.into_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                    if l.bases.len() < 20_000 {
                        l.bases.insert(id, levels);
                    }
                }
                "num" => {
                    let Some(id) = id("numId") else { continue };
                    let mut n = Num::default();
                    let mut at = 0;
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        match t.name {
                            "abstractNumId" => n.base = t.num("val").unwrap_or(0.0).clamp(0.0, 4e9) as u32,
                            "lvlOverride" => at = t.num("ilvl").unwrap_or(0.0).clamp(0.0, 8.0) as u8,
                            "startOverride" => {
                                n.starts.insert(at, t.num("val").unwrap_or(1.0).clamp(0.0, 1e9) as i32);
                            }
                            "lvl" => {
                                let v = read_level(&mut x);
                                n.levels.insert(at, v);
                            }
                            _ => {}
                        }
                    }
                    if l.nums.len() < 100_000 {
                        l.nums.insert(id, n);
                    }
                }
                _ => {}
            }
        }
        l
    }

    /// The definition a list really uses.
    fn base(&self, num: u32, styles: &mut Styles) -> Option<u32> {
        let base = self.nums.get(&num)?.base;
        if let Some(s) = self.by_style.get(&base) {
            let to = styles.get(s).and_then(|s| s.pp.num).and_then(|n| self.nums.get(&n)).map(|n| n.base);
            return to.or(Some(base));
        }
        Some(base)
    }

    fn level(&self, num: u32, base: u32, at: u8) -> Option<&Level> {
        self.nums.get(&num)?.levels.get(&at).or_else(|| self.bases.get(&base)?.get(at as usize))
    }

    /// The mark of the next item of a list.
    fn next(&mut self, num: u32, at: u8, styles: &mut Styles) -> Option<String> {
        let base = self.base(num, styles)?;
        let at = at.min(8);
        let level = self.level(num, base, at)?.clone();
        if let Some(s) = self.nums.get(&num).and_then(|n| n.starts.get(&at)).copied() {
            if self.begun.insert((num, at)) {
                self.count.entry(base).or_default()[at as usize] = Some(s.saturating_sub(1));
            }
        }
        let count = self.count.entry(base).or_default();
        let now = count[at as usize].map_or(level.start, |v| v.saturating_add(1));
        count[at as usize] = Some(now);
        for c in &mut count[at as usize + 1..] {
            *c = None;
        }
        let count = *count;
        if level.format == "bullet" {
            let c = level.text.chars().next()?;
            return Some(bullet(c, level.symbol.unwrap_or(Symbol::No)).to_string());
        }
        let mut out = String::new();
        let mut it = level.text.chars().peekable();
        while let Some(c) = it.next() {
            let n = (c == '%').then(|| it.peek().and_then(|d| d.to_digit(10))).flatten().filter(|n| *n > 0);
            let Some(n) = n else {
                out.push(c);
                continue;
            };
            it.next();
            let i = n as u8 - 1;
            let l = self.level(num, base, i);
            let v = count[i as usize].unwrap_or_else(|| l.map_or(1, |l| l.start));
            let format = if level.legal { "decimal" } else { l.map_or("decimal", |l| l.format.as_str()) };
            out.push_str(&number(v, format));
        }
        Some(out).filter(|s| !s.trim().is_empty())
    }
}

fn read_level(x: &mut Xml) -> Level {
    let mut l = Level { start: 1, format: "decimal".into(), ..Default::default() };
    let d = x.depth();
    while let Some(ev) = x.inside(d) {
        let Ev::Open(t) = ev else { continue };
        match t.name {
            "start" => l.start = t.num("val").unwrap_or(1.0).clamp(0.0, 1e9) as i32,
            "numFmt" => l.format = t.get("val").unwrap_or_default().into_owned(),
            "lvlText" => l.text = t.get("val").unwrap_or_default().chars().take(60).collect(),
            "isLgl" => l.legal = on(&t),
            "pPr" => {
                l.pp = read_pp(x).0;
                continue;
            }
            "rPr" => {
                l.symbol = read_rp(x).symbol;
                continue;
            }
            _ => {}
        }
        x.skip();
    }
    l
}

fn number(v: i32, format: &str) -> String {
    let letters = |abc: &str| {
        let abc: Vec<char> = abc.chars().collect();
        let i = (v.max(1) - 1) as usize;
        // after the last letter they are doubled: z, aa, bb
        abc[i % abc.len()].to_string().repeat((i / abc.len() + 1).min(8))
    };
    match format {
        "lowerLetter" => letters("abcdefghijklmnopqrstuvwxyz"),
        "upperLetter" => letters("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        "russianLower" => letters("абвгдежзиклмнопрстуфхцчшщыэюя"),
        "russianUpper" => letters("АБВГДЕЖЗИКЛМНОПРСТУФХЦЧШЩЫЭЮЯ"),
        "lowerRoman" => roman(v).to_lowercase(),
        "upperRoman" => roman(v),
        "decimalZero" => format!("{v:02}"),
        "none" => String::new(),
        _ => v.to_string(),
    }
}

fn roman(v: i32) -> String {
    if !(1..=4999).contains(&v) {
        return v.to_string();
    }
    let mut v = v;
    let mut s = String::new();
    for (n, r) in [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
        while v >= n {
            s.push_str(r);
            v -= n;
        }
    }
    s
}

/// The mark of a bulleted list with a letter that usual fonts have.
fn bullet(c: char, f: Symbol) -> char {
    match (c, f) {
        ('o', _) => '◦',
        ('\u{F0B7}', _) | ('·', _) => '•',
        ('§', Symbol::Wingdings) | ('\u{F0A7}', _) => '▪',
        _ => match symbol(c, f) {
            Some(c) => c,
            None if ('\u{E000}'..='\u{F8FF}').contains(&c) || c.is_control() => '•',
            None => c,
        },
    }
}

/// A letter of the fonts “Symbol” and “Wingdings” as the usual sign.
fn symbol(c: char, f: Symbol) -> Option<char> {
    let code = match c as u32 {
        v @ 0xF020..=0xF0FF => v - 0xF000,
        v @ 0x20..=0xFF => v,
        _ => return None,
    } as u8;
    match f {
        Symbol::No => None,
        Symbol::Symbol => {
            const LOW: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
            const UP: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ";
            Some(match code {
                b'a'..=b'z' => LOW.chars().nth((code - b'a') as usize)?,
                b'A'..=b'Z' => UP.chars().nth((code - b'A') as usize)?,
                0x2D => '−',
                0xA3 => '≤',
                0xA5 => '∞',
                0xAB => '↔',
                0xAC => '←',
                0xAD => '↑',
                0xAE => '→',
                0xAF => '↓',
                0xB0 => '°',
                0xB1 => '±',
                0xB3 => '≥',
                0xB4 => '×',
                0xB6 => '∂',
                0xB7 => '•',
                0xB8 => '÷',
                0xB9 => '≠',
                0xBA => '≡',
                0xBB => '≈',
                0xBC => '…',
                0xC6 => '∅',
                0xC7 => '∩',
                0xC8 => '∪',
                0xCC => '⊂',
                0xCE => '∈',
                0xD0 => '∠',
                0xD1 => '∇',
                0xD5 => '∏',
                0xD6 => '√',
                0xD7 => '⋅',
                0xDE => '⇒',
                0xE5 => '∑',
                0xF2 => '∫',
                0x20..=0x7E => code as char,
                _ => return None,
            })
        }
        Symbol::Wingdings => Some(match code {
            0x6C => '●',
            0x6E => '■',
            0x6F | 0xA8 => '□',
            0x71 | 0x72 => '❑',
            0x75 | 0x76 => '◆',
            0xA7 => '▪',
            0xD8 => '➢',
            0xDF => '←',
            0xE0 => '→',
            0xE8 => '➔',
            0xFB => '✗',
            0xFC => '✓',
            0xFD => '☒',
            0xFE => '☑',
            _ => return None,
        }),
    }
}

// ---------------------------------------------------------------- the text

pub fn parse(bytes: &[u8]) -> Result<Doc, Fault> {
    // “New ▸ Word document” of Windows makes a file of no bytes at all, and Word opens it
    if bytes.is_empty() {
        return Ok(Doc { body_pt: 11.0, text_pt: 468.0, ..Default::default() });
    }
    let mut pack = Package::open(bytes)?;
    let main = pack.main_part("word/document.xml");
    let Some((body, cut)) = pack.xml(&main, MAX_XML) else {
        return Err(if pack.has("xl/workbook.xml") || !pack.has("[Content_Types].xml") || pack.has("ppt/presentation.xml") { Fault::NotThis } else { Fault::Damaged });
    };
    let rels = pack.rels(&main);
    let side = |pack: &mut Package, kind: &str| {
        let name = rels.values().find(|r| !r.external && r.kind == kind)?.target.clone();
        pack.xml(&name, MAX_XML).map(|(b, _)| (name, b))
    };
    let styles = side(&mut pack, "styles").map(|(_, b)| Styles::read(&b)).unwrap_or_default();
    let lists = side(&mut pack, "numbering").map(|(_, b)| Lists::read(&b)).unwrap_or_default();
    let notes = [side(&mut pack, "footnotes"), side(&mut pack, "endnotes")];
    // an empty header is no loss
    let edges: Vec<String> = rels.values().filter(|r| !r.external && matches!(r.kind.as_str(), "header" | "footer")).take(40).map(|r| r.target.clone()).collect();
    let edges = edges.iter().any(|n| pack.xml(n, 1 << 20).is_some_and(|(b, _)| [&b"<w:t>"[..], b"<w:t ", b"<w:drawing", b"<w:pict"].iter().any(|t| b.windows(t.len()).any(|w| w == *t))));

    let mut r = Reader {
        pack,
        rels,
        styles,
        lists,
        doc: Doc { cut, missing: if edges { EDGE } else { 0 }, ..Default::default() },
        pic_ids: HashMap::new(),
        pic_room: MAX_PICS,
        link_ids: HashMap::new(),
        fields: Vec::new(),
        field_link: None,
        marks: Vec::new(),
        counts: [0; 2],
        paras: 0,
        nest: 0,
        top: true,
        sizes: HashMap::new(),
        found_body: false,
    };
    let mut x = Xml::new(&body);
    while let Some(ev) = x.next() {
        let Ev::Open(t) = ev else { continue };
        if t.ns == Ns::W && t.name == "body" {
            r.found_body = true;
            let mut blocks = Vec::new();
            r.blocks(&mut x, &mut blocks);
            r.doc.blocks = blocks;
        }
    }
    r.doc.cut |= x.too_deep;
    if !r.found_body {
        return Err(if t_is_other(&body) { Fault::NotThis } else { Fault::Damaged });
    }
    r.top = false;
    for (k, part) in notes.into_iter().enumerate() {
        let Some((name, b)) = part else { continue };
        r.rels = r.pack.rels(&name);
        r.read_notes(&b, k == 1);
    }
    let mut doc = r.doc;
    // the size most letters have
    let most = r.sizes.iter().max_by_key(|(s, n)| (**n, std::cmp::Reverse(**s)));
    doc.body_pt = most.map_or(11.0, |(s, _)| *s as f32 / 2.0).clamp(4.0, 40.0);
    if doc.text_pt <= 0.0 {
        doc.text_pt = 468.0;
    }
    Ok(doc)
}

/// The main part belongs to another program.
fn t_is_other(b: &[u8]) -> bool {
    let mut x = Xml::new(b);
    while let Some(ev) = x.next() {
        if let Ev::Open(t) = ev {
            return matches!(t.name, "workbook" | "presentation");
        }
    }
    false
}

struct Reader<'a> {
    pack: Package<'a>,
    rels: HashMap<String, Rel>,
    styles: Styles,
    lists: Lists,
    doc: Doc,
    /// A picture used many times is kept once.
    pic_ids: HashMap<String, Option<u32>>,
    pic_room: usize,
    link_ids: HashMap<String, u32>,
    /// Fields begin and end anywhere, also in different paragraphs: (still in the code, the code, the link before).
    fields: Vec<(bool, String, Option<u32>)>,
    field_link: Option<u32>,
    /// Notes in the order of their marks: (endnote, id).
    marks: Vec<(bool, String)>,
    /// How many of them so far: footnotes, endnotes.
    counts: [i32; 2],
    paras: usize,
    nest: u32,
    /// Reading the main text: bookmarks count only there.
    top: bool,
    /// Letters by half-points.
    sizes: HashMap<u32, usize>,
    found_body: bool,
}

/// What a paragraph collects.
struct Out {
    para: Para,
    /// Looks before the properties of a run.
    base: Rp,
    /// Text boxes and page breaks: they come after (or split) the paragraph.
    after: Vec<Block>,
    split: Vec<Block>,
    link: Option<u32>,
}

impl Reader<'_> {
    /// Paragraphs and tables of a body, a cell, a text box or a note, until the end of the element just opened.
    fn blocks(&mut self, x: &mut Xml, out: &mut Vec<Block>) {
        self.blocks_in(x, out, &Rp::default());
    }

    fn blocks_in(&mut self, x: &mut Xml, out: &mut Vec<Block>, table: &Rp) {
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            match (t.ns, t.name) {
                (Ns::W, "p") => {
                    if self.paras >= MAX_PARAS {
                        self.doc.cut = true;
                        x.skip();
                        continue;
                    }
                    self.paras += 1;
                    self.para(x, out, table);
                }
                (Ns::W, "tbl") => {
                    if self.nest >= MAX_NEST {
                        self.doc.cut = true;
                        x.skip();
                        continue;
                    }
                    self.nest += 1;
                    let t = self.table(x);
                    self.nest -= 1;
                    if !t.rows.is_empty() {
                        out.push(Block::Table(t));
                    }
                }
                (Ns::W, "bookmarkStart") => self.bookmark(&t, out.len()),
                (Ns::W, "sectPr") => {
                    let s = read_section(x);
                    if self.doc.text_pt <= 0.0 {
                        self.doc.text_pt = s.text_pt.unwrap_or(0.0);
                    }
                }
                (Ns::W, "del" | "moveFrom" | "sdtPr" | "sdtEndPr" | "tcPr") | (Ns::Mc, "Fallback") => x.skip(),
                (Ns::M, "oMathPara") => {
                    let mut o = Out { para: Para { align: Align::Center, after: 6.0, ..Default::default() }, base: self.styles.rp.clone(), after: vec![], split: vec![], link: None };
                    self.math(x, &mut o, Raise::None, 0);
                    out.push(Block::Para(o.para));
                }
                // sdt, sdtContent, ins, customXml, smartTag, AlternateContent, Choice: what is inside counts
                _ => {}
            }
        }
    }

    fn bookmark(&mut self, t: &Tag, at: usize) {
        if self.top && self.nest == 0 && self.doc.anchors.len() < 200_000 {
            if let Some(n) = t.get("name") {
                self.doc.anchors.insert(n.into_owned(), at);
            }
        }
    }

    fn para(&mut self, x: &mut Xml, out: &mut Vec<Block>, table: &Rp) {
        let mut o = Out { para: Para::default(), base: Rp::default(), after: Vec::new(), split: Vec::new(), link: None };
        let mut ready = false;
        let (mut section, mut page_before) = (None, false);
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            if t.ns == Ns::W && t.name == "pPr" {
                let (pp, s) = read_pp(x);
                section = s;
                page_before = self.setup(&mut o, &pp, table);
                ready = true;
                continue;
            }
            if !ready {
                self.setup(&mut o, &Pp::default(), table);
                ready = true;
            }
            self.inline(x, t, &mut o, out.len());
        }
        if !ready {
            self.setup(&mut o, &Pp::default(), table);
        }
        if page_before && !out.is_empty() {
            out.push(Block::PageBreak);
        }
        out.append(&mut o.split);
        // the words of a page break or a text box alone do not need an empty line
        let only_carrier = o.para.pieces.is_empty() && o.para.marker.is_none() && (!o.after.is_empty() || matches!(out.last(), Some(Block::PageBreak)));
        if !only_carrier {
            if let Some(Block::Para(up)) = out.last_mut().filter(|b| matches!(b, Block::Para(p) if p.style == o.para.style)) {
                if up.close {
                    up.after = 0.0;
                }
                if o.para.close {
                    o.para.before = 0.0;
                }
            }
            out.push(Block::Para(o.para));
        }
        out.append(&mut o.after);
        if let Some(s) = section {
            if self.doc.text_pt <= 0.0 {
                self.doc.text_pt = s.text_pt.unwrap_or(0.0);
            }
            if !s.same_page {
                out.push(Block::PageBreak);
            }
        }
    }

    /// Puts the properties together: the document, the table, the style, the list, the paragraph itself. True — it
    /// begins a new page.
    fn setup(&mut self, o: &mut Out, own: &Pp, table: &Rp) -> bool {
        let id = own.style.clone().or_else(|| self.styles.usual.clone());
        let style = id.as_deref().and_then(|s| self.styles.get(s));
        let mut pp = self.styles.pp.clone();
        let mut rp = self.styles.rp.clone();
        rp.over(table);
        let from_style = style.as_ref().map(|s| s.pp.clone()).unwrap_or_default();
        let num = own.num.or(from_style.num).filter(|n| *n > 0);
        let level = own.num_level.or(from_style.num_level).unwrap_or(0);
        if let Some(s) = &style {
            pp.over(&s.pp);
            rp.over(&s.rp);
        }
        let mut marker = None;
        if let Some(n) = num {
            // the place of the list lies over the style when the list is named by the paragraph, and under it otherwise
            let base = self.lists.base(n, &mut self.styles);
            if let Some(l) = base.and_then(|b| self.lists.level(n, b, level)) {
                let place = Pp { left: l.pp.left, first: l.pp.first, ..Default::default() };
                pp.over(&place);
                if own.num.is_none() {
                    pp.over(&Pp { left: from_style.left, first: from_style.first, ..Default::default() });
                }
            }
            marker = self.lists.next(n, level, &mut self.styles);
        }
        pp.over(own);
        let p = &mut o.para;
        p.level = match pp.outline {
            Some(l) if l < 9 => l + 1,
            Some(_) => 0,
            None => style.as_ref().and_then(|s| s.heading).unwrap_or(0),
        };
        p.align = pp.align.unwrap_or_default();
        p.indent = pp.left.unwrap_or(0.0);
        p.first = pp.first.unwrap_or(0.0);
        p.indent_right = pp.right.unwrap_or(0.0).max(0.0);
        p.before = pp.before.unwrap_or(0.0).clamp(0.0, 60.0);
        p.after = pp.after.unwrap_or(0.0).clamp(0.0, 60.0);
        p.close = pp.close == Some(true);
        p.style = id.map_or(0, |s| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.hash(&mut h);
            h.finish()
        });
        p.back = pp.back.flatten();
        p.rule = pp.rule.unwrap_or(false);
        p.right_tab = pp.right_tab.unwrap_or(false);
        p.marker = marker;
        o.base = rp;
        pp.page_before.unwrap_or(false)
    }

    /// Something inside a paragraph: `t` was just opened.
    fn inline(&mut self, x: &mut Xml, t: Tag, o: &mut Out, at: usize) {
        match (t.ns, t.name) {
            (Ns::W, "r") => self.run(x, o),
            (Ns::W, "hyperlink") => {
                let to = match (t.get("id"), t.get("anchor")) {
                    (Some(id), a) => self.rels.get(id.as_ref()).map(|r| match a {
                        Some(a) => format!("{}#{a}", r.target),
                        None => r.target.clone(),
                    }),
                    (None, Some(a)) => Some(format!("#{a}")),
                    _ => None,
                };
                let was = o.link;
                o.link = to.and_then(|t| self.link(t)).or(was);
                self.children(x, o, at);
                o.link = was;
            }
            (Ns::W, "fldSimple") => {
                let was = o.link;
                o.link = t.get("instr").and_then(|i| self.field_target(&i)).or(was);
                self.children(x, o, at);
                o.link = was;
            }
            (Ns::W, "bookmarkStart") => {
                self.bookmark(&t, at);
                x.skip();
            }
            (Ns::M, "oMath" | "oMathPara") => self.math(x, o, Raise::None, 0),
            (Ns::W, "del" | "moveFrom" | "sdtPr" | "sdtEndPr" | "pPr") | (Ns::Mc, "Fallback") => x.skip(),
            _ => self.children(x, o, at),
        }
    }

    fn children(&mut self, x: &mut Xml, o: &mut Out, at: usize) {
        // the depth of the file is limited by the reader (400), so this cannot run out of the stack
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            if let Ev::Open(t) = ev {
                self.inline(x, t, o, at);
            }
        }
    }

    fn link(&mut self, to: String) -> Option<u32> {
        if to.is_empty() || to.len() > 8192 {
            return None;
        }
        if let Some(i) = self.link_ids.get(&to) {
            return Some(*i);
        }
        let i = self.doc.links.len() as u32;
        self.doc.links.push(to.clone());
        self.link_ids.insert(to, i);
        Some(i)
    }

    /// `HYPERLINK "address" \l "place"`; also references to a place (REF, PAGEREF … \h).
    fn field_target(&mut self, code: &str) -> Option<u32> {
        let mut words = Vec::new();
        let mut rest = code.trim();
        while !rest.is_empty() && words.len() < 20 {
            let (w, r) = match rest.strip_prefix('"') {
                Some(q) => q.split_once('"').unwrap_or((q, "")),
                None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
            };
            words.push(w);
            rest = r.trim_start();
        }
        let to = match words.first()?.to_ascii_uppercase().as_str() {
            "HYPERLINK" => {
                let place = words.iter().position(|w| *w == "\\l").and_then(|i| words.get(i + 1));
                let address = words.get(1).filter(|w| !w.starts_with('\\'));
                match (address, place) {
                    (Some(a), Some(p)) => format!("{a}#{p}"),
                    (Some(a), None) => (*a).to_owned(),
                    (None, Some(p)) => format!("#{p}"),
                    _ => return None,
                }
            }
            "REF" | "PAGEREF" if words.contains(&"\\h") => format!("#{}", words.get(1)?),
            _ => return None,
        };
        self.link(to)
    }

    fn run(&mut self, x: &mut Xml, o: &mut Out) {
        let mut rp = o.base.clone();
        let mut look = rp.look();
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            match (t.ns, t.name) {
                (Ns::W, "rPr") => {
                    let own = read_rp(x);
                    if let Some(s) = own.style.as_deref().and_then(|s| self.styles.get(s)) {
                        rp.toggle(&s.rp);
                    }
                    rp.over(&own);
                    look = rp.look();
                }
                (Ns::W, "t") => {
                    let mut s = x.text();
                    match rp.symbol {
                        Some(f @ (Symbol::Symbol | Symbol::Wingdings)) => s = s.chars().map(|c| symbol(c, f).unwrap_or(c)).collect(),
                        _ if s.contains(|c| ('\u{F020}'..='\u{F0FF}').contains(&c)) => s = s.chars().map(|c| if ('\u{F020}'..='\u{F0FF}').contains(&c) { bullet(c, Symbol::Symbol) } else { c }).collect(),
                        _ => {}
                    }
                    self.text(o, &s, look, &rp);
                }
                (Ns::W, "tab" | "ptab") => self.text(o, "\t", look, &rp),
                (Ns::W, "cr") => self.text(o, "\n", look, &rp),
                (Ns::W, "br") => match t.raw("type") {
                    Some(b"page") => self.break_page(o),
                    _ => self.text(o, "\n", look, &rp),
                },
                (Ns::W, "noBreakHyphen") => self.text(o, "\u{2011}", look, &rp),
                (Ns::W, "sym") => {
                    let f = match t.get("font").unwrap_or_default().to_lowercase() {
                        f if f.starts_with("wingdings") => Symbol::Wingdings,
                        f if f == "symbol" => Symbol::Symbol,
                        _ => Symbol::No,
                    };
                    let c = t.get("char").and_then(|c| u32::from_str_radix(&c, 16).ok()).and_then(char::from_u32);
                    if let Some(c) = c {
                        let c = symbol(c, f).unwrap_or(if ('\u{E000}'..='\u{F8FF}').contains(&c) { '□' } else { c });
                        self.text(o, &c.to_string(), look, &rp);
                    }
                }
                (Ns::W, "footnoteReference" | "endnoteReference") => {
                    let end = t.name == "endnoteReference";
                    if let Some(id) = t.get("id") {
                        self.marks.push((end, id.into_owned()));
                        let n = &mut self.counts[end as usize];
                        *n += 1;
                        let n = *n;
                        let s = if end { roman(n).to_lowercase() } else { n.to_string() };
                        self.text(o, &s, Look { raise: Raise::Super, ..look }, &rp);
                    }
                }
                (Ns::W, "fldChar") => match t.raw("fldCharType") {
                    Some(b"begin") if self.fields.len() < 100 => self.fields.push((true, String::new(), self.field_link)),
                    Some(b"separate") => {
                        let code = self.fields.last_mut().map(|f| {
                            f.0 = false;
                            std::mem::take(&mut f.1)
                        });
                        if let Some(l) = code.and_then(|c| self.field_target(&c)) {
                            self.field_link = Some(l);
                        }
                    }
                    Some(b"end") => {
                        if let Some(f) = self.fields.pop() {
                            self.field_link = f.2;
                        }
                    }
                    _ => {}
                },
                (Ns::W, "instrText") => {
                    let s = x.text();
                    if let Some(f) = self.fields.last_mut().filter(|f| f.0 && f.1.len() < 4096) {
                        f.1.push_str(&s);
                    }
                }
                (Ns::W, "drawing" | "pict" | "object") => self.drawing(x, o),
                (Ns::W, "ruby") => {} // the text and the small text above it one after another
                (Ns::W, "delText" | "delInstrText") | (Ns::Mc, "Fallback") => x.skip(),
                _ => {}
            }
        }
    }

    fn text(&mut self, o: &mut Out, s: &str, look: Look, rp: &Rp) {
        // the code of a field (“TOC \o …”) is not shown, only its result
        if s.is_empty() || rp.hidden == Some(true) || self.fields.iter().any(|f| f.0) {
            return;
        }
        let link = o.link.or(self.field_link);
        let upper;
        let s = if rp.caps == Some(true) {
            upper = s.to_uppercase();
            &upper
        } else {
            s
        };
        *self.sizes.entry((look.size * 2.0) as u32).or_default() += s.chars().count();
        if let Some(Piece::Text { text, look: l, link: k }) = o.para.pieces.last_mut() {
            if *l == look && *k == link {
                text.push_str(s);
                return;
            }
        }
        o.para.pieces.push(Piece::Text { text: s.to_owned(), look, link });
    }

    /// The paragraph so far goes to the page before.
    fn break_page(&mut self, o: &mut Out) {
        if !o.para.pieces.is_empty() {
            let p = &mut o.para;
            let head = Para { pieces: std::mem::take(&mut p.pieces), marker: p.marker.take(), ..*p };
            o.split.push(Block::Para(head));
        }
        o.split.push(Block::PageBreak);
    }

    /// A drawing: pictures, charts, text boxes. Sizes are in EMU (12700 for a point) or in CSS units (old drawings).
    fn drawing(&mut self, x: &mut Xml, o: &mut Out) {
        const EMU: f64 = 12700.0;
        let clamp = |v: f64| if v.is_finite() { v.clamp(0.0, 4000.0) as f32 } else { 0.0 };
        let (mut whole, mut own) = ((0.0_f32, 0.0_f32), (0.0_f32, 0.0_f32));
        let mut found: Vec<Piece> = Vec::new();
        let link = o.link.or(self.field_link);
        let mut click = None;
        let mut said = false;
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            match (t.ns, t.name) {
                (Ns::Wp, "extent") => whole = (clamp(t.num("cx").unwrap_or(0.0) / EMU), clamp(t.num("cy").unwrap_or(0.0) / EMU)),
                (Ns::A, "hlinkClick") => {
                    let to = t.get("id").and_then(|id| self.rels.get(id.as_ref())).map(|r| r.target.clone());
                    click = to.and_then(|t| self.link(t)).or(click);
                }
                (Ns::Pic, "pic") => own = (0.0, 0.0),
                (Ns::A, "blip") => {
                    // only what lies in the package: a linked picture (r:link) would be asked from the internet
                    let pic = t.get("embed").and_then(|id| self.picture(&id));
                    found.push(Piece::Pic { pic, width: 0.0, height: 0.0, crop: [0.0; 4], what: Drawing::Picture, link: click.or(link) });
                }
                (Ns::A, "srcRect") => {
                    let v = |n: &str| (t.num(n).unwrap_or(0.0) / 100_000.0).clamp(0.0, 0.95) as f32;
                    let c = [v("l"), v("t"), v("r"), v("b")];
                    if let Some(Piece::Pic { crop, .. }) = found.last_mut() {
                        if c[0] + c[2] < 0.98 && c[1] + c[3] < 0.98 {
                            *crop = c;
                        }
                    }
                }
                (Ns::A, "ext") if t.raw("cx").is_some() => {
                    own = (clamp(t.num("cx").unwrap_or(0.0) / EMU), clamp(t.num("cy").unwrap_or(0.0) / EMU));
                    if let Some(Piece::Pic { width, height, .. }) = found.last_mut() {
                        if *width == 0.0 {
                            (*width, *height) = own;
                        }
                    }
                }
                (Ns::V, "shape" | "rect") => {
                    let style = t.get("style").unwrap_or_default();
                    own = (css(&style, "width"), css(&style, "height"));
                }
                (Ns::V, "imagedata") => {
                    let pic = t.get("id").and_then(|id| self.picture(&id));
                    found.push(Piece::Pic { pic, width: own.0, height: own.1, crop: [0.0; 4], what: Drawing::Picture, link });
                }
                (Ns::Other, "chart") => found.push(Piece::Pic { pic: None, width: 0.0, height: 0.0, crop: [0.0; 4], what: Drawing::Chart, link: None }),
                (Ns::Other, "relIds") => found.push(Piece::Pic { pic: None, width: 0.0, height: 0.0, crop: [0.0; 4], what: Drawing::Diagram, link: None }),
                (Ns::W, "txbxContent") => {
                    if self.nest >= MAX_NEST {
                        x.skip();
                        continue;
                    }
                    self.nest += 1;
                    let fields = std::mem::take(&mut self.fields);
                    let mut inner = Vec::new();
                    self.blocks(x, &mut inner);
                    self.fields = fields;
                    self.nest -= 1;
                    said = true;
                    // an empty box is only a frame
                    if inner.iter().any(|b| !matches!(b, Block::Para(p) if p.pieces.is_empty())) {
                        o.after.append(&mut inner);
                    }
                }
                (Ns::Mc, "Fallback") => x.skip(),
                _ => {}
            }
        }
        self.doc.missing |= if found.is_empty() && !said { SHAPE } else { 0 };
        if found.iter().any(|p| matches!(p, Piece::Pic { what: Drawing::Chart | Drawing::Diagram, .. })) {
            self.doc.missing |= CHART;
        }
        let one = found.len() == 1;
        for mut p in found {
            if let Piece::Pic { width, height, .. } = &mut p {
                if (one && whole.0 > 0.0) || *width <= 0.0 || *height <= 0.0 {
                    (*width, *height) = whole;
                }
            }
            if o.para.pieces.len() < 100_000 {
                o.para.pieces.push(p);
            }
        }
    }

    fn picture(&mut self, id: &str) -> Option<u32> {
        let r = self.rels.get(id)?;
        if r.external {
            return None;
        }
        let name = r.target.clone();
        if let Some(i) = self.pic_ids.get(&name) {
            return *i;
        }
        let got = self.pack.read(&name, MAX_PIC.min(self.pic_room)).filter(|(_, cut)| !cut).map(|(b, _)| b);
        if got.is_none() && self.pack.has(&name) {
            self.doc.cut = true;
        }
        let i = got.map(|b| {
            self.pic_room -= b.len();
            self.doc.pics.push(Pic { name: name.clone(), bytes: b.into() });
            self.doc.pics.len() as u32 - 1
        });
        self.pic_ids.insert(name, i);
        i
    }

    /// A formula in one line: fractions with “/”, roots with “√”, indexes raised and lowered.
    fn math(&mut self, x: &mut Xml, o: &mut Out, raise: Raise, deep: u32) {
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            if t.ns != Ns::M {
                x.skip();
                continue;
            }
            // brackets only where the part is longer than one sign
            let part = |me: &mut Self, x: &mut Xml, o: &mut Out, raise: Raise, brackets: bool| {
                let mut inner = Out { para: Para::default(), base: o.base.clone(), after: vec![], split: vec![], link: o.link };
                if deep < 40 {
                    me.math(x, &mut inner, raise, deep + 1);
                } else {
                    x.skip();
                }
                let n: usize = inner.para.pieces.iter().map(|p| if let Piece::Text { text, .. } = p { text.chars().count() } else { 2 }).sum();
                let b = brackets && n > 1 && raise == Raise::None;
                if b {
                    me.sign(o, "(", raise);
                }
                o.para.pieces.append(&mut inner.para.pieces);
                if b {
                    me.sign(o, ")", raise);
                }
            };
            match t.name {
                "t" => {
                    let s = x.text();
                    let look = Look { italic: s.chars().any(char::is_alphabetic), raise, bold: false, ..o.base.look() };
                    let rp = o.base.clone();
                    self.text(o, &s, look, &rp);
                }
                "num" | "den" => {
                    if t.name == "den" {
                        self.sign(o, "/", raise);
                    }
                    part(self, x, o, raise, true);
                }
                "sup" => part(self, x, o, if raise == Raise::None { Raise::Super } else { raise }, false),
                "sub" | "lim" => part(self, x, o, if raise == Raise::None { Raise::Sub } else { raise }, false),
                "deg" => part(self, x, o, Raise::Super, false),
                "rad" => {
                    // the degree comes before the sign of the root, what is under it after
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        match t.name {
                            "deg" => part(self, x, o, Raise::Super, false),
                            "e" => {
                                self.sign(o, "√", raise);
                                part(self, x, o, raise, true);
                            }
                            _ => x.skip(),
                        }
                    }
                }
                "nary" | "d" => {
                    let kind = t.name;
                    let (mut open, mut close, mut sep) = if kind == "d" { ("(".to_owned(), ")".to_owned(), "|".to_owned()) } else { ("∫".to_owned(), String::new(), String::new()) };
                    let (mut begun, mut first) = (false, true);
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(t) = ev else { continue };
                        match t.name {
                            "naryPr" | "dPr" => {}
                            "chr" | "begChr" => open = t.get("val").unwrap_or_default().chars().take(4).collect(),
                            "endChr" => close = t.get("val").unwrap_or_default().chars().take(4).collect(),
                            "sepChr" => sep = t.get("val").unwrap_or_default().chars().take(4).collect(),
                            "sub" | "sup" | "e" => {
                                if !std::mem::replace(&mut begun, true) {
                                    self.sign(o, &open, raise);
                                }
                                match t.name {
                                    "sub" => part(self, x, o, Raise::Sub, false),
                                    "sup" => part(self, x, o, Raise::Super, false),
                                    _ => {
                                        if kind == "d" && !std::mem::replace(&mut first, false) {
                                            self.sign(o, &sep, raise);
                                        }
                                        part(self, x, o, raise, false);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    self.sign(o, &close, raise);
                }
                // rows of a matrix or of a system of equations
                "mr" | "eqArr" => {
                    part(self, x, o, raise, false);
                    self.sign(o, "; ", raise);
                }
                "func" | "fName" | "e" | "f" | "sSup" | "sSub" | "sSubSup" | "sPre" | "acc" | "bar" | "box" | "borderBox" | "groupChr" | "limLow" | "limUpp" | "m" | "oMath" | "r" | "phant" => {
                    part(self, x, o, raise, false)
                }
                _ => x.skip(),
            }
        }
    }

    fn sign(&mut self, o: &mut Out, s: &str, raise: Raise) {
        let rp = o.base.clone();
        self.text(o, s, Look { raise, bold: false, ..rp.look() }, &rp);
    }

    fn table(&mut self, x: &mut Xml) -> Table {
        let mut t = Table::default();
        let mut lines = Lines::default();
        let mut style: Option<Arc<Style>> = None;
        // which special rows and columns of the style are in use
        let (mut head_look, mut col_look, mut bands) = (true, false, true);
        // cell above in every column, for cells joined downwards: column → (row, cell)
        let mut open: HashMap<usize, (usize, usize)> = HashMap::new();
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(tag) = ev else { continue };
            match (tag.ns, tag.name) {
                (Ns::W, "tblPr") => {
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(p) = ev else { continue };
                        match p.name {
                            "tblStyle" => style = p.get("val").and_then(|s| self.styles.get(&s)),
                            "jc" => t.align = align(p.raw("val")),
                            "tblBorders" => lines = read_borders(x),
                            "tblLook" => {
                                let bits = p.get("val").and_then(|v| u32::from_str_radix(&v, 16).ok());
                                head_look = p.flag("firstRow").or(bits.map(|b| b & 0x20 != 0)).unwrap_or(true);
                                col_look = p.flag("firstColumn").or(bits.map(|b| b & 0x80 != 0)).unwrap_or(false);
                                bands = !p.flag("noHBand").or(bits.map(|b| b & 0x200 != 0)).unwrap_or(false);
                            }
                            _ => x.skip(),
                        }
                    }
                }
                (Ns::W, "gridCol") => {
                    if t.cols.len() < 1000 {
                        t.cols.push(length(&tag, "w").unwrap_or(0.0).max(0.0));
                    }
                }
                (Ns::W, "tblGridChange") | (Ns::Mc, "Fallback") => x.skip(),
                (Ns::W, "tr") => {
                    let ri = t.rows.len();
                    let mut row = Row::default();
                    let mut col = 0;
                    let mut gone = false;
                    let d = x.depth();
                    while let Some(ev) = x.inside(d) {
                        let Ev::Open(tag) = ev else { continue };
                        match (tag.ns, tag.name) {
                            (Ns::W, "trPr") => {
                                let d = x.depth();
                                while let Some(ev) = x.inside(d) {
                                    let Ev::Open(p) = ev else { continue };
                                    match p.name {
                                        "gridBefore" => col = p.num("val").unwrap_or(0.0).clamp(0.0, 999.0) as usize,
                                        "tblHeader" => row.head = on(&p),
                                        "del" => gone = true,
                                        "trPrChange" => x.skip(),
                                        _ => {}
                                    }
                                }
                            }
                            (Ns::W, "tc") => {
                                let first_row = head_look && ri == 0;
                                let mut rp = Rp::default();
                                let mut back = None;
                                if let Some(s) = &style {
                                    let mut add = |t: &Tp| {
                                        rp.over(&t.rp);
                                        back = t.back.or(back);
                                    };
                                    add(&Tp { rp: s.rp.clone(), ..Default::default() });
                                    add(&s.whole);
                                    if bands && !first_row && (ri + !head_look as usize) % 2 == 1 {
                                        add(&s.band);
                                    }
                                    if col_look && col == 0 {
                                        add(&s.first_col);
                                    }
                                    if first_row {
                                        add(&s.first_row);
                                    }
                                }
                                let (mut cell, joined) = self.cell(x, &rp);
                                cell.back = cell.back.or(back.flatten());
                                cell.col = col;
                                let span = cell.cols;
                                if col + span > 1000 {
                                    continue;
                                }
                                match joined {
                                    // a continued cell belongs to the one above
                                    Some(false) if open.contains_key(&col) => {
                                        if let Some((r, c)) = open.get(&col) {
                                            if let Some(up) = t.rows.get_mut(*r).and_then(|r| r.cells.get_mut(*c)) {
                                                up.rows = ri - r + 1;
                                            }
                                        }
                                    }
                                    j => {
                                        open.remove(&col);
                                        if j.is_some() {
                                            open.insert(col, (ri, row.cells.len()));
                                        }
                                        row.cells.push(cell);
                                    }
                                }
                                col += span;
                            }
                            (Ns::W, "tblPrEx" | "sdtPr" | "sdtEndPr") | (Ns::Mc, "Fallback") => x.skip(),
                            _ => {}
                        }
                    }
                    if gone {
                        open.clear();
                    } else {
                        while t.cols.len() < col {
                            t.cols.push(0.0);
                        }
                        t.rows.push(row);
                    }
                }
                _ => {}
            }
        }
        // rows that were joined over the end
        let n = t.rows.len();
        for (i, r) in t.rows.iter_mut().enumerate() {
            for c in &mut r.cells {
                c.rows = c.rows.clamp(1, n - i);
            }
        }
        let mut all = Lines::default();
        if let Some(s) = &style {
            over(&mut all, &s.lines);
            over(&mut all, &s.whole.lines);
        }
        over(&mut all, &lines);
        t.lines = all.map(|l| l.flatten());
        if let Some(s) = style.filter(|_| head_look) {
            let (l, last) = (s.first_row.lines, t.cols.len());
            for c in t.rows.first_mut().into_iter().flat_map(|r| &mut r.cells) {
                let here = [l[0], if c.col == 0 { l[1] } else { l[5] }, l[2], if c.col + c.cols >= last { l[3] } else { l[5] }];
                for (own, l) in c.lines.iter_mut().zip(here) {
                    *own = own.or(l);
                }
            }
        }
        t
    }

    /// A cell and how it is joined with the one above: Some(true) — begins, Some(false) — goes on.
    fn cell(&mut self, x: &mut Xml, rp: &Rp) -> (Cell, Option<bool>) {
        let mut c = Cell { cols: 1, rows: 1, ..Default::default() };
        let mut joined = None;
        let d = x.depth();
        // properties come first and only once: the rest are blocks
        let mut src = Vec::new();
        while let Some(ev) = x.inside(d) {
            let Ev::Open(t) = ev else { continue };
            if (t.ns, t.name) == (Ns::W, "tcPr") {
                let d = x.depth();
                while let Some(ev) = x.inside(d) {
                    let Ev::Open(p) = ev else { continue };
                    match p.name {
                        "gridSpan" => c.cols = p.num("val").unwrap_or(1.0).clamp(1.0, 1000.0) as usize,
                        "vMerge" => joined = Some(p.raw("val") == Some(b"restart")),
                        "shd" => c.back = shade(&p),
                        "vAlign" => {
                            c.valign = match p.raw("val") {
                                Some(b"center") => 1,
                                Some(b"bottom") => 2,
                                _ => 0,
                            }
                        }
                        "tcBorders" => {
                            let l = read_borders(x);
                            c.lines = [l[0], l[1], l[2], l[3]];
                            continue;
                        }
                        _ => {}
                    }
                    x.skip();
                }
                continue;
            }
            // one block at a time through the same reader
            match (t.ns, t.name) {
                (Ns::W, "p") if self.paras < MAX_PARAS => {
                    self.paras += 1;
                    self.para(x, &mut src, rp);
                }
                (Ns::W, "p") => {
                    self.doc.cut = true;
                    x.skip();
                }
                (Ns::W, "tbl") if self.nest < MAX_NEST => {
                    self.nest += 1;
                    let t = self.table(x);
                    self.nest -= 1;
                    if !t.rows.is_empty() {
                        src.push(Block::Table(t));
                    }
                }
                (Ns::W, "tbl" | "del" | "moveFrom" | "sdtPr" | "sdtEndPr") | (Ns::Mc, "Fallback") => x.skip(),
                _ => {}
            }
        }
        // the empty paragraph Word demands after a table in a cell
        if src.len() > 1 && matches!(src.last(), Some(Block::Para(p)) if p.pieces.is_empty()) && matches!(src.get(src.len() - 2), Some(Block::Table(_))) {
            src.pop();
        }
        src.retain(|b| !matches!(b, Block::PageBreak));
        c.blocks = src;
        (c, joined)
    }

    fn read_notes(&mut self, b: &[u8], end: bool) {
        let mut found: HashMap<String, Vec<Block>> = HashMap::new();
        let wanted: HashSet<String> = self.marks.iter().filter(|m| m.0 == end).map(|m| m.1.clone()).collect();
        let mut x = Xml::new(b);
        while let Some(ev) = x.next() {
            let Ev::Open(t) = ev else { continue };
            if t.ns == Ns::W && (t.name == "footnote" || t.name == "endnote") {
                let id = t.get("id").unwrap_or_default().into_owned();
                if !wanted.contains(&id) {
                    x.skip();
                    continue;
                }
                let mut blocks = Vec::new();
                self.fields.clear();
                self.field_link = None;
                self.blocks(&mut x, &mut blocks);
                found.insert(id, blocks);
            }
        }
        let ids: Vec<String> = self.marks.iter().filter(|m| m.0 == end).map(|m| m.1.clone()).collect();
        for (i, id) in ids.into_iter().enumerate() {
            let n = i as i32 + 1;
            if let Some(blocks) = found.remove(&id) {
                self.doc.notes.push(Note { mark: if end { roman(n).to_lowercase() } else { n.to_string() }, blocks });
            }
        }
    }
}

impl Para {
    /// Parts of about so many letters, for a view that lays out one paragraph at a time.
    pub fn split(self, letters: usize) -> Vec<Para> {
        let Para { pieces, marker, before, after, .. } = self;
        let next = |first: bool| Para { pieces: Vec::new(), marker: None, before: 0.0, after: 0.0, first: if first { self.first } else { 0.0 }, ..self };
        let mut out = vec![next(true)];
        let mut have = 0;
        for p in pieces {
            let mut p = Some(p);
            while let Some(now) = p.take() {
                let now = match now {
                    Piece::Text { mut text, look, link } => {
                        // at a space when there is one near, else at any letter
                        let room = letters.saturating_sub(have).max(1);
                        if let Some((at, _)) = text.char_indices().nth(room) {
                            let at = text[at..].char_indices().take(200).find(|c| c.1.is_whitespace()).map_or(at, |c| at + c.0 + c.1.len_utf8());
                            let rest = text.split_off(at);
                            if !rest.is_empty() {
                                p = Some(Piece::Text { text: rest, look, link });
                            }
                        }
                        have += text.chars().count();
                        Piece::Text { text, look, link }
                    }
                    pic => pic,
                };
                if let Some(o) = out.last_mut() {
                    o.pieces.push(now);
                }
                if have >= letters {
                    out.push(next(false));
                    have = 0;
                }
            }
        }
        if out.len() > 1 && out.last().is_some_and(|o| o.pieces.is_empty()) {
            out.pop();
        }
        if let Some(o) = out.first_mut() {
            o.marker = marker;
            o.before = before;
        }
        if let Some(o) = out.last_mut() {
            o.after = after;
        }
        out
    }
}

impl Doc {
    /// The whole text, for searching and for tests.
    #[cfg(test)]
    pub fn plain(&self) -> String {
        fn add(blocks: &[Block], s: &mut String) {
            for b in blocks {
                match b {
                    Block::Para(p) => {
                        if let Some(m) = &p.marker {
                            s.push_str(m);
                            s.push(' ');
                        }
                        for p in &p.pieces {
                            if let Piece::Text { text, .. } = p {
                                s.push_str(text);
                            }
                        }
                        s.push('\n');
                    }
                    Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| add(&c.blocks, s)),
                    Block::PageBreak => {}
                }
            }
        }
        let mut s = String::new();
        add(&self.blocks, &mut s);
        for n in &self.notes {
            add(&n.blocks, &mut s);
        }
        s
    }
}

/// “width:12.5pt” in the style of an old drawing.
fn css(style: &str, name: &str) -> f32 {
    let v = style.split(';').filter_map(|p| p.split_once(':')).find(|(k, _)| k.trim() == name).map_or("", |(_, v)| v.trim());
    let unit = |u: &str, k: f32| v.strip_suffix(u).and_then(|n| n.trim().parse::<f32>().ok()).map(|n| n * k);
    let pt = unit("pt", 1.0).or_else(|| unit("px", 0.75)).or_else(|| unit("in", 72.0)).or_else(|| unit("cm", 28.35)).or_else(|| unit("mm", 2.835)).unwrap_or(0.0);
    if pt.is_finite() { pt.clamp(0.0, 4000.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::ooxml::tests::pack;

    const HEAD: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:body>"#;

    fn build(body: &str, more: &[(&str, &str)]) -> Vec<u8> {
        let doc = format!("{HEAD}{body}</w:body></w:document>");
        let rel = |id: &str, kind: &str, to: &str| format!(r#"<Relationship Id="{id}" Type="http://x/{kind}" Target="{to}"/>"#);
        let rels = format!(
            r#"<Relationships>{}{}{}{}{}<Relationship Id="ext" Type="http://x/hyperlink" Target="https://example.org/?a=1&amp;b=2" TargetMode="External"/><Relationship Id="far" Type="http://x/image" Target="\\server\x.png" TargetMode="External"/></Relationships>"#,
            rel("s", "styles", "styles.xml"), rel("n", "numbering", "numbering.xml"), rel("f", "footnotes", "footnotes.xml"), rel("e", "endnotes", "endnotes.xml"), rel("pic", "image", "media/a.png")
        );
        let mut parts = vec![("[Content_Types].xml", "<Types/>".as_bytes()), ("word/document.xml", doc.as_bytes()), ("word/_rels/document.xml.rels", rels.as_bytes())];
        parts.extend(more.iter().map(|(n, b)| (*n, b.as_bytes())));
        pack(&parts)
    }

    fn paras(d: &Doc) -> Vec<&Para> {
        d.blocks.iter().filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None }).collect()
    }

    fn text(p: &Para) -> String {
        p.pieces.iter().filter_map(|p| if let Piece::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect()
    }

    fn look(p: &Para, i: usize) -> Look {
        match &p.pieces[i] {
            Piece::Text { look, .. } => *look,
            _ => panic!(),
        }
    }

    #[test]
    fn runs_and_links() {
        let d = parse(&build(
            r#"<w:p><w:r><w:rPr><w:b/><w:i w:val="0"/><w:sz w:val="28"/><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">Привіт </w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/><w:highlight w:val="yellow"/></w:rPr><w:t>2</w:t><w:tab/><w:br/></w:r><w:hyperlink r:id="ext"><w:r><w:t>тут</w:t></w:r></w:hyperlink></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK \l "місце" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>сюди</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>!</w:t></w:r></w:p>
            <w:p><w:bookmarkStart w:id="1" w:name="місце"/><w:ins><w:r><w:t>додано</w:t></w:r></w:ins><w:del><w:r><w:delText>стерто</w:delText></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>сховано</w:t></w:r></w:p>"#,
            &[],
        ))
        .unwrap();
        let p = paras(&d);
        assert_eq!(p.len(), 3);
        assert_eq!(text(p[0]), "Привіт 2\t\nтут");
        let l = look(p[0], 0);
        assert!(l.bold && !l.italic && l.size == 14.0 && l.color == Some([255, 0, 0]));
        assert_eq!((look(p[0], 1).raise, look(p[0], 1).back), (Raise::Super, Some([255, 255, 0])));
        assert_eq!(d.links, ["https://example.org/?a=1&b=2", "#місце"]);
        assert!(matches!(&p[1].pieces[0], Piece::Text { link: Some(1), .. }) && matches!(&p[1].pieces[1], Piece::Text { link: None, .. }));
        assert_eq!(text(p[2]), "додано");
        assert_eq!(d.anchors["місце"], 2);
    }

    #[test]
    fn styles_and_headings() {
        let styles = r#"<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160"/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
            <w:style w:type="paragraph" w:styleId="Мій"><w:name w:val="Мій заголовок"/><w:basedOn w:val="1"/><w:pPr><w:jc w:val="center"/><w:outlineLvl w:val="1"/></w:pPr></w:style>
            <w:style w:type="character" w:styleId="s"><w:rPr><w:b/><w:i/></w:rPr></w:style>
            <w:style w:type="paragraph" w:styleId="r1"><w:basedOn w:val="r2"/></w:style><w:style w:type="paragraph" w:styleId="r2"><w:basedOn w:val="r1"/></w:style></w:styles>"#;
        let d = parse(&build(
            r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>Раз</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Мій"/></w:pPr><w:r><w:rPr><w:rStyle w:val="s"/></w:rPr><w:t>Два</w:t></w:r></w:p><w:p><w:r><w:t>звичайний текст</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="r1"/></w:pPr></w:p>"#,
            &[("word/styles.xml", styles)],
        ))
        .unwrap();
        let p = paras(&d);
        assert_eq!((p[0].level, p[1].level, p[2].level), (1, 2, 0));
        assert_eq!((p[1].align, p[1].after), (Align::Center, 8.0));
        assert!(look(p[0], 0).bold && !look(p[1], 0).bold && look(p[1], 0).italic);
        assert_eq!((look(p[1], 0).size, d.body_pt), (16.0, 12.0));
    }

    #[test]
    fn lists() {
        let lvl = |i: u8, f: &str, t: &str| format!(r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{f}"/><w:lvlText w:val="{t}"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>"#);
        let num = format!(
            r#"<w:numbering><w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:abstractNum w:abstractNumId="1">{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride></w:num></w:numbering>"#,
            lvl(0, "upperRoman", "%1."), lvl(1, "russianLower", "%1.%2)"), lvl(0, "bullet", "\u{F0B7}")
        );
        let item = |n: u8, l: u8| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{l}"/><w:numId w:val="{n}"/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
        let body: String = [(1, 0), (1, 1), (1, 1), (1, 0), (1, 1), (2, 0), (3, 0), (3, 0), (9, 0), (0, 0)].map(|(n, l)| item(n, l)).concat();
        let d = parse(&build(&body, &[("word/numbering.xml", &num)])).unwrap();
        let m: Vec<_> = paras(&d).iter().map(|p| p.marker.clone().unwrap_or_default()).collect();
        assert_eq!(m, ["I.", "I.а)", "I.б)", "II.", "II.а)", "•", "VII.", "VIII.", "", ""]);
        assert_eq!((paras(&d)[0].indent, paras(&d)[0].first), (36.0, -18.0));
        assert_eq!([number(27, "lowerLetter"), number(1994, "upperRoman"), number(4, "decimalZero")], ["aa", "MCMXCIV", "04"]);
    }

    #[test]
    fn tables() {
        let c = |pr: &str, t: &str| format!("<w:tc><w:tcPr>{pr}</w:tcPr><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="single"/><w:bottom w:val="nil"/><w:insideH w:val="single" w:color="7F7F7F"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr><w:trPr><w:del/></w:trPr>{}</w:tr></w:tbl>"#,
            c(r#"<w:vMerge w:val="restart"/>"#, "A"), c(r#"<w:gridSpan w:val="2"/><w:shd w:fill="00FF00"/><w:tcBorders><w:bottom w:val="nil"/></w:tcBorders>"#, "B"), c("<w:vMerge/>", ""), c("", "C"), c("", "D"), c("", "стерто")
        );
        let d = parse(&build(&body, &[])).unwrap();
        let Block::Table(t) = &d.blocks[0] else { panic!() };
        assert_eq!((t.rows.len(), &t.cols[..]), (2, &[50.0, 100.0, 150.0][..]));
        assert_eq!(t.lines, [Some(None), None, None, None, Some(Some([127, 127, 127])), None]);
        assert_eq!((t.rows[0].cells[0].lines, t.rows[0].cells[1].lines), ([None; 4], [None, None, Some(None), None]));
        let a = &t.rows[0].cells;
        assert_eq!((a[0].rows, a[1].col, a[1].cols, a[1].back), (2, 1, 2, Some([0, 255, 0])));
        assert_eq!(t.rows[1].cells.iter().map(|c| c.col).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn pictures_notes_breaks() {
        let body = r#"<w:p><w:r><w:t>до</w:t><w:br w:type="page"/><w:t>після</w:t><w:footnoteReference w:id="5"/></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><a:blip r:embed="pic"/><a:srcRect l="10000"/></wp:inline></w:drawing></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="12700" cy="12700"/><a:blip r:link="far" r:embed="far"/></wp:inline></w:drawing></w:r></w:p><w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing><w:txbxContent><w:p><w:r><w:t>у рамці</w:t></w:r></w:p></w:txbxContent></w:drawing></mc:Choice><mc:Fallback><w:pict><w:txbxContent><w:p><w:r><w:t>у рамці</w:t></w:r></w:p></w:txbxContent></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#;
        let notes = r#"<w:footnotes><w:footnote w:id="-1"><w:p/></w:footnote><w:footnote w:id="5"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>виноска</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let d = parse(&build(body, &[("word/footnotes.xml", notes), ("word/media/a.png", "\u{89}PNG")])).unwrap();
        assert!(matches!(d.blocks[..], [Block::Para(_), Block::PageBreak, Block::Para(_), Block::Para(_), Block::Para(_), Block::Para(_)]), "{:?}", d.blocks);
        assert_eq!(d.plain(), "до\nпісля1\n\n\nу рамці\nвиноска\n");
        assert_eq!(d.notes[0].mark, "1");
        let p = paras(&d);
        assert!(matches!(p[2].pieces[0], Piece::Pic { pic: Some(0), width: 100.0, height: 50.0, crop, .. } if crop[0] == 0.1));
        // an address outside is not a picture
        assert!(matches!(p[3].pieces[0], Piece::Pic { pic: None, .. }));
        assert_eq!(d.pics.len(), 1);
    }

    #[test]
    fn formulas() {
        let r = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
        let body = format!(
            "<w:p><m:oMath><m:f><m:num>{}</m:num><m:den>{}</m:den></m:f><m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup><m:rad><m:radPr/><m:deg/><m:e>{}</m:e></m:rad><m:nary><m:naryPr><m:chr m:val=\"∑\"/></m:naryPr><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:nary><m:d><m:e>{}</m:e></m:d></m:oMath></w:p>",
            r("a+b"), r("c"), r("x"), r("2"), r("yz"), r("i"), r("n"), r("q"), r("w")
        );
        let d = parse(&build(&body, &[])).unwrap();
        let p = paras(&d);
        assert_eq!(text(p[0]), "(a+b)/cx2√(yz)∑inq(w)");
        assert!(p[0].pieces.iter().any(|p| matches!(p, Piece::Text { text, look, .. } if text == "2" && look.raise == Raise::Super)));
    }

    #[test]
    fn faults() {
        assert!(parse(b"").unwrap().blocks.is_empty());
        assert_eq!(parse(b"{\\rtf1 hello}").err(), Some(Fault::Damaged));
        assert_eq!(parse(&pack(&[("a.txt", b"x")])).err(), Some(Fault::NotThis));
        assert_eq!(parse(&pack(&[("xl/workbook.xml", b"<workbook/>")])).err(), Some(Fault::NotThis));
        assert_eq!(parse(&pack(&[("word/document.xml", b"<x")])).err(), Some(Fault::Damaged));
    }

    /// Files torn and changed at any place must not bring the program down.
    #[test]
    fn damaged_text() {
        let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="99"/><w:numId w:val="-5"/></w:numPr><w:ind w:left="1e300" w:firstLine="NaN"/></w:pPr><w:r><w:sym w:font="Symbol" w:char="F0b7"/><w:t>Їжак</w:t></w:r></w:p><w:tbl><w:tr><w:trPr><w:gridBefore w:val="9e99"/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="-3"/><w:vMerge/></w:tcPr></w:tc></w:tr></w:tbl><m:oMath><m:d><m:e/></m:d></m:oMath>"#;
        let doc = format!("{HEAD}{body}</w:body></w:document>");
        for i in 0..doc.len() {
            let _ = parse(&pack(&[("word/document.xml", &doc.as_bytes()[..i])]));
            let mut b = doc.clone().into_bytes();
            b[i] = b"<>/\"&=\xff0"[i % 8];
            let _ = parse(&pack(&[("word/document.xml", &b)]));
        }
        // in 2 MB of stack, as a usual thread has
        let deep = "<w:tbl><w:tr><w:tc>".repeat(20_000);
        let boxes = "<w:p><w:r><w:pict><w:txbxContent>".repeat(20_000);
        let links = format!("<w:p>{}", "<w:hyperlink>".repeat(20_000));
        let sums = format!("<w:p><m:oMath>{}", "<m:e><m:d>".repeat(20_000));
        for s in [deep, boxes, links, sums] {
            let z = pack(&[("word/document.xml", format!("{HEAD}{s}").as_bytes())]);
            std::thread::Builder::new().stack_size(2 << 20).spawn(move || parse(&z).unwrap().cut).unwrap().join().unwrap();
        }
    }
}
