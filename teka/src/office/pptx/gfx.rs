//! Painting: Direct2D into a WIC bitmap in memory. No window and no graphics card are needed; the thread must have COM
//! initialised (WIC). Units are points of the slide, `Mat` brings them to pixels.

use super::color::Rgba;
use super::geom::{Cmd, Path, Shade};
use std::mem::ManuallyDrop;
use std::rc::Rc;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::{Matrix3x2, Vector2};

/// x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f64; 6]);

impl Mat {
    pub const ID: Mat = Mat([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn shift(x: f64, y: f64) -> Mat {
        Mat([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scale(x: f64, y: f64) -> Mat {
        Mat([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// Clockwise, in degrees.
    pub fn turn(deg: f64) -> Mat {
        let (s, c) = deg.to_radians().sin_cos();
        Mat([c, s, -s, c, 0.0, 0.0])
    }

    /// `self` first, then `o`.
    pub fn then(self, o: Mat) -> Mat {
        let (a, b) = (self.0, o.0);
        Mat([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }

    /// `self` around a point.
    pub fn around(self, x: f64, y: f64) -> Mat {
        Mat::shift(-x, -y).then(self).then(Mat::shift(x, y))
    }

    #[cfg(test)]
    pub fn at(self, p: [f64; 2]) -> [f64; 2] {
        let m = self.0;
        [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
    }

    pub fn mirrored(self) -> bool {
        self.0[0] * self.0[3] - self.0[1] * self.0[2] < 0.0
    }

    fn d2d(self) -> Matrix3x2 {
        let m = self.0.map(|v| v as f32);
        Matrix3x2 { m11: m[0], m12: m[1], m21: m[2], m22: m[3], m31: m[4], m32: m[5] }
    }
}

pub type Rect = [f64; 4];

pub fn size(r: Rect) -> (f64, f64) {
    (r[2] - r[0], r[3] - r[1])
}

/// Pixels as Direct2D wants them: BGRA, multiplied by alpha.
#[derive(Debug)]
pub struct Pix {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    /// The size of the picture itself in points (for tiles).
    pub pt: (f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Line,
    Circle,
    Rect,
    Oval,
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub shift: (f64, f64),
    pub scale: (f64, f64),
    pub flip: (bool, bool),
    /// 0, ½ or 1 of the box: where the first tile stands.
    pub anchor: (f64, f64),
}

#[derive(Clone, Debug)]
pub enum Fill {
    None,
    Solid(Rgba),
    Gradient { track: Track, stops: Vec<(f32, Rgba)>, angle: f64, scaled: bool, focus: [f64; 4], upright: bool },
    Pattern { name: String, fg: Rgba, bg: Rgba },
    Picture { pix: std::sync::Arc<Pix>, crop: [f64; 4], place: [f64; 4], tile: Option<Tile>, alpha: f32 },
}

impl Fill {
    pub fn is_none(&self) -> bool {
        matches!(self, Fill::None)
    }

    pub fn shaded(&self, s: Shade) -> Fill {
        let f = |c: Rgba| match s {
            Shade::Lighten => Rgba { a: c.a, ..c.mix(Rgba::WHITE, 0.4) },
            Shade::LightenLess => Rgba { a: c.a, ..c.mix(Rgba::WHITE, 0.2) },
            Shade::Darken => Rgba { a: c.a, ..c.mix(Rgba::BLACK, 0.4) },
            Shade::DarkenLess => Rgba { a: c.a, ..c.mix(Rgba::BLACK, 0.2) },
            _ => c,
        };
        let mut n = self.clone();
        match &mut n {
            Fill::Solid(c) => *c = f(*c),
            Fill::Gradient { stops, .. } => stops.iter_mut().for_each(|s| s.1 = f(s.1)),
            _ => {}
        }
        n
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    Triangle,
    Stealth,
    Diamond,
    Oval,
    Arrow,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub fill: Fill,
    pub w: f64,
    /// In widths of the line: dash, gap, dash…
    pub dash: Vec<f32>,
    /// 0 flat, 1 round, 2 square.
    pub cap: u8,
    /// 0 round, 1 bevel, 2 miter.
    pub join: u8,
    pub double: bool,
    /// The kind, the length and the width in widths of the line.
    pub head: Option<(Tip, f64, f64)>,
    pub tail: Option<(Tip, f64, f64)>,
}

impl Line {
    pub fn solid(c: Rgba, w: f64) -> Line {
        Line { fill: Fill::Solid(c), w, dash: Vec::new(), cap: 0, join: 0, double: false, head: None, tail: None }
    }

    pub fn none() -> Line {
        Line { fill: Fill::None, ..Line::solid(Rgba::BLACK, 0.75) }
    }

    pub fn is_none(&self) -> bool {
        self.fill.is_none()
    }
}

#[derive(Clone, Debug)]
pub struct Shadow {
    pub blur: f64,
    /// In points, already in the directions of the slide.
    pub shift: (f64, f64),
    pub scale: (f64, f64),
    pub anchor: (f64, f64),
    pub color: Rgba,
}

#[derive(Clone, Debug, Default)]
pub struct Effects {
    pub shadow: Option<Shadow>,
    pub inner: Option<Shadow>,
    pub glow: Option<(f64, Rgba)>,
    pub soft: Option<f64>,
    /// Opacity at the top and at the end, the visible part, the distance.
    pub mirror: Option<(f32, f32, f64, f64)>,
}

impl Effects {
    pub fn any(&self) -> bool {
        self.shadow.is_some() || self.inner.is_some() || self.glow.is_some() || self.soft.is_some() || self.mirror.is_some()
    }
}

pub struct Kit {
    pub d2d: ID2D1Factory,
    pub wic: IWICImagingFactory,
    /// Sheets in work: groups with effects inside groups with effects take a whole picture each.
    open: std::cell::Cell<usize>,
}

const MAX_SHEETS: usize = 5;

impl Kit {
    pub fn new() -> Result<Kit> {
        unsafe { Ok(Kit { d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?, wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?, open: Default::default() }) }
    }
}

pub struct Canvas {
    pub kit: Rc<Kit>,
    rt: ID2D1RenderTarget,
    bmp: IWICBitmap,
    pub w: u32,
    pub h: u32,
    /// Pixels in a point.
    pub scale: f64,
}

fn v2(p: [f64; 2]) -> Vector2 {
    let f = |v: f64| if v.is_finite() { v.clamp(-1e7, 1e7) as f32 } else { 0.0 };
    Vector2 { x: f(p[0]), y: f(p[1]) }
}

fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

const FORMAT: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

impl Canvas {
    pub fn new(kit: Rc<Kit>, w: u32, h: u32, scale: f64) -> Result<Canvas> {
        unsafe {
            let bmp = kit.wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: FORMAT, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let rt = kit.d2d.CreateWicBitmapRenderTarget(&bmp, &props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(None);
            kit.open.set(kit.open.get() + 1);
            Ok(Canvas { kit, rt, bmp, w, h, scale })
        }
    }

    /// An empty transparent sheet of the same size.
    pub fn sheet(&self) -> Result<Canvas> {
        if self.kit.open.get() > MAX_SHEETS {
            return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
        }
        Canvas::new(self.kit.clone(), self.w, self.h, self.scale)
    }

    pub fn finish(&self) -> Result<Vec<u8>> {
        unsafe {
            self.rt.EndDraw(None, None)?;
            let mut out = vec![0u8; self.w as usize * self.h as usize * 4];
            self.bmp.CopyPixels(std::ptr::null(), self.w * 4, &mut out)?;
            Ok(out)
        }
    }

    pub fn text_params(&self, p: &IDWriteRenderingParams) {
        unsafe { self.rt.SetTextRenderingParams(p) }
    }

    pub fn place(&self, m: Mat) {
        unsafe { self.rt.SetTransform(&m.then(Mat::scale(self.scale, self.scale)).d2d()) }
    }

    pub fn geometry(&self, cmds: &[Cmd]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.kit.d2d.CreatePathGeometry()?;
            let s = g.Open()?;
            s.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            let mut open = false;
            let mut start = [0.0; 2];
            for c in cmds {
                // drawing goes on from the start after a “close”
                if !open && matches!(c, Cmd::Line(_) | Cmd::Cubic(..)) {
                    s.BeginFigure(v2(start), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                match c {
                    Cmd::Move(p) => {
                        if open {
                            s.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        s.BeginFigure(v2(*p), D2D1_FIGURE_BEGIN_FILLED);
                        start = *p;
                        open = true;
                    }
                    Cmd::Line(p) => s.AddLine(v2(*p)),
                    Cmd::Cubic(a, b, c) => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(*a), point2: v2(*b), point3: v2(*c) }),
                    Cmd::Close => {
                        if open {
                            s.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                    }
                }
            }
            if open {
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            s.Close()?;
            Ok(g)
        }
    }

    pub fn solid(&self, c: Rgba) -> Option<ID2D1Brush> {
        unsafe { self.rt.CreateSolidColorBrush(&color(c), None).ok().map(|b| b.into()) }
    }

    fn bitmap(&self, p: &Pix) -> Option<ID2D1Bitmap> {
        if p.data.len() < p.w as usize * p.h as usize * 4 || p.w == 0 || p.h == 0 {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: FORMAT, dpiX: 96.0, dpiY: 96.0 };
        unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: p.w, height: p.h }, Some(p.data.as_ptr().cast()), p.w * 4, &props).ok() }
    }

    fn tiled(&self, p: &Pix, m: Mat, wrap: (D2D1_EXTEND_MODE, D2D1_EXTEND_MODE), smooth: bool, alpha: f32) -> Option<ID2D1Brush> {
        let b = self.bitmap(p)?;
        let mode = if smooth { D2D1_BITMAP_INTERPOLATION_MODE_LINEAR } else { D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
        let props = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: wrap.0, extendModeY: wrap.1, interpolationMode: mode };
        let common = D2D1_BRUSH_PROPERTIES { opacity: alpha, transform: m.d2d() };
        unsafe { self.rt.CreateBitmapBrush(&b, Some(&props), Some(&common)).ok()?.cast_brush() }
    }

    /// A brush for a box in the coordinates of the shape. `turn` — how far the shape is turned (for fills that do not
    /// turn with it).
    pub fn brush(&self, f: &Fill, r: Rect, turn: f64) -> Option<ID2D1Brush> {
        let (w, h) = size(r);
        match f {
            Fill::None => None,
            Fill::Solid(c) => self.solid(*c),
            Fill::Gradient { track: Track::Line, stops, angle, scaled, upright, .. } => {
                let mut a = (angle - if *upright { turn } else { 0.0 }).to_radians();
                if *scaled && w > 0.0 && h > 0.0 {
                    a = (a.sin() * w).atan2(a.cos() * h);
                }
                let (dx, dy) = (a.cos(), a.sin());
                let half = (w * dx).abs() / 2.0 + (h * dy).abs() / 2.0;
                let (cx, cy) = (r[0] + w / 2.0, r[1] + h / 2.0);
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2([cx - dx * half, cy - dy * half]), endPoint: v2([cx + dx * half, cy + dy * half]) };
                let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: color(s.1) }).collect();
                unsafe {
                    let c = self.rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
                    self.rt.CreateLinearGradientBrush(&props, None, &c).ok().map(|b| b.into())
                }
            }
            Fill::Gradient { track, stops, focus, .. } => {
                // rings around the focus: counted by pixels, Direct2D has no such brush
                let n = |v: f64| ((v * self.scale / 2.0).abs().ceil() as u32).clamp(2, 600);
                let (pw, ph) = (n(w), n(h));
                let mut data = Vec::with_capacity((pw * ph * 4) as usize);
                // sides of the focus that crossed each other: it is a point at the first of them
                let f = [focus[0], focus[1], focus[2].min(1.0 - focus[0]), focus[3].min(1.0 - focus[1])];
                let (cx, cy) = ((f[0] + 1.0 - f[2]) / 2.0, (f[1] + 1.0 - f[3]) / 2.0);
                // circles: from the focus to the circle around the box (the ellipse inside it), wherever the focus is
                let (rx, ry) = if *track == Track::Circle { (w.hypot(h) / 2.0, w.hypot(h) / 2.0) } else { (w / 2.0, h / 2.0) };
                let (fx, fy) = ((cx - 0.5) * w / rx.max(1e-6), (cy - 0.5) * h / ry.max(1e-6));
                let c0 = (fx * fx + fy * fy - 1.0).min(-1e-3);
                let core = if *track == Track::Circle { 0.0 } else { (1.0 - f[0] - f[2]).min(1.0 - f[1] - f[3]).clamp(0.0, 0.95) };
                for y in 0..ph {
                    for x in 0..pw {
                        let (u, v) = ((f64::from(x) + 0.5) / f64::from(pw), (f64::from(y) + 0.5) / f64::from(ph));
                        let t = if *track != Track::Rect {
                            let (dx, dy) = ((u - cx) * w / rx.max(1e-6), (v - cy) * h / ry.max(1e-6));
                            let (a, b) = (dx * dx + dy * dy, fx * dx + fy * dy);
                            // 1/k, where focus + k·d lies on the unit circle
                            let t = if a < 1e-12 { 0.0 } else { a / (-b + (b * b - a * c0).sqrt()) };
                            (t - core) / (1.0 - core)
                        } else {
                            let side = |v: f64, lo: f64, hi: f64| {
                                if v < lo {
                                    (lo - v) / lo
                                } else if v > 1.0 - hi {
                                    (v - 1.0 + hi) / hi
                                } else {
                                    0.0
                                }
                            };
                            side(u, f[0], f[2]).max(side(v, f[1], f[3]))
                        };
                        data.extend(premul(ramp(stops, t as f32)));
                    }
                }
                let m = Mat::scale(w / f64::from(pw), h / f64::from(ph)).then(Mat::shift(r[0], r[1]));
                self.tiled(&Pix { w: pw, h: ph, data, pt: (0.0, 0.0) }, m, (D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_CLAMP), true, 1.0)
            }
            Fill::Pattern { name, fg, bg } => {
                let bits = pattern(name);
                let mut data = Vec::with_capacity(256);
                for y in 0..8 {
                    for x in 0..8 {
                        data.extend(premul(if bits[y] >> (7 - x) & 1 == 1 { *fg } else { *bg }));
                    }
                }
                // a dot is a pixel of 96 dpi, but never less than a real pixel
                let k = 0.75f64.max(1.0 / self.scale);
                let wrap = (D2D1_EXTEND_MODE_WRAP, D2D1_EXTEND_MODE_WRAP);
                self.tiled(&Pix { w: 8, h: 8, data, pt: (0.0, 0.0) }, Mat::scale(k, k).then(Mat::shift(r[0], r[1])), wrap, false, 1.0)
            }
            Fill::Picture { pix, crop, place, tile, alpha, .. } => {
                let (pw, ph) = (f64::from(pix.w), f64::from(pix.h));
                if let Some(t) = tile {
                    let (tw, th) = (pix.pt.0 * t.scale.0, pix.pt.1 * t.scale.1);
                    if tw.abs() < 0.01 || th.abs() < 0.01 {
                        return None;
                    }
                    let x = r[0] + (w - tw) * t.anchor.0 + t.shift.0;
                    let y = r[1] + (h - th) * t.anchor.1 + t.shift.1;
                    let mode = |f: bool| if f { D2D1_EXTEND_MODE_MIRROR } else { D2D1_EXTEND_MODE_WRAP };
                    return self.tiled(pix, Mat::scale(tw / pw, th / ph).then(Mat::shift(x, y)), (mode(t.flip.0), mode(t.flip.1)), true, *alpha);
                }
                let d = picture_box(r, *crop, *place)?;
                let (dw, dh) = size(d);
                let wrap = (D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_CLAMP);
                self.tiled(pix, Mat::scale(dw / pw, dh / ph).then(Mat::shift(d[0], d[1])), wrap, true, *alpha)
            }
        }
    }

    /// Fills an outline; `r` is the box the gradient or the picture spreads over.
    pub fn fill(&self, cmds: &[Cmd], f: &Fill, r: Rect, turn: f64) {
        let Ok(g) = self.geometry(cmds) else { return };
        if let Fill::Picture { pix, crop, place, tile: None, alpha, .. } = f {
            let Some(d) = picture_box(r, *crop, *place) else { return };
            // the picture does not reach the edges: beyond it there is nothing (a brush would smear the last pixels)
            if d[0] > r[0] + 0.01 || d[1] > r[1] + 0.01 || d[2] < r[2] - 0.01 || d[3] < r[3] - 0.01 {
                if let Some(b) = self.bitmap(pix) {
                    self.clipped(&g, || unsafe {
                        self.rt.DrawBitmap(&b, Some(&frect(d)), *alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                    });
                }
                return;
            }
        }
        if let Some(b) = self.brush(f, r, turn) {
            unsafe { self.rt.FillGeometry(&g, &b, None) }
        }
    }

    pub fn clipped(&self, g: &ID2D1PathGeometry, work: impl FnOnce()) {
        unsafe {
            let Ok(layer) = self.rt.CreateLayer(None) else { return };
            let mut p = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F { left: -1e7, top: -1e7, right: 1e7, bottom: 1e7 },
                geometricMask: ManuallyDrop::new(Some(g.clone().into())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&p, &layer);
            work();
            self.rt.PopLayer();
            ManuallyDrop::drop(&mut p.geometricMask);
        }
    }

    pub fn fill_rect(&self, r: Rect, c: Rgba) {
        if let Some(b) = self.solid(c) {
            unsafe { self.rt.FillRectangle(&frect(r), &b) }
        }
    }

    pub fn stroke(&self, cmds: &[Cmd], l: &Line, r: Rect, turn: f64) {
        let Some(b) = self.brush(&l.fill, r, turn) else { return };
        // hair lines are never thinner than a pixel
        let w = l.w.max(1.0 / self.scale);
        let mut cmds = std::borrow::Cow::Borrowed(cmds);
        let mut tips = Vec::new();
        if l.head.is_some() || l.tail.is_some() {
            tips = arrows(cmds.to_mut(), l, w);
        }
        let Ok(g) = self.geometry(&cmds) else { return };
        let cap = [D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_SQUARE][usize::from(l.cap.min(2))];
        let join = [D2D1_LINE_JOIN_ROUND, D2D1_LINE_JOIN_BEVEL, D2D1_LINE_JOIN_MITER][usize::from(l.join.min(2))];
        let mut p = D2D1_STROKE_STYLE_PROPERTIES { startCap: cap, endCap: cap, dashCap: cap, lineJoin: join, miterLimit: 8.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0 };
        let mut dash = None;
        if !l.dash.is_empty() {
            p.dashStyle = D2D1_DASH_STYLE_CUSTOM;
            dash = Some(&l.dash[..]);
        }
        unsafe {
            let style = self.kit.d2d.CreateStrokeStyle(&p, dash).ok();
            if l.double && w * self.scale > 2.5 {
                self.double(&g, &b, w, style.as_ref());
            } else {
                self.rt.DrawGeometry(&g, &b, w as f32, style.as_ref());
            }
            let round = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 8.0, ..Default::default() };
            let round = self.kit.d2d.CreateStrokeStyle(&round, None).ok();
            for (t, open) in tips {
                let Ok(g) = self.geometry(&t) else { continue };
                if open {
                    self.rt.DrawGeometry(&g, &b, w as f32, round.as_ref());
                } else {
                    self.rt.FillGeometry(&g, &b, None);
                }
            }
        }
    }

    /// Two thin lines: the outline of the wide stroke without its middle third.
    unsafe fn double(&self, g: &ID2D1PathGeometry, b: &ID2D1Brush, w: f64, style: Option<&ID2D1StrokeStyle>) {
        let wide = |w: f64| -> Result<ID2D1PathGeometry> {
            let p = self.kit.d2d.CreatePathGeometry()?;
            let s = p.Open()?;
            g.Widen(w as f32, style, None, 0.05, &s)?;
            s.Close()?;
            Ok(p)
        };
        let ring = || -> Result<ID2D1PathGeometry> {
            let (a, c) = (wide(w)?, wide(w / 3.0)?);
            let p = self.kit.d2d.CreatePathGeometry()?;
            let s = p.Open()?;
            a.CombineWithGeometry(&c, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, &s)?;
            s.Close()?;
            Ok(p)
        };
        match ring() {
            Ok(p) => self.rt.FillGeometry(&p, b, None),
            Err(_) => self.rt.DrawGeometry(g, b, w as f32, style),
        }
    }

    /// Letters. `x`, `y` — the start of the base line.
    pub fn glyphs(&self, face: &IDWriteFontFace, em: f32, ids: &[u16], adv: &[f32], off: &[DWRITE_GLYPH_OFFSET], rtl: bool, x: f64, y: f64, b: &ID2D1Brush) {
        if ids.is_empty() || adv.len() != ids.len() {
            return;
        }
        unsafe {
            let mut run = DWRITE_GLYPH_RUN {
                fontFace: ManuallyDrop::new(Some(face.clone())),
                fontEmSize: em,
                glyphCount: ids.len() as u32,
                glyphIndices: ids.as_ptr(),
                glyphAdvances: adv.as_ptr(),
                glyphOffsets: if off.len() == ids.len() { off.as_ptr() } else { std::ptr::null() },
                isSideways: false.into(),
                bidiLevel: u32::from(rtl),
            };
            self.rt.DrawGlyphRun(v2([x, y]), &run, b, DWRITE_MEASURING_MODE_NATURAL);
            ManuallyDrop::drop(&mut run.fontFace);
        }
    }

    /// The outline of letters (text with a border).
    pub fn glyph_lines(&self, face: &IDWriteFontFace, em: f32, ids: &[u16], adv: &[f32], rtl: bool, at: [f64; 2], b: &ID2D1Brush, w: f64) {
        if ids.is_empty() || adv.len() != ids.len() {
            return;
        }
        unsafe {
            let draw = || -> Result<()> {
                let p = self.kit.d2d.CreatePathGeometry()?;
                let s = p.Open()?;
                face.GetGlyphRunOutline(em, ids.as_ptr(), Some(adv.as_ptr()), None, ids.len() as u32, false, rtl, &s)?;
                s.Close()?;
                let t = self.kit.d2d.CreateTransformedGeometry(&p, &Mat::shift(at[0], at[1]).d2d())?;
                self.rt.DrawGeometry(&t, b, w as f32, None);
                Ok(())
            };
            let _ = draw();
        }
    }

    pub fn rect_brush(&self, r: Rect, b: &ID2D1Brush) {
        unsafe { self.rt.FillRectangle(&frect(r), b) }
    }

    /// Puts a finished sheet over this one, with what grows out of it: shadows, a glow, soft edges, a reflection.
    pub fn lay(&self, sheet: &Canvas, e: &Effects) -> Result<()> {
        let mut top = Layer::cut(sheet.finish()?, self.w, self.h);
        let Some(top) = top.as_mut() else { return Ok(()) };
        let k = self.scale;
        if let Some(r) = e.soft {
            top.soften(r * k);
        }
        if let Some(s) = &e.shadow {
            self.put(&top.shadow(s, k));
        }
        if let Some((rad, c)) = e.glow {
            self.put(&top.glow(rad * k, c));
        }
        if let Some(s) = &e.inner {
            top.inner(s, k);
        }
        if let Some((a, b, part, dist)) = e.mirror {
            self.put(&top.mirror(a, b, part, dist * k));
        }
        self.put(top);
        Ok(())
    }

    fn put(&self, l: &Layer) {
        let p = Pix { w: l.w as u32, h: l.h as u32, data: Vec::new(), pt: (0.0, 0.0) };
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: FORMAT, dpiX: 96.0, dpiY: 96.0 };
        unsafe {
            let Ok(b) = self.rt.CreateBitmap(D2D_SIZE_U { width: p.w, height: p.h }, Some(l.px.as_ptr().cast()), p.w * 4, &props) else { return };
            self.rt.SetTransform(&Matrix3x2::identity());
            let r = [l.x as f64, l.y as f64, (l.x + l.w as i64) as f64, (l.y + l.h as i64) as f64];
            self.rt.DrawBitmap(&b, Some(&frect(r)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.kit.open.set(self.kit.open.get().saturating_sub(1));
    }
}

trait CastBrush {
    fn cast_brush(self) -> Option<ID2D1Brush>;
}

impl CastBrush for ID2D1BitmapBrush {
    fn cast_brush(self) -> Option<ID2D1Brush> {
        Some(self.into())
    }
}

pub fn frect(r: Rect) -> D2D_RECT_F {
    let (a, b) = (v2([r[0], r[1]]), v2([r[2], r[3]]));
    D2D_RECT_F { left: a.x, top: a.y, right: b.x, bottom: b.y }
}

/// Where the whole picture lies, when its cropped part has to fill the box.
pub fn picture_box(r: Rect, crop: [f64; 4], place: [f64; 4]) -> Option<Rect> {
    let (w, h) = size(r);
    let d = [r[0] + w * place[0], r[1] + h * place[1], r[2] - w * place[2], r[3] - h * place[3]];
    let (cw, ch) = (1.0 - crop[0] - crop[2], 1.0 - crop[1] - crop[3]);
    let (dw, dh) = size(d);
    if cw <= 1e-4 || ch <= 1e-4 || dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let (fw, fh) = (dw / cw, dh / ch);
    let (x, y) = (d[0] - fw * crop[0], d[1] - fh * crop[1]);
    Some([x, y, x + fw, y + fh])
}

/// Two colours from edge to edge go one into another along a curve and by the amount of light, three and more — evenly
/// (measured on PowerPoint 16).
pub fn ease(stops: &mut Vec<(f32, Rgba)>) {
    const LEFT: [f32; 11] = [1.0, 0.965, 0.896, 0.791, 0.651, 0.495, 0.333, 0.198, 0.0953, 0.038, 0.0];
    let [(0.0, a), (1.0, b)] = stops[..] else { return };
    use super::color::{from_lin, to_lin};
    *stops = LEFT
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let m = |a: f32, b: f32| from_lin(to_lin(a) * k + to_lin(b) * (1.0 - k)).clamp(0.0, 1.0);
            (i as f32 / 10.0, Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: a.a * k + b.a * (1.0 - k) })
        })
        .collect();
}

fn premul(c: Rgba) -> [u8; 4] {
    let f = |v: f32| (v * c.a * 255.0 + 0.5) as u8;
    [f(c.b), f(c.g), f(c.r), (c.a * 255.0 + 0.5) as u8]
}

pub fn ramp(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let Some(first) = stops.first() else { return Rgba { a: 0.0, ..Rgba::BLACK } };
    let mut prev = *first;
    for s in stops {
        if t <= s.0 {
            let d = s.0 - prev.0;
            return if d <= 0.0 { s.1 } else { prev.1.mix(s.1, (t - prev.0) / d) };
        }
        prev = *s;
    }
    prev.1
}

/// Cuts the ends of an open path and gives the shapes of the tips; true — only lines.
fn arrows(cmds: &mut Vec<Cmd>, l: &Line, w: f64) -> Vec<(Vec<Cmd>, bool)> {
    let mut out = Vec::new();
    if cmds.iter().any(|c| matches!(c, Cmd::Close)) {
        return out;
    }
    // very thin lines keep tips that can be seen
    let unit = w.max(2.0);
    let end = |c: &Cmd| match c {
        Cmd::Move(p) | Cmd::Line(p) | Cmd::Cubic(_, _, p) => *p,
        Cmd::Close => [0.0; 2],
    };
    let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-3;
    for tail in [true, false] {
        let Some(&(tip, len, wide)) = (if tail { l.tail.as_ref() } else { l.head.as_ref() }) else { continue };
        let n = cmds.len();
        if n < 2 {
            break;
        }
        // the point the line comes from
        let (at, from) = if tail {
            let at = end(&cmds[n - 1]);
            let prev = end(&cmds[n - 2]);
            let from = match cmds[n - 1] {
                Cmd::Cubic(a, b, _) => [b, a, prev].into_iter().find(|p| far(*p, at)).unwrap_or(prev),
                _ => prev,
            };
            (at, from)
        } else {
            let at = end(&cmds[0]);
            let from = match cmds[1] {
                Cmd::Cubic(a, b, c) => [a, b, c].into_iter().find(|p| far(*p, at)).unwrap_or(c),
                ref c => end(c),
            };
            (at, from)
        };
        let d = (at[0] - from[0]).hypot(at[1] - from[1]);
        if d < 1e-6 {
            continue;
        }
        let u = [(at[0] - from[0]) / d, (at[1] - from[1]) / d];
        let (len, half) = (len * unit, wide * unit / 2.0);
        let on = |back: f64, side: f64| [at[0] - u[0] * back - u[1] * side, at[1] - u[1] * back + u[0] * side];
        let poly = |p: &[[f64; 2]]| {
            let mut c: Vec<Cmd> = p.iter().enumerate().map(|(i, q)| if i == 0 { Cmd::Move(*q) } else { Cmd::Line(*q) }).collect();
            c.push(Cmd::Close);
            c
        };
        let mut cut = len * 0.5;
        match tip {
            Tip::Triangle => out.push((poly(&[on(0.0, 0.0), on(len, half), on(len, -half)]), false)),
            Tip::Stealth => out.push((poly(&[on(0.0, 0.0), on(len, half), on(len * 0.6, 0.0), on(len, -half)]), false)),
            Tip::Diamond => {
                out.push((poly(&[on(-len / 2.0, 0.0), on(0.0, half), on(len / 2.0, 0.0), on(0.0, -half)]), false));
                cut = 0.0;
            }
            Tip::Oval => {
                let k = 0.5523;
                let a = len / 2.0;
                out.push((
                    vec![
                        Cmd::Move(on(a, 0.0)),
                        Cmd::Cubic(on(a, half * k), on(a * k, half), on(0.0, half)),
                        Cmd::Cubic(on(-a * k, half), on(-a, half * k), on(-a, 0.0)),
                        Cmd::Cubic(on(-a, -half * k), on(-a * k, -half), on(0.0, -half)),
                        Cmd::Cubic(on(a * k, -half), on(a, -half * k), on(a, 0.0)),
                        Cmd::Close,
                    ],
                    false,
                ));
                cut = 0.0;
            }
            Tip::Arrow => {
                // the outer edge of the tip ends where the line does
                let e = w * 0.7;
                out.push((vec![Cmd::Move(on(len, half - w / 2.0)), Cmd::Line(on(e, 0.0)), Cmd::Line(on(len, w / 2.0 - half))], true));
                cut = w;
            }
        }
        let p = on(cut.min(d * 0.9), 0.0);
        if tail {
            match cmds.last_mut() {
                Some(Cmd::Line(q) | Cmd::Cubic(_, _, q)) => *q = p,
                _ => {}
            }
        } else if let Some(Cmd::Move(q)) = cmds.first_mut() {
            *q = p;
        }
    }
    out
}

/// The radius in the files against the width of the blur here.
const BLUR: f64 = 0.33;

/// A part of the picture that is not empty, for effects counted by pixels.
struct Layer {
    x: i64,
    y: i64,
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Layer {
    fn cut(all: Vec<u8>, w: u32, h: u32) -> Option<Layer> {
        let (w, h) = (w as usize, h as usize);
        let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
        for (y, row) in all.chunks_exact(w * 4).enumerate() {
            let mut some = false;
            if let Some(a) = row.chunks_exact(4).position(|p| p[3] != 0) {
                x0 = x0.min(a);
                some = true;
            }
            if some {
                let b = row.chunks_exact(4).rposition(|p| p[3] != 0).unwrap_or(0);
                x1 = x1.max(b + 1);
                y0 = y0.min(y);
                y1 = y + 1;
            }
        }
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
        for y in y0..y1 {
            px.extend_from_slice(&all[(y * w + x0) * 4..(y * w + x1) * 4]);
        }
        Some(Layer { x: x0 as i64, y: y0 as i64, w: x1 - x0, h: y1 - y0, px })
    }

    /// The opacity with `pad` empty pixels around, spread by `grow` and blurred.
    fn alpha(&self, pad: usize) -> (Vec<u8>, usize, usize) {
        let (w, h) = (self.w + 2 * pad, self.h + 2 * pad);
        let mut a = vec![0u8; w * h];
        for y in 0..self.h {
            for x in 0..self.w {
                a[(y + pad) * w + x + pad] = self.px[(y * self.w + x) * 4 + 3];
            }
        }
        (a, w, h)
    }

    fn tint(a: Vec<u8>, x: i64, y: i64, w: usize, h: usize, c: Rgba) -> Layer {
        let k = [c.b, c.g, c.r, 1.0].map(|v| v * c.a);
        let mut px = Vec::with_capacity(a.len() * 4);
        for v in a {
            let v = f32::from(v);
            px.extend(k.map(|k| (k * v + 0.5) as u8));
        }
        Layer { x, y, w, h, px }
    }

    fn shadow(&self, s: &Shadow, k: f64) -> Layer {
        let blur = (s.blur * k).clamp(0.0, 400.0);
        let pad = blur.ceil() as usize + 2;
        let (sw, sh) = (s.scale.0.abs().clamp(0.01, 10.0), s.scale.1.abs().clamp(0.01, 10.0));
        let (w, h) = (((self.w as f64 * sw).ceil() as usize).clamp(1, 20_000) + 2 * pad, ((self.h as f64 * sh).ceil() as usize).clamp(1, 20_000) + 2 * pad);
        // a shadow many times bigger than the slide: none rather than gigabytes
        if w * h > 64 << 20 {
            return Layer { x: self.x, y: self.y, w: 1, h: 1, px: vec![0; 4] };
        }
        let mut a = vec![0u8; w * h];
        for y in pad..h - pad {
            let v = ((((y - pad) as f64 + 0.5) / sh) as usize).min(self.h - 1);
            for x in pad..w - pad {
                let u = ((((x - pad) as f64 + 0.5) / sw) as usize).min(self.w - 1);
                a[y * w + x] = self.px[(v * self.w + u) * 4 + 3];
            }
        }
        blur_alpha(&mut a, w, h, blur * BLUR);
        // a negative scale turns the shadow over the side it hangs on
        let side = |at: i64, len: usize, scale: f64, anchor: f64| {
            let edge = at as f64 + len as f64 * anchor;
            let (p, q) = (edge - len as f64 * anchor * scale, edge + len as f64 * (1.0 - anchor) * scale);
            p.min(q)
        };
        let x = side(self.x, self.w, s.scale.0, s.anchor.0) + s.shift.0 * k;
        let y = side(self.y, self.h, s.scale.1, s.anchor.1) + s.shift.1 * k;
        Layer::tint(a, x.round() as i64 - pad as i64, y.round() as i64 - pad as i64, w, h, s.color)
    }

    fn glow(&self, r: f64, c: Rgba) -> Layer {
        let r = r.clamp(0.0, 300.0);
        let pad = (r * 1.3).ceil() as usize + 2;
        let (mut a, w, h) = self.alpha(pad);
        spread(&mut a, w, h, (r * 0.4) as usize, true);
        blur_alpha(&mut a, w, h, r * 0.2);
        Layer::tint(a, self.x - pad as i64, self.y - pad as i64, w, h, c)
    }

    fn soften(&mut self, r: f64) {
        let r = r.clamp(0.0, 400.0);
        let pad = r.ceil() as usize + 2;
        let (mut a, w, h) = self.alpha(pad);
        spread(&mut a, w, h, (r * 0.75) as usize, false);
        blur_alpha(&mut a, w, h, r * 0.27);
        for y in 0..self.h {
            for x in 0..self.w {
                let m = u32::from(a[(y + pad) * w + x + pad]);
                for v in &mut self.px[(y * self.w + x) * 4..][..4] {
                    *v = (u32::from(*v) * m / 255) as u8;
                }
            }
        }
    }

    fn inner(&mut self, s: &Shadow, k: f64) {
        let blur = (s.blur * k).clamp(0.0, 400.0);
        let pad = blur.ceil() as usize + 2;
        let (mut a, w, h) = self.alpha(pad);
        a.iter_mut().for_each(|v| *v = 255 - *v);
        blur_alpha(&mut a, w, h, blur * BLUR);
        let (dx, dy) = ((s.shift.0 * k).round() as i64, (s.shift.1 * k).round() as i64);
        let c = [s.color.b, s.color.g, s.color.r];
        for y in 0..self.h {
            for x in 0..self.w {
                let (u, v) = (x as i64 + pad as i64 + dx, y as i64 + pad as i64 + dy);
                let m = if u < 0 || v < 0 || u >= w as i64 || v >= h as i64 { 255 } else { a[v as usize * w + u as usize] };
                let m = f32::from(m) / 255.0 * s.color.a;
                let p = &mut self.px[(y * self.w + x) * 4..][..4];
                let al = f32::from(p[3]);
                for i in 0..3 {
                    p[i] = (f32::from(p[i]) * (1.0 - m) + c[i] * al * m + 0.5) as u8;
                }
            }
        }
    }

    fn mirror(&self, a: f32, b: f32, part: f64, dist: f64) -> Layer {
        let h = ((self.h as f64 * part.clamp(0.0, 1.0)) as usize).clamp(1, self.h);
        let mut px = Vec::with_capacity(self.w * h * 4);
        for y in 0..h {
            let k = a + (b - a) * y as f32 / h as f32;
            let row = &self.px[(self.h - 1 - y) * self.w * 4..][..self.w * 4];
            px.extend(row.iter().map(|v| (f32::from(*v) * k) as u8));
        }
        Layer { x: self.x, y: self.y + self.h as i64 + dist as i64, w: self.w, h, px }
    }
}

/// Three passes of a box are close to a Gaussian blur.
fn blur_alpha(a: &mut [u8], w: usize, h: usize, sigma: f64) {
    let r = (sigma * 1.0).round() as usize;
    if r == 0 {
        return;
    }
    let mut line = vec![0u8; w.max(h)];
    let mut pass = |a: &mut [u8], start: usize, step: usize, n: usize| {
        for (i, v) in line[..n].iter_mut().enumerate() {
            *v = a[start + i * step];
        }
        let size = (2 * r + 1) as u32;
        let mut sum: u32 = line[..n.min(r)].iter().map(|v| u32::from(*v)).sum();
        for i in 0..n {
            if i + r < n {
                sum += u32::from(line[i + r]);
            }
            if i > r {
                sum -= u32::from(line[i - r - 1]);
            }
            a[start + i * step] = (sum / size).min(255) as u8;
        }
    };
    for _ in 0..3 {
        for y in 0..h {
            pass(a, y * w, 1, w);
        }
        for x in 0..w {
            pass(a, x, w, h);
        }
    }
}

/// The greatest (or the smallest) value within `r` pixels: the shape grows or shrinks.
fn spread(a: &mut [u8], w: usize, h: usize, r: usize, grow: bool) {
    if r == 0 {
        return;
    }
    let mut line = vec![0u8; w.max(h)];
    let mut q: std::collections::VecDeque<usize> = Default::default();
    let mut pass = |a: &mut [u8], start: usize, step: usize, n: usize| {
        for (i, v) in line[..n].iter_mut().enumerate() {
            let p = a[start + i * step];
            *v = if grow { p } else { 255 - p };
        }
        q.clear();
        for i in 0..n + r {
            if i < n {
                while q.back().is_some_and(|j| line[*j] <= line[i]) {
                    q.pop_back();
                }
                q.push_back(i);
            }
            if i >= r {
                while q.front().is_some_and(|j| j + r < i - r) {
                    q.pop_front();
                }
                let m = q.front().map_or(0, |j| line[*j]);
                a[start + (i - r) * step] = if grow { m } else { 255 - m };
            }
        }
    };
    for y in 0..h {
        pass(a, y * w, 1, w);
    }
    for x in 0..w {
        pass(a, x, w, h);
    }
}

/// 8 × 8 dots of a pattern, near to what the names mean.
fn pattern(name: &str) -> [u8; 8] {
    if let Some(p) = name.strip_prefix("pct").and_then(|p| p.parse::<u32>().ok()) {
        const ORDER: [[u32; 8]; 8] = [
            [0, 32, 8, 40, 2, 34, 10, 42],
            [48, 16, 56, 24, 50, 18, 58, 26],
            [12, 44, 4, 36, 14, 46, 6, 38],
            [60, 28, 52, 20, 62, 30, 54, 22],
            [3, 35, 11, 43, 1, 33, 9, 41],
            [51, 19, 59, 27, 49, 17, 57, 25],
            [15, 47, 7, 39, 13, 45, 5, 37],
            [63, 31, 55, 23, 61, 29, 53, 21],
        ];
        let dots = match p {
            5 => 2,
            10 => 4,
            20 => 8,
            25 => 16,
            30 => 20,
            60 => 44,
            70 => 48,
            75 => 56,
            80 => 60,
            90 => 62,
            p => p * 64 / 100,
        };
        return ORDER.map(|r| r.iter().fold(0, |b, v| b << 1 | u8::from(*v < dots)));
    }
    match name {
        "horz" => [0xFF, 0, 0, 0, 0, 0, 0, 0],
        "ltHorz" => [0xFF, 0, 0, 0, 0xFF, 0, 0, 0],
        "narHorz" => [0xFF, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0],
        "dkHorz" => [0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0],
        "vert" => [0x80; 8],
        "ltVert" => [0x88; 8],
        "narVert" => [0xAA; 8],
        "dkVert" => [0xCC; 8],
        "dashHorz" => [0xF0, 0, 0, 0, 0x0F, 0, 0, 0],
        "dashVert" => [0x80, 0x80, 0x80, 0x80, 0x08, 0x08, 0x08, 0x08],
        "upDiag" => [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80],
        "dnDiag" => [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01],
        "ltUpDiag" => [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88],
        "ltDnDiag" => [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11],
        "dkUpDiag" => [0x33, 0x66, 0xCC, 0x99, 0x33, 0x66, 0xCC, 0x99],
        "dkDnDiag" => [0xCC, 0x66, 0x33, 0x99, 0xCC, 0x66, 0x33, 0x99],
        "wdUpDiag" => [0xC1, 0x83, 0x07, 0x0E, 0x1C, 0x38, 0x70, 0xE0],
        "wdDnDiag" => [0xC1, 0xE0, 0x70, 0x38, 0x1C, 0x0E, 0x07, 0x83],
        "dashUpDiag" => [0, 0, 0x11, 0x22, 0x44, 0x88, 0, 0],
        "dashDnDiag" => [0, 0, 0x88, 0x44, 0x22, 0x11, 0, 0],
        "smGrid" => [0xFF, 0x88, 0x88, 0x88, 0xFF, 0x88, 0x88, 0x88],
        "cross" | "lgGrid" => [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80],
        "dotGrid" => [0xAA, 0, 0x80, 0, 0x80, 0, 0x80, 0],
        "diagCross" | "openDmnd" => [0x82, 0x44, 0x28, 0x10, 0x28, 0x44, 0x82, 0x01],
        "dotDmnd" => [0x80, 0, 0x22, 0, 0x08, 0, 0x22, 0],
        "solidDmnd" => [0x10, 0x38, 0x7C, 0xFE, 0x7C, 0x38, 0x10, 0],
        "smCheck" => [0x99, 0x66, 0x66, 0x99, 0x99, 0x66, 0x66, 0x99],
        "lgCheck" => [0xF0, 0xF0, 0xF0, 0xF0, 0x0F, 0x0F, 0x0F, 0x0F],
        "trellis" => [0xFF, 0x66, 0xFF, 0x99, 0xFF, 0x66, 0xFF, 0x99],
        "sphere" => [0x77, 0x89, 0x8F, 0x8F, 0x77, 0x98, 0xF8, 0xF8],
        "zigZag" => [0x81, 0x42, 0x24, 0x18, 0x81, 0x42, 0x24, 0x18],
        "wave" => [0, 0x18, 0xA4, 0x03, 0, 0x18, 0xA4, 0x03],
        "horzBrick" => [0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08],
        "diagBrick" => [0x01, 0x02, 0x04, 0x08, 0x18, 0x24, 0x42, 0x81],
        "weave" => [0x88, 0x54, 0x22, 0x45, 0x88, 0x14, 0x22, 0x51],
        "plaid" => [0xAA, 0x55, 0xAA, 0x55, 0xF0, 0xF0, 0xF0, 0xF0],
        "divot" => [0, 0x10, 0x08, 0x10, 0, 0x80, 0x01, 0x80],
        "shingle" => [0x03, 0x84, 0x48, 0x30, 0x0C, 0x02, 0x01, 0x01],
        "smConfetti" => [0x80, 0x08, 0x40, 0x02, 0x20, 0x01, 0x10, 0x04],
        "lgConfetti" => [0xB1, 0x30, 0x03, 0x1B, 0xD8, 0xC0, 0x0C, 0x8D],
        _ => [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
    }
}

/// All the paths of a shape: first each fill, then its line, in the order of the file.
pub fn paint(c: &Canvas, paths: &[Path], f: &Fill, l: &Line, r: Rect, turn: f64) {
    for p in paths {
        if p.fill != Shade::None && !f.is_none() {
            c.fill(&p.cmds, &if p.fill == Shade::Norm { f.clone() } else { f.shaded(p.fill) }, r, turn);
        }
        if p.stroke && !l.is_none() {
            c.stroke(&p.cmds, l, r, turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices() {
        let m = Mat::turn(90.0).around(10.0, 10.0);
        let p = m.at([20.0, 10.0]);
        assert!((p[0] - 10.0).abs() < 1e-9 && (p[1] - 20.0).abs() < 1e-9);
        assert!(Mat::scale(-1.0, 1.0).mirrored() && !m.mirrored());
    }

    #[test]
    fn crops() {
        assert_eq!(picture_box([0.0, 0.0, 10.0, 10.0], [0.5, 0.0, 0.0, 0.0], [0.0; 4]), Some([-10.0, 0.0, 10.0, 10.0]));
        assert_eq!(picture_box([0.0, 0.0, 10.0, 10.0], [0.5, 0.0, 0.5, 0.0], [0.0; 4]), None);
    }

    #[test]
    fn blurs_keep_the_middle() {
        let mut a = vec![0u8; 400];
        for y in 5..15 {
            for x in 5..15 {
                a[y * 20 + x] = 255;
            }
        }
        let mut b = a.clone();
        spread(&mut b, 20, 20, 2, true);
        assert_eq!((b[3 * 20 + 10], b[2 * 20 + 10]), (255, 0));
        spread(&mut b, 20, 20, 2, false);
        assert_eq!(a, b);
        blur_alpha(&mut a, 20, 20, 2.0);
        assert!(a[10 * 20 + 10] > 200 && a[4 * 20 + 10] > 20 && a[10 * 20 + 4] == a[4 * 20 + 10]);
    }
}
