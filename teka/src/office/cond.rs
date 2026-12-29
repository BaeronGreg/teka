//! Conditional formatting of Excel: colour scales, bars, icons and rules (“greater than”, “top 10”, “duplicates”, a
//! formula). The rules are read from the sheet and asked about a cell when it is drawn. A rule with a function that is not
//! known here does nothing: better no colour than a wrong one.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::office::pptx::dom::Node;
use crate::office::xlsx::{Dxf, Rgb, Sheet, Value};

/// What the rules change in the look of a cell.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Look {
    pub dxf: Dxf,
    pub bar: Option<Bar>,
    pub icon: Option<Icon>,
    /// Only the bar or the icon is seen, not the number.
    pub no_value: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// Parts of the width of the cell, 0…1.
    pub from: f32,
    pub to: f32,
    pub axis: Option<f32>,
    pub color: Rgb,
    pub solid: bool,
    pub border: Option<Rgb>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    /// Turned from “up” by so many degrees clockwise.
    Arrow(f32, Rgb),
    Light(Rgb),
    /// A light in a dark box.
    Lamp(Rgb),
    Flag(Rgb),
    Triangle(Rgb),
    Diamond(Rgb),
    /// ✓ 0, ! 1, ✕ 2; in a circle or alone.
    Sign(u8, Rgb, bool),
    /// So many of five (or four) columns, of a fan, of the boxes are filled.
    Bars(u8, u8),
    Pie(u8),
    Boxes(u8),
    /// 0 — empty, 1 — half, 2 — whole.
    Star(u8),
    /// Down 0, dash 1, up 2.
    Wedge(u8),
}

pub struct Rules {
    rules: Vec<Rule>,
    /// Some rules are not understood here: the reader is told.
    pub unknown: bool,
    seen: Mutex<HashMap<(u32, u32), Option<std::sync::Arc<Look>>>>,
}

struct Rule {
    on: std::sync::Arc<[[u32; 4]]>,
    first: (u32, u32),
    order: f64,
    stop: bool,
    kind: Kind,
    dxf: Option<Dxf>,
    stats: OnceLock<Stats>,
}

enum Kind {
    Scale(Vec<(Point, Rgb)>),
    Bar { points: [Point; 2], color: Rgb, minus: Option<Rgb>, solid: bool, border: Option<(Rgb, Rgb)>, length: (f32, f32), axis: Axis, show: bool, back: bool },
    Icons { points: Vec<(Point, bool)>, icons: Vec<Option<Icon>>, show: bool },
    Is(Op, Expr, Option<Expr>),
    Top { rank: f64, percent: bool, bottom: bool },
    Average { above: bool, equal: bool, off: f64 },
    Same(bool),
    Text(TextOp, String),
    Blank(bool),
    Error(bool),
    Formula(Expr),
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Auto,
    Middle,
    None,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum TextOp {
    Has,
    HasNot,
    Begins,
    Ends,
}

/// Where a colour of a scale or an end of a bar stands.
enum Point {
    Min,
    Max,
    /// The least or the greatest, but not past zero.
    AutoMin,
    AutoMax,
    Num(f64),
    Percent(f64),
    Percentile(f64),
    Formula(Expr),
}

#[derive(Default)]
struct Stats {
    /// Sorted numbers of all the ranges.
    all: Vec<f64>,
    mean: f64,
    off: f64,
    same: HashMap<String, u32>,
}

/// Cells one rule looks at for its statistics.
const MAX_CELLS: usize = 2_000_000;
const MAX_RULES: usize = 4000;

impl Rules {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && !self.unknown
    }

    /// The numbers behind the rules are counted now, in the thread that reads the file, not when the sheet is drawn.
    pub fn prepare(&self, s: &Sheet, v: &dyn Fn(u32, u32) -> Value) {
        for r in &self.rules {
            r.stats(s, v);
        }
    }

    /// How a cell looks by all its rules: of two that change the same thing the first one wins.
    pub fn look(&self, s: &Sheet, row: u32, col: u32, v: &dyn Fn(u32, u32) -> Value) -> Option<std::sync::Arc<Look>> {
        // first what is known: a sheet may have thousands of rules, and most cells none
        if let Some(l) = self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(&(row, col)) {
            return l.clone();
        }
        let mut out = Look::default();
        let mut any = false;
        for r in self.rules.iter().filter(|r| r.covers(row, col)) {
            let Some(l) = r.look(s, row, col, v) else { continue };
            any = true;
            out.dxf.under(&l.dxf);
            if out.bar.is_none() && l.bar.is_some() {
                out.bar = l.bar;
                out.no_value |= l.no_value;
            }
            if out.icon.is_none() && l.icon.is_some() {
                out.icon = l.icon;
                out.no_value |= l.no_value;
            }
            if r.stop {
                break;
            }
        }
        let out = any.then(|| std::sync::Arc::new(out));
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() > 200_000 {
            seen.clear();
        }
        seen.insert((row, col), out.clone());
        out
    }

    /// `blocks` — the `conditionalFormatting` elements of the sheet; `ext` — those of the newer format, some of which only
    /// add to a rule of the first kind.
    pub fn read(blocks: &[Node], ext: &[Node], dxfs: &[Dxf], paint: &dyn Fn(&Node) -> Option<Rgb>) -> Rules {
        let more: HashMap<&str, &Node> = ext.iter().flat_map(|b| b.all("cfRule")).filter_map(|r| Some((r.get("id")?, r))).collect();
        let (mut rules, mut unknown) = (Vec::new(), false);
        let mut add = |r: Option<Rule>, unknown: &mut bool| match r {
            Some(r) => rules.push(r),
            None => *unknown = true,
        };
        let mut used = std::collections::HashSet::new();
        let mut count = 0;
        // (the first ones of a file with more of them than Excel would write; the ranges are shared, not copied into every rule)
        for b in blocks {
            let on: std::sync::Arc<[_]> = ranges(b.get("sqref").unwrap_or("")).into();
            for r in b.all("cfRule").take(MAX_RULES.saturating_sub(count)) {
                count += 1;
                let id = r.find("id").map(|n| n.text.trim().to_owned());
                let x = id.as_deref().and_then(|i| more.get(i)).copied();
                if x.is_some() {
                    used.insert(id.unwrap_or_default());
                }
                let dxf = r.num("dxfId").and_then(|i| dxfs.get(i as usize)).cloned();
                add(Rule::read(r, x, on.clone(), dxf, paint), &mut unknown);
            }
        }
        for b in ext {
            let on: std::sync::Arc<[_]> = ranges(b.kid("sqref").map_or("", |n| n.text.as_str())).into();
            for r in b.all("cfRule").filter(|r| r.get("id").is_none_or(|i| !used.contains(i))).take(MAX_RULES.saturating_sub(count)) {
                count += 1;
                let dxf = r.kid("dxf").map(|d| Dxf::read(d, paint));
                add(Rule::read(r, None, on.clone(), dxf, paint), &mut unknown);
            }
        }
        rules.truncate(MAX_RULES);
        rules.sort_by(|a, b| a.order.total_cmp(&b.order));
        Rules { rules, unknown, seen: Mutex::default() }
    }
}

fn ranges(s: &str) -> Vec<[u32; 4]> {
    s.split_whitespace().take(5000).filter_map(|p| crate::office::xlsx::area(p.as_bytes()).or_else(|| crate::office::xlsx::place(p.as_bytes()).map(|c| [c.0, c.1, c.0, c.1]))).collect()
}

impl Point {
    fn read(n: &Node, first: (u32, u32)) -> Option<Point> {
        let text = n.get("val").map(str::to_owned).or_else(|| n.kid("f").map(|f| f.text.clone())).unwrap_or_default();
        // a number that is not written is a nought
        let v = || if text.trim().is_empty() { Some(0.0) } else { text.trim().parse::<f64>().ok().filter(|v| v.is_finite()) };
        let f = || Expr::parse(&text, first).map(Point::Formula);
        Some(match n.get("type")? {
            "min" => Point::Min,
            "max" => Point::Max,
            "autoMin" => Point::AutoMin,
            "autoMax" => Point::AutoMax,
            "num" => v().map(Point::Num).or_else(f)?,
            "percent" => v().map(Point::Percent).or_else(f)?,
            "percentile" => v().map(Point::Percentile).or_else(f)?,
            _ => f()?,
        })
    }

    fn at(&self, s: &Stats, cx: &Cx) -> Option<f64> {
        let (min, max) = (*s.all.first()?, *s.all.last()?);
        Some(match self {
            Point::Min => min,
            Point::Max => max,
            Point::AutoMin => min.min(0.0),
            Point::AutoMax => max.max(0.0),
            Point::Num(v) => *v,
            Point::Percent(p) => min + (max - min) * p / 100.0,
            Point::Percentile(p) => {
                let at = (s.all.len() - 1) as f64 * (p / 100.0).clamp(0.0, 1.0);
                let (i, k) = (at.floor() as usize, at.fract());
                s.all[i] + (s.all.get(i + 1).copied().unwrap_or(s.all[i]) - s.all[i]) * k
            }
            Point::Formula(e) => e.eval(cx)?.num()?,
        })
    }
}

impl Rule {
    fn covers(&self, row: u32, col: u32) -> bool {
        self.on.iter().any(|a| (a[0]..=a[2]).contains(&row) && (a[1]..=a[3]).contains(&col))
    }

    fn read(r: &Node, x: Option<&Node>, on: std::sync::Arc<[[u32; 4]]>, dxf: Option<Dxf>, paint: &dyn Fn(&Node) -> Option<Rgb>) -> Option<Rule> {
        let first = (on.iter().map(|a| a[0]).min()?, on.iter().map(|a| a[1]).min()?);
        let formulas: Vec<&str> = r.kids.iter().filter(|k| k.is("formula") || k.is("f")).map(|k| k.text.as_str()).collect();
        let expr = |i: usize| formulas.get(i).and_then(|f| Expr::parse(f, first));
        let whole = || expr(0).map(Kind::Formula);
        let text = |op| match r.get("text") {
            Some(t) => Some(Kind::Text(op, t.to_lowercase())),
            None => whole(),
        };
        let kind = match r.get("type")? {
            "colorScale" => {
                let n = r.kid("colorScale")?;
                let c: Vec<Option<Rgb>> = n.all("color").map(paint).collect();
                let p: Vec<_> = n.all("cfvo").zip(c).filter_map(|(p, c)| Some((Point::read(p, first)?, c?))).collect();
                (p.len() >= 2).then_some(Kind::Scale(p))?
            }
            "dataBar" => {
                let (old, new) = (r.kid("dataBar"), x.unwrap_or(r).kid("dataBar"));
                let n = new.or(old)?;
                let get = |k: &str| n.get(k).or_else(|| old?.get(k));
                let pts: Vec<Point> = n.all("cfvo").chain(old.filter(|o| !std::ptr::eq(*o, n)).into_iter().flat_map(|o| o.all("cfvo"))).filter_map(|p| Point::read(p, first)).collect();
                let color = n.kid("fillColor").or_else(|| old?.kid("color")).and_then(paint)?;
                let len = |k: &str, d: f32| get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d).clamp(0.0, 100.0) / 100.0;
                let mut pts = pts.into_iter();
                let same = n.flag("negativeBarColorSameAsPositive") == Some(true);
                Kind::Bar {
                    points: [pts.next()?, pts.next()?],
                    color,
                    // red, if the file says nothing of it
                    minus: if same { None } else { Some(n.kid("negativeFillColor").and_then(paint).unwrap_or([255, 0, 0])) },
                    solid: n.flag("gradient") == Some(false),
                    border: n.kid("borderColor").filter(|_| n.flag("border") == Some(true)).and_then(paint).map(|c| (c, n.kid("negativeBorderColor").and_then(paint).unwrap_or(c))),
                    length: (len("minLength", 10.0), len("maxLength", 90.0)),
                    // without the newer part of the file there is no axis: the least number has the shortest bar
                    axis: match n.get("axisPosition") {
                        _ if x.is_none() && old.is_some_and(|o| std::ptr::eq(o, n)) => Axis::None,
                        Some("none") => Axis::None,
                        Some("middle") => Axis::Middle,
                        _ => Axis::Auto,
                    },
                    show: get("showValue") != Some("0"),
                    back: n.get("direction") == Some("rightToLeft"),
                }
            }
            "iconSet" => {
                let n = x.unwrap_or(r).kid("iconSet").or_else(|| r.kid("iconSet"))?;
                let mut points: Vec<(Point, bool)> = n.all("cfvo").filter_map(|p| Some((Point::read(p, first)?, p.flag("gte") != Some(false)))).collect();
                points.truncate(5);
                let set = n.get("iconSet").unwrap_or("3TrafficLights1");
                let mut icons: Vec<Option<Icon>> = (0..points.len()).map(|i| icon(set, i, points.len())).collect();
                if n.flag("reverse") == Some(true) {
                    icons.reverse();
                }
                if n.flag("custom") == Some(true) {
                    icons = n.all("cfIcon").map(|c| icon(c.get("iconSet")?, c.num("iconId")? as usize, 0)).collect();
                }
                Kind::Icons { points, icons, show: n.flag("showValue") != Some(false) }
            }
            "cellIs" => {
                let op = match r.get("operator")? {
                    "lessThan" => Op::Lt,
                    "lessThanOrEqual" => Op::Le,
                    "equal" => Op::Eq,
                    "notEqual" => Op::Ne,
                    "greaterThanOrEqual" => Op::Ge,
                    "greaterThan" => Op::Gt,
                    // two borders: written as a pair of operations in `look`
                    "between" => Op::Between,
                    "notBetween" => Op::Outside,
                    _ => return None,
                };
                Kind::Is(op, expr(0)?, expr(1))
            }
            "top10" => Kind::Top { rank: r.num("rank").unwrap_or(10.0), percent: r.flag("percent") == Some(true), bottom: r.flag("bottom") == Some(true) },
            "aboveAverage" => Kind::Average { above: r.flag("aboveAverage") != Some(false), equal: r.flag("equalAverage") == Some(true), off: r.num("stdDev").unwrap_or(0.0) },
            "duplicateValues" => Kind::Same(true),
            "uniqueValues" => Kind::Same(false),
            "containsText" => text(TextOp::Has)?,
            "notContainsText" => text(TextOp::HasNot)?,
            "beginsWith" => text(TextOp::Begins)?,
            "endsWith" => text(TextOp::Ends)?,
            "containsBlanks" => Kind::Blank(true),
            "notContainsBlanks" => Kind::Blank(false),
            "containsErrors" => Kind::Error(true),
            "notContainsErrors" => Kind::Error(false),
            // “yesterday”, “last week” are written as formulas too
            _ => whole()?,
        };
        Some(Rule { on, first, order: r.num("priority").unwrap_or(1e9), stop: r.flag("stopIfTrue") == Some(true), kind, dxf, stats: OnceLock::new() })
    }

    fn stats(&self, s: &Sheet, v: &dyn Fn(u32, u32) -> Value) -> &Stats {
        self.stats.get_or_init(|| {
            let mut out = Stats::default();
            let same = matches!(self.kind, Kind::Same(_));
            if !same && !matches!(self.kind, Kind::Scale(_) | Kind::Bar { .. } | Kind::Icons { .. } | Kind::Top { .. } | Kind::Average { .. }) {
                return out;
            }
            let mut left = MAX_CELLS;
            for a in self.on.iter() {
                for (row, col) in s.places(*a).take(left) {
                    left -= 1;
                    let v = v(row, col);
                    if same {
                        if let Some(k) = v.key() {
                            *out.same.entry(k).or_default() += 1;
                        }
                    } else if let Value::Num(n) = v {
                        out.all.push(n);
                    }
                }
            }
            out.all.sort_by(f64::total_cmp);
            let n = out.all.len().max(1) as f64;
            out.mean = out.all.iter().sum::<f64>() / n;
            out.off = (out.all.iter().map(|v| (v - out.mean).powi(2)).sum::<f64>() / n).sqrt();
            out
        })
    }

    fn look(&self, s: &Sheet, row: u32, col: u32, v: &dyn Fn(u32, u32) -> Value) -> Option<Look> {
        let cx = Cx { row, col, first: self.first, v, sheet: s };
        let value = v(row, col);
        let st = self.stats(s, v);
        let n = if let Value::Num(n) = value { Some(n) } else { None };
        let hit = match &self.kind {
            Kind::Scale(p) => {
                let n = n?;
                let at: Vec<(f64, Rgb)> = p.iter().map(|(p, c)| Some((p.at(st, &cx)?, *c))).collect::<Option<_>>()?;
                let i = at.iter().rposition(|a| n >= a.0).unwrap_or(0).min(at.len() - 2);
                let ((a, ca), (b, cb)) = (at[i], at[i + 1]);
                let k = if b > a { ((n - a) / (b - a)).clamp(0.0, 1.0) } else if n >= b { 1.0 } else { 0.0 };
                let mix = |i: usize| (ca[i] as f64 + (cb[i] as f64 - ca[i] as f64) * k).round() as u8;
                return Some(Look { dxf: Dxf { fill: Some([mix(0), mix(1), mix(2)]), ..Dxf::default() }, ..Look::default() });
            }
            Kind::Bar { points, color, minus, solid, border, length, axis, show, back } => {
                let n = n?;
                let (lo, hi) = (points[0].at(st, &cx)?, points[1].at(st, &cx)?);
                let (lo, hi) = (lo.min(hi), hi.max(lo));
                let own = if n < 0.0 { minus.unwrap_or(*color) } else { *color };
                let (mut from, mut to): (f32, f32);
                let mut line = None;
                if *axis != Axis::None && lo < 0.0 {
                    let zero = if *axis == Axis::Middle { 0.5 } else { (-lo / (hi.max(0.0) - lo)) as f32 };
                    // around the middle both sides are measured by the longer one
                    let far = if *axis == Axis::Middle { hi.max(-lo) } else { 0.0 };
                    let (lo, hi) = (lo.min(-far), hi.max(far));
                    let reach = |v: f64| if v < 0.0 { zero * (v / lo).clamp(0.0, 1.0) as f32 } else if hi > 0.0 { (1.0 - zero) * (v / hi).clamp(0.0, 1.0) as f32 } else { 0.0 };
                    (from, to) = if n < 0.0 { (zero - reach(n), zero) } else { (zero, zero + reach(n)) };
                    line = Some(zero);
                } else {
                    let k = if hi > lo { ((n - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 } else { 1.0 };
                    (from, to) = (0.0, length.0 + (length.1 - length.0) * k);
                }
                if *back {
                    (from, to) = (1.0 - to, 1.0 - from);
                    line = line.map(|z| 1.0 - z);
                }
                return Some(Look { bar: Some(Bar { from, to, axis: line, color: own, solid: *solid, border: border.map(|b| if n < 0.0 { b.1 } else { b.0 }) }), no_value: !show, ..Look::default() });
            }
            Kind::Icons { points, icons, show } => {
                let n = n?;
                let mut best = 0;
                for (i, (p, or_equal)) in points.iter().enumerate().skip(1) {
                    let at = p.at(st, &cx)?;
                    if n > at || *or_equal && n >= at {
                        best = i;
                    }
                }
                return Some(Look { icon: *icons.get(best)?, no_value: !show, ..Look::default() });
            }
            Kind::Is(op, a, b) => {
                let a = a.eval(&cx)?;
                match op {
                    Op::Between | Op::Outside => {
                        let b = b.as_ref()?.eval(&cx)?;
                        let (a, b) = if a.order(&b) == Some(Ordering::Greater) { (b, a) } else { (a, b) };
                        let inside = value.order(&a)? != Ordering::Less && value.order(&b)? != Ordering::Greater;
                        inside == (*op == Op::Between)
                    }
                    // an empty cell is not “less than 5”, but it is “equal to nothing”
                    _ if value == Value::Empty && !matches!(op, Op::Eq | Op::Ne) => false,
                    _ => op.of(&value, &a)?,
                }
            }
            Kind::Top { rank, percent, bottom } => {
                let n = n?;
                let len = st.all.len();
                if len == 0 {
                    return None;
                }
                let k = if *percent { (len as f64 * rank / 100.0).floor().max(1.0) } else { *rank }.clamp(1.0, len as f64) as usize;
                if *bottom { n <= st.all[k - 1] } else { n >= st.all[len - k] }
            }
            Kind::Average { above, equal, off } => {
                let n = n?;
                let at = st.mean + if *above { st.off * off } else { -st.off * off };
                (*equal && n == at) || if *above { n > at } else { n < at }
            }
            Kind::Same(twice) => (st.same.get(&value.key()?).copied().unwrap_or(0) > 1) == *twice,
            Kind::Text(op, t) => {
                let v = value.text().to_lowercase();
                match op {
                    TextOp::Has => v.contains(t),
                    TextOp::HasNot => !v.contains(t),
                    TextOp::Begins => v.starts_with(t),
                    TextOp::Ends => v.ends_with(t),
                }
            }
            Kind::Blank(yes) => value.text().trim().is_empty() == *yes,
            Kind::Error(yes) => (value == Value::Error) == *yes,
            Kind::Formula(e) => e.eval(&cx)?.truth()?,
        };
        (hit).then(|| Look { dxf: self.dxf.clone().unwrap_or_default(), ..Look::default() })
    }
}

// as Excel 2016 and later paints them
const GREEN: Rgb = [104, 163, 144];
const YELLOW: Rgb = [234, 194, 130];
const RED: Rgb = [214, 85, 50];
const GRAY: Rgb = [127, 127, 127];
const PINK: Rgb = [252, 186, 179];
const BLACK: Rgb = [64, 64, 64];

/// The icon number `i` (from the least values) of a set; `n` — how many the rule has.
fn icon(set: &str, i: usize, n: usize) -> Option<Icon> {
    let n = if n > 0 { n } else { set.bytes().next().map_or(3, |c| (c as usize).wrapping_sub(48).clamp(3, 5)) };
    let i = i.min(n - 1);
    // from the worst to the best, for three, four and five
    let turn = match n {
        3 => [180.0, 90.0, 0.0, 0.0, 0.0][i],
        4 => [180.0, 135.0, 45.0, 0.0, 0.0][i],
        _ => [180.0, 135.0, 90.0, 45.0, 0.0][i],
    };
    let color = if i == 0 { RED } else if i + 1 == n { GREEN } else { YELLOW };
    Some(match set {
        "3Arrows" | "4Arrows" | "5Arrows" => Icon::Arrow(turn, color),
        "3ArrowsGray" | "4ArrowsGray" | "5ArrowsGray" => Icon::Arrow(turn, GRAY),
        "3TrafficLights1" => Icon::Light(color),
        "3TrafficLights2" => Icon::Lamp(color),
        "4TrafficLights" => Icon::Light([BLACK, RED, YELLOW, GREEN][i.min(3)]),
        "4RedToBlack" => Icon::Light([BLACK, [177; 3], PINK, RED][i.min(3)]),
        "3Flags" => Icon::Flag(color),
        "3Signs" => [Icon::Diamond(RED), Icon::Triangle(YELLOW), Icon::Light(GREEN)][i.min(2)],
        "3Symbols" => Icon::Sign(2 - i.min(2) as u8, color, true),
        "3Symbols2" => Icon::Sign(2 - i.min(2) as u8, color, false),
        "4Rating" => Icon::Bars(i as u8 + 1, 4),
        "5Rating" => Icon::Bars(i as u8, 4),
        "5Quarters" => Icon::Pie(4 - i as u8),
        "5Boxes" => Icon::Boxes(i as u8),
        "3Stars" => Icon::Star(i.min(2) as u8),
        "3Triangles" => Icon::Wedge(i.min(2) as u8),
        _ => return None,
    })
}

// ---------------------------------------------------------------- formulas

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Lt,
    Le,
    Eq,
    Ne,
    Ge,
    Gt,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Join,
    Between,
    Outside,
}

impl Op {
    fn of(self, a: &Value, b: &Value) -> Option<bool> {
        let o = a.order(b)?;
        Some(match self {
            Op::Lt => o == Ordering::Less,
            Op::Le => o != Ordering::Greater,
            Op::Eq => o == Ordering::Equal,
            Op::Ne => o != Ordering::Equal,
            Op::Ge => o != Ordering::Less,
            Op::Gt => o == Ordering::Greater,
            _ => return None,
        })
    }
}

/// A cell of a formula: its place and whether it moves along with the cell the rule is asked about.
#[derive(Clone, Copy, Debug)]
struct Ref {
    row: u32,
    col: u32,
    row_moves: bool,
    col_moves: bool,
}

#[derive(Debug)]
enum Expr {
    Val(Value),
    Cell(Ref),
    Area(Ref, Ref),
    Two(Op, Box<Expr>, Box<Expr>),
    Minus(Box<Expr>),
    Percent(Box<Expr>),
    Call(String, Vec<Expr>),
}

struct Cx<'a> {
    row: u32,
    col: u32,
    first: (u32, u32),
    v: &'a dyn Fn(u32, u32) -> Value,
    sheet: &'a Sheet,
}

/// Functions known here; a formula with another one is not evaluated at all.
const KNOWN: &[&str] = &[
    "AND", "OR", "NOT", "IF", "ISBLANK", "ISERROR", "ISERR", "ISNA", "ISNUMBER", "ISTEXT", "ISEVEN", "ISODD", "MOD", "ROW", "COLUMN", "LEN", "LEFT", "RIGHT", "MID", "SEARCH", "FIND", "TODAY", "ABS", "INT", "ROUND", "MAX",
    "MIN", "SUM", "COUNT", "COUNTA", "COUNTBLANK", "AVERAGE", "MEDIAN", "LARGE", "SMALL", "COUNTIF", "WEEKDAY", "MONTH", "YEAR", "DAY", "UPPER", "LOWER", "TRIM", "EXACT", "VALUE", "TRUE", "FALSE", "IFERROR", "FLOOR",
    "ROUNDDOWN", "T", "N",
];
/// Cells one call may look at: a rule is asked for every cell in view.
const MAX_AREA: usize = 20_000;

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    deep: u8,
    /// Signs so far: “1+1+1…” is a tree as deep as it is long, and it is counted by functions that call themselves.
    ops: u16,
}

impl Expr {
    fn parse(s: &str, _first: (u32, u32)) -> Option<Expr> {
        if s.len() > 4000 {
            return None;
        }
        let mut p = Parser { s: s.trim().trim_start_matches('=').as_bytes(), at: 0, deep: 0, ops: 0 };
        let e = p.compare()?;
        p.space();
        (p.at == p.s.len()).then_some(e)
    }

    fn eval(&self, cx: &Cx) -> Option<Value> {
        let place = |r: &Ref| {
            let row = if r.row_moves { r.row as i64 + cx.row as i64 - cx.first.0 as i64 } else { r.row as i64 };
            let col = if r.col_moves { r.col as i64 + cx.col as i64 - cx.first.1 as i64 } else { r.col as i64 };
            (u32::try_from(row).ok().zip(u32::try_from(col).ok())).filter(|p| p.0 < 1 << 20 && p.1 < 1 << 14)
        };
        Some(match self {
            Expr::Val(v) => v.clone(),
            Expr::Cell(r) => place(r).map_or(Value::Error, |p| (cx.v)(p.0, p.1)),
            Expr::Area(..) => return None,
            Expr::Minus(e) => e.eval(cx)?.num().map_or(Value::Error, |v| Value::Num(-v)),
            Expr::Percent(e) => e.eval(cx)?.num().map_or(Value::Error, |v| Value::Num(v / 100.0)),
            Expr::Two(op, a, b) => {
                let (a, b) = (a.eval(cx)?, b.eval(cx)?);
                if a == Value::Error || b == Value::Error {
                    return Some(Value::Error);
                }
                let math = |f: fn(f64, f64) -> f64| match (a.num(), b.num()) {
                    (Some(a), Some(b)) => Some(f(a, b)).filter(|v| v.is_finite()).map_or(Value::Error, Value::Num),
                    _ => Value::Error,
                };
                match op {
                    Op::Add => math(|a, b| a + b),
                    Op::Sub => math(|a, b| a - b),
                    Op::Mul => math(|a, b| a * b),
                    Op::Div => math(|a, b| a / b),
                    Op::Pow => math(f64::powf),
                    Op::Join => Value::Text(format!("{}{}", a.text(), b.text())),
                    op => Value::Bool(op.of(&a, &b)?),
                }
            }
            Expr::Call(name, args) => return call(name, args, cx, &place),
        })
    }
}

fn call(name: &str, args: &[Expr], cx: &Cx, place: &dyn Fn(&Ref) -> Option<(u32, u32)>) -> Option<Value> {
    let v = |i: usize| args.get(i).map_or(Some(Value::Empty), |a| a.eval(cx));
    let num = |i: usize| Some(v(i)?.num());
    let text = |i: usize| Some(v(i)?.text());
    let truth = |b: bool| Some(Value::Bool(b));
    // all the values of the arguments, areas cell by cell; empty places are not there
    let all = || -> Option<Vec<Value>> {
        let mut out = Vec::new();
        for a in args {
            match a {
                Expr::Area(a, b) => {
                    let (a, b) = (place(a)?, place(b)?);
                    let r = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
                    for (row, col) in cx.sheet.places(r) {
                        out.push((cx.v)(row, col));
                        if out.len() > MAX_AREA {
                            return None;
                        }
                    }
                }
                a => out.push(a.eval(cx)?),
            }
        }
        Some(out)
    };
    let nums = || Some(all()?.into_iter().filter_map(|v| if let Value::Num(n) = v { Some(n) } else { None }).collect::<Vec<f64>>());
    let of = |v: Option<f64>| Some(v.filter(|v| v.is_finite()).map_or(Value::Error, Value::Num));
    let cut = |s: String, from: usize, n: usize| Some(Value::Text(s.chars().skip(from).take(n).collect()));
    match name {
        "TRUE" | "FALSE" => truth(name == "TRUE"),
        "AND" | "OR" => {
            let mut any = false;
            for a in all()? {
                match a {
                    Value::Empty | Value::Text(_) => {}
                    Value::Error => return Some(Value::Error),
                    v => {
                        any = true;
                        if v.truth()? != (name == "AND") {
                            return truth(name == "OR");
                        }
                    }
                }
            }
            if any { truth(name == "AND") } else { Some(Value::Error) }
        }
        "NOT" => match v(0)? {
            Value::Error => Some(Value::Error),
            v => truth(!v.truth()?),
        },
        "IF" => match v(0)? {
            Value::Error => Some(Value::Error),
            c if c.truth()? => v(1),
            _ if args.len() > 2 => v(2),
            _ => truth(false),
        },
        "IFERROR" => if v(0)? == Value::Error { v(1) } else { v(0) },
        "ISBLANK" => truth(v(0)? == Value::Empty),
        "ISERROR" | "ISERR" | "ISNA" => truth(v(0)? == Value::Error),
        "ISNUMBER" => truth(matches!(v(0)?, Value::Num(_))),
        "ISTEXT" => truth(matches!(v(0)?, Value::Text(_))),
        "ISEVEN" | "ISODD" => match num(0)? {
            Some(n) => truth((n.trunc() % 2.0 == 0.0) == (name == "ISEVEN")),
            None => Some(Value::Error),
        },
        "ROW" | "COLUMN" => {
            let p = match args.first() {
                None => (cx.row, cx.col),
                Some(Expr::Cell(r)) | Some(Expr::Area(r, _)) => place(r)?,
                _ => return None,
            };
            Some(Value::Num(if name == "ROW" { p.0 } else { p.1 } as f64 + 1.0))
        }
        "MOD" => of(num(0)?.zip(num(1)?).map(|(a, b)| a - b * (a / b).floor())),
        "ABS" => of(num(0)?.map(f64::abs)),
        "INT" => of(num(0)?.map(f64::floor)),
        "ROUND" | "ROUNDDOWN" => of(num(0)?.zip(num(1)?).map(|(a, b)| {
            let k = 10f64.powi(b.clamp(-20.0, 20.0) as i32);
            if name == "ROUND" { (a * k).round() / k } else { (a * k).trunc() / k }
        })),
        "FLOOR" => of(num(0)?.zip(num(1)?).map(|(a, b)| (a / b).floor() * b)),
        "LEN" => Some(Value::Num(text(0)?.chars().count() as f64)),
        "LEFT" => cut(text(0)?, 0, if args.len() > 1 { num(1)??.max(0.0) as usize } else { 1 }),
        "RIGHT" => {
            let (s, n) = (text(0)?, if args.len() > 1 { num(1)??.max(0.0) as usize } else { 1 });
            let len = s.chars().count();
            cut(s, len.saturating_sub(n), n)
        }
        "MID" => cut(text(0)?, (num(1)??.max(1.0) - 1.0) as usize, num(2)??.max(0.0) as usize),
        "SEARCH" | "FIND" => {
            if v(1)? == Value::Error {
                return Some(Value::Error);
            }
            let (mut a, mut b) = (text(0)?, text(1)?);
            if name == "SEARCH" {
                (a, b) = (a.to_lowercase(), b.to_lowercase());
                if a.contains(['*', '?', '~']) {
                    return None;
                }
            }
            Some(b.find(&a).map_or(Value::Error, |i| Value::Num(b[..i].chars().count() as f64 + 1.0)))
        }
        "UPPER" => Some(Value::Text(text(0)?.to_uppercase())),
        "LOWER" => Some(Value::Text(text(0)?.to_lowercase())),
        "TRIM" => Some(Value::Text(text(0)?.split_whitespace().collect::<Vec<_>>().join(" "))),
        "EXACT" => truth(text(0)? == text(1)?),
        "VALUE" | "N" => of(num(0)?),
        "T" => Some(if let Value::Text(t) = v(0)? { Value::Text(t) } else { Value::Text(String::new()) }),
        "TODAY" => Some(Value::Num(today())),
        "WEEKDAY" => {
            let d = num(0)??.floor();
            let kind = if args.len() > 1 { num(1)?? } else { 1.0 };
            // the first day of the calendar of Excel is taken for a Sunday
            let sun = (d - 1.0).rem_euclid(7.0);
            Some(Value::Num(match kind as i64 {
                1 => sun + 1.0,
                2 => (sun + 6.0).rem_euclid(7.0) + 1.0,
                3 => (sun + 6.0).rem_euclid(7.0),
                _ => return None,
            }))
        }
        "YEAR" | "MONTH" | "DAY" => {
            let (y, m, d) = date(num(0)??);
            Some(Value::Num(match name {
                "YEAR" => y,
                "MONTH" => m,
                _ => d,
            } as f64))
        }
        "SUM" => of(Some(nums()?.iter().sum())),
        "COUNT" => of(Some(nums()?.len() as f64)),
        "COUNTA" => of(Some(all()?.iter().filter(|v| **v != Value::Empty).count() as f64)),
        "COUNTBLANK" => match args {
            [Expr::Area(a, b)] => {
                let (a, b) = (place(a)?, place(b)?);
                let size = (a.0.abs_diff(b.0) as f64 + 1.0) * (a.1.abs_diff(b.1) as f64 + 1.0);
                of(Some(size - all()?.iter().filter(|v| !v.text().is_empty()).count() as f64))
            }
            _ => None,
        },
        "MAX" | "MIN" => {
            let n = nums()?;
            of(Some(if n.is_empty() { 0.0 } else if name == "MAX" { n.into_iter().fold(f64::MIN, f64::max) } else { n.into_iter().fold(f64::MAX, f64::min) }))
        }
        "AVERAGE" => {
            let n = nums()?;
            of(Some(n.iter().sum::<f64>() / n.len() as f64))
        }
        "MEDIAN" => {
            let mut n = nums()?;
            n.sort_by(f64::total_cmp);
            of(n.get(n.len() / 2).map(|b| if n.len() % 2 == 1 { *b } else { (n[n.len() / 2 - 1] + b) / 2.0 }))
        }
        "LARGE" | "SMALL" if args.len() != 2 => None,
        "LARGE" | "SMALL" => {
            let k = num(1)??;
            let mut n = call("COUNT", &args[..1], cx, place).and(Some(()))
                .and_then(|_| match &args[0] {
                    Expr::Area(a, b) => {
                        let (a, b) = (place(a)?, place(b)?);
                        let v: Vec<f64> = cx.sheet.places([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]).filter_map(|p| if let Value::Num(n) = (cx.v)(p.0, p.1) { Some(n) } else { None }).collect();
                        Some(v)
                    }
                    _ => None,
                })?;
            n.sort_by(f64::total_cmp);
            if name == "LARGE" {
                n.reverse();
            }
            of((k >= 1.0).then(|| n.get(k as usize - 1).copied()).flatten())
        }
        "COUNTIF" => {
            let [Expr::Area(..), want] = args else { return None };
            let want = want.eval(cx)?;
            let (op, to) = if let Value::Text(t) = &want {
                let found = [("<=", Op::Le), (">=", Op::Ge), ("<>", Op::Ne), ("<", Op::Lt), (">", Op::Gt), ("=", Op::Eq)].into_iter().find(|p| t.starts_with(p.0));
                let rest = found.map_or(t.as_str(), |f| &t[f.0.len()..]);
                if rest.contains(['*', '?']) {
                    return None;
                }
                (found.map_or(Op::Eq, |f| f.1), rest.trim().parse().map_or_else(|_| Value::Text(rest.into()), Value::Num))
            } else {
                (Op::Eq, want)
            };
            let cells = call_all(&args[0], cx, place)?;
            of(Some(cells.iter().filter(|v| **v != Value::Empty && op.of(v, &to) == Some(true)).count() as f64))
        }
        _ => None,
    }
}

fn call_all(a: &Expr, cx: &Cx, place: &dyn Fn(&Ref) -> Option<(u32, u32)>) -> Option<Vec<Value>> {
    let Expr::Area(a, b) = a else { return None };
    let (a, b) = (place(a)?, place(b)?);
    let v: Vec<Value> = cx.sheet.places([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]).take(MAX_AREA + 1).map(|p| (cx.v)(p.0, p.1)).collect();
    (v.len() <= MAX_AREA).then_some(v)
}

/// The number of today in the calendar of Excel.
fn today() -> f64 {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME { wYear: 0, wMonth: 0, wDayOfWeek: 0, wDay: 0, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    days(t.wYear as i64, t.wMonth as i64, t.wDay as i64)
}

fn days(y: i64, m: i64, d: i64) -> f64 {
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + d - 1;
    // 1899-12-30 is the day 0
    (era * 146_097 + doe - 719_468 + 25_569) as f64
}

fn date(v: f64) -> (i64, i64, i64) {
    let z = v.floor() as i64 - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    fn eat(&mut self, t: &str) -> bool {
        self.space();
        let hit = self.s[self.at..].starts_with(t.as_bytes());
        if hit {
            self.at += t.len();
        }
        hit
    }

    fn level(&mut self, ops: &[(&str, Op)], next: fn(&mut Self) -> Option<Expr>) -> Option<Expr> {
        self.deep += 1;
        if self.deep > 120 {
            return None;
        }
        let mut a = next(self)?;
        while let Some(o) = ops.iter().find(|o| self.eat(o.0)) {
            self.one_more()?;
            a = Expr::Two(o.1, Box::new(a), Box::new(next(self)?));
        }
        self.deep -= 1;
        Some(a)
    }

    fn one_more(&mut self) -> Option<()> {
        self.ops += 1;
        (self.ops <= 400).then_some(())
    }

    fn compare(&mut self) -> Option<Expr> {
        self.level(&[("<=", Op::Le), (">=", Op::Ge), ("<>", Op::Ne), ("<", Op::Lt), (">", Op::Gt), ("=", Op::Eq)], Self::join)
    }

    fn join(&mut self) -> Option<Expr> {
        self.level(&[("&", Op::Join)], Self::sum)
    }

    fn sum(&mut self) -> Option<Expr> {
        self.level(&[("+", Op::Add), ("-", Op::Sub)], Self::product)
    }

    fn product(&mut self) -> Option<Expr> {
        self.level(&[("*", Op::Mul), ("/", Op::Div)], Self::power)
    }

    fn power(&mut self) -> Option<Expr> {
        self.level(&[("^", Op::Pow)], Self::sign)
    }

    fn sign(&mut self) -> Option<Expr> {
        if self.eat("-") {
            self.deep += 1;
            return if self.deep > 120 { None } else { Some(Expr::Minus(Box::new(self.sign()?))) };
        }
        self.eat("+");
        let mut e = self.atom()?;
        while self.eat("%") {
            self.one_more()?;
            e = Expr::Percent(Box::new(e));
        }
        Some(e)
    }

    fn atom(&mut self) -> Option<Expr> {
        self.space();
        let c = *self.s.get(self.at)?;
        if c == b'(' {
            self.at += 1;
            let e = self.compare()?;
            return self.eat(")").then_some(e);
        }
        if c == b'"' {
            let mut out = Vec::new();
            self.at += 1;
            loop {
                let c = *self.s.get(self.at)?;
                self.at += 1;
                if c == b'"' {
                    if self.s.get(self.at) != Some(&b'"') {
                        break;
                    }
                    self.at += 1;
                }
                out.push(c);
            }
            return Some(Expr::Val(Value::Text(String::from_utf8_lossy(&out).into_owned())));
        }
        if c.is_ascii_digit() || c == b'.' {
            let from = self.at;
            while self.s.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == b'.' || (matches!(c, b'e' | b'E')) || (matches!(c, b'+' | b'-') && matches!(self.s[self.at - 1], b'e' | b'E'))) {
                self.at += 1;
            }
            return std::str::from_utf8(&self.s[from..self.at]).ok()?.parse().ok().map(|v| Expr::Val(Value::Num(v)));
        }
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'$' | b'_' | b'.')) {
            self.at += 1;
        }
        let word = std::str::from_utf8(&self.s[from..self.at]).ok()?.to_owned();
        if word.is_empty() || self.s.get(self.at) == Some(&b'!') {
            // another sheet
            return None;
        }
        if self.s.get(self.at) == Some(&b'(') {
            self.at += 1;
            let name = word.trim_start_matches("_xlfn.").to_uppercase();
            if !KNOWN.contains(&name.as_str()) {
                return None;
            }
            let mut args = Vec::new();
            if !self.eat(")") {
                loop {
                    args.push(self.compare()?);
                    if self.eat(")") {
                        break;
                    }
                    if !self.eat(",") || args.len() > 60 {
                        return None;
                    }
                }
            }
            return Some(Expr::Call(name, args));
        }
        if let Some(a) = reference(&word) {
            if self.s.get(self.at) == Some(&b':') {
                self.at += 1;
                let from = self.at;
                while self.s.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'$') {
                    self.at += 1;
                }
                return Some(Expr::Area(a, reference(std::str::from_utf8(&self.s[from..self.at]).ok()?)?));
            }
            return Some(Expr::Cell(a));
        }
        match word.to_uppercase().as_str() {
            "TRUE" => Some(Expr::Val(Value::Bool(true))),
            "FALSE" => Some(Expr::Val(Value::Bool(false))),
            _ => None,
        }
    }
}

/// “$B$2”, “B2”.
fn reference(s: &str) -> Option<Ref> {
    let plain: Vec<u8> = s.bytes().filter(|c| *c != b'$').map(|c| c.to_ascii_uppercase()).collect();
    let digits = plain.iter().position(|c| c.is_ascii_digit())?;
    if digits == 0 || digits > 3 {
        return None;
    }
    let (row, col) = crate::office::xlsx::place(&plain)?;
    let col_fixed = s.starts_with('$');
    let row_fixed = s[1..].contains('$');
    Some(Ref { row, col, row_moves: !row_fixed, col_moves: !col_fixed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(f: &str, at: (u32, u32)) -> Option<Value> {
        let s = Sheet::default();
        // the cell in the row r and the column c holds r * 10 + c; the row 5 is empty, the row 6 — a text
        let v = |r: u32, c: u32| match r {
            5 => Value::Empty,
            6 => Value::Text("Done soon".into()),
            _ => Value::Num((r * 10 + c) as f64),
        };
        Expr::parse(f, (0, 0))?.eval(&Cx { row: at.0, col: at.1, first: (0, 0), v: &v, sheet: &s })
    }

    /// What a file of anybody may say: no arguments, chains without end.
    #[test]
    fn formulas_of_strangers() {
        for f in ["LARGE()", "SMALL()", "LARGE(1)", "LARGE(A1:A3)", "LARGE(A1:A3,0)", "SMALL(A1:A3,-1)", "MEDIAN()", "AVERAGE()", "COUNTIF()", "MAX()", "MOD()", "LEFT()", "SEARCH()", "WEEKDAY()", "YEAR()", "ROUND()", "IF()", "NOT()"] {
            let _ = eval(f, (0, 0)); // whatever it is, no panic
        }
        assert!(eval(&vec!["1"; 1500].join("+"), (0, 0)).is_none() && eval(&format!("1{}", "%".repeat(3000)), (0, 0)).is_none());
        assert_eq!(eval(&vec!["1"; 100].join("+"), (0, 0)), Some(Value::Num(100.0)));
        for set in ["3Arrows", "4RedToBlack", "4TrafficLights", "5Boxes", "3Signs", "4Rating"] {
            for n in 0..6 {
                for i in 0..6 {
                    icon(set, i, n);
                }
            }
        }
        let area = Rule { on: vec![[0, 0, 9, 9]].into(), first: (0, 0), order: 0.0, stop: false, kind: Kind::Top { rank: 10.0, percent: false, bottom: false }, dxf: None, stats: OnceLock::new() };
        assert!(area.look(&Sheet::default(), 1, 1, &|_, _| Value::Num(1.0)).is_none(), "the best ten of nothing");
    }

    #[test]
    fn formulas() {
        let yes = |f: &str, at| assert_eq!(eval(f, at), Some(Value::Bool(true)), "{f}");
        let no = |f: &str, at| assert_eq!(eval(f, at), Some(Value::Bool(false)), "{f}");
        yes("=A1>5", (2, 0));
        no("$A$1>5", (2, 0));
        yes("$A1=20", (2, 3));
        yes("MOD(ROW(),2)=0", (1, 0));
        no("MOD(ROW(),2)=0", (2, 0));
        yes("AND(A1>=20,A1<=20,NOT(ISBLANK(A1)))", (2, 0));
        yes("ISBLANK(A1)", (5, 0));
        yes("NOT(ISERROR(SEARCH(\"done\",A1)))", (6, 0));
        no("NOT(ISERROR(SEARCH(\"late\",A1)))", (6, 0));
        yes("LEFT(A1,4)=\"DONE\"", (6, 0));
        yes("1+2*3^2-4/2=17", (0, 0));
        yes("-2+50%*4=0", (0, 0));
        yes("IF(A1>5,\"a\"&\"b\",0)=\"AB\"", (2, 0));
        yes("WEEKDAY(DAY(45000)+44984,2)=2", (0, 0));
        yes("AND(YEAR(45000)=2023,MONTH(45000)=3,DAY(45000)=15)", (0, 0));
        yes("TODAY()>46000", (0, 0));
        // what is not known does nothing
        for f in ["VLOOKUP(A1,B1:C9,2)", "Sheet2!A1>5", "A1>", "Total>5", "SEARCH(\"a*\",A1)"] {
            assert_eq!(eval(f, (0, 0)), None, "{f}");
        }
        assert_eq!(eval(&"(".repeat(3000), (0, 0)).map(|_| ()), None);
        assert_eq!(days(1970, 1, 1), 25_569.0);
    }
}
