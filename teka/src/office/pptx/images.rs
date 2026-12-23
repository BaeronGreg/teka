//! Pictures of a deck: decoded by Windows (WIC), old vector ones (EMF, WMF) are drawn by GDI. They come at the size
//! they are shown in, not at their own: a photo of 24 megapixels on a slide of two is mostly wasted.

use super::color::Rgba;
use super::gfx::Pix;
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::DataExchange::SetWinMetaFileBits;

const MAX_SIDE: u32 = 8192;
/// Pixels of one picture in the file.
const MAX_AREA: u64 = 400_000_000;

/// `scale` tells how many pixels of the screen a point takes and how big the whole picture is in points.
pub fn decode(wic: &IWICImagingFactory, b: &[u8], want: (f64, f64)) -> Option<Pix> {
    let side = |v: f64| if v.is_finite() { (v.ceil() as i64).clamp(1, i64::from(MAX_SIDE)) as u32 } else { MAX_SIDE };
    let want = (side(want.0), side(want.1));
    if b.get(40..44) == Some(b" EMF") {
        return metafile(b, want);
    }
    if b.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) || b.starts_with(&[1, 0, 9, 0]) || b.starts_with(&[2, 0, 9, 0]) {
        return metafile(b, want);
    }
    unsafe {
        let s = wic.CreateStream().ok()?;
        s.InitializeFromMemory(b).ok()?;
        let d = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let f = d.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        f.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_AREA {
            return None;
        }
        let (mut dx, mut dy) = (0.0, 0.0);
        let _ = f.GetResolution(&mut dx, &mut dy);
        let dpi = |d: f64| if d.is_finite() && d > 1.0 { d } else { 96.0 };
        let pt = (f64::from(w) * 72.0 / dpi(dx), f64::from(h) * 72.0 / dpi(dy));
        let (tw, th) = (want.0.min(w).min(MAX_SIDE), want.1.min(h).min(MAX_SIDE));
        let mut src: IWICBitmapSource = f.cast().ok()?;
        if (tw, th) != (w, h) {
            // colours are mixed after they are multiplied by alpha, or the edges of cut-out pictures get dark
            src = convert(wic, &src)?;
            let z = wic.CreateBitmapScaler().ok()?;
            z.Initialize(&src, tw, th, WICBitmapInterpolationModeFant).ok()?;
            src = z.cast().ok()?;
        }
        let src = convert(wic, &src)?;
        let mut data = vec![0u8; tw as usize * th as usize * 4];
        src.CopyPixels(std::ptr::null(), tw * 4, &mut data).ok()?;
        Some(Pix { w: tw, h: th, data, pt })
    }
}

unsafe fn convert(wic: &IWICImagingFactory, s: &IWICBitmapSource) -> Option<IWICBitmapSource> {
    let c = wic.CreateFormatConverter().ok()?;
    c.Initialize(s, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    c.cast().ok()
}

/// GDI knows nothing of transparency: the picture is drawn on white and on black, the difference is the opacity.
fn metafile(b: &[u8], want: (u32, u32)) -> Option<Pix> {
    unsafe {
        let (h, mut pt) = if b.get(40..44) == Some(b" EMF") {
            (SetEnhMetaFileBits(b), (0.0, 0.0))
        } else {
            let placed = b.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]);
            let bits = if placed { b.get(22..)? } else { b };
            let i = |o: usize| b.get(o..o + 2).map_or(0.0, |v| f64::from(i16::from_le_bytes([v[0], v[1]])));
            let mut pt = (0.0, 0.0);
            let mut mfp = METAFILEPICTOF::default();
            if placed {
                let inch = i(14).max(1.0);
                pt = ((i(10) - i(6)).abs() * 72.0 / inch, (i(12) - i(8)).abs() * 72.0 / inch);
                mfp = METAFILEPICTOF { mm: 8, xExt: (pt.0 / 72.0 * 2540.0) as i32, yExt: (pt.1 / 72.0 * 2540.0) as i32, ..mfp };
            }
            (SetWinMetaFileBits(bits, None, if placed { Some(&mfp) } else { None }), pt)
        };
        if h.is_invalid() {
            return None;
        }
        let mut head = ENHMETAHEADER::default();
        GetEnhMetaFileHeader(h, size_of::<ENHMETAHEADER>() as u32, Some(&mut head));
        if pt.0 <= 0.0 {
            let f = head.rclFrame;
            pt = (f64::from(f.right.saturating_sub(f.left)) * 72.0 / 2540.0, f64::from(f.bottom.saturating_sub(f.top)) * 72.0 / 2540.0);
        }
        // small on purpose: the time of a hostile file grows with the area
        let (w, ht) = (want.0.min(3000), want.1.min(3000));
        let white = play(h, w, ht, 255);
        let black = play(h, w, ht, 0);
        let _ = DeleteEnhMetaFile(Some(h));
        let (white, mut black) = (white?, black?);
        for (b, w) in black.chunks_exact_mut(4).zip(white.chunks_exact(4)) {
            let d = (0..3).map(|i| w[i].saturating_sub(b[i])).max().unwrap_or(0);
            b[3] = 255 - d;
            for i in 0..3 {
                b[i] = b[i].min(b[3]);
            }
        }
        Some(Pix { w, h: ht, data: black, pt })
    }
}

type METAFILEPICTOF = windows::Win32::System::DataExchange::METAFILEPICT;

unsafe fn play(h: HENHMETAFILE, w: u32, ht: u32, back: u8) -> Option<Vec<u8>> {
    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return None;
    }
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(ht as i32), biPlanes: 1, biBitCount: 32, ..Default::default() },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let mut out = None;
    if let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        let old = SelectObject(dc, bmp.into());
        let n = w as usize * ht as usize * 4;
        std::ptr::write_bytes(bits.cast::<u8>(), back, n);
        SetStretchBltMode(dc, HALFTONE);
        let _ = PlayEnhMetaFile(dc, h, &RECT { left: 0, top: 0, right: w as i32, bottom: ht as i32 });
        let _ = GdiFlush();
        out = Some(std::slice::from_raw_parts(bits.cast::<u8>(), n).to_vec());
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(dc);
    out
}

/// Changes of colour written inside `blip`.
#[derive(Clone, Debug, PartialEq)]
pub enum Recolor {
    Gray,
    BlackWhite(f32),
    /// Brightness and contrast, −1…1.
    Lum(f32, f32),
    Duo(Rgba, Rgba),
    Change(Rgba, Rgba),
}

pub fn recolor(p: &mut Pix, how: &[Recolor]) {
    for px in p.data.chunks_exact_mut(4) {
        let a = f32::from(px[3]) / 255.0;
        if a == 0.0 {
            continue;
        }
        let f = |v: u8| (f32::from(v) / 255.0 / a).min(1.0);
        let mut c = Rgba { r: f(px[2]), g: f(px[1]), b: f(px[0]), a };
        for h in how {
            let y = c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722;
            c = match h {
                Recolor::Gray => Rgba { r: y, g: y, b: y, a: c.a },
                Recolor::BlackWhite(t) => {
                    let v = if y >= *t { 1.0 } else { 0.0 };
                    Rgba { r: v, g: v, b: v, a: c.a }
                }
                Recolor::Lum(b, k) => {
                    let g = |v: f32| {
                        let v = if *k >= 0.0 { (v - 0.5) / (1.0 - k).max(0.004) + 0.5 } else { (v - 0.5) * (1.0 + k) + 0.5 };
                        (v + b).clamp(0.0, 1.0)
                    };
                    Rgba { r: g(c.r), g: g(c.g), b: g(c.b), a: c.a }
                }
                Recolor::Duo(d, l) => Rgba { a: c.a, ..d.mix(*l, y) },
                Recolor::Change(x, z) => {
                    if (c.r - x.r).abs() < 0.03 && (c.g - x.g).abs() < 0.03 && (c.b - x.b).abs() < 0.03 {
                        Rgba { a: z.a * c.a, ..*z }
                    } else {
                        c
                    }
                }
            };
        }
        let g = |v: f32| (v * c.a * 255.0 + 0.5) as u8;
        px.copy_from_slice(&[g(c.b), g(c.g), g(c.r), (c.a * 255.0 + 0.5) as u8]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    #[test]
    fn old_vector_pictures() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            // 20 × 10 mm, the left half is red
            let dc = CreateEnhMetaFileW(None, None, Some(&RECT { left: 0, top: 0, right: 2000, bottom: 1000 }), None);
            let red = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x0000FF));
            let (w, h) = (GetDeviceCaps(Some(dc), HORZRES) * 20 / GetDeviceCaps(Some(dc), HORZSIZE), GetDeviceCaps(Some(dc), VERTRES) * 10 / GetDeviceCaps(Some(dc), VERTSIZE));
            FillRect(dc, &RECT { left: 0, top: 0, right: w / 2, bottom: h }, red);
            let m = CloseEnhMetaFile(dc);
            let n = GetEnhMetaFileBits(m, None);
            let mut b = vec![0u8; n as usize];
            GetEnhMetaFileBits(m, Some(&mut b));
            let _ = DeleteEnhMetaFile(Some(m));
            let p = decode(&wic, &b, (200.0, 100.0)).unwrap();
            assert_eq!((p.w, p.h), (200, 100));
            let at = |x: usize| &p.data[(50 * 200 + x) * 4..][..4];
            assert_eq!(at(40), [0, 0, 255, 255]);
            assert_eq!(at(160), [0, 0, 0, 0]);
            assert!((p.pt.0 - 56.7).abs() < 1.0, "{:?}", p.pt);
            for cut in [0, 10, 44, 100, b.len() / 2] {
                decode(&wic, &b[..cut], (20.0, 10.0));
            }
        }
    }
}
