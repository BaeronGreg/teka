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
    /// Closing waits until the file is free.
    wait: bool,
}

/// The document that was here before: it stays on the screen until the next one can take its place, so that nothing
/// flashes between them (0.50).
#[derive(Default)]
pub struct Before {
    host: Option<PreviewHost>,
    rect: Option<[i32; 4]>,
    frames: u8,
}

impl Before {
    /// `host` — the document of this place; one that has not got on the screen yet leaves the one before it.
    pub fn take(&mut self, host: Option<PreviewHost>) {
        if let Some(h) = host.filter(|h| h.state() == State::Ready) {
            self.clear();
            self.host = Some(h);
        }
        (self.rect, self.frames) = (None, 0);
    }

    /// Every frame. `picture` — the picture of the new document is drawn under the old one: it is enough to wait until it
    /// is on the screen.
    pub fn frame(&mut self, ctx: &eframe::egui::Context, r: [i32; 4], hide: bool, picture: bool) {
        let Some(h) = &mut self.host else { return };
        h.show(!hide);
        h.uncover(ctx, None);
        self.frames += picture as u8;
        if *self.rect.get_or_insert(r) != r || self.frames > 2 {
            self.clear();
        } else if picture {
            ctx.request_repaint();
        }
    }

    pub fn clear(&mut self) {
        if let Some(mut h) = self.host.take() {
            h.wait = false; // nobody needs the file of a document already left
        }
    }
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

/// The look of a document that has been shown: the next time its picture is there at once, and the live document takes
/// its place when it is ready (0.50). Only in memory — the content of documents is not written anywhere.
pub struct Shot {
    path: PathBuf,
    /// Size and time of the file, and the background of the theme: another version or theme is another picture.
    file: (u64, Option<std::time::SystemTime>),
    back: u32,
    w: i32,
    h: i32,
    /// Rows from the top, 0xAARRGGBB, opaque.
    px: Vec<u32>,
}

static SHOTS: Mutex<Vec<Arc<Shot>>> = Mutex::new(Vec::new());
const SHOTS_MAX: usize = 64 << 20;

/// `wait` — the caller may wait for the drive (not the window thread).
fn file_mark(path: &Path, wait: bool) -> Option<(u64, Option<std::time::SystemTime>)> {
    if crate::win::is_net_path(path) {
        return None;
    }
    let p = path.to_path_buf();
    let ask = move || std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    // a hard disk may be asleep
    if wait || !crate::win::is_slow_path(path) { ask() } else { crate::win::quick(path, ask).flatten() }
}

/// The picture of the document for a place of this size (pixels).
pub fn shot(path: &Path, w: i32, h: i32, wait: bool) -> Option<Arc<Shot>> {
    let find = |s: &Arc<Shot>| s.path == path && (s.w, s.h) == (w, h) && s.back == host_colors().0;
    let s = SHOTS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|s| find(s)).cloned()?;
    (file_mark(path, wait) == Some(s.file)).then_some(s)
}

/// Keep a picture; the oldest ones go when there are too many.
fn keep(s: Shot) {
    let mut all = SHOTS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|x| x.path != s.path);
    all.push(Arc::new(s));
    while all.iter().map(|x| x.px.len() * 4).sum::<usize>() > SHOTS_MAX {
        all.remove(0);
    }
}

/// A picture on the screen while the document loads: looked for once for every file and size.
#[derive(Default)]
pub struct Still {
    key: Option<(PathBuf, i32, i32)>,
    tex: Option<eframe::egui::TextureHandle>,
}

impl Still {
    /// Draw it in `rect` (points), `r` — the same in pixels. False — there is no picture.
    pub fn draw(&mut self, ui: &eframe::egui::Ui, path: &Path, rect: eframe::egui::Rect, r: [i32; 4]) -> bool {
        use eframe::egui::{pos2, Color32, ColorImage, Rect, TextureOptions, Vec2};
        let key = (path.to_path_buf(), r[2] - r[0], r[3] - r[1]);
        if self.key.as_ref() != Some(&key) {
            self.tex = shot(path, key.1, key.2, false).map(|s| {
                let px = s.px.iter().map(|p| Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, *p as u8)).collect();
                ui.ctx().load_texture("document", ColorImage::new([s.w as usize, s.h as usize], px), TextureOptions::NEAREST)
            });
            self.key = Some(key);
        }
        let Some(t) = &self.tex else { return false };
        // exactly pixel for pixel, as the live document will lie
        let ppp = ui.ctx().pixels_per_point();
        let at = Rect::from_min_size(pos2(r[0] as f32 / ppp, r[1] as f32 / ppp), Vec2::new(t.size()[0] as f32, t.size()[1] as f32) / ppp);
        ui.painter_at(rect.expand(1.0)).image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        true
    }

    /// The live document is on the screen: the picture is not needed any more.
    pub fn clear(&mut self) {
        self.tex = None;
        self.key = None;
    }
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
    use windows::Win32::Graphics::Gdi::*;
    if matches!(m, WM_PAINT | WM_ERASEBKGND) {
        let pic = PICTURE.with(|p| p.borrow().as_ref().filter(|p| p.0 == h.0 as isize).map(|p| p.1.clone()));
        if let Some(s) = pic {
            if m == WM_PAINT {
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(h, &mut ps);
                    SetDIBitsToDevice(dc, 0, 0, s.w as u32, s.h as u32, 0, 0, 0, s.h as u32, s.px.as_ptr() as *const _, &Curtain::header(s.w, s.h), DIB_RGB_COLORS);
                    let _ = EndPaint(h, &ps);
                }
            }
            return windows::Win32::Foundation::LRESULT(if m == WM_PAINT { 0 } else { 1 });
        }
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

thread_local! {
    /// The curtain of this thread and the picture on it.
    static PICTURE: std::cell::RefCell<Option<(isize, Arc<Shot>)>> = const { std::cell::RefCell::new(None) };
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
        PreviewHost { path: path.to_path_buf(), ctl, born: std::time::Instant::now(), wait: true }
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
    /// None — over the place where the document is already.
    pub fn uncover(&mut self, ctx: &eframe::egui::Context, rect: Option<eframe::egui::Rect>) {
        use eframe::egui::{pos2, Order, Rect};
        let ppp = ctx.pixels_per_point();
        let rect = rect.unwrap_or_else(|| {
            let r = self.ctl.lock().rect.map(|v| v as f32 / ppp);
            Rect::from_min_max(pos2(r[0], r[1]), pos2(r[2], r[3]))
        });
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
        if !loaded || !self.wait {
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
        // before loading: the file must not have changed since
        let mark = file_mark(path, true);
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
        if let (Some(c), Some(s)) = (curtain.as_mut(), { let r = ctl.lock().rect; shot(path, r[2] - r[0], r[3] - r[1], true) }) {
            c.draw(s);
        } else if let Some(c) = curtain.as_mut() {
            // nothing to show yet: what is there now stays, for example the document before
            let r = ctl.lock().rect;
            let (w, h) = (r[2] - r[0], r[3] - r[1]);
            let _ = SetWindowPos(child, None, r[0], r[1], w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            if let Some(px) = Curtain::pixels(child, w, h) {
                c.draw(Arc::new(Shot { path: PathBuf::new(), file: Default::default(), back: 0, w, h, px }));
                c.known = false;
            }
        }
        let timer = SetTimer(None, 0, 30, None);
        let mut revealed: Option<std::time::Instant> = None;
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
                if let Some(c) = curtain.as_mut() {
                    // first the curtain gets on the screen, then the document under it: shown together, the document was
                    // seen for one frame
                    crate::win::cloak(c.wnd.0, true);
                    c.place(parent, visible.then_some(rect));
                    if visible {
                        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(c.wnd);
                        crate::win::cloak(c.wnd.0, false);
                        crate::win::dwm_flush();
                        crate::win::dwm_flush();
                    }
                }
                if visible {
                    // over the document before: that one is still here and may be narrower
                    let _ = SetWindowPos(child, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                let _ = ShowWindow(child, if visible { SW_SHOWNA } else { SW_HIDE });
                if visible && curtain.is_some() {
                    Curtain::wipe(child, rect[2] - rect[0], rect[3] - rect[1]);
                }
            }
            if revealed.is_some_and(|t| t.elapsed().as_millis() > 150) {
                revealed = None;
                let _ = KillTimer(None, timer);
                let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
                if let (true, Some(file)) = (visible && cut.1.is_empty(), mark) {
                    if let Some(px) = Curtain::pixels(child, w, h) {
                        keep(Shot { path: path.to_path_buf(), file, back: host_colors().0, w, h, px });
                    }
                }
            }
            if let Some(c) = curtain.as_mut() {
                c.place(parent, visible.then_some(rect)); // the window may have been moved
            }
            // an open menu must not be under the curtain
            if visible && curtain.as_mut().is_some_and(|c| !cut.1.is_empty() || c.painted(child, rect)) {
                curtain = None;
                revealed = Some(std::time::Instant::now()); // the timer goes on: the picture is taken a little later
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
    /// It shows a picture of this size: any other size is covered with the plain colour.
    drawn: Option<(i32, i32)>,
    /// The picture is of this very document.
    known: bool,
    said: bool,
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
        Curtain { wnd, drawn: None, known: false, said: false, from: now, last: Vec::new(), same: 0, looked: now }
    }

    /// The curtain with the picture of the document instead of the plain colour (`host_proc` paints it). Not a layered
    /// window, although that is simpler: Word and Excel do not paint under one.
    fn draw(&mut self, s: Arc<Shot>) {
        self.drawn = Some((s.w, s.h));
        self.known = true;
        PICTURE.with(|p| *p.borrow_mut() = Some((self.wnd.0 as isize, s)));
    }

    /// A line in the middle of the curtain: the document takes long.
    unsafe fn say(&self, text: &str, w: i32, h: i32) {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::HiDpi::GetDpiForWindow;
        unsafe {
            let k = GetDpiForWindow(self.wnd).max(96) as i32;
            let px = |v: i32| v * k / 96;
            let dc = GetDC(Some(self.wnd));
            let name = self::w("Segoe UI");
            let font = CreateFontW(-px(15), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, PCWSTR(name.as_ptr()));
            let old = SelectObject(dc, font.into());
            let (bg, fg) = host_colors();
            let mut t: Vec<u16> = text.encode_utf16().collect();
            let mut size = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &t, &mut size);
            let (bw, bh) = (size.cx + px(36), size.cy + px(18));
            let mut r = RECT { left: (w - bw) / 2, top: (h - bh) / 2, right: (w + bw) / 2, bottom: (h + bh) / 2 };
            let br = CreateSolidBrush(COLORREF(bg));
            FillRect(dc, &r, br);
            let _ = DeleteObject(br.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(fg));
            DrawTextW(dc, &mut t, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            ReleaseDC(Some(self.wnd), dc);
        }
    }

    fn header(w: i32, h: i32) -> windows::Win32::Graphics::Gdi::BITMAPINFO {
        use windows::Win32::Graphics::Gdi::*;
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        bi
    }

    /// The document as it is on the screen now; None — something lies over it. The surface of the window is not enough:
    /// it may have been painted only in part, or keep what was there before.
    unsafe fn pixels(child: HWND, w: i32, h: i32) -> Option<Vec<u32>> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::*;
        if w < 32 || h < 32 {
            return None;
        }
        unsafe {
            let mut at = POINT::default();
            let _ = ClientToScreen(child, &mut at);
            let root = GetAncestor(child, GA_ROOT);
            let clear = || (0..=12).all(|i| (0..=12).all(|k| GetAncestor(WindowFromPoint(POINT { x: at.x + 1 + (w - 3) * i / 12, y: at.y + 1 + (h - 3) * k / 12 }), GA_ROOT) == root));
            if !clear() {
                return None;
            }
            let mut px = vec![0u32; (w * h) as usize];
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, bmp.into());
            let _ = BitBlt(dc, 0, 0, w, h, Some(screen), at.x, at.y, SRCCOPY);
            SelectObject(dc, old);
            GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut Self::header(w, h), DIB_RGB_COLORS);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
            (clear() && px.iter().any(|p| *p != px[0])).then_some(px)
        }
    }

    /// Paint the place of the document with the plain colour, the windows inside too: the pixels of the document that was
    /// here before stayed, and it was taken for the new one.
    unsafe fn wipe(child: HWND, w: i32, h: i32) {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            let dc = GetDCEx(Some(child), None, DCX_CACHE);
            let br = CreateSolidBrush(COLORREF(host_colors().0));
            FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, br);
            let _ = DeleteObject(br.into());
            ReleaseDC(Some(child), dc);
            let _ = RedrawWindow(Some(child), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        }
    }

    /// Cover `rect` of the client area of `owner`; None — hide.
    unsafe fn place(&mut self, owner: HWND, rect: Option<[i32; 4]>) {
        unsafe {
            if self.drawn.is_some() && rect.is_some_and(|r| Some((r[2] - r[0], r[3] - r[1])) != self.drawn) {
                // the window has been resized meanwhile
                PICTURE.with(|p| *p.borrow_mut() = None);
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.wnd), None, true);
                self.drawn = None;
            }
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
        if !self.known && !self.said && self.from.elapsed().as_millis() > 200 {
            self.said = true;
            unsafe { self.say(crate::i18n::t("Завантаження…"), rect[2] - rect[0], rect[3] - rect[1]) };
        }
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        let (loading, browser, office) = unsafe { Self::inside(child) };
        if office {
            // Word, Excel and PowerPoint paint by the graphics card, so the surface stays empty, and asking the window makes
            // them paint anew. When they are ready, the page takes them 50–100 ms; under a picture there is no hurry
            return self.from.elapsed().as_millis() > if self.known { 300 } else { 130 };
        }
        // what is drawn by the graphics card (a browser in Markdown and HTML) is not on the surface: ask the window.
        // Only it: the others paint everything anew for that, and Word took a second longer
        let pic = unsafe { Self::picture(child, w, h, browser) };
        // a frame or a scroll bar on an empty window is not a document yet
        let plain = pic.iter().filter(|p| **p != pic[pic.len() / 2 + 7]).count() < 60 || pic.iter().all(|p| *p == pic[0]);
        self.looked = std::time::Instant::now();
        self.same = if !plain && !loading && pic == self.last { self.same + 1 } else { 0 };
        self.last = pic;
        self.same >= 2
    }

    /// What is inside the window: a visible progress bar (the handler is still loading), a browser, a program of
    /// Office.
    unsafe fn inside(child: HWND) -> (bool, bool, bool) {
        unsafe extern "system" fn one(h: HWND, l: LPARAM) -> windows::core::BOOL {
            unsafe {
                let out = &mut *(l.0 as *mut (bool, bool, bool));
                let mut b = [0u16; 128];
                let n = GetClassNameW(h, &mut b).max(0) as usize;
                let c = String::from_utf16_lossy(&b[..n]).to_lowercase();
                out.0 |= c.contains("progress") && IsWindowVisible(h).as_bool();
                out.1 |= c.contains("chrome_");
                out.2 |= ["_ww", "excel", "paneclass", "screenclass", "mdiclass"].iter().any(|p| c.starts_with(p));
            }
            true.into()
        }
        let mut out = (false, false, false);
        unsafe {
            let _ = EnumChildWindows(Some(child), Some(one), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    unsafe fn copy(child: HWND, dc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32, print: bool) {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            if print {
                // PW_CLIENTONLY | PW_RENDERFULLCONTENT
                let _ = windows::Win32::Storage::Xps::PrintWindow(child, dc, windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(3));
            } else {
                // what is painted already, with the windows inside; the curtain is another window and is not in it
                let from = GetDCEx(Some(child), None, DCX_CACHE);
                let _ = BitBlt(dc, 0, 0, w, h, Some(from), 0, 0, SRCCOPY);
                ReleaseDC(Some(child), from);
            }
        }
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
            Self::copy(child, big, w, h, print);
            SetStretchBltMode(small, HALFTONE);
            let _ = StretchBlt(small, 0, 0, Self::W, Self::H, Some(big), 0, 0, w, h, SRCCOPY);
            SelectObject(small, os);
            let mut bi = Self::header(Self::W, Self::H);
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
    fn pictures_of_documents() {
        let p = std::env::temp_dir().join(format!("teka-shot-{}.pdf", std::process::id()));
        std::fs::write(&p, "one").unwrap();
        let back = host_colors().0;
        let make = |path: &Path, w: i32, h: i32| Shot { path: path.to_path_buf(), file: file_mark(path, true).unwrap_or_default(), back, w, h, px: vec![0xFF00_0000; (w * h) as usize] };
        keep(make(&p, 40, 30));
        assert!(shot(&p, 40, 30, true).is_some());
        assert!(shot(&p, 41, 30, true).is_none(), "another size of the window");
        std::fs::write(&p, "changed").unwrap();
        assert!(shot(&p, 40, 30, true).is_none(), "the file has changed");
        // the oldest ones go
        for i in 0..20 {
            keep(make(Path::new(&format!("no-such-{i}")), 2000, 1000));
        }
        let all = SHOTS.lock().unwrap();
        assert!(all.iter().map(|s| s.px.len() * 4).sum::<usize>() <= SHOTS_MAX && all.last().unwrap().path == Path::new("no-such-19"));
        drop(all);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn finds_handlers() {
        crate::win::com_init();
        // .txt has a built-in handler in Windows; .zzz does not
        assert!(handler_clsid(Path::new("a.zzz-nothing")).is_none());
        let _ = handler_clsid(Path::new("a.pdf"));
    }
}
