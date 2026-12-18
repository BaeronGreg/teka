//! Дрібниці: значки й кнопки, `HOTKEYS` (текст довідки), шпалери, часто відвідувані теки, стиль egui, діалог формату теки,
//! формати й підписи вкладок, «пружинні» цілі (винесено з app.rs, 0.34).

use crate::settings::reorder;
use super::*;

pub fn uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// Іконка 16×16 у потоці віджетів.
pub fn icon(ui: &mut Ui, id: Option<TextureId>) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    if let Some(id) = id {
        ui.painter().image(id, r, uv(), Color32::WHITE);
    }
}

pub fn nav_btn(ui: &mut Ui, s: &str, tip: &str, enabled: bool) -> bool {
    // значок 18 px у кнопці на всю висоту рядка шляху — посередині, а не вгорі
    let (g, _) = crate::menuicons::split(s);
    let b = match g.and_then(|n| crate::menuicons::icon(ui.ctx(), n, crate::menuicons::Tone::Text)) {
        Some(t) => Button::image(egui::Image::new(egui::load::SizedTexture::new(t, vec2(18.0, 18.0)))),
        None => crate::menuicons::gbutton(ui, s),
    };
    ui.add_enabled(enabled, b.frame(false).min_size(vec2(28.0, 26.0))).on_hover_text(tip).clicked()
}

pub fn mi(ui: &mut Ui, acts: &mut Vec<Action>, label: &str, shortcut: &str, a: Action) {
    if crate::menuicons::item(ui, true, None, label, shortcut).clicked() {
        acts.push(a);
        ui.close();
    }
}

pub fn check(on: bool, s: &str) -> String {
    format!("{} {s}", if on { "☑" } else { "☐" })
}

/// Незмінні клавіші (решта — у keys::COMMANDS і перепризначається в налаштуваннях).
pub(super) const HOTKEYS: &[(&str, &str)] = &[
    ("Enter", "Відкрити"),
    ("Tab", "Перейти в іншу панель"),
    ("Ctrl+Tab", "Наступна вкладка"),
    ("Ctrl+C / Ctrl+X / Ctrl+V", "Копіювати / вирізати / вставити (сумісно з Провідником)"),
    ("Ctrl+коліщатко", "Розмір мініатюр"),
    ("Del / Shift+Del", "У кошик / назавжди"),
    ("Правий клік / Shift+F10", "Контекстне меню: пункти Windows і програм (7-Zip, «Надіслати»…) + пункти «Теки»"),
    ("Shift+правий клік", "Те саме з розширеними пунктами Windows"),
    ("Ctrl+Alt+E", "Показати «Теку» з будь-якої програми (якщо увімкнено в налаштуваннях)"),
    ("→ / ←", "Розгорнути / згорнути теку прямо в списку"),
    ("Esc", "Зняти виділення / очистити фільтр"),
    ("Літери", "Швидкий перехід за назвою"),
    ("Перетягування", "Копіювати в іншу панель або теку (Shift — перемістити)"),
];

/// Зробити файл шпалерами (фото з архіву спершу кладеться в тимчасову теку).
pub(super) fn set_wallpaper(p: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW;
    let file = match crate::archive::virtual_parts(p) {
        Some((arc, inner)) => {
            let data = crate::archive::read_bytes(&arc, &inner)?;
            let dir = std::env::temp_dir().join("teka-wallpaper");
            std::fs::create_dir_all(&dir).map_err(|e| io_err(&e))?;
            let f = dir.join(p.file_name().unwrap_or_default());
            std::fs::write(&f, data).map_err(|e| io_err(&e))?;
            f
        }
        None => p.to_path_buf(),
    };
    let w = win::wide(&file);
    // SPI_SETDESKWALLPAPER, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE
    if unsafe { SystemParametersInfoW(0x14, 0, w.as_ptr() as *mut _, 3) } == 0 {
        return Err(crate::i18n::t("Не вдалося змінити шпалери").into());
    }
    Ok(())
}

/// Часто відвідувані теки (найчастіші спершу), лише наявні. Викликається щокадру — не чекає на мережу.
pub fn frequent(n: &crate::config::NavPrefs, max: usize) -> Vec<PathBuf> {
    let mut v: Vec<(&String, &u32)> = n.visits.iter().filter(|(_, c)| **c >= 3).collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter().map(|(p, _)| PathBuf::from(p)).filter(|p| dir_available_cached(p)).take(max).collect()
}

/// `win::dir_available` з пам'яттю на 5 с: `frequent` викликається щокадру, а теки, що часто
/// відвідують, — десятки; перевіряти кожну на диску в кожному кадрі марно (0.46.13).
fn dir_available_cached(p: &Path) -> bool {
    use std::time::{Duration, Instant};
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (bool, Instant)>>> = std::sync::Mutex::new(None);
    if let Some(&(ok, at)) = CACHE.lock().unwrap().get_or_insert_with(Default::default).get(p) {
        if at.elapsed() < Duration::from_secs(5) {
            return ok;
        }
    }
    let ok = win::dir_available(p);
    CACHE.lock().unwrap().get_or_insert_with(Default::default).insert(p.to_path_buf(), (ok, Instant::now()));
    ok
}

/// Куди веде кнопка «Додому».
pub fn home_loc(n: &crate::config::NavPrefs) -> Loc {
    let dir = match n.home {
        1 => win::known_folder(&folders::PROFILE),
        2 => win::known_folder(&folders::DESKTOP),
        3 => Some(PathBuf::from(win::expand_env(n.home_path.trim()))).filter(|p| win::is_dir_quick(p).unwrap_or(true)),
        _ => None,
    };
    dir.map(Loc::Dir).unwrap_or(Loc::ThisPc)
}

pub(super) fn setup_style(ctx: &egui::Context) {
    // egui 0.37 типово закриває програму на Ctrl+Q — у «Теці» це FTP: підключитися
    ctx.options_mut(|o| o.quit_shortcuts.clear());
    use egui::{FontFamily, FontId as F, TextStyle};
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-sym", "seguisym.ttf")] {
        if let Ok(b) = std::fs::read(format!("{windir}\\Fonts\\{file}")) {
            fonts.font_data.insert(name.into(), egui::FontData::from_owned(b).into());
        }
    }
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if fonts.font_data.contains_key("segoe") {
        prop.insert(0, "segoe".into());
    }
    if fonts.font_data.contains_key("segoe-sym") {
        prop.push("segoe-sym".into());
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
    style.text_styles = [
        (TextStyle::Heading, F::new(20.0, FontFamily::Proportional)),
        (TextStyle::Body, F::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, F::new(14.0, FontFamily::Proportional)),
        (TextStyle::Small, F::new(12.0, FontFamily::Proportional)),
        (TextStyle::Monospace, F::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = vec2(6.0, 3.0);
    style.spacing.button_padding = vec2(6.0, 2.0);
    });
}

/// Діалог «Формат теки»: вигляд, стовпці з порядком і ширинами, сортування, групування.
/// Some(true) — застосувати, Some(false) — скасувати.
pub(super) fn format_ui(ui: &mut egui::Ui, f: &mut FolderFormat) -> Option<bool> {
    let mut out = None;
    egui::Grid::new("fmt-dlg").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label(crate::i18n::t("Вигляд:"));
        ui.horizontal(|ui| {
            for (v, n) in [(ViewMode::Details, crate::i18n::t("Деталі")), (ViewMode::Thumbs, crate::i18n::t("Мініатюри")), (ViewMode::List, crate::i18n::t("Список")), (ViewMode::Tiles, crate::i18n::t("Плитки"))] {
                ui.radio_value(&mut f.view, v, n);
            }
        });
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut f.thumb_col, crate::i18n::t("Стовпець мініатюр у «Деталях»"));
        ui.end_row();
        ui.label(crate::i18n::t("Сортувати за:"));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("fmt-sort").selected_text(f.sort.title()).width(180.0).show_ui(ui, |ui| {
                for k in crate::columns::all_keys() {
                    ui.selectable_value(&mut f.sort, k, k.title());
                }
            });
            let mut rev = !f.asc;
            if ui.checkbox(&mut rev, crate::i18n::t("зворотний порядок")).changed() {
                f.asc = !rev;
            }
        });
        ui.end_row();
        ui.label(crate::i18n::t("Групувати за:"));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("fmt-group").selected_text(f.group.title()).width(180.0).show_ui(ui, |ui| {
                for (g, n) in GroupKey::ALL {
                    ui.selectable_value(&mut f.group, g, n);
                }
                ui.separator();
                for k in crate::columns::all_keys() {
                    ui.selectable_value(&mut f.group, GroupKey::Col(k), crate::tr!("за стовпцем «{}»", k.title()));
                }
            });
            if f.group != GroupKey::None {
                egui::ComboBox::from_id_salt("fmt-gord").selected_text(crate::i18n::t(GroupKey::ORDERS[(f.group_order as usize).min(2)])).show_ui(ui, |ui| {
                    for (i, n) in GroupKey::ORDERS.iter().enumerate() {
                        ui.selectable_value(&mut f.group_order, i as u8, crate::i18n::t(n));
                    }
                });
            }
        });
        ui.end_row();
    });
    ui.separator();
    ui.label(RichText::new(crate::i18n::t("Стовпці (у порядку показу)")).strong());
    let mut remove: Option<usize> = None;
    let mv = egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        egui::Grid::new("fmt-cols").num_columns(5).min_col_width(0.0).spacing([8.0, 3.0]).show(ui, |ui| {
            let n = f.cols.len();
            for i in 0..n {
                let k = f.cols[i];
                if k == SortKey::Name {
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(k.title());
                    });
                    ui.label(RichText::new(crate::i18n::t("решта ширини")).small().color(dim()));
                    ui.label("");
                } else {
                    let key = format!("{k:?}");
                    reorder::grip(ui, "cols", i, &key);
                    let r = reorder::row(ui, "fmt", "cols", &key, RichText::new(k.title()), false);
                    reorder::target(ui, "fmt", "cols", i, r.rect.y_range());
                    let mut w = f.width_of(k);
                    if ui.add(egui::DragValue::new(&mut w).range(36.0..=1200.0).suffix(" pt")).changed() {
                        f.set_width(k, w);
                    }
                    if ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати стовпець")).clicked() {
                        remove = Some(i);
                    }
                }
                ui.end_row();
            }
        });
        let keys: Vec<String> = f.cols.iter().map(|k| format!("{k:?}")).collect();
        reorder::moved(ui, "fmt", "cols", &keys, 1)
    })
    .inner;
    if let Some(m) = mv {
        reorder::shift(&mut f.cols, m);
    } else if let Some(i) = remove {
        f.cols.remove(i);
    }
    ui.horizontal(|ui| {
        reorder::buttons(ui, "fmt", "cols", false);
        ui.separator();
        ui.menu_button(crate::i18n::t("+ Додати стовпець ▾"), |ui| {
            for (ci, cat) in crate::columns::CATS.iter().enumerate() {
                ui.menu_button(crate::i18n::t(cat), |ui| {
                    for k in crate::columns::cat_keys(ci) {
                        if ui.add_enabled(!f.cols.contains(&k), egui::Button::new(k.title())).clicked() {
                            f.cols.push(k);
                            ui.close();
                        }
                    }
                });
            }
        });
        if ui.button(crate::i18n::t("Типові ширини")).clicked() {
            f.widths.clear();
        }
    });
    ui.label(RichText::new(crate::i18n::t("Ширину можна змінювати й мишею — за межу стовпця в заголовку. Щоб формат діяв для теки завжди — «Тека ▾ → Зберегти формат для цієї теки».")).small().color(dim()));
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("   OK   ").clicked() {
            out = Some(true);
        }
        if ui.button(crate::i18n::t("Скасувати")).clicked() {
            out = Some(false);
        }
    });
    out
}

/// Власні формати вкладок панелі для збереження (`Tab::sticky` — формат, що йде з вкладкою з теки в теку).
pub(super) fn tab_fmts(p: &Pane) -> Vec<FolderFormat> {
    p.tabs.iter().map(|t| t.sticky.clone()).collect()
}

/// Підписи, кольори й закріплення вкладок панелі для збереження.
pub(super) fn tab_meta(p: &Pane) -> Vec<crate::config::TabMeta> {
    p.tabs.iter().map(|t| t.meta()).collect()
}

/// «Пружинна» ціль перетягування: true один раз, коли курсор з файлами протримався над тією самою
/// ціллю (`key`) ~0,8 с. Викликати щокадру, поки курсор над ціллю.
pub fn spring_hover(ctx: &egui::Context, key: u64) -> bool {
    let id = egui::Id::NULL.with("spring-hover");
    let now = ctx.input(|i| i.time);
    let (k0, start, last, fired) = ctx.data(|d| d.get_temp::<(u64, f64, f64, bool)>(id)).unwrap_or((0, 0.0, 0.0, false));
    let (start, fired) = if k0 != key || now - last > 0.5 { (now, false) } else { (start, fired) };
    let fire = !fired && now - start >= 0.8;
    ctx.data_mut(|d| d.insert_temp(id, (key, start, now, fired || fire)));
    if fire {
        // результат (перемикання вкладки тощо) має з'явитися одразу, без руху миші
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    fire
}

/// Ключ для `spring_hover`.
pub fn spring_key(x: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}
