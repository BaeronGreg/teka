//! The “Settings backups” window (0.44): a side panel with four sections — “Save”, “Restore”, “To USB stick”,
//! “Reset”. The logic is in `backups.rs`; the window only collects the choices and gives a `BackupOut`, and `App`
//! writes the settings (`save_config` first).

use crate::backups::{self, Info, GROUPS};
use crate::i18n::t;
use crate::menuicons::Tone;
use egui::{vec2, Align2, Color32, FontId, RichText, Sense, TextEdit};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub enum BackupOut {
    Close,
    /// Save a backup: name, description, groups.
    Save { name: String, note: String, groups: Vec<&'static str> },
    /// Restore from a file (then a restart).
    Restore { path: PathBuf, groups: Vec<&'static str>, replace: bool },
    /// Reset everything except these groups (then a restart).
    Reset(Vec<&'static str>),
    /// A portable copy into this folder (drive) with these groups.
    Portable(PathBuf, Vec<&'static str>),
    /// The backup folder was changed ("" — the default one).
    SetDir(String),
}

type Job = Arc<Mutex<Option<Result<PathBuf, String>>>>;

pub struct BackupWin {
    pub page: u8,
    name: String,
    note: String,
    save_g: Vec<bool>,
    dir: String,
    list: Vec<Info>,
    sel: Option<usize>,
    rest_g: Vec<bool>,
    replace: bool,
    drives: Vec<crate::win::DriveInfo>,
    target: Option<PathBuf>,
    usb_g: Vec<bool>,
    job: Option<Job>,
    done: Option<Result<PathBuf, String>>,
    keep_g: Vec<bool>,
    confirm: bool,
    /// The message under the buttons (success or an error).
    pub msg: Option<(String, bool)>,
}

const PAGES: [(&str, crate::i18n::TextKey, Tone); 4] = [
    ("save", k!("Зберегти"), Tone::Blue),
    ("history", k!("Відновити"), Tone::Green),
    ("hard-drive", k!("На флешку"), Tone::Yellow),
    ("rotate-ccw", k!("Скинути"), Tone::Red),
];

fn dir_text(own: &str) -> String {
    if own.trim().is_empty() { crate::settings::default_backup_dir().display().to_string() } else { own.trim().to_string() }
}

/// USB sticks, memory cards and USB drives (including those Windows shows as ordinary drives), except the system
/// one.
fn removable() -> Vec<crate::win::DriveInfo> {
    use crate::win::DriveKind;
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    crate::win::drives()
        .into_iter()
        .filter(|d| d.total > 0 && !d.root.to_string_lossy().to_uppercase().starts_with(&sys))
        .filter(|d| {
            let letter = d.root.to_string_lossy().chars().next().unwrap_or('C');
            d.kind == DriveKind::Removable || (matches!(d.kind, DriveKind::Hdd | DriveKind::Ssd) && crate::win::is_usb(letter))
        })
        .collect()
}

impl BackupWin {
    pub fn new(own_dir: &str) -> Self {
        let dir = dir_text(own_dir);
        let n = GROUPS.len();
        let drives = removable();
        BackupWin {
            page: 0,
            name: backups::default_name(),
            note: String::new(),
            save_g: vec![true; n],
            list: backups::list(std::path::Path::new(&dir)),
            dir,
            sel: None,
            rest_g: vec![true; n],
            replace: false,
            target: drives.first().map(|d| d.root.clone()),
            drives,
            // tabs are paths of this PC, on another one they are mostly not needed
            usb_g: GROUPS.iter().map(|g| g.key != "tabs").collect(),
            job: None,
            done: None,
            keep_g: GROUPS.iter().map(|g| g.key != backups::REST).collect(),
            confirm: false,
            msg: None,
        }
    }

    pub fn refresh(&mut self) {
        let path = self.sel.and_then(|i| self.list.get(i)).map(|i| i.path.clone());
        self.list = backups::list(std::path::Path::new(&self.dir));
        self.sel = path.and_then(|p| self.list.iter().position(|i| i.path == p));
    }

    /// Start a portable copy in the background (`App` has already written the settings).
    pub fn start_portable(&mut self, dest: PathBuf, groups: Vec<&'static str>) {
        let job: Job = Arc::new(Mutex::new(None));
        let j = job.clone();
        std::thread::spawn(move || {
            let r = backups::make_portable(&dest, &groups);
            *j.lock().unwrap() = Some(r);
        });
        self.job = Some(job);
        self.done = None;
    }

    fn chosen(v: &[bool]) -> Vec<&'static str> {
        GROUPS.iter().zip(v).filter(|(_, on)| **on).map(|(g, _)| g.key).collect()
    }

    pub fn ui(&mut self, ctx: &egui::Context, text_focus: &mut bool) -> Option<BackupOut> {
        let pl = crate::theme::pal();
        let mut out = None;
        let mut open = true;
        let finished = self.job.as_ref().and_then(|j| j.lock().unwrap().take());
        if let Some(r) = finished {
            self.done = Some(r);
            self.job = None;
        } else if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        egui::Window::new(t("Резервні копії налаштувань"))
            .id(egui::Id::unique("backup-win"))
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - vec2(390.0, 260.0))
            .open(&mut open)
            .show(ctx, |ui| {
                crate::app::dialog_style(ui);
                crate::app::dialog_modal(ui);
                ui.horizontal_top(|ui| {
                    // the side panel of sections
                    ui.vertical(|ui| {
                        ui.set_width(132.0);
                        for (i, (icon, label, tone)) in PAGES.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(132.0, 66.0), Sense::click());
                            let on = self.page == i as u8;
                            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label.t()));
                            if on {
                                ui.painter().rect_filled(r, 6, pl.accent.gamma_multiply(0.35));
                                ui.painter().rect_stroke(r, 6, egui::Stroke::new(1.0, pl.accent), egui::StrokeKind::Inside);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, 6, pl.hover);
                            }
                            if let Some(tex) = crate::menuicons::icon(ui.ctx(), icon, *tone) {
                                let ir = egui::Rect::from_center_size(r.center_top() + vec2(0.0, 22.0), vec2(26.0, 26.0));
                                ui.painter().image(tex, ir, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            ui.painter().text(r.center_bottom() - vec2(0.0, 13.0), Align2::CENTER_CENTER, label.t(), FontId::proportional(13.5), if on { pl.text } else { pl.dim });
                            if resp.clicked() && !on {
                                self.page = i as u8;
                                self.confirm = false;
                                self.msg = None;
                                if i == 1 {
                                    self.refresh();
                                }
                                if i == 2 {
                                    self.drives = removable();
                                }
                            }
                        }
                    });
                    // the border between the side panel and the page
                    let x = ui.cursor().left() + 4.0;
                    let top = ui.min_rect().top();
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width(600.0);
                        ui.set_min_height(470.0);
                        match self.page {
                            0 => self.save_page(ui, &mut out, text_focus),
                            1 => self.restore_page(ui, &mut out, text_focus),
                            2 => self.usb_page(ui, &mut out),
                            _ => self.reset_page(ui, &mut out),
                        }
                        if let Some((m, ok)) = &self.msg {
                            ui.add_space(4.0);
                            ui.label(RichText::new(m).color(if *ok { pl.dim } else { pl.error }));
                        }
                    });
                    let bottom = ui.min_rect().bottom();
                    ui.painter().vline(x, top..=bottom, egui::Stroke::new(1.0, pl.line));
                });
            });
        if !open || crate::app::esc_closes(ctx) {
            out = Some(BackupOut::Close);
        }
        out
    }

    fn heading(ui: &mut egui::Ui, s: crate::i18n::TextKey) {
        ui.label(RichText::new(s.t()).strong().size(15.0).color(crate::theme::pal().accent));
    }

    /// The backup folder field with “Browse…” and “Open”; a change gives `SetDir`.
    fn dir_row(&mut self, ui: &mut egui::Ui, out: &mut Option<BackupOut>, tf: &mut bool) {
        ui.label(t("Тека копій:"));
        ui.horizontal(|ui| {
            let w = crate::app::width_before(ui, &[t("Огляд…"), t("Відкрити")]);
            let r = ui.add_sized([w, 28.0], TextEdit::singleline(&mut self.dir));
            if r.has_focus() {
                *tf = true;
            }
            let mut changed = r.lost_focus();
            if ui.button(t("Огляд…")).clicked() {
                if let Some(p) = crate::install::pick_folder_titled(std::path::Path::new(&self.dir), t("Тека резервних копій")) {
                    self.dir = p.display().to_string();
                    changed = true;
                }
            }
            if ui.button(t("Відкрити")).clicked() {
                let _ = std::fs::create_dir_all(&self.dir);
                crate::win::run_verb("open", &self.dir, "", None);
            }
            if changed {
                let d = self.dir.trim().trim_matches('"').to_string();
                let own = if d.is_empty() || std::path::Path::new(&d) == crate::settings::default_backup_dir() { String::new() } else { d };
                self.dir = dir_text(&own);
                *out = Some(BackupOut::SetDir(own));
                self.refresh();
            }
        });
        ui.label(RichText::new(t("Копії поза теками програми переживуть перевстановлення «Теки» й Windows (напр. інший диск чи хмарна тека).")).small().color(crate::theme::pal().dim));
    }

    fn groups(ui: &mut egui::Ui, v: &mut [bool], avail: Option<&[&'static str]>) {
        let was = ui.spacing().clone();
        crate::app::close_lines(ui);
        for (g, on) in GROUPS.iter().zip(v.iter_mut()) {
            let ok = avail.is_none_or(|a| a.contains(&g.key));
            let mut val = *on && ok;
            ui.add_enabled(ok, egui::Checkbox::new(&mut val, g.name.t()));
            if ok {
                *on = val;
            }
        }
        *ui.spacing_mut() = was;
    }

    fn bottom_button(ui: &mut egui::Ui, label: crate::i18n::TextKey, enabled: bool) -> bool {
        let mut clicked = false;
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            clicked = ui.add_enabled(enabled, crate::app::main_button(label.t()).min_size(vec2(110.0, 28.0))).clicked();
        });
        clicked
    }

    fn save_page(&mut self, ui: &mut egui::Ui, out: &mut Option<BackupOut>, tf: &mut bool) {
        Self::heading(ui, k!("Куди зберегти"));
        ui.label(t("Назва копії:"));
        let r = ui.add(TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
        if r.has_focus() {
            *tf = true;
        }
        self.dir_row(ui, out, tf);
        ui.add_space(4.0);
        Self::heading(ui, k!("Що зберегти"));
        Self::groups(ui, &mut self.save_g, None);
        ui.add_space(4.0);
        Self::heading(ui, k!("Опис"));
        let r = ui.add(TextEdit::multiline(&mut self.note).hint_text(t("необов'язково — напр. «перед зміною панелей»")).desired_rows(3).desired_width(f32::INFINITY));
        if r.has_focus() {
            *tf = true;
        }
        let groups = Self::chosen(&self.save_g);
        if Self::bottom_button(ui, k!("Зберегти"), !groups.is_empty()) {
            *out = Some(BackupOut::Save { name: self.name.clone(), note: self.note.clone(), groups });
        }
    }

    fn restore_page(&mut self, ui: &mut egui::Ui, out: &mut Option<BackupOut>, tf: &mut bool) {
        let pl = crate::theme::pal();
        Self::heading(ui, k!("Звідки відновити"));
        self.dir_row(ui, out, tf);
        // the list of backups: name (description), date
        let w = ui.available_width();
        egui::Frame::new().fill(pl.list_bg).stroke(egui::Stroke::new(1.0, pl.line)).corner_radius(4).inner_margin(2).show(ui, |ui| {
            ui.set_width(w - 4.0);
            let (hr, _) = ui.allocate_exact_size(vec2(w - 4.0, 22.0), Sense::hover());
            let f = FontId::proportional(13.0);
            ui.painter().text(hr.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, t("Назва"), f.clone(), pl.dim);
            ui.painter().text(hr.right_center() - vec2(150.0, 0.0), Align2::LEFT_CENTER, t("Дата"), f.clone(), pl.dim);
            egui::ScrollArea::vertical().id_salt("bk-list").max_height(176.0).min_scrolled_height(176.0).auto_shrink([false, false]).show(ui, |ui| {
                if self.list.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t("У цій теці копій немає.")).color(pl.dim));
                }
                for (i, b) in self.list.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(w - 16.0, 22.0), Sense::click());
                    if self.sel == Some(i) {
                        ui.painter().rect_filled(r, 3, pl.accent.gamma_multiply(0.45));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 3, pl.hover);
                    }
                    let mut name = b.name.clone();
                    if b.auto {
                        name = crate::tr!("{} (автоматична)", name);
                    }
                    if !b.note.is_empty() {
                        name = format!("{name} — {}", b.note.lines().next().unwrap_or(""));
                    }
                    let clip = egui::Rect::from_min_max(r.min, egui::pos2(r.right() - 156.0, r.bottom()));
                    ui.painter().with_clip_rect(clip).text(r.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, name, f.clone(), pl.text);
                    ui.painter().text(r.right_center() - vec2(146.0, 0.0), Align2::LEFT_CENTER, crate::model::fmt_time(Some(b.time)), f.clone(), pl.dim);
                    let resp = if b.note.is_empty() { resp } else { resp.on_hover_text(&b.note) };
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.sel == Some(i), &b.name));
                    if resp.clicked() {
                        self.sel = Some(i);
                        self.confirm = false;
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.button(t("Інший файл…")).clicked() {
                if let Some(p) = crate::win::open_file_dialog(t("Відновити налаштування з копії"), Some(std::path::Path::new(&self.dir)), &[(t("Налаштування «Теки» (*.json)"), "*.json")]) {
                    match backups::info(&p) {
                        Some(i) => {
                            self.list.insert(0, i);
                            self.sel = Some(0);
                        }
                        None => self.msg = Some((t("Це не файл налаштувань «Теки»").into(), false)),
                    }
                }
            }
            if ui.button(t("Оновити")).clicked() {
                self.refresh();
            }
        });
        Self::heading(ui, k!("Що відновити"));
        let avail = self.sel.and_then(|i| self.list.get(i)).map(|b| b.groups.clone());
        ui.add_enabled_ui(!self.replace, |ui| Self::groups(ui, &mut self.rest_g, avail.as_deref()));
        ui.checkbox(&mut self.replace, t("Замінити налаштування повністю (чого немає в копії — стане типовим)"));
        let groups: Vec<&'static str> = Self::chosen(&self.rest_g).into_iter().filter(|k| avail.as_ref().is_some_and(|a| a.contains(k))).collect();
        let ready = self.sel.is_some() && (self.replace || !groups.is_empty());
        if self.confirm {
            self.confirm_row(ui, k!("Налаштування з копії застосуються одразу; поточні перед цим збережуться копією."), k!("Так, відновити"), |s| {
                s.sel.and_then(|i| s.list.get(i)).map(|b| BackupOut::Restore { path: b.path.clone(), groups: groups.clone(), replace: s.replace })
            }, out);
        } else if Self::bottom_button(ui, k!("Відновити…"), ready) {
            self.confirm = true;
        }
    }

    fn confirm_row(&mut self, ui: &mut egui::Ui, text: crate::i18n::TextKey, yes: crate::i18n::TextKey, act: impl FnOnce(&Self) -> Option<BackupOut>, out: &mut Option<BackupOut>) {
        ui.add_space(8.0);
        ui.label(RichText::new(text.t()).color(crate::theme::pal().error));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(t("Ні")).clicked() {
                self.confirm = false;
            }
            let b = egui::Button::new(RichText::new(yes.t()).color(egui::Color32::WHITE).strong()).fill(crate::theme::pal().error);
            if ui.add(b).clicked() {
                *out = act(self);
                self.confirm = false;
            }
        });
    }

    fn usb_page(&mut self, ui: &mut egui::Ui, out: &mut Option<BackupOut>) {
        let pl = crate::theme::pal();
        Self::heading(ui, k!("Куди записати"));
        let w = ui.available_width();
        egui::Frame::new().fill(pl.list_bg).stroke(egui::Stroke::new(1.0, pl.line)).corner_radius(4).inner_margin(4).show(ui, |ui| {
            ui.set_width(w - 8.0);
            ui.set_min_height(86.0);
            if self.drives.is_empty() {
                ui.label(RichText::new(t("Флешок і знімних дисків не знайдено.")).color(pl.dim));
            }
            let mut rows: Vec<(PathBuf, String)> = self
                .drives
                .iter()
                .map(|d| (d.root.clone(), format!("{}   {}   {}", d.root.display(), crate::tr!("{} вільно", crate::model::fmt_size(d.free)), d.name)))
                .collect();
            if let Some(tg) = &self.target {
                if !rows.iter().any(|r| &r.0 == tg) {
                    rows.push((tg.clone(), tg.display().to_string()));
                }
            }
            for (p, label) in rows {
                if ui.selectable_label(self.target.as_ref() == Some(&p), label).clicked() {
                    self.target = Some(p);
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button(t("Оновити")).clicked() {
                self.drives = removable();
            }
            if ui.button(t("Інша тека…")).clicked() {
                let start = self.target.clone().unwrap_or_else(|| PathBuf::from("C:\\"));
                if let Some(p) = crate::install::pick_folder_titled(&start, t("Куди записати портативну «Теку»")) {
                    self.target = Some(p);
                }
            }
        });
        ui.add_space(4.0);
        Self::heading(ui, k!("Що взяти з собою"));
        Self::groups(ui, &mut self.usb_g, None);
        ui.label(RichText::new(t("Без позначок — чиста «Тека» з типовими налаштуваннями. Автозапуск, фоновий режим і заміна Провідника стосуються цього ПК і не переносяться.")).small().color(pl.dim));
        ui.add_space(4.0);
        if let Some(tg) = &self.target {
            ui.label(crate::tr!("Буде створено «{}» — портативна «Тека»: налаштування поруч з програмою, на іншому ПК нічого встановлювати не треба.", tg.join("Teka").join("Teka.exe").display()));
        }
        ui.label(RichText::new(crate::tr!("Потрібно місця: {}", crate::model::fmt_size(backups::portable_size()))).color(pl.dim));
        if self.job.is_some() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("Копіювання…"));
            });
        } else {
            match &self.done {
                Some(Ok(p)) => {
                    let p = p.clone();
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("Відкрити теку")).clicked() {
                            if let Some(d) = p.parent() {
                                crate::win::run_verb("open", &d.to_string_lossy(), "", None);
                            }
                        }
                        // a long path would stretch the window for good
                        ui.add(egui::Label::new(RichText::new(crate::tr!("Готово: {}", p.display())).color(pl.dim)).truncate()).on_hover_text(p.display().to_string());
                    });
                }
                Some(Err(e)) => {
                    ui.add_space(8.0);
                    ui.label(RichText::new(e).color(pl.error));
                }
                None => {}
            }
            if Self::bottom_button(ui, k!("Записати"), self.target.is_some()) {
                if let Some(tg) = self.target.clone() {
                    *out = Some(BackupOut::Portable(tg, Self::chosen(&self.usb_g)));
                }
            }
        }
    }

    fn reset_page(&mut self, ui: &mut egui::Ui, out: &mut Option<BackupOut>) {
        let pl = crate::theme::pal();
        Self::heading(ui, k!("Скинути налаштування"));
        ui.label(t("Усі налаштування, крім позначених нижче, стануть типовими."));
        ui.label(RichText::new(t("Поточні налаштування перед цим збережуться копією — скидання можна скасувати в розділі «Відновити».")).color(pl.dim));
        ui.add_space(4.0);
        Self::heading(ui, k!("Лишити як є"));
        Self::groups(ui, &mut self.keep_g, None);
        ui.label(RichText::new(t("Окрему сторінку налаштувань можна скинути кнопкою «↺ Типові для сторінки» у вікні «Налаштування».")).small().color(pl.dim));
        let keep = Self::chosen(&self.keep_g);
        if self.confirm {
            let text = if keep.is_empty() { k!("Скинути все до заводських?") } else { k!("Скинути решту налаштувань до заводських?") };
            self.confirm_row(ui, text, k!("Так, скинути"), |_| Some(BackupOut::Reset(keep.clone())), out);
        } else if Self::bottom_button(ui, k!("Скинути…"), true) {
            self.confirm = true;
        }
    }
}
