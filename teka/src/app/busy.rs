//! “The file is in use”: which programs hold it, with a way to close or to end them. Stands in the question of a copy
//! (`error_dialog`) and in a window of its own after renaming.

use super::*;
use crate::win::{Holder, Who};

type Found = Arc<Mutex<Option<Option<Vec<Holder>>>>>;

pub(crate) struct Busy {
    pub file: PathBuf,
    /// A folder: Windows names only programs that hold files.
    dir: bool,
    /// What the thread has found (the outer `None` — it is still looking).
    found: Found,
    looking: bool,
    next: Instant,
    list: Option<Option<Vec<Holder>>>,
    /// “End” has been pressed for this one: the question about it.
    sure: Option<Holder>,
    /// Asked to close, and when: it may be asking about unsaved work.
    asked: Option<(Holder, Instant)>,
    said: Option<String>,
}

impl Busy {
    pub fn new(file: PathBuf) -> Self {
        Busy { dir: crate::win::look(&file) == Some(crate::win::Kind::Dir), file, found: Arc::default(), looking: false, next: Instant::now(), list: None, sure: None, asked: None, said: None }
    }

    fn look(&mut self, ctx: &egui::Context) {
        if let Some(l) = self.found.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.looking = false;
            self.next = Instant::now() + Duration::from_secs(1);
            // the one that was asked about has gone by itself
            if let Some(v) = &l {
                if self.sure.as_ref().is_some_and(|s| !v.iter().any(|h| h.same(s))) {
                    self.sure = None;
                }
            }
            self.list = Some(l);
        }
        if !self.looking && Instant::now() >= self.next {
            self.looking = true;
            let (file, found, ctx) = (self.file.clone(), self.found.clone(), ctx.clone());
            let r = std::thread::Builder::new().name("holders".into()).spawn(move || {
                *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(crate::win::holders(&file));
                ctx.request_repaint();
            });
            if r.is_err() {
                self.looking = false;
                self.next = Instant::now() + Duration::from_secs(5);
            }
        }
        if !self.looking {
            ctx.request_repaint_after(self.next.saturating_duration_since(Instant::now()) + Duration::from_millis(20));
        }
    }

    /// The list with its buttons. `certain` — the file is surely in use; otherwise nothing is said when nobody is found.
    pub fn ui(&mut self, ui: &mut egui::Ui, certain: bool) {
        self.look(ui.ctx());
        let pl = crate::theme::pal();
        let line = |ui: &mut egui::Ui, s: &str, c: Color32| ui.add(egui::Label::new(RichText::new(s).color(c)).wrap());
        let list = match &self.list {
            None => {
                if certain {
                    line(ui, crate::i18n::t("Дізнаюся, яка програма тримає файл…"), pl.dim);
                }
                return;
            }
            Some(Some(v)) if !v.is_empty() => v.clone(),
            Some(Some(_)) if self.asked.is_some() => {
                line(ui, crate::i18n::t("Файл уже вільний. Натисніть «Повторити»."), pl.text);
                return;
            }
            Some(_) => {
                if certain && self.dir {
                    line(ui, crate::i18n::t("Теку тримає програма, що в ній працює, наприклад термінал чи редактор. Windows не каже, яка саме: закрийте її й натисніть «Повторити»."), pl.dim);
                } else if certain {
                    line(ui, crate::i18n::t("Windows не каже, яка програма тримає файл. Можливо, він відкритий на іншому комп'ютері."), pl.dim);
                }
                return;
            }
        };
        if let Some(h) = self.sure.clone() {
            line(ui, &crate::tr!("Завершити «{}»? Усе, що в цій програмі не збережено, пропаде.", h.name), pl.error);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(crate::i18n::t("Завершити програму")).min_size(vec2(0.0, 28.0))).clicked() {
                    self.said = crate::win::end(&h).err().map(|e| crate::tr!("Не вдалося завершити «{}»: {}", h.name, io_err(&e)));
                    self.asked = Some((h.clone(), Instant::now()));
                    self.sure = None;
                    self.next = Instant::now() + Duration::from_millis(300);
                }
                if ui.add(egui::Button::new(crate::i18n::t("Не завершувати")).min_size(vec2(0.0, 28.0))).clicked() {
                    self.sure = None;
                }
            });
            return;
        }
        line(ui, crate::i18n::t("Файл тримає:"), pl.dim);
        egui::ScrollArea::vertical().id_salt("holders").max_height(150.0).min_scrolled_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
            for h in &list {
                let why = match h.who {
                    Who::Program => None,
                    Who::Own => Some(crate::i18n::t("Це сама «Тека»: закрийте перегляд цього файлу.")),
                    Who::Explorer => Some(crate::i18n::t("Закрийте його вікно з цим файлом.")),
                    Who::Service => Some(crate::i18n::t("Служба Windows: «Тека» її не чіпає.")),
                    Who::System => Some(crate::i18n::t("Частина Windows: «Тека» її не чіпає.")),
                };
                ui.push_id(h.pid, |ui| {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if why.is_none() {
                            let r = ui.add(egui::Button::new(crate::i18n::t("Завершити…")).min_size(vec2(0.0, 26.0))).on_hover_text(crate::i18n::t("Припинити програму негайно, без збереження"));
                            if r.clicked() {
                                (self.sure, self.said) = (Some(h.clone()), None);
                            }
                            if h.window && ui.add(egui::Button::new(crate::i18n::t("Закрити")).min_size(vec2(0.0, 26.0))).on_hover_text(crate::i18n::t("Попросити програму закрити всі її вікна: про незбережене вона запитає сама")).clicked() {
                                self.said = crate::win::ask_to_close(h).err().map(|e| crate::tr!("Не вдалося закрити «{}»: {}", h.name, io_err(&e)));
                                self.asked = Some((h.clone(), Instant::now()));
                                self.next = Instant::now() + Duration::from_millis(300);
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let text = if h.exe.is_empty() || h.exe == h.name { h.name.clone() } else { format!("{}  ({})", h.name, h.exe) };
                            ui.add(egui::Label::new(RichText::new(&text).strong()).truncate()).on_hover_text(&text);
                        });
                    });
                    if let Some(w) = why {
                        line(ui, w, pl.dim);
                    }
                });
            }
        });
        if let Some(s) = &self.said {
            line(ui, s, pl.error);
        } else if let Some((h, t)) = self.asked.as_ref().filter(|(h, _)| list.iter().any(|x| x.same(h))) {
            if t.elapsed() > Duration::from_secs(2) {
                line(ui, &crate::tr!("«{}» ще не закрилася: можливо, вона питає про незбережене.", h.name), pl.text);
            }
        }
    }
}

impl App {
    /// A rename by hand that failed because a file is open somewhere: says who holds it. `false` — it was something else.
    pub(super) fn ask_busy(&mut self, path: PathBuf, name: String) -> bool {
        // beside the window: a folder on a slow server may take long; then the line at the bottom is all there is
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        let _ = std::thread::Builder::new().name("in-the-way".into()).spawn(move || tx.send(crate::copier::in_the_way(&p, &mut 2000)));
        let Ok(Some((file, 32 | 33))) = rx.recv_timeout(Duration::from_millis(700)) else { return false };
        self.dialog = Some(Dialog::Busy { path, name, who: Box::new(Busy::new(file)) });
        true
    }

    pub(super) fn busy_dialog(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Busy { path, name, who }) = &mut self.dialog else { return };
        let (mut open, mut again, mut close) = (true, false, false);
        let pl = crate::theme::pal();
        egui::Window::new(crate::i18n::t("Не вдалося перейменувати")).id(egui::Id::unique("busy-dialog")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -60.0]).open(&mut open).show(ctx, |ui| {
            dialog_style(ui);
            dialog_modal(ui);
            ui.set_width(520.0);
            let fname = who.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(crate::tr!("«{}» відкрито в іншій програмі", fname)).strong().size(15.5)).wrap());
            if who.file != *path {
                ui.add(egui::Label::new(RichText::new(who.file.display().to_string()).small().color(pl.dim)).truncate()).on_hover_text(who.file.display().to_string());
            }
            ui.add_space(4.0);
            who.ui(ui, true);
            ui.add_space(8.0);
            match dialog_buttons(ui, Some((crate::i18n::t("Повторити"), true)), crate::i18n::t("Скасувати"), |_| {}) {
                Some(true) => again = true,
                Some(false) => close = true,
                None => {}
            }
        });
        if again {
            let (path, name) = (path.clone(), name.clone());
            self.dialog = None;
            self.rename_typed(path, name);
        } else if close || !open || esc_closes(ctx) {
            self.dialog = None;
        }
    }
}
