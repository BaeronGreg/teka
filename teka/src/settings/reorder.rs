//! Порядок у списках (0.46.35): клік вибирає пункт, а пересувають його дві кнопки під
//! списком — замість стрілок біля кожного рядка; або перетягнути за значок «⠿».

use eframe::egui::{self, RichText, Response, Sense, Ui};

/// Вибраний пункт вікна `scope` (налаштування, «Формат теки»).
#[derive(Clone, Default)]
struct Picked {
    list: String,
    key: String,
    /// Натиснута кнопка: −1 — вище, 1 — нижче.
    want: i32,
    can: (bool, bool),
    /// Кадр, у якому пункт востаннє показано: для згорнутого списку чи іншої сторінки кнопки вимкнені.
    pass: u64,
    /// Перетягнуто мишею: (звідки, куди).
    drag: Option<(usize, usize)>,
    /// Щойно пересунуто — прокрутити до нього.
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

/// Вибрати пункт `key` списку `list`.
pub fn select(ctx: &egui::Context, scope: &'static str, list: &str, key: &str) {
    store(ctx, scope, Picked { list: list.into(), key: key.into(), moved: load(ctx, scope).moved, ..Default::default() });
    ctx.request_repaint();
}

/// Назва пункту, яку можна вибрати кліком; `full` — на всю решту ширини.
pub fn row(ui: &mut Ui, scope: &'static str, list: &str, key: &str, text: RichText, full: bool) -> Response {
    let pl = crate::theme::pal();
    let mut p = load(ui.ctx(), scope);
    let sel = p.list == list && p.key == key;
    let name = text.text().to_string();
    // у таблиці (`Grid`) ширина стовпця береться з минулого кадру — обрізати за нею не можна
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

/// Пункт, який тягнуть: (список, місце, ключ).
struct Drag(String, usize, String);

/// Значок «⠿» на початку рядка — за нього пункт перетягують.
pub fn grip(ui: &mut Ui, list: &str, i: usize, key: &str) {
    let id = egui::Id::unique(("reorder-grip", list, key));
    let h = ui.dnd_drag_source(id, Drag(list.into(), i, key.into()), |ui| {
        if let Some(im) = crate::menuicons::gimage(ui.ctx(), "☰", crate::theme::pal().dim, 14.0) {
            ui.add(im);
        }
    });
    h.response.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(crate::i18n::t("Перетягніть, щоб змінити порядок"));
}

/// Рядок `i` (смуга `y` на всю ширину) як місце, куди кидають пункт того ж списку.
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

/// Переставити пункт: забрати з місця `a`, поставити на місце `b`.
pub fn shift<T>(v: &mut Vec<T>, (a, b): (usize, usize)) {
    if a < v.len() && b < v.len() {
        let x = v.remove(a);
        v.insert(b, x);
    }
}

/// Після списку (в його ж області прокрутки): звідки й куди переставити пункт (`shift`). `keys` — пункти в порядку показу,
/// перші `fixed` не рухаються.
pub fn moved(ui: &Ui, scope: &'static str, list: &str, keys: &[String], fixed: usize) -> Option<(usize, usize)> {
    let ctx = ui.ctx();
    // тягнуть до краю видимої частини — прокручувати список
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

/// Дві кнопки під списком `list` для вибраного в ньому пункту; `side` — список іде зліва направо.
pub fn buttons(ui: &mut Ui, scope: &'static str, list: &str, side: bool) {
    let p = load(ui.ctx(), scope);
    let live = p.list == list && p.pass + 2 >= ui.ctx().cumulative_pass_nr();
    let names = if side { ["⏴ Лівіше", "⏵ Правіше"] } else { ["⏶ Вище", "⏷ Нижче"] };
    for (name, on, want) in [(names[0], p.can.0, -1), (names[1], p.can.1, 1)] {
        let b = crate::menuicons::gbutton(ui, name);
        let r = ui.add_enabled(live && on, b).on_disabled_hover_text(crate::i18n::t("Клацніть пункт у списку, щоб пересунути його"));
        if r.clicked() {
            store(ui.ctx(), scope, Picked { want, ..p.clone() });
            ui.ctx().request_repaint();
        }
    }
}
