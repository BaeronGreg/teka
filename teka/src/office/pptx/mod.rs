//! Slides of PowerPoint files (.pptx, .pptm, .ppsx, .potx…) drawn without PowerPoint: the file is read here, the
//! pictures, letters and shapes are drawn by Windows (WIC, DirectWrite, Direct2D) into memory.
//!
//! The files come from strangers: nothing outside the package is ever opened (linked pictures are skipped), sizes and
//! nesting have limits, a slide that takes too long is shown as far as it got.
//!
//! `render` needs a thread with COM initialised.

mod chart;
pub mod color;
pub mod dom;
pub mod geom;
pub mod gfx;
mod images;
mod presets;
mod slide;
mod table;
pub mod text;

use crate::office::ooxml::{Package, Rel};
#[cfg(test)]
use crate::office::ooxml::{Ev, Xml};
pub use crate::office::ooxml::Fault;
use dom::Node;
use gfx::Pix;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A slide, a layout, a master or a chart is never near this size.
const MAX_XML: usize = 48 << 20;
const MAX_IMAGE: usize = 150 << 20;
/// Pictures kept between slides.
const CACHE: usize = 160 << 20;

/// A part of XML with its relations.
#[derive(Debug)]
pub struct Part {
    pub root: Node,
    pub rels: HashMap<String, Rel>,
}

impl Part {
    /// Where a relation leads, if it stays inside the file.
    fn target(&self, id: &str) -> Option<&str> {
        self.rels.get(id).filter(|r| !r.external).map(|r| r.target.as_str())
    }

    fn by_kind(&self, kind: &str) -> Option<&str> {
        self.rels.values().find(|r| r.kind == kind && !r.external).map(|r| r.target.as_str())
    }
}

type ImageKey = (String, u32, u32);

pub struct Deck {
    bytes: Vec<u8>,
    pres: Arc<Part>,
    /// EMU.
    size: (f64, f64),
    slides: Vec<String>,
    first: i64,
    table_styles: Option<Arc<Part>>,
    parts: Mutex<HashMap<String, Option<Arc<Part>>>>,
    themes: Mutex<HashMap<String, Arc<color::Theme>>>,
    images: Mutex<(Vec<(ImageKey, Option<Arc<Pix>>)>, usize)>,
}

#[cfg(test)]
pub fn open(bytes: &[u8]) -> Result<Deck, Fault> {
    open_vec(bytes.to_vec())
}

/// Whether the bytes are whole XML.
pub fn dom_check(b: &[u8]) -> Option<()> {
    Node::parse(b).map(|_| ())
}

/// The same without a copy.
pub fn open_vec(bytes: Vec<u8>) -> Result<Deck, Fault> {
    let bytes = if bytes.starts_with(&crate::office::old::SIGN) { crate::office::old::convert(&bytes)? } else { bytes };
    let mut deck = {
        let mut p = Package::open(&bytes)?;
        let main = p.main_part("ppt/presentation.xml");
        if !p.has(&main) {
            return Err(if p.has("[Content_Types].xml") { Fault::NotThis } else { Fault::Damaged });
        }
        let (xml, cut) = p.xml(&main, MAX_XML).ok_or(Fault::Damaged)?;
        if cut {
            return Err(Fault::TooBig);
        }
        let root = Node::parse(&xml).ok_or(Fault::Damaged)?;
        if !root.is("presentation") {
            return Err(Fault::NotThis);
        }
        let pres = Arc::new(Part { rels: p.rels(&main), root });
        let sz = |k: &str, d: f64| pres.root.kid("sldSz").and_then(|n| n.num(k)).filter(|v| *v >= 12_700.0).unwrap_or(d);
        let slides = pres.root.kid("sldIdLst").into_iter().flat_map(|l| l.all("sldId")).filter_map(|s| pres.target(s.get("r:id")?).map(str::to_owned)).take(20_000).collect();
        Deck {
            size: (sz("cx", 9_144_000.0), sz("cy", 6_858_000.0)),
            slides,
            first: pres.root.num("firstSlideNum").unwrap_or(1.0) as i64,
            table_styles: None,
            parts: Mutex::default(),
            themes: Mutex::default(),
            images: Mutex::default(),
            pres,
            bytes: Vec::new(),
        }
    };
    deck.bytes = bytes;
    if let Some(t) = deck.pres.by_kind("tableStyles") {
        let mut p = Package::open(&deck.bytes)?;
        deck.table_styles = deck.part(&mut p, t);
    }
    Ok(deck)
}

/// Charts, pictures and shapes that lie on a sheet of Excel: the same drawings as on a slide, each drawn by itself.
pub struct Pieces {
    deck: Deck,
    theme: String,
}

/// Points around a piece, for thick lines and shadows.
pub const MARGIN: f64 = 6.0;

impl Pieces {
    pub fn new(bytes: Vec<u8>, theme: &str) -> Pieces {
        let pres = Arc::new(Part { root: Node::default(), rels: HashMap::new() });
        let deck = Deck { bytes, pres, size: (EMU_INCH, EMU_INCH), slides: Vec::new(), first: 1, table_styles: None, parts: Mutex::default(), themes: Mutex::default(), images: Mutex::default() };
        Pieces { deck, theme: theme.to_owned() }
    }

    /// The object number `index` of a part with drawings, `size` points big, as RGBA with multiplied colours. `width` — of the
    /// whole picture with its margins, in pixels. `paper` — white behind it: the letters of a chart are black.
    pub fn draw(&self, part: &str, index: usize, size: (f64, f64), margin: f64, width: u32, paper: bool) -> Option<(u32, u32, Vec<u8>)> {
        slide::piece(&self.deck, part, &self.theme, index, (size, margin), width, paper)
    }
}

const EMU_INCH: f64 = 914_400.0;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Deck {
    pub fn len(&self) -> usize {
        self.slides.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slides.is_empty()
    }

    /// Width and height of the slides (914400 in an inch).
    pub fn size_emu(&self) -> (f64, f64) {
        self.size
    }

    /// Hidden in the slide show.
    #[cfg(test)]
    pub fn hidden(&self, i: usize) -> bool {
        let Some((xml, _)) = self.slides.get(i).and_then(|s| Package::open(&self.bytes).ok()?.xml(s, MAX_XML)) else { return false };
        let mut x = Xml::new(&xml);
        while let Some(ev) = x.next() {
            if let Ev::Open(t) = ev {
                return t.flag("show") == Some(false);
            }
        }
        false
    }

    /// RGBA, opaque. The height comes from the proportions of the slide.
    pub fn render(&self, i: usize, width_px: u32) -> Result<(u32, u32, Vec<u8>), Fault> {
        let name = self.slides.get(i).ok_or(Fault::Damaged)?;
        let w = f64::from(width_px.clamp(16, 8192));
        let h = (w * self.size.1 / self.size.0).round().clamp(1.0, 8192.0);
        slide::render(self, name, self.first + i as i64, w as u32, h as u32)
    }

    /// All the text of a slide, a paragraph in a line.
    #[cfg(test)]
    pub fn text(&self, i: usize) -> String {
        let read = || -> Option<String> {
            let mut p = Package::open(&self.bytes).ok()?;
            let s = self.load(&mut p, self.slides.get(i)?)?;
            let mut out = String::new();
            slide::plain(s.root.path(&["cSld", "spTree"])?, &mut out, None);
            Some(out)
        };
        read().unwrap_or_default().trim_end().to_owned()
    }

    fn load(&self, p: &mut Package, name: &str) -> Option<Arc<Part>> {
        let (xml, _) = p.xml(name, MAX_XML)?;
        Some(Arc::new(Part { root: Node::parse(&xml)?, rels: p.rels(name) }))
    }

    /// Layouts, masters: kept, for they serve many slides.
    fn part(&self, p: &mut Package, name: &str) -> Option<Arc<Part>> {
        if let Some(x) = lock(&self.parts).get(name) {
            return x.clone();
        }
        let x = self.load(p, name);
        let mut all = lock(&self.parts);
        if all.len() > 200 {
            all.clear();
        }
        all.insert(name.to_owned(), x.clone());
        x
    }

    fn theme(&self, p: &mut Package, name: Option<&str>) -> Arc<color::Theme> {
        let name = name.unwrap_or("");
        if let Some(t) = lock(&self.themes).get(name) {
            return t.clone();
        }
        let root = p.xml(name, MAX_XML).and_then(|(x, _)| Node::parse(&x));
        let t = Arc::new(color::Theme::read(root));
        lock(&self.themes).insert(name.to_owned(), t.clone());
        t
    }

    /// `want` — the size in pixels the whole picture takes on the slide.
    fn image(&self, p: &mut Package, kit: &gfx::Kit, name: &str, want: (f64, f64)) -> Option<Arc<Pix>> {
        let q = |v: f64| if v.is_finite() { v.ceil().clamp(1.0, 8192.0) as u32 } else { 1 };
        let key = (name.to_owned(), q(want.0), q(want.1));
        {
            let mut c = lock(&self.images);
            if let Some(i) = c.0.iter().position(|x| x.0 == key) {
                let x = c.0.remove(i);
                let r = x.1.clone();
                c.0.push(x);
                return r;
            }
        }
        let pix = p.read(name, MAX_IMAGE).filter(|b| !b.1).and_then(|(b, _)| images::decode(&kit.wic, &b, want)).map(Arc::new);
        let size = |p: &Option<Arc<Pix>>| p.as_ref().map_or(100, |p| p.data.len());
        let mut c = lock(&self.images);
        c.1 += size(&pix);
        c.0.push((key, pix.clone()));
        while c.1 > CACHE && c.0.len() > 1 {
            let old = c.0.remove(0);
            c.1 -= size(&old.1);
        }
        pix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::ooxml::tests::pack;

    const NS: &str = "xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships' xmlns:p='http://schemas.openxmlformats.org/presentationml/2006/main' xmlns:mc='http://schemas.openxmlformats.org/markup-compatibility/2006'";

    fn rels(l: &[(&str, &str)]) -> String {
        let r: String = l.iter().enumerate().map(|(i, (k, t))| format!("<Relationship Id='rId{}' Type='http://x/relationships/{k}' Target='{t}'/>", i + 1)).collect();
        format!("<Relationships>{r}</Relationships>")
    }

    fn sp(ph: &str, props: &str, text: &str) -> String {
        let t = if text.is_empty() { String::new() } else { format!("<p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody>") };
        format!("<p:sp><p:nvSpPr><p:cNvPr id='2' name=''/><p:cNvSpPr/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr>{props}</p:spPr>{t}</p:sp>")
    }

    fn at(x: i32, y: i32, w: i32, h: i32) -> String {
        format!("<a:xfrm><a:off x='{x}' y='{y}'/><a:ext cx='{w}' cy='{h}'/></a:xfrm>")
    }

    fn solid(c: &str) -> String {
        format!("<a:solidFill><a:schemeClr val='{c}'/></a:solidFill>")
    }

    /// A slide of 1000 × 500 thousands of EMU.
    fn deck(slide: &str, layout: &str, master: &str, attr: &str) -> Deck {
        let page = |tag: &str, body: &str, attr: &str, tail: &str| format!("<p:{tag} {NS} {attr}><p:cSld><p:spTree>{body}</p:spTree></p:cSld>{tail}</p:{tag}>");
        let colors: String = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "202020"), ("lt2", "EEEEEE"), ("accent1", "FF0000"), ("accent2", "00FF00"), ("accent3", "0000FF")].iter().map(|(n, c)| format!("<a:{n}><a:srgbClr val='{c}'/></a:{n}>")).collect();
        let parts: Vec<(&str, String)> = vec![
            ("_rels/.rels", rels(&[("officeDocument", "ppt/presentation.xml")])),
            ("ppt/presentation.xml", format!("<p:presentation {NS}><p:sldIdLst><p:sldId id='256' r:id='rId1'/></p:sldIdLst><p:sldSz cx='1000000' cy='500000'/></p:presentation>")),
            ("ppt/_rels/presentation.xml.rels", rels(&[("slide", "slides/slide1.xml")])),
            ("ppt/slides/slide1.xml", page("sld", slide, attr, "")),
            ("ppt/slides/_rels/slide1.xml.rels", rels(&[("slideLayout", "../slideLayouts/l.xml")])),
            ("ppt/slideLayouts/l.xml", page("sldLayout", layout, "", "")),
            ("ppt/slideLayouts/_rels/l.xml.rels", rels(&[("slideMaster", "../slideMasters/m.xml")])),
            ("ppt/slideMasters/m.xml", page("sldMaster", master, "", "<p:clrMap bg1='lt1' tx1='dk1' bg2='lt2' tx2='dk2' accent1='accent1' accent2='accent3' accent3='accent2'/>")),
            ("ppt/slideMasters/_rels/m.xml.rels", rels(&[("theme", "../theme/t.xml")])),
            ("ppt/theme/t.xml", format!("<a:theme {NS}><a:themeElements><a:clrScheme name=''>{colors}</a:clrScheme></a:themeElements></a:theme>")),
        ];
        open(&pack(&parts.iter().map(|(n, b)| (*n, b.as_bytes())).collect::<Vec<_>>())).unwrap()
    }

    fn com() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    /// Colours at points given in thousands of EMU.
    fn look(d: &Deck, at: &[(u32, u32)]) -> Vec<[u8; 3]> {
        com();
        let (w, h, px) = d.render(0, 200).unwrap();
        assert_eq!((w, h, px.len()), (200, 100, 80_000));
        at.iter().map(|(x, y)| (y / 5 * 200 + x / 5) as usize * 4).map(|i| [px[i], px[i + 1], px[i + 2]]).collect()
    }

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];

    #[test]
    fn places_and_colours() {
        let rect = "<a:prstGeom prst='rect'/>";
        // accent2 goes through the map of the master to the third accent
        let s = sp("", &format!("{}{rect}{}", at(100_000, 100_000, 200_000, 100_000), solid("accent2")), "");
        let g = format!("<p:grpSp><p:nvGrpSpPr/><p:grpSpPr><a:xfrm><a:off x='500000' y='0'/><a:ext cx='500000' cy='500000'/><a:chOff x='0' y='0'/><a:chExt cx='100' cy='100'/></a:xfrm></p:grpSpPr>{}</p:grpSp>", sp("", &format!("{}{rect}{}", at(50, 50, 50, 50), solid("accent1")), ""));
        let d = deck(&(s + g.as_str()), "", "", "");
        assert_eq!(look(&d, &[(200, 150), (50, 150), (350, 150), (900, 400), (600, 400)]), [BLUE, WHITE, WHITE, RED, WHITE]);
        assert_eq!((d.len(), d.hidden(0)), (1, false));
    }

    #[test]
    fn inheritance() {
        let title = "<p:ph type='title'/>";
        let master = sp(title, &format!("{}{}", at(0, 0, 1_000_000, 100_000), solid("accent1")), "pattern") + sp("", &format!("{}{}", at(0, 400_000, 100_000, 100_000), solid("accent1")), "").as_str();
        let layout = sp(title, &at(0, 200_000, 1_000_000, 100_000), "pattern");
        // the place from the layout, the fill from the master, the bar of the master is seen
        let d = deck(&sp(title, "", "Words"), &layout, &master, "");
        assert_eq!(look(&d, &[(900, 250), (900, 50), (50, 450)]), [RED, WHITE, RED]);
        assert_eq!(d.text(0), "Words");
        // the same without the shapes of the master, hidden in the show
        let d = deck(&sp(title, "", "Words"), &layout, &master, "showMasterSp='0' show='0'");
        assert_eq!(look(&d, &[(900, 250), (50, 450)]), [RED, WHITE]);
        assert!(d.hidden(0));
    }

    #[test]
    fn letters_are_drawn() {
        let d = deck(&sp("", &at(0, 0, 1_000_000, 500_000), "\u{25A0}\u{25A0}\u{25A0}\u{25A0}\u{25A0}"), "", "", "");
        com();
        let (_, _, px) = d.render(0, 400).unwrap();
        assert!(px.chunks_exact(4).filter(|p| p[0] < 100).count() > 200);
    }

    #[test]
    fn nothing_from_outside() {
        let pic = "<p:pic><p:nvPicPr><p:cNvPr id='1' name=''/></p:nvPicPr><p:blipFill><a:blip r:link='rId9' r:embed='rId8'/></p:blipFill><p:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='9' cy='9'/></a:xfrm></p:spPr></p:pic>";
        let part = Part { root: Node::default(), rels: HashMap::from([("rId8".to_owned(), Rel { kind: "image".into(), target: "http://127.0.0.1/x.png".into(), external: true })]) };
        assert_eq!(part.target("rId8"), None);
        assert_eq!(look(&deck(pic, "", "", ""), &[(0, 0)]), [WHITE]);
    }

    #[test]
    fn choices() {
        let one = |c: &str| sp("", &format!("{}<a:prstGeom prst='rect'/>{}", at(0, 0, 1_000_000, 500_000), solid(c)), "");
        let d = deck(&format!("<mc:AlternateContent><mc:Choice Requires='a14'>{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>", one("accent1"), one("accent2")), "", "", "");
        assert_eq!(look(&d, &[(500, 250)]), [BLUE]);
    }

    #[test]
    fn faults() {
        assert_eq!(open(b"").err(), Some(Fault::Damaged));
        assert_eq!(open(&pack(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", b"<x/>")])).err(), Some(Fault::NotThis));
        assert_eq!(open(&pack(&[("ppt/presentation.xml", b"<p:presentation/>")])).map(|d| d.len()).ok(), Some(0));
        fn sent<T: Send + Sync>() {}
        sent::<Deck>();
    }
}
