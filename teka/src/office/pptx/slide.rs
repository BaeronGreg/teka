//! One slide: what is inherited from the layout and the master, where everything stands, and the drawing itself.

use super::color::{ClrMap, ColorCx, Rgba, Theme};
use super::dom::Node;
use super::gfx::*;
use super::images::{recolor, Recolor};
use super::text::*;
use super::{geom, Deck, Part};
use crate::office::ooxml::{Fault, Package};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const EMU: f64 = 12_700.0;
const MAX_SHAPES: usize = 30_000;
const MAX_GROUPS: usize = 40;
/// A slide made to take forever is shown as far as it got.
const PATIENCE: Duration = Duration::from_secs(15);

pub struct Show<'a> {
    pub deck: &'a Deck,
    pkg: RefCell<Package<'a>>,
    kit: Rc<Kit>,
    pub fonts: Rc<Fonts>,
    pub theme: &'a Theme,
    theme_part: Option<Arc<Part>>,
    map: &'a ClrMap,
    slide: &'a Part,
    layout: Option<&'a Part>,
    master: Option<&'a Part>,
    number: i64,
    until: Instant,
    pub scale: f64,
    count: Cell<usize>,
    /// Drawings of SmartArt inside of one another: one may name itself.
    nested: u32,
    /// A sheet of Excel: charts have other usual looks there.
    pub excel: bool,
}

/// How the children of a group come to the slide.
#[derive(Clone)]
pub struct Group {
    m: Mat,
    /// x' = x·sx + ox
    sx: f64,
    sy: f64,
    ox: f64,
    oy: f64,
    turn: f64,
    fill: Option<Fill>,
}

/// The place of a shape: its size in points, the way from its own box to the slide, how far it is turned.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub w: f64,
    pub h: f64,
    pub m: Mat,
    /// The same for letters, which are never mirrored.
    pub text: Mat,
    pub turn: f64,
}

/// A shape and what it inherits from: first itself, then the placeholders of the layout and the master.
type Chain<'a> = Vec<(&'a Node, &'a Part)>;

/// Where text takes its properties from, the weakest first.
#[derive(Default, Clone)]
pub struct Base<'a> {
    pub lists: Vec<&'a Node>,
    /// The font and the colour of the style of a shape or a table: stronger than the first list.
    pub font: Option<&'static str>,
    pub color: Option<Rgba>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub size: Option<f64>,
    /// Charts write the look of a title into the paragraph; elsewhere that place means nothing.
    pub chart: bool,
}

pub fn render(deck: &Deck, name: &str, number: i64, w: u32, h: u32) -> Result<(u32, u32, Vec<u8>), Fault> {
    let bad = |_: windows::core::Error| Fault::Damaged;
    let mut pkg = Package::open(&deck.bytes)?;
    let slide = deck.load(&mut pkg, name).ok_or(Fault::Damaged)?;
    let layout = slide.by_kind("slideLayout").and_then(|n| deck.part(&mut pkg, n));
    let master = layout.as_ref().and_then(|l| l.by_kind("slideMaster")).and_then(|n| deck.part(&mut pkg, n));
    let theme_name = master.as_ref().and_then(|m| m.by_kind("theme")).map(str::to_owned);
    let theme = deck.theme(&mut pkg, theme_name.as_deref());
    let theme_part = theme_name.and_then(|n| deck.part(&mut pkg, &n));
    let over = |p: &Part| p.root.path(&["clrMapOvr", "overrideClrMapping"]).map(ClrMap::read);
    let map = over(&slide)
        .or_else(|| over(layout.as_deref()?))
        .or_else(|| master.as_ref()?.root.kid("clrMap").map(ClrMap::read))
        .unwrap_or_default();
    let kit = Rc::new(Kit::new().map_err(bad)?);
    let scale = f64::from(w) / (deck.size.0 / EMU);
    let s = Show {
        deck,
        pkg: RefCell::new(pkg),
        kit: kit.clone(),
        fonts: Fonts::get().map_err(bad)?,
        theme: &theme,
        theme_part,
        map: &map,
        slide: &slide,
        layout: layout.as_deref(),
        master: master.as_deref(),
        number,
        until: Instant::now() + PATIENCE,
        scale,
        count: Cell::new(0),
        excel: false,
        nested: 0,
    };
    let c = Canvas::new(kit, w, h, scale).map_err(bad)?;
    s.all(&c);
    let mut px = c.finish().map_err(bad)?;
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    Ok((w, h, px))
}

pub fn piece(deck: &Deck, name: &str, theme_name: &str, index: usize, (size, margin): ((f64, f64), f64), width: u32, paper: bool) -> Option<(u32, u32, Vec<u8>)> {
    let mut pkg = Package::open(&deck.bytes).ok()?;
    let rels = pkg.rels(name);
    let mut root = Node::parse(&pkg.xml(name, super::MAX_XML)?.0)?;
    if index >= root.kids.len() {
        return None;
    }
    let anchor = root.kids.swap_remove(index);
    let mut what = anchor.kids.into_iter().find(|k| ["sp", "pic", "cxnSp", "grpSp", "graphicFrame"].iter().any(|n| k.is(n)))?;
    // where it lies is known from the cells; what the file says of it was true for the widths of another computer
    let x = match &*what.name {
        "graphicFrame" => &mut what,
        "grpSp" => what.kid_mut("grpSpPr"),
        _ => what.kid_mut("spPr"),
    }
    .kid_mut("xfrm");
    let turned = x.num("rot").unwrap_or(0.0) / 60_000.0;
    // the place of a shape on its side is the one of the turned shape
    let (w, h) = if (turned.rem_euclid(180.0) - 90.0).abs() < 45.0 { (size.1, size.0) } else { size };
    for (n, a, b, va, vb) in [("ext", "cx", "cy", w, h), ("off", "x", "y", (size.0 - w) / 2.0, (size.1 - h) / 2.0)] {
        let k = x.kid_mut(n);
        k.set(a, format!("{:.0}", va * EMU));
        k.set(b, format!("{:.0}", vb * EMU));
    }
    let part = Part { root: Node::around("spTree", what), rels };
    let theme = deck.theme(&mut pkg, Some(theme_name));
    let theme_part = deck.part(&mut pkg, theme_name);
    let (map, none) = (ClrMap::default(), Part { root: Node::default(), rels: Default::default() });
    let kit = Rc::new(Kit::new().ok()?);
    let all = (size.0 + 2.0 * margin, size.1 + 2.0 * margin);
    let w = width.clamp(8, 8192);
    let scale = f64::from(w) / all.0;
    let h = (all.1 * scale).round().clamp(1.0, 8192.0) as u32;
    let s = Show {
        deck,
        pkg: RefCell::new(pkg),
        kit: kit.clone(),
        fonts: Fonts::get().ok()?,
        theme: &theme,
        theme_part,
        map: &map,
        slide: &none,
        layout: None,
        master: None,
        number: 1,
        until: Instant::now() + PATIENCE,
        scale,
        count: Cell::new(0),
        excel: true,
        nested: 0,
    };
    let c = Canvas::new(kit, w, h, scale).ok()?;
    if paper {
        c.place(Mat::ID);
        c.fill_rect([margin, margin, margin + size.0, margin + size.1], Rgba::WHITE);
    }
    let g = Group { m: Mat::shift(margin, margin), sx: 1.0 / EMU, sy: 1.0 / EMU, ox: 0.0, oy: 0.0, turn: 0.0, fill: None };
    s.shapes(&c, &part.root, &g, &part, true, 0);
    let mut px = c.finish().ok()?;
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Some((w, h, px))
}

fn ph(n: &Node) -> Option<&Node> {
    // nvSpPr, nvPicPr, nvGraphicFramePr…
    n.kids.iter().find(|k| k.name.starts_with("nv"))?.path(&["nvPr", "ph"])
}

/// Placeholders of a tree, also inside groups.
fn find_ph<'a>(n: &'a Node, ok: &dyn Fn(&Node) -> bool, deep: usize) -> Option<&'a Node> {
    n.kids.iter().find_map(|k| {
        if k.is("grpSp") && deep < MAX_GROUPS {
            return find_ph(k, ok, deep + 1);
        }
        ph(k).filter(|p| ok(p)).map(|_| k)
    })
}

fn sort_of(p: &Node) -> &str {
    match p.get("type").unwrap_or("obj") {
        "ctrTitle" => "title",
        t => t,
    }
}

impl<'a> Show<'a> {
    pub fn cx(&self) -> ColorCx<'a> {
        ColorCx { theme: self.theme, map: self.map, ph: None }
    }

    fn late(&self) -> bool {
        self.count.set(self.count.get() + 1);
        self.count.get() > MAX_SHAPES || Instant::now() > self.until
    }

    /// For long work inside one shape.
    pub fn out_of_time(&self) -> bool {
        Instant::now() > self.until
    }

    pub fn part(&self, name: &str) -> Option<Arc<Part>> {
        self.deck.load(&mut self.pkg.borrow_mut(), name)
    }

    fn all(&self, c: &Canvas) {
        let (w, h) = (self.deck.size.0 / EMU, self.deck.size.1 / EMU);
        c.place(Mat::ID);
        c.fill_rect([0.0, 0.0, w, h], Rgba::WHITE);
        let parts = [Some(self.slide), self.layout, self.master];
        for p in parts.into_iter().flatten() {
            if let Some(bg) = p.root.path(&["cSld", "bg"]) {
                let f = match (bg.kid("bgPr"), bg.kid("bgRef")) {
                    (Some(b), _) => self.fill_in(b, self.cx(), Some(p), (w, h)),
                    (_, Some(r)) => self.style_fill(r, (w, h)),
                    _ => None,
                };
                if let Some(f) = f {
                    let g = geom::rect(w, h);
                    paint(c, &g.paths, &f, &Line::none(), [0.0, 0.0, w, h], 0.0);
                    break;
                }
            }
        }
        let shows = |p: Option<&Part>| p.is_none_or(|p| p.root.flag("showMasterSp") != Some(false));
        if shows(Some(self.slide)) {
            if shows(self.layout) {
                if let Some(m) = self.master {
                    self.tree(c, m, false);
                }
            }
            if let Some(l) = self.layout {
                self.tree(c, l, false);
            }
        }
        self.tree(c, self.slide, true);
    }

    fn tree(&self, c: &Canvas, p: &'a Part, own: bool) {
        let g = Group { m: Mat::ID, sx: 1.0 / EMU, sy: 1.0 / EMU, ox: 0.0, oy: 0.0, turn: 0.0, fill: None };
        if let Some(t) = p.root.path(&["cSld", "spTree"]) {
            self.shapes(c, t, &g, p, own, 0);
        }
    }

    /// `own` — of the slide itself; the placeholders of layouts and masters are only patterns.
    pub fn shapes(&self, c: &Canvas, t: &'a Node, g: &Group, p: &'a Part, own: bool, deep: usize) {
        for n in &t.kids {
            if self.late() {
                return;
            }
            let head = n.kids.iter().find(|k| k.name.starts_with("nv"));
            if head.and_then(|h| h.kid("cNvPr")).and_then(|d| d.flag("hidden")) == Some(true) || (!own && ph(n).is_some()) {
                continue;
            }
            match &*n.name {
                "sp" | "cxnSp" | "pic" => self.shape(c, n, g, p, own),
                "grpSp" if deep < MAX_GROUPS => self.group(c, n, g, p, own, deep),
                "graphicFrame" => self.frame(c, n, g, p, own),
                _ => {}
            }
        }
    }

    pub fn place(&self, x: &Node, g: &Group) -> Option<Place> {
        let (off, ext) = (x.kid("off")?, x.kid("ext")?);
        let v = |n: &Node, k: &str| n.num(k).unwrap_or(0.0);
        let rot = x.num("rot").unwrap_or(0.0) / 60_000.0;
        let (fh, fv) = (x.flag("flipH").unwrap_or(false), x.flag("flipV").unwrap_or(false));
        let (ew, eh) = (v(ext, "cx").max(0.0), v(ext, "cy").max(0.0));
        let (cx, cy) = ((v(off, "x") + ew / 2.0) * g.sx + g.ox, (v(off, "y") + eh / 2.0) * g.sy + g.oy);
        // a shape lying on its side is stretched along its own axes
        let side = ((rot.rem_euclid(180.0)) - 90.0).abs() < 45.0;
        let (w, h) = if side { (ew * g.sy, eh * g.sx) } else { (ew * g.sx, eh * g.sy) };
        let to = Mat::shift(cx - w / 2.0, cy - h / 2.0).then(g.m);
        let mut m = Mat::turn(rot).around(w / 2.0, h / 2.0).then(to);
        if fh || fv {
            m = Mat::scale(if fh { -1.0 } else { 1.0 }, if fv { -1.0 } else { 1.0 }).around(w / 2.0, h / 2.0).then(m);
        }
        let mut text = m;
        if m.mirrored() {
            text = Mat::scale(-1.0, 1.0).around(w / 2.0, h / 2.0).then(m);
        }
        Some(Place { w, h, m, text, turn: rot + g.turn })
    }

    fn group(&self, c: &Canvas, n: &'a Node, g: &Group, p: &'a Part, own: bool, deep: usize) {
        let pr = n.kid("grpSpPr");
        let mut inner = g.clone();
        let mut fx = Effects::default();
        if let Some(x) = pr.and_then(|r| r.kid("xfrm")) {
            if let Some(b) = self.place(x, g) {
                let v = |k: &str, a: &str| x.kid(k).and_then(|c| c.num(a));
                let (cx, cy) = (v("chOff", "x").unwrap_or(0.0), v("chOff", "y").unwrap_or(0.0));
                let (cw, ch) = (v("chExt", "cx").unwrap_or(0.0), v("chExt", "cy").unwrap_or(0.0));
                let sx = if cw > 0.0 { b.w / cw } else { g.sx };
                let sy = if ch > 0.0 { b.h / ch } else { g.sy };
                inner = Group { m: b.m, sx, sy, ox: -cx * sx, oy: -cy * sy, turn: b.turn, fill: None };
            }
        }
        if let Some(r) = pr {
            inner.fill = self.fill_in(r, self.cx(), Some(p), (200.0, 200.0)).or_else(|| g.fill.clone());
            fx = self.effects(r.kid("effectLst"), self.cx(), inner.turn);
        }
        if fx.any() {
            if let Ok(sheet) = c.sheet() {
                self.shapes(&sheet, n, &inner, p, own, deep + 1);
                let _ = c.lay(&sheet, &fx);
                return;
            }
        }
        self.shapes(c, n, &inner, p, own, deep + 1);
    }

    fn chain(&self, n: &'a Node, p: &'a Part, own: bool) -> Chain<'a> {
        let mut out: Chain = vec![(n, p)];
        let Some(h) = ph(n).filter(|_| own) else { return out };
        let (sort, idx) = (sort_of(h), h.get("idx"));
        let tree = |p: &'a Part| p.root.path(&["cSld", "spTree"]);
        let mut sort = sort.to_owned();
        if let Some((l, t)) = self.layout.and_then(|l| Some((l, tree(l)?))) {
            let special = ["title", "dt", "ftr", "sldNum"].contains(&sort.as_str());
            let by_idx = || idx.and_then(|i| find_ph(t, &|q| q.get("idx") == Some(i), 0));
            let by_sort = || find_ph(t, &|q| sort_of(q) == sort, 0);
            let hit = if special { by_sort().or_else(by_idx) } else { by_idx().or_else(by_sort) };
            if let Some(k) = hit {
                if h.get("type").is_none() {
                    if let Some(q) = ph(k) {
                        sort = sort_of(q).to_owned();
                    }
                }
                out.push((k, l));
            }
        }
        if let Some((m, t)) = self.master.and_then(|m| Some((m, tree(m)?))) {
            let want = match sort.as_str() {
                s @ ("title" | "dt" | "ftr" | "sldNum") => s,
                _ => "body",
            };
            if let Some(k) = find_ph(t, &|q| sort_of(q) == want, 0) {
                out.push((k, m));
            }
        }
        out
    }

    fn shape(&self, c: &Canvas, n: &'a Node, g: &Group, p: &'a Part, own: bool) {
        let chain = self.chain(n, p, own);
        let props: Vec<(&Node, &Part)> = chain.iter().filter_map(|(n, p)| Some((n.kid("spPr")?, *p))).collect();
        // diagrams keep the box of the text apart
        let Some(b) = props.iter().find_map(|(r, _)| r.kid("xfrm").filter(|x| x.kid("ext").is_some())).and_then(|x| self.place(x, g)) else { return };
        let tx = n.kid("txBody");
        let has_text = tx.is_some_and(|t| t.all("p").any(|p| p.kids.iter().any(|k| matches!(&*k.name, "r" | "fld" | "m") || k.is("oMathPara"))));
        // of an empty placeholder only its own (or inherited) fill and line are seen, not “Click to add text”
        let (w, h) = (b.w, b.h);
        let shape = props.iter().find_map(|(r, _)| r.kids.iter().find(|k| k.is("prstGeom") || k.is("custGeom")));
        let gm = shape.map_or_else(|| geom::rect(w, h), |s| geom::read(s, w, h));
        let st = chain.iter().find_map(|(n, _)| n.kid("style"));
        let full = [0.0, 0.0, w, h];
        let fill = props
            .iter()
            .find_map(|(r, p)| if r.kid("grpFill").is_some() { g.fill.clone() } else { self.fill_in(r, self.cx(), Some(p), (w, h)) })
            .or_else(|| self.style_fill(st?.kid("fillRef")?, (w, h)))
            .unwrap_or(Fill::None);
        let fill = match fill {
            // “from the shape” follows the outline: here an ellipse or a box
            Fill::Gradient { track: Track::Oval, stops, angle, scaled, focus, upright } if shape.and_then(|s| s.get("prst")) != Some("ellipse") => {
                Fill::Gradient { track: Track::Rect, stops, angle, scaled, focus, upright }
            }
            f => f,
        };
        let line = self.line(&props.iter().filter_map(|(r, _)| r.kid("ln")).collect::<Vec<_>>(), st.and_then(|s| s.kid("lnRef")));
        let fx = match props.iter().find_map(|(r, _)| r.kid("effectLst")) {
            Some(e) => self.effects(Some(e), self.cx(), b.turn),
            None => self.style_effects(st.and_then(|s| s.kid("effectRef")), b.turn),
        };
        let picture = if n.is("pic") { n.kid("blipFill").and_then(|f| self.blip(f, self.cx(), Some(p), (w, h))) } else { None };
        let body = |c: &Canvas| {
            c.place(b.m);
            paint(c, &gm.paths, &fill, &if picture.is_some() { Line::none() } else { line.clone() }, full, b.turn);
            if let Some(f) = &picture {
                paint(c, &gm.paths, f, &Line::none(), full, b.turn);
                if !line.is_none() {
                    // the frame of a picture lies outside of it
                    let (t, d) = (line.w, line.w / 2.0);
                    let out = shape.map_or_else(|| geom::rect(w + t, h + t), |s| geom::read(s, w + t, h + t));
                    c.place(Mat::shift(-d, -d).then(b.m));
                    paint(c, &out.paths, &Fill::None, &line, [0.0, 0.0, w + t, h + t], b.turn);
                }
            }
        };
        let text = |c: &Canvas| {
            if let Some(t) = tx.filter(|_| has_text) {
                self.shape_text(c, t, n, &chain, st, &b, gm.text);
            }
        };
        if fx.any() {
            if let Ok(sheet) = c.sheet() {
                body(&sheet);
                // letters throw the shadow only when nothing is behind them
                let bare = fill.is_none() && picture.is_none();
                if bare {
                    text(&sheet);
                }
                let _ = c.lay(&sheet, &fx);
                if !bare {
                    text(c);
                }
                return;
            }
        }
        body(c);
        text(c);
    }

    fn shape_text(&self, c: &Canvas, t: &'a Node, n: &'a Node, chain: &Chain<'a>, st: Option<&'a Node>, b: &Place, area: [f64; 4]) {
        let bodies: Vec<&Node> = chain.iter().filter_map(|(n, _)| n.path(&["txBody", "bodyPr"])).collect();
        let mut base = Base::default();
        let kind = ph(n).map(|h| {
            // a placeholder without a type takes it from the layout
            let own = h.get("type").is_some();
            let q = if own { h } else { chain.get(1).and_then(|k| ph(k.0)).unwrap_or(h) };
            sort_of(q).to_owned()
        });
        let styles = self.master.and_then(|m| m.root.kid("txStyles"));
        match kind.as_deref() {
            None => base.lists.extend(self.default_text()),
            Some("title") => base.lists.extend(styles.and_then(|s| s.kid("titleStyle"))),
            Some("dt" | "ftr" | "sldNum") => base.lists.extend(styles.and_then(|s| s.kid("otherStyle"))),
            Some(_) => base.lists.extend(styles.and_then(|s| s.kid("bodyStyle"))),
        }
        if let Some(f) = st.and_then(|s| s.kid("fontRef")) {
            base.font = match f.get("idx") {
                Some("major") => Some("+mj"),
                Some("minor") => Some("+mn"),
                _ => None,
            };
            base.color = self.cx().of(f);
        }
        base.lists.extend(chain.iter().rev().filter_map(|(n, _)| n.path(&["txBody", "lstStyle"])));
        let mut b = *b;
        let mut area = area;
        // a diagram gives the box of the text in the coordinates of the drawing
        if let (Some(x), Some(own)) = (n.kid("txXfrm"), n.path(&["spPr", "xfrm"])) {
            let v = |n: &Node, k: &str, a: &str| n.kid(k).and_then(|c| c.num(a)).unwrap_or(0.0);
            let k = |a: f64, whole: f64| if whole > 0.0 { a / whole } else { 0.0 };
            let (ow, oh) = (v(own, "ext", "cx"), v(own, "ext", "cy"));
            let (x0, y0) = (k(v(x, "off", "x") - v(own, "off", "x"), ow) * b.w, k(v(x, "off", "y") - v(own, "off", "y"), oh) * b.h);
            area = [x0, y0, x0 + k(v(x, "ext", "cx"), ow) * b.w, y0 + k(v(x, "ext", "cy"), oh) * b.h];
            let r = x.num("rot").unwrap_or(0.0) / 60_000.0;
            b.text = Mat::turn(r).around((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0).then(b.text);
        } else if b.m != b.text {
            // the box of a mirrored shape is mirrored with it
            area = [b.w - area[2], area[1], b.w - area[0], area[3]];
        }
        self.text(c, t, &bodies, &base, chain[0].1, &b, area);
    }

    pub fn default_text(&self) -> Option<&'a Node> {
        let d = &self.deck.pres.root;
        d.kid("defaultTextStyle").or_else(|| self.master?.root.path(&["txStyles", "otherStyle"]))
    }

    /// Text in a box of a shape. `bodies` — `bodyPr` of the shape and of those it inherits from.
    #[allow(clippy::too_many_arguments)]
    pub fn text<'b>(&self, c: &Canvas, t: &'b Node, bodies: &[&Node], base: &Base<'b>, part: &Part, b: &Place, area: [f64; 4]) {
        let attr = |k: &str| bodies.iter().find_map(|n| n.get(k));
        let num = |k: &str, d: f64| attr(k).and_then(super::dom::parse_num).unwrap_or(d);
        let ins = [num("lIns", 91_440.0), num("tIns", 45_720.0), num("rIns", 91_440.0), num("bIns", 45_720.0)].map(|v| v / EMU);
        let mut fit = Fit { wrap: attr("wrap") != Some("none"), scale: 1.0, reduce: 0.0 };
        if let Some(a) = bodies.iter().find_map(|n| n.kids.iter().find(|k| k.name.ends_with("utofit") || k.is("noAutofit") || k.is("spAutoFit"))).filter(|a| a.is("normAutofit")) {
            fit.scale = a.pct("fontScale").unwrap_or(1.0).clamp(0.05, 1.0);
            fit.reduce = a.pct("lnSpcReduction").unwrap_or(0.0).clamp(0.0, 0.9);
        }
        let mut paras = self.paras(t, base, part);
        let vert = attr("vert").unwrap_or("horz");
        let quarter = match vert {
            "vert" | "eaVert" | "mongolianVert" => 90.0,
            "vert270" => 270.0,
            _ => 0.0,
        };
        if vert.starts_with("wordArtVert") {
            for p in &mut paras {
                for r in &mut p.runs {
                    r.0 = r.0.chars().flat_map(|c| [c, '\n']).collect();
                    // the last break would be an empty line
                }
                if let Some(l) = p.runs.last_mut() {
                    l.0.pop();
                }
                if let Space::Pct(k) = &mut p.props.line {
                    *k *= 1.16;
                }
            }
        }
        let mut area = [area[0] + ins[0], area[1] + ins[1], area[2] - ins[2], area[3] - ins[3]];
        // insets wider than the shape: PowerPoint keeps a thin column in the middle
        for (l, r) in [(0, 2), (1, 3)] {
            if area[r] < area[l] {
                let m = (area[r] + area[l]) / 2.0;
                area[l] = m;
                area[r] = m;
            }
        }
        let mut m = b.text;
        let own = num("rot", 0.0) / 60_000.0;
        let (cx, cy) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
        if own != 0.0 {
            m = Mat::turn(own).around(b.w / 2.0, b.h / 2.0).then(m);
        }
        if quarter != 0.0 {
            let (w, h) = size(area);
            area = [cx - h / 2.0, cy - w / 2.0, cx + h / 2.0, cy + w / 2.0];
            m = Mat::turn(quarter).around(cx, cy).then(m);
        }
        c.place(m);
        let (w, h) = size(area);
        let cols = num("numCol", 1.0).clamp(1.0, 16.0) as usize;
        let gap = num("spcCol", 0.0) / EMU;
        let cw = if cols > 1 { ((w - gap * (cols - 1) as f64) / cols as f64).max(1.0) } else { w };
        let mut block = self.fonts.layout(&paras, cw, fit);
        if cols > 1 {
            columns(&mut block, cols, cw + gap, h);
        }
        let free = h - block.height;
        let y = match attr("anchor") {
            Some("ctr") => free / 2.0,
            Some("b") => free,
            _ => 0.0,
        };
        let x = if attr("anchorCtr").is_some_and(|v| v == "1" || v == "true") { ((w - block.width) / 2.0).max(0.0) } else { 0.0 };
        let at = [area[0] + x, area[1] + y];
        // the effects of letters are nearly always the same for the whole text
        if let Some(fx) = paras.iter().flat_map(|p| &p.runs).find_map(|r| r.1.fx.clone()) {
            if let Ok(sheet) = c.sheet() {
                sheet.place(m);
                self.fonts.draw(&sheet, &block, at, b.turn);
                let _ = c.lay(&sheet, &fx);
                return;
            }
        }
        self.fonts.draw(c, &block, at, b.turn);
    }

    pub fn paras<'b>(&self, t: &'b Node, base: &Base<'b>, part: &Part) -> Vec<Para> {
        let own = t.kid("lstStyle");
        let mut out = Vec::new();
        // the numbers of lists: how the last one was made and its value, by levels
        let mut nums: Vec<Option<(String, i64, i64)>> = vec![None; 9];
        for p in t.all("p").take(20_000) {
            let pr = p.kid("pPr");
            let lvl = pr.and_then(|r| r.num("lvl")).unwrap_or(0.0).clamp(0.0, 8.0) as usize;
            let name = format!("lvl{}pPr", lvl + 1);
            let mut pp = ParaProps::default();
            let mut mark = Mark::None;
            let mut run = Run { latin: "+mn-lt".into(), ea: "+mn-ea".into(), cs: "+mn-cs".into(), fill: Fill::Solid(self.cx().scheme("tx1").unwrap_or(Rgba::BLACK)), ..Run::default() };
            let mut lists: Vec<Option<&Node>> = base.lists.iter().map(|l| Some(*l)).collect();
            if lists.last().copied().flatten().map(std::ptr::from_ref) != own.map(std::ptr::from_ref) {
                lists.push(own);
            }
            if lists.is_empty() {
                lists.push(None);
            }
            for (i, l) in lists.into_iter().enumerate() {
                for n in l.into_iter().flat_map(|l| [l.kid("defPPr"), l.kid(&name)]).flatten() {
                    self.para_props(&mut pp, &mut mark, n, part);
                    if let Some(d) = n.kid("defRPr") {
                        self.run_props(&mut run, d, part);
                    }
                }
                if i == 0 {
                    if let Some(f) = base.font {
                        (run.latin, run.ea, run.cs) = (format!("{f}-lt"), format!("{f}-ea"), format!("{f}-cs"));
                    }
                    if let Some(c) = base.color {
                        run.fill = Fill::Solid(c);
                    }
                    run.bold = base.bold.unwrap_or(run.bold);
                    run.italic = base.italic.unwrap_or(run.italic);
                    run.size = base.size.unwrap_or(run.size);
                }
            }
            if let Some(r) = pr {
                self.para_props(&mut pp, &mut mark, r, part);
                if let Some(d) = r.kid("defRPr").filter(|_| base.chart) {
                    self.run_props(&mut run, d, part);
                }
            }
            let mut runs: Vec<(String, Rc<Run>)> = Vec::new();
            for k in p.kids.iter().take(100_000) {
                let text = match &*k.name {
                    "r" => k.kid("t").map(|t| t.text.clone()).unwrap_or_default(),
                    "br" => "\n".to_owned(),
                    "fld" => {
                        if k.get("type") == Some("slidenum") {
                            self.number.to_string()
                        } else {
                            k.kid("t").map(|t| t.text.clone()).unwrap_or_default()
                        }
                    }
                    "m" | "oMathPara" | "oMath" => math(k),
                    _ => continue,
                };
                let mut r = run.clone();
                if let Some(x) = k.kid("rPr") {
                    self.run_props(&mut r, x, part);
                }
                self.names(&mut r);
                // breaks of lines come in more than one spelling
                let text = text.replace("_x000D_", "").replace(['\u{B}', '\u{2028}'], "\n").replace('\r', "");
                runs.push((text, Rc::new(r)));
            }
            let mut end = runs.last().map_or_else(|| run.clone(), |r| (*r.1).clone());
            if runs.is_empty() {
                if let Some(x) = p.kid("endParaRPr") {
                    self.run_props(&mut end, x, part);
                }
                self.names(&mut end);
            }
            let empty = runs.iter().all(|r| r.0.is_empty());
            for n in nums.iter_mut().skip(lvl + 1) {
                *n = None;
            }
            pp.bullet = match mark {
                Mark::None => Bullet::None,
                Mark::Char(c) => Bullet::Text(c),
                Mark::Picture(f) => Bullet::Picture(f),
                Mark::Number(kind, start) => {
                    if empty {
                        Bullet::None
                    } else {
                        let v = match &nums[lvl] {
                            Some((k, s, v)) if *k == kind && *s == start => v + 1,
                            _ => start,
                        };
                        nums[lvl] = Some((kind.clone(), start, v));
                        Bullet::Text(number(&kind, v))
                    }
                }
            };
            if !empty && !matches!(&pp.bullet, Bullet::Text(_)) {
                nums[lvl] = None;
            }
            if let Some(f) = &mut pp.bullet_font {
                *f = self.face(f);
            }
            if empty && runs.iter().all(|r| !r.0.contains('\n')) {
                runs.clear();
            }
            out.push(Para { props: pp, runs, end: Rc::new(end) });
        }
        out
    }

    /// “+mj-lt” and the like — names of the fonts of the theme.
    fn face(&self, s: &str) -> String {
        let Some(r) = s.strip_prefix('+') else { return s.to_owned() };
        let set = if r.starts_with("mj") { &self.theme.major } else { &self.theme.minor };
        match r.get(3..) {
            Some("ea") => set.ea.clone(),
            Some("cs") => set.cs.clone(),
            _ => set.latin.clone(),
        }
    }

    pub fn names(&self, r: &mut Run) {
        r.latin = self.face(&r.latin);
        r.ea = self.face(&r.ea);
        r.cs = self.face(&r.cs);
        r.sym = self.face(&r.sym);
    }

    fn para_props(&self, p: &mut ParaProps, mark: &mut Mark, n: &Node, part: &Part) {
        let pt = |k: &str| n.num(k).map(|v| v / EMU);
        p.left = pt("marL").unwrap_or(p.left);
        p.right = pt("marR").unwrap_or(p.right);
        p.indent = pt("indent").unwrap_or(p.indent);
        p.tab = pt("defTabSz").filter(|v| *v > 1.0).unwrap_or(p.tab);
        p.rtl = n.flag("rtl").unwrap_or(p.rtl);
        if let Some(a) = n.get("algn") {
            p.align = align(a);
        }
        for k in &n.kids {
            let space = || {
                k.kids.first().and_then(|s| match &*s.name {
                    "spcPct" => s.pct("val").map(|v| Space::Pct(v.clamp(0.0, 100.0))),
                    "spcPts" => s.num("val").map(|v| Space::Pt((v / 100.0).clamp(0.0, 4000.0))),
                    _ => None,
                })
            };
            match &*k.name {
                "lnSpc" => p.line = space().unwrap_or(p.line),
                "spcBef" => p.before = space().unwrap_or(p.before),
                "spcAft" => p.after = space().unwrap_or(p.after),
                "buClrTx" => p.bullet_color = None,
                "buClr" => p.bullet_color = self.cx().of(k),
                "buSzTx" => p.bullet_size = Space::Pct(1.0),
                "buSzPct" => p.bullet_size = Space::Pct(k.pct("val").unwrap_or(1.0).clamp(0.05, 4.0)),
                "buSzPts" => p.bullet_size = Space::Pt(k.num("val").unwrap_or(1800.0) / 100.0),
                "buFontTx" => p.bullet_font = None,
                // a font of the theme here means the font of the text
                "buFont" => p.bullet_font = k.get("typeface").filter(|t| !t.starts_with('+')).map(str::to_owned),
                "buNone" => *mark = Mark::None,
                "buChar" => *mark = Mark::Char(k.get("char").unwrap_or("•").chars().take(1).collect()),
                "buAutoNum" => *mark = Mark::Number(k.get("type").unwrap_or("arabicPeriod").to_owned(), k.num("startAt").unwrap_or(1.0) as i64),
                "buBlip" => {
                    if let Some(f) = self.blip(k, self.cx(), Some(part), (24.0, 24.0)) {
                        *mark = Mark::Picture(f);
                    }
                }
                "tabLst" => {
                    p.tabs = k
                        .all("tab")
                        .take(100)
                        .filter_map(|t| {
                            let a = match t.get("algn") {
                                Some("ctr") => Align::Center,
                                Some("r" | "dec") => Align::Right,
                                _ => Align::Left,
                            };
                            Some((t.num("pos")? / EMU, a))
                        })
                        .collect();
                    p.tabs.sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                _ => {}
            }
        }
    }

    pub fn run_props(&self, r: &mut Run, n: &Node, part: &Part) {
        if let Some(v) = n.num("sz") {
            r.size = (v / 100.0).clamp(1.0, 4000.0);
        }
        r.bold = n.flag("b").unwrap_or(r.bold);
        r.italic = n.flag("i").unwrap_or(r.italic);
        if let Some(u) = n.get("u") {
            r.under = match u {
                "none" => 0,
                "dbl" | "wavyDbl" => 2,
                u if u.to_ascii_lowercase().contains("heavy") => 3,
                _ => 1,
            };
        }
        if let Some(s) = n.get("strike") {
            r.strike = match s {
                "sngStrike" => 1,
                "dblStrike" => 2,
                _ => 0,
            };
        }
        if let Some(s) = n.get("cap") {
            r.caps = match s {
                "small" => 1,
                "all" => 2,
                _ => 0,
            };
        }
        if let Some(v) = n.num("spc") {
            // hundredths of a point; in the strict variant a length with its unit
            r.spacing = if n.get("spc").is_some_and(|s| s.ends_with("pt")) { v / EMU } else { v / 100.0 };
        }
        r.shift = n.pct("baseline").map(|v| v.clamp(-2.0, 2.0)).unwrap_or(r.shift);
        r.kern = n.num("kern").map(|v| v / 100.0).or(r.kern);
        if let Some(f) = self.fill_in(n, self.cx(), Some(part), (300.0, 60.0)) {
            r.fill = f;
        }
        for k in &n.kids {
            let face = || k.get("typeface").filter(|t| !t.is_empty()).map(str::to_owned);
            match &*k.name {
                "latin" => {
                    if let Some(f) = face() {
                        r.latin = f;
                        r.pitch = (k.num("pitchFamily").unwrap_or(0.0).clamp(0.0, 255.0) as u8) >> 4;
                    }
                }
                "ea" => r.ea = face().unwrap_or_default(),
                "cs" => r.cs = face().unwrap_or_default(),
                "sym" => r.sym = face().unwrap_or_default(),
                "ln" => r.line = Some(self.line(&[k], None)).filter(|l| !l.is_none()),
                "effectLst" => r.fx = Some(self.effects(Some(k), self.cx(), 0.0)).filter(Effects::any).map(Rc::new),
                "highlight" => r.mark = self.cx().of(k),
                "hlinkClick" => {
                    // an empty link only takes the inherited one away
                    if k.get("r:id").is_some_and(|i| !i.is_empty()) || k.get("action").is_some() {
                        r.under = r.under.max(1);
                        if k.find("hlinkClr").and_then(|h| h.get("val")) != Some("tx") {
                            r.fill = Fill::Solid(self.cx().scheme("hlink").unwrap_or(Rgba::hex(0x0563C1)));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The fill among the children of an element; None — nothing is said about it.
    pub fn fill_in(&self, n: &Node, cx: ColorCx, part: Option<&Part>, hint: (f64, f64)) -> Option<Fill> {
        n.kids.iter().find_map(|k| self.fill(k, cx, part, hint))
    }

    pub fn fill(&self, k: &Node, cx: ColorCx, part: Option<&Part>, hint: (f64, f64)) -> Option<Fill> {
        Some(match &*k.name {
            "noFill" => Fill::None,
            "solidFill" => cx.of(k).map_or(Fill::None, Fill::Solid),
            "gradFill" => {
                let mut stops: Vec<(f32, Rgba)> = k.kid("gsLst").into_iter().flat_map(|l| l.all("gs")).take(200).filter_map(|s| Some((s.pct("pos")?.clamp(0.0, 1.0) as f32, cx.of(s)?))).collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                match stops.len() {
                    0 => return None,
                    1 => return Some(Fill::Solid(stops[0].1)),
                    _ => {}
                }
                ease(&mut stops);
                let upright = k.flag("rotWithShape") == Some(false);
                let lin = k.kid("lin");
                let path = k.kid("path");
                let focus = path
                    .and_then(|p| p.kid("fillToRect"))
                    .map_or([0.0; 4], |f| ["l", "t", "r", "b"].map(|s| f.pct(s).unwrap_or(0.0).clamp(0.0, 1.0)));
                let track = match path.map(|p| p.get("path").unwrap_or("circle")) {
                    None => Track::Line,
                    Some("circle") => Track::Circle,
                    Some("shape") => Track::Oval,
                    Some(_) => Track::Rect,
                };
                Fill::Gradient {
                    track,
                    stops,
                    angle: lin.and_then(|l| l.num("ang")).unwrap_or(0.0) / 60_000.0,
                    scaled: lin.and_then(|l| l.flag("scaled")).unwrap_or(false),
                    focus,
                    upright,
                }
            }
            "pattFill" => Fill::Pattern {
                name: k.get("prst").unwrap_or("pct50").to_owned(),
                fg: k.kid("fgClr").and_then(|c| cx.of(c)).unwrap_or(Rgba::BLACK),
                bg: k.kid("bgClr").and_then(|c| cx.of(c)).unwrap_or(Rgba::WHITE),
            },
            "blipFill" => self.blip(k, cx, part, hint).unwrap_or(Fill::None),
            _ => return None,
        })
    }

    /// `fillRef` and `bgRef`: a fill of the theme with the colour given here.
    pub fn style_fill(&self, r: &Node, hint: (f64, f64)) -> Option<Fill> {
        let idx = r.num("idx")? as usize;
        if idx == 0 || idx == 1000 {
            return Some(Fill::None);
        }
        self.fill(self.theme.style("fill", idx)?, self.cx().with(self.cx().of(r)), self.theme_part.as_deref(), hint)
    }

    fn style_effects(&self, r: Option<&Node>, turn: f64) -> Effects {
        let read = || {
            let r = r?;
            let s = self.theme.style("effect", r.num("idx")? as usize)?;
            Some(self.effects(s.kid("effectLst"), self.cx().with(self.cx().of(r)), turn))
        };
        read().unwrap_or_default()
    }

    pub fn effects_of(&self, r: Option<&Node>) -> Effects {
        self.style_effects(r, 0.0)
    }

    pub fn effects(&self, l: Option<&Node>, cx: ColorCx, turn: f64) -> Effects {
        let mut e = Effects::default();
        for k in l.into_iter().flat_map(|l| &l.kids) {
            let pt = |a: &str| k.num(a).unwrap_or(0.0) / EMU;
            let shadow = || {
                let color = cx.of(k)?;
                let dir = k.num("dir").unwrap_or(0.0) / 60_000.0 + if k.flag("rotWithShape") == Some(false) { 0.0 } else { turn };
                let (s, c) = dir.to_radians().sin_cos();
                let d = pt("dist");
                let a = k.get("algn").unwrap_or("b");
                let side = |lo: char, hi: char| if a.contains(lo) && a != "ctr" { 0.0 } else if a.contains(hi) && a != "ctr" { 1.0 } else { 0.5 };
                Some(Shadow {
                    blur: pt("blurRad"),
                    shift: (d * c, d * s),
                    scale: (k.pct("sx").unwrap_or(1.0), k.pct("sy").unwrap_or(1.0)),
                    anchor: (side('l', 'r'), side('t', 'b')),
                    color,
                })
            };
            match &*k.name {
                "outerShdw" | "prstShdw" => e.shadow = shadow(),
                "innerShdw" => e.inner = shadow(),
                "glow" => e.glow = cx.of(k).map(|c| (pt("rad"), c)).filter(|g| g.0 > 0.0),
                "softEdge" => e.soft = Some(pt("rad")).filter(|r| *r > 0.0),
                "reflection" => {
                    e.mirror = Some((k.pct("stA").unwrap_or(1.0) as f32, k.pct("endA").unwrap_or(0.0) as f32, k.pct("endPos").unwrap_or(1.0), pt("dist")));
                }
                _ => {}
            }
        }
        e
    }

    /// A line from `ln` elements (the strongest first) over the style of the theme.
    pub fn line(&self, own: &[&Node], style: Option<&Node>) -> Line {
        let cx = self.cx();
        let themed = style.and_then(|r| {
            let i = r.num("idx")? as usize;
            Some((self.theme.style("ln", i)?, cx.with(cx.of(r))))
        });
        let all: Vec<(&Node, ColorCx)> = own.iter().map(|n| (*n, cx)).chain(themed).collect();
        let mut l = Line::none();
        l.w = all.iter().find_map(|(n, _)| n.num("w")).map_or(0.75, |v| (v / EMU).clamp(0.0, 1584.0));
        let Some(fill) = all.iter().find_map(|(n, c)| self.fill_in(n, *c, None, (1.0, 1.0))) else { return l };
        l.fill = fill;
        l.cap = match all.iter().find_map(|(n, _)| n.get("cap")) {
            Some("rnd") => 1,
            Some("sq") => 2,
            _ => 0,
        };
        l.double = all.iter().find_map(|(n, _)| n.get("cmpd")).is_some_and(|c| c != "sng");
        l.join = all.iter().find_map(|(n, _)| n.kids.iter().find_map(|k| ["round", "bevel", "miter"].iter().position(|j| k.is(j)))).unwrap_or(0) as u8;
        let dash = all.iter().find_map(|(n, _)| n.kids.iter().find(|k| k.is("prstDash") || k.is("custDash")));
        if let Some(d) = dash {
            l.dash = if d.is("custDash") {
                d.all("ds").take(32).flat_map(|s| [s.pct("d").unwrap_or(1.0) as f32, s.pct("sp").unwrap_or(1.0) as f32]).collect()
            } else {
                let v: &[f32] = match d.get("val").unwrap_or("solid") {
                    "dot" => &[1.0, 3.0],
                    "sysDot" => &[1.0, 1.0],
                    "dash" => &[4.0, 3.0],
                    "sysDash" => &[3.0, 1.0],
                    "lgDash" => &[8.0, 3.0],
                    "dashDot" => &[4.0, 3.0, 1.0, 3.0],
                    "sysDashDot" => &[3.0, 1.0, 1.0, 1.0],
                    "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
                    "sysDashDotDot" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                    "lgDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
                    _ => &[],
                };
                v.to_vec()
            };
            if l.cap != 0 {
                // Direct2D puts the caps outside of the dashes
                for (i, v) in l.dash.iter_mut().enumerate() {
                    *v = if i % 2 == 0 { (*v - 1.0).max(0.0) } else { *v + 1.0 };
                }
            }
            if l.dash.iter().sum::<f32>() < 0.05 {
                l.dash.clear();
            }
        }
        let tip = |k: &str| {
            let n = all.iter().find_map(|(n, _)| n.kid(k))?;
            let t = match n.get("type")? {
                "triangle" => Tip::Triangle,
                "stealth" => Tip::Stealth,
                "diamond" => Tip::Diamond,
                "oval" => Tip::Oval,
                "arrow" => Tip::Arrow,
                _ => return None,
            };
            let v = |k: &str| match n.get(k) {
                Some("sm") => 2.0,
                Some("lg") => 5.0,
                _ => 3.0,
            };
            Some((t, v("len"), v("w")))
        };
        l.head = tip("headEnd");
        l.tail = tip("tailEnd");
        l
    }

    /// A picture that fills something of `hint` points.
    pub fn blip(&self, n: &Node, cx: ColorCx, part: Option<&Part>, hint: (f64, f64)) -> Option<Fill> {
        let b = n.kid("blip")?;
        // a linked picture lies outside of the file: never fetched
        let name = part?.target(b.get("r:embed")?)?;
        let sides = |k: &str, n: Option<&Node>| n.and_then(|n| n.kid(k)).map_or([0.0; 4], |r| ["l", "t", "r", "b"].map(|s| r.pct(s).unwrap_or(0.0).clamp(-20.0, 20.0)));
        let crop = sides("srcRect", Some(n));
        let place = sides("fillRect", n.kid("stretch"));
        let tile = n.kid("tile").map(|t| {
            let a = t.get("algn").unwrap_or("tl");
            let side = |lo: char, hi: char| if a == "ctr" { 0.5 } else if a.contains(lo) { 0.0 } else if a.contains(hi) { 1.0 } else { 0.5 };
            let f = t.get("flip").unwrap_or("none");
            Tile {
                shift: (t.num("tx").unwrap_or(0.0) / EMU, t.num("ty").unwrap_or(0.0) / EMU),
                scale: (t.pct("sx").unwrap_or(1.0), t.pct("sy").unwrap_or(1.0)),
                flip: (f.contains('x'), f.contains('y')),
                anchor: (side('l', 'r'), side('t', 'b')),
            }
        });
        let want = if tile.is_some() {
            (4096.0, 4096.0)
        } else {
            let k = |a: f64, b: f64| (1.0 - a - b).max(0.01);
            (hint.0 * k(place[0], place[2]) / k(crop[0], crop[2]) * self.scale, hint.1 * k(place[1], place[3]) / k(crop[1], crop[3]) * self.scale)
        };
        let mut pix = self.deck.image(&mut self.pkg.borrow_mut(), &self.kit, name, want)?;
        let mut alpha = 1.0;
        let mut how = Vec::new();
        for k in &b.kids {
            match &*k.name {
                "alphaModFix" => alpha = k.pct("amt").unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                "grayscl" => how.push(Recolor::Gray),
                "biLevel" => how.push(Recolor::BlackWhite(k.pct("thresh").unwrap_or(0.5) as f32)),
                "lum" => how.push(Recolor::Lum(k.pct("bright").unwrap_or(0.0) as f32, k.pct("contrast").unwrap_or(0.0).clamp(-1.0, 1.0) as f32)),
                "duotone" => {
                    if let (Some(a), Some(z)) = (cx.nth(k, 0), cx.nth(k, 1)) {
                        how.push(Recolor::Duo(a, z));
                    }
                }
                "clrChange" => {
                    if let (Some(a), Some(z)) = (k.kid("clrFrom").and_then(|c| cx.of(c)), k.kid("clrTo").and_then(|c| cx.of(c))) {
                        how.push(Recolor::Change(a, z));
                    }
                }
                _ => {}
            }
        }
        if !how.is_empty() {
            let mut p = Pix { w: pix.w, h: pix.h, data: pix.data.clone(), pt: pix.pt };
            recolor(&mut p, &how);
            pix = Arc::new(p);
        }
        Some(Fill::Picture { pix, crop, place, tile, alpha })
    }

    fn frame(&self, c: &Canvas, n: &'a Node, g: &Group, p: &'a Part, own: bool) {
        let chain = self.chain(n, p, own);
        let x = n.kid("xfrm").filter(|x| x.kid("ext").is_some()).or_else(|| chain.iter().skip(1).find_map(|k| k.0.path(&["spPr", "xfrm"])));
        let Some(b) = x.and_then(|x| self.place(x, g)) else { return };
        let Some(d) = n.path(&["graphic", "graphicData"]) else { return };
        if let Some(t) = d.kid("tbl") {
            return super::table::draw(self, c, t, &b, p);
        }
        if let Some(id) = d.kid("chart").and_then(|k| k.get("r:id")) {
            if let Some(part) = p.target(id).and_then(|t| self.part(t)) {
                super::chart::draw(self, c, &part, &b);
            }
            return;
        }
        if let Some(r) = d.kid("relIds") {
            self.diagram(c, r, &b, p);
            return;
        }
        // an object of another program: the picture it left
        if let Some(pic) = d.find("pic") {
            if let Some(f) = pic.kid("blipFill").and_then(|f| self.blip(f, self.cx(), Some(p), (b.w, b.h))) {
                c.place(b.m);
                paint(c, &geom::rect(b.w, b.h).paths, &f, &Line::none(), [0.0, 0.0, b.w, b.h], 0.0);
            }
        }
    }

    /// SmartArt: PowerPoint keeps beside its data a drawing of ordinary shapes.
    fn diagram(&self, c: &Canvas, r: &Node, b: &Place, p: &Part) {
        if self.nested > 3 {
            return;
        }
        let mut name = None;
        if let Some(d) = r.get("r:dm").and_then(|i| p.target(i)).and_then(|t| self.part(t)) {
            name = d.root.find("dataModelExt").and_then(|e| p.target(e.get("relId")?)).map(str::to_owned);
        }
        let name = name.or_else(|| p.by_kind("diagramDrawing").map(str::to_owned));
        let Some(d) = name.and_then(|n| self.part(&n)) else {
            // files of 2007 have only the data: at least the words, in boxes
            if let Some(d) = r.get("r:dm").and_then(|i| p.target(i)).and_then(|t| self.part(t)) {
                self.words(c, &d, b);
            }
            return;
        };
        let Some(t) = d.root.kid("spTree") else { return };
        let g = Group { m: b.m, sx: 1.0 / EMU, sy: 1.0 / EMU, ox: 0.0, oy: 0.0, turn: b.turn, fill: None };
        // the drawing lives only here, the rest of the slide longer: a show of its own with shorter borrows
        let s = Show {
            deck: self.deck,
            pkg: RefCell::new(match Package::open(&self.deck.bytes) {
                Ok(p) => p,
                Err(_) => return,
            }),
            kit: self.kit.clone(),
            fonts: self.fonts.clone(),
            theme: self.theme,
            theme_part: self.theme_part.clone(),
            map: self.map,
            slide: self.slide,
            layout: self.layout,
            master: self.master,
            number: self.number,
            until: self.until,
            scale: self.scale,
            count: Cell::new(self.count.get()),
            excel: self.excel,
            nested: self.nested + 1,
        };
        s.shapes(c, t, &g, &d, false, 0);
        self.count.set(s.count.get());
    }
}

/// The nodes under a node of a diagram, in their order.
fn children<'n>(m: &'n Node, id: &str) -> Vec<&'n Node> {
    let mut l: Vec<(f64, &str)> = m
        .kid("cxnLst")
        .into_iter()
        .flat_map(|l| l.all("cxn"))
        .filter(|c| c.get("type").is_none_or(|t| t == "parOf") && c.get("srcId") == Some(id))
        .filter_map(|c| Some((c.num("srcOrd").unwrap_or(0.0), c.get("destId")?)))
        .collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all = m.kid("ptLst");
    l.into_iter().filter_map(|(_, i)| all?.all("pt").find(|p| p.get("modelId") == Some(i))).take(200).collect()
}

impl Show<'_> {
    fn words(&self, c: &Canvas, d: &Part, b: &Place) {
        let m = &d.root;
        let Some(top) = m.kid("ptLst").and_then(|l| l.all("pt").find(|p| p.get("type") == Some("doc"))).and_then(|p| p.get("modelId")) else { return };
        let mut nodes = children(m, top);
        // one box over the others: a head of a tree
        let mut head = None;
        if nodes.len() == 1 {
            let under = nodes[0].get("modelId").map(|i| children(m, i)).unwrap_or_default();
            if !under.is_empty() {
                head = Some(nodes[0]);
                nodes = under;
            }
        }
        if nodes.is_empty() || nodes.len() > 60 {
            return;
        }
        let cols = if b.w > b.h { nodes.len().min(4) } else { (nodes.len() as f64).sqrt().ceil() as usize };
        let rows = nodes.len().div_ceil(cols) + usize::from(head.is_some());
        let gap = 8.0f64.min(b.w * 0.02);
        let (w, h) = ((b.w - gap * (cols - 1) as f64) / cols as f64, (b.h - gap * (rows - 1) as f64) / rows as f64);
        let mut boxes: Vec<(&Node, Rect, bool)> = head.map(|n| (n, [0.0, 0.0, b.w, h], false)).into_iter().collect();
        let first = usize::from(head.is_some());
        boxes.extend(nodes.iter().enumerate().map(|(i, n)| {
            let (x, y) = ((w + gap) * (i % cols) as f64, (h + gap) * (i / cols + first) as f64);
            (*n, [x, y, x + w, y + h], true)
        }));
        for (n, r, deep) in boxes {
            c.place(b.m);
            let g = super::presets::shape("roundRect", std::collections::HashMap::from([("adj".to_owned(), 10_000.0)]), r[2] - r[0], r[3] - r[1]);
            c.place(Mat::shift(r[0], r[1]).then(b.m));
            paint(c, &g.paths, &Fill::Solid(self.cx().scheme("accent1").unwrap_or(Rgba::BLACK)), &Line::none(), [0.0, 0.0, r[2] - r[0], r[3] - r[1]], 0.0);
            let base = Base { color: self.cx().scheme("lt1"), size: Some(20.0), ..Base::default() };
            let mut text: Vec<Para> = n.kid("t").map(|t| self.paras(t, &base, d)).unwrap_or_default();
            if deep {
                for k in n.get("modelId").map(|i| children(m, i)).unwrap_or_default() {
                    text.extend(k.kid("t").map(|t| self.paras(t, &Base { size: Some(15.0), ..base.clone() }, d)).unwrap_or_default());
                }
            }
            text.iter_mut().for_each(|p| p.props.align = Align::Center);
            let (iw, ih) = (r[2] - r[0] - 8.0, r[3] - r[1] - 6.0);
            let block = [1.0, 0.8, 0.65, 0.5, 0.4, 0.3].iter().map(|k| self.fonts.layout(&text, iw.max(1.0), Fit { wrap: true, scale: *k, reduce: 0.0 })).find(|l| l.height <= ih);
            if let Some(l) = block {
                c.place(b.text);
                self.fonts.draw(c, &l, [r[0] + 4.0, r[1] + 3.0 + (ih - l.height) / 2.0], 0.0);
            }
        }
    }
}

enum Mark {
    None,
    Char(String),
    Number(String, i64),
    Picture(Fill),
}

pub fn align(a: &str) -> Align {
    match a {
        "ctr" => Align::Center,
        "r" => Align::Right,
        "just" | "justLow" | "dist" | "thaiDist" => Align::Justify,
        _ => Align::Left,
    }
}

/// Lines flow into the next column when the box is full.
fn columns(b: &mut Block, cols: usize, step: f64, h: f64) {
    let (mut col, mut top) = (0, 0.0);
    let mut deepest = 0.0f64;
    for r in &mut b.rows {
        if r.y + r.h - top > h + 0.5 && col + 1 < cols && r.y > top {
            col += 1;
            top = r.y;
        }
        r.shift(step * col as f64, -top);
        deepest = deepest.max(r.y + r.h);
    }
    b.height = deepest;
}

/// The number of a list as its kind wants it.
fn number(kind: &str, v: i64) -> String {
    let (what, tail) = if let Some(k) = kind.strip_suffix("ParenBoth") {
        (k, 2)
    } else if let Some(k) = kind.strip_suffix("ParenR") {
        (k, 1)
    } else if let Some(k) = kind.strip_suffix("Period") {
        (k, 3)
    } else {
        (kind.strip_suffix("Plain").unwrap_or(kind), 0)
    };
    let v = v.clamp(0, 1_000_000);
    let s = match what {
        "alphaLc" | "alphaUc" => {
            // a…z, aa, bb…
            let i = (v - 1).max(0);
            let c = char::from(if what == "alphaLc" { b'a' } else { b'A' } + (i % 26) as u8);
            c.to_string().repeat((i / 26 + 1).min(20) as usize)
        }
        "romanLc" => roman(v).to_lowercase(),
        "romanUc" => roman(v),
        w if w.starts_with("circleNum") && (1..=20).contains(&v) => char::from_u32(0x245F + v as u32).map(String::from).unwrap_or_default(),
        _ => v.to_string(),
    };
    match tail {
        1 => format!("{s})"),
        2 => format!("({s})"),
        3 => format!("{s}."),
        _ => s,
    }
}

fn roman(mut v: i64) -> String {
    if !(1..=4000).contains(&v) {
        return v.to_string();
    }
    let mut s = String::new();
    for (n, r) in [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
        while v >= n {
            s += r;
            v -= n;
        }
    }
    s
}

/// A formula in one line: only its letters. Usually it is replaced by a picture before it comes to this.
fn math(n: &Node) -> String {
    let mut s = String::new();
    fn walk(n: &Node, s: &mut String) {
        if n.is("t") {
            s.push_str(&n.text);
        }
        n.kids.iter().for_each(|k| walk(k, s));
    }
    walk(n, &mut s);
    s
}

/// The text of a tree of shapes, a paragraph in a line.
#[cfg(test)]
pub fn plain(n: &Node, out: &mut String, only: Option<&str>) {
    for k in &n.kids {
        if only.is_some() && k.is("sp") && ph(k).map(sort_of) != only {
            continue;
        }
        if k.is("p") {
            for r in &k.kids {
                match &*r.name {
                    "r" | "fld" => out.push_str(r.kid("t").map_or("", |t| &t.text)),
                    "br" => out.push('\n'),
                    "m" | "oMathPara" | "oMath" => out.push_str(&math(r)),
                    _ => {}
                }
            }
            out.push('\n');
        } else {
            plain(k, out, only);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_lists() {
        assert_eq!(number("arabicPeriod", 3), "3.");
        assert_eq!(number("alphaLcParenR", 28), "bb)");
        assert_eq!(number("romanUcParenBoth", 14), "(XIV)");
        assert_eq!(number("circleNumWdWhitePlain", 2), "②");
    }
}
