//! Documents on paper: what Teka draws itself (Word, Excel, Markdown) is drawn once more by an egui of its own that has no window, on a
//! white sheet, and turned into pixels by the processor. `print.rs` gives those pixels to the printer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui::{self, epaint, pos2, vec2, Color32, ColorImage, Rect, Shape, TextureId, Ui, Vec2};

/// Pictures of a document are read beside; one that never comes must not hold the page for ever.
const WAIT: Duration = Duration::from_secs(20);

pub struct Sheet {
    ctx: egui::Context,
    tex: HashMap<TextureId, ColorImage>,
    fonts: u8,
    /// The page in points of egui, and how many pixels a point has.
    size: Vec2,
    ppp: f32,
    time: f64,
}

/// A page ready for the printer: RGB, three bytes a pixel.
pub struct Page {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

impl Sheet {
    /// `px` — the size of the page in pixels, `wide` — how many points of egui are across.
    pub fn new(px: (usize, usize), wide: f32) -> Sheet {
        let ctx = egui::Context::default();
        crate::app::setup_style(&ctx);
        let mut v = egui::Visuals::light();
        v.override_text_color = Some(Color32::BLACK);
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(v);
        let ppp = px.0 as f32 / wide;
        Sheet { ctx, tex: HashMap::new(), fonts: 0, size: vec2(wide, px.1 as f32 / ppp), ppp, time: 0.0 }
    }

    /// Another paper; the pictures that have been read stay.
    pub fn resize(&mut self, px: (usize, usize), wide: f32) {
        self.ppp = px.0 as f32 / wide;
        self.size = vec2(wide, px.1 as f32 / self.ppp);
    }

    pub fn size(&self) -> Vec2 {
        self.size
    }

    fn frame(&mut self, add: &mut dyn FnMut(&mut Ui) -> bool) -> (egui::FullOutput, Vec<TextureId>, bool) {
        self.time += 0.1;
        let all = Rect::from_min_size(pos2(0.0, 0.0), self.size);
        let mut input = egui::RawInput { screen_rect: Some(all), max_texture_side: Some(8192), time: Some(self.time), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.ppp);
        let mut waits = false;
        let mut out = self.ctx.run_ui(input, |ui| {
            let mut u = ui.new_child(egui::UiBuilder::new().max_rect(all));
            u.set_clip_rect(all);
            waits = add(&mut u);
        });
        // (egui wants them to be taken: what is dropped without it ends a debug build)
        for (id, all) in std::mem::take(&mut out.textures_delta.set) {
            for d in &all {
                let epaint::ImageData::Color(img) = &d.image;
                match (d.pos, self.tex.get_mut(&id)) {
                    (None, _) => drop(self.tex.insert(id, (**img).clone())),
                    (Some([x, y]), Some(to)) => {
                        let (w, tw) = (img.size[0], to.size[0]);
                        for row in 0..img.size[1] {
                            let at = (y + row) * tw + x;
                            to.pixels[at..at + w].copy_from_slice(&img.pixels[row * w..][..w]);
                        }
                    }
                    (Some(_), None) => {}
                }
            }
        }
        let free = std::mem::take(&mut out.textures_delta.free).into_iter().collect();
        (out, free, waits)
    }

    /// Draws a page; `add` says whether something is still to come. `cut` — the lower edge may move up, so that no line of the text is
    /// cut in two. Returns the page (if it is wanted) and how many points of it are used.
    pub fn page(&mut self, cut: bool, wanted: bool, add: &mut dyn FnMut(&mut Ui) -> bool) -> (Option<Page>, f32) {
        let since = Instant::now();
        let mut again = true;
        let (out, free) = loop {
            let (out, free, waits) = self.frame(add);
            let new = crate::cjk::add_missing(&self.ctx, &mut self.fonts);
            // one more frame after everything has come: only then it all stands at its place
            if (waits || new) && since.elapsed() < WAIT {
                std::thread::sleep(Duration::from_millis(if new { 0 } else { 10 }));
                again = true;
            } else if again {
                again = false;
            } else {
                break (out, free);
            }
            for id in free {
                self.tex.remove(&id);
            }
        };
        let high = if cut { edge(&out.shapes, self.size.y) } else { self.size.y };
        let page = wanted.then(|| {
            let (w, h) = ((self.size.x * self.ppp).round() as usize, (self.size.y * self.ppp).round() as usize);
            let all = self.ctx.tessellate(out.shapes, out.pixels_per_point);
            let mut rgb = raster(&all, &self.tex, (w, h), out.pixels_per_point);
            let used = ((high * self.ppp).ceil() as usize).min(h);
            rgb[used * w * 3..].fill(255);
            Page { w, h, rgb }
        });
        for id in free {
            self.tex.remove(&id);
        }
        (page, high)
    }
}

/// Where to end a page: above the first line of a text or picture that would be cut in two.
fn edge(shapes: &[epaint::ClippedShape], high: f32) -> f32 {
    let mut things: Vec<(f32, f32)> = Vec::new();
    fn go(s: &Shape, out: &mut Vec<(f32, f32)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| go(s, out)),
            Shape::Text(t) => out.extend(t.galley.rows.iter().map(|r| r.rect().translate(t.pos.to_vec2())).map(|r| (r.top(), r.bottom()))),
            Shape::Rect(r) if r.brush.is_some() => out.push((r.rect.top(), r.rect.bottom())),
            Shape::Mesh(m) if m.texture_id != TextureId::default() => {
                let r = m.calc_bounds();
                out.push((r.top(), r.bottom()));
            }
            _ => {}
        }
    }
    shapes.iter().for_each(|s| go(&s.shape, &mut things));
    let mut at = high;
    loop {
        // (a hair is nothing: lines of a table touch)
        let up = things.iter().filter(|t| t.0 < at - 0.5 && t.1 > at + 0.5).map(|t| t.0).fold(at, f32::min);
        if up >= at {
            break;
        }
        at = up;
    }
    // something higher than a page is cut where the page ends
    if at < high * 0.15 { high } else { at }
}

/// Triangles of egui into pixels on white. The colours are multiplied with their transparency already, as egui gives them.
fn raster(all: &[egui::ClippedPrimitive], tex: &HashMap<TextureId, ColorImage>, (w, h): (usize, usize), ppp: f32) -> Vec<u8> {
    let mut out = vec![255u8; w * h * 3];
    for p in all {
        let epaint::Primitive::Mesh(mesh) = &p.primitive else { continue };
        let Some(tex) = tex.get(&mesh.texture_id) else { continue };
        let side = |v: f32, max: usize| (v * ppp).round().clamp(0.0, max as f32) as i32;
        let clip = [side(p.clip_rect.min.x, w), side(p.clip_rect.min.y, h), side(p.clip_rect.max.x, w), side(p.clip_rect.max.y, h)];
        for t in mesh.indices.chunks_exact(3) {
            let Some(v) = t.iter().map(|i| mesh.vertices.get(*i as usize)).collect::<Option<Vec<_>>>() else { continue };
            triangle(&mut out, w, clip, [v[0], v[1], v[2]], tex, ppp);
        }
    }
    out
}

fn triangle(out: &mut [u8], w: usize, clip: [i32; 4], mut v: [&epaint::Vertex; 3], tex: &ColorImage, ppp: f32) {
    let at = |v: &epaint::Vertex| (v.pos.x as f64 * ppp as f64, v.pos.y as f64 * ppp as f64);
    let area = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let mut p = [at(v[0]), at(v[1]), at(v[2])];
    let mut whole = area(p[0], p[1], p[2]);
    if !whole.is_finite() || whole.abs() < 1e-9 {
        return;
    }
    if whole < 0.0 {
        v.swap(1, 2);
        p.swap(1, 2);
        whole = -whole;
    }
    let low = |f: fn(&(f64, f64)) -> f64| p.iter().map(f).fold(f64::MAX, f64::min);
    let high = |f: fn(&(f64, f64)) -> f64| p.iter().map(f).fold(f64::MIN, f64::max);
    let x0 = (low(|q| q.0) - 0.5).ceil().max(clip[0] as f64) as i32;
    let y0 = (low(|q| q.1) - 0.5).ceil().max(clip[1] as f64) as i32;
    let x1 = (high(|q| q.0) + 0.5).ceil().min(clip[2] as f64) as i32;
    let y1 = (high(|q| q.1) + 0.5).ceil().min(clip[3] as f64) as i32;
    // a pixel on the edge of two triangles belongs to one of them only, or a pale colour would lie there twice
    let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
    let owns = edges.map(|(a, b)| (a.1 == b.1 && b.0 > a.0) || b.1 < a.1);
    let plain = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let one = plain && v[0].color == v[1].color && v[1].color == v[2].color;
    let colors = v.map(|v| v.color.to_array().map(|c| c as f32));
    let first = if plain { sample(tex, v[0].uv.x, v[0].uv.y) } else { [0.0; 4] };
    for y in y0..y1 {
        let cy = y as f64 + 0.5;
        for x in x0..x1 {
            let q = (x as f64 + 0.5, cy);
            let k = edges.map(|(a, b)| area(a, b, q));
            if k.iter().zip(&owns).any(|(k, own)| *k < 0.0 || *k == 0.0 && !own) {
                continue;
            }
            let k = k.map(|k| (k / whole) as f32);
            let mix = |f: &dyn Fn(usize) -> f32| k[0] * f(0) + k[1] * f(1) + k[2] * f(2);
            let t = if plain { first } else { sample(tex, mix(&|i| v[i].uv.x), mix(&|i| v[i].uv.y)) };
            let c = if one { colors[0] } else { [0, 1, 2, 3].map(|j| mix(&|i| colors[i][j])) };
            let alpha = c[3] * t[3] / 255.0;
            if alpha <= 0.0 && c[0] + c[1] + c[2] <= 0.0 {
                continue;
            }
            let i = (y as usize * w + x as usize) * 3;
            for j in 0..3 {
                let was = out[i + j] as f32;
                out[i + j] = (c[j] * t[j] / 255.0 + was * (1.0 - alpha / 255.0) + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// The colour of a texture between its points.
fn sample(t: &ColorImage, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = t.size;
    if w == 0 || h == 0 {
        return [0.0; 4];
    }
    let place = |u: f32, n: usize| {
        let x = (u * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        (x as usize, (x as usize + 1).min(n - 1), x.fract())
    };
    let ((x0, x1, fx), (y0, y1, fy)) = (place(u, w), place(v, h));
    let at = |x: usize, y: usize| t.pixels[y * w + x].to_array().map(|c| c as f32);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    [0, 1, 2, 3].map(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line of a long text is on exactly one page and whole; the pages are white with black letters also in a dark theme.
    #[test]
    fn lines_are_not_cut() {
        let mut s = Sheet::new((600, 800), 400.0);
        let lines = 137;
        let (mut from, mut seen, mut pages) = (0.0, vec![0; lines], 0);
        loop {
            let mut tops = vec![];
            let mut end = 0.0;
            let (page, used) = s.page(true, true, &mut |ui| {
                tops.clear();
                let mut y = -from;
                for i in 0..lines {
                    let g = ui.painter().layout_no_wrap(format!("line {i} жЇ"), egui::FontId::proportional(13.0), Color32::BLACK);
                    let h = g.size().y;
                    ui.painter().galley(pos2(10.0, y), g, Color32::BLACK);
                    tops.push((y, y + h));
                    y += h + 1.0;
                }
                end = from + y;
                false
            });
            let page = page.unwrap();
            assert_eq!(page.rgb.len(), page.w * page.h * 3);
            assert!(page.rgb[..3] == [255; 3] && page.rgb.iter().any(|c| *c < 60), "black on white");
            for (i, (a, b)) in tops.iter().enumerate() {
                if *a >= -0.6 && *b <= used + 0.6 {
                    seen[i] += 1;
                } else {
                    assert!(*b <= 0.6 || *a >= used - 0.6, "line {i} is cut: {a}..{b} of {used}");
                }
            }
            pages += 1;
            from += used;
            if from + 1.0 >= end {
                break;
            }
        }
        assert!(pages > 3 && seen.iter().all(|n| *n == 1), "{pages}: {seen:?}");
    }

    #[test]
    fn half_transparent_once() {
        // two triangles of a pale rectangle: the edge between them is no darker line
        let mut s = Sheet::new((100, 100), 100.0);
        let (p, _) = s.page(false, true, &mut |ui| {
            let mut m = egui::Mesh::default();
            m.add_colored_rect(Rect::from_min_max(pos2(10.0, 10.0), pos2(90.0, 90.0)), Color32::from_black_alpha(100));
            ui.painter().add(m);
            false
        });
        let p = p.unwrap();
        for y in 12..88 {
            for x in 12..88 {
                assert_eq!(p.rgb[(y * 100 + x) * 3], 155, "{x},{y}");
            }
        }
        assert_eq!(p.rgb[5 * 100 * 3 + 15], 255);
    }
}
