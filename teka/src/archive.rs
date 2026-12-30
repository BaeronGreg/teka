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

/// The archive file that the item lies in; None — it is not in an archive.
pub fn holder(p: &Path) -> Option<PathBuf> {
    // (by the name first: most paths have nothing of an archive in them, and a server need not be asked)
    p.ancestors().skip(1).find(|a| is_archive(a) && crate::win::look_or_ask(a).is_none_or(|k| k == crate::win::Kind::File)).map(Path::to_path_buf)
}

/// For the virtual path of an archive item: (the archive file, the inner path “a/b”).
pub fn virtual_parts(p: &Path) -> Option<(PathBuf, String)> {
    let arc = holder(p)?;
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

/// The biggest file of an archive that is read into memory.
pub const MAX_READ: u64 = 1 << 30;

/// Content of one archive file into memory (without extracting to disk).
pub fn read_bytes(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    // (a small archive may hold a file bigger than the memory of the PC)
    if size_of(arc, inner).is_some_and(|n| n > MAX_READ) {
        return Err(crate::i18n::t("Файл завеликий для перегляду.").into());
    }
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
    RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == k.0 && x.1 == k.1 && x.2 == k.2 && x.3 == inner).map(|x| x.4.clone())
}

fn remember(k: &Key, inner: &str, b: Vec<u8>) {
    let mut r = RECENT.lock().unwrap_or_else(|e| e.into_inner());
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
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        while busy(&b, k, inner) {
            b = GOT.wait(b).unwrap_or_else(|e| e.into_inner());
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
            let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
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
                for x in BUSY.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|x| x.0 == k2) {
                    x.1.remove(name);
                }
                GOT.notify_all();
            };
            let ok = if seven::exe().is_some() { seven::read_many(&k2.0, &g, None, &mut on) } else { crate::libarc::read_many(&k2.0, &g, None, &mut on) };
            if !ok {
                // the bytes may belong to other files: do not keep them
                super::RECENT.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !(x.0 == k2.0 && g.iter().any(|n| n.0 == x.3)));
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
        // by the number: `zip` itself knows the names of old archives otherwise
        let n = crate::zipnames::of_archive(&mut a)?.iter().rposition(|x| x.as_deref() == Some(inner));
        let f = match n {
            Some(n) => a.by_index(n),
            None => a.by_name(inner),
        };
        let mut f = f.map_err(|e| crate::tr!("«{}»: {}", inner, crate::model::any_err(&e)))?;
        let mut v = Vec::with_capacity(f.size().min(64 << 20) as usize);
        (&mut f).take(MAX_READ).read_to_end(&mut v).map_err(io)?;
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
#[cfg(test)]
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

/// The name of an item as Teka uses it: “./a//b” and “/a/b” are “a/b”. `tar` of Windows packs every name with “./”: inside
/// there was one folder “.”, its path was the archive itself, and “Delete” took the archive (until 0.58).
pub fn clean_name(n: &str) -> String {
    n.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

/// Rows for showing: with clean names and without those that lead out of the archive (“..”, “C:”): the path of such an item
/// would be a real folder of the PC.
fn clean_rows(rows: Vec<crate::rarlist::Row>) -> Vec<crate::rarlist::Row> {
    rows.into_iter()
        .filter_map(|mut r| {
            r.0 = clean_name(&r.0);
            (!r.0.is_empty() && safe_name(&r.0)).then_some(r)
        })
        .collect()
}

/// A name that Windows can have: “12:30.txt” from Linux went into a hidden stream of the file “12” and was not seen again.
/// “nul.txt” is the device NUL for it: such a file vanished, and the extracting said “done” (until 0.59). A dot or a space at the end
/// is dropped by Windows, and two files became one.
pub fn for_windows(rel: &str) -> String {
    let s: String = rel.chars().map(|c| if "<>:\"|?*".contains(c) || c < ' ' { '_' } else { c }).collect();
    let part = |p: &str| {
        let mut p = p.to_string();
        if p.ends_with(['.', ' ']) && !matches!(p.as_str(), "." | "..") {
            p.pop();
            p.push('_');
        }
        let stem = p.split('.').next().unwrap_or_default().trim_end().to_uppercase();
        let digit = |x: &str| stem.strip_prefix(x).is_some_and(|r| r.chars().count() == 1 && r.chars().all(|c| "0123456789¹²³".contains(c)));
        if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || digit("COM") || digit("LPT") {
            p.insert(0, '_');
        }
        p
    };
    s.split('/').map(part).collect::<Vec<_>>().join("/")
}

/// “a.txt” → “a (2).txt”, “a (3).txt”…: the first one that `taken` does not have.
pub fn free_name(rel: &str, taken: &std::collections::HashSet<String>) -> String {
    let dir = rel.rfind('/').map_or(0, |i| i + 1);
    let dot = rel[dir..].rfind('.').filter(|i| *i > 0).map_or(rel.len(), |i| dir + i);
    (2..).map(|n| format!("{} ({n}){}", &rel[..dot], &rel[dot..])).find(|x| !taken.contains(&same_file_key(x))).unwrap_or_default()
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
    if let Some(x) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == arc && x.1 == len && x.2 == time) {
        return Ok(x.3.clone());
    }
    let rows = std::sync::Arc::new(clean_rows(read_items(arc, &mut |r| part(clean_rows(r)))?));
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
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
            crate::arckey::note(arc, crate::ziplist::locked(&ix));
            return Ok(ix.items.iter().map(|x| (x.name.clone(), x.dir, x.size, x.time)).collect());
        }
        return zip_items(arc);
    }
    if is_rar(arc) {
        match crate::rarlist::list(arc) {
            Ok(l) => {
                crate::arckey::note(arc, l.locked);
                return Ok(l.rows);
            }
            // the names are locked too: 7-Zip reads them when it has the password
            Err(crate::rarlist::Fail::Locked) if seven::exe().is_some() => return if crate::arckey::key(arc).is_some() { seven::items(arc) } else { Err(crate::arckey::need()) },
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

/// The biggest file that a pass takes into memory, whatever the archive promises: the length of a .bz2 is not known beforehand, and a
/// dump of a database in it would take all the memory of the PC.
pub const PASS_FILE: u64 = 64 << 20;

/// Files of an archive (name, size) in its order, one after another in a single pass; of a file that stands in it several times `files`
/// names all versions, and `on` gets the last one. `false` — not all of them were read, or the bytes may belong to other files: nothing of what `on` got may be used
/// then. `stop` and `until` end it at once, also in the middle of a long unpacking.
pub fn read_pass(arc: &Path, files: &[(String, u64)], stop: &std::sync::atomic::AtomicBool, until: Option<std::time::Instant>, on: &mut dyn FnMut(&str, Vec<u8>)) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    if is_zip(arc) {
        return files.iter().all(|f| !stop.load(Relaxed) && read_fresh(arc, &f.0).is_ok_and(|b| b.len() as u64 <= PASS_FILE && { on(&f.0, b); true }));
    }
    let ended = || stop.load(Relaxed) || until.is_some_and(|t| std::time::Instant::now() > t);
    if ended() {
        return false;
    }
    let halt = AtomicBool::new(false);
    while_watched(
        || {
            halt.fetch_or(ended(), Relaxed);
            false
        },
        || match files {
            [one] if seven::exe().is_some() => seven::read_one(arc, &one.0, &halt).map(|b| on(&one.0, b)).is_some(),
            _ if seven::exe().is_some() => seven::read_many(arc, files, Some(&halt), on),
            _ => crate::libarc::read_many(arc, files, Some(&halt), on),
        },
    )
}

/// Does `work`; `look` is asked every 30 ms beside it until it says `true`.
fn while_watched<R>(mut look: impl FnMut() -> bool + Send, work: impl FnOnce() -> R) -> R {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    // (also when `work` ends by a panic: the scope would wait for ever)
    struct Over<'a>(&'a AtomicBool, std::thread::Thread);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(true, Relaxed);
            self.1.unpark();
        }
    }
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        let h = s.spawn(|| {
            while !over.load(Relaxed) && !look() {
                std::thread::park_timeout(std::time::Duration::from_millis(30));
            }
        });
        let _over = Over(&over, h.thread().clone());
        work()
    })
}

/// Files of the archive that cannot be read for want of a password, as its list says (empty — it says nothing).
pub fn locked_files(arc: &Path) -> std::collections::HashSet<String> {
    crate::arckey::locked(arc).filter(|_| crate::arckey::key(arc).is_none()).map(|l| (*l).clone()).unwrap_or_default()
}

/// The same after a failure: a RAR is listed by Teka itself, so 7-Zip is asked now.
pub fn locked_after_all(arc: &Path) -> std::collections::HashSet<String> {
    if is_rar(arc) && seven::exe().is_some() {
        let _ = seven::items(arc);
    }
    locked_files(arc)
}

/// Whether a password opens an archive that 7-Zip reads.
pub fn try_seven(arc: &Path, text: &str, odd: Option<&str>, stop: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    seven::try_key(arc, text, odd, stop)
}

/// Whether Teka can open such an archive at all if it has the password.
pub fn takes_password(arc: &Path) -> bool {
    is_zip(arc) || seven_available()
}

/// Size of a file inside an archive — from the listing.
pub fn size_of(arc: &Path, inner: &str) -> Option<u64> {
    cached(arc).ok()?.iter().rfind(|r| r.0 == inner).map(|r| r.2)
}

/// How many items have this very name (a .tar keeps the older versions of a file).
pub fn times(arc: &Path, inner: &str) -> usize {
    cached(arc).map_or(1, |r| r.iter().filter(|x| x.0 == inner && !x.1).count())
}

/// Runs another archiver; “Cancel” ends it. `far` gets what it writes to its output.
/// `say` — what it reads from its input: a password.
fn run_watched(mut c: std::process::Command, say: Option<String>, p: Option<&crate::copier::Progress>, stop: Option<&std::sync::atomic::AtomicBool>, mut far: impl FnMut(&[u8]) + Send) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    use std::sync::atomic::Ordering::Relaxed;
    let mut child = c.stdin(if say.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    tell(&mut child, say);
    if p.is_none() && stop.is_none() {
        return child.wait_with_output();
    }
    p.inspect(|p| p.no_pause.store(true, Relaxed));
    let (mut o, mut e) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    std::thread::scope(|s| {
        let out = s.spawn(move || {
            let (mut all, mut b) = (Vec::new(), [0u8; 4096]);
            while let Ok(n) = o.read(&mut b) {
                if n == 0 {
                    break;
                }
                far(&b[..n]);
                all.extend_from_slice(&b[..n]);
            }
            all
        });
        let err = s.spawn(move || {
            let mut all = Vec::new();
            let _ = e.read_to_end(&mut all);
            all
        });
        let status = loop {
            if p.is_some_and(|p| p.cancel.load(Relaxed)) || stop.is_some_and(|s| s.load(Relaxed)) {
                let _ = child.kill();
                break child.wait()?;
            }
            match child.try_wait()? {
                Some(s) => break s,
                None => std::thread::sleep(std::time::Duration::from_millis(30)),
            }
        };
        Ok(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
    })
}

/// Gives a program its password; its input is closed after that.
fn tell(child: &mut std::process::Child, say: Option<String>) {
    if let (Some(mut i), Some(s)) = (child.stdin.take(), say) {
        let _ = i.write_all(s.as_bytes());
    }
}

/// The UnRAR program that WinRAR installs: it reads what the Windows library cannot (old solid RARs).
mod unrar {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn run(args: &[&str], arc: &Path, names: &[String], dest: Option<&Path>, p: Option<&crate::copier::Progress>) -> Option<Vec<u8>> {
        let exe: PathBuf = super::archivers().into_iter().find(|a| a.0 == "WinRAR")?.1.with_file_name("UnRAR.exe");
        if !crate::system::may_start(&exe) {
            return None;
        }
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
        c.creation_flags(0x0800_0000);
        let out = super::run_watched(c, None, p, None, |_| {}).ok()?;
        out.status.success().then_some(out.stdout)
    }

    pub fn read(arc: &Path, inner: &str) -> Option<Vec<u8>> {
        if inner.starts_with('@') {
            return None; // “@name” for UnRAR — a file with the list of names
        }
        run(&["p"], arc, &[inner.to_string()], None, None)
    }

    /// Everything or the selected items — with full paths into `dest`.
    pub fn extract(arc: &Path, names: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> bool {
        if names.iter().any(|n| n.starts_with('@')) {
            return false;
        }
        // -or: of two items with one name both are kept
        run(&["x", "-y", "-or"], arc, names, Some(dest), p).is_some()
    }
}

/// All items of a ZIP: (path with “/”, is it a folder, size, time).
fn zip_items(zip: &Path) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    let mut a = open(zip)?;
    let mut v = Vec::new();
    for (i, name) in crate::zipnames::of_archive(&mut a)?.into_iter().enumerate() {
        let (Ok(f), Some(name)) = (a.by_index_raw(i), name) else { continue };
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

/// Everything is extracted into a hidden folder beside first and put in place when it is whole: “Cancel”, an error or an end of
/// Teka in the middle leave no half of a file under its real name (0.58), and old files get into the Recycle Bin (0.56.2).
fn extract_to(arc: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering::Relaxed;
    let rows = cached(arc)?;
    // what the names will be: relative to the folder of the selection
    let picked = Picked::new(selected);
    let (mut known, mut bytes, mut count) = (HashSet::new(), 0, 0);
    for r in rows.iter() {
        let Some(rel) = picked.rel(&r.0).filter(|_| !r.1) else { continue };
        known.insert(same_file_key(&for_windows(&rel)));
        bytes += r.2;
        count += 1;
    }
    let p = crate::copier::Progress::begin(crate::copier::Kind::Extract, arc.display().to_string(), dest.display().to_string());
    p.total.store(bytes, Relaxed);
    p.files_total.store(count, Relaxed);
    p.current.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let made = !dest.exists();
    let res = Stage::new(dest).and_then(|stage| {
        extract_new(arc, selected, &stage.0, Some(&p))?;
        if p.cancel.load(Relaxed) {
            return Err(crate::i18n::t("Скасовано").into());
        }
        // always: a name on the drive may be another one than in the list also without doubles (“C:/a” is “C_\a”, 7-Zip has its
        // own ways), and from here on everything replaces
        new_names(&stage.0, "", dest, &known)?;
        if crate::propwin::is_blocked(arc) {
            from_internet(&stage.0);
        }
        p.end();
        crate::copier::settle(&stage.0, dest)
    });
    if res.is_err() {
        if made {
            let _ = std::fs::remove_dir(dest); // only an empty one
        }
        p.end();
    }
    res
}

/// What comes out of an archive from the internet is from there too: Windows and Office look at this mark before they run a program
/// or macros.
fn from_internet(p: &Path) {
    if p.is_dir() {
        crate::model::kids(p).unwrap_or_default().iter().for_each(|e| from_internet(&e.path()));
    } else {
        crate::virtdrop::mark(p);
    }
}

/// The hidden folder for extracting; it goes away with the value. It is written down, so that after a sudden end of Teka the
/// next start removes it.
struct Stage(PathBuf);

const STAGE: &str = ".teka-new-";

fn stages() -> PathBuf {
    crate::config::data_dir().join("teka-stage.txt")
}

impl Stage {
    fn new(dest: &Path) -> Result<Self, String> {
        let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let d = dest.join(format!("{STAGE}{}-{ms}", std::process::id()));
        if !cfg!(test) {
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(stages()).and_then(|mut f| writeln!(f, "{}", d.display()));
        }
        std::fs::create_dir_all(&d).map_err(|e| crate::model::io_err(&e))?;
        let _ = win::set_attrs(&d, 0x2);
        Ok(Stage(d))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_ok() && !cfg!(test) {
            forget_stages(|d| d == self.0);
        }
    }
}

/// Take the folders that are gone out of the list.
fn forget_stages(gone: impl Fn(&Path) -> bool) {
    let Ok(s) = std::fs::read_to_string(stages()) else { return };
    let left: Vec<&str> = s.lines().filter(|l| !l.is_empty() && !gone(Path::new(l))).collect();
    let _ = if left.is_empty() { std::fs::remove_file(stages()) } else { std::fs::write(stages(), left.join("\n") + "\n") };
}

/// Whether a line of the list is a folder of ours whose Teka is no longer running.
fn left_over(d: &Path) -> bool {
    let id = d.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(STAGE)).and_then(|n| n.split_once('-'));
    d.is_absolute() && id.is_some_and(|(pid, ms)| ms.parse::<u128>().is_ok() && pid.parse::<u32>().is_ok_and(|p| !is_running(p)))
}

/// Teka ends (its windows are hidden already): what has been extracted so far is removed. What does not manage it in time is
/// removed at the next start (`clean_stages`).
pub fn stop_extracting() {
    let t = std::time::Instant::now();
    while let Some(p) = crate::copier::current().filter(|p| p.kind == crate::copier::Kind::Extract) {
        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        if t.elapsed().as_secs() >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// At the start: remove what an interrupted extracting has left. Only copies out of an archive are in there.
pub fn clean_stages() {
    forget_stages(|d| left_over(d) && (std::fs::remove_dir_all(d).is_ok() || win::gone(d)));
}

/// What has got a new name while extracting (“a (2).txt”, not one of `known`) must not take the place of a file of the user,
/// in a subfolder neither: the question was not about it.
fn new_names(stage: &Path, inside: &str, dest: &Path, known: &std::collections::HashSet<String>) -> Result<(), String> {
    let kids = crate::model::kids(&stage.join(inside))?;
    let at = |n: &str| if inside.is_empty() { n.to_string() } else { format!("{inside}/{n}") };
    let mut taken = known.clone();
    taken.extend(kids.iter().map(|e| same_file_key(&at(&e.file_name().to_string_lossy()))));
    for e in kids {
        let rel = at(&e.file_name().to_string_lossy());
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            new_names(stage, &rel, dest, known)?;
            continue;
        }
        let there = |r: &str| std::fs::symlink_metadata(dest.join(r)).is_ok();
        if known.contains(&same_file_key(&rel)) || !there(&rel) {
            continue;
        }
        let mut free = free_name(&rel, &taken);
        while there(&free) {
            taken.insert(same_file_key(&free));
            free = free_name(&rel, &taken);
        }
        taken.insert(same_file_key(&free));
        std::fs::rename(e.path(), stage.join(&free)).map_err(|e| crate::model::io_err(&e))?;
    }
    Ok(())
}

/// `extract` into a place where nothing is replaced.
fn extract_new(arc: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Option<Undo>, String> {
    if is_zip(arc) {
        zip_extract(arc, selected, dest, p)
    } else if seven::exe().is_some() {
        seven::extract(arc, selected, dest, p)
    } else {
        std::fs::create_dir_all(dest).map_err(|e| crate::model::io_err(&e))?;
        let stopped = || p.is_some_and(|p| p.cancel.load(std::sync::atomic::Ordering::Relaxed));
        let tops = match beside(arc, selected, dest, p) {
            Err(e) if is_rar(arc) && e != crate::libarc::locked() && !stopped() => unrar_extract(arc, selected, dest, p)?.ok_or(e)?,
            r => r?,
        };
        Ok((!tops.is_empty()).then_some(Undo::Recycle(tops)))
    }
}

/// Extract with the library of Windows into a folder beside, then move: after an error in the middle nothing half-made stays
/// (UnRAR then extracted the same files again, as copies).
fn beside(arc: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Vec<PathBuf>, String> {
    let stage = dest.join(format!(".teka-arc-{}", std::process::id()));
    std::fs::create_dir_all(&stage).map_err(|e| crate::model::io_err(&e))?;
    let res = crate::libarc::extract(arc, selected, &stage, p).and_then(|_| seven::place(&stage, &[], dest));
    let _ = std::fs::remove_dir_all(&stage);
    res
}

/// Extract with UnRAR: into a temporary folder inside `dest`, then move. `None` — there is no UnRAR.
fn unrar_extract(arc: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Option<Vec<PathBuf>>, String> {
    let stage = dest.join(format!(".teka-rar-{}", std::process::id()));
    std::fs::create_dir_all(&stage).map_err(|e| crate::model::io_err(&e))?;
    let res = if unrar::extract(arc, selected, &stage, p) { seven::place(&stage, selected, dest).map(Some) } else { Ok(None) };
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

fn zip_extract(zip: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Option<Undo>, String> {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = std::fs::File::open(zip).map_err(|e| crate::model::io_err(&e))?;
    let len = f.metadata().map_err(|e| crate::model::io_err(&e))?.len();
    let shared = Shared { f: std::sync::Arc::new(f), pos: 0, len };
    let source = match crate::ziplist::index(zip) {
        Some(ix) => Source::Own(ix, shared, crate::arckey::key(zip)),
        None => Source::Lib(zip::ZipArchive::new(shared).map_err(io)?),
    };
    let doubles = source.doubles();
    let hidden: HashSet<usize> = doubles.iter().map(|d| d.0).collect();
    let picked = Picked::new(selected);
    let mut tops: Vec<PathBuf> = Vec::new();
    let (mut seen_tops, mut dirs) = (HashSet::new(), HashSet::new());
    // two names that are one file for Windows (“README.txt”, “readme.txt”) are both extracted, the second as “readme (2).txt”:
    // until 0.58 only the last one was, without a word
    let mut taken: HashSet<String> = HashSet::new();
    let mut jobs: Vec<(usize, PathBuf)> = Vec::new();
    let mut found: HashSet<String> = HashSet::new();
    for (i, name) in source.names()?.into_iter().enumerate().filter(|x| !hidden.contains(&x.0)) {
        let Some(name) = name else { continue };
        let Some(rel) = picked.rel(&name) else { continue };
        if !selected.is_empty() {
            // the chosen item this one belongs to: `rel` begins with its last part
            let from = name.trim_end_matches('/').len() - rel.len();
            found.insert(name[..from + rel.find('/').unwrap_or(rel.len())].to_string());
        }
        let (name, rel) = (for_windows(&name), for_windows(&rel));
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
            let out = if taken.insert(same_file_key(&rel)) {
                out
            } else {
                let free = free_name(&rel, &taken);
                taken.insert(same_file_key(&free));
                dest.join(free.replace('/', "\\"))
            };
            jobs.push((i, out));
        }
    }
    // “done” with nothing extracted is the worst answer
    if let Some(s) = selected.iter().map(|s| s.trim_end_matches('/')).find(|s| !found.contains(*s)) {
        return Err(crate::tr!("«{}»: {}", s, crate::model::io_err(&std::io::ErrorKind::NotFound.into())));
    }
    let next = AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let work = |mut a: Source| {
        while let Some((i, out)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Err(e) = zip_one(&mut a, *i, out, p) {
                failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                next.store(jobs.len(), Ordering::Relaxed);
                break;
            }
        }
    };
    // several threads — only when both disks do it well (not a hard disk or a USB stick)
    let n = win::copy_threads_auto(zip, dest).min(jobs.len());
    if let Some(p) = p {
        p.threads.store(n.max(1) as u64, Ordering::Relaxed);
    }
    std::thread::scope(|s| {
        for _ in 1..n {
            s.spawn(|| work(source.clone()));
        }
        work(source.clone());
    });
    let stopped = || p.is_some_and(|p| p.cancel.load(Ordering::Relaxed));
    if stopped() {
        return Err(crate::i18n::t("Скасовано").into());
    }
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    // exactly the same name twice: the last one has got it, the others stand beside
    for (n, name, _) in doubles.into_iter().filter(|d| d.2) {
        let Some(rel) = picked.rel(&name).map(|r| for_windows(&r)).filter(|_| safe_name(&for_windows(&name))) else { continue };
        let free = free_name(&rel, &taken);
        taken.insert(same_file_key(&free));
        let out = dest.join(free.replace('/', "\\"));
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| crate::model::io_err(&e))?;
        }
        zip_one(&mut source.clone(), n, &out, p)?;
        if stopped() {
            return Err(crate::i18n::t("Скасовано").into());
        }
        if !free.contains('/') {
            tops.push(out);
        }
    }
    Ok((!tops.is_empty()).then_some(Undo::Recycle(tops)))
}

/// A path from an archive that stays inside the destination folder.
fn safe_name(name: &str) -> bool {
    use std::path::Component::*;
    !name.contains('\0') && Path::new(name).components().all(|c| matches!(c, Normal(_) | CurDir))
}

/// `std::io::copy` that counts, waits during a pause and stops at “Cancel”.
fn copy_seen(from: &mut dyn Read, to: &mut std::fs::File, p: Option<&crate::copier::Progress>) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut b = vec![0u8; 256 << 10];
    // checks need time to press “Cancel”: ms for every block
    #[cfg(debug_assertions)]
    let slow = std::env::var("TEKA_TEST_UNPACK").ok().and_then(|v| v.parse().ok()).map(std::time::Duration::from_millis);
    loop {
        #[cfg(debug_assertions)]
        if let Some(t) = slow {
            std::thread::sleep(t);
        }
        if let Some(p) = p {
            p.wait_if_paused();
            if p.cancel.load(Relaxed) {
                return Err(std::io::Error::from_raw_os_error(1223)); // “Cancelled”
            }
        }
        let n = match from.read(&mut b) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&b[..n])?;
        if let Some(p) = p {
            p.done.fetch_add(n as u64, Relaxed);
        }
    }
}

/// Where the files of a ZIP come from while it is extracted: by our own list, or by `zip` if the list is unusual.
#[derive(Clone)]
enum Source {
    Own(std::sync::Arc<crate::ziplist::Index>, Shared, Option<std::sync::Arc<crate::arckey::Key>>),
    Lib(zip::ZipArchive<Shared>),
}

impl Source {
    /// By the numbers of the items; “/” at the end of a folder.
    fn names(&self) -> Result<Vec<Option<String>>, String> {
        match self {
            Source::Own(ix, ..) => Ok(ix.items.iter().map(|x| Some(if x.dir { format!("{}/", x.name) } else { x.name.clone() })).collect()),
            Source::Lib(a) => crate::zipnames::of_archive(&mut a.clone()),
        }
    }

    fn doubles(&self) -> Vec<(usize, String, bool)> {
        match self {
            Source::Own(ix, ..) => crate::ziplist::doubles(ix).into_iter().map(|d| (d.0, d.1.to_string(), d.2)).collect(),
            Source::Lib(_) => Vec::new(),
        }
    }
}

fn zip_one(a: &mut Source, i: usize, out: &Path, p: Option<&crate::copier::Progress>) -> Result<(), String> {
    match a {
        Source::Own(ix, f, key) => {
            let it = &ix.items[i];
            let mut r = crate::ziplist::unpack(f.clone(), it, key.as_ref().map(|k| &k.zip[..])).map_err(|e| crate::tr!("«{}»: {}", it.name, e))?;
            put(&mut r, it.time, out, p)
        }
        Source::Lib(a) => {
            let mut f = a.by_index(i).map_err(io)?;
            let time = to_time(f.last_modified());
            put(&mut f, time, out, p)
        }
    }
}

/// Write a file out of an archive; what is not whole does not stay.
fn put(from: &mut dyn Read, time: Option<SystemTime>, out: &Path, p: Option<&crate::copier::Progress>) -> Result<(), String> {
    let fail = |e: std::io::Error| crate::tr!("«{}»: {}", out.display(), crate::model::io_err(&e));
    // never over a file that is there: whatever stands in the way was moved aside before (`extract_to`)
    let mut o = std::fs::File::create_new(out).map_err(fail)?;
    let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(p) = p {
        p.active.lock().unwrap_or_else(|e| e.into_inner()).push(name.clone());
    }
    let res = copy_seen(from, &mut o, p);
    if let Some(p) = p {
        let mut act = p.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = act.iter().position(|x| *x == name) {
            act.remove(k);
        }
        p.files_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    if let Err(e) = res {
        // a file read only partly would look like the real one
        drop(o);
        let _ = std::fs::remove_file(out);
        return Err(fail(e));
    }
    drop(o);
    let _ = win::set_times(out, time, None);
    Ok(())
}

/// Extract one file into a temporary folder and return its path (for opening).
pub fn extract_temp(zip: &Path, inner: &str) -> Result<PathBuf, String> {
    let dir = temp_dir("teka-arc").join(format!(
        "{}",
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|e| crate::model::io_err(&e))?;
    // the folder is new, and the progress on the screen may belong to a copy in the queue
    extract_new(zip, &[inner.to_string()], &dir, None)?;
    let name = inner.rsplit('/').next().unwrap_or(inner);
    let p = dir.join(for_windows(name));
    if crate::propwin::is_blocked(zip) {
        from_internet(&p);
    }
    Ok(p)
}

/// A copy that will be thrown away is only for reading: a program says so and offers another place for what has been changed. Until
/// 0.59 the work went away with the copy when Teka was closed.
pub fn for_reading(p: &Path) {
    if let Ok(m) = std::fs::metadata(p).filter_file() {
        let mut r = m.permissions();
        r.set_readonly(true);
        let _ = std::fs::set_permissions(p, r);
    }
}

trait OnlyFile {
    fn filter_file(self) -> Self;
}

impl OnlyFile for std::io::Result<std::fs::Metadata> {
    fn filter_file(self) -> Self {
        self.and_then(|m| if m.is_file() { Ok(m) } else { Err(std::io::ErrorKind::IsADirectory.into()) })
    }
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
    // under its name only when it is whole
    let tmp = out.with_file_name(format!("{}.teka-new", out.file_name().unwrap_or_default().to_string_lossy()));
    let res = zip_create(files, &tmp).and_then(|_| crate::win::rename_new(&tmp, out).map_err(|e| crate::tr!("«{}»: {}", out.display(), crate::model::io_err(&e))));
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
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
        // (a whole drive has no name to begin with)
        let base = src.parent().unwrap_or(src);
        // the numbers of the folders we are in: a link to one of them would never end
        let above: Vec<_> = src.ancestors().skip(1).filter_map(win::file_id).collect();
        let mut stack = vec![(src.clone(), std::rc::Rc::new(above))];
        while let Some((p, links)) = stack.pop() {
            if p == out {
                continue;
            }
            let rel = p.strip_prefix(base).map_err(io)?.to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                use std::os::windows::fs::MetadataExt;
                let m = std::fs::symlink_metadata(&p).ok().filter(|m| m.file_type().is_symlink());
                // “My Music” in “Documents”: hidden links of Windows for programs of Windows XP, nobody may look into them. Any other
                // folder that cannot be read is an error and not left out
                let old_link = m.as_ref().is_some_and(|m| m.file_attributes() & 6 == 6);
                let id = win::file_id(&p);
                if m.is_some() {
                    match id {
                        Some(i) if links.contains(&i) => continue,
                        None if !old_link => return Err(crate::tr!("«{}»: {}", p.display(), crate::i18n::t("Не вдалося прочитати теку"))),
                        _ => {}
                    }
                }
                let links = std::rc::Rc::new(links.iter().copied().chain(id).collect::<Vec<_>>());
                let kids = match crate::model::kids(&p) {
                    Ok(k) => k,
                    Err(_) if old_link => continue,
                    Err(e) => return Err(e),
                };
                let mut kids: Vec<PathBuf> = kids.into_iter().map(|e| e.path()).collect();
                kids.sort();
                if !rel.is_empty() {
                    items.push((p, format!("{rel}/"), true, false));
                }
                stack.extend(kids.into_iter().rev().map(|k| (k, links.clone())));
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
                    let mut l = line.lock().unwrap_or_else(|e| e.into_inner());
                    // no more than two files a thread wait in memory
                    while !l.stop && l.next < small.len() && l.next >= l.written + threads * 2 {
                        l = turn.wait(l).unwrap_or_else(|e| e.into_inner());
                    }
                    if l.stop || l.next >= small.len() {
                        return;
                    }
                    l.next += 1;
                    l.next - 1
                };
                let (p, name, ..) = &items[small[k]];
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| zip_in_memory(p, name, one_reader.as_ref()))).unwrap_or_else(|_| Err(p.display().to_string()));
                line.lock().unwrap_or_else(|e| e.into_inner()).ready.insert(k, r);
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
                        let mut l = line.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            match l.ready.remove(&k) {
                                Some(r) => break r,
                                None => l = turn.wait(l).unwrap_or_else(|e| e.into_inner()),
                            }
                        }
                    }?;
                    let mut a = zip::ZipArchive::new(std::io::Cursor::new(one)).map_err(io)?;
                    w.raw_copy_file(a.by_index_raw(0).map_err(io)?).map_err(io)?;
                    k += 1;
                    line.lock().unwrap_or_else(|e| e.into_inner()).written = k;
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
        line.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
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
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::OnceLock;
    use std::time::SystemTime;

    use crate::jobs::Undo;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Path to 7z.exe: the usual installation folders, then PATH (including the NanaZip alias in WindowsApps).
    pub fn exe() -> Option<&'static Path> {
        static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
        EXE.get_or_init(|| {
            let mut cands: Vec<PathBuf> = Vec::new();
            for pf in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
                if let Some(d) = std::env::var_os(pf) {
                    cands.push(PathBuf::from(&d).join("7-Zip").join("7z.exe"));
                    cands.push(PathBuf::from(&d).join("NanaZip").join("7z.exe"));
                }
            }
            cands.extend(std::env::var_os("PATH").iter().flat_map(std::env::split_paths).filter(|d| d.is_absolute()).map(|d| d.join("7z.exe")));
            // a program alias (WindowsApps) is a reparse point: `is_file()` may be false, hence `symlink_metadata`
            cands.into_iter().find(|p| std::fs::symlink_metadata(p).is_ok() && crate::system::may_start(p))
        })
        .as_deref()
    }

    /// The password for 7-Zip goes through its input (in the encoding of `-scc`). With an empty `-p` it asks nobody and refuses at once.
    fn password(c: &mut Command, arc: &Path) -> Option<String> {
        with_password(c, crate::arckey::key(arc).map(|k| k.text.clone()))
    }

    fn with_password(c: &mut Command, key: Option<String>) -> Option<String> {
        if key.is_none() {
            c.arg("-p");
        }
        key.map(|k| k + "\n")
    }

    /// Whether this password opens the archive: a file of it is unpacked into nothing.
    pub fn try_key(arc: &Path, text: &str, odd: Option<&str>, stop: &AtomicBool) -> Result<(), String> {
        let exe = exe().ok_or(crate::i18n::t("Не знайдено 7z.exe — встановіть 7-Zip або NanaZip"))?;
        let ask = |args: &[std::ffi::OsString], names: &[String]| {
            let mut c = Command::new(exe);
            c.args(args).creation_flags(CREATE_NO_WINDOW);
            let say = with_password(&mut c, Some(text.to_string()));
            c.args([os("--"), os(arc)]).args(names);
            let out = super::run_watched(c, say, None, Some(stop), |_| {}).map_err(|e| format!("7z.exe: {}", crate::model::io_err(&e)))?;
            let all = String::from_utf8_lossy(&out.stdout).into_owned() + &*String::from_utf8_lossy(&out.stderr);
            if out.status.success() {
                Ok(all)
            } else if stop.load(Relaxed) {
                Err(crate::i18n::t("Скасовано").to_string())
            } else if all.contains("Wrong password") {
                Err(crate::arckey::wrong())
            } else {
                Err(crate::i18n::t("Архів пошкоджено").to_string())
            }
        };
        let list = ask(&[os("l"), os("-slt"), os("-sccUTF-8")], &[])?;
        // the first locked file: in a solid archive all before a file is unpacked too
        let (mut name, mut first, mut size) = (String::new(), None, 0u64);
        for l in list.split_once("\n----------").map_or("", |x| x.1).lines().map(|l| l.trim_end_matches('\r')) {
            if let Some(n) = l.strip_prefix("Path = ") {
                (name, size) = (n.to_string(), 0);
            } else if let Some(n) = l.strip_prefix("Size = ") {
                size = n.parse().unwrap_or(0);
            } else if l == "Encrypted = +" && first.is_none() && size > 0 && odd.is_none_or(|o| super::clean_name(&name) == o) {
                first = Some(name.clone());
            }
        }
        match first {
            Some(n) => ask(&[os("t"), os("-ssc"), os("-spd"), os("-sccUTF-8")], &[n]).map(drop),
            None => Ok(()),
        }
    }

    fn run(args: &[std::ffi::OsString], cwd: Option<&Path>) -> Result<String, String> {
        run_seen(args, None, cwd, None)
    }

    /// `arc` — the archive that is read, if it may need a password; the arguments up to “--” come first.
    fn run_seen(args: &[std::ffi::OsString], arc: Option<&Path>, cwd: Option<&Path>, p: Option<&crate::copier::Progress>) -> Result<String, String> {
        let exe = exe().ok_or(crate::i18n::t("Не знайдено 7z.exe — встановіть 7-Zip або NanaZip"))?;
        let mut c = Command::new(exe);
        let (way, rest) = args.split_at(1);
        c.args(way).creation_flags(CREATE_NO_WINDOW);
        let say = arc.and_then(|a| password(&mut c, a));
        c.args(rest);
        if let Some(d) = cwd {
            c.current_dir(d);
        }
        // “ 42%” — how far it is (-bsp1)
        let mut tail = String::new();
        let far = |b: &[u8]| {
            use std::sync::atomic::Ordering::Relaxed;
            let Some(p) = p else { return };
            tail.push_str(&String::from_utf8_lossy(b));
            if let Some(i) = tail.rfind('%') {
                let digits: String = tail[..i].chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
                if let Ok(n) = digits.parse::<u64>() {
                    p.done_by_others((p.total.load(Relaxed) as f64 / 100.0 * n.min(100) as f64) as u64);
                }
                tail.drain(..=i);
            }
            if tail.len() > 4096 {
                tail.clear();
            }
        };
        let out = super::run_watched(c, say, p, None, far).map_err(|e| format!("7z.exe: {}", crate::model::io_err(&e)))?;
        if p.is_some_and(|p| p.cancel.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(crate::i18n::t("Скасовано").into());
        }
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
            if arc.is_some_and(|a| crate::arckey::key(a).is_some()) { crate::arckey::wrong() } else { crate::arckey::need() }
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
        let out = run_seen(&[os("l"), os("-slt"), os("-sccUTF-8"), os("--"), os(arc)], Some(arc), None, None)?;
        let rows = parse_list(&out);
        note_locked(arc, &out);
        let mut names = std::collections::HashMap::new();
        for r in &rows {
            // the item and the folders it is in
            for end in r.0.match_indices('/').map(|m| m.0).chain([r.0.len()]) {
                let (raw, clean) = (&r.0[..end], super::clean_name(&r.0[..end]));
                if raw != clean && !clean.is_empty() {
                    let v: &mut Vec<String> = names.entry(clean).or_default();
                    if !v.iter().any(|x| x == raw) {
                        v.push(raw.to_string());
                    }
                }
            }
        }
        let mut s = REAL.lock().unwrap_or_else(|e| e.into_inner());
        s.retain(|x| x.0 != arc);
        if !names.is_empty() {
            s.push((arc.to_path_buf(), names));
        }
        Ok(rows)
    }

    /// Archives with names such as “./a”: clean name → those in the archive (“./sub” and “sub” may both be there). 7z does not find “a” there, and says “ok”.
    static REAL: std::sync::Mutex<Vec<(PathBuf, std::collections::HashMap<String, Vec<String>>)>> = std::sync::Mutex::new(Vec::new());

    fn real(arc: &Path, names: &[String]) -> Vec<String> {
        let _ = super::cached(arc);
        let s = REAL.lock().unwrap_or_else(|e| e.into_inner());
        let map = s.iter().find(|x| x.0 == arc).map(|x| &x.1);
        let mut out = Vec::new();
        for n in names {
            let n = n.trim_end_matches('/');
            // the plain name too: a folder may stand under both
            out.extend(map.and_then(|m| m.get(n)).into_iter().flatten().map(|x| x.replace('/', "\\")));
            out.push(n.replace('/', "\\"));
        }
        out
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
        let mut c = Command::new(exe);
        c.args([os("e"), os("-so"), os("-ssc"), os("-spd"), os("-sccUTF-8")]).creation_flags(CREATE_NO_WINDOW);
        let say = password(&mut c, arc);
        let known = say.is_some();
        c.args([os("--"), os(arc)]).args(real(arc, &[inner.to_string()]));
        let out = super::run_watched(c, say, None, None, |_| {}).map_err(|e| format!("7z.exe: {}", crate::model::io_err(&e)))?;
        if !out.status.success() || out.stdout.is_empty() && super::size_of(arc, inner) != Some(0) {
            if String::from_utf8_lossy(&out.stderr).contains("Wrong password") {
                crate::arckey::doubt(arc, inner);
                return Err(if known { crate::arckey::wrong() } else { crate::arckey::need() });
            }
            return Err(crate::tr!("Не вдалося прочитати «{inner}» з архіву", inner));
        }
        // a file added to a .tar again: 7z gives all its versions one after another, the last one is the file
        let sizes: Vec<u64> = super::cached(arc).map(|r| r.iter().filter(|x| x.0 == inner && !x.1).map(|x| x.2).collect()).unwrap_or_default();
        let mut b = out.stdout;
        if sizes.len() > 1 && sizes.iter().sum::<u64>() == b.len() as u64 {
            b.drain(..b.len() - sizes[sizes.len() - 1] as usize);
        }
        Ok(b)
    }

    /// Runs `7z e -so` for these names; `work` reads its output. `None` — it did not end well, or `halt` has ended it.
    fn output_of<R>(arc: &Path, names: &[String], halt: Option<&AtomicBool>, work: impl FnOnce(&mut std::process::ChildStdout) -> Option<R>) -> Option<R> {
        let mut seen = std::collections::HashSet::new();
        let names: Vec<String> = real(arc, names).into_iter().filter(|n| seen.insert(n.clone())).collect();
        let names = Names::new(&names).ok()?;
        let mut c = Command::new(exe()?);
        c.args([os("e"), os("-so"), os("-ssc"), os("-spd"), os("-sccUTF-8")]);
        let say = password(&mut c, arc);
        let mut child = c
            .args(names.switch())
            .args([os("--"), os(arc)])
            .args(&names.0)
            .stdin(if say.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        super::tell(&mut child, say);
        let mut out = child.stdout.take()?;
        let child = std::sync::Mutex::new(child);
        let kill = || drop(child.lock().unwrap_or_else(|e| e.into_inner()).kill());
        let read = || {
            let r = work(&mut out);
            if r.is_none() {
                kill(); // it would wait for ever for somebody to read the rest
            }
            drop(out);
            r
        };
        let r = match halt {
            None => read(),
            Some(h) => super::while_watched(
                || {
                    let end = h.load(Relaxed);
                    if end {
                        kill();
                    }
                    end
                },
                read,
            ),
        };
        let ended = child.into_inner().unwrap_or_else(|e| e.into_inner()).wait().is_ok_and(|s| s.success());
        r.filter(|_| ended && !halt.is_some_and(|h| h.load(Relaxed)))
    }

    /// Several files in one pass: `7z e -so` gives them one after another in the order of the archive; where each one
    /// ends is known from the sizes. False — the sizes did not match.
    pub fn read_many(arc: &Path, files: &[(String, u64)], halt: Option<&AtomicBool>, on: &mut dyn FnMut(&str, Vec<u8>)) -> bool {
        use std::io::Read;
        let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        let last: std::collections::HashMap<&str, usize> = files.iter().enumerate().map(|(i, f)| (f.0.as_str(), i)).collect();
        // before anything is taken: a size in the list is only a promise
        if last.values().any(|&i| files[i].1 > super::PASS_FILE) {
            return false;
        }
        output_of(arc, &names, halt, |out| {
            for (i, (name, size)) in files.iter().enumerate() {
                if last.get(name.as_str()) != Some(&i) {
                    // an older version, however long
                    if std::io::copy(&mut out.by_ref().take(*size), &mut std::io::sink()).ok()? != *size {
                        return None;
                    }
                    continue;
                }
                let mut b = vec![0u8; *size as usize];
                out.read_exact(&mut b).ok()?;
                on(name, b);
            }
            (out.read(&mut [0u8; 1]).ok()? == 0).then_some(())
        })
        .is_some()
    }

    /// One file, whatever its size in the list (that of a .bz2 is not there); `None` — bigger than `PASS_FILE`, or not read.
    pub fn read_one(arc: &Path, inner: &str, halt: &AtomicBool) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut b = output_of(arc, &[inner.to_string()], Some(halt), |out| {
            let mut b = Vec::new();
            out.take(super::PASS_FILE + 1).read_to_end(&mut b).ok()?;
            (b.len() as u64 <= super::PASS_FILE).then_some(b)
        })?;
        let rows = super::cached(arc).ok()?;
        let sizes: Vec<u64> = rows.iter().filter(|x| x.0 == inner && !x.1).map(|x| x.2).collect();
        let last = *sizes.last()?;
        // all versions of the file came: the last one is the file. In an archive of one file the size may be unknown or only a part
        if sizes.len() > 1 {
            if sizes.iter().sum::<u64>() != b.len() as u64 {
                return None;
            }
            b.drain(..b.len() - last as usize);
        } else if rows.len() > 1 && last > 0 && last != b.len() as u64 {
            return None;
        }
        Some(b)
    }

    fn note_locked(arc: &Path, out: &str) {
        let (mut name, mut v) = ("", std::collections::HashSet::new());
        for l in out.split_once("\n----------").map_or("", |x| x.1).lines().map(|l| l.trim_end_matches('\r')) {
            if let Some(n) = l.strip_prefix("Path = ") {
                name = n;
            } else if l == "Encrypted = +" {
                v.insert(super::clean_name(name));
            }
        }
        crate::arckey::note(arc, v);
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
            // two chosen files of one name out of different folders; never over what is there
            let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut taken = std::collections::HashSet::new();
            let mut free = super::free_name(&name, &taken);
            while std::fs::symlink_metadata(dst.with_file_name(&free)).is_ok() {
                taken.insert(super::same_file_key(&free));
                free = super::free_name(&name, &taken);
            }
            std::fs::rename(src, dst.with_file_name(&free)).map_err(|e| crate::tr!("«{}»: {}", dst.display(), crate::model::io_err(&e)))
        }
    }

    /// Extract the selected items (inner paths with “/”; an empty list — everything) into `dest`. 7z keeps full
    /// paths, so first extract into a temporary folder inside `dest`, then move.
    pub fn extract(arc: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Option<Undo>, String> {
        std::fs::create_dir_all(dest).map_err(|e| crate::model::io_err(&e))?;
        let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let stage = dest.join(format!(".teka-7z-{ms}"));
        // -aot: of two items with one name both are kept, the earlier one gets a new name (in a .tar the later one is the newer
        // version; the folder is new, nothing else can be in the way). -ssc: “readme.txt” is not “README.txt”. -spd: “?” and “*”
        // in a name are not a pattern
        let mut args = vec![os("x"), os("-y"), os("-aot"), os("-ssc"), os("-spd"), os("-sccUTF-8"), {
            let mut o = os("-o");
            o.push(&stage);
            o
        }];
        if p.is_some() {
            args.push(os("-bsp1"));
        }
        let names = Names::new(&real(arc, selected))?;
        args.extend(names.switch());
        args.extend([os("--"), os(arc)]);
        args.extend(names.0.iter().cloned());
        let res = run_seen(&args, Some(arc), None, p).and_then(|_| place(&stage, selected, dest));
        let _ = std::fs::remove_dir_all(&stage);
        let created = res?;
        Ok((!created.is_empty()).then_some(Undo::Recycle(created)))
    }

    /// Move what was extracted from the temporary folder `stage` to `dest`; returns what was created.
    pub(super) fn place(stage: &Path, selected: &[String], dest: &Path) -> Result<Vec<PathBuf>, String> {
        let tops: Vec<PathBuf> = if selected.is_empty() {
            std::fs::read_dir(stage).map_err(|e| crate::model::io_err(&e))?.flatten().map(|e| e.path()).collect()
        } else {
            // what was not found is said: 7z itself answers “ok” then
            let selected: Vec<String> = selected.iter().map(|s| super::for_windows(s)).collect();
            if let Some(s) = selected.iter().find(|s| std::fs::symlink_metadata(stage.join(s.replace('/', "\\"))).is_err()) {
                return Err(crate::tr!("«{}»: {}", s, crate::model::io_err(&std::io::ErrorKind::NotFound.into())));
            }
            // with everything that lies beside the chosen items: only they were extracted, and what else is there are the ones that
            // got a new name (“a_1.txt”)
            let wanted: std::collections::HashSet<String> = selected.iter().map(|s| super::same_file_key(s)).collect();
            let mut at: Vec<&str> = selected.iter().map(|s| s.rsplit_once('/').map_or("", |x| x.0)).collect();
            at.sort_unstable();
            at.dedup();
            let mut tops = Vec::new();
            for d in at {
                for e in crate::model::kids(&stage.join(d.replace('/', "\\")))? {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let rel = if d.is_empty() { name } else { format!("{d}/{name}") };
                    // a folder that only leads to a chosen item in it
                    let way = e.file_type().is_ok_and(|t| t.is_dir()) && !wanted.contains(&super::same_file_key(&rel));
                    if !way {
                        tops.push(e.path());
                    }
                }
            }
            tops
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

    /// Names without the UTF-8 mark: the listing, the reading and the extracting see the same ones.
    #[test]
    fn names_without_a_mark() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-zipold-{}", std::process::id()));
        std::fs::create_dir_all(base.join("out")).unwrap();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for n in ["QQQQQQQQ/WWWWWWWW.txt", "QQQQQQQQ/plain.txt"] {
            w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(n.as_bytes()).unwrap();
        }
        let mut b = w.finish().unwrap().into_inner();
        // the bytes of the names are put in place afterwards, so there is no mark
        for (from, to) in [(b"QQQQQQQQ/", "Тека/"), (b"WWWWWWWW.", "файл.")] {
            for i in 0..b.len() - from.len() {
                if b[i..].starts_with(from) && b[i.saturating_sub(60)..i].windows(2).any(|w| w == b"PK") {
                    b[i..i + from.len()].copy_from_slice(to.as_bytes());
                }
            }
        }
        let z = base.join("old.zip");
        std::fs::write(&z, &b).unwrap();
        let mut names: Vec<String> = zip_items(&z).unwrap().into_iter().map(|x| x.0).collect();
        names.sort();
        assert_eq!(names, ["Тека/plain.txt", "Тека/файл.txt"]);
        let mut seen: Vec<String> = items(&z).unwrap().into_iter().map(|x| x.0).collect();
        seen.sort();
        assert_eq!(seen, names);
        assert_eq!(list(&z, "").unwrap().len(), 1);
        assert!(read_bytes(&z, "Тека/файл.txt").unwrap().ends_with(b".txt"));
        assert!(size_of(&z, "Тека/файл.txt").is_some());
        assert!(extract_temp(&z, "Тека/файл.txt").unwrap().is_file());
        assert!(extract(&z, &["Тека/файл.txt".into(), "Тека/немає.txt".into()], &base.join("none")).is_err(), "nothing is left out silently");
        extract(&z, &[], &base.join("out")).unwrap();
        assert!(base.join("out/Тека/файл.txt").is_file() && base.join("out/Тека/plain.txt").is_file());
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A ZIP written byte by byte: names in any encoding, with or without the mark of UTF-8, any method and length.
    struct Raw<'a> {
        name: &'a [u8],
        flags: u16,
        method: u16,
        data: &'a [u8],
        size: u32,
        crc: u32,
    }

    fn raw<'a>(name: &'a [u8], flags: u16, data: &'a [u8]) -> Raw<'a> {
        let mut h = crc32fast::Hasher::new();
        h.update(data);
        Raw { name, flags, method: 0, data, size: data.len() as u32, crc: h.finalize() }
    }

    fn write_raw(p: &Path, items: &[Raw]) {
        let (mut b, mut dir) = (Vec::new(), Vec::new());
        for x in items {
            let at = b.len() as u32;
            let mut head = Vec::new();
            for v in [20, x.flags, x.method, 0, 0x5A21] {
                head.extend(u16::to_le_bytes(v));
            }
            for v in [x.crc, x.data.len() as u32, x.size] {
                head.extend(v.to_le_bytes());
            }
            head.extend((x.name.len() as u16).to_le_bytes());
            head.extend([0, 0]);
            b.extend(b"PK\x03\x04");
            b.extend(&head);
            b.extend(x.name);
            b.extend(x.data);
            dir.extend(b"PK\x01\x02\x14\0");
            dir.extend(&head);
            dir.extend([0; 10]);
            dir.extend(at.to_le_bytes());
            dir.extend(x.name);
        }
        let (at, n) = (b.len() as u32, items.len() as u16);
        b.extend(&dir);
        b.extend(b"PK\x05\x06\0\0\0\0");
        b.extend(n.to_le_bytes());
        b.extend(n.to_le_bytes());
        b.extend((dir.len() as u32).to_le_bytes());
        b.extend(at.to_le_bytes());
        b.extend([0, 0]);
        std::fs::write(p, b).unwrap();
    }

    fn files_in(d: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() {
                out.extend(files_in(&e.path()).into_iter().map(|x| (format!("{n}/{}", x.0), x.1)));
            } else {
                out.push((n, std::fs::read_to_string(e.path()).unwrap_or_default()));
            }
        }
        out.sort();
        out
    }

    /// Old and odd archives: what the list shows is what is on the drive, and nothing goes away without a word.
    #[test]
    fn odd_zips() {
        const MARK: u16 = 1 << 11;
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-oddzip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // the list and the extracted files are the same; every file can be taken by itself
        let same = |n: &str, items: &[Raw]| {
            let z = base.join(format!("{n}.zip"));
            write_raw(&z, items);
            let mut list: Vec<String> = super::items(&z).unwrap().into_iter().filter(|x| !x.1).map(|x| x.0).collect();
            list.sort();
            extract(&z, &[], &base.join(n)).unwrap();
            let got = files_in(&base.join(n));
            assert_eq!(got.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), list, "{n}");
            for (k, (name, text)) in got.iter().enumerate() {
                assert_eq!(String::from_utf8(read_bytes(&z, name).unwrap()).unwrap(), *text, "{n}: {name}");
                let one = base.join(format!("{n}-{k}"));
                extract(&z, &[name.clone()], &one).unwrap();
                assert_eq!(files_in(&one), [(name.rsplit('/').next().unwrap().to_string(), text.clone())], "{n}");
            }
            got
        };
        // “сад.jpg”, “сад/рок.txt” in CP866 are also right UTF-8 (“ᠤ.jpg”)
        let got = same("cp866", &[raw(b"\xe1\xa0\xa4.jpg", 0, b"garden"), raw(b"\xe1\xa0\xa4/\xe0\xae\xaa.txt", 0, b"rock")]);
        if crate::zipnames::choose([&b"\xe1\xa0\xa4.jpg"[..]].into_iter(), crate::zipnames::Pages::here()) == crate::zipnames::How::Page(866) {
            assert_eq!(got.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["сад.jpg", "сад/рок.txt"]);
        }
        // marked as UTF-8, and is not
        same("bad-mark", &[raw(b"\x84\xae\xa3\xae\xa2\xa8\xe0.txt", MARK, b"one"), raw("Лист.txt".as_bytes(), MARK, b"two")]);
        // the same name twice, once with the mark: both stay
        let z = base.join("twice.zip");
        let n = "Звіт за рік.txt".as_bytes();
        for (k, (a, b)) in [(0, MARK), (MARK, 0), (0, 0), (MARK, MARK)].into_iter().enumerate() {
            write_raw(&z, &[raw(n, a, b"first"), raw(n, b, b"the second")]);
            let to = base.join(format!("twice-{k}"));
            extract(&z, &[], &to).unwrap();
            let mut got: Vec<String> = files_in(&to).into_iter().map(|x| x.1).collect();
            got.sort();
            assert_eq!(got, ["first", "the second"], "{k}");
        }
        // what cannot be unpacked is said, and nothing is left behind
        let good = raw(b"good.txt", 0, b"good");
        for (n, bad, want) in [
            ("locked", Raw { flags: 1, ..raw(b"x.txt", 0, b"secret") }, "Потрібен пароль до архіву"),
            ("bzip2", Raw { method: 12, ..raw(b"x.txt", 0, b"packed") }, "Цей вид архіву не підтримується"),
            ("sum", Raw { crc: 1, ..raw(b"x.txt", 0, b"damaged") }, "x.txt"),
            ("short", Raw { size: 100, ..raw(b"x.txt", 0, b"cut") }, "x.txt"),
            ("long", Raw { size: 2, ..raw(b"x.txt", 0, b"longer") }, "x.txt"),
            ("deflate", Raw { method: 8, ..raw(b"x.txt", 0, b"\xff\xff\xff\xff") }, "x.txt"),
        ] {
            let z = base.join(format!("{n}.zip"));
            write_raw(&z, &[Raw { ..good }, bad]);
            let to = base.join(format!("to-{n}"));
            std::fs::create_dir_all(&to).unwrap();
            std::fs::write(to.join("good.txt"), "MINE").unwrap();
            let e = extract(&z, &[], &to).unwrap_err();
            assert!(e.contains(want), "{n}: {e}");
            assert_eq!(files_in(&to), [("good.txt".to_string(), "MINE".to_string())], "{n}");
            assert!(read_bytes(&z, "x.txt").is_err(), "{n}");
            assert_eq!(read_bytes(&z, "good.txt").unwrap(), b"good", "{n}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Names that Windows would turn into something else, links that go round, and a copy for reading.
    #[test]
    fn traps_of_windows() {
        for (a, b) in [("nul.txt", "_nul.txt"), ("x/COM1", "x/_COM1"), ("console.txt", "console.txt"), ("end.", "end_"), ("end. ", "end._"), ("..", ".."), ("a/../b", "a/../b"), (".hid", ".hid"), ("LPT¹.log", "_LPT¹.log")] {
            assert_eq!(for_windows(a), b, "{a}");
        }
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-traps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("sub/1.txt"), "one").unwrap();
        std::fs::write(b.join("2.txt"), "two").unwrap();
        crate::win::junction(&a, &a.join("sub\\up")).unwrap(); // to the folder it lies in
        crate::win::junction(&b, &a.join("to-b")).unwrap();
        crate::win::junction(&a, &b.join("to-a")).unwrap(); // two that lead to each other
        let z = base.join("z.zip");
        create(&[a.clone()], &z).unwrap();
        let mut names: Vec<String> = super::items(&z).unwrap().into_iter().filter(|x| !x.1).map(|x| x.0).collect();
        names.sort();
        assert!(names.contains(&"a/sub/1.txt".to_string()) && names.contains(&"a/to-b/2.txt".to_string()) && names.len() < 8, "{names:?}");
        assert!(!base.join("z.zip.teka-new").exists());
        // the mark “from the internet” goes along; the copy for a program is only for reading, and can still be removed
        crate::propwin::block(&z).unwrap();
        let p = extract_temp(&z, "a/sub/1.txt").unwrap();
        assert!(crate::propwin::is_blocked(&p));
        for_reading(&p);
        assert!(std::fs::write(&p, "changed").is_err());
        let d = p.parent().unwrap().to_path_buf();
        std::fs::remove_dir_all(&d).unwrap();
        extract(&z, &["a/sub/1.txt".into()], &base.join("out")).unwrap();
        assert!(crate::propwin::is_blocked(&base.join("out/1.txt")));
        for j in ["a/sub/up", "a/to-b", "b/to-a"] {
            std::fs::remove_dir(base.join(j)).unwrap();
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn clean_names() {
        for (a, b) in [("./a/b.txt", "a/b.txt"), (".", ""), ("./", ""), ("/a//b/", "a/b"), ("a/./b", "a/b"), (".\\a", "a"), ("..a/.b", "..a/.b"), ("a/../b", "a/../b")] {
            assert_eq!(clean_name(a), b, "{a}");
        }
        let row = |n: &str| (n.to_string(), false, 1, None);
        let left: Vec<String> = clean_rows(["./", "./a", "../x", "a/../../x", "C:/x", "C:", "/b"].map(row).into()).into_iter().map(|r| r.0).collect();
        assert_eq!(left, ["a", "b"]);
        let taken = ["a.txt", "a (2).txt"].map(same_file_key).into();
        assert_eq!((free_name("a.txt", &taken), free_name("d.x/.hid", &taken), free_name("d.x/f", &taken)), ("a (3).txt".into(), "d.x/.hid (2)".into(), "d.x/f (2)".into()));
    }

    /// Archives packed with “./” before every name, by every reader there is; two files of one name.
    #[test]
    fn dots_and_doubles() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-dots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let text = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let mut w = zip::ZipWriter::new(std::fs::File::create(base.join("d.zip")).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        w.add_directory("./", o).unwrap();
        for (n, t) in [("./a.txt", "a"), ("./sub/b.txt", "b"), ("./README.txt", "big"), ("./readme.txt", "small"), ("./same1.txt", "first"), ("./same2.txt", "second")] {
            w.start_file(n, o).unwrap();
            w.write_all(t.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let mut b = std::fs::read(base.join("d.zip")).unwrap();
        for i in 0..b.len() - 9 {
            if b[i..].starts_with(b"same1.txt") {
                b[i + 4] = b'2';
            }
        }
        std::fs::write(base.join("d.zip"), &b).unwrap();
        let z = base.join("d.zip");
        let top: Vec<String> = list(&z, "").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(top, ["README.txt", "a.txt", "readme.txt", "same2.txt", "sub"]);
        assert_eq!(read_bytes(&z, "sub/b.txt").unwrap(), b"b");
        extract(&z, &[], &base.join("all")).unwrap();
        let all = base.join("all");
        assert_eq!((text(&all.join("README.txt")), text(&all.join("readme (2).txt"))), ("big".into(), "small".into()));
        assert_eq!((text(&all.join("same2.txt")), text(&all.join("same2 (2).txt"))), ("second".into(), "first".into()));
        assert_eq!(std::fs::read_dir(&all).unwrap().count(), 6);
        extract(&z, &["sub".into()], &base.join("one")).unwrap();
        assert_eq!(text(&base.join("one/sub/b.txt")), "b");
        // the files of the user are not touched by names given while extracting
        let mine = base.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        for n in ["readme (2).txt", "readme_1.txt", "README_1.txt", "same2 (2).txt"] {
            std::fs::write(mine.join(n), "MINE").unwrap();
        }
        extract(&z, &[], &mine).unwrap();
        assert_eq!((text(&mine.join("readme (2).txt")), text(&mine.join("readme_1.txt")), text(&mine.join("same2 (2).txt"))), ("MINE".into(), "MINE".into(), "MINE".into()));
        let bodies = |d: &Path| std::fs::read_dir(d).unwrap().flatten().map(|e| text(&e.path())).collect::<Vec<_>>();
        for want in ["big", "small", "first", "second"] {
            assert_eq!(bodies(&mine).iter().filter(|x| *x == want).count(), 1, "{want}");
        }
        // a name that Windows cannot have becomes another one: it is not in the list, and nobody was asked about it
        let odd = base.join("odd.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&odd).unwrap());
        for n in ["C:/a.txt", "12:30.txt", "plain.txt"] {
            w.start_file(n, o).unwrap();
            w.write_all(n.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let to = base.join("odd-to");
        std::fs::create_dir_all(to.join("C_")).unwrap();
        std::fs::write(to.join("C_").join("a.txt"), "MINE").unwrap();
        extract(&odd, &[], &to).unwrap();
        assert_eq!((text(&to.join("C_/a.txt")), text(&to.join("C_/a (2).txt")), text(&to.join("12_30.txt"))), ("MINE".into(), "C:/a.txt".into(), "12:30.txt".into()));
        // in a subfolder too, although the folder itself may be replaced; and two such files among the chosen ones
        let tar = PathBuf::from(std::env::var("WINDIR").unwrap_or_default()).join("System32\\tar.exe");
        let nest = base.join("nest");
        for d in ["1/docs", "2/docs"] {
            std::fs::create_dir_all(nest.join(d)).unwrap();
        }
        std::fs::write(nest.join("1/docs/README.txt"), "big").unwrap();
        std::fs::write(nest.join("2/docs/readme.txt"), "small").unwrap();
        std::fs::write(nest.join("1/README.txt"), "BIG").unwrap();
        std::fs::write(nest.join("2/readme.txt"), "SMALL").unwrap();
        for n in ["n.zip", "n.7z", "n.tar"] {
            let arc = base.join(n);
            let ok = crate::win::quiet(&tar).args(["-a", "-cf"]).arg(&arc).arg("-C").arg(nest.join("1")).args(["docs", "README.txt", "-C"]).arg(nest.join("2")).args(["docs", "readme.txt"]).status().is_ok_and(|s| s.success());
            if !ok || !is_archive(&arc) {
                continue;
            }
            let to = base.join(format!("{n}-to"));
            std::fs::create_dir_all(to.join("docs")).unwrap();
            for m in ["readme (2).txt", "readme_1.txt", "README (2).txt", "README_1.txt"] {
                std::fs::write(to.join("docs").join(m), format!("MINE {}", m.to_lowercase())).unwrap();
            }
            extract(&arc, &[], &to).unwrap();
            assert_eq!((text(&to.join("docs/readme (2).txt")), text(&to.join("docs/readme_1.txt"))), ("MINE readme (2).txt".into(), "MINE readme_1.txt".into()), "{n}");
            let inside = bodies(&to.join("docs"));
            assert!(inside.iter().any(|x| x == "big") && inside.iter().any(|x| x == "small"), "{n}: {inside:?}");
            let to = base.join(format!("{n}-chosen"));
            extract(&arc, &["README.txt".into(), "readme.txt".into(), "docs/README.txt".into()], &to).unwrap();
            let got = bodies(&to);
            assert!(["BIG", "SMALL", "big"].iter().all(|w| got.iter().any(|x| x == w)) && !to.join("docs").exists(), "{n}: {got:?}");
        }
        // tar and 7z made by the tar of Windows
        for n in ["d.tar", "d.tgz", "d.7z"] {
            if n == "d.tgz" && seven_available() {
                continue; // 7z shows the .tar inside
            }
            let arc = base.join(n);
            let made = crate::win::quiet(&tar).args(["-a", "-cf"]).arg(&arc).arg("-C").arg(&all).arg(".").status().is_ok_and(|s| s.success());
            if !made || !is_archive(&arc) {
                continue;
            }
            let top: Vec<String> = list(&arc, "").unwrap().into_iter().map(|e| e.name).collect();
            assert!(top.iter().any(|x| x == "sub") && !top.iter().any(|x| x == "."), "{n}: {top:?}");
            assert_eq!(read_bytes(&arc, "sub/b.txt").unwrap(), b"b", "{n}");
            extract(&arc, &["sub".into()], &base.join(format!("{n}-one"))).unwrap();
            assert_eq!(text(&base.join(format!("{n}-one/sub/b.txt"))), "b", "{n}");
            extract(&arc, &[], &base.join(format!("{n}-all"))).unwrap();
            assert_eq!(text(&base.join(format!("{n}-all/a.txt"))), "a", "{n}");
            assert!(extract(&arc, &["none.txt".into()], &base.join("none")).is_err(), "{n}");
        }
        // an error in the middle leaves nothing behind
        let whole = std::fs::read(base.join("d.tar")).unwrap_or_default();
        if !seven_available() && whole.len() > 2048 {
            // the header of a later item is damaged
            let last = (0..whole.len() / 512).rev().map(|i| i * 512).find(|&i| whole[i..].get(257..262) == Some(b"ustar")).unwrap();
            let mut bad = whole.clone();
            bad[last..last + 100].fill(0xEE);
            std::fs::write(base.join("bad.tar"), &bad).unwrap();
            let to = base.join("bad-out");
            if extract(&base.join("bad.tar"), &[], &to).is_err() {
                assert_eq!(std::fs::read_dir(&to).map_or(0, |r| r.count()), 0);
            }
        }
        assert!(std::fs::read_dir(&base).unwrap().flatten().filter(|e| e.path().is_dir()).all(|d| !std::fs::read_dir(d.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".teka"))), "no folder of Teka stays");
        // a file added again to a .tar: the newer version is the file
        let two = base.join("two.tar");
        let run = |how: &str| crate::win::quiet(&tar).arg(how).arg(&two).arg("-C").arg(&base).arg("v.txt").status().is_ok_and(|s| s.success());
        std::fs::write(base.join("v.txt"), "old").unwrap();
        let ok = run("-cf");
        std::fs::write(base.join("v.txt"), "newer").unwrap();
        if ok && run("-rf") && is_archive(&two) {
            assert_eq!(read_bytes(&two, "v.txt").unwrap(), b"newer");
            let to = base.join("two-out");
            std::fs::create_dir_all(&to).unwrap();
            for n in ["v_1.txt", "v (2).txt"] {
                std::fs::write(to.join(n), "MINE").unwrap();
            }
            extract(&two, &["v.txt".into()], &to).unwrap();
            assert_eq!((text(&to.join("v.txt")), text(&to.join("v_1.txt")), text(&to.join("v (2).txt"))), ("newer".into(), "MINE".into(), "MINE".into()));
            extract(&two, &[], &base.join("two-all")).unwrap();
            assert_eq!(text(&base.join("two-all/v.txt")), "newer");
        }
        let _ = std::fs::remove_dir_all(&base);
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

    /// Real ZIP archives, read only: `TEKA_ZIPS=<file with paths>` writes the names, sizes and checksums of all that `zip` reads into
    /// `<file>.out`; `TEKA_PACK=<folder>` packs a folder into `<folder>.zip`. Another program compares (`zipjudge.py`): after a new
    /// version of the crate.
    #[test]
    #[ignore]
    fn real_zips() {
        use std::io::Write;
        let crc = |r: &mut dyn Read| {
            let (mut h, mut n, mut b) = (flate2::Crc::new(), 0u64, vec![0u8; 1 << 20]);
            loop {
                match r.read(&mut b) {
                    Ok(0) => return format!("{n} {:08x}", h.sum()),
                    Ok(k) => { h.update(&b[..k]); n += k as u64; }
                    Err(_) => return "error".into(),
                }
            }
        };
        if let Ok(list) = std::env::var("TEKA_ZIPS") {
            let mut out = std::io::BufWriter::new(std::fs::File::create(format!("{list}.out")).unwrap());
            for p in std::fs::read_to_string(&list).unwrap().lines() {
                writeln!(out, "== {p}").unwrap();
                let Some(ix) = crate::ziplist::index(Path::new(p)) else { writeln!(out, "cannot").unwrap(); continue };
                for (i, it) in ix.items.iter().enumerate() {
                    let sum = match crate::ziplist::unpack(std::io::BufReader::with_capacity(256 << 10, std::fs::File::open(p).unwrap()), it, None) { Ok(mut f) => crc(&mut f), Err(_) => "error".into() };
                    writeln!(out, "{i} {sum} {}", it.name).unwrap();
                }
            }
        }
        if let Ok(d) = std::env::var("TEKA_PACK") {
            zip_create(&[PathBuf::from(&d)], Path::new(&format!("{d}.zip"))).unwrap();
        }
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
        assert!(crate::libarc::read_many(&z, &g, None, &mut |x, b| {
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
        // two names that are one file for Windows: both stay
        let twice = base.join("twice.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&twice).unwrap());
        for (n, b) in [("A.txt", "перший"), ("a.txt", "останній"), ("../evil.txt", "ні")] {
            w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let o2 = base.join("o2");
        extract(&twice, &[], &o2).unwrap();
        assert_eq!(std::fs::read_to_string(o2.join("A.txt")).unwrap(), "перший");
        assert_eq!(std::fs::read_to_string(o2.join("a (2).txt")).unwrap(), "останній");
        assert!(!base.join("evil.txt").exists() && std::fs::read_dir(&o2).unwrap().count() == 2);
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
