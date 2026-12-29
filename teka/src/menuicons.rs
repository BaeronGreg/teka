//! Menu item icons: the Lucide set (ISC, `assets/menuicons/LICENSE`), built into the program as SVG and drawn by
//! resvg in the theme's colour. Also here is the shared look of a menu item: the icon on the left, a toggle that is
//! on — a highlighted icon (or a “✓” mark), without the ☑/☐ checkboxes.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::egui::{self, vec2, Button, Color32, Context, Image, InnerResponse, Response, RichText, TextureHandle, TextureId, Ui};

use crate::i18n::TextKey;

include!("menuicons_data.rs");

/// Colour of an icon (by the meaning of the action).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tone {
    /// The theme's text colour.
    Text,
    /// The theme's accent.
    Blue,
    Yellow,
    Green,
    Red,
    Purple,
}

use Tone::*;

/// Label of an item (without “…”, keys and service symbols at the start) → icon and colour.
const MAP: &[(&str, &str, Tone)] = &[
    ("Перевірити оновлення", "arrow-down-to-line", Blue),
    ("Повідомити про проблему", "flag", Yellow),
    // File
    ("Нова вкладка", "square-plus", Green),
    ("Відновити закриту вкладку", "history", Blue),
    ("Закрити вкладку", "square-x", Red),
    ("Нове вікно", "app-window", Blue),
    ("Закрити це вікно", "x", Red),
    ("Нова тека", "folder-plus", Yellow),
    ("Властивості", "info", Blue),
    ("Друк списку файлів", "printer", Text),
    ("Вихід із «Теки»", "log-out", Red),
    // Edit
    ("Скасувати дію", "undo-2", Blue),
    ("Журнал операцій", "scroll-text", Yellow),
    ("Вирізати", "scissors", Text),
    ("Вирізати в буфер", "scissors", Text),
    ("Копіювати", "copy", Text),
    ("Копіювати в буфер", "copy", Text),
    ("Вставити", "clipboard-paste", Text),
    ("Копіювати назви", "clipboard-type", Text),
    ("Копіювати повні шляхи", "clipboard-list", Text),
    ("Копіювати шлях", "clipboard-list", Text),
    ("Відкрити за допомогою", "app-window", Blue),
    ("Копіювати інше", "clipboard", Text),
    ("Список для Excel", "table", Green),
    ("Експорт у CSV", "file-spreadsheet", Green),
    ("Обчислити розміри тек", "calculator", Blue),
    ("Розміри тек завжди", "ruler", Blue),
    ("Виділити все", "list-checks", Blue),
    ("Виділити за шаблоном", "asterisk", Blue),
    ("Інвертувати виділення", "arrow-left-right", Blue),
    ("Режим прапорців", "square-check", Blue),
    ("Режим Power (виділення не скидається)", "zap", Yellow),
    ("Виділити за умовами… (розмір, дата, атрибути)", "sliders-horizontal", Blue),
    ("Виділити за фільтром", "filter", Blue),
    ("Зняти виділення за фільтром", "filter-x", Red),
    ("Бібліотека фільтрів", "library", Purple),
    ("Порівняти з іншою панеллю", "columns-2", Blue),
    ("Виділити відмінні (розмір чи дата)", "diff", Blue),
    ("Виділити, яких немає в іншій панелі", "file-question", Blue),
    ("Виділити новіші", "clock", Blue),
    ("Виділити однакові", "equal", Blue),
    ("Виділити інше", "list-plus", Blue),
    ("Файли того ж типу", "files", Text),
    ("Порожні теки", "folder-open", Yellow),
    ("Зняти виділення за шаблоном", "list-minus", Red),
    ("Зняти виділення", "list-x", Red),
    ("Перейменувати", "pencil", Blue),
    ("Відновити з Кошика", "undo-2", Blue),
    ("Пакетне перейменування", "text-cursor-input", Blue),
    // Servers
    ("Підключитися", "plug", Green),
    ("Підключити мережевий диск", "hard-drive", Green),
    ("Підключити як диск", "hard-drive", Green),
    ("Відключити мережевий диск", "unplug", Red),
    ("Прибрати мережевий диск", "unplug", Red),
    ("Адресна книга", "book-open", Blue),
    ("Додати до адресної книги", "bookmark-plus", Green),
    // Tools
    ("Панель пошуку", "search", Blue),
    ("Синхронізувати теки", "refresh-cw", Green),
    ("Завдання синхронізації", "list-todo", Green),
    ("Знайти дублікати", "copy-check", Purple),
    ("Плоский вигляд (усі файли підтек)", "list-tree", Blue),
    ("Плоский вигляд", "list-tree", Blue),
    ("Мітка", "tag", Yellow),
    ("Значок стану", "flag", Red),
    ("Колекція", "star", Yellow),
    ("Інструменти", "wrench", Text),
    ("Зведення типів файлів", "chart-pie", Purple),
    ("Слайд-шоу (переглядач фото)", "presentation", Blue),
    ("Перетворити зображення", "image", Green),
    ("Відкрити в Провіднику", "folder-open", Yellow),
    ("Панель керування", "settings-2", Blue),
    ("Термінал тут", "terminal", Text),
    ("PowerShell тут", "square-terminal", Blue),
    ("PowerShell тут (адміністратор)", "shield", Yellow),
    ("Командний рядок тут", "square-chevron-right", Text),
    ("Командний рядок тут (адміністратор)", "shield", Yellow),
    // Settings
    ("Налаштування", "settings", Blue),
    ("Резервні копії налаштувань", "save", Blue),
    ("Гарячі клавіші", "keyboard", Blue),
    ("Налаштувати пункти меню", "menu", Text),
    ("Налаштувати панелі й меню", "menu", Text),
    ("Розкладки", "layout-panel-left", Blue),
    ("Зберегти поточну як", "save", Blue),
    ("Зберегти розкладку", "save", Blue),
    ("Видалити", "trash-2", Red),
    ("Перезапустити від імені адміністратора", "shield", Yellow),
    ("Про програму", "info", Blue),
    ("Журнал збоїв", "triangle-alert", Red),
    // View, panes, folder
    ("Деталі", "rows-2", Blue),
    ("Список", "list", Blue),
    ("Плитки", "layout-list", Blue),
    ("Мініатюри", "layout-grid", Blue),
    ("Стовпець мініатюр", "image-plus", Blue),
    ("Великі значки в «Деталях»", "image", Blue),
    ("Приховані файли", "eye-off", Text),
    ("Дві панелі", "columns-2", Blue),
    ("Одна над одною", "rows-2", Blue),
    ("Дерево тек", "folder-tree", Yellow),
    ("Панель обраного", "star", Yellow),
    ("Панель перегляду", "eye", Blue),
    ("Власні панелі", "panels-top-left", Blue),
    ("Поміняти панелі місцями", "arrow-right-left", Blue),
    ("Перейти в іншу панель", "arrow-left-right", Blue),
    ("Оновити", "rotate-cw", Green),
    ("Фільтр і пошук у теці", "filter", Blue),
    ("Пов'язати панелі", "link", Text),
    ("Редагувати шлях", "text-cursor-input", Text),
    ("Цей ПК", "monitor", Blue),
    ("Формат теки", "sliders-horizontal", Blue),
    ("Стовпці", "columns-3", Blue),
    ("Сортувати за", "arrow-up-down", Blue),
    ("Групувати за", "group", Blue),
    ("Зворотний порядок", "arrow-up-down", Text),
    ("Типова ширина стовпців", "ruler", Text),
    ("Розмір мініатюр", "image", Blue),
    // tabs
    ("Дублювати вкладку", "copy-plus", Blue),
    ("Дублювати в іншій панелі", "copy-plus", Blue),
    ("Відкрити в іншій панелі", "columns-2", Blue),
    ("Закрити інші вкладки", "circle-x", Red),
    ("Закрити вкладки ліворуч", "circle-x", Red),
    ("Закрити вкладки праворуч", "circle-x", Red),
    ("Закріпити вкладку 🔒", "lock", Yellow),
    ("Перейменувати вкладку", "pencil", Blue),
    ("Колір вкладки", "palette", Purple),
    ("Групи вкладок", "layers", Blue),
    // files
    ("Копіювати в іншу панель", "copy", Blue),
    ("Перемістити в іншу панель", "move", Blue),
    ("Копіювати з фільтром", "filter", Blue),
    ("Перемістити з фільтром", "filter", Blue),
    ("У Кошик", "trash-2", Red),
    ("Кошик", "trash-2", Red),
    ("Назавжди", "trash", Red),
    ("Стиснути вибране", "archive", Yellow),
    ("Розпакувати сюди", "package-open", Yellow),
    ("Розпакувати в іншу панель", "package-open", Yellow),
    ("Розбити файл на частини", "split", Purple),
    ("Стерти без відновлення", "eraser", Red),
    ("Стерти вільне місце", "eraser", Red),
    ("Об'єднати частини", "merge", Purple),
    ("Атрибути й дати", "calendar-clock", Blue),
    ("Створити посилання (в іншій панелі)", "link", Blue),
    ("Додати в обране", "star", Yellow),
    ("Додати поточну теку", "star", Yellow),
    ("Прибрати з обраного", "star-off", Red),
    ("Нова колекція з вибраних", "folder-plus", Yellow),
    ("Прибрати з колекції", "star-off", Red),
    // folder formats, tab groups and stacks (0.49.5)
    ("Зберегти формат для цієї теки", "save", Blue),
    ("Зберегти формат для теки й підтек", "save", Blue),
    ("Забути збережений формат", "rotate-ccw", Text),
    ("Запам'ятати формат для цієї теки", "save", Blue),
    ("Запам'ятати для теки й підтек", "save", Blue),
    ("Зробити типовим для всіх тек", "circle-check", Green),
    ("Скинути до типового", "rotate-ccw", Text),
    ("Розміри тек", "ruler", Purple),
    ("Без мітки", "circle-x", Text),
    ("Без значка", "circle-x", Text),
    ("Зберегти вкладки панелі як групу", "save", Blue),
    ("Відкрити (замість вкладок панелі)", "folder-open", Yellow),
    ("Додати до вкладок панелі", "square-plus", Green),
    ("Видалити групу", "trash-2", Red),
    ("Відкрити батьківську теку у вкладці", "arrow-up", Green),
    ("Додати до стосу", "layers", Blue),
    ("Прибрати зі стосу", "copy-minus", Text),
    ("Розібрати стос", "split", Text),
    ("Колір фону", "palette", Purple),
    ("Кодування", "type", Purple),
];

thread_local! {
    static CACHE: RefCell<HashMap<(&'static str, [u8; 3]), TextureHandle>> = RefCell::new(HashMap::new());
}

pub fn tone_color(t: Tone) -> Color32 {
    let p = crate::theme::pal();
    // light theme: darker shades, so that the icon is readable on a light background
    let dark = p.text.r() as u32 + p.text.g() as u32 + p.text.b() as u32 > 380;
    match t {
        Text => p.text,
        Blue => p.accent,
        Yellow if dark => Color32::from_rgb(232, 179, 57),
        Yellow => Color32::from_rgb(176, 122, 0),
        Green if dark => Color32::from_rgb(86, 196, 140),
        Green => Color32::from_rgb(26, 127, 78),
        Red if dark => Color32::from_rgb(236, 100, 92),
        Red => Color32::from_rgb(196, 43, 36),
        Purple if dark => Color32::from_rgb(180, 142, 240),
        Purple => Color32::from_rgb(120, 76, 190),
    }
}

/// What stands on a button or a menu item: a key, translated when it is drawn, or a ready text (`raw`: names of files, of
/// programs, results of `tr!`). There is no `From<&str>` on purpose: a text of Teka's own has to be a key.
#[derive(Clone, Debug)]
pub struct Caption {
    /// A toggle: on or off (`check`).
    pub on: Option<bool>,
    text: Words,
}

#[derive(Clone, Debug)]
enum Words {
    Key(TextKey),
    Raw(String),
}

impl From<TextKey> for Caption {
    fn from(k: TextKey) -> Caption {
        Caption { on: None, text: Words::Key(k) }
    }
}

/// A ready text: a name, a number, a text that has already been translated.
pub fn raw(s: impl Into<String>) -> Caption {
    Caption { on: None, text: Words::Raw(s.into()) }
}

/// The label of a toggle.
pub fn check(on: bool, s: impl Into<Caption>) -> Caption {
    Caption { on: Some(on), ..s.into() }
}

impl Caption {
    /// The key or the ready text: to compare, to save, to look the icon up. Never to show.
    pub fn id(&self) -> &str {
        match &self.text {
            Words::Key(k) => k.id(),
            Words::Raw(s) => s,
        }
    }

    /// What is shown.
    pub fn t(&self) -> &str {
        match &self.text {
            Words::Key(k) => k.t(),
            Words::Raw(s) => s,
        }
    }

    /// The same without the symbol at the start, which is drawn as an icon.
    pub fn bare(&self) -> &str {
        split(self.t()).1
    }
}

/// The label without the checkbox, the key after the tab character, “…” and service symbols at the start.
fn clean(label: &str) -> &str {
    let s = label.split('\t').next().unwrap_or(label);
    let s = s.trim_start_matches(['☑', '☐', '▶', '★', '➕', '📚', '🗂', ' ']);
    s.trim_end().trim_end_matches('…').trim_end()
}

/// Icon and colour for the label of a menu item.
pub fn lookup(label: &str) -> Option<(&'static str, Tone)> {
    let key = clean(label);
    MAP.iter().find(|m| m.0 == key).map(|m| (m.1, m.2))
}

/// SVG of an icon drawn in the given colour (32×32, RGBA not premultiplied).
fn render(name: &str, c: Color32) -> Option<egui::ColorImage> {
    const N: u32 = 32;
    Some(egui::ColorImage::from_rgba_premultiplied([N as usize, N as usize], &pixels(name, c, N)?))
}

/// An icon as RGBA pixels (premultiplied), `n`×`n` — for textures and for the bitmaps of the native menu.
pub fn pixels(name: &str, c: Color32, n: u32) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let hex = format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let inner = ICONS.iter().find(|i| i.0 == name)?.1.replace("currentColor", &hex);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{inner}</svg>"##,
        c.r(),
        c.g(),
        c.b()
    );
    let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(n, n)?;
    let k = n as f32 / 24.0;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    Some(pm.data().to_vec())
}

/// Texture of an icon (cached per thread; the colour comes from the current theme).
pub fn icon(ctx: &Context, name: &'static str, tone: Tone) -> Option<TextureId> {
    icon_color(ctx, name, tone_color(tone))
}

/// Texture of an icon in any colour.
pub fn icon_color(ctx: &Context, name: &'static str, c: Color32) -> Option<TextureId> {
    let key = (name, [c.r(), c.g(), c.b()]);
    CACHE.with_borrow_mut(|m| {
        if let Some(t) = m.get(&key) {
            return Some(t.id());
        }
        let img = render(name, c)?;
        let t = ctx.load_texture(format!("menuicon-{name}-{:?}", key.1), img, egui::TextureOptions::LINEAR);
        let id = t.id();
        m.insert(key, t);
        Some(id)
    })
}

/// Old labels began with an emoji symbol (“🔍 Search”). Here a symbol → an icon of the set: the label in the code
/// stays the same, and the Lucide icon is drawn (`gbutton`, `glabel`, `gimage`).
const GLYPHS: &[(&str, &str)] = &[
    ("🔍+", "zoom-in"),
    ("🔍−", "zoom-out"),
    ("🔍", "search"),
    ("🔎", "search"),
    ("📁", "folder"),
    ("🖥", "monitor"),
    ("🌐", "globe"),
    ("🔒", "lock"),
    ("🗑", "trash-2"),
    ("⏹", "circle-stop"),
    ("💾", "save"),
    ("📄", "file-text"),
    ("⏳", "hourglass"),
    ("📜", "scroll-text"),
    ("🔄", "refresh-cw"),
    ("📚", "library"),
    ("🗂", "layers"),
    ("⧉", "layers"),
    ("➕", "plus"),
    ("▶", "play"),
    ("⏸", "pause"),
    ("✎", "pencil"),
    ("✏", "pencil"),
    ("✔", "check"),
    ("✅", "circle-check"),
    ("↺", "rotate-ccw"),
    ("↶", "undo-2"),
    ("⚠", "triangle-alert"),
    ("⚑", "flag"),
    ("⌨", "square-terminal"),
    ("★", "star"),
    ("⬅", "arrow-left"),
    ("➡", "arrow-right"),
    ("⬆", "arrow-up"),
    ("⬇", "arrow-down-to-line"),
    ("🏠", "house"),
    ("🔗", "link"),
    ("⏶", "chevron-up"),
    ("⏷", "chevron-down"),
    ("⌃", "chevron-up"),
    ("⌄", "chevron-down"),
    ("⏴", "chevron-left"),
    ("⏵", "chevron-right"),
    ("⬚", "scan"),
    ("⛶", "maximize"),
    ("◐", "contrast"),
    ("📌", "pin"),
    ("⬡", "binary"),
    ("⇋", "flip-horizontal"),
    ("⇅", "flip-vertical"),
    ("📋", "copy"),
    ("✂", "crop"),
    ("↗", "external-link"),
    ("⇄", "arrow-left-right"),
    ("☰", "grip-vertical"),
    ("✕", "x"),
    ("📦", "archive"),
    ("ⓘ", "info"),
    ("⟲", "rotate-ccw"),
    ("⟳", "rotate-cw"),
    ("▢", "square-dashed"),
];

/// “🔍 Search” → (the icon “search”, “Search”); without a known symbol at the start — (None, the whole label).
pub fn split(s: &str) -> (Option<&'static str>, &str) {
    for (g, name) in GLYPHS {
        if let Some(rest) = s.strip_prefix(g) {
            return (Some(name), rest.trim_start_matches('\u{fe0f}').trim_start());
        }
    }
    (None, s)
}

/// Icon by the symbol at the start of a label (in the colour `c`).
pub fn gimage(ctx: &Context, s: &str, c: Color32, size: f32) -> Option<Image<'static>> {
    let name = split(s).0?;
    let t = icon_color(ctx, name, c)?;
    Some(Image::new(egui::load::SizedTexture::new(t, vec2(size, size))))
}

/// A button from a label with a symbol at the start: an icon of the set + the rest of the text (or only the icon).
pub fn gbutton(ui: &Ui, s: impl Into<Caption>) -> Button<'static> {
    gbutton_c(ui, s, None)
}

/// The same with an own colour of the icon and text.
pub fn gbutton_c(ui: &Ui, s: impl Into<Caption>, color: Option<Color32>) -> Button<'static> {
    let s = s.into();
    let text = |t: &str| match color {
        Some(c) => RichText::new(t).color(c),
        None => RichText::new(t),
    };
    match gimage(ui.ctx(), s.id(), color.unwrap_or_else(|| tone_color(Tone::Text)), SIZE - 2.0) {
        Some(im) if s.bare().is_empty() => Button::image(im),
        Some(im) => Button::image_and_text(im, text(s.bare())),
        None => Button::new(text(s.t())),
    }
}

/// `ui.button("🔍 Шукати")` with an icon of the set.
pub fn gbtn(ui: &mut Ui, s: impl Into<Caption>) -> Response {
    let b = gbutton(ui, s);
    ui.add(b)
}

/// A toggle tab (like `selectable_label`) with an icon of the set instead of the symbol at the start.
pub fn gtab(ui: &mut Ui, s: impl Into<Caption>, on: bool, text: impl FnOnce(&str) -> RichText) -> Response {
    let s = s.into();
    let c = if on { ui.visuals().selection.stroke.color } else { ui.visuals().text_color() };
    let b = match gimage(ui.ctx(), s.id(), c, SIZE - 2.0) {
        Some(im) if s.bare().is_empty() => Button::image(im),
        Some(im) => Button::image_and_text(im, text(s.bare())),
        None => Button::new(text(s.t())),
    };
    ui.add(b.selected(on).frame_when_inactive(on))
}

/// A menu button with an icon of the set instead of the symbol at the start of the label.
pub fn gmenu<R>(ui: &mut Ui, s: impl Into<Caption>, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
    let s = s.into();
    let c = ui.visuals().text_color();
    match gimage(ui.ctx(), s.id(), c, SIZE - 2.0) {
        Some(im) => ui.menu_image_text_button(im, s.bare(), add),
        None => ui.menu_button(s.t(), add),
    }
}

/// A label with a symbol at the start: an icon of the set in the text colour + the rest of the text.
pub fn glabel(ui: &mut Ui, s: impl Into<Caption>, color: Option<Color32>, text: impl FnOnce(&str) -> RichText) -> Response {
    let s = s.into();
    let mut rt = text(s.bare());
    if let Some(c) = color {
        rt = rt.color(c);
    }
    if split(s.id()).0.is_none() {
        return ui.label(rt);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let c = color.unwrap_or_else(|| ui.visuals().text_color());
        if let Some(im) = gimage(ui.ctx(), s.id(), c, SIZE - 2.0) {
            ui.add(im);
        }
        ui.label(rt)
    })
    .inner
}

const SIZE: f32 = 16.0;

/// The picture in the icon column: an icon or an empty place (so that the labels line up).
fn slot(tex: Option<TextureId>) -> Image<'static> {
    match tex {
        Some(t) => Image::new(egui::load::SizedTexture::new(t, vec2(SIZE, SIZE))),
        None => Image::new(egui::load::SizedTexture::new(TextureId::default(), vec2(SIZE, SIZE))).tint(Color32::TRANSPARENT),
    }
}

/// Icon for an item: from the set by the label, otherwise the one passed (`fallback`), for an item that is on and
/// has no icon — “✓”.
fn pick(ctx: &Context, text: &str, fallback: Option<TextureId>, on: bool) -> Option<TextureId> {
    lookup(text)
        .and_then(|(n, t)| icon(ctx, n, t))
        .or(fallback)
        .or_else(|| if on { icon(ctx, "check", Text) } else { None })
}

/// A menu item: icon, label without the checkbox, the key on the right.
pub fn item(ui: &mut Ui, enabled: bool, ic: Option<TextureId>, label: impl Into<Caption>, shortcut: &str) -> Response {
    let label = label.into();
    let on = label.on == Some(true);
    let tex = pick(ui.ctx(), label.id(), ic, on);
    let under = ui.painter().add(egui::Shape::Noop);
    // the tile of a tick reaches 3 beyond its icon: with the usual 4 it touched the text
    let gap = std::mem::replace(&mut ui.spacing_mut().icon_spacing, 8.0);
    let r = ui.add_enabled(enabled, Button::image_and_text(slot(tex), shown(tex, label.t())).shortcut_text(shortcut));
    ui.spacing_mut().icon_spacing = gap;
    if on {
        // What is on: a tile with room around the icon, as the pressed buttons of the menu bar have it. A background of the
        // picture itself ended right at its edge and looked like a flaw (until 0.51.2)
        let middle = egui::pos2(r.rect.left() + ui.spacing().button_padding.x + SIZE / 2.0, r.rect.center().y);
        let tile = egui::Rect::from_center_size(middle, vec2(SIZE + 6.0, SIZE + 6.0));
        let accent = crate::theme::pal().accent;
        ui.painter().set(under, egui::Shape::rect_filled(tile, 5.0, accent.gamma_multiply(0.35)));
        ui.painter().rect_stroke(tile, 5.0, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.8)), egui::StrokeKind::Inside);
    }
    r
}

/// The label next to an icon: without the symbol at the start (“★ Add to favorites”), otherwise there are two icons
/// in a row.
fn shown(tex: Option<TextureId>, s: &str) -> &str {
    match (tex, split(s)) {
        (Some(_), (Some(_), rest)) if !rest.is_empty() => rest,
        _ => s,
    }
}

/// A submenu with an icon in the same column as the items.
pub fn submenu<R>(ui: &mut Ui, title: impl Into<Caption>, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
    let title = title.into();
    let tex = pick(ui.ctx(), title.id(), None, title.on == Some(true));
    let gap = std::mem::replace(&mut ui.spacing_mut().icon_spacing, 8.0);
    let r = ui.menu_image_text_button(slot(tex), shown(tex, title.t()), |ui| {
        ui.spacing_mut().icon_spacing = gap;
        add(ui)
    });
    ui.spacing_mut().icon_spacing = gap;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_have_icons() {
        for (g, name) in GLYPHS {
            assert!(ICONS.iter().any(|i| i.0 == *name), "немає значка {name} для {g}");
        }
        assert_eq!(split("🔍 Шукати"), (Some("search"), "Шукати"));
        assert_eq!(split("🔍+"), (Some("zoom-in"), ""));
        assert_eq!(split("Без значка"), (None, "Без значка"));
        assert_eq!(shown(Some(TextureId::default()), "★ Додати в обране"), "Додати в обране");
        assert_eq!(shown(None, "★ Додати в обране"), "★ Додати в обране");
    }

    #[test]
    fn map_is_complete() {
        // every icon of the table is among the built-in SVGs, the labels do not repeat
        let mut seen = std::collections::HashSet::new();
        for (label, name, _) in MAP {
            assert!(ICONS.iter().any(|i| i.0 == *name), "немає значка {name} для «{label}»");
            assert!(seen.insert(*label), "повтор підпису «{label}»");
            assert_eq!(clean(label), *label, "підпис «{label}» має бути вже очищений");
        }
        assert!(ICONS.iter().any(|i| i.0 == "check"));
        // an item that was renamed in the code silently loses its icon
        let texts: std::collections::HashSet<String> = crate::i18n::built_in("en").lines().filter_map(|l| l.strip_prefix("uk: ")).map(|k| clean(&k.replace("\\t", "\t")).to_string()).collect();
        let gone: Vec<_> = MAP.iter().filter(|m| !texts.contains(m.0)).map(|m| m.0).collect();
        assert!(gone.is_empty(), "no such text any more: {gone:?}");
    }

    #[test]
    fn labels() {
        assert_eq!(check(true, k!("Режим прапорців")).on, Some(true));
        assert_eq!((raw("★ Моє").bare(), raw("★ Моє").id()), ("Моє", "★ Моє"));
        assert_eq!(lookup("☑ Панель пошуку").map(|x| x.0), Some("search"));
        assert_eq!(lookup("Налаштування…").map(|x| x.0), Some("settings"));
        assert_eq!(lookup("Деталі\tCtrl+1").map(|x| x.0), Some("rows-2"));
        assert_eq!(lookup("★ Додати в обране").map(|x| x.0), Some("star"));
        assert!(lookup("Невідомий пункт").is_none());
    }

    #[test]
    fn renders() {
        // the SVG of every icon is drawn and is not empty
        for (name, _) in ICONS {
            let img = render(name, Color32::from_rgb(200, 100, 50)).unwrap_or_else(|| panic!("{name}"));
            assert!(img.pixels.iter().any(|p| p.a() > 0), "порожній значок {name}");
        }
    }
}
