//! Windows properties (IPropertyStore): reading, writing, names of the properties.

use super::*;

// ---------------------------------------------------------------- metadata (IPropertyStore)

/// A string allocated by COM (CoTaskMemAlloc) → a String, freeing the memory.
pub(super) unsafe fn take_pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = String::from_utf16_lossy(p.as_wide());
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

/// Property store of a file (GPS_READWRITE for writing, otherwise GPS_BESTEFFORT).
pub(super) unsafe fn prop_store(path: &Path, write: bool) -> windows::core::Result<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{SHGetPropertyStoreFromParsingName, GPS_BESTEFFORT, GPS_READWRITE};
    let w = wide(path);
    SHGetPropertyStoreFromParsingName(PCWSTR(w.as_ptr()), None, if write { GPS_READWRITE } else { GPS_BESTEFFORT })
}

/// Properties of a file as on Explorer's “Details” tab: (name, value). Read through IPropertyStore; the names are
/// localized (IPropertyDescription::GetDisplayName).
pub fn file_properties(path: &Path) -> Vec<(String, String)> {
    use windows::core::Interface;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescription, PSFormatForDisplayAlloc, PSGetPropertyDescription, PDFF_DEFAULT};
    let mut out: Vec<(String, String)> = Vec::new();
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        let n = ps.GetCount().unwrap_or(0);
        for i in 0..n.min(300) {
            let mut key = PROPERTYKEY::default();
            if ps.GetAt(i, &mut key).is_err() {
                continue;
            }
            let Ok(mut pv) = ps.GetValue(&key) else { continue };
            let value = PSFormatForDisplayAlloc(&key, &pv, PDFF_DEFAULT).map(|p| take_pwstr(p)).unwrap_or_default();
            let _ = PropVariantClear(&mut pv);
            if value.trim().is_empty() {
                continue;
            }
            let mut raw: *mut c_void = null_mut();
            let mut name = String::new();
            if PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw).is_ok() && !raw.is_null() {
                let pd = IPropertyDescription::from_raw(raw);
                if let Ok(p) = pd.GetDisplayName() {
                    name = take_pwstr(p);
                }
            }
            if !name.is_empty() && !out.iter().any(|(x, _)| *x == name) {
                out.push((name, value));
            }
        }
    }
    out
}

/// Metadata fields that can be changed (like “Properties → Details” in Explorer). (name, format GUID, pid, type: 0 —
/// a string, 1 — a list separated by “;”, 2 — a rating of 0–5 stars)
pub const META_FIELDS: &[(crate::i18n::TextKey, u128, u32, u8)] = &[
    (k!("Назва"), 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 2, 0),
    (k!("Тема"), 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 3, 0),
    (k!("Автори"), 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 4, 1),
    (k!("Теги"), 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 5, 1),
    (k!("Коментар"), 0xF29F85E0_4FF9_1068_AB91_08002B27B3D9, 6, 0),
    (k!("Оцінка"), 0x64440492_4C8B_11D1_8B70_080036B11A03, 9, 2),
];

pub(super) fn meta_key(g: u128, pid: u32) -> windows::Win32::Foundation::PROPERTYKEY {
    windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(g), pid }
}

/// Values of the fields `META_FIELDS` (an empty string — not set; the rating — “0”…“5”).
pub fn read_meta(path: &Path) -> Vec<String> {
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc, PropVariantToUInt32};
    let mut out = vec![String::new(); META_FIELDS.len()];
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        for (i, (_, g, pid, kind)) in META_FIELDS.iter().enumerate() {
            let Ok(mut pv) = ps.GetValue(&meta_key(*g, *pid)) else { continue };
            if pv.Anonymous.Anonymous.vt.0 == 0 {
                continue;
            }
            out[i] = if *kind == 2 {
                PropVariantToUInt32(&pv).map(|n| stars_of(n).to_string()).unwrap_or_default()
            } else {
                PropVariantToStringAlloc(&pv).map(|p| take_pwstr(p)).unwrap_or_default()
            };
            let _ = PropVariantClear(&mut pv);
        }
    }
    out
}

/// The Windows rating (1…99) → stars 0…5.
pub fn stars_of(n: u32) -> u32 {
    match n {
        0 => 0,
        1..=12 => 1,
        13..=37 => 2,
        38..=62 => 3,
        63..=87 => 4,
        _ => 5,
    }
}

/// Write fields (index in `META_FIELDS`, value). An empty value removes the property.
pub fn write_meta(path: &Path, vals: &[(usize, String)]) -> Result<(), String> {
    use std::mem::ManuallyDrop;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::StructuredStorage::{InitPropVariantFromStringAsVector, PropVariantClear, PROPVARIANT};
    use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4};
    unsafe {
        let ps = prop_store(path, true).map_err(|_| crate::i18n::t("Цей тип файлів не підтримує зміну властивостей (або файл відкрито в іншій програмі)").to_string())?;
        for (i, v) in vals {
            let Some((name, g, pid, kind)) = META_FIELDS.get(*i) else { continue };
            let v = v.trim();
            let mut pv = PROPVARIANT::default(); // VT_EMPTY — remove the property
            let mut w: Vec<u16> = Vec::new();
            let mut owned = false;
            if !v.is_empty() && !(*kind == 2 && v == "0") {
                match kind {
                    0 => {
                        // VT_LPWSTR: the string is ours — do not call PropVariantClear
                        w = wide(v);
                        let a = &mut *pv.Anonymous.Anonymous;
                        a.vt = VT_LPWSTR;
                        a.Anonymous.pwszVal = PWSTR(w.as_mut_ptr());
                    }
                    1 => {
                        let ws = wide(v);
                        pv = InitPropVariantFromStringAsVector(PCWSTR(ws.as_ptr())).map_err(|e| crate::errtext::com(&e))?;
                        owned = true;
                    }
                    _ => {
                        let s: u32 = v.parse().unwrap_or(0);
                        let a = &mut *pv.Anonymous.Anonymous;
                        a.vt = VT_UI4;
                        a.Anonymous.ulVal = [0, 1, 25, 50, 75, 99][s.min(5) as usize];
                    }
                }
            }
            let r = ps.SetValue(&meta_key(*g, *pid), &pv);
            if owned {
                let _ = PropVariantClear(&mut pv);
            }
            let _ = ManuallyDrop::new(pv);
            drop(w);
            if let Err(e) = r {
                return Err(crate::tr!("Поле «{name}» не можна змінити для цього файлу (0x{:08X})", name.t(), format!("{:08X}", e.code().0 as u32)));
            }
        }
        ps.Commit()
            .map_err(|e| crate::tr!("Не вдалося зберегти властивості (0x{:08X}) — можливо, файл відкрито в іншій програмі", format!("{:08X}", e.code().0 as u32)))
    }
}

/// Name of a property in the Windows language by its canonical name (`System.Photo.CameraModel` → “Camera model”),
/// as in Explorer's column headers. None — an unknown property or an empty name.
pub fn prop_display_name(canonical: &str) -> Option<String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescription, PSGetPropertyDescription, PSGetPropertyKeyFromName};
    unsafe {
        let w = wide(canonical);
        let mut key = PROPERTYKEY::default();
        PSGetPropertyKeyFromName(PCWSTR(w.as_ptr()), &mut key).ok()?;
        let mut raw: *mut c_void = null_mut();
        PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw).ok()?;
        if raw.is_null() {
            return None;
        }
        let pd = IPropertyDescription::from_raw(raw);
        let name = take_pwstr(pd.GetDisplayName().ok()?);
        let name = name.trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

/// Windows properties by canonical names (`System.Image.Dimensions`…): for each — (the text as in Explorer, a number
/// for sorting) or None (there is none / an unknown name). The thread has COM.
pub fn props_by_name(path: &Path, names: &[&str]) -> Vec<Option<(String, Option<f64>)>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{FILETIME, PROPERTYKEY};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToDouble, PropVariantToFileTime};
    use windows::Win32::System::Variant::PSTIME_FLAGS;
    use windows::Win32::UI::Shell::PropertiesSystem::{PSFormatForDisplayAlloc, PSGetPropertyKeyFromName, PDFF_DEFAULT};
    let mut out = vec![None; names.len()];
    unsafe {
        let Ok(ps) = prop_store(path, false) else { return out };
        for (i, n) in names.iter().enumerate() {
            let w = wide(n);
            let mut key = PROPERTYKEY::default();
            if PSGetPropertyKeyFromName(PCWSTR(w.as_ptr()), &mut key).is_err() {
                continue;
            }
            let Ok(mut pv) = ps.GetValue(&key) else { continue };
            if pv.Anonymous.Anonymous.vt.0 == 0 {
                continue;
            }
            let text = PSFormatForDisplayAlloc(&key, &pv, PDFF_DEFAULT).map(|p| take_pwstr(p)).unwrap_or_default();
            let num = PropVariantToDouble(&pv).ok().or_else(|| {
                PropVariantToFileTime(&pv, PSTIME_FLAGS(0)).ok().map(|ft: FILETIME| ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) as f64)
            });
            let _ = PropVariantClear(&mut pv);
            if !text.trim().is_empty() {
                out[i] = Some((text.trim().trim_start_matches('\u{200e}').to_string(), num));
            }
        }
    }
    out
}
