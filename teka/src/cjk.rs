//! Windows fonts for Japanese, Chinese and Korean names (0.46.7). egui's fonts do not have these characters — boxes
//! are shown instead. A font is read from `%WINDIR%\Fonts` only when such a character turned up in the name of a
//! file or folder (`note`), and is added as a fallback (`apply`, in the window thread): start-up is not slowed down,
//! and memory (≈ 5–20 MB per font) goes only to those needed.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// Japanese kana.
const KANA: u8 = 1;
/// Ideographs (Chinese, Japanese kanji).
const HAN: u8 = 2;
/// Korean hangul.
const HANGUL: u8 = 4;

/// Which characters have already turned up and which ones already have fonts.
static SEEN: AtomicU8 = AtomicU8::new(0);
static LOADED: AtomicU8 = AtomicU8::new(0);

fn kind(c: char) -> u8 {
    match c as u32 {
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => KANA,
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F => HAN,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => HANGUL,
        _ => 0,
    }
}

/// A name appeared in a list or the tree: remember whether it has such characters.
pub fn note(s: &str) {
    // Latin and Cyrillic — without going through the characters
    if s.is_ascii() || s.chars().all(|c| (c as u32) < 0x1100) {
        return;
    }
    let mut k = 0;
    for c in s.chars() {
        k |= kind(c);
    }
    if k & !SEEN.load(Relaxed) != 0 {
        SEEN.fetch_or(k, Relaxed);
        crate::win::wake();
    }
}

/// egui asks here about a character that no font has, whatever text it stands in: a document, a message, a field being
/// typed into (until 0.58 only names of files asked for their font). The font itself is added by `apply` in the next frame.
/// Nothing of egui may be called in here, not even `request_repaint` (`win::wake`): its lock is held, and the window hung.
pub fn ask_for_missing(ctx: &egui::Context) {
    let ask = |r: &egui::epaint::text::FallbackRequest<'_>| -> Option<egui::epaint::text::FontInsert> {
        SEEN.fetch_or(r.cluster.chars().fold(0, |k, c| k | kind(c)), Relaxed);
        None
    };
    ctx.set_font_providers(vec![std::sync::Arc::new(ask)]);
}

/// The end of a frame: a character without a font has turned up in it, so one more frame, with the font.
pub fn frame_end(ctx: &egui::Context) {
    if SEEN.load(Relaxed) & !LOADED.load(Relaxed) != 0 {
        ctx.request_repaint();
    }
}

/// Font files for the characters (the first one found): (name, file).
fn files(k: u8) -> &'static [(&'static str, &'static str)] {
    match k {
        KANA => &[("cjk-jp", "YuGothR.ttc"), ("cjk-jp", "meiryo.ttc"), ("cjk-jp", "msgothic.ttc")],
        HAN => &[("cjk-zh", "msyh.ttc"), ("cjk-zh", "simsun.ttc")],
        _ => &[("cjk-ko", "malgun.ttf"), ("cjk-ko", "gulim.ttc")],
    }
}

/// Vertical metrics of a font face in em: ascent, descent (negative), leading. Chosen as `skrifa` does it in
/// epaint: the typo metrics when `USE_TYPO_METRICS` is set, otherwise hhea, and the typo or win metrics when hhea
/// is empty.
fn metrics(b: &[u8]) -> Option<(f32, f32, f32)> {
    let u16_at = |at: usize| b.get(at..at + 2).map(|s| u16::from_be_bytes([s[0], s[1]]));
    let i16_at = |at: usize| u16_at(at).map(|v| v as i16);
    let u32_at = |at: usize| b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    // a collection (.ttc): the first face (index 0, as `FontData::from_owned` asks)
    let base = if b.starts_with(b"ttcf") { u32_at(12)? as usize } else { 0 };
    let (mut head, mut hhea, mut os2) = (None, None, None);
    for i in 0..u16_at(base + 4)? as usize {
        let rec = base + 12 + i * 16;
        match b.get(rec..rec + 4)? {
            b"head" => head = Some(u32_at(rec + 8)? as usize),
            b"hhea" => hhea = Some(u32_at(rec + 8)? as usize),
            b"OS/2" => os2 = Some(u32_at(rec + 8)? as usize),
            _ => {}
        }
    }
    let upem = u16_at(head? + 18).filter(|u| *u > 0)? as f32;
    let typo = |o: usize| -> Option<(f32, f32, f32)> { Some((i16_at(o + 68)? as f32, i16_at(o + 70)? as f32, i16_at(o + 72)? as f32)) };
    let hhea_m = |o: usize| -> Option<(f32, f32, f32)> { Some((i16_at(o + 4)? as f32, i16_at(o + 6)? as f32, i16_at(o + 8)? as f32)) };
    let mut m = None;
    if os2.is_some_and(|o| u16_at(o + 62).is_some_and(|f| f & 0x80 != 0)) {
        m = os2.and_then(typo);
    }
    if m.is_none() {
        m = hhea.and_then(hhea_m);
        if m.is_none_or(|(a, d, _)| a == 0.0 && d == 0.0) {
            m = os2.and_then(|o| typo(o).filter(|(a, d, _)| *a != 0.0 || *d != 0.0));
            if m.is_none() {
                m = os2.and_then(|o| Some((u16_at(o + 74)? as f32, -(u16_at(o + 76)? as f32), 0.0)));
            }
        }
    }
    let (a, d, g) = m?;
    Some((a / upem, d / upem, g / upem))
}

/// The shift (fraction of the font size) that puts the glyphs of a fallback face on the baseline of the main
/// font. epaint centres the line box of each face in the row (`0.5 * (font_height - font_face_height)`), so the
/// difference of the ascents and of the half row heights is what has to be added. One constant cannot fit all:
/// Microsoft YaHei needs ≈ 0.016 by Segoe UI, Yu Gothic ≈ 0.335, and by the monospace Hack their signs differ.
fn offset_factor(main: (f32, f32, f32), face: (f32, f32, f32)) -> f32 {
    let row = |(a, d, g): (f32, f32, f32)| a - d + g;
    main.0 - face.0 - 0.5 * (row(main) - row(face))
}

/// Every frame: add fonts for the characters that have appeared (in the window thread, once per font).
pub fn apply(ctx: &egui::Context) {
    let want = SEEN.load(Relaxed) & !LOADED.load(Relaxed);
    if want != 0 {
        LOADED.fetch_or(want, Relaxed);
        add(ctx, want);
    }
}

/// The same for an egui of its own, without a window (`paper.rs`): `have` — the fonts it has got. True — there are new ones.
pub fn add_missing(ctx: &egui::Context, have: &mut u8) -> bool {
    let want = SEEN.load(Relaxed) & !*have;
    if want != 0 {
        *have |= want;
        add(ctx, want);
    }
    want != 0
}

fn add(ctx: &egui::Context, want: u8) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    // the main fonts of the two families (see `setup_style` and egui's defaults): Segoe UI and Hack
    let segoe_file = "segoeui.ttf";
    let segoe = std::fs::read(format!("{windir}\\Fonts\\{segoe_file}")).ok();
    let prop_main = segoe.as_deref().and_then(metrics).unwrap_or((0.9320, -0.1890, 0.0280)); // Ubuntu-Light
    let mono_main = (0.9282, -0.2358, 0.0); // Hack
    // the first font that has a character draws it: Chinese texts want the Chinese one before the Japanese, which has only
    // a part of the simplified characters, and the words looked patched
    let order = if crate::i18n::code().starts_with("zh") { [HAN, KANA, HANGUL] } else { [KANA, HAN, HANGUL] };
    for k in order {
        if want & k == 0 {
            continue;
        }
        for (name, file) in files(k) {
            let Ok(b) = std::fs::read(format!("{windir}\\Fonts\\{file}")) else { continue };
            let data = egui::FontData::from_owned(b);
            let face = metrics(data.bytes()).unwrap_or((1.0, -0.25, 0.0));
            for (font_name, family, main) in [
                (name.to_string(), egui::FontFamily::Proportional, prop_main),
                (format!("{name}-mono"), egui::FontFamily::Monospace, mono_main),
                // bold text of documents: the usual characters, but not boxes
                (format!("{name}-bold"), egui::FontFamily::Name(crate::docview::BOLD.into()), prop_main),
            ] {
                let families = vec![egui::epaint::text::InsertFontFamily { family, priority: egui::epaint::text::FontPriority::Lowest }];
                let data = data.clone().tweak(egui::FontTweak { y_offset_factor: offset_factor(main, face), ..Default::default() });
                ctx.add_font(egui::epaint::text::FontInsert::new(&font_name, data, families));
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn kinds() {
        use super::*;
        assert_eq!(kind('あ'), KANA);
        assert_eq!(kind('カ'), KANA);
        assert_eq!(kind('漢'), HAN);
        assert_eq!(kind('한'), HANGUL);
        assert_eq!(kind('ї'), 0);
        note("写真_2024.jpg");
        assert_ne!(SEEN.load(Relaxed) & HAN, 0);
    }

    #[test]
    fn damaged_fonts() {
        use super::*;
        // a font with nothing but the tables asked for; `upem` is at 60 + 18
        let mut f = vec![0u8; 200];
        f[5] = 2;
        for (i, (tag, at)) in [(b"head", 60u8), (b"hhea", 120)].iter().enumerate() {
            f[12 + i * 16..16 + i * 16].copy_from_slice(*tag);
            f[12 + i * 16 + 11] = *at;
        }
        f[78..80].copy_from_slice(&1000u16.to_be_bytes());
        f[124..126].copy_from_slice(&900i16.to_be_bytes());
        assert_eq!(metrics(&f), Some((0.9, 0.0, 0.0)));
        for n in 0..f.len() {
            metrics(&f[..n]);
        }
        f[78..80].fill(0);
        assert_eq!(metrics(&f), None, "a division by nothing");
        f.fill(255);
        metrics(&f);
    }

    #[test]
    fn offset_factor_math() {
        use super::*;
        // Segoe UI and Microsoft YaHei metrics in em: the shift that puts them on one baseline is ≈ 0.016, not 0.22
        let segoe = (1.0791, -0.2510, 0.0);
        let yahei = (1.0581, -0.2617, 0.0);
        let f = offset_factor(segoe, yahei);
        assert!((f - 0.01585).abs() < 0.0005, "{f}");
    }
}
