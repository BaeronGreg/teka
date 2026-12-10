//! Перетягування файлів з «Теки» назовні — на робочий стіл, у Провідник, в інше вікно «Теки» (0.44.8).
//!
//! Усередині вікна файли тягне egui (`DragFiles`); щойно вказівник виходить за межі вікна,
//! перетягування передається Windows: об'єкт даних оболонки (`BHID_DataObject` масиву елементів)
//! і `SHDoDragDrop` — з мініатюрою й підказками «Копіювати / Перемістити», як у Провіднику.
//! `SHDoDragDrop` модальний (свій цикл повідомлень), кадри egui на цей час стоять.

use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{IDropSource, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::{BHID_DataObject, Common::ITEMIDLIST, ILCreateFromPathW, ILFree, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHDoDragDrop};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, PostMessageW, WM_LBUTTONUP};
use windows::Win32::Graphics::Gdi::ScreenToClient;

/// Чи вказівник зараз поза вікном `hwnd` (екранні координати).
pub fn cursor_outside(hwnd: *mut core::ffi::c_void) -> bool {
    let h = HWND(hwnd);
    let mut pt = POINT::default();
    let mut r = RECT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
    }
    pt.x < r.left || pt.x >= r.right || pt.y < r.top || pt.y >= r.bottom
}

/// Об'єкт даних оболонки для файлів (можуть бути з різних тек).
fn data_object(paths: &[PathBuf]) -> Option<IDataObject> {
    let pidls: Vec<*mut ITEMIDLIST> = paths.iter().map(|p| unsafe { ILCreateFromPathW(&HSTRING::from(p.as_os_str())) }).filter(|p| !p.is_null()).collect();
    if pidls.is_empty() {
        return None;
    }
    let consts: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const _).collect();
    let arr: Option<IShellItemArray> = unsafe { SHCreateShellItemArrayFromIDLists(&consts).ok() };
    for p in pidls {
        unsafe { ILFree(Some(p)) };
    }
    unsafe { arr?.BindToHandler(None, &BHID_DataObject).ok() }
}

/// Віддати перетягування Windows. Повертає дію, яку виконала ціль (`None` — скасовано чи не вдалося).
/// Потік — потік вікна (OLE вже ініціалізовано winit для прийому перетягувань).
pub fn start(hwnd: *mut core::ffi::c_void, paths: &[PathBuf]) -> Option<DROPEFFECT> {
    let paths: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    let data = data_object(&paths)?;
    let h = HWND(hwnd);
    let r = unsafe { SHDoDragDrop(Some(h), &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) };
    // кнопку миші відпустили всередині модального циклу — winit/egui цього не бачили:
    // інакше egui вважав би кнопку натиснутою, і наступний рух почав би нове перетягування
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = ScreenToClient(h, &mut pt);
        let lp = ((pt.y as u32 & 0xFFFF) << 16) | (pt.x as u32 & 0xFFFF);
        let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(lp as isize));
    }
    r.ok().filter(|e| e.0 != 0)
}
