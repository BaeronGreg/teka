//! Власний індекс файлів для миттєвого пошуку за назвою (вмикається в налаштуваннях, типово вимкнено).
//! У пам'яті — назви всіх файлів і тек вибраних дисків (`Vol`): запис = батько + назва + прапорці.
//! Будується фоновим обходом, зберігається в `teka-index.dat` поруч з exe, оновлюється стеженням
//! за змінами (notify). Пошук бере з індексу лише кандидатів за назвою (`candidates`), решту умов
//! і саму наявність файлу перевіряє `search.rs` — застарілий запис не дає хибного результату.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::RwLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::Watcher;

use crate::model::{ATTR_DIRECTORY, ATTR_HIDDEN, ATTR_SYSTEM};

const NONE: u32 = u32::MAX;
const F_DIR: u8 = 1;
const F_HID: u8 = 2;
const F_DEAD: u8 = 4;
const REPARSE: u32 = 0x400;
/// Теки в корені диска, які не індексуються.
const SKIP_TOP: [&str; 2] = ["$recycle.bin", "system volume information"];
const MAGIC: &[u8; 8] = b"TEKAIDX1";
/// Найбільше нових елементів з однієї події (перенесена велика тека) — далі повний обхід диска.
const MAX_SUBTREE: usize = 200_000;

#[derive(Clone, Copy)]
struct Rec {
    parent: u32,
    off: u32,
    len: u16,
    flags: u8,
}

/// Індекс однієї теки-кореня (зазвичай диска). Батько завжди має менший номер, ніж його вміст.
struct Vol {
    root: PathBuf,
    /// Корінь без «\» у кінці («C:», «E:\Claude»).
    root_s: String,
    recs: Vec<Rec>,
    names: Vec<u8>,
    /// хеш (батько, назва малими) → номер запису
    map: HashMap<u64, u32>,
    built: u64,
    live: usize,
}

fn hkey(parent: u32, name: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parent.hash(&mut h);
    name.to_lowercase().hash(&mut h);
    h.finish()
}

fn same_name(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn flags_of(attrs: u32) -> u8 {
    let mut f = 0;
    if attrs & ATTR_DIRECTORY != 0 {
        f |= F_DIR;
    }
    if attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
        f |= F_HID;
    }
    f
}

impl Vol {
    fn new(root: &Path) -> Vol {
        Vol { root: root.to_path_buf(), root_s: root.to_string_lossy().trim_end_matches('\\').to_string(), recs: Vec::new(), names: Vec::new(), map: HashMap::new(), built: 0, live: 0 }
    }

    fn name(&self, i: u32) -> &str {
        let r = &self.recs[i as usize];
        std::str::from_utf8(&self.names[r.off as usize..r.off as usize + r.len as usize]).unwrap_or("")
    }

    /// Частина шляху після кореня («» — сам корінь); None — шлях не в цьому корені.
    fn rel<'a>(&self, path: &'a str) -> Option<&'a str> {
        let p = path.trim_end_matches('\\');
        let head = p.get(..self.root_s.len())?;
        if !same_name(head, &self.root_s) {
            return None;
        }
        let rest = &p[self.root_s.len()..];
        if rest.is_empty() {
            Some("")
        } else {
            rest.strip_prefix('\\')
        }
    }

    fn child(&self, parent: u32, name: &str) -> Option<u32> {
        let i = *self.map.get(&hkey(parent, name))?;
        let r = self.recs.get(i as usize)?;
        (r.parent == parent && same_name(self.name(i), name)).then_some(i)
    }

    /// Додати запис. Повертає номер і чи він новий. None — індекс переповнено.
    /// Видалений запис не оживає — створюється новий: інакше разом з текою «повернувся» б її старий вміст.
    fn add(&mut self, parent: u32, name: &str, flags: u8) -> Option<(u32, bool)> {
        if let Some(i) = self.child(parent, name) {
            let r = &mut self.recs[i as usize];
            if r.flags & F_DEAD == 0 {
                r.flags = flags;
                return Some((i, false));
            }
        }
        if name.is_empty() || name.len() > u16::MAX as usize || self.recs.len() >= (NONE - 1) as usize || self.names.len() + name.len() > u32::MAX as usize {
            return None;
        }
        let i = self.recs.len() as u32;
        self.recs.push(Rec { parent, off: self.names.len() as u32, len: name.len() as u16, flags });
        self.names.extend_from_slice(name.as_bytes());
        self.map.insert(hkey(parent, name), i);
        self.live += 1;
        Some((i, true))
    }

    /// Запис за відносним шляхом (NONE — корінь); None — немає такого (або видалений).
    fn resolve(&self, rel: &str) -> Option<u32> {
        let mut cur = NONE;
        for part in rel.split('\\').filter(|p| !p.is_empty()) {
            cur = self.child(cur, part)?;
            if self.recs[cur as usize].flags & F_DEAD != 0 {
                return None;
            }
        }
        Some(cur)
    }

    fn path_of(&self, i: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut cur = i;
        while cur != NONE {
            parts.push(cur);
            cur = self.recs[cur as usize].parent;
        }
        let mut s = self.root_s.clone();
        for p in parts.into_iter().rev() {
            s.push('\\');
            s.push_str(self.name(p));
        }
        PathBuf::from(s)
    }

    /// Додати елемент за повним шляхом (відсутні теки на шляху створюються як звичайні теки).
    fn add_path(&mut self, path: &Path, flags: u8) -> bool {
        let s = path.to_string_lossy();
        let Some(rel) = self.rel(&s) else { return false };
        let parts: Vec<&str> = rel.split('\\').filter(|p| !p.is_empty()).collect();
        let Some((last, dirs)) = parts.split_last() else { return false };
        if SKIP_TOP.contains(&parts[0].to_lowercase().as_str()) {
            return false;
        }
        let mut cur = NONE;
        for d in dirs {
            cur = match self.child(cur, d) {
                Some(i) if self.recs[i as usize].flags & F_DEAD == 0 => i,
                _ => match self.add(cur, d, F_DIR) {
                    Some((i, _)) => i,
                    None => return false,
                },
            };
        }
        self.add(cur, last, flags).is_some()
    }

    fn del_path(&mut self, path: &Path) -> bool {
        let s = path.to_string_lossy();
        let Some(rel) = self.rel(&s) else { return false };
        match self.resolve(rel) {
            Some(i) if i != NONE => {
                self.recs[i as usize].flags |= F_DEAD;
                self.live = self.live.saturating_sub(1);
                true
            }
            _ => false,
        }
    }
}

/// Обійти теку `start` (її запис — `parent`) і додати все знайдене. false — перервано.
fn scan_into(vol: &mut Vol, parent: u32, start: PathBuf, abort: &dyn Fn() -> bool) -> bool {
    let mut queue: VecDeque<(u32, PathBuf)> = VecDeque::new();
    queue.push_back((parent, start));
    while let Some((p, dir)) = queue.pop_front() {
        if abort() {
            return false;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let a = md.file_attributes();
            let name = e.file_name().to_string_lossy().into_owned();
            if p == NONE && SKIP_TOP.contains(&name.to_lowercase().as_str()) {
                continue;
            }
            let Some((i, _)) = vol.add(p, &name, flags_of(a)) else { return true };
            SCANNED.fetch_add(1, Ordering::Relaxed);
            if a & ATTR_DIRECTORY != 0 && a & REPARSE == 0 {
                queue.push_back((i, e.path()));
            }
        }
    }
    true
}

fn build(root: &Path, abort: &dyn Fn() -> bool) -> Option<Vol> {
    let mut v = Vol::new(root);
    if !scan_into(&mut v, NONE, root.to_path_buf(), abort) {
        return None;
    }
    v.built = now_secs();
    Some(v)
}

/// Корінь індексу, що покриває шлях (найдовший).
fn covering<'a>(vols: &'a [Vol], path: &str) -> Option<(&'a Vol, u32)> {
    let mut best: Option<(&Vol, u32)> = None;
    for v in vols {
        if let Some(rel) = v.rel(path) {
            if let Some(base) = v.resolve(rel) {
                if best.is_none_or(|(b, _)| v.root_s.len() > b.root_s.len()) {
                    best = Some((v, base));
                }
            }
        }
    }
    best
}

/// Кандидати з індексу: елементи під `root`, для яких `pred(назва, це_тека)` істинне.
/// Вміст прихованих тек пропускається, якщо `hidden` хибне (як у звичайному пошуку).
fn candidates_in(vols: &[Vol], root: &Path, recursive: bool, hidden: bool, cancel: &AtomicBool, pred: &mut dyn FnMut(&str, bool) -> bool) -> Option<Vec<PathBuf>> {
    let s = root.to_string_lossy();
    let (v, base) = covering(vols, &s)?;
    let n = v.recs.len();
    // 0 — поза текою пошуку, 1 — видимий, 2 — у прихованій теці або прихований сам
    let mut st = vec![0u8; n];
    let mut hits = Vec::new();
    for i in 0..n {
        let r = v.recs[i];
        if r.flags & F_DEAD != 0 {
            continue;
        }
        let up = if r.parent == base {
            1
        } else if r.parent == NONE {
            0
        } else {
            st[r.parent as usize]
        };
        if up == 0 {
            continue;
        }
        let me = if up == 2 || r.flags & F_HID != 0 { 2 } else { 1 };
        st[i] = me;
        if me == 2 && !hidden || !recursive && r.parent != base {
            continue;
        }
        if pred(v.name(i as u32), r.flags & F_DIR != 0) {
            hits.push(i as u32);
        }
        if i % 8192 == 0 && cancel.load(Ordering::Relaxed) {
            break;
        }
    }
    Some(hits.into_iter().map(|i| v.path_of(i)).collect())
}

enum Op {
    Add(PathBuf, u8),
    Del(PathBuf),
}

fn apply_ops(vols: &mut [Vol], ops: &[Op]) {
    for op in ops {
        let p = match op {
            Op::Add(p, _) | Op::Del(p) => p,
        };
        let s = p.to_string_lossy();
        // найдовший корінь, що містить шлях
        let Some(v) = vols.iter_mut().filter(|v| v.rel(&s).is_some()).max_by_key(|v| v.root_s.len()) else { continue };
        match op {
            Op::Add(p, f) => {
                v.add_path(p, *f);
            }
            Op::Del(p) => {
                v.del_path(p);
            }
        }
    }
}

/// Операції для нового шляху: сам елемент і (для теки) її вміст. true у другому значенні — тека завелика.
fn ops_for_new(path: &Path, out: &mut Vec<Op>) -> bool {
    let Ok(md) = std::fs::symlink_metadata(path) else { return false };
    let a = md.file_attributes();
    out.push(Op::Add(path.to_path_buf(), flags_of(a)));
    if a & ATTR_DIRECTORY == 0 || a & REPARSE != 0 {
        return false;
    }
    let start = out.len();
    let mut queue = VecDeque::from([path.to_path_buf()]);
    while let Some(d) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let a = md.file_attributes();
            out.push(Op::Add(e.path(), flags_of(a)));
            if a & ATTR_DIRECTORY != 0 && a & REPARSE == 0 {
                queue.push_back(e.path());
            }
        }
        if out.len() - start > MAX_SUBTREE {
            return true;
        }
    }
    false
}

fn encode(vols: &[Vol]) -> Vec<u8> {
    let mut b = Vec::with_capacity(16 + vols.iter().map(|v| v.recs.len() * 11 + v.names.len() + 64).sum::<usize>());
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(vols.len() as u32).to_le_bytes());
    for v in vols {
        let root = v.root.to_string_lossy();
        b.extend_from_slice(&(root.len() as u32).to_le_bytes());
        b.extend_from_slice(root.as_bytes());
        b.extend_from_slice(&v.built.to_le_bytes());
        b.extend_from_slice(&(v.recs.len() as u32).to_le_bytes());
        b.extend_from_slice(&(v.names.len() as u32).to_le_bytes());
        for r in &v.recs {
            b.extend_from_slice(&r.parent.to_le_bytes());
            b.extend_from_slice(&r.off.to_le_bytes());
            b.extend_from_slice(&r.len.to_le_bytes());
            b.push(r.flags);
        }
        b.extend_from_slice(&v.names);
    }
    b
}

fn decode(b: &[u8]) -> Option<Vec<Vol>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        if b.len() < n {
            return None;
        }
        let (a, rest) = b.split_at(n);
        *b = rest;
        Some(a)
    }
    fn u32_of(b: &mut &[u8]) -> Option<u32> {
        take(b, 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    }
    let mut b = b;
    if take(&mut b, 8)? != MAGIC {
        return None;
    }
    let count = u32_of(&mut b)?;
    let mut vols = Vec::new();
    for _ in 0..count {
        let rl = u32_of(&mut b)? as usize;
        let root = std::str::from_utf8(take(&mut b, rl)?).ok()?;
        let mut v = Vol::new(Path::new(root));
        v.built = u64::from_le_bytes(take(&mut b, 8)?.try_into().ok()?);
        let n = u32_of(&mut b)? as usize;
        let nl = u32_of(&mut b)? as usize;
        let recs = take(&mut b, n.checked_mul(11)?)?;
        v.names = take(&mut b, nl)?.to_vec();
        v.recs.reserve(n);
        v.map.reserve(n);
        for (i, c) in recs.chunks_exact(11).enumerate() {
            let r = Rec { parent: u32::from_le_bytes([c[0], c[1], c[2], c[3]]), off: u32::from_le_bytes([c[4], c[5], c[6], c[7]]), len: u16::from_le_bytes([c[8], c[9]]), flags: c[10] };
            if r.parent != NONE && r.parent as usize >= i {
                return None;
            }
            let name = std::str::from_utf8(v.names.get(r.off as usize..r.off as usize + r.len as usize)?).ok()?;
            if name.is_empty() {
                return None;
            }
            v.map.insert(hkey(r.parent, name), i as u32);
            if r.flags & F_DEAD == 0 {
                v.live += 1;
            }
            v.recs.push(r);
        }
        vols.push(v);
    }
    Some(vols)
}

// ───────────── спільний стан і фоновий потік ─────────────

enum Msg {
    Fs(notify::Event),
    Rescan,
    Stop,
}

struct State {
    vols: Vec<Vol>,
    tx: Option<Sender<Msg>>,
    file: Option<PathBuf>,
    scanning: Option<String>,
}

static STATE: RwLock<State> = RwLock::new(State { vols: Vec::new(), tx: None, file: None, scanning: None });
/// Покоління налаштувань: потік старого покоління завершується.
static GEN: AtomicU64 = AtomicU64::new(0);
static SCANNED: AtomicU64 = AtomicU64::new(0);

/// Стан індексу для показу в налаштуваннях і панелі пошуку.
pub struct Status {
    pub on: bool,
    /// (корінь, кількість елементів, час побудови — секунди Unix)
    pub vols: Vec<(String, usize, u64)>,
    /// Що зараз обходиться й скільки вже знайдено.
    pub scanning: Option<(String, u64)>,
    pub file_size: u64,
}

pub fn status() -> Status {
    let st = STATE.read().unwrap();
    Status {
        on: st.tx.is_some(),
        vols: st.vols.iter().map(|v| (v.root.display().to_string(), v.live, v.built)).collect(),
        scanning: st.scanning.clone().map(|s| (s, SCANNED.load(Ordering::Relaxed))),
        file_size: st.file.as_ref().and_then(|f| std::fs::metadata(f).ok()).map_or(0, |m| m.len()),
    }
}

pub fn enabled() -> bool {
    STATE.read().unwrap().tx.is_some()
}

/// Кандидати з індексу; None — тека не в індексі (ще не збудовано або інший диск): шукати обходом.
pub fn candidates(root: &Path, recursive: bool, hidden: bool, cancel: &AtomicBool, pred: &mut dyn FnMut(&str, bool) -> bool) -> Option<Vec<PathBuf>> {
    let st = STATE.read().unwrap();
    candidates_in(&st.vols, root, recursive, hidden, cancel, pred)
}

/// Збудувати індекс заново (кнопка в налаштуваннях).
pub fn rebuild() {
    if let Some(tx) = &STATE.read().unwrap().tx {
        let _ = tx.send(Msg::Rescan);
    }
}

/// Теки, які індексуються: вибрані в налаштуваннях або всі локальні незнімні диски.
pub fn roots_of(chosen: &[String]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = chosen.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    if v.is_empty() {
        v = fixed_drives();
    }
    v
}

pub fn fixed_drives() -> Vec<PathBuf> {
    crate::win::drives_known().into_iter().filter(|d| matches!(d.kind, crate::win::DriveKind::Ssd | crate::win::DriveKind::Hdd)).map(|d| d.root).collect()
}

/// Застосувати налаштування (запуск програми й «Застосувати»): файл індексу — поруч з exe.
pub fn apply_prefs(on: bool, chosen: &[String], refresh: bool) {
    configure(on, roots_of(chosen), refresh, Some(crate::config::path().with_file_name("teka-index.dat")));
}

/// Увімкнути/вимкнути індекс. Вимкнений: пам'ять звільняється, файл індексу видаляється.
pub fn configure(on: bool, roots: Vec<PathBuf>, refresh: bool, file: Option<PathBuf>) {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let mut st = STATE.write().unwrap();
    if let Some(tx) = st.tx.take() {
        let _ = tx.send(Msg::Stop);
    }
    st.vols = Vec::new();
    st.scanning = None;
    st.file = file.clone();
    if !on {
        if let Some(f) = &file {
            let _ = std::fs::remove_file(f);
        }
        return;
    }
    let (tx, rx) = channel();
    st.tx = Some(tx.clone());
    drop(st);
    let _ = std::thread::Builder::new().name("findex".into()).spawn(move || worker(gen, roots, refresh, file, tx, rx));
}

fn same_root(a: &Path, b: &Path) -> bool {
    same_name(a.to_string_lossy().trim_end_matches('\\'), b.to_string_lossy().trim_end_matches('\\'))
}

fn save(file: &Option<PathBuf>) {
    let Some(f) = file else { return };
    let bytes = encode(&STATE.read().unwrap().vols);
    let tmp = f.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, f);
    }
}

fn rescan(gen: u64, root: &Path) {
    SCANNED.store(0, Ordering::Relaxed);
    STATE.write().unwrap().scanning = Some(root.display().to_string());
    let built = build(root, &|| GEN.load(Ordering::Relaxed) != gen);
    let mut st = STATE.write().unwrap();
    if GEN.load(Ordering::Relaxed) != gen {
        return;
    }
    st.scanning = None;
    if let Some(v) = built {
        st.vols.retain(|o| !same_root(&o.root, root));
        st.vols.push(v);
    }
}

fn worker(gen: u64, roots: Vec<PathBuf>, refresh: bool, file: Option<PathBuf>, tx: Sender<Msg>, rx: Receiver<Msg>) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    unsafe { SetThreadPriority(GetCurrentThread(), -2) }; // THREAD_PRIORITY_LOWEST
    let alive = || GEN.load(Ordering::Relaxed) == gen;
    let mut loaded = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| decode(&b)).unwrap_or_default();
    loaded.retain(|v| roots.iter().any(|r| same_root(r, &v.root)));
    let have: Vec<PathBuf> = loaded.iter().map(|v| v.root.clone()).collect();
    {
        let mut st = STATE.write().unwrap();
        if !alive() {
            return;
        }
        st.vols = loaded;
    }
    // стеження починається до обходу: зміни під час обходу чекають у каналі й застосовуються після нього
    let wtx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            use notify::event::{EventKind, ModifyKind};
            let wanted = ev.need_rescan() || matches!(ev.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
            if wanted {
                let _ = wtx.send(Msg::Fs(ev));
            }
        }
    })
    .ok();
    if let Some(w) = &mut watcher {
        for r in &roots {
            let _ = w.watch(r, notify::RecursiveMode::Recursive);
        }
    }
    for r in &roots {
        if !alive() {
            return;
        }
        if refresh || !have.iter().any(|h| same_root(h, r)) {
            rescan(gen, r);
        }
    }
    if alive() {
        save(&file);
    }
    let mut dirty = false;
    let mut last_save = Instant::now();
    let mut last_full = Instant::now();
    let mut overflow = false;
    while alive() {
        let mut full = false;
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Rescan) => full = true,
            Ok(Msg::Fs(ev)) => {
                let mut batch = vec![ev];
                while batch.len() < 2000 {
                    match rx.try_recv() {
                        Ok(Msg::Fs(e)) => batch.push(e),
                        Ok(Msg::Rescan) => full = true,
                        Ok(Msg::Stop) => return,
                        Err(_) => break,
                    }
                }
                let mut ops = Vec::new();
                for ev in &batch {
                    overflow |= ev.need_rescan() || ops_of(ev, &mut ops);
                }
                if !ops.is_empty() && alive() {
                    apply_ops(&mut STATE.write().unwrap().vols, &ops);
                    dirty = true;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // пропущені події (переповнений буфер Windows) — повний обхід, але не частіше ніж раз на 10 хв
        if overflow && last_full.elapsed() > Duration::from_secs(600) {
            full = true;
        }
        if full {
            for r in &roots {
                if alive() {
                    rescan(gen, r);
                }
            }
            overflow = false;
            last_full = Instant::now();
            dirty = true;
            last_save = Instant::now() - Duration::from_secs(3600);
        }
        if dirty && alive() && last_save.elapsed() > Duration::from_secs(600) {
            save(&file);
            dirty = false;
            last_save = Instant::now();
        }
    }
}

/// Подія стеження → операції над індексом. true — тека завелика, потрібен повний обхід.
fn ops_of(ev: &notify::Event, out: &mut Vec<Op>) -> bool {
    use notify::event::{EventKind, ModifyKind, RenameMode};
    let mut big = false;
    match ev.kind {
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            for p in &ev.paths {
                big |= ops_for_new(p, out);
            }
        }
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => out.extend(ev.paths.iter().cloned().map(Op::Del)),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if ev.paths.len() == 2 => {
            out.push(Op::Del(ev.paths[0].clone()));
            big |= ops_for_new(&ev.paths[1], out);
        }
        EventKind::Modify(ModifyKind::Name(_)) => {
            // невідомий бік перейменування: є на диску — додати, немає — прибрати
            for p in &ev.paths {
                if p.symlink_metadata().is_ok() {
                    big |= ops_for_new(p, out);
                } else {
                    out.push(Op::Del(p.clone()));
                }
            }
        }
        _ => {}
    }
    big
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("teka-findex-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Фото\\2024")).unwrap();
        std::fs::create_dir_all(d.join("docs")).unwrap();
        std::fs::write(d.join("Фото\\2024\\Звіт.TXT"), b"1").unwrap();
        std::fs::write(d.join("Фото\\море.jpg"), b"1").unwrap();
        std::fs::write(d.join("docs\\звіт про рік.txt"), b"1").unwrap();
        std::fs::write(d.join("readme.md"), b"1").unwrap();
        d
    }

    fn names(vols: &[Vol], root: &Path, rec: bool, word: &str) -> Vec<String> {
        let no = AtomicBool::new(false);
        let mut v: Vec<String> = candidates_in(vols, root, rec, false, &no, &mut |n, _| n.to_lowercase().contains(word))
            .unwrap()
            .into_iter()
            .map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn build_query_update_save() {
        let d = tree("a");
        let mut vols = vec![build(&d, &|| false).unwrap()];
        assert_eq!(vols[0].live, 7);
        assert_eq!(names(&vols, &d, true, "звіт"), ["docs\\звіт про рік.txt", "Фото\\2024\\Звіт.TXT"]);
        // тека пошуку всередині індексу; без підтек — лише її вміст
        assert_eq!(names(&vols, &d.join("Фото"), true, "звіт"), ["2024\\Звіт.TXT"]);
        assert!(names(&vols, &d.join("Фото"), false, "звіт").is_empty());
        assert_eq!(names(&vols, &d.join("Фото"), false, "море"), ["море.jpg"]);
        // регістр теки пошуку не має значення
        let any = AtomicBool::new(false);
        assert_eq!(candidates_in(&vols, &d.join("фото"), false, false, &any, &mut |n, _| n.contains("море")).unwrap().len(), 1);
        // тека поза індексом і тека, якої в індексі немає
        let no = AtomicBool::new(false);
        assert!(candidates_in(&vols, Path::new("Q:\\немає"), true, false, &no, &mut |_, _| true).is_none());
        assert!(candidates_in(&vols, &d.join("нова"), true, false, &no, &mut |_, _| true).is_none());

        // зміни на диску: новий файл у новій теці, перейменування, видалення теки
        std::fs::create_dir_all(d.join("нова\\глибше")).unwrap();
        std::fs::write(d.join("нова\\глибше\\звіт2.txt"), b"1").unwrap();
        let mut ops = Vec::new();
        assert!(!ops_for_new(&d.join("нова"), &mut ops));
        ops.push(Op::Del(d.join("docs\\звіт про рік.txt")));
        ops.push(Op::Add(d.join("docs\\підсумок.txt"), 0));
        ops.push(Op::Del(d.join("Фото")));
        apply_ops(&mut vols, &ops);
        assert_eq!(names(&vols, &d, true, "звіт"), ["нова\\глибше\\звіт2.txt"]);
        assert_eq!(names(&vols, &d, true, "підсумок"), ["docs\\підсумок.txt"]);
        assert!(names(&vols, &d, true, "море").is_empty());
        // тека повернулася: з нею — лише те, що додано знову, а не її старий вміст
        apply_ops(&mut vols, &[Op::Add(d.join("Фото"), F_DIR), Op::Add(d.join("Фото\\море.jpg"), 0)]);
        assert_eq!(names(&vols, &d, true, "море"), ["Фото\\море.jpg"]);
        assert_eq!(names(&vols, &d, true, "звіт"), ["нова\\глибше\\звіт2.txt"]);

        // збереження й читання
        let back = decode(&encode(&vols)).unwrap();
        assert_eq!(back[0].live, vols[0].live);
        assert_eq!(names(&back, &d, true, "звіт"), ["нова\\глибше\\звіт2.txt"]);
        assert!(decode(b"TEKAIDX1\x01\0\0\0").is_none());
        assert!(decode(b"not an index").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hidden_folders() {
        let d = tree("h");
        let mut v = build(&d, &|| false).unwrap();
        let i = v.resolve("Фото").unwrap();
        v.recs[i as usize].flags |= F_HID;
        let vols = [v];
        let no = AtomicBool::new(false);
        let count = |root: &Path, hidden| candidates_in(&vols, root, true, hidden, &no, &mut |n, _| n.contains("jpg") || n.contains("TXT")).unwrap().len();
        // вміст прихованої теки не видно, поки приховані не показуються
        assert_eq!(count(&d, false), 0);
        assert_eq!(count(&d, true), 2);
        // але якщо шукати просто в прихованій теці — видно (як і під час звичайного обходу)
        assert_eq!(count(&d.join("Фото"), false), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
