//! Background mode (0.26): the tray icon, autostart with Windows, a double click on the desktop. Each part is a
//! separate thread with its own Win32 message loop; Teka's window is shown with `system::bring_to_front` (Win32),
//! and egui learns about it from `system::take_shown`.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eframe::egui;

use crate::win::wide;

/// The user chose “Exit” in the tray menu: closing the window must really end the program.
static QUIT: AtomicBool = AtomicBool::new(false);

/// “Exit” from the menu: close the program instead of hiding it in the tray.
pub fn request_quit() {
    QUIT.store(true, Ordering::Relaxed);
}

pub fn quitting() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// Wake the window thread (an egui frame), e.g. after the window was hidden outside egui.
pub fn wake_ui() {
    if let Some(c) = TRAY_CTX.get() {
        c.request_repaint();
    }
}

/// Background mode is in effect: the tray icon is there and “Exit” was not chosen — closing the window only hides
/// it.
pub fn hides_on_close() -> bool {
    TRAY_HWND.load(Ordering::Relaxed) != 0 && !quitting()
}

// ---------------------------------------------------------------- autostart

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Teka";

/// Command line for the Run key: this exe in background mode.
fn run_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --background", exe.display()))
}

/// Task Scheduler task for autostart (0.44.10).
fn task_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    // a copy for tests has a task of its own
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() {
        return "TekaTestLive";
    }
    // tasks belong to the whole PC: with one Teka for all users each has a task of their own
    NAME.get_or_init(|| match std::env::var("USERNAME") {
        Ok(u) if crate::install::is_for_all() => format!("{OLD_TASK} ({u})"),
        _ => OLD_TASK.into(),
    })
}

const OLD_TASK: &str = "Teka";

/// The task from before Teka was installed for all users, if it is of this user: it would start Teka a second time.
fn drop_old_task() {
    if !task_name().starts_with("Teka (") {
        return;
    }
    let Some(x) = task_text(OLD_TASK) else { return };
    let me = [std::env::var("USERDOMAIN").and_then(|d| Ok(format!("{d}\\{}", std::env::var("USERNAME")?))).unwrap_or_default(), crate::system::user_sid().unwrap_or_default()];
    if tag(&x, "UserId").is_some_and(|u| me.iter().any(|m| !m.is_empty() && m.eq_ignore_ascii_case(&u))) {
        task_delete(OLD_TASK);
    }
}

/// The value in Run of this user (or of the one being cleaned) if it starts this exe.
pub fn clear_run_value() {
    if run_value_is_ours(RUN_NAME) {
        crate::system::reg_delete_value(RUN_KEY, Some(RUN_NAME));
    }
}

/// Tasks of all users that start this exe (with administrator rights). `only` — the beginning of their names.
pub fn delete_all_tasks(only: &str) {
    let Some(exe) = std::env::current_exe().ok() else { return };
    let dir = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\Tasks");
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with(only) && task_exe(&name).is_some_and(|e| same_path(&e, &exe)) {
            task_delete(&name);
        }
    }
}

/// Start Teka with Windows. Since 0.44.10 — with an “at log on” task: Windows runs it right after signing in, while
/// programs from the Run key start with a delay and one by one, after Explorer (for one user Teka appeared a minute
/// or more later, and the double click on the desktop did not work for a long time). If the task could not be
/// created — as before, the value “Teka” in HKCU\…\Run. Turning it off removes both.
pub fn set_autostart(enable: bool) -> Result<(), String> {
    drop_old_task();
    if !enable {
        task_delete(task_name());
        return set_run_value(RUN_NAME, false);
    }
    let exe = std::env::current_exe().map_err(|_| crate::i18n::t("Не вдалося визначити шлях програми").to_string())?;
    if task_exe(task_name()).is_some_and(|e| same_path(&e, &exe)) || task_create(task_name(), &exe).is_ok() {
        // there is a task — a Run value would start Teka a second time (later)
        if run_value_is_ours(RUN_NAME) {
            crate::system::reg_delete_value(RUN_KEY, Some(RUN_NAME));
        }
        return Ok(());
    }
    set_run_value(RUN_NAME, true)
}

fn same_path(a: &str, b: &std::path::Path) -> bool {
    a.trim().trim_matches('"').eq_ignore_ascii_case(&b.to_string_lossy())
}

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(crate::win::system_program("schtasks.exe"))
        .args(args)
        .stdin(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Description of the task: this user's log on, no administrator rights, normal priority (the default priority of
/// tasks is 7, below normal), no limits on time and battery power.
fn task_xml(exe: &std::path::Path) -> String {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => String::new(),
    };
    let user = xml_escape(&user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Teka: start in the background at sign-in</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>--background</Arguments></Exec></Actions>
</Task>
"#,
        xml_escape(&exe.to_string_lossy())
    )
}

fn task_create(name: &str, exe: &std::path::Path) -> Result<(), String> {
    // schtasks reads the XML as UTF-16 (with a BOM)
    let f = std::env::temp_dir().join(format!("teka-task-{}.xml", std::process::id()));
    let mut bytes = vec![0xFF, 0xFE];
    for u in task_xml(exe).encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(&f, bytes).map_err(|e| crate::model::io_err(&e))?;
    let out = schtasks(&["/Create", "/TN", name, "/XML", &f.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&f);
    match out {
        Some(o) if o.status.success() => Ok(()),
        Some(o) => Err(crate::tr!("Планувальник завдань Windows відмовив (код {})", o.status.code().unwrap_or(-1))),
        None => Err(crate::errtext::os(2)),
    }
}

fn task_text(name: &str) -> Option<String> {
    let o = schtasks(&["/Query", "/TN", name, "/XML"])?;
    if !o.status.success() {
        return None;
    }
    // the output is XML; look for <Command>…</Command>
    let b = &o.stdout;
    Some(if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(b).into_owned()
    })
}

/// The exe the task runs (`None` — no task).
fn task_exe(name: &str) -> Option<String> {
    tag(&task_text(name)?, "Command")
}

/// The text of the first element of this name.
fn tag(text: &str, name: &str) -> Option<String> {
    let start = text.find(&format!("<{name}>"))? + name.len() + 2;
    let end = text[start..].find(&format!("</{name}>"))? + start;
    Some(text[start..end].replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\""))
}

fn task_delete(name: &str) {
    let _ = schtasks(&["/Delete", "/TN", name, "/F"]);
}

fn set_run_value(name: &str, enable: bool) -> Result<(), String> {
    if enable {
        let cmd = run_command().ok_or(crate::i18n::t("Не вдалося визначити шлях програми"))?;
        // do not rewrite without need (the same path)
        if crate::system::reg_get(RUN_KEY, Some(name)).as_deref() == Some(cmd.as_str()) {
            return Ok(());
        }
        crate::system::reg_set(RUN_KEY, Some(name), &cmd)
    } else {
        crate::system::reg_delete_value(RUN_KEY, Some(name));
        Ok(())
    }
}

/// Update the autostart path at start-up (the exe may have been moved) — only when there is no value, it is already
/// about this exe or its exe no longer exists (0.44.3). Otherwise another copy of Teka with the same teka.json (a
/// portable, test or debug one) took over the autostart of the installed one.
pub fn refresh_autostart() {
    let exe = std::env::current_exe().ok();
    drop_old_task();
    match task_exe(task_name()) {
        // the task is about this exe — only remove the old Run value if it is still there
        Some(e) if exe.as_deref().is_some_and(|x| same_path(&e, x)) => {
            if run_value_is_ours(RUN_NAME) {
                crate::system::reg_delete_value(RUN_KEY, Some(RUN_NAME));
            }
        }
        // the task of another copy that still exists — leave it alone
        Some(e) if std::path::Path::new(e.trim().trim_matches('"')).exists() => {}
        Some(_) => {
            let _ = set_autostart(true);
        }
        None => match crate::system::reg_get(RUN_KEY, Some(RUN_NAME)) {
            // a Run value of another copy — leave it alone; our own (from earlier versions) — move it into the task
            Some(v) if !run_value_dead(&v) && !run_value_is_ours(RUN_NAME) => {}
            _ => {
                let _ = set_autostart(true);
            }
        },
    }
}

/// The Run value leads to an exe that no longer exists.
fn run_value_dead(v: &str) -> bool {
    let v = v.trim();
    let exe = match v.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => v.split(' ').next().unwrap_or(""),
    };
    !exe.is_empty() && !std::path::Path::new(exe).exists()
}

/// Whether autostart is registered for this very exe (the task or the Run value).
pub fn autostart_enabled() -> bool {
    let ours = std::env::current_exe().ok().is_some_and(|x| task_exe(task_name()).is_some_and(|e| same_path(&e, &x)));
    ours || run_value_is_ours(RUN_NAME)
}

fn run_value_is_ours(name: &str) -> bool {
    match (crate::system::reg_get(RUN_KEY, Some(name)), run_command()) {
        (Some(v), Some(c)) => v.eq_ignore_ascii_case(&c),
        _ => false,
    }
}

// ---------------------------------------------------------------- tray icon

const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TRAY_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Teka's icon in the notification area: click — show the window, right click — the menu.
pub struct Tray {
    hwnd: usize,
}

/// HICON from RGBA (app_icon): a 32-bit colour DIB and an empty mask.
unsafe fn make_icon(size: usize) -> *mut c_void {
    use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    let rgba = crate::icons::app_icon(size);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = size as i32;
    bi.bmiHeader.biHeight = -(size as i32); // top to bottom
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = null_mut();
    let color = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if color.is_null() || bits.is_null() {
        return null_mut();
    }
    let dst = std::slice::from_raw_parts_mut(bits as *mut u8, size * size * 4);
    for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
    let mask_bits = vec![0u8; size.div_ceil(16) * 2 * size];
    let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr() as _);
    let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let icon = CreateIconIndirect(&info);
    DeleteObject(color);
    DeleteObject(mask);
    icon as _
}

unsafe fn tray_data(hwnd: *mut c_void) -> windows_sys::Win32::UI::Shell::NOTIFYICONDATAW {
    use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd as _;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    let sz = (GetSystemMetrics(SM_CXSMICON).max(16)) as usize;
    nid.hIcon = make_icon(sz) as _;
    let tip = wide(crate::i18n::app_name());
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid
}

unsafe fn tray_add(hwnd: *mut c_void) {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIM_ADD};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;
    let nid = tray_data(hwnd);
    Shell_NotifyIconW(NIM_ADD, &nid);
    DestroyIcon(nid.hIcon);
}

unsafe fn tray_menu(hwnd: *mut c_void) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let m = CreatePopupMenu();
    AppendMenuW(m, MF_STRING, 1, wide(crate::i18n::t("Відкрити «Теку»")).as_ptr());
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, 2, wide(crate::i18n::t("Вийти з «Теки»")).as_ptr());
    SetMenuDefaultItem(m, 1, 0);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd as _); // otherwise the menu does not go away on a click outside it
    let skin = crate::win::MenuSkin::new();
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd as _, null());
    drop(skin);
    PostMessageW(hwnd as _, WM_NULL, 0, 0);
    DestroyMenu(m);
    match cmd {
        1 => show_main(),
        2 => quit(),
        _ => {}
    }
}

/// Show Teka from the background.
pub fn show_main() {
    if let Some(c) = TRAY_CTX.get() {
        crate::system::show_async(c);
    }
}

/// End the program (from the tray menu): close the main window without hiding it.
fn quit() {
    use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
    QUIT.store(true, Ordering::Relaxed);
    let h = crate::system::main_window();
    if !h.is_null() {
        // a hidden window will handle the request too: closing is in `App::logic`, not in `App::ui`
        unsafe {
            PostMessageW(h as _, 0x0010, 0, 0); // WM_CLOSE
        }
    }
    if let Some(c) = TRAY_CTX.get() {
        c.request_repaint();
    }
}

unsafe extern "system" fn tray_proc(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wp: usize, lp: isize) -> isize {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIM_DELETE};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    match msg {
        WM_TRAY => {
            match (lp as u32) & 0xFFFF {
                0x0202 | 0x0203 => show_main(), // WM_LBUTTONUP, WM_LBUTTONDBLCLK
                0x0205 | 0x007B => tray_menu(hwnd as _), // WM_RBUTTONUP, WM_CONTEXTMENU
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            let nid = tray_data(hwnd as _);
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyIcon(nid.hIcon);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // Explorer was restarted — the icon has to be added again
            tray_add(hwnd as _);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl Tray {
    pub fn start(ctx: egui::Context) -> Result<Tray, String> {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let _ = TRAY_CTX.set(ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || unsafe {
                let inst = GetModuleHandleW(null());
                let class = wide("TekaTray");
                let mut wc: WNDCLASSW = std::mem::zeroed();
                wc.lpfnWndProc = Some(tray_proc);
                wc.hInstance = inst;
                wc.lpszClassName = class.as_ptr();
                RegisterClassW(&wc); // registering again (after turning off and on) is not an error
                TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
                let hwnd = CreateWindowExW(0, class.as_ptr(), wide(crate::i18n::t("Тека — трей")).as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), inst, null());
                if hwnd.is_null() {
                    let _ = tx.send(Err(crate::i18n::t("Не вдалося створити значок у треї").to_string()));
                    return;
                }
                tray_add(hwnd as _);
                let _ = tx.send(Ok(hwnd as usize));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            })
            .map_err(|e| crate::model::any_err(&e))?;
        let hwnd = rx.recv().map_err(|e| crate::model::any_err(&e))??;
        TRAY_HWND.store(hwnd, Ordering::Relaxed);
        Ok(Tray { hwnd })
    }
}

static TRAY_HWND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Remove the tray icon before `process::exit` (restart, update): Drop is not called then, and a “ghost” stayed in
/// the tray that disappeared only under the pointer (0.44.4).
pub fn remove_tray() {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW;
    let h = TRAY_HWND.swap(0, Ordering::Relaxed);
    if h != 0 {
        let mut r = 0usize;
        unsafe { SendMessageTimeoutW(h as _, 0x0010, 0, 0, 0x2, 1000, &mut r) }; // WM_CLOSE, SMTO_ABORTIFHUNG
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW;
        let mut r = 0usize;
        unsafe {
            // synchronously: the icon must disappear before the process exits
            SendMessageTimeoutW(self.hwnd as _, 0x0010, 0, 0, 0x2, 1000, &mut r); // WM_CLOSE, SMTO_ABORTIFHUNG
        }
        // background mode is off — closing the window ends the program again (`hides_on_close`)
        let _ = TRAY_HWND.compare_exchange(self.hwnd, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------- double click on the desktop

/// The previous press of the left button: x, y, time (ms).
static LAST_DOWN: std::sync::Mutex<Option<(i32, i32, u32)>> = std::sync::Mutex::new(None);

/// Whether the second press is a double click with regard to the previous one (the same principle as in Windows).
pub fn is_double(prev: Option<(i32, i32, u32)>, cur: (i32, i32, u32), max_ms: u32, cx: i32, cy: i32) -> bool {
    match prev {
        Some((x, y, t)) => cur.2.wrapping_sub(t) <= max_ms && (cur.0 - x).abs() <= cx / 2 && (cur.1 - y).abs() <= cy / 2,
        None => false,
    }
}

/// What is under the pointer on the desktop.
#[derive(Debug, PartialEq)]
pub enum DesktopHit {
    No,
    /// The icon list (SysListView32 in SHELLDLL_DefView in Progman/WorkerW): an empty spot — if nothing is selected.
    Icons,
    /// Progman/WorkerW itself without a parent — the desktop icons are hidden (or another program shows them).
    Bare,
}

/// Window classes from the click point upwards (window, parent, grandparent; a missing one is an empty string).
pub fn desktop_hit(classes: &[String]) -> DesktopHit {
    let c = |i: usize| classes.get(i).map(String::as_str).unwrap_or("");
    let top = |s: &str| s == "Progman" || s == "WorkerW";
    if c(0) == "SysListView32" && c(1) == "SHELLDLL_DefView" && top(c(2)) {
        DesktopHit::Icons
    } else if top(c(0)) && c(1).is_empty() {
        DesktopHit::Bare
    } else {
        DesktopHit::No
    }
}

fn class_of(h: *mut c_void) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h as _, buf.as_mut_ptr(), 64) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A double click at a point: if it is an empty spot of the desktop — show Teka.
fn check_desktop(x: i32, y: i32) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetParent, SendMessageTimeoutW, WindowFromPoint};
    unsafe {
        let h = WindowFromPoint(POINT { x, y });
        if h.is_null() {
            return;
        }
        let p = GetParent(h);
        let g = if p.is_null() { null_mut() } else { GetParent(p) };
        let cls = |w: *mut c_void| if w.is_null() { String::new() } else { class_of(w) };
        match desktop_hit(&[cls(h as _), cls(p as _), cls(g as _)]) {
            DesktopHit::No => return,
            DesktopHit::Bare => {
                show_main();
                return;
            }
            DesktopHit::Icons => {}
        }
        // a click on an empty spot clears the selection of icons; on an icon — selects it
        std::thread::sleep(std::time::Duration::from_millis(120));
        let mut count = 0usize;
        let ok = SendMessageTimeoutW(h, 0x1032, 0, 0, 0x2, 300, &mut count); // LVM_GETSELECTEDCOUNT
        if ok != 0 && count == 0 {
            show_main();
        }
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wp: usize, lp: isize) -> isize {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CallNextHookEx, GetSystemMetrics, MSLLHOOKSTRUCT, SM_CXDOUBLECLK, SM_CYDOUBLECLK};
    if code >= 0 && wp == 0x0201 {
        // WM_LBUTTONDOWN
        let m = &*(lp as *const MSLLHOOKSTRUCT);
        let cur = (m.pt.x, m.pt.y, m.time);
        let mut last = LAST_DOWN.lock().unwrap_or_else(|e| e.into_inner());
        if is_double(*last, cur, GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK), GetSystemMetrics(SM_CYDOUBLECLK)) {
            *last = None; // a third click is no longer a double one
            let (x, y) = (cur.0, cur.1);
            // checking the window and the selection happens outside the hook (the hook must return at once)
            std::thread::spawn(move || check_desktop(x, y));
        } else {
            *last = Some(cur);
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

/// A low-level mouse hook that watches for a double click on the desktop.
pub struct DesktopHook {
    tid: u32,
}

impl DesktopHook {
    pub fn start(ctx: egui::Context) -> Result<DesktopHook, String> {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, MSG, WH_MOUSE_LL};
        let _ = TRAY_CTX.set(ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("desktop-hook".into())
            .spawn(move || unsafe {
                let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), GetModuleHandleW(null()), 0);
                if hook.is_null() {
                    let _ = tx.send(Err(crate::i18n::t("Не вдалося стежити за кліками по робочому столу").to_string()));
                    return;
                }
                let _ = tx.send(Ok(GetCurrentThreadId()));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
                UnhookWindowsHookEx(hook);
            })
            .map_err(|e| crate::model::any_err(&e))?;
        let tid = rx.recv().map_err(|e| crate::model::any_err(&e))??;
        Ok(DesktopHook { tid })
    }
}

impl Drop for DesktopHook {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW;
        unsafe {
            PostThreadMessageW(self.tid, 0x12, 0, 0); // WM_QUIT
        }
    }
}

/// Whether the press of E was swallowed (then do not let the release of E through either).
static WIN_E_EATEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the Win key is down (by the hook's events).
static WIN_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Win+E (without Ctrl/Alt/Shift) — show Teka instead of Explorer. Other keys go on unchanged.
unsafe extern "system" fn key_proc(code: i32, wp: usize, lp: isize) -> isize {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CallNextHookEx, KBDLLHOOKSTRUCT};
    const VK_E: u32 = 0x45;
    if code >= 0 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        let down = wp == 0x100 || wp == 0x104; // WM_KEYDOWN / WM_SYSKEYDOWN
        // track the state of Win ourselves: inside the hook GetAsyncKeyState is not always up to date
        if k.vkCode == VK_LWIN as u32 || k.vkCode == VK_RWIN as u32 {
            WIN_DOWN.store(down, Ordering::SeqCst);
        }
        if k.vkCode == VK_E {
            let held = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
            if down && WIN_DOWN.load(Ordering::SeqCst) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                // a “blank” key, so that releasing Win does not open the Start menu
                keybd_event(0xE8, 0, 0, 0);
                keybd_event(0xE8, 0, 2, 0);
                if !WIN_E_EATEN.swap(true, Ordering::SeqCst) {
                    // the helper (a separate process) — ask the main Teka through the pipe to show itself
                    std::thread::spawn(|| crate::system::send_to_running("
"));
                }
                return 1;
            }
            if !down && WIN_E_EATEN.swap(false, Ordering::SeqCst) {
                return 1;
            }
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

/// Win+E (0.42): Windows 11 sometimes ignores the registry key for Win+E (`system::set_win_e`), so while Teka is
/// running a low-level keyboard hook catches Win+E. The hook lives in a **separate helper process** (`Teka.exe
/// --win-e-hook <pid>`): Windows does not call a hook of Teka itself while Teka is in front, and then Win+E opened
/// Explorer.
pub struct WinEHook {
    child: std::process::Child,
}

impl WinEHook {
    pub fn start(_ctx: egui::Context) -> Result<WinEHook, String> {
        let exe = std::env::current_exe().map_err(|e| crate::model::any_err(&e))?;
        let child = std::process::Command::new(exe)
            .arg("--win-e-hook")
            .arg(std::process::id().to_string())
            .spawn()
            .map_err(|e| crate::tr!("Не вдалося перехопити Win+E: {}", crate::model::any_err(&e)))?;
        Ok(WinEHook { child })
    }
}

impl Drop for WinEHook {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The Win+E helper process: sets the hook and runs the message loop while the process `parent` is alive.
pub fn run_win_e_hook(parent: u32) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, MSG, WH_KEYBOARD_LL};
    unsafe {
        let proc = OpenProcess(PROCESS_SYNCHRONIZE, 0, parent);
        if proc.is_null() {
            return;
        }
        let tid = GetCurrentThreadId();
        let proc = proc as isize;
        std::thread::spawn(move || {
            WaitForSingleObject(proc as _, INFINITE);
            PostThreadMessageW(tid, 0x12, 0, 0); // WM_QUIT
        });
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), GetModuleHandleW(null()), 0);
        if hook.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
        UnhookWindowsHookEx(hook);
    }
}

// ---------------------------------------------------------------- first-run window

/// The choices in the first-run window.
#[derive(Clone, PartialEq, Debug)]
pub struct Welcome {
    pub explorer: bool,
    pub autostart: bool,
    pub desktop_dbl: bool,
    pub image_viewer: bool,
    /// “Compatible window output”; takes effect after a restart, which follows at once.
    pub gdi_output: bool,
}

impl Default for Welcome {
    fn default() -> Self {
        // the user turns the Explorer replacement on themselves — it changes the behaviour of the whole system
        Welcome { explorer: false, autostart: true, desktop_dbl: true, image_viewer: true, gdi_output: crate::present::enabled() }
    }
}

impl Welcome {
    /// true — “Done” was pressed (apply the choices).
    pub fn ui(&mut self, ctx: &egui::Context) -> bool {
        use egui::RichText;
        let mut done = false;
        let dim = crate::theme::pal().dim;
        egui::Window::new(crate::i18n::t("Ласкаво просимо до «Теки»"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(560.0)
            .show(ctx, |ui| {
                crate::app::dialog_style(ui);
                ui.label(crate::i18n::t("Кілька налаштувань інтеграції з Windows. Їх можна змінити будь-коли: Налаштування → Система → Windows і фоновий режим."));
                ui.add_space(8.0);
                let item = |ui: &mut egui::Ui, v: &mut bool, title: &str, hint: &str| {
                    ui.checkbox(v, RichText::new(title).strong());
                    ui.indent(title, |ui| ui.label(RichText::new(hint).small().color(dim)));
                    ui.add_space(4.0);
                };
                item(ui, &mut self.explorer, crate::i18n::t("Заміна Провідника"), crate::i18n::t("Теки й диски (подвійним кліком, з меню «Пуск») і Win+E відкриватимуться в «Теці». Лише для вашого користувача, вимикається повністю."));
                item(ui, &mut self.autostart, crate::i18n::t("Запускати разом з Windows"), crate::i18n::t("«Тека» стартує схованою: значок у треї, вікно відкривається миттєво. Закриття вікна лише ховає його (вийти — правий клік по значку → «Вийти»)."));
                item(ui, &mut self.desktop_dbl, crate::i18n::t("Подвійний клік по робочому столу"), crate::i18n::t("Подвійний клік по порожньому місці робочого столу відкриває «Теку» (коли вона працює у фоні)."));
                item(ui, &mut self.image_viewer, crate::i18n::t("Вбудований переглядач фото"), crate::i18n::t("Подвійний клік по зображенню відкриває переглядач «Теки» (інакше — програму Windows)."));
                // chosen in the installer already: nothing to ask
                if !crate::present::enabled() {
                    item(ui, &mut self.gdi_output, crate::i18n::t("Вікно мерехтить чи блимає? Увімкнути сумісний вивід вікна"), crate::i18n::t("Ставте галочку, лише якщо бачите мерехтіння. Після «Готово» «Тека» перезапуститься."));
                }
                ui.separator();
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    done = ui.add(crate::app::main_button(crate::i18n::t("  Готово  "))).clicked();
                });
            });
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_of_missing_exe() {
        let me = std::env::current_exe().unwrap();
        assert!(!run_value_dead(&format!("\"{}\" --background", me.display())), "наявний exe");
        assert!(run_value_dead("\"C:\\немає\\такої\\Teka.exe\" --background"), "зниклий exe");
        assert!(run_value_dead("C:\\nope\\Teka.exe --background"), "без лапок");
    }

    #[test]
    fn double_click_detection() {
        assert!(!is_double(None, (10, 10, 1000), 500, 4, 4));
        assert!(is_double(Some((10, 10, 1000)), (11, 9, 1300), 500, 4, 4));
        assert!(!is_double(Some((10, 10, 1000)), (10, 10, 1600), 500, 4, 4)); // slow
        assert!(!is_double(Some((10, 10, 1000)), (20, 10, 1100), 500, 4, 4)); // far
        assert!(is_double(Some((0, 0, u32::MAX - 100)), (0, 0, 100), 500, 4, 4)); // overflow of the time counter
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(desktop_hit(&c(&["SysListView32", "SHELLDLL_DefView", "Progman"])), DesktopHit::Icons);
        assert_eq!(desktop_hit(&c(&["SysListView32", "SHELLDLL_DefView", "WorkerW"])), DesktopHit::Icons);
        assert_eq!(desktop_hit(&c(&["SysListView32", "SHELLDLL_DefView", "CabinetWClass"])), DesktopHit::No); // an Explorer window
        assert_eq!(desktop_hit(&c(&["DirectUIHWND", "SHELLDLL_DefView", "Progman"])), DesktopHit::No);
        assert_eq!(desktop_hit(&c(&["WorkerW", "", ""])), DesktopHit::Bare); // the icons are hidden
        assert_eq!(desktop_hit(&c(&["WorkerW", "Progman", ""])), DesktopHit::No);
    }

    #[test]
    fn autostart_value() {
        // a separate value name, so as not to touch the real autostart
        let name = "TekaTest";
        set_run_value(name, true).unwrap();
        assert!(run_value_is_ours(name));
        assert!(crate::system::reg_get(RUN_KEY, Some(name)).unwrap().ends_with("--background"));
        set_run_value(name, false).unwrap();
        assert!(!run_value_is_ours(name));
        assert!(crate::system::reg_get(RUN_KEY, Some(name)).is_none());
    }

    #[test]
    fn autostart_task() {
        // a separate task, so as not to touch the real autostart
        let name = "TekaTestAutostart";
        let exe = std::path::Path::new(r"C:\Test & Co\Teka.exe");
        task_delete(name);
        assert!(task_exe(name).is_none());
        task_create(name, exe).unwrap();
        let got = task_exe(name).unwrap();
        assert!(same_path(&got, exe), "{got}");
        task_delete(name);
        assert!(task_exe(name).is_none());
    }
}
