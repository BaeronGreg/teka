//! Erasing for good: files are written over with random data before they are deleted, and the free space of a drive can
//! be filled the same way, so that what was deleted earlier cannot be brought back.
//!
//! What it cannot do is said in the window: an SSD keeps spare cells no program reaches, files compressed by Windows
//! are written to a new place, and copies elsewhere (a cloud, backups) stay.
//!
//! Never touched: what a link leads to, a file that has other names (hard links: they would lose their content too),
//! a file whose content is only in the cloud, folders of Windows and of programs, whole drives.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText, Ui};

use crate::copier::{Kind, Progress};
use crate::jobs::Undo;
use crate::model::{fmt_size, io_err};
use crate::tools::DlgOut;
use crate::win;

const BLOCK: usize = 4 << 20;
const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;
const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const DELETE: u32 = 0x0001_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const ATTR_READONLY: u32 = 1;
/// Compressed, encrypted or sparse: Windows writes the new content to another place on the drive.
const ATTR_MOVED: u32 = 0x800 | 0x4000 | 0x200;
/// The content is in the cloud: offline, recall on open, recall on data access.
pub const ATTR_CLOUD: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
/// Folder with the filling of the free space.
pub const WIPE: &str = "teka-wipe-";

/// Random bytes: a drive that compresses would not write zeros at all.
fn random(b: &mut [u8]) {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
}

fn random_name(len: usize) -> String {
    let mut b = vec![0u8; len];
    random(&mut b);
    b.iter().map(|x| b"abcdefghijklmnopqrstuvwxyz234567"[(*x % 32) as usize] as char).collect()
}

/// Whether these things may be erased at all.
pub fn closed(p: &Path) -> bool {
    p.parent().is_none() || crate::change::is_closed(p)
}

// ---------------------------------------------------------------- what is there

#[derive(Default, Clone)]
pub struct Plan {
    pub files: u64,
    pub bytes: u64,
    /// Files whose old content may stay on the drive (compressed, encrypted, sparse).
    pub moved: u64,
    /// Files that will be left alone: other names or content in the cloud.
    pub kept: u64,
    /// Folders and files that could not be looked at.
    pub unread: u64,
    pub agreed: Arc<Agreed>,
}

/// What the user has agreed to: these files as they were then. The job may wait in the queue for hours, and what a program
/// puts into the folder meanwhile is not meant (until 0.57.1 it was erased, too).
pub type Agreed = HashMap<PathBuf, Facts>;

/// A file as its handle tells: which one it is, not only what it is called.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    id: (u32, u64),
    links: u32,
    attrs: u32,
    len: u64,
    time: u64,
    /// The last change of anything about the file (NTFS): an encrypted container or an editor of tags puts the time back.
    touched: i64,
}

impl Facts {
    fn of(f: &std::fs::File) -> std::io::Result<Facts> {
        use windows_sys::Win32::Storage::FileSystem::{FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx, BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO};
        let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let mut more: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
        // a drive that does not know it gives 0
        unsafe { GetFileInformationByHandleEx(f.as_raw_handle() as _, FileBasicInfo, &mut more as *mut _ as *mut c_void, std::mem::size_of::<FILE_BASIC_INFO>() as u32) };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let two = |h: u32, l: u32| (h as u64) << 32 | l as u64;
        Ok(Facts {
            id: (i.dwVolumeSerialNumber, two(i.nFileIndexHigh, i.nFileIndexLow)),
            links: i.nNumberOfLinks,
            attrs: i.dwFileAttributes,
            len: two(i.nFileSizeHigh, i.nFileSizeLow),
            time: two(i.ftLastWriteTime.dwHighDateTime, i.ftLastWriteTime.dwLowDateTime),
            touched: more.ChangeTime,
        })
    }

    /// What stands under this name; of a link the link itself.
    fn at(p: &Path) -> std::io::Result<Facts> {
        // FILE_READ_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
        Facts::of(&std::fs::OpenOptions::new().access_mode(0x80).share_mode(7).custom_flags(0x0220_0000).open(p)?)
    }

    fn same(&self, o: &Facts) -> bool {
        self.like(o) && self.touched == o.touched
    }

    /// Without the last change: Teka itself has taken the mark “read only” away.
    fn like(&self, o: &Facts) -> bool {
        (self.id, self.len, self.time) == (o.id, o.len, o.time)
    }
}

/// Why a file is left alone.
fn refuse(f: &Facts) -> Option<&'static str> {
    if f.attrs & ATTR_CLOUD != 0 {
        return Some(crate::i18n::t("вміст файлу лише в хмарі, стирати на диску нічого"));
    }
    (f.links > 1).then(|| crate::i18n::t("файл має інші назви (жорсткі посилання), і вони теж утратили б вміст"))
}

/// Files and folders under `p`, folders after what is in them; links are not entered. What cannot be read is named in `bad`.
fn walk(p: &Path, stop: &dyn Fn() -> bool, out: &mut Vec<(PathBuf, std::fs::Metadata)>, bad: &mut Vec<String>) {
    let mut say = |e: std::io::Error| bad.push(crate::tr!("«{}»: {}", p.display(), io_err(&e)));
    let m = match std::fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) => return say(e),
    };
    if m.is_dir() && !m.is_symlink() {
        let mut inside = Vec::new();
        match std::fs::read_dir(p) {
            Ok(d) => d.for_each(|e| match e {
                Ok(e) => inside.push(e.path()),
                Err(e) => say(e),
            }),
            Err(e) => say(e),
        }
        for q in inside {
            if stop() {
                return;
            }
            walk(&q, stop, out, bad);
        }
    }
    out.push((p.to_path_buf(), m));
}

fn look(paths: &[PathBuf], stop: &dyn Fn() -> bool) -> Plan {
    let (mut plan, mut all, mut bad) = (Plan::default(), Vec::new(), Vec::new());
    for p in paths {
        walk(p, stop, &mut all, &mut bad);
    }
    plan.unread = bad.len() as u64;
    let mut agreed = Agreed::new();
    for (p, _) in all.iter().filter(|(_, m)| m.is_file()) {
        if stop() {
            break;
        }
        let Ok(f) = Facts::at(p) else {
            plan.unread += 1;
            continue;
        };
        agreed.insert(p.clone(), f);
        if refuse(&f).is_some() {
            plan.kept += 1;
            continue;
        }
        plan.files += 1;
        plan.bytes += f.len;
        plan.moved += u64::from(f.attrs & ATTR_MOVED != 0);
    }
    plan.agreed = Arc::new(agreed);
    plan
}

// ---------------------------------------------------------------- files

/// Erase files and folders. There is no undo, and the log gets no names. `deep` — also the old places of files compressed by
/// Windows (needs administrator rights).
pub fn run(paths: &[PathBuf], agreed: &Agreed, passes: u8, deep: bool) -> Result<Option<Undo>, String> {
    let from = paths.first().and_then(|p| p.parent()).map(|d| d.display().to_string()).unwrap_or_default();
    let p = Progress::begin(Kind::Erase, from, String::new());
    let r = run_with(&p, paths, agreed, passes, deep);
    p.end();
    r
}

fn run_with(p: &Arc<Progress>, paths: &[PathBuf], agreed: &Agreed, passes: u8, deep: bool) -> Result<Option<Undo>, String> {
    let passes = passes.max(1);
    let mut errors: Vec<String> = Vec::new();
    let mut all = Vec::new();
    let stopped = || p.cancel.load(Ordering::Relaxed);
    for path in paths {
        if closed(path) {
            errors.push(crate::tr!("«{}»: {}", path.display(), crate::i18n::t("це місце належить Windows або програмам")));
            continue;
        }
        walk(path, &stopped, &mut all, &mut errors);
    }
    let (n, bytes) = all.iter().filter(|(_, m)| m.is_file()).fold((0, 0), |(n, b), (_, m)| (n + 1, b + m.len()));
    p.files_total.store(n, Ordering::Relaxed);
    p.total.store(bytes * passes as u64, Ordering::Relaxed);
    // where the contents of compressed files lie before they are written over: (volume, clusters)
    let mut old: Vec<(String, Vec<(i64, i64)>)> = Vec::new();
    let mut unknown = false;
    let mut cluster = (PathBuf::new(), CLUSTER);
    for (path, m) in &all {
        p.wait_if_paused();
        if stopped() {
            errors.insert(0, crate::i18n::t("Зупинено: решту файлів не чіпали").into());
            break;
        }
        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let r = if m.is_symlink() {
            // the link only: a link to a folder is removed as a folder
            if m.file_attributes() & 0x10 != 0 { std::fs::remove_dir(path) } else { std::fs::remove_file(path) }.map_err(|e| io_err(&e))
        } else if m.is_dir() {
            remove_folder(path)
        } else {
            let r = match (Facts::at(path), agreed.get(path)) {
                (Err(e), _) => Err(io_err(&e)),
                (_, None) => Err(crate::i18n::t("файл з'явився після вашої згоди, тож його не чіпали").to_string()),
                (Ok(f), Some(a)) if !f.same(a) => Err(crate::i18n::t("файл змінився після вашої згоди, тож його не чіпали").to_string()),
                (Ok(f), _) => match refuse(&f) {
                    Some(why) => Err(why.to_string()),
                    None => {
                        let moved = deep && f.attrs & ATTR_MOVED != 0;
                        let was = if moved { all_places(path) } else { None };
                        if path.parent() != Some(cluster.0.as_path()) {
                            let d = path.parent().unwrap_or(path);
                            cluster = (d.to_path_buf(), cluster_at(d));
                        }
                        erase_file(p, path, &f, passes, cluster.1).map(|_| match was {
                            Some((v, mut c)) => match old.iter_mut().find(|o| o.0 == v) {
                                Some(o) => o.1.append(&mut c),
                                None => old.push((v, c)),
                            },
                            None => unknown |= moved,
                        })
                    }
                },
            };
            p.files_done.fetch_add(1, Ordering::Relaxed);
            r
        };
        if let Err(e) = r {
            errors.push(crate::tr!("«{}»: {}", path.display(), e));
        }
    }
    let stayed = |e: String| crate::tr!("Файли стерто, але старий вміст стиснених міг лишитися на диску ({}). Зітріть ще й вільне місце.", e);
    if unknown {
        errors.push(stayed(crate::i18n::t("не вдалося дізнатися, де він лежав").into()));
    }
    for (volume, clusters) in old {
        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = crate::i18n::t("старі місця стиснених файлів").into();
        if let Err(e) = cover(&volume, &clusters) {
            errors.push(stayed(e));
        }
    }
    let mut dirs: Vec<&Path> = paths.iter().filter(|q| !q.exists()).filter_map(|q| q.parent()).collect();
    dirs.dedup();
    if !stopped() {
        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = crate::i18n::t("назви в журналі диска").into();
        let mut drives: Vec<PathBuf> = Vec::new();
        for d in dirs {
            fresh_list(d);
            let root = d.ancestors().last().unwrap_or(d).to_path_buf();
            // one log for the whole drive
            if !drives.contains(&root) {
                forget_names(p, d);
                drives.push(root);
            }
        }
    }
    if errors.is_empty() {
        return Ok(None);
    }
    let n = errors.len();
    let first = errors.into_iter().take(3).collect::<Vec<_>>().join("; ");
    Err(if n > 3 { crate::tr!("{} … і ще {} помилок", first, n - 3) } else { first })
}

/// NTFS writes every change of a name into its log, round and round: the names of the erased files go when newer ones have
/// taken their place. One file is renamed many times (nothing else is written, and an antivirus does not look at it), in a
/// hidden folder beside the erased things: in the folder itself it would flicker before the eyes.
fn forget_names(p: &Progress, dir: &Path) {
    // FAT has no log
    if file_system_at(dir) != "NTFS" {
        return;
    }
    let sub = dir.join(format!("{WIPE}{}", std::process::id()));
    let _ = std::fs::write(marker(), sub.display().to_string());
    if std::fs::create_dir(&sub).is_ok() {
        let _ = win::set_attrs(&sub, 2);
        rename_often(p, &sub);
        let _ = std::fs::remove_dir_all(&sub);
    }
    if !sub.exists() {
        let _ = std::fs::remove_file(marker());
    }
}

/// The list of a folder keeps remains of names that have gone: new ones take their place.
fn fresh_list(dir: &Path) {
    let some: Vec<PathBuf> = (0..96).map(|_| dir.join(random_name(24))).collect();
    for q in &some {
        let _ = std::fs::write(q, "");
    }
    for q in &some {
        let _ = std::fs::remove_file(q);
    }
}

fn rename_often(p: &Progress, dir: &Path) {
    let mut now = dir.join(random_name(200));
    if std::fs::write(&now, "").is_err() {
        return;
    }
    let t0 = std::time::Instant::now();
    for _ in 0..RENAMES {
        if p.cancel.load(Ordering::Relaxed) || t0.elapsed().as_secs() > 20 {
            break;
        }
        let next = dir.join(random_name(200));
        if std::fs::rename(&now, &next).is_ok() {
            now = next;
        }
    }
    let _ = std::fs::remove_file(&now);
}

/// How many renames push everything out of the log of NTFS (64 MB on an ordinary drive).
const RENAMES: u32 = 70_000;

fn file_system_at(p: &Path) -> String {
    volume_at(p).0
}

const FILE_NAMED_STREAMS: u32 = 0x0004_0000;

/// The file system a folder is on, and what it can (`FILE_NAMED_STREAMS`…).
fn volume_at(p: &Path) -> (String, u32) {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    // a folder is opened only with this flag (FILE_FLAG_BACKUP_SEMANTICS)
    let Ok(f) = std::fs::OpenOptions::new().access_mode(0).custom_flags(0x0200_0000).open(p) else { return Default::default() };
    let (mut b, mut can) = ([0u16; 32], 0u32);
    let null = std::ptr::null_mut();
    let ok = unsafe { GetVolumeInformationByHandleW(f.as_raw_handle() as _, std::ptr::null_mut(), 0, null, null, &mut can, b.as_mut_ptr(), b.len() as u32) };
    if ok == 0 { Default::default() } else { (String::from_utf16_lossy(&b).trim_end_matches('\0').to_string(), can) }
}

// ---------------------------------------------------------------- the old places of compressed files

fn control(h: isize, code: u32, input: &[u8], out: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0u32;
    let ok = unsafe { windows_sys::Win32::System::IO::DeviceIoControl(h as _, code, input.as_ptr() as *const c_void, input.len() as u32, out.as_mut_ptr() as *mut c_void, out.len() as u32, &mut n, std::ptr::null_mut()) };
    if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(n as usize) }
}

/// The volume a file lies on (`\\?\Volume{…}`) and its clusters there: (the first one, how many).
fn places(p: &Path) -> Option<(String, Vec<(i64, i64)>)> {
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    const FSCTL_GET_RETRIEVAL_POINTERS: u32 = 0x0009_0073;
    let f = std::fs::File::open(p).ok()?;
    let h = f.as_raw_handle() as isize;
    // an administrator may be another user and not see the letter of the drive
    let mut b = vec![0u16; 1024];
    let n = unsafe { GetFinalPathNameByHandleW(h as _, b.as_mut_ptr(), b.len() as u32, 1) } as usize;
    let name = String::from_utf16_lossy(b.get(..n)?);
    let volume = name[..name.find('}')? + 1].to_string();
    let (mut out, mut from) = (Vec::new(), 0i64);
    loop {
        let mut b = vec![0u8; 64 << 10];
        let more = match control(h, FSCTL_GET_RETRIEVAL_POINTERS, &from.to_le_bytes(), &mut b) {
            Ok(_) => false,
            Err(e) if e.raw_os_error() == Some(234) => true,
            // nothing outside of the table of the drive (ERROR_HANDLE_EOF)
            Err(e) if e.raw_os_error() == Some(38) => break,
            Err(_) => return None,
        };
        let i64_at = |at: usize| i64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        let count = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
        let mut vcn = i64_at(8);
        for i in 0..count.min((b.len() - 16) / 16) {
            let (next, lcn) = (i64_at(16 + i * 16), i64_at(24 + i * 16));
            // -1: a hole
            if lcn >= 0 {
                out.push((lcn, next - vcn));
            }
            vcn = next;
        }
        if !more || vcn <= from {
            break;
        }
        from = vcn;
    }
    Some((volume, out))
}

/// Write over these clusters, now free: here, if Teka has the rights, or in an elevated Teka.
fn cover(volume: &str, clusters: &[(i64, i64)]) -> Result<(), String> {
    if clusters.is_empty() {
        return Ok(());
    }
    let part = || crate::i18n::t("частину місць перезаписати не вдалося").to_string();
    if crate::system::is_admin() {
        return match cover_now(volume, clusters) {
            Ok(true) => Ok(()),
            Ok(false) => Err(part()),
            Err(e) => Err(io_err(&e)),
        };
    }
    let list = std::env::temp_dir().join(format!("teka-clusters-{}.txt", std::process::id()));
    let text: String = clusters.iter().map(|(l, n)| format!("{l} {n}\n")).collect();
    std::fs::write(&list, text).map_err(|e| io_err(&e))?;
    let exe = std::env::current_exe().map_err(|e| io_err(&e))?;
    let r = crate::system::run_elevated_for(&exe.to_string_lossy(), &format!("--cover-clusters {volume} \"{}\"", list.display()), 30 * 60_000);
    let _ = std::fs::remove_file(&list);
    match r? {
        0 => Ok(()),
        2 => Err(part()),
        // STILL_ACTIVE
        259 => Err(crate::i18n::t("перезапис ще триває").into()),
        c => Err(crate::tr!("код {}", c)),
    }
}

/// The elevated part: `--cover-clusters <volume> <file with the list>`.
pub fn cover_from(volume: &str, list: &Path) -> std::io::Result<bool> {
    let text = std::fs::read_to_string(list)?;
    let clusters: Vec<(i64, i64)> = text.lines().filter_map(|l| l.split_once(' ').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).filter(|(l, n)| *l >= 0 && *n > 0).collect();
    cover_now(volume, &clusters)
}

/// A file with random data is moved from one place to the next by Windows itself, as when a drive is defragmented: Windows
/// checks that the clusters are free, so nobody's data can be touched. Never write to the volume past it. `false` — some of
/// the places are free and still have their old content.
fn cover_now(volume: &str, clusters: &[(i64, i64)]) -> std::io::Result<bool> {
    const FSCTL_MOVE_FILE: u32 = 0x0009_0074;
    const FSCTL_SET_COMPRESSION: u32 = 0x0009_C040;
    const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x0009_0064;
    const STEP: i64 = 256;
    let bad = || std::io::Error::from_raw_os_error(87);
    if !(volume.starts_with(r"\\?\Volume{") && volume.ends_with('}') && volume.chars().filter(|c| *c == '\\').count() == 3) {
        return Err(bad());
    }
    let vol = std::fs::OpenOptions::new().read(true).share_mode(7).open(volume)?;
    let v = vol.as_raw_handle() as isize;
    let mut info = [0u8; 128];
    control(v, FSCTL_GET_NTFS_VOLUME_DATA, &[], &mut info)?;
    let cluster = u32::from_le_bytes(info[44..48].try_into().unwrap()) as usize;
    let path = PathBuf::from(format!(r"{volume}\{WIPE}{}", std::process::id()));
    let mut f = std::fs::OpenOptions::new().access_mode(0x8000_0000 | GENERIC_WRITE | DELETE).create_new(true).write(true).share_mode(7).custom_flags(FILE_FLAG_WRITE_THROUGH | FILE_FLAG_DELETE_ON_CLOSE).open(&path)?;
    let h = f.as_raw_handle() as isize;
    // a drive that compresses everything would put it to another place, too
    let _ = control(h, FSCTL_SET_COMPRESSION, &0u16.to_le_bytes(), &mut []);
    let mut b = vec![0u8; STEP as usize * cluster];
    random(&mut b);
    f.write_all(&b)?;
    f.sync_all()?;
    let put = |lcn: i64, n: i64| {
        // MOVE_FILE_DATA: the file, its first cluster, the place, how many
        let mut d = [0u8; 32];
        d[..8].copy_from_slice(&(h as i64).to_le_bytes());
        d[16..24].copy_from_slice(&lcn.to_le_bytes());
        d[24..28].copy_from_slice(&(n as u32).to_le_bytes());
        control(v, FSCTL_MOVE_FILE, &d, &mut []).is_ok()
    };
    let mut left: Vec<(i64, i64)> = clusters.to_vec();
    // what has just been freed is given out again only after a while
    for _ in 0..12 {
        let mut busy = Vec::new();
        for (lcn, count) in left {
            let (mut at, end) = (lcn, lcn + count);
            let mut n = STEP;
            while at < end {
                n = n.min(end - at);
                if put(at, n) {
                    at += n;
                    n = STEP;
                } else if n > 1 {
                    n /= 2;
                } else {
                    busy.push((at, 1));
                    at += 1;
                }
            }
        }
        left = busy;
        if left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(700));
    }
    f.sync_all()?;
    // those that are taken belong to other files by now and were written by them; a free one has kept what was in it
    Ok(left.iter().all(|(lcn, _)| is_taken(v, *lcn)))
}

/// Whether a cluster belongs to a file, by the bitmap of the drive. No answer: `false`.
fn is_taken(volume: isize, lcn: i64) -> bool {
    const FSCTL_GET_VOLUME_BITMAP: u32 = 0x0009_006F;
    let mut b = [0u8; 32];
    match control(volume, FSCTL_GET_VOLUME_BITMAP, &lcn.to_le_bytes(), &mut b) {
        Ok(_) => {}
        // more follows, as nearly always
        Err(e) if e.raw_os_error() == Some(234) => {}
        Err(_) => return false,
    }
    // it begins at a cluster of its own choice, not later than the one asked for
    let at = lcn - i64::from_le_bytes(b[..8].try_into().unwrap());
    (0..128).contains(&at) && b[16 + at as usize / 8] >> (at % 8) & 1 == 1
}

/// An empty folder; one that keeps a file which could not be erased stays as it is.
fn remove_folder(p: &Path) -> Result<(), String> {
    if std::fs::read_dir(p).map_err(|e| io_err(&e))?.next().is_some() {
        return Err(io_err(&std::io::Error::from_raw_os_error(145)));
    }
    let q = hide_name(p);
    std::fs::remove_dir(&q).map_err(|e| under_its_name(&q, p, e))
}

/// The name goes from the table of the drive: a random one of the same length stays there. The old one is still in the
/// journals of NTFS: `forget_names`.
fn hide_name(p: &Path) -> PathBuf {
    let len = p.file_name().map_or(8, |n| n.encode_wide().count()).clamp(8, 200);
    for _ in 0..3 {
        let q = p.with_file_name(random_name(len));
        if win::rename_new(p, &q).is_ok() {
            return q;
        }
    }
    p.to_path_buf()
}

/// It could not be deleted: back to the name the user knows it by, the error tells about that one.
fn under_its_name(q: &Path, p: &Path, e: std::io::Error) -> String {
    if q != p {
        let _ = win::rename_new(q, p);
    }
    io_err(&e)
}

/// Named streams of a file besides its content (`:name`).
fn streams(p: &Path) -> std::io::Result<Vec<String>> {
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, WIN32_FIND_STREAM_DATA};
    let mut out = Vec::new();
    unsafe {
        let mut d: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(win::long(p).as_ptr(), 0, &mut d as *mut _ as *mut c_void, 0);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            let e = std::io::Error::last_os_error();
            // none at all, or a drive that knows no streams (FAT, some servers)
            let none = e.raw_os_error() == Some(38) || p.parent().is_none_or(|d| volume_at(d).1 & FILE_NAMED_STREAMS == 0);
            return if none { Ok(out) } else { Err(e) };
        }
        loop {
            // “:name:$DATA”; the content itself is “::$DATA”
            let s = String::from_utf16_lossy(&d.cStreamName).split('\0').next().unwrap_or_default().to_string();
            if let Some(n) = s.strip_suffix(":$DATA").filter(|n| n.len() > 1) {
                out.push(n.to_string());
            }
            if FindNextStreamW(h, &mut d as *mut _ as *mut c_void) == 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(38) {
                    FindClose(h);
                    return Err(e);
                }
                break;
            }
        }
        FindClose(h);
    }
    Ok(out)
}

/// The places of a file and of its streams.
fn all_places(p: &Path) -> Option<(String, Vec<(i64, i64)>)> {
    let (volume, mut out) = places(p)?;
    for s in streams(p).ok()? {
        let mut name = p.as_os_str().to_os_string();
        name.push(&s);
        out.append(&mut places(Path::new(&name))?.1);
    }
    Some((volume, out))
}

/// Random data needs more room than the compressed content: how much more than there is on the drive.
fn lacks_room(p: &Path, f: &Facts) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW;
    // compressed; a file with holes is written only where it has something
    if f.attrs & 0x800 == 0 {
        return None;
    }
    let mut high = 0u32;
    let low = unsafe { GetCompressedFileSizeW(win::long(p).as_ptr(), &mut high) };
    let need = f.len.saturating_sub((high as u64) << 32 | low as u64) + (16 << 20);
    (win::free_bytes(p.parent()?)? < need).then_some(need)
}

fn erase_file(pr: &Progress, p: &Path, was: &Facts, passes: u8, cluster: u64) -> Result<(), String> {
    let io = |e: std::io::Error| io_err(&e);
    if let Some(n) = lacks_room(p, was) {
        return Err(crate::tr!("щоб перезаписати стиснений файл, потрібно ще {} вільного місця; файл не чіпали", fmt_size(n)));
    }
    let more = streams(p).map_err(io)?;
    let attrs = was.attrs;
    if attrs & ATTR_READONLY != 0 {
        win::set_attrs(p, attrs & !ATTR_READONLY)?;
    }
    // nobody else may have it open: then nothing has been touched yet
    // reading: Windows tells about the holes of a file only then
    let open = |q: &Path| std::fs::OpenOptions::new().read(true).write(true).share_mode(0).custom_flags(FILE_FLAG_WRITE_THROUGH).open(q);
    // … and it is the very file that was looked at: a link put in its place meanwhile leads to another one
    let ours = |f: &std::fs::File| Facts::of(f).is_ok_and(|n| n.links <= 1 && if attrs & ATTR_READONLY != 0 { n.like(was) } else { n.same(was) });
    let mut main = match open(p).map_err(io).and_then(|f| if ours(&f) { Ok(f) } else { Err(crate::i18n::t("файл змінився після вашої згоди, тож його не чіпали").into()) }) {
        Ok(f) => f,
        Err(why) => {
            if attrs & ATTR_READONLY != 0 {
                let _ = win::set_attrs(p, attrs);
            }
            return Err(why);
        }
    };
    let mut work = || -> std::io::Result<bool> {
        let mut whole = overwrite(Some(pr), &mut main, passes, cluster)?;
        for s in &more {
            let mut name = p.as_os_str().to_os_string();
            name.push(s);
            whole &= overwrite(None, &mut open(Path::new(&name))?, passes, cluster)?;
        }
        Ok(whole)
    };
    let whole = match work() {
        Ok(w) => w,
        Err(e) => {
            drop(main);
            if attrs & ATTR_READONLY != 0 {
                let _ = win::set_attrs(p, attrs);
            }
            return Err(io(e));
        }
    };
    drop(main);
    // the time of the file says something about it, too
    let _ = win::set_times(p, Some(std::time::SystemTime::UNIX_EPOCH), Some(std::time::SystemTime::UNIX_EPOCH));
    let q = hide_name(p);
    std::fs::remove_file(&q).map_err(|e| under_its_name(&q, p, e))?;
    if whole { Ok(()) } else { Err(crate::i18n::t("файл стерто, але за його кінцем могли лишитися старіші дані; зітріть ще й вільне місце").into()) }
}

/// The parts of a file that take room on the drive: (from, how long). The holes of a sparse file are nothing to erase, and
/// filled in, a disk image of 2 TB with 10 GB in it filled the whole drive (until 0.57.1).
fn written(f: &std::fs::File, len: u64) -> std::io::Result<Vec<(u64, u64)>> {
    const FSCTL_QUERY_ALLOCATED_RANGES: u32 = 0x0009_40CF;
    if len == 0 {
        return Ok(Vec::new());
    }
    if Facts::of(f)?.attrs & 0x200 == 0 {
        return Ok(vec![(0, len)]);
    }
    let (mut out, mut from) = (Vec::new(), 0u64);
    let mut b = vec![0u8; 64 << 10];
    while from < len {
        let mut ask = [0u8; 16];
        ask[..8].copy_from_slice(&from.to_le_bytes());
        ask[8..].copy_from_slice(&(len - from).to_le_bytes());
        let mut n = 0u32;
        let ok = unsafe { windows_sys::Win32::System::IO::DeviceIoControl(f.as_raw_handle() as _, FSCTL_QUERY_ALLOCATED_RANGES, ask.as_ptr() as *const c_void, 16, b.as_mut_ptr() as *mut c_void, b.len() as u32, &mut n, std::ptr::null_mut()) } != 0;
        let e = std::io::Error::last_os_error();
        // ERROR_MORE_DATA: the rest in the next round
        if !ok && e.raw_os_error() != Some(234) {
            return Err(e);
        }
        for r in b[..n as usize].chunks_exact(16) {
            let (at, size) = (u64::from_le_bytes(r[..8].try_into().unwrap()), u64::from_le_bytes(r[8..].try_into().unwrap()));
            out.push((at, size.min(len.saturating_sub(at))));
            from = at + size;
        }
        if ok || n < 16 {
            break;
        }
    }
    Ok(out)
}

/// Random data over the content, then over the rest of its last cluster, and cut the file to nothing. A file that has
/// been begun is finished also after “Cancel”: half of it is gone anyway. `false` — the rest of the last cluster has stayed.
fn overwrite(pr: Option<&Progress>, f: &mut std::fs::File, passes: u8, cluster: u64) -> std::io::Result<bool> {
    let len = f.metadata()?.len();
    let parts = written(f, len)?;
    let holes = len - parts.iter().map(|r| r.1).sum::<u64>().min(len);
    let mut buf = vec![0u8; BLOCK.min(len.max(4096) as usize)];
    for _ in 0..passes {
        for (at, size) in &parts {
            f.seek(SeekFrom::Start(*at))?;
            let mut left = *size;
            while left > 0 {
                if let Some(p) = pr {
                    p.wait_if_paused();
                }
                let n = left.min(buf.len() as u64) as usize;
                random(&mut buf[..n]);
                f.write_all(&buf[..n])?;
                left -= n as u64;
                if let Some(p) = pr {
                    p.done.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
        }
        if let Some(p) = pr {
            p.done.fetch_add(holes, Ordering::Relaxed);
        }
        // each pass has to reach the drive, or only the last one would
        f.sync_all()?;
    }
    // what an earlier, longer content has left behind the end. After the passes: a tiny file lives inside the table of
    // the drive, and growing it at once would move it out of there with the old bytes left in place
    let mut rest = (len.next_multiple_of(cluster) - len) as usize;
    // the biggest file of FAT32 is a byte short of 4 GB
    if rest > 0 && len + rest as u64 == 1 << 32 {
        rest -= 1;
    }
    let mut whole = true;
    if len > 0 && rest > 0 {
        let mut tail = vec![0u8; rest];
        random(&mut tail);
        match f.seek(SeekFrom::Start(len)).and_then(|_| f.write_all(&tail)).and_then(|_| f.sync_all()) {
            // a full drive has no cluster for a tiny file out of the table: there is no rest of a cluster then
            Err(e) => whole = e.raw_os_error() == Some(112) && len < 4096,
            Ok(_) => {}
        }
    }
    f.set_len(0)?;
    f.sync_all()?;
    Ok(whole)
}

/// The usual size of a cluster.
const CLUSTER: u64 = 4096;

/// The size of a cluster of the drive a folder is on: 32 to 128 KB on a memory stick.
fn cluster_at(p: &Path) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceW, GetVolumePathNameW};
    let mut root = [0u16; 1024];
    let (mut a, mut b, mut c, mut d) = (0u32, 0u32, 0u32, 0u32);
    let ok = unsafe { GetVolumePathNameW(win::long(p).as_ptr(), root.as_mut_ptr(), 1024) != 0 && GetDiskFreeSpaceW(root.as_ptr(), &mut a, &mut b, &mut c, &mut d) != 0 };
    let n = a as u64 * b as u64;
    if ok && n.is_power_of_two() && (512..=2 << 20).contains(&n) { n } else { CLUSTER }
}

// ---------------------------------------------------------------- free space

/// Fill the free space of the drive with random data and give it back.
pub fn wipe_free(root: &Path) -> Result<Option<Undo>, String> {
    let p = Progress::begin(Kind::Wipe, root.display().to_string(), String::new());
    let dir = root.join(format!("{WIPE}{}", std::process::id()));
    let r = fill(&p, root, &dir);
    // whatever has happened: the space has to come back
    let _ = std::fs::remove_dir_all(&dir);
    if !dir.exists() {
        let _ = std::fs::remove_file(marker());
    }
    p.end();
    r.map(|_| None)
}

/// Where the folder of an unfinished filling is written down (the computer was switched off meanwhile). Not in TEMP: when that is
/// cleaned, nobody finds hundreds of gigabytes again (until 0.57.1).
fn marker() -> PathBuf {
    crate::config::data_dir().join("teka-wipe.txt")
}

/// At the start: remove what an interrupted filling has left.
pub fn clean() {
    // until 0.57 it was written down in TEMP
    for note in [marker(), std::env::temp_dir().join("teka-wipe.txt")] {
        let Some(d) = std::fs::read_to_string(&note).ok().map(|s| PathBuf::from(s.trim())) else { continue };
        let ours = d.is_absolute() && d.file_name().is_some_and(|n| n.to_string_lossy().strip_prefix(WIPE).is_some_and(|id| id.parse::<u32>().is_ok_and(|id| !crate::archive::is_running(id))));
        if ours && std::fs::remove_dir_all(&d).is_ok() || ours && !d.exists() {
            let _ = std::fs::remove_file(&note);
        }
    }
}

/// How much may be written in a test: a real drive must not be filled. Also in tests of a release build, which have no debug
/// assertions: there the variable was not read, and the test filled the whole drive (0.56, 628 GB). Without the variable a
/// test writes next to nothing.
fn limit() -> u64 {
    #[cfg(any(test, debug_assertions))]
    if let Some(n) = std::env::var("TEKA_TEST_WIPE").ok().and_then(|s| s.parse().ok()) {
        return n;
    }
    if cfg!(test) { 1 << 20 } else { u64::MAX }
}

/// Memory that starts at a multiple of 4096: writing past the cache of Windows needs it.
struct Aligned(Vec<u8>, usize);

impl Aligned {
    fn new(len: usize) -> Self {
        let v = vec![0u8; len + 4096];
        let at = v.as_ptr().align_offset(4096);
        Aligned(v, at)
    }

    fn get(&mut self, len: usize) -> &mut [u8] {
        &mut self.0[self.1..self.1 + len]
    }
}

fn fill(p: &Progress, root: &Path, dir: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| io_err(&e);
    let full = |e: &std::io::Error| matches!(e.raw_os_error(), Some(112) | Some(39));
    let fs = win::file_system(root);
    let free = win::free_bytes(root).unwrap_or(0).min(limit());
    p.total.store(free, Ordering::Relaxed);
    p.files_total.store(1, Ordering::Relaxed);
    let _ = std::fs::write(marker(), dir.display().to_string());
    std::fs::create_dir(dir).map_err(io)?;
    let _ = win::set_attrs(dir, 2);
    *p.current.lock().unwrap_or_else(|e| e.into_inner()) = crate::i18n::t("вільне місце").into();
    let mut why = None;
    // first, while there is still room: it may take long, and a drive without any room stops other programs
    if fs == "NTFS" {
        why = small_files(p, root, dir, false).err();
        if p.cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("Скасовано").into());
        }
        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = crate::i18n::t("вільне місце").into();
    }
    // given back at the end: the folder of the last tiny files needs room for its list
    let spare = dir.join("spare");
    if fs == "NTFS" && free > 4 << 20 {
        let mut b = vec![0u8; (free / 8).min(8 << 20) as usize / 4096 * 4096];
        random(&mut b);
        write_through(&spare, &b).map_err(io)?;
        p.done.fetch_add(b.len() as u64, Ordering::Relaxed);
    }
    // FAT32 knows no files of 4 GB
    let most: u64 = if fs.starts_with("FAT") { 2 << 30 } else { 64 << 30 };
    let mut buf = Aligned::new(BLOCK);
    let mut files: Vec<std::fs::File> = Vec::new();
    let mut written = p.done.load(Ordering::Relaxed);
    let mut size = BLOCK;
    'all: loop {
        // Windows deletes the file as soon as it is closed, also if Teka ends unexpectedly
        let f = std::fs::OpenOptions::new()
            .access_mode(GENERIC_WRITE | DELETE)
            .share_mode(0)
            .create_new(true)
            .write(true)
            .custom_flags(FILE_FLAG_WRITE_THROUGH | FILE_FLAG_NO_BUFFERING | FILE_FLAG_DELETE_ON_CLOSE)
            .open(dir.join(files.len().to_string()));
        let mut f = match f {
            Ok(f) => f,
            Err(e) if full(&e) => break,
            Err(e) => return Err(io(e)),
        };
        let mut here = 0u64;
        while here + size as u64 <= most {
            p.wait_if_paused();
            if p.cancel.load(Ordering::Relaxed) {
                return Err(crate::i18n::t("Скасовано").into());
            }
            let b = buf.get(size);
            random(b);
            // in a test the drive is “full” earlier
            let r = if written + size as u64 > limit() { Err(std::io::Error::from_raw_os_error(112)) } else { f.write(b) };
            match r {
                Ok(n) if n == size => {
                    here += n as u64;
                    written += n as u64;
                    p.done.store(written, Ordering::Relaxed);
                    // other programs free and take space meanwhile
                    p.total.fetch_max(written, Ordering::Relaxed);
                }
                // almost full: smaller and smaller pieces down to one cluster
                r => {
                    if let Err(e) = r {
                        if !full(&e) {
                            return Err(io(e));
                        }
                    }
                    if size <= CLUSTER as usize {
                        files.push(f);
                        break 'all;
                    }
                    size /= 2;
                    f.seek(SeekFrom::Start(here)).map_err(io)?;
                }
            }
        }
        files.push(f);
    }
    // beside its table NTFS keeps a reserve that ordinary files do not get even on a full drive: only the table grows into it
    let _ = std::fs::remove_file(&spare);
    if fs == "NTFS" {
        why = small_files(p, root, dir, true).err().or(why);
    }
    drop(files);
    if p.cancel.load(Ordering::Relaxed) {
        return Err(crate::i18n::t("Скасовано").into());
    }
    if let Some(e) = why {
        return Err(crate::tr!("Вільне місце перезаписано, але сліди дрібних видалених файлів могли лишитися ({}).", e));
    }
    p.files_done.store(1, Ordering::Relaxed);
    Ok(())
}

/// Write a file so that it reaches the drive: what is deleted while it is still in the cache of Windows is never written, and
/// the old data under it stay (4 MB of them were found in the raw bytes of a disk, `live/erasedisk.py`).
fn write_through(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(FILE_FLAG_WRITE_THROUGH).open(p)?;
    f.write_all(b)?;
    f.sync_all()
}

/// The table of NTFS: (how many records it has, the size of one). Asked at the folder of the root: no rights are needed.
fn table(root: &Path) -> Option<(u64, usize)> {
    const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x0009_0064;
    let f = std::fs::OpenOptions::new().access_mode(0x80).share_mode(7).custom_flags(0x0200_0000).open(root).ok()?;
    let mut b = [0u8; 128];
    control(f.as_raw_handle() as isize, FSCTL_GET_NTFS_VOLUME_DATA, &[], &mut b).ok()?;
    let one = u32::from_le_bytes(b[48..52].try_into().unwrap()) as u64;
    let all = u64::from_le_bytes(b[56..64].try_into().unwrap());
    (one >= 1024 && one <= 4096).then(|| (all / one, one as usize))
}

/// NTFS keeps tiny files inside its own table, and the free places of that table are not free space of the drive: new
/// tiny files take them. When there is no free place left, the table grows: that is the end, however many there were. Until
/// 0.57.1 it stopped after 90 seconds or 300 000 files without a word.
/// `last` — the drive is full: until not even the table can grow. The error is only the reason why traces may be left.
fn small_files(p: &Progress, root: &Path, dir: &Path, last: bool) -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, AtomicU64};
    let sub = dir.join(if last { "t" } else { "s" });
    let (made, full) = (AtomicU64::new(0), AtomicBool::new(false));
    // before the filling a full drive is no reason to stop: the second round goes on where this one ended
    let no_room = |e: &std::io::Error| e.raw_os_error() == Some(112);
    match std::fs::create_dir(&sub) {
        Err(e) if no_room(&e) => return Ok(()),
        r => r.map_err(|e| io_err(&e))?,
    }
    let t0 = std::time::Instant::now();
    let slow = AtomicBool::new(false);
    let Some((records, one)) = table(root) else { return Err(crate::i18n::t("Windows не каже розміру таблиці файлів").into()) };
    let most = if limit() == u64::MAX { u64::MAX } else { 200 };
    // besides the content a record has its header, the times, the name and the end
    let size = one - 330;
    let bad: Mutex<Option<std::io::Error>> = Mutex::new(None);
    // each file waits until it has reached the drive, so several at once
    std::thread::scope(|s| {
        for k in 0..8 {
            let (sub, made, full, bad, slow) = (&sub, &made, &full, &bad, &slow);
            s.spawn(move || {
                let mut b = vec![0u8; size];
                for i in 0u64.. {
                    // a pause must not keep the drive full
                    if !last {
                        p.wait_if_paused();
                    }
                    if p.cancel.load(Ordering::Relaxed) || full.load(Ordering::Relaxed) {
                        break;
                    }
                    random(&mut b);
                    if let Err(e) = write_through(&sub.join(format!("{k}{i:07}")), &b) {
                        bad.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                        full.store(true, Ordering::Relaxed);
                        break;
                    }
                    let n = made.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 64 == 0 {
                        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = crate::tr!("дрібні видалені файли: {}", n);
                        if !last && table(root).is_none_or(|t| t.0 > records) {
                            full.store(true, Ordering::Relaxed);
                        }
                        // other programs wait for room
                        if last && t0.elapsed().as_secs() >= 30 {
                            slow.store(true, Ordering::Relaxed);
                            full.store(true, Ordering::Relaxed);
                        }
                    }
                    if n >= most {
                        full.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    if slow.into_inner() {
        return Err(crate::i18n::t("частину місця Windows тримає для себе").into());
    }
    match bad.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(e) if no_room(&e) => Ok(()),
        Some(e) => Err(io_err(&e)),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------- the window

/// The question before erasing.
pub struct EraseDlg {
    paths: Vec<PathBuf>,
    /// The free space of this drive instead of files: (its root, how much).
    drive: Option<(PathBuf, u64)>,
    passes: u8,
    /// Also the old places of compressed files.
    deep: bool,
    sure: bool,
    medium: win::Medium,
    /// In the folder of OneDrive.
    cloud: bool,
    /// A drive that never writes over old content.
    refs: bool,
    plan: Arc<Mutex<Option<Plan>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for EraseDlg {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What to do after the window: files with the number of passes, or a drive.
pub enum Job {
    Files(Vec<PathBuf>, Arc<Agreed>, u8, bool),
    Free(PathBuf),
}

impl EraseDlg {
    pub fn files(paths: Vec<PathBuf>, ctx: &egui::Context) -> Self {
        let medium = paths.first().map_or(win::Medium::Unknown, |p| win::medium(p));
        let clouds: Vec<PathBuf> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os).map(PathBuf::from).filter(|p| p.is_absolute()).collect();
        let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let cloud = paths.iter().any(|p| clouds.iter().any(|c| low(p).starts_with(low(c))));
        let refs = medium != win::Medium::Network && paths.first().and_then(|p| p.parent()).is_some_and(|d| file_system_at(d) == "ReFS");
        let d = EraseDlg { paths, drive: None, passes: 1, deep: true, sure: false, medium, cloud, refs, plan: Arc::default(), stop: Arc::default() };
        let (paths, plan, stop, ctx) = (d.paths.clone(), d.plan.clone(), d.stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = look(&paths, &|| stop.load(Ordering::Relaxed));
            *plan.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            ctx.request_repaint();
        });
        d
    }

    pub fn drive(root: PathBuf) -> Self {
        let (medium, free) = (win::medium(&root), win::free_bytes(&root).unwrap_or(0));
        EraseDlg { paths: Vec::new(), drive: Some((root, free)), passes: 1, deep: true, sure: false, medium, cloud: false, refs: false, plan: Arc::default(), stop: Arc::default() }
    }

    pub fn title(&self) -> &'static str {
        if self.drive.is_some() { crate::i18n::t("Стирання вільного місця") } else { crate::i18n::t("Стирання без відновлення") }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<DlgOut<Job>> {
        const W: f32 = 460.0;
        ui.set_width(W);
        let t = crate::i18n::t;
        let text = |ui: &mut Ui, s: &str| {
            ui.add(egui::Label::new(s).wrap());
        };
        let warn = |ui: &mut Ui, s: &str| {
            ui.horizontal_top(|ui| {
                if let Some(img) = crate::menuicons::gimage(ui.ctx(), "⚠", crate::menuicons::tone_color(crate::menuicons::Tone::Yellow), 16.0) {
                    ui.add(img);
                }
                ui.add(egui::Label::new(s).wrap());
            });
        };
        if let Some((root, free)) = &self.drive {
            ui.add(egui::Label::new(RichText::new(crate::tr!("Диск {} · вільно {}", root.display().to_string().trim_end_matches('\\'), fmt_size(*free))).strong()).wrap());
            text(ui, t("Усе вільне місце буде заповнено випадковими даними й одразу звільнено. Після цього видалені раніше файли зазвичай уже не повернути програмами для відновлення. Ваші файли на диску не зміняться."));
            warn(ui, t("Це може тривати годинами. Наприкінці на диску до пів хвилини не буде вільного місця, тож не зберігайте в цей час нічого важливого."));
            if self.medium == win::Medium::Ssd {
                warn(ui, t("На SSD це зазвичай зайве й зношує диск: місце видалених файлів він очищає сам."));
            }
            return match crate::app::dialog_row(ui, Some((t("Почати"), *free > 0)), true, t("Скасувати"), |_| {}) {
                Some(true) => Some(DlgOut::Apply(Job::Free(root.clone()))),
                Some(false) => Some(DlgOut::Cancel),
                None => None,
            };
        }
        let plan = self.plan.lock().unwrap_or_else(|e| e.into_inner()).clone();
        ui.add(egui::Label::new(RichText::new(crate::tr!("Стерти {}?", crate::app::what_of(&self.paths))).strong()).wrap());
        if self.paths.len() > 1 {
            // nothing comes back from here: what goes is named
            const SHOWN: usize = 6;
            for p in self.paths.iter().take(SHOWN) {
                let n = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
                ui.add(egui::Label::new(format!("• {n}")).truncate()).on_hover_text(p.display().to_string());
            }
            if self.paths.len() > SHOWN {
                ui.label(RichText::new(crate::tr!("… і ще {}", self.paths.len() - SHOWN)).color(crate::theme::pal().dim));
            }
        }
        ui.horizontal(|ui| match &plan {
            Some(p) => {
                ui.label(RichText::new(crate::tr!("Файлів: {}, разом {}", p.files, fmt_size(p.bytes))).color(crate::theme::pal().dim));
            }
            None => {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new(t("Рахую файли…")).color(crate::theme::pal().dim));
            }
        });
        text(ui, t("Вміст буде перезаписано випадковими даними, а файли видалено повз Кошик. Скасувати це не можна, і в Кошику їх не буде."));
        ui.horizontal(|ui| {
            ui.label(t("Перезаписати:"));
            let names = [(1, k!("1 раз")), (3, k!("3 рази"))];
            let now = names.iter().find(|n| n.0 == self.passes).unwrap_or(&names[0]).1;
            egui::ComboBox::from_id_salt("erase-passes").width(110.0).selected_text(now.t()).show_ui(ui, |ui| {
                for (n, name) in names {
                    ui.selectable_value(&mut self.passes, n, name.t());
                }
            });
            crate::app::help_mark(ui, t("Для сучасних дисків досить одного разу. Три рази тривають утричі довше й мають сенс лише для дуже старих дисків або якщо так вимагають правила вашої організації."));
        });
        match self.medium {
            win::Medium::Ssd => warn(ui, t("Це SSD: місце видалених файлів він очищає сам, тож відновити їх і так дуже важко. Перезапис додає небагато, а найкраще захищає шифрування всього диска (BitLocker).")),
            win::Medium::Hdd => {}
            win::Medium::Network => warn(ui, t("Файли лежать на іншому комп'ютері. «Тека» перезапише їхній вміст, але сервер може зберігати старі версії або записати нові дані в інше місце: цього звідси не видно.")),
            win::Medium::Unknown => warn(ui, t("Невідомо, на чому лежать ці файли: Windows не каже. Програми для відновлення нічого не знайдуть, але якщо це SSD або флешка, рештки даних можуть лишитися в самій мікросхемі.")),
            win::Medium::Stick => warn(ui, t("Схоже, це флешка або карта пам'яті. Програми для відновлення нічого не знайдуть, але рештки даних можуть лишитися в самій мікросхемі: дістати їх можна лише в лабораторії.")),
        }
        if matches!(self.medium, win::Medium::Hdd | win::Medium::Unknown | win::Medium::Stick) {
            warn(ui, t("Word та інші програми часто зберігають документ новим файлом, а старий видаляють. Щоб зникли й попередні версії, зітріть потім ще й вільне місце диска."));
        }
        if self.cloud {
            warn(ui, t("Файли лежать у теці OneDrive: вони зникнуть також у хмарі й на інших ваших пристроях, а в кошику OneDrive може лишитися копія."));
        }
        if self.refs {
            warn(ui, t("На диску ReFS новий вміст записується в інше місце, тож старий може лишитися. Зітріть потім ще й вільне місце диска."));
        }
        if let Some(p) = &plan {
            if p.unread > 0 {
                warn(ui, &crate::tr!("Не вдалося прочитати: {}. Цього не буде стерто.", p.unread));
            }
            if p.moved > 0 {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.deep, crate::tr!("Стерти й старі місця стиснених файлів: {}", p.moved));
                    crate::app::help_mark(ui, t("Новий вміст файлу, стисненого Windows, записується в інше місце диска, а старий лишається там, де був. Щоб перезаписати й те місце, потрібні права адміністратора: Windows про них запитає."));
                });
            }
            if p.kept > 0 {
                warn(ui, &crate::tr!("Файлів, які лишаться недоторканими: {}. Вони мають інші назви (жорсткі посилання) або їхній вміст лише в хмарі.", p.kept));
            }
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.sure, t("Розумію, що відновити файли буде неможливо"));
            crate::app::help_mark(ui, t("«Тека» стирає лише те, що лежить тут. Лишаться резервні копії, історія файлів і точки відновлення Windows, копії на інших дисках, мініатюри, індекс пошуку й автозбережені документи. Файл у теці, яку синхронізує хмара, зникне й у хмарі. Назви стертих файлів вона витісняє з журналів диска, це триває кілька секунд; на повільному диску частина назв може ще якийсь час лишатися."));
        });
        let agreed = plan.as_ref().map(|p| p.agreed.clone()).unwrap_or_default();
        let ready = self.sure && plan.is_some_and(|p| p.files > 0 || p.kept == 0);
        // no Enter here: it may be pressed for something else
        match crate::app::dialog_row(ui, Some((t("Стерти"), ready)), true, t("Скасувати"), |_| {}) {
            Some(true) => Some(DlgOut::Apply(Job::Files(std::mem::take(&mut self.paths), agreed, self.passes, self.deep))),
            Some(false) => Some(DlgOut::Cancel),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drive that gets full in the middle of a block: filled to the last cluster, everything given back.
    #[test]
    fn free_space_to_the_end() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir("free");
        let most = (72u64 << 20) + 3 * 4096;
        std::env::set_var("TEKA_TEST_WIPE", most.to_string());
        let p = Progress::begin(Kind::Wipe, String::new(), String::new());
        let into = d.join(format!("{WIPE}1"));
        let r = fill(&p, &d, &into);
        p.end();
        std::env::remove_var("TEKA_TEST_WIPE");
        r.unwrap();
        assert_eq!(p.done.load(Ordering::Relaxed), most);
        // the big files are gone as soon as they are closed, the small ones go with the folder
        assert!(!into.join("0").exists());
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_file(marker());
    }

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("teka-erase-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// As in the window: looked at, agreed to, erased.
    fn go(paths: &[PathBuf], passes: u8) -> Result<Option<Undo>, String> {
        run(paths, &look(paths, &|| false).agreed, passes, true)
    }

    /// The job waits in the queue: what comes into the folder meanwhile, or is written anew, was not agreed to.
    #[test]
    fn only_what_was_agreed_to() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir("agreed");
        let t = d.join("t");
        std::fs::create_dir_all(&t).unwrap();
        for n in ["old", "changed", "swapped", "hidden"] {
            std::fs::write(t.join(n), n).unwrap();
        }
        let v = std::slice::from_ref(&t);
        let agreed = look(v, &|| false).agreed;
        std::fs::write(t.join("new"), "new").unwrap();
        std::fs::write(t.join("changed"), "another one").unwrap();
        // changed with the same length, and the time put back
        let time = std::fs::metadata(t.join("hidden")).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(t.join("hidden"), "HIDDEN").unwrap();
        std::fs::File::options().write(true).open(t.join("hidden")).unwrap().set_modified(time).unwrap();
        // another file with the same name, length and time
        let time = std::fs::metadata(t.join("swapped")).unwrap().modified().unwrap();
        std::fs::write(d.join("x"), "SWAPPED").unwrap();
        std::fs::File::options().write(true).open(d.join("x")).unwrap().set_modified(time).unwrap();
        std::fs::remove_file(t.join("swapped")).unwrap();
        std::fs::rename(d.join("x"), t.join("swapped")).unwrap();
        assert!(run(v, &agreed, 1, true).is_err());
        let text = |n: &str| std::fs::read_to_string(t.join(n)).unwrap();
        assert!(!t.join("old").exists());
        if win::exact_times(&t) {
            assert_eq!(text("hidden"), "HIDDEN");
        }
        assert_eq!((text("new"), text("changed"), text("swapped")), ("new".into(), "another one".into(), "SWAPPED".into()));
        // the very file is asked for by its handle at the last moment
        let was = Facts::at(&t.join("old").with_file_name("new")).unwrap();
        let p = Progress::begin(Kind::Erase, String::new(), String::new());
        assert!(erase_file(&p, &t.join("changed"), &was, 1, CLUSTER).is_err());
        p.end();
        assert_eq!(text("changed"), "another one");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The holes of a sparse file are not filled: this one would need a terabyte.
    #[test]
    fn a_sparse_file_stays_small() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir("sparse");
        let f = d.join("disk.img");
        let mut o = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&f).unwrap();
        // FSCTL_SET_SPARSE; without it nothing may be made longer here
        control(o.as_raw_handle() as isize, 0x0009_00C4, &[], &mut []).unwrap();
        assert!(Facts::of(&o).unwrap().attrs & 0x200 != 0);
        o.set_len(1 << 40).unwrap();
        for at in [0u64, 1 << 30, (1 << 40) - 65536] {
            o.seek(SeekFrom::Start(at)).unwrap();
            o.write_all(&[b'S'; 65536]).unwrap();
        }
        o.sync_all().unwrap();
        let parts = written(&o, 1 << 40).unwrap();
        assert_eq!(parts.iter().map(|r| r.1).sum::<u64>(), 3 * 65536, "{parts:?}");
        drop(o);
        let free = win::free_bytes(&d).unwrap();
        let v = std::slice::from_ref(&f);
        assert!(run(v, &look(v, &|| false).agreed, 1, false).unwrap().is_none());
        assert!(!f.exists() && win::free_bytes(&d).unwrap() + (4 << 30) > free);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_go_and_the_rest_stays() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir("files");
        let (t, keep) = (d.join("тека"), d.join("keep"));
        std::fs::create_dir_all(t.join("in")).unwrap();
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::write(keep.join("safe.txt"), "safe").unwrap();
        std::fs::write(t.join("in").join("a.bin"), vec![7u8; 5_000_001]).unwrap();
        std::fs::write(t.join("empty"), "").unwrap();
        std::fs::write(t.join("ro.txt"), "read only").unwrap();
        win::set_attrs(&t.join("ro.txt"), 1).unwrap();
        std::fs::write(format!("{}:note", t.join("empty").display()), "in a stream").unwrap();
        assert_eq!(streams(&t.join("empty")).unwrap(), [":note"]);
        // a junction to another folder: only the junction goes
        crate::tools::make_links(crate::tools::LinkKind::Junction, vec![keep.clone()], t.clone()).unwrap();
        assert!(go(std::slice::from_ref(&t), 3).unwrap().is_none());
        assert!(!marker().exists());
        assert!(!t.exists());
        assert_eq!(std::fs::read(keep.join("safe.txt")).unwrap(), b"safe");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing under another name is left");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The old bytes really are written over at their place on the drive: a second name keeps the file in view.
    #[test]
    fn content_is_overwritten_in_place() {
        let d = dir("place");
        let (a, b) = (d.join("a"), d.join("b"));
        for len in [300usize, 10_000] {
            std::fs::write(&a, vec![b'S'; len]).unwrap();
            let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&a).unwrap();
            std::fs::hard_link(&a, &b).unwrap();
            let before = extents(&a);
            // without the last step of `overwrite` (cutting) the content can be looked at
            let mut buf = vec![0u8; len];
            random(&mut buf);
            f.write_all(&buf).unwrap();
            f.sync_all().unwrap();
            assert_eq!(extents(&a), before, "the file has not moved");
            assert!(!std::fs::read(&b).unwrap().windows(16).any(|w| w == [b'S'; 16]));
            overwrite(None, &mut f, 1, CLUSTER).unwrap();
            assert_eq!(std::fs::metadata(&b).unwrap().len(), 0);
            drop(f);
            std::fs::remove_file(&a).unwrap();
            std::fs::remove_file(&b).unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Where the file lies on the drive (FSCTL_GET_RETRIEVAL_POINTERS); empty — inside the table of NTFS.
    fn extents(p: &Path) -> Vec<u8> {
        let f = std::fs::File::open(p).unwrap();
        let (start, mut out, mut n) = (0i64, vec![0u8; 4096], 0u32);
        unsafe { windows_sys::Win32::System::IO::DeviceIoControl(f.as_raw_handle() as _, 0x0009_0073, &start as *const _ as *const c_void, 8, out.as_mut_ptr() as *mut c_void, 4096, &mut n, std::ptr::null_mut()) };
        out.truncate(n as usize);
        out
    }

    #[test]
    fn left_alone() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = dir("alone");
        // two names of one file
        std::fs::write(d.join("one"), "both").unwrap();
        std::fs::hard_link(d.join("one"), d.join("two")).unwrap();
        assert!(go(&[d.join("one")], 1).is_err());
        assert_eq!(std::fs::read(d.join("one")).unwrap(), b"both");
        // open in another program
        std::fs::write(d.join("busy"), "busy").unwrap();
        let f = std::fs::File::open(d.join("busy")).unwrap();
        assert!(go(&[d.join("busy")], 1).is_err());
        drop(f);
        assert_eq!(std::fs::read(d.join("busy")).unwrap(), b"busy");
        let plan = look(std::slice::from_ref(&d), &|| false);
        assert_eq!((plan.files, plan.bytes, plan.kept), (1, 4, 2));
        // a folder with such a file stays, the other files in it go
        assert!(go(std::slice::from_ref(&d), 1).is_err());
        assert!(d.join("one").exists() && d.join("two").exists() && !d.join("busy").exists());
        for p in [r"C:\", r"C:\Windows", r"C:\Windows\notepad.exe", r"C:\Program Files", r"C:\Users"] {
            assert!(closed(Path::new(p)), "{p}");
        }
        assert!(!closed(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
