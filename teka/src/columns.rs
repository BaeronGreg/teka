//! Additional columns: Windows properties (photo dimensions, duration, artist, author, version…) and checksums. The
//! values are read in background threads, cached and written into `Entry::extra`, so it is possible to sort by them.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui;

use crate::model::{ColVal, SortKey};

/// Categories of the “Columns” submenu.
pub const CATS: [crate::i18n::TextKey; 12] = [
    k!("Назва й шлях"),
    k!("Дата й час"),
    k!("Розмір і кількість"),
    k!("Загальні"),
    k!("Контрольні суми"),
    k!("Документи"),
    k!("Відео"),
    k!("Музика"),
    k!("Розміри зображень"),
    k!("Метадані фото"),
    k!("Програми"),
    k!("Власні"),
];

/// Number of the “Custom” category (columns with expressions, `evalcol`).
pub const CAT_CUSTOM: usize = 11;

/// A Windows property: (canonical name, label, category, width, right-aligned?). Only append to the list: the number
/// is stored in `teka.json` (`SortKey::Prop`).
pub const PROPS: &[(&str, crate::i18n::TextKey, u8, f32, bool)] = &[
    ("System.Comment", k!("Опис"), 3, 180.0, false),
    ("System.FileOwner", k!("Власник"), 3, 140.0, false),
    ("System.Rating", k!("Оцінка"), 3, 80.0, false),
    ("System.Keywords", k!("Теги"), 3, 140.0, false),
    ("System.Title", k!("Заголовок"), 3, 160.0, false),
    ("System.Author", k!("Автори"), 5, 140.0, false),
    ("System.Subject", k!("Тема"), 5, 140.0, false),
    ("System.Company", k!("Компанія"), 5, 120.0, false),
    ("System.Document.PageCount", k!("Сторінок"), 5, 70.0, true),
    ("System.Document.WordCount", k!("Слів"), 5, 70.0, true),
    ("System.Document.LastAuthor", k!("Останній автор"), 5, 130.0, false),
    ("System.Media.Duration", k!("Тривалість"), 6, 80.0, true),
    ("System.Video.FrameWidth", k!("Ширина кадру"), 6, 90.0, true),
    ("System.Video.FrameHeight", k!("Висота кадру"), 6, 90.0, true),
    ("System.Video.FrameRate", k!("Частота кадрів"), 6, 100.0, true),
    ("System.Video.EncodingBitrate", k!("Бітрейт відео"), 6, 100.0, true),
    ("System.Music.Artist", k!("Виконавець"), 7, 150.0, false),
    ("System.Music.AlbumTitle", k!("Альбом"), 7, 150.0, false),
    ("System.Music.Genre", k!("Жанр"), 7, 100.0, false),
    ("System.Music.TrackNumber", k!("№ доріжки"), 7, 70.0, true),
    ("System.Media.Year", k!("Рік"), 7, 60.0, true),
    ("System.Audio.EncodingBitrate", k!("Бітрейт"), 7, 90.0, true),
    ("System.Audio.SampleRate", k!("Частота дискретизації"), 7, 120.0, true),
    ("System.Audio.ChannelCount", k!("Канали"), 7, 70.0, true),
    ("System.Image.Dimensions", k!("Розміри"), 8, 100.0, true),
    ("System.Image.HorizontalSize", k!("Ширина"), 8, 70.0, true),
    ("System.Image.VerticalSize", k!("Висота"), 8, 70.0, true),
    ("System.Image.BitDepth", k!("Глибина кольору"), 8, 100.0, true),
    ("System.Image.HorizontalResolution", k!("Роздільність"), 8, 90.0, true),
    ("System.Photo.DateTaken", k!("Дата зйомки"), 9, 120.0, false),
    ("System.Photo.CameraManufacturer", k!("Виробник камери"), 9, 120.0, false),
    ("System.Photo.CameraModel", k!("Модель камери"), 9, 130.0, false),
    ("System.Photo.FNumber", k!("Діафрагма"), 9, 80.0, true),
    ("System.Photo.ExposureTime", k!("Витримка"), 9, 80.0, true),
    ("System.Photo.ISOSpeed", k!("ISO"), 9, 60.0, true),
    ("System.Photo.FocalLength", k!("Фокусна відстань"), 9, 100.0, true),
    ("System.FileVersion", k!("Версія файлу"), 10, 110.0, false),
    ("System.Software.ProductVersion", k!("Версія продукту"), 10, 110.0, false),
    ("System.FileDescription", k!("Опис файлу"), 10, 180.0, false),
    ("System.Software.ProductName", k!("Продукт"), 10, 150.0, false),
    ("System.Copyright", k!("Авторські права"), 10, 160.0, false),
];

/// Label of a property column: when Teka's language is the same as that of Windows — the name from Windows itself
/// (as in Explorer), otherwise our own translation.
pub fn prop_title(i: usize) -> &'static str {
    static WIN: std::sync::OnceLock<Vec<Option<&'static str>>> = std::sync::OnceLock::new();
    let Some(p) = PROPS.get(i) else { return "?" };
    if crate::i18n::matches_windows() {
        let names = WIN.get_or_init(|| {
            // a separate thread with COM: leave the window thread alone
            std::thread::spawn(|| {
                crate::win::com_init();
                PROPS.iter().map(|p| crate::win::prop_display_name(p.0).map(|s| &*Box::leak(s.into_boxed_str()))).collect()
            })
            .join()
            .unwrap_or_default()
        });
        // Ukrainian Windows calls the title of a document as Teka calls the name of a file: two columns with one title
        if let Some(Some(n)) = names.get(i).filter(|n| **n != Some(crate::i18n::t("Назва"))) {
            return n;
        }
    }
    p.1.t()
}

pub const HASHES: [&str; 4] = ["CRC32", "MD5", "SHA-1", "SHA-256"];

/// Windows properties of a category (numbers in `PROPS`). The duration belongs to video and to music alike: people looked
/// for it among the music and did not find it (issue 18).
pub fn props_of(cat: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..PROPS.len()).filter(|&i| PROPS[i].2 as usize == cat).collect();
    if cat == 7 {
        let at = v.iter().position(|&i| PROPS[i].0 == "System.Audio.EncodingBitrate").unwrap_or(v.len());
        v.splice(at..at, PROPS.iter().position(|p| p.0 == "System.Media.Duration"));
    }
    v
}

/// Columns of a category in the order shown in the menu.
pub fn cat_keys(cat: usize) -> Vec<SortKey> {
    let mut v = match cat {
        0 => vec![SortKey::Name, SortKey::NameNoExt, SortKey::Ext, SortKey::FullPath, SortKey::Location],
        1 => vec![SortKey::Modified, SortKey::Created, SortKey::Accessed, SortKey::Age],
        2 => vec![SortKey::Size, SortKey::SizeOnDisk, SortKey::DirCount],
        3 => vec![SortKey::Type, SortKey::Attrs, SortKey::Label, SortKey::Status],
        4 => (0..HASHES.len() as u8).map(SortKey::Checksum).collect(),
        CAT_CUSTOM => crate::evalcol::ids().into_iter().map(SortKey::Custom).collect(),
        _ => Vec::new(),
    };
    v.extend(props_of(cat).into_iter().map(|i| SortKey::Prop(i as u16)));
    v
}

/// All columns, each once.
pub fn all_keys() -> Vec<SortKey> {
    let mut v: Vec<SortKey> = Vec::new();
    for k in (0..CATS.len()).flat_map(cat_keys) {
        if !v.contains(&k) {
            v.push(k);
        }
    }
    v
}

/// A column whose values are read in the background.
pub fn is_lazy(k: SortKey) -> bool {
    matches!(k, SortKey::Prop(_) | SortKey::Checksum(_) | SortKey::SizeOnDisk | SortKey::DirCount)
}

/// Whether the column has a value for such an item (hash and size on disk — files, content — folders).
pub fn applies(k: SortKey, is_dir: bool) -> bool {
    match k {
        SortKey::Checksum(_) | SortKey::SizeOnDisk => !is_dir,
        SortKey::DirCount => is_dir,
        _ => true,
    }
}

type Req = (PathBuf, SortKey);

type Stamp = (u64, Option<std::time::SystemTime>);

#[derive(Default)]
struct Q {
    props: Vec<Req>,
    hashes: Vec<Req>,
    done: Vec<(Req, ColVal)>,
}

pub struct ColLoader {
    q: Arc<(Mutex<Q>, Condvar)>,
    /// With the size and the time of the file: a file of the same name may be another one tomorrow, and an old checksum would say that
    /// it is the same.
    pending: HashMap<Req, Stamp>,
    cache: HashMap<Req, (Stamp, ColVal)>,
}

impl ColLoader {
    pub fn new(ctx: egui::Context) -> Self {
        let q: Arc<(Mutex<Q>, Condvar)> = Arc::default();
        for hashes in [false, true] {
            let (q2, ctx2) = (q.clone(), ctx.clone());
            std::thread::Builder::new().name(if hashes { "col-hash" } else { "col-props" }.into()).spawn(move || worker(q2, ctx2, hashes)).expect("thread");
        }
        ColLoader { q, pending: HashMap::new(), cache: HashMap::new() }
    }

    /// Put into the queue (or give at once from the cache through `poll`).
    pub fn request(&mut self, path: PathBuf, key: SortKey, now: Stamp) {
        let r = (path, key);
        if self.pending.contains_key(&r) {
            return;
        }
        self.pending.insert(r.clone(), now);
        let mut q = self.q.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, v)) = self.cache.get(&r).filter(|c| c.0 == now) {
            q.done.push((r, v.clone()));
            return;
        }
        match key {
            SortKey::Checksum(_) => q.hashes.push(r),
            _ => q.props.push(r),
        }
        self.q.1.notify_all();
    }

    /// Ready values: (path, column, value).
    pub fn poll(&mut self) -> Vec<(PathBuf, SortKey, ColVal)> {
        let done = std::mem::take(&mut self.q.0.lock().unwrap_or_else(|e| e.into_inner()).done);
        if self.cache.len() > 50_000 {
            self.cache.clear();
        }
        done.into_iter()
            .map(|(r, v)| {
                if let Some(at) = self.pending.remove(&r) {
                    self.cache.insert(r.clone(), (at, v.clone()));
                }
                (r.0, r.1, v)
            })
            .collect()
    }

}

fn worker(q: Arc<(Mutex<Q>, Condvar)>, ctx: egui::Context, hashes: bool) {
    crate::win::com_init();
    loop {
        let batch: Vec<Req> = {
            let mut g = q.0.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let list = if hashes { &mut g.hashes } else { &mut g.props };
                if !list.is_empty() {
                    // hashes one by one (they are long), properties in batches
                    break if hashes { vec![list.remove(0)] } else { std::mem::take(list) };
                }
                g = q.1.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        let mut out: Vec<(Req, ColVal)> = Vec::new();
        if hashes {
            for (p, k) in batch {
                let SortKey::Checksum(a) = k else { continue };
                let v = hash_file(&p, a as usize).map(|h| ColVal { text: h, num: None }).unwrap_or_default();
                out.push(((p, k), v));
            }
        } else {
            // group by file: one property store per file
            let mut by: Vec<(PathBuf, Vec<u16>)> = Vec::new();
            for (p, k) in batch {
                let i = match k {
                    SortKey::Prop(i) => i,
                    SortKey::SizeOnDisk => {
                        let v = crate::win::size_on_disk(&p).map(|n| ColVal { text: crate::model::fmt_size(n), num: Some(n as f64) }).unwrap_or_default();
                        out.push(((p, k), v));
                        continue;
                    }
                    SortKey::DirCount => {
                        out.push(((p.clone(), k), dir_count(&p)));
                        continue;
                    }
                    _ => continue,
                };
                match by.iter_mut().find(|(x, _)| *x == p) {
                    Some((_, v)) => v.push(i),
                    None => by.push((p, vec![i])),
                }
            }
            for (p, ids) in by {
                let names: Vec<&str> = ids.iter().map(|&i| PROPS.get(i as usize).map(|x| x.0).unwrap_or("")).collect();
                let vals = crate::win::props_by_name(&p, &names);
                for (i, v) in ids.into_iter().zip(vals) {
                    out.push(((p.clone(), SortKey::Prop(i)), v.map(|(text, num)| ColVal { text, num }).unwrap_or_default()));
                }
                if out.len() >= 64 {
                    q.0.lock().unwrap_or_else(|e| e.into_inner()).done.append(&mut out);
                    ctx.request_repaint();
                }
            }
        }
        q.0.lock().unwrap_or_else(|e| e.into_inner()).done.append(&mut out);
        ctx.request_repaint();
    }
}

/// Content of a folder: “12 files, 3 folders” (without subfolders).
fn dir_count(p: &Path) -> ColVal {
    let Ok(rd) = std::fs::read_dir(p) else { return ColVal::default() };
    let (mut f, mut d) = (0usize, 0usize);
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            d += 1;
        } else {
            f += 1;
        }
    }
    let text = match (f, d) {
        (0, 0) => crate::i18n::t("порожньо").to_string(),
        (f, 0) => crate::model::plural(f, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")),
        (0, d) => crate::model::plural(d, crate::i18n::t("тека"), crate::i18n::t("теки"), crate::i18n::t("тек")),
        (f, d) => format!("{}, {}", crate::model::plural(f, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")), crate::model::plural(d, crate::i18n::t("тека"), crate::i18n::t("теки"), crate::i18n::t("тек"))),
    };
    ColVal { text, num: Some((f + d) as f64) }
}

/// Checksum of a file: 0 — CRC32, 1 — MD5, 2 — SHA-1, 3 — SHA-256 (lowercase hexadecimal).
pub fn hash_file(p: &Path, algo: usize) -> Option<String> {
    if !p.is_file() {
        return None;
    }
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = vec![0u8; 1 << 20];
    if algo == 0 {
        let mut c = Crc32::new();
        loop {
            let n = f.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            c.update(&buf[..n]);
        }
        return Some(format!("{:08x}", c.finish()));
    }
    let mut h = crate::win::Hasher::new(algo)?;
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n])?;
    }
    h.finish().map(|d| d.iter().map(|b| format!("{b:02x}")).collect())
}

struct Crc32 {
    t: [u32; 256],
    c: u32,
}

impl Crc32 {
    fn new() -> Self {
        let mut t = [0u32; 256];
        for (i, x) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *x = c;
        }
        Crc32 { t, c: 0xFFFF_FFFF }
    }
    fn update(&mut self, b: &[u8]) {
        for &x in b {
            self.c = self.t[((self.c ^ x as u32) & 0xFF) as usize] ^ (self.c >> 8);
        }
    }
    fn finish(&self) -> u32 {
        self.c ^ 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_catalog() {
        let p = std::env::temp_dir().join(format!("teka-hash-{}.txt", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        assert_eq!(hash_file(&p, 0).unwrap(), "352441c2");
        assert_eq!(hash_file(&p, 1).unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hash_file(&p, 2).unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hash_file(&p, 3).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(&p).unwrap();
        // every column is in exactly one category
        let duration = SortKey::Prop(PROPS.iter().position(|p| p.0 == "System.Media.Duration").unwrap() as u16);
        assert!(cat_keys(6).contains(&duration) && cat_keys(7).contains(&duration));
        assert_eq!(all_keys().iter().filter(|k| **k == duration).count(), 1);
        let all = all_keys();
        let mut uniq = all.clone();
        uniq.dedup();
        assert_eq!(all.len(), uniq.len());
        assert!(all.contains(&SortKey::Prop(PROPS.len() as u16 - 1)));
        // content of a folder
        let d = std::env::temp_dir().join(format!("teka-dc-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a.txt"), "1").unwrap();
        assert_eq!(dir_count(&d).text, "1 файл, 1 тека");
        assert!(crate::win::size_on_disk(&d.join("a.txt")).is_some_and(|n| n >= 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn windows_property_names() {
        // Windows itself gives the names of the properties: every canonical name in PROPS must be known
        crate::win::com_init();
        let missing: Vec<&str> = PROPS.iter().filter(|p| crate::win::prop_display_name(p.0).is_none()).map(|p| p.0).collect();
        assert!(missing.is_empty(), "невідомі властивості: {missing:?}");
        assert!(crate::win::prop_display_name("System.NoSuchThing").is_none());
    }

    #[test]
    fn image_dimensions_property() {
        // Windows properties: a real 3×2 PNG
        let p = std::env::temp_dir().join(format!("teka-prop-{}.png", std::process::id()));
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0, 0x12, 0x16,
            0xF1, 0x4D, 0, 0, 0, 0x14, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x60, 0x40, 0x06, 0x0C, 0x50, 0x0C, 0x00, 0x00, 0x24, 0x00, 0x01,
            0x7A, 0x0A, 0x9A, 0x3A, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&p, png).unwrap();
        crate::win::com_init();
        let v = crate::win::props_by_name(&p, &["System.Image.HorizontalSize", "System.Image.VerticalSize", "System.Нема.Такої"]);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(v[0].as_ref().and_then(|x| x.1), Some(3.0));
        assert_eq!(v[1].as_ref().and_then(|x| x.1), Some(2.0));
        assert!(v[2].is_none());
    }
}
