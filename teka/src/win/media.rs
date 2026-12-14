//! COM, мініатюри, текст у кодових сторінках.

use super::*;

// ---------------------------------------------------------------- мініатюри, текст

/// COM у режимі STA для поточного потоку.
pub fn com_init() {
    unsafe {
        CoInitializeEx(null(), 2);
    }
}

/// Мініатюра або велика іконка файлу через IShellItemImageFactory (потік має бути з COM).
/// Повертає (ширина, висота, RGBA, премультипліковано?).
pub fn thumbnail(path: &Path, size: i32) -> Option<(usize, usize, Vec<u8>, bool)> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT};
    unsafe {
        let w = wide(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT).ok()?;
        let r = hbitmap_rgba(hbm.0);
        DeleteObject(hbm.0 as _);
        r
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

/// Байти в рядок у кодовій сторінці ANSI системи (для старих текстових файлів, напр. cp1251).
pub fn decode_ansi(bytes: &[u8]) -> String {
    decode_cp(bytes, 0)
}

/// Байти в кодовій сторінці `cp` (0 — ANSI, 1 — OEM, або номер, напр. 866) → текст.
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
