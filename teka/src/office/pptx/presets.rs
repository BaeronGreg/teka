//! The ready-made shapes. A line of `TABLE`: name | defaults of the adjustments | formulas | text box | paths.
//! Paths: M move, L line, A arc (radii, start, sweep), Q and C curves, Z close; in braces — the grid of the path
//! (`w=`, `h=`), its shade (`f=`) and “no outline” (`s=0`). Shapes that are others turned over come from `turned`.

use super::geom::{bounds, rect, shade_of, Cmd, Geom, Guides, Path, Pen, Shade};
use std::collections::HashMap;

type Adj = HashMap<String, f64>;

pub fn shape(name: &str, adj: Adj, w: f64, h: f64) -> Geom {
    if let Some((base, how)) = turned(name) {
        let swap = how.contains('t');
        let g = if swap { shape(base, adj, h, w) } else { shape(base, adj, w, h) };
        return turn(g, how, w, h);
    }
    if let Some(l) = table().get(name) {
        return build(l, adj, w, h);
    }
    if let Some(g) = coded(name, &adj, w, h) {
        return g;
    }
    rect(w, h)
}

/// x, y — mirrored, t — the axes swapped (first).
fn turned(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "leftArrow" => ("rightArrow", "x"),
        "downArrow" => ("rightArrow", "t"),
        "upArrow" => ("rightArrow", "ty"),
        "upDownArrow" => ("leftRightArrow", "t"),
        "leftArrowCallout" => ("rightArrowCallout", "x"),
        "downArrowCallout" => ("rightArrowCallout", "t"),
        "upArrowCallout" => ("rightArrowCallout", "ty"),
        "upDownArrowCallout" => ("leftRightArrowCallout", "t"),
        "curvedLeftArrow" => ("curvedRightArrow", "x"),
        "curvedDownArrow" => ("curvedRightArrow", "t"),
        "curvedUpArrow" => ("curvedRightArrow", "ty"),
        "rightBracket" => ("leftBracket", "x"),
        "rightBrace" => ("leftBrace", "x"),
        "ribbon2" => ("ribbon", "y"),
        "ellipseRibbon2" => ("ellipseRibbon", "y"),
        "horizontalScroll" => ("verticalScroll", "t"),
        "actionButtonForwardNext" => ("actionButtonBackPrevious", "x"),
        "actionButtonEnd" => ("actionButtonBeginning", "x"),
        "lineInv" => ("line", "y"),
        _ => return None,
    })
}

fn turn(mut g: Geom, how: &str, w: f64, h: f64) -> Geom {
    let map = |p: [f64; 2]| {
        let [mut x, mut y] = if how.contains('t') { [p[1], p[0]] } else { p };
        if how.contains('x') {
            x = w - x;
        }
        if how.contains('y') {
            y = h - y;
        }
        [x, y]
    };
    for c in g.paths.iter_mut().flat_map(|p| &mut p.cmds) {
        *c = match *c {
            Cmd::Move(p) => Cmd::Move(map(p)),
            Cmd::Line(p) => Cmd::Line(map(p)),
            Cmd::Cubic(a, b, c) => Cmd::Cubic(map(a), map(b), map(c)),
            Cmd::Close => Cmd::Close,
        };
    }
    let (a, b) = (map([g.text[0], g.text[1]]), map([g.text[2], g.text[3]]));
    g.text = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
    g
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: std::sync::OnceLock<HashMap<&'static str, &'static str>> = std::sync::OnceLock::new();
    T.get_or_init(|| TABLE.iter().filter_map(|l| l.split_once('|').map(|(n, _)| (n.trim(), *l))).collect())
}

fn build(line: &str, adj: Adj, w: f64, h: f64) -> Geom {
    let mut parts = line.split('|').skip(1);
    let mut g = Guides::new(w, h, adj);
    let mut it = parts.next().unwrap_or("").split_ascii_whitespace();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        g.default(k, v.parse().unwrap_or(0.0));
    }
    for f in parts.next().unwrap_or("").split(';') {
        if let Some((k, f)) = f.trim().split_once(' ') {
            g.set(k, f);
        }
    }
    let text = parts.next().unwrap_or("").trim();
    let paths: Vec<Path> = parts.map(|p| path(&g, p, w, h)).collect();
    let text = match text {
        "" => [0.0, 0.0, w, h],
        "bbox" => bounds(&paths).unwrap_or([0.0, 0.0, w, h]),
        t => {
            let mut r = [0.0, 0.0, w, h];
            for (i, k) in t.split_ascii_whitespace().take(4).enumerate() {
                r[i] = g.get(k);
            }
            r
        }
    };
    Geom { paths, text }
}

fn path(g: &Guides, src: &str, w: f64, h: f64) -> Path {
    let (mut fill, mut stroke, mut sx, mut sy) = (Shade::Norm, true, 1.0, 1.0);
    let mut src = src.trim();
    if let Some((opts, rest)) = src.strip_prefix('{').and_then(|s| s.split_once('}')) {
        for o in opts.split_ascii_whitespace() {
            match o.split_once('=') {
                Some(("w", v)) => sx = w / v.parse().unwrap_or(1.0),
                Some(("h", v)) => sy = h / v.parse().unwrap_or(1.0),
                Some(("f", v)) => fill = shade_of(Some(v)),
                Some(("s", _)) => stroke = false,
                _ => {}
            }
        }
        src = rest;
    }
    let mut pen = Pen::new(sx, sy);
    let mut t = src.split_ascii_whitespace();
    while let Some(op) = t.next() {
        let mut v = || t.next().map_or(0.0, |s| g.get(s));
        match op {
            "M" => pen.go(v(), v()),
            "L" => pen.line(v(), v()),
            "A" => pen.arc(v(), v(), v(), v()),
            "Q" => pen.quad([v(), v()], [v(), v()]),
            "C" => pen.cubic([v(), v()], [v(), v()], [v(), v()]),
            // a whole ellipse: centre and radii
            "E" => {
                let (x, y, a, b) = (v(), v(), v(), v());
                pen.go(x - a, y);
                pen.arc(a, b, 10_800_000.0, 21_600_000.0);
                pen.close();
            }
            "Z" => pen.close(),
            _ => {}
        }
    }
    Path { cmds: pen.cmds, fill, stroke }
}

/// Families that are easier to count than to write down.
fn coded(name: &str, adj: &Adj, w: f64, h: f64) -> Option<Geom> {
    let a = |k: &str, d: f64| adj.get(k).copied().unwrap_or(d);
    let ss = w.min(h);
    if let Some(n) = name.strip_prefix("star").and_then(|n| n.parse::<usize>().ok()) {
        let (d, hf, vf) = match n {
            4 => (12_500.0, 1e5, 1e5),
            5 => (19_098.0, 105_146.0, 110_557.0),
            6 => (28_868.0, 115_470.0, 1e5),
            7 => (34_601.0, 102_572.0, 105_210.0),
            10 => (42_533.0, 105_146.0, 1e5),
            _ => (37_500.0, 1e5, 1e5),
        };
        return (n <= 64).then(|| star(n, a("adj", d), a("hf", hf), a("vf", vf), w, h));
    }
    let corners = |v: [(bool, f64); 4]| Some(cut_corners(v.map(|(r, k)| (r, ss * k.clamp(0.0, 50_000.0) / 1e5)), w, h));
    match name {
        "round1Rect" => corners([(true, 0.0), (true, a("adj", 16_667.0)), (true, 0.0), (true, 0.0)]),
        "round2SameRect" => {
            let (p, q) = (a("adj1", 16_667.0), a("adj2", 0.0));
            corners([(true, p), (true, p), (true, q), (true, q)])
        }
        "round2DiagRect" => {
            let (p, q) = (a("adj1", 16_667.0), a("adj2", 0.0));
            corners([(true, p), (true, q), (true, p), (true, q)])
        }
        "snip1Rect" => corners([(false, 0.0), (false, a("adj", 16_667.0)), (false, 0.0), (false, 0.0)]),
        "snip2SameRect" => {
            let (p, q) = (a("adj1", 16_667.0), a("adj2", 0.0));
            corners([(false, p), (false, p), (false, q), (false, q)])
        }
        "snip2DiagRect" => {
            let (p, q) = (a("adj1", 0.0), a("adj2", 16_667.0));
            corners([(false, p), (false, q), (false, p), (false, q)])
        }
        "snipRoundRect" => corners([(true, a("adj1", 16_667.0)), (false, a("adj2", 16_667.0)), (true, 0.0), (true, 0.0)]),
        "circularArrow" | "leftCircularArrow" | "leftRightCircularArrow" => Some(circular(name, adj, w, h)),
        "gear6" => Some(gear(6, a("adj1", 15_000.0), w, h)),
        "gear9" => Some(gear(9, a("adj1", 10_000.0), w, h)),
        _ => callout(name, adj, w, h),
    }
}

fn single(pen: Pen, text: [f64; 4]) -> Geom {
    Geom { paths: vec![Path { cmds: pen.cmds, fill: Shade::Norm, stroke: true }], text }
}

fn star(n: usize, adj: f64, hf: f64, vf: f64, w: f64, h: f64) -> Geom {
    let (rx, ry) = (w / 2.0 * hf / 1e5, h / 2.0 * vf / 1e5);
    let k = adj.clamp(0.0, 50_000.0) / 50_000.0;
    let (cx, cy) = (w / 2.0, h / 2.0 * vf / 1e5);
    let mut p = Pen::new(1.0, 1.0);
    let step = std::f64::consts::PI / n as f64;
    let on = |i: usize| {
        let a = step * i as f64 - std::f64::consts::FRAC_PI_2;
        let k = if i % 2 == 0 { 1.0 } else { k };
        [cx + rx * k * a.cos(), cy + ry * k * a.sin()]
    };
    for i in 0..2 * n {
        let q = on(i);
        if i == 0 {
            p.go(q[0], q[1]);
        } else {
            p.line(q[0], q[1]);
        }
    }
    p.close();
    let (ix, iy) = (rx * k, ry * k);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let text = match n {
        5 => [on(9)[0].min(on(7)[0]), on(1)[1], on(3)[0].max(on(1)[0]), cy + iy],
        6 => [cx - ix, cy - iy / 2.0, cx + ix, cy + iy / 2.0],
        7 => [on(11)[0], on(1)[1], on(3)[0], on(5)[1]],
        10 => [on(17)[0], on(17)[1], on(3)[0], on(7)[1]],
        _ => [cx - ix * d, cy - iy * d, cx + ix * d, cy + iy * d],
    };
    single(p, text)
}

/// A rectangle with its corners (from the top left one, clockwise) rounded — true — or cut off.
fn cut_corners(c: [(bool, f64); 4], w: f64, h: f64) -> Geom {
    let mut p = Pen::new(1.0, 1.0);
    let q = 5_400_000.0;
    let turn = |p: &mut Pen, i: usize, x: f64, y: f64| {
        let (round, r) = c[i];
        if r <= 0.0 {
        } else if round {
            p.arc(r, r, 10_800_000.0 + q * i as f64, q);
        } else {
            p.line(x, y);
        }
    };
    p.go(0.0, c[0].1);
    turn(&mut p, 0, c[0].1, 0.0);
    p.line(w - c[1].1, 0.0);
    turn(&mut p, 1, w, c[1].1);
    p.line(w, h - c[2].1);
    turn(&mut p, 2, w - c[2].1, h);
    p.line(c[3].1, h);
    turn(&mut p, 3, 0.0, h - c[3].1);
    p.close();
    let inset = |(round, r): (bool, f64)| r * if round { 0.292_89 } else { 0.5 };
    let (tl, tr, br, bl) = (inset(c[0]), inset(c[1]), inset(c[2]), inset(c[3]));
    // one cut corner moves only its own sides
    single(p, [tl.max(bl), tl.max(tr), w - tr.max(br), h - br.max(bl)])
}

fn circular(name: &str, adj: &Adj, w: f64, h: f64) -> Geom {
    let left = name == "leftCircularArrow";
    let a = |k: &str, d: f64| adj.get(k).copied().unwrap_or(d);
    let ss = w.min(h);
    let a5 = a("adj5", 12_500.0).clamp(0.0, 25_000.0);
    let th = ss * a("adj1", 12_500.0).clamp(0.0, a5 * 2.0) / 1e5;
    let head = ss * a5 / 1e5;
    let (rx, ry) = ((w / 2.0 - head).max(1.0), (h / 2.0 - head).max(1.0));
    let rad = |v: f64| (v / 60_000.0).to_radians();
    let tip = rad(a("adj2", 1_142_319.0).abs());
    let (st, en) = (rad(a("adj4", 10_800_000.0)), rad(a("adj3", 20_457_681.0)));
    let tau = std::f64::consts::TAU;
    let sw = if left { -(st - en).rem_euclid(tau) } else { (en - st).rem_euclid(tau) };
    let tip = if left { -tip } else { tip };
    let on = |t: f64, d: f64| [w / 2.0 + (rx + d) * t.cos(), h / 2.0 + (ry + d) * t.sin()];
    let mut pts = Vec::new();
    let n = 64;
    let both = name.starts_with("leftRight");
    if both {
        pts.extend([on(st, -head), on(st - tip, 0.0), on(st, head)]);
    }
    pts.extend((0..=n).map(|i| on(st + sw * f64::from(i) / f64::from(n), th / 2.0)));
    pts.extend([on(st + sw, head), on(st + sw + tip, 0.0), on(st + sw, -head)]);
    pts.extend((0..=n).rev().map(|i| on(st + sw * f64::from(i) / f64::from(n), -th / 2.0)));
    let mut p = Pen::new(1.0, 1.0);
    p.go(pts[0][0], pts[0][1]);
    pts[1..].iter().for_each(|q| p.line(q[0], q[1]));
    p.close();
    let d = std::f64::consts::FRAC_1_SQRT_2;
    single(p, [w / 2.0 - rx * d, h / 2.0 - ry * d, w / 2.0 + rx * d, h / 2.0 + ry * d])
}

fn gear(n: usize, adj: f64, w: f64, h: f64) -> Geom {
    let tooth = w.min(h) * adj.clamp(0.0, 20_000.0) / 1e5;
    let (rx, ry) = (w / 2.0 - tooth, h / 2.0 - tooth);
    let step = std::f64::consts::TAU / n as f64;
    let mut p = Pen::new(1.0, 1.0);
    for i in 0..n {
        let c = step * i as f64 - std::f64::consts::FRAC_PI_2;
        for (k, (d, r)) in [(-0.28, 0.0), (-0.17, 1.0), (0.17, 1.0), (0.28, 0.0)].into_iter().enumerate() {
            let t = c + step * d;
            let (x, y) = (w / 2.0 + (rx + tooth * r) * t.cos(), h / 2.0 + (ry + tooth * r) * t.sin());
            if i == 0 && k == 0 {
                p.go(x, y);
            } else {
                p.line(x, y);
            }
        }
    }
    p.close();
    let d = 0.66;
    single(p, [w / 2.0 - rx * d, h / 2.0 - ry * d, w / 2.0 + rx * d, h / 2.0 + ry * d])
}

/// `borderCallout1`, `accentCallout2`…: a rectangle, a broken line to the target and sometimes a bar beside the text.
fn callout(name: &str, adj: &Adj, w: f64, h: f64) -> Option<Geom> {
    let n: usize = name.chars().last()?.to_digit(10)? as usize;
    let kind = &name[..name.len() - 1];
    let (border, accent) = match kind {
        "callout" => (false, false),
        "borderCallout" => (true, false),
        "accentCallout" => (false, true),
        "accentBorderCallout" => (true, true),
        _ => return None,
    };
    let d: &[f64] = match n {
        1 => &[18_750.0, -8_333.0, 112_500.0, -38_333.0],
        2 => &[18_750.0, -8_333.0, 18_750.0, -16_667.0, 112_500.0, -46_667.0],
        3 => &[18_750.0, -8_333.0, 18_750.0, -16_667.0, 100_000.0, -16_667.0, 112_963.0, -8_333.0],
        _ => return None,
    };
    let v: Vec<f64> = d.iter().enumerate().map(|(i, d)| adj.get(&format!("adj{}", i + 1)).copied().unwrap_or(*d) / 1e5).collect();
    let mut g = rect(w, h);
    g.paths[0].stroke = border;
    let mut p = Pen::new(1.0, 1.0);
    for (i, c) in v.chunks_exact(2).enumerate() {
        let (x, y) = (c[1] * w, c[0] * h);
        if i == 0 {
            p.go(x, y);
        } else {
            p.line(x, y);
        }
    }
    if accent {
        p.go(v[1] * w, 0.0);
        p.line(v[1] * w, h);
    }
    g.paths.push(Path { cmds: p.cmds, fill: Shade::None, stroke: true });
    Some(g)
}

#[rustfmt::skip]
const TABLE: &[&str] = &[
    "rect|||| M l t L r t L r b L l b Z",
    "line|||| {f=none} M l t L r b",
    "straightConnector1|||| {f=none} M l t L r b",
    "bentConnector2|||| {f=none} M l t L r t L r b",
    "bentConnector3|adj1 50000|x1 */ w adj1 100000|| {f=none} M l t L x1 t L x1 b L r b",
    "bentConnector4|adj1 50000 adj2 50000|x1 */ w adj1 100000; y2 */ h adj2 100000|| {f=none} M l t L x1 t L x1 y2 L r y2 L r b",
    "bentConnector5|adj1 50000 adj2 50000 adj3 50000|x1 */ w adj1 100000; x3 */ w adj3 100000; y2 */ h adj2 100000|| {f=none} M l t L x1 t L x1 y2 L x3 y2 L x3 b L r b",
    "curvedConnector2|||| {f=none} M l t C wd2 t r hd2 r b",
    "curvedConnector3|adj1 50000|x2 */ w adj1 100000; x1 +/ l x2 2; x3 +/ r x2 2; y3 */ h 3 4|| {f=none} M l t C x1 t x2 hd4 x2 vc C x2 y3 x3 b r b",
    "curvedConnector4|adj1 50000 adj2 50000|x2 */ w adj1 100000; x1 +/ l x2 2; x3 +/ r x2 2; x4 +/ x2 x3 2; x5 +/ x3 r 2; y4 */ h adj2 100000; y1 +/ t y4 2; y2 +/ t y1 2; y3 +/ y1 y4 2; y5 +/ b y4 2|| {f=none} M l t C x1 t x2 y2 x2 y1 C x2 y3 x4 y4 x3 y4 C x5 y4 r y5 r b",
    "curvedConnector5|adj1 50000 adj2 50000 adj3 50000|x3 */ w adj1 100000; x6 */ w adj3 100000; x1 +/ x3 x6 2; x2 +/ l x3 2; x4 +/ x3 x1 2; x5 +/ x6 x1 2; x7 +/ x6 r 2; y4 */ h adj2 100000; y1 +/ t y4 2; y2 +/ t y1 2; y3 +/ y1 y4 2; y5 +/ b y4 2; y6 +/ y5 y4 2; y7 +/ y5 b 2|| {f=none} M l t C x2 t x3 y2 x3 y1 C x3 y3 x4 y4 x1 y4 C x5 y4 x6 y6 x6 y5 C x6 y7 x7 b r b",
    "roundRect|adj 16667|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1; il */ x1 29289 100000; ir +- r 0 il; ib +- b 0 il|il il ir ib| M l x1 A x1 x1 cd2 cd4 L x2 t A x1 x1 3cd4 cd4 L r y2 A x1 x1 0 cd4 L x1 b A x1 x1 cd4 cd4 Z",
    "flowChartAlternateProcess||x1 */ ss 1 6; x2 +- r 0 x1; y2 +- b 0 x1; il */ x1 29289 100000; ir +- r 0 il; ib +- b 0 il|il il ir ib| M l x1 A x1 x1 cd2 cd4 L x2 t A x1 x1 3cd4 cd4 L r y2 A x1 x1 0 cd4 L x1 b A x1 x1 cd4 cd4 Z",
    "ellipse||idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| E hc vc wd2 hd2",
    "flowChartConnector||idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| E hc vc wd2 hd2",
    "triangle|adj 50000|a pin 0 adj 100000; x1 */ w a 200000; x2 */ w a 100000; x3 +- x1 wd2 0|x1 vc x3 b| M l b L x2 t L r b Z",
    "rtTriangle||it */ h 7 12; ir */ w 7 12; ib */ h 11 12|wd12 it ir ib| M l b L l t L r b Z",
    "parallelogram|adj 25000|m */ 100000 w ss; a pin 0 adj m; x2 */ ss a 100000; x5 +- r 0 x2; q1 */ 5 a m; q2 +/ 1 q1 12; il */ q2 w 1; it */ q2 h 1; ir +- r 0 il; ib +- b 0 it|il it ir ib| M l b L x2 t L r t L x5 b Z",
    "trapezoid|adj 25000|m */ 50000 w ss; a pin 0 adj m; x2 */ ss a 100000; x3 +- r 0 x2; il */ wd3 a m; it */ hd3 a m; ir +- r 0 il|il it ir b| M l b L x2 t L x3 t L r b Z",
    "nonIsoscelesTrapezoid|adj1 25000 adj2 25000|m */ 50000 w ss; a1 pin 0 adj1 m; a2 pin 0 adj2 m; x2 */ ss a1 100000; dx3 */ ss a2 100000; x3 +- r 0 dx3; il */ wd3 a1 m; it */ hd3 a1 m; dr */ wd3 a2 m; ir +- r 0 dr|il it ir b| M l b L x2 t L x3 t L r b Z",
    "diamond||ir */ w 3 4; ib */ h 3 4|wd4 hd4 ir ib| M l vc L hc t L r vc L hc b Z",
    "flowChartDecision||ir */ w 3 4; ib */ h 3 4|wd4 hd4 ir ib| M l vc L hc t L r vc L hc b Z",
    "pentagon|hf 105146 vf 110557|sw */ wd2 hf 100000; sh */ hd2 vf 100000; sv */ vc vf 100000; dx1 cos sw 1080000; dx2 cos sw 18360000; dy1 sin sh 1080000; dy2 sin sh 18360000; x1 +- hc 0 dx1; x2 +- hc 0 dx2; x3 +- hc dx2 0; x4 +- hc dx1 0; y1 +- sv 0 dy1; y2 +- sv 0 dy2; it */ y1 dx2 dx1|x2 it x3 y2| M x1 y1 L hc t L x4 y1 L x3 y2 L x2 y2 Z",
    "hexagon|adj 25000 vf 115470|m */ 50000 w ss; a pin 0 adj m; sh */ hd2 vf 100000; x1 */ ss a 100000; x2 +- r 0 x1; dy1 sin sh 3600000; y1 +- vc 0 dy1; y2 +- vc dy1 0; q1 */ m -1 2; q2 +- a q1 0; q3 ?: q2 4 2; q4 ?: q2 3 2; q5 ?: q2 q1 0; q6 +/ a q5 q1; q7 */ q6 q4 -1; q8 +- q3 q7 0; il */ w q8 24; it */ h q8 24; ir +- r 0 il; ib +- b 0 it|il it ir ib| M l vc L x1 y1 L x2 y1 L r vc L x2 y2 L x1 y2 Z",
    "heptagon|hf 102572 vf 105210|sw */ wd2 hf 100000; sh */ hd2 vf 100000; sv */ vc vf 100000; dx1 */ sw 97493 100000; dx2 */ sw 78183 100000; dx3 */ sw 43388 100000; dy1 */ sh 62349 100000; dy2 */ sh 22252 100000; dy3 */ sh 90097 100000; x1 +- hc 0 dx1; x2 +- hc 0 dx2; x3 +- hc 0 dx3; x4 +- hc dx3 0; x5 +- hc dx2 0; x6 +- hc dx1 0; y1 +- sv 0 dy1; y2 +- sv dy2 0; y3 +- sv dy3 0; ib +- b 0 y1|x2 y1 x5 ib| M x1 y2 L x2 y1 L hc t L x5 y1 L x6 y2 L x4 y3 L x3 y3 Z",
    "octagon|adj 29289|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1; il */ x1 1 2; ir +- r 0 il; ib +- b 0 il|il il ir ib| M l x1 L x1 t L x2 t L r x1 L r y2 L x2 b L x1 b L l y2 Z",
    "decagon|vf 105146|sh */ hd2 vf 100000; dx1 cos wd2 2160000; dx2 cos wd2 4320000; dy1 sin sh 4320000; dy2 sin sh 2160000; x1 +- hc 0 dx1; x2 +- hc 0 dx2; x3 +- hc dx2 0; x4 +- hc dx1 0; y1 +- vc 0 dy1; y2 +- vc 0 dy2; y3 +- vc dy2 0; y4 +- vc dy1 0|x1 y2 x4 y3| M l vc L x1 y2 L x2 y1 L x3 y1 L x4 y2 L r vc L x4 y3 L x3 y4 L x2 y4 L x1 y3 Z",
    "dodecagon||x1 */ w 2894 21600; x2 */ w 7906 21600; x3 */ w 13694 21600; x4 */ w 18706 21600; y1 */ h 2894 21600; y2 */ h 7906 21600; y3 */ h 13694 21600; y4 */ h 18706 21600|x1 y1 x4 y4| M l y2 L x1 y1 L x2 t L x3 t L x4 y1 L r y2 L r y3 L x4 y4 L x3 b L x2 b L x1 y4 L l y3 Z",
    "plus|adj 25000|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1; d +- w 0 h; il ?: d l x1; ir ?: d r x2; it ?: d x1 t; ib ?: d y2 b|il it ir ib| M l x1 L x1 x1 L x1 t L x2 t L x2 x1 L r x1 L r y2 L x2 y2 L x2 b L x1 b L x1 y2 L l y2 Z",
    "plaque|adj 16667|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1; il */ x1 70711 100000; ir +- r 0 il; ib +- b 0 il|il il ir ib| M l x1 A x1 x1 cd4 -5400000 L x2 t A x1 x1 cd2 -5400000 L r y2 A x1 x1 3cd4 -5400000 L x1 b A x1 x1 0 -5400000 Z",
    "can|adj 25000|m */ 50000 h ss; a pin 0 adj m; y1 */ ss a 200000; y2 +- y1 y1 0; y3 +- b 0 y1|l y2 r y3| {s=0} M l y1 A wd2 y1 cd2 -10800000 L r y3 A wd2 y1 0 cd2 Z| {s=0 f=lighten} M l y1 A wd2 y1 cd2 cd2 A wd2 y1 0 cd2 Z| {f=none} M r y1 A wd2 y1 0 cd2 A wd2 y1 cd2 cd2 L r y3 A wd2 y1 0 cd2 L l y1",
    "cube|adj 25000|a pin 0 adj 100000; y1 */ ss a 100000; y4 +- b 0 y1; x4 +- r 0 y1|l y1 x4 b| {s=0} M l y1 L x4 y1 L x4 b L l b Z| {s=0 f=darkenLess} M x4 y1 L r t L r y4 L x4 b Z| {s=0 f=lightenLess} M l y1 L y1 t L r t L x4 y1 Z| {f=none} M l y1 L y1 t L r t L r y4 L x4 b L l b Z M l y1 L x4 y1 L r t M x4 y1 L x4 b",
    "bevel|adj 12500|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1|x1 x1 x2 y2| {s=0} M x1 x1 L x2 x1 L x2 y2 L x1 y2 Z| {s=0 f=lightenLess} M l t L r t L x2 x1 L x1 x1 Z| {s=0 f=darkenLess} M l b L x1 y2 L x2 y2 L r b Z| {s=0 f=lighten} M l t L x1 x1 L x1 y2 L l b Z| {s=0 f=darken} M r t L r b L x2 y2 L x2 x1 Z| {f=none} M l t L r t L r b L l b Z M x1 x1 L x2 x1 L x2 y2 L x1 y2 Z M l t L x1 x1 M l b L x1 y2 M r t L x2 x1 M r b L x2 y2",
    "foldedCorner|adj 16667|a pin 0 adj 50000; dy2 */ ss a 100000; dy1 */ dy2 1 5; x1 +- r 0 dy2; x2 +- x1 dy1 0; y2 +- b 0 dy2; y1 +- y2 dy1 0|l t r y2| {s=0} M l t L r t L r y2 L x1 b L l b Z| {s=0 f=darkenLess} M x1 b L x2 y1 L r y2 Z| {f=none} M x1 b L x2 y1 L r y2 L x1 b L l b L l t L r t L r y2",
    "smileyFace|adj 4653|a pin -4653 adj 4653; x1 */ w 4969 21699; x2 */ w 6215 21600; x3 */ w 13135 21600; x4 */ w 16640 21600; y1 */ h 7570 21600; y3 */ h 16515 21600; dy2 */ h a 100000; y2 +- y3 0 dy2; y4 +- y3 dy2 0; dy3 */ h a 50000; y5 +- y4 dy3 0; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0; wR */ w 1125 21600; hR */ h 1125 21600|il it ir ib| {s=0} E hc vc wd2 hd2| {f=darkenLess} M x2 y1 A wR hR cd2 21600000 Z M x3 y1 A wR hR cd2 21600000 Z| {f=none} M x1 y2 Q hc y5 x4 y2| {f=none} E hc vc wd2 hd2",
    "donut|adj 25000|a pin 0 adj 50000; dr */ ss a 100000; iw +- wd2 0 dr; ih +- hd2 0 dr; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M l vc A wd2 hd2 cd2 21600000 Z M dr vc A iw ih cd2 -21600000 Z",
    "noSmoking|adj 18750|a pin 0 adj 50000; dr */ ss a 100000; iw +- wd2 0 dr; ih +- hd2 0 dr; ang at2 w h; ct cos ih ang; st sin iw ang; m mod ct st 0; n */ iw ih m; d2 */ dr 1 2; dang at2 n d2; dang2 */ dang 2 1; swAng +- -10800000 dang2 0; s1 +- ang 0 dang; s2 +- s1 0 cd2; ct1 cos ih s1; st1 sin iw s1; m1 mod ct1 st1 0; n1 */ iw ih m1; dx1 cos n1 s1; dy1 sin n1 s1; x1 +- hc dx1 0; y1 +- vc dy1 0; x2 +- hc 0 dx1; y2 +- vc 0 dy1; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M l vc A wd2 hd2 cd2 21600000 Z M x1 y1 A iw ih s1 swAng Z M x2 y2 A iw ih s2 swAng Z",
    "blockArc|adj1 10800000 adj2 0 adj3 25000|sa pin 0 adj1 21599999; ia pin 0 adj2 21599999; a3 pin 0 adj3 50000; s1 +- ia 0 sa; s2 +- s1 21600000 0; sw ?: s1 s1 s2; is +- 0 0 sw; wt1 sin wd2 sa; ht1 cos hd2 sa; dx1 cat2 wd2 ht1 wt1; dy1 sat2 hd2 ht1 wt1; x1 +- hc dx1 0; y1 +- vc dy1 0; dr */ ss a3 100000; iw +- wd2 0 dr; ih +- hd2 0 dr; wt2 sin iw ia; ht2 cos ih ia; dx2 cat2 iw ht2 wt2; dy2 sat2 ih ht2 wt2; x2 +- hc dx2 0; y2 +- vc dy2 0|bbox| M x1 y1 A wd2 hd2 sa sw L x2 y2 A iw ih ia is Z",
    "heart||dx1 */ w 49 48; dx2 */ w 10 48; x1 +- hc 0 dx1; x2 +- hc 0 dx2; x3 +- hc dx2 0; x4 +- hc dx1 0; y1 +- t 0 hd3; il */ w 1 6; ir */ w 5 6; ib */ h 2 3|il hd4 ir ib| M hc hd4 C x3 y1 x4 hd4 hc b C x1 hd4 x2 y1 hc hd4 Z",
    "lightningBolt||il */ w 8757 21600; ir */ w 13917 21600; it */ h 7437 21600; ib */ h 14277 21600|il it ir ib| {w=21600 h=21600} M 8472 0 L 12860 6080 L 11050 6797 L 16577 12007 L 14767 12877 L 21600 21600 L 10012 14915 L 12222 13987 L 5022 9705 L 7602 8382 L 0 3890 Z",
    "sun|adj 25000|a pin 12500 adj 46875; g0 +- 50000 0 a; g1 */ g0 30274 32768; g2 */ g0 12540 32768; g5 +- 50000 0 g1; g6 +- 50000 0 g2; g7 */ g0 23170 32768; g8 +- 50000 g7 0; g9 +- 50000 0 g7; g10 */ g5 3 4; g11 */ g6 3 4; g12 +- g10 3662 0; g13 +- g11 3662 0; g14 +- g11 12500 0; g15 +- 100000 0 g10; g16 +- 100000 0 g12; g17 +- 100000 0 g13; g18 +- 100000 0 g14; ox1 */ w 18436 21600; oy1 */ h 3163 21600; ox2 */ w 3163 21600; oy2 */ h 18436 21600; x8 */ w g8 100000; x9 */ w g9 100000; x10 */ w g10 100000; x12 */ w g12 100000; x13 */ w g13 100000; x14 */ w g14 100000; x15 */ w g15 100000; x16 */ w g16 100000; x17 */ w g17 100000; x18 */ w g18 100000; wR */ w g0 100000; hR */ h g0 100000; y8 */ h g8 100000; y9 */ h g9 100000; y10 */ h g10 100000; y12 */ h g12 100000; y13 */ h g13 100000; y14 */ h g14 100000; y15 */ h g15 100000; y16 */ h g16 100000; y17 */ h g17 100000; y18 */ h g18 100000|x9 y9 x8 y8| M r vc L x15 y18 L x15 y14 Z M ox1 oy1 L x16 y13 L x17 y12 Z M hc t L x18 y10 L x14 y10 Z M ox2 oy1 L x13 y12 L x12 y13 Z M l vc L x10 y14 L x10 y18 Z M ox2 oy2 L x12 y17 L x13 y16 Z M hc b L x14 y15 L x18 y15 Z M ox1 oy2 L x17 y16 L x16 y17 Z E hc vc wR hR",
    // the inner edge is the circle through both tips and the point set by the adjustment
    "moon|adj 50000|a pin 0 adj 87500; k */ a 1 100000; k2 */ k k 1; n +- 2 0 k2; e +- 1 0 k; e2 */ e 2 1; cx */ n 1 e2; rr +- cx 0 k; wR */ w rr 1; hR */ hd2 rr 1; f +- 1 0 cx; dx */ w f 1; th at2 dx hd2; st */ th -1 1; dth */ th 2 1; sw +- dth 0 21600000; il */ w k 3; it */ h 1 5; ib */ h 4 5; ir */ w k 1|il it ir ib| M r b A w hd2 cd4 cd2 A wR hR st sw Z",
    "arc|adj1 16200000 adj2 0|sa pin 0 adj1 21599999; ea pin 0 adj2 21599999; s1 +- ea 0 sa; s2 +- s1 21600000 0; sw ?: s1 s1 s2; wt1 sin wd2 sa; ht1 cos hd2 sa; dx1 cat2 wd2 ht1 wt1; dy1 sat2 hd2 ht1 wt1; x1 +- hc dx1 0; y1 +- vc dy1 0|bbox| {s=0} M x1 y1 A wd2 hd2 sa sw L hc vc Z| {f=none} M x1 y1 A wd2 hd2 sa sw",
    "pie|adj1 0 adj2 16200000|sa pin 0 adj1 21599999; ea pin 0 adj2 21599999; s1 +- ea 0 sa; s2 +- s1 21600000 0; sw ?: s1 s1 s2; wt1 sin wd2 sa; ht1 cos hd2 sa; dx1 cat2 wd2 ht1 wt1; dy1 sat2 hd2 ht1 wt1; x1 +- hc dx1 0; y1 +- vc dy1 0; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M x1 y1 A wd2 hd2 sa sw L hc vc Z",
    "chord|adj1 2700000 adj2 16200000|sa pin 0 adj1 21599999; ea pin 0 adj2 21599999; s1 +- ea 0 sa; s2 +- s1 21600000 0; sw ?: s1 s1 s2; wt1 sin wd2 sa; ht1 cos hd2 sa; dx1 cat2 wd2 ht1 wt1; dy1 sat2 hd2 ht1 wt1; x1 +- hc dx1 0; y1 +- vc dy1 0; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M x1 y1 A wd2 hd2 sa sw Z",
    "pieWedge||q cos w 2700000; il +- r 0 q; q2 sin h 2700000; it +- b 0 q2|il it r b| M l b A w h cd2 cd4 L r b Z",
    "teardrop|adj 100000|a pin 0 adj 200000; r2 sqrt 2; tw */ wd2 r2 1; th */ hd2 r2 1; sw */ tw a 100000; sh */ th a 100000; dx1 cos sw 2700000; dy1 sin sh 2700000; x1 +- hc dx1 0; y1 +- vc 0 dy1; x2 +/ hc x1 2; y2 +/ vc y1 2; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M l vc A wd2 hd2 cd2 cd4 Q x2 t x1 y1 Q r y2 r vc A wd2 hd2 0 cd4 A wd2 hd2 cd4 cd4 Z",
    "frame|adj1 12500|a pin 0 adj1 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1|x1 x1 x2 y2| M l t L r t L r b L l b Z M x1 x1 L x1 y2 L x2 y2 L x2 x1 Z",
    "halfFrame|adj1 33333 adj2 33333|m2 */ 100000 w ss; a2 pin 0 adj2 m2; x1 */ ss a2 100000; g1 */ h x1 w; g2 +- h 0 g1; m1 */ 100000 g2 ss; a1 pin 0 adj1 m1; y1 */ ss a1 100000; dx2 */ y1 w h; x2 +- r 0 dx2; dy2 */ x1 h w; y2 +- b 0 dy2|| M l t L r t L x2 y1 L x1 y1 L x1 y2 L l b Z",
    "corner|adj1 50000 adj2 50000|m1 */ 100000 h ss; m2 */ 100000 w ss; a1 pin 0 adj1 m1; a2 pin 0 adj2 m2; x1 */ ss a2 100000; dy1 */ ss a1 100000; y1 +- b 0 dy1; d +- w 0 h; it ?: d y1 t; ir ?: d r x1|l it ir b| M l t L x1 t L x1 y1 L r y1 L r b L l b Z",
    "diagStripe|adj 50000|a pin 0 adj 100000; x2 */ w a 100000; y2 */ h a 100000; x3 +/ x2 r 2; y3 +/ y2 b 2|l t x3 y3| M l y2 L x2 t L r t L l b Z",
    "bracketPair|adj 16667|a pin 0 adj 50000; x1 */ ss a 100000; x2 +- r 0 x1; y2 +- b 0 x1; il */ x1 29289 100000; ir +- r 0 il; ib +- b 0 il|il il ir ib| {s=0} M l x1 A x1 x1 cd2 cd4 L x2 t A x1 x1 3cd4 cd4 L r y2 A x1 x1 0 cd4 L x1 b A x1 x1 cd4 cd4 Z| {f=none} M x1 b A x1 x1 cd4 cd4 L l x1 A x1 x1 cd2 cd4 M x2 t A x1 x1 3cd4 cd4 L r y2 A x1 x1 0 cd4",
    "bracePair|adj 8333|a pin 0 adj 25000; x1 */ ss a 100000; x2 */ ss a 50000; x3 +- r 0 x2; x4 +- r 0 x1; y2 +- vc 0 x1; y3 +- vc x1 0; y4 +- b 0 x1; it */ x1 29289 100000; il +- x1 it 0; ir +- r 0 il; ib +- b 0 it|il it ir ib| {s=0} M x2 b A x1 x1 cd4 cd4 L x1 y3 A x1 x1 0 -5400000 A x1 x1 cd4 -5400000 L x1 x1 A x1 x1 cd2 cd4 L x3 t A x1 x1 3cd4 cd4 L x4 y2 A x1 x1 cd2 -5400000 A x1 x1 3cd4 -5400000 L x4 y4 A x1 x1 0 cd4 Z| {f=none} M x2 b A x1 x1 cd4 cd4 L x1 y3 A x1 x1 0 -5400000 A x1 x1 cd4 -5400000 L x1 x1 A x1 x1 cd2 cd4 M x3 t A x1 x1 3cd4 cd4 L x4 y2 A x1 x1 cd2 -5400000 A x1 x1 3cd4 -5400000 L x4 y4 A x1 x1 0 cd4",
    "leftBracket|adj 8333|m */ 50000 h ss; a pin 0 adj m; y1 */ ss a 100000; y2 +- b 0 y1; dx1 cos w 2700000; dy1 sin y1 2700000; il +- r 0 dx1; it +- y1 0 dy1; ib +- b dy1 y1|il it r ib| {s=0} M r b A w y1 cd4 cd4 L l y1 A w y1 cd2 cd4 Z| {f=none} M r b A w y1 cd4 cd4 L l y1 A w y1 cd2 cd4",
    "leftBrace|adj1 8333 adj2 50000|a2 pin 0 adj2 100000; q1 +- 100000 0 a2; q2 min q1 a2; q3 */ q2 1 2; m */ q3 h ss; a1 pin 0 adj1 m; y1 */ ss a1 100000; y3 */ h a2 100000; y4 +- y3 y1 0; dx1 cos wd2 2700000; dy1 sin y1 2700000; il +- r 0 dx1; it +- y1 0 dy1; ib +- b dy1 y1|il it r ib| {s=0} M r b A wd2 y1 cd4 cd4 L hc y4 A wd2 y1 0 -5400000 A wd2 y1 cd4 -5400000 L hc y1 A wd2 y1 cd2 cd4 Z| {f=none} M r b A wd2 y1 cd4 cd4 L hc y4 A wd2 y1 0 -5400000 A wd2 y1 cd4 -5400000 L hc y1 A wd2 y1 cd2 cd4",
    "rightArrow|adj1 50000 adj2 50000|m */ 100000 w ss; a1 pin 0 adj1 100000; a2 pin 0 adj2 m; dx1 */ ss a2 100000; x1 +- r 0 dx1; dy1 */ h a1 200000; y1 +- vc 0 dy1; y2 +- vc dy1 0; dx2 */ y1 dx1 hd2; x2 +- x1 dx2 0|l y1 x2 y2| M l y1 L x1 y1 L x1 t L r vc L x1 b L x1 y2 L l y2 Z",
    "leftRightArrow|adj1 50000 adj2 50000|m */ 50000 w ss; a1 pin 0 adj1 100000; a2 pin 0 adj2 m; x2 */ ss a2 100000; x3 +- r 0 x2; dy */ h a1 200000; y1 +- vc 0 dy; y2 +- vc dy 0; dx1 */ y1 x2 hd2; x1 +- x2 0 dx1; x4 +- x3 dx1 0|x1 y1 x4 y2| M l vc L x2 t L x2 y1 L x3 y1 L x3 t L r vc L x3 b L x3 y2 L x2 y2 L x2 b Z",
    "quadArrow|adj1 22500 adj2 22500 adj3 22500|a2 pin 0 adj2 50000; m1 */ a2 2 1; a1 pin 0 adj1 m1; q1 +- 100000 0 m1; m3 */ q1 1 2; a3 pin 0 adj3 m3; x1 */ ss a3 100000; dx2 */ ss a2 100000; x2 +- hc 0 dx2; x5 +- hc dx2 0; dx3 */ ss a1 200000; x3 +- hc 0 dx3; x4 +- hc dx3 0; x6 +- r 0 x1; y2 +- vc 0 dx2; y5 +- vc dx2 0; y3 +- vc 0 dx3; y4 +- vc dx3 0; y6 +- b 0 x1; il */ dx3 x1 dx2; ir +- r 0 il|il y3 ir y4| M l vc L x1 y2 L x1 y3 L x3 y3 L x3 x1 L x2 x1 L hc t L x5 x1 L x4 x1 L x4 y3 L x6 y3 L x6 y2 L r vc L x6 y5 L x6 y4 L x4 y4 L x4 y6 L x5 y6 L hc b L x2 y6 L x3 y6 L x3 y4 L x1 y4 L x1 y5 Z",
    "leftRightUpArrow|adj1 25000 adj2 25000 adj3 25000|a2 pin 0 adj2 50000; m1 */ a2 2 1; a1 pin 0 adj1 m1; q1 +- 100000 0 m1; m3 */ q1 1 2; a3 pin 0 adj3 m3; x1 */ ss a3 100000; dx2 */ ss a2 100000; x2 +- hc 0 dx2; x5 +- hc dx2 0; dx3 */ ss a1 200000; x3 +- hc 0 dx3; x4 +- hc dx3 0; x6 +- r 0 x1; dy2 */ ss a2 50000; y2 +- b 0 dy2; y4 +- b 0 dx2; y3 +- y4 0 dx3; y5 +- y4 dx3 0; il */ dx3 x1 dx2; ir +- r 0 il|il y3 ir y5| M l y4 L x1 y2 L x1 y3 L x3 y3 L x3 x1 L x2 x1 L hc t L x5 x1 L x4 x1 L x4 y3 L x6 y3 L x6 y2 L r y4 L x6 b L x6 y5 L x1 y5 L x1 b Z",
    "leftUpArrow|adj1 25000 adj2 25000 adj3 25000|a2 pin 0 adj2 50000; m1 */ a2 2 1; a1 pin 0 adj1 m1; m3 +- 100000 0 m1; a3 pin 0 adj3 m3; x1 */ ss a3 100000; dx2 */ ss a2 50000; x2 +- r 0 dx2; y2 +- b 0 dx2; dx4 */ ss a2 100000; x4 +- r 0 dx4; y4 +- b 0 dx4; dx3 */ ss a1 200000; x3 +- x4 0 dx3; x5 +- x4 dx3 0; y3 +- y4 0 dx3; y5 +- y4 dx3 0; il */ dx3 x1 dx4|il y3 x4 y5| M l y4 L x1 y2 L x1 y3 L x3 y3 L x3 x1 L x2 x1 L x4 t L r x1 L x5 x1 L x5 y5 L x1 y5 L x1 b Z",
    "bentUpArrow|adj1 25000 adj2 25000 adj3 25000|a1 pin 0 adj1 50000; a2 pin 0 adj2 50000; a3 pin 0 adj3 50000; y1 */ ss a3 100000; dx1 */ ss a2 50000; x1 +- r 0 dx1; dx3 */ ss a2 100000; x3 +- r 0 dx3; dx2 */ ss a1 200000; x2 +- x3 0 dx2; x4 +- x3 dx2 0; dy2 */ ss a1 100000; y2 +- b 0 dy2|l y2 x4 b| M l y2 L x2 y2 L x2 y1 L x1 y1 L x3 t L r y1 L x4 y1 L x4 b L l b Z",
    "bentArrow|adj1 25000 adj2 25000 adj3 25000 adj4 43750|a2 pin 0 adj2 50000; m1 */ a2 2 1; a1 pin 0 adj1 m1; a3 pin 0 adj3 50000; th */ ss a1 100000; aw2 */ ss a2 100000; th2 */ th 1 2; dh2 +- aw2 0 th2; ah */ ss a3 100000; bw +- r 0 ah; bh +- b 0 dh2; bs min bw bh; m4 */ 100000 bs ss; a4 pin 0 adj4 m4; bd */ ss a4 100000; bd3 +- bd 0 th; bd2 max bd3 0; x3 +- th bd2 0; x4 +- r 0 ah; y3 +- dh2 th 0; y4 +- y3 dh2 0; y5 +- dh2 bd 0|| M l b L l y5 A bd bd cd2 cd4 L x4 dh2 L x4 t L r aw2 L x4 y4 L x4 y3 L x3 y3 A bd2 bd2 3cd4 -5400000 L th b Z",
    "uturnArrow|adj1 25000 adj2 25000 adj3 25000 adj4 43750 adj5 75000|a2 pin 0 adj2 25000; m1 */ a2 2 1; a1 pin 0 adj1 m1; q2 */ a1 ss h; q3 +- 100000 0 q2; m3 */ q3 h ss; a3 pin 0 adj3 m3; q1 +- a3 a1 0; n5 */ q1 ss h; a5 pin n5 adj5 100000; th */ ss a1 100000; aw2 */ ss a2 100000; th2 */ th 1 2; dh2 +- aw2 0 th2; y5 */ h a5 100000; ah */ ss a3 100000; y4 +- y5 0 ah; x9 +- r 0 dh2; bw */ x9 1 2; bs min bw y4; m4 */ bs 100000 ss; a4 pin 0 adj4 m4; bd */ ss a4 100000; bd3 +- bd 0 th; bd2 max bd3 0; x3 +- th bd2 0; x8 +- r 0 aw2; x6 +- x8 0 aw2; x7 +- x6 dh2 0; x4 +- x9 0 bd; x5 +- x7 0 bd2|| M l b L l bd A bd bd cd2 cd4 L x4 t A bd bd 3cd4 cd4 L x9 y4 L r y4 L x8 y5 L x6 y4 L x7 y4 L x7 x3 A bd2 bd2 0 -5400000 L x3 th A bd2 bd2 3cd4 -5400000 L th b Z",
    "curvedRightArrow|adj1 25000 adj2 50000 adj3 25000|m2 */ 50000 h ss; a2 pin 0 adj2 m2; a1 pin 0 adj1 a2; th */ ss a1 100000; aw */ ss a2 100000; q1 +/ th aw 4; hR +- hd2 0 q1; q7 */ hR 2 1; q8 */ q7 q7 1; q9 */ th th 1; q10 +- q8 0 q9; q11 sqrt q10; idx */ q11 w q7; m3 */ 100000 idx ss; a3 pin 0 adj3 m3; ah */ ss a3 100000; y3 +- hR th 0; q2 */ w w 1; q3 */ ah ah 1; q4 +- q2 0 q3; q5 sqrt q4; dy */ q5 hR w; y5 +- hR dy 0; y7 +- y3 dy 0; q6 +- aw 0 th; dh */ q6 1 2; y4 +- y5 0 dh; y8 +- y7 dh 0; aw2 */ aw 1 2; y6 +- b 0 aw2; x1 +- r 0 ah; sw at2 ah dy; sa +- cd2 0 sw; ms +- 0 0 sw; q12 */ th 1 2; d2 at2 idx q12; sw2 +- d2 0 cd4; sw3 +- cd4 d2 0; sa3 +- cd2 0 d2|| {s=0} M l hR A w hR cd2 ms L x1 y4 L r y6 L x1 y8 L x1 y7 A w hR sa sw Z| {s=0 f=darkenLess} M r th A w hR 3cd4 sw2 A w hR sa3 sw3 Z| {f=none} M l hR A w hR cd2 ms L x1 y4 L r y6 L x1 y8 L x1 y7 A w hR sa sw L l hR A w hR cd2 cd4 L r th A w hR 3cd4 sw2",
    "stripedRightArrow|adj1 50000 adj2 50000|m */ 84375 w ss; a1 pin 0 adj1 100000; a2 pin 0 adj2 m; x4 */ ss 5 32; dx5 */ ss a2 100000; x5 +- r 0 dx5; dy1 */ h a1 200000; y1 +- vc 0 dy1; y2 +- vc dy1 0; dx6 */ dy1 dx5 hd2; x6 +- r 0 dx6|x4 y1 x6 y2| M l y1 L ssd32 y1 L ssd32 y2 L l y2 Z M ssd16 y1 L ssd8 y1 L ssd8 y2 L ssd16 y2 Z M x4 y1 L x5 y1 L x5 t L r vc L x5 b L x5 y2 L x4 y2 Z",
    "notchedRightArrow|adj1 50000 adj2 50000|m */ 100000 w ss; a1 pin 0 adj1 100000; a2 pin 0 adj2 m; dx2 */ ss a2 100000; x2 +- r 0 dx2; dy1 */ h a1 200000; y1 +- vc 0 dy1; y2 +- vc dy1 0; x1 */ dy1 dx2 hd2; x3 +- r 0 x1|x1 y1 x3 y2| M l y1 L x2 y1 L x2 t L r vc L x2 b L x2 y2 L l y2 L x1 vc Z",
    "homePlate|adj 50000|m */ 100000 w ss; a pin 0 adj m; dx1 */ ss a 100000; x1 +- r 0 dx1; ir +/ x1 r 2|l t ir b| M l t L x1 t L r vc L x1 b L l b Z",
    "chevron|adj 50000|m */ 100000 w ss; a pin 0 adj m; x1 */ ss a 100000; x2 +- r 0 x1; dx +- x2 0 x1; il ?: dx x1 l; ir ?: dx x2 r|il t ir b| M l t L x2 t L r vc L x2 b L l b L x1 vc Z",
    "rightArrowCallout|adj1 25000 adj2 25000 adj3 25000 adj4 64977|m2 */ 50000 h ss; a2 pin 0 adj2 m2; m1 */ a2 2 1; a1 pin 0 adj1 m1; m3 */ 100000 w ss; a3 pin 0 adj3 m3; q2 */ a3 ss w; m4 +- 100000 0 q2; a4 pin 0 adj4 m4; dy1 */ ss a2 100000; y1 +- vc 0 dy1; y4 +- vc dy1 0; dy2 */ ss a1 200000; y2 +- vc 0 dy2; y3 +- vc dy2 0; dx3 */ ss a3 100000; x3 +- r 0 dx3; x2 */ w a4 100000|l t x2 b| M l t L x2 t L x2 y2 L x3 y2 L x3 y1 L r vc L x3 y4 L x3 y3 L x2 y3 L x2 b L l b Z",
    "leftRightArrowCallout|adj1 25000 adj2 25000 adj3 25000 adj4 48123|m2 */ 50000 h ss; a2 pin 0 adj2 m2; m1 */ a2 2 1; a1 pin 0 adj1 m1; m3 */ 50000 w ss; a3 pin 0 adj3 m3; q2 */ a3 ss wd2; m4 +- 100000 0 q2; a4 pin 0 adj4 m4; dy1 */ ss a2 100000; y1 +- vc 0 dy1; y4 +- vc dy1 0; dy2 */ ss a1 200000; y2 +- vc 0 dy2; y3 +- vc dy2 0; x1 */ ss a3 100000; x4 +- r 0 x1; dx2 */ w a4 200000; x2 +- hc 0 dx2; x3 +- hc dx2 0|x2 t x3 b| M l vc L x1 y1 L x1 y2 L x2 y2 L x2 t L x3 t L x3 y2 L x4 y2 L x4 y1 L r vc L x4 y4 L x4 y3 L x3 y3 L x3 b L x2 b L x2 y3 L x1 y3 L x1 y4 Z",
    "quadArrowCallout|adj1 18515 adj2 18515 adj3 18515 adj4 48123|a2 pin 0 adj2 50000; m1 */ a2 2 1; a1 pin 0 adj1 m1; m3 +- 50000 0 a2; a3 pin 0 adj3 m3; q2 */ a3 2 1; m4 +- 100000 0 q2; a4 pin a1 adj4 m4; dx2 */ ss a2 100000; dx3 */ ss a1 200000; ah */ ss a3 100000; dx1 */ w a4 200000; dy1 */ h a4 200000; x8 +- r 0 ah; x2 +- hc 0 dx1; x7 +- hc dx1 0; x3 +- hc 0 dx2; x6 +- hc dx2 0; x4 +- hc 0 dx3; x5 +- hc dx3 0; y8 +- b 0 ah; y2 +- vc 0 dy1; y7 +- vc dy1 0; y3 +- vc 0 dx2; y6 +- vc dx2 0; y4 +- vc 0 dx3; y5 +- vc dx3 0|x2 y2 x7 y7| M l vc L ah y3 L ah y4 L x2 y4 L x2 y2 L x4 y2 L x4 ah L x3 ah L hc t L x6 ah L x5 ah L x5 y2 L x7 y2 L x7 y4 L x8 y4 L x8 y3 L r vc L x8 y6 L x8 y5 L x7 y5 L x7 y7 L x5 y7 L x5 y8 L x6 y8 L hc b L x3 y8 L x4 y8 L x4 y7 L x2 y7 L x2 y5 L ah y5 L ah y6 Z",
    "swooshArrow|adj1 25000 adj2 16667|a1 pin 1 adj1 75000; ad1 */ h a1 100000; m2 */ 70000 w ss; a2 pin 0 adj2 m2; ad2 */ ss a2 100000; xB +- r 0 ad2; yB +- t ssd8 0; xC */ xB 95 100; y1 +- yB ad1 0; yC +- y1 ssd8 0; cx */ w 1 6; cy */ h 2 3; cx2 */ w 1 4; cy2 */ h 4 5|| M l b Q cx cy xB yB L xC t L r y1 L xB yC L xB y1 Q cx2 cy2 l b Z",
    "flowChartProcess|||| M l t L r t L r b L l b Z",
    "flowChartInputOutput||il */ w 2 10; ir */ w 8 10|il t ir b| {w=5 h=5} M 0 5 L 1 0 L 5 0 L 4 5 Z",
    "flowChartPredefinedProcess||ir */ w 7 8|wd8 t ir b| {s=0} M l t L r t L r b L l b Z| {f=none w=8 h=8} M 1 0 L 1 8 M 7 0 L 7 8| {f=none} M l t L r t L r b L l b Z",
    "flowChartInternalStorage|||wd8 hd8 r b| {s=0} M l t L r t L r b L l b Z| {f=none w=8 h=8} M 1 0 L 1 8 M 0 1 L 8 1| {f=none} M l t L r t L r b L l b Z",
    "flowChartDocument||ib */ h 17322 21600|l t r ib| {w=21600 h=21600} M 0 0 L 21600 0 L 21600 17322 C 10800 17322 10800 23922 0 20172 Z",
    "flowChartMultidocument||it */ h 3675 21600; ib */ h 18022 21600; ir */ w 18595 21600|l it ir ib| {s=0 w=21600 h=21600} M 0 20782 C 9298 23542 9298 18022 18595 18022 L 18595 3675 L 0 3675 Z M 1532 3675 L 1532 1815 L 20000 1815 L 20000 16252 C 19298 16252 18595 16352 18595 16352 L 18595 3675 Z M 2972 1815 L 2972 0 L 21600 0 L 21600 14392 C 20800 14392 20000 14467 20000 14467 L 20000 1815 Z| {f=none w=21600 h=21600} M 0 3675 L 18595 3675 L 18595 18022 C 9298 18022 9298 23542 0 20782 Z M 1532 3675 L 1532 1815 L 20000 1815 L 20000 16252 C 19298 16252 18595 16352 18595 16352 M 2972 1815 L 2972 0 L 21600 0 L 21600 14392 C 20800 14392 20000 14467 20000 14467",
    "flowChartTerminator||il */ w 1018 21600; ir */ w 20582 21600; it */ h 3163 21600; ib */ h 18437 21600|il it ir ib| {w=21600 h=21600} M 3475 0 L 18125 0 A 3475 10800 3cd4 cd2 L 3475 21600 A 3475 10800 cd4 cd2 Z",
    "flowChartPreparation||x2 */ w 8 10|wd5 t x2 b| {w=10 h=10} M 0 5 L 2 0 L 8 0 L 10 5 L 8 10 L 2 10 Z",
    "flowChartManualInput|||l hd5 r b| {w=5 h=5} M 0 1 L 5 0 L 5 5 L 0 5 Z",
    "flowChartManualOperation||x3 */ w 4 5|wd5 t x3 b| {w=5 h=5} M 0 0 L 5 0 L 4 5 L 1 5 Z",
    "flowChartOffpageConnector||y1 */ h 4 5|l t r y1| {w=10 h=10} M 0 0 L 10 0 L 10 8 L 5 10 L 0 8 Z",
    "flowChartPunchedCard|||l hd5 r b| {w=5 h=5} M 0 1 L 1 0 L 5 0 L 5 5 L 0 5 Z",
    "flowChartPunchedTape||ib */ h 4 5|l hd5 r ib| {w=20 h=20} M 0 2 A 5 2 cd2 -10800000 A 5 2 cd2 cd2 L 20 18 A 5 2 0 -10800000 A 5 2 0 cd2 Z",
    "flowChartSummingJunction||idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| E hc vc wd2 hd2| {f=none} M il it L ir ib M ir it L il ib",
    "flowChartOr||idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| E hc vc wd2 hd2| {f=none} M hc t L hc b M l vc L r vc",
    "flowChartCollate||ir */ w 3 4; ib */ h 3 4|wd4 hd4 ir ib| {w=2 h=2} M 0 0 L 2 0 L 1 1 L 2 2 L 0 2 L 1 1 Z",
    "flowChartSort||ir */ w 3 4; ib */ h 3 4|wd4 hd4 ir ib| {w=2 h=2} M 0 1 L 1 0 L 2 1 L 1 2 Z| {f=none w=2 h=2} M 0 1 L 2 1",
    "flowChartExtract||x2 */ w 3 4|wd4 vc x2 b| {w=2 h=2} M 0 2 L 1 0 L 2 2 Z",
    "flowChartMerge||x2 */ w 3 4|wd4 t x2 vc| {w=2 h=2} M 0 0 L 2 0 L 1 2 Z",
    "flowChartOfflineStorage||x4 */ w 3 4|wd4 t x4 vc| {s=0 w=2 h=2} M 0 0 L 2 0 L 1 2 Z| {f=none w=5 h=5} M 2 4 L 3 4| {f=none w=2 h=2} M 0 0 L 2 0 L 1 2 Z",
    "flowChartOnlineStorage||x2 */ w 5 6|wd6 t x2 b| {w=6 h=6} M 1 0 L 6 0 A 1 3 3cd4 -10800000 L 1 6 A 1 3 cd4 cd2 Z",
    "flowChartDelay||idx cos wd2 2700000; idy sin hd2 2700000; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|l it ir ib| M l t L hc t A wd2 hd2 3cd4 cd2 L l b Z",
    "flowChartMagneticTape||idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0; ang at2 w h|il it ir ib| M hc b A wd2 hd2 cd4 cd4 A wd2 hd2 cd2 cd4 A wd2 hd2 3cd4 cd4 A wd2 hd2 0 ang L r ib L r b Z",
    "flowChartMagneticDisk||y3 */ h 5 6|l hd3 r y3| {s=0 w=6 h=6} M 0 1 A 3 1 cd2 cd2 L 6 5 A 3 1 0 cd2 Z| {f=none w=6 h=6} M 6 1 A 3 1 0 cd2| {f=none w=6 h=6} M 0 1 A 3 1 cd2 cd2 L 6 5 A 3 1 0 cd2 Z",
    "flowChartMagneticDrum||x2 */ w 2 3|wd6 t x2 b| {s=0 w=6 h=6} M 1 0 L 5 0 A 1 3 3cd4 cd2 L 1 6 A 1 3 cd4 cd2 Z| {f=none w=6 h=6} M 5 6 A 1 3 cd4 cd2| {f=none w=6 h=6} M 1 0 L 5 0 A 1 3 3cd4 cd2 L 1 6 A 1 3 cd4 cd2 Z",
    "flowChartDisplay||x2 */ w 5 6|wd6 t x2 b| {w=6 h=6} M 0 3 L 1 0 L 5 0 A 1 3 3cd4 cd2 L 1 6 Z",
    "irregularSeal1||il */ w 4627 21600; it */ h 6320 21600; ir */ w 16702 21600; ib */ h 13937 21600|il it ir ib| {w=21600 h=21600} M 10800 5800 L 14522 0 L 14155 5325 L 18380 4457 L 16702 7315 L 21097 8137 L 17607 10475 L 21600 13290 L 16837 12942 L 18145 18095 L 14020 14457 L 13247 19737 L 10532 14935 L 8485 21600 L 7715 15627 L 4762 17617 L 5667 13937 L 135 14587 L 3722 11775 L 0 8615 L 4627 7617 L 370 2295 L 7312 6320 L 8352 2295 Z",
    "irregularSeal2||il */ w 5372 21600; it */ h 6382 21600; ir */ w 14640 21600; ib */ h 15935 21600|il it ir ib| {w=21600 h=21600} M 11462 4342 L 14790 0 L 14525 5777 L 18007 3172 L 16380 6532 L 21600 6645 L 16985 9402 L 18270 11290 L 16380 12310 L 18877 15632 L 14640 14350 L 14942 17370 L 12180 15935 L 11612 18842 L 9872 17370 L 8700 19712 L 7527 18125 L 4917 21600 L 4805 18240 L 1285 17825 L 3330 15370 L 0 12877 L 3935 11592 L 1172 8270 L 5372 7817 L 4502 3625 L 8550 6382 L 9722 1887 Z",
    "ribbon|adj1 16667 adj2 50000|a1 pin 0 adj1 33333; a2 pin 25000 adj2 75000; x10 +- r 0 wd8; dx2 */ w a2 200000; x2 +- hc 0 dx2; x9 +- hc dx2 0; x3 +- x2 wd32 0; x8 +- x9 0 wd32; x5 +- x2 wd8 0; x6 +- x9 0 wd8; x4 +- x5 0 wd32; x7 +- x6 wd32 0; y1 */ h a1 200000; y2 */ h a1 100000; y4 +- b 0 y2; y3 */ y4 1 2; hR */ h a1 400000; y5 +- b 0 hR; y6 +- y2 0 hR|x2 y2 x9 b| {s=0} M l t L x4 t A wd32 hR 3cd4 cd2 L x3 y1 A wd32 hR 3cd4 -10800000 L x8 y2 A wd32 hR cd4 -10800000 L x7 y1 A wd32 hR cd4 cd2 L r t L x10 y3 L r y4 L x9 y4 L x9 y5 A wd32 hR 0 cd4 L x3 b A wd32 hR cd4 cd4 L x2 y4 L l y4 L wd8 y3 Z| {s=0 f=darkenLess} M x5 hR A wd32 hR 0 cd4 L x3 y1 A wd32 hR 3cd4 -10800000 L x5 y2 Z M x6 hR A wd32 hR cd2 -5400000 L x8 y1 A wd32 hR 3cd4 cd2 L x6 y2 Z| {f=none} M l t L x4 t A wd32 hR 3cd4 cd2 L x3 y1 A wd32 hR 3cd4 -10800000 L x8 y2 A wd32 hR cd4 -10800000 L x7 y1 A wd32 hR cd4 cd2 L r t L x10 y3 L r y4 L x9 y4 L x9 y5 A wd32 hR 0 cd4 L x3 b A wd32 hR cd4 cd4 L x2 y4 L l y4 L wd8 y3 Z M x5 hR L x5 y2 M x6 y2 L x6 hR M x2 y4 L x2 y6 M x9 y6 L x9 y4",
    "ellipseRibbon|adj1 25000 adj2 50000 adj3 12500|a1 pin 0 adj1 100000; a2 pin 25000 adj2 75000; a3 pin 0 adj3 a1; dx2 */ w a2 200000; x2 +- hc 0 dx2; x3 +- x2 wd8 0; x4 +- r 0 x3; x5 +- r 0 x2; x6 +- r 0 wd8; dy1 */ h a3 100000; f1 */ 4 dy1 w; q1 */ x3 x3 w; q2 +- x3 0 q1; y1 */ f1 q2 1; cx1 */ x3 1 2; cy1 */ f1 cx1 1; cx2 +- r 0 cx1; qq */ h a1 100000; dy3 +- qq 0 dy1; q3 */ x2 x2 w; q4 +- x2 0 q3; q5 */ f1 q4 1; y3 +- q5 dy3 0; q6 +- dy1 dy3 y3; q7 +- q6 dy1 0; cy3 +- q7 dy3 0; rh +- b 0 qq; q8 */ dy1 14 16; y2 +/ q8 rh 2; y5 +- q5 rh 0; y6 +- y3 rh 0; cx4 */ x2 1 2; q9 */ f1 cx4 1; cy4 +- q9 rh 0; cx5 +- r 0 cx4; cy6 +- cy3 rh 0; y7 +- y1 dy3 0; cy7 +- qq qq y7|x2 qq x5 y6| {s=0} M l t Q cx1 cy1 x3 y1 L x2 y3 Q hc cy3 x5 y3 L x4 y1 Q cx2 cy1 r t L x6 y2 L r rh Q cx5 cy4 x5 y5 L x5 y6 Q hc cy6 x2 y6 L x2 y5 Q cx4 cy4 l rh L wd8 y2 Z| {s=0 f=darkenLess} M x3 y7 L x3 y1 L x2 y3 Q hc cy3 x5 y3 L x4 y1 L x4 y7 Q hc cy7 x3 y7 Z| {f=none} M l t Q cx1 cy1 x3 y1 L x2 y3 Q hc cy3 x5 y3 L x4 y1 Q cx2 cy1 r t L x6 y2 L r rh Q cx5 cy4 x5 y5 L x5 y6 Q hc cy6 x2 y6 L x2 y5 Q cx4 cy4 l rh L wd8 y2 Z M x2 y5 L x2 y3 M x5 y3 L x5 y5 M x3 y1 L x3 y7 M x4 y7 L x4 y1",
    "leftRightRibbon|adj1 50000 adj2 50000 adj3 16667|a3 pin 0 adj3 33333; m1 +- 100000 0 a3; a1 pin 0 adj1 m1; w1 +- wd2 0 wd32; m2 */ 100000 w1 ss; a2 pin 0 adj2 m2; x1 */ ss a2 100000; x4 +- r 0 x1; dy1 */ h a1 200000; dy2 */ h a3 -200000; ly1 +- vc dy2 dy1; ry4 +- vc dy1 dy2; ly2 +- ly1 dy1 0; ry3 +- b 0 ly2; ly4 */ ly2 2 1; ry1 +- b 0 ly4; ly3 +- ly4 0 ly1; ry2 +- b 0 ly3; hR */ a3 ss 400000; x2 +- hc 0 wd32; x3 +- hc wd32 0; y1 +- ly1 hR 0; y2 +- ry2 0 hR|x1 ly1 x4 ry4| {s=0} M l ly2 L x1 t L x1 ly1 L hc ly1 A wd32 hR 3cd4 cd2 A wd32 hR 3cd4 -10800000 L x4 ry2 L x4 ry1 L r ry3 L x4 b L x4 ry4 L hc ry4 A wd32 hR cd4 cd4 L x2 ly3 L x1 ly3 L x1 ly4 Z| {s=0 f=darkenLess} M x3 y1 A wd32 hR 0 cd4 A wd32 hR 3cd4 -10800000 L x3 ry2 Z| {f=none} M l ly2 L x1 t L x1 ly1 L hc ly1 A wd32 hR 3cd4 cd2 A wd32 hR 3cd4 -10800000 L x4 ry2 L x4 ry1 L r ry3 L x4 b L x4 ry4 L hc ry4 A wd32 hR cd4 cd4 L x2 ly3 L x1 ly3 L x1 ly4 Z M x3 y1 L x3 ry2 M x2 y2 L x2 ly3",
    "verticalScroll|adj 12500|a pin 0 adj 25000; ch */ ss a 100000; ch2 */ ch 1 2; ch4 */ ch 1 4; x3 +- ch ch2 0; x4 +- ch ch 0; x6 +- r 0 ch; x7 +- r 0 ch2; y3 +- b 0 ch; y4 +- b 0 ch2|ch ch x6 y4| {s=0} M ch2 b A ch2 ch2 cd4 -5400000 L ch2 y4 A ch4 ch4 cd4 -10800000 L ch y3 L ch ch2 A ch2 ch2 cd2 cd4 L x7 t A ch2 ch2 3cd4 cd2 L x6 ch L x6 y4 A ch2 ch2 0 cd4 Z M x4 ch2 A ch2 ch2 0 cd4 A ch4 ch4 cd4 cd2 Z| {s=0 f=darkenLess} M x4 ch2 A ch2 ch2 0 cd4 A ch4 ch4 cd4 cd2 Z M ch y4 A ch2 ch2 0 16200000 A ch4 ch4 3cd4 cd2 Z| {f=none} M ch y3 L ch ch2 A ch2 ch2 cd2 cd4 L x7 t A ch2 ch2 3cd4 cd2 L x6 ch L x6 y4 A ch2 ch2 0 cd4 L ch2 b A ch2 ch2 cd4 cd2 Z M x3 t A ch2 ch2 3cd4 cd2 A ch4 ch4 cd4 cd2 L x4 ch2 M x6 ch L x3 ch M ch2 y3 A ch4 ch4 3cd4 cd2 L ch y4 M ch2 b A ch2 ch2 cd4 -5400000 L ch y3",
    "wave|adj1 12500 adj2 0|a1 pin 0 adj1 20000; a2 pin -10000 adj2 10000; y1 */ h a1 100000; dy2 */ y1 10 3; y2 +- y1 0 dy2; y3 +- y1 dy2 0; y4 +- b 0 y1; y5 +- y4 0 dy2; y6 +- y4 dy2 0; of2 */ w a2 50000; dx2 ?: of2 0 of2; x2 +- l 0 dx2; dx5 ?: of2 of2 0; x5 +- r 0 dx5; dx3 +/ dx2 x5 3; x3 +- x2 dx3 0; x4 +/ x3 x5 2; x6 +- l dx5 0; x10 +- r dx2 0; x7 +- x6 dx3 0; x8 +/ x7 x10 2; il max x2 x6; it */ h a1 50000; ir min x5 x10; ib +- b 0 it|il it ir ib| M x2 y1 C x3 y2 x4 y3 x5 y1 L x10 y4 C x8 y6 x7 y5 x6 y4 Z",
    "doubleWave|adj1 6250 adj2 0|a1 pin 0 adj1 12500; a2 pin -10000 adj2 10000; y1 */ h a1 100000; dy2 */ y1 10 3; y2 +- y1 0 dy2; y3 +- y1 dy2 0; y4 +- b 0 y1; y5 +- y4 0 dy2; y6 +- y4 dy2 0; of2 */ w a2 50000; dx2 ?: of2 0 of2; x2 +- l 0 dx2; dx8 ?: of2 of2 0; x8 +- r 0 dx8; dx3 +/ dx2 x8 6; x3 +- x2 dx3 0; dx4 +/ dx2 x8 3; x4 +- x2 dx4 0; x5 +/ x2 x8 2; x6 +- x5 dx3 0; x7 +/ x6 x8 2; x9 +- l dx8 0; x15 +- r dx2 0; x10 +- x9 dx3 0; x11 +- x9 dx4 0; x12 +/ x9 x15 2; x13 +- x12 dx3 0; x14 +/ x13 x15 2; il max x2 x9; it */ h a1 50000; ir min x8 x15; ib +- b 0 it|il it ir ib| M x2 y1 C x3 y2 x4 y3 x5 y1 C x6 y2 x7 y3 x8 y1 L x15 y4 C x14 y6 x13 y5 x12 y4 C x11 y6 x10 y5 x9 y4 Z",
    "wedgeRectCallout|adj1 -20833 adj2 62500|dx */ w adj1 100000; dy */ h adj2 100000; xP +- hc dx 0; yP +- vc dy 0; dq */ dx h w; ady abs dy; adq abs dq; dz +- ady 0 adq; g1 ?: dx 7 2; g2 ?: dx 10 5; x1 */ w g1 12; x2 */ w g2 12; g3 ?: dy 7 2; g4 ?: dy 10 5; y1 */ h g3 12; y2 */ h g4 12; t1 ?: dx l xP; xl ?: dz l t1; t2 ?: dy x1 xP; xt ?: dz t2 x1; t3 ?: dx xP r; xr ?: dz r t3; t4 ?: dy xP x1; xb ?: dz t4 x1; t5 ?: dx y1 yP; yl ?: dz y1 t5; t6 ?: dy t yP; yt ?: dz t6 t; t7 ?: dx yP y1; yr ?: dz y1 t7; t8 ?: dy yP b; yb ?: dz t8 b|| M l t L x1 t L xt yt L x2 t L r t L r y1 L xr yr L r y2 L r b L x2 b L xb yb L x1 b L l b L l y2 L xl yl L l y1 Z",
    "wedgeRoundRectCallout|adj1 -20833 adj2 62500 adj3 16667|dx */ w adj1 100000; dy */ h adj2 100000; xP +- hc dx 0; yP +- vc dy 0; dq */ dx h w; ady abs dy; adq abs dq; dz +- ady 0 adq; g1 ?: dx 7 2; g2 ?: dx 10 5; x1 */ w g1 12; x2 */ w g2 12; g3 ?: dy 7 2; g4 ?: dy 10 5; y1 */ h g3 12; y2 */ h g4 12; t1 ?: dx l xP; xl ?: dz l t1; t2 ?: dy x1 xP; xt ?: dz t2 x1; t3 ?: dx xP r; xr ?: dz r t3; t4 ?: dy xP x1; xb ?: dz t4 x1; t5 ?: dx y1 yP; yl ?: dz y1 t5; t6 ?: dy t yP; yt ?: dz t6 t; t7 ?: dx yP y1; yr ?: dz y1 t7; t8 ?: dy yP b; yb ?: dz t8 b; u1 */ ss adj3 100000; u2 +- r 0 u1; v2 +- b 0 u1; il */ u1 29289 100000; ir +- r 0 il; ib +- b 0 il|il il ir ib| M l u1 A u1 u1 cd2 cd4 L x1 t L xt yt L x2 t L u2 t A u1 u1 3cd4 cd4 L r y1 L xr yr L r y2 L r v2 A u1 u1 0 cd4 L x2 b L xb yb L x1 b L u1 b A u1 u1 cd4 cd4 L l y2 L xl yl L l y1 Z",
    "wedgeEllipseCallout|adj1 -20833 adj2 62500|dx */ w adj1 100000; dy */ h adj2 100000; xP +- hc dx 0; yP +- vc dy 0; sdx */ dx h 1; sdy */ dy w 1; pang at2 sdx sdy; sa +- pang 660000 0; ea +- pang 0 660000; dx1 cos wd2 sa; dy1 sin hd2 sa; x1 +- hc dx1 0; y1 +- vc dy1 0; dx2 cos wd2 ea; dy2 sin hd2 ea; s1 at2 dx1 dy1; e1 at2 dx2 dy2; w1 +- e1 0 s1; w2 +- w1 21600000 0; sw ?: w1 w1 w2; idx cos wd2 2700000; idy sin hd2 2700000; il +- hc 0 idx; ir +- hc idx 0; it +- vc 0 idy; ib +- vc idy 0|il it ir ib| M xP yP L x1 y1 A wd2 hd2 s1 sw Z",
    "cloud||il */ w 2977 21600; it */ h 3262 21600; ir */ w 17087 21600; ib */ h 17337 21600|il it ir ib| {w=43200 h=43200} M 3900 14370 A 6753 9190 -11429249 7426832 A 5333 7267 -8646143 5396714 A 4365 5945 -8748475 5983381 A 4857 6595 -7859164 7034504 A 5333 7273 -4722533 6541615 A 6775 9220 -2776035 7816140 A 5785 7867 37501 6842000 A 6752 9215 1347096 6910353 A 7720 10543 3974558 4542661 A 4360 5918 -16496525 8804134 A 4345 5945 -14809710 9151131 Z| {f=none w=43200 h=43200} M 4693 26177 A 4345 5945 5204520 1585770 M 6928 34899 A 4360 5918 4416628 686848 M 16478 39090 A 6752 9215 8257449 844866 M 28827 34751 A 6752 9215 387196 959901 M 34129 22954 A 5785 7867 -4217541 4255042 M 41798 15354 A 5333 7273 1819082 1665090 M 38324 5426 A 4857 6595 -824660 891534 M 29078 3952 A 4857 6595 -8950887 1091722 M 22141 4720 A 4365 5945 -9809656 1061181 M 14000 5192 A 6753 9190 -4002417 739161 M 4127 15789 A 6753 9190 9459261 711490",
    "cloudCallout|adj1 -20833 adj2 62500|dx */ w adj1 100000; dy */ h adj2 100000; xP +- hc dx 0; yP +- vc dy 0; ht cat2 hd2 dx dy; wt sat2 wd2 dx dy; g2 cat2 wd2 ht wt; g3 sat2 hd2 ht wt; g4 +- hc g2 0; g5 +- vc g3 0; g6 +- g4 0 xP; g7 +- g5 0 yP; g8 mod g6 g7 0; g9 */ ss 6600 21600; g10 +- g8 0 g9; g11 */ g10 1 3; g12 */ ss 1800 21600; g13 +- g11 g12 0; g14 */ g13 g6 g8; g15 */ g13 g7 g8; g16 +- g14 xP 0; g17 +- g15 yP 0; g18 */ ss 4800 21600; g19 */ g11 2 1; g20 +- g18 g19 0; g21 */ g20 g6 g8; g22 */ g20 g7 g8; g23 +- g21 xP 0; g24 +- g22 yP 0; g25 */ ss 1200 21600; g26 */ ss 600 21600; il */ w 2977 21600; it */ h 3262 21600; ir */ w 17087 21600; ib */ h 17337 21600|il it ir ib| {w=43200 h=43200} M 3900 14370 A 6753 9190 -11429249 7426832 A 5333 7267 -8646143 5396714 A 4365 5945 -8748475 5983381 A 4857 6595 -7859164 7034504 A 5333 7273 -4722533 6541615 A 6775 9220 -2776035 7816140 A 5785 7867 37501 6842000 A 6752 9215 1347096 6910353 A 7720 10543 3974558 4542661 A 4360 5918 -16496525 8804134 A 4345 5945 -14809710 9151131 Z| E g23 g24 g12 g12| E g16 g17 g25 g25| E xP yP g26 g26| {f=none w=43200 h=43200} M 4693 26177 A 4345 5945 5204520 1585770 M 6928 34899 A 4360 5918 4416628 686848 M 16478 39090 A 6752 9215 8257449 844866 M 28827 34751 A 6752 9215 387196 959901 M 34129 22954 A 5785 7867 -4217541 4255042 M 41798 15354 A 5333 7273 1819082 1665090 M 38324 5426 A 4857 6595 -824660 891534 M 29078 3952 A 4857 6595 -8950887 1091722 M 22141 4720 A 4365 5945 -9809656 1061181 M 14000 5192 A 6753 9190 -4002417 739161 M 4127 15789 A 6753 9190 9459261 711490",
    "mathPlus|adj1 23520|a1 pin 0 adj1 73490; dx1 */ w 73490 200000; dy1 */ h 73490 200000; dx2 */ ss a1 200000; x1 +- hc 0 dx1; x2 +- hc 0 dx2; x3 +- hc dx2 0; x4 +- hc dx1 0; y1 +- vc 0 dy1; y2 +- vc 0 dx2; y3 +- vc dx2 0; y4 +- vc dy1 0|x1 y2 x4 y3| M x1 y2 L x2 y2 L x2 y1 L x3 y1 L x3 y2 L x4 y2 L x4 y3 L x3 y3 L x3 y4 L x2 y4 L x2 y3 L x1 y3 Z",
    "mathMinus|adj1 23520|a1 pin 0 adj1 100000; dy1 */ h a1 200000; dx1 */ w 73490 200000; y1 +- vc 0 dy1; y2 +- vc dy1 0; x1 +- hc 0 dx1; x2 +- hc dx1 0|x1 y1 x2 y2| M x1 y1 L x2 y1 L x2 y2 L x1 y2 Z",
    "mathMultiply|adj1 23520|a1 pin 0 adj1 51965; th */ ss a1 100000; a at2 w h; sa sin 1 a; ca cos 1 a; ta tan 1 a; dl mod w h 0; rw */ dl 51965 100000; lM +- dl 0 rw; xM */ ca lM 2; yM */ sa lM 2; dxAM */ sa th 2; dyAM */ ca th 2; xA +- xM 0 dxAM; yA +- yM dyAM 0; xB +- xM dxAM 0; yB +- yM 0 dyAM; xBC +- hc 0 xB; yBC */ xBC ta 1; yC +- yBC yB 0; xD +- r 0 xB; xE +- r 0 xA; yFE +- vc 0 yA; xFE */ yFE 1 ta; xF +- xE 0 xFE; xL +- xA xFE 0; yG +- b 0 yA; yH +- b 0 yB; yI +- b 0 yC|xA yB xE yH| M xA yA L xB yB L hc yC L xD yB L xE yA L xF vc L xE yG L xD yH L hc yI L xB yH L xA yG L xL vc Z",
    "mathDivide|adj1 23520 adj2 5880 adj3 11760|a1 pin 1000 adj1 36745; ma1 +- 0 0 a1; m3h +/ 73490 ma1 4; m3w */ 36745 w h; m3 min m3h m3w; a3 pin 1000 adj3 m3; m4 */ -4 a3 1; m2 +- 73490 m4 a1; a2 pin 0 adj2 m2; dy1 */ h a1 200000; yg */ h a2 100000; rad */ h a3 100000; dx1 */ w 73490 200000; y3 +- vc 0 dy1; y4 +- vc dy1 0; aa +- yg rad 0; y2 +- y3 0 aa; y5 +- b 0 y2; x1 +- hc 0 dx1; x3 +- hc dx1 0|x1 y3 x3 y4| E hc y2 rad rad E hc y5 rad rad M x1 y3 L x3 y3 L x3 y4 L x1 y4 Z",
    "mathEqual|adj1 23520 adj2 11760|a1 pin 0 adj1 36745; a2 pin 0 adj2 100000; dy1 */ h a1 100000; dy2 */ h a2 200000; dx1 */ w 73490 200000; y2 +- vc 0 dy2; y3 +- vc dy2 0; y1 +- y2 0 dy1; y4 +- y3 dy1 0; x1 +- hc 0 dx1; x2 +- hc dx1 0|x1 y1 x2 y4| M x1 y1 L x2 y1 L x2 y2 L x1 y2 Z M x1 y3 L x2 y3 L x2 y4 L x1 y4 Z",
    "mathNotEqual|adj1 23520 adj2 6600000 adj3 11760|a1 pin 0 adj1 50000; a3 pin 0 adj3 100000; dy1 */ h a1 100000; dy2 */ h a3 200000; dx1 */ w 73490 200000; y2 +- vc 0 dy2; y3 +- vc dy2 0; y1 +- y2 0 dy1; y4 +- y3 dy1 0; x1 +- hc 0 dx1; x8 +- hc dx1 0; cra +- adj2 0 cd4; tn tan 1 cra; ofs */ hd2 tn 1; cw cos 1 cra; hw */ dy1 1 cw; hw2 */ hw 1 2; q1 */ y1 tn 1; q2 */ y2 tn 1; q3 */ y3 tn 1; q4 */ y4 tn 1; lt +- hc ofs hw2; rt +- lt hw 0; p1 +- lt 0 q1; p2 +- lt 0 q2; p3 +- lt 0 q3; p4 +- lt 0 q4; s1 +- p1 hw 0; s2 +- p2 hw 0; s3 +- p3 hw 0; s4 +- p4 hw 0; qb */ h tn 1; lb +- lt 0 qb; rb +- lb hw 0|x1 y1 x8 y4| M x1 y1 L p1 y1 L lt t L rt t L s1 y1 L x8 y1 L x8 y2 L s2 y2 L s3 y3 L x8 y3 L x8 y4 L s4 y4 L rb b L lb b L p4 y4 L x1 y4 L x1 y3 L p3 y3 L p2 y2 L x1 y2 Z",
    "funnel||rx */ w 1 2; ry */ h 1 6; ix */ w 9 20; iy */ h 2 15; x1 */ w 3 8; x2 */ w 5 8; y2 */ h 11 12; sx */ w 1 8; sy */ h 1 16|| M l ry A rx ry cd2 cd2 L x2 y2 A sx sy 0 cd2 Z M sx ry A ix iy cd2 -21600000 Z",
    "cornerTabs||m */ ss 1 14; x1 +- r 0 m; y1 +- b 0 m|| M l t L m t L l m Z M x1 t L r t L r m Z M l y1 L m b L l b Z M r y1 L r b L x1 b Z",
    "squareTabs||m */ ss 1 14; x1 +- r 0 m; y1 +- b 0 m|| M l t L m t L m m L l m Z M x1 t L r t L r m L x1 m Z M l y1 L m y1 L m b L l b Z M x1 y1 L r y1 L r b L x1 b Z",
    "plaqueTabs||m */ ss 1 14; x1 +- r 0 m; y1 +- b 0 m|| M l t L m t A m m 0 cd4 Z M x1 t L r t L r m A m m cd4 cd4 Z M l y1 A m m 3cd4 cd4 L l b Z M r y1 L r b L x1 b A m m cd2 cd4 Z",
    "chartX|||| {f=none} M l t L r b M l b L r t",
    "chartPlus|||| {f=none} M hc t L hc b M l vc L r vc",
    "chartStar|||| {f=none} M l t L r b M l b L r t M hc t L hc b",
    "actionButtonBlank|||| M l t L r t L r b L l b Z",
    "actionButtonBackPrevious||d */ ss 3 8; y1 +- vc 0 d; y2 +- vc d 0; x1 +- hc 0 d; x2 +- hc d 0|| M l t L r t L r b L l b Z| {f=darken} M x1 vc L x2 y1 L x2 y2 Z",
    "actionButtonBeginning||d */ ss 3 8; y1 +- vc 0 d; y2 +- vc d 0; x1 +- hc 0 d; x2 +- hc d 0; q */ ss 3 32; q2 */ ss 3 16; x3 +- x1 q 0; x4 +- x1 q2 0|| M l t L r t L r b L l b Z| {f=darken} M x4 vc L x2 y1 L x2 y2 Z M x3 y1 L x1 y1 L x1 y2 L x3 y2 Z",
    "actionButtonDocument||d */ ss 3 8; y1 +- vc 0 d; y2 +- vc d 0; e */ ss 9 32; x1 +- hc 0 e; x2 +- hc e 0; f */ ss 3 16; x3 +- x2 0 f; y3 +- y1 f 0|| M l t L r t L r b L l b Z| {f=darkenLess} M x1 y1 L x3 y1 L x3 y3 L x2 y3 L x2 y2 L x1 y2 Z| {f=darken} M x3 y1 L x3 y3 L x2 y3 Z",
    "actionButtonHome||u */ ss 3 64; y1 */ u -8 1; y1 +- vc y1 0; x1 */ u -8 1; x1 +- hc x1 0; x2 */ u 8 1; x2 +- hc x2 0; b1 */ u 6 1; x3 +- hc 0 b1; x4 +- hc b1 0; b2 */ u 8 1; y2 +- vc b2 0; c1 */ u 3 1; x5 +- hc c1 0; c2 */ u 5 1; x6 +- hc c2 0; c3 */ u 7 1; y3 +- vc 0 c3; y4 +- vc 0 c1; x7 +- hc 0 u; x8 +- hc u 0; c4 */ u 4 1; y5 +- vc c4 0|| M l t L r t L r b L l b Z| {f=darkenLess} M x3 vc L x4 vc L x4 y2 L x3 y2 Z M x5 y3 L x6 y3 L x6 y4 L x5 c2 Z| {f=darken} M hc y1 L x1 vc L x2 vc Z M x7 y5 L x8 y5 L x8 y2 L x7 y2 Z",
    "actionButtonHelp||u */ ss 3 64; v1 */ u 6 1; y1 +- vc 0 v1; r1 */ u 9 2; r2 */ u 5 2; x1 +- hc 0 r1; x2 +- hc 0 r2; y2 */ u 7 2; y2 +- vc 0 y2; d */ u 6 1; dy +- vc d 0; dr */ u 7 4; k */ u 9 8; x3 +- hc k 0; x4 +- hc 0 k; e */ u 3 1; y3 +- vc e 0; y4 +- vc 0 0|| M l t L r t L r b L l b Z| {f=darken} M x1 y2 A r1 r1 cd2 13500000 L x3 y3 L x4 y3 L x4 y4 L hc vc A r2 r2 2700000 -13500000 Z E hc dy dr dr",
    "actionButtonInformation||u */ ss 3 64; d */ ss 3 8; q */ u 5 1; yd +- vc 0 q; q1 */ u 6 1; yd +- vc 0 q1; dr */ u 3 2; a1 */ u 3 1; x1 +- hc 0 a1; x2 +- hc a1 0; k */ u 7 4; x3 +- hc 0 k; x4 +- hc k 0; y1 +- vc 0 a1; b1 */ u 2 1; y2 +- vc 0 b1; b2 */ u 5 1; y3 +- vc b2 0; b3 */ u 6 1; y4 +- vc b3 0|| M l t L r t L r b L l b Z| {f=darken} E hc vc d d| {f=lighten} E hc yd dr dr M x1 y1 L x4 y1 L x4 y3 L x2 y3 L x2 y4 L x1 y4 L x1 y3 L x3 y3 L x3 y2 L x1 y2 Z",
    "actionButtonReturn||u */ ss 3 64; a1 */ u 8 1; a2 */ u 4 1; a3 */ u 6 1; a4 */ u 2 1; x1 +- hc 0 a1; x2 +- hc 0 a2; x3 +- hc a1 0; x4 +- hc a4 0; x5 +- hc a3 0; x6 */ u 0 1; x6 +- hc x6 0; x7 +- hc a2 0; y1 +- vc 0 a1; y2 +- vc 0 a2; y3 +- vc a4 0; y4 +- vc a2 0; y5 +- vc a1 0; r1 */ u 6 1; r2 */ u 2 1|| M l t L r t L r b L l b Z| {f=darken} M x7 y1 L x3 y2 L x5 y2 L x5 y3 A r1 r1 0 cd4 L x4 y5 L x2 y5 L x4 y5 L hc y5 A a1 r1 cd4 cd4 L x1 y2 L x2 y2 L x2 y3 A r2 r2 cd2 -5400000 L hc y4 A r2 r2 cd4 -5400000 L x4 y2 L x6 y2 Z",
    "actionButtonSound||u */ ss 3 64; a1 */ u 8 1; a2 */ u 3 1; a4 */ u 2 1; a5 */ u 4 1; a6 */ u 6 1; x1 +- hc 0 a1; x2 +- hc 0 a2; x3 +- hc a4 0; x4 +- hc a5 0; x5 +- hc a1 0; y1 +- vc 0 a1; y2 +- vc 0 a2; y3 +- vc a2 0; y4 +- vc a1 0; y5 +- vc 0 a6; y6 +- vc a6 0|| M l t L r t L r b L l b Z| {f=darken} M x1 y2 L x2 y2 L x3 y1 L x3 y4 L x2 y3 L x1 y3 Z| {f=none} M x4 y2 L x5 y5 M x4 vc L x5 vc M x4 y3 L x5 y6",
    "actionButtonMovie||u */ ss 3 64; a1 */ u 8 1; a2 */ u 4 1; a3 */ u 5 1; x1 +- hc 0 a1; x2 +- hc a3 0; x3 +- hc a1 0; y1 +- vc 0 a2; y2 +- vc a2 0; b1 */ u 2 1; y3 +- vc 0 b1; y4 +- vc b1 0; y5 */ u 3 1; y6 +- vc 0 y5; y7 +- vc y5 0|| M l t L r t L r b L l b Z| {f=darken} M x1 y1 L x2 y1 L x2 y3 L x3 y6 L x3 y7 L x2 y4 L x2 y2 L x1 y2 Z",
    "flowChartOffline|||| M l t L r t L r b L l b Z",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_sane() {
        let builtin = Guides::new(1.0, 1.0, HashMap::new());
        for l in TABLE {
            let p: Vec<&str> = l.split('|').collect();
            assert!(p.len() >= 5, "{l}");
            // each name used in a path or a formula must be known by then
            let mut known: Vec<&str> = p[1].split_ascii_whitespace().step_by(2).collect();
            let ok = |known: &Vec<&str>, t: &str| t.parse::<f64>().is_ok() || known.contains(&t) || builtin.get(t) != 0.0 || ["l", "t"].contains(&t);
            for f in p[2].split(';').filter(|f| !f.trim().is_empty()) {
                let t: Vec<&str> = f.split_ascii_whitespace().collect();
                assert!(t[2..].iter().all(|a| ok(&known, a)), "{}: {f}", p[0]);
                let n = match t[1] {
                    "sqrt" | "abs" | "val" => 1,
                    "at2" | "cos" | "sin" | "tan" | "max" | "min" => 2,
                    _ => 3,
                };
                assert_eq!(t.len() - 2, n, "{}: {f}", p[0]);
                known.push(t[0]);
            }
            for s in &p[4..] {
                let body = s.trim().strip_prefix('{').and_then(|b| b.split_once('}')).map_or(s.trim(), |b| b.1);
                let mut it = body.split_ascii_whitespace();
                while let Some(op) = it.next() {
                    let n = match op {
                        "M" | "L" => 2,
                        "A" | "Q" | "E" => 4,
                        "C" => 6,
                        "Z" => 0,
                        _ => panic!("{}: {op}", p[0]),
                    };
                    for _ in 0..n {
                        let a = it.next().unwrap();
                        assert!(ok(&known, a), "{}: {a}", p[0]);
                    }
                }
            }
        }
    }

    #[test]
    fn odd_sizes() {
        for l in TABLE {
            let n = l.split('|').next().unwrap();
            for (w, h) in [(0.0, 0.0), (10.0, 0.0), (0.0, 5.0), (1e6, 1.0)] {
                shape(n, HashMap::from([("adj1".into(), -1e9), ("adj".into(), 1e9)]), w, h);
            }
        }
        assert_eq!(shape("no such", HashMap::new(), 3.0, 2.0).text, [0.0, 0.0, 3.0, 2.0]);
    }
}
