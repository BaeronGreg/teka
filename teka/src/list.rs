//! Content of a folder: the “Details” table (columns, groups, renaming in place) and the “Thumbnails” grid; shared
//! handling of clicks, dragging and context menus.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align, Button, Color32, CornerRadius, DragAndDrop, FontId, Id, Key, Label,
    Layout, Modifiers, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
};
use egui_extras::{Column, TableBuilder};

use crate::app::{check, mi, Action, DragFiles, accent, dim, hidden};
use crate::format::{FolderFormat, GroupKey, ViewMode};
use crate::model::{attrs_str, fmt_size, fmt_time, Entry, SortKey};
use crate::pane::{Loc, Row, Tab};
use crate::ctxmenu::MenuTarget;
use crate::panel::Cx;
use crate::sizes::DirSizes;
use crate::thumbs::mtime_key;

#[derive(Default)]
struct Ev {
    click: Option<(usize, bool)>,
    dbl: Option<usize>,
    drag_start: Option<usize>,
    drop_dir: Option<PathBuf>,
    /// Manual sorting: dropped before / after this item (index in view, after?).
    reorder: Option<(usize, bool)>,
    /// A tab in the manual sorting mode.
    manual: bool,
    /// Start of a rubber-band selection (the screen point of the press) — this frame.
    lasso_press: Option<egui::Pos2>,
    /// The heights of the titles of the columns and of the groups: the room beside them is not an empty spot.
    heads: Vec<egui::Rangef>,
}

// ---------------------------------------------------------------- rubber-band selection

/// Rubber-band selection: the start is in content coordinates (it does not shift while scrolling).
#[derive(Clone)]
pub(crate) struct Lasso {
    pub(crate) start: egui::Pos2,
    /// The selection before the start (for Ctrl/Shift).
    pub(crate) base: Vec<PathBuf>,
    /// 0 — replace the selection, 1 — Ctrl (toggle), 2 — Shift (add).
    pub(crate) mode: u8,
}

fn lasso_id(pi: usize) -> Id {
    Id::unique(("lasso", pi))
}

/// Starts/leads the rubber band; returns (the rectangle in content coordinates, the pointer on the screen).
pub(crate) fn lasso_track(ctx: &egui::Context, pi: usize, press: Option<egui::Pos2>, tab: &Tab, to_content: impl Fn(egui::Pos2) -> egui::Pos2) -> Option<(Lasso, Rect, egui::Pos2)> {
    let id = lasso_id(pi);
    if let Some(p) = press {
        let m = ctx.input(|i| i.modifiers);
        let mode = if m.ctrl { 1 } else if m.shift { 2 } else { 0 };
        let base = if mode == 0 { Vec::new() } else { tab.selected.iter().cloned().collect() };
        ctx.data_mut(|d| d.insert_temp(id, Lasso { start: to_content(p), base, mode }));
    }
    let l: Lasso = ctx.data(|d| d.get_temp(id))?;
    let (down, pos) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
    if !down {
        ctx.data_mut(|d| d.remove::<Lasso>(id));
    }
    let pos = pos?;
    let r = Rect::from_two_pos(l.start, to_content(pos));
    ctx.request_repaint();
    Some((l, r, pos))
}

/// The selection from the items under the rubber band (`hits` — indices in `view` in order).
fn lasso_apply(tab: &mut Tab, l: &Lasso, hits: &[usize], down: bool) {
    tab.selected.clear();
    tab.selected.extend(l.base.iter().cloned());
    for &vi in hits {
        let p = tab.entries[tab.view[vi]].path.clone();
        if l.mode == 1 && tab.selected.contains(&p) {
            tab.selected.remove(&p);
        } else {
            tab.selected.insert(p);
        }
    }
    let (first, last) = (hits.first(), hits.last());
    let (a, c) = if down { (first, last) } else { (last, first) };
    if let (Some(&a), Some(&c)) = (a, c) {
        tab.anchor = Some(tab.entries[tab.view[a]].path.clone());
        tab.cursor = Some(tab.entries[tab.view[c]].path.clone());
    }
}

/// The rubber band's rectangle on the screen.
pub(crate) fn lasso_paint(ctx: &egui::Context, pi: usize, screen: Rect, clip: Rect) {
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique(("lasso-paint", pi)))).with_clip_rect(clip);
    p.rect_filled(screen, CornerRadius::same(2), accent().gamma_multiply(0.16));
    p.rect_stroke(screen, CornerRadius::same(2), Stroke::new(1.0_f32, accent()), StrokeKind::Inside);
}

/// The pointer is near the top/bottom edge of the list during a rubber band — scroll.
fn lasso_scroll(ui: &mut Ui, pi: usize) {
    if !ui.ctx().data(|d| d.get_temp::<Lasso>(lasso_id(pi)).is_some()) {
        return;
    }
    let Some(p) = ui.ctx().pointer_latest_pos() else { return };
    let c = ui.clip_rect();
    let d = if p.y < c.top() + 12.0 {
        (c.top() + 12.0 - p.y).min(80.0)
    } else if p.y > c.bottom() - 12.0 {
        -(p.y - c.bottom() + 12.0).min(80.0)
    } else {
        0.0
    };
    if d != 0.0 {
        ui.scroll_with_delta(vec2(0.0, d * 0.4));
    }
}

/// Index in `view` for each row (None — a group caption).
fn row_view_index(rows: &[Row]) -> Vec<Option<usize>> {
    let mut vi = 0;
    rows.iter()
        .map(|r| match r {
            Row::Item(_) => {
                vi += 1;
                Some(vi - 1)
            }
            Row::Group { .. } => None,
        })
        .collect()
}

/// Scroll to the cursor when the list is there. While the folder is being read in the background the request waits:
/// otherwise “Show in folder” from a browser selected the file in a big folder but did not scroll to it (0.46.2).
fn scroll_target<T>(tab: &mut Tab, row: Option<T>) -> Option<T> {
    let waiting = tab.error.as_deref().is_some_and(|e| e == crate::pane::READING.t() || e == crate::ftp::LOADING.t()) || !tab.loaded;
    if row.is_some() || !waiting {
        tab.scroll_to_cursor = false;
    }
    row
}

fn cursor_row(tab: &Tab) -> Option<usize> {
    let c = tab.cursor.as_ref()?;
    tab.rows.iter().position(|r| matches!(r, Row::Item(i) if &tab.entries[*i].path == c))
}

/// `search` — a tab with search results: files are not dropped into it, with the item “Open the folder with the
/// file”.
/// `drop_to` — where to drop files in a virtual pane (a folder on a server); without it dropping is off.
pub fn list_view(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx, dir: &Path, search: bool, drop_to: Option<&Path>) {
    // an empty spot: a click clears the selection, a drag is a rubber-band selection
    let bg = ui.interact(ui.max_rect(), Id::unique(("bg", pi)), Sense::click_and_drag());
    let mut ev = Ev { manual: tab.fmt.sort == SortKey::Manual && !search, ..Default::default() };
    if bg.drag_started() {
        ev.lasso_press = ui.input(|i| i.pointer.press_origin());
    }
    match tab.fmt.view {
        ViewMode::Details => details(ui, pi, tab, cx, &mut ev),
        ViewMode::Thumbs | ViewMode::List | ViewMode::Tiles => thumbs_grid(ui, pi, tab, cx, &mut ev),
    }
    finish(ui, pi, tab, cx, dir, ev, bg, search, drop_to);
}

// ---------------------------------------------------------------- Details

fn details(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx, ev: &mut Ev) {
    let ctx = ui.ctx().clone();
    let dragging = DragAndDrop::has_payload_of_type::<DragFiles>(&ctx);
    let row_vi = row_view_index(&tab.rows);
    let scroll = if tab.scroll_to_cursor { scroll_target(tab, cursor_row(tab)) } else { None };
    let fmt = tab.fmt.clone();
    let cols = fmt.cols.clone();
    let mut rename = tab.rename.take();
    let mut rename_done: Option<bool> = None;
    let root = match &tab.loc {
        Loc::Search(s, _) => Some(s.root.clone()),
        _ => None,
    };
    let expanded = tab.expanded.clone();
    let virt = tab.loc.is_virtual();
    let checkboxes = cx.checkboxes;
    let thumb_col = fmt.thumb_col;
    // height of a row with a thumbnail: ~3/8 of the thumbnail size (48 for the default 128); Ctrl+wheel — scale of
    // the text and rows
    let scale = fmt.row_scale.clamp(0.7, 2.5);
    if ui.rect_contains_pointer(ui.max_rect()) {
        let z = ui.input(|i| i.zoom_delta());
        if (z - 1.0).abs() > 0.01 {
            // a step is no more than 10% per turn of the wheel
            cx.actions.push(Action::RowScale(pi, (scale * z.clamp(0.9, 1.1)).clamp(0.7, 2.5)));
        }
    }
    // “Settings → List font”: the size relative to the normal one
    let scale = scale * (cx.list_font as f32 / 100.0).clamp(0.6, 2.0);
    let ico = if fmt.big_icons { 32.0 } else { 16.0 } * scale.max(1.0);
    let base_h = (if fmt.big_icons { 36.0 } else { 22.0 }) * scale;
    let row_h = if thumb_col { (fmt.thumb * 0.375).clamp(32.0, 96.0).max(base_h) } else { base_h };
    let extra = checkboxes as usize + thumb_col as usize;
    let mut checks: Vec<PathBuf> = Vec::new();
    // the rubber band: the top of each row in the table's content and the shift “screen − content” (from any visible
    // row)
    let heights: Vec<f32> = tab.rows.iter().map(|r| if matches!(r, Row::Group { .. }) { 26.0 } else { row_h }).collect();
    // the table puts a gap `item_spacing.y` between rows; without it the rubber band “slid” onto the rows below by a
    // few pixels for every row (0.46.2)
    let gap = ui.spacing().item_spacing.y;
    let mut row_top = Vec::with_capacity(heights.len());
    let mut acc = 0.0_f32;
    for h in &heights {
        row_top.push(acc);
        acc += h + gap;
    }
    let mut y_off: Option<f32> = None;
    let mut body_clip = Rect::NOTHING;
    // dragging a border in the header: (column, change of the width, released)
    let mut resize: Option<(SortKey, f32, bool)> = None;
    // double click on a border: the width by the content
    let mut autofit: Option<SortKey> = None;
    let mut name_w = 0.0_f32;

    let pane_clip = ui.clip_rect();
    ui.push_id(tab.uid, |ui| {
        if (scale - 1.0).abs() > 0.01 {
            for f in ui.style_mut().text_styles.values_mut() {
                f.size *= scale;
            }
        }
        if cx.list_mono {
            for (k, f) in ui.style_mut().text_styles.iter_mut() {
                if matches!(k, egui::TextStyle::Body | egui::TextStyle::Button) {
                    f.family = egui::FontFamily::Monospace;
                }
            }
        }
        // a narrow pane: the columns do not shrink below the minimum — sideways scrolling instead of going beyond
        // the pane. The bar appears only when the columns are really wider than the pane. While the window is being
        // resized egui compares the content of the previous frame with the new width, and the bar flickered for a
        // frame even when everything fits; so we decide ourselves by the calculated width, with a margin of a few
        // pixels.
        let overflow = {
            let extra_w = if checkboxes { 30.0 } else { 0.0 } + if thumb_col { row_h + 14.0 } else { 0.0 };
            let avail = ui.available_width() - ui.spacing().scroll.allocated_width();
            let nw = fmt.name_width(avail, &cols, extra_w);
            let others: f32 = cols.iter().filter(|k| **k != SortKey::Name).map(|k| fmt.width_of(*k)).sum();
            let need = nw + others + extra_w + ui.spacing().item_spacing.x * (cols.len() + extra) as f32;
            need > avail + 4.0
        };
        let mut sa = ScrollArea::horizontal().auto_shrink([false; 2]);
        if !overflow {
            sa = sa.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).horizontal_scroll_offset(0.0);
        }
        sa.show(ui, |ui| {
        // without stripes and without vertical lines between the columns (a border is visible only on hover)
        ui.visuals_mut().widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
        let extra_w = if checkboxes { 30.0 } else { 0.0 } + if thumb_col { row_h + 14.0 } else { 0.0 };
        // room for the table's vertical scrollbar (since 0.46.3 it takes 8 px) — otherwise a row was 8 px wider than
        // the pane, and a horizontal scrollbar always appeared (0.46.7)
        name_w = fmt.name_width(ui.available_width() - ui.spacing().scroll.allocated_width(), &cols, extra_w);
        let mut tb = TableBuilder::new(ui)
            .striped(false)
            // the width is changed only in the header, without lines over the whole height
            .resizable(false)
            .sense(Sense::click_and_drag())
            .cell_layout(Layout::left_to_right(Align::Center))
            .auto_shrink([false; 2]);
        if checkboxes {
            tb = tb.column(Column::exact(22.0));
        }
        if thumb_col {
            tb = tb.column(Column::exact(row_h + 6.0));
        }
        // every column has its own width: a border changes only its own column, the rest shift to the right
        for k in &cols {
            tb = tb.column(Column::exact(if *k == SortKey::Name { name_w } else { fmt.width_of(*k) }).clip(true));
        }
        if let Some(r) = scroll {
            tb = tb.scroll_to_row(r, None);
        }
        tb.header(24.0 * scale.max(1.0), |mut h| {
            for _ in 0..extra {
                h.col(|_| {});
            }
            for k in &cols {
                h.col(|ui| {
                    ev.heads.push(ui.max_rect().y_range());
                    header_cell(ui, pi, *k, &fmt, cx, &mut resize, &mut autofit, header_menu)
                });
            }
        })
        .body(|mut body| {
            body_clip = body.ui_mut().clip_rect();
            lasso_scroll(body.ui_mut(), pi);
            // group rows are low even in the mode with the thumbnail column
            body.heterogeneous_rows(heights.clone().into_iter(), |mut row| {
                let ri = row.index();
                match &tab.rows[ri] {
                    Row::Group { label, count, open } => {
                        row.set_hovered(false); // `paint_group` does the highlighting
                        // the group caption takes the whole width of the row, not only the first (possibly narrow)
                        // column
                        row.col(|ui| {
                            let cell = ui.max_rect();
                            let clip = Rect::from_x_y_ranges(cell.left()..=pane_clip.right(), cell.y_range()).intersect(pane_clip);
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let band = Rect::from_x_y_ranges(cell.left()..=(clip.right() - 6.0), cell.y_range());
                            paint_group(&ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip), band, *open, label, *count, font);
                        });
                        for _ in 1..cols.len() + extra {
                            row.col(|_| {});
                        }
                        // painted by hand: a name for screen readers and for the checks
                        row.response().widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str()));
                        ev.heads.push(row.response().rect.y_range());
                        if row.response().clicked() {
                            cx.actions.push(Action::ToggleGroup(pi, label.clone()));
                        }
                    }
                    Row::Item(ei) => {
                        let e = &tab.entries[*ei];
                        let vi = row_vi[ri].unwrap_or(0);
                        row.set_selected(tab.selected.contains(&e.path));
                        let ic = cx.icons.for_entry_sized(&ctx, e, fmt.big_icons || scale > 1.4);
                        let mut cb_rect = Rect::NOTHING;
                        // the right edge of the name's text: dragging from the right of it is a rubber band, not
                        // moving files
                        let mut text_right = f32::INFINITY;
                        let mut icon_r: Option<Rect> = None;
                        if checkboxes {
                            let on = tab.selected.contains(&e.path);
                            row.col(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                cb_rect = r.expand(2.0);
                                let v = ui.visuals();
                                let (on_fill, ink) = crate::theme::main_colors();
                                let fill = if on { on_fill } else { v.extreme_bg_color };
                                ui.painter().rect(r.shrink(2.0), 3.0, fill, Stroke::new(1.0_f32, if on { on_fill } else { dim() }), StrokeKind::Inside);
                                if on {
                                    let c = r.center();
                                    let pts = vec![pos2(c.x - 4.0, c.y), pos2(c.x - 1.0, c.y + 3.0), pos2(c.x + 4.5, c.y - 3.5)];
                                    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0_f32, ink)));
                                }
                            });
                        }
                        if thumb_col {
                            row.col(|ui| {
                                let ts = row_h - 4.0;
                                let (r, _) = ui.allocate_exact_size(vec2(ts, ts), Sense::hover());
                                let px = if ts > 48.0 { 128 } else { 64 };
                                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                                match cx.thumbs.get(&e.path, px, mtime_key(e.modified)) {
                                    Some((id, size)) => {
                                        let k = (ts / size.x.max(1.0)).min(ts / size.y.max(1.0));
                                        ui.painter().image(id, Rect::from_center_size(r.center(), size * k), uv, Color32::WHITE);
                                    }
                                    None => {
                                        if let Some(id) = ic {
                                            ui.painter().image(id, Rect::from_center_size(r.center(), vec2(32.0, 32.0).min(vec2(ts, ts))), uv, Color32::WHITE);
                                        }
                                    }
                                }
                            });
                        }
                        for k in &cols {
                            row.col(|ui| {
                                if *k != SortKey::Name {
                                    if crate::columns::is_lazy(*k) && e.extra_val(*k).is_none() && !virt && crate::columns::applies(*k, e.is_dir) {
                                        cx.col_req.push((e.path.clone(), *k, (e.size, e.modified)));
                                    }
                                    return cell(ui, *k, e, cx.sizes, root.as_deref(), cx.list_bright);
                                }
                                ui.add_space(2.0 + e.depth as f32 * 16.0);
                                if e.is_dir && !virt {
                                    let open = expanded.contains(&e.path);
                                    let r = ui
                                        .add(Label::new(RichText::new(if open { "⏷" } else { "⏵" }).color(dim())).sense(Sense::click()))
                                        .on_hover_text(if open { crate::i18n::t("Згорнути (←)") } else { crate::i18n::t("Розгорнути тут (→)") });
                                    if r.clicked() {
                                        cx.actions.push(Action::ToggleExpand(pi, e.path.clone()));
                                    }
                                } else if !virt {
                                    ui.add_space(12.0);
                                }
                                let (ir, _) = ui.allocate_exact_size(vec2(ico, ico), Sense::hover());
                                if let Some(id) = ic {
                                    ui.painter().image(id, ir, crate::app::uv(), Color32::WHITE);
                                }
                                icon_r = Some(ir);
                                if let Some(c) = crate::tools::label_color(e.label).filter(|_| cx.label_style != 0) {
                                    let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
                                    ui.painter().circle_filled(r.center(), 4.0, c);
                                }
                                ui.add_space(2.0);
                                match rename.as_mut().filter(|r| r.path == e.path) {
                                    Some(rn) => {
                                        let out = TextEdit::singleline(&mut rn.text)
                                            .desired_width(ui.available_width() - 4.0)
                                            .show(ui);
                                        if rn.first {
                                            out.response.request_focus();
                                            *cx.text_focus = true;
                                            select_stem(ui, &out, &rn.text, e.is_dir);
                                            rn.first = false;
                                        }
                                        if out.response.has_focus() {
                                            *cx.text_focus = true;
                                        }
                                        text_right = ui.max_rect().right();
                                        if out.response.lost_focus() {
                                            rename_done = Some(!ui.input(|i| i.key_pressed(Key::Escape)));
                                        }
                                    }
                                    None => {
                                        let shown = if e.is_dir { crate::icons::shown_name(&e.path, Some(e.attrs), &e.name) } else { e.name.as_str().into() };
                                        let mut t = RichText::new(shown.as_ref());
                                        if e.hidden() {
                                            t = t.color(hidden());
                                        }
                                        // the label — as the colour of the name
                                        if let Some(c) = crate::tools::label_color(e.label).filter(|_| cx.label_style != 1).map(crate::theme::readable) {
                                            t = t.color(c);
                                        }
                                        text_right = ui.add(Label::new(t).selectable(false).truncate()).rect.right();
                                    }
                                }
                            });
                        }
                        let r = row.response();
                        if y_off.is_none() {
                            y_off = Some(r.rect.top() - row_top[ri]);
                        }
                        let lasso_here = !dragging && r.drag_started() && ui_press_x(&ctx).is_some_and(|x| x > text_right + 8.0);
                        let on_box = checkboxes && r.interact_pointer_pos().or(r.hover_pos()).is_some_and(|p| cb_rect.contains(p));
                        if on_box {
                            if r.clicked() || r.double_clicked() {
                                checks.push(e.path.clone());
                            }
                        } else {
                            item_events(&r, vi, e, ev, dragging, &ctx);
                            // a click on the icon: expand a folder in place (in virtual ones — open it), open a file
                            if cx.icon_click && !dragging && rename.as_ref().is_none_or(|rn| rn.path != e.path) {
                                if let Some(ir) = icon_r.map(|ir| ir.expand(2.0)) {
                                    let on = r.hover_pos().or(r.interact_pointer_pos()).is_some_and(|p| ir.contains(p));
                                    if on && r.hovered() {
                                        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("icon-hl"))).rect_stroke(ir, 3.0, Stroke::new(1.0_f32, dim()), StrokeKind::Inside);
                                    }
                                    if on && ctx.input(|i| i.modifiers.is_none()) {
                                        if r.double_clicked() {
                                            // the first click has already expanded the folder or opened the file —
                                            // the second one adds nothing
                                            if !(e.is_dir && !virt) {
                                                ev.dbl = None;
                                            }
                                        } else if r.clicked() {
                                            if e.is_dir && !virt {
                                                cx.actions.push(Action::ToggleExpand(pi, e.path.clone()));
                                            } else {
                                                ev.dbl = Some(vi);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if lasso_here {
                            ev.drag_start = None;
                            ev.lasso_press = ctx.input(|i| i.pointer.press_origin());
                        }
                        if !dragging {
                            hover_size(&r, e, cx);
                        }
                        if cx.info_tips && !dragging {
                            info_tip(&r, e, cx);
                        }
                        if r.secondary_clicked() {
                            cx.actions.push(Action::ContextMenu(pi, MenuTarget::Selection));
                        }
                    }
                }
            });
        });
        });
    });

    // rubber-band selection: rows that cross the band by height (a row takes the whole width)
    if let Some(off) = y_off {
        if let Some((l, r, pos)) = lasso_track(&ctx, pi, ev.lasso_press.take(), tab, |p| pos2(p.x, p.y - off)) {
            let hits: Vec<usize> = (0..tab.rows.len())
                .filter(|&ri| row_top[ri] < r.max.y && row_top[ri] + heights[ri] > r.min.y)
                .filter_map(|ri| row_vi[ri])
                .collect();
            lasso_apply(tab, &l, &hits, pos.y - off >= l.start.y);
            let screen = Rect::from_two_pos(pos2(l.start.x, l.start.y + off), pos);
            lasso_paint(&ctx, pi, screen, body_clip);
        }
    }
    if let Some(k) = autofit {
        {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let mono = egui::TextStyle::Monospace.resolve(ui.style());
            let painter = ui.painter();
            let measure = |t: String, f: &FontId| painter.layout_no_wrap(t, f.clone(), Color32::WHITE).size().x;
            let mut w = measure(format!("{}  ⏶", k.title()), &font);
            // “Name” also has the icon (and the tree indent)
            let lead = if k == SortKey::Name { ico + 34.0 } else { 0.0 };
            for &i in tab.view.iter().take(3000) {
                let t = cell_text(k, &tab.entries[i], cx.sizes, root.as_deref());
                if !t.is_empty() {
                    w = w.max(measure(t, if matches!(k, SortKey::Checksum(_)) { &mono } else { &font }));
                }
            }
            tab.fmt.set_width(SortKey::Name, name_w);
            tab.fmt.set_width(k, w + 18.0 + lead);
            cx.actions.push(Action::SetColWidths(pi, tab.fmt.widths.clone()));
        }
    }
    if let Some((k, d, done)) = resize {
        // “Name” keeps its current width: the border of another column shifts only the columns to the right
        let cur = if k == SortKey::Name { name_w } else { tab.fmt.width_of(k) };
        tab.fmt.set_width(SortKey::Name, name_w);
        tab.fmt.set_width(k, cur + d);
        if done {
            cx.actions.push(Action::SetColWidths(pi, tab.fmt.widths.clone()));
        }
    }
    for p in checks {
        if !tab.selected.remove(&p) {
            tab.selected.insert(p.clone());
        }
        tab.anchor = Some(p.clone());
        tab.cursor = Some(p);
    }
    match rename_done {
        Some(true) => {
            if let Some(rn) = rename {
                cx.actions.push(Action::RenameTo(rn.path, rn.text));
            }
        }
        Some(false) => {}
        None => tab.rename = rename,
    }
}

/// Select the name without the extension in the field just opened.
fn select_stem(ui: &Ui, out: &egui::text_edit::TextEditOutput, text: &str, is_dir: bool) {
    let stem = if is_dir { None } else { text.rfind('.').filter(|&i| i > 0).map(|i| text[..i].chars().count()) }
        .unwrap_or_else(|| text.chars().count());
    let mut st = out.state.clone();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(stem),
    )));
    st.store(ui.ctx(), out.response.id);
}

/// The column being dragged by its header.
struct DragCol {
    pane: usize,
    key: SortKey,
}

/// A header cell (shared by folders and “This PC”); `menu` — the right-click menu.
pub(crate) fn header_cell(
    ui: &mut Ui,
    pi: usize,
    k: SortKey,
    fmt: &FolderFormat,
    cx: &mut Cx,
    resize: &mut Option<(SortKey, f32, bool)>,
    autofit: &mut Option<SortKey>,
    menu: fn(&mut Ui, usize, &FolderFormat, &mut Vec<Action>),
) {
    // default sorting (by name, ascending) — without an arrow and highlight; the arrow appears only when the order
    // was changed
    let on = fmt.sort == k && !(k == SortKey::Name && fmt.asc);
    let arrow = if on {
        if fmt.asc {
            "  ⏶"
        } else {
            "  ⏷"
        }
    } else {
        ""
    };
    let txt = RichText::new(format!("{}{arrow}", k.title())).color(if on { accent() } else { dim() });
    let mr = ui.max_rect();
    // the whole header cell (except the border) — a click sorts, a right click opens the menu
    let cell_r = Rect::from_x_y_ranges(mr.left()..=(mr.right() - 5.0), mr.y_range());
    let r = ui.interact(cell_r, ui.make_persistent_id(("col-head", pi, k)), Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColumnHeader, true, k.title()));
    let ctx = ui.ctx().clone();
    if r.hovered() {
        // from the line before the column to its own line: the text stands in the middle of the highlight, not at its edge
        let left = if k == SortKey::Name { mr.left() } else { mr.left() - ui.spacing().item_spacing.x + 1.0 };
        let p = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(ui.clip_rect().expand2(egui::vec2(ui.spacing().item_spacing.x, 0.0)));
        p.rect_filled(Rect::from_x_y_ranges(left..=(mr.right() - 3.0), mr.y_range().shrink(1.0)), 4.0, crate::theme::pal().hover);
    }
    // drag a header — change the order of the columns (“Name” stays the first)
    if k != SortKey::Name && r.dragged() && ctx.input(|i| i.pointer.is_decidedly_dragging()) && !DragAndDrop::has_any_payload(&ctx) {
        DragAndDrop::set_payload(&ctx, DragCol { pane: pi, key: k });
    }
    if let Some(pl) = DragAndDrop::payload::<DragCol>(&ctx) {
        if pl.pane == pi {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            if pl.key != k && ctx.pointer_hover_pos().is_some_and(|p| mr.contains(p)) {
                let after = ctx.pointer_hover_pos().is_some_and(|p| p.x > mr.center().x) || k == SortKey::Name;
                let x = if after { mr.right() - 1.0 } else { mr.left() + 1.0 };
                ui.painter().vline(x, mr.y_range(), Stroke::new(3.0_f32, accent()));
                if ctx.input(|i| i.pointer.any_released()) {
                    if let Some(pl) = DragAndDrop::take_payload::<DragCol>(&ctx) {
                        cx.actions.push(Action::MoveCol(pi, pl.key, k, after));
                    }
                }
            }
        }
    }
    if k == SortKey::Name {
        // on the same level as the file icons (in a row there is 2 + 12 before the icon)
        ui.add_space(14.0);
    }
    ui.add(Label::new(txt).selectable(false));
    let r = r.on_hover_text(crate::i18n::t("Клік — сортувати; правий клік — стовпці, сортування, групування"));
    // a thin separator only in the header; the border of a column: drag it to change the width (only here, in the
    // header)
    let handle = Rect::from_x_y_ranges((mr.right() - 5.0)..=(mr.right() + 3.0), mr.y_range());
    let h = ui.interact(handle, ui.make_persistent_id(("col-resize", pi, k)), Sense::click_and_drag());
    if h.double_clicked() {
        *autofit = Some(k);
    }
    let hot = h.hovered() || h.dragged();
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let line = if hot { Stroke::new(2.0_f32, accent()) } else { Stroke::new(1.0_f32, crate::theme::pal().line) };
    ui.painter().vline(mr.right() - 1.0, mr.y_range().shrink(if hot { 2.0 } else { 5.0 }), line);
    if h.dragged() || h.drag_stopped() {
        *resize = Some((k, h.drag_delta().x, h.drag_stopped()));
    }
    if r.clicked() {
        cx.actions.push(Action::Sort(pi, k));
    }
    r.context_menu(|ui| menu(ui, pi, fmt, cx.actions));
}

/// The menu of the column header: quick columns, “Columns ▸” by categories, sorting, grouping, format.
pub fn header_menu(ui: &mut Ui, pi: usize, fmt: &FolderFormat, a: &mut Vec<Action>) {
    crate::menuicons::item(ui, false, None, check(true, k!("Назва")), "");
    for k in [SortKey::Size, SortKey::Type, SortKey::Attrs, SortKey::Modified, SortKey::Created, SortKey::Prop(0)] {
        mi(ui, a, check(fmt.cols.contains(&k), crate::menuicons::raw(k.title())), "", Action::ToggleCol(pi, k));
    }
    ui.separator();
    columns_menus(ui, pi, fmt, a);
}

/// “Columns ▸”, “Sort by ▸”, “Group by ▸”, “Folder format…”.
pub fn columns_menus(ui: &mut Ui, pi: usize, fmt: &FolderFormat, a: &mut Vec<Action>) {
    crate::menuicons::submenu(ui, k!("Стовпці"), |ui| {
        for (ci, cat) in crate::columns::CATS.iter().enumerate() {
            if ci == 4 {
                ui.separator();
            }
            ui.menu_button(cat.t(), |ui| {
                if ci == crate::columns::CAT_CUSTOM {
                    if crate::evalcol::ids().is_empty() {
                        ui.add_enabled(false, Button::new(crate::i18n::t("Ще немає власних стовпців")));
                    }
                    if ui.button(crate::i18n::t("Налаштувати власні стовпці…")).clicked() {
                        a.push(Action::SettingsPage(20));
                        ui.close();
                    }
                    ui.separator();
                }
                for k in crate::columns::cat_keys(ci) {
                    if k == SortKey::Name {
                        crate::menuicons::item(ui, false, None, check(true, k!("Назва")), "");
                        continue;
                    }
                    mi(ui, a, check(fmt.cols.contains(&k), crate::menuicons::raw(k.title())), "", Action::ToggleCol(pi, k));
                }
            });
        }
    });
    crate::menuicons::submenu(ui, k!("Сортувати за"), |ui| {
        let mut keys = vec![SortKey::Name, SortKey::Size, SortKey::Modified, SortKey::Type];
        for k in fmt.cols.iter().chain(std::iter::once(&fmt.sort)) {
            if !keys.contains(k) {
                keys.push(*k);
            }
        }
        for k in keys {
            if crate::menuicons::item(ui, true, None, check(fmt.sort == k, crate::menuicons::raw(k.title())), "").clicked() {
                if fmt.sort != k {
                    a.push(Action::Sort(pi, k));
                }
                ui.close();
            }
        }
        let r = crate::menuicons::item(ui, true, None, check(fmt.sort == SortKey::Manual, k!("Вручну (перетягуванням)")), "");
        if r.on_hover_text(crate::i18n::t("Порядок файлів задається перетягуванням у списку й запам'ятовується для теки")).clicked() {
            if fmt.sort != SortKey::Manual {
                a.push(Action::Sort(pi, SortKey::Manual));
            }
            ui.close();
        }
        ui.separator();
        mi(ui, a, check(!fmt.asc, k!("Зворотний порядок")), "", Action::ReverseSort(pi));
    });
    crate::menuicons::submenu(ui, k!("Групувати за"), |ui| {
        if crate::menuicons::item(ui, true, None, check(fmt.group == GroupKey::None, k!("Без групування")), "").clicked() {
            a.push(Action::SetGroup(pi, GroupKey::None));
            ui.close();
        }
        ui.separator();
        crate::menuicons::submenu(ui, check(fmt.group == GroupKey::Letter, k!("Назва")), |ui| {
            if crate::menuicons::item(ui, true, None, check(fmt.group == GroupKey::Letter, k!("Перша літера")), "").clicked() {
                a.push(Action::SetGroup(pi, GroupKey::Letter));
                ui.close();
            }
        });
        for (g, n) in GroupKey::ALL {
            if matches!(g, GroupKey::None | GroupKey::Letter) {
                continue;
            }
            if crate::menuicons::item(ui, true, None, check(fmt.group == g, n), "").clicked() {
                a.push(Action::SetGroup(pi, g));
                ui.close();
            }
        }
        crate::menuicons::submenu(ui, check(matches!(fmt.group, GroupKey::Col(_)), k!("За стовпцем")), |ui| {
            for k in &fmt.cols {
                if crate::menuicons::item(ui, true, None, check(fmt.group == GroupKey::Col(*k), crate::menuicons::raw(k.title())), "").clicked() {
                    a.push(Action::SetGroup(pi, GroupKey::Col(*k)));
                    ui.close();
                }
            }
            ui.separator();
            for (ci, cat) in crate::columns::CATS.iter().enumerate() {
                crate::menuicons::submenu(ui, *cat, |ui| {
                    for k in crate::columns::cat_keys(ci) {
                        if crate::menuicons::item(ui, true, None, check(fmt.group == GroupKey::Col(k), crate::menuicons::raw(k.title())), "").clicked() {
                            a.push(Action::SetGroup(pi, GroupKey::Col(k)));
                            ui.close();
                        }
                    }
                });
            }
        });
        ui.separator();
        let grouped = fmt.group != GroupKey::None;
        for (i, n) in GroupKey::ORDERS.iter().enumerate() {
            if crate::menuicons::item(ui, grouped, None, check(fmt.group_order == i as u8, *n), "").clicked() {
                a.push(Action::GroupOrder(pi, i as u8));
                ui.close();
            }
        }
        ui.separator();
        if crate::menuicons::item(ui, grouped, None, k!("Розгорнути всі групи"), "").clicked() {
            a.push(Action::AllGroups(pi, true));
            ui.close();
        }
        if crate::menuicons::item(ui, grouped, None, k!("Згорнути всі групи"), "").clicked() {
            a.push(Action::AllGroups(pi, false));
            ui.close();
        }
    });
    ui.separator();
    mi(ui, a, k!("Формат теки…"), "", Action::EditFormat(pi));
    // tie the sorting, columns and widths to this folder (0.46.7) — the list and changes: “Settings → Folder
    // formats”
    ui.separator();
    mi(ui, a, k!("Зберегти формат для цієї теки"), "", Action::FormatSave(pi, false));
    mi(ui, a, k!("Зберегти формат для теки й підтек"), "", Action::FormatSave(pi, true));
    mi(ui, a, k!("Забути збережений формат"), "", Action::FormatForget(pi));
}

/// Text of a cell (as `cell` shows it) — for fitting the width.
/// Printing the list (0.27): an HTML page with the tab's columns that opens the browser's print dialog itself (“Save
/// as PDF” is there too). `only` — only these files (the selected ones), empty — all visible ones.
pub fn print_html(tab: &crate::pane::Tab, sizes: &DirSizes, only: &std::collections::HashSet<std::path::PathBuf>) -> (String, usize) {
    let root = match &tab.loc {
        Loc::Search(s, _) => Some(s.root.clone()),
        _ => None,
    };
    let mut cols = vec![SortKey::Name];
    cols.extend(tab.fmt.cols.iter().copied().filter(|k| *k != SortKey::Name && *k != SortKey::Manual));
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut rows = String::new();
    let mut n = 0;
    for e in tab.view_paths().filter(|e| only.is_empty() || only.contains(&e.path)) {
        n += 1;
        rows.push_str("<tr>");
        for k in &cols {
            let mut t = cell_text(*k, e, sizes, root.as_deref());
            if *k == SortKey::Name && e.is_dir {
                t = format!("📁 {t}");
            }
            let right = matches!(k, SortKey::Size | SortKey::SizeOnDisk | SortKey::DirCount);
            rows.push_str(&format!("<td{}>{}</td>", if right { " class=r" } else { "" }, esc(&t)));
        }
        rows.push_str("</tr>\n");
    }
    let head: String = cols.iter().map(|k| format!("<th>{}</th>", esc(k.title()))).collect();
    let title = tab.loc.full();
    let when = crate::model::fmt_time(Some(std::time::SystemTime::now()));
    let what = if only.is_empty() { crate::tr!("елементів: {n}", n) } else { crate::tr!("виділено: {n}", n) };
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><title>{t} — {app}</title>
<style>
body{{font:13px "Segoe UI",sans-serif;margin:18px;color:#111}}
h1{{font-size:16px;margin:0 0 2px}} .m{{color:#666;margin-bottom:10px}}
table{{border-collapse:collapse;width:100%}} th,td{{padding:3px 8px;border-bottom:1px solid #ddd;text-align:left;vertical-align:top}}
th{{border-bottom:2px solid #888;background:#f2f2f2}} td.r{{text-align:right;white-space:nowrap}}
@media print{{body{{margin:0}} th{{-webkit-print-color-adjust:exact;print-color-adjust:exact}}}}
</style></head><body>
<h1>{t}</h1><div class="m">{w} · {when}</div>
<table><thead><tr>{head}</tr></thead><tbody>
{rows}</tbody></table>
<script>window.addEventListener('load',()=>setTimeout(()=>window.print(),300));</script>
</body></html>"#,
        t = esc(&title),
        w = esc(&what),
        lang = crate::i18n::code(),
        app = crate::i18n::app_name(),
    );
    (html, n)
}

fn cell_text(k: SortKey, e: &Entry, sizes: &DirSizes, root: Option<&Path>) -> String {
    match k {
        SortKey::Name => e.name.clone(),
        SortKey::Size => match e.size_val() {
            Some(v) => fmt_size(v),
            None if e.is_dir && sizes.is_wanted(&e.path) => "…".into(),
            None => String::new(),
        },
        SortKey::Type => e.type_name.clone(),
        SortKey::Modified => fmt_time(e.modified),
        SortKey::Created => fmt_time(e.created),
        SortKey::Accessed => fmt_time(e.accessed),
        SortKey::Ext => e.ext.clone(),
        SortKey::Attrs => attrs_str(e.attrs),
        SortKey::Label => crate::tools::label_color(e.label).map(|_| format!("● {}", crate::i18n::saved(crate::tools::label_name(e.label)))).unwrap_or_default(),
        // three spaces at the start — room for the icon (for the automatic column width)
        SortKey::Status if e.status > 0 => format!("     {}", crate::i18n::saved(crate::tools::status_name(e.status))),
        SortKey::Status | SortKey::DriveFree | SortKey::DriveUsed | SortKey::FileSys => String::new(),
        SortKey::Location => {
            let parent = e.path.parent().unwrap_or(Path::new(""));
            match root.and_then(|r| parent.strip_prefix(r).ok()) {
                Some(rel) if rel.as_os_str().is_empty() => ".".to_string(),
                Some(rel) => format!(".\\{}", rel.display()),
                None => parent.to_string_lossy().into_owned(),
            }
        }
        SortKey::NameNoExt => crate::model::stem(&e.name, e.is_dir).to_string(),
        SortKey::FullPath => e.path.to_string_lossy().into_owned(),
        SortKey::Age => crate::model::age_str(e.modified),
        SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::DeletedFrom | SortKey::Deleted => e.extra_val(k).map(|v| v.text.clone()).unwrap_or_default(),
        SortKey::Manual => String::new(),
        SortKey::Custom(id) => crate::evalcol::value(id, e).text(),
    }
}

/// `root` — the search folder: the “Folder” column then shows the path relative to it.
pub(crate) fn cell(ui: &mut Ui, k: SortKey, e: &Entry, sizes: &DirSizes, root: Option<&Path>, bright: bool) {
    // `NavPrefs::list_bright`: like the names
    let soft = if bright { ui.visuals().text_color() } else { dim() };
    let dim = |ui: &mut Ui, s: String| {
        ui.add(Label::new(RichText::new(s).color(soft)).selectable(false).truncate());
    };
    match k {
        SortKey::Size => {
            let s = match e.size_val() {
                Some(v) => fmt_size(v),
                None if e.is_dir && sizes.is_wanted(&e.path) => "…".into(),
                None => String::new(),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let c = if e.is_dir { accent().gamma_multiply(0.9) } else { ui.visuals().text_color() };
                ui.add(Label::new(RichText::new(s).color(c)).selectable(false));
            });
        }
        SortKey::Type => dim(ui, e.type_name.clone()),
        SortKey::Accessed => dim(ui, fmt_time(e.accessed)),
        SortKey::NameNoExt => dim(ui, crate::model::stem(&e.name, e.is_dir).to_string()),
        SortKey::FullPath => dim(ui, e.path.to_string_lossy().into_owned()),
        SortKey::Age => {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(crate::model::age_str(e.modified)).color(soft)).selectable(false));
            });
        }
        SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::Custom(_) | SortKey::DeletedFrom | SortKey::Deleted => {
            let t = match k {
                SortKey::Custom(id) => crate::evalcol::value(id, e).text(),
                _ => e.extra_val(k).map(|v| v.text.clone()).unwrap_or_default(),
            };
            if k.right() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(4.0);
                    ui.add(Label::new(RichText::new(t).color(soft)).selectable(false));
                });
            } else {
                let mono = matches!(k, SortKey::Checksum(_));
                let mut rt = RichText::new(t).color(soft);
                if mono {
                    rt = rt.monospace();
                }
                ui.add(Label::new(rt).selectable(false).truncate());
            }
        }
        SortKey::DriveFree | SortKey::DriveUsed | SortKey::FileSys => {}
        SortKey::Modified => dim(ui, fmt_time(e.modified)),
        SortKey::Created => dim(ui, fmt_time(e.created)),
        SortKey::Ext => dim(ui, e.ext.clone()),
        SortKey::Attrs => dim(ui, attrs_str(e.attrs)),
        SortKey::Status => {
            if let Some((ic, tone)) = crate::tools::status_icon(e.status) {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some(t) = crate::menuicons::icon(ui.ctx(), ic, tone) {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(14.0, 14.0))));
                }
                ui.add(Label::new(crate::i18n::saved(crate::tools::status_name(e.status))).selectable(false).truncate());
            }
        }
        SortKey::Label => {
            if let Some(c) = crate::tools::label_color(e.label).map(crate::theme::readable) {
                ui.add(Label::new(RichText::new(format!("● {}", crate::i18n::saved(crate::tools::label_name(e.label)))).color(c)).selectable(false));
            }
        }
        SortKey::Location => {
            let parent = e.path.parent().unwrap_or(Path::new(""));
            let s = match root.and_then(|r| parent.strip_prefix(r).ok()) {
                Some(rel) if rel.as_os_str().is_empty() => ".".to_string(),
                Some(rel) => format!(".\\{}", rel.display()),
                None => parent.to_string_lossy().into_owned(),
            };
            dim(ui, s);
        }
        SortKey::Name | SortKey::Manual => {}
    }
}

/// The view menu: columns, grouping, sorting, mode. Used in the table header and in the “View” menu.
pub fn view_menu(ui: &mut Ui, pi: usize, fmt: &FolderFormat, a: &mut Vec<Action>) {
    mi(ui, a, check(fmt.view == ViewMode::Details, k!("Деталі")), "Ctrl+1", Action::SetView(pi, ViewMode::Details));
    mi(ui, a, check(fmt.view == ViewMode::Thumbs, k!("Мініатюри")), "Ctrl+2", Action::SetView(pi, ViewMode::Thumbs));
    mi(ui, a, check(fmt.view == ViewMode::List, k!("Список")), "Ctrl+3", Action::SetView(pi, ViewMode::List));
    mi(ui, a, check(fmt.view == ViewMode::Tiles, k!("Плитки")), "Ctrl+4", Action::SetView(pi, ViewMode::Tiles));
    mi(ui, a, check(fmt.thumb_col, k!("Стовпець мініатюр")), "", Action::ToggleThumbCol(pi));
    mi(ui, a, check(fmt.big_icons, k!("Великі значки в «Деталях»")), "", Action::ToggleBigIcons(pi));
    if (fmt.row_scale - 1.0).abs() > 0.01 {
        mi(ui, a, crate::menuicons::raw(crate::tr!("Звичайний розмір тексту ({:.0}% → 100%)", fmt.row_scale * 100.0)), "", Action::RowScale(pi, 1.0));
    }
    crate::menuicons::submenu(ui, k!("Розмір мініатюр"), |ui| {
        for (s, n) in [(64.0, k!("Малі")), (96.0, k!("Середні")), (128.0, k!("Великі")), (192.0, k!("Дуже великі")), (256.0, k!("Величезні"))] {
            mi(ui, a, check(fmt.thumb == s, n), "", Action::ThumbSize(pi, s));
        }
    });
    ui.separator();
    columns_menus(ui, pi, fmt, a);
}

// ---------------------------------------------------------------- Thumbnails

enum Line {
    Head(usize),
    Tiles(Vec<usize>),
}

fn thumbs_grid(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx, ev: &mut Ev) {
    let ctx = ui.ctx().clone();
    let dragging = DragAndDrop::has_payload_of_type::<DragFiles>(&ctx);
    let row_vi = row_view_index(&tab.rows);
    let mode = tab.fmt.view;
    let ts = match mode {
        ViewMode::Tiles => 48.0,
        ViewMode::List => 16.0,
        _ => tab.fmt.thumb,
    };
    let tile = match mode {
        ViewMode::Tiles => vec2(270.0, 64.0),
        ViewMode::List => vec2(230.0, 24.0),
        _ => vec2(ts + 18.0, ts + 46.0),
    };
    let avail = (ui.available_width() - 14.0).max(tile.x);
    let ncols = ((avail / tile.x).floor() as usize).max(1);
    tab.grid_cols = ncols;
    let ppp = ctx.pixels_per_point();
    let px = (((ts * ppp) / 32.0).ceil() * 32.0) as u32;

    // Ctrl+wheel — thumbnail size
    if mode == ViewMode::Thumbs && ui.rect_contains_pointer(ui.max_rect()) {
        let z = ui.input(|i| i.zoom_delta());
        if (z - 1.0).abs() > 0.01 {
            cx.actions.push(Action::ThumbSize(pi, (ts * z).clamp(48.0, 320.0)));
        }
    }

    let mut lines: Vec<Line> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    for (ri, r) in tab.rows.iter().enumerate() {
        match r {
            Row::Group { .. } => {
                if !cur.is_empty() {
                    lines.push(Line::Tiles(std::mem::take(&mut cur)));
                }
                lines.push(Line::Head(ri));
            }
            Row::Item(_) => {
                cur.push(ri);
                if cur.len() == ncols {
                    lines.push(Line::Tiles(std::mem::take(&mut cur)));
                }
            }
        }
    }
    if !cur.is_empty() {
        lines.push(Line::Tiles(cur));
    }
    let heights: Vec<f32> = lines.iter().map(|l| if matches!(l, Line::Head(_)) { 28.0 } else { tile.y }).collect();
    let mut ys = Vec::with_capacity(lines.len());
    let mut y = 4.0;
    for h in &heights {
        ys.push(y);
        y += h;
    }
    let total = y + 8.0;
    let scroll_line = if tab.scroll_to_cursor {
        let row = cursor_row(tab);
        scroll_target(tab, row).and_then(|cr| lines.iter().position(|l| matches!(l, Line::Tiles(v) if v.contains(&cr))))
    } else {
        None
    };

    ScrollArea::vertical().id_salt(("thumbs", tab.uid)).auto_shrink([false; 2]).show_viewport(ui, |ui, vp| {
        ui.set_min_height(total);
        ui.set_min_width(avail);
        let origin = ui.min_rect().min;
        lasso_scroll(ui, pi);
        if let Some(li) = scroll_line {
            ui.scroll_to_rect(Rect::from_min_size(origin + vec2(0.0, ys[li]), vec2(10.0, heights[li])), None);
        }
        let painter = ui.painter().clone();
        for (li, line) in lines.iter().enumerate() {
            let (y, h) = (ys[li], heights[li]);
            if y + h < vp.min.y || y > vp.max.y {
                continue;
            }
            match line {
                Line::Head(ri) => {
                    let Row::Group { label, count, open } = &tab.rows[*ri] else { continue };
                    let rect = Rect::from_min_size(origin + vec2(4.0, y), vec2(avail - 8.0, h));
                    let r = ui.interact(rect, Id::unique(("grp", tab.uid, label)), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str()));
                    paint_group(&painter, rect, *open, label, *count, FontId::proportional(14.0));
                    if r.clicked() {
                        cx.actions.push(Action::ToggleGroup(pi, label.clone()));
                    }
                }
                Line::Tiles(items) => {
                    for (ci, ri) in items.iter().enumerate() {
                        let Row::Item(ei) = tab.rows[*ri] else { continue };
                        let e = &tab.entries[ei];
                        let vi = row_vi[*ri].unwrap_or(0);
                        let rect = Rect::from_min_size(origin + vec2(ci as f32 * tile.x, y), tile).shrink(3.0);
                        let r = ui.interact(rect, Id::unique(("tile", tab.uid, ei)), Sense::click_and_drag());
                        let sel = tab.selected.contains(&e.path);
                        // drawn by hand: without this screen readers find no files here
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, sel, &e.name));
                        if sel {
                            painter.rect_filled(rect, CornerRadius::same(4), ui.visuals().selection.bg_fill);
                        } else if r.hovered() {
                            painter.rect_filled(rect, CornerRadius::same(4), crate::theme::pal().hover);
                        }
                        if mode != ViewMode::Thumbs {
                            // list / tiles: the icon on the left, the text on the right
                            let isz = if mode == ViewMode::Tiles { 48.0 } else { 16.0 };
                            let ir = Rect::from_min_size(pos2(rect.left() + 4.0, rect.center().y - isz / 2.0), vec2(isz, isz));
                            let thumb = if mode == ViewMode::Tiles && !e.is_dir { cx.thumbs.get(&e.path, 64, mtime_key(e.modified)) } else { None };
                            match thumb {
                                Some((id, size)) => {
                                    let k = (isz / size.x.max(1.0)).min(isz / size.y.max(1.0));
                                    painter.image(id, Rect::from_center_size(ir.center(), size * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                None => {
                                    if let Some(id) = cx.icons.for_entry(&ctx, e) {
                                        painter.image(id, ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                    }
                                }
                            }
                            let color = match crate::tools::label_color(e.label).filter(|_| cx.label_style != 1).map(crate::theme::readable) {
                                Some(c) => c,
                                None if e.hidden() => hidden(),
                                None => ui.visuals().strong_text_color(),
                            };
                            let tx = ir.right() + 8.0;
                            let tw = (rect.right() - tx - 4.0).max(10.0);
                            let clip = Rect::from_min_max(pos2(tx, rect.top()), rect.max);
                            if mode == ViewMode::List {
                                painter.with_clip_rect(clip).text(pos2(tx, rect.center().y), egui::Align2::LEFT_CENTER, crate::icons::shown_name(&e.path, Some(e.attrs).filter(|_| e.is_dir).or(Some(0)), &e.name), FontId::proportional(13.5), color);
                            } else {
                                let p2 = painter.with_clip_rect(clip);
                                p2.text(pos2(tx, rect.top() + 8.0), egui::Align2::LEFT_TOP, crate::icons::shown_name(&e.path, Some(e.attrs).filter(|_| e.is_dir).or(Some(0)), &e.name), FontId::proportional(14.0), color);
                                p2.text(pos2(tx, rect.top() + 27.0), egui::Align2::LEFT_TOP, &e.type_name, FontId::proportional(12.0), dim());
                                let info = if e.is_dir {
                                    crate::model::fmt_time(e.modified)
                                } else {
                                    format!("{} · {}", crate::model::fmt_size(e.size), crate::model::fmt_time(e.modified))
                                };
                                p2.text(pos2(tx, rect.top() + 43.0), egui::Align2::LEFT_TOP, info, FontId::proportional(12.0), dim());
                                let _ = tw;
                            }
                        } else {
                        let img = Rect::from_min_size(pos2(rect.center().x - ts / 2.0, rect.top() + 6.0), vec2(ts, ts));
                        match cx.thumbs.get(&e.path, px, mtime_key(e.modified)) {
                            Some((id, size)) => {
                                let s = size / ppp;
                                let k = (ts / s.x.max(1.0)).min(ts / s.y.max(1.0));
                                let fit = Rect::from_center_size(img.center(), s * k);
                                painter.image(id, fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            None => {
                                if let Some(id) = cx.icons.for_entry(&ctx, e) {
                                    let r16 = Rect::from_center_size(img.center(), vec2(32.0, 32.0));
                                    painter.image(id, r16, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                            }
                        }
                        let color = match crate::tools::label_color(e.label).filter(|_| cx.label_style != 1).map(crate::theme::readable) {
                            Some(c) => c,
                            None if e.hidden() => hidden(),
                            None => ui.visuals().strong_text_color(),
                        };
                        let mut job = LayoutJob::simple(crate::icons::shown_name(&e.path, Some(e.attrs).filter(|_| e.is_dir).or(Some(0)), &e.name).into_owned(), FontId::proportional(13.0), color, rect.width() - 6.0);
                        job.wrap.max_rows = 2;
                        job.wrap.break_anywhere = true;
                        job.halign = Align::Center;
                        let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
                        painter.galley(pos2(rect.center().x, img.bottom() + 4.0), galley, color);
                        }
                        if dragging && e.is_dir && r.contains_pointer() {
                            painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.5_f32, accent()), StrokeKind::Inside);
                        }
                        if let Some(c) = crate::tools::label_color(e.label).filter(|_| cx.label_style != 0) {
                            painter.circle_filled(rect.left_top() + egui::vec2(10.0, 10.0), 5.0, c);
                        }
                        item_events(&r, vi, e, ev, dragging, &ctx);
                        if !dragging {
                            hover_size(&r, e, cx);
                        }
                        if cx.info_tips && !dragging {
                            info_tip(&r, e, cx);
                        }
                        if r.secondary_clicked() {
                            cx.actions.push(Action::ContextMenu(pi, MenuTarget::Selection));
                        }
                    }
                }
            }
        }
        // rubber-band selection: tiles that cross the band
        let to_c = |p: egui::Pos2| p - origin.to_vec2();
        if let Some((l, r, pos)) = lasso_track(&ctx, pi, ev.lasso_press.take(), tab, to_c) {
            let mut hits = Vec::new();
            for (li, line) in lines.iter().enumerate() {
                let Line::Tiles(items) = line else { continue };
                if ys[li] > r.max.y || ys[li] + heights[li] < r.min.y {
                    continue;
                }
                for (ci, ri) in items.iter().enumerate() {
                    let t = Rect::from_min_size(pos2(ci as f32 * tile.x, ys[li]), tile).shrink(3.0);
                    if t.intersects(r) {
                        if let Some(vi) = row_vi[*ri] {
                            hits.push(vi);
                        }
                    }
                }
            }
            lasso_apply(tab, &l, &hits, to_c(pos).y >= l.start.y);
            lasso_paint(&ctx, pi, Rect::from_two_pos(l.start + origin.to_vec2(), pos), ui.clip_rect());
        }
    });
}

// ---------------------------------------------------------------- shared

/// How long to keep the pointer on a folder for its size to start being counted.
const HOVER_SIZE_DELAY: f64 = 0.7;

/// The folder under the pointer, since when it is there and in which pass it was last seen.
type HoverAt = (std::path::PathBuf, f64, u64);

fn hover_id() -> egui::Id {
    egui::Id::unique("hover-size")
}

/// Start the hover countdown again (the user moved elsewhere, but the pointer stayed over the same folder).
pub fn restart_hover(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<HoverAt>(hover_id()));
}

/// The pointer rested on a folder — count its size in the background (0.45). A size already counted is refreshed
/// when the pointer comes back to the folder: the old number is visible until the new one is ready (0.46.1).
pub(crate) fn hover_size(r: &Response, e: &crate::model::Entry, cx: &mut Cx) {
    if !cx.hover_size || !e.is_dir || !r.hovered() {
        return;
    }
    let id = hover_id();
    let now = r.ctx.input(|i| i.time);
    // the folder is under the pointer frame after frame; a gap means the pointer was moved away, the countdown
    // starts again
    let pass = r.ctx.cumulative_pass_nr();
    let (path, since, seen): HoverAt = r.ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let same = path == e.path && pass.saturating_sub(seen) <= 1;
    r.ctx.data_mut(|d| d.insert_temp(id, (e.path.clone(), if same { since } else { now }, pass)));
    if !same {
        r.ctx.request_repaint_after(std::time::Duration::from_secs_f64(HOVER_SIZE_DELAY));
    } else if now - since >= HOVER_SIZE_DELAY {
        // once per hover: infinity means “already done”
        r.ctx.data_mut(|d| d.insert_temp(id, (e.path.clone(), f64::INFINITY, pass)));
        if !cx.sizes.is_wanted(&e.path) && cx.sizes.older(&e.path, std::time::Duration::from_secs(3)) {
            cx.actions.push(Action::HoverSize(e.path.clone()));
        }
    } else if since.is_finite() {
        r.ctx.request_repaint_after(std::time::Duration::from_secs_f64(HOVER_SIZE_DELAY - (now - since)));
    }
}

/// The hover tooltip: name, type, size, dates, attributes, a photo thumbnail.
fn info_tip(r: &Response, e: &crate::model::Entry, cx: &mut Cx) {
    if !r.hovered() {
        return;
    }
    let thumb = if crate::imaging::is_image(&e.path) { cx.thumbs.get(&e.path, 192, mtime_key(e.modified)) } else { None };
    r.clone().on_hover_ui_at_pointer(|ui| {
        ui.set_max_width(320.0);
        ui.label(RichText::new(&e.name).strong());
        if let Some((id, size)) = thumb {
            let ppp = ui.ctx().pixels_per_point();
            let s = size / ppp;
            let k = (160.0 / s.x.max(1.0)).min(160.0 / s.y.max(1.0)).min(1.0);
            ui.image(egui::load::SizedTexture::new(id, s * k));
        }
        let dim = crate::theme::pal().dim;
        let row = |ui: &mut Ui, k: &str, v: String| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).color(dim));
                ui.label(v);
            });
        };
        row(ui, crate::i18n::t("Тип:"), e.type_name.clone());
        if let Some(sz) = e.size_val() {
            row(ui, crate::i18n::t("Розмір:"), crate::model::fmt_size(sz));
        }
        row(ui, crate::i18n::t("Змінено:"), crate::model::fmt_time(e.modified));
        if e.created.is_some() {
            row(ui, crate::i18n::t("Створено:"), crate::model::fmt_time(e.created));
        }
        let a = crate::model::attrs_str(e.attrs);
        if !a.is_empty() {
            row(ui, crate::i18n::t("Атрибути:"), a);
        }
        // own lines from “File types”
        if let Some(t) = crate::filetypes::tip_for(cx.file_types, e) {
            ui.separator();
            ui.label(t);
        }
    });
}

/// The screen x coordinate of the mouse press that started the drag.
fn ui_press_x(ctx: &egui::Context) -> Option<f32> {
    ctx.input(|i| i.pointer.press_origin()).map(|p| p.x)
}

fn item_events(r: &Response, vi: usize, e: &Entry, ev: &mut Ev, dragging: bool, ctx: &egui::Context) {
    // manual sorting: the file under the pointer is the place of insertion (a line above or below the row)
    if ev.manual && dragging && r.contains_pointer() && !ctx.input(|i| i.modifiers.shift) {
        let after = ctx.pointer_hover_pos().is_some_and(|p| p.y > r.rect.center().y);
        let y = if after { r.rect.bottom() } else { r.rect.top() };
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("reorder"))).hline(r.interact_rect.x_range(), y, Stroke::new(2.5_f32, accent()));
        ev.reorder = Some((vi, after));
        if r.double_clicked() {
            ev.dbl = Some(vi);
        } else if r.clicked() {
            ev.click = Some((vi, false));
        }
        if r.drag_started() {
            ev.drag_start = Some(vi);
        }
        return;
    }
    if r.double_clicked() {
        ev.dbl = Some(vi);
    } else if r.clicked() {
        ev.click = Some((vi, false));
    }
    if r.secondary_clicked() {
        ev.click = Some((vi, true));
    }
    if r.drag_started() {
        ev.drag_start = Some(vi);
    }
    if dragging && e.is_dir && r.contains_pointer() {
        ev.drop_dir = Some(e.path.clone());
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("drop-hl"))).rect_stroke(
            // the part in view: a row may be wider than the pane, and the frame went over the other one
            r.interact_rect,
            CornerRadius::same(2),
            Stroke::new(1.5_f32, accent()),
            StrokeKind::Inside,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx, dir: &Path, ev: Ev, bg: Response, search: bool, drop_to: Option<&Path>) {
    let ctx = ui.ctx().clone();
    let mods = ctx.input(|i| i.modifiers);
    if let Some((vi, secondary)) = ev.click {
        // a slow double click (as in Explorer): a click on the file that is already the only selected one
        let path = tab.entries[tab.view[vi]].path.clone();
        let was_sole = tab.selected.len() == 1 && tab.selected.contains(&path) && tab.cursor.as_ref() == Some(&path);
        tab.slow_rename = (cx.slow_rename && !cx.power && !secondary && was_sole && mods.is_none() && cx.active == pi && tab.rename.is_none() && !tab.loc.is_virtual())
            .then(|| (path, std::time::Instant::now()));
        // Power mode: a plain click adds to/removes from the selection, like Ctrl+click
        let mods = if cx.power && !mods.shift && !mods.ctrl { Modifiers { ctrl: true, ..mods } } else { mods };
        click_select(tab, vi, mods, secondary);
    }
    if ev.dbl.is_some() || ctx.input(|i| i.pointer.is_decidedly_dragging()) {
        tab.slow_rename = None;
    }
    if let Some((p, t)) = tab.slow_rename.clone() {
        let wait = std::time::Duration::from_millis(550);
        if t.elapsed() >= wait {
            tab.slow_rename = None;
            if tab.selected.len() == 1 && tab.selected.contains(&p) && !*cx.text_focus {
                cx.actions.push(Action::StartRename);
                ctx.request_repaint();
            }
        } else {
            ctx.request_repaint_after(wait - t.elapsed());
        }
    }
    if let Some(vi) = ev.dbl {
        let e = &tab.entries[tab.view[vi]];
        cx.actions.push(Action::Open(pi, e.path.clone(), e.is_dir));
    }
    if let Some(vi) = ev.drag_start {
        let path = tab.entries[tab.view[vi]].path.clone();
        if !tab.selected.contains(&path) {
            click_select(tab, vi, Modifiers::NONE, false);
        }
        let right = ctx.input(|i| if i.pointer.secondary_down() { i.pointer.press_origin() } else { None });
        DragAndDrop::set_payload(&ctx, DragFiles { from: pi, paths: tab.selection(), right });
    }
    let dragging = DragAndDrop::has_payload_of_type::<DragFiles>(&ctx);
    // a spring folder: hold files over a folder — it opens
    if dragging && !ctx.input(|i| i.pointer.any_released()) {
        if let Some(d) = &ev.drop_dir {
            if crate::app::spring_hover(&ctx, crate::app::spring_key(("list", pi, d))) {
                // a folder on a server is not local: open it as with a double click
                cx.actions.push(if crate::ftp::is_ftp_path(d) { Action::Open(pi, d.clone(), true) } else { Action::Navigate(pi, Loc::Dir(d.clone())) });
            }
        }
    }
    // the pane of an FTP/SFTP/WebDAV server is virtual, but files can be dropped into it (uploading)
    let drop_root = if search { drop_to } else { Some(dir) };
    if let Some(root) = drop_root.filter(|_| dragging && ev.reorder.is_none() && ui.rect_contains_pointer(ui.max_rect())) {
        if let Some(pl) = DragAndDrop::payload::<DragFiles>(&ctx) {
            let target = ev.drop_dir.as_deref().unwrap_or(root);
            if !pl.paths.iter().any(|p| p == target) && (pl.from != pi || ev.drop_dir.is_some()) {
                pl.over(&ctx, target);
            }
        }
    }
    if let Some(root) = drop_root.filter(|_| dragging && ctx.input(|i| i.pointer.any_released()) && ui.rect_contains_pointer(ui.max_rect())) {
        if let Some(pl) = DragAndDrop::take_payload::<DragFiles>(&ctx) {
            // manual sorting in the same tab — change the order instead of copying
            if let (true, Some((vi, after))) = (pl.from == pi && pl.right.is_none(), ev.reorder) {
                let target = tab.entries[tab.view[vi]].name.clone();
                let names: Vec<String> = pl.paths.iter().filter(|p| p.parent() == Some(dir)).filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
                tab.manual_move(&names, &target, after);
                cx.actions.push(Action::SaveManualOrder(dir.to_path_buf(), tab.manual.clone()));
                return;
            }
            let target = ev.drop_dir.clone().unwrap_or_else(|| root.to_path_buf());
            // the right button works inside the same folder too (a copy, a shortcut), but not after a shaky click
            let moved = pl.right.zip(ctx.pointer_interact_pos()).is_some_and(|(a, b)| a.distance(b) > 16.0);
            if !pl.paths.contains(&target) && (pl.from != pi || ev.drop_dir.is_some() || moved) {
                cx.actions.extend(pl.drop_into(&target, ctx.input(|i| i.modifiers)));
            }
        }
    }
    if bg.clicked() && cx.empty_dbl_up {
        // egui counts clicks by time and place alone: the first of the two may have closed a menu over the list, or
        // opened a folder. Both have to be on an empty spot of this list
        let (id, now) = (bg.id.with(("empty-click", ctx.viewport_id())), ctx.input(|i| i.time));
        let empty = bg.interact_pointer_pos().is_some_and(|p| !ev.heads.iter().any(|h| h.contains(p.y)));
        let before = ctx.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id, f64::MIN), if empty { now } else { f64::MIN }));
        if bg.double_clicked() && empty && now - before < 0.6 {
            cx.actions.push(Action::Up(pi));
        }
    }
    if bg.clicked() {
        tab.selected.clear();
        // the cursor too: otherwise an invisible “current” item stayed the target of Del, F2 and the toolbar buttons
        tab.cursor = None;
    }
    if bg.secondary_clicked() {
        let target = if search { MenuTarget::VirtualBg } else { MenuTarget::Background(dir.to_path_buf()) };
        cx.actions.push(Action::ContextMenu(pi, target));
    }
}

pub fn click_select(tab: &mut Tab, vi: usize, m: Modifiers, secondary: bool) {
    let path = tab.entries[tab.view[vi]].path.clone();
    if secondary {
        if !tab.selected.contains(&path) {
            tab.selected = [path.clone()].into();
            tab.anchor = Some(path.clone());
        }
    } else if m.ctrl {
        if !tab.selected.remove(&path) {
            tab.selected.insert(path.clone());
        }
        tab.anchor = Some(path.clone());
    } else if m.shift {
        let ai = tab
            .anchor
            .as_ref()
            .and_then(|a| tab.view.iter().position(|&i| &tab.entries[i].path == a))
            .unwrap_or(vi);
        let (a, b) = (ai.min(vi), ai.max(vi));
        tab.selected = (a..=b).map(|k| tab.entries[tab.view[k]].path.clone()).collect();
    } else {
        tab.selected = [path.clone()].into();
        tab.anchor = Some(path.clone());
    }
    tab.cursor = Some(path);
}

/// The submenus “Label”, “Collection”, “Tools” for the selected files.
pub fn file_tools_menu(ui: &mut Ui, a: &mut Vec<Action>, colls: &[String], in_coll: bool, e: Option<&Entry>) {
    crate::menuicons::submenu(ui, k!("Мітка"), |ui| {
        for (i, (n, c)) in crate::tools::labels().iter().enumerate() {
            if ui.add(Button::new(RichText::new(format!("●  {}", crate::i18n::saved(n))).color(crate::theme::readable(*c)))).clicked() {
                a.push(Action::SetLabel(i as u8 + 1));
                ui.close();
            }
        }
        ui.separator();
        mi(ui, a, k!("Без мітки"), "", Action::SetLabel(0));
    });
    crate::menuicons::submenu(ui, k!("Значок стану"), |ui| {
        for (i, (g, n)) in crate::tools::STATUSES.iter().enumerate() {
            let tex = crate::menuicons::icon(ui.ctx(), g, crate::tools::STATUS_TONES[i]);
            if crate::menuicons::item(ui, true, tex, *n, "").clicked() {
                a.push(Action::SetStatus(i as u8 + 1));
                ui.close();
            }
        }
        ui.separator();
        mi(ui, a, k!("Без значка"), "", Action::SetStatus(0));
    });
    crate::menuicons::submenu(ui, k!("Колекція"), |ui| {
        for n in colls {
            mi(ui, a, crate::menuicons::raw(crate::tr!("📚 Додати до «{n}»", n)), "", Action::AddToCollection(n.clone()));
        }
        mi(ui, a, k!("➕ Нова колекція з вибраних…"), "", Action::NewCollection(true));
        if in_coll {
            ui.separator();
            mi(ui, a, k!("Прибрати з колекції"), "Del", Action::RemoveFromCollection);
        }
    });
    crate::menuicons::submenu(ui, k!("Інструменти"), |ui| {
        mi(ui, a, k!("Атрибути й дати…"), "", Action::OpenAttrs);
        crate::menuicons::submenu(ui, k!("Створити посилання (в іншій панелі)"), |ui| {
            for k in [crate::tools::LinkKind::Shortcut, crate::tools::LinkKind::Hard, crate::tools::LinkKind::Symbolic, crate::tools::LinkKind::Junction] {
                mi(ui, a, crate::menuicons::raw(k.title()), "", Action::MakeLink(k));
            }
        });
        if let Some(e) = e.filter(|e| !e.is_dir) {
            mi(ui, a, k!("Розбити файл на частини…"), "", Action::StartSplit);
            if crate::tools::is_part(&e.path) {
                mi(ui, a, k!("Об'єднати частини"), "", Action::JoinParts);
            }
        }
    });
}

/// A group caption (0.44.4): a light strip over the whole width of the row instead of a thin line; the arrow and the
/// name in the accent colour, the number dimmer. Shared by “Details”, tiles and “This PC”.
pub fn paint_group(p: &egui::Painter, rect: Rect, open: bool, label: &str, count: usize, font: FontId) {
    let band = rect.shrink2(vec2(0.0, 2.5));
    // under the pointer the strip itself gets brighter: the grey background of the table row looked like a frame
    // around it (0.47.1)
    let hover = p.ctx().rect_contains_pointer(p.layer_id(), band.intersect(p.clip_rect()));
    p.rect_filled(band, 5.0, accent().gamma_multiply(if hover { 0.24 } else { 0.12 }));
    let y = band.center().y;
    let g = p.text(egui::pos2(band.left() + 8.0, y), egui::Align2::LEFT_CENTER, format!("{} {label}", if open { "⏷" } else { "⏵" }), font.clone(), accent());
    p.text(egui::pos2(g.right() + 8.0, y), egui::Align2::LEFT_CENTER, count.to_string(), font, crate::app::dim());
}
