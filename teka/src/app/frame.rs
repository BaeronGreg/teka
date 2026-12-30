//! Drawing the window: the tree, the central part, the animation of the panes, the preview, the window body and the
//! tool windows. A part of `impl App` moved out of app.rs (0.31).

use super::*;

impl App {
    pub(super) fn tree_panel(&mut self, root: &mut egui::Ui) {
        let mut open = self.show_tree;
        egui::Panel::left("tree")
            .resizable(true)
            .default_size(250.0)
            .size_range(160.0..=520.0)
            .frame(Frame::default().fill(crate::theme::pal().side).inner_margin(Margin::symmetric(6, 4)))
            .show_collapsible(root, &mut open, |ui| {
                // the panel header
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::t("Дерево тек")).small().color(dim()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Lucide icons (0.44.4), like the buttons in the panes' path bar
                        let ibtn = |ui: &mut Ui, icon: &'static str| {
                            let b = match crate::menuicons::icon(ui.ctx(), icon, crate::menuicons::Tone::Text) {
                                Some(t) => Button::image(egui::Image::new(egui::load::SizedTexture::new(t, vec2(15.0, 15.0)))),
                                None => Button::new("?"),
                            };
                            ui.add(b.frame(false).min_size(vec2(22.0, 22.0)))
                        };
                        if ibtn(ui, "x").on_hover_text(crate::i18n::t("Сховати дерево")).clicked() {
                            self.actions.push(Action::ToggleTree);
                        }
                        // a click — everything except the path to the current folder; a double click — the whole
                        // tree (0.44.4)
                        let r = ibtn(ui, "copy-minus").on_hover_text(crate::i18n::t("Згорнути все, крім шляху до поточної теки.\nПодвійний клік — згорнути все дерево."));
                        if r.double_clicked() {
                            self.actions.push(Action::TreeCollapseAll);
                        } else if r.clicked() {
                            self.actions.push(Action::TreeCollapseOthers);
                        }
                    });
                });
                ui.separator();
                // The names are shortened with “…” to the panel's width, and the panel does not grow (0.46.7). Sideways:
                // the tree goes to a deep folder by itself; Shift+wheel and a thin bar at the bottom, only while the
                // rows in view do not fit (0.50.2)
                let mut area = ScrollArea::vertical().auto_shrink([false; 2]);
                if let Some(y) = self.tree.offset_y.take() {
                    area = area.vertical_scroll_offset(y);
                }
                let out = area.show(ui, |ui| {
                let view_y = (ui.clip_rect().top(), ui.clip_rect().bottom());
                // a deep folder: the tree moves sideways so that its name is in view (`tree::side_shift`)
                let width = ui.available_width();
                let room = (self.tree.wide - width).max(0.0);
                let wheel = ui.input(|i| i.smooth_scroll_delta().x);
                if wheel != 0.0 && ui.rect_contains_pointer(ui.clip_rect()) {
                    // not by the scroll area: its content is only as wide as the present shift
                    self.tree.shift = (self.tree.shift - wheel).clamp(0.0, room.max(self.tree.shift));
                    self.tree.by_hand = true;
                }
                let time = if self.tree.by_hand { 0.0 } else { 0.15 };
                let shift = ui.ctx().animate_value_with_time(ui.scope_id().with("tree-shift"), self.tree.shift, time);
                let mut area = ScrollArea::horizontal().id_salt("tree-h").auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).scroll_source(egui::scroll_area::ScrollSource::NONE);
                if shift != self.tree.shift_shown {
                    self.tree.shift_shown = shift;
                    area = area.horizontal_scroll_offset(shift);
                }
                area.show(ui, |ui| {
                    // the names are cut at the right edge of the shifted view; the full width at once, or egui takes
                    // the offset for an overscroll and springs back
                    ui.set_width(width + shift.max(self.tree.shift));
                    let left = ui.max_rect().left();
                    let favs = self.favorites.clone();
                    let colls: Vec<String> = self.collections.iter().map(|c| c.name.clone()).collect();
                    let sites = self.ftp_sites.clone();
                    let mut cx = TreeCx {
                        icons: &mut self.icons,
                        drives: &self.drives,
                        favorites: &favs,
                        known: &self.known,
                        home: self.home.as_deref(),
                        clouds: &self.clouds,
                        sites: &sites,
                        current: Some(&self.panes[self.active].tab().loc),
                        hidden: self.show_hidden,
                        pane: self.active,
                        actions: &mut self.actions,
                        collections: &colls,
                        follow: self.nav.tree_follow,
                        collapse_pc: self.nav.tree_collapse_pc,
                        icon_expand: self.nav.tree_icon_expand,
                        net_in_servers: self.nav.tree_net_servers,
                        layout: &self.nav.tree_layout,
                    };
                    self.tree.view_y = view_y;
                    crate::tree::widest();
                    self.tree.ui(ui, &mut cx);
                    self.tree.wide = (crate::tree::widest() - left + 6.0).max(0.0);
                    // the last row must not lie under the sideways bar. Not when everything fits: the room alone made
                    // the tree “longer” than the panel, with a bar over the whole height (until 0.51.1)
                    let (rows, view) = (ui.min_rect().height(), view_y.1 - view_y.0);
                    if rows > view || (self.tree.wide - width >= 2.0 && rows + crate::theme::BAR_ROOM > view) {
                        ui.add_space(crate::theme::BAR_ROOM);
                    }
                    // the open folder is in view: its name too. The jump to it alone was not enough: the rows of that frame
                    // are still the old ones, and with a slow disk the way sideways ended half-way (until 0.52.1)
                    let to = self.tree.scroll_req.as_ref().map(|r| r.0.left()).or(self.tree.cur_x.filter(|_| !self.tree.by_hand));
                    if let Some(x) = to.map(|x| x - left) {
                        // the view moves only when the name is out of it
                        if x < self.tree.shift || x + 110.0 > self.tree.shift + width {
                            self.tree.shift = crate::tree::side_shift(x, width);
                        }
                    } else if self.tree.shift > 0.0 && !self.tree.cur_seen && !self.tree.by_hand {
                        // scrolled away from the deep folder, or the pane is not on a drive: the names in view must not
                        // stay cut on the left (until 0.50.2)
                        let x = if self.tree.left_x < f32::MAX { self.tree.left_x - left } else { 0.0 };
                        self.tree.shift = self.tree.shift.min(crate::tree::side_shift(x, width));
                    }
                    // nothing to look at further to the right (not in a frame whose rows are about to be scrolled away)
                    if self.tree.shift_y == 0.0 {
                        self.tree.shift = self.tree.shift.min((self.tree.wide - width).max(0.0));
                    }
                });
                // scrolling to a node — here, in the vertical area (see `Tree::scroll_req`)
                if let Some((r, align)) = self.tree.scroll_req.take() {
                    // far away — at once: rushing past thousands of rows only flickers
                    let (h, mid) = (view_y.1 - view_y.0, (view_y.0 + view_y.1) / 2.0);
                    if r.top() < view_y.0 - h || r.bottom() > view_y.1 + h {
                        // Not through egui: a jump without animation reaches its offset only in the next frame, whose rows
                        // still stand at the old place, so a request in two frames running was added up and the tree flew
                        // past the folder (until 0.52.1)
                        self.tree.shift_y = r.center().y - mid;
                    } else {
                        ui.scroll_to_rect(r, align);
                    }
                }
                width
                });
                let dy = std::mem::take(&mut self.tree.shift_y);
                #[cfg(debug_assertions)]
                if std::env::var_os("TEKA_TREE_LOG").is_some() {
                    let w = ui.input(|i| i.smooth_scroll_delta().y);
                    crate::trace::step(&format!("tree y {:.0} of {:.0} wheel {w:.1} dy {dy:.1} shift {:.0} wide {:.0} reveal {}", out.state.unclamped_offset().y, out.content_size.y, self.tree.shift, self.tree.wide, self.tree.going()));
                }
                if dy.abs() > 0.5 {
                    self.tree.offset_y = Some((out.state.unclamped_offset().y + dy).max(0.0));
                    ui.ctx().request_repaint();
                }
                self.tree_side_bar(ui, out.inner_rect, out.inner);
                // a click outside the tree — the keys go to the file list again
                let rect = ui.max_rect();
                if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))) {
                    self.tree.focus = false;
                }
            });
        self.show_tree = open;
    }

    /// The sideways bar under the tree: only while names in view do not fit.
    fn tree_side_bar(&mut self, ui: &mut egui::Ui, area: egui::Rect, width: f32) {
        let room = self.tree.wide - width;
        if room < 2.0 {
            return;
        }
        let strip = egui::Rect::from_min_max(egui::pos2(area.left(), area.bottom() - crate::theme::BAR_ROOM), egui::pos2(area.left() + width, area.bottom()));
        let r = ui.interact(strip, ui.scope_id().with("tree-side"), egui::Sense::click_and_drag());
        let len = (strip.width() * width / self.tree.wide).max(crate::theme::BAR_MIN);
        let way = (strip.width() - len).max(1.0);
        if r.dragged() {
            self.tree.shift = (self.tree.shift + r.drag_delta().x * room / way).clamp(0.0, room);
            self.tree.by_hand = true;
        } else if let (true, Some(p)) = (r.clicked(), r.interact_pointer_pos()) {
            self.tree.shift = ((p.x - strip.left() - len / 2.0) * room / way).clamp(0.0, room);
            self.tree.by_hand = true;
        }
        let hot = r.hovered() || r.dragged();
        ui.painter().rect_filled(strip, 0.0, crate::theme::pal().side);
        crate::theme::bar(ui, strip, false, strip.left() + way * (self.tree.shift / room).clamp(0.0, 1.0), len, hot, crate::theme::pal().side);
    }

    /// Progress of the move animation for both panes; notices a change of place.
    pub(super) fn pane_anim(&mut self, ctx: &egui::Context) -> [(f32, f32, f32); 2] {
        let mut out = [(1.0, 0.0, 1.0); 2];
        for p in 0..2 {
            let loc = self.panes[p].tab().loc.clone();
            if loc != self.anim_loc[p] {
                let old = std::mem::replace(&mut self.anim_loc[p], loc.clone());
                if let Loc::Dir(d) = &loc {
                    *self.nav.visits.entry(d.to_string_lossy().into_owned()).or_insert(0) += 1;
                    if self.nav.visits.len() > 300 {
                        // forget the least visited ones
                        let mut v: Vec<(String, u32)> = self.nav.visits.drain().collect();
                        v.sort_by(|a, b| b.1.cmp(&a.1));
                        v.truncate(200);
                        self.nav.visits = v.into_iter().collect();
                    }
                }
                let dir = match (old.dir(), loc.dir()) {
                    (None, Some(_)) => 1.0,
                    (Some(_), None) => -1.0,
                    (Some(o), Some(n)) if n.starts_with(o) => 1.0,
                    (Some(o), Some(n)) if o.starts_with(n) => -1.0,
                    _ => 0.0,
                };
                self.anim[p] = (Instant::now(), dir);
            }
            if !self.nav.animations {
                continue;
            }
            let ms = self.nav.anim_ms.max(1) as f32;
            let e = self.anim[p].0.elapsed().as_secs_f32() * 1000.0;
            let t = (e / ms).min(1.0);
            let bars = (e / (ms * 2.5)).min(1.0);
            let ease = |x: f32| 1.0 - (1.0 - x).powi(3);
            out[p] = (ease(t), self.anim[p].1, ease(bars));
            if bars < 1.0 {
                ctx.request_repaint();
            }
        }
        out
    }

    pub(super) fn central(&mut self, root: &mut egui::Ui) {
        let anim = self.pane_anim(&root.ctx().clone());
        let vertical = self.nav.vertical;
        let (dual, active) = (self.dual, self.active);
        let mut text_focus = false;
        let mut hover = self.hover_pane;
        let group_names: Vec<String> = self.tab_groups.iter().map(|g| g.name.clone()).collect();
        let mut cx = Cx {
            in_coll: false,
            icons: &mut self.icons,
            thumbs: &mut self.thumbs,
            sizes: &self.sizes,
            drives: &self.drives,
            actions: &mut self.actions,
            active,
            dual,
            hover: &mut hover,
            text_focus: &mut text_focus,
            rects: &mut self.rects,
            anim,
            info_tips: self.nav.info_tips,
            hover_size: self.nav.hover_size,
            checkboxes: self.nav.checkboxes,
            col_req: &mut self.col_req,
            label_style: self.nav.label_style,
            list_font: self.nav.list_font,
            list_mono: self.nav.list_mono,
            list_bright: self.nav.list_bright,
            slow_rename: self.nav.slow_rename,
            empty_dbl_up: self.nav.empty_dbl_up,
            icon_click: self.nav.list_icon_click,
            power: self.nav.power_select,
            drive_buttons: self.nav.drive_buttons,
            pc_expand: self.nav.pc_expand,
            bar_percent: self.nav.bar_percent,
            show_hidden: self.show_hidden,
            file_types: &self.nav.file_types,
            tabs_top: self.nav.tabs_top,
            tab_stacks: self.nav.tab_stacks,
            tab_close_btn: self.nav.tab_close_btn,
            tab_plus_near: self.nav.tab_plus_near,
            tab_groups: &group_names,
        };
        let panes = &mut self.panes;
        let mut frac = if vertical { self.split_v } else { self.split_h };
        egui::CentralPanel::default().frame(Frame::default()).show(root, |ui| {
            if dual {
                // the split is stored as a share (0…1), not a width: after resizing the window both panes change in
                // proportion; a narrowed window does not “eat” the left pane forever. The share is in teka.json
                let full = ui.available_rect_before_wrap();
                let sid = egui::Id::unique(("pane-split", ui.scope_id(), vertical));
                let total = if vertical { full.height() } else { full.width() };
                let (a_len, gap) = split_len(frac, total, if vertical { 160.0 } else { 260.0 });
                let (ra, rh, rb) = if vertical {
                    let y = full.top() + a_len;
                    (Rect::from_min_max(full.min, pos2(full.right(), y)), Rect::from_min_max(pos2(full.left(), y), pos2(full.right(), y + gap)), Rect::from_min_max(pos2(full.left(), y + gap), full.max))
                } else {
                    let x = full.left() + a_len;
                    (Rect::from_min_max(full.min, pos2(x, full.bottom())), Rect::from_min_max(pos2(x, full.top()), pos2(x + gap, full.bottom())), Rect::from_min_max(pos2(x + gap, full.top()), full.max))
                };
                let hr = ui.interact(rh, sid, Sense::click_and_drag());
                if hr.hovered() || hr.dragged() {
                    ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal });
                }
                if hr.dragged() {
                    if let Some(p) = hr.interact_pointer_pos() {
                        let at = if vertical { p.y - full.top() } else { p.x - full.left() };
                        if total > 1.0 {
                            frac = (at / total).clamp(0.05, 0.95);
                        }
                    }
                }
                if hr.double_clicked() {
                    frac = 0.5;
                }
                let st = if hr.hovered() || hr.dragged() { ui.visuals().widgets.hovered.fg_stroke } else { ui.visuals().widgets.noninteractive.bg_stroke };
                ui.painter().rect_filled(rh, 0.0, ui.visuals().panel_fill);
                if vertical {
                    ui.painter().hline(rh.x_range(), rh.center().y, st);
                } else {
                    ui.painter().vline(rh.center().x, rh.y_range(), st);
                }
                for (i, r) in [(0usize, ra), (1usize, rb)] {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)), |ui| {
                        ui.set_clip_rect(r.intersect(ui.clip_rect()));
                        pane_ui(ui, i, &mut panes[i], &mut cx)
                    });
                }
                ui.allocate_rect(full, Sense::hover());
            } else {
                pane_ui(ui, active, &mut panes[active], &mut cx);
            }
        });
        if vertical {
            self.split_v = frac;
        } else {
            self.split_h = frac;
        }
        self.hover_pane = hover;
        self.text_focus |= text_focus;
    }

    pub(super) fn viewer_panel(&mut self, root: &mut egui::Ui) {
        let mut open = self.show_viewer;
        egui::Panel::right("viewer")
            .resizable(true)
            .default_size(340.0)
            .size_range(220.0..=900.0)
            .frame(Frame::default().fill(crate::theme::pal().side).inner_margin(Margin::symmetric(10, 8)))
            .show_collapsible(root, &mut open, |ui| {
                let tab = self.panes[self.active].tab();
                let e = if tab.loc == Loc::ThisPc { None } else { tab.cursor_entry() };
                let pending = e.is_some_and(|e| e.is_dir && self.sizes.is_wanted(&e.path));
                let mut tf = false;
                let overlay = self.dialog.is_some() || self.settings.is_some() || self.sync.as_ref().is_some_and(|w| !w.docked) || self.dupes.is_some() || self.props.is_some() || self.backup_win.is_some();
                let save = self.viewer.ui(ui, e, &mut self.thumbs, pending, &mut tf, overlay);
                self.text_focus |= tf;
                if let Some((arc, file)) = self.viewer.ask_key.take() {
                    self.actions.push(Action::ArcKey(arc, Some(file)));
                }
                if let Some(m) = save {
                    let name = m.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.jobs.submit(crate::tr!("Властивості «{name}»", name), move || {
                        crate::win::write_meta(&m.path, &m.vals)?;
                        Ok(Some(crate::jobs::Undo::Meta(vec![(m.path, m.old)])))
                    });
                }
            });
        self.show_viewer = open;
    }

    pub(super) fn typeahead_hint(&self, ctx: &egui::Context) {
        let (s, t) = &self.typeahead;
        if s.is_empty() || t.elapsed() > Duration::from_millis(900) {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(950));
        let r = self.rects[self.active];
        egui::Area::new(Id::unique("typeahead"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(r.left() + 12.0, r.bottom() - 74.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| crate::menuicons::glabel(ui, crate::menuicons::raw(format!("🔍 {s}")), None, |t| RichText::new(t).strong()));
            });
    }

    /// The last message, whole, at the bottom in the middle for some seconds. On the toolbar (until 0.56.2) it was cut off at
    /// what mattered, and the buttons moved away under the hand.
    pub(super) fn message(&self, ctx: &egui::Context) {
        let Some((s, at)) = &self.status else { return };
        // longer texts are read longer
        let stay = Duration::from_millis((4000 + 45 * s.chars().count() as u64).clamp(6000, 14000));
        let Some(left) = stay.checked_sub(at.elapsed()) else { return };
        ctx.request_repaint_after(left + Duration::from_millis(20));
        let pal = crate::theme::pal();
        egui::Area::new(ctx.viewport_id().0.with("message"))
            .order(egui::Order::Foreground)
            // over the edge of the window while a question lies in the middle
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, if self.dialog.is_some() || self.replace_name.is_some() { -6.0 } else { -64.0 }])
            .interactable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.set_max_width((ctx.content_rect().width() - 80.0).clamp(200.0, 620.0));
                    ui.add(egui::Label::new(RichText::new(s).color(pal.status)).wrap());
                });
            });
    }

    pub(super) fn external_drop(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let payload = egui::DragAndDrop::payload::<DragFiles>(ctx).filter(|p| p.from == EXTERNAL);
        let ours = payload.is_some();
        if files.is_empty() {
            // the files left the window without being dropped — remove the “foreign” drag
            if ours && !hovering {
                egui::DragAndDrop::clear_payload(ctx);
            }
            return;
        }
        let hooked = EXT_DROP.swap(false, std::sync::atomic::Ordering::Relaxed);
        if hooked && !ours {
            // the target under the pointer (a folder in the list, a tab, a tree node) has already taken the files
            return;
        }
        if ours {
            egui::DragAndDrop::clear_payload(ctx);
        }
        let p = self.hover_pane.unwrap_or(self.active);
        match self.cur_dir(p) {
            Some(d) => {
                // `external_hover` serves the main window only; in a second window there is no payload
                let right = payload.map_or_else(|| dragged_in_right(egui::Pos2::ZERO), |p| p.right);
                self.actions.extend(DragFiles { from: EXTERNAL, paths: files, right }.drop_into(&d, egui::Modifiers { shift: win::key_now(0x10), ctrl: win::key_now(0x11), ..Default::default() }));
            }
            None => self.status(crate::i18n::t("Перетягніть файли на панель із текою")),
        }
    }

    /// Files are dragged into the window from outside (Explorer, the desktop) — 0.44.11. Windows sends the window no
    /// mouse moves meanwhile, so egui did not know what was under the pointer: the files fell into the current
    /// folder of the last active pane, and in “This PC” there was only a message. Now the position is taken from
    /// `GetCursorPos` and added as an event, and the files become an ordinary Teka drag (`DragFiles`), which folders
    /// of the list, tabs and the tree accept; the drop is a button release event. Called from `raw_input_hook` (the
    /// main window only).
    pub(super) fn external_hover(ctx: &egui::Context, raw: &mut egui::RawInput) {
        let hovered: Vec<PathBuf> = raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect();
        let dropped: Vec<PathBuf> = raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
        if hovered.is_empty() && dropped.is_empty() {
            // the keys of the drag must not stay pressed: their release went to the other program
            if EXT_KEYS.swap(false, std::sync::atomic::Ordering::Relaxed) {
                raw.events.push(egui::Event::ModifiersChanged(keys_now()));
            }
            return;
        }
        let Some(pos) = cursor_in_window(ctx) else { return };
        // the keyboard belongs to the program the files come from: without this Shift (move) was not seen, and the files
        // were always copied (until 0.55.1)
        EXT_KEYS.store(true, std::sync::atomic::Ordering::Relaxed);
        raw.events.push(egui::Event::ModifiersChanged(keys_now()));
        raw.events.push(egui::Event::PointerMoved(pos));
        let paths = if dropped.is_empty() { hovered } else { dropped.clone() };
        if !egui::DragAndDrop::has_payload_of_type::<DragFiles>(ctx) && !paths.is_empty() {
            egui::DragAndDrop::set_payload(ctx, DragFiles { from: EXTERNAL, paths, right: dragged_in_right(pos) });
        }
        if !dropped.is_empty() {
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: keys_now() });
            EXT_DROP.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        ctx.request_repaint();
    }

}

/// `DragFiles::from` for files dragged from outside.
pub(super) const EXTERNAL: usize = usize::MAX;
static EXT_DROP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The state of Ctrl, Shift and Alt was given to egui during a drag from outside.
static EXT_KEYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn keys_now() -> egui::Modifiers {
    let (ctrl, shift, alt) = (win::key_now(0x11), win::key_now(0x10), win::key_now(0x12));
    egui::Modifiers { alt, ctrl, shift, mac_cmd: false, command: ctrl }
}

/// `pos` when the files coming from outside are dragged with the right button.
fn dragged_in_right(pos: egui::Pos2) -> Option<egui::Pos2> {
    const MK_RBUTTON: u32 = 2;
    let keys = winit::platform::windows::LAST_DRAG_KEY_STATE.load(std::sync::atomic::Ordering::Relaxed);
    (keys & MK_RBUTTON != 0).then_some(pos)
}

/// The pointer in egui points of the main window.
fn cursor_in_window(ctx: &egui::Context) -> Option<egui::Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let h = crate::system::main_window();
    if h.is_null() {
        return None;
    }
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut p) == 0 || ScreenToClient(h as _, &mut p) == 0 {
            return None;
        }
    }
    let ppp = ctx.pixels_per_point();
    Some(egui::pos2(p.x as f32 / ppp, p.y as f32 / ppp))
}

impl App {
    /// The files were dragged out of the window — from here Windows leads the drag: the desktop, Explorer, another
    /// Teka window (it takes them as an ordinary drag from outside, `external_drop`).
    pub(super) fn drag_out(&mut self, ctx: &egui::Context) {
        thread_local! {
            /// Files whose drag is handed to Windows at the start of the next frame. (window, files, how many more
            /// frames to wait, right button)
            static PENDING: std::cell::RefCell<Option<(usize, Vec<PathBuf>, u8, bool)>> = const { std::cell::RefCell::new(None) };
            /// Window the drag started in: after Alt+Tab `GetActiveWindow` is already null.
            static FROM_WND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        // a frame without the hint must reach the screen (showing lags by a frame or two) — then the modal Windows
        // loop (egui frames stand still meanwhile, and a “frozen” hint would stay on the screen)
        let wait = PENDING.with(|p| match p.borrow_mut().as_mut() {
            Some((_, _, n, _)) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        });
        if wait {
            ctx.request_repaint();
            return;
        }
        if let Some((h, paths, _, right)) = PENDING.with(|p| p.borrow_mut().take()) {
            // the target does the moving itself; Teka will see the changes on disk by watching the folders
            let _ = crate::dragout::start(h as *mut std::ffi::c_void, &paths, right);
            ctx.request_repaint();
            return;
        }
        let Some(pl) = DragAndDrop::payload::<DragFiles>(ctx).filter(|p| p.from != EXTERNAL) else {
            FROM_WND.set(0);
            return;
        };
        let right = pl.right.is_some();
        let active = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() } as usize;
        if active != 0 {
            FROM_WND.set(active);
        }
        let hwnd = FROM_WND.get() as *mut std::ffi::c_void;
        if hwnd.is_null() || !crate::dragout::button_down(right) {
            return;
        }
        // Alt is the start of Alt+Tab, a lost focus — any other switch (Win+Tab, the taskbar): the cursor is
        // still over Teka's rectangle, but only a Windows drag survives going to another window
        let switching = active == 0 || ctx.input(|i| i.modifiers.alt);
        if !switching && !crate::dragout::cursor_outside(hwnd) {
            return;
        }
        // files in archives and on servers do not exist on disk — they can be dragged only inside Teka
        if !pl.paths.iter().any(|p| win::there(p)) {
            return;
        }
        let paths = pl.paths.clone();
        DragAndDrop::clear_payload(ctx);
        // Tab follows Alt quickly — do not wait for the hint to disappear from the screen
        PENDING.with(|p| *p.borrow_mut() = Some((hwnd as usize, paths, if switching { 0 } else { 3 }, right)));
        ctx.request_repaint();
    }

    /// What is being dragged — compact, next to the pointer: a “stack” of icons (thumbnails for photos) to the left
    /// of and above the pointer, a counter and a mark of the action (“+” — copy, an arrow — move). No
    /// text.
    pub(super) fn drag_tooltip(&mut self, ctx: &egui::Context) {
        let Some(pl) = DragAndDrop::payload::<DragFiles>(ctx) else { return };
        let Some(pos) = ctx.pointer_hover_pos() else { return };
        // over a place that takes no files there is no mark
        let dest = ctx.data_mut(|d| d.remove_temp::<PathBuf>(Id::unique("drag-dest")));
        let mv = dest.map(|d| pl.moves(&d, ctx.input(|i| i.modifiers)));
        let n = pl.paths.len();
        // up to the first three items: (texture, size)
        let mut pics: Vec<(egui::TextureId, egui::Vec2)> = Vec::new();
        if let Some(pn) = self.panes.get(pl.from) {
            for p in pl.paths.iter().take(3) {
                let Some(e) = pn.tab().entries.iter().find(|e| &e.path == p) else { continue };
                let thumb = if !e.is_dir && crate::imaging::is_image(&e.path) { self.thumbs.get(&e.path, 96, crate::thumbs::mtime_key(e.modified)) } else { None };
                match thumb {
                    Some((id, sz)) => pics.push((id, sz / ctx.pixels_per_point())),
                    None => {
                        if let Some(id) = self.icons.for_entry_sized(ctx, e, true) {
                            pics.push((id, vec2(32.0, 32.0)));
                        }
                    }
                }
            }
        }
        let pal = crate::theme::pal();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("drag-ghost")));
        // the pointer “holds” the file by its lower right corner
        let side = 44.0;
        let r = egui::Rect::from_min_max(pos - vec2(side + 6.0, side + 6.0), pos - vec2(6.0, 6.0));
        // a drag from another program brings its own picture, with the number of files (`DragPicture` in winit): only the
        // mark is left to add
        let own = pl.from != EXTERNAL;
        if own {
            painter.rect(r.expand(3.0), 6.0, pal.list_bg.gamma_multiply(0.85), egui::Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
        }
        for (i, (id, sz)) in pics.iter().enumerate().rev() {
            let off = vec2(-(i as f32) * 4.0, -(i as f32) * 4.0);
            let s = (side / sz.x.max(1.0)).min(side / sz.y.max(1.0)).min(if sz.x <= 32.0 { 1.0 } else { 9.0 });
            let rr = egui::Rect::from_center_size(r.center() + off, *sz * s);
            painter.image(*id, rr, crate::app::uv(), Color32::from_white_alpha(if i == 0 { 235 } else { 140 }));
        }
        let (fill, ink) = crate::theme::main_colors();
        if n > 1 && own {
            let c = r.left_top() + vec2(2.0, 2.0);
            let t = if n > 99 { "99+".to_string() } else { n.to_string() };
            let w = (t.len() as f32 * 6.5 + 8.0).max(18.0);
            painter.rect_filled(egui::Rect::from_center_size(c, vec2(w, 18.0)), 9.0, fill);
            painter.text(c, egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(11.5), ink);
        }
        // the action — next to the pointer
        let Some(mv) = mv else { return };
        let c = r.right_bottom() - vec2(1.0, 1.0);
        painter.circle(c, 8.0, fill, egui::Stroke::new(1.5, pal.list_bg));
        painter.text(c, egui::Align2::CENTER_CENTER, if mv { "→" } else { "+" }, egui::FontId::proportional(12.0), ink);
    }

    /// Everything that belongs to one window: keys, menus, panes, dialogs, actions (0.28 — for the second window
    /// too).
    pub(super) fn window_body(&mut self, root: &mut egui::Ui, ctx: &egui::Context, main: bool) {
        self.open_waiting();
        crate::ctxmenu::DUAL.store(self.dual, std::sync::atomic::Ordering::Relaxed);
        self.sync_linked();
        self.ensure_loaded();
        // the window in use — dialogs go there (while a dialog is open, it does not “jump” over)
        let modal = self.dialog.is_some() || self.replace_name.is_some() || crate::copier::current().is_some_and(|c| c.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() || c.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some());
        if !modal && ctx.input(|i| i.viewport().focused == Some(true)) {
            self.ui_win = self.cur_win();
        }
        self.take_ext_paths(ctx);
        self.handle_keys(ctx);
        self.text_focus = false;


        self.menu_bar(root);
        self.actions.extend(menubar::take_menu_clicks());
        if let Some(k) = menubar::missed_item(ctx.viewport_id()) {
            self.status(crate::tr!("Пункту меню «{}» зараз немає", crate::i18n::saved(&k)));
        }
        if let Some((g, order)) = menubar::take_menu_reorder() {
            self.nav.menu_order.insert(g, order);
        }
        if let Some(m) = menubar::take_menu_move() {
            // back to the default group — simply remove the move
            if m.target == m.home {
                self.nav.menu_place.remove(&m.item);
            } else {
                self.nav.menu_place.insert(m.item, m.target.clone());
            }
            self.nav.menu_order.insert(m.target, m.order);
        }
        if let Some(l) = menubar::take_menu_toggle() {
            match self.nav.menu_hidden.iter().position(|x| *x == l) {
                Some(i) => {
                    self.nav.menu_hidden.remove(i);
                }
                None => self.nav.menu_hidden.push(l),
            }
        }
        self.toolbar(root);
        self.user_bars(root);
        if self.fav_bar {
            self.fav_bar(root);
        }
        if self.find_open {
            self.find_panel(root, ctx);
        }
        if self.show_tree || self.nav.animations {
            self.tree_panel(root);
        }
        if main && (self.show_viewer || self.nav.animations) {
            self.viewer_panel(root);
        }
        self.central(root);
        if main {
            self.viewer.end_frame();
        }
        self.typeahead_hint(ctx);
        if self.ui_win == self.cur_win() {
            self.message(ctx);
        }
        // dialogs and tool windows — in the window that was used last
        let tools_here = self.ui_win == self.cur_win();
        if tools_here {
            self.tool_windows(ctx);
        }
        self.external_drop(ctx);
        self.drag_out(ctx);
        self.drag_tooltip(ctx);
        if self.nav.animations {
            press_fx(ctx);
        }

        for a in std::mem::take(&mut self.actions) {
            self.apply(a, ctx);
        }
        if tools_here {
            self.fire_events(ctx);
            self.run_script(ctx);
        }


        // Buttons must not keep the focus: Enter/Space must go to the file list.
        let tool = self.tool_window_has_keys(ctx);
        if self.dialog.is_none() && !tool && self.props.is_none() && self.backup_win.is_none() && self.settings.is_none() && self.filter_win.is_none() && !self.text_focus {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
    }

    /// Dialogs and tool windows (synchronization, filters, settings, duplicates). The “Settings backups” window
    /// (0.44): writes the settings before a backup; after restoring or resetting it reads the new teka.json and
    /// applies it in the next frame (`apply_config`) — without restarting the program.
    fn backup_window(&mut self, ctx: &egui::Context) {
        use crate::backupwin::BackupOut;
        let Some(w) = &mut self.backup_win else { return };
        let out = w.ui(ctx, &mut self.text_focus);
        match out {
            Some(BackupOut::Close) => self.backup_win = None,
            Some(BackupOut::Save { name, note, groups, pass }) => {
                self.save_config();
                let dir = crate::settings::backup_dir();
                let r = if win::stands(&dir).is_none() { Err(crate::tr!("«{}» не відповідає", dir.display())) } else { crate::backups::save(&dir, &name, &groups, &note, pass.as_deref()) };
                if let Some(w) = &mut self.backup_win {
                    w.msg = Some(match &r {
                        Ok(p) => (crate::tr!("Резервну копію збережено: {}", p.display()), true),
                        Err(e) => (e.clone(), false),
                    });
                    w.refresh();
                }
            }
            Some(BackupOut::Restore { path, groups, replace, pass }) => {
                if win::stands(&path).is_none() {
                    if let Some(w) = &mut self.backup_win {
                        w.msg = Some((crate::tr!("«{}» не відповідає", path.display()), false));
                    }
                    return;
                }
                self.save_config();
                let r = crate::backups::restore(&path, &groups, replace, &pass);
                let held = r == Ok(true);
                self.after_restore(r.map(drop), if held { crate::i18n::t("Налаштування відновлено. Сценарії подій, зовнішні декодери й доступ інших програм із копії вимкнено: перегляньте їх і ввімкніть самі, якщо довіряєте.") } else { crate::i18n::t("Налаштування відновлено з копії") });
                if let (true, Some(w)) = (held, &mut self.backup_win) {
                    w.msg = Some((crate::i18n::t("Налаштування відновлено. Сценарії подій, зовнішні декодери й доступ інших програм із копії вимкнено: перегляньте їх і ввімкніть самі, якщо довіряєте.").into(), true));
                }
            }
            Some(BackupOut::Reset(keep)) => {
                self.save_config();
                let r = crate::backups::reset(&keep);
                self.after_restore(r, crate::i18n::t("Налаштування скинуто до заводських"));
            }
            Some(BackupOut::Portable(dest, groups)) => {
                self.save_config();
                if let Some(w) = &mut self.backup_win {
                    w.start_portable(dest, groups);
                }
            }
            Some(BackupOut::SetDir(d)) => {
                crate::settings::set_backup_dir(&d);
                self.nav.backup_dir = d;
                self.save_config();
            }
            None => {}
        }
    }

    /// After restoring or resetting: apply the new teka.json in the next frame, the backups window — with the new
    /// language and backup folder.
    fn after_restore(&mut self, r: Result<(), String>, done: &str) {
        match r {
            Ok(()) => {
                let cfg = Config::load();
                // the backups window is replaced in the same frame (no frame without it): the “Restore” section, the
                // backup folder from the new settings
                let mut w = crate::backupwin::BackupWin::new(&cfg.nav.backup_dir);
                w.page = 1;
                w.msg = Some((crate::i18n::t("Готово — налаштування застосовано без перезапуску.").into(), true));
                self.backup_win = Some(w);
                self.pending_cfg = Some(cfg);
                self.status(done);
            }
            Err(e) => {
                if let Some(w) = &mut self.backup_win {
                    w.msg = Some((e, false));
                }
            }
        }
    }

    pub(super) fn tool_windows(&mut self, ctx: &egui::Context) {
        let over = self.dialog.is_some();
        self.dialogs(ctx);
        if over {
            // Escape has been for the dialog, not for the window under it
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        }
        self.ask_ui(ctx);
        // like all other windows, unless they work, or the panes have the keys
        let esc = !over && self.tool_window_has_keys(ctx) && esc_closes(ctx);
        if let Some(w) = self.sync.as_mut().filter(|w| !w.docked) {
            let mut o = w.ui(ctx);
            if o.is_none() && esc && !w.works() {
                o = Some(SyncOut::Close);
            }
            if let Some(o) = o {
                self.sync_out(o);
            }
        }
        // “still going on” would no longer be true
        if crate::copier::current().is_none() && self.jobs.busy() == 0 && !self.prints() {
            if let Some(Dialog::Confirm { text, then: ConfirmThen::Quit, danger, .. }) = &mut self.dialog {
                *text = crate::i18n::t("Роботу тим часом закінчено, «Теку» можна закривати.").into();
                *danger = false;
            }
        }
        // the copy progress window (or the progress on the toolbar — “Settings → Copying”)
        if let Some(pr) = crate::copier::current() {
            if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("copywin-reopen"))).is_some() {
                self.copy_win.reopen();
                // “the window comes back if …” would lie over its buttons
                let hint = crate::i18n::t("Робота триває. Вікно повернеться, якщо клацнути кільце з відсотками вгорі, поруч із «Довідкою»");
                self.status.take_if(|s| s.0 == hint);
            }
            self.copy_win.notice_conflict(&pr);
            // in a small window it covered the buttons of a question, such as “Do not close”
            let covers = self.dialog.is_some();
            match self.copy_win.place(&pr, self.nav.copy_progress == 0) {
                crate::copywin::Place::Window if covers => drop(self.copy_win.sample(ctx, &pr)),
                crate::copywin::Place::Toolbar => drop(self.copy_win.sample(ctx, &pr)),
                crate::copywin::Place::Window => {
                    let q = self.jobs.queued_titles();
                    if self.copy_win.ui(ctx, &pr, &q) {
                        self.status(crate::i18n::t("Робота триває. Вікно повернеться, якщо клацнути кільце з відсотками вгорі, поруч із «Довідкою»"));
                    }
                }
                // whether it takes long is seen only from frame to frame
                crate::copywin::Place::Nowhere if !pr.waiting() => ctx.request_repaint_after(Duration::from_millis(50)),
                _ => {}
            }
        }
        self.replace_dialog(ctx);
        self.error_dialog(ctx);
        // the “Not everything was copied” summary — “Retry skipped” puts them into the queue again
        if let Some(s) = crate::copier::take_summary() {
            self.copy_win.summary = Some(s);
        }
        if let Some((mv, groups, twice)) = self.copy_win.summary_ui(ctx) {
            if !twice.is_empty() {
                let what = what_of(&twice.iter().map(|t| t.0.clone()).collect::<Vec<_>>());
                self.jobs.submit(crate::tr!("Переміщення: {what}{to}", what, ""), move || crate::copier::finish_move(twice));
            }
            for (d, ps) in groups {
                self.run_op(if mv { FileOp::Move } else { FileOp::Copy }, ps, Some(d));
            }
        }
        if let Some(w) = &mut self.filter_win {
            match w.ui(ctx) {
                Some(crate::filters::FilterOut::Save(list, close)) => {
                    self.filters = list;
                    self.save_config();
                    for pane in all_panes!(self) {
                        for t in &mut pane.tabs {
                            t.loaded = false;
                        }
                    }
                    if close {
                        self.filter_win = None;
                    }
                }
                Some(crate::filters::FilterOut::Close) => self.filter_win = None,
                None => {}
            }
        }
        if let Some(w) = &mut self.settings {
            let mut o = w.ui(ctx);
            if o.is_none() && !over && esc_closes(ctx) && !w.takes_escape() {
                o = Some(crate::settings::SettingsOut::Close);
            }
            match o {
                Some(crate::settings::SettingsOut::Close) => self.settings = None,
                Some(crate::settings::SettingsOut::Changed(b)) => {
                    // only what the window has changed: the rest may have been changed beside it
                    let (mut s, before) = *b;
                    macro_rules! keep {
                        ($($f:ident = $now:expr),*) => { $(if s.$f == before.$f { s.$f = $now.clone(); })* };
                    }
                    keep!(theme = self.theme, toolbar_hidden = self.toolbar_hidden, toolbar_order = self.toolbar_order, custom = self.custom, hotkey = self.hotkey_on, keys = self.keymap, image_viewer = self.image_viewer, toolbar_size = self.toolbar_size, folder_sizes = self.folder_sizes, saved_formats = self.formats.saved);
                    s.nav = crate::settings::over(&self.nav, s.nav, &before.nav);
                    if s.theme != self.theme {
                        crate::theme::apply(ctx, &s.theme);
                    }
                    if s.hotkey != self.hotkey_on {
                        self.hotkey = None;
                        if s.hotkey {
                            match crate::system::Hotkey::start(ctx.clone()) {
                                Ok(h) => self.hotkey = Some(h),
                                Err(e) => w.hotkey_error = Some(e),
                            }
                        }
                    }
                    self.theme = s.theme;
                    self.toolbar_hidden = s.toolbar_hidden;
                    self.toolbar_order = s.toolbar_order;
                    self.custom = s.custom;
                    self.hotkey_on = s.hotkey;
                    self.keymap = s.keys;
                    self.image_viewer = s.image_viewer;
                    self.toolbar_size = s.toolbar_size;
                    if s.nav.label_defs != self.nav.label_defs {
                        crate::tools::set_labels(&s.nav.label_defs);
                    }
                    crate::i18n::set(&s.nav.lang);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(crate::i18n::app_name().into()));
                    crate::cloud::set_ids(crate::cloud::ids_of(&s.nav));
                    if s.nav.custom_cols != self.nav.custom_cols {
                        crate::evalcol::set_cols(&s.nav.custom_cols);
                        crate::decoders::set_ext(&s.nav.ext_decoders);
                        // re-sort the tabs that are sorted by a custom column
                        for p in all_panes!(self) {
                            for t in p.tabs.iter_mut() {
                                if matches!(t.fmt.sort, SortKey::Custom(_)) || matches!(t.fmt.group, GroupKey::Col(SortKey::Custom(_))) {
                                    t.resort();
                                }
                            }
                        }
                    }
                    crate::copier::set_prefs(s.nav.copy_conflict, s.nav.copy_clear_ro, s.nav.copy_unbuffered, s.nav.copy_threads);
                    crate::settings::set_auto_backup(s.nav.backup_auto, s.nav.backup_days, s.nav.backup_keep);
                    if s.nav.index_on != self.nav.index_on || s.nav.index_roots != self.nav.index_roots || s.nav.index_refresh != self.nav.index_refresh {
                        crate::findex::apply_prefs(s.nav.index_on, &s.nav.index_roots, s.nav.index_refresh);
                    }
                    if s.saved_formats != self.formats.saved {
                        self.formats.saved = s.saved_formats.clone();
                        // open folders — by the new list: forgotten ones return to the tab's format
                        let formats = self.formats.clone();
                        for p in all_panes!(self) {
                            for t in p.tabs.iter_mut() {
                                let Some(d) = t.loc.dir() else { continue };
                                match formats.lookup(&d) {
                                    Some((f, src)) => {
                                        t.fmt = f;
                                        t.fmt_src = src;
                                    }
                                    None if t.fmt_src.key().is_some() => {
                                        t.fmt = t.sticky.clone();
                                        t.fmt_src = FmtSource::Tab;
                                    }
                                    None => continue,
                                }
                                t.resort();
                            }
                        }
                    }
                    if s.folder_sizes != self.folder_sizes || s.nav.sizes_local != self.nav.sizes_local {
                        self.folder_sizes = s.folder_sizes;
                        self.sizes_dirty = true;
                    }
                    for v in &mut self.imgviews {
                        v.set_prefs(s.nav.viewer_bg, s.nav.viewer_top, s.nav.viewer_info);
                        v.set_fixed(s.nav.viewer_fixed);
                    }
                    let mut nav = s.nav;
                    nav.backup_dir = self.nav.backup_dir.clone();
                    let bg = nav.clone();
                    let prev_auto = self.nav.autostart;
                    crate::preview::set_dark(nav.doc_dark);
                    crate::docview::set_by_others(&nav.doc_handler);
                    self.nav = nav;
                    if let Err(e) = self.apply_background(ctx, bg.background, bg.autostart, bg.desktop_dbl, Some(prev_auto)) {
                        self.status(e);
                    }
                    self.save_config();
                }
                Some(crate::settings::SettingsOut::OpenBackups) => self.actions.push(Action::OpenBackups),
                Some(crate::settings::SettingsOut::Export) => {
                    self.save_config();
                    match crate::settings::export_backup() {
                        Ok(p) => self.status(crate::tr!("Резервну копію збережено: {}", p.display())),
                        Err(e) => self.status(e),
                    }
                }
                Some(crate::settings::SettingsOut::ExplorerReplace(on)) => match crate::system::set_explorer_replacement(on) {
                    Ok(()) => self.status(if on { crate::i18n::t("Теки тепер відкриваються в «Теці»") } else { crate::i18n::t("Повернуто Провідник Windows") }),
                    Err(e) => self.status(e),
                },
                Some(crate::settings::SettingsOut::ArchiveApps) => match crate::system::register_archives(true) {
                    Ok(()) => {
                        win::run_verb("open", "ms-settings:defaultapps?registeredAppUser=Teka", "", None);
                    }
                    Err(e) => self.status(e),
                },
                Some(crate::settings::SettingsOut::WinE(on)) => {
                    self.wine = None;
                    let r = crate::system::set_win_e(on).and_then(|_| if on { crate::background::WinEHook::start(ctx.clone()).map(|h| self.wine = Some(h)) } else { Ok(()) });
                    match r {
                        Ok(()) => self.status(if on { crate::i18n::t("Win+E тепер відкриває «Теку»") } else { crate::i18n::t("Win+E знову відкриває Провідник") }),
                        Err(e) => self.status(e),
                    }
                }
                // (the way of the menu: it does not cut a copy or a renaming in two)
                Some(crate::settings::SettingsOut::RestartAdmin) => self.actions.push(Action::RestartAdmin),
                None => {}
            }
        }
        if self.settings.as_ref().is_some_and(|w| w.close_after) {
            self.settings = None;
        }
        self.update_ui(ctx);
        self.crash_ui(ctx);
        self.backup_window(ctx);
        if let Some(w) = &mut self.props {
            use crate::propwin::PropOut;
            match w.ui(ctx, &mut self.text_focus) {
                Some(PropOut::Close) => self.props = None,
                Some(PropOut::Rename(p, name)) => self.actions.push(Action::RenameTo(p, name)),
                Some(PropOut::Reveal(p)) => {
                    self.props = None;
                    self.actions.push(Action::Reveal(self.active, p));
                }
                Some(PropOut::Attrs(p, set, clear)) => {
                    let plan = crate::tools::AttrPlan::bits(p, set, clear);
                    self.jobs.submit(crate::i18n::t("Зміна атрибутів"), move || crate::tools::apply_attrs(plan));
                }
                Some(PropOut::Status(s)) => self.status(s),
                None => {}
            }
        }
        if let Some(w) = &mut self.dupes {
            w.confirm = self.nav.confirm_recycle;
            let mut o = w.ui(ctx);
            if o.is_none() && esc && !w.works() {
                o = Some(DupOut::Close);
            }
            match o {
                Some(DupOut::Close) => self.dupes = None,
                Some(DupOut::Reveal(p)) => {
                    self.dupes = None;
                    self.actions.push(Action::Reveal(self.active, p));
                }
                Some(DupOut::Deleted(text, undo)) => {
                    // in the log too: Ctrl+Z used to take back the action before it
                    self.jobs.record(crate::tr!("Дублікати: {}", text.lines().next().unwrap_or_default()), undo);
                    self.status(text);
                    self.reload_all();
                }
                None => {}
            }
        }
    }

    pub(super) fn track_window(&mut self, ctx: &egui::Context) {
        // egui points = logical pixels / interface scale; the window is created in logical pixels
        let z = ctx.zoom_factor();
        ctx.input(|i| {
            let vp = i.viewport();
            if vp.minimized == Some(true) {
                return;
            }
            let max = vp.maximized.unwrap_or(false);
            if max {
                let w = self.window.get_or_insert((1400.0, 860.0, true));
                w.2 = true;
            } else if let Some(r) = vp.inner_rect {
                self.window = Some((r.width() * z, r.height() * z, false));
            }
        });
    }
}

/// Length of the first pane and width of the border for a split share: the share stays as the user set it, and the
/// display is limited by the minimum size of a pane (if there is room for both). How long the highlight fades after
/// the button is released, s.
const PRESS_FX: f64 = 0.45;
/// Opacity of the highlight while the button is held.
const PRESS_ALPHA: f32 = 0.34;

/// Look of the highlight at the moment `t` (0…1 from the release): how much to expand the button's frame (points)
/// and the opacity of the fill. While the button is held, `t = 0`: it is “pressed in” and fully lit; after the
/// release the frame spreads and fades.
pub(super) fn press_curve(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t) * (1.0 - t);
    (1.0 + 2.0 * ease, PRESS_ALPHA * (1.0 - t) * (1.0 - t))
}

/// Feedback on a press: the whole button is lit while it is held and fades smoothly after the release (anywhere —
/// panels, menus, dialogs). Shared by all buttons: the pressed widget is taken from egui's interaction snapshot, not
/// from every button.
fn press_fx(ctx: &egui::Context) {
    // (widget, the button's frame, time of the release; negative — still held)
    let key = Id::unique(("press-fx", ctx.viewport_id()));
    let now = ctx.input(|i| i.time);
    // buttons only: not list rows (they can be dragged as well) and not big areas (the background of a pane)
    let button = |r: &egui::Response| !r.sense.senses_drag() && r.sense.senses_click() && r.rect.height() <= 44.0 && r.rect.width() <= 340.0;
    let (down, clicked, hovered) = (ctx.input(|i| i.pointer.primary_down()), ctx.interaction_snapshot(|s| s.clicked), ctx.interaction_snapshot(|s| s.hovered.clone()));
    let mut st = ctx.data(|d| d.get_temp::<(Id, Rect, f64)>(key));
    // while the mouse button is down, egui keeps only the pressed widget “hovered”
    let held = if down { hovered.iter().filter_map(|id| ctx.read_response(*id)).find(|r| r.is_pointer_button_down_on() && button(r)) } else { None };
    if let Some(r) = held {
        st = Some((r.id, r.rect, -1.0));
    } else if let Some(r) = clicked.and_then(|id| ctx.read_response(id)).filter(|r| button(r)) {
        st = Some((r.id, r.rect, now));
    } else if let Some((id, rect, t)) = st {
        if t < 0.0 {
            // released (or the pointer moved away) — start fading
            st = Some((id, rect, now));
        }
    }
    let Some((id, rect, t0)) = st else { return };
    // the button is no longer in this frame (the window or menu closed) — without it the highlight would hang as a
    // “shadow” (0.45.1)
    let shown = ctx.viewport(|v| v.this_pass.widgets.get(id).is_some());
    // in a debug build the duration can be stretched (TEKA_PRESS_FX_MS) to catch the fading in a screenshot
    let dur = if cfg!(debug_assertions) { std::env::var("TEKA_PRESS_FX_MS").ok().and_then(|v| v.parse::<f64>().ok()).map_or(PRESS_FX, |ms| ms / 1000.0) } else { PRESS_FX };
    let t = if t0 < 0.0 { 0.0 } else { ((now - t0) / dur) as f32 };
    if t >= 1.0 || !shown {
        ctx.data_mut(|d| d.remove::<(Id, Rect, f64)>(key));
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, (id, rect, t0)));
    let (grow, alpha) = press_curve(t);
    let c = crate::theme::pal().accent;
    let fill = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0) as u8);
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("press-fx-layer")));
    // the frame is a little bigger than the widget itself — the whole button with its padding is lit, not just the
    // label
    p.rect_filled(rect.expand2(vec2(grow + 2.0, grow)), 5.0, fill);
    if t0 >= 0.0 {
        ctx.request_repaint();
    }
}

pub(super) fn split_len(frac: f32, total: f32, min: f32) -> (f32, f32) {
    let gap = 5.0;
    let room = (total - gap).max(0.0);
    let lo = min.min(room / 2.0);
    ((frac * room).clamp(lo, (room - lo).max(lo)).round(), gap)
}

#[cfg(test)]
mod tests {
    use super::split_len;

    /// The highlight disappears together with the button instead of fading on an empty spot.
    #[test]
    fn press_flash_goes_with_button() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut rect = egui::Rect::NOTHING;
        let mut frame = |button: bool, events: Vec<egui::Event>| {
            t += 0.016;
            let mut o = ctx.run_ui(egui::RawInput { time: Some(t), events, ..Default::default() }, |ui| {
                if button {
                    rect = ui.button("OK").rect;
                }
                super::press_fx(ui.ctx());
            });
            o.textures_delta.clear();
            let fx = o.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill.a() > 0 && r.fill.a() < 255)).count();
            (rect.center(), fx)
        };
        let (pos, _) = frame(true, Vec::new());
        let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(true, vec![egui::Event::PointerMoved(pos)]);
        frame(true, vec![b(true)]);
        assert_eq!(frame(true, vec![b(false)]).1, 1, "кнопка на місці — підсвітка гасне");
        assert_eq!(frame(true, Vec::new()).1, 1);
        assert_eq!(frame(false, Vec::new()).1, 0, "кнопки вже немає");
    }

    #[test]
    fn press_flash_fades() {
        let (g0, a0) = super::press_curve(0.0);
        let (g1, a1) = super::press_curve(1.0);
        assert!(g1 > g0, "після відпускання рамка розходиться");
        assert!(a0 > 0.3 && a1 == 0.0, "повна підсвітка, поки тримають; гасне до кінця");
        assert!(super::press_curve(0.5).1 < a0);
    }

    #[test]
    fn panes_keep_proportion() {
        // in half
        assert_eq!(split_len(0.5, 1005.0, 260.0), (500.0, 5.0));
        // a share of 0.3: a wide window — 30 %, a narrow one — no less than the minimum, wide again — 30 % again
        assert_eq!(split_len(0.3, 2005.0, 260.0).0, 600.0);
        assert_eq!(split_len(0.3, 705.0, 260.0).0, 260.0);
        assert_eq!(split_len(0.3, 2005.0, 260.0).0, 600.0);
        // less room than two minimums — in half
        assert_eq!(split_len(0.3, 405.0, 260.0).0, 200.0);
        // the right pane is not narrower than the minimum either
        assert_eq!(split_len(0.9, 1005.0, 260.0).0, 740.0);
    }
}
