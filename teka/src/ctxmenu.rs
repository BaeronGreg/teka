//! Teka's items for the right click. Shown in one combined Windows menu (first the items of Explorer and other
//! programs, below them — Teka's).

use std::path::{Path, PathBuf};

use crate::app::Action;
use crate::format::{FolderFormat, GroupKey, ViewMode};
use crate::model::SortKey;
use crate::pane::{Loc, Tab};
use crate::tools::{join_parts, LinkKind};

pub enum MI {
    Item { text: String, key: String, action: Action, checked: bool, enabled: bool },
    /// An item with a coloured dot (labels): a native menu does not colour the text — draw an icon.
    Color { text: String, action: Action, rgb: [u8; 3] },
    /// An item with an icon of the menu set (status icons): the name of the icon and the colour.
    Icon { text: String, action: Action, icon: &'static str, rgb: [u8; 3] },
    /// A program from “Open with ▸”: the name as it is (not translated) and its icon.
    App { text: String, action: Action, icon: Option<(usize, usize, Vec<u8>)> },
    Sep,
    Sub(String, Vec<MI>),
}

/// “Open with ▸”: programs suggested by Windows, and “Choose another app” — the Windows window where the default
/// program can be chosen too (0.46.8).
fn open_with_group(path: &std::path::Path) -> Vec<MI> {
    let mut sub: Vec<MI> = crate::win::open_with_apps(path)
        .into_iter()
        .map(|a| MI::App { text: a.name, action: Action::OpenWithApp(path.to_path_buf(), a.id), icon: a.icon })
        .collect();
    if !sub.is_empty() {
        sub.push(MI::Sep);
    }
    sub.push(item("Вибрати іншу програму", "", Action::ChooseDefault(path.to_path_buf())));
    vec![MI::Sub("Відкрити за допомогою".into(), sub)]
}

pub fn item(text: &str, key: &str, action: Action) -> MI {
    MI::Item { text: text.into(), key: key.into(), action, checked: false, enabled: true }
}

fn check(text: &str, on: bool, action: Action) -> MI {
    MI::Item { text: text.into(), key: String::new(), action, checked: on, enabled: true }
}

/// What was clicked with the right button.
#[derive(Clone, Debug)]
pub enum MenuTarget {
    /// Selected items of the active tab.
    Selection,
    /// An empty spot of a folder.
    Background(PathBuf),
    /// An empty spot of a virtual pane (search, collection).
    VirtualBg,
    /// A drive in “This PC”.
    Drive(PathBuf),
    /// A folder in the tree (path, whether it is an item of “Favorites”).
    Tree(PathBuf, bool),
    /// A part of the path bar (0.44.18): a folder, a drive, an archive or a place inside an archive or on a server.
    Crumb(Loc),
    /// “This PC”, “Network” or the Recycle Bin in the tree (0.45.1).
    Place(Loc),
}

/// The “View” menu: mode, thumbnails, columns, sorting, grouping.
pub fn view_items(pi: usize, f: &FolderFormat) -> Vec<MI> {
    let mut thumbs = Vec::new();
    for (s, n) in [(64.0, "Малі"), (96.0, "Середні"), (128.0, "Великі"), (192.0, "Дуже великі"), (256.0, "Величезні")] {
        thumbs.push(check(n, f.thumb == s && f.view == ViewMode::Thumbs, Action::ThumbSize(pi, s)));
    }
    let cols = crate::columns::CATS
        .iter()
        .enumerate()
        .filter(|(ci, _)| !crate::columns::cat_keys(*ci).is_empty())
        .map(|(ci, cat)| {
            let items = crate::columns::cat_keys(ci).into_iter().filter(|k| *k != SortKey::Name).map(|k| check(k.title(), f.cols.contains(&k), Action::ToggleCol(pi, k))).collect();
            MI::Sub(cat.to_string(), items)
        })
        .collect();
    let mut keys = vec![SortKey::Name, SortKey::Size, SortKey::Modified, SortKey::Type];
    for k in &f.cols {
        if !keys.contains(k) {
            keys.push(*k);
        }
    }
    let mut sort: Vec<MI> = keys
        .into_iter()
        .map(|k| {
            let t = if f.sort == k { format!("{} {}", k.title(), if f.asc { "▲" } else { "▼" }) } else { k.title().into() };
            check(&t, f.sort == k, Action::Sort(pi, k))
        })
        .collect();
    sort.push(MI::Sep);
    sort.push(check("Зворотний порядок", !f.asc, Action::ReverseSort(pi)));
    let mut group: Vec<MI> = GroupKey::ALL.into_iter().map(|(g, n)| check(n, f.group == g, Action::SetGroup(pi, g))).collect();
    group.push(MI::Sub("За стовпцем".into(), f.cols.iter().map(|k| check(k.title(), f.group == GroupKey::Col(*k), Action::SetGroup(pi, GroupKey::Col(*k)))).collect()));
    if f.group != GroupKey::None {
        group.push(MI::Sep);
        for (i, n) in GroupKey::ORDERS.iter().enumerate() {
            group.push(check(n, f.group_order == i as u8, Action::GroupOrder(pi, i as u8)));
        }
        group.push(MI::Sep);
        group.push(item("Розгорнути всі групи", "", Action::AllGroups(pi, true)));
        group.push(item("Згорнути всі групи", "", Action::AllGroups(pi, false)));
    }
    vec![
        check("Деталі\tCtrl+1", f.view == ViewMode::Details, Action::SetView(pi, ViewMode::Details)),
        check("Мініатюри\tCtrl+2", f.view == ViewMode::Thumbs, Action::SetView(pi, ViewMode::Thumbs)),
        MI::Sub("Розмір мініатюр".into(), thumbs),
        MI::Sep,
        MI::Sub("Стовпці".into(), cols),
        MI::Sub("Сортувати за".into(), sort),
        MI::Sub("Групувати за".into(), group),
        item("Формат теки…", "", Action::EditFormat(pi)),
    ]
}

fn label_items() -> Vec<MI> {
    let mut v: Vec<MI> = crate::tools::labels()
        .iter()
        .enumerate()
        .map(|(i, (n, c))| MI::Color { text: n.to_string(), action: Action::SetLabel(i as u8 + 1), rgb: [c.r(), c.g(), c.b()] })
        .collect();
    v.push(MI::Sep);
    v.push(item("Без мітки", "", Action::SetLabel(0)));
    v
}

fn status_items() -> Vec<MI> {
    let mut v: Vec<MI> = crate::tools::STATUSES
        .iter()
        .enumerate()
        .map(|(i, (g, n))| {
            let c = crate::menuicons::tone_color(crate::tools::STATUS_TONES[i]);
            MI::Icon { text: n.to_string(), action: Action::SetStatus(i as u8 + 1), icon: g, rgb: [c.r(), c.g(), c.b()] }
        })
        .collect();
    v.push(MI::Sep);
    v.push(item("Без значка", "", Action::SetStatus(0)));
    v
}

fn coll_items(colls: &[String], in_coll: bool) -> Vec<MI> {
    let mut v: Vec<MI> = colls.iter().map(|n| item(&crate::tr!("Додати до «{n}»", n), "", Action::AddToCollection(n.clone()))).collect();
    v.push(item("Нова колекція з вибраних…", "", Action::NewCollection(true)));
    if in_coll {
        v.push(MI::Sep);
        v.push(item("Прибрати з колекції", "Del", Action::RemoveFromCollection));
    }
    v
}

fn tool_items(single_file: Option<&Path>) -> Vec<MI> {
    let links = [LinkKind::Shortcut, LinkKind::Hard, LinkKind::Symbolic, LinkKind::Junction]
        .into_iter()
        .map(|k| item(k.title(), "", Action::MakeLink(k)))
        .collect();
    let mut v = vec![item("Атрибути й дати…", "", Action::OpenAttrs), MI::Sub("Створити посилання в іншій панелі".into(), links)];
    if let Some(f) = single_file {
        v.push(item("Розбити файл на частини…", "", Action::StartSplit));
        if join_parts(f).is_some() {
            v.push(item("Об'єднати частини", "", Action::JoinParts));
        }
    }
    v
}

/// The compact menu: a few of Teka's most needed items, the rest — in the “More Teka” submenu.
/// `top` — items that stay on top (e.g. “Open in new tab”, “Label”).
fn compact(full: Vec<MI>, top: Vec<MI>) -> Vec<MI> {
    let mut v = top;
    v.push(MI::Sub("Ще «Теки»".into(), full));
    v
}

/// Items for the selected files and folders. `full` — the full menu (otherwise compact).
pub fn selection_items(pi: usize, tab: &Tab, colls: &[String], full: bool) -> Vec<MI> {
    let all = selection_items_full(pi, tab, colls);
    if full || matches!(tab.loc, Loc::Ftp(..) | Loc::Archive(..) | Loc::Recycle | Loc::Network(_)) {
        return all;
    }
    let sel = tab.selection();
    let mut top = Vec::new();
    if let Some(e) = tab.entries.iter().find(|e| sel.len() == 1 && sel.contains(&e.path) && !e.is_dir) {
        top.extend(open_with_group(&e.path));
    }
    if let Some(e) = tab.entries.iter().find(|e| sel.len() == 1 && sel.contains(&e.path) && e.is_dir) {
        top.push(item("Відкрити в новій вкладці", "", Action::NewTab(pi, Loc::Dir(e.path.clone()))));
    }
    if let Some(e) = tab.entries.iter().find(|e| sel.len() == 1 && sel.contains(&e.path)).filter(|_| tab.loc.is_virtual()) {
        top.push(item("Відкрити теку з файлом", "", Action::Reveal(pi, e.path.clone())));
    }
    top.push(item("Копіювати назви", "", Action::CopyNames));
    top.push(item("Копіювати повні шляхи", "", Action::CopyPath));
    top.push(MI::Sep);
    top.push(MI::Sub("Мітка".into(), label_items()));
    top.push(MI::Sub("Значок стану".into(), status_items()));
    compact(all, top)
}

fn selection_items_full(pi: usize, tab: &Tab, colls: &[String]) -> Vec<MI> {
    let sel = tab.selection();
    if let Loc::Recycle = &tab.loc {
        return vec![
            item("Відновити", "", Action::RecycleRestore),
            item("Видалити назавжди", "Del", Action::Delete(true)),
            MI::Sep,
            item("Копіювати назви", "", Action::CopyNames),
            MI::Sep,
            item("Очистити Кошик", "", Action::EmptyRecycleBin),
        ];
    }
    if let (Loc::Network(_), Some(dev)) = (&tab.loc, sel.first().filter(|p| crate::network::is_device(p))) {
        return vec![
            item("Відкрити", "Enter", Action::Open(pi, dev.clone(), false)),
            MI::Sep,
            item("Відкрити «Мережу» в Провіднику", "", Action::OpenShell("shell:NetworkPlacesFolder".into())),
        ];
    }
    if let Loc::Network(_) = &tab.loc {
        let mut v = vec![item("Відкрити в новій вкладці", "", Action::NewTab(pi, Loc::Dir(sel.first().cloned().unwrap_or_default()))), item("Копіювати шлях", "", Action::CopyPath), MI::Sep];
        if let Some(p) = sel.first().filter(|p| sel.len() == 1 && crate::network::share_server(p).is_some()) {
            v.push(item("Підключити як диск…", "", Action::NetMap(Some(p.clone()))));
        }
        v.push(item("Відкрити «Мережу» в Провіднику", "", Action::OpenShell("shell:NetworkPlacesFolder".into())));
        return v;
    }
    if let Loc::Ftp(..) = &tab.loc {
        return vec![
            item("Завантажити в іншу панель", "", Action::TransferToOther(false)),
            item("Перейменувати", "F2", Action::StartRename),
            item("Видалити з сервера", "Del", Action::Delete(true)),
            MI::Sep,
            server_new(),
            MI::Sep,
            item("Копіювати шлях", "", Action::CopyPath),
            item("Копіювати назви", "", Action::CopyNames),
        ];
    }
    if let Loc::Archive(..) = &tab.loc {
        return vec![
            item("Розпакувати в іншу панель", "", Action::TransferToOther(false)),
            item("Розпакувати весь архів в іншу панель", "", Action::ExtractAll(true)),
            MI::Sep,
            item("Копіювати назви", "", Action::CopyNames),
        ];
    }
    let entries: Vec<_> = tab.entries.iter().filter(|e| sel.contains(&e.path)).collect();
    let single = (entries.len() == 1).then(|| entries[0]);
    let in_coll = matches!(tab.loc, Loc::Collection(_));
    let mut v = Vec::new();
    if let Some(e) = single.filter(|e| !e.is_dir) {
        v.extend(open_with_group(&e.path));
    }
    if let Some(e) = single.filter(|e| e.is_dir) {
        v.push(item("Відкрити в новій вкладці", "", Action::NewTab(pi, Loc::Dir(e.path.clone()))));
        v.push(item("Відкрити в іншій панелі", "", Action::Navigate(1 - pi, Loc::Dir(e.path.clone()))));
    }
    if let Some(e) = single.filter(|_| tab.loc.is_virtual()) {
        v.push(item("Відкрити теку з файлом", "", Action::Reveal(pi, e.path.clone())));
    }
    if entries.iter().any(|e| e.is_dir) {
        v.push(item("Обчислити розмір", "", Action::ComputeSizes));
    }
    if !v.is_empty() {
        v.push(MI::Sep);
    }
    v.push(item("Копіювати в іншу панель", "", Action::TransferToOther(false)));
    v.push(item("Перемістити в іншу панель", "", Action::TransferToOther(true)));
    v.push(MI::Sep);
    v.push(item("Пакетне перейменування…", "Shift+F2", Action::StartBatchRename));
    if in_coll {
        v.push(item("Прибрати з колекції", "Del", Action::RemoveFromCollection));
    }
    v.push(MI::Sub("Мітка".into(), label_items()));
    v.push(MI::Sub("Значок стану".into(), status_items()));
    v.push(MI::Sub("Колекція".into(), coll_items(colls, in_coll)));
    if let Some(e) = single.filter(|e| !e.is_dir && crate::archive::is_archive(&e.path)) {
        v.push(item("Відкрити архів як теку", "Enter", Action::Navigate(pi, Loc::Archive(e.path.clone(), String::new()))));
        v.push(item("Розпакувати сюди (у теку з назвою архіву)", "", Action::ExtractAll(false)));
        v.push(item("Розпакувати в іншу панель", "", Action::ExtractAll(true)));
    }
    if entries.iter().any(|e| crate::imaging::is_photo(&e.path)) {
        v.push(item("Перетворити зображення…", "", Action::StartConvert));
    }
    if let Some(e) = single.filter(|e| !e.is_dir) {
        v.push(item("Переглянути в «Теці»", "Shift+Enter", Action::ViewImage(pi, e.path.clone())));
    }
    v.push(item("Стиснути в архів…", "", Action::StartZip));
    v.push(MI::Sub("Інструменти".into(), tool_items(single.filter(|e| !e.is_dir).map(|e| e.path.as_path()))));
    v.push(MI::Sep);
    v.push(item("Копіювати шлях", "", Action::CopyPath));
    v.push(item("Копіювати назви", "", Action::CopyNames));
    if let Some(e) = single.filter(|e| e.is_dir) {
        v.push(item("Додати в обране", "", Action::AddFavorite(e.path.clone())));
    }
    if !in_coll {
        v.push(item("Видалити назавжди", "Shift+Del", Action::Delete(true)));
    }
    v
}

/// “New ▸” on a server: the menu of Windows does not work there.
fn server_new() -> MI {
    MI::Sub("Створити".into(), vec![item("Нова тека", "F7", Action::StartNewFolder), item("Текстовий документ", "", Action::StartNewFile)])
}

/// Items for an empty spot of a folder (or a virtual pane if `dir` is None).
pub fn background_items(pi: usize, tab: &Tab, dir: Option<&Path>) -> Vec<MI> {
    let list = vec![
        item("Зведення типів файлів…", "", Action::TypeSummary),
        item("Експортувати в CSV…", "", Action::ExportList),
        item("Копіювати список (для Excel)", "", Action::CopyList),
    ];
    let mut v = Vec::new();
    if dir.is_some() {
        v.push(item("Вставити", "Ctrl+V", Action::Paste));
        v.push(item("Нова тека", "F7", Action::StartNewFolder));
        v.push(MI::Sep);
    }
    if let Loc::Ftp(..) = &tab.loc {
        v.push(server_new());
        v.push(MI::Sep);
    }
    v.push(MI::Sub("Вигляд".into(), view_items(pi, &tab.fmt)));
    v.push(item("Виділити все", "Ctrl+A", Action::SelectAll));
    v.push(item("Виділити за шаблоном…", "+", Action::StartSelectPattern(false)));
    v.push(item("Оновити", "F5", Action::Refresh(pi)));
    v.push(MI::Sep);
    v.push(item("Знайти файли тут…", "Ctrl+Shift+F", Action::OpenSearch));
    let flat = matches!(&tab.loc, Loc::Search(s, _) if s.flat);
    if dir.is_some() || flat {
        v.push(check("Плоский вигляд (усі файли підтек)\tCtrl+Shift+E", flat, Action::ToggleFlat(pi)));
    }
    if let Loc::Archive(..) = &tab.loc {
        v.push(item("Розпакувати весь архів в іншу панель", "", Action::ExtractAll(true)));
    }
    if let Loc::Recycle = &tab.loc {
        v.push(item("Очистити Кошик", "", Action::EmptyRecycleBin));
        v.push(item("Відкрити Кошик у Провіднику", "", Action::OpenShell("shell:RecycleBinFolder".into())));
    }
    if let Loc::Network(_) = &tab.loc {
        v.push(item("Підключити мережевий диск…", "", Action::NetMap(None)));
        v.push(item("Відкрити «Мережу» в Провіднику", "", Action::OpenShell("shell:NetworkPlacesFolder".into())));
    }
    v.push(MI::Sub("Список".into(), list));
    if let Some(d) = dir {
        v.push(MI::Sep);
        v.push(item("Відкрити термінал тут", "", Action::Terminal));
        v.push(item("Додати теку в обране", "", Action::AddFavorite(d.to_path_buf())));
        v.push(item("Копіювати шлях", "", Action::CopyPath));
    }
    v
}

pub fn drive_items(pi: usize, root: &Path, full: bool) -> Vec<MI> {
    let all = drive_items_full(pi, root);
    if full {
        return all;
    }
    let mut top = vec![item("Відкрити в новій вкладці", "", Action::NewTab(pi, Loc::Dir(root.to_path_buf())))];
    top.extend(forget_drive(root));
    compact(all, top)
}

/// For a saved but not connected network drive: a connected one is disconnected with the item of the Windows menu.
fn forget_drive(root: &Path) -> Option<MI> {
    crate::win::is_unconnected(root).then(|| item("Прибрати мережевий диск", "", Action::NetUnmap(Some(root.to_path_buf()))))
}

fn drive_items_full(pi: usize, root: &Path) -> Vec<MI> {
    let l = Loc::Dir(root.to_path_buf());
    let mut v = vec![
        item("Відкрити в новій вкладці", "", Action::NewTab(pi, l.clone())),
        item("Відкрити в іншій панелі", "", Action::Navigate(1 - pi, l)),
        item("Знайти дублікати на диску…", "", Action::OpenDupesAt(root.to_path_buf())),
        MI::Sep,
        item("Додати в обране", "", Action::AddFavorite(root.to_path_buf())),
    ];
    v.extend(forget_drive(root));
    v
}

pub fn tree_items(pi: usize, path: &Path, fav: bool, full: bool) -> Vec<MI> {
    let all = tree_items_full(pi, path, fav);
    if full {
        return all;
    }
    compact(all, vec![item("Відкрити в новій вкладці", "", Action::NewTab(pi, Loc::Dir(path.to_path_buf())))])
}

fn tree_items_full(pi: usize, path: &Path, fav: bool) -> Vec<MI> {
    let l = Loc::Dir(path.to_path_buf());
    let mut v = vec![
        item("Відкрити в новій вкладці", "", Action::NewTab(pi, l.clone())),
        item("Відкрити в іншій панелі", "", Action::Navigate(1 - pi, l)),
        item("Перейменувати\tF2", "", Action::RenamePath(path.to_path_buf())),
        item("Згорнути все, крім шляху", "", Action::TreeCollapseOthers),
        MI::Sep,
    ];
    if fav {
        v.push(item("Прибрати з обраного", "", Action::RemoveFavorite(path.to_path_buf())));
    } else {
        v.push(item("Додати в обране", "", Action::AddFavorite(path.to_path_buf())));
    }
    v
}

/// The menu of a part of the path bar. Windows items are added if it is a file or folder on disk (`crumb_file`).
pub fn crumb_items(pi: usize, loc: &Loc) -> Vec<MI> {
    let mut v = vec![item("Відкрити в новій вкладці", "", Action::NewTab(pi, loc.clone())), item("Відкрити в іншій панелі", "", Action::Navigate(1 - pi, loc.clone()))];
    match loc {
        Loc::Archive(z, inner) if inner.is_empty() => {
            v.push(item("Відкрити теку з файлом", "", Action::Reveal(pi, z.clone())));
        }
        Loc::Dir(p) if p.parent().is_some() => {
            v.push(item("Додати в обране", "", Action::AddFavorite(p.clone())));
        }
        _ => {}
    }
    v
}

/// The menu of “This PC”, “Network” and the Recycle Bin in the tree.
pub fn place_items(pi: usize, loc: &Loc) -> Vec<MI> {
    let mut v = vec![
        item("Відкрити", "", Action::Navigate(pi, loc.clone())),
        item("Відкрити в новій вкладці", "", Action::NewTab(pi, loc.clone())),
        item("Відкрити в іншій панелі", "", Action::Navigate(1 - pi, loc.clone())),
        MI::Sep,
    ];
    let shell = |s: &str| Action::OpenShell(s.into());
    match loc {
        Loc::Recycle => {
            v.push(item("Очистити Кошик", "", Action::EmptyRecycleBin));
            v.push(MI::Sep);
            v.push(item("Відкрити Кошик у Провіднику", "", shell("shell:RecycleBinFolder")));
        }
        Loc::Network(_) => {
            v.push(item("Підключити мережевий диск…", "", Action::NetMap(None)));
            v.push(item("Відкрити «Мережу» в Провіднику", "", shell("shell:NetworkPlacesFolder")));
        }
        _ => {
            v.push(item("Підключити мережевий диск…", "", Action::NetMap(None)));
            v.push(item("Відкрити в Провіднику", "", shell("shell:MyComputerFolder")));
        }
    }
    v
}

/// The file or folder on disk that a part of the path stands for.
pub fn crumb_file(loc: &Loc) -> Option<PathBuf> {
    match loc {
        Loc::Dir(p) => Some(p.clone()),
        Loc::Archive(z, inner) if inner.is_empty() => Some(z.clone()),
        _ => None,
    }
}

// ---- Customizing Teka's items (0.32): hiding and order ----

/// Kinds of the menu for the settings: (key, name).
pub const KINDS: &[(&str, &str)] = &[
    ("sel", "Вибрані файли й теки"),
    ("bg", "Порожнє місце теки"),
    ("drive", "Диск у «Цей ПК»"),
    ("tree", "Тека в дереві"),
];

/// The submenu of the compact menu with the rest of the items — it cannot be hidden.
pub const MORE: &str = "Ще «Теки»";

impl MenuTarget {
    /// Key of the menu kind (see `KINDS`).
    pub fn kind(&self) -> &'static str {
        match self {
            MenuTarget::Selection => "sel",
            MenuTarget::Background(_) | MenuTarget::VirtualBg => "bg",
            MenuTarget::Drive(_) => "drive",
            MenuTarget::Tree(..) | MenuTarget::Crumb(_) | MenuTarget::Place(_) => "tree",
        }
    }
}

/// Add the custom buttons (`CustomCmd.in_ctx`) as a separate group: before “More Teka ▸” or at the end (0.34).
/// `on` — the path of a tree node or drive (0.35): then the button acts on it, not on the pane's selection.
pub fn with_custom(mut items: Vec<MI>, customs: &[(usize, String)], on: Option<&Path>) -> Vec<MI> {
    if customs.is_empty() {
        return items;
    }
    let at = match items.last() {
        Some(MI::Sub(t, _)) if t == MORE => items.len() - 1,
        _ => items.len(),
    };
    let mut add = Vec::new();
    if at > 0 {
        add.push(MI::Sep);
    }
    add.extend(customs.iter().map(|(i, l)| {
        item(l, "", match on {
            Some(p) => Action::RunCustomOn(*i, p.to_path_buf()),
            None => Action::RunCustom(*i),
        })
    }));
    if at < items.len() {
        add.push(MI::Sep);
    }
    items.splice(at..at, add);
    items
}

/// Name of an item without the key (“Rename\tF2” → “Rename”).
pub fn label_of(mi: &MI) -> Option<&str> {
    match mi {
        MI::Item { text, .. } | MI::Color { text, .. } | MI::Icon { text, .. } | MI::App { text, .. } | MI::Sub(text, _) => Some(text.split('\t').next().unwrap_or("").trim()),
        MI::Sep => None,
    }
}

/// The hiding key: “kind/name”.
pub fn hide_key(kind: &str, label: &str) -> String {
    format!("{kind}/{label}")
}

/// Hide items and rearrange them by the saved order of the kind (within a group between separators); the same inside
/// “More Teka ▸”. Extra separators are removed.
pub fn customize(items: Vec<MI>, kind: &str, hidden: &[String], order: &std::collections::BTreeMap<String, Vec<String>>) -> Vec<MI> {
    if hidden.is_empty() && !order.contains_key(kind) {
        return items;
    }
    let saved = order.get(kind);
    let pos = |mi: &MI| -> usize {
        let l = label_of(mi).unwrap_or("");
        saved.and_then(|s| s.iter().position(|x| x == l)).unwrap_or(usize::MAX)
    };
    let mut groups: Vec<Vec<MI>> = vec![Vec::new()];
    for mi in items {
        match mi {
            MI::Sep => groups.push(Vec::new()),
            MI::Sub(t, sub) if t == MORE => groups.last_mut().unwrap().push(MI::Sub(t, customize(sub, kind, hidden, order))),
            mi => {
                let l = label_of(&mi).unwrap_or("");
                if !hidden.iter().any(|h| *h == hide_key(kind, l)) {
                    groups.last_mut().unwrap().push(mi);
                }
            }
        }
    }
    let mut out = Vec::new();
    for g in groups.into_iter().filter(|g| !g.is_empty()) {
        let mut g: Vec<(usize, usize, MI)> = g.into_iter().enumerate().map(|(i, m)| (pos(&m), i, m)).collect();
        g.sort_by_key(|x| (x.0, x.1));
        if !out.is_empty() {
            out.push(MI::Sep);
        }
        out.extend(g.into_iter().map(|x| x.2));
    }
    out
}

fn sample_entry(dir: &Path, name: &str, is_dir: bool) -> crate::model::Entry {
    let mut e = crate::model::Entry::blank();
    e.name = name.into();
    e.skey = crate::win::sort_key(name);
    e.path = dir.join(name);
    e.is_dir = is_dir;
    e
}

/// All item names of a kind (from different cases of the selection) in the default order — for the settings page.
/// `customs` — labels of the custom buttons shown in the context menu (only for files and the background).
/// Remembered: the menus are built whole for it, with a look for programs in the registry, and the page asks every frame.
pub fn catalog(kind: &str, customs: &[String]) -> std::rc::Rc<Vec<String>> {
    type Known = std::collections::HashMap<(String, Vec<String>), std::rc::Rc<Vec<String>>>;
    thread_local!(static KNOWN: std::cell::RefCell<Known> = Default::default());
    let key = (kind.to_owned(), customs.to_vec());
    if let Some(v) = KNOWN.with_borrow(|k| k.get(&key).cloned()) {
        return v;
    }
    let v = std::rc::Rc::new(build_catalog(kind, customs));
    KNOWN.with_borrow_mut(|k| {
        if k.len() > 50 {
            k.clear();
        }
        k.insert(key, v.clone())
    });
    v
}

fn build_catalog(kind: &str, customs: &[String]) -> Vec<String> {
    let mut lists = samples(kind);
    let c: Vec<(usize, String)> = customs.iter().cloned().enumerate().collect();
    lists.push(with_custom(Vec::new(), &c, None));
    let mut v: Vec<String> = Vec::new();
    for l in &lists {
        for mi in l {
            if let Some(t) = label_of(mi) {
                if !v.iter().any(|x| x == t) {
                    v.push(t.to_string());
                }
            }
        }
    }
    v
}

/// Every text of the menus of a kind, with the submenus and the menus of archives, servers, the Recycle Bin and the network.
#[cfg(test)]
pub fn texts(kind: &str) -> Vec<String> {
    fn walk(v: &[MI], out: &mut Vec<String>) {
        for m in v {
            if let MI::Item { key, .. } = m {
                out.push(key.clone());
            }
            if let MI::Sub(_, sub) = m {
                walk(sub, out);
            }
            // the names of programs come from Windows
            if !matches!(m, MI::App { .. }) {
                out.extend(label_of(m).map(String::from));
            }
        }
    }
    let mut lists = samples(kind);
    let dir = Path::new(r"C:\Зразок");
    for loc in [Loc::Archive(dir.join("a.zip"), String::new()), Loc::Ftp("ftp://u@h".into(), "/".into()), Loc::Recycle, Loc::Network(None), Loc::Network(Some(r"\\s".into())), Loc::ThisPc] {
        let e = sample_entry(dir, "a.txt", false);
        let mut t = Tab::new(loc, FolderFormat::default());
        t.selected = [e.path.clone()].into();
        t.entries = vec![e];
        t.resort();
        match kind {
            "sel" => lists.push(selection_items_full(0, &t, &[])),
            "bg" => lists.push(background_items(0, &t, None)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    lists.iter().for_each(|l| walk(l, &mut out));
    out
}

/// The menus of a kind for made-up files.
fn samples(kind: &str) -> Vec<Vec<MI>> {
    let dir = Path::new(r"C:\Зразок");
    let mut lists: Vec<Vec<MI>> = Vec::new();
    match kind {
        "sel" => {
            let ents = vec![sample_entry(dir, "Тека", true), sample_entry(dir, "архів.zip", false), sample_entry(dir, "фото.jpg", false)];
            for loc in [Loc::Dir(dir.to_path_buf()), Loc::Collection("Зразок".into())] {
                for sel in [vec![0], vec![1], vec![2], vec![0, 2]] {
                    let mut t = Tab::new(loc.clone(), FolderFormat::default());
                    t.entries = ents.clone();
                    t.resort();
                    t.selected = sel.iter().map(|&i| ents[i].path.clone()).collect();
                    lists.push(selection_items_full(0, &t, &[]));
                }
            }
        }
        "bg" => {
            let t = Tab::new(Loc::Dir(dir.to_path_buf()), FolderFormat::default());
            lists.push(background_items(0, &t, Some(dir)));
        }
        "drive" => lists.push(drive_items_full(0, Path::new("C:\\"))),
        _ => {
            lists.push(tree_items_full(0, dir, false));
            lists.push(tree_items_full(0, dir, true));
        }
    }
    lists
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(v: &[MI]) -> Vec<String> {
        v.iter().map(|m| label_of(m).unwrap_or("—").to_string()).collect()
    }

    #[test]
    fn customize_menu() {
        let items = || vec![item("А", "", Action::Refresh(0)), item("Б\tF2", "", Action::Refresh(0)), MI::Sep, item("В", "", Action::Refresh(0)), MI::Sep, MI::Sub(MORE.into(), vec![item("Г", "", Action::Refresh(0)), item("Д", "", Action::Refresh(0))])];
        let mut order = std::collections::BTreeMap::new();
        // without settings — as it is
        assert_eq!(labels(&customize(items(), "sel", &[], &order)), ["А", "Б", "—", "В", "—", MORE]);
        // hide “В” — and the extra separator disappears; “Б” (with a key) — by its name
        let hidden = vec![hide_key("sel", "В"), hide_key("tree", "А")];
        assert_eq!(labels(&customize(items(), "sel", &hidden, &order)), ["А", "Б", "—", MORE]);
        // the order: in a group and in “More Teka”
        order.insert("sel".to_string(), vec!["Д".to_string(), "Б".to_string()]);
        let v = customize(items(), "sel", &[], &order);
        assert_eq!(labels(&v), ["Б", "А", "—", "В", "—", MORE]);
        let MI::Sub(_, sub) = &v[5] else { panic!() };
        assert_eq!(labels(sub), ["Д", "Г"]);
        // the catalogue: items from different cases of the selection
        let c = catalog("sel", &["Моя кнопка".to_string()]);
        assert!(c.iter().any(|x| x == "Моя кнопка"));
        for l in ["Відкрити в новій вкладці", "Розпакувати сюди (у теку з назвою архіву)", "Перетворити зображення…", "Прибрати з колекції", "Видалити назавжди"] {
            assert!(c.iter().any(|x| x == l), "{l}");
        }
        assert!(catalog("tree", &["Моя кнопка".to_string()]).iter().any(|x| x == "Перейменувати"));
        // since 0.35 custom buttons are in the tree and drive menus too
        assert!(catalog("tree", &["Моя кнопка".to_string()]).iter().any(|x| x == "Моя кнопка"));
        assert!(catalog("drive", &["Моя кнопка".to_string()]).iter().any(|x| x == "Моя кнопка"));
        // custom buttons — before “More Teka”, as a separate group
        let v = with_custom(vec![item("А", "", Action::Refresh(0)), MI::Sub(MORE.into(), Vec::new())], &[(3, "Моя".to_string())], None);
        assert_eq!(labels(&v), ["А", "—", "Моя", "—", MORE]);
        let v = with_custom(vec![item("А", "", Action::Refresh(0))], &[(3, "Моя".to_string())], Some(Path::new("C:\\")));
        assert!(matches!(&v[2], MI::Item { action: Action::RunCustomOn(3, p), .. } if p == Path::new("C:\\")));
        assert_eq!(labels(&v), ["А", "—", "Моя"]);
    }
}
