//! The file pane: navigation row, breadcrumbs, tabs, status line, “This PC”. The content of a folder is drawn by
//! list.rs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, vec2, Align, Button, Color32, CornerRadius, Frame, Id, Key, Label, Layout, Margin,
    Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
};

use crate::app::{check, mi, nav_btn, Action, accent, BAR_RED, dim};
use crate::format::FolderFormat;
use egui_extras::{Column, TableBuilder};
use crate::icons::Icons;
use crate::model::{fmt_size, list_subdirs_bg, plural, Entry, SortKey};
use crate::pane::{Loc, Pane, Tab};
use crate::sizes::DirSizes;
use crate::thumbs::Thumbs;
use crate::win::{DriveInfo, DriveKind};


pub struct Cx<'a> {
    pub icons: &'a mut Icons,
    pub thumbs: &'a mut Thumbs,
    pub sizes: &'a DirSizes,
    pub drives: &'a [DriveInfo],
    pub actions: &'a mut Vec<Action>,
    pub active: usize,
    pub dual: bool,
    pub hover: &'a mut Option<usize>,
    pub text_focus: &'a mut bool,
    /// Rectangles of the panes (for the quick-search hint while typing).
    pub rects: &'a mut [Rect; 2],
    /// The current tab is a collection (set in pane_ui).
    pub in_coll: bool,
    /// The move animation for each pane: (progress 0…1 with easing, direction −1/0/1, progress of the drive bars).
    pub anim: [(f32, f32, f32); 2],
    /// Show tooltips when hovering over files.
    pub info_tips: bool,
    /// Count the size of the folder under the pointer.
    pub hover_size: bool,
    /// Checkbox mode (ticks for selecting).
    pub checkboxes: bool,
    /// Values of additional columns that are not there yet: (path, column) — App passes them to `ColLoader`.
    pub col_req: &'a mut Vec<(PathBuf, SortKey, (u64, Option<std::time::SystemTime>))>,
    /// How to show labels (see NavPrefs::label_style).
    pub label_style: u8,
    pub slow_rename: bool,
    /// A double click on an empty spot of the file list goes up one level (`NavPrefs::empty_dbl_up`).
    pub empty_dbl_up: bool,
    /// A click on an icon: expand a folder in place, open a file (`NavPrefs::list_icon_click`).
    pub icon_click: bool,
    /// List font: size (%) and monospaced.
    pub list_font: u32,
    pub list_mono: bool,
    pub list_bright: bool,
    /// Power mode (a click does not clear the selection).
    pub power: bool,
    /// Drive buttons above the list; the panes are linked (browsed together).
    pub drive_buttons: bool,
    /// “This PC”: expand drives in place (`NavPrefs::pc_expand`).
    pub pc_expand: bool,
    /// “This PC”: percentages on the bars (`NavPrefs::bar_percent`).
    pub bar_percent: bool,
    /// Show hidden files (for expanded drives).
    pub show_hidden: bool,
    /// File types (own tooltip lines).
    pub file_types: &'a [crate::filetypes::FileType],
    /// The tab strip above the list.
    pub tabs_top: bool,
    /// Two-level tab stacks (0.46.30).
    pub tab_stacks: bool,
    /// “✕” on tabs and “+” right after the last one (`NavPrefs::tab_close_btn`, `tab_plus_near`).
    pub tab_close_btn: bool,
    pub tab_plus_near: bool,
    /// Names of the saved tab groups (the tab menu).
    pub tab_groups: &'a [String],
}

pub fn pane_ui(ui: &mut Ui, pi: usize, pane: &mut Pane, cx: &mut Cx) {
    let rect = ui.max_rect();
    cx.rects[pi] = rect;
    if ui.rect_contains_pointer(rect) {
        *cx.hover = Some(pi);
        if ui.input(|i| i.pointer.any_pressed()) && cx.active != pi {
            cx.actions.push(Action::Activate(pi));
        }
    }
    let is_active = cx.active == pi;
    let pl = crate::theme::pal();
    let head = if is_active && cx.dual { pl.head_active } else { pl.head };

    egui::Panel::top(Id::unique(("nav", pi)))
        .frame(Frame::default().fill(head).inner_margin(Margin::symmetric(4, 3)))
        .show(ui, |ui| nav_bar(ui, pi, pane.tab_mut(), cx));
    if cx.drive_buttons {
        egui::Panel::top(Id::unique(("drives", pi)))
            .frame(Frame::default().fill(head).inner_margin(Margin { left: 4, right: 4, top: 0, bottom: 4 }))
            .show(ui, |ui| drive_bar(ui, pi, pane.tab(), cx));
    }

    if cx.tabs_top {
        // the tabs above the list, the status line stays at the bottom
        egui::Panel::top(Id::unique(("tabs-top", pi)))
            .frame(Frame::default().fill(pl.tabs).inner_margin(Margin::symmetric(4, 2)))
            .show(ui, |ui| tabs_bar(ui, pi, pane, cx));
        egui::Panel::bottom(Id::unique(("tabs", pi)))
            .frame(Frame::default().fill(pl.tabs).inner_margin(Margin::symmetric(4, 2)))
            .show(ui, |ui| status_line(ui, pane.tab(), cx));
    } else {
        egui::Panel::bottom(Id::unique(("tabs", pi)))
            .frame(Frame::default().fill(pl.tabs).inner_margin(Margin::symmetric(4, 2)))
            .show(ui, |ui| {
                tabs_bar(ui, pi, pane, cx);
                status_line(ui, pane.tab(), cx);
            });
    }

    egui::CentralPanel::default().frame(Frame::default().fill(pl.list_bg)).show(ui, |ui| {
        // the custom theme's background photo — under the rows
        crate::backdrop::paint(ui, pi, ui.max_rect());
        // the opening animation: the content slides in from the side and fades in
        let (t, dir, _) = cx.anim[pi];
        let full = ui.max_rect();
        let dx = (1.0 - t) * 36.0 * dir;
        if t < 1.0 {
            ui.multiply_opacity(0.15 + 0.85 * t);
        }
        // the content only shrinks inside the pane instead of shifting beyond it: otherwise the left (resizable)
        // panel grows to the content and stays wider
        let dy = (1.0 - t) * if dir == 0.0 { 10.0 } else { 0.0 };
        let mut inner = full;
        if dx > 0.0 {
            inner.min.x += dx;
        } else {
            inner.max.x += dx;
        }
        inner.min.y += dy;
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_clip_rect(full);
        let tab = pane.tab_mut();
        match tab.loc.clone() {
            Loc::ThisPc => drives_view(ui, pi, tab, cx),
            Loc::Search(s, _) => {
                cx.in_coll = false;
                crate::list::list_view(ui, pi, tab, cx, &s.root, true, None)
            }
            Loc::Collection(_) => {
                cx.in_coll = true;
                crate::list::list_view(ui, pi, tab, cx, Path::new(""), true, None);
                cx.in_coll = false;
            }
            Loc::Archive(z, _) => {
                if let Some(e) = &tab.error {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        if e == crate::pane::READING.t() {
                            busy(ui, tab.uid, e);
                        } else {
                            let locked = *e == crate::arckey::need() || *e == crate::arckey::wrong();
                            ui.colored_label(crate::theme::pal().error, format!("⚠ {e}"));
                            ui.add_space(6.0);
                            if locked && ui.button(crate::i18n::t("Ввести пароль…")).clicked() {
                                cx.actions.push(Action::ArcKey(z.clone(), None));
                            }
                            if ui.button(crate::i18n::t("Відкрити в архіваторі")).clicked() {
                                cx.actions.push(Action::OpenArchiver(z.clone()));
                            }
                        }
                    });
                } else {
                    // some files open only with a password
                    if crate::arckey::asks(&z) {
                        egui::Frame::default().fill(crate::theme::pal().toolbar).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width(ui.available_width());
                                crate::app::dialog_style(ui);
                                if ui.button(crate::i18n::t("Ввести пароль…")).clicked() {
                                    cx.actions.push(Action::ArcKey(z.clone(), None));
                                }
                                ui.add(egui::Label::new(crate::i18n::t("Файли в цьому архіві зашифровано.")).truncate());
                            });
                        });
                    }
                    // (the list takes all of its place for clicks beside the files: the line above it is not a part of that)
                    let rest = ui.available_rect_before_wrap();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| crate::list::list_view(ui, pi, tab, cx, z.parent().unwrap_or(Path::new("")), true, None)).inner
                }
            }
            Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => {
                match tab.error.clone() {
                    Some(e) if e == crate::ftp::LOADING.t() || e == crate::pane::READING.t() => {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| busy(ui, tab.uid, &e));
                    }
                    Some(e) => {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.colored_label(crate::theme::pal().error, format!("⚠ {e}"));
                            if ui.button(crate::i18n::t("Спробувати ще раз")).clicked() {
                                cx.actions.push(Action::Refresh(pi));
                            }
                        });
                    }
                    None => {
                        let srv = match &tab.loc {
                            Loc::Ftp(b, path) => Some(PathBuf::from(format!("{b}{path}"))),
                            _ => None,
                        };
                        crate::list::list_view(ui, pi, tab, cx, Path::new(""), true, srv.as_deref())
                    }
                }
            }
            Loc::Dir(dir) => {
                if let Some(e) = tab.error.as_deref().filter(|e| *e == crate::ftp::LOADING.t() || *e == crate::pane::READING.t()) {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| busy(ui, tab.uid, e));
                } else if let Some(e) = &tab.error {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.colored_label(crate::theme::pal().error, crate::tr!("⚠ Не вдалося відкрити теку\n{e}", e));
                        if crate::win::net_login_needed(&dir) && ui.button(crate::i18n::t("Увійти на сервер…")).clicked() {
                            cx.actions.push(Action::NetLogin(pi));
                        }
                        if ui.button(crate::i18n::t("Спробувати ще раз")).clicked() {
                            cx.actions.push(Action::Refresh(pi));
                        }
                    });
                } else {
                    crate::list::list_view(ui, pi, tab, cx, &dir, false, None);
                }
            }
        }
    });
    });

    if is_active && cx.dual {
        ui.painter().hline(rect.x_range(), rect.top() + 1.0, Stroke::new(2.0_f32, crate::theme::active_mark()));
    }
}

/// Drive buttons: a click — go to the root of the drive, a right click — the drive menu.
fn drive_bar(ui: &mut Ui, pi: usize, tab: &Tab, cx: &mut Cx) {
    let cur = tab.loc.dir().and_then(|d| d.components().next()).map(|c| c.as_os_str().to_string_lossy().to_uppercase());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for d in cx.drives {
            let letter = d.root.to_string_lossy().trim_end_matches('\\').to_uppercase();
            let on = cur.as_deref() == Some(letter.as_str());
            let used = if d.total > 0 { 1.0 - d.free as f32 / d.total as f32 } else { 0.0 };
            let tip = crate::tr!("{} — вільно {} з {}", d.name, crate::model::fmt_size(d.free), crate::model::fmt_size(d.total));
            let (rect, r) = ui.allocate_exact_size(vec2(42.0, 24.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &letter));
            if ui.is_rect_visible(rect) {
                let pl = crate::theme::pal();
                let (fill, line) = match (on, r.hovered()) {
                    (true, _) => (pl.selection, accent()),
                    (_, true) => (pl.button.lerp_to_gamma(pl.text, 0.10), pl.line.lerp_to_gamma(pl.text, 0.25)),
                    _ => (pl.button, pl.line),
                };
                let p = ui.painter();
                p.rect(rect, 5.0, fill, Stroke::new(1.0_f32, line), StrokeKind::Inside);
                // the letter in the middle, under it the whole track with the used part
                let bar = d.total > 0;
                let mid = rect.center() - vec2(0.0, if bar { 2.5 } else { 0.0 });
                p.text(mid, egui::Align2::CENTER_CENTER, &letter, egui::FontId::proportional(13.0), pl.text);
                if bar {
                    let track = egui::Rect::from_min_max(egui::pos2(rect.left() + 7.0, rect.bottom() - 6.0), egui::pos2(rect.right() - 7.0, rect.bottom() - 3.0));
                    p.rect_filled(track, 1.5, fill.lerp_to_gamma(pl.text, 0.22));
                    let mut full = track;
                    full.set_width((track.width() * used.clamp(0.0, 1.0)).max(3.0));
                    p.rect_filled(full, 1.5, if used >= 0.88 { BAR_RED } else { accent() });
                }
            }
            let r = r.on_hover_text(tip);
            if r.clicked() {
                cx.actions.push(Action::Navigate(pi, Loc::Dir(d.root.clone())));
            }
            if r.secondary_clicked() {
                cx.actions.push(Action::ContextMenu(pi, crate::ctxmenu::MenuTarget::Drive(d.root.clone())));
            }
        }
    });
}

fn nav_bar(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx) {
    // a row of a constant height with alignment in the middle: in a plain `horizontal` the first buttons stayed at
    // the top, because the row grew after them (due to the taller path field)
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if nav_btn(ui, "⬅", crate::i18n::t("Назад (Alt+←)"), !tab.back.is_empty()) {
            cx.actions.push(Action::Back(pi));
        }
        if nav_btn(ui, "➡", crate::i18n::t("Вперед (Alt+→)"), !tab.fwd.is_empty()) {
            cx.actions.push(Action::Fwd(pi));
        }
        if nav_btn(ui, "⬆", crate::i18n::t("Вгору (Backspace)"), tab.loc.parent().is_some()) {
            cx.actions.push(Action::Up(pi));
        }
        if nav_btn(ui, "🔄", if tab.loc.is_search() { crate::i18n::t("Шукати знову (F5)") } else { crate::i18n::t("Оновити (F5)") }, true) {
            cx.actions.push(Action::Refresh(pi));
        }
        if nav_btn(ui, "🏠", crate::i18n::t("Додому (налаштовується: Налаштування → Запуск і навігація)"), true) {
            cx.actions.push(Action::Home(pi));
        }
        if let (Loc::Search(_, id), Some(si)) = (&tab.loc, &tab.search) {
            if si.running && ui.add(crate::menuicons::gbutton_c(ui, k!("⏹ Зупинити"), Some(BAR_RED)).frame(false)).clicked() {
                cx.actions.push(Action::StopSearch(*id));
            }
        }
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // buttons of the pane: close, swap, show this folder in the other pane
            // in a narrow pane the address goes first: with these buttons it lay over “Home”, and they were not seen either.
            // The same is in the menu “Panes”
            if cx.dual && ui.available_width() > 200.0 {
                ui.spacing_mut().item_spacing.x = 1.0;
                if pane_btn(ui, "x", crate::i18n::t("Закрити цю панель (лишити одну)")) {
                    cx.actions.push(Action::ClosePane(pi));
                }
                if pane_btn(ui, "arrow-left-right", crate::i18n::t("Поміняти панелі місцями")) {
                    cx.actions.push(Action::SwapPanes);
                }
                let (ic, side) = if pi == 0 { ("arrow-right-to-line", crate::i18n::t("правій")) } else { ("arrow-left-to-line", crate::i18n::t("лівій")) };
                if pane_btn(ui, ic, &crate::tr!("Показати цю теку в {side} панелі", side)) {
                    cx.actions.push(Action::Navigate(1 - pi, tab.loc.clone()));
                }
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| path_bar(ui, pi, tab, cx));
        });
    });
}

/// A small button with a Lucide icon in the path bar.
fn pane_btn(ui: &mut Ui, icon: &'static str, tip: &str) -> bool {
    let b = match crate::menuicons::icon(ui.ctx(), icon, crate::menuicons::Tone::Text) {
        Some(t) => Button::image(egui::Image::new(egui::load::SizedTexture::new(t, vec2(17.0, 17.0)))),
        None => Button::new("?"),
    };
    ui.add(b.frame(false).min_size(vec2(26.0, 26.0))).on_hover_text(tip).clicked()
}

fn path_bar(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx) {
    let pl = crate::theme::pal();
    let h = 26.0;
    // the path bar of the active pane is filled with the accent colour, the text is white
    let active = cx.active == pi && tab.path_edit.is_none();
    let fill = if active { pl.path_active } else { pl.list_bg };
    // on a light field (a custom theme) — black text and dark translucent shades
    let f = pl.path_active;
    let light = (f.r() as u32 * 299 + f.g() as u32 * 587 + f.b() as u32 * 114) / 1000 > 150;
    let ink = |a: u8| if light { Color32::from_black_alpha(a) } else { Color32::from_white_alpha(a) };
    let txt = if active { if light { Color32::BLACK } else { Color32::WHITE } } else { pl.text };
    let sep = if active { ink(190) } else { dim() };
    let ghost_c = if active { ink(120) } else { pl.hidden };
    let hov_fill = if active { ink(38) } else { pl.hover };
    let hov_line = if active { ink(110) } else { pl.line };
    let frame = Frame::default()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, if tab.path_edit.is_some() { pl.accent } else if active { crate::theme::active_mark() } else { pl.line }))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(4, 0));
    frame.show(ui, |ui| {
        ui.set_min_height(h);
        ui.set_width(ui.available_width());
        if let Some(text) = &mut tab.path_edit {
            let out = TextEdit::singleline(text)
                .id(Id::unique(("pathedit", pi)))
                .frame(egui::Frame::NONE)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(ui.available_width())
                .show(ui);
            let r = out.response.clone();
            if tab.focus_path_edit {
                r.request_focus();
                *cx.text_focus = true;
                tab.focus_path_edit = false;
                // select the whole path, so that newly typed text replaces it
                let mut st = out.state.clone();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(text.chars().count()),
                )));
                st.store(ui.ctx(), r.id);
            }
            if r.has_focus() {
                *cx.text_focus = true;
            }
            if r.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    cx.actions.push(Action::GoPath(pi, text.clone()));
                }
                tab.path_edit = None;
            }
            return;
        }
        let (mut segs, ghost) = crumbs(tab);
        // “This PC” is the root the “Home” button leads to: in the bar only when it is this very place (0.44.2)
        if segs.len() > 1 && matches!(segs[0].1, Loc::ThisPc) {
            segs.remove(0);
        }
        // parts of the path and arrows — without a background; a frame with a highlight only on hover
        {
            let v = ui.visuals_mut();
            for w in [&mut v.widgets.inactive, &mut v.widgets.noninteractive] {
                w.weak_bg_fill = Color32::TRANSPARENT;
                w.bg_fill = Color32::TRANSPARENT;
                w.bg_stroke = Stroke::NONE;
                w.fg_stroke.color = txt;
            }
            for w in [&mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                w.weak_bg_fill = hov_fill;
                w.bg_fill = hov_fill;
                w.bg_stroke = Stroke::new(1.0_f32, hov_line);
                w.fg_stroke.color = txt;
                w.expansion = 0.0;
            }
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // icon of the place
            let ic = match &tab.loc {
                Loc::Dir(p) => cx.icons.real(ui.ctx(), p),
                Loc::Archive(z, _) => cx.icons.real(ui.ctx(), z),
                _ => None,
            };
            if ic.is_some() {
                crate::app::icon(ui, ic);
            } else {
                let g = match &tab.loc {
                    Loc::ThisPc => "🖥",
                    Loc::Ftp(..) => "🌐",
                    Loc::Search(..) => "🔎",
                    Loc::Collection(_) => "📚",
                    _ => "📁",
                };
                let c = ui.visuals().widgets.inactive.fg_stroke.color;
                if let Some(im) = crate::menuicons::gimage(ui.ctx(), g, c, 15.0) {
                    ui.add(im);
                }
            }
            ui.add_space(4.0);
            // an empty spot always stays on the right (≥ 56 points): a click there edits the path
            let maxw = (ui.available_width() - 26.0 - 56.0).max(40.0);
            ScrollArea::horizontal()
                .id_salt(("crumbs", pi))
                .max_width(maxw)
                // do not press to the right with a trail: otherwise the grey tail pushes the current folder (“This
                // PC”) over the edge
                .stick_to_right(ghost.is_empty())
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
                        let mut last_left = 0.0_f32;
                        for (name, loc) in &segs {
                            last_left = ui.cursor().left();
                            let r = ui
                                .add(Button::new(RichText::new(name).color(txt)).min_size(egui::vec2(0.0, h - 4.0)))
                                .on_hover_text(crate::i18n::t("Клік — перейти; середня кнопка — у новій вкладці; права — меню"));
                            if r.secondary_clicked() && *loc != Loc::ThisPc {
                                cx.actions.push(Action::ContextMenu(pi, crate::ctxmenu::MenuTarget::Crumb(loc.clone())));
                            }
                            if r.clicked() {
                                cx.actions.push(Action::Navigate(pi, loc.clone()));
                            }
                            if r.middle_clicked() {
                                cx.actions.push(Action::NewTab(pi, loc.clone()));
                            }
                            // the arrow — a wider hover area; a submenu of subfolders
                            ui.scope(|ui| {
                                ui.spacing_mut().button_padding = egui::vec2(3.0, 3.0);
                                ui.menu_button(RichText::new("›").color(sep), |ui| {
                                    restore_menu_visuals(ui);
                                    crumb_menu(ui, pi, loc, cx)
                                })
                                .response
                                .on_hover_text(crate::i18n::t("Підтеки"));
                            });
                        }
                        // the “future” path from the Forward history — in grey italics
                        for (name, loc) in &ghost {
                            let r = ui.add(Button::new(RichText::new(name).italics().color(ghost_c)).min_size(egui::vec2(0.0, h - 4.0)));
                            if r.clicked() {
                                cx.actions.push(Action::Navigate(pi, loc.clone()));
                            }
                            if r.secondary_clicked() {
                                cx.actions.push(Action::ContextMenu(pi, crate::ctxmenu::MenuTarget::Crumb(loc.clone())));
                            }
                            ui.add_space(2.0);
                            ui.label(RichText::new("›").color(ghost_c));
                            ui.add_space(2.0);
                        }
                        if !ghost.is_empty() {
                            // the current folder is visible and as much of the trail after it as fits — only when
                            // the path, trail or width has changed: asking every frame for a place the area cannot
                            // reach (the offset is clamped back) gave continuous frames and ≈ 70 % of a core
                            // (0.46.16)
                            use std::hash::{Hash, Hasher};
                            let mut hs = std::collections::hash_map::DefaultHasher::new();
                            segs.iter().chain(ghost.iter()).for_each(|(n, _)| n.hash(&mut hs));
                            (maxw as i32).hash(&mut hs);
                            let key = hs.finish();
                            let kid = egui::Id::unique(("crumbs-scrolled", pi));
                            if ui.ctx().data(|d| d.get_temp::<u64>(kid)) != Some(key) {
                                ui.ctx().data_mut(|d| d.insert_temp(kid, key));
                                let m = ui.min_rect();
                                let r = Rect::from_x_y_ranges(last_left..=m.right().min(last_left + maxw * 0.4), m.y_range());
                                ui.scroll_to_rect(r, None);
                            }
                        }
                    });
                });
            // an empty spot of the field — go to editing the path
            let rest_w = (ui.available_width() - 22.0).max(0.0);
            let (_, resp) = ui.allocate_exact_size(egui::vec2(rest_w, h), Sense::click());
            if resp.clicked() {
                cx.actions.push(Action::EditPath(pi));
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            // folder history
            ui.menu_button(RichText::new("▾").color(sep), |ui| {
                restore_menu_visuals(ui);
                history_menu(ui, pi, tab, cx)
            })
            .response
            .on_hover_text(crate::i18n::t("Історія тек"));
        });
    });
}

/// A menu from the arrows of the path bar — with the ordinary look (the path bar changes the button styles).
fn restore_menu_visuals(ui: &mut Ui) {
    let v = ui.ctx().global_style().visuals.clone();
    *ui.visuals_mut() = v;
}

/// Parts of the path (name, where it leads) and “ghost” parts from the Forward history.
fn crumbs(tab: &Tab) -> (Vec<(String, Loc)>, Vec<(String, Loc)>) {
    let mut segs: Vec<(String, Loc)> = vec![(crate::i18n::t("Цей ПК").into(), Loc::ThisPc)];
    let base = match &tab.loc {
        Loc::Dir(p) => Some(p.clone()),
        Loc::Search(s, _) => Some(s.root.clone()),
        Loc::Archive(z, _) => z.parent().map(Path::to_path_buf),
        Loc::ThisPc | Loc::Collection(_) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => None,
    };
    let name_of = |a: &Path| {
        a.file_name()
            .map(|n| crate::icons::shown_name(a, None, &n.to_string_lossy()).into_owned())
            .unwrap_or_else(|| a.to_string_lossy().trim_end_matches('\\').to_string())
    };
    if let Some(p) = &base {
        let anc: Vec<&Path> = p.ancestors().collect();
        for a in anc.into_iter().rev() {
            segs.push((name_of(a), Loc::Dir(a.to_path_buf())));
        }
    }
    match &tab.loc {
        Loc::Archive(z, inner) => {
            segs.push((name_of(z), Loc::Archive(z.clone(), String::new())));
            let mut acc = String::new();
            for part in inner.split('/').filter(|s| !s.is_empty()) {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(part);
                segs.push((part.to_string(), Loc::Archive(z.clone(), acc.clone())));
            }
        }
        Loc::Ftp(b, p) => {
            segs.clear();
            segs.push((crate::ftp::strip_scheme(b).to_string(), Loc::Ftp(b.clone(), "/".into())));
            let mut acc = String::new();
            for part in p.split('/').filter(|s| !s.is_empty()) {
                acc.push('/');
                acc.push_str(part);
                segs.push((part.to_string(), Loc::Ftp(b.clone(), acc.clone())));
            }
        }
        l if l.is_virtual() => segs.push((tab.loc.title(), tab.loc.clone())),
        _ => {}
    }
    let mut ghost = Vec::new();
    let cur: Option<PathBuf> = match &tab.loc {
        Loc::Dir(p) => Some(p.clone()),
        Loc::ThisPc => None,
        _ => return (segs, ghost),
    };
    // the trail: the deepest folder visited on this path, otherwise — the Forward chain
    let mut best: Option<&PathBuf> = tab.trail.as_ref().filter(|t| match &cur {
        Some(c) => t.starts_with(c) && *t != c,
        None => true,
    });
    if best.is_none() {
        for l in tab.fwd.iter().rev() {
            match (l, &cur) {
                (Loc::Dir(f), Some(c)) if f.starts_with(c) && f != c => best = Some(f),
                (Loc::Dir(f), None) => best = Some(f),
                _ => break,
            }
        }
    }
    if let Some(f) = best {
        let targets: Vec<&Path> = match &cur {
            Some(c) if f.starts_with(c) && f != c => {
                let mut v: Vec<&Path> = f.ancestors().take_while(|a| a != c).collect();
                v.reverse();
                v
            }
            None => {
                let mut v: Vec<&Path> = f.ancestors().collect();
                v.reverse();
                v
            }
            _ => Vec::new(),
        };
        for a in targets {
            ghost.push((name_of(a), Loc::Dir(a.to_path_buf())));
        }
    }
    (segs, ghost)
}

fn history_menu(ui: &mut Ui, pi: usize, tab: &Tab, cx: &mut Cx) {
    let mut seen: Vec<&Loc> = Vec::new();
    for l in tab.fwd.iter().chain(tab.back.iter().rev()) {
        if *l == tab.loc || seen.contains(&l) || seen.len() >= 20 {
            continue;
        }
        seen.push(l);
        if ui.button(l.full()).clicked() {
            cx.actions.push(Action::Navigate(pi, l.clone()));
            ui.close();
        }
    }
    if seen.is_empty() {
        ui.weak(crate::i18n::t("Історія порожня"));
    }
}

fn crumb_menu(ui: &mut Ui, pi: usize, loc: &Loc, cx: &mut Cx) {
    ScrollArea::vertical().max_height(420.0).show(ui, |ui| match loc {
        Loc::ThisPc => {
            for d in cx.drives {
                if ui.button(&d.name).clicked() {
                    cx.actions.push(Action::Navigate(pi, Loc::Dir(d.root.clone())));
                    ui.close();
                }
            }
        }
        Loc::Search(..) | Loc::Collection(_) | Loc::Archive(..) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => {
            ui.weak(crate::i18n::t("Віртуальна панель"));
        }
        Loc::Dir(p) => {
            let subs = list_subdirs_bg(p, false);
            if subs.as_ref().is_none_or(|s| s.is_empty()) {
                ui.weak((if subs.is_none() { crate::pane::loading(p) } else { k!("Немає підтек") }).t());
            }
            let subs = subs.unwrap_or_default();
            for (n, sp) in subs {
                if ui.button(n).clicked() {
                    cx.actions.push(Action::Navigate(pi, Loc::Dir(sp)));
                    ui.close();
                }
            }
        }
    });
}

/// The tab being dragged (pane, number); `whole` — the whole stack it is in (0.46.30).
pub struct DragTab {
    pub pane: usize,
    pub idx: usize,
    pub whole: bool,
}

/// The “Tab groups” submenu: open (replace the pane's tabs) / add / delete, save the current ones.
fn tab_groups_menu(ui: &mut Ui, pi: usize, groups: &[String], a: &mut Vec<Action>) {
    crate::menuicons::submenu(ui, k!("Групи вкладок"), |ui| {
        mi(ui, a, k!("Зберегти вкладки панелі як групу…"), "", Action::SaveTabGroup(pi));
        if !groups.is_empty() {
            ui.separator();
        }
        for g in groups {
            crate::menuicons::submenu(ui, crate::menuicons::raw(g), |ui| {
                mi(ui, a, k!("Відкрити (замість вкладок панелі)"), "", Action::OpenTabGroup(pi, g.clone(), true));
                mi(ui, a, k!("Додати до вкладок панелі"), "", Action::OpenTabGroup(pi, g.clone(), false));
                mi(ui, a, k!("Відкрити в іншій панелі"), "", Action::OpenTabGroup(1 - pi, g.clone(), true));
                ui.separator();
                mi(ui, a, k!("Видалити групу"), "", Action::DeleteTabGroup(g.clone()));
            });
        }
    });
}

/// Label of a tab (icon of the place, own name, lock).
fn tab_label(t: &Tab) -> String {
    let label = match &t.loc {
        Loc::ThisPc => format!("🖥 {}", t.loc.title()),
        Loc::Dir(_) => format!("📁 {}", t.loc.title()),
        Loc::Search(s, _) if s.flat => format!("⧉ {}", t.loc.title()),
        Loc::Search(..) => format!("🔎 {}", t.loc.title()),
        Loc::Collection(_) => format!("📚 {}", t.loc.title()),
        Loc::Archive(..) => format!("📦 {}", t.loc.title()),
        Loc::Ftp(..) | Loc::Network(_) => format!("🌐 {}", t.loc.title()),
        Loc::Recycle => format!("🗑 {}", t.loc.title()),
    };
    let label = if t.label.trim().is_empty() { label } else { t.label.clone() };
    if t.locked { format!("🔒 {label}") } else { label }
}

/// A scroll button of the tab strip (“««” / “»”): returns `true` on a short click; holding it ≥ 0.45 s opens the
/// list of all tabs.
fn tab_scroll_btn(ui: &mut Ui, icon: &'static str, tip: crate::i18n::TextKey, enabled: bool, pi: usize, pane: &Pane, actions: &mut Vec<Action>) -> bool {
    let ctx = ui.ctx().clone();
    let b = match crate::menuicons::icon(&ctx, icon, crate::menuicons::Tone::Text) {
        Some(t) => egui::Button::image(egui::Image::new(egui::load::SizedTexture::new(t, egui::vec2(14.0, 14.0)))),
        None => egui::Button::new(if icon.ends_with("left") { "«" } else { "»" }),
    };
    let r = ui.add_enabled(enabled, b.frame(false)).on_hover_text(tip.t());
    let hid = r.id.with("hold");
    let now = ctx.input(|i| i.time);
    // (when it was pressed, whether this hold has already opened the list)
    let (start, fired): (f64, bool) = ctx.data(|d| d.get_temp(hid)).unwrap_or((-1.0, false));
    let mut open_cmd = None;
    let mut click = false;
    if r.is_pointer_button_down_on() {
        let start = if start < 0.0 { now } else { start };
        let long = now - start >= 0.45;
        if long && !fired {
            open_cmd = Some(egui::SetOpenCommand::Bool(true));
        }
        ctx.data_mut(|d| d.insert_temp(hid, (start, fired || long)));
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    } else {
        click = r.clicked() && !fired;
        ctx.data_mut(|d| d.remove::<(f64, bool)>(hid));
    }
    egui::Popup::menu(&r).open_memory(open_cmd).show(|ui| {
        ui.set_min_width(190.0);
        for (i, t) in pane.tabs.iter().enumerate() {
            mi(ui, actions, crate::app::check(i == pane.active, crate::menuicons::raw(tab_label(t))), "", Action::SelectTab(pi, i));
        }
    });
    click
}

/// The tab strip (0.44.9): scrolls sideways (the wheel over the strip) with a smooth animation, the selected tab
/// scrolls into view by itself; when the tabs do not fit — “««” on the left and “»” on the right (a click scrolls,
/// holding shows the list of all tabs).
fn tabs_bar(ui: &mut Ui, pi: usize, pane: &Pane, cx: &mut Cx) {
    ui.horizontal(|ui| {
        let ctx = ui.ctx().clone();
        let n = pane.tabs.len();
        let sid = ui.make_persistent_id(("tabs-scroll", pi));
        // (scroll target, the active tab and the number of tabs in the previous frame, whether they did not fit, the
        // greatest offset)
        let (mut target, last_active, last_n, overflow, max_off): (f32, usize, usize, bool, f32) =
            ctx.data(|d| d.get_temp(sid)).unwrap_or((0.0, usize::MAX, 0, false, 0.0));
        let reveal = last_active != pane.active || last_n != n;
        // “+” after the last tab; when the tabs do not fit, it stands at the edge so as not to scroll away
        let plus_near = cx.tab_plus_near && !overflow;
        let btn_w = if overflow { 26.0 + 2.0 * 22.0 } else if plus_near { 0.0 } else { 26.0 };
        let strip_w = (ui.available_width() - btn_w).max(60.0);
        let step = (strip_w * 0.7).max(60.0);
        let at_start = target <= 0.5;
        let at_end = target >= max_off - 0.5;
        if overflow && tab_scroll_btn(ui, "chevrons-left", k!("Клік — гортати вкладки ліворуч, утримання — список усіх вкладок"), !at_start, pi, pane, cx.actions) {
            target = (target - step).max(0.0);
        }
        let mut new_overflow = overflow;
        let mut new_max = max_off;
        // width of the tabs themselves (without the empty place for a double click)
        let mut tabs_w = 0.0_f32;
        // place of the selected tab in the strip (from the start of the tabs)
        let mut active_x: Option<(f32, f32)> = None;
        ui.allocate_ui_with_layout(egui::vec2(strip_w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            // the wheel over the strip — scroll the tabs sideways
            if ui.rect_contains_pointer(ui.max_rect()) {
                let d = ctx.input(|i| i.smooth_scroll_delta);
                let d = if d.x.abs() > d.y.abs() { d.x } else { d.y };
                if d != 0.0 {
                    target = (target - d * 1.5).clamp(0.0, max_off.max(0.0));
                }
            }
            // the shown offset smoothly follows the target
            let off = ctx.animate_value_with_time(sid.with("anim"), target, 0.22);
            let out = egui::ScrollArea::horizontal()
                .id_salt(("tabs-scroll-area", pi))
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, true])
                .horizontal_scroll_offset(off)
                .show(ui, |ui| {
        ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let x0 = ui.max_rect().left();
        // stacks (0.46.30): in the strip a stack is one tab; the shown one is the tab selected in it or selected
        // last
        let stacks = cx.tab_stacks;
        let shown_id = |s: u32| egui::Id::unique(("stack-shown", pi, s));
        if stacks && pane.tab().stack != 0 {
            let (s, u) = (pane.tab().stack, pane.tab().uid);
            ui.ctx().data_mut(|d| d.insert_temp(shown_id(s), u));
        }
        let mut items: Vec<(usize, Option<std::ops::Range<usize>>)> = Vec::new();
        let mut k = 0;
        while k < n {
            match pane.stack_range(k).filter(|_| stacks) {
                Some(r) => {
                    let shown = if r.contains(&pane.active) {
                        pane.active
                    } else {
                        let mem: Option<u64> = ui.ctx().data(|d| d.get_temp(shown_id(pane.tabs[k].stack)));
                        mem.and_then(|u| r.clone().find(|&j| pane.tabs[j].uid == u)).unwrap_or(r.start)
                    };
                    k = r.end;
                    items.push((shown, Some(r)));
                }
                None => {
                    items.push((k, None));
                    k += 1;
                }
            }
        }
        for (i, range) in items {
            let t = &pane.tabs[i];
            let span = range.clone().unwrap_or(i..i + 1);
            let selected = span.contains(&pane.active);
            let label = match &range {
                Some(r) => format!("{}  ({})", tab_label(t), r.len()),
                None => tab_label(t),
            };
            // a locked or the only tab — without “✕”
            let closable = cx.tab_close_btn && n > 1 && !t.locked;
            let label = if closable { label + CLOSE_PAD } else { label };
            let col = crate::tools::label_color(t.color);
            let tint = col.filter(|_| !selected).map(crate::theme::readable);
            let r = crate::menuicons::gtab(ui, crate::menuicons::raw(label.clone()), selected, |s| match tint {
                Some(c) => RichText::new(s).color(c),
                None => RichText::new(s),
            })
            .interact(egui::Sense::click_and_drag());
            if selected {
                active_x = Some((r.rect.left() - x0, r.rect.right() - x0));
            }
            // a stack — a line on top: “there are several tabs here”
            if range.is_some() {
                let rr = r.rect;
                ui.painter().line_segment([egui::pos2(rr.left() + 4.0, rr.top() + 1.0), egui::pos2(rr.right() - 4.0, rr.top() + 1.0)], Stroke::new(2.0_f32, accent()));
            }
            // colour of the tab — a strip at the bottom
            if let Some(c) = col {
                let rr = r.rect;
                ui.painter().line_segment([egui::pos2(rr.left() + 3.0, rr.bottom() - 1.0), egui::pos2(rr.right() - 3.0, rr.bottom() - 1.0)], Stroke::new(3.0_f32, c));
            }
            let ctx = ui.ctx().clone();
            // dragging the tab itself (a stack — as a whole): another place in the strip, the other pane, another
            // stack
            if r.dragged() && ctx.input(|i| i.pointer.is_decidedly_dragging()) && !egui::DragAndDrop::has_any_payload(&ctx) {
                egui::DragAndDrop::set_payload(&ctx, DragTab { pane: pi, idx: i, whole: range.is_some() });
            }
            if let Some(pl) = egui::DragAndDrop::payload::<DragTab>(&ctx) {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                if r.contains_pointer() && !(pl.pane == pi && span.contains(&pl.idx)) {
                    let x = ctx.pointer_hover_pos().map_or(r.rect.center().x, |p| p.x);
                    let rel = (x - r.rect.left()) / r.rect.width().max(1.0);
                    // the middle of a tab — make a stack, the edges — put before/after
                    let mid = stacks && !pl.whole && (0.25..0.75).contains(&rel);
                    let after = rel > 0.5;
                    if mid {
                        ui.painter().rect_stroke(r.rect, 3.0, Stroke::new(2.0_f32, accent()), egui::StrokeKind::Inside);
                    } else {
                        let lx = if after { r.rect.right() + 1.0 } else { r.rect.left() - 1.0 };
                        ui.painter().vline(lx, r.rect.y_range(), Stroke::new(2.5_f32, accent()));
                    }
                    if ctx.input(|i| i.pointer.any_released()) {
                        if let Some(pl) = egui::DragAndDrop::take_payload::<DragTab>(&ctx) {
                            let to = (pi, if after { span.end } else { span.start });
                            cx.actions.push(if mid {
                                Action::StackTab { from: (pl.pane, pl.idx), onto: (pi, i) }
                            } else if pl.whole {
                                Action::MoveStack { from: (pl.pane, pl.idx), to }
                            } else {
                                Action::MoveTab { from: (pl.pane, pl.idx), to }
                            });
                        }
                    }
                }
            }
            if closable && tab_close(ui, &r, ("tab-close", pi, i)) {
                cx.actions.push(Action::CloseTab(pi, i));
            }
            let r = r.on_hover_text(t.loc.full());
            if r.clicked() {
                cx.actions.push(Action::SelectTab(pi, i));
            }
            if r.middle_clicked() {
                cx.actions.push(Action::CloseTab(pi, i));
            }
            // a spring tab (any): hold files over it — switch to it
            if !selected && r.contains_pointer() && egui::DragAndDrop::has_payload_of_type::<crate::app::DragFiles>(&ctx) {
                if crate::app::spring_hover(&ctx, crate::app::spring_key(("tab", pi, i))) {
                    cx.actions.push(Action::SelectTab(pi, i));
                }
            }
            // files dropped on a tab go to its folder (`DragFiles::moves`: copied or moved)
            if let Loc::Dir(d) = &t.loc {
                let ctx = ui.ctx().clone();
                if egui::DragAndDrop::has_payload_of_type::<crate::app::DragFiles>(&ctx) && r.contains_pointer() {
                    if let Some(pl) = egui::DragAndDrop::payload::<crate::app::DragFiles>(&ctx).filter(|p| !p.paths.contains(d)) {
                        pl.over(&ctx, d);
                    }
                    ui.painter().rect_stroke(r.rect, 3.0, Stroke::new(1.5_f32, accent()), egui::StrokeKind::Inside);
                    if ctx.input(|i| i.pointer.any_released()) {
                        if let Some(pl) = egui::DragAndDrop::take_payload::<crate::app::DragFiles>(&ctx) {
                            if !pl.paths.iter().any(|p| p == d) {
                                cx.actions.extend(pl.drop_into(d, ctx.input(|i| i.modifiers)));
                            }
                        }
                    }
                }
            }
            r.context_menu(|ui| {
                let a = &mut *cx.actions;
                mi(ui, a, k!("Нова вкладка"), "Ctrl+T", Action::NewTabDefault(pi));
                mi(ui, a, k!("Дублювати вкладку"), "", Action::NewTab(pi, t.loc.clone()));
                mi(ui, a, k!("Дублювати в іншій панелі"), "", Action::NewTab(1 - pi, t.loc.clone()));
                if let Some(par) = t.loc.parent() {
                    mi(ui, a, k!("Відкрити батьківську теку у вкладці"), "", Action::NewTab(pi, par));
                }
                ui.separator();
                mi(ui, a, crate::app::check(t.locked, k!("Закріпити вкладку 🔒")), "", Action::ToggleLockTab(pi, i));
                mi(ui, a, k!("Перейменувати вкладку…"), "", Action::StartTabLabel(pi, i));
                if stacks && range.is_some() {
                    mi(ui, a, k!("Прибрати зі стосу"), "", Action::UnstackTab(pi, i));
                    mi(ui, a, k!("Розібрати стос"), "", Action::DissolveStack(pi, i));
                }
                // without dragging: which tab (or stack) to put this one with
                if stacks && n > 1 {
                    crate::menuicons::submenu(ui, k!("Додати до стосу"), |ui| {
                        let mut seen: Vec<u32> = Vec::new();
                        for (j, o) in pane.tabs.iter().enumerate() {
                            if span.contains(&j) || (o.stack != 0 && seen.contains(&o.stack)) {
                                continue;
                            }
                            let name = match pane.stack_range(j) {
                                Some(r) => {
                                    seen.push(o.stack);
                                    format!("{}  ({})", tab_label(o), r.len())
                                }
                                None => tab_label(o),
                            };
                            if ui.button(name).clicked() {
                                a.push(Action::StackTab { from: (pi, i), onto: (pi, j) });
                                ui.close();
                            }
                        }
                    });
                }
                tab_groups_menu(ui, pi, cx.tab_groups, a);
                crate::menuicons::submenu(ui, k!("Колір вкладки"), |ui| {
                    for (k, (n, c)) in crate::tools::labels().iter().enumerate() {
                        let on = t.color == k as u8 + 1;
                        if ui.button(RichText::new(format!("{} ●  {}", if on { "✓" } else { "  " }, crate::i18n::saved(n))).color(crate::theme::readable(*c))).clicked() {
                            a.push(Action::SetTabColor(pi, i, k as u8 + 1));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button(crate::tr!("{}    Без кольору", if t.color == 0 { "✓" } else { "  " })).clicked() {
                        a.push(Action::SetTabColor(pi, i, 0));
                        ui.close();
                    }
                });
                if n > 1 {
                    ui.separator();
                    mi(ui, a, k!("Закрити вкладку"), "Ctrl+W", Action::CloseTab(pi, i));
                    mi(ui, a, k!("Закрити інші вкладки"), "", Action::CloseOthers(pi, i));
                    if i > 0 {
                        mi(ui, a, k!("Закрити вкладки ліворуч"), "", Action::CloseSide(pi, i, true));
                    }
                    if i + 1 < n {
                        mi(ui, a, k!("Закрити вкладки праворуч"), "", Action::CloseSide(pi, i, false));
                    }
                }
                ui.separator();
                mi(ui, a, k!("Відновити закриту вкладку"), "Ctrl+Shift+T", Action::RestoreTab);
            });
        }
        tabs_w = ui.min_rect().width();
        if plus_near {
            let r = plus_btn(ui, pi, cx.actions);
            tabs_w += r.width() + 2.0;
        }
        // a double click on an empty spot of the strip — a new tab
        let rest = ui.allocate_response(egui::vec2((strip_w - tabs_w - 4.0).max(24.0), 18.0), egui::Sense::click());
        if rest.double_clicked() {
            cx.actions.push(Action::NewTabDefault(pi));
        }
        // a tab was dropped on an empty spot of the strip — to the end
        let ctx = ui.ctx().clone();
        if egui::DragAndDrop::has_payload_of_type::<DragTab>(&ctx) && rest.contains_pointer() {
            ui.painter().vline(rest.rect.left() + 1.0, rest.rect.y_range(), Stroke::new(2.5_f32, accent()));
            if ctx.input(|i| i.pointer.any_released()) {
                if let Some(pl) = egui::DragAndDrop::take_payload::<DragTab>(&ctx) {
                    cx.actions.push(if pl.whole { Action::MoveStack { from: (pl.pane, pl.idx), to: (pi, n) } } else { Action::MoveTab { from: (pl.pane, pl.idx), to: (pi, n) } });
                }
            }
        }
        });
                });
            let view_w = out.inner_rect.width();
            new_overflow = tabs_w > view_w + 1.0;
            new_max = (tabs_w - view_w + 4.0).max(0.0);
            // the selected tab changed — bring it smoothly into view
            if let (true, Some((l, r))) = (reveal, active_x) {
                if l < target {
                    target = (l - 6.0).max(0.0);
                } else if r > target + view_w {
                    target = r - view_w + 6.0;
                }
            }
            target = target.clamp(0.0, new_max);
        });
        if new_overflow != overflow {
            ctx.request_repaint();
        }
        if !plus_near {
            plus_btn(ui, pi, cx.actions);
        }
        // “»” (as on the toolbar): a click scrolls to the right (from the end — back to the start)
        if overflow && tab_scroll_btn(ui, "chevrons-right", k!("Клік — гортати вкладки праворуч, утримання — список усіх вкладок"), true, pi, pane, cx.actions) {
            target = if at_end { 0.0 } else { (target + step).min(new_max) };
        }
        // “««/»” appeared — the strip got narrower: bring the selected tab into view once more
        let seen = if new_overflow != overflow { usize::MAX } else { pane.active };
        ctx.data_mut(|d| d.insert_temp(sid, (target, seen, n, new_overflow, new_max)));
    });
    stack_row(ui, pi, pane, cx);
}

/// Room for “✕” at the end of a tab's label (non-breaking spaces: ordinary ones at the end of a line do not count).
const CLOSE_PAD: &str = "\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}";

/// “+” — a new tab.
fn plus_btn(ui: &mut Ui, pi: usize, actions: &mut Vec<Action>) -> egui::Rect {
    let r = ui.small_button("+").on_hover_text(crate::i18n::t("Нова вкладка (Ctrl+T; або подвійний клік по смузі вкладок)"));
    if r.clicked() {
        actions.push(Action::NewTabDefault(pi));
    }
    r.rect
}

/// The “✕” of a tab; also in the text of the settings that speaks of it.
pub fn cross(p: &egui::Painter, c: egui::Pos2, col: Color32) {
    for (a, b) in [((-3.5, -3.5), (3.5, 3.5)), ((-3.5, 3.5), (3.5, -3.5))] {
        p.line_segment([c + egui::vec2(a.0, a.1), c + egui::vec2(b.0, b.1)], Stroke::new(1.3_f32, col));
    }
}

/// “✕” at the right edge of a tab (0.46.34); `true` — this click closes the tab.
fn tab_close(ui: &mut Ui, r: &egui::Response, key: (&str, usize, usize)) -> bool {
    let rect = egui::Rect::from_center_size(egui::pos2(r.rect.right() - 11.0, r.rect.center().y), egui::vec2(16.0, 16.0));
    let x = ui.interact(rect, Id::unique(key), egui::Sense::click()).on_hover_text(crate::i18n::t("Закрити вкладку (Ctrl+W)"));
    let pal = crate::theme::pal();
    if x.hovered() {
        ui.painter().rect_filled(rect, 3.0, pal.dim.gamma_multiply(0.35));
    }
    let col = if x.hovered() { ui.visuals().strong_text_color() } else { pal.dim };
    cross(ui.painter(), rect.center(), col);
    x.clicked() || x.middle_clicked()
}

/// The second row of the strip: tabs of the stack the selected tab is in (0.46.30).
fn stack_row(ui: &mut Ui, pi: usize, pane: &Pane, cx: &mut Cx) {
    let Some(range) = pane.stack_range(pane.active).filter(|_| cx.tab_stacks) else { return };
    let ctx = ui.ctx().clone();
    egui::ScrollArea::horizontal()
        .id_salt(("stack-row", pi))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // an indent and an arrow — it is visible that these are tabs of the stack from the row above
                ui.add_space(10.0);
                ui.label(RichText::new("↳").color(crate::theme::pal().dim));
                for j in range.clone() {
                    let t = &pane.tabs[j];
                    let col = crate::tools::label_color(t.color);
                    let tint = col.filter(|_| j != pane.active).map(crate::theme::readable);
                    let closable = cx.tab_close_btn && !t.locked;
                    let label = if closable { tab_label(t) + CLOSE_PAD } else { tab_label(t) };
                    let r = crate::menuicons::gtab(ui, crate::menuicons::raw(label.clone()), j == pane.active, |s| match tint {
                        Some(c) => RichText::new(s).color(c),
                        None => RichText::new(s),
                    })
                    .interact(egui::Sense::click_and_drag());
                    if let Some(c) = col {
                        let rr = r.rect;
                        ui.painter().line_segment([egui::pos2(rr.left() + 3.0, rr.bottom() - 1.0), egui::pos2(rr.right() - 3.0, rr.bottom() - 1.0)], Stroke::new(3.0_f32, c));
                    }
                    if r.dragged() && ctx.input(|i| i.pointer.is_decidedly_dragging()) && !egui::DragAndDrop::has_any_payload(&ctx) {
                        egui::DragAndDrop::set_payload(&ctx, DragTab { pane: pi, idx: j, whole: false });
                    }
                    if let Some(pl) = egui::DragAndDrop::payload::<DragTab>(&ctx) {
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                        if r.contains_pointer() && !pl.whole && !(pl.pane == pi && pl.idx == j) {
                            let after = ctx.pointer_hover_pos().is_some_and(|p| p.x > r.rect.center().x);
                            let x = if after { r.rect.right() + 1.0 } else { r.rect.left() - 1.0 };
                            ui.painter().vline(x, r.rect.y_range(), Stroke::new(2.5_f32, accent()));
                            if ctx.input(|i| i.pointer.any_released()) {
                                if let Some(pl) = egui::DragAndDrop::take_payload::<DragTab>(&ctx) {
                                    // a tab of this stack — another place in the stack, a foreign one — into this
                                    // stack
                                    cx.actions.push(if pl.pane == pi && range.contains(&pl.idx) {
                                        Action::MoveTab { from: (pl.pane, pl.idx), to: (pi, j + after as usize) }
                                    } else {
                                        Action::StackTab { from: (pl.pane, pl.idx), onto: (pi, j) }
                                    });
                                }
                            }
                        }
                    }
                    if closable && tab_close(ui, &r, ("stack-close", pi, j)) {
                        cx.actions.push(Action::CloseTab(pi, j));
                    }
                    let r = r.on_hover_text(t.loc.full());
                    if r.clicked() {
                        cx.actions.push(Action::SelectTab(pi, j));
                    }
                    if r.middle_clicked() {
                        cx.actions.push(Action::CloseTab(pi, j));
                    }
                    r.context_menu(|ui| {
                        let a = &mut *cx.actions;
                        mi(ui, a, k!("Прибрати зі стосу"), "", Action::UnstackTab(pi, j));
                        mi(ui, a, k!("Розібрати стос"), "", Action::DissolveStack(pi, j));
                        ui.separator();
                        mi(ui, a, k!("Закрити вкладку"), "Ctrl+W", Action::CloseTab(pi, j));
                    });
                }
            });
        });
}

fn status_line(ui: &mut Ui, tab: &Tab, cx: &Cx) {
    let s = match &tab.loc {
        Loc::ThisPc => {
            let local: Vec<&DriveInfo> = cx.drives.iter().filter(|d| d.kind != DriveKind::Network).collect();
            let total: u64 = local.iter().map(|d| d.total).sum();
            let free: u64 = local.iter().map(|d| d.free).sum();
            crate::tr!("{}  ·  {} / {} вільно на локальних дисках", plural(cx.drives.len(), crate::i18n::t("диск"), crate::i18n::t("диски"), crate::i18n::t("дисків")), fmt_size(free), fmt_size(total))
        }
        Loc::Dir(_) | Loc::Search(..) | Loc::Collection(_) | Loc::Archive(..) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => {
            let (mut dirs, mut files, mut size) = (0usize, 0usize, 0u64);
            let (mut sn, mut ssize) = (0usize, 0u64);
            for e in tab.view_paths() {
                let sz = e.size_val().unwrap_or(0);
                if e.is_dir {
                    dirs += 1;
                } else {
                    files += 1;
                }
                size += sz;
                if tab.selected.contains(&e.path) {
                    sn += 1;
                    ssize += sz;
                }
            }
            let mut s = format!(
                "{}, {} ({})",
                plural(dirs, crate::i18n::t("тека"), crate::i18n::t("теки"), crate::i18n::t("тек")),
                plural(files, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")),
                fmt_size(size)
            );
            if sn > 0 {
                s += &crate::tr!("  ·  обрано {} ({})", sn, fmt_size(ssize));
            }
            // a collection with files on a server that has not answered yet
            if tab.reading {
                s += "  ·  ";
                s += crate::pane::READING.t();
            }
            if !tab.filter.is_empty() {
                s += &crate::tr!("  ·  фільтр «{}»", tab.filter);
            }
            if !matches!(tab.fmt_src, crate::format::FmtSource::Tab) {
                s += crate::i18n::t("  ·  формат теки");
            }
            if let Some(si) = &tab.search {
                let flat = matches!(&tab.loc, Loc::Search(sp, _) if sp.flat);
                s = format!("{}: {s}", if flat { crate::i18n::t("Усі файли") } else { crate::i18n::t("Знайдено") });
                s += &if si.running {
                    crate::tr!("  ·  шукаю… переглянуто {}", plural(si.dirs as usize, crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек")))
                } else if si.stopped {
                    crate::tr!("  ·  пошук зупинено, переглянуто {}", plural(si.dirs as usize, crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек")))
                } else {
                    crate::tr!("  ·  пошук завершено, переглянуто {}", plural(si.dirs as usize, crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек")))
                };
                if let Some(e) = &si.error {
                    s += &format!("  ·  {e}");
                }
            }
            s
        }
    };
    ui.add(Label::new(RichText::new(s).small().color(dim())).truncate());
}

/// Share of the drive that is used (0…1).
fn drive_used(d: &DriveInfo) -> f32 {
    if d.total == 0 {
        0.0
    } else {
        1.0 - d.free as f32 / d.total as f32
    }
}

/// Text of a “This PC” cell (also for the automatic column width).
fn drive_text(k: SortKey, d: &DriveInfo) -> String {
    match k {
        SortKey::Name => d.name.clone(),
        SortKey::Size if d.total > 0 => fmt_size(d.total),
        SortKey::Size => "—".into(),
        SortKey::DriveFree if d.total > 0 => fmt_size(d.free),
        SortKey::DriveUsed if d.total > 0 => format!("{}%", (100.0 * drive_used(d)).round()),
        SortKey::Type => match (d.kind == DriveKind::Network).then(|| crate::win::net_drive_state(&d.root)).flatten() {
            // the type is visible from the group name, and together they do not fit the column
            Some(st) => st.into(),
            None => d.kind.type_name().into(),
        },
        SortKey::FileSys => d.fs.clone(),
        _ => String::new(),
    }
}

/// The header menu of “This PC”: drive columns, sorting, default width.
fn drives_menu(ui: &mut Ui, pi: usize, fmt: &FolderFormat, a: &mut Vec<Action>) {
    crate::menuicons::item(ui, false, None, check(true, k!("Назва")), "");
    for k in [SortKey::Size, SortKey::Type, SortKey::DriveFree, SortKey::DriveUsed, SortKey::FileSys] {
        mi(ui, a, check(fmt.cols.contains(&k), crate::menuicons::raw(k.title())), "", Action::ToggleCol(pi, k));
    }
    ui.separator();
    crate::menuicons::submenu(ui, k!("Сортувати за"), |ui| {
        for k in [SortKey::Name, SortKey::Size, SortKey::DriveFree, SortKey::DriveUsed, SortKey::FileSys] {
            mi(ui, a, check(fmt.sort == k, crate::menuicons::raw(k.title())), "", Action::Sort(pi, k));
        }
        ui.separator();
        mi(ui, a, check(!fmt.asc, k!("Зворотний порядок")), "", Action::ReverseSort(pi));
    });
    mi(ui, a, k!("Типова ширина стовпців"), "", Action::SetColWidths(pi, Vec::new()));
}

/// “This PC”: the same table and header as in folders (a click — sorting, a border — width, dragging — order, a
/// right click — columns); drives are grouped by type.
pub fn drives_view(ui: &mut Ui, pi: usize, tab: &mut Tab, cx: &mut Cx) {
    use std::cmp::Ordering;
    let ctx = ui.ctx().clone();
    let fmt = tab.fmt.clone();
    let cols = fmt.cols.clone();
    let mut resize: Option<(SortKey, f32, bool)> = None;
    let mut autofit: Option<SortKey> = None;
    let mut name_w = 0.0_f32;

    enum DRow {
        Group(DriveKind, usize, bool),
        Drive(usize),
        /// A folder or file of an expanded drive: (content of the folder, number, depth, number of the drive).
        Child(Arc<Vec<Entry>>, usize, u8, usize),
        /// The folder is still being read (depth).
        Loading(u8),
    }
    // expanded drives and folders (0.46.33) — only when `pc_expand` is on
    let open_id = Id::unique(("pc-open", pi, tab.uid));
    let mut open_set: HashSet<PathBuf> = if cx.pc_expand { ctx.data(|d| d.get_temp(open_id)).unwrap_or_default() } else { HashSet::new() };
    let mut toggle: Option<PathBuf> = None;
    let grp_id = |kind: DriveKind| Id::unique(("drv-grp-closed", pi, kind.group()));
    let mut rows = Vec::new();
    for kind in DriveKind::ORDER {
        let mut ds: Vec<usize> = (0..cx.drives.len()).filter(|&i| cx.drives[i].kind == kind).collect();
        if ds.is_empty() {
            continue;
        }
        ds.sort_by(|&a, &b| {
            let (x, y) = (&cx.drives[a], &cx.drives[b]);
            let o = match fmt.sort {
                SortKey::Size => x.total.cmp(&y.total),
                SortKey::DriveFree => x.free.cmp(&y.free),
                SortKey::DriveUsed => drive_used(x).partial_cmp(&drive_used(y)).unwrap_or(Ordering::Equal),
                SortKey::FileSys => x.fs.to_lowercase().cmp(&y.fs.to_lowercase()),
                _ => Ordering::Equal,
            }
            .then_with(|| x.root.cmp(&y.root));
            if fmt.asc { o } else { o.reverse() }
        });
        let open = !ctx.data(|d| d.get_temp::<bool>(grp_id(kind)).unwrap_or(false));
        rows.push(DRow::Group(kind, ds.len(), open));
        if open {
            for i in ds {
                rows.push(DRow::Drive(i));
                if open_set.contains(&cx.drives[i].root) {
                    pc_rows(&mut rows, &cx.drives[i].root, 1, i, &open_set, cx.show_hidden, &|l, n, depth, d| DRow::Child(l, n, depth, d), &DRow::Loading);
                }
            }
        }
    }

    let pane_clip = ui.clip_rect();
    // the empty spot under the drives and between them (0.44.11): a click clears the selection, a drag is a rubber
    // band; registered before the table, so the rows (click only) lie on top, and a drag from a row comes here too
    let bg = ui.interact(ui.available_rect_before_wrap(), Id::unique(("drv-bg", pi, tab.uid)), Sense::click_and_drag());
    let order: Vec<PathBuf> = rows.iter().filter_map(|r| if let DRow::Drive(i) = r { Some(cx.drives[*i].root.clone()) } else { None }).collect();
    let mut hit_rects: Vec<(PathBuf, Rect)> = Vec::new();
    ui.push_id(("drives", tab.uid), |ui| {
        // an indent from the left edge of the pane: the drive icons do not touch the border
        Frame::default().inner_margin(Margin { left: 6, ..Margin::ZERO }).show(ui, |ui| {
        // the bar — only when the columns really do not fit (as in list.rs: otherwise it flickers while resizing)
        let overflow = {
            let avail = ui.available_width() - ui.spacing().scroll.allocated_width();
            let nw = fmt.name_width(avail, &cols, 0.0);
            let others: f32 = cols.iter().filter(|k| **k != SortKey::Name).map(|k| fmt.width_of(*k)).sum();
            nw + others + ui.spacing().item_spacing.x * cols.len() as f32 > avail + 4.0
        };
        let mut sa = ScrollArea::horizontal().auto_shrink([false; 2]);
        if !overflow {
            sa = sa.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).horizontal_scroll_offset(0.0);
        }
        sa.show(ui, |ui| {
            ui.visuals_mut().widgets.noninteractive.bg_stroke = Stroke::NONE;
            name_w = fmt.name_width(ui.available_width() - ui.spacing().scroll.allocated_width(), &cols, 0.0);
            let mut tb = TableBuilder::new(ui)
                .striped(false)
                .resizable(false)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false; 2]);
            for k in &cols {
                tb = tb.column(Column::exact(if *k == SortKey::Name { name_w } else { fmt.width_of(*k) }).clip(true));
            }
            tb.header(24.0, |mut h| {
                for k in &cols {
                    h.col(|ui| crate::list::header_cell(ui, pi, *k, &fmt, cx, &mut resize, &mut autofit, drives_menu));
                }
            })
            .body(|body| {
                let heights: Vec<f32> = rows.iter().map(|r| if matches!(r, DRow::Group(..)) { 26.0 } else { 22.0 }).collect();
                let rows = &rows;
                body.heterogeneous_rows(heights.into_iter(), |mut row| match &rows[row.index()] {
                    &DRow::Group(kind, n, open) => {
                        row.set_hovered(false); // `paint_group` does the highlighting
                        // the group caption — a strip over the whole width of the row (like groups in folders)
                        row.col(|ui| {
                            let cell = ui.max_rect();
                            let clip = Rect::from_x_y_ranges(cell.left()..=pane_clip.right(), cell.y_range()).intersect(pane_clip);
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let p = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip);
                            let band = Rect::from_x_y_ranges(cell.left()..=(clip.right() - 6.0), cell.y_range());
                            crate::list::paint_group(&p, band, open, kind.group(), n, font);
                        });
                        for _ in 1..cols.len() {
                            row.col(|_| {});
                        }
                        if row.response().clicked() {
                            ctx.data_mut(|d| d.insert_temp(grp_id(kind), open));
                        }
                    }
                    DRow::Loading(depth) => {
                        let depth = *depth;
                        for k in &cols {
                            row.col(|ui| {
                                if *k == SortKey::Name {
                                    ui.add_space(depth as f32 * 16.0 + 12.0);
                                    ui.weak(crate::i18n::t("Читання…"));
                                }
                            });
                        }
                    }
                    DRow::Child(list, n, depth, di) => {
                        let mut e = list[*n].clone();
                        if e.is_dir {
                            e.dir_size = e.dir_size.or_else(|| cx.sizes.get(&e.path));
                        }
                        let total = cx.drives[*di].total;
                        let is_open = e.is_dir && open_set.contains(&e.path);
                        row.set_selected(tab.selected.contains(&e.path));
                        let mut arrow_hit = false;
                        for k in &cols {
                            row.col(|ui| match *k {
                                SortKey::Name => {
                                    ui.add_space(*depth as f32 * 16.0);
                                    if e.is_dir {
                                        let r = ui.add(Label::new(RichText::new(if is_open { "⏷" } else { "⏵" }).color(dim())).sense(Sense::click()));
                                        if r.clicked() {
                                            arrow_hit = true;
                                        }
                                    } else {
                                        ui.add_space(12.0);
                                    }
                                    let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                    if let Some(t) = cx.icons.for_entry(&ctx, &e) {
                                        ui.painter().image(t, ir, crate::app::uv(), Color32::WHITE);
                                    }
                                    let t = if e.hidden() { RichText::new(&e.name).color(crate::theme::pal().hidden) } else { RichText::new(&e.name) };
                                    ui.add(Label::new(t).selectable(false).truncate());
                                }
                                SortKey::Size | SortKey::Type => crate::list::cell(ui, *k, &e, cx.sizes, None, cx.list_bright),
                                SortKey::DriveUsed if total > 0 => {
                                    if let Some(s) = e.size_val() {
                                        used_bar(ui, s as f32 / total as f32, cx.anim[pi].2, cx.bar_percent);
                                    }
                                }
                                _ => {}
                            });
                        }
                        let resp = row.response();
                        crate::list::hover_size(&resp, &e, cx);
                        if arrow_hit {
                            toggle = Some(e.path.clone());
                        } else if resp.double_clicked() {
                            cx.actions.push(Action::Open(pi, e.path.clone(), e.is_dir));
                        } else if resp.clicked() || resp.secondary_clicked() {
                            tab.selected = [e.path.clone()].into();
                            tab.cursor = Some(e.path.clone());
                            tab.anchor = None;
                        }
                        if resp.secondary_clicked() {
                            let t = if e.is_dir { crate::ctxmenu::MenuTarget::Tree(e.path.clone(), false) } else { crate::ctxmenu::MenuTarget::Selection };
                            cx.actions.push(Action::ContextMenu(pi, t));
                        }
                    }
                    &DRow::Drive(i) => {
                        let d = cx.drives[i].clone();
                        row.set_selected(tab.selected.contains(&d.root));
                        let is_open = open_set.contains(&d.root);
                        let mut arrow_hit = false;
                        for k in &cols {
                            row.col(|ui| match *k {
                                SortKey::Name => {
                                    if cx.pc_expand {
                                        let r = ui.add(Label::new(RichText::new(if is_open { "⏷" } else { "⏵" }).color(dim())).sense(Sense::click()));
                                        if r.clicked() {
                                            arrow_hit = true;
                                        }
                                    }
                                    let (ir, ir_resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                                    if let Some(t) = cx.icons.real(&ctx, &d.root) {
                                        ui.painter().image(t, ir, crate::app::uv(), Color32::WHITE);
                                    }
                                    // a click on the drive icon — expand/collapse (like ⏵)
                                    if cx.pc_expand {
                                        if ir_resp.hovered() {
                                            ui.painter().rect_stroke(ir.expand(2.0), 3.0, Stroke::new(1.0_f32, dim()), StrokeKind::Inside);
                                        }
                                        if ir_resp.clicked() {
                                            arrow_hit = true;
                                        }
                                    }
                                    ui.add(Label::new(&d.name).selectable(false).truncate());
                                }
                                SortKey::DriveUsed if d.total > 0 => used_bar(ui, drive_used(&d), cx.anim[pi].2, cx.bar_percent),
                                k => {
                                    let s = drive_text(k, &d);
                                    let rt = if d.total == 0 && k == SortKey::Size { RichText::new(s).color(dim()) } else { RichText::new(s) };
                                    if k.right() {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.add_space(6.0);
                                            ui.add(Label::new(rt).selectable(false).truncate());
                                        });
                                    } else {
                                        ui.add(Label::new(rt).selectable(false).truncate());
                                    }
                                }
                            });
                        }
                        let mut resp = row.response();
                        if arrow_hit {
                            toggle = Some(d.root.clone());
                        }
                        if d.total > 0 {
                            let pct = (100.0 * drive_used(&d)).round();
                            resp = resp.on_hover_text(crate::tr!("Заповнено {pct}%  ·  вільно {} з {}", pct, fmt_size(d.free), fmt_size(d.total)));
                        }
                        hit_rects.push((d.root.clone(), resp.rect));
                        let m = ctx.input(|i| i.modifiers);
                        if arrow_hit {
                        } else if resp.double_clicked() {
                            cx.actions.push(Action::Open(pi, d.root.clone(), true));
                        } else if resp.clicked() && m.command {
                            // Ctrl — add/remove a drive
                            if !tab.selected.remove(&d.root) {
                                tab.selected.insert(d.root.clone());
                            }
                            tab.cursor = Some(d.root.clone());
                            tab.anchor = Some(d.root.clone());
                        } else if resp.clicked() && m.shift {
                            // Shift — from the previous one to this one
                            let a = tab.anchor.as_ref().and_then(|a| order.iter().position(|p| p == a));
                            let b = order.iter().position(|p| p == &d.root);
                            if let (Some(a), Some(b)) = (a, b) {
                                tab.selected = order[a.min(b)..=a.max(b)].iter().cloned().collect();
                            } else {
                                tab.selected = [d.root.clone()].into();
                            }
                            tab.cursor = Some(d.root.clone());
                        } else if resp.clicked() || (resp.secondary_clicked() && !tab.selected.contains(&d.root)) {
                            tab.selected = [d.root.clone()].into();
                            tab.cursor = Some(d.root.clone());
                            tab.anchor = Some(d.root.clone());
                        }
                        if resp.secondary_clicked() {
                            cx.actions.push(Action::ContextMenu(pi, crate::ctxmenu::MenuTarget::Drive(d.root.clone())));
                        }
                    }
                });
            });
        });
        });
    });

    if let Some(p) = toggle {
        if !open_set.remove(&p) {
            open_set.insert(p);
        } else {
            open_set.retain(|x| !x.starts_with(&p));
        }
        ctx.data_mut(|d| d.insert_temp(open_id, open_set));
        ctx.request_repaint();
    }
    // a click on an empty spot — clear the selection
    if bg.clicked() && !ctx.input(|i| i.modifiers.command || i.modifiers.shift) {
        tab.selected.clear();
        tab.cursor = None;
    }
    // the rubber band: the drives it touches
    let press = if bg.drag_started() { ctx.input(|i| i.pointer.press_origin()) } else { None };
    if let Some((l, r, _)) = crate::list::lasso_track(&ctx, pi, press, tab, |p| p) {
        tab.selected = l.base.iter().cloned().collect();
        for (root, rr) in &hit_rects {
            if rr.intersects(r) {
                if l.mode == 1 && tab.selected.contains(root) {
                    tab.selected.remove(root);
                } else {
                    tab.selected.insert(root.clone());
                }
            }
        }
        crate::list::lasso_paint(&ctx, pi, r, pane_clip);
    }

    // a border in the header: the width (as in folders)
    if let Some((k, d, done)) = resize {
        // “Name” keeps its current width: the border of another column shifts only the columns to the right
        let cur = if k == SortKey::Name { name_w } else { tab.fmt.width_of(k) };
        tab.fmt.set_width(SortKey::Name, name_w);
        tab.fmt.set_width(k, cur + d);
        if done {
            cx.actions.push(Action::SetColWidths(pi, tab.fmt.widths.clone()));
        }
    }
    // double click on a border: the width by the content
    if let Some(k) = autofit.filter(|k| *k != SortKey::DriveUsed) {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let tw = |s: String| ctx.fonts_mut(|f| f.layout_no_wrap(s, font.clone(), Color32::WHITE).size().x);
        let lead = if k == SortKey::Name { 30.0 } else { 0.0 };
        let w = cx.drives.iter().map(|d| tw(drive_text(k, d))).fold(tw(format!("{}  ⏷", k.title())), f32::max) + 20.0 + lead;
        let mut f = tab.fmt.clone();
        f.set_width(SortKey::Name, name_w);
        f.set_width(k, w);
        cx.actions.push(Action::SetColWidths(pi, f.widths));
    }
}

/// A usage bar (a drive, or a folder relative to the drive); `pct` — a percentage on it (0.46.33,
/// `NavPrefs::bar_percent`).
fn used_bar(ui: &mut Ui, used: f32, anim: f32, pct: bool) {
    let w = (ui.available_width() - 8.0).max(10.0);
    let (br, _) = ui.allocate_exact_size(vec2(w, 14.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(br, CornerRadius::ZERO, crate::theme::pal().bar_bg);
    let mut fr = br.shrink(1.0);
    fr.set_width(fr.width() * used.clamp(0.0, 1.0) * anim);
    p.rect_filled(fr, CornerRadius::ZERO, if used >= 0.88 { BAR_RED } else { crate::theme::pal().bar_fill });
    p.rect_stroke(br, CornerRadius::ZERO, Stroke::new(1.0_f32, crate::theme::pal().bar_border), StrokeKind::Inside);
    if pct && br.width() >= 44.0 {
        // the number has a shadow: readable both over blue/red and over the empty background (in the light theme
        // too)
        let s = format!("{} %", crate::i18n::decimal(used.clamp(0.0, 1.0) as f64 * 100.0, 1));
        let font = egui::FontId::proportional(10.5);
        let at = br.right_center() - vec2(4.0, 0.0);
        p.text(at + vec2(1.0, 1.0), egui::Align2::RIGHT_CENTER, &s, font.clone(), Color32::from_black_alpha(170));
        p.text(at, egui::Align2::RIGHT_CENTER, s, font, Color32::from_white_alpha(240));
    }
}

/// Content of the folders expanded in “This PC” — rows under the drive (0.46.33). Folders are read in the background
/// (`pc_list`); while they are being read — a “Reading…” row.
#[allow(clippy::too_many_arguments)]
fn pc_rows<R>(rows: &mut Vec<R>, dir: &Path, depth: u8, drive: usize, open: &HashSet<PathBuf>, hidden: bool,
    child: &dyn Fn(Arc<Vec<Entry>>, usize, u8, usize) -> R, loading: &dyn Fn(u8) -> R) {
    match pc_list(dir, hidden) {
        None => rows.push(loading(depth)),
        Some(list) => {
            for n in 0..list.len() {
                rows.push(child(list.clone(), n, depth, drive));
                let e = &list[n];
                if e.is_dir && depth < 32 && open.contains(&e.path) {
                    pc_rows(rows, &e.path, depth + 1, drive, open, hidden, child, loading);
                }
            }
        }
    }
}

/// Content of a folder read for “This PC”: (when it was read, the list, whether it is being read now).
type PcLists = HashMap<(PathBuf, bool), (std::time::Instant, Option<Arc<Vec<Entry>>>, bool)>;
static PC_LISTS: std::sync::Mutex<Option<PcLists>> = std::sync::Mutex::new(None);

/// Content of a folder from the background read; `None` — still being read. Once every 5 s, while the folder is on
/// the screen, it is read again (the old one stays visible).
fn pc_list(dir: &Path, hidden: bool) -> Option<Arc<Vec<Entry>>> {
    let key = (dir.to_path_buf(), hidden);
    let mut g = PC_LISTS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_default();
    let slot = m.entry(key.clone()).or_insert((std::time::Instant::now(), None, false));
    if !slot.2 && (slot.1.is_none() || slot.0.elapsed() > std::time::Duration::from_secs(5)) {
        slot.2 = true;
        std::thread::spawn(move || {
            crate::win::com_init();
            let mut types = crate::model::TypeNames::default();
            let mut v = crate::model::list_dir(&key.0, key.1, &mut types).unwrap_or_default();
            crate::model::sort_entries(&mut v, SortKey::Name, true);
            if let Some(m) = PC_LISTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                m.insert(key, (std::time::Instant::now(), Some(Arc::new(v)), false));
            }
            crate::win::wake();
        });
    }
    slot.1.clone()
}

/// “Reading…” with a spinner — only when the reading takes long: a big folder or archive appears within a few
/// frames, and the text would only flicker (0.46.3). Until then the place is empty.
fn busy(ui: &mut Ui, uid: u64, text: &str) {
    let id = egui::Id::unique(("busy-since", uid, text));
    let now = ui.input(|i| i.time);
    // the countdown is from the first frame in which the text was needed (not from an earlier read of the same tab);
    // the frame number is taken before data_mut: calling the context inside it would lock the window
    let pass = ui.ctx().cumulative_pass_nr();
    let since = ui.data_mut(|d| {
        let last = egui::Id::unique(("busy-seen", uid));
        let fresh = d.get_temp::<u64>(last) != Some(pass.saturating_sub(1)) && d.get_temp::<u64>(last) != Some(pass);
        d.insert_temp(last, pass);
        if fresh {
            d.insert_temp(id, now);
        }
        *d.get_temp_mut_or_insert_with(id, || now)
    });
    if now - since < 0.3 {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        return;
    }
    ui.add(egui::Spinner::new());
    ui.weak(text);
}
