//! Documents of Word 97–2003 (.doc) written anew as .docx (MS-DOC): text, looks, styles, lists, tables, notes, pictures, text
//! boxes. Of Word 6 and 95 only the text is read.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use super::escher::{self, Shape};
use super::{by_page, cut, esc, hex, i16_at, i32_at, u16_at, u32_at, utf16, Cfb, Fault, Pack};

const MAX_TEXT: usize = 40_000_000;
const MAX_DEEP: usize = 6;
const MAX_PICS: usize = 5000;
/// Bytes copied for the looks of paragraphs and for pictures: many of them may name one place of the file.
const MAX_COPIES: usize = 512 << 20;
/// Boxes of text inside of boxes.
const MAX_BOXES: usize = 12;

/// A run of the text with the same record of looks: from, to (places in the file), the looks.
type Marks = Vec<(u32, u32, Vec<u8>)>;

struct Style {
    kind: u8,
    base: u16,
    name: String,
    para: Vec<u8>,
    chars: Vec<u8>,
}

struct Piece {
    /// The first letter and the one after the last.
    from: usize,
    to: usize,
    fc: u32,
    wide: bool,
    more: Vec<u8>,
}

struct Doc<'a> {
    main: Vec<u8>,
    table: Vec<u8>,
    data: Vec<u8>,
    fib: Vec<u8>,
    text: Vec<u16>,
    pieces: Vec<Piece>,
    chpx: Marks,
    papx: Marks,
    fonts: Vec<String>,
    styles: Vec<Style>,
    blips: Vec<Option<(&'static str, Vec<u8>)>>,
    shapes: HashMap<u32, Shape>,
    /// Letter → the shape and its size in twips.
    anchors: HashMap<usize, (u32, i32, i32)>,
    /// Marks of notes: letter → (an endnote, its number).
    notes: HashMap<usize, (bool, usize)>,
    sections: HashMap<usize, String>,
    boxes: Vec<(usize, usize)>,
    pack: &'a mut Pack,
    rels: Vec<(String, &'static str, String)>,
    made: HashMap<String, String>,
    codes: Vec<bool>,
    left: std::cell::Cell<usize>,
    /// How many boxes we are in, and which ones have been shown.
    inside: usize,
    shown: std::collections::HashSet<usize>,
}

/// One paragraph: its letters (with the mark at the end) and its looks.
struct Para {
    from: usize,
    to: usize,
    style: u16,
    looks: Vec<u8>,
    deep: usize,
    /// The paragraph that ends a row and says how it looks.
    row: bool,
    cell: bool,
}

/// The changes of a record: what is changed, and to what.
fn sprms(b: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at + 2 > b.len() {
            return None;
        }
        let op = u16_at(b, at);
        at += 2;
        let (skip, len) = match op >> 13 {
            0 | 1 => (0, 1),
            2 | 4 | 5 => (0, 2),
            3 => (0, 4),
            7 => (0, 3),
            _ if op == 0xD608 => (2, (u16_at(b, at) as usize).saturating_sub(1)),
            _ if op == 0xC615 && b.get(at) == Some(&255) => {
                let n = b.get(at + 1).copied().unwrap_or(0) as usize * 4;
                let m = b.get(at + 2 + n).copied().unwrap_or(0) as usize * 3;
                (1, 2 + n + m)
            }
            _ => (1, b.get(at).copied().unwrap_or(0) as usize),
        };
        let r = cut(b, at + skip, len);
        at += skip + len;
        Some((op, r))
    })
}

fn last(b: &[u8], op: u16) -> Option<&[u8]> {
    sprms(b).filter(|s| s.0 == op).last().map(|s| s.1)
}

fn on(b: &[u8], op: u16) -> bool {
    last(b, op).is_some_and(|v| v.first().is_some_and(|v| *v != 0))
}

const INKS: [[u8; 3]; 17] = [
    [0, 0, 0], [0, 0, 0], [0, 0, 255], [0, 255, 255], [0, 255, 0], [255, 0, 255], [255, 0, 0], [255, 255, 0], [255, 255, 255], [0, 0, 128], [0, 128, 128], [0, 128, 0], [128, 0, 128], [128, 0, 0], [128, 128, 0], [128, 128, 128],
    [192, 192, 192],
];

/// None — the colour of the system.
fn ico(i: u8) -> Option<[u8; 3]> {
    INKS.get(i as usize).filter(|_| i > 0).copied()
}

fn cv(b: &[u8]) -> Option<[u8; 3]> {
    match b {
        [r, g, b, 0, ..] => Some([*r, *g, *b]),
        _ => None,
    }
}

/// The colour a shade gives: a pattern is a mixture of its two colours.
fn shade(kind: u16, fore: Option<[u8; 3]>, back: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let part = match kind {
        0 => return back,
        1 => 1.0,
        2..=13 => [0.05, 0.1, 0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.7, 0.75, 0.8, 0.9][kind as usize - 2],
        14..=25 => 0.5,
        35..=62 => [0.025, 0.075, 0.125, 0.15, 0.175, 0.225, 0.275, 0.325, 0.35, 0.375, 0.425, 0.45, 0.475, 0.525, 0.55, 0.575, 0.625, 0.65, 0.675, 0.725, 0.775, 0.825, 0.85, 0.875, 0.925, 0.95, 0.975, 0.97][kind as usize - 35],
        _ => return back,
    };
    let (f, b) = (fore.unwrap_or([0; 3]), back.unwrap_or([255; 3]));
    Some([0, 1, 2].map(|i| (f[i] as f32 * part + b[i] as f32 * (1.0 - part)).round() as u8))
}

/// A shade by its record of ten bytes, or of two.
fn shade_of(b: &[u8]) -> Option<[u8; 3]> {
    if b.len() >= 10 {
        shade(u16_at(b, 8), cv(b), cv(cut(b, 4, 4)))
    } else {
        let v = u16_at(b, 0);
        if v == 0xFFFF { None } else { shade(v >> 10, ico((v & 31) as u8), ico((v >> 5 & 31) as u8)) }
    }
}

fn shd(c: Option<[u8; 3]>) -> String {
    format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", c.map_or("auto".into(), hex))
}

/// A line by its record of eight bytes, or of four; None — nothing is said.
fn line(b: &[u8], name: &str) -> Option<String> {
    let (width, kind, color) = if b.len() >= 8 { (b[4], b[5], cv(b)) } else { (*b.first()?, *b.get(1)?, ico(b.get(2)? & 31)) };
    if kind == 255 {
        return None;
    }
    if kind == 0 {
        return Some(format!("<w:{name} w:val=\"nil\"/>"));
    }
    let kind = match kind {
        2 => "thick",
        3 | 10..=19 => "double",
        6 => "dotted",
        7 | 22 => "dashed",
        8 => "dotDash",
        9 => "dotDotDash",
        _ => "single",
    };
    Some(format!("<w:{name} w:val=\"{kind}\" w:sz=\"{width}\" w:color=\"{}\"/>", color.map_or("auto".into(), hex)))
}

fn number_format(n: u8) -> &'static str {
    match n {
        1 => "upperRoman",
        2 => "lowerRoman",
        3 => "upperLetter",
        4 => "lowerLetter",
        22 => "decimalZero",
        23 => "bullet",
        58 => "russianLower",
        59 => "russianUpper",
        255 => "none",
        _ => "decimal",
    }
}

impl Doc<'_> {
    /// A place in the table stream and its length, by its number in the head of the file.
    fn at(&self, i: usize) -> (usize, usize) {
        (u32_at(&self.fib, 154 + i * 8) as usize, u32_at(&self.fib, 158 + i * 8) as usize)
    }

    /// Whether `n` more bytes may be copied.
    fn spend(&self, n: usize) -> bool {
        let ok = self.left.get() >= n;
        self.left.set(self.left.get().saturating_sub(n));
        ok
    }

    fn part(&self, i: usize) -> &[u8] {
        let (at, len) = self.at(i);
        cut(&self.table, at, len)
    }

    /// Letters of a table of places, and what stands with each.
    fn places(&self, i: usize, size: usize) -> Vec<(usize, Vec<u8>)> {
        let b = self.part(i);
        let n = b.len().saturating_sub(4) / (4 + size);
        (0..=n).filter(|_| !b.is_empty()).map(|k| (u32_at(b, k * 4) as usize, cut(b, (n + 1) * 4 + k * size, if k < n { size } else { 0 }).to_vec())).collect()
    }

    fn read_text(&mut self) {
        let clx = self.part(33).to_vec();
        let mut at = 0;
        let mut more: Vec<Vec<u8>> = Vec::new();
        while clx.get(at) == Some(&1) {
            let n = u16_at(&clx, at + 1) as usize;
            more.push(cut(&clx, at + 3, n).to_vec());
            at += 3 + n;
        }
        if clx.get(at) != Some(&2) {
            return;
        }
        let b = cut(&clx, at + 5, u32_at(&clx, at + 1) as usize).to_vec();
        let n = b.len().saturating_sub(4) / 12;
        for i in 0..n {
            let (from, to) = (u32_at(&b, i * 4) as usize, u32_at(&b, i * 4 + 4) as usize);
            let p = cut(&b, (n + 1) * 4 + i * 8, 8);
            // pieces go on one after another
            if from != self.text.len() || to <= from || self.text.len() > MAX_TEXT {
                break;
            }
            let fc = u32_at(p, 2);
            let wide = fc & 0x4000_0000 == 0;
            let fc = if wide { fc } else { (fc & 0x3FFF_FFFF) / 2 };
            let len = (to - from).min(MAX_TEXT);
            let b = cut(&self.main, fc as usize, if wide { len * 2 } else { len });
            if wide {
                self.text.extend(b.chunks_exact(2).map(|c| u16_at(c, 0)));
            } else {
                // letters of Western Europe; a few signs stand elsewhere in it
                self.text.extend(b.iter().map(|c| match c {
                    0x80..=0x9F => b"\xAC\x20\x81\x00\x1A\x20\x92\x01\x1E\x20\x26\x20\x20\x20\x21\x20\xC6\x02\x30\x20\x60\x01\x39\x20\x52\x01\x8D\x00\x7D\x01\x8F\x00\x90\x00\x18\x20\x19\x20\x1C\x20\x1D\x20\x22\x20\x13\x20\x14\x20\xDC\x02\x22\x21\x61\x01\x3A\x20\x53\x01\x9D\x00\x7E\x01\x78\x01".chunks_exact(2).nth(*c as usize - 0x80).map_or(*c as u16, |c| u16_at(c, 0)),
                    c => *c as u16,
                }));
            }
            let prm = u16_at(p, 6);
            let more = if prm & 1 == 1 { more.get(prm as usize >> 1).cloned().unwrap_or_default() } else { Vec::new() };
            self.pieces.push(Piece { from, to: self.text.len(), fc, wide, more });
            if self.text.len() < to {
                break;
            }
        }
    }

    /// Where the letter lies in the file, its piece, and how many letters after it lie in a row.
    fn place(&self, cp: usize) -> Option<(u32, usize)> {
        let i = self.pieces.partition_point(|p| p.to <= cp);
        let p = self.pieces.get(i).filter(|p| p.from <= cp)?;
        Some((p.fc + (cp - p.from) as u32 * if p.wide { 2 } else { 1 }, i))
    }

    /// The pages with the looks of letters (12) or of paragraphs (13).
    fn read_marks(&self, i: usize) -> Marks {
        let b = self.part(i);
        let n = b.len().saturating_sub(4) / 8;
        let mut out = Marks::new();
        let mut seen = std::collections::HashSet::new();
        for k in 0..n {
            let at = u32_at(b, (n + 1) * 4 + k * 4) as usize;
            if !seen.insert(at) {
                continue;
            }
            let page = cut(&self.main, at.saturating_mul(512), 512);
            let Some(count) = page.get(511).map(|c| *c as usize) else { continue };
            for j in 0..count {
                let (from, to) = (u32_at(page, j * 4), u32_at(page, j * 4 + 4));
                let at = (count + 1) * 4;
                let looks = if i == 12 {
                    let o = page.get(at + j).copied().unwrap_or(0) as usize * 2;
                    if o == 0 { &[][..] } else { cut(page, o + 1, page.get(o).copied().unwrap_or(0) as usize) }
                } else {
                    let o = page.get(at + j * 13).copied().unwrap_or(0) as usize * 2;
                    match page.get(o).copied().unwrap_or(0) as usize {
                        _ if o == 0 => &[][..],
                        0 => cut(page, o + 2, page.get(o + 1).copied().unwrap_or(0) as usize * 2),
                        n => cut(page, o + 1, n * 2 - 1),
                    }
                };
                if to > from {
                    out.push((from, to, looks.to_vec()));
                }
            }
        }
        out.sort_by_key(|m| m.0);
        out
    }

    fn read_fonts(&mut self) {
        let b = self.part(15).to_vec();
        let mut at = 4;
        for _ in 0..u16_at(&b, 0) {
            let Some(n) = b.get(at) else { break };
            let f = cut(&b, at + 1, *n as usize);
            let name = utf16(cut(f, 39, usize::MAX));
            self.fonts.push(name.split('\0').next().unwrap_or_default().to_owned());
            at += 1 + *n as usize;
        }
    }

    fn read_styles(&mut self) -> u16 {
        let b = self.part(1).to_vec();
        let head = u16_at(&b, 0) as usize;
        let (count, base) = (u16_at(&b, 2), u16_at(&b, 4) as usize);
        let mut at = 2 + head;
        for _ in 0..count.min(5000) {
            let n = u16_at(&b, at) as usize;
            let s = cut(&b, at + 2, n);
            at = at.saturating_add(2 + n);
            if n == 0 {
                self.styles.push(Style { kind: 0, base: 0xFFF, name: String::new(), para: Vec::new(), chars: Vec::new() });
                continue;
            }
            let (sti, w, parts) = (u16_at(s, 0) & 0xFFF, u16_at(s, 2), u16_at(s, 4) & 15);
            let len = u16_at(s, base) as usize;
            let mut name = utf16(cut(s, base + 2, len * 2));
            if (1..=9).contains(&sti) {
                name = format!("heading {sti}");
            } else if sti == 62 {
                name = "Title".into();
            }
            let mut p = base + 2 + len * 2 + 2;
            let mut upx = Vec::new();
            for _ in 0..parts {
                p += p & 1;
                let n = u16_at(s, p) as usize;
                upx.push(cut(s, p + 2, n));
                p += 2 + n;
            }
            let kind = (w & 15) as u8;
            let (para, chars) = match (kind, &upx[..]) {
                (1, [p, c, ..]) => (cut(p, 2, usize::MAX).to_vec(), c.to_vec()),
                (2, [c, ..]) => (Vec::new(), c.to_vec()),
                (3, [_, p, c, ..]) => (cut(p, 2, usize::MAX).to_vec(), c.to_vec()),
                _ => (Vec::new(), Vec::new()),
            };
            self.styles.push(Style { kind, base: w >> 4, name, para, chars });
        }
        u16_at(&b, 14)
    }

    /// Whether a style switches this on.
    fn styled(&self, style: u16, op: u16) -> bool {
        let mut s = style;
        for _ in 0..20 {
            let Some(k) = self.styles.get(s as usize) else { return false };
            if let Some(v) = last(&k.chars, op).and_then(|v| v.first()) {
                if *v < 0x80 {
                    return *v != 0;
                }
            }
            s = k.base;
        }
        false
    }

    /// Looks of letters as `rPr` without its frame.
    fn letters(&self, b: &[u8], style: u16) -> String {
        let mut x = String::new();
        let mut font = [None; 2];
        for (op, v) in sprms(b) {
            let one = v.first().copied().unwrap_or(0);
            let mut switch = |name: &str| {
                let on = match one {
                    0x80 => return,
                    0x81 => !self.styled(style, op),
                    v => v != 0,
                };
                let _ = write!(x, "<w:{name} w:val=\"{}\"/>", on as u8);
            };
            match op {
                0x0835 => switch("b"),
                0x0836 => switch("i"),
                0x0837 => switch("strike"),
                0x2A53 => switch("dstrike"),
                0x083A => switch("smallCaps"),
                0x083B => switch("caps"),
                0x083C => switch("vanish"),
                0x2A3E => {
                    let _ = write!(x, "<w:u w:val=\"{}\"/>", if one == 0 || one == 5 { "none" } else { "single" });
                }
                0x2A42 => {
                    let _ = write!(x, "<w:color w:val=\"{}\"/>", ico(one).map_or("auto".into(), hex));
                }
                0x6870 => {
                    let _ = write!(x, "<w:color w:val=\"{}\"/>", cv(v).map_or("auto".into(), hex));
                }
                0x2A0C => {
                    const NAMES: [&str; 17] = ["none", "black", "blue", "cyan", "green", "magenta", "red", "yellow", "white", "darkBlue", "darkCyan", "darkGreen", "darkMagenta", "darkRed", "darkYellow", "darkGray", "lightGray"];
                    let _ = write!(x, "<w:highlight w:val=\"{}\"/>", NAMES.get(one as usize).unwrap_or(&"none"));
                }
                0x4A43 => {
                    let _ = write!(x, "<w:sz w:val=\"{}\"/>", u16_at(v, 0));
                }
                0x2A48 => {
                    let _ = write!(x, "<w:vertAlign w:val=\"{}\"/>", ["baseline", "superscript", "subscript"].get(one as usize).unwrap_or(&"baseline"));
                }
                0x4A4F => font[0] = Some(u16_at(v, 0)),
                0x4A51 => font[1] = Some(u16_at(v, 0)),
                0x4A30 => {
                    let _ = write!(x, "<w:rStyle w:val=\"S{}\"/>", u16_at(v, 0));
                }
                0xCA71 => x += &shd(shade_of(v)),
                0x4866 if last(b, 0xCA71).is_none() => x += &shd(shade_of(v)),
                _ => {}
            }
        }
        let name = |i: Option<u16>| i.and_then(|i| self.fonts.get(i as usize)).map(|f| esc(f));
        if let Some(f) = name(font[0]).or(name(font[1])) {
            let _ = write!(x, "<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\"/>");
        }
        x
    }

    /// Looks of a paragraph as `pPr` without its frame.
    fn lines(&self, b: &[u8]) -> String {
        let mut x = String::new();
        let (mut ind, mut space, mut num, mut edges, mut tabs) = (String::new(), String::new(), String::new(), String::new(), String::new());
        let (mut left, mut right, mut first) = (None, None, None);
        let (mut before, mut after) = (None, None);
        for (op, v) in sprms(b) {
            let one = v.first().copied().unwrap_or(0);
            let n = i16_at(v, 0);
            match op {
                0x2403 | 0x2461 => {
                    let _ = write!(x, "<w:jc w:val=\"{}\"/>", ["left", "center", "right", "both"].get(one as usize).unwrap_or(&"both"));
                }
                0x2407 => {
                    let _ = write!(x, "<w:pageBreakBefore w:val=\"{}\"/>", (one != 0) as u8);
                }
                0x246D => {
                    let _ = write!(x, "<w:contextualSpacing w:val=\"{}\"/>", (one != 0) as u8);
                }
                0x2640 => {
                    let _ = write!(x, "<w:outlineLvl w:val=\"{one}\"/>");
                }
                0x840E | 0x845D => right = Some(n),
                0x840F | 0x845E => left = Some(n),
                0x8411 | 0x8460 => first = Some(n),
                0xA413 => before = Some(u16_at(v, 0)),
                0xA414 => after = Some(u16_at(v, 0)),
                0x245B if one != 0 => space += " w:beforeAutospacing=\"1\"",
                0x245C if one != 0 => space += " w:afterAutospacing=\"1\"",
                0x260A => {
                    let _ = write!(num, "<w:ilvl w:val=\"{one}\"/>");
                }
                0x460B => {
                    let v = u16_at(v, 0);
                    let _ = write!(num, "<w:numId w:val=\"{}\"/>", if v > 2046 { 0 } else { v });
                }
                0xC64D => x += &shd(shade_of(v)),
                0x442D if last(b, 0xC64D).is_none() => x += &shd(shade_of(v)),
                0x6424 | 0xC64E => edges += &line(v, "top").unwrap_or_default(),
                0x6425 | 0xC64F => edges += &line(v, "left").unwrap_or_default(),
                0x6426 | 0xC650 => edges += &line(v, "bottom").unwrap_or_default(),
                0x6427 | 0xC651 => edges += &line(v, "right").unwrap_or_default(),
                0xC60D | 0xC615 => {
                    let gone = one as usize * if op == 0xC60D { 2 } else { 4 };
                    let n = v.get(1 + gone).copied().unwrap_or(0) as usize;
                    for i in 0..n {
                        let kind = v.get(2 + gone + n * 2 + i).copied().unwrap_or(0) & 7;
                        let _ = write!(tabs, "<w:tab w:val=\"{}\" w:pos=\"{}\"/>", ["left", "center", "right", "decimal", "bar"].get(kind as usize).unwrap_or(&"left"), i16_at(v, 2 + gone + i * 2));
                    }
                }
                _ => {}
            }
        }
        for (k, v) in [("left", left), ("right", right)] {
            if let Some(v) = v {
                let _ = write!(ind, " w:{k}=\"{v}\"");
            }
        }
        if let Some(v) = first {
            let _ = if v < 0 { write!(ind, " w:hanging=\"{}\"", -(v as i32)) } else { write!(ind, " w:firstLine=\"{v}\"") };
        }
        for (k, v) in [("before", before), ("after", after)] {
            if let Some(v) = v {
                let _ = write!(space, " w:{k}=\"{v}\"");
            }
        }
        let mut add = |tag: &str, attrs: &str, inner: &str| {
            if !attrs.is_empty() || !inner.is_empty() {
                let _ = write!(x, "<w:{tag}{attrs}>{inner}</w:{tag}>");
            }
        };
        add("ind", &ind, "");
        add("spacing", &space, "");
        add("numPr", "", &num);
        add("tabs", "", &tabs);
        add("pBdr", "", &edges);
        x
    }

    fn write_styles(&self, usual: u16) -> String {
        let font = self.fonts.get(usual as usize).map_or(String::new(), |f| format!("<w:rFonts w:ascii=\"{}\"/>", esc(f)));
        let mut x = format!("<w:styles><w:docDefaults><w:rPrDefault><w:rPr>{font}<w:sz w:val=\"20\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>");
        for (i, s) in self.styles.iter().enumerate().filter(|s| matches!(s.1.kind, 1..=3)) {
            let kind = ["paragraph", "character", "table"][s.kind as usize - 1];
            let base = if s.base < 0xFFF && s.base as usize != i { format!("<w:basedOn w:val=\"S{}\"/>", s.base) } else { String::new() };
            let _ = write!(
                x,
                "<w:style w:type=\"{kind}\" w:styleId=\"S{i}\"{}><w:name w:val=\"{}\"/>{base}<w:pPr>{}</w:pPr><w:rPr>{}</w:rPr></w:style>",
                if i == 0 { " w:default=\"1\"" } else { "" },
                esc(&s.name),
                self.lines(&s.para),
                self.letters(&s.chars, s.base)
            );
        }
        x + "</w:styles>"
    }

    /// A level of a list; returns its length.
    fn level(&self, b: &[u8], i: usize) -> (String, usize) {
        let (c, p) = (b.get(24).copied().unwrap_or(0) as usize, b.get(25).copied().unwrap_or(0) as usize);
        let kind = b.get(4).copied().unwrap_or(0);
        let at = 28 + p + c;
        let n = u16_at(b, at) as usize;
        let mut text = String::new();
        for ch in char::decode_utf16(cut(b, at + 2, n * 2).chunks_exact(2).map(|c| u16_at(c, 0))).map(|c| c.unwrap_or('□')) {
            // small numbers stand for the levels
            match ch as u32 {
                v @ 0..=8 => {
                    let _ = write!(text, "%{}", v + 1);
                }
                _ => text.push(ch),
            }
        }
        let legal = b.get(5).is_some_and(|f| f & 4 != 0);
        let x = format!(
            "<w:lvl w:ilvl=\"{i}\"><w:start w:val=\"{}\"/><w:numFmt w:val=\"{}\"/>{}<w:lvlText w:val=\"{}\"/><w:pPr>{}</w:pPr><w:rPr>{}</w:rPr></w:lvl>",
            i32_at(b, 0).clamp(0, 1_000_000),
            number_format(kind),
            if legal { "<w:isLgl/>" } else { "" },
            esc(&text),
            self.lines(cut(b, 28, p)),
            self.letters(cut(b, 28 + p, c), 0)
        );
        (x, at + 2 + n * 2)
    }

    fn write_lists(&self) -> String {
        let mut x = String::from("<w:numbering>");
        let (at, len) = self.at(73);
        let b = cut(&self.table, at, usize::MAX);
        if len >= 2 {
            let mut p = len;
            for i in 0..(u16_at(b, 0) as usize).min(20_000) {
                let l = cut(b, 2 + i * 28, 28);
                if l.len() < 28 {
                    break;
                }
                let _ = write!(x, "<w:abstractNum w:abstractNumId=\"{}\">", u32_at(l, 0));
                for k in 0..if l[26] & 1 == 1 { 1 } else { 9 } {
                    let (s, n) = self.level(cut(b, p, 4000), k);
                    x += &s;
                    p = p.saturating_add(n);
                }
                x += "</w:abstractNum>";
            }
        }
        let b = self.part(74);
        let n = (u32_at(b, 0) as usize).min(b.len() / 16);
        let mut p = 4 + n * 16;
        for i in 0..n {
            let l = cut(b, 4 + i * 16, 16);
            let _ = write!(x, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{}\"/>", i + 1, u32_at(l, 0));
            p += 4;
            for _ in 0..l.get(12).copied().unwrap_or(0).min(9) {
                let (start, f) = (i32_at(b, p), u32_at(b, p + 4));
                let k = (f & 15) as usize;
                p += 8;
                let _ = write!(x, "<w:lvlOverride w:ilvl=\"{k}\">");
                if f & 16 != 0 {
                    let _ = write!(x, "<w:startOverride w:val=\"{start}\"/>");
                }
                if f & 32 != 0 {
                    let (s, n) = self.level(cut(b, p, 4000), k);
                    x += &s;
                    p = p.saturating_add(n);
                }
                x += "</w:lvlOverride>";
            }
            x += "</w:num>";
        }
        x + "</w:numbering>"
    }

    // ------------------------------------------------------------ the text

    fn paras(&self, from: usize, to: usize) -> Vec<Para> {
        let mut out = Vec::new();
        let mut a = from;
        let to = to.min(self.text.len());
        for cp in from..to {
            let c = self.text[cp];
            let ends = c == 13 || c == 7 || c == 12 && self.sections.contains_key(&(cp + 1));
            if !ends && cp + 1 < to {
                continue;
            }
            let mut looks = Vec::new();
            let mut style = 0;
            if let Some((fc, i)) = self.place(cp) {
                let k = self.papx.partition_point(|m| m.1 <= fc);
                if let Some(m) = self.papx.get(k).filter(|m| m.0 <= fc && m.2.len() >= 2) {
                    style = u16_at(&m.2, 0);
                    looks = m.2[2..].to_vec();
                    // looks that found no room on their page
                    if let Some(at) = last(&looks, 0x6646).or(last(&looks, 0x6645)).map(|v| u32_at(v, 0) as usize) {
                        let far = cut(&self.data, at + 2, u16_at(&self.data, at) as usize);
                        if self.spend(far.len()) {
                            looks.extend_from_slice(far);
                        }
                    }
                }
                if self.spend(self.pieces[i].more.len()) {
                    looks.extend_from_slice(&self.pieces[i].more);
                }
            }
            if let Some(s) = last(&looks, 0x4600) {
                style = u16_at(s, 0);
            }
            let deep = last(&looks, 0x6649).map(|v| u32_at(v, 0) as usize).unwrap_or(on(&looks, 0x2416) as usize);
            let row = on(&looks, 0x2417) || on(&looks, 0x244C);
            let cell = !row && (c == 7 || on(&looks, 0x244B));
            out.push(Para { from: a, to: cp + 1, style, looks, deep: deep.min(MAX_DEEP), row, cell });
            a = cp + 1;
        }
        out
    }

    fn blocks(&mut self, p: &[Para], deep: usize) -> String {
        let mut x = String::new();
        let mut i = 0;
        while i < p.len() {
            if p[i].deep > deep {
                let n = p[i..].iter().take_while(|p| p.deep > deep).count();
                x += &self.table(&p[i..i + n], deep + 1);
                i += n;
            } else {
                x += &self.para(&p[i]);
                i += 1;
            }
        }
        x
    }

    fn table(&mut self, p: &[Para], deep: usize) -> String {
        // rows: the cells, and the record of the row
        let mut rows: Vec<(Vec<&[Para]>, &[u8])> = Vec::new();
        let (mut cells, mut from) = (Vec::new(), 0);
        for (i, q) in p.iter().enumerate() {
            if q.deep != deep {
                continue;
            }
            if q.row {
                rows.push((std::mem::take(&mut cells), &q.looks));
                from = i + 1;
            } else if q.cell {
                cells.push(&p[from..=i]);
                from = i + 1;
            }
        }
        if from < p.len() || !cells.is_empty() {
            if from < p.len() {
                cells.push(&p[from..]);
            }
            rows.push((cells, &[]));
        }
        // the columns of the whole table are all edges of all rows
        let edges = |b: &[u8]| -> Vec<i32> {
            let Some(d) = last(b, 0xD608) else { return Vec::new() };
            let n = d.first().copied().unwrap_or(0).min(64) as usize;
            (0..=n).map(|i| i16_at(d, 1 + i * 2) as i32).collect()
        };
        let mut all = BTreeSet::new();
        for r in &rows {
            all.extend(edges(r.1));
        }
        // edges by a point apart are one
        let mut grid: Vec<i32> = Vec::new();
        for e in all {
            if grid.last().is_none_or(|l| e - l > 20) {
                grid.push(e);
            }
        }
        let column = |e: i32| grid.iter().rposition(|g| *g <= e).unwrap_or(0);
        let mut x = String::from("<w:tbl><w:tblPr>");
        let head = rows.first().map_or(&[][..], |r| r.1);
        if let Some(j) = last(head, 0x5400).or(last(head, 0x548A)) {
            let _ = write!(x, "<w:jc w:val=\"{}\"/>", ["left", "center", "right"].get(u16_at(j, 0) as usize).unwrap_or(&"left"));
        }
        if let Some((b, n)) = last(head, 0xD613).map(|b| (b, 8)).or(last(head, 0xD605).map(|b| (b, 4))) {
            x += "<w:tblBorders>";
            for (i, name) in ["top", "left", "bottom", "right", "insideH", "insideV"].iter().enumerate() {
                x += &line(cut(b, i * n, n), name).unwrap_or_default();
            }
            x += "</w:tblBorders>";
        }
        x += "</w:tblPr><w:tblGrid>";
        for w in grid.windows(2) {
            let _ = write!(x, "<w:gridCol w:w=\"{}\"/>", w[1] - w[0]);
        }
        x += "</w:tblGrid>";
        for (cells, look) in rows {
            let e = edges(look);
            let d = last(look, 0xD608).unwrap_or(&[]).to_vec();
            let n = e.len().saturating_sub(1);
            let tc = |i: usize| cut(&d, 1 + (n + 1) * 2 + i * 20, 20);
            x += "<w:tr><w:trPr>";
            if on(look, 0x3404) {
                x += "<w:tblHeader/>";
            }
            if let Some(k) = e.first().map(|e| column(*e)).filter(|k| *k > 0) {
                let _ = write!(x, "<w:gridBefore w:val=\"{k}\"/>");
            }
            x += "</w:trPr>";
            for (i, c) in cells.iter().enumerate() {
                let f = u16_at(tc(i), 0);
                // joined with the one at the left
                if f & 2 != 0 && f & 1 == 0 {
                    continue;
                }
                let mut to = i + 1;
                while to < n && u16_at(tc(to), 0) & 3 == 2 {
                    to += 1;
                }
                let span = if i < n { column(e[to]).saturating_sub(column(e[i])).max(1) } else { 1 };
                let _ = write!(x, "<w:tc><w:tcPr><w:gridSpan w:val=\"{span}\"/>");
                match f >> 5 & 3 {
                    1 => x += "<w:vMerge/>",
                    2 | 3 => x += "<w:vMerge w:val=\"restart\"/>",
                    _ => {}
                }
                let _ = write!(x, "<w:vAlign w:val=\"{}\"/>", ["top", "center", "bottom"].get((f >> 7 & 3) as usize).unwrap_or(&"top"));
                // three records, of 22 cells each
                let (new, k) = (last(look, [0xD612, 0xD616, 0xD60C][(i / 22).min(2)]), i % 22);
                let back = match new {
                    Some(b) if b.len() >= (k + 1) * 10 => shade_of(cut(b, k * 10, 10)),
                    Some(_) => None,
                    None => last(look, 0xD609).filter(|b| b.len() >= (i + 1) * 2).and_then(|b| shade_of(cut(b, i * 2, 2))),
                };
                if back.is_some() {
                    x += &shd(back);
                }
                let mut lines: [Option<String>; 4] = [0, 1, 2, 3].map(|k| line(cut(tc(i), 4 + k * 4, 4), ["top", "left", "bottom", "right"][k]).filter(|l| !l.contains("nil")));
                for (op, v) in sprms(look).filter(|s| matches!(s.0, 0xD62F | 0xD620)) {
                    if v.len() < 7 || !(v[0] as usize..v[1] as usize).contains(&i) {
                        continue;
                    }
                    for (k, l) in lines.iter_mut().enumerate() {
                        if v[2] >> k & 1 == 1 {
                            *l = line(cut(v, 3, if op == 0xD62F { 8 } else { 4 }), ["top", "left", "bottom", "right"][k]).or(l.take());
                        }
                    }
                }
                let _ = write!(x, "<w:tcBorders>{}</w:tcBorders></w:tcPr>", lines.into_iter().flatten().collect::<String>());
                x += &self.blocks(c, deep);
                x += "</w:tc>";
            }
            x += "</w:tr>";
        }
        x + "</w:tbl>"
    }

    fn para(&mut self, p: &Para) -> String {
        let mut x = format!("<w:p><w:pPr><w:pStyle w:val=\"S{}\"/>{}", p.style, self.lines(&p.looks));
        if let Some(s) = self.sections.get(&p.to) {
            x += s;
        }
        x += "</w:pPr>";
        let end = match self.text.get(p.to - 1) {
            Some(7 | 13) => p.to - 1,
            Some(12) if self.sections.contains_key(&p.to) => p.to - 1,
            _ => p.to,
        };
        let mut cp = p.from;
        while cp < end {
            let Some((fc, i)) = self.place(cp) else { break };
            let piece = &self.pieces[i];
            let (size, piece_end) = (if piece.wide { 2 } else { 1 }, piece.to);
            let k = self.chpx.partition_point(|m| m.1 <= fc);
            let (mut looks, mut to) = match self.chpx.get(k) {
                Some(m) if m.0 <= fc => (m.2.clone(), cp + ((m.1 - fc) as usize).div_ceil(size)),
                Some(m) => (Vec::new(), cp + ((m.0 - fc) as usize).div_ceil(size)),
                None => (Vec::new(), end),
            };
            looks.extend_from_slice(&piece.more);
            to = to.min(piece_end).min(end).max(cp + 1);
            self.run(&mut x, cp, to, &looks, p.style);
            cp = to;
        }
        x + "</w:p>"
    }

    fn run(&mut self, x: &mut String, from: usize, to: usize, looks: &[u8], style: u16) {
        // taken out, but still in the file
        if on(looks, 0x0800) {
            return;
        }
        let special = on(looks, 0x0855);
        let _ = write!(x, "<w:r><w:rPr>{}</w:rPr>", self.letters(looks, style));
        if let Some(s) = last(looks, 0x6A09).filter(|_| special) {
            let font = self.fonts.get(u16_at(s, 0) as usize).map_or(String::new(), |f| esc(f));
            let _ = write!(x, "<w:sym w:font=\"{font}\" w:char=\"{:04X}\"/></w:r>", u16_at(s, 2));
            return;
        }
        let mut now: Vec<u16> = Vec::new();
        for cp in from..=to {
            let c = if cp < to { self.text[cp] } else { 0 };
            // a note with a mark of the writer's own, such as a star: it gets a number, or the note would be lost
            let note = cp < to && self.notes.contains_key(&cp);
            if c >= 32 && !note {
                now.push(c);
                continue;
            }
            if !now.is_empty() {
                let tag = if self.codes.last() == Some(&true) { "instrText" } else { "t" };
                let _ = write!(x, "<w:{tag} xml:space=\"preserve\">{}</w:{tag}>", esc(&String::from_utf16_lossy(&now)));
                now.clear();
            }
            match c {
                9 => *x += "<w:tab/>",
                11 => *x += "<w:br/>",
                12 => *x += "<w:br w:type=\"page\"/>",
                14 => *x += "<w:br/>",
                30 => *x += "<w:noBreakHyphen/>",
                0x13 => {
                    self.codes.push(true);
                    *x += "<w:fldChar w:fldCharType=\"begin\"/>";
                }
                0x14 => {
                    if let Some(c) = self.codes.last_mut() {
                        *c = false;
                    }
                    *x += "<w:fldChar w:fldCharType=\"separate\"/>";
                }
                0x15 => {
                    self.codes.pop();
                    *x += "<w:fldChar w:fldCharType=\"end\"/>";
                }
                1 if special && !on(looks, 0x0806) => {
                    if let Some(at) = last(looks, 0x6A03) {
                        *x += &self.picture(u32_at(at, 0) as usize).unwrap_or_default();
                    }
                }
                _ if note => {
                    if let Some((end, n)) = self.notes.get(&cp) {
                        let _ = write!(x, "<w:{}Reference w:id=\"{n}\"/>", if *end { "endnote" } else { "footnote" });
                    }
                }
                8 if special => {
                    if let Some((id, w, h)) = self.anchors.get(&cp).copied() {
                        if let Some(s) = self.shapes.remove(&id) {
                            *x += &self.shape(&s, w as i64 * 635, h as i64 * 635);
                        }
                    }
                }
                _ => {}
            }
        }
        *x += "</w:r>";
    }

    /// The relation of a picture put into the package.
    fn add(&mut self, key: String, ext: &str, b: &[u8]) -> Option<String> {
        if let Some(id) = self.made.get(&key) {
            return Some(id.clone());
        }
        let n = self.made.len() + 1;
        if n > MAX_PICS || b.is_empty() {
            return None;
        }
        self.pack.add(&format!("word/media/image{n}.{ext}"), b);
        let id = format!("p{n}");
        self.rels.push((id.clone(), "image", format!("media/image{n}.{ext}")));
        self.made.insert(key, id.clone());
        Some(id)
    }

    /// A picture that stands in the line like a letter.
    fn picture(&mut self, at: usize) -> Option<String> {
        let b = cut(&self.data, at, usize::MAX);
        let b = cut(b, 0, u32_at(b, 0) as usize);
        if !self.spend(b.len()) {
            return None;
        }
        let b = b.to_vec();
        let (head, kind) = (u16_at(&b, 4) as usize, u16_at(&b, 6));
        let goal = |at: usize, by: usize| i16_at(&b, at).max(0) as f64 * match u16_at(&b, by) {
            0 => 1.0,
            v => v as f64 / 1000.0,
        };
        let (w, h) = (goal(28, 32), goal(30, 34));
        let mut rest = cut(&b, head, usize::MAX);
        let (pic, crop) = if kind == 0x64 || kind == 0x66 {
            if kind == 0x66 {
                rest = cut(rest, 1 + rest.first().copied().unwrap_or(0) as usize, usize::MAX);
            }
            let mut crop = [0.0; 4];
            let mut pic = None;
            for r in escher::records(rest) {
                if r.kind == 0xF004 {
                    let s = Shape::read(r.body);
                    crop = sides(&s);
                } else if pic.is_none() {
                    pic = if r.kind == 0xF007 { escher::records(cut(r.body, 36 + r.body.get(33).copied().unwrap_or(0) as usize, usize::MAX)).next().and_then(|p| escher::picture(&p)) } else { escher::picture(&r) };
                }
            }
            (pic?, crop)
        } else if kind == 8 {
            (("wmf", escher::wmf(i16_at(&b, 28) as i32, i16_at(&b, 30) as i32, rest)), [0.0; 4])
        } else {
            return None;
        };
        let id = self.add(format!("d{at}"), pic.0, &pic.1)?;
        let (w, h) = (w * (1.0 - crop[0] - crop[2]).max(0.02), h * (1.0 - crop[1] - crop[3]).max(0.02));
        Some(drawing(&id, (w * 635.0) as i64, (h * 635.0) as i64, crop))
    }

    /// A shape beside the text: pictures and texts of it are shown.
    fn shape(&mut self, s: &Shape, w: i64, h: i64) -> String {
        // a shape the reader does not draw: it says so
        let mut x = if s.kids.is_empty() && s.p(0x104).is_none() && s.p(0x80).is_none() { "<w:drawing></w:drawing>".to_owned() } else { String::new() };
        if let Some(n) = s.p(0x104).filter(|n| *n > 0) {
            let key = format!("b{n}");
            let id = self.made.get(&key).cloned().or_else(|| {
                let (ext, b) = self.blips.get(n as usize - 1)?.clone()?;
                self.add(key, ext, &b)
            });
            if let Some(id) = id {
                x += &drawing(&id, w, h, sides(s));
            }
        }
        let text = s.p(0x80).and_then(|t| (t as usize >> 16).checked_sub(1)).filter(|i| self.inside < MAX_BOXES && self.shown.insert(*i));
        if let Some((from, to)) = text.and_then(|i| self.boxes.get(i)).copied() {
            self.inside += 1;
            let p = self.paras(from, to);
            let codes = std::mem::take(&mut self.codes);
            let inner = self.blocks(&p, 0);
            self.codes = codes;
            self.inside -= 1;
            let _ = write!(x, "<w:pict><w:txbxContent>{inner}</w:txbxContent></w:pict>");
        }
        let c = s.inner.unwrap_or([0, 0, 1, 1]);
        let (kw, kh) = (w as f64 / (c[2] as f64 - c[0] as f64).max(1.0), h as f64 / (c[3] as f64 - c[1] as f64).max(1.0));
        for k in &s.kids {
            let r = k.child.unwrap_or_default();
            x += &self.shape(k, ((r[2] as f64 - r[0] as f64) * kw) as i64, ((r[3] as f64 - r[1] as f64) * kh) as i64);
        }
        x
    }
}

/// What is cut off at the left, the top, the right, the bottom: parts of one.
fn sides(s: &Shape) -> [f64; 4] {
    [0x102, 0x100, 0x103, 0x101].map(|i| s.p(i).map_or(0.0, |v| v as i32 as f64 / 65536.0).clamp(0.0, 0.95))
}

fn drawing(id: &str, w: i64, h: i64, c: [f64; 4]) -> String {
    let c = c.map(|c| (c * 100_000.0).round());
    format!("<w:drawing><wp:inline><wp:extent cx=\"{w}\" cy=\"{h}\"/><pic:pic><a:blip r:embed=\"{id}\"/><a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/></pic:pic></wp:inline></w:drawing>", c[0], c[1], c[2], c[3])
}

/// Word 6 and 95: only the text.
fn plain(main: &[u8]) -> Result<Vec<u8>, Fault> {
    let page = match u16_at(main, 6) {
        0x402 | 0x419 | 0x422 | 0x423 | 0xC1A | 0x42F => 1251,
        0x405 | 0x40E | 0x415 | 0x418 | 0x41A | 0x41B | 0x424 => 1250,
        0x408 => 1253,
        0x41F => 1254,
        _ => 1252,
    };
    let t = by_page(cut(main, u32_at(main, 24) as usize, u32_at(main, 52) as usize), page);
    let mut x = String::from("<w:document><w:body>");
    let mut code = 0;
    for p in t.split(['\r', '\u{7}']) {
        x += "<w:p><w:r><w:t xml:space=\"preserve\">";
        for c in p.chars() {
            match c {
                '\u{13}' => code += 1,
                '\u{14}' | '\u{15}' => code = 0,
                '\u{b}' if code == 0 => x += "</w:t><w:br/><w:t xml:space=\"preserve\">",
                '\u{c}' if code == 0 => x += "</w:t><w:br w:type=\"page\"/><w:t xml:space=\"preserve\">",
                c if code == 0 => x += &esc(c.encode_utf8(&mut [0; 4])),
                _ => {}
            }
        }
        x += "</w:t></w:r></w:p>";
    }
    let mut pack = Pack::new();
    pack.add("word/document.xml", (x + "</w:body></w:document>").as_bytes());
    Ok(pack.finish("word/document.xml"))
}

pub fn convert(c: &Cfb) -> Result<Vec<u8>, Fault> {
    let main = c.stream("WordDocument").ok_or(Fault::Damaged)?;
    if u16_at(&main, 0) != 0xA5EC && u16_at(&main, 0) != 0xA5DC {
        return Err(Fault::Damaged);
    }
    let f = u16_at(&main, 10);
    if f & 0x100 != 0 {
        return Err(Fault::Password);
    }
    if u16_at(&main, 2) < 193 {
        return plain(&main);
    }
    let table = c.stream(if f & 0x200 != 0 { "1Table" } else { "0Table" }).ok_or(Fault::Damaged)?;
    let mut pack = Pack::new();
    let mut d = Doc {
        fib: cut(&main, 0, 2000).to_vec(),
        main,
        table,
        data: c.stream("Data").unwrap_or_default(),
        text: Vec::new(),
        pieces: Vec::new(),
        chpx: Vec::new(),
        papx: Vec::new(),
        fonts: Vec::new(),
        styles: Vec::new(),
        blips: Vec::new(),
        shapes: HashMap::new(),
        anchors: HashMap::new(),
        notes: HashMap::new(),
        sections: HashMap::new(),
        boxes: Vec::new(),
        pack: &mut pack,
        rels: Vec::new(),
        made: HashMap::new(),
        codes: Vec::new(),
        left: std::cell::Cell::new(MAX_COPIES),
        inside: 0,
        shown: Default::default(),
    };
    d.read_text();
    if d.text.is_empty() {
        return Err(Fault::Damaged);
    }
    d.chpx = d.read_marks(12);
    d.papx = d.read_marks(13);
    d.fonts = Vec::new();
    d.read_fonts();
    let usual = d.read_styles();
    // the parts of the text: the document, footnotes, headers, macros, remarks, endnotes, boxes
    let long = |i: usize| u32_at(&d.fib, 76 + i * 4) as usize;
    let all: Vec<usize> = (0..7).map(long).scan(0usize, |a, n| {
        let from = *a;
        *a = a.saturating_add(n);
        Some(from)
    }).collect();
    let body = long(0);
    let mut parts: [Vec<(usize, usize)>; 2] = Default::default();
    for (end, refs, texts, start) in [(false, 2, 3, all[1]), (true, 46, 47, all[5])] {
        let marks = d.places(refs, 2);
        for (i, (cp, _)) in marks.iter().take(marks.len().saturating_sub(1)).enumerate() {
            d.notes.insert(*cp, (end, i + 1));
        }
        let t = d.places(texts, 0);
        // the last piece is empty
        // (each begins where the last one ended, otherwise every note could hold the whole text)
        let mut past = 0;
        parts[end as usize] = t
            .windows(2)
            .take(marks.len().saturating_sub(1))
            .map(|w| {
                let from = w[0].0.max(past);
                past = w[1].0.max(from);
                (start.saturating_add(from), start.saturating_add(past))
            })
            .collect();
    }
    d.boxes = d.places(56, 22).windows(2).map(|w| (all[6].saturating_add(w[0].0), all[6].saturating_add(w[1].0))).collect();
    for (cp, p) in d.places(40, 26).into_iter().filter(|p| p.1.len() == 26) {
        d.anchors.insert(cp, (u32_at(&p, 0), i32_at(&p, 12).saturating_sub(i32_at(&p, 4)), i32_at(&p, 16).saturating_sub(i32_at(&p, 8))));
    }
    let sections = d.places(6, 12);
    for w in sections.windows(2) {
        let at = u32_at(&w[0].1, 2);
        let b = if at == u32::MAX { &[][..] } else { cut(&d.main, at as usize + 2, u16_at(&d.main, at as usize) as usize) };
        let v = |op: u16, usual: u16| last(b, op).map_or(usual, |v| u16_at(v, 0));
        let kind = last(b, 0x3009).and_then(|v| v.first()).copied().unwrap_or(2);
        d.sections.insert(
            w[1].0,
            format!(
                "<w:sectPr><w:type w:val=\"{}\"/><w:pgSz w:w=\"{}\" w:h=\"{}\"/><w:pgMar w:left=\"{}\" w:right=\"{}\"/></w:sectPr>",
                if kind == 0 { "continuous" } else { "nextPage" },
                v(0xB01F, 12_240),
                v(0xB020, 15_840),
                v(0xB021, 1800),
                v(0xB022, 1800)
            ),
        );
    }
    let art = d.part(50).to_vec();
    let mut at = 0;
    if let Some(r) = escher::records(&art).next().filter(|r| r.kind == 0xF000) {
        d.blips = escher::records(r.body).filter(|r| r.kind == 0xF001).flat_map(|r| escher::blips(r.body, Some(&d.main))).collect();
        at = 8 + r.body.len();
    }
    // the pictures of the document, then those of its headers
    while let Some(r) = escher::records(cut(&art, at + 1, usize::MAX)).next() {
        for s in escher::shapes(&art[at + 1..(at + 9 + r.body.len()).min(art.len())], &mut None) {
            d.shapes.insert(s.id, s);
        }
        at += 9 + r.body.len();
    }

    let mut p = d.paras(0, body);
    // the last section stands behind the text
    let end = d.sections.remove(&body).unwrap_or_default();
    if p.last().is_some_and(|p| p.to - p.from == 1 && p.deep == 0) && p.len() > 1 {
        p.pop();
    }
    let x = format!("<w:document><w:body>{}{end}</w:body></w:document>", d.blocks(&p, 0));
    d.pack.add("word/document.xml", x.as_bytes());
    for (end, tag) in [(0, "footnote"), (1, "endnote")] {
        let mut x = format!("<w:{tag}s>");
        for (i, (from, to)) in parts[end].clone().into_iter().enumerate() {
            let p = d.paras(from, to);
            d.codes.clear();
            let _ = write!(x, "<w:{tag} w:id=\"{}\">{}</w:{tag}>", i + 1, d.blocks(&p, 0));
        }
        let _ = write!(x, "</w:{tag}s>");
        d.pack.add(&format!("word/{tag}s.xml"), x.as_bytes());
    }
    let edges = d.text.get(all[2].min(d.text.len())..all[3].min(d.text.len())).is_some_and(|t| t.iter().any(|c| *c > 32));
    let styles = d.write_styles(usual);
    d.pack.add("word/styles.xml", styles.as_bytes());
    let lists = d.write_lists();
    d.pack.add("word/numbering.xml", lists.as_bytes());
    let pics = std::mem::take(&mut d.rels);
    for tag in ["footnotes", "endnotes"] {
        pack.rels(&format!("word/{tag}.xml"), &pics);
    }
    let mut rels = pics;
    if edges {
        pack.add("word/header1.xml", b"<w:hdr><w:p><w:r><w:t>+</w:t></w:r></w:p></w:hdr>");
        rels.push(("header".into(), "header", "header1.xml".into()));
    }
    for k in ["styles", "numbering", "footnotes", "endnotes"] {
        rels.push((k.into(), k, format!("{k}.xml")));
    }
    pack.rels("word/document.xml", &rels);
    Ok(pack.finish("word/document.xml"))
}
