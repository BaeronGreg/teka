//! A chart of an old workbook written anew as the chart of a newer one.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::escher::{self, How, Shape};
use super::xls::{builtin, ink, run, Globals};
use super::{cut, esc, f64_at, hex, i16_at, u16_at, u32_at, utf16};

#[derive(Default)]
struct Node {
    kind: u16,
    body: Vec<u8>,
    kids: Vec<Node>,
}

pub struct Chart {
    top: Node,
    /// Values, names, sizes of bubbles: by the series, then by the point.
    cells: [BTreeMap<u16, Vec<(u16, String)>>; 3],
}

const MAX_DEEP: usize = 24;

impl Node {
    fn kid(&self, kind: u16) -> Option<&Node> {
        self.kids.iter().find(|k| k.kind == kind)
    }

    fn all(&self, kind: u16) -> impl Iterator<Item = &Node> {
        self.kids.iter().filter(move |k| k.kind == kind)
    }

    fn n(&self, at: usize) -> u16 {
        u16_at(&self.body, at)
    }
}

impl Chart {
    pub fn new(records: Vec<(u16, Vec<u8>)>) -> Chart {
        let mut stack = vec![Node::default()];
        let mut cells: [BTreeMap<u16, Vec<(u16, String)>>; 3] = Default::default();
        let mut which = 0;
        let mut lost = 0;
        for (kind, body) in records {
            match kind {
                0x1033 => {
                    let node = if stack.len() < MAX_DEEP { stack.last_mut().and_then(|t| t.kids.pop()) } else { None };
                    match node {
                        Some(n) => stack.push(n),
                        None => lost += 1,
                    }
                }
                0x1034 if lost > 0 => lost -= 1,
                0x1034 => {
                    if stack.len() > 1 {
                        if let Some(n) = stack.pop() {
                            if let Some(t) = stack.last_mut() {
                                t.kids.push(n);
                            }
                        }
                    }
                }
                0x1065 => which = u16_at(&body, 0) as usize,
                0x203 | 0x204 | 0x205 | 0x27E => {
                    if let Some(c) = which.checked_sub(1).and_then(|w| cells.get_mut(w)) {
                        let v = match kind {
                            0x203 => f64_at(&body, 6).to_string(),
                            0x204 => string(cut(&body, 6, usize::MAX), 2),
                            _ => continue,
                        };
                        let to = c.entry(u16_at(&body, 2)).or_default();
                        if to.len() < 65_536 {
                            to.push((u16_at(&body, 0), v));
                        }
                    }
                }
                _ => {
                    if let Some(t) = stack.last_mut() {
                        t.kids.push(Node { kind, body, kids: Vec::new() });
                    }
                }
            }
        }
        while stack.len() > 1 {
            if let Some(n) = stack.pop() {
                if let Some(t) = stack.last_mut() {
                    t.kids.push(n);
                }
            }
        }
        Chart { top: stack.pop().unwrap_or_default(), cells }
    }

    /// The cells of the series whose numbers are not in the chart: the link to a sheet, the area.
    pub fn wanted(&self) -> Vec<(u16, [u16; 4])> {
        self.links().into_iter().flat_map(|l| l.2).collect()
    }

    /// (values, names or sizes; the series; its areas)
    fn links(&self) -> Vec<(usize, u16, Vec<(u16, [u16; 4])>)> {
        let mut out = Vec::new();
        let Some(ch) = self.top.kid(0x1002) else { return out };
        for (i, s) in ch.all(0x1003).enumerate().take(4000) {
            for b in s.all(0x1051).filter(|b| b.body.get(1) == Some(&2)) {
                let which = match b.body.first() {
                    Some(k @ 1..=3) => *k as usize - 1,
                    _ => continue,
                };
                if self.cells[which].contains_key(&(i as u16)) {
                    continue;
                }
                let f = cut(&b.body, 8, b.n(6) as usize);
                let mut areas = Vec::new();
                let mut at = 0;
                while let Some(t) = f.get(at) {
                    at += 1;
                    match t & 0x1F | (t & 0x60 != 0) as u8 * 0x20 {
                        0x3A => {
                            let (r, c) = (u16_at(f, at + 2), u16_at(f, at + 4) & 0xFF);
                            areas.push((u16_at(f, at), [r, r, c, c]));
                            at += 6;
                        }
                        0x3B => {
                            areas.push((u16_at(f, at), [u16_at(f, at + 2), u16_at(f, at + 4), u16_at(f, at + 6) & 0xFF, u16_at(f, at + 8) & 0xFF]));
                            at += 10;
                        }
                        // a list of areas in brackets
                        0x29 => at += 2,
                        0x10 | 0x15 => {}
                        _ => break,
                    }
                }
                out.push((which, i as u16, areas));
            }
        }
        out
    }

    pub fn fill(&mut self, get: &dyn Fn(u16, u16, u16) -> Option<String>) {
        for (which, i, areas) in self.links() {
            let mut v = Vec::new();
            let mut n = 0u32;
            for (link, a) in areas {
                for r in a[0]..=a[1] {
                    for c in a[2]..=a[3] {
                        if n < 32_000 {
                            v.extend(get(link, r, c).map(|t| (n as u16, t)));
                            n += 1;
                        }
                    }
                }
            }
            if !v.is_empty() {
                self.cells[which].insert(i, v);
            }
        }
    }

    /// EMU.
    pub fn size(&self) -> (i64, i64) {
        let b = self.top.kid(0x1002).map_or(&[][..], |c| &c.body);
        let v = |at| ((u32_at(b, at) as f64 / 65536.0).clamp(100.0, 4000.0) * 12_700.0) as i64;
        (v(8), v(12))
    }
}

fn string(b: &[u8], size: usize) -> String {
    let n = if size == 1 { b.first().copied().unwrap_or(0) as usize } else { u16_at(b, 0) as usize };
    if b.get(size).is_some_and(|f| f & 1 == 1) {
        utf16(cut(b, size + 1, n * 2))
    } else {
        cut(b, size + 1, n).iter().map(|c| *c as char).collect()
    }
}

fn rgb(b: &[u8], at: usize) -> [u8; 3] {
    let v = u32_at(b, at);
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}

fn solid(c: [u8; 3]) -> String {
    format!("<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", hex(c))
}

/// A line as it is written.
fn ln(n: &Node) -> String {
    let dash = match n.n(4) {
        1 => "sysDash",
        2 => "sysDot",
        3 => "sysDashDot",
        4 => "sysDashDotDot",
        5 => return "<a:ln><a:noFill/></a:ln>".into(),
        _ => "solid",
    };
    let w = match i16_at(&n.body, 6) {
        -1 => 3175,
        0 => 9525,
        1 => 25_400,
        _ => 38_100,
    };
    format!("<a:ln w=\"{w}\">{}<a:prstDash val=\"{dash}\"/></a:ln>", solid(rgb(&n.body, 0)))
}

fn area(n: &Node) -> String {
    match n.n(8) {
        0 => "<a:noFill/>".into(),
        _ => solid(rgb(&n.body, 0)),
    }
}

/// The filling: a gradient, a picture or the exact colour stand in a record of their own.
fn filling(n: &Node, g: &Globals) -> Option<String> {
    let a = n.kid(0x100A).map(area);
    if a.as_deref() == Some("<a:noFill/>") {
        return a;
    }
    match n.kid(0x1066) {
        Some(e) => Some(escher::fill(&Shape::read(&e.body), &How { color: &|v| ink(g, v), blip: &|_| None, text: &|_| String::new(), fill: true })),
        None => a,
    }
}

/// Written by a newer Excel, with the colours of the theme: those of the palette beside it are only near.
fn themed(n: &Node) -> bool {
    n.all(0x8A4).any(|s| u32_at(&s.body, 20) == 0)
}

/// The looks as a newer Excel writes them, in the words of the newer format; `part` says of what: 0 — the thing itself.
fn exact(n: &Node, kind: u16, part: u16) -> Option<String> {
    // the one for letters does not say of what: it stands once
    let at = if kind == 0x8A5 { 16 } else { 20 };
    let s = n.all(kind).find(|s| (at == 16 || s.n(12) == part) && s.body.len() > at + 4)?;
    let x = String::from_utf8_lossy(cut(&s.body, at + 4, u32_at(&s.body, at) as usize)).into_owned();
    // without the head and the outer element, whose name differs; damaged XML must not break the chart around it
    crate::office::pptx::dom_check(x.as_bytes())?;
    let from = x.find("?>").map_or(0, |i| i + 2);
    let from = from + x[from..].find('>')? + 1;
    let to = x.rfind("</")?;
    (from <= to).then(|| x[from..to].to_owned())
}

/// The filling and the line of a frame, a series, a point.
fn looks(n: &Node, g: &Globals) -> String {
    if let Some(x) = exact(n, 0x8A4, 0) {
        return format!("<c:spPr>{x}</c:spPr>");
    }
    let a = filling(n, g).unwrap_or_default();
    let l = n.kid(0x1007).map_or(String::new(), ln);
    if a.is_empty() && l.is_empty() { String::new() } else { format!("<c:spPr>{a}{l}</c:spPr>") }
}

const MARKS: [&str; 10] = ["none", "square", "diamond", "triangle", "x", "star", "dot", "dash", "circle", "plus"];

fn marker(n: &Node) -> Option<String> {
    let m = n.kid(0x1009)?;
    let f = m.n(10);
    let own = exact(n, 0x8A4, 1);
    let fill = if f & 0x10 != 0 { "<a:noFill/>".into() } else { solid(rgb(&m.body, 4)) };
    let line = if f & 0x20 != 0 { "<a:ln><a:noFill/></a:ln>".into() } else { format!("<a:ln w=\"9525\">{}</a:ln>", solid(rgb(&m.body, 0))) };
    let size = (u32_at(&m.body, 16) / 20).clamp(2, 72);
    Some(format!("<c:marker><c:symbol val=\"{}\"/><c:size val=\"{size}\"/><c:spPr>{}</c:spPr></c:marker>", MARKS.get(m.n(8) as usize).unwrap_or(&"none"), own.unwrap_or_else(|| format!("{fill}{line}"))))
}

/// How the letters of a text look: `txPr`, with a turn if it is given.
fn letters(n: &Node, g: &Globals, ink: Option<[u8; 3]>, turn: Option<i32>) -> String {
    if let Some(x) = exact(n, 0x8A5, 0) {
        return format!("<c:txPr>{x}</c:txPr>");
    }
    let font = n.kid(0x1026).map(|f| run(g, f.n(0), "a:defRPr", ink));
    if font.is_none() && ink.is_none() && turn.is_none() {
        return String::new();
    }
    let rot = turn.map_or(String::new(), |t| format!(" rot=\"{}\"", t * 60_000));
    let font = font.unwrap_or_else(|| ink.map_or(String::new(), |c| format!("<a:defRPr>{}</a:defRPr>", solid(c))));
    format!("<c:txPr><a:bodyPr{rot}/><a:p><a:pPr>{font}</a:pPr></a:p></c:txPr>")
}

/// Degrees clockwise from the way the file counts them.
fn turned(v: u16) -> Option<i32> {
    match v {
        1..=90 => Some(-(v as i32)),
        91..=180 => Some(v as i32 - 90),
        _ => None,
    }
}

/// The text with which this node is linked: title 1, axis of values 2, of names 3, a series 4.
fn title(t: &Node, g: &Globals) -> Option<String> {
    let s = string(cut(&t.kid(0x100D)?.body, 2, usize::MAX), 1);
    let font = t.kid(0x1026).map_or(0, |f| f.n(0));
    let r = run(g, font, "a:rPr", Some(rgb(&t.body, 4)));
    if let Some((body, look)) = exact(t, 0x8A5, 0).as_deref().and_then(|x| x.split_once("<a:p>")) {
        let look = look.split_once("</a:pPr>").map_or("", |l| l.0);
        let look = if look.is_empty() { String::new() } else { format!("{look}</a:pPr>") };
        let lines: String = s.split(['\n', '\r']).map(|l| format!("<a:p>{look}<a:r><a:t>{}</a:t></a:r></a:p>", esc(l))).collect();
        return Some(format!("<c:title><c:tx><c:rich>{body}{lines}</c:rich></c:tx><c:overlay val=\"0\"/></c:title>"));
    }
    let rot = turned(t.n(30)).map_or(String::new(), |t| format!(" rot=\"{}\"", t * 60_000));
    let lines: String = s.split(['\n', '\r']).map(|l| format!("<a:p><a:r>{r}<a:t>{}</a:t></a:r></a:p>", esc(l))).collect();
    Some(format!("<c:title><c:tx><c:rich><a:bodyPr{}/>{lines}</c:rich></c:tx><c:overlay val=\"0\"/></c:title>", if rot.is_empty() { " rot=\"0\"".into() } else { rot }))
}

fn linked(at: &Node, what: u16) -> impl Iterator<Item = &Node> {
    at.all(0x1025).filter(move |t| t.kid(0x1027).is_some_and(|l| l.n(0) == what))
}

struct Labels {
    value: bool,
    name: bool,
    series: bool,
    share: bool,
}

fn labels(l: &Labels, inner: &str) -> String {
    format!("{inner}<c:showLegendKey val=\"0\"/><c:showVal val=\"{}\"/><c:showCatName val=\"{}\"/><c:showSerName val=\"{}\"/><c:showPercent val=\"{}\"/><c:showBubbleSize val=\"0\"/>", l.value as u8, l.name as u8, l.series as u8, l.share as u8)
}

fn label_of(t: &Node) -> Labels {
    if let Some(x) = t.kid(0x86B) {
        let f = x.n(12);
        return Labels { series: f & 1 != 0, name: f & 2 != 0, value: f & 4 != 0, share: f & 8 != 0 };
    }
    let f = t.n(24);
    Labels { value: f & 4 != 0, name: f & 0x4800 != 0, series: false, share: f & 0x1800 != 0 }
}

pub fn write(c: &Chart, g: &Globals) -> String {
    let nothing = Node::default();
    let ch = c.top.kid(0x1002).unwrap_or(&nothing);
    let series: Vec<&Node> = ch.all(0x1003).collect();
    let mut plot = String::new();
    let mut axes = String::new();
    let mut group = 0u16;
    let paper = ch.kid(0x1041).and_then(|a| a.kid(0x1032)).map_or(String::new(), |n| looks(n, g));
    for (side, parent) in ch.all(0x1041).enumerate().take(2) {
        let id = |k: usize| side * 2 + k + 1;
        let mut round = false;
        let mut lying = false;
        let mut points = false;
        for f in parent.all(0x1014) {
            let own: Vec<(usize, &Node)> = series.iter().enumerate().filter(|(_, s)| s.kid(0x1045).map_or(0, |k| k.n(0)) == group && s.kid(0x104A).is_none()).map(|(i, s)| (i, *s)).collect();
            group += 1;
            let deep = f.kid(0x103A);
            let Some(k) = f.kids.iter().find(|k| matches!(k.kind, 0x1017..=0x101B | 0x103E | 0x103F | 0x1040)) else { continue };
            let varied = f.n(16) & 1 != 0;
            let three = if deep.is_some() { "3D" } else { "" };
            let stack = |on: u16, full: u16| if k.n(4) & full != 0 && k.kind == 0x1017 || k.n(0) & full != 0 && k.kind != 0x1017 { "percentStacked" } else if k.n(if k.kind == 0x1017 { 4 } else { 0 }) & on != 0 { "stacked" } else { "" };
            let (name, head, tail) = match k.kind {
                0x1017 => {
                    lying = k.n(4) & 1 != 0;
                    let s = stack(2, 4);
                    let s = if s.is_empty() { "clustered" } else { s };
                    (format!("bar{three}Chart"), format!("<c:barDir val=\"{}\"/><c:grouping val=\"{s}\"/>", if lying { "bar" } else { "col" }), format!("<c:gapWidth val=\"{}\"/><c:overlap val=\"{}\"/>", k.n(2).min(500), -(i16_at(&k.body, 0) as i32).clamp(-100, 100)))
                }
                0x1018 | 0x101A => {
                    let s = stack(1, 2);
                    let s = if s.is_empty() { "standard" } else { s };
                    let high = if f.all(0x101C).any(|l| l.n(0) == 1) { "<c:hiLowLines/>" } else { "" };
                    let bars: Vec<String> = f.all(0x103D).map(|n| looks(n, g)).collect();
                    let bars = if let [up, down] = &bars[..] { format!("<c:upDownBars><c:gapWidth val=\"150\"/><c:upBars>{up}</c:upBars><c:downBars>{down}</c:downBars></c:upDownBars>") } else { String::new() };
                    (format!("{}{three}Chart", if k.kind == 0x1018 { "line" } else { "area" }), format!("<c:grouping val=\"{s}\"/>"), if k.kind == 0x1018 { format!("{high}{bars}<c:marker val=\"1\"/>") } else { String::new() })
                }
                0x1019 => {
                    round = true;
                    let hole = k.n(2);
                    let from = format!("<c:firstSliceAng val=\"{}\"/>", k.n(0).min(360));
                    if hole > 0 { ("doughnutChart".into(), String::new(), format!("{from}<c:holeSize val=\"{}\"/>", hole.min(90))) } else { (format!("pie{three}Chart"), String::new(), from) }
                }
                0x101B => {
                    points = true;
                    if k.n(4) & 1 != 0 { ("bubbleChart".into(), String::new(), format!("<c:bubbleScale val=\"{}\"/>", k.n(0).min(300))) } else { ("scatterChart".into(), "<c:scatterStyle val=\"lineMarker\"/>".into(), String::new()) }
                }
                0x103F => (format!("surface{three}Chart"), String::new(), String::new()),
                k => ("radarChart".into(), format!("<c:radarStyle val=\"{}\"/>", if k == 0x1040 { "filled" } else { "marker" }), String::new()),
            };
            let _ = write!(plot, "<c:{name}>{head}<c:varyColors val=\"{}\"/>", varied as u8);
            for (n, (i, s)) in own.iter().enumerate() {
                plot += &one(c, g, ch, f, k.kind, *i, n, s);
            }
            plot += &tail;
            if !round {
                let _ = write!(plot, "<c:axId val=\"{}\"/><c:axId val=\"{}\"/>", id(0), id(1));
            }
            let _ = write!(plot, "</c:{name}>");
        }
        if round && !parent.kids.iter().any(|k| k.kind == 0x101D) {
            continue;
        }
        for k in 0..2 {
            let a = parent.all(0x101D).find(|a| a.n(0) == k as u16);
            let tag = if k == 0 && !points { "catAx" } else { "valAx" };
            let pos = match (k == 0, lying, side) {
                (true, false, 0) | (false, true, 0) => "b",
                (true, false, _) | (false, true, _) => "t",
                (_, _, 0) => "l",
                _ => "r",
            };
            let name = linked(parent, if k == 0 { 3 } else { 2 }).next().and_then(|t| title(t, g)).unwrap_or_default();
            axes += &axis(a, g, tag, id(k), id(1 - k), pos, &name, side == 1);
        }
    }
    // a title without words: the reader puts in the usual ones
    let head = linked(ch, 1).find(|t| t.n(24) & 0x40 == 0).map(|t| title(t, g).unwrap_or_else(|| format!("<c:title><c:overlay val=\"0\"/>{}</c:title>", letters(t, g, Some(rgb(&t.body, 4)), None))));
    let head = head.unwrap_or_else(|| "<c:autoTitleDeleted val=\"1\"/>".into());
    let legend = ch.all(0x1041).flat_map(|p| p.all(0x1014)).find_map(|f| f.kid(0x1015)).map_or(String::new(), |l| {
        let v = |i: usize| u32_at(&l.body, i * 4) as i32;
        let pos = if v(2) > v(3) { if v(1) > 2000 { "b" } else { "t" } } else if v(0) > 2000 { "r" } else { "l" };
        let text = l.kid(0x1025).map_or(String::new(), |t| letters(t, g, Some(rgb(&t.body, 4)), None));
        format!("<c:legend><c:legendPos val=\"{pos}\"/><c:overlay val=\"0\"/>{}{text}</c:legend>", l.kid(0x1032).map_or(String::new(), |n| looks(n, g)))
    });
    let blank = ch.kid(0x1044).map_or(0, |s| s.body.get(2).copied().unwrap_or(0));
    let text = ch.all(0x1025).find(|t| t.kid(0x1027).is_none()).map_or(String::new(), |t| letters(t, g, Some(rgb(&t.body, 4)), None));
    format!(
        "<c:chartSpace><c:roundedCorners val=\"0\"/><c:chart>{head}<c:plotArea><c:layout/>{plot}{axes}{paper}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"{}\"/></c:chart>{}{text}</c:chartSpace>",
        ["gap", "zero", "span"].get(blank as usize).unwrap_or(&"gap"),
        ch.kid(0x1032).map_or(String::new(), |n| looks(n, g))
    )
}

/// A line without its colour.
fn bare(l: &str) -> String {
    match (l.find("<a:solidFill>"), l.find("</a:solidFill>")) {
        (Some(a), Some(b)) => format!("{}{}", &l[..a], &l[b + 14..]),
        _ => l.to_owned(),
    }
}

/// A series: its place in the file, its place in its group.
#[allow(clippy::too_many_arguments)]
fn one(c: &Chart, g: &Globals, ch: &Node, group: &Node, kind: u16, i: usize, n: usize, s: &Node) -> String {
    let i16 = i as u16;
    let mut x = format!("<c:ser><c:idx val=\"{i}\"/><c:order val=\"{n}\"/>");
    if let Some(t) = s.kid(0x100D) {
        let _ = write!(x, "<c:tx><c:v>{}</c:v></c:tx>", esc(&string(cut(&t.body, 2, usize::MAX), 1)));
    }
    let own = s.all(0x1006).find(|d| d.n(0) == 0xFFFF).or_else(|| group.kid(0x1006));
    let palette = |from: usize| g.palette.get((from + i % 8) % 56).copied().unwrap_or_default();
    // the colours of the palette for what has none of its own
    let line = matches!(kind, 0x1018 | 0x101B | 0x103E);
    let l = own.and_then(|d| d.kid(0x1007)).map(ln);
    if line {
        let l = l.clone().map(|l| if own.is_some_and(themed) { bare(&l) } else { l });
        let l = l.unwrap_or_else(|| format!("<a:ln w=\"9525\">{}</a:ln>", solid(palette(24))));
        let _ = write!(x, "<c:spPr>{}</c:spPr>", own.and_then(|d| exact(d, 0x8A4, 0)).unwrap_or(l));
        x += &own.and_then(marker).map(|m| if own.is_some_and(themed) { m.split_once("<c:spPr>").map_or(m.clone(), |m| m.0.to_owned() + "</c:marker>") } else { m }).unwrap_or_else(|| {
            let sign = ["diamond", "square", "triangle", "x", "star", "circle", "plus", "dot", "dash"][i % 9];
            let c = solid(palette(24));
            format!("<c:marker><c:symbol val=\"{sign}\"/><c:size val=\"5\"/><c:spPr>{c}<a:ln w=\"9525\">{c}</a:ln></c:spPr></c:marker>")
        });
    } else if !matches!(kind, 0x1019) {
        let a = own.and_then(|d| filling(d, g)).unwrap_or_else(|| solid(palette(16)));
        let l = l.clone().unwrap_or_else(|| "<a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:ln>".into());
        let _ = write!(x, "<c:spPr>{}</c:spPr>", own.and_then(|d| exact(d, 0x8A4, 0)).unwrap_or_else(|| format!("{a}{l}")));
    }
    // points with a look of their own; slices of a pie always have one
    let mut points: BTreeMap<u16, (String, String)> = BTreeMap::new();
    if kind == 0x1019 {
        let count = c.cells[0].get(&i16).map_or(0, |v| v.iter().map(|p| p.0 + 1).max().unwrap_or(0));
        for p in 0..count.min(1000) {
            let c = g.palette.get((16 + p as usize % 8) % 56).copied().unwrap_or_default();
            points.insert(p, (format!("<c:spPr>{}{}</c:spPr>", solid(c), l.as_deref().unwrap_or_default()), String::new()));
        }
    }
    for d in s.all(0x1006).filter(|d| d.n(0) != 0xFFFF) {
        let v = looks(d, g);
        let e = points.entry(d.n(0)).or_default();
        if !v.is_empty() {
            e.0 = v;
        }
        if let Some(k) = d.kid(0x100B).filter(|k| k.n(0) > 0) {
            e.1 = format!("<c:explosion val=\"{}\"/>", k.n(0).min(400));
        }
    }
    for (p, (v, far)) in &points {
        let _ = write!(x, "<c:dPt><c:idx val=\"{p}\"/>{far}{v}</c:dPt>");
    }
    if let Some(k) = own.and_then(|d| d.kid(0x100B)).filter(|k| k.n(0) > 0) {
        let _ = write!(x, "<c:explosion val=\"{}\"/>", k.n(0).min(400));
    }
    // numbers at the points
    let mut each = String::new();
    let mut whole = None;
    for t in linked(ch, 4).filter(|t| t.kid(0x1027).is_some_and(|l| l.n(2) == i16)) {
        let p = t.kid(0x1027).map_or(0xFFFF, |l| l.n(4));
        let look = letters(t, g, Some(rgb(&t.body, 4)), None);
        if p == 0xFFFF {
            whole = Some(labels(&label_of(t), &look));
        } else if t.n(24) & 0x40 != 0 {
            let _ = write!(each, "<c:dLbl><c:idx val=\"{p}\"/><c:delete val=\"1\"/></c:dLbl>");
        } else {
            let own = t.kid(0x100D).filter(|_| t.n(24) & 0x10 == 0).map_or(String::new(), |s| format!("<c:tx><c:rich><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx>", esc(&string(cut(&s.body, 2, usize::MAX), 1))));
            let _ = write!(each, "<c:dLbl><c:idx val=\"{p}\"/>{}</c:dLbl>", labels(&label_of(t), &format!("{own}{look}")));
        }
    }
    if whole.is_none() {
        whole = own.and_then(|d| d.kid(0x100C)).map(|a| a.n(0)).filter(|f| f & 0x57 != 0).map(|f| labels(&Labels { value: f & 1 != 0, share: f & 6 != 0, name: f & 0x14 != 0, series: f & 0x40 != 0 }, ""));
    }
    if whole.is_some() || !each.is_empty() {
        let none = Labels { value: false, name: false, series: false, share: false };
        let _ = write!(x, "<c:dLbls>{each}{}</c:dLbls>", whole.unwrap_or_else(|| labels(&none, "")));
    }
    let format = |id: u8| {
        let f = s.all(0x1051).find(|b| b.body.first() == Some(&id)).map_or(0, |b| b.n(4));
        esc(g.formats.get(&f).map_or(builtin(f), |s| s.as_str()))
    };
    let cache = |tag: &str, which: usize, id: u8, number: bool| {
        let Some(v) = c.cells[which].get(&i16) else { return String::new() };
        let number = number || v.iter().all(|p| p.1.parse::<f64>().is_ok());
        let points: String = v.iter().map(|p| format!("<c:pt idx=\"{}\"><c:v>{}</c:v></c:pt>", p.0, esc(&p.1))).collect();
        let count = v.iter().map(|p| p.0 as u32 + 1).max().unwrap_or(0);
        if number {
            format!("<c:{tag}><c:numLit><c:formatCode>{}</c:formatCode><c:ptCount val=\"{count}\"/>{points}</c:numLit></c:{tag}>", format(id))
        } else {
            format!("<c:{tag}><c:strLit><c:ptCount val=\"{count}\"/>{points}</c:strLit></c:{tag}>")
        }
    };
    let scatter = kind == 0x101B;
    x += &cache(if scatter { "xVal" } else { "cat" }, 1, 2, false);
    x += &cache(if scatter { "yVal" } else { "val" }, 0, 1, true);
    if scatter && group.kid(0x101B).is_some_and(|k| k.n(4) & 1 != 0) {
        x += &cache("bubbleSize", 2, 3, true);
    }
    let smooth = own.and_then(|d| d.kid(0x105D)).is_some_and(|f| f.n(0) & 1 != 0);
    let _ = write!(x, "<c:smooth val=\"{}\"/></c:ser>", smooth as u8);
    x
}

#[allow(clippy::too_many_arguments)]
fn axis(a: Option<&Node>, g: &Globals, tag: &str, id: usize, other: usize, pos: &str, name: &str, second: bool) -> String {
    let mut scale = String::new();
    let (mut flip, mut log) = (false, false);
    let mut step = String::new();
    let mut between = true;
    let (mut lines, mut line, mut now) = (String::new(), String::new(), 9);
    let mut tick = String::from("<c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/>");
    let (mut format, mut text) = (String::new(), String::new());
    let mut cross = String::from(if second { "<c:crosses val=\"max\"/>" } else { "<c:crosses val=\"autoZero\"/>" });
    if let Some(a) = a {
        for k in &a.kids {
            match k.kind {
                0x101F => {
                    let f = k.n(40);
                    (flip, log) = (f & 0x40 != 0, f & 0x20 != 0);
                    // on such an axis the bounds are powers of ten
                    let v = |at: usize| if log { 10f64.powf(f64_at(&k.body, at)) } else { f64_at(&k.body, at) };
                    if f & 2 == 0 {
                        let _ = write!(scale, "<c:max val=\"{}\"/>", v(8));
                    }
                    if f & 1 == 0 {
                        let _ = write!(scale, "<c:min val=\"{}\"/>", v(0));
                    }
                    if f & 4 == 0 {
                        step = format!("<c:majorUnit val=\"{}\"/>", v(16));
                    }
                }
                0x1020 => {
                    let f = k.n(6);
                    (between, flip) = (f & 1 != 0, f & 4 != 0);
                    if k.n(2) > 1 {
                        step = format!("<c:tickLblSkip val=\"{}\"/>", k.n(2));
                    }
                }
                0x104E => format = format!("<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>", esc(g.formats.get(&k.n(0)).map_or(builtin(k.n(0)), |s| s.as_str()))),
                0x101E => {
                    let sign = |i: usize| match k.body.get(i) {
                        Some(1) => "in",
                        Some(2) => "out",
                        Some(3) => "cross",
                        _ => "none",
                    };
                    let at = ["none", "low", "high", "nextTo"].get(k.body.get(2).copied().unwrap_or(3) as usize).unwrap_or(&"nextTo");
                    tick = format!("<c:majorTickMark val=\"{}\"/><c:minorTickMark val=\"{}\"/><c:tickLblPos val=\"{at}\"/>", sign(0), sign(1));
                    text = letters(a, g, Some(rgb(&k.body, 4)), turned(k.n(28)));
                }
                0x1021 => now = k.n(0),
                0x1007 if now == 0 => line = format!("<c:spPr>{}</c:spPr>", exact(a, 0x8A4, 0).unwrap_or_else(|| ln(k))),
                0x1007 if now == 1 => lines += &format!("<c:majorGridlines><c:spPr>{}</c:spPr></c:majorGridlines>", exact(a, 0x8A4, 1).unwrap_or_else(|| ln(k))),
                _ => {}
            }
        }
    }
    if tag == "catAx" {
        cross = "<c:crosses val=\"autoZero\"/>".into();
    }
    let log = if log { "<c:logBase val=\"10\"/>" } else { "" };
    let between = if tag == "valAx" { format!("<c:crossBetween val=\"{}\"/>", if between { "between" } else { "midCat" }) } else { String::new() };
    format!(
        "<c:{tag}><c:axId val=\"{id}\"/><c:scaling>{log}<c:orientation val=\"{}\"/>{scale}</c:scaling><c:delete val=\"{}\"/><c:axPos val=\"{pos}\"/>{lines}{name}{format}{tick}{line}{text}<c:crossAx val=\"{other}\"/>{cross}{between}{step}</c:{tag}>",
        if flip { "maxMin" } else { "minMax" },
        a.is_none() as u8
    )
}
