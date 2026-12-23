//! Decoding images through WIC (Windows Imaging Component): JPEG, PNG, GIF, BMP, TIFF, ICO, WebP/HEIC/RAW — if
//! Windows has the codecs. The source is a file or bytes in memory (this is how photos inside archives are opened
//! without extracting to disk). The calling thread must have COM initialised (`win::com_init`).

use std::path::Path;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Extensions Teka opens in its own viewer.
pub const IMAGE_EXT: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "dib", "tif", "tiff", "ico", "webp", "heic", "heif", "hif", "avif", "jxl", "jxr", "wdp", "cur",
    // raw photos: Windows 11 decodes them itself (not X3F: three samples of three do not open)
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "dng", "orf", "rw2", "rwl", "raf", "pef", "srw", "3fr", "iiq", "mrw", "erf", "kdc", "dcr", "mef",
    "svg", "svgz",
    // our own decoders (decoders.rs, 0.30)
    "psd", "psb", "tga", "icb", "vda", "vst", "pbm", "pgm", "ppm", "pnm", "pam", "pcx", "qoi", "hdr", "dds", "icns", "kra", "ora",
];

pub fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| IMAGE_EXT.iter().any(|x| e.eq_ignore_ascii_case(x))) || crate::decoders::ext_for(p).is_some()
}

/// A picture to be opened by the viewer: not a film, even when an external decoder gives its frame.
pub fn is_photo(p: &Path) -> bool {
    is_image(p) && !crate::decoders::is_video(p)
}

/// A decoded image: RGBA (not premultiplied), dimensions after the EXIF rotation.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Dimensions of the original (before downscaling).
    pub orig: (u32, u32),
    /// Number of frames (GIF/TIFF).
    pub frames: u32,
    /// GIF animation: full RGBA frames (of the size width×height) and delays, ms. Empty — a still image.
    pub anim: Vec<(Vec<u8>, u32)>,
}

fn factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn err(e: windows::core::Error) -> String {
    match e.code().0 as u32 {
        0x88982F50 => crate::i18n::t("Формат зображення не підтримується (немає кодека Windows)").into(),
        0x88982F60 | 0x88982F61 | 0x88982F62 => crate::i18n::t("Зображення пошкоджене").into(),
        _ => crate::tr!("Не вдалося відкрити зображення: {}", e.message()),
    }
}

/// EXIF rotation (tag 274): value → WIC transform.
fn orientation(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
    unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else { return WICBitmapTransformRotate0 };
        for q in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let w: Vec<u16> = q.encode_utf16().chain([0]).collect();
            let mut pv = PROPVARIANT::default();
            if reader.GetMetadataByName(PCWSTR(w.as_ptr()), &mut pv).is_ok() {
                let v = pv.Anonymous.Anonymous.Anonymous.uiVal;
                let _ = PropVariantClear(&mut pv);
                // WIC mirrors first and turns after that (5 and 7 were the wrong way round until 0.52)
                return match v {
                    2 => WICBitmapTransformFlipHorizontal,
                    3 => WICBitmapTransformRotate180,
                    4 => WICBitmapTransformFlipVertical,
                    5 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
                    6 => WICBitmapTransformRotate90,
                    7 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
                    8 => WICBitmapTransformRotate270,
                    _ => WICBitmapTransformRotate0,
                };
            }
        }
        WICBitmapTransformRotate0
    }
}

/// The frame's colour profile (ICC: Display P3, Adobe RGB, CMYK…) → sRGB (0.46.22). Without this the pixels were
/// shown “as they are”, and wide-gamut photos (iPhone, cameras in Adobe RGB) had inaccurate colours. None — there is
/// no profile, it is sRGB or the conversion failed (then the pixels stay as before).
unsafe fn to_srgb(f: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, src: &IWICBitmapSource) -> Option<IWICBitmapSource> {
    unsafe {
        let mut n = 0u32;
        frame.GetColorContexts(&mut [], &mut n).ok()?;
        // the JPEG XL decoder says 0 here and gives the profile only when there is a place for it
        n = n.max(1);
        let mut ctx: Vec<Option<IWICColorContext>> = Vec::new();
        for _ in 0..n.min(8) {
            ctx.push(Some(f.CreateColorContext().ok()?));
        }
        frame.GetColorContexts(&mut ctx, &mut n).ok()?;
        let c = ctx.into_iter().flatten().find(|c| c.GetType().ok() == Some(WICColorContextProfile))?;
        // WIC treats asking for the size with an empty buffer as an error but returns the size
        let mut len = 0u32;
        let _ = c.GetProfileBytes(&mut [], &mut len);
        if len > 0 {
            let mut b = vec![0u8; len as usize];
            if c.GetProfileBytes(&mut b, &mut len).is_ok() && is_srgb_profile(&b) {
                return None;
            }
        }
        let dst = f.CreateColorContext().ok()?;
        dst.InitializeFromExifColorSpace(1).ok()?; // 1 — sRGB
        let t = f.CreateColorTransformer().ok()?;
        t.Initialize(src, &c, &dst, &GUID_WICPixelFormat32bppBGRA).ok()?;
        t.cast().ok()
    }
}

/// A profile that describes sRGB (the name in the description tag): nothing to convert.
fn is_srgb_profile(b: &[u8]) -> bool {
    let has = |pat: &[u8]| b.windows(pat.len()).any(|w| w == pat);
    has(b"sRGB") || has(&[0, b's', 0, b'R', 0, b'G', 0, b'B'])
}

/// Is it a progressive JPEG with ordinary colours (three channels)? Reads only the headers.
fn progressive(r: &mut (impl std::io::Read + std::io::Seek)) -> bool {
    let mut b = [0u8; 4];
    if r.read_exact(&mut b[..2]).is_err() || b[..2] != [0xFF, 0xD8] {
        return false;
    }
    loop {
        if r.read_exact(&mut b[..2]).is_err() || b[0] != 0xFF {
            return false;
        }
        // padding before a marker
        while b[1] == 0xFF {
            if r.read_exact(&mut b[1..2]).is_err() {
                return false;
            }
        }
        let marker = b[1];
        if r.read_exact(&mut b[..2]).is_err() {
            return false;
        }
        let len = u16::from_be_bytes([b[0], b[1]]) as i64;
        match marker {
            // SOF2: precision, height, width, channels
            0xC2 => {
                let mut f = [0u8; 6];
                return r.read_exact(&mut f).is_ok() && f[0] == 8 && f[5] == 3;
            }
            // another kind of frame, or the picture itself has begun
            0xC0 | 0xC1 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD9 | 0xDA => return false,
            _ if len < 2 || r.seek_relative(len - 2).is_err() => return false,
            _ => {}
        }
    }
}

/// The pixels of a progressive JPEG as they are in the file: no rotation, no colour profile. `None` — it did not work out,
/// Windows will decode it.
fn progressive_pixels(f: &IWICImagingFactory, data: &[u8], size: (u32, u32)) -> Option<IWICBitmapSource> {
    use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    // a damaged file must not leave the viewer waiting for a picture for ever
    let (px, (w, h)) = std::panic::catch_unwind(|| {
        let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(65_535).set_max_height(65_535);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), o);
        Some((d.decode().ok()?, d.dimensions()?))
    })
    .ok()??;
    if (w as u32, h as u32) != size || px.len() != w * h * 4 {
        return None;
    }
    unsafe { f.CreateBitmapFromMemory(size.0, size.1, &GUID_WICPixelFormat32bppRGBA, size.0 * 4, &px).ok()?.cast().ok() }
}

/// The shared part: the first frame → (rotation) → (downscaling to `max`) → RGBA.
/// `jpeg` — the file, if it is a progressive JPEG; `largest` — of several pictures show the largest
/// (icons: Windows numbers them in an order of its own), otherwise the first.
fn read(f: &IWICImagingFactory, dec: IWICBitmapDecoder, max: Option<u32>, jpeg: Option<&[u8]>, largest: bool) -> Result<Image, String> {
    unsafe {
        let frames = dec.GetFrameCount().unwrap_or(1);
        let area = |i: u32| {
            let (mut w, mut h) = (0u32, 0u32);
            dec.GetFrame(i).and_then(|f| f.GetSize(&mut w, &mut h)).map_or(0, |_| w as u64 * h as u64)
        };
        let first = if largest { (0..frames).rev().max_by_key(|i| area(*i)).unwrap_or(0) } else { 0 };
        let frame = dec.GetFrame(first).map_err(err)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(err)?;
        let orig_wh = (w, h);
        let mut src: IWICBitmapSource = match jpeg.and_then(|d| progressive_pixels(f, d, orig_wh)) {
            Some(s) => s,
            None => frame.cast().map_err(err)?,
        };
        // downscaling before the rotation (the scale does not depend on the orientation)
        let limit = max.unwrap_or(8192);
        if w > limit || h > limit {
            let k = limit as f64 / w.max(h) as f64;
            let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
            let sc = f.CreateBitmapScaler().map_err(err)?;
            sc.Initialize(&src, nw, nh, WICBitmapInterpolationModeFant).map_err(err)?;
            src = sc.cast().map_err(err)?;
            (w, h) = (nw, nh);
        }
        // colours from the photo's profile → sRGB (before the rotation: the conversion is per pixel)
        if let Some(c) = to_srgb(f, &frame, &src) {
            src = c;
        }
        let rot = orientation(&frame);
        let mut orig = orig_wh;
        if rot != WICBitmapTransformRotate0 {
            // First unpack the frame into memory: a 90° rotation right over the JPEG decoder unpacks a source column
            // for every row of the result, that is almost the whole file — a 5184×3456 photo with an EXIF rotation
            // took minutes to “open”, and the viewer seemed hung (0.46.8)
            let mem = f.CreateBitmapFromSource(&src, WICBitmapCacheOnLoad).map_err(err)?;
            src = mem.cast().map_err(err)?;
            let fr = f.CreateBitmapFlipRotator().map_err(err)?;
            fr.Initialize(&src, rot).map_err(err)?;
            src = fr.cast().map_err(err)?;
            src.GetSize(&mut w, &mut h).map_err(err)?;
            if rot.0 & 1 == 1 {
                orig = (orig.1, orig.0);
            }
        }
        let conv = f.CreateFormatConverter().map_err(err)?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(err)?;
        let stride = w * 4;
        let mut rgba = vec![0u8; (stride * h) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut rgba).map_err(err)?;
        Ok(Image { width: w, height: h, rgba, orig, frames, anim: Vec::new() })
    }
}

/// An image from a file. `max` — the greatest side (for thumbnails), None — up to 8192.
pub fn decode_file(path: &Path, max: Option<u32>) -> Result<Image, String> {
    // an external decoder reads the file itself (videos may be big)
    if let Some(d) = crate::decoders::ext_for(path) {
        return crate::decoders::run_ext(&d, path, max);
    }
    if is_svg(path) || is_iiq(path) || crate::decoders::handles(path) || (max.is_none() && is_gif(path)) {
        let data = std::fs::read(path).map_err(|e| crate::model::io_err(&e))?;
        return decode_for(path, &data, max);
    }
    let f = factory().map_err(err)?;
    let icon = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ico") || e.eq_ignore_ascii_case("cur"));
    if icon || std::fs::File::open(path).is_ok_and(|h| progressive(&mut std::io::BufReader::new(h))) {
        if let Ok(data) = std::fs::read(path) {
            return decode_bytes(&data, max);
        }
    }
    let w: Vec<u16> = path.as_os_str().encode_wide_z();
    unsafe {
        let dec = f.CreateDecoderFromFilename(PCWSTR(w.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).map_err(|e| jxl_hint(path, err(e)))?;
        read(&f, dec, max, None, false).map_err(|e| jxl_hint(path, e))
    }
}

/// Phase One: the file looks like a TIFF to Windows, and it gives the small picture inside instead of the photo. The decoder
/// of raw photos has to be asked by name.
fn is_iiq(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("iiq"))
}

fn decode_raw(data: &[u8], max: Option<u32>) -> Result<Image, String> {
    const RAW: windows::core::GUID = windows::core::GUID::from_u128(0xFE99CE60_F19C_433C_A3AE_00ACEFA9CA21); // GUID_ContainerFormatRaw
    let f = factory().map_err(err)?;
    unsafe {
        let s = f.CreateStream().map_err(err)?;
        s.InitializeFromMemory(data).map_err(err)?;
        let dec = f.CreateDecoder(&RAW, std::ptr::null()).map_err(err)?;
        dec.Initialize(&s, WICDecodeMetadataCacheOnDemand).map_err(err)?;
        read(&f, dec, max, None, false)
    }
}

/// JPEG XL: Windows names a decoder even when there is only an empty place for it, and the error says nothing useful.
fn jxl_hint(p: &Path, e: String) -> String {
    if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jxl")) {
        return crate::i18n::t("Для JPEG XL потрібне безкоштовне розширення «JPEG XL Image Extension» з Microsoft Store").into();
    }
    e
}

/// Whether a smaller copy of this file is quick to get: Windows decodes it, one frame. The rest (SVG, GIF, own and
/// external decoders) is always read whole.
pub fn scales(path: &Path) -> bool {
    !(is_svg(path) || is_gif(path) || crate::decoders::handles(path) || crate::decoders::ext_for(path).is_some())
}

/// An image from bytes (e.g. a file inside an archive).
pub fn decode_bytes(data: &[u8], max: Option<u32>) -> Result<Image, String> {
    let mut data = data;
    let icon = crate::formats::ico(data);
    if let Some(Some(png)) = icon {
        data = png;
    }
    let f = factory().map_err(err)?;
    unsafe {
        let s = f.CreateStream().map_err(err)?;
        s.InitializeFromMemory(data).map_err(err)?;
        let dec = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(err)?;
        let jpeg = progressive(&mut std::io::Cursor::new(data)).then_some(data);
        read(&f, dec, max, jpeg, icon.is_some())
    }
}

fn is_svg(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

pub fn is_gif(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"))
}

/// Bytes with regard to the type (SVG — resvg, a full-size GIF — with animation, the rest — WIC).
pub fn decode_for(path: &Path, data: &[u8], max: Option<u32>) -> Result<Image, String> {
    if is_svg(path) {
        return decode_svg(data, max.unwrap_or(2048));
    }
    if crate::decoders::handles(path) {
        return crate::decoders::decode(path, data, max);
    }
    if let Some(d) = crate::decoders::ext_for(path) {
        return crate::decoders::run_ext_bytes(&d, path, data, max);
    }
    if max.is_none() && is_gif(path) {
        if let Some(a) = decode_gif_anim(data) {
            return Ok(a);
        }
    }
    if is_iiq(path) {
        if let Ok(i) = decode_raw(data, max) {
            return Ok(i);
        }
    }
    decode_bytes(data, max).map_err(|e| jxl_hint(path, e))
}

/// SVG through resvg; the greatest side is `max` (smaller drawings are enlarged to 512).
pub fn decode_svg(data: &[u8], max: u32) -> Result<Image, String> {
    use resvg::{tiny_skia, usvg};
    use std::sync::{Arc, OnceLock};
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone();
    let mut opt = usvg::Options { fontdb: fonts, ..Default::default() };
    // a drawing may name other files; one on `\\\\server` would sign in there with the account of the user. Only pictures inside
    // the drawing itself are shown
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(data, &opt).map_err(|e| format!("SVG: {e}"))?;
    let sz = tree.size();
    let (sw, sh) = (sz.width().max(1.0), sz.height().max(1.0));
    let target = (max as f32).min(sw.max(sh).max(512.0));
    let k = target / sw.max(sh);
    let (w, h) = (((sw * k).round() as u32).max(1), ((sh * k).round() as u32).max(1));
    let mut pm = tiny_skia::Pixmap::new(w, h).ok_or(crate::i18n::t("SVG: завеликий розмір"))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    // tiny-skia gives premultiplied colours; convert them to ordinary ones
    let mut rgba = pm.take();
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(Image { width: w, height: h, rgba, orig: (sw.round() as u32, sh.round() as u32), frames: 1, anim: Vec::new() })
}

/// A number from WIC metadata (UI1/UI2/UI4).
fn meta_u32(r: &IWICMetadataQueryReader, name: &str) -> Option<u32> {
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToUInt32, PROPVARIANT};
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe {
        let mut pv = PROPVARIANT::default();
        r.GetMetadataByName(PCWSTR(w.as_ptr()), &mut pv).ok()?;
        let v = PropVariantToUInt32(&pv).ok();
        let _ = PropVariantClear(&mut pv);
        v
    }
}

/// An animated GIF with all its frames. None — a single frame or not a GIF. Limits: 600 frames and ~400 MB.
fn decode_gif_anim(data: &[u8]) -> Option<Image> {
    let mut out: Vec<(Vec<u8>, u32)> = Vec::new();
    let mut size = (0, 0);
    let n = gif_frames(data, false, |px, s, delay| {
        size = s;
        out.push((px.to_vec(), delay));
        out.len() < 600 && (out.len() + 1) * px.len() <= 400 << 20
    })?;
    let first = out.first()?.0.clone();
    Some(Image { width: size.0, height: size.1, rgba: first, orig: size, frames: n, anim: out })
}

/// Composes the frames of a GIF on a canvas (offsets, transparency, disposal methods) and gives them one by one: RGBA, the
/// size, the delay in ms. It goes on while `give` says so, with `again` from the beginning each time. None — a still picture.
pub fn gif_frames(data: &[u8], again: bool, mut give: impl FnMut(&[u8], (u32, u32), u32) -> bool) -> Option<u32> {
    let f = factory().ok()?;
    unsafe {
        let s = f.CreateStream().ok()?;
        s.InitializeFromMemory(data).ok()?;
        let dec = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let n = dec.GetFrameCount().ok()?;
        if n < 2 {
            return None;
        }
        let gm = dec.GetMetadataQueryReader().ok()?;
        let cw = meta_u32(&gm, "/logscrdesc/Width")?.max(1);
        let ch = meta_u32(&gm, "/logscrdesc/Height")?.max(1);
        if cw as u64 * ch as u64 > 16_000_000 {
            return None;
        }
        let frame_bytes = (cw * ch * 4) as usize;
        let mut canvas = vec![0u8; frame_bytes];
        for i in (0..n).cycle().take(if again { usize::MAX } else { n as usize }) {
            if i == 0 {
                canvas.fill(0);
            }
            // (a damaged file: what has been shown stays)
            let Ok(fr) = dec.GetFrame(i) else { break };
            let fm = fr.GetMetadataQueryReader().ok();
            let get = |k: &str| fm.as_ref().and_then(|m| meta_u32(m, k)).unwrap_or(0);
            let (left, top) = (get("/imgdesc/Left"), get("/imgdesc/Top"));
            let delay = match get("/grctlext/Delay") * 10 {
                d if d < 20 => 100, // as in browsers
                d => d,
            };
            let disposal = get("/grctlext/Disposal");
            let (mut fw, mut fh) = (0u32, 0u32);
            fr.GetSize(&mut fw, &mut fh).ok()?;
            if fw as u64 * fh as u64 > 16_000_000 {
                break;
            }
            let conv = f.CreateFormatConverter().ok()?;
            conv.Initialize(&fr, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let mut px = vec![0u8; (fw * fh * 4) as usize];
            conv.CopyPixels(std::ptr::null(), fw * 4, &mut px).ok()?;
            let before = (disposal == 3).then(|| canvas.clone());
            for y in 0..fh {
                let cy = top.saturating_add(y);
                if cy >= ch {
                    break;
                }
                for x in 0..fw {
                    let cx = left.saturating_add(x);
                    if cx >= cw {
                        break;
                    }
                    let si = ((y * fw + x) * 4) as usize;
                    if px[si + 3] > 0 {
                        let di = ((cy * cw + cx) * 4) as usize;
                        canvas[di..di + 4].copy_from_slice(&px[si..si + 4]);
                    }
                }
            }
            if !give(&canvas, (cw, ch), delay) {
                break;
            }
            match disposal {
                2 => {
                    for y in top..top.saturating_add(fh).min(ch) {
                        for x in left..left.saturating_add(fw).min(cw) {
                            let di = ((y * cw + x) * 4) as usize;
                            canvas[di..di + 4].fill(0);
                        }
                    }
                }
                3 => canvas = before.unwrap(),
                _ => {}
            }
        }
        Some(n)
    }
}

/// Parameters of converting images.
#[derive(Clone)]
pub struct ConvOpts {
    /// 0 — JPEG, 1 — PNG, 2 — BMP, 3 — TIFF.
    pub fmt: u8,
    /// JPEG quality, 1–100.
    pub quality: u32,
    /// The greatest side, pixels (0 — unchanged).
    pub max_side: u32,
    /// Scale, % (100 — unchanged); used if `max_side` = 0.
    pub percent: u32,
    /// An additional rotation by 90° (0–3) after the automatic EXIF rotation.
    pub rotate: u8,
    /// Folder for the results (None — next to the original).
    pub dest: Option<std::path::PathBuf>,
    /// An addition to the name, e.g. “-small”.
    pub suffix: String,
}

pub const CONV_EXT: [&str; 4] = ["jpg", "png", "bmp", "tif"];

/// Convert one image; returns the path of the result.
pub fn convert(src: &Path, o: &ConvOpts) -> Result<std::path::PathBuf, String> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
    use windows::Win32::System::Variant::{VARIANT, VT_R4};
    let f = factory().map_err(err)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = o.dest.clone().or_else(|| src.parent().map(Path::to_path_buf)).unwrap_or_default();
    let ext = CONV_EXT[o.fmt.min(3) as usize];
    let mut out = dir.join(format!("{stem}{}.{ext}", o.suffix));
    if out == src || out.exists() {
        let mut n = 2;
        while out.exists() || out == src {
            out = dir.join(format!("{stem}{} ({n}).{ext}", o.suffix));
            n += 1;
        }
    }
    unsafe {
        let w: Vec<u16> = src.as_os_str().encode_wide_z();
        let dec = f.CreateDecoderFromFilename(PCWSTR(w.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).map_err(err)?;
        let frame = dec.GetFrame(0).map_err(err)?;
        let (mut sw, mut sh) = (0u32, 0u32);
        frame.GetSize(&mut sw, &mut sh).map_err(err)?;
        let mut srcb: IWICBitmapSource = frame.cast().map_err(err)?;
        // size
        let k = if o.max_side > 0 && sw.max(sh) > o.max_side {
            o.max_side as f64 / sw.max(sh) as f64
        } else if o.max_side == 0 && o.percent > 0 && o.percent != 100 {
            o.percent as f64 / 100.0
        } else {
            1.0
        };
        if (k - 1.0).abs() > 1e-6 {
            let (nw, nh) = (((sw as f64 * k).round() as u32).max(1), ((sh as f64 * k).round() as u32).max(1));
            let sc = f.CreateBitmapScaler().map_err(err)?;
            sc.Initialize(&srcb, nw, nh, WICBitmapInterpolationModeFant).map_err(err)?;
            srcb = sc.cast().map_err(err)?;
        }
        // the copy gets no profile: without this wide-gamut photos (iPhone) came out pale (until 0.52)
        if let Some(c) = to_srgb(&f, &frame, &srcb) {
            srcb = c;
        }
        // rotation: EXIF + the additional one
        let exif = orientation(&frame);
        let extra = [WICBitmapTransformRotate0, WICBitmapTransformRotate90, WICBitmapTransformRotate180, WICBitmapTransformRotate270][(o.rotate % 4) as usize];
        for t in [exif, extra] {
            if t != WICBitmapTransformRotate0 {
                // through memory: see `read`
                srcb = f.CreateBitmapFromSource(&srcb, WICBitmapCacheOnLoad).map_err(err)?.cast().map_err(err)?;
                let fr = f.CreateBitmapFlipRotator().map_err(err)?;
                fr.Initialize(&srcb, t).map_err(err)?;
                srcb = fr.cast().map_err(err)?;
            }
        }
        // pixel format for the encoder
        let pf = if o.fmt == 1 || o.fmt == 3 { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
        let conv = f.CreateFormatConverter().map_err(err)?;
        conv.Initialize(&srcb, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(err)?;
        let (mut w2, mut h2) = (0u32, 0u32);
        conv.GetSize(&mut w2, &mut h2).map_err(err)?;
        // encoding
        let container = [GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_ContainerFormatBmp, GUID_ContainerFormatTiff][o.fmt.min(3) as usize];
        let enc = f.CreateEncoder(&container, std::ptr::null()).map_err(err)?;
        let stream = f.CreateStream().map_err(err)?;
        let ow: Vec<u16> = out.as_os_str().encode_wide_z();
        stream.InitializeFromFilename(PCWSTR(ow.as_ptr()), 0x4000_0000).map_err(err)?; // GENERIC_WRITE
        let res: Result<(), String> = (|| {
            enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(err)?;
            let mut fe: Option<IWICBitmapFrameEncode> = None;
            let mut bag = None;
            enc.CreateNewFrame(&mut fe, &mut bag).map_err(err)?;
            let fe = fe.ok_or(crate::i18n::t("WIC: немає кадру"))?;
            if let (Some(bag), 0) = (&bag, o.fmt) {
                let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain([0]).collect();
                let pb = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_mut_ptr()), ..Default::default() };
                let mut v = VARIANT::default();
                (*v.Anonymous.Anonymous).vt = VT_R4;
                (*v.Anonymous.Anonymous).Anonymous.fltVal = (o.quality.clamp(1, 100) as f32) / 100.0;
                let _ = bag.Write(1, &pb, &v);
            }
            fe.Initialize(bag.as_ref()).map_err(err)?;
            fe.SetSize(w2, h2).map_err(err)?;
            let mut pf2 = pf;
            fe.SetPixelFormat(&mut pf2).map_err(err)?;
            fe.WriteSource(&conv, std::ptr::null()).map_err(err)?;
            fe.Commit().map_err(err)?;
            enc.Commit().map_err(err)?;
            Ok(())
        })();
        drop(stream);
        if let Err(e) = res {
            let _ = std::fs::remove_file(&out);
            return Err(crate::tr!("«{}»: {}", src.display(), e));
        }
    }
    Ok(out)
}

/// Rotate (by 90°·`rot` clockwise), mirror and crop RGBA in the same way as the viewer shows it.
/// `crop` — (x, y, width, height) in pixels of the already rotated image. Returns (width, height, RGBA).
pub fn transform_crop(w: u32, h: u32, rgba: &[u8], rot: u8, flip_h: bool, flip_v: bool, crop: Option<(u32, u32, u32, u32)>) -> (u32, u32, Vec<u8>) {
    let (dw, dh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    let (cx, cy, cw, ch) = match crop {
        Some((x, y, cw, ch)) => {
            let (x, y) = (x.min(dw.saturating_sub(1)), y.min(dh.saturating_sub(1)));
            (x, y, cw.clamp(1, dw - x), ch.clamp(1, dh - y))
        }
        None => (0, 0, dw, dh),
    };
    // corners of the shown image TL, TR, BR, BL → texture coordinates (as in `ImgView::canvas`)
    let mut uv = [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    for u in &mut uv {
        if flip_h {
            u.0 = 1.0 - u.0;
        }
        if flip_v {
            u.1 = 1.0 - u.1;
        }
    }
    let c = |i: usize| uv[(i + 4 - (rot as usize % 4)) % 4];
    let (c0, c1, c2, c3) = (c(0), c(1), c(2), c(3));
    let mut out = vec![0u8; (cw * ch * 4) as usize];
    for y in 0..ch {
        let t = ((cy + y) as f32 + 0.5) / dh as f32;
        for x in 0..cw {
            let s = ((cx + x) as f32 + 0.5) / dw as f32;
            let (a, b, cc, d) = ((1.0 - s) * (1.0 - t), s * (1.0 - t), s * t, (1.0 - s) * t);
            let u = a * c0.0 + b * c1.0 + cc * c2.0 + d * c3.0;
            let v = a * c0.1 + b * c1.1 + cc * c2.1 + d * c3.1;
            let sx = ((u * w as f32) as u32).min(w - 1);
            let sy = ((v * h as f32) as u32).min(h - 1);
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((y * cw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (cw, ch, out)
}

/// Encoder format by the extension (0 — JPEG, 1 — PNG, 2 — BMP, 3 — TIFF); None — writing is not supported.
pub fn save_fmt(ext: &str) -> Option<u8> {
    match ext.to_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => Some(0),
        "png" => Some(1),
        "bmp" | "dib" => Some(2),
        "tif" | "tiff" => Some(3),
        _ => None,
    }
}

/// Write RGBA into a file (the format follows the extension of `out`, JPEG with quality 92).
pub fn save_rgba(w: u32, h: u32, rgba: &[u8], out: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
    use windows::Win32::System::Variant::{VARIANT, VT_R4};
    let fmt = out.extension().and_then(|e| save_fmt(&e.to_string_lossy())).ok_or(crate::i18n::t("Цей формат не підтримується для запису"))?;
    let f = factory().map_err(err)?;
    unsafe {
        let bmp = f.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppRGBA, w * 4, rgba).map_err(err)?;
        let pf = if fmt == 1 || fmt == 3 { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
        let conv = f.CreateFormatConverter().map_err(err)?;
        conv.Initialize(&bmp, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(err)?;
        let container = [GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_ContainerFormatBmp, GUID_ContainerFormatTiff][fmt as usize];
        let enc = f.CreateEncoder(&container, std::ptr::null()).map_err(err)?;
        let stream = f.CreateStream().map_err(err)?;
        let ow: Vec<u16> = out.as_os_str().encode_wide_z();
        stream.InitializeFromFilename(PCWSTR(ow.as_ptr()), 0x4000_0000).map_err(err)?;
        let res: Result<(), String> = (|| {
            enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(err)?;
            let mut fe: Option<IWICBitmapFrameEncode> = None;
            let mut bag = None;
            enc.CreateNewFrame(&mut fe, &mut bag).map_err(err)?;
            let fe = fe.ok_or(crate::i18n::t("WIC: немає кадру"))?;
            if let (Some(bag), 0) = (&bag, fmt) {
                let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain([0]).collect();
                let pb = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_mut_ptr()), ..Default::default() };
                let mut v = VARIANT::default();
                (*v.Anonymous.Anonymous).vt = VT_R4;
                (*v.Anonymous.Anonymous).Anonymous.fltVal = 0.92;
                let _ = bag.Write(1, &pb, &v);
            }
            fe.Initialize(bag.as_ref()).map_err(err)?;
            fe.SetSize(w, h).map_err(err)?;
            let mut pf2 = pf;
            fe.SetPixelFormat(&mut pf2).map_err(err)?;
            fe.WriteSource(&conv, std::ptr::null()).map_err(err)?;
            fe.Commit().map_err(err)?;
            enc.Commit().map_err(err)?;
            Ok(())
        })();
        drop(stream);
        if let Err(e) = res {
            let _ = std::fs::remove_file(out);
            return Err(e);
        }
    }
    Ok(())
}

trait WideZ {
    fn encode_wide_z(&self) -> Vec<u16>;
}
impl WideZ for std::ffi::OsStr {
    fn encode_wide_z(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain([0]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Progressive JPEGs go through another decoder than the rest: the picture must stay the one Windows gives — colours,
    /// rotation, size, also when made smaller.
    #[test]
    fn progressive_like_windows() {
        crate::win::com_init();
        let f = factory().unwrap();
        let windows = |d: &[u8], max| unsafe {
            let s = f.CreateStream().unwrap();
            s.InitializeFromMemory(d).unwrap();
            read(&f, f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap(), max, None, false).unwrap()
        };
        let all: [(&str, &[u8], bool); 6] = [
            ("4:4:4", include_bytes!("../assets/test/prog444.jpg"), true),
            ("4:2:0, rotated, odd size", include_bytes!("../assets/test/prog420rot.jpg"), true),
            ("4:2:2, odd size", include_bytes!("../assets/test/prog422.jpg"), true),
            ("grey", include_bytes!("../assets/test/proggray.jpg"), false),
            ("CMYK", include_bytes!("../assets/test/progcmyk.jpg"), false),
            ("not progressive", include_bytes!("../assets/test/base.jpg"), false),
        ];
        for (name, d, own) in all {
            assert_eq!(progressive(&mut std::io::Cursor::new(d)), own, "{name}");
            if own {
                assert!(progressive_pixels(&f, d, unsafe {
                    let s = f.CreateStream().unwrap();
                    s.InitializeFromMemory(d).unwrap();
                    let (mut w, mut h) = (0, 0);
                    f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap().GetFrame(0).unwrap().GetSize(&mut w, &mut h).unwrap();
                    (w, h)
                }).is_some(), "{name}: the other decoder gave nothing");
            }
            for max in [None, Some(40)] {
                let (a, b) = (decode_bytes(d, max).unwrap(), windows(d, max));
                assert_eq!((a.width, a.height, a.orig), (b.width, b.height, b.orig), "{name}");
                let diff: Vec<u32> = a.rgba.iter().zip(&b.rgba).map(|(x, y)| x.abs_diff(*y) as u32).collect();
                let mean = diff.iter().sum::<u32>() as f64 / diff.len() as f64;
                println!("{name} {max:?}: mean {mean:.2}, greatest {}", diff.iter().max().unwrap());
                // smaller: Windows may halve the picture already while decoding, which is rougher
                assert!(mean < if max.is_some() { 8.0 } else { 1.0 }, "{name} {max:?}: mean difference {mean}");
            }
            // cut off in the middle: a picture or an error, but no panic
            let _ = decode_bytes(&d[..d.len() / 2], None);
        }
    }

    /// Which files of a folder open, and the decoders of this Windows: `TEKA_PHOTOS=<folder> cargo test formats_here -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn formats_here() {
        crate::win::com_init();
        let mut files: Vec<_> = std::fs::read_dir(std::env::var("TEKA_PHOTOS").unwrap()).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for p in files {
            // small copies to look at: `TEKA_PHOTOS_OUT=<folder>`
            if let (Ok(o), Ok(i)) = (std::env::var("TEKA_PHOTOS_OUT"), decode_file(&p, Some(300))) {
                let mut b = format!("P6 {} {} 255\n", i.width, i.height).into_bytes();
                b.extend(i.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]));
                std::fs::write(Path::new(&o).join(p.file_name().unwrap()).with_extension(p.extension().unwrap().to_string_lossy().into_owned() + ".ppm"), b).unwrap();
            }
            let r = decode_file(&p, Some(2560)).map(|i| format!("{}x{}", i.width, i.height)).unwrap_or_else(|e| format!("NO: {e}"));
            println!("{:<12} in the list: {:<5} decoded: {r}", p.file_name().unwrap().to_string_lossy(), is_image(&p));
        }
        unsafe {
            let e = factory().unwrap().CreateComponentEnumerator(WICDecoder.0 as u32, WICComponentEnumerateDefault.0 as u32).unwrap();
            loop {
                let mut it = [None];
                let mut n = 0;
                if e.Next(&mut it, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                let Some(d) = it[0].take().and_then(|u: windows::core::IUnknown| u.cast::<IWICBitmapDecoderInfo>().ok()) else { continue };
                let text = |f: &dyn Fn(&mut [u16], &mut u32) -> windows::core::Result<()>| {
                    let mut b = vec![0u16; 1024];
                    let mut n = 0;
                    let _ = f(&mut b, &mut n);
                    String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1).min(1024)])
                };
                println!("codec {}: {}", text(&|b, n| d.GetFriendlyName(b, n)), text(&|b, n| d.GetFileExtensions(b, n)));
            }
        }
    }

    /// Where the time of a photo goes: `TEKA_PHOTOS=<folder> cargo test --release photo_steps -- --ignored --nocapture`.
    /// The median of 5 runs, ms; the names of the files are not printed.
    #[test]
    #[ignore]
    fn photo_steps() {
        crate::win::com_init();
        let ms = |f: &mut dyn FnMut()| {
            let mut v: Vec<f64> = (0..5).map(|_| { let t = std::time::Instant::now(); f(); t.elapsed().as_secs_f64() * 1000.0 }).collect();
            v.sort_by(f64::total_cmp);
            v[2]
        };
        let mut files: Vec<_> = std::fs::read_dir(std::env::var("TEKA_PHOTOS").unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| is_image(p)).collect();
        files.sort();
        println!("{:<5}{:>12}{:>7}{:>7} |{:>7}{:>9}{:>9} |{:>8}{:>8}{:>8}{:>8} | closest", "type", "pixels", "MB", "icc", "read", "to 2560", "whole", "native", "+scale", "+colour", "+rgba");
        for p in files {
            let data = std::fs::read(&p).unwrap();
            let f = factory().unwrap();
            let open = || unsafe {
                let s = f.CreateStream().unwrap();
                s.InitializeFromMemory(&data).unwrap();
                f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap().GetFrame(0).unwrap()
            };
            let pull = |s: &IWICBitmapSource| unsafe {
                let (mut w, mut h) = (0, 0);
                s.GetSize(&mut w, &mut h).unwrap();
                let info: IWICPixelFormatInfo = f.CreateComponentInfo(&s.GetPixelFormat().unwrap()).unwrap().cast().unwrap();
                let stride = (w * info.GetBitsPerPixel().unwrap()).div_ceil(8);
                let mut b = vec![0u8; (stride * h) as usize];
                s.CopyPixels(std::ptr::null(), stride, &mut b).unwrap();
                std::hint::black_box(b);
            };
            let (mut w, mut h) = (0u32, 0u32);
            unsafe { open().GetSize(&mut w, &mut h).unwrap() };
            let k = (2560.0 / w.max(h) as f64).min(1.0);
            let (nw, nh) = ((w as f64 * k).round() as u32, (h as f64 * k).round() as u32);
            let scaled = |fr: &IWICBitmapFrameDecode| unsafe {
                let sc = f.CreateBitmapScaler().unwrap();
                sc.Initialize(fr, nw, nh, WICBitmapInterpolationModeFant).unwrap();
                sc.cast::<IWICBitmapSource>().unwrap()
            };
            let read = ms(&mut || { std::hint::black_box(std::fs::read(&p).unwrap()); });
            let small = ms(&mut || { std::hint::black_box(decode_file(&p, Some(2560)).unwrap()); });
            let whole = ms(&mut || { std::hint::black_box(decode_file(&p, None).unwrap()); });
            let native = ms(&mut || pull(&open().cast().unwrap()));
            let scale = ms(&mut || pull(&scaled(&open())));
            let icc = unsafe { let fr = open(); let s: IWICBitmapSource = fr.cast().unwrap(); to_srgb(&f, &fr, &s).is_some() };
            let colour = ms(&mut || { let fr = open(); let s = scaled(&fr); pull(&unsafe { to_srgb(&f, &fr, &s) }.unwrap_or(s)) });
            let rgba = ms(&mut || unsafe {
                let fr = open();
                let s = scaled(&fr);
                let s = to_srgb(&f, &fr, &s).unwrap_or(s);
                let conv = f.CreateFormatConverter().unwrap();
                conv.Initialize(&s, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
                pull(&conv.cast().unwrap());
            });
            // what the decoder itself can give at this size
            let closest = unsafe {
                open().cast::<IWICBitmapSourceTransform>().ok().and_then(|t| { let (mut a, mut b) = (nw, nh); t.GetClosestSize(&mut a, &mut b).ok().map(|_| format!("{a}x{b}")) }).unwrap_or("-".into())
            };
            println!("{:<5}{:>12}{:>7.1}{:>7} |{read:>7.1}{small:>9.1}{whole:>9.1} |{native:>8.1}{scale:>8.1}{colour:>8.1}{rgba:>8.1} | {closest}", p.extension().unwrap().to_string_lossy(), format!("{w}x{h}"), data.len() as f64 / 1e6, if icc { "yes" } else { "-" });
        }
    }

    /// The simplest ICC v2 profile (RGB, a monitor): the primaries of sRGB but a linear curve (gamma 1.0).
    fn linear_icc() -> Vec<u8> {
        fn s15(v: f64) -> [u8; 4] {
            ((v * 65536.0).round() as i32).to_be_bytes()
        }
        fn xyz(x: f64, y: f64, z: f64) -> Vec<u8> {
            [b"XYZ ".as_slice(), &[0; 4], &s15(x), &s15(y), &s15(z)].concat()
        }
        let mut desc = [b"desc".as_slice(), &[0; 4], &12u32.to_be_bytes(), b"Linear test\0"].concat();
        desc.extend_from_slice(&[0; 4 + 4 + 2 + 1 + 67]);
        let curv = [b"curv".as_slice(), &[0; 4], &0u32.to_be_bytes()].concat(); // 0 points — a straight line
        let text = [b"text".as_slice(), &[0; 4], b"none\0"].concat();
        let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"desc", desc),
            (b"wtpt", xyz(0.9642, 1.0, 0.8249)),
            (b"rXYZ", xyz(0.4361, 0.2225, 0.0139)),
            (b"gXYZ", xyz(0.3851, 0.7169, 0.0971)),
            (b"bXYZ", xyz(0.1431, 0.0606, 0.7141)),
            (b"rTRC", curv.clone()),
            (b"gTRC", curv.clone()),
            (b"bTRC", curv),
            (b"cprt", text),
        ];
        let mut off = 128 + 4 + 12 * tags.len();
        let (mut table, mut data) = (Vec::new(), Vec::new());
        table.extend_from_slice(&(tags.len() as u32).to_be_bytes());
        for (sig, body) in &tags {
            table.extend_from_slice(*sig);
            table.extend_from_slice(&(off as u32).to_be_bytes());
            table.extend_from_slice(&(body.len() as u32).to_be_bytes());
            let mut b = body.clone();
            while b.len() % 4 != 0 {
                b.push(0);
            }
            off += b.len();
            data.extend(b);
        }
        let total = 128 + table.len() + data.len();
        let mut h = vec![0u8; 128];
        h[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        h[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
        h[12..16].copy_from_slice(b"mntr");
        h[16..20].copy_from_slice(b"RGB ");
        h[20..24].copy_from_slice(b"XYZ ");
        h[36..40].copy_from_slice(b"acsp");
        h[68..72].copy_from_slice(&s15(0.9642));
        h[72..76].copy_from_slice(&s15(1.0));
        h[76..80].copy_from_slice(&s15(0.8249));
        [h, table, data].concat()
    }

    /// `TEKA_IMG=<photo with a rotation>`: how long a conversion takes.
    #[test]
    #[ignore]
    fn convert_time() {
        crate::win::com_init();
        let o = ConvOpts { fmt: 0, quality: 90, max_side: 0, percent: 100, rotate: 0, dest: Some(std::env::temp_dir()), suffix: "-ct".into() };
        let t = std::time::Instant::now();
        let out = convert(Path::new(&std::env::var("TEKA_IMG").unwrap()), &o).unwrap();
        println!("converted in {:?}", t.elapsed());
        let _ = std::fs::remove_file(out);
    }

    /// All eight values of the rotation tag, on a small TIFF of 3×2 pixels.
    #[test]
    fn all_rotations() {
        crate::win::com_init();
        let (w, h) = (3usize, 2usize);
        let px = |x: usize, y: usize| [(40 + x * 90) as u8, (60 + y * 150) as u8, 200u8];
        for o in 1..=8u16 {
            let mut t: Vec<u8> = b"II*\0".to_vec();
            t.extend(26u32.to_le_bytes()); // the directory: after 18 bytes of pixels
            (0..h).for_each(|y| (0..w).for_each(|x| t.extend(px(x, y))));
            let tags: [(u16, u16, u32, u32); 10] = [(256, 3, 1, w as u32), (257, 3, 1, h as u32), (258, 3, 1, 8), (259, 3, 1, 1), (262, 3, 1, 2), (273, 4, 1, 8), (274, 3, 1, o as u32), (277, 3, 1, 3), (278, 3, 1, h as u32), (279, 4, 1, 18)];
            t.extend((tags.len() as u16).to_le_bytes());
            for (a, b, n, v) in tags {
                t.extend(a.to_le_bytes());
                t.extend(b.to_le_bytes());
                t.extend(n.to_le_bytes());
                t.extend(v.to_le_bytes());
            }
            t.extend([0; 4]);
            let i = decode_bytes(&t, None).unwrap();
            for y in 0..h {
                for x in 0..w {
                    let (r, b) = (w - 1 - x, h - 1 - y);
                    let (a, z) = [(x, y), (r, y), (r, b), (x, b), (y, x), (b, x), (b, r), (y, r)][o as usize - 1];
                    let k = (z * i.width as usize + a) * 4;
                    assert_eq!(i.rgba[k..k + 3], px(x, y), "rotation {o}, pixel {x},{y}");
                }
            }
        }
    }

    #[test]
    fn icc_profile_to_srgb() {
        // grey 128 in a linear profile is a lighter grey in sRGB (≈ 188); without a profile it stays 128
        crate::win::com_init();
        let f = factory().unwrap();
        let p = std::env::temp_dir().join("teka-icc-test.png");
        let (w, h) = (4u32, 4u32);
        let px = vec![128u8; (w * h * 3) as usize];
        unsafe {
            let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).unwrap();
            let stream = f.CreateStream().unwrap();
            let ow: Vec<u16> = p.as_os_str().encode_wide_z();
            stream.InitializeFromFilename(PCWSTR(ow.as_ptr()), 0x4000_0000).unwrap();
            enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
            let mut fe: Option<IWICBitmapFrameEncode> = None;
            let mut bag = None;
            enc.CreateNewFrame(&mut fe, &mut bag).unwrap();
            let fe = fe.unwrap();
            fe.Initialize(bag.as_ref()).unwrap();
            fe.SetSize(w, h).unwrap();
            let mut pf = GUID_WICPixelFormat24bppBGR;
            fe.SetPixelFormat(&mut pf).unwrap();
            let c = f.CreateColorContext().unwrap();
            c.InitializeFromMemory(&linear_icc()).unwrap();
            fe.SetColorContexts(&[Some(c)]).unwrap();
            fe.WritePixels(h, w * 3, &px).unwrap();
            fe.Commit().unwrap();
            enc.Commit().unwrap();
        }
        let img = decode_file(&p, None).unwrap();
        let v = img.rgba[0];
        // a converted copy has no profile, so its colours must be converted too
        let o = ConvOpts { fmt: 1, quality: 90, max_side: 0, percent: 100, rotate: 0, dest: None, suffix: "-c".into() };
        let out = convert(&p, &o).unwrap();
        let cv = decode_file(&out, None).unwrap().rgba[0];
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&out);
        assert!((180..=196).contains(&cv), "converted copy: {cv}");
        assert!((180..=196).contains(&v), "сірий після перетворення: {v}");
        assert!(is_srgb_profile(b"..desc....sRGB IEC61966-2.1"));
        assert!(!is_srgb_profile(b"..desc....Display P3"));
    }

    #[test]
    fn transform_and_crop() {
        // 2×1: red, green
        let px = [255u8, 0, 0, 255, 0, 255, 0, 255];
        let (w, h, v) = transform_crop(2, 1, &px, 0, false, false, None);
        assert_eq!((w, h, v.as_slice()), (2, 1, &px[..]));
        // rotation to the right: 1×2, red on top
        let (w, h, v) = transform_crop(2, 1, &px, 1, false, false, None);
        assert_eq!((w, h), (1, 2));
        assert_eq!(&v[..4], &px[..4]);
        // mirroring: green first
        let (_, _, v) = transform_crop(2, 1, &px, 0, true, false, None);
        assert_eq!(&v[..4], &px[4..]);
        // cropping: only the second pixel
        let (w, h, v) = transform_crop(2, 1, &px, 0, false, false, Some((1, 0, 5, 5)));
        assert_eq!((w, h, &v[..]), (1, 1, &px[4..]));
        // writing and reading a PNG
        crate::win::com_init();
        let p = std::env::temp_dir().join("teka-crop-test.png");
        save_rgba(2, 1, &px, &p).unwrap();
        let back = decode_file(&p, None).unwrap();
        assert_eq!((back.width, back.height), (2, 1));
        assert_eq!(&back.rgba[..], &px[..]);
        let _ = std::fs::remove_file(&p);
        assert!(save_rgba(2, 1, &px, Path::new("x.gif")).is_err());
    }

    #[test]
    fn decodes_file_and_bytes() {
        crate::win::com_init();
        let p = Path::new(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg");
        let a = decode_file(p, None).unwrap();
        assert!(a.width > 100 && a.rgba.len() == (a.width * a.height * 4) as usize);
        let b = decode_bytes(&std::fs::read(p).unwrap(), Some(256)).unwrap();
        assert!(b.width.max(b.height) == 256 && b.orig == a.orig, "{}x{} {:?}", b.width, b.height, b.orig);
        assert!(decode_bytes(b"not an image", None).is_err());
        // conversion: JPEG → PNG, downscaling to 200 and a 90° rotation
        let dir = std::env::temp_dir().join(format!("teka-conv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let o = ConvOpts { fmt: 1, quality: 80, max_side: 200, percent: 100, rotate: 1, dest: Some(dir.clone()), suffix: "-mini".into() };
        let out = convert(p, &o).unwrap();
        let c = decode_file(&out, None).unwrap();
        assert_eq!(c.width.max(c.height), 200);
        assert!(c.height > c.width, "{}x{}", c.width, c.height); // landscape became portrait
        let j = convert(p, &ConvOpts { fmt: 0, max_side: 0, percent: 50, rotate: 0, suffix: String::new(), ..o }).unwrap();
        assert_eq!(decode_file(&j, None).unwrap().width, a.width / 2);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(is_image(Path::new("x.JPG")) && !is_image(Path::new("x.txt")));
        // SVG
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="#ff0000"/></svg>"##;
        let s = decode_svg(svg, 200).unwrap();
        assert_eq!((s.width, s.height, s.orig), (200, 100, (100, 50)));
        assert_eq!(decode_svg(svg, 2048).unwrap().width, 512);
        assert_eq!(&s.rgba[..4], &[255, 0, 0, 255]);
    }
}
