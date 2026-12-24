//! The context menu of text fields (0.44.1): a right click in the focused field (renaming, path bar, search,
//! dialogs…) — “Undo / Cut / Copy / Paste / Delete / Select all / Case ▸”.
//!
//! There is one menu for the whole program, and it does not know which string the field belongs to: the actions are
//! carried out with **egui events** (`Event::Copy`, `Event::Paste`, Ctrl+Z…) that `inject` puts into the next frame
//! (`App::raw_input_hook`), so the field itself handles them like real key presses. Case: the field cuts the
//! selected text (`Event::Cut`), we take the copy command from the frame's output (the clipboard does not change),
//! and the converted text is pasted back and selected again.
//!
//! While the menu is open, egui does not take the focus from the field on a click elsewhere
//! (`SurrenderFocusOn::Never`), otherwise a click on an item would finish the renaming before the action reached the
//! field.

use egui::{Context, Event, Id, Key, Modifiers, Pos2, Rect};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq)]
pub enum Case {
    Upper,
    Lower,
    FirstWord,
    AllWords,
    ExtUpper,
    ExtLower,
}

#[derive(Default)]
struct St {
    /// The open menu: the field, the point of the click and whether “Case ▸” is expanded.
    open: Option<(Id, Pos2, bool)>,
    /// Events for the next frame.
    pending: Vec<Event>,
    /// Changing the case: (field, how, start of the selection in characters), waiting for the cut text.
    case: Option<(Id, Case, usize)>,
    /// After pasting — select again (field, start, length).
    reselect: Option<(Id, usize, usize)>,
    /// Selection of the focused field in the previous frame: a right click in egui puts the cursor at the click and
    /// clears the selection, and the menu has to work with what was selected.
    last_sel: Option<(Id, egui::text::CCursorRange)>,
}

thread_local! {
    static ST: RefCell<St> = RefCell::default();
}

/// `raw_input_hook`: put in the events; Esc with the menu open only closes the menu.
pub fn inject(raw: &mut egui::RawInput) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.open.is_some() {
            let esc = |e: &Event| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. });
            if raw.events.iter().any(esc) {
                raw.events.retain(|e| !matches!(e, Event::Key { key: Key::Escape, .. }));
                s.open = None;
            }
        }
        raw.events.append(&mut s.pending);
    });
}

fn key(k: Key, ctrl: bool) -> Event {
    let modifiers = if ctrl { Modifiers { ctrl: true, command: true, ..Default::default() } } else { Modifiers::NONE };
    Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// Selection of a field in characters (start, end).
fn selection(ctx: &Context, id: Id) -> Option<(usize, usize)> {
    let st = egui::TextEdit::load_state(ctx, id)?;
    let r = st.cursor.char_range()?;
    let (a, b) = (r.primary.index, r.secondary.index);
    Some((a.0.min(b.0), a.0.max(b.0)))
}

/// Converting the case. For an “extension” — only the part after the last dot.
pub fn change_case(s: &str, how: Case) -> String {
    fn cap(w: &str) -> String {
        let mut c = w.chars();
        match c.next() {
            Some(f) => f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect(),
            None => String::new(),
        }
    }
    match how {
        Case::Upper => s.to_uppercase(),
        Case::Lower => s.to_lowercase(),
        Case::FirstWord => cap(s),
        Case::AllWords => {
            let mut out = String::with_capacity(s.len());
            let mut word = String::new();
            for ch in s.chars() {
                if ch.is_alphanumeric() || ch == '\'' || ch == '’' {
                    word.push(ch);
                } else {
                    out.push_str(&cap(&word));
                    word.clear();
                    out.push(ch);
                }
            }
            out.push_str(&cap(&word));
            out
        }
        Case::ExtUpper | Case::ExtLower => match s.rfind('.') {
            Some(i) if i > 0 => {
                let ext = &s[i + 1..];
                let ext = if how == Case::ExtUpper { ext.to_uppercase() } else { ext.to_lowercase() };
                format!("{}.{ext}", &s[..i])
            }
            _ => s.to_string(),
        },
    }
}

/// Every frame (the main window, after drawing): open the menu with a right click, draw it, finish changing the
/// case.
pub fn frame(ctx: &Context) {
    // 1. changing the case: take the cut text from the frame's output and paste the converted one
    let case = ST.with(|s| s.borrow_mut().case.take());
    if let Some((id, how, start)) = case {
        let mut cut = None;
        ctx.output_mut(|o| {
            if let Some(i) = o.commands.iter().rposition(|c| matches!(c, egui::OutputCommand::CopyText(_))) {
                if let egui::OutputCommand::CopyText(t) = o.commands.remove(i) {
                    cut = Some(t);
                }
            }
        });
        if let Some(t) = cut {
            let new = change_case(&t, how);
            let len = new.chars().count();
            ST.with(|s| {
                let mut s = s.borrow_mut();
                s.pending.push(Event::Paste(new));
                s.reselect = Some((id, start, len));
            });
            ctx.request_repaint();
        }
        return;
    }
    let re = ST.with(|s| s.borrow_mut().reselect.take());
    if let Some((id, start, len)) = re {
        if let Some(mut st) = egui::TextEdit::load_state(ctx, id) {
            use egui::text::{CCursor, CCursorRange};
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(start), CCursor::new(start + len))));
            st.store(ctx, id);
            ctx.request_repaint();
        }
    }

    // 2. a right click in the focused field
    let (sec, pos) = ctx.input(|i| (i.pointer.secondary_clicked(), i.pointer.interact_pos()));
    if sec {
        if let (Some(id), Some(pos)) = (ctx.memory(|m| m.focused()), pos) {
            let over = egui::TextEdit::load_state(ctx, id).is_some() && ctx.read_response(id).is_some_and(|r| r.interact_rect.contains(pos));
            if over {
                let prev = ST.with(|s| s.borrow().last_sel).filter(|(f, _)| *f == id);
                if let (Some((_, r)), Some(mut st)) = (prev, egui::TextEdit::load_state(ctx, id)) {
                    st.cursor.set_char_range(Some(r));
                    st.store(ctx, id);
                }
                ST.with(|s| s.borrow_mut().open = Some((id, pos, false)));
            }
        }
    } else if !ctx.input(|i| i.pointer.secondary_down()) {
        // while the right button is down (the frame of the press — before the “click”), egui has already cleared the
        // selection of the field: do not remember it, otherwise the menu would restore an already cleared one
        // (0.46.7)
        let cur = ctx
            .memory(|m| m.focused())
            .and_then(|id| egui::TextEdit::load_state(ctx, id).and_then(|st| st.cursor.char_range()).map(|r| (id, r)));
        ST.with(|s| s.borrow_mut().last_sel = cur);
    }

    let Some((id, pos, sub)) = ST.with(|s| s.borrow().open) else {
        ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Clicks);
        return;
    };
    // the field disappeared (the renaming finished and so on) — so does the menu
    if ctx.memory(|m| m.focused()) != Some(id) {
        ST.with(|s| s.borrow_mut().open = None);
        ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Clicks);
        return;
    }
    ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);

    let t = crate::i18n::t;
    let sel = selection(ctx, id);
    let has_sel = sel.is_some_and(|(a, b)| a != b);
    let mut events: Vec<Event> = Vec::new();
    let mut case: Option<Case> = None;
    let mut close = false;
    let mut sub_open = sub;
    let mut sub_anchor: Option<Rect> = None;

    let item = |ui: &mut egui::Ui, label: &str, short: &str, on: bool| -> egui::Response {
        ui.add_enabled(on, egui::Button::new(label).shortcut_text(short).frame_when_inactive(false).min_size(egui::vec2(190.0, 0.0)))
    };
    let main = egui::Area::new(Id::unique("teka-text-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_min_width(200.0);
                ui.spacing_mut().button_padding = egui::vec2(8.0, 3.0);
                let mut hov_other = false;
                let mut row = |ui: &mut egui::Ui, label: &str, short: &str, on: bool, ev: Vec<Event>| {
                    let r = item(ui, label, short, on);
                    hov_other |= r.hovered();
                    if r.clicked() {
                        events = ev;
                        close = true;
                    }
                };
                row(ui, t("Скасувати дію"), "Ctrl+Z", true, vec![key(Key::Z, true)]);
                ui.separator();
                row(ui, t("Вирізати"), "Ctrl+X", has_sel, vec![Event::Cut]);
                // without a selection “Copy” takes the whole text of the field
                row(ui, t("Копіювати"), "Ctrl+C", true, if has_sel { vec![Event::Copy] } else { vec![key(Key::A, true), Event::Copy] });
                let clip = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).filter(|s| !s.is_empty());
                let can_paste = clip.is_some();
                row(ui, t("Вставити"), "Ctrl+V", can_paste, clip.map(|c| vec![Event::Paste(c)]).unwrap_or_default());
                row(ui, t("Видалити"), "Del", has_sel, vec![key(Key::Delete, false)]);
                ui.separator();
                row(ui, t("Виділити все"), "Ctrl+A", true, vec![key(Key::A, true)]);
                ui.separator();
                let r = ui.add(egui::Button::new(t("Регістр")).shortcut_text("▸").frame_when_inactive(false).selected(sub_open).min_size(egui::vec2(190.0, 0.0)));
                if r.hovered() || r.clicked() {
                    sub_open = true;
                } else if hov_other {
                    sub_open = false;
                }
                sub_anchor = Some(r.rect);
            });
        })
        .response;

    let mut sub_rect = None;
    if sub_open {
        if let Some(a) = sub_anchor {
            let r = egui::Area::new(Id::unique("teka-text-menu-case"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(main.rect.right() - 2.0, a.top() - 4.0))
                .constrain(true)
                .show(ctx, |ui| {
                    egui::Frame::menu(ui.style()).show(ui, |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(8.0, 3.0);
                        for (label, how) in [
                            (k!("ВСІ ВЕЛИКІ"), Case::Upper),
                            (k!("усі малі"), Case::Lower),
                            (k!("Перше слово з великої"), Case::FirstWord),
                            (k!("Кожне Слово З Великої"), Case::AllWords),
                            (k!("Розширення великими"), Case::ExtUpper),
                            (k!("розширення малими"), Case::ExtLower),
                        ] {
                            if item(ui, label.t(), "", true).clicked() {
                                case = Some(how);
                                close = true;
                            }
                        }
                    });
                })
                .response;
            sub_rect = Some(r.rect);
        }
    }

    // a click outside the menu — close it (without an action)
    let (clicked, at) = ctx.input(|i| (i.pointer.any_click(), i.pointer.interact_pos()));
    if clicked && !sec {
        if let Some(p) = at {
            if !main.rect.contains(p) && !sub_rect.is_some_and(|r| r.contains(p)) {
                close = true;
            }
        }
    }

    if let Some(how) = case {
        // the case: the whole text if nothing is selected (and always for the extension)
        let whole = !has_sel || matches!(how, Case::ExtUpper | Case::ExtLower);
        let start = if whole { 0 } else { sel.map(|(a, _)| a).unwrap_or(0) };
        if whole {
            events.push(key(Key::A, true));
        }
        events.push(Event::Cut);
        ST.with(|s| s.borrow_mut().case = Some((id, how, start)));
    }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.pending.extend(events);
        s.open = if close { None } else { Some((id, pos, sub_open)) };
    });
    if close {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases() {
        assert_eq!(change_case("фото з моря.JPG", Case::Upper), "ФОТО З МОРЯ.JPG");
        assert_eq!(change_case("Фото З Моря", Case::Lower), "фото з моря");
        assert_eq!(change_case("фОТО з моря", Case::FirstWord), "Фото з моря");
        assert_eq!(change_case("фото з_моря-2024 it's", Case::AllWords), "Фото З_Моря-2024 It's");
        assert_eq!(change_case("звіт.final.pdf", Case::ExtUpper), "звіт.final.PDF");
        assert_eq!(change_case("ЗВІТ.PDF", Case::ExtLower), "ЗВІТ.pdf");
        assert_eq!(change_case(".gitignore", Case::ExtUpper), ".gitignore");
        assert_eq!(change_case("без розширення", Case::ExtLower), "без розширення");
    }
}
