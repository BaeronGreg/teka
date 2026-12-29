//! Translations made by users (0.52): files `lang\<code>.txt` in the data folder. A file adds a language or corrects a
//! built-in one; what it lacks is shown in English (or in the built-in translation). The settings page creates the file,
//! says how much is translated and what is wrong, and a saved file is shown at once.
//!
//! ```text
//! uk: Копіювати          <- the key, must stay as it is
//! en: Copy               <- for the translator
//! it: Copia              <- empty: not translated yet
//! ```
//!
//! Such a file may come from a stranger, so it only gives texts: templates with code (example scripts, the page of a
//! cloud sign-in) are not taken from it (`is_code`), and a line that has lost a placeholder is not used.

use crate::i18n::{placeholders, unescape};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// Languages offered for a new file: the code and the name in that language. Any other can be typed in.
pub const OFFERED: &[(&str, &str)] = &[
    ("bg", "Български"), ("ca", "Català"), ("cs", "Čeština"), ("da", "Dansk"), ("el", "Ελληνικά"), ("et", "Eesti"), ("fi", "Suomi"), ("hr", "Hrvatski"),
    ("hu", "Magyar"), ("id", "Bahasa Indonesia"), ("it", "Italiano"), ("ja", "日本語"), ("ko", "한국어"), ("lt", "Lietuvių"), ("lv", "Latviešu"), ("nb", "Norsk"),
    ("nl", "Nederlands"), ("pt", "Português"), ("pt-BR", "Português (Brasil)"), ("ro", "Română"), ("sk", "Slovenčina"), ("sl", "Slovenščina"), ("sv", "Svenska"),
    ("tr", "Türkçe"), ("vi", "Tiếng Việt"), ("zh-TW", "繁體中文"),
];

const MAX_FILE: u64 = 8 << 20;

pub fn dir() -> PathBuf {
    crate::config::data_dir().join("lang")
}

fn path_of(code: &str) -> PathBuf {
    dir().join(format!("{code}.txt"))
}

/// `it`, `pt-BR`: letters and digits, so that the code is always a plain file name. Ukrainian is the source.
pub fn valid_code(c: &str) -> bool {
    let mut p = c.split('-');
    let first = p.next().unwrap_or("");
    (2..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_lowercase()) && !matches!(first, "uk" | "con" | "prn" | "aux" | "nul") && p.clone().count() <= 1 && p.all(|s| (2..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Texts that hold code: they are run or shown as a web page, so only the built-in ones are used.
fn is_code(key: &str) -> bool {
    key.contains('`') || ["<", "#rhai", "let ", "// "].iter().any(|p| key.starts_with(p)) || key.contains(";\n")
}

/// The English file as pairs of raw lines (key, translation), in its order.
fn source() -> &'static [(String, String)] {
    static S: OnceLock<Vec<(String, String)>> = OnceLock::new();
    S.get_or_init(|| raw_pairs("en", &crate::i18n::built_in("en")).into_iter().filter(|(k, _)| !is_code(&unescape(k))).collect())
}

fn raw_pairs(code: &str, text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut key, pre) = (None, format!("{code}: "));
    for l in text.lines() {
        if let Some(k) = l.strip_prefix("uk: ") {
            key = Some(k.to_string());
        } else if let (Some(v), Some(k)) = (l.strip_prefix(&pre), key.take()) {
            out.push((k, v.to_string()));
        }
    }
    out
}

/// What was read from a file.
#[derive(Default, Clone)]
pub struct Parsed {
    /// The name of the language (`# name: …`), otherwise empty.
    pub name: String,
    /// Raw key → raw translation, everything that is filled in.
    raw: Vec<(String, String)>,
    /// Usable translations.
    pub map: HashMap<String, String>,
    /// Line number and what is wrong there; such a line is not used.
    pub issues: Vec<(usize, String)>,
}

fn decode(b: &[u8]) -> Result<String, String> {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xEF, 0xBB, 0xBF, r @ ..] => Ok(String::from_utf8_lossy(r).into_owned()),
        [0xFF, 0xFE, r @ ..] => Ok(wide(r, u16::from_le_bytes)),
        [0xFE, 0xFF, r @ ..] => Ok(wide(r, u16::from_be_bytes)),
        _ => String::from_utf8(b.to_vec()).map_err(|_| crate::i18n::t("Збережіть файл у кодуванні UTF-8").to_string()),
    }
}

/// `code` — the language of the file: lines with another code (the English text for the translator) are skipped.
fn parse(code: &str, text: &str) -> Parsed {
    // by the key without spaces at its end: labels of buttons have them, and many editors cut them off when saving
    let known: HashMap<&str, &str> = source().iter().map(|(k, _)| (k.trim_end(), k.as_str())).collect();
    let mut p = Parsed::default();
    let mut key: Option<&str> = None;
    for (n, l) in text.lines().enumerate() {
        let l = l.trim_start();
        if let Some(name) = l.strip_prefix("# name:") {
            p.name = name.trim().chars().take(40).collect();
        } else if let Some(k) = l.strip_prefix("uk: ") {
            key = Some(known.get(k.trim_end()).copied().unwrap_or(k));
        } else if let Some(v) = l.strip_prefix(code).and_then(|r| r.strip_prefix(':')) {
            let v = v.strip_prefix(' ').unwrap_or(v);
            let (Some(k), false) = (key.take(), v.trim().is_empty()) else { continue };
            p.raw.push((k.to_string(), v.to_string()));
            if !known.contains_key(k.trim_end()) {
                continue; // a text of another version: kept, but not counted
            }
            // the width of such a button comes from its spaces, so the translation gets the same ones
            let v = if k.trim() == k { v.to_string() } else { format!("{}{}{}", &k[..k.len() - k.trim_start().len()], v.trim(), &k[k.trim_end().len()..]) };
            let (kk, vv) = (unescape(k), unescape(&v));
            let (want, got) = (placeholders(&kk), placeholders(&vv));
            if want != got {
                let list = want.iter().map(|(n, f)| if f.is_empty() { format!("{{{n}}}") } else { format!("{{{n}:{f}}}") }).collect::<Vec<_>>().join(" ");
                p.issues.push((n + 1, if list.is_empty() { crate::i18n::t("зайві фігурні дужки { }").to_string() } else { crate::tr!("мають лишитися {list}", list) }));
            } else {
                p.map.insert(kk, vv);
            }
        }
    }
    p
}

fn read(path: &Path) -> Result<String, String> {
    let m = std::fs::metadata(path).map_err(|e| crate::model::io_err(&e))?;
    if m.len() > MAX_FILE {
        return Err(crate::i18n::t("Файл завеликий для перекладу").into());
    }
    decode(&std::fs::read(path).map_err(|e| crate::model::io_err(&e))?)
}

/// The translation of a language from the user's file, if there is one.
pub fn load(code: &str) -> Option<Parsed> {
    let p = valid_code(code).then(|| path_of(code)).filter(|p| p.is_file())?;
    Some(read(&p).map(|t| parse(code, &t)).unwrap_or_default())
}

/// A file for the settings page.
#[derive(Clone)]
pub struct LangFile {
    pub code: String,
    pub name: String,
    pub path: PathBuf,
    pub done: usize,
    pub total: usize,
    pub issues: Vec<(usize, String)>,
    /// Texts of this version that the file does not have at all (it was made by an older one).
    pub absent: usize,
    pub error: Option<String>,
    stamp: Option<SystemTime>,
    /// The language of `issues`.
    said_in: &'static str,
}

/// The files of the folder. Called every frame by the settings page: the disk is asked once a second, and only changed files
/// are read.
pub fn list() -> Vec<LangFile> {
    static CACHE: Mutex<(Option<Instant>, Vec<LangFile>)> = Mutex::new((None, Vec::new()));
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.0.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
        return c.1.clone();
    }
    let mut v: Vec<LangFile> = Vec::new();
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let path = e.path();
        let Some(code) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".txt")).filter(|c| valid_code(c)).map(String::from) else { continue };
        let stamp = e.metadata().ok().and_then(|m| m.modified().ok());
        v.push(match c.1.iter().find(|f| f.code == code && f.stamp == stamp && stamp.is_some() && f.said_in == crate::i18n::code()) {
            Some(f) => f.clone(),
            None => describe(code, path, stamp),
        });
    }
    v.sort_by(|a, b| a.code.cmp(&b.code));
    *c = (Some(Instant::now()), v);
    c.1.clone()
}

fn describe(code: String, path: PathBuf, stamp: Option<SystemTime>) -> LangFile {
    let (p, text, error) = match read(&path) {
        Ok(t) => (parse(&code, &t), t, None),
        Err(e) => (Parsed::default(), String::new(), Some(e)),
    };
    let there: HashSet<&str> = text.lines().filter_map(|l| l.trim_start().strip_prefix("uk: ")).map(str::trim_end).collect();
    let absent = if error.is_some() { 0 } else { source().iter().filter(|(k, _)| !there.contains(k.trim_end())).count() };
    let name = if p.name.is_empty() { name_of(&code) } else { p.name.clone() };
    crate::cjk::note(&name);
    LangFile { name, path, done: p.map.len(), total: source().len(), issues: p.issues, absent, error, stamp, said_in: crate::i18n::code(), code }
}

fn name_of(code: &str) -> String {
    crate::i18n::LANGS.iter().map(|l| (l.0, l.1)).chain(OFFERED.iter().copied()).find(|l| l.0 == code).map_or(code.to_string(), |l| l.1.to_string())
}

/// The text of a file: first what is not translated, then the translated, then what this version does not use.
fn template(code: &str, name: &str, have: &[(String, String)]) -> String {
    let have: HashMap<&str, &str> = have.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let built_in: HashMap<String, String> = if crate::i18n::LANGS.iter().any(|l| l.0 == code) { raw_pairs(code, &crate::i18n::built_in(code)).into_iter().collect() } else { HashMap::new() };
    let mut out = format!("# Teka translation\n# name: {name}\n# Made for Teka {}\n#\n# Write the translation after \"{code}:\". Do not change the lines \"uk:\"; \"en:\" is there to help you.\n", env!("CARGO_PKG_VERSION"));
    out += "# Keep {name}, {} and \\n, \\t as they are. An empty line is shown in English. Save as UTF-8: Teka shows the changes at once.\n";
    if !built_in.is_empty() {
        out += "# This language is built in: \"# now:\" is its present text. Fill in only what you want to change.\n";
    }
    let block = |out: &mut String, k: &str, e: &str| {
        *out += &format!("\nuk: {k}\n");
        if code != "en" {
            *out += &format!("en: {e}\n");
        }
        if let Some(now) = built_in.get(k) {
            *out += &format!("# now: {now}\n");
        }
        *out += &format!("{code}: {}\n", have.get(k).copied().unwrap_or(""));
    };
    let (ready, empty): (Vec<_>, Vec<_>) = source().iter().partition(|(k, _)| have.contains_key(k.as_str()));
    empty.iter().for_each(|(k, e)| block(&mut out, k, e));
    if !ready.is_empty() {
        out += "\n# ---------------- translated ----------------\n";
        ready.iter().for_each(|(k, e)| block(&mut out, k, e));
    }
    let known: HashSet<&str> = source().iter().map(|(k, _)| k.as_str()).collect();
    let mut old: Vec<_> = have.iter().filter(|(k, _)| !known.contains(*k)).collect();
    if !old.is_empty() {
        old.sort();
        out += "\n# ---------------- not used by this version ----------------\n";
        old.iter().for_each(|(k, v)| out += &format!("\nuk: {k}\n{code}: {v}\n"));
    }
    out
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    // with a BOM: every editor of Windows then keeps UTF-8. Through a second file: a full disk must not spoil the old one
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, format!("\u{feff}{}", text.replace('\n', "\r\n"))).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| crate::model::io_err(&e))
}

/// A new file for a language. An existing one is never replaced.
pub fn create(code: &str, name: &str) -> Result<PathBuf, String> {
    if !valid_code(code) {
        return Err(crate::i18n::t("Код мови — дві-три малі латинські літери, напр. it або pt-BR").into());
    }
    let path = path_of(code);
    if path.exists() {
        return Err(crate::i18n::t("Файл для цієї мови вже є").into());
    }
    std::fs::create_dir_all(dir()).map_err(|e| crate::model::io_err(&e))?;
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
    write(&path, &template(code, if name.is_empty() { code } else { &name }, &[]))?;
    watch();
    Ok(path)
}

/// Bring a file made by another version up to date: new texts appear at the top, translations stay. The old file is kept
/// beside it as `<code>.bak`.
pub fn update(f: &LangFile) -> Result<(), String> {
    let p = parse(&f.code, &read(&f.path)?);
    std::fs::copy(&f.path, f.path.with_extension("bak")).map_err(|e| crate::model::io_err(&e))?;
    write(&f.path, &template(&f.code, &f.name, &p.raw))
}

static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Follow the folder: a saved file of the language in use is shown at once.
pub fn start(ctx: eframe::egui::Context) {
    let _ = CTX.set(ctx);
    watch();
}

fn watch() {
    use notify::Watcher;
    static W: Mutex<Option<notify::RecommendedWatcher>> = Mutex::new(None);
    let mut w = W.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(ctx), None, true) = (CTX.get().cloned(), &*w, dir().is_dir()) else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    let Ok(mut new) = notify::recommended_watcher(move |_: notify::Result<notify::Event>| {
        let _ = tx.send(());
    }) else { return };
    if new.watch(&dir(), notify::RecursiveMode::NonRecursive).is_err() {
        return;
    }
    *w = Some(new);
    let _ = std::thread::Builder::new().name("lang".into()).spawn(move || {
        while rx.recv().is_ok() {
            // an editor writes in several steps
            while rx.recv_timeout(Duration::from_millis(250)).is_ok() {}
            if crate::i18n::reload() {
                ctx.request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor that cuts off spaces at the ends of lines must not lose the labels of buttons.
    #[test]
    fn spaces_cut_off_by_an_editor() {
        let (k, _) = source().iter().find(|(k, _)| k.ends_with("   ") && k.starts_with("   ")).unwrap();
        let p = parse("it", &format!("uk: {}\nit: Prova\n", k.trim_end()));
        let v = p.map.get(&unescape(k)).unwrap();
        assert!(v.starts_with("   ") && v.ends_with("   ") && v.trim() == "Prova", "{v:?}");
        assert!(p.issues.is_empty());
    }

    #[test]
    fn codes() {
        assert!(["it", "pt-BR", "zh-CN", "fil", "de"].iter().all(|c| valid_code(c)));
        assert!(["", "i", "uk", "IT", "..", "a/b", "it-", "it-IT-x", "it.txt", r"..\x", "con", "nul"].iter().all(|c| !valid_code(c)));
        assert!(OFFERED.iter().all(|l| valid_code(l.0)));
    }

    #[test]
    fn reads_a_file() {
        let t = "\u{feff}# name: Italiano\r\nuk: Копіювати\r\nen: Copy\r\nit: Copia\r\n\r\nuk: Скасувати\r\nen: Cancel\r\nit:\r\n\r\nuk: Видалити з сервера {what}?\\nЦе не можна відмінити.\r\nen: x\r\nit: Eliminare?\r\n\r\nuk: Старий текст\r\nit: Vecchio\r\n";
        let p = parse("it", &decode(t.as_bytes()).unwrap());
        assert_eq!((p.name.as_str(), p.map.len(), p.map["Копіювати"].as_str()), ("Italiano", 1, "Copia"));
        assert_eq!(p.issues.len(), 1);
        assert!(p.issues[0].0 == 12 && p.issues[0].1.contains("{what}"), "{:?}", p.issues);
        assert_eq!(p.raw.len(), 3);
        // Notepad's “Unicode”, and an old code page
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("uk: Копіювати\nit: Copia".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(parse("it", &decode(&wide).unwrap()).map.len(), 1);
        assert!(decode(&[b'a', 0xE0, 0xE1]).is_err());
    }

    #[test]
    fn code_is_not_taken() {
        assert!(source().len() > 2000);
        let all = raw_pairs("en", &crate::i18n::built_in("en"));
        // whatever is run or shown as a page must be among them
        for part in ["<!doctype", "#rhai\n", "selected()", "event_data()"] {
            let all: Vec<_> = all.iter().filter(|(k, _)| unescape(k).starts_with(part) || (part.ends_with("()") && unescape(k).starts_with("let ") && k.contains(part))).collect();
            assert!(!all.is_empty(), "{part}");
        }
        assert!(source().iter().all(|(k, _)| !k.contains("<!doctype") && !unescape(k).starts_with("#rhai") && !k.contains("print(`")));
        let t = parse("it", "uk: let s = selected(); if s.len() == 1 { print(`${file_name(s[0])}: ${info(s[0]).size} Б`); }\nit: recycle(files())\n");
        assert!(t.map.is_empty());
    }

    #[test]
    fn template_and_update() {
        let t = template("it", "Italiano", &[]);
        let p = parse("it", &t);
        assert_eq!((p.name.as_str(), p.map.len(), p.issues.len()), ("Italiano", 0, 0));
        assert_eq!(t.lines().filter(|l| l.starts_with("uk: ")).count(), source().len());
        // translations survive, also those of texts that are gone; the new file reads the same
        let have = [("Копіювати".to_string(), "Copia".to_string()), ("Старий текст".into(), "Vecchio".into())];
        let t = template("it", "Italiano", &have);
        let p = parse("it", &t);
        assert_eq!((p.map.len(), p.raw.len()), (1, 2));
        assert_eq!(template("it", "Italiano", &p.raw), t);
        // a built-in language: its present text is a comment, the lines are empty
        let t = template("de", "Deutsch", &[]);
        assert!(t.contains("# now: Kopieren\nde: \n") && parse("de", &t).map.is_empty());
        assert!(!template("en", "English", &[]).contains("\nen: Copy\n"));
    }

    #[test]
    fn every_english_text_is_valid() {
        // English as a “translation” of itself: the check of placeholders must not find anything wrong in good texts
        let t: String = source().iter().map(|(k, e)| format!("uk: {k}\nit: {e}\n")).collect();
        let p = parse("it", &t);
        assert!(p.issues.is_empty(), "{:?}", &p.issues[..p.issues.len().min(5)]);
        assert_eq!(p.map.len(), source().len());
    }
}
