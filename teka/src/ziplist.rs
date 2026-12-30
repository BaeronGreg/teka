//! Table of contents of a ZIP — with our own reader of the central directory (0.46.3). The `zip` library parses the
//! whole directory in its own way before any action: 21 thousand items take 80 ms to open and 140 ms to list, and so
//! every time a file is taken from the archive for viewing. Here the directory is read in one piece, and the parsed
//! contents of the last archives stay in memory: a listing takes milliseconds, a file for viewing comes straight
//! from its place in the archive. Extracting goes by the same list (`archive::zip_extract`, `unpack`), otherwise the selected
//! items would not be found; until 0.59 it was the one of `zip`, and a new version of it read names otherwise.
//! The format — https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::arckey::Crypt;

pub struct Item {
    pub name: String,
    /// The name as it is written, where that is another one than ours: equal ones are one name (`doubles`).
    pub plain: Option<Box<str>>,
    pub dir: bool,
    pub size: u64,
    pub time: Option<SystemTime>,
    csize: u64,
    method: u16,
    flags: u16,
    crc: u32,
    /// The time as it is written: in some archives with a password its upper byte shows whether that fits.
    clock: u16,
    aes: Option<crate::arckey::Aes>,
    /// Start of the local header (already corrected for the data before the archive, as in an SFX).
    offset: u64,
}

pub struct Index {
    pub items: Vec<Item>,
    by_name: HashMap<String, usize>,
}

type Key = (PathBuf, u64, Option<SystemTime>);

/// Contents of an archive; `None` — the directory is unusual, let `zip` parse it.
pub fn index(p: &Path) -> Option<Arc<Index>> {
    static SEEN: Mutex<Vec<(Key, Arc<Index>)>> = Mutex::new(Vec::new());
    let md = std::fs::metadata(p).ok()?;
    let key = (p.to_path_buf(), md.len(), md.modified().ok());
    if let Some(x) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == key) {
        return Some(x.1.clone());
    }
    let ix = Arc::new(parse(&mut std::fs::File::open(p).ok()?, md.len())?);
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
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

/// The biggest central directory we read into memory (≈ 4 million items).
const MAX_CD: u64 = 512 << 20;

pub fn parse<R: Read + Seek>(r: &mut R, len: u64) -> Option<Index> {
    // the end record: 22 bytes + a comment of up to 64 KB
    let tail = len.min(22 + 65535);
    let t = read_at(r, len - tail, tail as usize)?;
    let e = (0..t.len().saturating_sub(21)).rev().find(|&i| t[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let eocd_pos = len - tail + e as u64;
    let mut count = u16_at(&t, e + 10)? as u64;
    let mut cd_size = u32_at(&t, e + 12)? as u64;
    let mut cd_off = u32_at(&t, e + 16)? as u64;
    let base;
    if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
        // ZIP64: the locator (20 bytes) before the end record leads to the bigger record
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
        // data before the archive (SFX): the directory stands right before the end record
        base = eocd_pos.checked_sub(cd_off.checked_add(cd_size)?)?;
    }
    if cd_size > MAX_CD || base + cd_off + cd_size > len {
        return None;
    }
    let cd = read_at(r, base + cd_off, cd_size as usize)?;
    let mut items = Vec::with_capacity(count.min(1 << 20) as usize);
    // names whose encoding is not known: (number of the item, bytes) — see `zipnames`
    let mut unsure: Vec<(usize, &[u8])> = Vec::new();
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
        let (mut aes, mut method) = (None, method);
        let mut guess = crate::zipnames::unsure(raw, flags & (1 << 11) != 0);
        let mut j = 0;
        while j + 4 <= extra.len() {
            let (id, l) = (u16_at(extra, j)?, u16_at(extra, j + 2)? as usize);
            let f = extra.get(j + 4..j + 4 + l)?;
            match id {
                0x0001 => {
                    // ZIP64: the real values are only those that have “overflowed” in the directory
                    let mut c = 0;
                    for v in [&mut size, &mut csize, &mut offset] {
                        if *v == 0xFFFF_FFFF {
                            *v = u64_at(f, c)?;
                            c += 8;
                        }
                    }
                }
                // AES of WinZip: the real way of packing stands here
                0x9901 if f.len() >= 7 && method == 99 => {
                    aes = Some(crate::arckey::Aes { version: u16_at(f, 0)?, strength: f[4] });
                    method = u16_at(f, 5)?;
                }
                0x7075 if f.len() >= 5 => {
                    // Info-ZIP Unicode Path: a UTF-8 name if the checksum matches the “plain” one
                    if u32_at(f, 1)? == crc32(raw) {
                        name = String::from_utf8(f[5..].to_vec()).ok()?;
                        guess = false;
                    }
                }
                _ => {}
            }
            j += 4 + l;
        }
        if guess {
            unsure.push((items.len(), raw));
        }
        items.push(Item { name, plain: None, dir: false, size, time: dos_time(dt, tm), csize, method, flags, crc, clock: tm, aes, offset: base + offset });
        i += 46 + n + m + k;
    }
    // the number of items did not match — the directory is unusual
    if items.len() as u64 != count && count != 0xFFFF {
        return None;
    }
    if !unsure.is_empty() {
        let how = crate::zipnames::choose(unsure.iter().map(|x| x.1), crate::zipnames::Pages::here());
        for (n, raw) in unsure {
            let name = crate::zipnames::name(how, raw, &items[n].name);
            items[n].plain = Some(std::mem::replace(&mut items[n].name, name).into());
        }
    }
    for x in &mut items {
        x.dir = x.name.ends_with(['/', '\\']);
        let name = crate::archive::clean_name(&x.name);
        if x.plain.is_none() && x.name.trim_end_matches('/') != name {
            x.plain = Some(x.name.as_str().into());
        }
        x.name = name;
    }
    items.retain(|x| !x.name.is_empty()); // “./” itself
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

/// One file: `Ok(None)` — it is not in the list, or the list is unusual: let `zip` look for it.
pub fn read(p: &Path, inner: &str) -> Result<Option<Vec<u8>>, String> {
    let Some(ix) = index(p) else { return Ok(None) };
    let Some(&n) = ix.by_name.get(inner) else { return Ok(None) };
    let r = read_item(p, &ix.items[n], crate::arckey::key(p).as_ref().map(|k| &k.zip[..]));
    if r.as_ref().is_err_and(|e| *e == crate::arckey::wrong()) {
        crate::arckey::doubt(p, inner);
    }
    r.map(Some)
}

/// The files that open only with a password.
pub fn locked(ix: &Index) -> std::collections::HashSet<String> {
    ix.items.iter().filter(|x| x.flags & 1 != 0 && !x.dir).map(|x| x.name.clone()).collect()
}

/// Up to this size a file is read to its end to try a password; of bigger ones the beginnings are looked at.
const TRY: u64 = 64 << 20;

/// Which of these passwords opens the archive: tried on `odd` (the file that the one before did not open) or on its smallest locked
/// file that Teka can read at all.
pub fn fitting(p: &Path, keys: &[Vec<u8>], odd: Option<&str>, stop: &AtomicBool) -> Result<Vec<u8>, String> {
    let ix = index(p).ok_or_else(|| crate::i18n::t("Цей вид архіву не підтримується").to_string())?;
    let mut all: Vec<&Item> = ix.items.iter().filter(|x| x.flags & 1 != 0 && !x.dir).collect();
    if all.is_empty() {
        return Ok(keys.first().cloned().unwrap_or_default());
    }
    all.retain(|x| readable(x) && odd.is_none_or(|o| x.name == o));
    // (an empty file shows nothing)
    all.sort_by_key(|x| (x.size == 0, x.csize));
    let Some(least) = all.first() else { return Err(crate::i18n::t("Цей вид архіву не підтримується").into()) };
    let f = std::fs::File::open(p).map_err(|e| crate::model::io_err(&e))?;
    let opens = |k: &[u8]| -> Result<(), String> {
        // one wrong password of 256 (AES — of 65 536) looks right at the beginning of one file, but not of three
        let some = &all[..all.len().min(8)];
        if least.csize > TRY && (some.len() > 2 || least.aes.is_some()) {
            return some.iter().try_for_each(|it| unpack(&f, it, Some(k)).map(drop));
        }
        let mut r = unpack(&f, least, Some(k))?;
        let mut b = vec![0u8; 256 << 10];
        loop {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(crate::i18n::t("Скасовано").into());
            }
            match r.read(&mut b) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(said(least, e)),
            }
        }
    };
    let mut why = crate::arckey::wrong();
    for k in keys {
        match opens(k) {
            Ok(()) => return Ok(k.clone()),
            Err(e) if e == crate::arckey::wrong() => {}
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// Ways of packing that Teka knows (bit 6 — an encryption of PKWARE that nobody uses).
fn readable(it: &Item) -> bool {
    matches!(it.method, 0 | 8) && it.flags & 0x41 != 0x41
}

/// An error in the middle of a file.
fn said(it: &Item, e: std::io::Error) -> String {
    match e.kind() {
        // (one wrong password of 256 looks right at the beginning)
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput if it.flags & 1 != 0 && it.aes.is_none() => crate::arckey::wrong(),
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput => crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into(),
        _ => crate::model::io_err(&e),
    }
}

/// Files with exactly the same name as a later one: that one gets the name. (number, name, whether the contents are other ones
/// too: only then the file has to be extracted beside.)
pub fn doubles(ix: &Index) -> Vec<(usize, &str, bool)> {
    let mut last: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::new();
    for (n, x) in ix.items.iter().enumerate().filter(|x| !x.1.dir).rev() {
        let key = x.plain.as_deref().unwrap_or(&x.name);
        match last.get(key) {
            None => {
                last.insert(key, n);
            }
            Some(&m) => out.push((n, &x.name[..], ix.items[m].name != x.name || (ix.items[m].crc, ix.items[m].size) != (x.crc, x.size))),
        }
    }
    out.reverse();
    out
}

/// A file of the archive as a stream: at its end the length and the checksum are compared, a wrong one is an error of reading.
pub struct Unpack<R: Read> {
    from: Kind<R>,
    sum: crc32fast::Hasher,
    n: u64,
    want: (u64, u32),
    most: u64,
    /// The checksum is not written (AES 2): what stands at the end of the encryption is compared instead.
    no_sum: bool,
}

enum Kind<R: Read> {
    Stored(Crypt<std::io::Take<R>>),
    Deflated(Box<flate2::read::DeflateDecoder<Crypt<std::io::Take<R>>>>),
}

impl<R: Read> Read for Unpack<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        let n = match &mut self.from {
            Kind::Stored(r) => r.read(b)?,
            Kind::Deflated(r) => r.read(b)?,
        };
        if n == 0 {
            // the end of the encryption is behind that of the packed data: it is looked at only when somebody reads up to it
            if let Kind::Deflated(r) = &mut self.from {
                if let Crypt::Aes(r) = r.get_mut() {
                    std::io::copy(r, &mut std::io::sink())?;
                }
            }
        }
        self.sum.update(&b[..n]);
        self.n += n as u64;
        // programs that do not know ZIP64 write only the rest of a length over 4 GB
        // (that takes 4 MB of packed data at least: nothing is pressed more than a thousand times)
        let whole = || self.n == self.want.0 || self.want.0 < 1 << 32 && self.n % (1 << 32) == self.want.0;
        // more than was promised: it is stopped at once and not when the drive is full
        if self.n > self.most || n == 0 && !(whole() && (self.no_sum || self.sum.clone().finalize() == self.want.1)) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(n)
    }
}

/// Open a file of the archive; `r` — the archive, `pass` — the password as it goes into it.
pub fn unpack<R: Read + Seek>(mut r: R, it: &Item, pass: Option<&[u8]>) -> Result<Unpack<R>, String> {
    if !readable(it) {
        return Err(crate::i18n::t("Цей вид архіву не підтримується").into());
    }
    let locked = it.flags & 1 != 0;
    if locked && pass.is_none() {
        return Err(crate::arckey::need());
    }
    let broken = || crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").to_string();
    let h = read_at(&mut r, it.offset, 30).filter(|h| u32_at(h, 0) == Some(0x0403_4b50)).ok_or_else(broken)?;
    let data = it.offset + 30 + u16_at(&h, 26).unwrap_or(0) as u64 + u16_at(&h, 28).unwrap_or(0) as u64;
    r.seek(SeekFrom::Start(data)).map_err(|e| crate::model::io_err(&e))?;
    let r = r.take(it.csize);
    let r = match (locked, it.aes) {
        (false, _) => Crypt::Open(r),
        (true, Some(a)) => crate::arckey::aes(r, pass.unwrap_or_default(), a, it.csize)?,
        (true, None) => crate::arckey::old(r, pass.unwrap_or_default(), [(it.crc >> 24) as u8, (it.clock >> 8) as u8])?,
    };
    let from = if it.method == 0 { Kind::Stored(r) } else { Kind::Deflated(Box::new(flate2::read::DeflateDecoder::new_with_buf(r, vec![0; 128 << 10]))) };
    Ok(Unpack { from, sum: crc32fast::Hasher::new(), n: 0, want: (it.size, it.crc), most: if it.csize >= 1 << 22 && it.size < 1 << 32 { u64::MAX } else { it.size }, no_sum: locked && it.aes.is_some_and(|a| a.version == 2) })
}

fn read_item(p: &Path, it: &Item, pass: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(p).map_err(|e| crate::model::io_err(&e))?;
    if it.size > crate::archive::MAX_READ {
        return Err(crate::i18n::t("Файл завеликий для перегляду.").into());
    }
    let mut out = Vec::with_capacity((it.size as usize).min(64 << 20));
    match unpack(f, it, pass)?.take(crate::archive::MAX_READ + 1).read_to_end(&mut out) {
        Ok(_) => Ok(out),
        Err(e) => Err(said(it, e)),
    }
}

fn crc32(b: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(b);
    h.finalize()
}

/// The upper half of the IBM 437 encoding.
const HI: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// Names without the UTF-8 mark as `zip` reads them; what they really are is found out by `zipnames`.
fn cp437(b: &[u8]) -> String {
    let hi: Vec<char> = HI.chars().collect();
    b.iter().map(|&c| if c < 0x80 { c as char } else { hi[c as usize - 0x80] }).collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    /// A length over 4 GB of which only the rest is written: taken when the checksum is right; any other length is an error.
    #[test]
    fn lengths_without_zip64() {
        use std::io::Read;
        let read = |already: u64, want: u64| {
            let mut sum = crc32fast::Hasher::new();
            sum.update(b"tail");
            let crc = sum.finalize();
            let from = super::Kind::Stored(super::Crypt::Open((&b"tail"[..]).take(4)));
            super::Unpack { from, sum: crc32fast::Hasher::new(), n: already, want: (want, crc), most: u64::MAX, no_sum: false }.read_to_end(&mut Vec::new()).is_ok()
        };
        assert!(read(0, 4) && read(1 << 32, 4) && read(3 << 32, 4) && read(1 << 32, (1 << 32) + 4));
        assert!(!read(1 << 32, 5) && !read(0, (1 << 32) + 4) && !read(0, 3));
    }

    /// The contents and the data are the same as the `zip` library sees.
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
        // data before the archive, as in an SFX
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
            assert_eq!(a.by_index_raw(i).unwrap().name().unwrap().trim_end_matches('/'), x.name);
        }
        assert_eq!(super::cp437(&[0x80, 0x41, 0xFF]), "ÇA\u{a0}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
