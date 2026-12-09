//! Вікно оновлення: перевірка, опис нової версії, завантаження, заміна exe й перезапуск.

use super::*;
use crate::update::State;

impl App {
    pub(super) fn update_ui(&mut self, ctx: &egui::Context) {
        if crate::update::take_fresh() {
            // перевірка під час запуску показує вікно лише коли є нова версія, яку не просили пропустити
            if let State::Available(r) = crate::update::state() {
                if r.version != self.nav.update_skip {
                    self.update_win = true;
                }
            }
        }
        if !self.update_win {
            return;
        }
        let st = crate::update::state();
        // файл готовий: зберегти налаштування, замінити exe, запустити нову версію
        if let State::Ready(_) = &st {
            self.save_config();
            if self.nav.backup_auto {
                let _ = crate::settings::auto_backup(self.nav.backup_keep as usize, true);
            }
            match crate::update::apply() {
                Ok(()) => crate::system::restart(),
                Err(e) => {
                    crate::update::fail(crate::tr!("Не вдалося оновити: {e}", e));
                    return;
                }
            }
        }
        let mut open = true;
        let mut close = false;
        egui::Window::new(crate::i18n::t("Оновлення «Теки»")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).open(&mut open).show(ctx, |ui| {
            ui.set_width(460.0);
            let cur = crate::update::current();
            match st {
                State::Idle | State::Checking => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::i18n::t("Перевірка нової версії на GitHub…"));
                    });
                }
                State::UpToDate => {
                    ui.label(crate::tr!("Встановлено останню версію — {cur}.", cur));
                    ui.add_space(8.0);
                    if ui.button(crate::i18n::t("Закрити")).clicked() {
                        close = true;
                    }
                }
                State::Available(r) => {
                    ui.heading(crate::tr!("Доступна «Тека» {}", r.version));
                    let size = if r.size > 0 { format!(" · {}", crate::model::fmt_size(r.size)) } else { String::new() };
                    ui.label(RichText::new(crate::tr!("У вас версія {cur}{size}", cur, size)).color(dim()));
                    if !r.notes.trim().is_empty() {
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                            ui.add(Label::new(r.notes.replace("**", "")).wrap());
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(crate::menuicons::gbutton(ui, crate::i18n::t("⬇ Оновити й перезапустити"))).clicked() {
                            crate::update::download(r.clone());
                        }
                        if ui.button(crate::i18n::t("Пізніше")).clicked() {
                            close = true;
                        }
                        if ui.button(crate::i18n::t("Пропустити цю версію")).on_hover_text(crate::i18n::t("Не нагадувати про цю версію під час запуску. «Довідка → Перевірити оновлення» покаже її знову.")).clicked() {
                            self.nav.update_skip = r.version.clone();
                            self.save_config();
                            close = true;
                        }
                    });
                }
                State::Downloading(r) => {
                    let done = crate::update::done();
                    let f = if r.size > 0 { done as f32 / r.size as f32 } else { 0.0 };
                    ui.label(crate::tr!("Завантаження «Теки» {}…", r.version));
                    ui.add(egui::ProgressBar::new(f.clamp(0.0, 1.0)).show_percentage());
                    ui.label(RichText::new(crate::tr!("{} з {}", crate::model::fmt_size(done), crate::model::fmt_size(r.size))).small().color(dim()));
                    ui.add_space(6.0);
                    if ui.button(crate::i18n::t("Скасувати")).clicked() {
                        crate::update::cancel();
                    }
                    ui.label(RichText::new(crate::i18n::t("Після завантаження «Тека» перезапуститься сама; вкладки збережуться.")).small().color(dim()));
                }
                State::Ready(_) => {}
                State::Failed(e) => {
                    crate::menuicons::glabel(ui, &format!("⚠ {e}"), Some(crate::theme::pal().status), |t| RichText::new(t));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(crate::i18n::t("Спробувати ще")).clicked() {
                            crate::update::check();
                        }
                        if ui.button(crate::i18n::t("Закрити")).clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
        if !open || close {
            self.update_win = false;
            // закрите вікно не має лишати завантаження у фоні
            if matches!(crate::update::state(), State::Downloading(_)) {
                crate::update::cancel();
            }
        }
    }
}
