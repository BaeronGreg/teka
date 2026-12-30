//! COM, thumbnails, text in code pages.

use super::*;

// ---------------------------------------------------------------- thumbnails, text

/// COM in STA mode for the current thread.
pub fn com_init() {
    unsafe {
        CoInitializeEx(null(), 2);
    }
}

/// Width, height, RGBA, whether premultiplied.
pub type Pixels = (usize, usize, Vec<u8>, bool);

pub enum Thumb {
    Got(Pixels),
    /// Windows is still making it (files of a cloud take seconds).
    Later,
    None,
}

/// A thumbnail of a file through IShellItemImageFactory (the thread must have COM).
pub fn thumbnail(path: &Path, size: i32) -> Thumb {
    use windows::Win32::UI::Shell::SIIGBF_THUMBNAILONLY;
    const PENDING: i32 = 0x8004_B205_u32 as i32; // WTS_E_EXTRACTIONPENDING
    // a check without a cloud: so many answers are “not yet”
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() {
        use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
        static LEFT: std::sync::OnceLock<AtomicI32> = std::sync::OnceLock::new();
        let left = LEFT.get_or_init(|| AtomicI32::new(std::env::var("TEKA_TEST_THUMB").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
        if left.fetch_sub(1, Relaxed) > 0 {
            return Thumb::Later;
        }
    }
    match shell_picture(path, size, SIIGBF_THUMBNAILONLY) {
        Ok(Some(t)) => Thumb::Got(t),
        Err(e) if e.code().0 == PENDING => Thumb::Later,
        _ => Thumb::None,
    }
}

/// A thumbnail or, when there is none, a big icon.
pub fn thumbnail_or_icon(path: &Path, size: i32) -> Option<Pixels> {
    shell_picture(path, size, windows::Win32::UI::Shell::SIIGBF_RESIZETOFIT).ok()?
}

/// The icon of a file; no thumbnail is tried once more.
pub fn big_icon(path: &Path, size: i32) -> Option<Pixels> {
    shell_picture(path, size, windows::Win32::UI::Shell::SIIGBF_ICONONLY).ok()?
}

fn shell_picture(path: &Path, size: i32, how: windows::Win32::UI::Shell::SIIGBF) -> windows::core::Result<Option<Pixels>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};
    unsafe {
        let w = wide(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None)?;
        let hbm = f.GetImage(SIZE { cx: size, cy: size }, how)?;
        let r = hbitmap_rgba(hbm.0);
        DeleteObject(hbm.0 as _);
        Ok(r)
    }
}

pub(super) unsafe fn hbitmap_rgba(hbm: *mut c_void) -> Option<(usize, usize, Vec<u8>, bool)> {
    let mut bm: BITMAP = zeroed();
    if GetObjectW(hbm as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return None;
    }
    let dc = GetDC(null_mut());
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut px = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(dc, hbm as _, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    ReleaseDC(null_mut(), dc);
    if lines == 0 {
        return None;
    }
    let has_alpha = bm.bmBitsPixel == 32 && px.chunks_exact(4).any(|p| p[3] != 0);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        if !has_alpha {
            p[3] = 255;
        }
    }
    Some((w as usize, h as usize, px, has_alpha))
}

/// Bytes to a string in the system's ANSI code page (for old text files, e.g. cp1251).
pub fn decode_ansi(bytes: &[u8]) -> String {
    decode_cp(bytes, 0)
}

/// Bytes in the code page `cp` (0 — ANSI, 1 — OEM, or a number, e.g. 866) → text.
pub fn decode_cp(bytes: &[u8], cp: u32) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let n = MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0);
        if n <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut buf = vec![0u16; n as usize];
        MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, buf.as_mut_ptr(), n);
        String::from_utf16_lossy(&buf)
    }
}
