//! Preview of documents with Windows handlers (IPreviewHandler) — PDF, Word, Excel, PowerPoint, Outlook messages,
//! fonts and so on: the same that Explorer's preview pane shows. The handler draws in a child OS window over the
//! area in Teka's preview pane; so while egui dialogs are open the window is hidden (otherwise it would cover them).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF};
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

impl Drop for Curtain {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.wnd);
        }
    }
}

/// A document shown by a Windows handler. The handler lives in a thread of its own with its own message loop (0.50):
/// starting Word or Excel takes up to 1.5 s, and in the window thread all of Teka stood still for that time.
pub struct PreviewHost {
    pub path: PathBuf,
    ctl: Arc<Control>,
    born: std::time::Instant,
}

#[derive(Clone, PartialEq)]
pub enum State {
    Loading,
    Ready,
    Failed(String),
}

/// What the window wants from the handler's thread, and what has come of it.
struct Control {
    want: Mutex<Want>,
    /// The thread has ended: the document is closed, the file is free.
    done: Mutex<bool>,
    ended: Condvar,
    thread: AtomicU32,
}

struct Want {
    rect: [i32; 4],
    visible: bool,
    /// Open menus over the document (relative to it): the child window lies above everything egui draws, so these
    /// places are cut out of it.
    holes: Vec<[i32; 4]>,
    close: bool,
    state: State,
    /// The child window, for hiding it at once when the document is closed.
    child: isize,
}

/// The message by which the window thread says that `Want` has changed.
const LOOK: u32 = WM_APP + 1;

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
    /// Start showing a document in a child window of `parent`; it appears when the handler is ready.
    pub fn open(parent: *mut core::ffi::c_void, path: &Path, r: [i32; 4]) -> Self {
        unsafe {
            // the main window must not draw OpenGL over the child
            let parent = HWND(parent);
            let st = GetWindowLongPtrW(parent, GWL_STYLE);
            if st & WS_CLIPCHILDREN.0 as isize == 0 {
                SetWindowLongPtrW(parent, GWL_STYLE, st | WS_CLIPCHILDREN.0 as isize);
            }
        }
        let ctl = Arc::new(Control {
            want: Mutex::new(Want { rect: r, visible: true, holes: Vec::new(), close: false, state: State::Loading, child: 0 }),
            done: Mutex::new(false),
            ended: Condvar::new(),
            thread: AtomicU32::new(0),
        });
        {
            let mut l = LIVE.lock().unwrap_or_else(|e| e.into_inner());
            l.retain(|w| w.strong_count() > 0);
            l.push(Arc::downgrade(&ctl));
        }
        let (c, p, win) = (ctl.clone(), path.to_path_buf(), parent as isize);
        std::thread::spawn(move || {
            struct End(Arc<Control>);
            impl Drop for End {
                fn drop(&mut self) {
                    *self.0.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    self.0.ended.notify_all();
                    crate::win::wake();
                }
            }
            let _end = End(c.clone());
            unsafe {
                let _ = windows::Win32::System::Ole::OleInitialize(None);
                run(&c, HWND(win as *mut _), &p);
                windows::Win32::System::Ole::OleUninitialize();
            }
        });
        PreviewHost { path: path.to_path_buf(), ctl, born: std::time::Instant::now() }
    }

    pub fn state(&self) -> State {
        self.ctl.lock().state.clone()
    }

    /// Whether it is time to say that the document is loading. Most are ready in 0.1–0.2 s: a spinner only flashed.
    pub fn slow(&self, ctx: &eframe::egui::Context) -> bool {
        const AFTER: std::time::Duration = std::time::Duration::from_millis(300);
        let t = self.born.elapsed();
        if t < AFTER {
            ctx.request_repaint_after(AFTER - t);
        }
        t >= AFTER
    }

    /// Leave the menus that are open over `rect` (points) uncovered.
    pub fn uncover(&mut self, ctx: &eframe::egui::Context, rect: eframe::egui::Rect) {
        use eframe::egui::{Order, Rect};
        let ppp = ctx.pixels_per_point();
        let mut holes: Vec<[i32; 4]> = ctx.memory(|m| {
            let over: Vec<Rect> = m.areas().visible_layer_ids().into_iter().filter(|l| matches!(l.order, Order::Foreground | Order::Tooltip)).filter_map(|l| m.area_rect(l.id)).collect();
            over.into_iter()
                .map(|a| a.intersect(rect))
                .filter(|a| a.is_positive())
                .map(|a| a.translate(-rect.min.to_vec2()))
                .map(|a| [(a.min.x * ppp).floor() as i32, (a.min.y * ppp).floor() as i32, (a.max.x * ppp).ceil() as i32, (a.max.y * ppp).ceil() as i32])
                .collect()
        });
        holes.sort_unstable();
        let mut w = self.ctl.lock();
        if w.holes != holes {
            w.holes = holes;
            drop(w);
            self.ctl.look();
        }
    }

    /// New position (physical pixels of the main window's client area).
    pub fn place(&mut self, r: [i32; 4]) {
        let mut w = self.ctl.lock();
        if w.rect != r {
            w.rect = r;
            drop(w);
            self.ctl.look();
        }
    }

    pub fn show(&mut self, on: bool) {
        let mut w = self.ctl.lock();
        if w.visible != on {
            w.visible = on;
            drop(w);
            self.ctl.look();
        }
    }
}

impl Control {
    fn lock(&self) -> std::sync::MutexGuard<'_, Want> {
        self.want.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn look(&self) {
        let id = self.thread.load(Ordering::SeqCst);
        if id != 0 {
            unsafe {
                let _ = PostThreadMessageW(id, LOOK, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for PreviewHost {
    fn drop(&mut self) {
        let loaded = {
            let mut w = self.ctl.lock();
            w.close = true;
            if w.child != 0 {
                unsafe {
                    let _ = ShowWindowAsync(HWND(w.child as *mut _), SW_HIDE);
                }
            }
            w.child != 0
        };
        self.ctl.look();
        if !loaded {
            return; // still loading: it closes itself as soon as it can
        }
        // the file may be about to be deleted or renamed
        self.ctl.wait_closed();
    }
}

/// All the open documents, for `close_all`.
static LIVE: Mutex<Vec<std::sync::Weak<Control>>> = Mutex::new(Vec::new());

/// Close all the documents before the process ends: a copy of Word left without its client stayed in memory (0.50).
pub fn close_all() {
    let all: Vec<_> = LIVE.lock().unwrap_or_else(|e| e.into_inner()).drain(..).filter_map(|w| w.upgrade()).collect();
    for c in &all {
        c.lock().close = true;
        c.look();
    }
    for c in &all {
        c.wait_closed();
    }
}

impl Control {
    /// Wait until the document is closed and its file is free, but not for long. Messages sent by the handler's thread to
    /// our window are answered meanwhile, otherwise both would wait for each other.
    fn wait_closed(&self) {
        let t = std::time::Instant::now();
        while !*self.done.lock().unwrap_or_else(|e| e.into_inner()) && t.elapsed().as_millis() < 700 {
            unsafe {
                MsgWaitForMultipleObjectsEx(None, 5, QS_SENDMESSAGE, MWMO_NONE);
                let mut m = MSG::default();
                let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            }
        }
    }
}

/// The handler's thread: load the document, then carry out what `Want` says until it is closed.
unsafe fn run(ctl: &Control, parent: HWND, path: &Path) {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    unsafe {
        let mut m = MSG::default();
        // creates the thread's message queue
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        ctl.thread.store(GetCurrentThreadId(), Ordering::SeqCst);
        let shown = {
            // One at a time: flipping through a folder of documents with an arrow held down must not start dozens of
            // copies of Excel — those already passed are closed before they begin
            static ONE: Mutex<()> = Mutex::new(());
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            if ctl.lock().close {
                return;
            }
            load(ctl, parent, path)
        };
        let (child, handler) = match shown {
            Ok(x) => x,
            Err(e) => {
                ctl.lock().state = State::Failed(e);
                return;
            }
        };
        let mut now: ([i32; 4], Option<bool>) = ([0; 4], None);
        let mut curtain = Some(Curtain::new(parent));
        let timer = SetTimer(None, 0, 30, None);
        let mut cut: ([i32; 4], Vec<[i32; 4]>) = ([0; 4], Vec::new());
        loop {
            let (rect, visible, holes, close) = {
                let w = ctl.lock();
                (w.rect, w.visible, w.holes.clone(), w.close)
            };
            if close {
                break;
            }
            let _dpi = crate::win::dpi_guard();
            if rect != now.0 {
                now.0 = rect;
                let _ = SetWindowPos(child, None, rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1], SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = handler.SetRect(&RECT { left: 0, top: 0, right: rect[2] - rect[0], bottom: rect[3] - rect[1] });
            }
            // without holes there is no region at all; with them it depends on the size too
            if holes != cut.1 || (!holes.is_empty() && rect != cut.0) {
                let rgn = (!holes.is_empty()).then(|| {
                    let all = CreateRectRgn(0, 0, rect[2] - rect[0], rect[3] - rect[1]);
                    for h in &holes {
                        let one = CreateRectRgn(h[0], h[1], h[2], h[3]);
                        CombineRgn(Some(all), Some(all), Some(one), RGN_DIFF);
                        let _ = DeleteObject(one.into());
                    }
                    all
                });
                SetWindowRgn(child, rgn, true); // the region now belongs to the window
                cut = (rect, holes);
            }
            if now.1 != Some(visible) {
                now.1 = Some(visible);
                if let Some(c) = curtain.as_ref() {
                    // first the curtain gets on the screen, then the document under it: shown together, the document was
                    // seen for one frame
                    c.place(parent, visible.then_some(rect));
                    if visible {
                        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(c.wnd);
                        crate::win::dwm_flush();
                        crate::win::dwm_flush();
                    }
                }
                let _ = ShowWindow(child, if visible { SW_SHOWNA } else { SW_HIDE });
            }
            if let Some(c) = curtain.as_ref() {
                c.place(parent, visible.then_some(rect)); // the window may have been moved
            }
            // an open menu must not be under the curtain
            if visible && curtain.as_mut().is_some_and(|c| !cut.1.is_empty() || c.painted(child, rect)) {
                curtain = None;
                let _ = KillTimer(None, timer);
                ctl.lock().state = State::Ready;
                crate::win::wake();
            }
            drop(_dpi);
            if GetMessageW(&mut m, None, 0, 0).0 <= 0 {
                break;
            }
            loop {
                if !m.hwnd.is_invalid() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if !PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() || m.message == WM_QUIT {
                    break;
                }
            }
        }
        let _dpi = crate::win::dpi_guard();
        drop(curtain);
        let _ = handler.Unload();
        drop(handler);
        ctl.lock().child = 0;
        let _ = DestroyWindow(child);
    }
}

/// Handlers paint a document in steps: an empty window, a white page, the text — each one flashed on the screen. So its
/// place is covered with the colour of the theme until the picture of the document stops changing (0.50). A window of
/// its own: Windows makes a child window transparent only for programs with a manifest.
struct Curtain {
    wnd: HWND,
    from: std::time::Instant,
    last: Vec<u32>,
    same: u8,
    looked: std::time::Instant,
}

impl Curtain {
    const W: i32 = 128;
    const H: i32 = 96;

    unsafe fn new(owner: HWND) -> Self {
        let now = std::time::Instant::now();
        let cls = host_class();
        let wnd = unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_POPUP | WS_DISABLED, 0, 0, 0, 0, Some(owner), None, None, None).unwrap_or_default();
            // appears and disappears at once, without the animation of Windows
            crate::win::no_transitions(w.0);
            w
        };
        Curtain { wnd, from: now, last: Vec::new(), same: 0, looked: now }
    }

    /// Cover `rect` of the client area of `owner`; None — hide.
    unsafe fn place(&self, owner: HWND, rect: Option<[i32; 4]>) {
        unsafe {
            let Some(r) = rect else {
                let _ = ShowWindow(self.wnd, SW_HIDE);
                return;
            };
            let mut p = windows::Win32::Foundation::POINT { x: r[0], y: r[1] };
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut p);
            let _ = SetWindowPos(self.wnd, None, p.x, p.y, r[2] - r[0], r[3] - r[1], SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// Whether to show the document: three equal pictures in a row that are not one plain colour, or there is no more waiting.
    unsafe fn painted(&mut self, child: HWND, rect: [i32; 4]) -> bool {
        if self.from.elapsed().as_millis() > 1500 {
            return true;
        }
        if self.looked.elapsed().as_millis() < 25 {
            return false; // other messages
        }
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        let (loading, browser) = unsafe { Self::inside(child) };
        // what is drawn by the graphics card (a browser in Markdown and HTML) is not on the surface: ask the window.
        // Only it: the others paint everything anew for that, and Word took a second longer
        let pic = unsafe { Self::picture(child, w, h, browser) };
        let plain = pic.iter().all(|p| *p == pic[0]);
        self.looked = std::time::Instant::now();
        self.same = if !plain && !loading && pic == self.last { self.same + 1 } else { 0 };
        self.last = pic;
        self.same >= 2
    }

    /// What is inside the window: a visible progress bar (the handler is still loading), a browser.
    unsafe fn inside(child: HWND) -> (bool, bool) {
        unsafe extern "system" fn one(h: HWND, l: LPARAM) -> windows::core::BOOL {
            unsafe {
                let out = &mut *(l.0 as *mut (bool, bool));
                let mut b = [0u16; 128];
                let n = GetClassNameW(h, &mut b).max(0) as usize;
                let c = String::from_utf16_lossy(&b[..n]).to_lowercase();
                out.0 |= c.contains("progress") && IsWindowVisible(h).as_bool();
                out.1 |= c.contains("chrome_");
            }
            true.into()
        }
        let mut out = (false, false);
        unsafe {
            let _ = EnumChildWindows(Some(child), Some(one), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    /// A small picture of the window as it is painted now.
    unsafe fn picture(child: HWND, w: i32, h: i32, print: bool) -> Vec<u32> {
        use windows::Win32::Graphics::Gdi::*;
        let mut px = vec![0u32; (Self::W * Self::H) as usize];
        if w <= 0 || h <= 0 {
            return px;
        }
        unsafe {
            let screen = GetDC(None);
            let (big, small) = (CreateCompatibleDC(Some(screen)), CreateCompatibleDC(Some(screen)));
            let (b, s) = (CreateCompatibleBitmap(screen, w, h), CreateCompatibleBitmap(screen, Self::W, Self::H));
            let (ob, os) = (SelectObject(big, b.into()), SelectObject(small, s.into()));
            if print {
                // PW_CLIENTONLY | PW_RENDERFULLCONTENT
                let _ = windows::Win32::Storage::Xps::PrintWindow(child, big, windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(3));
            } else {
                // what is painted already, with the windows inside; the curtain is another window and is not in it
                let dc = GetDCEx(Some(child), None, DCX_CACHE);
                let _ = BitBlt(big, 0, 0, w, h, Some(dc), 0, 0, SRCCOPY);
                ReleaseDC(Some(child), dc);
            }
            SetStretchBltMode(small, HALFTONE);
            let _ = StretchBlt(small, 0, 0, Self::W, Self::H, Some(big), 0, 0, w, h, SRCCOPY);
            SelectObject(small, os);
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: Self::W, biHeight: -Self::H, biPlanes: 1, biBitCount: 32, ..Default::default() };
            GetDIBits(small, s, 0, Self::H as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
            SelectObject(big, ob);
            let _ = DeleteObject(b.into());
            let _ = DeleteObject(s.into());
            let _ = DeleteDC(big);
            let _ = DeleteDC(small);
            ReleaseDC(None, screen);
        }
        px
    }
}

unsafe fn load(ctl: &Control, parent: HWND, path: &Path) -> Result<(HWND, IPreviewHandler), String> {
    let _dpi = crate::win::dpi_guard();
    let clsid = handler_clsid(path).ok_or(crate::i18n::t("Немає обробника перегляду"))?;
    unsafe {
        let unk: windows::core::IUnknown = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
            .or_else(|_| CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER))
            .map_err(|e| crate::tr!("Обробник перегляду недоступний: {}", e.message()))?;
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
            return Err(crate::i18n::t("Обробник не прийняв файл").into());
        }
        let handler: IPreviewHandler = unk.cast().map_err(|e| e.message())?;
        // background and text colour to match the theme (for handlers that support it)
        if let Ok(v) = unk.cast::<IPreviewHandlerVisuals>() {
            let (bg, fg) = host_colors();
            let _ = v.SetBackgroundColor(COLORREF(bg));
            let _ = v.SetTextColor(COLORREF(fg));
        }
        let r = {
            let w = ctl.lock();
            if w.close {
                return Err(String::new());
            }
            w.rect
        };
        // our own backing window with the theme's background: the system STATIC is light, and while the handler
        // prepares the content (PowerToys Markdown — ≈ 250 ms) a white rectangle was visible in the dark theme
        // (0.44.3). It is shown when the handler has finished (`run`); no messages about it to the parent: that
        // window may be waiting for this thread (`Drop`)
        let cls = host_class();
        let child = CreateWindowExW(WS_EX_NOPARENTNOTIFY, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_CHILD | WS_CLIPCHILDREN, r[0], r[1], r[2] - r[0], r[3] - r[1], Some(parent), None, None, None)
            .map_err(|e| e.message())?;
        let rc = RECT { left: 0, top: 0, right: r[2] - r[0], bottom: r[3] - r[1] };
        let res = handler.SetWindow(child, &rc).map_err(|e| e.message()).and_then(|_| handler.DoPreview().map_err(|e| crate::tr!("Не вдалося показати: {}", e.message())));
        if let Err(e) = res {
            let _ = handler.Unload();
            let _ = DestroyWindow(child);
            return Err(e);
        }
        ctl.lock().child = child.0 as isize;
        Ok((child, handler))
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
