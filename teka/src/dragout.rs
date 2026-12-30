//! Dragging files out of Teka — to the desktop, to Explorer, to another Teka window (0.44.8).
//!
//! Inside the window egui drags the files (`DragFiles`); as soon as the pointer leaves the window, the drag is
//! handed to Windows: a shell data object (`BHID_DataObject` of an item array) and `SHDoDragDrop` — with a thumbnail
//! and the “Copy / Move” hints, as in Explorer.
//! `SHDoDragDrop` is modal (it has its own message loop), egui frames stand still meanwhile. The hand-off also
//! happens on Alt or a lost focus, so files can be carried to another window with Alt+Tab.

use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{IDropSource, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::{BHID_DataObject, Common::ITEMIDLIST, ILCreateFromPathW, ILFree, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHDoDragDrop};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, GetWindowRect, WindowFromPoint, GA_ROOT, PostMessageW, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP};
use windows::Win32::Graphics::Gdi::ScreenToClient;

/// Whether the pointer is now outside the window `hwnd` (screen coordinates) — or over another window lying on top
/// of it.
pub fn cursor_outside(hwnd: *mut core::ffi::c_void) -> bool {
    let h = HWND(hwnd);
    let mut pt = POINT::default();
    let mut r = RECT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
    }
    if pt.x < r.left || pt.x >= r.right || pt.y < r.top || pt.y >= r.bottom {
        return true;
    }
    // the preview's child windows have Teka's window as their root
    let top = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) };
    !top.is_invalid() && top != h
}

/// Is the dragging button physically down? Egui's own state is not enough once the window lost focus.
pub fn button_down(right: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // GetAsyncKeyState reports physical buttons, the drag uses logical ones
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let vk = if right != swapped { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// A shell data object for files (they can be from different folders).
pub(crate) fn data_object(paths: &[PathBuf]) -> Option<IDataObject> {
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

/// Hand the drag to Windows. Returns the action the target carried out (`None` — cancelled or failed). The thread is
/// the window thread (winit has already initialised OLE for accepting drags).
pub fn start(hwnd: *mut core::ffi::c_void, paths: &[PathBuf], right: bool) -> Option<DROPEFFECT> {
    let paths: Vec<PathBuf> = paths.iter().filter(|p| crate::win::there(p)).cloned().collect();
    let data = data_object(&paths)?;
    let h = HWND(hwnd);
    // released during the hand-off: the target would see no button at all and copy or move the files
    // without the menu — a right-button drag must never do that
    let dropped_early = right && !button_down(right);
    if !dropped_early {
        // the OLE loop looks for a target only on mouse input: with a still cursor the target would first
        // hear about the files after the release, with no button in the key state (no right-button menu)
        // so move it by a pixel and back once the loop runs (a move by zero is ignored)
        std::thread::spawn(|| {
            use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos;
            for dx in [1, -1] {
                std::thread::sleep(std::time::Duration::from_millis(40));
                let mut p = POINT::default();
                unsafe {
                    if GetCursorPos(&mut p).is_ok() {
                        SetCursorPos(p.x + dx, p.y);
                    }
                }
            }
        });
    }
    let r = if dropped_early { Ok(DROPEFFECT(0)) } else { unsafe { SHDoDragDrop(Some(h), &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) } };
    // the mouse button was released inside the modal loop — winit/egui did not see it: otherwise egui would think
    // the button is down, and the next move would start a new drag
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = ScreenToClient(h, &mut pt);
        let at = |x: i32| LPARAM((((pt.y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize);
        // the mouse has “left” the window: without a position egui drops the release and still thinks the button
        // is down, so the next drag did not start. Two moves, because winit skips one to the same place
        for x in [pt.x + 1, pt.x] {
            let _ = PostMessageW(Some(h), WM_MOUSEMOVE, WPARAM(0), at(x));
        }
        let _ = PostMessageW(Some(h), if right { WM_RBUTTONUP } else { WM_LBUTTONUP }, WPARAM(0), at(pt.x));
    }
    r.ok().filter(|e| e.0 != 0)
}
