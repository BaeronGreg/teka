//! Формат теки: сортування, стовпці, групування, режим вигляду.
//! Можна запам'ятати для теки, для теки з підтеками, або зробити типовим.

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
    /// За значенням будь-якого стовпця.
    Col(SortKey),
}

impl GroupKey {
    pub fn title(self) -> String {
        match self {
            GroupKey::Col(k) => k.title().to_string(),
            g => GroupKey::ALL.iter().find(|x| x.0 == g).map_or(String::new(), |x| crate::i18n::t(x.1).to_string()),
        }
    }
    pub const ORDERS: [&'static str; 3] = ["За зростанням", "За спаданням", "За кількістю елементів"];
    pub const ALL: [(GroupKey, &'static str); 7] = [
        (GroupKey::None, "Без групування"),
        (GroupKey::Kind, "Теки / файли"),
        (GroupKey::Type, "Тип"),
        (GroupKey::Modified, "Дата зміни"),
        (GroupKey::Size, "Розмір"),
        (GroupKey::Letter, "Перша літера"),
        (GroupKey::Label, "Мітка"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ViewMode {
    #[default]
    Details,
    Thumbs,
    /// Компактний список: маленький значок і назва, у кілька стовпців.
    List,
    /// Плитки: значок і назва, тип, розмір.
    Tiles,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderFormat {
    pub sort: SortKey,
    pub asc: bool,
    /// Видимі стовпці в порядку показу (Назва — завжди перша).
    pub cols: Vec<SortKey>,
    pub group: GroupKey,
    pub view: ViewMode,
    /// Розмір мініатюр у точках.
    pub thumb: f32,
    /// Стовпець «Мініатюра» в режимі «Деталі».
    pub thumb_col: bool,
    /// Ширини стовпців, змінені користувачем (решта — типові `SortKey::width`).
    pub widths: Vec<(SortKey, f32)>,
    /// Порядок груп: 0 — за зростанням, 1 — за спаданням, 2 — за кількістю елементів.
    pub group_order: u8,
    /// Масштаб тексту й рядків у «Деталях» (Ctrl+коліщатко), 1 — звичайний.
    pub row_scale: f32,
    /// Великі (32 px) значки в «Деталях».
    pub big_icons: bool,
}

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
    pub fn toggle_col(&mut self, k: SortKey) {
        if k == SortKey::Name {
            return;
        }
        if let Some(i) = self.cols.iter().position(|c| *c == k) {
            self.cols.remove(i);
        } else {
            // новий стовпець — у кінець
            self.cols.push(k);
        }
    }

    /// Типовий формат «Цей ПК»: стовпці дисків.
    pub fn drives() -> FolderFormat {
        FolderFormat {
            cols: vec![SortKey::Name, SortKey::Size, SortKey::Type, SortKey::DriveFree, SortKey::DriveUsed, SortKey::FileSys],
            ..FolderFormat::default()
        }
    }

    /// Ширина стовпця (змінена користувачем або типова).
    /// Перемістити стовпець `k` перед / після `to` («Назва» лишається першою).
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

    /// Ширина «Назви»: збережена, а поки її не змінювали — усе місце, що лишилося від інших стовпців.
    pub fn name_width(&self, avail: f32, cols: &[SortKey], extra: f32) -> f32 {
        if let Some(w) = self.widths.iter().find(|(x, _)| *x == SortKey::Name) {
            return w.1;
        }
        let others: f32 = cols.iter().filter(|k| **k != SortKey::Name).map(|k| self.width_of(*k)).sum();
        // між стовпцями TableBuilder додає проміжок (≈ 8 px)
        (avail - others - extra - 8.0 * cols.len() as f32).max(200.0)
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
    /// Шлях у нижньому регістрі без кінцевого «\».
    pub path: String,
    /// Діє й на підтеки.
    pub sub: bool,
    pub fmt: FolderFormat,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Formats {
    pub default: FolderFormat,
    pub saved: Vec<SavedFormat>,
}

/// Звідки вкладка взяла поточний формат.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum FmtSource {
    /// Власний формат вкладки (зміни зберігаються лише в ній).
    #[default]
    Tab,
    /// Збережений саме для цієї теки (ключ).
    Folder(String),
    /// Успадкований від батьківської теки «з підтеками» (ключ).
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
    fn drives_format() {
        // «Цей ПК»: стовпці дисків переставляються й вимикаються так само, як у теках
        let mut f = FolderFormat::drives();
        assert_eq!(f.cols[0], SortKey::Name);
        assert!(f.cols.contains(&SortKey::DriveUsed));
        f.move_col(SortKey::FileSys, SortKey::Size, false);
        assert_eq!(f.cols[1], SortKey::FileSys);
        f.toggle_col(SortKey::DriveFree);
        assert!(!f.cols.contains(&SortKey::DriveFree));
        // старий teka.json без поля — типовий формат дисків
        let c: crate::config::Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.drives_fmt.cols, FolderFormat::drives().cols);
    }

    #[test]
    fn move_columns() {
        let mut f = FolderFormat::default(); // Назва, Розмір, Тип, Змінено
        f.move_col(SortKey::Modified, SortKey::Size, false);
        assert_eq!(f.cols, vec![SortKey::Name, SortKey::Modified, SortKey::Size, SortKey::Type]);
        f.move_col(SortKey::Modified, SortKey::Type, true);
        assert_eq!(f.cols, vec![SortKey::Name, SortKey::Size, SortKey::Type, SortKey::Modified]);
        // перед «Назвою» не можна, саму «Назву» не рухаємо
        f.move_col(SortKey::Type, SortKey::Name, false);
        assert_eq!(f.cols[0], SortKey::Name);
        assert_eq!(f.cols[1], SortKey::Type);
        f.move_col(SortKey::Name, SortKey::Modified, true);
        assert_eq!(f.cols[0], SortKey::Name);
    }
}
