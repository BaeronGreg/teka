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

pub fn nav_btn(ui: &mut Ui, s: &'static str, tip: &str, enabled: bool) -> bool {
    // an 18 px icon in a button of the full height of the path bar — in the middle, not at the top
    let (g, _) = crate::menuicons::split(s);
    let b = match g.and_then(|n| crate::menuicons::icon(ui.ctx(), n, crate::menuicons::Tone::Text)) {
        Some(t) => Button::image(egui::Image::new(egui::load::SizedTexture::new(t, vec2(18.0, 18.0)))),
        None => crate::menuicons::gbutton(ui, raw(s)),
    };
    ui.add_enabled(enabled, b.frame(false).min_size(vec2(28.0, 26.0))).on_hover_text(tip).clicked()
}

pub fn mi(ui: &mut Ui, acts: &mut Vec<Action>, label: impl Into<crate::menuicons::Caption>, shortcut: &str, a: Action) {
    if crate::menuicons::item(ui, true, None, label, shortcut).clicked() {
        acts.push(a);
        ui.close();
    }
}

pub use crate::menuicons::{check, raw, Caption};

/// The program and its arguments for a console in a folder. The folder is named in the arguments: Windows starts programs
/// with administrator rights in System32 whatever folder they are given. `cd` refuses “\\server\share”, `pushd` takes it
/// (and gives it a letter while the console is open). For PowerShell the command is given in Base64: a name of a folder may hold
/// anything that ends a quotation there, also “’”.
pub fn shell_command(ps: bool, dir: &Path) -> (&'static str, String) {
    let d = dir.to_string_lossy();
    if ps {
        let quoted: String = d.chars().flat_map(|c| std::iter::repeat_n(c, if "'‘’‚‛".contains(c) { 2 } else { 1 })).collect();
        let utf16: Vec<u8> = format!("Set-Location -LiteralPath '{quoted}'").encode_utf16().flat_map(u16::to_le_bytes).collect();
        (r"WindowsPowerShell\v1.0\powershell.exe", format!("-NoExit -EncodedCommand {}", crate::webdav::base64(&utf16)))
    } else {
        ("cmd.exe", format!("/K {} \"{d}\"", if d.starts_with(r"\\") { "pushd" } else { "cd /d" }))
    }
}

#[test]
fn consoles_open_in_the_folder() {
    assert_eq!(shell_command(false, Path::new(r"C:\a b")), ("cmd.exe", r#"/K cd /d "C:\a b""#.into()));
    assert_eq!(shell_command(false, Path::new(r"\\srv\x")).1, r#"/K pushd "\\srv\x""#);
    let ps = |d: &str| shell_command(true, Path::new(d)).1;
    let coded = |s: &str| crate::webdav::base64(&s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    assert!(ps(r"C:\it's").ends_with(&coded(r"Set-Location -LiteralPath 'C:\it''s'")));
    assert!(ps("C:\\x’; calc; ’").ends_with(&coded("Set-Location -LiteralPath 'C:\\x’’; calc; ’’'")));
    assert_eq!(win::net_address(Path::new(r"C:\x")), Path::new(r"C:\x"));
}

/// Labels are kept by the path in small letters: those of renamed files get the new one. Says whether anything has changed.
pub fn move_keys(map: &mut std::collections::HashMap<String, u8>, done: &[(PathBuf, PathBuf)]) -> bool {
    if map.is_empty() {
        return false;
    }
    let low = |p: &Path| PathBuf::from(crate::tools::label_key(p));
    let done: Vec<(PathBuf, PathBuf)> = done.iter().map(|(n, o)| (low(n), low(o))).collect();
    let moves = crate::rename::Moves::new(&done);
    // all taken out first: files may have changed places
    let new: Vec<(String, PathBuf)> = map.keys().filter_map(|k| Some((k.clone(), moves.now(Path::new(k))?))).collect();
    let moved: Vec<(String, u8)> = new.iter().filter_map(|(k, n)| Some((crate::tools::label_key(n), map.remove(k)?))).collect();
    let any = !moved.is_empty();
    map.extend(moved);
    any
}

/// Those of the names that a folder has already. Many names are looked for in its list, not one by one: on a server every question is a
/// journey there and back. `None` — the drive does not say.
pub fn there_already(names: &[PathBuf], dir: &Path) -> Option<Vec<PathBuf>> {
    if names.len() > 50 && names.iter().all(|n| n.components().count() == 1) {
        if let Ok(kids) = crate::model::kids(dir) {
            let have: std::collections::HashSet<String> = kids.iter().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
            return Some(names.iter().filter(|n| have.contains(&n.to_string_lossy().to_lowercase())).cloned().collect());
        }
    }
    let mut there = Vec::new();
    for n in names {
        if win::kind_of(&dir.join(n))? != win::Kind::Nothing {
            there.push(n.clone());
        }
    }
    Some(there)
}

/// The look all dialogs share: buttons, fields and check boxes have an outline, otherwise they are lost on the background.
pub fn dialog_style(ui: &mut Ui) {
    let pl = crate::theme::pal();
    // the distances of Windows 11 (see `settings/look.rs`); the edge of the window — `setup_style`
    let sp = ui.spacing_mut();
    sp.item_spacing = vec2(8.0, 8.0);
    sp.button_padding = vec2(12.0, 4.0);
    sp.interact_size.y = 28.0;
    sp.icon_spacing = 8.0;
    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, pl.line.lerp_to_gamma(pl.text, 0.18));
}

/// The width left for a field with these buttons after it: the row then ends where the others do, in any language.
pub fn width_before(ui: &Ui, buttons: &[&str]) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let sp = ui.spacing();
    let taken: f32 = buttons.iter().map(|s| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x.ceil() + 2.0 * sp.button_padding.x + sp.item_spacing.x).sum();
    (ui.available_width() - taken).max(120.0)
}

/// The content of a window that needs `need` points of width: when the window of Teka is narrower (half of the screen at a
/// scale of 150 %), it moves sideways, or its buttons would be out of reach.
pub fn wide<R>(ui: &mut Ui, need: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let room = ui.ctx().content_rect().width() - 44.0;
    if need <= room {
        return add(ui);
    }
    egui::ScrollArea::horizontal()
        .id_salt("wide")
        .max_width(room)
        .min_scrolled_width(room)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(need);
            add(ui)
        })
        .inner
}

/// The content of a dialog that may be higher than the window of Teka (a laptop at 125–150 %): it scrolls then, or the title
/// with the cross and the buttons were beyond the edges.
pub fn tall<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let room = (ui.ctx().content_rect().height() - 96.0).max(160.0);
    egui::ScrollArea::vertical().id_salt("tall").max_height(room).min_scrolled_height(room).auto_shrink([false, true]).show(ui, |ui| ui.vertical(add).inner).inner
}

/// Lines that belong together (check boxes under one another, rows of a list): 24 from one to the next.
pub fn close_lines(ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.spacing_mut().interact_size.y = 20.0;
}

/// Remembers whether a list or a menu is open when the frame of an OS window begins; every such window calls it first. A list
/// closes itself on Esc while it is drawn, so asked afterwards egui says “nothing is open”, and one Esc closed the dialog too
/// (until 0.54).
pub fn note_popups(ctx: &egui::Context) {
    let open = egui::Popup::is_any_open(ctx);
    let id = popups_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, open));
}

fn popups_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("popups-at-start", ctx.viewport_id()))
}

/// A list or a menu is open now or was at the beginning of this frame: Esc and Enter are for it.
pub fn popup_has_keys(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || ctx.data(|d| d.get_temp(popups_id(ctx))).unwrap_or(false)
}

/// Whether Esc was pressed for a window: an open list or menu takes it first.
pub fn esc_closes(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape)) && !popup_has_keys(ctx)
}

/// Enter presses the main button of a dialog; for those where that can do no harm.
pub fn dialog_enter(ui: &Ui, out: Option<bool>) -> Option<bool> {
    out.or_else(|| (ui.input(|i| i.key_pressed(Key::Enter)) && !popup_has_keys(ui.ctx())).then_some(true))
}

/// “photo.jpg” or “3 items”.
pub fn what_of(paths: &[PathBuf]) -> String {
    match paths {
        [one] => crate::tr!("«{}»", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| one.display().to_string())),
        _ => plural(paths.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів")),
    }
}

/// The names of the first `n` with `sep` between them, and how many more there are.
pub fn some_names(paths: &[PathBuf], n: usize, sep: &str) -> String {
    let names: Vec<String> = paths.iter().take(n).map(|p| p.file_name().map_or_else(|| p.display().to_string(), |x| x.to_string_lossy().into_owned())).collect();
    let more = if paths.len() > names.len() { format!("{}… +{}", if sep == "\n" { sep } else { " " }, paths.len() - names.len()) } else { String::new() };
    format!("{}{more}", names.join(sep))
}

/// One name in quotes, or the names of the first six: for a question about files the user has not chosen one by one.
pub fn named(paths: &[PathBuf]) -> String {
    if paths.len() == 1 { what_of(paths) } else { some_names(paths, 6, ", ") }
}

/// A link is among them: its target stays.
pub fn link_note(paths: &[PathBuf]) -> String {
    if paths.iter().take(1000).any(|p| {
        let q = p.clone();
        win::quick_in(p, win::ANSWER_WAIT, move || std::fs::symlink_metadata(q).is_ok_and(|m| m.file_type().is_symlink())) == Some(true)
    }) {
        format!("\n{}", crate::i18n::t("Посилання зникне, а те, на що воно вказує, лишиться."))
    } else {
        String::new()
    }
}

/// The words of the question before the Recycle Bin, and whether something would be gone for good (no bin there, or it does not
/// take the file).
pub fn recycle_question(paths: &[PathBuf]) -> (String, bool) {
    let away = win::lost_of(paths);
    let bin: Vec<PathBuf> = if away.is_empty() { Vec::new() } else { let a: std::collections::HashSet<&PathBuf> = away.iter().collect(); paths.iter().filter(|p| !a.contains(p)).cloned().collect() };
    if away.is_empty() {
        return (crate::tr!("Перемістити в Кошик {what}?", what_of(paths)) + link_note(paths).as_str(), false);
    }
    let gone = crate::tr!("Кошик не прийме {}: видалити назавжди?\nЦе не можна відмінити.", named(&away));
    (if bin.is_empty() { gone } else { format!("{gone}\n{}", crate::tr!("У Кошик піде ще {}", what_of(&bin))) } + link_note(paths).as_str(), true)
}

/// The question before the Recycle Bin for windows that delete by themselves (the viewer, the duplicates); the rest —
/// `App::delete_paths`. Some(true) — yes.
pub fn ask_recycle(ctx: &egui::Context, id: &str, paths: &[PathBuf], note: &str) -> Option<bool> {
    let mut answer = None;
    // kept while the window is open: it looks at the drive
    let key = egui::Id::unique(id).with(paths.len()).with(paths.first());
    let (question, danger): (String, bool) = ctx.data(|d| d.get_temp(key)).unwrap_or_else(|| {
        let q = recycle_question(paths);
        ctx.data_mut(|d| d.insert_temp(key, q.clone()));
        q
    });
    egui::Window::new(crate::i18n::t("Кошик")).id(egui::Id::unique(id)).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        dialog_style(ui);
        dialog_modal(ui);
        ui.set_width(380.0);
        ui.add(egui::Label::new(question.as_str()).wrap());
        if !note.is_empty() {
            ui.add(egui::Label::new(RichText::new(note).strong()).wrap());
        }
        answer = dialog_row(ui, Some((if danger { crate::i18n::t("Видалити назавжди") } else { crate::i18n::t("Видалити") }, true)), danger, crate::i18n::t("Скасувати"), |_| {});
        // not for good by Enter, see `confirm_dialog`
        if !danger {
            answer = dialog_enter(ui, answer);
        }
    });
    if answer.is_none() && esc_closes(ctx) {
        answer = Some(false);
    }
    if answer.is_some() {
        ctx.data_mut(|d| d.remove::<(String, bool)>(key));
        ctx.request_repaint();
    }
    answer
}

/// The main button of a window, in the accent colour.
pub fn main_button(text: &str) -> egui::Button<'static> {
    let (fill, color) = crate::theme::main_colors();
    egui::Button::new(RichText::new(text.trim().to_string()).color(color).strong()).fill(fill)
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
        const PAD: f32 = 16.0;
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
pub(super) const HOTKEYS: &[(TextKey, TextKey)] = &[
    (k!("Перетягування"), k!("Перемістити файли, на інший диск — копіювати; Ctrl — завжди копіювати, Shift — завжди перемістити")),
    (k!("Enter"), k!("Відкрити")),
    (k!("Tab"), k!("Перейти в іншу панель")),
    (k!("Ctrl+Tab"), k!("Наступна вкладка")),
    (k!("Ctrl+C / Ctrl+X / Ctrl+V"), k!("Копіювати / вирізати / вставити (сумісно з Провідником)")),
    (k!("Ctrl+коліщатко"), k!("Розмір мініатюр")),
    (k!("Del / Shift+Del"), k!("У кошик / назавжди")),
    (k!("Правий клік / Shift+F10"), k!("Контекстне меню: пункти Windows і програм (7-Zip, «Надіслати»…) + пункти «Теки»")),
    (k!("Shift+правий клік"), k!("Те саме з розширеними пунктами Windows")),
    (k!("Ctrl+Alt+E"), k!("Показати «Теку» з будь-якої програми (якщо увімкнено в налаштуваннях)")),
    (k!("→ / ←"), k!("Розгорнути / згорнути теку прямо в списку")),
    (k!("Esc"), k!("Зняти виділення / очистити фільтр")),
    (k!("Літери"), k!("Швидкий перехід за назвою")),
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
    if let Some(&(ok, at)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).get(p) {
        if at.elapsed() < Duration::from_secs(5) {
            return ok;
        }
    }
    let ok = win::dir_available(p);
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(p.to_path_buf(), (ok, Instant::now()));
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
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-bold", "seguisb.ttf"), ("segoe-sym", "seguisym.ttf")] {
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
    // semibold for headings and bold text in documents; without the file it looks like the usual one
    let mut bold = fonts.families[&FontFamily::Proportional].clone();
    if fonts.font_data.contains_key("segoe-bold") {
        bold.insert(0, "segoe-bold".into());
    }
    fonts.families.insert(FontFamily::Name(crate::docview::BOLD.into()), bold);
    crate::docview::HAS_BOLD.store(true, std::sync::atomic::Ordering::Relaxed);
    ctx.set_fonts(fonts);
    crate::cjk::ask_for_missing(ctx);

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
    // from the edge of a dialog to its content
    style.spacing.window_margin = egui::Margin::same(16);
    });
}

/// The “Folder format” dialog: view, columns with their order and widths, sorting, grouping. Some(true) — apply,
/// Some(false) — cancel.
pub(super) fn format_ui(ui: &mut egui::Ui, f: &mut FolderFormat) -> Option<bool> {
    egui::Grid::new("fmt-dlg").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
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
                    ui.selectable_value(&mut f.group, g, n.t());
                }
                ui.separator();
                for k in crate::columns::all_keys() {
                    ui.selectable_value(&mut f.group, GroupKey::Col(k), crate::tr!("за стовпцем «{}»", k.title()));
                }
            });
            if f.group != GroupKey::None {
                egui::ComboBox::from_id_salt("fmt-gord").selected_text(GroupKey::ORDERS[(f.group_order as usize).min(2)].t()).show_ui(ui, |ui| {
                    for (i, n) in GroupKey::ORDERS.iter().enumerate() {
                        ui.selectable_value(&mut f.group_order, i as u8, n.t());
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
                ui.menu_button(cat.t(), |ui| {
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
        for n in names.map(|n| n.id()).filter(|n| n.chars().any(|c| ('\u{400}'..='\u{4FF}').contains(&c))) {
            assert!(en.contains(&format!("uk: {n}\n")), "no translation: {n}");
        }
    }
}

/// A small “?” beside a name: what the field is for is said while the pointer stands on it.
pub fn help_mark(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r));
    let color = if r.hovered() || open || r.has_focus() { crate::theme::pal().accent } else { crate::theme::pal().dim };
    if let Some(id) = crate::menuicons::icon_color(ui.ctx(), "circle-help", color) {
        ui.painter().image(id, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let show = |ui: &mut egui::Ui| {
        ui.set_max_width(440.0);
        ui.add(egui::Label::new(text).wrap());
    };
    // a click keeps the explanation open, also while something is being typed: until the next click on the mark or Esc
    // (at the side: below it would cover the very field it speaks of)
    egui::Popup::from_toggle_button_response(&r).align(egui::RectAlign::RIGHT_END).gap(8.0).close_behavior(egui::PopupCloseBehavior::IgnoreClicks).show(show);
    if open {
        return r;
    }
    for mut tip in [egui::Tooltip::for_enabled(&r), egui::Tooltip::for_disabled(&r)] {
        tip.popup = tip.popup.align(egui::RectAlign::RIGHT_END).gap(8.0);
        tip.show(show);
    }
    r
}

/// A label in a place of a fixed size, at its left edge (`add_sized` puts it into the middle).
pub fn label_in(ui: &mut egui::Ui, size: [f32; 2], label: egui::Label) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(size.into(), egui::Sense::hover());
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center))).add(label)
}

/// The same mark right after something that is already drawn, without taking room: for lines with nothing behind them.
pub fn help_after(ui: &mut egui::Ui, r: &egui::Response, text: &str) {
    let x = (r.rect.right() + 6.0).min(ui.max_rect().right() - 16.0);
    let rect = egui::Rect::from_min_size(egui::pos2(x, r.rect.center().y - 8.0), egui::Vec2::splat(16.0));
    help_mark(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect)), text);
}

/// A check box with the mark right behind its words, also where they take two lines or the column is wide.
pub fn check_help(ui: &mut egui::Ui, on: &mut bool, name: &str, text: &str) {
    let room = egui::vec2(ui.available_width() - 22.0, 0.0);
    let r = ui.allocate_ui_with_layout(room, egui::Layout::top_down(egui::Align::LEFT), |ui| ui.checkbox(on, name)).inner;
    help_after(ui, &r, text);
}
