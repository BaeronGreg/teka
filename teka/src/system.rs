//! Integration with Windows: a single instance (a named pipe), the global shortcut, the Explorer replacement (the
//! HKCU registry, reversible), restarting as administrator, running custom commands.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::win::wide;

/// The pipe is separate for every copy of the exe (by its path): a test build does not get in the way of the working
/// Teka.
fn pipe_name() -> String {
    // “teka2” (0.44.8): a new protocol with a reply; pipes of old versions left by hung processes do not clash with
    // this name
    pipe_name_v("teka2")
}

/// The pipe of versions before 0.44.8 (only for the installer's “--quit” when an old Teka is running).
fn legacy_pipe_name() -> String {
    pipe_name_v("teka")
}

pub fn pipe_name_v(prefix: &str) -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut h: u32 = 0x811c_9dc5; // FNV-1a
    for b in exe.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    format!(r"\\.\pipe\{prefix}-{}-{h:08x}", std::env::var("USERNAME").unwrap_or_default())
}

/// The first byte of a message “reply” (0.44.8): the server writes `ACK` in reply and only then counts as alive.
const ACK: u8 = 0x06;

/// Pass a path to the running Teka. true — Teka replied (this process can end).
///
/// A Teka process that hung on exit (one thread is left, the window no longer exists) holds the pipe: before, the
/// message went to it, the new launch ended — and there was no Teka at all (this is how Teka disappeared after the
/// “Admin” button). Now without a reply in 3 s the pipe counts as dead; a hung pipe instance “eats” only one
/// connection, so there are several attempts. A busy pipe (many launches at once) does not count as an attempt: wait
/// up to 4 s for a free one (0.47).
pub fn send_to_running(msg: &str) -> bool {
    if msg == "--quit" {
        legacy_quit();
    }
    let t0 = std::time::Instant::now();
    let mut tries = 0;
    while tries < 8 {
        match send_once(msg) {
            Sent::Yes => return true,
            Sent::NoReply => tries += 1, // connected, but there is no reply — try another pipe instance
            Sent::Busy if t0.elapsed() < std::time::Duration::from_secs(4) => {}
            Sent::Busy | Sent::NoPipe => return false, // all instances are hung or there is no pipe — Teka is not running
        }
    }
    false
}

/// How one attempt to pass a message ended.
enum Sent {
    Yes,
    NoReply,
    Busy,
    NoPipe,
}

/// “--quit” to an old Teka (before 0.44.8) by the old protocol — without a reply.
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

/// One attempt to pass a message.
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
                // a pipe instance of an old version (write-only) — perhaps a hung process; try another one
                5 => Sent::NoReply,
                // all instances are busy — wait for a free one
                231 => {
                    windows_sys::Win32::System::Pipes::WaitNamedPipeW(name.as_ptr(), 500);
                    Sent::Busy
                }
                _ => Sent::NoPipe,
            };
        }
        // allow the running Teka (with administrator rights too) to come to the front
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
                    break; // the server closed the pipe without a reply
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

/// Permissions of the pipe (0.44.7): the pipe of a Teka started with administrator rights has a high integrity
/// level, and ordinary launches could not write to it — a second Teka opened (two icons in the tray). So the access
/// is explicit: SYSTEM, administrators and the current user; the label is the medium level.
fn pipe_sddl(user_sid: &str) -> String {
    format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user_sid})S:(ML;;NW;;;ME)")
}

/// SID of the current user as a string (“S-1-5-21-…”).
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

/// Security descriptor of the pipe (lives for the whole run of the process).
pub fn pipe_security() -> Option<windows_sys::Win32::Security::PSECURITY_DESCRIPTOR> {
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    let sddl = wide(&pipe_sddl(&user_sid()?));
    let mut sd = null_mut();
    unsafe { (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) != 0).then_some(sd) }
}

/// The longest message: many files chosen in File Explorer (until 0.59 it was cut at 8 KB).
const MAX_MESSAGE: u32 = 1 << 20;

/// The server: accepts paths from other launches, puts them into `inbox` and brings the window to the front.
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
            // PIPE_ACCESS_DUPLEX (the `ACK` reply), PIPE_TYPE_BYTE|PIPE_WAIT|PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES
            let create = || {
                let h = unsafe { CreateNamedPipeW(name.as_ptr(), 3, 8, 255, 64, MAX_MESSAGE, 0, sa_ptr) };
                (!h.is_null() && h as isize != -1).then_some(h)
            };
            // A new pipe instance — before the previous one is closed (0.47): otherwise there is no pipe between
            // them for a moment, and a launch that happened right then took Teka for not running and opened a second
            // one.
            let mut next = create();
            while let Some(h) = next.or_else(&create) {
            unsafe {
                // the client may have connected before ConnectNamedPipe: 535 (ERROR_PIPE_CONNECTED) — it is on the line,
                // 232 (ERROR_NO_DATA) — it has already written and closed the pipe, but the data can still be read
                let ok = ConnectNamedPipe(h, null_mut()) != 0 || matches!(std::io::Error::last_os_error().raw_os_error(), Some(535 | 232));
                if ok {
                    let mut buf = vec![0u8; MAX_MESSAGE as usize];
                    let mut n = 0u32;
                    if ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) != 0 || n > 0 {
                        let mut msg = &buf[..n as usize];
                        // the new launch waits for a reply: Teka is alive (old versions do not ask for it)
                        if msg.first() == Some(&ACK) {
                            msg = &msg[1..];
                            let mut w = 0u32;
                            WriteFile(h, [ACK].as_ptr(), 1, &mut w, null_mut());
                            FlushFileBuffers(h);
                        }
                        let s = String::from_utf8_lossy(msg).into_owned();
                        // “--background” (autostart when Teka is already running) — show nothing
                        if s == "--background" {
                        // “--quit” (uninstalling the program): quit for good instead of hiding in the background
                        } else if s == "--quit" {
                            crate::background::request_quit();
                            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                            ctx.request_repaint();
                            // a hidden window draws no frames, and the command above is not carried out — close it
                            // through Windows
                            let w = main_window();
                            if !w.is_null() {
                                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(w as _, 0x0010, 0, 0); // WM_CLOSE
                            }
                        } else {
                            inbox.lock().unwrap_or_else(|e| e.into_inner()).push(s);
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

/// The window was hidden with the close button in background mode (`watch_end_session`) — tell egui in the next
/// frame.
static CLOSED_TO_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window was hidden with the close button since the previous frame (then write the settings and send
/// egui `Visible(false)`).
pub fn take_closed_to_tray() -> bool {
    CLOSED_TO_TRAY.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// End of the Windows session (0.42): winit does not handle WM_QUERYENDSESSION/WM_ENDSESSION, and the process simply
/// ends — so the main window is subclassed and the unwritten settings are written here (`config::flush`). Call every
/// frame: it subclasses once, when the main window is known.
///
/// The same subclass hides the window with the close button in background mode (0.46.13): through egui the closing
/// sometimes got lost after several hours of work — the window reacted to everything except the close button (and
/// `WM_CLOSE`). Now the window is hidden here, before winit, and egui only learns about it (`take_closed_to_tray`).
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

/// A window of this process with such a title (e.g. a viewer window).
pub fn window_by_title(title: &str) -> *mut c_void {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, InternalGetWindowText};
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
            // `GetWindowText` asks the window of another thread by a message and waits for it: each step in the viewer
            // to a document cost two frames of 200 ms (until 0.50)
            let n = InternalGetWindowText(h, buf.as_mut_ptr(), 1024).max(0) as usize;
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

/// The main window of this process (winit's window class is “Window Class”). The main window remembered at start-up
/// (viewer windows have the same class).
static MAIN: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(null_mut());
/// The window was shown from outside (tray, desktop, shortcut) — egui has to learn about it (`take_shown`).
static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Remember the main window (call in `App::new`, while there are no other windows yet).
pub fn remember_main() {
    MAIN.store(find_main_window(), std::sync::atomic::Ordering::Relaxed);
}

/// Whether the window was shown from outside since the previous frame (then send egui `Visible(true)`).
pub fn take_shown() -> bool {
    SHOWN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the main window is hidden (background mode): a question in it would not be seen.
pub fn main_hidden() -> bool {
    let h = main_window();
    !h.is_null() && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h as _) } == 0
}

/// Draw attention: flash the main window's button in the taskbar until it is opened (only when Teka is not in front
/// — e.g. copying waits for an answer).
pub fn flash_main() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FlashWindowEx, GetForegroundWindow, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY};
    let h = main_window();
    if h.is_null() || unsafe { GetForegroundWindow() } as *mut c_void == h {
        return;
    }
    let fi = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: h as _, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
    unsafe { FlashWindowEx(&fi) };
}

/// The normal (not maximised) place of the main window in screen pixels — what Windows restores with “Restore”; does
/// not depend on the interface scale.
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

/// Put the main window in its saved place (the state — maximised or not — does not change; a hidden one stays
/// hidden). A place that is on no monitor (the monitor was disconnected) is skipped.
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
    unsafe {
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        let dpi = GetDpiForWindow(h as _);
        SetWindowPlacement(h as _, &wp);
        // On a monitor with another scale the window is resized to that scale on arrival, although the saved size is
        // already in its pixels: at 125 % Teka grew by a quarter at every start (until 0.50.1). Now it is there — once more
        if GetDpiForWindow(h as _) != dpi {
            SetWindowPlacement(h as _, &wp);
        }
    }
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

/// Show a hidden window. Windows forgets the picture of a hidden window and shows it white until the next frame: a flash each
/// time Teka came back from the tray (until 0.59). So it is covered; `App::cloak_frames` uncovers the main window when it has been
/// drawn.
fn show_hidden(h: *mut c_void, how: i32) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static TIMES: AtomicU32 = AtomicU32::new(0);
    let now = TIMES.fetch_add(1, Relaxed) + 1;
    crate::win::cloak(h, true);
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h as _, how) };
    SHOWN.store(true, Relaxed);
    crate::background::wake_ui();
    // the frames may be late (a drive that wakes up): better a flash than a window that nobody sees. Only the last time counts:
    // shown, hidden and shown again
    let h = h as usize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(700));
        if TIMES.load(Relaxed) == now {
            crate::win::cloak(h as *mut c_void, false);
        }
    });
}

/// Show the hidden main window without taking the focus: the user may be typing in another program.
pub fn show_quietly(ctx: &egui::Context) {
    use winit::platform::windows::NEVER_ACTIVATE;
    use std::sync::atomic::Ordering::Relaxed;
    let h = main_window();
    if h.is_null() {
        return;
    }
    let before = NEVER_ACTIVATE.swap(true, Relaxed);
    show_hidden(h, 8); // SW_SHOWNA
    ctx.request_repaint();
    flash_main();
    if !before {
        // egui repeats “visible” in the next frames; after that everything is as usual
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            NEVER_ACTIVATE.store(false, Relaxed);
        });
    }
}

/// `bring_to_front` in a separate thread: Win32 calls to a window wait for its thread, and if that is busy the pipe
/// stopped replying — a new launch took Teka for dead and opened a second one.
pub fn show_async(ctx: &egui::Context) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        ctx.request_repaint();
        return; // the window is already being brought up
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        bring_to_front();
        BUSY.store(false, Ordering::Release);
        ctx.request_repaint();
    });
}

/// Show the main window (hidden in background mode too) and bring it to the front.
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
    // a test copy does not take the focus from the one who works at the computer
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() {
        if main_hidden() && h == main_window() {
            show_hidden(h, 8); // SW_SHOWNA
        } else {
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h as _, 8) };
        }
        return;
    }
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    };
    if h.is_null() {
        return;
    }
    unsafe {
        if IsWindowVisible(h as _) == 0 {
            show_hidden(h, 5); // SW_SHOW
        }
        if IsIconic(h as _) != 0 {
            ShowWindow(h as _, 9); // SW_RESTORE
        }
        // Windows does not let a background process take the focus: temporarily attach to the input queue of the
        // window that is in front now (the desktop, the tray).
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

/// The global shortcut Ctrl+Alt+E: brings Teka to the front from any program.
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
            .map_err(|e| crate::model::any_err(&e))?;
        let tid = rx.recv().map_err(|e| crate::model::any_err(&e))??;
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

// ---------------------------------------------------------------- Explorer replacement (HKCU)

const WIN_E_KEY: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

/// Registry keys of a copy for tests: what belongs to Windows (`Classes`, `Run`) goes into a branch of its own, so that the
/// real code of autostart and of the Explorer replacement can be tried out.
fn sandbox(key: &str) -> std::borrow::Cow<'_, str> {
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() && [r"Software\Classes", r"Software\Microsoft\Windows\CurrentVersion\Run"].iter().any(|p| key.starts_with(p)) {
        return format!(r"Software\TekaTest\Sandbox\{key}").into();
    }
    key.into()
}

thread_local! {
    /// Another user whose registry is being cleaned: the name of the branch in HKEY_USERS (`clean_users`).
    static AS_USER: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Where a key lies: of this user, of the whole PC (“HKLM\…”), or of the user being cleaned.
fn place(key: &str) -> (windows_sys::Win32::System::Registry::HKEY, std::borrow::Cow<'_, str>) {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS};
    if let Some(k) = key.strip_prefix(r"HKLM\") {
        return (HKEY_LOCAL_MACHINE, k.into());
    }
    if let Some(u) = AS_USER.with_borrow(Clone::clone) {
        // `Software\Classes` of a user is a file and a branch of its own
        return (HKEY_USERS, match key.strip_prefix(r"Software\Classes\") {
            Some(k) => format!(r"{u}_Classes\{k}").into(),
            None => format!(r"{u}\{key}").into(),
        });
    }
    (HKEY_CURRENT_USER, sandbox(key))
}

pub(crate) fn reg_set(key: &str, name: Option<&str>, val: &str) -> Result<(), String> {
    let (root, key) = place(key);
    let key = &*key;
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, REG_SZ};
    let v = wide(val);
    let n = name.map(wide);
    let r = unsafe {
        RegSetKeyValueW(
            root,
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
    let (root, key) = place(key);
    let key = &*key;
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, REG_DWORD};
    let r = unsafe { RegSetKeyValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), REG_DWORD, &val as *const u32 as *const c_void, 4) };
    if r == 0 {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося записати в реєстр ({key}), код {r}", key, r))
    }
}

fn reg_get_default(key: &str) -> Option<String> {
    reg_get(key, None)
}

/// “Windows 11 25H2 (build 26200)”. The registry of Windows 11 calls itself Windows 10: the number of the build tells.
pub fn windows_version() -> String {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let get = |name: &str| {
        let mut buf = [0u16; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as _, &mut size) };
        if r == 0 { String::from_utf16_lossy(&buf).split('\0').next().unwrap_or("").to_string() } else { String::new() }
    };
    let build = get("CurrentBuild");
    let name = if build.parse::<u32>().is_ok_and(|b| b >= 22_000) { "Windows 11" } else { "Windows 10" };
    format!("{name} {} (build {build})", get("DisplayVersion"))
}

pub(crate) fn reg_get(key: &str, name: Option<&str>) -> Option<String> {
    let (root, key) = place(key);
    let key = &*key;
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let n = name.map(wide);
    let r = unsafe { RegGetValueW(root, wide(key).as_ptr(), n.as_ref().map_or(null(), |x| x.as_ptr()), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as _, &mut size) };
    (r == 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
}

pub(crate) fn reg_delete_tree(key: &str) {
    let (root, key) = place(key);
    let key = &*key;
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW};
    unsafe {
        RegDeleteTreeW(root, wide(key).as_ptr());
    }
}

fn reg_delete_default(key: &str) {
    reg_delete_value(key, None);
}

pub(crate) fn reg_delete_value(key: &str, name: Option<&str>) {
    let (root, key) = place(key);
    let key = &*key;
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW};
    let n = name.map(wide);
    unsafe {
        RegDeleteKeyValueW(root, wide(key).as_ptr(), n.as_ref().map_or(null(), |x| x.as_ptr()));
    }
}

pub fn explorer_replaced() -> bool {
    reg_get_default(r"Software\Classes\Directory\shell").is_some_and(|v| is_our_default(&v))
}

/// Default actions of folders: in an Explorer window only “tekahere” is visible (open in the same place, 0.44.18),
/// elsewhere — “teka”.
const DEFAULT_VERBS: &str = "tekahere,teka";

fn is_our_default(v: &str) -> bool {
    v == "teka" || v == DEFAULT_VERBS
}

pub fn win_e_replaced() -> bool {
    reg_get(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None).is_some()
}

fn exe_str() -> Result<String, String> {
    Ok(std::env::current_exe().map_err(|e| crate::model::any_err(&e))?.to_string_lossy().into_owned())
}

/// Command of the verb “teka” for folders and drives. `--from-shell` — so that the launch knows the shell opened it
/// (for excluded folders, `shell_passthrough`).
fn folder_command(exe: &str) -> String {
    format!("\"{exe}\" --from-shell \"%1\"")
}

/// The same for “tekahere”: a request from an Explorer window stays in it (`explorer_here`).
fn here_command(exe: &str) -> String {
    format!("\"{exe}\" --from-shell --here \"%1\"")
}

/// Verbs programs ask for by name and not as the default one (Steam: “open”). Without our own ones Windows takes those of
/// the class `Folder`, which are Explorer (until 0.53). “opennewwindow”, “opennewtab” and “opennewprocess” are items of
/// Explorer's own menu and stay with it.
const NAMED_VERBS: [&str; 2] = ["open", "explore"];

/// Everything the replacement covers: folders, drives, computers of the network (`\\server`), “This PC”, the Recycle Bin,
/// “Network”.
fn shell_roots() -> impl Iterator<Item = String> {
    ["Directory", "Drive", "NetServer"].map(|c| format!(r"Software\Classes\{c}\shell")).into_iter().chain(SHELL_ICONS.iter().map(|c| icon_root(c)))
}

/// Whether the command of a named verb may be replaced or removed: there is none, or it is Teka's.
fn verb_is_free(cmd: Option<&str>) -> bool {
    cmd.is_none_or(|c| c.contains(" --from-shell "))
}

fn set_named_verbs(enable: bool, exe: &str) -> Result<(), String> {
    for root in shell_roots() {
        for verb in NAMED_VERBS {
            let key = format!(r"{root}\{verb}");
            let now = reg_get(&format!(r"{key}\command"), None);
            if !verb_is_free(now.as_deref()) {
                continue; // another program's
            }
            if enable {
                // only for programs: the menu of Explorer already has “tekahere” and “teka”
                reg_set(&key, Some("ProgrammaticAccessOnly"), "")?;
                reg_set(&format!(r"{key}\command"), None, &here_command(exe))?;
            } else if now.is_some() {
                reg_delete_tree(&key);
            }
        }
    }
    Ok(())
}

/// A named verb is missing somewhere: the replacement was turned on by an older Teka.
fn named_verbs_missing() -> bool {
    shell_roots().any(|r| NAMED_VERBS.iter().any(|v| reg_get(&format!(r"{r}\{v}\command"), None).is_none()))
}

/// A folder is being opened with a double click in an Explorer window the user opened themselves — go to it in the
/// same window (0.44.18). false — the request is not from an Explorer window or the move failed: Teka opens it.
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
        // in Windows 11 a window has several tabs with one HWND; the active one is the first in order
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
            // “This PC”, the Recycle Bin — “::{CLSID}”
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

/// A program from the “App Paths” section of the registry (installers register themselves there).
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

/// Make Teka available for archives: “Open with” and “Default apps” (0.44.18). Windows lets only the user choose the
/// default program — it is not changed here.
pub fn register_archives(enable: bool) -> Result<(), String> {
    if enable {
        let exe = exe_str()?;
        reg_set(ARCHIVE_PROGID, None, crate::i18n::t("Архів"))?;
        reg_set(&format!(r"{ARCHIVE_PROGID}\shell\open\command"), None, &format!("\"{exe}\" --archive \"%1\""))?;
        reg_set(CAPABILITIES, Some("ApplicationName"), crate::i18n::app_name())?;
        reg_set(CAPABILITIES, Some("ApplicationDescription"), crate::i18n::t("Двопанельний файловий менеджер для Windows."))?;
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

/// Whether the registration of archives leads to this exe.
pub fn archives_registered_here() -> bool {
    exe_str().is_ok_and(|exe| reg_get(&format!(r"{ARCHIVE_PROGID}\shell\open\command"), None).is_some_and(|c| c.to_lowercase().contains(&exe.to_lowercase())))
}

/// Rewrite the command in the registry to this exe: only if it leads here too (the old format without
/// `--from-shell`) or to an exe that no longer exists (it was moved). Leave another working copy alone (a debug
/// build next to the working Teka).
fn should_refresh(cmd: Option<String>, exe: &str, want: &str) -> bool {
    let Some(cmd) = cmd else { return false };
    if cmd == want {
        return false;
    }
    let reg_exe = cmd.trim_start_matches('"').split('"').next().unwrap_or("").to_string();
    reg_exe.eq_ignore_ascii_case(exe) || !Path::new(&reg_exe).exists()
}

/// Desktop icons that are not folders on disk: “This PC”, the Recycle Bin, “Network”. The verbs of folders and
/// drives do not act on them — their own ones are needed in CLSID. Windows passes such an icon as “::{CLSID}”
/// (`Loc::from_shell`).
pub const SHELL_ICONS: [&str; 3] = ["{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "{645FF040-5081-101B-9F08-00AA002F954E}", "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"];

fn icon_root(clsid: &str) -> String {
    format!(r"Software\Classes\CLSID\{clsid}\shell")
}

/// After the format of the command was updated or the exe was moved — bring the Explorer replacement commands to
/// this exe.
pub fn refresh_explorer_commands() {
    let Ok(exe) = exe_str() else { return };
    if explorer_replaced() && should_refresh(reg_get(r"Software\Classes\Directory\shell\teka\command", None), &exe, &folder_command(&exe)) {
        let _ = set_explorer_replacement(true);
    }
    // the replacement was turned on before the desktop icons appeared (0.44.16) — add them if it leads here
    let ours = explorer_replaced() && reg_get(r"Software\Classes\Directory\shell\teka\command", None).is_some_and(|c| c.eq_ignore_ascii_case(&folder_command(&exe)));
    if ours && (SHELL_ICONS.iter().any(|c| reg_get(&format!(r"{}\teka\command", icon_root(c)), None).is_none()) || named_verbs_missing() || reg_get_default(r"Software\Classes\Directory\shell").as_deref() != Some(DEFAULT_VERBS)) {
        let _ = set_explorer_replacement(true);
    }
    if win_e_replaced() && should_refresh(reg_get(&format!(r"{WIN_E_KEY}\shell\opennewwindow\command"), None), &exe, &format!("\"{exe}\" --show")) {
        let _ = set_win_e(true);
    }
}

/// Win+E opens Teka (0.42 — separate from the replacement of folders).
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

/// Whether a path is one of the excluded folders or inside it. A path from the shell's command line: for a drive
/// Windows substitutes `"E:\"`, and by the rules of parsing arguments `\"` is a quote, so `E:"` arrives (and Teka
/// opened the current folder of the drive).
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

/// An excluded folder opened by the shell — pass it to Explorer. If the same folder comes back to Teka within 5 s
/// (Explorer called the verb again), open it in Teka so that there is no loop.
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
    #[cfg(debug_assertions)]
    if crate::win::recorded("explorer", p, "") {
        return true;
    }
    let win = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    if std::process::Command::new(Path::new(&win).join("explorer.exe")).arg(p).spawn().is_err() {
        return false;
    }
    let _ = std::fs::write(&mark, format!("{key}\t{now}"));
    true
}

/// Open folders and drives in Teka (only for the current user; fully reversible). Win+E is `set_win_e`.
pub fn set_explorer_replacement(enable: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::SHChangeNotify;
    let exe = std::env::current_exe().map_err(|e| crate::model::any_err(&e))?;
    let exe = exe.to_string_lossy();
    for root in shell_roots() {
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
    set_named_verbs(enable, &exe)?;
    unsafe {
        SHChangeNotify(0x0800_0000, 0, null(), null()); // SHCNE_ASSOCCHANGED
    }
    Ok(())
}

/// Restart as administrator (a UAC prompt). true — the new process was started. Wait for a process to end (no longer
/// than `ms` milliseconds).
pub fn wait_pid(pid: u32, ms: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        // PROCESS_TERMINATE: if the previous instance never ended (hung on exit), stop it — otherwise this launch
        // finds its pipe and exits, and there will be no Teka at all (0.44.4)
        const PROCESS_TERMINATE: u32 = 0x0001;
        let h = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        let h = if h.is_null() { OpenProcess(SYNCHRONIZE, 0, pid) } else { h };
        if !h.is_null() {
            // a process that hung on exit never becomes “signalled”, but it already has an exit code — then do not
            // wait 15 s (0.44.8)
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

/// Start Teka again and exit: the new instance waits until this one ends (`--after`).
pub fn restart() -> ! {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(format!("--after={}", std::process::id())).spawn();
    }
    quit_now()
}

/// End the process immediately (a restart): the settings are already saved. `process::exit` does not call Drop and
/// sometimes hangs on exit (DLL_PROCESS_DETACH of a driver/COM) — the process stayed, and the new instance saw its
/// pipe (0.44.4). So: the tray icon and the shell window registrations — ourselves, then TerminateProcess. Call from
/// the window thread (the `shellwin` registrations are thread_local).
pub fn quit_now() -> ! {
    crate::win::hide_windows();
    crate::archive::stop_extracting();
    crate::preview::close_all();
    crate::background::remove_tray();
    crate::archive::clean_temp(true);
    crate::shellwin::revoke_all();
    unsafe {
        windows_sys::Win32::System::Threading::TerminateProcess(windows_sys::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

/// Restarting as administrator (0.44.3). The UAC prompt is in a separate thread: ShellExecute with “runas” does not
/// return while the UAC window is open, and in the window thread Teka froze for that time. The new instance gets
/// `--after=<pid>` and waits until this one ends — otherwise it saw the pipe of the old one, asked it to show itself
/// and exited, while the old one was closing meanwhile: Teka disappeared. After the consent the process ends (the
/// settings are saved before the call); a refusal is visible in `take_admin_cancelled`.
pub fn restart_as_admin(ctx: &egui::Context) {
    let Ok(exe) = std::env::current_exe() else { return ADMIN_CANCELLED.store(true, std::sync::atomic::Ordering::Relaxed) };
    let owner = main_window() as usize;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let ok = crate::win::run_verb_owned("runas", &exe.to_string_lossy(), &format!("--after={}", std::process::id()), owner as _);
        // ending is in the window thread (`take_admin_started` → `quit_now`)
        if ok { &ADMIN_STARTED } else { &ADMIN_CANCELLED }.store(true, std::sync::atomic::Ordering::Relaxed);
        ctx.request_repaint();
    });
}

static ADMIN_CANCELLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ADMIN_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A copy with administrator rights was started — this instance must end.
pub fn take_admin_started() -> bool {
    ADMIN_STARTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// The request for administrator rights was refused (once after the refusal).
pub fn take_admin_cancelled() -> bool {
    ADMIN_CANCELLED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Whether running with administrator rights.
pub fn is_admin() -> bool {
    use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
    unsafe { IsUserAnAdmin() != 0 }
}

/// Whether the rights of an administrator were given to this process alone (the question of Windows), and other programs of the user
/// do not have them. Where Windows never asks everything runs with them, and there is nothing to keep apart.
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevationType, TokenElevationTypeFull, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| unsafe {
        let mut t = std::mem::zeroed();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return true;
        }
        let (mut kind, mut n) = (0i32, 0u32);
        let ok = GetTokenInformation(t, TokenElevationType, &mut kind as *mut _ as _, 4, &mut n) != 0;
        CloseHandle(t);
        !ok || kind == TokenElevationTypeFull
    })
}

/// Whether Teka may start this helper program by itself: with the rights of an administrator only one that needs them to be
/// written over, otherwise any program of the user would get them.
pub fn may_start(program: &Path) -> bool {
    !is_elevated() || program.parent().is_some_and(protected_dir)
}

/// A custom button: a program and arguments with the substitutions {path} {name} {dir}.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomCmd {
    pub label: String,
    pub program: String,
    pub args: String,
    /// Shortcut of the button (“Ctrl+Alt+N”), empty — none.
    #[serde(default)]
    pub key: String,
    /// Show in the “Tools” menu too.
    #[serde(default)]
    pub in_menu: bool,
    /// Do not show on the toolbar (only in the menu/by the key).
    #[serde(default)]
    pub hide_bar: bool,
    /// Show in the context menu (right click on files and on an empty spot of a folder), 0.34.
    #[serde(default)]
    pub in_ctx: bool,
}

/// Arguments of a custom button with the substitutions {path} {name} {dir}.
pub fn expand_args(args: &str, selection: &[std::path::PathBuf], dir: Option<&Path>) -> String {
    let quoted: Vec<String> = selection.iter().map(|p| quoted(&p.to_string_lossy())).collect();
    let name = selection.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let d = dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    // a name without spaces and signs of the console stays bare, as it always was
    let plain = name.chars().all(|c| c.is_alphanumeric() || "._-+=@~#№'’".contains(c));
    let one = if let [p] = selection { p.to_string_lossy().into_owned() } else { quoted.join(" ") };
    // each value is put in after the marks around its place have been counted, so the longest key goes last
    let args = put_arg(args, "{name}", &if plain { name.clone() } else { crate::system::quoted(&name) }, &name);
    let args = put_arg(&args, "{dir}", &crate::system::quoted(&d), &d);
    put_arg(&args, "{path}", &quoted.join(" "), &one)
}

/// A path as one argument: a backslash before the closing quotation mark would make it a part of the text (“D:\”), so it is doubled.
pub fn quoted(s: &str) -> String {
    let tail = s.len() - s.trim_end_matches('\\').len();
    format!("\"{s}{}\"", "\\".repeat(tail))
}

/// Puts a value that has its quotation marks into the arguments; the user may have written his own around it.
/// (`whole` — with quotation marks, `bare` — for a place inside of marks he has written: “{name}.bak”.)
pub fn put_arg(args: &str, key: &str, whole: &str, bare: &str) -> String {
    let args = args.replace(&format!("\"{key}\""), if whole.is_empty() { "\"\"" } else { whole });
    let (mut out, mut rest) = (String::new(), args.as_str());
    while let Some(i) = rest.find(key) {
        out += &rest[..i];
        rest = &rest[i + key.len()..];
        if out.matches('"').count() % 2 == 0 {
            out += whole;
        } else {
            out += bare;
            if rest.starts_with('"') {
                out += &"\\".repeat(bare.len() - bare.trim_end_matches('\\').len());
            }
        }
    }
    out + rest
}

pub fn run_custom(c: &CustomCmd, selection: &[std::path::PathBuf], dir: Option<&Path>) -> Result<(), String> {
    let args = expand_args(&c.args, selection, dir);
    let program = crate::win::find_program(crate::win::expand_env(&c.program).trim().trim_matches('"'));
    if program.is_some_and(|p| crate::win::run_verb("open", &p.to_string_lossy(), &args, dir)) {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося запустити «{}»", c.program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another user of the PC: what leads to this exe goes, what is another program's stays.
    #[test]
    fn traces_of_another_user() {
        let Some(sid) = user_sid() else { return };
        // a made-up user inside of the branch for tests
        let user = format!(r"{sid}\Software\TekaTest\Other-{}", std::process::id());
        let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let win_e = format!(r"{WIN_E_KEY}\shell\opennewwindow\command");
        let exe = std::env::current_exe().unwrap();
        AS_USER.set(Some(user.clone()));
        set_explorer_replacement(true).unwrap();
        set_win_e(true).unwrap();
        register_archives(true).unwrap();
        reg_set(run, Some("Teka"), &format!("\"{}\" --background", exe.display())).unwrap();
        reg_set(run, Some("Other"), "other.exe").unwrap();
        reg_set(r"Software\Classes\Directory\shell\other\command", None, "other.exe").unwrap();
        assert!(explorer_replaced() && win_e_replaced() && archives_registered_here());
        AS_USER.set(None);
        assert!(!archives_registered_here(), "the real user is not touched");
        clean_users(&[(user.clone(), PathBuf::from("?"))]);
        AS_USER.set(Some(user.clone()));
        assert!(!explorer_replaced() && !win_e_replaced() && !archives_registered_here());
        for root in shell_roots() {
            for v in ["teka", "tekahere", "open", "explore"] {
                assert_eq!(reg_get(&format!(r"{root}\{v}\command"), None), None, "{root} {v}");
            }
        }
        assert_eq!(reg_get(&win_e, None), None);
        assert_eq!((reg_get(run, Some("Teka")), reg_get(run, Some("Other")).as_deref()), (None, Some("other.exe")));
        assert_eq!(reg_get(r"Software\Classes\Directory\shell\other\command", None).as_deref(), Some("other.exe"));
        // a Teka in another place: not this one's to clean
        reg_set(r"Software\Classes\Directory\shell\teka\command", None, r#""D:\My\Teka.exe" --from-shell "%1""#).unwrap();
        reg_set(r"Software\Classes\Directory\shell", None, DEFAULT_VERBS).unwrap();
        AS_USER.set(None);
        clean_users(&[(user.clone(), PathBuf::from("?"))]);
        AS_USER.set(Some(user));
        assert!(explorer_replaced());
        AS_USER.set(None);
        reg_delete_tree(&format!(r"Software\TekaTest\Other-{}", std::process::id()));
        reg_delete_tree(&format!(r"Software\TekaTest\Other-{}_Classes", std::process::id()));
    }

    #[test]
    fn users_of_this_pc() {
        let me = user_sid().unwrap();
        // the account of a build server is one of them too
        assert!(profiles().iter().all(|p| p.0.starts_with("S-1-") && p.1.is_absolute()));
        if me.starts_with("S-1-5-21-") {
            assert!(profiles().iter().any(|p| p.0 == me));
        }
    }

    #[test]
    fn default_verbs() {
        assert!(is_our_default("teka") && is_our_default("tekahere,teka"));
        assert!(!is_our_default("open") && !is_our_default(""));
        assert!(verb_is_free(None) && verb_is_free(Some(&here_command(r"C:\T\Teka.exe"))));
        assert!(!verb_is_free(Some(r#""C:\Other\other.exe" "%1""#)));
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
        assert!(Loc::from_shell(r"\\192.168.0.5") == Some(Loc::Network(Some(r"\\192.168.0.5".into()))));
        assert!(Loc::from_shell(r"\\nas\films").is_none());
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
        // the old format of the same exe — rewrite
        assert!(should_refresh(Some(format!("\"{exe}\" \"%1\"")), exe, &want));
        // another existing copy — leave it alone
        let other = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert!(!should_refresh(Some(format!("\"{other}\" \"%1\"")), exe, &want));
        // an exe that no longer exists — rewrite
        assert!(should_refresh(Some(r#""Z:\немає\Teka.exe" "%1""#.to_string()), exe, &want));
    }

    #[test]
    fn pipe_security_for_elevated() {
        // a pipe with permissions for the current user and a medium level label (0.44.7)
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
        let sp = [std::path::PathBuf::from(r"D:\my file&1.txt")];
        let at = |a: &str| expand_args(a, &sp, Some(Path::new(r"D:\")));
        assert_eq!(at("{name}"), r#""my file&1.txt""#);
        assert_eq!(at(r#"-o "{name}.bak" "{name}" "a {path}""#), r#"-o "my file&1.txt.bak" "my file&1.txt" "a D:\my file&1.txt""#);
        assert_eq!(at(r#"{dir} "{dir}" "in {dir}" {path}"#), r#""D:\\" "D:\\" "in D:\\" "D:\my file&1.txt""#);

        // passing a path to the running instance through a named pipe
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
            if !inbox.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(inbox.lock().unwrap_or_else(|e| e.into_inner()).first().map(String::as_str), Some(r"C:\тест"));

        // many launches at once (several folders selected and Enter pressed): every path arrives exactly once, and
        // no launch takes Teka for not running
        inbox.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let (threads, each) = (4, 25);
        let lost: Vec<String> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..threads)
                .map(|t| sc.spawn(move || (0..each).map(|i| format!(r"C:\{t}\{i}")).filter(|m| !send_to_running(m)).collect::<Vec<_>>()))
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        assert!(lost.is_empty(), "не передано {} з {}: {:?}", lost.len(), threads * each, &lost[..lost.len().min(5)]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut got = inbox.lock().unwrap_or_else(|e| e.into_inner()).clone();
        got.sort();
        got.dedup();
        assert_eq!((got.len(), inbox.lock().unwrap_or_else(|e| e.into_inner()).len()), (threads * each, threads * each));
    }
}

/// Take out of the registry of the user what leads to this exe: the replacement of File Explorer (without the exe no folder
/// would open), Win+E, archives, autostart. A portable Teka elsewhere keeps its own.
pub fn clear_traces() {
    let Some(exe) = std::env::current_exe().ok().map(|e| e.to_string_lossy().to_lowercase()) else { return };
    let ours = |key: String| reg_get(&key, None).is_some_and(|c| c.to_lowercase().contains(&exe));
    if archives_registered_here() {
        let _ = register_archives(false);
    }
    if ours(r"Software\Classes\Directory\shell\teka\command".into()) && explorer_replaced() {
        let _ = set_explorer_replacement(false);
    }
    if ours(format!(r"{WIN_E_KEY}\shell\opennewwindow\command")) {
        let _ = set_win_e(false);
    }
    crate::background::clear_run_value();
}

/// Users of this PC: their SID and the folder of their profile.
pub fn profiles() -> Vec<(String, PathBuf)> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_READ};
    const LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let mut out = Vec::new();
    unsafe {
        let mut k = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(LIST).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        for i in 0..10_000 {
            let mut name = [0u16; 256];
            let mut n = 255;
            if RegEnumKeyExW(k, i, name.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            let sid = String::from_utf16_lossy(&name[..n as usize]);
            // people, also with a Microsoft or a work account; not the accounts of services
            if sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-") {
                if let Some(p) = reg_get(&format!(r"HKLM\{LIST}\{sid}"), Some("ProfileImagePath")) {
                    out.push((sid, p.into()));
                }
            }
        }
        RegCloseKey(k);
    }
    out
}

fn privilege(name: &str) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) == 0 {
            return;
        }
        let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
        p.PrivilegeCount = 1;
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(null(), wide(name).as_ptr(), &mut p.Privileges[0].Luid) != 0 {
            AdjustTokenPrivileges(token, 0, &p, 0, null_mut(), null_mut());
        }
        CloseHandle(token);
    }
}

/// `clear_traces` for every user of the list. The registry of a user who is not signed in is a file: it is opened for the
/// moment (needs administrator rights).
pub fn clean_users(users: &[(String, PathBuf)]) {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegLoadKeyW, RegOpenKeyExW, RegUnLoadKeyW, HKEY_USERS, KEY_READ};
    const TEMP: &str = "TekaClean";
    privilege("SeBackupPrivilege");
    privilege("SeRestorePrivilege");
    let clear = |name: &str| {
        AS_USER.set(Some(name.to_owned()));
        clear_traces();
        AS_USER.set(None);
    };
    for (sid, dir) in users {
        unsafe {
            let mut k = null_mut();
            if RegOpenKeyExW(HKEY_USERS, wide(sid).as_ptr(), 0, KEY_READ, &mut k) == 0 {
                RegCloseKey(k);
                clear(sid);
                continue;
            }
            let load = |name: &str, f: PathBuf| f.is_file() && RegLoadKeyW(HKEY_USERS, wide(name).as_ptr(), wide(&*f).as_ptr()) == 0;
            let classes = format!("{TEMP}_Classes");
            let a = load(TEMP, dir.join("NTUSER.DAT"));
            let b = load(&classes, dir.join(r"AppData\Local\Microsoft\Windows\UsrClass.dat"));
            if a || b {
                clear(TEMP);
            }
            for (on, name) in [(a, TEMP), (b, classes.as_str())] {
                if on {
                    RegUnLoadKeyW(HKEY_USERS, wide(name).as_ptr());
                }
            }
        }
    }
}

/// Whether a folder is in a protected Windows place (Program Files, Windows) where the program cannot write without
/// administrator rights.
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

/// Run a program with administrator rights (a UAC prompt) and wait until it ends. Returns the exit code; `Err` — the
/// user refused or the launch failed.
pub fn run_elevated(file: &str, params: &str) -> Result<u32, String> {
    run_elevated_for(file, params, 120_000)
}

/// `run_elevated` with a time limit of its own, ms.
pub fn run_elevated_for(file: &str, params: &str, limit: u32) -> Result<u32, String> {
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() && std::env::var_os("TEKA_TEST_REFUSE").is_some() {
        return Err(crate::i18n::t("Потрібен дозвіл адміністратора (запит Windows було відхилено).").into());
    }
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
        // the UAC prompt goes above Teka's window, not behind it
        sei.hwnd = main_window() as _;
        if ShellExecuteExW(&mut sei) == 0 || sei.hProcess.is_null() {
            return Err(crate::i18n::t("Потрібен дозвіл адміністратора (запит Windows було відхилено).").into());
        }
        WaitForSingleObject(sei.hProcess, limit);
        let mut code = 1u32;
        GetExitCodeProcess(sei.hProcess, &mut code);
        CloseHandle(sei.hProcess);
        Ok(code)
    }
}

/// Run a program with administrator rights without waiting for it.
pub fn start_elevated(file: &str, params: &str) -> bool {
    crate::win::run_verb("runas", file, params, None)
}

/// Delete a file at the next reboot (for an exe that is still running).
pub fn delete_on_reboot(p: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    unsafe {
        MoveFileExW(crate::win::wide(p).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}
