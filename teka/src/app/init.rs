//! Start-up and saving: `App::new`, background mode and the first-run window, `save_config` (moved out of app.rs,
//! 0.34).

use super::*;

/// Watching folders: the changed folders go to `changed`.
fn dir_watcher(changed: Arc<Mutex<HashSet<PathBuf>>>, ctx: egui::Context) -> Option<notify::RecommendedWatcher> {
    notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            // in its own folder erasing renames a file 70 000 times: the window woke up for each (until 0.57.1)
            let ours = |d: &Path| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(crate::erase::WIPE));
            let dirs: Vec<PathBuf> = ev.paths.iter().filter_map(|p| p.parent()).filter(|d| !ours(d)).map(Path::to_path_buf).collect();
            if dirs.is_empty() {
                return;
            }
            if let Ok(mut s) = changed.lock() {
                s.extend(dirs);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    })
    .ok()
}

/// Watching folders in a thread of its own: `watch` and `unwatch` wait for the network or the drive to answer.
/// Network and local folders are in different threads, so that an unavailable server does not hold up the local
/// ones. The whole set of needed folders is sent into the channel. `again` — try a folder that could not be watched every
/// 10 s: a drive may not be ready when Teka starts with Windows. Not for the network (repeated tries can lock an account).
fn net_watcher(changed: Arc<Mutex<HashSet<PathBuf>>>, ctx: egui::Context, again: bool) -> std::sync::mpsc::Sender<HashSet<PathBuf>> {
    use notify::Watcher;
    let (tx, rx) = std::sync::mpsc::channel::<HashSet<PathBuf>>();
    let _ = std::thread::Builder::new().name("net-watch".into()).spawn(move || {
        let mut watcher = None;
        let mut cur: HashSet<PathBuf> = HashSet::new();
        let mut last: HashSet<PathBuf> = HashSet::new();
        loop {
            let missing = again && last.iter().any(|d| !cur.contains(d));
            let mut want = if missing {
                match rx.recv_timeout(Duration::from_secs(10)) {
                    Ok(w) => w,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => last.clone(),
                    Err(_) => return,
                }
            } else {
                match rx.recv() {
                    Ok(w) => w,
                    Err(_) => return,
                }
            };
            while let Ok(newer) = rx.try_recv() {
                want = newer;
            }
            if watcher.is_none() && !want.is_empty() {
                watcher = dir_watcher(changed.clone(), ctx.clone());
            }
            let Some(w) = &mut watcher else { continue };
            for d in cur.difference(&want) {
                let _ = w.unwatch(d);
            }
            cur.retain(|d| want.contains(d));
            for d in &want {
                if !cur.contains(d) && w.watch(d, notify::RecursiveMode::NonRecursive).is_ok() {
                    // changed between the reading and the start of the watch, or watched only now: read it once more
                    let late = missing && last.contains(d);
                    if late || std::fs::metadata(d).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(3))) {
                        changed.lock().unwrap_or_else(|e| e.into_inner()).insert(d.clone());
                        ctx.request_repaint_after(Duration::from_millis(50));
                    }
                    cur.insert(d.clone());
                }
            }
            last = want;
        }
    });
    tx
}

/// The settings could not be read, or not all of them: say it, and where the copies are.
fn broken_settings() -> Option<Dialog> {
    let lost = crate::config::LOST.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let text = if lost.is_empty() {
        crate::i18n::t("Файл налаштувань пошкоджено, прочитати його не вдалося. Його збережено поруч як teka-broken-….json. Повернути налаштування можна з резервної копії.").to_string()
    } else {
        crate::tr!("Не всі налаштування вдалося прочитати, ці стали типовими: {}. Старий файл збережено поруч як teka-broken-….json.", lost.join(", "))
    };
    Some(Dialog::Confirm { title: crate::i18n::t("Налаштування").into(), text, danger: false, then: ConfirmThen::Backups })
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, cfg: Config, startup: Vec<String>) -> Self {
        win::this_draws();
        crate::trace::step("App::new: window and OpenGL ready");
        // the entry of the previous run — before this run can make its own
        let crash_report = crate::crashlog::take_new().map(|s| (s, true));
        // the pipe comes first of all: while this start goes on, another launch must find this Teka instead of
        // opening a second one
        let inbox: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(startup));
        crate::system::start_server(cc.egui_ctx.clone(), inbox.clone());
        crate::virtdrop::install();
        #[cfg(debug_assertions)]
        crate::testapi::install(&cc.egui_ctx);
        win::set_drives_waker(cc.egui_ctx.clone());
        crate::trace::step("pipe");
        setup_style(&cc.egui_ctx);
        crate::trace::step("fonts read");
        crate::theme::apply(&cc.egui_ctx, &cfg.theme);
        crate::copier::set_ctx(cc.egui_ctx.clone());
        crate::copier::set_prefs(cfg.nav.copy_conflict, cfg.nav.copy_clear_ro, cfg.nav.copy_unbuffered, cfg.nav.copy_threads);
        crate::jobs::set_log(Some(crate::config::path().with_file_name("teka-journal.csv")));
        crate::tools::set_labels(&cfg.nav.label_defs);
        crate::i18n::set(&cfg.nav.lang);
        crate::langfiles::start(cc.egui_ctx.clone());
        crate::preview::set_dark(cfg.nav.doc_dark);
        crate::docview::set_by_others(&cfg.nav.doc_handler);
        crate::evalcol::set_cols(&cfg.nav.custom_cols);
        crate::findex::apply_prefs(cfg.nav.index_on, &cfg.nav.index_roots, cfg.nav.index_refresh);
        crate::settings::set_backup_dir(&cfg.nav.backup_dir);
        crate::settings::set_auto_backup(cfg.nav.backup_auto, cfg.nav.backup_days, cfg.nav.backup_keep);
        crate::settings::start_auto_backup();
        crate::decoders::set_ext(&cfg.nav.ext_decoders);
        crate::cloud::set_ids(crate::cloud::ids_of(&cfg.nav));
        crate::cloud::set_store(Some(crate::config::path().with_file_name("teka-cloud.dat")));
        crate::cloud::set_waker(cc.egui_ctx.clone());
        // updating: clean up what is left of the previous update, check for a new version in the background
        crate::trace::step("preferences");
        crate::update::cleanup();
        std::thread::spawn(|| {
            crate::archive::clean_temp(false);
            crate::erase::clean();
            crate::archive::clean_stages();
        });
        crate::update::set_waker(cc.egui_ctx.clone());
        if cfg.nav.update_check {
            crate::update::check();
        }
        // after an update or moving the exe, the Explorer replacement commands must lead here
        crate::trace::step("update clean-up");
        crate::system::refresh_explorer_commands();
        std::thread::spawn(crate::install::tidy);
        crate::trace::step("explorer commands");
        let hotkey = if cfg.hotkey { crate::system::Hotkey::start(cc.egui_ctx.clone()).ok() } else { None };
        crate::system::remember_main();
        win::watch_drives();
        crate::crashlog::watch_hangs();
        crate::shellmenu::warm_up(cc.egui_ctx.clone());
        crate::trace::step("hotkey, watchers, menu warm-up started");
        let started_bg = std::env::args().any(|a| a == "--background");
        if cfg.nav.autostart {
            // update the path in the Run key (the exe may have been moved) without taking over the autostart of
            // another copy
            crate::background::refresh_autostart();
        }
        let tray = (cfg.nav.background || cfg.nav.autostart || started_bg).then(|| crate::background::Tray::start(cc.egui_ctx.clone()).ok()).flatten();
        let desk = cfg.nav.desktop_dbl.then(|| crate::background::DesktopHook::start(cc.egui_ctx.clone()).ok()).flatten();
        let welcome = (!cfg.welcomed).then(crate::background::Welcome::default);

        crate::trace::step("autostart, tray, desktop hook");
        let known: Vec<(String, PathBuf)> = [
            (crate::i18n::t("Робочий стіл"), folders::DESKTOP),
            (crate::i18n::t("Документи"), folders::DOCUMENTS),
            (crate::i18n::t("Завантаження"), folders::DOWNLOADS),
            (crate::i18n::t("Зображення"), folders::PICTURES),
            (crate::i18n::t("Музика"), folders::MUSIC),
            (crate::i18n::t("Відео"), folders::VIDEOS),
        ]
        .iter()
        .filter_map(|(n, id)| win::known_folder(id).map(|p| (n.to_string(), p)))
        .collect();

        let deff = cfg.formats.default.clone().plain();
        let mut panes = panes_from(&cfg);
        if cfg.nav.startup != 0 {
            let loc = if cfg.nav.startup == 1 { Loc::ThisPc } else { home_loc(&cfg.nav) };
            for pane in &mut panes {
                *pane = Pane { tabs: vec![Tab::new(loc.clone(), deff.clone())], active: 0 };
            }
        }

        let changed: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
        crate::trace::step("known folders, tabs");
        let disk_watch = net_watcher(changed.clone(), cc.egui_ctx.clone(), true);
        let net_watch = net_watcher(changed.clone(), cc.egui_ctx.clone(), false);

        crate::trace::step("folder watchers");
        App {
            panes,
            active: cfg.active.min(1),
            dual: cfg.dual,
            show_tree: cfg.tree,
            show_hidden: cfg.hidden,
            favorites: cfg.favorites.iter().map(PathBuf::from).collect(),
            known,
            icons: { let mut i = Icons::default(); i.prewarm(&cc.egui_ctx); i },
            types: TypeNames::default(),
            drives: win::drives(),
            tree: Tree::default(),
            actions: Vec::new(),
            dialog: broken_settings(),
            dialog_err: None,
            holders: None,
            renaming: None,
            printing: None,
            print_win: None,
            arc_look: Vec::new(),
            arc_try: None,
            arc_open: Vec::new(),
            update_backup: None,
            extract_wait: None,
            receiving: Vec::new(),
            // automatic backups stop when their password cannot be read: this must not go unnoticed
            status: crate::seal::kept().err().map(|e| (e, Instant::now())),
            said: Vec::new(),
            jobs: Jobs::new(cc.egui_ctx.clone()),
            labels: cfg.labels.clone(),
            status_marks: cfg.status_marks.clone(),
            collections: cfg.collections.clone(),
            disk_watch,
            watched: HashSet::new(),
            changed,
            last_reload: Instant::now(),
            typeahead: (String::new(), Instant::now()),
            linked: false,
            link_prev: [None, None],
            hover_pane: None,
            focus_quick: false,
            update_win: false,
            crash_report,
            text_focus: false,
            paste_was_down: false,
            window: cfg.window,
            window_rect: cfg.window_rect,
            viewer_monitor: cfg.viewer_monitor,
            sizes: DirSizes::new(cc.egui_ctx.clone()),
            thumbs: Thumbs::new(cc.egui_ctx.clone()),
            formats: cfg.formats.healed(),
            folder_sizes: cfg.folder_sizes,
            manual_sizes: HashSet::new(),
            hover_size: None,
            hover_done: HashSet::new(),
            place: None,
            sizes_dirty: true,
            viewer: Viewer::default(),
            show_viewer: cfg.viewer,
            rects: [Rect::NOTHING; 2],
            searches: Default::default(),
            next_search: 1,
            find: {
                let mut f = FindPanel::new(cfg.find.clone(), cfg.find_presets.clone());
                f.collapsed = cfg.find_collapsed;
                f
            },
            find_open: cfg.find_open,
            find_height: cfg.find_height,
            split_h: if cfg.split_h > 0.0 && cfg.split_h < 1.0 { cfg.split_h } else { 0.5 },
            split_v: if cfg.split_v > 0.0 && cfg.split_v < 1.0 { cfg.split_v } else { 0.5 },
            find_resize: None,
            coll_jobs: Default::default(),
            cols: crate::columns::ColLoader::new(cc.egui_ctx.clone()),
            col_req: Vec::new(),
            filters: cfg.filters.clone(),
            filter_win: None,
            sync_tasks: cfg.sync_tasks.clone(),
            rename_presets: cfg.rename_presets.clone(),
            rename_last: cfg.rename_last.clone(),
            replace_name: None,
            manual_orders: cfg.manual_orders.clone(),
            drives_fmt: cfg.drives_fmt.clone(),
            menu_from_key: false,
            menu_edit: false,
            ev_started: false,
            ev_prev: Default::default(),
            ev_times: Vec::new(),
            ev_sel: None,
            ev_ops: Vec::new(),
            ev_tab: None,
            ev_new: Vec::new(),
            theme: cfg.theme.clone(),
            toolbar_hidden: cfg.toolbar_hidden.clone(),
            toolbar_order: cfg.toolbar_order.clone(),
            custom: cfg.custom.clone(),
            hotkey_on: cfg.hotkey,
            keymap: cfg.keys.clone(),
            imgviews: Vec::new(),
            image_viewer: cfg.image_viewer,
            quick_search: String::new(),
            ftp_sites: cfg.ftp_sites.clone(),
            fav_bar: cfg.fav_bar,
            toolbar_size: cfg.toolbar_size,
            nav: cfg.nav.clone(),
            anim: [(Instant::now() - Duration::from_secs(5), 1.0); 2],
            anim_loc: [Loc::ThisPc, Loc::ThisPc],
            closed_tabs: Vec::new(),
            title_themed: false,
            cloak_frames: 0,
            home: win::known_folder(&folders::PROFILE),
            clouds: {
                let mut v: Vec<(String, PathBuf)> = Vec::new();
                for var in ["OneDriveConsumer", "OneDriveCommercial", "OneDrive"] {
                    if let Some(p) = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_dir()) {
                        if !v.iter().any(|(_, q)| *q == p) {
                            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            v.push((n, p));
                        }
                    }
                }
                v
            },
            script: Default::default(),
            script_vars: Default::default(),
            script_if: Vec::new(),
            script_item: None,
            rhai_target: None,
            net_lists: Vec::new(),
            rule_src: Vec::new(),
            rule_known: Default::default(),
            rule_reads: Vec::new(),
            label_reads: Vec::new(),
            net_watch,
            coll_reads: Vec::new(),
            ftp_lists: Vec::new(),
            hotkey,
            tray,
            repaint_watch: Default::default(),
            copy_win: Default::default(),
            desk,
            wine: if crate::system::win_e_replaced() { crate::background::WinEHook::start(cc.egui_ctx.clone()).ok() } else { None },
            started_bg,
            hide_frames: if started_bg { 3 } else { 0 },
            welcome,
            inbox,
            ext_paths: Vec::new(),
            asks: Default::default(),
            panes_clicked: false,
            tabs_sig: 0,
            settings: None,
            layouts: cfg.layouts.clone(),
            tab_groups: cfg.tab_groups.clone(),
            sync: None,
            dupes: None,
            props: None,
            backup_win: None,
            pending_cfg: None,
            wins: if cfg.nav.restore_windows { wins::restore(&cfg.extra_windows, &deff) } else { Vec::new() },
            parked: None,
            cur_win: 0,
            next_win: if cfg.nav.restore_windows { cfg.extra_windows.len() as u32 } else { 0 },
            close_cur: false,
            ui_win: 0,
            undoing: None,
            tell: None,
        }
    }

    /// Apply the settings from teka.json without a restart (0.44: after restoring a backup or resetting). Called at
    /// the start of a frame, while the fields of `App` are the state of the main window. Tool windows, viewers and
    /// the operation queue stay; the tabs and second windows come from `cfg`.
    pub(super) fn apply_config(&mut self, ctx: &egui::Context, cfg: Config) {
        crate::theme::apply(ctx, &cfg.theme);
        crate::copier::set_prefs(cfg.nav.copy_conflict, cfg.nav.copy_clear_ro, cfg.nav.copy_unbuffered, cfg.nav.copy_threads);
        crate::tools::set_labels(&cfg.nav.label_defs);
        crate::i18n::set(&cfg.nav.lang);
        crate::preview::set_dark(cfg.nav.doc_dark);
        crate::docview::set_by_others(&cfg.nav.doc_handler);
        crate::evalcol::set_cols(&cfg.nav.custom_cols);
        crate::findex::apply_prefs(cfg.nav.index_on, &cfg.nav.index_roots, cfg.nav.index_refresh);
        crate::settings::set_backup_dir(&cfg.nav.backup_dir);
        crate::settings::set_auto_backup(cfg.nav.backup_auto, cfg.nav.backup_days, cfg.nav.backup_keep);
        crate::decoders::set_ext(&cfg.nav.ext_decoders);
        crate::cloud::set_ids(crate::cloud::ids_of(&cfg.nav));
        if cfg.hotkey != self.hotkey_on {
            self.hotkey = if cfg.hotkey { crate::system::Hotkey::start(ctx.clone()).ok() } else { None };
        }
        // tabs and second windows; the OS windows of the former second windows will close, because they are no
        // longer drawn
        let deff = cfg.formats.default.clone().plain();
        self.panes = panes_from(&cfg);
        self.wins = if cfg.nav.restore_windows { wins::restore(&cfg.extra_windows, &deff) } else { Vec::new() };
        self.next_win = self.next_win.max(self.wins.len() as u32 + 1000);
        self.ui_win = 0;
        self.active = cfg.active.min(1);
        self.dual = cfg.dual;
        self.show_tree = cfg.tree;
        self.show_hidden = cfg.hidden;
        self.window_rect = cfg.window_rect.or(self.window_rect);
        self.viewer_monitor = cfg.viewer_monitor.or(self.viewer_monitor);
        self.show_viewer = cfg.viewer;
        self.favorites = cfg.favorites.iter().map(PathBuf::from).collect();
        self.labels = cfg.labels;
        self.status_marks = cfg.status_marks;
        self.collections = cfg.collections;
        self.formats = cfg.formats.healed();
        self.folder_sizes = cfg.folder_sizes;
        self.sizes_dirty = true;
        self.find = {
            let mut f = FindPanel::new(cfg.find, cfg.find_presets);
            f.collapsed = cfg.find_collapsed;
            f
        };
        self.find_open = cfg.find_open;
        self.find_height = cfg.find_height;
        self.split_h = if cfg.split_h > 0.0 && cfg.split_h < 1.0 { cfg.split_h } else { 0.5 };
        self.split_v = if cfg.split_v > 0.0 && cfg.split_v < 1.0 { cfg.split_v } else { 0.5 };
        self.filters = cfg.filters;
        self.sync_tasks = cfg.sync_tasks;
        self.manual_orders = cfg.manual_orders;
        self.drives_fmt = cfg.drives_fmt;
        self.theme = cfg.theme;
        self.toolbar_hidden = cfg.toolbar_hidden;
        self.toolbar_order = cfg.toolbar_order;
        self.custom = cfg.custom;
        self.hotkey_on = cfg.hotkey;
        self.keymap = cfg.keys;
        self.image_viewer = cfg.image_viewer;
        self.ftp_sites = cfg.ftp_sites;
        self.fav_bar = cfg.fav_bar;
        self.toolbar_size = cfg.toolbar_size;
        self.layouts = cfg.layouts;
        self.tab_groups = cfg.tab_groups;
        let bg = cfg.nav.clone();
        let prev_auto = self.nav.autostart;
        self.nav = cfg.nav;
        for v in &mut self.imgviews {
            v.set_prefs(bg.viewer_bg, bg.viewer_top, bg.viewer_info);
            v.set_fixed(bg.viewer_fixed);
        }
        if let Err(e) = self.apply_background(ctx, bg.background, bg.autostart, bg.desktop_dbl, Some(prev_auto)) {
            self.status(e);
        }
        // caches that depend on tabs and labels
        self.tree = Tree::default();
        self.closed_tabs.clear();
        self.link_prev = [None, None];
        self.tabs_sig = 0;
        // the title bar — at once; `title_themed = false` would cloak the window for 4 frames again (a flicker)
        win::set_dark_titlebar(crate::system::main_window(), crate::theme::is_dark());
        ctx.request_repaint();
    }

    /// Turn background mode, autostart and the double click on the desktop on/off.
    /// `prev_autostart` — the previous value of the setting: the registry is changed only when it was really
    /// switched (None — an explicit choice, as in the first-run window); otherwise only `refresh_autostart`.
    pub(super) fn apply_background(&mut self, ctx: &egui::Context, background: bool, autostart: bool, desktop_dbl: bool, prev_autostart: Option<bool>) -> Result<(), String> {
        let mut err = Ok(());
        if prev_autostart != Some(autostart) {
            if autostart != crate::background::autostart_enabled() {
                err = crate::background::set_autostart(autostart);
            }
        } else if autostart {
            crate::background::refresh_autostart();
        }
        let want_tray = background || autostart || self.started_bg;
        if want_tray && self.tray.is_none() {
            match crate::background::Tray::start(ctx.clone()) {
                Ok(t) => self.tray = Some(t),
                Err(e) => err = Err(e),
            }
        } else if !want_tray {
            self.tray = None;
        }
        if desktop_dbl && self.desk.is_none() {
            match crate::background::DesktopHook::start(ctx.clone()) {
                Ok(h) => self.desk = Some(h),
                Err(e) => err = Err(e),
            }
        } else if !desktop_dbl {
            self.desk = None;
        }
        err
    }

    /// “Done” in the first-run window.
    pub(super) fn finish_welcome(&mut self, ctx: &egui::Context, w: crate::background::Welcome) {
        // a copy for tests must not touch the real autostart and Explorer replacement
        #[cfg(debug_assertions)]
        let real = !crate::testapi::enabled();
        #[cfg(not(debug_assertions))]
        let real = true;
        if real {
            self.welcome_windows(ctx, &w);
        }
        self.image_viewer = w.image_viewer;
        let restart = w.gdi_output && !crate::present::enabled();
        self.nav.gdi_output |= w.gdi_output;
        self.save_config();
        if restart {
            crate::system::restart();
        }
    }

    fn welcome_windows(&mut self, ctx: &egui::Context, w: &crate::background::Welcome) {
        if w.explorer != crate::system::explorer_replaced() {
            if let Err(e) = crate::system::set_explorer_replacement(w.explorer) {
                self.status(e);
            }
        }
        if w.explorer != crate::system::win_e_replaced() {
            if let Err(e) = crate::system::set_win_e(w.explorer) {
                self.status(e);
            }
        }
        self.wine = if w.explorer { crate::background::WinEHook::start(ctx.clone()).ok() } else { None };
        self.nav.autostart = w.autostart;
        self.nav.background = w.autostart;
        self.nav.desktop_dbl = w.desktop_dbl;
        if let Err(e) = self.apply_background(ctx, w.autostart, w.autostart, w.desktop_dbl, None) {
            self.status(e);
        }
    }

    pub(super) fn save_config(&self) {
        self.config_now().save();
    }

    /// Tabs between runs (0.42): when the tabs of the main window change (moving to a folder, a new or closed tab),
    /// the settings are prepared for writing at once (`Config::save_later`) and written no more than once a second;
    /// when the Windows session ends, `system::watch_end_session` writes what is left.
    pub(super) fn autosave_tabs(&mut self) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        {
            let (panes, active, dual, ..) = self.main_state();
            for p in panes.iter() {
                p.active.hash(&mut h);
                for t in &p.tabs {
                    t.loc.to_config().hash(&mut h);
                }
            }
            active.hash(&mut h);
            dual.hash(&mut h);
        }
        self.wins.len().hash(&mut h);
        let sig = h.finish();
        if sig != self.tabs_sig {
            let first = self.tabs_sig == 0;
            self.tabs_sig = sig;
            if !first {
                self.config_now().save_later();
            }
        }
        crate::config::flush_due();
        crate::system::watch_end_session();
    }

    pub(super) fn config_now(&self) -> Config {
        let tabs = |p: &Pane| p.tabs.iter().map(|t| t.loc.to_config()).collect::<Vec<_>>();
        // only the main window is saved (even if a second one is being drawn now)
        let (panes, active, dual, show_tree, show_viewer, find_open) = self.main_state();
        Config {
            tabs: [tabs(&panes[0]), tabs(&panes[1])],
            tab_fmts: [tab_fmts(&panes[0]), tab_fmts(&panes[1])],
            tab_meta: [tab_meta(&panes[0]), tab_meta(&panes[1])],
            active_tab: [panes[0].active, panes[1].active],
            active,
            dual,
            tree: show_tree,
            hidden: self.show_hidden,
            favorites: self.favorites.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            window: self.window,
            window_rect: crate::system::main_placement().or(self.window_rect),
            // a viewer still open when Teka ends counts as closed there
            viewer_monitor: self.imgviews.iter().rev().find_map(|v| v.monitor).or(self.viewer_monitor),
            formats: self.formats.clone(),
            folder_sizes: self.folder_sizes,
            viewer: show_viewer,
            labels: self.labels.clone(),
            status_marks: self.status_marks.clone(),
            collections: self.collections.clone(),
            theme: self.theme.clone(),
            toolbar_hidden: self.toolbar_hidden.clone(),
            toolbar_order: self.toolbar_order.clone(),
            custom: self.custom.clone(),
            hotkey: self.hotkey_on,
            layouts: self.layouts.clone(),
            keys: self.keymap.clone(),
            image_viewer: self.image_viewer,
            ftp_sites: self.ftp_sites.clone(),
            fav_bar: self.fav_bar,
            toolbar_size: self.toolbar_size,
            nav: self.nav.clone(),
            find: self.find.st.clone(),
            find_presets: self.find.presets.clone(),
            find_open,
            find_height: self.find_height,
            split_h: self.split_h,
            split_v: self.split_v,
            find_collapsed: self.find.collapsed,
            manual_orders: self.manual_orders.clone(),
            drives_fmt: self.drives_fmt.clone(),
            filters: self.filters.clone(),
            sync_tasks: self.sync_tasks.clone(),
            rename_presets: self.rename_presets.clone(),
            rename_last: self.rename_last.clone(),
            welcomed: self.welcome.is_none(),
            tab_groups: self.tab_groups.clone(),
            extra_windows: self.extra_windows(),
        }
    }

}

/// Tabs of both panes of the main window from the settings (an empty pane — “This PC” / “Downloads”).
pub(super) fn panes_from(cfg: &Config) -> [Pane; 2] {
    let downloads = win::known_folder(&folders::DOWNLOADS).map(Loc::Dir).unwrap_or(Loc::ThisPc);
    let deff = cfg.formats.default.clone().plain();
    let mk = |v: &Vec<String>, fmts: &Vec<FolderFormat>, metas: &Vec<crate::config::TabMeta>, act: usize, default: Loc| {
        let mut tabs: Vec<Tab> = v
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut t = Tab::new(Loc::from_config(s), fmts.get(i).cloned().unwrap_or_else(|| deff.clone()));
                if let Some(m) = metas.get(i) {
                    t.set_meta(m);
                }
                t
            })
            .collect();
        if tabs.is_empty() {
            tabs.push(Tab::new(default, deff.clone()));
        }
        let active = act.min(tabs.len() - 1);
        Pane { tabs, active }
    };
    [
        mk(&cfg.tabs[0], &cfg.tab_fmts[0], &cfg.tab_meta[0], cfg.active_tab[0], Loc::ThisPc),
        mk(&cfg.tabs[1], &cfg.tab_fmts[1], &cfg.tab_meta[1], cfg.active_tab[1], downloads),
    ]
}
