//! File types (0.27): an own program for the double click and own tooltip lines for extensions. Stored in
//! `NavPrefs::file_types`, edited in “Settings → File list → File types”.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Entry;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct FileType {
    /// A name for yourself (“RAW photos”).
    pub name: String,
    /// Extensions separated by “;” or a space: “jpg; png”, “*.psd”, “.txt”.
    pub exts: String,
    /// The program for the double click (empty — as usual).
    pub program: String,
    /// Arguments with {path} {name} {dir} (empty — “{path}”).
    pub args: String,
    /// Additional tooltip lines with {name} {ext} {size} {modified} {created} {type} {dir} {path}.
    pub tip: String,
}

impl FileType {
    /// Extensions in lowercase, without “*.” and “.”.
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

/// The type with an own program for this file (the first one in the list).
pub fn for_open<'a>(types: &'a [FileType], path: &Path) -> Option<&'a FileType> {
    types.iter().find(|t| !t.program.trim().is_empty() && t.matches(path))
}

/// Own tooltip lines for a file (from all matching types).
pub fn tip_for(types: &[FileType], e: &Entry) -> Option<String> {
    if e.is_dir {
        return None;
    }
    let v: Vec<String> = types.iter().filter(|t| !t.tip.trim().is_empty() && t.matches(&e.path)).map(|t| expand_tip(&t.tip, e)).collect();
    (!v.is_empty()).then(|| v.join("\n"))
}

/// Put the file's values into a tooltip template.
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

/// Open a file with the program of its type.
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
        assert_eq!(for_open(&types, Path::new("x.jpg")).map(|x| x.name.as_str()), Some("Фото")); // without a program — skipped
        assert!(for_open(&types, Path::new("x.txt")).is_none());
        let e = Entry {
            name: "Фото.jpg".into(),
            skey: Vec::new(),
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
