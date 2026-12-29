//! File search: the conditions `SearchSpec`, a background search that gives its results in portions. The results are
//! shown in a tab `Loc::Search` or in a collection; the search panel (`findpanel.rs`) sets the conditions. The
//! Everything mode: names come from the index of a running Everything (`everything.rs`), Teka checks the other
//! conditions itself.

use std::collections::VecDeque;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use regex::Regex;

use crate::model::{make_entry, Entry, ATTR_DIRECTORY, ATTR_HIDDEN, ATTR_SYSTEM};
use crate::pane::wild_match;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Any,
    Files,
    Dirs,
}

/// Search conditions. They are kept in `Loc::Search`, so going “Back” to the results starts the search again.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SearchSpec {
    pub root: PathBuf,
    /// Other search folders (besides `root`).
    pub more_roots: Vec<PathBuf>,
    pub recursive: bool,
    /// Name: patterns separated by “;” (`*.jpg;report*`), without `*`/`?` — a substring; or a regular expression.
    pub name: String,
    pub regex: bool,
    /// Name: “;” and spaces separate words, any of them is enough.
    pub any_word: bool,
    /// A name without patterns must match fully (not partly).
    pub exact: bool,
    /// Case of the name.
    pub match_case: bool,
    /// Ignore diacritics (é = e, ї = і) in the name and text.
    pub no_diacritics: bool,
    /// Text inside files (empty — do not search).
    pub content: String,
    pub content_regex: bool,
    pub content_case: bool,
    pub content_any_word: bool,
    /// Treat files without a BOM as UTF-8 text (not the Windows encoding).
    pub content_utf8: bool,
    /// Extensions (without a dot, lowercase), empty — any.
    pub exts: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Changed within the last N days (0 — today).
    pub days: Option<u32>,
    /// Changed not earlier / not later than.
    pub after: Option<SystemTime>,
    pub before: Option<SystemTime>,
    /// Time of day of the change, minutes from midnight: from / to (if “from” > “to” — across midnight).
    pub time_from: Option<u16>,
    pub time_to: Option<u16>,
    pub kind: Kind,
    pub hidden: bool,
    /// Exclude: patterns of names or of paths relative to the search folder (`$Recycle.Bin\*`).
    pub exclude: Vec<String>,
    /// Search inside archives too (ZIP directly, the rest — through 7-Zip).
    pub archives: bool,
    /// Do not report folders without access.
    pub quiet_denied: bool,
    /// Refining: check only these paths (the previous results), without walking folders.
    pub within: Vec<PathBuf>,
    /// Flat view of a folder: all files of the subfolders in one list.
    pub flat: bool,
    /// Take names from a running Everything (`everything.rs`); folders it does not know are walked.
    pub everything: bool,
    /// Take names from Teka's own index (`findex.rs`) if the search folder is in it.
    pub own_index: bool,
    /// An additional query to the Everything index (in its syntax).
    pub index_query: String,
    /// Advanced mode: a tree of conditions from the filter library (works together with the other conditions).
    pub filter: Option<Box<crate::filters::Node>>,
    /// File labels (for the “Label” conditions of a filter): the key `tools::label_key` → label.
    pub labels: Arc<std::collections::HashMap<String, u8>>,
    /// Status icons (for the “Status icon” conditions): the key `tools::label_key` → icon.
    pub statuses: Arc<std::collections::HashMap<String, u8>>,
}

impl SearchSpec {
    /// Flat view of a folder (without conditions).
    pub fn flat(root: std::path::PathBuf, hidden: bool) -> Self {
        SearchSpec { root, recursive: true, kind: Kind::Files, hidden, flat: true, ..Default::default() }
    }

    pub fn roots(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.root).chain(self.more_roots.iter())
    }

    pub fn title(&self) -> String {
        if self.flat {
            return crate::tr!("усі файли в «{}»", self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.root.display().to_string()));
        }
        let mut parts = Vec::new();
        if !self.within.is_empty() {
            parts.push(crate::i18n::t("уточнення:").to_string());
        }
        if let Some(f) = &self.filter {
            let d = f.describe();
            parts.push(match d.char_indices().nth(60) {
                Some((i, _)) => format!("{}…", &d[..i]),
                None => d,
            });
        }
        if !self.name.is_empty() {
            parts.push(self.name.clone());
        }
        if !self.exts.is_empty() {
            parts.push(self.exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";"));
        }
        if !self.content.is_empty() {
            parts.push(crate::tr!("«{}»", self.content));
        }
        if parts.is_empty() || parts.len() == 1 && !self.within.is_empty() {
            parts.push(crate::i18n::t("усі файли").into());
        }
        parts.join(" ")
    }
}

/// The biggest file in which text is searched for.
const MAX_CONTENT: u64 = 64 << 20;
const MAX_RESULTS: usize = 200_000;

/// Default exclusions.
pub const DEFAULT_EXCLUDE: [&str; 2] = ["$Recycle.Bin\\*", "System Volume Information\\*"];

struct Shared {
    found: Mutex<Vec<Entry>>,
    cancel: AtomicBool,
    done: AtomicBool,
    dirs: AtomicU64,
    error: Mutex<Option<String>>,
}

pub struct SearchJob {
    shared: Arc<Shared>,
    last_take: Instant,
}

impl SearchJob {
    pub fn start(spec: SearchSpec, ctx: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            found: Mutex::new(Vec::new()),
            cancel: AtomicBool::new(false),
            done: AtomicBool::new(false),
            dirs: AtomicU64::new(0),
            error: Mutex::new(None),
        });
        let sh = shared.clone();
        std::thread::Builder::new()
            .name("search".into())
            .spawn(move || {
                if spec.filter.as_ref().is_some_and(|f| f.uses_props()) {
                    crate::win::com_init();
                }
                match Matcher::new(&spec) {
                    Ok(m) if !spec.within.is_empty() => run_within(&spec, &m, &sh, &ctx),
                    Ok(m) => {
                        // our own index: only when there is a condition on the name or extension; folders outside
                        // the index are walked
                        let mut walk: Vec<PathBuf> = Vec::new();
                        let mut total = 0usize;
                        let indexed = spec.own_index && !spec.archives && (!m.name.is_any() || !spec.exts.is_empty());
                        for root in spec.roots() {
                            if spec.everything {
                                match run_everything(&spec, &m, root, &mut total, &sh, &ctx) {
                                    Ok(true) => continue,
                                    // Everything's own conditions mean nothing to a walk
                                    r if !spec.index_query.trim().is_empty() => {
                                        *sh.error.lock().unwrap_or_else(|e| e.into_inner()) =
                                            Some(r.err().unwrap_or_else(|| crate::i18n::t("Everything не має цієї теки в індексі або не запущено").into()));
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                            if !(indexed && run_index(&spec, &m, root, &mut total, &sh, &ctx)) {
                                walk.push(root.clone());
                            }
                        }
                        if !walk.is_empty() && !sh.cancel.load(Ordering::Relaxed) {
                            run(&spec, &m, &sh, &ctx, walk, total);
                        }
                    }
                    Err(e) => *sh.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e),
                }
                sh.done.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            })
            .expect("thread");
        SearchJob { shared, last_take: Instant::now() - Duration::from_secs(1) }
    }

    /// New results (no more than once in 300 ms while the search is running — so as not to re-sort every frame).
    pub fn take_found(&mut self) -> Vec<Entry> {
        if self.running() && self.last_take.elapsed() < Duration::from_millis(300) {
            return Vec::new();
        }
        self.last_take = Instant::now();
        std::mem::take(&mut *self.shared.found.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn running(&self) -> bool {
        !self.shared.done.load(Ordering::Relaxed)
    }

    pub fn dirs(&self) -> u64 {
        self.shared.dirs.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for SearchJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Remove diacritics: Latin letters with accents → without them, ї/й/ґ/ё → і/и/г/е.
pub fn strip_diacritics(s: &str) -> String {
    s.chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => 'A',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => 'C',
            'ď' | 'đ' => 'd',
            'Ď' | 'Đ' => 'D',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => 'E',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => 'G',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => 'I',
            'ł' | 'ľ' | 'ĺ' | 'ļ' => 'l',
            'Ł' | 'Ľ' | 'Ĺ' | 'Ļ' => 'L',
            'ñ' | 'ń' | 'ň' | 'ņ' => 'n',
            'Ñ' | 'Ń' | 'Ň' | 'Ņ' => 'N',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ő' => 'O',
            'ŕ' | 'ř' => 'r',
            'Ŕ' | 'Ř' => 'R',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'Ś' | 'Š' | 'Ş' | 'Ș' => 'S',
            'ť' | 'ţ' | 'ț' => 't',
            'Ť' | 'Ţ' | 'Ț' => 'T',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => 'U',
            'ý' | 'ÿ' => 'y',
            'Ý' | 'Ÿ' => 'Y',
            'ź' | 'ż' | 'ž' => 'z',
            'Ź' | 'Ż' | 'Ž' => 'Z',
            'ї' => 'і',
            'Ї' => 'І',
            'й' => 'и',
            'Й' => 'И',
            'ґ' => 'г',
            'Ґ' => 'Г',
            'ё' => 'е',
            'Ё' => 'Е',
            c => c,
        })
        .collect()
}

/// A condition on text: patterns/words or a regular expression.
enum TextRule {
    Any,
    Words { pats: Vec<String>, exact: bool },
    Re(Regex),
}

struct Fold {
    case: bool,
    dia: bool,
}

impl Fold {
    fn apply(&self, s: &str) -> String {
        let s = if self.dia { strip_diacritics(s) } else { s.to_string() };
        if self.case {
            s
        } else {
            s.to_lowercase()
        }
    }
}

impl TextRule {
    fn new(text: &str, regex: bool, any_word: bool, exact: bool, f: &Fold, what: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(TextRule::Any);
        }
        if regex {
            let p = if f.case { text.to_string() } else { format!("(?i){text}") };
            return Regex::new(&p).map(TextRule::Re).map_err(|_| crate::tr!("Помилка в регулярному виразі ({what})", what));
        }
        let pats: Vec<String> = if any_word {
            text.split(|c: char| c == ';' || c.is_whitespace()).map(|p| f.apply(p.trim())).filter(|p| !p.is_empty()).collect()
        } else {
            text.split(';').map(|p| f.apply(p.trim())).filter(|p| !p.is_empty()).collect()
        };
        Ok(TextRule::Words { pats, exact })
    }

    fn is_any(&self) -> bool {
        matches!(self, TextRule::Any)
    }

    /// `s` — already after `Fold::apply` (for a regular expression — as it is, without case folding).
    fn matches(&self, s: &str, raw: &str) -> bool {
        match self {
            TextRule::Any => true,
            TextRule::Re(re) => re.is_match(raw) || (s != raw && re.is_match(s)),
            TextRule::Words { pats, exact } => {
                pats.is_empty() || pats.iter().any(|p| if p.contains(['*', '?']) { wild_match(s, p) } else if *exact { s == p } else { s.contains(p.as_str()) })
            }
        }
    }
}

struct Matcher {
    name: TextRule,
    name_fold: Fold,
    content: TextRule,
    content_fold: Fold,
    utf8: bool,
    today: Option<i64>,
    since: Option<SystemTime>,
    exclude: Vec<String>,
    filter: Option<crate::filters::Compiled>,
}

impl Matcher {
    fn new(s: &SearchSpec) -> Result<Self, String> {
        let name_fold = Fold { case: s.match_case, dia: s.no_diacritics };
        let content_fold = Fold { case: s.content_case, dia: s.no_diacritics };
        let name = TextRule::new(&s.name, s.regex, s.any_word, s.exact, &name_fold, crate::i18n::t("назва"))?;
        let content = TextRule::new(&s.content, s.content_regex, s.content_any_word, false, &content_fold, crate::i18n::t("текст"))?;
        let since = s.days.filter(|&d| d > 0).map(|d| crate::model::days_ago(d as f64));
        let today = (s.days == Some(0)).then(|| crate::win::local_day(SystemTime::now())).flatten();
        let exclude = s.exclude.iter().map(|p| p.trim().trim_matches('\\').to_lowercase()).filter(|p| !p.is_empty()).collect();
        let filter = s.filter.as_ref().map(|f| f.compile()).transpose()?;
        Ok(Matcher { name, name_fold, content, content_fold, utf8: s.content_utf8, today, since, exclude, filter })
    }

    fn name_ok(&self, name: &str) -> bool {
        self.name.is_any() || self.name.matches(&self.name_fold.apply(name), name)
    }

    fn date_ok(&self, s: &SearchSpec, m: Option<SystemTime>) -> bool {
        let ok = match (self.since, self.today) {
            (Some(since), _) => m.is_some_and(|m| m >= since),
            (_, Some(today)) => m.and_then(crate::win::local_day) == Some(today),
            _ => true,
        };
        if !ok || s.after.is_some_and(|a| m.is_none_or(|m| m < a)) || s.before.is_some_and(|b| m.is_none_or(|m| m > b)) {
            return false;
        }
        if s.time_from.is_some() || s.time_to.is_some() {
            let Some([_, _, _, h, mi]) = m.and_then(crate::win::local_parts) else { return false };
            let t = h * 60 + mi;
            let (from, to) = (s.time_from.unwrap_or(0), s.time_to.unwrap_or(24 * 60));
            return if from <= to { t >= from && t <= to } else { t >= from || t <= to };
        }
        true
    }

    /// Excluded: the pattern matches the name or the relative path (`folder\*` — the folder itself and everything in
    /// it).
    fn excluded(&self, rel: &str, name: &str) -> bool {
        if self.exclude.is_empty() {
            return false;
        }
        let (rel, name) = (rel.to_lowercase(), name.to_lowercase());
        self.exclude.iter().any(|p| {
            wild_match(&rel, p) || wild_match(&name, p) || p.strip_suffix("\\*").is_some_and(|d| wild_match(&rel, d) || (!d.contains('\\') && wild_match(&name, d)))
        })
    }
}

impl Matcher {
    /// Exclusions for a path found not by walking (an index): every folder on the way from `root` is checked too.
    fn excluded_deep(&self, root: &Path, path: &Path, name: &str) -> bool {
        if self.exclude.is_empty() {
            return false;
        }
        let rel = path.strip_prefix(root).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
        self.excluded(&rel, name)
            || rel
                .split('\\')
                .scan(String::new(), |acc, part| {
                    if !acc.is_empty() {
                        acc.push('\\');
                    }
                    acc.push_str(part);
                    Some((acc.clone(), part.to_string()))
                })
                .any(|(r, n)| self.excluded(&r, &n))
    }
}

/// Search through our own index: names come from the index, the other conditions — from disk. false — the folder is
/// not in the index.
fn run_index(spec: &SearchSpec, m: &Matcher, root: &Path, total: &mut usize, sh: &Shared, ctx: &egui::Context) -> bool {
    let found = crate::findex::candidates(root, spec.recursive, spec.hidden, &sh.cancel, &mut |name, is_dir| {
        let ext = if is_dir { String::new() } else { Path::new(name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
        kind_ok(spec, is_dir, &ext) && m.name_ok(name)
    });
    let Some(paths) = found else { return false };
    let mut buf = Vec::new();
    let mut last = Instant::now();
    take_candidates(spec, m, root, paths, &mut buf, &mut last, total, sh, ctx);
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    true
}

/// Names from an index: they must still exist, and the other conditions are checked on the disk.
/// Asking Windows about every file costs ≈ 1 ms each (it opens the file), reading a folder — a few µs per
/// entry, so the files of one folder are taken from its listing. false — enough results or cancelled.
#[allow(clippy::too_many_arguments)]
fn take_candidates(spec: &SearchSpec, m: &Matcher, root: &Path, paths: Vec<PathBuf>, buf: &mut Vec<Entry>, last: &mut Instant, total: &mut usize, sh: &Shared, ctx: &egui::Context) -> bool {
    use std::collections::{HashMap, HashSet};
    let mut order: Vec<PathBuf> = Vec::new();
    let mut by_dir: HashMap<PathBuf, HashSet<std::ffi::OsString>> = HashMap::new();
    for p in paths {
        let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue };
        match by_dir.get_mut(dir) {
            Some(v) => {
                v.insert(name.into());
            }
            None => {
                order.push(dir.into());
                by_dir.insert(dir.into(), HashSet::from([name.into()]));
            }
        }
    }
    for dir in order {
        let mut want = by_dir.remove(&dir).unwrap_or_default();
        // a huge folder with a few hits: stop reading and ask about the rest one by one
        let mut left = 200 + want.len() * 100;
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if want.is_empty() || left == 0 || sh.cancel.load(Ordering::Relaxed) {
                break;
            }
            left -= 1;
            if !want.remove(&e.file_name()) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if !take_candidate(spec, m, root, e.path(), &md, buf, last, total, sh, ctx) {
                return false;
            }
        }
        for name in want {
            if sh.cancel.load(Ordering::Relaxed) {
                return false;
            }
            let path = dir.join(name);
            let Ok(md) = std::fs::symlink_metadata(&path) else { continue };
            if !take_candidate(spec, m, root, path, &md, buf, last, total, sh, ctx) {
                return false;
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn take_candidate(spec: &SearchSpec, m: &Matcher, root: &Path, path: PathBuf, md: &std::fs::Metadata, buf: &mut Vec<Entry>, last: &mut Instant, total: &mut usize, sh: &Shared, ctx: &egui::Context) -> bool {
    if !spec.hidden && md.file_attributes() & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
        return true;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if m.excluded_deep(root, &path, &name) || !accept(spec, m, &path, &name, md) {
        return true;
    }
    if !push(buf, make_entry(path, name, md), total, sh) {
        return false;
    }
    if buf.len() >= 500 || last.elapsed() > Duration::from_millis(150) {
        sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(buf);
        *last = Instant::now();
        ctx.request_repaint();
    }
    true
}

fn push(buf: &mut Vec<Entry>, e: Entry, total: &mut usize, sh: &Shared) -> bool {
    buf.push(e);
    *total += 1;
    if *total >= MAX_RESULTS {
        sh.cancel.store(true, Ordering::Relaxed);
        *sh.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(crate::tr!("Показано перші {MAX_RESULTS} результатів", MAX_RESULTS));
        return false;
    }
    true
}

fn run(spec: &SearchSpec, m: &Matcher, sh: &Shared, ctx: &egui::Context, roots: Vec<PathBuf>, mut total: usize) {
    const REPARSE: u32 = 0x400;
    let mut queue: VecDeque<(usize, PathBuf)> = roots.iter().cloned().enumerate().collect();
    let mut buf: Vec<Entry> = Vec::new();
    let mut denied = 0usize;
    let mut last = Instant::now();
    'outer: while let Some((ri, d)) = queue.pop_front() {
        if sh.cancel.load(Ordering::Relaxed) {
            break;
        }
        sh.dirs.fetch_add(1, Ordering::Relaxed);
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(_) => {
                denied += 1;
                continue;
            }
        };
        for e in rd.flatten() {
            if sh.cancel.load(Ordering::Relaxed) {
                break 'outer;
            }
            let Ok(md) = e.metadata() else { continue };
            let a = md.file_attributes();
            if !spec.hidden && a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
                continue;
            }
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if !m.exclude.is_empty() {
                let rel = path.strip_prefix(&roots[ri]).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| name.clone());
                if m.excluded(&rel, &name) {
                    continue;
                }
            }
            let is_dir = a & ATTR_DIRECTORY != 0;
            if is_dir && spec.recursive && a & REPARSE == 0 {
                queue.push_back((ri, path.clone()));
            }
            if !is_dir && spec.archives && crate::archive::is_archive(&path) {
                search_archive(spec, m, &path, &mut buf, &mut total, sh);
            }
            if accept(spec, m, &path, &name, &md) && !push(&mut buf, make_entry(path, name, &md), &mut total, sh) {
                break 'outer;
            }
        }
        if !buf.is_empty() && (buf.len() >= 500 || last.elapsed() > Duration::from_millis(150)) {
            sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
            last = Instant::now();
            ctx.request_repaint();
        }
    }
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    if denied > 0 && !spec.quiet_denied && !sh.cancel.load(Ordering::Relaxed) {
        let mut err = sh.error.lock().unwrap_or_else(|e| e.into_inner());
        if err.is_none() {
            *err = Some(crate::tr!("Пропущено тек без доступу: {denied}", denied));
        }
    }
}

/// Refining: check only the paths already found.
fn run_within(spec: &SearchSpec, m: &Matcher, sh: &Shared, ctx: &egui::Context) {
    let mut buf = Vec::new();
    let mut total = 0;
    for p in &spec.within {
        if sh.cancel.load(Ordering::Relaxed) {
            break;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::metadata(p) {
            Ok(md) => {
                if accept(spec, m, p, &name, &md) && !push(&mut buf, make_entry(p.clone(), name, &md), &mut total, sh) {
                    break;
                }
            }
            // an archive item: its name, type and size are checked by the list of its parent
            Err(_) => {
                if let Some((arc, inner)) = crate::archive::virtual_parts(p) {
                    let parent = inner.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
                    if let Ok(list) = crate::archive::list(&arc, &parent) {
                        if let Some(e) = list.into_iter().find(|e| &e.path == p) {
                            if accept_virtual(spec, m, &e) {
                                buf.push(e);
                            }
                        }
                    }
                }
            }
        }
    }
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    ctx.request_repaint();
}

/// Archive items that match by name, type, size and date (the text inside is not searched).
fn search_archive(spec: &SearchSpec, m: &Matcher, arc: &Path, buf: &mut Vec<Entry>, total: &mut usize, sh: &Shared) {
    let Ok(items) = crate::archive::items(arc) else { return };
    for (inner, is_dir, size, mtime) in items {
        let name = inner.rsplit('/').next().unwrap_or(&inner).to_string();
        if name.is_empty() {
            continue;
        }
        let ext = if is_dir { String::new() } else { Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let e = Entry {
            skey: crate::win::sort_key(&name),
            path: arc.join(inner.replace('/', "\\")),
            is_dir,
            size,
            modified: mtime,
            created: None,
            dir_size: None,
            depth: 0,
            label: 0,
            status: 0,
            attrs: if is_dir { ATTR_DIRECTORY } else { 0x20 },
            ext,
            type_name: String::new(),
            accessed: None,
            extra: Vec::new(),
            name,
        };
        if accept_virtual(spec, m, &e) && !push(buf, e, total, sh) {
            return;
        }
    }
}

fn accept_virtual(spec: &SearchSpec, m: &Matcher, e: &Entry) -> bool {
    if !m.content.is_any() {
        return false;
    }
    let base = kind_ok(spec, e.is_dir, &e.ext) && m.name_ok(&e.name) && size_ok(spec, e.is_dir, e.size) && m.date_ok(spec, e.modified);
    base && m.filter.as_ref().is_none_or(|f| {
        f.matches(&crate::filters::Item {
            path: &e.path,
            name: &e.name,
            is_dir: e.is_dir,
            size: e.size,
            modified: e.modified,
            created: e.created,
            attrs: e.attrs,
            label: 0,
            status: 0,
            virt: true,
        })
    })
}

fn kind_ok(spec: &SearchSpec, is_dir: bool, ext: &str) -> bool {
    match spec.kind {
        Kind::Files if is_dir => return false,
        Kind::Dirs if !is_dir => return false,
        _ => {}
    }
    spec.exts.is_empty() || !is_dir && spec.exts.iter().any(|x| x == ext)
}

fn size_ok(spec: &SearchSpec, is_dir: bool, len: u64) -> bool {
    if spec.min_size.is_none() && spec.max_size.is_none() {
        return true;
    }
    !is_dir && !spec.min_size.is_some_and(|s| len < s) && !spec.max_size.is_some_and(|s| len > s)
}

/// All conditions except hidden files, exclusions and walking folders.
fn accept(spec: &SearchSpec, m: &Matcher, path: &Path, name: &str, md: &std::fs::Metadata) -> bool {
    let is_dir = md.file_attributes() & ATTR_DIRECTORY != 0;
    let ext = if is_dir { String::new() } else { Path::new(name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
    if !kind_ok(spec, is_dir, &ext) || !m.name_ok(name) || !size_ok(spec, is_dir, md.len()) {
        return false;
    }
    if !m.date_ok(spec, md.modified().ok()) {
        return false;
    }
    if !m.content.is_any() && (is_dir || md.len() > MAX_CONTENT || !file_contains(path, m)) {
        return false;
    }
    if let Some(f) = &m.filter {
        let item = crate::filters::Item {
            path,
            name,
            is_dir,
            size: md.len(),
            modified: md.modified().ok(),
            created: md.created().ok(),
            attrs: md.file_attributes(),
            label: spec.labels.get(&crate::tools::label_key(path)).copied().unwrap_or(0),
            status: spec.statuses.get(&crate::tools::label_key(path)).copied().unwrap_or(0),
            virt: false,
        };
        if !f.matches(&item) {
            return false;
        }
    }
    true
}

/// Search with names from Everything. `Ok(false)` — it cannot answer for this folder.
fn run_everything(spec: &SearchSpec, m: &Matcher, root: &Path, total: &mut usize, sh: &Shared, ctx: &egui::Context) -> Result<bool, String> {
    let mut buf = Vec::new();
    let mut last = Instant::now();
    let base = root.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let inside = |p: &Path| p.to_string_lossy().to_lowercase().strip_prefix(&base).is_some_and(|r| r.starts_with('\\'));
    let r = crate::everything::search(spec, root, &sh.cancel, &mut |page| {
        // cheap checks first: no disk access for names that do not fit
        let fits = |path: &Path, is_dir: bool| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = if is_dir { String::new() } else { path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
            // (the answer comes by a message that any program can send)
            inside(path) && !name.is_empty() && kind_ok(spec, is_dir, &ext) && m.name_ok(&name)
        };
        let paths = page.into_iter().filter(|(p, d)| fits(p, *d)).map(|(p, _)| p).collect();
        take_candidates(spec, m, root, paths, &mut buf, &mut last, total, sh, ctx)
    });
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    r
}

/// The bytes of a file to look for words in; None — too big or cannot be read.
fn read_bytes(p: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(p).ok()?;
    if f.metadata().ok()?.len() > MAX_CONTENT {
        return None;
    }
    let mut bytes = Vec::new();
    f.by_ref().take(MAX_CONTENT).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Whether `ok` holds for the text in the encoding that seems right (`textenc`) or “treat as UTF-8”. When another encoding than the
/// one of this Windows was guessed, both are tried, one after another: a guess must not hide what was found before. Binary
/// files — None.
fn any_reading(p: &Path, bytes: &[u8], utf8: bool, mut ok: impl FnMut(&str) -> bool) -> Option<bool> {
    let wide = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if utf8 && !wide {
        let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        return if body.iter().take(4096).any(|b| *b == 0) { None } else { Some(ok(&String::from_utf8_lossy(body))) };
    }
    let d = crate::textenc::decode_by(bytes, crate::textenc::of_console(p), 4096)?;
    if ok(&d.text) {
        return Some(true);
    }
    if !d.guessed || d.page == crate::textenc::here() {
        return Some(false);
    }
    drop(d);
    Some(ok(&crate::win::decode_ansi(bytes)))
}

/// The text of a file for a filter: in both encodings if there are two (`any_reading`).
pub fn read_both(p: &Path) -> Option<String> {
    let mut all = String::new();
    any_reading(p, &read_bytes(p)?, false, |t| {
        if !all.is_empty() {
            all.push('\n');
        }
        all.push_str(t);
        false
    })?;
    Some(all)
}

/// Whether a file contains the text; binary files are skipped.
fn file_contains(p: &Path, m: &Matcher) -> bool {
    read_bytes(p).and_then(|b| any_reading(p, &b, m.utf8, |t| file_contains_text(t, m))).unwrap_or(false)
}

fn file_contains_text(text: &str, m: &Matcher) -> bool {
    match &m.content {
        TextRule::Re(re) => re.is_match(text) || (m.content_fold.dia && re.is_match(&strip_diacritics(text))),
        rule => rule.matches(&m.content_fold.apply(text), text),
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    fn wait(mut job: SearchJob) -> Vec<String> {
        let t = Instant::now();
        while job.running() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut v: Vec<String> = job.take_found().into_iter().map(|e| e.name).collect();
        v.sort();
        v
    }

    /// Words are found in texts of other encodings, and a wrong guess does not hide what the encoding of this Windows gives.
    #[test]
    fn words_in_old_encodings() {
        let d = std::env::temp_dir().join(format!("teka-enc-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.txt");
        // “这是一个说明，请不要修改这个文件” in GBK
        std::fs::write(&p, [0xD5, 0xE2, 0xCA, 0xC7, 0xD2, 0xBB, 0xB8, 0xF6, 0xCB, 0xB5, 0xC3, 0xF7, 0xA3, 0xAC, 0xC7, 0xEB, 0xB2, 0xBB, 0xD2, 0xAA, 0xD0, 0xDE, 0xB8, 0xC4, 0xD5, 0xE2, 0xB8, 0xF6, 0xCE, 0xC4, 0xBC, 0xFE]).unwrap();
        let both = read_both(&p).unwrap();
        assert!(both.starts_with("这是一个说明，请不要修改这个文件"));
        assert!(both.ends_with(&crate::win::decode_ansi(&std::fs::read(&p).unwrap())));
        let has = |utf8: bool, word: &str| any_reading(&p, &read_bytes(&p).unwrap(), utf8, |t| t.contains(word));
        assert_eq!((has(false, "修改"), has(false, "nothing")), (Some(true), Some(false)));
        std::fs::write(&p, "\u{FEFF}Привіт").unwrap();
        assert_eq!((has(true, "Привіт"), read_both(&p).as_deref()), (Some(true), Some("Привіт")));
        std::fs::write(&p, [1, 0, 2, 0]).unwrap();
        assert_eq!((has(false, ""), has(true, "")), (None, None));
        // a zero far from the start does not make a text binary
        std::fs::write(&p, [&b"word ".repeat(1200)[..], &[0], b"end"].concat()).unwrap();
        assert_eq!((has(false, "end"), has(true, "end")), (Some(true), Some(true)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn finds_by_name_content_and_size() {
        let base = std::env::temp_dir().join(format!("teka-search-{}", std::process::id()));
        std::fs::create_dir_all(base.join("Підтека")).unwrap();
        std::fs::write(base.join("звіт.txt"), "Річний ЗВІТ компанії").unwrap();
        std::fs::write(base.join("Підтека").join("звіт_2.txt"), "інше").unwrap();
        std::fs::write(base.join("фото.jpg"), vec![0u8; 5000]).unwrap();
        let ctx = egui::Context::default();
        let mut spec = SearchSpec { root: base.clone(), recursive: true, name: "звіт".into(), ..Default::default() };
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["звіт.txt", "звіт_2.txt"]);
        spec.recursive = false;
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["звіт.txt"]);
        spec.recursive = true;
        spec.name.clear();
        spec.content = "звіт".into();
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["звіт.txt"]);
        spec.content.clear();
        spec.name = "*.jpg;*.png".into();
        spec.min_size = Some(4096);
        spec.days = Some(0);
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["фото.jpg"]);
        spec.name = "^Під".into();
        spec.regex = true;
        spec.min_size = None;
        spec.kind = Kind::Dirs;
        assert_eq!(wait(SearchJob::start(spec, ctx)), vec!["Підтека"]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn exclude_words_diacritics_archives_refine() {
        let base = std::env::temp_dir().join(format!("teka-search2-{}", std::process::id()));
        let other = std::env::temp_dir().join(format!("teka-search3-{}", std::process::id()));
        std::fs::create_dir_all(base.join("Кошик")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(base.join("Кошик").join("café.txt"), "x").unwrap();
        std::fs::write(base.join("cafe menu.txt"), "Ціни на каву").unwrap();
        std::fs::write(other.join("Їжа.txt"), "x").unwrap();
        {
            let f = std::fs::File::create(base.join("arch.zip")).unwrap();
            let mut z = zip::ZipWriter::new(f);
            z.start_file("docs/café_inside.txt", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b"hello").unwrap();
            z.finish().unwrap();
        }
        let ctx = egui::Context::default();
        let mut spec = SearchSpec { root: base.clone(), more_roots: vec![other.clone()], recursive: true, name: "cafe".into(), no_diacritics: true, kind: Kind::Files, ..Default::default() };
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["cafe menu.txt", "café.txt"]);
        spec.archives = true;
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["cafe menu.txt", "café.txt", "café_inside.txt"]);
        spec.archives = false;
        spec.exclude = vec!["Кошик\\*".into()];
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["cafe menu.txt"]);
        spec.exclude.clear();
        spec.no_diacritics = false;
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["cafe menu.txt"]);
        // any word + a second folder + diacritics (Ї = І)
        spec.name = "menu іжа".into();
        spec.any_word = true;
        spec.no_diacritics = true;
        assert_eq!(wait(SearchJob::start(spec.clone(), ctx.clone())), vec!["cafe menu.txt", "Їжа.txt"]);
        // a full match
        spec.name = "cafe".into();
        spec.any_word = false;
        spec.exact = true;
        assert!(wait(SearchJob::start(spec.clone(), ctx.clone())).is_empty());
        // text by a regular expression and refining among the results
        spec.name.clear();
        spec.exact = false;
        spec.content = "ц[іи]ни".into();
        spec.content_regex = true;
        spec.within = vec![base.join("cafe menu.txt"), base.join("Кошик").join("café.txt")];
        assert_eq!(wait(SearchJob::start(spec, ctx)), vec!["cafe menu.txt"]);
        std::fs::remove_dir_all(&base).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn search_with_filter() {
        use crate::filters::{Cond, Field, Node, Op};
        let base = std::env::temp_dir().join(format!("teka-search4-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("a.txt"), "привіт світ").unwrap();
        std::fs::write(base.join("b.txt"), vec![b'x'; 3000]).unwrap();
        std::fs::write(base.join("c.log"), "привіт").unwrap();
        let ctx = egui::Context::default();
        let c = |field, op, a: &str| Node::Cond(Cond { field, op, a: a.into(), b: String::new() });
        // (*.txt AND the text “світ”) OR size > 2 KB
        let f = Node::Group {
            any: true,
            not: false,
            items: vec![
                Node::Group { any: false, not: false, items: vec![c(Field::Name, Op::Match, "*.txt"), c(Field::Content, Op::Match, "світ")] },
                c(Field::Size, Op::Gt, "2 КБ"),
            ],
        };
        let spec = SearchSpec { root: base.clone(), recursive: true, kind: Kind::Files, filter: Some(Box::new(f)), ..Default::default() };
        assert_eq!(wait(SearchJob::start(spec, ctx)), vec!["a.txt", "b.txt"]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn diacritics() {
        assert_eq!(strip_diacritics("Crème Brûlée Їжак"), "Creme Brulee Іжак");
    }
}
