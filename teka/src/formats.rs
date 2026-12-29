//! Small own decoders of formats Windows has no codec for: PNM, PCX, QOI, Radiance HDR, DDS that WIC refuses (uncompressed,
//! half floats, BC4/BC5), and the ready picture inside ICNS, Krita and OpenRaster files. Every function takes the whole
//! file and gives (width, height, RGBA); damaged data gives an error, never a panic.

type Pix = Result<(u32, u32, Vec<u8>), String>;

fn bad() -> String {
    crate::i18n::t("Зображення пошкоджене").into()
}

fn unknown() -> String {
    crate::i18n::t("Такий різновид формату не підтримується").into()
}

/// The size of the result in bytes; too large or empty — an error (a damaged header must not ask for gigabytes).
fn room(w: u32, h: u32) -> Result<usize, String> {
    let n = w as u64 * h as u64;
    if n == 0 || n > 400_000_000 {
        return Err(bad());
    }
    Ok(n as usize * 4)
}

/// Room for `n` bytes; when there is not enough memory it is an error and not the end of Teka.
pub fn buf(n: usize) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| crate::errtext::io(&std::io::ErrorKind::OutOfMemory.into()))?;
    Ok(v)
}

/// `buf` for a picture of which the file has to hold `least` bytes: a header alone must not take gigabytes.
fn out_of(d: &[u8], least: usize, size: usize) -> Result<Vec<u8>, String> {
    if least > d.len() { Err(bad()) } else { buf(size) }
}

fn le16(d: &[u8], at: usize) -> Result<u32, String> {
    Ok(u16::from_le_bytes(d.get(at..at + 2).ok_or_else(bad)?.try_into().unwrap()) as u32)
}

fn le32(d: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(d.get(at..at + 4).ok_or_else(bad)?.try_into().unwrap()))
}

fn be32(d: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_be_bytes(d.get(at..at + 4).ok_or_else(bad)?.try_into().unwrap()))
}

/// PBM, PGM, PPM (text and binary, 8 and 16 bits) and PAM.
pub fn pnm(d: &[u8]) -> Pix {
    let kind = match d {
        [b'P', k @ b'1'..=b'7', ..] => k - b'0',
        _ => return Err(bad()),
    };
    let mut at = 2;
    // the next word, past spaces and comments
    let word = |at: &mut usize| -> Result<String, String> {
        loop {
            match d.get(*at) {
                Some(b'#') => while d.get(*at).is_some_and(|c| *c != b'\n') { *at += 1 },
                Some(c) if c.is_ascii_whitespace() => *at += 1,
                Some(_) => break,
                None => return Err(bad()),
            }
        }
        let from = *at;
        while d.get(*at).is_some_and(|c| !c.is_ascii_whitespace()) {
            *at += 1;
        }
        Ok(String::from_utf8_lossy(&d[from..*at]).into_owned())
    };
    let num = |s: String| s.parse::<u32>().map_err(|_| bad());
    let (w, h, max, ch) = if kind == 7 {
        let (mut w, mut h, mut max, mut ch) = (0, 0, 255, 0);
        loop {
            match word(&mut at)?.as_str() {
                "WIDTH" => w = num(word(&mut at)?)?,
                "HEIGHT" => h = num(word(&mut at)?)?,
                "MAXVAL" => max = num(word(&mut at)?)?,
                "DEPTH" => ch = num(word(&mut at)?)? as usize,
                "TUPLTYPE" => { word(&mut at)?; }
                "ENDHDR" => break,
                _ => return Err(bad()),
            }
        }
        (w, h, max, ch)
    } else {
        let (w, h) = (num(word(&mut at)?)?, num(word(&mut at)?)?);
        (w, h, if matches!(kind, 1 | 4) { 1 } else { num(word(&mut at)?)? }, if matches!(kind, 3 | 6) { 3 } else { 1 })
    };
    let size = room(w, h)?;
    if !(1..=65535).contains(&max) || !(1..=4).contains(&ch) {
        return Err(bad());
    }
    let n = w as usize * h as usize;
    let least = match kind {
        1 => n,
        2 | 3 => n * ch * 2 - 1,
        4 => (w as usize).div_ceil(8) * h as usize,
        _ => n * ch * if max > 255 { 2 } else { 1 },
    };
    let mut out = out_of(d, least, size)?;
    let mut put = |v: &[u32]| {
        let c = |i: usize| (v[i].min(max) * 255 / max) as u8;
        out.extend_from_slice(&match ch {
            1 => [c(0), c(0), c(0), 255],
            2 => [c(0), c(0), c(0), c(1)],
            3 => [c(0), c(1), c(2), 255],
            _ => [c(0), c(1), c(2), c(3)],
        });
    };
    match kind {
        1 => {
            // digits may stand without spaces; 1 is black
            let mut bits = d[at..].iter().filter(|c| matches!(c, b'0' | b'1'));
            for _ in 0..n {
                put(&[(*bits.next().ok_or_else(bad)? == b'0') as u32]);
            }
        }
        2 | 3 => {
            for _ in 0..n {
                let mut v = [0u32; 4];
                for x in v.iter_mut().take(ch) {
                    *x = num(word(&mut at)?)?;
                }
                put(&v);
            }
        }
        4 => {
            let row = (w as usize).div_ceil(8);
            let px = d.get(at + 1..at + 1 + row * h as usize).ok_or_else(bad)?;
            for r in px.chunks_exact(row) {
                for x in 0..w as usize {
                    put(&[(r[x / 8] >> (7 - x % 8) & 1 == 0) as u32]);
                }
            }
        }
        _ => {
            let b = if max > 255 { 2 } else { 1 };
            let px = d.get(at + 1..at + 1 + n * ch * b).ok_or_else(bad)?;
            for p in px.chunks_exact(ch * b) {
                let mut v = [0u32; 4];
                for (x, c) in v.iter_mut().zip(p.chunks_exact(b)) {
                    *x = c.iter().fold(0, |a, y| a << 8 | *y as u32);
                }
                put(&v);
            }
        }
    }
    Ok((w, h, out))
}

/// PCX: 1, 2, 4 and 8 bits with a palette, 24 bits.
pub fn pcx(d: &[u8]) -> Pix {
    if d.len() < 128 || d[0] != 10 {
        return Err(bad());
    }
    let (bits, planes, row) = (d[3] as usize, d[65] as usize, le16(d, 66)? as usize);
    let (w, h) = ((le16(d, 8)? + 1).checked_sub(le16(d, 4)?).ok_or_else(bad)?, (le16(d, 10)? + 1).checked_sub(le16(d, 6)?).ok_or_else(bad)?);
    let size = room(w, h)?;
    if !matches!((bits, planes), (1, 1..=4) | (2, 1) | (4, 1) | (8, 1) | (8, 3) | (8, 4)) {
        return Err(unknown());
    }
    let line = row * planes;
    let want = line * h as usize;
    if row * 8 < w as usize * bits || want > size * 2 + 1024 {
        return Err(bad());
    }
    // (two bytes give 63 at most)
    let mut px = out_of(d, want / 32, want + 63)?;
    let mut at = 128;
    while px.len() < want {
        let b = *d.get(at).ok_or_else(bad)?;
        at += 1;
        if d[2] == 1 && b >= 0xC0 {
            let v = *d.get(at).ok_or_else(bad)?;
            at += 1;
            px.extend(std::iter::repeat_n(v, (b & 0x3F) as usize));
        } else {
            px.push(b);
        }
    }
    let pal: &[u8] = if bits == 8 && planes == 1 { d.len().checked_sub(768).and_then(|p| d.get(p..)).ok_or_else(bad)? } else { &d[16..64] };
    let mut out = buf(size)?;
    for r in px[..want].chunks_exact(line) {
        for x in 0..w as usize {
            if planes >= 3 && bits == 8 {
                out.extend_from_slice(&[r[x], r[row + x], r[2 * row + x], 255]);
                continue;
            }
            let i = match bits {
                8 => r[x] as usize,
                1 => (0..planes).map(|p| ((r[p * row + x / 8] >> (7 - x % 8) & 1) as usize) << p).sum(),
                _ => {
                    let per = 8 / bits;
                    (r[x / per] >> (8 - bits - x % per * bits)) as usize & ((1 << bits) - 1)
                }
            };
            if bits == 1 && planes == 1 {
                let v = if i == 1 { 255 } else { 0 };
                out.extend_from_slice(&[v, v, v, 255]);
            } else {
                let c = pal.get(i * 3..i * 3 + 3).ok_or_else(bad)?;
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    Ok((w, h, out))
}

/// QOI — “Quite OK Image”.
pub fn qoi(d: &[u8]) -> Pix {
    if !d.starts_with(b"qoif") {
        return Err(bad());
    }
    let (w, h) = (be32(d, 4)?, be32(d, 8)?);
    let size = room(w, h)?;
    let mut seen = [[0u8; 4]; 64];
    let mut p = [0u8, 0, 0, 255];
    let mut out = out_of(d, size / 4 / 62, size)?;
    let mut at = 14;
    let mut next = || {
        at += 1;
        d.get(at - 1).copied().ok_or_else(bad)
    };
    while out.len() < size {
        let b = next()?;
        let mut run = 1;
        match b {
            0xFE => p = [next()?, next()?, next()?, p[3]],
            0xFF => p = [next()?, next()?, next()?, next()?],
            _ => match b >> 6 {
                0 => p = seen[b as usize],
                1 => {
                    for (c, s) in p.iter_mut().zip([4, 2, 0]) {
                        *c = c.wrapping_add(b >> s & 3).wrapping_sub(2);
                    }
                }
                2 => {
                    let (g, x) = ((b & 63).wrapping_sub(32), next()?);
                    p[0] = p[0].wrapping_add(g).wrapping_sub(8).wrapping_add(x >> 4);
                    p[1] = p[1].wrapping_add(g);
                    p[2] = p[2].wrapping_add(g).wrapping_sub(8).wrapping_add(x & 15);
                }
                _ => run = (b & 63) as usize + 1,
            },
        }
        let k = p[0] as usize * 3 + p[1] as usize * 5 + p[2] as usize * 7 + p[3] as usize * 11;
        seen[k % 64] = p;
        for _ in 0..run.min((size - out.len()) / 4) {
            out.extend_from_slice(&p);
        }
    }
    Ok((w, h, out))
}

/// Light 0…∞ → the screen: bright places are pressed together, not cut off.
fn tone(v: f32) -> u8 {
    let v = if v.is_finite() { v.max(0.0) } else { 1.0 };
    let v = if v <= 0.8 { v } else { 0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp()) };
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// Radiance HDR (RGBE).
pub fn hdr(d: &[u8]) -> Pix {
    if !d.starts_with(b"#?") {
        return Err(bad());
    }
    let end = d.windows(2).position(|x| x == b"\n\n").ok_or_else(bad)? + 2;
    let len = d[end..].iter().position(|c| *c == b'\n').ok_or_else(bad)?;
    let line = String::from_utf8_lossy(&d[end..end + len]).into_owned();
    let f: Vec<&str> = line.split_whitespace().collect();
    // the usual order of rows only
    let ["-Y", h, "+X", w] = f[..] else { return Err(unknown()) };
    let (w, h) = (w.parse::<u32>().map_err(|_| bad())?, h.parse::<u32>().map_err(|_| bad())?);
    let size = room(w, h)?;
    let mut at = end + len + 1;
    let mut out = out_of(d, size / 4 / 32, size)?;
    let wide = w as usize;
    let mut row = vec![0u8; wide * 4];
    for _ in 0..h {
        let head = d.get(at..at + 4).ok_or_else(bad)?;
        if head[0] == 2 && head[1] == 2 && (head[2] as usize) << 8 | head[3] as usize == wide && (8..32768).contains(&wide) {
            at += 4;
            for c in 0..4 {
                let mut x = 0;
                while x < wide {
                    let n = *d.get(at).ok_or_else(bad)? as usize;
                    at += 1;
                    let (n, same) = if n > 128 { (n - 128, true) } else { (n, false) };
                    if n == 0 || x + n > wide {
                        return Err(bad());
                    }
                    for i in 0..n {
                        row[(x + i) * 4 + c] = *d.get(at + if same { 0 } else { i }).ok_or_else(bad)?;
                    }
                    at += if same { 1 } else { n };
                    x += n;
                }
            }
        } else {
            row.copy_from_slice(d.get(at..at + wide * 4).ok_or_else(bad)?);
            at += wide * 4;
        }
        for p in row.chunks_exact(4) {
            let k = if p[3] == 0 { 0.0 } else { 2f32.powi(p[3] as i32 - 136) };
            out.extend_from_slice(&[tone(p[0] as f32 * k), tone(p[1] as f32 * k), tone(p[2] as f32 * k), 255]);
        }
    }
    Ok((w, h, out))
}

fn half(v: u16) -> f32 {
    let (s, e, m) = (if v >> 15 == 1 { -1.0 } else { 1.0 }, (v >> 10 & 31) as i32, (v & 1023) as f32);
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

/// One channel of a BC4/BC5 block.
fn bc4(b: &[u8]) -> [u8; 16] {
    let (p, q) = (b[0] as u32, b[1] as u32);
    let mut c = [p, q, 0, 0, 0, 0, 0, 255];
    for i in 1..if p > q { 7 } else { 5 } {
        c[i as usize + 1] = if p > q { (p * (7 - i) + q * i) / 7 } else { (p * (5 - i) + q * i) / 5 };
    }
    let bits = b[2..8].iter().rev().fold(0u64, |a, x| a << 8 | *x as u64);
    std::array::from_fn(|i| c[(bits >> (3 * i) & 7) as usize] as u8)
}

/// DDS that Windows does not take. `None` — an ordinary DXT texture: Windows decodes it.
pub fn dds(d: &[u8]) -> Option<Pix> {
    if d.len() < 128 || !d.starts_with(b"DDS ") {
        return Some(Err(bad()));
    }
    let (flags, four, dxgi) = (le32(d, 80).ok()?, &d[84..88], le32(d, 128).unwrap_or(0));
    enum K {
        Masks(usize, [u32; 4]),
        Half,
        Bc(usize),
    }
    let dx10 = flags & 4 != 0 && four == b"DX10";
    let kind = if dx10 {
        match dxgi {
            10 => K::Half,
            28 | 29 => K::Masks(4, [0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000]),
            87 | 91 => K::Masks(4, [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000]),
            88 | 93 => K::Masks(4, [0xFF_0000, 0xFF00, 0xFF, 0]),
            61 => K::Masks(1, [0xFF, 0, 0, 0]),
            80 => K::Bc(1),
            83 => K::Bc(2),
            71 | 72 | 74 | 75 | 77 | 78 => return None,
            _ => return Some(Err(unknown())),
        }
    } else if flags & 4 != 0 {
        match four {
            [113, 0, 0, 0] => K::Half,
            b"ATI1" | b"BC4U" => K::Bc(1),
            b"ATI2" | b"BC5U" => K::Bc(2),
            b"DXT1" | b"DXT2" | b"DXT3" | b"DXT4" | b"DXT5" => return None,
            _ => return Some(Err(unknown())),
        }
    } else {
        let bytes = le32(d, 88).ok()? as usize / 8;
        if !(1..=4).contains(&bytes) {
            return Some(Err(unknown()));
        }
        let m = |i: usize| le32(d, 92 + i * 4).unwrap_or(0);
        K::Masks(bytes, [m(0), m(1), m(2), if flags & 3 != 0 { m(3) } else { 0 }])
    };
    let go = || -> Pix {
        let (w, h) = (le32(d, 16)?, le32(d, 12)?);
        let size = room(w, h)?;
        let px = &d[if dx10 { 148.min(d.len()) } else { 128 }..];
        let n = w as usize * h as usize;
        let least = match kind {
            K::Masks(b, _) => n * b,
            K::Half => n * 8,
            K::Bc(ch) => w.div_ceil(4) as usize * h.div_ceil(4) as usize * 8 * ch,
        };
        let mut out = out_of(px, least, size)?;
        match kind {
            K::Masks(b, m) => {
                let grey = m[1] == 0 && m[2] == 0;
                for p in px.get(..n * b).ok_or_else(bad)?.chunks_exact(b) {
                    let v = p.iter().rev().fold(0u32, |a, x| a << 8 | *x as u32);
                    let c = |i: usize| if m[i] == 0 { 0 } else { let s = m[i].trailing_zeros(); ((v & m[i]) >> s) as u64 * 255 / (m[i] >> s) as u64 };
                    let a = if m[3] == 0 { 255 } else { c(3) as u8 };
                    out.extend_from_slice(&if grey { [c(0) as u8, c(0) as u8, c(0) as u8, a] } else { [c(0) as u8, c(1) as u8, c(2) as u8, a] });
                }
            }
            K::Half => {
                for p in px.get(..n * 8).ok_or_else(bad)?.chunks_exact(8) {
                    let c = |i: usize| half(u16::from_le_bytes([p[i * 2], p[i * 2 + 1]]));
                    let a = c(3);
                    out.extend_from_slice(&[tone(c(0)), tone(c(1)), tone(c(2)), (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8]);
                }
            }
            K::Bc(ch) => {
                out.resize(size, 255);
                let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
                let blocks = px.get(..bw * bh * 8 * ch).ok_or_else(bad)?;
                for (i, b) in blocks.chunks_exact(8 * ch).enumerate() {
                    let r = bc4(b);
                    let g = if ch == 2 { bc4(&b[8..]) } else { r };
                    for k in 0..16 {
                        let (x, y) = (i % bw * 4 + k % 4, i / bw * 4 + k / 4);
                        if x < w as usize && y < h as usize {
                            let o = (y * w as usize + x) * 4;
                            // two channels are a normal map: the third follows from them
                            let z = if ch == 2 {
                                let (p, q) = (r[k] as f32 / 127.5 - 1.0, g[k] as f32 / 127.5 - 1.0);
                                (((1.0 - p * p - q * q).max(0.0).sqrt() + 1.0) * 127.5) as u8
                            } else {
                                r[k]
                            };
                            out[o..o + 3].copy_from_slice(&[r[k], g[k], z]);
                        }
                    }
                }
            }
        }
        Ok((w, h, out))
    };
    Some(go())
}

/// Is it a Windows icon or cursor, and if its largest picture is a PNG — the PNG itself (Windows does not open small ones).
pub fn ico(d: &[u8]) -> Option<Option<&[u8]>> {
    if !matches!(d.get(..4)?, [0, 0, 1 | 2, 0]) {
        return None;
    }
    // the size 0 means 256; of equal ones the heavier has more colours
    let side = |b: u8| if b == 0 { 256 } else { b as u32 };
    let n = le16(d, 4).ok()?;
    let best = (0..n).filter_map(|i| { let e = d.get(6 + i as usize * 16..22 + i as usize * 16)?; Some((side(e[0]) * side(e[1]), le32(e, 8).ok()?, le32(e, 12).ok()?)) }).max()?;
    let data = d.get(best.2 as usize..best.2 as usize + best.1 as usize)?;
    Some(data.starts_with(&[0x89, b'P', b'N', b'G']).then_some(data))
}

/// The largest PNG inside an Apple icon file.
pub fn icns(d: &[u8]) -> Option<&[u8]> {
    let mut at = 8;
    let mut best: Option<(u32, &[u8])> = None;
    while d.starts_with(b"icns") && at + 8 <= d.len() {
        let n = be32(d, at + 4).ok()? as usize;
        let part = d.get(at + 8..at + n.max(8))?;
        if part.starts_with(&[0x89, b'P', b'N', b'G']) {
            let w = be32(part, 16).ok()?;
            if best.is_none_or(|b| w > b.0) {
                best = Some((w, part));
            }
        }
        at += n.max(8);
    }
    best.map(|b| b.1)
}

/// The ready picture of a Krita or OpenRaster drawing (both are ZIP files).
pub fn merged(d: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(d)).ok()?;
    let mut out = Vec::new();
    z.by_name("mergedimage.png").ok()?.take(1 << 28).read_to_end(&mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn png(d: &[u8]) -> (u32, u32, Vec<u8>) {
        let i = crate::imaging::decode_bytes(d, None).unwrap();
        (i.width, i.height, i.rgba)
    }

    fn open(name: &str, d: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        crate::decoders::decode(Path::new(name), d, None).map(|i| (i.width, i.height, i.rgba))
    }

    /// A DDS header: the format and the masks.
    fn dds_head(w: u32, h: u32, flags: u32, four: &[u8; 4], bits: u32, masks: [u32; 4]) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[..4].copy_from_slice(b"DDS ");
        d[88 - 4..88].copy_from_slice(four);
        for (at, v) in [(4, 124), (12, h), (16, w), (76, 32), (80, flags), (88, bits), (92, masks[0]), (96, masks[1]), (100, masks[2]), (104, masks[3])] {
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        d
    }

    /// Files written by another program give the same pixels as the PNG of the same picture.
    #[test]
    fn same_as_png() {
        crate::win::com_init();
        let (full, pal, bw) = (png(include_bytes!("../assets/test/fmt.png")), png(include_bytes!("../assets/test/fmt8.png")), png(include_bytes!("../assets/test/fmt1.png")));
        assert_eq!((full.0, full.1), (25, 17));
        for (name, d, want) in [
            ("a.pcx", &include_bytes!("../assets/test/fmt.pcx")[..], &full),
            ("a.PPM", include_bytes!("../assets/test/fmt.ppm"), &full),
            ("a.qoi", include_bytes!("../assets/test/fmt.qoi"), &full),
            ("a.dds", include_bytes!("../assets/test/fmt.dds"), &full),
            ("b.pcx", include_bytes!("../assets/test/fmt8.pcx"), &pal),
            ("c.pcx", include_bytes!("../assets/test/fmt1.pcx"), &bw),
            ("c.pbm", include_bytes!("../assets/test/fmt1.pbm"), &bw),
        ] {
            assert!(crate::imaging::is_image(Path::new(name)), "{name}");
            assert!(open(name, d).unwrap() == *want, "{name}");
        }
    }

    #[test]
    fn made_by_hand() {
        crate::win::com_init();
        assert_eq!(pnm(b"P2 # a comment\n2 1\n4\n0 2").unwrap().2, [0, 0, 0, 255, 127, 127, 127, 255]);
        assert_eq!(pnm(b"P1\n2 1\n10").unwrap().2, [0, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(pnm(b"P5 1 1 65535\n\x80\x00").unwrap().2, [127, 127, 127, 255]);
        assert_eq!(pnm(b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n\x01\x02\x03\x04").unwrap().2, [1, 2, 3, 4]);
        // light 1.0, 0 and very bright
        let h = hdr(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 3\n\x80\x00\x00\x81\x00\x00\x00\x00\xff\xff\xff\x90").unwrap();
        assert!(h.2[0] > 220 && h.2[1] == 0 && h.2[4..8] == [0, 0, 0, 255] && h.2[8..11] == [255, 255, 255], "{:?}", h.2);
        // half floats: 0.5, 1.0, 0, opaque
        let mut d = dds_head(1, 1, 4, &[113, 0, 0, 0], 0, [0; 4]);
        for v in [0x3800u16, 0x3C00, 0, 0x3C00] {
            d.extend(v.to_le_bytes());
        }
        let p = dds(&d).unwrap().unwrap().2;
        assert!((p[0] as i32 - 188).abs() < 2 && p[1] > 230 && p[2] == 0 && p[3] == 255, "{p:?}");
        // 16 bits 5-6-5
        let mut d = dds_head(1, 1, 64, &[0; 4], 16, [0xF800, 0x7E0, 0x1F, 0]);
        d.extend(0xF81Fu16.to_le_bytes());
        assert_eq!(dds(&d).unwrap().unwrap().2, [255, 0, 255, 255]);
        // BC4: the first colour everywhere
        let mut d = dds_head(3, 2, 4, b"ATI1", 0, [0; 4]);
        d.extend([200, 10, 0, 0, 0, 0, 0, 0]);
        assert_eq!(dds(&d).unwrap().unwrap().2[..4], [200, 200, 200, 255]);
        assert!(dds(&dds_head(4, 4, 4, b"DXT5", 0, [0; 4])).is_none(), "Windows does it");
        // the picture inside
        let inner = include_bytes!("../assets/test/fmt.png");
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file("mergedimage.png", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, inner).unwrap();
        assert_eq!(open("a.kra", &z.finish().unwrap().into_inner()).unwrap(), png(inner));
        let mut i = b"icns\0\0\0\0ic07".to_vec();
        i.extend((inner.len() as u32 + 8).to_be_bytes());
        i.extend(inner);
        assert_eq!(open("a.icns", &i).unwrap(), png(inner));
    }

    /// An icon shows its largest picture, also when Windows cannot open that one.
    #[test]
    fn largest_of_an_icon() {
        crate::win::com_init();
        let d = include_bytes!("../assets/test/two.ico");
        assert!(matches!(ico(d), Some(Some(_))));
        let i = crate::imaging::decode_bytes(d, None).unwrap();
        assert_eq!((i.width, i.height), (48, 48));
        assert!(ico(&d[..20]).is_none() && ico(b"").is_none());
    }

    /// Damaged files: an error or a picture, but no panic and no gigabytes.
    #[test]
    fn damaged_files() {
        crate::win::com_init();
        let hdr = b"#?RADIANCE\n\n-Y 1 +X 8\n\x02\x02\x00\x08\x88\x40\x88\x40\x88\x40\x88\x81".to_vec();
        assert!(super::hdr(&hdr).is_ok());
        let mut half = dds_head(2, 2, 4, &[113, 0, 0, 0], 0, [0; 4]);
        half.extend([0u8; 32]);
        let mut bc5 = dds_head(5, 5, 4, b"ATI2", 0, [0; 4]);
        bc5.extend([7u8; 64]);
        for (name, d) in [
            ("a.pcx", &include_bytes!("../assets/test/fmt.pcx")[..]),
            ("a.pcx", include_bytes!("../assets/test/fmt8.pcx")),
            ("a.pcx", include_bytes!("../assets/test/fmt1.pcx")),
            ("a.ppm", include_bytes!("../assets/test/fmt.ppm")),
            ("a.pbm", include_bytes!("../assets/test/fmt1.pbm")),
            ("a.qoi", include_bytes!("../assets/test/fmt.qoi")),
            ("a.dds", include_bytes!("../assets/test/fmt.dds")),
            ("a.dds", &half),
            ("a.dds", &bc5),
            ("a.hdr", &hdr),
        ] {
            for cut in (0..d.len().min(400)).step_by(3) {
                let _ = open(name, &d[..cut]);
            }
            let mut r = 12345u32;
            for _ in 0..250 {
                let mut b = d.to_vec();
                for _ in 0..3 {
                    r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let at = (r >> 8) as usize % b.len().min(180);
                    b[at] = (r >> 24) as u8;
                }
                let _ = open(name, &b);
            }
        }
    }
}
