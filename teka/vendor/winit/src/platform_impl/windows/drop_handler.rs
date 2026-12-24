use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::core::{IUnknown, GUID, HRESULT};
use windows_sys::Win32::Foundation::{DV_E_FORMATETC, HWND, POINT, POINTL, S_OK};
use windows_sys::Win32::System::Com::{CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows_sys::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};

use tracing::debug;

use crate::platform_impl::platform::definitions::{
    IDataObjectVtbl, IDropTarget, IDropTargetVtbl, IUnknownVtbl,
};
use crate::platform_impl::platform::WindowId;

use crate::event::Event;
use crate::window::WindowId as RootWindowId;

#[repr(C)]
pub struct FileDropHandlerData {
    pub interface: IDropTarget,
    refcount: AtomicUsize,
    window: HWND,
    send_event: Box<dyn Fn(Event<()>)>,
    cursor_effect: u32,
    /// Teka patch: the files of the drag are not on disk (`VIRTUAL_DROP`).
    is_virtual: bool,
    /// Teka patch: the picture of the drag over this window.
    picture: DragPicture,
    hovered_is_valid: bool, /* If the currently hovered item is not valid there must not be any
                             * `HoveredFileCancelled` emitted */
}

pub struct FileDropHandler {
    pub data: *mut FileDropHandlerData,
}

#[allow(non_snake_case)]
impl FileDropHandler {
    pub fn new(window: HWND, send_event: Box<dyn Fn(Event<()>)>) -> FileDropHandler {
        let data = Box::new(FileDropHandlerData {
            interface: IDropTarget { lpVtbl: &DROP_TARGET_VTBL as *const IDropTargetVtbl },
            refcount: AtomicUsize::new(1),
            window,
            send_event,
            cursor_effect: DROPEFFECT_NONE,
            is_virtual: false,
            picture: DragPicture::new(),
            hovered_is_valid: false,
        });
        FileDropHandler { data: Box::into_raw(data) }
    }

    // Implement IUnknown
    pub unsafe extern "system" fn QueryInterface(
        _this: *mut IUnknown,
        _riid: *const GUID,
        _ppvObject: *mut *mut c_void,
    ) -> HRESULT {
        // This function doesn't appear to be required for an `IDropTarget`.
        // An implementation would be nice however.
        unimplemented!();
    }

    pub unsafe extern "system" fn AddRef(this: *mut IUnknown) -> u32 {
        let drop_handler_data = unsafe { Self::from_interface(this) };
        let count = drop_handler_data.refcount.fetch_add(1, Ordering::Release) + 1;
        count as u32
    }

    pub unsafe extern "system" fn Release(this: *mut IUnknown) -> u32 {
        let drop_handler = unsafe { Self::from_interface(this) };
        let count = drop_handler.refcount.fetch_sub(1, Ordering::Release) - 1;
        if count == 0 {
            // Destroy the underlying data
            drop(unsafe { Box::from_raw(drop_handler as *mut FileDropHandlerData) });
        }
        count as u32
    }

    pub unsafe extern "system" fn DragEnter(
        this: *mut IDropTarget,
        pDataObj: *const IDataObject,
        grfKeyState: u32,
        pt: *const POINTL,
        pdwEffect: *mut u32,
    ) -> HRESULT {
        use crate::event::WindowEvent::HoveredFile;
        crate::platform::windows::LAST_DRAG_KEY_STATE.store(grfKeyState, Ordering::Relaxed);
        let drop_handler = unsafe { Self::from_interface(this) };
        let hdrop = unsafe {
            Self::iterate_filenames(pDataObj, |filename| {
                drop_handler.send_event(Event::WindowEvent {
                    window_id: RootWindowId(WindowId(drop_handler.window)),
                    event: HoveredFile(filename),
                });
            })
        };
        drop_handler.hovered_is_valid = hdrop.is_some();
        drop_handler.is_virtual = false;
        if hdrop.is_none() && unsafe { *pdwEffect } & DROPEFFECT_COPY != 0 {
            if let Some(hook) = crate::platform::windows::VIRTUAL_DROP.get() {
                let paths = (hook.enter)(pDataObj.cast());
                drop_handler.is_virtual = !paths.is_empty();
                drop_handler.hovered_is_valid = drop_handler.is_virtual;
                for path in paths {
                    drop_handler.send_event(Event::WindowEvent {
                        window_id: RootWindowId(WindowId(drop_handler.window)),
                        event: HoveredFile(path),
                    });
                }
            }
        }
        drop_handler.cursor_effect =
            if drop_handler.hovered_is_valid { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        unsafe {
            *pdwEffect = drop_handler.cursor_effect;
        }
        drop_handler.picture.enter(drop_handler.window, pDataObj, pt, drop_handler.cursor_effect);

        S_OK
    }

    pub unsafe extern "system" fn DragOver(
        this: *mut IDropTarget,
        grfKeyState: u32,
        pt: *const POINTL,
        pdwEffect: *mut u32,
    ) -> HRESULT {
        let drop_handler = unsafe { Self::from_interface(this) };
        // Teka patch: with Shift (MK_SHIFT) Teka moves, and Windows writes under the picture what will be done. Only a
        // label: `Drop` never answers “moved”, or the other program would delete the files itself
        let moves = grfKeyState & 4 != 0
            && !drop_handler.is_virtual
            && drop_handler.cursor_effect == DROPEFFECT_COPY
            && unsafe { *pdwEffect } & DROPEFFECT_MOVE != 0;
        let effect = if moves { DROPEFFECT_MOVE } else { drop_handler.cursor_effect };
        unsafe {
            *pdwEffect = effect;
        }
        drop_handler.picture.over(pt, effect);

        S_OK
    }

    pub unsafe extern "system" fn DragLeave(this: *mut IDropTarget) -> HRESULT {
        use crate::event::WindowEvent::HoveredFileCancelled;
        let drop_handler = unsafe { Self::from_interface(this) };
        drop_handler.picture.leave();
        if drop_handler.hovered_is_valid {
            drop_handler.send_event(Event::WindowEvent {
                window_id: RootWindowId(WindowId(drop_handler.window)),
                event: HoveredFileCancelled,
            });
        }

        S_OK
    }

    pub unsafe extern "system" fn Drop(
        this: *mut IDropTarget,
        pDataObj: *const IDataObject,
        _grfKeyState: u32,
        pt: *const POINTL,
        pdwEffect: *mut u32,
    ) -> HRESULT {
        use crate::event::WindowEvent::DroppedFile;
        let drop_handler = unsafe { Self::from_interface(this) };
        drop_handler.picture.drop(pDataObj, pt, drop_handler.cursor_effect);
        if std::mem::take(&mut drop_handler.is_virtual) {
            // a copy, never a move: a mail program would delete the letter
            unsafe { *pdwEffect = DROPEFFECT_COPY };
            if let Some(hook) = crate::platform::windows::VIRTUAL_DROP.get() {
                for path in (hook.take)(pDataObj.cast()) {
                    drop_handler.send_event(Event::WindowEvent {
                        window_id: RootWindowId(WindowId(drop_handler.window)),
                        event: DroppedFile(path),
                    });
                }
            }
            return S_OK;
        }
        let hdrop = unsafe {
            Self::iterate_filenames(pDataObj, |filename| {
                drop_handler.send_event(Event::WindowEvent {
                    window_id: RootWindowId(WindowId(drop_handler.window)),
                    event: DroppedFile(filename),
                });
            })
        };
        unsafe { *pdwEffect = if hdrop.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let Some(hdrop) = hdrop {
            unsafe { DragFinish(hdrop) };
        }

        S_OK
    }

    unsafe fn from_interface<'a, InterfaceT>(this: *mut InterfaceT) -> &'a mut FileDropHandlerData {
        unsafe { &mut *(this as *mut _) }
    }

    unsafe fn iterate_filenames<F>(data_obj: *const IDataObject, callback: F) -> Option<HDROP>
    where
        F: Fn(PathBuf),
    {
        let drop_format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };

        let mut medium = unsafe { std::mem::zeroed() };
        let get_data_fn = unsafe { (*(*data_obj).cast::<IDataObjectVtbl>()).GetData };
        let get_data_result = unsafe { get_data_fn(data_obj as *mut _, &drop_format, &mut medium) };
        if get_data_result >= 0 {
            let hdrop = unsafe { medium.u.hGlobal as HDROP };

            // The second parameter (0xFFFFFFFF) instructs the function to return the item count
            let item_count = unsafe { DragQueryFileW(hdrop, 0xffffffff, ptr::null_mut(), 0) };

            for i in 0..item_count {
                // Get the length of the path string NOT including the terminating null character.
                // Previously, this was using a fixed size array of MAX_PATH length, but the
                // Windows API allows longer paths under certain circumstances.
                let character_count =
                    unsafe { DragQueryFileW(hdrop, i, ptr::null_mut(), 0) as usize };
                let str_len = character_count + 1;

                // Fill path_buf with the null-terminated file name
                let mut path_buf = Vec::with_capacity(str_len);
                unsafe {
                    DragQueryFileW(hdrop, i, path_buf.as_mut_ptr(), str_len as u32);
                    path_buf.set_len(str_len);
                }

                callback(OsString::from_wide(&path_buf[0..character_count]).into());
            }

            Some(hdrop)
        } else if get_data_result == DV_E_FORMATETC {
            // If the dropped item is not a file this error will occur.
            // In this case it is OK to return without taking further action.
            debug!("Error occurred while processing dropped/hovered item: item is not a file.");
            None
        } else {
            debug!("Unexpected error occurred while processing dropped/hovered item.");
            None
        }
    }
}

/// Teka patch: `IDropTargetHelper` of the shell. The program a drag comes from shows its picture through Windows, and over
/// another window it stays only if that window passes the drag on to the helper; without it a browser left an empty frame.
struct DragPicture(*mut *const HelperVtbl);

#[repr(C)]
struct HelperVtbl {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    enter: unsafe extern "system" fn(*mut c_void, HWND, *const IDataObject, *const POINT, u32) -> HRESULT,
    leave: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    over: unsafe extern "system" fn(*mut c_void, *const POINT, u32) -> HRESULT,
    drop: unsafe extern "system" fn(*mut c_void, *const IDataObject, *const POINT, u32) -> HRESULT,
}

impl DragPicture {
    fn new() -> Self {
        const CLASS: GUID = GUID::from_u128(0x4657278A_411B_11D2_839A_00C04FD918D0);
        const HELPER: GUID = GUID::from_u128(0x4657278B_411B_11D2_839A_00C04FD918D0);
        let mut p: *mut c_void = ptr::null_mut();
        let ok = unsafe { CoCreateInstance(&CLASS, ptr::null_mut(), CLSCTX_INPROC_SERVER, &HELPER, &mut p) };
        DragPicture(if ok >= 0 { p.cast() } else { ptr::null_mut() })
    }

    /// The point is given by value (8 bytes in a register), though the declaration calls it a pointer.
    fn point(pt: *const POINTL) -> POINT {
        let v = pt as usize as u64;
        POINT { x: v as u32 as i32, y: (v >> 32) as u32 as i32 }
    }

    fn with(&self, f: impl FnOnce(&HelperVtbl, *mut c_void)) {
        if !self.0.is_null() {
            unsafe { f(&**self.0, self.0.cast()) };
        }
    }

    fn enter(&self, w: HWND, data: *const IDataObject, pt: *const POINTL, effect: u32) {
        self.with(|v, p| unsafe { _ = (v.enter)(p, w, data, &Self::point(pt), effect) });
    }

    fn over(&self, pt: *const POINTL, effect: u32) {
        self.with(|v, p| unsafe { _ = (v.over)(p, &Self::point(pt), effect) });
    }

    fn leave(&self) {
        self.with(|v, p| unsafe { _ = (v.leave)(p) });
    }

    fn drop(&self, data: *const IDataObject, pt: *const POINTL, effect: u32) {
        self.with(|v, p| unsafe { _ = (v.drop)(p, data, &Self::point(pt), effect) });
    }
}

impl Drop for DragPicture {
    fn drop(&mut self) {
        self.with(|v, p| unsafe { _ = (v.release)(p) });
    }
}

impl FileDropHandlerData {
    fn send_event(&self, event: Event<()>) {
        (self.send_event)(event);
    }
}

impl Drop for FileDropHandler {
    fn drop(&mut self) {
        unsafe {
            FileDropHandler::Release(self.data as *mut IUnknown);
        }
    }
}

static DROP_TARGET_VTBL: IDropTargetVtbl = IDropTargetVtbl {
    parent: IUnknownVtbl {
        QueryInterface: FileDropHandler::QueryInterface,
        AddRef: FileDropHandler::AddRef,
        Release: FileDropHandler::Release,
    },
    DragEnter: FileDropHandler::DragEnter,
    DragOver: FileDropHandler::DragOver,
    DragLeave: FileDropHandler::DragLeave,
    Drop: FileDropHandler::Drop,
};
