//! Локальний журнал збоїв (0.44.4): паніки й аварійні винятки Windows пишуться в `teka-crash.log`
//! у теці даних (`config::data_dir()`); нікуди не надсилаються. Після збою поруч лишається
//! `teka-crash.new` з останнім записом — наступний запуск показує його у вікні (`take_new`).
//! Зависання (0.44.14): завислу програму закриває Windows або користувач, без паніки й винятку, тому
//! окремий потік (`watch_hangs`) стежить, чи відповідає вікно, і пише запис, поки воно ще висить.
//! Короткі фризи (від 2 с, 0.44.19) теж записуються, але наступний запуск про них не повідомляє.

use std::io::Write;
use std::path::PathBuf;

const LOG: &str = "teka-crash.log";
const NEW: &str = "teka-crash.new";
/// Журнал не росте безмежно: понад 256 КБ лишаються останні 128 КБ.
const MAX: u64 = 256 * 1024;

pub fn path() -> PathBuf {
    crate::config::data_dir().join(LOG)
}

fn new_path() -> PathBuf {
    crate::config::data_dir().join(NEW)
}

/// Увімкнути запис (на початку `main`, після службових режимів).
pub fn install() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "?".into());
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let mut text = format!("Паніка в потоці «{}»: {msg}\nМісце: {place}\n", thread.name().unwrap_or("?"));
        // у release-збірці символів немає (strip) — тоді список кадрів нічого не дає
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let ours: Vec<&str> = bt.lines().filter(|l| l.contains("teka::")).take(30).collect();
        if !ours.is_empty() {
            text.push_str("Стек:\n");
            for l in ours {
                text.push_str(l.trim());
                text.push('\n');
            }
        }
        record(&text);
        prev(info);
    }));
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(Some(on_exception));
    }
}

/// Аварійний виняток (доступ до чужої пам'яті тощо): код, адреса й зсув від початку модуля.
unsafe extern "system" fn on_exception(info: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW};
    const FROM_ADDRESS: u32 = 0x4; // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let mut text = String::from("Аварійне завершення (виняток Windows)\n");
    if let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
        let addr = rec.ExceptionAddress as usize;
        text.push_str(&format!("Код: 0x{:08X}, адреса 0x{addr:X}\n", rec.ExceptionCode as u32));
        let mut m = std::ptr::null_mut();
        if GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, addr as *const u16, &mut m) != 0 {
            let mut buf = [0u16; 260];
            let n = GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) as usize;
            let name = String::from_utf16_lossy(&buf[..n]);
            let name = name.rsplit('\\').next().unwrap_or("").to_string();
            text.push_str(&format!("Модуль: {name} + 0x{:X}\n", addr - m as usize));
        }
    }
    record(&text);
    0 // EXCEPTION_CONTINUE_SEARCH — далі Windows завершує процес як звичайно
}

/// Що зараз робить потік вікна — для запису про зависання.
static DOING: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn doing(what: String) {
    if let Ok(mut g) = DOING.lock() {
        *g = what;
    }
}

/// Чи відповідає вікно (порожнє повідомлення, без дії). Помилка, крім тайм-ауту, — вікна вже немає.
fn responds(h: usize, ms: u32) -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW;
    unsafe {
        SetLastError(0);
        let mut r = 0usize;
        SendMessageTimeoutW(h as _, 0, 0, 0, 0, ms, &mut r) != 0 || GetLastError() != 1460 // ERROR_TIMEOUT
    }
}

fn visible(h: usize) -> bool {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h as _) != 0 }
}

/// Стежити за головним вікном: не відповідає понад 2 с — запис у журнал, понад ≈ 10 с — ще й позначка
/// для наступного запуску (таку програму зазвичай закриває Windows або користувач).
pub fn watch_hangs() {
    use std::time::{Duration, Instant};
    let _ = std::thread::Builder::new().name("watchdog".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        let h = crate::system::main_window() as usize;
        let t = Instant::now();
        // перевірка тривала значно довше за свій тайм-аут — спав увесь комп'ютер, а не вікно
        if h == 0 || responds(h, 2000) || t.elapsed() > Duration::from_secs(4) {
            continue;
        }
        // сховане вікно (фоновий режим, перші кадри після автозапуску, поки комп'ютер ще завантажується):
        // користувач паузи не бачить — у журнал лише якщо вона довша за 10 с (0.46.18)
        if !visible(h) {
            let mut back = false;
            while t.elapsed() < Duration::from_secs(10) {
                if responds(h, 500) {
                    back = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if back {
                continue;
            }
        }
        // окремо від запису: потік вікна не тримає цей замок довше, ніж пише рядок
        let what = DOING.try_lock().map(|g| g.clone()).unwrap_or_default();
        let entry = format!("{}Вікно не відповідає понад 2 с\nОстання дія: {}\nСтек потоку вікна (модуль + зсув):\n{}\n", header(), if what.is_empty() { "—" } else { &what }, window_stack(h));
        append(&entry);
        let mut marked = false;
        while !responds(h, 500) {
            if !marked && t.elapsed() > Duration::from_secs(10) {
                marked = true;
                let _ = std::fs::write(new_path(), entry.as_bytes());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // «Тека» жива — наступному запуску показувати нічого
        let _ = std::fs::remove_file(new_path());
        append(&format!("Вікно знову відповідає, зависання тривало {:.1} с\n\n", t.elapsed().as_secs_f32()));
    });
}

/// Адреси повернення зі стека потоку вікна. Поки потік зупинено, нічого не виділяти й не блокувати:
/// він може тримати замок купи.
#[cfg(target_arch = "x86_64")]
fn window_stack(h: usize) -> String {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{GetThreadContext, CONTEXT};
    use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, SuspendThread};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    #[repr(align(16))]
    struct Ctx(CONTEXT);
    let mut words = vec![0usize; 2048];
    let (mut rip, mut n) = (0usize, 0usize);
    unsafe {
        let tid = GetWindowThreadProcessId(h as _, std::ptr::null_mut());
        let th = OpenThread(0x0002 | 0x0008 | 0x0040, 0, tid); // SUSPEND_RESUME | GET_CONTEXT | QUERY_INFORMATION
        if th.is_null() {
            return String::new();
        }
        let mut c: Ctx = std::mem::zeroed();
        c.0.ContextFlags = 0x0010_0001; // CONTEXT_CONTROL (AMD64)
        let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if SuspendThread(th) != u32::MAX {
            if GetThreadContext(th, &mut c.0) != 0 {
                rip = c.0.Rip as usize;
                let sp = c.0.Rsp as usize & !7;
                if VirtualQuery(sp as _, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
                    n = ((mbi.BaseAddress as usize + mbi.RegionSize - sp) / 8).min(words.len());
                    std::ptr::copy_nonoverlapping(sp as *const usize, words.as_mut_ptr(), n);
                }
            }
            ResumeThread(th);
        }
        CloseHandle(th);
    }
    std::iter::once(rip).chain(words[..n].iter().copied()).filter_map(module_at).take(40).map(|(m, off)| format!("  {m} + 0x{off:X}\n")).collect()
}

#[cfg(not(target_arch = "x86_64"))]
fn window_stack(_h: usize) -> String {
    String::new()
}

/// Модуль, якому належить адреса, і зсув від його початку.
fn module_at(addr: usize) -> Option<(String, usize)> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW};
    if addr < 0x10000 {
        return None;
    }
    unsafe {
        let mut m = std::ptr::null_mut();
        // FROM_ADDRESS | UNCHANGED_REFCOUNT
        if GetModuleHandleExW(0x4 | 0x2, addr as *const u16, &mut m) == 0 || addr == m as usize {
            return None;
        }
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) as usize;
        let name = String::from_utf16_lossy(&buf[..n]);
        Some((name.rsplit('\\').next().unwrap_or("").to_string(), addr - m as usize))
    }
}

fn header() -> String {
    let now = crate::win::local_time_string(std::time::SystemTime::now()).unwrap_or_default();
    format!("=== {now} · Тека {} · {} ===\n", crate::update::current(), std::env::consts::ARCH)
}

/// Дописати запис у журнал і позначку для наступного запуску.
pub fn record(body: &str) {
    let entry = format!("{}{body}\n", header());
    append(&entry);
    let _ = std::fs::write(new_path(), entry.as_bytes());
}

/// Запис без повідомлення при наступному запуску (діагностика, як короткі фризи).
pub fn note(body: &str) {
    append(&format!("{}{body}\n", header()));
}

/// Безперервні кадри без вводу (0.46.13): після годин роботи вікно інколи малювало кадр за кадром
/// (≈ 70 % ядра) і росло в пам'яті, а відтворити це не вдавалося. Якщо кадри йдуть хвилину поспіль
/// без жодного вводу, у журнал (не частіше ніж раз на годину) пишуться місця коду, що просили
/// перемалювати (`Context::repaint_causes` — файл і рядок кожного `request_repaint`).
/// Повільні кадри (менше `MIN_FPS` на секунду: таймери, знімки вікна іншою програмою) не записуються (0.46.24).
#[derive(Default)]
pub struct RepaintWatch {
    last: Option<std::time::Instant>,
    since: Option<std::time::Instant>,
    frames: u32,
    causes: std::collections::HashMap<String, u32>,
    written: Option<std::time::Instant>,
}

impl RepaintWatch {
    /// Нижче цієї частоти безперервні кадри — не проблема (справжні випадки — сотні кадрів на секунду).
    const MIN_FPS: u64 = 10;

    /// Викликати раз на кадр головного вікна.
    pub fn frame(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        let input = ctx.input(|i| !i.events.is_empty() || i.pointer.any_down() || i.pointer.is_moving());
        let gap = self.last.map_or(f32::MAX, |t| now.duration_since(t).as_secs_f32());
        self.last = Some(now);
        if input || gap > 0.5 {
            self.since = None;
            self.frames = 0;
            self.causes.clear();
            return;
        }
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        for c in ctx.repaint_causes() {
            *self.causes.entry(format!("{}:{} {}", c.file, c.line, c.reason)).or_default() += 1;
        }
        let secs = now.duration_since(since).as_secs();
        if secs >= 60 && (self.frames as u64) < Self::MIN_FPS * secs {
            self.since = None;
            self.frames = 0;
            self.causes.clear();
            return;
        }
        if secs >= 60 && self.written.is_none_or(|w| w.elapsed().as_secs() >= 3600) {
            self.written = Some(now);
            let mut v: Vec<_> = self.causes.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            let list: String = v.iter().take(20).map(|(k, n)| format!("  {n} × {k}\n")).collect();
            note(&format!("Безперервні кадри без вводу: {} кадрів за {secs} с\nЗапити перемальовування:\n{list}", self.frames));
            self.since = None;
            self.frames = 0;
            self.causes.clear();
        }
    }
}

fn append(text: &str) {
    let p = path();
    trim(&p);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(text.as_bytes());
    }
}

fn trim(p: &std::path::Path) {
    let Ok(md) = std::fs::metadata(p) else { return };
    if md.len() <= MAX {
        return;
    }
    if let Ok(b) = std::fs::read(p) {
        let tail = &b[b.len() - (MAX / 2) as usize..];
        // з початку найближчого запису
        let s = String::from_utf8_lossy(tail);
        let start = s.find("=== ").unwrap_or(0);
        let _ = std::fs::write(p, &s.as_bytes()[start..]);
    }
}

/// Запис про збій минулого запуску (один раз): прочитати й прибрати позначку.
pub fn take_new() -> Option<String> {
    let p = new_path();
    let s = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    (!s.trim().is_empty()).then_some(s)
}

/// Увесь журнал (для «Довідка → Журнал збоїв»), найновіші записи — зверху.
pub fn read_all() -> String {
    let s = std::fs::read_to_string(path()).unwrap_or_default();
    let mut entries: Vec<&str> = s.split("=== ").filter(|e| !e.trim().is_empty()).collect();
    entries.reverse();
    entries.iter().map(|e| format!("=== {e}")).collect()
}

/// Окремі записи журналу (кожен починається з «=== »), у тому ж порядку, що й у тексті.
pub fn entries(text: &str) -> Vec<String> {
    text.split("=== ").filter(|e| !e.trim().is_empty()).map(|e| format!("=== {}", e.trim_end())).collect()
}

/// Запис для показу картою (0.46.8): що сталося, коли, яка версія, підсумок і подробиці.
pub struct Card {
    pub what: String,
    pub when: String,
    pub version: String,
    /// «зависання тривало 2.3 с» тощо — останній рядок, якщо він підсумок.
    pub note: Option<String>,
    pub details: String,
}

impl Card {
    pub fn from(entry: &str) -> Card {
        let lines: Vec<&str> = entry.trim_end().lines().collect();
        // шапка «=== дата · Тека 0.46.3 · x86_64 ===»
        let head = lines.first().map(|h| h.trim().trim_matches('=').trim()).unwrap_or("");
        let mut parts = head.split(" · ");
        let when = parts.next().unwrap_or("").to_string();
        let version = parts.next().unwrap_or("").to_string();
        let what = lines.get(1).map(|l| l.trim()).filter(|l| !l.is_empty()).unwrap_or("—").to_string();
        let mut rest: Vec<&str> = lines.iter().skip(2).copied().collect();
        while rest.last().is_some_and(|l| l.trim().is_empty()) {
            rest.pop();
        }
        let note = rest.last().filter(|l| l.contains("тривало") || l.contains("lasted")).map(|l| l.trim().to_string());
        if note.is_some() {
            rest.pop();
        }
        Card { what, when, version, note, details: rest.join("\n").trim().to_string() }
    }
}

/// Найдовший текст повідомлення в адресі: довшої адреси (близько 8 КБ) GitHub не відкриває.
const ISSUE_BODY_MAX: usize = 6000;

/// Сторінка нового issue в репозиторії «Теки» з найновішим записом звіту (0.46.4): заголовок і текст уже
/// заповнені. Задовгий запис обрізається з кінця (стек), увесь звіт копіюється окремо.
pub fn issue_url(report: &str) -> String {
    let entry = report.split("=== ").find(|e| !e.trim().is_empty()).map(|e| format!("=== {e}")).unwrap_or_default();
    let lines: Vec<&str> = entry.trim_end().lines().collect();
    // шапка «=== дата · Тека 0.46.3 · x86_64 ===», далі — що сталося
    let version = lines.first().and_then(|h| h.split(" · ").nth(1)).unwrap_or("");
    let what = lines.get(1).map(|l| l.trim()).unwrap_or("");
    let mut title: String = format!("{what} ({version})").chars().take(120).collect();
    if what.is_empty() {
        title = crate::i18n::t("Звіт про збій").to_string();
    }
    let body = |n: usize| {
        let mut b = format!("{}\n\n\n\n```\n{}\n```\n", crate::i18n::t("Що ви робили перед цим?"), lines[..n].join("\n"));
        if n < lines.len() {
            b += crate::i18n::t("(звіт обрізано — повний скопійовано, вставте його сюди: Ctrl+V)");
            b += "\n";
        }
        b
    };
    let mut n = lines.len();
    while n > 2 && enc(&body(n)).len() > ISSUE_BODY_MAX {
        n -= 1;
    }
    format!("https://github.com/{}/issues/new?title={}&body={}", crate::update::REPO, enc(&title), enc(&body(n)))
}

/// Відсоткове кодування для адреси: лишаються тільки латинські літери, цифри й `-_.~`.
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn cards_from_log() {
        let log = "=== 12.12.2026 02:34 · Тека 0.46.3 · x86_64 ===\nВікно не відповідає понад 2 с\nОстання дія: —\n  user32.dll + 0x2CBF\n\nВікно знову відповідає, зависання тривало 2.3 с\n\n=== 13.12.2026 10:00 · Тека 0.46.7 · x86_64 ===\npanicked at src\\main.rs:1\n";
        let e = super::entries(log);
        assert_eq!(e.len(), 2);
        let c = super::Card::from(&e[0]);
        assert_eq!((c.when.as_str(), c.version.as_str(), c.what.as_str()), ("12.12.2026 02:34", "Тека 0.46.3", "Вікно не відповідає понад 2 с"));
        assert_eq!(c.note.as_deref(), Some("Вікно знову відповідає, зависання тривало 2.3 с"));
        assert!(c.details.starts_with("Остання дія") && c.details.ends_with("0x2CBF"));
        let c = super::Card::from(&e[1]);
        assert_eq!((c.what.as_str(), c.note.is_none(), c.details.is_empty()), ("panicked at src\\main.rs:1", true, true));
    }

    #[test]
    fn issue_url_filled_and_short() {
        let stack: String = (0..400).map(|i| format!("  Teka.exe + 0x{i:X}\n")).collect();
        let report = format!("=== 12.12.2026 02:35 · Тека 0.46.3 · x86_64 ===\nВікно не відповідає понад 2 с\n{stack}\n=== 11.12.2026 · Тека 0.46.1 · x86_64 ===\nстаре\n");
        let url = super::issue_url(&report);
        assert!(url.starts_with(&format!("https://github.com/{}/issues/new?title=", crate::update::REPO)));
        assert!(url.len() < 8000, "{}", url.len());
        let (title, body) = url.split_once("?title=").unwrap().1.split_once("&body=").unwrap();
        assert_eq!(crate::ftp::pct_decode(title), "Вікно не відповідає понад 2 с (Тека 0.46.3)");
        let body = crate::ftp::pct_decode(body);
        assert!(body.contains("```\n=== 12.12.2026 02:35") && body.contains("Teka.exe + 0x0\n") && !body.contains("старе"));
        assert!(body.contains("Ctrl+V"), "довгий звіт обрізано й про це сказано");
        // короткий звіт — повністю, без примітки
        let short = crate::ftp::pct_decode(super::issue_url("=== d · Тека 1 · x ===\nпанік\n  a.dll + 0x1\n").split_once("&body=").unwrap().1);
        assert!(short.contains("  a.dll + 0x1\n```") && !short.contains("Ctrl+V"));
    }

    #[test]
    fn panic_hook_writes_entry() {
        // запис іде в теку даних тестового exe; перевіряємо лише формат шапки
        let h = super::header();
        assert!(h.starts_with("=== ") && h.contains("Тека "));
    }
}
