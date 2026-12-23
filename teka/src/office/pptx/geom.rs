//! Outlines of shapes: the formula language of DrawingML (`gdLst`, `pathLst`), used both by shapes drawn by hand
//! (`custGeom`) and by the ready-made ones (`presets.rs`, written in a short form of the same language).

use super::dom::Node;
use super::presets;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move([f64; 2]),
    Line([f64; 2]),
    Cubic([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    None,
    Norm,
    Lighten,
    LightenLess,
    Darken,
    DarkenLess,
}

#[derive(Clone, Debug)]
pub struct Path {
    pub cmds: Vec<Cmd>,
    pub fill: Shade,
    pub stroke: bool,
}

#[derive(Clone, Debug)]
pub struct Geom {
    pub paths: Vec<Path>,
    /// Where the text goes: left, top, right, bottom.
    pub text: [f64; 4],
}

const FULL: f64 = 21_600_000.0;
const MAX_CMDS: usize = 400_000;

/// The values of formulas. Angles are in 60000ths of a degree, as in the files.
pub struct Guides {
    vals: HashMap<String, f64>,
    /// Adjustments of the shape win over the defaults with the same names.
    fixed: HashMap<String, f64>,
}

impl Guides {
    pub fn new(w: f64, h: f64, adj: HashMap<String, f64>) -> Guides {
        let mut v = HashMap::with_capacity(96);
        let ss = w.min(h);
        let mut put = |k: &str, x: f64| {
            v.insert(k.to_owned(), x);
        };
        for (k, x) in [("w", w), ("h", h), ("l", 0.0), ("t", 0.0), ("r", w), ("b", h), ("hc", w / 2.0), ("vc", h / 2.0), ("ss", ss), ("ls", w.max(h))] {
            put(k, x);
        }
        for d in [2, 3, 4, 5, 6, 8, 10, 12, 16, 32] {
            put(&format!("wd{d}"), w / f64::from(d));
            put(&format!("hd{d}"), h / f64::from(d));
            put(&format!("ssd{d}"), ss / f64::from(d));
        }
        for (k, n) in [("cd2", 180.0), ("cd4", 90.0), ("cd8", 45.0), ("3cd4", 270.0), ("3cd8", 135.0), ("5cd8", 225.0), ("7cd8", 315.0)] {
            put(k, n * 60_000.0);
        }
        Guides { vals: v, fixed: adj }
    }

    pub fn get(&self, s: &str) -> f64 {
        // numbers are more frequent than names; “3cd4” is not a number
        match self.vals.get(s) {
            Some(v) => *v,
            None => s.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0),
        }
    }

    pub fn default(&mut self, name: &str, v: f64) {
        let v = self.fixed.get(name).copied().unwrap_or(v);
        self.vals.insert(name.to_owned(), v);
    }

    pub fn set(&mut self, name: &str, f: &str) {
        let mut p = f.split_ascii_whitespace();
        let op = p.next().unwrap_or("");
        let mut arg = || p.next().map_or(0.0, |s| self.get(s));
        let (x, y, z) = (arg(), arg(), arg());
        let rad = |a: f64| (a / 60_000.0).to_radians();
        let deg = |a: f64| a.to_degrees() * 60_000.0;
        let v = match op {
            "val" => x,
            "*/" => x * y / z,
            "+-" => x + y - z,
            "+/" => (x + y) / z,
            "?:" => {
                if x > 0.0 {
                    y
                } else {
                    z
                }
            }
            "abs" => x.abs(),
            "at2" => deg(y.atan2(x)),
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * rad(y).cos(),
            "sin" => x * rad(y).sin(),
            "tan" => x * rad(y).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" => {
                if y < x {
                    x
                } else if y > z {
                    z
                } else {
                    y
                }
            }
            "sqrt" => x.max(0.0).sqrt(),
            _ => 0.0,
        };
        let v = if v.is_finite() { v.clamp(-1e13, 1e13) } else { 0.0 };
        self.vals.insert(name.to_owned(), v);
    }
}

/// Collects a path in points of the shape: scales, and turns arcs and quadratic curves into cubic ones.
pub struct Pen {
    pub cmds: Vec<Cmd>,
    sx: f64,
    sy: f64,
    at: [f64; 2],
    start: [f64; 2],
}

impl Pen {
    pub fn new(sx: f64, sy: f64) -> Pen {
        Pen { cmds: Vec::new(), sx, sy, at: [0.0; 2], start: [0.0; 2] }
    }

    fn out(&self, p: [f64; 2]) -> [f64; 2] {
        [p[0] * self.sx, p[1] * self.sy]
    }

    pub fn go(&mut self, x: f64, y: f64) {
        self.at = [x, y];
        self.start = self.at;
        self.cmds.push(Cmd::Move(self.out(self.at)));
    }

    pub fn line(&mut self, x: f64, y: f64) {
        self.at = [x, y];
        self.cmds.push(Cmd::Line(self.out(self.at)));
    }

    pub fn cubic(&mut self, a: [f64; 2], b: [f64; 2], c: [f64; 2]) {
        self.at = c;
        self.cmds.push(Cmd::Cubic(self.out(a), self.out(b), self.out(c)));
    }

    pub fn quad(&mut self, c: [f64; 2], e: [f64; 2]) {
        let s = self.at;
        let m = |p: [f64; 2]| [p[0] + (c[0] - p[0]) * 2.0 / 3.0, p[1] + (c[1] - p[1]) * 2.0 / 3.0];
        self.cubic(m(s), m(e), e);
    }

    /// `st` and `sw` in 60000ths of a degree. The start angle is the one seen from the centre, not the parameter of
    /// the ellipse.
    pub fn arc(&mut self, wr: f64, hr: f64, st: f64, sw: f64) {
        let (wr, hr) = (wr.abs(), hr.abs());
        let sw = sw.clamp(-FULL, FULL);
        let param = |a: f64| {
            let r = (a / 60_000.0).to_radians();
            if wr <= 0.0 || hr <= 0.0 {
                return r;
            }
            let p = (wr * r.sin()).atan2(hr * r.cos());
            // the same turn as the angle itself
            p + ((r - p) / std::f64::consts::TAU).round() * std::f64::consts::TAU
        };
        let (a, b) = (param(st), param(st + sw));
        let c = [self.at[0] - wr * a.cos(), self.at[1] - hr * a.sin()];
        let n = (((b - a).abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).clamp(1, 5);
        let d = (b - a) / n as f64;
        let k = 4.0 / 3.0 * (d / 4.0).tan();
        for i in 0..n {
            let (p, q) = (a + d * i as f64, a + d * (i + 1) as f64);
            let on = |t: f64| [c[0] + wr * t.cos(), c[1] + hr * t.sin()];
            let (s, e) = (on(p), on(q));
            let c1 = [s[0] - k * wr * p.sin(), s[1] + k * hr * p.cos()];
            let c2 = [e[0] + k * wr * q.sin(), e[1] - k * hr * q.cos()];
            self.cubic(c1, c2, e);
        }
    }

    pub fn close(&mut self) {
        self.at = self.start;
        self.cmds.push(Cmd::Close);
    }
}

pub fn shade_of(s: Option<&str>) -> Shade {
    match s {
        Some("none") => Shade::None,
        Some("lighten") => Shade::Lighten,
        Some("lightenLess") => Shade::LightenLess,
        Some("darken") => Shade::Darken,
        Some("darkenLess") => Shade::DarkenLess,
        _ => Shade::Norm,
    }
}

/// The adjustments written in the file: `<a:gd name="adj1" fmla="val 25000"/>`.
pub fn adjustments(n: &Node) -> HashMap<String, f64> {
    let mut m = HashMap::new();
    if let Some(l) = n.kid("avLst") {
        for g in l.all("gd").take(64) {
            if let (Some(k), Some(v)) = (g.get("name"), g.get("fmla").and_then(|f| f.trim().strip_prefix("val")).and_then(|v| v.trim().parse::<f64>().ok())) {
                if v.is_finite() {
                    m.insert(k.to_owned(), v);
                }
            }
        }
    }
    m
}

/// `prstGeom` or `custGeom` for a box of this size (in points).
pub fn read(n: &Node, w: f64, h: f64) -> Geom {
    if n.is("custGeom") {
        custom(n, w, h)
    } else {
        presets::shape(n.get("prst").unwrap_or("rect"), adjustments(n), w, h)
    }
}

pub fn rect(w: f64, h: f64) -> Geom {
    let mut p = Pen::new(1.0, 1.0);
    p.go(0.0, 0.0);
    p.line(w, 0.0);
    p.line(w, h);
    p.line(0.0, h);
    p.close();
    Geom { paths: vec![Path { cmds: p.cmds, fill: Shade::Norm, stroke: true }], text: [0.0, 0.0, w, h] }
}

fn custom(n: &Node, w: f64, h: f64) -> Geom {
    // the formulas count in EMU; a path has a grid of its own
    const EMU: f64 = 12_700.0;
    let mut g = Guides::new(w * EMU, h * EMU, HashMap::new());
    for list in ["avLst", "gdLst"] {
        for d in n.kid(list).into_iter().flat_map(|l| l.all("gd")).take(20_000) {
            if let (Some(k), Some(f)) = (d.get("name"), d.get("fmla")) {
                g.set(k, f);
            }
        }
    }
    let mut paths = Vec::new();
    let mut count = 0;
    for p in n.kid("pathLst").into_iter().flat_map(|l| l.all("path")) {
        let (pw, ph) = (p.num("w").unwrap_or(0.0), p.num("h").unwrap_or(0.0));
        let sx = if pw > 0.0 { w / pw } else { 1.0 / EMU };
        let sy = if ph > 0.0 { h / ph } else { 1.0 / EMU };
        let mut pen = Pen::new(sx, sy);
        for c in &p.kids {
            count += 1;
            if count > MAX_CMDS {
                break;
            }
            let pts: Vec<[f64; 2]> = c.all("pt").take(3).map(|q| [q.get("x").map_or(0.0, |s| g.get(s)), q.get("y").map_or(0.0, |s| g.get(s))]).collect();
            // a path must begin somewhere
            if pen.cmds.is_empty() && !c.is("moveTo") {
                pen.go(0.0, 0.0);
            }
            match (&*c.name, &pts[..]) {
                ("moveTo", [a]) => pen.go(a[0], a[1]),
                ("lnTo", [a]) => pen.line(a[0], a[1]),
                ("quadBezTo", [a, b]) => pen.quad(*a, *b),
                ("cubicBezTo", [a, b, c]) => pen.cubic(*a, *b, *c),
                ("arcTo", _) => {
                    let v = |k: &str| c.get(k).map_or(0.0, |s| g.get(s));
                    pen.arc(v("wR"), v("hR"), v("stAng"), v("swAng"));
                }
                ("close", _) => pen.close(),
                _ => {}
            }
        }
        paths.push(Path { cmds: pen.cmds, fill: shade_of(p.get("fill")), stroke: p.flag("stroke").unwrap_or(true) });
    }
    let mut text = [0.0, 0.0, w, h];
    if let Some(r) = n.kid("rect") {
        for (i, k) in ["l", "t", "r", "b"].iter().enumerate() {
            if let Some(v) = r.get(k) {
                text[i] = g.get(v) / EMU;
            }
        }
        if text[2] <= text[0] || text[3] <= text[1] {
            text = [0.0, 0.0, w, h];
        }
    }
    Geom { paths, text }
}

/// Bounds of the points (curves stay inside the hull of theirs).
pub fn bounds(paths: &[Path]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    let mut add = |p: &[f64; 2]| {
        let r = b.get_or_insert([p[0], p[1], p[0], p[1]]);
        *r = [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])];
    };
    for c in paths.iter().flat_map(|p| &p.cmds) {
        match c {
            Cmd::Move(p) | Cmd::Line(p) => add(p),
            Cmd::Cubic(p, q, r) => [p, q, r].into_iter().for_each(&mut add),
            Cmd::Close => {}
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas() {
        let mut g = Guides::new(200.0, 100.0, HashMap::from([("adj".into(), 60_000.0)]));
        g.default("adj", 16_667.0);
        g.set("a", "pin 0 adj 50000");
        g.set("x", "*/ ss a 100000");
        assert_eq!((g.get("a"), g.get("x"), g.get("3cd4")), (50_000.0, 50.0, 16_200_000.0));
        g.set("bad", "*/ 1 1 0");
        assert_eq!(g.get("bad"), 0.0);
    }

    #[test]
    fn arcs_end_where_they_should() {
        let mut p = Pen::new(1.0, 1.0);
        p.go(0.0, 50.0);
        p.arc(100.0, 50.0, 10_800_000.0, 5_400_000.0);
        assert!((p.at[0] - 100.0).abs() < 1e-6 && p.at[1].abs() < 1e-6, "{:?}", p.at);
        p.arc(100.0, 50.0, 16_200_000.0, FULL);
        assert!((p.at[0] - 100.0).abs() < 1e-6 && p.at[1].abs() < 1e-6, "{:?}", p.at);
    }

    #[test]
    fn hand_drawn() {
        let n = Node::parse(
            b"<a:custGeom><a:gdLst><a:gd name='m' fmla='*/ w 1 2'/></a:gdLst><a:rect l='0' t='0' r='m' b='b'/><a:pathLst><a:path w='100' h='100'><a:moveTo><a:pt x='0' y='0'/></a:moveTo><a:lnTo><a:pt x='100' y='50'/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>",
        )
        .unwrap();
        let g = read(&n, 20.0, 10.0);
        assert_eq!(g.paths[0].cmds, [Cmd::Move([0.0, 0.0]), Cmd::Line([20.0, 5.0]), Cmd::Close]);
        assert_eq!(g.text, [0.0, 0.0, 10.0, 10.0]);
    }
}
