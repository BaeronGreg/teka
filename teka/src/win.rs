//! Обгортки над Win32 / Shell API: диски, іконки, назви типів, файлові операції, буфер обміну.
#![allow(clippy::missing_safety_doc)]

use std::cmp::Ordering;
use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::UI::Shell::{
    DragQueryFileW, SHFileOperationW, SHGetFileInfoW, SHGetKnownFolderPath, ShellExecuteExW,
    ShellExecuteW, StrCmpLogicalW, DROPFILES, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    SHFILEINFOW, SHFILEOPSTRUCTW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

const FO_MOVE: u32 = 1;
const FO_COPY: u32 = 2;
const FO_DELETE: u32 = 3;
const FOF_RENAMEONCOLLISION: u16 = 0x0008;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_WANTNUKEWARNING: u16 = 0x4000;
const CF_HDROP: u32 = 15;

pub fn wide<S: AsRef<OsStr> + ?Sized>(s: &S) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Викликати один раз на старті: без системних вікон «вставте диск», COM у режимі STA.
pub fn init() {
    unsafe {
        SetErrorMode(0x0001 | 0x8000); // SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX
        CoInitializeEx(null(), 2); // COINIT_APARTMENTTHREADED
    }
}

// ---------------------------------------------------------------- диски

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DriveKind {
    Ssd,
    Hdd,
    Removable,
    Network,
    Optical,
    Other,
}

impl DriveKind {
    pub const ORDER: [DriveKind; 6] = [
        DriveKind::Ssd,
        DriveKind::Hdd,
        DriveKind::Removable,
        DriveKind::Network,
        DriveKind::Optical,
        DriveKind::Other,
    ];
    pub fn group(self) -> &'static str {
        match self {
            DriveKind::Ssd => crate::i18n::t("Твердотільні накопичувачі"),
            DriveKind::Hdd => crate::i18n::t("Жорсткі диски"),
            DriveKind::Removable => crate::i18n::t("Знімні носії"),
            DriveKind::Network => crate::i18n::t("Мережеві диски"),
            DriveKind::Optical => crate::i18n::t("Оптичні приводи"),
            DriveKind::Other => crate::i18n::t("Інші пристрої"),
        }
    }
    pub fn type_name(self) -> &'static str {
        match self {
            DriveKind::Ssd => crate::i18n::t("Локальний диск (SSD)"),
            DriveKind::Hdd => crate::i18n::t("Локальний диск (HDD)"),
            DriveKind::Removable => crate::i18n::t("Знімний диск"),
            DriveKind::Network => crate::i18n::t("Мережевий диск"),
            DriveKind::Optical => crate::i18n::t("Оптичний привід"),
            DriveKind::Other => crate::i18n::t("Пристрій"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub root: PathBuf,
    pub name: String,
    pub kind: DriveKind,
    pub total: u64,
    pub free: u64,
    pub fs: String,
}

/// Чи лежить шлях на локальному незнімному диску (для «Розміри тек лише на локальних дисках»).
pub fn is_fixed_drive(p: &Path) -> bool {
    let Some(root) = p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()) else { return false };
    if !root.ends_with(':') {
        return false; // UNC-шлях — мережа
    }
    let w = wide(&format!("{root}\\"));
    unsafe { GetDriveTypeW(w.as_ptr()) == 3 } // DRIVE_FIXED
}

/// Назва, розмір і файлова система диска. Для недоступного мережевого диска кожен із цих викликів
/// чекає на тайм-аут мережі (≈ 20 с) — не викликати для мережевих дисків у потоці вікна.
#[derive(Clone, Default, PartialEq)]
struct DriveData {
    name: Option<String>,
    total: u64,
    free: u64,
    fs: String,
    /// `seek_penalty`: true — жорсткий диск, false — SSD.
    seek: Option<bool>,
}

fn drive_data(root: &str) -> DriveData {
    let w = wide(root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) } != 0;
    let mut fsbuf = [0u16; 64];
    let mut label = [0u16; 261];
    let vol_ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            fsbuf.as_mut_ptr(),
            fsbuf.len() as u32,
        )
    } != 0;
    DriveData {
        name: display_name(Path::new(root)),
        total: if ok { total } else { 0 },
        free: if ok { free } else { 0 },
        fs: if vol_ok { from_wide(&fsbuf) } else { String::new() },
        seek: None,
    }
}

/// Відомості про диск з останнього фонового опитування.
#[derive(Default)]
struct NetDrive {
    data: DriveData,
    busy: bool,
    checked: Option<std::time::Instant>,
}

static NET_DRIVES: std::sync::Mutex<std::collections::BTreeMap<char, NetDrive>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
static NET_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NET_WAKER: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn set_drives_waker(ctx: eframe::egui::Context) {
    let _ = NET_WAKER.set(ctx);
}

/// Чи змінилися відомості про диски від минулого разу (тоді перечитати `drives`).
pub fn take_drives_changed() -> bool {
    NET_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Диск: одразу — те, що вже відомо, а свіжі відомості збирає окремий потік (не більше одного на диск
/// і не частіше ніж раз на `every`). Друге значення — чи цей виклик почав опитування.
fn poll_drive(letter: char, net: bool, every: std::time::Duration) -> (DriveData, bool) {
    let mut m = NET_DRIVES.lock().unwrap();
    let d = m.entry(letter).or_default();
    let mut started = false;
    if !d.busy && d.checked.is_none_or(|t| t.elapsed() > every) {
        d.busy = std::thread::Builder::new()
            .name("net-drive".into())
            .spawn(move || {
                com_init();
                let mut new = drive_data(&format!("{letter}:\\"));
                if !net {
                    new.seek = seek_penalty(letter);
                }
                let mut m = NET_DRIVES.lock().unwrap();
                let d = m.entry(letter).or_default();
                let changed = d.data != new;
                *d = NetDrive { data: new, busy: false, checked: Some(std::time::Instant::now()) };
                drop(m);
                DRIVE_READY.notify_all();
                if changed {
                    NET_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
                    if let Some(c) = NET_WAKER.get() {
                        c.request_repaint();
                    }
                }
            })
            .is_ok();
        started = d.busy;
    }
    (d.data.clone(), started)
}

const NET_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Скільки потік вікна може чекати на диск. Звичайний відповідає за частки мілісекунди, тож список
/// з'являється в тому ж кадрі; сплячий розкручується секундами — його відповідь прийде пізніше (0.44.19).
pub const DISK_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// Скільки вікно чекає на список теки чи архіву, перш ніж показати місце порожнім і дочекатися його
/// в наступних кадрах. Мала тека встигає (без миготіння), велика не зупиняє вікна (0.46.3).
pub const LIST_WAIT: std::time::Duration = std::time::Duration::from_millis(20);

static DRIVE_READY: std::sync::Condvar = std::sync::Condvar::new();

/// Диски, що не відповіли за `DISK_WAIT`: поки запит триває, на них більше не чекати.
static STUCK: std::sync::Mutex<std::collections::BTreeMap<PathBuf, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn disk_of(p: &Path) -> PathBuf {
    p.components().next().map(|c| PathBuf::from(c.as_os_str())).unwrap_or_default()
}

/// Запит до диска, на який вікно чекає щонайбільше `DISK_WAIT`. `None` — диск ще не відповів
/// (або досі зайнятий попереднім запитом); коли відповість, вікно перемалюється.
pub fn quick<T: Send + 'static>(p: &Path, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let disk = disk_of(p);
    if STUCK.lock().unwrap().contains_key(&disk) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let stuck = std::sync::Arc::new(std::sync::Mutex::new((false, false))); // (відповів, не дочекалися)
    let (st, d) = (stuck.clone(), disk.clone());
    std::thread::Builder::new()
        .name("disk".into())
        .spawn(move || {
            com_init();
            let _ = tx.send(work());
            let mut s = st.lock().unwrap();
            s.0 = true;
            if s.1 {
                let mut m = STUCK.lock().unwrap();
                if let Some(n) = m.get_mut(&d) {
                    *n -= 1;
                    if *n == 0 {
                        m.remove(&d);
                    }
                }
                drop(m);
                wake();
            }
        })
        .ok()?;
    if let Ok(v) = rx.recv_timeout(DISK_WAIT) {
        return Some(v);
    }
    let mut s = stuck.lock().unwrap();
    if s.0 {
        return rx.try_recv().ok();
    }
    s.1 = true;
    *STUCK.lock().unwrap().entry(disk).or_default() += 1;
    None
}

/// Чи може диск відповідати секундами: мережа або не SSD (жорсткий диск, флешка, дисковод — вони засинають).
pub fn is_slow_path(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return false };
    match pre.kind() {
        Prefix::Disk(l) | Prefix::VerbatimDisk(l) => {
            let l = l.to_ascii_uppercase() as char;
            NET_DRIVES.lock().unwrap().get(&l).is_none_or(|d| d.data.seek != Some(false))
        }
        _ => true,
    }
}

/// Чи це тека, без довгого очікування. `None` — невідомо: мережа або диск ще не відповів.
pub fn is_dir_quick(p: &Path) -> Option<bool> {
    if !is_slow_path(p) {
        return Some(p.is_dir());
    }
    if is_net_path(p) {
        return None;
    }
    let q = p.to_path_buf();
    quick(p, move || q.is_dir())
}

/// Раз на 30 с перевірити мережеві диски у фоні: комп'ютер міг прокинутися або заснути.
pub fn poll_net_drives(drives: &[DriveInfo]) {
    for l in drives.iter().filter(|d| d.kind == DriveKind::Network).filter_map(|d| d.root.to_string_lossy().chars().next()) {
        let old = NET_DRIVES.lock().unwrap().get(&l).is_some_and(|d| d.checked.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(30)));
        if old {
            poll_drive(l, true, NET_EVERY);
        }
    }
}

/// Чи не відповів мережевий диск на останню перевірку (комп'ютер вимкнено або він спить).
pub fn net_drive_offline(root: &Path) -> bool {
    let Some(l) = root.to_string_lossy().chars().next() else { return false };
    NET_DRIVES.lock().unwrap().get(&l).is_some_and(|d| d.checked.is_some() && d.data.total == 0)
}

/// Корінь мережевого шляху: «M:\» для мережевого диска, «\\сервер\ресурс\» для UNC; `None` — шлях локальний.
fn net_root(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return None };
    let root = PathBuf::from(format!("{}\\", pre.as_os_str().to_string_lossy()));
    match pre.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => Some(root),
        Prefix::Disk(_) if unsafe { GetDriveTypeW(wide(&root).as_ptr()) } == 4 => Some(root),
        _ => None,
    }
}

/// Чи шлях на мережевому диску або сервері (без звертання до мережі). Такі шляхи не читати в потоці вікна:
/// комп'ютер може спати, і кожен запит чекатиме на тайм-аут.
pub fn is_net_path(p: &Path) -> bool {
    net_root(p).is_some()
}

/// Перемалювати вікно (фоновий потік закінчив роботу).
pub fn wake() {
    if let Some(c) = NET_WAKER.get() {
        c.request_repaint();
    }
}

/// Перевірені мережеві теки: чи є і коли перевірено (`None` — ще в черзі).
#[derive(Default)]
struct NetDirs {
    known: std::collections::BTreeMap<PathBuf, (bool, Option<std::time::Instant>)>,
    queue: Vec<PathBuf>,
    running: bool,
}

static NET_DIRS: std::sync::Mutex<NetDirs> = std::sync::Mutex::new(NetDirs { known: std::collections::BTreeMap::new(), queue: Vec::new(), running: false });

/// Чи є тека, без очікування на мережу: на SSD перевіряється одразу, для мережевої повертається останній
/// відомий стан (спершу — «немає»), а перевіряє її один фоновий потік, раз на 30 с.
/// Для інших дисків — так само останній стан, але спершу «є» і раз на 5 с (0.44.19).
pub fn dir_available(p: &Path) -> bool {
    if !is_slow_path(p) {
        return p.is_dir();
    }
    if net_root(p).is_none() {
        let known = NET_DIRS.lock().unwrap().known.get(p).copied();
        let Some((ok, at)) = known else {
            let r = is_dir_quick(p);
            let now = std::time::Instant::now();
            // не відповів — перевірити ще раз у наступних кадрах
            if let Some(ok) = r {
                NET_DIRS.lock().unwrap().known.insert(p.to_path_buf(), (ok, Some(now)));
            }
            return r.unwrap_or(true);
        };
        if at.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(5)) {
            let q = p.to_path_buf();
            NET_DIRS.lock().unwrap().known.insert(q.clone(), (ok, None));
            std::thread::spawn(move || {
                let new = q.is_dir();
                NET_DIRS.lock().unwrap().known.insert(q, (new, Some(std::time::Instant::now())));
                if new != ok {
                    wake();
                }
            });
        }
        return ok;
    }
    let mut m = NET_DIRS.lock().unwrap();
    let (ok, fresh) = match m.known.get(p) {
        Some((ok, at)) => (*ok, at.is_none_or(|t| t.elapsed() < std::time::Duration::from_secs(30))),
        None => (false, false),
    };
    if !fresh {
        m.known.insert(p.to_path_buf(), (ok, None));
        m.queue.push(p.to_path_buf());
        if !m.running {
            m.running = std::thread::Builder::new().name("net-dirs".into()).spawn(check_net_dirs).is_ok();
        }
    }
    ok
}

fn check_net_dirs() {
    // недоступний сервер відповідає тайм-аутом на кожен запит — решту його тек у цій черзі не питати
    let mut dead: Vec<PathBuf> = Vec::new();
    loop {
        let p = {
            let mut m = NET_DIRS.lock().unwrap();
            match m.queue.pop() {
                Some(p) => p,
                None => {
                    m.running = false;
                    return;
                }
            }
        };
        let root = net_root(&p).unwrap_or_default();
        let ok = !dead.contains(&root) && p.is_dir();
        if !ok && !dead.contains(&root) && !root.is_dir() {
            dead.push(root);
        }
        let old = NET_DIRS.lock().unwrap().known.insert(p, (ok, Some(std::time::Instant::now())));
        if old.is_none_or(|(o, _)| o != ok) {
            if let Some(c) = NET_WAKER.get() {
                c.request_repaint();
            }
        }
    }
}

/// Корінь мережевого диска («M:\»); сам диск не опитується.
pub fn is_net_root(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) && b[1] == b':' && unsafe { GetDriveTypeW(wide(&format!("{}:\\", b[0] as char)).as_ptr()) } == 4
}

/// Усі диски, впорядковані за групою, потім за літерою, зі свіжими відомостями. Не чекає на мережу,
/// а на локальні диски — щонайбільше `DISK_WAIT` (`poll_drive`): сплячий покаже останнє відоме, а коли
/// прокинеться — `take_drives_changed`.
pub fn drives() -> Vec<DriveInfo> {
    drives_with(Some(std::time::Duration::from_millis(300)))
}

/// Те саме, але з уже відомого: диски, які вже опитано, не чіпаються.
pub fn drives_known() -> Vec<DriveInfo> {
    drives_with(None)
}

fn drives_with(every: Option<std::time::Duration>) -> Vec<DriveInfo> {
    let mask = unsafe { GetLogicalDrives() };
    let found: Vec<(char, String, u32)> = (0..26u32)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let dt = unsafe { GetDriveTypeW(wide(&root).as_ptr()) };
            (letter, root, dt)
        })
        .collect();
    // усі диски питати одночасно, чекати — лише на ті, що почали щойно
    let mut wait: Vec<char> = Vec::new();
    for (l, _, dt) in &found {
        let (_, started) = poll_drive(*l, *dt == 4, if *dt == 4 { NET_EVERY } else { every.unwrap_or(std::time::Duration::MAX) });
        if started && *dt != 4 {
            wait.push(*l);
        }
    }
    let known = NET_DRIVES.lock().unwrap();
    let (known, _) = DRIVE_READY.wait_timeout_while(known, DISK_WAIT, |m| wait.iter().any(|l| m.get(l).is_some_and(|d| d.busy))).unwrap();
    let mut v = Vec::new();
    for (letter, root, dt) in found {
        let data = known.get(&letter).map(|d| d.data.clone()).unwrap_or_default();
        let kind = match dt {
            2 => DriveKind::Removable,
            3 => match data.seek {
                Some(false) => DriveKind::Ssd,
                _ => DriveKind::Hdd,
            },
            4 => DriveKind::Network,
            5 => DriveKind::Optical,
            _ => DriveKind::Other,
        };
        let name = data.name.unwrap_or_else(|| crate::tr!("Диск ({letter}:)", letter));
        v.push(DriveInfo { root: PathBuf::from(&root), name, kind, total: data.total, free: data.free, fs: data.fs });
    }
    v.sort_by_key(|d| DriveKind::ORDER.iter().position(|k| *k == d.kind));
    v
}

/// Диск підключено через USB чи це картка пам'яті (SD/MMC) — і для «незнімних» USB-дисків,
/// які Windows показує як звичайні (StorageDeviceProperty → BusType).
pub fn is_usb(letter: char) -> bool {
    unsafe {
        let p = wide(&format!("\\\\.\\{letter}:"));
        let h = CreateFileW(p.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let q: [u32; 3] = [0, 0, 0]; // StorageDeviceProperty, PropertyStandardQuery
        let mut buf = [0u8; 1024];
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x002D_1400, q.as_ptr() as *const c_void, 12, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut ret, null_mut());
        CloseHandle(h);
        if ok == 0 || ret < 32 {
            return false;
        }
        // STORAGE_DEVICE_DESCRIPTOR.BusType — зсув 28: 7 — USB, 12 — SD, 13 — MMC
        let bus = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);
        matches!(bus, 7 | 12 | 13)
    }
}

/// true — диск має «штраф за позиціонування» (HDD), false — SSD.
fn seek_penalty(letter: char) -> Option<bool> {
    #[repr(C)]
    struct Query {
        property_id: u32,
        query_type: u32,
        extra: [u8; 4],
    }
    #[repr(C)]
    struct Desc {
        version: u32,
        size: u32,
        incurs: u8,
        pad: [u8; 3],
    }
    unsafe {
        let p = wide(&format!("\\\\.\\{letter}:"));
        let h = CreateFileW(p.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let q = Query { property_id: 7, query_type: 0, extra: [0; 4] }; // StorageDeviceSeekPenaltyProperty
        let mut d: Desc = zeroed();
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            0x002D_1400, // IOCTL_STORAGE_QUERY_PROPERTY
            &q as *const _ as *const c_void,
            size_of::<Query>() as u32,
            &mut d as *mut _ as *mut c_void,
            size_of::<Desc>() as u32,
            &mut ret,
            null_mut(),
        );
        CloseHandle(h);
        if ok == 0 || ret < 9 {
            None
        } else {
            Some(d.incurs != 0)
        }
    }
}

// ---------------------------------------------------------------- shell info

fn file_info(path: &str, attrs: u32, use_attrs: bool, flags: u32) -> Option<SHFILEINFOW> {
    // назва оболонки (`::{…}\…` — пристрої «Мережі»): рядком SHGetFileInfo її не знаходить, лише через PIDL
    if path.starts_with("::{") {
        return unsafe {
            let w = wide(path);
            let mut pidl = std::ptr::null_mut();
            if windows_sys::Win32::UI::Shell::SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) < 0 || pidl.is_null() {
                return None;
            }
            let mut fi: SHFILEINFOW = zeroed();
            let r = SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, flags | windows_sys::Win32::UI::Shell::SHGFI_PIDL);
            windows_sys::Win32::System::Com::CoTaskMemFree(pidl as _);
            (r != 0).then_some(fi)
        };
    }
    unsafe {
        let w = wide(path);
        let mut fi: SHFILEINFOW = zeroed();
        let f = flags | if use_attrs { SHGFI_USEFILEATTRIBUTES } else { 0 };
        let r = SHGetFileInfoW(w.as_ptr(), attrs, &mut fi, size_of::<SHFILEINFOW>() as u32, f);
        if r == 0 {
            None
        } else {
            Some(fi)
        }
    }
}

/// Локалізована назва (напр. «Локальний диск (C:)», «Робочий стіл»).
pub fn display_name(path: &Path) -> Option<String> {
    let fi = file_info(&path.to_string_lossy(), 0, false, SHGFI_DISPLAYNAME)?;
    let s = from_wide(&fi.szDisplayName);
    (!s.is_empty()).then_some(s)
}

/// Тип елемента оболонки за повним шляхом чи назвою `::{…}` (пристрій «Мережі»).
pub fn type_name_of(path: &str) -> Option<String> {
    file_info(path, 0, false, SHGFI_TYPENAME).map(|fi| from_wide(&fi.szTypeName)).filter(|s| !s.is_empty())
}

/// Назва типу файлу за розширенням («Текстовий документ»), як в Провіднику.
pub fn type_name(ext: &str, is_dir: bool) -> String {
    let (q, attrs) = if is_dir {
        ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY)
    } else if ext.is_empty() {
        ("file".to_string(), FILE_ATTRIBUTE_NORMAL)
    } else {
        (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL)
    };
    let s = file_info(&q, attrs, true, SHGFI_TYPENAME).map(|fi| from_wide(&fi.szTypeName)).unwrap_or_default();
    if !s.is_empty() {
        s
    } else if is_dir {
        crate::i18n::t("Тека з файлами").into()
    } else if ext.is_empty() {
        crate::i18n::t("Файл").into()
    } else {
        crate::tr!("Файл {}", ext.to_uppercase())
    }
}

/// Системна іконка як RGBA (ширина, висота, пікселі): мала (16) або велика (32).
pub fn icon_rgba(query: &str, attrs: u32, use_attrs: bool, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    let fi = file_info(query, attrs, use_attrs, SHGFI_ICON | if large { 0 } else { SHGFI_SMALLICON })?;
    if fi.hIcon.is_null() {
        return None;
    }
    let out = unsafe { hicon_to_rgba(fi.hIcon) };
    unsafe { DestroyIcon(fi.hIcon) };
    out
}

/// Стоковий значок Windows (SHGetStockIconInfo, SIID_*), маленький.
/// Стоковий значок: маленький (16) або великий (32).
pub fn stock_icon_sized(siid: i32, small: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::{SHGetStockIconInfo, SHSTOCKICONINFO};
    unsafe {
        let mut info: SHSTOCKICONINFO = zeroed();
        info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        // SHGSI_ICON | SHGSI_SMALLICON
        if SHGetStockIconInfo(siid, 0x100 | if small { 0x1 } else { 0 }, &mut info) < 0 || info.hIcon.is_null() {
            return None;
        }
        let r = hicon_to_rgba(info.hIcon as _);
        DestroyIcon(info.hIcon);
        r
    }
}

unsafe fn hicon_to_rgba(h: *mut c_void) -> Option<(usize, usize, Vec<u8>)> {
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(h as _, &mut ii) == 0 {
        return None;
    }
    let cleanup = |ii: &ICONINFO| {
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor as _);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask as _);
        }
    };
    if ii.hbmColor.is_null() {
        cleanup(&ii);
        return None;
    }
    let mut bm: BITMAP = zeroed();
    GetObjectW(ii.hbmColor as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void);
    let (w, hh) = (bm.bmWidth, bm.bmHeight);
    if w <= 0 || hh <= 0 {
        cleanup(&ii);
        return None;
    }
    let dc = GetDC(null_mut());
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -hh;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let n = (w * hh) as usize;
    let mut px = vec![0u8; n * 4];
    GetDIBits(dc, ii.hbmColor as _, 0, hh as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
    if !has_alpha && !ii.hbmMask.is_null() {
        let mut mask = vec![0u8; n * 4];
        let mut bi2: BITMAPINFO = zeroed();
        bi2.bmiHeader = bi.bmiHeader;
        GetDIBits(dc, ii.hbmMask as _, 0, hh as u32, mask.as_mut_ptr() as *mut c_void, &mut bi2, DIB_RGB_COLORS);
        for (p, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            p[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    ReleaseDC(null_mut(), dc);
    cleanup(&ii);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
    }
    Some((w as usize, hh as usize, px))
}

// ---------------------------------------------------------------- різне

/// Письмо, з якого починається назва: 0 — цифри й знаки, 1 — латиниця, 2 — кирилиця, 3 — решта.
fn script_of(c: u16) -> u8 {
    match c {
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x24F | 0x1E00..=0x1EFF => 1,
        0x400..=0x52F => 2,
        0..=0x2FF | 0x2000..=0x2BFF | 0x3000..=0x303F => 0,
        _ => 3,
    }
}

/// Ключ сортування назви: побайтове порівняння ключів дає той самий порядок, що й `cmp_logical`
/// (письмо першої літери, далі — як у Провіднику: без регістру, числа як числа), але ключ рахується один
/// раз на файл — сортування 40 тисяч назв замість 140 мс займає кілька (0.46.2).
pub fn sort_key(name: &str) -> Vec<u8> {
    use windows_sys::Win32::Globalization::LCMapStringEx;
    const SORTKEY: u32 = 0x400;
    const DIGITS_AS_NUMBERS: u32 = 0x8;
    const IGNORE_CASE: u32 = 0x10;
    let w: Vec<u16> = name.encode_utf16().collect();
    let flags = SORTKEY | DIGITS_AS_NUMBERS | IGNORE_CASE;
    let mut out = vec![script_of(w.first().copied().unwrap_or(0))];
    unsafe {
        let n = LCMapStringEx(null(), flags, w.as_ptr(), w.len() as i32, null_mut(), 0, null(), null(), 0);
        if n <= 0 {
            return Vec::new(); // тоді — звичайне порівняння (`model::name_cmp`)
        }
        let at = out.len();
        out.resize(at + n as usize, 0);
        LCMapStringEx(null(), flags, w.as_ptr(), w.len() as i32, out[at..].as_mut_ptr() as *mut u16, n, null(), null(), 0);
    }
    out
}

/// Порядок назв: цифри й знаки, потім латиниця, потім кирилиця — за будь-якої мови Windows (0.45);
/// усередині — як у Провіднику («file2» раніше за «file10», без огляду на регістр).
pub fn cmp_logical(a: &[u16], b: &[u16]) -> Ordering {
    let s = |w: &[u16]| script_of(w.first().copied().unwrap_or(0));
    let o = s(a).cmp(&s(b));
    if o != Ordering::Equal {
        return o;
    }
    unsafe { StrCmpLogicalW(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

pub fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    unsafe {
        let w = wide(s);
        let mut buf = vec![0u16; 4096];
        let n = ExpandEnvironmentStringsW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
        if n == 0 || n as usize > buf.len() {
            s.to_string()
        } else {
            from_wide(&buf)
        }
    }
}

pub mod folders {
    pub use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop as DESKTOP, FOLDERID_Documents as DOCUMENTS, FOLDERID_Downloads as DOWNLOADS,
        FOLDERID_Music as MUSIC, FOLDERID_Pictures as PICTURES, FOLDERID_Profile as PROFILE,
        FOLDERID_Videos as VIDEOS,
    };
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut p: *mut u16 = null_mut();
        let hr = SHGetKnownFolderPath(id, 0, null_mut(), &mut p);
        if hr < 0 || p.is_null() {
            return None;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        CoTaskMemFree(p as *const c_void);
        Some(PathBuf::from(s))
    }
}

/// Запустити файл/програму з дієсловом оболонки («open», «runas»…). true — успішно.
pub fn run_verb(verb: &str, file: &str, params: &str, dir: Option<&Path>) -> bool {
    shell_execute(verb, file, (!params.is_empty()).then_some(params), dir) > 32
}

/// Те саме, що `run_verb`, але з вікном-власником (вікно UAC з'являється поверх нього).
pub fn run_verb_owned(verb: &str, file: &str, params: &str, owner: *mut c_void) -> bool {
    let (v, f, p) = (wide(verb), wide(file), wide(params));
    unsafe { ShellExecuteW(owner as _, v.as_ptr(), f.as_ptr(), p.as_ptr(), null(), SW_SHOWNORMAL) as isize > 32 }
}

/// Відкрити адресу в браузері за замовчуванням. `egui`'s `open_url` у «Теці» нічого не робить: eframe
/// зібрано без відкривання посилань (0.46.7). У фоні — щоб вікно не чекало на запуск браузера.
pub fn open_url(url: &str) {
    let url = url.to_string();
    std::thread::spawn(move || {
        com_init();
        shell_execute("open", &url, None, None);
    });
}

fn shell_execute(verb: &str, file: &str, params: Option<&str>, dir: Option<&Path>) -> isize {
    let v = wide(verb);
    let f = wide(file);
    let p = params.map(wide);
    let d = dir.map(wide);
    unsafe {
        ShellExecuteW(
            null_mut(),
            v.as_ptr(),
            f.as_ptr(),
            p.as_ref().map_or(null(), |x| x.as_ptr()),
            d.as_ref().map_or(null(), |x| x.as_ptr()),
            SW_SHOWNORMAL,
        ) as isize
    }
}

/// Відкрити файл програмою за замовчуванням (або діалог «Відкрити за допомогою»).
pub fn open(path: &Path) -> Result<(), String> {
    let s = path.to_string_lossy();
    let r = shell_execute("open", &s, None, path.parent());
    if r > 32 {
        return Ok(());
    }
    // немає програми для такого типу — вибір програми Windows
    if r == 31 {
        // вікно з кнопкою «Завжди»: вибрана програма стане типовою для цього типу (0.46.8)
        choose_default_app(path.to_path_buf());
        return Ok(());
    }
    Err(crate::tr!("Не вдалося відкрити «{}» (код {r})", s, r))
}

/// Не вдалося відкрити у фоні — для рядка стану (`take_open_errors`).
static OPEN_ERRORS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn take_open_errors() -> Vec<String> {
    std::mem::take(&mut *OPEN_ERRORS.lock().unwrap())
}

/// Відкрити файл вибраною програмою у фоні; якщо її вже немає — програмою за замовчуванням.
pub fn open_with_bg(program: PathBuf, file: PathBuf) {
    std::thread::spawn(move || {
        com_init();
        if run_verb("open", &program.to_string_lossy(), &format!("\"{}\"", file.display()), file.parent()) {
            return;
        }
        let mut e = OPEN_ERRORS.lock().unwrap();
        e.push(crate::tr!("Не вдалося запустити «{}» — перевірте «Налаштування → Видалення й архіви»", program.display()));
        drop(e);
        let _ = open(&file);
        wake();
    });
}

/// `open` у фоні (0.44.19): поки Windows запускає програму, антивірус її перевіряє, а диск прокидається,
/// вікно не чекає. `path` обчислюється теж у фоні (напр. файл спершу дістається з архіву).
pub fn open_bg(path: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) {
    std::thread::spawn(move || {
        com_init();
        if let Err(e) = path().and_then(|p| open(&p)) {
            OPEN_ERRORS.lock().unwrap().push(e);
            wake();
            return;
        }
        // деякі програми отримують файл уже після запуску — потік, що їх відкривав, має ще пожити
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

pub fn properties(path: &Path) {
    let verb = wide("properties");
    let file = wide(path);
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = zeroed();
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_INVOKEIDLIST;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut sei);
    }
}

pub fn open_terminal(dir: &Path) {
    let mut d = dir.to_string_lossy().into_owned();
    if d.ends_with('\\') {
        d.push('.');
    }
    if shell_execute("open", "wt.exe", Some(&format!("-d \"{d}\"")), Some(dir)) <= 32 {
        shell_execute("open", "powershell.exe", Some("-NoExit"), Some(dir));
    }
}

// ---------------------------------------------------------------- файлові операції

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileOp {
    Copy,
    Move,
    Recycle,
    Delete,
}

fn multi(paths: &[PathBuf]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().encode_wide());
        v.push(0);
    }
    v.push(0);
    v
}

/// Тихо перемістити файли в Кошик: без питань, прогресу й вікон помилок (для фонових прибирань).
pub fn recycle_quiet(from: &[PathBuf]) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_DELETE;
        s.pFrom = f.as_ptr();
        s.fFlags = (FOF_ALLOWUNDO | 0x0010 | 0x0004 | 0x0400) as _; // + FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 { Ok(()) } else { Err(format!("0x{r:X}")) }
    }
}

/// Блокуючий виклик SHFileOperationW (показує стандартний прогрес і питання Windows).
/// Викликати з окремого потоку.
pub fn file_op(op: FileOp, from: &[PathBuf], to: Option<&Path>) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let t = to.map(|p| multi(&[p.to_path_buf()]));
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = match op {
            FileOp::Copy => FO_COPY,
            FileOp::Move => FO_MOVE,
            _ => FO_DELETE,
        };
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ref().map_or(null(), |v| v.as_ptr());
        let same_dir = to.is_some_and(|d| from.iter().all(|p| p.parent() == Some(d)));
        s.fFlags = match op {
            FileOp::Copy => FOF_ALLOWUNDO | if same_dir { FOF_RENAMEONCOLLISION } else { 0 },
            FileOp::Move => FOF_ALLOWUNDO,
            FileOp::Recycle => FOF_ALLOWUNDO | FOF_WANTNUKEWARNING,
            FileOp::Delete => 0,
        } as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(format!("Операцію не виконано (код 0x{r:X})"))
        }
    }
}

/// Копіювання кожного джерела у свій шлях призначення (FOF_MULTIDESTFILES), без питань про заміну
/// (для синхронізації — користувач уже вибрав дії). Проміжні теки Windows створює сама.
pub fn copy_pairs(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    if pairs.is_empty() {
        return Ok(());
    }
    const FOF_MULTIDESTFILES: u16 = 0x0001;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_NOCONFIRMMKDIR: u16 = 0x0200;
    let from: Vec<PathBuf> = pairs.iter().map(|p| p.0.clone()).collect();
    let to: Vec<PathBuf> = pairs.iter().map(|p| p.1.clone()).collect();
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(&from);
        let t = multi(&to);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_COPY;
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ptr();
        s.fFlags = (FOF_MULTIDESTFILES | FOF_NOCONFIRMATION | FOF_NOCONFIRMMKDIR | FOF_ALLOWUNDO) as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(format!("Копіювання не виконано (код 0x{r:X})"))
        }
    }
}

// ---------------------------------------------------------------- буфер обміну (CF_HDROP)

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let list = multi(paths);
        let hdr = size_of::<DROPFILES>();
        let bytes = hdr + list.len() * 2;
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = hdr as u32;
            (*df).fWide = 1;
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(hdr), list.len() * 2);
            GlobalUnlock(h);
            SetClipboardData(CF_HDROP, h as _);
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GlobalAlloc(GMEM_MOVEABLE, 4);
        if !h2.is_null() {
            *(GlobalLock(h2) as *mut u32) = if cut { 2 } else { 5 };
            GlobalUnlock(h2);
            SetClipboardData(fmt, h2 as _);
        }
        CloseClipboard();
        true
    }
}

/// Зображення в буфер обміну (CF_DIB, 32 біти, рядки знизу вгору).
pub fn clipboard_set_image(w: u32, h: u32, rgba: &[u8]) -> bool {
    const CF_DIB: u32 = 8;
    let mut data: Vec<u8> = Vec::with_capacity(40 + rgba.len());
    data.extend(40u32.to_le_bytes());
    data.extend((w as i32).to_le_bytes());
    data.extend((h as i32).to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(32u16.to_le_bytes());
    data.extend(0u32.to_le_bytes()); // BI_RGB
    data.extend(((w * h * 4) as u32).to_le_bytes());
    data.extend([0u8; 16]);
    for y in (0..h as usize).rev() {
        for px in rgba[y * w as usize * 4..(y + 1) * w as usize * 4].chunks_exact(4) {
            data.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let hm = GlobalAlloc(GMEM_MOVEABLE, data.len());
        let ok = !hm.is_null();
        if ok {
            let p = GlobalLock(hm) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(hm);
            SetClipboardData(CF_DIB, hm as _);
        }
        CloseClipboard();
        ok
    }
}

/// Файли з буфера обміну та чи це «вирізати».
pub fn clipboard_get_files() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_HDROP);
        if h.is_null() {
            CloseClipboard();
            return None;
        }
        let n = DragQueryFileW(h as _, 0xFFFF_FFFF, null_mut(), 0);
        let mut files = Vec::new();
        for i in 0..n {
            let len = DragQueryFileW(h as _, i, null_mut(), 0);
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(h as _, i, buf.as_mut_ptr(), len + 1);
            files.push(PathBuf::from(from_wide(&buf)));
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GetClipboardData(fmt);
        let mut cut = false;
        if !h2.is_null() {
            let p = GlobalLock(h2 as _) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0 && *p & 1 == 0;
                GlobalUnlock(h2 as _);
            }
        }
        CloseClipboard();
        Some((files, cut))
    }
}

pub fn clipboard_clear() {
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}


/// Чи натиснута клавіша зараз (віртуальний код VK_*).
pub fn key_down(vk: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) as u16 & 0x8000 != 0 }
}

/// Локальний час файлу: [рік, місяць, день, година, хвилина].
pub fn local_parts(t: std::time::SystemTime) -> Option<[u16; 5]> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    let v = (d.as_nanos() / 100) as u64 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 };
    unsafe {
        let mut st: SYSTEMTIME = zeroed();
        let mut lt: SYSTEMTIME = zeroed();
        if FileTimeToSystemTime(&ft, &mut st) == 0 || SystemTimeToTzSpecificLocalTime(null(), &st, &mut lt) == 0 {
            return None;
        }
        Some([lt.wYear, lt.wMonth, lt.wDay, lt.wHour, lt.wMinute])
    }
}

/// Локальний час файлу як «дд.мм.рррр гг:хх».
pub fn local_time_string(t: std::time::SystemTime) -> Option<String> {
    let [y, mo, d, h, mi] = local_parts(t)?;
    Some(format!("{d:02}.{mo:02}.{y} {h:02}:{mi:02}"))
}

/// Номер локального дня від 1970-01-01 (для групування за датою).
pub fn local_day(t: std::time::SystemTime) -> Option<i64> {
    let [y, m, d, _, _] = local_parts(t)?;
    let (y, m, d) = (y as i64, m as i64, d as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

// ---------------------------------------------------------------- мініатюри, текст

/// COM у режимі STA для поточного потоку.
pub fn com_init() {
    unsafe {
        CoInitializeEx(null(), 2);
    }
}

/// Мініатюра або велика іконка файлу через IShellItemImageFactory (потік має бути з COM).
/// Повертає (ширина, висота, RGBA, премультипліковано?).
pub fn thumbnail(path: &Path, size: i32) -> Option<(usize, usize, Vec<u8>, bool)> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT};
    unsafe {
        let w = wide(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT).ok()?;
        let r = hbitmap_rgba(hbm.0);
        DeleteObject(hbm.0 as _);
        r
    }
}

unsafe fn hbitmap_rgba(hbm: *mut c_void) -> Option<(usize, usize, Vec<u8>, bool)> {
    let mut bm: BITMAP = zeroed();
    if GetObjectW(hbm as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return None;
    }
    let dc = GetDC(null_mut());
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut px = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(dc, hbm as _, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    ReleaseDC(null_mut(), dc);
    if lines == 0 {
        return None;
    }
    let has_alpha = bm.bmBitsPixel == 32 && px.chunks_exact(4).any(|p| p[3] != 0);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        if !has_alpha {
            p[3] = 255;
        }
    }
    Some((w as usize, h as usize, px, has_alpha))
}

/// Байти в рядок у кодовій сторінці ANSI системи (для старих текстових файлів, напр. cp1251).
pub fn decode_ansi(bytes: &[u8]) -> String {
    decode_cp(bytes, 0)
}

/// Байти в кодовій сторінці `cp` (0 — ANSI, 1 — OEM, або номер, напр. 866) → текст.
pub fn decode_cp(bytes: &[u8], cp: u32) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let n = MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0);
        if n <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut buf = vec![0u16; n as usize];
        MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, buf.as_mut_ptr(), n);
        String::from_utf16_lossy(&buf)
    }
}

// ---------------------------------------------------------------- атрибути, час, посилання

pub fn set_attrs(p: &Path, a: u32) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;
    let a = a & (0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x2000);
    let a = if a == 0 { 0x80 } else { a };
    if unsafe { SetFileAttributesW(wide(p).as_ptr(), a) } == 0 {
        Err(crate::tr!("Не вдалося змінити атрибути «{}»: {}", p.display(), crate::model::io_err(&std::io::Error::last_os_error())))
    } else {
        Ok(())
    }
}

/// Змінити час зміни/створення (також для тек).
pub fn set_times(p: &Path, modified: Option<std::time::SystemTime>, created: Option<std::time::SystemTime>) -> Result<(), String> {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    if modified.is_none() && created.is_none() {
        return Ok(());
    }
    let f = std::fs::OpenOptions::new()
        .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS — щоб відкривались теки
        .open(p)
        .map_err(|e| format!("«{}»: {}", p.display(), crate::model::io_err(&e)))?;
    let mut t = std::fs::FileTimes::new();
    if let Some(m) = modified {
        t = t.set_modified(m);
    }
    if let Some(c) = created {
        t = t.set_created(c);
    }
    f.set_times(t).map_err(|e| format!("«{}»: {}", p.display(), crate::model::io_err(&e)))
}

/// Локальний час → SystemTime.
pub fn local_to_system(y: u16, mo: u16, d: u16, h: u16, mi: u16, s: u16) -> Option<std::time::SystemTime> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    unsafe {
        let lt = SYSTEMTIME { wYear: y, wMonth: mo, wDayOfWeek: 0, wDay: d, wHour: h, wMinute: mi, wSecond: s, wMilliseconds: 0 };
        let mut st: SYSTEMTIME = zeroed();
        let mut ft: FILETIME = zeroed();
        if TzSpecificLocalTimeToSystemTime(null(), &lt, &mut st) == 0 || SystemTimeToFileTime(&st, &mut ft) == 0 {
            return None;
        }
        let v = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        let unix = v.checked_sub(116_444_736_000_000_000)?;
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix * 100))
    }
}

/// Ярлик .lnk через IShellLinkW + IPersistFile (потік має бути з COM STA).
pub fn create_shortcut(target: &Path, lnk: &Path) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|_| crate::i18n::t("Не вдалося створити ярлик (COM)").to_string())?;
        let t = wide(target);
        link.SetPath(PCWSTR(t.as_ptr())).map_err(|e| crate::tr!("Ярлик: {}", e.message()))?;
        if let Some(d) = target.parent() {
            let dw = wide(d);
            let _ = link.SetWorkingDirectory(PCWSTR(dw.as_ptr()));
        }
        let pf: IPersistFile = link.cast().map_err(|_| crate::i18n::t("Не вдалося зберегти ярлик").to_string())?;
        let l = wide(lnk);
        pf.Save(PCWSTR(l.as_ptr()), true).map_err(|e| crate::tr!("Не вдалося зберегти ярлик: {}", e.message()))
    }
}

pub fn hard_link(existing: &Path, new: &Path) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::CreateHardLinkW;
    if unsafe { CreateHardLinkW(wide(new).as_ptr(), wide(existing).as_ptr(), null()) } == 0 {
        Err(crate::tr!("Жорстке посилання: {}", crate::model::io_err(&std::io::Error::last_os_error())))
    } else {
        Ok(())
    }
}

pub fn symlink(target: &Path, link: &Path, dir: bool) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::CreateSymbolicLinkW;
    // 0x2 — SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE (режим розробника)
    let flags = 0x2 | if dir { 0x1 } else { 0 };
    if unsafe { CreateSymbolicLinkW(wide(link).as_ptr(), wide(target).as_ptr(), flags) } == 0 {
        let e = std::io::Error::last_os_error();
        Err(if e.raw_os_error() == Some(1314) {
            crate::i18n::t("Символьне посилання потребує режиму розробника Windows або запуску від адміністратора").into()
        } else {
            crate::tr!("Символьне посилання: {}", crate::model::io_err(&e))
        })
    } else {
        Ok(())
    }
}

/// Junction для теки (через `mklink /J`, права адміністратора не потрібні).
pub fn junction(target: &Path, link: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("Junction: {}", decode_ansi(&out.stderr).trim()))
    }
}

/// Стандартний діалог «Зберегти як». `filter` — пари (опис, маска).
pub fn save_file_dialog(title: &str, default_name: &str, dir: Option<&Path>, filter: &[(&str, &str)], ext: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OPENFILENAMEW};
    let mut f: Vec<u16> = Vec::new();
    for (d, m) in filter {
        f.extend(OsStr::new(d).encode_wide());
        f.push(0);
        f.extend(OsStr::new(m).encode_wide());
        f.push(0);
    }
    f.push(0);
    let mut buf = vec![0u16; 1024];
    for (i, c) in default_name.encode_utf16().take(1000).enumerate() {
        buf[i] = c;
    }
    let t = wide(title);
    let e = wide(ext);
    let d = dir.map(wide);
    unsafe {
        let mut o: OPENFILENAMEW = zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = f.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrTitle = t.as_ptr();
        o.lpstrDefExt = e.as_ptr();
        o.lpstrInitialDir = d.as_ref().map_or(null(), |x| x.as_ptr());
        // власник — вікно «Теки»: діалог модальний і завжди поверх нього (без власника ховався за вікном)
        o.hwndOwner = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        o.Flags = 0x2 | 0x800; // OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST
        if GetSaveFileNameW(&mut o) == 0 {
            return None;
        }
    }
    Some(PathBuf::from(from_wide(&buf)))
}

/// Діалог Windows «Відкрити» для одного наявного файлу.
pub fn open_file_dialog(title: &str, dir: Option<&Path>, filter: &[(&str, &str)]) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OPENFILENAMEW};
    let mut f: Vec<u16> = Vec::new();
    for (d, m) in filter {
        f.extend(OsStr::new(d).encode_wide());
        f.push(0);
        f.extend(OsStr::new(m).encode_wide());
        f.push(0);
    }
    f.push(0);
    let mut buf = vec![0u16; 1024];
    let t = wide(title);
    let d = dir.map(wide);
    unsafe {
        let mut o: OPENFILENAMEW = zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = f.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrTitle = t.as_ptr();
        o.lpstrInitialDir = d.as_ref().map_or(null(), |x| x.as_ptr());
        // власник — вікно «Теки»: діалог модальний і завжди поверх нього (без власника ховався за вікном)
        o.hwndOwner = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        o.Flags = 0x1000 | 0x800 | 0x8; // OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
        if GetOpenFileNameW(&mut o) == 0 {
            return None;
        }
    }
    Some(PathBuf::from(from_wide(&buf)))
}

// ---------------------------------------------------------------- метадані (IPropertyStore)

/// Рядок, виділений COM (CoTaskMemAlloc), → String зі звільненням пам'яті.
unsafe fn take_pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = String::from_utf16_lossy(p.as_wide());
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

/// Сховище властивостей файлу (GPS_READWRITE для запису, інакше GPS_BESTEFFORT).
unsafe fn prop_store(path: &Path, write: bool) -> windows::core::Result<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{SHGetPropertyStoreFromParsingName, GPS_BESTEFFORT, GPS_READWRITE};
    let w = wide(path);
    SHGetPropertyStoreFromParsingName(PCWSTR(w.as_ptr()), None, if write { GPS_READWRITE } else { GPS_BESTEFFORT })
}

/// Властивості файлу, як у вкладці «Подробиці» Провідника: (назва, значення).
/// Читаються через IPropertyStore; назви — локалізовані (IPropertyDescription::GetDisplayName).
pub fn file_properties(path: &Path) -> Vec<(String, String)> {
    use windows::core::Interface;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescription, PSFormatForDisplayAlloc, PSGetPropertyDescription, PDFF_DEFAULT};
    let mut out: Vec<(String, String)> = Vec::new();
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        let n = ps.GetCount().unwrap_or(0);
        for i in 0..n.min(300) {
            let mut key = PROPERTYKEY::default();
            if ps.GetAt(i, &mut key).is_err() {
                continue;
            }
            let Ok(mut pv) = ps.GetValue(&key) else { continue };
            let value = PSFormatForDisplayAlloc(&key, &pv, PDFF_DEFAULT).map(|p| take_pwstr(p)).unwrap_or_default();
            let _ = PropVariantClear(&mut pv);
            if value.trim().is_empty() {
                continue;
            }
            let mut raw: *mut c_void = null_mut();
            let mut name = String::new();
            if PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw).is_ok() && !raw.is_null() {
                let pd = IPropertyDescription::from_raw(raw);
                if let Ok(p) = pd.GetDisplayName() {
                    name = take_pwstr(p);
                }
            }
            if !name.is_empty() && !out.iter().any(|(x, _)| *x == name) {
                out.push((name, value));
            }
        }
    }
    out
}

/// Поля метаданих, які можна змінювати (як «Властивості → Докладно» у Провіднику).
/// (назва, GUID формату, pid, тип: 0 — рядок, 1 — список через «;», 2 — оцінка 0–5 зірок)
pub const META_FIELDS: &[(&str, u128, u32, u8)] = &[
    ("Назва", 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 2, 0),
    ("Тема", 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 3, 0),
    ("Автори", 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 4, 1),
    ("Теги", 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 5, 1),
    ("Коментар", 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 6, 0),
    ("Оцінка", 0x64440492_4C8B_11D1_8B70_080036B11A03, 9, 2),
];

fn meta_key(g: u128, pid: u32) -> windows::Win32::Foundation::PROPERTYKEY {
    windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(g), pid }
}

/// Значення полів `META_FIELDS` (порожній рядок — не задано; оцінка — «0»…«5»).
pub fn read_meta(path: &Path) -> Vec<String> {
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc, PropVariantToUInt32};
    let mut out = vec![String::new(); META_FIELDS.len()];
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        for (i, (_, g, pid, kind)) in META_FIELDS.iter().enumerate() {
            let Ok(mut pv) = ps.GetValue(&meta_key(*g, *pid)) else { continue };
            if pv.Anonymous.Anonymous.vt.0 == 0 {
                continue;
            }
            out[i] = if *kind == 2 {
                PropVariantToUInt32(&pv).map(|n| stars_of(n).to_string()).unwrap_or_default()
            } else {
                PropVariantToStringAlloc(&pv).map(|p| take_pwstr(p)).unwrap_or_default()
            };
            let _ = PropVariantClear(&mut pv);
        }
    }
    out
}

/// Оцінка Windows (1…99) → зірки 0…5.
pub fn stars_of(n: u32) -> u32 {
    match n {
        0 => 0,
        1..=12 => 1,
        13..=37 => 2,
        38..=62 => 3,
        63..=87 => 4,
        _ => 5,
    }
}

/// Записати поля (індекс у `META_FIELDS`, значення). Порожнє значення — прибрати властивість.
pub fn write_meta(path: &Path, vals: &[(usize, String)]) -> Result<(), String> {
    use std::mem::ManuallyDrop;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::StructuredStorage::{InitPropVariantFromStringAsVector, PropVariantClear, PROPVARIANT};
    use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4};
    unsafe {
        let ps = prop_store(path, true).map_err(|_| crate::i18n::t("Цей тип файлів не підтримує зміну властивостей (або файл відкрито в іншій програмі)").to_string())?;
        for (i, v) in vals {
            let Some((name, g, pid, kind)) = META_FIELDS.get(*i) else { continue };
            let v = v.trim();
            let mut pv = PROPVARIANT::default(); // VT_EMPTY — прибрати властивість
            let mut w: Vec<u16> = Vec::new();
            let mut owned = false;
            if !v.is_empty() && !(*kind == 2 && v == "0") {
                match kind {
                    0 => {
                        // VT_LPWSTR: рядок належить нам — PropVariantClear не викликаємо
                        w = wide(v);
                        let a = &mut *pv.Anonymous.Anonymous;
                        a.vt = VT_LPWSTR;
                        a.Anonymous.pwszVal = PWSTR(w.as_mut_ptr());
                    }
                    1 => {
                        let ws = wide(v);
                        pv = InitPropVariantFromStringAsVector(PCWSTR(ws.as_ptr())).map_err(|e| e.message())?;
                        owned = true;
                    }
                    _ => {
                        let s: u32 = v.parse().unwrap_or(0);
                        let a = &mut *pv.Anonymous.Anonymous;
                        a.vt = VT_UI4;
                        a.Anonymous.ulVal = [0, 1, 25, 50, 75, 99][s.min(5) as usize];
                    }
                }
            }
            let r = ps.SetValue(&meta_key(*g, *pid), &pv);
            if owned {
                let _ = PropVariantClear(&mut pv);
            }
            let _ = ManuallyDrop::new(pv);
            drop(w);
            if let Err(e) = r {
                return Err(format!("Поле «{name}» не можна змінити для цього файлу (0x{:08X})", e.code().0 as u32));
            }
        }
        ps.Commit()
            .map_err(|e| format!("Не вдалося зберегти властивості (0x{:08X}) — можливо, файл відкрито в іншій програмі", e.code().0 as u32))
    }
}

/// Прочитати пароль з Диспетчера облікових даних Windows (загальний запис).
pub fn cred_read(target: &str) -> Option<String> {
    use windows_sys::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
    unsafe {
        let mut c: *mut CREDENTIALW = null_mut();
        if CredReadW(wide(target).as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 || c.is_null() {
            return None;
        }
        let n = (*c).CredentialBlobSize as usize / 2;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts((*c).CredentialBlob as *const u16, n));
        CredFree(c as *const c_void);
        Some(s)
    }
}

/// Зберегти пароль у Диспетчері облікових даних Windows (для поточного користувача).
pub fn cred_write(target: &str, secret: &str) -> bool {
    use windows_sys::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
    unsafe {
        let mut t = wide(target);
        let mut user = wide("Teka");
        let blob: Vec<u16> = secret.encode_utf16().collect();
        let mut c: CREDENTIALW = zeroed();
        c.Type = CRED_TYPE_GENERIC;
        c.TargetName = t.as_mut_ptr();
        c.UserName = user.as_mut_ptr();
        c.CredentialBlobSize = (blob.len() * 2) as u32;
        c.CredentialBlob = blob.as_ptr() as *mut u8;
        c.Persist = CRED_PERSIST_LOCAL_MACHINE;
        CredWriteW(&c, 0) != 0
    }
}

/// Темні або світлі меню Windows (контекстне меню, підменю) і заголовок вікна.
/// Використовує неопубліковані, але стабільні з Windows 10 1903 функції uxtheme
/// (ординали 135 SetPreferredAppMode і 136 FlushMenuThemes), як Провідник.
pub fn set_dark_menus(dark: bool) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let ux = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if ux.is_null() {
            return;
        }
        // 2 = ForceDark, 3 = ForceLight
        if let Some(f) = GetProcAddress(ux, 135 as *const u8) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(ux, 136 as *const u8) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

/// Темний заголовок вікна (DWMWA_USE_IMMERSIVE_DARK_MODE).
pub fn set_dark_titlebar(hwnd: *mut c_void, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let v: i32 = dark as i32;
    unsafe {
        DwmSetWindowAttribute(hwnd as _, 20, &v as *const i32 as *const c_void, 4);
    }
}

/// «Накрити» вікно (DWM, атрибут 13): воно існує й малюється, але на екрані його немає.
/// Так вікно ховається на перші кадри — Windows показує щойно відкрите вікно білим, доки
/// програма не віддасть перший кадр.
pub fn cloak(hwnd: *mut c_void, on: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let v: i32 = on as i32;
    unsafe {
        DwmSetWindowAttribute(hwnd as _, 13, &v as *const i32 as *const c_void, 4);
    }
}

/// Вікно підтвердження «Так / Ні» (модальне до головного вікна).
pub fn confirm(title: &str, text: &str) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO};
    unsafe { MessageBoxW(GetActiveWindow(), wide(text).as_ptr(), wide(title).as_ptr(), MB_YESNO | MB_ICONWARNING) == IDYES }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_and_move_via_shell() {
        let base = std::env::temp_dir().join(format!("teka-test-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let f = a.join("файл.txt");
        std::fs::write(&f, "привіт").unwrap();
        file_op(FileOp::Copy, &[f.clone()], Some(&b)).unwrap();
        assert!(b.join("файл.txt").exists() && f.exists());
        // копія в ту саму теку — Windows перейменує («файл - Копія.txt»)
        file_op(FileOp::Copy, &[f.clone()], Some(&a)).unwrap();
        assert_eq!(std::fs::read_dir(&a).unwrap().count(), 2);
        file_op(FileOp::Move, &[f.clone()], Some(&b.join("sub"))).unwrap_or(());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn network_paths() {
        assert_eq!(net_root(Path::new(r"\\srv\share\a\b")), Some(PathBuf::from(r"\\srv\share\")));
        assert!(net_root(Path::new(r"C:\Windows")).is_none());
        assert!(!is_net_root(Path::new(r"C:\")));
        assert!(!is_net_root(Path::new(r"C:\Windows")));
        assert!(dir_available(Path::new(r"C:\Windows")));
        assert!(!dir_available(Path::new(r"C:\немає такої")));
        // недоступний сервер: відповідь одразу, а не після тайм-ауту мережі
        let t = std::time::Instant::now();
        assert!(!dir_available(Path::new(r"\\192.0.2.1\share\тека")));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn shell_names_and_drives() {
        assert!(!type_name("txt", false).is_empty());
        assert!(!drives().is_empty());
        assert!(icon_rgba("file.txt", 0x80, true, false).is_some());
        assert!(icon_rgba("file.txt", 0x80, true, true).is_some_and(|(w, _, _)| w >= 32));
        // шпалери Windows можуть бути відсутні (Windows Server у CI) — тоді частину з JPEG пропускаємо
        let jpg = Path::new(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg");
        if jpg.is_file() {
            jpeg_meta(jpg);
        }
        assert_eq!(cmp_logical(&wide("file2"), &wide("file10")), Ordering::Less);
        let mut v = ["Фото", "apple", "Їжак", "10 фото", "Zebra", "архів", "_temp", "2 фото", "Éclair", "Єва", "Banana"];
        let mut k = v;
        k.sort_by_key(|a| sort_key(a));
        v.sort_by(|a, b| cmp_logical(&wide(a), &wide(b)));
        assert_eq!(k, v, "ключі сортують так само");
        assert_eq!(v, ["_temp", "2 фото", "10 фото", "apple", "Banana", "Éclair", "Zebra", "архів", "Єва", "Їжак", "Фото"]);
        assert_eq!(crate::model::fmt_size(1_960_000_000_000), "1,78 ТБ");
        assert_eq!(crate::model::plural(22, "тека", "теки", "тек"), "22 теки");
        assert_eq!(crate::model::plural(11, "тека", "теки", "тек"), "11 тек");
    }

    fn jpeg_meta(jpg: &Path) {
        let props = file_properties(jpg);
        // метадані: запис і читання на копії JPEG
        let tmp = std::env::temp_dir().join(format!("teka-meta-{}.jpg", std::process::id()));
        std::fs::copy(jpg, &tmp).unwrap();
        com_init();
        write_meta(&tmp, &[(0, "Заголовок".into()), (3, "море; літо".into()), (5, "4".into())]).unwrap();
        let m = read_meta(&tmp);
        assert_eq!(m[0], "Заголовок");
        assert_eq!(m[3], "море; літо");
        assert_eq!(m[5], "4");
        write_meta(&tmp, &[(3, String::new()), (5, "0".into())]).unwrap();
        let m = read_meta(&tmp);
        assert!(m[3].is_empty() && (m[5].is_empty() || m[5] == "0"), "{m:?}");
        std::fs::remove_file(&tmp).unwrap();
        assert!(props.len() > 3, "{props:?}");
    }
}

/// Назва властивості мовою Windows за канонічною назвою (`System.Photo.CameraModel` → «Модель камери»),
/// як у заголовках стовпців Провідника. None — невідома властивість або порожня назва.
pub fn prop_display_name(canonical: &str) -> Option<String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescription, PSGetPropertyDescription, PSGetPropertyKeyFromName};
    unsafe {
        let w = wide(canonical);
        let mut key = PROPERTYKEY::default();
        PSGetPropertyKeyFromName(PCWSTR(w.as_ptr()), &mut key).ok()?;
        let mut raw: *mut c_void = null_mut();
        PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw).ok()?;
        if raw.is_null() {
            return None;
        }
        let pd = IPropertyDescription::from_raw(raw);
        let name = take_pwstr(pd.GetDisplayName().ok()?);
        let name = name.trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

/// Властивості Windows за канонічними назвами (`System.Image.Dimensions`…): для кожної —
/// (текст як у Провіднику, число для сортування) або None (немає / невідома назва). Потік — з COM.
pub fn props_by_name(path: &Path, names: &[&str]) -> Vec<Option<(String, Option<f64>)>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{FILETIME, PROPERTYKEY};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToDouble, PropVariantToFileTime};
    use windows::Win32::System::Variant::PSTIME_FLAGS;
    use windows::Win32::UI::Shell::PropertiesSystem::{PSFormatForDisplayAlloc, PSGetPropertyKeyFromName, PDFF_DEFAULT};
    let mut out = vec![None; names.len()];
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        for (i, n) in names.iter().enumerate() {
            let w = wide(n);
            let mut key = PROPERTYKEY::default();
            if PSGetPropertyKeyFromName(PCWSTR(w.as_ptr()), &mut key).is_err() {
                continue;
            }
            let Ok(mut pv) = ps.GetValue(&key) else { continue };
            if pv.Anonymous.Anonymous.vt.0 == 0 {
                continue;
            }
            let text = PSFormatForDisplayAlloc(&key, &pv, PDFF_DEFAULT).map(|p| take_pwstr(p)).unwrap_or_default();
            let num = PropVariantToDouble(&pv).ok().or_else(|| {
                PropVariantToFileTime(&pv, PSTIME_FLAGS(0)).ok().map(|ft: FILETIME| ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) as f64)
            });
            let _ = PropVariantClear(&mut pv);
            if !text.trim().is_empty() {
                out[i] = Some((text.trim().trim_start_matches('\u{200e}').to_string(), num));
            }
        }
    }
    out
}

/// Хешування через Windows CNG (BCrypt): 1 — MD5, 2 — SHA-1, 3 — SHA-256.
pub struct Hasher {
    alg: windows_sys::Win32::Security::Cryptography::BCRYPT_ALG_HANDLE,
    h: windows_sys::Win32::Security::Cryptography::BCRYPT_HASH_HANDLE,
    len: usize,
}

impl Hasher {
    pub fn new(algo: usize) -> Option<Self> {
        use windows_sys::Win32::Security::Cryptography::*;
        let (id, len) = match algo {
            1 => (BCRYPT_MD5_ALGORITHM, 16),
            2 => (BCRYPT_SHA1_ALGORITHM, 20),
            3 => (BCRYPT_SHA256_ALGORITHM, 32),
            _ => return None,
        };
        unsafe {
            let mut alg = null_mut();
            if BCryptOpenAlgorithmProvider(&mut alg, id, null(), 0) != 0 {
                return None;
            }
            let mut h = null_mut();
            if BCryptCreateHash(alg, &mut h, null_mut(), 0, null(), 0, 0) != 0 {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            Some(Hasher { alg, h, len })
        }
    }

    pub fn update(&mut self, b: &[u8]) -> Option<()> {
        unsafe { (windows_sys::Win32::Security::Cryptography::BCryptHashData(self.h, b.as_ptr(), b.len() as u32, 0) == 0).then_some(()) }
    }

    pub fn finish(self) -> Option<Vec<u8>> {
        let mut out = vec![0u8; self.len];
        unsafe { (windows_sys::Win32::Security::Cryptography::BCryptFinishHash(self.h, out.as_mut_ptr(), out.len() as u32, 0) == 0).then_some(out) }
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        use windows_sys::Win32::Security::Cryptography::*;
        unsafe {
            BCryptDestroyHash(self.h);
            BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

/// Розмір файлу на диску: стиснутий/розріджений розмір, округлений до кластера тома.
pub fn size_on_disk(p: &Path) -> Option<u64> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, GetDiskFreeSpaceW, GetVolumePathNameW};
    static CLUSTER: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
    let w = wide(p);
    unsafe {
        let mut hi = 0u32;
        let lo = GetCompressedFileSizeW(w.as_ptr(), &mut hi);
        if lo == u32::MAX && windows_sys::Win32::Foundation::GetLastError() != 0 {
            return None;
        }
        let size = (hi as u64) << 32 | lo as u64;
        let mut vol = [0u16; 300];
        let root = if GetVolumePathNameW(w.as_ptr(), vol.as_mut_ptr(), vol.len() as u32) != 0 {
            String::from_utf16_lossy(&vol[..vol.iter().position(|&c| c == 0).unwrap_or(0)])
        } else {
            String::new()
        };
        let mut g = CLUSTER.lock().unwrap();
        let map = g.get_or_insert_with(HashMap::new);
        let cl = *map.entry(root.clone()).or_insert_with(|| {
            let (mut spc, mut bps, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
            let rw = wide(&root);
            if GetDiskFreeSpaceW(rw.as_ptr(), &mut spc, &mut bps, &mut free, &mut total) != 0 {
                (spc as u64 * bps as u64).max(1)
            } else {
                4096
            }
        });
        Some(size.div_ceil(cl) * cl)
    }
}

// ---------------------------------------------------------------- значки хмарних тек і «кракозябри» (0.44.2)

/// GUID з рядка «{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}».
pub fn guid_from_str(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    let p = |a: usize, b: usize| u64::from_str_radix(&h[a..b], 16).ok();
    let mut d4 = [0u8; 8];
    for (i, b) in d4.iter_mut().enumerate() {
        *b = p(16 + i * 2, 18 + i * 2)? as u8;
    }
    Some(GUID { data1: p(0, 8)? as u32, data2: p(8, 12)? as u16, data3: p(12, 16)? as u16, data4: d4 })
}

/// Підрозділи ключа HKCU.
fn reg_subkeys(key: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let mut out = Vec::new();
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return out;
        }
        let mut i = 0;
        loop {
            let mut buf = [0u16; 256];
            let mut n = buf.len() as u32;
            if RegEnumKeyExW(h, i, buf.as_mut_ptr(), &mut n, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
            i += 1;
        }
        RegCloseKey(h);
    }
    out
}

/// Значок хмарної теки (OneDrive тощо) так, як його бере Провідник для панелі навігації:
/// `Explorer\Desktop\NameSpace` → CLSID, тека якого — ця (`TargetFolderPath` або
/// `TargetKnownFolder`) → `DefaultIcon` («файл,номер»). Потрібно, бо desktop.ini у теці OneDrive
/// може вказувати на старий, уже видалений OneDrive.exe — тоді Windows дає звичайну теку.
pub fn cloud_icon_resource(path: &Path) -> Option<String> {
    let want = path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    for c in reg_subkeys(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace") {
        let base = format!(r"Software\Classes\CLSID\{c}");
        let bag = format!(r"{base}\Instance\InitPropertyBag");
        let target = crate::system::reg_get(&bag, Some("TargetFolderPath")).map(PathBuf::from).or_else(|| {
            crate::system::reg_get(&bag, Some("TargetKnownFolder")).and_then(|g| guid_from_str(&g)).and_then(|g| known_folder(&g))
        });
        let Some(t) = target else { continue };
        if t.to_string_lossy().trim_end_matches('\\').to_lowercase() == want {
            return crate::system::reg_get(&format!(r"{base}\DefaultIcon"), None).filter(|s| !s.is_empty());
        }
    }
    None
}

/// Значок з ресурсу «файл,номер» (як у `DefaultIcon`): RGBA, малий (16) або великий (32).
pub fn icon_from_resource(spec: &str, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    let spec = spec.trim().trim_matches('"');
    let (file, idx) = match spec.rsplit_once(',') {
        Some((f, i)) if i.trim().parse::<i32>().is_ok() => (f.trim().trim_matches('"'), i.trim().parse::<i32>().unwrap()),
        _ => (spec, 0),
    };
    let file = expand_env(file);
    unsafe {
        let mut big = null_mut();
        let mut small = null_mut();
        let n = ExtractIconExW(wide(&file).as_ptr(), idx, if large { &mut big } else { null_mut() }, if large { null_mut() } else { &mut small }, 1);
        let h = if large { big } else { small };
        if n == 0 || h.is_null() {
            return None;
        }
        let r = hicon_to_rgba(h as _);
        DestroyIcon(h);
        r
    }
}

/// «Кракозябри»: назва в UTF-8, яку якась програма записала як ANSI (1251) — «Р”РѕРєСѓРјРµРЅС‚Рё»
/// замість «Документи». Повертає виправлену назву, лише якщо байти 1251 складаються в правильний
/// UTF-8 з кирилицею (справжній кириличний текст у 1251 майже ніколи не є правильним UTF-8).
pub fn fix_mojibake(name: &str) -> Option<String> {
    use windows_sys::Win32::Globalization::WideCharToMultiByte;
    // швидка перевірка: кирилиця в UTF-8 починається байтами D0/D1, а вони в 1251 — «Р»/«С»
    if name.chars().filter(|&c| c == 'Р' || c == 'С').count() < 2 {
        return None;
    }
    let w: Vec<u16> = name.encode_utf16().collect();
    let mut buf = vec![0u8; w.len() * 2 + 4];
    let mut used_default = 0i32;
    // WC_NO_BEST_FIT_CHARS — без «схожих» замін: символ поза 1251 = не кракозябри
    let n = unsafe { WideCharToMultiByte(1251, 0x400, w.as_ptr(), w.len() as i32, buf.as_mut_ptr(), buf.len() as i32, null(), &mut used_default) };
    if n <= 0 || used_default != 0 {
        return None;
    }
    let s = String::from_utf8(buf[..n as usize].to_vec()).ok()?;
    (s != name && s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))).then_some(s)
}

#[cfg(test)]
mod mojibake_tests {
    #[test]
    fn mojibake() {
        assert_eq!(super::fix_mojibake("Р”РѕРєСѓРјРµРЅС‚Рё").as_deref(), Some("Документи"));
        assert_eq!(super::fix_mojibake("Документи"), None);
        assert_eq!(super::fix_mojibake("РЎРЄРЛ"), None);
        assert_eq!(super::fix_mojibake("Сортування Розмір"), None);
        assert_eq!(super::fix_mojibake("Dying Light"), None);
        let g = super::guid_from_str("{a52bba46-e9e1-435f-b3d9-28daa648c0f6}").unwrap();
        assert_eq!((g.data1, g.data2, g.data3, g.data4[0], g.data4[7]), (0xa52bba46, 0xe9e1, 0x435f, 0xb3, 0xf6));
    }

    /// Лише на ПК з OneDrive: значок хмарної теки з реєстру й «кракозябри» в її вмісті.
    #[test]
    #[ignore]
    fn cloud_icon_here() {
        let od = std::env::var_os("OneDrive").map(std::path::PathBuf::from).expect("OneDrive");
        let spec = super::cloud_icon_resource(&od);
        println!("icon spec: {spec:?}");
        let img = spec.as_deref().and_then(|s| super::icon_from_resource(s, false));
        println!("icon: {:?}", img.as_ref().map(|(w, h, _)| (*w, *h)));
        assert!(img.is_some());
        for e in std::fs::read_dir(&od).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(f) = super::fix_mojibake(&n) {
                println!("fixed: {n} -> {f}");
            }
        }
    }
}

// ---------------------------------------------------------------- відкрити за допомогою (0.46.8)

/// Програма, яку Windows радить для типу файла (SHAssocEnumHandlers).
pub struct AppHandler {
    /// Ідентифікатор (зазвичай повний шлях до exe) — за ним програму знаходить `open_with_app`.
    pub id: String,
    /// Назва для меню («Фотографії», «Paint»).
    pub name: String,
    /// Значок 16×16 RGBA.
    pub icon: Option<(usize, usize, Vec<u8>)>,
}

/// Розширення файла з крапкою (`.jpg`) або None.
fn dot_ext(path: &Path) -> Option<String> {
    path.extension().map(|e| format!(".{}", e.to_string_lossy())).filter(|e| e.len() > 1)
}

fn enum_handlers(path: &Path) -> Vec<windows::Win32::UI::Shell::IAssocHandler> {
    use windows::Win32::UI::Shell::{SHAssocEnumHandlers, ASSOC_FILTER_RECOMMENDED};
    let Some(ext) = dot_ext(path) else { return Vec::new() };
    let w = wide(&ext);
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = SHAssocEnumHandlers(windows::core::PCWSTR(w.as_ptr()), ASSOC_FILTER_RECOMMENDED) else { return out };
        loop {
            let mut one: [Option<windows::Win32::UI::Shell::IAssocHandler>; 1] = [None];
            let mut got = 0u32;
            if en.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            if let Some(h) = one[0].take() {
                out.push(h);
            }
            if out.len() >= 24 {
                break;
            }
        }
    }
    out
}

/// Рекомендовані програми для файла — для підменю «Відкрити за допомогою ▸».
pub fn open_with_apps(path: &Path) -> Vec<AppHandler> {
    com_init();
    let mut v: Vec<AppHandler> = Vec::new();
    for h in enum_handlers(path) {
        unsafe {
            let id = h.GetName().map(|p| take_pwstr(p)).unwrap_or_default();
            let name = h.GetUIName().map(|p| take_pwstr(p)).unwrap_or_default();
            if id.is_empty() || name.is_empty() || v.iter().any(|a| a.id.eq_ignore_ascii_case(&id)) {
                continue;
            }
            let mut loc = windows::core::PWSTR::null();
            let mut idx = 0i32;
            // значок самого exe — повнорозмірний; логотип пакета (Магазин) має прозорі поля, тож лише запасний
            let exe_icon = if id.to_lowercase().ends_with(".exe") { icon_rgba(&id, 0, false, false) } else { None };
            let icon = if exe_icon.is_some() {
                exe_icon
            } else if h.GetIconLocation(&mut loc, &mut idx).is_ok() && !loc.is_null() {
                let file = take_pwstr(loc);
                icon_from_location(&file, idx)
            } else {
                None
            };
            v.push(AppHandler { id, name, icon });
        }
    }
    v
}

/// Логотип програми з Магазину 16×16 (прозоре поле, якщо малюнок не квадратний).
fn package_logo(res: &str) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    let mut buf = [0u16; 1024];
    let src = wide(res);
    if unsafe { SHLoadIndirectString(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, null()) } < 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
    let img = crate::imaging::decode_file(&path, Some(96)).ok()?;
    let (w, h) = (img.width as usize, img.height as usize);
    // логотипи «AppList» мають прозорі поля — обрізати їх, інакше значок дрібніший за інші
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if img.rgba[(y * w + x) * 4 + 3] > 8 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    // квадрат навколо малюнка, зменшений до 16×16 усередненням (з урахуванням прозорості)
    let side = (x1 - x0).max(y1 - y0);
    let (cx, cy) = (x0 as f32 - (side - (x1 - x0)) as f32 / 2.0, y0 as f32 - (side - (y1 - y0)) as f32 / 2.0);
    let step = side as f32 / 16.0;
    let mut px = vec![0u8; 16 * 16 * 4];
    for ty in 0..16 {
        for tx in 0..16 {
            let (mut acc, mut n) = ([0f32; 4], 0f32);
            let (sx0, sy0) = (cx + tx as f32 * step, cy + ty as f32 * step);
            let k = (step.ceil() as usize).max(1);
            for dy in 0..k {
                for dx in 0..k {
                    let (sx, sy) = ((sx0 + dx as f32 * step / k as f32) as isize, (sy0 + dy as f32 * step / k as f32) as isize);
                    n += 1.0;
                    if sx < 0 || sy < 0 || sx as usize >= w || sy as usize >= h {
                        continue;
                    }
                    let i = (sy as usize * w + sx as usize) * 4;
                    let al = img.rgba[i + 3] as f32;
                    for c in 0..3 {
                        acc[c] += img.rgba[i + c] as f32 * al;
                    }
                    acc[3] += al;
                }
            }
            let o = (ty * 16 + tx) * 4;
            if acc[3] > 0.0 {
                for c in 0..3 {
                    px[o + c] = (acc[c] / acc[3]).round() as u8;
                }
                px[o + 3] = (acc[3] / n).round() as u8;
            }
        }
    }
    Some((16, 16, px))
}

/// Малий значок з файла й номера (`шлях,індекс`, як у реєстрі; від'ємний — ідентифікатор ресурсу).
fn icon_from_location(file: &str, idx: i32) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    let file = std::env::var("SystemRoot").map(|r| file.replace("%SystemRoot%", &r)).unwrap_or_else(|_| file.to_string());
    // «@{пакет?ms-resource://…}» — значок програми з Магазину: ExtractIconEx його не знає, а
    // SHLoadIndirectString дає шлях до PNG-логотипа пакета потрібного масштабу
    if file.starts_with('@') {
        return package_logo(&file);
    }
    unsafe {
        let w = wide(&file);
        let mut small = null_mut();
        if ExtractIconExW(w.as_ptr(), idx, null_mut(), &mut small, 1) == 0 || small.is_null() {
            return None;
        }
        let r = hicon_to_rgba(small as _);
        DestroyIcon(small);
        r
    }
}

/// Відкрити файл вибраною в підменю програмою (у фоні: запуск програми не тримає вікно).
pub fn open_with_app(path: PathBuf, id: String) {
    std::thread::spawn(move || {
        com_init();
        let ok = (|| unsafe {
            use windows::Win32::System::Com::IDataObject;
            use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};
            let h = enum_handlers(&path).into_iter().find(|h| h.GetName().map(|p| take_pwstr(p)).is_ok_and(|n| n.eq_ignore_ascii_case(&id)))?;
            let w = wide(&path);
            let item: IShellItem = SHCreateItemFromParsingName(windows::core::PCWSTR(w.as_ptr()), None).ok()?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).ok()?;
            h.Invoke(&data).ok()
        })();
        if ok.is_none() {
            OPEN_ERRORS.lock().unwrap().push(crate::tr!("Не вдалося відкрити «{}»", path.display()));
            wake();
        }
        // програма може читати файл уже після запуску
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

/// «Вибрати іншу програму» (0.46.8): вікно Windows «Виберіть програму» з кнопками «Завжди» і «Лише
/// один раз» — «Завжди» робить програму типовою для цього типу файла (записує сама Windows). Вікно
/// з'являється за 4–8 с і є окремим процесом (OpenWith); виклик — у фоновому потоці, власник — головне
/// вікно «Теки». Якщо меню оболонки недоступне — SHOpenWithDialog (там лише «Лише один раз»).
pub fn choose_default_app(path: PathBuf) {
    let owner = crate::system::main_window() as isize;
    std::thread::spawn(move || {
        com_init();
        if crate::shellmenu::run_openas(&path, owner) {
            // меню оболонки ще може звертатися до файла, поки запускається вікно вибору
            std::thread::sleep(std::time::Duration::from_secs(5));
            return;
        }
        use windows::Win32::UI::Shell::{SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO};
        let w = wide(&path);
        let info = OPENASINFO {
            pcszFile: windows::core::PCWSTR(w.as_ptr()),
            pcszClass: windows::core::PCWSTR::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
        };
        let hwnd = (owner != 0).then_some(windows::Win32::Foundation::HWND(owner as _));
        // скасування вікна — теж «помилка» (ERROR_CANCELLED), її не показувати
        let _ = unsafe { SHOpenWithDialog(hwnd, &info) };
    });
}

#[cfg(test)]
mod open_with_tests {
    /// Лише цей ПК: для .txt Windows радить хоча б Блокнот, у кожної програми є назва й ідентифікатор.
    #[test]
    #[ignore]
    fn apps_for_txt() {
        let f = std::env::temp_dir().join(std::env::var("TEKA_OW").unwrap_or("teka-open-with.txt".into()));
        std::fs::write(&f, "x").unwrap();
        let apps = super::open_with_apps(&f);
        for a in &apps {
            println!("{} | {} | icon={:?}", a.name, a.id, a.icon.as_ref().map(|(w, h, p)| (w, h, p.chunks(4).filter(|c| c[3] > 0).count())));
        }
        assert!(!apps.is_empty());
        assert!(apps.iter().all(|a| !a.name.is_empty() && !a.id.is_empty()));
        let _ = std::fs::remove_file(&f);
    }
}
