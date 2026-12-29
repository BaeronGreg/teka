//! Updates from GitHub Releases: checking the latest release, downloading `Teka.exe` next to the program, checking
//! the size and SHA-256, replacing the exe with a restart.
//!
//! Windows allows renaming a running exe, so the replacement is: `Teka.exe` → `Teka.exe.old`,
//! `Teka.exe.new` → `Teka.exe`; the next start removes the old copy (`cleanup`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

use serde_json::Value;

/// The repository with the releases.
pub const REPO: &str = "BaeronGreg/teka";
/// Name of the program file in a release.
const ASSET: &str = "Teka.exe";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// “0.38.1” (without “v”)
    pub version: String,
    /// description of the release (the “What's new in …” section)
    pub notes: String,
    pub url: String,
    pub size: u64,
    /// SHA-256 of the file in lowercase hexadecimal, if GitHub gave it
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    /// the latest version is already installed
    UpToDate,
    Available(Release),
    Downloading(Release),
    /// the file is downloaded and checked — it can be put in place
    Ready(Release),
    /// the exe is being replaced (in Program Files — waiting for the consent in the Windows prompt), 0.44.4
    Applying(Release),
    /// the new version is in place — restart
    Applied,
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static DONE: AtomicU64 = AtomicU64::new(0);
static CANCEL: AtomicBool = AtomicBool::new(false);
/// the result of the last check has not been shown to the user yet
static FRESH: AtomicBool = AtomicBool::new(false);
static WAKER: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

pub fn set_waker(ctx: eframe::egui::Context) {
    *WAKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
}

fn wake() {
    if let Some(c) = WAKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        c.request_repaint();
    }
}

fn set(s: State) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
    wake();
}

/// The update window in one of its states, for looking at it.
#[cfg(debug_assertions)]
pub fn test_state(name: &str) -> Option<()> {
    let r = Release { version: "9.9.9".into(), notes: "- **Bold**: *Settings*, `code`.\n- A second line that is long enough to be wrapped in the window of the update.".into(), url: String::new(), size: 27_000_000, sha256: None };
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = match name {
        "upd_checking" => State::Checking,
        "upd_latest" => State::UpToDate,
        "upd_available" => State::Available(r),
        "upd_downloading" => State::Downloading(r),
        "upd_applying" => State::Applying(r),
        "upd_failed" => State::Failed("Sample error".into()),
        _ => return None,
    };
    Some(())
}

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// How many bytes have been downloaded.
pub fn done() -> u64 {
    DONE.load(Relaxed)
}

/// Whether a new result of the check has appeared (read once).
pub fn take_fresh() -> bool {
    FRESH.swap(false, Relaxed)
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Version numbers: “v0.38.1” → [0, 38, 1].
fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0)).collect()
}

/// Whether the version `a` is newer than `b` (“0.38.1” > “0.38”, “0.9” < “0.10”).
pub fn newer(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (parts(a), parts(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

/// A release from GitHub's response (`/releases/latest`); `None` — the release has no `Teka.exe`.
pub fn parse_release(v: &Value) -> Option<Release> {
    let version = v["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_string();
    let a = v["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(ASSET))?;
    let url = a["browser_download_url"].as_str()?.to_string();
    // only the GitHub download page of this repository (or the test server)
    let ok = url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) || test_api().is_some();
    if !ok {
        return None;
    }
    let sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|s| s.to_ascii_lowercase());
    Some(Release { version, notes: v["body"].as_str().unwrap_or("").replace("\r\n", "\n"), url, size: a["size"].as_u64().unwrap_or(0), sha256 })
}

/// A test server instead of GitHub (only for checking: `TEKA_UPDATE_URL=http://127.0.0.1:…/latest`).
fn test_api() -> Option<String> {
    #[cfg(debug_assertions)]
    return std::env::var("TEKA_UPDATE_URL").ok().filter(|s| s.starts_with("http://127.0.0.1:"));
    #[cfg(not(debug_assertions))]
    None
}

fn api_url() -> String {
    test_api().unwrap_or_else(|| format!("https://api.github.com/repos/{REPO}/releases/latest"))
}

fn fetch_latest() -> Result<Option<Release>, String> {
    let (code, body) = crate::cloud::http_get(&api_url(), "Accept: application/vnd.github+json\r\n")?;
    match code {
        200 => {}
        // there is no release at all or the repository is private (without a sign-in GitHub answers 404)
        404 => return Err(crate::i18n::t("сторінка релізів недоступна: релізів немає або репозиторій закритий").into()),
        403 | 429 => return Err(crate::i18n::t("GitHub тимчасово обмежив запити з цієї адреси — спробуйте пізніше").into()),
        c => return Err(crate::tr!("GitHub відповів кодом {c}", c)),
    }
    let v: Value = serde_json::from_slice(&body).map_err(|e| crate::tr!("невірна відповідь GitHub: {e}", crate::model::any_err(&e)))?;
    Ok(parse_release(&v))
}

/// Check in the background. Does nothing if a check or download is already running.
pub fn check() {
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*s, State::Checking | State::Downloading(_) | State::Ready(_) | State::Applying(_) | State::Applied) {
            return;
        }
        *s = State::Checking;
    }
    std::thread::spawn(|| {
        let s = match fetch_latest() {
            Ok(Some(r)) if newer(&r.version, current()) => State::Available(r),
            Ok(_) => State::UpToDate,
            Err(e) => State::Failed(e),
        };
        FRESH.store(true, Relaxed);
        set(s);
    });
}

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| crate::tr!("шлях програми: {e}", crate::model::any_err(&e)))
}

fn new_path(exe: &Path) -> PathBuf {
    // Teka in Program Files cannot write next to itself — download into the settings folder
    if needs_admin(exe) {
        return crate::config::data_dir().join("Teka.exe.new");
    }
    exe.with_extension("exe.new")
}

fn needs_admin(exe: &Path) -> bool {
    exe.parent().is_some_and(crate::system::protected_dir)
}

/// Replacing the exe in a protected folder is a separate launch of Teka with administrator rights (`--apply-update
/// <new> <exe>`); the old version is deleted after a reboot. The arguments are not trusted: only this very program is replaced,
/// and only by the file of the newest release, which is asked for once more.
pub fn apply_elevated(new: &Path, exe: &Path) -> Result<(), String> {
    if !crate::install::same_file(exe, &self::exe()?) {
        return Err(crate::i18n::t("невідомий файл").into());
    }
    let r = fetch_latest()?.filter(|r| newer(&r.version, current())).ok_or(crate::i18n::t("невідомий файл"))?;
    put_checked(new, exe, &r)?;
    crate::install::updated(exe, Some(r.version));
    Ok(())
}

/// Puts `new` in place of `exe` if it is the file of the release. It is read through one handle that lets nobody write, so what is
/// checked is what is copied.
fn put_checked(new: &Path, exe: &Path, r: &Release) -> Result<(), String> {
    use std::io::Seek;
    use std::os::windows::fs::OpenOptionsExt;
    let io = |e: std::io::Error| crate::tr!("не вдалося поставити нову версію: {e}", crate::model::any_err(&e));
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(1).open(new).map_err(io)?;
    verify_open(&mut f, r)?;
    f.rewind().map_err(io)?;
    let beside = exe.with_extension("exe.new");
    let mut to = std::fs::File::create(&beside).map_err(io)?;
    let written = std::io::copy(&mut f, &mut to).and_then(|_| to.sync_all());
    drop(to);
    drop(f);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&beside);
        return Err(io(e));
    }
    let old = free_old_path(exe);
    std::fs::rename(exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        crate::tr!("не вдалося відкласти стару версію: {e}", crate::model::any_err(&e))
    })?;
    if let Err(e) = std::fs::rename(&beside, exe) {
        let _ = std::fs::rename(&old, exe);
        let _ = std::fs::remove_file(&beside);
        return Err(io(e));
    }
    crate::system::delete_on_reboot(&old);
    let _ = std::fs::remove_file(new);
    Ok(())
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("exe.old")
}

/// A free name for the old version (0.44.9): “Teka.exe.old”, and if it cannot be deleted (a process started from it
/// is still running — on some PCs Teka processes sometimes hang on exit) — “Teka.exe.old2”…
fn free_old_path(exe: &Path) -> PathBuf {
    // first remove all old versions that have been released (left by previous updates)
    for k in 1..100 {
        let _ = std::fs::remove_file(if k == 1 { old_path(exe) } else { exe.with_extension(format!("exe.old{k}")) });
    }
    for k in 1..100 {
        let p = if k == 1 { old_path(exe) } else { exe.with_extension(format!("exe.old{k}")) };
        let _ = std::fs::remove_file(&p);
        if !p.exists() {
            return p;
        }
    }
    exe.with_extension(format!("exe.old-{}", std::process::id()))
}

fn sha256_of(f: &mut std::fs::File) -> Result<String, String> {
    use std::io::Read;
    let mut h = crate::win::Hasher::new(3).ok_or(crate::i18n::t("SHA-256 недоступний"))?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| crate::model::io_err(&e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]).ok_or(crate::i18n::t("SHA-256: помилка обчислення"))?;
    }
    Ok(h.finish().ok_or(crate::i18n::t("SHA-256: помилка обчислення"))?.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether the downloaded file is the one from the release: the size, the exe header, SHA-256 (GitHub gives it for every file).
pub fn verify(p: &Path, r: &Release) -> Result<(), String> {
    verify_open(&mut std::fs::File::open(p).map_err(|e| crate::model::io_err(&e))?, r)
}

fn verify_open(f: &mut std::fs::File, r: &Release) -> Result<(), String> {
    use std::io::{Read, Seek};
    let len = f.metadata().map_err(|e| crate::model::io_err(&e))?.len();
    if r.size > 0 && len != r.size {
        return Err(crate::tr!("завантажено {len} байтів замість {}", len, r.size));
    }
    let mut head = [0u8; 2];
    if f.read_exact(&mut head).is_err() || &head != b"MZ" {
        return Err(crate::i18n::t("завантажений файл не є програмою Windows").into());
    }
    f.rewind().map_err(|e| crate::model::io_err(&e))?;
    if r.sha256.as_deref() != Some(&sha256_of(f)?) {
        return Err(crate::i18n::t("контрольна сума файлу не збігається з релізом").into());
    }
    Ok(())
}

/// Download the release into `Teka.exe.new` (in the background).
pub fn download(r: Release) {
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*s, State::Downloading(_)) {
            return;
        }
        *s = State::Downloading(r.clone());
    }
    DONE.store(0, Relaxed);
    CANCEL.store(false, Relaxed);
    std::thread::spawn(move || {
        let res = (|| {
            let to = new_path(&exe()?);
            let code = crate::cloud::http_download(&r.url, "Accept: application/octet-stream\r\n", &to, &CANCEL, &|n| {
                DONE.store(n, Relaxed);
                wake();
            })?;
            if CANCEL.load(Relaxed) {
                let _ = std::fs::remove_file(&to);
                return Err(String::new());
            }
            if code != 200 {
                let _ = std::fs::remove_file(&to);
                return Err(crate::tr!("сервер відповів кодом {code}", code));
            }
            verify(&to, &r).inspect_err(|_| {
                let _ = std::fs::remove_file(&to);
            })
        })();
        set(match res {
            Ok(()) => State::Ready(r),
            Err(e) if e.is_empty() => State::Available(r),
            Err(e) => State::Failed(crate::tr!("Не вдалося завантажити оновлення: {e}", e)),
        });
    });
}

pub fn cancel() {
    CANCEL.store(true, Relaxed);
}

/// Replace the exe with the downloaded one: the old one → “.old”, the new one → in its place. If the second step
/// fails, the old one is brought back.
pub fn apply_at(exe: &Path) -> Result<(), String> {
    let new = new_path(exe);
    if !new.is_file() {
        return Err(crate::i18n::t("завантаженого файлу немає").into());
    }
    let old = free_old_path(exe);
    std::fs::rename(exe, &old).map_err(|e| crate::tr!("не вдалося відкласти стару версію: {e}", crate::model::any_err(&e)))?;
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(crate::tr!("не вдалося поставити нову версію: {e}", crate::model::any_err(&e)));
    }
    Ok(())
}

pub fn apply() -> Result<(), String> {
    let exe = exe()?;
    if needs_admin(&exe) {
        let new = new_path(&exe);
        let code = crate::system::run_elevated(&exe.to_string_lossy(), &format!("--apply-update \"{}\" \"{}\"", new.display(), exe.display()))?;
        return match code {
            0 => Ok(()),
            // the time is up, but the other process is still at work: the next start will be the new version
            259 => Err(crate::i18n::t("заміна ще триває: перезапустіть «Теку» за хвилину").into()),
            _ => Err(crate::i18n::t("не вдалося замінити файл програми").into()),
        };
    }
    apply_at(&exe)
}

/// Replace the exe in a background thread (0.44.4): the UAC prompt blocks the calling thread for up to two minutes —
/// in the window thread Teka froze for that time and seemed hung.
pub fn apply_async(r: Release) {
    set(State::Applying(r));
    std::thread::spawn(|| match apply() {
        Ok(()) => set(State::Applied),
        Err(e) => set(State::Failed(crate::tr!("Не вдалося оновити: {e}", e))),
    });
}

/// Remove what is left of the previous update (the old version and a partly downloaded file).
pub fn cleanup() {
    if let Ok(e) = std::env::current_exe() {
        for k in 1..100 {
            let p = if k == 1 { old_path(&e) } else { e.with_extension(format!("exe.old{k}")) };
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(new_path(&e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.38.1", "0.38.0"));
        assert!(newer("v0.39", "0.38.1"));
        assert!(newer("0.10", "0.9"));
        assert!(newer("1.0", "0.99.9"));
        assert!(!newer("0.38", "0.38.0"));
        assert!(!newer("0.38.0", "0.38.1"));
        assert!(!newer("сміття", "0.1"));
    }

    #[test]
    fn release_json() {
        let v: Value = serde_json::from_str(
            r#"{"tag_name":"v0.40.0","body":"- нове\r\n- ще","assets":[
                {"name":"other.zip","browser_download_url":"https://github.com/BaeronGreg/teka/releases/download/v0.40.0/other.zip","size":1},
                {"name":"Teka.exe","browser_download_url":"https://github.com/BaeronGreg/teka/releases/download/v0.40.0/Teka.exe","size":123,"digest":"sha256:ABCD"}]}"#,
        )
        .unwrap();
        let r = parse_release(&v).unwrap();
        assert_eq!(r.version, "0.40.0");
        assert_eq!(r.notes, "- нове\n- ще");
        assert_eq!(r.size, 123);
        assert_eq!(r.sha256.as_deref(), Some("abcd"));
        // a file not from this repository — do not take it
        let bad: Value = serde_json::from_str(r#"{"tag_name":"v9","assets":[{"name":"Teka.exe","browser_download_url":"https://example.com/Teka.exe","size":1}]}"#).unwrap();
        assert!(parse_release(&bad).is_none());
        // a release without Teka.exe
        let none: Value = serde_json::from_str(r#"{"tag_name":"v9","assets":[]}"#).unwrap();
        assert!(parse_release(&none).is_none());
    }

    #[test]
    fn replace_exe() {
        let dir = std::env::temp_dir().join(format!("teka-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Teka.exe");
        std::fs::write(&exe, b"MZold").unwrap();
        // without a downloaded file — an error, the exe is in place
        assert!(apply_at(&exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZold");
        std::fs::write(new_path(&exe), b"MZnew!").unwrap();
        let sum = sha256_of(&mut std::fs::File::open(new_path(&exe)).unwrap()).unwrap();
        assert_eq!(sum.len(), 64);
        let rel = Release { version: "9".into(), notes: String::new(), url: String::new(), size: 6, sha256: Some(sum) };
        verify(&new_path(&exe), &rel).unwrap();
        assert!(verify(&new_path(&exe), &Release { sha256: None, ..rel.clone() }).is_err(), "without a checksum nothing is put in place");
        // with administrator rights: only the file of the release, only over this very program
        let far = dir.join("far.new");
        std::fs::write(&far, b"MZevil").unwrap();
        assert!(put_checked(&far, &exe, &rel).is_err() && apply_elevated(&far, &exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZold");
        std::fs::write(&far, b"MZnew!").unwrap();
        put_checked(&far, &exe, &rel).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZnew!");
        assert!(!far.exists());
        std::fs::write(&exe, b"MZold").unwrap();
        std::fs::write(new_path(&exe), b"MZnew!").unwrap();
        // the size, header and checksum are checked
        assert!(verify(&new_path(&exe), &Release { size: 7, ..rel.clone() }).is_err());
        assert!(verify(&new_path(&exe), &Release { sha256: Some("00".into()), ..rel.clone() }).is_err());
        std::fs::write(dir.join("x.new"), b"text").unwrap();
        assert!(verify(&dir.join("x.new"), &Release { size: 4, ..rel }).is_err());
        apply_at(&exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZnew!");
        assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"MZold");
        assert!(!new_path(&exe).exists());
        // the old version is busy (open without the permission to delete) — “.old2” is taken
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _busy = std::fs::OpenOptions::new().read(true).share_mode(1).open(old_path(&exe)).unwrap();
            std::fs::write(new_path(&exe), b"MZnewer").unwrap();
            apply_at(&exe).unwrap();
            assert_eq!(std::fs::read(&exe).unwrap(), b"MZnewer");
            assert_eq!(std::fs::read(exe.with_extension("exe.old2")).unwrap(), b"MZnew!");
        }
        // “.old” has been released — the next update removes “.old2” too
        std::fs::write(new_path(&exe), b"MZlast").unwrap();
        apply_at(&exe).unwrap();
        assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"MZnewer");
        assert!(!exe.with_extension("exe.old2").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
