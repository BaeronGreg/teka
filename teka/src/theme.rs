//! Теми: темна, світла або як у Windows; колір акценту. Палітра доступна всім модулям через `pal()`.

use std::sync::RwLock;

use eframe::egui::{self, Color32, Stroke};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
    /// Як налаштовано в Windows (Параметри → Персоналізація → Кольори).
    System,
    /// Чорна тема для OLED-екранів (0.48.1): тло списків і панелей — чистий чорний.
    Oled,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub kind: ThemeKind,
    pub accent: [u8; 3],
}

impl Default for Theme {
    fn default() -> Self {
        Theme { kind: ThemeKind::Dark, accent: [58, 150, 221] }
    }
}

/// Готові кольори акценту.
pub const ACCENTS: [(&str, [u8; 3]); 7] = [
    ("Синій", [58, 150, 221]),
    ("Бірюзовий", [32, 178, 170]),
    ("Зелений", [76, 175, 80]),
    ("Помаранчевий", [240, 140, 40]),
    ("Червоний", [220, 70, 70]),
    ("Фіолетовий", [150, 100, 220]),
    ("Рожевий", [225, 90, 160]),
];

#[derive(Clone, Copy)]
pub struct Pal {
    pub accent: Color32,
    /// Фон списків файлів.
    pub list_bg: Color32,
    /// Рядок навігації неактивної / активної панелі.
    pub head: Color32,
    pub head_active: Color32,
    /// Панель інструментів, дерево, панель перегляду, смуга вкладок.
    pub toolbar: Color32,
    pub side: Color32,
    pub tabs: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub hidden: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub bar_bg: Color32,
    pub bar_border: Color32,
    pub error: Color32,
    pub status: Color32,
}

static PAL: RwLock<Option<Pal>> = RwLock::new(None);

pub fn pal() -> Pal {
    PAL.read().ok().and_then(|p| *p).unwrap_or_else(|| palette(true, false, [58, 150, 221]))
}

fn palette(dark: bool, oled: bool, a: [u8; 3]) -> Pal {
    let accent = Color32::from_rgb(a[0], a[1], a[2]);
    let mix = |c: Color32, base: u8, k: f32| {
        let m = |x: u8| (base as f32 * (1.0 - k) + x as f32 * k) as u8;
        Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
    };
    if oled {
        // чорне тло; межі й наведення — ледь світліші, щоб частини вікна не зливалися
        Pal {
            accent,
            list_bg: Color32::BLACK,
            head: Color32::from_gray(12),
            head_active: mix(accent, 10, 0.22),
            toolbar: Color32::from_gray(10),
            side: Color32::BLACK,
            tabs: Color32::from_gray(6),
            text: Color32::from_gray(225),
            dim: Color32::from_gray(150),
            hidden: Color32::from_gray(100),
            hover: Color32::from_gray(26),
            line: Color32::from_gray(40),
            bar_bg: Color32::from_gray(45),
            bar_border: Color32::from_gray(80),
            error: Color32::from_rgb(240, 110, 110),
            status: Color32::from_rgb(240, 200, 120),
        }
    } else if dark {
        Pal {
            accent,
            list_bg: Color32::from_gray(32),
            head: Color32::from_gray(40),
            head_active: mix(accent, 40, 0.18),
            toolbar: Color32::from_gray(46),
            side: Color32::from_gray(38),
            tabs: Color32::from_gray(36),
            text: Color32::from_gray(225),
            dim: Color32::from_gray(160),
            hidden: Color32::from_gray(110),
            hover: Color32::from_gray(48),
            line: Color32::from_gray(60),
            bar_bg: Color32::from_gray(70),
            bar_border: Color32::from_gray(95),
            error: Color32::from_rgb(240, 110, 110),
            status: Color32::from_rgb(240, 200, 120),
        }
    } else {
        Pal {
            accent,
            list_bg: Color32::from_gray(255),
            head: Color32::from_gray(238),
            head_active: mix(accent, 245, 0.16),
            toolbar: Color32::from_gray(243),
            side: Color32::from_gray(247),
            tabs: Color32::from_gray(236),
            text: Color32::from_gray(25),
            dim: Color32::from_gray(95),
            hidden: Color32::from_gray(150),
            hover: Color32::from_gray(232),
            line: Color32::from_gray(205),
            bar_bg: Color32::from_gray(225),
            bar_border: Color32::from_gray(180),
            error: Color32::from_rgb(200, 40, 40),
            status: Color32::from_rgb(170, 100, 0),
        }
    }
}

/// Чи увімкнена в Windows темна тема для програм.
fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = crate::win::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = crate::win::wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as _, &mut size)
    };
    r == 0 && data == 0
}

/// Застосувати тему до egui й палітри.
/// Чи темна зараз тема (для заголовка вікна й меню Windows).
pub static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn is_dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}

static OLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Чи зараз чорна тема (OLED).
pub fn is_oled() -> bool {
    OLED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn apply(ctx: &egui::Context, t: &Theme) {
    let dark = match t.kind {
        ThemeKind::Dark | ThemeKind::Oled => true,
        ThemeKind::Light => false,
        ThemeKind::System => system_dark(),
    };
    let oled = t.kind == ThemeKind::Oled;
    OLED.store(oled, std::sync::atomic::Ordering::Relaxed);
    let p = palette(dark, oled, t.accent);
    // меню Windows і заголовок вікна — у тон теми
    crate::win::set_dark_menus(dark);
    DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
    let h = crate::system::main_window();
    if !h.is_null() {
        crate::win::set_dark_titlebar(h, dark);
    }
    if let Ok(mut w) = PAL.write() {
        *w = Some(p);
    }
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let sel = if dark {
        Color32::from_rgb(p.accent.r() / 3 + 20, p.accent.g() / 3 + 30, p.accent.b() / 3 + 45)
    } else {
        Color32::from_rgb(200 + p.accent.r() / 5, 210 + p.accent.g() / 6, 225 + p.accent.b() / 10)
    };
    if oled {
        v.panel_fill = Color32::from_gray(8);
        v.window_fill = Color32::from_gray(14);
        v.extreme_bg_color = Color32::BLACK;
        v.faint_bg_color = Color32::from_gray(8);
        v.window_stroke.color = Color32::from_gray(50);
        v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = Color32::from_gray(8);
        w.noninteractive.weak_bg_fill = Color32::from_gray(8);
        w.noninteractive.bg_stroke.color = Color32::from_gray(40);
        // bg_fill — кружечки, прапорці, повзунки: світліші за тло, щоб їх було видно на чорному;
        // weak_bg_fill — кнопки
        w.inactive.bg_fill = Color32::from_gray(60);
        w.inactive.weak_bg_fill = Color32::from_gray(20);
        w.inactive.bg_stroke.color = Color32::from_gray(90);
        w.hovered.bg_fill = Color32::from_gray(75);
        w.hovered.weak_bg_fill = Color32::from_gray(30);
        w.active.bg_fill = Color32::from_gray(90);
        w.active.weak_bg_fill = Color32::from_gray(40);
        w.open.bg_fill = Color32::from_gray(45);
        w.open.weak_bg_fill = Color32::from_gray(20);
    } else if dark {
        v.panel_fill = Color32::from_gray(43);
        v.window_fill = Color32::from_gray(48);
        v.extreme_bg_color = Color32::from_gray(28);
        v.faint_bg_color = Color32::from_gray(36);
        v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    } else {
        v.panel_fill = Color32::from_gray(245);
        v.window_fill = Color32::from_gray(250);
        v.extreme_bg_color = Color32::WHITE;
        v.faint_bg_color = Color32::from_gray(246);
        v.selection.stroke = Stroke::new(1.0_f32, Color32::BLACK);
    }
    v.selection.bg_fill = sel;
    v.hyperlink_color = p.accent;
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.inactive.fg_stroke.color = p.text;
    // однакові кольори для обох режимів egui (інакше зміна теми Windows перемикала б на нестилізований набір)
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        // смуги прокрутки товсті й помітні завжди: 8 px у спокої (з власним місцем, щоб не
        // накривати текст), 14 px під курсором; повзунок — кольором тексту, напівпрозорий
        let sc = &mut s.spacing.scroll;
        sc.floating_width = 8.0;
        sc.floating_allocated_width = 8.0;
        sc.bar_width = 14.0;
        sc.handle_min_length = 28.0;
        sc.foreground_color = true;
        sc.dormant_handle_opacity = 0.45;
        sc.active_handle_opacity = 0.6;
        sc.interact_handle_opacity = 0.8;
    });
}
