//! Several Teka windows (0.28): Ctrl+N — a new window with its own panes, tree and layout in the same process. The
//! settings, labels, collections, log and operation queue are shared.
//!
//! How it works: the main window keeps its state (`WinState`) right in the fields of `App`. To draw a second window,
//! its state is swapped with the fields of `App` (`swap_win`), and the state of the main one meanwhile lies in
//! `App::parked`. So all code that works with `self.panes`/`self.active` acts without changes in the window being
//! drawn. Background polls (search, columns, sizes, changes on disk) go through the panes of all windows — the macro
//! `all_panes!`.

use super::*;

/// State of one window (see the module description).
pub(crate) struct WinState {
    /// 0 — the main window, then the ordinal numbers of the new windows.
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
    /// Visible panes of this (not the current) window.
    pub(super) fn visible(&self) -> Vec<usize> {
        if self.dual {
            vec![0, 1]
        } else {
            vec![self.active]
        }
    }
}

/// All panes of all windows (the current one, the others and the “parked” main one).
macro_rules! all_panes {
    ($s:expr) => {
        $s.panes.iter_mut().chain($s.wins.iter_mut().chain($s.parked.iter_mut()).flat_map(|w| w.panes.iter_mut()))
    };
}
pub(crate) use all_panes;

impl App {
    /// Swap the state of a window with the fields of `App`.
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

    /// Number of the window being drawn (0 — the main one).
    pub(super) fn cur_win(&self) -> u32 {
        self.cur_win
    }

    /// Whether a second (not the main) window is being drawn now.
    pub(super) fn in_secondary(&self) -> bool {
        self.parked.is_some()
    }

    /// State of the main window for saving: (panes, the active one, two panes, tree, preview, search).
    pub(super) fn main_state(&self) -> (&[Pane; 2], usize, bool, bool, bool, bool) {
        match &self.parked {
            Some(w) => (&w.panes, w.active, w.dual, w.show_tree, w.show_viewer, w.find_open),
            None => (&self.panes, self.active, self.dual, self.show_tree, self.show_viewer, self.find_open),
        }
    }

    /// Ctrl+N: a new window with the same folders as the current one.
    pub(super) fn new_window(&mut self) {
        let mk = |t: &Tab| {
            let mut n = Tab::new(t.loc.clone(), t.fmt.clone());
            // from the Recycle Bin or a collection: folders opened there later look as in this tab
            if !matches!(t.loc, Loc::Dir(_)) {
                n.sticky = t.sticky.clone();
            }
            Pane { tabs: vec![n], active: 0 }
        };
        self.next_win += 1;
        self.wins.push(WinState::new(self.next_win, [mk(self.tab(0)), mk(self.tab(1))], self.active, self.dual, self.show_tree));
        self.sizes_dirty = true;
    }

    /// Second windows for saving (0.29): all except the main one, including the one being drawn now.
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

/// Restore second windows from the settings (numbers 1, 2, …).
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

    /// Close the current window (the main one — as usual, a second one — only itself).
    pub(super) fn close_window(&mut self, ctx: &egui::Context) {
        if self.in_secondary() {
            self.close_cur = true;
        } else {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
    }

    /// Title of a second window: “Teka — folder (window 2)”.
    fn win_title(&self, n: usize) -> String {
        let t = self.tab(self.active);
        let name = match t.loc.dir().and_then(|d| d.file_name()) {
            Some(f) => f.to_string_lossy().into_owned(),
            None => t.loc.full(),
        };
        crate::tr!("{name} — Тека (вікно {n})", name, n)
    }

    /// Draw all second windows (after the main one, in the same frame).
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
            #[cfg(debug_assertions)]
            let builder = crate::testapi::builder(builder);
            let mut themed = self.parked.as_ref().is_some_and(|w| w.title_themed);
            let closing = ctx.show_viewport_immediate(vid, builder, |root, _| {
                let vctx = root.ctx().clone();
                note_popups(&vctx);
                // only a new title: every command asks for another frame (see imgview.rs)
                let id = egui::Id::unique(("win-title", vctx.viewport_id()));
                if vctx.data(|d| d.get_temp::<String>(id)).as_deref() != Some(title.as_str()) {
                    vctx.data_mut(|d| d.insert_temp(id, title.clone()));
                    vctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
                }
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
