//! Рядок меню (Файл, Правка, FTP, Інструменти, Налаштування) і механіка вбудованих меню:
//! буферизація пунктів по групах, приховування, порядок, режим редагування (0.30–0.33).
//! Винесено з chrome.rs (0.33).

use super::*;
use super::chrome::*;

// Вбудовані меню (0.30 — приховування, 0.31 — порядок, 0.33 — перенесення між групами): стан на час
// малювання рядка меню. У меню «Файл»…«Налаштування» пункти не малюються одразу, а збираються в групи
// (між роздільниками й підменю) і малюються в збереженому порядку (`NavPrefs.menu_order`).
// Перенесений пункт (`NavPrefs.menu_place`) іде в «пул» і малюється в групі-цілі: якщо ціль іде в меню
// пізніше — у тому ж кадрі, якщо раніше — з пулу минулого кадру (пули — окремо для кожного вікна).
// З 0.34 закриті меню верхнього рівня теж будуються щокадру — «насухо», у невидимому `Ui` (`MENU_DRY`):
// так пункт можна перенести в інше меню (його пункти й групи відомі, навіть коли меню закрите).
// З 0.35 «насухо» будуються й закриті підменю, а сусідня група — просто наступна в порядку меню
// на будь-якому рівні: крайній пункт переходить у підменю, з підменю й між меню.
pub(super) struct MenuItem {
    key: String,
    /// Ключ групи, де пункт стоїть типово.
    home: String,
    label: String,
    ic: Option<TextureId>,
    shortcut: String,
    /// `None` — дію вже забрано (пункт натиснули з власної панелі, `request_item`).
    action: Option<Action>,
    enabled: bool,
}

thread_local! {
    /// Пункти малюються в меню, які можна редагувати (Файл … Налаштування).
    static MENU_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Режим редагування: біля кожного пункту — позначка «показувати»; клацнутий пункт пересувають дві кнопки внизу меню.
    static MENU_EDIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Вибраний у режимі редагування пункт (ключ).
    static MENU_SEL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// Натиснута кнопка внизу меню: −1 — вище, 1 — нижче.
    static MENU_DO: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// Вибраний пункт у меню, що зараз малюється: (рівень, вище, нижче); Some(true) — перейде в сусідню групу.
    static MENU_CAN: std::cell::Cell<Option<(usize, Option<bool>, Option<bool>)>> = const { std::cell::Cell::new(None) };
    static MENU_HIDDEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_ORDER: std::cell::RefCell<std::collections::BTreeMap<String, Vec<String>>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// Пункт, позначку якого щойно змінили.
    static MENU_TOGGLED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// Новий порядок групи: (ключ групи, підписи).
    static MENU_REORDER: std::cell::RefCell<Option<(String, Vec<String>)>> = const { std::cell::RefCell::new(None) };
    /// Стек груп, що чекають на малювання (рівень — меню чи підменю).
    static MENU_STACK: std::cell::RefCell<Vec<Grp>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_PLACE: std::cell::RefCell<std::collections::BTreeMap<String, String>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// Перенесені пункти цього кадру й минулого: (ключ групи-цілі, пункт).
    static MENU_POOL: std::cell::RefCell<Vec<(String, MenuItem)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_POOL_PREV: std::cell::RefCell<Vec<(String, MenuItem)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Намальовані групи цього кадру й минулого: (рівень, ключ групи, пункти в показаному порядку);
    /// ключ "" — межа підменю.
    static MENU_SEQ: std::cell::RefCell<Vec<(usize, String, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_SEQ_PREV: std::cell::RefCell<Vec<(usize, String, Vec<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Стан минулого кадру для кожного вікна: (пул, групи).
    static MENU_FRAMES: std::cell::RefCell<std::collections::BTreeMap<u32, (Vec<(String, MenuItem)>, Vec<(usize, String, Vec<String>)>)>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    /// Побудова закритого меню «насухо»: пункти збираються й переносяться, але не малюються.
    static MENU_DRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Перенесення стрілкою в цьому кадрі.
    static MENU_MOVE: std::cell::RefCell<Option<MenuMove>> = const { std::cell::RefCell::new(None) };
    /// Натиснуті пункти (дії забирає `App` після `menu_bar`).
    static MENU_CLICKS: std::cell::RefCell<Vec<Action>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Чи намальовано щось після останнього роздільника (щоб не було двох роздільників поспіль).
    static MENU_DREW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Пункт, натиснутий з власної панелі (0.42): (ключ, чи вже минула одна повна побудова меню).
    static MENU_WANT: std::cell::RefCell<Option<(String, bool)>> = const { std::cell::RefCell::new(None) };
    /// Назва меню верхнього рівня, що зараз будується.
    static MENU_TOP: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// Пункти вбудованих меню: (меню, ключ) — цього кадру й останнього повного.
    static MENU_CAT_CUR: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MENU_CAT: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Виконати пункт вбудованого меню за ключем (підписом) — з власної панелі (`m:ключ`). Дія береться
/// під час наступної побудови меню (меню будуються щокадру, закриті — «насухо»).
pub(super) fn request_item(key: &str) {
    MENU_WANT.set(Some((key.to_string(), false)));
}

/// Після `menu_bar`: якщо запитаний пункт не трапився за цілу побудову — повертає його ключ.
pub(super) fn missed_item() -> Option<String> {
    MENU_WANT.with_borrow_mut(|w| match w {
        Some((_, true)) => w.take().map(|x| x.0),
        Some((_, armed)) => {
            *armed = true;
            None
        }
        None => None,
    })
}

/// Пункти вбудованих меню (меню верхнього рівня, ключ) — для редактора власних панелей.
pub(crate) fn menu_catalog() -> Vec<(String, String)> {
    MENU_CAT.with_borrow(|c| c.clone())
}

/// Група пунктів на рівні стеку: пункти й ключ (перший пункт у типовому порядку, навіть якщо його перенесено).
#[derive(Default)]
pub(super) struct Grp {
    items: Vec<MenuItem>,
    key: Option<String>,
}

/// Перенесення пункту в сусідню групу: пункт, його типова група, група-ціль і її новий порядок.
pub(super) struct MenuMove {
    pub item: String,
    pub home: String,
    pub target: String,
    pub order: Vec<String>,
}

/// Перенесення пункту стрілкою в цьому кадрі.
pub(super) fn take_menu_move() -> Option<MenuMove> {
    MENU_MOVE.take()
}

/// Сусідня група за групами минулого кадру в порядку меню: `dir` −1 — попередня, +1 — наступна.
/// Рівень не важливий (0.35): група перед підменю сусідить з першою групою підменю, остання група
/// підменю — з групою після нього; останні групи меню — з першими групами наступного меню (0.34).
fn neighbour(seq: &[(usize, String, Vec<String>)], gkey: &str, dir: isize) -> Option<(String, Vec<String>)> {
    let i = seq.iter().position(|(_, k, _)| k == gkey)?;
    let mut j = i as isize + dir;
    while j >= 0 && (j as usize) < seq.len() {
        let (_, k, keys) = &seq[j as usize];
        // межі меню й підменю (ключ "") пропускаються
        if !k.is_empty() {
            return Some((k.clone(), keys.clone()));
        }
        j += dir;
    }
    None
}

/// Пункт, позначку якого змінили в цьому кадрі (застосовує `App` після `menu_bar`).
pub(super) fn take_menu_toggle() -> Option<String> {
    MENU_TOGGLED.take()
}

/// Новий порядок групи пунктів, змінений стрілками в цьому кадрі.
pub(super) fn take_menu_reorder() -> Option<(String, Vec<String>)> {
    MENU_REORDER.take()
}

/// Дії натиснутих пунктів вбудованих меню.
pub(super) fn take_menu_clicks() -> Vec<Action> {
    MENU_CLICKS.take()
}

/// Пункт, що вмикає/вимикає редагування, сховати не можна.
pub(super) const MENU_EDIT_LABEL: &str = "Налаштувати пункти меню…";

pub(super) fn menu_key(label: &str) -> String {
    label.trim_start_matches(['☑', '☐']).trim_start().to_string()
}

/// Порядок пунктів групи за збереженим списком (нові пункти — у типовому порядку в кінці).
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

/// Намалювати групу, що чекає на верхньому рівні стеку.
pub(super) fn mflush(ui: &mut Ui) {
    let (grp, depth) = MENU_STACK.with_borrow_mut(|s| (s.last_mut().map(std::mem::take).unwrap_or_default(), s.len()));
    // ключ групи — перший пункт у типовому порядку
    let Some(gkey) = grp.key else { return };
    let mut items = grp.items;
    // перенесені сюди пункти: з цього кадру (джерело вище) і з минулого (джерело нижче)
    for pool in [&MENU_POOL, &MENU_POOL_PREV] {
        pool.with_borrow_mut(|p| {
            let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(p).into_iter().partition(|(t, _)| *t == gkey);
            *p = rest;
            items.extend(mine.into_iter().map(|(_, m)| m));
        });
    }
    // той самий пункт міг прийти з обох пулів — лишити один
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
    // сусідні групи (для перенесення крайніх пунктів) — за минулим кадром
    let (prev_g, next_g) = if edit {
        MENU_SEQ_PREV.with_borrow(|s| (neighbour(s, &gkey, -1), neighbour(s, &gkey, 1)))
    } else {
        (None, None)
    };
    for (i, m) in items.into_iter().enumerate() {
        let hidden = m.label != MENU_EDIT_LABEL && MENU_HIDDEN.with_borrow(|h| h.contains(&m.key));
        if edit {
            ui.horizontal(|ui| {
                if m.label == MENU_EDIT_LABEL {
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
                // крайній пункт переходить у сусідню групу (у кінець попередньої / на початок наступної)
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
                let r = crate::menuicons::item(ui, !hidden, m.ic, m.label.as_str(), m.shortcut.as_str());
                if sel {
                    ui.painter().set(bg, egui::Shape::rect_filled(r.rect, 4.0, crate::theme::pal().accent.gamma_multiply(0.45)));
                }
                // схований пункт вимкнений, але вибрати його теж можна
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
        if crate::menuicons::item(ui, m.enabled, m.ic, m.label.as_str(), m.shortcut.as_str()).clicked() {
            if let Some(a) = m.action {
                MENU_CLICKS.with_borrow_mut(|c| c.push(a));
            }
            ui.close();
        }
    }
}

/// Роздільник у вбудованому меню (закриває групу; два поспіль не малюються).
pub(super) fn msep(ui: &mut Ui) {
    mflush(ui);
    if MENU_DREW.get() {
        ui.separator();
        MENU_DREW.set(false);
    }
}

/// Меню чи підменю з власним рівнем груп.
pub(super) fn msub(ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui)) {
    mflush(ui);
    // закрите меню чи підменю (Файл, Правка… і їхні підменю) будується «насухо» (0.34 — меню, 0.35 — підменю)
    let scoped = MENU_SCOPE.get();
    let mut f = Some(f);
    // підменю всередині меню — зі значком у стовпчику значків; назви в рядку меню — без нього
    let nested = egui::containers::menu::is_in_menu(ui);
    if scoped && !nested {
        MENU_TOP.set(title.to_string());
    }
    let mut body = |ui: &mut Ui| {
        if let Some(f) = f.take() {
            sub_body(ui, f);
        }
    };
    let opened = if nested { crate::menuicons::submenu(ui, title, &mut body).inner.is_some() } else { ui.menu_button(crate::i18n::t(title), &mut body).inner.is_some() };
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

/// Низ меню в режимі редагування: дві кнопки, що пересувають вибраний пункт (0.46.35).
fn move_buttons(ui: &mut Ui, depth: usize) {
    // вибраний пункт — у цьому меню, а не в тому, звідки його відкрито
    let (up, down) = match MENU_CAN.get() {
        Some((d, up, down)) if d == depth => {
            MENU_CAN.set(None);
            (up, down)
        }
        _ => (None, None),
    };
    ui.separator();
    ui.horizontal(|ui| {
        for (name, can, cross, d) in [("⏶ Вище", up, "У попередню групу (підменю чи меню)", -1), ("⏷ Нижче", down, "У наступну групу (підменю чи меню)", 1)] {
            let b = crate::menuicons::gbutton(ui, name);
            let mut r = ui.add_enabled(can.is_some(), b).on_disabled_hover_text(crate::i18n::t("Клацніть пункт у списку, щоб пересунути його"));
            if can == Some(true) {
                r = r.on_hover_text(crate::i18n::t(cross));
            }
            if r.clicked() {
                MENU_DO.set(d);
                ui.ctx().request_repaint();
            }
        }
    });
}

/// Вміст меню чи підменю: власний рівень груп, межі в `MENU_SEQ`.
fn sub_body(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    let depth = MENU_STACK.with_borrow_mut(|s| {
        s.push(Grp::default());
        s.len()
    });
    // межі підменю: перенесення не виходить за них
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

/// Пункт меню зі значком (у вбудованих меню — у групу, з урахуванням схованих пунктів і порядку).
pub(super) fn mii(ui: &mut Ui, acts: &mut Vec<Action>, ic: Option<TextureId>, label: &str, shortcut: &str, a: Action) {
    miie(ui, acts, true, ic, label, shortcut, a)
}

pub(super) fn miie(ui: &mut Ui, acts: &mut Vec<Action>, enabled: bool, ic: Option<TextureId>, label: &str, shortcut: &str, a: Action) {
    if MENU_SCOPE.get() && MENU_STACK.with_borrow(|s| !s.is_empty()) {
        let key = menu_key(label);
        if key != MENU_EDIT_LABEL {
            MENU_CAT_CUR.with_borrow_mut(|c| c.push((MENU_TOP.with_borrow(|t| t.clone()), key.clone())));
        }
        // пункт, натиснутий з власної панелі: дія йде одразу в натиснуті
        let wanted = MENU_WANT.with_borrow(|w| w.as_ref().is_some_and(|(k, _)| *k == key));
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
            let it = MenuItem { key, home, label: label.to_string(), ic, shortcut: shortcut.to_string(), action, enabled };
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
        let layouts: Vec<String> = self.layouts.iter().map(|l| l.name.clone()).collect();
        let sites = self.ftp_sites.clone();
        let thumbs = self.tab(p).fmt.view == ViewMode::Thumbs;
        let ic = |s: &mut Self, id: i32| s.icons.stock(&ctx, id);
        let (i_tab, i_close, i_exit) = (ic(self, si::FOLDER), ic(self, si::DELETE), ic(self, si::SOFTWARE));
        let (i_world, i_book, i_find, i_sync, i_dup) = (ic(self, si::WORLD), ic(self, si::LINK), ic(self, si::FIND), ic(self, si::MIXEDFILES), ic(self, si::STACK));
        let (i_log, i_img, i_net, i_ctl, i_shield) = (ic(self, si::INFO), ic(self, si::IMAGEFILES), ic(self, si::MYNETWORK), ic(self, si::SETTINGS), ic(self, si::SHIELD));
        let i_rename = ic(self, si::RENAME);
        let pc = ic(self, si::DESKTOPPC);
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
        // пул і групи минулого кадру цього вікна
        let win = self.cur_win();
        let (pool, seq) = MENU_FRAMES.with_borrow_mut(|f| f.remove(&win)).unwrap_or_default();
        MENU_POOL_PREV.set(pool);
        MENU_SEQ_PREV.set(seq);
        MENU_POOL.set(Vec::new());
        MENU_SEQ.set(Vec::new());
        let user_menus: Vec<(String, Vec<String>)> = self.nav.user_bars.iter().filter(|b| b.visible && b.place == crate::userbars::MENU).map(|b| (b.name.clone(), b.items.clone())).collect();
        let bar_names: Vec<(String, bool, u8)> = self.nav.user_bars.iter().map(|b| (b.name.clone(), b.visible, b.place)).collect();
        egui::Panel::top("menu").show(root, |ui| {
            // у режимі редагування клік по позначці не закриває меню
            let bar_cfg = if menu_edit {
                egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            } else {
                egui::containers::menu::MenuConfig::new()
            };
            egui::MenuBar::new().config(bar_cfg).ui(ui, |ui| {
                let a = &mut self.actions;
                MENU_SCOPE.set(true);
                MENU_STACK.set(vec![Grp::default()]);
                MENU_DREW.set(false);
                msub(ui, "Файл", |ui| {
                    mii(ui, a, i_tab, "Нова вкладка", "Ctrl+T", Action::NewTab(p, loc.clone()));
                    mii(ui, a, i_tab, "Відновити закриту вкладку", "Ctrl+Shift+T", Action::RestoreTab);
                    mii(ui, a, i_close, "Закрити вкладку", "Ctrl+W", Action::CloseTab(p, cur_tab));
                    msep(ui);
                    mii(ui, a, None, "Нове вікно", "Ctrl+N", Action::NewWindow);
                    if secondary {
                        mii(ui, a, None, "Закрити це вікно", "", Action::CloseWindow);
                    }
                    msep(ui);
                    mii(ui, a, None, "Нова тека", "F7", Action::StartNewFolder);
                    mii(ui, a, None, "Властивості", "Alt+Enter", Action::Properties);
                    msep(ui);
                    mii(ui, a, None, "Друк списку файлів…", "Ctrl+P", Action::PrintList);
                    msep(ui);
                    mii(ui, a, i_exit, "Вихід із «Теки»", "Alt+F4", Action::Exit);
                });
                msub(ui, "Правка", |ui| {
                    mii(ui, a, None, "Скасувати дію", "Ctrl+Z", Action::UndoRename);
                    mii(ui, a, i_log, "Журнал операцій…", "Ctrl+Shift+J", Action::ShowJobs);
                    msep(ui);
                    mii(ui, a, None, "Вирізати", "Ctrl+X", Action::ClipCopy(true));
                    mii(ui, a, None, "Копіювати", "Ctrl+C", Action::ClipCopy(false));
                    mii(ui, a, None, "Вставити", "Ctrl+V", Action::Paste);
                    msep(ui);
                    mii(ui, a, None, "Копіювати назви", "", Action::CopyNames);
                    mii(ui, a, None, "Копіювати повні шляхи", "Ctrl+Shift+C", Action::CopyPath);
                    msub(ui, "Копіювати інше", |ui| {
                        mii(ui, a, None, "Список для Excel", "", Action::CopyList);
                        mii(ui, a, None, "Експорт у CSV…", "", Action::ExportList);
                    });
                    msep(ui);
                    mii(ui, a, None, "Обчислити розміри тек", "", Action::ComputeSizes);
                    mii(ui, a, None, &check(self.folder_sizes, "Розміри тек завжди"), "", Action::ToggleFolderSizes);
                    msep(ui);
                    mii(ui, a, None, "Виділити все", "Ctrl+A", Action::SelectAll);
                    mii(ui, a, None, "Виділити за шаблоном…", "+", Action::StartSelectPattern(false));
                    mii(ui, a, None, "Інвертувати виділення", "Ctrl+I", Action::InvertSelection);
                    mii(ui, a, None, &check(self.nav.checkboxes, "Режим прапорців"), "", Action::ToggleCheckboxes);
                    mii(ui, a, None, &check(self.nav.power_select, "Режим Power (виділення не скидається)"), "", Action::TogglePower);
                    mii(ui, a, None, "Виділити за умовами… (розмір, дата, атрибути)", "Ctrl+Shift+A", Action::StartSelectAdvanced);
                    let names: Vec<String> = self.filters.iter().map(|f| f.name.clone()).collect();
                    msub(ui, "Виділити за фільтром", |ui| {
                        if names.is_empty() {
                            ui.label(RichText::new(crate::i18n::t("Бібліотека фільтрів порожня")).color(dim()));
                        }
                        for (i, n) in names.iter().enumerate() {
                            mii(ui, a, None, n, "", Action::SelectFilter(i, true));
                        }
                        msep(ui);
                        mii(ui, a, None, "Бібліотека фільтрів…", "", Action::OpenFilters);
                    });
                    msub(ui, "Зняти виділення за фільтром", |ui| {
                        for (i, n) in names.iter().enumerate() {
                            mii(ui, a, None, n, "", Action::SelectFilter(i, false));
                        }
                    });
                    msub(ui, "Порівняти з іншою панеллю", |ui| {
                        use crate::pane::CmpSel;
                        mii(ui, a, None, "Виділити відмінні (розмір чи дата)", "Ctrl+Alt+D", Action::CompareSelect(CmpSel::Different));
                        mii(ui, a, None, "Виділити, яких немає в іншій панелі", "", Action::CompareSelect(CmpSel::Unique));
                        mii(ui, a, None, "Виділити новіші", "", Action::CompareSelect(CmpSel::Newer));
                        mii(ui, a, None, "Виділити однакові", "", Action::CompareSelect(CmpSel::Same));
                    });
                    msub(ui, "Виділити інше", |ui| {
                        mii(ui, a, None, "Файли того ж типу", "", Action::SelectSameType);
                        mii(ui, a, None, "Порожні теки", "", Action::SelectEmptyDirs);
                        mii(ui, a, None, "Зняти виділення за шаблоном…", "−", Action::StartSelectPattern(true));
                        mii(ui, a, None, "Зняти виділення", "Esc", Action::ClearSelection);
                    });
                    msep(ui);
                    mii(ui, a, i_rename, "Перейменувати", "F2", Action::StartRename);
                    mii(ui, a, i_rename, "Пакетне перейменування…", "Shift+F2", Action::StartBatchRename);
                });
                msub(ui, "Сервери", |ui| {
                    mii(ui, a, i_world, "Підключитися…", "Ctrl+Q", Action::FtpConnect);
                    mii(ui, a, i_book, "Адресна книга…", "Ctrl+Shift+Q", Action::AddressBook);
                    miie(ui, a, in_ftp, None, "Додати до адресної книги", "", Action::AddToAddressBook);
                    msep(ui);
                    mii(ui, a, None, "Підключити мережевий диск…", "", Action::NetMap(None));
                    mii(ui, a, None, "Відключити мережевий диск…", "", Action::NetUnmap(None));
                    if !sites.is_empty() {
                        msep(ui);
                        // ширина меню — за пунктами вище (не за доступним місцем: right_to_left на всю
                        // доступну ширину розтягував меню на пів екрана)
                        let menu_w = ui.min_rect().width();
                        for (i, s) in sites.iter().enumerate() {
                            // праворуч, біля краю меню — олівець: змінити адресу, користувача, порт (0.46.7)
                            ui.horizontal(|ui| {
                                let r = crate::menuicons::item(ui, true, i_world, &s.name, "");
                                if r.clicked() {
                                    a.push(Action::GoPath(p, s.url.clone()));
                                    ui.close();
                                }
                                r.on_hover_text(&s.url);
                                let rest = (menu_w - ui.min_rect().width() - ui.spacing().item_spacing.x).max(20.0);
                                let h = ui.spacing().interact_size.y;
                                ui.allocate_ui_with_layout(egui::vec2(rest, h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add(crate::menuicons::gbutton(ui, "✏").small()).on_hover_text(crate::i18n::t("Змінити підключення")).clicked() {
                                        a.push(Action::EditServer(i));
                                        ui.close();
                                    }
                                });
                            });
                        }
                    }
                });
                msub(ui, "Інструменти", |ui| {
                    mii(ui, a, i_find, &check(self.find_open, "Панель пошуку"), "Ctrl+F", Action::OpenSearch);
                    let menu_custom: Vec<(usize, String, String)> = self.custom.iter().enumerate().filter(|(_, c)| c.in_menu).map(|(i, c)| (i, c.label.clone(), c.key.clone())).collect();
                    if !menu_custom.is_empty() {
                        msep(ui);
                        for (i, l, k) in menu_custom {
                            mii(ui, a, None, &format!("▶ {l}"), &crate::keys::display(&k), Action::RunCustom(i));
                        }
                        msep(ui);
                    }
                    mii(ui, a, i_sync, "Синхронізувати теки…", "Ctrl+Shift+S", Action::OpenSync);
                    mii(ui, a, None, "Бібліотека фільтрів…", "", Action::OpenFilters);
                    let tasks: Vec<String> = self.sync_tasks.iter().map(|t| t.name.clone()).collect();
                    if !tasks.is_empty() {
                        msub(ui, "Завдання синхронізації", |ui| {
                            for (i, n) in tasks.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.button(n).clicked() {
                                        a.push(Action::OpenSyncTask(i));
                                        ui.close();
                                    }
                                    if ui.add(crate::menuicons::gbutton(ui, "🗑").small()).on_hover_text(crate::i18n::t("Видалити завдання")).clicked() {
                                        a.push(Action::DeleteSyncTask(i));
                                    }
                                });
                            }
                        });
                    }
                    mii(ui, a, i_dup, "Знайти дублікати…", "Ctrl+Shift+D", Action::OpenDupes);
                    mii(ui, a, None, "Плоский вигляд (усі файли підтек)", "Ctrl+Shift+E", Action::ToggleFlat(p));
                    msep(ui);
                    mii(ui, a, i_log, "Журнал операцій", "Ctrl+Shift+J", Action::ShowJobs);
                    msep(ui);
                    mflush(ui);
                    crate::list::file_tools_menu(ui, a, &colls, in_coll, None);
                    mii(ui, a, None, "Зведення типів файлів…", "", Action::TypeSummary);
                    msep(ui);
                    mii(ui, a, i_img, "Слайд-шоу (переглядач фото)", "", Action::Slideshow);
                    mii(ui, a, i_img, "Перетворити зображення…", "", Action::StartConvert);
                    msep(ui);
                    mii(ui, a, i_net, "Відкрити в Провіднику", "", Action::OpenInExplorer);
                    mii(ui, a, i_ctl, "Панель керування", "", Action::ControlPanel);
                    msep(ui);
                    mii(ui, a, None, "Термінал тут", "", Action::Terminal);
                    mii(ui, a, None, "PowerShell тут", "", Action::ShellHere { ps: true, admin: false });
                    mii(ui, a, i_shield, "PowerShell тут (адміністратор)", "", Action::ShellHere { ps: true, admin: true });
                    mii(ui, a, None, "Командний рядок тут", "", Action::ShellHere { ps: false, admin: false });
                    mii(ui, a, i_shield, "Командний рядок тут (адміністратор)", "", Action::ShellHere { ps: false, admin: true });
                });
                msub(ui, "Налаштування", |ui| {
                    mii(ui, a, i_ctl, "Налаштування…", "Ctrl+,", Action::OpenSettings);
                    mii(ui, a, None, "Резервні копії налаштувань…", "", Action::OpenBackups);
                    mii(ui, a, None, "Гарячі клавіші", "", Action::ShowDialog(Dialog::Hotkeys));
                    mii(ui, a, None, MENU_EDIT_LABEL, "", Action::ToggleMenuEdit);
                    msub(ui, "Розкладки", |ui| {
                        mii(ui, a, None, "Зберегти поточну як…", "", Action::SaveLayout);
                        if !layouts.is_empty() {
                            msep(ui);
                            for n in &layouts {
                                mii(ui, a, None, n, "", Action::ApplyLayout(n.clone()));
                            }
                            msep(ui);
                            msub(ui, "Видалити", |ui| {
                                for n in &layouts {
                                    mii(ui, a, None, n, "", Action::DeleteLayout(n.clone()));
                                }
                            });
                        }
                    });
                    msep(ui);
                    mii(ui, a, i_shield, "Перезапустити від імені адміністратора", "", Action::RestartAdmin);
                    msep(ui);
                    mii(ui, a, None, "Про програму", "", Action::ShowDialog(Dialog::About));
                });
                mflush(ui);
                MENU_STACK.set(Vec::new());
                MENU_SCOPE.set(false);
                let cat = MENU_CAT_CUR.take();
                if !cat.is_empty() {
                    MENU_CAT.set(cat);
                }
                // пункти, чия група-ціль цього кадру вже намальована, — на наступний кадр
                MENU_FRAMES.with_borrow_mut(|f| f.insert(win, (MENU_POOL.take(), MENU_SEQ.take())));
                if menu_edit {
                    crate::menuicons::glabel(ui, "✎ Редагування меню", Some(crate::theme::pal().accent), |t| RichText::new(t))
                        .on_hover_text(crate::i18n::t("Відкрийте меню: позначка — показувати пункт; щоб пересунути пункт, клацніть його й натискайте «Вище» чи «Нижче» внизу меню (крайній переходить у сусідню групу, підменю чи меню)"));
                    if crate::menuicons::gbtn(ui, "✔ Готово").clicked() {
                        a.push(Action::ToggleMenuEdit);
                    }
                    if crate::menuicons::gbtn(ui, "↺ Типові").on_hover_text(crate::i18n::t("Показати всі пункти й повернути типовий порядок")).clicked() {
                        a.push(Action::ResetMenus);
                    }
                }
                // власні меню (0.29)
                for (name, items) in &user_menus {
                    ui.menu_button(name.as_str(), |ui| {
                        for id in items {
                            if id == "sep" {
                                ui.separator();
                            } else if ui.button(crate::userbars::label(id)).clicked() {
                                a.push(Action::UserItem(id.clone()));
                                ui.close();
                            }
                        }
                        if items.is_empty() {
                            ui.add_enabled(false, Button::new(crate::i18n::t("(порожньо — додайте команди в налаштуваннях)")));
                        }
                    });
                }

                // праворуч: Вигляд / Тека / Панелі з перемикачами, пошук
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    // вузьке вікно: що не вміщується, ховається (спершу перемикачі — вони є і в меню,
                    // далі поле пошуку, наостанок три меню згортаються в одне «»»)
                    let fit = right_fit(ui.available_width());
                    let tg = fit.toggles;
                    if let Some(sw) = fit.search {
                    // одне поле замість фільтра панелі: набір одразу фільтрує список активної панелі, Enter шукає і в підтеках
                    let qid = egui::Id::unique("quick-search");
                    if !ui.ctx().memory(|m| m.has_focus(qid)) && !self.focus_quick {
                        self.quick_search = self.panes[p].tab().filter.clone();
                    }
                    let r = ui
                        .add(TextEdit::singleline(&mut self.quick_search).id(qid).hint_text(crate::tr!("Пошук у «{}»", loc.title())).desired_width(sw))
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
                        // поля не видно (вузьке вікно) — фокус нікуди ставити
                        self.focus_quick = false;
                    }
                    let (dual, linked, vertical, show_hidden, folder_sizes, show_tree, show_viewer, fav_bar) = (self.dual, self.linked, self.nav.vertical, self.show_hidden, self.folder_sizes, self.show_tree, self.show_viewer, self.fav_bar);
                    let m_panes = |ui: &mut Ui, a: &mut Vec<Action>| {
                        mi(ui, a, &check(dual, "Дві панелі"), "F6", Action::ToggleDual);
                        mi(ui, a, "Поміняти панелі місцями", "", Action::SwapPanes);
                        mi(ui, a, &check(linked && dual, "Пов'язати панелі"), "Ctrl+Alt+L", Action::ToggleLink);
                        mi(ui, a, &check(vertical, "Одна над одною"), "Ctrl+F6", Action::ToggleVertical);
                        mi(ui, a, "Перейти в іншу панель", "Tab", Action::Activate(1 - p));
                        ui.separator();
                        mi(ui, a, "Зберегти розкладку…", "", Action::SaveLayout);
                        for n in &layouts {
                            mi(ui, a, n, "", Action::ApplyLayout(n.clone()));
                        }
                        ui.separator();
                        crate::menuicons::submenu(ui, "Власні панелі", |ui| {
                            for (i, (n, vis, place)) in bar_names.iter().enumerate() {
                                let t = format!("{}  ({})", n, crate::userbars::PLACES.get(*place as usize).copied().unwrap_or(""));
                                mi(ui, a, &check(*vis, &t), "", Action::ToggleUserBar(i));
                            }
                            if !bar_names.is_empty() {
                                ui.separator();
                            }
                            mi(ui, a, "Налаштувати панелі й меню…", "", Action::SettingsPage(21));
                        });
                    };
                    let m_folder = |ui: &mut Ui, a: &mut Vec<Action>| {
                        mi(ui, a, "Нова тека", "F7", Action::StartNewFolder);
                        mi(ui, a, "Оновити", "F5", Action::Refresh(p));
                        mi(ui, a, "Редагувати шлях", "Ctrl+L", Action::EditPath(p));
                        mi(ui, a, "Фільтр і пошук у теці", "Ctrl+Shift+L", Action::FocusFilter);
                        mi(ui, a, &check(show_hidden, "Приховані файли"), "Ctrl+H", Action::ToggleHidden);
                        mi(ui, a, &check(folder_sizes, "Розміри тек"), "", Action::ToggleFolderSizes);
                        ui.separator();
                        ui.label(RichText::new(fmt_src.describe()).small().color(dim()));
                        if cur_dir.is_some() {
                            mi(ui, a, "Запам'ятати формат для цієї теки", "", Action::FormatSave(p, false));
                            mi(ui, a, "Запам'ятати для теки й підтек", "", Action::FormatSave(p, true));
                        }
                        if fmt_src.key().is_some() {
                            mi(ui, a, "Забути збережений формат", "", Action::FormatForget(p));
                        }
                        mi(ui, a, "Зробити типовим для всіх тек", "", Action::FormatMakeDefault);
                        mi(ui, a, "Скинути до типового", "", Action::FormatReset);
                        if let Some(d) = &cur_dir {
                            ui.separator();
                            mi(ui, a, "★ Додати в обране", "", Action::AddFavorite(d.clone()));
                        }
                    };
                    let m_view = |ui: &mut Ui, a: &mut Vec<Action>| {
                        crate::list::view_menu(ui, p, &fmt, a);
                        ui.separator();
                        mi(ui, a, &check(show_tree, "Дерево тек"), "", Action::ToggleTree);
                        mi(ui, a, &check(show_viewer, "Панель перегляду"), "F3", Action::ToggleViewer);
                        mi(ui, a, &check(fav_bar, "Панель обраного"), "", Action::ToggleFavBar);
                        mi(ui, a, "Плоский вигляд", "Ctrl+Shift+E", Action::ToggleFlat(p));
                    };
                    let link_tip = if self.linked { "Панелі пов'язані: перехід у підтеку чи вгору повторюється в іншій панелі. Клік — розв'язати (Ctrl+Alt+L)" } else { "Пов'язати панелі: гортати обидві разом (Ctrl+Alt+L)" };
                    if tg && toggle(ui, self.linked && self.dual, "link", link_tip) {
                        a.push(Action::ToggleLink);
                    }
                    if tg && toggle(ui, self.dual, "columns-2", "Дві панелі") {
                        a.push(Action::ToggleDual);
                    }
                    if tg && toggle(ui, !self.dual, "square", "Одна панель") && self.dual {
                        a.push(Action::ToggleDual);
                    }
                    if !fit.collapsed {
                        ui.menu_button(crate::i18n::t("Панелі ▾"), |ui| m_panes(ui, a));
                    }
                    if tg {
                        ui.add_space(6.0);
                    }
                    if tg && toggle(ui, self.folder_sizes, "ruler", "Розміри тек") {
                        a.push(Action::ToggleFolderSizes);
                    }
                    if tg && toggle(ui, self.show_hidden, "eye", "Приховані файли (Ctrl+H)") {
                        a.push(Action::ToggleHidden);
                    }
                    if !fit.collapsed {
                        ui.menu_button(crate::i18n::t("Тека ▾"), |ui| m_folder(ui, a));
                    }
                    if tg {
                        ui.add_space(6.0);
                    }
                    if tg && toggle(ui, self.show_viewer, "panel-right", "Панель перегляду (F3)") {
                        a.push(Action::ToggleViewer);
                    }
                    if tg && toggle(ui, thumbs, "layout-grid", "Мініатюри (Ctrl+2) / таблиця (Ctrl+1)") {
                        a.push(Action::SetView(p, if thumbs { ViewMode::Details } else { ViewMode::Thumbs }));
                    }
                    if tg && toggle(ui, self.show_tree, "folder-tree", "Дерево тек") {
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
                            crate::menuicons::submenu(ui, "Вигляд", |ui| m_view(ui, a));
                            crate::menuicons::submenu(ui, "Тека", |ui| m_folder(ui, a));
                            crate::menuicons::submenu(ui, "Панелі", |ui| m_panes(ui, a));
                        });
                    } else {
                        ui.menu_button(crate::i18n::t("Вигляд ▾"), |ui| m_view(ui, a));
                    }
                    let _ = pc;
                });
            });
        });
    }
}

/// Що показати праворуч у рядку меню за наявної ширини.
pub(super) struct RightFit {
    /// перемикачі-значки (дерево, мініатюри, перегляд, приховані, розміри, панелі)
    pub toggles: bool,
    /// ширина поля пошуку; `None` — поля немає
    pub search: Option<f32>,
    /// меню «Вигляд», «Тека», «Панелі» згорнуто в одне «»»
    pub collapsed: bool,
}

pub(super) fn right_fit(avail: f32) -> RightFit {
    // приблизні ширини: три меню з проміжками, вісім перемикачів з проміжками, поле пошуку 90…230
    const MENUS: f32 = 185.0;
    const TOGGLES: f32 = 245.0;
    const SEARCH_MIN: f32 = 98.0;
    let search = |rest: f32| Some((rest - 11.0).clamp(90.0, 230.0));
    if avail >= MENUS + TOGGLES + SEARCH_MIN {
        RightFit { toggles: true, search: search(avail - MENUS - TOGGLES), collapsed: false }
    } else if avail >= MENUS + SEARCH_MIN {
        RightFit { toggles: false, search: search(avail - MENUS), collapsed: false }
    } else if avail >= MENUS {
        RightFit { toggles: false, search: None, collapsed: false }
    } else {
        RightFit { toggles: false, search: None, collapsed: true }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn right_side_fits() {
        let f = super::right_fit(900.0);
        assert!(f.toggles && !f.collapsed && f.search == Some(230.0));
        // трохи тісно — поле пошуку вужчає, перемикачі ще є
        let f = super::right_fit(560.0);
        assert!(f.toggles && f.search.unwrap() < 230.0 && f.search.unwrap() >= 90.0);
        // ще вужче — без перемикачів
        let f = super::right_fit(400.0);
        assert!(!f.toggles && f.search.is_some() && !f.collapsed);
        // лише три меню
        let f = super::right_fit(200.0);
        assert!(!f.toggles && f.search.is_none() && !f.collapsed);
        // зовсім вузько — одне меню «»»
        assert!(super::right_fit(100.0).collapsed);
    }

    #[test]
    fn menu_neighbours() {
        let k = |d: usize, s: &str| (d, s.to_string(), vec![s.to_string()]);
        // меню «Файл» (рівень 2): група А, підменю (рівень 3: Б), група В; межі — на рівні батька
        let seq = vec![k(1, ""), k(2, "А"), k(2, ""), k(3, "Б"), k(2, ""), k(2, "В"), k(1, ""), k(1, ""), k(2, "Г"), k(1, "")];
        // з 0.35 підменю — теж сусід: А ▼ → Б (у підменю), Б ▲ → А, Б ▼ → В (з підменю), В ▲ → Б
        assert_eq!(super::neighbour(&seq, "А", 1).map(|x| x.0), Some("Б".into()));
        assert_eq!(super::neighbour(&seq, "Б", -1).map(|x| x.0), Some("А".into()));
        assert_eq!(super::neighbour(&seq, "Б", 1).map(|x| x.0), Some("В".into()));
        assert_eq!(super::neighbour(&seq, "В", -1).map(|x| x.0), Some("Б".into()));
        assert_eq!(super::neighbour(&seq, "А", -1), None);
        // з 0.34 сусіднє меню — теж сусід (через межі верхнього рівня)
        assert_eq!(super::neighbour(&seq, "В", 1).map(|x| x.0), Some("Г".into()));
        assert_eq!(super::neighbour(&seq, "Г", -1).map(|x| x.0), Some("В".into()));
        assert_eq!(super::neighbour(&seq, "Г", 1), None);
    }

    #[test]
    fn menu_order() {
        let items = vec!["А", "Б", "В", "Г"];
        // без збереженого порядку — як є
        assert_eq!(super::order_items(items.clone(), |s| s, None), items);
        // збережений порядок; «Г» нового пункту немає в списку — у кінці
        let saved = vec!["В".to_string(), "А".to_string(), "Б".to_string()];
        assert_eq!(super::order_items(items, |s| s, Some(&saved)), vec!["В", "А", "Б", "Г"]);
        assert_eq!(super::menu_key("☑ Режим прапорців"), "Режим прапорців");
    }
}
