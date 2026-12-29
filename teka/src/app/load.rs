//! Loading tabs and background polling (changes on disk, FTP, search, columns), labels and collections. A part of
//! `impl App` moved out of app.rs (0.31).

use super::*;

impl App {
    /// Paths from other launches (Teka <path>, Explorer replacement) — open them in the tabs of the Teka window that
    /// was used last (0.44.8): the main one at once, a second one in its own frame (`take_ext_paths`).
    pub(super) fn poll_inbox(&mut self) {
        let items = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        let second = self.ui_win != 0 && self.wins.iter().any(|w| w.id == self.ui_win);
        for msg in items {
            for line in msg.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let p = PathBuf::from(line.trim_matches('"'));
                if second {
                    self.ext_paths.push(p);
                } else {
                    self.open_external(p);
                }
            }
        }
    }

    /// Requests of other programs (`remote.rs`). Called from `logic`: a hidden window answers too.
    pub(super) fn poll_remote(&mut self, ctx: &egui::Context) {
        self.expire_asks(ctx);
        for r in crate::remote::take_requests() {
            #[cfg(debug_assertions)]
            if r.body["cmd"] == "test-command" {
                if let Some(name) = r.body["id"].as_str().and_then(|id| id.strip_prefix("dlg:")) {
                    let known = self.test_dialog(name, ctx);
                    let _ = r.reply.send(if known { serde_json::json!({"ok": true}) } else { serde_json::json!({"error": "no such dialog"}) });
                    ctx.request_repaint();
                    continue;
                }
                let a = r.body["id"].as_str().and_then(|id| self.command(id));
                let _ = r.reply.send(if a.is_some() { serde_json::json!({"ok": true}) } else { serde_json::json!({"error": "no such command"}) });
                self.actions.extend(a);
                ctx.request_repaint();
                continue;
            }
            if r.body["cmd"] == "change" {
                if let Some(c) = r.change {
                    self.remote_change(c, r.body["who"].as_str().unwrap_or("").chars().take(40).collect(), r.reply, ctx);
                }
                continue;
            }
            let answer = if r.body["cmd"] == "open" { self.remote_open(&r.body, ctx) } else { self.remote_state() };
            let _ = r.reply.send(answer);
        }
    }

    /// The main window first, then the second ones.
    fn remote_state(&self) -> serde_json::Value {
        let (panes, active, dual, ..) = self.main_state();
        let mut windows = vec![crate::remote::window_state(panes, active, dual)];
        windows.extend(self.wins.iter().filter(|w| w.open).map(|w| crate::remote::window_state(&w.panes, w.active, w.dual)));
        serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "windows": windows})
    }

    /// Open a folder in a pane of the main window and select files in it. The launched program has already checked the
    /// paths; nothing is ever run from here.
    fn remote_open(&mut self, b: &serde_json::Value, ctx: &egui::Context) -> serde_json::Value {
        let Some(dir) = b["dir"].as_str().map(PathBuf::from).filter(|d| d.is_absolute()) else {
            return serde_json::json!({"error": "bad request"});
        };
        let p = match b["pane"].as_str() {
            Some("left") => 0,
            Some("right") => 1,
            Some("other") => 1 - self.active,
            _ => self.active,
        };
        self.dual |= p != self.active;
        self.active = p;
        let loc = Loc::Dir(dir.clone());
        // the folder that is already open stays as it is (its scrolling, “Back”)
        let same = matches!(&self.tab(p).loc, Loc::Dir(d) if crate::remote::low(d).trim_end_matches('\\') == crate::remote::low(&dir).trim_end_matches('\\'));
        if b["new_tab"] == true {
            self.apply(Action::NewTab(p, loc), ctx);
        } else if !same {
            self.apply(Action::Navigate(p, loc), ctx);
        } else {
            self.tab_mut(p).loaded = false; // the file may have just appeared
        }
        let want: Vec<PathBuf> = b["select"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(PathBuf::from).collect();
        if !want.is_empty() {
            self.ensure_loaded();
            let t = self.tab_mut(p);
            // names spelled as in the list, otherwise the selection does not match its items
            let own: std::collections::HashMap<String, PathBuf> = t.entries.iter().map(|e| (crate::remote::low(&e.path), e.path.clone())).collect();
            let sel: Vec<PathBuf> = want.into_iter().map(|w| own.get(&crate::remote::low(&w)).cloned().unwrap_or(w)).collect();
            t.cursor = sel.first().cloned();
            t.anchor = t.cursor.clone();
            t.selected = sel.into_iter().collect();
            t.scroll_to_cursor = true;
        }
        ctx.request_repaint();
        serde_json::json!({"ok": true})
    }

    /// In a second window's frame: open the paths from outside waiting for it and bring the window to the front.
    pub(super) fn take_ext_paths(&mut self, ctx: &egui::Context) {
        if self.ext_paths.is_empty() || self.cur_win() == 0 || self.cur_win() != self.ui_win {
            return;
        }
        for p in std::mem::take(&mut self.ext_paths) {
            self.open_external(p);
        }
        // the main window has already been brought to the front (the pipe), so taking the focus within our own
        // process is allowed
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// A path from outside (0.42): if the folder is already open in a tab (first the active pane, in it — the active
    /// tab), go to that tab, and select a file in it; otherwise a new tab in the active pane.
    pub(super) fn open_external(&mut self, path: PathBuf) {
        // “This PC”, the Recycle Bin, “Network” from the desktop (0.44.16)
        if let Some(loc) = Loc::from_shell(&path.to_string_lossy()) {
            let panes: &[usize] = if self.dual { &[self.active, 1 - self.active] } else { &[self.active] };
            let found = panes.iter().find_map(|&p| {
                let pane = &self.panes[p];
                let i = if pane.tab().loc == loc { Some(pane.active) } else { pane.tabs.iter().position(|t| t.loc == loc) };
                i.map(|i| (p, i))
            });
            match found {
                Some((p, i)) => {
                    self.active = p;
                    self.panes[p].active = i;
                    self.panes[p].tab_mut().loaded = false;
                }
                None => self.actions.push(Action::NewTab(self.active, loc)),
            }
            return;
        }
        let is_dir = win::is_dir_quick(&path);
        let (dir, file) = if is_dir.is_none() {
            // do not query the network or a sleeping drive in the window thread: with an extension it is a file,
            // without one — a folder
            match path.parent().filter(|_| path.extension().is_some()).map(Path::to_path_buf) {
                Some(d) => (d, Some(path)),
                None => (path, None),
            }
        } else if is_dir == Some(true) {
            (path, None)
        } else if path.is_file() {
            match path.parent() {
                Some(d) => (d.to_path_buf(), Some(path.clone())),
                None => return,
            }
        } else {
            return;
        };
        // the trailing “\” is dropped except for a drive root: “E:” without a slash is the current folder of the
        // drive, not the root
        let key = |p: &Path| {
            let s = p.to_string_lossy().to_lowercase();
            let t = s.trim_end_matches('\\');
            if t.len() == 2 && t.ends_with(':') && s.len() > 2 { s.clone() } else { t.to_string() }
        };
        let want = key(&dir);
        let panes: Vec<usize> = if self.dual { vec![self.active, 1 - self.active] } else { vec![self.active] };
        let mut found = None;
        for p in panes {
            let pane = &self.panes[p];
            let mut order: Vec<usize> = (0..pane.tabs.len()).collect();
            order.sort_by_key(|&i| i != pane.active);
            if let Some(i) = order.into_iter().find(|&i| matches!(&pane.tabs[i].loc, Loc::Dir(d) if key(d) == want)) {
                found = Some((p, i));
                break;
            }
        }
        let Some((p, i)) = found else {
            let p = self.active;
            match file {
                Some(f) => self.actions.push(Action::Reveal(p, f)),
                None => self.actions.push(Action::NewTab(p, Loc::Dir(dir))),
            }
            return;
        };
        self.active = p;
        self.panes[p].active = i;
        let Some(f) = file else { return };
        let t = &mut self.panes[p].tabs[i];
        let name = f.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        // the path — spelled as in the tab itself (otherwise the selection will not match the items of the list)
        let f = match t.entries.iter().find(|e| e.path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == name)) {
            Some(e) => e.path.clone(),
            None => {
                // the file is not in the list yet (just downloaded) — read the folder again
                t.loaded = false;
                match &t.loc {
                    Loc::Dir(d) => d.join(f.file_name().unwrap_or_default()),
                    _ => f,
                }
            }
        };
        t.selected = [f.clone()].into();
        t.cursor = Some(f.clone());
        t.anchor = Some(f);
        t.scroll_to_cursor = true;
    }

    pub(super) fn poll_ops(&mut self) {
        let (errs, fin) = self.jobs.poll();
        if let Some(e) = errs.into_iter().last() {
            self.status(e);
        }
        // “Undoing…” would stay on the screen as if it were not over
        if let Some((_, what)) = self.undoing.take_if(|u| fin.iter().any(|(t, e, _)| e.is_empty() && *t == u.0)) {
            self.status(crate::tr!("Скасовано: {}", what));
        }
        if let Some((_, text)) = self.tell.take_if(|u| fin.iter().any(|(t, e, _)| e.is_empty() && *t == u.0)) {
            self.status(text);
        }
        if !fin.is_empty() {
            self.reload_all();
            // the “operation finished” event (0.32) — after the folders are read again
            self.ev_ops.extend(fin);
        }
    }

    /// Put the labels from the database into the items of a tab. true — labels from NTFS streams are needed that are
    /// not there yet (`labels_ready`): the background reads them (`label_streams_bg`), the list does not wait.
    pub(super) fn apply_labels(labels: &std::collections::HashMap<String, u8>, marks: &std::collections::HashMap<String, u8>, rules: &[(crate::filters::Compiled, u8)], ads: bool, tab: &mut Tab) -> bool {
        // labels from NTFS streams — only for ordinary folders of reasonable size (a separate read for every file)
        // (in a network folder it is a request to the server for every file — only labels from the settings there)
        let ads = ads && tab.loc.dir().is_some_and(|d| matches!(tab.loc, Loc::Dir(_)) && !win::is_net_path(d)) && tab.entries.len() <= crate::model::MAX_LABEL_FILES;
        if labels.is_empty() && marks.is_empty() && rules.is_empty() && !ads {
            return false;
        }
        let virt = tab.loc.is_virtual() && !matches!(tab.loc, Loc::Search(..) | Loc::Collection(_));
        let ready = std::mem::take(&mut tab.labels_ready);
        for e in &mut tab.entries {
            let key = crate::tools::label_key(&e.path);
            e.status = marks.get(&key).copied().unwrap_or(0);
            let stream = std::mem::take(&mut e.label);
            e.label = labels.get(&key).copied().unwrap_or(0);
            if e.label == 0 && ads {
                e.label = if ready { stream } else { 0 };
            }
            // a label set by hand has priority; otherwise — the first matching filter
            if e.label == 0 {
                if let Some((_, l)) = rules.iter().find(|(c, _)| c.matches(&crate::filters::Item::from_entry(e, virt))) {
                    e.label = *l;
                }
            }
        }
        ads && !ready
    }

    /// Labels from NTFS streams read in the background — into the tabs with the same folder.
    pub(super) fn poll_label_reads(&mut self) {
        let mut i = 0;
        while i < self.label_reads.len() {
            let m = match self.label_reads[i].1.try_recv() {
                Ok(m) => m,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Err(_) => {
                    self.label_reads.remove(i);
                    continue;
                }
            };
            let (loc, _) = self.label_reads.remove(i);
            let rules = self.label_rules();
            for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| t.loc == loc && t.loaded) {
                let before: Vec<u8> = t.entries.iter().map(|e| e.label).collect();
                for e in &mut t.entries {
                    e.label = m.get(&e.path).copied().unwrap_or(0);
                }
                t.labels_ready = true;
                Self::apply_labels(&self.labels, &self.status_marks, &rules, self.nav.label_ads, t);
                if t.entries.iter().map(|e| e.label).ne(before) {
                    t.resort();
                }
            }
        }
    }

    /// “Filter → label” rules from the library.
    pub(super) fn label_rules(&self) -> Vec<(crate::filters::Compiled, u8)> {
        self.filters.iter().filter(|f| f.label > 0).filter_map(|f| f.root.compile().ok().map(|c| (c, f.label))).collect()
    }

    pub(super) fn coll_names(&self) -> Vec<String> {
        self.collections.iter().map(|c| c.name.clone()).collect()
    }

    /// Items of a collection (paths that do not exist are skipped).
    pub(super) fn collection_entries(&mut self, name: &str) -> Vec<crate::model::Entry> {
        let paths: Vec<String> = self.collections.iter().find(|c| c.name == name).map(|c| c.paths.clone()).unwrap_or_default();
        paths
            .iter()
            .filter_map(|p| {
                let p = PathBuf::from(p);
                let md = std::fs::metadata(&p).ok()?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                let mut e = crate::model::make_entry(p, name, &md);
                e.type_name = self.types.of(&e);
                Some(e)
            })
            .collect()
    }

    /// The folder for new files of the tools: the other pane (if it has a folder), otherwise the current one.
    pub(super) fn target_dir(&self) -> Option<PathBuf> {
        let p = self.active;
        if self.dual {
            if let Some(d) = self.cur_dir(1 - p) {
                return Some(d);
            }
        }
        self.cur_dir(p).or_else(|| self.sel().first().and_then(|f| f.parent().map(Path::to_path_buf)))
    }

    pub(super) fn poll_changes(&mut self, ctx: &egui::Context) {
        let pending = self.changed.lock().map(|s| !s.is_empty()).unwrap_or(false);
        if !pending {
            return;
        }
        if self.last_reload.elapsed() < Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(300));
            return;
        }
        let ch = std::mem::take(&mut *self.changed.lock().unwrap_or_else(|e| e.into_inner()));
        self.last_reload = Instant::now();
        // the “new files” event (0.33): remember the content of the folders before reading them again
        let watch_new = self.nav.events_on && !self.nav.ev_new.trim().is_empty();
        let mut before: Vec<(PathBuf, std::collections::HashSet<PathBuf>)> = Vec::new();
        for pane in all_panes!(self) {
            let act = pane.active;
            for (i, t) in pane.tabs.iter_mut().enumerate() {
                if t.loc.dir().is_some_and(|d| ch.contains(d)) {
                    if watch_new && i == act && t.loaded && matches!(t.loc, Loc::Dir(_)) {
                        let d = t.loc.dir().unwrap().to_path_buf();
                        if !before.iter().any(|(x, _)| *x == d) {
                            before.push((d, t.entries.iter().map(|e| e.path.clone()).collect()));
                        }
                    }
                    t.loaded = false;
                    t.quiet = !watch_new;
                }
            }
        }
        for (d, set) in before {
            // if the folder is already waiting — keep the older snapshot
            if !self.ev_new.iter().any(|(x, _)| *x == d) {
                self.ev_new.push((d, set));
            }
        }
        self.tree.invalidate(&ch);
        for w in self.wins.iter_mut().chain(self.parked.iter_mut()) {
            w.tree.invalidate(&ch);
        }
        self.sizes.invalidate(&ch);
        self.sizes_dirty = true;
    }

    /// A folder on a drive: read it in the background. true — there is no list yet, do not load the tab; when it is
    /// ready, `poll_net` marks the tab for loading again. The window does not wait for a network folder at all
    /// (0.44.14), for a local one — at most `win::DISK_WAIT`: an ordinary drive manages, and the list appears in the
    /// same frame, while a sleeping one wakes up as Teka stays usable (0.44.19).
    fn defer_net(&mut self, p: usize) -> bool {
        let hidden = self.show_hidden;
        let tab = self.panes[p].tab_mut();
        let Loc::Dir(d) = &tab.loc else { return false };
        if tab.net_ready.is_some() {
            return false;
        }
        let net = win::is_net_path(d);
        // a big local folder has changed (something is downloading, a program writes): reading, labels and sorting
        // of thousands of files is a noticeable jerk while scrolling (0.44.17). After the user's actions — at once,
        // as before
        let wait = !net && !(tab.quiet && tab.error.is_none() && tab.entries.len() >= 300);
        let d = d.clone();
        let loc = tab.loc.clone();
        tab.loaded = true;
        tab.reading = false;
        tab.quiet = false;
        // an older list that is still being read must not replace the one just read
        let old = self.net_lists.iter().position(|x| x.0 == loc);
        let replaced = wait && old.is_some();
        match old {
            Some(i) if wait => drop(self.net_lists.remove(i)),
            Some(i) => {
                self.net_lists[i].1 = true; // already being read — changes after the start of the read will be picked up by the repeated one
                return true;
            }
            None => {}
        }
        let rx = crate::model::list_dir_bg(d.clone(), tab.expanded.clone(), hidden, (tab.fmt.sort, tab.fmt.asc));
        if wait {
            if let Ok(res) = rx.recv_timeout(win::LIST_WAIT) {
                // other tabs with this folder may have been waiting for the discarded read too
                if replaced {
                    for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| t.loc == loc) {
                        t.net_ready = Some(res.clone());
                        t.loaded = false;
                    }
                }
                let tab = self.panes[p].tab_mut();
                tab.net_ready = Some(res);
                tab.loaded = false;
                return false;
            }
        }
        let tab = self.panes[p].tab_mut();
        if !tab.net_shown {
            tab.entries.clear();
            tab.error = Some(crate::pane::loading(&d).t().into());
            tab.resort();
        }
        self.net_lists.push((loc, false, rx));
        true
    }

    /// Take the folders read in the background.
    pub(super) fn poll_net(&mut self) {
        let mut i = 0;
        while i < self.net_lists.len() {
            let res = match self.net_lists[i].2.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Err(_) => Err(crate::i18n::t("З'єднання перервано").into()),
            };
            let (loc, again, _) = self.net_lists.remove(i);
            for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| t.loc == loc) {
                t.net_ready = Some(res.clone());
                t.loaded = false;
            }
            // changed while being read — once more (not after a failure: that would be another timeout)
            if let (true, true, Loc::Dir(d)) = (again, res.is_ok(), &loc) {
                self.changed.lock().unwrap_or_else(|e| e.into_inner()).insert(d.clone());
            }
        }
    }

    pub(super) fn ensure_loaded(&mut self) {
        for p in self.visible_panes() {
            if !self.tab(p).loaded {
                if self.defer_net(p) {
                    continue;
                }
                if self.tab(p).loc == Loc::ThisPc {
                    self.drives = win::drives();
                    let f = self.drives_fmt.clone();
                    let t = self.panes[p].tab_mut();
                    if t.fmt_pending {
                        t.fmt = f;
                        t.fmt_src = FmtSource::Tab;
                        t.fmt_pending = false;
                    }
                }
                let hidden = self.show_hidden;
                let found = match (&self.tab(p).loc, self.tab(p).fmt_pending) {
                    (Loc::Dir(d), true) => Some(self.formats.lookup(d)),
                    _ => None,
                };
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                if let Some(found) = found {
                    tab.fmt_pending = false;
                    match found {
                        Some((f, src)) => {
                            tab.fmt = f;
                            tab.fmt_src = src;
                        }
                        // no format of its own: the format of the tab's previous folder or the default one (0.46.7)
                        None => {
                            if !self.nav.fmt_carry {
                                tab.sticky = self.formats.default.clone();
                            }
                            tab.fmt = tab.sticky.clone();
                            tab.fmt_src = FmtSource::Tab;
                        }
                    }
                }
                tab.manual = tab.loc.dir().and_then(|d| self.manual_orders.get(&d.to_string_lossy().to_lowercase())).cloned().unwrap_or_default();
                crate::crashlog::doing(format!("reading: {}", tab.loc.title()));
                tab.load(hidden, &mut self.types);
                // global filters: these patterns are never shown
                let pats: Vec<String> = self.nav.hide_patterns.split(';').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
                if !pats.is_empty() && matches!(tab.loc, Loc::Dir(_)) {
                    tab.entries.retain(|e| {
                        let n = e.name.to_lowercase();
                        !pats.iter().any(|p| if p.contains(['*', '?']) { wild_match(&n, p) } else { n == *p })
                    });
                    tab.resort();
                }
                if matches!(tab.loc, Loc::Dir(_)) && tab.entries.iter().any(|e| crate::libarc::maybe(&e.ext)) {
                    crate::libarc::warm();
                }
                if matches!(tab.loc, Loc::Dir(_)) {
                    crate::shellmenu::warm_types(tab.entries.iter().map(|e| (e.path.as_path(), e.is_dir)));
                }
                if let Loc::Ftp(b, path) = &tab.loc {
                    if tab.fmt_pending {
                        tab.fmt = tab.sticky.clone();
                        tab.fmt_pending = false;
                    }
                    let url = format!("{b}{path}");
                    let loc = tab.loc.clone();
                    tab.entries.clear();
                    tab.resort();
                    tab.error = Some(crate::ftp::LOADING.t().into());
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let r = crate::ftp::split(std::path::Path::new(&url)).ok_or_else(|| crate::i18n::t("Невірна адреса FTP").to_string()).and_then(|(site, dir)| crate::ftp::list(&site, &dir));
                        let _ = tx.send(r);
                        win::wake();
                    });
                    // an older answer must not come after the new one
                    self.ftp_lists.retain(|x| x.1 != loc);
                    self.ftp_lists.push((p, loc, rx, false));
                }
                // the Recycle Bin and Network — in the background (the network may take seconds to answer), the
                // result is handled as for servers
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                if matches!(tab.loc, Loc::Recycle | Loc::Network(_)) {
                    if tab.fmt_pending {
                        tab.fmt = match tab.loc {
                            Loc::Recycle => crate::pane::recycle_format(tab.sticky.clone()),
                            _ => crate::pane::network_format(tab.sticky.clone()),
                        };
                        tab.fmt_pending = false;
                    }
                    let loc = tab.loc.clone();
                    tab.error = Some(crate::pane::READING.t().into());
                    let (tx, rx) = std::sync::mpsc::channel();
                    let l2 = loc.clone();
                    std::thread::spawn(move || {
                        let r = match &l2 {
                            Loc::Network(s) => crate::network::list(s.as_deref()),
                            _ => crate::recycle::list(),
                        };
                        let _ = tx.send(r);
                        win::wake();
                    });
                    // usually ready within milliseconds — show it in this very frame, without “Reading…” (0.45.1)
                    match rx.recv_timeout(win::DISK_WAIT) {
                        Ok(r) => self.remote_ready(loc, r, false),
                        Err(_) => {
                            let tab = self.panes[p].tab_mut();
                            tab.entries.clear();
                            tab.resort();
                            self.ftp_lists.retain(|x| x.1 != loc);
                            self.ftp_lists.push((p, loc, rx, false));
                        }
                    }
                }
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                if let Loc::Archive(z, inner) = &tab.loc {
                    let (z, inner) = (z.clone(), inner.clone());
                    if tab.fmt_pending {
                        tab.fmt = tab.sticky.clone();
                        tab.fmt_pending = false;
                    }
                    // a big archive or a sleeping drive is read on in the background (0.44.19)
                    let (tx, rx) = std::sync::mpsc::channel();
                    // a long listing (TGZ) — in portions as it is read (0.46.3)
                    std::thread::spawn(move || {
                        let t2 = tx.clone();
                        let mut part = |v| {
                            let _ = t2.send(Ok(v));
                            win::wake();
                        };
                        let _ = tx.send(crate::archive::list_progress(&z, &inner, &mut part));
                        win::wake();
                    });
                    let res = rx.recv_timeout(win::LIST_WAIT);
                    let loc = self.tab(p).loc.clone();
                    self.ftp_lists.retain(|x| x.1 != loc);
                    // what has come may be only the first part, and other tabs may wait for the same archive: everything goes one way
                    self.ftp_lists.push((p, loc.clone(), rx, res.is_ok()));
                    let tab = self.panes[p].tab_mut();
                    tab.error = Some(crate::pane::READING.t().into());
                    match res {
                        Ok(r) => self.remote_ready(loc, r, true),
                        Err(_) => {
                            tab.entries.clear();
                            tab.resort();
                        }
                    }
                }
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                if let Loc::Collection(name) = &tab.loc {
                    let name = name.clone();
                    if tab.fmt_pending {
                        tab.fmt = crate::pane::search_format(tab.sticky.clone());
                        tab.fmt_pending = false;
                    }
                    let entries = self.collection_entries(&name);
                    let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                    tab.entries = entries;
                    tab.resort();
                }
                let rules = self.label_rules();
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                if Self::apply_labels(&self.labels, &self.status_marks, &rules, self.nav.label_ads, tab) {
                    let loc = tab.loc.clone();
                    let files = tab.entries.iter().map(|e| e.path.clone()).collect();
                    self.label_reads.retain(|x| x.0 != loc);
                    self.label_reads.push((loc, crate::model::label_streams_bg(files)));
                }
                let tab = self.panes[p].tabs.get_mut(self.panes[p].active).unwrap();
                let mut any = false;
                for e in tab.entries.iter_mut().filter(|e| e.is_dir) {
                    e.dir_size = self.sizes.get(&e.path);
                    any |= e.dir_size.is_some();
                }
                if any {
                    tab.resort();
                }
                self.sizes_dirty = true;
            }
        }
    }

    /// Start/maintain the searches of result tabs, take new finds. A search no tab looks at any more is cancelled;
    /// going “Back” starts it again.
    pub(super) fn poll_ftp(&mut self, ctx: &egui::Context) {
        // signing in to cloud storage is done (in the background) — read its tabs again
        for b in crate::cloud::take_logged_in() {
            for pane in all_panes!(self) {
                for t in pane.tabs.iter_mut() {
                    if matches!(&t.loc, Loc::Ftp(x, _) if *x == b) {
                        t.loaded = false;
                    }
                }
            }
            ctx.request_repaint();
        }
        // Recycle Bin: one more drive woke up; “Network”: new devices were found — show them
        let (bin, net) = (crate::recycle::take_late(), crate::network::take_changed());
        if bin || net {
            for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| (bin && t.loc == Loc::Recycle) || (net && t.loc == Loc::Network(None))) {
                t.loaded = false;
            }
            ctx.request_repaint();
        }
        if self.ftp_lists.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        let mut i = 0;
        while i < self.ftp_lists.len() {
            // an archive can send its listing in portions: show the latest one and keep waiting while the channel is
            // open
            let mut last = None;
            let open = loop {
                match self.ftp_lists[i].2.try_recv() {
                    Ok(r) => last = Some(r),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break true,
                    Err(_) => break false,
                }
            };
            let got = self.ftp_lists[i].3;
            self.ftp_lists[i].3 |= last.is_some();
            let loc = self.ftp_lists[i].1.clone();
            if open {
                i += 1;
            } else {
                self.ftp_lists.remove(i);
                if last.is_none() && !got {
                    last = Some(Err(crate::i18n::t("З'єднання перервано").into()));
                }
            }
            if let Some(res) = last {
                self.remote_ready(loc, res, open);
            } else if !open {
                // the last part has been shown already
                for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| t.loc == loc) {
                    t.reading = false;
                }
            }
        }
    }

    /// The listing of a server, a cloud, the Recycle Bin or “Network” is ready — show it. `more` — only a part of it, the rest is still being read.
    fn remote_ready(&mut self, loc: Loc, res: Result<Vec<crate::model::Entry>, String>, more: bool) {
        // every tab with this folder, in any window and also out of view, that waits for this reading: one reading serves them all.
        // When none waits it is news for a tab that has its list already
        let waiting = |t: &Tab| t.reading || matches!(t.error.as_deref(), Some(e) if e == crate::ftp::LOADING.t() || e == crate::pane::READING.t());
        let mut to: Vec<u64> = all_panes!(self).flat_map(|pn| pn.tabs.iter()).filter(|t| t.loc == loc && waiting(t)).map(|t| t.uid).collect();
        if to.is_empty() {
            to.extend(all_panes!(self).flat_map(|pn| pn.tabs.iter()).find(|t| t.loc == loc).map(|t| t.uid));
        }
        if to.is_empty() {
            return;
        }
        let mut asks = None;
        let res = res.map(|mut v| {
            for e in &mut v {
                // devices of “Network” come with their own type
                if e.type_name.is_empty() {
                    e.type_name = self.types.of(e);
                }
            }
            v
        });
        let res = res.map_err(|e| {
            if e == crate::ftp::NEED_PASSWORD.t() {
                let Loc::Ftp(b, _) = &loc else { return e };
                if let Some((site, _, _)) = crate::ftp::parse(b).filter(|x| x.0.cloud > 0) {
                    asks = Some(Dialog::CloudLogin { base: b.clone() });
                    return crate::tr!("Потрібен вхід у {} («{}»)", crate::ftp::kind_label(b), site.host);
                }
                asks = Some(Dialog::FtpPassword { base: b.clone(), text: String::new(), save: false, first: true });
                return crate::tr!("{e} для {b}", crate::ftp::NEED_PASSWORD.t(), b);
            }
            if let Some(rest) = e.strip_prefix(crate::sftp::HOSTKEY) {
                let (base, fp) = rest.split_once('|').unwrap_or((rest, ""));
                asks = Some(Dialog::HostKey { base: base.to_string(), fp: fp.to_string() });
                return crate::tr!("Невідомий сервер {base} — потрібне підтвердження ключа", base);
            }
            e
        });
        for t in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()).filter(|t| to.contains(&t.uid)) {
            match &res {
                Ok(v) => (t.entries, t.error) = (v.clone(), None),
                Err(e) => {
                    t.entries.clear();
                    t.error = Some(e.clone());
                }
            }
            t.reading = more;
            t.resort();
        }
        if self.dialog.is_none() {
            self.dialog = asks;
        }
    }

    pub(super) fn poll_searches(&mut self, ctx: &egui::Context) {
        let mut live = HashSet::new();
        for pane in all_panes!(self) {
            for tab in pane.tabs.iter_mut() {
                let Loc::Search(spec, id) = &tab.loc else {
                    tab.search = None;
                    continue;
                };
                let id = *id;
                live.insert(id);
                if !self.searches.contains_key(&id) {
                    let job = SearchJob::start((**spec).clone(), ctx.clone());
                    self.searches.insert(id, job);
                    tab.entries.clear();
                    tab.selected.clear();
                    tab.refilter();
                }
                let job = self.searches.get_mut(&id).unwrap();
                let new = job.take_found();
                if !new.is_empty() {
                    for mut e in new {
                        e.type_name = self.types.of(&e);
                        let key = crate::tools::label_key(&e.path);
                        if let Some(l) = self.labels.get(&key) {
                            e.label = *l;
                        }
                        e.status = self.status_marks.get(&key).copied().unwrap_or(0);
                        tab.entries.push(e);
                    }
                    tab.resort();
                }
                tab.search = Some(SearchInfo { running: job.running(), dirs: job.dirs(), error: job.error() });
                if job.running() {
                    ctx.request_repaint_after(Duration::from_millis(300));
                }
            }
        }
        self.searches.retain(|id, _| live.contains(id));
        let mut changed = Vec::new();
        for (job, name) in self.coll_jobs.values_mut() {
            let new = job.take_found();
            if new.is_empty() {
                continue;
            }
            if let Some(c) = self.collections.iter_mut().find(|c| &c.name == name) {
                for e in new {
                    let s = e.path.to_string_lossy().into_owned();
                    if !c.paths.contains(&s) {
                        c.paths.push(s);
                    }
                }
                changed.push(name.clone());
            }
        }
        let running = self.coll_jobs.values().any(|(j, _)| j.running());
        self.coll_jobs.retain(|_, (j, _)| j.running());
        if !changed.is_empty() {
            for pane in all_panes!(self) {
                for t in &mut pane.tabs {
                    if matches!(&t.loc, Loc::Collection(n) if changed.contains(n)) {
                        t.loaded = false;
                    }
                }
            }
            if !running {
                self.save_config();
            }
        }
        if running {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    /// Additional columns: pass the requests to the loader, spread the ready values over the tabs.
    pub(super) fn poll_columns(&mut self) {
        // sorting by such a column needs the values of all items
        for pane in all_panes!(self) {
            for t in &pane.tabs {
                let group = match t.fmt.group {
                    GroupKey::Col(k) => Some(k),
                    _ => None,
                };
                for k in std::iter::once(t.fmt.sort).chain(group) {
                    if crate::columns::is_lazy(k) && !t.loc.is_virtual() {
                        for e in t.entries.iter().filter(|e| e.extra_val(k).is_none() && crate::columns::applies(k, e.is_dir)) {
                            self.col_req.push((e.path.clone(), k, (e.size, e.modified)));
                        }
                    }
                }
            }
        }
        for (p, k, now) in std::mem::take(&mut self.col_req) {
            self.cols.request(p, k, now);
        }
        let done = self.cols.poll();
        if done.is_empty() {
            return;
        }
        let mut map: std::collections::HashMap<&Path, Vec<(SortKey, &crate::model::ColVal)>> = std::collections::HashMap::new();
        for (p, k, v) in &done {
            map.entry(p.as_path()).or_default().push((*k, v));
        }
        for pane in all_panes!(self) {
            for t in &mut pane.tabs {
                let mut hit = false;
                for e in &mut t.entries {
                    if let Some(vs) = map.get(e.path.as_path()) {
                        for (k, v) in vs {
                            if e.extra_val(*k).is_none() {
                                e.extra.push((*k, (*v).clone()));
                                hit |= *k == t.fmt.sort || t.fmt.group == GroupKey::Col(*k);
                            }
                        }
                    }
                }
                if hit {
                    t.resort();
                }
            }
        }
    }
}
