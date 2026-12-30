//! The update window: checking, the description of the new version, downloading, replacing the exe and restarting.

use super::*;
use crate::update::State;

/// Release notes without the marks of Markdown.
fn plain_notes(s: &str) -> String {
    s.replace("**", "").replace('`', "").lines().map(|l| l.strip_prefix("- ").map_or(l.to_string(), |r| format!("• {r}")).replace('*', "")).collect::<Vec<_>>().join("\n")
}

impl App {
    /// The crash log window (0.44.4): after a crash — the entry of the previous run, from the menu — the whole log.
    /// Nothing is sent by itself: “Report on GitHub” opens the page of a new issue with the report already filled
    /// in.
    pub(super) fn crash_ui(&mut self, ctx: &egui::Context) {
        let Some((text, fresh)) = &self.crash_report else { return };
        let (text, fresh) = (text.clone(), *fresh);
        let t = crate::i18n::t;
        let mut open = true;
        let mut close = false;
        let title = if fresh { t("«Тека» минулого разу закрилася через помилку") } else { t("Журнал збоїв") };
        let entries = crate::crashlog::entries(&text);
        // (0.46.8) of a fixed width, every crash is a separate card with a “Report on GitHub” button; before, it was
        // solid text 760 px wide, and the window stretched
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).open(&mut open).show(ctx, |ui| {
            dialog_style(ui);
            ui.set_width(560.0);
            if fresh {
                ui.add(Label::new(t("Запис про збій збережено лише на цьому комп'ютері. Щоб допомогти виправити помилку, натисніть «Повідомити на GitHub»: відкриється нове повідомлення з уже вписаним звітом — перегляньте, чи немає в ньому нічого особистого, і надішліть.")).wrap());
                ui.add_space(4.0);
            }
            if entries.is_empty() {
                ui.label(RichText::new(t("Збоїв не було.")).color(dim()));
            } else {
                let h = (ctx.content_rect().height() * 0.6).clamp(160.0, 520.0);
                egui::ScrollArea::vertical().max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, e) in entries.iter().enumerate() {
                        let c = crate::crashlog::Card::from(e);
                        egui::Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(Label::new(RichText::new(&c.what).strong()).truncate());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let b = egui::Button::new(t("Повідомити на GitHub"));
                                    if ui.add(b).on_hover_text(t("Відкриває нове повідомлення про помилку на GitHub з цим записом — перегляньте його й натисніть «Create». Потрібен вхід у GitHub. Запис також скопійовано (Ctrl+V).")).clicked() {
                                        ctx.copy_text(e.clone());
                                        crate::win::open_url(&crate::crashlog::issue_url(Some(e)));
                                        self.status(t("Відкрито сторінку нового повідомлення на GitHub"));
                                    }
                                });
                            });
                            let mut sub = c.when.clone();
                            if !c.version.is_empty() {
                                sub = format!("{sub} · {}", c.version);
                            }
                            if let Some(n) = &c.note {
                                sub = format!("{sub} · {n}");
                            }
                            ui.label(RichText::new(sub).small().color(dim()));
                            if !c.details.is_empty() {
                                egui::CollapsingHeader::new(RichText::new(t("Подробиці")).small()).id_salt(("crash-card", i, fresh)).show(ui, |ui| {
                                    ui.add(Label::new(RichText::new(&c.details).monospace().small()).wrap());
                                });
                            }
                        });
                    }
                });
            }
            // most problems leave no entry here: something is drawn or works wrongly
            if !fresh {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(t("Щось інше працює не так?"));
                    if crate::menuicons::gbtn(ui, k!("⚑ Повідомити про проблему")).on_hover_text(t("Відкриває коротку форму на GitHub. Версії «Теки» і Windows уже вписано, вам лишається розповісти, що сталося. Потрібен вхід у GitHub.")).clicked() {
                        self.actions.push(Action::ReportProblem);
                    }
                });
            }
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if !entries.is_empty() && ui.button(t("Копіювати весь журнал")).clicked() {
                    ctx.copy_text(text.clone());
                    self.status(t("Звіт скопійовано"));
                }
                if ui.button(t("Відкрити теку журналу")).clicked() {
                    crate::win::run_verb("open", &crate::config::data_dir().to_string_lossy(), "", None);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("Закрити")).clicked() {
                        close = true;
                    }
                });
            });
        });
        if !open || close || esc_closes(ctx) {
            self.crash_report = None;
        }
    }

    /// Update steps that do not depend on the window: called from `App::logic`, because `App::ui` does not run for a
    /// minimised or hidden window — the exe was already replaced, but the old Teka stayed next to the new one.
    pub(super) fn update_steps(&mut self) {
        match crate::update::state() {
            // the file is ready: save the settings, replace the exe, start the new version
            // (a restart would cut a copy, a move or the unpacking in two: it waits)
            State::Ready(_) | State::Applied if self.prints() || self.renaming.is_some() || self.jobs.busy() > 0 || crate::copier::current().is_some() => {}
            State::Ready(r) => {
                if self.update_backup.is_none() {
                    self.save_config();
                    crate::config::flush();
                }
                if self.nav.backup_auto {
                    let keep = self.nav.backup_keep as usize;
                    // its folder may be on a server that is off: that must hold neither the window nor the update
                    let (made, since) = self.update_backup.get_or_insert_with(|| {
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_secs(10));
                            win::wake();
                        });
                        (win::Late::read(move || drop(crate::settings::auto_backup(keep, 0, true))), Instant::now())
                    });
                    if made.get().is_none() && since.elapsed() < Duration::from_secs(10) {
                        return;
                    }
                }
                self.update_backup = None;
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
            // the check at start-up shows the window only when there is a new version the user has not asked to skip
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
            dialog_style(ui);
            ui.set_width(540.0);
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
                    close |= dialog_buttons(ui, None, crate::i18n::t("Закрити"), |_| {}).is_some();
                }
                State::Available(r) => {
                    ui.heading(crate::tr!("Доступна «Тека» {}", r.version));
                    let size = if r.size > 0 { format!(" · {}", crate::model::fmt_size(r.size)) } else { String::new() };
                    ui.label(RichText::new(crate::tr!("У вас версія {cur}{size}", cur, size)).color(dim()));
                    if !r.notes.trim().is_empty() {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                            ui.add(Label::new(plain_notes(&r.notes)).wrap());
                        });
                    }
                    let mut skip = false;
                    match dialog_buttons(ui, Some((crate::i18n::t("⬇ Оновити й перезапустити").trim_start_matches('⬇'), true)), crate::i18n::t("Пізніше"), |ui| {
                        skip = ui.button(crate::i18n::t("Пропустити цю версію")).on_hover_text(crate::i18n::t("Не нагадувати про цю версію під час запуску. «Довідка → Перевірити оновлення» покаже її знову.")).clicked();
                    }) {
                        Some(true) => crate::update::download(r.clone()),
                        Some(false) => close = true,
                        None => {}
                    }
                    if skip {
                        self.nav.update_skip = r.version.clone();
                        self.save_config();
                        close = true;
                    }
                }
                State::Downloading(r) => {
                    let done = crate::update::done();
                    let f = if r.size > 0 { done as f32 / r.size as f32 } else { 0.0 };
                    ui.label(crate::tr!("Завантаження «Теки» {}…", r.version));
                    ui.add(egui::ProgressBar::new(f.clamp(0.0, 1.0)).show_percentage());
                    ui.label(RichText::new(crate::tr!("{} з {}", crate::model::fmt_size(done), crate::model::fmt_size(r.size))).small().color(dim()));
                    ui.label(RichText::new(crate::i18n::t("Після завантаження «Тека» перезапуститься сама; вкладки збережуться.")).small().color(dim()));
                    if dialog_buttons(ui, None, crate::i18n::t("Скасувати"), |_| {}).is_some() {
                        crate::update::cancel();
                    }
                }
                State::Ready(_) | State::Applied => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::i18n::t("Оновлення завантажено. «Тека» перезапуститься, щойно закінчить те, що зараз триває."));
                    });
                }
                State::Applying(r) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::tr!("Встановлення «Теки» {}…", r.version));
                    });
                    ui.label(RichText::new(crate::i18n::t("Якщо Windows питає дозволу на зміни — підтвердіть; після цього «Тека» перезапуститься сама.")).small().color(dim()));
                }
                State::Failed(e) => {
                    crate::menuicons::glabel(ui, crate::menuicons::raw(format!("⚠ {e}")), Some(crate::theme::pal().status), |t| RichText::new(t));
                    match dialog_buttons(ui, Some((crate::i18n::t("Спробувати ще"), true)), crate::i18n::t("Закрити"), |_| {}) {
                        Some(true) => crate::update::check(),
                        Some(false) => close = true,
                        None => {}
                    }
                }
            }
        });
        if !open || close || esc_closes(ctx) {
            self.update_win = false;
            // a closed window must not leave a download in the background
            if matches!(crate::update::state(), State::Downloading(_)) {
                crate::update::cancel();
            }
        }
    }
}
