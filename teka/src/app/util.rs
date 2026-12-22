//! Small things: icons and buttons, `HOTKEYS` (the help text), wallpaper, frequently visited folders, the egui
//! style, the folder format dialog, formats and labels of tabs, spring targets (moved out of app.rs, 0.34).

use crate::settings::reorder;
use super::*;

pub fn uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// A 16×16 icon in the widget flow.
pub fn icon(ui: &mut Ui, id: Option<TextureId>) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    if let Some(id) = id {
        ui.painter().image(id, r, uv(), Color32::WHITE);
    }
}

pub fn nav_btn(ui: &mut Ui, s: &str, tip: &str, enabled: bool) -> bool {
    // an 18 px icon in a button of the full height of the path bar — in the middle, not at the top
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

/// The program and its arguments for a console in a folder. The folder is named in the arguments: Windows starts programs
/// with administrator rights in System32 whatever folder they are given. `cd` refuses “\\server\share”, `pushd` takes it
/// (and gives it a letter while the console is open).
pub fn shell_command(ps: bool, dir: &Path) -> (&'static str, String) {
    let d = dir.to_string_lossy();
    if ps {
        ("powershell.exe", format!("-NoExit -Command Set-Location -LiteralPath '{}'", d.replace('\'', "''")))
    } else {
        ("cmd.exe", format!("/K {} \"{d}\"", if d.starts_with(r"\\") { "pushd" } else { "cd /d" }))
    }
}

#[test]
fn consoles_open_in_the_folder() {
    assert_eq!(shell_command(false, Path::new(r"C:\a b")), ("cmd.exe", r#"/K cd /d "C:\a b""#.into()));
    assert_eq!(shell_command(false, Path::new(r"\\srv\x")).1, r#"/K pushd "\\srv\x""#);
    assert!(shell_command(true, Path::new(r"C:\it's")).1.ends_with(r"'C:\it''s'"));
    assert_eq!(win::net_address(Path::new(r"C:\x")), Path::new(r"C:\x"));
}

/// The look all dialogs share: buttons, fields and check boxes have an outline, otherwise they are lost on the background.
pub fn dialog_style(ui: &mut Ui) {
    let pl = crate::theme::pal();
    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, pl.line.lerp_to_gamma(pl.text, 0.18));
}

/// Whether Esc was pressed for a window: an open list or menu takes it first.
pub fn esc_closes(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape)) && !egui::Popup::is_any_open(ctx)
}

/// Enter presses the main button of a dialog; for those where that can do no harm.
pub fn dialog_enter(ui: &Ui, out: Option<bool>) -> Option<bool> {
    out.or_else(|| (ui.input(|i| i.key_pressed(Key::Enter)) && !egui::Popup::is_any_open(ui.ctx())).then_some(true))
}

/// The main button of a window, in the accent colour.
pub fn main_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.trim().to_string()).color(crate::theme::on_accent()).strong()).fill(crate::theme::pal().accent)
}

/// Tab and the mouse stay in this window while it is open. Without it Tab went on to the menu and the panes behind.
pub fn dialog_modal(ui: &Ui) {
    let layer = ui.layer_id();
    ui.memory_mut(|m| m.set_modal_layer(layer));
}

/// The bottom row of a dialog: the main button (its text and whether it can be pressed) in the accent colour, “Cancel” or
/// “Close” at the right edge, `extra` at the left. `Some(true)` — the main one, `Some(false)` — cancel.
pub fn dialog_buttons(ui: &mut Ui, ok: Option<(&str, bool)>, cancel: &str, extra: impl FnOnce(&mut Ui)) -> Option<bool> {
    dialog_row(ui, ok, false, cancel, extra)
}

/// `dialog_buttons` with a red main button for what cannot be taken back.
pub fn dialog_row(ui: &mut Ui, ok: Option<(&str, bool)>, danger: bool, cancel: &str, extra: impl FnOnce(&mut Ui)) -> Option<bool> {
    let mut out = None;
    if let Some(e) = ui.data(|d| d.get_temp::<String>(egui::Id::unique("dialog-err"))) {
        ui.add(egui::Label::new(RichText::new(e).color(crate::theme::pal().error)).wrap());
    }
    ui.add_space(8.0);
    // fixed height: otherwise the layout takes the whole available height of the window
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        dialog_style(ui);
        const PAD: f32 = 14.0;
        ui.spacing_mut().button_padding = vec2(PAD, 5.0);
        extra(ui);
        // from left to right and not from the right edge: Tab goes in the order of adding, the main button first
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = |s: &str| ui.painter().layout_no_wrap(s.trim().to_string(), font.clone(), Color32::WHITE).size().x + 2.0 * PAD;
        let need = width(cancel) + ok.map_or(0.0, |(t, _)| width(t) + ui.spacing().item_spacing.x);
        ui.add_space((ui.available_width() - need).max(0.0));
        if let Some((text, on)) = ok {
            let b = if danger { egui::Button::new(RichText::new(text.trim()).color(Color32::WHITE).strong()).fill(crate::theme::pal().error) } else { main_button(text) };
            if ui.add_enabled(on, b).clicked() {
                out = Some(true);
            }
        }
        if ui.button(cancel).clicked() {
            out = Some(false);
        }
    });
    out
}

/// Focus a field and select its text, so that typing replaces it.
pub fn select_all(ui: &Ui, r: &egui::Response, text: &str) {
    r.request_focus();
    let mut t = egui::text_edit::TextEditState::load(ui.ctx(), r.id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    t.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
    t.store(ui.ctx(), r.id);
}

/// Fixed keys (the rest are in keys::COMMANDS and can be reassigned in the settings).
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

/// Set a file as the wallpaper (a photo from an archive is first put into a temporary folder).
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

/// Frequently visited folders (the most frequent first), only existing ones. Called every frame — does not wait for
/// the network.
pub fn frequent(n: &crate::config::NavPrefs, max: usize) -> Vec<PathBuf> {
    let mut v: Vec<(&String, &u32)> = n.visits.iter().filter(|(_, c)| **c >= 3).collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter().map(|(p, _)| PathBuf::from(p)).filter(|p| dir_available_cached(p)).take(max).collect()
}

/// `win::dir_available` remembered for 5 s: `frequent` is called every frame, and there are dozens of frequently
/// visited folders; checking each of them on disk in every frame is a waste (0.46.13).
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

/// Where the “Home” button leads.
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
    // by default egui 0.37 closes the program on Ctrl+Q — in Teka this is FTP: connect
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

/// The “Folder format” dialog: view, columns with their order and widths, sorting, grouping. Some(true) — apply,
/// Some(false) — cancel.
pub(super) fn format_ui(ui: &mut egui::Ui, f: &mut FolderFormat) -> Option<bool> {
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
                    ui.selectable_value(&mut f.group, g, crate::i18n::t(n));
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
    let row = dialog_buttons(ui, Some(("OK", true)), crate::i18n::t("Скасувати"), |_| {});
    dialog_enter(ui, row)
}

/// The tab formats of a pane for saving (`Tab::sticky` — a format that goes with the tab from folder to folder).
pub(super) fn tab_fmts(p: &Pane) -> Vec<FolderFormat> {
    p.tabs.iter().map(|t| t.sticky.clone()).collect()
}

/// Labels, colours and locks of a pane's tabs for saving.
pub(super) fn tab_meta(p: &Pane) -> Vec<crate::config::TabMeta> {
    p.tabs.iter().map(|t| t.meta()).collect()
}

/// A spring target of a drag: true once, when the pointer with files has stayed over the same target (`key`) for
/// ~0.8 s. Call every frame while the pointer is over the target.
pub fn spring_hover(ctx: &egui::Context, key: u64) -> bool {
    let id = egui::Id::NULL.with("spring-hover");
    let now = ctx.input(|i| i.time);
    let (k0, start, last, fired) = ctx.data(|d| d.get_temp::<(u64, f64, f64, bool)>(id)).unwrap_or((0, 0.0, 0.0, false));
    let (start, fired) = if k0 != key || now - last > 0.5 { (now, false) } else { (start, fired) };
    let fire = !fired && now - start >= 0.8;
    ctx.data_mut(|d| d.insert_temp(id, (key, start, now, fired || fire)));
    if fire {
        // the result (switching a tab and so on) must appear at once, without a mouse move
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    fire
}

/// The key for `spring_hover`.
pub fn spring_key(x: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod shortcut_tests {
    /// The names of shortcuts are translated where they are shown, so no test of the code sees that one is missing (#15).
    /// The other languages have the same lines as English (`languages_match_english`).
    #[test]
    fn shortcuts_are_translated() {
        let en = crate::i18n::built_in("en").replace("\r\n", "\n");
        let names = crate::keys::COMMANDS.iter().map(|c| c.1).chain(super::HOTKEYS.iter().flat_map(|h| [h.0, h.1]));
        for n in names.filter(|n| n.chars().any(|c| ('\u{400}'..='\u{4FF}').contains(&c))) {
            assert!(en.contains(&format!("uk: {n}\n")), "no translation: {n}");
        }
    }
}
