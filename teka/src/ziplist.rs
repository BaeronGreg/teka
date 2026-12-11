//! Зміст ZIP — власним читачем центрального каталогу (0.46.3). Бібліотека `zip` перед будь-якою дією
//! розбирає весь каталог по-своєму: 21 тис. елементів — 80 мс на відкриття і 140 мс на перелік, і так
//! щоразу, коли з архіву береться файл для перегляду. Тут каталог читається одним шматком, а розібраний
//! зміст останніх архівів лишається в пам'яті: перелік — мілісекунди, файл для перегляду — одразу з
//! його місця в архіві. Назви — так само, як їх бачить `zip` (ним розпаковується), інакше вибране не
//! знайшлося б. Чого тут немає (шифрування, рідкісні методи стиснення), — робить `zip`.
//! Формат — https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub struct Item {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub time: Option<SystemTime>,
    csize: u64,
    method: u16,
    flags: u16,
    crc: u32,
    /// Початок локального заголовка (уже з поправкою на дані перед архівом, як у SFX).
    offset: u64,
}

pub struct Index {
    pub items: Vec<Item>,
    by_name: HashMap<String, usize>,
}

type Key = (PathBuf, u64, Option<SystemTime>);

/// Зміст архіву; `None` — каталог незвичний, хай розбирає `zip`.
pub fn index(p: &Path) -> Option<Arc<Index>> {
    static SEEN: Mutex<Vec<(Key, Arc<Index>)>> = Mutex::new(Vec::new());
    let md = std::fs::metadata(p).ok()?;
    let key = (p.to_path_buf(), md.len(), md.modified().ok());
    if let Some(x) = SEEN.lock().unwrap().iter().find(|x| x.0 == key) {
        return Some(x.1.clone());
    }
    let ix = Arc::new(parse(&mut std::fs::File::open(p).ok()?, md.len())?);
    let mut s = SEEN.lock().unwrap();
    s.retain(|x| x.0 .0 != key.0);
    s.push((key, ix.clone()));
    if s.len() > 4 {
        s.remove(0);
    }
    Some(ix)
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

fn read_at<R: Read + Seek>(r: &mut R, pos: u64, n: usize) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0u8; n];
    r.read_exact(&mut b).ok()?;
    Some(b)
}

/// Найбільший центральний каталог, який читаємо в пам'ять (≈ 4 млн елементів).
const MAX_CD: u64 = 512 << 20;

pub fn parse<R: Read + Seek>(r: &mut R, len: u64) -> Option<Index> {
    // кінцевий запис: 22 байти + коментар до 64 КБ
    let tail = len.min(22 + 65535);
    let t = read_at(r, len - tail, tail as usize)?;
    let e = (0..t.len().saturating_sub(21)).rev().find(|&i| t[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let eocd_pos = len - tail + e as u64;
    let mut count = u16_at(&t, e + 10)? as u64;
    let mut cd_size = u32_at(&t, e + 12)? as u64;
    let mut cd_off = u32_at(&t, e + 16)? as u64;
    let base;
    if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
        // ZIP64: покажчик (20 байтів) перед кінцевим записом веде до більшого запису
        let loc_pos = eocd_pos.checked_sub(20)?;
        let loc = read_at(r, loc_pos, 20)?;
        if u32_at(&loc, 0)? != 0x0706_4b50 {
            return None;
        }
        let rec_off = u64_at(&loc, 8)?;
        let at = |pos: u64, r: &mut R| read_at(r, pos, 56).filter(|b| u32_at(b, 0) == Some(0x0606_4b50));
        let (rec, rec_pos) = match at(rec_off, r) {
            Some(b) => (b, rec_off),
            None => (at(loc_pos.checked_sub(56)?, r)?, loc_pos - 56),
        };
        count = u64_at(&rec, 32)?;
        cd_size = u64_at(&rec, 40)?;
        cd_off = u64_at(&rec, 48)?;
        base = rec_pos.checked_sub(cd_off.checked_add(cd_size)?)?;
    } else {
        // дані перед архівом (SFX): каталог стоїть просто перед кінцевим записом
        base = eocd_pos.checked_sub(cd_off.checked_add(cd_size)?)?;
    }
    if cd_size > MAX_CD || base + cd_off + cd_size > len {
        return None;
    }
    let cd = read_at(r, base + cd_off, cd_size as usize)?;
    let mut items = Vec::with_capacity(count.min(1 << 20) as usize);
    let mut i = 0usize;
    while i + 46 <= cd.len() {
        if u32_at(&cd, i)? != 0x0201_4b50 {
            break;
        }
        let flags = u16_at(&cd, i + 8)?;
        let method = u16_at(&cd, i + 10)?;
        let (tm, dt) = (u16_at(&cd, i + 12)?, u16_at(&cd, i + 14)?);
        let crc = u32_at(&cd, i + 16)?;
        let mut csize = u32_at(&cd, i + 20)? as u64;
        let mut size = u32_at(&cd, i + 24)? as u64;
        let (n, m, k) = (u16_at(&cd, i + 28)? as usize, u16_at(&cd, i + 30)? as usize, u16_at(&cd, i + 32)? as usize);
        let mut offset = u32_at(&cd, i + 42)? as u64;
        let raw = cd.get(i + 46..i + 46 + n)?;
        let extra = cd.get(i + 46 + n..i + 46 + n + m)?;
        let mut name = if flags & (1 << 11) != 0 { String::from_utf8_lossy(raw).into_owned() } else { cp437(raw) };
        let mut j = 0;
        while j + 4 <= extra.len() {
            let (id, l) = (u16_at(extra, j)?, u16_at(extra, j + 2)? as usize);
            let f = extra.get(j + 4..j + 4 + l)?;
            match id {
                0x0001 => {
                    // ZIP64: справжні значення — лише ті, що в каталозі «переповнені»
                    let mut c = 0;
                    for v in [&mut size, &mut csize, &mut offset] {
                        if *v == 0xFFFF_FFFF {
                            *v = u64_at(f, c)?;
                            c += 8;
                        }
                    }
                }
                0x7075 if f.len() >= 5 => {
                    // Info-ZIP Unicode Path: назва UTF-8, якщо контрольна сума збігається з «простою»
                    if u32_at(f, 1)? == crc32(raw) {
                        name = String::from_utf8(f[5..].to_vec()).ok()?;
                    }
                }
                _ => {}
            }
            j += 4 + l;
        }
        let name = name.replace('\\', "/");
        let dir = name.ends_with('/');
        items.push(Item { name: name.trim_end_matches('/').to_string(), dir, size, time: dos_time(dt, tm), csize, method, flags, crc, offset: base + offset });
        i += 46 + n + m + k;
    }
    // число елементів не збіглося — каталог незвичний
    if items.len() as u64 != count && count != 0xFFFF {
        return None;
    }
    let by_name = items.iter().enumerate().filter(|(_, x)| !x.dir).map(|(n, x)| (x.name.clone(), n)).collect();
    Some(Index { items, by_name })
}

fn dos_time(d: u16, t: u16) -> Option<SystemTime> {
    let (year, month, day) = (1980 + (d >> 9), (d >> 5) & 0xF, d & 0x1F);
    let (hour, minute, second) = (t >> 11, (t >> 5) & 0x3F, (t & 0x1F) * 2);
    if !(1..=12).contains(&month) || day == 0 || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    crate::win::local_to_system(year, month, day, hour, minute, second)
}

/// Один файл: `Ok(None)` — цього тут не прочитати (шифрування, незнайомий метод), хай читає `zip`.
pub fn read(p: &Path, inner: &str) -> Result<Option<Vec<u8>>, String> {
    let Some(ix) = index(p) else { return Ok(None) };
    let Some(&n) = ix.by_name.get(inner) else { return Ok(None) };
    let it = &ix.items[n];
    if it.flags & 1 != 0 || !matches!(it.method, 0 | 8) {
        return Ok(None);
    }
    let io = |e: std::io::Error| crate::model::io_err(&e);
    let mut f = std::fs::File::open(p).map_err(io)?;
    let Some(h) = read_at(&mut f, it.offset, 30).filter(|h| u32_at(h, 0) == Some(0x0403_4b50)) else { return Ok(None) };
    let data = it.offset + 30 + u16_at(&h, 26).unwrap_or(0) as u64 + u16_at(&h, 28).unwrap_or(0) as u64;
    f.seek(SeekFrom::Start(data)).map_err(io)?;
    let packed = std::io::BufReader::new(f).take(it.csize);
    let mut out = Vec::with_capacity(it.size.min(1 << 30) as usize);
    if it.method == 0 {
        packed.take(it.size).read_to_end(&mut out).map_err(io)?;
    } else {
        flate2::read::DeflateDecoder::new(packed).take(it.size).read_to_end(&mut out).map_err(io)?;
    }
    let mut h = crc32fast::Hasher::new();
    h.update(&out);
    if out.len() as u64 != it.size || h.finalize() != it.crc {
        return Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into());
    }
    Ok(Some(out))
}

fn crc32(b: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(b);
    h.finalize()
}

/// Назви без позначки UTF-8 — у кодуванні IBM 437, як їх читає `zip`.
fn cp437(b: &[u8]) -> String {
    const HI: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    let hi: Vec<char> = HI.chars().collect();
    b.iter().map(|&c| if c < 0x80 { c as char } else { hi[c as usize - 0x80] }).collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    /// Зміст і вміст — ті самі, що бачить бібліотека `zip`.
    #[test]
    fn same_as_zip_crate() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let s = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            w.add_directory("тека/", o).unwrap();
            w.start_file("тека/файл.txt", o).unwrap();
            w.write_all(&b"hello ".repeat(1000)).unwrap();
            w.start_file("a.bin", s).unwrap();
            w.write_all(b"stored").unwrap();
            w.finish().unwrap();
        }
        // дані перед архівом, як у SFX
        let mut v = b"MZ-stub".repeat(10);
        v.extend(buf.into_inner());
        let dir = std::env::temp_dir().join(format!("teka-ziplist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.zip");
        std::fs::write(&p, &v).unwrap();
        let ix = super::index(&p).unwrap();
        let names: Vec<_> = ix.items.iter().map(|x| (x.name.as_str(), x.dir, x.size)).collect();
        assert_eq!(names, [("тека", true, 0), ("тека/файл.txt", false, 6000), ("a.bin", false, 6)]);
        assert_eq!(super::read(&p, "тека/файл.txt").unwrap().unwrap(), b"hello ".repeat(1000));
        assert_eq!(super::read(&p, "a.bin").unwrap().unwrap(), b"stored");
        assert!(super::read(&p, "нема").unwrap().is_none());
        let mut a = zip::ZipArchive::new(std::fs::File::open(&p).unwrap()).unwrap();
        for (i, x) in ix.items.iter().enumerate() {
            assert_eq!(a.by_index_raw(i).unwrap().name().trim_end_matches('/'), x.name);
        }
        assert_eq!(super::cp437(&[0x80, 0x41, 0xFF]), "ÇA\u{a0}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
