//! SFTP through libssh2 (the crate `ssh2`, Windows CNG cryptography — without OpenSSL). The same operations as in
//! `ftp.rs` (it redirects `sftp://` addresses here). Server keys are in the file `known_hosts` next to Teka.exe (the
//! OpenSSH format): an unknown server → the error `HOSTKEY…` → Teka shows the fingerprint and asks whether to trust
//! it; a changed key is always refused (the server may have been substituted). Signing in: first an SSH agent (the
//! Windows OpenSSH agent / Pageant), then the password.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ssh2::{CheckResult, HashType, HostKeyType, KnownHostFileKind, KnownHosts, Session, Sftp};

use crate::ftp::Site;

/// Prefix of the “unknown server” error: `HOSTKEY|<address>|<fingerprint>`.
pub const HOSTKEY: &str = "HOSTKEY|";

fn known_hosts_path() -> PathBuf {
    crate::config::data_dir().join("known_hosts")
}

fn host_entry(site: &Site) -> String {
    if site.port == 22 {
        site.host.clone()
    } else {
        format!("[{}]:{}", site.host, site.port)
    }
}

/// we read and write known_hosts ourselves: libssh2 opens files through an ANSI path, and Teka's folder may have
/// Cyrillic in its name.
fn load_known(sess: &Session) -> Result<KnownHosts, String> {
    let mut kh = sess.known_hosts().map_err(|x| e("known_hosts", x))?;
    if let Ok(text) = std::fs::read_to_string(known_hosts_path()) {
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let _ = kh.read_str(line, KnownHostFileKind::OpenSSH);
        }
    }
    Ok(kh)
}

fn key_type_name(t: HostKeyType) -> Option<&'static str> {
    Some(match t {
        HostKeyType::Rsa => "ssh-rsa",
        HostKeyType::Dss => "ssh-dss",
        HostKeyType::Ecdsa256 => "ecdsa-sha2-nistp256",
        HostKeyType::Ecdsa384 => "ecdsa-sha2-nistp384",
        HostKeyType::Ecdsa521 => "ecdsa-sha2-nistp521",
        HostKeyType::Ed25519 => "ssh-ed25519",
        HostKeyType::Unknown => return None,
    })
}

/// Base64 with “=” padding (for a known_hosts line).
fn b64_padded(data: &[u8]) -> String {
    let mut s = b64(data);
    while s.len() % 4 != 0 {
        s.push('=');
    }
    s
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    s
}

/// Fingerprint of a server key as in OpenSSH: “SHA256:…”.
fn fingerprint(sess: &Session) -> String {
    sess.host_key_hash(HashType::Sha256).map(|h| format!("SHA256:{}", b64(h))).unwrap_or_default()
}

fn e(what: &str, err: ssh2::Error) -> String {
    if dead(&err) {
        return format!("SFTP: {what}: {}", NO_ANSWER.t());
    }
    format!("SFTP: {what}: {}", crate::errtext::ssh(&err))
}

/// A timeout or a broken connection (the server fell asleep, was turned off, disappeared from the network), not a
/// refusal of the server.
fn dead(err: &ssh2::Error) -> bool {
    // LIBSSH2_ERROR_SOCKET_SEND −7, TIMEOUT −9, SOCKET_DISCONNECT −13, SOCKET_TIMEOUT −30, SOCKET_RECV −43
    matches!(err.code(), ssh2::ErrorCode::Session(-7 | -9 | -13 | -30 | -43))
}

const NO_ANSWER: crate::i18n::TextKey = k!("сервер не відповідає — з'єднання обірвалося (комп'ютер заснув чи зник з мережі?)");

/// An error of reading/writing a file on the server.
fn io_msg(x: &std::io::Error) -> String {
    if x.kind() == std::io::ErrorKind::TimedOut || x.to_string().contains("Timed out") || x.to_string().contains("socket") {
        return NO_ANSWER.t().to_string();
    }
    crate::errtext::io(x)
}

/// How long to wait for the server's answer at every step.
const WAIT_MS: u32 = 15_000;

/// A copy of the connection's socket: when an operation fails, the connection is broken at once. Otherwise closing
/// the file, the SFTP subsystem and the session would each wait another timeout for a dead server (≈ 80 s instead of
/// 15).
struct Cut(Option<TcpStream>);

impl Cut {
    fn on<T>(&self, r: Result<T, String>) -> Result<T, String> {
        if r.is_err() {
            if let Some(t) = &self.0 {
                let _ = t.shutdown(std::net::Shutdown::Both);
            }
        }
        r
    }
}

/// TCP + handshake (without checking the key and signing in).
fn handshake(site: &Site) -> Result<(Session, Cut), String> {
    let addr = (site.host.as_str(), site.port)
        .to_socket_addrs()
        .map_err(|_| crate::i18n::t("SFTP: сервер не знайдено").to_string())?
        .next()
        .ok_or(crate::i18n::t("SFTP: сервер не знайдено"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(15)).map_err(|e| crate::tr!("SFTP: не вдалося з'єднатися: {}", crate::model::io_err(&e)))?;
    let cut = Cut(tcp.try_clone().ok());
    let mut sess = Session::new().map_err(|x| e(crate::i18n::t("сесія"), x))?;
    sess.set_tcp_stream(tcp);
    sess.set_timeout(WAIT_MS);
    let r = sess.handshake().map_err(|x| {
        // about algorithms — only when the server answered but no agreement was reached
        if dead(&x) {
            e(crate::i18n::t("рукостискання"), x)
        } else {
            e(crate::i18n::t("рукостискання (сервер може вимагати алгоритми, яких немає в Windows CNG)"), x)
        }
    });
    cut.on(r)?;
    Ok((sess, cut))
}

/// Check the server key against known_hosts.
fn check_host(sess: &Session, site: &Site) -> Result<(), String> {
    let (key, _) = sess.host_key().ok_or(crate::i18n::t("SFTP: сервер не надав ключа"))?;
    let kh = load_known(sess)?;
    match kh.check_port(&site.host, site.port, key) {
        CheckResult::Match => Ok(()),
        CheckResult::NotFound => Err(format!("{HOSTKEY}{}|{}", site.base, fingerprint(sess))),
        CheckResult::Mismatch => Err(crate::tr!("SFTP: КЛЮЧ СЕРВЕРА {} ЗМІНИВСЯ (відбиток {}). Це може бути підміна сервера. Якщо ключ змінили навмисно — приберіть рядок сервера з файлу known_hosts у теці налаштувань «Теки».", site.host, fingerprint(sess))),
        CheckResult::Failure => Err(crate::i18n::t("SFTP: не вдалося перевірити ключ сервера").into()),
    }
}

/// Add the server key to known_hosts if its fingerprint matches the one shown to the user.
pub fn trust(site: &Site, shown_fp: &str) -> Result<(), String> {
    let (sess, _cut) = handshake(site)?;
    let fp = fingerprint(&sess);
    if fp != shown_fp {
        return Err(crate::tr!("SFTP: відбиток ключа змінився ({fp}) — сервер не додано", fp));
    }
    let (key, kind) = sess.host_key().ok_or(crate::i18n::t("SFTP: сервер не надав ключа"))?;
    let name = key_type_name(kind).ok_or(crate::i18n::t("SFTP: невідомий тип ключа сервера"))?;
    let line = format!("{} {} {}\n", host_entry(site), name, b64_padded(key));
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(known_hosts_path())
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|x| format!("known_hosts: {}", crate::model::io_err(&x)))?;
    Ok(())
}

/// A connection with the key checked and signed in; the password comes from `ftp::password`.
fn connect(site: &Site) -> Result<(Session, Sftp, Cut), String> {
    let (sess, cut) = handshake(site)?;
    let r = login(&sess, site);
    let sftp = cut.on(r)?;
    Ok((sess, sftp, cut))
}

fn login(sess: &Session, site: &Site) -> Result<Sftp, String> {
    check_host(sess, site)?;
    if sess.userauth_agent(&site.user).is_err() || !sess.authenticated() {
        let Some(pass) = crate::ftp::password(site) else { return Err(crate::ftp::NEED_PASSWORD.t().into()) };
        // a break while signing in is not a “wrong password”: do not forget the password
        if let Err(x) = sess.userauth_password(&site.user, &pass) {
            if dead(&x) {
                return Err(e(crate::i18n::t("вхід"), x));
            }
        }
        if !sess.authenticated() {
            crate::ftp::forget_password(&site.base);
            return Err(crate::ftp::NEED_PASSWORD.t().into());
        }
    }
    sess.sftp().map_err(|x| e(crate::i18n::t("підсистема SFTP"), x))
}

fn to_time(t: Option<u64>) -> Option<SystemTime> {
    t.filter(|&t| t > 0).map(|t| SystemTime::UNIX_EPOCH + Duration::from_secs(t))
}

/// A raw folder listing: (name, is it a folder, size, time).
fn list_raw(sftp: &Sftp, dir: &str) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    let v = sftp.readdir(Path::new(dir)).map_err(|x| e(&crate::tr!("тека «{dir}»", dir), x))?;
    Ok(v
        .into_iter()
        .filter_map(|(p, st)| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            (name != "." && name != "..").then(|| (name, st.is_dir(), st.size.unwrap_or(0), to_time(st.mtime)))
        })
        .collect())
}

pub fn list(site: &Site, dir: &str) -> Result<Vec<(String, bool, u64, Option<SystemTime>)>, String> {
    let (_s, sftp, cut) = connect(site)?;
    cut.on(list_raw(&sftp, dir))
}

fn child(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

fn get_tree(site: &Site, sftp: &Sftp, cut: &Cut, remote: &str, is_dir: bool, local: &Path) -> Result<(), String> {
    if is_dir {
        std::fs::create_dir_all(local).map_err(|x| crate::model::io_err(&x))?;
        let v = list_raw(sftp, remote)?;
        let here = crate::ftp::local_names(&v.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
        for ((name, d, _, _), here) in v.into_iter().zip(here) {
            get_tree(site, sftp, cut, &child(remote, &name), d, &local.join(here))?;
        }
        return Ok(());
    }
    // resuming: into a part, continuing from its end (see ftp::part_name)
    use std::io::Seek;
    let mut f = sftp.open(Path::new(remote)).map_err(|x| e(&crate::tr!("«{}»", remote), x))?;
    let st = f.stat().ok();
    let mtime = st.as_ref().and_then(|s| to_time(s.mtime));
    let size = st.and_then(|s| s.size);
    let (part, off) = crate::ftp::part_of(local, crate::ftp::part_id(&site.base, remote, size, mtime), size);
    if off > 0 {
        f.seek(std::io::SeekFrom::Start(off)).map_err(|x| format!("SFTP: {}", crate::tr!("«{}»: {}", remote, crate::errtext::io(&x))))?;
    }
    let mut o = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(off > 0)
        .truncate(off == 0)
        .open(&part)
        .map_err(|x| crate::tr!("«{}»: {}", part.display(), crate::model::io_err(&x)))?;
    // a break — cut the connection before closing the file (otherwise closing waits one more timeout)
    let got = off + cut.on(std::io::copy(&mut f, &mut o).map_err(|x| crate::tr!("SFTP: завантаження «{remote}» (обірвано — повторіть, продовжиться): {x}", remote, io_msg(&x))))?;
    drop(o);
    if size.is_some_and(|s| s != got) {
        return Err(crate::tr!("SFTP: завантаження «{remote}» неповне — повторіть, продовжиться", remote));
    }
    crate::ftp::finish_part(site, &part, local)?;
    let _ = crate::win::set_times(local, mtime, None);
    Ok(())
}

pub fn download(site: &Site, items: &[(String, bool)], dest: &Path) -> Result<Vec<PathBuf>, String> {
    let (_s, sftp, cut) = connect(site)?;
    let mut created = Vec::new();
    let names = crate::ftp::local_tops(&items.iter().map(|x| &x.0[..]).collect::<Vec<_>>());
    for ((remote, is_dir), name) in items.iter().zip(names) {
        let local = dest.join(name);
        if !local.exists() {
            created.push(local.clone());
        }
        get_tree(site, &sftp, &cut, remote, *is_dir, &local)?;
    }
    Ok(created)
}

fn put_tree(sftp: &Sftp, cut: &Cut, local: &Path, remote: &str) -> Result<(), String> {
    if local.is_dir() {
        let _ = sftp.mkdir(Path::new(remote), 0o755); // may already exist
        for en in crate::model::kids(local)? {
            put_tree(sftp, cut, &en.path(), &child(remote, &en.file_name().to_string_lossy()))?;
        }
        return Ok(());
    }
    // resuming: into a part on the server, continuing from its end, then renaming
    use std::io::Seek;
    let mut r = std::fs::File::open(local).map_err(|x| crate::tr!("«{}»: {}", local.display(), crate::model::io_err(&x)))?;
    let (part, total) = crate::ftp::part_there(local, remote)?;
    let have = sftp.stat(Path::new(&part)).ok().and_then(|s| s.size).unwrap_or(0);
    let off = crate::ftp::resume_offset(have, Some(total));
    let mut w = if off > 0 {
        let mut w = sftp
            .open_mode(Path::new(&part), ssh2::OpenFlags::WRITE, 0o644, ssh2::OpenType::File)
            .map_err(|x| e(&crate::tr!("«{}»", part), x))?;
        w.seek(std::io::SeekFrom::Start(off)).map_err(|x| format!("SFTP: {}", crate::tr!("«{}»: {}", part, crate::errtext::io(&x))))?;
        r.seek(std::io::SeekFrom::Start(off)).map_err(|x| crate::model::any_err(&x))?;
        w
    } else {
        sftp.create(Path::new(&part)).map_err(|x| e(&crate::tr!("«{}»", part), x))?
    };
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = r.read(&mut buf).map_err(|x| crate::model::any_err(&x))?;
        if n == 0 {
            break;
        }
        cut.on(w.write_all(&buf[..n]).map_err(|x| crate::tr!("SFTP: вивантаження «{remote}» (обірвано — повторіть, продовжиться): {x}", remote, io_msg(&x))))?;
    }
    drop(w);
    let _ = sftp.unlink(Path::new(remote)); // an old file with the same name (there may be none)
    sftp.rename(Path::new(&part), Path::new(remote), None).map_err(|x| e(&crate::tr!("перейменування «{part}»", part), x))
}

pub fn upload(site: &Site, files: &[PathBuf], dir: &str) -> Result<(), String> {
    let (_s, sftp, cut) = connect(site)?;
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        put_tree(&sftp, &cut, f, &child(dir, &name))?;
    }
    Ok(())
}

fn del_tree(sftp: &Sftp, remote: &str, is_dir: bool) -> Result<(), String> {
    if is_dir {
        for (name, d, _, _) in list_raw(sftp, remote)? {
            del_tree(sftp, &child(remote, &name), d)?;
        }
        sftp.rmdir(Path::new(remote)).map_err(|x| e(&crate::tr!("видалення теки «{remote}»", remote), x))
    } else {
        sftp.unlink(Path::new(remote)).map_err(|x| e(&crate::tr!("видалення «{remote}»", remote), x))
    }
}

pub fn delete(site: &Site, items: &[(String, bool)]) -> Result<(), String> {
    let (_s, sftp, cut) = connect(site)?;
    for (r, d) in items {
        cut.on(del_tree(&sftp, r, *d))?;
    }
    Ok(())
}

pub fn mkdir(site: &Site, path: &str) -> Result<(), String> {
    let (_s, sftp, cut) = connect(site)?;
    cut.on(sftp.mkdir(Path::new(path), 0o755).map_err(|x| e(crate::i18n::t("нова тека"), x)))
}

pub fn rename(site: &Site, from: &str, to: &str) -> Result<(), String> {
    let (_s, sftp, cut) = connect(site)?;
    cut.on(sftp.rename(Path::new(from), Path::new(to), None).map_err(|x| e(crate::i18n::t("перейменування"), x)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg");
        assert_eq!(b64(b"fo"), "Zm8");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64_padded(b"fo"), "Zm8=");
    }

    /// A network check (by hand: `cargo test sftp -- --include-ignored`): the public test.rebex.net (read-only);
    /// writing — with `TEKA_SFTP_LOCAL=sftp://test:pw@127.0.0.1:2222` and a local test server.
    #[test]
    #[ignore]
    fn live() {
        let (site, _, _) = crate::ftp::parse("sftp://demo@test.rebex.net").unwrap();
        crate::ftp::remember_password(&site.base, "password", false);
        let fp = match list(&site, "/") {
            Err(e) if e.starts_with(HOSTKEY) => e.rsplit('|').next().unwrap().to_string(),
            Ok(_) => String::new(), // already in known_hosts
            Err(e) => panic!("{e}"),
        };
        if !fp.is_empty() {
            assert!(fp.starts_with("SHA256:"), "{fp}");
            assert!(trust(&site, "SHA256:невірний").is_err());
            trust(&site, &fp).unwrap();
        }
        let v = list(&site, "/").unwrap();
        assert!(v.iter().any(|x| x.0 == "readme.txt" && !x.1), "{v:?}");
        let tmp = std::env::temp_dir().join(format!("teka-sftp-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        download(&site, &[("/readme.txt".into(), false), ("/pub".into(), true)], &tmp).unwrap();
        assert!(std::fs::metadata(tmp.join("readme.txt")).unwrap().len() > 100);
        assert!(tmp.join("pub").is_dir());
        // wrong password
        crate::ftp::remember_password(&site.base, "wrong", false);
        assert_eq!(list(&site, "/").err().as_deref(), Some(crate::ftp::NEED_PASSWORD.t()));
        if let Ok(url) = std::env::var("TEKA_SFTP_LOCAL") {
            let (site, _, pw) = crate::ftp::parse(&url).unwrap();
            crate::ftp::remember_password(&site.base, &pw.unwrap(), false);
            if let Err(e) = list(&site, "/") {
                let fp = e.strip_prefix(HOSTKEY).expect(&e).rsplit('|').next().unwrap().to_string();
                trust(&site, &fp).unwrap();
            }
            let src = tmp.join("up");
            std::fs::create_dir_all(src.join("тека")).unwrap();
            std::fs::write(src.join("тека").join("файл.txt"), "привіт").unwrap();
            mkdir(&site, "/box").unwrap();
            upload(&site, &[src.clone()], "/box").unwrap();
            let names: Vec<String> = list(&site, "/box/up/тека").unwrap().into_iter().map(|x| x.0).collect();
            assert_eq!(names, vec!["файл.txt"]);
            rename(&site, "/box/up/тека/файл.txt", "/box/up/тека/новий.txt").unwrap();
            let back = tmp.join("back");
            std::fs::create_dir_all(&back).unwrap();
            download(&site, &[("/box/up".into(), true)], &back).unwrap();
            assert_eq!(std::fs::read_to_string(back.join("up").join("тека").join("новий.txt")).unwrap(), "привіт");
            // resuming: a broken download (the first part is there) and upload
            let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
            let half = tmp.join("half");
            std::fs::create_dir_all(&half).unwrap();
            std::fs::write(half.join("big.bin"), &big).unwrap();
            let there = half.join(crate::ftp::part_there(&half.join("big.bin"), "big.bin").unwrap().0);
            std::fs::write(&there, &big[..100_000]).unwrap();
            upload(&site, &[there], "/box").unwrap(); // the server has the first part (100,000)
            upload(&site, &[half.join("big.bin")], "/box").unwrap(); // continues from 100,000
            let dl = tmp.join("dl");
            std::fs::create_dir_all(&dl).unwrap();
            let on = list(&site, "/box").unwrap().into_iter().find(|x| x.0 == "big.bin").unwrap();
            let (part, _) = crate::ftp::part_of(&dl.join("big.bin"), crate::ftp::part_id(&site.base, "/box/big.bin", Some(on.2), on.3), None);
            std::fs::write(&part, &big[..120_000]).unwrap();
            download(&site, &[("/box/big.bin".into(), false)], &dl).unwrap();
            assert_eq!(std::fs::read(dl.join("big.bin")).unwrap(), big);
            assert!(!part.exists());
            assert!(!list(&site, "/box").unwrap().iter().any(|x| x.0.ends_with(".teka-part")));
            delete(&site, &[("/box".into(), true)]).unwrap();
            assert!(!list(&site, "/").unwrap().iter().any(|x| x.0 == "box"));
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// The server goes silent in the middle of a transfer (the computer fell asleep, the lid was closed): the
    /// connection is not closed, packets simply stop coming. The error must come in a few tens of seconds, not in
    /// several minutes. By hand: `minisftp.py` (2222) + `blackhole.py` (2223, the file “freeze” next to it means
    /// “fall asleep”), a big `big.bin` in the root of the server; `TEKA_SFTP_STALL=sftp://test:pw@127.0.0.1:2223
    /// TEKA_SFTP_FREEZE=<path to freeze> cargo test sftp::tests::stall -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn stall() {
        let url = std::env::var("TEKA_SFTP_STALL").expect("TEKA_SFTP_STALL");
        let freeze = PathBuf::from(std::env::var("TEKA_SFTP_FREEZE").expect("TEKA_SFTP_FREEZE"));
        let slow = PathBuf::from(format!("{}slow", freeze.display()));
        let _ = std::fs::remove_file(&freeze);
        std::fs::write(&slow, "").unwrap();
        let (site, _, pw) = crate::ftp::parse(&url).unwrap();
        crate::ftp::remember_password(&site.base, &pw.unwrap(), false);
        if let Err(e) = list(&site, "/") {
            let fp = e.strip_prefix(HOSTKEY).expect(&e).rsplit('|').next().unwrap().to_string();
            trust(&site, &fp).unwrap();
        }
        let tmp = std::env::temp_dir().join(format!("teka-stall-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f2 = freeze.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            std::fs::write(&f2, "").unwrap();
        });
        let t = std::time::Instant::now();
        let r = download(&site, &[("/big.bin".into(), false)], &tmp);
        let d1 = t.elapsed();
        println!("завантаження: {:?} за {d1:?}", r.as_ref().err());
        let t = std::time::Instant::now();
        let r2 = list(&site, "/");
        println!("перелік: {:?} за {:?}", r2.as_ref().err(), t.elapsed());
        let _ = std::fs::remove_file(&freeze);
        let _ = std::fs::remove_file(&slow);
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(r.is_err() && r2.is_err());
        assert!(r.unwrap_err().contains(NO_ANSWER.t()));
        assert!(d1 < Duration::from_secs(30), "обрив розпізнано лише за {d1:?}");
    }
}
