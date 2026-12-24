//! Shortcuts that can be reassigned (“Settings → Keys”). Combinations are written as “Ctrl+Shift+F”; several
//! combinations — separated by “, ”. Empty — turned off. The same command ids are used in the scripts of custom
//! buttons (`script.rs`).

use std::collections::BTreeMap;

use eframe::egui::{Key, Modifiers};

/// (id, label, default combinations)
pub const COMMANDS: &[(&str, crate::i18n::TextKey, &str)] = &[
    ("rename", k!("Перейменувати"), "F2"),
    ("batch_rename", k!("Пакетне перейменування"), "Shift+F2"),
    ("viewer", k!("Панель перегляду"), "F3"),
    ("refresh", k!("Оновити"), "F5"),
    ("new_folder", k!("Нова тека"), "F7, Ctrl+Shift+N"),
    ("properties", k!("Властивості"), "Alt+Enter"),
    ("up", k!("Тека вище"), "Backspace, Alt+Up"),
    ("back", k!("Назад"), "Alt+Left"),
    ("forward", k!("Вперед"), "Alt+Right"),
    ("new_tab", k!("Нова вкладка"), "Ctrl+T"),
    ("close_tab", k!("Закрити вкладку"), "Ctrl+W"),
    ("prev_tab", k!("Попередня вкладка"), "Ctrl+Left"),
    ("next_tab", k!("Наступна вкладка"), "Ctrl+Right"),
    ("tree_collapse", k!("Дерево: згорнути все, крім шляху"), "Ctrl+Shift+Minus"),
    ("edit_path", k!("Редагувати шлях"), "Ctrl+L"),
    ("filter", k!("Фільтр і пошук у теці"), "Ctrl+Shift+L"),
    ("hidden", k!("Приховані файли"), "Ctrl+H"),
    ("select_all", k!("Виділити все"), "Ctrl+A"),
    ("select_pattern", k!("Виділити за шаблоном"), "Plus, Equals"),
    ("deselect_pattern", k!("Зняти виділення за шаблоном"), "Minus"),
    ("undo", k!("Відмінити"), "Ctrl+Z"),
    ("view_details", k!("Вигляд: таблиця"), "Ctrl+1"),
    ("view_thumbs", k!("Вигляд: мініатюри"), "Ctrl+2"),
    ("view_list", k!("Вигляд: список"), "Ctrl+3"),
    ("view_tiles", k!("Вигляд: плитки"), "Ctrl+4"),
    ("flat", k!("Плоский вигляд"), "Ctrl+Shift+E"),
    ("search", k!("Панель пошуку"), "Ctrl+F"),
    ("sync", k!("Синхронізація тек"), "Ctrl+Shift+S"),
    ("dupes", k!("Пошук дублікатів"), "Ctrl+Shift+D"),
    ("erase", k!("Стерти без відновлення"), ""),
    ("jobs", k!("Журнал операцій (нижня панель)"), "Ctrl+Shift+J"),
    ("settings", k!("Налаштування"), "Ctrl+Comma"),
    ("terminal", k!("Термінал тут"), ""),
    ("dual", k!("Дві панелі / одна"), "F6"),
    ("vertical", k!("Панелі одна над одною / поруч"), "Ctrl+F6"),
    ("tree", k!("Дерево тек"), ""),
    ("swap", k!("Поміняти панелі місцями"), ""),
    ("copy_other", k!("Копіювати в іншу панель"), ""),
    ("move_other", k!("Перемістити в іншу панель"), ""),
    ("copy_path", k!("Копіювати шлях"), "Ctrl+Shift+C"),
    ("restore_tab", k!("Відновити закриту вкладку"), "Ctrl+Shift+T"),
    ("ftp_connect", k!("FTP: підключитися"), "Ctrl+Q"),
    ("address_book", k!("FTP: адресна книга"), "Ctrl+Shift+Q"),
    ("net_map", k!("Підключити мережевий диск"), ""),
    ("net_unmap", k!("Відключити мережевий диск"), ""),
    ("slideshow", k!("Слайд-шоу (переглядач фото)"), ""),
    ("home", k!("Домашня тека"), "Alt+Home"),
    ("invert_selection", k!("Інвертувати виділення"), "Ctrl+I"),
    ("select_advanced", k!("Виділити за умовами"), "Ctrl+Shift+A"),
    ("view_file", k!("Переглянути у вбудованому переглядачі"), "Shift+Enter"),
    ("explorer", k!("Відкрити в Провіднику"), ""),
    ("link_panes", k!("Пов'язати панелі (гортати разом)"), "Ctrl+Alt+L"),
    ("power_select", k!("Режим Power (виділення не скидається)"), ""),
    ("compare_select", k!("Виділити відмінності між панелями"), "Ctrl+Alt+D"),
    ("select_empty", k!("Виділити порожні теки"), ""),
    ("drive_buttons", k!("Кнопки дисків"), ""),
    ("print", k!("Друк списку файлів"), "Ctrl+P"),
    ("new_window", k!("Нове вікно"), "Ctrl+N"),
    ("close_window", k!("Закрити вікно"), ""),
];

/// The combination for a pressed key: “Ctrl+Alt+Shift+Key”.
pub fn combo(key: Key, m: Modifiers) -> String {
    let mut s = String::new();
    if m.ctrl || m.command {
        s.push_str("Ctrl+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    // for “+”, “=”, “-” Shift depends on the layout — ignore it
    if m.shift && !matches!(key, Key::Plus | Key::Equals | Key::Minus) {
        s.push_str("Shift+");
    }
    s.push_str(key.name());
    s
}

/// Whether this key can be assigned (modifiers alone and service keys — no).
pub fn assignable(key: Key, m: Modifiers) -> bool {
    // Shift+Enter is a separate command (view), plain Enter — open
    let plain = !(m.ctrl || m.alt || m.command || (m.shift && key == Key::Enter));
    let nav = matches!(
        key,
        Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::Enter | Key::Tab | Key::Escape | Key::Delete
    );
    !(plain && nav)
}

/// Bring a notation (“ctrl + shift + f”) to the canonical form. None — not understood.
pub fn normalize(s: &str) -> Option<String> {
    if s.trim().is_empty() {
        return None;
    }
    let mut m = Modifiers::NONE;
    let mut key = None;
    for part in s.split('+').map(str::trim) {
        match part.to_lowercase().as_str() {
            "" => key = key.or(Key::from_name("Plus")),
            "ctrl" | "control" => m.ctrl = true,
            "alt" => m.alt = true,
            "shift" => m.shift = true,
            _ => key = Some(Key::from_name(part).or_else(|| Key::from_name(&part.to_uppercase()))?),
        }
    }
    Some(combo(key?, m))
}

/// Combination of a command: the own one (from the settings) or the default.
pub fn binding<'a>(map: &'a BTreeMap<String, String>, id: &str) -> &'a str {
    match map.get(id) {
        Some(s) => s.as_str(),
        None => COMMANDS.iter().find(|c| c.0 == id).map(|c| c.2).unwrap_or(""),
    }
}

pub fn split(b: &str) -> impl Iterator<Item = String> + '_ {
    b.split(',').filter_map(|x| normalize(x.trim())).filter(|x| !x.is_empty())
}

/// The table “combination → command id” with regard to reassignments.
pub fn table(map: &BTreeMap<String, String>) -> BTreeMap<String, &'static str> {
    let mut t = BTreeMap::new();
    for (id, _, _) in COMMANDS {
        for c in split(binding(map, id)) {
            t.entry(c).or_insert(*id);
        }
    }
    t
}

/// A nice notation for showing: “Ctrl+Shift+F”, arrows as symbols.
pub fn display(b: &str) -> String {
    b.replace("Left", "←").replace("Right", "→").replace("Up", "↑").replace("Down", "↓").replace("Comma", ",").replace("Plus", "+").replace("Equals", "=").replace("Minus", "−")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos() {
        let m = Modifiers { ctrl: true, shift: true, ..Default::default() };
        assert_eq!(combo(Key::F, m), "Ctrl+Shift+F");
        assert_eq!(normalize("ctrl + shift + f").as_deref(), Some("Ctrl+Shift+F"));
        assert_eq!(normalize("Alt+Left").as_deref(), Some("Alt+Left"));
        assert_eq!(normalize("Shift+Plus").as_deref(), Some("Plus"));
        let mut map = BTreeMap::new();
        let t = table(&map);
        assert_eq!(t.get("F7"), Some(&"new_folder"));
        assert_eq!(t.get("Ctrl+Shift+N"), Some(&"new_folder"));
        map.insert("new_folder".into(), "Ctrl+Alt+N".into());
        map.insert("refresh".into(), String::new());
        let t = table(&map);
        assert_eq!(t.get("Ctrl+Alt+N"), Some(&"new_folder"));
        assert_eq!(t.get("Ctrl+N"), Some(&"new_window"));
        assert!(t.get("F7").is_none() && t.get("F5").is_none());
        // all default combinations are understood
        for (id, _, d) in COMMANDS {
            assert_eq!(split(d).count(), d.split(',').filter(|x| !x.trim().is_empty()).count(), "{id}");
        }
    }
}
