//! Вигляд сторінок налаштувань (0.45): картки розділів, прапорці з кольором акценту, підписи
//! й перелік параметрів для пошуку.
//!
//! Сторінка пише параметри поспіль, а `head` починає нову картку: тло попередньої малюється, коли
//! відома її висота. Кожен `head`, `check` і `radio` записує свій підпис — так пошук знає, на якій
//! сторінці який параметр, і окремого списку, що міг би застаріти, немає (`record`).

use std::cell::RefCell;

use eframe::egui::{self, layers::ShapeIdx, Color32, CornerRadius, Response, RichText, Stroke, StrokeKind, Ui};

/// Поле картки й відстань між картками.
pub const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
/// Ширше рядки важко читати.
pub const MAX_WIDTH: f32 = 820.0;

#[derive(Default)]
struct State {
    /// Відкрита картка: місце для тла, верхній край і де починається вміст.
    card: Option<(ShapeIdx, f32, f32)>,
    title: String,
    /// Текст пошуку малими літерами — знайдене підсвічується.
    query: String,
    rec: Option<Vec<String>>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::default();
}

/// Почати сторінку: перша картка без заголовка.
pub fn begin(ui: &mut Ui, title: &str, query: &str) {
    ST.with_borrow_mut(|s| {
        s.card = None;
        s.title = title.to_string();
        s.query = query.to_string();
    });
    open(ui);
}

/// Завершити сторінку: намалювати тло останньої картки.
pub fn end(ui: &mut Ui) {
    close(ui);
}

/// Прочитати підписи параметрів, які малює `page`.
pub fn record(page: impl FnOnce()) -> Vec<String> {
    ST.with_borrow_mut(|s| s.rec = Some(Vec::new()));
    page();
    ST.with_borrow_mut(|s| s.rec.take()).unwrap_or_default()
}

/// Записати підпис; true — він підходить до пошуку.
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
        return; // порожня картка
    }
    let pl = crate::theme::pal();
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range().expand(PAD), top..=bottom + PAD);
    ui.painter().set(idx, egui::epaint::RectShape::new(rect, CornerRadius::same(8), pl.head, Stroke::new(1.0_f32, pl.line), StrokeKind::Inside));
    ui.add_space(PAD + GAP);
}

/// Заголовок розділу — нова картка. Назва, що повторює назву сторінки, не показується.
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

/// Підзаголовок усередині картки.
pub fn sub(ui: &mut Ui, text: &str) {
    let hit = seen(text);
    let pl = crate::theme::pal();
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().color(if hit { pl.accent } else { pl.text }));
}

/// Пояснення сірим.
pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(crate::theme::pal().dim));
}

/// Увімкнений прапорець чи перемикач — кольором акценту, вимкнений — з помітною рамкою.
fn marked(ui: &mut Ui, on: bool, text: &str, add: impl FnOnce(&mut Ui, RichText) -> Response) -> Response {
    let pl = crate::theme::pal();
    let hit = seen(text);
    let old = ui.visuals().widgets.clone();
    let w = &mut ui.visuals_mut().widgets;
    for v in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.noninteractive] {
        if on {
            v.bg_fill = pl.accent;
            v.bg_stroke = Stroke::new(1.0_f32, pl.accent);
            v.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        } else {
            // у чорній темі тло списків — чорне, і порожній кружечок зливався б з вікном
            v.bg_fill = if crate::theme::is_oled() { pl.bar_bg } else { pl.list_bg };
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

/// Вибір теми: кружечок зафарбований кольором самої теми (темна — темно-сірий, світла — білий,
/// як у Windows — навпіл, чорна — чорний); вибрана тема — товстий обідок кольору акценту.
pub fn theme_radio(ui: &mut Ui, cur: &mut crate::theme::ThemeKind, val: crate::theme::ThemeKind, text: &str) -> Response {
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
        ThemeKind::Dark => {
            p.circle_filled(c, rad, dark);
        }
        ThemeKind::Light => {
            p.circle_filled(c, rad, light);
        }
        ThemeKind::Oled => {
            p.circle_filled(c, rad, Color32::BLACK);
        }
        ThemeKind::System => {
            // ліва половина темна, права світла
            p.circle_filled(c, rad, dark);
            let pts: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 24.0;
                    egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
                })
                .collect();
            p.add(egui::Shape::convex_polygon(pts, light, Stroke::NONE));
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

/// Рядок списку ліворуч на всю ширину: вибраний — кольором акценту.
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

/// Кружечок кольору; вибраний — з кільцем.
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
