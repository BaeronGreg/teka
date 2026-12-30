//! The bottom search panel and showing the results. A part of `impl App` moved out of app.rs (0.31).

use super::*;

impl App {
    /// Where to search for the pane `p`: the open folder; “This PC” — all local drives; search results — the same
    /// folders.
    pub(super) fn search_roots(&self, p: usize) -> Vec<PathBuf> {
        match (&self.tab(p).loc, self.cur_dir(p)) {
            (Loc::Search(s, _), _) if !s.flat => s.roots().cloned().collect(),
            (_, Some(d)) => vec![d],
            (Loc::ThisPc, None) => self.drives.iter().filter(|d| d.kind != crate::win::DriveKind::Network && d.total > 0).map(|d| d.root.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// The search panel at the bottom of the window.
    pub(super) fn find_panel(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.active;
        let t = self.tab(p);
        let status = match &t.loc {
            Loc::Search(..) => t.search.as_ref().map(|s| {
                let mut text = crate::tr!("знайдено {}", t.entries.len());
                if s.running {
                    text = crate::tr!("{text}, переглянуто тек: {}", text, s.dirs);
                }
                if s.stopped {
                    text = format!("{text} · {}", crate::i18n::t("пошук зупинено"));
                }
                if let Some(e) = &s.error {
                    text = format!("{text} · {e}");
                }
                (s.running, text)
            }),
            Loc::Collection(n) if self.coll_jobs.values().any(|(_, c)| c == n) => Some((true, crate::tr!("до колекції додано {}", t.entries.len()))),
            _ => None,
        };
        let cx = FindCx {
            cur: self.search_roots(p),
            other: if self.dual { self.cur_dir(1 - p) } else { None },
            status,
            can_refine: !t.entries.is_empty(),
            filters: self.filters.clone(),
            tabs: {
                let busy = self.jobs.busy();
                let mut v = vec![crate::i18n::t("🔎 Пошук").to_string(), if busy > 0 { crate::tr!("📜 Журнал ({busy})", busy) } else { crate::i18n::t("📜 Журнал").to_string() }];
                if self.sync.as_ref().is_some_and(|w| w.docked) {
                    v.push(crate::i18n::t("🔄 Синхронізація").into());
                }
                v
            },
        };
        let mut jout = None;
        let mut sout = None;
        let mut tf = false;
        let mut out = None;
        let frame = Frame::side_top_panel(&ctx.global_style()).fill(crate::theme::pal().side).inner_margin(egui::Margin::symmetric(8, 6));
        if self.find.collapsed {
            egui::Panel::bottom("find-panel-min").resizable(false).frame(frame).show(root, |ui| {
                out = self.find.ui(ui, &cx, &mut tf);
            });
        } else {
            // the files stay in sight, whatever height was saved
            let shown_most = (root.available_height() - 240.0).clamp(120.0, 600.0);
            let r = egui::Panel::bottom("find-panel")
                .resizable(true)
                .default_size(self.find_height.clamp(120.0, shown_most))
                .size_range(120.0..=shown_most)
                .frame(frame)
                .show(root, |ui| {
                    out = self.find.ui(ui, &cx, &mut tf);
                    if !self.find.collapsed {
                        match self.find.tab {
                            1 => {
                                ui.separator();
                                jout = self.jobs.body(ui, &mut tf);
                            }
                            2 => {
                                if let Some(w) = self.sync.as_mut().filter(|w| w.docked) {
                                    ui.separator();
                                    sout = w.panel(ui, ctx);
                                    tf |= ctx.text_edit_focused();
                                }
                            }
                            _ => {}
                        }
                    }
                });
            // the height is remembered only after dragging the border (not while expanding or on the first frame)
            let h = r.response.rect.height();
            if ctx.input(|i| i.pointer.any_down()) {
                if (h - self.find_height.clamp(120.0, shown_most)).abs() > 1.0 {
                    self.find_resize = Some(h);
                }
            } else if let Some(h) = self.find_resize.take() {
                self.find_height = h;
                self.save_config();
            }
        }
        self.text_focus |= tf;
        if tf && esc_closes(ctx) {
            out = Some(FindOut::Close);
        }
        match jout {
            Some(JobsOut::Undo(i)) => self.undo_entry(i, false),
            Some(JobsOut::Status(m)) => self.status(m),
            None => {}
        }
        if let Some(o) = sout {
            self.sync_out(o);
        }
        match out {
            Some(FindOut::Find(spec, o, coll, clear)) => self.find_results(spec, o, coll, clear, false, ctx),
            Some(FindOut::Refine(spec, o, coll, clear)) => self.find_results(spec, o, coll, clear, true, ctx),
            Some(FindOut::Stop) => {
                if let Loc::Search(_, id) = &self.tab(p).loc {
                    if let Some(j) = self.searches.get(id) {
                        j.cancel();
                    }
                }
                for (j, _) in self.coll_jobs.values() {
                    j.cancel();
                }
            }
            Some(FindOut::Close) => {
                self.find_open = false;
                self.save_config();
            }
            Some(FindOut::Save) => self.save_config(),
            Some(FindOut::SaveFilter(f)) => {
                let name = f.name.clone();
                match self.filters.iter_mut().find(|x| x.name == f.name) {
                    // keep the label of the existing filter
                    Some(x) => {
                        let l = x.label;
                        *x = f;
                        x.label = l;
                    }
                    None => self.filters.push(f),
                }
                self.save_config();
                self.status(crate::tr!("Фільтр «{name}» збережено в бібліотеці", name));
            }
            Some(FindOut::OpenLibrary) => self.filter_win = Some(crate::filters::FilterWin::new(self.filters.clone())),
            None => {}
        }
    }

    /// Start a search from the panel and show the results where chosen.
    pub(super) fn find_results(&mut self, mut spec: SearchSpec, out: Output, coll: String, clear: bool, refine: bool, ctx: &egui::Context) {
        let p = self.active;
        if spec.filter.is_some() {
            spec.labels = std::sync::Arc::new(self.labels.clone());
            spec.statuses = std::sync::Arc::new(self.status_marks.clone());
        }
        if refine {
            spec.within = self.tab(p).entries.iter().filter(|e| e.depth == 0).map(|e| e.path.clone()).collect();
        }
        let id = self.next_search;
        self.next_search += 1;
        if out == Output::Collection {
            let name = if coll.is_empty() { crate::i18n::t("Результати пошуку").to_string() } else { coll };
            match self.collections.iter_mut().find(|c| c.name == name) {
                Some(c) if clear => c.paths.clear(),
                Some(_) => {}
                None => self.collections.push(crate::config::Collection { name: name.clone(), paths: Vec::new() }),
            }
            self.coll_jobs.retain(|_, (_, n)| n != &name);
            self.coll_jobs.insert(id, (SearchJob::start(spec, ctx.clone()), name.clone()));
            let loc = Loc::Collection(name);
            let pane = &mut self.panes[p];
            if let Some(i) = pane.tabs.iter().position(|t| t.loc == loc) {
                pane.active = i;
                pane.tabs[i].loaded = false;
            } else {
                let fmt = self.formats.default.clone();
                let pane = &mut self.panes[p];
                pane.tabs.push(Tab::new(loc, fmt));
                pane.active = pane.tabs.len() - 1;
            }
            self.save_config();
            return;
        }
        let target = if out == Output::Dest {
            self.dual = true;
            1 - p
        } else {
            p
        };
        let loc = Loc::Search(Box::new(spec), id);
        let tab = self.panes[target].tab();
        let replace = clear && out != Output::NewTab && !tab.locked;
        if replace {
            let fmt = search_format(self.formats.default.clone());
            let t = self.panes[target].tab_mut();
            if !matches!(t.loc, Loc::Search(..)) {
                t.fmt = fmt;
            }
            t.navigate(loc);
            t.fmt_pending = false;
        } else {
            let fmt = search_format(self.formats.default.clone());
            let mut tab = Tab::new(loc, fmt);
            tab.fmt_pending = false;
            // from the results to a folder: the columns of that tab, not those of a search
            tab.sticky = self.panes[target].tab().sticky.clone();
            let pane = &mut self.panes[target];
            pane.tabs.push(tab);
            pane.active = pane.tabs.len() - 1;
        }
    }
}
