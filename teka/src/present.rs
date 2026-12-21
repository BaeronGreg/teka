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

fn output_loop(jobs: Receiver<(usize, Frame)>, ret: Sender<Frame>) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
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
        unsafe { DwmFlush() };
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
