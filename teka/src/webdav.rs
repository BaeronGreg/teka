//! WebDAV (0.35): addresses “dav://user@server:port/path” (HTTP) and “davs://…” (HTTPS). Through WinINet, like FTP
//! (`ftp.rs` — parsing addresses, passwords, the dispatcher): TLS and the proxy are the system's, no new
//! dependencies. Paths are encoded in UTF-8 with percent signs, so Cyrillic names are not distorted (unlike FTP
//! through WinINet). Signing in (0.36) — WinINet itself answers the server's challenge: Basic, Digest, NTLM or
//! Negotiate (Kerberos); the name and password are passed to `InternetConnectW`. Basic in dav:// mode goes over the
//! network in the clear — use davs:// for servers that are not yours. A download continues from its part (the Range
//! header), an upload is a PUT of the whole file (WebDAV has no appending), the size goes in our own Content-Length
//! header, so files over 4 GB work too (0.36).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use windows_sys::Win32::Networking::WinInet::*;

use crate::ftp::{last_error, password, Handle, Site, NEED_PASSWORD};
use crate::win::wide;

/// A raw item of a listing: (name, is it a folder, size, modification time).
pub type Raw = (String, bool, u64, Option<SystemTime>);

/// Encode the path “/a/б в” → “/a/%D0%B1%20%D0%B2” (slashes stay).
pub fn encode_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

/// Base64 for the Basic header.
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// An open connection to a server (the name and password are in the connection handle, WinINet does the signing in).
pub struct Conn {
    _s: Handle,
    c: Handle,
    tls: bool,
    site: Site,
    /// A Basic header in UTF-8 — only for a name or password that is not Latin: WinINet encodes them in ANSI (1251),
    /// and servers with UTF-8 do not accept such a sign-in.
    utf8_auth: String,
}

/// Request body.
enum Body<'a> {
    None,
    Bytes(&'a [u8]),
    File(&'a Path),
}

/// A response: the request handle (for reading the body) and the status code.
struct Resp {
    h: Handle,
    status: u32,
}

impl Resp {
    fn read_all(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut n = 0u32;
            if unsafe { InternetReadFile(self.h.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) } == 0 {
                return Err(last_error(crate::i18n::t("WebDAV: читання відповіді")));
            }
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
}

pub fn connect(site: &Site) -> Result<Conn, String> {
    let pass = if site.user.is_empty() {
        None
    } else {
        let Some(p) = password(site) else { return Err(NEED_PASSWORD.t().into()) };
        Some(p)
    };
    unsafe {
        let s = Handle(InternetOpenW(wide("Teka").as_ptr(), INTERNET_OPEN_TYPE_PRECONFIG, std::ptr::null(), std::ptr::null(), 0));
        if s.0.is_null() {
            return Err(last_error("WinINet"));
        }
        let t: u32 = 20000;
        for opt in [INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT, INTERNET_OPTION_SEND_TIMEOUT] {
            InternetSetOptionW(s.0, opt, &t as *const u32 as *const c_void, 4);
        }
        let (u, p) = (wide(&site.user), wide(pass.as_deref().unwrap_or("")));
        let (up, pp) = if pass.is_some() { (u.as_ptr(), p.as_ptr()) } else { (std::ptr::null(), std::ptr::null()) };
        let c = Handle(InternetConnectW(s.0, wide(&site.host).as_ptr(), site.port, up, pp, INTERNET_SERVICE_HTTP, 0, 0));
        if c.0.is_null() {
            return Err(last_error(crate::i18n::t("з'єднання")));
        }
        let utf8_auth = match &pass {
            Some(p) if !p.is_ascii() || !site.user.is_ascii() => format!("Authorization: Basic {}\r\n", base64(format!("{}:{p}", site.user).as_bytes())),
            _ => String::new(),
        };
        Ok(Conn { _s: s, c, tls: site.dav == 2, site: site.clone(), utf8_auth })
    }
}

impl Conn {
    /// The full HTTP address of a path (for the Destination header).
    fn http_url(&self, path: &str) -> String {
        let def = if self.tls { 443 } else { 80 };
        let port = if self.site.port == def { String::new() } else { format!(":{}", self.site.port) };
        format!("{}://{}{}{}", if self.tls { "https" } else { "http" }, self.site.host, port, encode_path(path))
    }

    fn request(&self, verb: &str, path: &str, headers: &str, body: Body) -> Result<Resp, String> {
        unsafe {
            // without INTERNET_FLAG_NO_AUTH: on a 401 WinINet itself repeats the request with Basic/Digest/NTLM (it
            // shows no windows — NO_UI)
            let mut flags = INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_KEEP_CONNECTION | INTERNET_FLAG_NO_UI | INTERNET_FLAG_NO_COOKIES;
            if self.tls {
                flags |= INTERNET_FLAG_SECURE;
            }
            let h = Handle(HttpOpenRequestW(self.c.0, wide(verb).as_ptr(), wide(&encode_path(path)).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags, 0));
            if h.0.is_null() {
                return Err(last_error(verb));
            }
            let hw = wide(&format!("{}{headers}", self.utf8_auth));
            let hlen = (hw.len() - 1) as u32;
            let ok = match body {
                Body::None => HttpSendRequestW(h.0, hw.as_ptr(), hlen, std::ptr::null(), 0),
                Body::Bytes(b) => HttpSendRequestW(h.0, hw.as_ptr(), hlen, b.as_ptr() as *const c_void, b.len() as u32),
                Body::File(p) => send_file(&h, &hw, hlen, p)?,
            };
            if ok == 0 {
                return Err(last_error(&format!("{verb} {}", crate::tr!("«{}»", path))).replacen("FTP:", "WebDAV:", 1));
            }
            let mut status = 0u32;
            let mut len = 4u32;
            HttpQueryInfoW(h.0, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, &mut status as *mut u32 as *mut c_void, &mut len, std::ptr::null_mut());
            if status == 401 {
                crate::ftp::forget_password(&self.site.base);
                return Err(NEED_PASSWORD.t().into());
            }
            Ok(Resp { h, status })
        }
    }

    /// A request that has to succeed (2xx); otherwise — an error with the code.
    fn expect(&self, verb: &str, path: &str, headers: &str, body: Body) -> Result<Resp, String> {
        let r = self.request(verb, path, headers, body)?;
        if (200..300).contains(&r.status) {
            Ok(r)
        } else {
            Err(format!("WebDAV: {verb} {}", crate::tr!("«{}»: {}", path, status_text(r.status))))
        }
    }

    /// Listing of a folder (PROPFIND, depth 1).
    pub fn list(&self, dir: &str) -> Result<Vec<Raw>, String> {
        let d = format!("{}/", dir.trim_end_matches('/'));
        let r = self.expect("PROPFIND", &d, "Depth: 1\r\nContent-Type: application/xml; charset=utf-8\r\n", Body::Bytes(PROPFIND_BODY.as_bytes()))?;
        let xml = String::from_utf8_lossy(&r.read_all()?).into_owned();
        Ok(parse_multistatus(&xml, &d))
    }

    /// Properties of one item (PROPFIND, depth 0): None — there is none.
    fn stat(&self, path: &str) -> Result<Option<Raw>, String> {
        let r = self.request("PROPFIND", path, "Depth: 0\r\nContent-Type: application/xml; charset=utf-8\r\n", Body::Bytes(PROPFIND_BODY.as_bytes()))?;
        if r.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&r.status) {
            return Err(format!("WebDAV: {}", crate::tr!("«{}»: {}", path, status_text(r.status))));
        }
        let xml = String::from_utf8_lossy(&r.read_all()?).into_owned();
        Ok(parse_all(&xml).into_iter().next().map(|(_, raw)| raw))
    }

    fn mkcol(&self, path: &str) -> Result<(), String> {
        let r = self.request("MKCOL", &format!("{}/", path.trim_end_matches('/')), "", Body::None)?;
        // 405 — already exists
        if (200..300).contains(&r.status) || r.status == 405 {
            Ok(())
        } else {
            Err(crate::tr!("WebDAV: нова тека «{path}»: {}", path, status_text(r.status)))
        }
    }

    fn get_file(&self, remote: &str, local: &Path, known: Option<(u64, Option<SystemTime>)>) -> Result<(), String> {
        use std::io::Write;
        let known = match known {
            Some(s) => Some(s),
            None => self.stat(remote)?.map(|x| (x.2, x.3)),
        };
        let size = known.map(|k| k.0);
        let (part, off) = crate::ftp::part_of(local, crate::ftp::part_id(&self.site.base, remote, size, known.and_then(|k| k.1)), size);
        let range = if off > 0 { format!("Range: bytes={off}-\r\n") } else { String::new() };
        let r = self.expect("GET", remote, &range, Body::None)?;
        // 206 — the server continues from the place where it broke off; 200 — gives the whole file
        let append = off > 0 && r.status == 206;
        let mut o = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&part)
            .map_err(|e| crate::tr!("«{}»: {}", part.display(), crate::model::io_err(&e)))?;
        let mut got = if append { off } else { 0 };
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut n = 0u32;
            if unsafe { InternetReadFile(r.h.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) } == 0 {
                return Err(crate::tr!("WebDAV: завантаження «{remote}» обірвано на {} — повторіть, продовжиться", remote, crate::model::fmt_size(got)));
            }
            if n == 0 {
                break;
            }
            o.write_all(&buf[..n as usize]).map_err(|e| crate::model::io_err(&e))?;
            got += n as u64;
        }
        drop(o);
        if size.is_some_and(|s| s != got) {
            return Err(crate::tr!("WebDAV: завантаження «{remote}»: отримано {got} з {} байт — повторіть, продовжиться", remote, got, size.unwrap_or(0)));
        }
        crate::ftp::finish_part(&self.site, &part, local)
    }

    fn get_tree(&self, remote: &str, is_dir: bool, local: &Path) -> Result<(), String> {
        if !is_dir {
            return self.get_file(remote, local, None);
        }
        std::fs::create_dir_all(local).map_err(|e| crate::model::io_err(&e))?;
        let v = self.list(remote)?;
        let here = crate::ftp::local_names(&v.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
        for ((name, d, size, time), here) in v.into_iter().zip(here) {
            let r = format!("{}/{}", remote.trim_end_matches('/'), name);
            if d {
                self.get_tree(&r, true, &local.join(here))?;
            } else {
                self.get_file(&r, &local.join(here), Some((size, time)))?;
            }
        }
        Ok(())
    }

    fn put_tree(&self, local: &Path, remote: &str) -> Result<(), String> {
        if local.is_dir() {
            self.mkcol(remote)?;
            for e in crate::model::kids(local)? {
                let name = e.file_name().to_string_lossy().into_owned();
                self.put_tree(&e.path(), &format!("{}/{}", remote.trim_end_matches('/'), name))?;
            }
            return Ok(());
        }
        let total = std::fs::metadata(local).map(|m| m.len()).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))?;
        self.expect("PUT", remote, "Content-Type: application/octet-stream\r\n", Body::File(local))?;
        // checking the size if the server reports it
        if let Some((_, false, size, _)) = self.stat(remote)? {
            if size != total {
                return Err(crate::tr!("WebDAV: вивантаження «{}»: на сервері {size} з {total} байт — повторіть", local.display(), size, total));
            }
        }
        Ok(())
    }
}

/// Send a file as the request body (as a stream, without reading it whole into memory). The size goes in our own
/// Content-Length header (`dwBufferTotal` in WinINet is only 32-bit). If the server asked for a sign-in
/// (Digest/NTLM),
/// `HttpEndRequestW` returns ERROR_INTERNET_FORCE_RETRY — then the body is sent once more.
unsafe fn send_file(h: &Handle, _hw: &[u16], hlen: u32, p: &Path) -> Result<i32, String> {
    use std::io::{Read, Seek};
    let mut f = std::fs::File::open(p).map_err(|e| crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)))?;
    let total = f.metadata().map(|m| m.len()).unwrap_or(0);
    let hdr = format!("{}Content-Length: {total}\r\n", String::from_utf16_lossy(&_hw[..hlen as usize]));
    let hw = wide(&hdr);
    let mut buf = vec![0u8; 1 << 16];
    for _ in 0..3 {
        let mut ib: INTERNET_BUFFERSW = std::mem::zeroed();
        ib.dwStructSize = std::mem::size_of::<INTERNET_BUFFERSW>() as u32;
        ib.lpcszHeader = hw.as_ptr();
        ib.dwHeadersLength = (hw.len() - 1) as u32;
        ib.dwHeadersTotal = ib.dwHeadersLength;
        if HttpSendRequestExW(h.0, &ib, std::ptr::null_mut(), 0, 0) == 0 {
            return Ok(0);
        }
        f.seek(std::io::SeekFrom::Start(0)).map_err(|e| crate::model::io_err(&e))?;
        loop {
            let n = f.read(&mut buf).map_err(|e| crate::model::io_err(&e))?;
            if n == 0 {
                break;
            }
            let mut w = 0u32;
            if InternetWriteFile(h.0, buf.as_ptr() as _, n as u32, &mut w) == 0 || w as usize != n {
                return Ok(0);
            }
        }
        if HttpEndRequestW(h.0, std::ptr::null_mut(), 0, 0) != 0 {
            return Ok(1);
        }
        if windows_sys::Win32::Foundation::GetLastError() != ERROR_INTERNET_FORCE_RETRY {
            return Ok(0);
        }
    }
    Ok(0)
}

fn status_text(s: u32) -> String {
    let t = match s {
        400 => crate::i18n::t("невірний запит"),
        401 | 403 => crate::i18n::t("доступ заборонено"),
        404 => crate::i18n::t("не знайдено"),
        405 => crate::i18n::t("дію не дозволено"),
        409 => crate::i18n::t("немає батьківської теки"),
        412 => crate::i18n::t("елемент з такою назвою вже є"),
        423 => crate::i18n::t("заблоковано"),
        507 => crate::i18n::t("на сервері немає місця"),
        500..=599 => crate::i18n::t("помилка сервера"),
        _ => "",
    };
    if t.is_empty() {
        crate::tr!("код {s}", s)
    } else {
        crate::tr!("{t} (код {s})", t, s)
    }
}

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;

/// Take the path out of an href (an absolute address or a path), decode the percent signs.
fn href_path(href: &str) -> String {
    let h = href.trim();
    let h = match h.find("://") {
        Some(i) => h[i + 3..].find('/').map(|j| &h[i + 3 + j..]).unwrap_or("/"),
        None => h,
    };
    crate::ftp::pct_decode(h)
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// All items of a multistatus response: (the path from href, a raw item).
fn parse_all(xml: &str) -> Vec<(String, Raw)> {
    // tags with any namespace prefixes: <D:response>, <d:href>, <lp1:getlastmodified>…
    let re = regex::Regex::new(r"<(/?)(?:[A-Za-z0-9_.-]+:)?([A-Za-z0-9_.-]+)[^>]*?(/?)>").unwrap();
    let mut out = Vec::new();
    // href, folder, size, time; properties from a “404” propstat are empty — skip them by the empty text
    let mut cur: Option<(String, bool, u64, Option<SystemTime>)> = None;
    let mut field = String::new();
    let mut last = 0;
    for c in re.captures_iter(xml) {
        let m = c.get(0).unwrap();
        let text = unescape(xml[last..m.start()].trim());
        last = m.end();
        let close = &c[1] == "/";
        let selfclose = &c[3] == "/";
        let name = c[2].to_ascii_lowercase();
        if close {
            if let Some(x) = cur.as_mut() {
                match name.as_str() {
                    "href" if field == "href" && x.0.is_empty() => x.0 = text,
                    "getcontentlength" if !text.is_empty() => x.2 = text.parse().unwrap_or(0),
                    "getlastmodified" if !text.is_empty() => x.3 = parse_http_date(&text),
                    _ => {}
                }
            }
            if name == "response" {
                if let Some((href, d, size, t)) = cur.take() {
                    let path = href_path(&href);
                    let is_dir = d || path.ends_with('/');
                    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
                    out.push((path, (name, is_dir, if is_dir { 0 } else { size }, t)));
                }
            }
            field.clear();
            continue;
        }
        match name.as_str() {
            "response" => cur = Some((String::new(), false, 0, None)),
            "collection" => {
                if let Some(x) = cur.as_mut() {
                    x.1 = true;
                }
            }
            _ => {}
        }
        if !selfclose {
            field = name;
        }
    }
    out
}

/// The listing from the response to a PROPFIND of the folder `dir` (the folder itself is skipped).
pub fn parse_multistatus(xml: &str, dir: &str) -> Vec<Raw> {
    let me = dir.trim_end_matches('/');
    parse_all(xml)
        .into_iter()
        .filter(|(p, (n, ..))| !n.is_empty() && p.trim_end_matches('/') != me)
        .map(|(_, r)| r)
        .collect()
}

/// An HTTP date (RFC 1123): “Wed, 02 Dec 2026 10:20:30 GMT”.
pub fn parse_http_date(s: &str) -> Option<SystemTime> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 5 {
        return None;
    }
    let day: i64 = p[1].parse().ok()?;
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| m.eq_ignore_ascii_case(p[2]))? as i64 + 1;
    let year: i64 = p[3].parse().ok()?;
    let hms: Vec<i64> = p[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if hms.len() != 3 {
        return None;
    }
    // days since 1970-01-01 (H. Hinnant's algorithm)
    let y = if mon <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mon + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + hms[0] * 3600 + hms[1] * 60 + hms[2];
    (secs >= 0).then(|| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64))
}

// ---------------------------------------------------------------- operations (called from ftp.rs)

pub fn list(site: &Site, dir: &str) -> Result<Vec<Raw>, String> {
    connect(site)?.list(dir)
}

pub fn download(site: &Site, items: &[(String, bool)], dest: &Path) -> Result<Vec<PathBuf>, String> {
    let c = connect(site)?;
    let mut created = Vec::new();
    let names = crate::ftp::local_tops(&items.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((remote, is_dir), name) in items.iter().zip(names) {
        let local = dest.join(name);
        if !local.exists() {
            created.push(local.clone());
        }
        c.get_tree(remote, *is_dir, &local)?;
    }
    Ok(created)
}

pub fn upload(site: &Site, files: &[PathBuf], dir: &str) -> Result<(), String> {
    let c = connect(site)?;
    // first a light request: the sign-in (Digest/NTLM) happens on it, not on the transfer of a big file
    if c.stat(dir)?.is_none() {
        return Err(crate::tr!("WebDAV: теки «{dir}» немає на сервері", dir));
    }
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        c.put_tree(f, &format!("{}/{}", dir.trim_end_matches('/'), name))?;
    }
    Ok(())
}

pub fn delete(site: &Site, items: &[(String, bool)]) -> Result<(), String> {
    let c = connect(site)?;
    for (remote, is_dir) in items {
        // the server deletes a folder together with its content
        let p = if *is_dir { format!("{}/", remote.trim_end_matches('/')) } else { remote.clone() };
        c.expect("DELETE", &p, "", Body::None)?;
    }
    Ok(())
}

pub fn mkdir(site: &Site, path: &str) -> Result<(), String> {
    connect(site)?.mkcol(path)
}

pub fn rename(site: &Site, from: &str, to: &str) -> Result<(), String> {
    let c = connect(site)?;
    let is_dir = c.stat(from)?.is_some_and(|x| x.1);
    let (from, to) = if is_dir { (format!("{}/", from.trim_end_matches('/')), format!("{}/", to.trim_end_matches('/'))) } else { (from.to_string(), to.to_string()) };
    let dest = c.http_url(&to);
    c.expect("MOVE", &from, &format!("Destination: {dest}\r\nOverwrite: F\r\n"), Body::None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_dates_and_xml() {
        assert_eq!(encode_path("/Тека/a b.txt"), "/%D0%A2%D0%B5%D0%BA%D0%B0/a%20b.txt");
        assert_eq!(base64("user:пароль".as_bytes()), "dXNlcjrQv9Cw0YDQvtC70Yw=");
        assert_eq!(base64(b"ab"), "YWI=");
        let t = parse_http_date("Wed, 02 Dec 2026 10:20:30 GMT").unwrap();
        assert_eq!(t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(), 1_796_206_830);
        assert!(parse_http_date("щось").is_none());
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
 <d:response><d:href>/dav/%D0%A4%D0%BE%D1%82%D0%BE/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getlastmodified>Wed, 02 Dec 2026 10:20:30 GMT</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response><d:href>http://srv:8080/dav/%D0%A4%D0%BE%D1%82%D0%BE/a%20%26%20b.jpg</d:href>
  <d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1234</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:getlastmodified/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <D:response xmlns:D="DAV:"><D:href>/dav/Фото/Нове</D:href>
  <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
 </D:response>
</d:multistatus>"#;
        let v = parse_multistatus(xml, "/dav/Фото/");
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!((v[0].0.as_str(), v[0].1, v[0].2), ("a & b.jpg", false, 1234));
        assert_eq!((v[1].0.as_str(), v[1].1), ("Нове", true));
    }

    /// A live test: `TEKA_DAV_LOCAL=dav://test:pw@127.0.0.1:8090 cargo test webdav -- --include-ignored` (any WebDAV
    /// server with write permission, e.g. wsgidav).
    #[test]
    #[ignore]
    fn live() {
        let Ok(url) = std::env::var("TEKA_DAV_LOCAL") else { return };
        let (site, _, pass) = crate::ftp::parse(&url).unwrap();
        if let Some(p) = pass {
            crate::ftp::remember_password(&site.base, &p, false);
        }
        let base = std::env::temp_dir().join(format!("teka-dav-{}", std::process::id()));
        let src = base.join("src").join("Тека з файлами");
        std::fs::create_dir_all(src.join("глибше")).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(src.join("дані.bin"), &data).unwrap();
        std::fs::write(src.join("глибше").join("в.txt"), "третій").unwrap();
        let _ = delete(&site, &[("/box".into(), true)]);
        mkdir(&site, "/box").unwrap();
        upload(&site, &[src.clone()], "/box").unwrap();
        let l = list(&site, "/box/Тека з файлами").unwrap();
        assert!(l.iter().any(|x| x.0 == "дані.bin" && !x.1 && x.2 == 300_000), "{l:?}");
        assert!(l.iter().any(|x| x.0 == "глибше" && x.1), "{l:?}");
        rename(&site, "/box/Тека з файлами", "/box/Перейменована").unwrap();
        // resuming: half of the file is there already
        let out = base.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let on = list(&site, "/box/Перейменована").unwrap().into_iter().find(|x| x.0 == "дані.bin").unwrap();
        let id = crate::ftp::part_id(&site.base, "/box/Перейменована/дані.bin", Some(on.2), on.3);
        std::fs::write(crate::ftp::part_of(&out.join("дані.bin"), id, None).0, &data[..100_000]).unwrap();
        download(&site, &[("/box/Перейменована/дані.bin".into(), false)], &out).unwrap();
        assert_eq!(std::fs::read(out.join("дані.bin")).unwrap(), data);
        download(&site, &[("/box/Перейменована".into(), true)], &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("Перейменована").join("глибше").join("в.txt")).unwrap(), "третій");
        delete(&site, &[("/box".into(), true)]).unwrap();
        assert!(list(&site, "/box").is_err());
        // a file over 4 GB (only with TEKA_DAV_BIG=1 — takes long and needs ~9 GB on disk)
        if std::env::var("TEKA_DAV_BIG").is_ok() {
            let big = base.join("великий.bin");
            let f = std::fs::File::create(&big).unwrap();
            let len = (4u64 << 30) + 12345;
            f.set_len(len).unwrap();
            drop(f);
            upload(&site, std::slice::from_ref(&big), "/").unwrap();
            assert_eq!(connect(&site).unwrap().stat("/великий.bin").unwrap().map(|x| x.2), Some(len));
            delete(&site, &[("/великий.bin".into(), false)]).unwrap();
            std::fs::remove_file(&big).unwrap();
        }
        // wrong password → a password is needed (for a name that is not Latin the test wsgidav gives a 500 on
        // WinINet's repeat in 1251)
        if site.user.is_ascii() {
            crate::ftp::remember_password(&site.base, "wrong", false);
            assert_eq!(list(&site, "/").err().as_deref(), Some(NEED_PASSWORD.t()));
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
