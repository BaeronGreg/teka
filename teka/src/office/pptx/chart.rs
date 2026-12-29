//! Charts from the numbers kept in the file (the workbook inside is not opened): columns and bars, lines, areas,
//! pies and rings, points, bubbles, radars, stocks. Three-dimensional ones are drawn flat.

use super::color::Rgba;
use super::dom::Node;
use super::geom::Cmd;
use super::gfx::*;
use super::slide::{Base, Place, Show};
use super::text::{Align, Block, Fit, Para, ParaProps, Run};
use super::Part;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

const MAX_POINTS: usize = 60_000;
const MAX_SERIES: usize = 256;

struct Series<'a> {
    n: &'a Node,
    idx: usize,
    name: String,
    cats: Vec<String>,
    x: Vec<Option<f64>>,
    y: Vec<Option<f64>>,
    size: Vec<Option<f64>>,
    format: String,
}

struct Group<'a> {
    n: &'a Node,
    kind: Kind,
    series: Vec<Series<'a>>,
    /// Clustered 0, stacked 1, stacked to 100 % 2.
    stack: u8,
    axes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Ring,
    Points,
    Bubble,
    Radar,
    Stock,
}

struct Scale {
    min: f64,
    max: f64,
    step: f64,
    log: Option<f64>,
    flip: bool,
}

impl Scale {
    /// 0…1 along the axis.
    fn at(&self, v: f64) -> f64 {
        let t = match self.log {
            Some(b) => {
                let l = |v: f64| v.max(1e-300).ln() / b.ln();
                (l(v) - l(self.min)) / (l(self.max) - l(self.min)).max(1e-9)
            }
            None => (v - self.min) / (self.max - self.min).max(1e-300),
        };
        let t = if t.is_finite() { t.clamp(-10.0, 10.0) } else { 0.0 };
        if self.flip {
            1.0 - t
        } else {
            t
        }
    }

    fn ticks(&self) -> Vec<f64> {
        let mut out = Vec::new();
        if let Some(b) = self.log {
            let mut v = self.min;
            while v <= self.max * 1.0001 && out.len() < 60 {
                out.push(v);
                v *= b;
            }
            return out;
        }
        for i in 0..=200 {
            let v = self.min + self.step * f64::from(i);
            if v > self.max + self.step * 1e-6 {
                break;
            }
            // 0.30000000000000004 → 0.3
            out.push(if v.abs() < self.step * 1e-9 { 0.0 } else { v });
        }
        out
    }
}

/// Values of `numRef`, `strRef`, `numLit`… by their numbers.
fn cache<'n>(n: &'n Node, room: &mut usize) -> Option<(&'n Node, usize)> {
    let c = ["numRef", "strRef", "multiLvlStrRef"].iter().find_map(|k| n.kid(k)).map_or(Some(n), |r| r.kids.iter().find(|k| k.name.ends_with("Cache")));
    let c = c.map(|c| c.kid("numLit").or_else(|| c.kid("strLit")).unwrap_or(c))?;
    let last = c.all("pt").filter_map(|p| p.num("idx")).fold(-1.0, f64::max) as i64 + 1;
    let n = c.val("ptCount").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0).max(last).clamp(0, MAX_POINTS as i64) as usize;
    // the number of points is only a promise of the file: all the series of a chart together have this much room
    *room = room.checked_sub(n)?;
    Some((c, n))
}

fn numbers(n: Option<&Node>, room: &mut usize) -> (Vec<Option<f64>>, String) {
    let Some((c, len)) = n.and_then(|n| cache(n, room)) else { return Default::default() };
    let mut out = vec![None; len];
    for p in c.all("pt") {
        if let (Some(i), Some(v)) = (p.num("idx"), p.kid("v").and_then(|v| v.text.trim().parse::<f64>().ok())) {
            if let Some(o) = out.get_mut(i.max(0.0) as usize) {
                *o = Some(v).filter(|v| v.is_finite());
            }
        }
    }
    (out, c.kid("formatCode").map(|f| f.text.clone()).unwrap_or_default())
}

fn words(n: Option<&Node>, room: &mut usize) -> Vec<String> {
    let Some((c, len)) = n.and_then(|n| cache(n, room)) else { return Vec::new() };
    let mut out = vec![String::new(); len];
    let format = c.kid("formatCode").map(|f| f.text.as_str()).unwrap_or("General");
    // categories of several levels: the nearest one
    let c = c.kid("lvl").unwrap_or(c);
    let number = &*c.name == "numCache" || &*c.name == "numLit";
    for p in c.all("pt") {
        if let (Some(i), Some(v)) = (p.num("idx"), p.kid("v")) {
            if let Some(o) = out.get_mut(i.max(0.0) as usize) {
                *o = match v.text.trim().parse::<f64>() {
                    Ok(x) if number => show(x, format),
                    _ => v.text.replace('\r', "").trim_matches('\n').to_owned(),
                };
            }
        }
    }
    out
}

fn series<'a>(g: &'a Node, room: &mut usize) -> Vec<Series<'a>> {
    g.all("ser")
        .take(MAX_SERIES)
        .enumerate()
        .map(|(i, n)| {
            let (y, format) = numbers(n.kid("val").or_else(|| n.kid("yVal")), room);
            let tx = n.kid("tx");
            let name = words(tx, room).into_iter().next().filter(|s| !s.is_empty()).or_else(|| tx?.kid("v").map(|v| v.text.clone()));
            Series {
                n,
                idx: n.val("idx").and_then(|v| v.parse().ok()).unwrap_or(i),
                name: name.unwrap_or_default(),
                cats: words(n.kid("cat").or_else(|| n.kid("xVal")), room),
                x: numbers(n.kid("xVal"), room).0,
                size: numbers(n.kid("bubbleSize"), room).0,
                y,
                format,
            }
        })
        .collect()
}

pub fn draw(s: &Show, c: &Canvas, part: &Part, b: &Place) {
    let Some(ch) = part.root.kid("chart") else { return };
    let Some(plot) = ch.kid("plotArea") else { return };
    let d = Draw { s, c, part, b, base: part.root.kid("txPr") };
    c.place(b.m);
    let full = [0.0, 0.0, b.w, b.h];
    if let Some(p) = part.root.kid("spPr") {
        d.shape(p, full);
    } else if s.excel {
        d.boxed(full, &Fill::Solid(Rgba::WHITE), &Line::solid(d.dim(), 0.75));
    } else if (33..=40).contains(&d.number()) {
        d.boxed(full, &Fill::None, &Line::solid(d.dim().mix(Rgba::WHITE, 0.4), 0.75));
    }
    let mut room = MAX_POINTS * 16;
    let mut groups: Vec<Group> = plot
        .kids
        .iter()
        .filter_map(|n| {
            let kind = match &*n.name {
                "barChart" | "bar3DChart" if n.val("barDir") == Some("bar") => Kind::Bar,
                "barChart" | "bar3DChart" => Kind::Column,
                "lineChart" | "line3DChart" => Kind::Line,
                "areaChart" | "area3DChart" => Kind::Area,
                "pieChart" | "pie3DChart" | "ofPieChart" => Kind::Pie,
                "doughnutChart" => Kind::Ring,
                "scatterChart" => Kind::Points,
                "bubbleChart" => Kind::Bubble,
                "radarChart" => Kind::Radar,
                "stockChart" => Kind::Stock,
                _ => return None,
            };
            let stack = match n.val("grouping") {
                Some("stacked") => 1,
                Some("percentStacked") => 2,
                _ => 0,
            };
            Some(Group { n, kind, series: series(n, &mut room), stack, axes: n.all("axId").filter_map(|a| a.get("val").map(str::to_owned)).collect() })
        })
        .collect();
    let count: usize = groups.iter().flat_map(|g| &g.series).map(|s| s.y.len()).sum();
    if count > MAX_POINTS * 4 {
        groups.truncate(1);
    }
    let mut area = [8.0f64.min(b.w * 0.03), 7.0f64.min(b.h * 0.03), b.w - 8.0f64.min(b.w * 0.03), b.h - 7.0f64.min(b.h * 0.03)];
    let one = groups.iter().map(|g| g.series.len()).sum::<usize>() == 1;
    let auto = one && ch.val("autoTitleDeleted").is_none_or(|v| v == "0");
    let title = ch.kid("title");
    if title.is_some() || (auto && groups.first().is_some_and(|g| g.series.first().is_some_and(|s| !s.name.is_empty()))) {
        // several series, or one without a name, have none for the chart: Excel and PowerPoint write “Chart Title” in their own language
        let own = groups.first().and_then(|g| g.series.first()).map_or("", |s| s.name.as_str());
        let name = if one && !own.is_empty() { own } else { crate::i18n::t("Назва діаграми") };
        let t = d.title(title, name, b.w * 0.9, 1.2);
        let (w, h) = (t.width, t.height);
        let at = title.and_then(|t| manual(t, b)).map_or([(b.w - w) / 2.0, area[1] + 3.0], |m| [m[0], m[1]]);
        d.put(&t, at);
        if title.and_then(|t| t.val("overlay")) != Some("1") {
            area[1] = area[1].max(at[1] + h + 5.0);
        }
    }
    let legend = ch.kid("legend");
    if let Some(l) = legend {
        d.legend(l, &groups, &mut area);
    }
    let round = groups.iter().all(|g| matches!(g.kind, Kind::Pie | Kind::Ring));
    if round {
        let inner = manual(plot, b);
        for g in &groups {
            d.pie(g, inner.unwrap_or(area));
        }
        return;
    }
    if groups.iter().any(|g| g.kind == Kind::Radar) {
        d.radar(&groups, plot, manual(plot, b).unwrap_or(area));
        return;
    }
    d.plot(&groups, plot, area);
}

/// The place written by hand, in points of the chart.
fn manual(n: &Node, b: &Place) -> Option<Rect> {
    let m = n.path(&["layout", "manualLayout"])?;
    let v = |k: &str| m.val(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(-1.0, 2.0));
    let (x, y) = (v("x")?, v("y")?);
    Some([x * b.w, y * b.h, (x + v("w").unwrap_or(0.0)) * b.w, (y + v("h").unwrap_or(0.0)) * b.h])
}

struct Draw<'x, 'a> {
    s: &'x Show<'a>,
    c: &'x Canvas,
    part: &'x Part,
    b: &'x Place,
    /// The text of the whole chart.
    base: Option<&'x Node>,
}

/// The mark of a point: its kind, its size, the fill and the line.
type Mark = Option<(String, f64, Fill, Line)>;

/// An axis ready to be drawn.
struct Axis<'x> {
    n: &'x Node,
    id: String,
    /// The one of values (or of x in a chart of points).
    value: bool,
    across: bool,
    scale: Scale,
    labels: Vec<(f64, String)>,
    hidden: bool,
    /// Drawn at the right or at the top.
    far: bool,
}

impl Draw<'_, '_> {
    fn shape(&self, p: &Node, r: Rect) {
        let f = self.s.fill_in(p, self.s.cx(), Some(self.part), size(r)).unwrap_or(Fill::None);
        let l = p.kid("ln").map_or_else(Line::none, |l| self.s.line(&[l], None));
        self.boxed(r, &f, &l);
    }

    fn boxed(&self, r: Rect, f: &Fill, l: &Line) {
        let g = [Cmd::Move([r[0], r[1]]), Cmd::Line([r[2], r[1]]), Cmd::Line([r[2], r[3]]), Cmd::Line([r[0], r[3]]), Cmd::Close];
        self.both(&g, f, l, r);
    }

    fn both(&self, g: &[Cmd], f: &Fill, l: &Line, r: Rect) {
        if self.s.out_of_time() {
            return;
        }
        self.c.place(self.b.m);
        if !f.is_none() {
            self.c.fill(g, f, r, 0.0);
        }
        if !l.is_none() {
            self.c.stroke(g, l, r, 0.0);
        }
    }

    /// Letters of the chart, changed by the `txPr` of its part.
    fn run(&self, own: Option<&Node>) -> Run {
        let mut r = Run { size: 10.0, latin: "+mn-lt".into(), ea: "+mn-ea".into(), cs: "+mn-cs".into(), fill: Fill::Solid(self.s.cx().scheme("tx1").unwrap_or(Rgba::BLACK)), ..Run::default() };
        for t in [self.base, own].into_iter().flatten() {
            if let Some(d) = t.kid("p").and_then(|p| p.path(&["pPr", "defRPr"])) {
                self.s.run_props(&mut r, d, self.part);
            }
        }
        self.s.names(&mut r);
        r
    }

    fn text(&self, t: &str, r: &Rc<Run>, width: f64, align: Align) -> Block {
        let p = Para { props: ParaProps { align, ..ParaProps::default() }, runs: vec![(t.chars().take(400).collect(), r.clone())], end: r.clone() };
        self.s.fonts.layout(&[p], width, Fit { wrap: width < 1e5, scale: 1.0, reduce: 0.0 })
    }

    fn put(&self, b: &Block, at: [f64; 2]) {
        self.c.place(self.b.text);
        self.s.fonts.draw(self.c, b, at, 0.0);
        self.c.place(self.b.m);
    }

    /// Around its middle, turned by `deg`.
    fn put_turned(&self, b: &Block, mid: [f64; 2], deg: f64) {
        self.c.place(Mat::turn(deg).around(mid[0], mid[1]).then(self.b.text));
        self.s.fonts.draw(self.c, b, [mid[0] - b.width / 2.0, mid[1] - b.height / 2.0], 0.0);
        self.c.place(self.b.m);
    }

    fn title(&self, n: Option<&Node>, auto: &str, width: f64, k: f64) -> Block {
        let mut r = self.run(n.and_then(|n| n.kid("txPr")));
        if let Some(rich) = n.and_then(|n| n.path(&["tx", "rich"])) {
            let base = Base { size: Some(r.size * k), bold: Some(true), chart: true, ..Base::default() };
            let paras = self.s.paras(rich, &base, self.part);
            let b = self.s.fonts.layout(&paras, width, Fit { wrap: true, scale: 1.0, reduce: 0.0 });
            // aligned in its own width, not in the width it could have
            return self.s.fonts.layout(&paras, (b.widest() + 0.5).min(width), Fit { wrap: true, scale: 1.0, reduce: 0.0 });
        }
        if n.and_then(|n| n.kid("txPr")).is_none() {
            r.size *= k;
            r.bold = true;
        }
        let linked = words(n.and_then(|n| n.kid("tx")), &mut MAX_POINTS.clone()).concat();
        let t = if linked.is_empty() { auto } else { &linked };
        self.text(t, &Rc::new(r), 1e6, Align::Left)
    }

    /// The number of the look: 1…48, in rows of eight (grey, colourful, shades of the accents).
    fn number(&self) -> usize {
        self.part.root.val("style").and_then(|v| v.parse::<usize>().ok()).filter(|v| (1..=48).contains(v)).unwrap_or(2)
    }

    /// The colour of the series `i` of `n`.
    fn auto(&self, i: usize, n: usize) -> Rgba {
        let tint = |c: Rgba, v: f32| {
            use super::color::{from_lin, to_lin};
            let f = |x: f32| if v >= 0.0 { from_lin(to_lin(x) * (1.0 - v) + v) } else { from_lin(to_lin(x) * (1.0 + v)) };
            Rgba { r: f(c.r).clamp(0.0, 1.0), g: f(c.g).clamp(0.0, 1.0), b: f(c.b).clamp(0.0, 1.0), a: c.a }
        };
        match (self.number() - 1) % 8 {
            0 => tint(self.s.cx().scheme("dk1").unwrap_or(Rgba::BLACK), [0.115, 0.45, 0.22, 0.075, 0.3, 0.7][i % 6]),
            1 => self.accent(i),
            k => tint(self.accent(k - 2), -0.7 + 1.4 * (i + 1) as f32 / (n.max(i + 1) + 1) as f32),
        }
    }

    fn accent(&self, i: usize) -> Rgba {
        let c = self.s.cx().scheme(&format!("accent{}", i % 6 + 1)).unwrap_or(Rgba::BLACK);
        // the second round is darker, the third lighter
        match i / 6 % 3 {
            0 => c,
            1 => Rgba { a: c.a, ..c.mix(Rgba::BLACK, 0.4) },
            _ => Rgba { a: c.a, ..c.mix(Rgba::WHITE, 0.4) },
        }
    }

    /// The fill and the line of a series or of one of its points.
    fn look(&self, g: &Group, s: &Series, point: Option<usize>, r: Rect) -> (Fill, Line) {
        let dpt = point.and_then(|i| s.n.all("dPt").find(|d| d.val("idx").and_then(|v| v.parse::<usize>().ok()) == Some(i)));
        let vary = g.n.val("varyColors").map_or(matches!(g.kind, Kind::Pie | Kind::Ring), |v| v == "1") && (g.series.len() == 1 || matches!(g.kind, Kind::Pie | Kind::Ring));
        let own = [dpt.and_then(|d| d.kid("spPr")), s.n.kid("spPr").filter(|_| dpt.is_none_or(|d| d.kid("spPr").is_none()) )];
        let auto = if vary { self.auto(point.unwrap_or(0), s.y.len()) } else { self.auto(s.idx, g.series.len()) };
        let stroke = matches!(g.kind, Kind::Line | Kind::Points | Kind::Radar | Kind::Stock);
        let f = own.iter().flatten().find_map(|p| self.s.fill_in(p, self.s.cx(), Some(self.part), size(r))).unwrap_or(Fill::Solid(auto));
        let ln: Vec<&Node> = own.iter().flatten().filter_map(|p| p.kid("ln")).collect();
        let mut l = if ln.is_empty() { Line::none() } else { self.s.line(&ln, None) };
        if stroke && l.is_none() && !ln.iter().any(|n| n.kid("noFill").is_some()) {
            let w = if ln.iter().any(|n| n.num("w").is_some()) { l.w } else if self.number() > 32 { 3.0 } else { 2.25 };
            l = Line { cap: 1, ..Line::solid(auto, w) };
        }
        (f, l)
    }

    fn legend(&self, l: &Node, groups: &[Group], area: &mut Rect) {
        let run = Rc::new(self.run(l.kid("txPr")));
        let gone: Vec<usize> = l.all("legendEntry").filter(|e| e.val("delete") == Some("1")).filter_map(|e| e.val("idx")?.parse().ok()).collect();
        let mut items: Vec<(String, Fill, Line, bool, Mark)> = Vec::new();
        for g in groups {
            let by_point = matches!(g.kind, Kind::Pie | Kind::Ring) || (g.series.len() == 1 && groups.len() == 1 && g.n.val("varyColors") == Some("1") && matches!(g.kind, Kind::Column | Kind::Bar));
            let line = matches!(g.kind, Kind::Line | Kind::Points | Kind::Radar | Kind::Stock);
            if by_point {
                if let Some(s) = g.series.first() {
                    for i in 0..s.y.len().max(s.cats.len()).min(200) {
                        let (f, l) = self.look(g, s, Some(i), [0.0, 0.0, 8.0, 8.0]);
                        items.push((s.cats.get(i).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| (i + 1).to_string()), f, l, false, None));
                    }
                }
            } else {
                for (i, s) in g.series.iter().enumerate() {
                    let (mut f, l) = self.look(g, s, None, [0.0, 0.0, 8.0, 8.0]);
                    let (mut line, mut mark) = (line, None);
                    if line && l.is_none() {
                        // points without a line: their mark
                        if let Some(m) = self.marker(g, s, i) {
                            f = m.2.clone();
                            line = false;
                            mark = Some(m);
                        }
                    }
                    if line {
                        mark = self.marker(g, s, i);
                    }
                    items.push((if s.name.is_empty() { format!("Series{}", s.idx + 1) } else { s.name.clone() }, f, l, line, mark));
                }
            }
        }
        let turned = groups.iter().any(|g| (g.kind == Kind::Bar && g.stack == 0) || (g.kind == Kind::Column && g.stack > 0));
        let mut n = 0;
        items.retain(|_| {
            n += 1;
            !gone.contains(&(n - 1))
        });
        if items.is_empty() {
            return;
        }
        let pos = l.val("legendPos").unwrap_or("r");
        let side = matches!(pos, "r" | "l" | "tr");
        // beside the chart the order is the one seen in it: from the top down
        if turned && (side || groups.iter().any(|g| g.kind == Kind::Bar && g.stack == 0)) {
            items.reverse();
        }
        let hand = manual(l, self.b);
        let marks: Vec<Mark> = items.iter_mut().map(|i| i.4.take()).collect();
        let any_line = items.iter().any(|i| i.3);
        let key = if any_line { run.size * 2.0 } else { run.size * 0.55 };
        let gap = run.size * if any_line { 0.12 } else { 0.32 };
        let space = run.size * 0.95;
        let limit = if side { self.b.w * 0.4 } else { self.b.w * 0.9 };
        let blocks: Vec<Block> = items.iter().map(|i| self.text(&i.0, &run, limit, Align::Left)).collect();
        // rows of entries
        let mut rows: Vec<Vec<usize>> = Vec::new();
        let mut width = 0.0f64;
        let column = side && hand.is_none_or(|h| h[3] - h[1] > h[2] - h[0]) || hand.is_some_and(|h| h[3] - h[1] > (h[2] - h[0]) * 1.2);
        let room = hand.map_or(limit, |h| (h[2] - h[0]).max(20.0));
        for (i, b) in blocks.iter().enumerate() {
            let w = key + gap + b.width + space;
            if column || rows.is_empty() || width + w > room {
                rows.push(Vec::new());
                width = 0.0;
            }
            width += w;
            if let Some(r) = rows.last_mut() {
                r.push(i);
            }
        }
        let row_w = |r: &Vec<usize>| r.iter().map(|i| key + gap + blocks[*i].width).sum::<f64>() + space * (r.len() - 1) as f64;
        let w = rows.iter().map(row_w).fold(0.0, f64::max);
        let pitch = if column { 1.55 } else { 1.35 } * run.size;
        let heights: Vec<f64> = rows.iter().map(|r| r.iter().map(|i| blocks[*i].height).fold(0.0, f64::max).max(pitch)).collect();
        let h: f64 = heights.iter().sum();
        let at = match (hand, pos) {
            (Some(m), _) => [m[0] + ((m[2] - m[0] - w) / 2.0).max(0.0), m[1] + ((m[3] - m[1] - h) / 2.0).max(0.0)],
            (_, "b") => [(self.b.w - w) / 2.0, area[3] - h],
            (_, "t") => [(self.b.w - w) / 2.0, area[1]],
            (_, "l") => [area[0], (area[1] + area[3] - h) / 2.0],
            (_, "tr") => [area[2] - w, area[1]],
            _ => [area[2] - w, (area[1] + area[3] - h) / 2.0],
        };
        if l.val("overlay") != Some("1") {
            match pos {
                "b" => area[3] = area[3].min(at[1] - 6.0),
                "t" => area[1] = area[1].max(at[1] + h + 6.0),
                "l" => area[0] = area[0].max(at[0] + w + 8.0),
                _ => area[2] = area[2].min(at[0] - 8.0),
            }
        }
        if let Some(p) = l.kid("spPr") {
            self.shape(p, [at[0] - 4.0, at[1] - 2.0, at[0] + w + 4.0, at[1] + h + 2.0]);
        }
        let mut y = at[1];
        for (r, h) in rows.iter().zip(&heights) {
            let mut x = at[0] + if column { 0.0 } else { (w - row_w(r)) / 2.0 };
            for i in r {
                let (_, f, ln, line, _) = &items[*i];
                let mid = y + h / 2.0;
                if *line {
                    self.both(&[Cmd::Move([x, mid]), Cmd::Line([x + key, mid])], &Fill::None, ln, [x, mid, x + key, mid]);
                    if let Some(m) = &marks[*i] {
                        self.mark(m, [x + key / 2.0, mid]);
                    }
                } else if let Some(m) = &marks[*i] {
                    self.mark(m, [x + key / 2.0, mid]);
                } else {
                    let k = run.size * 0.55;
                    self.boxed([x, mid - k / 2.0, x + key.max(k), mid + k / 2.0], f, ln);
                }
                self.put(&blocks[*i], [x + key + gap, mid - blocks[*i].height / 2.0]);
                x += key + gap + blocks[*i].width + space;
            }
            y += h;
        }
    }

    /// The labels of data: what to write and where, from the point, the series or the whole group.
    fn labels<'n>(&self, g: &'n Group, s: &'n Series, i: usize) -> Option<(&'n Node, &'n Node)> {
        let all = s.n.kid("dLbls").or_else(|| g.n.kid("dLbls"))?;
        let own = all.all("dLbl").find(|d| d.val("idx").and_then(|v| v.parse::<usize>().ok()) == Some(i));
        let l = own.unwrap_or(all);
        (l.val("delete") != Some("1")).then_some((l, all))
    }

    fn label(&self, g: &Group, s: &Series, i: usize, share: Option<(f64, f64)>) -> Option<(Block, String)> {
        if self.s.out_of_time() {
            return None;
        }
        let (l, all) = self.labels(g, s, i)?;
        let on = |k: &str| l.val(k).or_else(|| all.val(k)) == Some("1");
        let pos = l.val("dLblPos").or_else(|| all.val("dLblPos")).unwrap_or("").to_owned();
        let mut r = self.run(l.kid("txPr").or_else(|| all.kid("txPr")));
        if let Some(rich) = l.path(&["tx", "rich"]) {
            let base = Base { size: Some(r.size), chart: true, ..Base::default() };
            let paras = self.s.paras(rich, &base, self.part);
            let b = self.s.fonts.layout(&paras, 200.0, Fit { wrap: true, scale: 1.0, reduce: 0.0 });
            let b = self.s.fonts.layout(&paras, b.widest() + 0.5, Fit { wrap: true, scale: 1.0, reduce: 0.0 });
            return Some((b, pos));
        }
        let format = l.kid("numFmt").or_else(|| all.kid("numFmt")).filter(|f| f.flag("sourceLinked") != Some(true)).and_then(|f| f.get("formatCode"));
        let mut t = Vec::new();
        if on("showSerName") {
            t.push(s.name.clone());
        }
        if on("showCatName") {
            t.push(s.cats.get(i).cloned().unwrap_or_default());
        }
        if on("showVal") {
            t.push(show(s.y.get(i).copied().flatten()?, format.unwrap_or(&s.format)));
        }
        if on("showPercent") {
            if let Some((p, whole)) = share {
                let f = format.filter(|f| f.contains('%')).unwrap_or("0%");
                t.push(show(if f == "0%" { whole } else { p }, f));
            }
        }
        if on("showBubbleSize") {
            t.push(show(s.size.get(i).copied().flatten()?, format.unwrap_or("General")));
        }
        if t.is_empty() {
            return None;
        }
        let sep = l.kid("separator").or_else(|| all.kid("separator")).map_or(if share.is_some() { "\n" } else { "; " }, |s| s.text.as_str());
        // white letters are made for dark pieces; what is not said stays as it is
        r.under = 0;
        let r = Rc::new(r);
        let b = self.text(&t.join(sep), &r, 1e6, Align::Left);
        let b = if t.len() > 1 && sep.contains('\n') { self.text(&t.join(sep), &r, b.width + 0.5, Align::Center) } else { b };
        Some((b, pos))
    }

    fn pie(&self, g: &Group, area: Rect) {
        let ring = g.kind == Kind::Ring;
        let (w, h) = size(area);
        let outside = g.series.iter().any(|s| (0..s.y.len().min(50)).any(|i| self.labels(g, s, i).is_some_and(|(l, a)| l.val("dLblPos").or_else(|| a.val("dLblPos")) == Some("outEnd"))));
        let mut out: f64 = if ring { 1.0 } else { g.series.iter().take(1).flat_map(|s| s.n.all("dPt").filter_map(|d| d.val("explosion")).chain(s.n.val("explosion"))).filter_map(|e| e.parse::<f64>().ok()).fold(0.0, f64::max).clamp(0.0, 400.0) / 100.0 + 1.0 };
        out = out.max(1.0);
        let r = (w.min(h) / 2.0 * if outside { 0.82 } else if ring { 0.88 } else { 0.97 } / out).max(1.0);
        let mid = [(area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0];
        let start = g.n.val("firstSliceAng").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).to_radians() - FRAC_PI_2;
        let hole = if ring { g.n.val("holeSize").and_then(|v| v.parse::<f64>().ok()).unwrap_or(50.0).clamp(1.0, 95.0) / 100.0 } else { 0.0 };
        let list: Vec<&Series> = if ring { g.series.iter().collect() } else { g.series.iter().take(1).collect() };
        let n = list.len().max(1) as f64;
        let mut later = Vec::new();
        let solid = g.n.is("pie3DChart");
        let flat = if solid {
            let x = self.part.root.path(&["chart", "view3D"]).and_then(|v| v.val("rotX")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(30.0);
            x.clamp(10.0, 90.0).to_radians().sin().max(0.3)
        } else {
            1.0
        };
        // the thickness that is seen from the side
        let deep = if solid { r * 0.22 * (1.0 - flat * flat).sqrt() } else { 0.0 };
        let layers = if solid { ((deep * self.s.scale).ceil() as usize).clamp(1, 60) } else { 0 };
        for (k, s) in list.iter().enumerate() {
            let (r0, r1) = (r * (hole + (1.0 - hole) * k as f64 / n), r * (hole + (1.0 - hole) * (k as f64 + 1.0) / n));
            let sum: f64 = s.y.iter().flatten().map(|v| v.abs()).sum();
            if sum <= 0.0 {
                continue;
            }
            let mut a = start;
            let mut pieces = Vec::new();
            // whole percents that make a hundred together
            let mut pct: Vec<f64> = s.y.iter().map(|v| v.unwrap_or(0.0).abs() / sum * 100.0).collect();
            let mut rest: Vec<usize> = (0..pct.len()).collect();
            rest.sort_by(|a, b| (pct[*b].fract() + 1e-9 * *b as f64).total_cmp(&(pct[*a].fract() + 1e-9 * *a as f64)));
            let left = (100.0 - pct.iter().map(|p| p.floor()).sum::<f64>()).round().max(0.0) as usize;
            pct.iter_mut().for_each(|p| *p = p.floor());
            rest.iter().take(left).for_each(|i| pct[*i] += 1.0);
            for (i, v) in s.y.iter().enumerate() {
                let share = v.unwrap_or(0.0).abs() / sum;
                let sw = share * TAU;
                if sw <= 0.0 {
                    continue;
                }
                let dpt = s.n.all("dPt").find(|d| d.val("idx").and_then(|v| v.parse::<usize>().ok()) == Some(i));
                let ex = dpt.and_then(|d| d.val("explosion")).or_else(|| s.n.val("explosion")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).clamp(0.0, 400.0) / 100.0 * r;
                let half = a + sw / 2.0;
                let o = [mid[0] + ex * half.cos(), mid[1] + ex * half.sin()];
                let mut g1 = Vec::new();
                arc(&mut g1, o, r1, a, sw, true);
                if r0 > 0.0 {
                    if sw >= TAU - 1e-9 {
                        g1.push(Cmd::Close);
                    }
                    arc(&mut g1, o, r0, a + sw, -sw, sw >= TAU - 1e-9);
                } else if sw < TAU - 1e-9 {
                    g1.push(Cmd::Line(o));
                }
                g1.push(Cmd::Close);
                let bound = [o[0] - r1, o[1] - r1, o[0] + r1, o[1] + r1];
                let (f, l) = self.look(g, s, Some(i), bound);
                if solid {
                    pieces.push((g1, f, l, bound));
                } else {
                    self.both(&g1, &f, &l, bound);
                }
                if let Some((b, pos)) = self.label(g, s, i, Some((share, pct[i] / 100.0))) {
                    let (bw, bh) = (b.width, b.height);
                    // the box of a label touches the edge from inside or from outside
                    let ext = (bw / 2.0 * half.cos().abs()) + (bh / 2.0 * half.sin().abs());
                    let d = if ring {
                        (r0 + r1) / 2.0
                    } else {
                        match pos.as_str() {
                            "ctr" => r1 * 0.5,
                            "outEnd" => r1 + ext + 3.0,
                            "inEnd" => r1 - ext - 4.0,
                            // where there is room
                            _ if sw * r1 * 0.7 < bh.max(bw * 0.7) => r1 + ext + 3.0,
                            _ => r1 - ext - 4.0,
                        }
                    };
                    later.push((b, [o[0] + d * half.cos() - bw / 2.0, mid[1] + (o[1] + d * half.sin() - mid[1]) * flat - deep / 2.0 - bh / 2.0]));
                }
                a += sw;
            }
            for i in (0..=layers).rev().filter(|_| solid) {
                let m = Mat::scale(1.0, flat).around(mid[0], mid[1]).then(Mat::shift(0.0, deep * (i as f64 / layers as f64 - 0.5))).then(self.b.m);
                self.c.place(m);
                for (g1, f, l, bound) in &pieces {
                    self.c.fill(g1, &if i == 0 { f.clone() } else { f.shaded(super::geom::Shade::Darken) }, *bound, 0.0);
                    if i == 0 && !l.is_none() {
                        self.c.stroke(g1, l, *bound, 0.0);
                    }
                }
            }
            self.c.place(self.b.m);
        }
        for (b, at) in later {
            self.put(&b, at);
        }
    }

    fn radar(&self, groups: &[Group], plot: &Node, area: Rect) {
        let Some(g) = groups.iter().find(|g| g.kind == Kind::Radar) else { return };
        let n = g.series.iter().map(|s| s.y.len()).max().unwrap_or(0);
        if n < 3 {
            return;
        }
        let ax = plot.kid("valAx");
        let run = Rc::new(self.run(plot.kid("catAx").and_then(|a| a.kid("txPr"))));
        let r = (size(area).0.min(size(area).1) / 2.0 - run.size * 1.6).max(5.0);
        let scale = scale_of(ax, &g.series.iter().flat_map(|s| s.y.iter().flatten().copied()).collect::<Vec<_>>(), (r / run.size).clamp(1.0, 10.0), false);
        let mid = [(area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0];
        let on = |i: usize, v: f64| {
            let a = TAU * i as f64 / n as f64 - FRAC_PI_2;
            [mid[0] + r * scale.at(v) * a.cos(), mid[1] + r * scale.at(v) * a.sin()]
        };
        let ring = |v: &dyn Fn(usize) -> f64| -> Vec<Cmd> { (0..n).map(|i| if i == 0 { Cmd::Move(on(i, v(i))) } else { Cmd::Line(on(i, v(i))) }).chain([Cmd::Close]).collect() };
        let grid = ax.and_then(|a| a.kid("majorGridlines")).map(|m| self.grid(m)).unwrap_or_else(Line::none);
        for t in scale.ticks() {
            self.both(&ring(&|_| t), &Fill::None, &grid, area);
        }
        for i in 0..n {
            self.both(&[Cmd::Move(mid), Cmd::Line(on(i, scale.max))], &Fill::None, &grid, area);
            let b = self.text(g.series[0].cats.get(i).map_or("", |s| s), &run, 1e6, Align::Left);
            let p = on(i, scale.max);
            let (dx, dy) = ((p[0] - mid[0]) / r, (p[1] - mid[1]) / r);
            self.put(&b, [p[0] + dx * (b.width / 2.0 + 4.0) - b.width / 2.0, p[1] + dy * (b.height / 2.0 + 2.0) - b.height / 2.0]);
        }
        let filled = g.n.val("radarStyle") == Some("filled");
        for (k, s) in g.series.iter().enumerate() {
            let (f, l) = self.look(g, s, None, area);
            let p = ring(&|i| s.y.get(i).copied().flatten().unwrap_or(scale.min));
            self.both(&p, if filled { &f } else { &Fill::None }, if filled { const { &NO_LINE } } else { &l }, area);
            if let Some(m) = self.marker(g, s, k) {
                for i in 0..n {
                    if let Some(v) = s.y.get(i).copied().flatten() {
                        self.mark(&m, on(i, v));
                    }
                }
            }
        }
        let run = Rc::new(self.run(ax.and_then(|a| a.kid("txPr"))));
        if ax.is_some_and(|a| a.val("delete") != Some("1") && a.val("tickLblPos") != Some("none")) {
            let format = ax.map(|a| format_of(a, g)).unwrap_or_default();
            for t in scale.ticks() {
                let b = self.text(&show(t, &format), &run, 1e6, Align::Left);
                self.put(&b, [mid[0] - b.width - 4.0, on(0, t)[1] - b.height / 2.0]);
            }
        }
    }

    /// The colour of axes and grids that have none.
    fn dim(&self) -> Rgba {
        if self.s.excel {
            // measured on Excel 16
            let g = 134.0 / 255.0;
            return Rgba { r: g, g, b: g, a: 1.0 };
        }
        self.s.cx().scheme("tx1").unwrap_or(Rgba::BLACK)
    }

    fn grid(&self, m: &Node) -> Line {
        m.path(&["spPr", "ln"]).map_or_else(|| Line::solid(self.dim(), 0.75), |l| self.s.line(&[l], None))
    }

    /// The mark of the points: its kind, its size, the fill and the line.
    fn marker(&self, g: &Group, s: &Series, i: usize) -> Mark {
        let m = s.n.kid("marker");
        let auto = ["diamond", "square", "triangle", "x", "star", "circle", "plus"][i % 7];
        let kind = match m.and_then(|m| m.val("symbol")) {
            Some("none") => return None,
            Some("auto") => auto,
            Some(k) => k,
            // the group says whether its lines have marks at all
            None if g.kind == Kind::Line && g.n.val("marker") != Some("1") => return None,
            None if g.kind == Kind::Radar && g.n.val("radarStyle") != Some("marker") => return None,
            None if g.kind == Kind::Stock => return None,
            None if g.kind == Kind::Points && g.n.val("scatterStyle").is_some_and(|v| v == "line" || v == "smooth") => return None,
            None => auto,
        };
        let c = self.auto(s.idx, g.series.len());
        let p = m.and_then(|m| m.kid("spPr"));
        let f = p.and_then(|p| self.s.fill_in(p, self.s.cx(), Some(self.part), (8.0, 8.0))).unwrap_or(Fill::Solid(c));
        let l = p.and_then(|p| p.kid("ln")).map_or_else(|| if p.is_some() { Line::none() } else { Line::solid(c, 0.75) }, |l| self.s.line(&[l], None));
        Some((kind.to_owned(), m.and_then(|m| m.val("size")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(5.0).clamp(2.0, 72.0), f, l))
    }

    fn mark(&self, m: &(String, f64, Fill, Line), p: [f64; 2]) {
        let r = m.1 / 2.0;
        let (x, y) = (p[0], p[1]);
        let b = [x - r, y - r, x + r, y + r];
        let poly = |q: &[[f64; 2]]| q.iter().enumerate().map(|(i, p)| if i == 0 { Cmd::Move(*p) } else { Cmd::Line(*p) }).chain([Cmd::Close]).collect::<Vec<_>>();
        let cross = |both: bool, plus: bool| {
            let mut v = Vec::new();
            if both {
                v.extend([Cmd::Move([b[0], b[1]]), Cmd::Line([b[2], b[3]]), Cmd::Move([b[0], b[3]]), Cmd::Line([b[2], b[1]])]);
            }
            if plus {
                v.extend([Cmd::Move([x, b[1]]), Cmd::Line([x, b[3]]), Cmd::Move([b[0], y]), Cmd::Line([b[2], y])]);
            }
            v
        };
        match m.0.as_str() {
            "square" => self.boxed(b, &m.2, &m.3),
            "diamond" => self.both(&poly(&[[x, b[1]], [b[2], y], [x, b[3]], [b[0], y]]), &m.2, &m.3, b),
            "triangle" => self.both(&poly(&[[x, b[1]], [b[2], b[3]], [b[0], b[3]]]), &m.2, &m.3, b),
            "x" => self.both(&cross(true, false), &Fill::None, &m.3, b),
            "plus" => self.both(&cross(false, true), &Fill::None, &m.3, b),
            "star" => self.both(&cross(true, true), &Fill::None, &m.3, b),
            "dash" => self.boxed([b[0], y - r * 0.3, b[2], y + r * 0.3], &m.2, &m.3),
            "dot" => self.boxed([x, y - r * 0.3, b[2], y + r * 0.3], &m.2, &m.3),
            _ => {
                let mut g = Vec::new();
                arc(&mut g, p, r, 0.0, TAU, true);
                g.push(Cmd::Close);
                self.both(&g, &m.2, &m.3, b);
            }
        }
    }

    fn plot(&self, groups: &[Group], plot: &Node, area: Rect) {
        let lying = groups.iter().any(|g| g.kind == Kind::Bar);
        let mut axes: Vec<Axis> = Vec::new();
        let hand = manual(plot, self.b);
        let inner = plot.path(&["layout", "manualLayout"]).and_then(|m| m.val("layoutTarget")) == Some("inner");
        let area = hand.filter(|h| h[2] > h[0] && h[3] > h[1]).unwrap_or(area);
        for n in plot.kids.iter().filter(|k| matches!(&*k.name, "catAx" | "valAx" | "dateAx" | "serAx")).take(8) {
            let id = n.val("axId").unwrap_or("").to_owned();
            let used: Vec<&Group> = groups.iter().filter(|g| g.axes.contains(&id)).collect();
            if used.is_empty() || n.is("serAx") {
                continue;
            }
            let points = used.iter().any(|g| matches!(g.kind, Kind::Points | Kind::Bubble));
            let pos = n.val("axPos").unwrap_or("l");
            let across = matches!(pos, "b" | "t");
            let value = n.is("valAx");
            let run = self.run(n.kid("txPr"));
            let len = if across { area[2] - area[0] } else { area[3] - area[1] };
            let mut labels = Vec::new();
            let format = format_of(n, used[0]);
            let scale = if value {
                let mut v: Vec<f64> = Vec::new();
                let mut full = false;
                for g in &used {
                    // in a chart of points the axis of x is one of values too
                    let is_x = points && g.axes.first() == Some(&id);
                    if g.stack == 2 {
                        full = true;
                        v.extend([0.0, 1.0]);
                        if g.series.iter().flat_map(|s| s.y.iter().flatten()).any(|v| *v < 0.0) {
                            v.push(-1.0);
                        }
                    } else if g.stack == 1 {
                        let n = g.series.iter().map(|s| s.y.len()).max().unwrap_or(0);
                        for i in 0..n {
                            let it = || g.series.iter().filter_map(|s| s.y.get(i).copied().flatten());
                            v.push(it().filter(|v| *v > 0.0).sum());
                            v.push(it().filter(|v| *v < 0.0).sum());
                        }
                    } else if is_x {
                        for s in &g.series {
                            if s.x.iter().any(Option::is_some) {
                                v.extend(s.x.iter().flatten());
                            } else {
                                v.extend([1.0, s.y.len() as f64]);
                            }
                        }
                    } else {
                        v.extend(g.series.iter().flat_map(|s| s.y.iter().flatten()));
                    }
                }
                let zero = used.iter().any(|g| matches!(g.kind, Kind::Column | Kind::Bar | Kind::Area));
                let most = (if across { len / (run.size * 3.2) } else { len / (run.size * 1.7) }).min(10.0);
                let s = scale_of(Some(n), &v, most, zero);
                let s = if full && n.path(&["scaling", "max"]).is_none() { Scale { max: 1.0, min: if v.iter().any(|v| *v < 0.0) { -1.0 } else { 0.0 }, step: if most >= 8.0 { 0.1 } else { 0.2 }, ..s } } else { s };
                let format = if full && (format.is_empty() || format == "General") { "0%".to_owned() } else { format };
                labels.extend(s.ticks().into_iter().map(|t| (s.at(t), show(t, &format))));
                s
            } else {
                let n_cat = used.iter().flat_map(|g| &g.series).map(|s| s.y.len().max(s.cats.len())).max().unwrap_or(0).max(1);
                let cats = used.iter().flat_map(|g| &g.series).find(|s| !s.cats.is_empty()).map(|s| &s.cats);
                let flip = n.path(&["scaling", "orientation"]).and_then(|o| o.get("val")) == Some("maxMin");
                // lines may stand on the edge itself, columns stand between the marks
                let between = groups.iter().filter(|g| g.axes.contains(&id)).any(|g| matches!(g.kind, Kind::Column | Kind::Bar | Kind::Stock)) || crosses_between(plot, &id);
                let k = n_cat as f64;
                let s = if between { Scale { min: 0.0, max: k, step: 1.0, log: None, flip } } else { Scale { min: 0.5, max: (k - 0.5).max(1.5), step: 1.0, log: None, flip } };
                for i in 0..n_cat {
                    let t = cats.and_then(|c| c.get(i)).cloned().unwrap_or_else(|| (i + 1).to_string());
                    labels.push((s.at(i as f64 + 0.5), t));
                }
                s
            };
            axes.push(Axis { n, id, value, across, scale, labels, hidden: n.val("delete") == Some("1"), far: matches!(pos, "r" | "t") });
        }
        // the other axis may be turned over or cross at its end: then this one stands on the other side
        let sides: Vec<bool> = axes
            .iter()
            .map(|a| {
                let cross = a.n.val("crossAx").unwrap_or("");
                let Some(o) = axes.iter().find(|o| o.id == cross) else { return a.far };
                (a.n.val("crosses") == Some("max")) != o.scale.flip
            })
            .collect();
        for (a, f) in axes.iter_mut().zip(sides) {
            a.far = f;
        }
        // what the labels and the names of the axes take away from the picture
        let mut r = area;
        let mut names: Vec<(usize, Block)> = Vec::new();
        for (i, a) in axes.iter().enumerate() {
            if a.hidden {
                continue;
            }
            if let Some(t) = a.n.kid("title") {
                let b = self.title(Some(t), "", if a.across { area[2] - area[0] } else { area[3] - area[1] }, 1.0);
                names.push((i, b));
            }
        }
        let mut turned = 0.0;
        if !(inner && hand.is_some()) {
            for pass in 0..2 {
                r = area;
                for (i, a) in axes.iter().enumerate() {
                    if a.hidden {
                        continue;
                    }
                    let name = names.iter().find(|n| n.0 == i).map_or(0.0, |n| n.1.height + 5.0);
                    let run = Rc::new(self.run(a.n.kid("txPr")));
                    let shown = a.n.val("tickLblPos") != Some("none");
                    let take = if !shown {
                        2.0
                    } else if a.across {
                        let (h, t) = self.across_labels(a, &run, if pass == 0 { area[2] - area[0] } else { r[2] - r[0] }, None);
                        turned = t;
                        h + 8.0
                    } else {
                        let wide = a.labels.iter().take(500).map(|l| self.text(&l.1, &run, (area[2] - area[0]) * 0.35, Align::Right).widest()).fold(0.0, f64::max);
                        wide + 6.0
                    } + name;
                    let k = match (a.across, a.far) {
                        (true, false) => 3,
                        (true, true) => 1,
                        (false, false) => 0,
                        (false, true) => 2,
                    };
                    if k < 2 {
                        r[k] += take;
                    } else {
                        r[k] -= take;
                    }
                }
            }
            // half of the last label stands out
            if let Some(a) = axes.iter().find(|a| !a.across && !a.hidden) {
                let half = self.run(a.n.kid("txPr")).size * 0.6;
                r[1] = r[1].max(area[1] + half);
                r[3] = r[3].min(area[3] - half);
            }
            if let Some(a) = axes.iter().find(|a| a.across && a.value && !a.hidden) {
                let run = Rc::new(self.run(a.n.kid("txPr")));
                let half = a.labels.last().map_or(0.0, |l| self.text(&l.1, &run, 1e6, Align::Left).width / 2.0);
                r[2] = r[2].min(area[2] - half);
            }
        }
        if r[2] - r[0] < 4.0 || r[3] - r[1] < 4.0 {
            return;
        }
        let _ = turned;
        if let Some(p) = plot.kid("spPr") {
            self.shape(p, r);
        } else if (35..=40).contains(&self.number()) {
            // the last looks put a light shade of their colour behind the columns
            let c = self.accent(self.number() - 35);
            use super::color::{from_lin, to_lin};
            let f = |x: f32| from_lin(to_lin(x) * 0.2 + 0.8);
            self.boxed(r, &Fill::Solid(Rgba { r: f(c.r), g: f(c.g), b: f(c.b), a: 1.0 }), &Line::none());
        }
        let (w, h) = size(r);
        let xy = |a: &Axis, t: f64| if a.across { r[0] + w * t } else { r[3] - h * t };
        for a in &axes {
            for (k, minor) in [("minorGridlines", true), ("majorGridlines", false)] {
                let Some(m) = a.n.kid(k) else { continue };
                let l = self.grid(m);
                let marks: Vec<f64> = if a.value {
                    let mut s = Scale { ..a.scale };
                    if minor {
                        s.step = a.n.val("minorUnit").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(a.scale.step / 5.0);
                    }
                    s.ticks().iter().map(|t| a.scale.at(*t)).collect()
                } else {
                    a.scale.ticks().iter().map(|t| a.scale.at(*t)).collect()
                };
                for t in marks {
                    let p = xy(a, t);
                    let g = if a.across { [Cmd::Move([p, r[1]]), Cmd::Line([p, r[3]])] } else { [Cmd::Move([r[0], p]), Cmd::Line([r[2], p])] };
                    self.both(&g, &Fill::None, &l, r);
                }
            }
        }
        // areas lie under columns, lines over them
        let order = |g: &Group| match g.kind {
            Kind::Area => 0,
            Kind::Column | Kind::Bar => 1,
            _ => 2,
        };
        let mut sorted: Vec<&Group> = groups.iter().collect();
        sorted.sort_by_key(|g| order(g));
        let mut notes: Vec<(Block, [f64; 2])> = Vec::new();
        for g in sorted {
            let find = |value: bool, nth: usize| axes.iter().filter(|a| g.axes.contains(&a.id) && a.value == value).nth(nth);
            match g.kind {
                Kind::Points | Kind::Bubble => {
                    let (Some(x), Some(y)) = (axes.iter().find(|a| g.axes.first() == Some(&a.id)), axes.iter().find(|a| g.axes.get(1) == Some(&a.id))) else { continue };
                    self.points(g, &|vx, vy| [xy(x, x.scale.at(vx)), xy(y, y.scale.at(vy))], r, &mut notes);
                }
                _ => {
                    let (Some(cat), Some(val)) = (find(false, 0), find(true, 0)) else { continue };
                    self.by_categories(g, cat, val, &xy, r, &mut notes);
                }
            }
        }
        for (i, a) in axes.iter().enumerate() {
            if a.hidden {
                continue;
            }
            self.axis(a, &axes, &xy, r, names.iter().find(|n| n.0 == i).map(|n| &n.1), area);
        }
        let _ = lying;
        for (b, at) in notes {
            self.put(&b, at);
        }
    }

    /// The height of a row of labels and their turn; with `at` — the edge and the box — also draws them.
    fn across_labels(&self, a: &Axis, run: &Rc<Run>, width: f64, at: Option<(f64, Rect)>) -> (f64, f64) {
        let n = a.labels.len().max(1);
        let forced = a.n.path(&["txPr", "bodyPr"]).and_then(|b| b.num("rot")).map(|r| r / 60_000.0).filter(|r| *r != -1000.0 && r.abs() <= 90.0);
        let slot = if a.value { width / (n - 1).max(1) as f64 } else { width / n as f64 };
        let widest = |w: f64| a.labels.iter().take(300).map(|l| self.text(&l.1, run, w, Align::Left)).fold((0.0f64, 0.0f64, 0usize), |m, b| (m.0.max(b.widest()), m.1.max(b.height), m.2.max(b.rows.len())));
        let line = widest(1e6);
        let mut every = a.n.val("tickLblSkip").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 10_000);
        let word = a.labels.iter().take(300).flat_map(|l| l.1.split_whitespace()).max_by_key(|w| w.chars().count()).map_or(0.0, |w| self.text(w, run, 1e6, Align::Left).width);
        let mut turn = forced.unwrap_or(0.0);
        let mut wrap = 1e6;
        if forced.is_none_or(|f| f == 0.0) && line.0 > slot * every as f64 && !a.value {
            if word < slot && widest(slot).2 <= 4 {
                wrap = slot;
            } else if forced.is_none() {
                turn = -45.0;
            }
        }
        if turn != 0.0 && slot * every as f64 <= run.size * 1.1 {
            every = (run.size * 1.3 / slot).ceil().max(1.0) as usize;
        }
        let rad = f64::abs(turn).to_radians();
        let limit = self.b.h * 0.35;
        let (lw, lh) = if turn == 0.0 { let q = widest(wrap); (q.0, q.1) } else { (line.0, line.1) };
        let h = (lw * rad.sin() + lh * rad.cos()).min(limit);
        if let Some((y, r)) = at {
            let w = r[2] - r[0];
            for (i, l) in a.labels.iter().enumerate() {
                if i % every != 0 || l.1.is_empty() {
                    continue;
                }
                let x = r[0] + w * l.0;
                if turn == 0.0 {
                    let b = self.text(&l.1, run, wrap, if wrap < 1e5 { Align::Center } else { Align::Left });
                    let x = if wrap < 1e5 { x - wrap / 2.0 } else { x - b.width / 2.0 };
                    self.put(&b, [x, if a.far { y - b.height } else { y }]);
                } else {
                    let b = self.text(&l.1, run, 1e6, Align::Left);
                    // the end of a slanted label stands under its mark
                    let (hw, hh) = (b.width / 2.0, b.height / 2.0);
                    let s = turn.signum();
                    let dx = if turn.abs() > 80.0 { 0.0 } else { hw * rad.cos() * s };
                    let dy = hw * rad.sin() + hh * rad.cos();
                    self.put_turned(&b, [x + dx, if a.far { y - dy } else { y + dy }], turn);
                }
            }
        }
        (h, turn)
    }

    fn axis(&self, a: &Axis, all: &[Axis], xy: &dyn Fn(&Axis, f64) -> f64, r: Rect, name: Option<&Block>, area: Rect) {
        let run = Rc::new(self.run(a.n.kid("txPr")));
        let other = all.iter().find(|o| Some(o.id.as_str()) == a.n.val("crossAx"));
        // the axis itself stands at zero of the other one, the labels may stand at the edge
        let edge = match (a.across, a.far) {
            (true, false) => r[3],
            (true, true) => r[1],
            (false, false) => r[0],
            (false, true) => r[2],
        };
        let zero = other.filter(|o| o.value && a.n.val("crosses") != Some("max") && a.n.val("crosses") != Some("min")).map_or(edge, |o| {
            let v = a.n.val("crossesAt").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).max(o.scale.min).min(o.scale.max);
            xy(o, if o.scale.log.is_some() { o.scale.at(o.scale.min) } else { o.scale.at(v) })
        });
        let sp = a.n.path(&["spPr", "ln"]);
        let l = match sp {
            Some(l) => self.s.line(&[l], None),
            None => Line::solid(self.dim(), 0.75),
        };
        let g = if a.across { [Cmd::Move([r[0], zero]), Cmd::Line([r[2], zero])] } else { [Cmd::Move([zero, r[1]]), Cmd::Line([zero, r[3]])] };
        self.both(&g, &Fill::None, &l, r);
        let tick = a.n.val("majorTickMark").unwrap_or("cross");
        if tick != "none" && !l.is_none() {
            let away = if a.across != a.far { 1.0 } else { -1.0 };
            let (from, to) = match tick {
                "in" => (-3.5 * away, 0.0),
                "out" => (0.0, 3.5 * away),
                _ => (-3.5, 3.5),
            };
            for t in a.scale.ticks() {
                let p = xy(a, a.scale.at(t));
                let g = if a.across { [Cmd::Move([p, zero + from]), Cmd::Line([p, zero + to])] } else { [Cmd::Move([zero + from, p]), Cmd::Line([zero + to, p])] };
                self.both(&g, &Fill::None, &l, r);
            }
        }
        let place = a.n.val("tickLblPos").unwrap_or("nextTo");
        let mut took = 0.0;
        if place != "none" {
            let at = match place {
                "low" => if a.across { r[3] } else { r[0] },
                "high" => if a.across { r[1] } else { r[2] },
                _ => zero,
            };
            if a.across {
                took = self.across_labels(a, &run, r[2] - r[0], Some((at + if a.far { -6.0 } else { 6.0 }, r))).0 + 6.0;
            } else {
                let mut last = f64::MAX;
                for l in &a.labels {
                    let y = r[3] - (r[3] - r[1]) * l.0;
                    // categories closer than their letters: some are left out
                    if !a.value && (last - y).abs() < run.size * 0.95 {
                        continue;
                    }
                    last = y;
                    let w = (r[0] - area[0]).max(self.b.w * 0.1);
                    let b = self.text(&l.1, &run, if a.value { 1e6 } else { w }, if a.far || a.value { Align::Left } else { Align::Right });
                    let x = if a.far { at + 5.0 } else if a.value { at - 5.0 - b.width } else { at - 5.0 - w };
                    took = f64::max(took, b.widest() + 5.0);
                    self.put(&b, [x, y - b.height / 2.0]);
                }
            }
        }
        if let Some(b) = name {
            let gap = took + 3.0;
            let hand = a.n.kid("title").and_then(|t| manual(t, self.b));
            let level = a.n.path(&["title", "tx", "rich", "bodyPr"]).or_else(|| a.n.path(&["title", "txPr", "bodyPr"])).and_then(|p| p.num("rot")).is_some_and(|r| r == 0.0);
            if a.across {
                let at = [(r[0] + r[2] - b.width) / 2.0, if a.far { edge - gap - b.height } else { edge + gap }];
                self.put(b, hand.map_or(at, |h| [h[0], h[1]]));
            } else if level {
                self.put(b, hand.map_or([if a.far { edge + gap } else { edge - gap - b.width }, (r[1] + r[3] - b.height) / 2.0], |h| [h[0], h[1]]));
            } else {
                let x = if a.far { edge + gap + b.height / 2.0 } else { edge - gap - b.height / 2.0 };
                let mid = hand.map_or([x, (r[1] + r[3]) / 2.0], |h| [h[0] + b.height / 2.0, h[1] + b.width / 2.0]);
                self.put_turned(b, mid, -90.0);
            }
        }
    }

    fn by_categories(&self, g: &Group, cat: &Axis, val: &Axis, xy: &dyn Fn(&Axis, f64) -> f64, r: Rect, notes: &mut Vec<(Block, [f64; 2])>) {
        let n = g.series.iter().map(|s| s.y.len()).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        let totals: Vec<f64> = (0..n).map(|i| g.series.iter().filter_map(|s| s.y.get(i).copied().flatten()).map(f64::abs).sum::<f64>().max(1e-300)).collect();
        let floor = if val.scale.log.is_some() { val.scale.min } else { 0f64.max(val.scale.min).min(val.scale.max) };
        // of a value: where its piece begins and ends on the axis
        let mut up = vec![0.0; n];
        let mut down = vec![0.0; n];
        let mut span = |i: usize, v: f64| {
            if g.stack == 0 {
                return (floor, v);
            }
            let v = if g.stack == 2 { v / totals[i] } else { v };
            let side = if v < 0.0 { &mut down[i] } else { &mut up[i] };
            let from = *side;
            *side += v;
            (from, *side)
        };
        let point = |i: usize, v: f64| {
            let (a, b) = (xy(cat, cat.scale.at(i as f64 + 0.5)), xy(val, val.scale.at(v)));
            if cat.across {
                [a, b]
            } else {
                [b, a]
            }
        };
        let slot = if cat.across { r[2] - r[0] } else { r[3] - r[1] } / (cat.scale.max - cat.scale.min);
        match g.kind {
            Kind::Column | Kind::Bar => {
                let num = |k: &str, d: f64| g.n.val(k).and_then(|v| v.trim_end_matches('%').parse::<f64>().ok()).unwrap_or(d) / 100.0;
                let gap = num("gapWidth", 150.0).clamp(0.0, 5.0);
                let lap = if g.stack > 0 { 1.0 } else { num("overlap", 0.0).clamp(-1.0, 1.0) };
                let k = g.series.len() as f64;
                let one = slot / (k - (k - 1.0) * lap + gap);
                let whole = one * (k - (k - 1.0) * lap);
                for (j, s) in g.series.iter().enumerate() {
                    for (i, v) in s.y.iter().enumerate() {
                        let Some(v) = v else { continue };
                        let (from, to) = span(i, *v);
                        let mid = xy(cat, cat.scale.at(i as f64 + 0.5));
                        let shift = -whole / 2.0 + one * (1.0 - lap) * j as f64;
                        // on an axis turned over the first series is still the first
                        let turn = (cat.across && cat.scale.flip) || (!cat.across && !cat.scale.flip);
                        let a = if turn { mid - shift - one } else { mid + shift };
                        let (p, q) = (xy(val, val.scale.at(from)), xy(val, val.scale.at(to)));
                        let b = if cat.across { [a, p.min(q), a + one, p.max(q)] } else { [p.min(q), a, p.max(q), a + one] };
                        let b = [b[0].max(r[0] - 1.0), b[1].max(r[1] - 1.0), b[2].min(r[2] + 1.0), b[3].min(r[3] + 1.0)];
                        let (f, l) = self.look(g, s, Some(i), b);
                        self.boxed(b, &f, &l);
                        if let Some((t, pos)) = self.label(g, s, i, None) {
                            let neg = *v < 0.0;
                            let (w, h) = (t.width, t.height);
                            let inside = match pos.as_str() {
                                "ctr" => 0,
                                "inEnd" => 1,
                                "inBase" => 2,
                                "" if g.stack > 0 => 0,
                                _ => 3,
                            };
                            let at = if cat.across {
                                let x = (b[0] + b[2] - w) / 2.0;
                                let (top, bottom) = (b[1], b[3]);
                                [x, match (inside, neg) {
                                    (0, _) => (top + bottom - h) / 2.0,
                                    (1, false) | (2, true) => top + 1.0,
                                    (1, true) | (2, false) => bottom - h - 1.0,
                                    (_, false) => top - h - 1.0,
                                    (_, true) => bottom + 1.0,
                                }]
                            } else {
                                let y = (b[1] + b[3] - h) / 2.0;
                                let (left, right) = (b[0], b[2]);
                                [match (inside, neg) {
                                    (0, _) => (left + right - w) / 2.0,
                                    (1, false) | (2, true) => right - w - 3.0,
                                    (1, true) | (2, false) => left + 3.0,
                                    (_, false) => right + 6.0,
                                    (_, true) => left - w - 6.0,
                                }, y]
                            };
                            notes.push((t, at));
                        }
                    }
                }
            }
            Kind::Area => {
                for s in &g.series {
                    let spans: Vec<(f64, f64)> = (0..n).map(|i| span(i, s.y.get(i).copied().flatten().unwrap_or(0.0))).collect();
                    let mut p: Vec<Cmd> = spans.iter().enumerate().map(|(i, v)| if i == 0 { Cmd::Move(point(i, v.1)) } else { Cmd::Line(point(i, v.1)) }).collect();
                    p.extend(spans.iter().enumerate().rev().map(|(i, v)| Cmd::Line(point(i, v.0))));
                    p.push(Cmd::Close);
                    let (f, l) = self.look(g, s, None, r);
                    self.both(&p, &f, &l, r);
                    for (i, v) in spans.iter().enumerate() {
                        if let Some((t, _)) = self.label(g, s, i, None) {
                            let q = point(i, (v.0 + v.1) / 2.0);
                            let at = [q[0] - t.width / 2.0, q[1] - t.height / 2.0];
                            notes.push((t, at));
                        }
                    }
                }
            }
            _ => {
                let stock = g.kind == Kind::Stock;
                if g.n.kid("hiLowLines").is_some() || stock {
                    let l = g.n.path(&["hiLowLines", "spPr", "ln"]).map_or_else(|| Line::solid(self.s.cx().scheme("tx1").unwrap_or(Rgba::BLACK), 0.75), |l| self.s.line(&[l], None));
                    for i in 0..n {
                        let v: Vec<f64> = g.series.iter().filter_map(|s| s.y.get(i).copied().flatten()).collect();
                        if v.len() > 1 {
                            let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
                            self.both(&[Cmd::Move(point(i, lo)), Cmd::Line(point(i, hi))], &Fill::None, &l, r);
                        }
                    }
                }
                if let (Some(b), Some(open), Some(close)) = (g.n.kid("upDownBars"), g.series.first(), g.series.last()) {
                    let w = slot / (1.0 + b.val("gapWidth").and_then(|v| v.parse::<f64>().ok()).unwrap_or(150.0) / 100.0) / 2.0;
                    for i in 0..n {
                        let (Some(o), Some(z)) = (open.y.get(i).copied().flatten(), close.y.get(i).copied().flatten()) else { continue };
                        let (p, q) = (point(i, o), point(i, z));
                        let bar = [p[0] - w, p[1].min(q[1]), p[0] + w, p[1].max(q[1])];
                        match b.path(&[if z >= o { "upBars" } else { "downBars" }, "spPr"]) {
                            Some(sp) => self.shape(sp, bar),
                            None => self.boxed(bar, &Fill::Solid(if z >= o { Rgba::WHITE } else { Rgba::hex(0x404040) }), &Line::solid(Rgba::BLACK, 0.75)),
                        }
                    }
                }
                for (j, s) in g.series.iter().enumerate() {
                    let pts: Vec<Option<[f64; 2]>> = s.y.iter().enumerate().map(|(i, v)| v.map(|v| point(i, span(i, v).1))).collect();
                    let (_, l) = self.look(g, s, None, r);
                    if !(stock && s.n.path(&["spPr", "ln"]).is_none()) {
                        self.both(&curve(&pts, smooth(s)), &Fill::None, &l, r);
                    }
                    let m = self.marker(g, s, j);
                    for (i, p) in pts.iter().enumerate() {
                        let Some(p) = p else { continue };
                        if let Some(m) = &m {
                            self.mark(m, *p);
                        }
                        self.note(g, s, i, *p, m.as_ref().map_or(2.0, |m| m.1 / 2.0), "r", notes);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn note(&self, g: &Group, s: &Series, i: usize, p: [f64; 2], r: f64, usual: &str, notes: &mut Vec<(Block, [f64; 2])>) {
        if let Some((t, pos)) = self.label(g, s, i, None) {
            let (w, h) = (t.width, t.height);
            let at = match if pos.is_empty() { usual } else { pos.as_str() } {
                "t" => [p[0] - w / 2.0, p[1] - h - r - 1.0],
                "b" => [p[0] - w / 2.0, p[1] + r + 1.0],
                "l" => [p[0] - w - r - 3.0, p[1] - h / 2.0],
                "ctr" => [p[0] - w / 2.0, p[1] - h / 2.0],
                _ => [p[0] + r + 3.0, p[1] - h / 2.0],
            };
            notes.push((t, at));
        }
    }

    fn points(&self, g: &Group, at: &dyn Fn(f64, f64) -> [f64; 2], r: Rect, notes: &mut Vec<(Block, [f64; 2])>) {
        let most = g.series.iter().flat_map(|s| s.size.iter().flatten()).fold(0.0f64, |m, v| m.max(v.abs())).max(1e-300);
        let zoom = g.n.val("bubbleScale").and_then(|v| v.parse::<f64>().ok()).unwrap_or(100.0).clamp(1.0, 300.0) / 100.0;
        let big = size(r).0.min(size(r).1) * 0.125 * zoom;
        for (j, s) in g.series.iter().enumerate() {
            let has_x = s.x.iter().any(Option::is_some);
            let pts: Vec<Option<[f64; 2]>> = s.y.iter().enumerate().map(|(i, y)| Some(at(if has_x { s.x.get(i).copied().flatten()? } else { i as f64 + 1.0 }, (*y)?))).collect();
            if g.kind == Kind::Bubble {
                for (i, p) in pts.iter().enumerate() {
                    let (Some(p), Some(z)) = (p, s.size.get(i).copied().flatten()) else { continue };
                    let q = big * (z.abs() / most).sqrt();
                    let b = [p[0] - q, p[1] - q, p[0] + q, p[1] + q];
                    let (f, l) = self.look(g, s, Some(i), b);
                    let mut c = Vec::new();
                    arc(&mut c, *p, q, 0.0, TAU, true);
                    c.push(Cmd::Close);
                    self.both(&c, &f, &l, b);
                    self.note(g, s, i, *p, q, "r", notes);
                }
                continue;
            }
            let (_, l) = self.look(g, s, None, r);
            if g.n.val("scatterStyle") != Some("marker") {
                self.both(&curve(&pts, smooth(s)), &Fill::None, &l, r);
            }
            let m = self.marker(g, s, j);
            for (i, p) in pts.iter().enumerate() {
                let Some(p) = p else { continue };
                if let Some(m) = &m {
                    self.mark(m, *p);
                }
                self.note(g, s, i, *p, m.as_ref().map_or(2.0, |m| m.1 / 2.0), "r", notes);
            }
        }
    }
}

static NO_LINE: Line = Line { fill: Fill::None, w: 0.0, dash: Vec::new(), cap: 0, join: 0, double: false, head: None, tail: None };

/// PowerPoint takes a missing word for “yes”.
fn smooth(s: &Series) -> bool {
    s.n.kid("smooth").and_then(|k| k.flag("val")).unwrap_or(true)
}

/// Whether lines and areas begin half a step from the edge: said by the axis of values.
fn crosses_between(plot: &Node, id: &str) -> bool {
    plot.all("valAx").find(|v| v.val("crossAx") == Some(id)).and_then(|v| v.val("crossBetween")) != Some("midCat")
}

fn format_of(ax: &Node, g: &Group) -> String {
    let f = ax.kid("numFmt");
    match f.filter(|f| f.flag("sourceLinked") != Some(true)).and_then(|f| f.get("formatCode")) {
        Some(c) => c.to_owned(),
        None => g.series.first().map(|s| s.format.clone()).filter(|f| !f.is_empty()).or_else(|| f?.get("formatCode").map(str::to_owned)).unwrap_or_default(),
    }
}

fn scale_of(ax: Option<&Node>, v: &[f64], most: f64, zero: bool) -> Scale {
    let sc = ax.and_then(|a| a.kid("scaling"));
    let get = |k: &str| sc.and_then(|s| s.val(k)).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let (mut lo, mut hi) = v.iter().fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
    if lo > hi {
        (lo, hi) = (0.0, 1.0);
    }
    let flip = sc.and_then(|s| s.val("orientation")) == Some("maxMin");
    if let Some(b) = get("logBase").filter(|b| *b > 1.0) {
        let p = |v: f64, up: bool| {
            let e = v.max(1e-12).ln() / b.ln();
            b.powf(if up { (e - 1e-9).ceil() } else { (e + 1e-9).floor() })
        };
        let min = get("min").filter(|m| *m > 0.0).unwrap_or_else(|| p(lo, false));
        return Scale { min, max: get("max").unwrap_or_else(|| p(hi, true)).max(min * b), step: 1.0, log: Some(b), flip };
    }
    // zero is shown unless the values lie close together far from it
    let near = |a: f64, b: f64| b > 0.0 && (b - a) / b < 0.1667 && !zero;
    if lo >= 0.0 && !near(lo, hi) {
        lo = 0.0;
    }
    if hi <= 0.0 && !near(-hi, -lo) {
        hi = 0.0;
    }
    if lo == hi {
        hi = lo + 1.0;
    }
    let range = hi - lo;
    // some room over the highest value
    let top = if hi > 0.0 { hi + range * 0.05 } else { hi };
    let low = if lo < 0.0 { lo - range * 0.05 } else if lo > 0.0 { lo - range * 0.05 } else { 0.0 };
    let (a, b) = (get("min").unwrap_or(low), get("max").unwrap_or(top));
    let step = ax.and_then(|a| a.val("majorUnit")).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0 && (b - a) / v < 200.0).unwrap_or_else(|| nice((b - a).abs().max(1e-12), most.clamp(1.0, 10.0)));
    let min = get("min").unwrap_or_else(|| (low / step + 1e-9).floor() * step);
    let mut max = get("max").unwrap_or_else(|| (top / step - 1e-9).ceil() * step);
    if max <= min {
        max = min + step;
    }
    Scale { min, max, step, log: None, flip }
}

/// 1, 2 or 5 with zeros: the smallest step that gives no more than `most` pieces.
fn nice(range: f64, most: f64) -> f64 {
    let raw = range / most;
    let p = 10f64.powf(raw.log10().floor());
    for k in [1.0, 2.0, 5.0, 10.0] {
        if k * p >= raw * 0.999 {
            return k * p;
        }
    }
    p * 10.0
}

fn arc(out: &mut Vec<Cmd>, c: [f64; 2], r: f64, a: f64, sw: f64, start: bool) {
    let n = ((sw.abs() / FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let d = sw / n as f64;
    let k = 4.0 / 3.0 * (d / 4.0).tan() * r;
    let on = |t: f64| [c[0] + r * t.cos(), c[1] + r * t.sin()];
    out.push(if start { Cmd::Move(on(a)) } else { Cmd::Line(on(a)) });
    for i in 0..n {
        let (p, q) = (a + d * i as f64, a + d * (i + 1) as f64);
        let (s, e) = (on(p), on(q));
        out.push(Cmd::Cubic([s[0] - k * p.sin(), s[1] + k * p.cos()], [e[0] + k * q.sin(), e[1] - k * q.cos()], e));
    }
}

/// A line through the points, broken where there is no value.
fn curve(p: &[Option<[f64; 2]>], smooth: bool) -> Vec<Cmd> {
    let mut out = Vec::new();
    for run in p.split(Option::is_none) {
        let q: Vec<[f64; 2]> = run.iter().flatten().copied().collect();
        for (i, a) in q.iter().enumerate() {
            if i == 0 {
                out.push(Cmd::Move(*a));
            } else if smooth && q.len() > 2 {
                let at = |i: i64| q[i.clamp(0, q.len() as i64 - 1) as usize];
                let i = i as i64;
                let (p0, p1, p2, p3) = (at(i - 2), at(i - 1), at(i), at(i + 1));
                let c = |a: [f64; 2], b: [f64; 2], z: [f64; 2], k: f64| [z[0] + (b[0] - a[0]) * k, z[1] + (b[1] - a[1]) * k];
                out.push(Cmd::Cubic(c(p0, p2, p1, 1.0 / 6.0), c(p1, p3, p2, -1.0 / 6.0), p2));
            } else {
                out.push(Cmd::Line(*a));
            }
        }
    }
    out
}

/// A number by the usual formats of a sheet: digits, thousands, percents, texts around. Dates — only by the day.
fn show(v: f64, format: &str) -> String {
    let (point, group) = marks();
    let s = plain(v, format);
    if (point.as_str(), group.as_str()) == (".", ",") {
        return s;
    }
    // only between digits: other dots and commas belong to words and dates
    let c: Vec<char> = s.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(char::is_ascii_digit);
    let day = !format.contains(['0', '#']) && !format.is_empty() && !format.eq_ignore_ascii_case("general");
    let mut out = String::new();
    for (i, x) in c.iter().enumerate() {
        let inside = !day && digit(i.checked_sub(1)) && digit(Some(i + 1));
        match x {
            '.' if inside => out += point,
            ',' if inside => out += group,
            x => out.push(*x),
        }
    }
    out
}

/// The signs of the fraction and of the thousands, as this Windows writes them.
fn marks() -> &'static (String, String) {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_STHOUSAND};
    static M: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    M.get_or_init(|| {
        let get = |k: u32, d: &str| {
            let mut b = [0u16; 16];
            let n = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), k, Some(&mut b)) };
            if n > 1 {
                String::from_utf16_lossy(&b[..n as usize - 1])
            } else {
                d.to_owned()
            }
        };
        (get(LOCALE_SDECIMAL, "."), get(LOCALE_STHOUSAND, ","))
    })
}

fn plain(v: f64, format: &str) -> String {
    let parts: Vec<&str> = format.split(';').collect();
    let (f, v) = match parts.len() {
        0 | 1 => (format, v),
        _ if v < 0.0 => (parts[1], -v),
        n if v == 0.0 && n > 2 => (parts[2], v),
        _ => (parts[0], v),
    };
    if f.is_empty() || f.eq_ignore_ascii_case("general") || f == "@" {
        return general(v);
    }
    let low = f.to_ascii_lowercase();
    if !f.contains(['0', '#']) && low.contains(['y', 'd']) {
        return date(v, &low);
    }
    let (mut before, mut after, mut core) = (String::new(), String::new(), String::new());
    let mut it = f.chars();
    while let Some(c) = it.next() {
        let open = after.is_empty();
        let out = if core.is_empty() { &mut before } else { &mut after };
        match c {
            '"' => out.extend(it.by_ref().take_while(|c| *c != '"')),
            '\\' => out.extend(it.next()),
            '_' => {
                it.next();
                out.push(' ');
            }
            '*' => {
                it.next();
            }
            '[' => {
                // [$€-407] is a currency, [Red] and conditions are not for reading
                let s: String = it.by_ref().take_while(|c| *c != ']').collect();
                if let Some(m) = s.strip_prefix('$') {
                    out.push_str(m.split('-').next().unwrap_or(""));
                }
            }
            '0' | '#' | '?' | '.' | ',' if open => core.push(c),
            '%' => out.push('%'),
            'E' | 'e' if !core.is_empty() => return format!("{v:.2E}"),
            c => out.push(c),
        }
    }
    let mut v = v;
    if before.contains('%') || after.contains('%') {
        v *= 100.0;
    }
    let trailing = core.len() - core.trim_end_matches(',').len();
    v /= 1000f64.powi(trailing.min(5) as i32);
    let core = core.trim_end_matches(',');
    let (whole, frac) = core.split_once('.').unwrap_or((core, ""));
    let must = frac.chars().filter(|c| *c == '0').count();
    // a half goes up, as in a sheet
    let mut s = format!("{:.*}", frac.len().min(15), v.abs() * (1.0 + 1e-12) + if v.abs() < 1e9 { 1e-13 } else { 0.0 });
    if must < frac.len() && s.contains('.') {
        let mut n = frac.len() - must;
        while n > 0 && s.ends_with('0') {
            s.pop();
            n -= 1;
        }
        s = s.trim_end_matches('.').to_owned();
    }
    if whole.contains(',') {
        s = thousands(&s);
    }
    let minus = if v < 0.0 && s.contains(|c: char| ('1'..='9').contains(&c)) { "-" } else { "" };
    format!("{minus}{before}{s}{after}").trim().to_owned()
}

fn thousands(s: &str) -> String {
    let (w, f) = s.split_once('.').map_or((s, None), |x| (x.0, Some(x.1)));
    let mut out = String::new();
    for (i, c) in w.chars().enumerate() {
        if i > 0 && (w.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match f {
        Some(f) => format!("{out}.{f}"),
        None => out,
    }
}

fn general(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e12 || v.abs() < 1e-6) {
        return format!("{v:.2E}");
    }
    let s = format!("{v:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_owned()
    }
}

/// Days since the end of 1899.
fn date(v: f64, f: &str) -> String {
    let z = v.clamp(0.0, 3e6) as i64 - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    const NAMES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut out = String::new();
    let mut it = f.chars().peekable();
    while let Some(c) = it.next() {
        let mut n = 1;
        while it.peek() == Some(&c) {
            it.next();
            n += 1;
        }
        match c {
            'y' if n <= 2 => out += &format!("{:02}", y % 100),
            'y' => out += &y.to_string(),
            'm' if n >= 3 => out += NAMES[(m - 1).clamp(0, 11) as usize],
            'm' if n == 2 => out += &format!("{m:02}"),
            'm' => out += &m.to_string(),
            'd' if n == 2 => out += &format!("{d:02}"),
            'd' => out += &d.to_string(),
            '[' => while it.next().is_some_and(|c| c != ']') {},
            '\\' | '"' => {}
            '@' => {}
            c => out.push(c),
        }
    }
    out.trim_end_matches([';', ' ']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(plain(1234.5, "#,##0"), "1,235");
        assert_eq!(plain(0.256, "0%"), "26%");
        assert_eq!(plain(-3.0, "0.00"), "-3.00");
        assert_eq!(plain(4.3, "General"), "4.3");
        assert_eq!(plain(5.0, "\"$\"#,##0.00"), "$5.00");
        assert_eq!(plain(2500.0, "0,\"K\""), "3K");
        assert_eq!(plain(45_292.0, "d.mm.yyyy"), "1.01.2024");
        assert_eq!(plain(0.5, "0.0##"), "0.5");
    }

    #[test]
    fn scales() {
        let s = scale_of(None, &[4.3, 2.5, 5.0], 6.0, true);
        assert_eq!((s.min, s.max, s.step), (0.0, 6.0, 1.0));
        let s = scale_of(None, &[100.0, 101.0, 102.0], 6.0, false);
        assert!(s.min >= 99.0 && s.max <= 103.0);
        scale_of(None, &[f64::MAX, f64::MIN], 6.0, true).ticks();
    }

    #[test]
    fn lines_break() {
        assert_eq!(curve(&[Some([0.0, 0.0]), None, Some([1.0, 1.0]), Some([2.0, 2.0])], false).len(), 3);
    }
}
