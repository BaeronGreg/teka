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
    ("zh-CN", "简体中文", packed!("zh-CN")),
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
            // a long text of the code goes on in the next line
            Some('\n') => {
                while it.clone().next().is_some_and(char::is_whitespace) {
                    it.next();
                }
            }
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

/// Another language for the thread of a test.
#[cfg(test)]
pub fn only_here(lang: u8) {
    ONLY_HERE.set(Some(lang));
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
    let mut g = ALL.lock().unwrap_or_else(|e| e.into_inner());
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
    *WANT.lock().unwrap_or_else(|e| e.into_inner()) = code.to_string();
    #[cfg(debug_assertions)]
    PSEUDO.store(code == "qps", Relaxed);
    #[cfg(debug_assertions)]
    let code = if code == "qps" { "en" } else { code };
    let code = if code.is_empty() { system_lang() } else { code };
    // the texts of the program need the font too, not only the names of files
    if code.starts_with("zh") {
        crate::cjk::note("中");
    }
    let own = crate::langfiles::load(code);
    // without a file of its own an unknown language is that of Windows; behind a file — English
    let known = LANGS.iter().position(|l| l.0 == code);
    let i = known.unwrap_or_else(|| if own.is_some() { 1 } else { LANGS.iter().position(|l| l.0 == system_lang()).unwrap_or(1) });
    let own = own.map(|p| {
        p.map.values().chain([&p.name]).for_each(|v| crate::cjk::note(v));
        Own { code: forever(code), map: p.map.iter().map(|(k, v)| (k.clone(), forever(v))).collect() }
    });
    HAS_OWN.store(own.is_some(), Relaxed);
    *OWN.write().unwrap_or_else(|e| e.into_inner()) = own;
    CUR.store(i as u8, Relaxed);
}

/// Read the user's file again. false — it is not in use.
pub fn reload() -> bool {
    let code = WANT.lock().unwrap_or_else(|e| e.into_inner()).clone();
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
    OWN.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|o| o.code)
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

/// A number with `digits` after the separator of the language.
pub fn decimal(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if decimal_comma() { s.replace('.', ",") } else { s }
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
        // Simplified Chinese only: Traditional Chinese falls back to English for now
        0x04 if matches!(id, 0x0804 | 0x1004) => "zh-CN",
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
    #[cfg(debug_assertions)]
    if PSEUDO.load(Relaxed) {
        return table(i).get(s).map_or(s, |v| forever(&bracketed(v)));
    }
    if HAS_OWN.load(Relaxed) && !fixed_by_test() {
        if let Some(v) = OWN.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|o| o.map.get(s).or_else(|| o.map.get(crate::menuicons::split(s).1)).copied()) {
            // a file made before 0.55.1 has some labels of buttons without the symbol
            return v;
        }
    }
    table(i).get(s).copied().unwrap_or(s)
}

/// A text that is written in one place and shown in another (tables, commands, labels of buttons and menus): the key of its
/// translations. It is not a string on purpose: a widget does not take it, so it cannot get on the screen without `t()`,
/// and nothing can be cut off or added before the translation. Made only by `k!("…")`; the test `keys_are_translated` asks
/// for all languages. Texts passed on as plain strings stayed Ukrainian three times (issues 13, 15, 16).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TextKey(&'static str);

impl TextKey {
    /// Only for `k!`.
    #[doc(hidden)]
    pub const fn new(s: &'static str) -> TextKey {
        TextKey(s)
    }

    /// The text in the language in use.
    pub fn t(self) -> &'static str {
        t(self.0)
    }

    /// The key itself: to compare, to look up and to save in the settings. Never to show.
    pub const fn id(self) -> &'static str {
        self.0
    }
}

/// A text kept in `teka.json` by its key (names of menu items, of labels, of ready sets), or a name given by the user, which is
/// shown as it is. For everything that stands in the code — `k!`.
pub fn saved(s: &str) -> &str {
    t(s)
}

/// The test language (`"lang": "qps"`, only with debug assertions): the English texts in brackets. What has no brackets on the
/// screen did not go through the translation, or came from Windows. Check: `pseudo.py` (teka-diag).
#[cfg(debug_assertions)]
static PSEUDO: AtomicBool = AtomicBool::new(false);

/// The brackets stand after the symbol that becomes an icon.
#[cfg(debug_assertions)]
fn bracketed(v: &str) -> String {
    let rest = crate::menuicons::split(v).1;
    if rest.is_empty() {
        return v.to_string();
    }
    format!("{}⟦{rest}⟧", &v[..v.len() - rest.len()])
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
                // “0,03 с”: a number with a fraction has the separator of the language
                Some(p) if p > 0 && decimal_comma() => out.push_str(&format!("{:.*}", p, a).replace('.', ",")),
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

/// The key of a text that is shown somewhere else (`TextKey`).
#[macro_export]
macro_rules! k {
    ($s:literal) => {
        $crate::i18n::TextKey::new($s)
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
        assert_eq!(fmt("{} з {n} ({n}) {:.1} {{x}}", &[&3, &"a", &2.25]), "3 з a (a) 2,2 {x}");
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
                assert!(m.contains_key(n.id()), "{}: {}", l.0, n.id());
            }
        }
    }

    /// The code of the program without its tests: (file, text). The tests of a file are at its end; `#[cfg(test)]` may also stand
    /// before one function in the middle, and until 0.55.1 everything after it was not looked at.
    fn sources() -> Vec<(String, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let tests = regex::Regex::new(r"#\[cfg\(test\)\]\s*(pub )?mod ").unwrap();
        // a “}” at the start of a line may stand in a text of a test: after the module comes its end or another item
        let item = regex::Regex::new(r"^\s*($|pub |fn |const |static |struct |enum |impl[ <]|use |mod |type |trait |unsafe |extern |#\[|//)").unwrap();
        let mut out = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for p in std::fs::read_dir(&d).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                    // the modules with tests are left out, but not what stands after them (until 0.56 it was not read, and a
                    // text of `system.rs` stayed Ukrainian in every language)
                    let mut text = text;
                    while let Some(m) = tests.find(&text) {
                        let (from, end) = (m.start(), text[m.start()..].match_indices("\n}\n").find(|(i, _)| item.is_match(&text[m.start() + i + 3..])).map_or(text.len(), |(i, _)| m.start() + i + 3));
                        text.replace_range(from..end, "");
                    }
                    out.push((p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), text));
                }
            }
        }
        out.sort();
        out
    }

    /// Every text of `t`, `tr!` and `k!` is in the English file; the others have the same keys (`languages_match_english`).
    #[test]
    fn english_is_complete() {
        let en = parse("en", &unpack(LANGS[1].2));
        let mut missing = std::collections::BTreeSet::new();
        for (name, text) in sources() {
            for k in wrapped(&text) {
                // a sign or a name (“🗑”, “FTP”) needs no translation
                if !en.contains_key(&k) && k.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)) {
                    missing.insert(format!("{name}: {k}"));
                }
            }
        }
        let missing: Vec<_> = missing.into_iter().collect();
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

    /// `t(…)` takes only a text that stands right there, or nothing would check it: a text from another place is a `TextKey`,
    /// one from the settings goes through `saved`. A key is made only by `k!`.
    #[test]
    fn only_literals_are_translated() {
        let var = regex::Regex::new(r#"(?:^|[^\w.!])(?:i18n::)?t\(\s*[^"r\s)]|TextKey(?:::new)?\("#).unwrap();
        let mut bad = Vec::new();
        for (name, text) in sources() {
            if name != "i18n.rs" {
                bad.extend(text.lines().filter(|l| !l.trim_start().starts_with("//") && !l.contains("fn t(") && var.is_match(l)).map(|l| format!("{name}: {}", l.trim())));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Every text with Ukrainian letters in the code is either inside `t("…")` / `tr!("…")` (shown here), or
    /// `k!("…")` (shown somewhere else), or listed in `assets/lang/outside.txt`: words that are never shown (names of functions
    /// in formulas and scripts, units, tables of icons, months of Excel). A text that is shown must not go into the list
    /// (`TEKA_OUTSIDE=write cargo test outside_texts` writes it: read the difference).
    #[test]
    fn outside_texts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = std::collections::BTreeSet::new();
        for (name, text) in sources() {
            for s in outside(&text) {
                found.insert(format!("{name}: {}", s.replace('\n', "⏎")));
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

    /// String literals of the code: (inside `t`, `tr!` or `k!`, a raw one, the text as it is written).
    fn literals(text: &str) -> Vec<(bool, bool, &str)> {
        literals_at(text).into_iter().map(|(_, a, b, c)| (a, b, c)).collect()
    }

    /// The same with the place of each.
    fn literals_at(text: &str) -> Vec<(usize, bool, bool, &str)> {
        let lit = regex::Regex::new(r##"(?s)//[^\n]*|'(?:\\.[^']*|[^\\'])'|\br#"(.*?)"#|\br"([^"]*)"|"((?:[^"\\]|\\.)*)""##).unwrap();
        let mut out = Vec::new();
        for c in lit.captures_iter(text) {
            let Some(s) = c.get(1).or(c.get(2)).or(c.get(3)) else { continue };
            let before = text[..c.get(0).unwrap().start()].trim_end();
            let call = before.ends_with("tr!(") || before.ends_with("k!(") || before.strip_suffix("t(").is_some_and(|b| !b.ends_with(|c: char| c.is_alphanumeric() || c == '_'));
            out.push((c.get(0).unwrap().start(), call, c.get(3).is_none(), s.as_str()));
        }
        out
    }

    /// Texts with Ukrainian letters that are not the first argument of `t`, `tr!` or `k!`.
    fn outside(text: &str) -> Vec<String> {
        literals(text).into_iter().filter(|l| !l.0 && l.2.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c))).map(|l| l.2.to_string()).collect()
    }

    /// Places where the text of an error does not come from `errtext.rs`: `e.message()`, and `e.to_string()` or `{e}` for the name
    /// of an error in `|e| …` and `Err(e) => …`.
    fn raw_errors(text: &str) -> Vec<String> {
        let name = regex::Regex::new(r"(?:map_err\(|or_else\(|unwrap_or_else\()\|(?:mut )?([a-z]\w*)(?:: [^|]*)?\||Err\(([a-z]\w*)\)(?: if [^=]*)? =>|if let Err\(([a-z]\w*)\)").unwrap();
        let mut out: Vec<String> = text.lines().filter(|l| l.contains(".message()")).map(|l| l.trim().to_string()).collect();
        for c in name.captures_iter(text) {
            let v = c.get(1).or(c.get(2)).or(c.get(3)).unwrap().as_str();
            let rest = &text[c.get(0).unwrap().end()..];
            // the closure or the arm: to the end of the line, or of its block
            let end = rest.find('\n').unwrap_or(rest.len());
            let part = if rest[..end].trim_end().ends_with('{') { &rest[..rest.find("\n        }").unwrap_or(end).max(end)] } else { &rest[..end] };
            let shown = regex::Regex::new(&format!(r"\b{v}\.to_string\(\)|\{{{v}(?::[^}}]*)?\}}|(?:tr!|format!)\([^;]*, {v}\)|(?:Err|status|Failed|Read)\({v}\)")).unwrap();
            if let Some(m) = shown.find(part) {
                out.push(m.as_str().to_string());
            }
        }
        out
    }

    /// Shown errors go through `errtext.rs`. The list `errors.txt` holds the places where the “error” is a text of Teka already
    /// (`Result<_, String>`): a new one has to be looked at.
    #[test]
    fn errors_are_translated() {
        // English on purpose, for other programs and for tests
        let others = ["remote.rs", "testapi.rs", "change.rs", "app/asks.rs", "errtext.rs", "trace.rs"];
        let found: std::collections::BTreeSet<String> = sources().into_iter().filter(|(n, _)| !others.contains(&n.as_str())).flat_map(|(n, s)| {
            let mut count = std::collections::BTreeMap::new();
            raw_errors(&s).into_iter().for_each(|e| *count.entry(e).or_insert(0) += 1);
            count.into_iter().map(move |(e, k)| format!("{n}: {k} × {}", e.replace('\n', "⏎"))).collect::<Vec<_>>()
        }).collect();
        same_as_list("errors.txt", &found);
        assert_eq!(raw_errors("a.map_err(|e| e.to_string())?;\nb.map_err(|x| crate::tr!(\"ні: {}\", x))?;\nc.map_err(|e| io(&e))?;\nx.message();\nErr(e) => format!(\"{e}\"),").len(), 4);
    }

    /// A list in `assets/lang` that a person has read: what is new fails until it has been read too. `TEKA_OUTSIDE=write` writes it.
    fn same_as_list(file: &str, found: &std::collections::BTreeSet<String>) {
        let list = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/lang").join(file);
        if std::env::var("TEKA_OUTSIDE").is_ok_and(|v| v == "write") {
            std::fs::write(&list, found.iter().map(|s| format!("{s}\n")).collect::<String>()).unwrap();
        }
        let known: std::collections::BTreeSet<String> = std::fs::read_to_string(&list).unwrap_or_default().lines().map(String::from).collect();
        let new: Vec<_> = found.difference(&known).cloned().collect();
        assert!(new.is_empty(), "{file} ({}):\n{}", new.len(), new.join("\n"));
    }

    /// English texts written in the code: a phrase anywhere, one word where something is drawn. What stays in `english.txt` is not
    /// shown (logs, answers to other programs, keys of the registry) or is a name (OneDrive, Ctrl+C).
    #[test]
    fn no_english_in_the_code() {
        let drawn = ["remote.rs", "testapi.rs", "change.rs", "menuicons_data.rs", "office/pptx/presets.rs", "office/pptx/table.rs", "pdfview_tests.rs"];
        let found: std::collections::BTreeSet<String> = sources().into_iter().filter(|(n, _)| !drawn.contains(&n.as_str())).flat_map(|(n, s)| english(&s).into_iter().map(move |e| format!("{n}: {}", e.replace('\n', "⏎").chars().take(200).collect::<String>()))).collect();
        same_as_list("english.txt", &found);
        assert_eq!(english("log(\"two words\"); ui.label(\"Cancel\"); ui.button(RichText::new(\"Close\")); f(\"key\"); t(\"ні\"); g(r\"C:\\a b\")"), ["two words", "Cancel", "Close"]);
    }

    /// Up to 120 bytes before this place.
    fn tail(text: &str, at: usize) -> &str {
        let mut from = at.saturating_sub(120);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        &text[from..at]
    }

    fn english(text: &str) -> Vec<String> {
        let hole = regex::Regex::new(r"\{[^{}]*\}|\\u\{[^}]*\}|\\.").unwrap();
        let word = regex::Regex::new(r"(?:^|[\s(“‘«])([A-Za-z][a-z’']+)(?:[\s.,:;!?)”’»…]|$)").unwrap();
        let ui = regex::Regex::new(r"(?:label|button|heading|small|strong|weak|monospace|status|on_hover_text|on_disabled_hover_text|on_hover_text_at_pointer|RichText::new|Button::new|Label::new|Window::new|hint_text|checkbox|radio|radio_value|selectable_label|selectable_value|menu_button|colored_label|selected_text|raw|gbtn|gbutton|glabel|with_title|text)\((?:[^()\x22;]*,\s*)?(?:format!\()?$").unwrap();
        literals_at(text).into_iter().filter(|(_, called, _, s)| !called && !s.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c))).filter(|(at, _, _, s)| {
            let clean = hole.replace_all(s, " ");
            // neighbours share the space between them
            let words = clean.split_whitespace().filter(|w| word.is_match(w)).count();
            words >= 2 || words == 1 && ui.is_match(tail(text, *at))
        }).map(|l| l.3.to_string()).collect()
    }

    #[test]
    fn finds_outside_texts() {
        let src = "a(\"Привіт\"); t(\"Так\"); crate::tr!(\n \"Є {n}\", n); // \"ні\"\nformat!(\"Файл {x}\"); let c = '\"'; b(r\"D:\\Робота\");";
        assert_eq!(outside(src), ["Привіт", "Файл {x}", "D:\\Робота"]);
    }

    /// Texts in `t("…")`, `tr!("…"` and `k!("…")` (with `\n` expanded).
    fn wrapped(text: &str) -> Vec<String> {
        literals(text).into_iter().filter(|l| l.0).map(|(_, raw, s)| if raw { s.to_string() } else { unescape(s) }).collect()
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
