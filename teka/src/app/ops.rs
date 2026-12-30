//! File operations, answers of the synchronization, confirming dialogs. A part of `impl App` moved out of app.rs
//! (0.31).

use super::*;

impl App {
    /// A new address of a saved server (0.46.7): the name stays if the user set it; an automatic one (“user@server”)
    /// is updated together with the address.
    fn save_site(&mut self, i: usize, url: String) {
        let Some(site) = self.ftp_sites.get_mut(i) else { return };
        // the automatic name is “user@server” without the port and folder (as in `submit_dialog`)
        let auto = |u: &str| {
            let a = crate::ftp::strip_scheme(u).split('/').next().unwrap_or("");
            match a.rsplit_once(':') {
                Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
                _ => a.to_string(),
            }
        };
        if site.name == auto(&site.url) {
            site.name = auto(&url);
        }
        site.url = url;
        self.save_config();
        self.status(crate::i18n::t("Підключення збережено"));
    }

    /// An answer of the synchronization window/tab.
    pub(super) fn sync_out(&mut self, o: SyncOut) {
        match o {
            SyncOut::Close => self.sync = None,
            SyncOut::Run => {
                if let Some(w) = &mut self.sync {
                    let (title, detail, work) = w.job();
                    self.jobs.submit_d(title, detail, work);
                }
            }
            SyncOut::Ask(gone, lost, hides) => {
                // what cannot be brought back comes first
                let (names_of, all) = if lost.is_empty() { (&gone, crate::tr!("У Кошик піде {what}:", what_of(&gone))) } else { (&lost, crate::tr!("Зникне назавжди, бо Кошик не прийме: {}", what_of(&lost))) };
                let (rest, text) = (gone.iter().filter(|p| !lost.contains(p)).cloned().collect::<Vec<_>>(), all);
                let gone = names_of.clone();
                // the names, as many as can be read
                let names: Vec<String> = gone.iter().take(8).map(|p| p.display().to_string()).collect();
                let more = if gone.len() > names.len() { format!("\n… +{}", gone.len() - names.len()) } else { String::new() };
                let hides = if hides.is_empty() { String::new() } else { format!("\n\n{}", crate::tr!("Там є файли, яких порівняння не показує (приховані або поза фільтром), вони зникнуть теж: {}", what_of(&hides))) };
                self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Синхронізація").into(), text: format!("{text}\n{}{more}{}{hides}", names.join("\n"), if lost.is_empty() || rest.is_empty() { String::new() } else { format!("\n{}", crate::tr!("У Кошик піде ще {}", what_of(&rest))) }), danger: true, then: ConfirmThen::Sync });
            }
            SyncOut::SaveTask(t) => {
                let name = t.name.clone();
                self.sync_tasks.retain(|x| x.name != t.name);
                self.sync_tasks.push(t);
                self.save_config();
                self.status(crate::tr!("Завдання синхронізації «{name}» збережено", name));
            }
            SyncOut::Done(r) => {
                match r {
                    Ok(s) => self.status(s),
                    Err(e) => self.status(e),
                }
                self.reload_all();
            }
            SyncOut::Dock(d) => {
                if let Some(w) = &mut self.sync {
                    w.docked = d;
                }
                if d {
                    self.find_open = true;
                    self.find.tab = 2;
                    self.find.collapsed = false;
                } else if self.find.tab == 2 {
                    self.find.tab = 0;
                }
            }
        }
    }

    /// Put a file operation into the job queue (with a log entry and undo where possible).
    pub(super) fn run_op(&mut self, op: FileOp, paths: Vec<PathBuf>, dest: Option<PathBuf>) {
        if paths.is_empty() {
            self.status(crate::i18n::t("Нічого не обрано"));
            return;
        }
        // files of a browser or a mail program are not on disk yet
        if let (Some(dir), Some(d)) = (crate::virtdrop::waiting(&paths[0]), dest.as_ref()) {
            self.receive(dir, d.clone());
            return;
        }
        self.run_op_new(op, paths, dest);
    }

    /// `run_op` for files that are on disk already.
    fn run_op_new(&mut self, op: FileOp, paths: Vec<PathBuf>, dest: Option<PathBuf>) {
        if op != FileOp::Copy && self.in_archive(&paths) {
            return;
        }
        // files of a collection may lie in several archives: only one can be unpacked at a time
        if op == FileOp::Copy {
            let from: HashSet<Option<PathBuf>> = paths.iter().map(|p| if crate::ftp::is_ftp_path(p) { None } else { crate::archive::holder(p) }).collect();
            if from.len() > 1 {
                return self.status(crate::i18n::t("Вибране лежить у різних архівах. Копіюйте файли кожного архіву окремо."));
            }
        }
        // the password first: the names in the folder are looked at after it
        if let (FileOp::Copy, Some(d)) = (op, &dest) {
            if let Some(zip) = Some(&paths[0]).filter(|p| !crate::ftp::is_ftp_path(p) && !crate::ftp::is_ftp_path(d)).and_then(|p| crate::archive::holder(p)) {
                let inner: Vec<String> = paths.iter().map(|p| crate::archive::inner_of(&zip, p)).collect();
                if self.waits_for_key(&zip, &inner, AfterKey::Op(op, paths.clone(), dest.clone())) {
                    return;
                }
            }
        }
        // the copy engine asks about every file that exists; archives and servers go past it and replaced silently (until
        // 0.54), so the question is asked here
        if let Some(d) = dest.as_ref().filter(|_| matches!(op, FileOp::Copy | FileOp::Move)) {
            let ftp = |p: &Path| crate::ftp::is_ftp_path(p);
            let archive = || crate::archive::holder(&paths[0]).is_some();
            if ftp(&paths[0]) != ftp(d) || !ftp(d) && !ftp(&paths[0]) && archive() {
                // (what comes from a server may get another name here)
                let names: Vec<PathBuf> = if ftp(&paths[0]) && !ftp(d) {
                    let all: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    crate::ftp::local_tops(&all.iter().map(|s| &s[..]).collect::<Vec<_>>()).into_iter().map(PathBuf::from).collect()
                } else {
                    paths.iter().filter_map(|p| p.file_name()).map(PathBuf::from).collect()
                };
                let Some(taken) = self.taken(&names, d) else { return };
                if !taken.is_empty() {
                    self.ask_replace(&taken, d, ConfirmThen::Replace(op, paths, d.clone()));
                    return;
                }
                // a folder of a server that is not open anywhere: what is in it is not known, and a server replaces without a word
                if ftp(d) && !self.is_listed(d) {
                    let name = d.to_string_lossy().trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
                    let text = crate::tr!("Теку «{}» на сервері не відкрито, тож невідомо, чи є в ній файли з такими назвами. Якщо є, їх буде замінено. Копіювати?", name);
                    self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Файл уже існує").into(), text, danger: true, then: ConfirmThen::Op(op, paths, d.clone()) });
                    return;
                }
            }
        }
        self.run_op_sure(op, paths, dest);
    }

    /// Files from another program into `dest`, as soon as it has given them.
    pub(super) fn receive(&mut self, dir: PathBuf, dest: PathBuf) {
        self.receiving.push((dir, dest));
        self.poll_received();
        if !self.receiving.is_empty() {
            self.status(crate::i18n::t("Чекаю на файли від іншої програми…"));
        }
    }

    /// Always a copy, also with Shift: the program keeps its own (a mail program would delete the letter).
    pub(super) fn poll_received(&mut self) {
        for (dir, dest) in std::mem::take(&mut self.receiving) {
            // one question at a time
            let r = if self.dialog.is_some() { None } else { crate::virtdrop::poll(&dir) };
            match r {
                None => self.receiving.push((dir, dest)),
                Some(Ok(files)) => self.run_op_new(FileOp::Copy, files, Some(dest)),
                Some(Err(e)) => self.status(e),
            }
        }
    }

    /// The tabs of all windows.
    fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.panes.iter().chain(self.wins.iter().chain(self.parked.iter()).flat_map(|w| w.panes.iter())).flat_map(|p| p.tabs.iter())
    }

    /// Whether the list of this folder of a server is known: it is open in some tab.
    fn is_listed(&self, dir: &Path) -> bool {
        let want = dir.to_string_lossy().trim_end_matches('/').to_string();
        self.all_tabs().any(|t| t.loaded && matches!(&t.loc, Loc::Ftp(b, path) if format!("{b}{path}").trim_end_matches('/') == want))
    }

    /// Those of the files that lie on a drive (not in an archive, not on a server); `None` — the drive does not answer, which is said: a
    /// part of the selection must not go on as if it were all of it.
    pub(super) fn on_drive(&mut self, v: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
        let mut out = Vec::new();
        for f in v {
            match win::stands(&f) {
                Some(win::Kind::Nothing) => {}
                Some(_) => out.push(f),
                None => {
                    self.status(crate::tr!("«{}» не відповідає", f.display()));
                    return None;
                }
            }
        }
        Some(out)
    }

    /// Whether the drive of this path answers; if it does not, it is said. Before single actions done in the window thread.
    pub(super) fn answers(&mut self, p: &Path) -> bool {
        let yes = win::stands(p).is_some();
        if !yes {
            self.status(crate::tr!("«{}» не відповідає", p.display()));
        }
        yes
    }

    /// Those of the names that the folder already has; for a folder on a server — by the list on the screen.
    /// `None` — the drive does not answer, and without knowing it nothing may be replaced; it has been said.
    pub(super) fn taken(&mut self, names: &[PathBuf], dir: &Path) -> Option<Vec<PathBuf>> {
        if crate::ftp::is_ftp_path(dir) {
            return Some(self.taken_there(names, dir));
        }
        let (v, d) = (names.to_vec(), dir.to_path_buf());
        let r = if win::is_slow_path(dir) { win::quick_in(dir, win::ANSWER_WAIT, move || there_already(&v, &d)).flatten() } else { there_already(&v, &d) };
        if r.is_none() {
            self.status(crate::tr!("«{}» не відповідає", dir.display()));
        }
        r
    }

    fn taken_there(&self, names: &[PathBuf], dir: &Path) -> Vec<PathBuf> {
        let want = dir.to_string_lossy().trim_end_matches('/').to_string();
        let there: std::collections::HashSet<&str> = self
            .all_tabs()
            .filter(|t| matches!(&t.loc, Loc::Ftp(b, path) if format!("{b}{path}").trim_end_matches('/') == want))
            .flat_map(|t| t.entries.iter().map(|e| e.name.as_str()))
            .collect();
        names.iter().filter(|n| there.contains(n.to_string_lossy().as_ref())).cloned().collect()
    }

    /// Items inside an archive can only be opened and extracted: `true` — they are such, and it has been said. Asked before any
    /// question: until 0.58.1 “Delete” asked about the Recycle Bin first and refused after the answer.
    pub(super) fn in_archive(&mut self, paths: &[PathBuf]) -> bool {
        // (in a collection or among results they lie beside ordinary files: then nothing is done to a part of them)
        let yes = paths.iter().any(|p| !crate::ftp::is_ftp_path(p) && crate::archive::holder(p).is_some());
        if yes {
            self.status(crate::i18n::t("Архів відкрито лише для читання: можна відкривати й розпаковувати"));
        }
        yes
    }

    pub(super) fn ask_replace(&mut self, taken: &[PathBuf], dir: &Path, then: ConfirmThen) {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
        let mut text = crate::tr!("У теці «{}» вже є {what}. Замінити?", name, what_of(taken));
        if taken.len() > 1 {
            text += &format!("\n{}", some_names(taken, 6, "\n"));
        }
        // before the answer, not after it
        if crate::ftp::is_ftp_path(dir) {
            text += &format!("\n{}", crate::i18n::t("На сервері Кошика немає: старі файли повернути не вийде."));
        } else {
            let lost: Vec<PathBuf> = win::lost_of(&taken.iter().map(|n| dir.join(n)).collect::<Vec<_>>());
            if !lost.is_empty() {
                text += &format!("\n{}", crate::tr!("Повернути не вийде, бо Кошик їх не прийме: {}", if lost.len() == taken.len() { what_of(&lost) } else { some_names(&lost, 4, ", ") }));
            }
        }
        self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Файл уже існує").into(), text, danger: true, then });
    }

    /// On a server a thousand names take their time: beside the window.
    pub(super) fn start_renaming(&mut self, plan: Vec<(PathBuf, PathBuf)>, close: bool, undo: bool) {
        if self.renaming.is_some() {
            return;
        }
        if let Some(Dialog::BatchRename(br)) = &mut self.dialog {
            br.busy = true;
        }
        self.renaming = Some((win::Late::read(move || crate::rename::execute(&plan)), close, undo));
        self.poll_renaming();
    }

    /// Opens the print window. `owner` — the window it belongs to, `viewer` — whether that is a viewer, and not a window with panes.
    pub(super) fn start_printing(&mut self, what: crate::print::What, owner: isize, viewer: bool, ctx: &egui::Context) {
        let from = viewer.then_some(owner);
        if self.printing.is_some() {
            self.print_says(from, crate::i18n::t("Друк уже триває"));
            return;
        }
        let owner = if owner == 0 { crate::print::owner() } else { owner };
        // (one that is open is for something else: it makes room)
        self.print_win = Some(crate::printwin::PrintWin::new(what, owner, from, ctx.clone()));
    }

    pub(super) fn show_print_win(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.print_win else { return };
        let Some(end) = w.show(ctx) else { return };
        let viewer = w.viewer;
        self.print_win = None;
        if let Some(job) = end {
            // (it may be over before this line: what it says is compared with nothing yet)
            self.printing = Some(Printing { said: crate::print::State::Asking, job, viewer, stopping: false });
        }
    }

    /// Said in the viewer that has asked, or in the window with the panes.
    fn print_says(&mut self, viewer: Option<isize>, s: &str) {
        if !viewer.is_some_and(|h| self.imgviews.iter_mut().any(|v| v.told(h, s))) {
            self.status(s);
        }
    }

    pub(super) fn poll_printing(&mut self) {
        let Some(p) = &mut self.printing else { return };
        let (now, viewer, stopping) = (p.job.state(), p.viewer, p.stopping);
        // said once: every frame it would cover the message of something else
        if p.said == now {
            return;
        }
        p.said = now.clone();
        let s = match now {
            crate::print::State::Asking => return,
            crate::print::State::Ready => crate::i18n::t("Готую до друку…").to_string(),
            // (how many pages a long document has is known only at its end)
            crate::print::State::Page(..) if stopping => return,
            crate::print::State::Page(n, 0) if n > 1 => crate::tr!("Друк: сторінка {}", n),
            // a short list is ready before anybody has read this
            crate::print::State::Page(n, all) if all > 20 && (n == 1 || n % 10 == 0) => crate::tr!("Друк: сторінка {} з {}", n, all),
            crate::print::State::Page(..) => return,
            crate::print::State::Done(r) => {
                self.printing = None;
                if matches!(&self.dialog, Some(Dialog::Confirm { then: ConfirmThen::StopPrint, .. })) {
                    self.dialog = None;
                }
                crate::print::told(&r)
            }
        };
        self.print_says(viewer, &s);
    }

    /// Something is on its way to the printer (the open window of Windows alone holds nothing up).
    pub(super) fn prints(&self) -> bool {
        self.printing.as_ref().is_some_and(|p| matches!(p.job.state(), crate::print::State::Ready | crate::print::State::Page(..)))
    }

    /// What is said then is what has come of it: the last page may be out already. A printer that does not answer is let go at the
    /// second time.
    pub(super) fn stop_printing(&mut self) {
        if let Some(p) = &mut self.printing {
            p.job.stop();
            if std::mem::replace(&mut p.stopping, true) {
                self.printing = None;
                self.status(crate::i18n::t("Друк скасовано"));
            } else {
                self.status(crate::i18n::t("Скасовую друк…"));
            }
        }
    }

    pub(super) fn poll_renaming(&mut self) {
        let Some((late, close, back)) = &mut self.renaming else { return };
        let (Some((done, wrong)), close, back) = (late.get().map(std::mem::take), *close, *back) else { return };
        self.renaming = None;
        self.follow_names(&done);
        // (the user may have closed that window and opened another one)
        let ours = match &mut self.dialog {
            Some(Dialog::BatchRename(br)) => std::mem::take(&mut br.busy),
            _ => false,
        };
        if !done.is_empty() {
            let what = plural(done.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
            if back {
                // in the log — as a separate action: Ctrl+Z brings the new names back
                self.jobs.record(crate::tr!("Відміна пакетного перейменування: {what}", what), Some(Undo::Rename(done.clone())));
            } else {
                self.status(crate::tr!("Перейменовано: {what} (Ctrl+Z — скасувати)", what));
                self.jobs.record(crate::tr!("Пакетне перейменування: {what}", what), Some(Undo::Rename(done.clone())));
            }
            if let Some(Dialog::BatchRename(br)) = self.dialog.as_mut().filter(|_| ours) {
                if back {
                    br.undone(&done);
                } else {
                    br.applied(done);
                }
            }
        }
        if let Some(e) = wrong {
            self.status(e);
        }
        if close && ours {
            self.dialog = None;
        }
        self.reload_all();
    }

    /// In background mode, too, this really closes Teka.
    pub(super) fn quit(&mut self, ctx: &egui::Context) {
        crate::background::request_quit();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Closing Teka stops what it is doing, and until 0.57.1 nothing was said: half of the files to be erased stayed, and the
    /// user thought them gone. `true` — the question stands on the screen.
    pub(super) fn asks_before_quit(&mut self) -> bool {
        if matches!(&self.dialog, Some(Dialog::Confirm { then: ConfirmThen::Quit, .. })) {
            return true;
        }
        let now = crate::copier::current();
        // a question of the copy is on the screen already and would cover this one
        let asking = now.as_ref().is_some_and(|c| c.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() || c.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some());
        if asking || now.is_none() && self.jobs.busy() == 0 && self.renaming.is_none() && !self.prints() {
            return false;
        }
        let now_kind = now.as_ref().map(|c| c.kind);
        let what = self.jobs.running_title().or_else(|| self.renaming.as_ref().map(|_| crate::i18n::t("Пакетне перейменування").to_string())).unwrap_or_else(|| now.map(|c| c.title().to_string()).unwrap_or_default());
        let text = if what.is_empty() && self.prints() {
            crate::i18n::t("Друк ще триває.\nЯкщо закрити «Теку» зараз, вийдуть не всі сторінки.").to_string()
        } else if now_kind == Some(crate::copier::Kind::Extract) {
            crate::tr!("Ще триває: {}.\nЯкщо закрити «Теку» зараз, уже розпаковане буде прибрано, а ваші файли лишаться як є.", what)
        } else {
            crate::tr!("Ще триває: {}.\nЯкщо закрити «Теку» зараз, робота зупиниться на півдорозі: файли, до яких не дійшла черга, лишаться як є.", what)
        };
        self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Закрити «Теку»").into(), text, danger: true, then: ConfirmThen::Quit });
        true
    }

    pub(super) fn join(&mut self, parts: Vec<PathBuf>, out: PathBuf) {
        let name = out.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.jobs.submit(crate::tr!("Об'єднання {} частин у «{name}»", parts.len(), name), move || crate::tools::join_files(&parts, &out));
    }

    /// Undo a log entry; when it would throw away files changed since then, it asks first.
    pub(super) fn undo_entry(&mut self, i: usize, sure: bool) {
        // it is not in the log yet: the action before it would be taken back
        if self.renaming.is_some() {
            return self.status(crate::i18n::t("Спершу закінчіть або скасуйте те, що зараз триває"));
        }
        let c = if sure { crate::jobs::Checked { all: true, ..Default::default() } } else { self.jobs.check(i) };
        let (changed, away) = (c.changed, c.away);
        // the user has deleted the originals since then: what the undo takes away is all there is
        let mut last = (!c.last.is_empty()).then(|| crate::tr!("Це останній примірник, бо оригіналу вже немає або він тепер інший: {}", named(&c.last)));
        if !c.all {
            let more = crate::i18n::t("Перевірено не все: файлів дуже багато або диск відповідає повільно. Серед них можуть бути змінені файли й останні примірники.");
            last = Some(last.map_or(more.to_string(), |l| format!("{l}\n\n{more}")));
        }
        if !away.is_empty() || !c.bin && !sure {
            let first = if c.bin { crate::tr!("Кошик не прийме {}: видалити назавжди?\nЦе не можна відмінити.", named(&away)) } else { crate::i18n::t("Кошик може не прийняти цих файлів, тоді вони зникнуть назавжди.").to_string() };
            let mut text = format!("{}\n{first}", self.jobs.title(i));
            if !changed.is_empty() {
                text += &format!("\n{}", crate::tr!("Відтоді змінено: {}", named(&changed)));
            }
            if let Some(l) = last {
                text += &format!("\n\n{l}");
            }
            self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Скасувати дію").into(), text, danger: true, then: ConfirmThen::UndoForGood(self.jobs.id(i)) });
            return;
        }
        if !changed.is_empty() {
            let text = format!("{}\n", self.jobs.title(i)) + crate::tr!("Відтоді змінено: {}. Скасування прибере їх у Кошик разом зі змінами.", some_names(&changed, 6, ", ")).as_str() + last.map_or_else(String::new, |l| format!("\n\n{l}")).as_str();
            self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Скасувати дію").into(), text, danger: true, then: ConfirmThen::Undo(self.jobs.id(i)) });
            return;
        }
        if let Some(l) = last {
            self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Скасувати дію").into(), text: format!("{}\n{l}", self.jobs.title(i)), danger: true, then: ConfirmThen::Undo(self.jobs.id(i)) });
            return;
        }
        self.undoing = self.jobs.undo(i);
        if let Some((_, what)) = &self.undoing {
            let what = what.clone();
            self.status(crate::tr!("Скасовую: {t}", what));
        }
    }

    /// `run_op` after the question about replacing.
    pub(super) fn run_op_sure(&mut self, op: FileOp, paths: Vec<PathBuf>, dest: Option<PathBuf>) {
        // FTP: downloading, uploading, deleting
        if crate::ftp::is_ftp_path(&paths[0]) {
            let dirs: std::collections::HashSet<PathBuf> = self.all_tabs().filter(|t| matches!(t.loc, Loc::Ftp(..))).flat_map(|t| t.entries.iter()).filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
            let items: Vec<(PathBuf, bool)> = paths.iter().map(|p| (p.clone(), dirs.contains(p))).collect();
            let what = plural(items.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
            match (op, dest) {
                (FileOp::Copy | FileOp::Move, Some(d)) if !crate::ftp::is_ftp_path(&d) => {
                    self.jobs.submit_net(crate::tr!("Завантаження {what} з сервера", what), move || {
                        crate::copier::with_old_kept(|| crate::ftp::download(&items, &d))
                    });
                }
                (FileOp::Delete | FileOp::Recycle, _) => {
                    self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Видалення з сервера").into(), text: crate::tr!("Видалити з сервера {what}?\nЦе не можна відмінити.", what), danger: true, then: ConfirmThen::ServerDelete(items, what) });
                }
                _ => self.status(crate::i18n::t("З FTP можна завантажувати на диск, перейменовувати й видаляти")),
            }
            return;
        }
        if let Some(d) = dest.as_ref().filter(|d| crate::ftp::is_ftp_path(d)) {
            let d = d.clone();
            match op {
                FileOp::Copy | FileOp::Move => {
                    let what = plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                    self.jobs.submit_net(crate::tr!("Вивантаження {what} на сервер", what), move || {
                        let r = crate::ftp::upload(&paths, &d).map(|_| None);
                        if crate::virtdrop::is_ours(&paths[0]) {
                            crate::virtdrop::forget(&paths);
                        }
                        r
                    });
                }
                _ => self.status(crate::i18n::t("На FTP можна лише копіювати")),
            }
            return;
        }
        // items inside an archive can only be extracted (copied)
        if let Some(zip) = crate::archive::holder(&paths[0]) {
            match (op, dest) {
                (FileOp::Copy, Some(d)) => {
                    let inner: Vec<String> = paths.iter().map(|p| crate::archive::inner_of(&zip, p)).collect();
                    let what = plural(inner.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                    self.jobs.submit(crate::tr!("Розпакування {what} з архіву", what), move || crate::archive::extract(&zip, &inner, &d));
                }
                _ => drop(self.in_archive(&paths)),
            }
            return;
        }
        if let Some(d) = &dest {
            if paths.iter().any(|p| d.starts_with(p)) {
                self.status(crate::i18n::t("Не можна копіювати чи переміщати теку саму в себе"));
                return;
            }
            if op == FileOp::Move && paths.iter().all(|p| p.parent() == Some(d.as_path())) {
                return;
            }
        }
        if let Some(d) = dest.as_ref().filter(|_| matches!(op, FileOp::Copy | FileOp::Move)) {
            let ask = match self.nav.confirm_ops {
                1 => op == FileOp::Move,
                2 => true,
                _ => false,
            };
            if ask {
                let (what, to) = op_words(&paths, d);
                let (title, text) = if op == FileOp::Move {
                    (crate::i18n::t("Переміщення"), crate::tr!("Перемістити {what}{to}?", what, to))
                } else {
                    (crate::i18n::t("Копіювання"), crate::tr!("Копіювати {what}{to}?", what, to))
                };
                self.dialog = Some(Dialog::Confirm { title: title.into(), text, danger: false, then: ConfirmThen::Op(op, paths, d.clone()) });
                return;
            }
        }
        // our own question, in the language and the colours of Teka (until 0.56.2 the one of Windows)
        if op == FileOp::Delete {
            self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Видалити назавжди").into(), text: crate::tr!("Видалити назавжди {what}?\nЦе не можна відмінити.", what_of(&paths)) + link_note(&paths).as_str(), danger: true, then: ConfirmThen::ForGood(paths) });
            return;
        }
        self.submit_op(op, paths, dest);
    }

    /// `true` — a password is asked for first, or it is being found out whether one is needed; `then` goes on after that by itself.
    pub(super) fn waits_for_key(&mut self, arc: &Path, inner: &[String], then: AfterKey) -> bool {
        if !crate::arckey::listed(arc) {
            let a = arc.to_path_buf();
            self.arc_look.push((win::Late::read(move || crate::arckey::look(&a)), arc.to_path_buf(), inner.to_vec(), then));
            return true;
        }
        let wants = crate::arckey::wants(arc, inner);
        if wants {
            self.ask_key(arc.to_path_buf(), None, then);
        }
        wants
    }

    pub(super) fn ask_key(&mut self, arc: PathBuf, file: Option<PathBuf>, then: AfterKey) {
        // the file it is for: another one of this archive may have another password
        let file = match &then {
            AfterKey::Open(.., p) => Some(p.clone()),
            AfterKey::Op(_, v, _) => v.first().cloned(),
            _ => file,
        };
        let file = file.map(|f| crate::archive::inner_of(&arc, &f));
        // (also the same question for another archive, if something waits for it)
        if self.dialog.as_ref().is_some_and(|d| !matches!(d, Dialog::ArcKey { arc: a, then, .. } if *a == arc || matches!(then, AfterKey::Nothing))) {
            // what is typed in another window must not go away
            self.status(crate::arckey::need());
        } else if crate::archive::takes_password(&arc) {
            self.dialog = Some(Dialog::ArcKey { arc, file, text: String::new(), first: true, then, busy: false, wrong: None });
        } else {
            self.status(crate::i18n::t("Щоб відкрити такий архів із паролем, потрібен 7-Zip або NanaZip"));
        }
    }

    fn go_on(&mut self, then: AfterKey) {
        match then {
            AfterKey::Nothing => {}
            // (the pane may be somewhere else by now)
            AfterKey::Open(w, i, arc, p) => {
                if w != self.cur_win() {
                    // it goes on when that window is drawn
                    self.arc_open.push((w, i, arc, p));
                } else if matches!(&self.tab(i).loc, Loc::Archive(z, _) if *z == arc) && self.tab(i).entries.iter().any(|e| e.path == p) {
                    self.actions.push(Action::Open(i, p, false));
                }
            }
            // from the beginning: the names in the folder are looked at now, not before the password
            AfterKey::Op(op, paths, dest) => self.run_op_new(op, paths, dest),
            AfterKey::All(zip, other) => self.extract_start(zip, other),
        }
    }

    /// Items of this window that waited for a password.
    pub(super) fn open_waiting(&mut self) {
        let w = self.cur_win();
        for o in std::mem::take(&mut self.arc_open) {
            // (this window is not among `wins` while it is drawn)
            if o.0 == w { self.go_on(AfterKey::Open(o.0, o.1, o.2, o.3)) } else if o.0 != 0 && (w != 0 || self.wins.iter().any(|x| x.id == o.0)) { self.arc_open.push(o) }
        }
    }

    pub(super) fn poll_arckey(&mut self) {
        let ready: Vec<bool> = self.arc_look.iter_mut().map(|l| l.0.get().is_some()).collect();
        for i in (0..ready.len()).filter(|i| ready[*i]).rev() {
            let (_, arc, inner, then) = self.arc_look.remove(i);
            if crate::arckey::wants(&arc, &inner) { self.ask_key(arc, None, then) } else { self.go_on(then) }
        }
        let Some((late, arc, stop)) = &mut self.arc_try else { return };
        // (the user may have closed that window and opened another one)
        let ours = matches!(&self.dialog, Some(Dialog::ArcKey { arc: a, busy: true, .. }) if a == arc);
        if !ours {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let (Some(r), arc) = (late.get().cloned(), arc.clone()) else { return };
        self.arc_try = None;
        match r {
            Ok(()) => {
                self.thumbs.forget(&arc);
                self.viewer.forget();
                for t in all_panes!(self).flat_map(|p| p.tabs.iter_mut()).filter(|t| t.error.is_some() && matches!(&t.loc, Loc::Archive(z, _) if *z == arc)) {
                    t.loaded = false;
                }
                if ours {
                    if let Some(Dialog::ArcKey { then, .. }) = self.dialog.take() {
                        self.go_on(then);
                    }
                }
            }
            Err(e) => {
                if let Some(Dialog::ArcKey { busy, wrong, first, .. }) = self.dialog.as_mut().filter(|_| ours) {
                    (*busy, *wrong, *first) = (false, Some(e), true);
                }
            }
        }
    }

    /// Extracts a whole archive: into `other`, or into a new folder beside it.
    pub(super) fn extract_start(&mut self, zip: PathBuf, other: Option<PathBuf>) {
        if self.waits_for_key(&zip, &[], AfterKey::All(zip.clone(), other.clone())) {
            return;
        }
        if let Some(dest) = other {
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
            return;
        }
        let stem = zip.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| crate::i18n::t("архів").into());
        // without an answer nothing is unpacked: the folder may be there, and its files would be replaced unasked
        let Some(dest) = win::free_name(|n| zip.with_file_name(if n == 1 { stem.clone() } else { format!("{stem} ({n})") })) else {
            return self.status(crate::tr!("«{}» не відповідає", zip.display()));
        };
        self.extract_all(zip, dest, false);
    }

    /// The whole archive into `dest`; a folder made for it (not the other pane) goes to the Recycle Bin on “Undo”.
    pub(super) fn extract_all(&mut self, zip: PathBuf, dest: PathBuf, to_other: bool) {
        let name = zip.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.jobs.submit(crate::tr!("Розпакування «{name}»", name), move || {
            std::fs::create_dir_all(&dest).map_err(|e| io_err(&e))?;
            let created_dir = dest.read_dir().map(|mut r| r.next().is_none()).unwrap_or(false);
            let u = crate::archive::extract(&zip, &[], &dest).inspect_err(|_| {
                if created_dir && !to_other {
                    let _ = std::fs::remove_dir(&dest); // made for this archive, only an empty one goes
                }
            })?;
            Ok(if created_dir && !to_other { crate::jobs::Undo::made(vec![dest], &[zip]) } else { u })
        });
    }

    /// The names in the archive are known: extract it, or ask first.
    pub(super) fn poll_extract(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some((rx, ..)) = &self.extract_wait else { return };
        let names = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let Some((_, zip, dest)) = self.extract_wait.take() else { return };
        match names {
            Some(None) => self.status(crate::tr!("«{}» не відповідає", dest.display())),
            Some(Some(taken)) => {
                if taken.is_empty() {
                    self.extract_all(zip, dest, true);
                } else {
                    self.ask_replace(&taken, &dest, ConfirmThen::ReplaceAll(zip, dest.clone()));
                }
            }
            // (which of the names are there already has been found out beside the window too)
            // extracting would fail the same way, or replace what nobody was asked about
            None => self.status(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося")),
        }
    }

    /// What was cut has gone: nothing to paste a second time.
    pub(super) fn forget_cut(&self, paths: &[PathBuf]) {
        if win::clipboard_get_files().is_some_and(|(f, cut)| cut && f == paths) {
            win::clipboard_clear();
        }
    }

    /// Every deletion the user asks for goes through here, wherever the item stood (the list, the tree, the path bar): to the
    /// Recycle Bin after the question if the settings want it; for good — Windows itself always asks.
    pub(super) fn delete_paths(&mut self, paths: Vec<PathBuf>, perm: bool) {
        if self.in_archive(&paths) || !paths.iter().any(|p| crate::ftp::is_ftp_path(p)) && !win::one_of_each(&paths).iter().all(|p| self.answers(p)) {
            return;
        }
        if !perm && self.nav.confirm_recycle && !paths.is_empty() {
            let (text, danger) = recycle_question(&paths);
            self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Кошик").into(), text, danger, then: ConfirmThen::Recycle(paths) });
            return;
        }
        if perm { self.run_op(FileOp::Delete, paths, None) } else { self.recycle_now(paths) }
    }

    /// To the Recycle Bin without a question, unless something would be gone for good.
    pub(super) fn recycle_now(&mut self, paths: Vec<PathBuf>) {
        if self.in_archive(&paths) {
            return;
        }
        match recycle_question(&paths) {
            (text, true) => self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Кошик").into(), text, danger: true, then: ConfirmThen::Recycle(paths) }),
            _ => self.run_op(FileOp::Recycle, paths, None),
        }
    }

    /// Puts an operation into the queue — without checks and without asking (`run_op` does that).
    pub(super) fn submit_op(&mut self, op: FileOp, paths: Vec<PathBuf>, dest: Option<PathBuf>) {
        let what = if paths.len() == 1 {
            crate::tr!("«{}»", paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        } else {
            plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))
        };
        let to = dest
            .as_ref()
            .map(|d| format!(" → {}", crate::tr!("«{}»", d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.display().to_string()))))
            .unwrap_or_default();
        let detail = crate::jobs::detail(&paths, dest.as_deref());
        match (op, dest) {
            (FileOp::Copy, Some(d)) => self.jobs.submit_d(crate::tr!("Копіювання: {what}{to}", what, to), detail, copy_job(paths, d)),
            (FileOp::Move, Some(d)) => self.jobs.submit_d(crate::tr!("Переміщення: {what}{to}", what, to), detail, move_job(paths, d)),
            (FileOp::Recycle, _) => self.jobs.submit_d(crate::tr!("У Кошик: {what}", what), detail, move || {
                let since = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
                let gone_from: Vec<PathBuf> = paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).cloned().collect();
                let r = crate::copier::delete(&paths, false);
                // only what is in the bin now: a drive without one deletes for good
                let there = crate::recycle::deleted_since(since);
                let back: Vec<PathBuf> = paths.into_iter().filter(|p| there.iter().any(|i| i.orig == *p)).collect();
                let away: Vec<PathBuf> = gone_from.iter().filter(|p| !back.contains(p) && std::fs::symlink_metadata(p).is_err()).cloned().collect();
                let mut steps = Vec::new();
                if !back.is_empty() {
                    steps.push(Undo::Restore(back, since));
                }
                if !away.is_empty() {
                    steps.push(Undo::Gone(away));
                }
                let undo = if steps.len() > 1 { Some(Undo::Steps(steps)) } else { steps.pop() };
                if r.is_err() {
                    *crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()) = undo.clone();
                }
                r.map(|_| undo)
            }),
            (FileOp::Delete, _) => self.jobs.submit_d(crate::tr!("Видалення назавжди: {what}", what), detail, move || {
                let had: Vec<PathBuf> = paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).cloned().collect();
                let r = crate::copier::delete(&paths, true);
                let gone: Vec<PathBuf> = had.into_iter().filter(|p| std::fs::symlink_metadata(p).is_err()).collect();
                let undo = (!gone.is_empty()).then_some(Undo::Gone(gone));
                if r.is_err() {
                    *crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()) = undo.clone();
                }
                r.map(|_| undo)
            }),
            // a copy to nowhere
            (FileOp::Copy | FileOp::Move, None) => {}
        }
    }

    pub(super) fn submit_dialog(&mut self) {
        let bad = |t: &str| t.is_empty() || t.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
        match self.dialog.take() {
            Some(Dialog::Rename { path, text, .. }) => {
                if !self.rename_asked(path.clone(), text.clone()) {
                    self.dialog = Some(Dialog::Rename { path, text, first: true });
                }
            }
            Some(Dialog::SelectPattern { text, deselect, .. }) => self.select_pattern(&text, deselect),
            Some(Dialog::TabLabel { pane, idx, text, .. }) => {
                if let Some(t) = self.panes[pane].tabs.get_mut(idx) {
                    let v = text.trim().to_string();
                    t.label = if v == t.loc.title() { String::new() } else { v };
                }
                self.save_config();
            }
            Some(Dialog::TabGroupName { pane, text, .. }) => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.status(crate::i18n::t("Назва не може бути порожньою"));
                    self.dialog = Some(Dialog::TabGroupName { pane, text, first: true });
                    return;
                }
                let p = &self.panes[pane];
                let g = crate::config::TabGroup {
                    name: name.clone(),
                    tabs: p.tabs.iter().map(|t| t.loc.to_config()).collect(),
                    active: p.active,
                    tab_fmts: tab_fmts(p),
                    tab_meta: tab_meta(p),
                };
                self.tab_groups.retain(|x| x.name != name);
                self.tab_groups.push(g);
                self.save_config();
                self.status(crate::tr!("Групу вкладок «{name}» збережено", name));
            }
            Some(Dialog::LayoutName { text, .. }) => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.status(crate::i18n::t("Назва не може бути порожньою"));
                    self.dialog = Some(Dialog::LayoutName { text, first: true });
                    return;
                }
                let tabs = |p: &Pane| p.tabs.iter().map(|t| t.loc.to_config()).collect::<Vec<_>>();
                let l = crate::config::LayoutSave {
                    name: name.clone(),
                    tabs: [tabs(&self.panes[0]), tabs(&self.panes[1])],
                    active_tab: [self.panes[0].active, self.panes[1].active],
                    active: self.active,
                    dual: self.dual,
                    tree: self.show_tree,
                    viewer: self.show_viewer,
                    tab_fmts: [tab_fmts(&self.panes[0]), tab_fmts(&self.panes[1])],
            tab_meta: [tab_meta(&self.panes[0]), tab_meta(&self.panes[1])],
                };
                self.layouts.retain(|x| x.name != name);
                self.layouts.push(l);
                self.save_config();
                self.status(crate::tr!("Розкладку «{name}» збережено", name));
            }
            Some(Dialog::ZipName { text, files, dir, .. }) => {
                let mut t = text.trim().to_string();
                let lower = t.to_lowercase();
                let seven = crate::archive::seven_available() && [".7z", ".tar", ".wim"].iter().any(|x| lower.ends_with(x));
                if !lower.ends_with(".zip") && !seven {
                    t.push_str(".zip");
                }
                let out = dir.join(&t);
                if !bad(text.trim()) && !self.answers(&out) {
                    self.dialog = Some(Dialog::ZipName { text, first: true, files, dir });
                    return;
                }
                if bad(text.trim()) || win::stands(&out) != Some(win::Kind::Nothing) {
                    self.status(if bad(text.trim()) { crate::i18n::t("Назва не може бути порожньою чи містити \\ / : * ? \" < > |").to_string() } else { crate::tr!("«{}» уже є в цій теці", t) });
                    self.dialog = Some(Dialog::ZipName { text, first: true, files, dir });
                    return;
                }
                self.jobs.submit(crate::tr!("Стиснення в «{t}»", t), move || crate::archive::create(&files, &out));
            }
            Some(Dialog::CollectionName { text, first: _, add, rename }) => {
                let t = text.trim().to_string();
                let taken = self.collections.iter().any(|c| c.name == t) && rename.as_deref() != Some(t.as_str());
                if t.is_empty() || taken {
                    self.status(if taken { crate::i18n::t("Колекція з такою назвою вже є") } else { crate::i18n::t("Назва не може бути порожньою") });
                    self.dialog = Some(Dialog::CollectionName { text, first: true, add, rename });
                    return;
                }
                match rename {
                    Some(old) => {
                        if let Some(c) = self.collections.iter_mut().find(|c| c.name == old) {
                            c.name = t.clone();
                        }
                        for pane in &mut self.panes {
                            for tab in &mut pane.tabs {
                                if tab.loc == Loc::Collection(old.clone()) {
                                    tab.loc = Loc::Collection(t.clone());
                                    tab.loaded = false;
                                }
                            }
                        }
                    }
                    None => {
                        let paths = add.iter().map(|f| f.to_string_lossy().into_owned()).collect();
                        self.collections.push(crate::config::Collection { name: t.clone(), paths });
                        let p = self.active;
                        self.actions.push(Action::NewTab(p, Loc::Collection(t)));
                    }
                }
                self.save_config();
            }
            Some(Dialog::NewFolder { dir, text, first: _ }) => {
                let t = text.trim().to_string();
                if bad(&t) {
                    self.status(crate::i18n::t("Назва не може бути порожньою чи містити \\ / : * ? \" < > |"));
                    self.dialog = Some(Dialog::NewFolder { dir, text, first: true });
                    return;
                }
                if crate::ftp::is_ftp_path(&dir) {
                    self.jobs.submit_net(crate::tr!("Нова тека «{t}» на сервері", t), move || crate::ftp::mkdir(&dir, &t).map(|_| None));
                    return;
                }
                if !self.answers(&dir) {
                    self.dialog = Some(Dialog::NewFolder { dir, text, first: true });
                    return;
                }
                let new = dir.join(&t);
                match std::fs::create_dir(&new) {
                    Ok(()) => {
                        self.jobs.record(crate::tr!("Нова тека «{t}»", t), Some(Undo::Recycle(vec![new.clone()])));
                        self.select_new(new)
                    }
                    // the dialog stays with the name and says what is wrong
                    Err(e) => {
                        self.status(if new.exists() { crate::tr!("«{}» уже є в цій теці", t) } else { crate::tr!("Не вдалося створити теку: {}", io_err(&e)) });
                        self.dialog = Some(Dialog::NewFolder { dir, text, first: true });
                    }
                }
            }
            Some(Dialog::NewFile { dir, text, first: _ }) => {
                let t = text.trim().to_string();
                if bad(&t) || self.has_name(&t) {
                    self.status(if bad(&t) { crate::i18n::t("Назва не може бути порожньою чи містити \\ / : * ? \" < > |").to_string() } else { crate::tr!("«{}» уже є в цій теці", t) });
                    self.dialog = Some(Dialog::NewFile { dir, text, first: true });
                    return;
                }
                self.jobs.submit_net(crate::tr!("Створення «{}» на сервері", t), move || crate::ftp::new_file(&dir, &t).map(|_| None));
            }
            Some(Dialog::FtpConnect { proto, host, path, book, edit, .. }) if proto >= 4 => {
                // cloud storage: the “host” of the address is the name of the account
                let scheme = crate::ftp::SCHEMES[(proto as usize).min(6)].0;
                let mut acc: String = host.trim().chars().map(|c| if "/\\:@?#".contains(c) { '-' } else { c }).collect();
                if acc.is_empty() {
                    acc = crate::i18n::t("особистий").into();
                }
                let path = if path.trim().starts_with('/') { path.trim().to_string() } else { format!("/{}", path.trim()) };
                let url = format!("{scheme}://{acc}{}", if path == "/" { "" } else { path.as_str() });
                if let Some(i) = edit {
                    self.save_site(i, url);
                    return;
                }
                if book && !self.ftp_sites.iter().any(|s| s.url == url) {
                    let kind = crate::ftp::kind_label(&url);
                    self.ftp_sites.push(crate::config::FtpSite { name: format!("{kind}: {acc}"), url: url.clone() });
                    self.save_config();
                }
                let p = self.active;
                self.actions.push(Action::GoPath(p, url));
            }
            Some(Dialog::CloudLogin { base }) => {
                let kind = crate::ftp::kind_label(&base);
                self.jobs.submit_net(crate::tr!("Вхід у {kind}", kind), move || crate::cloud::login(&base).map(|_| None));
                self.status(crate::tr!("Відкрито сторінку входу {kind} у браузері — увійдіть там", kind));
            }
            Some(Dialog::FtpConnect { proto, host, port, user, pass, path, save, book, edit, .. }) => {
                // the “Server” field also accepts a full address “ftp://name@server:port/folder” (0.44.5)
                let f = crate::ftp::host_field(&host);
                let no_port = !port.trim().is_empty() && port.trim().parse::<u16>().is_err();
                let no_port = no_port || f.host.contains(':');
                if f.host.is_empty() || no_port {
                    self.status(if no_port { crate::i18n::t("Порт має бути числом") } else { crate::i18n::t("Вкажіть сервер") });
                    self.dialog = Some(Dialog::FtpConnect { proto, host, port, user, pass, path, save, book, first: true, edit });
                    return;
                }
                let host = f.host;
                let proto = f.proto.unwrap_or(proto);
                let user = if user.trim().is_empty() || user.trim() == "anonymous" { f.user.unwrap_or(user) } else { user };
                let port = if port.trim().is_empty() { f.port.unwrap_or(port) } else { port };
                let path = if path.trim().is_empty() || path.trim() == "/" { f.path.unwrap_or(path) } else { path };
                let scheme = crate::ftp::SCHEMES[(proto as usize).min(3)].0;
                let user = user.trim();
                let auth = if user.is_empty() { String::new() } else { format!("{user}@") };
                let port = port.trim();
                let port = if port.is_empty() { String::new() } else { format!(":{port}") };
                let path = if path.trim().starts_with('/') { path.trim().to_string() } else { format!("/{}", path.trim()) };
                let url = format!("{scheme}://{auth}{host}{port}{path}");
                if let Some((site, _, _)) = crate::ftp::parse(&url) {
                    if !pass.is_empty() {
                        crate::ftp::remember_password(&site.base, &pass, save);
                    }
                    if let Some(i) = edit {
                        self.save_site(i, url);
                        return;
                    }
                    if book && !self.ftp_sites.iter().any(|s| s.url == url) {
                        self.ftp_sites.push(crate::config::FtpSite { name: format!("{auth}{host}"), url: url.clone() });
                        self.save_config();
                    }
                }
                let p = self.active;
                self.actions.push(Action::GoPath(p, url));
            }
            Some(Dialog::AddressBook) => {}
            Some(Dialog::Format(i, f)) => {
                let f = *f;
                self.change_fmt(i, move |x| *x = f);
            }
            Some(Dialog::CopyFilter(sel, dest, f)) => {
                let mv = f.mv;
                let to = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dest.display().to_string());
                self.jobs.submit(crate::tr!("{} з фільтром → «{to}»", if mv { crate::i18n::t("Переміщення") } else { crate::i18n::t("Копіювання") }, to), move || {
                    let (items, unread) = f.collect(&sel, &dest)?;
                    // the folders made on the way: the undo took the files back and left them empty
                    let mut made: Vec<PathBuf> = Vec::new();
                    for d in items.iter().filter(|_| mv).flat_map(|(_, to)| to.ancestors().take_while(|a| *a != dest.as_path() && a.starts_with(&dest))) {
                        if !made.iter().any(|m| m == d) && win::gone(d) {
                            made.push(d.to_path_buf());
                        }
                    }
                    let add = |u: Undo| if made.is_empty() { u } else { Undo::Steps(vec![u, Undo::Empty(made)]) };
                    let r = crate::copyfilter::run(items, mv, unread);
                    if r.is_err() {
                        let mut part = crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner());
                        *part = part.take().map(add);
                        return r;
                    }
                    r.map(|u| u.map(add))
                });
            }
            Some(Dialog::Convert(files, c)) if c.suffix.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) => {
                self.status(crate::i18n::t("Назва не може бути порожньою чи містити \\ / : * ? \" < > |"));
                self.dialog = Some(Dialog::Convert(files, c));
            }
            Some(Dialog::Convert(files, c)) => {
                let dest = if c.to_other { self.cur_dir(1 - self.active).filter(|_| self.dual) } else { None };
                let o = crate::imaging::ConvOpts {
                    fmt: c.fmt,
                    quality: c.quality,
                    max_side: if c.resize == 1 { c.max_side } else { 0 },
                    percent: if c.resize == 2 { c.percent } else { 100 },
                    rotate: c.rotate,
                    dest,
                    suffix: c.suffix.clone(),
                };
                let what = plural(files.len(), crate::i18n::t("зображення"), crate::i18n::t("зображення"), crate::i18n::t("зображень"));
                self.jobs.submit(crate::tr!("Перетворення: {what}", what), move || {
                    let (mut made, mut from) = (Vec::new(), Vec::new());
                    let mut errs = Vec::new();
                    for f in &files {
                        match crate::imaging::convert(f, &o) {
                            Ok(p) => {
                                from.push(crate::jobs::Source { made: p.clone(), src: f.clone(), same: false });
                                made.push(p);
                            }
                            Err(e) => errs.push(e),
                        }
                    }
                    if !errs.is_empty() {
                        return Err(errs.join("; "));
                    }
                    Ok((!made.is_empty()).then_some(Undo::Copies { made, from }))
                });
            }
            Some(Dialog::SelectAdvanced(c)) => {
                let num = |t: &str| t.trim().replace(',', ".").parse::<f64>().ok();
                if [&c.min_mb, &c.max_mb, &c.newer_days, &c.older_days].iter().any(|t| !t.trim().is_empty() && num(t).is_none_or(|v| !(v >= 0.0))) {
                    self.status(crate::i18n::t("Розмір і дні мають бути числами"));
                    self.dialog = Some(Dialog::SelectAdvanced(c));
                    return;
                }
                let (min, max) = (num(&c.min_mb).map(|v| (v * 1048576.0) as u64), num(&c.max_mb).map(|v| (v * 1048576.0) as u64));
                let days = |t: &str| num(t).map(crate::model::days_ago);
                let (newer, older) = (days(&c.newer_days), days(&c.older_days));
                let pats: Vec<String> = c.pattern.split(';').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
                let p = self.active;
                let tab = self.tab_mut(p);
                let hits: Vec<PathBuf> = tab
                    .view_paths()
                    .filter(|e| match c.kind {
                        1 => !e.is_dir,
                        2 => e.is_dir,
                        _ => true,
                    })
                    .filter(|e| {
                        let n = e.name.to_lowercase();
                        pats.is_empty() || pats.iter().any(|pt| if pt.contains(['*', '?']) { wild_match(&n, pt) } else { n.contains(pt.as_str()) })
                    })
                    // (a file of a silent server has no size yet: 0 is not its size)
                    .filter(|e| (min.is_none() && max.is_none()) || e.attrs & crate::model::ATTR_UNKNOWN == 0)
                    .filter(|e| (min.is_none() && max.is_none()) || (!e.is_dir && min.is_none_or(|m| e.size >= m) && max.is_none_or(|m| e.size <= m)))
                    .filter(|e| newer.is_none_or(|t| e.modified.is_some_and(|m| m >= t)))
                    .filter(|e| older.is_none_or(|t| e.modified.is_some_and(|m| m < t)))
                    .filter(|e| (!c.hidden || e.attrs & 0x2 != 0) && (!c.readonly || e.attrs & 0x1 != 0) && (!c.system || e.attrs & 0x4 != 0) && (!c.archive || e.attrs & 0x20 != 0))
                    .map(|e| e.path.clone())
                    .collect();
                let n = hits.len();
                for h in hits {
                    if c.deselect {
                        tab.selected.remove(&h);
                    } else {
                        tab.selected.insert(h);
                    }
                }
                self.status(format!("{}: {}", if c.deselect { crate::i18n::t("Знято виділення") } else { crate::i18n::t("Виділено") }, plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
            }
            Some(Dialog::HostKey { base, fp }) => {
                if let Some((site, _, _)) = crate::ftp::parse(&base) {
                    self.jobs.submit_net(crate::tr!("Довіра серверу {}", site.host), move || crate::sftp::trust(&site, &fp).map(|_| None));
                }
            }
            Some(Dialog::ArcKey { arc, file, text, then, .. }) => {
                let (a, t, f) = (arc.clone(), text.clone(), file.clone());
                let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let s = stop.clone();
                self.arc_try = Some((win::Late::read(move || crate::arckey::try_key(&a, &t, f.as_deref(), &s)), arc.clone(), stop));
                self.dialog = Some(Dialog::ArcKey { arc, file, text, first: false, then, busy: true, wrong: None });
            }
            Some(Dialog::FtpPassword { base, text, save, .. }) => {
                crate::ftp::remember_password(&base, &text, save);
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        if matches!(&t.loc, Loc::Ftp(b, _) if *b == base) {
                            t.loaded = false;
                        }
                    }
                }
            }
            other => self.dialog = other.filter(|_| false),
        }
    }

    pub(super) fn reload_all(&mut self) {
        for pane in all_panes!(self) {
            for t in &mut pane.tabs {
                t.loaded = false;
            }
        }
        self.tree.clear();
        for w in self.wins.iter_mut().chain(self.parked.iter_mut()) {
            w.tree.clear();
        }
    }

    /// A file or folder made by “New ▸” of the Windows menu: into the log (with undo), selected, and its name can be typed
    /// at once.
    pub(super) fn made_by_menu(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.jobs.record(crate::tr!("Створено «{}»", name), Some(Undo::Recycle(vec![path.clone()])));
        self.select_new(path.clone());
        let t = self.tab_mut(self.active);
        if t.fmt.view == ViewMode::Details {
            t.rename = Some(InlineRename { path, text: name, first: true });
        } else {
            self.dialog = Some(Dialog::Rename { path, text: name, first: true });
        }
    }

    /// Whether the active tab shows an item of this name.
    pub(super) fn has_name(&self, name: &str) -> bool {
        let n = name.to_lowercase();
        self.tab(self.active).entries.iter().any(|e| e.name.to_lowercase() == n)
    }

    pub(super) fn select_new(&mut self, path: PathBuf) {
        let tab = self.tab_mut(self.active);
        tab.selected = [path.clone()].into();
        tab.anchor = Some(path.clone());
        tab.cursor = Some(path);
        tab.loaded = false;
        tab.scroll_to_cursor = true;
        self.tree.clear();
    }

    // ------------------------------------------------------------ interface
}

/// “name” or “N items” and “ → «folder»” for the question before copying/moving.
fn op_words(paths: &[PathBuf], d: &Path) -> (String, String) {
    let what = if paths.len() == 1 {
        crate::tr!("«{}»", paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| paths[0].display().to_string()))
    } else {
        plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))
    };
    let to = format!(" → {}", crate::tr!("«{}»", d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.display().to_string())));
    (what, to)
}
