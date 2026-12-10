//! Мови інтерфейсу.
//!
//! Текст у коді лишається українським: він же — ключ перекладу. `t("Копіювати")` повертає переклад
//! для вибраної мови або сам ключ, якщо мова українська чи перекладу ще немає. Тому налаштування,
//! що запам'ятовують пункти за підписом (сховані пункти меню, значки меню, порядок), не залежать
//! від мови: вони й далі бачать український підпис, а перекладається лише показ.
//!
//! Переклади — `assets/lang/<код>.txt`, вшиті в exe. Формат — пари рядків:
//! ```text
//! uk: Копіювати
//! en: Copy
//! ```
//! `\n`, `\t`, `\"` і `\\` у рядках — як у рядках Rust. Порожні рядки й рядки з `#` пропускаються.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;

/// Мови: код, назва цією мовою, вшиті переклади (для української — немає).
pub const LANGS: &[(&str, &str, &str)] = &[
    ("uk", "Українська", ""),
    ("en", "English", include_str!("../assets/lang/en.txt")),
    ("pl", "Polski", include_str!("../assets/lang/pl.txt")),
    ("de", "Deutsch", include_str!("../assets/lang/de.txt")),
    ("es", "Español", include_str!("../assets/lang/es.txt")),
    ("fr", "Français", include_str!("../assets/lang/fr.txt")),
];

/// Номер у `LANGS` (0 — українська).
static CUR: AtomicU8 = AtomicU8::new(0);
static TABLES: OnceLock<Vec<HashMap<String, &'static str>>> = OnceLock::new();

fn tables() -> &'static Vec<HashMap<String, &'static str>> {
    TABLES.get_or_init(|| LANGS.iter().map(|l| parse(l.0, l.2)).collect())
}

/// Розібрати файл перекладів. Переклад «витікає» в `&'static str` навмисно: таблиця живе до кінця роботи.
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

fn unescape(s: &str) -> String {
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

/// Код мови з налаштувань: порожній — за мовою Windows.
pub fn set(code: &str) {
    let code = if code.is_empty() { system_lang() } else { code };
    let i = LANGS.iter().position(|l| l.0 == code).unwrap_or(0);
    CUR.store(i as u8, Relaxed);
}

/// Назва програми. Не `t("Тека")`: звичайне слово «тека» перекладається («Folder», «Ordner»…).
pub fn app_name() -> &'static str {
    if is_uk() { "Тека" } else { "Teka" }
}

/// Чи українська зараз.
pub fn is_uk() -> bool {
    CUR.load(Relaxed) == 0
}

/// Код поточної мови.
pub fn code() -> &'static str {
    LANGS[CUR.load(Relaxed) as usize].0
}

/// Чи десятковий знак — кома (усі мови, крім англійської).
pub fn decimal_comma() -> bool {
    code() != "en"
}

/// Мова Windows (основна мова LANGID), якщо для неї є переклад; інакше — англійська.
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

/// Чи мова інтерфейсу «Теки» — та сама, що й мова Windows (тоді назви з Windows, як-от назви
/// властивостей файлів, можна показувати як є).
pub fn matches_windows() -> bool {
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    let win = match id & 0x3ff {
        0x09 => "en",
        _ => system_lang(),
    };
    // system_lang дає «en» і для мов без перекладу — тоді Windows не англійською
    (win != "en" || id & 0x3ff == 0x09) && win == code()
}

/// Переклад тексту (або сам текст).
pub fn t(s: &str) -> &str {
    let i = CUR.load(Relaxed) as usize;
    if i == 0 {
        return s;
    }
    tables()[i].get(s).copied().unwrap_or(s)
}

/// Заповнити шаблон з підстановками (як у `format!`) після перекладу. Аргументи — у порядку
/// появи підстановок в українському шаблоні: кожне `{}` бере наступний, `{назва}` — один на назву
/// (повтор тієї ж назви бере те саме значення). Переклад має містити ті самі підстановки, порядок
/// може бути іншим. Підтримується точність `{:.1}`; `{{` і `}}` — дужки. Викликати через `tr!`.
pub fn fmt(src: &str, args: &[&dyn std::fmt::Display]) -> String {
    // українська розмітка: назва → номер аргументу, позиційні — по черзі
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

/// Підстановки шаблону: (назва, формат); `{{`/`}}` пропускаються.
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

/// Однина / кілька / багато: українські форми — ключі перекладу (кожна форма перекладається
/// відповідною формою мови: польською — теж три, іншими — «кілька» = «багато» = множина).
pub fn plural_word<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    t(match plural_form(code(), n) {
        0 => one,
        1 => few,
        _ => many,
    })
}

/// Форма числа для мови: 0 — однина, 1 — «кілька», 2 — «багато».
fn plural_form(code: &str, n: usize) -> u8 {
    let (d, h) = (n % 10, n % 100);
    let few = (2..=4).contains(&d) && !(12..=14).contains(&h);
    match code {
        "uk" if d == 1 && h != 11 => 0,
        "pl" if n == 1 => 0,
        "uk" | "pl" if few => 1,
        "uk" | "pl" => 2,
        "fr" if n <= 1 => 0,
        _ if n == 1 => 0,
        _ => 2,
    }
}

/// `t` як макрос для коротшого запису в довгих виразах.
/// `tr!("Текст")` — переклад (`&str`); `tr!("Шаблон {} {name}", a, name)` — переклад із підстановками
/// (`String`), аргументи — у порядку появи підстановок (див. `fmt`).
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
        // українська (без перекладу): позиційні, названі, повтор назви, точність, дужки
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

    /// Кожна мова перекладає ті самі рядки, що й англійська, з тими самими підстановками.
    #[test]
    fn languages_match_english() {
        let en = parse("en", LANGS[1].2);
        for l in &LANGS[2..] {
            let m = parse(l.0, l.2);
            let mut bad: Vec<String> = en.keys().filter(|k| !m.contains_key(*k)).map(|k| format!("немає: {k}")).collect();
            // лише справжні підстановки: у прикладах коду (Rhai) фігурні дужки — це блоки
            let real = |s: &str| -> Vec<(String, String)> {
                let mut v: Vec<_> = holes(s)
                    .into_iter()
                    .filter(|(n, f)| !n.contains([' ', '(', '`', '"']) && !f.contains(' '))
                    .map(|(n, f)| (n.to_string(), f.to_string()))
                    .collect();
                v.sort();
                v
            };
            for (k, v) in &m {
                let mut a = real(k);
                let mut b = real(v);
                a.sort();
                b.sort();
                if a != b {
                    bad.push(format!("підстановки: {k} → {v}"));
                }
            }
            bad.sort();
            assert!(bad.is_empty(), "{} ({}):
{}", l.0, bad.len(), bad.join("
"));
        }
    }

    /// Кожен рядок, обгорнутий у `t("…")`/`tr!("…")` у коді, має англійський переклад.
    #[test]
    fn english_is_complete() {
        let en = parse("en", LANGS[1].2);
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
                for k in wrapped(text) {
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

    /// Рядки в `t("…")` і `tr!("…"` (з розкритими `\n`).
    fn wrapped(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["t(\"", "tr!(\""] {
            let mut rest = text;
            while let Some(i) = rest.find(pat) {
                // лише окремий виклик: перед `t(` не має бути літери (`format(`, `get(`…)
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
        out
    }
}
