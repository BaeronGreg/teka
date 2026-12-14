//! Файлові операції оболонки (Кошик, копіювання) і буфер обміну (CF_HDROP, зображення).

use super::*;

// ---------------------------------------------------------------- файлові операції

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileOp {
    Copy,
    Move,
    Recycle,
    Delete,
}

pub(super) fn multi(paths: &[PathBuf]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().encode_wide());
        v.push(0);
    }
    v.push(0);
    v
}

/// Тихо перемістити файли в Кошик: без питань, прогресу й вікон помилок (для фонових прибирань).
pub fn recycle_quiet(from: &[PathBuf]) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_DELETE;
        s.pFrom = f.as_ptr();
        s.fFlags = (FOF_ALLOWUNDO | 0x0010 | 0x0004 | 0x0400) as _; // + FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 { Ok(()) } else { Err(format!("0x{r:X}")) }
    }
}

/// Блокуючий виклик SHFileOperationW (показує стандартний прогрес і питання Windows).
/// Викликати з окремого потоку.
pub fn file_op(op: FileOp, from: &[PathBuf], to: Option<&Path>) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let t = to.map(|p| multi(&[p.to_path_buf()]));
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = match op {
            FileOp::Copy => FO_COPY,
            FileOp::Move => FO_MOVE,
            _ => FO_DELETE,
        };
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ref().map_or(null(), |v| v.as_ptr());
        let same_dir = to.is_some_and(|d| from.iter().all(|p| p.parent() == Some(d)));
        s.fFlags = match op {
            FileOp::Copy => FOF_ALLOWUNDO | if same_dir { FOF_RENAMEONCOLLISION } else { 0 },
            FileOp::Move => FOF_ALLOWUNDO,
            FileOp::Recycle => FOF_ALLOWUNDO | FOF_WANTNUKEWARNING,
            FileOp::Delete => 0,
        } as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(format!("Операцію не виконано (код 0x{r:X})"))
        }
    }
}

/// Копіювання кожного джерела у свій шлях призначення (FOF_MULTIDESTFILES), без питань про заміну
/// (для синхронізації — користувач уже вибрав дії). Проміжні теки Windows створює сама.
pub fn copy_pairs(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    if pairs.is_empty() {
        return Ok(());
    }
    const FOF_MULTIDESTFILES: u16 = 0x0001;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_NOCONFIRMMKDIR: u16 = 0x0200;
    let from: Vec<PathBuf> = pairs.iter().map(|p| p.0.clone()).collect();
    let to: Vec<PathBuf> = pairs.iter().map(|p| p.1.clone()).collect();
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(&from);
        let t = multi(&to);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_COPY;
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ptr();
        s.fFlags = (FOF_MULTIDESTFILES | FOF_NOCONFIRMATION | FOF_NOCONFIRMMKDIR | FOF_ALLOWUNDO) as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(format!("Копіювання не виконано (код 0x{r:X})"))
        }
    }
}

// ---------------------------------------------------------------- буфер обміну (CF_HDROP)

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let list = multi(paths);
        let hdr = size_of::<DROPFILES>();
        let bytes = hdr + list.len() * 2;
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = hdr as u32;
            (*df).fWide = 1;
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(hdr), list.len() * 2);
            GlobalUnlock(h);
            SetClipboardData(CF_HDROP, h as _);
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GlobalAlloc(GMEM_MOVEABLE, 4);
        if !h2.is_null() {
            *(GlobalLock(h2) as *mut u32) = if cut { 2 } else { 5 };
            GlobalUnlock(h2);
            SetClipboardData(fmt, h2 as _);
        }
        CloseClipboard();
        true
    }
}

/// Зображення в буфер обміну (CF_DIB, 32 біти, рядки знизу вгору).
pub fn clipboard_set_image(w: u32, h: u32, rgba: &[u8]) -> bool {
    const CF_DIB: u32 = 8;
    let mut data: Vec<u8> = Vec::with_capacity(40 + rgba.len());
    data.extend(40u32.to_le_bytes());
    data.extend((w as i32).to_le_bytes());
    data.extend((h as i32).to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(32u16.to_le_bytes());
    data.extend(0u32.to_le_bytes()); // BI_RGB
    data.extend(((w * h * 4) as u32).to_le_bytes());
    data.extend([0u8; 16]);
    for y in (0..h as usize).rev() {
        for px in rgba[y * w as usize * 4..(y + 1) * w as usize * 4].chunks_exact(4) {
            data.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let hm = GlobalAlloc(GMEM_MOVEABLE, data.len());
        let ok = !hm.is_null();
        if ok {
            let p = GlobalLock(hm) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(hm);
            SetClipboardData(CF_DIB, hm as _);
        }
        CloseClipboard();
        ok
    }
}

/// Файли з буфера обміну та чи це «вирізати».
pub fn clipboard_get_files() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_HDROP);
        if h.is_null() {
            CloseClipboard();
            return None;
        }
        let n = DragQueryFileW(h as _, 0xFFFF_FFFF, null_mut(), 0);
        let mut files = Vec::new();
        for i in 0..n {
            let len = DragQueryFileW(h as _, i, null_mut(), 0);
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(h as _, i, buf.as_mut_ptr(), len + 1);
            files.push(PathBuf::from(from_wide(&buf)));
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GetClipboardData(fmt);
        let mut cut = false;
        if !h2.is_null() {
            let p = GlobalLock(h2 as _) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0 && *p & 1 == 0;
                GlobalUnlock(h2 as _);
            }
        }
        CloseClipboard();
        Some((files, cut))
    }
}

pub fn clipboard_clear() {
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}
