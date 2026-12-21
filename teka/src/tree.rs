//! Ліва панель «Дерево тек»: Головна, Обране, Робочий стіл, Цей ПК з дисками,
//! Мережа, Кошик, хмарні сховища, колекції, бібліотеки, FTP. Підтеки розгортаються ліниво.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, collapsing_header::CollapsingState, RichText, Sense, TextureId, Ui};

use crate::app::{icon, Action};
use crate::icons::Icons;
use crate::model::list_subdirs;
use crate::pane::Loc;
use crate::win::DriveInfo;

/// Розділ верхнього рівня дерева в налаштуваннях (0.46.34); `id` — сталий, не залежить від мови.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TreeSection {
    pub id: String,
    pub visible: bool,
    /// Розгорнутий на старті.
    pub open: bool,
}

impl Default for TreeSection {
    fn default() -> Self {
        TreeSection { id: String::new(), visible: true, open: true }
    }
}

/// Розділи в типовому порядку: (id, назва, розгорнутий на старті; `None` — не розгортається).
pub const SECTIONS: &[(&str, &str, Option<bool>)] = &[
    ("home", "Головна", Some(false)),
    ("fav", "Обране", Some(true)),
    ("desktop", "Робочий стіл", Some(true)),
    ("thispc", "Цей ПК", Some(true)),
    ("network", "Мережа", None),
    ("recycle", "Кошик", None),
    ("clouds", "Хмарні сховища", Some(true)),
    ("colls", "Колекції", Some(true)),
    ("libs", "Бібліотеки", Some(true)),
    ("servers", "Сервери", Some(true)),
];

/// Повний список розділів: невідомі й повторені id пропускаються, а відсутні (старі налаштування)
/// стають після свого сусіда з типового порядку.
pub fn layout(saved: &[TreeSection]) -> Vec<TreeSection> {
    let mut out: Vec<TreeSection> = Vec::new();
    for s in saved {
        if SECTIONS.iter().any(|d| d.0 == s.id) && !out.iter().any(|o| o.id == s.id) {
            out.push(s.clone());
        }
    }
    for (i, (id, _, open)) in SECTIONS.iter().enumerate() {
        if !out.iter().any(|o| o.id == *id) {
            let at = i.checked_sub(1).and_then(|p| out.iter().position(|o| o.id == SECTIONS[p].0)).map_or(0, |p| p + 1);
            out.insert(at, TreeSection { id: id.to_string(), visible: true, open: open.unwrap_or(false) });
        }
    }
    out
}

/// Готовий вигляд «Бібліотеки першими»: розгорнуті лише бібліотеки, «Цей ПК» і сервери.
pub fn layout_libs_first() -> Vec<TreeSection> {
    ["libs", "desktop", "thispc", "network", "recycle", "clouds", "servers", "home", "fav", "colls"]
        .iter()
        .map(|id| TreeSection { id: id.to_string(), visible: true, open: matches!(*id, "libs" | "thispc" | "servers") })
        .collect()
}

#[derive(Default)]
pub struct Tree {
    /// Підтеки (спільний список: тека на тисячі підтек не копіюється щокадру).
    cache: HashMap<PathBuf, std::sync::Arc<Vec<(String, PathBuf)>>>,
    /// Висота рядка теки (з останнього намальованого згорнутого вузла); 0 — ще невідома.
    row_h: f32,
    /// Теки, що змінилися: показуються старі підтеки, поки фоновий потік читає нові.
    stale: std::collections::HashSet<PathBuf>,
    /// Теки дисків, що засинають: ще читаються вперше.
    reading: std::collections::HashSet<PathBuf>,
    fresh: std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, Vec<(String, PathBuf)>)>>>,
    /// Дерево має фокус клавіатури (клік по вузлу); клік у списку файлів його знімає.
    pub focus: bool,
    /// Вузол під клавіатурним курсором.
    sel: Option<PathBuf>,
    /// Видимі вузли-теки в порядку показу (минулий кадр): (шлях, id стану розгортання).
    visible: Vec<(PathBuf, egui::Id)>,
    /// Розгорнути на наступному кадрі (для «*»: усі видимі нащадки).
    expand_all: Option<PathBuf>,
    /// «Пружинний» вузол: розгорнути на наступному кадрі.
    expand_next: Option<PathBuf>,
    /// Тека активної панелі, до якої дерево вже розгорнулося (дерево йде за панеллю).
    synced: Option<PathBuf>,
    /// Розгорнути гілку «Цей ПК → диск → … → тека» й прокрутити до неї (кілька кадрів: розгортання
    /// анімоване, і поки висота дерева змінюється, прокрутка одного кадру не влучала в теку).
    reveal: Option<PathBuf>,
    /// До коли тримати `reveal`: підтеки повільних дисків читаються у фоні (до 4 с); коли теку вже
    /// намальовано — ще 0,3 с, поки анімація розгортання змінює висоту дерева.
    reveal_until: Option<std::time::Instant>,
    reveal_drawn: bool,
    /// `reveal` і тека активної панелі малими літерами (порівняння без регістру, як у Windows).
    reveal_lc: Option<PathBuf>,
    cur_lc: Option<PathBuf>,
    /// Зараз малюється гілка дисків (лише в ній дерево розгортається саме).
    in_drives: bool,
    /// Активна панель показує «Цей ПК» (минулий кадр).
    was_pc: bool,
    /// Скільки ще кадрів прокручувати до «Цей ПК» (поки анімація згортання змінює висоту дерева).
    scroll_pc: u8,
    /// Згорнути все дерево, включно з групами й «Цей ПК» (подвійний клік по «⊟», 0.44.4).
    collapse_all: bool,
    /// Згортання всього — у цьому кадрі (для `node`).
    closing: bool,
    /// «Розгорнуто на старті» розділів у минулому кадрі (зміну в налаштуваннях видно одразу).
    layout_open: Vec<(String, bool)>,
    /// Куди прокрутити дерево (рядок і вирівнювання). Прокручує зовнішня вертикальна область у
    /// `frame.rs`: дерево вкладене ще й у горизонтальну, а вона в egui 0.37 забирає ціль прокрутки
    /// для обох осей — `scroll_to_me` із вузла дерево не прокручував (0.46.10).
    pub scroll_req: Option<(egui::Rect, Option<egui::Align>)>,
}

/// Що зробити після клавіші в дереві.
pub enum TreeKey {
    Navigate(PathBuf),
    Rename(PathBuf),
}

pub struct TreeCx<'a> {
    pub icons: &'a mut Icons,
    pub drives: &'a [DriveInfo],
    pub favorites: &'a [PathBuf],
    /// Відомі теки: Робочий стіл, Документи, Завантаження, Зображення, Музика, Відео.
    pub known: &'a [(String, PathBuf)],
    pub home: Option<&'a Path>,
    /// Хмарні сховища: (назва, тека).
    pub clouds: &'a [(String, PathBuf)],
    pub sites: &'a [crate::config::FtpSite],
    pub current: Option<&'a Loc>,
    pub hidden: bool,
    pub pane: usize,
    pub actions: &'a mut Vec<Action>,
    pub collections: &'a [String],
    /// Розгортати шлях до теки активної панелі.
    pub follow: bool,
    /// Згортати дерево при переході в «Цей ПК».
    pub collapse_pc: bool,
    /// Клік по значку вузла розгортає/згортає гілку замість переходу.
    pub icon_expand: bool,
    /// Мережеві диски — у «Серверах», а не під «Цим ПК».
    pub net_in_servers: bool,
    /// Розділи з налаштувань (`NavPrefs::tree_layout`); порожньо — як типово.
    pub layout: &'a [TreeSection],
}

// стокові значки Windows (SHSTOCKICONID)
const SI_FOLDER: i32 = 3;
const SI_WORLD: i32 = 13;
const SI_NETWORK: i32 = 17;
const SI_RECYCLER: i32 = 31;
const SI_STACK: i32 = 55;
const SI_PC: i32 = 94;

/// Назва диска; біля недоступного мережевого — чому він недоступний.
fn drive_label(d: &crate::win::DriveInfo) -> String {
    match (d.kind == crate::win::DriveKind::Network).then(|| crate::win::net_drive_state(&d.root)).flatten() {
        Some(st) => format!("{}  · {st}", d.name),
        None => d.name.clone(),
    }
}

impl Tree {
    pub fn clear(&mut self) {
        self.cache.clear();
        self.stale.clear();
        self.reading.clear();
    }

    pub fn invalidate(&mut self, dirs: &std::collections::HashSet<PathBuf>) {
        self.stale.extend(dirs.iter().filter(|d| self.cache.contains_key(*d)).cloned());
    }

    /// Забрати перечитані у фоні підтеки (раз на кадр).
    fn poll_fresh(&mut self) {
        for (p, v) in std::mem::take(&mut *self.fresh.lock().unwrap()) {
            if self.reading.remove(&p) || self.cache.contains_key(&p) {
                self.cache.insert(p, std::sync::Arc::new(v));
            }
        }
    }

    /// `None` — тека ще читається.
    fn subdirs(&mut self, p: &Path, hidden: bool) -> Option<std::sync::Arc<Vec<(String, PathBuf)>>> {
        if crate::win::is_net_path(p) {
            return crate::model::list_subdirs_bg(p, hidden).map(std::sync::Arc::new);
        }
        let first = !self.cache.contains_key(p) && crate::win::is_slow_path(p);
        if first && !self.reading.insert(p.to_path_buf()) {
            return None;
        }
        if first || (self.stale.remove(p) && self.cache.contains_key(p)) {
            let (dir, fresh) = (p.to_path_buf(), self.fresh.clone());
            std::thread::spawn(move || {
                crate::win::com_init();
                let v = list_subdirs(&dir, hidden);
                fresh.lock().unwrap().push((dir, v));
                crate::win::wake();
            });
            if first {
                return None;
            }
        }
        Some(self.cache.entry(p.to_path_buf()).or_insert_with(|| std::sync::Arc::new(list_subdirs(p, hidden))).clone())
    }

    /// Клавіші, коли дерево у фокусі: ↑/↓ — курсор, →/+ — розгорнути, ←/− — згорнути (← на згорнутому — до батька),
    /// * — розгорнути все під вузлом, Enter — відкрити, F2 — перейменувати, Esc — повернути фокус списку.
    /// Повертає Some, якщо клавішу оброблено.
    pub fn key(&mut self, ctx: &egui::Context, key: egui::Key, current: Option<&Path>) -> Option<Option<TreeKey>> {
        use egui::Key as K;
        if self.visible.is_empty() {
            return None;
        }
        let idx = self
            .sel
            .as_ref()
            .or(current.map(|c| c.to_path_buf()).as_ref())
            .and_then(|s| self.visible.iter().position(|(p, _)| p == s));
        let cur = idx.map(|i| self.visible[i].clone());
        let set_open = |id: egui::Id, open: bool| {
            let mut st = CollapsingState::load_with_default_open(ctx, id, false);
            st.set_open(open);
            st.store(ctx);
        };
        let is_open = |id: egui::Id| CollapsingState::load(ctx, id).is_some_and(|s| s.is_open());
        match key {
            K::ArrowDown | K::ArrowUp => {
                let n = self.visible.len();
                let i = match (idx, key) {
                    (None, _) => 0,
                    (Some(i), K::ArrowDown) => (i + 1).min(n - 1),
                    (Some(i), _) => i.saturating_sub(1),
                };
                self.sel = Some(self.visible[i].0.clone());
            }
            K::ArrowRight | K::Plus | K::Equals => {
                let (p, id) = cur?;
                if key == K::ArrowRight && is_open(id) {
                    // уже розгорнуто — до першої підтеки
                    if let Some(i) = idx.filter(|&i| i + 1 < self.visible.len() && self.visible[i + 1].0.starts_with(&p)) {
                        self.sel = Some(self.visible[i + 1].0.clone());
                    }
                } else {
                    set_open(id, true);
                    self.sel = Some(p);
                }
            }
            K::ArrowLeft | K::Minus => {
                let (p, id) = cur?;
                if is_open(id) {
                    set_open(id, false);
                    self.sel = Some(p);
                } else if key == K::ArrowLeft {
                    if let Some(par) = p.parent().filter(|par| self.visible.iter().any(|(x, _)| x == par)) {
                        self.sel = Some(par.to_path_buf());
                    }
                }
            }
            K::Enter => return Some(cur.map(|c| TreeKey::Navigate(c.0))),
            K::F2 => return Some(cur.map(|c| TreeKey::Rename(c.0))),
            K::Escape => self.focus = false,
            _ => return None,
        }
        ctx.request_repaint();
        Some(None)
    }

    /// «*» — розгорнути все під вузлом курсора.
    pub fn star(&mut self, ctx: &egui::Context, current: Option<&Path>) {
        let s = self.sel.clone().or(current.map(Path::to_path_buf));
        if let Some((p, id)) = s.and_then(|s| self.visible.iter().find(|(p, _)| *p == s).cloned()) {
            let mut st = CollapsingState::load_with_default_open(ctx, id, false);
            st.set_open(true);
            st.store(ctx);
            self.expand_all = Some(p);
            ctx.request_repaint();
        }
    }

    /// Згорнути все дерево на наступному кадрі: теки, групи («Обране», «Сервери»…), «Цей ПК».
    pub fn collapse_all(&mut self, ctx: &egui::Context) {
        self.collapse_except(ctx, None);
        self.collapse_all = true;
        ctx.request_repaint();
    }

    /// Згорнути всі вузли, крім шляху до `keep`.
    pub fn collapse_except(&mut self, ctx: &egui::Context, keep: Option<&Path>) {
        for (p, id) in &self.visible {
            if keep.is_some_and(|k| k.starts_with(p)) {
                continue;
            }
            let mut st = CollapsingState::load_with_default_open(ctx, *id, false);
            st.set_open(false);
            st.store(ctx);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, cx: &mut TreeCx) {
        ui.spacing_mut().item_spacing.y = 1.0;
        // панель перейшла в іншу теку — показати її в дереві
        let cur_dir = cx.current.and_then(|l| l.dir()).map(Path::to_path_buf);
        if cur_dir != self.synced {
            self.reveal = if cx.follow { cur_dir.clone() } else { None };
            self.reveal_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
            self.reveal_drawn = false;
            self.synced = cur_dir.clone();
        }
        self.reveal_lc = self.reveal.as_deref().map(lc);
        self.cur_lc = cur_dir.as_deref().map(lc);
        // перехід у «Цей ПК» (кнопка «Додому» тощо): згорнути всі теки й прокрутити до «Цей ПК»
        let is_pc = cx.current == Some(&Loc::ThisPc);
        // (свій вигляд дерева на старті лишається таким, як у налаштуваннях)
        let start = self.layout_open.is_empty() && !cx.layout.is_empty();
        if is_pc && !self.was_pc && cx.collapse_pc && !start {
            self.collapse_except(ui.ctx(), None);
            self.scroll_pc = 20;
        }
        self.was_pc = is_pc;
        // список вузлів минулого кадру потрібен для згортання вище — очищаємо лише тепер
        self.visible.clear();
        self.poll_fresh();
        self.closing = std::mem::take(&mut self.collapse_all);
        let closing = self.closing;
        // порядок, видимість і початковий стан розділів — з налаштувань (0.46.34)
        let layout = layout(cx.layout);
        if !layout.iter().any(|s| s.visible && s.id == "thispc") {
            self.scroll_pc = 0;
        }
        let mut last = None;
        for s in &layout {
            // «розгорнуто на старті» змінили в налаштуваннях — показати одразу
            let changed = self.layout_open.iter().any(|(id, o)| *id == s.id && *o != s.open);
            let force = if closing { Some(false) } else { changed.then_some(s.open) };
            let empty = match s.id.as_str() {
                "home" => cx.home.is_none(),
                "desktop" => cx.known.is_empty(),
                "clouds" => cx.clouds.is_empty(),
                _ => false,
            };
            if !s.visible || empty {
                continue;
            }
            // проміжок — між блоками; «Головна» з «Обраним» і «Робочий стіл» … «Кошик» стоять разом
            let block = match s.id.as_str() {
                "home" | "fav" => "home",
                "desktop" | "thispc" | "network" | "recycle" => "pc",
                x => x,
            };
            if last.is_some_and(|l| l != block) {
                ui.add_space(9.0);
            }
            last = Some(block);
            self.section(ui, cx, &s.id, s.open, force);
        }
        self.layout_open = layout.iter().map(|s| (s.id.clone(), s.open)).collect();
        // гілку показано — більше не розгортати силоміць (користувач може згорнути)
        if self.reveal.is_some() {
            if self.reveal_until.is_some_and(|t| std::time::Instant::now() < t) {
                ui.ctx().request_repaint();
            } else {
                self.reveal = None;
            }
        }
    }

    /// Один розділ дерева; `open` — чи розгорнутий спершу, `force` — змінити стан зараз.
    fn section(&mut self, ui: &mut Ui, cx: &mut TreeCx, key: &str, open: bool, force: Option<bool>) {
        let ctx = ui.ctx().clone();
        match key {
            "home" => {
                if let Some(h) = cx.home {
                    let ic = cx.icons.real(&ctx, h);
                    force_node(ui, h, force);
                    self.node(ui, cx, h, crate::i18n::t("Головна"), ic, false, open);
                }
            }
            "fav" => {
                // Обране
                let ic = cx.icons.stock(&ctx, SI_FOLDER);
                group(ui, force, ic, crate::i18n::t("Обране"), "fav", open, |ui| {
                    if cx.favorites.is_empty() {
                        ui.label(RichText::new(crate::i18n::t("Правий клік на теці → «Додати в обране»")).small().weak());
                    }
                    for p in cx.favorites.to_vec() {
                        let label = Loc::Dir(p.clone()).title();
                        let ic = cx.icons.for_dir(&ctx, &p);
                        self.node(ui, cx, &p, &label, ic, true, false);
                    }
                });
            }
            "desktop" => {
                if let Some((n, p)) = cx.known.first().cloned() {
                    let ic = cx.icons.real(&ctx, &p);
                    force_node(ui, &p, force);
                    self.node(ui, cx, &p, &n, ic, false, open);
                }
            }
            "thispc" => {
                let id = ui.make_persistent_id("tree-thispc");
                let cur = cx.current == Some(&Loc::ThisPc);
                let scroll_pc = self.scroll_pc > 0;
                if scroll_pc {
                    self.scroll_pc -= 1;
                    ctx.request_repaint();
                }
                if self.reveal.is_some() || scroll_pc || force.is_some() {
                    let mut st = CollapsingState::load_with_default_open(&ctx, id, open);
                    st.set_open(if self.closing { false } else { self.reveal.is_some() || scroll_pc || force == Some(true) });
                    st.store(&ctx);
                }
                let ic = cx.icons.stock(&ctx, SI_PC);
                CollapsingState::load_with_default_open(&ctx, id, open)
                    .show_header(ui, |ui| {
                        let r = item(ui, ic, crate::i18n::t("Цей ПК"), cur);
                        if scroll_pc {
                            self.scroll_req = Some((r.rect, Some(egui::Align::Min)));
                        }
                        place(&r, cx, Loc::ThisPc);
                    })
                    .body(|ui| {
                        self.in_drives = true;
                        // мережеві диски — тут (0.47.1) або, якщо так вибрано, у «Серверах» нижче
                        for d in cx.drives.iter().filter(|d| !cx.net_in_servers || d.kind != crate::win::DriveKind::Network).cloned().collect::<Vec<_>>() {
                            let ic = cx.icons.real(&ctx, &d.root);
                            self.node(ui, cx, &d.root, &drive_label(&d), ic, false, false);
                        }
                        self.in_drives = false;
                    });
            }
            "network" => {
                let ic = cx.icons.stock(&ctx, SI_NETWORK);
                let r = leaf(ui, ic, crate::i18n::t("Мережа"), matches!(cx.current, Some(Loc::Network(_))));
                if r.hovered() {
                    crate::network::prefetch();
                }
                place(&r, cx, Loc::Network(None));
            }
            "recycle" => {
                let ic = cx.icons.stock(&ctx, SI_RECYCLER);
                let r = leaf(ui, ic, crate::i18n::t("Кошик"), cx.current == Some(&Loc::Recycle));
                place(&r, cx, Loc::Recycle);
            }
            "clouds" => {
                if !cx.clouds.is_empty() {
                        let ic = cx.clouds.first().and_then(|(_, p)| cx.icons.real(&ctx, p));
                    group(ui, force, ic, crate::i18n::t("Хмарні сховища"), "clouds", open, |ui| {
                        for (n, p) in cx.clouds.to_vec() {
                            let ic = cx.icons.real(&ctx, &p);
                            self.node(ui, cx, &p, &n, ic, false, false);
                        }
                    });
                }
            }
            "colls" => {
                let ic = cx.icons.stock(&ctx, SI_STACK);
                group(ui, force, ic, crate::i18n::t("Колекції"), "colls", open, |ui| {
                    for n in cx.collections.to_vec() {
                        let loc = Loc::Collection(n.clone());
                        let r = item(ui, crate::menuicons::icon(ui.ctx(), "library", crate::menuicons::Tone::Text), &n, cx.current == Some(&loc));
                        if r.clicked() {
                            cx.actions.push(Action::Navigate(cx.pane, loc.clone()));
                        }
                        r.context_menu(|ui| {
                            if ui.button(crate::i18n::t("Відкрити в новій вкладці")).clicked() {
                                cx.actions.push(Action::NewTab(cx.pane, loc.clone()));
                                ui.close();
                            }
                            if ui.button(crate::i18n::t("Перейменувати…")).clicked() {
                                cx.actions.push(Action::RenameCollection(n.clone()));
                                ui.close();
                            }
                            if ui.button(crate::i18n::t("Видалити колекцію (файли не чіпаються)")).clicked() {
                                cx.actions.push(Action::DeleteCollection(n.clone()));
                                ui.close();
                            }
                        });
                    }
                    if item(ui, crate::menuicons::icon(ui.ctx(), "plus", crate::menuicons::Tone::Text), crate::i18n::t("Нова колекція…"), false).clicked() {
                        cx.actions.push(Action::NewCollection(false));
                    }
                });
            }
            "libs" => {
                let ic = cx.icons.stock(&ctx, SI_FOLDER);
                group(ui, force, ic, crate::i18n::t("Бібліотеки"), "libs", open, |ui| {
                    for (n, p) in cx.known.iter().skip(1).cloned().collect::<Vec<_>>() {
                        let ic = cx.icons.real(&ctx, &p);
                        self.node(ui, cx, &p, &n, ic, false, false);
                    }
                });
            }
            "servers" => {
                let ic = cx.icons.stock(&ctx, SI_WORLD);
                // сервери з адресної книги: FTP, SFTP, WebDAV — тип у підказці й сірим після назви (0.36)
                group(ui, force, ic, crate::i18n::t("Сервери"), "ftp", open, |ui| {
                    // тека іншого комп'ютера, підключена як диск
                    self.in_drives = true;
                    for d in cx.drives.iter().filter(|d| cx.net_in_servers && d.kind == crate::win::DriveKind::Network).cloned().collect::<Vec<_>>() {
                        let ic = cx.icons.real(&ctx, &d.root);
                        self.node(ui, cx, &d.root, &drive_label(&d), ic, false, false);
                    }
                    self.in_drives = false;
                    for s in cx.sites.to_vec() {
                        let cur = matches!(cx.current, Some(Loc::Ftp(b, p)) if format!("{b}{p}") == s.url);
                        let kind = crate::ftp::kind_label(&s.url);
                        if item(ui, ic, &format!("{}  · {kind}", s.name), cur).on_hover_text(&s.url).clicked() {
                            cx.actions.push(Action::GoPath(cx.pane, s.url.clone()));
                        }
                    }
                    if item(ui, crate::menuicons::icon(ui.ctx(), "plus", crate::menuicons::Tone::Text), crate::i18n::t("Підключитися…"), false).clicked() {
                        cx.actions.push(Action::FtpConnect);
                    }
                });
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn node(&mut self, ui: &mut Ui, cx: &mut TreeCx, path: &Path, label: &str, ic: Option<TextureId>, fav: bool, open: bool) {
        let id = ui.make_persistent_id(("tree", path, fav));
        let path_lc = lc(path);
        let cur = self.cur_lc.as_ref() == Some(&path_lc);
        let kbd = self.focus && self.sel.as_deref() == Some(path);
        // автоматичне розгортання шляху до теки активної панелі
        let reveal_here = self.in_drives && self.reveal_lc.as_ref().is_some_and(|r| r.starts_with(&path_lc));
        let reveal_end = reveal_here && self.reveal_lc.as_ref() == Some(&path_lc);
        if reveal_here && !reveal_end {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            if !st.is_open() {
                st.set_open(true);
                st.store(ui.ctx());
            }
        }
        let scroll_here = reveal_end;
        self.visible.push((path.to_path_buf(), id));
        if self.closing {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.set_open(false);
            st.store(ui.ctx());
        }
        // «пружинне» розгортання з минулого кадру (у самому заголовку стан перезаписався б)
        if self.expand_next.as_deref() == Some(path) {
            self.expand_next = None;
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.set_open(true);
            st.store(ui.ctx());
        }
        let mut spring = false;
        if self.expand_all.as_deref().is_some_and(|a| path.starts_with(a)) {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            if !st.is_open() {
                st.set_open(true);
                st.store(ui.ctx());
                ui.ctx().request_repaint();
            }
        }
        let mut toggle = false;
        CollapsingState::load_with_default_open(ui.ctx(), id, open)
            .show_header(ui, |ui| {
                let r = item(ui, ic, label, cur);
                // клік по значку — розгорнути/згорнути гілку (стан міняється після заголовка, інакше перезапишеться)
                let on_icon = cx.icon_expand
                    && ic.is_some()
                    && r.hover_pos().or(r.interact_pointer_pos()).is_some_and(|p| icon_rect(&r).expand(2.0).contains(p));
                if on_icon && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
                    ui.painter().rect_stroke(icon_rect(&r).expand(2.0), 3.0, egui::Stroke::new(1.0_f32, crate::theme::pal().dim), egui::StrokeKind::Inside);
                }
                let icon_click = on_icon && r.clicked();
                if icon_click {
                    toggle = true;
                }
                if kbd {
                    ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, egui::Stroke::new(1.0_f32, crate::app::accent()), egui::StrokeKind::Inside);
                    self.scroll_req = Some((r.rect, None));
                }
                if scroll_here {
                    self.scroll_req = Some((r.rect, Some(egui::Align::Center)));
                    if !self.reveal_drawn {
                        self.reveal_drawn = true;
                        let soon = std::time::Instant::now() + std::time::Duration::from_millis(300);
                        self.reveal_until = Some(self.reveal_until.map_or(soon, |t| t.min(soon)));
                    }
                }
                if r.clicked() || r.secondary_clicked() {
                    self.focus = true;
                    self.sel = Some(path.to_path_buf());
                }
                // файли, перетягнуті на теку дерева: копіювати (Shift — перемістити)
                let ctx = ui.ctx().clone();
                if egui::DragAndDrop::has_payload_of_type::<crate::app::DragFiles>(&ctx) && r.contains_pointer() {
                    ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, egui::Stroke::new(1.5_f32, crate::app::accent()), egui::StrokeKind::Inside);
                    // «пружинний» вузол: затримка — розгорнути
                    if crate::app::spring_hover(&ctx, crate::app::spring_key(("tree", path))) {
                        spring = true;
                    }
                    if ctx.input(|i| i.pointer.any_released()) {
                        if let Some(pl) = egui::DragAndDrop::take_payload::<crate::app::DragFiles>(&ctx) {
                            let mv = ctx.input(|i| i.modifiers.shift);
                            if !pl.paths.iter().any(|p| path.starts_with(p)) {
                                cx.actions.push(Action::Transfer { paths: pl.paths.clone(), dest: path.to_path_buf(), mv });
                            }
                        }
                    }
                }
                if r.clicked() && !icon_click {
                    cx.actions.push(Action::Navigate(cx.pane, Loc::Dir(path.to_path_buf())));
                }
                if r.middle_clicked() {
                    cx.actions.push(Action::NewTab(cx.pane, Loc::Dir(path.to_path_buf())));
                }
                if r.secondary_clicked() {
                    cx.actions.push(Action::ContextMenu(cx.pane, crate::ctxmenu::MenuTarget::Tree(path.to_path_buf(), fav)));
                }
            })
            .body(|ui| {
                let subs = self.subdirs(path, cx.hidden);
                if subs.as_ref().is_none_or(|s| s.is_empty()) {
                    ui.weak(crate::i18n::t(if subs.is_none() { crate::pane::loading(path) } else { "(порожньо)" }));
                }
                let subs = subs.unwrap_or_default();
                let mut extra = None;
                // шлях до теки панелі йде через приховану теку (AppData…) — показувати її, поки панель там
                // (лише на час розгортання не годиться: тека зникала, гілка коротшала, прокрутка злітала)
                let on_path = self.in_drives && self.cur_lc.as_ref().is_some_and(|c| c.starts_with(&path_lc) && *c != path_lc);
                if on_path {
                    if let Some(next) = self.synced.as_deref().and_then(|r| r.components().nth(path.components().count())) {
                        let child = path.join(next);
                        let child_lc = lc(&child);
                        if !subs.iter().any(|(_, p)| lc(p) == child_lc) {
                            extra = Some((next.as_os_str().to_string_lossy().into_owned(), child));
                        }
                    }
                }
                let ctx = ui.ctx().clone();
                // на шляху до теки панелі чи до теки, яку треба показати, — ці підтеки малювати завжди
                let depth = path.components().count();
                let next_lc = |p: &Option<PathBuf>| {
                    p.as_ref().filter(|r| r.starts_with(&path_lc)).and_then(|r| r.components().nth(depth)).map(|c| c.as_os_str().to_owned())
                };
                let keep: Vec<String> = [next_lc(&self.reveal_lc), next_lc(&self.cur_lc)].into_iter().flatten().map(|k| k.to_string_lossy().into_owned()).collect();
                let spacing = ui.spacing().item_spacing.y;
                for (n, p) in subs.iter().chain(extra.iter()) {
                    // за межами видимої частини — лише місце потрібної висоти (тека на тисячі підтек
                    // інакше коштувала ≈ 80 мс на кадр). Розгорнуті й потрібні вузли малюються повністю.
                    let id = ui.make_persistent_id(("tree", p.as_path(), false));
                    if self.row_h > 0.0 && !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width().max(1.0), self.row_h))) {
                        let special = self.expand_all.as_deref().is_some_and(|a| p.starts_with(a))
                            || self.expand_next.as_deref() == Some(p.as_path())
                            || (!keep.is_empty() && keep.iter().any(|k| n.to_lowercase() == *k))
                            || CollapsingState::load(&ctx, id).is_some_and(|s| s.is_open() || s.openness(&ctx) > 0.0);
                        if !special {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, self.row_h), Sense::hover());
                            self.visible.push((p.clone(), id));
                            if self.focus && self.sel.as_deref() == Some(p.as_path()) {
                                self.scroll_req = Some((r, None));
                            }
                            continue;
                        }
                    }
                    let ic = cx.icons.for_dir(&ctx, p);
                    let n = crate::icons::shown_name(p, None, n).into_owned();
                    let y0 = ui.cursor().min.y;
                    self.node(ui, cx, p, &n, ic, false, false);
                    if !CollapsingState::load(&ctx, id).is_some_and(|s| s.is_open() || s.openness(&ctx) > 0.0) {
                        self.row_h = (ui.cursor().min.y - y0 - spacing).max(1.0);
                    }
                }
            });
        if spring {
            self.expand_next = Some(path.to_path_buf());
            ui.ctx().request_repaint();
        }
        if toggle {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.toggle(ui);
            st.store(ui.ctx());
        }
    }
}

/// Значок 16×16 на початку рядка `item` (по вертикалі — посередині).
fn icon_rect(r: &egui::Response) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(r.rect.left(), r.rect.center().y - 8.0), egui::vec2(16.0, 16.0))
}

/// Шлях малими літерами: Windows не розрізняє регістр («E:\downloads» і «E:\Downloads» — та сама тека).
fn lc(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}

/// Розгорнути чи згорнути вузол-теку верхнього рівня (до його малювання).
fn force_node(ui: &mut Ui, path: &Path, force: Option<bool>) {
    if let Some(on) = force {
        let id = ui.make_persistent_id(("tree", path, false));
        let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, on);
        st.set_open(on);
        st.store(ui.ctx());
    }
}

/// Група дерева (Обране, Колекції, Бібліотеки…): клік по назві згортає/розгортає.
fn group(ui: &mut Ui, force: Option<bool>, ic: Option<TextureId>, title: &str, key: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("section", key));
    if let Some(on) = force {
        let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
        st.set_open(on);
        st.store(ui.ctx());
    }
    let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let header = st.show_header(ui, |ui| item(ui, ic, title, false));
    let (_, hr, _) = header.body(add);
    if hr.inner.clicked() {
        st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
        st.toggle(ui);
        st.store(ui.ctx());
    }
}

/// Клік по «Цьому ПК», «Мережі» чи Кошику — відкрити, правий клік — меню (0.45.1).
fn place(r: &egui::Response, cx: &mut TreeCx, loc: Loc) {
    if r.clicked() {
        cx.actions.push(Action::Navigate(cx.pane, loc));
    } else if r.secondary_clicked() {
        cx.actions.push(Action::ContextMenu(cx.pane, crate::ctxmenu::MenuTarget::Place(loc)));
    }
}

/// Рядок без розгортання (Мережа, Кошик) — з відступом, як у вузлів із трикутником.
fn leaf(ui: &mut Ui, ic: Option<TextureId>, label: &str, current: bool) -> egui::Response {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().indent);
        item(ui, ic, label, current)
    })
    .inner
}

/// Рядок дерева: іконка + назва, підсвічування поточної теки.
fn item(ui: &mut Ui, ic: Option<TextureId>, label: &str, current: bool) -> egui::Response {
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ic.is_some() {
                icon(ui, ic);
            }
            ui.add(egui::Label::new(label).selectable(false).truncate())
        })
        .response;
    let r = ui.interact(r.rect, r.id.with("click"), Sense::click());
    let fill = if current {
        Some(ui.visuals().selection.bg_fill)
    } else if r.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(c) = fill {
        ui.painter().set(bg, egui::Shape::rect_filled(r.rect.expand(1.0), egui::CornerRadius::same(2), c));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(l: &[TreeSection]) -> Vec<&str> {
        l.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn layout_fills_gaps() {
        let def = layout(&[]);
        assert_eq!(ids(&def), SECTIONS.iter().map(|s| s.0).collect::<Vec<_>>());
        let sec = |id: &str| TreeSection { id: id.into(), visible: false, open: false };
        // невідомий і повторений — пропущено, решта — біля своїх сусідів
        let l = layout(&[sec("libs"), sec("new-one"), sec("thispc"), sec("libs")]);
        assert_eq!(ids(&l), ["home", "fav", "desktop", "libs", "servers", "thispc", "network", "recycle", "clouds", "colls"]);
        assert!(!l[3].visible && l[4].visible);
        assert_eq!(layout(&def), def);
        assert_eq!(layout(&layout_libs_first()), layout_libs_first());
        let one: TreeSection = serde_json::from_str(r#"{"id":"fav"}"#).unwrap();
        assert!(one.visible);
    }
}
