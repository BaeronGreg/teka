//! Відомості оболонки (назва, тип, значки, стокові значки), значки хмарних тек, «кракозябри» в назвах.

use super::*;

// ---------------------------------------------------------------- shell info

pub(super) fn file_info(path: &str, attrs: u32, use_attrs: bool, flags: u32) -> Option<SHFILEINFOW> {
    // назва оболонки (`::{…}\…` — пристрої «Мережі»): рядком SHGetFileInfo її не знаходить, лише через PIDL
    if path.starts_with("::{") {
        return unsafe {
            let w = wide(path);
            let mut pidl = std::ptr::null_mut();
            if windows_sys::Win32::UI::Shell::SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) < 0 || pidl.is_null() {
                return None;
            }
            let mut fi: SHFILEINFOW = zeroed();
            let r = SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, flags | windows_sys::Win32::UI::Shell::SHGFI_PIDL);
            windows_sys::Win32::System::Com::CoTaskMemFree(pidl as _);
            (r != 0).then_some(fi)
        };
    }
    unsafe {
        let w = wide(path);
        let mut fi: SHFILEINFOW = zeroed();
        let f = flags | if use_attrs { SHGFI_USEFILEATTRIBUTES } else { 0 };
        let r = SHGetFileInfoW(w.as_ptr(), attrs, &mut fi, size_of::<SHFILEINFOW>() as u32, f);
        if r == 0 {
            None
        } else {
            Some(fi)
        }
    }
}

/// Локалізована назва (напр. «Локальний диск (C:)», «Робочий стіл»).
pub fn display_name(path: &Path) -> Option<String> {
    let fi = file_info(&path.to_string_lossy(), 0, false, SHGFI_DISPLAYNAME)?;
    let s = from_wide(&fi.szDisplayName);
    (!s.is_empty()).then_some(s)
}

/// Тип елемента оболонки за повним шляхом чи назвою `::{…}` (пристрій «Мережі»).
pub fn type_name_of(path: &str) -> Option<String> {
    file_info(path, 0, false, SHGFI_TYPENAME).map(|fi| from_wide(&fi.szTypeName)).filter(|s| !s.is_empty())
}

/// Назва типу файлу за розширенням («Текстовий документ»), як в Провіднику.
pub fn type_name(ext: &str, is_dir: bool) -> String {
    let (q, attrs) = if is_dir {
        ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY)
    } else if ext.is_empty() {
        ("file".to_string(), FILE_ATTRIBUTE_NORMAL)
    } else {
        (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL)
    };
    let s = file_info(&q, attrs, true, SHGFI_TYPENAME).map(|fi| from_wide(&fi.szTypeName)).unwrap_or_default();
    if !s.is_empty() {
        s
    } else if is_dir {
        crate::i18n::t("Тека з файлами").into()
    } else if ext.is_empty() {
        crate::i18n::t("Файл").into()
    } else {
        crate::tr!("Файл {}", ext.to_uppercase())
    }
}

/// Системна іконка як RGBA (ширина, висота, пікселі): мала (16) або велика (32).
pub fn icon_rgba(query: &str, attrs: u32, use_attrs: bool, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    let fi = file_info(query, attrs, use_attrs, SHGFI_ICON | if large { 0 } else { SHGFI_SMALLICON })?;
    if fi.hIcon.is_null() {
        return None;
    }
    let out = unsafe { hicon_to_rgba(fi.hIcon) };
    unsafe { DestroyIcon(fi.hIcon) };
    out
}

/// Стоковий значок Windows (SHGetStockIconInfo, SIID_*), маленький.
/// Стоковий значок: маленький (16) або великий (32).
pub fn stock_icon_sized(siid: i32, small: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::{SHGetStockIconInfo, SHSTOCKICONINFO};
    unsafe {
        let mut info: SHSTOCKICONINFO = zeroed();
        info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        // SHGSI_ICON | SHGSI_SMALLICON
        if SHGetStockIconInfo(siid, 0x100 | if small { 0x1 } else { 0 }, &mut info) < 0 || info.hIcon.is_null() {
            return None;
        }
        let r = hicon_to_rgba(info.hIcon as _);
        DestroyIcon(info.hIcon);
        r
    }
}

pub(super) unsafe fn hicon_to_rgba(h: *mut c_void) -> Option<(usize, usize, Vec<u8>)> {
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(h as _, &mut ii) == 0 {
        return None;
    }
    let cleanup = |ii: &ICONINFO| {
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor as _);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask as _);
        }
    };
    if ii.hbmColor.is_null() {
        cleanup(&ii);
        return None;
    }
    let mut bm: BITMAP = zeroed();
    GetObjectW(ii.hbmColor as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void);
    let (w, hh) = (bm.bmWidth, bm.bmHeight);
    if w <= 0 || hh <= 0 {
        cleanup(&ii);
        return None;
    }
    let dc = GetDC(null_mut());
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -hh;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let n = (w * hh) as usize;
    let mut px = vec![0u8; n * 4];
    GetDIBits(dc, ii.hbmColor as _, 0, hh as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
    if !has_alpha && !ii.hbmMask.is_null() {
        let mut mask = vec![0u8; n * 4];
        let mut bi2: BITMAPINFO = zeroed();
        bi2.bmiHeader = bi.bmiHeader;
        GetDIBits(dc, ii.hbmMask as _, 0, hh as u32, mask.as_mut_ptr() as *mut c_void, &mut bi2, DIB_RGB_COLORS);
        for (p, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            p[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    ReleaseDC(null_mut(), dc);
    cleanup(&ii);
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
    }
    Some((w as usize, hh as usize, px))
}

// ---------------------------------------------------------------- значки хмарних тек і «кракозябри» (0.44.2)

/// GUID з рядка «{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}».
pub fn guid_from_str(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    let p = |a: usize, b: usize| u64::from_str_radix(&h[a..b], 16).ok();
    let mut d4 = [0u8; 8];
    for (i, b) in d4.iter_mut().enumerate() {
        *b = p(16 + i * 2, 18 + i * 2)? as u8;
    }
    Some(GUID { data1: p(0, 8)? as u32, data2: p(8, 12)? as u16, data3: p(12, 16)? as u16, data4: d4 })
}

/// Підрозділи ключа HKCU.
pub(super) fn reg_subkeys(key: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let mut out = Vec::new();
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return out;
        }
        let mut i = 0;
        loop {
            let mut buf = [0u16; 256];
            let mut n = buf.len() as u32;
            if RegEnumKeyExW(h, i, buf.as_mut_ptr(), &mut n, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
            i += 1;
        }
        RegCloseKey(h);
    }
    out
}

/// Значок хмарної теки (OneDrive тощо) так, як його бере Провідник для панелі навігації:
/// `Explorer\Desktop\NameSpace` → CLSID, тека якого — ця (`TargetFolderPath` або
/// `TargetKnownFolder`) → `DefaultIcon` («файл,номер»). Потрібно, бо desktop.ini у теці OneDrive
/// може вказувати на старий, уже видалений OneDrive.exe — тоді Windows дає звичайну теку.
pub fn cloud_icon_resource(path: &Path) -> Option<String> {
    let want = path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    for c in reg_subkeys(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace") {
        let base = format!(r"Software\Classes\CLSID\{c}");
        let bag = format!(r"{base}\Instance\InitPropertyBag");
        let target = crate::system::reg_get(&bag, Some("TargetFolderPath")).map(PathBuf::from).or_else(|| {
            crate::system::reg_get(&bag, Some("TargetKnownFolder")).and_then(|g| guid_from_str(&g)).and_then(|g| known_folder(&g))
        });
        let Some(t) = target else { continue };
        if t.to_string_lossy().trim_end_matches('\\').to_lowercase() == want {
            return crate::system::reg_get(&format!(r"{base}\DefaultIcon"), None).filter(|s| !s.is_empty());
        }
    }
    None
}

/// Значок з ресурсу «файл,номер» (як у `DefaultIcon`): RGBA, малий (16) або великий (32).
pub fn icon_from_resource(spec: &str, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    let spec = spec.trim().trim_matches('"');
    let (file, idx) = match spec.rsplit_once(',') {
        Some((f, i)) if i.trim().parse::<i32>().is_ok() => (f.trim().trim_matches('"'), i.trim().parse::<i32>().unwrap()),
        _ => (spec, 0),
    };
    let file = expand_env(file);
    unsafe {
        let mut big = null_mut();
        let mut small = null_mut();
        let n = ExtractIconExW(wide(&file).as_ptr(), idx, if large { &mut big } else { null_mut() }, if large { null_mut() } else { &mut small }, 1);
        let h = if large { big } else { small };
        if n == 0 || h.is_null() {
            return None;
        }
        let r = hicon_to_rgba(h as _);
        DestroyIcon(h);
        r
    }
}

/// «Кракозябри»: назва в UTF-8, яку якась програма записала як ANSI (1251) — «Р”РѕРєСѓРјРµРЅС‚Рё»
/// замість «Документи». Повертає виправлену назву, лише якщо байти 1251 складаються в правильний
/// UTF-8 з кирилицею (справжній кириличний текст у 1251 майже ніколи не є правильним UTF-8).
pub fn fix_mojibake(name: &str) -> Option<String> {
    use windows_sys::Win32::Globalization::WideCharToMultiByte;
    // швидка перевірка: кирилиця в UTF-8 починається байтами D0/D1, а вони в 1251 — «Р»/«С»
    if name.chars().filter(|&c| c == 'Р' || c == 'С').count() < 2 {
        return None;
    }
    let w: Vec<u16> = name.encode_utf16().collect();
    let mut buf = vec![0u8; w.len() * 2 + 4];
    let mut used_default = 0i32;
    // WC_NO_BEST_FIT_CHARS — без «схожих» замін: символ поза 1251 = не кракозябри
    let n = unsafe { WideCharToMultiByte(1251, 0x400, w.as_ptr(), w.len() as i32, buf.as_mut_ptr(), buf.len() as i32, null(), &mut used_default) };
    if n <= 0 || used_default != 0 {
        return None;
    }
    let s = String::from_utf8(buf[..n as usize].to_vec()).ok()?;
    (s != name && s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))).then_some(s)
}

#[cfg(test)]
mod mojibake_tests {
    #[test]
    fn mojibake() {
        assert_eq!(super::fix_mojibake("Р”РѕРєСѓРјРµРЅС‚Рё").as_deref(), Some("Документи"));
        assert_eq!(super::fix_mojibake("Документи"), None);
        assert_eq!(super::fix_mojibake("РЎРЄРЛ"), None);
        assert_eq!(super::fix_mojibake("Сортування Розмір"), None);
        assert_eq!(super::fix_mojibake("Dying Light"), None);
        let g = super::guid_from_str("{a52bba46-e9e1-435f-b3d9-28daa648c0f6}").unwrap();
        assert_eq!((g.data1, g.data2, g.data3, g.data4[0], g.data4[7]), (0xa52bba46, 0xe9e1, 0x435f, 0xb3, 0xf6));
    }

    /// Лише на ПК з OneDrive: значок хмарної теки з реєстру й «кракозябри» в її вмісті.
    #[test]
    #[ignore]
    fn cloud_icon_here() {
        let od = std::env::var_os("OneDrive").map(std::path::PathBuf::from).expect("OneDrive");
        let spec = super::cloud_icon_resource(&od);
        println!("icon spec: {spec:?}");
        let img = spec.as_deref().and_then(|s| super::icon_from_resource(s, false));
        println!("icon: {:?}", img.as_ref().map(|(w, h, _)| (*w, *h)));
        assert!(img.is_some());
        for e in std::fs::read_dir(&od).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(f) = super::fix_mojibake(&n) {
                println!("fixed: {n} -> {f}");
            }
        }
    }
}
