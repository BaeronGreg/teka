//! Декодування зображень через WIC (Windows Imaging Component): JPEG, PNG, GIF, BMP, TIFF, ICO,
//! WebP/HEIC/RAW — якщо в Windows є відповідні кодеки. Джерело — файл або байти в пам'яті
//! (так відкриваються фото всередині архівів без розпакування на диск).
//! Потік, що викликає, має мати ініціалізований COM (`win::com_init`).

use std::path::Path;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Розширення, які «Тека» відкриває у власному переглядачі.
pub const IMAGE_EXT: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "dib", "tif", "tiff", "ico", "webp", "heic", "heif", "avif", "jxr", "wdp", "dds",
    "cr2", "nef", "arw", "dng", "orf", "rw2", "svg", "svgz",
    // власні декодери (decoders.rs, 0.30)
    "psd", "psb", "tga", "icb", "vda", "vst",
];

pub fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| IMAGE_EXT.iter().any(|x| e.eq_ignore_ascii_case(x))) || crate::decoders::ext_for(p).is_some()
}

/// Декодоване зображення: RGBA (не премультиплікований), розміри після повороту за EXIF.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Розміри оригіналу (до зменшення).
    pub orig: (u32, u32),
    /// Кількість кадрів (GIF/TIFF).
    pub frames: u32,
    /// Анімація GIF: повні кадри RGBA (розміру width×height) і затримки, мс. Порожньо — статичне.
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

/// Поворот за EXIF (тег 274): значення → перетворення WIC.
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
                return match v {
                    2 => WICBitmapTransformFlipHorizontal,
                    3 => WICBitmapTransformRotate180,
                    4 => WICBitmapTransformFlipVertical,
                    5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
                    6 => WICBitmapTransformRotate90,
                    7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
                    8 => WICBitmapTransformRotate270,
                    _ => WICBitmapTransformRotate0,
                };
            }
        }
        WICBitmapTransformRotate0
    }
}

/// Колірний профіль кадру (ICC: Display P3, Adobe RGB, CMYK…) → sRGB (0.46.22). Без цього пікселі
/// показувалися «як є», і фото з широким охопленням (iPhone, камери в Adobe RGB) мали неточні кольори.
/// None — профілю немає, це sRGB або перетворення не вдалося (тоді пікселі як раніше).
unsafe fn to_srgb(f: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, src: &IWICBitmapSource) -> Option<IWICBitmapSource> {
    unsafe {
        let mut n = 0u32;
        frame.GetColorContexts(&mut [], &mut n).ok()?;
        if n == 0 {
            return None;
        }
        let mut ctx: Vec<Option<IWICColorContext>> = Vec::new();
        for _ in 0..n.min(8) {
            ctx.push(Some(f.CreateColorContext().ok()?));
        }
        frame.GetColorContexts(&mut ctx, &mut n).ok()?;
        let c = ctx.into_iter().flatten().find(|c| c.GetType().ok() == Some(WICColorContextProfile))?;
        // запит розміру з порожнім буфером WIC вважає помилкою, але розмір повертає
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

/// Профіль, що описує sRGB (назва в тегу опису): перетворювати нічого.
fn is_srgb_profile(b: &[u8]) -> bool {
    let has = |pat: &[u8]| b.windows(pat.len()).any(|w| w == pat);
    has(b"sRGB") || has(&[0, b's', 0, b'R', 0, b'G', 0, b'B'])
}

/// Спільна частина: перший кадр → (поворот) → (зменшення до `max`) → RGBA.
fn read(f: &IWICImagingFactory, dec: IWICBitmapDecoder, max: Option<u32>) -> Result<Image, String> {
    unsafe {
        let frames = dec.GetFrameCount().unwrap_or(1);
        let frame = dec.GetFrame(0).map_err(err)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(err)?;
        let orig_wh = (w, h);
        let mut src: IWICBitmapSource = frame.cast().map_err(err)?;
        // зменшення до повороту (масштаб не залежить від орієнтації)
        let limit = max.unwrap_or(8192);
        if w > limit || h > limit {
            let k = limit as f64 / w.max(h) as f64;
            let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
            let sc = f.CreateBitmapScaler().map_err(err)?;
            sc.Initialize(&src, nw, nh, WICBitmapInterpolationModeFant).map_err(err)?;
            src = sc.cast().map_err(err)?;
            (w, h) = (nw, nh);
        }
        // кольори з профілю фото → sRGB (до повороту: перетворення попіксельне)
        if let Some(c) = to_srgb(f, &frame, &src) {
            src = c;
        }
        let rot = orientation(&frame);
        let mut orig = orig_wh;
        if rot != WICBitmapTransformRotate0 {
            // Спершу розпакувати кадр у пам'ять: поворот на 90° прямо над декодером JPEG на кожен рядок
            // результату розпаковує стовпчик джерела, тобто майже весь файл — фото 5184×3456 з EXIF-поворотом
            // «відкривалося» хвилинами, переглядач здавався завислим (0.46.8)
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

/// Зображення з файлу. `max` — найбільша сторона (для мініатюр), None — до 8192.
pub fn decode_file(path: &Path, max: Option<u32>) -> Result<Image, String> {
    // зовнішній декодер читає файл сам (відео можуть бути великими)
    if let Some(d) = crate::decoders::ext_for(path) {
        return crate::decoders::run_ext(&d, path, max);
    }
    if is_svg(path) || crate::decoders::handles(path) || (max.is_none() && is_gif(path)) {
        let data = std::fs::read(path).map_err(|e| crate::model::io_err(&e))?;
        return decode_for(path, &data, max);
    }
    let f = factory().map_err(err)?;
    let w: Vec<u16> = path.as_os_str().encode_wide_z();
    unsafe {
        let dec = f.CreateDecoderFromFilename(PCWSTR(w.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).map_err(err)?;
        read(&f, dec, max)
    }
}

/// Зображення з байтів (напр. файл усередині архіву).
pub fn decode_bytes(data: &[u8], max: Option<u32>) -> Result<Image, String> {
    let f = factory().map_err(err)?;
    unsafe {
        let s = f.CreateStream().map_err(err)?;
        s.InitializeFromMemory(data).map_err(err)?;
        let dec = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(err)?;
        read(&f, dec, max)
    }
}

fn is_svg(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

fn is_gif(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"))
}

/// Байти з урахуванням типу (SVG — resvg, GIF у повному розмірі — з анімацією, решта — WIC).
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
    decode_bytes(data, max)
}

/// SVG через resvg; найбільша сторона — `max` (менші малюнки збільшуються до 512).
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
    let opt = usvg::Options { fontdb: fonts, ..Default::default() };
    let tree = usvg::Tree::from_data(data, &opt).map_err(|e| format!("SVG: {e}"))?;
    let sz = tree.size();
    let (sw, sh) = (sz.width().max(1.0), sz.height().max(1.0));
    let target = (max as f32).min(sw.max(sh).max(512.0));
    let k = target / sw.max(sh);
    let (w, h) = (((sw * k).round() as u32).max(1), ((sh * k).round() as u32).max(1));
    let mut pm = tiny_skia::Pixmap::new(w, h).ok_or(crate::i18n::t("SVG: завеликий розмір"))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    // tiny-skia — премультипліковані кольори; переводимо у звичайні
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

/// Число з метаданих WIC (UI1/UI2/UI4).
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

/// Анімований GIF: складає кадри на полотні (зсуви, прозорість, способи очищення).
/// None — один кадр або не GIF. Обмеження: 600 кадрів і ~400 МБ.
fn decode_gif_anim(data: &[u8]) -> Option<Image> {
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
        let mut out: Vec<(Vec<u8>, u32)> = Vec::new();
        for i in 0..n.min(600) {
            if (out.len() + 1) * frame_bytes > 400 << 20 {
                break;
            }
            let Ok(fr) = dec.GetFrame(i) else { break };
            let fm = fr.GetMetadataQueryReader().ok();
            let get = |k: &str| fm.as_ref().and_then(|m| meta_u32(m, k)).unwrap_or(0);
            let (left, top) = (get("/imgdesc/Left"), get("/imgdesc/Top"));
            let delay = match get("/grctlext/Delay") * 10 {
                d if d < 20 => 100, // як у браузерах
                d => d,
            };
            let disposal = get("/grctlext/Disposal");
            let (mut fw, mut fh) = (0u32, 0u32);
            fr.GetSize(&mut fw, &mut fh).ok()?;
            let conv = f.CreateFormatConverter().ok()?;
            conv.Initialize(&fr, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let mut px = vec![0u8; (fw * fh * 4) as usize];
            conv.CopyPixels(std::ptr::null(), fw * 4, &mut px).ok()?;
            let before = (disposal == 3).then(|| canvas.clone());
            for y in 0..fh {
                let cy = top + y;
                if cy >= ch {
                    break;
                }
                for x in 0..fw {
                    let cx = left + x;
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
            out.push((canvas.clone(), delay));
            match disposal {
                2 => {
                    for y in top..(top + fh).min(ch) {
                        for x in left..(left + fw).min(cw) {
                            let di = ((y * cw + x) * 4) as usize;
                            canvas[di..di + 4].fill(0);
                        }
                    }
                }
                3 => canvas = before.unwrap(),
                _ => {}
            }
        }
        let first = out.first()?.0.clone();
        Some(Image { width: cw, height: ch, rgba: first, orig: (cw, ch), frames: n, anim: out })
    }
}

/// Параметри перетворення зображень.
#[derive(Clone)]
pub struct ConvOpts {
    /// 0 — JPEG, 1 — PNG, 2 — BMP, 3 — TIFF.
    pub fmt: u8,
    /// Якість JPEG, 1–100.
    pub quality: u32,
    /// Найбільша сторона, пікселі (0 — без зміни).
    pub max_side: u32,
    /// Масштаб, % (100 — без зміни); застосовується, якщо `max_side` = 0.
    pub percent: u32,
    /// Додатковий поворот на 90° (0–3) після автоповороту за EXIF.
    pub rotate: u8,
    /// Тека для результатів (None — поруч з оригіналом).
    pub dest: Option<std::path::PathBuf>,
    /// Додаток до назви, напр. «-small».
    pub suffix: String,
}

pub const CONV_EXT: [&str; 4] = ["jpg", "png", "bmp", "tif"];

/// Перетворити одне зображення; повертає шлях результату.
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
        // розмір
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
        // поворот: EXIF + додатковий
        let exif = orientation(&frame);
        let extra = [WICBitmapTransformRotate0, WICBitmapTransformRotate90, WICBitmapTransformRotate180, WICBitmapTransformRotate270][(o.rotate % 4) as usize];
        for t in [exif, extra] {
            if t != WICBitmapTransformRotate0 {
                let fr = f.CreateBitmapFlipRotator().map_err(err)?;
                fr.Initialize(&srcb, t).map_err(err)?;
                srcb = fr.cast().map_err(err)?;
            }
        }
        // формат пікселів для кодувальника
        let pf = if o.fmt == 1 || o.fmt == 3 { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
        let conv = f.CreateFormatConverter().map_err(err)?;
        conv.Initialize(&srcb, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(err)?;
        let (mut w2, mut h2) = (0u32, 0u32);
        conv.GetSize(&mut w2, &mut h2).map_err(err)?;
        // кодування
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
            return Err(format!("«{}»: {e}", src.display()));
        }
    }
    Ok(out)
}

/// Повернути (на 90°·`rot` за годинниковою), віддзеркалити й обрізати RGBA так само, як показує переглядач.
/// `crop` — (x, y, ширина, висота) у пікселях уже поверненого зображення. Повертає (ширина, висота, RGBA).
pub fn transform_crop(w: u32, h: u32, rgba: &[u8], rot: u8, flip_h: bool, flip_v: bool, crop: Option<(u32, u32, u32, u32)>) -> (u32, u32, Vec<u8>) {
    let (dw, dh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    let (cx, cy, cw, ch) = match crop {
        Some((x, y, cw, ch)) => {
            let (x, y) = (x.min(dw.saturating_sub(1)), y.min(dh.saturating_sub(1)));
            (x, y, cw.clamp(1, dw - x), ch.clamp(1, dh - y))
        }
        None => (0, 0, dw, dh),
    };
    // кути показаного зображення TL, TR, BR, BL → координати текстури (як у `ImgView::canvas`)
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

/// Формат кодувальника за розширенням (0 — JPEG, 1 — PNG, 2 — BMP, 3 — TIFF); None — не підтримується для запису.
pub fn save_fmt(ext: &str) -> Option<u8> {
    match ext.to_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => Some(0),
        "png" => Some(1),
        "bmp" | "dib" => Some(2),
        "tif" | "tiff" => Some(3),
        _ => None,
    }
}

/// Записати RGBA у файл (формат — за розширенням `out`, JPEG з якістю 92).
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

    /// Найпростіший профіль ICC v2 (RGB, монітор): основні кольори sRGB, але лінійна крива (гамма 1,0).
    fn linear_icc() -> Vec<u8> {
        fn s15(v: f64) -> [u8; 4] {
            ((v * 65536.0).round() as i32).to_be_bytes()
        }
        fn xyz(x: f64, y: f64, z: f64) -> Vec<u8> {
            [b"XYZ ".as_slice(), &[0; 4], &s15(x), &s15(y), &s15(z)].concat()
        }
        let mut desc = [b"desc".as_slice(), &[0; 4], &12u32.to_be_bytes(), b"Linear test\0"].concat();
        desc.extend_from_slice(&[0; 4 + 4 + 2 + 1 + 67]);
        let curv = [b"curv".as_slice(), &[0; 4], &0u32.to_be_bytes()].concat(); // 0 точок — пряма лінія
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

    #[test]
    fn icc_profile_to_srgb() {
        // сірий 128 у лінійному профілі — це світліший сірий у sRGB (≈ 188); без профілю лишається 128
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
        let _ = std::fs::remove_file(&p);
        assert!((180..=196).contains(&v), "сірий після перетворення: {v}");
        assert!(is_srgb_profile(b"..desc....sRGB IEC61966-2.1"));
        assert!(!is_srgb_profile(b"..desc....Display P3"));
    }

    #[test]
    fn transform_and_crop() {
        // 2×1: червоний, зелений
        let px = [255u8, 0, 0, 255, 0, 255, 0, 255];
        let (w, h, v) = transform_crop(2, 1, &px, 0, false, false, None);
        assert_eq!((w, h, v.as_slice()), (2, 1, &px[..]));
        // поворот праворуч: 1×2, зверху червоний
        let (w, h, v) = transform_crop(2, 1, &px, 1, false, false, None);
        assert_eq!((w, h), (1, 2));
        assert_eq!(&v[..4], &px[..4]);
        // віддзеркалення: спершу зелений
        let (_, _, v) = transform_crop(2, 1, &px, 0, true, false, None);
        assert_eq!(&v[..4], &px[4..]);
        // обрізка: лише другий піксель
        let (w, h, v) = transform_crop(2, 1, &px, 0, false, false, Some((1, 0, 5, 5)));
        assert_eq!((w, h, &v[..]), (1, 1, &px[4..]));
        // запис і читання PNG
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
        // перетворення: JPEG → PNG, зменшення до 200 і поворот на 90°
        let dir = std::env::temp_dir().join(format!("teka-conv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let o = ConvOpts { fmt: 1, quality: 80, max_side: 200, percent: 100, rotate: 1, dest: Some(dir.clone()), suffix: "-mini".into() };
        let out = convert(p, &o).unwrap();
        let c = decode_file(&out, None).unwrap();
        assert_eq!(c.width.max(c.height), 200);
        assert!(c.height > c.width, "{}x{}", c.width, c.height); // альбомне стало портретним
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
