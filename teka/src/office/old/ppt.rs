//! Shows of PowerPoint 97–2003 (.ppt) written anew as .pptx (MS-PPT). Every slide is written whole: the shapes of its master and
//! the looks of its texts are put into it, so nothing is left to inherit.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::escher::{self, How, Shape};
use super::{cut, esc, hex, i16_at, i32_at, u16_at, u32_at, utf16, Cfb, Fault, Pack, THEME};

/// EMU in a unit of the file: there are 576 of them in an inch.
const UNIT: f64 = 1587.5;
const MAX_SLIDES: usize = 5000;
/// Of the text of one shape: every field puts in a copy of the footer.
const MAX_XML: usize = 64 << 20;

type Scheme = [[u8; 3]; 8];

/// Looks of a paragraph and of its letters; None — as before.
#[derive(Default, Clone, Debug)]
struct Looks {
    align: Option<u16>,
    line: Option<i16>,
    before: Option<i16>,
    after: Option<i16>,
    left: Option<i16>,
    first: Option<i16>,
    bullet: Option<bool>,
    own_font: Option<bool>,
    own_color: Option<bool>,
    own_size: Option<bool>,
    sign: Option<u16>,
    sign_font: Option<u16>,
    sign_size: Option<i16>,
    sign_color: Option<u32>,
    bold: Option<bool>,
    italic: Option<bool>,
    under: Option<bool>,
    font: Option<u16>,
    size: Option<u16>,
    color: Option<u32>,
    raise: Option<i16>,
    /// The number of its record among those of PowerPoint 2000.
    newer: usize,
}

macro_rules! over {
    ($a:ident, $b:ident, $($f:ident)*) => { $( if $b.$f.is_some() { $a.$f = $b.$f; } )* };
}

impl Looks {
    fn over(&mut self, o: &Looks) {
        over!(self, o, align line before after left first bullet own_font own_color own_size sign sign_font sign_size sign_color bold italic under font size color raise);
        if o.newer > 0 {
            self.newer = o.newer;
        }
    }
}

/// Reads one after another; what lies past the end is zero.
struct Bytes<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bytes<'_> {
    fn u16(&mut self) -> u16 {
        self.at += 2;
        u16_at(self.b, self.at - 2)
    }

    fn u32(&mut self) -> u32 {
        self.at += 4;
        u32_at(self.b, self.at - 4)
    }

    fn done(&self) -> bool {
        self.at >= self.b.len()
    }

    fn para(&mut self, l: &mut Looks) {
        let m = self.u32();
        let has = |bit: u32| m >> bit & 1 == 1;
        if m & 15 != 0 {
            let f = self.u16();
            let flag = |bit: u32| has(bit).then_some(f >> bit & 1 == 1);
            (l.bullet, l.own_font, l.own_color, l.own_size) = (flag(0).or(l.bullet), flag(1).or(l.own_font), flag(2).or(l.own_color), flag(3).or(l.own_size));
        }
        if has(7) {
            l.sign = Some(self.u16());
        }
        if has(4) {
            l.sign_font = Some(self.u16());
        }
        if has(6) {
            l.sign_size = Some(self.u16() as i16);
        }
        if has(5) {
            l.sign_color = Some(self.u32());
        }
        if has(11) {
            l.align = Some(self.u16());
        }
        if has(12) {
            l.line = Some(self.u16() as i16);
        }
        if has(13) {
            l.before = Some(self.u16() as i16);
        }
        if has(14) {
            l.after = Some(self.u16() as i16);
        }
        if has(8) {
            l.left = Some(self.u16() as i16);
        }
        if has(10) {
            l.first = Some(self.u16() as i16);
        }
        if has(15) {
            self.u16();
        }
        if has(20) {
            let n = self.u16() as usize;
            self.at += n * 4;
        }
        if has(16) {
            self.u16();
        }
        if m >> 17 & 7 != 0 {
            self.u16();
        }
        if has(21) {
            self.u16();
        }
    }

    fn letters(&mut self, l: &mut Looks) {
        let m = self.u32();
        let has = |bit: u32| m >> bit & 1 == 1;
        if m & 0x3EB7 != 0 {
            let f = self.u16();
            let flag = |bit: u32| has(bit).then_some(f >> bit & 1 == 1);
            (l.bold, l.italic, l.under) = (flag(0).or(l.bold), flag(1).or(l.italic), flag(2).or(l.under));
            l.newer = (f >> 10 & 15) as usize;
        }
        if has(16) {
            l.font = Some(self.u16());
        }
        for bit in [21, 22, 23] {
            if has(bit) {
                self.u16();
            }
        }
        if has(17) {
            l.size = Some(self.u16());
        }
        if has(18) {
            l.color = Some(self.u32());
        }
        if has(19) {
            l.raise = Some(self.u16() as i16);
        }
    }
}

/// Looks of the five levels for every kind of text.
type Levels = HashMap<u16, Vec<Looks>>;

fn levels(kind: u16, b: &[u8]) -> Vec<Looks> {
    let mut r = Bytes { b, at: 0 };
    let n = r.u16().min(5);
    let mut out: Vec<Looks> = Vec::new();
    for _ in 0..n {
        if kind >= 5 {
            r.u16();
        }
        // a level says how it differs from the one above
        let mut l = out.last().cloned().unwrap_or_default();
        r.para(&mut l);
        r.letters(&mut l);
        out.push(l);
    }
    out
}

/// A text with everything that is said about it.
#[derive(Default, Clone)]
struct Text {
    kind: u16,
    text: Vec<u16>,
    looks: Vec<u8>,
    ruler: Vec<u8>,
    /// Places of what is put in when it is shown: the number of the slide, the date, the footer.
    fields: Vec<(usize, u16)>,
    links: Vec<(usize, usize)>,
}

/// The records of a text; in the outline of a slide there are several texts, each with a head.
fn texts(b: &[u8]) -> Vec<Text> {
    let mut out: Vec<Text> = Vec::new();
    for r in escher::records(b) {
        if r.kind == 0x0F9F || out.is_empty() {
            out.push(Text { kind: 4, ..Text::default() });
        }
        let Some(t) = out.last_mut() else { break };
        match r.kind {
            0x0F9F => t.kind = u16_at(r.body, 0),
            0x0FA0 => t.text = r.body.chunks_exact(2).map(|c| u16_at(c, 0)).collect(),
            0x0FA8 => t.text = r.body.iter().map(|c| *c as u16).collect(),
            0x0FA1 => t.looks = r.body.to_vec(),
            0x0FA6 => t.ruler = r.body.to_vec(),
            0x0FD8 | 0x0FF7..=0x0FFA | 0x1015 => t.fields.push((u32_at(r.body, 0) as usize, r.kind)),
            0x0FDF if r.number() == 0 => t.links.push((u32_at(r.body, 0) as usize, u32_at(r.body, 4) as usize)),
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct Page {
    id: u32,
    /// The page it takes its looks from.
    master: u32,
    flags: u16,
    scheme: Option<Scheme>,
    levels: Levels,
    shapes: Vec<Shape>,
    back: Option<Shape>,
    texts: Vec<Text>,
    hidden: bool,
    foot: Option<Foot>,
}

/// What stands at the lower edge.
#[derive(Default, Clone)]
struct Foot {
    flags: u16,
    date: String,
    footer: String,
}

fn foot(b: &[u8]) -> Foot {
    let mut f = Foot::default();
    for r in escher::records(b) {
        match (r.kind, r.number()) {
            (0x0FDA, _) => f.flags = u16_at(r.body, 2),
            (0x0FBA, 0) => f.date = utf16(r.body),
            (0x0FBA, 2) => f.footer = utf16(r.body),
            _ => {}
        }
    }
    f
}

fn page(b: &[u8]) -> Page {
    let mut p = Page { flags: 7, ..Page::default() };
    for r in escher::records(b) {
        match r.kind {
            0x03EF => (p.master, p.flags) = (u32_at(r.body, 12), u16_at(r.body, 20)),
            0x07F0 if r.number() == 1 => p.scheme = Some([0, 1, 2, 3, 4, 5, 6, 7].map(|i| [0, 1, 2].map(|k| r.body.get(i * 4 + k).copied().unwrap_or(0)))),
            0x0FA3 => {
                p.levels.insert(r.number(), levels(r.number(), r.body));
            }
            0x040C => p.shapes = escher::shapes(r.body, &mut p.back),
            0x03F9 => p.hidden = u16_at(r.body, 10) & 4 != 0,
            0x0FD9 => p.foot = Some(foot(r.body)),
            _ => {}
        }
    }
    p
}

struct Show {
    levels: Levels,
    fonts: Vec<String>,
    foot: Foot,
    usual: HashMap<u16, u32>,
    blips: Vec<Option<(&'static str, Vec<u8>)>>,
}

const NUMBERS: [&str; 16] = [
    "alphaLcPeriod", "alphaUcPeriod", "arabicParenR", "arabicPeriod", "romanLcParenBoth", "romanLcParenR", "romanLcPeriod", "romanUcPeriod", "alphaLcParenBoth", "alphaLcParenR", "alphaUcParenBoth", "alphaUcParenR", "arabicParenBoth",
    "arabicPlain", "romanUcParenBoth", "romanUcParenR",
];

/// Numbers of the lists: PowerPoint 2000 and later write them beside the shape. (kind, from which)
fn numbers(data: &[u8]) -> Vec<Option<(u16, u16)>> {
    let mut out = Vec::new();
    for tag in escher::records(data).filter(|r| r.kind == 0x1388).flat_map(|r| escher::records(r.body)).filter(|r| r.kind == 0x138A) {
        let nine = escher::records(tag.body).any(|r| r.kind == 0x0FBA && utf16(r.body) == "___PPT9");
        for r in escher::records(tag.body).filter(|r| nine && r.kind == 0x138B).flat_map(|r| escher::records(r.body)).filter(|r| r.kind == 0x0FAC) {
            let mut b = Bytes { b: r.body, at: 0 };
            while !b.done() && out.len() < 1000 {
                let m = b.u32();
                if m >> 23 & 1 == 1 {
                    b.u16();
                }
                let on = if m >> 24 & 1 == 1 { b.u16() != 0 } else { false };
                let kind = if m >> 25 & 1 == 1 { Some((b.u16(), b.u16())) } else { None };
                out.push(if on { Some(kind.unwrap_or((3, 1))) } else { None });
                // the letters, then their language
                if b.u32() >> 20 & 1 == 1 {
                    b.u32();
                }
                let m = b.u32();
                for (bit, size) in [(0, 2), (1, 2), (2, 2), (6, 2), (5, 4)] {
                    if m >> bit & 1 == 1 {
                        b.at += size;
                    }
                }
                if m >> 9 & 1 == 1 {
                    b.at += b.u32() as usize * 4;
                }
            }
        }
    }
    out
}

impl Show {
    fn color(s: &Scheme, v: u32) -> String {
        let rgb = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
        match v >> 24 {
            i @ 0..=7 => hex(s[i as usize]),
            _ => hex(rgb),
        }
    }

    /// Colours of shapes: a number of the scheme has a sign of its own.
    fn ink(s: &Scheme, v: u32) -> String {
        if v >> 24 & 8 != 0 { hex(s[(v & 7) as usize]) } else { hex([v as u8, (v >> 8) as u8, (v >> 16) as u8]) }
    }

    /// The usual looks of a level of a kind of text.
    fn level(&self, master: &Page, kind: u16, at: usize) -> Looks {
        let mut l = Looks { size: Some(18), color: Some(0x0100_0000), ..Looks::default() };
        let mut add = |from: &Levels, kind: u16| {
            if let Some(v) = from.get(&kind).and_then(|v| v.get(at).or(v.last())) {
                l.over(v);
            }
        };
        add(&self.levels, 4);
        // the texts of the special pages are made of the main two
        match kind {
            5 | 7 | 8 => add(&master.levels, 1),
            6 => add(&master.levels, 0),
            _ => {}
        }
        add(&master.levels, kind);
        l
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&self, t: &Text, master: &Page, scheme: &Scheme, shape: &Shape, number: usize, foot: &Foot) -> String {
        let n = t.text.len();
        let mut b = Bytes { b: &t.looks, at: 0 };
        // (to where, the level, the looks)
        let mut paras: Vec<(usize, usize, Looks)> = Vec::new();
        let mut at = 0;
        while at <= n && !b.done() {
            at += b.u32() as usize;
            let level = b.u16().min(4) as usize;
            let mut l = Looks::default();
            b.para(&mut l);
            paras.push((at, level, l));
        }
        let mut runs: Vec<(usize, Looks)> = Vec::new();
        at = 0;
        while at <= n && !b.done() {
            at += b.u32() as usize;
            let mut l = Looks::default();
            b.letters(&mut l);
            runs.push((at, l));
        }
        // places of the levels, set for this text
        let mut ruler = [(None, None); 5];
        if !t.ruler.is_empty() {
            let mut b = Bytes { b: &t.ruler, at: 0 };
            let m = b.u32();
            if m & 2 != 0 {
                b.u16();
            }
            if m & 1 != 0 {
                b.u16();
            }
            if m & 4 != 0 {
                let n = b.u16() as usize;
                b.at += n * 4;
            }
            for (i, r) in ruler.iter_mut().enumerate() {
                if m >> (3 + i) & 1 == 1 {
                    r.0 = Some(b.u16() as i16);
                }
                if m >> (8 + i) & 1 == 1 {
                    r.1 = Some(b.u16() as i16);
                }
            }
        }
        let lists = numbers(&shape.data);
        let mut x = String::new();
        let mut from = 0;
        for line in t.text.split(|c| *c == 13) {
            let to = from + line.len();
            let p = paras.iter().find(|p| p.0 > from);
            let level = p.map_or(0, |p| p.1);
            let mut base = self.level(master, t.kind, level);
            if let Some(p) = p {
                base.over(&p.2);
            }
            (base.left, base.first) = (ruler[level].0.or(base.left), ruler[level].1.or(base.first));
            let first = runs.iter().find(|r| r.0 > from).map(|r| &r.1);
            let mut look = base.clone();
            if let Some(f) = first {
                look.over(f);
            }
            let list = first.and_then(|f| lists.get(f.newer).copied().flatten());
            x += "<a:p>";
            x += &self.para(&base, &look, scheme, level, list);
            let mut at = from;
            while at < to && x.len() < MAX_XML {
                let r = runs.iter().find(|r| r.0 > at);
                let field = t.fields.iter().find(|f| f.0 == at);
                let mut end = r.map_or(to, |r| r.0).min(to);
                if field.is_some() {
                    end = at + 1;
                } else if let Some(f) = t.fields.iter().map(|f| f.0).filter(|f| *f > at).min() {
                    end = end.min(f);
                }
                let link = t.links.iter().any(|l| (l.0..l.1).contains(&at));
                for l in &t.links {
                    for e in [l.0, l.1] {
                        if e > at {
                            end = end.min(e);
                        }
                    }
                }
                let mut look = base.clone();
                if let Some(r) = r {
                    look.over(&r.1);
                }
                if link {
                    (look.color, look.under) = (Some(0x0600_0000), Some(true));
                }
                let pr = self.run(&look, scheme, "a:rPr");
                let s = match field.map(|f| f.1) {
                    Some(0x0FD8) => number.to_string(),
                    Some(0x0FFA) => foot.footer.clone(),
                    Some(0x0FF8) => foot.date.clone(),
                    Some(0x0FF7) => {
                        let now = crate::model::fmt_time(Some(std::time::SystemTime::now()));
                        now.split(' ').next().unwrap_or_default().to_owned()
                    }
                    Some(_) => String::new(),
                    None => String::from_utf16_lossy(&t.text[at..end]),
                };
                for (i, s) in s.split('\u{b}').enumerate() {
                    if i > 0 {
                        let _ = write!(x, "<a:br>{pr}</a:br>");
                    }
                    if !s.is_empty() {
                        let _ = write!(x, "<a:r>{pr}<a:t>{}</a:t></a:r>", esc(s));
                    }
                }
                at = end.max(at + 1);
            }
            if line.is_empty() {
                x += &self.run(&look, scheme, "a:endParaRPr");
            }
            x += "</a:p>";
            from = to + 1;
        }
        x
    }

    fn font(&self, i: Option<u16>) -> String {
        i.and_then(|i| self.fonts.get(i as usize)).map_or(String::new(), |f| esc(f))
    }

    fn run(&self, l: &Looks, s: &Scheme, tag: &str) -> String {
        let font = self.font(l.font);
        format!(
            "<{tag} sz=\"{}\" b=\"{}\" i=\"{}\" u=\"{}\"{}><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>{}</{tag}>",
            l.size.unwrap_or(18).clamp(1, 4000) as u32 * 100,
            l.bold.unwrap_or(false) as u8,
            l.italic.unwrap_or(false) as u8,
            if l.under == Some(true) { "sng" } else { "none" },
            l.raise.filter(|r| *r != 0).map_or(String::new(), |r| format!(" baseline=\"{}\"", r as i32 * 1000)),
            Self::color(s, l.color.unwrap_or(0x0100_0000)),
            if font.is_empty() { String::new() } else { format!("<a:latin typeface=\"{font}\"/><a:cs typeface=\"{font}\"/>") }
        )
    }

    fn para(&self, l: &Looks, letters: &Looks, s: &Scheme, level: usize, list: Option<(u16, u16)>) -> String {
        let left = l.left.unwrap_or(0) as f64 * UNIT;
        let first = l.first.map_or(0.0, |f| f as f64 * UNIT - left);
        let space = |tag: &str, v: Option<i16>, usual: i16| {
            let v = v.unwrap_or(usual);
            // above zero it is a part of the line, below — a length
            let v = if v >= 0 { format!("<a:spcPct val=\"{}\"/>", v as i32 * 1000) } else { format!("<a:spcPts val=\"{:.0}\"/>", -(v as f64) * 12.5) };
            format!("<a:{tag}>{v}</a:{tag}>")
        };
        let mut x = format!(
            "<a:pPr marL=\"{left:.0}\" indent=\"{first:.0}\" lvl=\"{level}\" algn=\"{}\">{}{}{}",
            ["l", "ctr", "r", "just", "dist"].get(l.align.unwrap_or(0) as usize).unwrap_or(&"l"),
            space("lnSpc", l.line, 100),
            space("spcBef", l.before, 0),
            space("spcAft", l.after, 0)
        );
        if l.bullet == Some(true) || list.is_some() {
            if let Some(c) = l.sign_color.filter(|_| l.own_color == Some(true)) {
                let _ = write!(x, "<a:buClr><a:srgbClr val=\"{}\"/></a:buClr>", Self::color(s, c));
            }
            if let Some(v) = l.sign_size.filter(|_| l.own_size == Some(true)) {
                let _ = if v >= 0 { write!(x, "<a:buSzPct val=\"{}\"/>", v as i32 * 1000) } else { write!(x, "<a:buSzPts val=\"{}\"/>", -(v as i32) * 100) };
            }
            let font = self.font(if l.own_font == Some(true) { l.sign_font } else { letters.font });
            if let Some((kind, from)) = list {
                let _ = write!(x, "<a:buAutoNum type=\"{}\" startAt=\"{}\"/>", NUMBERS.get(kind as usize).unwrap_or(&"arabicPeriod"), from.max(1));
            } else {
                let c = char::from_u32(l.sign.unwrap_or(0x2022) as u32).unwrap_or('•');
                let _ = write!(x, "<a:buFont typeface=\"{font}\"/><a:buChar char=\"{}\"/>", esc(c.encode_utf8(&mut [0; 4])));
            }
        } else {
            x += "<a:buNone/>";
        }
        x + "</a:pPr>"
    }
}

/// What a shape is on its page: the number of its place in the layout.
fn role(s: &Shape) -> Option<u8> {
    escher::records(&s.data).find(|r| r.kind == 0x0BC3).and_then(|r| r.body.get(4).copied())
}

fn find(all: &[Shape], id: u32) -> Option<&Shape> {
    all.iter().find_map(|s| if s.id == id { Some(s) } else { find(&s.kids, id) })
}

/// What a shape does not say itself is as in the shape of the master, then as in the whole show.
fn inherit(s: &mut Shape, master: &[Shape], usual: &HashMap<u16, u32>) {
    let from = s.p(0x301).and_then(|id| find(master, id));
    // a picture has a line only if it is said so
    let picture = s.p(0x104).is_some();
    for (more, v) in from.iter().flat_map(|m| &m.props).chain(usual.iter().filter(|u| !picture || *u.0 != 0x1FF)) {
        let old = s.props.entry(*more).or_insert(*v);
        if more & 0x3F == 0x3F {
            *old = escher::switches(*old, *v);
        }
    }
    for k in &mut s.kids {
        inherit(k, master, usual);
    }
}

fn anchor(b: &[u8]) -> escher::Box4 {
    // above, at the left, at the right, below
    let v = if b.len() >= 16 { [0, 4, 8, 12].map(|i| i32_at(b, i)) } else { [0, 2, 4, 6].map(|i| i16_at(b, i) as i32) };
    let e = |v: i32| (v as f64 * UNIT) as i64;
    [e(v[1]), e(v[0]), e(v[2]) - e(v[1]), e(v[3]) - e(v[0])]
}

pub fn convert(c: &Cfb) -> Result<Vec<u8>, Fault> {
    let b = c.stream("PowerPoint Document").ok_or(Fault::Damaged)?;
    let user = c.stream("Current User").ok_or(Fault::Damaged)?;
    if u32_at(&user, 12) == 0xF3D1_C4DF {
        return Err(Fault::Password);
    }
    // where every part lies: the newest place counts
    let mut places: HashMap<u32, usize> = HashMap::new();
    let mut root = 0;
    let mut edit = u32_at(&user, 16) as usize;
    for _ in 0..1000 {
        let Some(r) = escher::records(cut(&b, edit, usize::MAX)).next().filter(|r| r.kind == 0x0FF5) else { break };
        if root == 0 {
            root = u32_at(r.body, 16);
            if r.body.len() >= 32 && u32_at(r.body, 28) != 0 {
                return Err(Fault::Password);
            }
        }
        let list = escher::records(cut(&b, u32_at(r.body, 12) as usize, usize::MAX)).next().filter(|r| r.kind == 0x1772);
        let mut l = Bytes { b: list.map_or(&[][..], |l| l.body), at: 0 };
        while !l.done() {
            let v = l.u32();
            for i in 0..v >> 20 {
                let at = l.u32() as usize;
                places.entry((v & 0xF_FFFF) + i).or_insert(at);
            }
        }
        let before = u32_at(r.body, 8) as usize;
        if before == 0 || before >= edit {
            break;
        }
        edit = before;
    }
    let part = |id: u32| escher::records(cut(&b, *places.get(&id)?, usize::MAX)).next();
    let doc = part(root).filter(|r| r.kind == 0x03E8).ok_or(Fault::Damaged)?;
    let mut show = Show { levels: HashMap::new(), fonts: Vec::new(), foot: Foot::default(), usual: HashMap::new(), blips: Vec::new() };
    let (mut w, mut h, mut first) = (5760, 4320, 1);
    let mut masters: Vec<Page> = Vec::new();
    let mut slides: Vec<Page> = Vec::new();
    let pictures = c.stream("Pictures").unwrap_or_default();
    for r in escher::records(doc.body) {
        match r.kind {
            0x03E9 => (w, h, first) = (i32_at(r.body, 0).clamp(100, 60_000), i32_at(r.body, 4).clamp(100, 60_000), u16_at(r.body, 32)),
            0x03F2 => {
                for k in escher::records(r.body) {
                    match k.kind {
                        0x07D5 => {
                            for f in escher::records(k.body).filter(|f| f.kind == 0x0FB7) {
                                let i = f.number() as usize;
                                if i < 5000 {
                                    show.fonts.resize(show.fonts.len().max(i + 1), String::new());
                                    show.fonts[i] = utf16(cut(f.body, 0, 64)).split('\0').next().unwrap_or_default().to_owned();
                                }
                            }
                        }
                        0x0FA3 => {
                            show.levels.insert(k.number(), levels(k.number(), k.body));
                        }
                        _ => {}
                    }
                }
            }
            0x040B => {
                for k in escher::records(r.body).filter(|k| k.kind == 0xF000).flat_map(|k| escher::records(k.body)) {
                    if k.kind == 0xF001 {
                        show.blips = escher::blips(k.body, Some(&pictures));
                    }
                }
                // looks every shape begins with
                for k in escher::records(r.body).filter(|k| k.kind == 0xF000) {
                    show.usual = Shape::read(k.body).props;
                }
            }
            0x0FD9 if r.number() == 3 => show.foot = foot(r.body),
            0x0FF0 if r.number() < 2 => {
                // a page, then the texts of its outline
                let mut at = 0;
                let mut list: Vec<(u32, u32, usize, usize)> = Vec::new();
                while let Some(k) = escher::records(cut(r.body, at, usize::MAX)).next() {
                    let next = at + 8 + k.body.len();
                    if k.kind == 0x03F3 {
                        list.push((u32_at(k.body, 0), u32_at(k.body, 12), next, next));
                    } else if let Some(l) = list.last_mut() {
                        l.3 = next;
                    }
                    at = next;
                }
                let mut seen = std::collections::HashSet::new();
                for (id, number, from, to) in list.into_iter().filter(|l| seen.insert(l.0)).take(MAX_SLIDES) {
                    let Some(p) = part(id) else { continue };
                    let mut p = page(p.body);
                    p.id = number;
                    p.texts = texts(cut(r.body, from, to - from));
                    if p.texts.len() == 1 && p.texts[0].text.is_empty() && from == to {
                        p.texts.clear();
                    }
                    if r.number() == 1 { masters.push(p) } else { slides.push(p) }
                }
            }
            _ => {}
        }
    }
    if slides.is_empty() && masters.is_empty() {
        return Err(Fault::Damaged);
    }
    let mut pack = Pack::new();
    let mut pics = Vec::new();
    for (i, p) in show.blips.iter().enumerate() {
        if let Some((ext, b)) = p {
            pack.add(&format!("ppt/media/image{}.{ext}", i + 1), b);
            pics.push((format!("p{}", i + 1), "image", format!("../media/image{}.{ext}", i + 1)));
        }
    }
    let tree = |inner: &str| format!("<p:cSld>{inner}</p:cSld>");
    pack.add("ppt/theme/theme1.xml", THEME.as_bytes());
    pack.add("ppt/slideMasters/slideMaster1.xml", format!("<p:sldMaster>{}<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/></p:sldMaster>", tree("<p:spTree/>")).as_bytes());
    pack.rels("ppt/slideMasters/slideMaster1.xml", &[("t".into(), "theme", "../theme/theme1.xml".into()), ("l".into(), "slideLayout", "../slideLayouts/slideLayout1.xml".into())]);
    pack.add("ppt/slideLayouts/slideLayout1.xml", format!("<p:sldLayout>{}</p:sldLayout>", tree("<p:spTree/>")).as_bytes());
    pack.rels("ppt/slideLayouts/slideLayout1.xml", &[("m".into(), "slideMaster", "../slideMasters/slideMaster1.xml".into())]);

    let mut list = String::new();
    let mut rels = vec![("m".to_owned(), "slideMaster", "slideMasters/slideMaster1.xml".to_owned()), ("t".to_owned(), "theme", "theme/theme1.xml".to_owned())];
    let nothing = Page::default();
    for (i, p) in slides.iter_mut().enumerate() {
        let near = masters.iter().find(|m| m.id == p.master).unwrap_or(&nothing);
        // the page of a title stands between the slide and the main master
        let main = if near.levels.is_empty() { masters.iter().find(|m| m.id == near.master).unwrap_or(near) } else { near };
        let office: Scheme = [[255; 3], [0; 3], [128; 3], [0; 3], [0xBB, 0xE0, 0xE3], [0x33, 0x33, 0x99], [0, 0x99, 0x99], [0x99, 0xCC, 0]];
        let own = if p.flags & 2 == 0 { p.scheme } else { None };
        let near_own = if near.flags & 2 == 0 || std::ptr::eq(near, main) { near.scheme } else { None };
        let scheme = own.or(near_own).or(main.scheme).or(p.scheme).unwrap_or(office);
        let foot = p.foot.clone().unwrap_or_else(|| show.foot.clone());
        let number = i + first as usize;
        for s in &mut p.shapes {
            inherit(s, &near.shapes, &show.usual);
        }
        let body = |s: &Shape| {
            // the text of the outline, or its own
            let refer = escher::records(&s.text).find(|r| r.kind == 0x0F9E).map(|r| u32_at(r.body, 0) as usize);
            let t = match refer {
                Some(i) => p.texts.get(i).cloned(),
                None => texts(&s.text).into_iter().next(),
            };
            let Some(mut t) = t else { return String::new() };
            // the ruler and the marks stand with the shape
            if refer.is_some() {
                for own in texts(&s.text) {
                    if !own.ruler.is_empty() {
                        t.ruler = own.ruler;
                    }
                }
            }
            if t.text.is_empty() {
                return String::new();
            }
            format!("<p:txBody>{}{}</p:txBody>", escher::body_pr(s, true), show.text(&t, main, &scheme, s, number, &foot))
        };
        let how = How {
            color: &|v| Show::ink(&scheme, v),
            blip: &|n| show.blips.get(n as usize - 1).is_some_and(Option::is_some).then(|| format!("p{n}")),
            text: &body,
            fill: true,
        };
        let mut x = String::from("<p:spTree>");
        if p.flags & 1 != 0 {
            for s in &near.shapes {
                // places for the title and the text are only patterns; the date, the number and the footer are shown if asked for
                let shown = match role(s) {
                    Some(7) => foot.flags & 1 != 0,
                    Some(8) => foot.flags & 8 != 0,
                    Some(9) => foot.flags & 0x20 != 0,
                    Some(1..=6 | 10..=12) => false,
                    _ => true,
                };
                if shown {
                    let mut s = s.clone();
                    inherit(&mut s, &main.shapes, &show.usual);
                    x += &escher::xml(&s, anchor(&s.anchor), &how);
                }
            }
        }
        for s in &p.shapes {
            x += &escher::xml(s, anchor(&s.anchor), &how);
        }
        x += "</p:spTree>";
        let back = if p.flags & 4 == 0 { p.back.as_ref() } else { None }.or(if near.flags & 4 == 0 || std::ptr::eq(near, main) { near.back.as_ref() } else { None }).or(main.back.as_ref());
        let back = back.map(|b| escher::fill(b, &how)).filter(|f| f != "<a:noFill/>" && !f.is_empty()).unwrap_or_else(|| format!("<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", hex(scheme[0])));
        let part = format!("ppt/slides/slide{}.xml", i + 1);
        pack.add(&part, format!("<p:sld show=\"{}\">{}</p:sld>", !p.hidden as u8, tree(&format!("<p:bg><p:bgPr>{back}</p:bgPr></p:bg>{x}"))).as_bytes());
        let mut own = vec![("l".to_owned(), "slideLayout", "../slideLayouts/slideLayout1.xml".to_owned())];
        own.extend(pics.iter().cloned());
        pack.rels(&part, &own);
        let _ = write!(list, "<p:sldId id=\"{}\" r:id=\"s{i}\"/>", 256 + i);
        rels.push((format!("s{i}"), "slide", format!("slides/slide{}.xml", i + 1)));
    }
    let x = format!("<p:presentation firstSlideNum=\"{first}\"><p:sldMasterIdLst><p:sldMasterId r:id=\"m\"/></p:sldMasterIdLst><p:sldIdLst>{list}</p:sldIdLst><p:sldSz cx=\"{:.0}\" cy=\"{:.0}\"/></p:presentation>", w as f64 * UNIT, h as f64 * UNIT);
    pack.add("ppt/presentation.xml", x.as_bytes());
    pack.rels("ppt/presentation.xml", &rels);
    Ok(pack.finish("ppt/presentation.xml"))
}
