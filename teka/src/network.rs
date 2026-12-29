//! “Network” in Teka's pane (0.44.13): computers that Windows sees (Explorer's “Network”), and the shared folders of
//! a computer (`\\server`). Further on they are ordinary folders `\\server\folder`. Everything is read in a
//! background thread: the network may take seconds to answer.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::model::Entry;

/// `\\server` without a folder (the root of the server).
pub fn is_server_root(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let s = s.trim_end_matches('\\');
    s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\") && s.len() > 2 && !s[2..].contains('\\')
}

/// `\\server\folder` (the root of a shared folder) → `\\server`.
pub fn share_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let s = s.trim_end_matches('\\');
    let rest = s.strip_prefix(r"\\").filter(|_| !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))?;
    let (srv, share) = rest.split_once('\\')?;
    (!srv.is_empty() && !share.is_empty() && !share.contains('\\')).then(|| format!(r"\\{srv}"))
}

/// The last known listing of “Network”: shown at once, a fresh one is read in the background (0.45.1).
#[derive(Default)]
struct Seen {
    list: Option<Result<Vec<Entry>, String>>,
    busy: bool,
    at: Option<Instant>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { list: None, busy: false, at: None });
static READY: Condvar = Condvar::new();
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether the listing changed after it was shown (then read the “Network” tabs again).
pub fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

/// The pointer is on “Network” in the tree: start reading before the click.
pub fn prefetch() {
    refresh(Duration::from_secs(60));
}

/// Read the listing again if it is older than `age`. Windows does not get answers from devices at once, so the
/// listing is taken three times — as in Explorer, where they appear gradually.
fn refresh(age: Duration) {
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if s.busy || s.at.is_some_and(|t| t.elapsed() < age) {
        return;
    }
    s.busy = std::thread::Builder::new()
        .name("network".into())
        .spawn(|| {
            let same = |a: &Result<Vec<Entry>, String>, b: &Result<Vec<Entry>, String>| match (a, b) {
                (Ok(a), Ok(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.path == y.path && x.name == y.name),
                (Err(a), Err(b)) => a == b,
                _ => false,
            };
            for (i, wait) in [0, 2000, 4000].into_iter().enumerate() {
                std::thread::sleep(Duration::from_millis(wait));
                let new = computers();
                let last = i == 2;
                let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                // a brief failure does not remove devices already shown
                let keep = new.is_err() && !last && matches!(&s.list, Some(Ok(_)));
                let changed = !keep && !s.list.as_ref().is_some_and(|old| same(old, &new));
                if changed {
                    CHANGED.store(s.list.is_some(), Ordering::Relaxed);
                    s.list = Some(new);
                }
                if last {
                    s.busy = false;
                    s.at = Some(Instant::now());
                }
                drop(s);
                READY.notify_all();
                if changed {
                    crate::win::wake();
                }
            }
        })
        .is_ok();
}

fn entry(name: &str, path: PathBuf) -> Entry {
    let mut e = Entry::blank();
    e.skey = crate::win::sort_key(name);
    e.name = name.to_string();
    e.path = path;
    e.is_dir = true;
    e.attrs = 0x10;
    e
}

/// Content: `None` — computers of the network, `Some("\\server")` — its shared folders.
pub fn list(server: Option<&str>) -> Result<Vec<Entry>, String> {
    match server {
        None => {
            refresh(Duration::from_secs(3));
            let g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
            let (g, _) = READY.wait_timeout_while(g, Duration::from_secs(60), |s| s.list.is_none()).unwrap();
            g.list.clone().unwrap_or_else(|| Err(crate::i18n::t("«Мережа» недоступна").into()))
        }
        Some(s) => shares(s),
    }
}

/// A “Network” device that is not a computer (a router, a media device, a printer): the path is the shell name
/// `::{…}\…`.
pub fn is_device(p: &Path) -> bool {
    p.to_string_lossy().starts_with("::{")
}

/// Open a device the way Explorer does (the default shell action — usually the device's web page).
pub fn open_device(p: &Path) {
    #[cfg(debug_assertions)]
    if crate::win::recorded("device", &p.to_string_lossy(), "") {
        return;
    }
    let p = p.to_path_buf();
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::UI::Shell::{SHParseDisplayName, ShellExecuteExW, SEE_MASK_IDLIST, SHELLEXECUTEINFOW};
        crate::win::com_init();
        let w = crate::win::wide(p.as_os_str());
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) < 0 || pidl.is_null() {
            return;
        }
        let mut si: SHELLEXECUTEINFOW = std::mem::zeroed();
        si.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        si.fMask = SEE_MASK_IDLIST;
        si.lpIDList = pidl as _;
        si.nShow = 1; // SW_SHOWNORMAL
        ShellExecuteExW(&mut si);
        windows_sys::Win32::System::Com::CoTaskMemFree(pidl as _);
    });
}

/// Device type as Explorer writes it (“Router”, “Media device”…).
fn type_of(parse: &str) -> String {
    crate::win::type_name_of(parse).unwrap_or_default()
}

/// Computers and other devices from the Windows “Network” (through the shell: the same way Explorer sees them).
fn computers() -> Result<Vec<Entry>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{IShellFolder, SHBindToObject, SHParseDisplayName, StrRetToStrW, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS, SHGDN_FORPARSING, SHGDN_NORMAL};
    crate::win::com_init();
    let mut v = Vec::new();
    unsafe {
        // “Network” (FOLDERID_NetworkFolder)
        let w = crate::win::wide("::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}");
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None).map_err(|_| crate::i18n::t("«Мережа» недоступна").to_string())?;
        let folder: Result<IShellFolder, _> = SHBindToObject(None, pidl, None);
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
        let folder = folder.map_err(|_| crate::i18n::t("«Мережа» недоступна").to_string())?;
        let mut en = None;
        let _ = folder.EnumObjects(windows::Win32::Foundation::HWND::default(), (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32, &mut en);
        let Some(en) = en else { return Ok(v) };
        loop {
            let mut items = [std::ptr::null_mut::<ITEMIDLIST>(); 1];
            let mut got = 0u32;
            if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let child = items[0];
            let name_of = |flags| {
                let mut sr = Default::default();
                folder.GetDisplayNameOf(child, flags, &mut sr).ok()?;
                let mut p = windows::core::PWSTR::null();
                StrRetToStrW(&mut sr, Some(child), &mut p).ok()?;
                let s = p.to_string().ok();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                s
            };
            let parse = name_of(SHGDN_FORPARSING);
            let shown = name_of(SHGDN_NORMAL);
            windows::Win32::System::Com::CoTaskMemFree(Some(child as *const _));
            let Some(p) = parse.filter(|p| !p.is_empty()) else { continue };
            if is_server_root(Path::new(&p)) {
                // a computer (\\NAME) — then its shared folders
                let shown = shown.unwrap_or_else(|| p.trim_start_matches('\\').to_string());
                let mut e = entry(&shown, PathBuf::from(&p));
                e.type_name = crate::i18n::t("Комп'ютер").into();
                v.push(e);
            } else {
                // a router, a media device, a printer… — opened by the shell
                let shown = shown.unwrap_or_else(|| p.clone());
                let mut e = entry(&shown, PathBuf::from(&p));
                e.is_dir = false;
                e.attrs = 0;
                e.type_name = type_of(&p);
                if e.type_name.is_empty() {
                    e.type_name = crate::i18n::t("Мережевий пристрій").into();
                }
                v.push(e);
            }
        }
    }
    if v.is_empty() {
        return Err(crate::i18n::t("Пристроїв у мережі не знайдено. Увімкніть виявлення мережі в Windows або введіть адресу \\\\комп'ютер у рядку шляху.").into());
    }
    Ok(v)
}

/// Shared folders of a computer (without the hidden “$” and service ones).
fn shares(server: &str) -> Result<Vec<Entry>, String> {
    use windows_sys::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_SPECIAL};
    let srv = crate::win::wide(server);
    let mut v = Vec::new();
    unsafe {
        let mut buf: *mut u8 = std::ptr::null_mut();
        let (mut read, mut total, mut resume) = (0u32, 0u32, 0u32);
        let rc = NetShareEnum(srv.as_ptr(), 1, &mut buf, u32::MAX, &mut read, &mut total, &mut resume);
        if rc != 0 && rc != 234 {
            if !buf.is_null() {
                NetApiBufferFree(buf as _);
            }
            let msg = std::io::Error::from_raw_os_error(rc as i32);
            return Err(crate::tr!("Не вдалося отримати спільні теки {server}: {}", crate::model::io_err(&msg), server));
        }
        let items = std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize);
        for it in items {
            if it.shi1_type & !STYPE_SPECIAL != STYPE_DISKTREE || it.shi1_type & STYPE_SPECIAL != 0 {
                continue;
            }
            let name = it.shi1_netname;
            if name.is_null() {
                continue;
            }
            let n = (0..).take_while(|&i| *name.add(i) != 0).count();
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(name, n));
            if name.ends_with('$') {
                continue;
            }
            v.push(entry(&name, PathBuf::from(format!(r"{server}\{name}"))));
        }
        if !buf.is_null() {
            NetApiBufferFree(buf as _);
        }
    }
    if v.is_empty() {
        return Err(crate::tr!("На {server} немає відкритих спільних тек", server));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_shapes() {
        assert!(is_server_root(Path::new(r"\\MAC")));
        assert!(is_server_root(Path::new(r"\\mac-mini.local\")));
        assert!(!is_server_root(Path::new(r"\\MAC\Users")));
        assert!(!is_server_root(Path::new(r"\\?\C:\x")));
        assert!(!is_server_root(Path::new(r"C:\")));
        assert_eq!(share_server(Path::new(r"\\MAC\Users")).as_deref(), Some(r"\\MAC"));
        assert_eq!(share_server(Path::new(r"\\MAC\Users\")).as_deref(), Some(r"\\MAC"));
        assert_eq!(share_server(Path::new(r"\\MAC\Users\a")), None);
        assert_eq!(share_server(Path::new(r"\\MAC")), None);
    }

    /// Shared folders of this PC (the administrative C$ and IPC$ are hidden).
    #[test]
    fn local_shares() {
        let me = format!(r"\\{}", std::env::var("COMPUTERNAME").unwrap_or("localhost".into()));
        if let Ok(v) = shares(&me) {
            // an empty listing is an error with an explanation, so only open folders get here
            assert!(v.iter().all(|e| !e.name.ends_with('$')), "{:?}", v.iter().map(|e| &e.name).collect::<Vec<_>>());
        }
    }
}
