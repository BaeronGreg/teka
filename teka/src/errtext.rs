//! Texts of errors in the language of Teka. Every error that is shown comes through here: those of Windows, of its COM parts
//! and of the libraries say something in their own words, mostly in English, and none of these words may be shown. What is
//! not known is called by its number.
//!
//! Kept by the test `errors_are_translated` (i18n.rs): no `e.to_string()` and `e.message()` for an error anywhere else.

use std::error::Error;

use crate::i18n::t;

/// The text of any error; the error of Windows inside of one of a library comes first.
pub fn any(e: &(dyn Error + 'static)) -> String {
    let mut at = Some(e);
    while let Some(x) = at {
        if let Some(code) = x.downcast_ref::<std::io::Error>().and_then(|x| x.raw_os_error()) {
            return os(code as u32);
        }
        at = x.source();
    }
    let mut at = Some(e);
    while let Some(x) = at {
        if let Some(s) = known(x) {
            return s;
        }
        at = x.source();
    }
    t("Внутрішня помилка програми").into()
}

fn known(e: &(dyn Error + 'static)) -> Option<String> {
    if let Some(x) = e.downcast_ref::<std::io::Error>() {
        return Some(io(x));
    }
    if let Some(x) = e.downcast_ref::<windows::core::Error>() {
        return Some(com(x));
    }
    if let Some(x) = e.downcast_ref::<serde_json::Error>() {
        return Some(crate::tr!("помилка в рядку {}, символ {}", x.line(), x.column()));
    }
    if let Some(x) = e.downcast_ref::<zip::result::ZipError>() {
        use zip::result::ZipError as Z;
        return Some(match x {
            Z::Io(x) => io(x),
            Z::UnsupportedArchive(_) => t("Цей вид архіву не підтримується").into(),
            Z::FileNotFound => os(2),
            Z::InvalidPassword => t("Неправильний пароль").into(),
            _ => t("Архів пошкоджено").into(),
        });
    }
    if let Some(x) = e.downcast_ref::<ssh2::Error>() {
        return Some(ssh(x));
    }
    if let Some(x) = e.downcast_ref::<Box<rhai::EvalAltResult>>() {
        return Some(script(x));
    }
    e.downcast_ref::<rhai::EvalAltResult>().map(script)
}

/// An error of reading or writing.
pub fn io(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    if let Some(c) = e.raw_os_error() {
        return os(c as u32);
    }
    match e.kind() {
        K::NotFound => os(2),
        K::PermissionDenied => os(5),
        K::AlreadyExists => os(183),
        K::TimedOut => os(1460),
        K::BrokenPipe | K::ConnectionReset | K::ConnectionAborted | K::NotConnected => os(64),
        K::UnexpectedEof => t("Файл обірвано на середині").into(),
        K::InvalidData | K::InvalidInput => t("Неправильні дані").into(),
        _ => t("Помилка читання чи запису").into(),
    }
}

/// An error of a COM part of Windows.
pub fn com(e: &windows::core::Error) -> String {
    let c = e.code().0 as u32;
    // an ordinary error of Windows inside
    if c >> 16 == 0x8007 {
        return os(c & 0xFFFF);
    }
    match c {
        0x8000_4001 => os(50),
        0x8004_0154 => t("Потрібної частини Windows немає на цьому комп'ютері").into(),
        0x8001_0108 | 0x8001_0105 | 0x8001_0007 | 0x8001_0012 => t("Інша програма несподівано завершилася").into(),
        0x8001_010A | 0x8001_0001 => t("Інша програма зайнята й не відповідає").into(),
        0x8003_0002 => os(2),
        0x8003_0005 => os(5),
        0x8003_0020 | 0x8003_0021 => os(32),
        0x8003_0070 => os(112),
        0x8898_2F50 | 0x8898_2F04 => t("Формат зображення не підтримується (немає кодека Windows)").into(),
        // an unknown format, a bad image, header, frame, metadata or stream
        0x8898_2F07 | 0x8898_2F60..=0x8898_2F63 | 0x8898_2F70 | 0x8898_2F72 => t("Зображення пошкоджене").into(),
        _ => number(format!("0x{c:08X}")),
    }
}

/// An error of Windows by its number.
pub fn os(code: u32) -> String {
    let s = match code {
        2 => t("Файл не знайдено"),
        3 | 161 => t("Шлях не знайдено"),
        4 => t("Відкрито забагато файлів"),
        5 => t("Доступ заборонено"),
        8 | 14 | 1450 | 1455 => t("Не вистачає пам'яті"),
        15 => t("Диск не знайдено"),
        21 => t("Пристрій не готовий"),
        32 | 33 => t("Файл використовується іншою програмою"),
        19 => t("Диск захищено від запису"),
        39 | 112 => t("На диску не вистачає місця"),
        23 | 27 | 29 | 30 | 31 | 483 | 1117 => t("Диск не відповідає: помилка читання чи запису"),
        38 => t("Файл обірвано на середині"),
        50 | 1 => t("Цей диск, сервер або файл такого не підтримує"),
        55 | 1167 | 433 => t("Пристрій відключено"),
        59 | 64 | 121 => t("Зв'язок із мережею обірвався"),
        206 => t("Надто довгий шлях"),
        86 | 1326 | 2202 => t("Сервер не прийняв ім'я користувача або пароль"),
        53 | 67 | 1231 | 1232 => t("Мережевий шлях не знайдено"),
        80 | 183 => t("Об'єкт з такою назвою вже існує"),
        87 | 13 => t("Неправильні дані"),
        123 => t("Неприпустима назва"),
        145 => t("Тека не порожня"),
        170 | 303 => t("Файл зайнятий або саме видаляється"),
        193 | 216 => t("Ця програма не працює на вашій версії Windows"),
        223 => t("Файл завеликий для цього диска"),
        225 | 226 => t("Захист Windows заблокував файл: у ньому може бути вірус"),
        267 => t("Це не тека"),
        362..=404 => t("Хмарне сховище не віддало файл"),
        740 | 1314 => t("Потрібні права адміністратора"),
        995 | 1223 => t("Скасовано"),
        1155 | 1156 => t("Немає програми, яка відкриває такі файли"),
        1392 | 1393 | 1005 => t("Диск або тека пошкоджені: перевірте диск засобами Windows"),
        1460 | 258 => t("Час очікування вичерпано"),
        1920 => t("Файл недоступний системі"),
        4390..=4394 => t("Посилання пошкоджене"),
        6000..=6010 => t("Файл зашифровано Windows, відкрити його не вдалося"),
        c => return of_windows(c).unwrap_or_else(|| number(c.to_string())),
    };
    s.into()
}

/// Everything else: a number that can be looked up.
fn number(code: String) -> String {
    crate::tr!("Помилка Windows {}", code)
}

/// The text of Windows, but only when it surely is in the language of Teka: Windows is asked for exactly this language, and
/// even then a Ukrainian or a Polish Windows has English texts among its own.
fn of_windows(code: u32) -> Option<String> {
    let lang = match crate::i18n::code() {
        "uk" => 0x0422,
        "en" => 0x0409,
        "de" => 0x0407,
        "pl" => 0x0415,
        "es" => 0x0C0A,
        "fr" => 0x040C,
        "zh-CN" => 0x0804,
        _ => return None,
    };
    let s = message(code, lang)?;
    let fits = match lang {
        0x0422 => s.chars().filter(|c| ('\u{400}'..'\u{530}').contains(c)).count() * 2 > s.chars().filter(|c| c.is_alphabetic()).count(),
        0x0409 => true,
        _ => !looks_english(&s) && message(code, 0x0409).is_none_or(|e| e != s),
    };
    fits.then_some(s)
}

fn looks_english(s: &str) -> bool {
    s.to_lowercase().split(|c: char| !c.is_alphabetic()).any(|w| ["the", "is", "was", "not", "cannot", "of", "and", "are", "has", "been", "failed", "invalid"].contains(&w))
}

fn message(code: u32, lang: u32) -> Option<String> {
    use windows_sys::Win32::System::Diagnostics::Debug::{FormatMessageW, FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS};
    let mut b = [0u16; 1024];
    let n = unsafe { FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, std::ptr::null(), code, lang, b.as_mut_ptr(), b.len() as u32, std::ptr::null()) };
    let s = String::from_utf16_lossy(&b[..n as usize]).trim().trim_end_matches('.').to_string();
    // “%1” is a hole for a name
    (!s.is_empty() && !s.contains('%')).then_some(s)
}

/// An error of an SFTP server or of the connection to it.
pub fn ssh(e: &ssh2::Error) -> String {
    match e.code() {
        ssh2::ErrorCode::SFTP(c) => match c {
            2 | 10 => os(2),
            3 => os(5),
            6 | 7 => os(64),
            8 => os(50),
            11 => os(183),
            12 => os(19),
            14 | 15 => os(112),
            17 => os(32),
            18 => os(145),
            19 | 20 => os(123),
            c => crate::tr!("сервер відповів помилкою {}", c),
        },
        ssh2::ErrorCode::Session(c) => match c {
            -7 | -13 | -43 => os(64),
            -9 | -30 => os(1460),
            -18 | -19 => os(1326),
            -5 | -8 => t("Сервер і «Тека» не мають спільного способу шифрування").into(),
            c => crate::tr!("помилка з'єднання {}", c),
        },
    }
}

/// An error of a Rhai script: where and what. The words of a script itself (`throw`) are its own.
fn script(e: &rhai::EvalAltResult) -> String {
    use rhai::EvalAltResult as E;
    let what: String = match e {
        E::ErrorInFunctionCall(_, _, inner, _) | E::ErrorInModule(_, inner, _) => return script(inner),
        E::ErrorParsing(..) => t("синтаксична помилка").into(),
        E::ErrorVariableNotFound(n, _) => crate::tr!("немає змінної «{}»", n),
        E::ErrorFunctionNotFound(f, _) => crate::tr!("немає функції «{}» для таких аргументів", f.split(' ').next().unwrap_or(f)),
        E::ErrorPropertyNotFound(n, _) => crate::tr!("немає властивості «{}»", n),
        E::ErrorArrayBounds(..) | E::ErrorStringBounds(..) | E::ErrorIndexNotFound(..) => t("такого елемента немає").into(),
        E::ErrorMismatchDataType(..) | E::ErrorMismatchOutputType(..) | E::ErrorIndexingType(..) => t("неправильний тип значення").into(),
        E::ErrorArithmetic(..) => t("помилка в обчисленні").into(),
        E::ErrorTooManyOperations(_) | E::ErrorTerminated(..) | E::ErrorStackOverflow(_) | E::ErrorDataTooLarge(..) => t("сценарій працює надто довго або займає забагато пам'яті").into(),
        E::ErrorRuntime(v, _) => v.to_string(),
        E::ErrorSystem(_, x) => {
            let x: &(dyn Error + 'static) = &**x;
            known(x).unwrap_or_else(|| t("помилка в сценарії").into())
        }
        _ => t("помилка в сценарії").into(),
    };
    let p = e.position();
    match (p.line(), p.position()) {
        (Some(l), Some(c)) => crate::tr!("рядок {}, символ {}: {}", l, c, what),
        (Some(l), None) => crate::tr!("рядок {}: {}", l, what),
        _ => what,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first 16 000 numbers in every language: a Ukrainian text has Ukrainian letters, no other one has English words.
    #[test]
    fn no_foreign_words() {
        for (i, l) in crate::i18n::LANGS.iter().enumerate() {
            crate::i18n::only_here(i as u8);
            for code in 1..16_000u32 {
                let s = os(code);
                assert!(!s.is_empty() && !s.contains('%'), "{} {code}", l.0);
                match l.0 {
                    "uk" => assert!(s.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)), "{code}: {s}"),
                    "en" => assert!(!s.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)), "{code}: {s}"),
                    _ => assert!(!looks_english(&s) && !s.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)), "{} {code}: {s}", l.0),
                }
            }
        }
    }

    #[test]
    fn errors_of_libraries() {
        crate::i18n::only_here(0);
        let uk = |s: &str| assert!(s.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c)) && !looks_english(s), "{s}");
        uk(&any(&serde_json::from_str::<serde_json::Value>("{\n  oops").unwrap_err()));
        uk(&any(&zip::ZipArchive::new(std::io::Cursor::new(b"not a zip".to_vec())).unwrap_err()));
        uk(&any(&std::io::Error::other("corrupt deflate stream")));
        uk(&any(&std::sync::mpsc::RecvError));
        uk(&any(&windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_FFFFu32 as i32))));
        // the error of Windows inside of one of a library
        assert_eq!(any(&zip::result::ZipError::Io(std::io::Error::from_raw_os_error(32))), os(32));
        assert_eq!(com(&windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0005u32 as i32))), os(5));
        for s in ["let x = ;", "nothing_here()", "1 / 0", "let a = [1]; a[7]", "missing + 1"] {
            uk(&any(&rhai::Engine::new().run(s).unwrap_err()));
        }
    }
}
