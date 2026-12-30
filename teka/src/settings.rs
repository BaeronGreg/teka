//! The “Settings” window: theme and accent, toolbar buttons, custom command buttons, shortcuts, system options
//! (global shortcut, Explorer replacement, administrator).

use eframe::egui::{self, Color32, RichText, TextEdit};

use crate::system::CustomCmd;
use crate::theme::{Theme, ThemeKind, ACCENTS};

mod basic;
mod extra;
pub(crate) mod look;
pub mod reorder;

use look::{check, head, note, radio, say, sub};

/// Built-in toolbar buttons: (id, label).
pub const TOOLBAR: &[(&str, crate::i18n::TextKey)] = &[
    ("copy", k!("Копіювати ▾")),
    ("move", k!("Перемістити ▾")),
    ("rename", k!("Перейменувати")),
    ("newdir", k!("Нова тека")),
    ("delete", k!("Видалити ▾")),
    ("admin", k!("Адмін")),
    ("zip", k!("Архів ▾")),
    ("props", k!("Властивості")),
    ("slideshow", k!("Слайд-шоу")),
    ("search", k!("Пошук")),
    ("ftp", k!("FTP")),
    ("terminal", k!("Термінал")),
];

/// A name for a new button: they are told apart by it.
fn free_label(all: &[CustomCmd]) -> String {
    let name = crate::i18n::t("Нова кнопка");
    std::iter::once(name.to_string()).chain((2..).map(|k| format!("{name} {k}"))).find(|n| all.iter().all(|c| c.label != *n)).unwrap_or_default()
}

/// What the window has changed, over what is true now: other things may have been changed beside it meanwhile (a format of a folder, the
/// order of a menu), and “Apply” brought back their old state until 0.59.
pub fn over(now: &crate::config::NavPrefs, new: crate::config::NavPrefs, before: &crate::config::NavPrefs) -> crate::config::NavPrefs {
    let v = |n: &crate::config::NavPrefs| serde_json::to_value(n).ok();
    let (Some(serde_json::Value::Object(mut out)), Some(a), Some(b)) = (v(now), v(&new), v(before)) else { return new };
    for (k, x) in a.as_object().into_iter().flatten() {
        if b.get(k) != Some(x) {
            out.insert(k.clone(), x.clone());
        }
    }
    serde_json::from_value(serde_json::Value::Object(out)).unwrap_or(new)
}

/// Toolbar buttons in the given order: the saved order (only valid ids), then new built-in ones and custom buttons.
/// A custom button is “c:label”.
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
    /// Reassigned keys (id → combination); a missing id — the default.
    pub keys: std::collections::BTreeMap<String, String>,
    pub image_viewer: bool,
    pub toolbar_size: u8,
    pub nav: crate::config::NavPrefs,
    /// Count folder sizes automatically.
    pub folder_sizes: bool,
    /// Formats saved for folders (0.46.7): data, not settings — “Defaults” does not touch them.
    pub saved_formats: Vec<crate::format::SavedFormat>,
}

impl Settings {
    /// Factory values. Custom buttons and visit counters are data, not settings: they stay.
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
            saved_formats: keep.saved_formats.clone(),
        }
    }
}

/// The folder of settings backups (in the data folder). The name is constant, the same for all languages (before
/// 0.43 it was translated — after a change of the language the backups “got lost”); renames the old folder.
pub fn backup_dir() -> std::path::PathBuf {
    let own = BACKUP_OWN.lock().map(|s| s.clone()).unwrap_or_default();
    if !own.trim().is_empty() {
        return std::path::PathBuf::from(own.trim());
    }
    default_backup_dir()
}

/// An own backup folder (`NavPrefs::backup_dir`), set by `set_backup_dir`.
static BACKUP_OWN: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_backup_dir(d: &str) {
    if let Ok(mut s) = BACKUP_OWN.lock() {
        *s = d.to_string();
    }
}

/// The default backup folder is “Backups” next to the settings.
pub fn default_backup_dir() -> std::path::PathBuf {
    let dir = crate::config::path().with_file_name(BACKUP_DIR);
    if !dir.exists() {
        // (a translation may come from anybody: only a name, never a way to another folder)
        let plain = |n: &&str| std::path::Path::new(n).components().count() == 1 && !n.contains(['\\', '/', ':']) && !n.starts_with('.');
        for old in ["Резервні копії налаштувань", crate::i18n::t("Резервні копії налаштувань")].into_iter().filter(plain) {
            let o = dir.with_file_name(old);
            if o.is_dir() && std::fs::rename(&o, &dir).is_ok() {
                break;
            }
        }
    }
    dir
}

/// Name of the backup folder.
pub const BACKUP_DIR: &str = "Backups";

/// Copy teka.json into the backup folder; returns the path of the copy.
pub fn export_backup() -> Result<std::path::PathBuf, String> {
    export_named("teka-")
}

/// Start of the names of automatic backups (`auto_backup` removes only those).
pub const AUTO_PREFIX: &str = "teka-auto-";

fn export_named(prefix: &str) -> Result<std::path::PathBuf, String> {
    let dir = backup_dir();
    std::fs::create_dir_all(&dir).map_err(|e| crate::tr!("Не вдалося створити теку копій: {}", crate::model::io_err(&e)))?;
    // “YYYY-MM-DD_hh-mm-ss” — backups are ordered by name and do not overwrite one another
    let now = std::time::SystemTime::now();
    let sec = now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() % 60);
    let stamp = match crate::win::local_parts(now) {
        Some([y, m, d, h, mi]) => format!("{y}-{m:02}-{d:02}_{h:02}-{mi:02}-{sec:02}"),
        None => format!("{}", now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())),
    };
    let to = dir.join(format!("{prefix}{stamp}.json"));
    std::fs::write(&to, crate::backups::whole()?).map_err(|e| crate::tr!("Не вдалося зберегти копію: {}", crate::model::io_err(&e)))?;
    Ok(to)
}

/// Settings of automatic backups: on, once in how many days (0 — only before an update), how many to keep.
static AUTO: std::sync::Mutex<(bool, u32, u32)> = std::sync::Mutex::new((false, 1, 10));

pub fn set_auto_backup(on: bool, days: u32, keep: u32) {
    *AUTO.lock().unwrap_or_else(|e| e.into_inner()) = (on, days, keep);
}

/// A background thread: a check at start-up and then every hour — a Teka that runs for weeks in background mode
/// makes its backups in time too.
pub fn start_auto_backup() {
    std::thread::spawn(|| loop {
        let (on, days, keep) = *AUTO.lock().unwrap_or_else(|e| e.into_inner());
        if on && days > 0 {
            let _ = auto_backup(keep as usize, days, false);
        }
        std::thread::sleep(std::time::Duration::from_secs(3600));
    });
}

/// An automatic backup: if `force`, or the last automatic one is at least `days` days old (with a margin of 4 hours,
/// so that a daily backup does not drift by an hour every day). It makes no backup if the settings have not changed
/// since the last automatic one — otherwise new identical backups would push the old ones into the Recycle Bin. Then
/// it keeps the `keep` newest automatic backups, older ones go to the Recycle Bin. Manual backups are left alone.
pub fn auto_backup(keep: usize, days: u32, force: bool) -> Result<Option<std::path::PathBuf>, String> {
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
    let last = autos().into_iter().next();
    let due = days.max(1) as u64 * 24 * 3600 - 4 * 3600;
    let fresh = last.as_ref().is_some_and(|(t, _)| t.elapsed().is_ok_and(|d| d.as_secs() < due));
    let same = last.as_ref().is_some_and(|(_, p)| crate::backups::same_as_now(p));
    let made = if (force || !fresh) && !same { Some(export_named(AUTO_PREFIX)?) } else { None };
    let old: Vec<std::path::PathBuf> = autos().into_iter().skip(keep.max(1)).map(|x| x.1).collect();
    if !old.is_empty() {
        let _ = crate::win::recycle_quiet(&old);
    }
    Ok(made)
}

pub enum SettingsOut {
    /// The settings were changed (apply and save).
    /// What it says now, and what it said before the change.
    Changed(Box<(Settings, Settings)>),
    Close,
    ExplorerReplace(bool),
    /// Register Teka for archives and open “Default apps”.
    ArchiveApps,
    WinE(bool),
    RestartAdmin,
    /// Save a backup of the settings.
    Export,
    /// Open the “Settings backups” window.
    OpenBackups,
}

pub struct SettingsWin {
    s: Settings,
    pub page: u8,
    explorer: bool,
    win_e: bool,
    pub hotkey_error: Option<String>,
    /// A key press is expected for: a command id or “custom:N”.
    capture: Option<String>,
    /// The command selected on the page “Keys”.
    key_sel: Option<String>,
    /// Chosen folders in the list of saved formats, and the row a choice with Shift begins at.
    fmt_sel: std::collections::HashSet<String>,
    fmt_at: usize,
    key_filter: String,
    /// The applied values (changes take effect only after “Apply” or “OK”).
    applied: Settings,
    /// Searching for a category.
    search: String,
    /// Labels of the options of every page — for the search (collected on the first search, `index`).
    index: Vec<(u8, Vec<String>)>,
    index_lang: &'static str,
    /// Groups expanded on the left — as many as wanted (the current one can be collapsed too).
    open_groups: std::collections::BTreeSet<crate::i18n::TextKey>,
    last_page: u8,
    /// Installed archivers (name, program).
    archivers: Vec<(&'static str, std::path::PathBuf)>,
    /// There is a 7z.exe for the rare kinds of archives.
    seven: bool,
    /// “OK” was pressed: the main window closes the settings after applying.
    pub close_after: bool,
    /// A message about saving or opening a theme file.
    theme_msg: String,
    /// “Own translation”: what is typed for a new file.
    own_lang: extra::OwnLang,
    /// “Encryption of backups”: the password being typed (None — the fields are closed) and what came of it.
    lock: Option<crate::backupwin::PassForm>,
    /// “Switch off” has been pressed once, and it has been said what that means for the old backups.
    lock_off: bool,
    lock_msg: Option<(String, bool)>,
    lock_on: bool,
    /// Backups without a password in the folder, and the work of giving them one.
    lock_open: Vec<std::path::PathBuf>,
    lock_read: Option<crate::win::Late<Vec<std::path::PathBuf>>>,
    lock_job: Option<std::sync::Arc<std::sync::Mutex<Option<(usize, Option<String>)>>>>,
}

/// Settings pages grouped by topic: (group, name, search words, page number).
const CATS: &[(crate::i18n::TextKey, crate::i18n::TextKey, crate::i18n::TextKey, u8)] = &[
    (k!("Інтерфейс"), k!("Теми й акцент"), k!("тема темна світла акцент колір кольори"), 0),
    (k!("Інтерфейс"), k!("Мова й масштаб"), k!("мова language масштаб розмір шрифт збільшити зменшити"), 6),
    (k!("Інтерфейс"), k!("Шрифт списку"), k!("шрифт розмір моноширинний список текст"), 13),
    (k!("Інтерфейс"), k!("Анімації й розташування"), k!("анімація тривалість одна над одною вертикально вкладки зверху знизу смуга стос стоси два рівні закрити хрестик плюс нова мерехтіння миготіння gdi opengl nvidia g-sync вивід вікна"), 12),
    (k!("Список файлів"), k!("Відображення"), k!("power виділення кнопки дисків прапорці підказки повільний клік перейменування значок клік відкрити розгорнути цей пк диски відсотки глобальні фільтри приховати контекстне меню правий клік"), 7),
    (k!("Список файлів"), k!("Розміри тек"), k!("розмір розміри тек обчислювати автоматично мережа флешка"), 15),
    (k!("Список файлів"), k!("Формати тек"), k!("формат сортування стовпці ширини закріпити зберегти теку тека запам'ятати вигляд"), 27),
    (k!("Список файлів"), k!("Типи файлів"), k!("типи файлів розширення програма відкривати подвійний клік підказка file types"), 19),
    (k!("Список файлів"), k!("Контекстне меню"), k!("контекстне меню правий клік пункти сховати порядок переставити"), 24),
    (k!("Список файлів"), k!("Мітки"), k!("мітка мітки колір назва назви кружечок фільтр свої власні визначення"), 8),
    (k!("Запуск і навігація"), k!("Додому, запуск, вкладки"), k!("додому домашня кнопка запуск старт нова вкладка"), 4),
    (k!("Запуск і навігація"), k!("Дерево тек"), k!("дерево розгортати шлях згортати цей пк значок клік гілка розділи порядок сховати бібліотеки"), 9),
    (k!("Запуск і навігація"), k!("Індекс файлів для пошуку"), k!("індекс індексація індексувати пошук миттєвий швидкий everything диски назви файлів"), 26),
    (k!("Операції з файлами"), k!("Копіювання"), k!("копіювання переміщення заміна конфлікт існує замінити пропустити лише читання атрибут швидкість потоки кеш вікно прогрес хід"), 16),
    (k!("Операції з файлами"), k!("Видалення й архіви"), k!("кошик видалення підтвердження архіви zip 7z копіювання переміщення питати"), 10),
    (k!("Переглядач"), k!("Фото й документи"), k!("переглядач фото зображення документи pdf markdown office word excel формати розширення програма відкривати фон шахівка поверх накладка f10"), 11),
    (k!("Переглядач"), k!("Більше мініатюр"), k!("зовнішні декодери декодер плагін відео кадр gimp illustrator coreldraw формат мініатюри imagemagick ffmpeg inkscape heic відео"), 23),
    (k!("Панелі інструментів"), k!("Кнопки панелі"), k!("кнопки панель інструментів порядок розмір"), 1),
    (k!("Панелі інструментів"), k!("Власні панелі й меню"), k!("панелі інструментів плаваюча ліворуч знизу меню команди кнопки власні"), 21),
    (k!("Панелі інструментів"), k!("Клавіші"), k!("гарячі клавіші поєднання перепризначити"), 3),
    (k!("Система"), k!("Windows і фоновий режим"), k!("ctrl+alt+e глобальна клавіша провідник заміна адміністратор фон трей автозапуск windows робочий стіл"), 5),
    (k!("Система"), k!("Скидання й резервна копія"), k!("скинути заводські типові резервна копія експорт імпорт відновити флешка портативна backup"), 17),
    (k!("Додатково"), k!("Власні кнопки й сценарії"), k!("власні кнопки програма аргументи сценарій скрипт меню"), 2),
    (k!("Додатково"), k!("Події (сценарії Rhai)"), k!("події сценарій rhai запуск вхід у теку автоматично виділення операція вкладка нові файли"), 22),
    (k!("Додатково"), k!("Власні стовпці"), k!("власні стовпці вираз формула evaluator regex обчислення стовпець"), 20),
    (k!("Додатково"), k!("Псевдоніми тек"), k!("псевдонім псевдоніми alias коротка назва тека шлях"), 18),
    (k!("Додатково"), k!("Хмарні сховища"), k!("хмара хмарні google drive onedrive dropbox oauth ідентифікатор клієнта вхід"), 25),
    (k!("Додатково"), k!("Інші програми й помічники"), k!("mcp api json командний рядок команди скрипт автоматизація помічник ші claude autohotkey керування ззовні"), 28),
];

/// The page with the language.
const LANG_PAGE: u8 = 6;

/// The name of a page. The one with the language says “Language” too when Teka speaks another language than Windows: who cannot
/// read it finds the way back.
fn page_name(c: &(crate::i18n::TextKey, crate::i18n::TextKey, crate::i18n::TextKey, u8)) -> String {
    let (code, name) = (crate::i18n::code(), c.1.t());
    if c.3 == LANG_PAGE && code != "en" && code != crate::i18n::system_lang() { format!("{name} (Language)") } else { name.to_string() }
}

/// Page groups and their icons (the order is as in `CATS`).
const GROUPS: &[(crate::i18n::TextKey, &str)] = &[
    (k!("Інтерфейс"), "palette"),
    (k!("Список файлів"), "list"),
    (k!("Запуск і навігація"), "house"),
    (k!("Операції з файлами"), "copy"),
    (k!("Переглядач"), "image"),
    (k!("Панелі інструментів"), "panels-top-left"),
    (k!("Система"), "monitor"),
    (k!("Додатково"), "square-terminal"),
];

impl SettingsWin {
    pub fn new(s: Settings) -> Self {
        SettingsWin {
            own_lang: Default::default(),
            lock: None,
            lock_off: false,
            lock_msg: crate::seal::kept().err().map(|e| (e, false)),
            lock_on: crate::seal::is_on(),
            lock_open: Vec::new(),
            lock_read: crate::seal::is_on().then(basic::read_open),
            lock_job: None,
            applied: s.clone(),
            s,
            page: 0,
            explorer: crate::system::explorer_replaced(),
            win_e: crate::system::win_e_replaced(),
            hotkey_error: None,
            capture: None,
            key_sel: None,
            fmt_sel: Default::default(),
            fmt_at: 0,
            key_filter: String::new(),
            search: String::new(),
            index: Vec::new(),
            index_lang: "",
            open_groups: Default::default(),
            last_page: u8::MAX,
            archivers: crate::archive::archivers(),
            seven: crate::archive::seven_available(),
            theme_msg: String::new(),
            close_after: false,
        }
    }


    /// Restore the defaults of the current page only.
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
                n.empty_dbl_up = dn.empty_dbl_up;
                n.list_icon_click = dn.list_icon_click;
                n.pc_expand = dn.pc_expand;
                n.bar_percent = dn.bar_percent;
                n.menu_full = dn.menu_full;
                n.power_select = dn.power_select;
                n.drive_buttons = dn.drive_buttons;
                n.hide_patterns = dn.hide_patterns.clone();
            }
            8 => {
                n.label_style = dn.label_style;
                n.label_ads = dn.label_ads;
                n.label_defs = dn.label_defs.clone();
            }
            9 => {
                n.tree_follow = dn.tree_follow;
                n.tree_collapse_pc = dn.tree_collapse_pc;
                n.tree_icon_expand = dn.tree_icon_expand;
                n.tree_net_servers = dn.tree_net_servers;
                n.tree_layout = dn.tree_layout.clone();
            }
            10 => {
                n.confirm_recycle = dn.confirm_recycle;
                n.confirm_ops = dn.confirm_ops;
                n.archives_as_folders = dn.archives_as_folders;
                n.archive_app = dn.archive_app.clone();
            }
            11 => {
                s.image_viewer = d.image_viewer;
                n.view_docs = dn.view_docs;
                n.doc_windows = dn.doc_windows.clone();
                n.doc_handler = dn.doc_handler.clone();
                n.ext_teka = dn.ext_teka.clone();
                n.ext_windows = dn.ext_windows.clone();
                n.viewer_bg = dn.viewer_bg;
                n.viewer_top = dn.viewer_top;
                n.viewer_info = dn.viewer_info;
                n.viewer_fixed = dn.viewer_fixed;
                n.doc_dark = dn.doc_dark;
            }
            12 => {
                n.animations = dn.animations;
                n.gdi_output = dn.gdi_output;
                n.anim_ms = dn.anim_ms;
                n.vertical = dn.vertical;
                n.tabs_top = dn.tabs_top;
                n.tab_stacks = dn.tab_stacks;
                n.tab_close_btn = dn.tab_close_btn;
                n.tab_plus_near = dn.tab_plus_near;
            }
            13 => {
                n.list_font = dn.list_font;
                n.list_mono = dn.list_mono;
                n.list_bright = dn.list_bright;
            }
            27 => n.fmt_carry = dn.fmt_carry,
            28 => {
                n.remote_api = dn.remote_api;
                n.remote_mcp = dn.remote_mcp;
                n.remote_write = dn.remote_write;
                n.remote_ask = dn.remote_ask;
            }
            15 => {
                s.folder_sizes = d.folder_sizes;
                n.sizes_local = dn.sizes_local;
                n.hover_size = dn.hover_size;
            }
            18 => n.aliases = dn.aliases.clone(),
            25 => {
                n.cloud_gdrive = dn.cloud_gdrive.clone();
                n.cloud_gdrive_secret = dn.cloud_gdrive_secret.clone();
                n.cloud_onedrive = dn.cloud_onedrive.clone();
                n.cloud_dropbox = dn.cloud_dropbox.clone();
            }
            26 => {
                n.use_everything = dn.use_everything;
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
                n.copy_unbuffered = dn.copy_unbuffered;
                n.copy_threads = dn.copy_threads;
                n.copy_progress = dn.copy_progress;
            }
            _ => {}
        }
        self.s.nav = nav;
    }

    /// Escape is for a key being chosen, or something has been changed and not applied: then only a button closes.
    pub fn takes_escape(&self) -> bool {
        self.capture.is_some() || self.s != self.applied
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<SettingsOut> {
        let mut out = None;
        let mut open = true;
        // capturing a key combination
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
        self.page_changed();
        let screen = ctx.content_rect();
        let size = egui::vec2(1000.0, 720.0).min(screen.size() - egui::vec2(40.0, 70.0));
        // for the check of all settings: whole pages without scrolling
        #[cfg(debug_assertions)]
        let size = if std::env::var_os("TEKA_TALL").is_some() { egui::vec2(1000.0, screen.height() - 70.0) } else { size };
        egui::Window::new(crate::i18n::t("Налаштування — Тека"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .min_size([640.0, 380.0])
            .default_size(size)
            .default_pos(screen.center() - size / 2.0)
            // the panels inside have margins of their own
            .frame(egui::Frame::window(&ctx.global_style()).inner_margin(6))
            .show(ctx, |ui| {
            let dirty = self.s != self.applied;
            egui::Panel::bottom("prefs-bottom").show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    crate::app::dialog_style(ui);
                    if ![2, 5, 17].contains(&self.page) && ui.add(crate::menuicons::gbutton(ui, k!("↺ Типові для сторінки")).min_size(egui::vec2(0.0, 28.0))).on_hover_text(crate::i18n::t("Повернути заводські значення лише цієї сторінки (діє після «Застосувати»)")).clicked() {
                        self.reset_page();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let size = egui::vec2(104.0, 28.0);
                        if ui.add_enabled(dirty, egui::Button::new(crate::i18n::t("Застосувати")).min_size(size)).clicked() {
                            let before = std::mem::replace(&mut self.applied, self.s.clone());
                            out = Some(SettingsOut::Changed(Box::new((self.s.clone(), before))));
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Скасувати")).min_size(size)).clicked() {
                            out = Some(SettingsOut::Close);
                        }
                        if ui.add(crate::app::main_button("OK").min_size(size)).clicked() {
                            self.close_after = true;
                            out = Some(if dirty { SettingsOut::Changed(Box::new((self.s.clone(), self.applied.clone()))) } else { SettingsOut::Close });
                        }
                    });
                });
            });
            // on the left: the search and the page groups
            egui::Panel::left("prefs-cats").resizable(false).exact_size(320.0).show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    if let Some(im) = crate::menuicons::gimage(ui.ctx(), "🔍", pl.dim, 16.0) {
                        ui.add(im);
                    }
                    let clear = !self.search.is_empty();
                    let w = ui.available_width() - if clear { 34.0 } else { 8.0 };
                    ui.add(TextEdit::singleline(&mut self.search).hint_text(crate::i18n::t("Пошук у налаштуваннях")).desired_width(w));
                    if clear && ui.add(crate::menuicons::gbutton(ui, k!("✕")).small()).clicked() {
                        self.search.clear();
                    }
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().id_salt("prefs-cats-scroll").auto_shrink([false; 2]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.search.trim().is_empty() {
                        self.groups(ui);
                    } else {
                        self.results(ui);
                    }
                });
            });
            egui::CentralPanel::default().frame(egui::Frame::default().inner_margin(egui::Margin { left: 12, ..Default::default() })).show(ui, |ui| {
                let cat = CATS.iter().find(|c| c.3 == self.page).unwrap_or(&CATS[0]);
                ui.label(RichText::new(cat.0.t()).size(12.5).color(pl.accent));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(cat.1.t()).size(21.0).color(pl.text));
                    let about = look::about(cat.1.t());
                    if !about.is_empty() {
                        crate::app::help_mark(ui, &about);
                    }
                });
                ui.add_space(6.0);
                // the page gets the room that is left and cannot ask for more: a row wider by a point made the window grow frame by
                // frame, and it stayed so on the other pages
                let room = ui.available_rect_before_wrap();
                ui.advance_cursor_after_rect(room);
                let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(room));
                ui.shrink_clip_rect(room);
                egui::ScrollArea::vertical().id_salt(("prefs-page", self.page)).auto_shrink([false; 2]).show(ui, |ui| {
                    let m = look::PAD as i8;
                    egui::Frame::default().inner_margin(egui::Margin { left: m, right: m + 10, top: 0, bottom: 0 }).show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(look::MAX_WIDTH));
                        ui.set_min_width(ui.available_width());
                        look::begin(ui, cat.1.t(), &self.search.trim().to_lowercase());
                        self.page_ui(ui, &mut out);
                        look::end(ui);
                    });
                });
            });
        });
        if !open {
            out = Some(SettingsOut::Close);
        }
        out
    }

    /// The page changed (a click, the search or opening from another place of the program) — expand its group.
    fn page_changed(&mut self) {
        if self.page != self.last_page {
            self.last_page = self.page;
            self.open_groups.extend(CATS.iter().find(|c| c.3 == self.page).map(|c| c.0));
        }
    }

    /// Groups on the left; each one expands and collapses separately.
    fn groups(&mut self, ui: &mut egui::Ui) {
        for (group, icon) in GROUPS {
            let open = self.open_groups.contains(group);
            let here = !open && CATS.iter().any(|c| c.0 == *group && c.3 == self.page);
            if look::nav_row(ui, Some(*icon), group.t(), here, true, 0.0, Some(open)).clicked() {
                if open {
                    self.open_groups.remove(group);
                } else {
                    self.open_groups.insert(*group);
                }
            }
            if open {
                for c in CATS.iter().filter(|c| c.0 == *group) {
                    let r = look::nav_row(ui, None, &page_name(c), self.page == c.3, false, 25.0, None);
                    if let Some(t) = crate::menuicons::icon_color(ui.ctx(), "globe", crate::theme::pal().accent).filter(|_| c.3 == LANG_PAGE) {
                        let at = egui::Rect::from_center_size(egui::pos2(r.rect.right() - 14.0, r.rect.center().y), egui::Vec2::splat(15.0));
                        ui.painter().image(t, at, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                    if r.clicked() {
                        self.page = c.3;
                    }
                }
                ui.add_space(6.0);
            }
        }
    }

    /// Search results: pages, and under them — options whose label contains this text.
    fn results(&mut self, ui: &mut egui::Ui) {
        self.build_index(ui);
        let q = self.search.trim().to_lowercase();
        let mut any = false;
        for c in CATS {
            let name = c.1.t();
            let opts: Vec<String> = self.index.iter().filter(|x| x.0 == c.3).flat_map(|x| &x.1).filter(|t| t.to_lowercase().contains(&q) && *t != name).take(4).cloned().collect();
            if opts.is_empty() && ![name, c.0.t(), c.2.t()].iter().any(|t| t.to_lowercase().contains(&q)) {
                continue;
            }
            any = true;
            let icon = GROUPS.iter().find(|g| g.0 == c.0).map(|g| g.1);
            if look::nav_row(ui, icon, name, self.page == c.3, true, 0.0, None).clicked() {
                self.page = c.3;
            }
            for o in opts {
                let r = ui.horizontal(|ui| {
                    ui.add_space(33.0);
                    ui.add(egui::Label::new(RichText::new(&o).size(12.5).color(crate::theme::pal().dim)).truncate().selectable(false).sense(egui::Sense::click()))
                });
                if r.inner.on_hover_text(o).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.page = c.3;
                }
            }
            ui.add_space(4.0);
        }
        if !any {
            ui.add_space(8.0);
            ui.vertical_centered(|ui| ui.weak(crate::i18n::t("Нічого не знайдено")));
        }
    }

    /// Collect the option labels: draw every page invisibly, on a copy of the settings.
    fn build_index(&mut self, ui: &mut egui::Ui) {
        if !self.index.is_empty() && self.index_lang == crate::i18n::code() {
            return;
        }
        let (page, saved) = (self.page, self.s.clone());
        self.index = CATS
            .iter()
            .map(|c| {
                self.page = c.3;
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("prefs-index", c.3)).max_rect(egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(800.0, 4000.0))).invisible());
                (c.3, look::record(|| {
                    look::begin(&mut child, "", "");
                    self.page_ui(&mut child, &mut None);
                    look::end(&mut child);
                }))
            })
            .collect();
        self.index_lang = crate::i18n::code();
        self.page = page;
        self.s = saved;
    }

    /// The custom theme editor: base, colours (colour picker buttons), theme files.
    fn custom_theme_ui(&mut self, ui: &mut egui::Ui) {
        use crate::theme::{custom_base, palette_of, CustomTheme, KEYS};
        head(ui, crate::i18n::t("Власна тема"));
        // saved themes: a click takes the theme, the button removes the one in use
        if !self.s.theme.saved.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::i18n::t("Збережені:"));
                let mut take = None;
                let (mut del, mut now) = (None, None);
                for (i, c) in self.s.theme.saved.iter().enumerate() {
                    let on = c.name == self.s.theme.custom.name && c.colors == self.s.theme.custom.colors && c.base == self.s.theme.custom.base;
                    let name = if c.name.trim().is_empty() { crate::i18n::t("Без назви").to_string() } else { c.name.clone() };
                    if ui.selectable_label(on, name).clicked() {
                        take = Some(i);
                    }
                    if on {
                        now = Some(i);
                    }
                }
                let b = crate::menuicons::gbutton(ui, k!("🗑 Прибрати"));
                if ui.add_enabled(now.is_some(), b).on_hover_text(crate::i18n::t("Прибрати зі збережених")).on_disabled_hover_text(crate::i18n::t("Клацніть збережену тему")).clicked() {
                    del = now;
                }
                if let Some(i) = take {
                    let c = self.s.theme.saved[i].clone();
                    if let Some(a) = c.accent {
                        self.s.theme.accent = a;
                    }
                    self.s.theme.custom = CustomTheme { accent: None, ..c };
                }
                if let Some(i) = del {
                    self.s.theme.saved.remove(i);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Назва:"));
            ui.add(egui::TextEdit::singleline(&mut self.s.theme.custom.name).desired_width(200.0));
            if ui.button(crate::i18n::t("Зберегти тему")).on_hover_text(crate::i18n::t("Додати до збережених (тема з такою ж назвою замінюється)")).clicked() {
                let name = self.s.theme.custom.name.trim().to_string();
                let c = CustomTheme { name: name.clone(), accent: Some(self.s.theme.accent), ..self.s.theme.custom.clone() };
                match self.s.theme.saved.iter_mut().find(|x| x.name.trim() == name) {
                    Some(x) => *x = c,
                    None => self.s.theme.saved.push(c),
                }
                self.theme_msg = crate::i18n::t("Тему збережено. Вона лишиться в списку, навіть якщо змінити кольори далі.").to_string();
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Почати з теми:"));
            for (k, n) in [(ThemeKind::Dark, k!("Темна")), (ThemeKind::Light, k!("Світла")), (ThemeKind::Oled, k!("Чорна (OLED)"))] {
                let on = custom_base(self.s.theme.custom.base) == k && self.s.theme.custom.colors.is_empty();
                if ui.selectable_label(on, n.t()).on_hover_text(crate::i18n::t("Скинути всі кольори до цієї теми")).clicked() {
                    self.s.theme.custom.base = k;
                    self.s.theme.custom.colors.clear();
                }
            }
        });
        // a whole theme from one colour: pick it, then "Dark" or "Light" (0.49.2)
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Тема з одного кольору:"));
            let id = ui.scope_id().with("one_color_theme");
            let mut c: [u8; 3] = ui.data_mut(|d| *d.get_temp_mut_or(id, self.s.theme.accent));
            if ui.color_edit_button_srgb(&mut c).changed() {
                ui.data_mut(|d| d.insert_temp(id, c));
            }
            for (light, n) in [(false, k!("Темна")), (true, k!("Світла"))] {
                if ui.button(n.t()).on_hover_text(crate::i18n::t("Колір стане акцентом, а тло, панелі й текст — відтінками того ж тону. Решту кольорів можна змінити потім.")).clicked() {
                    let (base, acc, colors) = crate::theme::from_one_color(c, light);
                    self.s.theme.custom.base = base;
                    self.s.theme.accent = acc;
                    self.s.theme.custom.colors = colors;
                }
            }
        });
        note(ui, crate::i18n::t("Кольори застосовуються кнопкою «Застосувати» чи «OK». Змінені кольори позначено ●; правий клік по кольору повертає колір основи."));
        let p = palette_of(&self.s.theme);
        look::grid(ui, egui::Grid::new("custom_theme").num_columns(4).spacing([18.0, 6.0]), |ui| {
            for (i, (k, n)) in KEYS.iter().enumerate() {
                let Some(c) = p.get(k) else { continue };
                let mut a = [c.r(), c.g(), c.b()];
                let changed = self.s.theme.custom.colors.contains_key(*k);
                ui.horizontal(|ui| {
                    let r = ui.color_edit_button_srgb(&mut a);
                    if r.changed() {
                        self.s.theme.custom.colors.insert(k.to_string(), a);
                    }
                    if r.secondary_clicked() {
                        self.s.theme.custom.colors.remove(*k);
                    }
                    let t = if changed { format!("● {}", n.t()) } else { n.t().to_string() };
                    ui.label(t);
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        // panel background photos
        sub(ui, crate::i18n::t("Фонові фото панелей"));
        let b = &mut self.s.theme.custom.backdrop;
        ui.horizontal(|ui| {
            radio(ui, &mut b.mode, 0, crate::i18n::t("Немає"));
            radio(ui, &mut b.mode, 1, crate::i18n::t("Одне фото на обидві панелі"));
            radio(ui, &mut b.mode, 2, crate::i18n::t("Різні для лівої й правої"));
        });
        if b.mode > 0 {
            let rows: &[(crate::i18n::TextKey, bool)] = if b.mode == 1 { &[(k!("Фото:"), false)] } else { &[(k!("Ліва панель:"), false), (k!("Права панель:"), true)] };
            for (label, right) in rows {
                ui.horizontal(|ui| {
                    ui.label(label.t());
                    let v = if *right { &mut b.right } else { &mut b.left };
                    ui.add(egui::TextEdit::singleline(v).desired_width(340.0).hint_text(crate::i18n::t("шлях до фото")));
                    if ui.button(crate::i18n::t("Вибрати…")).clicked() {
                        let flt = [(crate::i18n::t("Зображення"), "*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.avif")];
                        if let Some(p) = crate::win::open_file_dialog(crate::i18n::t("Фонове фото"), None, &flt) {
                            *v = p.display().to_string();
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label(crate::i18n::t("Наскільки видно фото:"));
                ui.add(egui::Slider::new(&mut b.visible, 0.05..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            });
            note(ui, crate::i18n::t("Фото лежить під списком файлів; що менше видно, то легше читати назви. Зміни діють після «Застосувати»."));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(crate::i18n::t("Експортувати у файл…")).clicked() {
                let name = if self.s.theme.custom.name.trim().is_empty() { "theme".to_string() } else { self.s.theme.custom.name.trim().to_string() };
                let flt = [(crate::i18n::t("Тема «Теки»"), "*.json")];
                if let Some(p) = crate::win::save_file_dialog(crate::i18n::t("Зберегти тему"), &format!("{name}.json"), None, &flt, "json") {
                    if let Err(e) = std::fs::write(&p, crate::theme::to_file(&self.s.theme)) {
                        self.theme_msg = crate::tr!("Не вдалося зберегти: {}", crate::model::io_err(&e));
                    } else {
                        self.theme_msg = crate::tr!("Збережено: {}", p.display());
                    }
                }
            }
            if ui.button(crate::i18n::t("Імпортувати з файлу…")).clicked() {
                let flt = [(crate::i18n::t("Тема «Теки»"), "*.json")];
                if let Some(p) = crate::win::open_file_dialog(crate::i18n::t("Відкрити тему"), None, &flt) {
                    match std::fs::read_to_string(&p).ok().and_then(|s| crate::theme::from_file(&s)) {
                        Some((c, accent)) => {
                            // an imported theme goes to the saved ones at once too
                            let mut c = c;
                            let mut saved = CustomTheme { accent: accent.or(Some(self.s.theme.accent)), ..c.clone() };
                            // another one of this name stays
                            let all = &mut self.s.theme.saved;
                            if !all.contains(&saved) {
                                let name = c.name.trim().to_string();
                                if let Some(n) = std::iter::once(name.clone()).chain((2..).map(|k| format!("{name} ({k})"))).find(|n| all.iter().all(|x| x.name.trim() != n)) {
                                    c.name = n.clone();
                                    saved.name = n;
                                }
                                all.push(saved);
                            }
                            self.s.theme.custom = c;
                            if let Some(a) = accent {
                                self.s.theme.accent = a;
                            }
                            self.theme_msg = crate::tr!("Відкрито: {}", p.display());
                        }
                        None => self.theme_msg = crate::i18n::t("Це не файл теми «Теки».").to_string(),
                    }
                }
            }
        });
        if !self.theme_msg.is_empty() {
            say(ui, &self.theme_msg);
        }
    }

    /// Content of the page `self.page`.
    fn page_ui(&mut self, ui: &mut egui::Ui, out: &mut Option<SettingsOut>) {
        match self.page {
            0 => {
                head(ui, crate::i18n::t("Тема оформлення"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let fill = |k: ThemeKind, t: &crate::theme::Theme| crate::theme::palette_of(&crate::theme::Theme { kind: k, ..t.clone() }).list_bg;
                    for (k, n) in [(ThemeKind::Dark, k!("Темна")), (ThemeKind::Light, k!("Світла")), (ThemeKind::System, k!("Як у Windows")), (ThemeKind::Oled, k!("Чорна (OLED)")), (ThemeKind::Custom, k!("Власна"))] {
                        let f = fill(k, &self.s.theme);
                        look::theme_radio(ui, &mut self.s.theme.kind, k, n.t(), f);
                    }
                });
                if self.s.theme.kind == ThemeKind::Custom {
                    self.custom_theme_ui(ui);
                }
                head(ui, crate::i18n::t("Колір акценту"));
                ui.horizontal_wrapped(|ui| {
                    for (n, c) in ACCENTS {
                        let col = Color32::from_rgb(c[0], c[1], c[2]);
                        if look::swatch(ui, col, n.t(), self.s.theme.accent == c).clicked() {
                            self.s.theme.accent = c;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Власний:"));
                    ui.color_edit_button_srgb(&mut self.s.theme.accent);
                });
                head(ui, crate::i18n::t("Меню"));
                crate::app::check_help(ui, &mut self.s.theme.win_menus, crate::i18n::t("Меню Windows у кольорах теми"), crate::i18n::t("Меню правої кнопки у списку файлів і меню значка біля годинника малює сама Windows — сірими або світлими. З цією галочкою вони мають ті самі кольори, що й меню «Теки». У власній темі їхнє тло — «Тло діалогів і меню»."));
            }
            1 => {
                head(ui, crate::i18n::t("Розмір кнопок"));
                ui.horizontal(|ui| {
                    radio(ui, &mut self.s.toolbar_size, 0, crate::i18n::t("Компактні"));
                    radio(ui, &mut self.s.toolbar_size, 1, crate::i18n::t("Звичайні"));
                    radio(ui, &mut self.s.toolbar_size, 2, crate::i18n::t("Великі"));
                });
                ui.add_space(8.0);
                note(ui, crate::i18n::t("Галочка показує кнопку на панелі. Порядок змінюється перетягуванням за значок ліворуч або кнопками під списком (спершу клацніть пункт)."));
                ui.add_space(4.0);
                let mut items = toolbar_items(&self.s.toolbar_order, &self.s.custom);
                let was = ui.spacing().clone();
                look::list(ui);
                for (i, id) in items.iter().enumerate() {
                    let label = match id.strip_prefix("c:") {
                        Some(l) => crate::tr!("{l}  (власна)", l),
                        None => TOOLBAR.iter().find(|t| t.0 == id).map(|t| t.1.t().to_string()).unwrap_or_default(),
                    };
                    let row = ui.horizontal(|ui| {
                        reorder::grip(ui, "toolbar", i, id);
                        let mut on = !self.s.toolbar_hidden.iter().any(|h| h == id);
                        // with the 6 inside the row: 8 from the box to the name
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let ch = check(ui, &mut on, "").on_hover_text(crate::i18n::t("Показувати на панелі інструментів"));
                        ui.spacing_mut().item_spacing.x = 0.0;
                        reorder::row(ui, PREFS, "toolbar", id, shown_text(&label, on), true);
                        if ch.changed() {
                            if on {
                                self.s.toolbar_hidden.retain(|h| h != id);
                            } else {
                                self.s.toolbar_hidden.push(id.clone());
                            }
                        }
                    });
                    reorder::target(ui, PREFS, "toolbar", i, row.response.rect.y_range());
                }
                *ui.spacing_mut() = was;
                if let Some(m) = reorder::moved(ui, PREFS, "toolbar", &items, 0) {
                    reorder::shift(&mut items, m);
                    self.s.toolbar_order = items;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    reorder::buttons(ui, PREFS, "toolbar", false);
                    if ui.button(crate::i18n::t("Типовий порядок")).clicked() {
                        self.s.toolbar_order.clear();
                    }
                });
            }
            2 => {
                note(ui, crate::i18n::t("Кнопки, що запускають програми. У аргументах можна писати:"));
                note(ui, crate::i18n::t("{path} — вибрані файли (у лапках) · {name} — назва першого · {dir} — поточна тека"));
                note(ui, crate::i18n::t("Сценарій: «Програма» з «@» — команди по рядку: @go шлях · @newtab · @pane other · @select *.jpg · @copyto {other} · @moveto · @filter · @run програма · @status · @refresh та інші команди з «Клавіш»"));
                egui::CollapsingHeader::new(RichText::new(crate::i18n::t("Сценарії Rhai (повноцінна мова) — довідка")).small()).id_salt("rhai-help").show(ui, |ui| {
                    ui.label(RichText::new(crate::rhaiscript::HELP.t()).small().color(crate::theme::pal().dim));
                });
                ui.add_space(4.0);
                let mut picks = look::Picks::load(ui, "custom", self.s.custom.len());
                let names = look::names_width(ui, &[k!("Назва:"), k!("Програма:"), k!("Сценарій:"), k!("Аргументи:"), k!("Клавіша:"), k!("Показувати:")]);
                picks.all_line(ui);
                for (i, c) in self.s.custom.iter_mut().enumerate() {
                    look::card(ui, &mut picks, i, |ui| {
                        look::field(ui, names, k!("Назва:"), |ui, w| {
                            ui.add_sized([w, 28.0], TextEdit::singleline(&mut c.label));
                        });
                        if crate::script::is_script(&c.program) || crate::rhaiscript::is_rhai(&c.program) {
                            look::field(ui, names, k!("Сценарій:"), |ui, w| {
                                let rows = c.program.lines().count().clamp(2, 10);
                                ui.add(TextEdit::multiline(&mut c.program).desired_width(w).desired_rows(rows).code_editor());
                            });
                        } else {
                            look::field(ui, names, k!("Програма:"), |ui, w| {
                                look::path_field(ui, &mut c.program, w, "notepad.exe", false);
                            });
                            look::field(ui, names, k!("Аргументи:"), |ui, w| {
                                ui.add_sized([w, 28.0], TextEdit::singleline(&mut c.args).hint_text("{path}"));
                            });
                        }
                        look::field(ui, names, k!("Клавіша:"), |ui, _| {
                            let id = format!("custom:{i}");
                            let txt = if self.capture.as_deref() == Some(id.as_str()) {
                                crate::i18n::t("натисніть…").to_string()
                            } else if c.key.is_empty() {
                                "—".to_string()
                            } else {
                                crate::keys::display(&c.key)
                            };
                            let r = ui.add(egui::Button::new(txt).min_size(egui::vec2(160.0, 28.0))).on_hover_text(crate::i18n::t("Клік — задати клавішу; правий клік — прибрати"));
                            if r.clicked() {
                                self.capture = Some(id);
                            } else if r.secondary_clicked() {
                                c.key.clear();
                            }
                        });
                        look::field(ui, names, k!("Показувати:"), |ui, _| {
                            let mut bar = !c.hide_bar;
                            if check(ui, &mut bar, crate::i18n::t("на панелі")).on_hover_text(crate::i18n::t("Показувати на панелі інструментів")).changed() {
                                c.hide_bar = !bar;
                            }
                            check(ui, &mut c.in_menu, crate::i18n::t("у меню «Інструменти»"));
                            check(ui, &mut c.in_ctx, crate::i18n::t("у меню правої кнопки")).on_hover_text(crate::i18n::t("Показувати в контекстному меню (правий клік по файлах, порожньому місцю теки, теках дерева й дисках)"));
                        });
                    });
                }
                let mut example = None;
                let custom = &mut self.s.custom;
                let new = picks.buttons_and(ui, crate::i18n::t("+ Додати кнопку"), |i| drop(custom.remove(i)), |ui| {
                    ui.menu_button(crate::i18n::t("Приклади ▾"), |ui| {
                        let mut one = |ui: &mut egui::Ui, name: &str, tip: &str, make: &dyn Fn() -> CustomCmd| {
                            let r = ui.button(name);
                            if if tip.is_empty() { r } else { r.on_hover_text(tip) }.clicked() {
                                example = Some(make());
                                ui.close();
                            }
                        };
                        one(ui, crate::i18n::t("Блокнот"), "", &|| CustomCmd { label: crate::i18n::t("Блокнот").into(), program: "notepad.exe".into(), args: "{path}".into(), ..Default::default() });
                        one(ui, crate::i18n::t("PowerShell у поточній теці"), "", &|| CustomCmd { label: "PowerShell".into(), program: "powershell.exe".into(), args: "-NoExit".into(), ..Default::default() });
                        one(ui, crate::i18n::t("Фото → інша панель"), crate::i18n::t("Програма, що починається з «@», — це список команд «Теки»"), &|| CustomCmd {
                            label: crate::i18n::t("Фото → інша панель").into(),
                            program: crate::i18n::t("@if !ext jpg,jpeg,png\n@clear\n@select *.jpg; *.jpeg; *.png\n@endif\n@copyto {other}\n@status Копіюю фото").into(),
                            ..Default::default()
                        });
                        one(ui, crate::i18n::t("Великі фото → інша панель"), crate::i18n::t("Сценарій мовою Rhai: змінні, цикли, умови, функції"), &|| CustomCmd {
                            label: crate::i18n::t("Великі фото → інша панель").into(),
                            program: crate::i18n::t("#rhai\n// копіює виділені (або всі) фото, більші за 1 МБ\nlet src = selected();\nif src.len() == 0 { src = files().map(|f| f.path); }\nlet n = 0;\nfor f in src {\n    let e = ext(f).to_lower();\n    if (e == \"jpg\" || e == \"png\") && calc(\"розмір\", f) > 1048576 {\n        copy(f, other());\n        n += 1;\n    }\n}\nprint(`Великих фото: ${n}`);").into(),
                            ..Default::default()
                        });
                    });
                });
                if new {
                    example = Some(CustomCmd { label: free_label(&self.s.custom), program: String::new(), args: "{path}".into(), ..Default::default() });
                }
                self.s.custom.extend(example);
            }
            3 => self.keys_page(ui),
            4 => self.nav_page(ui),
            6..=16 | 18..=28 => self.more_pages(ui),
            17 => {
                if let Some(o) = self.backup_page(ui) {
                    *out = Some(o);
                }
            }
            _ => {
                check(ui, &mut self.s.hotkey, crate::i18n::t("Глобальна клавіша Ctrl+Alt+E — показати «Теку» з будь-якої програми"));
                head(ui, crate::i18n::t("Фоновий режим"));
                let n = &mut self.s.nav;
                check(ui, &mut n.background, crate::i18n::t("Працювати у фоні: значок у треї, закриття вікна лише ховає його"));
                if check(ui, &mut n.autostart, crate::i18n::t("Запускати разом з Windows (схованою, у треї)")).changed() && n.autostart {
                    n.background = true;
                }
                check(ui, &mut n.desktop_dbl, crate::i18n::t("Подвійний клік по порожньому місцю робочого столу відкриває «Теку»"));
                note(ui, crate::i18n::t("Вийти з «Теки» у фоновому режимі — правий клік по значку в треї → «Вийти з «Теки»»."));
                if let Some(e) = &self.hotkey_error {
                    ui.colored_label(crate::theme::pal().error, e);
                }
                head(ui, crate::i18n::t("Заміна Провідника"));
                note(ui, crate::i18n::t("Подвійний клік по теці чи диску (на робочому столі, у меню «Пуск» тощо) і «Показати в теці» з інших програм відкриватимуть «Теку». У вікні Провідника, яке ви відкрили самі, теки відкриваються там само; правий клік → «Відкрити в «Теці»»."));
                note(ui, crate::i18n::t("Змінюються лише налаштування поточного користувача (HKCU); вимкнення повертає все як було. Панель керування та інші особливі теки Windows відкриваються в Провіднику."));
                // mode: 0 — do not replace, 1 — all ordinary folders and drives, 2 — all except the selected ones
                let n = &mut self.s.nav;
                let old = if !self.explorer { 0 } else if n.explorer_except_on { 2 } else { 1 };
                let mut mode = old;
                radio(ui, &mut mode, 0u8, crate::i18n::t("Не замінювати Провідник"));
                radio(ui, &mut mode, 1u8, crate::i18n::t("Замінювати для всіх тек і дисків (рекомендовано)"));
                radio(ui, &mut mode, 2u8, crate::i18n::t("Замінювати для всіх, крім вибраних тек:"));
                if mode != old {
                    if (old == 0) != (mode == 0) {
                        *out = Some(SettingsOut::ExplorerReplace(mode != 0));
                        self.explorer = mode != 0;
                    }
                    if mode != 0 {
                        n.explorer_except_on = mode == 2;
                    }
                }
                ui.add_enabled_ui(mode == 2, |ui| {
                    ui.indent("explorer_except", |ui| {
                        if n.explorer_except.is_empty() {
                            say(ui, crate::i18n::t("(список порожній — усі теки відкриваються в «Теці»)"));
                        }
                        look::folders(ui, "explorer-except", &mut n.explorer_except, |_| true, crate::i18n::t("Тека, яку відкривати в Провіднику"));
                        note(ui, crate::i18n::t("Підтеки вибраних тек теж відкриваються в Провіднику. Список застосовується після «Застосувати» чи «OK»."));
                    });
                });
                ui.add_space(4.0);
                let mut we = self.win_e;
                if check(ui, &mut we, crate::i18n::t("Win+E відкриває «Теку»")).changed() {
                    self.win_e = we;
                    *out = Some(SettingsOut::WinE(we));
                }
                ui.add_space(4.0);
                if ui
                    .button(crate::i18n::t("Відкривати архіви в «Теці»…"))
                    .on_hover_text(crate::i18n::t("Типову програму Windows дозволяє вибрати лише вам: у вікні, що відкриється, призначте «Теку» для .zip, .7z, .rar."))
                    .clicked()
                {
                    *out = Some(SettingsOut::ArchiveApps);
                }
                head(ui, crate::i18n::t("Права адміністратора"));
                if crate::system::is_admin() {
                    ui.label(crate::i18n::t("✔ «Тека» запущена від імені адміністратора"));
                } else if ui.button(crate::i18n::t("Перезапустити від імені адміністратора")).on_hover_text(crate::i18n::t("Для захищених тек (Program Files, Windows)")).clicked() {
                    *out = Some(SettingsOut::RestartAdmin);
                }
            }
        }
    }

    /// New pages (6–12). “Folder formats” (0.46.7): what a folder without its own format takes, and the saved folder
    /// formats.
    fn formats_page(&mut self, ui: &mut egui::Ui) {
        let t = crate::i18n::t;
        head(ui, t("Тека без збереженого формату"));
        radio(ui, &mut self.s.nav.fmt_carry, true, t("Бере формат попередньої теки цієї вкладки (сортування, стовпці, ширини)"));
        radio(ui, &mut self.s.nav.fmt_carry, false, t("Бере типовий формат («Тека → Зробити типовим для всіх тек»)"));
        head(ui, t("Збережені формати тек"));
        note(ui, t("Свій формат теки зберігається правим кліком по заголовку стовпців → «Зберегти формат для цієї теки» (або «для теки й підтек»). Далі зміни сортування, стовпців і ширин у цій теці запам'ятовуються самі."));
        let pal = crate::theme::pal();
        if self.s.saved_formats.is_empty() {
            ui.label(RichText::new(t("Збережених форматів ще немає.")).color(pal.dim));
            return;
        }
        // the columns: the folder, the check box, the sorting
        let (sub_w, sort_w) = (110.0, 190.0);
        let columns = |r: egui::Rect| (r.left() + 34.0, r.right() - sort_w - sub_w, r.right() - sort_w);
        let tick = |ui: &mut egui::Ui, x: f32, r: egui::Rect, b: egui::Checkbox<'_>| {
            // (a child of its own: `ui.put` would make the row higher)
            let at = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 10.0), egui::vec2(20.0, 20.0));
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(egui::Layout::left_to_right(egui::Align::Center)));
            c.spacing_mut().interact_size.y = 20.0;
            c.add(b)
        };
        let (mut r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        if self.s.saved_formats.len() > 12 {
            // the rows are narrower by the scroll bar
            let bar = ui.spacing().scroll;
            r.max.x -= bar.bar_width + bar.bar_inner_margin + bar.bar_outer_margin;
        }
        let (a, b, c) = columns(r);
        for (x, name) in [(a, k!("Тека")), (b, k!("З підтеками")), (c, k!("Сортування"))] {
            let g = egui::WidgetText::from(RichText::new(name.t()).strong()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body);
            ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, pal.text);
        }
        let all: Vec<String> = self.s.saved_formats.iter().map(|f| f.path.clone()).collect();
        self.fmt_sel.retain(|p| all.contains(p));
        // one check box for all: a line in it when only some are chosen
        let mut whole = self.fmt_sel.len() == all.len();
        let some = !whole && !self.fmt_sel.is_empty();
        let all_box = tick(ui, r.left() + 8.0, r, egui::Checkbox::without_text(&mut whole).indeterminate(some));
        all_box.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, whole, t("Виділити все")));
        if all_box.on_hover_text(t("Виділити все")).changed() {
            self.fmt_sel = if whole { all.iter().cloned().collect() } else { Default::default() };
        }
        let h = all.len().min(12) as f32 * 28.0;
        egui::ScrollArea::vertical().id_salt("formats-list").max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, f) in self.s.saved_formats.iter_mut().enumerate() {
                let sel = self.fmt_sel.contains(&f.path);
                let (r, row) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                row.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, &f.path));
                let bg = if sel { Some(pal.accent.gamma_multiply(0.45)) } else if row.hovered() { Some(pal.hover) } else { (n % 2 == 0).then(|| ui.visuals().faint_bg_color) };
                if let Some(bg) = bg {
                    // chosen rows under one another are one block: only its outer corners are round
                    let beside = |k: Option<usize>| sel && k.and_then(|k| all.get(k)).is_some_and(|p| self.fmt_sel.contains(p));
                    let (up, down) = (if beside(n.checked_sub(1)) { 0 } else { 4 }, if beside(Some(n + 1)) { 0 } else { 4 });
                    ui.painter().rect_filled(r, egui::CornerRadius { nw: up, ne: up, sw: down, se: down }, bg);
                }
                let (a, b, c) = columns(r);
                let put = |ui: &egui::Ui, x: f32, g: std::sync::Arc<egui::Galley>| ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, pal.text);
                // a long path — from the end: the name of the folder itself is visible
                let mut shown = f.path.clone();
                let mut g = egui::WidgetText::from(shown.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body);
                let long = g.size().x > b - a - 12.0;
                while g.size().x > b - a - 12.0 && shown.chars().count() > 4 {
                    shown = format!("…{}", shown.chars().skip(3).collect::<String>());
                    g = egui::WidgetText::from(shown.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body);
                }
                put(ui, a, g);
                let dir = if f.fmt.asc { "↑" } else { "↓" };
                let g = egui::WidgetText::from(format!("{} {dir}", f.fmt.sort.title())).into_galley(ui, Some(egui::TextWrapMode::Truncate), sort_w - 8.0, egui::TextStyle::Body);
                put(ui, c, g);
                tick(ui, b, r, egui::Checkbox::without_text(&mut f.sub)).on_hover_text(t("Діє й на всі вкладені теки, що не мають свого формату"));
                let mut on = sel;
                if tick(ui, r.left() + 8.0, r, egui::Checkbox::without_text(&mut on)).changed() {
                    if !self.fmt_sel.remove(&f.path) {
                        self.fmt_sel.insert(f.path.clone());
                    }
                    self.fmt_at = n;
                }
                if row.clicked() {
                    // as in the list of files: Ctrl adds or takes away, Shift chooses up to here
                    let m = ui.input(|i| i.modifiers);
                    if m.shift {
                        let (from, to) = (self.fmt_at.min(n), self.fmt_at.max(n).min(all.len() - 1));
                        if !m.command {
                            self.fmt_sel.clear();
                        }
                        self.fmt_sel.extend(all[from..=to].iter().cloned());
                    } else {
                        if !m.command {
                            self.fmt_sel.clear();
                        }
                        if !(m.command && self.fmt_sel.remove(&f.path)) {
                            self.fmt_sel.insert(f.path.clone());
                        }
                        self.fmt_at = n;
                    }
                }
                if long {
                    row.on_hover_text(&f.path);
                }
            }
        });
        ui.add_space(4.0);
        // the keys belong to the list only while nothing is being typed (the search field of the settings)
        let free = ui.memory(|m| m.focused().is_none());
        let (del_key, all_key) = match free {
            true => ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::Delete), i.consume_key(egui::Modifiers::COMMAND, egui::Key::A))),
            false => (false, false),
        };
        let mut del = del_key && !self.fmt_sel.is_empty();
        ui.horizontal(|ui| {
            let b = crate::menuicons::gbutton(ui, k!("🗑 Прибрати вибрані"));
            let r = ui.add_enabled(!self.fmt_sel.is_empty(), b).on_disabled_hover_text(t("Позначте теки у списку"));
            del |= r.on_hover_text(t("Забути формати вибраних тек (Delete). Самі теки й файли лишаються.")).clicked();
        });
        if all_key {
            self.fmt_sel = all.iter().cloned().collect();
        }
        if del {
            self.s.saved_formats.retain(|f| !self.fmt_sel.contains(&f.path));
            self.fmt_sel.clear();
        }
    }

    fn more_pages(&mut self, ui: &mut egui::Ui) {
        if matches!(self.page, 18..=26 | 28) {
            return self.extra_pages(ui);
        }
        let n = &mut self.s.nav;
        match self.page {
            6 => {
                head(ui, crate::i18n::t("Масштаб усього інтерфейсу"));
                let mut pct = (n.ui_scale * 100.0).round() as i32;
                ui.horizontal(|ui| {
                    if ui.add(egui::Slider::new(&mut pct, 70..=200).step_by(5.0).suffix(" %")).changed() {
                        n.ui_scale = pct as f32 / 100.0;
                    }
                    let b = crate::menuicons::gbutton(ui, k!("↺"));
                    if ui.add(b).on_hover_text(crate::i18n::t("Повернути 100 %")).clicked() {
                        n.ui_scale = 1.0;
                    }
                });
                note(ui, crate::i18n::t("Збільшує текст, кнопки й значки разом. Розмір тексту лише в списку файлів — Ctrl+коліщатко над «Деталями»."));
                head(ui, crate::i18n::t("Мова інтерфейсу"));
                let files = crate::langfiles::list();
                let shown = |code: &str| -> String {
                    match crate::i18n::LANGS.iter().find(|l| l.0 == code) {
                        Some(l) => l.1.to_string(),
                        None if !code.is_empty() => files.iter().find(|f| f.code == code).map_or(code.to_string(), |f| f.name.clone()),
                        None => format!("{} ({})", crate::i18n::t("Як у Windows"), crate::i18n::LANGS.iter().find(|l| l.0 == crate::i18n::system_lang()).map_or("", |l| l.1)),
                    }
                };
                egui::ComboBox::from_id_salt("ui-lang").selected_text(shown(&n.lang)).width(220.0).height(420.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut n.lang, String::new(), shown(""));
                    for l in crate::i18n::LANGS {
                        crate::cjk::note(l.1);
                        ui.selectable_value(&mut n.lang, l.0.to_string(), l.1);
                    }
                    for f in files.iter().filter(|f| crate::i18n::LANGS.iter().all(|l| l.0 != f.code)) {
                        ui.selectable_value(&mut n.lang, f.code.clone(), format!("{}  ·  {} / {}", f.name, f.done, f.total));
                    }
                });
                note(ui, crate::i18n::t("Мова меню, кнопок і повідомлень. Змінюється одразу після «Застосувати»."));
                extra::translations(ui, &mut self.own_lang, &mut n.lang, &files);
            }
            7 => {
                head(ui, crate::i18n::t("Список файлів"));
                check(ui, &mut n.checkboxes, crate::i18n::t("Режим прапорців (галочка біля кожного файлу)"));
                check(ui, &mut n.info_tips, crate::i18n::t("Підказки при наведенні на файл (тип, розмір, дати, мініатюра фото)"));
                check(ui, &mut n.slow_rename, crate::i18n::t("Повільний подвійний клік по назві — перейменувати"));
                check(ui, &mut n.empty_dbl_up, crate::i18n::t("Подвійний клік по порожньому місцю списку — на рівень вище"));
                check(ui, &mut n.list_icon_click, crate::i18n::t("Клік по значку в таблиці: теку розгорнути на місці, файл відкрити"));
                let r = check(ui, &mut n.power_select, crate::i18n::t("Режим Power: клік і стрілки не скидають виділення (виділяють клік, пробіл, Insert)"));
                crate::app::help_after(ui, &r, crate::i18n::t("Кожен клік додає файл до вибраних або прибирає з них, ніби затиснуто Ctrl. Зняти все — клік по порожньому місцю списку."));
                check(ui, &mut n.drive_buttons, crate::i18n::t("Кнопки дисків над списком (C: D: … зі смужкою заповнення)"));
                head(ui, crate::i18n::t("Цей ПК"));
                check(ui, &mut n.pc_expand, crate::i18n::t("Розгортати диски на місці (⏵ або клік по значку диска): теки й файли рядками під диском"));
                check(ui, &mut n.bar_percent, crate::i18n::t("Відсотки на смужках заповнення дисків"));
                note(ui, crate::i18n::t("Розмір теки в розгорнутому диску з'являється, коли навести на неї курсор (як у списку файлів)."));
                head(ui, crate::i18n::t("Контекстне меню (правий клік)"));
                radio(ui, &mut n.menu_full, false, crate::i18n::t("Компактне: кілька пунктів «Теки», решта — у «Ще «Теки» ▸»"));
                radio(ui, &mut n.menu_full, true, crate::i18n::t("Повне: усі пункти «Теки» одразу"));
                note(ui, crate::i18n::t("Сховати чи переставити окремі пункти — «Список файлів → Контекстне меню»."));
                head(ui, crate::i18n::t("Глобальні фільтри"));
                note(ui, crate::i18n::t("Файли й теки, що не показуються ніколи (шаблони через «;»), напр.: Thumbs.db; desktop.ini; *.tmp"));
                ui.add(TextEdit::singleline(&mut n.hide_patterns).hint_text("Thumbs.db; desktop.ini; *.tmp").desired_width(420.0));
            }
            8 => {
                head(ui, crate::i18n::t("Як показувати мітку"));
                radio(ui, &mut n.label_style, 0, crate::i18n::t("Кольором назви файлу чи теки"));
                radio(ui, &mut n.label_style, 1, crate::i18n::t("Кольоровим кружечком біля назви"));
                radio(ui, &mut n.label_style, 2, crate::i18n::t("І кольором назви, і кружечком"));
                ui.add_space(8.0);
                check(ui, &mut n.label_ads, crate::i18n::t("Зберігати мітку й у самому файлі (потік NTFS) — не губиться при перейменуванні чи переміщенні іншими програмами"));
                note(ui, crate::i18n::t("Лише на дисках NTFS; час зміни файлу не змінюється. Без цього мітки пам'ятаються лише за шляхом у teka.json."));
                head(ui, crate::i18n::t("Назви й кольори міток"));
                note(ui, crate::i18n::t("Порожня назва — типова. Мітки зберігаються за номером, тож перейменування не губить уже позначені файли."));
                ui.add_space(4.0);
                let defaults: Vec<(String, [u8; 3])> = crate::tools::LABELS.iter().map(|(_, c)| (String::new(), [c.r(), c.g(), c.b()])).collect();
                let mut defs = if n.label_defs.len() == defaults.len() { n.label_defs.clone() } else { defaults.clone() };
                look::grid(ui, egui::Grid::new("label-defs").num_columns(4).spacing([10.0, 6.0]), |ui| {
                    for (i, (name, rgb)) in defs.iter_mut().enumerate() {
                        let shown = if name.trim().is_empty() { crate::tools::LABELS[i].0.t().to_string() } else { name.clone() };
                        ui.label(RichText::new(format!("●  {shown}")).color(crate::theme::readable(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))));
                        ui.add_sized([200.0, 28.0], TextEdit::singleline(name).hint_text(crate::tools::LABELS[i].0.t()));
                        ui.color_edit_button_srgb(rgb);
                        if ui.add(crate::menuicons::gbutton(ui, k!("↺"))).on_hover_text(crate::i18n::t("Типова назва й колір")).clicked() {
                            *name = String::new();
                            *rgb = defaults[i].1;
                        }
                        ui.end_row();
                    }
                });
                n.label_defs = if defs == defaults { Vec::new() } else { defs };
                note(ui, crate::i18n::t("Мітка ставиться правим кліком → «Мітка» або в меню «Інструменти». Щоб мітити файли автоматично за умовами — Інструменти → Бібліотека фільтрів → «Мітити файли, що підходять»."));
            }
            9 => {
                head(ui, crate::i18n::t("Дерево тек"));
                check(ui, &mut n.tree_follow, crate::i18n::t("Розгортати в дереві шлях до теки активної панелі й прокручувати до неї"));
                check(ui, &mut n.tree_collapse_pc, crate::i18n::t("Перехід у «Цей ПК» (кнопка «Додому») згортає всі гілки дерева"));
                check(ui, &mut n.tree_icon_expand, crate::i18n::t("Клік по значку теки розгортає чи згортає її гілку (клік по назві — перейти в теку)"));
                note(ui, crate::i18n::t("Дерево з клавіатури: клацніть теку в дереві — далі стрілки, +/−/*, Enter, F2. «⊟» у заголовку — згорнути все, крім шляху."));
                check(ui, &mut n.tree_net_servers, crate::i18n::t("Мережеві диски — у «Серверах», а не під «Цим ПК»"));
                tree_sections(ui, &mut n.tree_layout);
            }
            10 => {
                head(ui, crate::i18n::t("Видалення"));
                check(ui, &mut n.confirm_recycle, crate::i18n::t("Питати перед видаленням у Кошик"));
                note(ui, crate::i18n::t("Видалення назавжди (Shift+Del) питає завжди."));
                head(ui, crate::i18n::t("Копіювання й переміщення"));
                radio(ui, &mut n.confirm_ops, 0, crate::i18n::t("Не питати"));
                radio(ui, &mut n.confirm_ops, 1, crate::i18n::t("Питати перед переміщенням"));
                radio(ui, &mut n.confirm_ops, 2, crate::i18n::t("Питати перед копіюванням і переміщенням"));
                note(ui, crate::i18n::t("Стосується кнопок, меню, Ctrl+V і перетягування. Розпакування з архіву й передавання на сервер питають, лише коли там уже є такі файли."));
                head(ui, crate::i18n::t("Архіви"));
                // Teka, installed archivers, another program, the Windows program
                let mut cur = (n.archives_as_folders, if n.archives_as_folders { String::new() } else { n.archive_app.clone() });
                let was = cur.clone();
                radio(ui, &mut cur, (true, String::new()), crate::i18n::t("Відкривати в «Теці» як теку: файли видно й можна переглянути, нічого не розпаковуючи"));
                let mut apps: Vec<(String, String)> = self.archivers.iter().map(|(name, p)| (name.to_string(), p.to_string_lossy().into_owned())).collect();
                if !n.archive_app.is_empty() && !apps.iter().any(|a| a.1.eq_ignore_ascii_case(&n.archive_app)) {
                    let name = std::path::Path::new(&n.archive_app).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    apps.push((name, n.archive_app.clone()));
                }
                for (name, path) in &apps {
                    radio(ui, &mut cur, (false, path.clone()), crate::tr!("Відкривати в {name}", name)).on_hover_text(path);
                }
                radio(ui, &mut cur, (false, String::new()), crate::i18n::t("Відкривати програмою, яку вибрано у Windows"));
                if ui.button(crate::i18n::t("Інша програма…")).clicked() {
                    if let Some(p) = crate::win::open_file_dialog(crate::i18n::t("Програма для архівів"), None, &[(crate::i18n::t("Програми (*.exe)"), "*.exe")]) {
                        cur = (false, p.to_string_lossy().into_owned());
                    }
                }
                if cur != was {
                    n.archives_as_folders = cur.0;
                    // the “another program” chosen earlier stays in the list
                    if !cur.0 {
                        n.archive_app = cur.1;
                    }
                }
                note(ui, crate::i18n::t("Це стосується архівів, які відкривають у «Теці». Для робочого столу й інших програм — «Система → Windows і фоновий режим → Відкривати архіви в «Теці»…»."));
                note(ui, crate::i18n::t("ZIP, RAR, 7z, TAR, GZ, CAB «Тека» читає без сторонніх програм. Будь-який архів можна відкрити як теку й через правий клік."));
                if !self.seven {
                    say(ui, crate::i18n::t("Для ISO, WIM та рідкісних форматів потрібна безкоштовна програма 7-Zip або NanaZip; на цьому комп'ютері її не знайдено."));
                }
            }
            11 => {
                head(ui, crate::i18n::t("Фото"));
                check(ui, &mut self.s.image_viewer, crate::i18n::t("Відкривати фото у вбудованому переглядачі «Теки» (у архівах — завжди)"));
                let n = &mut self.s.nav;
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Фон:"));
                    for (i, t) in [crate::i18n::t("темний"), crate::i18n::t("чорний"), crate::i18n::t("білий"), crate::i18n::t("шахівка (видно прозорість)")].iter().enumerate() {
                        radio(ui, &mut n.viewer_bg, i as u8, *t);
                    }
                });
                let r = check(ui, &mut n.viewer_fixed, crate::i18n::t("Не змінювати розмір вікна"));
                crate::app::help_after(ui, &r, crate::i18n::t("Вікно лишається таким, яким ви його зробили, а фото вписується в нього. Без позначки вікно щоразу набуває розміру фото."));
                check(ui, &mut n.viewer_top, crate::i18n::t("Вікно переглядача поверх усіх вікон"));
                check(ui, &mut n.viewer_info, crate::i18n::t("Показувати дані файлу поверх фото (F10)"));
                check(ui, &mut n.doc_dark, crate::i18n::t("Темні документи: Word, Excel і PDF світлим текстом на темному (D)"));
                note(ui, crate::i18n::t("У переглядачі: B — фон, T — поверх усіх вікон, F10 — дані файлу, Ctrl+1…8 — масштаб 100…800 %, 1 — справжній розмір, 0 — вмістити."));
                head(ui, crate::i18n::t("Документи"));
                check(ui, &mut n.view_docs, crate::i18n::t("Подвійний клік по документу чи тексту (PDF, Office, Markdown, код…) — вбудований переглядач"));
                // which documents exactly open in Teka and which with the Windows program (0.44.8)
                ui.add_enabled_ui(n.view_docs, |ui| {
                    ui.indent("doc-groups", |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (key, name, exts) in crate::docview::DOC_GROUPS {
                            let has = |v: &[String]| v.iter().any(|g| g == key);
                            // 0 — Teka itself, 1 — in the viewer by another program, 2 — a program of its own
                            let was = if has(&n.doc_windows) { 2 } else if !crate::docview::has_choice(key) && !matches!(*key, "text") || has(&n.doc_handler) { 1 } else { 0 };
                            let mut now = was;
                            let names = [crate::i18n::t("«Тека»"), crate::i18n::t("переглядач іншої програми"), crate::i18n::t("окрема програма Windows")];
                            let r = look::row(ui, name.t(), |ui| {
                                egui::ComboBox::from_id_salt(("doc-by", *key)).width(280.0).selected_text(names[was]).show_ui(ui, |ui| {
                                    for (k, t) in names.iter().enumerate() {
                                        let can = match k {
                                            0 => crate::docview::has_choice(key) || *key == "text",
                                            1 => *key != "text",
                                            _ => true,
                                        };
                                        if can {
                                            ui.selectable_value(&mut now, k, *t);
                                        }
                                    }
                                })
                            });
                            if !exts.is_empty() {
                                r.response.on_hover_text(exts.join(", "));
                            }
                            if now != was {
                                n.doc_windows.retain(|g| g != key);
                                n.doc_handler.retain(|g| g != key);
                                match now {
                                    1 => n.doc_handler.push(key.to_string()),
                                    2 => n.doc_windows.push(key.to_string()),
                                    _ => {}
                                }
                            }
                        }
                        note(ui, crate::i18n::t("Переглядач іншої програми показує документ точніше, але з'являється лише разом із нею (Microsoft Office, PowerToys). Немає його — показує «Тека», а чого не вміє, відкриває окрема програма."));
                    });
                });
                head(ui, crate::i18n::t("Свої розширення"));
                look::grid(ui, egui::Grid::new("ext-lists").num_columns(2).spacing([8.0, 4.0]), |ui| {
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
                head(ui, crate::i18n::t("Анімації"));
                check(ui, &mut n.animations, crate::i18n::t("Анімація відкриття тек, дисків і панелей"));
                ui.add_enabled_ui(n.animations, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(crate::i18n::t("Тривалість:"));
                        ui.add(egui::Slider::new(&mut n.anim_ms, 80..=500).suffix(crate::i18n::t(" мс")));
                    });
                });
                head(ui, crate::i18n::t("Вивід вікна"));
                check(ui, &mut n.gdi_output, crate::i18n::t("Сумісний вивід вікна (якщо вікно мерехтить чи блимає)"));
                say(ui, (if n.gdi_output == crate::present::enabled() {
                    k!("Готовий кадр виводиться як у звичайних програмах Windows, в обхід налаштувань драйвера відеокарти (G-SYNC, вертикальна синхронізація, накладки). Діє після перезапуску «Теки».")
                } else {
                    k!("Щоб зміна подіяла, натисніть «Застосувати» і перезапустіть «Теку».")
                }).t());
                head(ui, crate::i18n::t("Розташування панелей"));
                check(ui, &mut n.vertical, crate::i18n::t("Дві панелі одна над одною (інакше — поруч; Ctrl+F6)"));
                check(ui, &mut n.tabs_top, crate::i18n::t("Смуга вкладок над списком файлів (інакше — під ним)"));
                let r = check(ui, &mut n.tab_stacks, crate::i18n::t("Стоси вкладок у два рівні: кинута на середину іншої вкладка складає з нею стос"));
                crate::app::help_after(ui, &r, crate::i18n::t("Кілька вкладок складаються в одну: у смузі стос займає місце однієї вкладки, а коли його відкрито, його вкладки видно в другому рядку."));
                check(ui, &mut n.tab_close_btn, crate::i18n::t("Кнопка «✕» на кожній вкладці (крім закріплених і єдиної)"));
                check(ui, &mut n.tab_plus_near, crate::i18n::t("Кнопка «+» одразу після останньої вкладки (інакше — біля краю панелі)"));
            }
            13 => {
                head(ui, crate::i18n::t("Шрифт списку файлів"));
                let mut pct = n.list_font as i32;
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("Розмір:"));
                    if ui.add(egui::Slider::new(&mut pct, 70..=160).step_by(5.0).suffix(" %")).changed() {
                        n.list_font = pct as u32;
                    }
                    let b = crate::menuicons::gbutton(ui, k!("↺"));
                    if ui.add(b).on_hover_text(crate::i18n::t("Повернути 100 %")).clicked() {
                        n.list_font = 100;
                    }
                });
                check(ui, &mut n.list_mono, crate::i18n::t("Моноширинний шрифт (зручно порівнювати назви й розміри)"));
                check(ui, &mut n.list_bright, crate::i18n::t("Тип, дата й інші стовпці того самого кольору, що й назви"));
                note(ui, crate::i18n::t("Діє в режимі «Деталі» разом із Ctrl+коліщатком (воно — для кожної теки окремо). Масштаб усього вікна — «Мова й масштаб»."));
                ui.add_space(4.0);
                let size = 13.0 * n.list_font as f32 / 100.0;
                let font = if n.list_mono { egui::FontId::monospace(size) } else { egui::FontId::proportional(size) };
                ui.label(RichText::new(crate::i18n::t("Зразок: Звіт за грудень.xlsx   12 345 КБ   01.12.2026 18:30")).font(font));
            }
            15 => {
                head(ui, crate::i18n::t("Розміри тек"));
                check(ui, &mut self.s.folder_sizes, crate::i18n::t("Обчислювати розміри тек автоматично (у фоні, лише в активній панелі)"));
                let n = &mut self.s.nav;
                ui.add_enabled_ui(self.s.folder_sizes, |ui| {
                    check(ui, &mut n.sizes_local, crate::i18n::t("Лише на локальних дисках (не мережа, не флешки й картки)"));
                });
                check(ui, &mut n.hover_size, crate::i18n::t("Обчислювати розмір теки, якщо затримати на ній курсор"));
                note(ui, crate::i18n::t("Те саме, що кнопка 📏 «Розміри тек». Для однієї теки — пробіл або правий клік → «Обчислити розмір», працює завжди."));
            }
            27 => self.formats_page(ui),
            16 => {
                head(ui, crate::i18n::t("Коли файл з такою назвою вже є"));
                let opts = [crate::i18n::t("Питати щоразу (діалог з мініатюрами)"), crate::i18n::t("Замінювати"), crate::i18n::t("Пропускати"), crate::i18n::t("Перейменовувати новий: «назва (2).ext»"), crate::i18n::t("Замінювати, лише якщо новий новіший")];
                for (i, t) in opts.iter().enumerate() {
                    radio(ui, &mut n.copy_conflict, i as u8, *t);
                }
                note(ui, crate::i18n::t("Діє для копіювання й переміщення «Теки» (F5/F6, перетягування, вставлення). Скасувати можна Ctrl+Z."));
                head(ui, crate::i18n::t("Атрибути"));
                check(ui, &mut n.copy_clear_ro, crate::i18n::t("Знімати атрибут «лише читання» з копій (напр. файлів з CD/DVD)"));
                head(ui, crate::i18n::t("Хід копіювання"));
                radio(ui, &mut n.copy_progress, 0, crate::i18n::t("В окремому вікні (графік швидкості, файли, черга)"));
                radio(ui, &mut n.copy_progress, 1, crate::i18n::t("На панелі інструментів"));
                note(ui, crate::i18n::t("Вікно можна сховати — тоді хід видно на панелі інструментів, а клік по ньому знову відкриває вікно."));
                head(ui, crate::i18n::t("Швидкість"));
                let r = check(ui, &mut n.copy_unbuffered, crate::i18n::t("Великі файли (від 256 МБ) копіювати без кешу Windows"));
                crate::app::help_after(ui, &r, crate::i18n::t("Дані йдуть з диска на диск повз оперативну пам'ять, тож інші програми не гальмують. Вимкніть, якщо великі файли копіюються повільніше, ніж у Провіднику."));
                let threads = [crate::i18n::t("Автоматично"), crate::i18n::t("По одному файлу"), "2", "3", "4", "6", "8"];
                let vals = [0u8, 1, 2, 3, 4, 6, 8];
                ui.label(crate::i18n::t("Скільки файлів копіювати водночас:"));
                let now = vals.iter().position(|v| *v == n.copy_threads).unwrap_or(0);
                egui::ComboBox::from_id_salt("copy-threads").width(220.0).selected_text(threads[now]).show_ui(ui, |ui| {
                    for (v, t) in vals.iter().zip(threads.iter()) {
                        ui.selectable_value(&mut n.copy_threads, *v, *t);
                    }
                });
                note(ui, crate::i18n::t("Автоматично: кілька файлів — між SSD і мережевими теками, по одному — на HDD і флешках."));
                note(ui, crate::i18n::t("Кілька файлів водночас пришвидшують копіювання багатьох дрібних файлів, особливо по мережі. На одному жорсткому диску (HDD) це сповільнює — там краще по одному."));
            }
            _ => {}
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// “Apply” brings only what the window has changed.
    #[test]
    fn apply_leaves_the_rest() {
        let before = crate::config::NavPrefs::default();
        let mut now = before.clone();
        now.update_skip = "0.9".into(); // changed beside the window
        let mut new = before.clone();
        new.checkboxes = !before.checkboxes;
        let got = over(&now, new, &before);
        assert!(got.update_skip == "0.9" && got.checkboxes != before.checkboxes);
        assert_eq!(free_label(&[CustomCmd { label: crate::i18n::t("Нова кнопка").into(), ..Default::default() }]), format!("{} 2", crate::i18n::t("Нова кнопка")));
    }

    #[test]
    fn import_rejects_foreign_json() {
        let dir = std::env::temp_dir().join(format!("teka-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("інше.json");
        std::fs::write(&bad, r#"{"name": "не Тека"}"#).unwrap();
        assert!(crate::backups::restore(&bad, &[], true, "").unwrap_err().contains("не файл налаштувань"));
        std::fs::write(&bad, "не json").unwrap();
        assert!(crate::backups::restore(&bad, &[], true, "").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// All pages are drawn, and the search finds an option on its page and changes nothing.
    #[test]
    fn pages_and_search() {
        assert!(CATS.iter().all(|c| GROUPS.iter().any(|g| g.0 == c.0)), "сторінка без групи не видна ліворуч");
        let mut pages: Vec<u8> = CATS.iter().map(|c| c.3).collect();
        pages.sort();
        // 14 was “label definitions”: since 0.54 a part of the page “Labels”
        assert_eq!(pages, (0..=28).filter(|p| *p != 14).collect::<Vec<u8>>());
        let c = crate::config::Config::default();
        let s = Settings {
            theme: c.theme,
            toolbar_hidden: Vec::new(),
            toolbar_order: Vec::new(),
            custom: Vec::new(),
            hotkey: false,
            keys: Default::default(),
            image_viewer: true,
            toolbar_size: 1,
            nav: c.nav,
            folder_sizes: false,
            saved_formats: Vec::new(),
        };
        let mut w = SettingsWin::new(s.clone());
        w.page = 12;
        w.search = "кошик".into();
        let ctx = egui::Context::default();
        let mut o = ctx.run_ui(Default::default(), |ui| {
            assert!(w.ui(ui.ctx()).is_none());
        });
        o.textures_delta.clear();
        let found: Vec<u8> = w.index.iter().filter(|x| x.1.iter().any(|t| t.to_lowercase().contains("кошик"))).map(|x| x.0).collect();
        assert_eq!(found, [10]);
        assert!(w.s == s && w.page == 12);
        w.search.clear();
        for p in pages {
            w.page = p;
            let mut o = ctx.run_ui(Default::default(), |ui| {
                assert!(w.ui(ui.ctx()).is_none());
            });
            o.textures_delta.clear();
            assert!(w.s == s, "сторінка {p} змінила налаштування без кліку");
        }
    }

    /// A click on a group on the left expands it, a click on a page opens it.
    #[test]
    fn groups_open_by_click() {
        let c = crate::config::Config::default();
        let s = Settings {
            theme: c.theme,
            toolbar_hidden: Vec::new(),
            toolbar_order: Vec::new(),
            custom: Vec::new(),
            hotkey: false,
            keys: Default::default(),
            image_viewer: true,
            toolbar_size: 1,
            nav: c.nav,
            folder_sizes: false,
            saved_formats: Vec::new(),
        };
        let mut w = SettingsWin::new(s);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1250.0, 860.0));
        let frame = |w: &mut SettingsWin, events: Vec<egui::Event>| {
            let mut o = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
                w.ui(ui.ctx());
            });
            o.textures_delta.clear();
        };
        frame(&mut w, Vec::new());
        let mut most = 0;
        let (mut groups, mut pages) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
        for y in (90..700).step_by(6).chain((90..700).rev().step_by(6)) {
            let pos = egui::pos2(230.0, y as f32);
            let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&mut w, vec![egui::Event::PointerMoved(pos)]);
            frame(&mut w, vec![b(true)]);
            frame(&mut w, vec![b(false)]);
            groups.extend(w.open_groups.iter().copied());
            most = most.max(w.open_groups.len());
            pages.insert(w.page);
        }
        assert_eq!(groups.len(), GROUPS.len(), "{groups:?}");
        assert!(most > 1, "одночасно розгортається кілька груп");
        assert!(pages.len() > 5, "{pages:?}");
    }

    /// The guide “Where to find things” names every group and page the way they are called in the window.
    #[test]
    fn guide_lists_every_page() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let uk = std::fs::read_to_string(dir.join("GUIDE.md")).unwrap();
        let en = std::fs::read_to_string(dir.join("GUIDE.en.md")).unwrap();
        let tr = include_str!("../assets/lang/en.txt").replace("\r\n", "\n");
        for k in CATS.iter().flat_map(|c| [c.0, c.1]) {
            let e = tr.split(&format!("uk: {}\nen: ", k.id())).nth(1).and_then(|s| s.lines().next()).unwrap();
            assert!(uk.contains(k.id()), "GUIDE.md: немає «{}»", k.id());
            assert!(en.contains(e), "GUIDE.en.md: немає «{e}»");
        }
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
            saved_formats: Vec::new(),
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

/// The settings window in `reorder`.
const PREFS: &str = "prefs";

/// Name of a list item; a hidden one is pale and struck through.
fn shown_text(s: &str, on: bool) -> RichText {
    let t = RichText::new(s);
    if on { t } else { t.color(crate::theme::pal().dim).strikethrough() }
}

/// Editor of the tree sections: order, visibility, expanded at start-up (0.46.34).
fn tree_sections(ui: &mut egui::Ui, saved: &mut Vec<crate::tree::TreeSection>) {
    use crate::tree::{layout, layout_libs_first, SECTIONS};
    head(ui, crate::i18n::t("Розділи дерева"));
    note(ui, crate::i18n::t("Щоб змінити порядок, перетягніть розділ за значок ліворуч або клацніть його й натискайте «Вище» чи «Нижче» під списком."));
    let mut l = layout(saved);
    let before = l.clone();
    let was = ui.spacing().clone();
    look::list(ui);
    look::grid(ui, egui::Grid::new("tree-sections").num_columns(4).min_col_width(0.0).spacing([10.0, 4.0]), |ui| {
        ui.label("");
        ui.weak(crate::i18n::t("Розділ"));
        ui.weak(crate::i18n::t("Показувати"));
        ui.weak(crate::i18n::t("Розгорнуто на старті"));
        ui.end_row();
        for (i, s) in l.iter_mut().enumerate() {
            let Some((_, name, open)) = SECTIONS.iter().find(|d| d.0 == s.id) else { continue };
            reorder::grip(ui, "tree", i, &s.id);
            let r = reorder::row(ui, PREFS, "tree", &s.id, shown_text(name.t(), s.visible), false);
            reorder::target(ui, PREFS, "tree", i, r.rect.y_range());
            check(ui, &mut s.visible, "");
            if open.is_some() {
                ui.add_enabled_ui(s.visible, |ui| check(ui, &mut s.open, ""));
            } else {
                ui.label("");
            }
            ui.end_row();
        }
    });
    *ui.spacing_mut() = was;
    let keys: Vec<String> = l.iter().map(|s| s.id.clone()).collect();
    if let Some(m) = reorder::moved(ui, PREFS, "tree", &keys, 0) {
        reorder::shift(&mut l, m);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        reorder::buttons(ui, PREFS, "tree", false);
        if ui.button(crate::i18n::t("Типовий вигляд")).clicked() {
            l = layout(&[]);
        }
        if ui.button(crate::i18n::t("Бібліотеки першими")).on_hover_text(crate::i18n::t("Розгорнуті лише бібліотеки, «Цей ПК» і сервери")).clicked() {
            l = layout_libs_first();
        }
    });
    if l != before {
        // the default look is not written — new sections of later versions will take their places
        *saved = if l == layout(&[]) { Vec::new() } else { l };
    }
}
