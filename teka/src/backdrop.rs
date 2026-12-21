//! File panel background photos (custom theme, 0.49.1): one photo across both panels or
//! different ones for left and right. The photo is read in the background (WIC), scaled down
//! to 2560 px, and drawn under the list rows with a translucent layer of the theme background
//! so the text stays readable.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use eframe::egui::{self, Color32, Rect, TextureHandle};

/// Path → texture (None — the photo could not be read; retried only after the path changes).
static CACHE: Mutex<Option<HashMap<PathBuf, Option<TextureHandle>>>> = Mutex::new(None);
/// Paths being read right now.
static LOADING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The photo's texture if already read; otherwise starts reading in the background and returns None.
fn texture(ctx: &egui::Context, path: &PathBuf) -> Option<TextureHandle> {
    if let Some(t) = CACHE.lock().ok()?.get_or_insert_with(HashMap::new).get(path) {
        return t.clone();
    }
    let mut l = LOADING.lock().ok()?;
    if l.contains(path) {
        return None;
    }
    l.push(path.clone());
    let (ctx, p) = (ctx.clone(), path.clone());
    std::thread::spawn(move || {
        crate::win::com_init();
        let tex = crate::imaging::decode_file(&p, Some(2560)).ok().map(|img| {
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
            ctx.load_texture(format!("backdrop:{}", p.display()), ci, egui::TextureOptions::LINEAR)
        });
        if let Ok(mut c) = CACHE.lock() {
            c.get_or_insert_with(HashMap::new).insert(p.clone(), tex);
        }
        if let Ok(mut l) = LOADING.lock() {
            l.retain(|x| x != &p);
        }
        ctx.request_repaint();
    });
    None
}

/// The photo for panel `pi` (0 — left), if the current theme sets one.
pub fn path_for(pi: usize) -> Option<PathBuf> {
    let b = crate::theme::backdrop();
    let s = match b.mode {
        1 => &b.left,
        2 if pi == 0 => &b.left,
        2 => &b.right,
        _ => return None,
    };
    (!s.trim().is_empty()).then(|| PathBuf::from(s.trim()))
}

/// Both panels' areas from the previous frame — so one photo spans both seamlessly.
static RECTS: Mutex<[Option<Rect>; 2]> = Mutex::new([None, None]);

/// Draw panel `pi`'s photo in `rect` ("cover": cropped along the longer side) and over it the
/// theme background with opacity `1 − visibility`. One photo for both panels is fitted to their
/// combined area, and each panel shows its own part.
pub fn paint(ui: &egui::Ui, pi: usize, rect: Rect) {
    let Some(p) = path_for(pi) else { return };
    let mut area = rect;
    if let Ok(mut r) = RECTS.lock() {
        if pi < 2 {
            r[pi] = Some(rect);
        }
        if crate::theme::backdrop().mode == 1 {
            if let (Some(a), Some(b)) = (r[0], r[1]) {
                area = a.union(b);
            }
        }
    }
    let Some(t) = texture(ui.ctx(), &p) else { return };
    let [w, h] = t.size();
    let (iw, ih) = (w as f32, h as f32);
    let k = (area.width() / iw).max(area.height() / ih);
    let (sw, sh) = (area.width() / (iw * k), area.height() / (ih * k));
    // centred horizontally, vertically a little above the centre (faces in photos are usually higher)
    let (u0, v0) = ((1.0 - sw) / 2.0, (1.0 - sh) * 0.35);
    // the part of the photo that falls on this panel
    let fx = |x: f32| u0 + sw * (x - area.left()) / area.width();
    let fy = |y: f32| v0 + sh * (y - area.top()) / area.height();
    let uv = Rect::from_min_max(egui::pos2(fx(rect.left()), fy(rect.top())), egui::pos2(fx(rect.right()), fy(rect.bottom())));
    let painter = ui.painter_at(rect);
    painter.image(t.id(), rect, uv, Color32::WHITE);
    let vis = crate::theme::backdrop().visible.clamp(0.05, 1.0);
    let bg = crate::theme::pal().list_bg;
    painter.rect_filled(rect, 0.0, bg.gamma_multiply(1.0 - vis));
}
