//! Системні іконки файлів → текстури egui (з кешем), і власна іконка програми.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};

use crate::model::Entry;
use crate::win;

/// Розширення, у яких іконка своя для кожного файлу.
const PER_FILE: &[&str] = &["exe", "lnk", "ico", "url", "cur", "ani", "scr", "msc", "appref-ms"];

#[derive(Default)]
pub struct Icons {
    map: HashMap<String, Option<TextureId>>,
    textures: Vec<TextureHandle>,
    /// тека → чи має власний значок (для дерева: атрибути читаються один раз)
    special: HashMap<std::path::PathBuf, bool>,
    /// Значки з самих файлів (програми, ярлики, особливі теки) читає фоновий потік: на диску чи з
    /// антивірусом це десятки мілісекунд на файл — ривок під час гортання (0.44.17).
    reader: Option<Reader>,
    /// Попередні значки після «Оновити» — показуються, поки читаються нові.
    prev: HashMap<String, Option<TextureId>>,
    /// Значки, які Windows не віддала (одразу після перезапуску «Теки» під час оновлення оболонка
    /// інколи повертає порожньо, 0.46.27): коли спробувати знову. Без цього порожній результат
    /// запам'ятовувався на весь сеанс — тек без значків, доки «Теку» не перезапустити.
    retry: HashMap<String, std::time::Instant>,
}

type Pixels = Option<(usize, usize, Vec<u8>)>;

struct Reader {
    /// (ключ, шлях або запит, великий, атрибути для запиту за типом — `Some` для «file.ext»)
    tx: std::sync::mpsc::Sender<(String, std::path::PathBuf, bool, Option<u32>)>,
    rx: std::sync::mpsc::Receiver<(String, Pixels)>,
    pending: std::collections::HashSet<String>,
}

impl Reader {
    fn start(ctx: Context) -> Reader {
        let (tx, jobs) = std::sync::mpsc::channel::<(String, std::path::PathBuf, bool, Option<u32>)>();
        let (out, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("icons".into()).spawn(move || {
            win::com_init();
            for (key, path, large, by_type) in jobs {
                if let Some(attrs) = by_type {
                    if out.send((key, win::icon_rgba(&path.to_string_lossy(), attrs, true, large))).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                    continue;
                }
                let cloud = win::cloud_icon_resource(&path).and_then(|spec| win::icon_from_resource(&spec, large));
                let px = cloud.or_else(|| win::icon_rgba(&path.to_string_lossy(), 0, false, large));
                if out.send((key, px)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Reader { tx, rx, pending: Default::default() }
    }
}

/// Скільки готових значків перетворювати на текстури за кадр.
const ICONS_PER_FRAME: usize = 8;

/// Тека з власним значком («Завантаження», «Відеозаписи», теки з desktop.ini): Windows позначає
/// такі теки атрибутом «лише читання» або «системна». Лише звичайні шляхи на дисках («X:\…») —
/// не мережа, не сервери й не вміст архівів.
pub fn special_dir(path: &Path, attrs: u32) -> bool {
    const READONLY: u32 = 0x1;
    const SYSTEM: u32 = 0x4;
    if attrs & (READONLY | SYSTEM) == 0 {
        return false;
    }
    let s = path.as_os_str().as_encoded_bytes();
    s.len() > 3 && s[0].is_ascii_alphabetic() && s[1] == b':' && s[2] == b'\\' && !win::is_net_path(path)
}

/// Назва теки так, як її показує Windows: для особливих тек (desktop.ini з LocalizedResourceName —
/// «Downloads» → «Завантаження») — мовою Windows, для решти — сама назва. `attrs` — атрибути теки,
/// якщо вже відомі (`None` — прочитати з диска один раз). Результат кешується на весь час роботи.
pub fn shown_name<'a>(path: &Path, attrs: Option<u32>, name: &'a str) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::sync::Mutex;
    static NAMES: Mutex<Option<HashMap<std::path::PathBuf, Option<String>>>> = Mutex::new(None);
    static MOJI: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    // «кракозябри» (UTF-8, записаний як 1251): показати нормальну назву — лише на екрані (0.44.2)
    if !name.is_ascii() {
        let mut g = MOJI.lock().unwrap_or_else(|e| e.into_inner());
        let fixed = g.get_or_insert_with(HashMap::new).entry(name.to_string()).or_insert_with(|| crate::win::fix_mojibake(name)).clone();
        if let Some(f) = fixed {
            return Cow::Owned(f);
        }
    }
    // швидка перевірка без диска: відомі атрибути або вигляд шляху
    if !special_dir(path, attrs.unwrap_or(0x1)) {
        return Cow::Borrowed(name);
    }
    let mut g = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    let v = match map.get(path) {
        Some(v) => v.clone(),
        None => {
            let (p, n) = (path.to_path_buf(), name.to_string());
            let read = move || {
                use std::os::windows::fs::MetadataExt;
                let sp = attrs.is_some() || std::fs::metadata(&p).is_ok_and(|m| m.is_dir() && special_dir(&p, m.file_attributes()));
                sp.then(|| crate::win::display_name(&p)).flatten().filter(|s| *s != n && !s.is_empty())
            };
            // диск, що спить, тут не чекати — назва зміниться, коли він відповість (0.44.19)
            let Some(v) = (if win::is_slow_path(path) { win::quick(path, read) } else { Some(read()) }) else { return Cow::Borrowed(name) };
            map.insert(path.to_path_buf(), v.clone());
            v
        }
    };
    match v {
        Some(s) => Cow::Owned(s),
        None => Cow::Borrowed(name),
    }
}

impl Icons {
    pub fn for_entry(&mut self, ctx: &Context, e: &Entry) -> Option<TextureId> {
        self.for_entry_sized(ctx, e, false)
    }

    /// Іконка елемента: мала (16) або велика (32 px).
    pub fn for_entry_sized(&mut self, ctx: &Context, e: &Entry, large: bool) -> Option<TextureId> {
        let sfx = if large { ":L" } else { "" };
        // «Мережа»: комп'ютер — стоковий значок сервера, інший пристрій — його значок з оболонки
        if crate::network::is_device(&e.path) {
            // у фоні: значок пристрою Windows шукає в мережі
            let key = format!("@{}{sfx}", e.path.to_string_lossy());
            return self.from_file(ctx, key, &e.path, large).or_else(|| self.stock_sized(ctx, 15, !large));
        }
        if e.is_dir && crate::network::is_server_root(&e.path) {
            return self.stock_sized(ctx, 15, !large); // SIID_SERVER
        }
        if e.is_dir {
            if special_dir(&e.path, e.attrs) {
                let key = format!("@{}{sfx}", e.path.to_string_lossy());
                if let Some(t) = self.from_file(ctx, key, &e.path, large) {
                    return Some(t);
                }
            }
            return self.load(ctx, format!("<dir>{sfx}"), "folder", 0x10, true, large);
        }
        if PER_FILE.contains(&e.ext.as_str()) && !win::is_net_path(&e.path) {
            let k = e.path.to_string_lossy().into_owned();
            if let Some(t) = self.from_file(ctx, format!("{k}{sfx}"), &e.path, large) {
                return Some(t);
            }
        }
        // значок типу — у фоні: для типу, пов'язаного з програмою з Microsoft Store, Windows читає її
        // ресурси (mrmcorer), і одразу після ввімкнення ПК це тривало 2,3 с у потоці вікна (0.46.19).
        // Поки читається — звичайний значок документа.
        let q = if e.ext.is_empty() { "file".to_string() } else { format!("file.{}", e.ext) };
        self.by_type(ctx, format!(".{}{sfx}", e.ext), q, large).or_else(|| self.stock_sized(ctx, 0, !large))
    }

    /// Значок типу файлу («file.ext») з фонового потоку; `None` — ще читається.
    fn by_type(&mut self, ctx: &Context, key: String, query: String, large: bool) -> Option<TextureId> {
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        let r = self.reader.get_or_insert_with(|| Reader::start(ctx.clone()));
        if !r.pending.contains(&key) {
            let _ = r.tx.send((key.clone(), std::path::PathBuf::from(query), large, Some(0x80)));
            r.pending.insert(key);
        }
        None
    }

    /// Заздалегідь прочитати у фоні значки поширених типів (після запуску): перша відкрита тека
    /// показує їх одразу, без підміни звичайним значком документа.
    pub fn prewarm(&mut self, ctx: &Context) {
        for ext in ["txt", "pdf", "jpg", "png", "zip", "exe", "mp4", "mp3", "docx", "xlsx", "html", "json", "lnk", "ini", "log", "7z", "rar", "gif", "webp", "md"] {
            self.by_type(ctx, format!(".{ext}"), format!("file.{ext}"), false);
        }
    }

    /// Значок із самого файлу; `None` — ще читається або його немає (тоді — звичайний для типу).
    fn from_file(&mut self, ctx: &Context, key: String, path: &Path, large: bool) -> Option<TextureId> {
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        let r = self.reader.get_or_insert_with(|| Reader::start(ctx.clone()));
        let old = self.prev.get(&key).copied().flatten();
        if !r.pending.contains(&key) {
            let _ = r.tx.send((key.clone(), path.to_path_buf(), large, None));
            r.pending.insert(key);
        }
        old
    }

    /// Забрати прочитані у фоні значки (раз на кадр).
    pub fn poll(&mut self, ctx: &Context) {
        let Some(r) = &mut self.reader else { return };
        for _ in 0..ICONS_PER_FRAME {
            let Ok((key, px)) = r.rx.try_recv() else { return };
            r.pending.remove(&key);
            let id = px.map(|(w, h, rgba)| {
                let t = ctx.load_texture(&key, ColorImage::from_rgba_unmultiplied([w, h], &rgba), TextureOptions::LINEAR);
                let id = t.id();
                self.textures.push(t);
                id
            });
            self.prev.remove(&key);
            self.map.insert(key, id);
        }
        ctx.request_repaint(); // решта — у наступному кадрі
    }

    pub fn folder(&mut self, ctx: &Context) -> Option<TextureId> {
        self.load(ctx, "<dir>".into(), "folder", 0x10, true, false)
    }

    /// Значок теки в дереві: власний, якщо тека його має (як у списку), інакше звичайний.
    pub fn for_dir(&mut self, ctx: &Context, path: &Path) -> Option<TextureId> {
        let sp = match self.special.get(path) {
            Some(v) => *v,
            None => {
                use std::os::windows::fs::MetadataExt;
                // спершу перевірка вигляду шляху (без звертання до диска для мережі й серверів)
                let p = path.to_path_buf();
                let read = move || std::fs::metadata(&p).map(|m| special_dir(&p, m.file_attributes())).unwrap_or(false);
                let v = if !special_dir(path, 0x1) {
                    Some(false)
                } else if win::is_slow_path(path) {
                    win::quick(path, read)
                } else {
                    Some(read())
                };
                if let Some(v) = v {
                    self.special.insert(path.to_path_buf(), v);
                }
                v.unwrap_or(false)
            }
        };
        if sp {
            if let Some(t) = self.real(ctx, path) {
                return Some(t);
            }
        }
        self.folder(ctx)
    }

    /// Іконка конкретного шляху (диски, особливі теки).
    pub fn real(&mut self, ctx: &Context, path: &Path) -> Option<TextureId> {
        self.real_sized(ctx, path, false)
    }

    /// Справжній значок теки; для хмарних тек (OneDrive…) — значок з реєстру Провідника
    /// (`win::cloud_icon_resource`), бо desktop.ini такої теки може вказувати на видалений exe.
    pub fn real_sized(&mut self, ctx: &Context, path: &Path, large: bool) -> Option<TextureId> {
        let k = path.to_string_lossy().into_owned();
        let key = format!("@{k}{}", if large { ":L" } else { "" });
        // невдача (`None`) — не відповідь: нижче для неї є стоковий значок диска чи теки
        if let Some(Some(v)) = self.map.get(&key) {
            return Some(*v);
        }
        // справжній значок недоступного мережевого диска Windows шукає до тайм-ауту мережі — стоковий
        if win::is_net_root(path) {
            return self.stock_sized(ctx, 9, !large); // SIID_DRIVENET
        }
        if win::is_net_path(path) {
            let sfx = if large { ":L" } else { "" };
            return self.load(ctx, format!("<dir>{sfx}"), "folder", 0x10, true, large);
        }
        // Справжній значок диска чи теки читає фоновий потік — завжди, не лише для дисків, що засинають:
        // SHGetFileInfo для диска в потоці вікна інколи чекає на оболонку (обробники значків,
        // накладки) — «Цей ПК» зависав на 2–3 с (журнал збоїв 14.12, 0.46.8). Поки читається —
        // стоковий значок диска чи звичайна тека.
        if path.is_absolute() {
            if let Some(t) = self.from_file(ctx, key, path, large) {
                return Some(t);
            }
            if path.parent().is_none() {
                return self.stock_sized(ctx, 8, !large); // SIID_DRIVEFIXED
            }
            let sfx = if large { ":L" } else { "" };
            return self.load(ctx, format!("<dir>{sfx}"), "folder", 0x10, true, large);
        }
        self.load(ctx, key, &k, 0, false, large)
    }

    /// Стоковий значок Windows (SIID_*).
    pub fn stock(&mut self, ctx: &Context, siid: i32) -> Option<TextureId> {
        self.stock_sized(ctx, siid, true)
    }

    /// Стоковий значок: маленький (16 px) або великий (32 px, для панелі інструментів).
    pub fn stock_sized(&mut self, ctx: &Context, siid: i32, small: bool) -> Option<TextureId> {
        let key = format!("#stock{siid}:{small}");
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        if self.retry.get(&key).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) {
            return None;
        }
        // невдачу не запам'ятовувати назавжди — спробувати знову за 2 с (як у `load`)
        let Some((w, h, rgba)) = win::stock_icon_sized(siid, small) else {
            self.retry.insert(key, std::time::Instant::now());
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
            return None;
        };
        self.retry.remove(&key);
        let t = ctx.load_texture(&key, ColorImage::from_rgba_unmultiplied([w, h], &rgba), TextureOptions::LINEAR);
        let id = t.id();
        self.textures.push(t);
        self.map.insert(key, Some(id));
        Some(id)
    }

    fn load(&mut self, ctx: &Context, key: String, query: &str, attrs: u32, use_attrs: bool, large: bool) -> Option<TextureId> {
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        // тека: поки Windows не віддає значок — стоковий (SIID_FOLDER), спроба знову за 2 с
        let fallback = |me: &mut Self| if attrs & 0x10 != 0 { me.stock_sized(ctx, 3, !large) } else { None };
        if self.retry.get(&key).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) {
            return fallback(self);
        }
        let Some((w, h, rgba)) = win::icon_rgba(query, attrs, use_attrs, large) else {
            self.retry.insert(key, std::time::Instant::now());
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
            return fallback(self);
        };
        self.retry.remove(&key);
        let t = ctx.load_texture(&key, ColorImage::from_rgba_unmultiplied([w, h], &rgba), TextureOptions::LINEAR);
        let id = t.id();
        self.textures.push(t);
        self.map.insert(key, Some(id));
        Some(id)
    }

    /// Скинути кеш файлових іконок (після зміни .exe/.lnk).
    pub fn clear_per_file(&mut self) {
        let per_file = |k: &String| k.contains('\\') && !k.starts_with('@');
        self.prev = self.map.iter().filter(|(k, _)| per_file(k)).map(|(k, v)| (k.clone(), *v)).collect();
        self.map.retain(|k, _| !per_file(k));
    }
}

// ---------------------------------------------------------------- іконка програми

/// Тека з двома синіми панелями. RGBA size×size, згладжено 4×4 вибірками.
pub fn app_icon(size: usize) -> Vec<u8> {
    // (x0, y0, x1, y1, радіус, колір) у частках розміру; пізніші — поверх.
    let shapes: [(f32, f32, f32, f32, f32, [u8; 3]); 5] = [
        (0.06, 0.12, 0.46, 0.30, 0.05, [0xC8, 0x8E, 0x14]), // вушко
        (0.06, 0.18, 0.94, 0.88, 0.07, [0xD9, 0xA0, 0x1E]), // задня стінка
        (0.06, 0.30, 0.94, 0.88, 0.07, [0xF7, 0xC9, 0x48]), // передня
        (0.17, 0.41, 0.48, 0.79, 0.03, [0x2B, 0x78, 0xD0]), // ліва панель
        (0.52, 0.41, 0.83, 0.79, 0.03, [0x3F, 0xA2, 0xF0]), // права панель
    ];
    let mut out = vec![0u8; size * size * 4];
    let s = size as f32;
    const SS: usize = 4;
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) / s;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) / s;
                    let mut c: Option<[u8; 3]> = None;
                    for &(x0, y0, x1, y1, r, col) in &shapes {
                        let cx = px.clamp(x0 + r, x1 - r);
                        let cy = py.clamp(y0 + r, y1 - r);
                        if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                            c = Some(col);
                        }
                    }
                    if let Some(c) = c {
                        acc[0] += c[0] as f32;
                        acc[1] += c[1] as f32;
                        acc[2] += c[2] as f32;
                        acc[3] += 1.0;
                    }
                }
            }
            let i = (y * size + x) * 4;
            if acc[3] > 0.0 {
                for k in 0..3 {
                    out[i + k] = (acc[k] / acc[3]) as u8;
                }
                out[i + 3] = (acc[3] / (SS * SS) as f32 * 255.0) as u8;
            }
        }
    }
    out
}

/// ICO з 32-бітними BMP-кадрами (для вшивання в exe під час збирання).
pub fn write_ico(path: &Path) -> std::io::Result<()> {
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 128, 256];
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &n in &sizes {
        let rgba = app_icon(n);
        let mut b = Vec::new();
        let mask_row = n.div_ceil(32) * 4;
        // BITMAPINFOHEADER
        b.extend(40u32.to_le_bytes());
        b.extend((n as i32).to_le_bytes());
        b.extend((n as i32 * 2).to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(32u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(((n * n * 4 + mask_row * n) as u32).to_le_bytes());
        b.extend([0u8; 16]);
        for y in (0..n).rev() {
            for x in 0..n {
                let i = (y * n + x) * 4;
                b.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
            }
        }
        b.extend(vec![0u8; mask_row * n]);
        images.push(b);
    }
    let mut f = Vec::new();
    f.extend(0u16.to_le_bytes());
    f.extend(1u16.to_le_bytes());
    f.extend((sizes.len() as u16).to_le_bytes());
    let mut off = 6 + 16 * sizes.len();
    for (i, &n) in sizes.iter().enumerate() {
        let d = if n >= 256 { 0 } else { n as u8 };
        f.extend([d, d, 0, 0]);
        f.extend(1u16.to_le_bytes());
        f.extend(32u16.to_le_bytes());
        f.extend((images[i].len() as u32).to_le_bytes());
        f.extend((off as u32).to_le_bytes());
        off += images[i].len();
    }
    for img in images {
        f.extend(img);
    }
    std::fs::write(path, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn special_dirs() {
        use std::path::Path;
        // «лише читання» або «системна» на звичайному диску — власний значок
        assert!(super::special_dir(Path::new("C:\\Users\\x\\Downloads"), 0x11));
        assert!(super::special_dir(Path::new("d:\\Фото"), 0x14));
        // звичайна тека
        assert!(!super::special_dir(Path::new("C:\\Users\\x\\Downloads"), 0x10));
        // корінь диска, мережа, сервер — ні
        assert!(!super::special_dir(Path::new("C:\\"), 0x15));
        assert!(!super::special_dir(Path::new("\\\\srv\\share\\a"), 0x11));
        assert!(!super::special_dir(Path::new("ftp://u@h/a"), 0x11));
    }
}
