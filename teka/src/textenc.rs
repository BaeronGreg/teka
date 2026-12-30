//! In what encoding a text file is written (0.59). Until then everything that is not Unicode was read in the encoding of this
//! Windows, and Chinese, Japanese, Korean, and also German or old DOS texts were gibberish on a Ukrainian PC. Every reading of
//! the bytes gives some text; the right one is found by the letters that are usual in the language.
//! The names in ZIP archives are guessed in `zipnames.rs`: they are too short for the rules here.

use crate::i18n::TextKey;

pub const UTF8: u32 = 65001;
const UTF16LE: u32 = 1200;
const UTF16BE: u32 = 1201;
/// So much of the lines with letters outside of ASCII is looked at.
const SAMPLE: usize = 16 << 10;

/// The encodings one can choose, with the languages they are for.
pub const PAGES: &[(u32, &str, TextKey)] = &[
    (1251, "Windows-1251", k!("Кирилиця")),
    (866, "CP866", k!("Кирилиця")),
    (21866, "KOI8-U", k!("Кирилиця")),
    (1252, "Windows-1252", k!("Західна Європа")),
    (850, "CP850", k!("Західна Європа")),
    (437, "CP437", k!("Західна Європа")),
    (1250, "Windows-1250", k!("Центральна Європа")),
    (852, "CP852", k!("Центральна Європа")),
    (28592, "ISO-8859-2", k!("Центральна Європа")),
    (1253, "Windows-1253", k!("Грецька")),
    (1254, "Windows-1254", k!("Турецька")),
    (936, "GBK", k!("Китайська спрощена")),
    (950, "Big5", k!("Китайська традиційна")),
    (932, "Shift-JIS", k!("Японська")),
    (20932, "EUC-JP", k!("Японська")),
    (949, "EUC-KR", k!("Корейська")),
];

/// The name of an encoding as it is shown.
pub fn name(page: u32) -> String {
    match page {
        UTF8 => "UTF-8".into(),
        UTF16LE | UTF16BE => "UTF-16".into(),
        p => PAGES.iter().find(|x| x.0 == p).map_or_else(|| format!("CP{p}"), |x| x.1.into()),
    }
}

pub struct Decoded {
    pub text: String,
    pub page: u32,
    /// The file does not say itself what it is: another encoding may be chosen by hand.
    pub guessed: bool,
}

/// Bytes → text; None — a binary file. `oem` — a file of the console (.bat), it is written in the encoding of DOS.
pub fn decode(b: &[u8], oem: bool) -> Option<Decoded> {
    decode_by(b, oem, 8192)
}

/// The same; a zero among the first `look` bytes means a binary file.
pub fn decode_by(b: &[u8], oem: bool, look: usize) -> Option<Decoded> {
    let sure = |text: String, page: u32| Some(Decoded { text, page, guessed: false });
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| one(*c)).collect::<Vec<_>>());
    if let Some(b) = b.strip_prefix(&[0xFF, 0xFE]) {
        return sure(wide(b, u16::from_le_bytes), UTF16LE);
    }
    if let Some(b) = b.strip_prefix(&[0xFE, 0xFF]) {
        return sure(wide(b, u16::from_be_bytes), UTF16BE);
    }
    let body = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    if body.iter().take(look).any(|&c| c == 0) {
        return None;
    }
    if let Ok(s) = std::str::from_utf8(body) {
        if let Some(d) = one_word(body, s, oem) {
            return Some(d);
        }
        return sure(s.to_string(), UTF8);
    }
    if body.len() < b.len() || nearly_utf8(body) {
        return Some(Decoded { text: String::from_utf8_lossy(body).into_owned(), page: UTF8, guessed: true });
    }
    let page = guess(body, usual(oem));
    Some(Decoded { text: read(body, page), page, guessed: true })
}

/// Files that the console reads: they are written in the encoding of DOS.
pub fn of_console(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// The text in the encoding chosen by hand.
pub fn read(body: &[u8], page: u32) -> String {
    if page == UTF8 { String::from_utf8_lossy(body).into_owned() } else { crate::win::decode_cp(body, page) }
}

/// “Ні”, “дії”, “ТІ” in an old encoding are by chance right UTF-8 too: one letter of a script that nobody writes alone.
fn one_word(body: &[u8], s: &str, oem: bool) -> Option<Decoded> {
    let odd = |c: char| matches!(c as u32, 0x370..=0x385 | 0x48A..=0x5CF | 0x700..=0x8FF | 0x3400..=0x4DBF);
    let mut far = s.chars().filter(|c| !c.is_ascii());
    let (a, b, more) = (far.next()?, far.next(), far.next());
    // “ВІ”, “ЖІ”, “тієї” — a small number above the line, a letter of Africa, a place without a letter: only when nothing else is there
    // (“m²”, “5³” are what they seem)
    let lone = b.is_none() && matches!(a as u32, 0xB2 | 0xB3 | 0x180..=0x24F | 0x3_0000..) && !s.chars().any(|c| c.is_ascii_alphanumeric());
    if !lone && (more.is_some() || !odd(a) || b.is_some_and(|b| !odd(b))) {
        return None;
    }
    let page = guess(body, usual(oem));
    let text = read(body, page);
    text.chars().all(|c| c.is_ascii() || CYRILLIC_ALL.contains(c.to_lowercase().next().unwrap_or(c))).then_some(Decoded { text, page, guessed: true })
}

/// Encodings chosen by hand, by the file: the viewer and the panel (F3) know them both, until Teka is closed.
static CHOSEN: std::sync::Mutex<Vec<(std::path::PathBuf, u32)>> = std::sync::Mutex::new(Vec::new());

/// What a view has to do with its text now. `clicked` — what has been chosen in it (`Some(None)` — “by itself”); otherwise what was
/// chosen for this file before or in the other view.
pub fn change(clicked: Option<Option<u32>>, path: &std::path::Path, page: u32, by_hand: bool) -> Option<Option<u32>> {
    let mut all = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(to) = clicked {
        all.retain(|c| c.0 != path);
        all.extend(to.map(|p| (path.to_path_buf(), p)));
        return clicked;
    }
    match all.iter().find(|c| c.0 == path) {
        Some(c) => (!by_hand || c.1 != page).then_some(Some(c.1)),
        None => by_hand.then_some(None),
    }
}

/// UTF-8 with a damaged place (a log that several programs write to, a file cut off in the middle of a letter).
fn nearly_utf8(b: &[u8]) -> bool {
    let (mut good, mut bad) = (0usize, 0usize);
    for c in b.utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += !c.invalid().is_empty() as usize;
    }
    // (one word in another encoding may look like a letter of UTF-8 and a torn one: “Рік”)
    good >= 4 && good >= bad * 10 || good >= 4 && bad == 1 && b.utf8_chunks().last().is_some_and(|c| !c.invalid().is_empty() && std::str::from_utf8(c.invalid()).is_err_and(|e| e.error_len().is_none()))
}

/// The encoding of this Windows.
pub fn here() -> u32 {
    // SAFETY: only returns a number
    unsafe { windows_sys::Win32::Globalization::GetACP() }
}

/// The encodings to be preferred: of this Windows, then of the language of Teka.
fn usual(oem: bool) -> [u32; 2] {
    use windows_sys::Win32::Globalization::{GetACP, GetOEMCP};
    let (ansi, dos) = match crate::i18n::code() {
        "uk" => (1251, 866),
        "pl" => (1250, 852),
        "zh-CN" => (936, 936),
        "ja" => (932, 932),
        "ko" => (949, 949),
        _ => (1252, 850),
    };
    let lang = if oem { dos } else { ansi };
    // SAFETY: both only return a number
    let here = unsafe { if oem { GetOEMCP() } else { GetACP() } };
    // “Use UTF-8 worldwide” in Windows: it says nothing about old texts
    [if here == UTF8 { lang } else { here }, lang]
}

/// The menu with the encodings; what was chosen: a page, or None for “Automatic”.
pub fn menu(ui: &mut eframe::egui::Ui, page: u32, by_hand: bool) -> Option<Option<u32>> {
    let mut out = None;
    let mut one = |ui: &mut eframe::egui::Ui, on: bool, label: String, to: Option<u32>| {
        let ic = if on { crate::menuicons::icon(ui.ctx(), "check", crate::menuicons::Tone::Text) } else { None };
        if crate::menuicons::item(ui, true, ic, crate::menuicons::raw(label), "").clicked() {
            out = Some(to);
            ui.close();
        }
    };
    one(ui, !by_hand, crate::i18n::t("Автоматично").into(), None);
    ui.separator();
    one(ui, by_hand && page == UTF8, "UTF-8".into(), Some(UTF8));
    for (p, name, of) in PAGES {
        one(ui, by_hand && page == *p, format!("{} ({name})", of.t()), Some(*p));
    }
    out
}

/// The encoding as a button that opens the menu: under a text whose encoding was only guessed. Somebody who sees gibberish does
/// not look for it in the menus.
pub fn button(ui: &mut eframe::egui::Ui, page: u32, by_hand: bool) -> Option<Option<u32>> {
    let label = eframe::egui::RichText::new(format!("{} ▾", crate::tr!("Кодування: {}", name(page)))).small();
    let r = ui.menu_button(label, |ui| menu(ui, page, by_hand));
    r.response.on_hover_text(crate::i18n::t("Текст нечитабельний? Виберіть інше кодування"));
    r.inner.flatten()
}

/// Which encoding fits best. The usual one is left only for one that is clearly better.
fn guess(body: &[u8], usual: [u32; 2]) -> u32 {
    let mut sample: Vec<&[u8]> = Vec::new();
    let mut len = 0;
    // every encoding here has the end of a line as it is
    for l in body.split(|b| *b == b'\n' || *b == b'\r').filter(|l| !l.is_ascii()) {
        let l = &l[..l.len().min(SAMPLE)];
        sample.push(l);
        len += l.len();
        if len >= SAMPLE {
            break;
        }
    }
    // a word or two says little: then only what cannot be read otherwise is taken for something else
    let few = sample.iter().flat_map(|l| l.iter()).filter(|b| **b >= 0x80).count() < 6;
    let mut best = (usual[0], weigh(usual[0], &sample).max(0.05) + if few { 0.6 } else { 0.2 });
    for (page, more) in std::iter::once((usual[1], 0.1)).chain(PAGES.iter().map(|p| (p.0, 0.0))) {
        // files of DOS are rare by now
        let w = weigh(page, &sample) - if [437, 850, 852, 866].contains(&page) && !usual.contains(&page) { 0.1 } else { 0.0 };
        if w >= 0.3 && w + more > best.1 {
            best = (page, w + more);
        }
    }
    best.0
}

/// The text in a code page; `None` — there are bytes that this page does not have.
fn strict(page: u32, b: &[u8]) -> Option<Vec<u16>> {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS};
    let len = i32::try_from(b.len()).ok().filter(|n| *n > 0)?;
    let mut out = vec![0u16; b.len() * 2];
    // SAFETY: both lengths are those of the slices
    let n = unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, b.as_ptr(), len, out.as_mut_ptr(), out.len() as i32) };
    out.truncate(usize::try_from(n).unwrap_or(0));
    (n > 0).then_some(out)
}

const SIMPLIFIED: &str = "的一是不了在人有我他这中大来上国个到说们为子和你地出道也时年得就那要下以生会自着去之过家学对可她里后小么心多天而能好都然没日于起还发成事只作当想看文无开手十用主行方又如前所本见经头面公同三已老从动两长知民样现分将外但身些与高意进把法此实回二理美点月明其种声全工己话儿者向情部正名定女问力机给等几很业最间新什打便位因重被走电四第门相次东政海口使教西再平真听世气信北少关并内加化由却代军产入先山五太水万市件目表单编号合司期报请您";
const TRADITIONAL: &str = "的一是不了在人有我他這中大來上國個到說們為子和你地出道也時年得就那要下以生會自著去之過家學對可她里後小麼心多天而能好都然沒日於起還發成事只作當想看文無開手十用主行方又如前所本見經頭面公同三已老從動兩長知民樣現分將外但身些與高意進把法此實回二理美點月明其種聲全工己話兒者向情部正名定女問力機給等幾很業最間新什打便位因重被走電四第門相次東政海口使教西再平真聽世氣信北少關並內加化由卻代軍產入先山五太水萬市件目表單編號合司期報請您裡";
const KOREAN: &str = "이다는의에을를고가하은도지한기로사서니습스자나리아있어그대시인일해안정수제부보장우들었했면과와게주전상구세만원여적할라것요방문으용성동년월행실합선택파설치운영체입출력번호름록경관버";
const CYRILLIC: &str = "оеаинтсвлрікупдям";
const CYRILLIC_ALL: &str = "абвгдежзийклмнопрстуфхцчшщьюяєіїґыэъё";
const GREEK: &str = "αοιετσνηυρπκλμςάέίόή";
const GREEK_ALL: &str = "αβγδεζηθικλμνξοπρστυφχψωςάέήίόύώϊϋΐΰ";
/// The letters each language adds to the Latin ones. A page serves many languages, but a text is in one of them: “é”, “č” and “ę”
/// together are French read as Central European.
const WEST: &[&str] = &["äöüßé", "éèêëàâçîïôûùœæ", "áéíóúñüçà", "áéíóúâêôãõçàü", "åäöæøé", "àèéìòùî", "áéíóúýðþæö"];
const CENTRAL: &[&str] = &["ąćęłńóśźż", "áčďéěíňóřšťúůýž", "áäčďéíľňóôšťúýž", "áéíóöőúüű", "ăâîşţ", "čćđšž", "äöüßé"];
/// “«” and “»” of the other pages are “Ť” and “ť” in ISO-8859-2: these letters prove nothing there.
const CENTRAL_ISO: &[&str] = &["ąćęłńóśźż", "áčďéěíňóřšúůýž", "čćđšž"];
const TURKISH: &[&str] = &["ğşıçöüâîûi̇"];

/// How well a text fits its encoding, for one letter: 1 — as in a usual text, below 0 — gibberish.
fn weigh(page: u32, sample: &[&[u8]]) -> f32 {
    let (mut sum, mut n) = (0.0f32, 0.0f32);
    let mut lines = Vec::new();
    for l in sample {
        // a very long line is cut anywhere, also in the middle of a hieroglyph
        match strict(page, l).or_else(|| (l.len() == SAMPLE).then(|| strict(page, &l[..l.len() - 1])).flatten()) {
            Some(t) => lines.push((t, *l)),
            // a line that cannot be read at all
            None => {
                let k = l.iter().filter(|b| **b >= 0x80).count() as f32;
                sum -= k;
                n += k;
            }
        }
    }
    let (more, k) = match page {
        932 | 936 | 949 | 950 | 20932 => lines.iter().fold((0.0, 0.0), |a, (t, raw)| add(a, hieroglyphs(page, t, raw))),
        1252 | 850 | 437 => latin(&lines, WEST),
        1250 | 852 => latin(&lines, CENTRAL),
        28592 => latin(&lines, CENTRAL_ISO),
        1254 => latin(&lines, TURKISH),
        _ => {
            // a text all in capitals: they stand for small letters then
            let small = lines.iter().any(|(t, _)| letters(t).any(|c| !c.is_ascii() && c.is_lowercase()));
            lines.iter().fold((0.0, 0.0), |a, (t, _)| {
                add(a, match page {
                    1251 | 866 | 21866 | 20866 | 1253 => alphabet(t, small, if page == 1253 { (GREEK, GREEK_ALL) } else { (CYRILLIC, CYRILLIC_ALL) }),
                    // the page of this Windows that nothing is known about
                    _ => other(t),
                })
            })
        }
    };
    sum += more;
    n += k;
    if n == 0.0 { 0.0 } else { sum / n }
}

fn add(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0 + b.0, a.1 + b.1)
}

fn letters(t: &[u16]) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(t.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}'))
}

/// Chinese, Japanese and Korean: how many of the characters are among the most used ones, and whether the others stand in the
/// main part of the table.
fn hieroglyphs(page: u32, t: &[u16], raw: &[u8]) -> (f32, f32) {
    let common = match page {
        936 => SIMPLIFIED,
        950 => TRADITIONAL,
        949 => KOREAN,
        _ => "",
    };
    let (mut sum, mut n, mut i) = (0.0, 0.0, 0);
    let mut many = fillers(t).into_iter();
    // one or two bytes for every character
    for c in letters(t) {
        let Some(&b) = raw.get(i) else { break };
        let one = b < 0x80 || page == 932 && (0xA1..=0xDF).contains(&b);
        let next = raw.get(i + 1).copied().unwrap_or(0);
        let many = many.next().unwrap_or_default();
        i += if one { 1 } else { 2 };
        // (frames of Chinese .bat files)
        if c.is_ascii() || matches!(c as u32, 0x2500..=0x259F) {
            continue;
        }
        n += 1.0;
        let japanese = matches!(page, 932 | 20932);
        let main = match page {
            936 => (0xB0..=0xD7).contains(&b) && next >= 0xA1,
            950 => (0xA4..=0xC6).contains(&b),
            949 => (0xB0..=0xC8).contains(&b) && next >= 0xA1,
            932 => (0x88..=0x98).contains(&b),
            _ => (0xB0..=0xCF).contains(&b),
        };
        sum += match c as u32 {
            _ if many => {
                n -= 1.0;
                0.0
            }
            _ if one => -0.5,
            0x3041..=0x30FF => if japanese { 1.0 } else { -0.3 },
            0x3000..=0x3020 | 0xFF01..=0xFF5E | 0x2010..=0x2026 | 0xB7 => 0.4,
            _ if common.contains(c) => 1.0,
            _ if main => 0.4,
            _ => -0.6,
        };
    }
    (sum, n)
}

const SIGNS: &str = "«»„“”‘’–—…№§©®°·•€×\u{a0}";

/// A quotation mark, a dash, dots: whether they stand where such signs stand. In another encoding these bytes are letters.
fn sign(last: char, c: char, next: char) -> f32 {
    let (after, before) = (last.is_alphanumeric() || ".,!?)}]%\"”’»…".contains(last), next.is_alphanumeric() || "{([\"$%\\/.<„«‘’“".contains(next));
    let right = match c {
        '’' | '‘' => after || before,
        '„' | '«' => !after && (before || next == '\u{a0}'),
        '“' => after != before,
        '”' | '»' => (after || last == '\u{a0}') && !before,
        '–' | '—' => last == next || last.is_whitespace() || last.is_ascii_digit(),
        '…' => !next.is_alphabetic(),
        '\u{a0}' => !last.is_whitespace() || !next.is_whitespace(),
        _ => return 0.3,
    };
    if right { 0.9 } else { -0.3 }
}

/// The lines and blocks that DOS programs drew frames and pictures with. One by itself says nothing, several in a row say that the
/// encoding is right; beside a letter they are a letter of another encoding.
fn frame(last: char, c: char, next: char) -> Option<f32> {
    let is = |c: char| matches!(c as u32, 0x2500..=0x259F);
    (is(c) || c == '¦').then_some(if last.is_alphabetic() || next.is_alphabetic() {
        -1.0
    // (only these fill a row)
    } else if is(c) && is(last) && is(next) && (c != last || "═─█▄▀░▒▓".contains(c)) {
        0.5
    } else {
        0.0
    })
}

/// Which letters say nothing: the same one four times or more, a filler (“ХХХХ”) or a line of a frame read as letters (“═══” is
/// “ммм” in KOI8, that of a Chinese file “ĘTĘTĘT” in CP852). All of the row, also its first letters: a file may hold nothing else.
fn fillers(t: &[u16]) -> Vec<bool> {
    let mut out = Vec::new();
    // the letter of the row, where it stood, how many ASCII letters came since
    let (mut row, mut at, mut gap) = (' ', Vec::new(), 0);
    for (i, c) in letters(t).chain([' ']).enumerate() {
        out.push(false);
        if c.is_ascii() {
            gap += 1;
        }
        if gap > 1 || !c.is_ascii() && c != row {
            if at.len() > 3 && row.is_alphabetic() {
                at.iter().for_each(|&k: &usize| out[k] = true);
            }
            at.clear();
            row = ' ';
        }
        if !c.is_ascii() {
            (row, gap) = (c, 0);
            at.push(i);
        }
    }
    if at.len() > 3 && row.is_alphabetic() {
        at.iter().for_each(|&k| out[k] = true);
    }
    out
}

/// A language with an alphabet of its own (Cyrillic, Greek).
fn alphabet(t: &[u16], small: bool, (common, all): (&str, &str)) -> (f32, f32) {
    let (mut sum, mut n, mut last) = (0.0, 0.0, ' ');
    let mut many = fillers(t).into_iter();
    let mut it = letters(t).peekable();
    let mut row = 0;
    while let Some(c) = it.next() {
        let many = many.next().unwrap_or_default();
        row = if !many { 0 } else if last == c { row + 1 } else { 1 };
        let next = it.peek().copied().unwrap_or(' ');
        let frame = frame(last, c, next);
        if !c.is_ascii() && frame != Some(0.0) {
            n += 1.0;
            let low = c.to_lowercase().next().unwrap_or(c);
            sum += if let Some(w) = frame {
                w
            // never for this encoding; three of them are enough against it (pictures out of blocks are “ЬЬЬЬ ЫЫЫЫ”)
            } else if many {
                n -= if row > 3 { 1.0 } else { 0.0 };
                0.0
            } else if SIGNS.contains(c) {
                sign(last, c, next)
            } else if !all.contains(low) {
                -1.0
            } else if last.is_ascii_alphabetic() || next.is_ascii_alphabetic() {
                -0.8
            // a letter by itself says little: “à” is “а” here
            } else if !last.is_alphabetic() && !next.is_alphabetic() {
                0.2
            } else {
                let w: f32 = if common.contains(low) { 1.0 } else if "фщєґыэъёюцх".contains(low) { 0.2 } else if "ΐΰϊϋ".contains(low) { -0.5 } else { 0.5 };
                match c.is_uppercase() {
                    true if !small => w - 0.15,
                    true if last.is_lowercase() => -1.0,
                    true => w.min(0.5),
                    false => w,
                }
            };
        }
        last = c;
    }
    (sum, n)
}

/// The encoding of this Windows when it is none of the known ones (Hebrew, Arabic, Thai, Baltic, Vietnamese): letters of another
/// alphabet together, or single ones among Latin letters.
fn other(t: &[u16]) -> (f32, f32) {
    let (mut sum, mut n, mut last) = (0.0, 0.0, ' ');
    let mut it = letters(t).peekable();
    while let Some(c) = it.next() {
        let next = it.peek().copied().unwrap_or(' ');
        if !c.is_ascii() && frame(last, c, next) != Some(0.0) {
            n += 1.0;
            let latin = matches!(c as u32, 0xC0..=0x24F | 0x300..=0x36F | 0x1E00..=0x1EFF);
            let beside = last.is_ascii_alphabetic() || next.is_ascii_alphabetic();
            sum += match c as u32 {
                _ if SIGNS.contains(c) => 0.3,
                // the vowel signs of Hebrew are hardly ever written, those of Arabic and Thai are no letters for Rust
                0x5D0..=0x5EA | 0x600..=0x6FF | 0xE00..=0xE7F => if beside { -0.5 } else { 0.9 },
                _ if latin && beside => 0.9,
                _ => -1.0,
            };
        }
        last = c;
    }
    (sum, n)
}

/// Languages that add a few letters to the Latin ones: these stand among them. The language that fits best counts.
fn latin(lines: &[(Vec<u16>, &[u8])], own: &[&str]) -> (f32, f32) {
    let consonant = |c: char| c.is_ascii_alphabetic() && !"aeiouyAEIOUY".contains(c);
    let mut sums = vec![0.0f32; own.len()];
    let mut n = 0.0;
    for (t, _) in lines {
        let (mut last, mut run, mut many) = (' ', 0, fillers(t).into_iter());
        let mut it = letters(t).peekable();
        while let Some(c) = it.next() {
            run = if c.is_alphabetic() && !c.is_ascii() { run + 1 } else { 0 };
            let many = many.next().unwrap_or_default();
            let next = it.peek().copied().unwrap_or(' ');
            let frame = frame(last, c, next);
            if !c.is_ascii() && frame != Some(0.0) {
                let low = c.to_lowercase().next().unwrap_or(c);
                let beside = last.is_ascii_alphabetic() || next.is_ascii_alphabetic();
                let all = if frame.is_some() {
                    frame
                } else if many {
                    Some(0.0)
                } else if SIGNS.contains(c) {
                    Some(sign(last, c, next))
                } else if "¿¡".contains(c) {
                    Some(if last.is_alphabetic() || !next.is_alphabetic() { -1.0 } else { 0.9 })
                } else if !c.is_alphabetic() || run > 2 || c.is_uppercase() && last.is_lowercase() {
                    Some(-1.0)
                // “ñ” of “niño” is “ń” in the other page, which never stands before a vowel
                // and “ş” of Turkish is “þ”, which begins words in Icelandic
                // French “après, modèle” is “aprčs, modčle”; “¿Q” is “żQ”
                } else if low == 'ń' && "aeiou".contains(next)
                    || low == 'þ' && last.is_alphabetic()
                    || low == 'č' && consonant(last) && consonant(next)
                    || low == 'ż' && c.is_lowercase() && next.is_uppercase()
                {
                    Some(-1.5)
                } else {
                    None
                };
                // these are the same in all the Latin encodings and do not tell one from another
                let much = if "áâäçéëíîóôöúüýß".contains(low) { 0.1 } else { 1.0 };
                n += much;
                for (sum, own) in sums.iter_mut().zip(own) {
                    *sum += much * all.unwrap_or(if !own.contains(low) { -1.5 } else if beside { 1.0 } else { 0.3 });
                }
            }
            last = c;
        }
    }
    (sums.into_iter().fold(f32::MIN, f32::max), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(page: u32, s: &str) -> Vec<u8> {
        use windows_sys::Win32::Globalization::WideCharToMultiByte;
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = vec![0u8; s.len() * 2 + 2];
        let n = unsafe { WideCharToMultiByte(page, 0, w.as_ptr(), w.len() as i32, out.as_mut_ptr(), out.len() as i32, std::ptr::null(), std::ptr::null_mut()) };
        out.truncate(n as usize);
        out
    }

    const UA: [u32; 2] = [1251, 1251];
    const EN: [u32; 2] = [1252, 1252];
    const CN: [u32; 2] = [936, 936];
    const PL: [u32; 2] = [1250, 1250];

    const TEXTS: &[(u32, &str)] = &[
        (1251, "Договір оренди квартири\r\nОрендар сплачує кошти щомісяця до п’ятого числа. Їжак і ґава жили біля ставка."),
        (1251, "ДОГОВІР ОРЕНДИ № 15"),
        (1251, "Привіт"),
        (1251, "Список покупок: хліб, молоко, сир «Гауда», 2 кг картоплі"),
        (1251, "Звіт про роботу відділу v2.0 (Excel), Windows 11, файл report.xls"),
        (1251, "Щось зовсім інше: об’єднання, ґудзик, п’ять, їхній дощ"),
        (866, "Договiр оренди квартири\r\nСписок файлiв на диску C: та опис програми, яку треба завантажити"),
        (21866, "Привіт усім! Це лист зі старої поштової скриньки, його написано дуже давно."),
        (1252, "Übergröße für Fußgänger: schöne Grüße aus Köln, Straße 5"),
        (1252, "El niño comió una manzana en la montaña; mañana será otro día"),
        (1252, "Le garçon a mangé une crêpe à la fête de l'école, voilà"),
        (1252, "Não há informação sobre a situação das eleições"),
        (1250, "Zażółć gęślą jaźń, proszę wysłać książkę do Łodzi"),
        (1250, "Příliš žluťoučký kůň úpěl ďábelské ódy, děkuji"),
        (852, "Zażółć gęślą jaźń, proszę wysłać książkę do Łodzi"),
        (850, "Übergröße für Fußgänger: schöne Grüße aus Köln, Straße 5"),
        (1253, "Καλημέρα κόσμε, αυτό είναι ένα παλιό κείμενο από τον υπολογιστή"),
        (1254, "Işık doğudan yükselir, güneşli bir gün başlıyor; teşekkür ederim"),
        (936, "你好，这是一个旧的文本文件。请把它放在桌面上，然后打开看看。"),
        (936, "合同编号：2005-13\r\n甲方：北京电子有限公司\r\n乙方：上海贸易公司"),
        (936, "游戏安装说明\r\n1. 运行 setup.exe\r\n2. 选择安装目录\r\n3. 输入序列号"),
        (950, "你好，這是一個舊的文字檔案。請把它放在桌面上，然後打開看看。"),
        (950, "遊戲安裝說明\r\n1. 執行 setup.exe\r\n2. 選擇安裝目錄"),
        (932, "これは古いテキストファイルです。デスクトップに置いて開いてください。"),
        (932, "ゲームのインストール方法\r\n1. setup.exe を実行します"),
        (20932, "これは古いテキストファイルです。デスクトップに置いて開いてください。"),
        (949, "안녕하세요. 이것은 오래된 텍스트 파일입니다. 바탕 화면에 놓고 열어 보세요."),
        (949, "게임 설치 방법\r\n1. setup.exe 를 실행합니다"),
    ];

    #[test]
    fn encodings_are_found() {
        let mut bad = Vec::new();
        for at in [UA, EN, CN, PL, [932, 932], [949, 949], [1252, 1251]] {
            for (page, s) in TEXTS {
                let b = bytes(*page, s);
                let got = guess(&b, at);
                // what is read is what matters: a short text may be the same in two encodings
                if read(&b, got) != *s {
                    let all: Vec<_> = PAGES.iter().map(|p| (p.1, (weigh(p.0, &[&b]) * 100.0) as i32)).filter(|x| x.1 > 20).collect();
                    bad.push(format!("at {at:?} {page} → {got}: {} | {all:?}", read(&b, got).chars().take(30).collect::<String>()));
                }
            }
        }
        assert!(bad.is_empty(), "{} wrong\n{}", bad.len(), bad.join("\n"));
    }

    /// Thousands of real texts: the ones of Teka itself. At home every line has to be right, elsewhere a few lines together.
    #[test]
    fn texts_of_teka() {
        let of = |file: &str, code: &str| -> Vec<String> {
            let s = std::fs::read_to_string(format!("{}/assets/lang/{file}.txt", env!("CARGO_MANIFEST_DIR"))).unwrap();
            s.lines().filter_map(|l| l.strip_prefix(&format!("{code}: "))).map(str::to_string).collect()
        };
        let (mut report, mut wrong) = (String::new(), 0);
        for (page, texts) in [(1251, of("en", "uk")), (866, of("en", "uk")), (1252, of("de", "de")), (1252, of("fr", "fr")), (1252, of("es", "es")), (1250, of("pl", "pl")), (852, of("pl", "pl")), (936, of("zh-CN", "zh-CN"))] {
            // only what the encoding has at all
            let texts: Vec<_> = texts.into_iter().filter(|t| !t.is_ascii() && read(&bytes(page, t), page) == *t).collect();
            assert!(texts.len() > 500, "{page} {}", texts.len());
            for (at, many) in [([page, page], 1), (UA, 1), (EN, 1), (CN, 1), (UA, 8), (EN, 8), (CN, 8), (PL, 8), (UA, 60), (EN, 60), (CN, 60), (PL, 60)] {
                let (mut n, mut bad, mut some) = (0, 0, Vec::new());
                for t in texts.chunks(many) {
                    let t = t.join("\n");
                    let b = bytes(page, &t);
                    let got = guess(&b, at);
                    n += 1;
                    if read(&b, got) != t {
                        bad += 1;
                        if some.len() < 6 { some.push(format!("{} “{}”", name(got), t.chars().take(40).collect::<String>())); }
                    }
                }
                let part = bad as f64 * 100.0 / n as f64;
                // French and Spanish differ from Central European ones by a letter or two in some lines
                let limit = match many { 60 if at == PL && page == 1252 => 20.0, 60 => 0.0, 8 if at == PL && page == 1252 => 40.0, 8 => 3.0, _ if at[0] == page => 0.5, _ => 100.0 };
                wrong += (part > limit) as u32;
                report += &format!("{} at {}, by {many}: {bad} of {n} ({part:.1} %) {some:?}\n", name(page), name(at[0]));
            }
        }
        assert!(wrong == 0, "{report}");
    }

    /// What was read rightly before there was any guessing: menus of .bat files in frames, tables of “¦”, other countries.
    #[test]
    fn frames_and_other_pages() {
        let line = "═".repeat(50);
        let dos = [866, 866];
        for s in [
            format!("echo {line}\r\necho   Встановлення програми\r\necho {line}"),
            format!("echo {line}\r\necho Встановлення програми, зачекайте\r\necho Не закривайте це вiкно\r\necho {line}"),
            "echo ╔══════════╗\r\necho ║ 1. Копiя ║\r\necho ║ 2. Вихiд ║\r\necho ╚══════════╝".into(),
            format!("echo {}\r\necho Готово", "─".repeat(30)),
            format!("echo {}\r\necho Готово", "█".repeat(30)),
            format!("echo {line}"),
            line.clone(),
        ] {
            let b = bytes(866, &s);
            assert_eq!(read(&b, guess(&b, dos)), s);
        }
        let s = format!("echo {line}\r\necho Install\r\necho {line}");
        let b = bytes(437, &s);
        assert_eq!(read(&b, guess(&b, [437, 850])), s);
        // a Chinese menu in a frame, a picture out of blocks (.nfo) and a Polish letter from Linux
        for (page, at, s) in [
            (936, dos, format!("@echo off\r\necho {line}\r\necho    欢迎使用安装程序\r\necho    1. 开始安装   2. 退出程序\r\necho {line}")),
            (437, UA, "  ▄▄▄▄▄   ▄▄▄▄   ▀▀▀█▀▀▀\r\n ██▀▀▀██ ██▀▀██     █\r\n ██▄▄▄██ ██▄▄██     █\r\n ░▒▓ Release notes ▓▒░\r\n ╔════════════╗\r\n ║ Install.   ║\r\n ╚════════════╝".into()),
            (28592, UA, "Dzień dobry, proszę wysłać książkę do Łodzi, żeby zdążyć przed świętami".into()),
            (28592, PL, "Dzień dobry, proszę wysłać książkę do Łodzi, żeby zdążyć przed świętami".into()),
        ] {
            let b = bytes(page, &s);
            assert_eq!(read(&b, guess(&b, at)), s, "{page} at {at:?}");
        }
        let s = "ХХХХ ХХХХ ХХХХ\r\nДата: ХХ.ХХ.ХХХХ";
        let b = bytes(1251, s);
        assert_eq!(read(&b, guess(&b, UA)), s);
        let s = "¦ 12 ¦ 15 ¦ 18 ¦\r\n¦ 7 ¦ 9 ¦ 11 ¦\r\n¦ так ¦ ні ¦ - ¦";
        let b = bytes(1251, s);
        assert_eq!(read(&b, guess(&b, UA)), s);
        // on such a PC its own language comes first; others may have to be chosen by hand
        for (page, s) in [
            (1255, "שלום עולם, זה קובץ טקסט ישן מהמחשב"),
            (1256, "مرحبا بالعالم، هذا ملف نصي قديم من الحاسوب"),
            (874, "สวัสดีชาวโลก นี่คือไฟล์ข้อความเก่า"),
            (1257, "Sveikas pasauli, čia senas tekstinis failas, žąsys ir šuo"),
        ] {
            let b = bytes(page, s);
            assert_eq!(read(&b, guess(&b, [page, 1252])), s);
        }
        // a line without an end, cut in the middle of a hieroglyph
        let b = [b"x".to_vec(), bytes(936, &"请把它放在桌面上，然后打开看看。".repeat(2000))].concat();
        assert_eq!(guess(&b, UA), 936);
    }

    #[test]
    fn words_that_look_like_unicode() {
        if here() != 1251 {
            return; // elsewhere such a file is something else
        }
        for w in ["Ні", "дії", "ТІ", "ЦІ", "Рік", "Ні\r\n", "ВІ", "ЖІ", "тієї"] {
            assert_eq!(decode(&bytes(1251, w), false).unwrap().text, w);
        }
        for w in ["Ні", "é", "ї", "日", "ș", "€", "ґ", "Ωμέγα", "қ а", "한", "m²", "5³", "²x"] {
            let d = decode(w.as_bytes(), false).unwrap();
            assert_eq!((d.text.as_str(), d.page), (w, UTF8), "{w}");
        }
    }

    #[test]
    fn unicode_stays() {
        let ok = |b: &[u8], page: u32, guessed: bool, text: &str| {
            let d = decode(b, false).unwrap();
            assert_eq!((d.page, d.guessed, d.text.as_str()), (page, guessed, text));
        };
        ok("Привіт, 你好".as_bytes(), UTF8, false, "Привіт, 你好");
        ok(b"only ascii", UTF8, false, "only ascii");
        ok(&[0xFF, 0xFE, b'h', 0, b'i', 0], UTF16LE, false, "hi");
        ok(&[0xFE, 0xFF, 0, b'h', 0, b'i'], UTF16BE, false, "hi");
        for w in ["Рік", "РІК", "Сік", "Ніс", "Рід", "ВІН", "Ґава", "Їжак", "Ні", "Так"] {
            assert_eq!(read(&bytes(1251, w), guess(&bytes(1251, w), UA)), w);
            assert!(std::str::from_utf8(&bytes(1251, w)).is_ok() || !nearly_utf8(&bytes(1251, w)), "{w}");
        }
        ok("Привіт".as_bytes().split_last().unwrap().1, UTF8, true, "Приві\u{FFFD}");
        assert!(decode(&[0, 1, 2, 0], false).is_none());
        // a log in UTF-8 with one line of another program
        let mut b = "Рядок журналу, все гаразд\n".repeat(20).into_bytes();
        b.extend_from_slice(&[0xD2, 0xE5, b'\n']);
        assert!(decode(&b, false).unwrap().text.starts_with("Рядок журналу"));
        // whatever the bytes are, there is a text
        for a in 0x80..=0xFFu8 {
            for b in [b'a', 0x40, 0x9F, 0xE0, 0xFF] {
                assert!(!decode(&[a, b, b'\n', a], false).unwrap().text.is_empty());
            }
        }
    }

    /// A long source or log with one word at its end, and a damaged byte in a big text.
    #[test]
    fn far_letters_and_damage() {
        let mut b = b"let x = 1; // nothing here\n".repeat(20_000);
        b.extend(bytes(936, "// 这是一个说明，请不要修改这个文件\n"));
        assert_eq!(guess(&b, UA), 936);
        let mut b = bytes(932, &"これは古いテキストファイルです。\n".repeat(50));
        b[33] = 0xFF;
        assert_eq!(guess(&b, UA), 932);
        let t = std::time::Instant::now();
        let big = bytes(1251, &"Договір оренди квартири, орендар сплачує кошти.\n".repeat(80_000));
        assert_eq!(guess(&big, CN), 1251);
        assert!(t.elapsed().as_millis() < 1500, "{:?}", t.elapsed());
    }
}
