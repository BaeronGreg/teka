//! Локальний журнал збоїв (0.44.4): паніки й аварійні винятки Windows пишуться в `teka-crash.log`
//! у теці даних (`config::data_dir()`); нікуди не надсилаються. Після збою поруч лишається
//! `teka-crash.new` з останнім записом — наступний запуск показує його у вікні (`take_new`).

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

fn header() -> String {
    let now = crate::win::local_time_string(std::time::SystemTime::now()).unwrap_or_default();
    format!("=== {now} · Тека {} · {} ===\n", crate::update::current(), std::env::consts::ARCH)
}

/// Дописати запис у журнал і позначку для наступного запуску.
pub fn record(body: &str) {
    let entry = format!("{}{body}\n", header());
    let p = path();
    trim(&p);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(entry.as_bytes());
    }
    let _ = std::fs::write(new_path(), entry.as_bytes());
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

#[cfg(test)]
mod tests {
    #[test]
    fn panic_hook_writes_entry() {
        // запис іде в теку даних тестового exe; перевіряємо лише формат шапки
        let h = super::header();
        assert!(h.starts_with("=== ") && h.contains("Тека "));
    }
}
