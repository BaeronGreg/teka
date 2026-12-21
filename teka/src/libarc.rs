//! Читання RAR, 7z, TAR та інших архівів засобами самої Windows (0.46): `archiveint.dll` — це
//! libarchive, яким користуються вбудований `tar.exe` і Провідник. Ім'я й функції — з libarchive;
//! документації для сторонніх програм немає, тому все береться динамічно, а якщо бібліотеки чи
//! функції немає — архів відкривається через 7z.exe або не відкривається як тека (`supports`).
//!
//! Чужий архів розбирає окремий процес (`Teka.exe --arc …`, `serve`): зіпсований чи зловмисний файл може
//! обвалити бібліотеку, і тоді завершиться лише він, а не «Тека» з відкритими вкладками й копіюванням.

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
    /// Формат поточного елемента (`ARCHIVE_FORMAT_RAW` = 0x90000).
    format: unsafe extern "C" fn(Arc) -> c_int,
    open: unsafe extern "C" fn(Arc, *const u16, usize) -> c_int,
    next: unsafe extern "C" fn(Arc, *mut Ent) -> c_int,
    data: unsafe extern "C" fn(Arc, *mut c_void, usize) -> isize,
    name_w: unsafe extern "C" fn(Ent) -> *const u16,
    name_u: unsafe extern "C" fn(Ent) -> *const c_char,
    size: unsafe extern "C" fn(Ent) -> i64,
    has_size: unsafe extern "C" fn(Ent) -> c_int,
    /// `time_t`: у 64-розрядній Windows — 64 біти.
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
        // лише System32: бібліотека з такою назвою поруч з архівом чи з exe не підхопиться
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

/// Стиснений один файл (не архів з переліком): «звіт.txt.gz».
const SINGLE: &[&str] = &["gz", "bz2", "xz", "zst", "lzma"];

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Чи прочитає цей файл бібліотека Windows. У старіших Windows 10 вона зібрана без LZMA чи Zstandard.
pub fn supports(p: &Path) -> bool {
    let Some(a) = api() else { return false };
    let ver = unsafe { CStr::from_ptr((a.version)()) }.to_string_lossy().into_owned();
    match ext(p).as_str() {
        "tar" | "gz" | "tgz" | "cab" => true,
        "bz2" | "tbz" | "tbz2" => ver.contains("bz2lib"),
        "7z" | "xz" | "txz" | "lzma" => ver.contains("liblzma"),
        "zst" => ver.contains("libzstd"),
        // багатотомні RAR бібліотека не збирає — їх відкриває архіватор
        "rar" if multivolume(p) => false,
        // RAR5 — з libarchive 3.4
        "rar" => {
            let v: Vec<u32> = ver.split("libarchive ").nth(1).unwrap_or("").split(|c: char| !c.is_ascii_digit()).take(2).filter_map(|x| x.parse().ok()).collect();
            v.as_slice() >= [3, 4].as_slice()
        }
        _ => false,
    }
}

/// «фільм.part1.rar», «фільм.part02.rar».
fn multivolume(p: &Path) -> bool {
    let s = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    s.rsplit_once(".part").is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

type Row = (String, bool, u64, Option<SystemTime>);

/// Процес-читач, що чекає наступних запитів (0.46.3): запуск нового `Teka.exe` для кожного архіву
/// коштував ~75 мс — більше, ніж сам перелік 7z. Захист той самий: бібліотека працює не в «Теці».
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

/// Вільні процеси-читачі (не більше двох; зайняті тим часом — окремі).
static IDLE: std::sync::Mutex<Vec<Helper>> = std::sync::Mutex::new(Vec::new());
/// Скільки процес-читач чекає без роботи, перш ніж завершитися.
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

/// Розширення архівів, які читає бібліотека (без перевірки її версії — для `warm`).
pub fn maybe(ext: &str) -> bool {
    matches!(ext, "7z" | "rar" | "tar" | "gz" | "tgz" | "cab" | "bz2" | "tbz" | "tbz2" | "xz" | "txz" | "lzma" | "zst")
}

/// Запустити процес-читач заздалегідь — у теці є архів, який, можливо, зараз відкриють.
pub fn warm() {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if cfg!(test) || !IDLE.lock().unwrap().is_empty() || BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        if let Ok(h) = spawn() {
            let mut idle = IDLE.lock().unwrap();
            if idle.is_empty() {
                idle.push(h);
            }
        }
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Запит і відповідь: довжина (u32) і рядки `op`, `мова`, `архів`, `тека`, назви через «\n» (розділені нулем);
/// відповідь — байт успіху, довжина (u64) і дані.
/// Байт 2 — проміжна частина (`part`), за нею йде ще відповідь.
fn exchange(h: &mut Helper, req: &[u8], part: &mut dyn FnMut(&[u8])) -> std::io::Result<(u8, Vec<u8>)> {
    use std::io::{Read, Write};
    h.tx.write_all(&(req.len() as u32).to_le_bytes())?;
    h.tx.write_all(req)?;
    h.tx.flush()?;
    loop {
        let mut head = [0u8; 9];
        h.rx.read_exact(&mut head)?;
        let mut data = vec![0u8; u64::from_le_bytes(head[1..].try_into().unwrap()) as usize];
        h.rx.read_exact(&mut data)?;
        if head[0] != 2 {
            return Ok((head[0], data));
        }
        part(&data);
    }
}

/// Відповідь процесу-читача: дані або текст помилки.
fn ask(op: &str, arc: &Path, dest: &Path, names: &[String]) -> Result<Vec<u8>, String> {
    ask_with(op, arc, dest, names, &mut |_| {})
}

fn ask_with(op: &str, arc: &Path, dest: &Path, names: &[String], part: &mut dyn FnMut(&[u8])) -> Result<Vec<u8>, String> {
    let err = |e: std::io::Error| crate::tr!("Не вдалося прочитати архів: {e}", crate::model::io_err(&e));
    let req = [op, crate::i18n::code(), &arc.to_string_lossy(), &dest.to_string_lossy(), &names.join("\n")].join("\0");
    // вільний процес міг завершитися сам (довго без роботи) — тоді ще раз зі свіжим
    let pooled = IDLE.lock().unwrap().pop();
    let reused = pooled.is_some();
    let mut h = match pooled {
        Some(h) => h,
        None => spawn().map_err(err)?,
    };
    let res = match exchange(&mut h, req.as_bytes(), part) {
        Err(_) if reused => {
            h = spawn().map_err(err)?;
            exchange(&mut h, req.as_bytes(), part)
        }
        r => r,
    };
    match res {
        Ok((ok, data)) => {
            let mut idle = IDLE.lock().unwrap();
            if idle.len() < 2 {
                idle.push(h);
            }
            drop(idle);
            if ok == 0 { Ok(data) } else { Err(String::from_utf8_lossy(&data).into_owned()) }
        }
        // процес упав на цьому архіві
        Err(_) => Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into()),
    }
}

/// Окремий процес: `Teka.exe --arc pool <мова>`, запити — у stdin (`exchange`), доки «Тека» не закриє канал
/// або IDLE_EXIT без роботи.
pub fn serve(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let [op, lang, ..] = args else { return 2 };
    if op != "pool" {
        return 2;
    }
    crate::i18n::set(lang);
    // збій — мовчки: без вікна Windows про помилку програми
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
                items_here_with(arc, &mut part).and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string()))
            }
            "read" => read_here(arc, names.first().map(String::as_str).unwrap_or("")),
            "extract" => extract_here(arc, &names, dest).and_then(|v| serde_json::to_vec(&v).map_err(|e| e.to_string())),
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

/// Усі елементи: (шлях через «/», тека?, розмір, час).
#[cfg(test)]
pub fn items(arc: &Path) -> Result<Vec<Row>, String> {
    items_with(arc, &mut |_| {})
}

/// Як часто довгий перелік показує вже знайдене.
const PART_EVERY: Duration = Duration::from_millis(250);

/// Усі елементи; довгий перелік — ще й частинами в `part` (нові елементи).
pub fn items_with(arc: &Path, part: &mut dyn FnMut(Vec<Row>)) -> Result<Vec<Row>, String> {
    if cfg!(test) {
        return items_here_with(arc, &mut |r| part(r.to_vec()));
    }
    let mut on = |b: &[u8]| {
        if let Ok(r) = serde_json::from_slice(b) {
            part(r)
        }
    };
    serde_json::from_slice(&ask_with("list", arc, Path::new("."), &[], &mut on)?).map_err(|e| e.to_string())
}

/// Один файл архіву в пам'ять.
pub fn read(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    if cfg!(test) {
        return read_here(arc, inner);
    }
    ask("read", arc, Path::new("."), &[inner.to_string()])
}

/// Розпакувати вибране (порожній список — усе) у `dest`; повертає створені елементи верхнього рівня.
pub fn extract(arc: &Path, selected: &[String], dest: &Path) -> Result<Vec<PathBuf>, String> {
    if cfg!(test) {
        return extract_here(arc, selected, dest);
    }
    serde_json::from_slice(&ask("extract", arc, dest, selected)?).map_err(|e| e.to_string())
}

/// Відкритий архів; елементи йдуть по черзі.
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

/// Елемент: назва через «/», тека?, розмір (якщо відомий), час, чи захищено паролем.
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
        // спершу — звичайна помилка Windows (немає файлу, доступу)
        std::fs::File::open(arc).map_err(|e| crate::model::io_err(&e))?;
        let single = SINGLE.contains(&ext(arc).as_str());
        unsafe {
            let h = (a.new)();
            if h.is_null() {
                return Err(crate::tr!("Не вдалося прочитати архів: {e}", "archive_read_new"));
            }
            let stem = arc.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let r = Reader { a, h, single, stem };
            (a.filters)(h);
            // лише формати, що відповідають розширенню: інакше звичайний текст з назвою «.rar» бібліотека
            // приймала за один зі своїх текстових форматів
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
        crate::tr!("Не вдалося прочитати архів: {e}", s)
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
            // файл, стиснений без переліку, libarchive зве «data» або назвою з gzip у чужому кодуванні
            if (self.a.format)(self.h) & 0xFF_0000 == 0x9_0000 {
                name = self.stem.clone();
            }
            let name = name.replace('\\', "/").trim_start_matches("./").to_string();
            let kind = (self.a.kind)(e) & 0o170000;
            let t = (self.a.mtime)(e);
            Ok(Some(Item {
                is_dir: kind == 0o040000 || name.ends_with('/'),
                link: kind == 0o120000,
                size: ((self.a.has_size)(e) != 0).then(|| (self.a.size)(e).max(0) as u64),
                time: (t > 0).then(|| UNIX_EPOCH + Duration::from_secs(t as u64)),
                locked: (self.a.locked)(e) > 0,
                name: name.trim_end_matches('/').to_string(),
            }))
        }
    }

    /// Вміст поточного елемента — частинами у `f`.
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

/// Усі елементи; довгий перелік (TGZ: вміст іде одним потоком, без змісту) віддається
/// частинами: `part` отримує нові елементи щонайрідше раз на PART_EVERY (0.46.3).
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
            // розмір стисненого файлу ніде не записано — порахувати (великі — без розміру)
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

fn read_here(arc: &Path, inner: &str) -> Result<Vec<u8>, String> {
    let mut r = Reader::open(arc)?;
    while let Some(it) = r.next()? {
        if it.name == inner && !it.is_dir {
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

fn extract_here(arc: &Path, selected: &[String], dest: &Path) -> Result<Vec<PathBuf>, String> {
    use std::io::Write;
    let mut r = Reader::open(arc)?;
    let mut tops: Vec<PathBuf> = Vec::new();
    while let Some(it) = r.next()? {
        if it.link {
            continue;
        }
        let Some(rel) = super::archive::rel_for(&it.name, selected).filter(|r| safe(r)) else { continue };
        if it.locked {
            return Err(locked());
        }
        let out = dest.join(rel.replace('/', "\\"));
        let top = dest.join(rel.split('/').next().unwrap_or(&rel));
        if !top.exists() && !tops.contains(&top) {
            tops.push(top);
        }
        let io = |e: std::io::Error| format!("«{}»: {}", out.display(), crate::model::io_err(&e));
        if it.is_dir {
            std::fs::create_dir_all(&out).map_err(io)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(io)?;
        }
        let mut f = std::fs::File::create(&out).map_err(io)?;
        let res = r.read(|b| f.write_all(b).map_err(io));
        drop(f);
        if let Err(e) = res {
            // недочитаний файл виглядав би як справжній
            let _ = std::fs::remove_file(&out);
            return Err(e);
        }
        let _ = crate::win::set_times(&out, it.time, None);
    }
    Ok(tops)
}

/// Шлях з архіву не виводить за межі теки призначення («../», «C:…», потоки NTFS).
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

    /// Готові архіви з українськими назвами: перелік, читання без розпакування, розпакування вибраного.
    #[test]
    fn list_read_extract() {
        let base = std::env::temp_dir().join(format!("teka-libarc-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let mut checked = 0;
        for name in ["names.tgz", "names.7z", "names5.rar", "names4.rar"] {
            let arc = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("test").join(name);
            if !supports(&arc) {
                continue; // стара Windows
            }
            let v = items(&arc).unwrap_or_else(|e| panic!("{name}: {e}"));
            let find = |n: &str| v.iter().find(|x| x.0 == n).map(|x| (x.1, x.2));
            assert_eq!(find("а.txt"), Some((false, 12)), "{name}: {v:?}");
            assert_eq!(find("Тека/глибше/б.txt"), Some((false, 12)), "{name}: {v:?}");
            assert_eq!(read(&arc, "Тека/глибше/б.txt").unwrap(), "другий".as_bytes(), "{name}");
            assert!(read(&arc, "немає.txt").is_err());
            let out = base.join(format!("{name}-out"));
            let tops = extract(&arc, &["Тека/глибше".into()], &out).unwrap();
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
