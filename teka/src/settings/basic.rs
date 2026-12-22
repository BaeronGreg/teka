//! The settings pages “Keys”, “Startup and navigation” and “Reset and backup” (moved out of settings.rs, 0.33).

use super::*;

impl SettingsWin {
    pub(super) fn keys_page(&mut self, ui: &mut egui::Ui) {
        note(ui, crate::i18n::t("Клік по поєднанню — натисніть нове (Esc — скасувати)."));
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.key_filter).hint_text(crate::i18n::t("Пошук команди")).desired_width(230.0));
            if ui.button(crate::i18n::t("Усі типові")).clicked() {
                self.s.keys.clear();
            }
        });
        ui.add_space(4.0);
        let table = crate::keys::table(&self.s.keys);
        let f = self.key_filter.to_lowercase();
            egui::Grid::new("keys-grid").num_columns(4).spacing([10.0, 5.0]).striped(true).show(ui, |ui| {
                for (id, label, def) in crate::keys::COMMANDS {
                    let label = crate::i18n::t(label);
                    if !f.is_empty() && !label.to_lowercase().contains(&f) {
                        continue;
                    }
                    ui.label(label);
                    let cur = crate::keys::binding(&self.s.keys, id).to_string();
                    let txt = if self.capture.as_deref() == Some(*id) {
                        crate::i18n::t("натисніть…").to_string()
                    } else if cur.is_empty() {
                        "—".to_string()
                    } else {
                        crate::keys::display(&cur)
                    };
                    // a conflict: another command has the same combination
                    let clash = crate::keys::split(&cur).any(|c| table.get(&c).is_some_and(|o| o != id));
                    let mut rt = RichText::new(txt);
                    if clash {
                        rt = rt.color(crate::theme::pal().error);
                    }
                    let r = ui.add(egui::Button::new(rt).min_size(egui::vec2(150.0, 0.0)));
                    if clash {
                        r.clone().on_hover_text(crate::i18n::t("Це поєднання вже має інша команда — спрацює та, що вище в списку"));
                    }
                    if r.clicked() {
                        self.capture = Some(id.to_string());
                    }
                    if ui.small_button("✕").on_hover_text(crate::i18n::t("Без клавіші")).clicked() {
                        self.s.keys.insert(id.to_string(), String::new());
                    }
                    if self.s.keys.contains_key(*id) {
                        if ui.add(crate::menuicons::gbutton(ui, "↺").small()).on_hover_text(crate::tr!("Типово: {}", if def.is_empty() { "—".into() } else { crate::keys::display(def) })).clicked() {
                            self.s.keys.remove(*id);
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
    }

    pub(super) fn nav_page(&mut self, ui: &mut egui::Ui) {
        let n = &mut self.s.nav;
        let places = [crate::i18n::t("«Цей ПК»"), crate::i18n::t("Домашня тека користувача"), crate::i18n::t("Робочий стіл"), crate::i18n::t("Власна тека")];
        head(ui, crate::i18n::t("Кнопка «Додому» 🏠 відкриває"));
        ui.horizontal_wrapped(|ui| {
            for (i, t) in places.iter().enumerate() {
                radio(ui, &mut n.home, i as u8, *t);
            }
        });
        if n.home == 3 {
            ui.horizontal(|ui| {
                ui.label(crate::i18n::t("Тека:"));
                ui.add(TextEdit::singleline(&mut n.home_path).hint_text(crate::i18n::t(r"D:\Робота")).desired_width(320.0));
            });
        }
        head(ui, crate::i18n::t("Під час запуску «Теки»"));
        ui.horizontal(|ui| {
            radio(ui, &mut n.startup, 0, crate::i18n::t("Вкладки як було востаннє"));
            radio(ui, &mut n.startup, 1, crate::i18n::t("«Цей ПК»"));
            radio(ui, &mut n.startup, 2, crate::i18n::t("Як кнопка «Додому»"));
        });
        check(ui, &mut n.restore_windows, crate::i18n::t("Відкривати й другі вікна (Ctrl+N), що були відкриті під час виходу"));
        check(ui, &mut n.update_check, crate::i18n::t("Перевіряти, чи є нова версія «Теки»"))
            .on_hover_text(crate::i18n::t("Під час запуску «Тека» питає GitHub про останній реліз. Якщо є новіший — показує, що змінилося, і пропонує оновити.\nВручну: «Довідка → Перевірити оновлення»."));
        head(ui, crate::i18n::t("Нова вкладка (Ctrl+T, «+»)"));
        ui.horizontal(|ui| {
            radio(ui, &mut n.new_tab, 0, crate::i18n::t("Копія поточної теки"));
            radio(ui, &mut n.new_tab, 1, crate::i18n::t("«Цей ПК»"));
            radio(ui, &mut n.new_tab, 2, crate::i18n::t("Як кнопка «Додому»"));
        });
    }

    /// The “Reset and backup” page: a quick backup and automatic backups; the rest is in the “Settings backups”
    /// window (`backupwin.rs`).
    pub(super) fn backup_page(&mut self, ui: &mut egui::Ui) -> Option<SettingsOut> {
        let mut out = None;
        head(ui, crate::i18n::t("Резервна копія"));
        note(ui, crate::i18n::t("Копія містить усі налаштування, вкладки, формати тек, мітки, колекції, фільтри й завдання."));
        ui.horizontal(|ui| {
            if crate::menuicons::gbtn(ui, crate::i18n::t("💾 Зберегти резервну копію")).clicked() {
                out = Some(SettingsOut::Export);
            }
            if ui.button(crate::i18n::t("Резервні копії налаштувань…")).on_hover_text(crate::i18n::t("Зберегти частину налаштувань, відновити з копії, портативна «Тека» на флешку, скидання")).clicked() {
                out = Some(SettingsOut::OpenBackups);
            }
        });
        {
            let n = &mut self.s.nav;
            ui.horizontal(|ui| {
                check(ui, &mut n.backup_auto, crate::i18n::t("Автоматична копія"));
                const DAYS: [(u32, &str); 6] =
                    [(1, "щодня"), (3, "раз на 3 дні"), (7, "щотижня"), (14, "раз на 2 тижні"), (30, "щомісяця"), (0, "лише перед оновленням")];
                let cur = DAYS.iter().find(|d| d.0 == n.backup_days).map_or_else(|| crate::tr!("раз на {} дн.", n.backup_days), |d| crate::i18n::t(d.1).to_string());
                ui.add_enabled_ui(n.backup_auto, |ui| {
                    egui::ComboBox::from_id_salt("backup_days").selected_text(cur).show_ui(ui, |ui| {
                        for (d, s) in DAYS {
                            ui.selectable_value(&mut n.backup_days, d, crate::i18n::t(s));
                        }
                    });
                });
                ui.label(crate::i18n::t("тримати"));
                ui.add(egui::DragValue::new(&mut n.backup_keep).range(1..=100));
                ui.label(crate::i18n::t("останніх"));
            });
            note(ui, crate::i18n::t("Автоматичні копії — файли «teka-auto-…»; робляться й перед оновленням, але лише коли налаштування змінилися. Старіші за вказану кількість ідуть у Кошик. Ручні копії не видаляються."));
            note(ui, &crate::tr!("Тека копій: {}", backup_dir().display()));
        }
        out
    }
}
