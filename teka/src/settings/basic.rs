//! The settings pages “Keys”, “Startup and navigation” and “Reset and backup” (moved out of settings.rs, 0.33).

use super::*;

impl SettingsWin {
    /// A click selects a command, and the buttons under the list act on it (as in the lists with an order, `reorder.rs`).
    /// The list scrolls by itself, so the buttons are always in sight.
    pub(super) fn keys_page(&mut self, ui: &mut egui::Ui) {
        use crate::keys::{binding, display, split, table, COMMANDS};
        let t = crate::i18n::t;
        let pl = crate::theme::pal();
        note(ui, t("Клацніть команду, а потім кнопку під списком. Клік по самому поєднанню — одразу натиснути нове (Esc — скасувати)."));
        ui.add(TextEdit::singleline(&mut self.key_filter).hint_text(t("Пошук команди")).desired_width(230.0));
        ui.add_space(4.0);
        let used = table(&self.s.keys);
        let f = self.key_filter.to_lowercase();
        let rows: Vec<_> = COMMANDS.iter().filter(|c| f.is_empty() || c.1.t().to_lowercase().contains(&f)).collect();
        // what is left of the page above the row of buttons
        let h = (ui.clip_rect().bottom() - ui.cursor().top() - 84.0).max(180.0);
        egui::ScrollArea::vertical().id_salt("keys-list").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, (id, label, _)) in rows.iter().enumerate() {
                let sel = self.key_sel.as_deref() == Some(*id);
                let (r, row) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                row.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, label.t()));
                let bg = if sel { Some(pl.accent.gamma_multiply(0.45)) } else if row.hovered() { Some(pl.hover) } else { (n % 2 == 1).then(|| ui.visuals().faint_bg_color) };
                if let Some(bg) = bg {
                    ui.painter().rect_filled(r, 4.0, bg);
                }
                let key = egui::Rect::from_min_max(egui::pos2(r.right() - 190.0, r.top() + 3.0), egui::pos2(r.right() - 8.0, r.bottom() - 3.0));
                let name = egui::WidgetText::from(label.t()).into_galley(ui, Some(egui::TextWrapMode::Truncate), key.left() - r.left() - 16.0, egui::TextStyle::Body);
                ui.painter().galley(egui::pos2(r.left() + 8.0, r.center().y - name.size().y / 2.0), name, pl.text);
                let cur = binding(&self.s.keys, id);
                // a conflict: another command has the same combination
                let clash = split(cur).any(|c| used.get(&c).is_some_and(|o| o != id));
                let mut rt = RichText::new(match self.capture.as_deref() == Some(*id) {
                    true => t("натисніть…").to_string(),
                    false if cur.is_empty() => "—".to_string(),
                    false => display(cur),
                });
                if clash {
                    rt = rt.color(pl.error);
                }
                look::list(ui);
                let mut b = ui.put(key, egui::Button::new(rt));
                if clash {
                    b = b.on_hover_text(t("Це поєднання вже має інша команда — спрацює та, що вище в списку"));
                }
                if b.clicked() || row.double_clicked() {
                    self.key_sel = Some(id.to_string());
                    self.capture = Some(id.to_string());
                } else if row.clicked() {
                    self.key_sel = Some(id.to_string());
                    self.capture = None;
                }
            }
        });
        ui.add_space(4.0);
        // only a command that is in the list now: with a filter it may be hidden
        let sel = rows.iter().find(|c| self.key_sel.as_deref() == Some(c.0)).copied();
        let own = sel.is_some_and(|c| self.s.keys.contains_key(c.0));
        ui.horizontal(|ui| {
            let button = |ui: &mut egui::Ui, on: bool, text: crate::i18n::TextKey| {
                let b = crate::menuicons::gbutton(ui, text);
                ui.add_enabled(on, b).on_disabled_hover_text(if sel.is_none() { t("Клацніть команду у списку") } else { t("Так уже є") })
            };
            if button(ui, sel.is_some(), k!("✏ Змінити")).clicked() {
                self.capture = sel.map(|c| c.0.to_string());
            }
            if button(ui, sel.is_some_and(|c| !binding(&self.s.keys, c.0).is_empty()), k!("✕ Без клавіші")).clicked() {
                self.s.keys.insert(sel.unwrap().0.to_string(), String::new());
                self.capture = None;
            }
            let r = button(ui, own, k!("↺ За замовчуванням"));
            let r = match sel {
                Some(c) => r.on_hover_text(crate::tr!("Типово: {}", if c.2.is_empty() { "—".into() } else { display(c.2) })),
                None => r,
            };
            if r.clicked() {
                self.s.keys.remove(sel.unwrap().0);
                self.capture = None;
            }
            ui.add_space(4.0);
            if ui.add_enabled(!self.s.keys.is_empty(), egui::Button::new(t("Усі за замовчуванням"))).on_disabled_hover_text(t("Так уже є")).clicked() {
                self.s.keys.clear();
                self.capture = None;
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
            if crate::menuicons::gbtn(ui, k!("💾 Зберегти резервну копію")).clicked() {
                out = Some(SettingsOut::Export);
            }
            if ui.button(crate::i18n::t("Резервні копії налаштувань…")).on_hover_text(crate::i18n::t("Зберегти частину налаштувань, відновити з копії, портативна «Тека» на флешку, скидання")).clicked() {
                out = Some(SettingsOut::OpenBackups);
            }
        });
        ui.add_space(4.0);
        {
            let n = &mut self.s.nav;
            check(ui, &mut n.backup_auto, crate::i18n::t("Автоматична копія"));
            note(ui, crate::i18n::t("Автоматичні копії — файли «teka-auto-…»; робляться й перед оновленням, але лише коли налаштування змінилися. Старіші за вказану кількість ідуть у Кошик. Ручні копії не видаляються."));
            const DAYS: [(u32, crate::i18n::TextKey); 6] =
                [(1, k!("щодня")), (3, k!("раз на 3 дні")), (7, k!("щотижня")), (14, k!("раз на 2 тижні")), (30, k!("щомісяця")), (0, k!("лише перед оновленням"))];
            let cur = DAYS.iter().find(|d| d.0 == n.backup_days).map_or_else(|| crate::tr!("раз на {} дн.", n.backup_days), |d| d.1.t().to_string());
            // what belongs to the check box stands under its text
            let left = (ui.spacing().icon_width + ui.spacing().icon_spacing) as i8;
            egui::Frame::NONE.inner_margin(egui::Margin { left, ..Default::default() }).show(ui, |ui| {
                if !n.backup_auto {
                    ui.disable();
                }
                look::row(ui, crate::i18n::t("Як часто"), |ui| {
                    egui::ComboBox::from_id_salt("backup_days").width(190.0).selected_text(cur).show_ui(ui, |ui| {
                        for (d, s) in DAYS {
                            ui.selectable_value(&mut n.backup_days, d, s.t());
                        }
                    });
                });
                look::row(ui, crate::i18n::t("Скільки копій тримати"), |ui| ui.add(egui::DragValue::new(&mut n.backup_keep).range(1..=100)));
            });
            ui.add_space(4.0);
            say(ui, &crate::tr!("Тека копій: {}", backup_dir().display()));
        }
        head(ui, crate::i18n::t("Шифрування копій"));
        note(ui, crate::i18n::t("Пароль дістають автоматичні копії, кнопка «Зберегти резервну копію» вище й копія, яку «Тека» робить перед відновленням чи скиданням. На цьому ПК він зберігається зашифрованим засобами Windows, тож вводити його щоразу не треба; на іншому ПК, після перевстановлення Windows або в разі втрати пароля прочитати його звідси не вдасться."));
        if self.lock_on {
            say(ui, crate::i18n::t("Увімкнено: нові копії зашифровано вашим паролем."));
        } else {
            say(ui, crate::i18n::t("Вимкнено: копії може прочитати кожен, хто має доступ до їхньої теки."));
        }
        let mut done = None;
        if let Some(f) = &mut self.lock {
            f.ui(ui);
            ui.horizontal(|ui| {
                if ui.add_enabled(f.pass().is_some(), crate::app::main_button(crate::i18n::t("Шифрувати цим паролем"))).clicked() {
                    done = Some(f.pass().map(str::to_owned));
                }
                if ui.button(crate::i18n::t("Скасувати")).clicked() {
                    done = Some(None);
                }
            });
        } else {
            let mut open = false;
            ui.horizontal(|ui| {
                open = ui.button(if self.lock_on { crate::i18n::t("Змінити пароль…") } else { crate::i18n::t("Задати пароль…") }).clicked();
                if self.lock_on && ui.button(crate::i18n::t("Вимкнути шифрування")).clicked() {
                    // no answer from the folder of the copies: the warning comes without a number of them
                    let old = locked();
                    if old.is_none() && !self.lock_off {
                        self.lock_off = true;
                        self.lock_msg = Some((crate::tr!("«{}» не відповідає", backup_dir().display()), false));
                    } else if old.is_some_and(|n| n > 0) && !self.lock_off {
                        self.lock_off = true;
                        self.lock_msg = Some((crate::tr!("«Тека» забуде пароль, а вже зашифровані копії ({}) відкриються лише ним. Якщо пароль записано, натисніть «Вимкнути шифрування» ще раз.", old.unwrap_or(0)), false));
                    } else {
                        self.lock_off = false;
                        self.lock_msg = crate::seal::keep(None).err().map(|e| (e, false));
                        self.lock_on = crate::seal::is_on();
                    }
                }
            });
            if open {
                self.lock = Some(Default::default());
                self.lock_msg = None;
            }
        }
        if let Some(pass) = done {
            self.lock = None;
            if let Some(p) = pass {
                let old = if self.lock_on { locked().unwrap_or(0) } else { 0 };
                self.lock_msg = Some(match crate::seal::keep(Some(&p)) {
                    Ok(()) if old > 0 => (crate::tr!("Пароль задано. Копії, зашифровані раніше ({}), відкриваються попереднім паролем: не загубіть його.", old), true),
                    Ok(()) => (crate::i18n::t("Пароль задано.").into(), true),
                    Err(e) => (e, false),
                });
                self.lock_on = crate::seal::is_on();
                self.lock_read = Some(read_open());
            }
        }
        if let Some(v) = self.lock_read.as_mut().and_then(|l| l.get()).map(std::mem::take) {
            (self.lock_open, self.lock_read) = (v, None);
        }
        // what lies open beside them makes the new backups with a password useless
        if let Some(job) = &self.lock_job {
            let ready = job.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some((n, error)) = ready {
                self.lock_job = None;
                self.lock_read = Some(read_open());
                self.lock_msg = Some(match error {
                    None => (crate::tr!("Зашифровано копій: {n}", n), true),
                    Some(e) => (e, false),
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(crate::i18n::t("Шифрування копій"));
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
        } else if self.lock_on && !self.lock_open.is_empty() {
            ui.label(egui::RichText::new(crate::tr!("У теці ще є копії без пароля, їх прочитає кожен: {}", self.lock_open.len())).color(crate::theme::pal().error));
            if ui.button(crate::i18n::t("Зашифрувати і їх")).on_hover_text(crate::i18n::t("Тим самим паролем. Відкритий вміст буде перезаписано.\nЯкщо тека копій у хмарі, попередні версії файлів могли лишитися там: видаліть їх на сайті сховища.")).clicked() {
                let job = std::sync::Arc::new(std::sync::Mutex::new(None));
                let (j, files, ctx) = (job.clone(), self.lock_open.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let mut n = 0;
                    let mut error = None;
                    match crate::seal::kept() {
                        Ok(Some(p)) => {
                            for f in files {
                                match crate::backups::lock_file(&f, &p) {
                                    Ok(()) => n += 1,
                                    Err(e) => error = Some(e),
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(e) => error = Some(e),
                    }
                    *j.lock().unwrap_or_else(|e| e.into_inner()) = Some((n, error));
                    ctx.request_repaint();
                });
                self.lock_msg = None;
                self.lock_job = Some(job);
            }
        }
        if let Some((m, ok)) = &self.lock_msg {
            let pl = crate::theme::pal();
            ui.label(egui::RichText::new(m).color(if *ok { pl.dim } else { pl.error }));
        }
        out
    }
}

/// How many backups open only with a password.
fn locked() -> Option<usize> {
    let dir = backup_dir();
    let d = dir.clone();
    crate::win::quick_in(&dir, crate::win::ANSWER_WAIT, move || crate::backups::list(&d).iter().filter(|b| b.locked).count())
}

/// Copies without a password beside the locked ones; their folder may be on a server.
pub(super) fn read_open() -> crate::win::Late<Vec<std::path::PathBuf>> {
    let dir = backup_dir();
    let d = dir.clone();
    crate::win::Late::of(&[&dir], move || crate::backups::open_ones(&d))
}
