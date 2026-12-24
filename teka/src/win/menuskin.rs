//! The menus of Windows in the colours of the theme (0.56, issue 17). Windows knows only a grey dark menu and a light
//! one. While such a menu is open, every popup window of this thread is subclassed: Windows paints each part into a
//! picture in memory, its two or three greys are replaced by the colours of the theme, and only then the part comes to
//! the screen. The messages (`WM_UAH…`) are not documented; where they do not come, the menu simply stays as Windows
//! paints it.

use eframe::egui::Color32;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MenuColors {
    pub dark: bool,
    pub back: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub border: Color32,
}

static COLORS: RwLock<Option<MenuColors>> = RwLock::new(None);
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_menu_colors(c: MenuColors) {
    if let Ok(mut w) = COLORS.write() {
        *w = Some(c);
    }
}

/// The switch in the settings of the theme.
pub fn set_menu_skin(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

thread_local! {
    /// The colours of the menu that is open; none — as Windows paints it.
    static USED: Cell<Option<MenuColors>> = const { Cell::new(None) };
    /// The background Windows itself paints under the items (its shade differs between versions).
    static BASE: Cell<[u8; 3]> = const { Cell::new([0; 3]) };
}

/// The menus opened by this thread have the colours of the theme while this lives.
pub struct MenuSkin(HHOOK);

impl MenuSkin {
    pub fn new() -> MenuSkin {
        // without the colours the windows are still hidden until they are painted
        let c = COLORS.read().ok().and_then(|c| *c).filter(|_| ON.load(Ordering::Relaxed) && !high_contrast());
        USED.set(c);
        BASE.set(if c.is_none_or(|c| c.dark) { [44; 3] } else { [249; 3] });
        let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        MenuSkin(unsafe { SetWindowsHookExW(WH_CBT, Some(on_create), std::ptr::null_mut(), thread) })
    }
}

impl Drop for MenuSkin {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { UnhookWindowsHookEx(self.0) };
        }
    }
}

/// People who need the high contrast of Windows keep its own colours.
fn high_contrast() -> bool {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    unsafe {
        let mut h: HIGHCONTRASTW = std::mem::zeroed();
        h.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, h.cbSize, &mut h as *mut _ as *mut c_void, 0) != 0 && h.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

unsafe extern "system" fn on_create(code: i32, wp: usize, lp: isize) -> isize {
    if code == HCBT_CREATEWND as i32 {
        let mut b = [0u16; 16];
        let n = GetClassNameW(wp as _, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&b[..n]) == "#32768" {
            SetWindowSubclass(wp as _, Some(menu_proc), 0x7E4B, 0);
            if let Some(c) = USED.get() {
                // DWMWA_BORDER_COLOR (Windows 11; older ones ignore it)
                let v = c.border.r() as u32 | (c.border.g() as u32) << 8 | (c.border.b() as u32) << 16;
                windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(wp as _, 34, &v as *const u32 as *const c_void, 4);
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

/// What the messages about painting carry.
#[repr(C)]
struct UahMenu {
    menu: *mut c_void,
    dc: HDC,
    flags: u32,
}

/// An item: the usual structure of an owner-drawn one and the menu; Windows paints on the canvas of the second.
#[repr(C)]
struct UahItem {
    item: windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT,
    menu: UahMenu,
}

const WM_UAHDRAWMENU: u32 = 0x91;
const WM_UAHDRAWMENUITEM: u32 = 0x92;
const WM_UAHNCPAINTMENUPOPUP: u32 = 0x95;

unsafe extern "system" fn menu_proc(h: *mut c_void, msg: u32, wp: usize, lp: isize, id: usize, _data: usize) -> isize {
    let colors = || USED.get();
    match msg {
        WM_UAHDRAWMENU if lp != 0 => {
            let m = lp as *mut UahMenu;
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(h, &mut r);
            if let Some(c) = colors() {
                return through(h, &mut [&mut (*m).dc], r, &c, Part::Back, || DefSubclassProc(h, msg, wp, lp));
            }
        }
        WM_UAHDRAWMENUITEM if lp != 0 => {
            let d = lp as *mut UahItem;
            let part = Part::Item { hot: (*d).item.itemState & (ODS_SELECTED | ODS_HOTLIGHT) != 0 };
            if let Some(c) = colors() {
                let r = (*d).item.rcItem;
                return through(h, &mut [&mut (*d).item.hDC, &mut (*d).menu.dc], r, &c, part, || DefSubclassProc(h, msg, wp, lp));
            }
        }
        WM_UAHNCPAINTMENUPOPUP if lp != 0 => {
            let m = lp as *mut UahMenu;
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            let r = RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
            if let Some(c) = colors() {
                return through(h, &mut [&mut (*m).dc], r, &c, Part::Frame, || DefSubclassProc(h, msg, wp, lp));
            }
        }
        // the background comes with the items; erasing it first would show the light brush of the window class
        WM_ERASEBKGND if colors().is_some() => return 1,
        // Windows shows the new window before anything is painted on it, and now and then the screen got one white
        // frame: the window is cloaked until it has its picture
        WM_NCCREATE => {
            #[cfg(debug_assertions)]
            if std::env::var("TEKA_TEST_MENU").as_deref() == Ok("slow-bare") {
                return DefSubclassProc(h, msg, wp, lp);
            }
            super::cloak(h as _, true);
        }
        WM_WINDOWPOSCHANGED if lp != 0 && (*(lp as *const WINDOWPOS)).flags & SWP_SHOWWINDOW != 0 => {
            let res = DefSubclassProc(h, msg, wp, lp);
            // the check of the white frame (`live/menuflash.py`): the painting is late, with the cloak and without it
            #[cfg(debug_assertions)]
            if std::env::var("TEKA_TEST_MENU").is_ok_and(|v| v.starts_with("slow")) {
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            let dc = GetWindowDC(h);
            whole(h, dc, r.right - r.left, r.bottom - r.top, WM_PRINT, PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND);
            ReleaseDC(h, dc);
            GdiFlush();
            super::cloak(h as _, false);
            return res;
        }
        // Windows paints the rows one after another on the screen: here the whole menu comes at once
        WM_PAINT if colors().is_some() => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(h, &mut r);
            let dc = BeginPaint(h, &mut ps);
            whole(h, dc, r.right, r.bottom, WM_PRINTCLIENT, PRF_CLIENT | PRF_ERASEBKGND);
            EndPaint(h, &ps);
            super::cloak(h as _, false);
            return 0;
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(h, Some(menu_proc), id);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// The picture of the menu, made in memory by Windows itself (`msg` — WM_PRINT…), comes to `dc` in one step.
unsafe fn whole(h: *mut c_void, dc: HDC, w: i32, ht: i32, msg: u32, what: i32) {
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, ht);
    if !mem.is_null() && !bmp.is_null() {
        let old = SelectObject(mem, bmp as _);
        DefSubclassProc(h, msg, mem as usize, what as isize);
        BitBlt(dc, 0, 0, w, ht, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
    }
    DeleteObject(bmp as _);
    DeleteDC(mem);
}

const ODS_SELECTED: u32 = 0x1;
const ODS_HOTLIGHT: u32 = 0x40;

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Back,
    Frame,
    Item { hot: bool },
}

/// Let Windows paint one part (`paint`) into memory instead of `dcs`, change the colours, and put the result there.
unsafe fn through(h: *mut c_void, dcs: &mut [&mut HDC], r: RECT, c: &MenuColors, part: Part, paint: impl FnOnce() -> isize) -> isize {
    let (w, ht) = (r.right - r.left, r.bottom - r.top);
    let real = *dcs[0];
    if w <= 0 || ht <= 0 || w > 8192 || ht > 16384 || real.is_null() {
        return paint();
    }
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -ht;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = std::ptr::null_mut();
    let mem = CreateCompatibleDC(real);
    let bmp = CreateDIBSection(real, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if mem.is_null() || bmp.is_null() || bits.is_null() {
        DeleteDC(mem);
        DeleteObject(bmp as _);
        return paint();
    }
    let old = SelectObject(mem, bmp as _);
    let font = SelectObject(mem, GetCurrentObject(real, OBJ_FONT as u32));
    SetBkMode(mem, GetBkMode(real));
    SetTextColor(mem, GetTextColor(real));
    let px = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (w * ht) as usize);
    let base = BASE.get();
    px.fill([base[2], base[1], base[0], 255]);
    SetViewportOrgEx(mem, -r.left, -r.top, std::ptr::null_mut());
    let was: Vec<HDC> = dcs.iter().map(|d| **d).collect();
    dcs.iter_mut().for_each(|d| **d = mem);
    let res = paint();
    dcs.iter_mut().zip(was).for_each(|(d, w)| **d = w);
    GdiFlush();
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(h).max(96) as i32;
    if part == Part::Back {
        BASE.set(most(px).unwrap_or(base));
    }
    recolor(px, w as usize, BASE.get(), c, part, (36 * dpi / 96) as usize);
    if part == Part::Frame {
        // only the frame: the items inside have been painted already
        let mut o = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let (mut cr, mut wr): (RECT, RECT) = std::mem::zeroed();
        ClientToScreen(h, &mut o);
        GetClientRect(h, &mut cr);
        GetWindowRect(h, &mut wr);
        let (x, y) = (o.x - wr.left, o.y - wr.top);
        SetViewportOrgEx(mem, 0, 0, std::ptr::null_mut());
        for (l, t, r, b) in [(0, 0, w, y), (0, y + cr.bottom, w, ht), (0, y, x, y + cr.bottom), (x + cr.right, y, w, y + cr.bottom)] {
            BitBlt(real, l, t, r - l, b - t, mem, l, t, SRCCOPY);
        }
    } else {
        BitBlt(real, r.left, r.top, w, ht, mem, r.left, r.top, SRCCOPY);
    }
    SelectObject(mem, font);
    SelectObject(mem, old);
    DeleteObject(bmp as _);
    DeleteDC(mem);
    res
}

/// The most frequent colour (every third pixel is enough).
fn most(px: &[[u8; 4]]) -> Option<[u8; 3]> {
    let mut m = std::collections::HashMap::new();
    for p in px.iter().step_by(3) {
        *m.entry([p[2], p[1], p[0]]).or_insert(0u32) += 1;
    }
    m.into_iter().max_by_key(|x| x.1).map(|x| x.0)
}

/// Replace the colours of Windows: the background `base`, the row under the pointer (found by its size), the text.
/// Everything between them (smooth edges of letters, lines) keeps its share. In the first `icons` points of a row are
/// pictures: there only what is close to the background changes.
fn recolor(px: &mut [[u8; 4]], w: usize, base: [u8; 3], c: &MenuColors, part: Part, icons: usize) {
    let hot = match part {
        Part::Item { hot: true } => most(px).filter(|h| *h != base && near(*h, base) < 60),
        _ => None,
    };
    let ink = if c.dark { 255.0 } else { 0.0 };
    let rgb = |c: Color32| [c.r() as f32, c.g() as f32, c.b() as f32];
    let (back, hover, text) = (rgb(c.back), rgb(c.hover), rgb(c.text));
    let b: [f32; 3] = base.map(|v| v as f32);
    let hb: [f32; 3] = hot.unwrap_or(base).map(|v| v as f32);
    let hover = if hot.is_some() { hover } else { back };
    let part_of = |v: f32, from: f32, to: f32| if (to - from).abs() < 0.5 { 0.0 } else { ((v - from) / (to - from)).clamp(0.0, 1.0) };
    // most pixels are alike: the last answer is kept
    let mut last = [([0u8; 4], [0u8; 4]); 2];
    let mut have = [false; 2];
    for (i, p) in px.iter_mut().enumerate() {
        let pic = matches!(part, Part::Item { .. }) && i % w < icons;
        let k = pic as usize;
        if have[k] && last[k].0 == *p {
            *p = last[k].1;
            continue;
        }
        // Windows paints the strip of the pictures one shade away from the rest: no seam between them
        let q = [p[2], p[1], p[0]];
        let q = if near(q, base) <= 2 { base } else { q };
        let v = [q[0] as f32, q[1] as f32, q[2] as f32];
        let mut out = [0u8; 3];
        // between the background and the highlighted row (its round corners)
        let along = (0..3).map(|n| part_of(v[n], b[n], hb[n])).sum::<f32>() / 3.0;
        if pic {
            let far = (0..3).map(|n| (v[n] - (b[n] + (hb[n] - b[n]) * along)).abs()).fold(0.0, f32::max);
            let keep = (far / 48.0).min(1.0);
            for n in 0..3 {
                let from = b[n] + (hb[n] - b[n]) * along;
                let to = back[n] + (hover[n] - back[n]) * along;
                out[n] = (v[n] + (to - from) * (1.0 - keep)).round().clamp(0.0, 255.0) as u8;
            }
        } else {
            for n in 0..3 {
                let t = part_of(v[n], hb[n], ink);
                let under = back[n] + (hover[n] - back[n]) * part_of(v[n], b[n], hb[n]);
                out[n] = (under + (text[n] - under) * t).round().clamp(0.0, 255.0) as u8;
            }
        }
        let q = [out[2], out[1], out[0], 255];
        last[k] = (*p, q);
        have[k] = true;
        *p = q;
    }
}

fn near(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3).map(|i| a[i].abs_diff(b[i]) as u32).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLED: MenuColors = MenuColors { dark: true, back: Color32::from_gray(14), hover: Color32::from_gray(40), text: Color32::from_gray(225), border: Color32::from_gray(50) };

    /// The background, the row under the pointer and the letters get the colours of the theme, a picture keeps its own.
    #[test]
    fn colours_are_replaced() {
        let g = |v: u8| [v, v, v, 255];
        let mut px = vec![g(53); 100];
        px[0] = [212, 120, 0, 255]; // a blue picture
        px[1] = g(44);
        px[50] = g(255);
        px[51] = g(44);
        px[52] = g(154);
        recolor(&mut px, 100, [44; 3], &OLED, Part::Item { hot: true }, 36);
        assert_eq!(px[0], [212, 120, 0, 255]);
        assert_eq!(px[1], g(14));
        assert_eq!(px[2], g(40));
        assert_eq!(px[50], g(225));
        assert_eq!(px[51], g(14));
        assert_eq!(px[60], g(40));
        assert!((120..=145).contains(&px[52][0]), "{:?}", px[52]);
    }

    /// The light menu: dark letters on a light background.
    #[test]
    fn light_too() {
        let c = MenuColors { dark: false, back: Color32::from_rgb(255, 235, 240), hover: Color32::from_rgb(250, 210, 220), text: Color32::from_rgb(60, 20, 30), border: Color32::BLACK };
        let mut px = vec![[249, 249, 249, 255]; 100];
        px[70] = [0, 0, 0, 255];
        recolor(&mut px, 100, [249; 3], &c, Part::Item { hot: false }, 36);
        assert_eq!(px[0], [240, 235, 255, 255]);
        assert_eq!(px[99], [240, 235, 255, 255]);
        assert_eq!(px[70], [30, 20, 60, 255]);
    }
}
