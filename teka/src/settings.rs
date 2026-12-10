//! Вікно «Налаштування»: тема й акцент, кнопки панелі інструментів, власні кнопки-команди,
//! гарячі клавіші, системні параметри (гаряча клавіша, заміна Провідника, адміністратор).

use eframe::egui::{self, Color32, RichText, TextEdit};

use crate::system::CustomCmd;
use crate::theme::{Theme, ThemeKind, ACCENTS};

mod basic;
mod extra;

/// Вбудовані кнопки панелі інструментів: (id, підпис).
pub const TOOLBAR: &[(&str, &str)] = &[
    ("copy", "Копіювати ▾"),
    ("move", "Перемістити ▾"),
    ("rename", "Перейменувати"),
    ("newdir", "Нова тека"),
    ("delete", "Видалити ▾"),
    ("admin", "Адмін"),
    ("zip", "Архів ▾"),
    ("props", "Властивості"),
    ("slideshow", "Слайд-шоу"),
    ("search", "Пошук"),
    ("ftp", "FTP"),
    ("terminal", "Термінал"),
];

/// Кнопки панелі інструментів у заданому порядку: збережений порядок (лише чинні id),
/// далі нові вбудовані й власні кнопки. Власна кнопка — «c:підпис».
pub fn toolbar_items(order: &[String], custom: &[CustomCmd]) -> Vec<String> {
    let all: Vec<String> = TOOLBAR.iter().map(|(id, _)| id.to_string()).chain(custom.iter().filter(|c| !c.hide_bar).map(|c| format!("c:{}", c.label))).collect();
    let mut out: Vec<String> = order.iter().filter(|o| all.contains(o)).cloned().collect();
    out.dedup();
    for a in all {
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub theme: Theme,
    pub toolbar_hidden: Vec<String>,
    pub toolbar_order: Vec<String>,
    pub custom: Vec<CustomCmd>,
    pub hotkey: bool,
    /// Перепризначені клавіші (id → поєднання); відсутній id — типове.
    pub keys: std::collections::BTreeMap<String, String>,
    pub image_viewer: bool,
    pub toolbar_size: u8,
    pub nav: crate::config::NavPrefs,
    /// Автоматично обчислювати розміри тек.
    pub folder_sizes: bool,
}

impl Settings {
    /// Заводські значення. Власні кнопки й лічильники відвідувань — це дані, а не налаштування: лишаються.
    pub fn defaults(keep: &Settings) -> Settings {
        let c = crate::config::Config::default();
        let mut nav = c.nav;
        nav.visits = keep.nav.visits.clone();
        Settings {
            theme: c.theme,
            toolbar_hidden: c.toolbar_hidden,
            toolbar_order: c.toolbar_order,
            custom: keep.custom.clone(),
            hotkey: c.hotkey,
            keys: c.keys,
            image_viewer: c.image_viewer,
            toolbar_size: c.toolbar_size,
            nav,
            folder_sizes: c.folder_sizes,
        }
    }
}

/// Тека резервних копій налаштувань (у теці даних). Назва стала, однакова для всіх мов
/// (до 0.43 вона перекладалася — після зміни мови копії «губилися»); стару теку перейменовує.
pub fn backup_dir() -> std::path::PathBuf {
    let own = BACKUP_OWN.lock().map(|s| s.clone()).unwrap_or_default();
    if !own.trim().is_empty() {
        return std::path::PathBuf::from(own.trim());
    }
    default_backup_dir()
}

/// Власна тека копій (`NavPrefs::backup_dir`), задає `set_backup_dir`.
static BACKUP_OWN: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_backup_dir(d: &str) {
    if let Ok(mut s) = BACKUP_OWN.lock() {
        *s = d.to_string();
    }
}

/// Типова тека копій — «Backups» поруч з налаштуваннями.
pub fn default_backup_dir() -> std::path::PathBuf {
    let dir = crate::config::path().with_file_name(BACKUP_DIR);
    if !dir.exists() {
        for old in ["Резервні копії налаштувань", crate::i18n::t("Резервні копії налаштувань")] {
            let o = dir.with_file_name(old);
            if o.is_dir() && std::fs::rename(&o, &dir).is_ok() {
                break;
            }
        }
    }
    dir
}

/// Назва теки резервних копій.
pub const BACKUP_DIR: &str = "Backups";

/// Скопіювати teka.json у теку резервних копій; повертає шлях копії.
pub fn export_backup() -> Result<std::path::PathBuf, String> {
    export_named("teka-")
}

/// Початок назви автоматичних копій (лише їх прибирає `auto_backup`).
pub const AUTO_PREFIX: &str = "teka-auto-";

fn export_named(prefix: &str) -> Result<std::path::PathBuf, String> {
    let dir = backup_dir();
    std::fs::create_dir_all(&dir).map_err(|e| crate::tr!("Не вдалося створити теку копій: {}", crate::model::io_err(&e)))?;
    // «РРРР-ММ-ДД_гг-хх-сс» — копії впорядковуються за назвою й не перезаписують одна одну
    let now = std::time::SystemTime::now();
    let sec = now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() % 60);
    let stamp = match crate::win::local_parts(now) {
        Some([y, m, d, h, mi]) => format!("{y}-{m:02}-{d:02}_{h:02}-{mi:02}-{sec:02}"),
        None => format!("{}", now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())),
    };
    let to = dir.join(format!("{prefix}{stamp}.json"));
    std::fs::copy(crate::config::path(), &to).map_err(|e| crate::tr!("Не вдалося зберегти копію: {}", crate::model::io_err(&e)))?;
    // copy зберігає час зміни teka.json — а копії впорядковуються й «старіють» за часом створення копії
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&to) {
        let _ = f.set_modified(now);
    }
    Ok(to)
}

/// Автоматична копія: якщо `force` або останній автоматичній копії понад 20 годин. Потім лишає
/// `keep` найновіших автоматичних копій, старіші — у Кошик. Ручні копії не чіпає.
pub fn auto_backup(keep: usize, force: bool) -> Result<Option<std::path::PathBuf>, String> {
    if !crate::config::path().is_file() {
        return Ok(None);
    }
    let autos = || -> Vec<(std::time::SystemTime, std::path::PathBuf)> {
        let mut v: Vec<_> = std::fs::read_dir(backup_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(AUTO_PREFIX))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v
    };
    let fresh = autos().first().is_some_and(|(t, _)| t.elapsed().is_ok_and(|d| d.as_secs() < 20 * 3600));
    let made = if force || !fresh { Some(export_named(AUTO_PREFIX)?) } else { None };
    let old: Vec<std::path::PathBuf> = autos().into_iter().skip(keep.max(1)).map(|x| x.1).collect();
    if !old.is_empty() {
        let _ = crate::win::recycle_quiet(&old);
    }
    Ok(made)
}

pub enum SettingsOut {
    /// Налаштування змінено (застосувати й зберегти).
    Changed(Settings),
    Close,
    ExplorerReplace(bool),
    /// Зареєструвати «Теку» для архівів і відкрити «Програми за замовчуванням».
    ArchiveApps,
    WinE(bool),
    RestartAdmin,
    /// Зберегти резервну копію налаштувань.
    Export,
    /// Відкрити вікно «Резервні копії налаштувань».
    OpenBackups,
}

pub struct SettingsWin {
    s: Settings,
    pub page: u8,
    explorer: bool,
    win_e: bool,
    pub hotkey_error: Option<String>,
    /// Очікується натискання для: id команди або «custom:N».
    capture: Option<String>,
    key_filter: String,
    /// Застосовані значення (зміни діють лише після «Застосувати» або «OK»).
    applied: Settings,
    /// Пошук категорії.
    search: String,
    /// «OK» натиснуто: головне вікно закриє налаштування після застосування.
    pub close_after: bool,
    /// Нова тека для індексу файлів (поле введення).
    index_new: String,
}

/// Сторінки налаштувань, згруповані за темами: (група, назва, слова для пошуку, номер сторінки).
const CATS: &[(&str, &str, &str, u8)] = &[
    ("Кольори й шрифти", "Теми й акцент", "тема темна світла акцент колір кольори", 0),
    ("Кольори й шрифти", "Масштаб інтерфейсу", "масштаб розмір шрифт збільшити зменшити", 6),
    ("Кольори й шрифти", "Шрифт списку", "шрифт розмір моноширинний список текст", 13),
    ("Список файлів", "Відображення", "power виділення кнопки дисків прапорці підказки повільний клік перейменування глобальні фільтри приховати контекстне меню правий клік", 7),
    ("Список файлів", "Мітки", "мітка мітки колір назви кружечок фільтр", 8),
    ("Список файлів", "Визначення міток", "мітка мітки назва колір свої власні визначення", 14),
    ("Список файлів", "Розміри тек", "розмір розміри тек обчислювати автоматично мережа флешка", 15),
    ("Список файлів", "Типи файлів", "типи файлів розширення програма відкривати подвійний клік підказка file types", 19),
    ("Список файлів", "Контекстне меню", "контекстне меню правий клік пункти сховати порядок переставити", 24),
    ("Список файлів", "Власні стовпці", "власні стовпці вираз формула evaluator regex обчислення стовпець", 20),
    ("Дерево тек", "Поведінка дерева", "дерево розгортати шлях згортати цей пк", 9),
    ("Операції з файлами", "Копіювання", "копіювання переміщення заміна конфлікт існує замінити пропустити лише читання атрибут", 16),
    ("Операції з файлами", "Видалення й архіви", "кошик видалення підтвердження архіви zip 7z", 10),
    ("Переглядач", "Зовнішні декодери", "декодер плагін формат мініатюри imagemagick ffmpeg inkscape heic відео", 23),
    ("Переглядач", "Фото й документи", "переглядач фото зображення документи pdf markdown office word excel формати розширення програма відкривати фон шахівка поверх накладка f10", 11),
    ("Запуск і навігація", "Додому, запуск, вкладки", "додому домашня кнопка запуск старт нова вкладка", 4),
    ("Запуск і навігація", "Псевдоніми тек", "псевдонім псевдоніми alias коротка назва тека шлях", 18),
    ("Запуск і навігація", "Хмарні сховища", "хмара хмарні google drive onedrive dropbox oauth ідентифікатор клієнта вхід", 25),
    ("Запуск і навігація", "Індекс файлів для пошуку", "індекс індексація індексувати пошук миттєвий швидкий everything диски назви файлів", 26),
    ("Запуск і навігація", "Система", "ctrl+alt+e глобальна клавіша провідник заміна адміністратор фон трей автозапуск windows робочий стіл", 5),
    ("Інтерфейс", "Анімації й розташування", "анімація тривалість одна над одною вертикально вкладки зверху знизу смуга", 12),
    ("Інтерфейс", "Скидання й резервна копія", "скинути заводські типові резервна копія експорт імпорт відновити флешка портативна backup", 17),
    ("Панелі інструментів", "Кнопки панелі", "кнопки панель інструментів порядок розмір", 1),
    ("Панелі інструментів", "Власні кнопки й сценарії", "власні кнопки програма аргументи сценарій скрипт меню", 2),
    ("Панелі інструментів", "Власні панелі й меню", "панелі інструментів плаваюча ліворуч знизу меню команди кнопки власні", 21),
    ("Панелі інструментів", "Події (сценарії Rhai)", "події сценарій rhai запуск вхід у теку автоматично виділення операція вкладка нові файли", 22),
    ("Панелі інструментів", "Клавіші", "гарячі клавіші поєднання перепризначити", 3),
];

impl SettingsWin {
    pub fn new(s: Settings) -> Self {
        SettingsWin {
            applied: s.clone(),
            s,
            page: 0,
            explorer: crate::system::explorer_replaced(),
            win_e: crate::system::win_e_replaced(),
            hotkey_error: None,
            capture: None,
            key_filter: String::new(),
            search: String::new(),
            close_after: false,
            index_new: String::new(),
        }
    }


    /// Повернути типові значення лише поточної сторінки.
    fn reset_page(&mut self) {
        let d = Settings::defaults(&self.s);
        let mut nav = self.s.nav.clone();
        let (s, n, dn) = (&mut self.s, &mut nav, &d.nav);
        match self.page {
            0 => s.theme = d.theme.clone(),
            1 => {
                s.toolbar_hidden = d.toolbar_hidden.clone();
                s.toolbar_order = d.toolbar_order.clone();
                s.toolbar_size = d.toolbar_size;
            }
            3 => s.keys = d.keys.clone(),
            4 => {
                n.home = dn.home;
                n.home_path = dn.home_path.clone();
                n.startup = dn.startup;
                n.new_tab = dn.new_tab;
                n.restore_windows = dn.restore_windows;
                n.update_check = dn.update_check;
            }
            5 => {
                s.hotkey = d.hotkey;
                n.background = dn.background;
                n.autostart = dn.autostart;
                n.desktop_dbl = dn.desktop_dbl;
            }
            6 => {
                n.ui_scale = dn.ui_scale;
                n.lang = dn.lang.clone();
            }
            7 => {
                n.checkboxes = dn.checkboxes;
                n.info_tips = dn.info_tips;
                n.slow_rename = dn.slow_rename;
                n.menu_full = dn.menu_full;
                n.power_select = dn.power_select;
                n.drive_buttons = dn.drive_buttons;
                n.hide_patterns = dn.hide_patterns.clone();
            }
            8 => {
                n.label_style = dn.label_style;
                n.label_ads = dn.label_ads;
            }
            9 => {
                n.tree_follow = dn.tree_follow;
                n.tree_collapse_pc = dn.tree_collapse_pc;
            }
            10 => {
                n.confirm_recycle = dn.confirm_recycle;
                n.archives_as_folders = dn.archives_as_folders;
            }
            11 => {
                s.image_viewer = d.image_viewer;
                n.view_docs = dn.view_docs;
                n.doc_windows = dn.doc_windows.clone();
                n.ext_teka = dn.ext_teka.clone();
                n.ext_windows = dn.ext_windows.clone();
                n.viewer_bg = dn.viewer_bg;
                n.viewer_top = dn.viewer_top;
                n.viewer_info = dn.viewer_info;
            }
            12 => {
                n.animations = dn.animations;
                n.anim_ms = dn.anim_ms;
                n.vertical = dn.vertical;
                n.tabs_top = dn.tabs_top;
            }
            13 => {
                n.list_font = dn.list_font;
                n.list_mono = dn.list_mono;
            }
            14 => n.label_defs = dn.label_defs.clone(),
            15 => {
                s.folder_sizes = d.folder_sizes;
                n.sizes_local = dn.sizes_local;
            }
            18 => n.aliases = dn.aliases.clone(),
            25 => {
                n.cloud_gdrive = dn.cloud_gdrive.clone();
                n.cloud_gdrive_secret = dn.cloud_gdrive_secret.clone();
                n.cloud_onedrive = dn.cloud_onedrive.clone();
                n.cloud_dropbox = dn.cloud_dropbox.clone();
            }
            26 => {
                n.index_on = dn.index_on;
                n.index_roots = dn.index_roots.clone();
                n.index_refresh = dn.index_refresh;
            }
            19 => n.file_types = dn.file_types.clone(),
            20 => n.custom_cols = dn.custom_cols.clone(),
            21 => n.user_bars = dn.user_bars.clone(),
            24 => {
                n.ctx_hidden = dn.ctx_hidden.clone();
                n.ctx_order = dn.ctx_order.clone();
            }
            16 => {
                n.copy_conflict = dn.copy_conflict;
                n.copy_clear_ro = dn.copy_clear_ro;
            }
            _ => {}
        }
        self.s.nav = nav;
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<SettingsOut> {
        let mut out = None;
        let mut open = true;
        // захоплення поєднання клавіш
        if let Some(target) = self.capture.clone() {
            let got = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, m)) = got {
                if key == egui::Key::Escape && !(m.ctrl || m.alt || m.shift) {
                    self.capture = None;
                } else if crate::keys::assignable(key, m) {
                    let c = crate::keys::combo(key, m);
                    match target.strip_prefix("custom:").and_then(|n| n.parse::<usize>().ok()) {
                        Some(n) => {
                            if let Some(cc) = self.s.custom.get_mut(n) {
                                cc.key = c;
                            }
                        }
                        None => {
                            self.s.keys.insert(target, c);
                        }
                    }
                    self.capture = None;
                }
            }
        }
        let pl = crate::theme::pal();
        egui::Window::new(crate::i18n::t("Налаштування — Тека"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([900.0, 680.0])
            .show(ctx, |ui| {
            let dirty = self.s != self.applied;
            // низ: пошук категорій і кнопки
            egui::Panel::bottom("prefs-bottom").show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.search).hint_text(crate::i18n::t("Пошук у налаштуваннях")).desired_width(200.0));
                    if ![2, 5, 17].contains(&self.page) && crate::menuicons::gbtn(ui, crate::i18n::t("↺ Типові для сторінки")).on_hover_text(crate::i18n::t("Повернути заводські значення лише цієї сторінки (діє після «Застосувати»)")).clicked() {
                        self.reset_page();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(dirty, egui::Button::new(crate::i18n::t("Застосувати")).min_size(egui::vec2(96.0, 24.0))).clicked() {
                            self.applied = self.s.clone();
                            out = Some(SettingsOut::Changed(self.s.clone()));
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Скасувати")).min_size(egui::vec2(96.0, 24.0))).clicked() {
                            out = Some(SettingsOut::Close);
                        }
                        if ui.add(egui::Button::new("OK").min_size(egui::vec2(96.0, 24.0))).clicked() {
                            self.close_after = true;
                            out = Some(if dirty { SettingsOut::Changed(self.s.clone()) } else { SettingsOut::Close });
                        }
                    });
                });
            });
            // ліворуч: категорії
            egui::Panel::left("prefs-cats").resizable(false).exact_size(230.0).show(ui, |ui| {
                ui.add_space(4.0);
                let q = self.search.to_lowercase();
                egui::ScrollArea::vertical().id_salt("prefs-cats-scroll").show(ui, |ui| {
                    let mut last_group = "";
                    for (group, name, words, page) in CATS.iter().map(|c| (crate::i18n::t(c.0), crate::i18n::t(c.1), crate::i18n::t(c.2), c.3)) {
                        if !q.is_empty() && !name.to_lowercase().contains(&q) && !group.to_lowercase().contains(&q) && !words.contains(q.as_str()) {
                            continue;
                        }
                        if group != last_group {
                            last_group = group;
                            // заголовок групи: синім, з лінією до краю
                            ui.add_space(4.0);
                            let r = ui.add(egui::Label::new(RichText::new(format!("⌄  {group}")).color(pl.accent)).selectable(false));
                            let x0 = r.rect.right() + 8.0;
                            let right = ui.max_rect().right() - 4.0;
                            if x0 < right {
                                ui.painter().hline(x0..=right, r.rect.center().y, egui::Stroke::new(1.0_f32, pl.accent.gamma_multiply(0.6)));
                            }
                        }
                        let sel = self.page == page;
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            let txt = RichText::new(name).color(pl.text);
                            if ui.selectable_label(sel, txt).clicked() {
                                self.page = page;
                            }
                        });
                    }
                });
            });
            egui::CentralPanel::default().show(ui, |ui| {
            let title = CATS.iter().find(|c| c.3 == self.page).map(|c| format!("{} / {}", crate::i18n::t(c.0), crate::i18n::t(c.1))).unwrap_or_default();
            ui.heading(title);
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            match self.page {
                0 => {
                    ui.label(RichText::new(crate::i18n::t("Тема оформлення")).strong());
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.s.theme.kind, ThemeKind::Dark, crate::i18n::t("Темна"));
                        ui.radio_value(&mut self.s.theme.kind, ThemeKind::Light, crate::i18n::t("Світла"));
                        ui.radio_value(&mut self.s.theme.kind, ThemeKind::System, crate::i18n::t("Як у Windows"));
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new(crate::i18n::t("Колір акценту")).strong());
                    ui.horizontal_wrapped(|ui| {
                        for (n, c) in ACCENTS {
                            let n = crate::i18n::t(n);
                            let col = Color32::from_rgb(c[0], c[1], c[2]);
                            let sel = self.s.theme.accent == c;
                            let txt = RichText::new(if sel { format!("● {n}") } else { format!("○ {n}") }).color(col);
                            if ui.add(egui::Button::new(txt).frame(sel)).clicked() {
                                self.s.theme.accent = c;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(crate::i18n::t("Власний:"));
                        ui.color_edit_button_srgb(&mut self.s.theme.accent);
                    });
                }
                1 => {
                    ui.label(RichText::new(crate::i18n::t("Розмір кнопок")).strong());
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.s.toolbar_size, 0, crate::i18n::t("Компактні"));
                        ui.radio_value(&mut self.s.toolbar_size, 1, crate::i18n::t("Звичайні"));
                        ui.radio_value(&mut self.s.toolbar_size, 2, crate::i18n::t("Великі"));
                    });
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(crate::i18n::t("Кнопки панелі інструментів — галочка показує кнопку; порядок змінюється перетягуванням за ☰ або стрілками:")).selectable(false));
                    ui.add_space(4.0);
                    let mut items = toolbar_items(&self.s.toolbar_order, &self.s.custom);
                    let mut moved: Option<(usize, usize)> = None;
                    let n = items.len();
                    for (i, id) in items.iter().enumerate() {
                        let label = match id.strip_prefix("c:") {
                            Some(l) => crate::tr!("▶ {l}  (власна)", l),
                            None => TOOLBAR.iter().find(|t| t.0 == id).map(|t| t.1.to_string()).unwrap_or_default(),
                        };
                        let row = ui.horizontal(|ui| {
                            let h = ui.dnd_drag_source(ui.scope_id().with(("tb-item", i)), i, |ui| {
                                if let Some(im) = crate::menuicons::gimage(ui.ctx(), "☰", crate::theme::pal().dim, 14.0) {
                                    ui.add(im);
                                }
                            });
                            h.response.on_hover_cursor(egui::CursorIcon::Grab);
                            if ui.add_enabled(i > 0, crate::menuicons::gbutton(ui, "⏶").small()).clicked() {
                                moved = Some((i, i - 1));
                            }
                            if ui.add_enabled(i + 1 < n, crate::menuicons::gbutton(ui, "⏷").small()).clicked() {
                                moved = Some((i, i + 2));
                            }
                            let mut on = !self.s.toolbar_hidden.iter().any(|h| h == id);
                            let ch = ui.checkbox(&mut on, label);
                            if ch.changed() {
                                if on {
                                    self.s.toolbar_hidden.retain(|h| h != id);
                                } else {
                                    self.s.toolbar_hidden.push(id.clone());
                                }
                            }
                        });
                        let r = row.response;
                        if let Some(from) = r.dnd_hover_payload::<usize>() {
                            if *from != i {
                                let y = if *from < i { r.rect.bottom() } else { r.rect.top() };
                                ui.painter().hline(r.rect.x_range(), y, egui::Stroke::new(2.0_f32, crate::theme::pal().accent));
                            }
                        }
                        if let Some(from) = r.dnd_release_payload::<usize>() {
                            moved = Some((*from, if *from < i { i + 1 } else { i }));
                        }
                    }
                    if let Some((from, to)) = moved {
                        let it = items.remove(from);
                        let to = if to > from { to - 1 } else { to };
                        items.insert(to.min(items.len()), it);
                        self.s.toolbar_order = items;
                    }
                    if ui.button(crate::i18n::t("Типовий порядок")).clicked() {
                        self.s.toolbar_order.clear();
                    }
                }
                2 => {
                    ui.label(crate::i18n::t("Кнопки, що запускають програми. У аргументах можна писати:"));
                    ui.label(
                        RichText::new(crate::i18n::t("{path} — вибрані файли (у лапках) · {name} — назва першого · {dir} — поточна тека"))
                            .small()
                            .color(crate::theme::pal().dim),
                    );
                    ui.label(
                        RichText::new(crate::i18n::t("Сценарій: «Програма» з «@» — команди по рядку: @go шлях · @newtab · @pane other · @select *.jpg · @copyto {other} · @moveto · @filter · @run програма · @status · @refresh та інші команди з «Клавіш»"))
                            .small()
                            .color(crate::theme::pal().dim),
                    );
                    egui::CollapsingHeader::new(RichText::new(crate::i18n::t("Сценарії Rhai (повноцінна мова) — довідка")).small()).id_salt("rhai-help").show(ui, |ui| {
                        ui.label(RichText::new(crate::rhaiscript::HELP).small().color(crate::theme::pal().dim));
                    });
                    ui.add_space(4.0);
                    let mut remove = None;
                    egui::Grid::new("custom").num_columns(8).spacing([6.0, 4.0]).show(ui, |ui| {
                        ui.label(crate::i18n::t("Підпис"));
                        ui.label(crate::i18n::t("Програма або @сценарій"));
                        ui.label(crate::i18n::t("Аргументи"));
                        ui.label(crate::i18n::t("Клавіша"));
                        ui.label(crate::i18n::t("Панель"));
                        ui.label(crate::i18n::t("Меню"));
                        ui.label(crate::i18n::t("Пр. клік"));
                        ui.label("");
                        ui.end_row();
                        for (i, c) in self.s.custom.iter_mut().enumerate() {
                            ui.add(TextEdit::singleline(&mut c.label).desired_width(110.0));
                            if crate::rhaiscript::is_rhai(&c.program) && c.program.contains('\n') {
                                ui.add(TextEdit::multiline(&mut c.program).desired_width(300.0).desired_rows(6).code_editor());
                            } else if crate::script::is_script(&c.program) {
                                ui.add(TextEdit::multiline(&mut c.program).desired_width(190.0).desired_rows(2).code_editor());
                            } else {
                                ui.add(TextEdit::singleline(&mut c.program).desired_width(190.0).hint_text("notepad.exe"));
                            }
                            ui.add(TextEdit::singleline(&mut c.args).desired_width(150.0).hint_text("{path}"));
                            let id = format!("custom:{i}");
                            let txt = if self.capture.as_deref() == Some(id.as_str()) {
                                crate::i18n::t("натисніть…").to_string()
                            } else if c.key.is_empty() {
                                "—".to_string()
                            } else {
                                crate::keys::display(&c.key)
                            };
                            let r = ui.add(egui::Button::new(txt).min_size(egui::vec2(80.0, 0.0))).on_hover_text(crate::i18n::t("Клік — задати клавішу; правий клік — прибрати"));
                            if r.clicked() {
                                self.capture = Some(id);
                            } else if r.secondary_clicked() {
                                c.key.clear();
                            }
                            let mut bar = !c.hide_bar;
                            if ui.checkbox(&mut bar, "").on_hover_text(crate::i18n::t("Показувати на панелі інструментів")).changed() {
                                c.hide_bar = !bar;
                            }
                            ui.checkbox(&mut c.in_menu, "").on_hover_text(crate::i18n::t("Показувати в меню «Інструменти»"));
                            ui.checkbox(&mut c.in_ctx, "").on_hover_text(crate::i18n::t("Показувати в контекстному меню (правий клік по файлах, порожньому місцю теки, теках дерева й дисках)"));
                            if ui.small_button("✕").clicked() {
                                remove = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                    if let Some(i) = remove {
                        self.s.custom.remove(i);
                    }
                    ui.horizontal(|ui| {
                        if ui.button(crate::i18n::t("+ Додати кнопку")).clicked() {
                            self.s.custom.push(CustomCmd { label: crate::i18n::t("Нова кнопка").into(), program: String::new(), args: "{path}".into(), ..Default::default() });
                        }
                        if ui.button(crate::i18n::t("+ Приклад: Блокнот")).clicked() {
                            self.s.custom.push(CustomCmd { label: crate::i18n::t("Блокнот").into(), program: "notepad.exe".into(), args: "{path}".into(), ..Default::default() });
                        }
                        if ui.button(crate::i18n::t("+ Приклад: сценарій")).on_hover_text(crate::i18n::t("Програма, що починається з «@», — це список команд «Теки»")).clicked() {
                            self.s.custom.push(CustomCmd {
                                label: crate::i18n::t("Фото → інша панель").into(),
                                program: crate::i18n::t("@select *.jpg; *.jpeg; *.png\n@copyto {other}\n@status Фото скопійовано").into(),
                                ..Default::default()
                            });
                        }
                        if ui.button(crate::i18n::t("+ Приклад: Rhai")).on_hover_text(crate::i18n::t("Сценарій мовою Rhai: змінні, цикли, умови, функції")).clicked() {
                            self.s.custom.push(CustomCmd {
                                label: crate::i18n::t("Великі фото → інша панель").into(),
                                program: crate::i18n::t("#rhai\n// копіює виділені (або всі) фото, більші за 1 МБ\nlet src = selected();\nif src.len() < 2 { src = files().map(|f| f.path); }\nlet n = 0;\nfor f in src {\n    let e = ext(f).to_lower();\n    if (e == \"jpg\" || e == \"png\") && calc(\"розмір\", f) > 1048576 {\n        copy(f, other());\n        n += 1;\n    }\n}\nprint(`Великих фото: ${n}`);").into(),
                                ..Default::default()
                            });
                        }
                        if ui.button(crate::i18n::t("+ Приклад: PowerShell тут")).clicked() {
                            self.s.custom.push(CustomCmd {
                                label: "PowerShell".into(),
                                program: "powershell.exe".into(),
                                args: "-NoExit -Command Set-Location -LiteralPath {dir}".into(),
                                ..Default::default()
                            });
                        }
                    });
                }
                3 => self.keys_page(ui),
                4 => self.nav_page(ui),
                6..=16 | 18..=26 => self.more_pages(ui),
                17 => {
                    if let Some(o) = self.backup_page(ui) {
                        out = Some(o);
                    }
                }
                _ => {
                    ui.checkbox(&mut self.s.hotkey, crate::i18n::t("Глобальна клавіша Ctrl+Alt+E — показати «Теку» з будь-якої програми"));
                    ui.add_space(8.0);
                    ui.label(RichText::new(crate::i18n::t("Фоновий режим")).strong());
                    let n = &mut self.s.nav;
                    ui.checkbox(&mut n.background, crate::i18n::t("Працювати у фоні: значок у треї, закриття вікна лише ховає його"));
                    if ui.checkbox(&mut n.autostart, crate::i18n::t("Запускати разом з Windows (схованою, у треї)")).changed() && n.autostart {
                        n.background = true;
                    }
                    ui.checkbox(&mut n.desktop_dbl, crate::i18n::t("Подвійний клік по порожньому місцю робочого столу відкриває «Теку»"));
                    ui.label(
                        RichText::new(crate::i18n::t("Вийти з «Теки» у фоновому режимі — правий клік по значку в треї → «Вийти з «Теки»»."))
                            .small()
                            .color(crate::theme::pal().dim),
                    );
                    if let Some(e) = &self.hotkey_error {
                        ui.colored_label(crate::theme::pal().error, e);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(crate::i18n::t("Заміна Провідника")).strong());
                    ui.label(crate::i18n::t("Подвійний клік по теці чи диску (на робочому столі, у меню «Пуск» тощо) і «Показати в теці» з інших програм відкриватимуть «Теку». У вікні Провідника, яке ви відкрили самі, теки відкриваються там само; правий клік → «Відкрити в «Теці»»."));
                    ui.label(
                        RichText::new(crate::i18n::t("Змінюються лише налаштування поточного користувача (HKCU); вимкнення повертає все як було. Панель керування та інші особливі теки Windows відкриваються в Провіднику."))
                            .small()
                            .color(crate::theme::pal().dim),
                    );
                    // режим: 0 — не замінювати, 1 — усі звичайні теки й диски, 2 — усі, крім вибраних
                    let n = &mut self.s.nav;
                    let old = if !self.explorer { 0 } else if n.explorer_except_on { 2 } else { 1 };
                    let mut mode = old;
                    ui.radio_value(&mut mode, 0u8, crate::i18n::t("Не замінювати Провідник"));
                    ui.radio_value(&mut mode, 1u8, crate::i18n::t("Замінювати для всіх тек і дисків (рекомендовано)"));
                    ui.radio_value(&mut mode, 2u8, crate::i18n::t("Замінювати для всіх, крім вибраних тек:"));
                    if mode != old {
                        if (old == 0) != (mode == 0) {
                            out = Some(SettingsOut::ExplorerReplace(mode != 0));
                            self.explorer = mode != 0;
                        }
                        if mode != 0 {
                            n.explorer_except_on = mode == 2;
                        }
                    }
                    ui.add_enabled_ui(mode == 2, |ui| {
                        ui.indent("explorer_except", |ui| {
                            let mut del = None;
                            for (i, p) in n.explorer_except.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати")).clicked() {
                                        del = Some(i);
                                    }
                                    ui.label(p);
                                });
                            }
                            if let Some(i) = del {
                                n.explorer_except.remove(i);
                            }
                            if n.explorer_except.is_empty() {
                                ui.label(RichText::new(crate::i18n::t("(список порожній — усі теки відкриваються в «Теці»)")).small().color(crate::theme::pal().dim));
                            }
                            if ui.button(crate::i18n::t("+ Додати теку…")).clicked() {
                                let start = n.explorer_except.last().map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(r"C:\"));
                                if let Some(p) = crate::install::pick_folder_titled(&start, crate::i18n::t("Тека, яку відкривати в Провіднику")) {
                                    let p = p.to_string_lossy().into_owned();
                                    if !n.explorer_except.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                        n.explorer_except.push(p);
                                    }
                                }
                            }
                            ui.label(RichText::new(crate::i18n::t("Підтеки вибраних тек теж відкриваються в Провіднику. Список застосовується після «Застосувати» чи «OK»."))
                                .small()
                                .color(crate::theme::pal().dim));
                        });
                    });
                    ui.add_space(4.0);
                    let mut we = self.win_e;
                    if ui.checkbox(&mut we, crate::i18n::t("Win+E відкриває «Теку»")).changed() {
                        self.win_e = we;
                        out = Some(SettingsOut::WinE(we));
                    }
                    ui.add_space(4.0);
                    if ui
                        .button(crate::i18n::t("Відкривати архіви в «Теці»…"))
                        .on_hover_text(crate::i18n::t("Типову програму Windows дозволяє вибрати лише вам: у вікні, що відкриється, призначте «Теку» для .zip, .7z, .rar."))
                        .clicked()
                    {
                        out = Some(SettingsOut::ArchiveApps);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(crate::i18n::t("Права адміністратора")).strong());
                    if crate::system::is_admin() {
                        ui.label(crate::i18n::t("✔ «Тека» запущена від імені адміністратора"));
                    } else if ui.button(crate::i18n::t("Перезапустити від імені адміністратора")).on_hover_text(crate::i18n::t("Для захищених тек (Program Files, Windows)")).clicked() {
                        out = Some(SettingsOut::RestartAdmin);
                    }
                }
            }
            });
            });
        });
        if !open {
            out = Some(SettingsOut::Close);
        }
        out
    }

    /// Нові сторінки (6–12).
    fn more_pages(&mut self, ui: &mut egui::Ui) {
        if matches!(self.page, 18..=26) {
            return self.extra_pages(ui);
        }
        let dim = crate::theme::pal().dim;
        let note = |ui: &mut egui::Ui, t: &str| {
            ui.label(RichText::new(t).small().color(dim));
        };
        let n = &mut self.s.nav;
        match self.page {
            6 => {
                ui.label(RichText::new(crate::i18n::t("Масштаб усього інтерфейсу")).strong());
                let mut pct = (n.ui_scale * 100.0).round() as i32;
                ui.horizontal(|ui| {
                    if ui.add(egui::Slider::new(&mut pct, 70..=200).step_by(5.0).suffix(" %")).changed() {
                        n.ui_scale = pct as f32 / 100.0;
                    }
                    if ui.button("100 %").clicked() {
                        n.ui_scale = 1.0;
                    }
                });
                note(ui, crate::i18n::t("Збільшує текст, кнопки й значки разом. Розмір тексту лише в списку файлів — Ctrl+коліщатко над «Деталями»."));
                ui.add_space(10.0);
                ui.label(RichText::new(crate::i18n::t("Мова інтерфейсу")).strong());
                let shown = |code: &str| -> String {
                    match crate::i18n::LANGS.iter().find(|l| l.0 == code) {
                        Some(l) => l.1.to_string(),
                        None => format!("{} ({})", crate::i18n::t("Як у Windows"), crate::i18n::LANGS.iter().find(|l| l.0 == crate::i18n::system_lang()).map_or("", |l| l.1)),
                    }
                };
                egui::ComboBox::from_id_salt("ui-lang").selected_text(shown(&n.lang)).width(220.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut n.lang, String::new(), shown(""));
                    for l in crate::i18n::LANGS {
                        ui.selectable_value(&mut n.lang, l.0.to_string(), l.1);
                    }
                });
                note(ui, crate::i18n::t("Мова меню, кнопок і повідомлень. Змінюється одразу після «Застосувати». Переклад ще неповний: частина вікон поки українською."));
            }
            7 => {
                ui.label(RichText::new(crate::i18n::t("Список файлів")).strong());
                ui.checkbox(&mut n.checkboxes, crate::i18n::t("Режим прапорців (галочка біля кожного файлу)"));
                ui.checkbox(&mut n.info_tips, crate::i18n::t("Підказки при наведенні на файл (тип, розмір, дати, мініатюра фото)"));
                ui.checkbox(&mut n.slow_rename, crate::i18n::t("Повільний подвійний клік по назві — перейменувати"));
                ui.checkbox(&mut n.power_select, crate::i18n::t("Режим Power: клік і стрілки не скидають виділення (виділяють клік, пробіл, Insert)"));
                ui.checkbox(&mut n.drive_buttons, crate::i18n::t("Кнопки дисків над списком (C: D: … зі смужкою заповнення)"));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Контекстне меню (правий клік)")).strong());
                ui.radio_value(&mut n.menu_full, false, crate::i18n::t("Компактне: кілька пунктів «Теки», решта — у «Ще «Теки» ▸»"));
                ui.radio_value(&mut n.menu_full, true, crate::i18n::t("Повне: усі пункти «Теки» одразу"));
                note(ui, crate::i18n::t("Сховати чи переставити окремі пункти — «Список файлів → Контекстне меню»."));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Глобальні фільтри")).strong());
                note(ui, crate::i18n::t("Файли й теки, що не показуються ніколи (шаблони через «;»), напр.: Thumbs.db; desktop.ini; *.tmp"));
                ui.add(TextEdit::singleline(&mut n.hide_patterns).desired_width(420.0));
            }
            8 => {
                ui.label(RichText::new(crate::i18n::t("Як показувати мітку")).strong());
                ui.radio_value(&mut n.label_style, 0, crate::i18n::t("Кольором назви файлу чи теки"));
                ui.radio_value(&mut n.label_style, 1, crate::i18n::t("Кольоровим кружечком біля назви"));
                ui.radio_value(&mut n.label_style, 2, crate::i18n::t("І кольором назви, і кружечком"));
                ui.add_space(8.0);
                ui.checkbox(&mut n.label_ads, crate::i18n::t("Зберігати мітку й у самому файлі (потік NTFS) — не губиться при перейменуванні чи переміщенні іншими програмами"));
                note(ui, crate::i18n::t("Лише на дисках NTFS; час зміни файлу не змінюється. Без цього мітки пам'ятаються лише за шляхом у teka.json."));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Мітки")).strong());
                for (name, c) in crate::tools::labels() {
                    ui.label(RichText::new(format!("●  {name}")).color(c));
                }
                note(ui, crate::i18n::t("Назви й кольори міток змінюються на сторінці «Визначення міток»."));
                note(ui, crate::i18n::t("Мітка ставиться правим кліком → «Мітка» або в меню «Інструменти». Щоб мітити файли автоматично за умовами — Інструменти → Бібліотека фільтрів → «Мітити файли, що підходять»."));
            }
            9 => {
                ui.label(RichText::new(crate::i18n::t("Дерево тек")).strong());
                ui.checkbox(&mut n.tree_follow, crate::i18n::t("Розгортати в дереві шлях до теки активної панелі й прокручувати до неї"));
                ui.checkbox(&mut n.tree_collapse_pc, crate::i18n::t("Перехід у «Цей ПК» (кнопка «Додому») згортає всі гілки дерева"));
                note(ui, crate::i18n::t("Дерево з клавіатури: клацніть теку в дереві — далі стрілки, +/−/*, Enter, F2. «⊟» у заголовку — згорнути все, крім шляху."));
            }
            10 => {
                ui.label(RichText::new(crate::i18n::t("Видалення")).strong());
                ui.checkbox(&mut n.confirm_recycle, crate::i18n::t("Питати перед видаленням у Кошик"));
                note(ui, crate::i18n::t("Видалення назавжди (Shift+Del) питає завжди."));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Архіви")).strong());
                ui.checkbox(&mut n.archives_as_folders, crate::i18n::t("Відкривати архіви (ZIP, 7z, RAR…) як теки"));
                note(ui, crate::i18n::t("ZIP читається вбудовано; 7z, RAR, ISO та інші — через 7-Zip або NanaZip, якщо встановлено."));
            }
            11 => {
                ui.label(RichText::new(crate::i18n::t("Фото")).strong());
                ui.checkbox(&mut self.s.image_viewer, crate::i18n::t("Відкривати фото у вбудованому переглядачі «Теки» (у архівах — завжди)"));
                let n = &mut self.s.nav;
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Фон:"));
                    for (i, t) in [crate::i18n::t("темний"), crate::i18n::t("чорний"), crate::i18n::t("білий"), crate::i18n::t("шахівка (видно прозорість)")].iter().enumerate() {
                        ui.radio_value(&mut n.viewer_bg, i as u8, *t);
                    }
                });
                ui.checkbox(&mut n.viewer_top, crate::i18n::t("Вікно переглядача поверх усіх вікон"));
                ui.checkbox(&mut n.viewer_info, crate::i18n::t("Показувати дані файлу поверх фото (F10)"));
                note(ui, crate::i18n::t("У переглядачі: B — фон, T — поверх усіх вікон, F10 — дані файлу, Ctrl+1…8 — масштаб 100…800 %, 1 — справжній розмір, 0 — вмістити."));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Документи")).strong());
                ui.checkbox(&mut n.view_docs, crate::i18n::t("Подвійний клік по документу чи тексту (PDF, Office, Markdown, код…) — вбудований переглядач"));
                // які саме документи — у «Теці», а які програмою Windows (0.44.8)
                ui.add_enabled_ui(n.view_docs, |ui| {
                    ui.indent("doc-groups", |ui| {
                        ui.label(crate::i18n::t("Відкривати в «Теці» (зняти позначку — програмою Windows, напр. Microsoft Office):"));
                        egui::Grid::new("doc-groups-grid").num_columns(2).spacing([24.0, 4.0]).show(ui, |ui| {
                            for (k, (key, name, exts)) in crate::docview::DOC_GROUPS.iter().enumerate() {
                                let mut on = !n.doc_windows.iter().any(|g| g == key);
                                let tip = if exts.is_empty() { String::new() } else { exts.join(", ") };
                                let r = ui.checkbox(&mut on, crate::i18n::t(name));
                                let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
                                if r.changed() {
                                    n.doc_windows.retain(|g| g != key);
                                    if !on {
                                        n.doc_windows.push(key.to_string());
                                    }
                                }
                                if k % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
                ui.label(RichText::new(crate::i18n::t("Свої розширення")).strong());
                egui::Grid::new("ext-lists").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(crate::i18n::t("Завжди в «Теці»:"));
                    ui.add(TextEdit::singleline(&mut n.ext_teka).hint_text("md; txt; log").desired_width(360.0));
                    ui.end_row();
                    ui.label(crate::i18n::t("Завжди програмою Windows:"));
                    ui.add(TextEdit::singleline(&mut n.ext_windows).hint_text("docx; xlsx; html").desired_width(360.0));
                    ui.end_row();
                });
                note(ui, crate::i18n::t("Розширення через «;». Ці списки важливіші за позначки вище — і для фото та архівів (напр. «jpg» у другому списку відкриває фото програмою Windows). Програму для типу файлів можна задати в «Список файлів → Типи файлів»."));
                note(ui, crate::i18n::t("Будь-який файл можна переглянути й так: Shift+Enter або правий клік → «Переглянути в «Теці»»."));
            }
            12 => {
                ui.label(RichText::new(crate::i18n::t("Анімації")).strong());
                ui.checkbox(&mut n.animations, crate::i18n::t("Анімація відкриття тек, дисків і панелей"));
                ui.add_enabled_ui(n.animations, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(crate::i18n::t("Тривалість:"));
                        ui.add(egui::Slider::new(&mut n.anim_ms, 80..=500).suffix(crate::i18n::t(" мс")));
                    });
                });
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Розташування панелей")).strong());
                ui.checkbox(&mut n.vertical, crate::i18n::t("Дві панелі одна над одною (інакше — поруч; Ctrl+F6)"));
                ui.checkbox(&mut n.tabs_top, crate::i18n::t("Смуга вкладок над списком файлів (інакше — під ним)"));
            }
            13 => {
                ui.label(RichText::new(crate::i18n::t("Шрифт списку файлів")).strong());
                let mut pct = n.list_font as i32;
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Розмір:"));
                    if ui.add(egui::Slider::new(&mut pct, 70..=160).step_by(5.0).suffix(" %")).changed() {
                        n.list_font = pct as u32;
                    }
                    if ui.button("100 %").clicked() {
                        n.list_font = 100;
                    }
                });
                ui.checkbox(&mut n.list_mono, crate::i18n::t("Моноширинний шрифт (зручно порівнювати назви й розміри)"));
                note(ui, crate::i18n::t("Діє в режимі «Деталі» разом із Ctrl+коліщатком (воно — для кожної теки окремо). Масштаб усього вікна — «Масштаб інтерфейсу»."));
                ui.add_space(6.0);
                let size = 13.0 * n.list_font as f32 / 100.0;
                let font = if n.list_mono { egui::FontId::monospace(size) } else { egui::FontId::proportional(size) };
                ui.label(RichText::new(crate::i18n::t("Зразок: Звіт за грудень.xlsx   12 345 КБ   01.12.2026 18:30")).font(font));
            }
            14 => {
                ui.label(RichText::new(crate::i18n::t("Назви й кольори міток")).strong());
                note(ui, crate::i18n::t("Порожня назва — типова. Мітки зберігаються за номером, тож перейменування не губить уже позначені файли."));
                ui.add_space(4.0);
                let defaults: Vec<(String, [u8; 3])> = crate::tools::LABELS.iter().map(|(_, c)| (String::new(), [c.r(), c.g(), c.b()])).collect();
                let mut defs = if n.label_defs.len() == defaults.len() { n.label_defs.clone() } else { defaults.clone() };
                egui::Grid::new("label-defs").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (i, (name, rgb)) in defs.iter_mut().enumerate() {
                        let shown = if name.trim().is_empty() { crate::tools::LABELS[i].0.to_string() } else { name.clone() };
                        ui.label(RichText::new(format!("●  {shown}")).color(Color32::from_rgb(rgb[0], rgb[1], rgb[2])));
                        ui.add_sized([200.0, 22.0], TextEdit::singleline(name).hint_text(crate::tools::LABELS[i].0));
                        ui.color_edit_button_srgb(rgb);
                        if ui.add(crate::menuicons::gbutton(ui, "↺").small()).on_hover_text(crate::i18n::t("Типова назва й колір")).clicked() {
                            *name = String::new();
                            *rgb = defaults[i].1;
                        }
                        ui.end_row();
                    }
                });
                n.label_defs = if defs == defaults { Vec::new() } else { defs };
            }
            15 => {
                ui.label(RichText::new(crate::i18n::t("Розміри тек")).strong());
                ui.checkbox(&mut self.s.folder_sizes, crate::i18n::t("Обчислювати розміри тек автоматично (у фоні, для видимих панелей)"));
                let n = &mut self.s.nav;
                ui.add_enabled_ui(self.s.folder_sizes, |ui| {
                    ui.checkbox(&mut n.sizes_local, crate::i18n::t("Лише на локальних дисках (не мережа, не флешки й картки)"));
                });
                note(ui, crate::i18n::t("Те саме, що кнопка 📏 «Розміри тек». Для однієї теки — пробіл або правий клік → «Обчислити розмір», працює завжди."));
            }
            16 => {
                ui.label(RichText::new(crate::i18n::t("Коли файл з такою назвою вже є")).strong());
                let opts = [crate::i18n::t("Питати щоразу (діалог з мініатюрами)"), crate::i18n::t("Замінювати"), crate::i18n::t("Пропускати"), crate::i18n::t("Перейменовувати новий: «назва (2).ext»"), crate::i18n::t("Замінювати, лише якщо новий новіший")];
                for (i, t) in opts.iter().enumerate() {
                    ui.radio_value(&mut n.copy_conflict, i as u8, *t);
                }
                note(ui, crate::i18n::t("Діє для копіювання й переміщення «Теки» (F5/F6, перетягування, вставлення). Скасувати можна Ctrl+Z."));
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Атрибути")).strong());
                ui.checkbox(&mut n.copy_clear_ro, crate::i18n::t("Знімати атрибут «лише читання» з копій (напр. файлів з CD/DVD)"));
            }
            _ => {}
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_rejects_foreign_json() {
        let dir = std::env::temp_dir().join(format!("teka-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("інше.json");
        std::fs::write(&bad, r#"{"name": "не Тека"}"#).unwrap();
        assert!(crate::backups::restore(&bad, &[], true).unwrap_err().contains("не файл налаштувань"));
        std::fs::write(&bad, "не json").unwrap();
        assert!(crate::backups::restore(&bad, &[], true).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reset_page_and_all() {
        let c = crate::config::Config::default();
        let s = Settings {
            theme: c.theme,
            toolbar_hidden: vec!["ftp".into()],
            toolbar_order: Vec::new(),
            custom: vec![CustomCmd { label: "Моя".into(), ..Default::default() }],
            hotkey: true,
            keys: Default::default(),
            image_viewer: false,
            toolbar_size: 2,
            nav: crate::config::NavPrefs { list_font: 140, copy_conflict: 2, ..Default::default() },
            folder_sizes: true,
        };
        let mut w = SettingsWin::new(s);
        w.page = 13;
        w.reset_page();
        assert_eq!(w.s.nav.list_font, 100);
        assert_eq!(w.s.nav.copy_conflict, 2, "інші сторінки не чіпаються");
        assert_eq!(w.s.toolbar_size, 2);
        w.s = Settings::defaults(&w.s);
        assert_eq!(w.s.nav.copy_conflict, 0);
        assert_eq!(w.s.toolbar_size, 1);
        assert!(!w.s.folder_sizes && !w.s.hotkey);
        assert_eq!(w.s.custom.len(), 1, "власні кнопки лишаються");
    }
}
