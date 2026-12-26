//! Archives as folders (read-only): listing the content, extracting, opening a file from an archive, making a ZIP/7z
//! from the selection. ZIP is built in (the crate `zip`); 7z, RAR, TAR, GZ, ISO, CAB… — through an external `7z.exe`
//! (7-Zip or NanaZip) if there is one. Paths of archive items are “virtual”: `<archive.zip>\<path inside>`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::jobs::Undo;
use crate::model::Entry;
use crate::win;

pub fn is_zip(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// Extensions that are opened through 7z.exe.
const SEVEN_EXT: &[&str] = &[
    "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "lzma", "cab", "iso", "wim", "arj", "lzh",
    "lha", "z", "cpio", "rpm", "deb", "jar", "apk", "vhd", "vhdx", "msi", "001",
];

/// Whether a file can be opened as an archive: ZIP — always, others — by means of Windows (`libarc`) or through
/// 7z.exe.
pub fn is_archive(p: &Path) -> bool {
    is_zip(p) || (is_seven(p) && (seven::exe().is_some() || crate::libarc::supports(p)))
}

/// Ordinary archives — opened by the archiver chosen in the settings (not .iso, .jar, .msi: those have a purpose of
/// their own).
pub fn is_common(p: &Path) -> bool {
    const EXT: &[&str] = &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "lzma", "cab", "arj", "lzh", "lha", "z"];
    p.extension().is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Installed archivers: (name, program).
pub fn archivers() -> Vec<(&'static str, PathBuf)> {
    const KNOWN: &[(&str, &str, &str)] = &[
        ("7-Zip", "7-Zip", "7zFM.exe"),
        ("NanaZip", "NanaZip", "NanaZip.exe"),
        ("WinRAR", "WinRAR", "WinRAR.exe"),
        ("PeaZip", "PeaZip", "peazip.exe"),
        ("Bandizip", "Bandizip", "Bandizip.exe"),
    ];
    let mut dirs: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(l).join("Programs"));
    }
    // aliases of programs from the Microsoft Store (NanaZip)
    let alias = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join(r"Microsoft\WindowsApps"));
    KNOWN
        .iter()
        .filter_map(|(name, dir, exe)| {
            let c = crate::system::app_path(exe).into_iter().chain(dirs.iter().map(|d| d.join(dir).join(exe))).chain(alias.iter().map(|a| a.join(exe)));
            // NanaZip puts the names of 7-Zip there too (7zFM.exe): that is not 7-Zip
            let c = c.filter(|p| *name != "7-Zip" || !alias.as_ref().is_some_and(|a| p.starts_with(a)));
            { c }.find(|p| std::fs::symlink_metadata(p).is_ok()).map(|p| (*name, p))
        })
        .collect()
}

fn is_seven(p: &Path) -> bool {
    p.extension().is_some_and(|e| SEVEN_EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether there is a 7z.exe (for the “Compress to 7z” menu items).
pub fn seven_available() -> bool {
    seven::exe().is_some()
}

fn io(e: impl std::error::Error + 'static) -> String {
    crate::model::any_err(&e)
}

fn open(zip: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(zip).map_err(|e| crate::model::io_err(&e))?;
    zip::ZipArchive::new(f).map_err(|e| crate::tr!("Не вдалося прочитати архів: {e}", crate::model::any_err(&e)))
}

fn to_time(d: Option<zip::DateTime>) -> Option<SystemTime> {
    let d = d?;
    win::local_to_system(d.year(), d.month() as u16, d.day() as u16, d.hour() as u16, d.minute() as u16, d.second() as u16)
}

/// For the virtual path of an archive item: (the archive file, the inner path “a/b”).
pub fn virtual_parts(p: &Path) -> Option<(PathBuf, String)> {
    if p.exists() {
        return None;
    }
    let arc = p.ancestors().skip(1).find(|a| a.is_file() && is_archive(a))?.to_path_buf();
    let inner = inner_of(&arc, p);
    Some((arc, inner))
}

/// Temporary folder of this run (`%TEMP%\\<name>\\<pid>`): copies of files from archives for programs and the
/// viewer. Each process has its own — another Teka (a portable one next to the installed one) will not remove a file
/// that is still open.
pub fn temp_dir(kind: &str) -> PathBuf {
    std::env::temp_dir().join(kind).join(std::process::id().to_string())
}

/// Whether this lies in a temporary folder of this Teka, whatever its kind.
pub fn is_temp(p: &Path) -> bool {
    p.strip_prefix(std::env::temp_dir()).is_ok_and(|r| r.components().nth(1).is_some_and(|c| c.as_os_str() == std::process::id().to_string().as_str()))
}

/// Whether a process with this number exists.
pub fn is_running(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !h.is_null() {
            windows_sys::Win32::Foundation::CloseHandle(h);
        }
        !h.is_null()
    }
}

/// Remove the temporary copies (0.46.2): on exit — our own (`own`), at start-up — those left by processes that no
/// longer exist. A file open in a program is not deleted — the next start removes it.
pub fn clean_temp(own: bool) {
    for kind in ["teka-arc", "teka-view", crate::virtdrop::TEMP] {
        let base = std::env::temp_dir().join(kind);
        if own {
            let _ = std::fs::remove_dir_all(temp_dir(kind));
            continue;
        }
        for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
            let alive = e.file_name().to_string_lossy().parse::<u32>().is_ok_and(is_running);
            if !alive {
                let p = e.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }
}

/// Recently read files from archives (RAR, 7z…), up to 256 MB together: opening a photo or document again comes from
/// memory instead of the archive (in a solid one that takes seconds).
static RECENT: std::sync::Mutex<Vec<(PathBuf, u64, Option<SystemTime>, String, std::sync::Arc<Vec<u8>>)>> = std::sync::Mutex::new(Vec::new());

/// Content of one archive file into memory (without extracting to disk).
pub fn read_bytes(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    if is_zip(arc) {
        return read_fresh(arc, inner);
    }
    let md = std::fs::metadata(arc).map_err(|e| crate::model::io_err(&e))?;
    let (len, time) = (md.len(), md.modified().ok());
    let key = (arc.to_path_buf(), len, time);
    ahead::wait(&key, inner);
    if let Some(b) = recent(&key, inner) {
        return Ok(b.to_vec());
    }
    if crate::imaging::is_image(Path::new(inner)) && ahead::start(&key, inner) {
        ahead::wait(&key, inner);
        if let Some(b) = recent(&key, inner) {
            return Ok(b.to_vec());
        }
    }
    let b = read_fresh(arc, inner)?;
    if b.len() <= 64 << 20 {
        remember(&key, inner, b.clone());
    }
    Ok(b)
}

/// An archive as it was when read: path, size, time.
type Key = (PathBuf, u64, Option<SystemTime>);

fn recent(k: &Key, inner: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    RECENT.lock().unwrap().iter().find(|x| x.0 == k.0 && x.1 == k.1 && x.2 == k.2 && x.3 == inner).map(|x| x.4.clone())
}

fn remember(k: &Key, inner: &str, b: Vec<u8>) {
    let mut r = RECENT.lock().unwrap();
    r.retain(|x| !(x.0 == k.0 && x.3 == inner));
    r.push((k.0.clone(), k.1, k.2, inner.to_string(), std::sync::Arc::new(b)));
    while r.iter().map(|x| x.4.len()).sum::<usize>() > 256 << 20 {
        r.remove(0);
    }
}

/// Photos of a solid archive (7z, a solid RAR): getting any file out unpacks everything before it, so the photos of a
/// folder are read in one pass, in groups. Each one is ready as soon as the pass has got to it; the next photos then
/// come from memory (0.50: before, every photo of a 114 MB archive took up to 2.7 s).
mod ahead {
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::{Condvar, Mutex};

    use super::{is_rar, is_zip, seven, Key};

    /// The size of a group, bytes, and the length of its names (they go on the command line).
    const GROUP: u64 = 96 << 20;
    const NAMES: usize = 8000;

    /// Photos that are being read now.
    static BUSY: Mutex<Vec<(Key, HashSet<String>)>> = Mutex::new(Vec::new());
    static GOT: Condvar = Condvar::new();

    fn busy(b: &[(Key, HashSet<String>)], k: &Key, inner: &str) -> bool {
        b.iter().any(|x| x.0 == *k && x.1.contains(inner))
    }

    /// Wait for a photo that is being read already.
    pub fn wait(k: &Key, inner: &str) {
        let mut b = BUSY.lock().unwrap();
        while busy(&b, k, inner) {
            b = GOT.wait(b).unwrap();
        }
    }

    fn solid(arc: &Path) -> bool {
        let tar = arc.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar"));
        !is_zip(arc) && !tar && (!is_rar(arc) || (seven::exe().is_some() && crate::rarlist::list(arc).map_or(true, |l| l.solid)))
    }

    /// The photos of the same folder that are read together with `inner`, in the order of the archive: (name, size).
    pub(super) fn group(all: &[crate::rarlist::Row], inner: &str) -> Vec<(String, u64)> {
        let dir = |n: &str| n.rsplit_once('/').map_or(String::new(), |x| x.0.to_string());
        let home = dir(inner);
        // names that differ only in case are one name for 7z — it would give both
        let (mut seen, mut twice) = (HashSet::new(), HashSet::new());
        for r in all {
            let n = r.0.to_lowercase();
            if !seen.insert(n.clone()) {
                twice.insert(n);
            }
        }
        let mut out: Vec<(String, u64)> = Vec::new();
        let (mut size, mut names) = (0, 0);
        for r in all {
            if r.1 || r.2 == 0 || r.2 > 32 << 20 || dir(&r.0) != home || !crate::imaging::is_image(Path::new(&r.0)) || twice.contains(&r.0.to_lowercase()) {
                continue;
            }
            if size + r.2 > GROUP || names + r.0.len() > NAMES {
                if out.iter().any(|x| x.0 == inner) {
                    break;
                }
                out.clear();
                (size, names) = (0, 0);
            }
            size += r.2;
            names += r.0.len() + 3;
            out.push((r.0.clone(), r.2));
        }
        if out.iter().any(|x| x.0 == inner) { out } else { Vec::new() }
    }

    /// Start reading the group of `inner` in the background. False — it is read on its own.
    pub fn start(k: &Key, inner: &str) -> bool {
        if !solid(&k.0) {
            return false;
        }
        let Ok(all) = super::cached(&k.0) else { return false };
        let mut g = group(&all, inner);
        {
            let mut b = BUSY.lock().unwrap();
            if busy(&b, k, inner) {
                return true; // another thread has just started it
            }
            g.retain(|x| x.0 == inner || (!busy(&b, k, &x.0) && super::recent(k, &x.0).is_none()));
            if g.len() < 2 {
                return false;
            }
            b.push((k.clone(), g.iter().map(|x| x.0.clone()).collect()));
        }
        let k2 = k.clone();
        std::thread::spawn(move || {
            // whatever happens, nobody must wait for ever
            struct Done(Key, HashSet<String>);
            impl Drop for Done {
                fn drop(&mut self) {
                    BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !(x.0 == self.0 && x.1.is_subset(&self.1)));
                    GOT.notify_all();
                }
            }
            let _done = Done(k2.clone(), g.iter().map(|x| x.0.clone()).collect());
            let mut on = |name: &str, b: Vec<u8>| {
                super::remember(&k2, name, b);
                for x in BUSY.lock().unwrap().iter_mut().filter(|x| x.0 == k2) {
                    x.1.remove(name);
                }
                GOT.notify_all();
            };
            let ok = if seven::exe().is_some() { seven::read_many(&k2.0, &g, &mut on) } else { crate::libarc::read_many(&k2.0, &g, &mut on) };
            if !ok {
                // the bytes may belong to other files: do not keep them
                super::RECENT.lock().unwrap().retain(|x| !(x.0 == k2.0 && g.iter().any(|n| n.0 == x.3)));
            }
        });
        true
    }
}

fn read_fresh(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    if is_zip(arc) {
        if let Some(b) = crate::ziplist::read(arc, inner)? {
            return Ok(b);
        }
        let mut a = open(arc)?;
        let mut f = a.by_name(inner).map_err(|e| crate::tr!("«{}»: {}", inner, crate::model::any_err(&e)))?;
        let mut v = Vec::with_capacity(f.size().min(64 << 20) as usize);
        f.read_to_end(&mut v).map_err(io)?;
        Ok(v)
    } else if seven::exe().is_some() {
        seven::read(arc, inner)
    } else if let Some(b) = Some(arc).filter(|a| is_rar(a) && slow_files(a)).and_then(|a| unrar::read(a, inner)) {
        Ok(b) // a big solid RAR: UnRAR extracts in several threads
    } else {
        crate::libarc::read(arc, inner).or_else(|e| if is_rar(arc) && e != crate::libarc::locked() { unrar::read(arc, inner).ok_or(e) } else { Err(e) })
    }
}

/// The inner path (“a/b”) for the virtual path of an archive item.
pub fn inner_of(zip: &Path, p: &Path) -> String {
    p.strip_prefix(zip).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

/// Items of the folder `inner` inside an archive (direct children; implicit folders are shown too).
pub fn list(arc: &Path, inner: &str) -> Result<Vec<Entry>, String> {
    Ok(children(&cached(arc)?, arc, inner))
}

/// Like `list`, but a long listing (TGZ, which has no table of contents) is shown in portions: `part` receives the
/// content of the folder `inner` from what has been read so far (0.46.3).
pub fn list_progress(arc: &Path, inner: &str, part: &mut dyn FnMut(Vec<Entry>)) -> Result<Vec<Entry>, String> {
    let mut acc = Vec::new();
    let mut on = |r: Vec<crate::rarlist::Row>| {
        acc.extend(r);
        part(children(&acc, arc, inner));
    };
    Ok(children(&cached_with(arc, &mut on)?, arc, inner))
}

/// All items of an archive (of any format): (path with “/”, is it a folder, size, time).
pub fn items(arc: &Path) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    cached(arc).map(|v| v.to_vec())
}

type Rows = std::sync::Arc<Vec<crate::rarlist::Row>>;

/// Listings of the last archives: moving to a folder inside an archive does not read it again (0.46.1). Size and
/// modification time of the file — so as not to show old content.
fn cached(arc: &Path) -> Result<Rows, String> {
    cached_with(arc, &mut |_| {})
}

fn cached_with(arc: &Path, part: &mut dyn FnMut(Vec<crate::rarlist::Row>)) -> Result<Rows, String> {
    static SEEN: std::sync::Mutex<Vec<(PathBuf, u64, Option<SystemTime>, Rows)>> = std::sync::Mutex::new(Vec::new());
    let md = std::fs::metadata(arc).map_err(|e| crate::model::io_err(&e))?;
    let (len, time) = (md.len(), md.modified().ok());
    if let Some(x) = SEEN.lock().unwrap().iter().find(|x| x.0 == arc && x.1 == len && x.2 == time) {
        return Ok(x.3.clone());
    }
    let rows = std::sync::Arc::new(read_items(arc, part)?);
    let mut s = SEEN.lock().unwrap();
    s.retain(|x| x.0 != arc);
    s.push((arc.to_path_buf(), len, time, rows.clone()));
    if s.len() > 4 {
        s.remove(0);
    }
    Ok(rows)
}

fn read_items(arc: &Path, part: &mut dyn FnMut(Vec<crate::rarlist::Row>)) -> Result<Vec<crate::rarlist::Row>, String> {
    if is_zip(arc) {
        if let Some(ix) = crate::ziplist::index(arc) {
            return Ok(ix.items.iter().map(|x| (x.name.clone(), x.dir, x.size, x.time)).collect());
        }
        return zip_items(arc);
    }
    if is_rar(arc) {
        match crate::rarlist::list(arc) {
            Ok(l) => return Ok(l.rows),
            Err(crate::rarlist::Fail::Locked) => return Err(crate::libarc::locked()),
            Err(crate::rarlist::Fail::Unknown) => {}
        }
    }
    if seven::exe().is_some() { seven::items(arc) } else { crate::libarc::items_with(arc, part) }
}

fn is_rar(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rar"))
}

/// Whether it takes long to get one file out of the archive: in a solid one everything before it has to be
/// extracted. No photo thumbnails are made for such big archives — each would cost seconds.
pub fn slow_files(arc: &Path) -> bool {
    let tar = arc.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar"));
    if is_zip(arc) || tar || std::fs::metadata(arc).map_or(0, |m| m.len()) < 64 << 20 {
        return false;
    }
    !is_rar(arc) || crate::rarlist::list(arc).map_or(true, |l| l.solid)
}

/// Size of a file inside an archive — from the listing.
pub fn size_of(arc: &Path, inner: &str) -> Option<u64> {
    cached(arc).ok()?.iter().find(|r| r.0 == inner).map(|r| r.2)
}

/// The UnRAR program that WinRAR installs: it reads what the Windows library cannot (old solid RARs).
mod unrar {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    fn run(args: &[&str], arc: &Path, names: &[String], dest: Option<&Path>) -> Option<Vec<u8>> {
        let exe: PathBuf = super::archivers().into_iter().find(|a| a.0 == "WinRAR")?.1.with_file_name("UnRAR.exe");
        if !exe.is_file() {
            return None;
        }
        let mut c = Command::new(exe);
        c.args(args).args(["-inul", "-p-", "--"]).arg(arc).args(names.iter().map(|n| n.replace('/', "\\")));
        if let Some(d) = dest {
            let mut s = d.as_os_str().to_os_string();
            s.push("\\");
            c.arg(s);
        }
        let out = c.stdin(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000).output().ok()?;
        out.status.success().then_some(out.stdout)
    }

    pub fn read(arc: &Path, inner: &str) -> Option<Vec<u8>> {
        if inner.starts_with('@') {
            return None; // “@name” for UnRAR — a file with the list of names
        }
        run(&["p"], arc, &[inner.to_string()], None)
    }

    /// Everything or the selected items — with full paths into `dest`.
    pub fn extract(arc: &Path, names: &[String], dest: &Path) -> bool {
        if names.iter().any(|n| n.starts_with('@')) {
            return false;
        }
        run(&["x", "-y"], arc, names, Some(dest)).is_some()
    }
}

/// All items of a ZIP: (path with “/”, is it a folder, size, time).
fn zip_items(zip: &Path) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    let mut a = open(zip)?;
    let mut v = Vec::new();
    for i in 0..a.len() {
        let Ok(f) = a.by_index_raw(i) else { continue };
        let name = f.name().replace('\\', "/");
        let is_dir = name.ends_with('/');
        v.push((name.trim_end_matches('/').to_string(), is_dir, f.size(), to_time(f.last_modified())));
    }
    Ok(v)
}

fn children(all: &[crate::rarlist::Row], arc: &Path, inner: &str) -> Vec<Entry> {
    let prefix = if inner.is_empty() { String::new() } else { format!("{}/", inner.trim_end_matches('/')) };
    // name → (is it a folder, size, time)
    let mut items: BTreeMap<String, (bool, u64, Option<SystemTime>)> = BTreeMap::new();
    for (name, is_dir, size, mtime) in all.iter().map(|r| (&r.0, r.1, r.2, r.3)) {
        let Some(rest) = name.strip_prefix(&prefix) else { continue };
        if rest.is_empty() {
            continue;
        }
        match rest.split_once('/') {
            Some((dir, _)) => {
                items.entry(dir.to_string()).or_insert((true, 0, None)).0 = true;
            }
            None if is_dir => {
                let e = items.entry(rest.to_string()).or_insert((true, 0, None));
                e.0 = true;
                e.2 = mtime;
            }
            None => {
                items.insert(rest.to_string(), (false, size, mtime));
            }
        }
    }
    let base = if inner.is_empty() { arc.to_path_buf() } else { arc.join(inner.replace('/', "\\")) };
    items
        .into_iter()
        .map(|(name, (is_dir, size, mtime))| {
            let ext = if is_dir {
                String::new()
            } else {
                Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
            };
            Entry {
                skey: win::sort_key(&name),
                path: base.join(&name),
                is_dir,
                size,
                modified: mtime,
                created: None,
                dir_size: None,
                depth: 0,
                label: 0,
                status: 0,
                attrs: if is_dir { 0x10 } else { 0x20 },
                ext,
                type_name: String::new(),
                accessed: None,
                extra: Vec::new(),
                name,
            }
        })
        .collect()
}

/// Extract the selected items (inner paths; an empty list — the whole archive) into `dest`. The structure is kept
/// relative to the folder where they were selected.
pub fn extract(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    extract_to(arc, selected, dest).map(|u| u.map(|u| u.out_of(arc)))
}

fn extract_to(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    let last = |s: &str| s.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
    let tops: std::collections::HashSet<String> =
        if selected.is_empty() { items(arc)?.iter().map(|i| i.0.split('/').next().unwrap_or_default().to_string()).collect() } else { selected.iter().map(|s| last(s)).collect() };
    if !tops.iter().any(|n| !n.is_empty() && dest.join(n).exists()) {
        return extract_new(arc, selected, dest);
    }
    // something stands there already: first beside it, then in its place, so that the old files get into the Recycle Bin
    // (until 0.56.2 they were written over)
    let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let stage = dest.join(format!(".teka-new-{ms}"));
    std::fs::create_dir_all(&stage).map_err(|e| crate::model::io_err(&e))?;
    let r = extract_new(arc, selected, &stage).and_then(|_| crate::copier::settle(&stage, dest));
    let _ = std::fs::remove_dir_all(&stage);
    r
}

/// `extract` into a place where nothing is replaced.
fn extract_new(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    if is_zip(arc) {
        zip_extract(arc, selected, dest)
    } else if seven::exe().is_some() {
        seven::extract(arc, selected, dest)
    } else {
        std::fs::create_dir_all(dest).map_err(|e| crate::model::io_err(&e))?;
        let tops = match crate::libarc::extract(arc, selected, dest) {
            Err(e) if is_rar(arc) && e != crate::libarc::locked() => unrar_extract(arc, selected, dest)?.ok_or(e)?,
            r => r?,
        };
        Ok((!tops.is_empty()).then_some(Undo::Recycle(tops)))
    }
}

/// Extract with UnRAR: into a temporary folder inside `dest`, then move. `None` — there is no UnRAR.
fn unrar_extract(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    let stage = dest.join(format!(".teka-rar-{}", std::process::id()));
    std::fs::create_dir_all(&stage).map_err(|e| crate::model::io_err(&e))?;
    let res = if unrar::extract(arc, selected, &stage) { seven::place(&stage, selected, dest).map(Some) } else { Ok(None) };
    let _ = std::fs::remove_dir_all(&stage);
    res
}

/// The selected items of an archive: a quick answer for every one of its names. The list was gone through for each name
/// before, and 2000 files out of 60 thousand took 10 s (0.50).
pub struct Picked(std::collections::HashSet<String>);

impl Picked {
    /// An empty list — the whole archive.
    pub fn new(selected: &[String]) -> Self {
        Picked(selected.iter().map(|s| s.trim_end_matches('/').to_string()).collect())
    }

    /// Where to extract the item `name`: a path relative to the folder of the selection; `None` — not selected.
    pub fn rel(&self, name: &str) -> Option<String> {
        let name = name.trim_end_matches('/');
        let from = if self.0.is_empty() {
            0
        } else {
            // the item itself or one of the folders it is in
            let end = name.match_indices('/').map(|m| m.0).chain([name.len()]).find(|&e| self.0.contains(&name[..e]))?;
            name[..end].rfind('/').map_or(0, |i| i + 1)
        };
        (from < name.len()).then(|| name[from..].to_string())
    }
}

/// A file read by several threads at once, each from its own place.
#[derive(Clone)]
struct Shared {
    f: std::sync::Arc<std::fs::File>,
    pos: u64,
    len: u64,
}

impl Read for Shared {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = std::os::windows::fs::FileExt::seek_read(&*self.f, b, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for Shared {
    fn seek(&mut self, s: std::io::SeekFrom) -> std::io::Result<u64> {
        use std::io::SeekFrom::*;
        let to = match s {
            Start(n) => Some(n),
            End(n) => self.len.checked_add_signed(n),
            Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = to.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Names that are one and the same file for Windows (“A.txt”, “a.txt”, “a.txt.”).
fn same_file_key(rel: &str) -> String {
    rel.split('/').map(|p| p.trim_end_matches(['.', ' '])).collect::<Vec<_>>().join("/").to_lowercase()
}

fn zip_extract(zip: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = std::fs::File::open(zip).map_err(|e| crate::model::io_err(&e))?;
    let len = f.metadata().map_err(|e| crate::model::io_err(&e))?.len();
    let a = zip::ZipArchive::new(Shared { f: std::sync::Arc::new(f), pos: 0, len }).map_err(io)?;
    let picked = Picked::new(selected);
    let mut tops: Vec<PathBuf> = Vec::new();
    let (mut seen_tops, mut dirs) = (HashSet::new(), HashSet::new());
    // file → its number in the archive; of files with the same name the last one stays
    let mut files: HashMap<String, (usize, PathBuf)> = HashMap::new();
    for i in 0..a.len() {
        let Some(raw) = a.name_for_index(i) else { continue };
        let name = raw.replace('\\', "/");
        let Some(rel) = picked.rel(&name) else { continue };
        if !safe_name(&name) {
            continue; // protection from “../” in names
        }
        let out = dest.join(rel.replace('/', "\\"));
        let first = rel.split('/').next().unwrap_or(&rel);
        if seen_tops.insert(first.to_lowercase()) {
            let top = dest.join(first);
            if !top.exists() {
                tops.push(top);
            }
        }
        let dir = if name.ends_with('/') { Some(out.as_path()) } else { out.parent() };
        if let Some(d) = dir.filter(|d| !dirs.contains(*d)) {
            std::fs::create_dir_all(d).map_err(|e| crate::model::io_err(&e))?;
            dirs.insert(d.to_path_buf());
        }
        if !name.ends_with('/') {
            files.insert(same_file_key(&rel), (i, out));
        }
    }
    let mut jobs: Vec<(usize, PathBuf)> = files.into_values().collect();
    jobs.sort_unstable_by_key(|j| j.0); // as they lie in the archive
    let next = AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let work = |mut a: zip::ZipArchive<Shared>| {
        while let Some((i, out)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Err(e) = zip_one(&mut a, *i, out) {
                failed.lock().unwrap().get_or_insert(e);
                next.store(jobs.len(), Ordering::Relaxed);
                break;
            }
        }
    };
    // several threads — only when both disks do it well (not a hard disk or a USB stick)
    let n = win::copy_threads_auto(zip, dest).min(jobs.len());
    std::thread::scope(|s| {
        for _ in 1..n {
            s.spawn(|| work(a.clone()));
        }
        work(a.clone());
    });
    match failed.into_inner().unwrap() {
        Some(e) => Err(e),
        None => Ok((!tops.is_empty()).then_some(Undo::Recycle(tops))),
    }
}

/// A path from an archive that stays inside the destination folder.
fn safe_name(name: &str) -> bool {
    use std::path::Component::*;
    !name.contains('\0') && Path::new(name).components().all(|c| matches!(c, Normal(_) | CurDir))
}

fn zip_one(a: &mut zip::ZipArchive<Shared>, i: usize, out: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| crate::tr!("«{}»: {}", out.display(), crate::model::io_err(&e));
    let mut f = a.by_index(i).map_err(io)?;
    let mut o = std::fs::File::create(out).map_err(fail)?;
    if let Err(e) = std::io::copy(&mut f, &mut o) {
        // a file read only partly would look like the real one
        drop(o);
        let _ = std::fs::remove_file(out);
        return Err(fail(e));
    }
    drop(o);
    let _ = win::set_times(out, to_time(f.last_modified()), None);
    Ok(())
}

/// Extract one file into a temporary folder and return its path (for opening).
pub fn extract_temp(zip: &Path, inner: &str) -> Result<PathBuf, String> {
    let dir = temp_dir("teka-arc").join(format!(
        "{}",
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|e| crate::model::io_err(&e))?;
    extract(zip, &[inner.to_string()], &dir)?;
    let name = inner.rsplit('/').next().unwrap_or(inner);
    Ok(dir.join(name))
}

/// Make a ZIP from files and folders (names in the archive are relative to their common folder). The format follows
/// the extension of `out`: .zip is built in, the rest (.7z…) goes through 7z.exe.
pub fn create(files: &[PathBuf], out: &Path) -> Result<Option<Undo>, String> {
    if out.exists() {
        return Err(crate::tr!("«{}» уже існує", out.display()));
    }
    if !is_zip(out) {
        return seven::create(files, out);
    }
    let res = zip_create(files, out);
    if let Err(e) = res {
        let _ = std::fs::remove_file(out);
        return Err(e);
    }
    Ok(Undo::made(vec![out.to_path_buf()], files))
}

/// Files that are compressed already: they are put into a ZIP as they are — a second compression took seconds and gave
/// about one per cent.
const PACKED: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "jxl", "mp4", "m4v", "mkv", "mov", "webm", "mp3", "m4a", "aac", "ogg", "opus", "flac", "wma", "wmv", "zip", "7z", "rar",
    "gz", "tgz", "bz2", "xz", "txz", "zst", "cab", "jar", "apk", "epub", "docx", "xlsx", "pptx", "odt", "ods", "odp",
];

fn zip_options(p: &Path) -> zip::write::SimpleFileOptions {
    let packed = p.extension().is_some_and(|e| PACKED.iter().any(|x| e.eq_ignore_ascii_case(x)));
    let time = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| {
        let [y, mo, d, h, mi] = win::local_parts(t)?;
        let s = t.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs() % 60;
        zip::DateTime::from_date_and_time(y, mo as u8, d as u8, h as u8, mi as u8, s as u8).ok()
    });
    let o = zip::write::SimpleFileOptions::default().compression_method(if packed { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated });
    // the time of the file: without it every file in the archive was from 1980 (0.50)
    o.last_modified_time(time.unwrap_or_default())
}

/// Files up to this size are compressed in memory, several at once; bigger ones — one by one, right into the archive.
const IN_MEMORY: u64 = 8 << 20;

fn zip_create(files: &[PathBuf], out: &Path) -> Result<(), String> {
    use std::sync::{Condvar, Mutex};
    // (path, name in the archive, is it a folder, can it be compressed in memory)
    let mut items: Vec<(PathBuf, String, bool, bool)> = Vec::new();
    for src in files {
        let base = src.parent().unwrap_or(Path::new(""));
        let mut stack = vec![src.clone()];
        while let Some(p) = stack.pop() {
            if p == out {
                continue;
            }
            let rel = p.strip_prefix(base).map_err(io)?.to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                let mut kids: Vec<PathBuf> = crate::model::kids(&p)?.into_iter().map(|e| e.path()).collect();
                kids.sort();
                items.push((p, format!("{rel}/"), true, false));
                stack.extend(kids.into_iter().rev());
            } else {
                let small = std::fs::metadata(&p).is_ok_and(|m| m.len() <= IN_MEMORY);
                items.push((p, rel, false, small));
            }
        }
    }
    let small: Vec<usize> = (0..items.len()).filter(|&i| items[i].3).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1)).clamp(1, 8).min(small.len());
    // a hard disk reads one file at a time
    let one_reader = (threads > 1 && files.first().is_some_and(|f| win::copy_threads_auto(f, out) < 2)).then(|| Mutex::new(()));
    #[derive(Default)]
    struct Line {
        /// The next file to take and the number of files already written (positions in `small`).
        next: usize,
        written: usize,
        stop: bool,
        ready: std::collections::HashMap<usize, Result<Vec<u8>, String>>,
    }
    let (line, turn) = (Mutex::new(Line::default()), Condvar::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let k = {
                    let mut l = line.lock().unwrap();
                    // no more than two files a thread wait in memory
                    while !l.stop && l.next < small.len() && l.next >= l.written + threads * 2 {
                        l = turn.wait(l).unwrap();
                    }
                    if l.stop || l.next >= small.len() {
                        return;
                    }
                    l.next += 1;
                    l.next - 1
                };
                let (p, name, ..) = &items[small[k]];
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| zip_in_memory(p, name, one_reader.as_ref()))).unwrap_or_else(|_| Err(p.display().to_string()));
                line.lock().unwrap().ready.insert(k, r);
                turn.notify_all();
            });
        }
        let write = || -> Result<(), String> {
            let f = std::fs::File::create(out).map_err(|e| crate::model::io_err(&e))?;
            let mut w = zip::ZipWriter::new(std::io::BufWriter::with_capacity(1 << 20, f));
            let mut k = 0;
            for (p, name, dir, small) in &items {
                if *dir {
                    w.add_directory(name.as_str(), zip_options(p)).map_err(io)?;
                } else if *small {
                    let one = {
                        let mut l = line.lock().unwrap();
                        loop {
                            match l.ready.remove(&k) {
                                Some(r) => break r,
                                None => l = turn.wait(l).unwrap(),
                            }
                        }
                    }?;
                    let mut a = zip::ZipArchive::new(std::io::Cursor::new(one)).map_err(io)?;
                    w.raw_copy_file(a.by_index_raw(0).map_err(io)?).map_err(io)?;
                    k += 1;
                    line.lock().unwrap().written = k;
                    turn.notify_all();
                } else {
                    w.start_file(name.as_str(), zip_options(p).large_file(true)).map_err(io)?;
                    let mut r = std::fs::File::open(p).map_err(|e| crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)))?;
                    let mut buf = vec![0u8; 1 << 18];
                    loop {
                        let n = r.read(&mut buf).map_err(io)?;
                        if n == 0 {
                            break;
                        }
                        w.write_all(&buf[..n]).map_err(io)?;
                    }
                }
            }
            w.finish().map_err(io)?.flush().map_err(io)
        };
        let res = write();
        line.lock().unwrap().stop = true;
        turn.notify_all();
        res
    })
}

/// A ZIP with one file: its compressed bytes are then copied into the common archive.
fn zip_in_memory(p: &Path, name: &str, one_reader: Option<&std::sync::Mutex<()>>) -> Result<Vec<u8>, String> {
    let data = {
        let _g = one_reader.map(|m| m.lock().unwrap_or_else(|e| e.into_inner()));
        std::fs::read(p).map_err(|e| crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)))?
    };
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::with_capacity(data.len() / 2 + 256)));
    w.start_file(name, zip_options(p)).map_err(io)?;
    w.write_all(&data).map_err(io)?;
    Ok(w.finish().map_err(io)?.into_inner())
}

/// Archives through an external 7z.exe (7-Zip / NanaZip): `7z l -slt`, `7z x`, `7z a`.
mod seven {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    use std::time::SystemTime;

    use crate::jobs::Undo;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Path to 7z.exe: PATH (including the NanaZip alias in WindowsApps) or the usual installation folders.
    pub fn exe() -> Option<&'static Path> {
        static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
        EXE.get_or_init(|| {
            let mut cands: Vec<PathBuf> = std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).map(|d| d.join("7z.exe")).collect())
                .unwrap_or_default();
            for pf in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
                if let Some(d) = std::env::var_os(pf) {
                    cands.push(PathBuf::from(&d).join("7-Zip").join("7z.exe"));
                    cands.push(PathBuf::from(&d).join("NanaZip").join("7z.exe"));
                }
            }
            // a program alias (WindowsApps) is a reparse point: `is_file()` may be false, hence `symlink_metadata`
            cands.into_iter().find(|p| std::fs::symlink_metadata(p).is_ok())
        })
        .as_deref()
    }

    fn run(args: &[std::ffi::OsString], cwd: Option<&Path>) -> Result<String, String> {
        let exe = exe().ok_or(crate::i18n::t("Не знайдено 7z.exe — встановіть 7-Zip або NanaZip"))?;
        let mut c = Command::new(exe);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
        if let Some(d) = cwd {
            c.current_dir(d);
        }
        let out = c.output().map_err(|e| format!("7z.exe: {}", crate::model::io_err(&e)))?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.status.success() {
            return Ok(text);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        let msg: Vec<&str> = err
            .lines()
            .chain(text.lines())
            .map(str::trim)
            .filter(|l| l.starts_with("ERROR") || l.contains("Wrong password") || l.starts_with("Can not") || l.starts_with("Cannot"))
            .take(3)
            .collect();
        Err(if msg.is_empty() {
            crate::tr!("7z.exe завершився з кодом {}", out.status.code().unwrap_or(-1))
        } else if msg.iter().any(|m| m.contains("password") || m.contains("Wrong password")) {
            crate::i18n::t("Архів захищено паролем — відкрийте його в 7-Zip").into()
        } else {
            // the words of 7-Zip are English
            let all = msg.join(" ").to_lowercase();
            let has = |w: &[&str]| w.iter().any(|w| all.contains(w));
            let s = if has(&["not enough space", "no space"]) {
                crate::errtext::os(112)
            } else if has(&["data error", "crc failed", "unexpected end", "headers error", "as archive", "is not archive"]) {
                crate::i18n::t("Архів пошкоджено").into()
            } else if has(&["access is denied"]) {
                crate::errtext::os(5)
            } else if has(&["being used", "output file", "create"]) {
                crate::i18n::t("Не вдалося записати розпаковані файли").into()
            } else {
                crate::tr!("7z.exe завершився з кодом {}", out.status.code().unwrap_or(-1))
            };
            format!("7z: {s}")
        })
    }

    fn os(s: impl AsRef<std::ffi::OsStr>) -> std::ffi::OsString {
        s.as_ref().to_os_string()
    }

    /// “2024-05-01 12:30:15.1234567” (local time) → SystemTime.
    fn parse_time(s: &str) -> Option<SystemTime> {
        let s = s.get(..19)?;
        let n = |a: usize, b: usize| s.get(a..b)?.parse::<u16>().ok();
        crate::win::local_to_system(n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?)
    }

    /// All items: (path with “/”, is it a folder, size, time).
    pub fn items(arc: &Path) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
        let out = run(&[os("l"), os("-slt"), os("-sccUTF-8"), os("-p"), os("--"), os(arc)], None)?;
        Ok(parse_list(&out))
    }

    pub(super) fn parse_list(out: &str) -> Vec<(String, bool, u64, Option<SystemTime>)> {
        let mut v = Vec::new();
        // blocks after the line “----------”
        let Some(body) = out.split_once("\n----------").map(|x| x.1) else { return v };
        let mut cur: Option<(String, bool, u64, Option<SystemTime>)> = None;
        for line in body.lines().map(|l| l.trim_end_matches('\r')) {
            if line.is_empty() {
                if let Some(c) = cur.take() {
                    v.push(c);
                }
                continue;
            }
            let Some((k, val)) = line.split_once(" = ").or_else(|| line.strip_suffix(" =").map(|k| (k, ""))) else { continue };
            match k {
                "Path" => {
                    if let Some(c) = cur.take() {
                        v.push(c);
                    }
                    cur = Some((val.replace('\\', "/").trim_end_matches('/').to_string(), false, 0, None));
                }
                "Folder" => {
                    if let Some(c) = &mut cur {
                        c.1 |= val == "+";
                    }
                }
                "Attributes" => {
                    if let Some(c) = &mut cur {
                        c.1 |= val.starts_with('D');
                    }
                }
                "Size" => {
                    if let Some(c) = &mut cur {
                        c.2 = val.parse().unwrap_or(0);
                    }
                }
                "Modified" => {
                    if let Some(c) = &mut cur {
                        c.3 = parse_time(val);
                    }
                }
                _ => {}
            }
        }
        if let Some(c) = cur {
            v.push(c);
        }
        v.retain(|c| !c.0.is_empty());
        v
    }

    /// One archive file into memory: `7z e -so`.
    pub fn read(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
        let exe = exe().ok_or(crate::i18n::t("Не знайдено 7z.exe — встановіть 7-Zip або NanaZip"))?;
        let out = Command::new(exe)
            .args([os("e"), os("-so"), os("-sccUTF-8"), os("-p"), os("--"), os(arc), os(inner.replace('/', "\\"))])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("7z.exe: {}", crate::model::io_err(&e)))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(crate::tr!("Не вдалося прочитати «{inner}» з архіву", inner));
        }
        Ok(out.stdout)
    }

    /// Several files in one pass: `7z e -so` gives them one after another in the order of the archive; where each one
    /// ends is known from the sizes. False — the sizes did not match.
    pub fn read_many(arc: &Path, files: &[(String, u64)], on: &mut dyn FnMut(&str, Vec<u8>)) -> bool {
        use std::io::Read;
        let Some(exe) = exe() else { return false };
        let child = Command::new(exe)
            .args([os("e"), os("-so"), os("-sccUTF-8"), os("-p"), os("--"), os(arc)])
            .args(files.iter().map(|f| f.0.replace('/', "\\")))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        let Ok(mut child) = child else { return false };
        let Some(mut out) = child.stdout.take() else { return false };
        let mut good = true;
        for (name, size) in files {
            let mut b = vec![0u8; *size as usize];
            if out.read_exact(&mut b).is_err() {
                good = false;
                break;
            }
            on(name, b);
        }
        good = good && out.read(&mut [0u8; 1]).is_ok_and(|n| n == 0);
        drop(out);
        good & child.wait().is_ok_and(|s| s.success())
    }

    /// The names for 7z: a few go on the command line, many — in a file, because a command line in Windows is not
    /// longer than 32 thousand characters. The file is deleted when the value is dropped.
    struct Names(Vec<std::ffi::OsString>, Option<PathBuf>);

    impl Names {
        fn new(names: &[String]) -> Result<Self, String> {
            if names.iter().map(|n| n.len() + 3).sum::<usize>() < 8000 {
                return Ok(Names(names.iter().map(os).collect(), None));
            }
            static NO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let f = std::env::temp_dir().join(format!("teka-names-{}-{}.txt", std::process::id(), NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::write(&f, names.join("\r\n")).map_err(|e| crate::model::io_err(&e))?;
            Ok(Names(Vec::new(), Some(f)))
        }

        /// “-i@file” — before the “--”.
        fn switch(&self) -> Vec<std::ffi::OsString> {
            let Some(f) = &self.1 else { return Vec::new() };
            let mut s = os("-i@");
            s.push(f);
            vec![os("-scsUTF-8"), s]
        }
    }

    impl Drop for Names {
        fn drop(&mut self) {
            if let Some(f) = &self.1 {
                let _ = std::fs::remove_file(f);
            }
        }
    }

    /// Move `src` to `dst`; if the folder already exists — merge the content (files are replaced).
    fn move_merge(src: &Path, dst: &Path) -> Result<(), String> {
        if !dst.exists() {
            return std::fs::rename(src, dst).map_err(|e| crate::tr!("«{}»: {}", dst.display(), crate::model::io_err(&e)));
        }
        if src.is_dir() && dst.is_dir() {
            for e in std::fs::read_dir(src).map_err(|e| crate::model::io_err(&e))?.flatten() {
                move_merge(&e.path(), &dst.join(e.file_name()))?;
            }
            Ok(())
        } else {
            let _ = std::fs::remove_file(dst);
            std::fs::rename(src, dst).map_err(|e| crate::tr!("«{}»: {}", dst.display(), crate::model::io_err(&e)))
        }
    }

    /// Extract the selected items (inner paths with “/”; an empty list — everything) into `dest`. 7z keeps full
    /// paths, so first extract into a temporary folder inside `dest`, then move.
    pub fn extract(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
        std::fs::create_dir_all(dest).map_err(|e| crate::model::io_err(&e))?;
        let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let stage = dest.join(format!(".teka-7z-{ms}"));
        let mut args = vec![os("x"), os("-y"), os("-sccUTF-8"), os("-p"), {
            let mut o = os("-o");
            o.push(&stage);
            o
        }];
        let names = Names::new(&selected.iter().map(|s| s.replace('/', "\\")).collect::<Vec<_>>())?;
        args.extend(names.switch());
        args.extend([os("--"), os(arc)]);
        args.extend(names.0.iter().cloned());
        let res = run(&args, None).and_then(|_| place(&stage, selected, dest));
        let _ = std::fs::remove_dir_all(&stage);
        let created = res?;
        Ok((!created.is_empty()).then_some(Undo::Recycle(created)))
    }

    /// Move what was extracted from the temporary folder `stage` to `dest`; returns what was created.
    pub(super) fn place(stage: &Path, selected: &[String], dest: &Path) -> Result<Vec<PathBuf>, String> {
        let tops: Vec<PathBuf> = if selected.is_empty() {
            std::fs::read_dir(stage).map_err(|e| crate::model::io_err(&e))?.flatten().map(|e| e.path()).collect()
        } else {
            selected.iter().map(|s| stage.join(s.replace('/', "\\"))).filter(|p| p.exists()).collect()
        };
        let mut created = Vec::new();
        for t in tops {
            let Some(name) = t.file_name() else { continue };
            let to = dest.join(name);
            if !to.exists() {
                created.push(to.clone());
            }
            move_merge(&t, &to)?;
        }
        Ok(created)
    }

    /// Make an archive (the format follows the extension of `out`, e.g. .7z) from the files of one folder.
    pub fn create(files: &[PathBuf], out: &Path) -> Result<Option<Undo>, String> {
        let base = files.first().and_then(|f| f.parent()).ok_or(crate::i18n::t("Нічого стискати"))?;
        let list: Vec<String> = files.iter().map(|f| f.strip_prefix(base).unwrap_or(f).to_string_lossy().into_owned()).collect();
        let names = Names::new(&list)?;
        let mut args = vec![os("a"), os("-sccUTF-8"), os("-y")];
        args.extend(names.switch());
        args.extend([os("--"), os(out)]);
        args.extend(names.0.iter().cloned());
        if let Err(e) = run(&args, Some(base)) {
            let _ = std::fs::remove_file(out);
            return Err(e);
        }
        Ok(Undo::made(vec![out.to_path_buf()], files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_list_extract() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-zip-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("Тека").join("глибше")).unwrap();
        std::fs::write(src.join("а.txt"), "перший").unwrap();
        std::fs::write(src.join("Тека").join("б.txt"), "другий").unwrap();
        std::fs::write(src.join("Тека").join("глибше").join("в.txt"), "третій").unwrap();
        let z = base.join("архів.zip");
        create(&[src.join("а.txt"), src.join("Тека")], &z).unwrap();
        let root: Vec<(String, bool)> = list(&z, "").unwrap().into_iter().map(|e| (e.name, e.is_dir)).collect();
        assert_eq!(root, vec![("Тека".to_string(), true), ("а.txt".to_string(), false)]);
        let inner: Vec<String> = list(&z, "Тека").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(inner, vec!["б.txt", "глибше"]);
        let out = base.join("out");
        std::fs::create_dir_all(&out).unwrap();
        extract(&z, &["Тека/глибше".into()], &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("глибше").join("в.txt")).unwrap(), "третій");
        let t = extract_temp(&z, "а.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "перший");
        assert_eq!(read_bytes(&z, "Тека/б.txt").unwrap(), "другий".as_bytes());
        assert_eq!(virtual_parts(&z.join("Тека").join("б.txt")), Some((z.clone(), "Тека/б.txt".to_string())));
        assert_eq!(inner_of(&z, &z.join("Тека").join("б.txt")), "Тека/б.txt");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn picked_names() {
        let p = Picked::new(&["a/b".into(), "a/c.txt".into(), "d/".into()]);
        for (name, rel) in [("a/b/x/y.txt", Some("b/x/y.txt")), ("a/b/", Some("b")), ("a/c.txt", Some("c.txt")), ("a/c.txt2", None), ("a/bb", None), ("a/", None), ("d/", Some("d")), ("d/e", Some("d/e"))] {
            assert_eq!(p.rel(name).as_deref(), rel, "{name}");
        }
        assert_eq!(Picked::new(&[]).rel("x/y/").as_deref(), Some("x/y"));
        assert!(safe_name("a/b.txt") && !safe_name("../b") && !safe_name("a/../../b") && !safe_name("C:/x") && !safe_name("/x"));
        assert_eq!(same_file_key("А/b. "), same_file_key("а/B"));
    }

    /// Real RAR archives, read only: `TEKA_RARS=<file with paths> cargo test real_rars -- --ignored --nocapture`. The list
    /// and the content of several files must be the same by our parser, by 7z and by the Windows library.
    #[test]
    #[ignore]
    fn real_rars() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(list) = std::env::var("TEKA_RARS") else { return };
        let start = std::time::Instant::now();
        let (mut n, mut solid, mut read, mut bad, mut lib_no) = (0, 0, 0, 0, 0);
        let mut slow = (0.0f64, String::new());
        let base = std::env::temp_dir().join(format!("teka-rars-{}", std::process::id()));
        for (k, p) in std::fs::read_to_string(list).unwrap().lines().map(PathBuf::from).enumerate() {
            if start.elapsed().as_secs() > 70 {
                println!("stopped by time at {k}");
                break;
            }
            let (own, sev) = (crate::rarlist::list(&p), seven::items(&p));
            let key = |v: &[crate::rarlist::Row]| {
                let mut v: Vec<(String, u64)> = v.iter().filter(|r| !r.1).map(|r| (r.0.clone(), r.2)).collect();
                v.sort();
                v
            };
            let Ok(sev) = sev else {
                println!("#{k}: 7z cannot list, own {}", own.is_ok());
                continue;
            };
            n += 1;
            match &own {
                Ok(l) => {
                    solid += l.solid as i32;
                    if key(&l.rows) != key(&sev) {
                        bad += 1;
                        println!("#{k}: LISTS DIFFER own {} 7z {}", key(&l.rows).len(), key(&sev).len());
                    }
                }
                Err(_) => println!("#{k}: own parser gave up, 7z is used"),
            }
            let files: Vec<&crate::rarlist::Row> = sev.iter().filter(|r| !r.1 && r.2 > 0 && r.2 < 24 << 20).collect();
            let mut pick: Vec<usize> = if files.is_empty() { Vec::new() } else { vec![0, files.len() / 2, files.len() - 1] };
            pick.dedup();
            for i in pick {
                let f = files[i];
                let t = std::time::Instant::now();
                let a = read_bytes(&p, &f.0);
                let s = t.elapsed().as_secs_f64();
                if s > slow.0 {
                    slow = (s, format!("#{k} {} MB", std::fs::metadata(&p).unwrap().len() >> 20));
                }
                let b = seven::read(&p, &f.0);
                read += 1;
                if a.is_err() || a != b || a.as_ref().map(|v| v.len() as u64) != Ok(f.2) {
                    bad += 1;
                    println!("#{k}: READ differs: {:?} / {:?} of {}", a.as_ref().map(|v| v.len()), b.as_ref().map(|v| v.len()), f.2);
                }
                match crate::libarc::read(&p, &f.0) {
                    Ok(c) if Ok(&c) == a.as_ref() => {}
                    Ok(_) => {
                        bad += 1;
                        println!("#{k}: the Windows library gave OTHER bytes");
                    }
                    Err(_) => lib_no += 1,
                }
                let out = base.join(format!("{k}-{i}"));
                let e = extract(&p, &[f.0.clone()], &out).map(|_| std::fs::read(out.join(f.0.rsplit('/').next().unwrap())).ok());
                if e.as_ref().ok().and_then(|x| x.as_ref()) != a.as_ref().ok() {
                    bad += 1;
                    println!("#{k}: EXTRACTED differs {:?}", e.map(|x| x.map(|v| v.len())));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&base);
        println!("archives {n}, solid {solid}, files read {read}, library could not {lib_no}, BAD {bad}, slowest {slow:.2?}, {:.0?}", start.elapsed());
        assert_eq!(bad, 0);
    }

    #[test]
    fn photo_groups() {
        let row = |n: &str, s: u64| (n.to_string(), false, s, None);
        let mb = 1 << 20;
        let all = [row("d/1.jpg", 30 * mb), row("d/2.jpg", 30 * mb), row("other/9.jpg", 1), row("d/x.txt", 5), row("d/3.jpg", 30 * mb), row("d/4.jpg", 30 * mb), row("d/5.JPG", 1), row("d/5.jpg", 1)];
        let g = |n: &str| ahead::group(&all, n).into_iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(g("d/2.jpg"), ["d/1.jpg", "d/2.jpg", "d/3.jpg"]);
        assert_eq!(g("d/4.jpg"), ["d/4.jpg"]);
        assert!(g("d/5.jpg").is_empty(), "two names that differ in case");
    }

    /// Photos of a solid archive from several threads at once, and a selection longer than a command line.
    #[test]
    fn solid_in_one_pass() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !seven_available() {
            return;
        }
        let base = std::env::temp_dir().join(format!("teka-solid-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let body = |i: usize| (0..5000 + i * 37).map(|k| (k * (i + 3) % 253) as u8).collect::<Vec<u8>>();
        let name = |i: usize| format!("фото з довгою назвою для перевірки {i:04}.jpg");
        for i in 0..600 {
            std::fs::write(src.join(name(i)), body(i)).unwrap();
        }
        let z = base.join("s.7z");
        create(&[src.clone()], &z).unwrap();
        std::thread::scope(|s| {
            for t in 0..4 {
                let (z, body, name) = (&z, &body, &name);
                s.spawn(move || for i in (t..600).step_by(41) {
                    assert_eq!(read_bytes(z, &format!("src/{}", name(i))).unwrap(), body(i), "{i}");
                });
            }
        });
        let rows = items(&z).unwrap();
        let g = ahead::group(&rows, &format!("src/{}", name(0)));
        assert!(g.len() > 1);
        let mut n = 0;
        assert!(crate::libarc::read_many(&z, &g, &mut |x, b| {
            n += 1;
            let i: usize = x[x.len() - 8..x.len() - 4].parse().unwrap();
            assert_eq!(b, body(i));
        }));
        assert_eq!(n, g.len());
        let sel: Vec<String> = (0..500).map(|i| format!("src/{}", name(i))).collect();
        let out = base.join("out");
        extract(&z, &sel, &out).unwrap();
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 500);
        assert_eq!(std::fs::read(out.join(name(499))).unwrap(), body(499));
        // packing a long selection
        let files: Vec<PathBuf> = (0..500).map(|i| src.join(name(i))).collect();
        let z2 = base.join("s2.7z");
        create(&files, &z2).unwrap();
        assert_eq!(items(&z2).unwrap().len(), 500);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Many files of different kinds: order, content, times, a file bigger than `IN_MEMORY`, names equal for Windows.
    #[test]
    fn zip_in_threads() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-zipt-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("sub").join("порожня")).unwrap();
        let body = |i: usize| format!("файл {i} ").repeat(i % 50 * 40).into_bytes();
        for i in 0..200 {
            let ext = if i % 3 == 0 { "jpg" } else { "txt" };
            std::fs::write(src.join(if i % 2 == 0 { "sub" } else { "" }).join(format!("ф{i:03}.{ext}")), body(i)).unwrap();
        }
        let big: Vec<u8> = (0..IN_MEMORY as usize + 12345).map(|i| (i % 251) as u8).collect();
        std::fs::write(src.join("a-big.bin"), &big).unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        win::set_times(&src.join("ф001.txt"), Some(t), None).unwrap();
        let z = base.join("x.zip");
        create(&[src.clone()], &z).unwrap();
        let names: Vec<String> = items(&z).unwrap().into_iter().map(|r| r.0).collect();
        assert_eq!(names.len(), 200 + 1 + 3);
        assert_eq!(names[..2], ["src".to_string(), "src/a-big.bin".to_string()]);
        let out = base.join("out");
        extract(&z, &["src".into()], &out).unwrap();
        assert_eq!(std::fs::read(out.join("src").join("a-big.bin")).unwrap(), big);
        assert!(out.join("src").join("sub").join("порожня").is_dir());
        for i in 0..200 {
            let ext = if i % 3 == 0 { "jpg" } else { "txt" };
            assert_eq!(std::fs::read(out.join("src").join(if i % 2 == 0 { "sub" } else { "" }).join(format!("ф{i:03}.{ext}"))).unwrap(), body(i), "{i}");
        }
        let got = std::fs::metadata(out.join("src").join("ф001.txt")).unwrap().modified().unwrap();
        assert!(got.duration_since(t).unwrap_or_else(|e| e.duration()).as_secs() <= 2, "the time of the file is kept");
        // a missing file is an error, and no half-made archive stays
        let bad = base.join("bad.zip");
        assert!(create(&[src.join("немає.txt")], &bad).is_err() && !bad.exists());
        // two names that are one file for Windows
        let twice = base.join("twice.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&twice).unwrap());
        for (n, b) in [("A.txt", "перший"), ("a.txt", "останній"), ("../evil.txt", "ні")] {
            w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let o2 = base.join("o2");
        extract(&twice, &[], &o2).unwrap();
        assert_eq!(std::fs::read_to_string(o2.join("a.txt")).unwrap(), "останній");
        assert!(!base.join("evil.txt").exists() && std::fs::read_dir(&o2).unwrap().count() == 1);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn seven_parse_and_roundtrip() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = r"7-Zip

--
Path = x.7z
Type = 7z

----------
Path = Тека
Size = 0
Modified = 2026-11-30 23:47:52.1040000
Attributes = D

Path = Тека\в.txt
Size = 14
Modified = 2026-11-30 23:47:52.1080000
Attributes = A
";
        let v = seven::parse_list(out);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].0.as_str(), v[0].1), ("Тека", true));
        assert_eq!((v[1].0.as_str(), v[1].1, v[1].2), ("Тека/в.txt", false, 14));
        assert!(v[1].3.is_some());
        if !seven_available() {
            return;
        }
        let base = std::env::temp_dir().join(format!("teka-7z-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("Тека").join("глибше")).unwrap();
        std::fs::write(src.join("а.txt"), "перший").unwrap();
        std::fs::write(src.join("Тека").join("глибше").join("в.txt"), "третій").unwrap();
        let z = base.join("архів.7z");
        create(&[src.join("а.txt"), src.join("Тека")], &z).unwrap();
        assert!(is_archive(&z));
        let root: Vec<(String, bool)> = list(&z, "").unwrap().into_iter().map(|e| (e.name, e.is_dir)).collect();
        assert_eq!(root, vec![("Тека".to_string(), true), ("а.txt".to_string(), false)]);
        let out = base.join("out");
        extract(&z, &["Тека/глибше".into()], &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("глибше").join("в.txt")).unwrap(), "третій");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
        let t = extract_temp(&z, "а.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "перший");
        assert_eq!(read_bytes(&z, "Тека/глибше/в.txt").unwrap(), "третій".as_bytes());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
