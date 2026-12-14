//! «Відкрити за допомогою ▸»: програми для файла, їхні значки, вибір іншої програми.

use super::*;

// ---------------------------------------------------------------- відкрити за допомогою (0.46.8)

/// Програма, яку Windows радить для типу файла (SHAssocEnumHandlers).
pub struct AppHandler {
    /// Ідентифікатор (зазвичай повний шлях до exe) — за ним програму знаходить `open_with_app`.
    pub id: String,
    /// Назва для меню («Фотографії», «Paint»).
    pub name: String,
    /// Значок 16×16 RGBA.
    pub icon: Option<(usize, usize, Vec<u8>)>,
}

/// Розширення файла з крапкою (`.jpg`) або None.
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

/// Рекомендовані програми для файла — для підменю «Відкрити за допомогою ▸».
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
            // значок самого exe — повнорозмірний; логотип пакета (Магазин) має прозорі поля, тож лише запасний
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

/// Логотип програми з Магазину 16×16 (прозоре поле, якщо малюнок не квадратний).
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
    // логотипи «AppList» мають прозорі поля — обрізати їх, інакше значок дрібніший за інші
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
    // квадрат навколо малюнка, зменшений до 16×16 усередненням (з урахуванням прозорості)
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

/// Малий значок з файла й номера (`шлях,індекс`, як у реєстрі; від'ємний — ідентифікатор ресурсу).
pub(super) fn icon_from_location(file: &str, idx: i32) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    let file = std::env::var("SystemRoot").map(|r| file.replace("%SystemRoot%", &r)).unwrap_or_else(|_| file.to_string());
    // «@{пакет?ms-resource://…}» — значок програми з Магазину: ExtractIconEx його не знає, а
    // SHLoadIndirectString дає шлях до PNG-логотипа пакета потрібного масштабу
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

/// Відкрити файл вибраною в підменю програмою (у фоні: запуск програми не тримає вікно).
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
            OPEN_ERRORS.lock().unwrap().push(crate::tr!("Не вдалося відкрити «{}»", path.display()));
            wake();
        }
        // програма може читати файл уже після запуску
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

/// «Вибрати іншу програму» (0.46.8): вікно Windows «Виберіть програму» з кнопками «Завжди» і «Лише
/// один раз» — «Завжди» робить програму типовою для цього типу файла (записує сама Windows). Вікно
/// з'являється за 4–8 с і є окремим процесом (OpenWith); виклик — у фоновому потоці, власник — головне
/// вікно «Теки». Якщо меню оболонки недоступне — SHOpenWithDialog (там лише «Лише один раз»).
pub fn choose_default_app(path: PathBuf) {
    let owner = crate::system::main_window() as isize;
    std::thread::spawn(move || {
        com_init();
        if crate::shellmenu::run_openas(&path, owner) {
            // меню оболонки ще може звертатися до файла, поки запускається вікно вибору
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
        // скасування вікна — теж «помилка» (ERROR_CANCELLED), її не показувати
        let _ = unsafe { SHOpenWithDialog(hwnd, &info) };
    });
}

#[cfg(test)]
mod open_with_tests {
    /// Лише цей ПК: для .txt Windows радить хоча б Блокнот, у кожної програми є назва й ідентифікатор.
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
