//! Налаштування у `teka.json` поруч із exe (портативно, без AppData).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Шляхи вкладок лівої/правої панелі ("" = «Цей ПК»).
    pub tabs: [Vec<String>; 2],
    /// Власний формат кожної вкладки (стовпці, ширини, сортування, групування) — у порядку `tabs`;
    /// порожньо (старі налаштування) — типовий формат.
    pub tab_fmts: [Vec<crate::format::FolderFormat>; 2],
    /// Підписи, кольори й закріплення вкладок — у порядку `tabs`.
    pub tab_meta: [Vec<TabMeta>; 2],
    pub active_tab: [usize; 2],
    pub active: usize,
    pub dual: bool,
    pub tree: bool,
    pub hidden: bool,
    pub favorites: Vec<String>,
    /// Ширина, висота (логічні пікселі Windows, без масштабу інтерфейсу), розгорнуто.
    pub window: Option<(f32, f32, bool)>,
    /// Звичайне (не розгорнуте) місце й розмір головного вікна в пікселях екрана: ліво, верх, право, низ
    /// (`GetWindowPlacement`; 0.46.17 — раніше місце не зберігалося зовсім).
    pub window_rect: Option<[i32; 4]>,
    /// Формати тек (типовий + збережені).
    pub formats: crate::format::Formats,
    /// Автоматично обчислювати розміри тек.
    pub folder_sizes: bool,
    /// Панель перегляду.
    pub viewer: bool,
    /// Кольорові мітки: шлях (нижній регістр) → номер мітки.
    pub labels: std::collections::HashMap<String, u8>,
    /// Значки стану: шлях (нижній регістр) → номер значка (`tools::STATUSES`).
    pub status_marks: std::collections::HashMap<String, u8>,
    /// Колекції файлів.
    pub collections: Vec<Collection>,
    pub theme: crate::theme::Theme,
    /// Приховані вбудовані кнопки панелі інструментів (id з settings::TOOLBAR).
    pub toolbar_hidden: Vec<String>,
    /// Порядок кнопок панелі інструментів: id вбудованих і «c:підпис» власних (див. settings::toolbar_items).
    pub toolbar_order: Vec<String>,
    /// Власні кнопки-команди.
    pub custom: Vec<crate::system::CustomCmd>,
    /// Глобальна гаряча клавіша Ctrl+Alt+E.
    pub hotkey: bool,
    /// Збережені розкладки.
    pub layouts: Vec<LayoutSave>,
    /// Перепризначені гарячі клавіші: id команди (keys::COMMANDS) → поєднання.
    pub keys: std::collections::BTreeMap<String, String>,
    /// Відкривати зображення у вбудованому переглядачі.
    pub image_viewer: bool,
    /// Адресна книга FTP/SFTP (без паролів).
    pub ftp_sites: Vec<FtpSite>,
    /// Панель обраного під панеллю інструментів.
    pub fav_bar: bool,
    /// Розмір кнопок панелі інструментів: 0 — компактні, 1 — звичайні, 2 — великі.
    pub toolbar_size: u8,
    /// Поведінка й запуск («Налаштування → Запуск і навігація»).
    pub nav: NavPrefs,
    /// Панель пошуку: останні умови, пресети, відкрита.
    pub find: crate::findpanel::FindState,
    pub find_presets: Vec<(String, crate::findpanel::FindState)>,
    pub find_open: bool,
    /// Висота панелі пошуку й чи згорнута вона.
    pub find_height: f32,
    pub find_collapsed: bool,
    /// Поділ двох панелей — частка першої (поруч / одна над одною).
    pub split_h: f32,
    pub split_v: f32,
    /// Ручне сортування: тека (малими) → порядок назв.
    pub manual_orders: std::collections::HashMap<String, Vec<String>>,
    /// Формат «Цей ПК» (стовпці дисків, ширини, сортування).
    pub drives_fmt: crate::format::FolderFormat,
    /// Бібліотека збережених фільтрів.
    pub filters: Vec<crate::filters::Filter>,
    /// Збережені завдання синхронізації.
    pub sync_tasks: Vec<crate::sync::SyncTask>,
    /// Пакетне перейменування (0.46.7): свої набори й останні налаштування.
    pub rename_presets: Vec<crate::rename::Preset>,
    pub rename_last: Option<crate::rename::Preset>,
    /// Вікно першого запуску вже показано.
    pub welcomed: bool,
    /// Групи вкладок: збережені набори вкладок однієї панелі.
    pub tab_groups: Vec<TabGroup>,
    /// Другі вікна (0.29): їхні вкладки й розкладка — для відновлення під час запуску.
    pub extra_windows: Vec<LayoutSave>,
}

/// Група вкладок: вкладки однієї панелі з форматами й підписами.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct TabGroup {
    pub name: String,
    pub tabs: Vec<String>,
    pub active: usize,
    pub tab_fmts: Vec<crate::format::FolderFormat>,
    pub tab_meta: Vec<TabMeta>,
}

/// Куди веде місце: 0 — «Цей ПК», 1 — домашня тека, 2 — робочий стіл, 3 — власна тека.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct NavPrefs {
    /// Кнопка «Додому» (🏠).
    pub home: u8,
    pub home_path: String,
    /// Під час запуску: 0 — як було востаннє, 1 — «Цей ПК», 2 — домашня кнопка.
    pub startup: u8,
    /// Нова вкладка (Ctrl+T, «+»): 0 — копія поточної, 1 — «Цей ПК», 2 — як «Додому».
    pub new_tab: u8,
    /// Відкривати архіви як теки (інакше — програмою Windows).
    pub archives_as_folders: bool,
    /// Програма для архівів, коли вони не відкриваються як теки; порожньо — програма Windows (0.46).
    pub archive_app: String,
    /// Питати перед видаленням у Кошик.
    pub confirm_recycle: bool,
    /// Питати перед копіюванням/переміщенням (0.46.31): 0 — ні, 1 — лише переміщення, 2 — копіювання й переміщення.
    pub confirm_ops: u8,
    /// Анімації відкриття тек, дисків і панелей.
    pub animations: bool,
    /// Тривалість анімації, мс.
    pub anim_ms: u32,
    /// Подвійний клік по документу чи тексту відкриває вбудований переглядач (інакше — програму Windows).
    /// З 0.44.3 типово ввімкнено; ключ у teka.json новий (`view_docs2`), тож старе «вимкнено» не діє.
    #[serde(rename = "view_docs2")]
    pub view_docs: bool,
    /// Групи документів (`docview::DOC_GROUPS`, ключі), що відкриваються програмою Windows, а не в «Теці» (0.44.8).
    pub doc_windows: Vec<String>,
    /// Розширення, що завжди відкриваються в «Теці» / завжди програмою Windows («md; txt»), — важливіші за групи.
    pub ext_teka: String,
    pub ext_windows: String,
    /// Панелі одна над одною (інакше — поруч).
    pub vertical: bool,
    /// Підказки при наведенні на файл.
    pub info_tips: bool,
    /// Обчислювати розмір теки, на якій затримали курсор (0.45).
    pub hover_size: bool,
    /// Режим прапорців: галочка біля кожного файлу, клік по ній додає/знімає виділення.
    pub checkboxes: bool,
    /// Як показувати мітку: 0 — колір назви, 1 — кружечок, 2 — колір назви й кружечок.
    pub label_style: u8,
    /// Масштаб інтерфейсу (1 — 100 %).
    pub ui_scale: f32,
    /// Мова інтерфейсу (код з `i18n::LANGS`); порожньо — за мовою Windows.
    pub lang: String,
    /// Повільний подвійний клік перейменовує.
    pub slow_rename: bool,
    /// Дерево розгортає шлях до теки активної панелі.
    pub tree_follow: bool,
    /// Перехід у «Цей ПК» згортає дерево.
    pub tree_collapse_pc: bool,
    /// Клік по значку теки в дереві розгортає/згортає гілку (замість переходу).
    #[serde(default)]
    pub tree_icon_expand: bool,
    /// Мережеві диски в дереві — у «Серверах», а не під «Цим ПК» (0.47.1).
    #[serde(default)]
    pub tree_net_servers: bool,
    /// Розділи дерева: порядок, видимість, розгорнуто на старті (0.46.34); порожньо — як типово.
    #[serde(default)]
    pub tree_layout: Vec<crate::tree::TreeSection>,
    /// Клік по значку в списку (таблиця): теку розгорнути на місці, файл відкрити.
    #[serde(default)]
    pub list_icon_click: bool,
    /// «Цей ПК»: диски розгортаються на місці (теки й файли рядками під диском).
    #[serde(default)]
    pub pc_expand: bool,
    /// «Цей ПК»: відсотки на смужках заповнення.
    #[serde(default)]
    pub bar_percent: bool,
    /// Повне контекстне меню «Теки» (інакше компактне: решта — у «Ще «Теки»»).
    pub menu_full: bool,
    /// Зберігати мітки й у потоці NTFS самого файлу (не губляться при перейменуванні поза «Текою»).
    pub label_ads: bool,
    /// Копіювання: що робити, коли файл уже є (0 — питати, 1 — замінити, 2 — пропустити,
    /// 3 — перейменувати новий, 4 — замінити, якщо новіший).
    pub copy_conflict: u8,
    /// Знімати атрибут «лише читання» з копій (напр. з дисків CD/DVD).
    pub copy_clear_ro: bool,
    /// Великі файли (від 256 МБ) копіювати без кешу Windows.
    pub copy_unbuffered: bool,
    /// Скільки файлів копіювати водночас: 0 — залежно від дисків, 1 — по одному, 2…8.
    pub copy_threads: u8,
    /// Де показувати хід копіювання: 0 — окреме вікно, 1 — панель інструментів.
    pub copy_progress: u8,
    /// Власний індекс файлів для пошуку (`findex.rs`): увімкнено, теки (порожньо — усі локальні диски), оновлювати під час запуску.
    /// Show frames through GDI (`present.rs`); takes effect after a restart.
    pub gdi_output: bool,
    /// Take names from Everything when it is running (quick search).
    pub use_everything: bool,
    pub index_on: bool,
    pub index_roots: Vec<String>,
    pub index_refresh: bool,
    /// Перевіряти під час запуску, чи є на GitHub новіша версія; версія, про яку не нагадувати.
    pub update_check: bool,
    pub update_skip: String,
    /// Тека без збереженого формату бере формат попередньої теки вкладки (як досі), інакше — типовий (0.46.7).
    pub fmt_carry: bool,
    /// Автоматична резервна копія налаштувань (раз на день під час запуску й перед оновленням);
    /// скільки таких копій тримати (старіші — у Кошик).
    pub backup_auto: bool,
    pub backup_keep: u32,
    /// Як часто робити автоматичну копію, днів (0.48.1); 0 — лише перед оновленням.
    pub backup_days: u32,
    /// Тека резервних копій (0.44); порожньо — «Backups» поруч з налаштуваннями.
    pub backup_dir: String,
    /// Розміри тек рахувати лише на локальних дисках (не мережа, не флешки).
    pub sizes_local: bool,
    /// Розмір шрифту списку файлів, % від звичайного.
    pub list_font: u32,
    /// Моноширинний шрифт у списку файлів.
    pub list_mono: bool,
    /// Власні назви й кольори міток (порожньо — типові).
    pub label_defs: Vec<(String, [u8; 3])>,
    /// Переглядач: фон (0 — темний, 1 — чорний, 2 — білий, 3 — шахівка), поверх усіх вікон, накладка з даними (F10).
    pub viewer_bg: u8,
    pub viewer_top: bool,
    pub viewer_info: bool,
    /// Режим Power: клік і стрілки не скидають виділення (виділяють Ctrl+клік, пробіл, Insert).
    pub power_select: bool,
    /// Кнопки дисків над списком файлів.
    pub drive_buttons: bool,
    /// Власні псевдоніми тек: «робота» → «D:\Робота» (у рядку шляху — «/робота»).
    pub aliases: Vec<(String, String)>,
    /// Глобальні фільтри: шаблони через «;», які ніколи не показуються (напр. «Thumbs.db; desktop.ini»).
    pub hide_patterns: String,
    /// Фоновий режим: значок у треї, закриття вікна лише ховає його.
    pub background: bool,
    /// Запускати з Windows (у фоні).
    pub autostart: bool,
    /// Подвійний клік по порожньому місцю робочого столу показує «Теку».
    pub desktop_dbl: bool,
    /// Заміна Провідника «крім вибраних тек» (0.42): ці теки (з підтеками) відкриваються в Провіднику.
    pub explorer_except_on: bool,
    pub explorer_except: Vec<String>,
    /// Типи файлів: своя програма на подвійний клік і свої рядки підказки (0.27).
    pub file_types: Vec<crate::filetypes::FileType>,
    /// Смуга вкладок над списком (інакше — під ним, як типово).
    pub tabs_top: bool,
    /// Стоси вкладок у два рівні (0.46.30): стос — одна вкладка в смузі, його вкладки — другим рядком.
    pub tab_stacks: bool,
    /// «✕» на кожній вкладці (0.46.34).
    pub tab_close_btn: bool,
    /// «+» одразу після останньої вкладки (інакше — біля правого краю панелі; 0.46.34).
    pub tab_plus_near: bool,
    /// Власні стовпці з виразами (0.28).
    pub custom_cols: Vec<crate::evalcol::CustomCol>,
    /// Власні панелі інструментів і меню (0.29).
    pub user_bars: Vec<crate::userbars::UserBar>,
    /// Відкривати другі вікна, що були відкриті під час виходу (0.29).
    pub restore_windows: bool,
    /// Сховані пункти вбудованих меню (за підписом, 0.30).
    pub menu_hidden: Vec<String>,
    /// Порядок пунктів у групах вбудованих меню: ключ групи (перший пункт типово) → підписи (0.31).
    pub menu_order: std::collections::BTreeMap<String, Vec<String>>,
    /// Пункти, перенесені в іншу групу того ж меню (0.33): пункт → ключ групи.
    pub menu_place: std::collections::BTreeMap<String, String>,
    /// Сценарії подій Rhai (0.31): увімкнено, під час запуску, під час входу в теку.
    pub events_on: bool,
    pub ev_start: String,
    pub ev_enter: String,
    /// Події 0.32: зміна виділення (після паузи), завершення файлової операції.
    pub ev_select: String,
    pub ev_op: String,
    /// Події 0.33: активною стала інша вкладка; у показаній теці з'явилися нові файли.
    pub ev_tab: String,
    pub ev_new: String,
    /// Пункти «Теки» в контекстному меню (0.32): сховані («вид/назва») і порядок за видом (`ctxmenu::KINDS`).
    pub ctx_hidden: Vec<String>,
    pub ctx_order: std::collections::BTreeMap<String, Vec<String>>,
    /// Зовнішні декодери зображень (0.31).
    pub ext_decoders: Vec<crate::decoders::ExtDecoder>,
    /// Перехід через «Додати в обране» або «Часто відвідувані»: скільки разів відкривали теку.
    pub visits: std::collections::HashMap<String, u32>,
    /// Хмарні сховища (0.37): ідентифікатори клієнта OAuth (секрет — лише Google).
    pub cloud_gdrive: String,
    pub cloud_gdrive_secret: String,
    pub cloud_onedrive: String,
    pub cloud_dropbox: String,
}

impl Default for NavPrefs {
    fn default() -> Self {
        NavPrefs { home: 0, home_path: String::new(), startup: 0, new_tab: 0, archives_as_folders: true, archive_app: String::new(), confirm_recycle: true, confirm_ops: 0, animations: true, anim_ms: 180, view_docs: true, doc_windows: Vec::new(), ext_teka: String::new(), ext_windows: String::new(), vertical: false, info_tips: true, hover_size: true, checkboxes: false, label_style: 0, ui_scale: 1.0, lang: String::new(), slow_rename: true, tree_follow: true, tree_collapse_pc: true, tree_icon_expand: false, tree_net_servers: false, tree_layout: Vec::new(), list_icon_click: false, pc_expand: false, bar_percent: false, menu_full: false, label_ads: true, copy_conflict: 0, copy_clear_ro: false, copy_unbuffered: true, copy_threads: 0, copy_progress: 0, sizes_local: false, list_font: 100, list_mono: false, label_defs: Vec::new(), viewer_bg: 0, viewer_top: false, viewer_info: false, power_select: false, drive_buttons: false, aliases: Vec::new(), hide_patterns: String::new(), background: false, autostart: false, desktop_dbl: false, explorer_except_on: false, explorer_except: Vec::new(), file_types: Vec::new(), tabs_top: false, tab_stacks: false, tab_close_btn: false, tab_plus_near: false, custom_cols: Vec::new(), user_bars: Vec::new(), restore_windows: true, menu_hidden: Vec::new(), menu_order: Default::default(), menu_place: Default::default(), events_on: false, ev_start: String::new(), ev_enter: String::new(), ev_select: String::new(), ev_op: String::new(), ev_tab: String::new(), ev_new: String::new(), ctx_hidden: Vec::new(), ctx_order: Default::default(), ext_decoders: Vec::new(), visits: Default::default(), cloud_gdrive: String::new(), cloud_gdrive_secret: String::new(), cloud_onedrive: String::new(), cloud_dropbox: String::new(), gdi_output: false, use_everything: true, index_on: false, index_roots: Vec::new(), index_refresh: true, update_check: true, backup_auto: true, backup_keep: 10, backup_days: 1, backup_dir: String::new(), update_skip: String::new(), fmt_carry: true }
    }
}

/// Запис адресної книги FTP/SFTP.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct FtpSite {
    pub name: String,
    pub url: String,
}

/// Власний підпис, колір і закріплення вкладки.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct TabMeta {
    pub label: String,
    /// 0 — без кольору, інакше номер у `tools::LABELS` + 1.
    pub color: u8,
    pub locked: bool,
    /// Номер стосу вкладок (0.46.30): 0 — поза стосом; вкладки з однаковим номером стоять поруч.
    pub stack: u32,
}

/// Розкладка: набір вкладок обох панелей і видимих частин вікна.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct LayoutSave {
    pub name: String,
    pub tabs: [Vec<String>; 2],
    pub active_tab: [usize; 2],
    pub active: usize,
    pub dual: bool,
    pub tree: bool,
    pub viewer: bool,
    /// Власний формат кожної вкладки (стовпці, ширини, сортування) — у тому ж порядку, що й `tabs`.
    pub tab_fmts: [Vec<crate::format::FolderFormat>; 2],
    pub tab_meta: [Vec<TabMeta>; 2],
}

/// Віртуальна «тека» з посиланнями на файли з різних місць.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Collection {
    pub name: String,
    pub paths: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            tabs: [vec![String::new()], vec![]],
            tab_fmts: Default::default(),
            tab_meta: Default::default(),
            active_tab: [0, 0],
            active: 0,
            dual: true,
            tree: true,
            hidden: false,
            favorites: Vec::new(),
            window: None,
            window_rect: None,
            formats: Default::default(),
            folder_sizes: false,
            viewer: false,
            labels: Default::default(),
            status_marks: Default::default(),
            collections: Vec::new(),
            theme: Default::default(),
            toolbar_hidden: Vec::new(),
            toolbar_order: Vec::new(),
            custom: Vec::new(),
            hotkey: false,
            layouts: Vec::new(),
            keys: Default::default(),
            image_viewer: true,
            ftp_sites: Vec::new(),
            fav_bar: true,
            toolbar_size: 1,
            nav: NavPrefs::default(),
            find: Default::default(),
            find_presets: Vec::new(),
            find_open: false,
            find_height: 290.0,
            split_h: 0.5,
            split_v: 0.5,
            find_collapsed: false,
            manual_orders: Default::default(),
            drives_fmt: crate::format::FolderFormat::drives(),
            filters: Vec::new(),
            sync_tasks: Vec::new(),
            rename_presets: Vec::new(),
            rename_last: None,
            welcomed: false,
            tab_groups: Vec::new(),
            extra_windows: Vec::new(),
        }
    }
}

/// Тека налаштувань і даних «Теки»: поруч з exe (портативна версія й встановлення у звичайну
/// теку). Якщо exe лежить у захищеній теці (Program Files), куди програма писати не може, —
/// `%APPDATA%\Teka`.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let d = data_dir_for(&exe_dir);
        if d != exe_dir {
            let _ = std::fs::create_dir_all(&d);
        }
        d
    })
    .clone()
}

/// Де лежатимуть налаштування «Теки», встановленої в теку `exe_dir`.
pub fn data_dir_for(exe_dir: &std::path::Path) -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(a) if crate::system::protected_dir(exe_dir) => PathBuf::from(a).join("Teka"),
        _ => exe_dir.to_path_buf(),
    }
}

pub fn path() -> PathBuf {
    data_dir().join("teka.json")
}

impl Config {
    pub fn load() -> Self {
        let Ok(s) = std::fs::read_to_string(path()) else { return Self::default() };
        match serde_json::from_str(&s) {
            Ok(c) => c,
            Err(_) => {
                // пошкоджений файл не губити: під час виходу на його місце запишуться типові налаштування
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let _ = std::fs::copy(path(), path().with_file_name(format!("teka-broken-{secs}.json")));
                Self::default()
            }
        }
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            write_now(s);
        }
    }
    /// Підготувати до запису (0.42): пише `flush_due` не частіше ніж раз на секунду, а `flush` —
    /// одразу (завершення сеансу Windows). Так вкладки переживають перезавантаження без запису на кожен клік.
    pub fn save_later(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            *PENDING.lock().unwrap() = Some(s);
        }
    }
}

static PENDING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static LAST_WRITE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn write_now(s: String) {
    // свіжіший стан замінює відкладений
    PENDING.lock().unwrap().take();
    let _ = std::fs::write(path(), s);
    *LAST_WRITE.lock().unwrap() = Some(std::time::Instant::now());
}

/// Записати відкладене, якщо від попереднього запису минула секунда.
pub fn flush_due() {
    let due = LAST_WRITE.lock().unwrap().is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1));
    if due {
        flush();
    }
}

/// Записати відкладене негайно.
pub fn flush() {
    let s = PENDING.lock().unwrap().take();
    if let Some(s) = s {
        write_now(s);
    }
}
