//! Changes of files asked for by an assistant (0.52): what may be asked for at all. The request comes through the pipe of
//! `remote.rs`, is checked here in the thread of that client, and is then shown to the user (`app/asks.rs`).
//!
//! The assistant reads names and texts written by strangers and may be talked into anything, so the limits do not depend on
//! it: only drives of this PC, nothing is replaced, nothing is deleted for good, and the places through which it could widen
//! its own rights (Teka's settings, Windows, programs, autostart) are closed even when questions are turned off.

use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

pub const MAX_PATHS: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    MakeDir(PathBuf),
    /// The path and the new name.
    Rename(PathBuf, String),
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Recycle(Vec<PathBuf>),
}

/// A path as text → a plain full path. Everything by which the same file can be named in another way is refused.
fn plain(s: &str) -> Result<PathBuf, String> {
    let s = s.trim().replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err(format!("Not allowed: {s}. Give a full path with a drive letter; network addresses are not allowed."));
    }
    let rest = s[3..].trim_end_matches('\\');
    if rest.is_empty() {
        return Err(format!("Not allowed: {s} is a whole drive."));
    }
    for part in rest.split('\\') {
        good_name(part).map_err(|e| format!("Not allowed: {s} ({e})."))?;
    }
    Ok(PathBuf::from(format!("{}\\{rest}", &s[..2])))
}

/// A name that Windows takes literally: no streams (`a:b`), patterns, devices, and no dot or space at the end, which it
/// drops (`teka.json.` is `teka.json`).
fn good_name(n: &str) -> Result<(), &'static str> {
    let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    if n.is_empty() || n == "." || n == ".." {
        Err("an empty or relative part")
    } else if n.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        Err("a character that a name cannot have")
    } else if n.ends_with(['.', ' ']) || n.starts_with(' ') {
        Err("a dot or a space at the end")
    } else if device {
        Err("a name of a device")
    } else {
        Ok(())
    }
}

/// Places closed for assistants.
fn closed() -> Vec<PathBuf> {
    let env = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let mut v: Vec<PathBuf> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"].iter().filter_map(|n| env(n)).collect();
    v.extend(env("APPDATA").map(|a| a.join(r"Microsoft\Windows\Start Menu")));
    let exe = std::env::current_exe().unwrap_or_default();
    let (data, home) = (crate::config::data_dir(), exe.parent().map(Path::to_path_buf).unwrap_or_default());
    // a portable Teka may lie in a folder with other files: there only its own ones are closed
    if data == home {
        v.extend(crate::install::DATA.iter().chain(&["lang", "Backups"]).map(|n| data.join(n)));
    } else {
        v.push(data);
    }
    v.push(exe);
    v
}

fn low(p: &Path) -> String {
    let s = p.to_string_lossy().to_lowercase();
    s.strip_prefix(r"\\?\").unwrap_or(&s).trim_end_matches('\\').to_string()
}

fn inside(p: &str, dir: &str) -> bool {
    p == dir || p.strip_prefix(dir).is_some_and(|r| r.starts_with('\\'))
}

/// `whole` — the thing itself is changed or taken along: then nothing closed may lie inside it either.
fn allowed(p: &Path, whole: bool, closed: &[PathBuf]) -> Result<(), String> {
    let no = || Err(format!("Not allowed: {} belongs to Windows, to programs or to Teka itself.", p.display()));
    // the same place by its real names too: links, short names (`PROGRA~1`), substituted drives
    let mut names = vec![low(p)];
    if let (Some(d), Some(n)) = (p.parent().and_then(|d| std::fs::canonicalize(d).ok()), p.file_name()) {
        names.push(low(&d.join(n)));
    }
    names.extend(std::fs::canonicalize(p).ok().map(|c| low(&c)));
    for c in closed {
        for c in [Some(low(c)), std::fs::canonicalize(c).ok().map(|c| low(&c))].into_iter().flatten().filter(|c| c.len() > 3) {
            if names.iter().any(|n| inside(n, &c) || (whole && inside(&c, n))) {
                return no();
            }
        }
    }
    let top = p.components().filter(|c| matches!(c, Component::Normal(_))).count() == 1;
    if names.iter().any(|n| n.get(2..).is_some_and(|r| inside(r, r"\$recycle.bin") || inside(r, r"\system volume information"))) || (whole && top && low(p).ends_with(r"\users")) {
        return no();
    }
    Ok(())
}

/// Whether this place belongs to Windows, to programs or to Teka (also for erasing, `erase`).
pub fn is_closed(p: &Path) -> bool {
    allowed(p, true, &closed()).is_err()
}

fn there(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// The request of an assistant → a change that may be offered to the user.
pub fn check(b: &Value) -> Result<Change, String> {
    check_with(b, &closed())
}

/// The same check right before the change is made: the user may have thought for a minute, and the queue may have been busy.
/// Without it a file that appeared meanwhile would be replaced.
pub fn again(c: &Change) -> Result<(), String> {
    again_with(c, &closed())
}

fn again_with(c: &Change, closed: &[PathBuf]) -> Result<(), String> {
    let b = match c {
        Change::MakeDir(p) => json!({"op": "make_dir", "path": p}),
        Change::Rename(p, n) => json!({"op": "rename", "path": p, "new_name": n}),
        Change::Copy(v, d) => json!({"op": "copy", "paths": v, "to": d}),
        Change::Move(v, d) => json!({"op": "move", "paths": v, "to": d}),
        Change::Recycle(v) => json!({"op": "recycle", "paths": v}),
    };
    check_with(&b, closed).map(|_| ())
}

fn check_with(b: &Value, closed: &[PathBuf]) -> Result<Change, String> {
    let one = |k: &str| b[k].as_str().ok_or(format!("“{k}” is missing.")).and_then(plain);
    let many = || -> Result<Vec<PathBuf>, String> {
        let a = b["paths"].as_array().filter(|a| !a.is_empty()).ok_or("“paths” is missing.")?;
        if a.len() > MAX_PATHS {
            return Err(format!("At most {MAX_PATHS} paths at once."));
        }
        let mut v: Vec<PathBuf> = Vec::new();
        for p in a {
            let p = plain(p.as_str().unwrap_or(""))?;
            allowed(&p, true, closed)?;
            if !there(&p) {
                return Err(format!("Not found: {}", p.display()));
            }
            if v.iter().any(|x| inside(&low(&p), &low(x)) || inside(&low(x), &low(&p))) {
                return Err(format!("Given twice: {}", p.display()));
            }
            v.push(p);
        }
        Ok(v)
    };
    let target = |v: &[PathBuf]| -> Result<PathBuf, String> {
        // the root of a drive is a good destination
        let raw = b["to"].as_str().unwrap_or("").trim().replace('/', "\\");
        let root = raw.len() <= 3 && raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':' && raw[2..].chars().all(|c| c == '\\');
        let d = if root { PathBuf::from(format!("{}\\", &raw[..2])) } else { one("to")? };
        if !d.is_dir() {
            return Err(format!("There is no such folder: {}", d.display()));
        }
        let real = std::fs::canonicalize(&d).map(|r| low(&r)).unwrap_or_default();
        let mut names = std::collections::HashSet::new();
        for p in v {
            let n = p.file_name().unwrap_or_default();
            allowed(&d.join(n), false, closed)?;
            let same = |x: &str| inside(&low(&d), x) || inside(&real, x);
            if p.is_dir() && (same(&low(p)) || std::fs::canonicalize(p).is_ok_and(|c| same(&low(&c)))) {
                return Err(format!("A folder cannot go into itself: {}", p.display()));
            }
            if there(&d.join(n)) || !names.insert(n.to_string_lossy().to_lowercase()) {
                return Err(format!("Nothing is replaced: {} already exists.", d.join(n).display()));
            }
        }
        Ok(d)
    };
    match b["op"].as_str() {
        Some("make_dir") => {
            let p = one("path")?;
            allowed(&p, false, closed)?;
            if there(&p) {
                return Err(format!("Already exists: {}", p.display()));
            }
            if !p.parent().is_some_and(Path::is_dir) {
                return Err(format!("There is no such folder: {}", p.parent().unwrap_or(&p).display()));
            }
            Ok(Change::MakeDir(p))
        }
        Some("rename") => {
            let p = one("path")?;
            let n = b["new_name"].as_str().unwrap_or("").trim().to_string();
            good_name(&n).map_err(|e| format!("Not a good name: {e}."))?;
            allowed(&p, true, closed)?;
            let new = p.with_file_name(&n);
            allowed(&new, false, closed)?;
            if !there(&p) {
                return Err(format!("Not found: {}", p.display()));
            }
            // another case of the same name is the same file
            if there(&new) && low(&new) != low(&p) {
                return Err(format!("Nothing is replaced: {} already exists.", new.display()));
            }
            Ok(Change::Rename(p, n))
        }
        Some("copy") => many().and_then(|v| target(&v).map(|d| Change::Copy(v, d))),
        Some("move") => many().and_then(|v| target(&v).map(|d| Change::Move(v, d))),
        Some("recycle") => many().map(Change::Recycle),
        _ => Err("Unknown operation.".into()),
    }
}

/// A name for the question: without characters that turn the text round or hide a part of it.
pub fn shown(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF) { '\u{FFFD}' } else { c }).collect()
}

/// The answer for the assistant.
pub fn answer(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({"ok": true, "result": "done"}),
        Err(e) => json!({"refused": e}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("teka-change-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for s in ["a/sub", "b", "secret/in"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        for f in ["a/1.txt", "a/2.txt", "b/2.txt", "secret/teka.json"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        d
    }

    #[test]
    fn paths_that_are_not_plain() {
        for bad in ["", "a.txt", r"\\server\x\y", "//server/x", r"\\?\C:\x", r"\\.\C:\x", "C:", "C:\\", "C:x", r"C:\a\..\b", r"C:\a\.\b", r"C:\a:stream", r"C:\a\b.", "C:\\a\\b \\c", r"C:\a*", r"C:\x\nul", r"C:\x\COM1.txt", "C:\\a\u{7}b", r"C:\a\\b"] {
            assert!(plain(bad).is_err(), "{bad:?}");
        }
        assert_eq!(plain(r"C:/Фото/a b.jpg").unwrap(), PathBuf::from(r"C:\Фото\a b.jpg"));
        assert_eq!(plain("D:\\x\\").unwrap(), PathBuf::from(r"D:\x"));
    }

    #[test]
    fn closed_places() {
        let d = temp("closed");
        let c = [d.join("secret")];
        let p = |s: &str| d.join(s).to_string_lossy().into_owned();
        let no = |v: Value| assert!(check_with(&v, &c).is_err_and(|e| e.starts_with("Not allowed")), "{v}");
        no(json!({"op": "recycle", "paths": [p("secret")]}));
        no(json!({"op": "recycle", "paths": [p("secret/teka.json")]}));
        no(json!({"op": "move", "paths": [p("a/1.txt")], "to": p("secret")}));
        no(json!({"op": "copy", "paths": [p("secret/teka.json")], "to": p("b")}));
        no(json!({"op": "rename", "path": p("secret/in"), "new_name": "x"}));
        no(json!({"op": "make_dir", "path": p("secret/new")}));
        // not with the folder around it either, not in capitals
        no(json!({"op": "move", "paths": [d.to_string_lossy()], "to": "C:\\"}));
        no(json!({"op": "recycle", "paths": [p("SECRET/Teka.JSON")]}));
        // through a junction
        let j = d.join("door");
        // a release test has no console of its own: without the flag a black window flashed
        use std::os::windows::process::CommandExt;
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&j).arg(d.join("secret")).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success());
        assert!(ok);
        no(json!({"op": "copy", "paths": [p("a/1.txt")], "to": p("door")}));
        no(json!({"op": "recycle", "paths": [p("door/teka.json")]}));
        no(json!({"op": "make_dir", "path": p("door/new")}));
        let _ = std::fs::remove_dir(&j);
        let _ = std::fs::remove_dir_all(d);
        // the real list: Windows, programs, autostart and Teka's own files
        let real = closed();
        for s in [r"C:\Windows\System32\drivers\etc\hosts", r"C:\Windows", r"C:\Program Files\x", r"C:\PROGRA~1\x", r"C:\Users", r"C:\$Recycle.Bin\x"] {
            // short names may be turned off on a drive
            if s.contains('~') && !Path::new(r"C:\PROGRA~1").exists() {
                continue;
            }
            assert!(check_with(&json!({"op": "recycle", "paths": [s]}), &real).is_err_and(|e| e.starts_with("Not allowed")), "{s}");
        }
        for f in [crate::config::path(), std::env::current_exe().unwrap(), PathBuf::from(std::env::var("APPDATA").unwrap()).join(r"Microsoft\Windows\Start Menu\Programs\Startup\x.lnk"), PathBuf::from(std::env::var("USERPROFILE").unwrap())] {
            assert!(allowed(&f, true, &real).is_err(), "{}", f.display());
        }
    }

    #[test]
    fn nothing_is_replaced() {
        let d = temp("replace");
        let p = |s: &str| d.join(s).to_string_lossy().into_owned();
        let c = |v: Value| check_with(&v, &[]);
        assert_eq!(c(json!({"op": "copy", "paths": [p("a/1.txt"), p("a/sub")], "to": p("b")})), Ok(Change::Copy(vec![d.join(r"a\1.txt"), d.join(r"a\sub")], d.join("b"))));
        let err = |v: Value, s: &str| assert!(c(v.clone()).is_err_and(|e| e.contains(s)), "{v}: {:?}", c(v.clone()));
        err(json!({"op": "copy", "paths": [p("a/2.txt")], "to": p("b")}), "Nothing is replaced");
        err(json!({"op": "move", "paths": [p("a/1.txt")], "to": p("a")}), "Nothing is replaced");
        err(json!({"op": "copy", "paths": [p("a/2.txt"), p("b/2.txt")], "to": p("secret")}), "Nothing is replaced");
        err(json!({"op": "move", "paths": [p("a")], "to": p("a/sub")}), "into itself");
        err(json!({"op": "recycle", "paths": [p("a"), p("a/1.txt")]}), "twice");
        err(json!({"op": "recycle", "paths": [p("nothing")]}), "Not found");
        err(json!({"op": "recycle", "paths": []}), "missing");
        err(json!({"op": "copy", "paths": [p("a/1.txt")], "to": p("nowhere")}), "no such folder");
        err(json!({"op": "rename", "path": p("a/1.txt"), "new_name": "2.txt"}), "Nothing is replaced");
        err(json!({"op": "rename", "path": p("a/1.txt"), "new_name": r"..\x.txt"}), "Not a good name");
        err(json!({"op": "delete", "paths": [p("a/1.txt")]}), "Unknown");
        assert_eq!(c(json!({"op": "rename", "path": p("a/1.txt"), "new_name": "1.TXT"})), Ok(Change::Rename(d.join(r"a\1.txt"), "1.TXT".into())));
        assert_eq!(c(json!({"op": "make_dir", "path": p("a/нова")})), Ok(Change::MakeDir(d.join(r"a\нова"))));
        err(json!({"op": "make_dir", "path": p("a/x/y")}), "no such folder");
        // something appeared while the user was thinking
        let r = c(json!({"op": "rename", "path": p("a/1.txt"), "new_name": "late.txt"})).unwrap();
        let m = c(json!({"op": "move", "paths": [p("a/1.txt")], "to": p("b")})).unwrap();
        assert!(again_with(&r, &[]).is_ok() && again_with(&m, &[]).is_ok());
        std::fs::write(d.join("a/late.txt"), "x").unwrap();
        std::fs::write(d.join("b/1.txt"), "x").unwrap();
        assert!(again_with(&r, &[]).is_err() && again_with(&m, &[]).is_err());
        let _ = std::fs::remove_dir_all(d);
        assert_eq!(shown("a\u{202E}gpj.exe\n"), "a\u{FFFD}gpj.exe\u{FFFD}");
    }
}
