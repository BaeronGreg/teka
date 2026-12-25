//! System file icons → egui textures (with a cache), and the program's own icon.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};

use crate::model::Entry;
use crate::win;

/// Extensions whose icon is different for every file.
const PER_FILE: &[&str] = &["exe", "lnk", "ico", "url", "cur", "ani", "scr", "msc", "appref-ms"];

#[derive(Default)]
pub struct Icons {
    map: HashMap<String, Option<TextureId>>,
    textures: Vec<TextureHandle>,
    /// folder → whether it has its own icon (for the tree: the attributes are read once)
    special: HashMap<std::path::PathBuf, bool>,
    /// Icons from the files themselves (programs, shortcuts, special folders) are read by a background thread: from
    /// a hard disk or with an antivirus this takes tens of milliseconds per file — a jerk while scrolling (0.44.17).
    reader: Option<Reader>,
    /// The previous icons after “Refresh” — shown while the new ones are being read.
    prev: HashMap<String, Option<TextureId>>,
    /// Icons that Windows did not give (right after Teka restarts during an update the shell sometimes returns
    /// nothing, 0.46.27): when to try again. Without this an empty result was remembered for the whole session —
    /// folders without icons until Teka was restarted.
    retry: HashMap<String, std::time::Instant>,
}

type Pixels = Option<(usize, usize, Vec<u8>)>;

struct Reader {
    /// (key, path or request, large, attributes for a request by type — `Some` for “file.ext”)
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

/// How many ready icons to turn into textures per frame.
const ICONS_PER_FRAME: usize = 8;

/// A folder with its own icon (“Downloads”, “Videos”, folders with desktop.ini): Windows marks such folders with the
/// “read-only” or “system” attribute. Only ordinary paths on drives (“X:\…”) — not the network, not servers and not
/// the content of archives.
pub fn special_dir(path: &Path, attrs: u32) -> bool {
    const READONLY: u32 = 0x1;
    const SYSTEM: u32 = 0x4;
    if attrs & (READONLY | SYSTEM) == 0 {
        return false;
    }
    let s = path.as_os_str().as_encoded_bytes();
    s.len() > 3 && s[0].is_ascii_alphabetic() && s[1] == b':' && s[2] == b'\\' && !win::is_net_path(path)
}

/// Name of a folder as Windows shows it: for special folders (desktop.ini with LocalizedResourceName — “Downloads” →
/// «Завантаження») — in the Windows language, for the rest — the name itself. `attrs` — attributes of the folder, if
/// already known (`None` — read from disk once). The result is cached for the whole run.
pub fn shown_name<'a>(path: &Path, attrs: Option<u32>, name: &'a str) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::sync::Mutex;
    static NAMES: Mutex<Option<HashMap<std::path::PathBuf, Option<String>>>> = Mutex::new(None);
    static MOJI: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    // gibberish (UTF-8 written as 1251): show the proper name — only on the screen (0.44.2)
    if !name.is_ascii() {
        let mut g = MOJI.lock().unwrap_or_else(|e| e.into_inner());
        let fixed = g.get_or_insert_with(HashMap::new).entry(name.to_string()).or_insert_with(|| crate::win::fix_mojibake(name)).clone();
        if let Some(f) = fixed {
            return Cow::Owned(f);
        }
    }
    // a quick check without the disk: known attributes or the look of the path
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
            // do not wait here for a sleeping drive — the name will change when it answers (0.44.19)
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

    /// Icon of an item: small (16) or large (32 px).
    pub fn for_entry_sized(&mut self, ctx: &Context, e: &Entry, large: bool) -> Option<TextureId> {
        let sfx = if large { ":L" } else { "" };
        // “Network”: a computer — the stock server icon, another device — its icon from the shell
        if crate::network::is_device(&e.path) {
            // in the background: Windows looks for a device's icon on the network
            let key = format!("@{}{sfx}", e.path.to_string_lossy());
            return self.from_file(ctx, key, &e.path, large).or_else(|| self.stock_sized(ctx, 15, !large));
        }
        if e.is_dir && crate::network::is_server_root(&e.path) {
            return self.stock_sized(ctx, 15, !large); // SIID_SERVER
        }
        if e.is_dir {
            // a link has the arrow of Windows, or it cannot be told from the folder itself
            if e.attrs & crate::model::ATTR_LINK != 0 {
                return self.load(ctx, format!("<dir>{sfx}:link"), "folder", 0x10 | crate::model::ATTR_LINK, true, large);
            }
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
        // the icon of a type — in the background: for a type tied to a program from the Microsoft Store Windows
        // reads its resources (mrmcorer), and right after the PC was turned on this took 2.3 s in the window thread
        // (0.46.19). While it is being read — the ordinary document icon.
        let link = e.attrs & crate::model::ATTR_LINK;
        let q = if e.ext.is_empty() { "file".to_string() } else { format!("file.{}", e.ext) };
        self.by_type(ctx, format!(".{}{sfx}{}", e.ext, if link != 0 { ":link" } else { "" }), q, large, 0x80 | link).or_else(|| self.stock_sized(ctx, 0, !large))
    }

    /// Icon of a file type (“file.ext”) from the background thread; `None` — still being read.
    fn by_type(&mut self, ctx: &Context, key: String, query: String, large: bool, attrs: u32) -> Option<TextureId> {
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        let r = self.reader.get_or_insert_with(|| Reader::start(ctx.clone()));
        if !r.pending.contains(&key) {
            let _ = r.tx.send((key.clone(), std::path::PathBuf::from(query), large, Some(attrs)));
            r.pending.insert(key);
        }
        None
    }

    /// Read the icons of common types in the background beforehand (after start-up): the first opened folder shows
    /// them at once, without the ordinary document icon in their place.
    pub fn prewarm(&mut self, ctx: &Context) {
        for ext in ["txt", "pdf", "jpg", "png", "zip", "exe", "mp4", "mp3", "docx", "xlsx", "html", "json", "lnk", "ini", "log", "7z", "rar", "gif", "webp", "md"] {
            self.by_type(ctx, format!(".{ext}"), format!("file.{ext}"), false, 0x80);
        }
    }

    /// Icon from the file itself; `None` — still being read or there is none (then — the ordinary one for the type).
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

    /// Take the icons read in the background (once per frame).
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
        ctx.request_repaint(); // the rest — in the next frame
    }

    pub fn folder(&mut self, ctx: &Context) -> Option<TextureId> {
        self.load(ctx, "<dir>".into(), "folder", 0x10, true, false)
    }

    /// Icon of a folder in the tree: its own if the folder has one (as in the list), otherwise the ordinary one.
    pub fn for_dir(&mut self, ctx: &Context, path: &Path) -> Option<TextureId> {
        let sp = match self.special.get(path) {
            Some(v) => *v,
            None => {
                use std::os::windows::fs::MetadataExt;
                // first a check by the look of the path (without touching the disk for the network and servers)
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

    /// Icon of a particular path (drives, special folders).
    pub fn real(&mut self, ctx: &Context, path: &Path) -> Option<TextureId> {
        self.real_sized(ctx, path, false)
    }

    /// The real icon of a folder; for cloud folders (OneDrive…) — the icon from Explorer's registry
    /// (`win::cloud_icon_resource`), because the desktop.ini of such a folder may point to a deleted exe.
    pub fn real_sized(&mut self, ctx: &Context, path: &Path, large: bool) -> Option<TextureId> {
        let k = path.to_string_lossy().into_owned();
        let key = format!("@{k}{}", if large { ":L" } else { "" });
        // a failure (`None`) is not an answer: below there is a stock drive or folder icon for it
        if let Some(Some(v)) = self.map.get(&key) {
            return Some(*v);
        }
        // Windows looks for the real icon of an unavailable network drive until the network timeout — the stock one
        if win::is_net_root(path) {
            return self.stock_sized(ctx, 9, !large); // SIID_DRIVENET
        }
        if win::is_net_path(path) {
            let sfx = if large { ":L" } else { "" };
            return self.load(ctx, format!("<dir>{sfx}"), "folder", 0x10, true, large);
        }
        // The real icon of a drive or folder is read by the background thread — always, not only for drives that
        // fall asleep: SHGetFileInfo for a drive in the window thread sometimes waits for the shell (icon handlers,
        // overlays) — “This PC” hung for 2–3 s (crash log, 0.46.8). While it is being read — the stock drive icon or
        // an ordinary folder.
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

    /// A Windows stock icon (SIID_*).
    pub fn stock(&mut self, ctx: &Context, siid: i32) -> Option<TextureId> {
        self.stock_sized(ctx, siid, true)
    }

    /// A stock icon: small (16 px) or large (32 px, for the toolbar).
    pub fn stock_sized(&mut self, ctx: &Context, siid: i32, small: bool) -> Option<TextureId> {
        let key = format!("#stock{siid}:{small}");
        if let Some(v) = self.map.get(&key) {
            return *v;
        }
        if self.retry.get(&key).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) {
            return None;
        }
        // do not remember a failure forever — try again in 2 s (as in `load`)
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
        // a folder: while Windows gives no icon — the stock one (SIID_FOLDER), another try in 2 s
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

    /// Reset the cache of file icons (after a change of an .exe/.lnk).
    pub fn clear_per_file(&mut self) {
        let per_file = |k: &String| k.contains('\\') && !k.starts_with('@');
        self.prev = self.map.iter().filter(|(k, _)| per_file(k)).map(|(k, v)| (k.clone(), *v)).collect();
        self.map.retain(|k, _| !per_file(k));
    }
}

// ---------------------------------------------------------------- program icon

/// A folder with two blue panes. RGBA size×size, smoothed with 4×4 samples.
pub fn app_icon(size: usize) -> Vec<u8> {
    // (x0, y0, x1, y1, radius, colour) in shares of the size; later ones go on top.
    let shapes: [(f32, f32, f32, f32, f32, [u8; 3]); 5] = [
        (0.06, 0.12, 0.46, 0.30, 0.05, [0xC8, 0x8E, 0x14]), // the tab
        (0.06, 0.18, 0.94, 0.88, 0.07, [0xD9, 0xA0, 0x1E]), // the back
        (0.06, 0.30, 0.94, 0.88, 0.07, [0xF7, 0xC9, 0x48]), // the front
        (0.17, 0.41, 0.48, 0.79, 0.03, [0x2B, 0x78, 0xD0]), // the left pane
        (0.52, 0.41, 0.83, 0.79, 0.03, [0x3F, 0xA2, 0xF0]), // the right pane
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

/// An ICO with 32-bit BMP frames (to build into the exe).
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
        // “read-only” or “system” on an ordinary drive — its own icon
        assert!(super::special_dir(Path::new("C:\\Users\\x\\Downloads"), 0x11));
        assert!(super::special_dir(Path::new("d:\\Фото"), 0x14));
        // an ordinary folder
        assert!(!super::special_dir(Path::new("C:\\Users\\x\\Downloads"), 0x10));
        // a drive root, the network, a server — no
        assert!(!super::special_dir(Path::new("C:\\"), 0x15));
        assert!(!super::special_dir(Path::new("\\\\srv\\share\\a"), 0x11));
        assert!(!super::special_dir(Path::new("ftp://u@h/a"), 0x11));
    }
}
