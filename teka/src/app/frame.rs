//! Малювання вікна: дерево, центральна частина, анімація панелей, перегляд, тіло вікна й вікна інструментів.
//! Частина `impl App`, винесена з app.rs (0.31).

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
                // заголовок панелі
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::t("Дерево тек")).small().color(dim()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // значки Lucide (0.44.4), як кнопки в рядку шляху панелей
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
                        // клік — усе, крім шляху до поточної теки; подвійний клік — усе дерево (0.44.4)
                        let r = ibtn(ui, "copy-minus").on_hover_text(crate::i18n::t("Згорнути все, крім шляху до поточної теки.\nПодвійний клік — згорнути все дерево."));
                        if r.double_clicked() {
                            self.actions.push(Action::TreeCollapseAll);
                        } else if r.clicked() {
                            self.actions.push(Action::TreeCollapseOthers);
                        }
                    });
                });
                ui.separator();
                // назви вузлів і так скорочуються «…» під ширину панелі; смуга вбік з'являлася через глибокі
                // вузли, яких майже не видно, — тож прокрутка вбік без смуги (колесо з Shift), а панель не
                // розростається (0.46.7)
                ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ScrollArea::horizontal().id_salt("tree-h").auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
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
                    self.tree.ui(ui, &mut cx);
                });
                // прокрутка до вузла — тут, у вертикальній області (див. `Tree::scroll_req`)
                if let Some((r, align)) = self.tree.scroll_req.take() {
                    ui.scroll_to_rect(r, align);
                }
                });
                // клік поза деревом — клавіші знову йдуть до списку файлів
                let rect = ui.max_rect();
                if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))) {
                    self.tree.focus = false;
                }
            });
        self.show_tree = open;
    }

    /// Прогрес анімації переходу для обох панелей; помічає зміну місця.
    pub(super) fn pane_anim(&mut self, ctx: &egui::Context) -> [(f32, f32, f32); 2] {
        let mut out = [(1.0, 0.0, 1.0); 2];
        for p in 0..2 {
            let loc = self.panes[p].tab().loc.clone();
            if loc != self.anim_loc[p] {
                let old = std::mem::replace(&mut self.anim_loc[p], loc.clone());
                if let Loc::Dir(d) = &loc {
                    *self.nav.visits.entry(d.to_string_lossy().into_owned()).or_insert(0) += 1;
                    if self.nav.visits.len() > 300 {
                        // забути найрідше відвідувані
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
            slow_rename: self.nav.slow_rename,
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
                // поділ зберігається часткою (0…1), а не шириною: після зміни розміру вікна обидві панелі
                // змінюються пропорційно; звужене вікно не «з'їдає» ліву панель назавжди. Частка — у teka.json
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
                let overlay = self.dialog.is_some() || self.settings.is_some() || self.sync.is_some() || self.dupes.is_some() || self.props.is_some() || self.backup_win.is_some();
                let save = self.viewer.ui(ui, e, &mut self.thumbs, pending, &mut tf, overlay);
                self.text_focus |= tf;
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
                Frame::popup(ui.style()).show(ui, |ui| crate::menuicons::glabel(ui, &format!("🔍 {s}"), None, |t| RichText::new(t).strong()));
            });
    }

    pub(super) fn external_drop(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let payload = egui::DragAndDrop::payload::<DragFiles>(ctx).filter(|p| p.from == EXTERNAL);
        let ours = payload.is_some();
        if files.is_empty() {
            // файли винесли з вікна, не відпустивши, — прибрати «чуже» перетягування
            if ours && !hovering {
                egui::DragAndDrop::clear_payload(ctx);
            }
            return;
        }
        let hooked = EXT_DROP.swap(false, std::sync::atomic::Ordering::Relaxed);
        if hooked && !ours {
            // файли вже взяла ціль під курсором (тека в списку, вкладка, вузол дерева)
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
                self.actions.extend(DragFiles { from: EXTERNAL, paths: files, right }.drop_into(&d, false));
            }
            None => self.status(crate::i18n::t("Перетягніть файли на панель із текою")),
        }
    }

    /// Файли тягнуть у вікно ззовні (Провідник, робочий стіл) — 0.44.11. Windows у цей час не надсилає
    /// вікну рухів миші, тож egui не знав, над чим курсор: файли падали в поточну теку останньої
    /// активної панелі, а в «Цей ПК» — лише повідомлення. Тепер позиція береться з `GetCursorPos`
    /// і додається подією, а самі файли стають звичайним перетягуванням «Теки» (`DragFiles`), яке
    /// приймають теки списку, вкладки й дерево; відпускання — подія відпускання кнопки.
    /// Викликається з `raw_input_hook` (лише головне вікно).
    pub(super) fn external_hover(ctx: &egui::Context, raw: &mut egui::RawInput) {
        let hovered: Vec<PathBuf> = raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect();
        let dropped: Vec<PathBuf> = raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
        if hovered.is_empty() && dropped.is_empty() {
            return;
        }
        let Some(pos) = cursor_in_window(ctx) else { return };
        raw.events.push(egui::Event::PointerMoved(pos));
        let paths = if dropped.is_empty() { hovered } else { dropped.clone() };
        if !egui::DragAndDrop::has_payload_of_type::<DragFiles>(ctx) && !paths.is_empty() {
            egui::DragAndDrop::set_payload(ctx, DragFiles { from: EXTERNAL, paths, right: dragged_in_right(pos) });
        }
        if !dropped.is_empty() {
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: ctx.input(|i| i.modifiers) });
            EXT_DROP.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        ctx.request_repaint();
    }

}

/// `DragFiles::from` для файлів, які тягнуть ззовні.
pub(super) const EXTERNAL: usize = usize::MAX;
static EXT_DROP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `pos` when the files coming from outside are dragged with the right button.
fn dragged_in_right(pos: egui::Pos2) -> Option<egui::Pos2> {
    const MK_RBUTTON: u32 = 2;
    let keys = winit::platform::windows::LAST_DRAG_KEY_STATE.load(std::sync::atomic::Ordering::Relaxed);
    (keys & MK_RBUTTON != 0).then_some(pos)
}

/// Курсор у точках egui головного вікна.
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
    /// Файли витягнуто за межі вікна — далі перетягування веде Windows: робочий стіл, Провідник,
    /// інше вікно «Теки» (воно приймає їх як звичайне перетягування ззовні, `external_drop`).
    pub(super) fn drag_out(&mut self, ctx: &egui::Context) {
        thread_local! {
            /// Файли, перетягування яких віддається Windows на початку наступного кадру.
            /// (вікно, файли, скільки кадрів ще почекати, права кнопка)
            static PENDING: std::cell::RefCell<Option<(usize, Vec<PathBuf>, u8, bool)>> = const { std::cell::RefCell::new(None) };
            /// Window the drag started in: after Alt+Tab `GetActiveWindow` is already null.
            static FROM_WND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        // кадр без підказки має дійти до екрана (показ відстає на кадр-два) — тоді модальний цикл Windows
        // (кадри egui на цей час стоять, і на екрані «застигла» б підказка)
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
            // переміщення робить сама ціль; зміни на диску «Тека» побачить через стеження за теками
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
        // файли архівів і серверів на диску не існують — їх лише всередині «Теки»
        if !pl.paths.iter().any(|p| p.exists()) {
            return;
        }
        let paths = pl.paths.clone();
        DragAndDrop::clear_payload(ctx);
        // Tab follows Alt quickly — do not wait for the hint to disappear from the screen
        PENDING.with(|p| *p.borrow_mut() = Some((hwnd as usize, paths, if switching { 0 } else { 3 }, right)));
        ctx.request_repaint();
    }

    /// Що тягнемо — компактно біля курсора: «стос» значків (фото — мініатюрами) ліворуч і вище курсора,
    /// лічильник і позначка дії («+» — копіювати, стрілка — перемістити з Shift). Без тексту.
    pub(super) fn drag_tooltip(&mut self, ctx: &egui::Context) {
        let Some(pl) = DragAndDrop::payload::<DragFiles>(ctx) else { return };
        let Some(pos) = ctx.pointer_hover_pos() else { return };
        let shift = ctx.input(|i| i.modifiers.shift);
        let n = pl.paths.len();
        // до трьох перших елементів: (текстура, розмір)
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
        // курсор «тримає» файл за правий нижній кут
        let side = 44.0;
        let r = egui::Rect::from_min_max(pos - vec2(side + 6.0, side + 6.0), pos - vec2(6.0, 6.0));
        painter.rect(r.expand(3.0), 6.0, pal.list_bg.gamma_multiply(0.85), egui::Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
        for (i, (id, sz)) in pics.iter().enumerate().rev() {
            let off = vec2(-(i as f32) * 4.0, -(i as f32) * 4.0);
            let s = (side / sz.x.max(1.0)).min(side / sz.y.max(1.0)).min(if sz.x <= 32.0 { 1.0 } else { 9.0 });
            let rr = egui::Rect::from_center_size(r.center() + off, *sz * s);
            painter.image(*id, rr, crate::app::uv(), Color32::from_white_alpha(if i == 0 { 235 } else { 140 }));
        }
        if n > 1 {
            let c = r.left_top() + vec2(2.0, 2.0);
            let t = if n > 99 { "99+".to_string() } else { n.to_string() };
            let w = (t.len() as f32 * 6.5 + 8.0).max(18.0);
            painter.rect_filled(egui::Rect::from_center_size(c, vec2(w, 18.0)), 9.0, crate::app::accent());
            painter.text(c, egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(11.5), crate::theme::on_accent());
        }
        // дія — біля курсора
        let c = r.right_bottom() - vec2(1.0, 1.0);
        painter.circle(c, 8.0, pal.accent, egui::Stroke::new(1.5, pal.list_bg));
        painter.text(c, egui::Align2::CENTER_CENTER, if shift { "→" } else { "+" }, egui::FontId::proportional(12.0), crate::theme::on_accent());
    }

    /// Усе, що належить одному вікну: клавіші, меню, панелі, діалоги, дії (0.28 — і для другого вікна).
    pub(super) fn window_body(&mut self, root: &mut egui::Ui, ctx: &egui::Context, main: bool) {
        self.sync_linked();
        self.ensure_loaded();
        // вікно, з яким працюють, — туди йдуть діалоги (поки діалог відкрито, він не «перескакує»)
        let modal = self.dialog.is_some() || self.replace_name.is_some() || crate::copier::current().is_some_and(|c| c.conflict.lock().unwrap().is_some() || c.failure.lock().unwrap().is_some());
        if !modal && ctx.input(|i| i.viewport().focused == Some(true)) {
            self.ui_win = self.cur_win();
        }
        self.take_ext_paths(ctx);
        self.handle_keys(ctx);
        self.text_focus = false;


        self.menu_bar(root);
        self.actions.extend(menubar::take_menu_clicks());
        if let Some(k) = menubar::missed_item() {
            self.status(crate::tr!("Пункту меню «{}» зараз немає", crate::i18n::t(&k)));
        }
        if let Some((g, order)) = menubar::take_menu_reorder() {
            self.nav.menu_order.insert(g, order);
        }
        if let Some(m) = menubar::take_menu_move() {
            // повернення в типову групу — просто прибрати перенесення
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
        // діалоги й вікна інструментів — у вікні, з яким працювали останнім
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


        // Кнопки не повинні тримати фокус: Enter/пробіл мають іти до списку файлів.
        if self.dialog.is_none() && self.sync.is_none() && self.dupes.is_none() && self.props.is_none() && self.backup_win.is_none() && self.settings.is_none() && self.filter_win.is_none() && !self.text_focus {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
    }

    /// Діалоги й вікна інструментів (синхронізація, фільтри, налаштування, дублікати).
    /// Вікно «Резервні копії налаштувань» (0.44): записує налаштування перед копією; після
    /// відновлення чи скидання читає новий teka.json і застосовує його наступного кадру
    /// (`apply_config`) — без перезапуску програми.
    fn backup_window(&mut self, ctx: &egui::Context) {
        use crate::backupwin::BackupOut;
        let Some(w) = &mut self.backup_win else { return };
        let out = w.ui(ctx, &mut self.text_focus);
        match out {
            Some(BackupOut::Close) => self.backup_win = None,
            Some(BackupOut::Save { name, note, groups }) => {
                self.save_config();
                let r = crate::backups::save(&crate::settings::backup_dir(), &name, &groups, &note);
                if let Some(w) = &mut self.backup_win {
                    w.msg = Some(match &r {
                        Ok(p) => (crate::tr!("Резервну копію збережено: {}", p.display()), true),
                        Err(e) => (e.clone(), false),
                    });
                    w.refresh();
                }
            }
            Some(BackupOut::Restore { path, groups, replace }) => {
                self.save_config();
                let r = crate::backups::restore(&path, &groups, replace);
                self.after_restore(r, crate::i18n::t("Налаштування відновлено з копії"));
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

    /// Після відновлення чи скидання: застосувати новий teka.json наступного кадру, вікно копій — з
    /// новою мовою й текою копій.
    fn after_restore(&mut self, r: Result<(), String>, done: &str) {
        match r {
            Ok(()) => {
                let cfg = Config::load();
                // вікно копій замінюється в тому ж кадрі (без кадру, де його немає): розділ «Відновити»,
                // тека копій — з нових налаштувань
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
        self.dialogs(ctx);
        if let Some(w) = self.sync.as_mut().filter(|w| !w.docked) {
            if let Some(o) = w.ui(ctx) {
                self.sync_out(o);
            }
        }
        // вікно ходу копіювання (або хід на панелі інструментів — «Налаштування → Копіювання»)
        if let Some(pr) = crate::copier::current() {
            if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("copywin-reopen"))).is_some() {
                self.copy_win.reopen();
            }
            self.copy_win.notice_conflict(&pr);
            if self.copy_win.shown(&pr, self.nav.copy_progress == 0) {
                let q = self.jobs.queued_titles();
                self.copy_win.ui(ctx, &pr, &q);
            }
        }
        self.replace_dialog(ctx);
        self.error_dialog(ctx);
        // підсумок «Не все скопійовано» — «Повторити пропущені» знову ставить їх у чергу
        if let Some(s) = crate::copier::take_summary() {
            self.copy_win.summary = Some(s);
        }
        if let Some((mv, groups)) = self.copy_win.summary_ui(ctx) {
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
            match w.ui(ctx) {
                Some(crate::settings::SettingsOut::Close) => self.settings = None,
                Some(crate::settings::SettingsOut::Changed(s)) => {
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
                        // пересортувати вкладки, відсортовані за власним стовпцем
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
                        // відкриті теки — за новим списком: забуті повертаються до формату вкладки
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
                    }
                    let mut nav = s.nav;
                    nav.backup_dir = self.nav.backup_dir.clone();
                    let bg = nav.clone();
                    let prev_auto = self.nav.autostart;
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
                Some(crate::settings::SettingsOut::RestartAdmin) => {
                    self.save_config();
                    crate::config::flush();
                    self.status(crate::i18n::t("Запит прав адміністратора…"));
                    crate::system::restart_as_admin(ctx);
                }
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
            match w.ui(ctx) {
                Some(DupOut::Close) => self.dupes = None,
                Some(DupOut::Reveal(p)) => {
                    self.dupes = None;
                    self.actions.push(Action::Reveal(self.active, p));
                }
                Some(DupOut::Deleted(r)) => {
                    match r {
                        Ok(s) => self.status(s),
                        Err(e) => self.status(e),
                    }
                    self.reload_all();
                }
                None => {}
            }
        }
    }

    pub(super) fn track_window(&mut self, ctx: &egui::Context) {
        // точки egui = логічні пікселі / масштаб інтерфейсу; вікно створюється в логічних пікселях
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

/// Довжина першої панелі й ширина межі за часткою поділу: частка лишається, якою її задав
/// користувач, а показ обмежується мінімальним розміром панелі (якщо місця вистачає на обидві).
/// Скільки гасне підсвітка після відпускання кнопки, с.
const PRESS_FX: f64 = 0.45;
/// Непрозорість підсвітки, поки кнопку тримають.
const PRESS_ALPHA: f32 = 0.34;

/// Вигляд підсвітки в момент `t` (0…1 від відпускання): наскільки розширити рамку кнопки (точки)
/// і непрозорість заливки. Поки кнопку тримають — `t = 0`: вона «втиснута» й підсвічена повністю;
/// після відпускання рамка розходиться й гасне.
pub(super) fn press_curve(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t) * (1.0 - t);
    (1.0 + 2.0 * ease, PRESS_ALPHA * (1.0 - t) * (1.0 - t))
}

/// Відгук на натискання: кнопка підсвічена вся, поки її тримають, і плавно гасне після відпускання
/// (будь-де — панелі, меню, діалоги). Загальне для всіх кнопок: натиснутий віджет береться зі
/// знімка взаємодії egui, а не з кожної кнопки.
fn press_fx(ctx: &egui::Context) {
    // (віджет, рамка кнопки, час відпускання; від'ємний — ще тримають)
    let key = Id::unique(("press-fx", ctx.viewport_id()));
    let now = ctx.input(|i| i.time);
    // лише кнопки: не рядки списку (вони ще й перетягуються) і не великі ділянки (тло панелі)
    let button = |r: &egui::Response| !r.sense.senses_drag() && r.sense.senses_click() && r.rect.height() <= 44.0 && r.rect.width() <= 340.0;
    let (down, clicked, hovered) = (ctx.input(|i| i.pointer.primary_down()), ctx.interaction_snapshot(|s| s.clicked), ctx.interaction_snapshot(|s| s.hovered.clone()));
    let mut st = ctx.data(|d| d.get_temp::<(Id, Rect, f64)>(key));
    // поки кнопка миші натиснута, egui лишає «під курсором» тільки той віджет, який натискають
    let held = if down { hovered.iter().filter_map(|id| ctx.read_response(*id)).find(|r| r.is_pointer_button_down_on() && button(r)) } else { None };
    if let Some(r) = held {
        st = Some((r.id, r.rect, -1.0));
    } else if let Some(r) = clicked.and_then(|id| ctx.read_response(id)).filter(|r| button(r)) {
        st = Some((r.id, r.rect, now));
    } else if let Some((id, rect, t)) = st {
        if t < 0.0 {
            // відпустили (або відвели курсор) — почати згасання
            st = Some((id, rect, now));
        }
    }
    let Some((id, rect, t0)) = st else { return };
    // кнопки в цьому кадрі вже немає (закрилося вікно чи меню) — без неї підсвітка висіла б «тінню» (0.45.1)
    let shown = ctx.viewport(|v| v.this_pass.widgets.get(id).is_some());
    // у debug-збірці тривалість можна розтягнути (TEKA_PRESS_FX_MS), щоб зловити згасання на знімку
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
    // рамка трохи більша за сам віджет — підсвічується вся кнопка з полями, а не лише підпис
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

    /// Підсвітка зникає разом з кнопкою, а не гасне на порожньому місці.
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
        // навпіл
        assert_eq!(split_len(0.5, 1005.0, 260.0), (500.0, 5.0));
        // частка 0,3: широке вікно — 30 %, вузьке — не менше мінімуму, знову широке — знову 30 %
        assert_eq!(split_len(0.3, 2005.0, 260.0).0, 600.0);
        assert_eq!(split_len(0.3, 705.0, 260.0).0, 260.0);
        assert_eq!(split_len(0.3, 2005.0, 260.0).0, 600.0);
        // місця менше за два мінімуми — навпіл
        assert_eq!(split_len(0.3, 405.0, 260.0).0, 200.0);
        // права панель теж не вужча за мінімум
        assert_eq!(split_len(0.9, 1005.0, 260.0).0, 740.0);
    }
}
