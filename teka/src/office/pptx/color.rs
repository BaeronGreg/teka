//! Colours: the theme, the colour map of a master and the modifiers (lighter, darker, transparent…).

use super::dom::Node;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

    pub fn hex(v: u32) -> Rgba {
        Rgba { r: ((v >> 16) & 255) as f32 / 255.0, g: ((v >> 8) & 255) as f32 / 255.0, b: (v & 255) as f32 / 255.0, a: 1.0 }
    }

    pub fn mix(self, o: Rgba, t: f32) -> Rgba {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Rgba { r: m(self.r, o.r), g: m(self.g, o.g), b: m(self.b, o.b), a: m(self.a, o.a) }
    }

    fn map(self, f: impl Fn(f32) -> f32) -> Rgba {
        Rgba { r: f(self.r).clamp(0.0, 1.0), g: f(self.g).clamp(0.0, 1.0), b: f(self.b).clamp(0.0, 1.0), a: self.a }
    }

    fn hsl(self) -> [f32; 3] {
        let (max, min) = (self.r.max(self.g).max(self.b), self.r.min(self.g).min(self.b));
        let l = (max + min) / 2.0;
        let d = max - min;
        if d < 1e-6 {
            return [0.0, 0.0, l];
        }
        let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let h = if max == self.r {
            (self.g - self.b) / d + if self.g < self.b { 6.0 } else { 0.0 }
        } else if max == self.g {
            (self.b - self.r) / d + 2.0
        } else {
            (self.r - self.g) / d + 4.0
        };
        [h / 6.0, s, l]
    }

    fn from_hsl(h: f32, s: f32, l: f32, a: f32) -> Rgba {
        let (h, s, l) = (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        let part = |t: f32| {
            let t = t.rem_euclid(1.0);
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        Rgba { r: part(h + 1.0 / 3.0), g: part(h), b: part(h - 1.0 / 3.0), a }
    }
}

pub fn to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn from_lin(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The twelve colours of a theme in their usual order.
const SLOTS: [&str; 12] = ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"];

#[derive(Clone, Debug, Default)]
pub struct FontSet {
    pub latin: String,
    pub ea: String,
    pub cs: String,
}

#[derive(Debug)]
pub struct Theme {
    pub colors: [Rgba; 12],
    pub major: FontSet,
    pub minor: FontSet,
    /// `fmtScheme`: the lists of fills, lines and effects that shapes point to by number.
    pub fmt: Option<Node>,
}

impl Default for Theme {
    fn default() -> Self {
        let c = [0x000000, 0xFFFFFF, 0x44546A, 0xE7E6E6, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47, 0x0563C1, 0x954F72];
        let f = |s: &str| FontSet { latin: s.into(), ..Default::default() };
        Theme { colors: c.map(Rgba::hex), major: f("Calibri Light"), minor: f("Calibri"), fmt: None }
    }
}

impl Theme {
    pub fn read(root: Option<Node>) -> Theme {
        let mut t = Theme::default();
        let Some(mut root) = root else { return t };
        let Some(el) = root.kids.iter_mut().find(|k| k.is("themeElements")) else { return t };
        if let Some(s) = el.kid("clrScheme") {
            let cx = ColorCx { theme: &Theme::default(), map: &ClrMap::default(), ph: None };
            for (i, name) in SLOTS.iter().enumerate() {
                if let Some(c) = s.kid(name).and_then(|n| cx.of(n)) {
                    t.colors[i] = c;
                }
            }
        }
        if let Some(f) = el.kid("fontScheme") {
            let face = |n: &Node, k: &str| n.kid(k).and_then(|x| x.get("typeface")).unwrap_or("").to_owned();
            let set = |k: &str| f.kid(k).map(|n| FontSet { latin: face(n, "latin"), ea: face(n, "ea"), cs: face(n, "cs") });
            if let Some(s) = set("majorFont").filter(|s| !s.latin.is_empty()) {
                t.major = s;
            }
            if let Some(s) = set("minorFont").filter(|s| !s.latin.is_empty()) {
                t.minor = s;
            }
        }
        t.fmt = el.kids.iter_mut().find(|k| k.is("fmtScheme")).map(std::mem::take);
        t
    }

    /// An entry of the lists of the theme by the number from `fillRef`, `lnRef`, `effectRef` or `bgRef`.
    pub fn style(&self, kind: &str, idx: usize) -> Option<&Node> {
        let fmt = self.fmt.as_ref()?;
        let (list, i) = match kind {
            "fill" if idx > 1000 => ("bgFillStyleLst", idx - 1001),
            "fill" => ("fillStyleLst", idx.checked_sub(1)?),
            "ln" => ("lnStyleLst", idx.checked_sub(1)?),
            _ => ("effectStyleLst", idx.checked_sub(1)?),
        };
        fmt.kid(list)?.kids.get(i)
    }
}

/// Which colour of the theme stands for bg1, tx1, bg2, tx2, accent1…
#[derive(Clone, Debug)]
pub struct ClrMap([u8; 12]);

const MAPPED: [&str; 12] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"];

impl Default for ClrMap {
    fn default() -> Self {
        ClrMap([1, 0, 3, 2, 4, 5, 6, 7, 8, 9, 10, 11])
    }
}

impl ClrMap {
    pub fn read(n: &Node) -> ClrMap {
        let mut m = ClrMap::default();
        for (i, k) in MAPPED.iter().enumerate() {
            if let Some(j) = n.get(k).and_then(|v| SLOTS.iter().position(|s| *s == v)) {
                m.0[i] = j as u8;
            }
        }
        m
    }
}

#[derive(Clone, Copy)]
pub struct ColorCx<'a> {
    pub theme: &'a Theme,
    pub map: &'a ClrMap,
    /// What `phClr` stands for inside the styles of a theme.
    pub ph: Option<Rgba>,
}

impl<'a> ColorCx<'a> {
    pub fn with(self, ph: Option<Rgba>) -> ColorCx<'a> {
        ColorCx { ph: ph.or(self.ph), ..self }
    }

    pub fn scheme(&self, name: &str) -> Option<Rgba> {
        if name == "phClr" {
            return self.ph;
        }
        let slot = SLOTS.iter().position(|s| *s == name);
        // dk1, lt1… go past the map; the accents are in both lists
        let i = match MAPPED.iter().position(|s| *s == name) {
            Some(i) => usize::from(self.map.0[i]),
            None => slot?,
        };
        self.theme.colors.get(i).copied()
    }

    /// The colour among the children of an element (`solidFill`, `gs`, `lnRef`, `buClr`…).
    pub fn of(&self, parent: &Node) -> Option<Rgba> {
        parent.kids.iter().find_map(|k| self.color(k))
    }

    pub fn nth(&self, parent: &Node, i: usize) -> Option<Rgba> {
        parent.kids.iter().filter_map(|k| self.color(k)).nth(i)
    }

    fn color(&self, n: &Node) -> Option<Rgba> {
        let mut c = match &*n.name {
            "srgbClr" => Rgba::hex(u32::from_str_radix(n.get("val")?.trim().trim_start_matches('#'), 16).ok()?),
            "scrgbClr" => {
                let p = |k: &str| from_lin(n.pct(k).unwrap_or(0.0).clamp(0.0, 1.0) as f32);
                Rgba { r: p("r"), g: p("g"), b: p("b"), a: 1.0 }
            }
            "hslClr" => {
                let h = n.num("hue").unwrap_or(0.0) / 21_600_000.0;
                Rgba::from_hsl(h as f32, n.pct("sat").unwrap_or(0.0) as f32, n.pct("lum").unwrap_or(0.0) as f32, 1.0)
            }
            "sysClr" => match n.get("lastClr").and_then(|v| u32::from_str_radix(v, 16).ok()) {
                Some(v) => Rgba::hex(v),
                None if n.get("val").is_some_and(|v| v.contains("indow") && !v.contains("Text")) => Rgba::WHITE,
                None => Rgba::BLACK,
            },
            "schemeClr" => self.scheme(n.get("val")?)?,
            "prstClr" => Rgba::hex(preset(n.get("val")?)?),
            _ => return None,
        };
        for m in &n.kids {
            c = modify(c, m);
        }
        Some(c)
    }
}

fn modify(c: Rgba, m: &Node) -> Rgba {
    let v = m.pct("val").unwrap_or(1.0) as f32;
    let [h, s, l] = c.hsl();
    match &*m.name {
        "alpha" => Rgba { a: v.clamp(0.0, 1.0), ..c },
        "alphaMod" => Rgba { a: (c.a * v).clamp(0.0, 1.0), ..c },
        "alphaOff" => Rgba { a: (c.a + v).clamp(0.0, 1.0), ..c },
        "lumMod" => Rgba::from_hsl(h, s, l * v, c.a),
        "lumOff" => Rgba::from_hsl(h, s, l + v, c.a),
        "lum" => Rgba::from_hsl(h, s, v, c.a),
        "satMod" => Rgba::from_hsl(h, s * v, l, c.a),
        "satOff" => Rgba::from_hsl(h, s + v, l, c.a),
        "sat" => Rgba::from_hsl(h, v, l, c.a),
        // the angles are in 60000ths of a degree
        "hue" => Rgba::from_hsl(m.num("val").unwrap_or(0.0) as f32 / 21_600_000.0, s, l, c.a),
        "hueOff" => Rgba::from_hsl(h + m.num("val").unwrap_or(0.0) as f32 / 21_600_000.0, s, l, c.a),
        "hueMod" => Rgba::from_hsl(h * v, s, l, c.a),
        "tint" => c.map(|x| from_lin(to_lin(x) * v + 1.0 - v)),
        "shade" => c.map(|x| from_lin(to_lin(x) * v)),
        "inv" => c.map(|x| from_lin(1.0 - to_lin(x))),
        "comp" => Rgba::from_hsl(h + 0.5, s, l, c.a),
        "gray" => {
            let y = c.r * 0.299 + c.g * 0.587 + c.b * 0.114;
            Rgba { r: y, g: y, b: y, a: c.a }
        }
        "gamma" => c.map(from_lin),
        "invGamma" => c.map(to_lin),
        "red" => Rgba { r: from_lin(v.clamp(0.0, 1.0)), ..c },
        "green" => Rgba { g: from_lin(v.clamp(0.0, 1.0)), ..c },
        "blue" => Rgba { b: from_lin(v.clamp(0.0, 1.0)), ..c },
        "redMod" => Rgba { r: from_lin((to_lin(c.r) * v).clamp(0.0, 1.0)), ..c },
        "greenMod" => Rgba { g: from_lin((to_lin(c.g) * v).clamp(0.0, 1.0)), ..c },
        "blueMod" => Rgba { b: from_lin((to_lin(c.b) * v).clamp(0.0, 1.0)), ..c },
        _ => c,
    }
}

/// The names of HTML; “dk”, “lt” and “med” stand for “dark”, “light” and “medium”.
fn preset(name: &str) -> Option<u32> {
    let n = name.to_ascii_lowercase();
    let n = if let Some(r) = n.strip_prefix("dk") {
        format!("dark{r}")
    } else if let Some(r) = n.strip_prefix("lt") {
        format!("light{r}")
    } else if n.starts_with("med") && !n.starts_with("medium") {
        n.replacen("med", "medium", 1)
    } else {
        n
    };
    let n = n.replace("grey", "gray");
    NAMES.iter().find(|x| x.0 == n).map(|x| x.1)
}

#[rustfmt::skip]
const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF), ("antiquewhite", 0xFAEBD7), ("aqua", 0x00FFFF), ("aquamarine", 0x7FFFD4), ("azure", 0xF0FFFF), ("beige", 0xF5F5DC), ("bisque", 0xFFE4C4),
    ("black", 0x000000), ("blanchedalmond", 0xFFEBCD), ("blue", 0x0000FF), ("blueviolet", 0x8A2BE2), ("brown", 0xA52A2A), ("burlywood", 0xDEB887), ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00), ("chocolate", 0xD2691E), ("coral", 0xFF7F50), ("cornflowerblue", 0x6495ED), ("cornsilk", 0xFFF8DC), ("crimson", 0xDC143C), ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B), ("darkcyan", 0x008B8B), ("darkgoldenrod", 0xB8860B), ("darkgray", 0xA9A9A9), ("darkgreen", 0x006400), ("darkkhaki", 0xBDB76B), ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F), ("darkorange", 0xFF8C00), ("darkorchid", 0x9932CC), ("darkred", 0x8B0000), ("darksalmon", 0xE9967A), ("darkseagreen", 0x8FBC8F), ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F), ("darkturquoise", 0x00CED1), ("darkviolet", 0x9400D3), ("deeppink", 0xFF1493), ("deepskyblue", 0x00BFFF), ("dimgray", 0x696969), ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222), ("floralwhite", 0xFFFAF0), ("forestgreen", 0x228B22), ("fuchsia", 0xFF00FF), ("gainsboro", 0xDCDCDC), ("ghostwhite", 0xF8F8FF), ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520), ("gray", 0x808080), ("green", 0x008000), ("greenyellow", 0xADFF2F), ("honeydew", 0xF0FFF0), ("hotpink", 0xFF69B4), ("indianred", 0xCD5C5C), ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0), ("khaki", 0xF0E68C), ("lavender", 0xE6E6FA), ("lavenderblush", 0xFFF0F5), ("lawngreen", 0x7CFC00), ("lemonchiffon", 0xFFFACD), ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080), ("lightcyan", 0xE0FFFF), ("lightgoldenrodyellow", 0xFAFAD2), ("lightgray", 0xD3D3D3), ("lightgreen", 0x90EE90), ("lightpink", 0xFFB6C1), ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA), ("lightskyblue", 0x87CEFA), ("lightslategray", 0x778899), ("lightsteelblue", 0xB0C4DE), ("lightyellow", 0xFFFFE0), ("lime", 0x00FF00), ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6), ("magenta", 0xFF00FF), ("maroon", 0x800000), ("mediumaquamarine", 0x66CDAA), ("mediumblue", 0x0000CD), ("mediumorchid", 0xBA55D3), ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371), ("mediumslateblue", 0x7B68EE), ("mediumspringgreen", 0x00FA9A), ("mediumturquoise", 0x48D1CC), ("mediumvioletred", 0xC71585), ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA), ("mistyrose", 0xFFE4E1), ("moccasin", 0xFFE4B5), ("navajowhite", 0xFFDEAD), ("navy", 0x000080), ("oldlace", 0xFDF5E6), ("olive", 0x808000), ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500), ("orangered", 0xFF4500), ("orchid", 0xDA70D6), ("palegoldenrod", 0xEEE8AA), ("palegreen", 0x98FB98), ("paleturquoise", 0xAFEEEE), ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5), ("peachpuff", 0xFFDAB9), ("peru", 0xCD853F), ("pink", 0xFFC0CB), ("plum", 0xDDA0DD), ("powderblue", 0xB0E0E6), ("purple", 0x800080), ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F), ("royalblue", 0x4169E1), ("saddlebrown", 0x8B4513), ("salmon", 0xFA8072), ("sandybrown", 0xF4A460), ("seagreen", 0x2E8B57), ("seashell", 0xFFF5EE), ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0), ("skyblue", 0x87CEEB), ("slateblue", 0x6A5ACD), ("slategray", 0x708090), ("snow", 0xFFFAFA), ("springgreen", 0x00FF7F), ("steelblue", 0x4682B4), ("tan", 0xD2B48C),
    ("teal", 0x008080), ("thistle", 0xD8BFD8), ("tomato", 0xFF6347), ("turquoise", 0x40E0D0), ("violet", 0xEE82EE), ("wheat", 0xF5DEB3), ("white", 0xFFFFFF), ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00), ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn one(x: &str) -> [u8; 4] {
        let n = Node::parse(format!("<f>{x}</f>").as_bytes()).unwrap();
        let (t, m) = (Theme::default(), ClrMap::default());
        let c = ColorCx { theme: &t, map: &m, ph: Some(Rgba::hex(0x112233)) }.of(&n).unwrap();
        [c.r, c.g, c.b, c.a].map(|v| (v * 255.0).round() as u8)
    }

    #[test]
    fn modifiers() {
        assert_eq!(one("<a:schemeClr val='tx1'/>"), [0, 0, 0, 255]);
        assert_eq!(one("<a:schemeClr val='bg1'><a:lumMod val='50000'/></a:schemeClr>"), [128, 128, 128, 255]);
        // the numbers PowerPoint gives for “accent 1, lighter 40 %” and “darker 25 %”
        assert_eq!(one("<a:schemeClr val='accent1'><a:lumMod val='60000'/><a:lumOff val='40000'/></a:schemeClr>"), [143, 170, 220, 255]);
        assert_eq!(one("<a:schemeClr val='accent1'><a:lumMod val='75000'/></a:schemeClr>"), [47, 85, 151, 255]);
        assert_eq!(one("<a:srgbClr val='FF0000'><a:alpha val='50%'/></a:srgbClr>"), [255, 0, 0, 128]);
        assert_eq!(one("<a:schemeClr val='phClr'/>"), [17, 34, 51, 255]);
        assert_eq!(one("<a:prstClr val='dkGray'/>"), [169, 169, 169, 255]);
        assert_eq!(one("<a:prstClr val='medBlue'/>"), [0, 0, 205, 255]);
    }
}
