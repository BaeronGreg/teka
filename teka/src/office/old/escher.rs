//! Shapes and pictures of the old Office (MS-ODRAW), the same in all three programs, written as DrawingML.

use std::collections::HashMap;

use super::{cut, i16_at, i32_at, u16_at, u32_at, utf16};

/// A record: its version and number, its kind, its body.
pub struct Rec<'a> {
    pub ver: u16,
    pub kind: u16,
    pub body: &'a [u8],
}

/// The records of a block, one after another.
pub fn records(b: &[u8]) -> impl Iterator<Item = Rec<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at + 8 > b.len() {
            return None;
        }
        let len = u32_at(b, at + 4) as usize;
        let r = Rec { ver: u16_at(b, at), kind: u16_at(b, at + 2), body: cut(b, at + 8, len) };
        at = at.saturating_add(8).saturating_add(len);
        Some(r)
    })
}

impl Rec<'_> {
    pub fn number(&self) -> u16 {
        self.ver >> 4
    }
}

#[derive(Default, Clone)]
pub struct Shape {
    pub kind: u16,
    pub id: u32,
    pub flags: u32,
    pub props: HashMap<u16, u32>,
    pub more: HashMap<u16, Vec<u8>>,
    /// Its place as the program writes it.
    pub anchor: Vec<u8>,
    /// Its place inside of a group.
    pub child: Option<[i32; 4]>,
    /// The coordinates of what is in the group.
    pub inner: Option<[i32; 4]>,
    pub kids: Vec<Shape>,
    pub data: Vec<u8>,
    pub has_data: bool,
    pub text: Vec<u8>,
    pub has_text: bool,
}

/// Switches with a sign for each whether it is set; what `new` does not say stays as in `old`.
pub fn switches(new: u32, old: u32) -> u32 {
    let more = old >> 16 & !(new >> 16);
    new & !more | old & more | more << 16
}

const MAX_DEEP: u32 = 12;
const MAX_SHAPES: usize = 20_000;
/// Bytes of all the pictures of a document.
const MAX_PICTURES: usize = 512 << 20;

impl Shape {
    pub fn read(b: &[u8]) -> Shape {
        let mut s = Shape::default();
        for r in records(b) {
            match r.kind {
                0xF00A => {
                    s.kind = r.number();
                    (s.id, s.flags) = (u32_at(r.body, 0), u32_at(r.body, 4));
                }
                0xF009 => s.inner = Some([0, 4, 8, 12].map(|i| i32_at(r.body, i))),
                0xF00B | 0xF121 | 0xF122 => {
                    let n = r.number() as usize;
                    let mut at = n * 6;
                    for i in 0..n {
                        let (id, v) = (u16_at(r.body, i * 6), u32_at(r.body, i * 6 + 2));
                        if id & 0x8000 != 0 {
                            s.more.insert(id & 0x3FFF, cut(r.body, at, v as usize).to_vec());
                            at = at.saturating_add(v as usize);
                        }
                        let old = s.props.entry(id & 0x3FFF).or_insert(v);
                        // the last number of every group is many switches: a later record changes only those it names
                        *old = if id & 0x3F == 0x3F { switches(v, *old) } else { v };
                    }
                }
                0xF00F => s.child = Some([0, 4, 8, 12].map(|i| i32_at(r.body, i))),
                0xF010 => s.anchor = r.body.to_vec(),
                0xF011 => (s.data, s.has_data) = (r.body.to_vec(), true),
                0xF00D => (s.text, s.has_text) = (r.body.to_vec(), true),
                _ => {}
            }
        }
        s
    }

    pub fn p(&self, id: u16) -> Option<u32> {
        self.props.get(&id).copied()
    }

    /// A flag of a group of them: the upper half says whether it is written at all.
    pub fn on(&self, group: u16, bit: u32) -> Option<bool> {
        let v = self.p(group)?;
        (v >> (bit + 16) & 1 == 1).then_some(v >> bit & 1 == 1)
    }

    /// Degrees.
    pub fn turn(&self) -> f64 {
        self.p(4).map_or(0.0, |v| v as i32 as f64 / 65536.0)
    }

    pub fn words(&self, id: u16) -> Option<String> {
        self.more.get(&id).map(|b| utf16(b).trim_end_matches('\0').to_owned()).filter(|s| !s.is_empty())
    }
}

/// Shapes of a drawing: the first one of the whole tree is the page itself. `back` gets the shape of the background.
pub fn shapes(b: &[u8], back: &mut Option<Shape>) -> Vec<Shape> {
    let mut out = Vec::new();
    pages(b, back, 0, &mut MAX_SHAPES.clone(), &mut out);
    out
}

fn pages(b: &[u8], back: &mut Option<Shape>, deep: u32, left: &mut usize, out: &mut Vec<Shape>) {
    for r in records(b) {
        match r.kind {
            0xF002 if deep < MAX_DEEP => pages(r.body, back, deep + 1, left, out),
            0xF003 => {
                if let Some(g) = group(r.body, 0, left) {
                    out.extend(g.kids);
                }
            }
            0xF004 => *back = Some(Shape::read(r.body)),
            _ => {}
        }
    }
}

fn group(b: &[u8], deep: u32, left: &mut usize) -> Option<Shape> {
    let mut own: Option<Shape> = None;
    let mut kids = Vec::new();
    for r in records(b) {
        if *left == 0 {
            break;
        }
        *left -= 1;
        match r.kind {
            // the first shape is the group itself
            0xF004 if own.is_none() => own = Some(Shape::read(r.body)),
            0xF004 => kids.push(Shape::read(r.body)),
            0xF003 if deep < MAX_DEEP => kids.extend(group(r.body, deep + 1, left)),
            _ => {}
        }
    }
    let mut g = own?;
    g.kids = kids;
    Some(g)
}

/// The pictures of a file by their numbers from one: (extension, bytes). `apart` — the stream they lie in, if not beside their list.
pub fn blips(store: &[u8], apart: Option<&[u8]>) -> Vec<Option<(&'static str, Vec<u8>)>> {
    let mut out = Vec::new();
    // thousands of entries may name the same place of the file
    let mut left = MAX_PICTURES;
    for r in records(store).take(20_000) {
        let p = if left == 0 {
            None
        } else if r.kind == 0xF007 {
            let name = r.body.get(33).copied().unwrap_or(0) as usize;
            match (records(cut(r.body, 36 + name, usize::MAX)).next(), apart) {
                (Some(p), _) if p.body.len() > 16 => picture(&p),
                (_, Some(s)) => records(cut(s, u32_at(r.body, 28) as usize, usize::MAX)).next().and_then(|p| picture(&p)),
                _ => None,
            }
        } else {
            picture(&r)
        };
        left = left.saturating_sub(p.as_ref().map_or(0, |p| p.1.len()));
        out.push(p);
    }
    out
}

/// One picture record.
pub fn picture(r: &Rec) -> Option<(&'static str, Vec<u8>)> {
    // an odd number: two marks of 16 bytes instead of one
    let marks = if r.number() & 1 == 1 { 32 } else { 16 };
    match r.kind {
        0xF01A | 0xF01B => {
            let head = cut(r.body, marks, 34);
            let body = cut(r.body, marks + 34, usize::MAX);
            let data = if head.get(32) == Some(&0) {
                use std::io::Read;
                let mut v = Vec::new();
                let _ = flate2::read::ZlibDecoder::new(body).take(200 << 20).read_to_end(&mut v);
                v
            } else {
                body.to_vec()
            };
            if r.kind == 0xF01A {
                return Some(("emf", data));
            }
            Some(("wmf", wmf(i32_at(head, 20) / 635, i32_at(head, 24) / 635, &data)))
        }
        0xF01D | 0xF02A => Some(("jpeg", cut(r.body, marks + 1, usize::MAX).to_vec())),
        0xF01E => Some(("png", cut(r.body, marks + 1, usize::MAX).to_vec())),
        0xF01F => {
            // a picture of Windows without the head of its file
            let d = cut(r.body, marks + 1, usize::MAX);
            let (head, bits, used) = (u32_at(d, 0), u16_at(d, 14), u32_at(d, 32));
            let colors = if bits <= 8 { if used == 0 { 1u32 << bits } else { used.min(256) } } else { 0 };
            let mut v = b"BM".to_vec();
            v.extend((d.len() as u32 + 14).to_le_bytes());
            v.extend([0; 4]);
            v.extend((14 + head.min(200) + colors * 4).to_le_bytes());
            v.extend_from_slice(d);
            Some(("bmp", v))
        }
        0xF029 => Some(("tiff", cut(r.body, marks + 1, usize::MAX).to_vec())),
        _ => None,
    }
}

/// An old metafile needs its size in front, in twips: in a head of its own.
pub fn wmf(w: i32, h: i32, data: &[u8]) -> Vec<u8> {
    let (w, h) = (w.clamp(1, 32_000) as i16, h.clamp(1, 32_000) as i16);
    let mut v = vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0];
    for n in [0i16, 0, w, h, 1440, 0, 0] {
        v.extend(n.to_le_bytes());
    }
    v.truncate(20);
    let sum = v.chunks_exact(2).fold(0u16, |a, c| a ^ u16_at(c, 0));
    v.extend(sum.to_le_bytes());
    v.extend(data);
    v
}

/// The name of a shape in the new format.
fn preset(kind: u16) -> &'static str {
    match kind {
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        8 => "trapezoid",
        9 => "hexagon",
        10 => "octagon",
        11 => "plus",
        12 => "star5",
        13 | 14 => "rightArrow",
        15 => "homePlate",
        16 => "cube",
        19 => "arc",
        20 => "line",
        21 => "plaque",
        22 => "can",
        23 => "donut",
        32 => "straightConnector1",
        33 => "bentConnector2",
        34 => "bentConnector3",
        35 => "bentConnector4",
        36 => "bentConnector5",
        37 => "curvedConnector2",
        38 => "curvedConnector3",
        39 => "curvedConnector4",
        40 => "curvedConnector5",
        53 => "ribbon",
        54 => "ribbon2",
        55 => "chevron",
        56 => "pentagon",
        57 => "noSmoking",
        58 => "star8",
        59 => "star16",
        60 => "star32",
        61 => "wedgeRectCallout",
        62 => "wedgeRoundRectCallout",
        63 => "wedgeEllipseCallout",
        64 => "wave",
        65 => "foldedCorner",
        66 => "leftArrow",
        67 => "downArrow",
        68 => "upArrow",
        69 => "leftRightArrow",
        70 => "upDownArrow",
        71 => "irregularSeal1",
        72 => "irregularSeal2",
        73 => "lightningBolt",
        74 => "heart",
        76 => "quadArrow",
        77 => "leftArrowCallout",
        78 => "rightArrowCallout",
        79 => "upArrowCallout",
        80 => "downArrowCallout",
        81 => "leftRightArrowCallout",
        83 => "quadArrowCallout",
        84 => "bevel",
        85 => "leftBracket",
        86 => "rightBracket",
        87 => "leftBrace",
        88 => "rightBrace",
        89 => "leftUpArrow",
        90 => "bentUpArrow",
        91 => "bentArrow",
        92 => "star24",
        93 => "stripedRightArrow",
        94 => "notchedRightArrow",
        95 => "blockArc",
        96 => "smileyFace",
        97 => "verticalScroll",
        98 => "horizontalScroll",
        99 => "circularArrow",
        101 => "uturnArrow",
        102 => "curvedRightArrow",
        103 => "curvedLeftArrow",
        104 => "curvedUpArrow",
        105 => "curvedDownArrow",
        106 => "cloudCallout",
        107 => "ellipseRibbon",
        108 => "ellipseRibbon2",
        109 => "flowChartProcess",
        110 => "flowChartDecision",
        111 => "flowChartInputOutput",
        112 => "flowChartPredefinedProcess",
        113 => "flowChartInternalStorage",
        114 => "flowChartDocument",
        115 => "flowChartMultidocument",
        116 => "flowChartTerminator",
        117 => "flowChartPreparation",
        118 => "flowChartManualInput",
        119 => "flowChartManualOperation",
        120 => "flowChartConnector",
        121 => "flowChartPunchedCard",
        122 => "flowChartPunchedTape",
        123 => "flowChartSummingJunction",
        124 => "flowChartOr",
        125 => "flowChartCollate",
        126 => "flowChartSort",
        127 => "flowChartExtract",
        128 => "flowChartMerge",
        130 => "flowChartOnlineStorage",
        131 => "flowChartMagneticTape",
        132 => "flowChartMagneticDisk",
        133 => "flowChartMagneticDrum",
        134 => "flowChartDisplay",
        135 => "flowChartDelay",
        176 => "flowChartAlternateProcess",
        177 => "flowChartOffpageConnector",
        182 => "leftRightUpArrow",
        183 => "sun",
        184 => "moon",
        185 => "bracketPair",
        186 => "bracePair",
        187 => "star4",
        188 => "doubleWave",
        _ => "rect",
    }
}

/// What the program adds to its shapes.
pub struct How<'a> {
    pub color: &'a dyn Fn(u32) -> String,
    /// The relation of a picture by its number from one.
    pub blip: &'a dyn Fn(u32) -> Option<String>,
    /// The text of a shape as `txBody`, empty — none.
    pub text: &'a dyn Fn(&Shape) -> String,
    /// Shapes without a word about it are filled and outlined, or not.
    pub fill: bool,
}

/// A place in EMU: x, y, width, height.
pub type Box4 = [i64; 4];

const FIXED: f64 = 65536.0;

fn alpha(v: Option<u32>) -> String {
    match v {
        Some(a) if a < 65536 => format!("<a:alpha val=\"{}\"/>", (a as f64 / FIXED * 100_000.0).round()),
        _ => String::new(),
    }
}

fn paint(c: &str, a: &str) -> String {
    format!("<a:srgbClr val=\"{c}\">{a}</a:srgbClr>")
}

/// A colour of a shape: it may be made of another one of the same shape, darker or lighter.
fn tone(s: &Shape, how: &How, v: u32) -> String {
    if v >> 24 & 0x10 == 0 || v & 0xFF < 0xF0 {
        return (how.color)(v);
    }
    let base = match v & 0xFF {
        0xF2 => s.p(0x1C0).unwrap_or(0),
        0xF5 => s.p(0x183).unwrap_or(0xFF_FFFF),
        _ => s.p(0x181).unwrap_or(0xFF_FFFF),
    };
    let c = u32::from_str_radix(&(how.color)(if base >> 24 & 0x10 != 0 { 0xFF_FFFF } else { base }), 16).unwrap_or(0);
    let by = (v >> 16 & 0xFF) as f64 / 255.0;
    let one = |c: u32| {
        let c = (c & 0xFF) as f64;
        (match v >> 8 & 0xF {
            1 => c * by,
            2 => 255.0 - (255.0 - c) * by,
            _ => c,
        }) as u8
    };
    super::hex([one(c >> 16), one(c >> 8), one(c)])
}

/// The fill of a shape or of a background, as an element.
pub fn fill(s: &Shape, how: &How) -> String {
    if s.on(0x1BF, 4).unwrap_or(how.fill) == false {
        return "<a:noFill/>".into();
    }
    let front = tone(s, how, s.p(0x181).unwrap_or(0xFF_FFFF));
    let back = tone(s, how, s.p(0x183).unwrap_or(0xFF_FFFF));
    let (a, b) = (alpha(s.p(0x182)), alpha(s.p(0x184)));
    match s.p(0x180).unwrap_or(0) {
        2 | 3 => {
            if let Some(r) = s.p(0x186).and_then(|b| (how.blip)(b)) {
                let how = if s.p(0x180) == Some(2) { "<a:tile/>" } else { "<a:stretch><a:fillRect/></a:stretch>" };
                return format!("<a:blipFill><a:blip r:embed=\"{r}\"/>{how}</a:blipFill>");
            }
            format!("<a:solidFill>{}</a:solidFill>", paint(&front, &a))
        }
        4..=8 => {
            // the angle is counted the other way round and from below
            let turn = s.p(0x18B).map_or(0.0, |v| v as i32 as f64 / FIXED);
            let angle = (90.0 - turn).rem_euclid(360.0);
            let focus = s.p(0x18C).map_or(0, |v| v as i32).clamp(-100, 100);
            let (one, two) = (paint(&front, &a), paint(&back, &b));
            let stop = |at: i32, c: &str| format!("<a:gs pos=\"{}\">{c}</a:gs>", at * 1000);
            // the focus says where the second colour stands
            let stops = match focus {
                0 => [stop(0, &two), stop(100, &one)].concat(),
                100 => [stop(0, &one), stop(100, &two)].concat(),
                f if f > 0 => [stop(0, &two), stop(f, &one), stop(100, &two)].concat(),
                f => [stop(0, &one), stop(-f, &two), stop(100, &one)].concat(),
            };
            let kind = if matches!(s.p(0x180), Some(5 | 6)) { "<a:path path=\"rect\"><a:fillToRect l=\"50000\" t=\"50000\" r=\"50000\" b=\"50000\"/></a:path>".to_owned() } else { format!("<a:lin ang=\"{:.0}\" scaled=\"0\"/>", angle * 60_000.0) };
            format!("<a:gradFill rotWithShape=\"1\"><a:gsLst>{stops}</a:gsLst>{kind}</a:gradFill>")
        }
        9 => String::new(),
        _ => format!("<a:solidFill>{}</a:solidFill>", paint(&front, &a)),
    }
}

fn line(s: &Shape, how: &How) -> String {
    // a line is always there, other shapes are outlined as their program does it
    let usual = how.fill || matches!(s.kind, 20 | 32..=40);
    if !s.on(0x1FF, 3).unwrap_or(usual) {
        return "<a:ln><a:noFill/></a:ln>".into();
    }
    let color = tone(s, how, s.p(0x1C0).unwrap_or(0));
    let dash = match s.p(0x1CE).unwrap_or(0) {
        1 => "sysDash",
        2 => "sysDot",
        3 => "sysDashDot",
        4 => "sysDashDotDot",
        5 => "dot",
        6 => "dash",
        7 => "lgDash",
        8 => "dashDot",
        9 => "lgDashDot",
        10 => "lgDashDotDot",
        _ => "solid",
    };
    let tip = |id: u16, name: &str, w: u16, l: u16| {
        let t = match s.p(id) {
            Some(1) => "triangle",
            Some(2) => "stealth",
            Some(3) => "diamond",
            Some(4) => "oval",
            Some(5) => "arrow",
            _ => return String::new(),
        };
        let size = |id: u16| ["sm", "med", "lg"][s.p(id).unwrap_or(1).min(2) as usize];
        format!("<a:{name} type=\"{t}\" w=\"{}\" len=\"{}\"/>", size(w), size(l))
    };
    format!(
        "<a:ln w=\"{}\"><a:solidFill>{}</a:solidFill><a:prstDash val=\"{dash}\"/>{}{}</a:ln>",
        s.p(0x1CB).unwrap_or(9525).min(20_000_000),
        paint(&color, &alpha(s.p(0x1C1))),
        tip(0x1D0, "headEnd", 0x1D2, 0x1D3),
        tip(0x1D1, "tailEnd", 0x1D4, 0x1D5)
    )
}

/// A shape drawn by hand: its points and what is done with them.
fn free(s: &Shape) -> Option<String> {
    let v = s.more.get(&0x145)?;
    let (n, size) = (u16_at(v, 0) as usize, u16_at(v, 4));
    // pairs of short numbers are written as “−16”
    let long = size == 8;
    let step = if long { 8 } else { 4 };
    let pts: Vec<(i32, i32)> = (0..n.min(100_000)).map(|i| 6 + i * step).take_while(|a| a + step <= v.len()).map(|a| if long { (i32_at(v, a), i32_at(v, a + 4)) } else { (i16_at(v, a) as i32, i16_at(v, a + 2) as i32) }).collect();
    if pts.is_empty() {
        return None;
    }
    let edge = |id: u16, d: i32| s.p(id).map_or(d, |v| v as i32);
    let (l, t, r, b) = (edge(0x140, 0), edge(0x141, 0), edge(0x142, 21_600), edge(0x143, 21_600));
    // a number with this sign means one of the formulas of the shape: such a shape is left as a box
    if pts.iter().any(|p| (p.0 as u32) >> 24 == 0x80 || (p.1 as u32) >> 24 == 0x80) || r <= l || b <= t {
        return None;
    }
    let pt = |i: usize| pts.get(i).map(|p| format!("<a:pt x=\"{}\" y=\"{}\"/>", p.0 as i64 - l as i64, p.1 as i64 - t as i64));
    let mut x = String::new();
    let mut at = 0;
    match s.more.get(&0x146) {
        Some(g) => {
            for i in 0..(u16_at(g, 0) as usize).min(100_000) {
                let c = u16_at(g, 6 + i * 2);
                let count = (c & 0x1FFF).max(1) as usize;
                match c >> 13 {
                    0 => {
                        for _ in 0..count {
                            x += &format!("<a:lnTo>{}</a:lnTo>", pt(at)?);
                            at += 1;
                        }
                    }
                    1 => {
                        for _ in 0..count {
                            x += &format!("<a:cubicBezTo>{}{}{}</a:cubicBezTo>", pt(at)?, pt(at + 1)?, pt(at + 2)?);
                            at += 3;
                        }
                    }
                    2 => {
                        x += &format!("<a:moveTo>{}</a:moveTo>", pt(at)?);
                        at += 1;
                    }
                    3 => x += "<a:close/>",
                    4 => break,
                    // “no line”, “no fill” and the like change nothing here; an arc is not drawn
                    _ if c >> 8 & 0x1F >= 0x0A => {}
                    _ => return None,
                }
            }
        }
        None => {
            x += &format!("<a:moveTo>{}</a:moveTo>", pt(0)?);
            for i in 1..pts.len() {
                x += &format!("<a:lnTo>{}</a:lnTo>", pt(i)?);
            }
        }
    }
    Some(format!("<a:custGeom><a:pathLst><a:path w=\"{}\" h=\"{}\">{x}</a:path></a:pathLst></a:custGeom>", r as i64 - l as i64, b as i64 - t as i64))
}

/// A shape as DrawingML in the place `r`; empty — nothing is to be seen.
pub fn xml(s: &Shape, r: Box4, how: &How) -> String {
    // hidden, or a control
    if s.on(0x3BF, 1) == Some(true) {
        return String::new();
    }
    let turn = s.turn();
    let (fh, fv) = (s.flags & 0x40 != 0, s.flags & 0x80 != 0);
    // a shape on its side: its place is written for the shape that has not been turned, but with the sides changed
    let [mut x, mut y, mut w, mut h] = r;
    if ((turn.rem_euclid(180.0)) - 90.0).abs() < 45.0 {
        (x, y, w, h) = (x + (w - h) / 2, y + (h - w) / 2, h, w);
    }
    let mut at = String::new();
    if turn != 0.0 {
        at += &format!(" rot=\"{:.0}\"", turn.rem_euclid(360.0) * 60_000.0);
    }
    if fh {
        at += " flipH=\"1\"";
    }
    if fv {
        at += " flipV=\"1\"";
    }
    let name = format!("<p:nvSpPr><p:cNvPr id=\"{}\" name=\"\"/></p:nvSpPr>", s.id);
    let place = |inner: &str| format!("<a:xfrm{at}><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/>{inner}</a:xfrm>");
    if !s.kids.is_empty() || s.flags & 1 != 0 {
        let c = s.inner.unwrap_or([0, 0, w as i32, h as i32]);
        let inner = format!("<a:chOff x=\"{}\" y=\"{}\"/><a:chExt cx=\"{}\" cy=\"{}\"/>", c[0], c[1], c[2] as i64 - c[0] as i64, c[3] as i64 - c[1] as i64);
        let kids: String = s.kids.iter().map(|k| k.child.map_or(String::new(), |c| xml(k, [c[0] as i64, c[1] as i64, c[2] as i64 - c[0] as i64, c[3] as i64 - c[1] as i64], how))).collect();
        return format!("<p:grpSp>{name}<p:grpSpPr>{}</p:grpSpPr>{kids}</p:grpSp>", place(&inner));
    }
    if let Some(id) = s.p(0x104).filter(|v| *v > 0).and_then(|v| (how.blip)(v)) {
        let side = |id: u16| s.p(id).map_or(0.0, |v| v as i32 as f64 / FIXED * 100_000.0).round();
        let line = if s.on(0x1FF, 3) == Some(true) { line(s, how) } else { String::new() };
        return format!(
            "<p:pic>{}<p:blipFill><a:blip r:embed=\"{id}\"/><a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}<a:prstGeom prst=\"rect\"/>{line}</p:spPr></p:pic>",
            name.replace("nvSpPr", "nvPicPr"),
            side(0x102),
            side(0x100),
            side(0x103),
            side(0x101),
            place("")
        );
    }
    let round = if s.kind == 2 { format!("<a:avLst><a:gd name=\"adj\" fmla=\"val {}\"/></a:avLst>", (s.p(0x147).map_or(3600, |v| v as i32) as f64 / 21_600.0 * 100_000.0).clamp(0.0, 50_000.0).round()) } else { String::new() };
    let geom = free(s).unwrap_or_else(|| format!("<a:prstGeom prst=\"{}\">{round}</a:prstGeom>", preset(s.kind)));
    // letters drawn as a shape: shown as a big text
    if let Some(t) = s.words(0xC0).filter(|_| (24..=31).contains(&s.kind) || (136..=175).contains(&s.kind)) {
        let lines = t.lines().count().max(1) as i64;
        let size = (h as f64 / 12_700.0 / lines as f64 * 0.75).min(w as f64 / 12_700.0 / t.lines().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f64 * 1.7).clamp(4.0, 400.0);
        let font = s.words(0xC5).map_or(String::new(), |f| format!("<a:latin typeface=\"{}\"/>", super::esc(&f)));
        let bold = if s.on(0xFF, 5) == Some(true) { " b=\"1\"" } else { "" };
        let body: String = t.split(['\r', '\n']).filter(|l| !l.is_empty()).map(|l| format!("<a:p><a:pPr algn=\"ctr\"/><a:r><a:rPr sz=\"{:.0}\"{bold}>{}{font}</a:rPr><a:t>{}</a:t></a:r></a:p>", size * 100.0, fill(s, &How { fill: true, ..*how }), super::esc(l))).collect();
        return format!("<p:sp>{name}<p:spPr>{}<a:prstGeom prst=\"rect\"/><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr wrap=\"none\" lIns=\"0\" rIns=\"0\" tIns=\"0\" bIns=\"0\" anchor=\"ctr\"/>{body}</p:txBody></p:sp>", place(""));
    }
    let fill = if matches!(s.kind, 20 | 32..=40) { "<a:noFill/>".into() } else { fill(s, how) };
    let tag = if matches!(s.kind, 20 | 32..=40) { "cxnSp" } else { "sp" };
    format!("<p:{tag}>{name}<p:spPr>{}{geom}{fill}{}</p:spPr>{}</p:{tag}>", place(""), line(s, how), (how.text)(s))
}

/// The box of a text inside of a shape: margins, where it stands.
pub fn body_pr(s: &Shape, wrap: bool) -> String {
    let side = |id: u16, d: u32| s.p(id).unwrap_or(d).min(50_000_000);
    let (anchor, mid) = match s.p(0x87).unwrap_or(0) {
        0 | 6 | 8 => ("t", false),
        1 => ("ctr", false),
        2 | 7 | 9 => ("b", false),
        3 => ("t", true),
        4 => ("ctr", true),
        _ => ("b", true),
    };
    let dir = match s.p(0x88) {
        Some(1 | 3 | 5) => " vert=\"vert\"",
        Some(2) => " vert=\"vert270\"",
        _ => "",
    };
    let wrap = if s.p(0x85).map_or(wrap, |v| v != 2) { "square" } else { "none" };
    format!("<a:bodyPr wrap=\"{wrap}\" lIns=\"{}\" tIns=\"{}\" rIns=\"{}\" bIns=\"{}\" anchor=\"{anchor}\"{}{dir}/>", side(0x81, 91_440), side(0x82, 45_720), side(0x83, 91_440), side(0x84, 45_720), if mid { " anchorCtr=\"1\"" } else { "" })
}
