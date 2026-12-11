//! Перелік файлів RAR — лише із заголовків (0.46.1). Бібліотека Windows, щоб дійти до наступного
//! елемента суцільного (solid) архіву, розпаковує все перед ним: 1 ГБ — понад 4 с. Тут вміст
//! пропускається, тож перелік готовий за частки секунди за будь-якого розміру.
//! Формат — https://www.rarlab.com/technote.htm (RAR 5) і technote старих версій (RAR 2.9–4).

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// (шлях через «/», тека?, розмір, час).
pub type Row = (String, bool, u64, Option<SystemTime>);

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// Назви зашифровано — потрібен пароль.
    Locked,
    /// Не RAR або незнайомий різновид — хай читає бібліотека.
    Unknown,
}

pub struct Listing {
    pub rows: Vec<Row>,
    pub solid: bool,
}

const SIG5: &[u8] = b"Rar!\x1A\x07\x01\x00";
const SIG4: &[u8] = b"Rar!\x1A\x07\x00";
/// Найбільший заголовок за форматом — 2 МБ.
const MAX_HEAD: u64 = 2 << 20;

pub fn list(p: &Path) -> Result<Listing, Fail> {
    let f = std::fs::File::open(p).map_err(|_| Fail::Unknown)?;
    let len = f.metadata().map_err(|_| Fail::Unknown)?.len();
    parse(BufReader::new(f), len)
}

pub fn parse<R: Read + Seek>(mut r: BufReader<R>, len: u64) -> Result<Listing, Fail> {
    let mut sig = [0u8; 8];
    r.read_exact(&mut sig).map_err(|_| Fail::Unknown)?;
    if sig == SIG5 {
        v5(r, len)
    } else if sig[..7] == *SIG4 {
        r.seek(SeekFrom::Start(7)).map_err(|_| Fail::Unknown)?;
        v4(r, len)
    } else {
        Err(Fail::Unknown)
    }
}

/// Послідовне читання полів заголовка; вихід за межі — `None`.
struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    /// Число змінної довжини RAR 5: по 7 бітів у байті.
    fn vint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            v |= ((b & 0x7F) as u64).checked_shl(i * 7)?;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
}

fn clean(name: String) -> String {
    name.replace('\\', "/").trim_matches('/').to_string()
}

fn unix(t: u32) -> Option<SystemTime> {
    Some(UNIX_EPOCH + Duration::from_secs(t as u64))
}

fn filetime(t: u64) -> Option<SystemTime> {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let t = t.checked_sub(EPOCH_DIFF)?;
    UNIX_EPOCH.checked_add(Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100))
}

/// Пропустити вміст; «назад» зіпсоване число вести не може.
fn skip<R: Read + Seek>(r: &mut BufReader<R>, n: u64) -> Result<(), Fail> {
    i64::try_from(n).ok().and_then(|n| r.seek_relative(n).ok()).ok_or(Fail::Unknown)
}

// ---------------------------------------------------------------- RAR 5

fn v5<R: Read + Seek>(mut r: BufReader<R>, len: u64) -> Result<Listing, Fail> {
    let mut out = Listing { rows: Vec::new(), solid: false };
    let mut pos = 8u64;
    while pos + 7 < len {
        // CRC32 (4) і розмір заголовка (vint до 3 байтів)
        let mut crc = [0u8; 4];
        if r.read_exact(&mut crc).is_err() {
            break;
        }
        let (mut size, mut used) = (0u64, 0u64);
        loop {
            let mut b = [0u8; 1];
            r.read_exact(&mut b).map_err(|_| Fail::Unknown)?;
            size |= ((b[0] & 0x7F) as u64) << (7 * used);
            used += 1;
            if b[0] & 0x80 == 0 {
                break;
            }
            if used == 3 {
                return Err(Fail::Unknown);
            }
        }
        if size == 0 || size > MAX_HEAD {
            return Err(Fail::Unknown);
        }
        let mut h = vec![0u8; size as usize];
        if r.read_exact(&mut h).is_err() {
            break;
        }
        let (kind, data) = block5(&mut Cur(&h), &mut out).ok_or(Fail::Unknown)?;
        match kind {
            4 => return Err(Fail::Locked),
            5 => break,
            _ => {}
        }
        pos = (pos + 4 + used + size).checked_add(data).ok_or(Fail::Unknown)?;
        if pos > len {
            break; // архів обірваний або далі — наступний том
        }
        skip(&mut r, data)?;
    }
    Ok(out)
}

/// Один блок: тип і розмір даних після заголовка.
fn block5(c: &mut Cur, out: &mut Listing) -> Option<(u64, u64)> {
    let kind = c.vint()?;
    let flags = c.vint()?;
    let extra = if flags & 1 != 0 { c.vint()? as usize } else { 0 };
    let data = if flags & 2 != 0 { c.vint()? } else { 0 };
    if kind == 1 {
        out.solid = c.vint()? & 4 != 0;
    }
    // 0x08 — продовження файлу з попереднього тому: його вже показано там
    if kind != 2 || flags & 8 != 0 {
        return Some((kind, data));
    }
    let ff = c.vint()?;
    let size = c.vint()?;
    c.vint()?; // атрибути
    let mut time = if ff & 2 != 0 { unix(c.u32()?) } else { None };
    if ff & 4 != 0 {
        c.u32()?; // CRC32 вмісту
    }
    c.vint()?; // стиснення
    c.vint()?; // система
    let n = c.vint()? as usize;
    let name = String::from_utf8_lossy(c.take(n)?).into_owned();
    let mut link = false;
    let mut ex = Cur(c.0.get(c.0.len().checked_sub(extra)?..)?);
    while !ex.0.is_empty() {
        let n = ex.vint()? as usize;
        let mut rec = Cur(ex.take(n)?);
        match rec.vint()? {
            3 => {
                let f = rec.vint()?;
                if f & 2 != 0 {
                    time = if f & 1 != 0 { unix(rec.u32()?) } else { filetime(rec.u64()?) };
                }
            }
            5 => link = true,
            _ => {}
        }
    }
    let name = clean(name);
    if !name.is_empty() && !link {
        out.rows.push((name, ff & 1 != 0, if ff & 8 != 0 { 0 } else { size }, time));
    }
    Some((kind, data))
}

// ---------------------------------------------------------------- RAR 2.9–4

fn v4<R: Read + Seek>(mut r: BufReader<R>, len: u64) -> Result<Listing, Fail> {
    let mut out = Listing { rows: Vec::new(), solid: false };
    let mut pos = 7u64;
    while pos + 7 <= len {
        let mut b = [0u8; 7];
        if r.read_exact(&mut b).is_err() {
            break;
        }
        let (kind, flags, size) = (b[2], u16::from_le_bytes([b[3], b[4]]), u16::from_le_bytes([b[5], b[6]]) as u64);
        if size < 7 {
            return Err(Fail::Unknown);
        }
        let mut h = vec![0u8; size as usize - 7];
        if r.read_exact(&mut h).is_err() {
            break;
        }
        let data = match kind {
            0x73 => {
                if flags & 0x80 != 0 {
                    return Err(Fail::Locked);
                }
                out.solid = flags & 8 != 0;
                0
            }
            0x74 | 0x7A => file4(&mut Cur(&h), kind, flags, &mut out).ok_or(Fail::Unknown)?,
            0x7B => break,
            0x72..=0x7F if flags & 0x8000 != 0 => Cur(&h).u32().ok_or(Fail::Unknown)? as u64,
            0x72..=0x7F => 0,
            _ => return Err(Fail::Unknown),
        };
        pos = (pos + size).checked_add(data).ok_or(Fail::Unknown)?;
        if pos > len {
            break;
        }
        skip(&mut r, data)?;
    }
    Ok(out)
}

/// Заголовок файлу (0x74) чи службового запису (0x7A); повертає розмір стиснених даних.
fn file4(c: &mut Cur, kind: u8, flags: u16, out: &mut Listing) -> Option<u64> {
    let mut pack = c.u32()? as u64;
    let mut size = c.u32()? as u64;
    c.take(5)?; // система, CRC32
    let dos = c.u32()?;
    c.take(2)?; // версія, метод
    let n = c.u16()? as usize;
    c.u32()?; // атрибути
    if flags & 0x100 != 0 {
        pack |= (c.u32()? as u64) << 32;
        size |= (c.u32()? as u64) << 32;
    }
    let raw = c.take(n)?;
    // 0x01 — продовження з попереднього тому
    if kind == 0x74 && flags & 1 == 0 {
        let name = clean(name4(raw, flags & 0x200 != 0));
        let (d, t) = ((dos >> 16) as u16, dos as u16);
        let time = crate::win::local_to_system(1980 + (d >> 9), (d >> 5) & 15, d & 31, t >> 11, (t >> 5) & 63, (t & 31) * 2);
        if !name.is_empty() {
            let is_dir = flags & 0xE0 == 0xE0;
            out.rows.push((name, is_dir, if is_dir { 0 } else { size }, time));
        }
    }
    Some(pack)
}

/// Назва: «звичайна» (OEM або UTF-8), а з прапорцем Unicode — ще й стиснений UTF-16 після нуля.
fn name4(raw: &[u8], unicode: bool) -> String {
    let cut = raw.iter().position(|&b| b == 0);
    let Some(cut) = cut.filter(|_| unicode) else {
        return match std::str::from_utf8(raw) {
            Ok(s) => s.to_string(),
            Err(_) => crate::win::decode_cp(raw, 1), // CP_OEMCP
        };
    };
    match utf16(&raw[..cut], &raw[cut + 1..]) {
        Some(w) => String::from_utf16_lossy(&w),
        None => String::from_utf8_lossy(&raw[..cut]).into_owned(),
    }
}

fn utf16(ascii: &[u8], enc: &[u8]) -> Option<Vec<u16>> {
    let mut c = Cur(enc);
    let hi = (c.u8()? as u16) << 8;
    let (mut flags, mut bits) = (0u8, 0u32);
    let mut out: Vec<u16> = Vec::new();
    while !c.0.is_empty() {
        if bits == 0 {
            flags = c.u8()?;
            bits = 8;
            if c.0.is_empty() {
                break;
            }
        }
        bits -= 2;
        match (flags >> bits) & 3 {
            0 => out.push(c.u8()? as u16),
            1 => out.push(c.u8()? as u16 | hi),
            2 => out.push(c.u16()?),
            _ => {
                let n = c.u8()?;
                let add = if n & 0x80 != 0 { Some(c.u8()?) } else { None };
                for _ in 0..(n & 0x7F) as usize + 2 {
                    let a = *ascii.get(out.len())?;
                    out.push(match add {
                        Some(k) => a.wrapping_add(k) as u16 | hi,
                        None => a as u16,
                    });
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(n: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("test").join(n)
    }

    /// Перелік збігається з тим, що читає бібліотека Windows.
    #[test]
    fn same_as_library() {
        for n in ["names4.rar", "names5.rar"] {
            let p = sample(n);
            let l = list(&p).ok().unwrap();
            let mut names: Vec<(&str, bool, u64)> = l.rows.iter().map(|r| (r.0.as_str(), r.1, r.2)).collect();
            names.sort();
            assert_eq!(names, [("Тека", true, 0), ("Тека/глибше", true, 0), ("Тека/глибше/б.txt", false, 12), ("а.txt", false, 12)], "{n}");
            assert!(l.rows.iter().all(|r| r.3.is_some()) && !l.solid);
            if crate::libarc::supports(&p) {
                let key = |v: &[Row]| {
                    let mut k: Vec<_> = v.iter().map(|r| (r.0.clone(), r.1, r.2, r.3.map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs() / 2))).collect();
                    k.sort();
                    k
                };
                assert_eq!(key(&crate::libarc::items(&p).unwrap()), key(&l.rows), "{n}");
            }
        }
    }

    /// Зіпсовані файли: без паніки й без нескінченного циклу.
    #[test]
    fn damaged() {
        let run = |b: &[u8]| parse(BufReader::new(std::io::Cursor::new(b)), b.len() as u64);
        for n in ["names4.rar", "names5.rar"] {
            let good = std::fs::read(sample(n)).unwrap();
            assert!(run(&good).is_ok());
            for i in 0..good.len() {
                let _ = run(&good[..i]);
                for x in [0u8, 0x7F, 0x80, 0xFF] {
                    let mut b = good.clone();
                    b[i] = x;
                    let _ = run(&b);
                }
            }
        }
        assert_eq!(run("не архів, а текст".as_bytes()).err(), Some(Fail::Unknown));
    }
}
