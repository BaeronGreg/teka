//! Order in lists (0.46.35): a click selects an item, and two buttons under the list move it — instead of arrows
//! next to every row; or drag it by the “⠿” icon.

use eframe::egui::{self, RichText, Response, Sense, Ui};

/// The selected item of the window `scope` (settings, “Folder format”).
#[derive(Clone, Default)]
struct Picked {
    list: String,
    key: String,
    /// The pressed button: −1 — up, 1 — down.
    want: i32,
    can: (bool, bool),
    /// The frame in which the item was last shown: for a collapsed list or another page the buttons are disabled.
    pass: u64,
    /// Dragged with the mouse: (from, to).
    drag: Option<(usize, usize)>,
    /// Just moved — scroll to it.
    moved: bool,
}

fn id(scope: &'static str) -> egui::Id {
    egui::Id::unique(("reorder", scope))
}

fn load(ctx: &egui::Context, scope: &'static str) -> Picked {
    ctx.data(|d| d.get_temp(id(scope))).unwrap_or_default()
}

fn store(ctx: &egui::Context, scope: &'static str, p: Picked) {
    ctx.data_mut(|d| d.insert_temp(id(scope), p));
}

/// Select the item `key` of the list `list`.
pub fn select(ctx: &egui::Context, scope: &'static str, list: &str, key: &str) {
    store(ctx, scope, Picked { list: list.into(), key: key.into(), moved: load(ctx, scope).moved, ..Default::default() });
    ctx.request_repaint();
}

/// Name of an item that can be selected with a click; `full` — over the whole remaining width.
pub fn row(ui: &mut Ui, scope: &'static str, list: &str, key: &str, text: RichText, full: bool) -> Response {
    let pl = crate::theme::pal();
    let mut p = load(ui.ctx(), scope);
    let sel = p.list == list && p.key == key;
    let name = text.text().to_string();
    // in a table (`Grid`) the column width comes from the previous frame — do not cut by it
    let wrap = if full { egui::TextWrapMode::Truncate } else { egui::TextWrapMode::Extend };
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(wrap), (ui.available_width() - 12.0).max(40.0), egui::TextStyle::Body);
    let w = if full { ui.available_width() } else { galley.size().x + 12.0 };
    let (rect, r) = ui.allocate_exact_size(egui::vec2(w, 22.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, &name));
    if sel {
        ui.painter().rect_filled(rect, 4.0, pl.accent.gamma_multiply(0.45));
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 4.0, pl.hover);
    }
    ui.painter().galley(egui::pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    if sel && p.moved {
        r.scroll_to_me(None);
        p.moved = false;
        store(ui.ctx(), scope, p);
    }
    if r.clicked() {
        select(ui.ctx(), scope, list, key);
    }
    r
}

/// An item of a toolbar as it will look there: the icon and the name, a separator is a thin line. A click chooses it.
pub fn chip(ui: &mut Ui, scope: &'static str, list: &str, key: &str, item: &str) {
    let pl = crate::theme::pal();
    let p = load(ui.ctx(), scope);
    let sel = p.list == list && p.key == key;
    let name = crate::userbars::label(item);
    let line = item == "sep";
    let galley = egui::WidgetText::from(name.as_str()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body);
    let icon = crate::userbars::icon(item).and_then(|(n, t)| crate::menuicons::icon(ui.ctx(), n, t));
    let at = if icon.is_some() { 30.0 } else { 8.0 };
    let (rect, r) = ui.allocate_exact_size(egui::vec2(if line { 15.0 } else { at + galley.size().x + 8.0 }, 24.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, &name));
    if sel || r.hovered() {
        ui.painter().rect_filled(rect, 4.0, if sel { pl.accent.gamma_multiply(0.45) } else { pl.hover });
    }
    if line {
        ui.painter().vline(rect.center().x, rect.y_range().shrink(5.0), egui::Stroke::new(1.0_f32, pl.dim));
    } else {
        if let Some(t) = icon {
            let place = egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), egui::Vec2::splat(16.0));
            ui.painter().image(t, place, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        ui.painter().galley(egui::pos2(rect.left() + at, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    }
    if r.on_hover_text(name).clicked() {
        select(ui.ctx(), scope, list, key);
    }
}

/// The item being dragged: (list, place, key).
struct Drag(String, usize, String);

/// The “⠿” icon at the start of a row — the item is dragged by it.
pub fn grip(ui: &mut Ui, list: &str, i: usize, key: &str) {
    let id = egui::Id::unique(("reorder-grip", list, key));
    let h = ui.dnd_drag_source(id, Drag(list.into(), i, key.into()), |ui| {
        if let Some(im) = crate::menuicons::gimage(ui.ctx(), "☰", crate::theme::pal().dim, 14.0) {
            ui.add(im);
        }
    });
    h.response.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(crate::i18n::t("Перетягніть, щоб змінити порядок"));
}

/// The row `i` (the strip `y` over the whole width) as a place where an item of the same list is dropped.
pub fn target(ui: &Ui, scope: &'static str, list: &str, i: usize, y: egui::Rangef) {
    let ctx = ui.ctx();
    let Some(d) = egui::DragAndDrop::payload::<Drag>(ctx).filter(|d| d.0 == list) else { return };
    let x = ui.max_rect().x_range().intersection(ui.clip_rect().x_range());
    let y = y.expand(ui.spacing().item_spacing.y / 2.0 + 0.5);
    let Some(pos) = ctx.pointer_interact_pos() else { return };
    if !ui.clip_rect().contains(pos) || !x.contains(pos.x) || !y.contains(pos.y) {
        return;
    }
    if d.1 != i {
        let ly = if d.1 < i { y.max } else { y.min };
        ui.painter().hline(x, ly, egui::Stroke::new(2.0_f32, crate::theme::pal().accent));
    }
    if ctx.input(|i| i.pointer.any_released()) {
        egui::DragAndDrop::clear_payload(ctx);
        store(ctx, scope, Picked { list: list.into(), key: d.2.clone(), drag: (d.1 != i).then_some((d.1, i)), ..Default::default() });
        ctx.request_repaint();
    }
}

/// Move an item: take it from the place `a`, put it at the place `b`.
pub fn shift<T>(v: &mut Vec<T>, (a, b): (usize, usize)) {
    if a < v.len() && b < v.len() {
        let x = v.remove(a);
        v.insert(b, x);
    }
}

/// After the list (in its own scroll area): from where and to where to move an item (`shift`). `keys` — the items in
/// display order, the first `fixed` do not move.
pub fn moved(ui: &Ui, scope: &'static str, list: &str, keys: &[String], fixed: usize) -> Option<(usize, usize)> {
    let ctx = ui.ctx();
    // dragging to the edge of the visible part — scroll the list
    if egui::DragAndDrop::payload::<Drag>(ctx).is_some_and(|d| d.0 == list) {
        if let Some(pos) = ctx.pointer_interact_pos() {
            let c = ui.clip_rect();
            let d = if pos.y < c.top() + 24.0 { 8.0 } else if pos.y > c.bottom() - 24.0 { -8.0 } else { 0.0 };
            if d != 0.0 {
                ui.scroll_with_delta_animation(egui::vec2(0.0, d), egui::style::ScrollAnimation::none());
                ctx.request_repaint();
            }
        }
    }
    let mut p = load(ctx, scope);
    if p.list != list {
        return None;
    }
    let i = keys.iter().position(|k| *k == p.key)?;
    let can = (i > fixed, i >= fixed && i + 1 < keys.len());
    if p.can != can {
        ctx.request_repaint();
    }
    p.can = can;
    p.pass = ctx.cumulative_pass_nr();
    let want = std::mem::take(&mut p.want);
    let drag = p.drag.take().filter(|&(a, b)| a == i && b >= fixed && b < keys.len() && a >= fixed);
    let to = match want {
        _ if drag.is_some() => drag.map(|d| d.1),
        -1 if can.0 => Some(i - 1),
        1 if can.1 => Some(i + 1),
        _ => None,
    };
    if to.is_some() {
        p.moved = true;
        ctx.request_repaint();
    }
    store(ctx, scope, p);
    to.map(|t| (i, t))
}

/// The item of the list that is chosen now.
pub fn picked(ctx: &egui::Context, scope: &'static str, list: &str) -> Option<String> {
    let p = load(ctx, scope);
    (p.list == list && p.pass + 2 >= ctx.cumulative_pass_nr() && !p.key.is_empty()).then_some(p.key)
}

/// Two buttons under the list `list` for the item selected in it; `side` — the list goes from left to right.
pub fn buttons(ui: &mut Ui, scope: &'static str, list: &str, side: bool) {
    let p = load(ui.ctx(), scope);
    let live = p.list == list && p.pass + 2 >= ui.ctx().cumulative_pass_nr();
    let names = if side { [k!("⏴ Лівіше"), k!("⏵ Правіше")] } else { [k!("⏶ Вище"), k!("⏷ Нижче")] };
    for (name, on, want) in [(names[0], p.can.0, -1), (names[1], p.can.1, 1)] {
        let b = crate::menuicons::gbutton(ui, name);
        let r = ui.add_enabled(live && on, b).on_disabled_hover_text(crate::i18n::t("Клацніть пункт у списку, щоб пересунути його"));
        if r.clicked() {
            store(ui.ctx(), scope, Picked { want, ..p.clone() });
            ui.ctx().request_repaint();
        }
    }
}
