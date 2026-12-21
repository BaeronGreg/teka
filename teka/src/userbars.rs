//! Custom toolbars and menus (0.29): buttons from Teka commands (`keys::COMMANDS`) and custom buttons; the place is
//! at the top, bottom, left, floating or a separate menu in the menu bar. Stored in `NavPrefs::user_bars`, edited in
//! “Settings → Toolbars → Custom toolbars and menus”; shown through “Panes ▾ → Custom toolbars”.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct UserBar {
    pub name: String,
    /// Number in `PLACES`.
    pub place: u8,
    pub visible: bool,
    /// “cmd:id” — a command from `keys::COMMANDS`, “c:label” — a custom button, “m:label” — an item of a built-in
    /// menu (0.42, `menubar::request_item`), “sep” — a separator.
    pub items: Vec<String>,
}

impl Default for UserBar {
    fn default() -> Self {
        UserBar { name: crate::i18n::t("Моя панель").into(), place: 0, visible: true, items: Vec::new() }
    }
}

pub const TOP: u8 = 0;
pub const BOTTOM: u8 = 1;
pub const LEFT: u8 = 2;
pub const FLOAT: u8 = 3;
pub const MENU: u8 = 4;
pub const PLACES: [&str; 5] = ["Зверху", "Знизу", "Ліворуч", "Плаваюча", "Меню в рядку меню"];

/// Label of an item for the button and the editor.
pub fn label(id: &str) -> String {
    if id == "sep" {
        return "│".into();
    }
    if let Some(c) = id.strip_prefix("cmd:") {
        return crate::keys::COMMANDS.iter().find(|x| x.0 == c).map_or_else(|| format!("? {c}"), |x| crate::i18n::t(x.1).to_string());
    }
    // an item of a built-in menu (0.42): the key is the Ukrainian label of the item
    if let Some(k) = id.strip_prefix("m:") {
        return crate::i18n::t(k).to_string();
    }
    if let Some(c) = id.strip_prefix("c:") {
        return format!("▶ {c}");
    }
    id.to_string()
}

/// Tooltip: the key combination of the command (if there is one).
pub fn tip(id: &str, keymap: &std::collections::BTreeMap<String, String>) -> String {
    match id.strip_prefix("cmd:") {
        Some(c) => {
            let b = crate::keys::binding(keymap, c);
            if b.is_empty() {
                label(id)
            } else {
                format!("{} ({})", label(id), crate::keys::display(b))
            }
        }
        None if id.starts_with("c:") => crate::i18n::t("Власна кнопка").into(),
        None if id.starts_with("m:") => crate::i18n::t("Пункт меню").into(),
        None => String::new(),
    }
}

/// Ready sets for “+ New toolbar ▾”.
pub fn presets() -> Vec<UserBar> {
    let mk = |name: &str, place: u8, ids: &[&str]| UserBar { name: name.into(), place, visible: true, items: ids.iter().map(|s| s.to_string()).collect() };
    vec![
        mk(crate::i18n::t("Навігація"), LEFT, &["cmd:back", "cmd:forward", "cmd:up", "sep", "cmd:new_tab", "cmd:close_tab", "cmd:new_window"]),
        mk(crate::i18n::t("Виділення"), BOTTOM, &["cmd:select_all", "cmd:select_pattern", "cmd:deselect_pattern", "sep", "cmd:filter", "cmd:hidden"]),
        mk(crate::i18n::t("Швидкі дії"), FLOAT, &["cmd:new_folder", "cmd:rename", "cmd:batch_rename", "sep", "cmd:refresh", "cmd:print"]),
        mk(crate::i18n::t("Мої команди"), MENU, &["cmd:new_window", "cmd:print", "cmd:batch_rename", "cmd:tree_collapse"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_presets() {
        assert_eq!(label("cmd:new_window"), "Нове вікно");
        assert_eq!(label("c:Архів"), "▶ Архів");
        assert_eq!(label("sep"), "│");
        // the ready sets contain only real commands
        for b in presets() {
            for id in &b.items {
                assert!(!label(id).starts_with('?'), "{id}");
            }
        }
        let km = Default::default();
        assert_eq!(tip("cmd:new_window", &km), "Нове вікно (Ctrl+N)");
    }
}
