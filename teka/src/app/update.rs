//! Вікно оновлення: перевірка, опис нової версії, завантаження, заміна exe й перезапуск.

use super::*;
use crate::update::State;

impl App {
    /// Вікно журналу збоїв (0.44.4): після збою — запис минулого запуску, з меню — увесь журнал.
    /// Нічого не надсилається само: «Повідомити на GitHub» відкриває сторінку нового issue з уже вписаним звітом.
    pub(super) fn crash_ui(&mut self, ctx: &egui::Context) {
        let Some((text, fresh)) = &self.crash_report else { return };
        let (text, fresh) = (text.clone(), *fresh);
        let mut open = true;
        let mut close = false;
        let title = if fresh { crate::i18n::t("«Тека» минулого разу закрилася через помилку") } else { crate::i18n::t("Журнал збоїв") };
        egui::Window::new(title).collapsible(false).resizable(true).default_width(760.0).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).open(&mut open).show(ctx, |ui| {
            if fresh {
                ui.add(Label::new(crate::i18n::t("Запис про збій збережено лише на цьому комп'ютері. Якщо хочете допомогти виправити помилку — скопіюйте звіт і додайте його до повідомлення на GitHub (перегляньте, чи немає в ньому нічого особистого).")).wrap());
                ui.add_space(6.0);
            }
            if text.trim().is_empty() {
                ui.label(RichText::new(crate::i18n::t("Збоїв не було.")).color(dim()));
            } else {
                // увесь журнал: висота — більша частина вікна «Теки», не 280 пікс., як раніше
                let h = (ctx.content_rect().height() * 0.65).max(280.0);
                egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h.min(420.0)).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(&text).monospace().small()).wrap());
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if !text.trim().is_empty() {
                    if ui.button(crate::i18n::t("Копіювати звіт")).clicked() {
                        ctx.copy_text(text.clone());
                        self.status(crate::i18n::t("Звіт скопійовано"));
                    }
                    if ui.button(crate::i18n::t("Повідомити на GitHub")).on_hover_text(crate::i18n::t("Відкриває нове повідомлення про помилку на GitHub, уже з найновішим записом звіту — перегляньте його й надішліть. Увесь звіт також копіюється (Ctrl+V).")).clicked() {
                        ctx.copy_text(text.clone());
                        crate::win::open_url(&crate::crashlog::issue_url(&text));
                    }
                }
                if ui.button(crate::i18n::t("Відкрити теку журналу")).clicked() {
                    let _ = std::process::Command::new("explorer").arg(crate::config::data_dir()).spawn();
                }
                if ui.button(crate::i18n::t("Закрити")).clicked() {
                    close = true;
                }
            });
        });
        if !open || close {
            self.crash_report = None;
        }
    }

    /// Кроки оновлення, що не залежать від вікна: викликається з `App::logic`, бо для згорнутого чи схованого
    /// вікна `App::ui` не працює — exe вже замінено, а стара «Тека» лишалася поруч із новою.
    pub(super) fn update_steps(&mut self) {
        match crate::update::state() {
            // файл готовий: зберегти налаштування, замінити exe, запустити нову версію
            State::Ready(r) => {
                self.save_config();
                crate::config::flush();
                if self.nav.backup_auto {
                    let _ = crate::settings::auto_backup(self.nav.backup_keep as usize, true);
                }
                crate::update::apply_async(r);
            }
            State::Applied => {
                self.save_config();
                crate::config::flush();
                crate::system::restart();
            }
            _ => {}
        }
    }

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
                State::Ready(_) | State::Applied => {}
                State::Applying(r) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::tr!("Встановлення «Теки» {}…", r.version));
                    });
                    ui.label(RichText::new(crate::i18n::t("Якщо Windows питає дозволу на зміни — підтвердіть; після цього «Тека» перезапуститься сама.")).small().color(dim()));
                }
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
