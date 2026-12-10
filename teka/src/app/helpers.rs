//! Спільні дії над панелями: розміри тек, формат вкладки (`change_fmt`), перейменування, виділення за шаблоном,
//! стеження за теками, пов'язані панелі (винесено з app.rs, 0.34).

use super::*;

impl App {
    /// Задати фоновому потоку теки, розміри яких потрібні.
    pub(super) fn request_sizes(&mut self) {
        if !self.sizes_dirty {
            return;
        }
        self.sizes_dirty = false;
        let mut want: Vec<PathBuf> = self.manual_sizes.iter().cloned().collect();
        if self.folder_sizes {
            let local = self.nav.sizes_local;
            let mut fixed: std::collections::HashMap<String, bool> = Default::default();
            let mut vis: Vec<&Tab> = self.visible_panes().into_iter().map(|p| self.tab(p)).collect();
            for w in self.wins.iter().chain(self.parked.iter()) {
                vis.extend(w.visible().into_iter().map(|p| w.panes[p].tab()));
            }
            for t in vis {
                for e in t.entries.iter().filter(|e| e.is_dir && e.dir_size.is_none()) {
                    if local {
                        let root = e.path.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()).unwrap_or_default();
                        if !*fixed.entry(root).or_insert_with(|| crate::win::is_fixed_drive(&e.path)) {
                            continue;
                        }
                    }
                    want.push(e.path.clone());
                }
            }
        }
        self.sizes.set_wanted(want);
    }

    /// Підставити нові обчислені розміри тек у списки.
    pub(super) fn apply_sizes(&mut self) {
        if !self.sizes.take_changed() {
            return;
        }
        for tab in all_panes!(self).map(|pn| pn.tab_mut()) {
            let mut any = false;
            for e in tab.entries.iter_mut().filter(|e| e.is_dir && e.dir_size.is_none()) {
                if let Some(s) = self.sizes.get(&e.path) {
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
    }

    /// Змінити формат вкладки; якщо формат збережений для теки — оновити й збережений.
    pub(super) fn change_fmt(&mut self, p: usize, f: impl FnOnce(&mut FolderFormat)) {
        let tab = self.panes[p].tab_mut();
        f(&mut tab.fmt);
        let fmt = tab.fmt.clone();
        // «Цей ПК» має власний формат (стовпці дисків), не чіпаємо формат тек
        if tab.loc == Loc::ThisPc {
            self.drives_fmt = fmt;
            return;
        }
        match tab.fmt_src.key() {
            Some(k) => {
                let k = k.to_string();
                self.formats.update(&k, &fmt);
            }
            None => tab.sticky = fmt,
        }
        tab.resort();
        if self.folder_sizes || !self.manual_sizes.is_empty() {
            self.sizes_dirty = true;
        }
    }

    pub(super) fn rename_one(&mut self, path: PathBuf, text: String) -> bool {
        let t = text.trim().to_string();
        if crate::ftp::is_ftp_path(&path) {
            if t.is_empty() || t.contains(['/', '\\']) {
                self.status(crate::i18n::t("Невірна назва"));
                return false;
            }
            self.jobs.submit_net(crate::tr!("Перейменування на FTP → «{t}»", t), move || crate::ftp::rename(&path, &t).map(|_| None));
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
        match std::fs::rename(&path, &new) {
            Ok(()) => {
                self.jobs.record(crate::tr!("Перейменування «{old_name}» → «{t}»", old_name, t), Some(Undo::Rename(vec![(new.clone(), path)])));
                self.select_new(new);
                true
            }
            Err(e) => {
                self.status(crate::tr!("Не вдалося перейменувати: {}", io_err(&e)));
                false
            }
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
        if let Some(w) = &mut self.watcher {
            for d in self.watched.difference(&want).filter(|d| !win::is_net_path(d)) {
                let _ = w.unwatch(d);
            }
            for d in want.difference(&self.watched).filter(|d| !win::is_net_path(d)) {
                let _ = w.watch(d, notify::RecursiveMode::NonRecursive);
            }
        }
        let _ = self.net_watch.send(want.iter().filter(|d| win::is_net_path(d)).cloned().collect());
        self.watched = want;
    }

    // ------------------------------------------------------------ клавіатура

    /// Пов'язані панелі: вхід у підтеку чи перехід угору в одній панелі повторюється в іншій.
    pub(super) fn sync_linked(&mut self) {
        let now = [0, 1].map(|k| self.tab(k).loc.dir().map(Path::to_path_buf));
        if self.linked && self.dual {
            for k in 0..2 {
                let (Some(old), Some(new)) = (&self.link_prev[k], &now[k]) else { continue };
                if old == new || now[1 - k] != self.link_prev[1 - k] {
                    continue; // без змін або інша панель теж щойно змінилася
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
                    Some(t) if t.is_dir() => self.panes[1 - k].tab_mut().navigate(Loc::Dir(t)),
                    Some(t) => self.status(crate::tr!("Пов'язана панель: немає теки «{}»", t.display())),
                    None => {}
                }
                break;
            }
        }
        self.link_prev = [0, 1].map(|k| self.tab(k).loc.dir().map(Path::to_path_buf));
    }

}
