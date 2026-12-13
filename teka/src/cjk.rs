//! Шрифти Windows для японських, китайських і корейських назв (0.46.7). У шрифтах egui цих знаків
//! немає — замість них квадратики. Шрифт читається з `%WINDIR%\Fonts` лише тоді, коли такий знак
//! трапився в назві файлу чи теки (`note`), і додається як запасний (`apply`, у потоці вікна):
//! запуск не сповільнюється, а пам'ять (≈ 5–20 МБ на шрифт) іде лише на ті, що потрібні.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// Японська кана.
const KANA: u8 = 1;
/// Ієрогліфи (китайські, японські кандзі).
const HAN: u8 = 2;
/// Корейська хангиль.
const HANGUL: u8 = 4;

/// Які знаки вже траплялися й для яких шрифти вже додано.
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

/// Назва з'явилася в списку чи дереві: запам'ятати, чи є в ній такі знаки.
pub fn note(s: &str) {
    // латиниця й кирилиця — без перебору знаків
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

/// Файли шрифтів для знаків (перший знайдений): (назва, файл).
fn files(k: u8) -> &'static [(&'static str, &'static str)] {
    match k {
        KANA => &[("cjk-jp", "YuGothR.ttc"), ("cjk-jp", "meiryo.ttc"), ("cjk-jp", "msgothic.ttc")],
        HAN => &[("cjk-zh", "msyh.ttc"), ("cjk-zh", "simsun.ttc")],
        _ => &[("cjk-ko", "malgun.ttf"), ("cjk-ko", "gulim.ttc")],
    }
}

/// Щокадру: додати шрифти для знаків, що з'явилися (у потоці вікна, один раз на шрифт).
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
            // у цих шрифтів вищий верхній виступ: без зсуву знаки стоять вище за латиницю поруч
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
