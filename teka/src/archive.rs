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
            c.into_iter().find(|p| std::fs::symlink_metadata(p).is_ok()).map(|p| (*name, p))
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

fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn open(zip: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(zip).map_err(|e| crate::model::io_err(&e))?;
    zip::ZipArchive::new(f).map_err(|e| crate::tr!("Не вдалося прочитати архів: {e}", e))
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

/// Remove the temporary copies (0.46.2): on exit — our own (`own`), at start-up — those left by processes that no
/// longer exist. A file open in a program is not deleted — the next start removes it.
pub fn clean_temp(own: bool) {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    for kind in ["teka-arc", "teka-view"] {
        let base = std::env::temp_dir().join(kind);
        if own {
            let _ = std::fs::remove_dir_all(temp_dir(kind));
            continue;
        }
        for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
            let alive = e.file_name().to_string_lossy().parse::<u32>().is_ok_and(|pid| unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                let live = !h.is_null();
                if live {
                    windows_sys::Win32::Foundation::CloseHandle(h);
                }
                live
            });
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
    let hit = RECENT.lock().unwrap().iter().find(|x| x.0 == arc && x.1 == len && x.2 == time && x.3 == inner).map(|x| x.4.clone());
    if let Some(b) = hit {
        return Ok(b.to_vec());
    }
    let b = read_fresh(arc, inner)?;
    if b.len() <= 64 << 20 {
        let mut r = RECENT.lock().unwrap();
        r.retain(|x| !(x.0 == arc && x.3 == inner));
        r.push((arc.to_path_buf(), len, time, inner.to_string(), std::sync::Arc::new(b.clone())));
        while r.iter().map(|x| x.4.len()).sum::<usize>() > 256 << 20 {
            r.remove(0);
        }
    }
    Ok(b)
}

fn read_fresh(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    if is_zip(arc) {
        if let Some(b) = crate::ziplist::read(arc, inner)? {
            return Ok(b);
        }
        let mut a = open(arc)?;
        let mut f = a.by_name(inner).map_err(|e| format!("«{inner}»: {e}"))?;
        let mut v = Vec::with_capacity(f.size() as usize);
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

/// Where to extract the item `name`: a path relative to the folder of the selection; `None` — not selected.
pub fn rel_for(name: &str, selected: &[String]) -> Option<String> {
    let base = if selected.is_empty() {
        String::new()
    } else {
        let s = selected.iter().find(|s| name == **s || name.starts_with(&format!("{}/", s.trim_end_matches('/'))))?;
        s.rsplit_once('/').map(|(p, _)| format!("{p}/")).unwrap_or_default()
    };
    let rel = name.strip_prefix(&base).unwrap_or(name).trim_end_matches('/');
    (!rel.is_empty()).then(|| rel.to_string())
}

fn zip_extract(zip: &Path, selected: &[String], dest: &Path) -> Result<Option<Undo>, String> {
    let mut a = open(zip)?;
    let mut created_top: Vec<PathBuf> = Vec::new();
    for i in 0..a.len() {
        let mut f = a.by_index(i).map_err(io)?;
        let Some(safe) = f.enclosed_name() else { continue }; // protection from “../” in names
        let name = safe.to_string_lossy().replace('\\', "/");
        let Some(rel) = rel_for(&name, selected) else { continue };
        let out = dest.join(rel.replace('/', "\\"));
        let top = dest.join(rel.split('/').next().unwrap_or(&rel));
        if !top.exists() && !created_top.contains(&top) {
            created_top.push(top);
        }
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| crate::model::io_err(&e))?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| crate::model::io_err(&e))?;
        }
        let mut o = std::fs::File::create(&out).map_err(|e| format!("«{}»: {}", out.display(), crate::model::io_err(&e)))?;
        std::io::copy(&mut f, &mut o).map_err(io)?;
        drop(o);
        let mt = to_time(f.last_modified());
        let _ = win::set_times(&out, mt, None);
    }
    Ok((!created_top.is_empty()).then_some(Undo::Recycle(created_top)))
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
    let f = std::fs::File::create(out).map_err(|e| crate::model::io_err(&e))?;
    let mut w = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut buf = vec![0u8; 1 << 16];
    let res: Result<(), String> = (|| {
        for src in files {
            let base = src.parent().unwrap_or(Path::new(""));
            let mut stack = vec![src.clone()];
            while let Some(p) = stack.pop() {
                if p == out {
                    continue;
                }
                let rel = p.strip_prefix(base).map_err(io)?.to_string_lossy().replace('\\', "/");
                if p.is_dir() {
                    w.add_directory(format!("{rel}/"), opts).map_err(io)?;
                    let mut kids: Vec<PathBuf> = std::fs::read_dir(&p).map_err(|e| crate::model::io_err(&e))?.flatten().map(|e| e.path()).collect();
                    kids.sort();
                    stack.extend(kids.into_iter().rev());
                } else {
                    w.start_file(rel, opts).map_err(io)?;
                    let mut r = std::fs::File::open(&p).map_err(|e| format!("«{}»: {}", p.display(), crate::model::io_err(&e)))?;
                    loop {
                        let n = r.read(&mut buf).map_err(io)?;
                        if n == 0 {
                            break;
                        }
                        w.write_all(&buf[..n]).map_err(io)?;
                    }
                }
            }
        }
        w.finish().map_err(io)?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(out);
        return Err(e);
    }
    Ok(Some(Undo::Recycle(vec![out.to_path_buf()])))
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
            format!("7z: {}", msg.join("; "))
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

    /// Move `src` to `dst`; if the folder already exists — merge the content (files are replaced).
    fn move_merge(src: &Path, dst: &Path) -> Result<(), String> {
        if !dst.exists() {
            return std::fs::rename(src, dst).map_err(|e| format!("«{}»: {}", dst.display(), crate::model::io_err(&e)));
        }
        if src.is_dir() && dst.is_dir() {
            for e in std::fs::read_dir(src).map_err(|e| crate::model::io_err(&e))?.flatten() {
                move_merge(&e.path(), &dst.join(e.file_name()))?;
            }
            Ok(())
        } else {
            let _ = std::fs::remove_file(dst);
            std::fs::rename(src, dst).map_err(|e| format!("«{}»: {}", dst.display(), crate::model::io_err(&e)))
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
        }, os("--"), os(arc)];
        for s in selected {
            args.push(os(s.replace('/', "\\")));
        }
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
        let mut args = vec![os("a"), os("-sccUTF-8"), os("-y"), os("--"), os(out)];
        for f in files {
            args.push(os(f.strip_prefix(base).unwrap_or(f)));
        }
        if let Err(e) = run(&args, Some(base)) {
            let _ = std::fs::remove_file(out);
            return Err(e);
        }
        Ok(Some(Undo::Recycle(vec![out.to_path_buf()])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_list_extract() {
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
    fn seven_parse_and_roundtrip() {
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
