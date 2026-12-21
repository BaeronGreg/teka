//! Preview of documents with Windows handlers (IPreviewHandler) — PDF, Word, Excel, PowerPoint, Outlook messages,
//! fonts and so on: the same that Explorer's preview pane shows. The handler draws in a child OS window over the
//! area in Teka's preview pane; so while egui dialogs are open the window is hidden (otherwise it would cover them).

use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, IInitializeWithItem, IPreviewHandler, IPreviewHandlerVisuals, IShellItem, SHCreateItemFromParsingName, SHCreateStreamOnFileEx, ASSOCF_INIT_DEFAULTTOSTAR,
    ASSOCF_NOTRUNCATE, ASSOCSTR_SHELLEXTENSION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// CLSID of the preview handler for an extension (from the registry, as in Explorer).
pub fn handler_clsid(path: &Path) -> Option<GUID> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let assoc = w(&format!(".{ext}"));
    let iid = w("{8895b1c6-b41f-4c1c-a562-0d564250836f}");
    let mut buf = vec![0u16; 64];
    let mut n = buf.len() as u32;
    unsafe {
        let hr = AssocQueryStringW(
            ASSOCF_INIT_DEFAULTTOSTAR | ASSOCF_NOTRUNCATE,
            ASSOCSTR_SHELLEXTENSION,
            PCWSTR(assoc.as_ptr()),
            PCWSTR(iid.as_ptr()),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut n,
        );
        if hr.is_err() {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]);
        windows::Win32::System::Com::CLSIDFromString(PCWSTR(w(&s).as_ptr())).ok()
    }
}

/// Whether to show a file with a handler (not an image or text — Teka shows those itself).
pub fn wanted(path: &Path) -> bool {
    !crate::imaging::is_image(path) && handler_clsid(path).is_some()
}

pub struct PreviewHost {
    pub path: PathBuf,
    child: HWND,
    handler: IPreviewHandler,
    rect: [i32; 4],
    visible: bool,
}

/// Colours of the backing (COLORREF: 0x00BBGGRR): the viewer background and the theme's text.
fn host_colors() -> (u32, u32) {
    let rgb = |c: eframe::egui::Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
    if crate::theme::is_own() {
        let p = crate::theme::pal();
        (rgb(p.list_bg), rgb(p.text))
    } else if crate::theme::is_dark() {
        (rgb(eframe::egui::Color32::from_gray(24)), rgb(eframe::egui::Color32::from_gray(220)))
    } else {
        (rgb(eframe::egui::Color32::WHITE), rgb(eframe::egui::Color32::from_gray(20)))
    }
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, wp: windows::Win32::Foundation::WPARAM, lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Class of the backing window with the theme's background (registered separately for each theme — the class brush
/// is constant).
fn host_class() -> Vec<u16> {
    use std::sync::Mutex;
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    // the black and custom themes — a class for every background colour (the class brush is constant)
    let own = format!("TekaPreviewHost{:06x}", host_colors().0);
    let name = if crate::theme::is_own() {
        own.as_str()
    } else if crate::theme::is_dark() {
        "TekaPreviewHostDark"
    } else {
        "TekaPreviewHostLight"
    };
    let wide = w(name);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    if !done.iter().any(|n| n == name) {
        unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: windows::Win32::Foundation::HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())),
                hbrBackground: windows::Win32::Graphics::Gdi::CreateSolidBrush(COLORREF(host_colors().0)),
                lpszClassName: PCWSTR(wide.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
        done.push(name.to_string());
    }
    wide
}

impl PreviewHost {
    /// Make a child window in the main one and start the handler.
    pub fn open(parent: *mut core::ffi::c_void, path: &Path, r: [i32; 4]) -> Result<Self, String> {
        let _dpi = crate::win::dpi_guard();
        let clsid = handler_clsid(path).ok_or(crate::i18n::t("Немає обробника перегляду"))?;
        unsafe {
            let parent = HWND(parent);
            // the main window must not draw OpenGL over the child
            let st = GetWindowLongPtrW(parent, GWL_STYLE);
            if st & WS_CLIPCHILDREN.0 as isize == 0 {
                SetWindowLongPtrW(parent, GWL_STYLE, st | WS_CLIPCHILDREN.0 as isize);
            }
            // our own backing window with the theme's background: the system STATIC is light, and while the handler
            // prepares the content (PowerToys Markdown — ≈ 250 ms) a white rectangle was visible in the dark theme
            // (0.44.3)
            let cls = host_class();
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1],
                Some(parent),
                None,
                None,
                None,
            )
            .map_err(|e| e.message())?;
            let fail = |m: String| {
                let _ = DestroyWindow(child);
                m
            };
            let unk: windows::core::IUnknown = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
                .or_else(|_| CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER))
                .map_err(|e| fail(crate::tr!("Обробник перегляду недоступний: {}", e.message())))?;
            let pw = w(&path.to_string_lossy());
            let inited = if let Ok(i) = unk.cast::<IInitializeWithFile>() {
                i.Initialize(PCWSTR(pw.as_ptr()), 0).is_ok()
            } else {
                false
            } || if let Ok(i) = unk.cast::<IInitializeWithStream>() {
                // STGM_READ | STGM_SHARE_DENY_NONE
                SHCreateStreamOnFileEx(PCWSTR(pw.as_ptr()), 0x40, 0, false, None).is_ok_and(|s| i.Initialize(&s, 0).is_ok())
            } else {
                false
            } || if let Ok(i) = unk.cast::<IInitializeWithItem>() {
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(pw.as_ptr()), None).is_ok_and(|it| i.Initialize(&it, 0).is_ok())
            } else {
                false
            };
            if !inited {
                return Err(fail(crate::i18n::t("Обробник не прийняв файл").into()));
            }
            let handler: IPreviewHandler = unk.cast().map_err(|e| fail(e.message()))?;
            // background and text colour to match the theme (for handlers that support it)
            if let Ok(v) = unk.cast::<IPreviewHandlerVisuals>() {
                let (bg, fg) = host_colors();
                let _ = v.SetBackgroundColor(COLORREF(bg));
                let _ = v.SetTextColor(COLORREF(fg));
            }
            let rc = RECT { left: 0, top: 0, right: r[2] - r[0], bottom: r[3] - r[1] };
            handler.SetWindow(child, &rc).map_err(|e| fail(e.message()))?;
            handler.DoPreview().map_err(|e| fail(crate::tr!("Не вдалося показати: {}", e.message())))?;
            Ok(PreviewHost { path: path.to_path_buf(), child, handler, rect: r, visible: true })
        }
    }

    /// New position (physical pixels of the main window's client area).
    pub fn place(&mut self, r: [i32; 4]) {
        let _dpi = crate::win::dpi_guard();
        if r == self.rect {
            return;
        }
        self.rect = r;
        unsafe {
            let _ = SetWindowPos(self.child, None, r[0], r[1], r[2] - r[0], r[3] - r[1], SWP_NOZORDER | SWP_NOACTIVATE);
            let rc = RECT { left: 0, top: 0, right: r[2] - r[0], bottom: r[3] - r[1] };
            let _ = self.handler.SetRect(&rc);
        }
    }

    pub fn show(&mut self, on: bool) {
        let _dpi = crate::win::dpi_guard();
        if on != self.visible {
            self.visible = on;
            unsafe {
                let _ = ShowWindow(self.child, if on { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }
}

impl Drop for PreviewHost {
    fn drop(&mut self) {
        let _dpi = crate::win::dpi_guard();
        unsafe {
            let _ = self.handler.Unload();
            let _ = DestroyWindow(self.child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_handlers() {
        crate::win::com_init();
        // .txt has a built-in handler in Windows; .zzz does not
        assert!(handler_clsid(Path::new("a.zzz-nothing")).is_none());
        let _ = handler_clsid(Path::new("a.pdf"));
    }
}
