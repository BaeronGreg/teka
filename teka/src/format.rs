//! Folder format: sorting, columns, grouping, view mode. It can be remembered for a folder, for a folder with its
//! subfolders, or made the default.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::SortKey;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum GroupKey {
    #[default]
    None,
    Kind,
    Type,
    Modified,
    Size,
    Letter,
    Label,
    /// By the value of any column.
    Col(SortKey),
}

impl GroupKey {
    pub fn title(self) -> String {
        match self {
            GroupKey::Col(k) => k.title().to_string(),
            g => GroupKey::ALL.iter().find(|x| x.0 == g).map_or(String::new(), |x| x.1.t().to_string()),
        }
    }
    pub const ORDERS: [crate::i18n::TextKey; 3] = [k!("За зростанням"), k!("За спаданням"), k!("За кількістю елементів")];
    pub const ALL: [(GroupKey, crate::i18n::TextKey); 7] = [
        (GroupKey::None, k!("Без групування")),
        (GroupKey::Kind, k!("Теки / файли")),
        (GroupKey::Type, k!("Тип")),
        (GroupKey::Modified, k!("Дата зміни")),
        (GroupKey::Size, k!("Розмір")),
        (GroupKey::Letter, k!("Перша літера")),
        (GroupKey::Label, k!("Мітка")),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ViewMode {
    #[default]
    Details,
    Thumbs,
    /// Compact list: a small icon and the name, in several columns.
    List,
    /// Tiles: icon and name, type, size.
    Tiles,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderFormat {
    pub sort: SortKey,
    pub asc: bool,
    /// Visible columns in display order (Name is always the first).
    pub cols: Vec<SortKey>,
    pub group: GroupKey,
    pub view: ViewMode,
    /// Thumbnail size in points.
    pub thumb: f32,
    /// The “Thumbnail” column in the “Details” mode.
    pub thumb_col: bool,
    /// Column widths changed by the user (the rest are the default `SortKey::width`).
    pub widths: Vec<(SortKey, f32)>,
    /// Order of the groups: 0 — ascending, 1 — descending, 2 — by the number of items.
    pub group_order: u8,
    /// Scale of the text and rows in “Details” (Ctrl+wheel), 1 — normal.
    pub row_scale: f32,
    /// Large (32 px) icons in “Details”.
    pub big_icons: bool,
}

/// The columns of search results and collections.
pub const SEARCH_COLS: [SortKey; 5] = [SortKey::Name, SortKey::Location, SortKey::Size, SortKey::Type, SortKey::Modified];

impl Default for FolderFormat {
    fn default() -> Self {
        FolderFormat {
            sort: SortKey::Name,
            asc: true,
            cols: vec![SortKey::Name, SortKey::Size, SortKey::Type, SortKey::Modified],
            group: GroupKey::None,
            view: ViewMode::Details,
            thumb: 128.0,
            thumb_col: false,
            widths: Vec::new(),
            group_order: 0,
            row_scale: 1.0,
            big_icons: false,
        }
    }
}

impl FolderFormat {
    /// The format for ordinary folders: without the columns of the Recycle Bin and of the search results. A tab took them along into
    /// folders when something was changed there, by a click on a title even (until 0.60); this also heals what was saved then.
    pub fn plain(mut self) -> Self {
        let own = |k: &SortKey| matches!(k, SortKey::DeletedFrom | SortKey::Deleted);
        let bin = self.cols.iter().any(own);
        if bin || self.cols == SEARCH_COLS {
            self.cols = FolderFormat::default().cols;
        }
        if own(&self.sort) || self.sort == SortKey::Location && !self.cols.contains(&SortKey::Location) {
            (self.sort, self.asc) = (SortKey::Name, true);
        }
        if matches!(&self.group, GroupKey::Col(k) if own(k) || *k == SortKey::Location && !self.cols.contains(k)) {
            self.group = GroupKey::None;
        }
        self
    }

    pub fn toggle_col(&mut self, k: SortKey) {
        if k == SortKey::Name {
            return;
        }
        if let Some(i) = self.cols.iter().position(|c| *c == k) {
            self.cols.remove(i);
        } else {
            // a new column goes to the end
            self.cols.push(k);
        }
    }

    /// The default format of “This PC”: drive columns.
    pub fn drives() -> FolderFormat {
        FolderFormat {
            cols: vec![SortKey::Name, SortKey::Size, SortKey::Type, SortKey::DriveFree, SortKey::DriveUsed, SortKey::FileSys],
            ..FolderFormat::default()
        }
    }

    /// Width of a column (changed by the user or the default). Move the column `k` before / after `to` (“Name” stays
    /// the first).
    pub fn move_col(&mut self, k: SortKey, to: SortKey, after: bool) {
        if k == SortKey::Name || k == to {
            return;
        }
        let Some(from) = self.cols.iter().position(|c| *c == k) else { return };
        self.cols.remove(from);
        let Some(t) = self.cols.iter().position(|c| *c == to) else {
            self.cols.insert(from, k);
            return;
        };
        let at = if after { t + 1 } else { t };
        self.cols.insert(at.max(1).min(self.cols.len()), k);
    }

    pub fn width_of(&self, k: SortKey) -> f32 {
        self.widths.iter().find(|(x, _)| *x == k).map_or(k.width(), |w| w.1)
    }

    /// Width of “Name”: the saved one, and until it is changed — all the room left by the other columns.
    pub fn name_width(&self, avail: f32, cols: &[SortKey], extra: f32) -> f32 {
        if let Some(w) = self.widths.iter().find(|(x, _)| *x == SortKey::Name) {
            return w.1;
        }
        let others: f32 = cols.iter().filter(|k| **k != SortKey::Name).map(|k| self.width_of(*k)).sum();
        // TableBuilder adds a gap between columns (≈ 8 px)
        let room = avail - others - extra - 8.0 * cols.len() as f32;
        // a little narrower than usual rather than a scroll bar for the sake of a few pixels (0.51.1)
        if room < 160.0 { 200.0 } else { room }
    }

    pub fn set_width(&mut self, k: SortKey, w: f32) {
        let w = w.clamp(36.0, 1200.0);
        match self.widths.iter_mut().find(|(x, _)| *x == k) {
            Some(x) => x.1 = w,
            None => self.widths.push((k, w)),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedFormat {
    /// The path in lowercase without a trailing “\”.
    pub path: String,
    /// Applies to subfolders too.
    pub sub: bool,
    pub fmt: FolderFormat,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Formats {
    pub default: FolderFormat,
    pub saved: Vec<SavedFormat>,
}

impl Formats {
    /// See `FolderFormat::plain`.
    pub fn healed(mut self) -> Self {
        self.default = self.default.plain();
        self.saved.iter_mut().for_each(|s| s.fmt = std::mem::take(&mut s.fmt).plain());
        self
    }
}

/// Where a tab took its current format from.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum FmtSource {
    /// The tab's own format (changes are saved only in it).
    #[default]
    Tab,
    /// Saved for this very folder (the key).
    Folder(String),
    /// Inherited from a parent folder “with subfolders” (the key).
    Inherited(String),
}

impl FmtSource {
    pub fn describe(&self) -> String {
        match self {
            FmtSource::Tab => crate::i18n::t("Формат вкладки (не збережений)").into(),
            FmtSource::Folder(_) => crate::i18n::t("Збережений для цієї теки").into(),
            FmtSource::Inherited(k) => crate::tr!("Успадкований від {k}", k),
        }
    }
    pub fn key(&self) -> Option<&str> {
        match self {
            FmtSource::Tab => None,
            FmtSource::Folder(k) | FmtSource::Inherited(k) => Some(k),
        }
    }
}

pub fn key_of(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

impl Formats {
    pub fn lookup(&self, dir: &Path) -> Option<(FolderFormat, FmtSource)> {
        let k = key_of(dir);
        if let Some(s) = self.saved.iter().find(|s| s.path == k) {
            return Some((s.fmt.clone(), FmtSource::Folder(k)));
        }
        for a in dir.ancestors().skip(1) {
            let ak = key_of(a);
            if let Some(s) = self.saved.iter().find(|s| s.sub && s.path == ak) {
                return Some((s.fmt.clone(), FmtSource::Inherited(ak)));
            }
        }
        None
    }

    pub fn save(&mut self, dir: &Path, sub: bool, fmt: FolderFormat) -> String {
        let k = key_of(dir);
        self.saved.retain(|s| s.path != k);
        self.saved.push(SavedFormat { path: k.clone(), sub, fmt });
        k
    }

    pub fn update(&mut self, key: &str, fmt: &FolderFormat) {
        if let Some(s) = self.saved.iter_mut().find(|s| s.path == key) {
            s.fmt = fmt.clone();
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.saved.retain(|s| s.path != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_of_the_bin_stay_there() {
        let d = FolderFormat::default;
        let bin = FolderFormat { row_scale: 1.5, ..crate::pane::recycle_format(d()) };
        let by = |sort, asc| FolderFormat { sort, asc, ..bin.clone() };
        for f in [bin.clone(), by(SortKey::DeletedFrom, true)] {
            assert_eq!(f.plain(), FolderFormat { row_scale: 1.5, ..d() });
        }
        assert_eq!(by(SortKey::Size, false).plain(), FolderFormat { sort: SortKey::Size, asc: false, row_scale: 1.5, ..d() });
        assert_eq!(FolderFormat { sort: SortKey::Location, ..crate::pane::search_format(d()) }.plain(), d());
        // what the user has chosen for folders stays
        let own = FolderFormat { cols: vec![SortKey::Name, SortKey::Location, SortKey::Ext], sort: SortKey::Location, ..d() };
        assert_eq!(own.clone().plain(), own);
    }

    #[test]
    fn drives_format() {
        // “This PC”: drive columns are moved and turned off just as in folders
        let mut f = FolderFormat::drives();
        assert_eq!(f.cols[0], SortKey::Name);
        assert!(f.cols.contains(&SortKey::DriveUsed));
        f.move_col(SortKey::FileSys, SortKey::Size, false);
        assert_eq!(f.cols[1], SortKey::FileSys);
        f.toggle_col(SortKey::DriveFree);
        assert!(!f.cols.contains(&SortKey::DriveFree));
        // an old teka.json without the field — the default drive format
        let c: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.drives_fmt.cols, FolderFormat::drives().cols);
    }

    #[test]
    fn move_columns() {
        let mut f = FolderFormat::default(); // Name, Size, Type, Modified
        f.move_col(SortKey::Modified, SortKey::Size, false);
        assert_eq!(f.cols, vec![SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type]);
        f.move_col(SortKey::Modified, SortKey::Type, true);
        assert_eq!(f.cols, vec![SortKey::Name, SortKey::Size, SortKey::Type, SortKey::Modified]);
        // not before “Name”, and “Name” itself is not moved
        f.move_col(SortKey::Type, SortKey::Name, false);
        assert_eq!(f.cols[0], SortKey::Name);
        assert_eq!(f.cols[1], SortKey::Type);
        f.move_col(SortKey::Name, SortKey::Modified, true);
        assert_eq!(f.cols[0], SortKey::Name);
    }
}
