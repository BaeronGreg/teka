//! Reading RAR, 7z, TAR and other archives by means of Windows itself (0.46): `archiveint.dll` is libarchive, used
//! by the built-in `tar.exe` and Explorer. The name and the functions are those of libarchive; there is no
//! documentation for third-party programs, so everything is loaded dynamically, and if there is no library or
//! function — the archive is opened through 7z.exe or does not open as a folder (`supports`).
//!
//! A foreign archive is parsed by a separate process (`Teka.exe --arc …`, `serve`): a damaged or malicious file can
//! crash the library, and then only that process ends, not Teka with open tabs and copying.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Arc = *mut c_void;
type Ent = *mut c_void;

#[derive(Clone, Copy)]
struct Api {
    new: unsafe extern "C" fn() -> Arc,
    free: unsafe extern "C" fn(Arc) -> c_int,
    filters: unsafe extern "C" fn(Arc) -> c_int,
    tar: unsafe extern "C" fn(Arc) -> c_int,
    cab: unsafe extern "C" fn(Arc) -> c_int,
    seven: unsafe extern "C" fn(Arc) -> c_int,
    rar: unsafe extern "C" fn(Arc) -> c_int,
    rar5: unsafe extern "C" fn(Arc) -> c_int,
    raw: unsafe extern "C" fn(Arc) -> c_int,
    /// Format of the current item (`ARCHIVE_FORMAT_RAW` = 0x90000).
    format: unsafe extern "C" fn(Arc) -> c_int,
    open: unsafe extern "C" fn(Arc, *const u16, usize) -> c_int,
    next: unsafe extern "C" fn(Arc, *mut Ent) -> c_int,
    data: unsafe extern "C" fn(Arc, *mut c_void, usize) -> isize,
    name_w: unsafe extern "C" fn(Ent) -> *const u16,
    name_u: unsafe extern "C" fn(Ent) -> *const c_char,
    size: unsafe extern "C" fn(Ent) -> i64,
    has_size: unsafe extern "C" fn(Ent) -> c_int,
    /// `time_t`: 64 bits in 64-bit Windows.
    mtime: unsafe extern "C" fn(Ent) -> i64,
    kind: unsafe extern "C" fn(Ent) -> u16,
    locked: unsafe extern "C" fn(Ent) -> c_int,
    error: unsafe extern "C" fn(Arc) -> *const c_char,
    version: unsafe extern "C" fn() -> *const c_char,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
        // only System32: a library with this name next to the archive or the exe will not be picked up
        let h = LoadLibraryExW(crate::win::wide("archiveint.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if h.is_null() {
            return None;
        }
        macro_rules! f {
            ($n:literal) => {
                std::mem::transmute(GetProcAddress(h, concat!($n, "\0").as_ptr())?)
            };
        }
        Some(Api {
            new: f!("archive_read_new"),
            free: f!("archive_read_free"),
            filters: f!("archive_read_support_filter_all"),
            tar: f!("archive_read_support_format_tar"),
            cab: f!("archive_read_support_format_cab"),
            seven: f!("archive_read_support_format_7zip"),
            rar: f!("archive_read_support_format_rar"),
            rar5: f!("archive_read_support_format_rar5"),
            raw: f!("archive_read_support_format_raw"),
            format: f!("archive_format"),
            open: f!("archive_read_open_filename_w"),
            next: f!("archive_read_next_header"),
            data: f!("archive_read_data"),
            name_w: f!("archive_entry_pathname_w"),
            name_u: f!("archive_entry_pathname_utf8"),
            size: f!("archive_entry_size"),
            has_size: f!("archive_entry_size_is_set"),
            mtime: f!("archive_entry_mtime"),
            kind: f!("archive_entry_filetype"),
            locked: f!("archive_entry_is_encrypted"),
            error: f!("archive_error_string"),
            version: f!("archive_version_details"),
        })
    })
    .as_ref()
}

/// A single compressed file (not an archive with a listing): “report.txt.gz”.
const SINGLE: &[&str] = &["gz", "bz2", "xz", "zst", "lzma"];

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Whether the Windows library can read this file. In older Windows 10 it is built without LZMA or Zstandard.
pub fn supports(p: &Path) -> bool {
    let Some(a) = api() else { return false };
    let ver = unsafe { CStr::from_ptr((a.version)()) }.to_string_lossy().into_owned();
    match ext(p).as_str() {
        "tar" | "gz" | "tgz" | "cab" => true,
        "bz2" | "tbz" | "tbz2" => ver.contains("bz2lib"),
        "7z" | "xz" | "txz" | "lzma" => ver.contains("liblzma"),
        "zst" => ver.contains("libzstd"),
        // the library does not assemble multi-volume RARs — an archiver opens them
        "rar" if multivolume(p) => false,
        // RAR5 — since libarchive 3.4
        "rar" => {
            let v: Vec<u32> = ver.split("libarchive ").nth(1).unwrap_or("").split(|c: char| !c.is_ascii_digit()).take(2).filter_map(|x| x.parse().ok()).collect();
            v.as_slice() >= [3, 4].as_slice()
        }
        _ => false,
    }
}

/// “movie.part1.rar”, “movie.part02.rar”.
fn multivolume(p: &Path) -> bool {
    let s = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    s.rsplit_once(".part").is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

type Row = (String, bool, u64, Option<SystemTime>);

/// A reader process that waits for further requests (0.46.3): starting a new `Teka.exe` for every archive cost ~75
/// ms — more than a 7z listing itself. The protection is the same: the library does not run inside Teka.
struct Helper {
    child: std::process::Child,
    tx: std::process::ChildStdin,
    rx: std::io::BufReader<std::process::ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Free reader processes (no more than two; busy ones meanwhile are separate).
static IDLE: std::sync::Mutex<Vec<Helper>> = std::sync::Mutex::new(Vec::new());
/// How long a reader process waits without work before it ends.
const IDLE_EXIT: Duration = Duration::from_secs(600);

fn spawn() -> std::io::Result<Helper> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .args(["--arc", "pool", crate::i18n::code()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let tx = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let rx = std::io::BufReader::new(child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?);
    Ok(Helper { child, tx, rx })
}

/// Extensions of archives the library reads (without checking its version — for `warm`).
pub fn maybe(ext: &str) -> bool {
    matches!(ext, "7z" | "rar" | "tar" | "gz" | "tgz" | "cab" | "bz2" | "tbz" | "tbz2" | "xz" | "txz" | "lzma" | "zst")
}

/// Start a reader process ahead of time — the folder has an archive that may be opened now.
pub fn warm() {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if cfg!(test) || !IDLE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() || BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        if let Ok(h) = spawn() {
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            if idle.is_empty() {
                idle.push(h);
            }
        }
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// A request and a response: the length (u32) and the strings `op`, `language`, `archive`, `folder`, the names
/// separated by “\n” (divided by a zero); the response — a success byte, the length (u64) and the data. Byte 2 is an
/// intermediate part (`part`), another response follows it.
fn exchange(h: &mut Helper, req: &[u8], part: &mut dyn FnMut(&[u8])) -> std::io::Result<(u8, Vec<u8>)> {
    talk(&mut h.tx, &mut h.rx, req, part)
}

fn talk(tx: &mut std::process::ChildStdin, rx: &mut std::io::BufReader<std::process::ChildStdout>, req: &[u8], part: &mut dyn FnMut(&[u8])) -> std::io::Result<(u8, Vec<u8>)> {
    use std::io::{Read, Write};
    tx.write_all(&(req.len() as u32).to_le_bytes())?;
    tx.write_all(req)?;
    tx.flush()?;
    loop {
        let mut head = [0u8; 9];
        rx.read_exact(&mut head)?;
        let mut data = vec![0u8; u64::from_le_bytes(head[1..].try_into().unwrap()) as usize];
        rx.read_exact(&mut data)?;
        if head[0] != 2 {
            return Ok((head[0], data));
        }
        part(&data);
    }
}

/// Response of a reader process: data or the error text.
fn ask(op: &str, arc: &Path, dest: &Path, names: &[String]) -> Result<Vec<u8>, String> {
    ask_with(op, arc, dest, names, &mut |_| {}, None)
}

/// `exchange`; when `stop` is set, the process is ended, wherever it is.
fn watched(h: &mut Helper, req: &[u8], part: &mut dyn FnMut(&[u8]), stop: Option<&std::sync::atomic::AtomicBool>) -> std::io::Result<(u8, Vec<u8>)> {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let Some(stop) = stop else { return exchange(h, req, part) };
    let Helper { child, tx, rx } = h;
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(Relaxed) {
                if stop.load(Relaxed) {
                    let _ = child.kill();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let r = talk(tx, rx, req, part);
        over.store(true, Relaxed);
        r
    })
}

fn ask_with(op: &str, arc: &Path, dest: &Path, names: &[String], part: &mut dyn FnMut(&[u8]), stop: Option<&std::sync::atomic::AtomicBool>) -> Result<Vec<u8>, String> {
    let err = |e: std::io::Error| crate::tr!("Не вдалося прочитати архів: {e}", crate::model::io_err(&e));
    let req = [op, crate::i18n::code(), &arc.to_string_lossy(), &dest.to_string_lossy(), &names.join("\n")].join("\0");
    // a free process could have ended by itself (long without work) — then once more with a fresh one
    let pooled = IDLE.lock().unwrap_or_else(|e| e.into_inner()).pop();
    let reused = pooled.is_some();
    let mut h = match pooled {
        Some(h) => h,
        None => spawn().map_err(err)?,
    };
    let res = match watched(&mut h, req.as_bytes(), part, stop) {
        Err(_) if reused && !stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) => {
            h = spawn().map_err(err)?;
            watched(&mut h, req.as_bytes(), part, stop)
        }
        r => r,
    };
    match res {
        Ok((ok, data)) => {
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            if idle.len() < 2 {
                idle.push(h);
            }
            drop(idle);
            if ok == 0 { Ok(data) } else { Err(String::from_utf8_lossy(&data).into_owned()) }
        }
        // the process crashed on this archive
        Err(_) => Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into()),
    }
}

/// A separate process: `Teka.exe --arc pool <language>`, requests come to stdin (`exchange`) until Teka closes the
/// channel or IDLE_EXIT without work.
pub fn serve(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let [op, lang, ..] = args else { return 2 };
    if op != "pool" {
        return 2;
    }
    crate::i18n::set(lang);
    // a crash — silently: without the Windows window about a program error
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0x1 | 0x2) };
    static LAST: AtomicU64 = AtomicU64::new(0);
    static WORKING: AtomicBool = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        if !WORKING.load(Ordering::SeqCst) && t0.elapsed().as_secs() - LAST.load(Ordering::SeqCst) > IDLE_EXIT.as_secs() {
            std::process::exit(0);
        }
    });
    let (mut i, mut o) = (std::io::stdin().lock(), std::io::stdout().lock());
    loop {
        let mut n = [0u8; 4];
        if i.read_exact(&mut n).is_err() {
            return 0;
        }
        let mut req = vec![0u8; u32::from_le_bytes(n) as usize];
        if i.read_exact(&mut req).is_err() {
            return 0;
        }
        WORKING.store(true, Ordering::SeqCst);
        let req = String::from_utf8_lossy(&req).into_owned();
        let f: Vec<&str> = req.split('\0').collect();
        let [op, lang, arc, dest, names] = f[..] else { return 2 };
        crate::i18n::set(lang);
        let names: Vec<String> = names.lines().map(str::to_string).collect();
        let (arc, dest) = (Path::new(arc), Path::new(dest));
        let res = match op {
            "list" => {
                let mut part = |r: &[Row]| {
                    if let Ok(d) = serde_json::to_vec(r) {
                        let _ = o.write_all(&[2]).and_then(|_| o.write_all(&(d.len() as u64).to_le_bytes())).and_then(|_| o.write_all(&d)).and_then(|_| o.flush());
                    }
                };
                items_here_with(arc, &mut part).and_then(|v| serde_json::to_vec(&v).map_err(|e| crate::model::any_err(&e)))
            }
            // the files one by one as they come: the number in `names`, a zero, the content
            "many" => {
                let mut on = |i: usize, b: Vec<u8>| {
                    let mut d = i.to_string().into_bytes();
                    d.push(0);
                    d.extend(b);
                    let _ = o.write_all(&[2]).and_then(|_| o.write_all(&(d.len() as u64).to_le_bytes())).and_then(|_| o.write_all(&d)).and_then(|_| o.flush());
                };
                many_here(arc, &names, &mut on).map(|_| Vec::new())
            }
            "read" => read_here(arc, names.first().map(String::as_str).unwrap_or(""), names.get(1).and_then(|n| n.parse().ok()).unwrap_or(1)),
            // how far it is: the bytes written, the name of the file
            "extract" => extract_here(arc, &names, dest, &mut |n, name| {
                let _ = o.write_all(&[2]).and_then(|_| o.write_all(&(8 + name.len() as u64).to_le_bytes())).and_then(|_| o.write_all(&n.to_le_bytes())).and_then(|_| o.write_all(name.as_bytes())).and_then(|_| o.flush());
            }).and_then(|v| serde_json::to_vec(&v).map_err(|e| crate::model::any_err(&e))),
            _ => return 2,
        };
        let (ok, data) = match res {
            Ok(d) => (0u8, d),
            Err(e) => (1u8, e.into_bytes()),
        };
        let done = o.write_all(&[ok]).and_then(|_| o.write_all(&(data.len() as u64).to_le_bytes())).and_then(|_| o.write_all(&data)).and_then(|_| o.flush());
        if done.is_err() {
            return 2;
        }
        LAST.store(t0.elapsed().as_secs(), Ordering::SeqCst);
        WORKING.store(false, Ordering::SeqCst);
    }
}

/// All items: (path with “/”, is it a folder, size, time).
#[cfg(test)]
pub fn items(arc: &Path) -> Result<Vec<Row>, String> {
    items_with(arc, &mut |_| {})
}

/// How often a long listing shows what has been found so far.
const PART_EVERY: Duration = Duration::from_millis(250);

/// All items; a long listing — also in portions through `part` (new items).
pub fn items_with(arc: &Path, part: &mut dyn FnMut(Vec<Row>)) -> Result<Vec<Row>, String> {
    if cfg!(test) {
        return items_here_with(arc, &mut |r| part(r.to_vec()));
    }
    let mut on = |b: &[u8]| {
        if let Ok(r) = serde_json::from_slice(b) {
            part(r)
        }
    };
    serde_json::from_slice(&ask_with("list", arc, Path::new("."), &[], &mut on, None)?).map_err(|e| crate::model::any_err(&e))
}

/// One file of an archive into memory.
pub fn read(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    // a file added to a .tar again stands there several times, the last one is the file
    let times = super::archive::times(arc, inner);
    if cfg!(test) {
        return read_here(arc, inner, times);
    }
    ask("read", arc, Path::new("."), &[inner.to_string(), times.to_string()])
}

/// Several files in one pass (`archive::ahead`); false — not everything was read.
pub fn read_many(arc: &Path, files: &[(String, u64)], stop: Option<&std::sync::atomic::AtomicBool>, on: &mut dyn FnMut(&str, Vec<u8>)) -> bool {
    let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
    if cfg!(test) {
        return many_here(arc, &names, &mut |i, b| on(&names[i], b)).is_ok();
    }
    let mut part = |d: &[u8]| {
        let Some(z) = d.iter().position(|&c| c == 0) else { return };
        if let Some(n) = std::str::from_utf8(&d[..z]).ok().and_then(|s| s.parse::<usize>().ok()).and_then(|i| names.get(i)) {
            on(n, d[z + 1..].to_vec());
        }
    };
    ask_with("many", arc, Path::new("."), &names, &mut part, stop).is_ok()
}

/// Extract the selected items (an empty list — everything) into `dest`; returns the created top-level items.
pub fn extract(arc: &Path, selected: &[String], dest: &Path, p: Option<&crate::copier::Progress>) -> Result<Vec<PathBuf>, String> {
    use std::sync::atomic::Ordering::Relaxed;
    if cfg!(test) {
        return extract_here(arc, selected, dest, &mut |n, _| {
            if let Some(p) = p {
                p.done.store(n, Relaxed);
            }
        });
    }
    let mut part = |d: &[u8]| {
        let Some((n, name)) = p.and(d.split_first_chunk::<8>()) else { return };
        let p = p.unwrap();
        p.done_by_others(u64::from_le_bytes(*n));
        *p.current.lock().unwrap_or_else(|e| e.into_inner()) = String::from_utf8_lossy(name).into_owned();
    };
    if let Some(p) = p {
        p.no_pause.store(true, Relaxed);
    }
    let r = ask_with("extract", arc, dest, selected, &mut part, p.map(|p| &p.cancel));
    if p.is_some_and(|p| p.cancel.load(Relaxed)) {
        return Err(crate::i18n::t("Скасовано").into());
    }
    serde_json::from_slice(&r?).map_err(|e| crate::model::any_err(&e))
}

/// An open archive; the items go in turn.
struct Reader {
    a: &'static Api,
    h: Arc,
    single: bool,
    stem: String,
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { (self.a.free)(self.h) };
    }
}

/// An item: the name with “/”, is it a folder, the size (if known), the time, whether it is password-protected.
struct Item {
    name: String,
    is_dir: bool,
    link: bool,
    size: Option<u64>,
    time: Option<SystemTime>,
    locked: bool,
}

impl Reader {
    fn open(arc: &Path) -> Result<Reader, String> {
        let a = api().ok_or(crate::i18n::t("Не знайдено 7z.exe — встановіть 7-Zip або NanaZip"))?;
        // first — an ordinary Windows error (no file, no access)
        std::fs::File::open(arc).map_err(|e| crate::model::io_err(&e))?;
        let single = SINGLE.contains(&ext(arc).as_str());
        unsafe {
            let h = (a.new)();
            if h.is_null() {
                return Err(crate::errtext::os(8));
            }
            let stem = arc.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let r = Reader { a, h, single, stem };
            (a.filters)(h);
            // only the formats that match the extension: otherwise the library took plain text named “.rar” for one
            // of its text formats
            match ext(arc).as_str() {
                "rar" => {
                    (a.rar)(h);
                    (a.rar5)(h);
                }
                "7z" => {
                    (a.seven)(h);
                }
                "cab" => {
                    (a.cab)(h);
                }
                _ => {
                    (a.tar)(h);
                }
            }
            if single {
                (a.raw)(h);
            }
            if (a.open)(h, crate::win::wide(arc).as_ptr(), 1 << 16) < WARN {
                return Err(r.fail());
            }
            Ok(r)
        }
    }

    fn fail(&self) -> String {
        let s = unsafe {
            let p = (self.a.error)(self.h);
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        let low = s.to_lowercase();
        if low.contains("encrypt") || low.contains("passphrase") || low.contains("password") {
            return locked();
        }
        // what the library says is English
        let known = if low.contains("unsupported") || low.contains("unrecognized") { crate::i18n::t("Цей вид архіву не підтримується") } else { crate::i18n::t("Архів пошкоджено") };
        crate::tr!("Не вдалося прочитати архів: {e}", known)
    }

    fn next(&mut self) -> Result<Option<Item>, String> {
        unsafe {
            let mut e: Ent = std::ptr::null_mut();
            loop {
                match (self.a.next)(self.h, &mut e) {
                    EOF => return Ok(None),
                    RETRY => continue,
                    r if r < WARN => return Err(self.fail()),
                    _ => break,
                }
            }
            let w = (self.a.name_w)(e);
            let mut name = if !w.is_null() {
                let n = (0..).take_while(|&i| *w.add(i) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(w, n))
            } else {
                let p = (self.a.name_u)(e);
                if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
            };
            // a file compressed without a listing is called “data” by libarchive, or by the name from the gzip in a
            // foreign encoding
            if (self.a.format)(self.h) & 0xFF_0000 == 0x9_0000 {
                name = self.stem.clone();
            }
            let slash = name.ends_with(['/', '\\']);
            let name = crate::archive::clean_name(&name);
            let kind = (self.a.kind)(e) & 0o170000;
            let t = (self.a.mtime)(e);
            Ok(Some(Item {
                is_dir: kind == 0o040000 || slash,
                link: kind == 0o120000,
                size: ((self.a.has_size)(e) != 0).then(|| (self.a.size)(e).max(0) as u64),
                time: (t > 0).then(|| UNIX_EPOCH + Duration::from_secs(t as u64)),
                locked: (self.a.locked)(e) > 0,
                name,
            }))
        }
    }

    /// Content of the current item — in parts through `f`.
    fn read(&mut self, mut f: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
        let mut buf = vec![0u8; 1 << 17];
        loop {
            let n = unsafe { (self.a.data)(self.h, buf.as_mut_ptr() as _, buf.len()) };
            match n {
                0 => return Ok(()),
                n if n > 0 => f(&buf[..n as usize])?,
                n if n as c_int == RETRY || n as c_int == WARN => {}
                _ => return Err(self.fail()),
            }
        }
    }
}

const EOF: c_int = 1;
const RETRY: c_int = -10;
const WARN: c_int = -20;

pub fn locked() -> String {
    crate::i18n::t("Архів захищено паролем — відкрийте його в архіваторі").into()
}

/// All items; a long listing (TGZ: the content is one stream, without a table of contents) is given in portions:
/// `part` gets new items at most once per PART_EVERY (0.46.3).
fn items_here_with(arc: &Path, part: &mut dyn FnMut(&[Row])) -> Result<Vec<Row>, String> {
    let mut r = Reader::open(arc)?;
    let mut v = Vec::new();
    let (mut sent, mut last) = (0, std::time::Instant::now());
    while let Some(it) = r.next()? {
        if last.elapsed() >= PART_EVERY && v.len() > sent {
            part(&v[sent..]);
            sent = v.len();
            last = std::time::Instant::now();
        }
        let mut size = it.size;
        if size.is_none() && r.single {
            // the size of a compressed file is not recorded anywhere — count it (big ones — without a size)
            let mut n = 0u64;
            let full = r.read(|b| {
                n += b.len() as u64;
                if n > 256 << 20 { Err(String::new()) } else { Ok(()) }
            });
            size = full.is_ok().then_some(n);
        }
        if !it.name.is_empty() && !it.link {
            v.push((it.name, it.is_dir, size.unwrap_or(0), it.time));
        }
    }
    Ok(v)
}

fn read_here(arc: &Path, inner: &str, times: usize) -> Result<Vec<u8>, String> {
    let mut r = Reader::open(arc)?;
    let mut left = times.max(1);
    while let Some(it) = r.next()? {
        if it.name == inner && !it.is_dir {
            left -= 1;
            if left > 0 {
                continue;
            }
            if it.locked {
                return Err(locked());
            }
            let mut v = Vec::new();
            r.read(|b| {
                v.extend_from_slice(b);
                Ok(())
            })?;
            return Ok(v);
        }
    }
    Err(crate::tr!("Не вдалося прочитати «{inner}» з архіву", inner))
}

fn many_here(arc: &Path, names: &[String], on: &mut dyn FnMut(usize, Vec<u8>)) -> Result<(), String> {
    // a name may stand there several times (versions in a .tar): each takes its turn
    let mut want: std::collections::HashMap<&str, std::collections::VecDeque<usize>> = Default::default();
    for (i, n) in names.iter().enumerate() {
        want.entry(n).or_default().push_back(i);
    }
    let mut r = Reader::open(arc)?;
    while !want.is_empty() {
        let Some(it) = r.next()? else { break };
        if it.is_dir {
            continue;
        }
        let Some(turns) = want.get_mut(it.name.as_str()) else { continue };
        let Some(i) = turns.pop_front() else { continue };
        if !turns.is_empty() {
            continue; // an older version
        }
        want.remove(it.name.as_str());
        if it.locked {
            return Err(locked());
        }
        let mut v = Vec::new();
        r.read(|b| {
            v.extend_from_slice(b);
            // (the length in the list is a promise, and often there is none)
            if v.len() as u64 > super::archive::PASS_FILE { Err(crate::i18n::t("Файл завеликий для перегляду.").into()) } else { Ok(()) }
        })?;
        on(i, v);
    }
    // not found is not read
    if want.is_empty() { Ok(()) } else { Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into()) }
}

fn extract_here(arc: &Path, selected: &[String], dest: &Path, far: &mut dyn FnMut(u64, &str)) -> Result<Vec<PathBuf>, String> {
    let (mut bytes, mut told) = (0u64, std::time::Instant::now());
    use std::io::Write;
    let picked = super::archive::Picked::new(selected);
    let mut r = Reader::open(arc)?;
    let mut tops: Vec<PathBuf> = Vec::new();
    // names that differ only in case are one file for Windows: both are kept. Exactly the same name again means a newer
    // version of the file (tar), the last one stays
    let mut taken: std::collections::HashMap<String, String> = Default::default();
    let mut found: std::collections::HashSet<String> = Default::default();
    while let Some(it) = r.next()? {
        if it.link {
            continue;
        }
        let Some(rel) = picked.rel(&it.name) else { continue };
        if !selected.is_empty() {
            found.insert(it.name[..it.name.len() - rel.len() + rel.find('/').unwrap_or(rel.len())].to_string());
        }
        let rel = super::archive::for_windows(&rel);
        if !safe(&rel) {
            continue;
        }
        // (what this extracting has written itself may be replaced by a newer version of the same item)
        let again = !it.is_dir && taken.get(&rel.to_lowercase()).is_some_and(|old| *old == it.name);
        let rel = match taken.get(&rel.to_lowercase()) {
            Some(old) if *old != it.name && !it.is_dir => super::archive::free_name(&rel, &taken.keys().cloned().collect()),
            _ => rel,
        };
        if !it.is_dir {
            taken.insert(rel.to_lowercase(), it.name.clone());
        }
        if it.locked {
            return Err(locked());
        }
        let out = dest.join(rel.replace('/', "\\"));
        let top = dest.join(rel.split('/').next().unwrap_or(&rel));
        if !top.exists() && !tops.contains(&top) {
            tops.push(top);
        }
        let io = |e: std::io::Error| crate::tr!("«{}»: {}", out.display(), crate::model::io_err(&e));
        if it.is_dir {
            std::fs::create_dir_all(&out).map_err(io)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(io)?;
        }
        // never over a file of the user: what stands in the way was moved aside before (`archive::extract_to`)
        let mut f = if again { std::fs::File::create(&out) } else { std::fs::File::create_new(&out) }.map_err(io)?;
        let res = r.read(|b| {
            bytes += b.len() as u64;
            if told.elapsed().as_millis() >= 100 {
                told = std::time::Instant::now();
                far(bytes, &rel);
            }
            f.write_all(b).map_err(io)
        });
        drop(f);
        if let Err(e) = res {
            // a file read only partly would look like the real one
            let _ = std::fs::remove_file(&out);
            return Err(e);
        }
        let _ = crate::win::set_times(&out, it.time, None);
    }
    match selected.iter().map(|s| s.trim_end_matches('/')).find(|s| !found.contains(*s)) {
        Some(s) => Err(crate::tr!("«{}»: {}", s, crate::model::io_err(&std::io::ErrorKind::NotFound.into()))),
        None => Ok(tops),
    }
}

/// A path from an archive does not lead outside the destination folder (“../”, “C:…”, NTFS streams).
fn safe(rel: &str) -> bool {
    !rel.is_empty() && !rel.starts_with('/') && !rel.contains(':') && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names() {
        assert!(safe("а/б.txt") && safe("..файл"));
        for bad in ["", "../x", "a/../b", "/x", "C:/x", "a//b", "x:потік", "./x"] {
            assert!(!safe(bad), "{bad}");
        }
    }

    /// Ready archives with Ukrainian names: listing, reading without extracting, extracting the selected items.
    #[test]
    fn list_read_extract() {
        let base = std::env::temp_dir().join(format!("teka-libarc-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let mut checked = 0;
        for name in ["names.tgz", "names.7z", "names5.rar", "names4.rar"] {
            let arc = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("test").join(name);
            if !supports(&arc) {
                continue; // an old Windows
            }
            let v = items(&arc).unwrap_or_else(|e| panic!("{name}: {e}"));
            let find = |n: &str| v.iter().find(|x| x.0 == n).map(|x| (x.1, x.2));
            assert_eq!(find("а.txt"), Some((false, 12)), "{name}: {v:?}");
            assert_eq!(find("Тека/глибше/б.txt"), Some((false, 12)), "{name}: {v:?}");
            assert_eq!(read(&arc, "Тека/глибше/б.txt").unwrap(), "другий".as_bytes(), "{name}");
            assert!(read(&arc, "немає.txt").is_err());
            let out = base.join(format!("{name}-out"));
            let tops = extract(&arc, &["Тека/глибше".into()], &out, None).unwrap();
            assert_eq!(tops, vec![out.join("глибше")]);
            assert_eq!(std::fs::read_to_string(out.join("глибше").join("б.txt")).unwrap(), "другий");
            assert!(!out.join("а.txt").exists());
            checked += 1;
        }
        assert!(checked > 0);
        std::fs::write(base.join("зламаний.7z"), "не архів").unwrap();
        assert!(items(&base.join("зламаний.7z")).is_err());
        std::fs::write(base.join("текст.rar"), "просто текст").unwrap();
        assert!(items(&base.join("текст.rar")).is_err());
        assert!(multivolume(Path::new(r"C:\a\фільм.part01.rar")) && !multivolume(Path::new(r"C:\a\part1.rar")) && !multivolume(Path::new("звіт.partial.rar")));
        // cleanup only: on the CI runner a scanner may still hold a file (os error 32)
        let _ = std::fs::remove_dir_all(&base);
    }
}
