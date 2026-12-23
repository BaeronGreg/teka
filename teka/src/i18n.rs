//! Interface languages.
//!
//! The text in the code stays Ukrainian: it is also the translation key. `t("Копіювати")` returns the translation
//! for the chosen language, or the key itself if the language is Ukrainian or there is no translation yet. So
//! settings that remember items by their label (hidden menu items, menu icons, the order) do not depend on the
//! language: they still see the Ukrainian label, and only what is shown is translated.
//!
//! Translations are in `assets/lang/<code>.txt`, built into the exe. The format is pairs of lines:
//! ```text
//! uk: Копіювати
//! en: Copy
//! ```
//! Users add their own languages and corrections with files (`langfiles.rs`): `OWN` is asked before the built-in table.
//!
//! `\n`, `\t`, `\"` and `\\` in the lines are as in Rust strings. Empty lines and lines with `#` are skipped.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, RwLock};

macro_rules! packed {
    ($code:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $code, ".z"))
    };
}

/// Languages: the code, the name in that language, the built-in translations (compressed by `build.rs`; none for
/// Ukrainian).
pub const LANGS: &[(&str, &str, &[u8])] = &[
    ("uk", "Українська", &[]),
    ("en", "English", packed!("en")),
    ("pl", "Polski", packed!("pl")),
    ("de", "Deutsch", packed!("de")),
    ("es", "Español", packed!("es")),
    ("fr", "Français", packed!("fr")),
];

/// Number in `LANGS` (0 — Ukrainian).
static CUR: AtomicU8 = AtomicU8::new(0);
static TABLES: [OnceLock<HashMap<String, &'static str>>; LANGS.len()] = [const { OnceLock::new() }; LANGS.len()];

/// Translations of a language by its number in `LANGS`; only the languages in use are unpacked and parsed.
fn table(i: usize) -> &'static HashMap<String, &'static str> {
    TABLES[i].get_or_init(|| parse(LANGS[i].0, &unpack(LANGS[i].2)))
}

fn unpack(z: &[u8]) -> String {
    let mut s = String::new();
    let _ = std::io::Read::read_to_string(&mut flate2::read::DeflateDecoder::new(z), &mut s);
    s
}

/// Parse a translation file. The translation is “leaked” into `&'static str` on purpose: the table lives until the
/// end of the run.
fn parse(code: &str, src: &str) -> HashMap<String, &'static str> {
    let mut m = HashMap::new();
    let mut key: Option<String> = None;
    let pre = format!("{code}: ");
    for line in src.lines() {
        if let Some(k) = line.strip_prefix("uk: ") {
            key = Some(unescape(k));
        } else if let (Some(v), Some(k)) = (line.strip_prefix(pre.as_str()), key.take()) {
            let v: &'static str = Box::leak(unescape(v).into_boxed_str());
            m.insert(k, v);
        }
    }
    m
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// Number of the language in use.
fn cur() -> u8 {
    #[cfg(test)]
    if let Some(l) = ONLY_HERE.get() {
        return l;
    }
    CUR.load(Relaxed)
}

#[cfg(test)]
thread_local! {
    /// Another language for one test only: the tests run side by side and compare Ukrainian texts.
    static ONLY_HERE: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// The language of the user's file, if one is in use; the built-in language `CUR` stands behind it.
struct Own {
    code: &'static str,
    map: HashMap<String, &'static str>,
}

static OWN: RwLock<Option<Own>> = RwLock::new(None);
/// Whether `OWN` is there: without it `t` does not touch the lock.
static HAS_OWN: AtomicBool = AtomicBool::new(false);
/// The code asked for last (for `reload`).
static WANT: Mutex<String> = Mutex::new(String::new());

/// A text for the rest of the run. Each one is kept once: a translator saves the file again and again.
fn forever(s: &str) -> &'static str {
    static ALL: Mutex<Option<std::collections::HashSet<&'static str>>> = Mutex::new(None);
    let mut g = ALL.lock().unwrap();
    let all = g.get_or_insert_with(Default::default);
    if let Some(x) = all.get(s) {
        return x;
    }
    let x: &'static str = Box::leak(s.to_string().into_boxed_str());
    all.insert(x);
    x
}

/// The language code from the settings: empty — by the Windows language.
pub fn set(code: &str) {
    *WANT.lock().unwrap() = code.to_string();
    let code = if code.is_empty() { system_lang() } else { code };
    let own = crate::langfiles::load(code);
    // without a file of its own an unknown language is that of Windows; behind a file — English
    let known = LANGS.iter().position(|l| l.0 == code);
    let i = known.unwrap_or_else(|| if own.is_some() { 1 } else { LANGS.iter().position(|l| l.0 == system_lang()).unwrap_or(1) });
    let own = own.map(|p| {
        p.map.values().chain([&p.name]).for_each(|v| crate::cjk::note(v));
        Own { code: forever(code), map: p.map.iter().map(|(k, v)| (k.clone(), forever(v))).collect() }
    });
    HAS_OWN.store(own.is_some(), Relaxed);
    *OWN.write().unwrap() = own;
    CUR.store(i as u8, Relaxed);
}

/// Read the user's file again. false — it is not in use.
pub fn reload() -> bool {
    let code = WANT.lock().unwrap().clone();
    let had = HAS_OWN.load(Relaxed);
    set(&code);
    had || HAS_OWN.load(Relaxed)
}

/// The built-in translation as text.
pub fn built_in(code: &str) -> String {
    LANGS.iter().find(|l| l.0 == code).map_or(String::new(), |l| unpack(l.2))
}

fn fixed_by_test() -> bool {
    #[cfg(test)]
    return ONLY_HERE.get().is_some();
    #[cfg(not(test))]
    false
}

fn own_code() -> Option<&'static str> {
    if !HAS_OWN.load(Relaxed) || fixed_by_test() {
        return None;
    }
    OWN.read().unwrap().as_ref().map(|o| o.code)
}

/// Name of the program. Not `t("Тека")`: the ordinary word «тека» is translated (“Folder”, “Ordner”…).
pub fn app_name() -> &'static str {
    if is_uk() { "Тека" } else { "Teka" }
}

/// Whether the language is Ukrainian now.
pub fn is_uk() -> bool {
    cur() == 0
}

/// Code of the current language.
pub fn code() -> &'static str {
    own_code().unwrap_or(LANGS[cur() as usize].0)
}

/// Whether the decimal separator is a comma (all built-in languages except English).
pub fn decimal_comma() -> bool {
    !matches!(code().split('-').next().unwrap_or(""), "en" | "ja" | "zh" | "ko" | "th" | "he" | "hi" | "ga" | "ms" | "fil")
}

/// The Windows language (the primary language of the LANGID) if there is a translation for it; otherwise — English.
pub fn system_lang() -> &'static str {
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    match id & 0x3ff {
        0x22 => "uk",
        0x15 => "pl",
        0x07 => "de",
        0x0a => "es",
        0x0c => "fr",
        _ => "en",
    }
}

/// Whether Teka's interface language is the same as the Windows language (then names from Windows, such as the names
/// of file properties, can be shown as they are).
pub fn matches_windows() -> bool {
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    let win = match id & 0x3ff {
        0x09 => "en",
        _ => system_lang(),
    };
    // system_lang gives “en” for languages without a translation too — then Windows is not in English
    (win != "en" || id & 0x3ff == 0x09) && win == code()
}

/// Translation of a text (or the text itself).
pub fn t(s: &str) -> &str {
    let i = cur() as usize;
    if i == 0 {
        return s;
    }
    if HAS_OWN.load(Relaxed) && !fixed_by_test() {
        if let Some(v) = OWN.read().unwrap().as_ref().and_then(|o| o.map.get(s).copied()) {
            return v;
        }
    }
    table(i).get(s).copied().unwrap_or(s)
}

/// Fill a template with placeholders (as in `format!`) after the translation. The arguments go in the order in which
/// the placeholders appear in the Ukrainian template: every `{}` takes the next one, `{name}` — one per name (a
/// repeated name takes the same value). The translation must contain the same placeholders, the order may differ.
/// The precision `{:.1}` is supported; `{{` and `}}` are braces. Call it through `tr!`.
pub fn fmt(src: &str, args: &[&dyn std::fmt::Display]) -> String {
    // the Ukrainian markup: name → number of the argument, positional ones — in turn
    let mut names: Vec<(&str, usize)> = Vec::new();
    let mut pos: Vec<usize> = Vec::new();
    let mut next = 0;
    for (name, _) in holes(src) {
        if name.is_empty() {
            pos.push(next);
            next += 1;
        } else if !names.iter().any(|(n, _)| *n == name) {
            names.push((name, next));
            next += 1;
        }
    }
    let tr = t(src);
    let mut out = String::with_capacity(tr.len() + 16);
    let mut posi = pos.into_iter();
    let mut rest = tr;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        let Some(close) = tail.find('}').filter(|_| tail.starts_with('{')) else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
            continue;
        };
        let inner = &tail[1..close];
        let (name, spec) = inner.split_once(':').unwrap_or((inner, ""));
        let idx = if name.is_empty() { posi.next() } else { names.iter().find(|(n, _)| *n == name).map(|x| x.1) };
        match idx.and_then(|k| args.get(k)) {
            Some(a) => match spec.strip_prefix('.').and_then(|p| p.parse::<usize>().ok()) {
                Some(p) => out.push_str(&format!("{:.*}", p, a)),
                None => out.push_str(&a.to_string()),
            },
            None => out.push_str(&tail[..=close]),
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Placeholders of a template: (name, format); `{{`/`}}` are skipped.
fn holes(s: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        let tail = &rest[i..];
        if tail.starts_with("{{") {
            rest = &tail[2..];
            continue;
        }
        let Some(close) = tail.find('}') else { break };
        let inner = &tail[1..close];
        out.push(inner.split_once(':').unwrap_or((inner, "")));
        rest = &tail[close + 1..];
    }
    out
}

/// Placeholders of a text, sorted; braces of code examples do not count.
pub fn placeholders(s: &str) -> Vec<(String, String)> {
    let mut v: Vec<_> = holes(s).into_iter().filter(|(n, f)| !n.contains([' ', '(', '`', '"']) && !f.contains(' ')).map(|(n, f)| (n.to_string(), f.to_string())).collect();
    v.sort();
    v
}

/// One / a few / many: the Ukrainian forms are translation keys (each form is translated by the matching form of the
/// language: Polish has three as well, in the others “a few” = “many” = the plural).
pub fn plural_word<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    t(match plural_form(code(), n) {
        0 => one,
        1 => few,
        _ => many,
    })
}

/// Number form for a language: 0 — one, 1 — “a few”, 2 — “many”.
fn plural_form(code: &str, n: usize) -> u8 {
    let (d, h) = (n % 10, n % 100);
    let few = (2..=4).contains(&d) && !(12..=14).contains(&h);
    match code {
        "uk" if d == 1 && h != 11 => 0,
        "pl" | "cs" | "sk" if n == 1 => 0,
        "cs" | "sk" if (2..=4).contains(&n) => 1,
        "hr" | "sr" | "bs" | "be" if d == 1 && h != 11 => 0,
        "hr" | "sr" | "bs" | "be" if few => 1,
        "uk" | "pl" if few => 1,
        "uk" | "pl" => 2,
        "fr" if n <= 1 => 0,
        _ if n == 1 => 0,
        _ => 2,
    }
}

/// `t` as a macro for shorter writing in long expressions.
/// `tr!("Текст")` — a translation (`&str`); `tr!("Шаблон {} {name}", a, name)` — a translation with placeholders
/// (`String`), the arguments go in the order of the placeholders (see `fmt`).
#[macro_export]
macro_rules! tr {
    ($s:literal) => {
        $crate::i18n::t($s)
    };
    ($s:literal, $($a:expr),+ $(,)?) => {
        $crate::i18n::fmt($s, &[$(&$a as &dyn std::fmt::Display),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_lookup() {
        let m = parse("en", "# коментар\nuk: Копіювати\nen: Copy\n\nuk: Рядок\\nдругий\nen: Line\\nsecond\n");
        assert_eq!(m.get("Копіювати").copied(), Some("Copy"));
        assert_eq!(m.get("Рядок\nдругий").copied(), Some("Line\nsecond"));
    }

    #[test]
    fn fill_template() {
        // Ukrainian (without translation): positional, named, a repeated name, precision, braces
        assert_eq!(fmt("{} з {n} ({n}) {:.1} {{x}}", &[&3, &"a", &2.25]), "3 з a (a) 2.2 {x}");
        assert_eq!(holes("{a} {} {b:.2}"), vec![("a", ""), ("", ""), ("b", ".2")]);
    }

    #[test]
    fn plural_forms() {
        let f = |c, ns: &[usize]| ns.iter().map(|&n| plural_form(c, n)).collect::<Vec<_>>();
        assert_eq!(f("uk", &[1, 2, 5, 11, 21, 22, 25]), [0, 1, 2, 2, 0, 1, 2]);
        assert_eq!(f("pl", &[1, 2, 5, 12, 21, 22]), [0, 1, 2, 2, 2, 1]);
        assert_eq!(f("fr", &[0, 1, 2]), [0, 0, 2]);
        assert_eq!(f("de", &[0, 1, 2]), [2, 0, 2]);
    }

    /// Every language translates the same lines as English, with the same placeholders.
    #[test]
    fn languages_match_english() {
        let en = parse("en", &unpack(LANGS[1].2));
        for l in &LANGS[2..] {
            let m = parse(l.0, &unpack(l.2));
            let mut bad: Vec<String> = en.keys().filter(|k| !m.contains_key(*k)).map(|k| format!("немає: {k}")).collect();
            for (k, v) in &m {
                if placeholders(k) != placeholders(v) {
                    bad.push(format!("підстановки: {k} → {v}"));
                }
            }
            bad.sort();
            assert!(bad.is_empty(), "{} ({}):
{}", l.0, bad.len(), bad.join("
"));
        }
    }

    /// Every string wrapped in `t("…")`/`tr!("…")` in the code has an English translation.
    /// Names from tables are not seen by `english_is_complete`; they are translated where they are shown.
    #[test]
    fn names_of_labels_are_translated() {
        for l in &LANGS[1..] {
            let m = parse(l.0, &unpack(l.2));
            for n in crate::tools::LABELS.iter().map(|x| x.0).chain(crate::tools::STATUSES.iter().map(|x| x.1)) {
                assert!(m.contains_key(n), "{}: {n}", l.0);
            }
        }
    }

    #[test]
    fn english_is_complete() {
        let en = parse("en", &unpack(LANGS[1].2));
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = Vec::new();
        let mut stack = vec![src];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") || p.file_name().is_some_and(|n| n == "i18n.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                let text = text.split("#[cfg(test)]").next().unwrap_or("");
                // raw strings too: two paths stayed Ukrainian in every language until 0.55
                let raw = text.split("i18n::t(r\"").skip(1).filter_map(|s| s.split('"').next()).map(String::from);
                for k in wrapped(text).into_iter().chain(raw) {
                    if !en.contains_key(&k) {
                        missing.push(format!("{}: {k}", p.file_name().unwrap().to_string_lossy()));
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "немає перекладу ({}):\n{}", missing.len(), missing.join("\n"));
    }

    /// The items of the right-click menus: they are drawn by Windows, so a look at Teka's own window does not see them.
    /// `shellmenu` translates an item by its whole text (the key after a tab — separately).
    #[test]
    fn context_menus_are_translated() {
        let mut missing = std::collections::BTreeSet::new();
        for (i, lang) in LANGS.iter().enumerate().skip(1) {
            ONLY_HERE.set(Some(i as u8));
            for (kind, _) in crate::ctxmenu::KINDS {
                for s in crate::ctxmenu::texts(kind) {
                    if t(&s).chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)) {
                        missing.insert(format!("{} {kind}: {s}", lang.0));
                    }
                }
            }
        }
        ONLY_HERE.set(None);
        assert!(missing.is_empty(), "{missing:#?}");
    }

    /// Every text with Ukrainian letters in the code is either inside `t("…")` / `tr!("…")`, or listed in
    /// `assets/lang/outside.txt` (keys and tables that are translated where they are shown, names that scripts accept, search
    /// words). A new one outside fails here: wrap it, or — when the place that shows it translates it — add it to the list:
    /// `TEKA_OUTSIDE=write cargo test outside_texts`, and read the difference. Until 0.51.1 such texts stayed Ukrainian in
    /// all languages and nothing noticed it.
    #[test]
    fn outside_texts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = std::collections::BTreeSet::new();
        let mut stack = vec![root.join("src")];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                    // the tests of a file are at its end
                    let end = regex::Regex::new(r"#\[cfg\(test\)\]\s*(pub )?mod ").unwrap().find(&text).map_or(text.len(), |m| m.start());
                    let name = p.strip_prefix(root.join("src")).unwrap().to_string_lossy().replace('\\', "/");
                    for s in outside(&text[..end]) {
                        found.insert(format!("{name}: {}", s.replace('\n', "⏎")));
                    }
                }
            }
        }
        let list = root.join("assets/lang/outside.txt");
        if std::env::var("TEKA_OUTSIDE").is_ok_and(|v| v == "write") {
            std::fs::write(&list, found.iter().map(|s| format!("{s}\n")).collect::<String>()).unwrap();
        }
        let known: std::collections::BTreeSet<String> = std::fs::read_to_string(&list).unwrap_or_default().lines().map(String::from).collect();
        let new: Vec<_> = found.difference(&known).cloned().collect();
        assert!(new.is_empty(), "поза перекладом ({}):\n{}", new.len(), new.join("\n"));
    }

    /// String literals with Ukrainian letters that are not the first argument of `t` or `tr!`.
    fn outside(text: &str) -> Vec<String> {
        let lit = regex::Regex::new(r##"(?s)//[^\n]*|'(?:\\.[^']*|[^\\'])'|\br#"(.*?)"#|\br"([^"]*)"|"((?:[^"\\]|\\.)*)""##).unwrap();
        let mut out = Vec::new();
        for c in lit.captures_iter(text) {
            let Some(s) = c.get(1).or(c.get(2)).or(c.get(3)) else { continue };
            let before = text[..c.get(0).unwrap().start()].trim_end();
            let call = before.ends_with("tr!(") || before.strip_suffix("t(").is_some_and(|b| !b.ends_with(|c: char| c.is_alphanumeric() || c == '_'));
            if !call && s.as_str().chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)) {
                out.push(s.as_str().to_string());
            }
        }
        out
    }

    #[test]
    fn finds_outside_texts() {
        let src = "a(\"Привіт\"); t(\"Так\"); crate::tr!(\n \"Є {n}\", n); // \"ні\"\nformat!(\"Файл {x}\"); let c = '\"'; b(r\"D:\\Робота\");";
        assert_eq!(outside(src), ["Привіт", "Файл {x}", "D:\\Робота"]);
    }

    /// Strings in `t("…")` and `tr!("…"` (with `\n` expanded).
    fn wrapped(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["t(\"", "tr!(\""] {
            let mut rest = text;
            while let Some(i) = rest.find(pat) {
                // only a separate call: there must be no letter before `t(` (`format(`, `get(`…)
                let before = rest[..i].chars().last();
                rest = &rest[i + pat.len()..];
                if pat == "t(\"" && before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let mut s = String::new();
                let mut it = rest.char_indices();
                let mut end = 0;
                while let Some((j, c)) = it.next() {
                    if c == '\\' {
                        s.push(c);
                        if let Some((_, n)) = it.next() {
                            s.push(n);
                        }
                    } else if c == '"' {
                        end = j;
                        break;
                    } else {
                        s.push(c);
                    }
                }
                rest = &rest[end..];
                out.push(unescape(&s));
            }
        }
        // menu helpers take the Ukrainian label as it is and translate it themselves
        let re = regex::Regex::new(r#"\b(?:mi|mii|miie|msub|submenu|item)\(ui, [^"\n]*"((?:[^"\\]|\\.)*)""#).unwrap();
        out.extend(re.captures_iter(text).map(|m| unescape(&m[1])).filter(|s| s.chars().any(|c| ('а'..='я').contains(&c))));
        out
    }

    /// Menu helpers look an icon up by the Ukrainian label: a label translated beforehand has no icon in any other
    /// language (until 0.49.5 this was so in ≈ 80 places). The viewer's own `mi` is given the icon explicitly.
    #[test]
    fn menu_labels_are_keys() {
        let re = regex::Regex::new(r#"(?:\bmi\(ui, (?:&mut )?a|\bmiie?\(ui|submenu\(ui|menuicons::item\(ui)[^"\n]*\bt\(""#).unwrap();
        let mut stack = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(d) = stack.pop() {
            for p in std::fs::read_dir(&d).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n != "i18n.rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    let bad: Vec<&str> = text.lines().filter(|l| re.is_match(l)).collect();
                    assert!(bad.is_empty(), "{}: {bad:#?}", p.display());
                }
            }
        }
    }
}
