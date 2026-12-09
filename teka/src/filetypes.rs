//! Типи файлів (0.27): своя програма на подвійний клік і свої рядки підказки
//! для розширень. Зберігаються в `NavPrefs::file_types`, редагуються в «Налаштування → Список файлів → Типи файлів».

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Entry;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct FileType {
    /// Назва для себе («Фото RAW»).
    pub name: String,
    /// Розширення через «;» або пробіл: «jpg; png», «*.psd», «.txt».
    pub exts: String,
    /// Програма для подвійного кліку (порожньо — як звичайно).
    pub program: String,
    /// Аргументи з {path} {name} {dir} (порожньо — «{path}»).
    pub args: String,
    /// Додаткові рядки підказки з {name} {ext} {size} {modified} {created} {type} {dir} {path}.
    pub tip: String,
}

impl FileType {
    /// Розширення малими, без «*.» і «.».
    pub fn ext_list(&self) -> Vec<String> {
        self.exts
            .split([';', ',', ' '])
            .map(|x| x.trim().trim_start_matches('*').trim_start_matches('.').to_lowercase())
            .filter(|x| !x.is_empty())
            .collect()
    }

    pub fn matches(&self, path: &Path) -> bool {
        let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_lowercase()) else { return false };
        self.ext_list().iter().any(|x| *x == ext)
    }
}

/// Тип із власною програмою для цього файлу (перший у списку).
pub fn for_open<'a>(types: &'a [FileType], path: &Path) -> Option<&'a FileType> {
    types.iter().find(|t| !t.program.trim().is_empty() && t.matches(path))
}

/// Власні рядки підказки для файлу (з усіх типів, що підходять).
pub fn tip_for(types: &[FileType], e: &Entry) -> Option<String> {
    if e.is_dir {
        return None;
    }
    let v: Vec<String> = types.iter().filter(|t| !t.tip.trim().is_empty() && t.matches(&e.path)).map(|t| expand_tip(&t.tip, e)).collect();
    (!v.is_empty()).then(|| v.join("\n"))
}

/// Підставити значення файлу в шаблон підказки.
pub fn expand_tip(tip: &str, e: &Entry) -> String {
    let ext = e.path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = e.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let size = e.size_val().map(crate::model::fmt_size).unwrap_or_default();
    tip.replace("{name}", &e.name)
        .replace("{ext}", &ext)
        .replace("{size}", &size)
        .replace("{modified}", &crate::model::fmt_time(e.modified))
        .replace("{created}", &crate::model::fmt_time(e.created))
        .replace("{type}", &e.type_name)
        .replace("{dir}", &dir)
        .replace("{path}", &e.path.display().to_string())
}

/// Відкрити файл програмою типу.
pub fn open_with(t: &FileType, path: &Path) -> Result<(), String> {
    let args = if t.args.trim().is_empty() { "{path}".to_string() } else { t.args.clone() };
    let c = crate::system::CustomCmd { label: t.name.clone(), program: t.program.trim().to_string(), args, ..Default::default() };
    crate::system::run_custom(&c, &[path.to_path_buf()], path.parent())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn matching_and_tips() {
        let t = FileType { name: "Фото".into(), exts: "*.JPG; .png,psd".into(), program: "x.exe".into(), tip: "Тека: {dir}\n{ext} — {size}".into(), ..Default::default() };
        assert_eq!(t.ext_list(), vec!["jpg", "png", "psd"]);
        assert!(t.matches(Path::new(r"C:\a\Фото.jpg")));
        assert!(t.matches(Path::new(r"C:\a\b.PSD")));
        assert!(!t.matches(Path::new(r"C:\a\b.txt")));
        assert!(!t.matches(Path::new(r"C:\a\jpg")));
        let none = FileType { exts: "jpg".into(), ..Default::default() };
        let types = vec![none.clone(), t.clone()];
        assert_eq!(for_open(&types, Path::new("x.jpg")).map(|x| x.name.as_str()), Some("Фото")); // без програми — пропускається
        assert!(for_open(&types, Path::new("x.txt")).is_none());
        let e = Entry {
            name: "Фото.jpg".into(),
            wname: Vec::new(),
            path: PathBuf::from(r"C:\a\Фото.jpg"),
            is_dir: false,
            size: 2048,
            modified: None,
            created: None,
            dir_size: None,
            depth: 0,
            label: 0,
            status: 0,
            attrs: 0,
            ext: "jpg".into(),
            type_name: String::new(),
            accessed: None,
            extra: Vec::new(),
        };
        assert_eq!(tip_for(&types, &e).unwrap(), "Тека: C:\\a\njpg — 2,00 КБ");
    }
}
