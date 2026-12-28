//! Names in old ZIP archives (0.58). Without the UTF-8 mark a ZIP does not say in what encoding its names are: programs
//! wrote them in the one of their Windows. Until 0.58 they were read as IBM 437, and “Договір” became “ä«ú«óiα”. The
//! encoding is chosen once for the whole archive, so that the listing and the extracting see the same names.

use windows_sys::Win32::Globalization::{GetACP, GetOEMCP, MultiByteToWideChar, MB_ERR_INVALID_CHARS};

/// The encodings of this PC: of DOS programs (File Explorer takes it for ZIP too) and of Windows ones, and the first one
/// for the language of Teka (an English Windows of somebody who gets Ukrainian archives).
#[derive(Clone, Copy, Debug)]
pub struct Pages {
    oem: u32,
    ansi: u32,
    lang: u32,
}

impl Pages {
    /// Asked once: after another language is chosen the same archive must not get other names while it is open.
    pub fn here() -> Self {
        static HERE: std::sync::OnceLock<Pages> = std::sync::OnceLock::new();
        *HERE.get_or_init(Self::ask)
    }

    fn ask() -> Self {
        let lang = match crate::i18n::code() {
            "uk" => 866,
            "pl" => 852,
            "zh-CN" => 936,
            "ja" => 932,
            "ko" => 949,
            _ => 850,
        };
        // SAFETY: both only return a number
        unsafe { Pages { oem: GetOEMCP(), ansi: GetACP(), lang } }
    }
}

/// How the names without the mark are to be read.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    Utf8,
    Page(u32),
    /// Nothing fits and Windows cannot read them either: as before.
    Plain,
}

/// Whether the encoding of a name has to be guessed. `utf8` — the archive says that it is UTF-8.
pub fn unsure(raw: &[u8], utf8: bool) -> bool {
    !raw.is_ascii() && (!utf8 || std::str::from_utf8(raw).is_err())
}

/// The text in a code page; `None` — there are bytes that this page does not have.
fn text(page: u32, b: &[u8]) -> Option<String> {
    let len = i32::try_from(b.len()).ok().filter(|n| *n > 0)?;
    let mut out = vec![0u16; b.len() * 2];
    // SAFETY: both lengths are those of the slices
    let n = unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, b.as_ptr(), len, out.as_mut_ptr(), out.len() as i32) };
    (n > 0).then(|| String::from_utf16_lossy(&out[..n as usize]))
}

/// How badly a text fits as the name of a file; 0 — a usual name. Every reading of the bytes gives some text, the wrong ones
/// give themselves away: frames and formulas, Cyrillic letters inside a Latin word, a capital after a small letter.
fn oddness(page: u32, raw: &[u8], s: &str) -> u32 {
    let cyr = |c: char| matches!(c as u32, 0x400..=0x52F);
    let greek_page = matches!(page, 737 | 869 | 1253);
    let (mut sum, mut last, mut before) = (0, ' ', ' ');
    // whether the word has a Cyrillic and a Latin letter; “i” and “I” stand for the Ukrainian letters that cp866 does not have
    let (mut has_cyr, mut has_latin) = (false, false);
    // “K”ln”: a quotation mark or a dash inside of a word
    let inside = |c: char| "«»„“”‘–—\u{a0}".contains(c);
    for c in s.chars() {
        let code = c as u32;
        let known = c.is_ascii()
            || "№«»„“”‘’–—…°§©®·\u{a0}ªº¿¡".contains(c)
            || matches!(code, 0x3000..=0x303F | 0xFF01..=0xFF5E)
            || (c.is_alphabetic() && !matches!(code, 0xE000..=0xF8FF | 0xFF5F..=0xFFEF | 0x207F | 0x192) && (greek_page || !matches!(code, 0x370..=0x3FF)));
        if !known || (page == 949 && matches!(code, 0x4E00..=0x9FFF)) {
            sum += 10;
        }
        if !c.is_ascii() || !last.is_ascii() {
            if last.is_lowercase() && c.is_uppercase() {
                sum += 2;
            }
            // “AĄo”: a small letter after two capitals
            if before.is_uppercase() && last.is_uppercase() && c.is_lowercase() {
                sum += 1;
            }
            if inside(last) && before.is_alphabetic() && c.is_alphabetic() {
                sum += 3;
            }
        }
        if c.is_alphabetic() {
            has_cyr |= cyr(c);
            has_latin |= (c as u32) < 0x250 && !"iI".contains(c);
        }
        if !c.is_alphabetic() || (has_cyr && has_latin) {
            sum += if has_cyr && has_latin { 3 } else { 0 };
            (has_cyr, has_latin) = (false, false);
        }
        (before, last) = (last, c);
    }
    if page == 936 {
        // the characters in use stand in the middle of the table; Cyrillic letters read as Chinese mostly beside it
        let mut i = 0;
        while i < raw.len() {
            sum += if matches!(raw[i], 0..=0x7F | 0xA1..=0xA3 | 0xB0..=0xD7) { 0 } else { 3 };
            i += if raw[i] < 0x80 { 1 } else { 2 };
        }
    }
    sum
}

/// Letters that names really have: three bytes of cp866 (“рак”) may be one letter of a script nobody uses here.
fn usual(c: char) -> bool {
    !c.is_alphabetic() || matches!(c as u32, 0..=0x6FF | 0x900..=0xEFF | 0x10A0..=0x11FF | 0x1E00..=0x1FFF | 0x2C00.. )
}

/// The encoding of all names that are not marked. Only what the names are matters, not how often or in what order.
pub fn choose<'a>(names: impl Iterator<Item = &'a [u8]>, at: Pages) -> How {
    let names: std::collections::BTreeSet<&[u8]> = names.collect();
    if names.iter().all(|n| std::str::from_utf8(n).is_ok_and(|s| s.chars().all(usual))) {
        return How::Utf8;
    }
    // the sum over all names; `None` — some name cannot be read in this page at all
    let sum = |page: u32| names.iter().map(|n| text(page, n).map(|s| oddness(page, n, &s))).sum::<Option<u32>>();
    let count = |page: u32, from: u32, to: u32| names.iter().filter_map(|n| text(page, n)).map(|s| s.chars().filter(|c| (from..=to).contains(&(*c as u32))).count()).sum::<usize>();
    let mut best: Option<(u32, u32)> = None;
    // of equal ones the first; the encodings of other countries have to be clearly better
    for (page, start) in [(at.oem, 0), (at.lang, 0), (at.ansi, 0), (850, 0), (932, 3), (949, 3), (936, 3)] {
        let foreign = start > 0 && ![at.oem, at.lang, at.ansi].contains(&page);
        // Japanese names nearly always have kana; a short Korean one cannot be told from a Chinese one
        if foreign && ((page == 932 && count(932, 0x3040, 0x30FF) == 0) || (page == 949 && count(949, 0xAC00, 0xD7A3) < 6)) {
            continue;
        }
        let Some(n) = sum(page) else { continue };
        let n = n + if foreign { start } else { 0 };
        if best.is_none_or(|b| n < b.0) {
            best = Some((n, page));
        }
    }
    match best {
        // nothing looks right: as File Explorer shows it
        Some((n, _)) if n >= 10 * names.len() as u32 && sum(at.oem).is_some() => How::Page(at.oem),
        Some((_, page)) => How::Page(page),
        None => How::Plain,
    }
}

/// The name of an item; `plain` — what the ZIP reader made of it.
pub fn name(how: How, raw: &[u8], plain: &str) -> String {
    match how {
        How::Utf8 => std::str::from_utf8(raw).ok().map(str::to_string),
        How::Page(p) => text(p, raw),
        How::Plain => None,
    }
    .unwrap_or_else(|| plain.to_string())
}

/// The names of all items of an archive opened by `zip`, by their numbers, with “/” between the folders. They are the very
/// same ones as in the listing (`ziplist`): if they differed, what was chosen in the list would not be found here.
pub fn of_archive<R: std::io::Read + std::io::Seek>(path: &std::path::Path, a: &mut zip::ZipArchive<R>) -> Result<Vec<Option<String>>, String> {
    let mut names: Vec<Option<String>> = (0..a.len()).map(|i| a.name_for_index(i).map(str::to_string)).collect();
    if let Some(ix) = crate::ziplist::index(path) {
        let mut real: std::collections::HashMap<&str, String> = Default::default();
        for x in &ix.items {
            let Some(plain) = &x.plain else { continue };
            let name = if x.dir { format!("{}/", x.name) } else { x.name.clone() };
            // of several the last one, as in `zip`; the others are found by `ziplist::doubles`
            real.insert(plain, name);
        }
        for n in names.iter_mut().flatten() {
            if let Some(x) = real.get(n.as_str()) {
                *n = x.clone();
            }
        }
    } else {
        // `ziplist` could not read this archive: the bytes of the names come from `zip`
        let mut raws: Vec<(usize, Vec<u8>)> = Vec::new();
        for (i, n) in names.iter().enumerate().filter_map(|(i, n)| Some((i, n.as_ref()?))).filter(|x| !x.1.is_ascii()) {
            if let Ok(f) = a.by_index_raw(i) {
                // the name read as UTF-8 is the same as its bytes: there was a mark
                if unsure(f.name_raw(), f.name_raw() == n.as_bytes()) {
                    raws.push((i, f.name_raw().to_vec()));
                }
            }
        }
        if !raws.is_empty() {
            let how = choose(raws.iter().map(|r| &r.1[..]), Pages::here());
            for (i, raw) in &raws {
                let plain = names[*i].take().unwrap_or_default();
                names[*i] = Some(name(how, raw, &plain));
            }
        }
    }
    for n in names.iter_mut().flatten() {
        let dir = n.ends_with(['/', '\\']);
        *n = crate::archive::clean_name(n);
        if dir {
            n.push('/');
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UA: Pages = Pages { oem: 866, ansi: 1251, lang: 866 };
    const EN: Pages = Pages { oem: 437, ansi: 1252, lang: 850 };
    const CN: Pages = Pages { oem: 936, ansi: 936, lang: 936 };

    fn bytes(page: u32, s: &str) -> Vec<u8> {
        use windows_sys::Win32::Globalization::WideCharToMultiByte;
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = vec![0u8; s.len() * 2];
        let n = unsafe { WideCharToMultiByte(page, 0, w.as_ptr(), w.len() as i32, out.as_mut_ptr(), out.len() as i32, std::ptr::null(), std::ptr::null_mut()) };
        out.truncate(n as usize);
        out
    }

    fn how(at: Pages, page: u32, names: &[&str]) -> How {
        let b: Vec<Vec<u8>> = names.iter().map(|n| bytes(page, n)).collect();
        let h = choose(b.iter().map(|x| &x[..]), at);
        if h == How::Page(page) {
            for (n, b) in names.iter().zip(&b) {
                assert_eq!(name(h, b, "?"), *n);
            }
        }
        h
    }

    #[test]
    fn pages_are_found() {
        // what File Explorer of the same Windows packs
        assert_eq!(how(UA, 866, &["Документи/Договiр №5.txt", "Фото з моря.jpg", "ЗВIТ.doc"]), How::Page(866));
        // packed by programs that took the page of Windows
        assert_eq!(how(UA, 1251, &["Документи/Договір №5.txt", "Їжак і ґава.jpg"]), How::Page(1251));
        // from other countries
        assert_eq!(how(UA, 936, &["照片/海边的日落.jpg", "合同文件.txt"]), How::Page(936));
        assert_eq!(how(UA, 932, &["予定表.txt", "写真/海の夕日.jpg"]), How::Page(932));
        assert_eq!(how(UA, 949, &["사진/바다의 일몰.jpg", "계약서.txt"]), How::Page(949));
        assert_eq!(how(CN, 936, &["照片/海边的日落.jpg", "合同文件.txt"]), How::Page(936));
        assert_eq!(how(EN, 437, &["Müller/Größe.txt", "Año nuevo.jpg"]), How::Page(437));
        // western ones on a Ukrainian and on a Polish PC
        let pl = Pages { oem: 852, ansi: 1250, lang: 852 };
        for at in [UA, pl] {
            for n in ["Müller.txt", "Größe.txt", "été.jpg", "Año nuevo.jpg", "très.doc", "français/Noël.jpg"] {
                let b = bytes(850, n);
                assert_eq!(name(choose([&b[..]].into_iter(), at), &b, "?"), n, "{at:?}");
            }
        }
        for n in ["Köln", "Bär", "Geschäft", "Weiß", "hôtel", "Übergröße", "Straße", "forêt", "Mädchen", "Señor", "Fußball", "schön"] {
            let b = bytes(850, n);
            assert_eq!(name(choose([&b[..]].into_iter(), UA), &b, "?"), n);
        }
        assert_eq!(how(UA, 1251, &["Лист «Договір» – копія.doc", "Кп’ять.txt"]), How::Page(1251));
        assert_eq!(how(pl, 852, &["Zażółć gęślą jaźń.txt", "Łódź.jpg"]), How::Page(852));
        // capitals and Latin letters inside a word
        assert_eq!(how(UA, 1251, &["ДоговірОренди.docx", "ПланРобіт.docx", "ЗвітТОВ.doc"]), How::Page(1251));
        assert_eq!(how(UA, 1251, &["НоваТека.zip"]), How::Page(1251));
        assert_eq!(how(UA, 866, &["Планv2.txt", "КПProject.doc"]), How::Page(866));
        for n in ["рак.doc", "сад.jpg", "Папка", "ЗВIТ", "Копiя Лист1.xls", "ТОВ Ромашка"] {
            assert_eq!(how(UA, 866, &[n]), How::Page(866), "{n}");
        }
        // an English Windows with Teka in Ukrainian
        assert_eq!(how(Pages { lang: 866, ..EN }, 866, &["Договiр.txt", "Фото з моря.jpg"]), How::Page(866));
    }

    #[test]
    fn utf8_without_the_mark() {
        let n = ["Договір.txt".as_bytes(), "照片.jpg".as_bytes()];
        assert_eq!(choose(n.into_iter(), UA), How::Utf8);
        assert_eq!(name(How::Utf8, n[0], "?"), "Договір.txt");
    }

    /// The order and repetitions do not matter: the listing and the extracting may see them otherwise.
    #[test]
    fn any_order() {
        let a = [bytes(866, "Звiт.txt"), bytes(1251, "Ґанок.txt"), bytes(936, "合同.txt")];
        let one = choose(a.iter().map(|x| &x[..]), UA);
        assert_eq!(one, choose(a.iter().rev().chain(a.iter()).map(|x| &x[..]), UA));
        // whatever the bytes are, there is a name
        for b in 0x80..=0xFFu8 {
            let raw = [b'a', b, b'.', b't'];
            assert!(name(choose([&raw[..]].into_iter(), UA), &raw, "plain").len() >= 4);
        }
    }
}
