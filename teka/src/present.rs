//! “Compatible window output”: the finished frame goes to the window through GDI, not through the OpenGL driver.
//!
//! OpenGL still draws the frame, but instead of `SwapBuffers` it is read into memory and copied to the window
//! like in ordinary Windows programs. Driver features tied to presenting an OpenGL frame (G-SYNC for windows,
//! forced vsync, overlays, the “present method”) then never touch the window: with some of them it flickers.
//! Copying to the window and waiting for the screen take place in a thread of their own, or a large window
//! would miss every other refresh of a 240 Hz monitor.
//! Decided once, before the first window: once a driver has shown a frame, Windows may ignore GDI output.
//! The hook itself is in the patched eframe (`vendor/eframe/TEKA-PATCH.md`).

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::time::Instant;

use eframe::glow::{self, HasContext};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDCEx, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DCX_CACHE, DCX_CLIPCHILDREN,
    DCX_CLIPSIBLINGS, DIB_RGB_COLORS, HBITMAP, HDC, SRCCOPY,
};

/// A frame in memory, in the layout both OpenGL (rows from the bottom, BGRA) and GDI understand.
struct Frame {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    size: (i32, i32),
}

// SAFETY: a frame belongs to one thread at a time: it travels to the output thread and back through channels
unsafe impl Send for Frame {}

impl Frame {
    fn new(w: i32, h: i32) -> Option<Frame> {
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = h; // positive: the first row is the bottom one, as in OpenGL
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(null_mut());
            SelectObject(dc, bmp as _);
            Some(Frame { dc, bmp, bits: bits as *mut u8, size: (w, h) })
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bmp as _);
        }
    }
}

/// The output thread and the buffers it has given back.
struct Output {
    /// Rendezvous: sending waits until the previous frame is on the screen, like `SwapBuffers` with vsync,
    /// so frames never pile up.
    to: SyncSender<(usize, Frame)>,
    back: Receiver<Frame>,
    spare: Vec<Frame>,
}

impl Output {
    fn start() -> Option<Output> {
        let (to, jobs) = std::sync::mpsc::sync_channel::<(usize, Frame)>(0);
        let (ret, back) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("present".into()).spawn(move || output_loop(jobs, ret)).ok()?;
        Some(Output { to, back, spare: Vec::new() })
    }

    /// A buffer of this size: a returned one or a new one.
    fn buffer(&mut self, size: (i32, i32)) -> Option<Frame> {
        self.spare.extend(self.back.try_iter());
        if let Some(i) = self.spare.iter().position(|f| f.size == size) {
            return Some(self.spare.swap_remove(i));
        }
        // resizing goes through many sizes: keep a few buffers, not all
        if self.spare.len() > 3 {
            self.spare.remove(0);
        }
        Frame::new(size.0, size.1)
    }
}

/// Waits for the refresh of the monitor the window is on; if it lies on several, of the fastest one. `DwmFlush` follows the fastest monitor of the PC:
/// next to a 240 Hz one, a window on a 60 Hz monitor was drawn four times too often.
#[derive(Default)]
struct Screen {
    /// Where the window was when the monitor was chosen.
    place: [i32; 4],
    monitor: isize,
    output: Option<windows::Win32::Graphics::Dxgi::IDXGIOutput>,
    /// Waits in a row that returned at once (the monitor is asleep or gone).
    idle: u32,
}

impl Screen {
    fn wait(&mut self, hwnd: usize) {
        let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd as _, &mut r) };
        let place = [r.left, r.top, r.right, r.bottom];
        if place != self.place {
            self.place = place;
            let m = fastest_monitor(&r);
            if m != self.monitor {
                *self = Screen { place, monitor: m, output: output_of(m), idle: 0 };
            }
        }
        if let Some(o) = self.output.as_ref().filter(|_| self.idle < 3) {
            let t = Instant::now();
            if unsafe { o.WaitForVBlank() }.is_ok() {
                self.idle = if t.elapsed().as_micros() < 100 { self.idle + 1 } else { 0 };
                return;
            }
            self.output = None;
        }
        unsafe { DwmFlush() };
    }
}

/// The monitor with the highest refresh rate among those the rectangle touches (0 — none).
fn fastest_monitor(r: &windows_sys::Win32::Foundation::RECT) -> isize {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS, HMONITOR, MONITORINFOEXW};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, best: LPARAM) -> i32 {
        let best = &mut *(best as *mut (u32, isize));
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let known = GetMonitorInfoW(m, &mut mi as *mut _ as *mut _) != 0 && EnumDisplaySettingsW(mi.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0;
        let hz = if known { dm.dmDisplayFrequency.max(1) } else { 1 };
        if hz > best.0 {
            *best = (hz, m as isize);
        }
        1
    }
    let mut best = (0u32, 0isize);
    // the invisible resize borders reach 7–8 px into the neighbouring monitor of a maximised window
    let inner = RECT { left: r.left + 8, top: r.top + 8, right: r.right - 8, bottom: r.bottom - 8 };
    unsafe { EnumDisplayMonitors(null_mut(), &inner, Some(each), &mut best as *mut _ as isize) };
    best.1
}

/// The DXGI output of a monitor; it may belong to another graphics card.
fn output_of(monitor: isize) -> Option<windows::Win32::Graphics::Dxgi::IDXGIOutput> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        (0..).map_while(|a| factory.EnumAdapters1(a).ok()).find_map(|ad| {
            (0..).map_while(|i| ad.EnumOutputs(i).ok()).find(|o| o.GetDesc().is_ok_and(|d| d.Monitor.0 as isize == monitor))
        })
    }
}

fn output_loop(jobs: Receiver<(usize, Frame)>, ret: Sender<Frame>) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    let mut screen = Screen::default();
    while let Ok((hwnd, f)) = jobs.recv() {
        let t = Instant::now();
        unsafe {
            // not the window's own DC (it belongs to OpenGL and the UI thread); the document preview is a child
            // window and must not be painted over
            let dc = GetDCEx(hwnd as _, null_mut(), DCX_CACHE | DCX_CLIPCHILDREN | DCX_CLIPSIBLINGS);
            if !dc.is_null() {
                BitBlt(dc, 0, 0, f.size.0, f.size.1, f.dc, 0, 0, SRCCOPY);
                ReleaseDC(hwnd as _, dc);
            }
        }
        #[cfg(debug_assertions)]
        stats(t.elapsed(), f.size);
        let _ = t;
        let _ = ret.send(f);
        // SwapBuffers waited for the screen; without it an animation would run at hundreds of frames per second
        screen.wait(hwnd);
    }
}

thread_local! {
    static OUT: RefCell<Option<Output>> = const { RefCell::new(None) };
}

/// Turn the output on; call before the first window is created.
pub fn enable() {
    let _ = eframe::PRESENT_HOOK.set(present);
}

pub fn enabled() -> bool {
    eframe::PRESENT_HOOK.get().is_some()
}

/// Show the frame that is in the back buffer. false — it did not work out, let OpenGL do it.
fn present(gl: &glow::Context, window: &winit::window::Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) else { return false };
    let size = window.inner_size();
    let (w, h_px) = (size.width as i32, size.height as i32);
    if w <= 0 || h_px <= 0 {
        return true;
    }
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        if o.is_none() {
            *o = Output::start();
        }
        let Some(out) = o.as_mut() else { return false };
        let Some(f) = out.buffer((w, h_px)) else { return false };
        unsafe {
            let px = std::slice::from_raw_parts_mut(f.bits, w as usize * h_px as usize * 4);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(0, 0, w, h_px, glow::BGRA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(px)));
        }
        out.to.send((h.hwnd.get() as usize, f)).is_ok()
    })
}

/// Debug: `TEKA_PRESENT_STATS=<file>` — how evenly frames reach the window, every 2 s.
#[cfg(debug_assertions)]
fn stats(blit: std::time::Duration, size: (i32, i32)) {
    struct S {
        since: Instant,
        last: Instant,
        gaps: Vec<f64>,
        blit: f64,
    }
    thread_local!(static ST: RefCell<Option<S>> = const { RefCell::new(None) });
    let Ok(file) = std::env::var("TEKA_PRESENT_STATS") else { return };
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        let x = s.get_or_insert_with(|| S { since: now, last: now, gaps: Vec::new(), blit: 0.0 });
        x.gaps.push(ms(now - x.last));
        x.last = now;
        x.blit += ms(blit);
        if x.since.elapsed().as_secs() >= 2 {
            use std::io::Write;
            let n = x.gaps.len();
            x.gaps.sort_by(f64::total_cmp);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
                let _ = writeln!(
                    f,
                    "{size:?} fps {:.0} gap median {:.2} p95 {:.2} p99 {:.2} max {:.2} blit {:.2} ms",
                    n as f64 / x.since.elapsed().as_secs_f64(),
                    x.gaps[n / 2],
                    x.gaps[n * 95 / 100],
                    x.gaps[n * 99 / 100],
                    x.gaps[n - 1],
                    x.blit / n as f64
                );
            }
            *s = None;
        }
    });
}
