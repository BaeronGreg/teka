//! Tables: the styles (also the usual ones of PowerPoint, which other programs name without writing them down),
//! heights that grow with the text, merged cells, borders.

use super::dom::Node;
use super::gfx::*;
use super::slide::{Base, Place, Show};
use super::text::{Block, Fit};
use super::{geom, Part};
use std::collections::HashMap;
use std::sync::OnceLock;

const EMU: f64 = 12_700.0;
const MAX_ROWS: usize = 3000;
const MAX_COLS: usize = 400;

struct Cell<'a> {
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
    fill: Option<Fill>,
    block: Block,
    pad: [f64; 4],
    anchor: u8,
    /// 0, 90 or 270.
    turn: f64,
    pr: Option<&'a Node>,
}

/// The parts of a style that speak about a cell, the weakest first, with the block of cells each one covers.
type Region<'a> = (&'a Node, [usize; 4]);

pub fn draw<'a>(s: &Show<'a>, c: &Canvas, t: &'a Node, b: &Place, part: &'a Part) {
    let pr = t.kid("tblPr");
    let flag = |k: &str| pr.and_then(|p| p.flag(k)).unwrap_or(false);
    let style: Option<&'a Node> = pr.and_then(|p| p.kid("tableStyle").or_else(|| find_style(s, p.kid("tableStyleId")?.text.trim())));
    let cols: Vec<f64> = t.kid("tblGrid").into_iter().flat_map(|g| g.all("gridCol")).take(MAX_COLS).map(|g| (g.num("w").unwrap_or(0.0) / EMU).max(0.0)).collect();
    let rows: Vec<&'a Node> = t.all("tr").take(MAX_ROWS).collect();
    let (n, m) = (cols.len(), rows.len());
    if n == 0 || m == 0 {
        return;
    }
    let (head, foot) = (usize::from(flag("firstRow")), usize::from(flag("lastRow")));
    let (first, last) = (usize::from(flag("firstCol")), usize::from(flag("lastCol")));
    let regions = |r: usize, k: usize| -> Vec<Region<'a>> {
        let Some(st) = style else { return Vec::new() };
        let mut out: Vec<Region> = Vec::new();
        let mut add = |name: &str, area: [usize; 4]| {
            if let Some(x) = st.kid(name) {
                out.push((x, area));
            }
        };
        add("wholeTbl", [0, 0, m, n]);
        let (inside_r, inside_c) = (r >= head && r + foot < m, k >= first && k + last < n);
        if flag("bandCol") && inside_c {
            add(if (k - first) % 2 == 0 { "band1V" } else { "band2V" }, [head, k, m - foot, k + 1]);
        }
        if flag("bandRow") && inside_r {
            add(if (r - head) % 2 == 0 { "band1H" } else { "band2H" }, [r, 0, r + 1, n]);
        }
        let (top, bottom, left, right) = (head == 1 && r == 0, foot == 1 && r + 1 == m, first == 1 && k == 0, last == 1 && k + 1 == n);
        if left {
            add("firstCol", [0, 0, m, 1]);
        }
        if right {
            add("lastCol", [0, n - 1, m, n]);
        }
        if top {
            add("firstRow", [0, 0, 1, n]);
        }
        if bottom {
            add("lastRow", [m - 1, 0, m, n]);
        }
        for (on, name) in [(top && left, "nwCell"), (top && right, "neCell"), (bottom && left, "swCell"), (bottom && right, "seCell")] {
            if on {
                add(name, [r, k, r + 1, k + 1]);
            }
        }
        out
    };
    let mut heights: Vec<f64> = rows.iter().map(|r| (r.num("h").unwrap_or(0.0) / EMU).max(0.0)).collect();
    let mut cells: Vec<Cell<'a>> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        if s.out_of_time() {
            break;
        }
        for (k, tc) in row.all("tc").take(n).enumerate() {
            if tc.flag("hMerge") == Some(true) || tc.flag("vMerge") == Some(true) {
                continue;
            }
            let span = |a: &str, max: usize| (tc.num(a).unwrap_or(1.0).max(1.0) as usize).min(max);
            let (rs, cs) = (span("rowSpan", m - r), span("gridSpan", n - k));
            let reg = regions(r, k);
            let pr = tc.kid("tcPr");
            let w: f64 = cols[k..k + cs].iter().sum();
            let hint = (w, heights[r]);
            let fill = pr.and_then(|p| s.fill_in(p, s.cx(), Some(part), hint)).or_else(|| {
                reg.iter().rev().find_map(|(x, _)| {
                    let x = x.kid("tcStyle")?;
                    x.kid("fill").and_then(|f| s.fill_in(f, s.cx(), None, hint)).or_else(|| s.style_fill(x.kid("fillRef")?, hint))
                })
            });
            let mut base = Base { lists: s.default_text().into_iter().collect(), ..Base::default() };
            for (x, _) in &reg {
                if let Some(x) = x.kid("tcTxStyle") {
                    base.bold = x.get("b").map(|v| v == "on").or(base.bold);
                    base.italic = x.get("i").map(|v| v == "on").or(base.italic);
                    base.color = s.cx().of(x).or(base.color);
                    if let Some(f) = x.kid("fontRef") {
                        base.font = Some(if f.get("idx") == Some("major") { "+mj" } else { "+mn" });
                    }
                }
            }
            let side = |a: &str, d: f64| pr.and_then(|p| p.num(a)).unwrap_or(d) / EMU;
            let pad = [side("marL", 91_440.0), side("marT", 45_720.0), side("marR", 91_440.0), side("marB", 45_720.0)];
            let turn = match pr.and_then(|p| p.get("vert")) {
                Some("vert" | "eaVert") => 90.0,
                Some("vert270") => 270.0,
                _ => 0.0,
            };
            let tall: f64 = heights[r..r + rs].iter().sum();
            let width = if turn == 0.0 { w - pad[0] - pad[2] } else { tall - pad[1] - pad[3] };
            let block = tc.kid("txBody").map(|b| s.fonts.layout(&s.paras(b, &base, part), width.max(1.0), Fit { wrap: true, scale: 1.0, reduce: 0.0 })).unwrap_or_default();
            if turn == 0.0 {
                let need = block.height + pad[1] + pad[3];
                if need > tall + 0.01 {
                    heights[r + rs - 1] += need - tall;
                }
            }
            let anchor = match pr.and_then(|p| p.get("anchor")) {
                Some("ctr") => 1,
                Some("b") => 2,
                _ => 0,
            };
            cells.push(Cell { row: r, col: k, rows: rs, cols: cs, fill, block, pad, anchor, turn, pr });
        }
    }
    let sums = |v: &[f64]| {
        let mut at = 0.0;
        std::iter::once(0.0).chain(v.iter().map(|x| {
            at += x;
            at
        })).collect::<Vec<f64>>()
    };
    let (xs, ys) = (sums(&cols), sums(&heights));
    let whole = [0.0, 0.0, xs[n], ys[m]];
    let area = |q: &Cell| [xs[q.col], ys[q.row], xs[q.col + q.cols], ys[q.row + q.rows]];
    let back = style.and_then(|s| s.kid("tblBg"));
    let fills = |c: &Canvas| {
        c.place(b.m);
        if let Some(f) = pr.and_then(|p| s.fill_in(p, s.cx(), Some(part), size(whole))).or_else(|| {
            let g = back?;
            g.kid("fill").and_then(|f| s.fill_in(f, s.cx(), None, size(whole))).or_else(|| s.style_fill(g.kid("fillRef")?, size(whole)))
        }) {
            c.fill(&geom::rect(whole[2], whole[3]).paths[0].cmds, &f, whole, b.turn);
        }
        for q in &cells {
            if let Some(f) = q.fill.as_ref().filter(|f| !f.is_none()) {
                c.fill(&boxed(area(q)), f, area(q), b.turn);
            }
        }
    };
    let fx = match pr.and_then(|p| p.kid("effectLst")) {
        Some(e) => s.effects(Some(e), s.cx(), b.turn),
        None => s.effects_of(back.and_then(|g| g.kid("effectRef"))),
    };
    match if fx.any() { c.sheet().ok() } else { None } {
        Some(sheet) => {
            fills(&sheet);
            let _ = c.lay(&sheet, &fx);
        }
        None => fills(c),
    }
    // every border belongs to two cells: what a cell says itself beats a style
    let mut edges: HashMap<(bool, usize, usize), (usize, Line)> = HashMap::new();
    c.place(b.m);
    for q in &cells {
        let reg: Vec<(Vec<Region>, usize, usize)> = (q.row..q.row + q.rows).flat_map(|r| (q.col..q.col + q.cols).map(move |k| (r, k))).take(10_000).filter(|(r, k)| *r == q.row || *r + 1 == q.row + q.rows || *k == q.col || *k + 1 == q.col + q.cols).map(|(r, k)| (regions(q.row, q.col), r, k)).collect();
        for (side, tag) in ["lnL", "lnT", "lnR", "lnB"].iter().enumerate() {
            let own = q.pr.and_then(|p| p.kid(tag)).filter(|l| l.kids.iter().any(|k| k.name.ends_with("Fill"))).map(|l| s.line(&[l], None));
            for (regs, r, k) in &reg {
                let at_edge = match side {
                    0 => *k == q.col,
                    1 => *r == q.row,
                    2 => *k + 1 == q.col + q.cols,
                    _ => *r + 1 == q.row + q.rows,
                };
                if !at_edge {
                    continue;
                }
                let key = match side {
                    0 => (true, *r, *k),
                    1 => (false, *r, *k),
                    2 => (true, *r, *k + 1),
                    _ => (false, *r + 1, *k),
                };
                let (mine, line) = match &own {
                    Some(l) => (10, l.clone()),
                    None => match styled(s, regs, side, q) {
                        Some(l) => l,
                        None => continue,
                    },
                };
                // of two equal ones the one that can be seen stays
                let old = edges.get(&key);
                if old.is_none_or(|o| mine > o.0 || (mine == o.0 && !line.is_none())) {
                    edges.insert(key, (mine, line));
                }
            }
        }
        let a = area(q);
        for (tag, p) in [("lnTlToBr", [[a[0], a[1]], [a[2], a[3]]]), ("lnBlToTr", [[a[0], a[3]], [a[2], a[1]]])] {
            if let Some(l) = q.pr.and_then(|p| p.kid(tag)).map(|l| s.line(&[l], None)).filter(|l| !l.is_none()) {
                c.stroke(&[geom::Cmd::Move(p[0]), geom::Cmd::Line(p[1])], &l, a, 0.0);
            }
        }
    }
    let mut keys: Vec<_> = edges.iter().filter(|e| !e.1 .1.is_none()).collect();
    keys.sort_by(|a, b| a.0.cmp(b.0));
    for ((vert, r, k), (_, l)) in keys {
        let p = if *vert { [[xs[*k], ys[*r]], [xs[*k], ys[*r + 1]]] } else { [[xs[*k], ys[*r]], [xs[*k + 1], ys[*r]]] };
        c.stroke(&[geom::Cmd::Move(p[0]), geom::Cmd::Line(p[1])], l, [p[0][0], p[0][1], p[1][0], p[1][1]], 0.0);
    }
    for q in &cells {
        let a = area(q);
        let mut a = [a[0] + q.pad[0], a[1] + q.pad[1], a[2] - q.pad[2], a[3] - q.pad[3]];
        let mut m = b.text;
        if q.turn != 0.0 {
            let (w, h) = size(a);
            let (x, y) = ((a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0);
            a = [x - h / 2.0, y - w / 2.0, x + h / 2.0, y + w / 2.0];
            m = Mat::turn(q.turn).around(x, y).then(m);
        }
        c.place(m);
        let free = a[3] - a[1] - q.block.height;
        s.fonts.draw(c, &q.block, [a[0], a[1] + free * f64::from(q.anchor) / 2.0], b.turn);
    }
}

fn boxed(a: Rect) -> Vec<geom::Cmd> {
    use geom::Cmd::{Close, Line, Move};
    vec![Move([a[0], a[1]]), Line([a[2], a[1]]), Line([a[2], a[3]]), Line([a[0], a[3]]), Close]
}

/// A border from the style: the outer side of a region or its inner lines.
fn styled(s: &Show, regs: &[Region], side: usize, q: &Cell) -> Option<(usize, Line)> {
    regs.iter().rev().find_map(|(x, a)| {
        let e = x.path(&["tcStyle", "tcBdr"])?;
        let name = match side {
            0 if q.col == a[1] => "left",
            1 if q.row == a[0] => "top",
            2 if q.col + q.cols >= a[3] => "right",
            3 if q.row + q.rows >= a[2] => "bottom",
            0 | 2 => "insideV",
            _ => "insideH",
        };
        let l = e.kid(name)?;
        // the header against the first row under it: the one that says more precisely what it is
        let rank = match &*x.name {
            "wholeTbl" => 0,
            n if n.starts_with("band") => 1,
            n if n.ends_with("Col") => 2,
            n if n.ends_with("Row") => 3,
            _ => 4,
        };
        match (l.kid("ln"), l.kid("lnRef")) {
            (Some(n), _) => Some((rank, s.line(&[n], None))),
            (_, Some(r)) => Some((rank, s.line(&[], Some(r)))),
            _ => None,
        }
    })
}

fn find_style<'a>(s: &Show<'a>, id: &str) -> Option<&'a Node> {
    // PowerPoint knows its own styles by number and does not look at what the file says about them
    let known = usual().get(id.trim_matches(['{', '}']).to_ascii_uppercase().as_str());
    known.or_else(|| s.deck.table_styles.as_ref()?.root.all("tblStyle").find(|t| t.get("styleId").is_some_and(|i| i.eq_ignore_ascii_case(id))))
}

/// Families of the ready-made styles. Of a region: its name, `bold`, `c=` the colour of the text, `f=` the fill,
/// `LTRBHV=` borders (width:colour), where A is the accent of the style.
const FAMILIES: [&str; 9] = [
    "wholeTbl c=dk1 LTRBHV=12700:lt1 f=A:tint:20000;band1H f=A:tint:40000;band1V f=A:tint:40000;lastCol bold c=lt1 f=A;firstCol bold c=lt1 f=A;lastRow bold c=lt1 T=38100:lt1 f=A;firstRow bold c=lt1 B=38100:lt1 f=A",
    "wholeTbl c=dk1 LTRBH=12700:A f=lt1;band1H f=A:tint:20000;band1V f=A:tint:20000;lastCol bold;firstCol bold;lastRow bold T=50800:A:dbl f=lt1;firstRow bold c=lt1 f=A",
    "wholeTbl c=dk1 TB=25400:dk1 f=lt1;band1H f=dk1:tint:20000;band1V f=dk1:tint:20000;lastCol bold c=lt1 f=A;firstCol bold c=lt1 f=A;lastRow bold T=50800:dk1:dbl f=lt1;firstRow bold c=lt1 B=25400:dk1 f=A",
    "wholeTbl c=dk1 LTRBHV=12700:A f=A:tint:20000;band1H f=A:tint:40000;band1V f=A:tint:40000;lastCol bold;firstCol bold;lastRow bold T=25400:A f=A:tint:20000;firstRow bold f=A:tint:20000",
    "wholeTbl c=tx1 TB=12700:A;band1H f=A:alpha:20000;band1V f=A:alpha:20000;lastCol bold;firstCol bold;lastRow bold T=12700:A;firstRow bold B=12700:A",
    "wholeTbl c=tx1 LTRB=9525:A;band1H TB=9525:A;band1V LR=9525:A;band2V LR=9525:A;lastCol bold;firstCol bold;lastRow bold T=50800:A:dbl;firstRow bold c=bg1 f=A",
    "wholeTbl c=tx1 LTRBHV=12700:A;band1H f=A:alpha:20000;band1V f=A:alpha:20000;lastCol bold;firstCol bold;lastRow bold T=50800:A:dbl;firstRow bold B=25400:A",
    "wholeTbl c=dk1 f=A:tint:20000;band1H f=A:tint:40000;band1V f=A:tint:40000;lastCol bold;firstCol bold;lastRow bold T=50800:dk1:dbl f=A:tint:20000;firstRow bold c=lt1 f=A",
    "wholeTbl c=tx1 LTRBHV=12700:tx1",
];

/// Medium 2, 1, 3, 4, light 1, 2, 3, dark 2, the plain grid: without an accent, then accents 1…6.
const IDS: [&[&str]; 9] = [
    &["073A0DAA-6AF3-43AB-8588-CEC1D06C72B9", "5C22544A-7EE6-4342-B048-85BDC9FD1C3A", "21E4AEA4-8DFA-4A89-87EB-49C32662AFE0", "F5AB1C69-6EDB-4FF4-983F-18BD219EF322", "00A15C55-8517-42AA-B614-E9B94910E393", "7DF18680-E054-41AD-8BC1-D1AEF772440D", "93296810-A885-4BE3-A3E7-6D5BEEA58F35"],
    &["793D81CF-94F2-401A-BA57-92F5A7B2D0C5", "B301B821-A1FF-4177-AEE7-76D212191A09", "9DCAF9ED-07DC-4A11-8D7F-57B35C25682E", "1FECB4D8-DB02-4DC6-A0A2-4F2EBAE1DC90", "1E171933-4619-4E11-9A3F-F7608DF75F80", "FABFCF23-3B69-468F-B69F-88F6DE6A72F2", "10A1B5D5-9B99-4C35-A422-299274C87663"],
    &["8EC20E35-A176-4012-BC5E-935CFFF8708E", "6E25E649-3F16-4E02-A733-19D2CDBF48F0", "85BE263C-DBD7-4A20-BB59-AAB30ACAA65A", "EB344D84-9AFB-497E-A393-DC336BA19D2E", "EB9631B5-78F2-41C9-869B-9F39066F8104", "74C1A8A3-306A-4EB7-A6B1-4F7E0EB9C5D6", "2A488322-F2BA-4B5B-9748-0D474271808F"],
    &["D7AC3CCA-C797-4891-BE02-D94E43425B78", "69CF1AB2-1976-4502-BF36-3FF5EA218861", "8A107856-5554-42FB-B03E-39F5DBC370BA", "0505E3EF-67EA-436B-97B2-0124C06EBD24", "C4B1156A-380E-4F78-BDF5-A606A8083BF9", "22838BEF-8BB2-4498-84A7-C5851F593DF1", "16D9F66E-5EB9-4882-86FB-DCBF35E3C3E4"],
    &["", "3B4B98B0-60AC-42C2-AFA5-B58CD77FA1E5", "0E3FDE45-AF77-4B5C-9715-49D594BDF05E", "C083E6E3-FA7D-4D7B-A595-EF9225AFEA82", "D27102A9-8310-4765-A935-A1911B00CA55", "5FD0F851-EC5A-4D38-B0AD-8093EC10F338", "68D230F3-CF80-4859-8CE7-A43EE81993B5"],
    &["7E9639D4-E3E2-4D34-9284-5A2195B3D0D7", "69012ECD-51FC-41F1-AA8D-1B2483CD663E", "72833802-FEF1-4C79-8D5D-14CF1EAF98D9", "F2DE63D5-997A-4646-A377-4702673A728D", "17292A2E-F333-43FB-9621-5CBBE7FDCDCB", "5A111915-BE36-4E01-A7E5-04B1672EAD32", "912C8C85-51F0-491E-9774-3900AFEF0FD7"],
    &["616DA210-FB5B-4158-B5E0-FEB733F419BA", "BC89EF96-8CEA-46FF-86C4-4CE0E7609802", "5DA37D80-6434-44D0-A028-1B22A696006F", "8799B23B-EC83-4686-B30A-512413B5E67A", "ED083AE6-46FA-4A59-8FB0-9F97EB10719F", "BDBED569-4797-4DF1-A0F4-6AAB3CD982D8", "E8B1032C-EA38-4F05-BA0D-38AFFFC7BED3"],
    &["5202B0CA-FC54-4496-8BCA-5EF66A818D29", "0660B408-B3CF-4A94-85FC-2B1E0A45F4A2", "", "91EBBBCC-DAD2-459C-BE2E-F6DE35CF9A28", "", "46F890A9-2807-4EBB-B81D-B2AA78EC7F39"],
    &["5940675A-B579-460E-94D1-54222C63F5DA"],
];

fn usual() -> &'static HashMap<&'static str, Node> {
    static ALL: OnceLock<HashMap<&'static str, Node>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out = HashMap::new();
        for (f, ids) in FAMILIES.iter().zip(IDS) {
            for (i, id) in ids.iter().enumerate().filter(|x| !x.1.is_empty()) {
                let accent = if i == 0 { if f.contains("c=tx1") { "tx1".to_owned() } else { "dk1".to_owned() } } else { format!("accent{i}") };
                if let Some(n) = Node::parse(family(f, &accent).as_bytes()) {
                    out.insert(*id, n);
                }
            }
        }
        out
    })
}

fn family(f: &str, accent: &str) -> String {
    let color = |c: &str| {
        let mut p = c.split(':');
        let name = p.next().filter(|n| *n != "A").unwrap_or(accent);
        match (p.next(), p.next()) {
            (Some(m), Some(v)) => format!("<schemeClr val='{name}'><{m} val='{v}'/></schemeClr>"),
            _ => format!("<schemeClr val='{name}'/>"),
        }
    };
    let mut out = String::from("<tblStyle>");
    for r in f.split(';') {
        let mut it = r.split(' ');
        let name = it.next().unwrap_or("");
        let (mut text, mut bold, mut edges, mut fill) = (String::new(), "", String::new(), String::new());
        for t in it {
            match t.split_once('=') {
                None => bold = " b='on'",
                Some(("c", c)) => text = color(c),
                Some(("f", c)) => fill = format!("<fill><solidFill>{}</solidFill></fill>", color(c)),
                Some((sides, l)) => {
                    let p: Vec<&str> = l.split(':').collect();
                    let cmpd = if p.len() > 2 { " cmpd='dbl'" } else { "" };
                    for s in sides.chars() {
                        let s = match s {
                            'L' => "left",
                            'T' => "top",
                            'R' => "right",
                            'B' => "bottom",
                            'H' => "insideH",
                            _ => "insideV",
                        };
                        edges += &format!("<{s}><ln w='{}'{cmpd}><solidFill>{}</solidFill></ln></{s}>", p[0], color(p[1]));
                    }
                }
            }
        }
        out += &format!("<{name}><tcTxStyle{bold}>{text}</tcTxStyle><tcStyle><tcBdr>{edges}</tcBdr>{fill}</tcStyle></{name}>");
    }
    out + "</tblStyle>"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usual_styles() {
        let u = usual();
        assert_eq!(u.len(), 53);
        let m2 = &u["5C22544A-7EE6-4342-B048-85BDC9FD1C3A"];
        assert_eq!(m2.path(&["firstRow", "tcStyle", "fill", "solidFill", "schemeClr"]).unwrap().get("val"), Some("accent1"));
        assert_eq!(m2.path(&["firstRow", "tcTxStyle"]).unwrap().get("b"), Some("on"));
    }
}
