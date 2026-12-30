//! Searching for duplicates: collecting files in the background, grouping by size, then by a 128-bit hash of the
//! beginning and of the whole file (or by name); marking and deleting to the Recycle Bin.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use eframe::egui::{self, Align, Layout, RichText, TextEdit};
use egui_extras::{Column, TableBuilder};

use crate::model::{fmt_size, fmt_time, plural, ATTR_DIRECTORY, ATTR_HIDDEN, ATTR_SYSTEM};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// The same content (size + hash).
    Content,
    /// The same name.
    Name,
    /// The same name and size.
    NameSize,
}

#[derive(Clone, PartialEq)]
pub struct Opts {
    pub root: PathBuf,
    pub recursive: bool,
    pub hidden: bool,
    pub min_size: u64,
    pub method: Method,
    /// Precision of comparing the content: how many MB from the start of a file to hash (0 — the whole file).
    pub precision_mb: u32,
    /// Look into archives (ZIP, 7z…): their files are compared with the rest.
    pub archives: bool,
}

type CacheKey = (PathBuf, u64, Option<u64>, Option<u64>);
/// MD5 cache: (path, size, modification time in s, limit) → hash; kept between runs (`teka-md5.cache` next to the
/// exe).
static CACHE: std::sync::Mutex<Option<(HashMap<CacheKey, Vec<u8>>, bool)>> = std::sync::Mutex::new(None);

fn cache_path() -> PathBuf {
    crate::config::path().with_file_name("teka-md5.cache")
}

fn secs(t: Option<SystemTime>) -> Option<u64> {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

/// A cache line: size \t time \t limit \t md5 \t path.
fn parse_cache(text: &str) -> HashMap<CacheKey, Vec<u8>> {
    let mut m = HashMap::new();
    for l in text.lines() {
        let f: Vec<&str> = l.splitn(5, '\t').collect();
        if f.len() < 5 {
            continue;
        }
        let num = |x: &str| if x == "-" { Some(None) } else { x.parse::<u64>().ok().map(Some) };
        if let (Ok(size), Some(t), Some(lim), Some(h)) = (f[0].parse::<u64>(), num(f[1]), num(f[2]), unhex(f[3])) {
            m.insert((PathBuf::from(f[4]), size, t, lim), h);
        }
    }
    m
}

fn with_cache<R>(f: impl FnOnce(&mut HashMap<CacheKey, Vec<u8>>, &mut bool) -> R) -> R {
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = g.get_or_insert_with(|| (std::fs::read_to_string(cache_path()).map(|t| parse_cache(&t)).unwrap_or_default(), false));
    f(&mut c.0, &mut c.1)
}

/// Write the cache to disk if it changed (at the end of a search). Files that no longer exist are not written.
fn save_cache() {
    let text = with_cache(|m, dirty| {
        if !*dirty {
            return None;
        }
        *dirty = false;
        let o = |x: Option<u64>| x.map_or("-".to_string(), |v| v.to_string());
        let mut s = String::new();
        for ((p, size, t, lim), h) in m.iter() {
            if p.exists() {
                s.push_str(&format!("{size}\t{}\t{}\t{}\t{}\n", o(*t), o(*lim), hex(h), p.display()));
            }
        }
        Some(s)
    });
    if let Some(t) = text {
        let _ = std::fs::write(cache_path(), t);
    }
}

/// MD5 of bytes (the first `limit`).
fn md5_bytes(b: &[u8], limit: Option<u64>) -> Option<Vec<u8>> {
    let n = limit.map_or(b.len(), |l| b.len().min(l as usize));
    let mut h = crate::win::Hasher::new(1)?;
    h.update(&b[..n])?;
    h.finish()
}

/// A file inside an archive (the path is “archive\\inside”).
fn is_virtual(p: &Path) -> bool {
    crate::archive::virtual_parts(p).is_some()
}

/// MD5 of a file on disk or in an archive.
fn md5_any(f: &DupFile, limit: Option<u64>) -> Option<Vec<u8>> {
    if is_virtual(&f.path) {
        let (arc, inner) = crate::archive::virtual_parts(&f.path)?;
        let b = crate::archive::read_bytes(&arc, &inner).ok()?;
        md5_bytes(&b, limit)
    } else {
        md5_cached(&f.path, f.size, limit)
    }
}

/// MD5 (Windows CNG) of the first `limit` bytes of a file (None — the whole file), with the cache (between runs
/// too): searching the same files again does not read them again.
fn md5_cached(p: &Path, size: u64, limit: Option<u64>) -> Option<Vec<u8>> {
    let mtime = secs(std::fs::metadata(p).ok().and_then(|m| m.modified().ok()));
    let key = (p.to_path_buf(), size, mtime, limit);
    if let Some(h) = with_cache(|c, _| c.get(&key).cloned()) {
        return Some(h);
    }
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = crate::win::Hasher::new(1)?;
    let mut left = limit.unwrap_or(u64::MAX);
    let mut buf = vec![0u8; 1 << 20];
    while left > 0 {
        let want = buf.len().min(left.min(usize::MAX as u64) as usize);
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n])?;
        left -= n as u64;
    }
    let d = h.finish()?;
    with_cache(|c, dirty| {
        if c.len() > 200_000 {
            c.clear();
        }
        c.insert(key, d.clone());
        *dirty = true;
    });
    Some(d)
}

pub const PRECISIONS: [(u32, crate::i18n::TextKey); 4] = [(0, k!("увесь файл")), (100, k!("перші 100 МБ")), (10, k!("перші 10 МБ")), (1, k!("перші 1 МБ"))];

#[derive(Clone, Debug)]
pub struct DupFile {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub marked: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub files: Vec<DupFile>,
}

impl Group {
    /// How much space will be freed if one file is kept.
    pub fn wasted(&self) -> u64 {
        let total: u64 = self.files.iter().map(|f| f.size).sum();
        total - self.files.iter().map(|f| f.size).max().unwrap_or(0)
    }
}

#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    done: AtomicBool,
    files: AtomicU64,
    /// 0 — collecting files, 1 — comparing the content.
    phase: AtomicU64,
    checked: AtomicU64,
    to_check: AtomicU64,
    result: Mutex<Option<Vec<Group>>>,
}

/// A 128-bit hash: two independent SipHashes with different keys.
fn hash_file(p: &Path, limit: Option<u64>, keys: &(std::hash::RandomState, std::hash::RandomState)) -> Option<(u64, u64)> {
    let f = std::fs::File::open(p).ok()?;
    let mut r: Box<dyn Read> = match limit {
        Some(n) => Box::new(f.take(n)),
        None => Box::new(f),
    };
    let (mut a, mut b) = (keys.0.build_hasher(), keys.1.build_hasher());
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = r.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        a.write(&buf[..n]);
        b.write(&buf[..n]);
    }
    Some((a.finish(), b.finish()))
}

fn regroup<K: std::hash::Hash + Eq>(files: Vec<DupFile>, key: impl Fn(&DupFile) -> Option<K>) -> Vec<Vec<DupFile>> {
    let mut m: HashMap<K, Vec<DupFile>> = HashMap::new();
    for f in files {
        if let Some(k) = key(&f) {
            m.entry(k).or_default().push(f);
        }
    }
    m.into_values().filter(|v| v.len() > 1).collect()
}

/// Find groups of duplicates.
fn scan(o: &Opts, sh: &Shared) -> Vec<Group> {
    const REPARSE: u32 = 0x400;
    let mut all = Vec::new();
    let mut stack = vec![o.root.clone()];
    while let Some(d) = stack.pop() {
        if sh.cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let a = md.file_attributes();
            if !o.hidden && a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
                continue;
            }
            if a & ATTR_DIRECTORY != 0 {
                if o.recursive && a & REPARSE == 0 {
                    stack.push(e.path());
                }
                continue;
            }
            let path = e.path();
            if o.archives && crate::archive::is_archive(&path) {
                if let Ok(items) = crate::archive::items(&path) {
                    for (inner, is_dir, size, mtime) in items {
                        if is_dir || size < o.min_size {
                            continue;
                        }
                        all.push(DupFile { path: path.join(inner.replace('/', "\\")), size, mtime, marked: false });
                        sh.files.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if md.len() < o.min_size {
                continue;
            }
            all.push(DupFile { path, size: md.len(), mtime: md.modified().ok(), marked: false });
            sh.files.fetch_add(1, Ordering::Relaxed);
        }
    }
    let name = |f: &DupFile| f.path.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let groups: Vec<Vec<DupFile>> = match o.method {
        Method::Name => regroup(all, |f| name(f)),
        Method::NameSize => regroup(all, |f| name(f).map(|n| (n, f.size))),
        Method::Content => {
            sh.phase.store(1, Ordering::Relaxed);
            let by_size = regroup(all, |f| Some(f.size));
            sh.to_check.store(by_size.iter().map(|g| g.len() as u64).sum(), Ordering::Relaxed);
            let keys = (std::hash::RandomState::new(), std::hash::RandomState::new());
            let mut out = Vec::new();
            for g in by_size {
                if sh.cancel.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let n = g.len() as u64;
                let limit = (o.precision_mb > 0).then(|| o.precision_mb as u64 * (1 << 20));
                if g.iter().any(|f| is_virtual(&f.path)) {
                    // there are files from archives: they are read once as a whole — MD5 at once
                    out.extend(regroup(g, |f| md5_any(f, limit)));
                } else {
                    // first the first 64 KB, then the whole file, only for those that matched
                    for g2 in regroup(g, |f| hash_file(&f.path, Some(1 << 16), &keys)) {
                        if g2[0].size <= 1 << 16 {
                            out.push(g2);
                        } else {
                            out.extend(regroup(g2, |f| md5_cached(&f.path, f.size, limit)));
                        }
                    }
                }
                sh.checked.fetch_add(n, Ordering::Relaxed);
            }
            out
        }
    };
    let mut groups: Vec<Group> = groups
        .into_iter()
        .map(|mut v| {
            v.sort_by(|a, b| a.path.cmp(&b.path));
            Group { files: v }
        })
        .collect();
    groups.sort_by(|a, b| b.wasted().cmp(&a.wasted()).then_with(|| a.files[0].path.cmp(&b.files[0].path)));
    groups
}

/// A group on its way out: the copies that stay, and those to be deleted.
struct Going {
    stay: Vec<PathBuf>,
    go: Vec<DupFile>,
}

/// What the deletion has done.
struct Gone {
    n: usize,
    /// Not deleted: changed since the search, or the copy that was to stay is no longer there.
    left: Vec<PathBuf>,
    /// Some of them for good: there is no bin.
    away: bool,
    undo: Option<crate::jobs::Undo>,
    err: Option<String>,
}

/// Opened so that nobody else can write to it or delete it meanwhile.
pub(crate) fn hold(p: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(1).open(p).ok()
}

/// Byte by byte, both read anew: neither the list of the search nor the kept hashes are asked.
pub(crate) fn same_bytes(a: &mut (impl Read + ?Sized), b: &mut (impl Read + ?Sized)) -> bool {
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    let fill = |r: &mut dyn FnMut(&mut [u8]) -> std::io::Result<usize>, v: &mut [u8]| -> Option<usize> {
        let mut n = 0;
        while n < v.len() {
            match r(&mut v[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return None,
            }
        }
        Some(n)
    };
    loop {
        let (Some(n), Some(m)) = (fill(&mut |v| a.read(v), &mut x), fill(&mut |v| b.read(v), &mut y)) else { return false };
        if n != m || x[..n] != y[..n] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
}

/// Deletes the duplicates, group by group, each checked right before. The search may have been an hour ago, or by the first
/// megabytes only: a file that had been changed since then was deleted as a “duplicate” with the new contents (until 0.56.4).
/// `content` — the same contents were looked for; by the name it is enough that nothing has changed and that a copy stays.
fn remove(groups: Vec<Going>, content: bool) -> Gone {
    let since = SystemTime::now() - Duration::from_secs(2);
    let mut out = Gone { n: 0, left: Vec::new(), away: false, undo: None, err: None };
    let mut binned = Vec::new();
    for g in groups {
        // the copy that stays is held until its group is done
        let real = g.stay.iter().find_map(|p| Some((p, hold(p)?)));
        let packed = if real.is_none() { g.stay.iter().filter(|p| is_virtual(p)).find_map(|p| crate::archive::virtual_parts(p)).and_then(|(a, i)| crate::archive::read_bytes(&a, &i).ok()) } else { None };
        let sure = |f: &DupFile| -> bool {
            if real.is_none() && packed.is_none() {
                return false;
            }
            let Some(mut b) = hold(&f.path) else { return false };
            if !content {
                return b.metadata().is_ok_and(|m| m.len() == f.size && m.modified().ok() == f.mtime);
            }
            match (&real, &packed) {
                // a handle of its own: every file is compared from the beginning
                (Some((p, _)), _) => std::fs::File::open(p).is_ok_and(|mut a| same_bytes(&mut a, &mut b)),
                (None, Some(v)) => same_bytes(&mut v.as_slice(), &mut b),
                _ => false,
            }
        };
        let (go, stay): (Vec<DupFile>, Vec<DupFile>) = g.go.into_iter().partition(sure);
        out.left.extend(stay.into_iter().map(|f| f.path));
        let go: Vec<PathBuf> = go.into_iter().map(|f| f.path).collect();
        if go.is_empty() {
            continue;
        }
        out.away |= go.iter().any(|p| crate::win::no_way_back(p).is_some());
        if let Err(e) = crate::win::bin_or_away_quietly(&go) {
            out.err.get_or_insert(e);
        }
        let gone: Vec<PathBuf> = go.into_iter().filter(|p| !p.exists()).collect();
        out.n += gone.len();
        binned.extend(gone);
    }
    let there = crate::recycle::deleted_since(since);
    let (back, lost): (Vec<PathBuf>, Vec<PathBuf>) = binned.into_iter().partition(|p| there.iter().any(|i| i.orig == *p));
    let mut steps = Vec::new();
    if !back.is_empty() {
        steps.push(crate::jobs::Undo::Restore(back, since));
    }
    if !lost.is_empty() {
        steps.push(crate::jobs::Undo::Gone(lost));
    }
    out.undo = if steps.len() > 1 { Some(crate::jobs::Undo::Steps(steps)) } else { steps.pop() };
    out
}

// ---------------------------------------------------------------- window

pub enum DupOut {
    Close,
    Reveal(PathBuf),
    /// Deleted: the text for the status bar and the log, how to take it back.
    Deleted(String, Option<crate::jobs::Undo>),
}

#[derive(Clone, Copy)]
enum Keep {
    Oldest,
    Newest,
    ShortestPath,
}

pub struct DupWin {
    root: String,
    opts: Opts,
    min_kb: String,
    groups: Vec<Group>,
    scanned: bool,
    job: Option<Arc<Shared>>,
    exec: Option<Arc<Mutex<Option<Gone>>>>,
    /// “Ask before moving to the Recycle Bin” of the settings; set before every frame.
    pub confirm: bool,
    /// The marked files the question is open for.
    ask: Option<Vec<PathBuf>>,
}

/// The width of the window: the same before and after a search, so that it does not jump.
const WIDTH: f32 = 720.0;

impl DupWin {
    pub fn new(root: PathBuf, hidden: bool) -> Self {
        DupWin {
            root: root.to_string_lossy().into_owned(),
            opts: Opts { root, recursive: true, hidden, min_size: 1, method: Method::Content, precision_mb: 0, archives: false },
            min_kb: "0".into(),
            groups: Vec::new(),
            scanned: false,
            job: None,
            exec: None,
            confirm: false,
            ask: None,
        }
    }

    fn start(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let root = PathBuf::from(crate::win::expand_env(self.root.trim().trim_matches('"')));
        if !root.is_dir() {
            return Err(crate::i18n::t("Теку не знайдено").into());
        }
        let kb: f64 = self.min_kb.trim().replace(',', ".").parse().map_err(|_| crate::i18n::t("Мінімальний розмір має бути числом").to_string())?;
        self.opts.root = root;
        self.opts.min_size = ((kb * 1024.0) as u64).max(1);
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        let sh = Arc::new(Shared::default());
        let (s2, o, c) = (sh.clone(), self.opts.clone(), ctx.clone());
        std::thread::spawn(move || {
            let g = scan(&o, &s2);
            save_cache();
            *s2.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(g);
            s2.done.store(true, Ordering::Relaxed);
            c.request_repaint();
        });
        self.job = Some(sh);
        self.groups.clear();
        self.scanned = false;
        Ok(())
    }

    fn poll(&mut self) -> Option<DupOut> {
        if let Some(j) = &self.job {
            if j.done.load(Ordering::Relaxed) {
                if let Some(g) = j.result.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    if !j.cancel.load(Ordering::Relaxed) {
                        self.groups = g;
                        self.scanned = true;
                    }
                }
                self.job = None;
            }
        }
        let finished = self.exec.as_ref().and_then(|e| e.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some(r) = finished {
            self.exec = None;
            // remove from the list what is no longer on disk
            // … and what is no longer a duplicate
            for g in &mut self.groups {
                g.files.retain(|f| (is_virtual(&f.path) && crate::archive::virtual_parts(&f.path).is_some()) || f.path.exists() && !r.left.contains(&f.path));
            }
            self.groups.retain(|g| g.files.len() > 1);
            let what = plural(r.n, crate::i18n::t("дублікат"), crate::i18n::t("дублікати"), crate::i18n::t("дублікатів"));
            let mut text = if r.away { crate::tr!("Видалено назавжди {}", what) } else { crate::tr!("У Кошик переміщено {}", what) };
            if !r.left.is_empty() {
                text += &format!("\n{}", crate::tr!("Не видалено, бо файл змінився, зайнятий або іншої копії вже немає: {}", crate::app::what_of(&r.left)));
            }
            if let Some(e) = r.err {
                text += &format!("\n{e}");
            }
            return Some(DupOut::Deleted(text, r.undo));
        }
        None
    }

    fn auto_mark(&mut self, keep: Keep) {
        for g in &mut self.groups {
            let k = match keep {
                Keep::Oldest => (0..g.files.len()).min_by_key(|&i| g.files[i].mtime),
                Keep::Newest => (0..g.files.len()).max_by_key(|&i| g.files[i].mtime),
                Keep::ShortestPath => (0..g.files.len()).min_by_key(|&i| g.files[i].path.as_os_str().len()),
            }
            .unwrap_or(0);
            for (i, f) in g.files.iter_mut().enumerate() {
                f.marked = i != k;
            }
        }
    }

    fn marked(&self) -> (Vec<PathBuf>, u64, bool) {
        let mut v = Vec::new();
        let mut size = 0;
        let mut all_in_group = false;
        for g in &self.groups {
            let m: Vec<&DupFile> = g.files.iter().filter(|f| f.marked && !is_virtual(&f.path)).collect();
            all_in_group |= m.len() == g.files.len();
            size += m.iter().map(|f| f.size).sum::<u64>();
            v.extend(m.into_iter().map(|f| f.path.clone()));
        }
        (v, size, all_in_group)
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<DupOut> {
        let mut out = self.poll();
        let mut open = true;
        let busy = self.job.is_some() || self.exec.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        let mut err: Option<String> = None;
        egui::Window::new(crate::i18n::t("Пошук дублікатів")).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| { crate::app::wide(ui, WIDTH, |ui| {
            crate::app::dialog_style(ui);
            // the conditions one under another: in one row they made the window 980 points wide and 260 high
            ui.set_width(WIDTH);
            let mut find = false;
            egui::Grid::new("dup-conditions").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(crate::i18n::t("Де шукати:"));
                let w = WIDTH - (ui.cursor().left() - ui.max_rect().left());
                let r = crate::settings::look::path_field(ui, &mut self.root, w, "", true);
                find |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.checkbox(&mut self.opts.recursive, crate::i18n::t("У підтеках"));
                    ui.checkbox(&mut self.opts.hidden, crate::i18n::t("Приховані"));
                    ui.checkbox(&mut self.opts.archives, crate::i18n::t("В архівах")).on_hover_text(crate::i18n::t("Файли всередині ZIP, 7z, RAR… теж порівнюються (їх не можна видалити звідси — лише показати)"));
                });
                ui.end_row();
                ui.label(crate::i18n::t("Однакові за:"));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.radio_value(&mut self.opts.method, Method::Content, crate::i18n::t("вмістом")).on_hover_text(crate::i18n::t("Найточніше: розмір, потім хеш вмісту"));
                    ui.radio_value(&mut self.opts.method, Method::NameSize, crate::i18n::t("назвою й розміром"));
                    ui.radio_value(&mut self.opts.method, Method::Name, crate::i18n::t("назвою"));
                    if self.opts.method == Method::Content {
                        let cur = PRECISIONS.iter().find(|p| p.0 == self.opts.precision_mb).map_or(crate::i18n::t("увесь файл"), |p| p.1.t());
                        egui::ComboBox::from_id_salt("dup-prec").selected_text(cur).show_ui(ui, |ui| {
                            for (v, n) in PRECISIONS {
                                ui.selectable_value(&mut self.opts.precision_mb, v, n.t());
                            }
                        })
                        .response
                        .on_hover_text(crate::i18n::t("Точність: MD5 усього файлу або лише початку (швидше для великих відео й образів, але менш точно). Хеші запам'ятовуються — повторний пошук швидший."));
                    }
                });
                ui.end_row();
                ui.label(crate::i18n::t("Не менше:"));
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.min_kb).desired_width(60.0));
                    ui.label(crate::i18n::t("КБ"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (fill, color) = crate::theme::main_colors();
                        let b = crate::menuicons::gbutton_c(ui, k!("🔍 Шукати"), Some(color));
                        let b = b.fill(fill).min_size(egui::vec2(120.0, 28.0));
                        find |= ui.add_enabled(!busy, b).clicked();
                    });
                });
                ui.end_row();
            });
            if find && !busy {
                if let Err(e) = self.start(ctx) {
                    err = Some(e);
                }
            }
            ui.separator();
            if let Some(j) = &self.job {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    if j.phase.load(Ordering::Relaxed) == 0 {
                        ui.label(crate::tr!("Збираю файли… {}", j.files.load(Ordering::Relaxed)));
                    } else {
                        ui.label(crate::tr!("Порівнюю вміст… {} з {}", j.checked.load(Ordering::Relaxed), j.to_check.load(Ordering::Relaxed)));
                    }
                    if crate::menuicons::gbtn(ui, k!("⏹ Зупинити")).clicked() {
                        j.cancel.store(true, Ordering::Relaxed);
                    }
                });
            } else if self.scanned && self.groups.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(crate::i18n::t("Дублікатів не знайдено")).size(16.0)));
                ui.add_space(16.0);
            } else if !self.scanned {
                ui.add_space(8.0);
                ui.weak(crate::i18n::t("Виберіть умови й натисніть «Шукати»."));
                ui.add_space(8.0);
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::i18n::t("Позначити все, крім:"));
                    if ui.button(crate::i18n::t("найстарішого")).clicked() {
                        self.auto_mark(Keep::Oldest);
                    }
                    if ui.button(crate::i18n::t("найновішого")).clicked() {
                        self.auto_mark(Keep::Newest);
                    }
                    if ui.button(crate::i18n::t("з найкоротшим шляхом")).clicked() {
                        self.auto_mark(Keep::ShortestPath);
                    }
                    if ui.button(crate::i18n::t("Зняти позначки")).clicked() {
                        for g in &mut self.groups {
                            g.files.iter_mut().for_each(|f| f.marked = false);
                        }
                    }
                });
                if let Some(p) = ui.scope(|ui| { crate::app::close_lines(ui); self.table(ui) }).inner {
                    out = Some(DupOut::Reveal(p));
                }
            }
            ui.separator();
            let (marked, msize, all_in_group) = self.marked();
            if all_in_group {
                crate::menuicons::glabel(ui, k!("⚠ у якійсь групі позначено всі файли"), Some(crate::theme::pal().status), |t| RichText::new(t));
            }
            ui.horizontal(|ui| {
                if self.scanned {
                    let wasted: u64 = self.groups.iter().map(Group::wasted).sum();
                    let files: usize = self.groups.iter().map(|g| g.files.len()).sum();
                    ui.label(crate::tr!("Груп: {} · файлів: {} · можна звільнити: {}", self.groups.len(), files, fmt_size(wasted)));
                }
                if let Some(e) = &err {
                    ui.colored_label(crate::theme::pal().error, e);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(crate::i18n::t("Закрити")).clicked() {
                        out = Some(DupOut::Close);
                    }
                    if self.exec.is_some() {
                        ui.add(egui::Spinner::new());
                    } else {
                        let txt = crate::tr!("🗑 Позначені в Кошик ({}, {})", marked.len(), fmt_size(msize));
                        let r = ui.add_enabled(!marked.is_empty() && !all_in_group && !busy, crate::menuicons::gbutton(ui, crate::menuicons::raw(txt.clone())));
                        if r.clicked() {
                            // by the name alone they may be quite different files: always asked
                            if self.confirm || self.opts.method != Method::Content || !crate::win::lost_of(&marked).is_empty() {
                                self.ask = Some(marked);
                            } else {
                                self.recycle(ctx, marked);
                            }
                        }
                    }
                });
            });
}) });
        if let Some(v) = self.ask.take() {
            match crate::app::ask_recycle(ctx, "dupes-recycle", &v, if self.opts.method == Method::Content { "" } else { crate::i18n::t("Порівняно лише за назвою: вміст цих файлів може відрізнятися.") }) {
                Some(true) => self.recycle(ctx, v),
                Some(false) => {}
                None => self.ask = Some(v),
            }
        }
        if !open {
            out = Some(DupOut::Close);
        }
        out
    }

    /// Escape must not close it now: it works or asks.
    pub fn works(&self) -> bool {
        self.exec.is_some() || self.ask.is_some()
    }

    fn recycle(&mut self, ctx: &egui::Context, marked: Vec<PathBuf>) {
        let slot: Arc<Mutex<Option<Gone>>> = Arc::default();
        let (s2, c) = (slot.clone(), ctx.clone());
        let gone: std::collections::HashSet<PathBuf> = marked.into_iter().collect();
        let groups: Vec<Going> = self
            .groups
            .iter()
            .map(|g| {
                let (go, stay): (Vec<DupFile>, Vec<DupFile>) = g.files.iter().cloned().partition(|f| gone.contains(&f.path));
                Going { stay: stay.into_iter().map(|f| f.path).collect(), go }
            })
            .filter(|g| !g.go.is_empty())
            .collect();
        let content = self.opts.method == Method::Content;
        std::thread::spawn(move || {
            crate::win::com_init();
            *s2.lock().unwrap_or_else(|e| e.into_inner()) = Some(remove(groups, content));
            c.request_repaint();
        });
        self.exec = Some(slot);
    }

    /// The table of groups; returns a path if “Open the folder with the file” was asked for.
    fn table(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut rows: Vec<(usize, Option<usize>)> = Vec::new();
        for (gi, g) in self.groups.iter().enumerate() {
            rows.push((gi, None));
            rows.extend((0..g.files.len()).map(|fi| (gi, Some(fi))));
        }
        let mut reveal = None;
        let root = self.opts.root.clone();
        // all the rest of the window takes about 370 points
        let high = (ui.ctx().content_rect().height() - 370.0).clamp(120.0, 400.0);
        TableBuilder::new(ui)
            .striped(false)
            .resizable(true)
            .auto_shrink([false; 2])
            .max_scroll_height(high)
            .min_scrolled_height(high)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(30.0))
            .column(Column::initial(WIDTH - 30.0 - 90.0 - 170.0).at_least(200.0).clip(true))
            .column(Column::initial(90.0))
            .column(Column::remainder().at_least(110.0))
            .header(22.0, |mut h| {
                for t in ["", crate::i18n::t("Файл"), crate::i18n::t("Розмір"), crate::i18n::t("Змінено")] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).color(crate::theme::pal().dim));
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, rows.len(), |mut row| {
                    let (gi, fi) = rows[row.index()];
                    match fi {
                        None => {
                            let g = &self.groups[gi];
                            row.col(|_| {});
                            row.col(|ui| {
                                ui.label(
                                    RichText::new(crate::tr!("Група {} · {} × {} · зайве {}", gi + 1, g.files.len(), fmt_size(g.files[0].size), fmt_size(g.wasted())))
                                    .color(crate::app::accent())
                                    .strong(),
                                );
                            });
                            row.col(|_| {});
                            row.col(|_| {});
                        }
                        Some(fi) => {
                            let f = &mut self.groups[gi].files[fi];
                            row.col(|ui| {
                                ui.checkbox(&mut f.marked, "");
                            });
                            row.col(|ui| {
                                let shown = f.path.strip_prefix(&root).map(|p| format!(".\\{}", p.display())).unwrap_or_else(|_| f.path.display().to_string());
                                let c = if f.marked { crate::theme::pal().error } else { ui.visuals().text_color() };
                                let r = ui.add(egui::Label::new(RichText::new(shown).color(c)).truncate().sense(egui::Sense::click()));
                                if r.double_clicked() {
                                    let _ = crate::win::open(&f.path);
                                }
                                r.context_menu(|ui| {
                                    if ui.button(crate::i18n::t("Відкрити")).clicked() {
                                        let _ = crate::win::open(&f.path);
                                        ui.close();
                                    }
                                    if ui.button(crate::i18n::t("Відкрити теку з файлом")).clicked() {
                                        reveal = Some(f.path.clone());
                                        ui.close();
                                    }
                                    if ui.button(crate::i18n::t("Властивості")).clicked() {
                                        crate::win::properties(&f.path);
                                        ui.close();
                                    }
                                });
                            });
                            row.col(|ui| {
                                ui.label(fmt_size(f.size));
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(fmt_time(f.mtime)).color(crate::theme::pal().dim));
                            });
                        }
                    }
                });
            });
        reveal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_duplicates() {
        let base = std::env::temp_dir().join(format!("teka-dupes-{}", std::process::id()));
        std::fs::create_dir_all(base.join("a")).unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut big2 = big.clone();
        *big2.last_mut().unwrap() ^= 1; // the same size and beginning, a different end
        std::fs::write(base.join("x.bin"), &big).unwrap();
        std::fs::write(base.join("a").join("копія.bin"), &big).unwrap();
        std::fs::write(base.join("a").join("майже.bin"), &big2).unwrap();
        std::fs::write(base.join("t1.txt"), "привіт").unwrap();
        std::fs::write(base.join("a").join("t1.txt"), "інше!!").unwrap();
        let sh = Shared::default();
        let mut o = Opts { root: base.clone(), recursive: true, hidden: false, min_size: 1, method: Method::Content, precision_mb: 0, archives: false };
        let g = scan(&o, &sh);
        assert_eq!(g.len(), 1, "{g:?}");
        let names: Vec<String> = g[0].files.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["копія.bin", "x.bin"]);
        assert_eq!(g[0].wasted(), 200_000);
        o.method = Method::Name;
        let g = scan(&o, &sh);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].files.len(), 2);
        o.method = Method::NameSize;
        o.min_size = 1024;
        assert!(scan(&o, &sh).is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Right before the deletion everything is read again: a changed file, one that differs only at its end, and the last copy
    /// stay. (In tests the bin is not used: `remove` deletes nothing there.)
    #[test]
    fn only_real_duplicates_go() {
        let d = std::env::temp_dir().join(format!("teka-dupes-sure-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = |n: &str, s: &[u8]| {
            let p = d.join(n);
            std::fs::write(&p, s).unwrap();
            let m = std::fs::metadata(&p).unwrap();
            DupFile { path: p, size: m.len(), mtime: m.modified().ok(), marked: true }
        };
        let long = vec![7u8; 3_000_000];
        let mut end = long.clone();
        end[2_999_999] = 8;
        let (keep, same, other) = (file("keep", &long), file("same", &long), file("end", &end));
        let mut a = std::fs::File::open(&keep.path).unwrap();
        assert!(same_bytes(&mut a, &mut std::fs::File::open(&same.path).unwrap()));
        assert!(!same_bytes(&mut std::fs::File::open(&keep.path).unwrap(), &mut std::fs::File::open(&other.path).unwrap()));
        assert!(!same_bytes(&mut &long[..10], &mut &long[..11]));
        // a file that differs, and a group whose other copy has gone
        let r = remove(vec![Going { stay: vec![keep.path.clone()], go: vec![other.clone()] }, Going { stay: vec![d.join("no such")], go: vec![same.clone()] }], true);
        assert_eq!((r.n, r.left.len()), (0, 2));
        assert!(other.path.exists() && same.path.exists());
        // by the name: changed since the search
        std::fs::write(&same.path, "new").unwrap();
        assert_eq!(remove(vec![Going { stay: vec![keep.path.clone()], go: vec![same.clone()] }], false).left, [same.path.clone()]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn duplicates_in_archives() {
        let base = std::env::temp_dir().join(format!("teka-dupes-arc-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 249) as u8).collect();
        std::fs::write(base.join("фото.bin"), &data).unwrap();
        {
            let f = std::fs::File::create(base.join("архів.zip")).unwrap();
            let mut z = zip::ZipWriter::new(f);
            z.start_file("всередині/фото-копія.bin", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, &data).unwrap();
            z.finish().unwrap();
        }
        let sh = Shared::default();
        let mut o = Opts { root: base.clone(), recursive: true, hidden: false, min_size: 1, method: Method::Content, precision_mb: 0, archives: false };
        assert!(scan(&o, &sh).is_empty());
        o.archives = true;
        let g = scan(&o, &sh);
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].files.len(), 2);
        assert!(g[0].files.iter().any(|f| f.path.ends_with("архів.zip\\всередині\\фото-копія.bin")));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn md5_cache_text_roundtrip() {
        let line = format!("123\t1700000000\t-\t{}\tC:\\Тека\\файл.bin\n", hex(&[0xde, 0xad, 0x01]));
        let m = parse_cache(&line);
        let k = (PathBuf::from("C:\\Тека\\файл.bin"), 123, Some(1_700_000_000), None);
        assert_eq!(m.get(&k), Some(&vec![0xde, 0xad, 0x01]));
        assert!(parse_cache("зламаний рядок").is_empty());
    }
}
