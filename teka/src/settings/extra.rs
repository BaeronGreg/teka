//! Settings pages 18–24: aliases, file types, custom columns, custom toolbars, events, context menu, external
//! decoders (moved out of settings.rs, 0.33).

use super::*;

impl SettingsWin {
    pub(super) fn extra_pages(&mut self, ui: &mut egui::Ui) {
        let customs: Vec<String> = self.s.custom.iter().map(|c| c.label.clone()).collect();
        let n = &mut self.s.nav;
        match self.page {
            19 => {
                head(ui, crate::i18n::t("Типи файлів"));
                note(ui, crate::i18n::t("Своя програма на подвійний клік і свої рядки підказки для розширень. Розширення — через «;» (jpg; png). Аргументи: {path} {name} {dir} (порожньо — {path})."));
                note(ui, crate::i18n::t("Підказка: {name} {ext} {size} {modified} {created} {type} {dir} {path} — додається до звичайної підказки при наведенні."));
                ui.add_space(4.0);
                let mut remove = None;
                for (i, t) in n.file_types.iter_mut().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        look::grid(ui, egui::Grid::new(("ftype", i)).num_columns(2).spacing([8.0, 4.0]), |ui| {
                            ui.label(crate::i18n::t("Назва:"));
                            ui.horizontal(|ui| {
                                ui.add_sized([200.0, 28.0], TextEdit::singleline(&mut t.name).hint_text(crate::i18n::t("Фото RAW")));
                                ui.label(crate::i18n::t("Розширення:"));
                                ui.add_sized([200.0, 28.0], TextEdit::singleline(&mut t.exts).hint_text("cr2; nef; arw"));
                                if ui.small_button("✕").on_hover_text(crate::i18n::t("Видалити тип")).clicked() {
                                    remove = Some(i);
                                }
                            });
                            ui.end_row();
                            ui.label(crate::i18n::t("Програма:"));
                            ui.horizontal(|ui| {
                                let ok = t.program.trim().is_empty() || {
                                    let p = crate::win::expand_env(t.program.trim());
                                    std::path::Path::new(&p).is_file() || !p.contains('\\')
                                };
                                let r = ui.add_sized([360.0, 28.0], TextEdit::singleline(&mut t.program).hint_text(crate::i18n::t(r"C:\Program Files\…\program.exe (порожньо — як у Windows)")));
                                if !ok {
                                    r.on_hover_text(crate::i18n::t("Такого файлу немає"));
                                }
                                ui.label(crate::i18n::t("Аргументи:"));
                                ui.add_sized([140.0, 28.0], TextEdit::singleline(&mut t.args).hint_text("{path}"));
                            });
                            ui.end_row();
                            ui.label(crate::i18n::t("Підказка:"));
                            ui.add(TextEdit::multiline(&mut t.tip).desired_rows(2).desired_width(560.0).hint_text(crate::i18n::t("Розмір: {size}\nТека: {dir}")));
                            ui.end_row();
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    n.file_types.remove(i);
                }
                if ui.button(crate::i18n::t("+ Додати тип файлів")).clicked() {
                    n.file_types.push(crate::filetypes::FileType::default());
                }
            }
            22 => {
                head(ui, crate::i18n::t("Події (сценарії Rhai)"));
                note(ui, crate::i18n::t("Сценарії, що виконуються самі: під час запуску «Теки», коли активна панель переходить в іншу теку, коли змінилося виділення, коли завершилася файлова операція, коли активною стала інша вкладка й коли в показаній теці з'явилися нові файли. Мова й функції — як у власних кнопках з «#rhai»; event() повертає \"start\", \"enter\", \"select\", \"op\", \"tab\" або \"new\". Якщо подія спрацьовує понад 5 разів за 2 с, решта пропускається."));
                check(ui, &mut n.events_on, crate::i18n::t("Увімкнути сценарії подій"));
                ui.add_enabled_ui(n.events_on, |ui| {
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Під час запуску:"));
                    ui.add(TextEdit::multiline(&mut n.ev_start).code_editor().desired_rows(4).desired_width(f32::INFINITY).hint_text(crate::i18n::t("print(`Вітаю! Тека: ${dir()}`);")));
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Під час входу в теку:"));
                    ui.add(TextEdit::multiline(&mut n.ev_enter).code_editor().desired_rows(6).desired_width(f32::INFINITY).hint_text("if dir().ends_with(\"Downloads\") { command(\"refresh\"); }"));
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Коли змінилося виділення (після паузи 0,4 с):"));
                    ui.add(TextEdit::multiline(&mut n.ev_select).code_editor().desired_rows(4).desired_width(f32::INFINITY).hint_text(crate::i18n::t("let s = selected(); if s.len() == 1 { print(`${file_name(s[0])}: ${info(s[0]).size} Б`); }")));
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Коли файлову операцію завершено (event_data(): title, ok, error, secs):"));
                    ui.add(TextEdit::multiline(&mut n.ev_op).code_editor().desired_rows(4).desired_width(f32::INFINITY).hint_text(crate::i18n::t("let d = event_data(); if d.secs > 30.0 { print(`Готово: ${d.title}`); }")));
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Коли активною стала інша вкладка (event_data(): index, count, pane):"));
                    ui.add(TextEdit::multiline(&mut n.ev_tab).code_editor().desired_rows(3).desired_width(f32::INFINITY).hint_text(crate::i18n::t("let d = event_data(); print(`Вкладка ${d.index + 1} з ${d.count}: ${file_name(dir())}`);")));
                    ui.add_space(4.0);
                    ui.label(crate::i18n::t("Коли в показаній теці з'явилися нові файли (event_data(): dir, files — шляхи):"));
                    ui.add(TextEdit::multiline(&mut n.ev_new).code_editor().desired_rows(3).desired_width(f32::INFINITY).hint_text(crate::i18n::t("let d = event_data(); print(`Нових файлів: ${d.files.len()}`);")));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(crate::i18n::t("+ Приклад: кількість фото")).clicked() {
                            n.ev_enter = crate::i18n::t("// показати, скільки фото в теці\nlet n = files().filter(|f| [\"jpg\", \"jpeg\", \"png\"].contains(f.ext.to_lower())).len();\nif n > 0 { print(`Фото в теці: ${n}`); }").into();
                        }
                        if ui.button(crate::i18n::t("+ Приклад: розмір виділеного")).clicked() {
                            n.ev_select = crate::i18n::t("// сумарний розмір виділених файлів\nlet total = 0;\nfor f in selected() { let i = info(f); if type_of(i) == \"map\" && !i.is_dir { total += i.size; } }\nif selected().len() > 1 { print(`Виділено ${selected().len()}: ${total / 1024} КБ`); }").into();
                        }
                        if ui.button(crate::i18n::t("+ Приклад: сигнал після довгої операції")).clicked() {
                            n.ev_op = crate::i18n::t("// повідомити про довгі операції й помилки\nlet d = event_data();\nif !d.ok { print(`Помилка: ${d.title} — ${d.error}`); }\nelse if d.secs > 20.0 { print(`Завершено за ${d.secs.round()} с: ${d.title}`); }").into();
                        }
                        if ui.button(crate::i18n::t("+ Приклад: назва вкладки")).clicked() {
                            n.ev_tab = crate::i18n::t("// показати, яка вкладка активна\nlet d = event_data();\nprint(`Вкладка ${d.index + 1} з ${d.count}: ${file_name(dir())}`);").into();
                        }
                        if ui.button(crate::i18n::t("+ Приклад: виділити нові файли")).clicked() {
                            n.ev_new = crate::i18n::t("// виділити файли, що щойно з'явилися (напр. завантаження), якщо тека в активній панелі\nlet d = event_data();\nif d.dir == dir() {\n    select(d.files);\n    print(`Нових файлів: ${d.files.len()}`);\n}").into();
                        }
                        if ui.button(crate::i18n::t("+ Приклад: фільтр у «Завантаженнях»")).clicked() {
                            n.ev_enter = crate::i18n::t("// у «Завантаженнях» — лише нові архіви й інсталятори\nif file_name(dir()) == \"Downloads\" || file_name(dir()) == \"Завантаження\" {\n    filter(\"*.zip;*.7z;*.exe;*.msi\");\n}").into();
                        }
                    });
                });
            }
            24 => {
                head(ui, crate::i18n::t("Пункти «Теки» в контекстному меню"));
                note(ui, crate::i18n::t("Зніміть позначку, щоб сховати пункт. Щоб змінити порядок, перетягніть пункт за значок ліворуч або клацніть його й натискайте «Вище» чи «Нижче» під списком (діє в межах групи між роздільниками). Деякі пункти з'являються лише для певного виділення (тека, архів, фото). Компактне чи повне меню — «Список файлів → Відображення»."));
                ui.add_space(4.0);
                for (kind, title) in crate::ctxmenu::KINDS {
                    egui::CollapsingHeader::new(crate::i18n::t(title)).id_salt(("ctxmenu", *kind)).default_open(*kind == "sel").show(ui, |ui| {
                        let ctx_customs: Vec<String> = self.s.custom.iter().filter(|c| c.in_ctx).map(|c| c.label.clone()).collect();
                        let cat = crate::ctxmenu::catalog(kind, &ctx_customs);
                        let saved = n.ctx_order.get(*kind);
                        let mut list: Vec<(usize, usize, String)> = cat
                            .into_iter()
                            .enumerate()
                            .map(|(i, l)| (saved.and_then(|s| s.iter().position(|x| *x == l)).unwrap_or(usize::MAX), i, l))
                            .collect();
                        list.sort_by_key(|x| (x.0, x.1));
                        let list: Vec<String> = list.into_iter().map(|x| x.2).collect();
                        // a long list is in a box with its own scrollbar; the order buttons are under it
                        let long = list.len() > 12;
                        let mv = egui::Frame::group(ui.style()).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt(("ctx-box", *kind)).max_height(if long { 300.0 } else { f32::INFINITY }).auto_shrink([false, true]).show(ui, |ui| {
                        look::list(ui);
                        for (i, l) in list.iter().enumerate() {
                            let row = ui.horizontal(|ui| {
                                reorder::grip(ui, kind, i, l);
                                let key = crate::ctxmenu::hide_key(kind, l);
                                let pos = n.ctx_hidden.iter().position(|h| *h == key);
                                let mut on = pos.is_none();
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if check(ui, &mut on, "").on_hover_text(crate::i18n::t("Показувати цей пункт")).changed() {
                                    match pos {
                                        Some(p) => {
                                            n.ctx_hidden.remove(p);
                                        }
                                        None => n.ctx_hidden.push(key),
                                    }
                                }
                                ui.spacing_mut().item_spacing.x = 0.0;
                                reorder::row(ui, PREFS, kind, l, shown_text(crate::i18n::t(l), on), true);
                            });
                            reorder::target(ui, PREFS, kind, i, row.response.rect.y_range());
                        }
                        reorder::moved(ui, PREFS, kind, &list, 0)
                        }).inner
                        }).inner;
                        ui.horizontal(|ui| reorder::buttons(ui, PREFS, kind, false));
                        if let Some(m) = mv {
                            let mut k = list.clone();
                            reorder::shift(&mut k, m);
                            n.ctx_order.insert(kind.to_string(), k);
                        }
                    });
                }
                ui.add_space(4.0);
                if crate::menuicons::gbtn(ui, crate::i18n::t("↺ Показати всі пункти в типовому порядку")).clicked() {
                    n.ctx_hidden.clear();
                    n.ctx_order.clear();
                }
            }
            23 => {
                head(ui, crate::i18n::t("Зовнішні декодери"));
                note(ui, crate::i18n::t("Програми, що перетворюють файл на PNG для мініатюр і переглядача: ImageMagick, ffmpeg (кадр з відео), Inkscape… У «Аргументах» {in} — файл, {out} — PNG, який має з'явитися, {size} — потрібний розмір. Програма запускається без вікна, найдовше 30 с. Вбудовані PSD/TGA мають перевагу."));
                let mut remove = None;
                for (i, d) in n.ext_decoders.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        check(ui, &mut d.on, "");
                        ui.add(TextEdit::singleline(&mut d.exts).desired_width(150.0).hint_text("heic, mp4"));
                        ui.add(TextEdit::singleline(&mut d.program).desired_width(110.0).hint_text("magick"));
                        ui.add(TextEdit::singleline(&mut d.args).desired_width(320.0).hint_text("\"{in}\" \"{out}\""));
                        if ui.small_button("✕").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    n.ext_decoders.remove(i);
                }
                ui.horizontal(|ui| {
                    if ui.button(crate::i18n::t("+ Додати")).clicked() {
                        n.ext_decoders.push(crate::decoders::ExtDecoder { on: true, args: "\"{in}\" \"{out}\"".into(), ..Default::default() });
                    }
                    ui.menu_button(crate::i18n::t("+ Зразок ▾"), |ui| {
                        for p in crate::decoders::presets() {
                            if ui.button(format!("{} — {}", p.program, p.exts)).clicked() {
                                n.ext_decoders.push(p);
                                ui.close();
                            }
                        }
                    });
                });
                note(ui, crate::i18n::t("Після «Застосувати» мініатюри вже показаних файлів оновляться після переходу в теку."));
            }
            21 => {
                head(ui, crate::i18n::t("Власні панелі й меню"));
                note(ui, crate::i18n::t("Свої панелі з команд «Теки» й власних кнопок: зверху, знизу, ліворуч, плаваючі або окремим меню в рядку меню. Показати чи сховати — «Панелі ▾ → Власні панелі»."));
                ui.add_space(4.0);
                let mut remove = None;
                for (bi, b) in n.user_bars.iter_mut().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("Назва:"));
                            ui.add_sized([180.0, 28.0], TextEdit::singleline(&mut b.name));
                            egui::ComboBox::from_id_salt(("ubar-place", bi))
                                .selected_text(crate::i18n::t(crate::userbars::PLACES[(b.place as usize).min(4)]))
                                .show_ui(ui, |ui| {
                                    for (k, p) in crate::userbars::PLACES.iter().enumerate() {
                                        ui.selectable_value(&mut b.place, k as u8, crate::i18n::t(p));
                                    }
                                });
                            check(ui, &mut b.visible, crate::i18n::t("Показувати"));
                            if ui.small_button("✕").on_hover_text(crate::i18n::t("Видалити панель")).clicked() {
                                remove = Some(bi);
                            }
                        });
                        let mut remove_item: Option<usize> = None;
                        let bar = format!("bar{bi}");
                        ui.horizontal_wrapped(|ui| {
                            for (k, id) in b.items.iter().enumerate() {
                                // without a nested frame: otherwise the row does not wrap and stretches the window.
                                // There may be several equal items (separators) — the key is by the place
                                reorder::row(ui, PREFS, &bar, &k.to_string(), RichText::new(crate::userbars::label(id)), false);
                                if ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати")).clicked() {
                                    remove_item = Some(k);
                                }
                                ui.add_space(8.0);
                            }
                        });
                        let keys: Vec<String> = (0..b.items.len()).map(|k| k.to_string()).collect();
                        if let Some((i, j)) = reorder::moved(ui, PREFS, &bar, &keys, 0) {
                            reorder::shift(&mut b.items, (i, j));
                            reorder::select(ui.ctx(), PREFS, &bar, &j.to_string());
                        }
                        if !b.items.is_empty() {
                            ui.horizontal(|ui| reorder::buttons(ui, PREFS, &bar, true));
                        }
                        if let Some(k) = remove_item {
                            b.items.remove(k);
                            reorder::select(ui.ctx(), PREFS, "", "");
                        }
                        ui.horizontal(|ui| {
                            ui.menu_button(crate::i18n::t("+ Команда ▾"), |ui| {
                                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                    for (id, name, _) in crate::keys::COMMANDS {
                                        if ui.button(crate::i18n::t(name)).clicked() {
                                            b.items.push(format!("cmd:{id}"));
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.menu_button(crate::i18n::t("+ Пункт меню ▾"), |ui| {
                                // items of the built-in menus “File”…“Settings”, by menu
                                let cat = crate::app::menu_catalog();
                                if cat.is_empty() {
                                    ui.label(crate::i18n::t("(порожньо)"));
                                }
                                let mut tops: Vec<&str> = Vec::new();
                                for (t, _) in &cat {
                                    if !tops.contains(&t.as_str()) {
                                        tops.push(t);
                                    }
                                }
                                for t in tops {
                                    ui.menu_button(crate::i18n::t(t), |ui| {
                                        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                                            let mut seen = std::collections::HashSet::new();
                                            for (_, k) in cat.iter().filter(|(x, _)| x == t) {
                                                if seen.insert(k) && ui.button(crate::i18n::t(k)).clicked() {
                                                    b.items.push(format!("m:{k}"));
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                            });
                            ui.menu_button(crate::i18n::t("+ Власна кнопка ▾"), |ui| {
                                if customs.is_empty() {
                                    ui.label(crate::i18n::t("Власних кнопок ще немає"));
                                }
                                for c in &customs {
                                    if ui.button(c).clicked() {
                                        b.items.push(format!("c:{c}"));
                                        ui.close();
                                    }
                                }
                            });
                            if ui.button(crate::i18n::t("+ Роздільник")).clicked() {
                                b.items.push("sep".into());
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    n.user_bars.remove(i);
                }
                ui.horizontal(|ui| {
                    if ui.button(crate::i18n::t("+ Нова панель")).clicked() {
                        n.user_bars.push(crate::userbars::UserBar::default());
                    }
                    ui.menu_button(crate::i18n::t("Готові набори ▾"), |ui| {
                        for b in crate::userbars::presets() {
                            let t = format!("{}  ({})", b.name, crate::i18n::t(crate::userbars::PLACES[b.place as usize]));
                            if ui.button(t).clicked() {
                                n.user_bars.push(b);
                                ui.close();
                            }
                        }
                    });
                });
            }
            20 => {
                head(ui, crate::i18n::t("Власні стовпці"));
                note(ui, crate::i18n::t("Стовпці, значення яких обчислює вираз. Після «Застосувати» вони з'являються в меню заголовка: «Стовпці ▸ Власні»; за ними можна сортувати й групувати."));
                ui.add_space(4.0);
                let mut remove = None;
                for (i, c) in n.custom_cols.iter_mut().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("Назва:"));
                            ui.add_sized([200.0, 28.0], TextEdit::singleline(&mut c.name).hint_text(crate::i18n::t("Розмір, КБ")));
                            check(ui, &mut c.right, crate::i18n::t("Праворуч (числа)"));
                            if ui.small_button("✕").on_hover_text(crate::i18n::t("Видалити стовпець")).clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("Вираз:"));
                            ui.add(TextEdit::singleline(&mut c.expr).desired_width(520.0).font(egui::TextStyle::Monospace).hint_text(crate::i18n::t("округлити(розмір / 1024)")));
                        });
                        match crate::evalcol::sample(&c.expr) {
                            Ok(v) => note(ui, &crate::tr!("Приклад («Фото_2024_0042.jpg», 3,5 МБ): {v}", v)),
                            Err(e) => {
                                ui.label(RichText::new(format!("⚠ {e}")).small().color(crate::theme::pal().error));
                            }
                        };
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    n.custom_cols.remove(i);
                }
                ui.horizontal(|ui| {
                    if ui.button(crate::i18n::t("+ Додати стовпець")).clicked() {
                        let id = n.custom_cols.iter().map(|c| c.id).max().map_or(1, |m| m + 1);
                        n.custom_cols.push(crate::evalcol::CustomCol { id, name: crate::tr!("Стовпець {id}", id), ..Default::default() });
                    }
                    ui.menu_button(crate::i18n::t("Приклади ▾"), |ui| {
                        for (name, expr, right) in crate::evalcol::EXAMPLES {
                            let (name, expr) = (crate::i18n::t(name), crate::evalcol::example(expr));
                            if ui.button(format!("{name}:  {expr}")).clicked() {
                                let id = n.custom_cols.iter().map(|c| c.id).max().map_or(1, |m| m + 1);
                                n.custom_cols.push(crate::evalcol::CustomCol { id, name: name.to_string(), expr, right: *right });
                                ui.close();
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                note(ui, &crate::evalcol::help());
            }
            18 => {
                head(ui, crate::i18n::t("Псевдоніми тек"));
                note(ui, crate::i18n::t("Короткі назви для тек: у рядку шляху й у сценаріях (@go) пишіть «/назва» або «/назва\\підтека». Можна %змінні% середовища."));
                let mut remove = None;
                look::grid(ui, egui::Grid::new("aliases").num_columns(3).min_row_height(0.0).spacing([8.0, 4.0]), |ui| {
                    if !n.aliases.is_empty() {
                        ui.label(crate::i18n::t("Назва"));
                        ui.label(crate::i18n::t("Тека"));
                        ui.label("");
                        ui.end_row();
                    }
                    for (i, (a, p)) in n.aliases.iter_mut().enumerate() {
                        ui.add_sized([140.0, 28.0], TextEdit::singleline(a).hint_text(crate::i18n::t("робота")));
                        let ok = p.trim().is_empty() || std::path::Path::new(&crate::win::expand_env(p.trim())).is_dir();
                        let r = ui.add_sized([360.0, 28.0], TextEdit::singleline(p).hint_text(crate::i18n::t(r"D:\Робота")));
                        if !ok {
                            r.on_hover_text(crate::i18n::t("Такої теки немає"));
                        }
                        if ui.small_button("✕").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
                if let Some(i) = remove {
                    n.aliases.remove(i);
                }
                if ui.button(crate::i18n::t("+ Додати псевдонім")).clicked() {
                    n.aliases.push((String::new(), String::new()));
                }
                head(ui, crate::i18n::t("Вбудовані"));
                let b: Vec<String> = crate::pane::builtin_aliases().iter().map(|(a, _)| format!("/{a}")).collect();
                note(ui, &b.join("  "));
            }
            26 => {
                let num = |v: u64| {
                    let s = v.to_string();
                    let mut o = String::new();
                    for (i, c) in s.chars().enumerate() {
                        if i > 0 && (s.len() - i) % 3 == 0 {
                            o.push('\u{a0}');
                        }
                        o.push(c);
                    }
                    o
                };
                head(ui, crate::i18n::t("Програма Everything"));
                check(ui, &mut n.use_everything, crate::i18n::t("Брати назви з індексу Everything, коли ця програма запущена"));
                note(ui, crate::i18n::t(if crate::everything::running() {
                    "Everything зараз запущено — швидкий пошук бере назви з його індексу. Решту умов «Тека» перевіряє сама."
                } else {
                    "Everything зараз не запущено — пошук іде як звичайно. «Тека» нічого не запускає й не встановлює."
                }));
                head(ui, crate::i18n::t("Власний індекс «Теки»"));
                note(ui, crate::i18n::t("«Тека» один раз обходить вибрані диски, запам'ятовує назви всіх файлів і тек і далі шукає за назвою миттєво — без сторонніх програм. Вимкнено — пошук працює як раніше, обходом тек, і файл індексу не створюється."));
                ui.add_space(4.0);
                check(ui, &mut n.index_on, crate::i18n::t("Індексувати файли для миттєвого пошуку"));
                ui.add_enabled_ui(n.index_on, |ui| {
                    check(ui, &mut n.index_refresh, crate::i18n::t("Оновлювати індекс під час запуску (обхід дисків у фоні; пошук тим часом працює зі збереженим індексом)"));
                    sub(ui, crate::i18n::t("Що індексувати"));
                    let drives: Vec<String> = crate::findex::fixed_drives().iter().map(|d| d.display().to_string()).collect();
                    let is_drive = |r: &str| drives.iter().any(|d| d.eq_ignore_ascii_case(r));
                    for d in &drives {
                        let all = n.index_roots.is_empty();
                        let mut on = all || n.index_roots.iter().any(|r| r.eq_ignore_ascii_case(d));
                        if check(ui, &mut on, crate::tr!("Диск {d}", d)).changed() {
                            if all {
                                n.index_roots = drives.clone();
                            }
                            n.index_roots.retain(|r| !r.eq_ignore_ascii_case(d));
                            if on {
                                n.index_roots.push(d.clone());
                            }
                        }
                    }
                    let mut remove = None;
                    for (i, r) in n.index_roots.iter().enumerate() {
                        if !is_drive(r) {
                            ui.horizontal(|ui| {
                                ui.label(crate::tr!("Тека {r}", r));
                                if ui.small_button("✕").on_hover_text(crate::i18n::t("Не індексувати цю теку")).clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                    }
                    if let Some(i) = remove {
                        n.index_roots.remove(i);
                    }
                    ui.horizontal(|ui| {
                        ui.add_sized([470.0, 28.0], TextEdit::singleline(&mut self.index_new).hint_text(crate::i18n::t("окрема тека, напр. \\\\сервер\\спільна або D:\\Архів")));
                        let p = self.index_new.trim().to_string();
                        if ui.add_enabled(!p.is_empty(), egui::Button::new(crate::i18n::t("+ Додати теку"))).clicked() {
                            if std::path::Path::new(&p).is_dir() {
                                if !n.index_roots.iter().any(|r| r.eq_ignore_ascii_case(&p)) {
                                    n.index_roots.push(p);
                                }
                                self.index_new.clear();
                            }
                        }
                    });
                    note(ui, crate::i18n::t("Якщо нічого не вибрано — індексуються всі локальні диски. Знімні й мережеві диски додаються лише як окрема тека."));
                });
                head(ui, crate::i18n::t("Стан"));
                let st = crate::findex::status();
                if !st.on {
                    note(ui, crate::i18n::t("Індекс зараз вимкнено. Зміни на цій сторінці діють після «Застосувати»."));
                } else {
                    for (root, count, built) in &st.vols {
                        let when = crate::win::local_parts(std::time::UNIX_EPOCH + std::time::Duration::from_secs(*built)).map(|[y, m, d, h, mi]| format!("{y}-{m:02}-{d:02} {h:02}:{mi:02}")).unwrap_or_default();
                        ui.label(crate::tr!("{root} — {} елементів, обхід {when}", root, num(*count as u64), when));
                    }
                    if let Some((root, c)) = &st.scanning {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(crate::tr!("Обхід {root}: {} елементів…", root, num(*c)));
                        });
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(st.scanning.is_none(), egui::Button::new(crate::i18n::t("Переіндексувати зараз"))).clicked() {
                            crate::findex::rebuild();
                        }
                        if st.file_size > 0 {
                            ui.label(RichText::new(crate::tr!("Файл teka-index.dat: {}", crate::model::fmt_size(st.file_size))).small().color(crate::theme::pal().dim));
                        }
                    });
                    note(ui, crate::i18n::t("Зміни на цій сторінці діють після «Застосувати»."));
                }
                ui.add_space(4.0);
                note(ui, crate::i18n::t("Індекс використовується, коли в пошуку задано назву або розширення (панель пошуку Ctrl+F і швидкий пошук). Розмір, дату, текст у файлах і фільтри «Тека» перевіряє на знайдених файлах сама. Пошук в архівах і пошук без назви йдуть обходом тек."));
                note(ui, crate::i18n::t("Нові, перейменовані й видалені файли потрапляють в індекс одразу, поки «Тека» працює (зокрема у фоновому режимі). Пам'ять — приблизно 60 МБ на мільйон файлів."));
            }
            28 => {
                head(ui, crate::i18n::t("Команди для інших програм"));
                check(ui, &mut n.remote_api, crate::i18n::t("Дозволити іншим програмам питати «Теку» й відкривати в ній теки"));
                note(ui, crate::i18n::t("Для скриптів, AutoHotkey, Stream Deck тощо: що відкрито й вибрано, відкрити теку, виділити файли. Копіювати, змінювати, видаляти чи запускати файли команди не можуть. Відповідь — JSON."));
                for c in ["Teka.exe --state", "Teka.exe --open \"D:\\Photos\" --pane=right --new-tab", "Teka.exe --select \"D:\\Photos\\1.jpg\" \"D:\\Photos\\2.jpg\""] {
                    ui.add(egui::Label::new(egui::RichText::new(c).monospace()).selectable(true));
                }
                head(ui, crate::i18n::t("Помічники зі штучним інтелектом (MCP)"));
                check(ui, &mut n.remote_mcp, crate::i18n::t("Дозволити помічникам бачити, що відкрито, і шукати файли"));
                note(ui, crate::i18n::t("Цей дозвіл — лише на читання: відкриті й вибрані файли, вміст тек (назви, розміри, дати) і пошук. Прочитати вміст файлів помічник через «Теку» не може, але може шукати файли за текстом у них."));
                note(ui, crate::i18n::t("Назви файлів і тек з усіх дисків потраплять до помічника, а отже й до сервісу, на якому він працює. Сама «Тека» нічого в мережу не надсилає."));
                ui.add_enabled_ui(n.remote_mcp, |ui| {
                    check(ui, &mut n.remote_write, crate::i18n::t("Дозволити помічникам змінювати файли"));
                    note(ui, crate::i18n::t("Створювати теки, перейменовувати, копіювати, переміщати й викидати в Кошик. Замінити наявний файл чи видалити назавжди помічник не може; теки Windows, програм і файли самої «Теки» для нього закриті. Усе записується в журнал операцій."));
                    ui.add_enabled_ui(n.remote_write, |ui| {
                        ui.indent("remote-ask", |ui| {
                            check(ui, &mut n.remote_ask, crate::i18n::t("Питати мене перед кожною зміною"));
                            if !n.remote_ask {
                                ui.colored_label(crate::theme::pal().status, crate::i18n::t("Помічник змінюватиме файли без запитань. Його можуть збити з пантелику назви файлів і чужі тексти — вимикайте, лише якщо довіряєте йому повністю."));
                            }
                        });
                    });
                });
                if ui.button(crate::i18n::t("Скопіювати налаштування для помічника")).on_hover_text(crate::remote::mcp_config()).clicked() {
                    ui.ctx().copy_text(crate::remote::mcp_config());
                }
                note(ui, crate::i18n::t("Усі дозволи типово вимкнено. Зміни на цій сторінці діють після «Застосувати»; якщо помічник уже під'єднаний, під'єднайте його знову."));
            }
            25 => {
                head(ui, crate::i18n::t("Хмарні сховища"));
                note(ui, crate::i18n::t("Google Drive, OneDrive і Dropbox відкриваються як теки: «Сервери → Підключитися…» → тип сховища. Вхід — у браузері, пароля «Тека» не бачить."));
                note(ui, crate::i18n::t("Для входу потрібен ідентифікатор клієнта: зареєструйте застосунок у сервісі (безкоштовно) й вставте ідентифікатор сюди. Адреса перенаправлення — http://localhost:53682/"));
                ui.add_space(4.0);
                look::grid(ui, egui::Grid::new("cloud-ids").num_columns(2).spacing([8.0, 6.0]), |ui| {
                    ui.label("Google Drive:");
                    ui.add_sized([400.0, 28.0], TextEdit::singleline(&mut n.cloud_gdrive).hint_text("Client ID (…apps.googleusercontent.com)"));
                    ui.end_row();
                    ui.label(crate::i18n::t("Секрет Google:"));
                    ui.add_sized([400.0, 28.0], TextEdit::singleline(&mut n.cloud_gdrive_secret).password(true).hint_text("Client secret (GOCSPX-…)"));
                    ui.end_row();
                    ui.label("OneDrive:");
                    ui.add_sized([400.0, 28.0], TextEdit::singleline(&mut n.cloud_onedrive).hint_text("Application (client) ID"));
                    ui.end_row();
                    ui.label("Dropbox:");
                    ui.add_sized([400.0, 28.0], TextEdit::singleline(&mut n.cloud_dropbox).hint_text("App key"));
                    ui.end_row();
                });
                head(ui, crate::i18n::t("Як отримати ідентифікатор"));
                note(ui, crate::i18n::t("Google: Google Cloud Console → новий проєкт → увімкнути Google Drive API → екран згоди OAuth (External, себе — у тестувальники) → Credentials → OAuth client ID, тип «Desktop app». Скопіювати Client ID і Client secret. Поки застосунок у режимі Testing, Google просить входити знову раз на 7 днів."));
                note(ui, crate::i18n::t("OneDrive: Microsoft Entra → App registrations → New registration: облікові записи «any organizational directory and personal Microsoft accounts», Redirect URI — «Public client/native (mobile & desktop)» http://localhost:53682/. Скопіювати Application (client) ID."));
                note(ui, crate::i18n::t("Dropbox: App Console → Create app → Scoped access, Full Dropbox. Permissions: files.metadata.read/write, files.content.read/write. Settings → OAuth 2 → Redirect URIs: http://localhost:53682/ (і «Allow public clients»). Скопіювати App key."));
                ui.horizontal(|ui| {
                    ui.hyperlink_to("Google Cloud Console", "https://console.cloud.google.com/apis/credentials");
                    ui.hyperlink_to("Microsoft Entra", "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade");
                    ui.hyperlink_to("Dropbox App Console", "https://www.dropbox.com/developers/apps");
                });
                ui.add_space(4.0);
                note(ui, crate::i18n::t("Ключі входу зберігаються зашифрованими (DPAPI — лише для вашого користувача Windows) у teka-cloud.dat поруч з Teka.exe. Вийти з облікового запису — прибрати його з адресної книги."));
            }
            _ => {}
        }
    }
}

/// What is typed for a new translation file.
#[derive(Default)]
pub struct OwnLang {
    /// The code chosen from the list; “?” — another language, typed by hand.
    pick: String,
    code: String,
    name: String,
    error: Option<String>,
}

/// The part “Own translation” of the page “Language and scale” (`langfiles.rs`).
pub fn translations(ui: &mut egui::Ui, o: &mut OwnLang, lang: &mut String, files: &[crate::langfiles::LangFile]) {
    use crate::langfiles::OFFERED;
    let t = crate::i18n::t;
    head(ui, t("Свій переклад"));
    note(ui, t("Додайте свою мову або виправте готову: «Тека» створить текстовий файл, де поруч стоять оригінал, англійський текст і місце для перекладу. Перекладати можна частинами, решта буде англійською. Після збереження файла зміни видно одразу."));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let built_in = || crate::i18n::LANGS.iter().skip(1).map(|l| (l.0, l.1));
        let shown = match o.pick.as_str() {
            "" => t("Виберіть мову…").to_string(),
            "?" => t("Інша мова…").to_string(),
            c => OFFERED.iter().copied().chain(built_in()).find(|l| l.0 == c).map_or(String::new(), |l| l.1.to_string()),
        };
        egui::ComboBox::from_id_salt("own-lang").selected_text(shown).width(220.0).height(420.0).show_ui(ui, |ui| {
            let free = |c: &str| files.iter().all(|f| f.code != c);
            for (c, n) in OFFERED.iter().copied().filter(|l| free(l.0)) {
                // the names of Asian languages need their fonts
                crate::cjk::note(n);
                ui.selectable_value(&mut o.pick, c.to_string(), n);
            }
            ui.selectable_value(&mut o.pick, "?".to_string(), t("Інша мова…"));
            ui.separator();
            ui.weak(t("Виправити готову:"));
            for (c, n) in built_in().filter(|l| free(l.0)) {
                ui.selectable_value(&mut o.pick, c.to_string(), n);
            }
        });
        if o.pick == "?" {
            ui.add(TextEdit::singleline(&mut o.code).hint_text(t("код, напр. it")).desired_width(80.0));
            ui.add(TextEdit::singleline(&mut o.name).hint_text(t("назва мови")).desired_width(130.0));
        }
        if ui.add_enabled(!o.pick.is_empty(), egui::Button::new(t("Створити файл"))).clicked() {
            let (code, name) = match o.pick.as_str() {
                "?" => (o.code.trim().to_string(), o.name.trim().to_string()),
                c => (c.to_string(), OFFERED.iter().copied().chain(built_in()).find(|l| l.0 == c).map_or(String::new(), |l| l.1.to_string())),
            };
            match crate::langfiles::create(&code, &name) {
                Ok(_) => {
                    *o = OwnLang::default();
                    *lang = code;
                }
                Err(e) => o.error = Some(e),
            }
        }
    });
    if let Some(e) = &o.error {
        ui.colored_label(crate::theme::pal().error, e);
    }
    for f in files {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&f.name).strong());
            ui.weak(format!("lang\\{}.txt", f.code));
            match &f.error {
                Some(e) => ui.colored_label(crate::theme::pal().error, e),
                None => ui.label(crate::tr!("перекладено {done} з {total}", f.done, f.total)),
            };
        });
        ui.horizontal(|ui| {
            if ui.button(t("Відкрити файл")).clicked() {
                let p = f.path.clone();
                crate::win::open_bg(move || Ok(p));
            }
            if ui.button(t("Показати теку")).clicked() {
                let d = crate::langfiles::dir();
                crate::win::open_bg(move || Ok(d));
            }
            let new = ui.add_enabled(f.absent > 0, egui::Button::new(t("Доповнити новими рядками")));
            let new = if f.absent > 0 { new.on_hover_text(crate::tr!("У цій версії «Теки» є нові тексти: {n}. Ваш переклад збережеться, попередній файл лишиться поруч (.bak).", f.absent)) } else { new };
            if new.clicked() {
                o.error = crate::langfiles::update(f).err();
            }
        });
        for (n, e) in f.issues.iter().take(5) {
            ui.colored_label(crate::theme::pal().status, crate::tr!("рядок {n}: {e}", n, e));
        }
        if f.issues.len() > 5 {
            ui.weak(crate::tr!("…і ще {n}. Ці рядки показуються англійською.", f.issues.len() - 5));
        }
    }
    if !files.is_empty() {
        ui.add_space(4.0);
        note(ui, t("Готовим файлом можна поділитися: інша людина кладе його в теку lang поруч із налаштуваннями «Теки» й вибирає мову тут. Беріть чужі файли лише в тих, кому довіряєте: неправильний підпис на кнопці теж може нашкодити."));
    }
}
