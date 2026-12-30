//! Navigation and tab actions: moving, opening, history, tabs and tab groups, favorites, linked panes. A handler for
//! `App::apply` (0.32): returns the action back if it is not about this topic.

use super::*;

impl App {
    pub(super) fn act_nav(&mut self, a: Action, ctx: &egui::Context) -> Option<Action> {
        let p = self.active;
        let _ = (p, &ctx);
        match a {
            Action::Activate(i) => self.active = i,
            Action::Navigate(i, loc) => {
                if i != self.active && !self.dual {
                    self.dual = true;
                }
                self.active = i;
                self.tab_mut(i).navigate(loc);
            }
            Action::GoPath(i, s) if crate::ftp::is_ftp(s.trim()) => match crate::ftp::parse(&s) {
                Some((site, path, pass)) => {
                    if let Some(pw) = pass {
                        crate::ftp::remember_password(&site.base, &pw, false);
                    }
                    self.active = i;
                    self.tab_mut(i).navigate(Loc::Ftp(site.base, path));
                }
                None => self.status(crate::i18n::t("Невірна адреса: ftp://, sftp://, dav:// або davs://користувач@сервер/тека")),
            },
            Action::GoPath(i, s) => {
                let s = s.trim().trim_matches('"');
                let s = match crate::pane::resolve_alias(s, &self.nav.aliases, &crate::pane::builtin_aliases()) {
                    Some(p) => p.to_string_lossy().into_owned(),
                    None if s.starts_with('/') && !s.starts_with("//") => {
                        self.status(crate::tr!("Невідомий псевдонім «{s}» (свої — Налаштування → Додатково → Псевдоніми тек)", s));
                        return None;
                    }
                    None => win::expand_env(s),
                };
                if s.is_empty() || s.to_lowercase() == "цей пк" || s.to_lowercase() == crate::i18n::t("цей пк").to_lowercase() {
                    self.tab_mut(i).navigate(Loc::ThisPc);
                } else {
                    let mut path = PathBuf::from(&s);
                    if s.len() == 2 && s.ends_with(':') {
                        path = PathBuf::from(format!("{s}\\"));
                    }
                    let q = path.clone();
                    // a name with an extension on a server: a file or a folder is known only there
                    let kind = match win::is_dir_quick(&path) {
                        Some(true) => Some(win::Kind::Dir),
                        None if path.extension().is_none() => Some(win::Kind::Dir),
                        _ => win::quick_in(&path, win::ANSWER_WAIT, move || win::kind_of(&q)).flatten(),
                    };
                    if kind.is_none() {
                        self.status(crate::tr!("«{}» не відповідає", s));
                    } else if kind == Some(win::Kind::Dir) {
                        self.tab_mut(i).navigate(Loc::Dir(path));
                    } else if kind == Some(win::Kind::File) && self.image_viewer && crate::imaging::is_photo(&path) {
                        // a photo given by its path — in the built-in viewer (with the photos of the same folder)
                        if let Some(dir) = path.parent() {
                            self.tab_mut(i).navigate(Loc::Dir(dir.to_path_buf()));
                            self.ensure_loaded();
                            let t = self.tab_mut(i);
                            t.cursor = Some(path.clone());
                            t.selected = [path.clone()].into();
                            t.scroll_to_cursor = true;
                        }
                        self.apply(Action::ViewImage(i, path), ctx);
                    } else if kind == Some(win::Kind::File) && crate::archive::is_archive(&path) {
                        self.tab_mut(i).navigate(Loc::Archive(path, String::new()));
                    } else if let Some((arc, inner)) = crate::archive::virtual_parts(&path) {
                        // a path inside an archive: “…\archive.zip\folder”
                        self.tab_mut(i).navigate(Loc::Archive(arc, inner));
                    } else if kind == Some(win::Kind::File) {
                        win::open_bg(move || Ok(path));
                    } else {
                        self.status(crate::tr!("Шлях не знайдено: {s}", s));
                    }
                }
            }
            Action::NewTab(i, loc) => {
                let pane = &mut self.panes[i];
                pane.tabs.push(Tab::new(loc, self.formats.default.clone()));
                pane.active = pane.tabs.len() - 1;
                self.active = i;
            }
            Action::SelectTab(i, t) => {
                self.panes[i].active = t.min(self.panes[i].tabs.len() - 1);
                self.active = i;
            }
            Action::CloseTab(i, t) => {
                let pane = &mut self.panes[i];
                if pane.tabs.len() > 1 && t < pane.tabs.len() {
                    let closed = pane.tabs.remove(t);
                    self.closed_tabs.push((i, closed.loc));
                    if self.closed_tabs.len() > 20 {
                        self.closed_tabs.remove(0);
                    }
                    if pane.active > t || pane.active >= pane.tabs.len() {
                        pane.active = pane.active.saturating_sub(1);
                    }
                }
            }
            Action::CloseOthers(i, t) => {
                let pane = &mut self.panes[i];
                if t < pane.tabs.len() {
                    let keep = pane.tabs.swap_remove(t);
                    pane.tabs = vec![keep];
                    pane.active = 0;
                }
            }
            Action::Back(i) => {
                self.active = i;
                self.tab_mut(i).go_back();
            }
            Action::Fwd(i) => {
                self.active = i;
                self.tab_mut(i).go_fwd();
            }
            Action::Up(i) => {
                self.active = i;
                self.tab_mut(i).go_up();
            }
            Action::NetMap(share) => self.dialog = Some(Dialog::NetMap(Box::new(crate::netmap::MapDlg::new(share.as_deref())))),
            Action::NetUnmap(None) => self.dialog = Some(Dialog::NetUnmap(Box::new(crate::netmap::UnmapDlg::new()))),
            Action::NetUnmap(Some(root)) => {
                std::thread::spawn(move || {
                    if let Err(e) = win::unmap_drive(&root, false) {
                        win::push_open_error(crate::model::io_err(&e));
                    }
                });
            }
            Action::NetLogin(i) => {
                if let Loc::Dir(d) = self.tab(i).loc.clone() {
                    let owner = win::active_window();
                    std::thread::spawn(move || {
                        win::com_init();
                        match win::net_login(&d, owner) {
                            Ok(()) => win::net_changed(), // folders that could not be read will be read again
                            Err(e) if e.raw_os_error() == Some(1223) => {} // the user changed their mind
                            Err(e) => win::push_open_error(crate::model::io_err(&e)),
                        }
                    });
                }
            }
            Action::Refresh(i) => {
                if let Loc::Search(_, id) = &self.tab(i).loc {
                    // the search will start again in poll_searches
                    let id = *id;
                    self.searches.remove(&id);
                    return None;
                }
                if let Some(d) = self.cur_dir(i) {
                    self.sizes.clear_under(&d);
                }
                self.tab_mut(i).loaded = false;
                self.tree.clear();
                self.icons.clear_per_file();
            }
            Action::Open(i, path, is_dir) if matches!(self.tab(i).loc, Loc::Archive(..)) => {
                let Loc::Archive(z, _) = self.tab(i).loc.clone() else { return None };
                let inner = crate::archive::inner_of(&z, &path);
                if !is_dir && self.waits_for_key(&z, std::slice::from_ref(&inner), AfterKey::Open(self.cur_win(), i, z.clone(), path.clone())) {
                    return None;
                }
                if !is_dir && crate::imaging::is_photo(&path) {
                    self.apply(Action::ViewImage(i, path), ctx);
                    return None;
                }
                if is_dir {
                    self.tab_mut(i).navigate(Loc::Archive(z, inner));
                } else if crate::docview::open_in_teka(&self.nav, &path) {
                    // text, PDF, Office — view without extracting anything (0.46)
                    self.apply(Action::ViewImage(i, path), ctx);
                } else {
                    // in the queue, not silently: extracting a big file takes long, and it is visible that work goes
                    // on
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.jobs.submit_net(crate::tr!("Відкриття «{name}»", name), move || {
                        win::com_init();
                        let p = crate::archive::extract_temp(&z, &inner)?;
                        crate::archive::for_reading(&p);
                        win::open(&p).map(|_| None)
                    });
                }
            }
            Action::Open(i, path, is_dir) if matches!(self.tab(i).loc, Loc::Ftp(..)) => {
                if is_dir {
                    if let Some((site, dir)) = crate::ftp::split(&path) {
                        self.tab_mut(i).navigate(Loc::Ftp(site.base, dir));
                    }
                } else {
                    // download into a temporary folder and open
                    let tmp = std::env::temp_dir().join("teka-ftp").join(format!("{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
                    let name = path.to_string_lossy().rsplit('/').next().unwrap_or(crate::i18n::t("файл")).to_string();
                    self.jobs.submit_net(crate::tr!("Відкриття «{name}» з сервера", name), move || {
                        std::fs::create_dir_all(&tmp).map_err(|e| io_err(&e))?;
                        let local = tmp.join(crate::ftp::local_tops(&[&path.to_string_lossy()]).concat());
                        crate::ftp::download(&[(path, false)], &tmp)?;
                        crate::archive::for_reading(&local);
                        win::open(&local)?;
                        Ok(None)
                    });
                }
            }
            Action::Open(_, path, false) if crate::filetypes::for_open(&self.nav.file_types, &path).is_some() => {
                let t = crate::filetypes::for_open(&self.nav.file_types, &path).cloned().unwrap();
                if let Err(e) = crate::filetypes::open_with(&t, &path) {
                    self.status(e);
                }
            }
            // a document in the built-in viewer — by the groups and extension lists in the settings (0.44.8)
            Action::Open(i, path, false) if crate::docview::open_in_teka(&self.nav, &path) => {
                self.apply(Action::ViewImage(i, path), ctx);
            }
            Action::Open(i, path, false) if self.image_viewer && crate::imaging::is_photo(&path) && crate::docview::forced(&self.nav, &path).is_none() => {
                self.apply(Action::ViewImage(i, path), ctx);
            }
            Action::Open(i, path, false) if self.nav.archives_as_folders && crate::archive::is_archive(&path) && crate::docview::forced(&self.nav, &path).is_none() => {
                self.active = i;
                self.tab_mut(i).navigate(Loc::Archive(path, String::new()));
            }
            Action::Open(_, path, false) if !self.nav.archives_as_folders && !self.nav.archive_app.is_empty() && crate::archive::is_common(&path) && crate::docview::forced(&self.nav, &path).is_none() => {
                win::open_with_bg(PathBuf::from(&self.nav.archive_app), path);
            }
            Action::Open(_, path, false) if crate::network::is_device(&path) => crate::network::open_device(&path),
            Action::Open(i, path, is_dir) => {
                if is_dir {
                    self.active = i;
                    self.tab_mut(i).navigate(Loc::Dir(path));
                } else if win::is_net_path(&path) {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.jobs.submit_net(crate::tr!("Відкриття «{name}»", name), move || {
                        win::com_init();
                        win::open(&path).map(|_| None)
                    });
                } else {
                    win::open_bg(move || Ok(path));
                }
            }
            Action::AddFavorite(path) => {
                if !self.favorites.contains(&path) {
                    self.favorites.push(path);
                    self.save_config();
                }
            }
            Action::RemoveFavorite(path) => {
                self.favorites.retain(|x| *x != path);
                self.save_config();
            }
            Action::SwapPanes => {
                self.panes.swap(0, 1);
                self.active = 1 - self.active;
            }
            Action::EditPath(i) => {
                let t = self.tab_mut(i);
                t.path_edit = Some(match &t.loc {
                    Loc::ThisPc => crate::i18n::t("Цей ПК").into(),
                    Loc::Dir(d) => d.to_string_lossy().into_owned(),
                    Loc::Search(s, _) => s.root.to_string_lossy().into_owned(),
                    Loc::Collection(_) => String::new(),
                    Loc::Archive(z, _) => z.to_string_lossy().into_owned(),
                    Loc::Ftp(b, p) => format!("{b}{p}"),
                    Loc::Recycle => String::new(),
                    Loc::Network(s) => s.clone().unwrap_or_else(|| "\\\\".into()),
                });
                t.focus_path_edit = true;
            }
            Action::FocusFilter => self.focus_quick = true,
            Action::QuickFilter(text) => {
                let t = self.tab_mut(p);
                t.filter = text;
                t.refilter();
            }
            Action::ClosePane(i) => {
                if self.dual {
                    self.active = 1 - i;
                    self.dual = false;
                    self.linked = false;
                }
            }
            Action::OpenRecycleBin => {
                let a = self.active;
                self.tab_mut(a).navigate(Loc::Recycle);
            }
            Action::StartTabLabel(pane, idx) => {
                if let Some(t) = self.panes[pane].tabs.get(idx) {
                    let text = if t.label.is_empty() { t.loc.title() } else { t.label.clone() };
                    self.dialog = Some(Dialog::TabLabel { pane, idx, text, first: true });
                }
            }
            Action::SetTabColor(pane, idx, c) => {
                if let Some(t) = self.panes[pane].tabs.get_mut(idx) {
                    t.color = c;
                }
                self.save_config();
            }
            Action::TreeCollapseAll => {
                self.tree.collapse_all(ctx);
            }
            Action::TreeCollapseOthers => {
                let keep = self.panes[self.active].tab().loc.dir().map(Path::to_path_buf);
                self.tree.collapse_except(ctx, keep.as_deref());
            }
            Action::ToggleLink => {
                self.linked = !self.linked;
                if self.linked && !self.dual {
                    self.dual = true;
                }
                self.link_prev = [0, 1].map(|k| self.tab(k).loc.dir().map(Path::to_path_buf));
                self.status(if self.linked { crate::i18n::t("Панелі пов'язані: перехід у підтеку чи вгору повторюється в іншій панелі") } else { crate::i18n::t("Панелі розв'язано") });
            }
            Action::ToggleExpand(i, path) => self.tab_mut(i).toggle_expand(&path),
            Action::ToggleFlat(i) => {
                let loc = self.tab(i).loc.clone();
                match loc {
                    Loc::Dir(d) => {
                        let id = self.next_search;
                        self.next_search += 1;
                        let hidden = self.show_hidden;
                        let t = self.tab_mut(i);
                        t.navigate(Loc::Search(Box::new(SearchSpec::flat(d, hidden)), id));
                        t.fmt = search_format(t.fmt.clone());
                        t.fmt_pending = false;
                    }
                    Loc::Search(s, _) if s.flat => self.tab_mut(i).navigate(Loc::Dir(s.root.clone())),
                    _ => self.status(crate::i18n::t("Плоский вигляд — для звичайної теки")),
                }
            }
            Action::SaveTabGroup(pane) => {
                let base = match &self.panes[pane].tab().loc {
                    Loc::Dir(_) | Loc::ThisPc => self.panes[pane].tab().loc.title(),
                    _ => crate::i18n::t("Група вкладок").to_string(),
                };
                let mut text = base.clone();
                let mut n = 2;
                while self.tab_groups.iter().any(|g| g.name == text) {
                    text = format!("{base} {n}");
                    n += 1;
                }
                self.dialog = Some(Dialog::TabGroupName { pane, text, first: true });
            }
            Action::OpenTabGroup(pane, name, replace) => {
                if let Some(g) = self.tab_groups.iter().find(|g| g.name == name).cloned() {
                    let deff = self.formats.default.clone();
                    let new: Vec<Tab> = g
                        .tabs
                        .iter()
                        .enumerate()
                        .map(|(k, s)| {
                            let mut t = Tab::new(Loc::from_config(s), g.tab_fmts.get(k).cloned().unwrap_or_else(|| deff.clone()));
                            if let Some(m) = g.tab_meta.get(k) {
                                t.set_meta(m);
                            }
                            t
                        })
                        .collect();
                    if !new.is_empty() {
                        let p = &mut self.panes[pane];
                        if replace {
                            p.active = g.active.min(new.len() - 1);
                            p.tabs = new;
                        } else {
                            let at = p.tabs.len();
                            p.tabs.extend(new);
                            p.active = at + g.active.min(p.tabs.len() - at - 1);
                        }
                        if pane == 1 && !self.dual {
                            self.dual = true;
                        }
                        self.active = pane;
                        self.status(crate::tr!("Групу вкладок «{name}» відкрито", name));
                    }
                }
            }
            Action::DeleteTabGroup(name) => {
                self.tab_groups.retain(|g| g.name != name);
                self.save_config();
                self.status(crate::tr!("Групу вкладок «{name}» видалено", name));
            }
            Action::MoveTab { from: (fp, fi), to: (tp, ti) } => {
                if fi >= self.panes[fp].tabs.len() {
                    return None;
                }
                if fp == tp {
                    if ti == fi || ti == fi + 1 {
                        return None;
                    }
                    let pane = &mut self.panes[fp];
                    let t = pane.tabs.remove(fi);
                    let to = if ti > fi { ti - 1 } else { ti };
                    let s = t.stack;
                    let to = to.min(pane.tabs.len());
                    pane.tabs.insert(to, t);
                    // stays in the stack only if it was put next to another tab of the same stack
                    if s != 0 && ![to.wrapping_sub(1), to + 1].iter().any(|&k| pane.tabs.get(k).is_some_and(|x| x.stack == s)) {
                        pane.tabs[to].stack = 0;
                    }
                    pane.active = to.min(pane.tabs.len() - 1);
                    pane.normalize_stacks();
                } else {
                    if self.panes[fp].tabs.len() == 1 {
                        self.status(crate::i18n::t("Остання вкладка панелі — щоб перенести, спершу відкрийте ще одну"));
                        return None;
                    }
                    let src = &mut self.panes[fp];
                    let mut t = src.tabs.remove(fi);
                    // stack numbers are separate in each pane
                    t.stack = 0;
                    if src.active > fi || src.active >= src.tabs.len() {
                        src.active = src.active.saturating_sub(1);
                    }
                    let dst = &mut self.panes[tp];
                    let to = ti.min(dst.tabs.len());
                    dst.tabs.insert(to, t);
                    dst.active = to;
                    self.dual = true;
                }
                self.active = tp;
                self.save_config();
            }
            Action::MoveStack { from: (fp, fi), to: (tp, ti) } => {
                let Some(r) = self.panes.get(fp).and_then(|p| p.stack_range(fi)) else {
                    self.apply(Action::MoveTab { from: (fp, fi), to: (tp, ti) }, ctx);
                    return None;
                };
                if fp == tp && ti >= r.start && ti <= r.end {
                    return None;
                }
                if fp != tp && r.len() == self.panes[fp].tabs.len() {
                    self.status(crate::i18n::t("Остання вкладка панелі — щоб перенести, спершу відкрийте ще одну"));
                    return None;
                }
                let shown = self.panes[fp].tabs[fi].uid;
                let src_active = self.panes[fp].tab().uid;
                let mut moved: Vec<Tab> = self.panes[fp].tabs.drain(r.clone()).collect();
                if fp == tp {
                    let pane = &mut self.panes[fp];
                    let to = if ti > r.start { ti - r.len() } else { ti }.min(pane.tabs.len());
                    for (k, t) in moved.into_iter().enumerate() {
                        pane.tabs.insert(to + k, t);
                    }
                    pane.active = pane.tabs.iter().position(|t| t.uid == shown).unwrap_or(0);
                } else {
                    let src = &mut self.panes[fp];
                    src.active = src.tabs.iter().position(|t| t.uid == src_active).unwrap_or(r.start.min(src.tabs.len() - 1));
                    let dst = &mut self.panes[tp];
                    let id = dst.new_stack_id();
                    let to = ti.min(dst.tabs.len());
                    for (k, mut t) in moved.drain(..).enumerate() {
                        t.stack = id;
                        dst.tabs.insert(to + k, t);
                    }
                    dst.active = dst.tabs.iter().position(|t| t.uid == shown).unwrap_or(to);
                    self.dual = true;
                }
                self.active = tp;
                self.save_config();
            }
            Action::StackTab { from: (fp, fi), onto: (tp, ti) } => {
                if (fp == tp && fi == ti) || fi >= self.panes[fp].tabs.len() || ti >= self.panes[tp].tabs.len() {
                    return None;
                }
                if fp != tp && self.panes[fp].tabs.len() == 1 {
                    self.status(crate::i18n::t("Остання вкладка панелі — щоб перенести, спершу відкрийте ще одну"));
                    return None;
                }
                let target = self.panes[tp].tabs[ti].uid;
                let id = match self.panes[tp].tabs[ti].stack {
                    0 => self.panes[tp].new_stack_id(),
                    s => s,
                };
                self.panes[tp].tabs[ti].stack = id;
                let mut t = self.panes[fp].tabs.remove(fi);
                if fp != tp {
                    let src = &mut self.panes[fp];
                    if src.active > fi || src.active >= src.tabs.len() {
                        src.active = src.active.saturating_sub(1);
                    }
                    self.dual = true;
                }
                t.stack = id;
                let pane = &mut self.panes[tp];
                let at = pane.tabs.iter().position(|x| x.uid == target).unwrap_or(0);
                let end = pane.stack_range(at).map_or(at + 1, |r| r.end);
                pane.tabs.insert(end, t);
                pane.active = end;
                pane.normalize_stacks();
                self.active = tp;
                self.save_config();
            }
            Action::UnstackTab(i, t) => {
                let pane = &mut self.panes[i];
                if let Some(r) = pane.stack_range(t) {
                    let mut tab = pane.tabs.remove(t);
                    tab.stack = 0;
                    let to = r.end - 1;
                    pane.tabs.insert(to, tab);
                    pane.active = to;
                    pane.normalize_stacks();
                    self.save_config();
                }
            }
            Action::DissolveStack(i, t) => {
                let pane = &mut self.panes[i];
                if let Some(r) = pane.stack_range(t) {
                    for k in r {
                        pane.tabs[k].stack = 0;
                    }
                    self.save_config();
                }
            }
            Action::RestoreTab => match self.closed_tabs.pop() {
                Some((i, loc)) => self.apply(Action::NewTab(i, loc), ctx),
                None => self.status(crate::i18n::t("Немає закритих вкладок")),
            },
            Action::QuickSearch(text) => {
                // search what is open in the active pane; the result goes to the same pane
                let mut roots = self.search_roots(p);
                if roots.is_empty() {
                    self.status(crate::i18n::t("У цьому місці пошук за назвою недоступний — відкрийте теку або «Цей ПК»"));
                    return None;
                }
                let t = self.tab_mut(p);
                t.filter.clear();
                t.refilter();
                let mut spec = SearchSpec::flat(roots.remove(0), self.show_hidden);
                spec.more_roots = roots;
                spec.flat = false;
                spec.kind = crate::search::Kind::Any;
                spec.name = text;
                spec.everything = self.nav.use_everything && crate::everything::running();
                spec.own_index = crate::findex::enabled();
                self.quick_search.clear();
                self.apply(Action::StartSearch(spec), ctx);
            }
            Action::Home(i) => {
                let loc = home_loc(&self.nav);
                self.active = i;
                self.tab_mut(i).navigate(loc);
            }
            Action::ToggleLockTab(i, t) => {
                if let Some(tab) = self.panes[i].tabs.get_mut(t) {
                    tab.locked = !tab.locked;
                }
            }
            Action::CloseSide(i, t, left) => {
                let pane = &mut self.panes[i];
                if t < pane.tabs.len() {
                    let keep_from = if left { t } else { 0 };
                    let keep_to = if left { pane.tabs.len() } else { t + 1 };
                    for (k, tab) in pane.tabs.iter().enumerate() {
                        if k < keep_from || k >= keep_to {
                            self.closed_tabs.push((i, tab.loc.clone()));
                        }
                    }
                    pane.tabs = pane.tabs.drain(keep_from..keep_to).collect();
                    pane.active = if left { 0 } else { t };
                }
            }
            Action::NewTabDefault(i) => {
                let loc = match self.nav.new_tab {
                    1 => Loc::ThisPc,
                    2 => home_loc(&self.nav),
                    _ => self.tab(i).loc.clone(),
                };
                self.apply(Action::NewTab(i, loc), ctx);
            }
            Action::Reveal(i, path) if crate::archive::virtual_parts(&path).is_some() => {
                let (arc, inner) = crate::archive::virtual_parts(&path).unwrap();
                let parent = inner.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default();
                self.active = i;
                self.tab_mut(i).navigate(Loc::Archive(arc, parent));
                let t = self.tab_mut(i);
                t.selected = [path.clone()].into();
                t.cursor = Some(path);
                t.scroll_to_cursor = true;
            }
            Action::Reveal(i, path) => {
                if let Some(parent) = path.parent() {
                    let mut tab = Tab::new(Loc::Dir(parent.to_path_buf()), self.formats.default.clone());
                    tab.selected = [path.clone()].into();
                    tab.cursor = Some(path.clone());
                    tab.anchor = Some(path);
                    tab.scroll_to_cursor = true;
                    let pane = &mut self.panes[i];
                    pane.tabs.push(tab);
                    pane.active = pane.tabs.len() - 1;
                    self.active = i;
                }
            }
            other => return Some(other),
        }
        None
    }
}
