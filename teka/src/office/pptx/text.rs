//! Text: DirectWrite breaks the lines and picks the letters, the places of the lines are counted here, because
//! PowerPoint has rules of its own for them (measured on version 16: a line is 1.2 of the size for every font).

use super::color::Rgba;
use super::gfx::{Canvas, Fill, Line};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::{implement, w, Interface, Result, BOOL, HSTRING, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{IUnknown, Ref};

#[derive(Clone, Debug)]
pub struct Font {
    family: HSTRING,
    weight: i32,
    stretch: DWRITE_FONT_STRETCH,
    symbol: bool,
    /// Has letters of these scripts: Cyrillic, Greek.
    has: [bool; 2],
    /// Stands for a font that is not installed.
    lent: bool,
    /// Parts of the size above and below the base line, 1.2 together.
    asc: f64,
    desc: f64,
}

pub struct Fonts {
    dw: IDWriteFactory3,
    set: IDWriteFontSet,
    all: IDWriteFontCollection,
    known: RefCell<HashMap<(String, u8), Rc<Font>>>,
    pub params: Option<IDWriteRenderingParams>,
}

/// What to take when a font is not installed: near in width and character.
const INSTEAD: &[(&str, &[&str])] = &[
    ("aptos", &["Aptos", "Calibri", "Segoe UI"]),
    ("calibri", &["Calibri", "Carlito", "Segoe UI"]),
    ("helvetica", &["Arial"]),
    ("arial", &["Arial"]),
    ("liberation sans", &["Arial"]),
    ("liberation serif", &["Times New Roman"]),
    ("inter", &["Segoe UI"]),
    ("roboto condensed", &["Arial Narrow", "Bahnschrift SemiCondensed", "Arial"]),
    ("roboto slab", &["Rockwell", "Cambria", "Georgia"]),
    ("roboto", &["Arial"]),
    ("open sans", &["Segoe UI"]),
    ("noto serif", &["Cambria", "Georgia"]),
    ("noto sans", &["Segoe UI"]),
    ("source sans", &["Segoe UI"]),
    ("lato", &["Segoe UI"]),
    ("montserrat", &["Verdana"]),
    ("poppins", &["Century Gothic", "Verdana"]),
    ("raleway", &["Century Gothic", "Segoe UI"]),
    ("gill sans", &["Calibri", "Segoe UI"]),
    ("tw cen", &["Century Gothic", "Calibri"]),
    ("franklin gothic", &["Franklin Gothic Medium", "Arial"]),
    ("futura", &["Century Gothic", "Segoe UI"]),
    ("avenir", &["Segoe UI"]),
    ("oswald", &["Impact", "Arial Narrow"]),
    ("bebas", &["Impact"]),
    ("garamond", &["Garamond", "Palatino Linotype", "Times New Roman"]),
    ("playfair", &["Georgia"]),
    ("merriweather", &["Georgia"]),
    ("lora", &["Georgia"]),
    ("baskerville", &["Georgia"]),
    ("rockwell", &["Rockwell", "Cambria"]),
    ("century schoolbook", &["Century", "Georgia"]),
    ("bookman", &["Georgia"]),
    ("cambria", &["Cambria", "Georgia"]),
    ("courier", &["Courier New"]),
    ("menlo", &["Consolas"]),
    ("fira code", &["Consolas"]),
    ("jetbrains", &["Consolas"]),
    ("symbol", &["Symbol", "Segoe UI Symbol"]),
    ("wingdings", &["Wingdings"]),
];

impl Fonts {
    /// The factory is shared by the whole process and does not need COM; the list of fonts is built once per thread.
    pub fn get() -> Result<Rc<Fonts>> {
        thread_local!(static FONTS: RefCell<Option<Rc<Fonts>>> = const { RefCell::new(None) });
        FONTS.with(|f| {
            if let Some(f) = &*f.borrow() {
                return Ok(f.clone());
            }
            let new = Rc::new(Fonts::new()?);
            *f.borrow_mut() = Some(new.clone());
            Ok(new)
        })
    }

    fn new() -> Result<Fonts> {
        unsafe {
            let dw: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let system = dw.GetSystemFontSet()?;
            let mut set = system.clone();
            if let Some(s) = office_fonts(&dw, &system) {
                set = s;
            }
            let all: IDWriteFontCollection = dw.CreateFontCollectionFromFontSet(&set)?.cast()?;
            // letters as in a picture, not as on a screen: no snapping to pixels
            let params = dw.CreateRenderingParams().ok().and_then(|p| {
                let p = IDWriteFactory::CreateCustomRenderingParams(&dw, 2.2, 0.0, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC).ok().or(Some(p));
                p
            });
            Ok(Fonts { dw, set, all, known: RefCell::new(HashMap::new()), params })
        }
    }

    /// `pitch` — the family of the font from the file (1 roman, 2 swiss, 3 modern…).
    pub fn font(&self, name: &str, pitch: u8) -> Rc<Font> {
        let name = name.trim().trim_start_matches('@');
        let key = (name.to_lowercase(), pitch);
        if let Some(f) = self.known.borrow().get(&key) {
            return f.clone();
        }
        let f = self
            .find(name)
            .or_else(|| {
                let l = &key.0;
                INSTEAD.iter().find(|i| l.starts_with(i.0)).and_then(|i| i.1.iter().find_map(|n| self.find(n))).map(strange)
            })
            .or_else(|| {
                self.find(match pitch {
                    1 => "Times New Roman",
                    3 => "Courier New",
                    _ => "Arial",
                })
                .map(strange)
            })
            .or_else(|| self.find("Segoe UI"))
            .unwrap_or(Font { family: "Segoe UI".into(), weight: 400, stretch: DWRITE_FONT_STRETCH_NORMAL, symbol: false, has: [true; 2], lent: false, asc: 0.95, desc: 0.25 });
        let f = Rc::new(f);
        let mut k = self.known.borrow_mut();
        if k.len() < 2000 {
            k.insert(key, f.clone());
        }
        f
    }

    fn find(&self, name: &str) -> Option<Font> {
        if name.is_empty() || name.len() > 200 {
            return None;
        }
        let wide = HSTRING::from(name);
        unsafe {
            let (mut i, mut yes) = (0, BOOL(0));
            self.all.FindFamilyName(&wide, &mut i, &mut yes).ok()?;
            if yes.as_bool() {
                let f = self.all.GetFontFamily(i).ok()?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok()?;
                let face = f.CreateFontFace().ok()?;
                let (asc, desc) = metrics(&face);
                return Some(Font { lent: false, has: scripts_of(&face), family: wide, weight: 400, stretch: DWRITE_FONT_STRETCH_NORMAL, symbol: f.IsSymbolFont().as_bool(), asc, desc });
            }
            // “Calibri Light”, “Segoe UI Semibold”: here they are weights of a family, in the files — names
            let p = DWRITE_FONT_PROPERTY { propertyId: DWRITE_FONT_PROPERTY_ID_WIN32_FAMILY_NAME, propertyValue: PCWSTR(wide.as_ptr()), localeName: w!("") };
            let s = self.set.GetMatchingFonts2(&[p]).ok()?;
            for i in 0..s.GetFontCount().min(16) {
                let face = s.GetFontFaceReference(i).ok()?.CreateFontFace().ok()?;
                if face.GetStyle() != DWRITE_FONT_STYLE_NORMAL {
                    continue;
                }
                let n = face.GetFamilyNames().ok()?;
                let (mut at, mut yes) = (0, BOOL(0));
                let _ = n.FindLocaleName(w!("en-us"), &mut at, &mut yes);
                let mut buf = vec![0u16; n.GetStringLength(at).ok()? as usize + 1];
                n.GetString(at, &mut buf).ok()?;
                buf.pop();
                let f: IDWriteFontFace = face.cast().ok()?;
                let (asc, desc) = metrics(&f);
                return Some(Font { lent: false, has: scripts_of(&f), family: HSTRING::from_wide(&buf), weight: face.GetWeight().0, stretch: face.GetStretch(), symbol: face.IsSymbolFont().as_bool(), asc, desc });
            }
        }
        None
    }
}

/// In place of a font that is not here only Latin letters are taken: for the others PowerPoint goes to Calibri.
fn strange(f: Font) -> Font {
    Font { has: [false; 2], lent: true, ..f }
}

/// Fonts that Office has downloaded for itself (Aptos is the usual one since 2023). They are not in the list of
/// Windows; without Office there is simply no such folder.
fn office_fonts(dw: &IDWriteFactory3, system: &IDWriteFontSet) -> Option<IDWriteFontSet> {
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\FontCache\4\CloudFonts");
    let mut files = Vec::new();
    for d in std::fs::read_dir(dir).ok()?.flatten().take(500) {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten().take(50) {
            if f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")) {
                files.push(f.path());
            }
        }
    }
    if files.is_empty() {
        return None;
    }
    unsafe {
        let f5: IDWriteFactory5 = dw.cast().ok()?;
        let b = f5.CreateFontSetBuilder().ok()?;
        for f in files {
            if let Ok(r) = dw.CreateFontFileReference(&HSTRING::from(f.as_os_str()), None) {
                let _ = b.AddFontFile(&r);
            }
        }
        b.AddFontSet(system).ok()?;
        b.CreateFontSet().ok()
    }
}

fn scripts_of(f: &IDWriteFontFace) -> [bool; 2] {
    let c = ['\u{438}', '\u{3B1}'].map(u32::from);
    let mut g = [0u16; 2];
    unsafe {
        let _ = f.GetGlyphIndices(c.as_ptr(), 2, g.as_mut_ptr());
    }
    let mut has = g.map(|g| g != 0);
    os2(f, |b| has[0] &= cyrillic(b));
    has
}

/// The table of Windows in the font.
fn os2(face: &IDWriteFontFace, mut read: impl FnMut(&[u8])) {
    unsafe {
        let (mut data, mut size, mut cx, mut yes) = (std::ptr::null_mut::<c_void>(), 0u32, std::ptr::null_mut::<c_void>(), BOOL(0));
        if face.TryGetFontTable(u32::from_le_bytes(*b"OS/2"), &mut data, &mut size, &mut cx, &mut yes).is_ok() && yes.as_bool() {
            if !data.is_null() {
                read(std::slice::from_raw_parts(data.cast::<u8>(), size as usize));
            }
            face.ReleaseFontTable(cx);
        }
    }
}

/// Whether the font calls itself Cyrillic (the bit of code page 1251): only then PowerPoint takes its letters.
fn cyrillic(b: &[u8]) -> bool {
    match b.get(78..82) {
        Some(p) => {
            let pages = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
            pages == 0 || pages & 4 != 0
        }
        None => true,
    }
}

/// The metrics of Windows from the font (`usWinAscent`, `usWinDescent`), brought to 1.2 together.
fn metrics(face: &IDWriteFontFace) -> (f64, f64) {
    let mut r = None;
    os2(face, |b| {
        if b.len() >= 78 {
            r = Some((f64::from(u16::from_be_bytes([b[74], b[75]])), f64::from(u16::from_be_bytes([b[76], b[77]]))));
        }
    });
    unsafe {
        let (a, d) = r.filter(|r| r.0 > 0.0).unwrap_or_else(|| {
            let mut m = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut m);
            (f64::from(m.ascent.max(1)), f64::from(m.descent))
        });
        (1.2 * a / (a + d), 1.2 * d / (a + d))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Space {
    Pct(f64),
    Pt(f64),
}

#[derive(Clone, Debug)]
pub struct Run {
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    /// 0 none, 1 single, 2 double, 3 heavy.
    pub under: u8,
    pub strike: u8,
    pub fill: Fill,
    pub line: Option<Line>,
    pub latin: String,
    pub ea: String,
    pub cs: String,
    pub sym: String,
    pub pitch: u8,
    /// 1 small, 2 all.
    pub caps: u8,
    pub spacing: f64,
    /// Raised (or lowered) by this part of the size.
    pub shift: f64,
    /// Pairs of letters are brought together from this size on.
    pub kern: Option<f64>,
    pub mark: Option<Rgba>,
    pub fx: Option<Rc<super::gfx::Effects>>,
}

impl Default for Run {
    fn default() -> Self {
        Run {
            size: 18.0,
            bold: false,
            italic: false,
            under: 0,
            strike: 0,
            fill: Fill::Solid(Rgba::BLACK),
            line: None,
            latin: String::new(),
            ea: String::new(),
            cs: String::new(),
            sym: String::new(),
            pitch: 0,
            caps: 0,
            spacing: 0.0,
            shift: 0.0,
            kern: None,
            mark: None,
            fx: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Bullet {
    None,
    /// The text of the mark (a number is ready made).
    Text(String),
    Picture(Fill),
}

#[derive(Clone, Debug)]
pub struct ParaProps {
    pub align: Align,
    pub left: f64,
    pub right: f64,
    pub indent: f64,
    pub line: Space,
    pub before: Space,
    pub after: Space,
    pub bullet: Bullet,
    pub bullet_font: Option<String>,
    pub bullet_color: Option<Rgba>,
    pub bullet_size: Space,
    /// The place and how the text stands at it.
    pub tabs: Vec<(f64, Align)>,
    pub tab: f64,
    pub rtl: bool,
}

impl Default for ParaProps {
    fn default() -> Self {
        ParaProps {
            align: Align::Left,
            left: 0.0,
            right: 0.0,
            indent: 0.0,
            line: Space::Pct(1.0),
            before: Space::Pt(0.0),
            after: Space::Pt(0.0),
            bullet: Bullet::None,
            bullet_font: None,
            bullet_color: None,
            bullet_size: Space::Pct(1.0),
            tabs: Vec::new(),
            tab: 72.0,
            rtl: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Para {
    pub props: ParaProps,
    /// “\n” inside is a line break.
    pub runs: Vec<(String, Rc<Run>)>,
    /// The size of an empty line.
    pub end: Rc<Run>,
}

struct Glyphs {
    face: IDWriteFontFace,
    em: f32,
    ids: Vec<u16>,
    adv: Vec<f32>,
    off: Vec<DWRITE_GLYPH_OFFSET>,
    rtl: bool,
    x: f64,
    props: Rc<Run>,
}

impl Glyphs {
    fn width(&self) -> f64 {
        self.adv.iter().map(|a| f64::from(*a)).sum()
    }
}

pub struct Row {
    glyphs: Vec<Glyphs>,
    picture: Option<([f64; 4], Fill)>,
    /// The start of the paragraph's box, the top, the height and the base line from the top.
    x: f64,
    pub y: f64,
    pub h: f64,
    base: f64,
    asc: f64,
    desc: f64,
    width: f64,
}

impl Row {
    pub fn shift(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        if let Some((r, _)) = &mut self.picture {
            *r = [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy];
        }
    }
}

#[derive(Default)]
pub struct Block {
    pub rows: Vec<Row>,
    pub height: f64,
    pub width: f64,
}

impl Block {
    /// The longest line itself, wherever it stands.
    pub fn widest(&self) -> f64 {
        self.rows.iter().map(|r| r.width).fold(0.0, f64::max)
    }
}

/// A line as DirectWrite gives it.
#[derive(Default)]
struct Raw {
    len: u32,
    width: f64,
    glyphs: Vec<Glyphs>,
}

#[derive(Clone, Copy)]
pub struct Fit {
    pub wrap: bool,
    /// “Shrink text on overflow”, as it was counted by the program that wrote the file.
    pub scale: f64,
    pub reduce: f64,
}

const MAX_TEXT: usize = 400_000;

impl Fonts {
    pub fn layout(&self, paras: &[Para], width: f64, fit: Fit) -> Block {
        let mut out = Block::default();
        let mut y = 0.0;
        let mut gap = 0.0;
        let mut total = 0;
        for (n, p) in paras.iter().enumerate() {
            let pp = &p.props;
            let first = p.runs.first().map_or(&p.end, |r| &r.1);
            let space = |s: Space| match s {
                Space::Pct(k) => k * 1.2 * first.size * fit.scale,
                Space::Pt(v) => v,
            };
            if n > 0 {
                y += gap + space(pp.before);
            }
            gap = space(pp.after);
            total += p.runs.iter().map(|r| r.0.len()).sum::<usize>();
            if total > MAX_TEXT {
                break;
            }
            let (rows, end) = self.para(p, width, fit, y);
            y = end;
            out.rows.extend(rows);
        }
        // the last line has its whole tail even when the lines are set closer
        out.height = out.rows.last().map_or(0.0, |r| r.y + (r.base + r.desc).max(0.0));
        out.width = out.rows.iter().map(|r| r.x + r.width).fold(0.0, f64::max);
        out
    }

    fn para(&self, p: &Para, width: f64, fit: Fit, top: f64) -> (Vec<Row>, f64) {
        let pp = &p.props;
        let scaled = |r: &Rc<Run>| {
            if fit.scale == 1.0 {
                r.clone()
            } else {
                Rc::new(Run { size: (r.size * fit.scale).round().max(1.0), ..(**r).clone() })
            }
        };
        let mut text: Vec<u16> = Vec::new();
        let mut spans: Vec<(u32, u32, Rc<Run>)> = Vec::new();
        for (s, r) in &p.runs {
            let r = scaled(r);
            let mut add = |s: &str, r: &Rc<Run>| {
                let a = text.len() as u32;
                self.wide(s, r, &mut text);
                if text.len() as u32 > a {
                    spans.push((a, text.len() as u32 - a, r.clone()));
                }
            };
            match r.caps {
                2 => add(&s.to_uppercase(), &r),
                1 => {
                    // small capitals: lower case letters become capitals of 80 %
                    let small = Rc::new(Run { size: r.size * 0.8, ..(*r).clone() });
                    let mut part = String::new();
                    let mut low = false;
                    for c in s.chars() {
                        if c.is_lowercase() != low && !part.is_empty() {
                            add(&part.to_uppercase(), if low { &small } else { &r });
                            part.clear();
                        }
                        low = c.is_lowercase();
                        part.push(c);
                    }
                    add(&part.to_uppercase(), if low { &small } else { &r });
                }
                _ => add(s, &r),
            }
        }
        let end = scaled(&p.end);
        let first = spans.first().map_or(&end, |s| &s.2).clone();
        let start = pp.left + pp.indent;
        // the mark
        let mut mark: Option<(Vec<Glyphs>, f64)> = None;
        let mut picture = None;
        if !text.is_empty() {
            let size = match pp.bullet_size {
                Space::Pct(k) => first.size * k,
                Space::Pt(v) => v * fit.scale,
            }
            .clamp(1.0, 4000.0);
            match &pp.bullet {
                Bullet::Text(t) => {
                    let mut r = Run { size, under: 0, strike: 0, shift: 0.0, line: None, mark: None, caps: 0, spacing: 0.0, ..(*first).clone() };
                    if let Some(f) = &pp.bullet_font {
                        r.latin = f.clone();
                        r.sym = f.clone();
                    }
                    if let Some(c) = pp.bullet_color {
                        r.fill = Fill::Solid(c);
                    }
                    let r = Rc::new(r);
                    let mut w16 = Vec::new();
                    self.wide(t, &r, &mut w16);
                    let len = w16.len() as u32;
                    let raw = self.shape(&w16, &[(0, len, r)], 1e6, pp, false, 0.0);
                    mark = raw.into_iter().next().map(|l| (l.glyphs, l.width));
                }
                Bullet::Picture(f) => picture = Some((size * 0.9, f.clone())),
                Bullet::None => {}
            }
        }
        let mark_w = mark.as_ref().map(|m| m.1).or(picture.as_ref().map(|p| p.0));
        // where the first line begins
        let head = match mark_w {
            // a mark wider than its place pushes the text on
            Some(w) if start + w > pp.left + 0.01 => start + w,
            Some(_) => pp.left,
            None => start,
        };
        let room = |x: f64| (width - pp.right - x).max(1.0);
        let mut lines: Vec<(Raw, f64)> = Vec::new();
        if text.is_empty() {
            lines.push((Raw::default(), if mark_w.is_some() { pp.left } else { start }));
        } else if (head - pp.left).abs() < 0.01 {
            lines.extend(self.shape(&text, &spans, room(pp.left), pp, fit.wrap, pp.left).into_iter().map(|l| (l, pp.left)));
        } else {
            let mut one = self.shape(&text, &spans, room(head), pp, fit.wrap, head);
            if one.len() > 1 {
                one.truncate(1);
                let cut = one[0].len.max(1);
                let rest: Vec<_> = spans.iter().filter(|s| s.0 + s.1 > cut).map(|s| (s.0.max(cut) - cut, s.0 + s.1 - s.0.max(cut), s.2.clone())).collect();
                let more = self.shape(&text[(cut as usize).min(text.len())..], &rest, room(pp.left), pp, fit.wrap, pp.left);
                lines.extend(one.into_iter().map(|l| (l, head)));
                lines.extend(more.into_iter().map(|l| (l, pp.left)));
            } else {
                lines.extend(one.into_iter().map(|l| (l, head)));
            }
        }
        let mut rows = Vec::with_capacity(lines.len());
        let mut y = top;
        let count = lines.len();
        for (i, (raw, x0)) in lines.into_iter().enumerate() {
            let (mut asc, mut desc) = (0.0f64, 0.0f64);
            let mut feel = |r: &Run| {
                let f = self.font(&r.latin, r.pitch);
                asc = asc.max(f.asc * r.size);
                desc = desc.max(f.desc * r.size);
            };
            raw.glyphs.iter().for_each(|g| feel(&g.props));
            if raw.glyphs.is_empty() {
                feel(if text.is_empty() || i + 1 == count { &end } else { &first });
            }
            let natural = asc + desc;
            let (h, base) = match pp.line {
                Space::Pct(k) => {
                    let k = (k - fit.reduce).clamp(0.05, 50.0);
                    let h = natural * k;
                    if (k - 1.0).abs() < 1e-3 {
                        (h, asc)
                    } else if k < 1.0 {
                        (h, (0.75 * h).max(h - desc))
                    } else {
                        (h, (0.75 * h).max(asc))
                    }
                }
                Space::Pt(v) => (v, 0.75 * v),
            };
            let (l, r) = if pp.rtl { (pp.right, x0) } else { (x0, pp.right) };
            let free = width - l - r - raw.width;
            let x = l + match pp.align {
                Align::Center => free / 2.0,
                Align::Right => free,
                Align::Justify if pp.rtl => free.max(0.0),
                _ => 0.0,
            };
            let mut row = Row { glyphs: raw.glyphs, picture: None, x, y, h, base, asc, desc, width: raw.width };
            if i == 0 {
                // the mark keeps its distance to the text however the line is aligned
                let back = head - start;
                let mx = |w: f64| if pp.rtl { raw.width + back - w } else { -back };
                if let Some((g, w)) = mark.take() {
                    for mut g in g {
                        g.x += mx(w);
                        row.glyphs.push(g);
                    }
                }
                if let Some((w, f)) = picture.take() {
                    let left = x + mx(w);
                    row.picture = Some(([left, y + base - w * 0.85, left + w, y + base + w * 0.15], f));
                }
            }
            rows.push(row);
            y += h;
        }
        (rows, y)
    }

    /// UTF-16, with the letters of symbol fonts where these fonts keep them.
    fn wide(&self, s: &str, r: &Run, out: &mut Vec<u16>) {
        let symbol = self.font(&r.latin, r.pitch).symbol;
        for c in s.chars() {
            if symbol && (' '..='\u{FF}').contains(&c) {
                out.push(0xF000 + c as u16);
            } else {
                out.extend(c.encode_utf16(&mut [0; 2]).iter());
            }
        }
    }

    /// `origin` — where the line starts in the text box: tab stops are counted from the box.
    fn shape(&self, text: &[u16], spans: &[(u32, u32, Rc<Run>)], width: f64, pp: &ParaProps, wrap: bool, origin: f64) -> Vec<Raw> {
        self.try_shape(text, spans, width, pp, wrap, origin).unwrap_or_default()
    }

    fn try_shape(&self, text: &[u16], spans: &[(u32, u32, Rc<Run>)], width: f64, pp: &ParaProps, wrap: bool, origin: f64) -> Result<Vec<Raw>> {
        if text.is_empty() {
            return Ok(vec![Raw::default()]);
        }
        unsafe {
            // a tab stays a tab even with an object on it: another character carries the box
            let boxes: Vec<u16> = text.iter().map(|c| if *c == 9 { 0xFFFC } else { *c }).collect();
            let base = self.font("Segoe UI", 0);
            let fmt = self.dw.CreateTextFormat(&base.family, &self.all, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 18.0, w!("en-us"))?;
            fmt.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            if pp.rtl {
                fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
            }
            if pp.align == Align::Justify && wrap {
                fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_JUSTIFIED)?;
            }
            let l: IDWriteTextLayout1 = self.dw.CreateTextLayout(&boxes, &fmt, width as f32, 1e6)?.cast()?;
            for (start, len, r) in spans {
                let range = DWRITE_TEXT_RANGE { startPosition: *start, length: *len };
                let f = self.font(&r.latin, r.pitch);
                l.SetFontFamilyName(&f.family, range)?;
                l.SetFontWeight(DWRITE_FONT_WEIGHT(if r.bold { f.weight.max(700) } else { f.weight }), range)?;
                l.SetFontStretch(f.stretch, range)?;
                if r.italic {
                    l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                }
                let k = if r.shift != 0.0 { 2.0 / 3.0 } else { 1.0 };
                l.SetFontSize((r.size * k).clamp(0.5, 4000.0) as f32, range)?;
                if r.spacing != 0.0 {
                    l.SetCharacterSpacing(0.0, r.spacing as f32, 0.0, range)?;
                }
                let t = self.dw.CreateTypography()?;
                let kern = r.kern.is_some_and(|k| k > 0.0 && r.size >= k);
                for (tag, on) in [(DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES, false), (DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_LIGATURES, false), (DWRITE_FONT_FEATURE_TAG_KERNING, kern)] {
                    t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: tag, parameter: u32::from(on) })?;
                }
                l.SetTypography(&t, range)?;
                // an effect of its own keeps neighbours with other colours apart
                l.SetDrawingEffect(&t, range)?;
                self.scripts(&l, text, *start, *len, r)?;
            }
            self.tabs(&l, text, pp, origin)?;
            let mut n = 0;
            let _ = l.GetLineMetrics(None, &mut n);
            let mut m = vec![DWRITE_LINE_METRICS::default(); n as usize];
            l.GetLineMetrics(Some(&mut m), &mut n)?;
            let hits = Hits(RefCell::new(Vec::new()));
            let render: IDWriteTextRenderer = Collector.into();
            l.Draw(Some((&raw const hits).cast()), &render, 0.0, 0.0)?;
            let mut out: Vec<Raw> = Vec::with_capacity(m.len());
            let mut ends = Vec::with_capacity(m.len());
            let mut at = 0;
            for l in &m {
                at += l.length;
                ends.push(at);
                out.push(Raw { len: l.length, ..Raw::default() });
            }
            for (mut g, pos) in hits.0.into_inner() {
                let i = ends.partition_point(|e| *e <= pos).min(out.len() - 1);
                let j = spans.partition_point(|s| s.0 + s.1 <= pos).min(spans.len() - 1);
                g.props = spans[j].2.clone();
                out[i].glyphs.push(g);
            }
            // the width without the spaces at the end of a line
            at = 0;
            for (i, m) in m.iter().enumerate() {
                let vis = m.length.saturating_sub(m.trailingWhitespaceLength);
                if vis > 0 {
                    let (left, right) = extent(&l, at, vis)?;
                    out[i].width = if pp.rtl { right - left } else { right };
                    // everything is counted from the left edge of the line
                    if pp.rtl {
                        out[i].glyphs.iter_mut().for_each(|g| g.x -= left);
                    }
                }
                at += m.length;
            }
            Ok(out)
        }
    }

    /// Letters of East Asia and of the complex scripts have fonts of their own in a run.
    unsafe fn scripts(&self, l: &IDWriteTextLayout1, text: &[u16], start: u32, len: u32, r: &Run) -> Result<()> {
        let font = self.font(&r.latin, r.pitch);
        if r.ea.is_empty() && r.cs.is_empty() && r.sym.is_empty() && font.has == [true; 2] {
            return Ok(());
        }
        let kind = |c: u16| match c {
            0x2E80..=0x9FFF | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0xD840..=0xD87F => 1,
            0x0590..=0x08FF | 0x0900..=0x0FFF | 0x1780..=0x17FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC => 2,
            0xF000..=0xF0FF => 3,
            0x0400..=0x052F => 4,
            0x0370..=0x03FF => 5,
            _ => 0,
        };
        let end = (start + len) as usize;
        let mut i = start as usize;
        while i < end {
            let k = kind(text[i]);
            let from = i;
            // spaces, signs and digits belong to the Cyrillic word before them
            let plain = |c: u16| c < 0xC0 && !char::from_u32(u32::from(c)).is_some_and(char::is_alphabetic) || (0x2010..0x2040).contains(&c);
            while i < end && (kind(text[i]) == k || (k == 4 && (text[i] == 32 || (!font.lent && plain(text[i]) && text[i] != 9)))) {
                i += 1;
            }
            let name = match k {
                1 => &r.ea[..],
                2 => &r.cs,
                3 if !font.symbol => &r.sym,
                // what PowerPoint takes for the letters its fonts do not have
                4 if !font.has[0] && !font.symbol => "Calibri",
                5 if !font.has[1] && !font.symbol => "Calibri",
                _ => continue,
            };
            // a missing font here is better replaced by Windows, which knows the script
            if let Some(f) = Some(name).filter(|n| !n.is_empty()).and_then(|n| self.find(n)) {
                l.SetFontFamilyName(&f.family, DWRITE_TEXT_RANGE { startPosition: from as u32, length: (i - from) as u32 })?;
            }
        }
        Ok(())
    }

    /// Each tab becomes an empty box as wide as it takes to come to its stop.
    unsafe fn tabs(&self, l: &IDWriteTextLayout1, text: &[u16], pp: &ParaProps, origin: f64) -> Result<()> {
        let all: Vec<usize> = text.iter().enumerate().filter(|t| *t.1 == 9).map(|t| t.0).take(80).collect();
        if all.is_empty() {
            return Ok(());
        }
        let gaps: Vec<Gap> = all.iter().map(|_| Gap(std::sync::Arc::new(AtomicU32::new(0)))).collect();
        let put = |i: usize| -> Result<()> {
            let o: IDWriteInlineObject = gaps[i].clone().into();
            l.SetInlineObject(&o, DWRITE_TEXT_RANGE { startPosition: all[i] as u32, length: 1 })
        };
        (0..all.len()).try_for_each(put)?;
        let step = if pp.tab > 1.0 { pp.tab } else { 72.0 };
        for (i, t) in all.iter().enumerate() {
            let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
            l.HitTestTextPosition(*t as u32, false, &mut x, &mut y, &mut m)?;
            let at = f64::from(x) + origin;
            let own = pp.tabs.iter().find(|s| s.0 > at + 0.1).copied();
            // the edge of a hanging paragraph is a stop too
            let hang = (at < pp.left - 0.1).then_some((pp.left, Align::Left));
            let stop = match (own, hang) {
                (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            let (stop, how) = stop.unwrap_or((((at / step + 1e-3).floor() + 1.0) * step, Align::Left));
            let mut w = stop - at;
            if matches!(how, Align::Center | Align::Right) {
                let end = text[t + 1..].iter().position(|c| *c == 9 || *c == 10).map_or(text.len(), |p| p + t + 1);
                if end > t + 1 {
                    let (a, b) = extent(l, *t as u32 + 1, (end - t - 1) as u32)?;
                    w -= if how == Align::Center { (b - a) / 2.0 } else { b - a };
                }
            }
            gaps[i].0.store((w.clamp(0.0, 10_000.0) as f32).to_bits(), Ordering::Relaxed);
            put(i)?;
        }
        Ok(())
    }

    /// Letters, their lines and marks. `at` — the corner of the text box.
    pub fn draw(&self, c: &Canvas, b: &Block, at: [f64; 2], turn: f64) {
        if let Some(p) = &self.params {
            c.text_params(p);
        }
        for r in &b.rows {
            let (x, y) = (at[0] + r.x, at[1] + r.y + r.base);
            let area = [x, y - r.asc, x + r.width.max(1.0), y + r.desc.max(0.1)];
            if let Some((p, f)) = &r.picture {
                let q = [p[0] + at[0], p[1] + at[1], p[2] + at[0], p[3] + at[1]];
                if let Some(b) = c.brush(f, q, 0.0) {
                    c.rect_brush(q, &b);
                }
            }
            for g in &r.glyphs {
                if let Some(m) = g.props.mark {
                    let w = g.width();
                    let l = x + if g.rtl { g.x - w } else { g.x };
                    c.fill_rect([l, y - r.asc, l + w, y + r.desc], m);
                }
            }
            for g in &r.glyphs {
                let p = &g.props;
                let y = y - p.shift * p.size;
                let gx = x + g.x;
                if let Some(b) = c.brush(&p.fill, area, turn) {
                    c.glyphs(&g.face, g.em, &g.ids, &g.adv, &g.off, g.rtl, gx, y, &b);
                    if p.under > 0 || p.strike > 0 {
                        self.lines(c, g, gx, y, &b);
                    }
                }
                if let Some(l) = p.line.as_ref().filter(|l| !l.is_none()) {
                    if let Some(b) = c.brush(&l.fill, area, turn) {
                        c.glyph_lines(&g.face, g.em, &g.ids, &g.adv, g.rtl, [gx, y], &b, l.w);
                    }
                }
            }
        }
    }

    fn lines(&self, c: &Canvas, g: &Glyphs, x: f64, y: f64, b: &windows::Win32::Graphics::Direct2D::ID2D1Brush) {
        let mut m = DWRITE_FONT_METRICS::default();
        unsafe { g.face.GetMetrics(&mut m) };
        let k = f64::from(g.em) / f64::from(m.designUnitsPerEm.max(1));
        let w = g.width();
        let l = if g.rtl { x - w } else { x };
        let bar = |pos: f64, t: f64| c.rect_brush([l, y - pos, l + w, y - pos + t], b);
        let (up, ut) = (f64::from(m.underlinePosition) * k, (f64::from(m.underlineThickness) * k).max(0.4));
        match g.props.under {
            0 => {}
            2 => {
                bar(up + ut * 0.5, ut * 0.7);
                bar(up - ut * 1.2, ut * 0.7);
            }
            3 => bar(up, ut * 2.0),
            _ => bar(up, ut),
        }
        let (sp, st) = (f64::from(m.strikethroughPosition) * k, (f64::from(m.strikethroughThickness) * k).max(0.4));
        match g.props.strike {
            0 => {}
            2 => {
                bar(sp + st, st * 0.8);
                bar(sp - st, st * 0.8);
            }
            _ => bar(sp, st),
        }
    }
}

/// The left and the right edge of a part of the text.
unsafe fn extent(l: &IDWriteTextLayout1, at: u32, len: u32) -> Result<(f64, f64)> {
    let mut n = 0;
    let mut hits = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
    if l.HitTestTextRange(at, len, 0.0, 0.0, Some(&mut hits), &mut n).is_err() {
        hits.resize(n as usize, Default::default());
        l.HitTestTextRange(at, len, 0.0, 0.0, Some(&mut hits), &mut n)?;
    }
    hits.truncate(n as usize);
    let left = hits.iter().map(|h| f64::from(h.left)).fold(f64::MAX, f64::min);
    let right = hits.iter().map(|h| f64::from(h.left + h.width)).fold(0.0, f64::max);
    Ok((if hits.is_empty() { 0.0 } else { left }, right))
}

/// What `Collector` gathers: letters with the place in the text where they begin.
struct Hits(RefCell<Vec<(Glyphs, u32)>>);

#[implement(IDWriteTextRenderer)]
struct Collector;

impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(true.into())
    }

    fn GetCurrentTransform(&self, _: *const c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        if !m.is_null() {
            unsafe { *m = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } };
        }
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(&self, cx: *const c_void, x: f32, _: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, what: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: Ref<IUnknown>) -> Result<()> {
        // both pointers are given by DirectWrite for the time of the call
        let (Some(hits), Some(r)) = (unsafe { cx.cast::<Hits>().as_ref() }, unsafe { run.as_ref() }) else { return Ok(()) };
        let n = r.glyphCount as usize;
        let Some(face) = r.fontFace.as_ref() else { return Ok(()) };
        if n == 0 || r.glyphIndices.is_null() || r.glyphAdvances.is_null() {
            return Ok(());
        }
        let (ids, adv, off) = unsafe {
            (
                std::slice::from_raw_parts(r.glyphIndices, n).to_vec(),
                std::slice::from_raw_parts(r.glyphAdvances, n).to_vec(),
                if r.glyphOffsets.is_null() { Vec::new() } else { std::slice::from_raw_parts(r.glyphOffsets, n).to_vec() },
            )
        };
        let pos = unsafe { what.as_ref() }.map_or(0, |w| w.textPosition);
        let g = Glyphs { face: face.clone(), em: r.fontEmSize, ids, adv, off, rtl: r.bidiLevel & 1 == 1, x: f64::from(x), props: Rc::default() };
        hits.0.borrow_mut().push((g, pos));
        Ok(())
    }

    fn DrawUnderline(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }

    fn DrawInlineObject(&self, _: *const c_void, _: f32, _: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
}

#[implement(IDWriteInlineObject)]
#[derive(Clone)]
struct Gap(std::sync::Arc<AtomicU32>);

impl IDWriteInlineObject_Impl for Gap_Impl {
    fn Draw(&self, _: *const c_void, _: Ref<IDWriteTextRenderer>, _: f32, _: f32, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }

    fn GetMetrics(&self) -> Result<DWRITE_INLINE_OBJECT_METRICS> {
        Ok(DWRITE_INLINE_OBJECT_METRICS { width: f32::from_bits(self.0.load(Ordering::Relaxed)), height: 1.0, baseline: 1.0, supportsSideways: false.into() })
    }

    fn GetOverhangMetrics(&self) -> Result<DWRITE_OVERHANG_METRICS> {
        Ok(Default::default())
    }

    fn GetBreakConditions(&self, a: *mut DWRITE_BREAK_CONDITION, b: *mut DWRITE_BREAK_CONDITION) -> Result<()> {
        unsafe {
            a.write(DWRITE_BREAK_CONDITION_NEUTRAL);
            b.write(DWRITE_BREAK_CONDITION_CAN_BREAK);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(s: &str, size: f64) -> Para {
        let r = Rc::new(Run { size, latin: "Arial".into(), ..Run::default() });
        Para { runs: vec![(s.into(), r.clone())], end: r, ..Para::default() }
    }

    const FIT: Fit = Fit { wrap: true, scale: 1.0, reduce: 0.0 };

    #[test]
    fn lines_as_in_powerpoint() {
        let f = Fonts::get().unwrap();
        let b = f.layout(&[para("AAA", 40.0), para("", 40.0), para("BBB", 40.0)], 400.0, FIT);
        let y: Vec<f64> = b.rows.iter().map(|r| r.y).collect();
        assert_eq!(y.iter().map(|y| y.round()).collect::<Vec<_>>(), [0.0, 48.0, 96.0]);
        assert!((b.height - 144.0).abs() < 0.01);
        // the numbers of PowerPoint for lines set at 50 % and 150 %
        let mut p = [para("AAA", 40.0), para("BBB", 40.0), para("CCC", 40.0)];
        for (k, h) in [(0.5, 48.0 + 27.11), (1.5, 144.0 + 63.11)] {
            p.iter_mut().for_each(|p| p.props.line = Space::Pct(k));
            assert!((f.layout(&p, 400.0, FIT).height - h).abs() < 0.05);
        }
    }

    #[test]
    fn hanging_and_tabs() {
        let f = Fonts::get().unwrap();
        let mut p = para("one two three four five six seven eight nine ten", 20.0);
        p.props.left = 50.0;
        p.props.indent = -30.0;
        let b = f.layout(std::slice::from_ref(&p), 200.0, FIT);
        assert!(b.rows.len() > 2 && b.rows[0].x == 20.0 && b.rows[1].x == 50.0);
        p.props.bullet = Bullet::Text("•".into());
        assert_eq!(f.layout(std::slice::from_ref(&p), 200.0, FIT).rows[0].x, 50.0);
        let mut t = para("a\tb", 20.0);
        t.props.tabs = vec![(100.0, Align::Left)];
        let b = f.layout(&[t], 400.0, FIT);
        assert!((b.rows[0].glyphs.last().unwrap().x - 100.0).abs() < 0.1);
    }

    #[test]
    fn odd_text() {
        let f = Fonts::get().unwrap();
        for s in ["\n", "\n\n", "\t\t", "a\n", "\u{200F}שלום abc", "👩‍👩‍👧", "\u{F0FC}", "   ", "\u{0}"] {
            for w in [0.0, 5.0, 300.0] {
                let mut p = para(s, 12.0);
                f.layout(std::slice::from_ref(&p), w, FIT);
                p.props.rtl = true;
                p.props.align = Align::Justify;
                f.layout(&[p], w, FIT);
            }
        }
    }
}
