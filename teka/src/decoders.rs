//! Our own image decoders (0.30) — for formats Windows WIC lacks without third-party codecs: PSD/PSB (Photoshop, the
//! composite image) and TGA. They work for thumbnails, for the viewer (`imaging::decode_file/decode_for`) and for
//! files in archives.

use crate::imaging::Image;
use std::path::Path;

/// Extensions decoded here, not through WIC.
pub const EXT: &[&str] = &[
    "psd", "psb", "tga", "icb", "vda", "vst",
    // formats.rs (0.51)
    "pbm", "pgm", "ppm", "pnm", "pam", "pcx", "qoi", "hdr", "dds", "icns", "kra", "ora",
];

pub fn handles(p: &Path) -> bool {
    p.extension().is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Decode by the extension. `max` — the greatest side of the result (None — up to 8192).
pub fn decode(path: &Path, data: &[u8], max: Option<u32>) -> Result<Image, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    use crate::formats as f;
    let none = || crate::i18n::t("У файлі немає готової картинки").to_string();
    let (w, h, rgba) = match ext.as_str() {
        _ if ext.starts_with("ps") || data.starts_with(b"8BPS") => psd(data)?,
        "pbm" | "pgm" | "ppm" | "pnm" | "pam" => f::pnm(data)?,
        "pcx" => f::pcx(data)?,
        "qoi" => f::qoi(data)?,
        "hdr" => f::hdr(data)?,
        "dds" => match f::dds(data) {
            Some(r) => r?,
            None => return crate::imaging::decode_bytes(data, max),
        },
        "icns" => return crate::imaging::decode_bytes(f::icns(data).ok_or_else(none)?, max),
        "kra" | "ora" => return crate::imaging::decode_bytes(&f::merged(data).ok_or_else(none)?, max),
        _ => tga(data)?,
    };
    let orig = (w, h);
    let (w, h, rgba) = downscale(rgba, w, h, max.unwrap_or(8192));
    Ok(Image { width: w, height: h, rgba, orig, frames: 1, anim: Vec::new() })
}

/// Downscale by averaging (the side is not greater than `max`).
pub fn downscale(rgba: Vec<u8>, w: u32, h: u32, max: u32) -> (u32, u32, Vec<u8>) {
    if w.max(h) <= max || w == 0 || h == 0 {
        return (w, h, rgba);
    }
    let k = max as f64 / w.max(h) as f64;
    let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let y0 = (y as u64 * h as u64 / nh as u64) as u32;
        let y1 = (((y + 1) as u64 * h as u64 / nh as u64) as u32).max(y0 + 1);
        for x in 0..nw {
            let x0 = (x as u64 * w as u64 / nw as u64) as u32;
            let x1 = (((x + 1) as u64 * w as u64 / nw as u64) as u32).max(x0 + 1);
            let mut acc = [0u64; 4];
            for sy in y0..y1 {
                let row = (sy * w) as usize * 4;
                for sx in x0..x1 {
                    let i = row + sx as usize * 4;
                    let a = rgba[i + 3] as u64;
                    // averaging with regard to transparency (otherwise there is a dark fringe at the edges)
                    acc[0] += rgba[i] as u64 * a;
                    acc[1] += rgba[i + 1] as u64 * a;
                    acc[2] += rgba[i + 2] as u64 * a;
                    acc[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            let o = ((y * nw + x) * 4) as usize;
            if acc[3] > 0 {
                for c in 0..3 {
                    out[o + c] = (acc[c] / acc[3]) as u8;
                }
            }
            out[o + 3] = (acc[3] / n) as u8;
        }
    }
    (nw, nh, out)
}

// ---------- PSD / PSB ----------

struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let e = self.p.checked_add(n).filter(|&e| e <= self.d.len()).ok_or(crate::i18n::t("файл обрізаний"))?;
        let s = &self.d[self.p..e];
        self.p = e;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(((self.u32()? as u64) << 32) | self.u32()? as u64)
    }
}

/// PackBits (the RLE of Photoshop/TIFF) of one row.
fn packbits(src: &[u8], out: &mut Vec<u8>, want: usize) {
    let mut i = 0;
    let start = out.len();
    while i < src.len() && out.len() - start < want {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let c = n as usize + 1;
            let e = (i + c).min(src.len());
            out.extend_from_slice(&src[i..e]);
            i = e;
        } else if n != -128 {
            if let Some(&b) = src.get(i) {
                out.extend(std::iter::repeat_n(b, (1 - n as isize) as usize));
            }
            i += 1;
        }
    }
    out.resize(start + want, 0);
}

/// The composite image of a PSD/PSB → (width, height, RGBA).
pub fn psd(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut r = Rd { d: data, p: 0 };
    if r.take(4)? != b"8BPS" {
        return Err(crate::i18n::t("не PSD").into());
    }
    let ver = r.u16()?;
    if ver != 1 && ver != 2 {
        return Err(crate::tr!("PSD: невідома версія {ver}", ver));
    }
    let big = ver == 2;
    r.take(6)?;
    let channels = r.u16()? as usize;
    let h = r.u32()?;
    let w = r.u32()?;
    let depth = r.u16()?;
    let mode = r.u16()?;
    if !(1..=56).contains(&channels) {
        return Err(crate::i18n::t("PSD: неправильний розмір").into());
    }
    if w == 0 || h == 0 || w > 300_000 || h > 300_000 || (w as u64 * h as u64) > 400_000_000 {
        return Err(crate::i18n::t("PSD: неправильний розмір").into());
    }
    if !matches!(depth, 1 | 8 | 16 | 32) {
        return Err(crate::tr!("PSD: глибина {depth} біт не підтримується", depth));
    }
    let cmlen = r.u32()? as usize;
    let palette = r.take(cmlen)?.to_vec();
    let irlen = r.u32()? as usize;
    r.take(irlen)?;
    // layers: only to learn whether the first extra channel is transparency
    let lmlen = if big { r.u64()? as usize } else { r.u32()? as usize };
    let lm_start = r.p;
    let mut alpha_first = false;
    if lmlen >= 6 {
        let lilen = if big { r.u64()? } else { r.u32()? as u64 };
        if lilen >= 2 {
            alpha_first = (r.u16()? as i16) < 0;
        }
    }
    r.p = lm_start;
    r.take(lmlen)?;
    let comp = r.u16()?;
    let bpc = match depth {
        1 => 0,
        d => d as usize / 8,
    };
    let row_bytes = if depth == 1 { (w as usize).div_ceil(8) } else { w as usize * bpc };
    let plane = row_bytes * h as usize;
    // how many channels are needed
    let base = match mode {
        0 | 1 | 2 | 8 => 1,
        3 | 9 => 3,
        4 => 4,
        7 => channels.min(3),
        m => return Err(crate::tr!("PSD: колірний режим {m} не підтримується", m)),
    };
    let base = base.min(channels);
    let use_alpha = channels > base && alpha_first;
    let need = if use_alpha { base + 1 } else { base };
    // the header may promise anything: memory is taken only for what the file can hold (one byte of PackBits gives 64 at most)
    let left = data.len() - r.p;
    let rows = channels * h as usize;
    if plane.saturating_mul(need) > if comp == 1 { left.saturating_mul(64) } else { left } || comp == 1 && rows * if big { 4 } else { 2 } > left {
        return Err(crate::i18n::t("файл обрізаний").into());
    }
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(need);
    match comp {
        0 => {
            for _ in 0..need {
                planes.push(r.take(plane)?.to_vec());
            }
        }
        1 => {
            let mut counts = Vec::with_capacity(rows);
            for _ in 0..rows {
                counts.push(if big { r.u32()? as usize } else { r.u16()? as usize });
            }
            for c in 0..need {
                let mut pl = crate::formats::buf(plane)?;
                for y in 0..h as usize {
                    let src = r.take(counts[c * h as usize + y])?;
                    packbits(src, &mut pl, row_bytes);
                }
                planes.push(pl);
            }
        }
        c => return Err(crate::tr!("PSD: стиснення {c} (ZIP) не підтримується", c)),
    }
    // a channel value 0..255
    let val = |pl: &[u8], i: usize| -> u8 {
        match depth {
            1 => {
                let (y, x) = (i / w as usize, i % w as usize);
                if pl[y * row_bytes + x / 8] & (0x80 >> (x % 8)) != 0 {
                    0
                } else {
                    255
                }
            }
            8 => pl[i],
            16 => pl[i * 2],
            _ => {
                let b = &pl[i * 4..i * 4 + 4];
                let f = f32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                // 32 bits — linear light, approximate gamma
                (f.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
            }
        }
    };
    let n = w as usize * h as usize;
    let mut out = crate::formats::buf(n * 4)?;
    out.resize(n * 4, 255u8);
    for i in 0..n {
        let o = i * 4;
        match mode {
            3 | 7 if base >= 3 => {
                out[o] = val(&planes[0], i);
                out[o + 1] = val(&planes[1], i);
                out[o + 2] = val(&planes[2], i);
            }
            4 if base == 4 => {
                // CMYK in a PSD is stored inverted (255 — no ink)
                let k = val(&planes[3], i) as u32;
                for c in 0..3 {
                    out[o + c] = (val(&planes[c], i) as u32 * k / 255) as u8;
                }
            }
            2 if palette.len() >= 768 => {
                let ix = val(&planes[0], i) as usize;
                out[o] = palette[ix];
                out[o + 1] = palette[256 + ix];
                out[o + 2] = palette[512 + ix];
            }
            9 if base >= 3 => {
                let (l, a, b) = (val(&planes[0], i) as f32 * 100.0 / 255.0, val(&planes[1], i) as f32 - 128.0, val(&planes[2], i) as f32 - 128.0);
                let [rr, gg, bb] = lab_to_rgb(l, a, b);
                out[o] = rr;
                out[o + 1] = gg;
                out[o + 2] = bb;
            }
            _ => {
                let g = val(&planes[0], i);
                out[o] = g;
                out[o + 1] = g;
                out[o + 2] = g;
            }
        }
        if use_alpha {
            out[o + 3] = val(&planes[base], i);
        }
    }
    Ok((w, h, out))
}

fn lab_to_rgb(l: f32, a: f32, b: f32) -> [u8; 3] {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let f = |t: f32| if t > 0.206_897 { t * t * t } else { (t - 16.0 / 116.0) / 7.787 };
    let (x, y, z) = (0.950_47 * f(fx), f(fy), 1.088_83 * f(fz));
    let lin = [3.2406 * x - 1.5372 * y - 0.4986 * z, -0.9689 * x + 1.8758 * y + 0.0415 * z, 0.0557 * x - 0.2040 * y + 1.0570 * z];
    lin.map(|c| {
        let c = c.clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    })
}

// ---------- TGA ----------

/// TGA (uncompressed and RLE; a colour map, 8/15/16/24/32 bits) → (width, height, RGBA).
pub fn tga(d: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if d.len() < 18 {
        return Err(crate::i18n::t("TGA: файл обрізаний").into());
    }
    let le = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]) as usize;
    let (idlen, cmtype, kind) = (d[0] as usize, d[1], d[2]);
    let (cm_first, cm_len, cm_bits) = (le(3), le(5), d[7] as usize);
    let (w, h, bpp, desc) = (le(12), le(14), d[16] as usize, d[17]);
    if !matches!(kind, 1 | 2 | 3 | 9 | 10 | 11) {
        return Err(crate::tr!("TGA: тип {kind} не підтримується", kind));
    }
    if w == 0 || h == 0 || !matches!(bpp, 8 | 15 | 16 | 24 | 32) {
        return Err(crate::i18n::t("TGA: неправильний заголовок").into());
    }
    if cmtype == 1 && !matches!(cm_bits, 15 | 16 | 24 | 32) {
        return Err(crate::i18n::t("TGA: неправильний заголовок").into());
    }
    let mut p = 18 + idlen;
    let px = |b: &[u8], bits: usize| -> [u8; 4] {
        match bits {
            15 | 16 => {
                let v = u16::from_le_bytes([b[0], b[1]]);
                let c = |s: u16| (((v >> s) & 31) as u32 * 255 / 31) as u8;
                [c(10), c(5), c(0), 255]
            }
            24 => [b[2], b[1], b[0], 255],
            32 => [b[2], b[1], b[0], b[3]],
            _ => [b[0], b[0], b[0], 255],
        }
    };
    // the colour map
    let mut cmap = Vec::new();
    if cmtype == 1 {
        let eb = cm_bits.div_ceil(8);
        let len = cm_len * eb;
        let src = d.get(p..p + len).ok_or(crate::i18n::t("TGA: файл обрізаний"))?;
        cmap = src.chunks_exact(eb).map(|c| px(c, cm_bits)).collect();
        p += len;
    }
    let pb = bpp.div_ceil(8);
    let n = w * h;
    // the header may promise anything: one packet of RLE gives 128 pixels at most
    if n > 400_000_000 || n > d.len().saturating_sub(p).saturating_mul(if kind >= 9 { 128 } else { 1 }) {
        return Err(crate::i18n::t("TGA: файл обрізаний").into());
    }
    // raw pixels (unpacking RLE)
    let mut raw = crate::formats::buf((n + 128) * pb)?;
    if kind >= 9 {
        while raw.len() < n * pb {
            let Some(&hd) = d.get(p) else { break };
            p += 1;
            let cnt = (hd & 0x7f) as usize + 1;
            if hd & 0x80 != 0 {
                let Some(v) = d.get(p..p + pb) else { break };
                for _ in 0..cnt {
                    raw.extend_from_slice(v);
                }
                p += pb;
            } else {
                let Some(v) = d.get(p..p + cnt * pb) else { break };
                raw.extend_from_slice(v);
                p += cnt * pb;
            }
        }
        raw.resize(raw.len().max(n * pb), 0);
    } else {
        raw.extend_from_slice(d.get(p..p + n * pb).ok_or(crate::i18n::t("TGA: файл обрізаний"))?);
    }
    let alpha_bits = desc & 15;
    let top = desc & 0x20 != 0;
    let rtl = desc & 0x10 != 0;
    let mut out = crate::formats::buf(n * 4)?;
    out.resize(n * 4, 0u8);
    let mut any_alpha = false;
    for y in 0..h {
        for x in 0..w {
            let s = &raw[(y * w + x) * pb..(y * w + x) * pb + pb];
            let c = match kind {
                1 | 9 => {
                    let ix = if pb == 2 { u16::from_le_bytes([s[0], s[1]]) as usize } else { s[0] as usize };
                    cmap.get(ix.wrapping_sub(cm_first)).copied().unwrap_or([0, 0, 0, 255])
                }
                3 | 11 => [s[0], s[0], s[0], if pb == 2 { s[1] } else { 255 }],
                _ => px(s, bpp),
            };
            any_alpha |= c[3] != 0;
            let dy = if top { y } else { h - 1 - y };
            let dx = if rtl { w - 1 - x } else { x };
            out[(dy * w + dx) * 4..(dy * w + dx) * 4 + 4].copy_from_slice(&c);
        }
    }
    // 32 bits without transparency bits (or all transparency is zero) — opaque
    if (bpp == 32 && alpha_bits == 0) || !any_alpha {
        out.chunks_exact_mut(4).for_each(|c| c[3] = 255);
    }
    Ok((w as u32, h as u32, out))
}

// ---------- external decoders (0.31) ----------

/// An external program that converts a file to PNG: arguments with {in}, {out}, {size}.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct ExtDecoder {
    /// Extensions separated by a comma or a space: “heic, mp4”.
    pub exts: String,
    pub program: String,
    pub args: String,
    pub on: bool,
    /// Which ready set it is (`PRESETS`); empty — a rule of the user.
    pub id: String,
}

impl ExtDecoder {
    pub fn matches(&self, p: &Path) -> bool {
        let Some(e) = p.extension().map(|e| e.to_string_lossy().to_lowercase()) else { return false };
        self.on && !self.program.trim().is_empty() && self.exts.split([',', ' ', ';']).any(|x| x.trim().trim_start_matches("*.").trim_start_matches('.').eq_ignore_ascii_case(&e))
    }
}

static EXT_DEC: std::sync::RwLock<Vec<ExtDecoder>> = std::sync::RwLock::new(Vec::new());

pub fn set_ext(v: &[ExtDecoder]) {
    *EXT_DEC.write().unwrap_or_else(|e| e.into_inner()) = v.to_vec();
}

/// The external decoder for a file (our own PSD/TGA ones take precedence).
pub fn ext_for(p: &Path) -> Option<ExtDecoder> {
    if handles(p) {
        return None;
    }
    EXT_DEC.read().unwrap_or_else(|e| e.into_inner()).iter().find(|d| d.matches(p)).filter(|d| crate::system::may_start(Path::new(&crate::win::expand_env(d.program.trim().trim_matches('"'))))).cloned()
}

/// A ready set: one check box in the settings. The program is looked for by Teka.
pub struct Preset {
    pub id: &'static str,
    pub name: crate::i18n::TextKey,
    pub exts: &'static str,
    /// The name of the program and its file.
    pub tool: &'static str,
    exe: &'static str,
    /// Folders in Program Files it is installed into (the beginning of the name).
    dirs: &'static [(&'static str, &'static str)],
    pub site: &'static str,
    args: &'static str,
}

/// Arguments of the ready sets before 0.59.
const OLD_ARGS: [&str; 2] = [
    r#"-v error -y -ss 3 -i "{in}" -frames:v 1 -vf "scale='min({size},iw)':-2" "{out}""#,
    r#""{in}[0]" -thumbnail {size}x{size} "{out}""#,
];

const VIDEO: &str = "mp4, m4v, mkv, avi, mov, webm, wmv, flv, mpg, mpeg, ts, m2ts, 3gp";

pub const PRESETS: [Preset; 3] = [
    Preset {
        id: "video",
        name: k!("Відео: кадр на мініатюрі й у панелі перегляду"),
        exts: VIDEO,
        tool: "ffmpeg",
        exe: "ffmpeg.exe",
        dirs: &[("ffmpeg", "bin")],
        site: "https://ffmpeg.org/download.html",
        args: r#"-v error -y -protocol_whitelist file -ss 3 -i "{in}" -frames:v 1 -vf "scale='min({size},iw)':-2" "{out}""#,
    },
    Preset {
        id: "images",
        name: k!("Рідкісні зображення: GIMP (XCF), OpenEXR, JPEG 2000 та інші"),
        exts: "xcf, exr, jp2, j2k, jpf, dpx, sgi, fits",
        tool: "ImageMagick",
        exe: "magick.exe",
        dirs: &[("ImageMagick", "")],
        site: "https://imagemagick.org/script/download.php#windows",
        args: r#"-limit memory 1GiB -limit map 2GiB "{format}:{in}[0]" -thumbnail {size}x{size} "{out}""#,
    },
    Preset {
        id: "vector",
        name: k!("Векторні рисунки: Illustrator (AI), CorelDRAW (CDR)"),
        exts: "ai, cdr",
        tool: "Inkscape",
        exe: "inkscape.exe",
        dirs: &[("Inkscape", "bin")],
        site: "https://inkscape.org/release/",
        args: r#""{in}" --export-type=png --export-width={size} --export-filename="{out}""#,
    },
];

impl Preset {
    pub fn rule(&self, program: &Path) -> ExtDecoder {
        ExtDecoder { exts: self.exts.into(), program: program.to_string_lossy().into_owned(), args: self.args.into(), on: true, id: self.id.into() }
    }

    /// The program on this PC: the folders of PATH, the registry of installed programs, Program Files.
    fn find(&self) -> Option<std::path::PathBuf> {
        // only folders with a drive letter: a relative one would mean “where Teka stands now”, and `\\server` waits long
        let local = |d: &Path| d.to_string_lossy().as_bytes().get(1) == Some(&b':');
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut places: Vec<std::path::PathBuf> = std::env::split_paths(&path).filter(|d| local(d)).map(|d| d.join(self.exe)).collect();
        places.extend(crate::system::app_path(self.exe));
        for root in ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os) {
            for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                for (_, bin) in self.dirs.iter().filter(|(d, _)| name.starts_with(&d.to_lowercase())) {
                    places.push(e.path().join(bin).join(self.exe));
                }
            }
        }
        // (a program of the Store or of winget is a link: `is_file` may say no)
        places.into_iter().find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir()))
    }
}

/// Where the programs of the ready sets are; None — still being looked for (in the background: PATH may be long).
pub fn found() -> Option<Vec<Option<std::path::PathBuf>>> {
    #[derive(Default)]
    struct Search {
        done: Option<Vec<Option<std::path::PathBuf>>>,
        busy: bool,
        asked: Option<std::time::Instant>,
    }
    static SEARCH: std::sync::Mutex<Search> = std::sync::Mutex::new(Search { done: None, busy: false, asked: None });
    let mut s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
    // the page was away for a while: the user may have installed the program meanwhile
    let again = s.asked.is_none_or(|t| t.elapsed().as_secs() >= 3);
    s.asked = Some(std::time::Instant::now());
    if again && !s.busy {
        s.busy = true;
        std::thread::spawn(|| {
            let v = PRESETS.iter().map(Preset::find).collect();
            let mut s = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
            (s.done, s.busy) = (Some(v), false);
        });
    }
    s.done.clone()
}

/// A film: it has a frame as its thumbnail, but it is opened by a player and not by the viewer of photos.
pub fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|e| VIDEO.split(", ").any(|v| e.eq_ignore_ascii_case(v)))
}

fn tmp_dir() -> std::path::PathBuf {
    let d = std::env::temp_dir().join("teka-decoders");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn uniq() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// Run a decoder for a file on disk: PNG into a temporary folder → WIC.
pub fn run_ext(d: &ExtDecoder, path: &Path, max: Option<u32>) -> Result<Image, String> {
    use std::os::windows::process::CommandExt;
    let out = tmp_dir().join(format!("{}.png", uniq()));
    let size = max.unwrap_or(2048).to_string();
    // rules of a ready set saved by an older Teka get what the set has now
    let args = PRESETS.iter().find(|p| p.id == d.id && OLD_ARGS.contains(&d.args.as_str())).map_or(d.args.as_str(), |p| p.args);
    // the format is told: ImageMagick would look into the file, and a “picture” may be a script for another program
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let args = args.replace("{format}", if ext == "jpf" { "jp2" } else { &ext }).replace("{in}", &path.to_string_lossy()).replace("{out}", &out.to_string_lossy()).replace("{size}", &size);
    let prog = crate::win::expand_env(d.program.trim().trim_matches('"'));
    let full = crate::win::find_program(&prog).ok_or_else(|| crate::tr!("не вдалося запустити «{prog}»: {e}", prog, crate::errtext::io(&std::io::ErrorKind::NotFound.into())))?;
    let mut child = std::process::Command::new(full)
        .raw_arg(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| crate::tr!("не вдалося запустити «{prog}»: {e}", prog, crate::model::any_err(&e)))?;
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed().as_secs() >= 30 => {
                let _ = child.kill();
                let _ = std::fs::remove_file(&out);
                return Err(crate::tr!("«{prog}»: перевищено 30 с", prog));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
            Err(e) => return Err(crate::errtext::io(&e)),
        }
    }
    if !out.is_file() {
        return Err(crate::tr!("«{prog}» не створив зображення", prog));
    }
    let r = crate::imaging::decode_file(&out, max);
    let _ = std::fs::remove_file(&out);
    r
}

/// The same for bytes (a file in an archive): first — a temporary file with the same extension.
pub fn run_ext_bytes(d: &ExtDecoder, path: &Path, data: &[u8], max: Option<u32>) -> Result<Image, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let inp = tmp_dir().join(format!("{}.{ext}", uniq()));
    std::fs::write(&inp, data).map_err(|e| crate::model::io_err(&e))?;
    let r = run_ext(d, &inp, max);
    let _ = std::fs::remove_file(&inp);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header that promises a huge picture in a file of a few bytes: an error at once, and no memory is taken.
    #[test]
    fn promises_of_headers() {
        let t = std::time::Instant::now();
        for (kind, bits, map) in [(2u8, 32u8, 0u8), (10, 32, 0), (1, 8, 0), (1, 8, 8), (9, 8, 24)] {
            let mut d = vec![0u8; 60];
            (d[1], d[2], d[5], d[7], d[16]) = ((kind % 8 == 1) as u8, kind, 1, map, bits);
            d[12..16].fill(0xFF);
            assert!(tga(&d).is_err(), "{kind} {bits} {map}");
        }
        for (channels, comp) in [(3u16, 0u16), (3, 1), (0, 0), (0, 1), (65535, 1)] {
            let mut v = b"8BPS\0\x01".to_vec();
            v.extend([0; 6]);
            v.extend(channels.to_be_bytes());
            v.extend(20_000u32.to_be_bytes());
            v.extend(20_000u32.to_be_bytes());
            v.extend([0, 8, 0, 3]);
            v.extend([0; 12]);
            v.extend(comp.to_be_bytes());
            v.extend([0; 40]);
            assert!(psd(&v).is_err(), "{channels} {comp}");
        }
        let mut dds = b"DDS ".to_vec();
        dds.resize(148, 0);
        dds[12..20].copy_from_slice(&[0, 0x40, 0, 0, 0, 0x40, 0, 0]);
        dds[80] = 0x40;
        dds[88] = 32;
        assert!(crate::formats::dds(&dds).unwrap().is_err());
        assert!(crate::formats::qoi(&[&b"qoif"[..], &[0, 0, 0x40, 0, 0, 0, 0x40, 0, 4, 0]].concat()).is_err());
        assert!(crate::formats::pnm(b"P6 20000 20000 255 x").is_err());
        assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
    }

    fn psd_file(rle: bool, alpha: bool) -> Vec<u8> {
        // 2×2 RGB(+A), 8 bits
        let mut v = b"8BPS".to_vec();
        v.extend(1u16.to_be_bytes());
        v.extend([0; 6]);
        let ch: u16 = if alpha { 4 } else { 3 };
        v.extend(ch.to_be_bytes());
        v.extend(2u32.to_be_bytes());
        v.extend(2u32.to_be_bytes());
        v.extend(8u16.to_be_bytes());
        v.extend(3u16.to_be_bytes());
        v.extend(0u32.to_be_bytes()); // colours
        v.extend(0u32.to_be_bytes()); // resources
        if alpha {
            // layers: length 6, layer info: length 2, count −1
            v.extend(6u32.to_be_bytes());
            v.extend(2u32.to_be_bytes());
            v.extend((-1i16).to_be_bytes());
        } else {
            v.extend(0u32.to_be_bytes());
        }
        let planes: [[u8; 4]; 4] = [[255, 0, 10, 20], [0, 255, 10, 20], [0, 0, 10, 20], [255, 255, 128, 0]];
        if rle {
            v.extend(1u16.to_be_bytes());
            for _ in 0..ch * 2 {
                v.extend(3u16.to_be_bytes());
            }
            for p in planes.iter().take(ch as usize) {
                for y in 0..2 {
                    v.extend([1u8, p[y * 2], p[y * 2 + 1]]);
                }
            }
        } else {
            v.extend(0u16.to_be_bytes());
            for p in planes.iter().take(ch as usize) {
                v.extend(p);
            }
        }
        v
    }

    #[test]
    fn psd_and_tga() {
        for rle in [false, true] {
            let (w, h, px) = psd(&psd_file(rle, false)).unwrap();
            assert_eq!((w, h), (2, 2));
            assert_eq!(&px[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
            assert_eq!(&px[8..], &[10, 10, 10, 255, 20, 20, 20, 255]);
            let (_, _, px) = psd(&psd_file(rle, true)).unwrap();
            assert_eq!(px[11], 128);
            assert_eq!(px[15], 0);
        }
        // TGA 2×2, 24 bits, bottom to top: the bottom row is red, green
        let mut t = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 24, 0];
        t.extend([0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255]);
        let (w, h, px) = tga(&t).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(&px[..8], &[0, 0, 255, 255, 255, 255, 255, 255]);
        assert_eq!(&px[8..], &[255, 0, 0, 255, 0, 255, 0, 255]);
        // the same with RLE (type 10), top left corner: one repeat packet and one raw packet
        let mut t = vec![0u8, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 32, 0x28];
        t.extend([0x81, 1, 2, 3, 200, 0x01, 9, 9, 9, 50, 7, 7, 7, 60]);
        let (_, _, px) = tga(&t).unwrap();
        assert_eq!(&px[..8], &[3, 2, 1, 200, 3, 2, 1, 200]);
        assert_eq!(&px[12..], &[7, 7, 7, 60]);
        // downscaling
        let (w, h, px) = downscale(vec![255; 4 * 4 * 4], 4, 4, 2);
        assert_eq!((w, h, px.len()), (2, 2, 16));
        assert!(handles(Path::new("a.PSD")) && handles(Path::new("b.tga")) && !handles(Path::new("c.png")));
    }

    #[test]
    fn external_decoder() {
        // the “decoder” is cmd copy: a PNG with a foreign extension is copied to {out}
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
            0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let dir = std::env::temp_dir().join(format!("teka-dec-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("знімок.xyz");
        std::fs::write(&f, PNG).unwrap();
        let d = ExtDecoder { exts: "xyz, qqq".into(), program: "cmd".into(), args: r#"/c copy /y "{in}" "{out}" >nul"#.into(), on: true, ..Default::default() };
        assert!(d.matches(&f) && !d.matches(Path::new("a.png")));
        set_ext(&[d.clone()]);
        assert!(ext_for(&f).is_some() && ext_for(Path::new("a.psd")).is_none());
        let img = crate::imaging::decode_file(&f, Some(64)).unwrap();
        assert_eq!((img.width, img.height), (1, 1));
        let img = crate::imaging::decode_for(&f, PNG, Some(64)).unwrap();
        assert_eq!(img.width, 1);
        let bad = ExtDecoder { program: "немає-такої-програми.exe".into(), ..d };
        assert!(run_ext(&bad, &f, None).is_err());
        set_ext(&[]);
        let _ = std::fs::remove_file(&f);
        let _ = std::fs::remove_dir(&dir);
    }
}
