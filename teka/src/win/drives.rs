//! Диски: перелік, тип, мережеві диски, «повільні» шляхи й очікування диска.

use super::*;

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
pub(super) struct DriveData {
    name: Option<String>,
    total: u64,
    free: u64,
    fs: String,
    /// `seek_penalty`: true — жорсткий диск, false — SSD.
    seek: Option<bool>,
}

/// Вільне місце (для користувача) на томі, де лежить `path` (тека; підходить і мережевий шлях).
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    let w = wide(path);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) } != 0).then_some(avail)
}

pub(super) fn drive_data(root: &str) -> DriveData {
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
pub(super) struct NetDrive {
    data: DriveData,
    busy: bool,
    checked: Option<std::time::Instant>,
}

pub(super) static NET_DRIVES: std::sync::Mutex<std::collections::BTreeMap<char, NetDrive>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
pub(super) static NET_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(super) static NET_WAKER: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn set_drives_waker(ctx: eframe::egui::Context) {
    let _ = NET_WAKER.set(ctx);
}

/// Стежити, чи з'явилася або зникла літера диска (флешка, мережевий диск, підключений деінде або відключений
/// у вікні Windows): `GetLogicalDrives` лише читає маску й дисків не будить. Викликати раз.
pub fn watch_drives() {
    let _ = std::thread::Builder::new().name("drive-letters".into()).spawn(|| {
        let mut old = unsafe { GetLogicalDrives() };
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let new = unsafe { GetLogicalDrives() };
            if new != old {
                old = new;
                net_changed();
            }
        }
    });
}

/// Чи змінилися відомості про диски від минулого разу (тоді перечитати `drives`).
pub fn take_drives_changed() -> bool {
    NET_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Диск: одразу — те, що вже відомо, а свіжі відомості збирає окремий потік (не більше одного на диск
/// і не частіше ніж раз на `every`). Друге значення — чи цей виклик почав опитування.
pub(super) fn poll_drive(letter: char, net: bool, every: std::time::Duration) -> (DriveData, bool) {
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

pub(super) const NET_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Скільки потік вікна може чекати на диск. Звичайний відповідає за частки мілісекунди, тож список
/// з'являється в тому ж кадрі; сплячий розкручується секундами — його відповідь прийде пізніше (0.44.19).
pub const DISK_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// Скільки вікно чекає на список теки чи архіву, перш ніж показати місце порожнім і дочекатися його
/// в наступних кадрах. Мала тека встигає (без миготіння), велика не зупиняє вікна (0.46.3).
pub const LIST_WAIT: std::time::Duration = std::time::Duration::from_millis(20);

pub(super) static DRIVE_READY: std::sync::Condvar = std::sync::Condvar::new();

/// Диски, що не відповіли за `DISK_WAIT`: поки запит триває, на них більше не чекати.
pub(super) static STUCK: std::sync::Mutex<std::collections::BTreeMap<PathBuf, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(super) fn disk_of(p: &Path) -> PathBuf {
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

/// Збережені мережеві диски, яких у цьому сеансі немає (0.47.1): сервер не відповідав під час входу в Windows
/// або «Теку» запущено від адміністратора (у такого процесу свої підключення). Літера → «\\сервер\ресурс».
static UNCONNECTED: std::sync::Mutex<std::collections::BTreeMap<char, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Куди веде збережений диск `letter` (HKCU\Network; без звертання до мережі).
fn remembered(letter: char) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(&format!("Network\\{letter}")).as_ptr(), wide("RemotePath").as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut c_void, &mut len) };
    let s = from_wide(&buf);
    (r == 0 && !s.is_empty()).then_some(s)
}

/// Чи `letter` — мережевий диск: підключений або лише збережений.
fn is_net_letter(letter: char) -> bool {
    match unsafe { GetDriveTypeW(wide(&format!("{letter}:\\")).as_ptr()) } {
        4 => true,
        1 => UNCONNECTED.lock().unwrap().contains_key(&letter.to_ascii_uppercase()),
        _ => false,
    }
}

/// Чому мережевий диск недоступний — для показу поруч із назвою; `None` — з ним усе гаразд.
pub fn net_drive_state(root: &Path) -> Option<&'static str> {
    let l = root.to_string_lossy().chars().next()?;
    if UNCONNECTED.lock().unwrap().contains_key(&l) {
        return Some(crate::i18n::t("не підключено"));
    }
    net_drive_offline(root).then(|| crate::i18n::t("не в мережі"))
}

/// Підключити збережений диск, якщо шлях веде на нього, з обліковими даними, які пам'ятає Windows. Чекає на
/// мережу — лише у фоні й лише коли теку відкриває користувач: повторні спроби з хибним паролем
/// могли б заблокувати його обліковий запис.
pub fn connect_net_drive(p: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection2W, NETRESOURCEW, RESOURCETYPE_DISK};
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return Ok(()) };
    let Prefix::Disk(l) = pre.kind() else { return Ok(()) };
    let l = l.to_ascii_uppercase() as char;
    if net_root(p).is_some_and(|r| SIGNING_IN.lock().unwrap().contains(&r)) {
        return Ok(()); // відкрито вікно входу — не підключати тим часом зі старим паролем
    }
    let Some(remote) = UNCONNECTED.lock().unwrap().get(&l).cloned() else { return Ok(()) };
    let (mut local, mut remote) = (wide(&format!("{l}:")), wide(&remote));
    let mut nr: NETRESOURCEW = unsafe { std::mem::zeroed() };
    nr.dwType = RESOURCETYPE_DISK;
    nr.lpLocalName = local.as_mut_ptr();
    nr.lpRemoteName = remote.as_mut_ptr();
    let r = unsafe { WNetAddConnection2W(&nr, null(), null(), 0) };
    // 85 (ERROR_ALREADY_ASSIGNED), 1202 (ERROR_DEVICE_ALREADY_REMEMBERED) — диск тим часом уже підключено
    if r != 0 && !matches!(r, 85 | 1202) {
        return Err(std::io::Error::from_raw_os_error(r as i32));
    }
    connected(l);
    Ok(())
}

/// Диск `l` щойно підключено: назву й розмір прочитати заново.
fn connected(l: char) {
    UNCONNECTED.lock().unwrap().remove(&l);
    if let Some(d) = NET_DRIVES.lock().unwrap().get_mut(&l) {
        d.checked = None;
    }
    net_changed();
}

/// Перечитати диски й мережеві теки, які не вдалося відкрити.
pub fn net_changed() {
    NET_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
    wake();
}

/// Мережеві корені, куди сервер не пустив без входу (`note_net_error`), — для кнопки «Увійти на сервер…».
static NEED_LOGIN: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Корені, для яких зараз відкрито вікно входу: диск на цей час відключено, тож помилки читання нічого не значать.
static SIGNING_IN: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Запам'ятати, чи причина невдачі з мережевою текою — облікові дані (`None` — теку прочитано).
pub fn note_net_error(p: &Path, e: Option<&std::io::Error>) {
    let Some(root) = net_root(p) else { return };
    if SIGNING_IN.lock().unwrap().contains(&root) {
        return;
    }
    let login = match e.and_then(|e| e.raw_os_error()) {
        // хибний пароль, невідоме ім'я, порожній пароль заборонено, потрібен вхід
        Some(86 | 1326 | 1327 | 1244 | 2202) => true,
        // «доступ заборонено» до самого ресурсу, а не до однієї з його тек
        Some(5) => p.components().count() <= root.components().count(),
        _ => false,
    };
    let mut m = NEED_LOGIN.lock().unwrap();
    if login {
        m.insert(root);
    } else {
        m.remove(&root);
    }
}

pub fn net_login_needed(p: &Path) -> bool {
    net_root(p).is_some_and(|r| NEED_LOGIN.lock().unwrap().contains(&r))
}

/// Увійти на сервер через вікно Windows (пароль «Тека» не бачить; запам'ятати його пропонує сама Windows).
/// Чекає на користувача — лише у фоні. Помилка 1223 — користувач передумав.
pub fn net_login(p: &Path, owner: isize) -> std::io::Result<()> {
    let Some(root) = net_root(p) else { return Ok(()) };
    if !SIGNING_IN.lock().unwrap().insert(root.clone()) {
        return Ok(()); // вікно входу вже відкрите
    }
    let r = sign_in(&root, owner);
    SIGNING_IN.lock().unwrap().remove(&root);
    r
}

fn sign_in(root: &Path, owner: isize) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection3W, WNetCancelConnection2W, WNetGetConnectionW, CONNECT_INTERACTIVE, CONNECT_PROMPT, NETRESOURCEW, RESOURCETYPE_DISK};
    let text = root.to_string_lossy().trim_end_matches('\\').to_string();
    let letter = text.strip_suffix(':').and_then(|s| s.chars().next()).map(|c| c.to_ascii_uppercase());
    let mut local = letter.map(|l| wide(&format!("{l}:")));
    let saved = letter.and_then(|l| UNCONNECTED.lock().unwrap().get(&l).cloned());
    // диск підключено, але під іменем, якому сервер не дає читати
    let was = local.is_some() && saved.is_none();
    let remote = match (&local, saved) {
        (_, Some(r)) => r,
        (Some(l), None) => {
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            let r = unsafe { WNetGetConnectionW(l.as_ptr(), buf.as_mut_ptr(), &mut len) };
            if r != 0 {
                return Err(std::io::Error::from_raw_os_error(r as i32));
            }
            from_wide(&buf)
        }
        (None, None) => text,
    };
    let mut remote = wide(&remote);
    let mut nr: NETRESOURCEW = unsafe { std::mem::zeroed() };
    nr.dwType = RESOURCETYPE_DISK;
    nr.lpLocalName = local.as_mut().map_or(null_mut(), |l| l.as_mut_ptr());
    nr.lpRemoteName = remote.as_mut_ptr();
    // з іншим іменем сервер прийме лише нове підключення; запис про диск у профілі лишається. Відкриті на
    // диску файли не обривати (останнє значення — FALSE)
    let name = local.as_ref().map_or(nr.lpRemoteName as *const u16, |l| l.as_ptr());
    if letter.is_none() || was {
        let r = unsafe { WNetCancelConnection2W(name, 0, 0) };
        if was && r != 0 {
            return Err(std::io::Error::from_raw_os_error(r as i32));
        }
    }
    let r = unsafe { WNetAddConnection3W(owner as _, &nr, null(), null(), CONNECT_INTERACTIVE | CONNECT_PROMPT) };
    if r != 0 && was {
        // не ввійшли — повернути підключення, яке було
        unsafe { WNetAddConnection3W(null_mut(), &nr, null(), null(), 0) };
        // і прочитати теку знову: причина невдачі визначиться заново
        NEED_LOGIN.lock().unwrap().remove(root);
        net_changed();
    }
    if r != 0 && !matches!(r, 85 | 1202) {
        return Err(std::io::Error::from_raw_os_error(r as i32));
    }
    NEED_LOGIN.lock().unwrap().remove(root);
    if let Some(l) = letter {
        connected(l);
    }
    Ok(())
}

/// Вільні літери дисків, від Z: назад; A: і B: — в кінці. Літери збережених дисків теж зайняті.
pub fn free_letters() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    let saved = UNCONNECTED.lock().unwrap();
    ('A'..='Z').rev().filter(|l| mask & (1 << (*l as u8 - b'A')) == 0 && !saved.contains_key(l)).collect()
}

/// Підключити спільну теку як диск `letter`. `keep` — підключати й під час входу у Windows, `other` — спершу спитати
/// ім'я й пароль. Пароль питає Windows у своєму вікні; помилка 1223 — користувач передумав. Чекає — лише у фоні.
pub fn map_drive(letter: char, share: &str, keep: bool, other: bool, owner: isize) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection3W, CONNECT_INTERACTIVE, CONNECT_PROMPT, CONNECT_TEMPORARY, CONNECT_UPDATE_PROFILE, NETRESOURCEW, RESOURCETYPE_DISK};
    let (mut local, mut remote) = (wide(&format!("{letter}:")), wide(share));
    let mut nr: NETRESOURCEW = unsafe { std::mem::zeroed() };
    nr.dwType = RESOURCETYPE_DISK;
    nr.lpLocalName = local.as_mut_ptr();
    nr.lpRemoteName = remote.as_mut_ptr();
    let flags = CONNECT_INTERACTIVE | if other { CONNECT_PROMPT } else { 0 } | if keep { CONNECT_UPDATE_PROFILE } else { CONNECT_TEMPORARY };
    match unsafe { WNetAddConnection3W(owner as _, &nr, null(), null(), flags) } {
        0 => {
            connected(letter);
            Ok(())
        }
        r => Err(std::io::Error::from_raw_os_error(r as i32)),
    }
}

/// Відключити мережевий диск і забути його. `force` — навіть з відкритими файлами. Чекає — лише у фоні.
pub fn unmap_drive(root: &Path, force: bool) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetCancelConnection2W, CONNECT_UPDATE_PROFILE};
    let name = wide(root.to_string_lossy().trim_end_matches('\\'));
    let mut tries = 0;
    let r = loop {
        let r = unsafe { WNetCancelConnection2W(name.as_ptr(), CONNECT_UPDATE_PROFILE, force as i32) };
        // «Тека» щойно вийшла з диска, але стеження за текою й читання ще закінчуються
        if r == 0 || tries == 5 || !drive_in_use(&std::io::Error::from_raw_os_error(r as i32)) {
            break r;
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    net_changed();
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32)) }
}

/// Диск не відключено, бо на ньому відкриті файли (ERROR_OPEN_FILES, ERROR_DEVICE_IN_USE).
pub fn drive_in_use(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(2401 | 2404))
}

/// Чи це збережений мережевий диск, не підключений у цьому сеансі.
pub fn is_unconnected(root: &Path) -> bool {
    root.to_string_lossy().chars().next().is_some_and(|l| UNCONNECTED.lock().unwrap().contains_key(&l.to_ascii_uppercase()))
}

/// Назва ще не підключеного диска, як у Провіднику: «ресурс (\\сервер) (Z:)».
pub(super) fn remote_name(letter: char, remote: &str) -> String {
    match remote.trim_end_matches('\\').rsplit_once('\\') {
        Some((srv, share)) if srv.len() > 2 && !share.is_empty() => format!("{share} ({srv}) ({letter}:)"),
        _ => format!("{remote} ({letter}:)"),
    }
}

/// Корінь мережевого шляху: «M:\» для мережевого диска, «\\сервер\ресурс\» для UNC; `None` — шлях локальний.
pub(super) fn net_root(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return None };
    let root = PathBuf::from(format!("{}\\", pre.as_os_str().to_string_lossy()));
    match pre.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => Some(root),
        Prefix::Disk(l) if is_net_letter(l as char) => Some(root),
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
pub(super) struct NetDirs {
    known: std::collections::BTreeMap<PathBuf, (bool, Option<std::time::Instant>)>,
    queue: Vec<PathBuf>,
    running: bool,
}

pub(super) static NET_DIRS: std::sync::Mutex<NetDirs> = std::sync::Mutex::new(NetDirs { known: std::collections::BTreeMap::new(), queue: Vec::new(), running: false });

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

pub(super) fn check_net_dirs() {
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
    (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) && b[1] == b':' && is_net_letter(b[0] as char)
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

pub(super) fn drives_with(every: Option<std::time::Duration>) -> Vec<DriveInfo> {
    let mask = unsafe { GetLogicalDrives() };
    // збережені мережеві диски, яких у сеансі немає, теж показати (Провідник показує їх з хрестиком)
    let gone: std::collections::BTreeMap<char, String> =
        (0..26u32).filter(|i| mask & (1 << i) == 0).map(|i| (b'A' + i as u8) as char).filter_map(|l| remembered(l).map(|r| (l, r))).collect();
    *UNCONNECTED.lock().unwrap() = gone.clone();
    let found: Vec<(char, String, u32)> = (0..26u32)
        .map(|i| (i, (b'A' + i as u8) as char))
        .filter(|(i, l)| mask & (1 << i) != 0 || gone.contains_key(l))
        .map(|(_, letter)| {
            let root = format!("{letter}:\\");
            if gone.contains_key(&letter) {
                return (letter, root, 4);
            }
            let dt = unsafe { GetDriveTypeW(wide(&root).as_ptr()) };
            (letter, root, dt)
        })
        .collect();
    // усі диски питати одночасно, чекати — лише на ті, що почали щойно
    let mut wait: Vec<char> = Vec::new();
    for (l, _, dt) in found.iter().filter(|f| !gone.contains_key(&f.0)) {
        let (_, started) = poll_drive(*l, *dt == 4, if *dt == 4 { NET_EVERY } else { every.unwrap_or(std::time::Duration::MAX) });
        if started && *dt != 4 {
            wait.push(*l);
        }
    }
    let known = NET_DRIVES.lock().unwrap();
    let (known, _) = DRIVE_READY.wait_timeout_while(known, DISK_WAIT, |m| wait.iter().any(|l| m.get(l).is_some_and(|d| d.busy))).unwrap();
    let mut v = Vec::new();
    for (letter, root, dt) in found {
        let mut data = known.get(&letter).map(|d| d.data.clone()).unwrap_or_default();
        if let Some(r) = gone.get(&letter) {
            data = DriveData { name: Some(remote_name(letter, r)), ..Default::default() };
        }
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
pub(super) fn seek_penalty(letter: char) -> Option<bool> {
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

/// Скільки файлів копіювати водночас для пари тек (0.46.16): на HDD, флешках і невідомих носіях — по одному
/// (кілька потоків на одній механічній головці лише сповільнюють), між SSD і мережевими теками — 4.
pub fn copy_threads_auto(src: &std::path::Path, dst: &std::path::Path) -> usize {
    // 0 — повільний/невідомий носій, 1 — SSD, 2 — мережа
    let medium = |p: &std::path::Path| -> u8 {
        let s = p.to_string_lossy();
        if s.starts_with(r"\\") {
            return 2;
        }
        let b = s.as_bytes();
        if b.len() < 2 || b[1] != b':' || !b[0].is_ascii_alphabetic() {
            return 0;
        }
        let letter = (b[0] as char).to_ascii_uppercase();
        match unsafe { GetDriveTypeW(wide(&format!("{letter}:\\")).as_ptr()) } {
            4 => 2,                                                // DRIVE_REMOTE
            3 if seek_penalty(letter) == Some(false) && !is_usb(letter) => 1, // DRIVE_FIXED без «штрафу» — SSD
            _ => 0,
        }
    };
    if medium(src) == 0 || medium(dst) == 0 {
        1
    } else {
        4
    }
}

/// Активне вікно цього потоку — власник вікон Windows, які відкриває «Тека».
pub fn active_window() -> isize {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() as isize }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Наживо: збережений диск T: (запис HKCU\Network\T, RemotePath), підключення й відключення вільної літери.
    /// Запуск: TEKA_NET_LIVE=<спільна тека> `cargo test net_drives_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn net_drives_live() {
        let Some(share) = std::env::var("TEKA_NET_LIVE").ok() else { return };
        let t = Path::new("T:\\");
        let has = |root: &Path| crate::ctxmenu::drive_items(0, root, true).iter().any(|m| crate::ctxmenu::label_of(m) == Some("Прибрати мережевий диск"));
        assert!(drives_known().iter().any(|d| d.root == t), "T: немає в списку");
        assert!(is_unconnected(t) && has(t) && !has(Path::new("C:\\")) && !free_letters().contains(&'T'));
        unmap_drive(t, false).unwrap();
        drives_known();
        assert!(!is_unconnected(t) && !has(t), "T: лишився");
        for keep in [true, false] {
            let l = free_letters()[0];
            let root = PathBuf::from(format!("{l}:\\"));
            map_drive(l, &share, keep, false, 0).unwrap();
            assert!(std::fs::read_dir(&root).is_ok() && remembered(l).is_some() == keep);
            assert_eq!(map_drive(l, &share, false, false, 0).unwrap_err().raw_os_error(), Some(85));
            // відкритий на диску файл: без `force` — відмова
            let f = std::fs::read_dir(&root).unwrap().flatten().find_map(|e| e.file_type().is_ok_and(|t| t.is_file()).then(|| std::fs::File::open(e.path()).ok()).flatten());
            if let Some(f) = f {
                let e = unmap_drive(&root, false).unwrap_err();
                assert!(drive_in_use(&e), "{e:?}");
                drop(f);
            }
            unmap_drive(&root, false).unwrap();
            assert!(std::fs::read_dir(&root).is_err() && remembered(l).is_none());
        }
    }
}
