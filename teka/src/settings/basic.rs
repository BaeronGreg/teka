//! Сторінки налаштувань «Клавіші», «Запуск і навігація» і «Скидання й резервна копія» (винесено з settings.rs, 0.33).

use super::*;

impl SettingsWin {
    pub(super) fn keys_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Клік по поєднанню — натисніть нове (Esc — скасувати)."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(crate::i18n::t("Усі типові")).clicked() {
                    self.s.keys.clear();
                }
                ui.add(TextEdit::singleline(&mut self.key_filter).hint_text(crate::i18n::t("Пошук команди")).desired_width(150.0));
            });
        });
        let table = crate::keys::table(&self.s.keys);
        let f = self.key_filter.to_lowercase();
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            egui::Grid::new("keys-grid").num_columns(4).spacing([10.0, 3.0]).show(ui, |ui| {
                for (id, label, def) in crate::keys::COMMANDS {
                    if !f.is_empty() && !label.to_lowercase().contains(&f) {
                        continue;
                    }
                    ui.label(*label);
                    let cur = crate::keys::binding(&self.s.keys, id).to_string();
                    let txt = if self.capture.as_deref() == Some(*id) {
                        crate::i18n::t("натисніть…").to_string()
                    } else if cur.is_empty() {
                        "—".to_string()
                    } else {
                        crate::keys::display(&cur)
                    };
                    // конфлікт: те саме поєднання в іншої команди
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
        });
    }

    pub(super) fn nav_page(&mut self, ui: &mut egui::Ui) {
        let n = &mut self.s.nav;
        let places = [crate::i18n::t("«Цей ПК»"), crate::i18n::t("Домашня тека користувача"), crate::i18n::t("Робочий стіл"), crate::i18n::t("Власна тека")];
        ui.label(RichText::new(crate::i18n::t("Кнопка «Додому» 🏠 відкриває")).strong());
        ui.horizontal_wrapped(|ui| {
            for (i, t) in places.iter().enumerate() {
                ui.radio_value(&mut n.home, i as u8, *t);
            }
        });
        if n.home == 3 {
            ui.horizontal(|ui| {
                ui.label(crate::i18n::t("Тека:"));
                ui.add(TextEdit::singleline(&mut n.home_path).hint_text(r"D:\Робота").desired_width(320.0));
            });
        }
        ui.add_space(8.0);
        ui.label(RichText::new(crate::i18n::t("Під час запуску «Теки»")).strong());
        ui.horizontal(|ui| {
            ui.radio_value(&mut n.startup, 0, crate::i18n::t("Вкладки як було востаннє"));
            ui.radio_value(&mut n.startup, 1, crate::i18n::t("«Цей ПК»"));
            ui.radio_value(&mut n.startup, 2, crate::i18n::t("Як кнопка «Додому»"));
        });
        ui.checkbox(&mut n.restore_windows, crate::i18n::t("Відкривати й другі вікна (Ctrl+N), що були відкриті під час виходу"));
        ui.checkbox(&mut n.update_check, crate::i18n::t("Перевіряти, чи є нова версія «Теки»"))
            .on_hover_text(crate::i18n::t("Під час запуску «Тека» питає GitHub про останній реліз. Якщо є новіший — показує, що змінилося, і пропонує оновити.\nВручну: «Довідка → Перевірити оновлення»."));
        ui.add_space(8.0);
        ui.label(RichText::new(crate::i18n::t("Нова вкладка (Ctrl+T, «+»)")).strong());
        ui.horizontal(|ui| {
            ui.radio_value(&mut n.new_tab, 0, crate::i18n::t("Копія поточної теки"));
            ui.radio_value(&mut n.new_tab, 1, crate::i18n::t("«Цей ПК»"));
            ui.radio_value(&mut n.new_tab, 2, crate::i18n::t("Як кнопка «Додому»"));
        });
    }

    /// Сторінка «Скидання й резервна копія».
    pub(super) fn backup_page(&mut self, ui: &mut egui::Ui) -> Option<SettingsOut> {
        let dim = crate::theme::pal().dim;
        let mut out = None;
        ui.label(RichText::new(crate::i18n::t("Резервна копія")).strong());
        ui.label(RichText::new(crate::i18n::t("Копія містить усі налаштування, вкладки, формати тек, мітки, колекції, фільтри й завдання.")).small().color(dim));
        ui.horizontal(|ui| {
            if crate::menuicons::gbtn(ui, crate::i18n::t("💾 Зберегти резервну копію")).clicked() {
                out = Some(SettingsOut::Export);
            }
            if crate::menuicons::gbtn(ui, crate::i18n::t("💾 Зберегти як…")).on_hover_text(crate::i18n::t("Зберегти копію в будь-яке місце — напр. щоб перенести налаштування на інший ПК")).clicked() {
                out = Some(SettingsOut::ExportAs);
            }
            if crate::menuicons::gbtn(ui, crate::i18n::t("📁 Відкрити теку копій")).clicked() {
                let d = backup_dir();
                let _ = std::fs::create_dir_all(&d);
                crate::win::run_verb("open", &d.to_string_lossy(), "", None);
            }
        });
        {
            let n = &mut self.s.nav;
            ui.horizontal(|ui| {
                ui.checkbox(&mut n.backup_auto, crate::i18n::t("Автоматична копія раз на день і перед оновленням"));
                ui.label(crate::i18n::t("тримати"));
                ui.add(egui::DragValue::new(&mut n.backup_keep).range(1..=100));
                ui.label(crate::i18n::t("останніх"));
            });
            ui.label(RichText::new(crate::i18n::t("Автоматичні копії — файли «teka-auto-…»; старіші за вказану кількість ідуть у Кошик. Ручні копії не видаляються.")).small().color(dim));
        }
        ui.add_space(6.0);
        ui.label(RichText::new(crate::i18n::t("Відновити з копії")).strong());
        ui.label(RichText::new(crate::i18n::t("«Тека» перезапуститься з налаштуваннями з копії; поточні перед цим теж збережуться копією.")).small().color(dim));
        if self.backups.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Копій ще немає.")).color(dim));
        }
        egui::ScrollArea::vertical().id_salt("backups").max_height(180.0).show(ui, |ui| {
            for p in self.backups.clone() {
                ui.horizontal(|ui| {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let key = p.display().to_string();
                    if self.confirm.as_deref() == Some(key.as_str()) {
                        ui.label(RichText::new(crate::tr!("Відновити «{name}»?", name)).color(crate::theme::pal().error));
                        if ui.button(crate::i18n::t("Так, відновити")).clicked() {
                            out = Some(SettingsOut::Import(p.clone()));
                            self.confirm = None;
                        }
                        if ui.button(crate::i18n::t("Ні")).clicked() {
                            self.confirm = None;
                        }
                    } else {
                        if ui.button(crate::i18n::t("Відновити")).clicked() {
                            self.confirm = Some(key);
                        }
                        ui.label(name);
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Інший файл:"));
            ui.add(TextEdit::singleline(&mut self.import_path).hint_text(r"D:\teka.json").desired_width(300.0));
            if ui.button(crate::i18n::t("Огляд…")).clicked() {
                if let Some(p) = crate::win::open_file_dialog(crate::i18n::t("Відновити налаштування з копії"), Some(&backup_dir()), &[(crate::i18n::t("Налаштування «Теки» (*.json)"), "*.json")]) {
                    self.import_path = p.display().to_string();
                }
            }
            let p = std::path::PathBuf::from(self.import_path.trim().trim_matches('"'));
            if ui.add_enabled(p.is_file(), egui::Button::new(crate::i18n::t("Відновити"))).clicked() {
                self.confirm = Some(p.display().to_string());
                self.backups.insert(0, p);
            }
        });
        ui.add_space(10.0);
        ui.label(RichText::new(crate::i18n::t("Заводські налаштування")).strong());
        ui.label(RichText::new(crate::i18n::t("Повертає тему, кнопки, клавіші, поведінку й вигляд до типових. Вкладки, мітки, колекції, фільтри й власні кнопки лишаються.")).small().color(dim));
        if self.confirm.as_deref() == Some("reset-all") {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::t("Скинути всі налаштування?")).color(crate::theme::pal().error));
                if ui.button(crate::i18n::t("Так, скинути")).clicked() {
                    self.s = Settings::defaults(&self.s);
                    self.confirm = None;
                }
                if ui.button(crate::i18n::t("Ні")).clicked() {
                    self.confirm = None;
                }
            });
        } else if crate::menuicons::gbtn(ui, crate::i18n::t("↺ Скинути все до заводських")).on_hover_text(crate::i18n::t("Діє після «Застосувати» або «OK»")).clicked() {
            self.confirm = Some("reset-all".into());
        }
        out
    }
}
