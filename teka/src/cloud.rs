//! Cloud storage (0.37): Google Drive (`gdrive://account/path`), OneDrive (`onedrive://…`) and Dropbox
//! (`dropbox://…`). “account” is any name of the account (there can be several). The addresses are parsed by
//! `ftp.rs` (`Site.cloud`), the dispatcher of operations is there too; here are signing in and the API requests.
//!
//! Signing in is OAuth 2.0 with PKCE in the user's browser: Teka opens the service's sign-in page and waits for the
//! redirect to `http://localhost:53682/` (our own small receiver). The user sets the client IDs in the settings
//! (“Settings → Advanced → Cloud storage”): for that an application is registered in Google Cloud,
//! Microsoft Entra and Dropbox. Only Google needs a client secret (for “desktop” applications it is not secret). The
//! refresh token is stored encrypted with DPAPI in `teka-cloud.dat` next to the exe (only for this Windows user);
//! the access token — only in memory.
//!
//! HTTP goes through WinINet (like WebDAV): TLS and the proxy are the system's, no new dependencies. Big files are
//! uploaded in parts of 10 MB (upload sessions of all three services), a download continues from its part (Range).
//! Deleting moves to the service's trash. Google documents are shown as .docx, .xlsx, .pptx and .pdf: there is no
//! file of this type on the server, Google makes it during the download (`G_DOCS`, 0.44.19; up to 10 MB).
//!
//! Checking without the real services: `TEKA_CLOUD_MOCK=http://127.0.0.1:8095` — all addresses `https://host/…` turn
//! into `http://127.0.0.1:8095/host/…` (the mock server `minicloud.py`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use windows_sys::Win32::Networking::WinInet::*;

use crate::ftp::{Handle, Site, NEED_PASSWORD};
use crate::webdav::{encode_path, Raw};
use crate::win::wide;

/// Port of the receiver of the redirect after signing in (the address `http://localhost:53682/` has to be given when
/// registering).
pub const PORT: u16 = 53682;
/// Size of an upload part: a multiple of 320 KB (OneDrive) and 256 KB (Google).
const CHUNK: usize = 10 * 1024 * 1024;
/// OneDrive accepts files up to this size in one request.
const OD_SIMPLE: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    GDrive,
    OneDrive,
    Dropbox,
}

impl Kind {
    pub fn of(cloud: u8) -> Option<Kind> {
        match cloud {
            1 => Some(Kind::GDrive),
            2 => Some(Kind::OneDrive),
            3 => Some(Kind::Dropbox),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::GDrive => "Google Drive",
            Kind::OneDrive => "OneDrive",
            Kind::Dropbox => "Dropbox",
        }
    }
}

fn kind(site: &Site) -> Result<Kind, String> {
    Kind::of(site.cloud).ok_or_else(|| crate::i18n::t("Невідоме хмарне сховище").to_string())
}

// ---------------------------------------------------------------- settings

/// OAuth client IDs (from the settings).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Ids {
    pub gdrive: String,
    pub gdrive_secret: String,
    pub onedrive: String,
    pub dropbox: String,
}

static IDS: Mutex<Option<Ids>> = Mutex::new(None);
static STORE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_ids(ids: Ids) {
    *IDS.lock().unwrap_or_else(|e| e.into_inner()) = Some(ids);
}

/// The IDs from the settings.
pub fn ids_of(n: &crate::config::NavPrefs) -> Ids {
    Ids { gdrive: n.cloud_gdrive.clone(), gdrive_secret: n.cloud_gdrive_secret.clone(), onedrive: n.cloud_onedrive.clone(), dropbox: n.cloud_dropbox.clone() }
}

static WAKE: OnceLock<egui::Context> = OnceLock::new();

/// The window's context: after signing in (in a background thread) it has to be redrawn so that the tab is read
/// again.
pub fn set_waker(ctx: egui::Context) {
    let _ = WAKE.set(ctx);
}

/// The file with the refresh tokens (None — memory only, as in tests).
pub fn set_store(p: Option<PathBuf>) {
    *STORE.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

fn mock() -> Option<String> {
    std::env::var("TEKA_CLOUD_MOCK").ok().filter(|s| !s.trim().is_empty()).map(|s| s.trim().trim_end_matches('/').to_string())
}

/// `https://host/path` → the mock's address (only with TEKA_CLOUD_MOCK).
fn rewrite(u: &str) -> String {
    match (mock(), u.strip_prefix("https://")) {
        (Some(m), Some(rest)) => format!("{m}/{rest}"),
        _ => u.to_string(),
    }
}

/// (ID, secret) of the client.
fn client(k: Kind) -> Result<(String, String), String> {
    let ids = IDS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let (id, secret) = match k {
        Kind::GDrive => (ids.gdrive, ids.gdrive_secret),
        Kind::OneDrive => (ids.onedrive, String::new()),
        Kind::Dropbox => (ids.dropbox, String::new()),
    };
    if id.trim().is_empty() {
        if mock().is_some() {
            return Ok(("teka-test".into(), String::new()));
        }
        return Err(crate::tr!("{}: не задано ідентифікатор клієнта — «Налаштування → Додатково → Хмарні сховища»", k.name()));
    }
    Ok((id.trim().to_string(), secret.trim().to_string()))
}

/// Whether a client ID is set for the storage (`Site.cloud`).
pub fn has_client(cloud: u8) -> bool {
    Kind::of(cloud).is_some_and(|k| client(k).is_ok())
}

// ---------------------------------------------------------------- small things

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Encode a value for a query string or a form.
pub fn enc_q(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", enc_q(v))).collect::<Vec<_>>().join("&")
}

fn query_params(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (crate::ftp::pct_decode(&k.replace('+', " ")), crate::ftp::pct_decode(&v.replace('+', " ")))
        })
        .collect()
}

/// Base64 without padding for URLs (RFC 4648 §5).
pub fn b64url(data: &[u8]) -> String {
    crate::webdav::base64(data).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// The PKCE challenge (S256) for the key `verifier`.
pub fn pkce_challenge(verifier: &str) -> String {
    let mut h = crate::win::Hasher::new(3).expect("SHA-256");
    h.update(verifier.as_bytes());
    b64url(&h.finish().unwrap_or_default())
}

fn random(n: usize) -> Vec<u8> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut b = vec![0u8; n];
    unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), n as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    b
}

/// JSON of ASCII only (Dropbox requires the Dropbox-API-Arg header to be encoded like this).
pub fn ascii_json(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut b = [0u16; 2];
            for u in c.encode_utf16(&mut b) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// ISO 8601 time (“2024-05-01T12:34:56.123Z”, “…+02:00”).
pub fn parse_iso(s: &str) -> Option<SystemTime> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut rest = s.get(19..).unwrap_or("");
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let off = match rest.as_bytes().first() {
        Some(b'+') | Some(b'-') => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let hh: i64 = rest.get(1..3)?.parse().ok()?;
            let mm: i64 = rest.get(4..6).and_then(|x| x.parse().ok()).unwrap_or(0);
            sign * (hh * 3600 + mm * 60)
        }
        _ => 0,
    };
    let t = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - off;
    (t >= 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(t as u64))
}

fn split_last(path: &str) -> (String, String) {
    let p = path.trim_end_matches('/');
    match p.rsplit_once('/') {
        Some((a, b)) => (if a.is_empty() { "/".into() } else { a.to_string() }, b.to_string()),
        None => ("/".into(), p.to_string()),
    }
}

fn join_path(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

// ---------------------------------------------------------------- HTTP (WinINet)

#[derive(Clone, Copy)]
enum Body<'a> {
    None,
    Bytes(&'a [u8]),
}

/// A response (the request handle is closed before the connection — by the order of the fields).
struct Resp {
    h: Handle,
    _c: Handle,
    status: u32,
}

impl Resp {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut n = 0u32;
            if unsafe { InternetReadFile(self.h.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) } == 0 {
                return Err(net_error(crate::i18n::t("читання відповіді")));
            }
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }

    fn json(&self) -> Result<Value, String> {
        let b = self.bytes()?;
        if b.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&b).map_err(|e| crate::tr!("невірна відповідь сервера: {e}", crate::model::any_err(&e)))
    }

    fn header(&self, name: &str) -> Option<String> {
        let mut buf = vec![0u16; 8192];
        let n: Vec<u16> = name.encode_utf16().collect();
        buf[..n.len()].copy_from_slice(&n);
        let mut len = (buf.len() * 2) as u32;
        unsafe {
            if HttpQueryInfoW(self.h.0, HTTP_QUERY_CUSTOM, buf.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut()) == 0 {
                return None;
            }
        }
        Some(String::from_utf16_lossy(&buf[..len as usize / 2]))
    }
}

fn net_error(what: &str) -> String {
    crate::ftp::last_error(what).replacen("FTP:", crate::i18n::t("Мережа:"), 1)
}

fn session() -> Result<*mut c_void, String> {
    static S: OnceLock<usize> = OnceLock::new();
    let h = *S.get_or_init(|| unsafe {
        let s = InternetOpenW(wide("Teka").as_ptr(), INTERNET_OPEN_TYPE_PRECONFIG, std::ptr::null(), std::ptr::null(), 0);
        if !s.is_null() {
            let t: u32 = 60000;
            for opt in [INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT, INTERNET_OPTION_SEND_TIMEOUT] {
                InternetSetOptionW(s, opt, &t as *const u32 as *const c_void, 4);
            }
        }
        s as usize
    });
    if h == 0 {
        Err(net_error("WinINet"))
    } else {
        Ok(h as *mut c_void)
    }
}

/// (TLS, host, port, path with the query).
pub fn split_url(u: &str) -> Result<(bool, String, u16, String), String> {
    let (tls, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(crate::tr!("невірна адреса «{u}»", u));
    };
    let (hp, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hp.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p.parse().map_err(|_| crate::tr!("невірний порт у «{u}»", u))?),
        _ => (hp, if tls { 443 } else { 80 }),
    };
    Ok((tls, host.to_string(), port, path.to_string()))
}

/// One HTTP request without signing in.
fn send(method: &str, url: &str, headers: &str, body: Body) -> Result<Resp, String> {
    let url = rewrite(url);
    let (tls, host, port, path) = split_url(&url)?;
    unsafe {
        let c = Handle(InternetConnectW(session()?, wide(&host).as_ptr(), port, std::ptr::null(), std::ptr::null(), INTERNET_SERVICE_HTTP, 0, 0));
        if c.0.is_null() {
            return Err(net_error(&crate::tr!("з'єднання з {host}", host)));
        }
        let mut flags = INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_KEEP_CONNECTION | INTERNET_FLAG_NO_UI | INTERNET_FLAG_NO_COOKIES | INTERNET_FLAG_NO_AUTH;
        if tls {
            flags |= INTERNET_FLAG_SECURE;
        }
        let h = Handle(HttpOpenRequestW(c.0, wide(method).as_ptr(), wide(&path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags, 0));
        if h.0.is_null() {
            return Err(net_error(method));
        }
        let hw = wide(headers);
        let hlen = (hw.len() - 1) as u32;
        let ok = match body {
            Body::None => HttpSendRequestW(h.0, hw.as_ptr(), hlen, std::ptr::null(), 0),
            Body::Bytes(b) => HttpSendRequestW(h.0, hw.as_ptr(), hlen, b.as_ptr() as *const c_void, b.len() as u32),
        };
        if ok == 0 {
            return Err(net_error(&crate::tr!("запит до {host}", host)));
        }
        let mut status = 0u32;
        let mut len = 4u32;
        HttpQueryInfoW(h.0, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, &mut status as *mut u32 as *mut c_void, &mut len, std::ptr::null_mut());
        Ok(Resp { h, _c: c, status })
    }
}

/// A plain GET without signing in (checking for updates): the response code and body.
pub fn http_get(url: &str, headers: &str) -> Result<(u32, Vec<u8>), String> {
    let r = send("GET", url, headers, Body::None)?;
    Ok((r.status, r.bytes()?))
}

/// GET into a file (WinINet follows redirects itself). Returns the response code; the file is written only for 200.
/// `progress` receives the number of bytes written.
pub fn http_download(url: &str, headers: &str, to: &Path, cancel: &std::sync::atomic::AtomicBool, progress: &dyn Fn(u64)) -> Result<u32, String> {
    let r = send("GET", url, headers, Body::None)?;
    if r.status != 200 {
        return Ok(r.status);
    }
    let mut f = std::fs::File::create(to).map_err(|e| crate::tr!("не вдалося створити «{}»: {e}", to.display(), crate::model::any_err(&e)))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(r.status);
        }
        let mut n = 0u32;
        if unsafe { InternetReadFile(r.h.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) } == 0 {
            return Err(net_error(crate::i18n::t("завантаження")));
        }
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n as usize]).map_err(|e| crate::tr!("запис «{}»: {e}", to.display(), crate::model::any_err(&e)))?;
        total += n as u64;
        progress(total);
    }
    f.flush().map_err(|e| crate::model::io_err(&e))?;
    Ok(r.status)
}

fn status_text(s: u32) -> String {
    match s {
        400 => crate::i18n::t("невірний запит").into(),
        401 => crate::i18n::t("потрібен вхід").into(),
        403 => crate::i18n::t("доступ заборонено").into(),
        404 => crate::i18n::t("не знайдено").into(),
        409 => crate::i18n::t("конфлікт (такий елемент уже є або його немає)").into(),
        413 => crate::i18n::t("файл завеликий").into(),
        429 => crate::i18n::t("забагато запитів, спробуйте пізніше").into(),
        507 => crate::i18n::t("немає місця в сховищі").into(),
        s => crate::tr!("помилка HTTP {s}", s),
    }
}

/// The error text from a service's response.
fn fail(k: Kind, what: &str, r: &Resp) -> String {
    let body = r.bytes().unwrap_or_default();
    let msg = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|j| {
            j["error"]["message"]
                .as_str()
                .or_else(|| j["error_summary"].as_str())
                .or_else(|| j["error_description"].as_str())
                .or_else(|| j["error"].as_str())
                .map(String::from)
        })
        .unwrap_or_default();
    format!("{}: {what}: {}{}", k.name(), status_text(r.status), if msg.is_empty() { String::new() } else { format!(" ({})", crate::tr!("сервер відповів: «{}»", msg)) })
}

// ---------------------------------------------------------------- access tokens

#[derive(Clone)]
struct Tok {
    access: String,
    refresh: String,
    expires: u64,
}

static TOKENS: Mutex<Option<HashMap<String, Tok>>> = Mutex::new(None);
static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Encrypt/decrypt with DPAPI (for the current Windows user).
pub fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    unsafe {
        let inp = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = if protect {
            CryptProtectData(&inp, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&inp, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
        Some(v)
    }
}

fn store_read() -> HashMap<String, String> {
    let Some(p) = STORE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return HashMap::new() };
    let Ok(b) = std::fs::read(&p) else { return HashMap::new() };
    dpapi(&b, false).and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn store_write(base: &str, refresh: Option<&str>) {
    let Some(p) = STORE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    let mut m = store_read();
    match refresh {
        Some(r) => m.insert(base.to_string(), r.to_string()),
        None => m.remove(base),
    };
    if m.is_empty() {
        let _ = std::fs::remove_file(&p);
    } else if let Some(enc) = serde_json::to_vec(&m).ok().and_then(|j| dpapi(&j, true)) {
        let _ = std::fs::write(&p, enc);
    }
}

/// Sign out: forget the tokens of an account (both in memory and in the file).
pub fn logout(base: &str) {
    if let Some(m) = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.remove(base);
    }
    store_write(base, None);
}

/// Whether a sign-in is saved for an account.
#[cfg(test)]
fn logged_in(base: &str) -> bool {
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|m| m.contains_key(base)) || store_read().contains_key(base)
}

/// Accounts that have just been signed in to (tabs with them have to be read again).
pub fn take_logged_in() -> Vec<String> {
    std::mem::take(&mut *LOGGED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Make the access token stale (the next request renews it) — for tests and for repeating after a 401.
fn expire(base: &str) {
    if let Some(t) = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.get_mut(base)) {
        t.expires = 0;
    }
}

/// Addresses for signing in and tokens.
struct Ep {
    auth: &'static str,
    token: &'static str,
    scope: &'static str,
    extra: &'static str,
}

fn ep(k: Kind) -> Ep {
    match k {
        Kind::GDrive => Ep {
            auth: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            scope: "https://www.googleapis.com/auth/drive",
            extra: "&access_type=offline&prompt=consent",
        },
        Kind::OneDrive => Ep {
            auth: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "Files.ReadWrite offline_access",
            extra: "&prompt=select_account",
        },
        Kind::Dropbox => Ep { auth: "https://www.dropbox.com/oauth2/authorize", token: "https://api.dropboxapi.com/oauth2/token", scope: "", extra: "&token_access_type=offline" },
    }
}

/// A token request (exchanging the code or renewing); saves the result.
fn token_request(k: Kind, base: &str, body: &str, old_refresh: Option<&str>) -> Result<String, String> {
    let r = send("POST", ep(k).token, "Content-Type: application/x-www-form-urlencoded\r\nAccept: application/json\r\n", Body::Bytes(body.as_bytes()))?;
    if !r.ok() {
        if old_refresh.is_some() && matches!(r.status, 400 | 401) {
            // the refresh token was revoked or has expired — a new sign-in is needed
            logout(base);
            return Err(NEED_PASSWORD.t().into());
        }
        return Err(fail(k, crate::i18n::t("вхід"), &r));
    }
    let j = r.json()?;
    let access = j["access_token"].as_str().ok_or_else(|| crate::tr!("{}: сервер не видав ключ доступу", k.name()))?.to_string();
    let refresh = j["refresh_token"].as_str().map(String::from).or_else(|| old_refresh.map(String::from)).unwrap_or_default();
    let expires = unix_now() + j["expires_in"].as_u64().unwrap_or(3600);
    if old_refresh != Some(refresh.as_str()) && !refresh.is_empty() {
        store_write(base, Some(&refresh));
    }
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(base.to_string(), Tok { access: access.clone(), refresh, expires });
    Ok(access)
}

/// A valid access token (renewed if needed).
fn access(site: &Site) -> Result<String, String> {
    let k = kind(site)?;
    let cur = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&site.base).cloned());
    if let Some(t) = &cur {
        if t.expires > unix_now() + 60 && !t.access.is_empty() {
            return Ok(t.access.clone());
        }
    }
    let refresh = cur.map(|t| t.refresh).filter(|r| !r.is_empty()).or_else(|| store_read().remove(&site.base)).ok_or_else(|| NEED_PASSWORD.t().to_string())?;
    let (id, secret) = client(k)?;
    let mut pairs = vec![("grant_type", "refresh_token"), ("refresh_token", refresh.as_str()), ("client_id", id.as_str())];
    if !secret.is_empty() {
        pairs.push(("client_secret", secret.as_str()));
    }
    token_request(k, &site.base, &form(&pairs), Some(&refresh))
}

/// An API request with the access token: renewing the token on a 401, repeating on 429/5xx.
fn api(site: &Site, method: &str, url: &str, headers: &str, body: Body) -> Result<Resp, String> {
    let k = kind(site)?;
    let mut renewed = false;
    for attempt in 0..5u32 {
        let tok = access(site)?;
        let r = send(method, url, &format!("Authorization: Bearer {tok}\r\n{headers}"), body)?;
        match r.status {
            401 if !renewed => {
                expire(&site.base);
                renewed = true;
            }
            401 => {
                if let Some(m) = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    m.remove(&site.base);
                }
                return Err(NEED_PASSWORD.t().into());
            }
            429 | 500 | 502 | 503 | 504 if attempt < 4 => {
                let wait = r.header("Retry-After").and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(1 << attempt).min(20);
                std::thread::sleep(Duration::from_secs(wait));
            }
            _ => return Ok(r),
        }
    }
    Err(crate::tr!("{}: сервер не відповідає", k.name()))
}

// ---------------------------------------------------------------- signing in through the browser

/// Sign in to an account (`base` — “onedrive://name”): open the sign-in page in the browser and wait for the answer.
pub fn login(base: &str) -> Result<(), String> {
    login_with(base, |u| {
        crate::win::run_verb("open", &u, "", None);
    })
}

/// Signing in with our own “browser” (tests open the address with a WinINet request).
pub fn login_with(base: &str, open: impl FnOnce(String) + Send + 'static) -> Result<(), String> {
    use std::net::TcpListener;
    let (site, _, _) = crate::ftp::parse(base).ok_or(crate::i18n::t("Невірна адреса сховища"))?;
    let k = kind(&site)?;
    let (id, secret) = client(k)?;
    let verifier = b64url(&random(48));
    let state = b64url(&random(16));
    let l4 = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| crate::tr!("Вхід: порт {PORT} зайнятий іншою програмою ({e})", PORT, crate::model::any_err(&e)))?;
    let l6 = TcpListener::bind(("::1", PORT)).ok();
    for l in std::iter::once(&l4).chain(l6.as_ref()) {
        l.set_nonblocking(true).map_err(|e| crate::model::any_err(&e))?;
    }
    let redirect = format!("http://localhost:{PORT}/");
    let e = ep(k);
    let mut url = format!(
        "{}?client_id={}&response_type=code&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state={}{}",
        rewrite(e.auth),
        enc_q(&id),
        enc_q(&redirect),
        pkce_challenge(&verifier),
        state,
        e.extra
    );
    if !e.scope.is_empty() {
        url.push_str(&format!("&scope={}", enc_q(e.scope)));
    }
    std::thread::spawn(move || open(url));
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let code = 'wait: loop {
        for l in std::iter::once(&l4).chain(l6.as_ref()) {
            if let Ok((s, _)) = l.accept() {
                if let Some(c) = answer(s, &state, k)? {
                    break 'wait c;
                }
            }
        }
        if std::time::Instant::now() > deadline {
            return Err(crate::tr!("{}: вхід не завершено за 5 хвилин", k.name()));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut pairs = vec![("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", redirect.as_str()), ("client_id", id.as_str()), ("code_verifier", verifier.as_str())];
    if !secret.is_empty() {
        pairs.push(("client_secret", secret.as_str()));
    }
    token_request(k, &site.base, &form(&pairs), None)?;
    LOGGED.lock().unwrap_or_else(|e| e.into_inner()).push(site.base.clone());
    if let Some(c) = WAKE.get() {
        c.request_repaint();
    }
    Ok(())
}

/// Handle a browser's request to the receiver: Some(code) — signed in, None — another request (the page icon and so
/// on).
fn answer(mut s: std::net::TcpStream, state: &str, k: Kind) -> Result<Option<String>, String> {
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut req = Vec::new();
    let mut buf = [0u8; 2048];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") && req.len() < 16384 {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
    let target = line.split(' ').nth(1).unwrap_or("");
    let reply = |s: &mut std::net::TcpStream, code: &str, text: &str| {
        let html = crate::tr!("<!doctype html><meta charset=utf-8><title>Тека</title><body style=\"font-family:Segoe UI,sans-serif;margin:3em;background:#1e1f22;color:#ddd\"><h2>{text}</h2><p>Цю вкладку можна закрити й повернутися до «Теки».</p>", text);
        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
    };
    let Some(q) = target.strip_prefix("/?") else {
        let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return Ok(None);
    };
    let p = query_params(q);
    // any page in the browser can call this address: what does not know our number is not the answer we wait for
    if p.get("state").map(String::as_str) != Some(state) {
        reply(&mut s, "400 Bad Request", crate::i18n::t("Невірна відповідь сервісу"));
        return Ok(None);
    }
    if let Some(err) = p.get("error") {
        reply(&mut s, "200 OK", &crate::tr!("Вхід у {} скасовано", k.name()));
        // the words of the service, as a quotation
        let d = crate::tr!("сервер відповів: «{}»", p.get("error_description").unwrap_or(err));
        return Err(crate::tr!("{}: вхід скасовано ({})", k.name(), d));
    }
    let Some(code) = p.get("code").filter(|c| !c.is_empty()) else {
        reply(&mut s, "400 Bad Request", crate::i18n::t("Немає коду входу"));
        return Err(crate::tr!("{}: сервіс не повернув код входу", k.name()));
    };
    reply(&mut s, "200 OK", &crate::tr!("Вхід у {} виконано", k.name()));
    Ok(Some(code.clone()))
}

// ---------------------------------------------------------------- shared: files

/// Information about an item.
struct Meta {
    is_dir: bool,
    size: u64,
    time: Option<SystemTime>,
    /// Google — the file ID.
    id: String,
    /// OneDrive — a direct download address.
    dl: Option<String>,
    /// Google — the type (for Google documents — from `G_DOCS`).
    mime: String,
}

/// Download a response body into a file through a part (with resuming).
#[allow(clippy::too_many_arguments)]
fn fetch_file(site: &Site, k: Kind, method: &str, url: &str, headers: &str, auth: bool, remote: &str, local: &Path, size: Option<u64>, time: Option<SystemTime>) -> Result<(), String> {
    let (part, mut off) = crate::ftp::part_of(local, crate::ftp::part_id(&site.base, remote, size, time), size);
    for _ in 0..2 {
        let range = if off > 0 { format!("Range: bytes={off}-\r\n") } else { String::new() };
        let h = format!("{headers}{range}");
        let r = if auth { api(site, method, url, &h, Body::None)? } else { send(method, url, &h, Body::None)? };
        if r.status == 416 && off > 0 {
            off = 0;
            continue;
        }
        if !r.ok() {
            return Err(fail(k, &crate::tr!("завантаження «{remote}»", remote), &r));
        }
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
                return Err(crate::tr!("{}: завантаження «{remote}» обірвано на {} — повторіть, продовжиться", k.name(), remote, crate::model::fmt_size(got)));
            }
            if n == 0 {
                break;
            }
            o.write_all(&buf[..n as usize]).map_err(|e| crate::model::io_err(&e))?;
            got += n as u64;
        }
        drop(o);
        if size.is_some_and(|s| s != got) {
            return Err(crate::tr!("{}: завантаження «{remote}»: отримано {got} з {} байт — повторіть, продовжиться", k.name(), remote, got, size.unwrap_or(0)));
        }
        return crate::ftp::finish_part(site, &part, local);
    }
    Err(crate::tr!("{}: завантаження «{remote}»: сервер не приймає продовження", k.name(), remote))
}

/// Read a file in parts: f(offset, data, total size).
fn chunks(local: &Path, mut f: impl FnMut(u64, &[u8], u64) -> Result<(), String>) -> Result<(), String> {
    let mut file = std::fs::File::open(local).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))?;
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut off = 0u64;
    let mut buf = vec![0u8; CHUNK];
    while off < total {
        let want = ((total - off) as usize).min(CHUNK);
        file.read_exact(&mut buf[..want]).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))?;
        f(off, &buf[..want], total)?;
        off += want as u64;
    }
    Ok(())
}

fn file_len(local: &Path) -> Result<u64, String> {
    std::fs::metadata(local).map(|m| m.len()).map_err(|e| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&e)))
}

// ---------------------------------------------------------------- OneDrive (Microsoft Graph)

const OD: &str = "https://graph.microsoft.com/v1.0/me/drive";

fn od_ref(path: &str) -> String {
    let p = path.trim_end_matches('/');
    if p.is_empty() {
        "/root".into()
    } else {
        format!("/root:{}:", encode_path(p))
    }
}

fn od_raw(it: &Value) -> Raw {
    (
        it["name"].as_str().unwrap_or("").to_string(),
        it.get("folder").is_some_and(|f| !f.is_null()),
        it["size"].as_u64().unwrap_or(0),
        it["lastModifiedDateTime"].as_str().and_then(parse_iso),
    )
}

fn od_list(site: &Site, dir: &str) -> Result<Vec<Raw>, String> {
    let mut url = format!("{OD}{}/children?$top=500&$select=name,size,folder,file,lastModifiedDateTime", od_ref(dir));
    let mut v = Vec::new();
    loop {
        let r = api(site, "GET", &url, "", Body::None)?;
        if !r.ok() {
            return Err(fail(Kind::OneDrive, &crate::tr!("тека «{dir}»", dir), &r));
        }
        let j = r.json()?;
        v.extend(j["value"].as_array().into_iter().flatten().map(od_raw));
        match j["@odata.nextLink"].as_str() {
            Some(n) => url = n.to_string(),
            None => return Ok(v),
        }
    }
}

fn od_meta(site: &Site, path: &str) -> Result<Option<Meta>, String> {
    let r = api(site, "GET", &format!("{OD}{}", od_ref(path)), "", Body::None)?;
    if r.status == 404 {
        return Ok(None);
    }
    if !r.ok() {
        return Err(fail(Kind::OneDrive, &crate::tr!("«{}»", path), &r));
    }
    let j = r.json()?;
    let (_, is_dir, size, time) = od_raw(&j);
    Ok(Some(Meta { is_dir, size, time, id: j["id"].as_str().unwrap_or("").into(), dl: j["@microsoft.graph.downloadUrl"].as_str().map(String::from), mime: String::new() }))
}

fn od_put(site: &Site, local: &Path, remote: &str) -> Result<(), String> {
    let k = Kind::OneDrive;
    let total = file_len(local)?;
    if total <= OD_SIMPLE {
        let data = std::fs::read(local).map_err(|e| crate::model::io_err(&e))?;
        let r = api(site, "PUT", &format!("{OD}/root:{}:/content", encode_path(remote)), "Content-Type: application/octet-stream\r\n", Body::Bytes(&data))?;
        return if r.ok() { Ok(()) } else { Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r)) };
    }
    let body = json!({"item": {"@microsoft.graph.conflictBehavior": "replace"}}).to_string();
    let r = api(site, "POST", &format!("{OD}/root:{}:/createUploadSession", encode_path(remote)), "Content-Type: application/json\r\n", Body::Bytes(body.as_bytes()))?;
    if !r.ok() {
        return Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r));
    }
    let up = r.json()?["uploadUrl"].as_str().ok_or(crate::i18n::t("OneDrive: сервер не видав адресу вивантаження"))?.to_string();
    // the session address already contains the permission: the Authorization header is not sent there
    chunks(local, |off, data, total| {
        let h = format!("Content-Range: bytes {off}-{}/{total}\r\n", off + data.len() as u64 - 1);
        let r = send("PUT", &up, &h, Body::Bytes(data))?;
        if r.ok() {
            Ok(())
        } else {
            Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r))
        }
    })
}

fn od_mkdir(site: &Site, path: &str) -> Result<(), String> {
    let (parent, name) = split_last(path);
    let body = json!({"name": name, "folder": {}, "@microsoft.graph.conflictBehavior": "fail"}).to_string();
    let r = api(site, "POST", &format!("{OD}{}/children", od_ref(&parent)), "Content-Type: application/json\r\n", Body::Bytes(body.as_bytes()))?;
    if r.ok() || r.status == 409 {
        Ok(())
    } else {
        Err(fail(Kind::OneDrive, &crate::tr!("нова тека «{path}»", path), &r))
    }
}

fn od_delete(site: &Site, path: &str) -> Result<(), String> {
    let r = api(site, "DELETE", &format!("{OD}{}", od_ref(path)), "", Body::None)?;
    if r.ok() || r.status == 404 {
        Ok(())
    } else {
        Err(fail(Kind::OneDrive, &crate::tr!("видалення «{path}»", path), &r))
    }
}

fn od_move(site: &Site, from: &str, to: &str) -> Result<(), String> {
    let (fp, _) = split_last(from);
    let (tp, name) = split_last(to);
    let mut body = json!({ "name": name });
    if fp != tp {
        body["parentReference"] = json!({"path": format!("/drive/root:{}", if tp == "/" { "" } else { tp.as_str() })});
    }
    let b = body.to_string();
    let r = api(site, "PATCH", &format!("{OD}{}", od_ref(from)), "Content-Type: application/json\r\n", Body::Bytes(b.as_bytes()))?;
    if r.ok() {
        Ok(())
    } else {
        Err(fail(Kind::OneDrive, &crate::tr!("перейменування «{from}»", from), &r))
    }
}

// ---------------------------------------------------------------- Dropbox

const DBA: &str = "https://api.dropboxapi.com/2";
const DBC: &str = "https://content.dropboxapi.com/2";

fn db_path(p: &str) -> String {
    let p = p.trim_end_matches('/');
    p.to_string()
}

fn db_rpc(site: &Site, ep: &str, arg: Value) -> Result<Resp, String> {
    let b = arg.to_string();
    api(site, "POST", &format!("{DBA}/{ep}"), "Content-Type: application/json\r\n", Body::Bytes(b.as_bytes()))
}

/// A short description of a Dropbox error (409: “path/not_found/…”).
fn db_summary(r: &Resp) -> String {
    r.json().ok().and_then(|j| j["error_summary"].as_str().map(String::from)).unwrap_or_default()
}

fn db_raw(it: &Value) -> Raw {
    (
        it["name"].as_str().unwrap_or("").to_string(),
        it[".tag"].as_str() == Some("folder"),
        it["size"].as_u64().unwrap_or(0),
        it["server_modified"].as_str().and_then(parse_iso),
    )
}

fn db_list(site: &Site, dir: &str) -> Result<Vec<Raw>, String> {
    let mut r = db_rpc(site, "files/list_folder", json!({"path": db_path(dir), "limit": 2000}))?;
    let mut v = Vec::new();
    loop {
        if !r.ok() {
            return Err(fail(Kind::Dropbox, &crate::tr!("тека «{dir}»", dir), &r));
        }
        let j = r.json()?;
        v.extend(j["entries"].as_array().into_iter().flatten().filter(|e| e[".tag"].as_str() != Some("deleted")).map(db_raw));
        if j["has_more"].as_bool() != Some(true) {
            return Ok(v);
        }
        r = db_rpc(site, "files/list_folder/continue", json!({"cursor": j["cursor"]}))?;
    }
}

fn db_meta(site: &Site, path: &str) -> Result<Option<Meta>, String> {
    if db_path(path).is_empty() {
        return Ok(Some(Meta { is_dir: true, size: 0, time: None, id: String::new(), dl: None, mime: String::new() }));
    }
    let r = db_rpc(site, "files/get_metadata", json!({ "path": db_path(path) }))?;
    if r.status == 409 {
        let s = db_summary(&r);
        return if s.contains("not_found") { Ok(None) } else { Err(format!("Dropbox: {}", crate::tr!("«{}»: {}", path, crate::tr!("сервер відповів: «{}»", s)))) };
    }
    if !r.ok() {
        return Err(fail(Kind::Dropbox, &crate::tr!("«{}»", path), &r));
    }
    let (_, is_dir, size, time) = db_raw(&r.json()?);
    Ok(Some(Meta { is_dir, size, time, id: String::new(), dl: None, mime: String::new() }))
}

fn db_arg(v: Value) -> String {
    format!("Dropbox-API-Arg: {}\r\n", ascii_json(&v))
}

fn db_put(site: &Site, local: &Path, remote: &str) -> Result<(), String> {
    let k = Kind::Dropbox;
    let total = file_len(local)?;
    let commit = json!({"path": db_path(remote), "mode": "overwrite", "mute": true});
    let oct = "Content-Type: application/octet-stream\r\n";
    let check = |r: Resp| if r.ok() { Ok(()) } else { Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r)) };
    if total <= CHUNK as u64 {
        let data = std::fs::read(local).map_err(|e| crate::model::io_err(&e))?;
        return check(api(site, "POST", &format!("{DBC}/files/upload"), &format!("{}{oct}", db_arg(commit)), Body::Bytes(&data))?);
    }
    let mut sid = String::new();
    chunks(local, |off, data, total| {
        let last = off + data.len() as u64 == total;
        if off == 0 {
            let r = api(site, "POST", &format!("{DBC}/files/upload_session/start"), &format!("{}{oct}", db_arg(json!({"close": false}))), Body::Bytes(data))?;
            if !r.ok() {
                return Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r));
            }
            sid = r.json()?["session_id"].as_str().unwrap_or("").to_string();
            if last {
                let arg = json!({"cursor": {"session_id": sid, "offset": total}, "commit": commit});
                return check(api(site, "POST", &format!("{DBC}/files/upload_session/finish"), &format!("{}{oct}", db_arg(arg)), Body::Bytes(&[]))?);
            }
            return Ok(());
        }
        if last {
            let arg = json!({"cursor": {"session_id": sid, "offset": off}, "commit": commit});
            check(api(site, "POST", &format!("{DBC}/files/upload_session/finish"), &format!("{}{oct}", db_arg(arg)), Body::Bytes(data))?)
        } else {
            let arg = json!({"cursor": {"session_id": sid, "offset": off}, "close": false});
            check(api(site, "POST", &format!("{DBC}/files/upload_session/append_v2"), &format!("{}{oct}", db_arg(arg)), Body::Bytes(data))?)
        }
    })
}

fn db_simple(site: &Site, ep: &str, arg: Value, what: &str, ok_if: &str) -> Result<(), String> {
    let r = db_rpc(site, ep, arg)?;
    if r.ok() {
        return Ok(());
    }
    if r.status == 409 {
        let s = db_summary(&r);
        if !ok_if.is_empty() && s.contains(ok_if) {
            return Ok(());
        }
        return Err(format!("Dropbox: {what}: {}", crate::tr!("сервер відповів: «{}»", s)));
    }
    Err(fail(Kind::Dropbox, what, &r))
}

// ---------------------------------------------------------------- Google Drive

const GD: &str = "https://www.googleapis.com/drive/v3";
const GU: &str = "https://www.googleapis.com/upload/drive/v3";
const FOLDER: &str = "application/vnd.google-apps.folder";
const GFIELDS: &str = "id,name,mimeType,size,modifiedTime";

/// Google documents that can be downloaded: the type, the extension in Teka, the file type for `files.export`.
const G_DOCS: &[(&str, &str, &str)] = &[
    ("application/vnd.google-apps.document", ".docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("application/vnd.google-apps.spreadsheet", ".xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    ("application/vnd.google-apps.presentation", ".pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("application/vnd.google-apps.drawing", ".pdf", "application/pdf"),
];

/// A mark in the name when there is a real file “Report.docx” next to a Google document “Report”.
const G_MARK: &str = " (Google)";

fn g_doc(mime: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    G_DOCS.iter().find(|d| d.0 == mime)
}

/// Name of a Google document in the list. `taken` — whether there is already a file with this name.
fn g_shown(name: &str, mime: &str, taken: impl Fn(&str) -> bool) -> String {
    let Some((_, ext, _)) = g_doc(mime) else { return name.to_string() };
    let n = format!("{name}{ext}");
    if taken(&n) { format!("{name}{G_MARK}{ext}") } else { n }
}

/// The real names a shown one may stand for: (name of the document, its type).
fn g_real(shown: &str) -> Vec<(String, &'static str)> {
    let mut v = Vec::new();
    for (mime, ext, _) in G_DOCS {
        let Some(stem) = shown.strip_suffix(ext).filter(|s| !s.is_empty()) else { continue };
        v.push((stem.to_string(), *mime));
        if let Some(s) = stem.strip_suffix(G_MARK).filter(|s| !s.is_empty()) {
            v.push((s.to_string(), *mime));
        }
    }
    v
}

/// A cache path → (ID, type): Google Drive has no paths, only IDs.
static GIDS: Mutex<Option<HashMap<String, (String, String)>>> = Mutex::new(None);

fn gkey(site: &Site, path: &str) -> String {
    format!("{}{}", site.base, path.trim_end_matches('/'))
}

fn gcache(site: &Site, path: &str, id: &str, mime: &str) {
    GIDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(gkey(site, path), (id.to_string(), mime.to_string()));
}

/// Forget a path and everything under it (after deleting or renaming).
fn gpurge(site: &Site, path: &str) {
    let k = gkey(site, path);
    if let Some(m) = GIDS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.retain(|key, _| key != &k && !key.starts_with(&format!("{k}/")));
    }
}

/// A string in a Drive query: \ and ' are escaped.
fn gq(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn g_meta_of(it: &Value) -> Meta {
    let mime = it["mimeType"].as_str().unwrap_or("").to_string();
    Meta {
        is_dir: mime == FOLDER,
        size: it["size"].as_str().and_then(|s| s.parse().ok()).or_else(|| it["size"].as_u64()).unwrap_or(0),
        time: it["modifiedTime"].as_str().and_then(parse_iso),
        id: it["id"].as_str().unwrap_or("").to_string(),
        dl: None,
        mime,
    }
}

fn g_find(site: &Site, pid: &str, name: &str) -> Result<Option<Meta>, String> {
    g_find_type(site, pid, name, "")
}

/// An item by its name from the list: a file or folder with this name, otherwise a Google document.
fn g_find_shown(site: &Site, pid: &str, name: &str) -> Result<Option<Meta>, String> {
    if let Some(m) = g_find(site, pid, name)? {
        return Ok(Some(m));
    }
    for (n, mime) in g_real(name) {
        if let Some(m) = g_find_type(site, pid, &n, mime)? {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

fn g_find_type(site: &Site, pid: &str, name: &str, mime: &str) -> Result<Option<Meta>, String> {
    let mut q = format!("'{}' in parents and name = '{}' and trashed = false", gq(pid), gq(name));
    if !mime.is_empty() {
        q.push_str(&format!(" and mimeType = '{mime}'"));
    }
    let url = format!("{GD}/files?q={}&fields={}&pageSize=10", enc_q(&q), enc_q(&format!("files({GFIELDS})")));
    let r = api(site, "GET", &url, "", Body::None)?;
    if !r.ok() {
        return Err(fail(Kind::GDrive, &crate::tr!("пошук «{name}»", name), &r));
    }
    Ok(r.json()?["files"].as_array().and_then(|a| a.first()).map(g_meta_of))
}

fn g_meta(site: &Site, path: &str) -> Result<Option<Meta>, String> {
    let comps: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
    if comps.is_empty() {
        return Ok(Some(Meta { is_dir: true, size: 0, time: None, id: "root".into(), dl: None, mime: FOLDER.into() }));
    }
    let mut pid = "root".to_string();
    let mut cur = String::new();
    for (i, c) in comps.iter().enumerate() {
        cur.push('/');
        cur.push_str(c);
        let last = i + 1 == comps.len();
        let cached = if last { None } else { GIDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&gkey(site, &cur)).cloned()) };
        let (id, mime) = match cached {
            Some(x) => x,
            None => {
                let Some(m) = g_find_shown(site, &pid, c)? else { return Ok(None) };
                gcache(site, &cur, &m.id, &m.mime);
                if last {
                    return Ok(Some(m));
                }
                (m.id, m.mime)
            }
        };
        if mime != FOLDER {
            return Ok(None);
        }
        pid = id;
    }
    Ok(None)
}

fn g_list(site: &Site, dir: &str) -> Result<Vec<Raw>, String> {
    let m = g_meta(site, dir)?.filter(|m| m.is_dir).ok_or_else(|| crate::tr!("Google Drive: тека «{dir}»: не знайдено", dir))?;
    let q = format!("'{}' in parents and trashed = false", gq(&m.id));
    let mut v = Vec::new();
    let mut token = String::new();
    loop {
        let mut url = format!("{GD}/files?q={}&fields={}&pageSize=1000", enc_q(&q), enc_q(&format!("nextPageToken,files({GFIELDS})")));
        if !token.is_empty() {
            url.push_str(&format!("&pageToken={}", enc_q(&token)));
        }
        let r = api(site, "GET", &url, "", Body::None)?;
        if !r.ok() {
            return Err(fail(Kind::GDrive, &crate::tr!("тека «{dir}»", dir), &r));
        }
        let j = r.json()?;
        for it in j["files"].as_array().into_iter().flatten() {
            let mm = g_meta_of(it);
            let name = it["name"].as_str().unwrap_or("").to_string();
            v.push((name, mm, it["modifiedTime"].as_str().and_then(parse_iso)));
        }
        match j["nextPageToken"].as_str() {
            Some(t) if !t.is_empty() => token = t.to_string(),
            _ => break,
        }
    }
    let files: std::collections::HashSet<String> = v.iter().filter(|(_, m, _)| g_doc(&m.mime).is_none()).map(|(n, ..)| n.clone()).collect();
    Ok(v.into_iter()
        .map(|(name, m, time)| {
            let name = g_shown(&name, &m.mime, |n| files.contains(n));
            gcache(site, &join_path(dir, &name), &m.id, &m.mime);
            (name, m.is_dir, m.size, time)
        })
        .collect())
}

fn g_put(site: &Site, local: &Path, remote: &str) -> Result<(), String> {
    let k = Kind::GDrive;
    let total = file_len(local)?;
    let (parent, name) = split_last(remote);
    let p = g_meta(site, &parent)?.filter(|m| m.is_dir).ok_or_else(|| crate::tr!("Google Drive: тека «{parent}»: не знайдено", parent))?;
    let existing = g_find(site, &p.id, &name)?;
    let hdr = format!("Content-Type: application/json; charset=UTF-8\r\nX-Upload-Content-Type: application/octet-stream\r\nX-Upload-Content-Length: {total}\r\n");
    let r = match &existing {
        Some(m) if m.is_dir => return Err(crate::tr!("Google Drive: «{remote}»: уже є тека з такою назвою", remote)),
        // a Google document with exactly this name — do not overwrite: it is another document, not this file
        Some(m) if !m.mime.starts_with("application/vnd.google-apps.") => api(site, "PATCH", &format!("{GU}/files/{}?uploadType=resumable", m.id), &hdr, Body::Bytes(b"{}"))?,
        _ => {
            let b = json!({"name": name, "parents": [p.id]}).to_string();
            api(site, "POST", &format!("{GU}/files?uploadType=resumable"), &hdr, Body::Bytes(b.as_bytes()))?
        }
    };
    if !r.ok() {
        return Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r));
    }
    let loc = r.header("Location").ok_or(crate::i18n::t("Google Drive: сервер не видав адресу вивантаження"))?;
    let done = |r: &Resp| -> Result<(), String> {
        if r.ok() {
            if let Ok(j) = r.json() {
                if let Some(id) = j["id"].as_str() {
                    gcache(site, remote, id, j["mimeType"].as_str().unwrap_or(""));
                }
            }
        }
        Ok(())
    };
    if total == 0 {
        let r = api(site, "PUT", &loc, "Content-Range: bytes */0\r\n", Body::Bytes(&[]))?;
        if !r.ok() {
            return Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r));
        }
        return done(&r);
    }
    chunks(local, |off, data, total| {
        let h = format!("Content-Range: bytes {off}-{}/{total}\r\n", off + data.len() as u64 - 1);
        let r = api(site, "PUT", &loc, &h, Body::Bytes(data))?;
        // 308 — the part was accepted, the next one is expected
        if r.status == 308 || r.ok() {
            done(&r)
        } else {
            Err(fail(k, &crate::tr!("вивантаження «{remote}»", remote), &r))
        }
    })
}

fn g_mkdir(site: &Site, path: &str) -> Result<(), String> {
    let (parent, name) = split_last(path);
    let p = g_meta(site, &parent)?.filter(|m| m.is_dir).ok_or_else(|| crate::tr!("Google Drive: тека «{parent}»: не знайдено", parent))?;
    match g_find(site, &p.id, &name)? {
        Some(m) if m.is_dir => return Ok(()),
        Some(_) => return Err(crate::tr!("Google Drive: «{path}»: уже є файл з такою назвою", path)),
        None => {}
    }
    let b = json!({"name": name, "mimeType": FOLDER, "parents": [p.id]}).to_string();
    let r = api(site, "POST", &format!("{GD}/files?fields=id"), "Content-Type: application/json; charset=UTF-8\r\n", Body::Bytes(b.as_bytes()))?;
    if !r.ok() {
        return Err(fail(Kind::GDrive, &crate::tr!("нова тека «{path}»", path), &r));
    }
    if let Some(id) = r.json()?["id"].as_str() {
        gcache(site, path, id, FOLDER);
    }
    Ok(())
}

fn g_patch(site: &Site, path: &str, query: &str, body: Value, what: &str) -> Result<(), String> {
    let Some(m) = g_meta(site, path)? else { return Err(crate::tr!("Google Drive: {what}: не знайдено", what)) };
    let b = body.to_string();
    let r = api(site, "PATCH", &format!("{GD}/files/{}?fields=id{query}", m.id), "Content-Type: application/json; charset=UTF-8\r\n", Body::Bytes(b.as_bytes()))?;
    gpurge(site, path);
    if r.ok() {
        Ok(())
    } else {
        Err(fail(Kind::GDrive, what, &r))
    }
}

fn g_move(site: &Site, from: &str, to: &str) -> Result<(), String> {
    let (fp, _) = split_last(from);
    let (tp, mut name) = split_last(to);
    // Teka added the extension of the Google document — it is not a part of the name on the server
    if let Some((_, ext, _)) = g_meta(site, from)?.and_then(|m| g_doc(&m.mime)) {
        if let Some(s) = name.strip_suffix(ext) {
            name = s.strip_suffix(G_MARK).unwrap_or(s).to_string();
        }
    }
    let mut q = String::new();
    if fp != tp {
        let a = g_meta(site, &fp)?.ok_or(crate::i18n::t("Google Drive: перенесення: немає теки"))?;
        let b = g_meta(site, &tp)?.filter(|m| m.is_dir).ok_or(crate::i18n::t("Google Drive: перенесення: немає теки"))?;
        q = format!("&addParents={}&removeParents={}", enc_q(&b.id), enc_q(&a.id));
    }
    g_patch(site, from, &q, json!({ "name": name }), &crate::tr!("перейменування «{from}»", from))
}

// ---------------------------------------------------------------- operations (dispatched from ftp.rs)

pub fn list(site: &Site, dir: &str) -> Result<Vec<Raw>, String> {
    match kind(site)? {
        Kind::GDrive => g_list(site, dir),
        Kind::OneDrive => od_list(site, dir),
        Kind::Dropbox => db_list(site, dir),
    }
}

fn meta(site: &Site, k: Kind, path: &str) -> Result<Option<Meta>, String> {
    match k {
        Kind::GDrive => g_meta(site, path),
        Kind::OneDrive => od_meta(site, path),
        Kind::Dropbox => db_meta(site, path),
    }
}

fn get_file(site: &Site, k: Kind, remote: &str, local: &Path) -> Result<(), String> {
    let m = meta(site, k, remote)?.ok_or_else(|| crate::tr!("{}: «{remote}»: не знайдено", k.name(), remote))?;
    match k {
        Kind::OneDrive => {
            let dl = m.dl.ok_or(crate::i18n::t("OneDrive: сервер не видав адресу завантаження"))?;
            fetch_file(site, k, "GET", &dl, "", false, remote, local, Some(m.size), m.time)
        }
        Kind::Dropbox => fetch_file(site, k, "POST", &format!("{DBC}/files/download"), &db_arg(json!({ "path": db_path(remote) })), true, remote, local, Some(m.size), m.time),
        Kind::GDrive => {
            if let Some((_, _, export)) = g_doc(&m.mime) {
                // the file is created anew for every request: without a size the previous download is not continued
                return fetch_file(site, k, "GET", &format!("{GD}/files/{}/export?mimeType={}", m.id, enc_q(export)), "", true, remote, local, None, None);
            }
            if m.mime.starts_with("application/vnd.google-apps.") {
                return Err(crate::tr!("Google Drive: «{remote}» — документ Google, його можна відкрити лише в браузері", remote));
            }
            fetch_file(site, k, "GET", &format!("{GD}/files/{}?alt=media", m.id), "", true, remote, local, Some(m.size), m.time)
        }
    }
}

fn get_tree(site: &Site, k: Kind, remote: &str, is_dir: bool, local: &Path) -> Result<(), String> {
    if !is_dir {
        return get_file(site, k, remote, local);
    }
    std::fs::create_dir_all(local).map_err(|e| crate::model::io_err(&e))?;
    let v = list(site, remote)?;
    let here = crate::ftp::local_names(&v.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((name, d, _, _), here) in v.into_iter().zip(here) {
        get_tree(site, k, &join_path(remote, &name), d, &local.join(here))?;
    }
    Ok(())
}

pub fn download(site: &Site, items: &[(String, bool)], dest: &Path) -> Result<Vec<PathBuf>, String> {
    let k = kind(site)?;
    let mut created = Vec::new();
    let names = crate::ftp::local_tops(&items.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((remote, is_dir), name) in items.iter().zip(names) {
        let local = dest.join(name);
        if !local.exists() {
            created.push(local.clone());
        }
        get_tree(site, k, remote, *is_dir, &local)?;
    }
    Ok(created)
}

fn put_tree(site: &Site, k: Kind, local: &Path, remote: &str) -> Result<(), String> {
    if local.is_dir() {
        mkdir(site, remote)?;
        for e in crate::model::kids(local)? {
            let name = e.file_name().to_string_lossy().into_owned();
            put_tree(site, k, &e.path(), &join_path(remote, &name))?;
        }
        return Ok(());
    }
    match k {
        Kind::GDrive => g_put(site, local, remote),
        Kind::OneDrive => od_put(site, local, remote),
        Kind::Dropbox => db_put(site, local, remote),
    }
}

pub fn upload(site: &Site, files: &[PathBuf], dir: &str) -> Result<(), String> {
    let k = kind(site)?;
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        put_tree(site, k, f, &join_path(dir, &name))?;
    }
    Ok(())
}

/// Delete (to the service's trash).
pub fn delete(site: &Site, items: &[(String, bool)]) -> Result<(), String> {
    let k = kind(site)?;
    for (p, _) in items {
        match k {
            Kind::GDrive => g_patch(site, p, "", json!({"trashed": true}), &crate::tr!("видалення «{p}»", p))?,
            Kind::OneDrive => od_delete(site, p)?,
            Kind::Dropbox => db_simple(site, "files/delete_v2", json!({ "path": db_path(p) }), &crate::tr!("видалення «{p}»", p), "not_found")?,
        }
    }
    Ok(())
}

pub fn mkdir(site: &Site, path: &str) -> Result<(), String> {
    match kind(site)? {
        Kind::GDrive => g_mkdir(site, path),
        Kind::OneDrive => od_mkdir(site, path),
        Kind::Dropbox => db_simple(site, "files/create_folder_v2", json!({"path": db_path(path), "autorename": false}), &crate::tr!("нова тека «{path}»", path), "conflict"),
    }
}

pub fn rename(site: &Site, from: &str, to: &str) -> Result<(), String> {
    match kind(site)? {
        Kind::GDrive => g_move(site, from, to),
        Kind::OneDrive => od_move(site, from, to),
        Kind::Dropbox => db_simple(site, "files/move_v2", json!({"from_path": db_path(from), "to_path": db_path(to), "autorename": false}), &crate::tr!("перейменування «{from}»", from), ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        // RFC 7636, appendix B
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(random(32).len(), 32);
        assert_eq!(ascii_json(&json!({"path": "/Фото ✓"})), "{\"path\":\"/\\u0424\\u043e\\u0442\\u043e \\u2713\"}");
        assert_eq!(ascii_json(&json!("😀")), "\"\\ud83d\\ude00\"");
        assert_eq!(enc_q("a b/ї'"), "a%20b%2F%D1%97%27");
        assert_eq!(form(&[("a", "1 2"), ("b", "x&y")]), "a=1%202&b=x%26y");
        let p = query_params("code=ab%2Fc&state=x+y&e=");
        assert_eq!((p["code"].as_str(), p["state"].as_str(), p["e"].as_str()), ("ab/c", "x y", ""));
        let t = |s: &str| parse_iso(s).map(|t| t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs());
        assert_eq!(t("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(t("2024-02-29T12:00:00.123Z"), Some(1_709_208_000));
        assert_eq!(t("2024-02-29T14:00:00+02:00"), Some(1_709_208_000));
        assert_eq!(t("сміття"), None);
        assert_eq!(split_url("https://graph.microsoft.com/v1.0/me?x=1").unwrap(), (true, "graph.microsoft.com".into(), 443, "/v1.0/me?x=1".into()));
        assert_eq!(split_url("http://127.0.0.1:8095").unwrap(), (false, "127.0.0.1".into(), 8095, "/".into()));
        assert!(split_url("ftp://x").is_err());
        assert_eq!(split_last("/a/b"), ("/a".into(), "b".into()));
        assert_eq!(split_last("/b"), ("/".into(), "b".into()));
        assert_eq!(od_ref("/"), "/root");
        assert_eq!(od_ref("/Фото 1"), "/root:/%D0%A4%D0%BE%D1%82%D0%BE%201:");
        assert_eq!(gq("it's"), "it\\'s");
        assert_eq!(db_path("/"), "");
    }

    #[test]
    fn google_docs_names() {
        let doc = G_DOCS[0].0;
        assert_eq!(g_shown("Звіт", doc, |_| false), "Звіт.docx");
        assert_eq!(g_shown("Звіт", doc, |n| n == "Звіт.docx"), "Звіт (Google).docx");
        assert_eq!(g_shown("фото.jpg", "image/jpeg", |_| false), "фото.jpg");
        assert_eq!(g_real("Звіт.docx"), vec![("Звіт".to_string(), doc)]);
        assert_eq!(g_real("Звіт (Google).docx"), vec![("Звіт (Google)".to_string(), doc), ("Звіт".to_string(), doc)]);
        assert!(g_real("фото.jpg").is_empty() && g_real(".docx").is_empty());
    }

    /// Google documents on the mock server, which already has a document “Звіт”, a file “Звіт.docx” and a
    /// spreadsheet “Облік”.
    #[test]
    #[ignore]
    fn mock_google_docs() {
        if super::mock().is_none() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("teka-gdocs-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        set_store(Some(tmp.join("teka-cloud.dat")));
        let base = "gdrive://документи";
        let (site, _, _) = crate::ftp::parse(base).unwrap();
        login_with(base, |u| {
            let _ = send("GET", &u, "", Body::None).map(|r| r.bytes());
        })
        .unwrap();
        let names = || {
            let mut v: Vec<String> = list(&site, "/").unwrap().into_iter().map(|x| x.0).collect();
            v.sort();
            v
        };
        assert_eq!(names(), ["Звіт (Google).docx", "Звіт.docx", "Облік.xlsx", "Форма"]);
        let get = |n: &str| download(&site, &[(format!("/{n}"), false)], &tmp).map(|_| std::fs::read_to_string(tmp.join(n)).unwrap());
        assert_eq!(get("Звіт.docx").unwrap(), "справжній файл");
        assert_eq!(get("Звіт (Google).docx").unwrap(), format!("export doc {}", G_DOCS[0].2));
        // what is left of an unfinished download is not resumed but read anew
        std::fs::write(crate::ftp::part_of(&tmp.join("Облік.xlsx"), None, None).0, "xxx").unwrap();
        assert_eq!(get("Облік.xlsx").unwrap(), format!("export sheet {}", G_DOCS[1].2));
        assert!(get("Форма").is_err());
        rename(&site, "/Облік.xlsx", "/Облік 2.xlsx").unwrap();
        assert_eq!(names(), ["Звіт (Google).docx", "Звіт.docx", "Облік 2.xlsx", "Форма"]);
        // deleting the document does not touch the file with the same name
        delete(&site, &[("/Звіт (Google).docx".into(), false)]).unwrap();
        assert_eq!(names(), ["Звіт.docx", "Облік 2.xlsx", "Форма"]);
        assert_eq!(get("Звіт.docx").unwrap(), "справжній файл");
        logout(&site.base);
        set_store(None);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// A mock server of all three services: `minicloud.py` (scratchpad) +
    /// `TEKA_CLOUD_MOCK=http://127.0.0.1:8095 cargo test cloud -- --include-ignored`.
    #[test]
    #[ignore]
    fn mock() {
        if super::mock().is_none() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("teka-cloud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        set_store(Some(tmp.join("teka-cloud.dat")));
        for scheme in ["onedrive", "dropbox", "gdrive"] {
            let base = format!("{scheme}://тест");
            let (site, _, _) = crate::ftp::parse(&base).unwrap();
            assert_eq!(list(&site, "/").err().as_deref(), Some(NEED_PASSWORD.t()), "{scheme}");
            // the “browser” is a WinINet request that follows the redirect to the receiver
            login_with(&base, |u| {
                let _ = send("GET", &u, "", Body::None).map(|r| r.bytes());
            })
            .unwrap();
            assert_eq!(take_logged_in(), vec![site.base.clone()]);
            assert!(logged_in(&site.base));
            // a fresh start: the token is only in the (encrypted) file
            TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().unwrap().remove(&site.base);
            assert!(!std::fs::read(tmp.join("teka-cloud.dat")).unwrap().windows(6).any(|w| w == b"refres"));
            mkdir(&site, "/Тека тест").unwrap();
            mkdir(&site, "/Тека тест").unwrap(); // already exists — not an error
            let src = tmp.join(scheme);
            std::fs::create_dir_all(src.join("вкладена")).unwrap();
            std::fs::write(src.join("вкладена").join("привіт.txt"), "привіт").unwrap();
            std::fs::write(src.join("порожній.txt"), "").unwrap();
            let big: Vec<u8> = (0..(CHUNK * 2 + 12345) as u32).map(|i| (i % 251) as u8).collect();
            std::fs::write(src.join("великий.bin"), &big).unwrap();
            upload(&site, &[src.clone()], "/Тека тест").unwrap();
            let root = format!("/Тека тест/{scheme}");
            let mut names: Vec<(String, bool, u64)> = list(&site, &root).unwrap().into_iter().map(|(n, d, s, _)| (n, d, s)).collect();
            names.sort();
            assert_eq!(names, vec![("великий.bin".into(), false, big.len() as u64), ("вкладена".into(), true, 0), ("порожній.txt".into(), false, 0)], "{scheme}");
            // overwriting with a smaller file
            std::fs::write(src.join("порожній.txt"), "тепер не порожній").unwrap();
            upload(&site, &[src.join("порожній.txt")], &root).unwrap();
            rename(&site, &format!("{root}/вкладена/привіт.txt"), &format!("{root}/вкладена/вітаю.txt")).unwrap();
            // the access token has expired — it must renew itself
            expire(&site.base);
            let back = tmp.join(format!("{scheme}-back"));
            std::fs::create_dir_all(&back).unwrap();
            // resuming: half of the big file is there already
            std::fs::create_dir_all(back.join(scheme)).unwrap();
            let on = meta(&site, kind(&site).unwrap(), &format!("{root}/великий.bin")).unwrap().unwrap();
            let id = crate::ftp::part_id(&site.base, &format!("{root}/великий.bin"), Some(on.size), on.time);
            std::fs::write(crate::ftp::part_of(&back.join(scheme).join("великий.bin"), id, None).0, &big[..CHUNK]).unwrap();
            download(&site, &[(root.clone(), true)], &back).unwrap();
            assert_eq!(std::fs::read(back.join(scheme).join("великий.bin")).unwrap(), big);
            assert_eq!(std::fs::read_to_string(back.join(scheme).join("вкладена").join("вітаю.txt")).unwrap(), "привіт");
            assert_eq!(std::fs::read_to_string(back.join(scheme).join("порожній.txt")).unwrap(), "тепер не порожній");
            delete(&site, &[(format!("{root}/великий.bin"), false)]).unwrap();
            assert_eq!(list(&site, &root).unwrap().len(), 2);
            delete(&site, &[("/Тека тест".into(), true)]).unwrap();
            assert!(list(&site, "/").unwrap().is_empty(), "{scheme}");
            // signing out
            logout(&site.base);
            assert!(!logged_in(&site.base));
            assert_eq!(list(&site, "/").err().as_deref(), Some(NEED_PASSWORD.t()));
        }
        set_store(None);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
