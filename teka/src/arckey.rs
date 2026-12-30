//! Archives with a password (0.61). The password is kept in the memory until Teka is closed, never on the drive; ZIPs are read by Teka
//! itself (`Crypt`: the old encryption and AES of WinZip), 7z and RAR by 7-Zip, which gets the password through its input: the command
//! line of a program is seen by all others. Everything that reads an archive asks `key` here, and what needs one says `need()`.

use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use windows_sys::Win32::Security::Cryptography::*;

use crate::i18n::t;

pub struct Key {
    /// As it was typed.
    pub text: String,
    /// The bytes that fit a ZIP: they depend on the encoding of the PC where it was made.
    pub zip: Vec<u8>,
}

type Stamp = (u64, Option<SystemTime>);

static KEYS: Mutex<Vec<(PathBuf, Stamp, Arc<Key>)>> = Mutex::new(Vec::new());
/// What the lists of the archives said: the files that open only with a password.
static LOCKED: Mutex<Vec<(PathBuf, Arc<HashSet<String>>)>> = Mutex::new(Vec::new());
/// Files that the password of their archive does not open: they may have another one.
static ODD: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// These two are compared with the errors of reading.
pub fn need() -> String {
    t("Потрібен пароль до архіву").into()
}

pub fn wrong() -> String {
    t("Неправильний пароль").into()
}

fn stamp(arc: &Path) -> Stamp {
    std::fs::metadata(arc).map_or((0, None), |m| (m.len(), m.modified().ok()))
}

pub fn key(arc: &Path) -> Option<Arc<Key>> {
    KEYS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|k| k.0 == arc).map(|k| k.2.clone())
}

/// The list of an archive has been read (never in the window thread): these files are locked. A password for another file that stood
/// here before is of no use any more.
pub fn note(arc: &Path, names: HashSet<String>) {
    let now = stamp(arc);
    KEYS.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k.0 != arc || k.1 == now);
    let mut l = LOCKED.lock().unwrap_or_else(|e| e.into_inner());
    l.retain(|x| x.0 != arc);
    ODD.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != arc);
    l.push((arc.to_path_buf(), Arc::new(names)));
    if l.len() > 24 {
        l.remove(0);
    }
}

fn list_of(arc: &Path) -> Option<Arc<HashSet<String>>> {
    LOCKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == arc).map(|x| x.1.clone())
}

/// Whether the list of the archive has been read, so that `wants` knows the answer.
pub fn listed(arc: &Path) -> bool {
    list_of(arc).is_some()
}

/// Reads the list if nobody has yet; beside the window.
pub fn look(arc: &Path) {
    if !listed(arc) {
        match crate::archive::items(arc) {
            // the names are locked too
            Err(e) if e == need() => note(arc, HashSet::from([String::new()])),
            // damaged: whoever opens it will say so; or read by a way that knows nothing of passwords (the library of Windows).
            // Noted in any case, or the action that waits for this would wait again and again
            _ if !listed(arc) => note(arc, HashSet::new()),
            _ => {}
        }
    }
}

pub fn locked(arc: &Path) -> Option<Arc<HashSet<String>>> {
    list_of(arc).filter(|l| !l.is_empty())
}

/// The archive a path leads into, if a file there wants a password. Asks no drive.
pub fn holder(p: &Path) -> Option<PathBuf> {
    let arcs: Vec<PathBuf> = LOCKED.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|x| !x.1.is_empty() && p.starts_with(&x.0) && p != x.0).map(|x| x.0.clone()).collect();
    arcs.into_iter().find(|a| {
        let i = crate::archive::inner_of(a, p);
        // (not `wants`: that goes through all the names for a folder, and this is asked in every frame)
        match key(a) {
            Some(_) => odd(a).contains(&i),
            None => locked(a).is_some_and(|l| l.contains(&i) || l.contains("")),
        }
    })
}

/// The password of the archive has not opened this file.
pub fn doubt(arc: &Path, inner: &str) {
    let mut o = ODD.lock().unwrap_or_else(|e| e.into_inner());
    if key(arc).is_some() && o.len() < 1000 && !o.iter().any(|x| x.0 == arc && x.1 == inner) {
        o.push((arc.to_path_buf(), inner.to_string()));
    }
}

fn odd(arc: &Path) -> Vec<String> {
    ODD.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|x| x.0 == arc).map(|x| x.1.clone()).collect()
}

/// Whether the archive has locked files and no password yet, or one that does not open all of them. Asks no drive: for every frame.
pub fn asks(arc: &Path) -> bool {
    locked(arc).is_some() && (key(arc).is_none() || ODD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|x| x.0 == arc))
}

/// The same for some of its items, folders with all that is in them; an empty list — the whole archive.
pub fn wants(arc: &Path, inner: &[String]) -> bool {
    let Some(l) = locked(arc) else { return false };
    if key(arc).is_some() {
        // (the whole archive is tried: what does not open is told)
        return inner.iter().any(|i| ODD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|x| x.0 == arc && x.1 == *i));
    }
    // (an empty name — all the names are locked too)
    inner.is_empty()
        || l.contains("")
        || inner.iter().any(|i| {
            let i = i.trim_end_matches('/');
            l.contains(i) || l.iter().any(|x| x.strip_prefix(i).is_some_and(|r| r.starts_with('/')))
        })
}

/// Tries a password on a file of the archive and keeps it if it fits. Takes its time: beside the window.
/// `file` — the one it is asked for.
pub fn try_key(arc: &Path, text: &str, file: Option<&str>, stop: &AtomicBool) -> Result<(), String> {
    look(arc);
    let at = stamp(arc);
    // for the file that is wanted: others may have another password; or for the one that the password before did not open
    let all = odd(arc);
    let first = file.filter(|f| locked(arc).is_some_and(|l| l.contains(*f))).map(str::to_string);
    // the same once more: with the old encryption a damaged file looks like a wrong password
    let again = !all.is_empty() && key(arc).is_some_and(|k| k.text == text);
    let odd = first.or(all.into_iter().next());
    let zip = if crate::archive::is_zip(arc) { crate::ziplist::fitting(arc, &spellings(text), odd.as_deref(), stop) } else { crate::archive::try_seven(arc, text, odd.as_deref(), stop).map(|_| Vec::new()) };
    let zip = zip.map_err(|e| if again && e == wrong() { t("Пароль не підходить до цього файлу, або файл пошкоджено").into() } else { e })?;
    // “Cancel”: nothing is remembered
    if stop.load(Relaxed) {
        return Err(t("Скасовано").into());
    }
    ODD.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != arc);
    let mut k = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    k.retain(|x| x.0 != arc);
    k.push((arc.to_path_buf(), at, Arc::new(Key { text: text.into(), zip })));
    Ok(())
}

/// The bytes of a password as different programs write them into a ZIP: UTF-8, the encodings of this Windows, the Cyrillic ones.
fn spellings(s: &str) -> Vec<Vec<u8>> {
    use windows_sys::Win32::Globalization::{GetACP, GetOEMCP, WideCharToMultiByte};
    let mut out = vec![s.as_bytes().to_vec()];
    if s.is_ascii() {
        return out;
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    for page in unsafe { [GetOEMCP(), GetACP(), 866, 1251] } {
        let (mut b, mut lost) = (vec![0u8; w.len() * 4 + 4], 0);
        // (UTF-8 as the encoding of the system takes no question about lost letters)
        let ask = if page == 65001 { std::ptr::null_mut() } else { &mut lost as *mut i32 };
        let n = unsafe { WideCharToMultiByte(page, 0, w.as_ptr(), w.len() as i32, b.as_mut_ptr(), b.len() as i32, std::ptr::null(), ask) };
        b.truncate(n.max(0) as usize);
        if n > 0 && lost == 0 && !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

// ---------------------------------------------------------------- reading an encrypted file of a ZIP

/// What the directory of a ZIP says about the encryption of a file.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Aes {
    /// 1 — with a checksum of the contents, 2 — without.
    pub version: u16,
    /// 1, 2, 3 — keys of 128, 192, 256 bits.
    pub strength: u8,
}

/// The contents as they are packed, without the encryption.
pub enum Crypt<R> {
    Open(R),
    Old(R, Old),
    Aes(Box<Ctr<R>>),
}

impl<R: Read> Read for Crypt<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Crypt::Open(r) => r.read(b),
            Crypt::Old(r, k) => {
                let n = r.read(b)?;
                b[..n].iter_mut().for_each(|c| *c = k.open(*c));
                Ok(n)
            }
            Crypt::Aes(r) => r.read(b),
        }
    }
}

const CRC: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// The encryption of PKZIP 2.0: weak, but most archives with a password have it.
pub struct Old([u32; 3]);

impl Old {
    fn new(pass: &[u8]) -> Old {
        let mut k = Old([0x1234_5678, 0x2345_6789, 0x3456_7890]);
        pass.iter().for_each(|b| k.turn(*b));
        k
    }

    fn turn(&mut self, b: u8) {
        let crc = |c: u32, b: u8| CRC[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        let k = &mut self.0;
        k[0] = crc(k[0], b);
        k[1] = k[1].wrapping_add(k[0] & 0xFF).wrapping_mul(134_775_813).wrapping_add(1);
        k[2] = crc(k[2], (k[1] >> 24) as u8);
    }

    fn open(&mut self, c: u8) -> u8 {
        let t = (self.0[2] | 2) as u16;
        let b = c ^ (t.wrapping_mul(t ^ 1) >> 8) as u8;
        self.turn(b);
        b
    }
}

/// `signs` — the byte that shows whether the password fits: from the checksum or from the time, by the program that made the archive.
pub fn old<R: Read>(mut r: R, pass: &[u8], signs: [u8; 2]) -> Result<Crypt<R>, String> {
    let mut k = Old::new(pass);
    let mut head = [0u8; 12];
    r.read_exact(&mut head).map_err(|e| crate::model::io_err(&e))?;
    head.iter_mut().for_each(|c| *c = k.open(*c));
    if signs.contains(&head[11]) { Ok(Crypt::Old(r, k)) } else { Err(wrong()) }
}

const TAG: usize = 10;

/// AES of WinZip: the contents in the counter mode, at their end ten bytes that show whether they have been changed. `size` — of the
/// packed file with all that belongs to the encryption.
pub fn aes<R: Read>(mut r: R, pass: &[u8], a: Aes, size: u64) -> Result<Crypt<R>, String> {
    let broken = || t("Архів пошкоджено — прочитати його не вдалося").to_string();
    if !(1..=3).contains(&a.strength) {
        return Err(broken());
    }
    let (salt_len, key_len) = (4 * (a.strength as usize + 1), 8 * (a.strength as usize + 1));
    let left = size.checked_sub((salt_len + 2 + TAG) as u64).ok_or_else(broken)?;
    let mut head = [0u8; 18];
    r.read_exact(&mut head[..salt_len + 2]).map_err(|e| crate::model::io_err(&e))?;
    let (salt, sign) = head[..salt_len + 2].split_at(salt_len);
    let mut keys = [0u8; 66];
    let keys = &mut keys[..2 * key_len + 2];
    let failed = || t("Windows не змогла розшифрувати файл").to_string();
    // SAFETY: the lengths are those of the slices
    if unsafe { BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA1_ALG_HANDLE, pass.as_ptr(), pass.len() as u32, salt.as_ptr(), salt.len() as u32, 1000, keys.as_mut_ptr(), keys.len() as u32, 0) } != 0 {
        return Err(failed());
    }
    if keys[2 * key_len..] != *sign {
        return Err(wrong());
    }
    let (mut key, mut mac) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: as above; the handles go in `Drop`
    unsafe {
        if BCryptGenerateSymmetricKey(BCRYPT_AES_ECB_ALG_HANDLE, &mut key, std::ptr::null_mut(), 0, keys.as_ptr(), key_len as u32, 0) != 0 {
            return Err(failed());
        }
        if BCryptCreateHash(BCRYPT_HMAC_SHA1_ALG_HANDLE, &mut mac, std::ptr::null_mut(), 0, keys[key_len..].as_ptr(), key_len as u32, 0) != 0 {
            BCryptDestroyKey(key);
            return Err(failed());
        }
    }
    Ok(Crypt::Aes(Box::new(Ctr { r, left, key, mac, n: 0, pad: [0; PAD], used: PAD, ended: false })))
}

const PAD: usize = 4096;

pub struct Ctr<R> {
    r: R,
    left: u64,
    key: BCRYPT_KEY_HANDLE,
    mac: BCRYPT_HASH_HANDLE,
    n: u128,
    pad: [u8; PAD],
    used: usize,
    /// The bytes at the end have been compared.
    ended: bool,
}

// SAFETY: the handles belong to this alone
unsafe impl<R: Send> Send for Ctr<R> {}

impl<R> Drop for Ctr<R> {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyKey(self.key);
            BCryptDestroyHash(self.mac);
        }
    }
}

impl<R> Ctr<R> {
    fn more(&mut self) -> std::io::Result<()> {
        let mut from = [0u8; PAD];
        for b in from.chunks_exact_mut(16) {
            self.n += 1;
            b.copy_from_slice(&self.n.to_le_bytes());
        }
        let mut n = 0;
        // SAFETY: both are PAD long, a whole number of blocks
        let r = unsafe { BCryptEncrypt(self.key, from.as_ptr(), PAD as u32, std::ptr::null(), std::ptr::null_mut(), 0, self.pad.as_mut_ptr(), PAD as u32, &mut n, 0) };
        self.used = 0;
        if r == 0 && n as usize == PAD { Ok(()) } else { Err(ErrorKind::Other.into()) }
    }
}

impl<R: Read> Read for Ctr<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.ended {
                self.ended = true;
                let (mut tag, mut own) = ([0u8; TAG], [0u8; 20]);
                self.r.read_exact(&mut tag)?;
                let r = unsafe { BCryptFinishHash(self.mac, own.as_mut_ptr(), 20, 0) };
                if r != 0 || own[..TAG] != tag {
                    return Err(ErrorKind::InvalidData.into());
                }
            }
            return Ok(0);
        }
        let most = b.len().min(1 << 20).min(self.left.min(1 << 20) as usize);
        let n = self.r.read(&mut b[..most])?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        if unsafe { BCryptHashData(self.mac, b.as_ptr(), n as u32, 0) } != 0 {
            return Err(ErrorKind::Other.into());
        }
        for c in &mut b[..n] {
            if self.used == PAD {
                self.more()?;
            }
            *c ^= self.pad[self.used];
            self.used += 1;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(n: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("test").join(n)
    }

    fn attempt(a: &Path, pass: &str) -> Result<(), String> {
        try_key(a, pass, None, &AtomicBool::new(false))
    }

    /// Without a password — `need`, with a wrong one — `wrong`, with the right one the contents; files that are not locked are read always.
    #[test]
    fn locked_archives() {
        crate::win::com_init();
        for (n, pass, dir) in [("lock-old.zip", "Pass 1", true), ("lock-aes.zip", "Pass 1", true), ("lock-aes128.zip", "Pass 1", true), ("lock.7z", "Пароль", true), ("lock-names.7z", "Пароль", false)] {
            let a = sample(n);
            if !crate::archive::takes_password(&a) {
                continue; // no 7-Zip on this PC
            }
            look(&a);
            let text = "Тека/таємне.txt".to_string();
            assert!(asks(&a) && wants(&a, &[text.clone()]) && wants(&a, &[]) && holder(&a.join("Тека").join("фото.png")).is_some(), "{n}");
            if dir {
                assert!(wants(&a, &["Тека".into()]));
                assert_eq!(wants(&a, &["відкрите.txt".into()]), n.ends_with(".7z"), "{n}");
                assert_eq!(crate::archive::read_bytes(&a, &text).err(), Some(need()), "{n}");
            } else {
                assert_eq!(crate::archive::items(&a).err(), Some(need()));
            }
            if n.ends_with(".zip") {
                assert_eq!(crate::archive::read_bytes(&a, "відкрите.txt").unwrap(), b"open", "{n}");
            }
            assert_eq!(attempt(&a, "не той").err(), Some(wrong()), "{n}");
            assert!(asks(&a));
            assert_eq!(attempt(&a, pass), Ok(()), "{n}");
            assert!(!asks(&a) && !wants(&a, &[]) && holder(&a.join("Тека").join("фото.png")).is_none());
            assert_eq!(crate::archive::read_bytes(&a, &text).unwrap(), "таємниця ".repeat(40).as_bytes(), "{n}");
            assert!(crate::imaging::decode_for(Path::new("a.png"), &crate::archive::read_bytes(&a, "Тека/фото.png").unwrap(), None).is_ok_and(|i| i.width == 120));
            let to = std::env::temp_dir().join(format!("teka-key-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&to).unwrap();
            let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            crate::archive::extract(&a, &["Тека".into()], &to).unwrap();
            assert_eq!(std::fs::read_to_string(to.join("Тека").join("таємне.txt")).unwrap(), "таємниця ".repeat(40), "{n}");
            std::fs::remove_dir_all(&to).unwrap();
        }
    }

    /// An archive of an old Ukrainian Windows: the password is in its encoding.
    #[test]
    fn password_in_old_letters() {
        let a = sample("lock-866.zip");
        assert_eq!(attempt(&a, "Пароль"), Ok(()));
        assert_eq!(crate::win::decode_cp(&crate::archive::read_bytes(&a, "old.txt").unwrap(), 866), "старе письмо");
    }

    /// Changed bytes are told, never given out as the contents; a cut file ends with an error.
    #[test]
    fn changed_contents() {
        for n in ["lock-aes.zip", "lock-old.zip"] {
            let b = std::fs::read(sample(n)).unwrap();
            let ix = crate::ziplist::parse(&mut std::io::Cursor::new(&b), b.len() as u64).unwrap();
            let it = ix.items.iter().find(|x| x.name.ends_with("таємне.txt")).unwrap();
            let read = |b: &[u8]| {
                let mut v = Vec::new();
                crate::ziplist::unpack(std::io::Cursor::new(b.to_vec()), it, Some(b"Pass 1")).and_then(|mut r| r.read_to_end(&mut v).map_err(|e| e.to_string())).map(|_| v)
            };
            let whole = read(&b).unwrap();
            let mut told = 0;
            for at in 0..b.len().min(400) {
                let mut c = b.clone();
                c[at] ^= 0x10;
                match read(&c) {
                    Err(_) => told += 1,
                    Ok(v) => assert!(v == whole, "{n}: byte {at}"),
                }
            }
            assert!(told > 40, "{n}: {told}");
        }
    }

    /// A real archive: `TEKA_LOCKED=<archive> TEKA_LOCKED_KEY=<password> cargo test real_locked -- --ignored --nocapture`. Nothing is written.
    #[test]
    #[ignore]
    fn real_locked() {
        crate::win::com_init();
        let a = PathBuf::from(std::env::var_os("TEKA_LOCKED").unwrap());
        let t = std::time::Instant::now();
        look(&a);
        let l = locked(&a).unwrap();
        println!("listed in {:.2} s, {} locked", t.elapsed().as_secs_f32(), l.len());
        println!("wrong: {:?}", attempt(&a, "certainly not"));
        let t = std::time::Instant::now();
        attempt(&a, &std::env::var("TEKA_LOCKED_KEY").unwrap()).unwrap();
        println!("opened in {:.2} s", t.elapsed().as_secs_f32());
        let mut all: Vec<&String> = l.iter().collect();
        all.sort();
        let t = std::time::Instant::now();
        let (mut n, mut bytes, mut pics) = (0, 0, 0);
        for x in all.iter().step_by((all.len() / 300).max(1)) {
            let b = crate::archive::read_bytes(&a, x).unwrap();
            pics += (crate::imaging::is_image(Path::new(x)) && crate::imaging::decode_for(Path::new(x), &b, Some(128)).is_ok()) as usize;
            (n, bytes) = (n + 1, bytes + b.len());
        }
        println!("{n} files with the right sums, {} MB, {pics} pictures, {:.2} s", bytes >> 20, t.elapsed().as_secs_f32());
    }

    /// An archive that another part reads, or a damaged one: it is known afterwards that nothing is asked for.
    #[test]
    fn looked_at_once() {
        let d = std::env::temp_dir().join(format!("teka-look-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["bad.zip", "bad.7z", "bad.tar", "bad.gz"] {
            std::fs::write(d.join(n), "not an archive").unwrap();
            look(&d.join(n));
            assert!(listed(&d.join(n)) && !wants(&d.join(n), &[]), "{n}");
        }
        assert!(!wants(&d.join("none.zip"), &[]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A big file is not read to its end only for the password; “Cancel” remembers nothing; a file with another password is asked for
    /// by itself.
    #[test]
    fn stopped_and_odd() {
        let a = sample("lock-old.zip");
        let b = std::env::temp_dir().join(format!("teka-odd-{}.zip", std::process::id()));
        std::fs::copy(&a, &b).unwrap();
        look(&b);
        assert!(try_key(&b, "Pass 1", None, &AtomicBool::new(true)).is_err() && asks(&b));
        assert_eq!(attempt(&b, "Pass 1"), Ok(()));
        doubt(&b, "Тека/фото.png");
        assert!(asks(&b) && wants(&b, &["Тека/фото.png".into()]) && !wants(&b, &["Тека/таємне.txt".into()]));
        assert_eq!(attempt(&b, "інший").err(), Some(wrong()));
        assert!(crate::archive::read_bytes(&b, "Тека/таємне.txt").is_ok(), "the old one still opens the others");
        assert_eq!(attempt(&b, "Pass 1"), Ok(()));
        assert!(!asks(&b));
        std::fs::remove_file(&b).unwrap();
    }
}
