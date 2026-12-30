//! Tools and the system: search, synchronization, duplicates, collections, settings, custom buttons, FTP, terminal,
//! exit. A handler for `App::apply` (0.32): returns the action back if it is not about this topic.

use super::*;

impl App {
    pub(super) fn act_tools(&mut self, a: Action, ctx: &egui::Context) -> Option<Action> {
        let p = self.active;
        let _ = (p, &ctx);
        match a {
            Action::Terminal => {
                let dir = self.cur_dir(p).or_else(|| win::known_folder(&folders::PROFILE));
                if let Some(d) = dir {
                    win::open_terminal(&d);
                }
            }
            Action::ShowDialog(d) => self.dialog = Some(d),
            Action::Exit => {
                if !self.asks_before_quit() {
                    self.quit(ctx);
                }
            }
            // a printer that does not answer would hold the printing for ever
            Action::PrintList if self.prints() => self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Друк").into(), text: crate::i18n::t("Попередній друк ще триває. Скасувати його?").into(), danger: false, then: ConfirmThen::StopPrint }),
            Action::PrintList if self.printing.is_some() => self.status(crate::i18n::t("Вікно друку вже відкрите")),
            Action::PrintList => {
                let t = self.tab(p);
                // several selected — only those, otherwise the whole visible list
                let only = if t.selected.len() > 1 { t.selected.clone() } else { Default::default() };
                let table = crate::list::print_table(t, &self.sizes, &only);
                self.start_printing(crate::print::What::List(table), crate::print::owner(), false, ctx);
            }
            Action::OpenSyncTask(i) => {
                if let Some(t) = self.sync_tasks.get(i).cloned() {
                    if [&t.left, &t.right].iter().all(|d| win::look(d).is_none_or(|k| k == win::Kind::Dir)) {
                        self.sync = Some(SyncWin::from_task(&t, self.filters.clone(), ctx));
                    } else {
                        self.status(crate::tr!("Завдання «{}»: теку не знайдено", t.name));
                    }
                }
            }
            Action::DeleteSyncTask(i) => {
                if i < self.sync_tasks.len() {
                    self.sync_tasks.remove(i);
                    self.save_config();
                }
            }
            Action::OpenFilters => self.filter_win = Some(crate::filters::FilterWin::new(self.filters.clone())),
            Action::UserItem(id) => {
                if let Some(c) = id.strip_prefix("cmd:") {
                    if let Some(a) = self.command(c) {
                        self.apply(a, ctx);
                    }
                } else if let Some(k) = id.strip_prefix("m:") {
                    // an item of a built-in menu: the next build of the menu will give the action
                    menubar::request_item(k, ctx.viewport_id());
                    ctx.request_repaint();
                } else if let Some(l) = id.strip_prefix("c:") {
                    if let Some(i) = self.custom.iter().position(|c| c.label == l) {
                        self.apply(Action::RunCustom(i), ctx);
                    } else {
                        self.status(crate::tr!("Власної кнопки «{l}» більше немає", l));
                    }
                }
            }
            Action::OpenSearch => {
                self.find_open = !(self.find_open && self.find.tab == 0);
                self.find.tab = 0;
                self.find.focus = self.find_open;
                if self.find_open {
                    // every time the panel is opened, “Search in” follows the active pane again
                    self.find.relink();
                }
            }
            Action::StartSearch(spec) => {
                let id = self.next_search;
                self.next_search += 1;
                let fmt = search_format(self.formats.default.clone());
                let mut tab = Tab::new(Loc::Search(Box::new(spec), id), fmt);
                tab.fmt_pending = false;
                // going to a folder from here: the format of that tab, not the columns of a search
                tab.sticky = self.tab(p).sticky.clone();
                let pane = &mut self.panes[p];
                pane.tabs.push(tab);
                pane.active = pane.tabs.len() - 1;
            }
            Action::StopSearch(id) => {
                if let Some(j) = self.searches.get(&id) {
                    j.cancel();
                }
            }
            Action::OpenSync => {
                let (l, r) = (self.cur_dir(p), self.cur_dir(1 - p));
                // always the window: folders that do not suit are chosen in it. A line in the status bar was cut off, and it
                // looked as if nothing happened (#14)
                let r = r.filter(|_| self.dual).filter(|r| Some(r) != l.as_ref());
                self.sync = Some(SyncWin::new(l.unwrap_or_default(), r.unwrap_or_default(), self.show_hidden, self.filters.clone(), ctx));
            }
            Action::OpenDupes => {
                let root = match &self.tab(p).loc {
                    Loc::Dir(d) => d.clone(),
                    Loc::Search(s, _) => s.root.clone(),
                    Loc::Archive(z, _) => z.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("C:\\")),
                    Loc::ThisPc | Loc::Collection(_) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => self.tab(p).cursor.clone().filter(|c| !crate::ftp::is_ftp_path(c)).unwrap_or_else(|| PathBuf::from("C:\\")),
                };
                self.dupes = Some(DupWin::new(root, self.show_hidden));
            }
            Action::AddToCollection(name) => {
                let sel = self.sel();
                if let Some(c) = self.collections.iter_mut().find(|c| c.name == name) {
                    let mut n = 0;
                    for f in sel {
                        let s = f.to_string_lossy().into_owned();
                        if !c.paths.contains(&s) {
                            c.paths.push(s);
                            n += 1;
                        }
                    }
                    self.status(crate::tr!("До колекції «{name}» додано: {}", name, plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                }
                self.save_config();
                self.reload_all();
            }
            Action::NewCollection(with_sel) => {
                let add = if with_sel { self.sel() } else { Vec::new() };
                let mut text = crate::i18n::t("Нова колекція").to_string();
                let mut n = 2;
                while self.collections.iter().any(|c| c.name == text) {
                    text = crate::tr!("Нова колекція {n}", n);
                    n += 1;
                }
                self.dialog = Some(Dialog::CollectionName { text, first: true, add, rename: None });
            }
            Action::RenameCollection(name) => {
                self.dialog = Some(Dialog::CollectionName { text: name.clone(), first: true, add: Vec::new(), rename: Some(name) });
            }
            Action::DeleteCollection(name) => {
                self.collections.retain(|c| c.name != name);
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        if t.loc == Loc::Collection(name.clone()) {
                            t.navigate(Loc::ThisPc);
                        }
                    }
                }
                self.save_config();
                self.status(crate::tr!("Колекцію «{name}» видалено (файли не змінено)", name));
            }
            Action::RemoveFromCollection => {
                if let Loc::Collection(name) = self.tab(p).loc.clone() {
                    let sel: Vec<String> = self.sel().iter().map(|f| f.to_string_lossy().into_owned()).collect();
                    if let Some(c) = self.collections.iter_mut().find(|c| c.name == name) {
                        c.paths.retain(|x| !sel.contains(x));
                    }
                    self.save_config();
                    self.reload_all();
                    self.status(crate::tr!("Прибрано з колекції: {}", plural(sel.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                }
            }
            Action::TypeSummary => {
                let t = self.tab(p);
                let rows = crate::tools::type_summary(&t.view_paths().collect::<Vec<_>>());
                self.dialog = Some(Dialog::TypeSummary(rows));
            }
            Action::ExportList => {
                let t = self.tab(p);
                let rows = crate::tools::export_rows(&t.view_paths().collect::<Vec<_>>());
                let name = format!("{}.csv", t.loc.title());
                let dir = self.cur_dir(p);
                if let Some(path) = win::save_file_dialog(crate::i18n::t("Експорт списку"), &name, dir.as_deref(), &[(crate::i18n::t("CSV для Excel (*.csv)"), "*.csv")], "csv") {
                    match crate::tools::write_csv(&path, &rows) {
                        Ok(()) => self.status(crate::tr!("Список збережено: {}", plural(rows.len() - 1, crate::i18n::t("рядок"), crate::i18n::t("рядки"), crate::i18n::t("рядків")))),
                        Err(e) => self.status(crate::tr!("Не вдалося зберегти: {e}", e)),
                    }
                }
            }
            Action::CopyList => {
                let t = self.tab(p);
                let rows = crate::tools::export_rows(&t.view_paths().collect::<Vec<_>>());
                ctx.copy_text(crate::tools::to_tsv(&rows));
                self.status(crate::tr!("Скопійовано рядків: {} — можна вставити в Excel", rows.len() - 1));
            }
            Action::ReportProblem => {
                crate::win::open_url(&crate::crashlog::issue_url(None));
                self.status(crate::i18n::t("Відкрито сторінку нового повідомлення на GitHub"));
            }
            Action::ShowCrashLog => {
                self.crash_report = Some((crate::crashlog::read_all(), false));
            }
            Action::CheckUpdate => {
                self.update_win = true;
                crate::update::check();
            }
            Action::ShowJobs => {
                self.find_open = !(self.find_open && self.find.tab == 1);
                self.find.tab = 1;
                self.find.collapsed = false;
                self.find.focus = false;
            }
            Action::SettingsPage(pg) => {
                self.apply(Action::OpenSettings, ctx);
                if let Some(w) = self.settings.as_mut() {
                    w.page = pg;
                }
            }
            Action::OpenBackups => self.backup_win = Some(crate::backupwin::BackupWin::new(&self.nav.backup_dir)),
            Action::OpenSettings => {
                self.settings = Some(crate::settings::SettingsWin::new(crate::settings::Settings {
                    theme: self.theme.clone(),
                    toolbar_hidden: self.toolbar_hidden.clone(),
                    toolbar_order: self.toolbar_order.clone(),
                    custom: self.custom.clone(),
                    hotkey: self.hotkey_on,
                    keys: self.keymap.clone(),
                    image_viewer: self.image_viewer,
                    toolbar_size: self.toolbar_size,
                    nav: self.nav.clone(),
                    folder_sizes: self.folder_sizes,
                    saved_formats: self.formats.saved.clone(),
                }))
            }
            Action::RunCustomOn(i, path) => {
                let Some(c) = self.custom.get(i).cloned() else { return None };
                if crate::rhaiscript::is_rhai(&c.program) {
                    self.rhai_target = Some(path);
                    self.run_rhai(&c.label, &c.program);
                } else if crate::script::is_script(&c.program) {
                    match crate::script::parse(&c.program) {
                        // the node is like an item of @foreach: {item}, @rename… act on it
                        Ok(steps) => {
                            let mut v = vec![crate::script::Step::Item(path)];
                            v.extend(steps);
                            v.push(crate::script::Step::Item(PathBuf::new()));
                            self.script = v.into();
                            self.script_if.clear();
                        }
                        Err(e) => self.status(crate::tr!("«{}»: {}", c.label, e)),
                    }
                } else if let Err(e) = crate::system::run_custom(&c, std::slice::from_ref(&path), Some(&path)) {
                    self.status(e);
                }
            }
            Action::RunCustom(i) if self.custom.get(i).is_some_and(|c| c.program.trim().is_empty()) => {
                let l = self.custom[i].label.clone();
                self.status(crate::tr!("Кнопці «{}» не вказано, що запускати: Налаштування → Додатково → Власні кнопки й сценарії", l));
            }
            Action::RunCustom(i) => {
                if let Some(c) = self.custom.get(i).cloned().filter(|c| crate::rhaiscript::is_rhai(&c.program)) {
                    self.run_rhai(&c.label, &c.program);
                } else if let Some(c) = self.custom.get(i).cloned().filter(|c| crate::script::is_script(&c.program)) {
                    match crate::script::parse(&c.program) {
                        Ok(steps) => {
                            self.script = steps.into();
                            self.script_if.clear();
                        }
                        Err(e) => self.status(crate::tr!("«{}»: {}", c.label, e)),
                    }
                } else if let Some(c) = self.custom.get(i).cloned() {
                    let sel = self.sel();
                    let dir = self.cur_dir(p);
                    if let Err(e) = crate::system::run_custom(&c, &sel, dir.as_deref()) {
                        self.status(e);
                    }
                }
            }
            Action::OpenDupesAt(root) => self.dupes = Some(DupWin::new(root, self.show_hidden)),
            Action::ViewImage(i, path) => {
                // a photo — among the photos of the folder; a document or text — among everything the viewer can
                // show
                let img = crate::imaging::is_photo(&path);
                let mut files: Vec<PathBuf> = self
                    .tab(i)
                    .view_paths()
                    .filter(|e| !e.is_dir && if img { crate::imaging::is_photo(&e.path) } else { crate::docview::viewable(&e.path) })
                    .map(|e| e.path.clone())
                    .collect();
                // any other file (a binary one — in hex) is shown alone
                if !files.contains(&path) {
                    files = vec![path.clone()];
                }
                // every file has a window of its own; if it is already open, show that window
                match self.imgviews.iter().find(|v| v.shows(&path)) {
                    Some(v) => v.focus(),
                    None => {
                        let mut v = crate::imgview::ImgView::new(ctx, files, &path);
                        v.set_prefs(self.nav.viewer_bg, self.nav.viewer_top, self.nav.viewer_info);
                        v.monitor = self.viewer_monitor;
                        v.set_fixed(self.nav.viewer_fixed);
                        v.size = self.nav.viewer_size;
                        self.imgviews.push(v);
                    }
                }
            }
            Action::StartConvert => {
                let files: Vec<PathBuf> = self.sel().into_iter().filter(|f| crate::imaging::is_photo(f)).collect();
                let Some(files) = self.on_drive(files) else { return None };
                if files.is_empty() {
                    self.status(crate::i18n::t("Виберіть зображення (на диску, не в архіві)"));
                } else {
                    self.dialog = Some(Dialog::Convert(files, Box::default()));
                }
            }
            Action::FtpConnect => {
                self.dialog = Some(Dialog::FtpConnect {
                    proto: 0,
                    host: String::new(),
                    port: String::new(),
                    user: String::new(),
                    pass: String::new(),
                    path: "/".into(),
                    save: false,
                    book: true,
                    first: true,
                    edit: None,
                })
            }
            Action::EditServer(i) => {
                if let Some(site) = self.ftp_sites.get(i) {
                    let f = crate::ftp::host_field(&site.url);
                    let proto = crate::ftp::SCHEMES.iter().position(|(sc, _)| site.url.to_ascii_lowercase().starts_with(&format!("{sc}://"))).unwrap_or(0) as u8;
                    self.dialog = Some(Dialog::FtpConnect {
                        proto,
                        host: f.host,
                        port: f.port.unwrap_or_default(),
                        user: f.user.unwrap_or_default(),
                        pass: String::new(),
                        path: f.path.unwrap_or_else(|| "/".into()),
                        save: false,
                        book: true,
                        first: true,
                        edit: Some(i),
                    })
                }
            }
            Action::AddressBook => self.dialog = Some(Dialog::AddressBook),
            Action::AddToAddressBook => {
                if let Loc::Ftp(b, path) = &self.tab(p).loc {
                    let url = format!("{b}{path}");
                    if !self.ftp_sites.iter().any(|s| s.url == url) {
                        let name = crate::ftp::strip_scheme(b).to_string();
                        self.ftp_sites.push(crate::config::FtpSite { name, url });
                        self.save_config();
                    }
                    self.status(crate::i18n::t("Додано до адресної книги"));
                }
            }
            Action::OpenInExplorer => {
                let target = self.cur_dir(p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_else(|| "shell:MyComputerFolder".into());
                win::run_verb("open", &win::system_program("explorer.exe").to_string_lossy(), &format!("\"{target}\""), None);
            }
            Action::ControlPanel => {
                win::run_verb("open", &win::system_program("control.exe").to_string_lossy(), "", None);
            }
            Action::ShellHere { ps, admin } => {
                let dir = self.cur_dir(p).or_else(|| win::known_folder(&folders::PROFILE)).unwrap_or_else(|| PathBuf::from("C:\\"));
                let dir = if admin { win::net_address(&dir) } else { dir };
                let (exe, args) = shell_command(ps, &dir);
                if !win::run_verb(if admin { "runas" } else { "open" }, &win::system_program(exe).to_string_lossy(), &args, Some(&dir)) {
                    self.status(crate::i18n::t("Не вдалося запустити оболонку"));
                }
            }
            // the restart ends this Teka, and the copy with it
            Action::RestartAdmin if self.prints() || self.renaming.is_some() || self.jobs.busy() > 0 || crate::copier::current().is_some() => self.status(crate::i18n::t("Спершу закінчіть або скасуйте те, що зараз триває")),
            Action::RestartAdmin => {
                self.save_config();
                crate::config::flush();
                self.status(crate::i18n::t("Запит прав адміністратора…"));
                crate::system::restart_as_admin(ctx);
            }
            Action::OpenShell(target) => {
                win::run_verb("open", &win::system_program("explorer.exe").to_string_lossy(), &target, None);
            }
            Action::OpenWithApp(path, id) => win::open_with_app(path, id),
            Action::ChooseDefault(path) => win::choose_default_app(path),
            Action::Slideshow => {
                let t = self.tab(p);
                let imgs: Vec<PathBuf> = t.view_paths().filter(|e| !e.is_dir && crate::imaging::is_photo(&e.path)).map(|e| e.path.clone()).collect();
                let start = t.cursor.clone().filter(|c| imgs.contains(c)).or_else(|| imgs.first().cloned());
                match start {
                    Some(s) => {
                        self.apply(Action::ViewImage(p, s.clone()), ctx);
                        self.imgviews.iter_mut().filter(|v| v.shows(&s)).for_each(|v| v.start_slideshow());
                    }
                    None => self.status(crate::i18n::t("У цій теці немає зображень")),
                }
            }
            other => return Some(other),
        }
        None
    }
}
