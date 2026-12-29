//! The menu bar (File, Edit, FTP, Tools, Settings) and the mechanics of the built-in menus: buffering items by
//! groups, hiding, order, editing mode (0.30–0.33). Moved out of chrome.rs (0.33).

use super::*;
use super::chrome::*;

// Built-in menus (0.30 — hiding, 0.31 — order, 0.33 — moving between groups): the state while the menu bar is drawn.
// In the menus “File”…“Settings” the items are not drawn at once but collected into groups (between separators and
// submenus) and drawn in the saved order (`NavPrefs.menu_order`). A moved item (`NavPrefs.menu_place`) goes to a
// “pool” and is drawn in its target group: if the target comes later in the menu — in the same frame, if earlier —
// from the previous frame's pool (pools are separate for each window). Since 0.34 closed top-level menus are built
// every frame too — “dry”, in an invisible `Ui` (`MENU_DRY`): this way an item can be moved to another menu (its
// items and groups are known even when the menu is closed). Since 0.35 closed submenus are built “dry” as well, and
// the neighbouring group is simply the next one in menu order at any level: the outermost item goes into a submenu,
// out of a submenu and between menus.
pub(super) struct MenuItem {
    key: String,
    /// Key of the group where the item stands by default.
    home: String,
    label: Caption,
    ic: Option<TextureId>,
    shortcut: String,
    /// `None` — the action has already been taken (the item was pressed from a custom toolbar, `request_item`).
    action: Option<Action>,
    enabled: bool,
}

thread_local! {
    /// Items are being drawn in menus that can be edited (File … Settings).
    static MENU_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Editing mode: every item has a “show” mark; two buttons at the bottom of the menu move the clicked item.
    static MENU_EDIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The item selected in editing mode (its key).
    static MENU_SEL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// The button pressed at the bottom of the menu: −1 — up, 1 — down.
    static MENU_DO: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// The selected item in the menu being drawn: (level, up, down); Some(true) — it will go to the neighbouring
    /// group.
    static MENU_CAN: std::cell::Cell<Option<(usize, Option<bool>, Option<bool>)>> = const { std::cell::Cell::new(None) };
    static MENU_HIDDEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_ORDER: std::cell::RefCell<std::collections::BTreeMap<String, Vec<String>>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// The item whose mark has just been changed.
    static MENU_TOGGLED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// New order of a group: (group key, labels).
    static MENU_REORDER: std::cell::RefCell<Option<(String, Vec<String>)>> = const { std::cell::RefCell::new(None) };
    /// Stack of groups waiting to be drawn (a level is a menu or a submenu).
    static MENU_STACK: std::cell::RefCell<Vec<Grp>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_PLACE: std::cell::RefCell<std::collections::BTreeMap<String, String>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// Moved items of this frame and the previous one: (key of the target group, item).
    static MENU_POOL: std::cell::RefCell<Vec<(String, MenuItem)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_POOL_PREV: std::cell::RefCell<Vec<(String, MenuItem)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Drawn groups of this frame and the previous one: (level, group key, items in the shown order); the key "" is
    /// the border of a submenu.
    static MENU_SEQ: std::cell::RefCell<Vec<(usize, String, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_SEQ_PREV: std::cell::RefCell<Vec<(usize, String, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// State of the previous frame for each window: (pool, groups).
    static MENU_FRAMES: std::cell::RefCell<std::collections::BTreeMap<u32, (Vec<(String, MenuItem)>, Vec<(usize, String, Vec<String>)>)>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// A closed menu is being built “dry”: items are collected and moved but not drawn.
    static MENU_DRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A move with an arrow in this frame.
    static MENU_MOVE: std::cell::RefCell<Option<MenuMove>> = const { std::cell::RefCell::new(None) };
    /// Pressed items (`App` takes the actions after `menu_bar`).
    static MENU_CLICKS: std::cell::RefCell<Vec<Action>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Whether anything was drawn after the last separator (so that there are no two separators in a row).
    static MENU_DREW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// An item pressed from a custom toolbar (0.42): (key, whether one full build of the menu has already passed).
    /// Only for the window it was pressed in: two windows build their menus in turn, and the other one has other files chosen.
    static MENU_WANT: std::cell::RefCell<Option<(String, bool, egui::ViewportId)>> = const { std::cell::RefCell::new(None) };
    /// Name of the top-level menu being built now.
    static MENU_TOP: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// Items of the built-in menus: (menu, key) — of this frame and of the last complete one.
    static MENU_CAT_CUR: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_CAT: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run an item of a built-in menu by its key (label) — from a custom toolbar (`m:key`). The action is taken during
/// the next build of the menu (menus are built every frame, closed ones “dry”).
pub(super) fn request_item(key: &str, window: egui::ViewportId) {
    MENU_WANT.set(Some((key.to_string(), false, window)));
}

/// After `menu_bar`: if the requested item did not turn up in a whole build, returns its key.
pub(super) fn missed_item(window: egui::ViewportId) -> Option<String> {
    MENU_WANT.with_borrow_mut(|w| match w {
        Some((_, _, of)) if *of != window => None,
        Some((_, true, _)) => w.take().map(|x| x.0),
        Some((_, armed, _)) => {
            *armed = true;
            None
        }
        None => None,
    })
}

/// Items of the built-in menus (top-level menu, key) — for the editor of custom toolbars.
pub(crate) fn menu_catalog() -> Vec<(String, String)> {
    MENU_CAT.with_borrow(|c| c.clone())
}

/// A group of items at a level of the stack: the items and the key (the first item in the default order, even if it
/// was moved).
#[derive(Default)]
pub(super) struct Grp {
    items: Vec<MenuItem>,
    key: Option<String>,
}

/// Moving an item to the neighbouring group: the item, its default group, the target group and its new order.
pub(super) struct MenuMove {
    pub item: String,
    pub home: String,
    pub target: String,
    pub order: Vec<String>,
}

/// Moving an item with an arrow in this frame.
pub(super) fn take_menu_move() -> Option<MenuMove> {
    MENU_MOVE.take()
}

/// The neighbouring group by the previous frame's groups in menu order: `dir` −1 — the previous one, +1 — the next
/// one. The level does not matter (0.35): a group before a submenu neighbours the submenu's first group, the
/// submenu's last group — the group after it; the last groups of a menu — the first groups of the next menu (0.34).
fn neighbour(seq: &[(usize, String, Vec<String>)], gkey: &str, dir: isize) -> Option<(String, Vec<String>)> {
    let i = seq.iter().position(|(_, k, _)| k == gkey)?;
    let mut j = i as isize + dir;
    while j >= 0 && (j as usize) < seq.len() {
        let (_, k, keys) = &seq[j as usize];
        // borders of menus and submenus (the key "") are skipped
        if !k.is_empty() {
            return Some((k.clone(), keys.clone()));
        }
        j += dir;
    }
    None
}

/// The item whose mark was changed in this frame (`App` applies it after `menu_bar`).
pub(super) fn take_menu_toggle() -> Option<String> {
    MENU_TOGGLED.take()
}

/// The new order of a group of items changed with the arrows in this frame.
pub(super) fn take_menu_reorder() -> Option<(String, Vec<String>)> {
    MENU_REORDER.take()
}

/// Actions of the pressed items of the built-in menus.
pub(super) fn take_menu_clicks() -> Vec<Action> {
    MENU_CLICKS.take()
}

/// The item that turns editing on/off cannot be hidden.
pub(super) const MENU_EDIT_LABEL: TextKey = k!("Налаштувати пункти меню…");

/// Order of a group's items by the saved list (new items — in the default order at the end).
pub(crate) fn order_items<T>(items: Vec<T>, key: impl Fn(&T) -> &str, saved: Option<&Vec<String>>) -> Vec<T> {
    let Some(saved) = saved else { return items };
    let mut v: Vec<(usize, usize, T)> = items
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let pos = saved.iter().position(|s| s == key(&t)).unwrap_or(saved.len() + i);
            (pos, i, t)
        })
        .collect();
    v.sort_by_key(|x| (x.0, x.1));
    v.into_iter().map(|x| x.2).collect()
}

/// Draw the group waiting at the top level of the stack.
pub(super) fn mflush(ui: &mut Ui) {
    let (grp, depth) = MENU_STACK.with_borrow_mut(|s| (s.last_mut().map(std::mem::take).unwrap_or_default(), s.len()));
    // the key of a group is the first item in the default order
    let Some(gkey) = grp.key else { return };
    let mut items = grp.items;
    // items moved here: from this frame (the source is above) and from the previous one (the source is below)
    for pool in [&MENU_POOL, &MENU_POOL_PREV] {
        pool.with_borrow_mut(|p| {
            let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(p).into_iter().partition(|(t, _)| *t == gkey);
            *p = rest;
            items.extend(mine.into_iter().map(|(_, m)| m));
        });
    }
    // the same item could come from both pools — keep one
    let mut seen = std::collections::HashSet::new();
    items.retain(|m| seen.insert(m.key.clone()));
    if items.is_empty() {
        return;
    }
    let items = MENU_ORDER.with_borrow(|o| order_items(items, |m| m.key.as_str(), o.get(&gkey)));
    let keys: Vec<String> = items.iter().map(|m| m.key.clone()).collect();
    MENU_SEQ.with_borrow_mut(|s| s.push((depth, gkey.clone(), keys.clone())));
    if MENU_DRY.get() {
        return;
    }
    let edit = MENU_EDIT.get();
    let n = items.len();
    // neighbouring groups (for moving the outermost items) — by the previous frame
    let (prev_g, next_g) = if edit {
        MENU_SEQ_PREV.with_borrow(|s| (neighbour(s, &gkey, -1), neighbour(s, &gkey, 1)))
    } else {
        (None, None)
    };
    for (i, m) in items.into_iter().enumerate() {
        let hidden = m.key != MENU_EDIT_LABEL.id() && MENU_HIDDEN.with_borrow(|h| h.contains(&m.key));
        if edit {
            ui.horizontal(|ui| {
                if m.key == MENU_EDIT_LABEL.id() {
                    ui.add_space(ui.spacing().interact_size.y + ui.spacing().item_spacing.x);
                } else {
                    let mut on = !hidden;
                    if ui.checkbox(&mut on, "").on_hover_text(crate::i18n::t("Показувати цей пункт")).changed() {
                        MENU_TOGGLED.set(Some(m.key.clone()));
                    }
                }
                let mv = |d: isize| {
                    let mut k = keys.clone();
                    k.swap(i, (i as isize + d) as usize);
                    MENU_REORDER.set(Some((gkey.clone(), k)));
                };
                // the outermost item goes to the neighbouring group (to the end of the previous one / the start of
                // the next one)
                let cross = |target: &Option<(String, Vec<String>)>, at_end: bool| {
                    if let Some((t, tk)) = target {
                        let mut order: Vec<String> = tk.iter().filter(|x| **x != m.key).cloned().collect();
                        if at_end {
                            order.push(m.key.clone());
                        } else {
                            order.insert(0, m.key.clone());
                        }
                        MENU_MOVE.set(Some(MenuMove { item: m.key.clone(), home: m.home.clone(), target: t.clone(), order }));
                    }
                };
                let sel = MENU_SEL.with_borrow(|s| s.as_deref() == Some(m.key.as_str()));
                if sel {
                    let up = if i > 0 { Some(false) } else { prev_g.as_ref().map(|_| true) };
                    let down = if i + 1 < n { Some(false) } else { next_g.as_ref().map(|_| true) };
                    MENU_CAN.set(Some((depth, up, down)));
                    match MENU_DO.take() {
                        -1 if i > 0 => mv(-1),
                        -1 => cross(&prev_g, true),
                        1 if i + 1 < n => mv(1),
                        1 => cross(&next_g, false),
                        _ => {}
                    }
                }
                let bg = ui.painter().add(egui::Shape::Noop);
                // as wide as the menu: the keys stand in one column, and the whole row is highlighted
                let room = vec2(ui.available_width(), ui.spacing().interact_size.y);
                let r = ui.allocate_ui_with_layout(room, Layout::top_down_justified(Align::LEFT), |ui| crate::menuicons::item(ui, !hidden, m.ic, m.label.clone(), m.shortcut.as_str())).inner;
                if sel {
                    ui.painter().set(bg, egui::Shape::rect_filled(r.rect, 4.0, crate::theme::pal().accent.gamma_multiply(0.45)));
                }
                // a hidden item is disabled, but it can be selected too
                if ui.interact(r.rect, r.id.with("pick"), egui::Sense::click()).clicked() {
                    MENU_SEL.set(Some(m.key.clone()));
                    ui.ctx().request_repaint();
                }
            });
            MENU_DREW.set(true);
            continue;
        }
        if hidden {
            continue;
        }
        MENU_DREW.set(true);
        if crate::menuicons::item(ui, m.enabled, m.ic, m.label.clone(), m.shortcut.as_str()).clicked() {
            if let Some(a) = m.action {
                MENU_CLICKS.with_borrow_mut(|c| c.push(a));
            }
            ui.close();
        }
    }
}

/// A separator in a built-in menu (closes the group; two in a row are not drawn).
pub(super) fn msep(ui: &mut Ui) {
    mflush(ui);
    if MENU_DREW.get() {
        ui.separator();
        MENU_DREW.set(false);
    }
}

/// Submenus have no mark in editing mode: their icons stand under the icons of the items, not under the marks.
fn indented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if !(MENU_SCOPE.get() && MENU_EDIT.get()) {
        return add(ui);
    }
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().interact_size.y + ui.spacing().item_spacing.x);
        let room = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(room, Layout::top_down_justified(Align::LEFT), add).inner
    })
    .inner
}

/// A menu or submenu with its own level of groups.
pub(super) fn msub(ui: &mut Ui, title: TextKey, f: impl FnOnce(&mut Ui)) {
    mflush(ui);
    // a closed menu or submenu (File, Edit… and their submenus) is built “dry” (0.34 — menus, 0.35 — submenus)
    let scoped = MENU_SCOPE.get();
    let mut f = Some(f);
    // a submenu inside a menu has an icon in the icon column; the names in the menu bar have none
    let nested = egui::containers::menu::is_in_menu(ui);
    if scoped && !nested {
        MENU_TOP.set(title.id().to_string());
    }
    let mut body = |ui: &mut Ui| {
        if let Some(f) = f.take() {
            sub_body(ui, f);
        }
    };
    let opened = if nested {
        indented(ui, |ui| crate::menuicons::submenu(ui, title, &mut body).inner.is_some())
    } else {
        bar_button(ui, title.t(), &mut body)
    };
    if scoped && !opened {
        if let Some(f) = f.take() {
            let mut dry = ui.new_child(egui::UiBuilder::new().invisible());
            let was = MENU_DRY.replace(true);
            sub_body(&mut dry, f);
            MENU_DRY.set(was);
        }
    }
    MENU_DREW.set(true);
}

/// A menu of the menu bar. egui gives the buttons of a menu bar 2 points of room at the sides: the highlight under the mouse
/// looked cut off right at the letters. true — the menu is open.
fn bar_button(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) -> bool {
    let was = std::mem::replace(&mut ui.spacing_mut().button_padding.x, 6.0);
    let open = ui.menu_button(title, f).inner.is_some();
    ui.spacing_mut().button_padding.x = was;
    open
}

/// A button of the editing mode with a visible edge: in menus and in the menu bar egui draws none, and it looked like a label.
/// The menus give their buttons 2 points of room at the sides, too little for an edge.
fn edge(ui: &mut Ui, enabled: bool, name: TextKey) -> egui::Response {
    let was = std::mem::replace(&mut ui.spacing_mut().button_padding.x, 8.0);
    let b = crate::menuicons::gbutton(ui, name).stroke(egui::Stroke::new(1.0_f32, crate::theme::pal().hidden));
    let r = ui.add_enabled(enabled, b);
    ui.spacing_mut().button_padding.x = was;
    r
}

/// The bottom of a menu in editing mode: two buttons that move the selected item (0.46.35).
fn move_buttons(ui: &mut Ui, depth: usize) {
    // the selected item is in this menu, not in the one it was opened from
    let (up, down) = match MENU_CAN.get() {
        Some((d, up, down)) if d == depth => {
            MENU_CAN.set(None);
            (up, down)
        }
        _ => (None, None),
    };
    ui.separator();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (name, can, cross, d) in [(k!("⏶ Вище"), up, k!("У попередню групу (підменю чи меню)"), -1), (k!("⏷ Нижче"), down, k!("У наступну групу (підменю чи меню)"), 1)] {
            let mut r = edge(ui, can.is_some(), name).on_disabled_hover_text(crate::i18n::t("Клацніть пункт у списку, щоб пересунути його"));
            if can == Some(true) {
                r = r.on_hover_text(cross.t());
            }
            if r.clicked() {
                MENU_DO.set(d);
                ui.ctx().request_repaint();
            }
        }
    });
}

/// Content of a menu or submenu: its own level of groups, the borders go to `MENU_SEQ`.
fn sub_body(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    let depth = MENU_STACK.with_borrow_mut(|s| {
        s.push(Grp::default());
        s.len()
    });
    // borders of the submenu: a move does not go beyond them
    MENU_SEQ.with_borrow_mut(|s| s.push((depth - 1, String::new(), Vec::new())));
    let drew = MENU_DREW.replace(false);
    f(ui);
    mflush(ui);
    if MENU_EDIT.get() && MENU_SCOPE.get() && !MENU_DRY.get() {
        move_buttons(ui, depth);
    }
    MENU_STACK.with_borrow_mut(|s| s.pop());
    MENU_SEQ.with_borrow_mut(|s| s.push((depth - 1, String::new(), Vec::new())));
    MENU_DREW.set(drew);
}

/// A menu item with an icon (in the built-in menus it goes into a group, with regard to hidden items and the order).
pub(super) fn mii(ui: &mut Ui, acts: &mut Vec<Action>, ic: Option<TextureId>, label: impl Into<Caption>, shortcut: &str, a: Action) {
    miie(ui, acts, true, ic, label, shortcut, a)
}

pub(super) fn miie(ui: &mut Ui, acts: &mut Vec<Action>, enabled: bool, ic: Option<TextureId>, label: impl Into<Caption>, shortcut: &str, a: Action) {
    let label = label.into();
    if MENU_SCOPE.get() && MENU_STACK.with_borrow(|s| !s.is_empty()) {
        let key = label.id().to_string();
        if key != MENU_EDIT_LABEL.id() {
            MENU_CAT_CUR.with_borrow_mut(|c| c.push((MENU_TOP.with_borrow(|t| t.clone()), key.clone())));
        }
        // an item pressed from a custom toolbar: the action goes straight to the pressed ones
        let wanted = MENU_WANT.with_borrow(|w| w.as_ref().is_some_and(|(k, _, of)| *k == key && *of == ui.ctx().viewport_id()));
        let action = if wanted {
            MENU_WANT.set(None);
            if enabled {
                MENU_CLICKS.with_borrow_mut(|c| c.push(a));
            }
            None
        } else {
            Some(a)
        };
        MENU_STACK.with_borrow_mut(|s| {
            let g = s.last_mut().unwrap();
            let home = g.key.get_or_insert_with(|| key.clone()).clone();
            let target = MENU_PLACE.with_borrow(|p| p.get(&key).filter(|t| **t != home).cloned());
            let it = MenuItem { key, home, label, ic, shortcut: shortcut.to_string(), action, enabled };
            match target {
                Some(t) => MENU_POOL.with_borrow_mut(|p| p.push((t, it))),
                None => g.items.push(it),
            }
        });
        return;
    }
    if crate::menuicons::item(ui, enabled, ic, label, shortcut).clicked() {
        acts.push(a);
        ui.close();
    }
}

impl App {
    pub(super) fn menu_bar(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        let p = self.active;
        let loc = self.tab(p).loc.clone();
        let cur_tab = self.panes[p].active;
        let cur_dir = self.cur_dir(p);
        let fmt = self.tab(p).fmt.clone();
        let fmt_src = self.tab(p).fmt_src.clone();
        let colls = self.coll_names();
        let in_coll = matches!(self.tab(p).loc, Loc::Collection(_));
        let in_ftp = matches!(self.tab(p).loc, Loc::Ftp(..));
        let can_restore = matches!(self.tab(p).loc, Loc::Recycle) && !self.sel().is_empty();
        let layouts: Vec<String> = self.layouts.iter().map(|l| l.name.clone()).collect();
        let sites = self.ftp_sites.clone();
        let thumbs = self.tab(p).fmt.view == ViewMode::Thumbs;
        // items have icons of the menu set; only names of saved servers need one from Windows (≈ 1–9 ms on the first
        // frame, so it is not asked for without need)
        let i_world = if sites.is_empty() { None } else { self.icons.stock(&ctx, si::WORLD) };
        let secondary = self.in_secondary();
        let menu_edit = self.menu_edit;
        MENU_EDIT.set(menu_edit);
        MENU_CAN.set(None);
        if !menu_edit {
            MENU_SEL.set(None);
            MENU_DO.set(0);
        }
        MENU_HIDDEN.set(self.nav.menu_hidden.clone());
        MENU_ORDER.set(self.nav.menu_order.clone());
        MENU_TOGGLED.set(None);
        MENU_REORDER.set(None);
        MENU_MOVE.set(None);
        MENU_PLACE.set(self.nav.menu_place.clone());
        // the pool and the groups of this window's previous frame
        let win = self.cur_win();
        let (pool, seq) = MENU_FRAMES.with_borrow_mut(|f| f.remove(&win)).unwrap_or_default();
        MENU_POOL_PREV.set(pool);
        MENU_SEQ_PREV.set(seq);
        MENU_POOL.set(Vec::new());
        MENU_SEQ.set(Vec::new());
        let user_menus: Vec<(String, Vec<String>)> = self.nav.user_bars.iter().filter(|b| b.visible && b.place == crate::userbars::MENU).map(|b| (b.name.clone(), b.items.clone())).collect();
        let bar_names: Vec<(String, bool, u8)> = self.nav.user_bars.iter().map(|b| (b.name.clone(), b.visible, b.place)).collect();
        egui::Panel::top("menu").show(root, |ui| {
            // in editing mode a click on the mark does not close the menu
            let bar_cfg = if menu_edit {
                egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            } else {
                egui::containers::menu::MenuConfig::new()
            };
            egui::MenuBar::new().config(bar_cfg).ui(ui, |ui| {
                let a = &mut self.actions;
                ui.spacing_mut().item_spacing.x = 1.0; // the buttons have room of their own (`bar_button`)
                MENU_SCOPE.set(true);
                MENU_STACK.set(vec![Grp::default()]);
                MENU_DREW.set(false);
                msub(ui, k!("Файл"), |ui| {
                    mii(ui, a, None, k!("Нова вкладка"), "Ctrl+T", Action::NewTab(p, loc.clone()));
                    mii(ui, a, None, k!("Відновити закриту вкладку"), "Ctrl+Shift+T", Action::RestoreTab);
                    mii(ui, a, None, k!("Закрити вкладку"), "Ctrl+W", Action::CloseTab(p, cur_tab));
                    msep(ui);
                    mii(ui, a, None, k!("Нове вікно"), "Ctrl+N", Action::NewWindow);
                    if secondary {
                        mii(ui, a, None, k!("Закрити це вікно"), "", Action::CloseWindow);
                    }
                    msep(ui);
                    mii(ui, a, None, k!("Нова тека"), "F7", Action::StartNewFolder);
                    mii(ui, a, None, k!("Властивості"), "Alt+Enter", Action::Properties);
                    msep(ui);
                    mii(ui, a, None, k!("Друк списку файлів…"), "Ctrl+P", Action::PrintList);
                    msep(ui);
                    mii(ui, a, None, k!("Вихід із «Теки»"), "Alt+F4", Action::Exit);
                });
                msub(ui, k!("Правка"), |ui| {
                    mii(ui, a, None, k!("Скасувати дію"), "Ctrl+Z", Action::UndoRename);
                    mii(ui, a, None, k!("Журнал операцій…"), "Ctrl+Shift+J", Action::ShowJobs);
                    msep(ui);
                    mii(ui, a, None, k!("Вирізати"), "Ctrl+X", Action::ClipCopy(true));
                    mii(ui, a, None, k!("Копіювати"), "Ctrl+C", Action::ClipCopy(false));
                    mii(ui, a, None, k!("Вставити"), "Ctrl+V", Action::Paste);
                    msep(ui);
                    mii(ui, a, None, k!("Копіювати назви"), "", Action::CopyNames);
                    mii(ui, a, None, k!("Копіювати повні шляхи"), "Ctrl+Shift+C", Action::CopyPath);
                    msub(ui, k!("Копіювати інше"), |ui| {
                        mii(ui, a, None, k!("Список для Excel"), "", Action::CopyList);
                        mii(ui, a, None, k!("Експорт у CSV…"), "", Action::ExportList);
                    });
                    msep(ui);
                    mii(ui, a, None, k!("Обчислити розміри тек"), "", Action::ComputeSizes);
                    mii(ui, a, None, check(self.folder_sizes, k!("Розміри тек завжди")), "", Action::ToggleFolderSizes);
                    msep(ui);
                    mii(ui, a, None, k!("Виділити все"), "Ctrl+A", Action::SelectAll);
                    mii(ui, a, None, k!("Виділити за шаблоном…"), "+", Action::StartSelectPattern(false));
                    mii(ui, a, None, k!("Інвертувати виділення"), "Ctrl+I", Action::InvertSelection);
                    mii(ui, a, None, check(self.nav.checkboxes, k!("Режим прапорців")), "", Action::ToggleCheckboxes);
                    mii(ui, a, None, check(self.nav.power_select, k!("Режим Power (виділення не скидається)")), "", Action::TogglePower);
                    mii(ui, a, None, k!("Виділити за умовами… (розмір, дата, атрибути)"), "Ctrl+Shift+A", Action::StartSelectAdvanced);
                    let names: Vec<String> = self.filters.iter().map(|f| f.name.clone()).collect();
                    msub(ui, k!("Виділити за фільтром"), |ui| {
                        if names.is_empty() {
                            ui.label(RichText::new(crate::i18n::t("Бібліотека фільтрів порожня")).color(dim()));
                        }
                        for (i, n) in names.iter().enumerate() {
                            mii(ui, a, None, crate::menuicons::raw(n), "", Action::SelectFilter(i, true));
                        }
                        msep(ui);
                        mii(ui, a, None, k!("Бібліотека фільтрів…"), "", Action::OpenFilters);
                    });
                    msub(ui, k!("Зняти виділення за фільтром"), |ui| {
                        for (i, n) in names.iter().enumerate() {
                            mii(ui, a, None, crate::menuicons::raw(n), "", Action::SelectFilter(i, false));
                        }
                    });
                    msub(ui, k!("Порівняти з іншою панеллю"), |ui| {
                        use crate::pane::CmpSel;
                        mii(ui, a, None, k!("Виділити відмінні (розмір чи дата)"), "Ctrl+Alt+D", Action::CompareSelect(CmpSel::Different));
                        mii(ui, a, None, k!("Виділити, яких немає в іншій панелі"), "", Action::CompareSelect(CmpSel::Unique));
                        mii(ui, a, None, k!("Виділити новіші"), "", Action::CompareSelect(CmpSel::Newer));
                        mii(ui, a, None, k!("Виділити однакові"), "", Action::CompareSelect(CmpSel::Same));
                    });
                    msub(ui, k!("Виділити інше"), |ui| {
                        mii(ui, a, None, k!("Файли того ж типу"), "", Action::SelectSameType);
                        mii(ui, a, None, k!("Порожні теки"), "", Action::SelectEmptyDirs);
                        mii(ui, a, None, k!("Зняти виділення за шаблоном…"), "−", Action::StartSelectPattern(true));
                        mii(ui, a, None, k!("Зняти виділення"), "Esc", Action::ClearSelection);
                    });
                    msep(ui);
                    mii(ui, a, None, k!("Перейменувати"), "F2", Action::StartRename);
                    miie(ui, a, can_restore, None, k!("Відновити з Кошика"), "", Action::RecycleRestore);
                    mii(ui, a, None, k!("Пакетне перейменування…"), "Shift+F2", Action::StartBatchRename);
                });
                msub(ui, k!("Сервери"), |ui| {
                    mii(ui, a, None, k!("Підключитися…"), "Ctrl+Q", Action::FtpConnect);
                    mii(ui, a, None, k!("Адресна книга…"), "Ctrl+Shift+Q", Action::AddressBook);
                    miie(ui, a, in_ftp, None, k!("Додати до адресної книги"), "", Action::AddToAddressBook);
                    msep(ui);
                    mii(ui, a, None, k!("Підключити мережевий диск…"), "", Action::NetMap(None));
                    mii(ui, a, None, k!("Відключити мережевий диск…"), "", Action::NetUnmap(None));
                    if !sites.is_empty() {
                        msep(ui);
                        // the width of the menu follows the items above (not the available space: right_to_left over
                        // the whole available width stretched the menu to half the screen)
                        let menu_w = ui.min_rect().width();
                        for (i, s) in sites.iter().enumerate() {
                            // on the right, at the edge of the menu, a pencil: change the address, the user, the
                            // port (0.46.7)
                            ui.horizontal(|ui| {
                                let r = crate::menuicons::item(ui, true, i_world, crate::menuicons::raw(&s.name), "");
                                if r.clicked() {
                                    a.push(Action::GoPath(p, s.url.clone()));
                                    ui.close();
                                }
                                r.on_hover_text(&s.url);
                                let rest = (menu_w - ui.min_rect().width() - ui.spacing().item_spacing.x).max(20.0);
                                let h = ui.spacing().interact_size.y;
                                ui.allocate_ui_with_layout(egui::vec2(rest, h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add(crate::menuicons::gbutton(ui, k!("✏")).small()).on_hover_text(crate::i18n::t("Змінити підключення")).clicked() {
                                        a.push(Action::EditServer(i));
                                        ui.close();
                                    }
                                });
                            });
                        }
                    }
                });
                msub(ui, k!("Інструменти"), |ui| {
                    mii(ui, a, None, check(self.find_open, k!("Панель пошуку")), "Ctrl+F", Action::OpenSearch);
                    let menu_custom: Vec<(usize, String, String)> = self.custom.iter().enumerate().filter(|(_, c)| c.in_menu).map(|(i, c)| (i, c.label.clone(), c.key.clone())).collect();
                    if !menu_custom.is_empty() {
                        msep(ui);
                        for (i, l, k) in menu_custom {
                            mii(ui, a, None, crate::menuicons::raw(format!("▶ {l}")), &crate::keys::display(&k), Action::RunCustom(i));
                        }
                        msep(ui);
                    }
                    mii(ui, a, None, k!("Синхронізувати теки…"), "Ctrl+Shift+S", Action::OpenSync);
                    mii(ui, a, None, k!("Бібліотека фільтрів…"), "", Action::OpenFilters);
                    let tasks: Vec<String> = self.sync_tasks.iter().map(|t| t.name.clone()).collect();
                    if !tasks.is_empty() {
                        msub(ui, k!("Завдання синхронізації"), |ui| {
                            for (i, n) in tasks.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.button(n).clicked() {
                                        a.push(Action::OpenSyncTask(i));
                                        ui.close();
                                    }
                                    if ui.add(crate::menuicons::gbutton(ui, k!("🗑")).small()).on_hover_text(crate::i18n::t("Видалити завдання")).clicked() {
                                        a.push(Action::DeleteSyncTask(i));
                                    }
                                });
                            }
                        });
                    }
                    mii(ui, a, None, k!("Знайти дублікати…"), "Ctrl+Shift+D", Action::OpenDupes);
                    mii(ui, a, None, k!("Плоский вигляд (усі файли підтек)"), "Ctrl+Shift+E", Action::ToggleFlat(p));
                    msep(ui);
                    mii(ui, a, None, k!("Журнал операцій"), "Ctrl+Shift+J", Action::ShowJobs);
                    msep(ui);
                    mflush(ui);
                    indented(ui, |ui| crate::list::file_tools_menu(ui, a, &colls, in_coll, None));
                    mii(ui, a, None, k!("Зведення типів файлів…"), "", Action::TypeSummary);
                    msep(ui);
                    mii(ui, a, None, k!("Стерти без відновлення…"), "", Action::StartErase);
                    let root = self.panes[p].tab().loc.dir().and_then(|d| d.ancestors().last()).map(Path::to_path_buf).unwrap_or_default();
                    mii(ui, a, None, k!("Стерти вільне місце…"), "", Action::StartWipe(root));
                    msep(ui);
                    mii(ui, a, None, k!("Слайд-шоу (переглядач фото)"), "", Action::Slideshow);
                    mii(ui, a, None, k!("Перетворити зображення…"), "", Action::StartConvert);
                    msep(ui);
                    mii(ui, a, None, k!("Відкрити в Провіднику"), "", Action::OpenInExplorer);
                    mii(ui, a, None, k!("Панель керування"), "", Action::ControlPanel);
                    msep(ui);
                    mii(ui, a, None, k!("Термінал тут"), "", Action::Terminal);
                    mii(ui, a, None, k!("PowerShell тут"), "", Action::ShellHere { ps: true, admin: false });
                    mii(ui, a, None, k!("PowerShell тут (адміністратор)"), "", Action::ShellHere { ps: true, admin: true });
                    mii(ui, a, None, k!("Командний рядок тут"), "", Action::ShellHere { ps: false, admin: false });
                    mii(ui, a, None, k!("Командний рядок тут (адміністратор)"), "", Action::ShellHere { ps: false, admin: true });
                });
                msub(ui, k!("Налаштування"), |ui| {
                    mii(ui, a, None, k!("Налаштування…"), "Ctrl+,", Action::OpenSettings);
                    mii(ui, a, None, k!("Резервні копії налаштувань…"), "", Action::OpenBackups);
                    mii(ui, a, None, k!("Гарячі клавіші"), "", Action::ShowDialog(Dialog::Hotkeys));
                    mii(ui, a, None, MENU_EDIT_LABEL, "", Action::ToggleMenuEdit);
                    msub(ui, k!("Розкладки"), |ui| {
                        mii(ui, a, None, k!("Зберегти поточну як…"), "", Action::SaveLayout);
                        if !layouts.is_empty() {
                            msep(ui);
                            for n in &layouts {
                                mii(ui, a, None, crate::menuicons::raw(n), "", Action::ApplyLayout(n.clone()));
                            }
                            msep(ui);
                            msub(ui, k!("Видалити"), |ui| {
                                for n in &layouts {
                                    mii(ui, a, None, crate::menuicons::raw(n), "", Action::DeleteLayout(n.clone()));
                                }
                            });
                        }
                    });
                    msep(ui);
                    mii(ui, a, None, k!("Перезапустити від імені адміністратора"), "", Action::RestartAdmin);
                    msep(ui);
                    mii(ui, a, None, k!("Про програму"), "", Action::ShowDialog(Dialog::About));
                });
                mflush(ui);
                MENU_STACK.set(Vec::new());
                MENU_SCOPE.set(false);
                let cat = MENU_CAT_CUR.take();
                if !cat.is_empty() {
                    MENU_CAT.set(cat);
                }
                // items whose target group has already been drawn in this frame go to the next frame
                MENU_FRAMES.with_borrow_mut(|f| f.insert(win, (MENU_POOL.take(), MENU_SEQ.take())));
                if menu_edit {
                    ui.add_space(8.0);
                    crate::menuicons::glabel(ui, k!("✎ Редагування меню"), Some(crate::theme::pal().accent), |t| RichText::new(t))
                        .on_hover_text(crate::i18n::t("Відкрийте меню: позначка — показувати пункт; щоб пересунути пункт, клацніть його й натискайте «Вище» чи «Нижче» внизу меню (крайній переходить у сусідню групу, підменю чи меню)"));
                    ui.add_space(8.0);
                    if edge(ui, true, k!("✔ Готово")).clicked() {
                        a.push(Action::ToggleMenuEdit);
                    }
                    ui.add_space(8.0);
                    if edge(ui, true, k!("↺ Типові")).on_hover_text(crate::i18n::t("Показати всі пункти й повернути типовий порядок")).clicked() {
                        a.push(Action::ResetMenus);
                    }
                }
                // custom menus (0.29)
                for (name, items) in &user_menus {
                    bar_button(ui, name.as_str(), |ui| {
                        for id in items {
                            if id == "sep" {
                                ui.separator();
                            } else if ui.add(crate::userbars::button(ui.ctx(), id)).clicked() {
                                a.push(Action::UserItem(id.clone()));
                                ui.close();
                            }
                        }
                        if items.is_empty() {
                            ui.add_enabled(false, Button::new(crate::i18n::t("(порожньо — додайте команди в налаштуваннях)")));
                        }
                    });
                }

                // on the right: View / Folder / Panes with toggles, search
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    // a narrow window: what does not fit is hidden (first the toggles — they are in the menu too,
                    // then the search field, and finally the three menus fold into one “»”)
                    // the three menus as wide as their names in this language, with the room of `bar_button` and the gaps
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let menus = [crate::i18n::t("Вигляд ▾"), crate::i18n::t("Тека ▾"), crate::i18n::t("Панелі ▾")].iter().map(|s| ui.painter().layout_no_wrap(s.to_string(), font.clone(), egui::Color32::WHITE).size().x + 12.0 + 3.0).sum::<f32>() + 6.0;
                    let fit = right_fit(ui.available_width(), menus);
                    let tg = fit.toggles;
                    if let Some(sw) = fit.search {
                    // one field instead of the pane's filter: typing filters the active pane's list at once, Enter
                    // also searches the subfolders
                    let qid = egui::Id::unique("quick-search");
                    if !ui.ctx().memory(|m| m.has_focus(qid)) && !self.focus_quick {
                        self.quick_search = self.panes[p].tab().filter.clone();
                    }
                    let r = ui
                        .add(TextEdit::singleline(&mut self.quick_search).id(qid).hint_text(crate::tr!("Пошук у «{}»", loc.title())).margin(egui::Margin::symmetric(9, 2)).desired_width(sw))
                        .on_hover_text(crate::i18n::t("Набирайте — список активної панелі фільтрується одразу (можна шаблони: *.txt).\nEnter — шукати і в підтеках відкритої теки, результат у цій же панелі.\nEsc — скинути. Клавіша: Ctrl+Shift+L"));
                    if self.focus_quick {
                        r.request_focus();
                        self.text_focus = true;
                        self.focus_quick = false;
                    }
                    if r.has_focus() {
                        self.text_focus = true;
                    }
                    if r.changed() {
                        a.push(Action::QuickFilter(self.quick_search.clone()));
                    }
                    if r.lost_focus() {
                        if ui.input(|i| i.key_pressed(Key::Enter)) && !self.quick_search.trim().is_empty() {
                            a.push(Action::QuickSearch(self.quick_search.trim().to_string()));
                        } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.quick_search.clear();
                            a.push(Action::QuickFilter(String::new()));
                        }
                    }
                    ui.add_space(8.0);
                    } else if self.focus_quick {
                        // the field is not visible (narrow window) — there is nowhere to put the focus
                        self.focus_quick = false;
                    }
                    let (dual, linked, vertical, show_hidden, folder_sizes, show_tree, show_viewer, fav_bar) = (self.dual, self.linked, self.nav.vertical, self.show_hidden, self.folder_sizes, self.show_tree, self.show_viewer, self.fav_bar);
                    let m_panes = |ui: &mut Ui, a: &mut Vec<Action>| {
                        mi(ui, a, check(dual, k!("Дві панелі")), "F6", Action::ToggleDual);
                        mi(ui, a, k!("Поміняти панелі місцями"), "", Action::SwapPanes);
                        mi(ui, a, check(linked && dual, k!("Пов'язати панелі")), "Ctrl+Alt+L", Action::ToggleLink);
                        mi(ui, a, check(vertical, k!("Одна над одною")), "Ctrl+F6", Action::ToggleVertical);
                        mi(ui, a, k!("Перейти в іншу панель"), "Tab", Action::Activate(1 - p));
                        ui.separator();
                        mi(ui, a, k!("Зберегти розкладку…"), "", Action::SaveLayout);
                        for n in &layouts {
                            mi(ui, a, crate::menuicons::raw(n), "", Action::ApplyLayout(n.clone()));
                        }
                        ui.separator();
                        crate::menuicons::submenu(ui, k!("Власні панелі"), |ui| {
                            for (i, (n, vis, place)) in bar_names.iter().enumerate() {
                                let t = format!("{}  ({})", n, crate::userbars::PLACES.get(*place as usize).map_or("", |p| p.t()));
                                mi(ui, a, check(*vis, raw(t)), "", Action::ToggleUserBar(i));
                            }
                            if !bar_names.is_empty() {
                                ui.separator();
                            }
                            mi(ui, a, k!("Налаштувати панелі й меню…"), "", Action::SettingsPage(21));
                        });
                    };
                    let m_folder = |ui: &mut Ui, a: &mut Vec<Action>| {
                        mi(ui, a, k!("Нова тека"), "F7", Action::StartNewFolder);
                        mi(ui, a, k!("Оновити"), "F5", Action::Refresh(p));
                        mi(ui, a, k!("Редагувати шлях"), "Ctrl+L", Action::EditPath(p));
                        mi(ui, a, k!("Фільтр і пошук у теці"), "Ctrl+Shift+L", Action::FocusFilter);
                        mi(ui, a, check(show_hidden, k!("Приховані файли")), "Ctrl+H", Action::ToggleHidden);
                        mi(ui, a, check(folder_sizes, k!("Розміри тек")), "", Action::ToggleFolderSizes);
                        ui.separator();
                        ui.label(RichText::new(fmt_src.describe()).small().color(dim()));
                        if cur_dir.is_some() {
                            mi(ui, a, k!("Запам'ятати формат для цієї теки"), "", Action::FormatSave(p, false));
                            mi(ui, a, k!("Запам'ятати для теки й підтек"), "", Action::FormatSave(p, true));
                        }
                        if fmt_src.key().is_some() {
                            mi(ui, a, k!("Забути збережений формат"), "", Action::FormatForget(p));
                        }
                        mi(ui, a, k!("Зробити типовим для всіх тек"), "", Action::FormatMakeDefault);
                        mi(ui, a, k!("Скинути до типового"), "", Action::FormatReset);
                        if let Some(d) = &cur_dir {
                            ui.separator();
                            mi(ui, a, k!("★ Додати в обране"), "", Action::AddFavorite(d.clone()));
                        }
                    };
                    let m_view = |ui: &mut Ui, a: &mut Vec<Action>| {
                        crate::list::view_menu(ui, p, &fmt, a);
                        ui.separator();
                        mi(ui, a, check(show_tree, k!("Дерево тек")), "", Action::ToggleTree);
                        mi(ui, a, check(show_viewer, k!("Панель перегляду")), "F3", Action::ToggleViewer);
                        mi(ui, a, check(fav_bar, k!("Панель обраного")), "", Action::ToggleFavBar);
                        mi(ui, a, k!("Плоский вигляд"), "Ctrl+Shift+E", Action::ToggleFlat(p));
                    };
                    let link_tip = if self.linked { k!("Панелі пов'язані: перехід у підтеку чи вгору повторюється в іншій панелі. Клік — розв'язати (Ctrl+Alt+L)") } else { k!("Пов'язати панелі: гортати обидві разом (Ctrl+Alt+L)") };
                    if tg && toggle(ui, self.linked && self.dual, "link", link_tip) {
                        a.push(Action::ToggleLink);
                    }
                    if tg && toggle(ui, self.dual, "columns-2", k!("Дві панелі")) && !self.dual {
                        a.push(Action::ToggleDual);
                    }
                    if tg && toggle(ui, !self.dual, "square", k!("Одна панель")) && self.dual {
                        a.push(Action::ToggleDual);
                    }
                    if !fit.collapsed {
                        bar_button(ui, crate::i18n::t("Панелі ▾"), |ui| m_panes(ui, a));
                    }
                    if tg {
                        ui.add_space(6.0);
                    }
                    if tg && toggle(ui, self.folder_sizes, "ruler", k!("Розміри тек")) {
                        a.push(Action::ToggleFolderSizes);
                    }
                    if tg && toggle(ui, self.show_hidden, "eye", k!("Приховані файли (Ctrl+H)")) {
                        a.push(Action::ToggleHidden);
                    }
                    if !fit.collapsed {
                        bar_button(ui, crate::i18n::t("Тека ▾"), |ui| m_folder(ui, a));
                    }
                    if tg {
                        ui.add_space(6.0);
                    }
                    if tg && toggle(ui, self.show_viewer, "panel-right", k!("Панель перегляду (F3)")) {
                        a.push(Action::ToggleViewer);
                    }
                    if tg && toggle(ui, thumbs, "layout-grid", k!("Мініатюри (Ctrl+2) / таблиця (Ctrl+1)")) {
                        a.push(Action::SetView(p, if thumbs { ViewMode::Details } else { ViewMode::Thumbs }));
                    }
                    if tg && toggle(ui, self.show_tree, "folder-tree", k!("Дерево тек")) {
                        a.push(Action::ToggleTree);
                    }
                    if fit.collapsed {
                        let b = match crate::menuicons::icon(ui.ctx(), "chevrons-right", crate::menuicons::Tone::Text) {
                            Some(t) => Button::image(egui::Image::new(egui::load::SizedTexture::new(t, vec2(14.0, 14.0)))),
                            None => Button::new("»"),
                        };
                        let r = ui.add(b.frame(false)).on_hover_text(crate::i18n::t("Вигляд, Тека, Панелі"));
                        egui::Popup::menu(&r).show(|ui| {
                            ui.set_min_width(150.0);
                            crate::menuicons::submenu(ui, k!("Вигляд"), |ui| m_view(ui, a));
                            crate::menuicons::submenu(ui, k!("Тека"), |ui| m_folder(ui, a));
                            crate::menuicons::submenu(ui, k!("Панелі"), |ui| m_panes(ui, a));
                        });
                    } else {
                        bar_button(ui, crate::i18n::t("Вигляд ▾"), |ui| m_view(ui, a));
                    }
                });
            });
        });
    }
}

/// What to show on the right of the menu bar for the available width.
pub(super) struct RightFit {
    /// icon toggles (tree, thumbnails, preview, hidden, sizes, panes)
    pub toggles: bool,
    /// width of the search field; `None` — no field
    pub search: Option<f32>,
    /// the menus “View”, “Folder”, “Panes” are folded into one “»”
    pub collapsed: bool,
}

pub(super) fn right_fit(avail: f32, menus: f32) -> RightFit {
    // `menus` — the width of the three menus; approximate widths: eight toggles with gaps, a search field of 90…230
    const TOGGLES: f32 = 245.0;
    const SEARCH_MIN: f32 = 98.0;
    let search = |rest: f32| Some((rest - 11.0).clamp(90.0, 230.0));
    if avail >= menus + TOGGLES + SEARCH_MIN {
        RightFit { toggles: true, search: search(avail - menus - TOGGLES), collapsed: false }
    } else if avail >= menus + SEARCH_MIN {
        RightFit { toggles: false, search: search(avail - menus), collapsed: false }
    } else if avail >= menus {
        RightFit { toggles: false, search: None, collapsed: false }
    } else {
        RightFit { toggles: false, search: None, collapsed: true }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn right_side_fits() {
        let f = super::right_fit(900.0, 209.0);
        assert!(f.toggles && !f.collapsed && f.search == Some(230.0));
        // a little tight — the search field gets narrower, the toggles are still there
        let f = super::right_fit(560.0, 209.0);
        assert!(f.toggles && f.search.unwrap() < 230.0 && f.search.unwrap() >= 90.0);
        // narrower still — without the toggles
        let f = super::right_fit(400.0, 209.0);
        assert!(!f.toggles && f.search.is_some() && !f.collapsed);
        // only the three menus
        let f = super::right_fit(220.0, 209.0);
        assert!(!f.toggles && f.search.is_none() && !f.collapsed);
        // very narrow — a single “»” menu
        assert!(super::right_fit(100.0, 209.0).collapsed);
    }

    #[test]
    fn menu_neighbours() {
        let k = |d: usize, s: &str| (d, s.to_string(), vec![s.to_string()]);
        // the “File” menu (level 2): group А, a submenu (level 3: Б), group В; the borders are at the parent's level
        let seq = vec![k(1, ""), k(2, "А"), k(2, ""), k(3, "Б"), k(2, ""), k(2, "В"), k(1, ""), k(1, ""), k(2, "Г"), k(1, "")];
        // since 0.35 a submenu is a neighbour too: А ▼ → Б (into the submenu), Б ▲ → А, Б ▼ → В (out of the
        // submenu), В ▲ → Б
        assert_eq!(super::neighbour(&seq, "А", 1).map(|x| x.0), Some("Б".into()));
        assert_eq!(super::neighbour(&seq, "Б", -1).map(|x| x.0), Some("А".into()));
        assert_eq!(super::neighbour(&seq, "Б", 1).map(|x| x.0), Some("В".into()));
        assert_eq!(super::neighbour(&seq, "В", -1).map(|x| x.0), Some("Б".into()));
        assert_eq!(super::neighbour(&seq, "А", -1), None);
        // since 0.34 the next menu is a neighbour too (across the borders of the top level)
        assert_eq!(super::neighbour(&seq, "В", 1).map(|x| x.0), Some("Г".into()));
        assert_eq!(super::neighbour(&seq, "Г", -1).map(|x| x.0), Some("В".into()));
        assert_eq!(super::neighbour(&seq, "Г", 1), None);
    }

    #[test]
    fn menu_order() {
        let items = vec!["А", "Б", "В", "Г"];
        // without a saved order — as it is
        assert_eq!(super::order_items(items.clone(), |s| s, None), items);
        // a saved order; “Г”, a new item, is not in the list — at the end
        let saved = vec!["В".to_string(), "А".to_string(), "Б".to_string()];
        assert_eq!(super::order_items(items, |s| s, Some(&saved)), vec!["В", "А", "Б", "Г"]);
    }
}
