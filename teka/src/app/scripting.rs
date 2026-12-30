//! Scripts: running steps, substitutions, conditions, Rhai. A part of `impl App` moved out of app.rs (0.31).

use super::*;

impl App {
    /// Run the steps of a script; after a move — wait until the folder is loaded.
    pub(super) fn run_script(&mut self, ctx: &egui::Context) {
        use crate::script::{Side, Step};
        while !self.script.is_empty() {
            // the @confirm question is still open — the script waits for the answer
            if matches!(self.dialog, Some(Dialog::Confirm { .. })) {
                return;
            }
            if self.visible_panes().into_iter().any(|p| !self.tab(p).loaded) {
                ctx.request_repaint();
                return;
            }
            let step = self.script.pop_front().unwrap();
            let p = self.active;
            // flow control
            let running = self.script_if.iter().all(|(par, c, el)| *par && (*c != *el));
            if step == Step::ForEach {
                // the body of the loop goes up to @next; it is repeated for every selected item
                let mut body = Vec::new();
                while let Some(x) = self.script.pop_front() {
                    if x == Step::Next {
                        break;
                    }
                    body.push(x);
                }
                if running {
                    let items = self.sel();
                    let mut expanded = Vec::new();
                    for it in &items {
                        expanded.push(Step::Item(it.clone()));
                        expanded.extend(body.iter().cloned());
                    }
                    expanded.push(Step::Item(PathBuf::new()));
                    for x in expanded.into_iter().rev() {
                        self.script.push_front(x);
                    }
                    if items.is_empty() {
                        self.status(crate::i18n::t("Сценарій: @foreach — нічого не виділено"));
                    }
                }
                continue;
            }
            if let Step::Item(it) = &step {
                self.script_item = (!it.as_os_str().is_empty()).then(|| it.clone());
                continue;
            }
            match &step {
                Step::If(c) => {
                    // neither branch is right when nobody knows. (A stick that is not plugged in is an answer: it does not exist)
                    let file = self.script_subst(c.trim());
                    let file = file.trim_start_matches('!').trim().strip_prefix("exists ").map(|f| win::expand_env(f.trim())).filter(|_| running);
                    let silent = |f: &String| {
                        let q = PathBuf::from(f);
                        // (a server that says an error at once has not answered either)
                        win::is_slow_path(&q) && win::quick_in(Path::new(f), win::ANSWER_WAIT, move || win::kind_of(&q).is_none() && win::is_net_path(&q)).unwrap_or(true)
                    };
                    if let Some(f) = file.filter(silent) {
                        self.status(crate::tr!("«{}» не відповідає", f));
                        self.script.clear();
                        self.script_if.clear();
                        self.script_item = None;
                        break;
                    }
                    let v = running && self.script_cond(c);
                    self.script_if.push((running, v, false));
                    continue;
                }
                Step::Else => {
                    if let Some(top) = self.script_if.last_mut() {
                        top.2 = true;
                    }
                    continue;
                }
                Step::EndIf => {
                    self.script_if.pop();
                    continue;
                }
                _ if !running => continue,
                _ => {}
            }
            let navigates = matches!(step, Step::Go(_) | Step::NewTab(_) | Step::Cmd("up" | "back" | "forward" | "new_tab" | "refresh"));
            match step {
                Step::Go(s) => {
                    let s = self.script_subst(&s);
                    self.apply(Action::GoPath(p, s), ctx);
                }
                Step::NewTab(s) => {
                    let loc = if s.is_empty() { self.tab(p).loc.clone() } else { Loc::Dir(PathBuf::from(win::expand_env(&self.script_subst(&s)))) };
                    self.apply(Action::NewTab(p, loc), ctx);
                }
                Step::Pane(side) => {
                    let i = match side {
                        Side::Left => 0,
                        Side::Right => 1,
                        Side::Other => 1 - p,
                    };
                    if i == 1 && !self.dual {
                        self.apply(Action::ToggleDual, ctx);
                    }
                    self.apply(Action::Activate(i), ctx);
                }
                Step::Select(pat, de) => self.select_pattern(&pat, de),
                Step::SelectAll => self.apply(Action::SelectAll, ctx),
                Step::Clear => self.apply(Action::ClearSelection, ctx),
                Step::Transfer(dest, mv) => {
                    let paths = self.sel();
                    let dest = PathBuf::from(win::expand_env(&self.script_subst(&dest)));
                    if paths.is_empty() {
                        self.status(crate::i18n::t("Сценарій: нічого не вибрано для копіювання"));
                    } else {
                        self.apply(Action::Transfer { paths, dest, mv }, ctx);
                    }
                }
                Step::Filter(f) => {
                    let f = self.script_subst(&f);
                    // the list is made anew at once: only the words in the status bar changed until the folder was read again
                    self.apply(Action::QuickFilter(f), ctx);
                }
                Step::Run(prog, args) => {
                    let c = crate::system::CustomCmd { label: prog.clone(), program: prog, args: crate::system::put_arg(&args, "{other}", &self.other_dir_quoted(), &self.other_dir_bare()), ..Default::default() };
                    let (sel, dir) = (self.sel(), self.cur_dir(p));
                    if let Err(e) = crate::system::run_custom(&c, &sel, dir.as_deref()) {
                        self.status(e);
                        self.script.clear();
                    }
                }
                Step::Status(t) => {
                    let t = self.script_subst(&t);
                    self.status(t);
                }
                Step::Cmd(id) => {
                    if let Some(a) = self.command(id) {
                        self.apply(a, ctx);
                    }
                }
                Step::Set(k, v) => {
                    let v = self.script_subst(&v);
                    self.script_vars.insert(k, v);
                }
                Step::Confirm(t) => {
                    let t = self.script_subst(&t);
                    self.dialog = Some(Dialog::Confirm { title: crate::i18n::t("Сценарій").into(), text: t, danger: false, then: ConfirmThen::Script });
                    ctx.request_repaint();
                    return;
                }
                Step::SelectWhere(x) => {
                    let x = self.script_subst(&x);
                    match crate::evalcol::compile(&x) {
                        Ok(c) => {
                            let tab = self.tab_mut(p);
                            let hits: Vec<PathBuf> = tab.view_paths().filter(|e| c.eval(e).truthy()).map(|e| e.path.clone()).collect();
                            let n = hits.len();
                            tab.selected.extend(hits);
                            self.status(crate::tr!("Виділено: {}", plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                        }
                        Err(e) => {
                            self.status(crate::tr!("Сценарій, @selectwhere: {e}", e));
                            self.script.clear();
                        }
                    }
                }
                Step::Rename(n) => {
                    let target = self.script_item.clone().or_else(|| self.sel().first().cloned());
                    let name = self.script_subst(&n);
                    match target {
                        Some(t) if !name.trim().is_empty() && !name.contains('⚠') => {
                            self.rename_one(t, name);
                        }
                        Some(_) => self.status(crate::tr!("Сценарій, @rename: неправильна назва «{name}»", name)),
                        None => self.status(crate::i18n::t("Сценарій, @rename: нічого не вибрано")),
                    }
                }
                Step::SelectPaths(v) => {
                    let tab = self.tab_mut(p);
                    let n = v.iter().filter(|x| tab.entries.iter().any(|e| &e.path == *x)).count();
                    tab.selected.extend(v);
                    self.status(crate::tr!("Виділено: {}", plural(n, crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                }
                Step::TransferPaths(paths, dest, mv) => {
                    if paths.is_empty() {
                        self.status(crate::i18n::t("Сценарій: нічого копіювати"));
                    } else {
                        self.apply(Action::Transfer { paths, dest, mv }, ctx);
                    }
                }
                Step::RenamePath(t, name) => {
                    if name.trim().is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                        self.status(crate::tr!("Сценарій, rename: неправильна назва «{name}»", name));
                    } else {
                        self.rename_one(t, name);
                    }
                }
                Step::Recycle(paths) => self.recycle_now(paths),
                // it is there already: nothing was made, so there is nothing to undo
                Step::MkDir(d) if win::stands(&d).is_none() => self.status(crate::tr!("«{}» не відповідає", d.display())),
                Step::MkDir(d) if d.is_dir() => {}
                Step::MkDir(d) => match std::fs::create_dir_all(&d) {
                    Ok(()) => {
                        let n = d.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                        self.jobs.record(crate::tr!("Нова тека «{n}»", n), Some(Undo::Recycle(vec![d])));
                    }
                    Err(e) => self.status(crate::tr!("Сценарій, mkdir: {}", io_err(&e))),
                },
                Step::If(_) | Step::Else | Step::EndIf | Step::ForEach | Step::Next | Step::Item(_) => {}
            }
            if navigates {
                ctx.request_repaint();
                return;
            }
        }
    }

    /// Substitutions for paths in a script (without quotes): {dir} {other} {name}.
    pub(super) fn script_subst(&self, s: &str) -> String {
        let p = self.active;
        let dir = self.cur_dir(p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let other = self.cur_dir(1 - p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let name = self.sel().first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let item = self.script_item.clone().or_else(|| self.tab(p).cursor.clone().or_else(|| self.sel().first().cloned()));
        let (item_path, item_name) = match &item {
            Some(i) => (i.to_string_lossy().into_owned(), i.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
            None => Default::default(),
        };
        let mut out = s.replace("{dir}", &dir).replace("{other}", &other).replace("{name}", &name).replace("{item}", &item_path).replace("{item_name}", &item_name);
        for (k, v) in &self.script_vars {
            out = out.replace(&format!("{{${k}}}"), v);
        }
        if out.contains("{=") {
            let entry = item.as_deref().and_then(|i| self.script_entry(i));
            out = crate::script::expand_exprs(&out, &mut |x| {
                let c = crate::evalcol::compile(x)?;
                Ok(match &entry {
                    Some(e) => c.eval(e).text(),
                    None => c.eval_blank().text(),
                })
            });
        }
        out
    }

    /// An item for script expressions: from the active pane's list or straight from disk. A Rhai script (0.30): runs
    /// at once over a snapshot of the state, the actions go to the script queue.
    pub(super) fn run_rhai(&mut self, label: &str, program: &str) {
        let src = match crate::rhaiscript::source(program) {
            Ok(s) => s,
            Err(e) => return self.status(crate::tr!("«{}»: {}", label, e)),
        };
        self.run_rhai_with(label, &src, "button", Vec::new());
    }

    /// The words of a script. Several events may come at once (a tab, a folder, the selection): each keeps its line, or only the
    /// last one was ever seen.
    fn script_says(&mut self, event: &str, text: String) {
        self.said.retain(|(e, _, at)| e != event && at.elapsed().as_secs_f32() < 3.0);
        if event == "button" {
            self.said.clear();
        }
        self.said.push((event.to_string(), text, std::time::Instant::now()));
        let all: Vec<&str> = self.said.iter().map(|s| s.1.as_str()).collect();
        self.status(all.join("\n"));
    }

    pub(super) fn run_rhai_with(&mut self, label: &str, src: &str, event: &str, data: Vec<(String, rhai::Dynamic)>) {
        let p = self.active;
        let mut dir = self.cur_dir(p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let other = self.cur_dir(1 - p).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let mut selected = self.sel();
        // a button from the tree or drive menu: the node is both the selection and the folder
        if let Some(t) = self.rhai_target.take() {
            dir = t.to_string_lossy().into_owned();
            selected = vec![t];
        }
        let entries = self.tab(p).view_paths().cloned().collect();
        let snap = crate::rhaiscript::Snapshot { dir, other, selected, entries, event: event.into(), data };
        match crate::rhaiscript::run(src, snap) {
            Ok((steps, out)) => {
                if !out.is_empty() {
                    self.script_says(event, out.join(" · "));
                }
                self.script = steps.into();
                self.script_if.clear();
                self.script_item = None;
            }
            Err(e) => self.status(format!("{} (Rhai): {e}", if label.contains('«') { label.to_string() } else { crate::tr!("«{}»", label) })),
        }
    }

    pub(super) fn script_entry(&self, path: &Path) -> Option<crate::model::Entry> {
        if let Some(e) = self.tab(self.active).entries.iter().find(|e| e.path == path) {
            return Some(e.clone());
        }
        let q = path.to_path_buf();
        let md = if win::is_slow_path(path) { win::quick_in(path, win::ANSWER_WAIT, move || std::fs::metadata(q).ok()).flatten()? } else { std::fs::metadata(path).ok()? };
        let name = path.file_name()?.to_string_lossy().into_owned();
        let e = crate::model::make_entry(path.to_path_buf(), name, &md);
        Some(e)
    }

    /// The @if condition.
    pub(super) fn script_cond(&self, c: &str) -> bool {
        // “=expression” — a condition in the language of custom columns
        if let Some(x) = c.trim().strip_prefix('=') {
            let x = self.script_subst(x);
            let item = self.script_item.clone().or_else(|| self.tab(self.active).cursor.clone().or_else(|| self.sel().first().cloned()));
            let Ok(cx) = crate::evalcol::compile(&x) else { return false };
            return match item.as_deref().and_then(|i| self.script_entry(i)) {
                Some(e) => cx.eval(&e).truthy(),
                None => cx.eval_blank().truthy(),
            };
        }
        let c = self.script_subst(c.trim());
        let (neg, c) = match c.strip_prefix('!') {
            Some(r) => (true, r.trim().to_string()),
            None => (false, c),
        };
        let lower = c.to_lowercase();
        let v = if lower == "selected" {
            !self.sel().is_empty()
        } else if let Some(p) = c.strip_prefix("exists ") {
            win::there(Path::new(win::expand_env(p.trim()).as_str()))
        } else if let Some(exts) = lower.strip_prefix("ext ") {
            let sel = self.sel();
            !sel.is_empty() && sel.iter().all(|f| {
                let e = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                exts.split([',', ';', ' ']).any(|x| !x.is_empty() && x.trim_start_matches('.') == e)
            })
        } else if let Some(side) = lower.strip_prefix("pane ") {
            (side.trim() == "left") == (self.active == 0)
        } else if let Some((a, b)) = c.split_once("!=") {
            a.trim() != b.trim()
        } else if let Some((a, b)) = c.split_once("==") {
            a.trim() == b.trim()
        } else {
            !c.trim().is_empty() && c.trim() != "0"
        };
        v != neg
    }
}
