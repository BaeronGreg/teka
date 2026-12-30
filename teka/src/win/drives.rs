//! Drives: the list, type, network drives, “slow” paths and waiting for a drive.

use super::*;

// ---------------------------------------------------------------- drives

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

/// Whether a path is on a local non-removable drive (for “Folder sizes only on local drives”).
pub fn is_fixed_drive(p: &Path) -> bool {
    let Some(root) = p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()) else { return false };
    if !root.ends_with(':') {
        return false; // a UNC path is the network
    }
    let w = wide(&format!("{root}\\"));
    unsafe { GetDriveTypeW(w.as_ptr()) == 3 } // DRIVE_FIXED
}

/// Name, size and file system of a drive. For an unavailable network drive each of these calls waits for the network
/// timeout (≈ 20 s) — do not call them for network drives in the window thread.
#[derive(Clone, Default, PartialEq)]
pub(super) struct DriveData {
    name: Option<String>,
    total: u64,
    free: u64,
    fs: String,
    /// `seek_penalty`: true — a hard disk, false — an SSD.
    seek: Option<bool>,
}

/// Free space (for the user) on the volume of `path` (a folder; a network path is fine too).
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    // “not enough space” without filling a disk: the file holds the number of bytes
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var_os("TEKA_TEST_FREE").filter(|_| crate::testapi::enabled()).and_then(|f| std::fs::read_to_string(f).ok()?.trim().parse().ok()) {
        return Some(n);
    }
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

/// Information about a drive from the last background poll.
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

/// Whether the path is on a drive letter that is not there now (a stick taken out, a drive not ready yet). Reads only the
/// mask of the letters.
pub fn drive_absent(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let mut c = s.chars();
    match (c.next().map(|l| l.to_ascii_uppercase()), c.next()) {
        (Some(l @ 'A'..='Z'), Some(':')) => (unsafe { GetLogicalDrives() }) & (1 << (l as u32 - 'A' as u32)) == 0,
        _ => false,
    }
}

/// Watch whether a drive letter appears or disappears (a USB stick, a network drive connected elsewhere or
/// disconnected in a Windows window): `GetLogicalDrives` only reads the mask and does not wake the drives. Call
/// once.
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

/// Whether the information about drives has changed since the last time (then read `drives` again).
pub fn take_drives_changed() -> bool {
    NET_CHANGED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// A drive: at once — what is already known, while fresh information is collected by a separate thread (no more than
/// one per drive and no more than once per `every`). The second value — whether this call started a poll.
pub(super) fn poll_drive(letter: char, net: bool, every: std::time::Duration) -> (DriveData, bool) {
    let mut m = NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner());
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
                let mut m = NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner());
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

/// How long the window thread may wait for a drive. An ordinary one answers in a fraction of a millisecond, so the
/// list appears in the same frame; a sleeping one spins up for seconds — its answer comes later (0.44.19).
pub const DISK_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// How long the window waits for the list of a folder or archive before it shows the place empty and gets it in the
/// next frames. A small folder is in time (no flicker), a big one does not stop the window (0.46.3).
pub const LIST_WAIT: std::time::Duration = std::time::Duration::from_millis(20);

pub(super) static DRIVE_READY: std::sync::Condvar = std::sync::Condvar::new();

/// Drives with requests nobody waits for any more: how many, since when. While they go on, a frame does not wait for the drive again.
pub(super) static STUCK: std::sync::Mutex<std::collections::BTreeMap<PathBuf, (usize, std::time::Instant)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(super) fn disk_of(p: &Path) -> PathBuf {
    p.components().next().map(|c| PathBuf::from(c.as_os_str())).unwrap_or_default()
}

/// A request to a drive the window waits for at most `DISK_WAIT`. `None` — the drive has not answered yet (or is
/// still busy with the previous request); when it answers, the window is repainted.
pub fn quick<T: Send + 'static>(p: &Path, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    quick_in(p, DISK_WAIT, work)
}

/// How long the window may stand still for an answer without which it cannot go on (does such a file exist there already?). A server
/// that is off says nothing for 20 s and more. Less than the 2 s after which the crash log calls the window hung.
pub const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// `quick` with its own patience.
pub fn quick_in<T: Send + 'static>(p: &Path, wait: std::time::Duration, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let disk = disk_of(p);
    let begun = std::time::Instant::now();
    loop {
        let Some(since) = STUCK.lock().unwrap_or_else(|e| e.into_inner()).get(&disk).map(|x| x.1) else { break };
        // A request of a moment ago (`look` asks anew beside the window) is no silence: an action that came right after it was refused,
        // and from an archive on a hard disk files could be copied only twice. Who has been silent for long is not waited for
        if wait <= DISK_WAIT || since.elapsed() >= wait || begun.elapsed() >= wait {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let wait = wait.saturating_sub(begun.elapsed());
    let (tx, rx) = std::sync::mpsc::channel();
    let stuck = std::sync::Arc::new(std::sync::Mutex::new((false, false))); // (answered, not waited for)
    let (st, d) = (stuck.clone(), disk.clone());
    std::thread::Builder::new()
        .name("disk".into())
        .spawn(move || {
            com_init();
            // (after a panic the drive would count as silent until Teka is started again)
            if let Ok(v) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                let _ = tx.send(v);
            }
            let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
            s.0 = true;
            if s.1 {
                let mut m = STUCK.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(n) = m.get_mut(&d) {
                    n.0 -= 1;
                    if n.0 == 0 {
                        m.remove(&d);
                    }
                }
                drop(m);
                wake();
            }
        })
        .ok()?;
    if let Ok(v) = rx.recv_timeout(wait) {
        return Some(v);
    }
    let mut s = stuck.lock().unwrap_or_else(|e| e.into_inner());
    if s.0 {
        return rx.try_recv().ok();
    }
    s.1 = true;
    STUCK.lock().unwrap_or_else(|e| e.into_inner()).entry(disk).or_insert((0, begun)).0 += 1; // (since the question, not since the end of the waiting)
    None
}

/// Whether a drive may take seconds to answer: the network or not an SSD (a hard disk, a USB stick, a disc drive —
/// they fall asleep).
pub fn is_slow_path(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return false };
    match pre.kind() {
        Prefix::Disk(l) | Prefix::VerbatimDisk(l) => {
            let l = l.to_ascii_uppercase() as char;
            NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner()).get(&l).is_none_or(|d| d.data.seek != Some(false))
        }
        _ => true,
    }
}

/// What stands at a path.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Nothing,
    File,
    Dir,
}

/// (A share may be closed for the user while a folder in it is open: that is an answer too.)
fn root_is_there(r: &Path) -> bool {
    std::fs::metadata(r).map_or_else(|e| e.raw_os_error() == Some(5), |_| true)
}

/// Asks and waits: only beside the window. `None` — it cannot be said: a server or a drive that has gone answers with an error at once
/// too, and that is not “nothing is there” (a name taken for a free one would be written over).
pub fn kind_of(p: &Path) -> Option<Kind> {
    let e = match std::fs::metadata(p) {
        Ok(m) => return Some(if m.is_dir() { Kind::Dir } else { Kind::File }),
        Err(e) => e,
    };
    // an alias of a program from the Store cannot be opened, but it is there
    if std::fs::symlink_metadata(p).is_ok() {
        return Some(Kind::File);
    }
    let on_drive = matches!(p.components().next(), Some(std::path::Component::Prefix(_)));
    match e.raw_os_error() {
        // no such file, no such folder, a file in the place of a folder; names that cannot be
        Some(2 | 3 | 123 | 161 | 267) if !on_drive || p.ancestors().last().is_some_and(root_is_there) => Some(Kind::Nothing),
        // closed for this user, held by a program: it is there
        Some(5 | 32) => Some(Kind::File),
        _ if !on_drive => Some(Kind::Nothing),
        _ => None,
    }
}

/// What stands at a path now, for an action that has to know; `None` — the drive has not answered in time.
pub fn stands(p: &Path) -> Option<Kind> {
    if !is_slow_path(p) {
        return kind_of(p);
    }
    let q = p.to_path_buf();
    quick_in(p, ANSWER_WAIT, move || kind_of(&q)).flatten()
}

/// The first of the names (1, 2, 3…) that is surely free; `None` — the drive does not answer, and none may be written to. The time
/// has a limit: a folder closed for the user may say “it is there, but closed” to every name.
pub fn free_name(name: impl Fn(usize) -> PathBuf) -> Option<PathBuf> {
    let since = std::time::Instant::now();
    for n in 1.. {
        if since.elapsed() > ANSWER_WAIT {
            return None;
        }
        let p = name(n);
        match stands(&p) {
            Some(Kind::Nothing) => return Some(p),
            None => return None,
            _ => {}
        }
    }
    None
}

/// One path of each drive that may take its time: files of a collection or of a search lie on several.
pub fn one_of_each(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    paths.iter().filter(|p| is_slow_path(p) && seen.insert(disk_of(p))).cloned().collect()
}

/// Those that the Recycle Bin will not take. What cannot be asked about belongs to them: a promise less is better than one too much.
pub fn lost_of(paths: &[PathBuf]) -> Vec<PathBuf> {
    let silent: Vec<PathBuf> = one_of_each(paths).iter().filter(|p| stands(p).is_none()).map(|p| disk_of(p)).collect();
    let mut rooms = Default::default();
    let unsure = |p: &Path| is_slow_path(p) && std::fs::symlink_metadata(p).is_err() && !super::gone(p);
    paths.iter().filter(|p| silent.contains(&disk_of(p)) || no_way_back_by(p, &mut rooms).is_some() || unsure(p)).cloned().collect()
}

static WINDOW: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

/// Called once by the thread that draws the windows.
pub fn this_draws() {
    let _ = WINDOW.set(std::thread::current().id());
}

/// `look` in the thread of the windows; others have the time to ask and wait.
pub fn look_or_ask(p: &Path) -> Option<Kind> {
    if WINDOW.get() == Some(&std::thread::current().id()) { look(p) } else { kind_of(p) }
}

/// Something surely stands there. Never to look for a free name (`free_name`): “no” is also said when nobody answers.
pub fn there(p: &Path) -> bool {
    stands(p).is_some_and(|k| k != Kind::Nothing)
}

/// What stands at a path, for questions asked in every frame: a drive that may sleep is asked beside the window and once in 3 s; the
/// last answer is given meanwhile. `None` — nothing is known yet.
pub fn look(p: &Path) -> Option<Kind> {
    if !is_slow_path(p) {
        return kind_of(p);
    }
    type Seen = std::collections::HashMap<PathBuf, (Option<Kind>, std::time::Instant)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let known = {
        let mut m = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let m = m.get_or_insert_with(Default::default);
        if m.len() > 2000 {
            m.clear();
        }
        match m.get_mut(p) {
            Some((k, at)) if at.elapsed().as_secs() < 3 => return *k,
            Some((k, at)) => {
                *at = std::time::Instant::now();
                *k
            }
            None => {
                m.insert(p.to_path_buf(), (None, std::time::Instant::now()));
                None
            }
        }
    };
    let q = p.to_path_buf();
    // (the first answer is waited for a little, later ones are not)
    let wait = if known.is_none() { DISK_WAIT } else { std::time::Duration::ZERO };
    quick_in(p, wait, move || {
        let k = kind_of(&q);
        if let Some(m) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            m.insert(q, (k, std::time::Instant::now()));
        }
        k
    })
    .map_or(known, |k| k)
}

/// Something that is read beside the window: an ordinary drive answers at once, a server may take its time.
pub enum Late<T> {
    Ready(T),
    Reading(std::sync::mpsc::Receiver<T>),
}

impl<T: Send + 'static> Late<T> {
    /// Waits at most `DISK_WAIT`.
    pub fn read(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            com_init();
            let _ = tx.send(work());
            wake();
        });
        match rx.recv_timeout(DISK_WAIT) {
            Ok(v) => Late::Ready(v),
            Err(_) => Late::Reading(rx),
        }
    }

    /// Beside the window only when one of the paths may take its time.
    pub fn of(paths: &[&Path], work: impl FnOnce() -> T + Send + 'static) -> Self {
        if paths.iter().any(|p| is_slow_path(p)) { Late::read(work) } else { Late::Ready(work()) }
    }

    /// `None` — still being read (or the reading has ended with a fault: then it stays so).
    pub fn get(&mut self) -> Option<&mut T> {
        if let Late::Reading(rx) = self {
            *self = Late::Ready(rx.try_recv().ok()?);
        }
        match self {
            Late::Ready(v) => Some(v),
            Late::Reading(_) => None,
        }
    }
}

/// Whether it is a folder, without a long wait. `None` — unknown: the network or the drive has not answered yet.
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

/// Check network drives in the background once every 30 s: the computer may have woken up or fallen asleep.
pub fn poll_net_drives(drives: &[DriveInfo]) {
    for l in drives.iter().filter(|d| d.kind == DriveKind::Network).filter_map(|d| d.root.to_string_lossy().chars().next()) {
        let old = NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner()).get(&l).is_some_and(|d| d.checked.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(30)));
        if old {
            poll_drive(l, true, NET_EVERY);
        }
    }
}

/// Whether a network drive did not answer the last check (the computer is off or asleep).
pub fn net_drive_offline(root: &Path) -> bool {
    let Some(l) = root.to_string_lossy().chars().next() else { return false };
    NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner()).get(&l).is_some_and(|d| d.checked.is_some() && d.data.total == 0)
}

/// Saved network drives that are not in this session (0.47.1): the server did not answer when signing in to Windows,
/// or Teka was started as administrator (such a process has its own connections). Letter → “\\server\share”.
static UNCONNECTED: std::sync::Mutex<std::collections::BTreeMap<char, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Where the saved drive `letter` leads (HKCU\Network; without touching the network).
fn remembered(letter: char) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(&format!("Network\\{letter}")).as_ptr(), wide("RemotePath").as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut c_void, &mut len) };
    let s = from_wide(&buf);
    (r == 0 && !s.is_empty()).then_some(s)
}

/// A folder on a network drive by its address: “Z:\x” → “\\server\share\x”; any other path is given back as it is. For
/// processes with administrator rights: they do not see the letters connected by the user.
pub fn net_address(p: &Path) -> PathBuf {
    use windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW;
    let s = p.to_string_lossy();
    let mut c = s.chars();
    let (Some(l), Some(':')) = (c.next().filter(char::is_ascii_alphabetic), c.next()) else { return p.to_path_buf() };
    let (mut buf, mut len) = ([0u16; 1024], 1024u32);
    let r = unsafe { WNetGetConnectionW(wide(&format!("{l}:")).as_ptr(), buf.as_mut_ptr(), &mut len) };
    let to = if r == 0 { from_wide(&buf) } else { UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).get(&l.to_ascii_uppercase()).cloned().unwrap_or_default() };
    if to.is_empty() { p.to_path_buf() } else { PathBuf::from(format!("{}{}", to.trim_end_matches('\\'), c.as_str())) }
}

/// Whether `letter` is a network drive: connected or only saved.
fn is_net_letter(letter: char) -> bool {
    match unsafe { GetDriveTypeW(wide(&format!("{letter}:\\")).as_ptr()) } {
        4 => true,
        1 => UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&letter.to_ascii_uppercase()),
        _ => false,
    }
}

/// Why a network drive is unavailable — for showing next to the name; `None` — it is all right.
pub fn net_drive_state(root: &Path) -> Option<&'static str> {
    let l = root.to_string_lossy().chars().next()?;
    if UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&l) {
        return Some(crate::i18n::t("не підключено"));
    }
    net_drive_offline(root).then(|| crate::i18n::t("не в мережі"))
}

/// Connect a saved drive if a path leads to it, with the credentials Windows remembers. Waits for the network — only
/// in the background and only when the user opens the folder: repeated attempts with a wrong password could lock
/// their account.
pub fn connect_net_drive(p: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection2W, NETRESOURCEW, RESOURCETYPE_DISK};
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return Ok(()) };
    let Prefix::Disk(l) = pre.kind() else { return Ok(()) };
    let l = l.to_ascii_uppercase() as char;
    if net_root(p).is_some_and(|r| SIGNING_IN.lock().unwrap_or_else(|e| e.into_inner()).contains(&r)) {
        return Ok(()); // the sign-in window is open — do not connect with the old password meanwhile
    }
    let Some(remote) = UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).get(&l).cloned() else { return Ok(()) };
    let (mut local, mut remote) = (wide(&format!("{l}:")), wide(&remote));
    let mut nr: NETRESOURCEW = unsafe { std::mem::zeroed() };
    nr.dwType = RESOURCETYPE_DISK;
    nr.lpLocalName = local.as_mut_ptr();
    nr.lpRemoteName = remote.as_mut_ptr();
    let r = unsafe { WNetAddConnection2W(&nr, null(), null(), 0) };
    // 85 (ERROR_ALREADY_ASSIGNED), 1202 (ERROR_DEVICE_ALREADY_REMEMBERED) — the drive has been connected meanwhile
    if r != 0 && !matches!(r, 85 | 1202) {
        return Err(std::io::Error::from_raw_os_error(r as i32));
    }
    connected(l);
    Ok(())
}

/// The drive `l` has just been connected: read the name and size anew.
fn connected(l: char) {
    UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).remove(&l);
    if let Some(d) = NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&l) {
        d.checked = None;
    }
    net_changed();
}

/// Read the drives and the network folders that could not be opened again.
pub fn net_changed() {
    NET_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
    wake();
}

/// Network roots where the server refused access without a sign-in (`note_net_error`) — for the “Sign in to the
/// server…” button.
static NEED_LOGIN: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Roots for which the sign-in window is open now: the drive is disconnected for this time, so read errors mean
/// nothing.
static SIGNING_IN: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Remember whether credentials are the reason of a failure with a network folder (`None` — the folder was read).
pub fn note_net_error(p: &Path, e: Option<&std::io::Error>) {
    let Some(root) = net_root(p) else { return };
    if SIGNING_IN.lock().unwrap_or_else(|e| e.into_inner()).contains(&root) {
        return;
    }
    let login = match e.and_then(|e| e.raw_os_error()) {
        // a wrong password, an unknown name, an empty password not allowed, a sign-in needed
        Some(86 | 1326 | 1327 | 1244 | 2202) => true,
        // “access denied” to the share itself, not to one of its folders
        Some(5) => p.components().count() <= root.components().count(),
        _ => false,
    };
    let mut m = NEED_LOGIN.lock().unwrap_or_else(|e| e.into_inner());
    if login {
        m.insert(root);
    } else {
        m.remove(&root);
    }
}

pub fn net_login_needed(p: &Path) -> bool {
    net_root(p).is_some_and(|r| NEED_LOGIN.lock().unwrap_or_else(|e| e.into_inner()).contains(&r))
}

/// Sign in to a server through the Windows window (Teka does not see the password; Windows itself offers to remember
/// it). Waits for the user — only in the background. Error 1223 — the user changed their mind.
pub fn net_login(p: &Path, owner: isize) -> std::io::Result<()> {
    let Some(root) = net_root(p) else { return Ok(()) };
    if !SIGNING_IN.lock().unwrap_or_else(|e| e.into_inner()).insert(root.clone()) {
        return Ok(()); // the sign-in window is already open
    }
    let r = sign_in(&root, owner);
    SIGNING_IN.lock().unwrap_or_else(|e| e.into_inner()).remove(&root);
    r
}

fn sign_in(root: &Path, owner: isize) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection3W, WNetCancelConnection2W, WNetGetConnectionW, CONNECT_INTERACTIVE, CONNECT_PROMPT, NETRESOURCEW, RESOURCETYPE_DISK};
    let text = root.to_string_lossy().trim_end_matches('\\').to_string();
    let letter = text.strip_suffix(':').and_then(|s| s.chars().next()).map(|c| c.to_ascii_uppercase());
    let mut local = letter.map(|l| wide(&format!("{l}:")));
    let saved = letter.and_then(|l| UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).get(&l).cloned());
    // the drive is connected, but under a name the server does not allow to read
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
    // with another name the server accepts only a new connection; the entry about the drive in the profile stays. Do
    // not break files open on the drive (the last value is FALSE)
    let name = local.as_ref().map_or(nr.lpRemoteName as *const u16, |l| l.as_ptr());
    if letter.is_none() || was {
        let r = unsafe { WNetCancelConnection2W(name, 0, 0) };
        if was && r != 0 {
            return Err(std::io::Error::from_raw_os_error(r as i32));
        }
    }
    let r = unsafe { WNetAddConnection3W(owner as _, &nr, null(), null(), CONNECT_INTERACTIVE | CONNECT_PROMPT) };
    if r != 0 && was {
        // not signed in — bring back the connection there was
        unsafe { WNetAddConnection3W(null_mut(), &nr, null(), null(), 0) };
        // and read the folder again: the reason of the failure will be found anew
        NEED_LOGIN.lock().unwrap_or_else(|e| e.into_inner()).remove(root);
        net_changed();
    }
    if r != 0 && !matches!(r, 85 | 1202) {
        return Err(std::io::Error::from_raw_os_error(r as i32));
    }
    NEED_LOGIN.lock().unwrap_or_else(|e| e.into_inner()).remove(root);
    if let Some(l) = letter {
        connected(l);
    }
    Ok(())
}

/// Free drive letters, from Z: backwards; A: and B: at the end. Letters of saved drives are taken too.
pub fn free_letters() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    let saved = UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner());
    ('A'..='Z').rev().filter(|l| mask & (1 << (*l as u8 - b'A')) == 0 && !saved.contains_key(l)).collect()
}

/// Map a shared folder as the drive `letter`. `keep` — connect when signing in to Windows too, `other` — ask for a
/// name and password first. Windows asks for the password in its own window; error 1223 — the user changed their
/// mind. Waits — only in the background.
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

/// Disconnect a network drive and forget it. `force` — even with open files. Waits — only in the background.
pub fn unmap_drive(root: &Path, force: bool) -> std::io::Result<()> {
    use windows_sys::Win32::NetworkManagement::WNet::{WNetCancelConnection2W, CONNECT_UPDATE_PROFILE};
    let name = wide(root.to_string_lossy().trim_end_matches('\\'));
    let mut tries = 0;
    let r = loop {
        let r = unsafe { WNetCancelConnection2W(name.as_ptr(), CONNECT_UPDATE_PROFILE, force as i32) };
        // Teka has just left the drive, but watching the folder and reading are still ending
        if r == 0 || tries == 5 || !drive_in_use(&std::io::Error::from_raw_os_error(r as i32)) {
            break r;
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    net_changed();
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32)) }
}

/// The drive was not disconnected because files are open on it (ERROR_OPEN_FILES, ERROR_DEVICE_IN_USE).
pub fn drive_in_use(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(2401 | 2404))
}

/// Whether it is a saved network drive not connected in this session.
pub fn is_unconnected(root: &Path) -> bool {
    root.to_string_lossy().chars().next().is_some_and(|l| UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&l.to_ascii_uppercase()))
}

/// Name of a drive that is not connected yet, as in Explorer: “share (\\server) (Z:)”.
pub(super) fn remote_name(letter: char, remote: &str) -> String {
    match remote.trim_end_matches('\\').rsplit_once('\\') {
        Some((srv, share)) if srv.len() > 2 && !share.is_empty() => format!("{share} ({srv}) ({letter}:)"),
        _ => format!("{remote} ({letter}:)"),
    }
}

/// Root of a network path: “M:\” for a network drive, “\\server\share\” for UNC; `None` — the path is local.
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

/// Whether a path is on a network drive or a server (without touching the network). Do not read such paths in the
/// window thread: the computer may be asleep, and every request will wait for the timeout.
pub fn is_net_path(p: &Path) -> bool {
    net_root(p).is_some()
}

/// Repaint the window (a background thread has finished its work).
pub fn wake() {
    if let Some(c) = NET_WAKER.get() {
        c.request_repaint();
    }
}

/// Checked network folders: whether it exists and when it was checked (`None` — still in the queue).
#[derive(Default)]
pub(super) struct NetDirs {
    known: std::collections::BTreeMap<PathBuf, (bool, Option<std::time::Instant>)>,
    queue: Vec<PathBuf>,
    running: bool,
}

pub(super) static NET_DIRS: std::sync::Mutex<NetDirs> = std::sync::Mutex::new(NetDirs { known: std::collections::BTreeMap::new(), queue: Vec::new(), running: false });

/// Whether a folder exists, without waiting for the network: on an SSD it is checked at once, for a network one the
/// last known state is returned (at first — “no”), and one background thread checks it, once every 30 s. For other
/// drives the last state too, but at first “yes” and once every 5 s (0.44.19).
pub fn dir_available(p: &Path) -> bool {
    if !is_slow_path(p) {
        return p.is_dir();
    }
    if net_root(p).is_none() {
        let known = NET_DIRS.lock().unwrap_or_else(|e| e.into_inner()).known.get(p).copied();
        let Some((ok, at)) = known else {
            let r = is_dir_quick(p);
            let now = std::time::Instant::now();
            // no answer — check once more in the next frames
            if let Some(ok) = r {
                NET_DIRS.lock().unwrap_or_else(|e| e.into_inner()).known.insert(p.to_path_buf(), (ok, Some(now)));
            }
            return r.unwrap_or(true);
        };
        if at.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(5)) {
            let q = p.to_path_buf();
            NET_DIRS.lock().unwrap_or_else(|e| e.into_inner()).known.insert(q.clone(), (ok, None));
            std::thread::spawn(move || {
                let new = q.is_dir();
                NET_DIRS.lock().unwrap_or_else(|e| e.into_inner()).known.insert(q, (new, Some(std::time::Instant::now())));
                if new != ok {
                    wake();
                }
            });
        }
        return ok;
    }
    let mut m = NET_DIRS.lock().unwrap_or_else(|e| e.into_inner());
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
    // an unavailable server answers every request with a timeout — do not ask about its other folders in this queue
    let mut dead: Vec<PathBuf> = Vec::new();
    loop {
        let p = {
            let mut m = NET_DIRS.lock().unwrap_or_else(|e| e.into_inner());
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
        let old = NET_DIRS.lock().unwrap_or_else(|e| e.into_inner()).known.insert(p, (ok, Some(std::time::Instant::now())));
        if old.is_none_or(|(o, _)| o != ok) {
            if let Some(c) = NET_WAKER.get() {
                c.request_repaint();
            }
        }
    }
}

/// Root of a network drive (“M:\”); the drive itself is not queried.
pub fn is_net_root(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) && b[1] == b':' && is_net_letter(b[0] as char)
}

/// All drives ordered by group, then by letter, with fresh information. Does not wait for the network, and for local
/// drives — at most `DISK_WAIT` (`poll_drive`): a sleeping one shows the last known state, and when it wakes up —
/// `take_drives_changed`.
pub fn drives() -> Vec<DriveInfo> {
    drives_with(Some(std::time::Duration::from_millis(300)))
}

/// The same, but from what is already known: drives that have been polled are left alone.
pub fn drives_known() -> Vec<DriveInfo> {
    drives_with(None)
}

pub(super) fn drives_with(every: Option<std::time::Duration>) -> Vec<DriveInfo> {
    #[cfg(debug_assertions)]
    if let Some(d) = demo() {
        let kind = |s: &str| [("Ssd", DriveKind::Ssd), ("Hdd", DriveKind::Hdd), ("Network", DriveKind::Network), ("Removable", DriveKind::Removable)].into_iter().find(|k| k.0 == s).map_or(DriveKind::Other, |k| k.1);
        return d["drives"].as_array().into_iter().flatten().map(|v| DriveInfo { root: v[0].as_str().unwrap_or("").into(), name: v[1].as_str().unwrap_or("").into(), kind: kind(v[2].as_str().unwrap_or("")), total: v[3].as_u64().unwrap_or(0), free: v[4].as_u64().unwrap_or(0), fs: "NTFS".into() }).collect();
    }
    let mask = unsafe { GetLogicalDrives() };
    // show the saved network drives that are not in the session too (Explorer shows them with a cross)
    let gone: std::collections::BTreeMap<char, String> =
        (0..26u32).filter(|i| mask & (1 << i) == 0).map(|i| (b'A' + i as u8) as char).filter_map(|l| remembered(l).map(|r| (l, r))).collect();
    *UNCONNECTED.lock().unwrap_or_else(|e| e.into_inner()) = gone.clone();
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
    // ask all drives at once, wait only for those that have just started
    let mut wait: Vec<char> = Vec::new();
    for (l, _, dt) in found.iter().filter(|f| !gone.contains_key(&f.0)) {
        let (_, started) = poll_drive(*l, *dt == 4, if *dt == 4 { NET_EVERY } else { every.unwrap_or(std::time::Duration::MAX) });
        if started && *dt != 4 {
            wait.push(*l);
        }
    }
    let known = NET_DRIVES.lock().unwrap_or_else(|e| e.into_inner());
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

/// The drive is connected through USB or is a memory card (SD/MMC) — also for “non-removable” USB drives that
/// Windows shows as ordinary ones (StorageDeviceProperty → BusType).
pub fn is_usb(letter: char) -> bool {
    unsafe {
        let p = wide(&format!("\\\\.\\{}:", real_letter(letter)));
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
        // STORAGE_DEVICE_DESCRIPTOR.BusType — offset 28: 7 — USB, 12 — SD, 13 — MMC
        let bus = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);
        matches!(bus, 7 | 12 | 13)
    }
}

/// true — the drive has a seek penalty (HDD), false — an SSD.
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
        let p = wide(&format!("\\\\.\\{}:", real_letter(letter)));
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

/// What a letter stands for: `\??\E:\folder` for one made by `subst`, `\??\UNC\…`, `\Device\…` for a real drive.
fn dos_target(letter: char) -> String {
    let mut b = [0u16; 1024];
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW(wide(&format!("{letter}:")).as_ptr(), b.as_mut_ptr(), b.len() as u32) };
    if n == 0 { String::new() } else { from_wide(&b) }
}

/// The drive behind a letter made by `subst` (Windows answers no questions about such a letter); others stay as they are.
fn real_letter(letter: char) -> char {
    let mut l = letter;
    for _ in 0..4 {
        match dos_target(l).strip_prefix(r"\??\").and_then(|t| drive_letter(Path::new(t))) {
            Some(next) if next != l => l = next,
            _ => break,
        }
    }
    l
}

/// What a file lies on, as far as Windows tells.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Medium {
    Hdd,
    Ssd,
    /// A memory stick or a card.
    Stick,
    Network,
    /// Windows does not say (virtual drives, some RAID).
    Unknown,
}

pub fn medium(p: &Path) -> Medium {
    let s = p.to_string_lossy();
    if s.starts_with(r"\\?\UNC\") || (s.starts_with(r"\\") && !s.starts_with(r"\\?\")) {
        return Medium::Network;
    }
    let Some(l) = drive_letter(p).map(real_letter) else { return Medium::Unknown };
    let kind = unsafe { GetDriveTypeW(wide(&format!("{l}:\\")).as_ptr()) };
    if kind == 4 || dos_target(l).to_uppercase().starts_with(r"\??\UNC\") {
        return Medium::Network;
    }
    match seek_penalty(l) {
        Some(true) => Medium::Hdd,
        Some(false) => Medium::Ssd,
        None if kind == 2 || is_usb(l) => Medium::Stick,
        None => Medium::Unknown,
    }
}

fn drive_letter(p: &Path) -> Option<char> {
    let s = p.to_string_lossy();
    let mut c = s.strip_prefix(r"\\?\").unwrap_or(&s).chars();
    c.next().filter(|l| l.is_ascii_alphabetic() && c.next() == Some(':'))
}

/// Name of the file system of a drive (“NTFS”, “FAT32”, “exFAT”), empty if unknown.
pub fn file_system(root: &Path) -> String {
    let mut b = [0u16; 32];
    let ok = unsafe { GetVolumeInformationW(wide(root).as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), b.as_mut_ptr(), b.len() as u32) };
    if ok == 0 { String::new() } else { from_wide(&b) }
}

/// Whether the free space of this drive can be written over: a drive of this computer, not a network or a disc.
pub fn can_wipe(root: &Path) -> bool {
    root.parent().is_none() && drive_letter(root).is_some() && matches!(unsafe { GetDriveTypeW(wide(root).as_ptr()) }, 2 | 3)
}

/// How many files to copy at once for a pair of folders (0.46.16): on HDDs, USB sticks and unknown media — one by
/// one (several threads on one mechanical head only slow it down), between SSDs and network folders — 4.
pub fn copy_threads_auto(src: &std::path::Path, dst: &std::path::Path) -> usize {
    // 0 — a slow/unknown medium, 1 — an SSD, 2 — the network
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
            3 if seek_penalty(letter) == Some(false) && !is_usb(letter) => 1, // DRIVE_FIXED without a penalty — an SSD
            _ => 0,
        }
    };
    if medium(src) == 0 || medium(dst) == 0 {
        1
    } else {
        4
    }
}

/// The active window of this thread is the owner of the Windows windows that Teka opens.
pub fn active_window() -> isize {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() as isize }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that is off (an address that leads nowhere) holds nothing up, whatever the window asks.
    #[test]
    fn silent_server_holds_nothing_up() {
        use std::time::Instant;
        let ctx = egui::Context::default();
        let p = PathBuf::from("\\\\10.255.255.1\\share\\some.folder\\a.txt");
        let quick = |what: &str, limit: u128, work: &mut dyn FnMut()| {
            let t = Instant::now();
            work();
            assert!(t.elapsed().as_millis() < limit, "{what}: {:?}", t.elapsed());
        };
        quick("look", 400, &mut || assert_ne!(look(&p), Some(Kind::Dir)));
        quick("look again", 20, &mut || (0..100).for_each(|_| assert_ne!(look(&p), Some(Kind::Dir))));
        quick("text", 400, &mut || drop(crate::docview::open(&p)));
        quick("hex", 400, &mut || drop(crate::docview::hex(&p)));
        quick("properties", 400, &mut || drop(crate::propwin::PropWin::new(p.clone(), &ctx)));
        quick("backups", 1500, &mut || drop(crate::backupwin::BackupWin::new("\\\\10.255.255.1\\share\\copies")));
    }

    /// A question right after one that nobody waited for gets its answer; a drive that is silent for long is not waited for again and again.
    #[test]
    fn a_question_after_another() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let (busy, dead) = (Path::new("teka-busy\\x"), Path::new("teka-dead\\x"));
        for _ in 0..5 {
            assert_eq!(quick_in(busy, Duration::ZERO, move || std::thread::sleep(ms(30))), None);
            assert_eq!(quick_in(busy, DISK_WAIT, || 1), None, "a frame does not wait");
            assert_eq!(quick_in(busy, ANSWER_WAIT, || 1), Some(1));
        }
        let end = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let e = end.clone();
        let hang = move || while !e.load(std::sync::atomic::Ordering::Relaxed) { std::thread::sleep(ms(5)) };
        assert_eq!(quick_in(dead, Duration::ZERO, hang), None);
        let t = Instant::now();
        assert_eq!(quick_in(dead, ms(300), || 1), None);
        assert!((250..900).contains(&t.elapsed().as_millis()));
        let t = Instant::now();
        assert_eq!(quick_in(dead, ms(300), || 1), None);
        assert!(t.elapsed().as_millis() < 100, "{:?}", t.elapsed());
        // who has just been waited for in vain is not waited for once more
        let (e, two) = (end.clone(), Path::new("teka-dead2\\x"));
        assert_eq!(quick_in(two, ms(300), move || while !e.load(std::sync::atomic::Ordering::Relaxed) { std::thread::sleep(ms(5)) }), None);
        let t = Instant::now();
        assert_eq!(quick_in(two, ms(300), || 1), None);
        assert!(t.elapsed().as_millis() < 100, "{:?}", t.elapsed());
        end.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(ms(100));
        assert_eq!(quick_in(dead, ms(300), || 1), Some(1));
    }

    /// A drive that is not there is not an empty one, whatever it is asked; a free name is only one that is surely free.
    #[test]
    fn no_answer_is_not_nothing() {
        let l = (b'D'..=b'Z').rev().find(|l| unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() } & (1 << (l - b'A')) == 0).unwrap() as char;
        let p = PathBuf::from(format!("{l}:\\folder"));
        assert_eq!((kind_of(&p), stands(&p)), (None, None));
        assert_eq!(free_name(|n| p.join(n.to_string())), None);
        assert_eq!(crate::app::there_already(&["a.txt".into()], &p), None);
        // the drive that answers comes first: the other one is asked too
        assert_eq!(lost_of(&[std::env::temp_dir(), p.join("a")]), [p.join("a")]);
        let t = std::time::Instant::now();
        assert_eq!(free_name(|_| std::env::temp_dir()), None);
        assert!(t.elapsed().as_secs() < 4);
        let d = std::env::temp_dir().join(format!("teka-free-{}", std::process::id()));
        std::fs::create_dir_all(d.join("1")).unwrap();
        std::fs::write(d.join("2"), "x").unwrap();
        assert_eq!(free_name(|n| d.join(n.to_string())), Some(d.join("3")));
        assert_eq!(kind_of(&d.join("2\\inside")), Some(Kind::Nothing));
        assert_eq!(crate::app::there_already(&["1".into(), "9".into()], &d), Some(vec!["1".into()]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_stands_there() {
        let d = std::env::temp_dir();
        assert_eq!(look(&d), Some(Kind::Dir));
        assert_eq!(look(&std::env::current_exe().unwrap()), Some(Kind::File));
        assert_eq!(look(&d.join("teka-no-such-thing")), Some(Kind::Nothing));
    }

    /// Live: a saved drive T: (the entry HKCU\Network\T, RemotePath), connecting and disconnecting a free letter. To
    /// run: TEKA_NET_LIVE=<shared folder> `cargo test net_drives_live -- --ignored --nocapture`.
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
            // a file open on the drive: without `force` — a refusal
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
