//! The real context menu of Explorer (IContextMenu): 7-Zip, “Send to”, “Open with”, extensions of other programs.
//! The COM interfaces come from the crate `windows` (IShellFolder, IContextMenu/2/3). Submenus that are filled on
//! the fly need the window's messages forwarded to IContextMenu2/3 — for this the program window is temporarily
//! subclassed while the menu is shown (SetWindowSubclass).

use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows::core::{Interface, PCSTR, PCWSTR, PSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, SHBindToObject, SHBindToParent, SHParseDisplayName, CMF_EXPLORE,
    CMF_EXTENDEDVERBS, CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, GCS_VERBW,
};
use windows::Win32::UI::WindowsAndMessaging::HMENU;

use crate::app::Action;
use crate::ctxmenu::MI;
use crate::win::wide;

const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x6FFF;
/// The ids of “New ▸” in the menu of files.
const NEW_ID: u32 = 0x7000;
const NEW_LAST: u32 = 0x7FFF;
/// Teka's items get IDs starting from this number.
const TEKA_ID: u32 = 0x8000;
const CMF_CANRENAME: u32 = 0x10;

/// What the Windows “Open with” submenu is called in different languages (lowercase, without “&” and dots).
const OPEN_WITH_NAMES: &[&str] = &["відкрити за допомогою", "open with", "öffnen mit", "abrir con", "ouvrir avec", "otwórz za pomocą", "открыть с помощью"];

/// What the user chose in the menu.
pub enum Picked {
    Nothing,
    /// The shell itself carried out the command.
    Invoked,
    /// “New ▸” made this file or folder (0.50.1).
    Created(PathBuf),
    /// “Delete” / “Rename” from the Windows menu — Teka carries them out itself (with the log and renaming in the
    /// list).
    Delete,
    Rename,
    /// “Properties” of one file or folder — Teka's own window (`propwin`).
    Properties(PathBuf),
    /// A Teka item.
    Teka(Action),
}

/// A PIDL for a path; freed in Drop.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn new(p: &Path) -> Option<Pidl> {
        let w = wide(p);
        let mut out: *mut ITEMIDLIST = null_mut();
        unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut out, 0, None).ok()? };
        (!out.is_null()).then_some(Pidl(out))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(self.0 as *const c_void)) };
    }
}

const FAR_APART: crate::i18n::TextKey = k!("Команди Windows — лише для файлів з однієї теки");

/// IContextMenu for files (one parent folder) or for the background of a folder.
unsafe fn context_menu(hwnd: HWND, files: &[PathBuf], background: Option<&Path>) -> Result<IContextMenu, String> {
    if let Some(dir) = background {
        let p = Pidl::new(dir).ok_or(crate::i18n::t("Тека недоступна для оболонки"))?;
        let folder: IShellFolder = SHBindToObject(None, p.0, None).map_err(|_| crate::i18n::t("Не вдалося відкрити теку в оболонці").to_string())?;
        return folder.CreateViewObject(hwnd).map_err(|_| crate::i18n::t("Меню теки недоступне").into());
    }
    // the items must be from one parent folder (drives have no parent — that is “This PC”)
    let parent = files.first().ok_or(crate::i18n::t("Нічого не вибрано"))?.parent();
    // (until 0.59 the others were left out without a word)
    if files.iter().any(|f| f.parent() != parent) {
        return Err(FAR_APART.t().into());
    }
    let mut full = Vec::new();
    for f in files {
        full.push(Pidl::new(f).ok_or_else(|| crate::tr!("«{}» недоступний для оболонки", f.display()))?);
    }
    let mut folder: Option<IShellFolder> = None;
    let mut children: Vec<*const ITEMIDLIST> = Vec::new();
    for p in &full {
        let mut last: *mut ITEMIDLIST = null_mut();
        let Ok(f) = SHBindToParent::<IShellFolder>(p.0, Some(&mut last)) else { continue };
        if folder.is_none() {
            folder = Some(f);
        }
        children.push(last); // points inside `full`, lives until the end of the function
    }
    let folder = folder.filter(|_| !children.is_empty()).ok_or(crate::i18n::t("Не вдалося отримати меню оболонки"))?;
    folder.GetUIObjectOf(hwnd, &children, None).map_err(|_| crate::i18n::t("Меню оболонки недоступне").into())
}

/// Both interfaces for forwarding menu messages (while the menu is shown).
struct MsgTarget {
    cm2: Option<IContextMenu2>,
    cm3: Option<IContextMenu3>,
    /// “New ▸” in the menu of files: its own object and the handle of its submenu.
    new: Option<(IContextMenu3, isize)>,
}

/// The “New ▸” of Windows for a folder, put at the end of `menu`; Windows itself offers it only on an empty place, and in
/// a full folder there is none (0.50.1). Its kinds of files come from the registry and from Store apps (Notepad), so an
/// own list would miss some.
unsafe fn add_new_menu(menu: *mut c_void, dir: &Path) -> Option<(IContextMenu, isize)> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Registry::HKEY;
    use windows::Win32::UI::Shell::IShellExtInit;
    use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, DeleteMenu, GetMenuItemCount, GetSubMenu, MF_BYPOSITION};
    const NEW_MENU: windows::core::GUID = windows::core::GUID::from_u128(0xD969A300_E7FF_11D0_A93B_00A0C90F2719);
    let pidl = Pidl::new(dir)?;
    let init: IShellExtInit = CoCreateInstance(&NEW_MENU, None, CLSCTX_INPROC_SERVER).ok()?;
    init.Initialize(Some(pidl.0 as *const ITEMIDLIST), None, Some(HKEY::default())).ok()?;
    let cm: IContextMenu = init.cast().ok()?;
    let before = GetMenuItemCount(menu as _).max(0);
    if before > 0 {
        AppendMenuW(menu as _, 0x800, 0, null());
    }
    let at = GetMenuItemCount(menu as _).max(0);
    let ok = cm.QueryContextMenu(HMENU(menu as _), at as u32, NEW_ID, NEW_LAST, CMF_NORMAL).is_ok();
    let sub = GetSubMenu(menu as _, at) as isize;
    if !ok || sub == 0 {
        while GetMenuItemCount(menu as _) > before {
            DeleteMenu(menu as _, before as u32, MF_BYPOSITION);
        }
        return None;
    }
    Some((cm, sub))
}

/// The names in a folder — to see what a command of the menu has made there. Not for the network: it may be slow.
fn names_in(dir: &Path) -> Option<std::collections::HashSet<std::ffi::OsString>> {
    if crate::win::is_net_path(dir) {
        return None;
    }
    Some(std::fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name()).collect())
}

unsafe extern "system" fn subclass_proc(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize, _id: usize, data: usize) -> isize {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    const WM_DRAWITEM: u32 = 0x2B;
    const WM_MEASUREITEM: u32 = 0x2C;
    const WM_INITMENUPOPUP: u32 = 0x117;
    const WM_MENUCHAR: u32 = 0x120;
    if matches!(msg, WM_DRAWITEM | WM_MEASUREITEM | WM_INITMENUPOPUP | WM_MENUCHAR) {
        let t = &*(data as *const MsgTarget);
        if let Some((cm, sub)) = &t.new {
            // whose message it is: by the menu, or by the id of the item (the third number of both structures)
            let own = match msg {
                WM_INITMENUPOPUP => wp as isize == *sub,
                WM_MENUCHAR => lp == *sub,
                _ => (NEW_ID..=NEW_LAST).contains(&*(lp as *const u32).add(2)),
            };
            if own {
                let mut res = LRESULT(0);
                return match cm.HandleMenuMsg2(msg, WPARAM(wp), LPARAM(lp), Some(&mut res)) {
                    Ok(()) => res.0,
                    Err(_) => DefSubclassProc(hwnd as _, msg, wp, lp),
                };
            }
        }
        if let Some(cm3) = &t.cm3 {
            let mut res = LRESULT(0);
            if cm3.HandleMenuMsg2(msg, WPARAM(wp), LPARAM(lp), Some(&mut res)).is_ok() {
                return res.0;
            }
        } else if let Some(cm2) = &t.cm2 {
            if cm2.HandleMenuMsg(msg, WPARAM(wp), LPARAM(lp)).is_ok() {
                return 0;
            }
        }
    }
    DefSubclassProc(hwnd as _, msg, wp, lp)
}

/// A coloured dot 16×16 (32 bits with alpha) for a menu item; cached for the whole run. An icon of the menu set as a
/// 16×16 bitmap for the native menu (a 32-bit DIB, premultiplied BGRA; cached for the whole run).
fn icon_bitmap(name: &'static str, rgb: [u8; 3]) -> *mut c_void {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Graphics::Gdi::{CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
    static CACHE: Mutex<Option<HashMap<(&'static str, [u8; 3]), isize>>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(h) = map.get(&(name, rgb)) {
        return *h as *mut c_void;
    }
    const N: i32 = 16;
    let Some(src) = crate::menuicons::pixels(name, eframe::egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]), N as u32) else { return null_mut() };
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = N;
        bi.bmiHeader.biHeight = -N;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let h = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if h.is_null() || bits.is_null() {
            return null_mut();
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (N * N * 4) as usize);
        // RGBA → BGRA (both premultiplied)
        for (d, s) in px.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
        map.insert((name, rgb), h as isize);
        h as *mut c_void
    }
}

fn dot_bitmap(rgb: [u8; 3]) -> *mut c_void {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Graphics::Gdi::{CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
    static CACHE: Mutex<Option<HashMap<[u8; 3], isize>>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(h) = map.get(&rgb) {
        return *h as *mut c_void;
    }
    const N: i32 = 16;
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = N;
        bi.bmiHeader.biHeight = -N;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let h = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if h.is_null() || bits.is_null() {
            return null_mut();
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (N * N * 4) as usize);
        let (cx, cy, r) = (7.5f32, 7.5f32, 5.5f32);
        for y in 0..N {
            for x in 0..N {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                let i = ((y * N + x) * 4) as usize;
                // BGRA, premultiplied
                px[i] = (rgb[2] as f32 * a) as u8;
                px[i + 1] = (rgb[1] as f32 * a) as u8;
                px[i + 2] = (rgb[0] as f32 * a) as u8;
                px[i + 3] = (255.0 * a) as u8;
            }
        }
        map.insert(rgb, h as isize);
        h as *mut c_void
    }
}

unsafe fn set_item_bitmap(menu: *mut c_void, id: u32, bmp: *mut c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetMenuItemInfoW, MENUITEMINFOW, MIIM_BITMAP};
    if bmp.is_null() {
        return;
    }
    let mut mi: MENUITEMINFOW = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
    mi.fMask = MIIM_BITMAP;
    mi.hbmpItem = bmp as _;
    SetMenuItemInfoW(menu as _, id, 0, &mi);
}

/// Add Teka's items to a native menu; the actions go to `acts`, ID = TEKA_ID + index.
unsafe fn append(menu: *mut c_void, items: Vec<MI>, acts: &mut Vec<Action>) {
    insert(menu, u32::MAX, items, acts);
}

/// The same, but from the position `at` (`u32::MAX` — at the end).
unsafe fn insert(menu: *mut c_void, mut at: u32, items: Vec<MI>, acts: &mut Vec<Action>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, InsertMenuW};
    const MF_GRAYED: u32 = 0x1;
    const MF_CHECKED: u32 = 0x8;
    const MF_POPUP: u32 = 0x10;
    const MF_SEPARATOR: u32 = 0x800;
    const MF_BYPOSITION: u32 = 0x400;
    let mut put = |f: u32, id: usize, text: *const u16| {
        InsertMenuW(menu as _, at, MF_BYPOSITION | f, id, text);
        if at != u32::MAX {
            at += 1;
        }
    };
    for it in items {
        match it {
            MI::Sep => put(MF_SEPARATOR, 0, null()),
            MI::Item { text, key, action, checked, enabled } => {
                let id = TEKA_ID as usize + acts.len();
                acts.push(action);
                let t = if key.is_empty() { text.t().to_string() } else { format!("{}\t{key}", text.t()) };
                let f = if checked { MF_CHECKED } else { 0 } | if enabled { 0 } else { MF_GRAYED };
                put(f, id, wide(&t).as_ptr());
            }
            MI::Color { text, action, rgb } => {
                let id = TEKA_ID as usize + acts.len();
                acts.push(action);
                put(0, id, wide(text.t()).as_ptr());
                set_item_bitmap(menu, id as u32, dot_bitmap(rgb));
            }
            MI::Icon { text, action, icon, rgb } => {
                let id = TEKA_ID as usize + acts.len();
                acts.push(action);
                put(0, id, wide(text.t()).as_ptr());
                set_item_bitmap(menu, id as u32, icon_bitmap(icon, rgb));
            }
            // a program from “Open with ▸”: the name is not translated, the icon is its own
            MI::App { text, action, icon } => {
                let id = TEKA_ID as usize + acts.len();
                acts.push(action);
                put(0, id, wide(&text).as_ptr());
                if let Some(px) = icon {
                    set_item_bitmap(menu, id as u32, rgba_bitmap(&px));
                }
            }
            MI::Sub(t, v) => {
                let sub = CreatePopupMenu();
                append(sub as _, v, acts);
                put(MF_POPUP, sub as usize, wide(t.t()).as_ptr());
            }
        }
    }
}

/// A program icon (RGBA, not premultiplied) → a 32-bit DIB for a menu item. There are several such items per menu,
/// and a menu does not free its bitmaps itself — the small leak is limited on purpose by a cache keyed by the
/// content.
fn rgba_bitmap(px: &(usize, usize, Vec<u8>)) -> *mut c_void {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows_sys::Win32::Graphics::Gdi::{CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS};
    static CACHE: Mutex<Option<HashMap<u64, isize>>> = Mutex::new(None);
    let (w, h, rgba) = px;
    let key = {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        (w, h, rgba).hash(&mut s);
        s.finish()
    };
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(b) = map.get(&key) {
        return *b as *mut c_void;
    }
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = *w as i32;
        bi.bmiHeader.biHeight = -(*h as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let b = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if b.is_null() || bits.is_null() || rgba.len() < w * h * 4 {
            return null_mut();
        }
        let out = std::slice::from_raw_parts_mut(bits as *mut u8, w * h * 4);
        // RGBA → BGRA, premultiplied
        for (d, s) in out.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            let a = s[3] as u32;
            d.copy_from_slice(&[(s[2] as u32 * a / 255) as u8, (s[1] as u32 * a / 255) as u8, (s[0] as u32 * a / 255) as u8, s[3]]);
        }
        map.insert(key, b as isize);
        b as *mut c_void
    }
}

/// A test copy is never in front, and the pointer belongs to whoever sits at the PC: its menu opens in its own window.
#[cfg(debug_assertions)]
fn test_place(wnd: &mut *mut c_void, pt: &mut windows_sys::Win32::Foundation::POINT) {
    let main = crate::system::main_window() as *mut c_void;
    if crate::testapi::enabled() && !main.is_null() {
        let mut r: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(main as _, &mut r) };
        (*wnd, pt.x, pt.y) = (main, r.left + 60, r.top + 60);
    }
}

/// Show one combined menu at the pointer: Windows items (Explorer, programs) + Teka's items.
/// `files` is empty and `background` is None — only Teka's items.
/// `extended` — the extended Windows menu (like Shift+right click in Explorer).
/// `intercept` — “Delete”/“Rename” are returned to Teka instead of being carried out by the shell.
/// `new_in` — the folder for “New ▸” in the menu of files.
pub fn show(files: &[PathBuf], background: Option<&Path>, new_in: Option<&Path>, extended: bool, intercept: bool, extra: Vec<MI>) -> Result<Picked, String> {
    // a test copy never has the focus, so Windows shows no menu for it: `TEKA_TEST_MENU=delete` is the item “chosen”
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() && intercept {
        match std::env::var("TEKA_TEST_MENU").as_deref() {
            Ok("delete") => return Ok(Picked::Delete),
            Ok("rename") => return Ok(Picked::Rename),
            // an item of ours, by its Ukrainian name
            Ok(v) if v.starts_with("teka:") => {
                fn find(v: Vec<MI>, name: &str) -> Option<crate::app::Action> {
                    v.into_iter().find_map(|m| {
                        let hit = crate::ctxmenu::label_of(&m) == Some(name);
                        match m {
                            MI::Item { action, .. } if hit => Some(action),
                            MI::Sub(_, v) => find(v, name),
                            _ => None,
                        }
                    })
                }
                return Ok(find(extra, &v[5..]).map_or(Picked::Nothing, Picked::Teka));
            }
            _ => {}
        }
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DeleteMenu, DestroyMenu, GetCursorPos, GetForegroundWindow, GetMenuItemCount, GetMenuStringW,
        TrackPopupMenuEx, MF_BYPOSITION,
    };

    unsafe {
        let mut raw_hwnd = GetActiveWindow() as *mut c_void;
        if raw_hwnd.is_null() {
            raw_hwnd = GetForegroundWindow() as *mut c_void;
        }
        let hwnd = HWND(raw_hwnd);
        let menu = CreatePopupMenu();
        // the Windows menu (if the shell gives it)
        let mut cm: Option<IContextMenu> = None;
        if !files.is_empty() || background.is_some() {
            if files.iter().any(|f| f.parent() != files[0].parent()) {
                use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, MF_GRAYED};
                AppendMenuW(menu, MF_GRAYED, 0, wide(FAR_APART.t()).as_ptr());
            }
            if let Ok(c) = context_menu(hwnd, files, background) {
                let flags = CMF_EXPLORE | CMF_CANRENAME | if extended { CMF_EXTENDEDVERBS } else { 0 };
                if c.QueryContextMenu(HMENU(menu as _), 0, FIRST_ID, LAST_ID, flags).is_ok() {
                    cm = Some(c);
                }
            }
        }
        // Teka's items
        let mut acts: Vec<Action> = Vec::new();
        let mut extra = extra;
        // Teka's “Open with…” goes in place of the Windows submenu of the same name (its extension fills the items
        // on the fly and is sometimes empty or missing), otherwise — right after “Open”
        let is_ow = |m: &MI| matches!(m, MI::Sub(_, v) if v.iter().any(|x| matches!(x, MI::Item { action: Action::ChooseDefault(_), .. })));
        if let (true, Some(i)) = (cm.is_some(), extra.iter().position(is_ow)) {
            let group = vec![extra.remove(i)];
            if i == 0 && matches!(extra.first(), Some(MI::Sep)) {
                extra.remove(0);
            }
            let n = GetMenuItemCount(menu).max(0);
            let mut at = n.min(1);
            for k in 0..n {
                let mut t = [0u16; 128];
                let len = GetMenuStringW(menu, k as u32, t.as_mut_ptr(), t.len() as i32, MF_BYPOSITION) as usize;
                let label = String::from_utf16_lossy(&t[..len.min(t.len())]).replace('&', "").trim_end_matches(['.', '…']).trim().to_lowercase();
                if OPEN_WITH_NAMES.contains(&label.as_str()) {
                    DeleteMenu(menu, k as u32, MF_BYPOSITION);
                    at = k;
                    break;
                }
            }
            insert(menu as _, at as u32, group, &mut acts);
        }
        let new = new_in.and_then(|d| add_new_menu(menu as _, d));
        if !extra.is_empty() {
            if GetMenuItemCount(menu) > 0 {
                AppendMenuW(menu, 0x800, 0, null());
            }
            append(menu as _, extra, &mut acts);
        }
        if GetMenuItemCount(menu) <= 0 {
            DestroyMenu(menu);
            return Ok(Picked::Nothing);
        }
        let target = Box::new(MsgTarget {
            cm2: cm.as_ref().and_then(|c| c.cast().ok()),
            cm3: cm.as_ref().and_then(|c| c.cast().ok()),
            new: new.as_ref().and_then(|(c, sub)| Some((c.cast().ok()?, *sub))),
        });
        let tptr = &*target as *const MsgTarget as usize;
        let subclassed = (cm.is_some() || new.is_some()) && SetWindowSubclass(raw_hwnd as _, Some(subclass_proc), 0x7E4A, tptr) != 0;
        let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        #[cfg(debug_assertions)]
        test_place(&mut raw_hwnd, &mut pt);
        // TPM_RETURNCMD (0x100) | TPM_RIGHTBUTTON (0x2)
        let skin = crate::win::MenuSkin::new();
        #[allow(unused_mut)]
        let mut flags = 0x100 | 0x2;
        // TPM_NOANIMATION: Windows leaves the fading out now and then, and only then a late picture is seen
        #[cfg(debug_assertions)]
        if std::env::var("TEKA_TEST_MENU").is_ok_and(|v| v.starts_with("slow")) {
            flags |= 0x4000;
        }
        let cmd = TrackPopupMenuEx(menu, flags, pt.x, pt.y, raw_hwnd as _, null()) as u32;
        drop(skin);
        if subclassed {
            RemoveWindowSubclass(raw_hwnd as _, Some(subclass_proc), 0x7E4A);
        }
        let mut result = Ok(Picked::Nothing);
        if cmd >= TEKA_ID {
            let i = (cmd - TEKA_ID) as usize;
            if i < acts.len() {
                result = Ok(Picked::Teka(acts.swap_remove(i)));
            }
        } else if let (true, Some(cm)) = (cmd >= FIRST_ID, if cmd >= NEW_ID { new.as_ref().map(|n| &n.0) } else { cm.as_ref() }) {
            let id = (cmd - if cmd >= NEW_ID { NEW_ID } else { FIRST_ID }) as usize;
            // the folder a new file may appear in
            let made_in = if cmd >= NEW_ID { new_in } else { background };
            let pasted = |v: &str| ["paste", "pastelink", "undo", "redo"].contains(&v);
            let mut buf = [0u16; 128];
            let verb = if cm.GetCommandString(id, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as *mut u8), buf.len() as u32).is_ok() {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&buf[..n]).to_lowercase()
            } else {
                String::new()
            };
            // several files and the network — the standard Windows window; drives — our own (0.46.4)
            let own_props = match (files, background) {
                ([f], _) => Some(f.as_path()),
                ([], bg) => bg,
                _ => None,
            }
            .filter(|p| !crate::win::is_net_path(p))
            .map(Path::to_path_buf);
            result = match verb.as_str() {
                "delete" if intercept => Ok(Picked::Delete),
                "rename" if intercept => Ok(Picked::Rename),
                "properties" if own_props.is_some() => Ok(Picked::Properties(own_props.unwrap())),
                _ => {
                    let dir_w = background.or_else(|| files.first().and_then(|f| f.parent())).map(wide);
                    let info = CMINVOKECOMMANDINFOEX {
                        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                        // CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE | (CMIC_MASK_SHIFT_DOWN)
                        fMask: 0x4000 | 0x2000_0000 | if extended { 0x1000_0000 } else { 0 },
                        hwnd,
                        lpVerb: PCSTR(id as *const u8),
                        nShow: 1,
                        lpVerbW: PCWSTR(id as *const u16),
                        lpDirectoryW: dir_w.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
                        ptInvoke: POINT { x: pt.x, y: pt.y },
                        ..Default::default()
                    };
                    // (what was pasted is not made by the menu: the undo would throw away the only copy of a file that was cut)
                    let made_in = made_in.filter(|_| !pasted(&verb));
                    let before = made_in.and_then(names_in);
                    match cm.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO) {
                        // 0x800704C7 — cancelled by the user
                        Err(e) if e.code().0 != 0x8007_04C7_u32 as i32 => Err(crate::tr!("Команду меню не виконано (0x{:08X})", format!("{:08X}", e.code().0 as u32))),
                        _ => {
                            let mut fresh: Vec<_> = match (&before, made_in.and_then(names_in)) {
                                (Some(b), Some(now)) => now.into_iter().filter(|n| !b.contains(n)).collect(),
                                _ => Vec::new(),
                            };
                            match (fresh.pop(), fresh.is_empty(), made_in) {
                                (Some(n), true, Some(d)) => Ok(Picked::Created(d.join(n))),
                                _ => Ok(Picked::Invoked),
                            }
                        }
                    }
                }
            };
        }
        drop(target);
        DestroyMenu(menu);
        result
    }
}

/// Classes registered under `HKCR\<Directory|Folder|Drive>\shellex\DragDropHandlers` — the items archivers
/// (7-Zip, WinRAR) add to the right-button drop menu of Explorer.
fn drop_handlers(dest: &Path) -> Vec<windows::core::GUID> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ, RRF_RT_REG_SZ};
    let mut out: Vec<windows::core::GUID> = Vec::new();
    for class in [if dest.parent().is_none() { "Drive" } else { "Directory" }, "Folder"] {
        let base = format!(r"{class}\shellex\DragDropHandlers");
        unsafe {
            let mut h: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_CLASSES_ROOT, wide(&base).as_ptr(), 0, KEY_READ, &mut h) != 0 {
                continue;
            }
            for i in 0.. {
                let mut buf = [0u16; 256];
                let mut n = buf.len() as u32;
                if RegEnumKeyExW(h, i, buf.as_mut_ptr(), &mut n, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                    break;
                }
                let name = String::from_utf16_lossy(&buf[..n as usize]);
                // the class is the default value, or the key name itself
                let mut val = [0u16; 128];
                let mut size = std::mem::size_of_val(&val) as u32;
                RegGetValueW(h, wide(&name).as_ptr(), null(), RRF_RT_REG_SZ, null_mut(), val.as_mut_ptr().cast(), &mut size);
                let val = String::from_utf16_lossy(&val[..val.iter().position(|&c| c == 0).unwrap_or(0)]);
                if let Some(id) = parse_clsid(&val).or_else(|| parse_clsid(&name)).filter(|id| !out.contains(id)) {
                    out.push(id);
                }
            }
            RegCloseKey(h);
        }
    }
    out
}

fn parse_clsid(s: &str) -> Option<windows::core::GUID> {
    let s = s.trim();
    if !s.starts_with('{') {
        return None;
    }
    let w = wide(s);
    unsafe { windows::Win32::System::Com::CLSIDFromString(PCWSTR(w.as_ptr())).ok() }
}

/// One handler's menu for these files dropped into `dest`.
unsafe fn drop_handler(id: &windows::core::GUID, data: &windows::Win32::System::Com::IDataObject, dest: &Pidl) -> Option<IContextMenu> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Registry::HKEY;
    use windows::Win32::UI::Shell::IShellExtInit;
    let init: IShellExtInit = CoCreateInstance(id, None, CLSCTX_INPROC_SERVER).ok()?;
    init.Initialize(Some(dest.0 as *const ITEMIDLIST), data, Some(HKEY::default())).ok()?;
    init.cast().ok()
}

/// Command ids given to one drop handler.
const DROP_BLOCK: u32 = 0x400;

/// Add the handlers' items to `menu`; the ids of handler `k` start at `FIRST_ID + k * DROP_BLOCK`.
unsafe fn add_drop_handlers(menu: *mut c_void, files: &[PathBuf], dest: &Path) -> Vec<IContextMenu> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetMenuItemCount;
    let mut out: Vec<IContextMenu> = Vec::new();
    let (Some(pidl), Some(data)) = (Pidl::new(dest), crate::dragout::data_object(files)) else { return out };
    for id in drop_handlers(dest).iter().take(16) {
        let Some(cm) = drop_handler(id, &data, &pidl) else { continue };
        let first = FIRST_ID + out.len() as u32 * DROP_BLOCK;
        let at = GetMenuItemCount(menu as _).max(0) as u32;
        if cm.QueryContextMenu(HMENU(menu as _), at, first, first + DROP_BLOCK - 1, CMF_NORMAL).is_ok() {
            out.push(cm);
        }
    }
    out
}

/// Menu for files dropped with the right button: Teka's items (they go through the queue, with undo),
/// then what archivers offer for this folder, then Cancel. `dest` is `None` when the shell cannot take part
/// (files inside archives, servers).
pub fn drop_menu(files: &[PathBuf], dest: Option<&Path>, items: Vec<MI>) -> Result<Picked, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetMenuItemCount, TrackPopupMenuEx};
    const MF_SEPARATOR: u32 = 0x800;
    unsafe {
        let mut wnd = GetActiveWindow() as *mut c_void;
        if wnd.is_null() {
            // dropped from another program: without the foreground the menu would not close on a click elsewhere
            wnd = crate::system::window_under_cursor();
            crate::system::raise_window(wnd);
        }
        let menu = CreatePopupMenu();
        let mut acts: Vec<Action> = Vec::new();
        append(menu as _, items, &mut acts);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let before = GetMenuItemCount(menu);
        let handlers = dest.map(|d| add_drop_handlers(menu as _, files, d)).unwrap_or_default();
        if GetMenuItemCount(menu) > before {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        // id 0x7FFF belongs to no handler and to no Teka item: choosing it does nothing
        AppendMenuW(menu, 0, LAST_ID as usize, wide(crate::i18n::t("Скасувати")).as_ptr());
        let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // TPM_RETURNCMD (0x100) | TPM_RIGHTBUTTON (0x2)
        let skin = crate::win::MenuSkin::new();
        let cmd = TrackPopupMenuEx(menu, 0x100 | 0x2, pt.x, pt.y, wnd as _, null()) as u32;
        drop(skin);
        let mut result = Ok(Picked::Nothing);
        if cmd >= TEKA_ID {
            let i = (cmd - TEKA_ID) as usize;
            if i < acts.len() {
                result = Ok(Picked::Teka(acts.swap_remove(i)));
            }
        } else if let Some(cm) = cmd.checked_sub(FIRST_ID).and_then(|c| handlers.get((c / DROP_BLOCK) as usize)) {
            let id = ((cmd - FIRST_ID) % DROP_BLOCK) as usize;
            let dir = dest.map(wide);
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                // CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE
                fMask: 0x4000 | 0x2000_0000,
                hwnd: HWND(wnd),
                lpVerb: PCSTR(id as *const u8),
                nShow: 1,
                lpVerbW: PCWSTR(id as *const u16),
                lpDirectoryW: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
                ptInvoke: POINT { x: pt.x, y: pt.y },
                ..Default::default()
            };
            result = match cm.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO) {
                // 0x800704C7 — cancelled by the user
                Err(e) if e.code().0 != 0x8007_04C7_u32 as i32 => Err(crate::tr!("Команду меню не виконано (0x{:08X})", format!("{:08X}", e.code().0 as u32))),
                _ => Ok(Picked::Invoked),
            };
        }
        DestroyMenu(menu);
        result
    }
}

/// Warm up the Windows menu in the background. The first showing of the shell menu after start-up takes about a
/// second: Windows loads the menu extensions of all programs (archivers, antivirus, clouds). Here they are loaded
/// ahead of time in a background thread, so the first right click does not wait.
pub fn warm_up(ctx: eframe::egui::Context) {
    // the queue of file types accepts at once: folders opened during start-up wait in it
    let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
    *TYPES.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        crate::win::com_init();
        let file = std::env::current_exe().ok();
        let dir = std::env::var_os("SystemRoot").map(PathBuf::from).or_else(|| file.as_ref().and_then(|f| f.parent().map(Path::to_path_buf)));
        // a file, a folder, the background of a folder, a drive — each has its own set of extensions
        let mut targets: Vec<(Vec<PathBuf>, Option<PathBuf>)> = Vec::new();
        targets.extend(file.map(|f| (vec![f], None)));
        if let Some(d) = dir {
            targets.push((vec![d.clone()], None));
            targets.push((Vec::new(), Some(d.clone())));
            targets.extend(d.ancestors().last().map(|root| (vec![root.to_path_buf()], None)));
        }
        for (files, bg) in targets {
            unsafe { query_once(&files, bg.as_deref()) };
        }
        WARM.store(1, std::sync::atomic::Ordering::Relaxed);
        ctx.request_repaint();
        // then — file types from the opened folders (`warm_types`)
        for p in rx {
            unsafe { query_once(&[p], None) };
        }
    });
}

static TYPES: std::sync::Mutex<Option<std::sync::mpsc::Sender<PathBuf>>> = std::sync::Mutex::new(None);
static SEEN: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

/// Windows menu extensions are loaded separately for every file type (≈ 0.3 s on the first right click on a folder,
/// .png and so on), but once per process. So after a folder is opened, one file of every new type is given to the
/// background warm-up thread. `items` — (path, is it a folder).
pub fn warm_types<'a>(items: impl Iterator<Item = (&'a Path, bool)>) {
    let tx = TYPES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(tx) = tx.as_ref() else { return };
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(Default::default);
    let mut left = 24; // no more at a time
    for (p, dir) in items {
        if left == 0 {
            break;
        }
        // only local drives: network paths may take long to answer
        let s = p.as_os_str().to_string_lossy();
        if s.as_bytes().get(1) != Some(&b':') {
            return;
        }
        let key = if dir { "<dir>".to_string() } else { p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
        if seen.insert(key) {
            left -= 1;
            let _ = tx.send(p.to_path_buf());
        }
    }
}

/// 0 — not yet, 1 — the extensions are loaded in the background, 2, 3 — parts of the window thread are ready,
/// `WARM_DONE` — all of it.
const WARM_DONE: u8 = 4;
static WARM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The second step of the warm-up — in the window thread (it has its own shell objects, another ≈ 0.3 s on the first
/// showing). The window stands still meanwhile, so the work goes in three parts (≈ 190, 100 and 20 ms), each only
/// after `QUIET` without any input.
pub fn warm_ui(ctx: &eframe::egui::Context) {
    use std::sync::atomic::Ordering::Relaxed;
    const QUIET: std::time::Duration = std::time::Duration::from_millis(1000);
    thread_local!(static LAST_INPUT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
    let part = WARM.load(Relaxed);
    if part == WARM_DONE {
        return;
    }
    let busy = ctx.input(|i| !i.events.is_empty() || i.pointer.any_down() || i.pointer.velocity() != eframe::egui::Vec2::ZERO);
    let quiet = LAST_INPUT.with(|l| {
        if busy || l.get().is_none() {
            l.set(Some(std::time::Instant::now()));
        }
        l.get().map(|t| t.elapsed()).unwrap_or_default()
    });
    if part == 0 {
        return;
    }
    if quiet < QUIET {
        ctx.request_repaint_after(QUIET - quiet);
        return;
    }
    WARM.store(part + 1, Relaxed);
    if let Ok(f) = std::env::current_exe() {
        let dir = f.parent().map(Path::to_path_buf);
        unsafe {
            match (part, dir) {
                (1, _) => query_once(&[f], None),
                (2, Some(d)) => query_once(&[d], None),
                (_, Some(d)) => query_once(&[], Some(&d)),
                _ => 0,
            };
        }
    }
    if part + 1 < WARM_DONE {
        // a gap before the next part: input that came during this one is handled first and starts the quiet time anew
        const GAP: std::time::Duration = std::time::Duration::from_millis(300);
        LAST_INPUT.set(std::time::Instant::now().checked_sub(QUIET - GAP));
        ctx.request_repaint_after(GAP);
    }
}

/// Build the shell menu in a temporary menu and destroy it at once.
unsafe fn query_once(files: &[PathBuf], background: Option<&Path>) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount};
    let menu = CreatePopupMenu();
    if let Ok(c) = context_menu(HWND(null_mut()), files, background) {
        let _ = c.QueryContextMenu(HMENU(menu as _), 0, FIRST_ID, LAST_ID, CMF_EXPLORE | CMF_CANRENAME);
    }
    let n = GetMenuItemCount(menu);
    DestroyMenu(menu);
    n
}

#[cfg(test)]
mod timing {
    use super::*;

    /// “New ▸” for a folder comes as one submenu, and quickly.
    #[test]
    fn new_menu_is_there() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount};
        crate::win::com_init();
        unsafe {
            let menu = CreatePopupMenu();
            let t = std::time::Instant::now();
            let new = add_new_menu(menu as _, &std::env::temp_dir());
            println!("{:?}", t.elapsed());
            assert_eq!(GetMenuItemCount(menu), 1);
            assert!(new.is_some());
            DestroyMenu(menu);
        }
    }

    /// The Windows menu of an empty place of a folder: `TEKA_BG="C:\\a;D:\\b" cargo test bg_menu -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bg_menu() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
        crate::win::com_init();
        for d in std::env::var("TEKA_BG").unwrap_or_default().split(';') {
            unsafe {
                let menu = CreatePopupMenu();
                match context_menu(HWND(null_mut()), &[], Some(Path::new(d))) {
                    Ok(c) => {
                        let r = c.QueryContextMenu(HMENU(menu as _), 0, FIRST_ID, LAST_ID, CMF_EXPLORE | CMF_CANRENAME);
                        println!("{d}: {r:?}");
                        for i in 0..GetMenuItemCount(menu) {
                            let mut t = [0u16; 128];
                            let n = GetMenuStringW(menu, i as u32, t.as_mut_ptr(), 128, MF_BYPOSITION) as usize;
                            println!("   {} sub {}", String::from_utf16_lossy(&t[..n]), !GetSubMenu(menu, i).is_null());
                        }
                    }
                    Err(e) => println!("{d}: {e:?}"),
                }
                DestroyMenu(menu);
            }
        }
    }

    /// Archivers' drop handlers load and fill a menu without errors; which ones exist depends on the PC.
    #[test]
    fn drop_handlers_fill_menu() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, MF_BYPOSITION};
        crate::win::com_init();
        // a ZIP: archivers and Windows' own “Compressed folders” offer to extract it
        let dest = std::env::temp_dir();
        let f = dest.join(format!("teka-drop-{}.zip", std::process::id()));
        {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
            z.start_file("a.txt", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"a").unwrap();
            z.finish().unwrap();
        }
        assert!(parse_clsid("{23170F69-40C1-278A-1000-000100020000}").is_some());
        assert!(parse_clsid("7-Zip").is_none());
        unsafe {
            let menu = CreatePopupMenu();
            let cms = add_drop_handlers(menu as _, &[f.clone()], &dest);
            println!("classes {}, menus {}", drop_handlers(&dest).len(), cms.len());
            for i in 0..GetMenuItemCount(menu) {
                let mut t = [0u16; 128];
                let n = GetMenuStringW(menu, i as u32, t.as_mut_ptr(), 128, MF_BYPOSITION) as usize;
                println!("  {}", String::from_utf16_lossy(&t[..n]));
            }
            DestroyMenu(menu);
        }
        let _ = std::fs::remove_file(&f);
    }

    /// “Properties” in the Windows menu has the name “properties” — Teka's window is opened by it.
    #[test]
    fn properties_verb() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID};
        crate::win::com_init();
        let f = std::env::current_exe().unwrap();
        unsafe {
            let menu = CreatePopupMenu();
            let cm = context_menu(HWND(null_mut()), &[f], None).unwrap();
            cm.QueryContextMenu(HMENU(menu as _), 0, FIRST_ID, LAST_ID, CMF_EXPLORE).unwrap();
            let found = (0..GetMenuItemCount(menu)).map(|i| GetMenuItemID(menu, i)).filter(|id| (FIRST_ID..=LAST_ID).contains(id)).any(|id| {
                let mut buf = [0u16; 128];
                let ok = cm.GetCommandString((id - FIRST_ID) as usize, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as *mut u8), buf.len() as u32).is_ok();
                let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                ok && String::from_utf16_lossy(&buf[..n]).eq_ignore_ascii_case("properties")
            });
            DestroyMenu(menu);
            assert!(found);
        }
    }

    /// How long the shell builds its menu: the first time in another thread (like `warm_up`), then — here (`cargo
    /// test menu_timing -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn menu_timing() {
        let f = std::env::current_exe().unwrap();
        let f2 = f.clone();
        let t = std::time::Instant::now();
        std::thread::spawn(move || {
            crate::win::com_init();
            unsafe { query_once(&[f2], None) };
            // TEKA_MENU_WARM=1 — the same files first in a background thread
            if std::env::var("TEKA_MENU_WARM").is_ok() {
                for p in std::env::var("TEKA_MENU_FILES").unwrap_or_default().split(';').filter(|s| !s.is_empty()) {
                    let t = std::time::Instant::now();
                    unsafe { query_once(&[PathBuf::from(p)], None) };
                    println!("thread {p}: {:?}", t.elapsed());
                }
            }
        })
        .join()
        .unwrap();
        println!("warm-up thread: {:?}", t.elapsed());
        crate::win::com_init();
        for round in 0..3 {
            let t = std::time::Instant::now();
            let n = unsafe { query_once(&[f.clone()], None) };
            println!("round {round}: {:?}, items {n}", t.elapsed());
        }
        // own files: TEKA_MENU_FILES=path;path — each one twice (the first time the extensions of the type are
        // loaded)
        for p in std::env::var("TEKA_MENU_FILES").unwrap_or_default().split(';').filter(|s| !s.is_empty()) {
            for round in 0..2 {
                let t = std::time::Instant::now();
                let n = unsafe { query_once(&[PathBuf::from(p)], None) };
                println!("{p} #{round}: {:?}, items {n}", t.elapsed());
            }
        }
    }
}

/// “Choose another app” through the file's menu — the same way Explorer does it: only this way Windows 11 shows the
/// choosing window with the “Always” button (SHOpenWithDialog and OpenAs_RunDLL give only “Just once”). Call it in a
/// background thread with COM; false — the shell menu is not available.
pub fn run_openas(file: &Path, owner: isize) -> bool {
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu};
        let hwnd = HWND(owner as _);
        let Ok(cm) = context_menu(hwnd, &[file.to_path_buf()], None) else { return false };
        let menu = CreatePopupMenu();
        let _ = cm.QueryContextMenu(HMENU(menu as _), 0, FIRST_ID, LAST_ID, CMF_NORMAL);
        let w = wide("openas");
        let dir_w = file.parent().map(wide);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: 0x4000, // CMIC_MASK_UNICODE
            hwnd,
            lpVerb: PCSTR(b"openas\0".as_ptr()),
            lpVerbW: PCWSTR(w.as_ptr()),
            lpDirectoryW: dir_w.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            nShow: 1,
            ..Default::default()
        };
        let ok = cm.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO).is_ok();
        DestroyMenu(menu);
        ok
    }
}
