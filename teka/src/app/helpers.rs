//! Shared actions on panes: folder sizes, a tab's format (`change_fmt`), renaming, selecting by pattern, watching
//! folders, linked panes (moved out of app.rs, 0.34).

use super::*;

impl App {
    /// The pane in use: the window that had the focus last (`ui_win`), its active pane and the tab open there. Between
    /// the windows only: while a second window is drawn, its state lies in the fields of `App`.
    fn used_pane(&self) -> (u32, usize, &Tab) {
        match self.wins.iter().find(|w| w.id == self.ui_win) {
            Some(w) => (w.id, w.active, w.panes[w.active].tab()),
            None => (0, self.active, self.tab(self.active)),
        }
    }

    /// Whether the user has moved since `drop_hover_sizes`: the pane they are in now needs its sizes.
    pub(super) fn has_moved(&self) -> bool {
        let (w, p, t) = self.used_pane();
        self.place.as_ref().is_some_and(|x| (x.1, x.2) != (w, p) || x.3 != t.loc)
    }

    /// Give the background thread the folders whose sizes are needed.
    pub(super) fn request_sizes(&mut self) {
        if !self.sizes_dirty {
            return;
        }
        self.sizes_dirty = false;
        // the folder under the pointer goes first: it is being looked at now
        let mut want: Vec<PathBuf> = self.hover_size.iter().chain(self.manual_sizes.iter()).cloned().collect();
        if self.folder_sizes {
            let local = self.nav.sizes_local;
            let mut fixed: std::collections::HashMap<String, bool> = Default::default();
            // only the pane in use (0.57.2): the other one waits for its turn and keeps what is counted already
            for e in self.used_pane().2.entries.iter().filter(|e| e.is_dir && e.dir_size.is_none()) {
                if local {
                    let root = e.path.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()).unwrap_or_default();
                    if !*fixed.entry(root).or_insert_with(|| crate::win::is_fixed_drive(&e.path)) {
                        continue;
                    }
                }
                want.push(e.path.clone());
            }
        }
        self.sizes.set_wanted(want);
    }

    /// Put the newly counted folder sizes into the lists.
    pub(super) fn apply_sizes(&mut self) {
        if !self.sizes.take_changed() {
            return;
        }
        for tab in all_panes!(self).map(|pn| pn.tab_mut()) {
            let mut any = false;
            for e in tab.entries.iter_mut().filter(|e| e.is_dir) {
                if let Some(s) = self.sizes.get(&e.path).filter(|s| e.dir_size != Some(*s)) {
                    e.dir_size = Some(s);
                    any = true;
                }
            }
            if any && (tab.fmt.sort == SortKey::Size || tab.fmt.group == GroupKey::Size) {
                tab.resort();
            }
        }
        let sizes = &self.sizes;
        self.manual_sizes.retain(|p| sizes.get(p).is_none());
        if let Some(p) = self.hover_size.take_if(|p| sizes.get(p).is_some()) {
            self.hover_done.insert(p);
        }
    }

    /// The user went to another window, pane, tab or folder — remove the sizes counted under the pointer: while the
    /// user was elsewhere, the folder may have got more files, and the number would stay old.
    pub(super) fn drop_hover_sizes(&mut self, ctx: &egui::Context) {
        let (w, p, t) = self.used_pane();
        let here = (ctx.input(|i| i.focused), w, p, t.loc.clone());
        if self.place.as_ref() == Some(&here) {
            return;
        }
        self.place = Some(here);
        self.hover_size = None;
        crate::list::restart_hover(ctx);
        // the same for the sizes from “Calculate folder sizes” and “Always show folder sizes” (0.46.7): only those
        // visible in the panes now stay; come back to a folder and the sizes are counted again, fresh
        let mut shown: HashSet<PathBuf> = HashSet::new();
        for p in self.visible_panes() {
            shown.extend(self.tab(p).entries.iter().filter(|e| e.is_dir).map(|e| e.path.clone()));
        }
        for w in self.wins.iter() {
            for p in w.visible() {
                shown.extend(w.panes[p].tab().entries.iter().filter(|e| e.is_dir).map(|e| e.path.clone()));
            }
        }
        self.hover_done.clear();
        self.manual_sizes.retain(|p| shown.contains(p));
        self.sizes.retain(|p| shown.contains(p));
        for tab in all_panes!(self).flat_map(|pn| pn.tabs.iter_mut()) {
            for e in tab.entries.iter_mut().filter(|e| e.dir_size.is_some() && !shown.contains(&e.path)) {
                e.dir_size = None;
            }
        }
        // “Always show folder sizes” will count them again itself
        self.sizes_dirty = true;
    }

    /// Change a tab's format; if the format is saved for the folder, update the saved one too.
    pub(super) fn change_fmt(&mut self, p: usize, f: impl FnOnce(&mut FolderFormat)) {
        let tab = self.panes[p].tab_mut();
        f(&mut tab.fmt);
        let fmt = tab.fmt.clone();
        // “This PC” has its own format (drive columns), do not touch the folder formats
        if tab.loc == Loc::ThisPc {
            self.drives_fmt = fmt;
            return;
        }
        match tab.fmt_src.key() {
            Some(k) => {
                let k = k.to_string();
                self.formats.update(&k, &fmt);
            }
            // the columns of these places are their own: folders opened later in this tab must not get them
            None if matches!(tab.loc, Loc::Recycle | Loc::Search(..) | Loc::Collection(_) | Loc::Network(_)) => {}
            None => tab.sticky = fmt,
        }
        tab.resort();
        if self.folder_sizes || !self.manual_sizes.is_empty() || self.hover_size.is_some() {
            self.sizes_dirty = true;
        }
    }

    /// `rename_one` for a name typed by hand: another extension is asked about first, the file may no longer open.
    pub(super) fn rename_asked(&mut self, path: PathBuf, text: String) -> bool {
        let ext = |n: &str| Path::new(n).extension().map(|e| e.to_string_lossy().to_lowercase());
        let old = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let t = text.trim();
        let bad = t.is_empty() || t.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
        if bad || ext(&old).is_none() || ext(&old) == ext(t) || win::stands(&path) == Some(win::Kind::Dir) {
            return self.rename_typed(path, text);
        }
        let text = crate::tr!("Після зміни розширення файл може не відкриватися.\nПерейменувати «{}» на «{}»?", old, t);
        self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Перейменувати").into(), text, danger: false, then: ConfirmThen::Rename(path, t.to_string()) });
        true
    }

    /// `rename_one`; a file in use gets a window that names the program. Not for scripts: these go on without questions.
    pub(super) fn rename_typed(&mut self, path: PathBuf, text: String) -> bool {
        let local = !crate::ftp::is_ftp_path(&path);
        let before = self.status.take();
        let (name, from) = (text.trim().to_string(), path.clone());
        let ok = self.rename_one(path.clone(), text);
        let bad = name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
        if !ok && local && !bad && win::stands(&path.with_file_name(&name)) == Some(win::Kind::Nothing) && self.ask_busy(path, name.clone()) {
            self.status = before; // the window says it
            return true;
        }
        if let Some(w) = self.props.as_mut().filter(|_| local) {
            w.renamed(&from, &from.with_file_name(&name));
        }
        ok
    }

    pub(super) fn rename_one(&mut self, path: PathBuf, text: String) -> bool {
        let t = text.trim().to_string();
        if crate::ftp::is_ftp_path(&path) {
            if t.is_empty() || t.contains(['/', '\\']) {
                self.status(crate::i18n::t("Невірна назва"));
                return false;
            }
            // FTP servers replace a file with this name without a word
            let full = path.to_string_lossy().into_owned();
            let (dir, old) = full.rsplit_once('/').unwrap_or((full.as_str(), ""));
            if t != old && self.taken(std::slice::from_ref(&PathBuf::from(&t)), Path::new(dir)).is_none_or(|v| !v.is_empty()) {
                self.status(crate::tr!("«{}» уже існує", t));
                return false;
            }
            self.jobs.submit_net(crate::tr!("Перейменування на сервері → «{t}»", t), move || crate::ftp::rename(&path, &t).map(|_| None));
            return true;
        }
        let old_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if t.is_empty() || t.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            self.status(crate::i18n::t("Назва не може бути порожньою чи містити \\ / : * ? \" < > |"));
            return false;
        }
        let new = path.with_file_name(&t);
        if new == path {
            return true;
        }
        if !self.answers(&path) {
            return false;
        }
        let path_was = path.clone();
        match win::rename_new(&path, &new) {
            Ok(()) => {
                self.jobs.record(crate::tr!("Перейменування «{old_name}» → «{t}»", old_name, t), Some(Undo::Rename(vec![(new.clone(), path)])));
                self.follow_names(&[(new.clone(), path_was.clone())]);
                if let Some(w) = &mut self.props {
                    w.renamed(&path_was, &new);
                }
                self.select_new(new);
                true
            }
            Err(e) => {
                self.status(if e.raw_os_error() == Some(183) { crate::tr!("«{}» уже існує", t) } else { crate::tr!("Не вдалося перейменувати: {}", io_err(&e)) });
                false
            }
        }
    }

    /// What Teka remembers by the path goes along with renamed files, (new, old) as `rename::execute` gives them: tabs that stand in a
    /// renamed folder, collections, labels and status icons (until 0.59 a file renamed in a collection fell out of it, and its label
    /// was gone).
    pub(super) fn follow_names(&mut self, done: &[(PathBuf, PathBuf)]) {
        if done.is_empty() {
            return;
        }
        let moves = crate::rename::Moves::new(done);
        let now = |p: &Path| moves.now(p);
        for t in all_panes!(self).flat_map(|p| p.tabs.iter_mut()) {
            if let Some(n) = t.loc.dir().and_then(now).filter(|_| matches!(t.loc, Loc::Dir(_))) {
                (t.loc, t.loaded) = (Loc::Dir(n), false);
            }
        }
        let mut any = false;
        for c in &mut self.collections {
            let mut here = false;
            for p in &mut c.paths {
                if let Some(n) = now(Path::new(p)) {
                    (*p, here) = (n.to_string_lossy().into_owned(), true);
                }
            }
            if here {
                // a file deleted long ago may have had this name
                let mut seen = HashSet::new();
                c.paths.retain(|p| seen.insert(p.to_lowercase()));
                any = true;
            }
        }
        any |= move_keys(&mut self.labels, done) | move_keys(&mut self.status_marks, done);
        if any {
            self.save_config();
        }
    }

    pub(super) fn select_pattern(&mut self, text: &str, deselect: bool) {
        let pats: Vec<String> = text.split(';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
        if pats.is_empty() {
            return;
        }
        let p = self.active;
        let tab = self.tab_mut(p);
        let hits: Vec<PathBuf> = tab
            .view_paths()
            .filter(|e| {
                let n = e.name.to_lowercase();
                pats.iter().any(|pat| if pat.contains(['*', '?']) { wild_match(&n, pat) } else { n == *pat })
            })
            .map(|e| e.path.clone())
            .collect();
        let n = hits.len();
        for h in hits {
            if deselect {
                tab.selected.remove(&h);
            } else {
                tab.selected.insert(h);
            }
        }
        let what = plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
        self.status(if deselect { crate::tr!("Знято виділення: {what}", what) } else { crate::tr!("Виділено: {what}", what) });
    }

    pub(super) fn sync_watches(&mut self) {
        let mut want: HashSet<PathBuf> = self.visible_panes().into_iter().filter_map(|p| self.cur_dir(p)).collect();
        for w in self.wins.iter().chain(self.parked.iter()) {
            want.extend(w.visible().into_iter().filter_map(|p| w.panes[p].tab().loc.dir().map(Path::to_path_buf)));
        }
        if want == self.watched {
            return;
        }
        // only what is in view is watched: a tab that comes into view may have an old list (a file received while another
        // tab was open was not there until F5). A folder just entered is not loaded yet and is read anyway
        let new: HashSet<PathBuf> = want.difference(&self.watched).cloned().collect();
        for t in all_panes!(self).map(|p| p.tab_mut()).filter(|t| t.loaded && matches!(&t.loc, Loc::Dir(d) if new.contains(d))) {
            t.loaded = false;
            t.quiet = true;
        }
        let _ = self.disk_watch.send(want.iter().filter(|d| !win::is_net_path(d)).cloned().collect());
        let _ = self.net_watch.send(want.iter().filter(|d| win::is_net_path(d)).cloned().collect());
        self.watched = want;
    }

    // ------------------------------------------------------------ keyboard

    /// Linked panes: entering a subfolder or going up in one pane is repeated in the other.
    pub(super) fn sync_linked(&mut self) {
        let now = [0, 1].map(|k| self.tab(k).loc.dir().map(Path::to_path_buf));
        if self.linked && self.dual {
            for k in 0..2 {
                let (Some(old), Some(new)) = (&self.link_prev[k], &now[k]) else { continue };
                if old == new || now[1 - k] != self.link_prev[1 - k] {
                    continue; // no change, or the other pane has just changed as well
                }
                let Some(other) = now[1 - k].clone() else { continue };
                let target = if let Ok(rel) = new.strip_prefix(old) {
                    Some(other.join(rel))
                } else if let Ok(rel) = old.strip_prefix(new) {
                    other.ancestors().nth(rel.components().count()).map(Path::to_path_buf)
                } else {
                    None
                };
                match target {
                    Some(t) if win::is_dir_quick(&t).unwrap_or_else(|| win::stands(&t) == Some(win::Kind::Dir)) => self.panes[1 - k].tab_mut().navigate(Loc::Dir(t)),
                    Some(t) => self.status(crate::tr!("Пов'язана панель: немає теки «{}»", t.display())),
                    None => {}
                }
                break;
            }
        }
        self.link_prev = [0, 1].map(|k| self.tab(k).loc.dir().map(Path::to_path_buf));
    }

}
