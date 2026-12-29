//! Sorting names, environment variables, known folders, launching and opening files, properties, terminal.

use super::*;

// ---------------------------------------------------------------- miscellaneous

/// The script a name starts with: 0 — digits and signs, 1 — Latin, 2 — Cyrillic, 3 — the rest.
pub(super) fn script_of(c: u16) -> u8 {
    match c {
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x24F | 0x1E00..=0x1EFF => 1,
        0x400..=0x52F => 2,
        0..=0x2FF | 0x2000..=0x2BFF | 0x3000..=0x303F => 0,
        _ => 3,
    }
}

/// Sort key of a name: comparing keys byte by byte gives the same order as `cmp_logical` (the script of the first
/// letter, then — as in Explorer: without case, numbers as numbers), but the key is worked out once per file —
/// sorting 40 thousand names takes a few ms instead of 140 ms (0.46.2).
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
            return Vec::new(); // then — an ordinary comparison (`model::name_cmp`)
        }
        let at = out.len();
        out.resize(at + n as usize, 0);
        LCMapStringEx(null(), flags, w.as_ptr(), w.len() as i32, out[at..].as_mut_ptr() as *mut u16, n, null(), null(), 0);
    }
    out
}

/// Order of names: digits and signs, then Latin, then Cyrillic — with any Windows language (0.45); inside — as in
/// Explorer (“file2” before “file10”, ignoring case).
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

/// Debug builds: `TEKA_DEMO=<json>` — made-up folders and drives instead of the ones of this computer, for pictures and
/// videos meant for others: `{"folders": {"desktop": "S:\\…"}, "drives": [["S:\\\\", "name", "Ssd", total,
/// free]]}`. A folder that is not named there is left out.
#[cfg(debug_assertions)]
pub fn demo() -> Option<&'static serde_json::Value> {
    static DEMO: std::sync::OnceLock<Option<serde_json::Value>> = std::sync::OnceLock::new();
    DEMO.get_or_init(|| serde_json::from_slice(&std::fs::read(std::env::var_os("TEKA_DEMO")?).ok()?).ok()).as_ref()
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(d) = demo() {
        use folders::*;
        let all = [(DESKTOP, "desktop"), (DOCUMENTS, "documents"), (DOWNLOADS, "downloads"), (MUSIC, "music"), (PICTURES, "pictures"), (PROFILE, "profile"), (VIDEOS, "videos")];
        let name = all.iter().find(|(g, _)| (g.data1, g.data2, g.data3, g.data4) == (id.data1, id.data2, id.data3, id.data4))?.1;
        return d["folders"][name].as_str().map(PathBuf::from);
    }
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

/// A copy for tests only writes down what it would start (into `TEKA_TEST_LAUNCH=<file>`, otherwise into
/// `%TEMP%\teka-test-launch.txt`): no windows of other programs, no questions about administrator rights. A page to print
/// was left open in the browser of whoever sat at the PC. `TEKA_TEST_LAUNCH=real` — start it after all;
/// `TEKA_TEST_LAUNCH_REAL=1` — write it down and start it, except pages (one tab of a browser cannot be closed from
/// outside), folders (they would open in the Teka of whoever sits there) and what asks for administrator rights.
#[cfg(debug_assertions)]
pub fn recorded(verb: &str, file: &str, params: &str) -> bool {
    use std::io::Write;
    if !crate::testapi::enabled() {
        return false;
    }
    let p = std::env::var_os("TEKA_TEST_LAUNCH").map_or_else(|| std::env::temp_dir().join("teka-test-launch.txt"), PathBuf::from);
    if p.as_os_str() == "real" {
        return false;
    }
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| writeln!(f, "{verb}|{file}|{params}"));
    let low = file.to_lowercase();
    let page = low.starts_with("http") || low.ends_with(".html") || low.ends_with(".htm") || low.ends_with(".url");
    std::env::var_os("TEKA_TEST_LAUNCH_REAL").is_none() || page || verb == "runas" || Path::new(file).is_dir()
}

/// Launch a file/program with a shell verb (“open”, “runas”…). true — succeeded.
pub fn run_verb(verb: &str, file: &str, params: &str, dir: Option<&Path>) -> bool {
    shell_execute(verb, file, (!params.is_empty()).then_some(params), dir) > 32
}

/// The same as `run_verb`, but with an owner window (the UAC window appears above it).
pub fn run_verb_owned(verb: &str, file: &str, params: &str, owner: *mut c_void) -> bool {
    #[cfg(debug_assertions)]
    if recorded(verb, file, params) {
        return false;
    }
    let (v, f, p) = (wide(verb), wide(file), wide(params));
    unsafe { ShellExecuteW(owner as _, v.as_ptr(), f.as_ptr(), p.as_ptr(), null(), SW_SHOWNORMAL) as isize > 32 }
}

/// Open an address in the default browser. `egui`'s `open_url` does nothing in Teka: eframe is built without opening
/// links (0.46.7). In the background — so that the window does not wait for the browser to start.
pub fn open_url(url: &str) {
    // the address may come from a document: nothing that could end it and begin another argument
    let url: String = url.chars().filter(|c| !c.is_control()).map(|c| match c {
        '"' => "%22".into(),
        ' ' => "%20".into(),
        c => c.to_string(),
    }).collect();
    std::thread::spawn(move || {
        com_init();
        shell_execute("open", &url, None, None);
    });
}

pub(super) fn shell_execute(verb: &str, file: &str, params: Option<&str>, dir: Option<&Path>) -> isize {
    #[cfg(debug_assertions)]
    if recorded(verb, file, params.unwrap_or("")) {
        return 33;
    }
    // “No” to the question of Windows about administrator rights: a PC may be set not to ask at all
    #[cfg(debug_assertions)]
    if verb == "runas" && crate::testapi::enabled() && std::env::var_os("TEKA_TEST_REFUSE").is_some() {
        return 5; // SE_ERR_ACCESSDENIED
    }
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

/// Open a file with the default program (or the “Open with” dialog).
pub fn open(path: &Path) -> Result<(), String> {
    let s = path.to_string_lossy();
    let r = shell_execute("open", &s, None, path.parent());
    if r > 32 {
        return Ok(());
    }
    // there is no program for this type — the Windows choice of a program
    if r == 31 {
        // a window with the “Always” button: the chosen program becomes the default for this type (0.46.8)
        choose_default_app(path.to_path_buf());
        return Ok(());
    }
    Err(crate::tr!("Не вдалося відкрити «{}» (код {r})", s, r))
}

/// Could not open in the background — for the status bar (`take_open_errors`).
pub(super) static OPEN_ERRORS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn push_open_error(e: String) {
    OPEN_ERRORS.lock().unwrap_or_else(|e| e.into_inner()).push(e);
    wake();
}

pub fn take_open_errors() -> Vec<String> {
    std::mem::take(&mut *OPEN_ERRORS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Open a file with the chosen program in the background; if it no longer exists — with the default program.
pub fn open_with_bg(program: PathBuf, file: PathBuf) {
    std::thread::spawn(move || {
        com_init();
        if run_verb("open", &program.to_string_lossy(), &format!("\"{}\"", file.display()), file.parent()) {
            return;
        }
        let mut e = OPEN_ERRORS.lock().unwrap_or_else(|e| e.into_inner());
        e.push(crate::tr!("Не вдалося запустити «{}» — перевірте «Налаштування → Операції з файлами → Видалення й архіви»", program.display()));
        drop(e);
        let _ = open(&file);
        wake();
    });
}

/// `open` in the background (0.44.19): while Windows starts the program, the antivirus checks it and the drive wakes
/// up, the window does not wait. `path` is worked out in the background too (e.g. the file is first extracted from
/// an archive).
pub fn open_bg(path: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) {
    std::thread::spawn(move || {
        com_init();
        if let Err(e) = path().and_then(|p| open(&p)) {
            OPEN_ERRORS.lock().unwrap_or_else(|e| e.into_inner()).push(e);
            wake();
            return;
        }
        // some programs get the file after they have started — the thread that opened them has to live a little
        // longer
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

pub fn properties(path: &Path) {
    #[cfg(debug_assertions)]
    if recorded("properties", &path.to_string_lossy(), "") {
        return;
    }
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

/// A program of Windows by its full path: a bare name is looked for beside Teka and in the open folder first, and there may lie
/// a “cmd.exe” out of an archive.
pub fn system_program(name: &str) -> PathBuf {
    use windows_sys::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
    let mut b = [0u16; 300];
    // SAFETY: the length is that of the buffer
    let n = unsafe { if name == "explorer.exe" { GetWindowsDirectoryW(b.as_mut_ptr(), 300) } else { GetSystemDirectoryW(b.as_mut_ptr(), 300) } };
    PathBuf::from(String::from_utf16_lossy(&b[..(n as usize).min(299)])).join(name)
}

/// The full path of a program that the user has named only shortly (“notepad.exe”, “magick”): installed ones, those of Windows, PATH;
/// never the open folder. A path stays as it is.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if name.contains(['\\', '/', ':']) {
        return Some(name.into());
    }
    let with_ext = Path::new(name).extension().is_some_and(|e| ["exe", "com", "bat", "cmd", "msc", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let names: Vec<String> = if with_ext { vec![name.into()] } else { ["exe", "com", "bat", "cmd"].iter().map(|e| format!("{name}.{e}")).collect() };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![system_program(""), system_program("explorer.exe").with_file_name("")];
    dirs.extend(std::env::split_paths(&path).filter(|d| d.is_absolute()));
    let there = |p: &PathBuf| std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir());
    names.iter().find_map(|n| crate::system::app_path(n).filter(there).or_else(|| dirs.iter().map(|d| d.join(n)).find(there)))
}

pub fn open_terminal(dir: &Path) {
    // “;” begins another tab with a command of its own there, also inside of quotes
    let mut d = dir.to_string_lossy().replace(';', r"\;");
    if d.ends_with('\\') {
        d.push('.');
    }
    // Windows Terminal lies in a folder that needs no rights to write: not for a Teka with administrator rights
    let wt = std::env::var_os("LOCALAPPDATA").filter(|_| !crate::system::is_elevated()).map(|l| PathBuf::from(l).join(r"Microsoft\WindowsApps\wt.exe"));
    if wt.is_none_or(|w| shell_execute("open", &w.to_string_lossy(), Some(&format!("-d \"{d}\"")), Some(dir)) <= 32) {
        shell_execute("open", &system_program(r"WindowsPowerShell\v1.0\powershell.exe").to_string_lossy(), Some("-NoExit"), Some(dir));
    }
}
