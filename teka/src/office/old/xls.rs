//! Workbooks of Excel 5–2003 (.xls) written anew as .xlsx (MS-XLS). The results of the formulas are in the file; the formulas
//! themselves are read only for the rules of the conditional formatting.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use super::escher::{self, How, Shape};
use super::{by_page, cut, esc, f64_at, hex, i16_at, u16_at, u32_at, utf16, Cfb, Fault, Pack};
use crate::office::xlsx::{col_name, OLD};

const MAX_CELLS: usize = 3_000_000;
const MAX_SHEETS: usize = 1000;

#[derive(Clone)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub under: bool,
    pub strike: bool,
    pub icv: u16,
    pub name: String,
}

#[derive(Default, Clone)]
struct Xf {
    font: u16,
    format: u16,
    side: u8,
    wrap: bool,
    vertical: u8,
    turn: u8,
    indent: u8,
    /// left, right, top, bottom: the kind and the colour.
    lines: [(u8, String); 4],
    pattern: u8,
    fore: String,
    back: String,
    ink: Option<String>,
}

/// What all sheets share.
pub struct Globals {
    /// Excel 5 and 95 write letters of a code page.
    old: bool,
    page: u16,
    pub fonts: Vec<Font>,
    pub formats: HashMap<u16, String>,
    pub palette: Vec<[u8; 3]>,
    xfs: Vec<Xf>,
    dxfs: Vec<String>,
}

struct Row {
    high: Option<f32>,
    hidden: bool,
    cells: Vec<(u16, String)>,
}

#[derive(Default)]
struct Rule {
    group: u16,
    index: u16,
    on: String,
    priority: u16,
    stop: bool,
    kind: String,
    inner: String,
    dxf: Option<usize>,
}

#[derive(Default)]
struct Drawing {
    bytes: Vec<u8>,
    /// Kind and number of the objects, in the order of the shapes that have them; the chart inside.
    objects: Vec<(u16, Option<usize>)>,
    texts: Vec<String>,
}

/// Records of a stream; a torn one ends it.
fn records(b: &[u8], from: usize) -> impl Iterator<Item = (usize, u16, &[u8])> {
    let mut at = from;
    std::iter::from_fn(move || {
        if at + 4 > b.len() {
            return None;
        }
        let (kind, len) = (u16_at(b, at), u16_at(b, at + 2) as usize);
        let r = (at, kind, cut(b, at + 4, len));
        at += 4 + len;
        Some(r)
    })
}

/// Letters of a string that may go over several records: each next one begins with a sign of how wide its letters are.
struct Long<'a> {
    parts: Vec<&'a [u8]>,
    part: usize,
    at: usize,
}

impl Long<'_> {
    fn left(&self) -> usize {
        self.parts.get(self.part).map_or(0, |p| p.len() - self.at)
    }

    fn step(&mut self) -> bool {
        while self.left() == 0 {
            self.part += 1;
            self.at = 0;
            if self.part >= self.parts.len() {
                return false;
            }
        }
        true
    }

    fn byte(&mut self) -> Option<u8> {
        if !self.step() {
            return None;
        }
        let b = self.parts[self.part][self.at];
        self.at += 1;
        Some(b)
    }

    fn skip(&mut self, mut n: usize) {
        while n > 0 && self.step() {
            let k = n.min(self.left());
            self.at += k;
            n -= k;
        }
    }

    fn num(&mut self, bytes: u32) -> Option<u32> {
        (0..bytes).try_fold(0, |a, i| Some(a | (self.byte()? as u32) << (i * 8)))
    }

    fn letters(&mut self, mut n: usize, mut wide: bool) -> String {
        let mut out: Vec<u16> = Vec::with_capacity(n.min(70_000));
        while n > 0 {
            if self.left() == 0 {
                if !self.step() {
                    break;
                }
                wide = self.byte().unwrap_or(0) & 1 == 1;
                continue;
            }
            let p = &self.parts[self.part][self.at..];
            let k = if wide { (p.len() / 2).min(n) } else { p.len().min(n) };
            if k == 0 {
                self.at += p.len();
                continue;
            }
            if wide {
                out.extend(p[..k * 2].chunks_exact(2).map(|c| u16_at(c, 0)));
            } else {
                out.extend(p[..k].iter().map(|b| *b as u16));
            }
            self.at += if wide { k * 2 } else { k };
            n -= k;
        }
        String::from_utf16_lossy(&out)
    }

    fn rich(&mut self) -> Option<String> {
        let n = self.num(2)? as usize;
        let f = self.byte()?;
        let runs = if f & 8 != 0 { self.num(2)? as usize } else { 0 };
        let more = if f & 4 != 0 { self.num(4)? as usize } else { 0 };
        let s = self.letters(n, f & 1 == 1);
        self.skip(runs * 4 + more);
        Some(s)
    }
}

/// The sign that Excel uses for characters XML cannot hold must not come about by accident.
fn text(s: &str) -> String {
    esc(&s.replace("_x", "_x005F_x")).replace('\r', "")
}

impl Globals {
    /// A string with its length in `size` bytes in front.
    fn string(&self, b: &[u8], size: usize) -> (String, usize) {
        let n = if size == 1 { b.first().copied().unwrap_or(0) as usize } else { u16_at(b, 0) as usize };
        if self.old {
            return (by_page(cut(b, size, n), self.page), size + n);
        }
        let f = b.get(size).copied().unwrap_or(0);
        let runs = if f & 8 != 0 { u16_at(b, size + 1) as usize * 4 } else { 0 };
        let at = size + 1 + if f & 8 != 0 { 2 } else { 0 } + if f & 4 != 0 { 4 } else { 0 };
        if f & 1 == 1 {
            (utf16(cut(b, at, n * 2)), at + n * 2 + runs)
        } else {
            (cut(b, at, n).iter().map(|c| *c as char).collect(), at + n + runs)
        }
    }

    pub fn rgb(&self, icv: u16) -> Option<[u8; 3]> {
        const FIRST: [[u8; 3]; 8] = [[0; 3], [255; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [255, 0, 255], [0, 255, 255]];
        match icv {
            0..=7 => Some(FIRST[icv as usize]),
            8..=63 => self.palette.get(icv as usize - 8).copied(),
            _ => None,
        }
    }

    /// A colour as attributes; empty — the one of the system.
    fn attr(&self, icv: u16) -> String {
        self.rgb(icv).map_or(String::new(), |c| format!("rgb=\"FF{}\"", hex(c)))
    }

    /// A font by its number: the fourth does not exist.
    pub fn font(&self, i: u16) -> Option<&Font> {
        self.fonts.get(if i > 4 { i as usize - 1 } else { i as usize })
    }

    fn read_font(&self, b: &[u8]) -> Font {
        Font {
            size: (u16_at(b, 0) as f32 / 20.0).clamp(1.0, 409.0),
            italic: u16_at(b, 2) & 2 != 0,
            strike: u16_at(b, 2) & 8 != 0,
            icv: u16_at(b, 4),
            bold: u16_at(b, 6) >= 600,
            under: b.get(10).is_some_and(|u| *u != 0),
            name: self.string(cut(b, 14, 600), 1).0,
        }
    }

    fn read_xf(&self, b: &[u8]) -> Xf {
        let mut x = Xf { font: u16_at(b, 0), format: u16_at(b, 2), ..Xf::default() };
        let a = u16_at(b, 6);
        (x.side, x.wrap, x.vertical) = ((a & 7) as u8, a & 8 != 0, (a >> 4 & 7) as u8);
        if self.old {
            x.turn = [0, 255, 90, 180][(a >> 8 & 3) as usize];
            let (c, d, e, f) = (u16_at(b, 8), u16_at(b, 10), u16_at(b, 12), u16_at(b, 14));
            x.pattern = (d & 63) as u8;
            (x.fore, x.back) = (self.attr(c & 127), self.attr(c >> 7 & 127));
            x.lines = [((e >> 3 & 7) as u8, self.attr(f & 127)), ((e >> 6 & 7) as u8, self.attr(f >> 7 & 127)), ((e & 7) as u8, self.attr(e >> 9 & 127)), ((d >> 6 & 7) as u8, self.attr(d >> 9 & 127))];
        } else {
            x.turn = (a >> 8) as u8;
            x.indent = b.get(8).copied().unwrap_or(0) & 15;
            let (c, d, e) = (u32_at(b, 10), u32_at(b, 14), u16_at(b, 18));
            let at = |v: u32, by: u32| self.attr((v >> by & 127) as u16);
            x.lines = [((c & 15) as u8, at(c, 16)), ((c >> 4 & 15) as u8, at(c, 23)), ((c >> 8 & 15) as u8, at(d, 0)), ((c >> 12 & 15) as u8, at(d, 7))];
            x.pattern = (d >> 26) as u8;
            (x.fore, x.back) = (self.attr(e & 127), self.attr(e >> 7 & 127));
        }
        x
    }
}

/// Colours of newer Excels, written beside the old ones: (what, the colour as attributes).
fn newer(b: &[u8]) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    let mut at = 8;
    for _ in 0..u16_at(b, 6).min(64) {
        let (kind, len) = (u16_at(b, at), u16_at(b, at + 2) as usize);
        if len < 4 {
            break;
        }
        if matches!(kind, 4 | 5 | 7..=10 | 13) {
            let tint = i16_at(b, at + 6) as f64 / 32767.0;
            let v = u32_at(b, at + 8);
            match u16_at(b, at + 4) {
                2 => out.push((kind, format!("rgb=\"FF{}\" tint=\"{tint}\"", hex([v as u8, (v >> 8) as u8, (v >> 16) as u8])))),
                3 => out.push((kind, if tint == 0.0 { format!("theme=\"{v}\"") } else { format!("theme=\"{v}\" tint=\"{tint}\"") })),
                1 if v < 64 => out.push((kind, format!("indexed=\"{v}\" tint=\"{tint}\""))),
                _ => {}
            }
        }
        at += len;
    }
    out
}

const LINES: [&str; 14] = ["none", "thin", "medium", "dashed", "dotted", "thick", "double", "hair", "mediumDashed", "dashDot", "mediumDashDot", "dashDotDot", "mediumDashDotDot", "slantDashDot"];
const PATTERNS: [&str; 19] = [
    "none", "solid", "mediumGray", "darkGray", "lightGray", "darkHorizontal", "darkVertical", "darkDown", "darkUp", "darkGrid", "darkTrellis", "lightHorizontal", "lightVertical", "lightDown", "lightUp", "lightGrid", "lightTrellis",
    "gray125", "gray0625",
];

fn color(tag: &str, attr: &str) -> String {
    if attr.is_empty() { String::new() } else { format!("<{tag} {attr}/>") }
}

impl Globals {
    fn styles(&self) -> String {
        let mut x = String::from("<styleSheet><numFmts>");
        for (id, f) in &self.formats {
            let _ = write!(x, "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", esc(f));
        }
        x += "</numFmts><fonts>";
        let mut font = |f: Option<&Font>, ink: &str| {
            let Some(f) = f else {
                x += "<font/>";
                return;
            };
            let on = |b: bool, t: &str| if b { format!("<{t}/>") } else { String::new() };
            let _ = write!(x, "<font>{}{}{}{}<sz val=\"{}\"/>{}<name val=\"{}\"/></font>", on(f.bold, "b"), on(f.italic, "i"), on(f.under, "u"), on(f.strike, "strike"), f.size, color("color", ink), esc(&f.name));
        };
        font(self.fonts.first(), "");
        for s in &self.xfs {
            let f = self.font(s.font);
            let ink = s.ink.clone().unwrap_or_else(|| f.map_or(String::new(), |f| self.attr(f.icv)));
            font(f, &ink);
        }
        x += "</fonts><fills>";
        for s in &self.xfs {
            let kind = PATTERNS.get(s.pattern as usize).copied().unwrap_or("none");
            let fore = if s.fore.is_empty() && kind != "none" { "rgb=\"FF000000\"" } else { &s.fore };
            let _ = write!(x, "<fill><patternFill patternType=\"{kind}\">{}{}</patternFill></fill>", color("fgColor", fore), color("bgColor", &s.back));
        }
        x += "</fills><borders>";
        for s in &self.xfs {
            x += "<border>";
            for (n, (kind, c)) in ["left", "right", "top", "bottom"].iter().zip(&s.lines) {
                if *kind > 0 {
                    let _ = write!(x, "<{n} style=\"{}\">{}</{n}>", LINES.get(*kind as usize).unwrap_or(&"thin"), color("color", c));
                }
            }
            x += "</border>";
        }
        x += "</borders><cellXfs>";
        for (i, s) in self.xfs.iter().enumerate() {
            let side = ["general", "left", "center", "right", "fill", "justify", "centerContinuous", "distributed"][(s.side & 7) as usize];
            let vertical = ["top", "center", "bottom", "justify", "distributed"].get(s.vertical as usize).unwrap_or(&"bottom");
            let _ = write!(
                x,
                "<xf numFmtId=\"{}\" fontId=\"{}\" fillId=\"{i}\" borderId=\"{i}\"><alignment horizontal=\"{side}\" vertical=\"{vertical}\" wrapText=\"{}\" indent=\"{}\" textRotation=\"{}\"/></xf>",
                s.format,
                i + 1,
                s.wrap as u8,
                s.indent,
                s.turn
            );
        }
        x += "</cellXfs><dxfs>";
        x += &self.dxfs.concat();
        x + "</dxfs></styleSheet>"
    }

    /// The look a rule gives; returns its length.
    fn dxf(&self, b: &[u8], newer: &[(u16, String)]) -> (String, usize) {
        let f = u32_at(b, 0);
        let own_format = u16_at(b, 4) & 1 != 0;
        let mut at = 6;
        let has = |bit: u32| f >> bit & 1 == 1;
        // “not changed” is what these bits say
        let set = |bit: u32| !has(bit);
        let new = |k: u16| newer.iter().find(|n| n.0 == k).map(|n| n.1.clone());
        let mut x = String::from("<dxf>");
        if has(25) {
            if own_format {
                let n = u16_at(b, at) as usize;
                x += &format!("<numFmt numFmtId=\"1000\" formatCode=\"{}\"/>", esc(&self.string(cut(b, at + 2, n), 2).0));
                at += n.max(2);
            } else {
                at += 2;
            }
        }
        if has(26) {
            let p = cut(b, at, 118);
            let (style, skip) = (u32_at(p, 68), u32_at(p, 88));
            x += "<font>";
            if u32_at(p, 100) == 0 {
                x += if u16_at(p, 72) >= 600 { "<b/>" } else { "<b val=\"0\"/>" };
            }
            if skip & 2 == 0 {
                x += if style & 2 != 0 { "<i/>" } else { "<i val=\"0\"/>" };
            }
            if skip & 0x80 == 0 {
                x += if style & 0x80 != 0 { "<strike/>" } else { "<strike val=\"0\"/>" };
            }
            if u32_at(p, 96) == 0 {
                x += if p.get(76).is_some_and(|u| *u != 0) { "<u/>" } else { "<u val=\"none\"/>" };
            }
            let icv = u32_at(p, 80);
            x += &color("color", &new(13).unwrap_or_else(|| if icv < 64 { self.attr(icv as u16) } else { String::new() }));
            x += "</font>";
            at += 118;
        } else if let Some(c) = new(13) {
            x += &format!("<font>{}</font>", color("color", &c));
        }
        if has(27) {
            at += 8;
        }
        let mut lines = String::new();
        if has(28) {
            let (c, d) = (u32_at(b, at), u32_at(b, at + 4));
            let all = [("left", 10, c & 15, c >> 16, 9), ("right", 11, c >> 4 & 15, c >> 23, 10), ("top", 12, c >> 8 & 15, d, 7), ("bottom", 13, c >> 12 & 15, d >> 7, 8)];
            for (n, bit, kind, icv, ext) in all {
                if set(bit) && kind > 0 {
                    let c = new(ext).unwrap_or_else(|| self.attr((icv & 127) as u16));
                    lines += &format!("<{n} style=\"{}\">{}</{n}>", LINES.get(kind as usize).unwrap_or(&"thin"), color("color", &c));
                }
            }
            at += 8;
        }
        if has(29) {
            let (p, c) = (u16_at(b, at) >> 10, u16_at(b, at + 2));
            let fore = new(4).unwrap_or_else(|| if set(17) { self.attr(c & 127) } else { String::new() });
            let back = new(5).unwrap_or_else(|| if set(18) { self.attr(c >> 7 & 127) } else { String::new() });
            let kind = if set(16) && p > 1 { format!(" patternType=\"{}\"", PATTERNS.get(p as usize).unwrap_or(&"solid")) } else { String::new() };
            // in a rule the second colour is the filling
            let (fore, back) = if back.is_empty() { (String::new(), fore) } else { (fore, back) };
            x += &format!("<fill><patternFill{kind}>{}{}</patternFill></fill>", color("fgColor", &fore), color("bgColor", &back));
            at += 4;
        } else if let Some(c) = new(5).or(new(4)) {
            x += &format!("<fill><patternFill>{}</patternFill></fill>", color("bgColor", &c));
        }
        if !lines.is_empty() {
            x += &format!("<border>{lines}</border>");
        }
        if has(30) {
            at += 2;
        }
        (x + "</dxf>", at)
    }
}

// ---------------------------------------------------------------- formulas

/// Functions with a set number of arguments: number, name, how many.
const FUNCS: &[(u16, &str, u8)] = &[
    (0, "COUNT", 1), (1, "IF", 3), (2, "ISNA", 1), (3, "ISERROR", 1), (4, "SUM", 1), (5, "AVERAGE", 1), (6, "MIN", 1), (7, "MAX", 1), (8, "ROW", 0), (9, "COLUMN", 0), (12, "STDEV", 1), (24, "ABS", 1), (25, "INT", 1), (27, "ROUND", 2),
    (31, "MID", 3), (32, "LEN", 1), (33, "VALUE", 1), (34, "TRUE", 0), (35, "FALSE", 0), (36, "AND", 1), (37, "OR", 1), (38, "NOT", 1), (39, "MOD", 2), (65, "DATE", 3), (67, "DAY", 1), (68, "MONTH", 1), (69, "YEAR", 1), (70, "WEEKDAY", 1),
    (82, "SEARCH", 2), (111, "CHAR", 1), (112, "LOWER", 1), (113, "UPPER", 1), (115, "LEFT", 1), (116, "RIGHT", 1), (117, "EXACT", 2), (118, "TRIM", 1), (124, "FIND", 2), (126, "ISERR", 1), (127, "ISTEXT", 1), (128, "ISNUMBER", 1),
    (129, "ISBLANK", 1), (130, "T", 1), (131, "N", 1), (169, "COUNTA", 1), (190, "ISNONTEXT", 1), (193, "STDEVP", 1), (198, "ISLOGICAL", 1), (212, "ROUNDUP", 2), (213, "ROUNDDOWN", 2), (221, "TODAY", 0), (227, "MEDIAN", 1),
    (285, "FLOOR", 2), (325, "LARGE", 2), (326, "SMALL", 2), (346, "COUNTIF", 2), (347, "COUNTBLANK", 1),
];

fn error(code: u8) -> &'static str {
    match code {
        0 => "#NULL!",
        7 => "#DIV/0!",
        15 => "#VALUE!",
        23 => "#REF!",
        29 => "#NAME?",
        36 => "#NUM!",
        _ => "#N/A",
    }
}

/// A formula as it is typed, for the cell at the corner of its rule; None — with something not known here.
fn formula(b: &[u8], old: bool, at: (u16, u16)) -> Option<String> {
    let mut s: Vec<String> = Vec::new();
    let mut i = 0;
    let cell = |row: u16, col: u16, near: bool| {
        // the upper bits say which part moves with the cell
        let (r_rel, c_rel) = (col & 0x8000 != 0, col & 0x4000 != 0);
        let (mut r, mut c) = (row as i32, (col & 0x3FFF) as i32);
        if near {
            if r_rel {
                r = (at.0 as i32 + row as i16 as i32) & 0xFFFF;
            }
            if c_rel {
                c = (at.1 as i32 + (col & 0xFF) as u8 as i8 as i32) & 0xFF;
            }
        }
        format!("{}{}{}{}", if c_rel { "" } else { "$" }, col_name(c as u32), if r_rel { "" } else { "$" }, r + 1)
    };
    // the layout of references in Excel 95 is another one
    if old && b.iter().any(|t| matches!(t & 0x1F, 4 | 5 | 0xC | 0xD) && t & 0x60 != 0) {
        return None;
    }
    while let Some(&t) = b.get(i) {
        i += 1;
        let kind = if t >= 0x40 { t & 0x1F | 0x20 } else { t };
        match kind {
            0x03..=0x11 => {
                let sign = ["+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",", ":"][kind as usize - 3];
                let (y, x) = (s.pop()?, s.pop()?);
                s.push(format!("{x}{sign}{y}"));
            }
            0x12 => {}
            0x13 => {
                let x = s.pop()?;
                s.push(format!("-{x}"));
            }
            0x14 => s.last_mut()?.push('%'),
            0x15 => {
                let x = s.pop()?;
                s.push(format!("({x})"));
            }
            0x16 => s.push(String::new()),
            0x17 => {
                let n = *b.get(i)? as usize;
                let wide = !old && *b.get(i + 1)? & 1 == 1;
                i += if old { 1 } else { 2 };
                let v = if wide { utf16(cut(b, i, n * 2)) } else { cut(b, i, n).iter().map(|c| *c as char).collect() };
                i += if wide { n * 2 } else { n };
                s.push(format!("\"{}\"", v.replace('"', "\"\"")));
            }
            0x19 => {
                let (what, n) = (*b.get(i)?, u16_at(b, i + 1) as usize);
                i += 3;
                if what & 4 != 0 {
                    i += (n + 1) * 2;
                }
                if what & 0x10 != 0 {
                    let x = s.pop()?;
                    s.push(format!("SUM({x})"));
                }
            }
            0x1C => {
                s.push(error(*b.get(i)?).into());
                i += 1;
            }
            0x1D => {
                s.push(if *b.get(i)? != 0 { "TRUE" } else { "FALSE" }.into());
                i += 1;
            }
            0x1E => {
                s.push(u16_at(b, i).to_string());
                i += 2;
            }
            0x1F => {
                s.push(f64_at(b, i).to_string());
                i += 8;
            }
            0x21 | 0x22 => {
                let n = if kind == 0x22 { Some(*b.get(i)? as usize & 0x7F) } else { None };
                i += (kind == 0x22) as usize;
                let id = u16_at(b, i) & 0x7FFF;
                i += 2;
                let f = FUNCS.iter().find(|f| f.0 == id)?;
                let n = n.unwrap_or(f.2 as usize);
                let from = s.len().checked_sub(n)?;
                let args = s.split_off(from).join(",");
                s.push(format!("{}({args})", f.1));
            }
            0x24 | 0x2C => {
                s.push(cell(u16_at(b, i), u16_at(b, i + 2), kind == 0x2C));
                i += 4;
            }
            0x25 | 0x2D => {
                let near = kind == 0x2D;
                s.push(format!("{}:{}", cell(u16_at(b, i), u16_at(b, i + 4), near), cell(u16_at(b, i + 2), u16_at(b, i + 6), near)));
                i += 8;
            }
            _ => return None,
        }
        if s.len() > 200 || s.last().is_some_and(|s| s.len() > 8000) {
            return None;
        }
    }
    s.pop().filter(|_| s.is_empty())
}

// ---------------------------------------------------------------- rules

/// Letters of the ranges of all the rules of a sheet: every rule has a copy of them.
const MAX_RANGES: usize = 32 << 20;
const OPERATORS: [&str; 9] = ["", "between", "notBetween", "equal", "notEqual", "greaterThan", "lessThan", "greaterThanOrEqual", "lessThanOrEqual"];
const ICONS: [&str; 17] = [
    "3Arrows", "3ArrowsGray", "3Flags", "3TrafficLights1", "3TrafficLights2", "3Signs", "3Symbols", "3Symbols2", "4Arrows", "4ArrowsGray", "4RedToBlack", "4Rating", "4TrafficLights", "5Arrows", "5ArrowsGray", "5Rating", "5Quarters",
];

/// The cells of a rule and the one its formulas are written for.
fn cells_of(b: &[u8]) -> (String, (u16, u16)) {
    let mut on = Vec::new();
    for i in 0..(u16_at(b, 8) as usize).min(b.len().saturating_sub(10) / 8).min(5000) {
        let v = [0, 2, 4, 6].map(|k| u16_at(b, 10 + i * 8 + k));
        on.push(format!("{}{}:{}{}", col_name(v[2] as u32), v[0] as u32 + 1, col_name(v[3] as u32), v[1] as u32 + 1));
    }
    (on.join(" "), (u16_at(b, 0), u16_at(b, 4)))
}

impl Globals {
    fn look(&mut self, b: &[u8], new: &[(u16, String)]) -> usize {
        let (x, _) = self.dxf(b, new);
        self.dxfs.push(x);
        self.dxfs.len() - 1
    }

    /// The kind of a rule by the name the newer Excel has for it; what the formulas say is kept else.
    fn template(kind: u16, p: &[u8], r: &mut Rule) {
        let v = u16_at(p, 1);
        let (name, more) = match kind {
            5 => {
                let f = p.first().copied().unwrap_or(0);
                ("top10", format!(" rank=\"{v}\" bottom=\"{}\" percent=\"{}\"", (f & 1 == 0) as u8, f >> 1 & 1))
            }
            7 => ("uniqueValues", String::new()),
            0x1B => ("duplicateValues", String::new()),
            0x19 | 0x1A | 0x1D | 0x1E => {
                let dev = u16_at(p, 0);
                let dev = if dev > 0 && dev < 10 { format!(" stdDev=\"{dev}\"") } else { String::new() };
                ("aboveAverage", format!(" aboveAverage=\"{}\" equalAverage=\"{}\"{dev}", (kind & 1) as u8, (kind >= 0x1D) as u8))
            }
            _ => return,
        };
        r.kind = format!("type=\"{name}\"{more}");
        r.inner.clear();
    }

    /// A rule of Excel 97–2003.
    fn old_rule(&mut self, b: &[u8], on: &(String, (u16, u16))) -> Rule {
        let (kind, op) = (b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0));
        let (n, m) = (u16_at(b, 2) as usize, u16_at(b, 4) as usize);
        let (dxf, len) = self.dxf(cut(b, 6, usize::MAX), &[]);
        self.dxfs.push(dxf);
        let mut r = Rule { dxf: Some(self.dxfs.len() - 1), ..Rule::default() };
        self.said(&mut r, kind, op, cut(b, 6 + len, n), cut(b, 6 + len + n, m), on.1);
        r
    }

    fn said(&self, r: &mut Rule, kind: u8, op: u8, one: &[u8], two: &[u8], at: (u16, u16)) {
        r.kind = match kind {
            1 => format!("type=\"cellIs\" operator=\"{}\"", OPERATORS.get(op as usize).unwrap_or(&"")),
            _ => "type=\"expression\"".into(),
        };
        for f in [one, two].iter().filter(|f| !f.is_empty()) {
            match formula(f, self.old, at) {
                Some(f) => r.inner += &format!("<formula>{}</formula>", esc(&f)),
                // the reader is told that a rule is missing
                None => r.kind = "type=\"unknown\"".into(),
            }
        }
    }

    /// A rule of Excel 2007 and later in the old file.
    fn new_rule(&mut self, b: &[u8], at: (u16, u16)) -> Rule {
        let b = cut(b, 12, usize::MAX);
        let (kind, op) = (b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0));
        let (n, m, len) = (u16_at(b, 2) as usize, u16_at(b, 4) as usize, u32_at(b, 6) as usize);
        let mut r = Rule::default();
        let mut i = 10;
        if len == 0 {
            i += 2;
        } else {
            r.dxf = Some(self.twelve(cut(b, i, len)));
            i = i.saturating_add(len);
        }
        self.said(&mut r, kind, op, cut(b, i, n), cut(b, i.saturating_add(n), m), at);
        i = i.saturating_add(n + m);
        i = i.saturating_add(2 + u16_at(b, i) as usize);
        r.stop = b.get(i).is_some_and(|f| f & 2 != 0);
        r.priority = u16_at(b, i + 1);
        let template = u16_at(b, i + 3);
        let size = b.get(i + 5).copied().unwrap_or(0) as usize;
        if kind <= 2 || kind == 5 {
            Self::template(template, cut(b, i + 6, size), &mut r);
        }
        let b = cut(b, i + 6 + size, usize::MAX);
        match kind {
            3 => self.scale(b, &mut r, at),
            4 => self.bars(b, &mut r, at),
            6 => self.icons(b, &mut r, at),
            _ => {}
        }
        r
    }

    fn twelve(&mut self, b: &[u8]) -> usize {
        let len = self.dxf(b, &[]).1;
        let new = newer(cut(b, len, usize::MAX));
        self.look(b, &new)
    }

    /// A bound: as an element, and its length.
    fn bound(&self, b: &[u8], more: &str, at: (u16, u16)) -> (String, usize) {
        let kind = b.first().copied().unwrap_or(0);
        let n = u16_at(b, 1) as usize;
        let name = match kind {
            1 => "num",
            2 => "min",
            3 => "max",
            4 => "percent",
            5 => "percentile",
            _ => "formula",
        };
        let (val, len) = if n > 0 {
            (formula(cut(b, 3, n), self.old, at).unwrap_or_default(), 3 + n)
        } else if kind == 2 || kind == 3 {
            (String::new(), 3)
        } else {
            (f64_at(b, 3).to_string(), 11)
        };
        (format!("<cfvo type=\"{name}\" val=\"{}\"{more}/>", esc(&val)), len)
    }

    fn paint(b: &[u8]) -> String {
        let (kind, v, tint) = (u32_at(b, 0), u32_at(b, 4), f64_at(b, 8));
        let tint = if tint.is_finite() { tint.clamp(-1.0, 1.0) } else { 0.0 };
        match kind {
            1 => format!("<color indexed=\"{v}\" tint=\"{tint}\"/>"),
            3 => format!("<color theme=\"{v}\" tint=\"{tint}\"/>"),
            _ => format!("<color rgb=\"FF{}\" tint=\"{tint}\"/>", hex([v as u8, (v >> 8) as u8, (v >> 16) as u8])),
        }
    }

    fn scale(&self, b: &[u8], r: &mut Rule, at: (u16, u16)) {
        let (n, m) = (b.get(3).copied().unwrap_or(0).min(3), b.get(4).copied().unwrap_or(0).min(3));
        let mut i = 6;
        let (mut bounds, mut paints) = (String::new(), String::new());
        for _ in 0..n {
            let (x, len) = self.bound(cut(b, i, usize::MAX), "", at);
            bounds += &x;
            i += len + 8;
        }
        for _ in 0..m {
            paints += &Self::paint(cut(b, i + 8, 16));
            i += 24;
        }
        r.kind = "type=\"colorScale\"".into();
        r.inner = format!("<colorScale>{bounds}{paints}</colorScale>");
    }

    fn bars(&self, b: &[u8], r: &mut Rule, at: (u16, u16)) {
        let f = b.get(3).copied().unwrap_or(0);
        let (min, max) = (b.get(4).copied().unwrap_or(10), b.get(5).copied().unwrap_or(90));
        let paint = Self::paint(cut(b, 6, 16));
        let (one, len) = self.bound(cut(b, 22, usize::MAX), "", at);
        let (two, _) = self.bound(cut(b, 22 + len, usize::MAX), "", at);
        r.kind = "type=\"dataBar\"".into();
        r.inner = format!("<dataBar minLength=\"{min}\" maxLength=\"{max}\" showValue=\"{}\" negativeBarColorSameAsPositive=\"1\" axisPosition=\"none\">{one}{two}{paint}</dataBar>", (f & 2 == 0) as u8);
    }

    fn icons(&self, b: &[u8], r: &mut Rule, at: (u16, u16)) {
        let (n, set, f) = (b.get(3).copied().unwrap_or(0).min(5), b.get(4).copied().unwrap_or(0), b.get(5).copied().unwrap_or(0));
        let mut i = 6;
        let mut bounds = String::new();
        for _ in 0..n {
            let len = self.bound(cut(b, i, usize::MAX), "", at).1;
            let more = if b.get(i + len) == Some(&0) { " gte=\"0\"" } else { "" };
            bounds += &self.bound(cut(b, i, usize::MAX), more, at).0;
            i += len + 5;
        }
        r.kind = "type=\"iconSet\"".into();
        r.inner = format!("<iconSet iconSet=\"{}\" showValue=\"{}\" reverse=\"{}\">{bounds}</iconSet>", ICONS.get(set as usize).unwrap_or(&"3Arrows"), (f & 1 == 0) as u8, f >> 2 & 1);
    }
}

// ---------------------------------------------------------------- the workbook

/// Office colours: a number of the palette or red, green and blue.
pub fn ink(g: &Globals, v: u32) -> String {
    match v >> 24 {
        8 => hex(g.rgb(v as u16).unwrap_or(if v as u16 == 64 { [0; 3] } else { [255; 3] })),
        _ => hex([v as u8, (v >> 8) as u8, (v >> 16) as u8]),
    }
}

pub fn convert(c: &Cfb) -> Result<Vec<u8>, Fault> {
    // a file for both Excel 95 and 97 has two books
    let (b, old) = match c.stream("Workbook") {
        Some(b) => (b, false),
        None => (c.stream("Book").ok_or(Fault::Damaged)?, true),
    };
    let mut g = Globals { old, page: 1252, fonts: Vec::new(), formats: HashMap::new(), palette: OLD.iter().take(56).map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect(), xfs: Vec::new(), dxfs: Vec::new() };
    let mut sheets: Vec<(usize, u8, u8, String)> = Vec::new();
    let (mut xfs, mut ext, mut art, mut theme) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut texts: Vec<String> = Vec::new();
    let (mut from_1904, mut active) = (false, 0);
    let mut links: Vec<u16> = Vec::new();
    let mut first = true;
    let mut last = 0;
    let all: Vec<_> = records(&b, 0).take_while(|r| r.1 != 0x0A).collect();
    for (n, (_, kind, r)) in all.iter().enumerate() {
        if first {
            if *kind != 0x809 {
                return Err(Fault::Damaged);
            }
            first = false;
            // Excel 95 may keep its book under the newer name
            g.old = u16_at(r, 0) < 0x600;
        }
        match kind {
            0x2F => return Err(Fault::Password),
            0x42 => g.page = u16_at(r, 0),
            0x22 => from_1904 = u16_at(r, 0) == 1,
            0x3D => active = u16_at(r, 10),
            0x85 if sheets.len() < MAX_SHEETS => {
                let name = g.string(cut(r, 6, 600), 1).0;
                sheets.push((u32_at(r, 0) as usize, r.get(4).copied().unwrap_or(0) & 3, r.get(5).copied().unwrap_or(0), name));
            }
            0x31 | 0x231 if g.fonts.len() < 20_000 => {
                let f = g.read_font(r);
                g.fonts.push(f);
            }
            0x41E => {
                let s = g.string(cut(r, 2, usize::MAX), if g.old { 1 } else { 2 }).0;
                g.formats.insert(u16_at(r, 0), s);
            }
            0xE0 if xfs.len() < 65_000 => xfs.push(*r),
            0x87D => ext.push(*r),
            0x92 => {
                for i in 0..(u16_at(r, 0) as usize).min(56) {
                    let c = cut(r, 2 + i * 4, 3);
                    if let (Some(p), [x, y, z]) = (g.palette.get_mut(i), c) {
                        *p = [*x, *y, *z];
                    }
                }
            }
            0x896 => theme.extend_from_slice(cut(r, 16, usize::MAX)),
            0x87F | 0x812 if last == 0x896 => {
                theme.extend_from_slice(cut(r, 12, usize::MAX));
                continue;
            }
            // the sheets the references of the charts mean
            0x17 if !g.old => links.extend((0..(u16_at(r, 0) as usize).min(r.len().saturating_sub(2) / 6)).map(|i| u16_at(r, 4 + i * 6))),
            0xEB => art.extend_from_slice(r),
            0x3C if last == 0xEB => {
                art.extend_from_slice(r);
                continue;
            }
            0x3C => continue,
            0xFC => {
                let mut l = Long { parts: vec![*r], part: 0, at: 0 };
                l.parts.extend(all[n + 1..].iter().take_while(|r| r.1 == 0x3C).map(|r| r.2));
                l.skip(8);
                let mut left = u32_at(r, 4);
                while left > 0 && texts.len() < MAX_CELLS {
                    let Some(s) = l.rich() else { break };
                    texts.push(s);
                    left -= 1;
                }
            }
            _ => {}
        }
        last = *kind;
    }
    g.xfs = xfs.iter().map(|x| g.read_xf(x)).collect();
    for e in ext {
        let new = newer(cut(e, 12, usize::MAX));
        let Some(x) = g.xfs.get_mut(u16_at(e, 14) as usize) else { continue };
        for (k, c) in new {
            match k {
                4 => x.fore = c,
                5 => x.back = c,
                7 => x.lines[2].1 = c,
                8 => x.lines[3].1 = c,
                9 => x.lines[0].1 = c,
                10 => x.lines[1].1 = c,
                _ => x.ink = Some(c),
            }
        }
    }
    if sheets.is_empty() {
        // one sheet without a book around it
        sheets.push((0, 0, 0, "Sheet1".into()));
    }
    let blips = escher::records(&art).filter(|r| r.kind == 0xF000).flat_map(|r| escher::records(r.body).filter(|r| r.kind == 0xF001).map(|r| r.body.to_vec()).collect::<Vec<_>>()).flat_map(|s| escher::blips(&s, None)).collect::<Vec<_>>();

    let mut pack = Pack::new();
    let mut book = format!("<workbook><workbookPr date1904=\"{}\"/><bookViews><workbookView activeTab=\"{active}\"/></bookViews><sheets>", from_1904 as u8);
    let mut rels = Vec::new();
    for (i, p) in blips.iter().enumerate() {
        if let Some((ext, b)) = p {
            pack.add(&format!("xl/media/image{}.{ext}", i + 1), b);
        }
    }
    let (mut charts, mut left) = (0, MAX_CELLS);
    // (a thousand sheets may name one place of the file)
    let mut seen = std::collections::HashSet::new();
    let mut read: Vec<Read> = sheets.iter().map(|s| if s.2 == 6 || !seen.insert(s.0) { Read::default() } else { sheet(&b, s.0, &mut g, &mut left) }).collect();
    // a chart names the cells it is made of
    let mut wanted: BTreeMap<u16, Vec<[u16; 4]>> = BTreeMap::new();
    for c in read.iter().flat_map(|r| &r.charts) {
        for (link, a) in c.wanted() {
            if let Some(s) = links.get(link as usize) {
                wanted.entry(*s).or_default().push(a);
            }
        }
    }
    let mut found: HashMap<(u16, u16, u16), String> = HashMap::new();
    for (s, areas) in &wanted {
        if let Some(k) = sheets.get(*s as usize) {
            values(&b, k.0, &g, areas, &texts, |row, col, v| {
                found.insert((*s, row, col), v);
            });
        }
    }
    for c in read.iter_mut().flat_map(|r| &mut r.charts) {
        c.fill(&|link, row, col| found.get(&(*links.get(link as usize)?, row, col)).cloned());
    }
    for (i, (_, hidden, kind, name)) in sheets.iter().enumerate() {
        // a module of Visual Basic is no sheet
        if *kind == 6 {
            continue;
        }
        let id = format!("rId{}", i + 1);
        let state = ["", " state=\"hidden\"", " state=\"veryHidden\""].get(*hidden as usize).unwrap_or(&"");
        let _ = write!(book, "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"{id}\"{state}/>", esc(name), i + 1);
        let s = std::mem::take(&mut read[i]);
        let part = format!("xl/worksheets/sheet{}.xml", i + 1);
        rels.push((id, if *kind == 2 { "chartsheet" } else { "worksheet" }, format!("worksheets/sheet{}.xml", i + 1)));
        let mut own = Vec::new();
        let drawing = draw(&g, &s, &blips, charts + 1, &mut own);
        for c in &s.charts {
            charts += 1;
            pack.add(&format!("xl/charts/chart{charts}.xml"), super::xlschart::write(c, &g).as_bytes());
        }
        if let Some(d) = drawing {
            pack.add(&format!("xl/drawings/drawing{}.xml", i + 1), d.as_bytes());
            pack.rels(&format!("xl/drawings/drawing{}.xml", i + 1), &own);
            pack.rels(&part, &[("rId1".into(), "drawing", format!("../drawings/drawing{}.xml", i + 1))]);
        }
        pack.add(&part, s.xml.as_bytes());
    }
    book += "</sheets></workbook>";
    let mut x = String::from("<sst>");
    for s in &texts {
        let _ = write!(x, "<si><t xml:space=\"preserve\">{}</t></si>", text(s));
    }
    pack.add("xl/sharedStrings.xml", (x + "</sst>").as_bytes());
    pack.add("xl/styles.xml", g.styles().as_bytes());
    let own = zip::ZipArchive::new(std::io::Cursor::new(&theme[..])).ok().and_then(|mut z| {
        use std::io::Read;
        let mut v = Vec::new();
        z.by_name("theme/theme/theme1.xml").ok()?.take(16 << 20).read_to_end(&mut v).ok()?;
        Some(v)
    });
    pack.add("xl/theme/theme1.xml", own.as_deref().unwrap_or(super::THEME.as_bytes()));
    for (id, kind, to) in [("t", "theme", "theme/theme1.xml"), ("s", "styles", "styles.xml"), ("x", "sharedStrings", "sharedStrings.xml")] {
        rels.push((id.into(), kind, to.into()));
    }
    pack.add("xl/workbook.xml", book.as_bytes());
    pack.rels("xl/workbook.xml", &rels);
    Ok(pack.finish("xl/workbook.xml"))
}

/// What stands in the cells of these areas.
fn values(b: &[u8], from: usize, g: &Globals, areas: &[[u16; 4]], texts: &[String], mut tell: impl FnMut(u16, u16, String)) {
    let mut deep = 0;
    let mut waits = None;
    let rk = |v: u32| {
        let n = if v & 2 != 0 { (v as i32 >> 2) as f64 } else { f64::from_bits(((v & !3) as u64) << 32) };
        (if v & 1 != 0 { n / 100.0 } else { n }).to_string()
    };
    for (_, kind, r) in records(b, from) {
        match kind {
            0x809 => deep += 1,
            0x0A => {
                deep -= 1;
                if deep <= 0 {
                    break;
                }
            }
            _ => {}
        }
        if deep > 1 {
            continue;
        }
        let (row, col) = (u16_at(r, 0), u16_at(r, 2));
        let inside = |col: u16| areas.iter().any(|a| (a[0]..=a[1]).contains(&row) && (a[2]..=a[3]).contains(&col));
        match kind {
            0xBD => {
                for i in 0..r.len().saturating_sub(6) / 6 {
                    let c = col.saturating_add(i as u16);
                    if inside(c) {
                        tell(row, c, rk(u32_at(r, 6 + i * 6)));
                    }
                }
            }
            0x207 => {
                if let Some((row, col)) = waits.take() {
                    tell(row, col, g.string(r, 2).0);
                }
            }
            0x27E | 0x203 | 0x204 | 0xD6 | 0xFD | 0x06 | 0x206 | 0x406 if inside(col) => match kind {
                0x27E => tell(row, col, rk(u32_at(r, 6))),
                0x203 => tell(row, col, f64_at(r, 6).to_string()),
                0x204 | 0xD6 => tell(row, col, g.string(cut(r, 6, usize::MAX), 2).0),
                0xFD => tell(row, col, texts.get(u32_at(r, 6) as usize).cloned().unwrap_or_default()),
                _ if u16_at(r, 12) != 0xFFFF => tell(row, col, f64_at(r, 6).to_string()),
                _ if r.get(6) == Some(&0) => waits = Some((row, col)),
                _ => {}
            },
            _ => {}
        }
    }
}

#[derive(Default)]
struct Read {
    xml: String,
    art: Drawing,
    charts: Vec<super::xlschart::Chart>,
    /// The sheet is a chart itself.
    whole: bool,
}

fn sheet(b: &[u8], from: usize, g: &mut Globals, left: &mut usize) -> Read {
    let mut s = Read::default();
    let mut rows: BTreeMap<u16, Row> = BTreeMap::new();
    let (mut cols, mut joined, mut head) = (String::new(), String::new(), String::new());
    let (mut wide, mut chars) = (None, 8);
    let (mut frozen, mut grid) = (false, true);
    let mut pane = None;
    let mut rules: Vec<Rule> = Vec::new();
    let mut ranges = 0;
    let mut groups: HashMap<u16, (String, (u16, u16))> = HashMap::new();
    let mut now = (0, (String::new(), (0, 0)));
    let mut count = 0u16;
    let mut control = false;
    // a formula whose text comes in a record of its own
    let mut waits: Option<(u16, u16, u16)> = None;
    let (mut deep, mut begun) = (0, false);
    let mut chart: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut last = 0u16;
    // letters and looks of a text box still to come
    let mut note: Option<(Vec<u8>, usize, usize, Vec<u8>, String)> = None;
    let at3 = |r: &[u8]| (u16_at(r, 0), u16_at(r, 2), u16_at(r, 4));
    for (_, kind, r) in records(b, from) {
        if kind == 0x809 {
            deep += 1;
            if !begun {
                begun = true;
                s.whole = u16_at(r, 2) == 0x20;
            }
            if deep > 1 || s.whole {
                chart.clear();
            }
            last = kind;
            continue;
        }
        if kind == 0x0A {
            deep -= 1;
            if deep == 1 || s.whole {
                s.charts.push(super::xlschart::Chart::new(std::mem::take(&mut chart)));
                if let Some(o) = s.art.objects.last_mut().filter(|_| deep == 1) {
                    o.1 = Some(s.charts.len() - 1);
                }
            }
            if deep <= 0 {
                break;
            }
            last = 0x5D;
            continue;
        }
        if deep > 1 || s.whole {
            chart.push((kind, r.to_vec()));
            continue;
        }
        let mut cell = |row: u16, col: u16, xf: u16, inner: &str| {
            if *left > 0 {
                *left -= 1;
                let e = rows.entry(row).or_insert(Row { high: None, hidden: false, cells: Vec::new() });
                e.cells.push((col, format!("<c r=\"{}{}\" s=\"{xf}\"{inner}</c>", col_name(col as u32), row as u32 + 1)));
            }
        };
        let rk = |v: u32| {
            let n = if v & 2 != 0 { (v as i32 >> 2) as f64 } else { f64::from_bits(((v & !3) as u64) << 32) };
            if v & 1 != 0 { n / 100.0 } else { n }
        };
        match kind {
            0x55 => chars = u16_at(r, 0).min(255),
            0x99 => wide = Some(u16_at(r, 0) as f64 / 256.0),
            0x7D => {
                let _ = write!(cols, "<col min=\"{}\" max=\"{}\" width=\"{}\" hidden=\"{}\"/>", u16_at(r, 0) as u32 + 1, u16_at(r, 2) as u32 + 1, u16_at(r, 4) as f64 / 256.0, u16_at(r, 8) & 1);
            }
            0x208 => {
                let e = rows.entry(u16_at(r, 0)).or_insert(Row { high: None, hidden: false, cells: Vec::new() });
                e.high = Some((u16_at(r, 6) & 0x7FFF) as f32 / 20.0);
                e.hidden = u16_at(r, 12) & 0x20 != 0;
            }
            0x201 | 0x01 => {
                let (a, c, x) = at3(r);
                cell(a, c, x, ">");
            }
            0xBE => {
                for i in 0..r.len().saturating_sub(6) / 2 {
                    cell(u16_at(r, 0), u16_at(r, 2).saturating_add(i as u16), u16_at(r, 4 + i * 2), ">");
                }
            }
            0x27E => {
                let (a, c, x) = at3(r);
                cell(a, c, x, &format!("><v>{}</v>", rk(u32_at(r, 6))));
            }
            0xBD => {
                for i in 0..r.len().saturating_sub(6) / 6 {
                    cell(u16_at(r, 0), u16_at(r, 2).saturating_add(i as u16), u16_at(r, 4 + i * 6), &format!("><v>{}</v>", rk(u32_at(r, 6 + i * 6))));
                }
            }
            0x203 => {
                let (a, c, x) = at3(r);
                cell(a, c, x, &format!("><v>{}</v>", f64_at(r, 6)));
            }
            0x204 | 0xD6 => {
                let (a, c, x) = at3(r);
                let t = g.string(cut(r, 6, usize::MAX), 2).0;
                cell(a, c, x, &format!(" t=\"str\"><v>{}</v>", text(&t)));
            }
            0xFD => {
                let (a, c, x) = at3(r);
                cell(a, c, x, &format!(" t=\"s\"><v>{}</v>", u32_at(r, 6)));
            }
            0x205 => {
                let (a, c, x) = at3(r);
                let v = r.get(6).copied().unwrap_or(0);
                if r.get(7) == Some(&1) {
                    cell(a, c, x, &format!(" t=\"e\"><v>{}</v>", error(v)));
                } else {
                    cell(a, c, x, &format!(" t=\"b\"><v>{v}</v>"));
                }
            }
            0x06 | 0x206 | 0x406 => {
                let (a, c, x) = at3(r);
                if u16_at(r, 12) == 0xFFFF {
                    let v = r.get(8).copied().unwrap_or(0);
                    match r.get(6) {
                        Some(0) => waits = Some((a, c, x)),
                        Some(1) => cell(a, c, x, &format!(" t=\"b\"><v>{v}</v>")),
                        Some(2) => cell(a, c, x, &format!(" t=\"e\"><v>{}</v>", error(v))),
                        _ => cell(a, c, x, " t=\"str\"><v></v>"),
                    }
                } else {
                    cell(a, c, x, &format!("><v>{}</v>", f64_at(r, 6)));
                }
            }
            0x207 => {
                if let Some((a, c, x)) = waits.take() {
                    cell(a, c, x, &format!(" t=\"str\"><v>{}</v>", text(&g.string(r, 2).0)));
                }
            }
            0xE5 => {
                for i in 0..(u16_at(r, 0) as usize).min(r.len().saturating_sub(2) / 8) {
                    let v = [0, 2, 4, 6].map(|k| u16_at(r, 2 + i * 8 + k) as u32);
                    let _ = write!(joined, "<mergeCell ref=\"{}{}:{}{}\"/>", col_name(v[2]), v[0] + 1, col_name(v[3]), v[1] + 1);
                }
            }
            0x23E => {
                let f = u16_at(r, 0);
                (grid, frozen) = (f & 2 != 0, f & 8 != 0);
            }
            0x41 => pane = Some((u16_at(r, 0), u16_at(r, 2))),
            0x1B0 | 0x879 => {
                let r = if kind == 0x879 { cut(r, 12, usize::MAX) } else { r };
                now = (u16_at(r, 2) >> 1, cells_of(cut(r, 4, usize::MAX)));
                groups.insert(now.0, now.1.clone());
                count = 0;
            }
            0x1B1 if rules.len() < 20_000 && ranges < MAX_RANGES => {
                ranges += now.1.0.len();
                let mut x = g.old_rule(r, &now.1);
                (x.group, x.index, x.on, x.priority) = (now.0, count, now.1.0.clone(), 1000 + rules.len() as u16);
                rules.push(x);
                count += 1;
            }
            0x87A if rules.len() < 20_000 && ranges < MAX_RANGES => {
                ranges += now.1.0.len();
                let mut x = g.new_rule(r, now.1.1);
                (x.group, x.index, x.on) = (u16::MAX, 0, now.1.0.clone());
                rules.push(x);
            }
            0x87B => {
                let b = cut(r, 12, usize::MAX);
                let id = u16_at(b, 4);
                if u32_at(b, 0) != 0 {
                    now = (id, groups.get(&id).cloned().unwrap_or_default());
                } else if let Some(k) = rules.iter().position(|r| r.group == id && r.index == u16_at(b, 6)) {
                    let f = b.get(12).copied().unwrap_or(0);
                    rules[k].priority = u16_at(b, 10);
                    rules[k].stop = f & 2 != 0;
                    let mut at = 14;
                    if b.get(13).is_some_and(|h| *h != 0) {
                        let len = u32_at(b, at) as usize;
                        if len > 0 {
                            rules[k].dxf = Some(g.twelve(cut(b, at + 4, len)));
                        }
                        at = at.saturating_add(4 + if len == 0 { 2 } else { len });
                    }
                    Globals::template(b.get(9).copied().unwrap_or(0) as u16, cut(b, at + 1, 16), &mut rules[k]);
                }
            }
            0xEC => s.art.bytes.extend_from_slice(r),
            0x5D => {
                // the first part of an object says what it is
                let kind = if u16_at(r, 0) == 0x15 { u16_at(r, 4) } else { u16_at(r, 4) };
                control |= matches!(kind, 7 | 11..=13 | 16..=18 | 20 if kind != 20);
                s.art.objects.push((kind, None));
            }
            0x1B6 => {
                let (n, runs) = (u16_at(r, 10) as usize, u16_at(r, 12) as usize);
                if n == 0 {
                    s.art.texts.push(String::new());
                } else {
                    note = Some((r.to_vec(), n, runs, Vec::new(), String::new()));
                }
            }
            0x3C => {
                if let Some(t) = &mut note {
                    if t.1 > 0 {
                        let wide = r.first().is_some_and(|f| f & 1 == 1);
                        let v = cut(r, 1, usize::MAX);
                        let part = if wide { utf16(v) } else { v.iter().map(|c| *c as char).collect() };
                        t.1 = t.1.saturating_sub(if wide { v.len() / 2 } else { v.len() }.max(1));
                        t.4 += &part;
                    } else {
                        t.3.extend_from_slice(r);
                    }
                    if t.1 == 0 && t.3.len() >= t.2 {
                        let t = note.take().unwrap_or_default();
                        s.art.texts.push(boxed(g, &t.0, &t.4, &t.3));
                    }
                } else if matches!(last, 0xEC | 0x5D | 0x1B6 | 0x3C) {
                    s.art.bytes.extend_from_slice(r);
                }
            }
            _ => {}
        }
        last = kind;
    }
    if s.whole {
        s.xml = "<chartsheet><drawing r:id=\"rId1\"/></chartsheet>".into();
        return s;
    }
    let wide = wide.unwrap_or_else(|| ((chars as f64 * 7.0 + 5.0) / 8.0).ceil() * 8.0 / 7.0);
    let _ = write!(head, "<worksheet><sheetViews><sheetView showGridLines=\"{}\">", grid as u8);
    if let Some((x, y)) = pane.filter(|_| frozen) {
        let _ = write!(head, "<pane xSplit=\"{x}\" ySplit=\"{y}\" state=\"frozen\"/>");
    }
    let _ = write!(head, "</sheetView></sheetViews><sheetFormatPr defaultColWidth=\"{wide}\"/><cols>{cols}</cols><sheetData>");
    s.xml = head;
    for (n, mut r) in rows {
        let _ = write!(s.xml, "<row r=\"{}\"", n as u32 + 1);
        if let Some(h) = r.high {
            let _ = write!(s.xml, " ht=\"{h}\"");
        }
        s.xml += if r.hidden { " hidden=\"1\">" } else { ">" };
        r.cells.sort_by_key(|c| c.0);
        for c in &r.cells {
            s.xml += &c.1;
        }
        s.xml += "</row>";
    }
    let _ = write!(s.xml, "</sheetData><mergeCells>{joined}</mergeCells>");
    for r in &rules {
        let dxf = r.dxf.map_or(String::new(), |d| format!(" dxfId=\"{d}\""));
        let _ = write!(s.xml, "<conditionalFormatting sqref=\"{}\"><cfRule {} priority=\"{}\" stopIfTrue=\"{}\"{dxf}>{}</cfRule></conditionalFormatting>", r.on, r.kind, r.priority, r.stop as u8, r.inner);
    }
    if control {
        s.xml += "<controls/>";
    }
    s.xml += "<drawing r:id=\"rId1\"/></worksheet>";
    s
}

/// The text of a box as `txBody` without its frame: the paragraphs, and in front how they stand in the box.
fn boxed(g: &Globals, head: &[u8], t: &str, runs: &[u8]) -> String {
    let f = u16_at(head, 0);
    let side = ["l", "l", "ctr", "r", "just"].get((f >> 1 & 7) as usize).unwrap_or(&"l");
    let anchor = ["t", "t", "ctr", "b"].get((f >> 4 & 7) as usize).unwrap_or(&"t");
    let turn = match u16_at(head, 2) {
        1 => " vert=\"wordArtVert\"",
        2 => " vert=\"vert270\"",
        3 => " vert=\"vert\"",
        _ => "",
    };
    let all: Vec<u16> = t.encode_utf16().collect();
    let marks: Vec<(usize, u16)> = runs.chunks_exact(8).map(|c| (u16_at(c, 0) as usize, u16_at(c, 2))).collect();
    let mut x = format!("<a:bodyPr wrap=\"square\" anchor=\"{anchor}\"{turn}/><a:p><a:pPr algn=\"{side}\"/>");
    let mut from = 0;
    for (i, m) in marks.iter().enumerate() {
        let to = marks.get(i + 1).map_or(all.len(), |n| n.0).min(all.len());
        if to <= from {
            continue;
        }
        let part = String::from_utf16_lossy(&all[from..to]);
        for (k, l) in part.split('\n').enumerate() {
            if k > 0 {
                let _ = write!(x, "</a:p><a:p><a:pPr algn=\"{side}\"/>");
            }
            if !l.is_empty() {
                let _ = write!(x, "<a:r>{}<a:t>{}</a:t></a:r>", run(g, m.1, "a:rPr", None), esc(l));
            }
        }
        from = to;
    }
    x + "</a:p>"
}

/// A font as the looks of a run.
pub fn run(g: &Globals, font: u16, tag: &str, ink: Option<[u8; 3]>) -> String {
    let Some(f) = g.font(font) else { return format!("<{tag}/>") };
    let c = ink.or(g.rgb(f.icv)).unwrap_or([0; 3]);
    format!(
        "<{tag} sz=\"{:.0}\" b=\"{}\" i=\"{}\" u=\"{}\" strike=\"{}\"><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:latin typeface=\"{}\"/></{tag}>",
        f.size * 100.0,
        f.bold as u8,
        f.italic as u8,
        if f.under { "sng" } else { "none" },
        if f.strike { "sngStrike" } else { "noStrike" },
        hex(c),
        esc(&f.name)
    )
}

/// The drawing of a sheet; `own` gets its relations.
fn draw(g: &Globals, s: &Read, blips: &[Option<(&'static str, Vec<u8>)>], first: usize, own: &mut Vec<(String, &'static str, String)>) -> Option<String> {
    let chart = |i: usize| format!("<xdr:graphicFrame><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart r:id=\"c{i}\"/></a:graphicData></a:graphic></xdr:graphicFrame>");
    for i in 0..s.charts.len() {
        own.push((format!("c{i}"), "chart", format!("../charts/chart{}.xml", first + i)));
    }
    let mut x = String::from("<xdr:wsDr>");
    if s.whole {
        let (w, h) = s.charts.first()?.size();
        let _ = write!(x, "<xdr:absoluteAnchor><xdr:pos x=\"0\" y=\"0\"/><xdr:ext cx=\"{w}\" cy=\"{h}\"/>{}</xdr:absoluteAnchor></xdr:wsDr>", chart(0));
        return Some(x);
    }
    let shapes = escher::shapes(&s.art.bytes, &mut None);
    if shapes.is_empty() {
        return None;
    }
    for (i, b) in blips.iter().enumerate() {
        if let Some((ext, _)) = b {
            own.push((format!("p{}", i + 1), "image", format!("../media/image{}.{ext}", i + 1)));
        }
    }
    // objects and texts belong to the shapes in the order of the file
    let mut objects = s.art.objects.iter();
    let mut texts = s.art.texts.iter();
    let mut by_id: HashMap<u32, String> = HashMap::new();
    let mut what: HashMap<u32, (u16, Option<usize>)> = HashMap::new();
    fn walk<'a>(s: &Shape, objects: &mut impl Iterator<Item = &'a (u16, Option<usize>)>, texts: &mut impl Iterator<Item = &'a String>, by_id: &mut HashMap<u32, String>, what: &mut HashMap<u32, (u16, Option<usize>)>) {
        if s.has_data {
            if let Some(o) = objects.next() {
                what.insert(s.id, *o);
            }
        }
        if s.has_text {
            if let Some(t) = texts.next() {
                by_id.insert(s.id, t.clone());
            }
        }
        for k in &s.kids {
            walk(k, objects, texts, by_id, what);
        }
    }
    for k in &shapes {
        walk(k, &mut objects, &mut texts, &mut by_id, &mut what);
    }
    let how = How {
        color: &|v| ink(g, v),
        blip: &|n| blips.get(n as usize - 1).is_some_and(Option::is_some).then(|| format!("p{n}")),
        text: &|s| by_id.get(&s.id).filter(|t| !t.is_empty()).map_or(String::new(), |t| {
            // the margins stand with the shape
            let own = s.on(0xBF, 3) == Some(true);
            let side = |id: u16, usual: u32, auto: u32| if own { auto } else { s.p(id).unwrap_or(usual).min(50_000_000) };
            let m = format!("<a:bodyPr lIns=\"{}\" tIns=\"{}\" rIns=\"{}\" bIns=\"{}\"", side(0x81, 91_440, 27_432), side(0x82, 45_720, 22_860), side(0x83, 91_440, 27_432), side(0x84, 45_720, 0));
            format!("<xdr:txBody>{}</xdr:txBody>", t.replacen("<a:bodyPr", &m, 1))
        }),
        fill: true,
    };
    for k in &shapes {
        let o = what.get(&k.id).copied().unwrap_or((0, None));
        // notes, the arrows of filters, and things to press
        if matches!(o.0, 7 | 11..=13 | 16..=20 | 0x19) || k.anchor.len() < 18 {
            continue;
        }
        let v: Vec<u16> = (0..9).map(|i| u16_at(&k.anchor, i * 2)).collect();
        let body = match o.1 {
            Some(c) => chart(c),
            None => escher::xml(k, [0, 0, 1000, 1000], &how).replace("<p:", "<xdr:").replace("</p:", "</xdr:"),
        };
        if body.is_empty() {
            continue;
        }
        // parts of a cell: of 1024 across and of 256 down
        let _ = write!(x, "<xdr:twoCellAnchor>{}{}{body}</xdr:twoCellAnchor>", place("from", v[1], v[2], v[3], v[4]), place("to", v[5], v[6], v[7], v[8]));
    }
    Some(x + "</xdr:wsDr>")
}

fn place(tag: &str, col: u16, dx: u16, row: u16, dy: u16) -> String {
    format!("<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colPart>{}</xdr:colPart><xdr:row>{row}</xdr:row><xdr:rowPart>{}</xdr:rowPart></xdr:{tag}>", dx as f64 / 1024.0, dy as f64 / 256.0)
}

/// Formats every Excel knows by their numbers.
pub fn builtin(id: u16) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "dd.mm.yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        20 => "h:mm",
        21 => "h:mm:ss",
        49 => "@",
        _ => "General",
    }
}
