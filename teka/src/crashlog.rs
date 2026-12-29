//! Local crash log (0.44.4): panics and fatal Windows exceptions are written to `teka-crash.log` in the data folder
//! (`config::data_dir()`); they are not sent anywhere. After a crash there remains
//! `teka-crash.new` with the last entry — the next start shows it in a window (`take_new`). Hangs (0.44.14): a hung
//! program is closed by Windows or the user, without a panic or an exception, so a separate thread (`watch_hangs`)
//! watches whether the window responds and writes an entry while it still hangs. Short freezes (from 2 s, 0.44.19)
//! are written too, but the next start does not report them.

use std::io::Write;
use std::path::PathBuf;

const LOG: &str = "teka-crash.log";
const NEW: &str = "teka-crash.new";
/// The log does not grow without limit: above 256 KB the last 128 KB stay.
const MAX: u64 = 256 * 1024;

pub fn path() -> PathBuf {
    crate::config::data_dir().join(LOG)
}

fn new_path() -> PathBuf {
    crate::config::data_dir().join(NEW)
}

/// Turn the logging on (at the start of `main`, after the service modes).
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
        let mut text = format!("Panic in thread “{}”: {msg}\nPlace: {place}\n", thread.name().unwrap_or("?"));
        // a release build has no symbols (strip) — the list of frames gives nothing then
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let ours: Vec<&str> = bt.lines().filter(|l| l.contains("teka::")).take(30).collect();
        if !ours.is_empty() {
            text.push_str("Stack:\n");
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

/// A fatal exception (an access violation and so on): the code, the address and the offset from the start of the
/// module.
unsafe extern "system" fn on_exception(info: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW};
    const FROM_ADDRESS: u32 = 0x4; // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let mut text = String::from("Crash (Windows exception)\n");
    if let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
        let addr = rec.ExceptionAddress as usize;
        text.push_str(&format!("Code: 0x{:08X}, address 0x{addr:X}\n", rec.ExceptionCode as u32));
        let mut m = std::ptr::null_mut();
        if GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, addr as *const u16, &mut m) != 0 {
            let mut buf = [0u16; 260];
            let n = GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) as usize;
            let name = String::from_utf16_lossy(&buf[..n]);
            let name = name.rsplit('\\').next().unwrap_or("").to_string();
            text.push_str(&format!("Module: {name} + 0x{:X}\n", addr - m as usize));
        }
    }
    record(&text);
    0 // EXCEPTION_CONTINUE_SEARCH — then Windows ends the process as usual
}

/// What the window thread is doing now — for the entry about a hang.
static DOING: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn doing(what: String) {
    if let Ok(mut g) = DOING.lock() {
        *g = what;
    }
}

/// Whether the window responds (an empty message, no action). An error other than a timeout — the window no longer
/// exists.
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

/// Watch the main window: no response for over 2 s — an entry in the log, over ≈ 10 s — also a mark for the next
/// start (such a program is usually closed by Windows or the user).
pub fn watch_hangs() {
    use std::time::{Duration, Instant};
    let _ = std::thread::Builder::new().name("watchdog".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        let h = crate::system::main_window() as usize;
        let t = Instant::now();
        // the check took much longer than its timeout — the whole computer was asleep, not the window
        if h == 0 || responds(h, 2000) || t.elapsed() > Duration::from_secs(4) {
            continue;
        }
        // a hidden window (background mode, the first frames after autostart while the computer is still loading):
        // the user does not see the pause — into the log only if it is longer than 10 s (0.46.18)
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
        // separate from the entry: the window thread holds this lock no longer than it takes to write a line
        let what = DOING.try_lock().map(|g| g.clone()).unwrap_or_default();
        let entry = format!("{}The window has not responded for over 2 s\nLast action: {}\nStack of the window thread (module + offset):\n{}\n", header(), if what.is_empty() { "—" } else { &what }, window_stack(h));
        append(&entry);
        let mut marked = false;
        while !responds(h, 500) {
            if !marked && t.elapsed() > Duration::from_secs(10) {
                marked = true;
                let _ = std::fs::write(new_path(), entry.as_bytes());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // Teka is alive — nothing to show to the next start
        let _ = std::fs::remove_file(new_path());
        append(&format!("The window responds again, the hang lasted {:.1} s\n\n", t.elapsed().as_secs_f32()));
    });
}

/// Return addresses from the stack of the window thread. While the thread is stopped, allocate and lock nothing: it
/// may be holding the heap lock.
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

/// The module an address belongs to and the offset from its start.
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
    format!("=== {now} · Teka {} · {} ===\n", crate::update::current(), std::env::consts::ARCH)
}

/// Append an entry to the log and the mark for the next start.
pub fn record(body: &str) {
    let entry = format!("{}{body}\n", header());
    append(&entry);
    let _ = std::fs::write(new_path(), entry.as_bytes());
}

/// An entry without a message at the next start (diagnostics, like short freezes).
pub fn note(body: &str) {
    append(&format!("{}{body}\n", header()));
}

/// Continuous frames without input (0.46.13): after hours of work the window sometimes drew frame after frame (≈ 70
/// % of a core) and grew in memory, and it could not be reproduced. If frames go on for a minute without any input,
/// the places in the code that asked for a repaint are written to the log (no more than once an hour)
/// (`Context::repaint_causes` — the file and line of every `request_repaint`). Slow frames (fewer than `MIN_FPS` per
/// second: timers, screenshots of the window by another program) are not logged (0.46.24).
#[derive(Default)]
pub struct RepaintWatch {
    last: Option<std::time::Instant>,
    since: Option<std::time::Instant>,
    frames: u32,
    causes: std::collections::HashMap<String, u32>,
    written: Option<std::time::Instant>,
}

impl RepaintWatch {
    /// Below this rate continuous frames are not a problem (real cases are hundreds of frames per second).
    const MIN_FPS: u64 = 10;

    /// Call once per frame of the main window.
    pub fn frame(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        let input = ctx.input(|i| !i.events.is_empty() || i.pointer.any_down() || i.pointer.is_moving());
        let gap = self.last.map_or(f32::MAX, |t| now.duration_since(t).as_secs_f32());
        self.last = Some(now);
        // a long job shows its progress all the time: nothing is wrong
        if input || gap > 0.5 || crate::copier::current().is_some() {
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
            note(&format!("Endless frames without input: {} frames in {secs} s\nRepaint requests:\n{list}", self.frames));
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
        let tail = &b[b.len().saturating_sub((MAX / 2) as usize)..];
        // from the start of the nearest entry
        let s = String::from_utf8_lossy(tail);
        let start = s.find("=== ").unwrap_or(0);
        let _ = std::fs::write(p, &s.as_bytes()[start..]);
    }
}

/// The entry about the crash of the previous run (once): read it and remove the mark.
pub fn take_new() -> Option<String> {
    let p = new_path();
    let s = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    (!s.trim().is_empty()).then_some(s)
}

/// The whole log (for “Help → Crash log”), the newest entries on top.
pub fn read_all() -> String {
    let s = std::fs::read_to_string(path()).unwrap_or_default();
    let mut entries: Vec<&str> = s.split("=== ").filter(|e| !e.trim().is_empty()).collect();
    entries.reverse();
    entries.iter().map(|e| format!("=== {e}")).collect()
}

/// Separate entries of the log (each starts with “=== ”), in the same order as in the text.
pub fn entries(text: &str) -> Vec<String> {
    text.split("=== ").filter(|e| !e.trim().is_empty()).map(|e| format!("=== {}", e.trim_end())).collect()
}

/// An entry for showing as a card (0.46.8): what happened, when, which version, the summary and the details.
pub struct Card {
    pub what: String,
    pub when: String,
    pub version: String,
    /// “the hang lasted 2.3 s” and so on — the last line, if it is a summary.
    pub note: Option<String>,
    pub details: String,
}

impl Card {
    pub fn from(entry: &str) -> Card {
        let lines: Vec<&str> = entry.trim_end().lines().collect();
        // the header “=== date · Тека 0.46.3 · x86_64 ===”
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

/// The longest message text in an address: GitHub does not open a longer address (about 8 KB).
const ISSUE_BODY_MAX: usize = 6000;

/// The line about the system in the form of an issue. In English for all: it is read by those who mend.
pub fn system_line() -> String {
    let kind = if crate::install::is_installed() { "installed" } else { "portable" };
    let admin = if crate::system::is_admin() { ", as administrator" } else { "" };
    format!("Teka {} ({kind}{admin}), {}, language {}", crate::update::current(), crate::system::windows_version(), crate::i18n::code())
}

/// The form “Something does not work” in Teka's repository (`.github/ISSUE_TEMPLATE/bug_report.yml`), filled in as far as Teka can:
/// the line about the system and, from the crash log, the entry of the crash. The names in the address are the `id`s of the fields
/// of the form (test `form_has_our_fields`). An entry that is too long is cut at the end (the stack); it is copied whole separately.
pub fn issue_url(report: Option<&str>) -> String {
    let base = format!("https://github.com/{}/issues/new?template=bug_report.yml&system={}", crate::update::REPO, enc(&system_line()));
    let Some(entry) = report.and_then(|r| entries(r).into_iter().next()) else { return base };
    let lines: Vec<&str> = entry.lines().collect();
    // the header “=== date · Teka 0.46.3 · x86_64 ===”, then — what happened
    let version = lines.first().and_then(|h| h.split(" · ").nth(1)).unwrap_or("");
    let what = lines.get(1).map(|l| l.trim()).unwrap_or("");
    let mut title: String = format!("{what} ({version})").chars().take(120).collect();
    if what.is_empty() {
        title = "Crash report".to_string();
    }
    let log = |n: usize| {
        let mut b = lines[..n].join("\n");
        if n < lines.len() {
            b += "\n";
            b += crate::i18n::t("(звіт обрізано — повний скопійовано, вставте його сюди: Ctrl+V)");
        }
        b
    };
    let mut n = lines.len();
    while n > 2 && enc(&log(n)).len() > ISSUE_BODY_MAX {
        n -= 1;
    }
    format!("{base}&title={}&log={}", enc(&title), enc(&log(n)))
}

/// Percent encoding for an address: only Latin letters, digits and `-_.~` stay.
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
        let url = super::issue_url(Some(&report));
        assert!(url.starts_with(&format!("https://github.com/{}/issues/new?template=bug_report.yml&system=Teka%20", crate::update::REPO)), "{url}");
        assert!(url.len() < 8000, "{}", url.len());
        let field = |url: &str, id: &str| url.split('&').find_map(|p| p.strip_prefix(&format!("{id}="))).map(crate::ftp::pct_decode);
        assert_eq!(field(&url, "title").unwrap(), "Вікно не відповідає понад 2 с (Тека 0.46.3)");
        let log = field(&url, "log").unwrap();
        assert!(log.starts_with("=== 12.12.2026 02:35") && log.contains("Teka.exe + 0x0\n") && !log.contains("старе"));
        assert!(log.contains("Ctrl+V"), "довгий звіт обрізано й про це сказано");
        // a short report — in full, without a note
        let short = field(&super::issue_url(Some("=== d · Тека 1 · x ===\nпанік\n  a.dll + 0x1\n")), "log").unwrap();
        assert!(short.ends_with("  a.dll + 0x1"), "{short}");
        // without a crash — only the line about the system
        let plain = super::issue_url(None);
        assert!(field(&plain, "log").is_none() && field(&plain, "title").is_none());
        assert!(field(&plain, "system").unwrap().contains(", Windows 1"), "{plain}");
    }

    /// GitHub leaves out silently what the form does not have.
    #[test]
    fn form_has_our_fields() {
        let form = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/ISSUE_TEMPLATE/bug_report.yml")).unwrap();
        for id in ["system", "log"] {
            assert!(form.contains(&format!("    id: {id}")), "{id}");
        }
    }

    #[test]
    fn panic_hook_writes_entry() {
        // the entry goes to the data folder of the test exe; check only the format of the header
        let h = super::header();
        assert!(h.starts_with("=== ") && h.contains("Teka "));
    }
}
