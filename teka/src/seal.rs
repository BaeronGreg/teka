//! Settings backups with a password (0.56). The key is made of the password by PBKDF2-HMAC-SHA256, the contents are encrypted by
//! AES-256-GCM: both come from Windows (CNG), nothing is invented here. A changed file or a wrong password gives an error, never
//! wrong settings.
//!
//! The password for automatic backups is kept in `teka-backup.key`, encrypted by Windows (DPAPI): only the same user on the same PC
//! can read it. Anywhere else the password has to be typed.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

/// The key of the outer object. Not `"backup"`: a Teka that knows no passwords would take such a file for a backup with
/// nothing in it and reset the settings.
pub const HEAD: &str = "teka_locked_backup";
const FORMAT: u64 = 1;
/// What OWASP recommends for PBKDF2 with SHA-256; about a third of a second.
const ROUNDS: u64 = 600_000;
const NONCE: usize = 12;
const TAG: usize = 16;

fn failed() -> String {
    crate::i18n::t("Windows не дала зашифрувати чи розшифрувати копію").into()
}

/// Random bytes, or nothing: a key without them is no key.
pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    (unsafe { BCryptGenRandom(null_mut(), b.as_mut_ptr(), N as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) } == 0).then_some(b)
}

fn key_of(pass: &str, salt: &[u8], rounds: u64) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    unsafe {
        let mut alg = null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, null(), BCRYPT_ALG_HANDLE_HMAC_FLAG) != 0 {
            return None;
        }
        let r = BCryptDeriveKeyPBKDF2(alg, pass.as_ptr(), pass.len() as u32, salt.as_ptr(), salt.len() as u32, rounds, key.as_mut_ptr(), 32, 0);
        BCryptCloseAlgorithmProvider(alg, 0);
        (r == 0).then_some(key)
    }
}

/// AES-256-GCM. `head` is not hidden, but it cannot be changed either. None — also for a wrong key or changed bytes.
fn aes(lock: bool, key: &[u8; 32], nonce: &[u8], head: &[u8], data: &[u8], tag: &mut [u8; TAG]) -> Option<Vec<u8>> {
    unsafe {
        let (mut alg, mut k) = (null_mut(), null_mut());
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, null(), 0) != 0 {
            return None;
        }
        let mode = BCRYPT_CHAIN_MODE_GCM;
        let bytes = crate::win::wide("ChainingModeGCM").len() * 2;
        let mut out = None;
        if BCryptSetProperty(alg, BCRYPT_CHAINING_MODE, mode as *const u8, bytes as u32, 0) == 0 && BCryptGenerateSymmetricKey(alg, &mut k, null_mut(), 0, key.as_ptr(), 32, 0) == 0 {
            let mut info: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of_val(&info) as u32;
            info.dwInfoVersion = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION;
            (info.pbNonce, info.cbNonce) = (nonce.as_ptr() as *mut u8, nonce.len() as u32);
            (info.pbAuthData, info.cbAuthData) = (head.as_ptr() as *mut u8, head.len() as u32);
            (info.pbTag, info.cbTag) = (tag.as_mut_ptr(), TAG as u32);
            let mut b = vec![0u8; data.len()];
            let mut n = 0;
            let info = &info as *const _ as *const core::ffi::c_void;
            let r = if lock {
                BCryptEncrypt(k, data.as_ptr(), data.len() as u32, info, null_mut(), 0, b.as_mut_ptr(), b.len() as u32, &mut n, 0)
            } else {
                BCryptDecrypt(k, data.as_ptr(), data.len() as u32, info, null_mut(), 0, b.as_mut_ptr(), b.len() as u32, &mut n, 0)
            };
            out = (r == 0 && n as usize == data.len()).then_some(b);
        }
        if !k.is_null() {
            BCryptDestroyKey(k);
        }
        BCryptCloseAlgorithmProvider(alg, 0);
        out
    }
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.chunks(4) {
        let mut n = 0u32;
        for b in c {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            n = n << 6 | v as u32;
        }
        match c.len() {
            4 => out.extend(&n.to_be_bytes()[1..]),
            3 => out.extend([(n >> 10) as u8, (n >> 2) as u8]),
            2 => out.push((n >> 4) as u8),
            _ => return None,
        }
    }
    Some(out)
}

/// A backup as the text of a file with a password. `meta` (groups, description, version) can be read without it.
pub fn lock(plain: &Value, meta: &Value, pass: &str) -> Result<String, String> {
    lock_with(plain, meta, pass, ROUNDS)
}

fn lock_with(plain: &Value, meta: &Value, pass: &str, rounds: u64) -> Result<String, String> {
    let body = serde_json::to_vec(plain).map_err(|e| crate::model::any_err(&e))?;
    let (salt, nonce) = (random::<16>().ok_or_else(failed)?, random::<NONCE>().ok_or_else(failed)?);
    let mut head = meta.as_object().cloned().unwrap_or_default();
    head.insert("format".into(), json!(FORMAT));
    head.insert("rounds".into(), json!(rounds));
    head.insert("salt".into(), json!(crate::webdav::base64(&salt)));
    let head = Value::Object(head);
    let key = key_of(pass, &salt, rounds).ok_or_else(failed)?;
    let mut tag = [0u8; TAG];
    let data = aes(true, &key, &nonce, head.to_string().as_bytes(), &body, &mut tag).ok_or_else(failed)?;
    let all = [&nonce[..], &data, &tag].concat();
    serde_json::to_string_pretty(&json!({ HEAD: head, "data": crate::webdav::base64(&all) })).map_err(|e| crate::model::any_err(&e))
}

/// What can be read of a locked backup without the password; None — it is not one.
pub fn head(v: &Value) -> Option<&Value> {
    v.get(HEAD).filter(|h| h.is_object())
}

pub fn unlock(v: &Value, pass: &str) -> Result<Value, String> {
    let wrong = || crate::i18n::t("Неправильний пароль, або файл копії змінено чи пошкоджено").to_string();
    let head = head(v).ok_or_else(wrong)?;
    if head.get("format").and_then(Value::as_u64) != Some(FORMAT) {
        return Err(crate::i18n::t("Цю копію зроблено новішою версією «Теки»").into());
    }
    // a made-up number of rounds must not hang the window
    let rounds = head.get("rounds").and_then(Value::as_u64).filter(|r| (1..=10_000_000).contains(r)).ok_or_else(wrong)?;
    let salt = head.get("salt").and_then(Value::as_str).and_then(from_base64).ok_or_else(wrong)?;
    let all = v.get("data").and_then(Value::as_str).and_then(from_base64).filter(|a| a.len() > NONCE + TAG).ok_or_else(wrong)?;
    let (nonce, rest) = all.split_at(NONCE);
    let (data, end) = rest.split_at(rest.len() - TAG);
    let mut tag = [0u8; TAG];
    tag.copy_from_slice(end);
    let key = key_of(pass, &salt, rounds).ok_or_else(failed)?;
    let body = aes(false, &key, nonce, head.to_string().as_bytes(), data, &mut tag).ok_or_else(wrong)?;
    serde_json::from_slice(&body).map_err(|_| wrong())
}

// ---------------------------------------------------------------- the password for automatic backups

fn key_file() -> PathBuf {
    crate::config::path().with_file_name("teka-backup.key")
}

/// Whether new backups get the password kept on this PC.
pub fn is_on() -> bool {
    key_file().is_file()
}

/// The kept password: None — backups are not locked. An error — it cannot be read here (another PC or user): a backup without
/// a password must not be made silently then.
pub fn kept() -> Result<Option<String>, String> {
    if !is_on() {
        return Ok(None);
    }
    let read = std::fs::read(key_file()).ok().and_then(|b| crate::cloud::dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).filter(|p| !p.is_empty());
    read.map(Some).ok_or_else(|| crate::i18n::t("Збережений пароль копій на цьому ПК не читається. Задайте його знову: Налаштування → Система → Скидання й резервна копія.").into())
}

/// Keep the password for new backups, or forget it.
pub fn keep(pass: Option<&str>) -> Result<(), String> {
    match pass {
        Some(p) => {
            let b = crate::cloud::dpapi(p.as_bytes(), true).ok_or_else(failed)?;
            std::fs::write(key_file(), b).map_err(|e| crate::model::io_err(&e))
        }
        None if is_on() => std::fs::remove_file(key_file()).map_err(|e| crate::model::io_err(&e)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_answers() {
        // PBKDF2-HMAC-SHA256, “password”, “salt”: one round and 4096 rounds
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(&key_of("password", b"salt", 1).unwrap()), "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
        assert_eq!(hex(&key_of("password", b"salt", 4096).unwrap()), "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a");
        // AES-256-GCM of the specification, case 14: a zero key and a zero block
        let mut tag = [0u8; TAG];
        let c = aes(true, &[0; 32], &[0; 12], &[], &[0; 16], &mut tag).unwrap();
        assert_eq!((hex(&c), hex(&tag)), ("cea7403d4d606b6e074ec5d3baf39d18".into(), "d0d1c8a799996bf0265b98b5d48ab919".into()));
    }

    #[test]
    fn locked_and_opened() {
        let plain = json!({"tabs": [["C:\\Таємне"], []], "nav": {"lang": "uk"}});
        let meta = json!({"groups": ["tabs"], "note": "до змін"});
        let s = lock_with(&plain, &meta, "пароль 123", 1000).unwrap();
        assert!(!s.contains("Таємне") && s.contains("до змін"));
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(unlock(&v, "пароль 123").unwrap(), plain);
        assert!(unlock(&v, "пароль 124").is_err() && unlock(&v, "").is_err());
        // the same twice gives different files
        assert_ne!(s, lock_with(&plain, &meta, "пароль 123", 1000).unwrap());
        // nothing can be changed, also not what is readable
        let mut other = v.clone();
        other[HEAD]["groups"] = json!(["labels"]);
        assert!(unlock(&other, "пароль 123").is_err());
        let mut b = from_base64(v["data"].as_str().unwrap()).unwrap();
        for at in [0, 20, b.len() - 1] {
            b[at] ^= 1;
            let mut other = v.clone();
            other["data"] = json!(crate::webdav::base64(&b));
            assert!(unlock(&other, "пароль 123").is_err());
            b[at] ^= 1;
        }
        let mut newer = v.clone();
        newer[HEAD]["format"] = json!(2);
        assert!(unlock(&newer, "пароль 123").is_err());
        for bad in [json!({}), json!({HEAD: {}}), json!({HEAD: {"format": 1, "rounds": 99_000_000_000_u64, "salt": "AA"}, "data": "????"})] {
            assert!(unlock(&bad, "x").is_err());
        }
    }

    #[test]
    fn base64_there_and_back() {
        for n in 0..9 {
            let b: Vec<u8> = (0..n).map(|i: u8| i.wrapping_mul(37).wrapping_add(200)).collect();
            assert_eq!(from_base64(&crate::webdav::base64(&b)), Some(b));
        }
    }
}
