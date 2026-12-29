//! The “frame” of the main window: the menu bar (File, Edit, FTP, Tools, Settings) with view toggles and the search
//! field on the right, the toolbar with Windows icons and drop-down menus, the favorites bar.

use super::*;
use eframe::egui::Image;
use super::menubar::*;

/// Numbers of the Windows stock icons (SHSTOCKICONID).
pub mod si {
    pub const WORLD: i32 = 13;
}

pub(super) fn img(id: Option<TextureId>) -> Image<'static> {
    match id {
        Some(id) => Image::new(egui::load::SizedTexture::new(id, vec2(16.0, 16.0))),
        None => Image::new(egui::load::SizedTexture::new(TextureId::default(), vec2(0.0, 16.0))),
    }
}

/// Size of the toolbar icons (set per frame in `toolbar`).
static TB_ICON: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(22);

pub(super) fn timg(id: Option<TextureId>) -> Image<'static> {
    let s = if over() { 16.0 } else { TB_ICON.load(std::sync::atomic::Ordering::Relaxed) as f32 };
    match id {
        Some(id) => Image::new(egui::load::SizedTexture::new(id, vec2(s, s))),
        None => Image::new(egui::load::SizedTexture::new(TextureId::default(), vec2(0.0, s))),
    }
}

/// A toolbar button: icon + label, no frame. The label always stays: buttons that do not fit a narrow window move to
/// the “»” menu (`toolbar`).
/// `TB_OVER` — the button is drawn in that menu (16 px icon, a click closes the menu).
static TB_OVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn over() -> bool {
    TB_OVER.load(std::sync::atomic::Ordering::Relaxed)
}

/// Label of a button with a menu: without “▾” in the “»” menu (a submenu there has its own arrow).
pub(super) fn lbl(text: TextKey) -> String {
    let text = text.t();
    if over() {
        text.trim_end_matches('▾').trim_end().to_string()
    } else {
        text.to_string()
    }
}

/// A toolbar menu button for actions on the selection: without a selection it is dim and does not open. A toolbar
/// menu button: no frame at rest (a frame only under the pointer and while the menu is open), but with the same
/// padding as ordinary buttons. In the “»” menu — an ordinary submenu.
pub(super) fn tmenu(ui: &mut Ui, ic: Image<'static>, text: TextKey, body: impl FnOnce(&mut Ui)) -> egui::Response {
    let text = lbl(text);
    if over() {
        return ui.menu_button((ic, text), body).response;
    }
    egui::containers::menu::MenuButton::from_button(Button::image_and_text(ic, text).frame_when_inactive(false)).ui(ui, body).0
}

pub(super) fn sel_menu(ui: &mut Ui, enabled: bool, ic: Image<'static>, text: TextKey, tip: TextKey, body: impl FnOnce(&mut Ui)) {
    ui.add_enabled_ui(enabled, |ui| {
        let tip = tip.t();
        tmenu(ui, ic, text, body).on_hover_text(tip).on_disabled_hover_text(format!("{tip}\n{}", crate::i18n::t("Спершу виберіть файл чи теку.")));
    });
}

pub(super) fn tbtn(ui: &mut Ui, ic: Option<TextureId>, text: impl Into<Caption>, tip: impl Into<Caption>, enabled: bool) -> egui::Response {
    // a label with an old symbol at the start (“⌨ Terminal”) — the icon from the menu set
    let (text, tip) = (text.into(), tip.into());
    let g = crate::menuicons::split(text.t()).0;
    let (text, tip) = (text.bare(), tip.t());
    let ic = ic.or_else(|| g.and_then(|n| crate::menuicons::icon(ui.ctx(), n, crate::menuicons::Tone::Text)));
    // on the toolbar — with the same padding as the buttons with a menu (“Copy ▾”): all buttons have one size; the
    // frame appears only under the pointer
    let r = ui.add_enabled(enabled, Button::image_and_text(timg(ic), text).frame(!over()).frame_when_inactive(false)).on_hover_text(tip).on_disabled_hover_text(tip);
    if over() && r.clicked() {
        ui.close();
    }
    r
}

/// What fits on the toolbar: widths of the buttons (from the previous frame; `None` — not measured yet) → how many
/// of the first buttons to show. The rest goes to the “»” menu, for which `more` points are left.
pub(super) fn fit_count(widths: &[Option<f32>], avail: f32, more: f32) -> usize {
    let total: f32 = widths.iter().map(|w| w.unwrap_or(0.0)).sum();
    if total <= avail {
        return widths.len();
    }
    let (mut used, mut n) = (0.0, 0);
    for w in widths {
        // a button that has not been measured yet (just added) is counted approximately
        let w = w.unwrap_or(120.0);
        if used + w > avail - more {
            break;
        }
        used += w;
        n += 1;
    }
    n
}

/// An icon toggle. A toggle in the menu bar: an icon from the menu set (`menuicons`), when on — with a frame.
pub(super) fn toggle(ui: &mut Ui, on: bool, icon: &'static str, tip: TextKey) -> bool {
    let b = match crate::menuicons::icon(ui.ctx(), icon, crate::menuicons::Tone::Text) {
        Some(t) => Button::image(Image::new(egui::load::SizedTexture::new(t, vec2(16.0, 16.0)))),
        None => Button::new("?"),
    };
    ui.add(b.selected(on).frame(on).min_size(vec2(24.0, 20.0))).on_hover_text(tip.t()).clicked()
}

impl App {
    pub(super) fn toolbar(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        // size: (icon, button padding, font)
        let (isz, pad, font) = match self.toolbar_size {
            0 => (16.0, vec2(4.0, 2.0), 14.0),
            2 => (30.0, vec2(12.0, 8.0), 16.0),
            _ => (22.0, vec2(9.0, 5.0), 15.0),
        };
        TB_ICON.store(isz as u32, std::sync::atomic::Ordering::Relaxed);
        // icons from the same set as in the menu (Lucide), coloured by the meaning of the action
        use crate::menuicons::Tone;
        let ic = |n: &'static str, t: Tone| crate::menuicons::icon(&ctx, n, t);
        let (i_copy, i_move) = (ic("copy", Tone::Blue), ic("move", Tone::Blue));
        let (i_ren, i_dir, i_del, i_adm, i_zip, i_info, i_img, i_find, i_help, i_world) = (
            ic("pencil", Tone::Blue),
            ic("folder-plus", Tone::Yellow),
            ic("trash-2", Tone::Red),
            ic("shield", Tone::Yellow),
            ic("archive", Tone::Yellow),
            ic("info", Tone::Blue),
            ic("presentation", Tone::Purple),
            ic("search", Tone::Purple),
            ic("circle-help", Tone::Blue),
            ic("globe", Tone::Green),
        );
        let i_term = ic("square-terminal", Tone::Green);
        let i_run = ic("play", Tone::Green);
        let p = self.active;
        let has_sel = !self.sel().is_empty();
        let (dual, in_bin) = (self.dual, matches!(self.tab(self.active).loc, Loc::Recycle));
        // what can be done right here: a button is bright only when its action has something to work on
        let (can_newdir, can_props, can_zip, can_slides) = {
            let t = self.tab(p);
            let newdir = matches!(t.loc, Loc::Dir(_) | Loc::Ftp(..));
            let props = match &t.loc {
                Loc::ThisPc => t.cursor.is_some(),
                Loc::Archive(..) => true,
                Loc::Ftp(..) => false,
                _ => has_sel,
            };
            let zip = matches!(t.loc, Loc::Archive(..)) || (has_sel && matches!(t.loc, Loc::Dir(_)));
            // the first 5000 items — not to go through a huge folder every frame
            let slides = !matches!(t.loc, Loc::ThisPc) && t.view_paths().take(5000).enumerate().any(|(i, e)| i == 4999 || (!e.is_dir && crate::imaging::is_photo(&e.path)));
            (newdir, props, zip, slides)
        };
        let hidden = self.toolbar_hidden.clone();
        let show = |id: &str| !hidden.iter().any(|h| h == id);
        egui::Panel::top("toolbar")
            .frame(Frame::default().fill(crate::theme::pal().toolbar).inner_margin(Margin::symmetric(6, 4)))
            .show(root, |ui| {
                {
                    let st = ui.style_mut();
                    st.spacing.button_padding = pad;
                    st.spacing.icon_width = isz * 0.6;
                    if let Some(f) = st.text_styles.get_mut(&egui::TextStyle::Button) {
                        f.size = font;
                    }
                    if let Some(f) = st.text_styles.get_mut(&egui::TextStyle::Body) {
                        f.size = font;
                    }
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let a = &mut self.actions;
                    let custom = &self.custom;
                    // the button frames (visible under the pointer) are almost edge to edge; the padding of the
                    // buttons gives the distance between the labels
                    let gap = 2.0;
                    // one toolbar button; the same function draws it in the “»” menu too (TB_OVER)
                    let draw = |ui: &mut Ui, a: &mut Vec<Action>, id: &str| {
                        match id {
                            "copy" => {
                                sel_menu(ui, has_sel, timg(i_copy), k!("Копіювати ▾"), k!("Копіювати вибране в іншу панель або в буфер"), |ui| {
                                    ui.add_enabled_ui(dual, |ui| mi(ui, a, k!("Копіювати в іншу панель"), "", Action::TransferToOther(false)));
                                    mi(ui, a, k!("Копіювати з фільтром…"), "", Action::StartCopyFilter(false));
                                    mi(ui, a, k!("Копіювати в буфер"), "Ctrl+C", Action::ClipCopy(false));
                                    mi(ui, a, k!("Копіювати шлях"), "Ctrl+Shift+C", Action::CopyPath);
                                    mi(ui, a, k!("Копіювати назви"), "", Action::CopyNames);
                                });
                            }
                            "move" => {
                                sel_menu(ui, has_sel, timg(i_move), k!("Перемістити ▾"), k!("Перемістити вибране в іншу панель або вирізати в буфер"), |ui| {
                                    ui.add_enabled_ui(dual, |ui| mi(ui, a, k!("Перемістити в іншу панель"), "", Action::TransferToOther(true)));
                                    mi(ui, a, k!("Перемістити з фільтром…"), "", Action::StartCopyFilter(true));
                                    mi(ui, a, k!("Вирізати в буфер"), "Ctrl+X", Action::ClipCopy(true));
                                });
                            }
                            "rename" => {
                                if tbtn(ui, i_ren, k!("Перейменувати"), k!("F2; кілька файлів — пакетно"), has_sel).clicked() {
                                    a.push(Action::StartRename);
                                }
                            }
                            "newdir" => {
                                if tbtn(ui, i_dir, k!("Нова тека"), k!("F7 — нова тека в поточній теці"), can_newdir).clicked() {
                                    a.push(Action::StartNewFolder);
                                }
                            }
                            "delete" => {
                                sel_menu(ui, has_sel, timg(i_del), k!("Видалити ▾"), k!("Видалити вибране: у Кошик (Del) або назавжди (Shift+Del)"), |ui| {
                                    if in_bin {
                                        mi(ui, a, k!("Відновити"), "", Action::RecycleRestore);
                                    } else {
                                        mi(ui, a, k!("У Кошик"), "Del", Action::Delete(false));
                                    }
                                    mi(ui, a, k!("Назавжди"), "Shift+Del", Action::Delete(true));
                                    ui.separator();
                                    mi(ui, a, k!("Стерти без відновлення…"), "", Action::StartErase);
                                });
                            }
                            "admin" => {
                                if tbtn(ui, i_adm, k!("Адмін"), k!("Перезапустити «Теку» від імені адміністратора"), !crate::system::is_admin()).clicked() {
                                    a.push(Action::RestartAdmin);
                                }
                            }
                            "zip" => {
                                sel_menu(ui, can_zip, timg(i_zip), k!("Архів ▾"), k!("Стиснути вибране або розпакувати вибраний архів"), |ui| {
                                    mi(ui, a, k!("Стиснути вибране…"), "", Action::StartZip);
                                    mi(ui, a, k!("Розпакувати сюди"), "", Action::ExtractAll(false));
                                    mi(ui, a, k!("Розпакувати в іншу панель"), "", Action::ExtractAll(true));
                                });
                            }
                            "props" => {
                                if tbtn(ui, i_info, k!("Властивості"), k!("Властивості вибраного файлу, теки чи диска (Alt+Enter)"), can_props).clicked() {
                                    a.push(Action::Properties);
                                }
                            }
                            "slideshow" => {
                                if tbtn(ui, i_img, k!("Слайд-шоу"), k!("Переглядач фото поточної теки або архіву"), can_slides).clicked() {
                                    a.push(Action::Slideshow);
                                }
                            }
                            "search" => {
                                if tbtn(ui, i_find, k!("Пошук"), k!("Панель пошуку (Ctrl+F)"), true).clicked() {
                                    a.push(Action::OpenSearch);
                                }
                            }
                            "ftp" => {
                                if tbtn(ui, i_world, k!("FTP"), k!("Підключитися до сервера: FTP, SFTP, WebDAV (Ctrl+Q)"), true).clicked() {
                                    a.push(Action::FtpConnect);
                                }
                            }
                            "terminal" => {
                                if tbtn(ui, i_term, k!("Термінал"), k!("Windows Terminal у поточній теці"), true).clicked() {
                                    a.push(Action::Terminal);
                                }
                            }
                            c => {
                                let label = c.strip_prefix("c:").unwrap_or(c);
                                if let Some((i, c)) = self.custom.iter().enumerate().find(|(_, x)| x.label == label) {
                                    let tip = if crate::script::is_script(&c.program) { crate::i18n::t("Сценарій «Теки»").to_string() } else { format!("{} {}", c.program, c.args) };
                                    if tbtn(ui, i_run, raw(&c.label), raw(&tip), true).clicked() {
                                        a.push(Action::RunCustom(i));
                                    }
                                }
                            }
                        }
                    };
                    let items: Vec<String> = crate::settings::toolbar_items(&self.toolbar_order, custom).into_iter().filter(|id| show(id)).collect();
                    // widths of the buttons from the previous frame → what fits; the rest goes to the “»” menu
                    let wid = egui::Id::unique(("tb-widths", self.toolbar_size));
                    let mut cache: std::collections::HashMap<String, f32> = ui.ctx().data(|d| d.get_temp(wid)).unwrap_or_default();
                    let help_w = cache.get("#help").copied().unwrap_or(isz + 100.0);
                    // room for the copy progress or the name of a job: the buttons retreat
                    // into the “»” menu meanwhile instead of ending up under the text
                    // copy progress on the toolbar — if chosen so, or the window was hidden
                    let copy_now = crate::copier::current();
                    let copy_place = copy_now.as_ref().map(|p| self.copy_win.place(p, self.nav.copy_progress == 0));
                    let copy_here = copy_place == Some(crate::copywin::Place::Toolbar);
                    // a copy that is over in a moment shows nothing at all
                    let quiet = copy_place == Some(crate::copywin::Place::Nowhere);
                    let busy_w = if copy_here {
                        80.0 // the copy progress ring and the per cent
                    } else if self.jobs.busy() > 0 && !quiet {
                        220.0
                    } else {
                        0.0
                    };
                    let widths: Vec<Option<f32>> = items.iter().map(|id| cache.get(id).copied()).collect();
                    let more_w = isz * 0.6 + pad.x * 2.0 + gap + 6.0;
                    let n_fit = fit_count(&widths, ui.available_width() - help_w - busy_w - 8.0, more_w);
                    let used: f32 = widths[..n_fit].iter().map(|w| w.unwrap_or(0.0)).sum::<f32>() + if n_fit < items.len() { more_w } else { 0.0 };
                    let mut help_now = help_w;
                    // on the right: help and the state of the jobs
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let x_right = ui.cursor().max.x;
                        let hr = tmenu(ui, timg(i_help), k!("Довідка"), |ui| {
                            let ic = crate::menuicons::icon(ui.ctx(), "book-open", crate::menuicons::Tone::Blue);
                            if crate::menuicons::item(ui, true, ic, k!("Де що шукати (довідник)"), "").clicked() {
                                // the user guide is on GitHub: in Ukrainian or, for other languages, in English
                                let file = if crate::i18n::is_uk() { "GUIDE.md" } else { "GUIDE.en.md" };
                                crate::win::open_url(&format!("https://github.com/{}/blob/main/{file}", crate::update::REPO));
                                ui.close();
                            }
                            mi(ui, a, k!("Гарячі клавіші"), "", Action::ShowDialog(Dialog::Hotkeys));
                            mi(ui, a, k!("Перевірити оновлення"), "", Action::CheckUpdate);
                            mi(ui, a, k!("Журнал збоїв"), "", Action::ShowCrashLog);
                            mi(ui, a, k!("Повідомити про проблему"), "", Action::ReportProblem);
                            mi(ui, a, k!("Про програму"), "", Action::ShowDialog(Dialog::About));
                        });
                        let _ = hr;
                        help_now = x_right - ui.cursor().max.x;
                        let busy = self.jobs.busy();
                        if let Some(pr) = copy_now.filter(|_| copy_here) {
                            // our own copying on the toolbar — a ring with the percentage (≈ 30 px): click — the
                            // progress window, hover — a tooltip, right button — pause, cancel, window
                            use std::sync::atomic::Ordering::Relaxed;
                            let paused = pr.paused.load(Relaxed);
                            let f = pr.fraction();
                            let title = pr.title();
                            let eta = pr.eta().filter(|_| !paused).map(|s| if s >= 60 { crate::tr!(" · ще {} хв {} с", s / 60, s % 60) } else { crate::tr!(" · ще {s} с", s) }).unwrap_or_default();
                            let txt = crate::tr!("{} {}/{} · {}/с{eta}", title, pr.files_done.load(Relaxed), pr.files_total.load(Relaxed), crate::model::fmt_size(pr.speed() as u64), eta);
                            let cur = pr.current.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            let pl = crate::theme::pal();
                            // state: running / paused / waiting for the answer to “file already exists”
                            let failing = pr.failure.lock().unwrap_or_else(|e| e.into_inner()).is_some();
                            let asking = pr.conflict.lock().unwrap_or_else(|e| e.into_inner()).is_some() || failing;
                            let stopped = paused || asking;
                            let mut tint = if stopped { crate::menuicons::tone_color(crate::menuicons::Tone::Yellow) } else { pl.accent };
                            if stopped {
                                // a ring that has stopped slowly “breathes” — it is visible that the copying stands
                                // still
                                let t = ui.input(|i| i.time);
                                tint = tint.gamma_multiply(0.55 + 0.45 * (0.5 + 0.5 * (t * 3.0).sin() as f32));
                                ui.ctx().request_repaint_after(Duration::from_millis(50));
                            }
                            // the per cent stands beside it: the ring alone was not recognised as the way back to the window
                            let pct = ui.painter().layout_no_wrap(format!("{:.0} %", (f * 100.0).floor()), egui::FontId::proportional(14.0), pl.text);
                            let (r, resp) = ui.allocate_exact_size(vec2(36.0 + pct.size().x.max(34.0), 30.0), Sense::click());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::i18n::t("Відкрити вікно перебігу")));
                            let p = ui.painter();
                            if resp.hovered() {
                                p.rect_filled(r, 6.0, pl.hover);
                            }
                            p.galley(egui::pos2(r.left() + 32.0, r.center().y - pct.size().y / 2.0), pct, pl.text);
                            let (c, rad) = (egui::pos2(r.left() + 15.0, r.center().y), 11.5);
                            p.circle_stroke(c, rad, egui::Stroke::new(3.0, pl.bar_bg));
                            if f > 0.0 {
                                // an arc from the top clockwise
                                let n = ((f * 48.0).ceil() as usize).max(2);
                                let pts: Vec<egui::Pos2> = (0..=n)
                                    .map(|i| {
                                        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f * i as f32 / n as f32;
                                        c + vec2(a.cos(), a.sin()) * rad
                                    })
                                    .collect();
                                p.add(egui::Shape::line(pts, egui::Stroke::new(3.0, tint)));
                            }
                            // inside — the icon of the action (copying / moving), for a question — a file with a
                            // question mark; when paused the icon is the same but yellow (a pause icon would read as
                            // a “pause” button)
                            let icon = if failing { "triangle-alert" } else if asking { "file-question" } else { match pr.kind { crate::copier::Kind::Copy => "copy", crate::copier::Kind::Move => "move", crate::copier::Kind::Extract => "archive", _ => "eraser" } };
                            if let Some(t) = crate::menuicons::icon_color(ui.ctx(), icon, if stopped { crate::menuicons::tone_color(crate::menuicons::Tone::Yellow) } else { pl.text }) {
                                p.image(t, egui::Rect::from_center_size(c, vec2(12.0, 12.0)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                            }
                            let state = if failing { crate::i18n::t("чекає відповіді: файл не вдалося скопіювати").to_string() } else if asking { crate::i18n::t("чекає відповіді: файл уже існує").to_string() } else if paused { crate::i18n::t("пауза").to_string() } else { String::new() };
                            let resp = resp.on_hover_text(format!("{:.0} % · {txt}{}\n{cur}\n{}", (f * 100.0).floor(), if state.is_empty() { String::new() } else { format!(" · {state}") }, crate::i18n::t("Клацніть, щоб відкрити вікно; права кнопка — пауза й скасування")));
                            if resp.clicked() {
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("copywin-reopen"), true));
                            }
                            resp.context_menu(|ui| {
                                if ui.add(crate::menuicons::gbutton(ui, k!("⛶ Відкрити вікно перебігу")).frame(false)).clicked() {
                                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("copywin-reopen"), true));
                                    ui.close();
                                }
                                if ui.add(crate::menuicons::gbutton(ui, if paused { k!("▶ Продовжити") } else { k!("⏸ Пауза") }).frame(false)).clicked() {
                                    pr.paused.store(!paused, Relaxed);
                                    ui.close();
                                }
                                let red = crate::menuicons::tone_color(crate::menuicons::Tone::Red);
                                if ui.add(crate::menuicons::gbutton_c(ui, k!("✕ Скасувати"), Some(red)).frame(false)).clicked() {
                                    pr.cancel.store(true, Relaxed);
                                    pr.answer(crate::copier::Answer::Cancel, false);
                                    ui.close();
                                }
                            });
                            ui.ctx().request_repaint_after(Duration::from_millis(250));
                        } else if busy > 0 && !quiet {
                            ui.add(egui::Spinner::new());
                            let t = self.jobs.running_title().unwrap_or_default();
                            let txt = if busy > 1 { crate::tr!("{t}  (+{} у черзі)", t, busy - 1) } else { t };
                            let w = (ui.available_width() - used).clamp(0.0, 320.0);
                            ui.allocate_ui(vec2(w, 20.0), |ui| {
                                if ui.add(Label::new(txt).truncate().sense(Sense::click())).clicked() {
                                    a.push(Action::ShowJobs);
                                }
                            });
                            ui.ctx().request_repaint_after(Duration::from_millis(300));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for id in &items[..n_fit] {
                                let x0 = ui.cursor().min.x;
                                draw(ui, a, id);
                                let w = ui.cursor().min.x - x0;
                                if w > 0.0 {
                                    cache.insert(id.clone(), w);
                                }
                            }
                            if n_fit < items.len() {
                                let img = crate::menuicons::icon(ui.ctx(), "chevrons-right", crate::menuicons::Tone::Text);
                                let s = isz * 0.6;
                                let b = match img {
                                    Some(t) => Button::image(Image::new(egui::load::SizedTexture::new(t, vec2(s, s)))),
                                    None => Button::new("»"),
                                };
                                let r = ui.add(b.frame(false)).on_hover_text(crate::i18n::t("Кнопки, що не вмістилися"));
                                egui::Popup::menu(&r).show(|ui| {
                                    ui.set_min_width(190.0);
                                    TB_OVER.store(true, std::sync::atomic::Ordering::Relaxed);
                                    for id in &items[n_fit..] {
                                        draw(ui, a, id);
                                    }
                                    TB_OVER.store(false, std::sync::atomic::Ordering::Relaxed);
                                });
                            }
                        });
                    });
                    cache.insert("#help".into(), help_now);
                    ui.ctx().data_mut(|d| d.insert_temp(wid, cache));
                    let _ = p;
                });
            });
    }

    /// The favorites bar: folder buttons; on the right “Other favorites” and “Quick access”.
    pub(super) fn fav_bar(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        let p = self.active;
        let favs = self.favorites.clone();
        let freq = super::frequent(&self.nav, 12);
        let known = self.known.clone();
        let cur_dir = self.cur_dir(p);
        // the folders' own icons, as in the tree; a drive has its own too
        let mut own = |l: &[PathBuf]| -> Vec<Option<TextureId>> {
            l.iter().map(|f| if f.parent().is_none() { self.icons.real(&ctx, f) } else { self.icons.for_dir(&ctx, f) }).collect()
        };
        let (fav_ic, freq_ic) = (own(&favs), own(&freq));
        let star = "★";
        let known_ic: Vec<Option<TextureId>> = known.iter().map(|(_, k)| self.icons.real(&ctx, k)).collect();
        let dragging = DragAndDrop::payload::<DragFiles>(&ctx).map(|d| d.paths.iter().filter(|p| win::dir_available(p)).cloned().collect::<Vec<_>>());
        egui::Panel::top("favbar")
            .frame(Frame::default().fill(crate::theme::pal().side).inner_margin(Margin::symmetric(8, 2)))
            .show(root, |ui| {
                let a = &mut self.actions;
                let r = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            crate::menuicons::gmenu(ui, k!("📁 Швидкий доступ ▾"), |ui| {
                                for ((n, k), ic) in known.iter().zip(known_ic.iter()) {
                                    mii(ui, a, *ic, crate::menuicons::raw(n), "", Action::Navigate(p, Loc::Dir(k.clone())));
                                }
                                ui.separator();
                                mi(ui, a, k!("Цей ПК"), "", Action::Navigate(p, Loc::ThisPc));
                                mi(ui, a, k!("Кошик"), "", Action::OpenRecycleBin);
                            });
                            crate::menuicons::gmenu(ui, crate::menuicons::raw(crate::tr!("{star} Інше обране ▾", star)), |ui| {
                                if let Some(d) = &cur_dir {
                                    mi(ui, a, k!("★ Додати поточну теку"), "", Action::AddFavorite(d.clone()));
                                    ui.separator();
                                }
                                for (f, ic) in favs.iter().zip(&fav_ic) {
                                    mii(ui, a, *ic, crate::menuicons::raw(f.to_string_lossy()), "", Action::Navigate(p, Loc::Dir(f.clone())));
                                }
                                if !freq.is_empty() {
                                    ui.separator();
                                    ui.label(RichText::new(crate::i18n::t("Часто відвідувані")).small().color(dim()));
                                    for (f, ic) in freq.iter().zip(&freq_ic) {
                                        mii(ui, a, *ic, crate::menuicons::raw(f.to_string_lossy()), "", Action::Navigate(p, Loc::Dir(f.clone())));
                                    }
                                }
                                if !favs.is_empty() {
                                    ui.separator();
                                    crate::menuicons::submenu(ui, k!("Прибрати з обраного"), |ui| {
                                        for f in &favs {
                                            mi(ui, a, crate::menuicons::raw(f.to_string_lossy()), "", Action::RemoveFavorite(f.clone()));
                                        }
                                    });
                                }
                            });
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                // narrow window: the excess is cut off instead of running over the buttons on the
                                // right
                                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                                if favs.is_empty() {
                                    ui.add(
                                        Label::new(
                                            RichText::new(crate::i18n::t("Панель обраного. Перетягніть сюди теки або додайте через правий клік → «Додати в обране»."))
                                                .italics()
                                                .small()
                                                .color(dim()),
                                        )
                                        .truncate(),
                                    );
                                }
                                // space between the folders; those that do not fit go to the “»” menu at the end
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let font = egui::TextStyle::Button.resolve(ui.style());
                                let pad = ui.spacing().button_padding.x * 2.0 + ui.spacing().icon_spacing + 16.0;
                                let gap = ui.spacing().item_spacing.x;
                                let widths: Vec<f32> = favs.iter().map(|f| ctx.fonts_mut(|t| t.layout_no_wrap(Loc::Dir(f.clone()).title(), font.clone(), egui::Color32::WHITE).size().x) + pad).collect();
                                let avail = ui.available_width();
                                let total: f32 = widths.iter().map(|w| w + gap).sum();
                                let shown = if total <= avail {
                                    favs.len()
                                } else {
                                    let mut used = 0.0;
                                    widths.iter().take_while(|w| { used += *w + gap; used <= avail - 32.0 }).count()
                                };
                                for (f, ic) in favs.iter().zip(&fav_ic).take(shown) {
                                    let name = Loc::Dir(f.clone()).title();
                                    let r = ui.add(Button::image_and_text(img(*ic), name).frame(false)).on_hover_text(f.display().to_string());
                                    if r.clicked() {
                                        a.push(Action::Navigate(p, Loc::Dir(f.clone())));
                                    }
                                    if r.middle_clicked() {
                                        a.push(Action::NewTab(p, Loc::Dir(f.clone())));
                                    }
                                    r.context_menu(|ui| {
                                        if ui.button(crate::i18n::t("Відкрити в новій вкладці")).clicked() {
                                            a.push(Action::NewTab(p, Loc::Dir(f.clone())));
                                            ui.close();
                                        }
                                        if ui.button(crate::i18n::t("Прибрати з обраного")).clicked() {
                                            a.push(Action::RemoveFavorite(f.clone()));
                                            ui.close();
                                        }
                                    });
                                }
                                if shown < favs.len() {
                                    crate::menuicons::gmenu(ui, k!("»"), |ui| {
                                        for (f, ic) in favs.iter().zip(&fav_ic).skip(shown) {
                                            mii(ui, a, *ic, crate::menuicons::raw(Loc::Dir(f.clone()).title()), "", Action::Navigate(p, Loc::Dir(f.clone())));
                                        }
                                    })
                                    .response
                                    .on_hover_text(crate::i18n::t("Інші обрані теки"));
                                }
                            });
                        });
                    })
                    .response;
                // dragging folders onto the bar — add to favorites
                if let Some(dirs) = dragging {
                    if !dirs.is_empty() && r.contains_pointer() {
                        ui.painter().rect_stroke(r.rect, 2.0, egui::Stroke::new(1.5_f32, accent()), egui::StrokeKind::Inside);
                        if ui.input(|i| i.pointer.any_released()) {
                            for d in dirs {
                                a.push(Action::AddFavorite(d));
                            }
                        }
                    }
                }
            });
    }

    /// Custom toolbars (0.29): at the top, bottom, left or floating (menus — in `menu_bar`).
    pub(super) fn user_bars(&mut self, root: &mut egui::Ui) {
        use crate::userbars::{BOTTOM, FLOAT, LEFT, TOP};
        let bars: Vec<(usize, String, u8, Vec<String>)> =
            self.nav.user_bars.iter().enumerate().filter(|(_, b)| b.visible && b.place != crate::userbars::MENU).map(|(i, b)| (i, b.name.clone(), b.place, b.items.clone())).collect();
        if bars.is_empty() {
            return;
        }
        let ctx = root.ctx().clone();
        let tips: Vec<Vec<String>> = bars.iter().map(|b| b.3.iter().map(|id| crate::userbars::tip(id, &self.keymap)).collect()).collect();
        let fill = crate::theme::pal().toolbar;
        let a = &mut self.actions;
        let buttons = |ui: &mut Ui, items: &[String], tips: &[String], a: &mut Vec<Action>, vertical: bool| {
            // (a button without a frame has no room of its own)
            ui.spacing_mut().item_spacing = if vertical { vec2(8.0, 6.0) } else { vec2(14.0, 4.0) };
            for (id, tip) in items.iter().zip(tips) {
                if id == "sep" {
                    ui.separator();
                    continue;
                }
                let mut b = crate::userbars::button(ui.ctx(), id).frame(false);
                if vertical {
                    b = b.min_size(vec2(ui.available_width(), 0.0));
                }
                if ui.add(b).on_hover_text(tip).clicked() {
                    a.push(Action::UserItem(id.clone()));
                }
            }
            if items.is_empty() {
                ui.label(RichText::new(crate::i18n::t("(порожня панель)")).small().color(dim()));
            }
        };
        for ((i, name, place, items), tips) in bars.iter().zip(&tips) {
            let frame = Frame::default().fill(fill).inner_margin(Margin::symmetric(6, 3));
            match *place {
                TOP | BOTTOM => {
                    let p = if *place == TOP { egui::Panel::top(format!("ubar{i}")) } else { egui::Panel::bottom(format!("ubar{i}")) };
                    p.frame(frame).show(root, |ui| {
                        ui.horizontal_wrapped(|ui| buttons(ui, items, tips, a, false));
                    });
                }
                LEFT => {
                    egui::Panel::left(format!("ubar{i}")).resizable(false).default_size(120.0).frame(frame).show(root, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name.as_str()).small().color(dim()));
                            buttons(ui, items, tips, a, true)
                        });
                    });
                }
                FLOAT => {
                    let mut open = true;
                    egui::Window::new(name.as_str())
                        .id(egui::Id::NULL.with(("ubar-float", *i)))
                        .open(&mut open)
                        .resizable(false)
                        .collapsible(true)
                        .default_pos(root.max_rect().right_top() + vec2(-320.0, 120.0))
                        .show(&ctx, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.set_max_width(300.0);
                                buttons(ui, items, tips, a, false)
                            });
                        });
                    if !open {
                        a.push(Action::ToggleUserBar(*i));
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit_count;

    #[test]
    fn toolbar_overflow() {
        let w = [Some(100.0), Some(100.0), Some(100.0), Some(100.0)];
        // everything fits — no “»” menu needed
        assert_eq!(fit_count(&w, 400.0, 30.0), 4);
        // does not fit: room for “»” is needed as well
        assert_eq!(fit_count(&w, 399.0, 30.0), 3);
        assert_eq!(fit_count(&w, 320.0, 30.0), 2);
        assert_eq!(fit_count(&w, 50.0, 30.0), 0);
        // the widths have not been measured yet (first frame) — draw everything
        assert_eq!(fit_count(&[None, None], 10.0, 30.0), 2);
        // an unknown button among known ones is counted approximately (120)
        assert_eq!(fit_count(&[Some(100.0), None, Some(500.0)], 300.0, 30.0), 2);
    }
}
