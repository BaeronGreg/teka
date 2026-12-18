//! Елементи списку файлів, читання тек, сортування, форматування.

use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::win;

pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIRECTORY: u32 = 0x10;

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    /// Ключ сортування за назвою (`win::sort_key`): порівнювати байти швидше, ніж назви (0.46.2).
    pub skey: Vec<u8>,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    /// Розмір теки (обчислюється у фоні, див. sizes.rs); для файлів — None.
    pub dir_size: Option<u64>,
    /// Рівень вкладеності (розгорнуті теки в списку): 0 — сама тека панелі.
    pub depth: u8,
    /// Кольорова мітка (0 — немає), див. tools::LABELS.
    pub label: u8,
    /// Значок стану (0 — немає), див. tools::STATUSES.
    pub status: u8,
    pub attrs: u32,
    pub ext: String,
    pub type_name: String,
    pub accessed: Option<SystemTime>,
    /// Значення додаткових стовпців (див. columns.rs), з'являються у фоні.
    pub extra: Vec<(SortKey, ColVal)>,
}

/// Назва без розширення (для тек — уся назва).
pub fn stem(name: &str, is_dir: bool) -> &str {
    if is_dir {
        return name;
    }
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

impl Entry {
    /// Порожній елемент (для зразків і тестів).
    pub fn blank() -> Self {
        Entry {
            name: String::new(),
            skey: Vec::new(),
            path: std::path::PathBuf::new(),
            is_dir: false,
            size: 0,
            modified: None,
            created: None,
            dir_size: None,
            depth: 0,
            label: 0,
            status: 0,
            attrs: 0,
            ext: String::new(),
            type_name: String::new(),
            accessed: None,
            extra: Vec::new(),
        }
    }

    pub fn extra_val(&self, k: SortKey) -> Option<&ColVal> {
        self.extra.iter().find(|(x, _)| *x == k).map(|(_, v)| v)
    }

    pub fn hidden(&self) -> bool {
        self.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0
    }
    /// Розмір для показу й сортування: файл — завжди, тека — якщо вже обчислено.
    pub fn size_val(&self) -> Option<u64> {
        if self.is_dir {
            self.dir_size
        } else {
            Some(self.size)
        }
    }
}

/// Кеш локалізованих назв типів за розширенням.
#[derive(Default, Clone)]
pub struct TypeNames(HashMap<String, String>);

impl TypeNames {
    pub fn get(&mut self, ext: &str, is_dir: bool) -> String {
        let key = if is_dir { "/".to_string() } else { ext.to_string() };
        self.0.entry(key).or_insert_with(|| win::type_name(ext, is_dir)).clone()
    }
}

pub fn list_dir(dir: &Path, show_hidden: bool, types: &mut TypeNames) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let Ok(md) = e.metadata() else { continue };
        let attrs = md.file_attributes();
        if !show_hidden && attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
            continue;
        }
        let mut en = make_entry(e.path(), e.file_name().to_string_lossy().into_owned(), &md);
        en.type_name = types.get(&en.ext, en.is_dir);
        out.push(en);
    }
    Ok(out)
}

/// Назва для сортування — та, яку видно: особливі теки показуються мовою Windows («Downloads» —
/// «Завантаження»), і за справжньою назвою вони стояли б не на своєму місці (0.45).
fn sort_name(path: &Path, attrs: u32, name: &str, is_dir: bool) -> Vec<u8> {
    if is_dir { win::sort_key(&crate::icons::shown_name(path, Some(attrs), name)) } else { win::sort_key(name) }
}

/// Елемент з метаданих (без назви типу — її підставляє головний потік через `TypeNames`).
pub fn make_entry(path: PathBuf, name: String, md: &std::fs::Metadata) -> Entry {
    let attrs = md.file_attributes();
    let is_dir = attrs & ATTR_DIRECTORY != 0;
    let ext = if is_dir {
        String::new()
    } else {
        Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
    };
    Entry {
        skey: sort_name(&path, attrs, &name, is_dir),
        path,
        size: if is_dir { 0 } else { md.len() },
        modified: md.modified().ok(),
        created: md.created().ok(),
        accessed: md.accessed().ok(),
        extra: Vec::new(),
        dir_size: None,
        depth: 0,
        label: 0,
        status: 0,
        attrs,
        type_name: String::new(),
        ext,
        name,
        is_dir,
    }
}

/// Дочитати вміст розгорнутих у списку тек (рекурсивно).
pub fn list_expanded(out: &mut Vec<Entry>, expanded: &std::collections::HashSet<PathBuf>, show_hidden: bool, types: &mut TypeNames) {
    if expanded.is_empty() {
        return;
    }
    let mut stack: Vec<(PathBuf, u8)> = out.iter().filter(|e| e.is_dir && expanded.contains(&e.path)).map(|e| (e.path.clone(), 1)).collect();
    while let Some((d, depth)) = stack.pop() {
        if let Ok(v) = list_dir(&d, show_hidden, types) {
            for mut e in v {
                e.depth = depth;
                if e.is_dir && expanded.contains(&e.path) && depth < 32 {
                    stack.push((e.path.clone(), depth + 1));
                }
                out.push(e);
            }
        }
    }
}

/// Тека у фоновому потоці; готовий список забирає `App::poll_net` (або одразу `App::defer_net`).
/// `sort` — поточне сортування вкладки: потік вікна отримує вже впорядковане. `labels` — прочитати й мітки з потоків NTFS.
/// Мітки з потоків NTFS тут не читаються: кожна — окреме відкриття файлу (у System32 це 66 мс), тому
/// список показується одразу, а мітки дочитує `label_streams_bg` (0.46.3).
pub fn list_dir_bg(dir: PathBuf, expanded: std::collections::HashSet<PathBuf>, show_hidden: bool, sort: (SortKey, bool)) -> std::sync::mpsc::Receiver<Result<Vec<Entry>, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        win::com_init();
        // назви типів спільні для всіх читань: питати їх у Windows для кожної теки заново довго
        static TYPES: std::sync::Mutex<Option<TypeNames>> = std::sync::Mutex::new(None);
        let mut types = TYPES.lock().unwrap().clone().unwrap_or_default();
        // збережений, але не підключений мережевий диск — спершу підключити
        let r = win::connect_net_drive(&dir).and_then(|_| list_dir(&dir, show_hidden, &mut types));
        win::note_net_error(&dir, r.as_ref().err());
        let r = r.map_err(|e| io_err(&e)).map(|mut v| {
            list_expanded(&mut v, &expanded, show_hidden, &mut types);
            // стовпці, що обчислюються окремо, тут ще без значень — їх упорядкує вкладка
            if matches!(sort.0, SortKey::Name | SortKey::Size | SortKey::Type | SortKey::Modified | SortKey::Created | SortKey::Ext) {
                sort_entries(&mut v, sort.0, sort.1);
            }
            v
        });
        let _ = tx.send(r);
        win::wake();
        TYPES.lock().unwrap().get_or_insert_default().0.extend(types.0);
    });
    rx
}

/// Мітки з потоків NTFS — лише в теках розумного розміру (кожен файл — окреме читання).
pub const MAX_LABEL_FILES: usize = 5000;

/// Прочитати мітки з потоків NTFS у фоні: лише ненульові.
pub fn label_streams_bg(paths: Vec<PathBuf>) -> std::sync::mpsc::Receiver<std::collections::HashMap<PathBuf, u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let m = paths.into_iter().filter_map(|p| crate::tools::read_label_stream(&p).map(|l| (p, l))).collect();
        let _ = tx.send(m);
        win::wake();
    });
    rx
}

/// Підтеки для меню «›» і мережевих тек дерева: з SSD — одразу; з мережі й дисків, що засинають, — останні відомі (`None` — ще читаються),
/// а свіжі дочитує фоновий потік.
pub fn list_subdirs_bg(dir: &Path, show_hidden: bool) -> Option<Vec<(String, PathBuf)>> {
    use std::time::{Duration, Instant};
    type Subs = (Option<Vec<(String, PathBuf)>>, Option<Instant>);
    static SUBS: std::sync::Mutex<std::collections::BTreeMap<(PathBuf, bool), Subs>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    if !win::is_slow_path(dir) {
        return Some(list_subdirs(dir, show_hidden));
    }
    let local = !win::is_net_path(dir);
    let key = (dir.to_path_buf(), show_hidden);
    let mut m = SUBS.lock().unwrap();
    let (subs, read) = match m.get(&key) {
        // порожній список міг бути тому, що комп'ютер не відповів, — питати частіше
        Some((s, at)) => (s.clone(), at.is_some_and(|t| t.elapsed() > Duration::from_secs(if local { 2 } else if s.as_ref().is_some_and(|v| !v.is_empty()) { 60 } else { 15 }))),
        None => (None, true),
    };
    if read {
        m.insert(key.clone(), (subs.clone(), None));
        std::thread::spawn(move || {
            win::com_init();
            let v = list_subdirs(&key.0, key.1);
            SUBS.lock().unwrap().insert(key, (Some(v), Some(Instant::now())));
            win::wake();
        });
    }
    subs
}

/// Лише підтеки (для дерева та меню «›» у рядку шляху).
pub fn list_subdirs(dir: &Path, show_hidden: bool) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(Vec<u8>, String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            let a = md.file_attributes();
            if a & ATTR_DIRECTORY == 0 || (!show_hidden && a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0) {
                return None;
            }
            let n = e.file_name().to_string_lossy().into_owned();
            crate::cjk::note(&n);
            let p = e.path();
            Some((sort_name(&p, a, &n, true), n, p))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, n, p)| (n, p)).collect()
}

/// Значення додаткового стовпця (властивість Windows, контрольна сума): текст і число для сортування.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct ColVal {
    pub text: String,
    pub num: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SortKey {
    Name,
    Size,
    Type,
    Modified,
    Created,
    Ext,
    Attrs,
    /// Тека, де лежить елемент (корисно в результатах пошуку).
    Location,
    /// Кольорова мітка.
    Label,
    /// Назва без розширення.
    NameNoExt,
    /// Повний шлях.
    FullPath,
    /// Дата останнього доступу.
    Accessed,
    /// Властивість Windows: номер у `columns::PROPS`.
    Prop(u16),
    /// Контрольна сума: номер у `columns::HASHES`.
    Checksum(u8),
    /// Розмір на диску (з урахуванням кластерів і стиснення).
    SizeOnDisk,
    /// Вміст теки: кількість файлів і тек.
    DirCount,
    /// Вік: скільки часу минуло від зміни.
    Age,
    /// Ручне сортування (порядок перетягуванням, зберігається для теки).
    Manual,
    /// Значок стану (прапорець, важливе, готово…).
    Status,
    /// Власний стовпець з виразом: стабільний `id` з `evalcol::CustomCol`.
    Custom(u16),
    /// «Цей ПК»: вільне місце на диску.
    DriveFree,
    /// «Цей ПК»: заповнення диска (смуга).
    DriveUsed,
    /// «Цей ПК»: файлова система.
    FileSys,
    /// Кошик: звідки видалено (тека).
    DeletedFrom,
    /// Кошик: коли видалено.
    Deleted,
}

impl SortKey {
    pub fn title(self) -> &'static str {
        match self {
            SortKey::SizeOnDisk => crate::i18n::t("Розмір на диску"),
            SortKey::DirCount => crate::i18n::t("Вміст теки"),
            SortKey::Age => crate::i18n::t("Вік"),
            SortKey::Manual => crate::i18n::t("Вручну"),
            SortKey::Status => crate::i18n::t("Стан"),
            SortKey::Custom(id) => crate::evalcol::title(id),
            SortKey::DriveFree => crate::i18n::t("Вільно"),
            SortKey::DriveUsed => crate::i18n::t("Заповнено"),
            SortKey::FileSys => crate::i18n::t("ФС"),
            SortKey::DeletedFrom => crate::i18n::t("Звідки"),
            SortKey::Deleted => crate::i18n::t("Видалено"),
            SortKey::NameNoExt => crate::i18n::t("Назва без розширення"),
            SortKey::FullPath => crate::i18n::t("Повний шлях"),
            SortKey::Accessed => crate::i18n::t("Відкрито"),
            SortKey::Prop(i) => crate::columns::prop_title(i as usize),
            SortKey::Checksum(i) => crate::columns::HASHES.get(i as usize).copied().unwrap_or("?"),
            SortKey::Name => crate::i18n::t("Назва"),
            SortKey::Size => crate::i18n::t("Розмір"),
            SortKey::Type => crate::i18n::t("Тип"),
            SortKey::Modified => crate::i18n::t("Змінено"),
            SortKey::Created => crate::i18n::t("Створено"),
            SortKey::Ext => crate::i18n::t("Розширення"),
            SortKey::Attrs => crate::i18n::t("Атрибути"),
            SortKey::Location => crate::i18n::t("Тека"),
            SortKey::Label => crate::i18n::t("Мітка"),
        }
    }
    pub fn width(self) -> f32 {
        match self {
            SortKey::SizeOnDisk => 100.0,
            SortKey::DirCount => 130.0,
            SortKey::Age => 80.0,
            SortKey::Manual => 80.0,
            SortKey::Status => 110.0,
            SortKey::Custom(_) => 120.0,
            SortKey::DriveFree => 80.0,
            SortKey::DriveUsed => 110.0,
            SortKey::FileSys => 70.0,
            SortKey::DeletedFrom => 260.0,
            SortKey::Deleted => 118.0,
            SortKey::NameNoExt => 200.0,
            SortKey::FullPath => 320.0,
            SortKey::Accessed => 118.0,
            SortKey::Prop(i) => crate::columns::PROPS.get(i as usize).map_or(100.0, |p| p.3),
            SortKey::Checksum(i) => [80.0, 250.0, 300.0, 460.0][(i as usize).min(3)],
            SortKey::Name => 300.0,
            SortKey::Size => 80.0,
            SortKey::Type => 140.0,
            SortKey::Modified | SortKey::Created => 118.0,
            SortKey::Ext => 70.0,
            SortKey::Attrs => 60.0,
            SortKey::Location => 260.0,
            SortKey::Label => 100.0,
        }
    }
    /// Напрямок сортування за замовчуванням: великі/нові — зверху.
    pub fn default_asc(self) -> bool {
        !matches!(self, SortKey::Size | SortKey::Modified | SortKey::Created | SortKey::Accessed | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::DriveFree | SortKey::DriveUsed | SortKey::Deleted)
    }
    /// Вирівнювати значення праворуч (числа).
    pub fn right(self) -> bool {
        match self {
            SortKey::Size | SortKey::SizeOnDisk | SortKey::Age | SortKey::DriveFree => true,
            SortKey::Prop(i) => crate::columns::PROPS.get(i as usize).is_some_and(|p| p.4),
            SortKey::Custom(id) => crate::evalcol::right(id),
            _ => false,
        }
    }
}

/// Порядок за назвою: за ключем, якщо він є (готуються у фоні разом зі списком), інакше — як у Провіднику.
fn name_cmp(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    if !a.skey.is_empty() && !b.skey.is_empty() {
        a.skey.cmp(&b.skey)
    } else {
        win::cmp_logical(&win::wide(&a.name), &win::wide(&b.name))
    }
}

pub fn sort_entries(v: &mut [Entry], key: SortKey, asc: bool) {
    // власний стовпець: значення обчислюються один раз перед сортуванням
    if let SortKey::Custom(id) = key {
        for e in v.iter_mut() {
            let cv = crate::evalcol::col_val(id, e);
            match e.extra.iter_mut().find(|(k, _)| *k == key) {
                Some(x) => x.1 = cv,
                None => e.extra.push((key, cv)),
            }
        }
    }
    v.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            let name = || name_cmp(a, b);
            let o = match key {
                SortKey::Name => name(),
                SortKey::Size => a.size_val().cmp(&b.size_val()).then_with(name),
                SortKey::Type => a.type_name.to_lowercase().cmp(&b.type_name.to_lowercase()).then_with(name),
                SortKey::Modified => a.modified.cmp(&b.modified).then_with(name),
                SortKey::Created => a.created.cmp(&b.created).then_with(name),
                SortKey::Ext => a.ext.cmp(&b.ext).then_with(name),
                SortKey::Attrs => attrs_str(a.attrs).cmp(&attrs_str(b.attrs)).then_with(name),
                SortKey::Label => (a.label == 0).cmp(&(b.label == 0)).then(a.label.cmp(&b.label)).then_with(name),
                SortKey::Accessed => a.accessed.cmp(&b.accessed).then_with(name),
                SortKey::Status => (a.status == 0).cmp(&(b.status == 0)).then(a.status.cmp(&b.status)).then_with(name),
                SortKey::NameNoExt => win::cmp_logical(&win::wide(stem(&a.name, a.is_dir)), &win::wide(stem(&b.name, b.is_dir))).then_with(name),
                SortKey::FullPath => a.path.to_string_lossy().to_lowercase().cmp(&b.path.to_string_lossy().to_lowercase()),
                SortKey::Age => b.modified.cmp(&a.modified).then_with(name),
                // справжній порядок задає Tab::resort (список назв теки); тут — запасний за назвою
                SortKey::Manual | SortKey::DriveFree | SortKey::DriveUsed | SortKey::FileSys => name(),
                SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::Custom(_) | SortKey::DeletedFrom | SortKey::Deleted => {
                    // порожні — завжди в кінці; числа — як числа, решта — «природно»
                    let (x, y) = (a.extra_val(key), b.extra_val(key));
                    let empty = |v: Option<&ColVal>| v.is_none_or(|v| v.text.is_empty());
                    match (empty(x), empty(y)) {
                        (true, true) => name(),
                        (true, false) => return std::cmp::Ordering::Greater,
                        (false, true) => return std::cmp::Ordering::Less,
                        _ => {
                            let (x, y) = (x.unwrap(), y.unwrap());
                            match (x.num, y.num) {
                                (Some(p), Some(q)) => p.partial_cmp(&q).unwrap_or(std::cmp::Ordering::Equal),
                                _ => win::cmp_logical(&win::wide(&x.text.to_lowercase()), &win::wide(&y.text.to_lowercase())),
                            }
                            .then_with(name)
                        }
                    }
                }
                SortKey::Location => a
                    .path
                    .parent()
                    .map(|p| p.to_string_lossy().to_lowercase())
                    .cmp(&b.path.parent().map(|p| p.to_string_lossy().to_lowercase()))
                    .then_with(name),
            };
            if asc {
                o
            } else {
                o.reverse()
            }
        })
    });
}

/// Атрибути: R — лише читання, H — прихований, S — системний, A — архівний, C — стиснений, E — шифрований.
pub fn attrs_str(a: u32) -> String {
    [(0x1, 'R'), (0x2, 'H'), (0x4, 'S'), (0x20, 'A'), (0x800, 'C'), (0x4000, 'E')]
        .iter()
        .filter(|(m, _)| a & m != 0)
        .map(|(_, c)| *c)
        .collect()
}

/// Група елемента: (порядок групи, назва). Групи впорядковуються за порядком, потім назвою.
pub fn group_of(e: &Entry, g: crate::format::GroupKey, today: Option<i64>) -> (u32, String) {
    use crate::format::GroupKey as G;
    match g {
        G::None => (0, String::new()),
        G::Kind => {
            if e.is_dir {
                (0, crate::i18n::t("Теки").into())
            } else {
                (1, crate::i18n::t("Файли").into())
            }
        }
        G::Type => (if e.is_dir { 0 } else { 1 }, e.type_name.clone()),
        G::Letter => match e.name.chars().next() {
            Some(c) if c.is_alphabetic() => (1, c.to_uppercase().collect()),
            Some(c) if c.is_ascii_digit() => (0, "0–9".into()),
            _ => (2, crate::i18n::t("Інші символи").into()),
        },
        G::Label => match e.label {
            0 => (99, crate::i18n::t("Без мітки").into()),
            l => (l as u32, crate::tools::label_name(l).into()),
        },
        G::Size => match e.size_val() {
            None => (0, crate::i18n::t("Теки").into()),
            Some(0) => (1, crate::i18n::t("Порожні").into()),
            Some(s) if s < 16 << 10 => (2, crate::i18n::t("Крихітні (до 16 КБ)").into()),
            Some(s) if s < 1 << 20 => (3, crate::i18n::t("Малі (16 КБ – 1 МБ)").into()),
            Some(s) if s < 128 << 20 => (4, crate::i18n::t("Середні (1 – 128 МБ)").into()),
            Some(s) if s < 1 << 30 => (5, crate::i18n::t("Великі (128 МБ – 1 ГБ)").into()),
            Some(_) => (6, crate::i18n::t("Величезні (понад 1 ГБ)").into()),
        },
        G::Modified => date_group(e.modified, today),
        G::Col(k) => match k {
            SortKey::Name => group_of(e, G::Letter, today),
            SortKey::Size => group_of(e, G::Size, today),
            SortKey::Type => group_of(e, G::Type, today),
            SortKey::Label => group_of(e, G::Label, today),
            SortKey::Status => match e.status {
                0 => (99, crate::i18n::t("Без значка").into()),
                s => (s as u32, crate::tools::status_name(s).to_string()),
            },
            SortKey::Modified | SortKey::Age => date_group(e.modified, today),
            SortKey::Created => date_group(e.created, today),
            SortKey::Accessed => date_group(e.accessed, today),
            SortKey::Ext => match e.ext.as_str() {
                _ if e.is_dir => (0, crate::i18n::t("Теки").into()),
                "" => (2, crate::i18n::t("Без розширення").into()),
                x => (1, x.to_uppercase()),
            },
            SortKey::Attrs => (0, attrs_str(e.attrs)),
            SortKey::Location | SortKey::FullPath => (0, e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()),
            SortKey::NameNoExt | SortKey::Manual | SortKey::DriveFree | SortKey::DriveUsed | SortKey::FileSys => group_of(e, G::Letter, today),
            SortKey::Custom(id) => match crate::evalcol::col_val(id, e).text {
                t if t.is_empty() => (2, crate::i18n::t("(порожньо)").into()),
                t => (1, t),
            },
            SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::DeletedFrom | SortKey::Deleted => match e.extra_val(k) {
                Some(v) if !v.text.is_empty() => (1, v.text.clone()),
                Some(_) => (2, crate::i18n::t("(порожньо)").into()),
                None => (3, crate::i18n::t("(ще читається…)").into()),
            },
        },
    }
}

/// Група за датою: сьогодні, вчора, цього тижня….
fn date_group(t: Option<SystemTime>, today: Option<i64>) -> (u32, String) {
    {
        {
            let (Some(today), Some(d)) = (today, t.and_then(win::local_day)) else {
                return (9, crate::i18n::t("Без дати").into());
            };
            let (ty, tm, _) = civil(today);
            let (dy, dm, _) = civil(d);
            match today - d {
                a if a < 0 => (0, crate::i18n::t("У майбутньому").into()),
                0 => (1, crate::i18n::t("Сьогодні").into()),
                1 => (2, crate::i18n::t("Вчора").into()),
                2..=6 => (3, crate::i18n::t("Цього тижня").into()),
                _ if dy == ty && dm == tm => (4, crate::i18n::t("Цього місяця").into()),
                _ if dy == ty => (5, crate::i18n::t("Цього року").into()),
                _ if dy == ty - 1 => (6, crate::i18n::t("Минулого року").into()),
                _ => (7, crate::i18n::t("Давно").into()),
            }
        }
    }
}

/// Вік від зміни: «5 хв», «3 год», «12 дн.», «4 міс.», «2 р.».
pub fn age_str(t: Option<SystemTime>) -> String {
    let Some(d) = t.and_then(|t| SystemTime::now().duration_since(t).ok()) else { return String::new() };
    let s = d.as_secs();
    match s {
        0..=59 => crate::tr!("{s} с", s),
        60..=3599 => crate::tr!("{} хв", s / 60),
        3600..=86_399 => crate::tr!("{} год", s / 3600),
        86_400..=2_591_999 => crate::tr!("{} дн.", s / 86_400),
        2_592_000..=31_535_999 => crate::tr!("{} міс.", s / 2_592_000),
        _ => crate::tr!("{} р.", s / 31_536_000),
    }
}

/// Номер дня (від 1970-01-01) → (рік, місяць, день).
fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------------------------------------------------------------- форматування

pub fn fmt_size(b: u64) -> String {
    const U: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    if b < 1024 {
        return crate::tr!("{b} Б", b);
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    let s = if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let s = if crate::i18n::decimal_comma() { s.replace('.', ",") } else { s };
    format!("{} {}", s, crate::i18n::t(U[i]))
}

pub fn fmt_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => win::local_time_string(t).unwrap_or_default(),
        None => String::new(),
    }
}

/// Українська множина: plural(5, "тека", "теки", "тек") -> "5 тек".
pub fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    format!("{n} {}", crate::i18n::plural_word(n, one, few, many))
}

/// Повідомлення про помилку вводу-виводу українською для типових кодів Windows.
pub fn io_err(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(2) => crate::i18n::t("Файл не знайдено").into(),
        Some(3) => crate::i18n::t("Шлях не знайдено").into(),
        Some(5) => crate::i18n::t("Доступ заборонено").into(),
        Some(21) => crate::i18n::t("Пристрій не готовий").into(),
        Some(32) => crate::i18n::t("Файл використовується іншою програмою").into(),
        Some(86) | Some(1326) | Some(2202) => crate::i18n::t("Сервер не прийняв ім'я користувача або пароль").into(),
        Some(53) | Some(67) => crate::i18n::t("Мережевий шлях не знайдено").into(),
        Some(80) | Some(183) => crate::i18n::t("Об'єкт з такою назвою вже існує").into(),
        Some(123) => crate::i18n::t("Неприпустима назва").into(),
        Some(145) => crate::i18n::t("Тека не порожня").into(),
        Some(1920) => crate::i18n::t("Файл недоступний системі").into(),
        _ => e.to_string(),
    }
}
