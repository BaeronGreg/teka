//! Look of the settings pages (0.45): cards of sections, checkboxes in the accent colour, labels and the list of
//! options for the search.
//!
//! A page writes its options one after another, and `head` starts a new card: the background of the previous one is
//! drawn when its height is known. Every `head`, `check` and `radio` records its label — this is how the search
//! knows which option is on which page, and there is no separate list that could go stale (`record`).

use std::cell::RefCell;

use eframe::egui::{self, layers::ShapeIdx, Color32, CornerRadius, Response, RichText, Stroke, StrokeKind, Ui};

// Distances are those of Microsoft for Windows 11 (“Content layout and spacing”): everything in steps of 4; do not set them by
// eye. The check: `designcheck.py` (teka-diag) measures the cards on pictures of all pages.
/// From the edge of a card to its text, on every side.
pub const PAD: f32 = 16.0;
/// Between cards.
const GAP: f32 = 12.0;
/// Between buttons, and between a control and what stands above or below it.
const BETWEEN: f32 = 8.0;
/// Between choices of one group: with the line of 20 — 24 from one to the next.
const CHOICE: f32 = 4.0;
/// More room after an explanation than before it.
const AFTER_NOTE: f32 = 4.0;
/// Wider lines are hard to read.
pub const MAX_WIDTH: f32 = 820.0;

#[derive(Default)]
struct State {
    /// An open card: the place for the background, the top edge and where the content starts.
    card: Option<(ShapeIdx, f32, f32)>,
    title: String,
    /// The search text in lowercase — what is found is highlighted.
    query: String,
    rec: Option<Vec<String>>,
    /// The bottom edge of the last check box that stands on a line of its own: a note right under it belongs to it.
    check: f32,
    /// Inside a table (`grid`).
    grid: bool,
    /// The bottom edge of the last check box or circle.
    choice: f32,
    /// The bottom edge of the last grey text, with `AFTER_NOTE`.
    note: f32,
    /// Where the last check box and the title of the card stand; None — the title of the page.
    check_at: Option<egui::Rect>,
    head_at: Option<egui::Rect>,
    /// Explanations gathered for one place: they are behind one mark.
    wait: Option<(Option<egui::Rect>, String)>,
    /// The ones of the page as a whole, by its title: the title is drawn before the page, so they are of the last frame.
    about: std::collections::HashMap<String, String>,
    now: String,
}

thread_local! {
    static ST: RefCell<State> = RefCell::default();
}

/// Start a page: the first card has no title.
pub fn begin(ui: &mut Ui, title: &str, query: &str) {
    // room between a box and its text, between the lines and inside the buttons; buttons and lists have an outline
    crate::app::dialog_style(ui);
    let sp = ui.spacing_mut();
    sp.icon_spacing = BETWEEN;
    sp.item_spacing = egui::vec2(BETWEEN, BETWEEN);
    sp.button_padding = egui::vec2(12.0, 4.0);
    sp.interact_size.y = 28.0;
    ST.with_borrow_mut(|s| {
        s.card = None;
        s.title = title.to_string();
        s.query = query.to_string();
        (s.check_at, s.head_at, s.wait) = (None, None, None);
        s.now.clear();
    });
    open(ui);
}

/// Finish a page: draw the background of the last card.
pub fn end(ui: &mut Ui) {
    explain(ui);
    close(ui);
    let new = ST.with_borrow_mut(|s| {
        let (title, now) = (s.title.clone(), std::mem::take(&mut s.now));
        let new = s.about.get(&title).is_none_or(|a| *a != now);
        s.about.insert(title, now);
        new
    });
    if new {
        ui.ctx().request_repaint();
    }
}

/// What is said about a page as a whole: for the mark at its title.
pub fn about(title: &str) -> String {
    ST.with_borrow(|s| s.about.get(title).cloned()).unwrap_or_default()
}

/// Puts the mark with the gathered explanations at its place.
fn explain(ui: &mut Ui) {
    let Some((at, text)) = ST.with_borrow_mut(|s| s.wait.take()) else { return };
    match at {
        Some(r) => {
            let x = (r.right() + 6.0).min(ui.max_rect().right() - 16.0);
            let rect = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 8.0), egui::Vec2::splat(16.0));
            // (an id of its own place: the page may have many)
            crate::app::help_mark(&mut ui.new_child(egui::UiBuilder::new().id_salt(("explain", text.len(), r.top() as i32 - ui.min_rect().top() as i32)).max_rect(rect)), &text);
        }
        None => ST.with_borrow_mut(|s| {
            if !s.now.is_empty() {
                s.now.push_str("\n\n");
            }
            s.now.push_str(&text);
        }),
    }
}

/// Read the labels of the options that `page` draws.
pub fn record(page: impl FnOnce()) -> Vec<String> {
    ST.with_borrow_mut(|s| s.rec = Some(Vec::new()));
    page();
    ST.with_borrow_mut(|s| s.rec.take()).unwrap_or_default()
}

/// Record a label; true — it matches the search.
fn seen(text: &str) -> bool {
    ST.with_borrow_mut(|s| {
        if let Some(r) = &mut s.rec {
            if !text.trim().is_empty() {
                r.push(text.to_string());
            }
        }
        !s.query.is_empty() && text.to_lowercase().contains(&s.query)
    })
}

fn open(ui: &mut Ui) {
    let idx = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui.add_space(PAD);
    let body = ui.cursor().top();
    ST.with_borrow_mut(|s| s.card = Some((idx, top, body)));
}

fn close(ui: &mut Ui) {
    let Some((idx, top, body)) = ST.with_borrow_mut(|s| s.card.take()) else { return };
    let mut bottom = ui.min_rect().bottom();
    if bottom <= body {
        return; // an empty card
    }
    if (bottom - ST.with_borrow(|s| s.note)).abs() < 0.5 {
        bottom -= AFTER_NOTE; // at the end of a card it is not needed
    }
    let pl = crate::theme::pal();
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range().expand(PAD), top..=bottom + PAD);
    ui.painter().set(idx, egui::epaint::RectShape::new(rect, CornerRadius::same(8), pl.head, Stroke::new(1.0_f32, pl.line), StrokeKind::Inside));
    // the next card begins exactly `GAP` below this one, whatever stood last
    ui.add_space(bottom + PAD + GAP - ui.cursor().top());
}

/// Start of a table: inside it the columns keep the distances (`Ui::add_space` in a grid ends a debug build).
pub fn grid<R>(ui: &mut Ui, g: egui::Grid, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let was = ST.with_borrow_mut(|s| std::mem::replace(&mut s.grid, true));
    let r = g.show(ui, add);
    ST.with_borrow_mut(|s| s.grid = was);
    r
}

/// Lines of a list (keys, buttons with an order): closer than separate controls.
pub fn list(ui: &mut Ui) {
    let sp = ui.spacing_mut();
    sp.interact_size.y = 20.0;
    sp.item_spacing.y = CHOICE;
    sp.button_padding.y = 1.0;
}

/// A symbol inside a sentence → the icon that stands on the button it speaks of (the symbol of the font looks different).
const INLINE: [(&str, &str); 5] = [("+", "plus"), ("✕", "x"), ("🏠", "house"), ("📏", "ruler"), ("☰", "grip-vertical")];

/// The text around the first such symbol: before it, its icon, after it; without the quotes of any language around it. “+” is
/// the button of a new tab only in quotes, and not in explanations, where it may be a sign of arithmetic.
fn inline(text: &str, plus: bool) -> Option<(&str, &'static str, &str)> {
    INLINE.iter().find_map(|(s, icon)| {
        text.match_indices(s).find_map(|(at, _)| {
            let (a, b) = (&text[..at], &text[at + s.len()..]);
            let bare = a.trim_end().strip_suffix(['«', '“', '„', '"']).zip(b.trim_start().strip_prefix(['»', '”', '“', '"']));
            match bare {
                Some((a, b)) => (*s != "+" || plus).then_some((a, *icon, b)),
                None => (*s != "+").then_some((a, *icon, b)),
            }
        })
    })
}

/// The button a text speaks of, small and in the same look: a tile with its icon.
const TILE: f32 = 18.0;

fn small_button(ui: &Ui, c: egui::Pos2, icon: &'static str) {
    let pl = crate::theme::pal();
    ui.painter().rect_filled(egui::Rect::from_center_size(c, egui::Vec2::splat(TILE)), 4.0, pl.dim.gamma_multiply(0.28));
    if icon == "x" {
        crate::panel::cross(ui.painter(), c, pl.text);
    } else if let Some(t) = crate::menuicons::icon_color(ui.ctx(), icon, pl.text) {
        ui.painter().image(t, egui::Rect::from_center_size(c, egui::Vec2::splat(14.0)), egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
    }
}

/// A label with such an icon in the line; it is wrapped like any other.
pub fn label(ui: &mut Ui, text: &str, style: impl Fn(&str) -> RichText, color: Color32) -> Response {
    label_with(ui, text, style, color, false)
}

fn label_with(ui: &mut Ui, text: &str, style: impl Fn(&str) -> RichText, color: Color32, plus: bool) -> Response {
    let Some((a, icon, b)) = inline(text, plus) else { return ui.label(style(text)) };
    // wide spaces keep the place, the button is painted over them
    let full = format!("{a}\u{2003}\u{2002}{b}");
    let (pos, galley, r) = egui::Label::new(style(&full)).wrap().layout_in_ui(ui);
    let at = a.chars().count();
    let l = galley.pos_from_cursor(egui::text::CCursor::new(at));
    let n = galley.pos_from_cursor(egui::text::CCursor::new(at + 2));
    ui.painter().galley(pos, galley, color);
    small_button(ui, pos + egui::vec2((l.left() + n.left()) / 2.0, l.center().y), icon);
    r
}

/// Title of a section — a new card. A title that repeats the name of the page is not shown.
pub fn head(ui: &mut Ui, text: &str) {
    explain(ui);
    let (fresh, same) = ST.with_borrow(|s| (s.card.is_some_and(|c| ui.cursor().top() <= c.2 + 0.5), s.title == text));
    if !fresh {
        close(ui);
        open(ui);
    }
    let hit = seen(text);
    ST.with_borrow_mut(|s| s.head_at = None);
    if !same && !text.is_empty() {
        let pl = crate::theme::pal();
        let color = if hit { pl.accent } else { pl.text };
        let at = label_with(ui, text, |t| RichText::new(t).size(15.0).strong().color(color), color, true).rect;
        ST.with_borrow_mut(|s| s.head_at = Some(at));
        ui.add_space(4.0);
    }
}

/// “Name — value”: the name in a column of its own, so that the values stand one under another.
pub fn row<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    const NAME: f32 = 190.0;
    seen(name);
    ui.horizontal(|ui| {
        let left = ui.cursor().left();
        // a long name goes to a second line: it must not push its control out of the column
        let font = egui::TextStyle::Body.resolve(ui.style());
        let wide = ui.painter().layout_no_wrap(name.to_owned(), font, Color32::WHITE).size().x > NAME - GAP;
        if wide {
            ui.allocate_ui(egui::vec2(NAME - GAP, 0.0), |ui| ui.add(egui::Label::new(name).wrap()));
        } else {
            ui.label(name);
        }
        ui.add_space((left + NAME - ui.cursor().left()).max(0.0));
        add(ui)
    })
    .inner
}

/// A subtitle inside a card.
pub fn sub(ui: &mut Ui, text: &str) {
    let hit = seen(text);
    let pl = crate::theme::pal();
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().color(if hit { pl.accent } else { pl.text }));
}

/// An explanation: not on the page but behind a “?” — of the check box right above it, or else of the title of the card or
/// page. What must be seen without asking (a state, a warning) is `say`.
pub fn note(ui: &mut Ui, text: &str) {
    let gap = ui.spacing().item_spacing.y;
    let top = ui.cursor().top();
    let level = !ui.layout().is_horizontal();
    let at = ST.with_borrow(|s| if level && (top - gap - s.check).abs() < 1.0 { s.check_at } else { s.head_at });
    if ST.with_borrow(|s| s.wait.as_ref().is_some_and(|w| w.0 != at)) {
        explain(ui);
    }
    ST.with_borrow_mut(|s| match &mut s.wait {
        Some((_, all)) => {
            all.push_str("\n\n");
            all.push_str(text);
        }
        w => *w = Some((at, text.to_string())),
    });
}

/// A grey text that is always seen. Right under a check box it is moved in to the text of the box and stands closer to it.
pub fn say(ui: &mut Ui, text: &str) {
    // the mark belongs to what stands above: later it could get into a part that is turned off and be paler
    explain(ui);
    let gap = ui.spacing().item_spacing.y;
    let dim = crate::theme::pal().dim;
    let style = |t: &str| RichText::new(t).size(12.5).color(dim);
    let below = !ui.layout().is_horizontal() && (ui.cursor().top() - gap - ST.with_borrow(|s| s.check)).abs() < 1.0;
    if below {
        let indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        ui.add_space(-CHOICE);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(indent);
            ui.vertical(|ui| label(ui, text, style, dim));
        });
    } else {
        label(ui, text, style, dim);
    }
    ui.add_space(AFTER_NOTE);
    ST.with_borrow_mut(|s| s.note = ui.min_rect().bottom());
}

/// A checkbox or radio button that is on — in the accent colour, one that is off — with a visible frame.
fn marked(ui: &mut Ui, on: bool, text: &str, add: impl FnOnce(&mut Ui, RichText) -> Response) -> Response {
    let pl = crate::theme::pal();
    let hit = seen(text);
    let old = ui.visuals().widgets.clone();
    let w = &mut ui.visuals_mut().widgets;
    for v in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.noninteractive] {
        if on {
            let (fill, ink) = crate::theme::main_colors();
            v.bg_fill = fill;
            v.bg_stroke = Stroke::new(1.0_f32, fill);
            v.fg_stroke = Stroke::new(2.0_f32, ink);
        } else {
            // in the black theme the background of lists is black, and an empty circle would merge with the window
            v.bg_fill = if crate::theme::is_own() { pl.control } else { pl.list_bg };
            v.bg_stroke = Stroke::new(1.0_f32, pl.hidden);
        }
    }
    if !on {
        w.hovered.bg_stroke.color = pl.accent;
    }
    // choices one under another stay together: a line as high as a button set them too far apart
    let high = ui.spacing().interact_size.y;
    let below = !ui.layout().is_horizontal() && (ui.cursor().top() - ui.spacing().item_spacing.y - ST.with_borrow(|s| s.choice)).abs() < 1.0;
    if !ui.layout().is_horizontal() {
        ui.spacing_mut().interact_size.y = 20.0;
        if below && !ST.with_borrow(|s| s.grid) {
            ui.add_space(CHOICE - BETWEEN);
        }
    }
    let words = RichText::new(text).color(if hit { pl.accent } else { pl.text });
    let r = if ui.layout().is_horizontal() || ST.with_borrow(|s| s.grid) {
        add(ui, words)
    } else {
        // room for the “?” of an explanation that may follow (`note`): a line over the whole width had it on its last letters
        let room = egui::vec2(ui.available_width() - 22.0, 0.0);
        ui.allocate_ui_with_layout(room, egui::Layout::top_down(egui::Align::LEFT), |ui| add(ui, words)).inner
    };
    ui.spacing_mut().interact_size.y = high;
    ST.with_borrow_mut(|s| s.choice = r.rect.bottom());
    ui.visuals_mut().widgets = old;
    // choices in one line stand apart: a circle is nearer to its own text than to the text before it
    // in a grid the columns keep the distance, and `add_space` there ends the program
    if ui.layout().is_horizontal() && !text.is_empty() && !ST.with_borrow(|s| s.grid) {
        ui.add_space(BETWEEN);
    }
    r
}

/// Choosing a theme: the circle is filled with the colour of the theme itself (dark — dark grey, light — white, as
/// in Windows — half and half, black — black); the selected theme has a thick rim in the accent colour.
pub fn theme_radio(ui: &mut Ui, cur: &mut crate::theme::ThemeKind, val: crate::theme::ThemeKind, text: &str, fill: Color32) -> Response {
    use crate::theme::ThemeKind;
    let pl = crate::theme::pal();
    let on = *cur == val;
    let hit = seen(text);
    let galley = egui::WidgetText::from(RichText::new(text).color(if hit { pl.accent } else { pl.text })).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body);
    let d = ui.spacing().icon_width + 2.0;
    let gap = ui.spacing().icon_spacing + 2.0;
    let size = egui::vec2(d + gap + galley.size().x, d.max(galley.size().y));
    let (rect, mut r) = ui.allocate_exact_size(size, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, text));
    if r.clicked() && !on {
        *cur = val;
        r.mark_changed();
    }
    let c = egui::pos2(rect.left() + d / 2.0, rect.center().y);
    let rad = d / 2.0 - 1.0;
    let dark = Color32::from_gray(40);
    let light = Color32::from_gray(245);
    let p = ui.painter();
    match val {
        ThemeKind::System => {
            // the left half is dark, the right one is light
            p.circle_filled(c, rad, dark);
            let pts: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 24.0;
                    egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
                })
                .collect();
            p.add(egui::Shape::convex_polygon(pts, light, Stroke::NONE));
        }
        _ => {
            p.circle_filled(c, rad, fill);
        }
    }
    let ring = if on {
        Stroke::new(2.5_f32, pl.accent)
    } else if r.hovered() {
        Stroke::new(1.5_f32, pl.accent)
    } else {
        Stroke::new(1.0_f32, pl.hidden)
    };
    p.circle_stroke(c, rad, ring);
    p.galley(egui::pos2(rect.left() + d + gap, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    r
}

pub fn check(ui: &mut Ui, on: &mut bool, text: impl AsRef<str>) -> Response {
    let r = marked(ui, *on, text.as_ref(), |ui, t| {
        // without a text there is no room for one either
        if text.as_ref().is_empty() {
            return ui.add(egui::Checkbox::without_text(on));
        }
        let Some((a, icon, b)) = inline(text.as_ref(), true) else { return ui.checkbox(on, t) };
        let color = crate::theme::pal().text;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let mut r = ui.checkbox(on, RichText::new(a).color(color));
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, text.as_ref()));
            let (tile, t) = ui.allocate_exact_size(egui::Vec2::splat(TILE), egui::Sense::click());
            small_button(ui, tile.center(), icon);
            let rest = ui.add(egui::Label::new(RichText::new(b).color(color)).selectable(false).sense(egui::Sense::click()));
            if t.clicked() || rest.clicked() {
                *on = !*on;
                r.mark_changed();
            }
            r | t | rest
        })
        .inner
    });
    let bottom = if ui.layout().is_horizontal() { f32::NEG_INFINITY } else { r.rect.bottom() };
    ST.with_borrow_mut(|s| (s.check, s.check_at) = (bottom, Some(r.rect)));
    r
}

pub fn radio<T: PartialEq>(ui: &mut Ui, cur: &mut T, val: T, text: impl AsRef<str>) -> Response {
    marked(ui, *cur == val, text.as_ref(), |ui, t| ui.radio_value(cur, val, t))
}

/// One look for everything that can be taken away in the settings: a check box at every row or card and under the list “+ Add”
/// with “Remove selected” (`Picks`, `folders`). There is no ✕ anywhere.
///
/// A thing of several fields is a card: the check box at the left, and beside it lines made by `field` — the names in a column,
/// all fields up to the same right edge.
pub fn card(ui: &mut Ui, picks: &mut Picks, i: usize, add: impl FnOnce(&mut Ui)) {
    let pl = crate::theme::pal();
    let line = if picks.has(i) { pl.accent } else { pl.line };
    egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(12)).stroke(Stroke::new(1.0_f32, line)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.vertical(|ui| {
                ui.add_space(4.0);
                picks.row(ui, i);
            });
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                add(ui);
            });
        });
    });
    ui.add_space(4.0);
}

/// How wide the column of these names is in the language in use.
pub fn names_width(ui: &Ui, names: &[crate::i18n::TextKey]) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    names.iter().map(|n| ui.painter().layout_no_wrap(n.t().to_owned(), font.clone(), Color32::WHITE).size().x.ceil()).fold(0.0, f32::max) + GAP
}

/// A line of a card: the name (a key of the translation) and what `add` puts beside it, in the width that is left.
pub fn field(ui: &mut Ui, names: f32, name: crate::i18n::TextKey, add: impl FnOnce(&mut Ui, f32)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        crate::app::label_in(ui, [names, 28.0], egui::Label::new(name.t()));
        ui.spacing_mut().item_spacing.x = 8.0;
        let w = ui.available_width();
        add(ui, w);
    });
}

/// Chosen rows of a list, by their numbers.
pub struct Picks {
    id: egui::Id,
    n: usize,
    set: std::collections::BTreeSet<usize>,
}

impl Picks {
    pub fn load(ui: &Ui, name: &str, n: usize) -> Self {
        let id = egui::Id::unique(("settings-picks", name));
        let mut set: std::collections::BTreeSet<usize> = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        set.retain(|i| *i < n);
        Picks { id, n, set }
    }

    pub fn has(&self, i: usize) -> bool {
        self.set.contains(&i)
    }

    pub fn toggle(&mut self, i: usize) {
        if !self.set.remove(&i) {
            self.set.insert(i);
        }
    }

    /// The check box of the head: all or none.
    pub fn all(&mut self, ui: &mut Ui) {
        let mut on = self.n > 0 && self.set.len() == self.n;
        let some = !on && !self.set.is_empty();
        let r = tick(ui, egui::Checkbox::without_text(&mut on).indeterminate(some));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, crate::i18n::t("Виділити все")));
        if r.on_hover_text(crate::i18n::t("Виділити все")).changed() {
            self.set = if on { (0..self.n).collect() } else { Default::default() };
        }
    }

    pub fn row(&mut self, ui: &mut Ui, i: usize) {
        let mut on = self.has(i);
        if tick(ui, egui::Checkbox::without_text(&mut on)).changed() {
            self.toggle(i);
        }
    }

    /// “Select all” above cards, which have no head of their own.
    pub fn all_line(&mut self, ui: &mut Ui) {
        if self.n < 2 {
            return;
        }
        ui.horizontal(|ui| {
            ui.add_space(13.0);
            self.all(ui);
            ui.label(crate::i18n::t("Виділити все"));
        });
    }

    /// The buttons under the list: true — a new one is wanted. What was chosen is given to `remove`, from the end.
    pub fn buttons(self, ui: &mut Ui, add: &str, remove: impl FnMut(usize)) -> bool {
        self.buttons_and(ui, add, remove, |_| {})
    }

    /// The same with a menu of ready examples between them.
    pub fn buttons_and(mut self, ui: &mut Ui, add: &str, mut remove: impl FnMut(usize), more: impl FnOnce(&mut Ui)) -> bool {
        let new = ui
            .horizontal(|ui| {
                let new = ui.button(add).clicked();
                more(ui);
                if self.n > 0 {
                    let b = crate::menuicons::gbutton(ui, k!("🗑 Прибрати вибрані"));
                    if ui.add_enabled(!self.set.is_empty(), b).on_disabled_hover_text(crate::i18n::t("Позначте рядки у списку")).clicked() {
                        self.set.iter().rev().for_each(|i| remove(*i));
                        self.set.clear();
                    }
                }
                new
            })
            .inner;
        ui.data_mut(|d| d.insert_temp(self.id, self.set));
        new
    }
}

/// A check box in a place of 20 by 20, level with the row.
fn tick(ui: &mut Ui, b: egui::Checkbox<'_>) -> Response {
    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.spacing_mut().interact_size.y = 20.0;
    c.add(b)
}

/// A list of folders. `mine` — which entries of `list` belong to it; `title` — of the window for choosing one.
pub fn folders(ui: &mut Ui, name: &str, list: &mut Vec<String>, mine: impl Fn(&str) -> bool, title: &str) {
    let at: Vec<usize> = (0..list.len()).filter(|i| mine(&list[*i])).collect();
    let mut picks = Picks::load(ui, name, at.len());
    let pl = crate::theme::pal();
    if !at.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            picks.all(ui);
            ui.strong(crate::i18n::t("Тека"));
        });
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, i) in at.iter().enumerate() {
            let sel = picks.has(n);
            let (r, row) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
            row.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, &list[*i]));
            let bg = if sel { Some(pl.accent.gamma_multiply(0.45)) } else if row.hovered() { Some(pl.hover) } else { (n % 2 == 0).then(|| ui.visuals().faint_bg_color) };
            if let Some(bg) = bg {
                let up = if sel && n > 0 && picks.has(n - 1) { 0 } else { 4 };
                let down = if sel && picks.has(n + 1) { 0 } else { 4 };
                ui.painter().rect_filled(r, CornerRadius { nw: up, ne: up, sw: down, se: down }, bg);
            }
            let place = egui::Rect::from_min_size(egui::pos2(r.left() + 4.0, r.center().y - 10.0), egui::Vec2::splat(20.0));
            picks.row(&mut ui.new_child(egui::UiBuilder::new().id_salt((name, n)).max_rect(place)), n);
            let g = egui::WidgetText::from(list[*i].as_str()).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 44.0, egui::TextStyle::Body);
            ui.painter().galley(egui::pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, pl.text);
            if row.clicked() {
                picks.toggle(n);
            }
        }
    });
    let mut gone = Vec::new();
    if picks.buttons(ui, crate::i18n::t("+ Додати теку…"), |n| gone.push(at[n])) {
        let start = at.last().map_or_else(|| std::path::PathBuf::from("C:\\"), |i| std::path::PathBuf::from(&list[*i]));
        if let Some(p) = crate::install::pick_folder_titled(&start, title) {
            let p = p.to_string_lossy().into_owned();
            if !list.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                list.push(p);
            }
        }
    }
    gone.into_iter().for_each(|i| {
        list.remove(i);
    });
}

/// A path that need not be typed: the field and a button with the window of Windows for a folder or a program.
pub fn path_field(ui: &mut Ui, path: &mut String, width: f32, hint: &str, folder: bool) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = ui.add_sized([width - 42.0, 28.0], egui::TextEdit::singleline(path).hint_text(hint));
        let tip = (if folder { k!("Вибрати теку") } else { k!("Вибрати програму") }).t();
        let b = crate::menuicons::gbutton(ui, k!("📁")).min_size(egui::vec2(36.0, 28.0));
        if ui.add(b).on_hover_text(tip).clicked() {
            let now = std::path::PathBuf::from(crate::win::expand_env(path.trim()));
            let picked = if folder {
                crate::install::pick_folder_titled(&now, tip)
            } else {
                crate::win::open_file_dialog(tip, now.parent().filter(|d| crate::win::stands(d) == Some(crate::win::Kind::Dir)), &[(crate::i18n::t("Програми"), "*.exe;*.com;*.bat;*.cmd"), (crate::i18n::t("Усі файли"), "*.*")])
            };
            if let Some(p) = picked {
                *path = p.to_string_lossy().into_owned();
            }
        }
        r
    })
    .inner
}

/// A row of the list on the left over the whole width: the selected one — in the accent colour.
pub fn nav_row(ui: &mut Ui, icon: Option<&'static str>, text: &str, sel: bool, strong: bool, indent: f32, open: Option<bool>) -> Response {
    let pl = crate::theme::pal();
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), if strong { 30.0 } else { 26.0 }), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    if sel {
        ui.painter().rect_filled(rect, 5.0, pl.accent.gamma_multiply(0.45));
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 5.0, pl.hover);
    }
    let mut x = rect.left() + 8.0 + indent;
    if let Some(t) = icon.and_then(|i| crate::menuicons::icon_color(ui.ctx(), i, pl.accent)) {
        let ir = egui::Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), egui::Vec2::splat(16.0));
        ui.painter().image(t, ir, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        x += 25.0;
    }
    let right = if open.is_some() { rect.right() - 24.0 } else { rect.right() - 6.0 };
    let font = egui::FontId::proportional(14.0);
    let galley = egui::WidgetText::from(RichText::new(text).font(font).color(pl.text)).into_galley(ui, Some(egui::TextWrapMode::Truncate), right - x, egui::TextStyle::Body);
    ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, pl.text);
    if let Some(o) = open {
        if let Some(t) = crate::menuicons::icon_color(ui.ctx(), if o { "chevron-down" } else { "chevron-right" }, pl.dim) {
            let ir = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), egui::Vec2::splat(13.0));
            ui.painter().image(t, ir, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
    r
}

/// A colour circle; the selected one has a ring.
pub fn swatch(ui: &mut Ui, color: Color32, name: &str, sel: bool) -> Response {
    let pl = crate::theme::pal();
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, name));
    ui.painter().circle_filled(rect.center(), 10.0, color);
    if sel || r.hovered() {
        ui.painter().circle_stroke(rect.center(), 13.5, Stroke::new(2.0_f32, if sel { pl.text } else { pl.hidden }));
    }
    r.on_hover_text(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_in_texts() {
        assert_eq!(inline("Кнопка «✕» на вкладці", false), Some(("Кнопка ", "x", " на вкладці")));
        for s in ["B «+» c", "B “+” c", "B „+“ c", "B „+” c", "B « + » c", "B «\u{a0}+\u{a0}» c"] {
            assert_eq!(inline(s, true), Some(("B ", "plus", " c")), "{s}");
            assert_eq!(inline(s, false), None, "{s}");
        }
        assert_eq!(inline("a + b, Ctrl+T", true), None);
        assert_eq!(inline("«Додому» 🏠 x", false), Some(("«Додому» ", "house", " x")));
    }
}
