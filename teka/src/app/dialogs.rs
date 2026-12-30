//! egui dialogs (renaming, new folder, FTP, “file exists” and others). A part of `impl App` moved out of app.rs
//! (0.31).

use super::*;

impl App {
    /// The “File already exists” dialog for the current copying. The question “could not copy” (or “not enough
    /// space” before the start) — 0.46.16.
    pub(super) fn error_dialog(&mut self, ctx: &egui::Context) {
        let f = crate::copier::current().and_then(|p| Some((p.failure.lock().unwrap_or_else(|e| e.into_inner()).clone()?, p.clone())));
        let Some((f, p)) = f else {
            self.holders = None;
            return;
        };
        use crate::copier::OnError;
        // a running program cannot be written over: Windows calls that “access denied”
        let file = match f.code {
            _ if f.space => None,
            32 | 33 => Some(&f.src),
            5 if win::look(&f.dst) == Some(win::Kind::File) => Some(&f.dst),
            _ => None,
        };
        if self.holders.as_ref().map(|h| &h.file) != file {
            self.holders = file.cloned().map(busy::Busy::new);
        }
        let pl = crate::theme::pal();
        let mut pick: Option<OnError> = None;
        let fname = f.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.src.display().to_string());
        let title = if f.space { crate::i18n::t("Не вистачає місця") } else if p.kind == crate::copier::Kind::Delete { crate::i18n::t("Не вдалося видалити") } else if p.mv { crate::i18n::t("Не вдалося перемістити") } else { crate::i18n::t("Не вдалося скопіювати") };
        // a program works in this folder: `Busy` says what to do
        let in_folder = file.is_some_and(|p| win::look(p) == Some(win::Kind::Dir));
        egui::Window::new(title)
            .id(egui::Id::unique("copy-error-dialog"))
            .order(egui::Order::Foreground) // above the window of the progress, which covered its buttons
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                dialog_style(ui);
                if self.dialog.is_some() {
                    dialog_modal(ui); // this question lies over the dialog
                }
                ui.set_width(600.0);
                ui.horizontal(|ui| {
                    let (icon, tone) = if f.space { ("hard-drive", crate::menuicons::Tone::Yellow) } else { ("triangle-alert", crate::menuicons::Tone::Red) };
                    if let Some(t) = crate::menuicons::icon(ui.ctx(), icon, tone) {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(26.0, 26.0))));
                    }
                    ui.vertical(|ui| {
                        let head = if f.space { crate::tr!("Файли можуть не вміститися в «{}»", f.dst.display()) } else { crate::tr!("«{}»", fname) };
                        ui.add(egui::Label::new(RichText::new(head).strong().size(15.5)).wrap());
                        if !f.space {
                            ui.add(egui::Label::new(RichText::new(f.src.display().to_string()).small().color(pl.dim)).truncate()).on_hover_text(f.src.display().to_string());
                        }
                    });
                });
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(pl.list_bg)
                    .stroke(egui::Stroke::new(1.0, pl.line))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let msg = if in_folder { crate::i18n::t("Тека використовується іншою програмою") } else { f.msg.as_str() };
                        ui.add(egui::Label::new(RichText::new(msg).color(if f.space { pl.text } else { pl.error })).wrap());
                    });
                if let Some(h) = &mut self.holders {
                    ui.add_space(4.0);
                    h.ui(ui, f.code != 5);
                }
                ui.add_space(4.0);
                let hint = if f.space {
                    crate::i18n::t("Звільніть місце й натисніть «Перевірити ще раз». Файли, які буде замінено, теж звільнять трохи місця.")
                } else if p.kind == crate::copier::Kind::Delete {
                    crate::i18n::t("Закрийте програму, що тримає файл, і натисніть «Повторити».")
                } else {
                    crate::i18n::t("Виправте причину (закрийте програму, що тримає файл, звільніть місце, підключіть диск) і натисніть «Повторити».")
                };
                if !in_folder {
                    ui.add(egui::Label::new(RichText::new(hint).color(pl.dim)).wrap());
                }
                ui.add_space(8.0);
                ui.separator();
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let sz = vec2(0.0, 28.0);
                    if f.space {
                        if ui.add(main_button(crate::i18n::t("Перевірити ще раз")).min_size(sz)).clicked() {
                            pick = Some(OnError::Retry);
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Копіювати все одно")).min_size(sz)).clicked() {
                            pick = Some(OnError::Skip);
                        }
                    } else {
                        if ui.add(main_button(crate::i18n::t("Повторити")).min_size(sz)).clicked() {
                            pick = Some(OnError::Retry);
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Пропустити")).min_size(sz)).clicked() {
                            pick = Some(OnError::Skip);
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Пропускати всі такі")).min_size(sz)).on_hover_text(crate::i18n::t("Не питати більше про файли з тією самою причиною")).clicked() {
                            pick = Some(OnError::SkipAll);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(crate::i18n::t("Скасувати все")).min_size(sz)).clicked() {
                            pick = Some(OnError::Cancel);
                        }
                    });
                });
            });
        if let Some(a) = pick {
            p.answer_error(a);
        }
    }

    /// Windows for looking at that are hard to bring up in a test copy.
    #[cfg(debug_assertions)]
    pub(super) fn test_dialog(&mut self, name: &str, ctx: &egui::Context) -> bool {
        let first = true;
        let text = String::from("Sample");
        let dir = PathBuf::from(r"C:\Sample");
        self.dialog = Some(match name {
            "new_file" => Dialog::NewFile { dir, text: "Sample.txt".into(), first },
            "password" => Dialog::FtpPassword { base: "sftp://demo@files.example.com".into(), text: String::new(), save: false, first },
            "arckey" => Dialog::ArcKey { arc: dir.join("Sample.zip"), file: None, text: String::new(), first, then: AfterKey::Nothing, busy: false, wrong: Some(crate::arckey::wrong()) },
            "hostkey" => Dialog::HostKey { base: "sftp://demo@files.example.com".into(), fp: "SHA256:uNiVztksCsDhcc0u9e8BrLJ5m2mFJbF1bFvDk3xT0aQ".into() },
            "cloud" => Dialog::CloudLogin { base: "gdrive://personal".into() },
            "tab_label" => Dialog::TabLabel { pane: 0, idx: 0, text, first },
            "tab_group" => Dialog::TabGroupName { pane: 0, text, first },
            "collection" => Dialog::CollectionName { text, first, add: vec![dir], rename: None },
            "collection_rename" => Dialog::CollectionName { text, first, add: Vec::new(), rename: Some("Sample".into()) },
            "rename" => Dialog::Rename { path: dir.join("Sample.txt"), text: "Sample.txt".into(), first },
            "server_delete" => Dialog::Confirm { title: crate::i18n::t("Видалення з сервера").into(), text: crate::tr!("Перемістити в Кошик {what}?", "Sample"), danger: true, then: ConfirmThen::Script },
            "split" => {
                let f = self.sel().first().cloned().unwrap_or_else(|| dir.join("Sample.bin"));
                let to = f.parent().map(Path::to_path_buf).unwrap_or_default();
                Dialog::Split(Box::new(SplitDlg::new(f, to)))
            }
            "erase" => {
                let sel = self.sel();
                Dialog::Erase(Box::new(crate::erase::EraseDlg::files(if sel.is_empty() { vec![dir] } else { sel }, ctx)))
            }
            "wipe" => Dialog::Erase(Box::new(crate::erase::EraseDlg::drive(PathBuf::from(r"C:\")))),
            "script" => Dialog::Confirm { title: crate::i18n::t("Сценарій").into(), text, danger: false, then: ConfirmThen::Script },
            "crash" => {
                self.crash_report = Some(("=== 2026-01-01 12:00:00 · Teka 0.0.0 ===\nSample panic at sample.rs:1\nline two\n".into(), true));
                return true;
            }
            _ => return crate::update::test_state(name).map(|_| self.update_win = true).is_some(),
        });
        true
    }

    pub(super) fn replace_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = crate::copier::current() else { return };
        let Some(c) = p.conflict.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
        use crate::copier::Answer;
        let mut pick: Option<(Answer, bool)> = None;
        let when = |x: Option<std::time::SystemTime>| crate::model::fmt_time(x);
        // the own-name field is separate for every new conflict
        if self.replace_name.as_ref().is_none_or(|(d, _)| *d != c.dst) {
            let n = crate::copier::unique_name(&c.dst).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.replace_name = Some((c.dst.clone(), n));
        }
        let mtime = |x: Option<std::time::SystemTime>| crate::thumbs::mtime_key(x);
        let thumbs = [self.thumbs.get(&c.src, 96, mtime(c.src_time)), self.thumbs.get(&c.dst, 96, mtime(c.dst_time))];
        let mut rename_to: Option<String> = None;
        let pl = crate::theme::pal();
        let fname = c.dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bigger = |a: u64, b: u64| a > b;
        // 0.44.8: two cards “new / existing” and big buttons with an explanation — instead of a table and a row of
        //   small buttons
        egui::Window::new(crate::i18n::t("Файл уже існує"))
            .id(egui::Id::unique("replace-dialog"))
            .order(egui::Order::Foreground) // above the window of the progress, which covered its buttons
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                dialog_style(ui);
                if self.dialog.is_some() {
                    dialog_modal(ui); // this question lies over the dialog
                }
                ui.set_width(620.0);
                // a low window: the pictures give way first, then the content scrolls (“Cancel all” was beyond the edge)
                let pic = (ui.ctx().content_rect().height() - 640.0).clamp(0.0, 84.0);
                let pic = if pic < 24.0 { 0.0 } else { pic };
                tall(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(t) = crate::menuicons::icon(ui.ctx(), "file-question", crate::menuicons::Tone::Yellow) {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(26.0, 26.0))));
                    }
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(crate::tr!("«{}» уже є в цій теці", fname)).strong().size(15.5)).wrap());
                        ui.label(RichText::new(crate::i18n::t("Виберіть, що зробити з новим файлом.")).color(pl.dim));
                    });
                });
                ui.add_space(8.0);
                // the cards of both files
                let card_w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                ui.horizontal_top(|ui| {
                    for k in 0..2 {
                        let (title, path, size, time, other_size, other_time) = if k == 0 {
                            (crate::i18n::t("Новий — той, що прийде"), &c.src, c.src_size, c.src_time, c.dst_size, c.dst_time)
                        } else {
                            (crate::i18n::t("Наявний — у теці призначення"), &c.dst, c.dst_size, c.dst_time, c.src_size, c.src_time)
                        };
                        egui::Frame::new()
                            .fill(pl.list_bg)
                            .stroke(egui::Stroke::new(1.0, pl.line))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(card_w - 22.0);
                                // the frame inherits the row's horizontal layout — the content of the card goes in a
                                // column
                                ui.vertical(|ui| {
                                ui.label(RichText::new(title).strong());
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), pic), Sense::hover());
                                if let Some((id, size)) = thumbs[k] {
                                    let s = (pic / size.x.max(1.0)).min(pic / size.y.max(1.0));
                                    ui.painter().image(id, Rect::from_center_size(r.center(), size * s), uv(), Color32::WHITE);
                                }
                                let tag = |ui: &mut Ui, text: String, mark: Option<String>| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(text).size(14.0));
                                        if let Some(m) = mark {
                                            ui.label(RichText::new(m).small().strong().color(crate::theme::main_colors().1).background_color(crate::theme::main_colors().0));
                                        }
                                    });
                                };
                                tag(ui, crate::tr!("{} ({} Б)", crate::model::fmt_size(size), size), (size != other_size && bigger(size, other_size)).then(|| format!(" {} ", crate::i18n::t("більший"))));
                                tag(ui, when(time), (time > other_time).then(|| format!(" {} ", crate::i18n::t("новіший"))));
                                ui.add(egui::Label::new(RichText::new(path.parent().map(|d| d.display().to_string()).unwrap_or_default()).color(pl.dim)).wrap());
                                });
                            });
                        if k == 0 {
                        }
                    }
                });
                ui.add_space(8.0);
                if let Some(why) = c.lost {
                    ui.horizontal(|ui| {
                        if let Some(t) = crate::menuicons::icon(ui.ctx(), "triangle-alert", crate::menuicons::Tone::Red) {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(20.0, 20.0))));
                        }
                        ui.add(egui::Label::new(RichText::new(match why {
                            win::NoWayBack::NoBin => crate::i18n::t("Після заміни наявний файл не повернути: тут немає Кошика."),
                            win::NoWayBack::TooBig => crate::i18n::t("Після заміни наявний файл не повернути: він не вміщається в Кошик."),
                        }).strong()).wrap());
                    });
                    if c.own {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::t("Наявний файл щойно перенесено цією ж дією, іншого примірника немає. Щоб не втратити його, виберіть «Зберегти обидва».")).color(pl.error)).wrap());
                    }
                    ui.add_space(8.0);
                }
                // big buttons: icon, name, explanation
                let bw = (ui.available_width() - 8.0) / 2.0;
                let big = |ui: &mut Ui, icon: &'static str, tone: crate::menuicons::Tone, title: &str, sub: String| -> bool {
                    let w = bw;
                    let (r, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
                    let hov = resp.hovered();
                    ui.painter().rect(r, 6.0, if hov { pl.hover } else { pl.list_bg }, egui::Stroke::new(1.0, if hov { pl.accent } else { pl.line }), egui::StrokeKind::Inside);
                    if let Some(tx) = crate::menuicons::icon(ui.ctx(), icon, tone) {
                        ui.painter().image(tx, Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(20.0, 20.0)), uv(), Color32::WHITE);
                    }
                    let clip = ui.painter().with_clip_rect(r.shrink(2.0));
                    // a longer explanation (other languages) is made smaller instead of being cut off
                    let room = r.width() - 50.0;
                    let wide = clip.layout_no_wrap(sub.clone(), egui::FontId::proportional(12.0), pl.dim).size().x;
                    let small = (12.0 * room / wide.max(1.0)).clamp(9.5, 12.0);
                    clip.text(pos2(r.left() + 42.0, r.top() + 9.0), Align2::LEFT_TOP, title, egui::FontId::proportional(14.5), pl.text);
                    clip.text(pos2(r.left() + 42.0, r.top() + 28.0), Align2::LEFT_TOP, sub, egui::FontId::proportional(small), pl.dim);
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                };
                // the tick stays until an answer is given; Shift is the same for one click
                let tick = egui::Id::unique("replace-for-all");
                let shift = ui.ctx().input(|i| i.modifiers.shift);
                let mut all = shift || ui.data(|d| d.get_temp(tick)).unwrap_or(false);
                use crate::menuicons::Tone;
                ui.horizontal(|ui| {
                    if big(ui, "arrow-down-to-line", Tone::Blue, crate::i18n::t("Замінити"), crate::i18n::t("Записати новий замість наявного").to_string()) {
                        pick = Some((Answer::Replace, all));
                    }
                    if big(ui, "arrow-right", Tone::Text, crate::i18n::t("Пропустити"), crate::i18n::t("Залишити наявний, новий не копіювати").to_string()) {
                        pick = Some((Answer::Skip, all));
                    }
                });
                ui.add_space(4.0);
                let both = crate::copier::unique_name(&c.dst).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui.horizontal(|ui| {
                    if big(ui, "history", Tone::Green, crate::i18n::t("Залишити новіший"), crate::i18n::t("Замінити, лише якщо новий файл новіший").to_string()) {
                        pick = Some((Answer::KeepNewer, all));
                    }
                    if big(ui, "copy-plus", Tone::Purple, crate::i18n::t("Зберегти обидва"), crate::tr!("Новий отримає назву «{}»", both)) {
                        pick = Some((Answer::RenameNew, all));
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Або нова назва:"));
                    if let Some((_, n)) = &mut self.replace_name {
                        let r = ui.add(TextEdit::singleline(n).desired_width(300.0));
                        // otherwise the focus is dropped at the end of the frame and the keys go to the file list
                        if r.has_focus() || r.gained_focus() || r.clicked() {
                            self.text_focus = true;
                        }
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.button(crate::i18n::t("Перейменувати так")).clicked() || enter {
                            rename_to = Some(n.clone());
                        }
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if ui.checkbox(&mut all, crate::i18n::t("Для всіх наступних конфліктів (або Shift)")).changed() {
                        ui.data_mut(|d| d.insert_temp(tick, all));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(crate::i18n::t("Скасувати все")).clicked() {
                            pick = Some((Answer::Cancel, false));
                        }
                    });
                });
                });
            });
        if let Some(n) = rename_to {
            p.answer_rename(n);
        } else if let Some((a, all)) = pick {
            ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("replace-for-all")));
            p.answer(a, all);
        }
    }

    /// A question before an action: Enter — do it, Esc — do not.
    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Confirm { title, text, danger, then }) = &self.dialog else { return };
        // the button says what will happen; it is read without the question
        let (yes, no) = match then {
            // no bin for them (`recycle_question`)
            ConfirmThen::Recycle(_) if *danger => (k!("Видалити назавжди"), k!("Скасувати")),
            ConfirmThen::Recycle(_) | ConfirmThen::ServerDelete(..) => (k!("Видалити"), k!("Скасувати")),
            ConfirmThen::RecyclePurge(_) | ConfirmThen::ForGood(_) => (k!("Видалити назавжди"), k!("Скасувати")),
            ConfirmThen::Backups => (k!("Резервні копії…"), k!("Закрити")),
            ConfirmThen::StopPrint => (k!("Скасувати друк"), k!("Друкувати далі")),
            ConfirmThen::Rename(..) => (k!("Перейменувати"), k!("Скасувати")),
            ConfirmThen::UndoForGood(_) => (k!("Видалити назавжди"), k!("Залишити")),
            ConfirmThen::Undo(_) => (k!("Прибрати в Кошик"), k!("Залишити")),
            ConfirmThen::Sync => (k!("Синхронізувати"), k!("Скасувати")),
            ConfirmThen::EmptyBin => (k!("Очистити Кошик"), k!("Скасувати")),
            ConfirmThen::Op(FileOp::Move, ..) => (k!("   Перемістити   "), k!("Скасувати")),
            ConfirmThen::Op(..) => (k!("Копіювати"), k!("Скасувати")),
            ConfirmThen::Replace(..) | ConfirmThen::ReplaceAll(..) => (k!("Замінити"), k!("Скасувати")),
            ConfirmThen::Quit => (k!("Закрити «Теку»"), k!("Не закривати")),
            ConfirmThen::Join(..) => (k!("Об'єднати"), k!("Скасувати")),
            // the question is the author's own
            ConfirmThen::Script => (k!("Так"), k!("Ні")),
        };
        let mut answer: Option<bool> = None;
        let mut open = true;
        egui::Window::new(title.as_str()).id(egui::Id::unique("confirm-dialog")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -60.0]).open(&mut open).show(ctx, |ui| {
            dialog_style(ui);
            dialog_modal(ui);
            ui.set_min_width(340.0);
            ui.set_max_width(460.0);
            ui.horizontal(|ui| {
                let (name, tone) = if *danger { ("triangle-alert", crate::menuicons::Tone::Red) } else { ("circle-help", crate::menuicons::Tone::Blue) };
                if let Some(t) = crate::menuicons::icon(ui.ctx(), name, tone) {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(28.0, 28.0))));
                }
                ui.add(egui::Label::new(text.as_str()).wrap());
            });
            ui.add_space(8.0);
            answer = dialog_row(ui, Some((yes.t(), true)), *danger, no.t(), |_| {});
        });
        if !open {
            answer = Some(false);
        }
        if answer.is_none() {
            // Del and Enter by habit, and there is no bin: a file must not vanish for good like that; and no work or last copy
            // by an undo, even into the bin
            let habit = matches!(then, ConfirmThen::Undo(_) | ConfirmThen::UndoForGood(_) | ConfirmThen::Quit | ConfirmThen::Sync) || *danger && matches!(then, ConfirmThen::Recycle(_));
            answer = ctx.input(|i| if !habit && i.key_pressed(egui::Key::Enter) { Some(true) } else if i.key_pressed(egui::Key::Escape) { Some(false) } else { None });
        }
        let Some(yes) = answer else { return };
        let Some(Dialog::Confirm { then, .. }) = self.dialog.take() else { return };
        match (then, yes) {
            (ConfirmThen::Recycle(paths), true) => self.run_op(FileOp::Recycle, paths, None),
            (ConfirmThen::Backups, true) => self.actions.push(Action::OpenBackups),
            (ConfirmThen::Rename(p, name), true) => drop(self.rename_typed(p, name)),
            (ConfirmThen::Undo(i) | ConfirmThen::UndoForGood(i), true) => {
                if let Some(i) = self.jobs.place(i) {
                    self.undo_entry(i, true);
                }
            },
            (ConfirmThen::Sync, true) => self.sync_out(SyncOut::Run),
            (ConfirmThen::ForGood(paths), true) => self.submit_op(FileOp::Delete, paths, None),
            (ConfirmThen::RecyclePurge(paths), true) => {
                let what = plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                self.jobs.submit(crate::tr!("Видалення з Кошика: {what}", what), move || crate::recycle::purge(&paths).map(|_| None));
            }
            (ConfirmThen::Op(op, paths, d), true) => {
                if op == FileOp::Move {
                    self.forget_cut(&paths);
                }
                self.submit_op(op, paths, Some(d));
            }
            (ConfirmThen::Replace(op, paths, d), true) => {
                if op == FileOp::Move {
                    self.forget_cut(&paths);
                }
                self.run_op_sure(op, paths, Some(d));
            }
            (ConfirmThen::ReplaceAll(zip, d), true) => self.extract_all(zip, d, true),
            (ConfirmThen::Quit, true) => self.quit(ctx),
            (ConfirmThen::StopPrint, true) => self.stop_printing(),
            (ConfirmThen::Join(parts, out), true) => self.join(parts, out),
            (ConfirmThen::EmptyBin, true) => {
                self.jobs.submit(crate::i18n::t("Очищення Кошика"), || crate::recycle::empty().map(|_| None));
            }
            (ConfirmThen::ServerDelete(items, what), true) => {
                self.jobs.submit_net(crate::tr!("Видалення з сервера: {what}", what), move || crate::ftp::delete(&items).map(|_| None));
            }
            (ConfirmThen::Script, false) => {
                self.script.clear();
                self.script_if.clear();
                self.status(crate::i18n::t("Сценарій зупинено"));
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if matches!(self.dialog, Some(Dialog::Confirm { .. })) {
            self.confirm_dialog(ctx);
            return;
        }
        if matches!(self.dialog, Some(Dialog::Busy { .. })) {
            self.busy_dialog(ctx);
            return;
        }
        let Some(d) = &mut self.dialog else {
            if self.dialog_err.take().is_some() {
                ctx.data_mut(|m| m.remove::<String>(egui::Id::unique("dialog-err")));
            }
            return;
        };
        // not at a press of the mouse: the line would go and the buttons would move away from under the pointer
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Key { key: Key::Backspace | Key::Delete, .. }))) {
            self.dialog_err = None;
        }
        let err = self.dialog_err.clone();
        ctx.data_mut(|m| {
            m.remove::<String>(egui::Id::unique("dialog-err"));
            if let Some(e) = err {
                m.insert_temp(egui::Id::unique("dialog-err"), e);
            }
        });
        let (mut close, mut submit) = (false, false);
        let title = match d {
            Dialog::Confirm { .. } | Dialog::Busy { .. } => "",
            Dialog::Rename { .. } => crate::i18n::t("Перейменувати"),
            Dialog::NewFolder { .. } => crate::i18n::t("Нова тека"),
            Dialog::NewFile { .. } => crate::i18n::t("Новий текстовий документ"),
            Dialog::Hotkeys => crate::i18n::t("Гарячі клавіші"),
            Dialog::About => crate::i18n::t("Про програму"),
            Dialog::BatchRename(_) => crate::i18n::t("Пакетне перейменування"),
            Dialog::SelectPattern { deselect: false, .. } => crate::i18n::t("Виділити за шаблоном"),
            Dialog::SelectPattern { deselect: true, .. } => crate::i18n::t("Зняти виділення за шаблоном"),
            Dialog::Attrs(_) => crate::i18n::t("Атрибути й дати"),
            Dialog::Split(_) => crate::i18n::t("Розбити файл"),
            Dialog::Erase(d) => d.title(),
            Dialog::TypeSummary(_) => crate::i18n::t("Зведення типів файлів"),
            Dialog::CollectionName { rename: Some(_), .. } => crate::i18n::t("Перейменувати колекцію"),
            Dialog::ZipName { .. } => crate::i18n::t("Стиснути в архів"),
            Dialog::ArcKey { .. } => crate::i18n::t("Архів із паролем"),
            Dialog::FtpPassword { .. } => crate::i18n::t("Вхід на сервер"),
            Dialog::CloudLogin { .. } => crate::i18n::t("Вхід у хмарне сховище"),
            Dialog::HostKey { .. } => crate::i18n::t("Невідомий сервер SFTP"),
            Dialog::FtpConnect { edit: Some(_), .. } => crate::i18n::t("Змінити підключення"),
            Dialog::FtpConnect { .. } => crate::i18n::t("Підключитися до сервера"),
            Dialog::AddressBook => crate::i18n::t("Адресна книга серверів"),
            Dialog::NetMap(_) => crate::i18n::t("Підключити мережевий диск"),
            Dialog::NetUnmap(_) => crate::i18n::t("Відключити мережеві диски"),
            Dialog::SelectAdvanced(_) => crate::i18n::t("Виділити за умовами"),
            Dialog::Convert(..) => crate::i18n::t("Перетворити зображення"),
            Dialog::Format(..) => crate::i18n::t("Формат теки"),
            Dialog::TabLabel { .. } => crate::i18n::t("Підпис вкладки"),
            Dialog::CopyFilter(_, _, f) => if f.mv { crate::i18n::t("Перемістити з фільтром") } else { crate::i18n::t("Копіювати з фільтром") },
            Dialog::LayoutName { .. } => crate::i18n::t("Зберегти розкладку"),
            Dialog::TabGroupName { .. } => crate::i18n::t("Зберегти групу вкладок"),
            Dialog::CollectionName { .. } => crate::i18n::t("Нова колекція"),
        };
        let (new_folder, new_file) = (matches!(d, Dialog::NewFolder { .. }), matches!(d, Dialog::NewFile { .. }));
        let mut attr_out = None;
        let mut split_out = None;
        let mut erase_out = None;
        let mut net_out = None;
        let mut pick_type: Option<String> = None;
        let mut batch: Option<Outcome> = None;
        let mut cfg_dirty = false;
        let mut open = true;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, -60.0])
            .open(&mut open)
            .show(ctx, |ui| {
                dialog_style(ui);
                dialog_modal(ui);
                match d {
                Dialog::Confirm { .. } | Dialog::Busy { .. } => {}
                Dialog::Rename { text, first, path } | Dialog::NewFolder { text, first, dir: path } | Dialog::NewFile { text, first, dir: path } => {
                    ui.label(if new_folder { crate::i18n::t("Назва нової теки:") } else if new_file { crate::i18n::t("Назва файлу:") } else { crate::i18n::t("Нова назва:") });
                    let out = TextEdit::singleline(text).desired_width(380.0).show(ui);
                    if *first {
                        out.response.request_focus();
                        let stem = if !new_folder && win::stands(path) != Some(win::Kind::Dir) {
                            text.rfind('.').filter(|&i| i > 0).map(|i| text[..i].chars().count())
                        } else {
                            None
                        }
                        .unwrap_or_else(|| text.chars().count());
                        let mut st = out.state;
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(stem),
                        )));
                        st.store(ui.ctx(), out.response.id);
                        *first = false;
                    }
                    if out.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::Attrs(d) => attr_out = d.ui(ui),
                Dialog::Split(d) => split_out = d.ui(ui),
                Dialog::Erase(d) => erase_out = d.ui(ui),
                Dialog::NetMap(d) => net_out = d.ui(ui),
                Dialog::NetUnmap(d) => net_out = d.ui(ui),
                Dialog::TypeSummary(rows) => {
                    pick_type = crate::tools::summary_ui(ui, rows);
                    close |= dialog_buttons(ui, None, crate::i18n::t("Закрити"), |_| {}).is_some();
                }
                Dialog::TabLabel { text, first, .. } => {
                    ui.set_min_width(400.0);
                    ui.label(crate::i18n::t("Підпис вкладки (порожньо — назва теки):"));
                    let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
                    if *first {
                        select_all(ui, &r, text);
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |ui| {
                        if ui.button(crate::i18n::t("Як назва теки")).clicked() {
                            text.clear();
                            submit = true;
                        }
                    }) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::TabGroupName { text, first, .. } => {
                    ui.set_min_width(400.0);
                    ui.label(crate::i18n::t("Збережуться всі вкладки цієї панелі (теки, формати, підписи й кольори)."));
                    ui.label(crate::i18n::t("Відкрити групу: правий клік по вкладці → «Групи вкладок»."));
                    ui.label(crate::i18n::t("Назва групи:"));
                    let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
                    if *first {
                        select_all(ui, &r, text);
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::LayoutName { text, first } => {
                    ui.label(crate::i18n::t("Збережуться вкладки обох панелей, дві панелі, дерево й панель перегляду."));
                    ui.label(crate::i18n::t("Назва розкладки:"));
                    let r = ui.add(TextEdit::singleline(text).desired_width(320.0));
                    if *first {
                        crate::app::select_all(ui, &r, text);
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::FtpConnect { proto, host, port, user, pass, path, save, book, first, edit } => {
                    let new = edit.is_none();
                    let form = Connect { proto, host, port, user, pass, path, save, book, first, new };
                    match connect_form(ui, form) {
                        Some(ConnectOut::Go) => submit = true,
                        Some(ConnectOut::Close) => close = true,
                        Some(ConnectOut::CloudIds) => {
                            self.actions.push(Action::SettingsPage(25));
                            close = true;
                        }
                        None => {}
                    }
                }
                Dialog::Format(_, f) => match format_ui(ui, f) {
                    Some(true) => submit = true,
                    Some(false) => close = true,
                    None => {}
                },
                Dialog::CopyFilter(sel, dest, f) => match f.ui(ui, sel.len(), dest, &self.filters) {
                    Some(true) => submit = true,
                    Some(false) => close = true,
                    None => {}
                },
                Dialog::Convert(files, c) => {
                    ui.label(crate::tr!("Вибрано: {}", plural(files.len(), crate::i18n::t("зображення"), crate::i18n::t("зображення"), crate::i18n::t("зображень"))));
                    egui::Grid::new("conv").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label(crate::i18n::t("Формат:"));
                        ui.horizontal(|ui| {
                            for (i, n) in ["JPEG", "PNG", "BMP", "TIFF"].iter().enumerate() {
                                ui.radio_value(&mut c.fmt, i as u8, *n);
                            }
                        });
                        ui.end_row();
                        if c.fmt == 0 {
                            ui.label(crate::i18n::t("Якість:"));
                            ui.add(egui::Slider::new(&mut c.quality, 10..=100));
                            ui.end_row();
                        }
                        ui.label(crate::i18n::t("Розмір:"));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.radio_value(&mut c.resize, 0, crate::i18n::t("без зміни"));
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut c.resize, 1, crate::i18n::t("найбільша сторона"));
                                ui.add(egui::DragValue::new(&mut c.max_side).range(16..=20000).suffix(" px"));
                            });
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut c.resize, 2, crate::i18n::t("масштаб"));
                                ui.add(egui::DragValue::new(&mut c.percent).range(1..=400).suffix(" %"));
                            });
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Поворот:"));
                        ui.horizontal(|ui| {
                            for (i, n) in [crate::i18n::t("немає"), "90°", "180°", "270°"].iter().enumerate() {
                                ui.radio_value(&mut c.rotate, i as u8, *n);
                            }
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Назва:"));
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("назва +"));
                            ui.add(TextEdit::singleline(&mut c.suffix).desired_width(100.0));
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Куди:"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut c.to_other, false, crate::i18n::t("поруч з оригіналом"));
                            ui.radio_value(&mut c.to_other, true, crate::i18n::t("в іншу панель"));
                        });
                        ui.end_row();
                    });
                    ui.label(RichText::new(crate::i18n::t("Поворот за EXIF застосовується автоматично; оригінали не змінюються.")).small().color(dim()));
                    let row = dialog_buttons(ui, Some((crate::i18n::t("   Перетворити   "), true)), crate::i18n::t("Скасувати"), |_| {});
                    match dialog_enter(ui, row) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::SelectAdvanced(c) => {
                    egui::Grid::new("selcond").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label(crate::i18n::t("Назва:"));
                        let r = ui.add(TextEdit::singleline(&mut c.pattern).hint_text(crate::i18n::t("*.jpg; звіт")).desired_width(260.0));
                        if !std::mem::replace(&mut c.shown, true) {
                            r.request_focus();
                        }
                        ui.end_row();
                        ui.label(crate::i18n::t("Що:"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut c.kind, 0, crate::i18n::t("усе"));
                            ui.radio_value(&mut c.kind, 1, crate::i18n::t("файли"));
                            ui.radio_value(&mut c.kind, 2, crate::i18n::t("теки"));
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Розмір, МБ:"));
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("від"));
                            ui.add(TextEdit::singleline(&mut c.min_mb).desired_width(60.0));
                            ui.label(crate::i18n::t("до"));
                            ui.add(TextEdit::singleline(&mut c.max_mb).desired_width(60.0));
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Змінено:"));
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("за останні"));
                            ui.add(TextEdit::singleline(&mut c.newer_days).desired_width(44.0));
                            ui.label(crate::i18n::t("дн., або раніше ніж"));
                            ui.add(TextEdit::singleline(&mut c.older_days).desired_width(44.0));
                            ui.label(crate::i18n::t("дн. тому"));
                        });
                        ui.end_row();
                        ui.label(crate::i18n::t("Атрибути:"));
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.hidden, crate::i18n::t("приховані"));
                            ui.checkbox(&mut c.readonly, crate::i18n::t("лише читання"));
                            ui.checkbox(&mut c.system, crate::i18n::t("системні"));
                            ui.checkbox(&mut c.archive, crate::i18n::t("архівні"));
                        });
                        ui.end_row();
                    });
                    ui.checkbox(&mut c.deselect, crate::i18n::t("Зняти виділення з тих, що підходять"));
                    let row = dialog_buttons(ui, Some((if c.deselect { crate::i18n::t("   Зняти   ") } else { crate::i18n::t("   Виділити   ") }, true)), crate::i18n::t("Скасувати"), |_| {});
                    match dialog_enter(ui, row) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::AddressBook => {
                    // the title is longer than the empty book in some languages
                    ui.set_min_width(420.0);
                    if self.ftp_sites.is_empty() {
                        ui.weak(crate::i18n::t("Адресна книга порожня. Підключіться через «Сервери → Підключитися…» з галочкою «Додати до адресної книги»."));
                    }
                    let mut go = None;
                    let mut del = None;
                    egui::Grid::new("ftp-book").num_columns(4).spacing([12.0, 8.0]).show(ui, |ui| {
                        for (i, site) in self.ftp_sites.iter_mut().enumerate() {
                            // add_sized: in a Grid desired_width shrinks to the width of the column
                            ui.add_sized([160.0, 28.0], TextEdit::singleline(&mut site.name).align(Align2::LEFT_CENTER));
                            ui.label(crate::ftp::kind_label(&site.url));
                            ui.label(RichText::new(&site.url).small().color(dim()));
                            ui.horizontal(|ui| {
                                if ui.button(crate::i18n::t("Відкрити")).clicked() {
                                    go = Some(site.url.clone());
                                }
                                if ui.button("✕").on_hover_text(crate::i18n::t("Прибрати з книги (для хмарного сховища — ще й вийти з облікового запису)")).clicked() {
                                    del = Some(i);
                                }
                            });
                            ui.end_row();
                        }
                    });
                    if let Some(i) = del {
                        let s = self.ftp_sites.remove(i);
                        if let Some((site, _, _)) = crate::ftp::parse(&s.url).filter(|x| x.0.cloud > 0 && !self.ftp_sites.iter().any(|o| crate::ftp::parse(&o.url).is_some_and(|y| y.0.base == x.0.base))) {
                            crate::cloud::logout(&site.base);
                        }
                        cfg_dirty = true;
                    }
                    if let Some(u) = go {
                        let p = self.active;
                        self.actions.push(Action::GoPath(p, u));
                        close = true;
                    }
                    let mut new = false;
                    close |= dialog_buttons(ui, None, crate::i18n::t("Закрити"), |ui| new = ui.button(crate::i18n::t("Нове підключення…")).clicked()).is_some();
                    if new {
                        self.actions.push(Action::FtpConnect);
                        close = true;
                    }
                    if close {
                        cfg_dirty = true;
                    }
                }
                Dialog::HostKey { base, fp } => {
                    ui.set_min_width(430.0); // the fingerprint on one line
                    ui.label(crate::tr!("«Тека» ще не з'єднувалась із сервером {base}.", base));
                    ui.label(crate::i18n::t("Відбиток ключа сервера:"));
                    ui.label(RichText::new(fp.as_str()).monospace().strong());
                    ui.label(
                        RichText::new(crate::i18n::t("Довіряйте, лише якщо відбиток збігається з тим, що дав адміністратор сервера (ssh-keygen -lf). Ключ буде збережено у файлі known_hosts у теці налаштувань «Теки»."))
                            .small()
                            .color(crate::theme::pal().dim),
                    );
                    match dialog_buttons(ui, Some((crate::i18n::t("   Довіряю, підключитися   "), true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::CloudLogin { base } => {
                    ui.set_min_width(400.0);
                    let site = crate::ftp::parse(base).map(|x| x.0);
                    let kind = crate::ftp::kind_label(base);
                    ui.label(crate::tr!("Щоб відкрити «{}» ({kind}), увійдіть у браузері.", site.as_ref().map(|s| s.host.as_str()).unwrap_or(""), kind));
                    ui.label(RichText::new(crate::tr!("«Тека» відкриє сторінку входу {kind}. Після входу поверніться сюди — тека відкриється сама. Доступ можна відкликати в налаштуваннях облікового запису {kind}.", kind)).small().color(dim()));
                    let ok = site.as_ref().is_some_and(|s| crate::cloud::has_client(s.cloud));
                    if !ok {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(crate::i18n::t("Не задано ідентифікатор клієнта.")).color(crate::theme::pal().error));
                            if ui.button(crate::i18n::t("Налаштування…")).clicked() {
                                self.actions.push(Action::SettingsPage(25));
                                close = true;
                            }
                        });
                    }
                    match dialog_buttons(ui, Some((crate::i18n::t("   Увійти через браузер   "), ok)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::ArcKey { arc, text, first, busy, wrong, .. } => {
                    ui.set_max_width(380.0);
                    let name = arc.file_name().unwrap_or_default().to_string_lossy();
                    ui.add(egui::Label::new(crate::tr!("Пароль для «{}»:", name)).wrap());
                    let r = ui.add_enabled(!*busy, TextEdit::singleline(text).password(true).desired_width(360.0));
                    if *first {
                        select_all(ui, &r, text);
                        r.request_focus();
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !text.is_empty() && !*busy {
                        submit = true;
                    }
                    if let Some(w) = wrong {
                        ui.add(egui::Label::new(RichText::new(w.as_str()).color(crate::theme::pal().error)).wrap());
                    }
                    ui.add(egui::Label::new(RichText::new(crate::i18n::t("«Тека» пам'ятає його, доки її не закрито; на диск він не записується.")).small().color(crate::theme::pal().dim)).wrap());
                    match dialog_buttons(ui, Some((crate::i18n::t("Відкрити"), !text.is_empty() && !*busy)), crate::i18n::t("Скасувати"), |ui| {
                        if *busy {
                            ui.spinner();
                        }
                    }) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::FtpPassword { base, text, save, first } => {
                    ui.label(crate::tr!("Пароль для {base}:", base));
                    let r = ui.add(TextEdit::singleline(text).password(true).desired_width(320.0));
                    if *first {
                        r.request_focus();
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    ui.checkbox(save, crate::i18n::t("Зберегти в Диспетчері облікових даних Windows"));
                    match dialog_buttons(ui, Some((crate::i18n::t("   Увійти   "), true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::ZipName { text, first, files, .. } => {
                    ui.label(crate::tr!("Буде стиснуто: {}", plural(files.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                    ui.label(if crate::archive::seven_available() {
                        crate::i18n::t("Назва архіву (.zip; закінчення .7z — стиснути в 7z):")
                    } else {
                        crate::i18n::t("Назва архіву:")
                    });
                    let r = ui.add(TextEdit::singleline(text).desired_width(320.0));
                    if *first {
                        select_all(ui, &r, text.rsplit_once('.').map_or(&**text, |(s, _)| s));
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::CollectionName { text, first, add, .. } => {
                    ui.set_min_width(400.0);
                    if !add.is_empty() {
                        ui.label(crate::tr!("Буде додано: {}", plural(add.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
                    }
                    ui.label(crate::i18n::t("Назва колекції:"));
                    let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
                    if *first {
                        select_all(ui, &r, text);
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::BatchRename(br) => {
                    batch = wide(ui, 900.0, |ui| {
                        ui.set_min_width(900.0);
                        tall(ui, |ui| br.ui(ui))
                    });
                    if std::mem::take(&mut br.presets_changed) {
                        self.rename_presets = br.presets.clone();
                        cfg_dirty = true;
                    }
                }
                Dialog::SelectPattern { text, first, .. } => {
                    ui.label(crate::i18n::t("Шаблон (кілька — через «;»), напр. *.jpg;*.png або звіт*"));
                    let r = ui.add(TextEdit::singleline(text).desired_width(360.0));
                    if *first {
                        r.request_focus();
                        *first = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        submit = true;
                    }
                    match dialog_buttons(ui, Some(("   OK   ", true)), crate::i18n::t("Скасувати"), |_| {}) {
                        Some(true) => submit = true,
                        Some(false) => close = true,
                        None => {}
                    }
                }
                Dialog::Hotkeys => {
                    let h = (ui.ctx().content_rect().height() - 190.0).clamp(120.0, 520.0);
                    egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).show(ui, |ui| {
                        close_lines(ui);
                        egui::Grid::new("hotkeys").num_columns(2).spacing([24.0, 3.0]).show(ui, |ui| {
                            for (id, label, _) in crate::keys::COMMANDS {
                                let b = crate::keys::binding(&self.keymap, id);
                                if b.is_empty() {
                                    continue;
                                }
                                ui.label(RichText::new(crate::keys::display(b)).strong());
                                ui.label(label.t());
                                ui.end_row();
                            }
                            for (k, v) in HOTKEYS {
                                ui.label(RichText::new(k.t()).strong());
                                ui.label(v.t());
                                ui.end_row();
                            }
                        });
                    });
                    ui.weak(crate::i18n::t("Змінити клавіші: Налаштування → Панелі інструментів → Клавіші"));
                    close |= dialog_buttons(ui, None, crate::i18n::t("Закрити"), |_| {}).is_some();
                }
                Dialog::About => {
                    ui.heading(format!("{} {}", if crate::i18n::is_uk() { "Тека" } else { "Teka" }, { let v = env!("CARGO_PKG_VERSION"); v.strip_suffix(".0").unwrap_or(v) }));
                    ui.label(RichText::new(if crate::install::is_installed() { crate::i18n::t("Встановлена версія") } else { crate::i18n::t("Портативна версія") }).color(dim()));
                    ui.label(crate::i18n::t("Двопанельний файловий менеджер для Windows."));
                    ui.label(crate::i18n::t("Написано на Rust (egui). Відкритий код, ліцензія MIT."));
                    close |= dialog_buttons(ui, None, crate::i18n::t("Закрити"), |ui| {
                        if ui.button("GitHub").on_hover_text(format!("https://github.com/{}", crate::update::REPO)).clicked() {
                            crate::win::open_url(&format!("https://github.com/{}", crate::update::REPO));
                        }
                    })
                    .is_some();
                }
                }
            });
        if !open || esc_closes(ctx) {
            close = true;
        }
        match attr_out {
            Some(DlgOut::Apply(plan)) => {
                self.dialog = None;
                self.jobs.submit(crate::i18n::t("Зміна атрибутів і дат"), move || crate::tools::apply_attrs(plan));
                return;
            }
            Some(DlgOut::Cancel) => close = true,
            None => {}
        }
        match net_out {
            Some(crate::netmap::Out::Close) => close = true,
            Some(crate::netmap::Out::Unmap(roots, force)) => {
                // tabs on these drives go to “This PC”: an open folder and watching it would keep the drive busy
                for tab in crate::app::wins::all_panes!(self).flat_map(|p| p.tabs.iter_mut()) {
                    if matches!(&tab.loc, Loc::Dir(d) if roots.iter().any(|r| d.starts_with(r))) {
                        tab.navigate(Loc::ThisPc);
                    }
                }
                if let Some(Dialog::NetUnmap(d)) = &mut self.dialog {
                    d.start(roots, force);
                }
            }
            None => {}
        }
        match erase_out {
            Some(DlgOut::Apply(crate::erase::Job::Files(paths, agreed, passes, deep))) => {
                self.dialog = None;
                // the log keeps the number only: the names are to be forgotten too
                let what = plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"));
                self.jobs.submit(crate::tr!("Стирання без відновлення: {}", what), move || crate::erase::run(&paths, &agreed, passes, deep));
                return;
            }
            Some(DlgOut::Apply(crate::erase::Job::Free(root))) => {
                self.dialog = None;
                self.jobs.submit(crate::tr!("Стирання вільного місця: {}", root.display().to_string().trim_end_matches('\\')), move || crate::erase::wipe_free(&root));
                return;
            }
            Some(DlgOut::Cancel) => close = true,
            None => {}
        }
        match split_out {
            Some(DlgOut::Apply((file, part, dest))) => {
                self.dialog = None;
                let n = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.jobs.submit(crate::tr!("Розбиття «{n}» на частини по {}", n, crate::model::fmt_size(part)), move || {
                    crate::tools::split_file(&file, part, &dest)
                });
                return;
            }
            Some(DlgOut::Cancel) => close = true,
            None => {}
        }
        if let Some(t) = pick_type {
            self.dialog = None;
            self.actions.push(Action::SelectType(t));
            return;
        }
        match batch {
            Some(Outcome::Apply { plan, close }) => {
                // the last settings — the same ones next time
                if let Some(Dialog::BatchRename(br)) = &self.dialog {
                    let mut last = br.p.clone();
                    last.name = String::new();
                    self.rename_last = Some(last);
                    self.save_config();
                }
                self.start_renaming(plan, close, false);
                return;
            }
            Some(Outcome::Undo(list)) => {
                self.start_renaming(list, false, true);
                return;
            }
            Some(Outcome::Cancel) => close = true,
            None => {}
        }
        if submit {
            let before = self.status.take();
            self.submit_dialog();
            // the dialog is still open: the reason stands in it, not only in the line below
            if self.dialog.is_some() {
                self.dialog_err = self.status.as_ref().map(|(s, _)| s.clone());
            }
            if self.status.is_none() {
                self.status = before;
            }
        } else if close {
            self.dialog = None;
            self.dialog_err = None;
            ctx.data_mut(|m| m.remove::<String>(egui::Id::unique("dialog-err")));
        }
        if cfg_dirty {
            self.save_config();
        }
    }
}

/// Fields of the window “Connect to a server”.
struct Connect<'a> {
    proto: &'a mut u8,
    host: &'a mut String,
    port: &'a mut String,
    user: &'a mut String,
    pass: &'a mut String,
    path: &'a mut String,
    save: &'a mut bool,
    book: &'a mut bool,
    first: &'a mut bool,
    /// A new connection, not a change of a saved one.
    new: bool,
}

enum ConnectOut {
    Go,
    Close,
    /// Open the page with the client IDs of the clouds.
    CloudIds,
}

/// The kind of the server as a grid of buttons, then the fields: names in one column, fields of one width in the other.
fn connect_form(ui: &mut egui::Ui, f: Connect) -> Option<ConnectOut> {
    use crate::i18n::t;
    const FIELD: f32 = 400.0;
    const GAP: f32 = 12.0;
    const PORT: f32 = 62.0;
    let mut out = None;
    let cloud = *f.proto >= 4;
    let dav = matches!(*f.proto, 2 | 3);
    // the column of names is as wide as the longest of them in this language, in both forms: nothing jumps on a switch
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = |ui: &egui::Ui, s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x.ceil();
    let names = [t("Тип:"), t("Сервер:"), t("Користувач:"), t("Пароль:"), t("Тека:"), t("Обліковий запис:")];
    // (the field of the folder has a mark with an explanation beside its name)
    let mark = |s: &str| if s == t("Тека:") { 20.0 } else { 0.0 };
    let name_w = names.iter().map(|s| width(ui, s) + mark(s)).fold(0.0, f32::max);
    let row = |ui: &mut egui::Ui, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (r, _) = ui.allocate_exact_size(vec2(name_w + GAP, 28.0), egui::Sense::hover());
            if !name.is_empty() {
                // a child of its own: `ui.put` would move the row back to the end of the name
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
                c.label(name);
                if mark(name) > 0.0 {
                    c.add_space(4.0);
                    help_mark(&mut c, t("Тека на сервері, яка відкриється одразу після підключення, напр. /home/ivan/photos. Порожнє поле — найвища тека сервера (/)."));
                }
            }
            add(ui);
        });
    };
    let edit = |s: &'_ mut String, hint: &str, w: f32, secret: bool, ui: &mut egui::Ui| {
        ui.add(TextEdit::singleline(s).hint_text(hint.to_string()).password(secret).margin(egui::Margin::symmetric(8, 5)).desired_width(w))
    };
    ui.spacing_mut().item_spacing.y = 8.0;
    // WebDAV is one button; HTTP or HTTPS — a check box below. 3 — HTTPS
    for (n, kinds) in [[(0u8, "FTP"), (1, "SFTP (SSH)"), (3, "WebDAV")], [(4, "Google Drive"), (5, "OneDrive"), (6, "Dropbox")]].iter().enumerate() {
        row(ui, if n == 0 { t("Тип:") } else { "" }, &mut |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (id, name) in kinds {
                let on = *f.proto == *id || *id == 3 && dav;
                let mut b = egui::Button::new(*name).selected(on).min_size(vec2((FIELD - 12.0) / 3.0, 28.0));
                if on {
                    b = b.stroke(egui::Stroke::new(1.0_f32, accent()));
                }
                if ui.add(b).clicked() {
                    if !on {
                        *f.proto = *id;
                    }
                    *f.first = true; // the cursor goes on standing in the first field
                }
            }
        });
    }
    ui.separator();
    let focus = |r: egui::Response, first: &mut bool| {
        if std::mem::take(first) {
            r.request_focus();
        }
    };
    if cloud {
        // cloud storage (0.37): the “server” is the name of the account, signing in is in the browser
        let kind = crate::ftp::SCHEMES[(*f.proto as usize).min(6)].0;
        let name = crate::ftp::kind_label(&format!("{kind}://x"));
        row(ui, t("Обліковий запис:"), &mut |ui| focus(edit(f.host, t("назва для себе, напр. «особистий»"), FIELD, false, ui), f.first));
        row(ui, t("Тека:"), &mut |ui| drop(edit(f.path, "/", FIELD, false, ui)));
        row(ui, "", &mut |ui| {
            ui.allocate_ui(vec2(FIELD, 0.0), |ui| ui.add(egui::Label::new(RichText::new(crate::tr!("Вхід — у браузері, на сторінці {name}; пароля «Тека» не бачить.", name)).small().color(dim())).wrap()));
        });
        if !crate::cloud::has_client(*f.proto - 3) {
            row(ui, "", &mut |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(t("Спершу вкажіть ідентифікатор клієнта.")).color(crate::theme::pal().error));
                if ui.button(t("Налаштування…")).clicked() {
                    out = Some(ConnectOut::CloudIds);
                }
            });
        }
    } else {
        let port_name = t("Порт:");
        let port_w = width(ui, port_name) + 2.0 * GAP - 4.0 + PORT;
        row(ui, t("Сервер:"), &mut |ui| {
            let hint = match *f.proto { 0 => "ftp.example.com", 1 => "server.example.com", _ => "cloud.example.com" };
            focus(edit(f.host, hint, FIELD - port_w, false, ui), f.first);
            ui.add_space(GAP);
            ui.label(port_name);
            ui.add_space(GAP - 4.0);
            edit(f.port, &crate::ftp::SCHEMES[(*f.proto as usize).min(3)].1.to_string(), PORT, false, ui);
        });
        let who = match *f.proto { 0 => "anonymous", 1 => t("ім'я"), _ => t("ім'я (порожнє — без входу)") };
        row(ui, t("Користувач:"), &mut |ui| drop(edit(f.user, who, FIELD, false, ui)));
        row(ui, t("Пароль:"), &mut |ui| drop(edit(f.pass, if f.new { "" } else { t("порожній — лишити збережений") }, FIELD, true, ui)));
        row(ui, t("Тека:"), &mut |ui| {
            const NC: f32 = 96.0;
            edit(f.path, "/", if dav { FIELD - NC - 8.0 } else { FIELD }, false, ui);
            // Nextcloud/ownCloud: the user's personal folder is /remote.php/dav/files/name (0.36)
            if dav {
                ui.add_space(8.0);
                if ui.add(egui::Button::new("Nextcloud").min_size(vec2(NC, 28.0))).on_hover_text(t("Тека «/remote.php/dav/files/ім'я» і HTTPS (для облікового запису з двофакторним входом — пароль застосунку)")).clicked() {
                    *f.proto = 3;
                    *f.path = format!("/remote.php/dav/files/{}", f.user.trim());
                }
            }
        });
    }
    // the check boxes stand under the fields and closer to one another than the fields
    row(ui, "", &mut |ui| {
        ui.vertical(|ui| {
            close_lines(ui);
            if dav {
                let mut https = *f.proto == 3;
                if ui.checkbox(&mut https, t("Захищене з'єднання (HTTPS)")).changed() {
                    *f.proto = if https { 3 } else { 2 };
                }
                if !https {
                    ui.label(RichText::new(t("Без HTTPS пароль іде мережею відкрито.")).small().color(crate::theme::pal().error));
                }
            }
            if !cloud {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.checkbox(f.save, t("Зберегти пароль у Диспетчері облікових даних Windows"));
                    help_mark(ui, t("Пароль зберігає сама Windows для вашого облікового запису, у файлах «Теки» його немає. Без позначки «Тека» спитає його знову після перезапуску."));
                });
            }
            if f.new {
                ui.checkbox(f.book, t("Додати до адресної книги"));
            }
        });
    });
    let go = if f.new { t("   Підключитися   ") } else { t("   Зберегти   ") };
    let pressed = dialog_buttons(ui, Some((go, true)), t("Скасувати"), |_| {});
    out.or(match dialog_enter(ui, pressed) {
        Some(true) => Some(ConnectOut::Go),
        Some(false) => Some(ConnectOut::Close),
        None => None,
    })
}
