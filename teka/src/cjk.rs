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

/// Font files for the characters (the first one found): (name, file).
fn files(k: u8) -> &'static [(&'static str, &'static str)] {
    match k {
        KANA => &[("cjk-jp", "YuGothR.ttc"), ("cjk-jp", "meiryo.ttc"), ("cjk-jp", "msgothic.ttc")],
        HAN => &[("cjk-zh", "msyh.ttc"), ("cjk-zh", "simsun.ttc")],
        _ => &[("cjk-ko", "malgun.ttf"), ("cjk-ko", "gulim.ttc")],
    }
}

/// Every frame: add fonts for the characters that have appeared (in the window thread, once per font).
pub fn apply(ctx: &egui::Context) {
    let want = SEEN.load(Relaxed) & !LOADED.load(Relaxed);
    if want == 0 {
        return;
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for k in [KANA, HAN, HANGUL] {
        if want & k == 0 {
            continue;
        }
        LOADED.fetch_or(k, Relaxed);
        for (name, file) in files(k) {
            let Ok(b) = std::fs::read(format!("{windir}\\Fonts\\{file}")) else { continue };
            let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
                .into_iter()
                .map(|family| egui::epaint::text::InsertFontFamily { family, priority: egui::epaint::text::FontPriority::Lowest })
                .collect();
            // these fonts have a taller ascent: without a shift the characters stand higher than the Latin ones next
            // to them
            let data = egui::FontData::from_owned(b).tweak(egui::FontTweak { y_offset_factor: 0.22, ..Default::default() });
            ctx.add_font(egui::epaint::text::FontInsert::new(name, data, families));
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
}
