//! Keys and time, attributes and links, credentials, dark menus and title bar, cloaking a window, size on disk,
//! hashes.

use super::*;

/// Whether a key is pressed now (the virtual code VK_*).
/// The same at this very moment, also while another program has the keyboard (`key_down` knows only what came to our window).
pub fn key_now(vk: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

pub fn key_down(vk: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) as u16 & 0x8000 != 0 }
}

/// Local time of a file: [year, month, day, hour, minute].
pub fn local_parts(t: std::time::SystemTime) -> Option<[u16; 5]> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    let v = (d.as_nanos() / 100) as u64 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 };
    unsafe {
        let mut st: SYSTEMTIME = zeroed();
        let mut lt: SYSTEMTIME = zeroed();
        if FileTimeToSystemTime(&ft, &mut st) == 0 || SystemTimeToTzSpecificLocalTime(null(), &st, &mut lt) == 0 {
            return None;
        }
        Some([lt.wYear, lt.wMonth, lt.wDay, lt.wHour, lt.wMinute])
    }
}

/// Local time of a file as “dd.mm.yyyy hh:mm”.
pub fn local_time_string(t: std::time::SystemTime) -> Option<String> {
    let [y, mo, d, h, mi] = local_parts(t)?;
    Some(format!("{d:02}.{mo:02}.{y} {h:02}:{mi:02}"))
}

/// Number of the local day since 1970-01-01 (for grouping by date).
pub fn local_day(t: std::time::SystemTime) -> Option<i64> {
    let [y, m, d, _, _] = local_parts(t)?;
    let (y, m, d) = (y as i64, m as i64, d as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

// ---------------------------------------------------------------- attributes, time, links

pub fn set_attrs(p: &Path, a: u32) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;
    let a = a & (0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x2000);
    let a = if a == 0 { 0x80 } else { a };
    if unsafe { SetFileAttributesW(wide(p).as_ptr(), a) } == 0 {
        Err(crate::tr!("Не вдалося змінити атрибути «{}»: {}", p.display(), crate::model::io_err(&std::io::Error::last_os_error())))
    } else {
        Ok(())
    }
}

/// Change the modification/creation time (for folders too).
pub fn set_times(p: &Path, modified: Option<std::time::SystemTime>, created: Option<std::time::SystemTime>) -> Result<(), String> {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    if modified.is_none() && created.is_none() {
        return Ok(());
    }
    let f = std::fs::OpenOptions::new()
        .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS — so that folders open
        .open(p)
        .map_err(|e| crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)))?;
    let mut t = std::fs::FileTimes::new();
    if let Some(m) = modified {
        t = t.set_modified(m);
    }
    if let Some(c) = created {
        t = t.set_created(c);
    }
    f.set_times(t).map_err(|e| crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)))
}

/// Local time → SystemTime.
pub fn local_to_system(y: u16, mo: u16, d: u16, h: u16, mi: u16, s: u16) -> Option<std::time::SystemTime> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    unsafe {
        let lt = SYSTEMTIME { wYear: y, wMonth: mo, wDayOfWeek: 0, wDay: d, wHour: h, wMinute: mi, wSecond: s, wMilliseconds: 0 };
        let mut st: SYSTEMTIME = zeroed();
        let mut ft: FILETIME = zeroed();
        if TzSpecificLocalTimeToSystemTime(null(), &lt, &mut st) == 0 || SystemTimeToFileTime(&st, &mut ft) == 0 {
            return None;
        }
        let v = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        let unix = v.checked_sub(116_444_736_000_000_000)?;
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix * 100))
    }
}

/// A .lnk shortcut through IShellLinkW + IPersistFile (the thread must have COM STA).
pub fn create_shortcut(target: &Path, lnk: &Path) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|_| crate::i18n::t("Не вдалося створити ярлик (COM)").to_string())?;
        let t = wide(target);
        link.SetPath(PCWSTR(t.as_ptr())).map_err(|e| crate::tr!("Ярлик: {}", crate::errtext::com(&e)))?;
        if let Some(d) = target.parent() {
            let dw = wide(d);
            let _ = link.SetWorkingDirectory(PCWSTR(dw.as_ptr()));
        }
        let pf: IPersistFile = link.cast().map_err(|_| crate::i18n::t("Не вдалося зберегти ярлик").to_string())?;
        let l = wide(lnk);
        pf.Save(PCWSTR(l.as_ptr()), true).map_err(|e| crate::tr!("Не вдалося зберегти ярлик: {}", crate::errtext::com(&e)))
    }
}

/// What is inside a .lnk shortcut.
#[derive(Clone, Debug, Default)]
pub struct ShortcutInfo {
    /// Path to the object; for objects without a path (programs from the Microsoft Store) — their name.
    pub target: String,
    /// `target` is a real file system path.
    pub is_path: bool,
    pub args: String,
    pub dir: String,
    pub comment: String,
}

/// Read a .lnk shortcut (the thread must have COM STA). The target comes through a PIDL, so shortcuts without a path
/// work too.
pub fn read_shortcut(lnk: &Path) -> Option<ShortcutInfo> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, SHGetNameFromIDList, SHGetPathFromIDListW, ShellLink, SIGDN_NORMALDISPLAY};
    fn text(buf: &[u16]) -> String {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        let l = wide(lnk);
        pf.Load(PCWSTR(l.as_ptr()), STGM_READ).ok()?;
        let mut info = ShortcutInfo::default();
        if let Ok(pidl) = link.GetIDList() {
            if !pidl.is_null() {
                let mut buf = [0u16; 260];
                if SHGetPathFromIDListW(pidl, &mut buf).as_bool() {
                    info.target = text(&buf);
                    info.is_path = !info.target.is_empty();
                }
                if info.target.is_empty() {
                    if let Ok(n) = SHGetNameFromIDList(pidl, SIGDN_NORMALDISPLAY) {
                        info.target = n.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(n.0 as *const c_void));
                    }
                }
                CoTaskMemFree(Some(pidl as *const c_void));
            }
        }
        let mut buf = vec![0u16; 4096];
        if link.GetArguments(&mut buf).is_ok() {
            info.args = text(&buf);
        }
        let mut buf = [0u16; 1024];
        if link.GetWorkingDirectory(&mut buf).is_ok() {
            info.dir = expand_env(&text(&buf));
        }
        let mut buf = [0u16; 1024];
        if link.GetDescription(&mut buf).is_ok() {
            info.comment = text(&buf);
        }
        Some(info)
    }
}

/// `fs::rename` that never replaces: the one of Rust silently destroys a file (or an empty folder) that already has the new
/// name (until 0.54 F2 did). Changing only the case of the name is allowed. Use it for everything the user renames.
/// Windows itself refuses, in one step: a check of ours beforehand compared the names by other rules than the disk and left a
/// moment in which another program could make the file.
pub fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    if unsafe { MoveFileExW(long(from).as_ptr(), long(to).as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// A path for functions that take only 260 letters otherwise.
pub fn long(p: &Path) -> Vec<u16> {
    let s = p.to_string_lossy();
    if s.chars().count() < 240 || s.starts_with("\\\\?\\") || !p.is_absolute() {
        return wide(p);
    }
    let s = s.replace('/', "\\");
    match s.strip_prefix("\\\\") {
        Some(rest) => wide(Path::new(&format!("\\\\?\\UNC\\{rest}"))),
        None => wide(Path::new(&format!("\\\\?\\{s}"))),
    }
}

pub fn hard_link(existing: &Path, new: &Path) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::CreateHardLinkW;
    if unsafe { CreateHardLinkW(wide(new).as_ptr(), wide(existing).as_ptr(), null()) } == 0 {
        Err(crate::tr!("Жорстке посилання: {}", crate::model::io_err(&std::io::Error::last_os_error())))
    } else {
        Ok(())
    }
}

pub fn symlink(target: &Path, link: &Path, dir: bool) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::CreateSymbolicLinkW;
    // 0x2 — SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE (developer mode)
    let flags = 0x2 | if dir { 0x1 } else { 0 };
    if unsafe { CreateSymbolicLinkW(wide(link).as_ptr(), wide(target).as_ptr(), flags) } == 0 {
        let e = std::io::Error::last_os_error();
        Err(if e.raw_os_error() == Some(1314) {
            crate::i18n::t("Символьне посилання потребує режиму розробника Windows або запуску від адміністратора").into()
        } else {
            crate::tr!("Символьне посилання: {}", crate::model::io_err(&e))
        })
    } else {
        Ok(())
    }
}

/// A junction for a folder (through `mklink /J`, no administrator rights needed).
pub fn junction(target: &Path, link: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| crate::model::any_err(&e))?;
    if out.status.success() {
        Ok(())
    } else {
        // what `mklink` prints is in the language of Windows
        Err(crate::i18n::t("Не вдалося створити з'єднання тек (junction)").into())
    }
}

/// Read a password from Windows Credential Manager (a generic entry).
pub fn cred_read(target: &str) -> Option<String> {
    use windows_sys::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
    unsafe {
        let mut c: *mut CREDENTIALW = null_mut();
        if CredReadW(wide(target).as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 || c.is_null() {
            return None;
        }
        let n = (*c).CredentialBlobSize as usize / 2;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts((*c).CredentialBlob as *const u16, n));
        CredFree(c as *const c_void);
        Some(s)
    }
}

/// Save a password in Windows Credential Manager (for the current user).
pub fn cred_write(target: &str, secret: &str) -> bool {
    use windows_sys::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
    unsafe {
        let mut t = wide(target);
        let mut user = wide("Teka");
        let blob: Vec<u16> = secret.encode_utf16().collect();
        let mut c: CREDENTIALW = zeroed();
        c.Type = CRED_TYPE_GENERIC;
        c.TargetName = t.as_mut_ptr();
        c.UserName = user.as_mut_ptr();
        c.CredentialBlobSize = (blob.len() * 2) as u32;
        c.CredentialBlob = blob.as_ptr() as *mut u8;
        c.Persist = CRED_PERSIST_LOCAL_MACHINE;
        CredWriteW(&c, 0) != 0
    }
}

/// Dark or light Windows menus (context menu, submenus) and the title bar. Uses uxtheme functions that are
/// undocumented but stable since Windows 10 1903 (ordinals 135 SetPreferredAppMode and 136 FlushMenuThemes), like
/// Explorer.
pub fn set_dark_menus(dark: bool) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let ux = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if ux.is_null() {
            return;
        }
        // 2 = ForceDark, 3 = ForceLight
        if let Some(f) = GetProcAddress(ux, 135 as *const u8) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(ux, 136 as *const u8) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

/// A dark title bar (DWMWA_USE_IMMERSIVE_DARK_MODE).
pub fn set_dark_titlebar(hwnd: *mut c_void, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let v: i32 = dark as i32;
    // colour of the title bar (Windows 11, attributes 35 and 36): in the black and custom themes — from the palette,
    // in others — the system one (0xFFFFFFFF). Windows 10 ignores these attributes.
    let (cap, txt) = if crate::theme::is_own() {
        let p = crate::theme::pal();
        let c = |c: eframe::egui::Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
        (c(p.title), c(p.text))
    } else {
        (0xFFFF_FFFF, 0xFFFF_FFFF)
    };
    unsafe {
        DwmSetWindowAttribute(hwnd as _, 20, &v as *const i32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd as _, 35, &cap as *const u32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd as _, 36, &txt as *const u32 as *const c_void, 4);
    }
}

/// Cloak a window (DWM, attribute 13): it exists and is drawn, but is not on the screen. This hides a window for its
/// first frames — Windows shows a newly opened window white until the program gives the first frame.
pub fn cloak(hwnd: *mut c_void, on: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let v: i32 = on as i32;
    unsafe {
        DwmSetWindowAttribute(hwnd as _, 13, &v as *const i32 as *const c_void, 4);
    }
}

/// The monitor a window is on: (its middle, the area without the taskbar: left, top, right, bottom), screen pixels.
pub fn monitor_of(hwnd: *mut c_void) -> Option<([i32; 2], [i32; 4])> {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    monitor_info(unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) } as isize)
}

fn monitor_info(m: isize) -> Option<([i32; 2], [i32; 4])> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut i: MONITORINFO = unsafe { std::mem::zeroed() };
    i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if m == 0 || unsafe { GetMonitorInfoW(m as _, &mut i) } == 0 {
        return None;
    }
    let (r, w) = (i.rcMonitor, i.rcWork);
    Some(([(r.left + r.right) / 2, (r.top + r.bottom) / 2], [w.left, w.top, w.right, w.bottom]))
}

/// Put a window in the middle of the monitor that has this point, no larger than its free area; `false` — there is no such monitor any more.
pub fn move_to_monitor(hwnd: *mut c_void, at: [i32; 2]) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let m = unsafe { MonitorFromPoint(POINT { x: at[0], y: at[1] }, MONITOR_DEFAULTTONULL) } as isize;
    let Some((_, w)) = monitor_info(m) else { return false };
    // twice: on a monitor with another scale the window gets another size on arrival
    for _ in 0..2 {
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd as _, &mut r) == 0 {
                return false;
            }
            let (cx, cy) = ((r.right - r.left).min(w[2] - w[0]), (r.bottom - r.top).min(w[3] - w[1]));
            let (x, y) = (w[0] + (w[2] - w[0] - cx) / 2, w[1] + (w[3] - w[1] - cy) / 2);
            SetWindowPos(hwnd as _, std::ptr::null_mut(), x, y, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    true
}

/// The greatest side of all the monitors, pixels.
pub fn largest_monitor_side() -> u32 {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    unsafe extern "system" fn one(_: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> i32 {
        unsafe {
            let (r, out) = (&*r, &mut *(out as *mut u32));
            *out = (*out).max((r.right - r.left) as u32).max((r.bottom - r.top) as u32);
        }
        1
    }
    let mut side = 1920u32;
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(one), &mut side as *mut u32 as LPARAM);
    }
    side
}

/// The window is shown and hidden at once, without the animation of Windows (DWM, attribute 3).
pub fn no_transitions(hwnd: *mut c_void) {
    let v: i32 = 1;
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd as _, 3, &v as *const i32 as *const c_void, 4);
    }
}

/// Wait until what has been drawn is on the screen.
pub fn dwm_flush() {
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
}

/// Hide all the windows of this process, before the process ends. Windows fades a window out from its last picture,
/// but the frame of a window whose process is gone is dropped at once: the content jumped up by the height of the
/// title bar, and a white band stayed at the bottom and on the right (0.49.5).
pub fn hide_windows() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, ShowWindowAsync, SW_HIDE};
    unsafe extern "system" fn one(h: HWND, _: LPARAM) -> i32 {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == GetCurrentProcessId() && IsWindowVisible(h) != 0 {
                cloak(h as _, true);
                ShowWindowAsync(h, SW_HIDE);
            }
        }
        1
    }
    unsafe {
        EnumWindows(Some(one), 0);
    }
}

/// A “Yes / No” confirmation window (modal to the main window).
pub fn confirm(title: &str, text: &str) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO};
    unsafe { MessageBoxW(GetActiveWindow(), wide(text).as_ptr(), wide(title).as_ptr(), MB_YESNO | MB_ICONWARNING) == IDYES }
}

/// Hashing through Windows CNG (BCrypt): 1 — MD5, 2 — SHA-1, 3 — SHA-256.
pub struct Hasher {
    alg: windows_sys::Win32::Security::Cryptography::BCRYPT_ALG_HANDLE,
    h: windows_sys::Win32::Security::Cryptography::BCRYPT_HASH_HANDLE,
    len: usize,
}

impl Hasher {
    pub fn new(algo: usize) -> Option<Self> {
        use windows_sys::Win32::Security::Cryptography::*;
        let (id, len) = match algo {
            1 => (BCRYPT_MD5_ALGORITHM, 16),
            2 => (BCRYPT_SHA1_ALGORITHM, 20),
            3 => (BCRYPT_SHA256_ALGORITHM, 32),
            _ => return None,
        };
        unsafe {
            let mut alg = null_mut();
            if BCryptOpenAlgorithmProvider(&mut alg, id, null(), 0) != 0 {
                return None;
            }
            let mut h = null_mut();
            if BCryptCreateHash(alg, &mut h, null_mut(), 0, null(), 0, 0) != 0 {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            Some(Hasher { alg, h, len })
        }
    }

    pub fn update(&mut self, b: &[u8]) -> Option<()> {
        unsafe { (windows_sys::Win32::Security::Cryptography::BCryptHashData(self.h, b.as_ptr(), b.len() as u32, 0) == 0).then_some(()) }
    }

    pub fn finish(self) -> Option<Vec<u8>> {
        let mut out = vec![0u8; self.len];
        unsafe { (windows_sys::Win32::Security::Cryptography::BCryptFinishHash(self.h, out.as_mut_ptr(), out.len() as u32, 0) == 0).then_some(out) }
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        use windows_sys::Win32::Security::Cryptography::*;
        unsafe {
            BCryptDestroyHash(self.h);
            BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

/// The version written into an exe: “0.56.0”.
pub fn file_version(p: &Path) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
    let w = wide(p);
    unsafe {
        let n = GetFileVersionInfoSizeW(w.as_ptr(), null_mut());
        let mut b = vec![0u8; n as usize];
        if n == 0 || GetFileVersionInfoW(w.as_ptr(), 0, n, b.as_mut_ptr() as _) == 0 {
            return None;
        }
        let (mut at, mut len) = (null_mut(), 0);
        if VerQueryValueW(b.as_ptr() as _, wide("\\").as_ptr(), &mut at, &mut len) == 0 || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let i = (at as *const VS_FIXEDFILEINFO).read_unaligned();
        Some(format!("{}.{}.{}", i.dwFileVersionMS >> 16, i.dwFileVersionMS & 0xFFFF, i.dwFileVersionLS >> 16))
    }
}

/// Size of a file on disk: the compressed/sparse size rounded up to the volume's cluster.
pub fn size_on_disk(p: &Path) -> Option<u64> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, GetDiskFreeSpaceW, GetVolumePathNameW};
    static CLUSTER: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
    let w = wide(p);
    unsafe {
        let mut hi = 0u32;
        let lo = GetCompressedFileSizeW(w.as_ptr(), &mut hi);
        if lo == u32::MAX && windows_sys::Win32::Foundation::GetLastError() != 0 {
            return None;
        }
        let size = (hi as u64) << 32 | lo as u64;
        let mut vol = [0u16; 300];
        let root = if GetVolumePathNameW(w.as_ptr(), vol.as_mut_ptr(), vol.len() as u32) != 0 {
            String::from_utf16_lossy(&vol[..vol.iter().position(|&c| c == 0).unwrap_or(0)])
        } else {
            String::new()
        };
        let mut g = CLUSTER.lock().unwrap();
        let map = g.get_or_insert_with(HashMap::new);
        let cl = *map.entry(root.clone()).or_insert_with(|| {
            let (mut spc, mut bps, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
            let rw = wide(&root);
            if GetDiskFreeSpaceW(rw.as_ptr(), &mut spc, &mut bps, &mut free, &mut total) != 0 {
                (spc as u64 * bps as u64).max(1)
            } else {
                4096
            }
        });
        Some(size.div_ceil(cl) * cl)
    }
}

/// The UI thread's DPI mode, remembered on the first frame (`keep_dpi`).
static UI_DPI: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Give the UI thread its DPI mode back. Preview handlers running inside Teka's process
/// (Word, Excel: `DisableLowILProcessIsolation`) change the thread's DPI mode and do not
/// restore it — and Windows stretched windows created afterwards (the viewer) twofold:
/// large blurry text, the document in a quarter of the window (0.49.1). Called every frame.
pub fn keep_dpi() {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::HiDpi::{AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext};
    unsafe {
        let cur = GetThreadDpiAwarenessContext();
        let want = UI_DPI.load(Ordering::Relaxed);
        if want == 0 {
            UI_DPI.store(cur as isize, Ordering::Relaxed);
        } else if AreDpiAwarenessContextsEqual(cur, want as _) == 0 {
            SetThreadDpiAwarenessContext(want as _);
        }
    }
}

/// Saves the thread's DPI mode and restores it when dropped —
/// around preview handler calls (`preview.rs`).
pub struct DpiGuard(isize);

pub fn dpi_guard() -> DpiGuard {
    use windows_sys::Win32::UI::HiDpi::GetThreadDpiAwarenessContext;
    DpiGuard(unsafe { GetThreadDpiAwarenessContext() } as isize)
}

impl Drop for DpiGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;
        unsafe {
            SetThreadDpiAwarenessContext(self.0 as _);
        }
    }
}

#[cfg(test)]
mod dpi_tests {
    use windows_sys::Win32::UI::HiDpi::{AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_UNAWARE};

    /// A monitor that is not there any more: the window stays where Windows has put it.
    #[test]
    fn no_such_monitor() {
        assert!(!super::move_to_monitor(std::ptr::null_mut(), [-900_000, -900_000]));
    }

    #[test]
    fn dpi_mode_is_restored() {
        // a separate thread: `UI_DPI` remembers the mode of the thread that called first
        std::thread::spawn(|| unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let before = GetThreadDpiAwarenessContext();
            {
                let _g = super::dpi_guard();
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE);
            }
            assert!(AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), before) != 0);
            super::keep_dpi();
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE);
            super::keep_dpi();
            assert!(AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), before) != 0);
        })
        .join()
        .unwrap();
    }
}
