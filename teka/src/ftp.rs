//! FTP through WinINet, SFTP (`sftp://` addresses, implemented in `sftp.rs`), WebDAV (`dav://`, `davs://` —
//! `webdav.rs`) and cloud storage (`gdrive://`, `onedrive://`, `dropbox://` — `cloud.rs`, 0.37): a server as a
//! folder (“ftp://user@server:port/path”, “sftp://user@server/path”, “davs://server/path”). Listing, downloading
//! (copying from FTP), uploading (copying to FTP), deleting, new folders. Every operation opens a connection of its
//! own — it can run in any thread. The password is not stored in the settings: only in memory while running or (if
//! wanted) in Windows Credential Manager (the target “Teka:ftp://user@server”). Names (0.44.5): the A-functions of
//! WinINet are called with raw bytes — UTF-8 (after “OPTS UTF8 ON”); names from old servers that are not UTF-8 are
//! read in the ANSI code page and returned to the server as the same bytes (`RAW_NAMES`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use windows_sys::Win32::Networking::WinInet::*;

use crate::model::Entry;
use crate::win::wide;

/// A server: (the address without a password “ftp://user@host:port”, host, port, user).
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub base: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// SFTP (otherwise FTP).
    pub sftp: bool,
    /// WebDAV (0.35): 0 — no, 1 — HTTP (dav://), 2 — HTTPS (davs://).
    pub dav: u8,
    /// Cloud storage (0.37): 0 — no, 1 — Google Drive, 2 — OneDrive, 3 — Dropbox (`cloud::Kind::of`). The “host” of
    /// the address is the name of the account.
    pub cloud: u8,
}

static PASSWORDS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Schemes of remote servers: (scheme, default port).
pub const SCHEMES: [(&str, u16); 7] = [("ftp", 21), ("sftp", 22), ("dav", 80), ("davs", 443), ("gdrive", 0), ("onedrive", 0), ("dropbox", 0)];

/// Number of the scheme in `SCHEMES` if the string is the address of a remote server.
fn scheme_of(s: &str) -> Option<usize> {
    SCHEMES.iter().position(|(sc, _)| {
        let n = sc.len() + 3;
        s.len() > n && s.get(..n).is_some_and(|p| p.eq_ignore_ascii_case(&format!("{sc}://")))
    })
}

/// An FTP, SFTP or WebDAV address.
pub fn is_ftp(s: &str) -> bool {
    scheme_of(s).is_some()
}

/// Server type by the address — for the address book and the tree (0.36).
pub fn kind_label(url: &str) -> &'static str {
    match scheme_of(url) {
        Some(0) => "FTP",
        Some(1) => "SFTP",
        Some(2) => "WebDAV",
        Some(3) => "WebDAV HTTPS",
        Some(4) => "Google Drive",
        Some(5) => "OneDrive",
        Some(6) => "Dropbox",
        _ => "",
    }
}

/// The address without the scheme — for labels (“user@host”).
pub fn strip_scheme(s: &str) -> &str {
    match scheme_of(s) {
        Some(k) => &s[SCHEMES[k].0.len() + 3..],
        None => s,
    }
}

pub fn is_ftp_path(p: &Path) -> bool {
    is_ftp(&p.to_string_lossy())
}

pub(crate) fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse an address: (server, path “/a/b”, the password from the address if there was one).
pub fn parse(url: &str) -> Option<(Site, String, Option<String>)> {
    let url = url.trim().replace('\\', "/");
    let k = scheme_of(&url)?;
    let (scheme, def_port) = SCHEMES[k];
    let sftp = k == 1;
    let dav = if k == 2 || k == 3 { k as u8 - 1 } else { 0 };
    let cloud = if k >= 4 { k as u8 - 3 } else { 0 };
    let rest = &url[scheme.len() + 3..];
    let (auth_host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (auth, hostport) = match auth_host.rfind('@') {
        Some(i) => (Some(&auth_host[..i]), &auth_host[i + 1..]),
        None => (None, auth_host),
    };
    let (user, pass) = match auth {
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (pct_decode(u), Some(pct_decode(p))),
            None => (pct_decode(a), None),
        },
        // SFTP without a name — the Windows user name (as in ssh)
        None if sftp => (std::env::var("USERNAME").unwrap_or_default(), None),
        // WebDAV without a name — no sign-in
        None if dav > 0 || cloud > 0 => (String::new(), None),
        None => ("anonymous".to_string(), None),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h.to_string(), p.parse().ok()?),
        _ => (hostport.to_string(), def_port),
    };
    if host.is_empty() {
        return None;
    }
    let base = format!(
        "{scheme}://{}{}{}",
        if (user == "anonymous" && k == 0) || user.is_empty() { String::new() } else { format!("{user}@") },
        host,
        if port == def_port { String::new() } else { format!(":{port}") }
    );
    let mut path = path.trim_end_matches('/').to_string();
    if path.is_empty() {
        path = "/".into();
    }
    Some((Site { base, host, port, user, sftp, dav, cloud }, path, pass))
}

/// Content of the “Server” field of the connection dialog, split into parts (0.44.5): people often paste a full
/// address there (“ftp://name@192.168.0.2:2121/folder”), not just the server name.
#[derive(Debug, Default, PartialEq)]
pub struct HostField {
    pub host: String,
    /// Protocol number of the dialog (as in `SCHEMES`: 0 FTP, 1 SFTP, 2 WebDAV HTTP, 3 WebDAV HTTPS) if the address
    /// was given with a scheme. Before 0.46.7 HTTPS and HTTP were swapped here: “davs://” connected without
    /// encryption.
    pub proto: Option<u8>,
    pub user: Option<String>,
    pub port: Option<String>,
    pub path: Option<String>,
}

pub fn host_field(s: &str) -> HostField {
    let mut s = s.trim().replace('\\', "/");
    let mut f = HostField::default();
    if let Some(i) = s.find("://") {
        f.proto = match s[..i].to_ascii_lowercase().as_str() {
            "ftp" => Some(0),
            "sftp" | "ssh" => Some(1),
            "dav" | "http" => Some(2),
            "davs" | "https" => Some(3),
            _ => None,
        };
        s = s[i + 3..].to_string();
    }
    if let Some(i) = s.find('/') {
        let p = s[i..].trim_end_matches('/');
        if !p.is_empty() {
            f.path = Some(p.to_string());
        }
        s.truncate(i);
    }
    if let Some(i) = s.rfind('@') {
        let u = s[..i].split(':').next().unwrap_or("");
        if !u.is_empty() {
            f.user = Some(pct_decode(u));
        }
        s = s[i + 1..].to_string();
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            f.port = Some(p.to_string());
            s = h.to_string();
        }
    }
    f.host = s;
    f
}

/// The full address of an item.
pub fn join(base: &str, dir: &str, name: &str) -> String {
    format!("{}{}/{}", base, dir.trim_end_matches('/'), name)
}

/// Split the virtual path of an item into (server, path).
pub fn split(p: &Path) -> Option<(Site, String)> {
    // in an address typed by hand “\\” is a slash; in the name of a file on a server it is a sign like any other, and the wrong file
    // would be taken or deleted
    parse(&p.to_string_lossy().replace('\\', "\u{FFFC}")).map(|(s, path, _)| (s, path.replace('\u{FFFC}', "\\")))
}

pub fn remember_password(base: &str, pass: &str, save: bool) {
    PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(base.to_string(), pass.to_string());
    if save {
        crate::win::cred_write(&format!("Teka:{base}"), pass);
    }
}

pub fn forget_password(base: &str) {
    if let Some(m) = PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.remove(base);
    }
}

pub fn password(site: &Site) -> Option<String> {
    if let Some(p) = PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&site.base)) {
        return Some(p.clone());
    }
    if site.user == "anonymous" && !site.sftp {
        return Some("teka@".into());
    }
    let p = crate::win::cred_read(&format!("Teka:{}", site.base))?;
    PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(site.base.clone(), p.clone());
    Some(p)
}

/// The text in the pane while the connection is being made.
pub const LOADING: crate::i18n::TextKey = k!("Підключення до сервера…");

/// A sign-in error — a password is needed.
pub const NEED_PASSWORD: crate::i18n::TextKey = k!("Потрібен пароль");

pub(crate) struct Handle(pub(crate) *mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { InternetCloseHandle(self.0) };
        }
    }
}

pub(crate) fn last_error(what: &str) -> String {
    unsafe {
        let code = windows_sys::Win32::Foundation::GetLastError();
        let mut detail = String::new();
        if code == ERROR_INTERNET_EXTENDED_ERROR {
            let mut e = 0u32;
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            if InternetGetLastResponseInfoW(&mut e, buf.as_mut_ptr(), &mut len) != 0 {
                detail = String::from_utf16_lossy(&buf[..len as usize]).trim().lines().last().unwrap_or("").to_string();
            }
        }
        let text = match code {
            ERROR_INTERNET_NAME_NOT_RESOLVED => crate::i18n::t("сервер не знайдено").to_string(),
            ERROR_INTERNET_TIMEOUT => crate::i18n::t("час очікування вичерпано").to_string(),
            ERROR_INTERNET_CANNOT_CONNECT => crate::i18n::t("не вдалося з'єднатися").to_string(),
            ERROR_INTERNET_LOGIN_FAILURE | ERROR_INTERNET_INCORRECT_PASSWORD | ERROR_INTERNET_INCORRECT_USER_NAME => crate::i18n::t("невірне ім'я або пароль").to_string(),
            // the words of the server itself, as a quotation
            ERROR_INTERNET_EXTENDED_ERROR => crate::tr!("сервер відповів: «{}»", detail),
            c => crate::tr!("помилка {c}", c),
        };
        if detail.starts_with("530") || matches!(code, ERROR_INTERNET_LOGIN_FAILURE | ERROR_INTERNET_INCORRECT_PASSWORD) {
            return NEED_PASSWORD.t().to_string();
        }
        format!("FTP: {what}: {text}")
    }
}

/// A connection: (session, connection).
fn connect(site: &Site) -> Result<(Handle, Handle), String> {
    let Some(pass) = password(site) else { return Err(NEED_PASSWORD.t().into()) };
    unsafe {
        let s = Handle(InternetOpenW(wide("Teka").as_ptr(), INTERNET_OPEN_TYPE_PRECONFIG, std::ptr::null(), std::ptr::null(), 0));
        if s.0.is_null() {
            return Err(last_error("WinINet"));
        }
        let t: u32 = 15000;
        for opt in [INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT, INTERNET_OPTION_SEND_TIMEOUT] {
            InternetSetOptionW(s.0, opt, &t as *const u32 as *const c_void, 4);
        }
        let c = Handle(InternetConnectW(
            s.0,
            wide(&site.host).as_ptr(),
            site.port,
            wide(&site.user).as_ptr(),
            wide(&pass).as_ptr(),
            INTERNET_SERVICE_FTP,
            INTERNET_FLAG_PASSIVE,
            0,
        ));
        if c.0.is_null() {
            let e = last_error(crate::i18n::t("з'єднання"));
            if e == NEED_PASSWORD.t() {
                if let Some(m) = PASSWORDS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    m.remove(&site.base);
                }
            }
            return Err(e);
        }
        // names in UTF-8 (servers that cannot do it answer with an error — then the bytes stay as they are)
        FtpCommandA(c.0, 0, FTP_TRANSFER_TYPE_ASCII, b"OPTS UTF8 ON\0".as_ptr(), 0, std::ptr::null_mut());
        Ok((s, c))
    }
}

fn ft_to_time(ft: &windows_sys::Win32::Foundation::FILETIME) -> Option<SystemTime> {
    let v = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    if v == 0 {
        return None;
    }
    // 100-ns intervals since 1601
    let unix = v.checked_sub(116_444_736_000_000_000)? / 10;
    Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_micros(unix))
}

fn find_name(d: &windows_sys::Win32::Storage::FileSystem::WIN32_FIND_DATAA) -> String {
    let n = d.cFileName.iter().position(|&c| c == 0).unwrap_or(d.cFileName.len());
    let b: Vec<u8> = d.cFileName[..n].iter().map(|&c| c as u8).collect();
    from_srv(&b)
}

/// Server names that are not UTF-8 (old servers with an ANSI code page): the shown name → raw bytes.
static RAW_NAMES: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);

/// Bytes of a name from the server → text: UTF-8, otherwise the ANSI code page (and remember the bytes for the way
/// back).
fn from_srv(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let s = crate::win::decode_cp(b, 0); // CP_ACP
            RAW_NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(s.clone(), b.to_vec());
            s
        }
    }
}

/// A path or command for the server: UTF-8 with a zero at the end; parts of a path read from an old server — with
/// their own bytes.
fn to_srv(path: impl AsRef<str>) -> Vec<u8> {
    let m = RAW_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for (i, part) in path.as_ref().split('/').enumerate() {
        if i > 0 {
            out.push(b'/');
        }
        match m.as_ref().and_then(|m| m.get(part)) {
            Some(b) => out.extend_from_slice(b),
            None => out.extend_from_slice(part.as_bytes()),
        }
    }
    out.push(0);
    out
}

/// A raw folder listing: (name, is it a folder, size, time).
fn list_raw(c: &Handle, dir: &str) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    unsafe {
        if FtpSetCurrentDirectoryA(c.0, to_srv(dir).as_ptr()) == 0 {
            return Err(last_error(&crate::tr!("тека «{dir}»", dir)));
        }
        let mut d: windows_sys::Win32::Storage::FileSystem::WIN32_FIND_DATAA = std::mem::zeroed();
        let f = FtpFindFirstFileA(c.0, std::ptr::null(), &mut d, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
        let mut v = Vec::new();
        if f.is_null() {
            let code = windows_sys::Win32::Foundation::GetLastError();
            if code == windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES {
                return Ok(v);
            }
            return Err(last_error(crate::i18n::t("перелік")));
        }
        let f = Handle(f);
        loop {
            let name = find_name(&d);
            if name != "." && name != ".." && !name.is_empty() {
                let is_dir = d.dwFileAttributes & 0x10 != 0;
                let size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
                v.push((name, is_dir, size, ft_to_time(&d.ftLastWriteTime)));
            }
            if InternetFindNextFileA(f.0, &mut d as *mut _ as *mut c_void) == 0 {
                break;
            }
        }
        Ok(v)
    }
}

/// Content of a server folder as list items.
pub fn list(site: &Site, dir: &str) -> Result<Vec<Entry>, String> {
    let raw = if site.sftp {
        crate::sftp::list(site, dir)?
    } else if site.dav > 0 {
        crate::webdav::list(site, dir)?
    } else if site.cloud > 0 {
        crate::cloud::list(site, dir)?
    } else {
        let (_s, c) = connect(site)?;
        list_raw(&c, dir)?
    };
    Ok(raw
        .into_iter()
        .map(|(name, is_dir, size, mtime)| {
            let ext = if is_dir { String::new() } else { Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
            Entry {
                skey: crate::win::sort_key(&name),
                path: PathBuf::from(join(&site.base, dir, &name)),
                is_dir,
                size: if is_dir { 0 } else { size },
                modified: mtime,
                created: None,
                dir_size: None,
                depth: 0,
                label: 0,
                status: 0,
                attrs: if is_dir { 0x10 } else { 0x20 },
                ext,
                type_name: String::new(),
                accessed: None,
                extra: Vec::new(),
                name,
            }
        })
        .collect())
}

// ---------------------------------------------------------------- resuming (0.27)
// A file is transferred into “name.<number>.teka-part” and renamed only after the complete transfer. If the transfer broke off,
// this part stays, and the next transfer of the same file continues from its end. The number stands for the server, the path, the
// size and the time of the file: until 0.59 it was “name.part”, and what was left of another file (a changed one, one of another
// server, one of a browser) got the rest of this one.

/// Temporary name of the file being transferred.
pub fn part_name(name: &str, id: u64) -> String {
    let (dir, name) = name.rsplit_once('/').map_or(("", name), |(d, n)| (&name[..d.len() + 1], n));
    // a name has 255 bytes at most on Linux, and a Cyrillic letter takes two
    let mut end = name.len().min(230);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let short = &name[..end];
    format!("{dir}{short}.{:08x}{PART}", id as u32)
}

const PART: &str = ".teka-part";

/// What tells one file from another: where it is from, its size and time. `None` — it is not known, so nothing can be continued.
pub fn part_id(from: &str, path: &str, size: Option<u64>, time: Option<SystemTime>) -> Option<u64> {
    let secs = time?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    // FNV-1a: the same in every version of Teka
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in format!("{from}\n{path}\n{}\n{secs}", size?).bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    Some(h ^ (h >> 32))
}

/// The local part next to the file and the byte to continue from.
pub fn part_of(local: &Path, id: Option<u64>, size: Option<u64>) -> (PathBuf, u64) {
    let name = local.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let part = local.with_file_name(part_name(&name, id.unwrap_or(0)));
    let have = if id.is_some() { std::fs::metadata(&part).map_or(0, |m| m.len()) } else { 0 };
    (part, resume_offset(have, size))
}

/// Names of a server as they are written here: it may be Linux, where “..\\..\\x.bat” and “C:x” are ordinary names, and Windows
/// takes them for paths. “README” and “readme” are two files there and one here: the second one gets a number.
pub fn local_names(names: &[&str]) -> Vec<String> {
    let clean: Vec<String> = names.iter().map(|n| crate::virtdrop::clean(n, 240)).collect();
    let mut taken = std::collections::HashSet::new();
    // those that stay as they are come first
    let mut out: Vec<Option<String>> = names.iter().zip(&clean).map(|(n, c)| (n == c && taken.insert(c.to_lowercase())).then(|| c.clone())).collect();
    for (o, c) in out.iter_mut().zip(clean).filter(|x| x.0.is_none()) {
        let name = if taken.contains(&c.to_lowercase()) { crate::archive::free_name(&c, &taken) } else { c };
        taken.insert(name.to_lowercase());
        *o = Some(name);
    }
    out.into_iter().flatten().collect()
}

/// The names of the chosen items (addresses or paths on a server) in the folder they are downloaded into.
pub fn local_tops(remote: &[&str]) -> Vec<String> {
    local_names(&remote.iter().map(|r| r.trim_end_matches('/').rsplit('/').next().unwrap_or_default()).collect::<Vec<_>>())
}

/// Whether what comes from this server is “from the internet” for Windows: not from this PC or its own network.
fn is_far(site: &Site) -> bool {
    use std::net::IpAddr;
    if site.cloud > 0 {
        return true;
    }
    let host = site.host.trim_matches(['[', ']']).to_lowercase();
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => !(a.is_private() || a.is_loopback() || a.is_link_local()),
        Ok(IpAddr::V6(a)) => !(a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local()),
        Err(_) => host.contains('.') && ![".local", ".lan", ".home", ".internal", ".home.arpa", ".fritz.box"].iter().any(|e| host.ends_with(e)),
    }
}

/// The byte to continue from: the size of the part if it is smaller than the whole file (otherwise — anew).
pub fn resume_offset(part_len: u64, total: Option<u64>) -> u64 {
    match total {
        Some(t) if part_len >= t => 0,
        _ => part_len,
    }
}

/// Size and time of a file on the server (from the listing of the parent folder).
fn remote_file(c: &Handle, remote: &str) -> Option<(u64, Option<SystemTime>)> {
    let (dir, name) = remote.rsplit_once('/')?;
    let dir = if dir.is_empty() { "/" } else { dir };
    list_raw(c, dir).ok()?.into_iter().find(|x| x.0 == name && !x.1).map(|x| (x.2, x.3))
}

/// Download one file with resuming (REST); `known` — its size and time on the server.
fn get_file(site: &Site, c: &Handle, remote: &str, local: &Path, known: Option<(u64, Option<SystemTime>)>) -> Result<(), String> {
    use std::io::Write;
    let known = known.or_else(|| remote_file(c, remote));
    let size = known.map(|k| k.0);
    let (part, mut off) = part_of(local, part_id(&site.base, remote, size, known.and_then(|k| k.1)), size);
    unsafe {
        if off > 0 && FtpCommandA(c.0, 0, FTP_TRANSFER_TYPE_BINARY, to_srv(&format!("REST {off}")).as_ptr(), 0, std::ptr::null_mut()) == 0 {
            off = 0; // the server cannot continue — anew
        }
        let h = FtpOpenFileA(c.0, to_srv(remote).as_ptr(), 0x8000_0000, FTP_TRANSFER_TYPE_BINARY | INTERNET_FLAG_RELOAD, 0); // GENERIC_READ
        if h.is_null() {
            return Err(last_error(&crate::tr!("завантаження «{remote}»", remote)));
        }
        let h = Handle(h);
        let mut o = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(off > 0)
            .truncate(off == 0)
            .open(&part)
            .map_err(|e| crate::tr!("«{}»: {}", part.display(), crate::model::io_err(&e)))?;
        let mut buf = vec![0u8; 1 << 16];
        let mut got = off;
        loop {
            let mut n = 0u32;
            if InternetReadFile(h.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) == 0 {
                return Err(last_error(&crate::tr!("завантаження «{remote}» (обірвано, продовжиться з {} — повторіть)", remote, crate::model::fmt_size(got))));
            }
            if n == 0 {
                break;
            }
            o.write_all(&buf[..n as usize]).map_err(|e| crate::model::io_err(&e))?;
            got += n as u64;
        }
        drop(o);
        drop(h);
        if size.is_some_and(|s| s != got) {
            // the server ignored REST (appended the whole file) or the transfer is incomplete — do not leave a
            // damaged file
            let _ = std::fs::remove_file(&part);
            return Err(crate::tr!("FTP: завантаження «{remote}»: розмір не збігся ({got} замість {}), повторіть", remote, got, size.unwrap_or(0)));
        }
    }
    finish_part(site, &part, local)
}

/// The part → the real name (an existing file goes into the Recycle Bin).
pub fn finish_part(site: &Site, part: &Path, local: &Path) -> Result<(), String> {
    if is_far(site) {
        crate::virtdrop::mark(part);
    }
    // what is left of an earlier version of a big file would stay for good
    if std::fs::metadata(part).is_ok_and(|m| m.len() >= 1 << 20) {
        let name = part.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let head = &name[..name.len().saturating_sub(PART.len() + 8)];
        for e in part.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != name && n.strip_prefix(head).and_then(|r| r.strip_suffix(PART)).is_some_and(|r| r.len() == 8 && r.bytes().all(|b| b.is_ascii_hexdigit())) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    crate::copier::take_place(part, local).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))
}

fn get_tree(site: &Site, c: &Handle, remote: &str, is_dir: bool, local: &Path) -> Result<(), String> {
    if !is_dir {
        return get_file(site, c, remote, local, None);
    }
    std::fs::create_dir_all(local).map_err(|e| crate::model::io_err(&e))?;
    let v = list_raw(c, remote)?;
    let here = local_names(&v.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((name, d, size, time), here) in v.into_iter().zip(here) {
        let r = format!("{}/{}", remote.trim_end_matches('/'), name);
        if d {
            get_tree(site, c, &r, true, &local.join(here))?;
        } else {
            get_file(site, c, &r, &local.join(here), Some((size, time)))?;
        }
    }
    Ok(())
}

/// Download items (virtual paths) into a local folder. Returns what was created (for undo).
pub fn download(items: &[(PathBuf, bool)], dest: &Path) -> Result<Vec<PathBuf>, String> {
    let Some((site, _)) = items.first().and_then(|(p, _)| split(p)) else { return Ok(Vec::new()) };
    if site.sftp {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::sftp::download(&site, &v, dest);
    }
    if site.dav > 0 {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::webdav::download(&site, &v, dest);
    }
    if site.cloud > 0 {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::cloud::download(&site, &v, dest);
    }
    let (_s, c) = connect(&site)?;
    let mut created = Vec::new();
    let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
    let names = local_tops(&v.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((remote, is_dir), name) in v.iter().zip(names) {
        let local = dest.join(name);
        if !local.exists() {
            created.push(local.clone());
        }
        get_tree(&site, &c, remote, *is_dir, &local)?;
    }
    Ok(created)
}

fn put_tree(site: &Site, c: &Handle, local: &Path, remote: &str) -> Result<(), String> {
    unsafe {
        if local.is_dir() {
            FtpCreateDirectoryA(c.0, to_srv(remote).as_ptr()); // may already exist
            for e in crate::model::kids(local)? {
                let name = e.file_name().to_string_lossy().into_owned();
                put_tree(site, c, &e.path(), &format!("{}/{}", remote.trim_end_matches('/'), name))?;
            }
            return Ok(());
        }
    }
    put_file(site, c, local, remote)
}

/// The part a file is uploaded into and its length.
pub fn part_there(local: &Path, remote: &str) -> Result<(String, u64), String> {
    let m = std::fs::metadata(local).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))?;
    Ok((part_name(remote, part_id("", &local.to_string_lossy(), Some(m.len()), m.modified().ok()).unwrap_or(0)), m.len()))
}

/// Upload a file with resuming: into a part (see `part_name`) on the server (APPE from the place where it broke off), then
/// rename.
fn put_file(site: &Site, c: &Handle, local: &Path, remote: &str) -> Result<(), String> {
    use std::io::{Read, Seek};
    let (part, total) = part_there(local, remote)?;
    let off = remote_file(c, &part).map_or(0, |p| resume_offset(p.0, Some(total)));
    unsafe {
        if off == 0 {
            let h = FtpOpenFileA(c.0, to_srv(&part).as_ptr(), 0x4000_0000, FTP_TRANSFER_TYPE_BINARY, 0); // GENERIC_WRITE
            if h.is_null() {
                return Err(last_error(&crate::tr!("вивантаження «{}»", local.display())));
            }
            let h = Handle(h);
            let mut f = std::fs::File::open(local).map_err(|e| crate::model::io_err(&e))?;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = f.read(&mut buf).map_err(|e| crate::model::io_err(&e))?;
                if n == 0 {
                    break;
                }
                let mut w = 0u32;
                if InternetWriteFile(h.0, buf.as_ptr() as _, n as u32, &mut w) == 0 || w as usize != n {
                    return Err(last_error(&crate::tr!("вивантаження «{}» (обірвано — повторіть, продовжиться)", local.display())));
                }
            }
        } else {
            // APPE goes on a separate connection: WinINet does not read the “226” reply after such a transfer, and
            // the next commands of the same connection would get someone else's replies
            let (_s2, c2) = connect(site)?;
            let c = &c2;
            let mut h: *mut c_void = std::ptr::null_mut();
            if FtpCommandA(c.0, 1, FTP_TRANSFER_TYPE_BINARY, to_srv(&format!("APPE {part}")).as_ptr(), 0, &mut h) == 0 || h.is_null() {
                return Err(last_error(&crate::tr!("продовження вивантаження «{}»", local.display())));
            }
            let h = Handle(h);
            let mut f = std::fs::File::open(local).map_err(|e| crate::model::io_err(&e))?;
            f.seek(std::io::SeekFrom::Start(off)).map_err(|e| crate::model::io_err(&e))?;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = f.read(&mut buf).map_err(|e| crate::model::io_err(&e))?;
                if n == 0 {
                    break;
                }
                let mut w = 0u32;
                if InternetWriteFile(h.0, buf.as_ptr() as _, n as u32, &mut w) == 0 || w as usize != n {
                    return Err(last_error(&crate::tr!("вивантаження «{}» (обірвано — повторіть, продовжиться)", local.display())));
                }
            }
        }
        if remote_file(c, &part).map(|p| p.0) != Some(total) {
            return Err(crate::tr!("FTP: вивантаження «{}»: розмір на сервері не збігся, повторіть", local.display()));
        }
        FtpDeleteFileA(c.0, to_srv(remote).as_ptr()); // an old file with the same name (there may be none)
        if FtpRenameFileA(c.0, to_srv(&part).as_ptr(), to_srv(remote).as_ptr()) == 0 {
            return Err(last_error(&crate::tr!("перейменування «{part}»", part)));
        }
    }
    Ok(())
}

/// Upload local files and folders into a server folder (`dest` — the virtual path of the folder).
pub fn upload(files: &[PathBuf], dest: &Path) -> Result<(), String> {
    let (site, dir) = split(dest).ok_or(crate::i18n::t("Невірна адреса FTP"))?;
    if site.sftp {
        return crate::sftp::upload(&site, files, &dir);
    }
    if site.dav > 0 {
        return crate::webdav::upload(&site, files, &dir);
    }
    if site.cloud > 0 {
        return crate::cloud::upload(&site, files, &dir);
    }
    let (_s, c) = connect(&site)?;
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        put_tree(&site, &c, f, &format!("{}/{}", dir.trim_end_matches('/'), name))?;
    }
    Ok(())
}

fn del_tree(c: &Handle, remote: &str, is_dir: bool) -> Result<(), String> {
    unsafe {
        if is_dir {
            for (name, d, _, _) in list_raw(c, remote)? {
                del_tree(c, &format!("{}/{}", remote.trim_end_matches('/'), name), d)?;
            }
            FtpSetCurrentDirectoryA(c.0, to_srv("/").as_ptr());
            if FtpRemoveDirectoryA(c.0, to_srv(remote).as_ptr()) == 0 {
                return Err(last_error(&crate::tr!("видалення теки «{remote}»", remote)));
            }
        } else if FtpDeleteFileA(c.0, to_srv(remote).as_ptr()) == 0 {
            return Err(last_error(&crate::tr!("видалення «{remote}»", remote)));
        }
    }
    Ok(())
}

/// Delete items on the server (permanently).
pub fn delete(items: &[(PathBuf, bool)]) -> Result<(), String> {
    let Some((site, _)) = items.first().and_then(|(p, _)| split(p)) else { return Ok(()) };
    if site.sftp {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::sftp::delete(&site, &v);
    }
    if site.dav > 0 {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::webdav::delete(&site, &v);
    }
    if site.cloud > 0 {
        let v: Vec<(String, bool)> = items.iter().filter_map(|(p, d)| split(p).map(|(_, r)| (r, *d))).collect();
        return crate::cloud::delete(&site, &v);
    }
    let (_s, c) = connect(&site)?;
    for (p, d) in items {
        if let Some((_, remote)) = split(p) {
            del_tree(&c, &remote, *d)?;
        }
    }
    Ok(())
}

/// Make a folder on the server.
pub fn mkdir(dir_url: &Path, name: &str) -> Result<(), String> {
    let (site, dir) = split(dir_url).ok_or(crate::i18n::t("Невірна адреса FTP"))?;
    if site.sftp {
        return crate::sftp::mkdir(&site, &format!("{}/{}", dir.trim_end_matches('/'), name));
    }
    if site.dav > 0 {
        return crate::webdav::mkdir(&site, &format!("{}/{}", dir.trim_end_matches('/'), name));
    }
    if site.cloud > 0 {
        return crate::cloud::mkdir(&site, &format!("{}/{}", dir.trim_end_matches('/'), name));
    }
    let (_s, c) = connect(&site)?;
    unsafe {
        if FtpCreateDirectoryA(c.0, to_srv(&format!("{}/{}", dir.trim_end_matches('/'), name)).as_ptr()) == 0 {
            return Err(last_error(crate::i18n::t("нова тека")));
        }
    }
    Ok(())
}

/// Make an empty file on the server. An upload would replace a file of the same name — that is refused.
pub fn new_file(dir_url: &Path, name: &str) -> Result<(), String> {
    let (site, dir) = split(dir_url).ok_or(crate::i18n::t("Невірна адреса FTP"))?;
    let low = name.to_lowercase();
    if list(&site, &dir)?.iter().any(|e| e.name.to_lowercase() == low) {
        return Err(crate::tr!("«{}» уже є в цій теці", name));
    }
    let tmp = std::env::temp_dir().join(format!("teka-new-{}", std::process::id()));
    let local = tmp.join(name);
    std::fs::create_dir_all(&tmp).and_then(|_| std::fs::write(&local, b"")).map_err(|e| crate::model::io_err(&e))?;
    let r = upload(std::slice::from_ref(&local), dir_url);
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_dir(&tmp);
    r
}

/// Rename on the server.
pub fn rename(item: &Path, new_name: &str) -> Result<(), String> {
    let (site, remote) = split(item).ok_or(crate::i18n::t("Невірна адреса FTP"))?;
    let parent = remote.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
    if site.sftp {
        return crate::sftp::rename(&site, &remote, &format!("{parent}/{new_name}"));
    }
    if site.dav > 0 {
        return crate::webdav::rename(&site, &remote, &format!("{parent}/{new_name}"));
    }
    if site.cloud > 0 {
        return crate::cloud::rename(&site, &remote, &format!("{parent}/{new_name}"));
    }
    let (_s, c) = connect(&site)?;
    unsafe {
        if FtpRenameFileA(c.0, to_srv(&remote).as_ptr(), to_srv(&format!("{parent}/{new_name}")).as_ptr()) == 0 {
            return Err(last_error(crate::i18n::t("перейменування")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let (s, p, pw) = parse("ftp://user:p%40ss@example.com:2121/pub/files/").unwrap();
        assert_eq!(s.base, "ftp://user@example.com:2121");
        assert_eq!((s.host.as_str(), s.port, s.user.as_str()), ("example.com", 2121, "user"));
        assert_eq!(p, "/pub/files");
        assert_eq!(pw.as_deref(), Some("p@ss"));
        let (s, p, pw) = parse("FTP://ftp.gnu.org").unwrap();
        assert_eq!((s.base.as_str(), p.as_str(), pw), ("ftp://ftp.gnu.org", "/", None));
        assert_eq!(join(&s.base, "/", "a.txt"), "ftp://ftp.gnu.org/a.txt");
        let (s2, p2) = split(Path::new("ftp://ftp.gnu.org/gnu/a.txt")).unwrap();
        assert_eq!((s2, p2.as_str()), (s, "/gnu/a.txt"));
        assert!(parse("C:\\x").is_none());
        let (s, p, _) = parse("sftp://bob@example.com/home/bob").unwrap();
        assert_eq!((s.base.as_str(), s.port, s.sftp, p.as_str()), ("sftp://bob@example.com", 22, true, "/home/bob"));
        let (s, _, _) = parse("SFTP://example.com:2222").unwrap();
        assert_eq!((s.port, s.base.contains(":2222")), (2222, true));
        assert!(is_ftp("sftp://x") && !is_ftp("sftp:/x"));
        // WebDAV (0.35)
        let (s, p, pw) = parse("davs://bob:pw@cloud.example.com/remote.php/dav/files/bob/").unwrap();
        assert_eq!((s.base.as_str(), s.port, s.dav, s.sftp, p.as_str(), pw.as_deref()), ("davs://bob@cloud.example.com", 443, 2, false, "/remote.php/dav/files/bob", Some("pw")));
        let (s, _, _) = parse("dav://127.0.0.1:8090/").unwrap();
        assert_eq!((s.base.as_str(), s.port, s.dav, s.user.as_str()), ("dav://127.0.0.1:8090", 8090, 1, ""));
        assert_eq!(strip_scheme("davs://bob@host"), "bob@host");
        assert_eq!(strip_scheme("ftp://host"), "host");
        // clouds (0.37): the “host” is the name of the account, without a port and user
        let (s, p, _) = parse("onedrive://Особистий/Документи/").unwrap();
        assert_eq!((s.base.as_str(), s.host.as_str(), s.cloud, s.dav, s.user.as_str(), p.as_str()), ("onedrive://Особистий", "Особистий", 2, 0, "", "/Документи"));
        assert_eq!(join(&s.base, &p, "a.txt"), "onedrive://Особистий/Документи/a.txt");
        let (s, p, _) = parse("gdrive://робота").unwrap();
        assert_eq!((s.base.as_str(), s.cloud, p.as_str()), ("gdrive://робота", 1, "/"));
        assert_eq!(parse("dropbox://x/a").unwrap().0.cloud, 3);
        assert_eq!((parse("davs://h").unwrap().0.cloud, parse("davs://h").unwrap().0.dav), (0, 2));
        assert_eq!((kind_label("gdrive://a"), kind_label("onedrive://a"), kind_label("dropbox://a")), ("Google Drive", "OneDrive", "Dropbox"));
        assert_eq!((kind_label("davs://h/x"), kind_label("dav://h"), kind_label("sftp://u@h"), kind_label("ftp://h"), kind_label("C:\\")), ("WebDAV HTTPS", "WebDAV", "SFTP", "FTP", ""));
    }

    /// Network checks: run by hand (`cargo test ftp -- --ignored`). TEKA_FTP_LOCAL=ftp://test:pw@127.0.0.1:2121 — a
    /// local test server with write permission.
    #[test]
    fn host_field_parts() {
        let f = host_field(" ftp://pc@192.168.0.241:7015/device/ ");
        assert_eq!(f, HostField { host: "192.168.0.241".into(), proto: Some(0), user: Some("pc".into()), port: Some("7015".into()), path: Some("/device".into()) });
        let f = host_field("192.168.0.241:7015");
        assert_eq!((f.host.as_str(), f.proto, f.port.as_deref()), ("192.168.0.241", None, Some("7015")));
        assert_eq!(host_field("sftp://srv").proto, Some(1));
        // the protocol number is the same as in SCHEMES: HTTPS stays HTTPS
        assert_eq!(SCHEMES[host_field("davs://srv").proto.unwrap() as usize].0, "davs");
        assert_eq!(SCHEMES[host_field("http://srv").proto.unwrap() as usize].0, "dav");
        assert_eq!(host_field("ftp.example.com").host, "ftp.example.com");
    }

    #[test]
    fn server_names() {
        assert_eq!(from_srv("Документи".as_bytes()), "Документи");
        assert_eq!(to_srv("/a/Документи"), [b"/a/".as_slice(), "Документи".as_bytes(), b"\0"].concat());
        // not UTF-8 (cp1251 “Тест”) — shown through ANSI, back — the same bytes
        let raw = [0xD2u8, 0xE5, 0xF1, 0xF2];
        let shown = from_srv(&raw);
        assert_eq!(to_srv(format!("/x/{shown}")), [b"/x/".as_slice(), &raw, b"\0"].concat());
    }

    /// `miniftp.py <folder> <port> <s> evil`, TEKA_FTP_EVIL=ftp://a:b@127.0.0.1:<port>: a whole server is downloaded.
    #[test]
    #[ignore]
    fn evil_server() {
        let Ok(url) = std::env::var("TEKA_FTP_EVIL") else { return };
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (site, _, pw) = parse(&url).unwrap();
        remember_password(&site.base, &pw.unwrap(), false);
        let base = std::env::temp_dir().join(format!("teka-evil-{}", std::process::id()));
        let to = base.join("a").join("b");
        std::fs::create_dir_all(&to).unwrap();
        download(&[(PathBuf::from(format!("{}/box", site.base)), true)], &to).unwrap();
        let v = list(&site, "/box").unwrap();
        let one: Vec<(PathBuf, bool)> = v.iter().map(|e| (e.path.clone(), false)).collect();
        std::fs::create_dir_all(to.join("one")).unwrap();
        download(&one, &to.join("one")).unwrap();
        let names = |d: &Path| {
            let mut n: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        println!("{:?}\n{:?}", names(&to.join("box")), names(&to.join("one")));
        assert_eq!(names(&base), ["a"]);
        assert_eq!(names(&base.join("a")), ["b"]);
        assert_eq!(names(&to), ["box", "one"]);
        assert_eq!(names(&to.join("box")).len(), v.len());
        assert_eq!(names(&to.join("one")), names(&to.join("box")));
        assert!(!Path::new(r"C:\Users\Public\teka-evil.txt").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Whatever a server calls its files, they stay in the folder chosen by the user, and none takes the place of another.
    #[test]
    fn names_stay_inside() {
        let bad = [r"..\..\Startup\x.bat", r"C:\Users\Public\x.exe", "C:x", "a:b", "..", ".", "a/../b", "nul.txt", "COM1", "x. . ", "", "a\tb", r"\\srv\x"];
        for n in local_names(&bad) {
            let p = Path::new(r"D:\to").join(&n);
            assert_eq!((p.parent(), p.components().count()), (Some(Path::new(r"D:\to")), 4), "{n}");
            assert!(!n.contains(':') && !n.to_lowercase().starts_with("nul") && !n.starts_with("COM"), "{n}");
        }
        assert_eq!(local_names(&["readme", "README", "a?b", "a_b", "фото (1).jpg"]), ["readme", "README (2)", "a_b (2)", "a_b", "фото (1).jpg"]);
        assert_eq!(local_tops(&["/x/y/", "/x/z.txt"]), ["y", "z.txt"]);
        let far = |s: &str| is_far(&parse(s).unwrap().0);
        assert!(far("ftp://a@ftp.example.com") && far("ftp://a@8.8.8.8") && !far("ftp://a@192.168.1.5") && !far("sftp://a@nas") && !far("ftp://a@127.0.0.1"));
    }

    #[test]
    fn resume_math() {
        let t = Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(5));
        let id = part_id("ftp://a", "/x/a.txt", Some(9), t);
        for other in [part_id("ftp://b", "/x/a.txt", Some(9), t), part_id("ftp://a", "/y/a.txt", Some(9), t), part_id("ftp://a", "/x/a.txt", Some(8), t), part_id("ftp://a", "/x/a.txt", Some(9), Some(SystemTime::UNIX_EPOCH))] {
            assert!(other.is_some() && other != id);
        }
        assert_eq!((part_id("", "", None, t), part_id("", "", Some(1), None)), (None, None));
        assert_eq!(part_name("/x/a.txt", 0xab), "/x/a.txt.000000ab.teka-part");
        assert_eq!(part_of(Path::new(r"C:\t\фото.jpg"), Some(1), None), (PathBuf::from(r"C:\t\фото.jpg.00000001.teka-part"), 0));
        assert!(part_name(&"я".repeat(255), 1).len() <= 255);
        assert_eq!(resume_offset(0, Some(100)), 0);
        assert_eq!(resume_offset(40, Some(100)), 40);
        assert_eq!(resume_offset(100, Some(100)), 0); // already complete — anew (the file could have changed)
        assert_eq!(resume_offset(150, Some(100)), 0);
        assert_eq!(resume_offset(40, None), 40);
    }

    #[test]
    #[ignore]
    fn live() {
        let (site, _, _) = parse("ftp://ftp.gnu.org/").unwrap();
        let v = list(&site, "/gnu").unwrap();
        assert!(v.iter().any(|e| e.name == "emacs" && e.is_dir), "{}", v.len());
        let tmp = std::env::temp_dir().join(format!("teka-ftp-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let got = download(&[(PathBuf::from("ftp://ftp.gnu.org/README"), false)], &tmp).unwrap();
        assert!(std::fs::metadata(&got[0]).unwrap().len() > 100);
        if let Ok(url) = std::env::var("TEKA_FTP_LOCAL") {
            let (site, _, pw) = parse(&url).unwrap();
            remember_password(&site.base, &pw.unwrap(), false);
            let src = tmp.join("up");
            std::fs::create_dir_all(src.join("тека")).unwrap();
            std::fs::write(src.join("тека").join("файл.txt"), "hello").unwrap();
            let root = PathBuf::from(format!("{}/", site.base));
            mkdir(&root, "box").unwrap();
            let boxp = PathBuf::from(format!("{}/box", site.base));
            upload(&[src.clone()], &boxp).unwrap();
            let names: Vec<String> = list(&site, "/box/up/тека").unwrap().into_iter().map(|e| e.name).collect();
            assert_eq!(names, vec!["файл.txt"]);
            rename(&PathBuf::from(format!("{}/box/up/тека/файл.txt", site.base)), "готово.txt").unwrap();
            let back = tmp.join("back");
            std::fs::create_dir_all(&back).unwrap();
            download(&[(PathBuf::from(format!("{}/box/up", site.base)), true)], &back).unwrap();
            assert_eq!(std::fs::read_to_string(back.join("up").join("тека").join("готово.txt")).unwrap(), "hello");
            // resuming: a broken download (the first half is in “.part”) and upload
            let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
            std::fs::write(src.join("big.bin"), &big).unwrap();
            upload(&[src.join("big.bin")], &boxp).unwrap();
            let dl = tmp.join("dl");
            std::fs::create_dir_all(&dl).unwrap();
            let on = list(&site, "/box").unwrap().into_iter().find(|e| e.name == "big.bin").unwrap();
            let (part, _) = part_of(&dl.join("big.bin"), part_id(&site.base, "/box/big.bin", Some(on.size), on.modified), None);
            std::fs::write(&part, &big[..120_000]).unwrap();
            download(&[(PathBuf::from(format!("{}/box/big.bin", site.base)), false)], &dl).unwrap();
            assert_eq!(std::fs::read(dl.join("big.bin")).unwrap(), big);
            assert!(!part.exists());
            // uploading: the server already has the first part
            let half = tmp.join("half");
            std::fs::create_dir_all(&half).unwrap();
            std::fs::write(half.join("big3.bin"), &big).unwrap();
            let there = half.join(part_there(&half.join("big3.bin"), "big3.bin").unwrap().0);
            std::fs::write(&there, &big[..100_000]).unwrap();
            upload(&[there], &boxp).unwrap(); // now the server has the first part (100,000)
            upload(&[half.join("big3.bin")], &boxp).unwrap(); // APPE from 100,000
            download(&[(PathBuf::from(format!("{}/box/big3.bin", site.base)), false)], &dl).unwrap();
            assert_eq!(std::fs::read(dl.join("big3.bin")).unwrap(), big);
            let names: Vec<String> = list(&site, "/box").unwrap().into_iter().map(|e| e.name).collect();
            assert!(!names.iter().any(|n| n.ends_with(PART)), "{names:?}");
            delete(&[(boxp, true)]).unwrap();
            assert!(list(&site, "/").unwrap().is_empty());
            // wrong password
            let (bad, _, _) = parse("ftp://test@127.0.0.1:2121").unwrap();
            remember_password(&bad.base, "wrong", false);
            assert_eq!(list(&bad, "/").err().as_deref(), Some(NEED_PASSWORD.t()));
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
