//! Items of the file list, reading folders, sorting, formatting.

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
    /// Sort key by name (`win::sort_key`): comparing bytes is faster than names (0.46.2).
    pub skey: Vec<u8>,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    /// Size of a folder (counted in the background, see sizes.rs); None for files.
    pub dir_size: Option<u64>,
    /// Nesting level (folders expanded in the list): 0 — the pane's folder itself.
    pub depth: u8,
    /// Colour label (0 — none), see tools::LABELS.
    pub label: u8,
    /// Status icon (0 — none), see tools::STATUSES.
    pub status: u8,
    pub attrs: u32,
    pub ext: String,
    pub type_name: String,
    pub accessed: Option<SystemTime>,
    /// Values of the additional columns (see columns.rs), they appear in the background.
    pub extra: Vec<(SortKey, ColVal)>,
}

/// The name without the extension (for folders — the whole name).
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
    /// An empty item (for samples and tests).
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
    /// The size for showing and sorting: a file — always, a folder — if already counted.
    pub fn size_val(&self) -> Option<u64> {
        if self.is_dir {
            self.dir_size
        } else if self.attrs & ATTR_UNKNOWN != 0 {
            None
        } else {
            Some(self.size)
        }
    }
}

/// Cache of localized type names by extension.
#[derive(Default, Clone)]
pub struct TypeNames(HashMap<String, String>);

/// Set in `Entry::attrs` beside the attributes of Windows (it uses no such bit): a symbolic link or a junction. The attribute
/// “reparse point” alone says nothing, files of a cloud have it too.
pub const ATTR_LINK: u32 = 0x4000_0000;

/// Also a bit of our own: only the name is known, the drive has not answered yet (a file of a collection).
pub const ATTR_UNKNOWN: u32 = 0x8000_0000;

impl TypeNames {
    /// The type of an item: a link is called a link.
    pub fn of(&mut self, e: &Entry) -> String {
        match (e.attrs & ATTR_LINK != 0, e.is_dir) {
            (true, true) => crate::i18n::t("Посилання на теку").into(),
            (true, false) => crate::i18n::t("Посилання на файл").into(),
            _ => self.get(&e.ext, e.is_dir),
        }
    }

    pub fn get(&mut self, ext: &str, is_dir: bool) -> String {
        let key = if is_dir { "/".to_string() } else { ext.to_string() };
        self.0.entry(key).or_insert_with(|| win::type_name(ext, is_dir)).clone()
    }
}

/// A raw folder record: name, attributes, size and times (FILETIME, 100 ns since 1601).
pub struct RawEntry {
    pub name: String,
    pub attrs: u32,
    pub size: u64,
    pub times: [u64; 3],
}

/// Read a folder with one `FindFirstFileExW` using `FindExInfoBasic` (no 8.3 short names) and
/// `FIND_FIRST_EX_LARGE_FETCH` (large batches: two to three times fewer round trips on network
/// folders, 0.49.1). Without "." and "..".
pub fn read_raw(dir: &Path) -> std::io::Result<Vec<RawEntry>> {
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW};
    let mut pat = dir.as_os_str().to_os_string();
    if !pat.to_string_lossy().ends_with('\\') {
        pat.push("\\");
    }
    pat.push("*");
    let w = win::wide(&pat);
    let mut out = Vec::new();
    unsafe {
        let mut fd: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileExW(w.as_ptr(), FindExInfoBasic, &mut fd as *mut _ as _, FindExSearchNameMatch, std::ptr::null(), FIND_FIRST_EX_LARGE_FETCH);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            let e = std::io::Error::last_os_error();
            // an empty root or a folder without files is not an error
            return if e.raw_os_error() == Some(2) { Ok(out) } else { Err(e) };
        }
        loop {
            let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
            let name = String::from_utf16_lossy(&fd.cFileName[..n]);
            if name != "." && name != ".." {
                let ft = |t: windows_sys::Win32::Foundation::FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
                out.push(RawEntry {
                    name,
                    attrs: fd.dwFileAttributes | if fd.dwFileAttributes & 0x400 != 0 && matches!(fd.dwReserved0, 0xA000_0003 | 0xA000_000C) { ATTR_LINK } else { 0 },
                    size: (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64,
                    times: [ft(fd.ftLastWriteTime), ft(fd.ftCreationTime), ft(fd.ftLastAccessTime)],
                });
            }
            if FindNextFileW(h, &mut fd) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    Ok(out)
}

/// FILETIME (100 ns since 1601) → SystemTime; 0 means none.
fn filetime(t: u64) -> Option<SystemTime> {
    const EPOCH: u64 = 116_444_736_000_000_000;
    if t == 0 {
        return None;
    }
    Some(if t >= EPOCH {
        SystemTime::UNIX_EPOCH + std::time::Duration::from_nanos((t - EPOCH) * 100)
    } else {
        SystemTime::UNIX_EPOCH - std::time::Duration::from_nanos((EPOCH - t) * 100)
    })
}

/// Read a folder. Network folders in large batches (`read_raw`: 20k files on a share
/// 420 → 245 ms); local ones as before (`std::fs::read_dir` is a quarter faster there).
pub fn list_dir(dir: &Path, show_hidden: bool, types: &mut TypeNames) -> std::io::Result<Vec<Entry>> {
    if !win::is_net_path(dir) {
        return list_dir_std(dir, show_hidden, types);
    }
    let mut out = Vec::new();
    for r in read_raw(dir)? {
        if !show_hidden && r.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
            continue;
        }
        let mut en = entry_raw(dir.join(&r.name), r);
        en.type_name = types.of(&en);
        out.push(en);
    }
    Ok(out)
}

/// An entry from a raw folder record (same as `make_entry`, without a metadata call).
pub fn entry_raw(path: PathBuf, r: RawEntry) -> Entry {
    let is_dir = r.attrs & ATTR_DIRECTORY != 0;
    let ext = if is_dir {
        String::new()
    } else {
        Path::new(&r.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
    };
    Entry {
        skey: sort_name(&path, r.attrs, &r.name, is_dir),
        path,
        size: if is_dir { 0 } else { r.size },
        modified: filetime(r.times[0]),
        created: filetime(r.times[1]),
        accessed: filetime(r.times[2]),
        extra: Vec::new(),
        dir_size: None,
        depth: 0,
        label: 0,
        status: 0,
        attrs: r.attrs,
        type_name: String::new(),
        ext,
        name: r.name,
        is_dir,
    }
}

/// Reading through `std::fs::read_dir` (local folders).
pub fn list_dir_std(dir: &Path, show_hidden: bool, types: &mut TypeNames) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let Ok(md) = e.metadata() else { continue };
        let attrs = md.file_attributes();
        if !show_hidden && attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
            continue;
        }
        let mut en = make_entry(e.path(), e.file_name().to_string_lossy().into_owned(), &md);
        en.type_name = types.of(&en);
        out.push(en);
    }
    Ok(out)
}

/// The name for sorting is the visible one: special folders are shown in the Windows language (“Downloads” —
/// «Завантаження»), and by the real name they would stand in the wrong place (0.45).
fn sort_name(path: &Path, attrs: u32, name: &str, is_dir: bool) -> Vec<u8> {
    if is_dir { win::sort_key(&crate::icons::shown_name(path, Some(attrs), name)) } else { win::sort_key(name) }
}

/// An item from metadata (without the type name — the main thread fills it in through `TypeNames`).
pub fn make_entry(path: PathBuf, name: String, md: &std::fs::Metadata) -> Entry {
    let attrs = md.file_attributes() | if md.file_type().is_symlink() { ATTR_LINK } else { 0 };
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

/// Read the content of the folders expanded in the list (recursively).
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

/// A folder in a background thread; the ready list is taken by `App::poll_net` (or at once by `App::defer_net`).
/// `sort` — the tab's current sorting: the window thread gets it already in order. `labels` — read the labels from
/// NTFS streams too. Labels from NTFS streams are not read here: each one is a separate opening of a file (66 ms in
/// System32), so the list is shown at once, and `label_streams_bg` reads the labels (0.46.3).
pub fn list_dir_bg(dir: PathBuf, expanded: std::collections::HashSet<PathBuf>, show_hidden: bool, sort: (SortKey, bool)) -> std::sync::mpsc::Receiver<Result<Vec<Entry>, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        win::com_init();
        // type names are shared by all reads: asking Windows for them anew for every folder takes long
        static TYPES: std::sync::Mutex<Option<TypeNames>> = std::sync::Mutex::new(None);
        let mut types = TYPES.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
        // a saved but not connected network drive — connect it first
        let r = win::connect_net_drive(&dir).and_then(|_| list_dir(&dir, show_hidden, &mut types));
        win::note_net_error(&dir, r.as_ref().err());
        let r = r.map_err(|e| io_err(&e)).map(|mut v| {
            list_expanded(&mut v, &expanded, show_hidden, &mut types);
            // columns that are counted separately have no values here yet — the tab will sort them
            if matches!(sort.0, SortKey::Name | SortKey::Size | SortKey::Type | SortKey::Modified | SortKey::Created | SortKey::Ext) {
                sort_entries(&mut v, sort.0, sort.1);
            }
            v
        });
        let _ = tx.send(r);
        win::wake();
        TYPES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().0.extend(types.0);
    });
    rx
}

/// Labels from NTFS streams — only in folders of reasonable size (a separate read for every file).
pub const MAX_LABEL_FILES: usize = 5000;

/// Read the labels from NTFS streams in the background: only non-zero ones.
pub fn label_streams_bg(paths: Vec<PathBuf>) -> std::sync::mpsc::Receiver<std::collections::HashMap<PathBuf, u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let m = paths.into_iter().filter_map(|p| crate::tools::read_label_stream(&p).map(|l| (p, l))).collect();
        let _ = tx.send(m);
        win::wake();
    });
    rx
}

/// Subfolders for the “›” menu and network folders of the tree: from an SSD — at once; from the network and drives
/// that fall asleep — the last known ones (`None` — still being read), and a background thread reads the fresh ones.
pub fn list_subdirs_bg(dir: &Path, show_hidden: bool) -> Option<Vec<(String, PathBuf)>> {
    use std::time::{Duration, Instant};
    type Subs = (Option<Vec<(String, PathBuf)>>, Option<Instant>);
    static SUBS: std::sync::Mutex<std::collections::BTreeMap<(PathBuf, bool), Subs>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    if !win::is_slow_path(dir) {
        return Some(list_subdirs(dir, show_hidden));
    }
    let local = !win::is_net_path(dir);
    let key = (dir.to_path_buf(), show_hidden);
    let mut m = SUBS.lock().unwrap_or_else(|e| e.into_inner());
    let (subs, read) = match m.get(&key) {
        // an empty list could be because the computer did not answer — ask more often
        Some((s, at)) => (s.clone(), at.is_some_and(|t| t.elapsed() > Duration::from_secs(if local { 2 } else if s.as_ref().is_some_and(|v| !v.is_empty()) { 60 } else { 15 }))),
        None => (None, true),
    };
    if read {
        m.insert(key.clone(), (subs.clone(), None));
        std::thread::spawn(move || {
            win::com_init();
            let v = list_subdirs(&key.0, key.1);
            SUBS.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Some(v), Some(Instant::now())));
            win::wake();
        });
    }
    subs
}

/// Only subfolders (for the tree and the “›” menu in the path bar).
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

/// Value of an additional column (a Windows property, a checksum): the text and the number for sorting.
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
    /// The folder an item lies in (useful in search results).
    Location,
    /// Colour label.
    Label,
    /// The name without the extension.
    NameNoExt,
    /// Full path.
    FullPath,
    /// Date of the last access.
    Accessed,
    /// A Windows property: the number in `columns::PROPS`.
    Prop(u16),
    /// A checksum: the number in `columns::HASHES`.
    Checksum(u8),
    /// Size on disk (with regard to clusters and compression).
    SizeOnDisk,
    /// Content of a folder: the number of files and folders.
    DirCount,
    /// Age: how much time has passed since the change.
    Age,
    /// Manual sorting (order by dragging, saved for the folder).
    Manual,
    /// Status icon (flag, important, done…).
    Status,
    /// A custom column with an expression: the stable `id` from `evalcol::CustomCol`.
    Custom(u16),
    /// “This PC”: free space on the drive.
    DriveFree,
    /// “This PC”: usage of the drive (a bar).
    DriveUsed,
    /// “This PC”: file system.
    FileSys,
    /// Recycle Bin: where it was deleted from (a folder).
    DeletedFrom,
    /// Recycle Bin: when it was deleted.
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
        // enough for the title in the language in use, but a long one does not make a wide column
        self.data_width().max((self.title().chars().count() as f32 * 7.4 + 22.0).min(150.0))
    }
    fn data_width(self) -> f32 {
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
    /// Default sorting direction: big/new ones on top.
    pub fn default_asc(self) -> bool {
        !matches!(self, SortKey::Size | SortKey::Modified | SortKey::Created | SortKey::Accessed | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::DriveFree | SortKey::DriveUsed | SortKey::Deleted)
    }
    /// Align the values right (numbers).
    pub fn right(self) -> bool {
        match self {
            SortKey::Size | SortKey::SizeOnDisk | SortKey::Age | SortKey::DriveFree => true,
            SortKey::Prop(i) => crate::columns::PROPS.get(i as usize).is_some_and(|p| p.4),
            SortKey::Custom(id) => crate::evalcol::right(id),
            _ => false,
        }
    }
}

/// Order by name: by the key if there is one (prepared in the background together with the list), otherwise — as in
/// Explorer.
fn name_cmp(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    if !a.skey.is_empty() && !b.skey.is_empty() {
        a.skey.cmp(&b.skey)
    } else {
        win::cmp_logical(&win::wide(&a.name), &win::wide(&b.name))
    }
}

pub fn sort_entries(v: &mut [Entry], key: SortKey, asc: bool) {
    // a custom column: the values are worked out once before sorting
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
                // Tab::resort sets the real order (the folder's list of names); here is a spare one by name
                SortKey::Manual | SortKey::DriveFree | SortKey::DriveUsed | SortKey::FileSys => name(),
                SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount | SortKey::Custom(_) | SortKey::DeletedFrom | SortKey::Deleted => {
                    // empty ones always at the end; numbers — as numbers, the rest — “naturally”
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

/// Attributes: R — read-only, H — hidden, S — system, A — archive, C — compressed, E — encrypted.
pub fn attrs_str(a: u32) -> String {
    [(0x1, 'R'), (0x2, 'H'), (0x4, 'S'), (0x20, 'A'), (0x800, 'C'), (0x4000, 'E')]
        .iter()
        .filter(|(m, _)| a & m != 0)
        .map(|(_, c)| *c)
        .collect()
}

/// Group of an item: (order of the group, name). Groups are sorted by the order, then by the name.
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
            l => (l as u32, crate::i18n::saved(crate::tools::label_name(l)).into()),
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
                s => (s as u32, crate::i18n::saved(crate::tools::status_name(s)).to_string()),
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

/// A group by date: today, yesterday, this week….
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

/// Age since the change: “5 хв”, “3 год”, “12 дн.”, “4 міс.”, “2 р.”.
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

/// Number of a day (since 1970-01-01) → (year, month, day).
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

// ---------------------------------------------------------------- formatting

pub fn fmt_size(b: u64) -> String {
    const U: [crate::i18n::TextKey; 5] = [k!("Б"), k!("КБ"), k!("МБ"), k!("ГБ"), k!("ТБ")];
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
    format!("{} {}", s, U[i].t())
}

pub fn fmt_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => win::local_time_string(t).unwrap_or_default(),
        None => String::new(),
    }
}

/// The time so many days ago. Any number does: too many days (or fewer than none) give the edge, not a panic.
pub fn days_ago(d: f64) -> std::time::SystemTime {
    std::time::Duration::try_from_secs_f64(d.max(0.0) * 86_400.0).ok().and_then(|x| std::time::SystemTime::now().checked_sub(x)).unwrap_or(std::time::UNIX_EPOCH)
}

/// The Ukrainian plural: plural(5, "тека", "теки", "тек") -> "5 тек".
pub fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    format!("{n} {}", crate::i18n::plural_word(n, one, few, many))
}

/// The text of any error in the language of Teka (`errtext.rs`). Never `e.to_string()` for what is shown (test
/// `errors_are_translated`).
pub fn any_err(e: &(dyn std::error::Error + 'static)) -> String {
    crate::errtext::any(e)
}

/// The same for an error of reading or writing.
/// What is in a folder; an error if it cannot be read to the end. `read_dir(…).flatten()` passes over that without a word: the
/// copy of a closed folder was empty, and “done” was said (until 0.56.5).
pub fn kids(d: &std::path::Path) -> Result<Vec<std::fs::DirEntry>, String> {
    std::fs::read_dir(d).and_then(|r| r.collect()).map_err(|e| crate::tr!("«{}»: {}", d.display(), io_err(&e)))
}

pub fn io_err(e: &std::io::Error) -> String {
    crate::errtext::io(e)
}

#[cfg(test)]
mod list_tests {
    use super::*;

    fn same(dir: &Path) {
        let mut t = TypeNames::default();
        let mut a: Vec<Entry> = read_raw(dir).unwrap().into_iter().filter_map(|r| { let mut e = entry_raw(dir.join(&r.name), r); e.type_name = t.get(&e.ext, e.is_dir); Some(e) }).collect();
        let mut b = list_dir_std(dir, true, &mut t).unwrap();
        a.sort_by(|x, y| x.name.cmp(&y.name));
        b.sort_by(|x, y| x.name.cmp(&y.name));
        assert_eq!(a.len(), b.len(), "{}", dir.display());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!((&x.name, x.size, x.attrs, x.is_dir, x.modified, x.created), (&y.name, y.size, y.attrs, y.is_dir, y.modified, y.created));
        }
    }

    #[test]
    fn fast_listing_matches_std() {
        let d = std::env::temp_dir().join("teka-list-test");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a.txt"), b"hello").unwrap();
        std::fs::write(d.join("Ім'я з пробілом.docx"), vec![0u8; 5000]).unwrap();
        same(&d);
        same(Path::new("C:\\Windows"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Speed comparison on a network folder: `TEKA_LIST_BENCH=\\localhost\C$\Windows\WinSxS`.
    #[test]
    #[ignore]
    fn bench_listing() {
        let Ok(p) = std::env::var("TEKA_LIST_BENCH") else { return };
        let dir = Path::new(&p);
        let mut t = TypeNames::default();
        for round in 0..3 {
            let s = std::time::Instant::now();
            let n = list_dir_std(dir, true, &mut t).unwrap().len();
            let a = s.elapsed();
            let s = std::time::Instant::now();
            let m = read_raw(dir).unwrap().into_iter().map(|r| entry_raw(dir.join(&r.name), r)).count();
            let b = s.elapsed();
            println!("round {round}: std {n} in {a:?}, fast {m} in {b:?}");
        }
    }
}
