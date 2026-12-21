//! Теми: темна, світла, як у Windows, чорна (OLED) і власна; колір акценту. Палітра доступна всім
//! модулям через `pal()`; з неї ж беруться кольори egui (`apply`), тож власна тема міняє все вікно.

use std::collections::BTreeMap;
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
    /// Власна тема (0.49): основа (темна, світла чи чорна) + змінені кольори `CustomTheme`.
    Custom,
}

/// Власна тема: на якій темі заснована й які кольори в ній змінено (ключі — `KEYS`).
/// Кольори, яких немає в `colors`, беруться з основи — так файл теми не застаріває, коли
/// з'являються нові кольори.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomTheme {
    pub name: String,
    pub base: ThemeKind,
    pub colors: BTreeMap<String, [u8; 3]>,
    /// Колір акценту теми (лише в збережених темах і файлах; `None` — не міняти).
    pub accent: Option<[u8; 3]>,
    /// Panel background photos (0.49.1, `backdrop.rs`).
    #[serde(flatten)]
    pub backdrop: Backdrop,
}

impl Default for CustomTheme {
    fn default() -> Self {
        CustomTheme { name: String::new(), base: ThemeKind::Dark, colors: BTreeMap::new(), accent: None, backdrop: Backdrop::default() }
    }
}

/// File panel background photos: `mode` 0 — none, 1 — one photo across both panels (`left`),
/// 2 — different (`left`, `right`); `visible` — how much of the photo shows through the theme background (0.05–1).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Backdrop {
    #[serde(rename = "bg_mode")]
    pub mode: u8,
    #[serde(rename = "bg_left")]
    pub left: String,
    #[serde(rename = "bg_right")]
    pub right: String,
    #[serde(rename = "bg_visible")]
    pub visible: f32,
}

impl Default for Backdrop {
    fn default() -> Self {
        Backdrop { mode: 0, left: String::new(), right: String::new(), visible: 0.35 }
    }
}

static BACKDROP: RwLock<Option<Backdrop>> = RwLock::new(None);

/// Background photos of the current theme (only in a custom one; otherwise none).
pub fn backdrop() -> Backdrop {
    BACKDROP.read().ok().and_then(|b| b.clone()).unwrap_or_default()
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub kind: ThemeKind,
    pub accent: [u8; 3],
    pub custom: CustomTheme,
    /// Збережені власні теми (0.49): перемикаються одним клацанням у налаштуваннях.
    pub saved: Vec<CustomTheme>,
}

impl Default for Theme {
    fn default() -> Self {
        Theme { kind: ThemeKind::Dark, accent: [58, 150, 221], custom: CustomTheme::default(), saved: Vec::new() }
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

/// Кольори, які можна змінити у власній темі: (ключ у файлі теми, назва в налаштуваннях).
/// Ключі — назви в файлах тем: лише дописувати, не перейменовувати.
pub const KEYS: [(&str, &str); 24] = [
    ("list_bg", "Тло списку файлів"),
    ("faint", "Смуги рядків і групи"),
    ("side", "Тло дерева тек"),
    ("panel", "Тло вікна"),
    ("toolbar", "Панель інструментів"),
    ("tabs", "Смуга вкладок"),
    ("head", "Рядок шляху"),
    ("head_active", "Рядок шляху активної панелі"),
    ("window", "Тло діалогів і меню"),
    ("field", "Тло полів введення"),
    ("button", "Кнопки"),
    ("control", "Прапорці, перемикачі, повзунки"),
    ("selection", "Виділення"),
    ("hover", "Підсвітка під курсором"),
    ("line", "Лінії й межі"),
    ("text", "Текст"),
    ("dim", "Другорядний текст"),
    ("hidden", "Приховані файли"),
    ("bar_bg", "Смуга заповнення диска"),
    ("error", "Помилки"),
    ("status", "Попередження"),
    ("title", "Заголовок вікна"),
    ("path_active", "Поле шляху активної панелі"),
    ("bar_fill", "Заповнення диска"),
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
    /// Кольори egui: тло вікна й панелей, діалогів і меню, полів, смуг рядків; прапорці й
    /// перемикачі (`control`), кнопки (`button`), виділення.
    pub panel: Color32,
    pub window: Color32,
    pub field: Color32,
    pub faint: Color32,
    pub control: Color32,
    pub button: Color32,
    pub selection: Color32,
    /// Заголовок вікна (Windows 11; у вбудованих темах — системний, див. `win::set_dark_titlebar`).
    pub title: Color32,
    /// Поле шляху активної панелі (типово — темніший акцент; текст на ньому — білий чи чорний за яскравістю).
    pub path_active: Color32,
    /// Зайняте місце на смузі диска (майже повний диск — червоний `app::BAR_RED`).
    pub bar_fill: Color32,
}

impl Pal {
    /// Колір за ключем із `KEYS`.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Color32> {
        Some(match key {
            "list_bg" => &mut self.list_bg,
            "faint" => &mut self.faint,
            "side" => &mut self.side,
            "panel" => &mut self.panel,
            "toolbar" => &mut self.toolbar,
            "tabs" => &mut self.tabs,
            "head" => &mut self.head,
            "head_active" => &mut self.head_active,
            "window" => &mut self.window,
            "field" => &mut self.field,
            "button" => &mut self.button,
            "control" => &mut self.control,
            "selection" => &mut self.selection,
            "hover" => &mut self.hover,
            "line" => &mut self.line,
            "text" => &mut self.text,
            "dim" => &mut self.dim,
            "hidden" => &mut self.hidden,
            "bar_bg" => &mut self.bar_bg,
            "error" => &mut self.error,
            "status" => &mut self.status,
            "title" => &mut self.title,
            "path_active" => &mut self.path_active,
            "bar_fill" => &mut self.bar_fill,
            _ => return None,
        })
    }

    pub fn get(&self, key: &str) -> Option<Color32> {
        let mut p = *self;
        p.get_mut(key).map(|c| *c)
    }
}

static PAL: RwLock<Option<Pal>> = RwLock::new(None);

pub fn pal() -> Pal {
    PAL.read().ok().and_then(|p| *p).unwrap_or_else(|| base(ThemeKind::Dark, [58, 150, 221]))
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Палітра вбудованої теми (`System` тут — уже вирішена: темна чи світла).
fn base(kind: ThemeKind, a: [u8; 3]) -> Pal {
    let accent = rgb(a);
    let mix = |c: Color32, base: u8, k: f32| {
        let m = |x: u8| (base as f32 * (1.0 - k) + x as f32 * k) as u8;
        Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
    };
    let dark_sel = Color32::from_rgb(a[0] / 3 + 20, a[1] / 3 + 30, a[2] / 3 + 45);
    match kind {
        ThemeKind::Oled => Pal {
            // чорне тло; межі й наведення — ледь світліші, щоб частини вікна не зливалися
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
            panel: Color32::from_gray(8),
            window: Color32::from_gray(14),
            field: Color32::BLACK,
            faint: Color32::from_gray(8),
            // світліші за тло, щоб прапорці й кружечки було видно на чорному
            control: Color32::from_gray(60),
            button: Color32::from_gray(20),
            selection: dark_sel,
            title: Color32::BLACK,
            path_active: Color32::from_rgb((a[0] as f32 * 0.62) as u8, (a[1] as f32 * 0.62) as u8, (a[2] as f32 * 0.62) as u8),
            bar_fill: Color32::from_rgb(30, 144, 255),
        },
        ThemeKind::Light => Pal {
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
            panel: Color32::from_gray(245),
            window: Color32::from_gray(250),
            field: Color32::WHITE,
            faint: Color32::from_gray(246),
            control: Color32::from_gray(230),
            button: Color32::from_gray(230),
            selection: Color32::from_rgb(200 + a[0] / 5, 210 + a[1] / 6, 225 + a[2] / 10),
            title: Color32::from_gray(245),
            path_active: Color32::from_rgb((a[0] as f32 * 0.62) as u8, (a[1] as f32 * 0.62) as u8, (a[2] as f32 * 0.62) as u8),
            bar_fill: Color32::from_rgb(30, 144, 255),
        },
        _ => Pal {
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
            panel: Color32::from_gray(43),
            window: Color32::from_gray(48),
            field: Color32::from_gray(28),
            faint: Color32::from_gray(36),
            control: Color32::from_gray(60),
            button: Color32::from_gray(60),
            selection: dark_sel,
            title: Color32::from_gray(43),
            path_active: Color32::from_rgb((a[0] as f32 * 0.62) as u8, (a[1] as f32 * 0.62) as u8, (a[2] as f32 * 0.62) as u8),
            bar_fill: Color32::from_rgb(30, 144, 255),
        },
    }
}

/// Колір тексту й позначок на тлі акценту: білий, а на світлому акценті (жовтий, світло-зелений
/// у власній темі) — чорний, щоб напис лишався читабельним.
pub fn on_accent() -> Color32 {
    on_color(pal().accent)
}

/// Black or white, whichever contrasts more with `a` (WCAG; the old brightness rule put white
/// text on light pink accents with a 2.4 contrast).
pub fn on_color(a: Color32) -> Color32 {
    if contrast(Color32::BLACK, a) >= contrast(Color32::WHITE, a) {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// Лінія над активною панеллю й рамка її поля шляху: акцент, а у власній темі — від кольору
/// поля шляху (щоб один колір міняв усе виділення активної панелі).
pub fn active_mark() -> Color32 {
    let p = pal();
    if CUSTOM.load(std::sync::atomic::Ordering::Relaxed) {
        lerp(p.path_active, p.text, 0.3)
    } else {
        p.accent
    }
}

static CUSTOM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Кольори, що у власній темі йдуть слідом за тлом списку, якщо їх не змінено окремо.
const SURFACES: [&str; 15] = ["title", "faint", "side", "panel", "toolbar", "tabs", "head", "head_active", "window", "field", "button", "control", "hover", "line", "bar_bg"];

/// Основа власної теми (лише темна, світла чи чорна).
pub fn custom_base(k: ThemeKind) -> ThemeKind {
    match k {
        ThemeKind::Light | ThemeKind::Oled => k,
        _ => ThemeKind::Dark,
    }
}

/// Палітра теми (для `System` — за поточним налаштуванням Windows).
pub fn palette_of(t: &Theme) -> Pal {
    match t.kind {
        ThemeKind::System => base(if system_dark() { ThemeKind::Dark } else { ThemeKind::Light }, t.accent),
        ThemeKind::Custom => {
            let b = base(custom_base(t.custom.base), t.accent);
            let mut p = b;
            let set = |k: &str| t.custom.colors.get(k).map(|c| rgb(*c));
            // незмінені поверхні йдуть слідом за тлом списку, другорядний текст — за текстом:
            // зсув на ту саму різницю, що між основою й новим кольором (відтінок і світлість
            // переходять на всі панелі, вікна й кнопки, а не лише на змінений колір)
            let shift = |c: Color32, from: Color32, to: Color32| {
                let m = |x: u8, f: u8, t: u8| (x as i32 + t as i32 - f as i32).clamp(0, 255) as u8;
                Color32::from_rgb(m(c.r(), from.r(), to.r()), m(c.g(), from.g(), to.g()), m(c.b(), from.b(), to.b()))
            };
            if let Some(bg) = set("list_bg") {
                // A background on the other side of mid-grey than the base's (a light colour over
                // the dark base or the other way round): mirror the offsets, so panels and buttons
                // stay one step away from the background instead of running into white or black.
                let flip = (luma(bg) > 0.25) != (luma(b.list_bg) > 0.25);
                // Each surface keeps its contrast ratio to the list background (lighter or darker
                // by the same factor as in the base), shaded in the new background's own hue —
                // a bright colour gets visibly deeper toolbars and tabs, not a flat window.
                // A light background over a dark base (or the other way round) turns the shading
                // around; so does a step that would go past black or white.
                let (lb, l0) = (luma(b.list_bg), luma(bg));
                let follow = |o: Color32| {
                    let r = (luma(o) + 0.05) / (lb + 0.05);
                    let up = r * (l0 + 0.05) - 0.05;
                    let down = (l0 + 0.05) / r - 0.05;
                    let target = if flip {
                        if (0.0..=1.0).contains(&down) { down } else { up }
                    } else if (0.0..=1.0).contains(&up) {
                        up
                    } else {
                        down
                    };
                    shade_to(bg, target.clamp(0.0, 1.0))
                };
                for k in SURFACES {
                    if let (Some(x), Some(o)) = (p.get_mut(k), b.get(k)) {
                        *x = follow(o);
                    }
                }
                p.bar_border = follow(b.bar_border);
                // text the user did not change stays readable: if it lost contrast with the new
                // background, take near-black or near-white (slightly tinted by the background)
                if set("text").is_none() && contrast(p.text, bg) < 4.5 {
                    let dark = lerp(Color32::from_rgb(18, 18, 22), bg, 0.12);
                    let light = lerp(Color32::from_rgb(240, 240, 244), bg, 0.08);
                    let mut tx = if contrast(dark, bg) >= contrast(light, bg) { dark } else { light };
                    // mid-tone backgrounds: the tint costs too much contrast — plain black or white
                    if contrast(tx, bg) < 4.5 {
                        tx = if contrast(Color32::BLACK, bg) >= contrast(Color32::WHITE, bg) { Color32::BLACK } else { Color32::WHITE };
                    }
                    p.text = tx;
                    p.dim = lerp(tx, bg, 0.35);
                    p.hidden = lerp(tx, bg, 0.5);
                }
                // selection in the accent's colour, blended into the new background
                if set("selection").is_none() {
                    p.selection = lerp(bg, p.accent, 0.35);
                }
                // поле шляху — акцент, приглушений у тон нового тла (чистий акцент на
                // кольоровому тлі випадав з теми)
                p.path_active = lerp(p.accent, bg, 0.6);
                // смуга дисків — кольором акценту теми, а не сталим синім
                p.bar_fill = p.accent;
            }
            if let Some(tx) = set("text") {
                for k in ["dim", "hidden"] {
                    if let (Some(x), Some(o)) = (p.get_mut(k), b.get(k)) {
                        *x = shift(o, b.text, tx);
                    }
                }
            }
            for (k, c) in &t.custom.colors {
                if let Some(x) = p.get_mut(k) {
                    *x = rgb(*c);
                }
            }
            // смуга активної панелі ледь торкається кольору поля шляху (не акценту): один
            // колір міняє все виділення активної панелі
            if set("list_bg").is_some() || set("path_active").is_some() {
                if set("head_active").is_none() {
                    p.head_active = lerp(p.head, p.path_active, 0.3);
                }
            }
            // рамка смуги заповнення — між тлом смуги й текстом
            if t.custom.colors.contains_key("bar_bg") {
                p.bar_border = lerp(p.bar_bg, p.text, 0.25);
            }
            p
        }
        k => base(k, t.accent),
    }
}

/// A whole custom theme from one colour (0.49.2): the colour becomes the accent, and the list
/// background and text are dark (or light) tones of the same hue; everything else follows them.
/// Returns the base, the accent and the changed colours.
pub fn from_one_color(c: [u8; 3], light: bool) -> (ThemeKind, [u8; 3], BTreeMap<String, [u8; 3]>) {
    let c = rgb(c);
    // a usable accent: not too dark to see, not so light that white text on it is unreadable
    let acc = match luma(c) {
        l if l < 0.08 => shade_to(c, 0.12),
        l if l > 0.5 => shade_to(c, 0.4),
        _ => c,
    };
    // the hue without its full saturation, so large areas are calm
    let tint = lerp(Color32::from_gray(128), acc, 0.6);
    let (bg, text) = if light {
        (shade_to(tint, 0.86), shade_to(tint, 0.015))
    } else {
        (shade_to(tint, 0.013), shade_to(lerp(Color32::WHITE, acc, 0.12), 0.85))
    };
    let mut m = BTreeMap::new();
    let put = |m: &mut BTreeMap<String, [u8; 3]>, k: &str, x: Color32| {
        m.insert(k.to_string(), [x.r(), x.g(), x.b()]);
    };
    put(&mut m, "list_bg", bg);
    put(&mut m, "text", text);
    let a = [acc.r(), acc.g(), acc.b()];
    (if light { ThemeKind::Light } else { ThemeKind::Dark }, a, m)
}

/// `c` mixed with white or black until its luminance is `target` (keeps the hue).
fn shade_to(c: Color32, target: f32) -> Color32 {
    let to = if target >= luma(c) { Color32::WHITE } else { Color32::BLACK };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..12 {
        let k = (lo + hi) / 2.0;
        let l = luma(lerp(c, to, k));
        if (l < target) == (to == Color32::WHITE) {
            lo = k;
        } else {
            hi = k;
        }
    }
    lerp(c, to, (lo + hi) / 2.0)
}

/// Relative luminance (WCAG), 0–1.
fn luma(c: Color32) -> f32 {
    let f = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG contrast ratio of two colours (1–21).
fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luma(a), luma(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn lerp(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Чи темна тема (для заголовка вікна, меню Windows і набору кольорів egui).
pub fn theme_is_dark(t: &Theme) -> bool {
    match t.kind {
        ThemeKind::Dark | ThemeKind::Oled => true,
        ThemeKind::Light => false,
        ThemeKind::System => system_dark(),
        ThemeKind::Custom => custom_base(t.custom.base) != ThemeKind::Light,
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

/// Чи темна зараз тема (для заголовка вікна й меню Windows).
pub static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn is_dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Поточна тема — не вбудована темна/світла (чорна чи власна): тоді тло вікна переглядача
/// й порожні прапорці беруть кольори з палітри.
static OWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_own() -> bool {
    OWN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Застосувати тему до egui й палітри.
pub fn apply(ctx: &egui::Context, t: &Theme) {
    let dark = theme_is_dark(t);
    let own = matches!(t.kind, ThemeKind::Oled | ThemeKind::Custom);
    OWN.store(own, std::sync::atomic::Ordering::Relaxed);
    CUSTOM.store(t.kind == ThemeKind::Custom, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut b) = BACKDROP.write() {
        *b = (t.kind == ThemeKind::Custom).then(|| t.custom.backdrop.clone());
    }
    let p = palette_of(t);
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
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.faint;
    v.selection.stroke = Stroke::new(1.0_f32, if dark { Color32::WHITE } else { Color32::BLACK });
    v.selection.bg_fill = p.selection;
    v.hyperlink_color = p.accent;
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.inactive.fg_stroke.color = p.text;
    if own {
        // чорна й власна теми: стани віджетів — від їхніх кольорів (у вбудованих — типові egui)
        v.window_stroke.color = lerp(p.line, p.text, 0.08);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.panel;
        w.noninteractive.weak_bg_fill = p.panel;
        w.noninteractive.bg_stroke.color = p.line;
        w.inactive.bg_fill = p.control;
        w.inactive.weak_bg_fill = p.button;
        w.inactive.bg_stroke.color = lerp(p.line, p.text, 0.25);
        w.hovered.bg_fill = lerp(p.control, p.text, 0.1);
        w.hovered.weak_bg_fill = lerp(p.button, p.text, 0.08);
        w.active.bg_fill = lerp(p.control, p.text, 0.2);
        w.active.weak_bg_fill = lerp(p.button, p.text, 0.16);
        w.open.bg_fill = lerp(p.control, p.panel, 0.4);
        w.open.weak_bg_fill = p.button;
        for s in [&mut w.hovered, &mut w.active, &mut w.open] {
            s.fg_stroke.color = p.text;
        }
    }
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

/// Файл теми (`*.teka-theme.json`): назва, основа, кольори "#rrggbb" за ключами `KEYS`.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct ThemeFile {
    name: String,
    base: String,
    accent: String,
    colors: BTreeMap<String, String>,
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn unhex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// Тема у вигляді файлу (усі кольори, не лише змінені, — так файл зрозумілий і без «Теки»).
pub fn to_file(t: &Theme) -> String {
    let p = palette_of(&Theme { kind: ThemeKind::Custom, ..t.clone() });
    let base = match custom_base(t.custom.base) {
        ThemeKind::Light => "light",
        ThemeKind::Oled => "black",
        _ => "dark",
    };
    let colors = KEYS.iter().filter_map(|(k, _)| p.get(k).map(|c| (k.to_string(), hex([c.r(), c.g(), c.b()])))).collect();
    let f = ThemeFile { name: t.custom.name.clone(), base: base.into(), accent: hex(t.accent), colors };
    serde_json::to_string_pretty(&f).unwrap_or_default()
}

/// Прочитати файл теми: власна тема й колір акценту (якщо є). Невідомі ключі й зіпсовані кольори
/// пропускаються.
pub fn from_file(text: &str) -> Option<(CustomTheme, Option<[u8; 3]>)> {
    let f: ThemeFile = serde_json::from_str(text).ok()?;
    let base = match f.base.to_lowercase().as_str() {
        "light" => ThemeKind::Light,
        "black" | "oled" => ThemeKind::Oled,
        _ => ThemeKind::Dark,
    };
    let colors = f.colors.iter().filter(|(k, _)| KEYS.iter().any(|(x, _)| x == k)).filter_map(|(k, v)| Some((k.clone(), unhex(v)?))).collect();
    Some((CustomTheme { name: f.name, base, colors, accent: None, backdrop: Backdrop::default() }, unhex(&f.accent)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_all_editable() {
        let mut p = base(ThemeKind::Dark, [1, 2, 3]);
        for (k, _) in KEYS {
            assert!(p.get_mut(k).is_some(), "{k}");
        }
    }

    /// One changed background colour, whatever it is, keeps text readable and buttons and
    /// panels distinguishable from the list.
    #[test]
    fn any_background_gives_readable_theme() {
        let picks = [[255, 120, 200], [250, 240, 120], [30, 60, 220], [128, 128, 128], [255, 255, 255], [0, 0, 0], [42, 22, 38], [232, 248, 240], [200, 40, 40]];
        for base in [ThemeKind::Dark, ThemeKind::Light, ThemeKind::Oled] {
            for c in picks {
                let mut t = Theme { kind: ThemeKind::Custom, accent: [236, 96, 170], ..Default::default() };
                t.custom.base = base;
                t.custom.colors.insert("list_bg".into(), c);
                let p = palette_of(&t);
                assert!(contrast(p.text, p.list_bg) >= 4.5, "{base:?} {c:?}: text contrast {}", contrast(p.text, p.list_bg));
                assert!(p.button != p.list_bg && p.line != p.list_bg, "{base:?} {c:?}: flat button/lines");
            }
        }
    }

    /// A theme from one colour is readable for any colour, dark and light.
    #[test]
    fn one_color_theme_is_readable() {
        for c in [[255, 120, 200], [250, 240, 120], [30, 60, 220], [128, 128, 128], [255, 255, 255], [0, 0, 0], [20, 200, 90]] {
            for light in [false, true] {
                let (base, acc, colors) = from_one_color(c, light);
                let mut t = Theme { kind: ThemeKind::Custom, accent: acc, ..Default::default() };
                t.custom.base = base;
                t.custom.colors = colors;
                let p = palette_of(&t);
                assert!(contrast(p.text, p.list_bg) >= 7.0, "{c:?} {light}: {}", contrast(p.text, p.list_bg));
                let a = p.accent;
                let on = on_color(a);
                assert!(contrast(on, a) >= 4.5, "{c:?} {light}: text on accent {}", contrast(on, a));
            }
        }
    }

    /// Prints generated one-colour themes as JSON for demo configs:
    /// `TEKA_ONE_COLOR="255,120,200;30,60,220" cargo test print_one_color -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_one_color() {
        let Ok(v) = std::env::var("TEKA_ONE_COLOR") else { return };
        for s in v.split(';') {
            let n: Vec<u8> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            for light in [false, true] {
                let (base, acc, colors) = from_one_color([n[0], n[1], n[2]], light);
                println!("ONE {s} {light} {}", serde_json::json!({"base": format!("{base:?}"), "accent": acc, "colors": colors}));
            }
        }
    }

    /// The ready-made themes in `themes/` must import with their colours.
    #[test]
    fn preset_themes_import() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            if e.file_name().to_string_lossy().ends_with(".teka-theme.json") {
                let (t, acc) = from_file(&std::fs::read_to_string(e.path()).unwrap()).expect("theme file");
                // `text` is optional: it follows the background
                assert!(acc.is_some() && t.colors.contains_key("list_bg"), "{}", t.name);
                n += 1;
            }
        }
        assert!(n >= 5);
    }

    #[test]
    fn theme_file_round_trip() {
        let mut t = Theme { kind: ThemeKind::Custom, accent: [10, 20, 30], ..Default::default() };
        t.custom.name = "Ніч".into();
        t.custom.base = ThemeKind::Oled;
        t.custom.colors.insert("list_bg".into(), [1, 2, 3]);
        let (c, a) = from_file(&to_file(&t)).unwrap();
        assert_eq!(a, Some([10, 20, 30]));
        assert_eq!(c.base, ThemeKind::Oled);
        assert_eq!(c.name, "Ніч");
        assert_eq!(c.colors.get("list_bg"), Some(&[1, 2, 3]));
        // файл містить усі кольори, і вони дають ту саму палітру
        let t2 = Theme { kind: ThemeKind::Custom, accent: [10, 20, 30], custom: c, saved: Vec::new() };
        let (p1, p2) = (palette_of(&t), palette_of(&t2));
        for (k, _) in KEYS {
            assert_eq!(p1.get(k), p2.get(k), "{k}");
        }
        // незмінені поверхні йдуть слідом за тлом списку
        let mut t3 = Theme { kind: ThemeKind::Custom, accent: [10, 20, 30], ..Default::default() };
        t3.custom.colors.insert("list_bg".into(), [32, 52, 42]);
        let p3 = palette_of(&t3);
        assert!(p3.panel.g() > p3.panel.r() && p3.panel.g() > p3.panel.b() && luma(p3.panel) > luma(p3.list_bg));
        assert_eq!(p3.text, base(ThemeKind::Dark, [10, 20, 30]).text);
        assert!(from_file("{\"colors\": {\"text\": \"#zz0000\", \"unknown\": \"#000000\"}}").unwrap().0.colors.is_empty());
    }
}
