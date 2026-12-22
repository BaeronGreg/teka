//! The Windows “Save” and “Open” dialogs.

use super::*;

/// The standard “Save as” dialog. `filter` — pairs (description, mask).
pub fn save_file_dialog(title: &str, default_name: &str, dir: Option<&Path>, filter: &[(&str, &str)], ext: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OPENFILENAMEW};
    let mut f: Vec<u16> = Vec::new();
    for (d, m) in filter {
        f.extend(OsStr::new(d).encode_wide());
        f.push(0);
        f.extend(OsStr::new(m).encode_wide());
        f.push(0);
    }
    f.push(0);
    let mut buf = vec![0u16; 1024];
    for (i, c) in default_name.encode_utf16().take(1000).enumerate() {
        buf[i] = c;
    }
    let t = wide(title);
    let e = wide(ext);
    let d = dir.map(wide);
    unsafe {
        let mut o: OPENFILENAMEW = zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = f.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrTitle = t.as_ptr();
        o.lpstrDefExt = e.as_ptr();
        o.lpstrInitialDir = d.as_ref().map_or(null(), |x| x.as_ptr());
        // the owner is Teka's window: the dialog is modal and always above it (without an owner it hid behind the
        // window)
        o.hwndOwner = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        o.Flags = 0x2 | 0x800; // OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST
        if GetSaveFileNameW(&mut o) == 0 {
            return None;
        }
    }
    Some(PathBuf::from(from_wide(&buf)))
}

/// The Windows “Open” dialog for one existing file.
pub fn open_file_dialog(title: &str, dir: Option<&Path>, filter: &[(&str, &str)]) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(p) = crate::testapi::picked() {
        return Some(p);
    }
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OPENFILENAMEW};
    let mut f: Vec<u16> = Vec::new();
    for (d, m) in filter {
        f.extend(OsStr::new(d).encode_wide());
        f.push(0);
        f.extend(OsStr::new(m).encode_wide());
        f.push(0);
    }
    f.push(0);
    let mut buf = vec![0u16; 1024];
    let t = wide(title);
    let d = dir.map(wide);
    unsafe {
        let mut o: OPENFILENAMEW = zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = f.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrTitle = t.as_ptr();
        o.lpstrInitialDir = d.as_ref().map_or(null(), |x| x.as_ptr());
        // the owner is Teka's window: the dialog is modal and always above it (without an owner it hid behind the
        // window)
        o.hwndOwner = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        o.Flags = 0x1000 | 0x800 | 0x8; // OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
        if GetOpenFileNameW(&mut o) == 0 {
            return None;
        }
    }
    Some(PathBuf::from(from_wide(&buf)))
}
