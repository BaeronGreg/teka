//! Erasing for good: files are written over with random data before they are deleted, and the free space of a drive can
//! be filled the same way, so that what was deleted earlier cannot be brought back.
//!
//! What it cannot do is said in the window: an SSD keeps spare cells no program reaches, files compressed by Windows
//! are written to a new place, and copies elsewhere (a cloud, backups) stay.
//!
//! Never touched: what a link leads to, a file that has other names (hard links: they would lose their content too),
//! a file whose content is only in the cloud, folders of Windows and of programs, whole drives.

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
const ATTR_CLOUD: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
/// Folder with the filling of the free space.
const WIPE: &str = "teka-wipe-";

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
}

/// Why a file is left alone.
fn refuse(p: &Path, m: &std::fs::Metadata) -> Option<&'static str> {
    if m.file_attributes() & ATTR_CLOUD != 0 {
        return Some(crate::i18n::t("вміст файлу лише в хмарі, стирати на диску нічого"));
    }
    (links(p) > 1).then(|| crate::i18n::t("файл має інші назви (жорсткі посилання), і вони теж утратили б вміст"))
}

fn links(p: &Path) -> u32 {
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let Ok(f) = std::fs::OpenOptions::new().access_mode(0).open(p) else { return 1 };
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) } == 0 { 1 } else { i.nNumberOfLinks }
}

/// Files and folders under `p`, folders after what is in them; links are not entered.
fn walk(p: &Path, stop: &dyn Fn() -> bool, out: &mut Vec<(PathBuf, std::fs::Metadata)>) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(p)?;
    if m.is_dir() && !m.is_symlink() {
        for e in std::fs::read_dir(p)? {
            if stop() {
                return Ok(());
            }
            walk(&e?.path(), stop, out)?;
        }
    }
    out.push((p.to_path_buf(), m));
    Ok(())
}

fn look(paths: &[PathBuf], stop: &dyn Fn() -> bool) -> Plan {
    let (mut plan, mut all) = (Plan::default(), Vec::new());
    for p in paths {
        let _ = walk(p, stop, &mut all);
    }
    for (p, m) in all.iter().filter(|(_, m)| m.is_file()) {
        if stop() {
            break;
        }
        if refuse(p, m).is_some() {
            plan.kept += 1;
            continue;
        }
        plan.files += 1;
        plan.bytes += m.len();
        plan.moved += u64::from(m.file_attributes() & ATTR_MOVED != 0);
    }
    plan
}

// ---------------------------------------------------------------- files

/// Erase files and folders. There is no undo, and the log gets no names. `deep` — also the old places of files compressed by
/// Windows (needs administrator rights).
pub fn run(paths: &[PathBuf], passes: u8, deep: bool) -> Result<Option<Undo>, String> {
    let from = paths.first().and_then(|p| p.parent()).map(|d| d.display().to_string()).unwrap_or_default();
    let p = Progress::begin(Kind::Erase, from, String::new());
    let r = run_with(&p, paths, passes, deep);
    p.end();
    r
}

fn run_with(p: &Arc<Progress>, paths: &[PathBuf], passes: u8, deep: bool) -> Result<Option<Undo>, String> {
    let passes = passes.max(1);
    let mut errors: Vec<String> = Vec::new();
    let mut all = Vec::new();
    let stopped = || p.cancel.load(Ordering::Relaxed);
    for path in paths {
        if closed(path) {
            errors.push(crate::tr!("«{}»: {}", path.display(), crate::i18n::t("це місце належить Windows або програмам")));
            continue;
        }
        if let Err(e) = walk(path, &stopped, &mut all) {
            errors.push(crate::tr!("«{}»: {}", path.display(), io_err(&e)));
        }
    }
    let (n, bytes) = all.iter().filter(|(_, m)| m.is_file()).fold((0, 0), |(n, b), (_, m)| (n + 1, b + m.len()));
    p.files_total.store(n, Ordering::Relaxed);
    p.total.store(bytes * passes as u64, Ordering::Relaxed);
    // where the contents of compressed files lie before they are written over: (volume, clusters)
    let mut old: Vec<(String, Vec<(i64, i64)>)> = Vec::new();
    for (path, m) in &all {
        p.wait_if_paused();
        if stopped() {
            errors.insert(0, crate::i18n::t("Зупинено: решту файлів не чіпали").into());
            break;
        }
        *p.current.lock().unwrap() = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let r = if m.is_symlink() {
            // the link only: a link to a folder is removed as a folder
            if m.file_attributes() & 0x10 != 0 { std::fs::remove_dir(path) } else { std::fs::remove_file(path) }.map_err(|e| io_err(&e))
        } else if m.is_dir() {
            remove_folder(path)
        } else {
            let r = match refuse(path, m) {
                Some(why) => Err(why.to_string()),
                None => {
                    let places = if deep && m.file_attributes() & ATTR_MOVED != 0 { places(path) } else { None };
                    erase_file(p, path, m, passes).map(|_| match places {
                        Some((v, mut c)) => match old.iter_mut().find(|o| o.0 == v) {
                            Some(o) => o.1.append(&mut c),
                            None => old.push((v, c)),
                        },
                        None => {}
                    })
                }
            };
            p.files_done.fetch_add(1, Ordering::Relaxed);
            r
        };
        if let Err(e) = r {
            errors.push(crate::tr!("«{}»: {}", path.display(), e));
        }
    }
    for (volume, clusters) in old {
        *p.current.lock().unwrap() = crate::i18n::t("старі місця стиснених файлів").into();
        if let Err(e) = cover(&volume, &clusters) {
            errors.push(crate::tr!("Файли стерто, але старий вміст стиснених міг лишитися на диску ({}). Зітріть ще й вільне місце.", e));
        }
    }
    let mut dirs: Vec<&Path> = paths.iter().filter(|q| !q.exists()).filter_map(|q| q.parent()).collect();
    dirs.dedup();
    if !stopped() {
        *p.current.lock().unwrap() = crate::i18n::t("назви в журналі диска").into();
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
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    // a folder is opened only with this flag (FILE_FLAG_BACKUP_SEMANTICS)
    let Ok(f) = std::fs::OpenOptions::new().access_mode(0).custom_flags(0x0200_0000).open(p) else { return String::new() };
    let mut b = [0u16; 32];
    let null = std::ptr::null_mut();
    let ok = unsafe { GetVolumeInformationByHandleW(f.as_raw_handle() as _, std::ptr::null_mut(), 0, null, null, null, b.as_mut_ptr(), b.len() as u32) };
    if ok == 0 { String::new() } else { String::from_utf16_lossy(&b).trim_end_matches('\0').to_string() }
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
            // nothing outside of the table of the drive
            Err(_) => break,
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
    if crate::system::is_admin() {
        return cover_now(volume, clusters).map_err(|e| io_err(&e));
    }
    let list = std::env::temp_dir().join(format!("teka-clusters-{}.txt", std::process::id()));
    let text: String = clusters.iter().map(|(l, n)| format!("{l} {n}\n")).collect();
    std::fs::write(&list, text).map_err(|e| io_err(&e))?;
    let exe = std::env::current_exe().map_err(|e| io_err(&e))?;
    let r = crate::system::run_elevated_for(&exe.to_string_lossy(), &format!("--cover-clusters {volume} \"{}\"", list.display()), 30 * 60_000);
    let _ = std::fs::remove_file(&list);
    match r? {
        0 => Ok(()),
        c => Err(crate::tr!("код {}", c)),
    }
}

/// The elevated part: `--cover-clusters <volume> <file with the list>`.
pub fn cover_from(volume: &str, list: &Path) -> std::io::Result<()> {
    let text = std::fs::read_to_string(list)?;
    let clusters: Vec<(i64, i64)> = text.lines().filter_map(|l| l.split_once(' ').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).filter(|(l, n)| *l >= 0 && *n > 0).collect();
    cover_now(volume, &clusters)
}

/// A file with random data is moved from one place to the next by Windows itself, as when a drive is defragmented: Windows
/// checks that the clusters are free, so nobody's data can be touched. Never write to the volume past it.
fn cover_now(volume: &str, clusters: &[(i64, i64)]) -> std::io::Result<()> {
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
    // clusters still busy belong to other files by now: they have been written over
    f.sync_all()
}

/// An empty folder; one that keeps a file which could not be erased stays as it is.
fn remove_folder(p: &Path) -> Result<(), String> {
    if std::fs::read_dir(p).map_err(|e| io_err(&e))?.next().is_some() {
        return Err(io_err(&std::io::Error::from_raw_os_error(145)));
    }
    let q = hide_name(p);
    std::fs::remove_dir(&q).map_err(|e| io_err(&e))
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

/// Named streams of a file besides its content (`:name`).
fn streams(p: &Path) -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, WIN32_FIND_STREAM_DATA};
    let mut out = Vec::new();
    unsafe {
        let mut d: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(win::wide(p).as_ptr(), 0, &mut d as *mut _ as *mut c_void, 0);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return out;
        }
        loop {
            // “:name:$DATA”; the content itself is “::$DATA”
            let s = String::from_utf16_lossy(&d.cStreamName).split('\0').next().unwrap_or_default().to_string();
            if let Some(n) = s.strip_suffix(":$DATA").filter(|n| n.len() > 1) {
                out.push(n.to_string());
            }
            if FindNextStreamW(h, &mut d as *mut _ as *mut c_void) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    out
}

fn erase_file(pr: &Progress, p: &Path, m: &std::fs::Metadata, passes: u8) -> Result<(), String> {
    let io = |e: std::io::Error| io_err(&e);
    let attrs = m.file_attributes();
    if attrs & ATTR_READONLY != 0 {
        win::set_attrs(p, attrs & !ATTR_READONLY)?;
    }
    // nobody else may have it open: then nothing has been touched yet
    let open = |q: &Path| std::fs::OpenOptions::new().write(true).share_mode(0).custom_flags(FILE_FLAG_WRITE_THROUGH).open(q);
    let mut main = match open(p) {
        Ok(f) => f,
        Err(e) => {
            if attrs & ATTR_READONLY != 0 {
                let _ = win::set_attrs(p, attrs);
            }
            return Err(io(e));
        }
    };
    overwrite(Some(pr), &mut main, passes).map_err(io)?;
    for s in streams(p) {
        let mut name = p.as_os_str().to_os_string();
        name.push(&s);
        overwrite(None, &mut open(Path::new(&name)).map_err(io)?, passes).map_err(io)?;
    }
    drop(main);
    // the time of the file says something about it, too
    let _ = win::set_times(p, Some(std::time::SystemTime::UNIX_EPOCH), Some(std::time::SystemTime::UNIX_EPOCH));
    std::fs::remove_file(hide_name(p)).map_err(io)
}

/// Random data over the content, then over the rest of its last cluster, and cut the file to nothing. A file that has
/// been begun is finished also after “Cancel”: half of it is gone anyway.
fn overwrite(pr: Option<&Progress>, f: &mut std::fs::File, passes: u8) -> std::io::Result<()> {
    let len = f.metadata()?.len();
    let mut buf = vec![0u8; BLOCK.min(len.max(4096) as usize)];
    for _ in 0..passes {
        f.seek(SeekFrom::Start(0))?;
        let mut left = len;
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
        // each pass has to reach the drive, or only the last one would
        f.sync_all()?;
    }
    // what an earlier, longer content has left behind the end. After the passes: a tiny file lives inside the table of
    // the drive, and growing it at once would move it out of there with the old bytes left in place
    let rest = (len.next_multiple_of(CLUSTER) - len) as usize;
    if len > 0 && rest > 0 {
        let mut tail = vec![0u8; rest];
        random(&mut tail);
        // a full drive has no room for a longer file: then its last cluster stays
        let _ = f.seek(SeekFrom::Start(len)).and_then(|_| f.write_all(&tail)).and_then(|_| f.sync_all());
    }
    f.set_len(0)?;
    f.sync_all()
}

/// The usual size of a cluster.
const CLUSTER: u64 = 4096;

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

/// Where the folder of an unfinished filling is written down (the computer was switched off meanwhile).
fn marker() -> PathBuf {
    std::env::temp_dir().join("teka-wipe.txt")
}

/// At the start: remove what an interrupted filling has left.
pub fn clean() {
    let Some(d) = std::fs::read_to_string(marker()).ok().map(|s| PathBuf::from(s.trim())) else { return };
    let ours = d.is_absolute() && d.file_name().is_some_and(|n| n.to_string_lossy().strip_prefix(WIPE).is_some_and(|id| id.parse::<u32>().is_ok_and(|id| !crate::archive::is_running(id))));
    if ours && std::fs::remove_dir_all(&d).is_ok() || ours && !d.exists() {
        let _ = std::fs::remove_file(marker());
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
    *p.current.lock().unwrap() = crate::i18n::t("вільне місце").into();
    // room for the table of small files at the end
    let spare = dir.join("spare");
    if fs == "NTFS" && free > 64 << 20 {
        let mut b = vec![0u8; 8 << 20];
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
    if fs == "NTFS" {
        small_files(p, dir, &spare);
    }
    drop(files);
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

/// NTFS keeps tiny files inside its own table, and the free places of that table are not free space of the drive: new
/// tiny files take them.
fn small_files(p: &Progress, dir: &Path, spare: &Path) {
    let _ = std::fs::remove_file(spare);
    let sub = dir.join("s");
    if std::fs::create_dir(&sub).is_err() {
        return;
    }
    let t0 = std::time::Instant::now();
    let most = if limit() == u64::MAX { 300_000 } else { 200 };
    let mut b = [0u8; 640];
    for i in 0..most {
        if p.cancel.load(Ordering::Relaxed) || t0.elapsed().as_secs() > 90 {
            break;
        }
        random(&mut b);
        if write_through(&sub.join(i.to_string()), &b).is_err() {
            break;
        }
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
    Files(Vec<PathBuf>, u8, bool),
    Free(PathBuf),
}

impl EraseDlg {
    pub fn files(paths: Vec<PathBuf>, ctx: &egui::Context) -> Self {
        let medium = paths.first().map_or(win::Medium::Unknown, |p| win::medium(p));
        let d = EraseDlg { paths, drive: None, passes: 1, deep: true, sure: false, medium, plan: Arc::default(), stop: Arc::default() };
        let (paths, plan, stop, ctx) = (d.paths.clone(), d.plan.clone(), d.stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = look(&paths, &|| stop.load(Ordering::Relaxed));
            *plan.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        d
    }

    pub fn drive(root: PathBuf) -> Self {
        let (medium, free) = (win::medium(&root), win::free_bytes(&root).unwrap_or(0));
        EraseDlg { paths: Vec::new(), drive: Some((root, free)), passes: 1, deep: true, sure: false, medium, plan: Arc::default(), stop: Arc::default() }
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
            text(ui, t("Усе вільне місце буде заповнено випадковими даними й одразу звільнено. Після цього видалені раніше файли вже не повернути програмами для відновлення. Ваші файли на диску не зміняться."));
            warn(ui, t("Це може тривати годинами. Наприкінці на диску кілька секунд не буде вільного місця, тож не зберігайте в цей час нічого важливого."));
            if self.medium == win::Medium::Ssd {
                warn(ui, t("На SSD це зазвичай зайве й зношує диск: місце видалених файлів він очищає сам."));
            }
            return match crate::app::dialog_row(ui, Some((t("Почати"), *free > 0)), true, t("Скасувати"), |_| {}) {
                Some(true) => Some(DlgOut::Apply(Job::Free(root.clone()))),
                Some(false) => Some(DlgOut::Cancel),
                None => None,
            };
        }
        let plan = self.plan.lock().unwrap().clone();
        ui.add(egui::Label::new(RichText::new(crate::tr!("Стерти {}?", crate::app::what_of(&self.paths))).strong()).wrap());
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
        if let Some(p) = &plan {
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
            crate::app::help_mark(ui, t("«Тека» стирає лише те, що лежить тут. Копії в хмарі, резервних копіях, історії файлів Windows і на інших дисках лишаться. Назви стертих файлів вона витісняє з журналів диска, це триває кілька секунд; на повільному диску частина назв може ще якийсь час лишатися."));
        });
        let ready = self.sure && plan.is_some_and(|p| p.files > 0 || p.kept == 0);
        // no Enter here: it may be pressed for something else
        match crate::app::dialog_row(ui, Some((t("Стерти"), ready)), true, t("Скасувати"), |_| {}) {
            Some(true) => Some(DlgOut::Apply(Job::Files(std::mem::take(&mut self.paths), self.passes, self.deep))),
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
        assert_eq!(streams(&t.join("empty")), [":note"]);
        // a junction to another folder: only the junction goes
        crate::tools::make_links(crate::tools::LinkKind::Junction, vec![keep.clone()], t.clone()).unwrap();
        assert!(run(std::slice::from_ref(&t), 3, true).unwrap().is_none());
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
            overwrite(None, &mut f, 1).unwrap();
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
        assert!(run(&[d.join("one")], 1, true).is_err());
        assert_eq!(std::fs::read(d.join("one")).unwrap(), b"both");
        // open in another program
        std::fs::write(d.join("busy"), "busy").unwrap();
        let f = std::fs::File::open(d.join("busy")).unwrap();
        assert!(run(&[d.join("busy")], 1, true).is_err());
        drop(f);
        assert_eq!(std::fs::read(d.join("busy")).unwrap(), b"busy");
        let plan = look(std::slice::from_ref(&d), &|| false);
        assert_eq!((plan.files, plan.bytes, plan.kept), (1, 4, 2));
        // a folder with such a file stays, the other files in it go
        assert!(run(std::slice::from_ref(&d), 1, true).is_err());
        assert!(d.join("one").exists() && d.join("two").exists() && !d.join("busy").exists());
        for p in [r"C:\", r"C:\Windows", r"C:\Windows\notepad.exe", r"C:\Program Files", r"C:\Users"] {
            assert!(closed(Path::new(p)), "{p}");
        }
        assert!(!closed(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
