//! Look of the settings pages (0.45): cards of sections, checkboxes in the accent colour, labels and the list of
//! options for the search.
//!
//! A page writes its options one after another, and `head` starts a new card: the background of the previous one is
//! drawn when its height is known. Every `head`, `check` and `radio` records its label — this is how the search
//! knows which option is on which page, and there is no separate list that could go stale (`record`).

use std::cell::RefCell;

use eframe::egui::{self, layers::ShapeIdx, Color32, CornerRadius, Response, RichText, Stroke, StrokeKind, Ui};

/// Padding of a card and the distance between cards.
pub const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
/// Wider lines are hard to read.
pub const MAX_WIDTH: f32 = 820.0;

#[derive(Default)]
struct State {
    /// An open card: the place for the background, the top edge and where the content starts.
    card: Option<(ShapeIdx, f32, f32)>,
    title: String,
    /// The search text in lowercase — what is found is highlighted.
    query: String,
    rec: Option<Vec<String>>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::default();
}

/// Start a page: the first card has no title.
pub fn begin(ui: &mut Ui, title: &str, query: &str) {
    ST.with_borrow_mut(|s| {
        s.card = None;
        s.title = title.to_string();
        s.query = query.to_string();
    });
    open(ui);
}

/// Finish a page: draw the background of the last card.
pub fn end(ui: &mut Ui) {
    close(ui);
}

/// Read the labels of the options that `page` draws.
pub fn record(page: impl FnOnce()) -> Vec<String> {
    ST.with_borrow_mut(|s| s.rec = Some(Vec::new()));
    page();
    ST.with_borrow_mut(|s| s.rec.take()).unwrap_or_default()
}

/// Record a label; true — it matches the search.
fn seen(text: &str) -> bool {
    ST.with_borrow_mut(|s| {
        if let Some(r) = &mut s.rec {
            if !text.trim().is_empty() {
                r.push(text.to_string());
            }
        }
        !s.query.is_empty() && text.to_lowercase().contains(&s.query)
    })
}

fn open(ui: &mut Ui) {
    let idx = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui.add_space(PAD - ui.spacing().item_spacing.y);
    let body = ui.cursor().top();
    ST.with_borrow_mut(|s| s.card = Some((idx, top, body)));
}

fn close(ui: &mut Ui) {
    let Some((idx, top, body)) = ST.with_borrow_mut(|s| s.card.take()) else { return };
    let bottom = ui.min_rect().bottom();
    if bottom <= body {
        return; // an empty card
    }
    let pl = crate::theme::pal();
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range().expand(PAD), top..=bottom + PAD);
    ui.painter().set(idx, egui::epaint::RectShape::new(rect, CornerRadius::same(8), pl.head, Stroke::new(1.0_f32, pl.line), StrokeKind::Inside));
    ui.add_space(PAD + GAP);
}

/// Title of a section — a new card. A title that repeats the name of the page is not shown.
pub fn head(ui: &mut Ui, text: &str) {
    let (fresh, same) = ST.with_borrow(|s| (s.card.is_some_and(|c| ui.cursor().top() <= c.2 + 0.5), s.title == text));
    if !fresh {
        close(ui);
        open(ui);
    }
    let hit = seen(text);
    if !same && !text.is_empty() {
        let pl = crate::theme::pal();
        ui.label(RichText::new(text).size(15.0).strong().color(if hit { pl.accent } else { pl.text }));
        ui.add_space(2.0);
    }
}

/// A subtitle inside a card.
pub fn sub(ui: &mut Ui, text: &str) {
    let hit = seen(text);
    let pl = crate::theme::pal();
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().color(if hit { pl.accent } else { pl.text }));
}

/// An explanation in grey.
pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(crate::theme::pal().dim));
}

/// A checkbox or radio button that is on — in the accent colour, one that is off — with a visible frame.
fn marked(ui: &mut Ui, on: bool, text: &str, add: impl FnOnce(&mut Ui, RichText) -> Response) -> Response {
    let pl = crate::theme::pal();
    let hit = seen(text);
    let old = ui.visuals().widgets.clone();
    let w = &mut ui.visuals_mut().widgets;
    for v in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.noninteractive] {
        if on {
            v.bg_fill = pl.accent;
            v.bg_stroke = Stroke::new(1.0_f32, pl.accent);
            v.fg_stroke = Stroke::new(2.0_f32, crate::theme::on_accent());
        } else {
            // in the black theme the background of lists is black, and an empty circle would merge with the window
            v.bg_fill = if crate::theme::is_own() { pl.control } else { pl.list_bg };
            v.bg_stroke = Stroke::new(1.0_f32, pl.hidden);
        }
    }
    if !on {
        w.hovered.bg_stroke.color = pl.accent;
    }
    let r = add(ui, RichText::new(text).color(if hit { pl.accent } else { pl.text }));
    ui.visuals_mut().widgets = old;
    r
}

/// Choosing a theme: the circle is filled with the colour of the theme itself (dark — dark grey, light — white, as
/// in Windows — half and half, black — black); the selected theme has a thick rim in the accent colour.
pub fn theme_radio(ui: &mut Ui, cur: &mut crate::theme::ThemeKind, val: crate::theme::ThemeKind, text: &str, fill: Color32) -> Response {
    use crate::theme::ThemeKind;
    let pl = crate::theme::pal();
    let on = *cur == val;
    let hit = seen(text);
    let galley = egui::WidgetText::from(RichText::new(text).color(if hit { pl.accent } else { pl.text })).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body);
    let d = ui.spacing().icon_width + 2.0;
    let gap = ui.spacing().icon_spacing + 2.0;
    let size = egui::vec2(d + gap + galley.size().x, d.max(galley.size().y));
    let (rect, mut r) = ui.allocate_exact_size(size, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, text));
    if r.clicked() && !on {
        *cur = val;
        r.mark_changed();
    }
    let c = egui::pos2(rect.left() + d / 2.0, rect.center().y);
    let rad = d / 2.0 - 1.0;
    let dark = Color32::from_gray(40);
    let light = Color32::from_gray(245);
    let p = ui.painter();
    match val {
        ThemeKind::System => {
            // the left half is dark, the right one is light
            p.circle_filled(c, rad, dark);
            let pts: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 24.0;
                    egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
                })
                .collect();
            p.add(egui::Shape::convex_polygon(pts, light, Stroke::NONE));
        }
        _ => {
            p.circle_filled(c, rad, fill);
        }
    }
    let ring = if on {
        Stroke::new(2.5_f32, pl.accent)
    } else if r.hovered() {
        Stroke::new(1.5_f32, pl.accent)
    } else {
        Stroke::new(1.0_f32, pl.hidden)
    };
    p.circle_stroke(c, rad, ring);
    p.galley(egui::pos2(rect.left() + d + gap, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    r
}

pub fn check(ui: &mut Ui, on: &mut bool, text: impl AsRef<str>) -> Response {
    marked(ui, *on, text.as_ref(), |ui, t| ui.checkbox(on, t))
}

pub fn radio<T: PartialEq>(ui: &mut Ui, cur: &mut T, val: T, text: impl AsRef<str>) -> Response {
    marked(ui, *cur == val, text.as_ref(), |ui, t| ui.radio_value(cur, val, t))
}

/// A row of the list on the left over the whole width: the selected one — in the accent colour.
pub fn nav_row(ui: &mut Ui, icon: Option<&'static str>, text: &str, sel: bool, strong: bool, indent: f32, open: Option<bool>) -> Response {
    let pl = crate::theme::pal();
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), if strong { 30.0 } else { 26.0 }), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    if sel {
        ui.painter().rect_filled(rect, 5.0, pl.accent.gamma_multiply(0.45));
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 5.0, pl.hover);
    }
    let mut x = rect.left() + 8.0 + indent;
    if let Some(t) = icon.and_then(|i| crate::menuicons::icon_color(ui.ctx(), i, pl.accent)) {
        let ir = egui::Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), egui::Vec2::splat(16.0));
        ui.painter().image(t, ir, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        x += 25.0;
    }
    let right = if open.is_some() { rect.right() - 24.0 } else { rect.right() - 6.0 };
    let font = egui::FontId::proportional(14.0);
    let galley = egui::WidgetText::from(RichText::new(text).font(font).color(pl.text)).into_galley(ui, Some(egui::TextWrapMode::Truncate), right - x, egui::TextStyle::Body);
    ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    if let Some(o) = open {
        if let Some(t) = crate::menuicons::icon_color(ui.ctx(), if o { "chevron-down" } else { "chevron-right" }, pl.dim) {
            let ir = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), egui::Vec2::splat(13.0));
            ui.painter().image(t, ir, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
    r
}

/// A colour circle; the selected one has a ring.
pub fn swatch(ui: &mut Ui, color: Color32, name: &str, sel: bool) -> Response {
    let pl = crate::theme::pal();
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, name));
    ui.painter().circle_filled(rect.center(), 10.0, color);
    if sel || r.hovered() {
        ui.painter().circle_stroke(rect.center(), 13.5, Stroke::new(2.0_f32, if sel { pl.text } else { pl.hidden }));
    }
    r.on_hover_text(name)
}
