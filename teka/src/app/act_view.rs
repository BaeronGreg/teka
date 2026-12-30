//! View actions: sorting, columns, groups, folder formats, view modes, panes, menus, layouts, windows. A handler for
//! `App::apply` (0.32): returns the action back if it is not about this topic.

use super::*;

impl App {
    pub(super) fn act_view(&mut self, a: Action, ctx: &egui::Context) -> Option<Action> {
        let p = self.active;
        let _ = (p, &ctx);
        match a {
            Action::SaveManualOrder(dir, names) => {
                let key = dir.to_string_lossy().to_lowercase();
                self.manual_orders.insert(key, names.clone());
                // the same folder in other tabs — the same order
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        if t.loc.dir() == Some(dir.as_path()) && t.fmt.sort == SortKey::Manual && t.manual != names {
                            t.manual = names.clone();
                            t.resort();
                        }
                    }
                }
                self.save_config();
            }
            Action::Sort(i, SortKey::Manual) => {
                // manual sorting chosen for the first time: the current order becomes the manual one
                let t = self.panes[i].tab_mut();
                if t.manual.is_empty() {
                    t.manual = t.view.iter().map(|&x| t.entries[x].name.clone()).collect();
                }
                self.change_fmt(i, |f| {
                    f.sort = SortKey::Manual;
                    f.asc = true;
                });
                let (dir, names) = (self.panes[i].tab().loc.dir().map(Path::to_path_buf), self.panes[i].tab().manual.clone());
                if let Some(d) = dir {
                    self.manual_orders.insert(d.to_string_lossy().to_lowercase(), names);
                    self.save_config();
                }
                self.status(crate::i18n::t("Ручне сортування: перетягуйте файли в списку, порядок запам'ятається для цієї теки"));
            }
            Action::Sort(i, k) => self.change_fmt(i, |f| {
                if f.sort == k {
                    f.asc = !f.asc;
                } else {
                    f.sort = k;
                    f.asc = k.default_asc();
                }
            }),
            Action::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                for pane in &mut self.panes {
                    for t in &mut pane.tabs {
                        t.loaded = false;
                    }
                }
                self.tree.clear();
            }
            Action::ToggleDual => self.dual = !self.dual,
            Action::ToggleTree => self.show_tree = !self.show_tree,
            Action::ToggleGroup(i, label) => self.panes[i].tab_mut().toggle_group(&label),
            Action::ToggleCol(i, k) => self.change_fmt(i, |f| f.toggle_col(k)),
            Action::ToggleThumbCol(i) => self.change_fmt(i, |f| f.thumb_col = !f.thumb_col),
            Action::ReverseSort(i) => self.change_fmt(i, |f| f.asc = !f.asc),
            Action::MoveCol(i, k, to, after) => self.change_fmt(i, |f| f.move_col(k, to, after)),
            Action::SetColWidths(i, w) => self.change_fmt(i, |f| f.widths = w),
            Action::GroupOrder(i, o) => self.change_fmt(i, |f| f.group_order = o),
            Action::AllGroups(i, open) => self.panes[i].tab_mut().set_all_groups(open),
            Action::EditFormat(i) => {
                let f = self.panes[i].tab().fmt.clone();
                self.dialog = Some(Dialog::Format(i, Box::new(f)));
            }
            Action::ToggleDriveButtons => {
                self.nav.drive_buttons = !self.nav.drive_buttons;
                self.save_config();
            }
            Action::ToggleCheckboxes => {
                self.nav.checkboxes = !self.nav.checkboxes;
                self.save_config();
            }
            Action::SetGroup(i, g) => self.change_fmt(i, |f| f.group = g),
            Action::SetView(i, v) => {
                self.change_fmt(i, |f| f.view = v);
                self.tab_mut(i).scroll_to_cursor = true;
            }
            Action::RowScale(i, k) => self.change_fmt(i, |f| f.row_scale = (k * 100.0).round() / 100.0),
            Action::ToggleBigIcons(i) => self.change_fmt(i, |f| f.big_icons = !f.big_icons),
            Action::ThumbSize(i, s) => self.change_fmt(i, |f| {
                f.thumb = s;
                f.view = ViewMode::Thumbs;
            }),
            Action::ComputeSizes => {
                let dirs: Vec<PathBuf> = self.sel().into_iter().filter(|p| win::stands(p) == Some(win::Kind::Dir)).collect();
                self.sizes.forget(&dirs); // asked to count — count again
                self.manual_sizes.extend(dirs);
                self.sizes_dirty = true;
            }
            Action::ArcKey(arc, file) => self.ask_key(arc, file, AfterKey::Nothing),
            Action::OpenArchiver(z) => {
                let own = Some(PathBuf::from(&self.nav.archive_app)).filter(|p| p.is_file());
                match own.or_else(|| crate::archive::archivers().into_iter().next().map(|a| a.1)) {
                    Some(app) => win::open_with_bg(app, z),
                    None => win::open_bg(move || Ok(z)),
                }
            }
            Action::HoverSize(p) => {
                // the next folder under the pointer cancels the previous one if it is still being counted: a big one
                // does not hold the queue; inside an archive and on servers there is nothing to count: such folders
                // do not exist on disk
                let in_arc = self.visible_panes().into_iter().any(|i| matches!(&self.tab(i).loc, Loc::Archive(z, _) if p.starts_with(z)));
                if !win::is_net_path(&p) && p.is_absolute() && !in_arc && self.hover_size.as_ref() != Some(&p) {
                    self.sizes.forget([&p]);
                    self.hover_size = Some(p);
                    self.sizes_dirty = true;
                    // actions run at the end of a frame, and the set of folders is given at the start of the next
                    // one — without a new frame (the pointer is still) the counting did not start and “…” did not
                    // appear
                    ctx.request_repaint();
                }
            }
            Action::ToggleFolderSizes => {
                self.folder_sizes = !self.folder_sizes;
                self.sizes_dirty = true;
            }
            Action::ToggleViewer if self.in_secondary() => self.status(crate::i18n::t("Панель перегляду — лише в головному вікні")),
            Action::ToggleViewer => self.show_viewer = !self.show_viewer,
            Action::NewWindow => self.new_window(),
            Action::ToggleMenuEdit => {
                self.menu_edit = !self.menu_edit;
                if !self.menu_edit {
                    self.save_config();
                    let n = self.nav.menu_hidden.len();
                    let o = if self.nav.menu_order.is_empty() { "" } else { crate::i18n::t(", порядок змінено") };
                    self.status(if n == 0 { crate::tr!("Усі пункти меню показано{o}", o) } else { crate::tr!("Сховано пунктів меню: {n}{o}", n, o) });
                }
            }
            Action::ResetMenus => {
                self.nav.menu_hidden.clear();
                self.nav.menu_order.clear();
                self.nav.menu_place.clear();
                self.save_config();
                self.status(crate::i18n::t("Вбудовані меню — типові"));
            }
            Action::ToggleUserBar(i) => {
                if let Some(b) = self.nav.user_bars.get_mut(i) {
                    b.visible = !b.visible;
                    self.save_config();
                }
            }
            Action::CloseWindow => self.close_window(ctx),
            Action::FormatSave(p, sub) => {
                if let Some(d) = self.cur_dir(p) {
                    let fmt = self.tab(p).fmt.clone();
                    let k = self.formats.save(&d, sub, fmt);
                    self.tab_mut(p).fmt_src = FmtSource::Folder(k);
                    self.save_config();
                    self.status(if sub { crate::i18n::t("Формат збережено для теки й підтек") } else { crate::i18n::t("Формат збережено для теки") });
                }
            }
            Action::FormatForget(p) => {
                if let Some(k) = self.tab(p).fmt_src.key().map(str::to_string) {
                    self.formats.remove(&k);
                    let t = self.tab_mut(p);
                    t.fmt = t.sticky.clone();
                    t.fmt_src = FmtSource::Tab;
                    t.resort();
                    self.save_config();
                    self.status(crate::i18n::t("Збережений формат забуто"));
                }
            }
            Action::FormatMakeDefault => {
                self.formats.default = self.tab(p).fmt.clone().plain();
                self.save_config();
                self.status(crate::i18n::t("Цей формат тепер типовий для нових вкладок і тек"));
            }
            Action::FormatReset => {
                let d = self.formats.default.clone();
                self.change_fmt(p, |f| *f = d);
            }
            Action::SaveLayout => {
                let mut text = crate::i18n::t("Моя розкладка").to_string();
                let mut n = 2;
                while self.layouts.iter().any(|l| l.name == text) {
                    text = crate::tr!("Моя розкладка {n}", n);
                    n += 1;
                }
                self.dialog = Some(Dialog::LayoutName { text, first: true });
            }
            Action::ApplyLayout(name) => {
                if let Some(l) = self.layouts.iter().find(|l| l.name == name).cloned() {
                    let deff = self.formats.default.clone();
                    for (i, pane) in self.panes.iter_mut().enumerate() {
                        let mut tabs: Vec<Tab> = l.tabs[i]
                            .iter()
                            .enumerate()
                            .map(|(k, s)| {
                                let mut t = Tab::new(Loc::from_config(s), l.tab_fmts[i].get(k).cloned().unwrap_or_else(|| deff.clone()));
                                if let Some(m) = l.tab_meta[i].get(k) {
                                    t.set_meta(m);
                                }
                                t
                            })
                            .collect();
                        if tabs.is_empty() {
                            tabs.push(Tab::new(Loc::ThisPc, deff.clone()));
                        }
                        pane.active = l.active_tab[i].min(tabs.len() - 1);
                        pane.tabs = tabs;
                    }
                    self.active = l.active.min(1);
                    self.dual = l.dual;
                    self.show_tree = l.tree;
                    self.show_viewer = l.viewer;
                    self.status(crate::tr!("Розкладку «{name}» відкрито", name));
                }
            }
            Action::DeleteLayout(name) => {
                self.layouts.retain(|l| l.name != name);
                self.save_config();
            }
            Action::ToggleFavBar => {
                self.fav_bar = !self.fav_bar;
                self.save_config();
            }
            Action::ToggleVertical => {
                self.nav.vertical = !self.nav.vertical;
                if !self.dual {
                    self.dual = true;
                }
                self.save_config();
            }
            other => return Some(other),
        }
        None
    }
}
