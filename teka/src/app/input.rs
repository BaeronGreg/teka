//! Keyboard: handling keys, commands by id, the cursor, quick search by typing. A part of `impl App` moved out of
//! app.rs (0.31).

use super::*;

impl App {
    /// Synchronization and duplicates are windows beside which one goes on working with files: they hold the keys only until
    /// the panes are clicked. Synchronization docked at the bottom never does (its field sets `text_focus`).
    pub(super) fn tool_window_has_keys(&mut self, ctx: &egui::Context) -> bool {
        if !self.sync.as_ref().is_some_and(|w| !w.docked) && self.dupes.is_none() {
            self.panes_clicked = false;
            return false;
        }
        if let Some(p) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin()).flatten()) {
            self.panes_clicked = ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background);
        }
        !self.panes_clicked
    }

    pub(super) fn handle_keys(&mut self, ctx: &egui::Context) {
        // egui does not pass Ctrl+V at all when there is no text in the clipboard — catch the key press ourselves.
        let v_down = win::key_down(0x11) && win::key_down(0x56);
        let v_edge = v_down && !self.paste_was_down;
        self.paste_was_down = v_down;
        if self.dialog.is_some() || self.text_focus || self.tool_window_has_keys(ctx) || self.settings.is_some() || self.filter_win.is_some() {
            return;
        }
        let (events, focused) = ctx.input(|i| (i.events.clone(), i.focused));
        if self.show_tree && self.tree.focus {
            // the tree has the focus: its own keys; for the list only combinations with Ctrl/Alt and the F keys work
            let cur = self.panes[self.active].tab().loc.dir().map(Path::to_path_buf);
            for ev in &events {
                match ev {
                    egui::Event::Text(t) if t == "*" => self.tree.star(ctx, cur.as_deref()),
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        if !(modifiers.ctrl || modifiers.alt) {
                            if let Some(out) = self.tree.key(ctx, *key, cur.as_deref()) {
                                match out {
                                    Some(crate::tree::TreeKey::Navigate(p)) => self.actions.push(Action::Navigate(self.active, Loc::Dir(p))),
                                    Some(crate::tree::TreeKey::Rename(p)) => self.actions.push(Action::RenamePath(p)),
                                    None => {}
                                }
                                continue;
                            }
                        }
                        let fkey = format!("{key:?}").starts_with('F') && format!("{key:?}").len() <= 3;
                        if modifiers.ctrl || modifiers.alt || fkey {
                            self.key(*key, *modifiers);
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        if v_edge && focused {
            self.actions.push(Action::Paste);
        }
        for ev in events {
            match ev {
                egui::Event::Copy => self.actions.push(Action::ClipCopy(false)),
                egui::Event::Cut => {
                    // Shift+Delete arrives as Cut too
                    let m = ctx.input(|i| i.modifiers);
                    if m.shift && !m.ctrl {
                        self.actions.push(Action::Delete(true));
                    } else {
                        self.actions.push(Action::ClipCopy(true));
                    }
                }
                egui::Event::Text(t) => self.typeahead(&t),
                egui::Event::Key { key, pressed: true, modifiers, .. } => self.key(key, modifiers),
                _ => {}
            }
        }
    }

    pub(super) fn key(&mut self, key: Key, m: Modifiers) {
        let p = self.active;
        // custom buttons and commands with reassignable keys
        if crate::keys::assignable(key, m) {
            let c = crate::keys::combo(key, m);
            if let Some(i) = self.custom.iter().position(|x| crate::keys::split(&x.key).any(|k| k == c)) {
                self.actions.push(Action::RunCustom(i));
                return;
            }
            if let Some(id) = crate::keys::table(&self.keymap).get(&c).copied() {
                if let Some(a) = self.command(id) {
                    self.actions.push(a);
                }
                return;
            }
        }
        let loc = self.tab(p).loc.clone();
        let a = match key {
            Key::ArrowDown => return self.move_cursor(self.grid_step(), m.shift),
            Key::ArrowUp if !m.alt => return self.move_cursor(-self.grid_step(), m.shift),
            Key::ArrowLeft if !m.alt && self.is_grid() => return self.move_cursor(-1, m.shift),
            Key::ArrowRight if !m.alt && self.is_grid() => return self.move_cursor(1, m.shift),
            Key::ArrowRight if !m.alt && !m.ctrl => {
                // expand the folder under the cursor right in the list
                let t = self.tab(p);
                match t.cursor_entry().filter(|e| e.is_dir && !t.expanded.contains(&e.path) && !t.loc.is_virtual()) {
                    Some(e) => Action::ToggleExpand(p, e.path.clone()),
                    None => return,
                }
            }
            Key::ArrowLeft if !m.alt && !m.ctrl => {
                let t = self.tab(p);
                let Some(e) = t.cursor_entry() else { return };
                if e.is_dir && t.expanded.contains(&e.path) {
                    Action::ToggleExpand(p, e.path.clone())
                } else if e.depth > 0 {
                    // to the parent folder
                    let parent = e.path.parent().map(Path::to_path_buf);
                    let tab = self.tab_mut(p);
                    if let Some(par) = parent {
                        tab.selected = [par.clone()].into();
                        tab.anchor = Some(par.clone());
                        tab.cursor = Some(par);
                        tab.scroll_to_cursor = true;
                    }
                    return;
                } else {
                    return;
                }
            }
            Key::PageDown => return self.move_cursor(20, m.shift),
            Key::PageUp => return self.move_cursor(-20, m.shift),
            Key::Home => return self.move_cursor(-1_000_000, m.shift),
            Key::End => return self.move_cursor(1_000_000, m.shift),
            Key::Enter if !m.alt && !m.ctrl => return self.open_cursor(),
            Key::Space if m.is_none() => return self.toggle_cursor(false),
            Key::Insert if m.is_none() => return self.toggle_cursor(true),
            Key::F10 if m.shift => match (&loc, {
                self.menu_from_key = true;
                self.tab(p).cursor.clone()
            }) {
                (Loc::ThisPc, Some(c)) => Action::ContextMenu(p, crate::ctxmenu::MenuTarget::Drive(c)),
                (Loc::ThisPc, None) => return,
                _ => Action::ContextMenu(p, crate::ctxmenu::MenuTarget::Selection),
            },
            Key::Delete => Action::Delete(m.shift),
            Key::Tab if m.ctrl => {
                let n = self.panes[p].tabs.len();
                let cur = self.panes[p].active;
                Action::SelectTab(p, if m.shift { (cur + n - 1) % n } else { (cur + 1) % n })
            }
            Key::Tab if self.dual => Action::Activate(1 - p),
            Key::Escape => Action::ClearSelection,
            _ => return,
        };
        self.actions.push(a);
    }

    pub(super) fn other_dir_bare(&self) -> String {
        self.cur_dir(1 - self.active).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub(super) fn other_dir_quoted(&self) -> String {
        self.cur_dir(1 - self.active).map(|d| crate::system::quoted(&d.to_string_lossy())).unwrap_or_default()
    }

    /// The action for a command from `keys::COMMANDS` (keys and scripts of custom buttons).
    pub(super) fn command(&self, id: &str) -> Option<Action> {
        let p = self.active;
        Some(match id {
            "rename" => Action::StartRename,
            "batch_rename" => Action::StartBatchRename,
            "viewer" => Action::ToggleViewer,
            "refresh" => Action::Refresh(p),
            "new_folder" => Action::StartNewFolder,
            "properties" => Action::Properties,
            "up" => Action::Up(p),
            "back" => Action::Back(p),
            "forward" => Action::Fwd(p),
            "new_tab" => Action::NewTabDefault(p),
            "close_tab" => Action::CloseTab(p, self.panes[p].active),
            "new_window" => Action::NewWindow,
            "close_window" => Action::CloseWindow,
            "prev_tab" | "next_tab" => {
                let n = self.panes[p].tabs.len();
                let cur = self.panes[p].active;
                Action::SelectTab(p, if id == "prev_tab" { (cur + n - 1) % n } else { (cur + 1) % n })
            }
            "tree_collapse" => Action::TreeCollapseOthers,
            "edit_path" => Action::EditPath(p),
            "filter" => Action::FocusFilter,
            "hidden" => Action::ToggleHidden,
            "select_all" => Action::SelectAll,
            "print" => Action::PrintList,
            "select_pattern" => Action::StartSelectPattern(false),
            "deselect_pattern" => Action::StartSelectPattern(true),
            "undo" => Action::UndoRename,
            "view_details" => Action::SetView(p, ViewMode::Details),
            "view_thumbs" => Action::SetView(p, ViewMode::Thumbs),
            "view_list" => Action::SetView(p, ViewMode::List),
            "view_tiles" => Action::SetView(p, ViewMode::Tiles),
            "flat" => Action::ToggleFlat(p),
            "search" => Action::OpenSearch,
            "sync" => Action::OpenSync,
            "dupes" => Action::OpenDupes,
            "erase" => Action::StartErase,
            "jobs" => Action::ShowJobs,
            "settings" => Action::OpenSettings,
            "terminal" => Action::Terminal,
            "dual" => Action::ToggleDual,
            "vertical" => Action::ToggleVertical,
            "tree" => Action::ToggleTree,
            "swap" => Action::SwapPanes,
            "copy_other" => Action::TransferToOther(false),
            "move_other" => Action::TransferToOther(true),
            "copy_path" => Action::CopyPath,
            "restore_tab" => Action::RestoreTab,
            "ftp_connect" => Action::FtpConnect,
            "address_book" => Action::AddressBook,
            "net_map" => Action::NetMap(None),
            "net_unmap" => Action::NetUnmap(None),
            "slideshow" => Action::Slideshow,
            "home" => Action::Home(p),
            "invert_selection" => Action::InvertSelection,
            "select_advanced" => Action::StartSelectAdvanced,
            "view_file" => match self.tab(p).cursor_entry().filter(|e| !e.is_dir) {
                Some(e) => Action::ViewImage(p, e.path.clone()),
                None => return None,
            },
            "explorer" => Action::OpenInExplorer,
            "link_panes" => Action::ToggleLink,
            "power_select" => Action::TogglePower,
            "compare_select" => Action::CompareSelect(crate::pane::CmpSel::Different),
            "select_empty" => Action::SelectEmptyDirs,
            "drive_buttons" => Action::ToggleDriveButtons,
            _ => return None,
        })
    }

    pub(super) fn is_grid(&self) -> bool {
        let t = self.tab(self.active);
        t.fmt.view != ViewMode::Details && t.loc != Loc::ThisPc
    }

    pub(super) fn grid_step(&self) -> i64 {
        if self.is_grid() {
            self.tab(self.active).grid_cols.max(1) as i64
        } else {
            1
        }
    }

    pub(super) fn move_cursor(&mut self, delta: i64, extend: bool) {
        let p = self.active;
        let power = self.nav.power_select;
        let items = self.items(p);
        if items.is_empty() {
            return;
        }
        let tab = self.tab_mut(p);
        let pos = |x: &PathBuf| items.iter().position(|(q, _, _)| q == x);
        let cur = tab.cursor.as_ref().and_then(pos);
        let n = items.len() as i64;
        let new = match cur {
            None => {
                if delta > 0 {
                    0
                } else {
                    n - 1
                }
            }
            Some(c) => (c as i64 + delta).clamp(0, n - 1),
        } as usize;
        let path = items[new].0.clone();
        if extend {
            let anchor = tab.anchor.clone().unwrap_or_else(|| path.clone());
            let ai = pos(&anchor).unwrap_or(new);
            let (a, b) = (ai.min(new), ai.max(new));
            tab.selected = items[a..=b].iter().map(|x| x.0.clone()).collect();
            tab.anchor = Some(anchor);
        } else if !power {
            tab.selected = [path.clone()].into();
            tab.anchor = Some(path.clone());
        }
        tab.cursor = Some(path);
        tab.scroll_to_cursor = true;
    }

    /// Space / Insert: select or deselect the item under the cursor (Insert also moves on). Space on a folder counts
    /// its size as well.
    pub(super) fn toggle_cursor(&mut self, next: bool) {
        let p = self.active;
        let power = self.nav.power_select;
        let tab = self.tab_mut(p);
        let Some(c) = tab.cursor.clone() else { return };
        // outside Power mode a single selection under the cursor is just the cursor: leave it selected
        let sole = tab.selected.len() == 1 && tab.selected.contains(&c);
        if !(sole && !power) && !tab.selected.remove(&c) {
            tab.selected.insert(c.clone());
        }
        tab.anchor = Some(c.clone());
        if !next && win::stands(&c) == Some(win::Kind::Dir) {
            self.sizes.forget([&c]);
            self.manual_sizes.insert(c);
            self.sizes_dirty = true;
        }
        if next {
            let power = self.nav.power_select;
            self.nav.power_select = true;
            self.move_cursor(1, false);
            self.nav.power_select = power;
        }
    }

    pub(super) fn open_cursor(&mut self) {
        let p = self.active;
        let Some(c) = self.tab(p).cursor.clone() else { return };
        if let Some((path, is_dir, _)) = self.items(p).into_iter().find(|x| x.0 == c) {
            self.actions.push(Action::Open(p, path, is_dir));
        }
    }

    pub(super) fn typeahead(&mut self, t: &str) {
        if self.typeahead.1.elapsed() > Duration::from_millis(900) {
            self.typeahead.0.clear();
        }
        if self.typeahead.0.is_empty() && (t.trim().is_empty() || t == "+" || t == "-" || t == "=") {
            return;
        }
        self.typeahead.0.push_str(&t.to_lowercase());
        self.typeahead.1 = Instant::now();
        let prefix = self.typeahead.0.clone();
        let p = self.active;
        let found = self.items(p).into_iter().find(|(_, _, n)| n.to_lowercase().starts_with(&prefix));
        if let Some((path, _, _)) = found {
            let tab = self.tab_mut(p);
            tab.selected = [path.clone()].into();
            tab.anchor = Some(path.clone());
            tab.cursor = Some(path);
            tab.scroll_to_cursor = true;
        }
    }

    // ------------------------------------------------------------ actions
}
