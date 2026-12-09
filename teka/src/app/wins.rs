//! Кілька вікон «Теки» (0.28): Ctrl+N — нове вікно з власними панелями,
//! деревом і розкладкою в тому ж процесі. Налаштування, мітки, колекції, журнал і черга операцій — спільні.
//!
//! Як це працює: стан вікна (`WinState`) головне вікно тримає прямо в полях `App`. Щоб намалювати
//! друге вікно, його стан обмінюється з полями `App` (`swap_win`), а стан головного тим часом
//! лежить у `App::parked`. Тож увесь код, що працює з `self.panes`/`self.active`, без змін діє
//! у вікні, яке зараз малюється. Фонові опитування (пошук, стовпці, розміри, зміни на диску)
//! проходять по панелях усіх вікон — макрос `all_panes!`.

use super::*;

/// Стан одного вікна (див. опис модуля).
pub(crate) struct WinState {
    /// 0 — головне вікно, далі — порядкові номери нових вікон.
    pub id: u32,
    pub open: bool,
    title_themed: bool,
    pub(super) panes: [Pane; 2],
    pub(super) active: usize,
    pub(super) dual: bool,
    pub(super) show_tree: bool,
    pub(super) tree: Tree,
    rects: [Rect; 2],
    anim: [(Instant, f32); 2],
    anim_loc: [Loc; 2],
    linked: bool,
    link_prev: [Option<PathBuf>; 2],
    hover_pane: Option<usize>,
    show_viewer: bool,
    find_open: bool,
    typeahead: (String, Instant),
    quick_search: String,
    text_focus: bool,
    paste_was_down: bool,
    menu_from_key: bool,
}

impl WinState {
    /// Видимі панелі цього (не поточного) вікна.
    pub(super) fn visible(&self) -> Vec<usize> {
        if self.dual {
            vec![0, 1]
        } else {
            vec![self.active]
        }
    }
}

/// Усі панелі всіх вікон (поточного, інших і «запаркованого» головного).
macro_rules! all_panes {
    ($s:expr) => {
        $s.panes.iter_mut().chain($s.wins.iter_mut().chain($s.parked.iter_mut()).flat_map(|w| w.panes.iter_mut()))
    };
}
pub(crate) use all_panes;

impl App {
    /// Обміняти стан вікна з полями `App`.
    fn swap_win(&mut self, w: &mut WinState) {
        use std::mem::swap;
        swap(&mut self.panes, &mut w.panes);
        swap(&mut self.active, &mut w.active);
        swap(&mut self.dual, &mut w.dual);
        swap(&mut self.show_tree, &mut w.show_tree);
        swap(&mut self.tree, &mut w.tree);
        swap(&mut self.rects, &mut w.rects);
        swap(&mut self.anim, &mut w.anim);
        swap(&mut self.anim_loc, &mut w.anim_loc);
        swap(&mut self.linked, &mut w.linked);
        swap(&mut self.link_prev, &mut w.link_prev);
        swap(&mut self.hover_pane, &mut w.hover_pane);
        swap(&mut self.show_viewer, &mut w.show_viewer);
        swap(&mut self.find_open, &mut w.find_open);
        swap(&mut self.typeahead, &mut w.typeahead);
        swap(&mut self.quick_search, &mut w.quick_search);
        swap(&mut self.text_focus, &mut w.text_focus);
        swap(&mut self.paste_was_down, &mut w.paste_was_down);
        swap(&mut self.menu_from_key, &mut w.menu_from_key);
    }

    /// Номер вікна, що зараз малюється (0 — головне).
    pub(super) fn cur_win(&self) -> u32 {
        self.cur_win
    }

    /// Чи малюється зараз друге (не головне) вікно.
    pub(super) fn in_secondary(&self) -> bool {
        self.parked.is_some()
    }

    /// Стан головного вікна для збереження: (панелі, активна, дві панелі, дерево, перегляд, пошук).
    pub(super) fn main_state(&self) -> (&[Pane; 2], usize, bool, bool, bool, bool) {
        match &self.parked {
            Some(w) => (&w.panes, w.active, w.dual, w.show_tree, w.show_viewer, w.find_open),
            None => (&self.panes, self.active, self.dual, self.show_tree, self.show_viewer, self.find_open),
        }
    }

    /// Ctrl+N: нове вікно з тими самими теками, що в поточному.
    pub(super) fn new_window(&mut self) {
        let mk = |t: &Tab| Pane { tabs: vec![Tab::new(t.loc.clone(), t.fmt.clone())], active: 0 };
        self.next_win += 1;
        self.wins.push(WinState::new(self.next_win, [mk(self.tab(0)), mk(self.tab(1))], self.active, self.dual, self.show_tree));
        self.sizes_dirty = true;
    }

    /// Другі вікна для збереження (0.29): усі, крім головного, — і те, що зараз малюється.
    pub(super) fn extra_windows(&self) -> Vec<crate::config::LayoutSave> {
        let save = |panes: &[Pane; 2], active: usize, dual: bool, tree: bool| crate::config::LayoutSave {
            name: String::new(),
            tabs: [0, 1].map(|i| panes[i].tabs.iter().map(|t| t.loc.to_config()).collect()),
            active_tab: [panes[0].active, panes[1].active],
            active,
            dual,
            tree,
            viewer: false,
            tab_fmts: [super::tab_fmts(&panes[0]), super::tab_fmts(&panes[1])],
            tab_meta: [super::tab_meta(&panes[0]), super::tab_meta(&panes[1])],
        };
        let mut v = Vec::new();
        if self.parked.is_some() {
            v.push(save(&self.panes, self.active, self.dual, self.show_tree));
        }
        v.extend(self.wins.iter().map(|w| save(&w.panes, w.active, w.dual, w.show_tree)));
        v
    }
}

/// Відновити другі вікна з налаштувань (номери 1, 2, …).
pub(super) fn restore(list: &[crate::config::LayoutSave], deff: &FolderFormat) -> Vec<WinState> {
    list.iter()
        .enumerate()
        .map(|(n, l)| {
            let panes = [0, 1].map(|i| {
                let mut tabs: Vec<Tab> = l.tabs[i]
                    .iter()
                    .enumerate()
                    .map(|(k, s)| {
                        let mut t = Tab::new(Loc::from_config(s), l.tab_fmts[i].get(k).cloned().unwrap_or_else(|| deff.clone()));
                        if let Some(m) = l.tab_meta[i].get(k) {
                            t.set_meta(m);
                        }
                        t
                    })
                    .collect();
                if tabs.is_empty() {
                    tabs.push(Tab::new(Loc::ThisPc, deff.clone()));
                }
                Pane { active: l.active_tab[i].min(tabs.len() - 1), tabs }
            });
            WinState::new(n as u32 + 1, panes, l.active.min(1), l.dual, l.tree)
        })
        .collect()
}

impl WinState {
    fn new(id: u32, panes: [Pane; 2], active: usize, dual: bool, show_tree: bool) -> Self {
        WinState {
            id,
            open: true,
            title_themed: false,
            panes,
            active,
            dual,
            show_tree,
            tree: Tree::default(),
            rects: [Rect::NOTHING; 2],
            anim: [(Instant::now() - Duration::from_secs(5), 1.0); 2],
            anim_loc: [Loc::ThisPc, Loc::ThisPc],
            linked: false,
            link_prev: [None, None],
            hover_pane: None,
            show_viewer: false,
            find_open: false,
            typeahead: (String::new(), Instant::now()),
            quick_search: String::new(),
            text_focus: false,
            paste_was_down: false,
            menu_from_key: false,
        }
    }
}

impl App {

    /// Закрити поточне вікно (головне — як звичайно, друге — лише його).
    pub(super) fn close_window(&mut self, ctx: &egui::Context) {
        if self.in_secondary() {
            self.close_cur = true;
        } else {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
    }

    /// Заголовок другого вікна: «Тека — тека (вікно 2)».
    fn win_title(&self, n: usize) -> String {
        let t = self.tab(self.active);
        let name = match t.loc.dir().and_then(|d| d.file_name()) {
            Some(f) => f.to_string_lossy().into_owned(),
            None => t.loc.full(),
        };
        crate::tr!("{name} — Тека (вікно {n})", name, n)
    }

    /// Намалювати всі другі вікна (після головного, в тому ж кадрі).
    pub(super) fn secondary_windows(&mut self, ctx: &egui::Context) {
        let mut i = 0;
        while i < self.wins.len() {
            let mut w = self.wins.remove(i);
            let id = w.id;
            self.swap_win(&mut w);
            self.parked = Some(w);
            self.cur_win = id;
            self.close_cur = false;
            let title = self.win_title(i + 2);
            let vid = egui::ViewportId::from_hash_of(("teka-window", id));
            let builder = egui::ViewportBuilder::default()
                .with_title(title.clone())
                .with_inner_size([1200.0, 760.0])
                .with_min_inner_size([640.0, 400.0])
                .with_icon(egui::IconData { rgba: crate::icons::app_icon(64), width: 64, height: 64 });
            let mut themed = self.parked.as_ref().is_some_and(|w| w.title_themed);
            let closing = ctx.show_viewport_immediate(vid, builder, |root, _| {
                let vctx = root.ctx().clone();
                vctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
                if !themed {
                    let h = crate::system::window_by_title(&title);
                    if !h.is_null() {
                        win::set_dark_titlebar(h, crate::theme::is_dark());
                        themed = true;
                    }
                }
                self.window_body(root, &vctx, false);
                vctx.input(|i| i.viewport().close_requested())
            });
            let mut w = self.parked.take().unwrap();
            self.swap_win(&mut w);
            self.cur_win = 0;
            w.title_themed = themed;
            w.open = !(closing || self.close_cur);
            if w.open {
                self.wins.insert(i, w);
                i += 1;
            } else {
                if self.ui_win == id {
                    self.ui_win = 0;
                }
                self.sizes_dirty = true;
            }
        }
    }
}
