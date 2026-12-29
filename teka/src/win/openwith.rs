//! “Open with ▸”: programs for a file, their icons, choosing another program.

use super::*;

// ---------------------------------------------------------------- open with (0.46.8)

/// A program Windows suggests for a file type (SHAssocEnumHandlers).
pub struct AppHandler {
    /// The identifier (usually the full path to the exe) — `open_with_app` finds the program by it.
    pub id: String,
    /// The name for the menu (“Photos”, “Paint”).
    pub name: String,
    /// A 16×16 RGBA icon.
    pub icon: Option<(usize, usize, Vec<u8>)>,
}

/// Extension of a file with the dot (`.jpg`) or None.
pub(super) fn dot_ext(path: &Path) -> Option<String> {
    path.extension().map(|e| format!(".{}", e.to_string_lossy())).filter(|e| e.len() > 1)
}

pub(super) fn enum_handlers(path: &Path) -> Vec<windows::Win32::UI::Shell::IAssocHandler> {
    use windows::Win32::UI::Shell::{SHAssocEnumHandlers, ASSOC_FILTER_RECOMMENDED};
    let Some(ext) = dot_ext(path) else { return Vec::new() };
    let w = wide(&ext);
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = SHAssocEnumHandlers(windows::core::PCWSTR(w.as_ptr()), ASSOC_FILTER_RECOMMENDED) else { return out };
        loop {
            let mut one: [Option<windows::Win32::UI::Shell::IAssocHandler>; 1] = [None];
            let mut got = 0u32;
            if en.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            if let Some(h) = one[0].take() {
                out.push(h);
            }
            if out.len() >= 24 {
                break;
            }
        }
    }
    out
}

/// Recommended programs for a file — for the “Open with ▸” submenu.
pub fn open_with_apps(path: &Path) -> Vec<AppHandler> {
    com_init();
    let mut v: Vec<AppHandler> = Vec::new();
    for h in enum_handlers(path) {
        unsafe {
            let id = h.GetName().map(|p| take_pwstr(p)).unwrap_or_default();
            let name = h.GetUIName().map(|p| take_pwstr(p)).unwrap_or_default();
            if id.is_empty() || name.is_empty() || v.iter().any(|a| a.id.eq_ignore_ascii_case(&id)) {
                continue;
            }
            let mut loc = windows::core::PWSTR::null();
            let mut idx = 0i32;
            // the icon of the exe itself is full-size; the logo of a package (the Store) has transparent margins, so
            // it is only a fallback
            let exe_icon = if id.to_lowercase().ends_with(".exe") { icon_rgba(&id, 0, false, false) } else { None };
            let icon = if exe_icon.is_some() {
                exe_icon
            } else if h.GetIconLocation(&mut loc, &mut idx).is_ok() && !loc.is_null() {
                let file = take_pwstr(loc);
                icon_from_location(&file, idx)
            } else {
                None
            };
            v.push(AppHandler { id, name, icon });
        }
    }
    v
}

/// Logo of a Store program, 16×16 (a transparent margin if the picture is not square).
pub(super) fn package_logo(res: &str) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    let mut buf = [0u16; 1024];
    let src = wide(res);
    if unsafe { SHLoadIndirectString(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, null()) } < 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
    let img = crate::imaging::decode_file(&path, Some(96)).ok()?;
    let (w, h) = (img.width as usize, img.height as usize);
    // “AppList” logos have transparent margins — cut them off, otherwise the icon is smaller than the others
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if img.rgba[(y * w + x) * 4 + 3] > 8 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    // a square around the picture, reduced to 16×16 by averaging (with regard to transparency)
    let side = (x1 - x0).max(y1 - y0);
    let (cx, cy) = (x0 as f32 - (side - (x1 - x0)) as f32 / 2.0, y0 as f32 - (side - (y1 - y0)) as f32 / 2.0);
    let step = side as f32 / 16.0;
    let mut px = vec![0u8; 16 * 16 * 4];
    for ty in 0..16 {
        for tx in 0..16 {
            let (mut acc, mut n) = ([0f32; 4], 0f32);
            let (sx0, sy0) = (cx + tx as f32 * step, cy + ty as f32 * step);
            let k = (step.ceil() as usize).max(1);
            for dy in 0..k {
                for dx in 0..k {
                    let (sx, sy) = ((sx0 + dx as f32 * step / k as f32) as isize, (sy0 + dy as f32 * step / k as f32) as isize);
                    n += 1.0;
                    if sx < 0 || sy < 0 || sx as usize >= w || sy as usize >= h {
                        continue;
                    }
                    let i = (sy as usize * w + sx as usize) * 4;
                    let al = img.rgba[i + 3] as f32;
                    for c in 0..3 {
                        acc[c] += img.rgba[i + c] as f32 * al;
                    }
                    acc[3] += al;
                }
            }
            let o = (ty * 16 + tx) * 4;
            if acc[3] > 0.0 {
                for c in 0..3 {
                    px[o + c] = (acc[c] / acc[3]).round() as u8;
                }
                px[o + 3] = (acc[3] / n).round() as u8;
            }
        }
    }
    Some((16, 16, px))
}

/// A small icon from a file and a number (`path,index`, as in the registry; a negative one is a resource
/// identifier).
pub(super) fn icon_from_location(file: &str, idx: i32) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    let file = std::env::var("SystemRoot").map(|r| file.replace("%SystemRoot%", &r)).unwrap_or_else(|_| file.to_string());
    // “@{package?ms-resource://…}” is the icon of a Store program: ExtractIconEx does not know it, and
    // SHLoadIndirectString gives the path to the package's PNG logo of the right scale
    if file.starts_with('@') {
        return package_logo(&file);
    }
    unsafe {
        let w = wide(&file);
        let mut small = null_mut();
        if ExtractIconExW(w.as_ptr(), idx, null_mut(), &mut small, 1) == 0 || small.is_null() {
            return None;
        }
        let r = hicon_to_rgba(small as _);
        DestroyIcon(small);
        r
    }
}

/// Open a file with the program chosen in the submenu (in the background: starting the program does not hold the
/// window).
pub fn open_with_app(path: PathBuf, id: String) {
    std::thread::spawn(move || {
        com_init();
        let ok = (|| unsafe {
            use windows::Win32::System::Com::IDataObject;
            use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};
            let h = enum_handlers(&path).into_iter().find(|h| h.GetName().map(|p| take_pwstr(p)).is_ok_and(|n| n.eq_ignore_ascii_case(&id)))?;
            let w = wide(&path);
            let item: IShellItem = SHCreateItemFromParsingName(windows::core::PCWSTR(w.as_ptr()), None).ok()?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).ok()?;
            h.Invoke(&data).ok()
        })();
        if ok.is_none() {
            OPEN_ERRORS.lock().unwrap_or_else(|e| e.into_inner()).push(crate::tr!("Не вдалося відкрити «{}»", path.display()));
            wake();
        }
        // the program may read the file after it has started
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

/// “Choose another app” (0.46.8): the Windows window for choosing an app with the buttons “Always” and “Just once” —
/// “Always” makes the program the default for this file type (Windows itself records it). The window appears in 4–8
/// s and is a separate process (OpenWith); the call is in a background thread, the owner is Teka's main window. If
/// the shell menu is not available — SHOpenWithDialog (it has only “Just once”).
pub fn choose_default_app(path: PathBuf) {
    let owner = crate::system::main_window() as isize;
    std::thread::spawn(move || {
        com_init();
        if crate::shellmenu::run_openas(&path, owner) {
            // the shell menu may still access the file while the choosing window is starting
            std::thread::sleep(std::time::Duration::from_secs(5));
            return;
        }
        use windows::Win32::UI::Shell::{SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO};
        let w = wide(&path);
        let info = OPENASINFO {
            pcszFile: windows::core::PCWSTR(w.as_ptr()),
            pcszClass: windows::core::PCWSTR::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
        };
        let hwnd = (owner != 0).then_some(windows::Win32::Foundation::HWND(owner as _));
        // cancelling the window is an “error” too (ERROR_CANCELLED), do not show it
        let _ = unsafe { SHOpenWithDialog(hwnd, &info) };
    });
}

#[cfg(test)]
mod open_with_tests {
    /// Only this PC: for .txt Windows suggests at least Notepad, every program has a name and an identifier.
    #[test]
    #[ignore]
    fn apps_for_txt() {
        let f = std::env::temp_dir().join(std::env::var("TEKA_OW").unwrap_or("teka-open-with.txt".into()));
        std::fs::write(&f, "x").unwrap();
        let apps = super::open_with_apps(&f);
        for a in &apps {
            println!("{} | {} | icon={:?}", a.name, a.id, a.icon.as_ref().map(|(w, h, p)| (w, h, p.chunks(4).filter(|c| c[3] > 0).count())));
        }
        assert!(!apps.is_empty());
        assert!(apps.iter().all(|a| !a.name.is_empty() && !a.id.is_empty()));
        let _ = std::fs::remove_file(&f);
    }
}
