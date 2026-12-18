//! Сортування назв, змінні середовища, відомі теки, запуск і відкриття файлів, властивості, термінал.

use super::*;

// ---------------------------------------------------------------- різне

/// Письмо, з якого починається назва: 0 — цифри й знаки, 1 — латиниця, 2 — кирилиця, 3 — решта.
pub(super) fn script_of(c: u16) -> u8 {
    match c {
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x24F | 0x1E00..=0x1EFF => 1,
        0x400..=0x52F => 2,
        0..=0x2FF | 0x2000..=0x2BFF | 0x3000..=0x303F => 0,
        _ => 3,
    }
}

/// Ключ сортування назви: побайтове порівняння ключів дає той самий порядок, що й `cmp_logical`
/// (письмо першої літери, далі — як у Провіднику: без регістру, числа як числа), але ключ рахується один
/// раз на файл — сортування 40 тисяч назв замість 140 мс займає кілька (0.46.2).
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
            return Vec::new(); // тоді — звичайне порівняння (`model::name_cmp`)
        }
        let at = out.len();
        out.resize(at + n as usize, 0);
        LCMapStringEx(null(), flags, w.as_ptr(), w.len() as i32, out[at..].as_mut_ptr() as *mut u16, n, null(), null(), 0);
    }
    out
}

/// Порядок назв: цифри й знаки, потім латиниця, потім кирилиця — за будь-якої мови Windows (0.45);
/// усередині — як у Провіднику («file2» раніше за «file10», без огляду на регістр).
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

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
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

/// Запустити файл/програму з дієсловом оболонки («open», «runas»…). true — успішно.
pub fn run_verb(verb: &str, file: &str, params: &str, dir: Option<&Path>) -> bool {
    shell_execute(verb, file, (!params.is_empty()).then_some(params), dir) > 32
}

/// Те саме, що `run_verb`, але з вікном-власником (вікно UAC з'являється поверх нього).
pub fn run_verb_owned(verb: &str, file: &str, params: &str, owner: *mut c_void) -> bool {
    let (v, f, p) = (wide(verb), wide(file), wide(params));
    unsafe { ShellExecuteW(owner as _, v.as_ptr(), f.as_ptr(), p.as_ptr(), null(), SW_SHOWNORMAL) as isize > 32 }
}

/// Відкрити адресу в браузері за замовчуванням. `egui`'s `open_url` у «Теці» нічого не робить: eframe
/// зібрано без відкривання посилань (0.46.7). У фоні — щоб вікно не чекало на запуск браузера.
pub fn open_url(url: &str) {
    let url = url.to_string();
    std::thread::spawn(move || {
        com_init();
        shell_execute("open", &url, None, None);
    });
}

pub(super) fn shell_execute(verb: &str, file: &str, params: Option<&str>, dir: Option<&Path>) -> isize {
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

/// Відкрити файл програмою за замовчуванням (або діалог «Відкрити за допомогою»).
pub fn open(path: &Path) -> Result<(), String> {
    let s = path.to_string_lossy();
    let r = shell_execute("open", &s, None, path.parent());
    if r > 32 {
        return Ok(());
    }
    // немає програми для такого типу — вибір програми Windows
    if r == 31 {
        // вікно з кнопкою «Завжди»: вибрана програма стане типовою для цього типу (0.46.8)
        choose_default_app(path.to_path_buf());
        return Ok(());
    }
    Err(crate::tr!("Не вдалося відкрити «{}» (код {r})", s, r))
}

/// Не вдалося відкрити у фоні — для рядка стану (`take_open_errors`).
pub(super) static OPEN_ERRORS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn push_open_error(e: String) {
    OPEN_ERRORS.lock().unwrap().push(e);
    wake();
}

pub fn take_open_errors() -> Vec<String> {
    std::mem::take(&mut *OPEN_ERRORS.lock().unwrap())
}

/// Відкрити файл вибраною програмою у фоні; якщо її вже немає — програмою за замовчуванням.
pub fn open_with_bg(program: PathBuf, file: PathBuf) {
    std::thread::spawn(move || {
        com_init();
        if run_verb("open", &program.to_string_lossy(), &format!("\"{}\"", file.display()), file.parent()) {
            return;
        }
        let mut e = OPEN_ERRORS.lock().unwrap();
        e.push(crate::tr!("Не вдалося запустити «{}» — перевірте «Налаштування → Видалення й архіви»", program.display()));
        drop(e);
        let _ = open(&file);
        wake();
    });
}

/// `open` у фоні (0.44.19): поки Windows запускає програму, антивірус її перевіряє, а диск прокидається,
/// вікно не чекає. `path` обчислюється теж у фоні (напр. файл спершу дістається з архіву).
pub fn open_bg(path: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) {
    std::thread::spawn(move || {
        com_init();
        if let Err(e) = path().and_then(|p| open(&p)) {
            OPEN_ERRORS.lock().unwrap().push(e);
            wake();
            return;
        }
        // деякі програми отримують файл уже після запуску — потік, що їх відкривав, має ще пожити
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

pub fn properties(path: &Path) {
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

pub fn open_terminal(dir: &Path) {
    let mut d = dir.to_string_lossy().into_owned();
    if d.ends_with('\\') {
        d.push('.');
    }
    if shell_execute("open", "wt.exe", Some(&format!("-d \"{d}\"")), Some(dir)) <= 32 {
        shell_execute("open", "powershell.exe", Some("-NoExit"), Some(dir));
    }
}
