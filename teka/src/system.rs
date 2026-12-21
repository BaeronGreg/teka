//! Інтеграція з Windows: один примірник (named pipe), глобальна гаряча клавіша, заміна Провідника
//! (реєстр HKCU, оборотно), перезапуск від адміністратора, запуск власних команд.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::win::wide;

/// Канал окремий для кожної копії exe (за шляхом): тестова збірка не заважає робочій «Теці».
fn pipe_name() -> String {
    // «teka2» (0.44.8): новий протокол з відповіддю; канали старих версій, що лишилися від завислих
    // процесів, з цією назвою не перетинаються
    pipe_name_v("teka2")
}

/// Канал версій до 0.44.8 (лише для «--quit» установника, якщо працює стара «Тека»).
fn legacy_pipe_name() -> String {
    pipe_name_v("teka")
}

fn pipe_name_v(prefix: &str) -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut h: u32 = 0x811c_9dc5; // FNV-1a
    for b in exe.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    format!(r"\\.\pipe\{prefix}-{}-{h:08x}", std::env::var("USERNAME").unwrap_or_default())
}

/// Перший байт повідомлення «відповідай» (0.44.8): сервер пише у відповідь `ACK` і лише тоді вважається живим.
const ACK: u8 = 0x06;

/// Передати шлях уже запущеній «Теці». true — «Тека» відповіла (цей процес можна завершити).
///
/// Процес «Теки», що завис на виході (лишився один потік, вікна вже немає), тримає канал: раніше
/// повідомлення йшло йому, новий запуск завершувався — і «Теки» не було зовсім (так зникала «Тека» після
/// кнопки «Адмін»). Тепер без відповіді за 3 с канал вважається мертвим; завислий примірник каналу
/// «з'їдає» лише одне з'єднання, тому спроб кілька. Зайнятий канал (багато запусків водночас) спробою
/// не рахується: на вільний чекаємо до 4 с (0.47).
pub fn send_to_running(msg: &str) -> bool {
    if msg == "--quit" {
        legacy_quit();
    }
    let t0 = std::time::Instant::now();
    let mut tries = 0;
    while tries < 8 {
        match send_once(msg) {
            Sent::Yes => return true,
            Sent::NoReply => tries += 1, // з'єдналися, але відповіді немає — спробувати інший примірник каналу
            Sent::Busy if t0.elapsed() < std::time::Duration::from_secs(4) => {}
            Sent::Busy | Sent::NoPipe => return false, // усі примірники зависли або каналу немає — «Тека» не працює
        }
    }
    false
}

/// Чим скінчилася одна спроба передати повідомлення.
enum Sent {
    Yes,
    NoReply,
    Busy,
    NoPipe,
}

/// «--quit» старій «Теці» (до 0.44.8) за старим протоколом — без відповіді.
fn legacy_quit() {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, WriteFile, OPEN_EXISTING};
    unsafe {
        let h = CreateFileW(wide(&legacy_pipe_name()).as_ptr(), 0x4000_0000, 0, null(), OPEN_EXISTING, 0, null_mut());
        if h != INVALID_HANDLE_VALUE {
            let mut n = 0u32;
            WriteFile(h, b"--quit".as_ptr(), 6, &mut n, null_mut());
            CloseHandle(h);
        }
    }
}

/// Одна спроба передати повідомлення.
fn send_once(msg: &str) -> Sent {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, WriteFile, OPEN_EXISTING};
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    unsafe {
        // GENERIC_READ | GENERIC_WRITE
        let name = wide(&pipe_name());
        let h = CreateFileW(name.as_ptr(), 0xC000_0000, 0, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return match windows_sys::Win32::Foundation::GetLastError() {
                // примірник каналу старої версії (лише для запису) — можливо, завислий процес; спробувати інший
                5 => Sent::NoReply,
                // усі примірники зайняті — зачекати на вільний
                231 => {
                    windows_sys::Win32::System::Pipes::WaitNamedPipeW(name.as_ptr(), 500);
                    Sent::Busy
                }
                _ => Sent::NoPipe,
            };
        }
        // дозволити «Теці», що вже працює (зокрема з правами адміністратора), вийти на передній план
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
        let mut b = vec![ACK];
        b.extend_from_slice(msg.as_bytes());
        let mut n = 0u32;
        let mut ok = WriteFile(h, b.as_ptr(), b.len() as u32, &mut n, null_mut()) != 0;
        if ok {
            ok = false;
            let t0 = std::time::Instant::now();
            while t0.elapsed() < std::time::Duration::from_secs(3) {
                let mut avail = 0u32;
                if PeekNamedPipe(h, null_mut(), 0, null_mut(), &mut avail, null_mut()) == 0 {
                    break; // сервер закрив канал без відповіді
                }
                if avail > 0 {
                    let mut r = [0u8; 4];
                    ok = ReadFile(h, r.as_mut_ptr(), 4, &mut n, null_mut()) != 0 && n > 0 && r[0] == ACK;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        CloseHandle(h);
        if ok { Sent::Yes } else { Sent::NoReply }
    }
}

/// Права каналу (0.44.7): канал «Теки», запущеної з правами адміністратора, має високий рівень
/// цілісності, і звичайні запуски не могли в нього писати — відкривалася друга «Тека» (два значки
/// в треї). Тому доступ явно: SYSTEM, адміністратори й поточний користувач; мітка — середній рівень.
fn pipe_sddl(user_sid: &str) -> String {
    format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user_sid})S:(ML;;NW;;;ME)")
}

/// SID поточного користувача рядком («S-1-5-21-…»).
pub fn user_sid() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let mut len = 0u32;
        GetTokenInformation(tok, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as _, len, &mut len) != 0;
        CloseHandle(tok);
        if !ok {
            return None;
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut s) == 0 || s.is_null() {
            return None;
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let r = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s as _);
        Some(r)
    }
}

/// Дескриптор безпеки каналу (живе весь час роботи процесу).
fn pipe_security() -> Option<windows_sys::Win32::Security::PSECURITY_DESCRIPTOR> {
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    let sddl = wide(&pipe_sddl(&user_sid()?));
    let mut sd = null_mut();
    unsafe { (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) != 0).then_some(sd) }
}

/// Сервер: приймає шляхи від інших запусків, кладе їх у `inbox` і виводить вікно на передній план.
pub fn start_server(ctx: egui::Context, inbox: Arc<Mutex<Vec<String>>>) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe};
    std::thread::Builder::new()
        .name("pipe".into())
        .spawn(move || {
            let sd = pipe_security();
            let sa = windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.unwrap_or(null_mut()),
                bInheritHandle: 0,
            };
            let sa_ptr = if sd.is_some() { &sa as *const _ } else { null() };
            let name = wide(&pipe_name());
            // PIPE_ACCESS_DUPLEX (відповідь `ACK`), PIPE_TYPE_BYTE|PIPE_WAIT, PIPE_UNLIMITED_INSTANCES
            let create = || {
                let h = unsafe { CreateNamedPipeW(name.as_ptr(), 3, 0, 255, 64, 8192, 0, sa_ptr) };
                (!h.is_null() && h as isize != -1).then_some(h)
            };
            // Новий примірник каналу — до закриття попереднього (0.47): інакше між ними каналу на мить
            // немає, і запуск, що трапився саме тоді, вважав «Теку» незапущеною й відкривав другу.
            let mut next = create();
            while let Some(h) = next.or_else(&create) {
            unsafe {
                let ok = ConnectNamedPipe(h, null_mut()) != 0 || std::io::Error::last_os_error().raw_os_error() == Some(535);
                if ok {
                    let mut buf = vec![0u8; 8192];
                    let mut n = 0u32;
                    if ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) != 0 || n > 0 {
                        let mut msg = &buf[..n as usize];
                        // новий запуск чекає на відповідь: «Тека» жива (старі версії її не просять)
                        if msg.first() == Some(&ACK) {
                            msg = &msg[1..];
                            let mut w = 0u32;
                            WriteFile(h, [ACK].as_ptr(), 1, &mut w, null_mut());
                            FlushFileBuffers(h);
                        }
                        let s = String::from_utf8_lossy(msg).into_owned();
                        // «--background» (автозапуск, коли «Тека» вже працює) — нічого не показувати
                        if s == "--background" {
                        // «--quit» (видалення програми): завершитися остаточно, а не сховатися у фон
                        } else if s == "--quit" {
                            crate::background::request_quit();
                            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                            ctx.request_repaint();
                            // сховане вікно кадрів не малює, і команда вище не виконується — закрити через Windows
                            let w = main_window();
                            if !w.is_null() {
                                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(w as _, 0x0010, 0, 0); // WM_CLOSE
                            }
                        } else {
                            inbox.lock().unwrap().push(s);
                            show_async(&ctx);
                        }
                    }
                }
                next = create();
                DisconnectNamedPipe(h);
                CloseHandle(h);
            }
            }
        })
        .ok();
}

/// Вікно сховано хрестиком у фоновому режимі (`watch_end_session`) — повідомити egui в наступному кадрі.
static CLOSED_TO_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Чи сховали вікно хрестиком від минулого кадру (тоді записати налаштування й надіслати egui `Visible(false)`).
pub fn take_closed_to_tray() -> bool {
    CLOSED_TO_TRAY.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Завершення сеансу Windows (0.42): winit не обробляє WM_QUERYENDSESSION/WM_ENDSESSION, і процес
/// просто завершується — тому головне вікно «підкласується» й недописані налаштування пишуться тут
/// (`config::flush`). Викликати щокадру: підкласує один раз, коли головне вікно вже відоме.
///
/// Той самий підклас ховає вікно хрестиком у фоновому режимі (0.46.13): через egui закриття після
/// кількох годин роботи інколи губилося — вікно реагувало на все, крім хрестика (і `WM_CLOSE`).
/// Тепер вікно ховається тут, до winit, а egui лише дізнається про це (`take_closed_to_tray`).
pub fn watch_end_session() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    static DONE: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn proc_(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize, _id: usize, _data: usize) -> isize {
        const WM_QUERYENDSESSION: u32 = 0x11;
        const WM_ENDSESSION: u32 = 0x16;
        const WM_CLOSE: u32 = 0x10;
        if msg == WM_QUERYENDSESSION || (msg == WM_ENDSESSION && wp != 0) {
            crate::config::flush();
            crate::shellwin::revoke_all();
        }
        if msg == WM_CLOSE && crate::background::hides_on_close() {
            use windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow;
            unsafe { ShowWindow(hwnd as _, 0) }; // SW_HIDE
            CLOSED_TO_TRAY.store(true, std::sync::atomic::Ordering::Relaxed);
            crate::background::wake_ui();
            return 0;
        }
        unsafe { DefSubclassProc(hwnd as _, msg, wp, lp) }
    }
    if DONE.load(Ordering::Relaxed) {
        return;
    }
    let h = main_window();
    if h.is_null() {
        return;
    }
    if unsafe { SetWindowSubclass(h as _, Some(proc_), 0x7E4B, 0) } != 0 {
        DONE.store(true, Ordering::Relaxed);
    }
}

/// Вікно цього процесу з таким заголовком (напр. вікно переглядача).
pub fn window_by_title(title: &str) -> *mut c_void {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId};
    struct Q {
        want: Vec<u16>,
        found: HWND,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let q = &mut *(l as *mut Q);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == std::process::id() {
            let mut buf = [0u16; 1024];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 1024).max(0) as usize;
            if buf[..n] == q.want[..] {
                q.found = h;
                return 0;
            }
        }
        1
    }
    let mut q = Q { want: title.encode_utf16().collect(), found: std::ptr::null_mut() };
    unsafe {
        EnumWindows(Some(cb), &mut q as *mut Q as LPARAM);
    }
    q.found as *mut c_void
}

/// Головне вікно цього процесу (клас вікна winit — «Window Class»).
/// Головне вікно, запам'ятоване на старті (вікна переглядача мають той самий клас).
static MAIN: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(null_mut());
/// Вікно показано ззовні (трей, робочий стіл, гаряча клавіша) — egui має дізнатися про це (`take_shown`).
static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Запам'ятати головне вікно (викликати в `App::new`, поки інших вікон ще немає).
pub fn remember_main() {
    MAIN.store(find_main_window(), std::sync::atomic::Ordering::Relaxed);
}

/// Чи показали вікно ззовні від минулого кадру (тоді надіслати egui `Visible(true)`).
pub fn take_shown() -> bool {
    SHOWN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Привернути увагу: блимати кнопкою головного вікна на панелі задач, доки його не відкриють
/// (лише коли «Тека» не на передньому плані — напр. копіювання чекає на відповідь).
pub fn flash_main() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FlashWindowEx, GetForegroundWindow, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY};
    let h = main_window();
    if h.is_null() || unsafe { GetForegroundWindow() } as *mut c_void == h {
        return;
    }
    let fi = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: h as _, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
    unsafe { FlashWindowEx(&fi) };
}

/// Звичайне (не розгорнуте) місце головного вікна в пікселях екрана — те, що Windows відновлює
/// після «Відновити»; не залежить від масштабу інтерфейсу.
pub fn main_placement() -> Option<[i32; 4]> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, WINDOWPLACEMENT};
    let h = main_window();
    if h.is_null() {
        return None;
    }
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h as _, &mut wp) } == 0 {
        return None;
    }
    let r = wp.rcNormalPosition;
    (r.right - r.left >= 300 && r.bottom - r.top >= 200).then_some([r.left, r.top, r.right, r.bottom])
}

/// Поставити головне вікно на збережене місце (стан — розгорнуте чи ні — не змінюється; сховане
/// лишається схованим). Місце, що не потрапляє на жоден монітор (монітор відключили), пропускається.
pub fn restore_placement(r: [i32; 4]) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsWindowVisible, SetWindowPlacement, SW_HIDE, WINDOWPLACEMENT};
    let h = main_window();
    let rect = RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] };
    if h.is_null() || rect.right - rect.left < 300 || rect.bottom - rect.top < 200 {
        return;
    }
    if unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null() {
        return;
    }
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h as _, &mut wp) } == 0 {
        return;
    }
    wp.rcNormalPosition = rect;
    wp.flags = 0;
    if unsafe { IsWindowVisible(h as _) } == 0 {
        wp.showCmd = SW_HIDE as u32;
    }
    unsafe { SetWindowPlacement(h as _, &wp) };
}

pub fn main_window() -> *mut c_void {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
    let h = MAIN.load(std::sync::atomic::Ordering::Relaxed);
    if !h.is_null() && unsafe { IsWindow(h as _) } != 0 {
        return h;
    }
    find_main_window()
}

fn find_main_window() -> *mut c_void {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowThreadProcessId};
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == std::process::id() {
            let mut buf = [0u16; 64];
            let n = GetClassNameW(h, buf.as_mut_ptr(), 64);
            if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "Window Class" {
                *(l as *mut HWND) = h;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = null_mut();
    unsafe {
        EnumWindows(Some(cb), &mut found as *mut HWND as LPARAM);
    }
    found as *mut c_void
}

/// `bring_to_front` в окремому потоці: виклики Win32 до вікна чекають на його потік, і якщо той зайнятий,
/// канал переставав відповідати — новий запуск вважав «Теку» мертвою й відкривав другу.
pub fn show_async(ctx: &egui::Context) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        ctx.request_repaint();
        return; // вікно вже виводиться
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        bring_to_front();
        BUSY.store(false, Ordering::Release);
        ctx.request_repaint();
    });
}

/// Показати головне вікно (зокрема сховане у фоновому режимі) і вивести на передній план.
pub fn bring_to_front() {
    raise_window(main_window());
}

/// Teka's window under the cursor (a second one too), or the main one.
pub fn window_under_cursor() -> *mut c_void {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, GetWindowThreadProcessId, WindowFromPoint, GA_ROOT};
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        let mut pid = 0;
        GetCursorPos(&mut p);
        let h = GetAncestor(WindowFromPoint(p), GA_ROOT);
        GetWindowThreadProcessId(h, &mut pid);
        if !h.is_null() && pid == GetCurrentProcessId() { h as _ } else { main_window() }
    }
}

/// Show one of Teka's windows and bring it to the foreground.
pub fn raise_window(h: *mut c_void) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    };
    if h.is_null() {
        return;
    }
    unsafe {
        if IsWindowVisible(h as _) == 0 {
            ShowWindow(h as _, 5); // SW_SHOW
            SHOWN.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if IsIconic(h as _) != 0 {
            ShowWindow(h as _, 9); // SW_RESTORE
        }
        // Windows не дає фоновому процесу забирати фокус: тимчасово приєднатися до черги вводу
        // вікна, що зараз на передньому плані (робочий стіл, трей).
        let fg = GetForegroundWindow();
        let ft = GetWindowThreadProcessId(fg, null_mut());
        let me = GetCurrentThreadId();
        let attach = !fg.is_null() && ft != 0 && ft != me && AttachThreadInput(me, ft, 1) != 0;
        BringWindowToTop(h as _);
        SetForegroundWindow(h as _);
        if attach {
            AttachThreadInput(me, ft, 0);
        }
    }
}

/// Глобальна гаряча клавіша Ctrl+Alt+E: виводить «Теку» на передній план з будь-якої програми.
pub struct Hotkey {
    tid: u32,
}

impl Hotkey {
    pub fn start(ctx: egui::Context) -> Result<Hotkey, String> {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("hotkey".into())
            .spawn(move || unsafe {
                // MOD_ALT | MOD_CONTROL | MOD_NOREPEAT, 'E'
                if RegisterHotKey(null_mut(), 1, 0x1 | 0x2 | 0x4000, 0x45) == 0 {
                    let _ = tx.send(Err(crate::i18n::t("Ctrl+Alt+E уже зайнята іншою програмою").to_string()));
                    return;
                }
                let _ = tx.send(Ok(GetCurrentThreadId()));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    if msg.message == 0x312 {
                        // WM_HOTKEY
                        bring_to_front();
                        ctx.request_repaint();
                    }
                }
                UnregisterHotKey(null_mut(), 1);
            })
            .map_err(|e| e.to_string())?;
        let tid = rx.recv().map_err(|e| e.to_string())??;
        Ok(Hotkey { tid })
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW;
        unsafe {
            PostThreadMessageW(self.tid, 0x12, 0, 0); // WM_QUIT
        }
    }
}

// ---------------------------------------------------------------- заміна Провідника (HKCU)

const WIN_E_KEY: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

pub(crate) fn reg_set(key: &str, name: Option<&str>, val: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let v = wide(val);
    let n = name.map(wide);
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            n.as_ref().map_or(null(), |x| x.as_ptr()),
            REG_SZ,
            v.as_ptr() as *const c_void,
            (v.len() * 2) as u32,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося записати в реєстр ({key}), код {r}", key, r))
    }
}

pub(crate) fn reg_set_dword(key: &str, name: &str, val: u32) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), REG_DWORD, &val as *const u32 as *const c_void, 4) };
    if r == 0 {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося записати в реєстр ({key}), код {r}", key, r))
    }
}

fn reg_get_default(key: &str) -> Option<String> {
    reg_get(key, None)
}

pub(crate) fn reg_get(key: &str, name: Option<&str>) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let n = name.map(wide);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), n.as_ref().map_or(null(), |x| x.as_ptr()), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as _, &mut size) };
    (r == 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
}

pub(crate) fn reg_delete_tree(key: &str) {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr());
    }
}

fn reg_delete_default(key: &str) {
    reg_delete_value(key, None);
}

pub(crate) fn reg_delete_value(key: &str, name: Option<&str>) {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};
    let n = name.map(wide);
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), n.as_ref().map_or(null(), |x| x.as_ptr()));
    }
}

pub fn explorer_replaced() -> bool {
    reg_get_default(r"Software\Classes\Directory\shell").is_some_and(|v| is_our_default(&v))
}

/// Типові дії тек: у вікні Провідника видно лише «tekahere» (відкрити там само, 0.44.18), деінде — «teka».
const DEFAULT_VERBS: &str = "tekahere,teka";

fn is_our_default(v: &str) -> bool {
    v == "teka" || v == DEFAULT_VERBS
}

pub fn win_e_replaced() -> bool {
    reg_get(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None).is_some()
}

fn exe_str() -> Result<String, String> {
    Ok(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned())
}

/// Команда дієслова «teka» для тек і дисків. `--from-shell` — щоб запуск знав, що його відкрила
/// оболонка (для тек-винятків, `shell_passthrough`).
fn folder_command(exe: &str) -> String {
    format!("\"{exe}\" --from-shell \"%1\"")
}

/// Те саме для «tekahere»: запит із вікна Провідника лишається в ньому (`explorer_here`).
fn here_command(exe: &str) -> String {
    format!("\"{exe}\" --from-shell --here \"%1\"")
}

/// Теку відкривають подвійним кліком у вікні Провідника, яке користувач відкрив сам, — перейти в неї в
/// тому ж вікні (0.44.18). false — запит не з вікна Провідника або перейти не вдалося: відкриває «Тека».
pub fn explorer_here(path: &str) -> bool {
    use windows::core::{w, Interface};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, IServiceProvider, CLSCTX_ALL};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{IShellBrowser, IShellWindows, IWebBrowser2, SID_STopLevelBrowser, ShellWindows};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetForegroundWindow};
    unsafe {
        let fg = GetForegroundWindow();
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf).max(0) as usize;
        if !matches!(String::from_utf16_lossy(&buf[..n]).as_str(), "CabinetWClass" | "ExploreWClass") {
            return false;
        }
        crate::win::com_init();
        // у Windows 11 вікно має кілька вкладок з одним HWND; активна — перша за порядком
        let tab = FindWindowExW(Some(fg), None, w!("ShellTabWindowClass"), None).ok().filter(|h| !h.is_invalid());
        let Ok(sw) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else { return false };
        for i in 0..sw.Count().unwrap_or(0) {
            let Ok(wb) = sw.Item(&VARIANT::from(i)).and_then(|d| d.cast::<IWebBrowser2>()) else { continue };
            if !wb.HWND().is_ok_and(|h| HWND(h.0 as _) == fg) {
                continue;
            }
            if let Some(tab) = tab {
                let own = wb.cast::<IServiceProvider>().and_then(|s| s.QueryService::<IShellBrowser>(&SID_STopLevelBrowser)).and_then(|b| b.GetWindow());
                if own.ok() != Some(tab) {
                    continue;
                }
            }
            // «Цей ПК», Кошик — «::{CLSID}»
            let url = if path.starts_with("::") { format!("shell:{path}") } else { path.to_string() };
            let e = VARIANT::default();
            return wb.Navigate2(&VARIANT::from(url.as_str()), Some(&e), Some(&e), Some(&e), Some(&e)).is_ok();
        }
    }
    false
}

const ARCHIVE_PROGID: &str = r"Software\Classes\Teka.Archive";
const CAPABILITIES: &str = r"Software\Teka\Capabilities";
const ARCHIVE_EXT: [&str; 10] = ["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab"];

/// Програма з розділу «App Paths» реєстру (туди пишуть себе установники).
pub fn app_path(exe: &str) -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let key = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|h| {
        let mut buf = [0u16; 1024];
        let mut n = std::mem::size_of_val(&buf) as u32;
        let r = unsafe { RegGetValueW(h, key.as_ptr(), std::ptr::null(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut n) };
        let s = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1).min(buf.len())]);
        (r == 0).then(|| PathBuf::from(s.trim_end_matches('\0').trim_matches('"')))
    })
}

/// Зробити «Теку» доступною для архівів: «Відкрити за допомогою» й «Програми за замовчуванням» (0.44.18).
/// Типову програму Windows дозволяє вибрати лише користувачеві — тут її не змінено.
pub fn register_archives(enable: bool) -> Result<(), String> {
    if enable {
        let exe = exe_str()?;
        reg_set(ARCHIVE_PROGID, None, crate::i18n::t("Архів"))?;
        reg_set(&format!(r"{ARCHIVE_PROGID}\shell\open\command"), None, &format!("\"{exe}\" --archive \"%1\""))?;
        reg_set(CAPABILITIES, Some("ApplicationName"), crate::i18n::app_name())?;
        reg_set(CAPABILITIES, Some("ApplicationDescription"), crate::i18n::t("Двопанельний файловий менеджер українською."))?;
        for e in ARCHIVE_EXT {
            reg_set(&format!(r"Software\Classes\.{e}\OpenWithProgids"), Some("Teka.Archive"), "")?;
            reg_set(&format!(r"{CAPABILITIES}\FileAssociations"), Some(&format!(".{e}")), "Teka.Archive")?;
        }
        reg_set(r"Software\RegisteredApplications", Some("Teka"), CAPABILITIES)
    } else {
        for e in ARCHIVE_EXT {
            reg_delete_value(&format!(r"Software\Classes\.{e}\OpenWithProgids"), Some("Teka.Archive"));
        }
        reg_delete_value(r"Software\RegisteredApplications", Some("Teka"));
        reg_delete_tree(CAPABILITIES);
        reg_delete_tree(ARCHIVE_PROGID);
        Ok(())
    }
}

/// Чи веде реєстрація архівів на цей exe.
pub fn archives_registered_here() -> bool {
    exe_str().is_ok_and(|exe| reg_get(&format!(r"{ARCHIVE_PROGID}\shell\open\command"), None).is_some_and(|c| c.to_lowercase().contains(&exe.to_lowercase())))
}

/// Команду в реєстрі переписати на цей exe: лише якщо вона веде сюди ж (старий формат без `--from-shell`)
/// або на exe, якого вже немає (перенесли). Чужу робочу копію (debug-збірка поруч з робочою «Текою») не чіпати.
fn should_refresh(cmd: Option<String>, exe: &str, want: &str) -> bool {
    let Some(cmd) = cmd else { return false };
    if cmd == want {
        return false;
    }
    let reg_exe = cmd.trim_start_matches('"').split('"').next().unwrap_or("").to_string();
    reg_exe.eq_ignore_ascii_case(exe) || !Path::new(&reg_exe).exists()
}

/// Значки робочого столу, що не є теками на диску: «Цей ПК», Кошик, «Мережа». Дієслова тек і дисків на них
/// не діють — потрібні власні в CLSID. Windows передає такий значок як «::{CLSID}» (`Loc::from_shell`).
pub const SHELL_ICONS: [&str; 3] = ["{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "{645FF040-5081-101B-9F08-00AA002F954E}", "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"];

fn icon_root(clsid: &str) -> String {
    format!(r"Software\Classes\CLSID\{clsid}\shell")
}

/// Після оновлення формату команди чи перенесення exe — привести команди заміни Провідника до цього exe.
pub fn refresh_explorer_commands() {
    let Ok(exe) = exe_str() else { return };
    if explorer_replaced() && should_refresh(reg_get(r"Software\Classes\Directory\shell\teka\command", None), &exe, &folder_command(&exe)) {
        let _ = set_explorer_replacement(true);
    }
    // заміну ввімкнено ще до появи значків робочого столу (0.44.16) — дописати їх, якщо вона веде сюди
    let ours = explorer_replaced() && reg_get(r"Software\Classes\Directory\shell\teka\command", None).is_some_and(|c| c.eq_ignore_ascii_case(&folder_command(&exe)));
    if ours && (SHELL_ICONS.iter().any(|c| reg_get(&format!(r"{}\teka\command", icon_root(c)), None).is_none()) || reg_get_default(r"Software\Classes\Directory\shell").as_deref() != Some(DEFAULT_VERBS)) {
        let _ = set_explorer_replacement(true);
    }
    if win_e_replaced() && should_refresh(reg_get(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None), &exe, &format!("\"{exe}\" --show")) {
        let _ = set_win_e(true);
    }
}

/// Win+E відкриває «Теку» (0.42 — окремо від заміни тек).
pub fn set_win_e(enable: bool) -> Result<(), String> {
    if enable {
        let exe = exe_str()?;
        reg_set(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None, &format!("\"{exe}\" --show"))?;
        reg_set(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), Some("DelegateExecute"), "")?;
    } else {
        reg_delete_tree(WIN_E_KEY);
    }
    Ok(())
}

/// Чи шлях — одна з тек-винятків або всередині неї.
/// Шлях з командного рядка оболонки: для диска Windows підставляє `"E:\"`, а `\"` за правилами
/// розбору аргументів — це лапка, тож приходить `E:"` (і «Тека» відкривала поточну теку диска).
pub fn shell_arg(a: &str) -> String {
    let s = a.trim_end_matches('"');
    let b = s.as_bytes();
    if b.len() == 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        return format!("{s}\\");
    }
    s.to_string()
}

pub fn path_excluded(except: &[String], p: &Path) -> bool {
    let s = p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    except.iter().map(|e| e.trim().trim_end_matches('\\').to_lowercase()).filter(|e| !e.is_empty()).any(|e| s == e || s.starts_with(&format!("{e}\\")))
}

/// Тека-виняток, відкрита оболонкою, — передати Провідникові. Якщо та сама тека повернулася до «Теки»
/// протягом 5 с (Провідник знову викликав дієслово), відкрити її в «Теці», щоб не було кола.
pub fn shell_passthrough(p: &str) -> bool {
    let mark = std::env::temp_dir().join("teka-passthrough.txt");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let key = p.to_lowercase();
    if let Ok(s) = std::fs::read_to_string(&mark) {
        if let Some((k, t)) = s.rsplit_once('\t') {
            if k == key && now.saturating_sub(t.parse().unwrap_or(0)) < 5 {
                return false;
            }
        }
    }
    let win = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    if std::process::Command::new(Path::new(&win).join("explorer.exe")).arg(p).spawn().is_err() {
        return false;
    }
    let _ = std::fs::write(&mark, format!("{key}\t{now}"));
    true
}

/// Відкривати теки й диски в «Теці» (лише для поточного користувача; повністю оборотно). Win+E — `set_win_e`.
pub fn set_explorer_replacement(enable: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::SHChangeNotify;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy();
    let roots = [r"Software\Classes\Directory\shell".to_string(), r"Software\Classes\Drive\shell".to_string()];
    for root in roots.into_iter().chain(SHELL_ICONS.iter().map(|c| icon_root(c))) {
        let root = root.as_str();
        if enable {
            reg_set(&format!(r"{root}\teka"), None, crate::i18n::t("Відкрити в «Теці»"))?;
            reg_set(&format!(r"{root}\teka\command"), None, &folder_command(&exe))?;
            reg_set(&format!(r"{root}\tekahere"), None, crate::i18n::t("Відкрити"))?;
            reg_set(&format!(r"{root}\tekahere"), Some("OnlyInBrowserWindow"), "")?;
            reg_set(&format!(r"{root}\tekahere\command"), None, &here_command(&exe))?;
            reg_set(root, None, DEFAULT_VERBS)?;
        } else {
            reg_delete_tree(&format!(r"{root}\teka"));
            reg_delete_tree(&format!(r"{root}\tekahere"));
            if reg_get_default(root).is_some_and(|v| is_our_default(&v)) {
                reg_delete_default(root);
            }
        }
    }
    unsafe {
        SHChangeNotify(0x0800_0000, 0, null(), null()); // SHCNE_ASSOCCHANGED
    }
    Ok(())
}

/// Перезапустити від імені адміністратора (запит UAC). true — новий процес запущено.
/// Дочекатися завершення процесу (не довше `ms` мілісекунд).
pub fn wait_pid(pid: u32, ms: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        // PROCESS_TERMINATE: якщо попередній примірник так і не завершився (завис на виході), зупинити
        // його — інакше цей запуск знайде його канал і вийде, і «Теки» не буде зовсім (0.44.4)
        const PROCESS_TERMINATE: u32 = 0x0001;
        let h = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        let h = if h.is_null() { OpenProcess(SYNCHRONIZE, 0, pid) } else { h };
        if !h.is_null() {
            // процес, що завис на виході, ніколи не стає «сигнальним», але код виходу вже має —
            // тоді не чекати 15 с (0.44.8)
            let t0 = std::time::Instant::now();
            loop {
                if WaitForSingleObject(h, 100) == 0 {
                    break;
                }
                let mut code = 0u32;
                if windows_sys::Win32::System::Threading::GetExitCodeProcess(h, &mut code) != 0 && code != 259 {
                    break; // STILL_ACTIVE = 259
                }
                if t0.elapsed().as_millis() as u32 >= ms {
                    windows_sys::Win32::System::Threading::TerminateProcess(h, 1);
                    WaitForSingleObject(h, 3000);
                    break;
                }
            }
            CloseHandle(h);
        }
    }
}

/// Запустити «Теку» знову й вийти: новий примірник чекає, поки цей завершиться (`--after`).
pub fn restart() -> ! {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(format!("--after={}", std::process::id())).spawn();
    }
    quit_now()
}

/// Негайно завершити процес (перезапуск): налаштування вже збережено. `process::exit` не викликає Drop
/// і інколи висне на виході (DLL_PROCESS_DETACH драйвера/COM) — процес лишався, і новий примірник
/// бачив його канал (0.44.4). Тому: значок трею, реєстрації вікна оболонки — самим, далі TerminateProcess.
/// Викликати з потоку вікна (реєстрації `shellwin` — thread_local).
pub fn quit_now() -> ! {
    crate::background::remove_tray();
    crate::archive::clean_temp(true);
    crate::shellwin::revoke_all();
    unsafe {
        windows_sys::Win32::System::Threading::TerminateProcess(windows_sys::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

/// Перезапуск від імені адміністратора (0.44.3). Запит UAC — в окремому потоці: ShellExecute з
/// «runas» не повертається, поки відкрито вікно UAC, і в потоці вікна «Тека» на цей час завмирала.
/// Новий примірник отримує `--after=<pid>` і чекає, поки цей завершиться, — інакше він бачив канал
/// старого, просив його «показатися» й виходив, а старий тим часом закривався: «Тека» зникала.
/// Після згоди процес завершується (налаштування збережено до виклику); відмову видно в `take_admin_cancelled`.
pub fn restart_as_admin(ctx: &egui::Context) {
    let Ok(exe) = std::env::current_exe() else { return ADMIN_CANCELLED.store(true, std::sync::atomic::Ordering::Relaxed) };
    let owner = main_window() as usize;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let ok = crate::win::run_verb_owned("runas", &exe.to_string_lossy(), &format!("--after={}", std::process::id()), owner as _);
        // завершення — у потоці вікна (`take_admin_started` → `quit_now`)
        if ok { &ADMIN_STARTED } else { &ADMIN_CANCELLED }.store(true, std::sync::atomic::Ordering::Relaxed);
        ctx.request_repaint();
    });
}

static ADMIN_CANCELLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ADMIN_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Копію з правами адміністратора запущено — цей примірник має завершитися.
pub fn take_admin_started() -> bool {
    ADMIN_STARTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Запит прав адміністратора відхилено (один раз після відмови).
pub fn take_admin_cancelled() -> bool {
    ADMIN_CANCELLED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Чи запущено з правами адміністратора.
pub fn is_admin() -> bool {
    use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
    unsafe { IsUserAnAdmin() != 0 }
}

/// Власна кнопка: програма й аргументи з підстановками {path} {name} {dir}.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomCmd {
    pub label: String,
    pub program: String,
    pub args: String,
    /// Гаряча клавіша кнопки («Ctrl+Alt+N»), порожньо — немає.
    #[serde(default)]
    pub key: String,
    /// Показувати також у меню «Інструменти».
    #[serde(default)]
    pub in_menu: bool,
    /// Не показувати на панелі інструментів (лише меню/клавіша).
    #[serde(default)]
    pub hide_bar: bool,
    /// Показувати в контекстному меню (правий клік по файлах і порожньому місцю теки), 0.34.
    #[serde(default)]
    pub in_ctx: bool,
}

/// Аргументи власної кнопки з підстановками {path} {name} {dir}.
pub fn expand_args(args: &str, selection: &[std::path::PathBuf], dir: Option<&Path>) -> String {
    let quoted: Vec<String> = selection.iter().map(|p| format!("\"{}\"", p.display())).collect();
    let name = selection.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let d = dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    args.replace("{path}", &quoted.join(" ")).replace("{name}", &name).replace("{dir}", &format!("\"{d}\""))
}

pub fn run_custom(c: &CustomCmd, selection: &[std::path::PathBuf], dir: Option<&Path>) -> Result<(), String> {
    let args = expand_args(&c.args, selection, dir);
    if crate::win::run_verb("open", &crate::win::expand_env(&c.program), &args, dir) {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося запустити «{}»", c.program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_verbs() {
        assert!(is_our_default("teka") && is_our_default("tekahere,teka"));
        assert!(!is_our_default("open") && !is_our_default(""));
        assert_eq!(here_command(r"C:\T\Teka.exe"), r#""C:\T\Teka.exe" --from-shell --here "%1""#);
    }

    #[test]
    fn desktop_icons() {
        use crate::pane::Loc;
        assert!(Loc::from_shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}") == Some(Loc::ThisPc));
        assert!(Loc::from_shell("::{645ff040-5081-101b-9f08-00aa002f954e}") == Some(Loc::Recycle));
        assert!(Loc::from_shell("::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}") == Some(Loc::Network(None)));
        assert!(Loc::from_shell("::{00000000-0000-0000-0000-000000000000}").is_none());
        assert!(Loc::from_shell(r"C:\Windows").is_none());
    }

    #[test]
    fn shell_args() {
        assert_eq!(shell_arg("E:\""), "E:\\");
        assert_eq!(shell_arg("E:"), "E:\\");
        assert_eq!(shell_arg("E:\\"), "E:\\");
        assert_eq!(shell_arg(r"C:\Тека\a b"), r"C:\Тека\a b");
        assert_eq!(shell_arg(r"\\server\share"), r"\\server\share");
    }

    #[test]
    fn explorer_exceptions() {
        let ex = vec![r"D:\Робота".to_string(), "  ".to_string(), r"C:\Temp\".to_string()];
        assert!(path_excluded(&ex, Path::new(r"D:\Робота")));
        assert!(path_excluded(&ex, Path::new(r"d:\робота\звіти")));
        assert!(!path_excluded(&ex, Path::new(r"D:\Робота2")));
        assert!(path_excluded(&ex, Path::new(r"C:\Temp")));
        assert!(!path_excluded(&ex, Path::new(r"C:\")));
        assert!(!path_excluded(&[], Path::new(r"C:\Temp")));
        let exe = r"C:\Program Files\Teka\Teka.exe";
        let want = folder_command(exe);
        assert!(!should_refresh(None, exe, &want));
        assert!(!should_refresh(Some(want.clone()), exe, &want));
        // старий формат того ж exe — переписати
        assert!(should_refresh(Some(format!("\"{exe}\" \"%1\"")), exe, &want));
        // інша наявна копія — не чіпати
        let other = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert!(!should_refresh(Some(format!("\"{other}\" \"%1\"")), exe, &want));
        // exe, якого вже немає, — переписати
        assert!(should_refresh(Some(r#""Z:\немає\Teka.exe" "%1""#.to_string()), exe, &want));
    }

    #[test]
    fn pipe_security_for_elevated() {
        // канал з правами для поточного користувача й міткою середнього рівня (0.44.7)
        let sid = user_sid().expect("SID користувача");
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        assert!(pipe_sddl(&sid).ends_with("S:(ML;;NW;;;ME)"));
        assert!(pipe_security().is_some());
    }

    #[test]
    fn args_and_pipe() {
        let sel = vec![std::path::PathBuf::from(r"C:\a b\x.txt"), std::path::PathBuf::from(r"C:\y.jpg")];
        assert_eq!(expand_args("{path}", &sel, None), r#""C:\a b\x.txt" "C:\y.jpg""#);
        assert_eq!(expand_args("-n {name} -d {dir}", &sel, Some(Path::new(r"C:\t"))), r#"-n x.txt -d "C:\t""#);

        // передача шляху вже запущеному примірнику через named pipe
        let inbox: Arc<Mutex<Vec<String>>> = Arc::default();
        start_server(egui::Context::default(), inbox.clone());
        let sent = (0..50).any(|_| {
            let ok = send_to_running(r"C:\тест");
            if !ok {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            ok
        });
        assert!(sent);
        for _ in 0..50 {
            if !inbox.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(inbox.lock().unwrap().first().map(String::as_str), Some(r"C:\тест"));

        // багато запусків водночас (виділено кілька тек і натиснуто Enter): кожен шлях доходить рівно
        // один раз, і жоден запуск не вважає, що «Тека» не працює
        inbox.lock().unwrap().clear();
        let (threads, each) = (4, 25);
        let lost: Vec<String> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..threads)
                .map(|t| sc.spawn(move || (0..each).map(|i| format!(r"C:\{t}\{i}")).filter(|m| !send_to_running(m)).collect::<Vec<_>>()))
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        assert!(lost.is_empty(), "не передано {} з {}: {:?}", lost.len(), threads * each, &lost[..lost.len().min(5)]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut got = inbox.lock().unwrap().clone();
        got.sort();
        got.dedup();
        assert_eq!((got.len(), inbox.lock().unwrap().len()), (threads * each, threads * each));
    }
}

/// Чи тека лежить у захищеному місці Windows (Program Files, Windows), куди програма без прав
/// адміністратора писати не може.
pub fn protected_dir(dir: &Path) -> bool {
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "SystemRoot"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    under_any(dir, &roots)
}

pub fn under_any(dir: &Path, roots: &[PathBuf]) -> bool {
    let low = dir.to_string_lossy().to_lowercase();
    let low = low.trim_end_matches('\\');
    roots.iter().any(|r| {
        let r = r.to_string_lossy().to_lowercase();
        let r = r.trim_end_matches('\\');
        !r.is_empty() && (low == r || low.starts_with(&format!("{r}\\")))
    })
}

/// Запустити програму з правами адміністратора (запит UAC) і дочекатися кінця. Повертає код
/// завершення; `Err` — користувач відмовив або запуск не вдався.
pub fn run_elevated(file: &str, params: &str) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;
    let (verb, file, params) = (crate::win::wide("runas"), crate::win::wide(file), crate::win::wide(params));
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = params.as_ptr();
        sei.nShow = 0;
        // запит UAC — поверх вікна «Теки», а не за ним
        sei.hwnd = main_window() as _;
        if ShellExecuteExW(&mut sei) == 0 || sei.hProcess.is_null() {
            return Err("Потрібен дозвіл адміністратора (запит Windows було відхилено).".into());
        }
        WaitForSingleObject(sei.hProcess, 120_000);
        let mut code = 1u32;
        GetExitCodeProcess(sei.hProcess, &mut code);
        CloseHandle(sei.hProcess);
        Ok(code)
    }
}

/// Запустити програму з правами адміністратора, не чекаючи на неї.
pub fn start_elevated(file: &str, params: &str) -> bool {
    crate::win::run_verb("runas", file, params, None)
}

/// Видалити файл під час наступного перезавантаження (для exe, який ще працює).
pub fn delete_on_reboot(p: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    unsafe {
        MoveFileExW(crate::win::wide(p).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}
