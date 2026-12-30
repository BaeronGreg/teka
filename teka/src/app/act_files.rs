//! Actions on files and the selection: clipboard, copying, deleting, renaming, labels, archives, file tools. A
//! handler for `App::apply` (0.32): returns the action back if it is not about this topic.

use super::*;

impl App {
    pub(super) fn act_files(&mut self, a: Action, ctx: &egui::Context) -> Option<Action> {
        let p = self.active;
        let _ = (p, &ctx);
        match a {
            Action::ClipCopy(cut) => {
                let sel = self.sel();
                if win::clipboard_set_files(&sel, cut) {
                    let what = plural(sel.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                    self.status(if cut { crate::tr!("Вирізано: {what}", what) } else { crate::tr!("Скопійовано в буфер: {what}", what) });
                }
            }
            Action::Paste => {
                let Some(dir) = self.cur_dir(p) else { return None };
                match win::clipboard_get_files() {
                    Some((files, cut)) if !files.is_empty() => {
                        self.run_op(if cut { FileOp::Move } else { FileOp::Copy }, files, Some(dir));
                        // a question is open: “No” must leave what was cut in the clipboard
                        if cut && !matches!(&self.dialog, Some(Dialog::Confirm { then: ConfirmThen::Op(..) | ConfirmThen::Replace(..), .. })) {
                            win::clipboard_clear();
                        }
                    }
                    // a text or a picture: without a word it looked as if the key did not work
                    _ => match crate::virtdrop::from_clipboard() {
                        Some(from) => self.receive(from, dir),
                        None => self.status(crate::i18n::t("У буфері обміну немає файлів")),
                    },
                }
            }
            Action::Transfer { paths, dest, mv } => {
                self.run_op(if mv { FileOp::Move } else { FileOp::Copy }, paths, Some(dest))
            }
            Action::TransferToOther(mv) => {
                if !self.dual {
                    self.status(crate::i18n::t("Увімкніть дві панелі, щоб копіювати між ними"));
                    return None;
                }
                let dest = match &self.tab(1 - p).loc {
                    Loc::Ftp(b, path) => Some(PathBuf::from(format!("{b}{path}"))),
                    l => l.dir().map(Path::to_path_buf),
                };
                let Some(dest) = dest else {
                    self.status(crate::i18n::t("В іншій панелі відкрийте теку призначення"));
                    return None;
                };
                let paths = self.sel();
                self.run_op(if mv { FileOp::Move } else { FileOp::Copy }, paths, Some(dest));
            }
            // in the Recycle Bin “Delete” means permanently (what is already there cannot go to the Recycle Bin)
            Action::Delete(_) if self.tab(p).loc == Loc::Recycle => {
                let paths = self.sel();
                if paths.is_empty() {
                    return None;
                }
                let names: Vec<String> = self.tab(p).entries.iter().filter(|e| paths.contains(&e.path)).map(|e| e.name.clone()).collect();
                let what = match names.as_slice() {
                    [one] => crate::tr!("«{}»", one),
                    _ => plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів")),
                };
                self.dialog = Some(Dialog::Confirm {
                    title: crate::i18n::t("Кошик").into(),
                    text: crate::tr!("Видалити назавжди {what}?\nЦе не можна відмінити.", what),
                    danger: true,
                    then: ConfirmThen::RecyclePurge(paths),
                });
            }
            Action::RecycleRestore => {
                let paths = self.sel();
                if paths.is_empty() {
                    return None;
                }
                let what = plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                // “Undo” — back to the Recycle Bin
                let title = crate::tr!("Відновлення з Кошика: {what}", what);
                self.tell = Some((title.clone(), crate::tr!("Відновлено з Кошика: {}", what)));
                self.jobs.submit(title, move || {
                    let back = crate::recycle::restore(&paths)?;
                    Ok((!back.is_empty()).then_some(crate::jobs::Undo::Recycle(back)))
                });
            }
            Action::EmptyRecycleBin => {
                self.dialog = Some(Dialog::Confirm {
                    title: crate::i18n::t("Кошик").into(),
                    text: crate::i18n::t("Очистити Кошик на всіх дисках?\nЦе не можна відмінити.").into(),
                    danger: true,
                    then: ConfirmThen::EmptyBin,
                });
            }
            Action::Delete(false) if matches!(self.tab(p).loc, Loc::Collection(_)) => {
                self.apply(Action::RemoveFromCollection, ctx);
            }
            Action::Delete(perm) => {
                let paths = self.sel();
                self.delete_paths(paths, perm);
            }
            Action::StartRename => {
                let sel = self.sel();
                if self.in_archive(&sel) {
                    return None;
                }
                if sel.len() > 1 {
                    self.dialog = Some(Dialog::BatchRename(Box::new(BatchRename::new(sel, self.rename_last.clone(), self.rename_presets.clone()))));
                } else if let Some(path) = sel.into_iter().next() {
                    let text = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let t = self.tab_mut(p);
                    if t.fmt.view == ViewMode::Details && t.loc != Loc::ThisPc {
                        t.rename = Some(InlineRename { path, text, first: true });
                        t.scroll_to_cursor = true;
                    } else {
                        self.dialog = Some(Dialog::Rename { path, text, first: true });
                    }
                }
            }
            Action::StartNewFolder if matches!(self.tab(p).loc, Loc::Ftp(..)) => {
                if let Loc::Ftp(b, path) = &self.tab(p).loc {
                    let dir = PathBuf::from(format!("{b}{path}"));
                    self.dialog = Some(Dialog::NewFolder { dir, text: crate::i18n::t("Нова тека").into(), first: true });
                }
            }
            Action::StartNewFile => {
                if let Loc::Ftp(b, path) = &self.tab(p).loc {
                    let dir = PathBuf::from(format!("{b}{path}"));
                    let stem = crate::i18n::t("Новий текстовий документ");
                    let mut text = format!("{stem}.txt");
                    let mut n = 2;
                    while self.has_name(&text) {
                        text = format!("{stem} ({n}).txt");
                        n += 1;
                    }
                    self.dialog = Some(Dialog::NewFile { dir, text, first: true });
                }
            }
            Action::StartNewFolder => {
                if let Some(dir) = self.cur_dir(p) {
                    let free = win::free_name(|n| dir.join(if n == 1 { crate::i18n::t("Нова тека").to_string() } else { crate::tr!("Нова тека ({n})", n) }));
                    let Some(text) = free.and_then(|f| Some(f.file_name()?.to_string_lossy().into_owned())) else {
                        self.status(crate::tr!("«{}» не відповідає", dir.display()));
                        return None;
                    };
                    self.dialog = Some(Dialog::NewFolder { dir, text, first: true });
                }
            }
            Action::Properties => {
                let t = self.tab(p);
                let target = match &t.loc {
                    Loc::ThisPc => t.cursor.clone(),
                    Loc::Dir(d) => t.selection().into_iter().next().or_else(|| Some(d.clone())),
                    Loc::Search(..) | Loc::Collection(_) => t.selection().into_iter().next(),
                    Loc::Archive(z, _) => Some(z.clone()),
                    Loc::Ftp(..) | Loc::Network(_) => None,
                    Loc::Recycle => t.selection().into_iter().next(),
                };
                match target {
                    // network drives — the standard Windows window (our own would query an unavailable drive)
                    Some(path) if path.parent().is_none() && win::is_net_path(&path) => win::properties(&path),
                    Some(path) => self.props = Some(crate::propwin::PropWin::new(path, ctx)),
                    None => {}
                }
            }
            Action::CopyPath => {
                let mut v = self.sel();
                if v.is_empty() {
                    v.extend(self.cur_dir(p));
                }
                let s = v.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\r\n");
                if !s.is_empty() {
                    ctx.copy_text(s);
                    self.status(crate::i18n::t("Шлях скопійовано"));
                }
            }
            Action::SelectAll => {
                let all: HashSet<PathBuf> = self.items(p).into_iter().map(|x| x.0).collect();
                self.tab_mut(p).selected = all;
            }
            Action::InvertSelection => {
                let items = self.items(p);
                let tab = self.tab_mut(p);
                tab.selected = items.into_iter().map(|x| x.0).filter(|x| !tab.selected.contains(x)).collect();
            }
            Action::ClearSelection => {
                let tab = self.tab_mut(p);
                if tab.selected.is_empty() && !tab.filter.is_empty() {
                    tab.filter.clear();
                    tab.refilter();
                }
                tab.selected.clear();
            }
            Action::SelectFilter(i, add) => {
                let Some(f) = self.filters.get(i) else { return None };
                let name = f.name.clone();
                match f.root.compile() {
                    Ok(c) => {
                        let t = self.tab_mut(p);
                        let virt = t.loc.is_virtual() && !matches!(t.loc, Loc::Search(..) | Loc::Collection(_));
                        let hits: Vec<PathBuf> = t.view.iter().map(|&k| &t.entries[k]).filter(|e| c.matches(&crate::filters::Item::from_entry(e, virt))).map(|e| e.path.clone()).collect();
                        let n = hits.len();
                        for h in hits {
                            if add {
                                t.selected.insert(h);
                            } else {
                                t.selected.remove(&h);
                            }
                        }
                        self.status(crate::tr!("{} за фільтром «{name}»: {}", if add { crate::i18n::t("Виділено") } else { crate::i18n::t("Знято") }, name, plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                    }
                    Err(e) => self.status(e),
                }
            }
            Action::RenamePath(path) => {
                let text = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if !text.is_empty() {
                    self.dialog = Some(Dialog::Rename { path, text, first: true });
                }
            }
            Action::CompareSelect(mode) => {
                if !self.dual {
                    self.status(crate::i18n::t("Порівняння потребує двох панелей (F6)"));
                    return None;
                }
                let sel: Vec<Vec<PathBuf>> = (0..2)
                    .map(|k| {
                        let (a, b) = (self.tab(k), self.tab(1 - k));
                        let va: Vec<&crate::model::Entry> = a.view.iter().map(|&i| &a.entries[i]).filter(|e| e.depth == 0).collect();
                        let vb: Vec<&crate::model::Entry> = b.view.iter().map(|&i| &b.entries[i]).filter(|e| e.depth == 0).collect();
                        crate::pane::compare_select(&va, &vb, mode)
                    })
                    .collect();
                let (l, r) = (sel[0].len(), sel[1].len());
                for (k, v) in sel.into_iter().enumerate() {
                    self.tab_mut(k).selected = v.into_iter().collect();
                }
                let what = match mode {
                    crate::pane::CmpSel::Unique => crate::i18n::t("файли, яких немає в іншій панелі"),
                    crate::pane::CmpSel::Different => crate::i18n::t("файли, що відрізняються"),
                    crate::pane::CmpSel::Newer => crate::i18n::t("новіші файли"),
                    crate::pane::CmpSel::Same => crate::i18n::t("однакові файли"),
                };
                self.status(crate::tr!("Виділено {what}: ліворуч {l}, праворуч {r}", what, l, r));
            }
            Action::SelectEmptyDirs => {
                if self.cur_dir(p).is_some_and(|d| !crate::ftp::is_ftp_path(&d) && !self.answers(&d)) {
                    return None;
                }
                let t = self.tab_mut(p);
                let virt = t.loc.is_virtual() && !matches!(t.loc, Loc::Search(..) | Loc::Collection(_));
                if virt {
                    return None;
                }
                let empty: Vec<PathBuf> = t
                    .view
                    .iter()
                    .map(|&i| &t.entries[i])
                    .filter(|e| e.is_dir && std::fs::read_dir(&e.path).is_ok_and(|mut r| r.next().is_none()))
                    .map(|e| e.path.clone())
                    .collect();
                let n = empty.len();
                t.selected = empty.into_iter().collect();
                self.status(crate::tr!("Порожніх тек: {n}", n));
            }
            Action::TogglePower => {
                self.nav.power_select = !self.nav.power_select;
                self.save_config();
                self.status(if self.nav.power_select { crate::i18n::t("Режим Power: клік і стрілки не скидають виділення (пробіл / Insert — виділити)") } else { crate::i18n::t("Режим Power вимкнено") });
            }
            Action::RenameTo(path, text) => {
                // a name that cannot be taken goes back into the field, not away
                if !self.rename_asked(path.clone(), text.clone()) && self.props.is_none() {
                    let t = self.tab_mut(p);
                    if t.fmt.view == ViewMode::Details && t.entries.iter().any(|e| e.path == path) {
                        t.rename = Some(InlineRename { path, text, first: true });
                    }
                }
            }
            Action::StartBatchRename => {
                let sel = self.sel();
                if self.in_archive(&sel) {
                    return None;
                }
                if sel.is_empty() {
                    self.status(crate::i18n::t("Виберіть файли для перейменування"));
                } else {
                    self.dialog = Some(Dialog::BatchRename(Box::new(BatchRename::new(sel, self.rename_last.clone(), self.rename_presets.clone()))));
                }
            }
            // the question of a copy that is not finished is open, or the copy runs: “Undo” took back the one before it
            Action::UndoRename if self.renaming.is_some() || crate::copier::current().is_some() => self.status(crate::i18n::t("Спершу закінчіть або скасуйте те, що зараз триває")),
            Action::UndoRename => match self.jobs.last_undoable() {
                Some(i) => self.undo_entry(i, false),
                None => self.status(crate::i18n::t("Немає операції, яку можна скасувати")),
            },
            Action::StartSelectPattern(deselect) => {
                if self.tab(p).loc != Loc::ThisPc {
                    self.dialog = Some(Dialog::SelectPattern { text: String::new(), deselect, first: true });
                }
            }
            Action::SelectSameType => {
                let ext = self.tab(p).cursor_entry().map(|e| e.ext.clone()).unwrap_or_default();
                if !ext.is_empty() {
                    self.select_pattern(&format!("*.{ext}"), false);
                }
            }
            Action::SetLabel(l) => {
                let sel = self.sel();
                if self.nav.label_ads {
                    let (slow, quick): (Vec<PathBuf>, Vec<PathBuf>) = sel.iter().cloned().partition(|f| win::is_slow_path(f));
                    crate::tools::write_labels(&quick, l);
                    crate::tools::write_labels_later(slow, l);
                }
                for f in &sel {
                    let k = crate::tools::label_key(f);
                    if l == 0 {
                        self.labels.remove(&k);
                    } else {
                        self.labels.insert(k, l);
                    }
                }
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        for e in t.entries.iter_mut().filter(|e| sel.contains(&e.path)) {
                            e.label = l;
                        }
                        if t.fmt.sort == SortKey::Label || t.fmt.group == GroupKey::Label {
                            t.resort();
                        }
                    }
                }
                self.save_config();
            }
            Action::SetStatus(st) => {
                let sel = self.sel();
                for f in &sel {
                    let k = crate::tools::label_key(f);
                    if st == 0 {
                        self.status_marks.remove(&k);
                    } else {
                        self.status_marks.insert(k, st);
                    }
                }
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        for e in t.entries.iter_mut().filter(|e| sel.contains(&e.path)) {
                            e.status = st;
                        }
                        if t.fmt.sort == SortKey::Status || t.fmt.group == GroupKey::Col(SortKey::Status) {
                            t.resort();
                        }
                    }
                }
                self.save_config();
                // the icon stands in a column of its own, and that one is usually not shown
                if st != 0 && !self.tab(p).fmt.cols.contains(&SortKey::Status) {
                    self.status(crate::i18n::t("Значок стану поставлено. Його видно у стовпці «Стан»: правий клік по заголовку → Стовпці → Загальні"));
                }
            }
            Action::OpenAttrs => {
                let sel = self.sel();
                if sel.is_empty() {
                    self.status(crate::i18n::t("Виберіть файли або теки"));
                } else {
                    self.dialog = Some(Dialog::Attrs(Box::new(AttrDlg::new(sel))));
                }
            }
            Action::DropMenu { paths, dest } => {
                use crate::ctxmenu::item;
                // archive entries and server files do not exist on disk: they can only be copied
                let real = paths.iter().all(|f| win::there(f) && !crate::virtdrop::is_ours(f)) && win::stands(&dest) == Some(win::Kind::Dir);
                let same = paths.iter().all(|f| f.parent() == Some(dest.as_path()));
                let mut items = vec![item(k!("Копіювати сюди"), "", Action::Transfer { paths: paths.clone(), dest: dest.clone(), mv: false })];
                if real && !same {
                    items.push(item(k!("Перемістити сюди"), "", Action::Transfer { paths: paths.clone(), dest: dest.clone(), mv: true }));
                }
                if real {
                    items.push(item(k!("Створити ярлики тут"), "", Action::ShortcutsIn { paths: paths.clone(), dest: dest.clone() }));
                }
                match crate::shellmenu::drop_menu(&paths, real.then_some(dest.as_path()), items) {
                    Ok(crate::shellmenu::Picked::Teka(a)) => self.apply(a, ctx),
                    Ok(crate::shellmenu::Picked::Invoked) => self.reload_all(),
                    Ok(_) => {}
                    Err(e) => self.status(e),
                }
            }
            Action::ShortcutsIn { paths, dest } => {
                let title = crate::tr!("Посилання ({}) у «{}»", plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів")), dest.display());
                self.jobs.submit(title, move || crate::tools::make_links(LinkKind::Shortcut, paths, dest));
            }
            Action::MakeLink(kind) => {
                let sel = self.sel();
                match (sel.is_empty(), self.target_dir()) {
                    (false, Some(dest)) => {
                        let title = crate::tr!("Посилання ({}) у «{}»", plural(sel.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів")), dest.display());
                        self.jobs.submit(title, move || crate::tools::make_links(kind, sel, dest));
                    }
                    _ => self.status(crate::i18n::t("Виберіть, на що створити посилання")),
                }
            }
            Action::StartErase => {
                let sel = self.sel();
                if sel.is_empty() {
                    self.status(crate::i18n::t("Виберіть файли або теки"));
                } else if !sel.iter().all(|f| win::there(f)) || self.tab(p).loc == Loc::Recycle {
                    self.status(crate::i18n::t("Стерти можна лише те, що лежить на диску: не в архіві, не на сервері й не в Кошику"));
                } else if let Some(f) = sel.iter().find(|f| crate::erase::closed(f)) {
                    self.status(crate::tr!("«{}»: {}", f.display(), crate::i18n::t("це місце належить Windows або програмам")));
                } else {
                    self.dialog = Some(Dialog::Erase(Box::new(crate::erase::EraseDlg::files(sel, ctx))));
                }
            }
            Action::StartWipe(root) => {
                if win::can_wipe(&root) {
                    self.dialog = Some(Dialog::Erase(Box::new(crate::erase::EraseDlg::drive(root))));
                } else {
                    self.status(crate::i18n::t("Стерти вільне місце можна лише на диску цього комп'ютера"));
                }
            }
            Action::StartSplit => {
                let file = self.tab(p).cursor_entry().filter(|e| !e.is_dir).map(|e| e.path.clone());
                match (file, self.target_dir()) {
                    (Some(f), Some(d)) => self.dialog = Some(Dialog::Split(Box::new(SplitDlg::new(f, d)))),
                    _ => self.status(crate::i18n::t("Виберіть файл для розбиття")),
                }
            }
            Action::JoinParts => {
                let any = self.tab(p).cursor_entry().map(|e| e.path.clone());
                if any.as_ref().is_some_and(|f| !crate::ftp::is_ftp_path(f) && !self.answers(f)) {
                    return None;
                }
                match (any.as_deref().and_then(crate::tools::join_parts), self.target_dir()) {
                    (Some((parts, name)), Some(d)) => {
                        let out = d.join(&name);
                        match crate::tools::join_doubt(&parts).filter(|_| !win::there(&out)) {
                            Some(why) => {
                                let text = format!("{why}\n{}", crate::i18n::t("Об'єднати все одно?"));
                                self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Об'єднати частини").into(), text, danger: false, then: ConfirmThen::Join(parts, out) });
                            }
                            None => self.join(parts, out),
                        }
                    }
                    (None, _) if any.as_deref().is_some_and(crate::tools::is_part) => {
                        let n = any.as_deref().and_then(crate::tools::missing_part).unwrap_or_default();
                        self.status(crate::tr!("Бракує частини «{}»", n));
                    }
                    _ => self.status(crate::i18n::t("Виберіть частину файлу (.001, .002, …)")),
                }
            }
            Action::SelectType(ty) => {
                let tab = self.tab_mut(p);
                let hits: Vec<PathBuf> = tab.view_paths().filter(|e| e.type_name == ty).map(|e| e.path.clone()).collect();
                tab.selected = hits.into_iter().collect();
            }
            Action::ContextMenu(i, target) => {
                use crate::ctxmenu::{self as cm, MenuTarget};
                use crate::shellmenu::Picked;
                self.active = i;
                let extended = win::key_down(0x10) && !std::mem::take(&mut self.menu_from_key);
                let colls = self.coll_names();
                let sel = self.sel();
                let tab = self.tab(i);
                let (files, bg, items) = match &target {
                    MenuTarget::Selection if sel.is_empty() => return None,
                    // the Recycle Bin and Network — only Teka's items (the Windows menu for $R files or computers is
                    // of no use here)
                    MenuTarget::Selection if matches!(tab.loc, Loc::Recycle | Loc::Network(_)) => (Vec::new(), None, cm::selection_items(i, tab, &colls, self.nav.menu_full)),
                    MenuTarget::Selection => (sel, None, cm::selection_items(i, tab, &colls, self.nav.menu_full)),
                    MenuTarget::Background(d) => (Vec::new(), Some(d.clone()), cm::background_items(i, tab, Some(d))),
                    MenuTarget::VirtualBg => (Vec::new(), None, cm::background_items(i, tab, None)),
                    MenuTarget::Drive(r) => (vec![r.clone()], None, cm::drive_items(i, r, self.nav.menu_full)),
                    MenuTarget::Place(l) => (Vec::new(), None, cm::place_items(i, l)),
                    MenuTarget::Crumb(l) => (cm::crumb_file(l).into_iter().collect(), None, cm::crumb_items(i, l)),
                    MenuTarget::Tree(p, fav) => (vec![p.clone()], None, cm::tree_items(i, p, *fav, self.nav.menu_full)),
                };
                // custom buttons marked “Right click” (0.34); in the tree and drive menus — with the path of the
                // node (0.35); Network and the Recycle Bin have no path in the tree — do not show them there
                let place = matches!(target, MenuTarget::Place(_));
                let customs: Vec<(usize, String)> = self.custom.iter().enumerate().filter(|(_, c)| c.in_ctx && !place).map(|(i, c)| (i, c.label.clone())).collect();
                let on = match &target {
                    MenuTarget::Drive(r) | MenuTarget::Tree(r, _) => Some(r.as_path()),
                    _ => None,
                };
                let crumb = match &target {
                    MenuTarget::Crumb(l) => cm::crumb_file(l),
                    _ => None,
                };
                let on = on.or(crumb.as_deref());
                let items = cm::with_custom(items, &customs, on);
                let items = cm::customize(items, target.kind(), &self.nav.ctx_hidden, &self.nav.ctx_order);
                let on_selection = matches!(target, MenuTarget::Selection);
                // “New ▸” in the menu of files too: a full folder has no empty place to click
                let new_in = self.cur_dir(i).filter(|_| on_selection);
                // a folder of the tree or of the path bar, but not a drive: until 0.54 Windows itself deleted and renamed the
                // folders of the tree, without the question and past the log
                let folder = crumb.clone().or_else(|| match &target {
                    MenuTarget::Tree(p, _) => Some(p.clone()),
                    _ => None,
                });
                let folder = folder.filter(|p| p.parent().is_some());
                let intercept = matches!(target, MenuTarget::Selection | MenuTarget::Background(_)) || folder.is_some();
                match crate::shellmenu::show(&files, bg.as_deref(), new_in.as_deref(), extended, intercept, items) {
                    Ok(Picked::Created(path)) => self.made_by_menu(path),
                    Ok(Picked::Teka(a)) => self.apply(a, ctx),
                    // “Delete”/“Rename” from the Windows menu go through Teka (log, renaming in the list)
                    Ok(Picked::Delete) if on_selection => self.apply(Action::Delete(extended), ctx),
                    Ok(Picked::Delete) if !matches!(target, MenuTarget::Drive(_)) => {
                        self.delete_paths(files, extended)
                    }
                    Ok(Picked::Rename) if folder.is_some() => self.apply(Action::RenamePath(folder.unwrap()), ctx),
                    Ok(Picked::Rename) if on_selection => self.apply(Action::StartRename, ctx),
                    Ok(Picked::Properties(path)) => self.props = Some(crate::propwin::PropWin::new(path, ctx)),
                    Ok(Picked::Invoked) => self.reload_all(),
                    Ok(_) => {}
                    Err(e) => self.status(e),
                }
            }
            Action::ExtractAll(to_other) => {
                // an archive: open in the tab or a selected .zip
                let zip = match &self.tab(p).loc {
                    Loc::Archive(z, _) => Some(z.clone()),
                    _ => self.tab(p).cursor_entry().filter(|e| crate::archive::is_archive(&e.path)).map(|e| e.path.clone()),
                };
                let Some(zip) = zip else {
                    self.status(crate::i18n::t("Виберіть архів"));
                    return None;
                };
                let dest = if to_other {
                    match self.cur_dir(1 - p).filter(|_| self.dual) {
                        Some(d) => d,
                        None => {
                            self.status(crate::i18n::t("В іншій панелі відкрийте теку призначення"));
                            return None;
                        }
                    }
                } else {
                    let stem = zip.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| crate::i18n::t("архів").into());
                    // without an answer nothing is unpacked: the folder may be there, and its files would be replaced unasked
                    let Some(d) = win::free_name(|n| zip.with_file_name(if n == 1 { stem.clone() } else { format!("{stem} ({n})") })) else {
                        self.status(crate::tr!("«{}» не відповідає", zip.display()));
                        return None;
                    };
                    d
                };
                if to_other {
                    // the names are read in the background: 7-Zip or a slow drive would stop the window
                    let (tx, rx) = std::sync::mpsc::channel();
                    let (z, to) = (zip.clone(), dest.clone());
                    std::thread::spawn(move || {
                        let names = crate::archive::items(&z).ok().map(|v| {
                            let mut tops: Vec<PathBuf> = v.iter().filter_map(|it| it.0.split('/').next()).map(|n| PathBuf::from(crate::archive::for_windows(n))).collect();
                            tops.sort();
                            tops.dedup();
                            there_already(&tops, &to)
                        });
                        let _ = tx.send(names);
                        crate::win::wake();
                    });
                    self.extract_wait = Some((rx, zip, dest));
                    return None;
                }
                self.extract_all(zip, dest, to_other);
            }
            Action::StartZip => {
                let files = self.sel();
                let Some(dir) = self.cur_dir(p) else {
                    self.status(crate::i18n::t("Стискати можна файли зі звичайної теки"));
                    return None;
                };
                if files.is_empty() {
                    self.status(crate::i18n::t("Виберіть, що стиснути"));
                    return None;
                }
                let stem = if files.len() == 1 {
                    files[0].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                } else {
                    dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| crate::i18n::t("архів").into())
                };
                let free = win::free_name(|n| dir.join(if n == 1 { format!("{stem}.zip") } else { format!("{stem} ({n}).zip") }));
                let Some(text) = free.and_then(|f| Some(f.file_name()?.to_string_lossy().into_owned())) else {
                    self.status(crate::tr!("«{}» не відповідає", dir.display()));
                    return None;
                };
                self.dialog = Some(Dialog::ZipName { text, first: true, files, dir });
            }
            Action::CopyNames => {
                let names: Vec<String> =
                    self.sel().iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
                if !names.is_empty() {
                    ctx.copy_text(names.join("\r\n"));
                    self.status(crate::tr!("Скопійовано назв: {}", names.len()));
                }
            }
            Action::StartSelectAdvanced => self.dialog = Some(Dialog::SelectAdvanced(Box::default())),
            Action::StartCopyFilter(mv) => {
                if self.in_archive(&self.sel()) {
                    return None;
                }
                let sel = self.sel();
                let Some(sel) = self.on_drive(sel) else { return None };
                let dest = if self.dual { self.cur_dir(1 - p) } else { None };
                match dest {
                    _ if sel.is_empty() => self.status(crate::i18n::t("Виберіть файли або теки (на диску)")),
                    None => self.status(crate::i18n::t("Відкрийте теку призначення в іншій панелі")),
                    Some(d) => self.dialog = Some(Dialog::CopyFilter(sel, d, Box::new(crate::copyfilter::CopyFilter::new(mv)))),
                }
            }
            other => return Some(other),
        }
        None
    }
}
