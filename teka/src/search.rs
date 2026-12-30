//! File search: the conditions `SearchSpec`, a background search that gives its results in portions. The results are
//! shown in a tab `Loc::Search` or in a collection; the search panel (`findpanel.rs`) sets the conditions. The
//! Everything mode: names come from the index of a running Everything (`everything.rs`), Teka checks the other
//! conditions itself.

use std::collections::{HashMap, HashSet, VecDeque};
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
const MAX_CONTENT: u64 = crate::archive::PASS_FILE;
/// How long the files of an archive that could not be read in one go are looked for one by one.
const RETRY_TIME: Duration = Duration::from_secs(20);
const MAX_RESULTS: usize = 200_000;

/// Default exclusions.
pub const DEFAULT_EXCLUDE: [&str; 2] = ["$Recycle.Bin\\*", "System Volume Information\\*"];

struct Shared {
    found: Mutex<Vec<Entry>>,
    cancel: AtomicBool,
    /// The user has ended it.
    stopped: AtomicBool,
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
            stopped: AtomicBool::new(false),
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

    pub fn stopped(&self) -> bool {
        self.shared.stopped.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        // (one that has ended by itself is not incomplete)
        self.shared.stopped.fetch_or(self.running(), Ordering::Relaxed);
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
    let (mut denied, mut unread) = (0usize, 0usize);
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
                unread += !search_archive(spec, m, &path, None, &mut buf, &mut last, &mut total, sh, ctx) as usize;
            }
            if accept(spec, m, &path, &name, &md) && !push(&mut buf, make_entry(path, name, &md), &mut total, sh) {
                break 'outer;
            }
        }
        flush(&mut buf, &mut last, sh, ctx);
    }
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    if spec.quiet_denied {
        denied = 0;
    }
    say_unread(denied, unread, sh);
}

/// What was not looked at is said: “not found” would be a wrong answer.
fn say_unread(denied: usize, unread: usize, sh: &Shared) {
    if sh.cancel.load(Ordering::Relaxed) {
        return;
    }
    let mut v = Vec::new();
    if denied > 0 {
        v.push(crate::tr!("Пропущено тек без доступу: {denied}", denied));
    }
    if unread > 0 {
        v.push(crate::tr!("Архівів, прочитаних не повністю: {}", unread));
    }
    let mut err = sh.error.lock().unwrap_or_else(|e| e.into_inner());
    if err.is_none() && !v.is_empty() {
        *err = Some(v.join(" · "));
    }
}

/// Refining: check only the paths already found.
fn run_within(spec: &SearchSpec, m: &Matcher, sh: &Shared, ctx: &egui::Context) {
    let mut buf = Vec::new();
    let mut total = 0;
    // items of archives: each archive is gone through once
    let mut packed: Vec<(PathBuf, HashSet<PathBuf>)> = Vec::new();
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
            Err(_) => {
                if let Some((arc, _)) = crate::archive::virtual_parts(p) {
                    match packed.iter_mut().rfind(|x| x.0 == arc) {
                        Some(x) => drop(x.1.insert(p.clone())),
                        None => packed.push((arc, HashSet::from([p.clone()]))),
                    }
                }
            }
        }
    }
    let (mut last, mut unread) = (Instant::now(), 0);
    for (arc, items) in packed {
        if sh.cancel.load(Ordering::Relaxed) {
            break;
        }
        unread += !search_archive(spec, m, &arc, Some(&items), &mut buf, &mut last, &mut total, sh, ctx) as usize;
    }
    say_unread(0, unread, sh);
    sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(&mut buf);
    ctx.request_repaint();
}

/// Items of an archive that match; `only` — these of them (refining). The text is looked for in those that match by everything else,
/// in one pass through the archive. `false` — not all of it could be read.
#[allow(clippy::too_many_arguments)]
fn search_archive(spec: &SearchSpec, m: &Matcher, arc: &Path, only: Option<&HashSet<PathBuf>>, buf: &mut Vec<Entry>, last: &mut Instant, total: &mut usize, sh: &Shared, ctx: &egui::Context) -> bool {
    let Ok(items) = crate::archive::items(arc) else { return false };
    // the same name again is a newer version of the file: that one is opened, and that one is shown
    let mut newest: HashMap<&str, usize> = HashMap::new();
    for (n, it) in items.iter().enumerate() {
        newest.insert(&it.0, n);
    }
    let locked = crate::archive::locked_files(arc);
    let mut ask: Vec<Entry> = Vec::new();
    let mut places: HashMap<&str, usize> = HashMap::new();
    for (n, (inner, is_dir, size, mtime)) in items.iter().enumerate() {
        let name = inner.rsplit('/').next().unwrap_or(inner).to_string();
        let path = arc.join(inner.replace('/', "\\"));
        if name.is_empty() || newest.get(inner.as_str()) != Some(&n) || only.is_some_and(|o| !o.contains(&path)) {
            continue;
        }
        let ext = if *is_dir { String::new() } else { Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let e = Entry { skey: crate::win::sort_key(&name), path, is_dir: *is_dir, size: *size, modified: *mtime, attrs: if *is_dir { ATTR_DIRECTORY } else { 0x20 }, ext, name, ..Entry::blank() };
        match accept_virtual(spec, m, &e) {
            Some(false) => {}
            Some(true) => {
                if !push(buf, e, total, sh) {
                    return true;
                }
            }
            None => {
                places.insert(inner, ask.len());
                ask.push(e);
            }
        }
    }
    flush(buf, last, sh, ctx);
    // with 7-Zip a .tgz is an archive with one .tar in it, and that one is not opened
    let mut whole = !matches!(&items[..], [one] if !one.1 && one.0.to_lowercase().ends_with(".tar"));
    whole &= !places.keys().any(|n| locked.contains(*n));
    // all versions of a file in the order of the archive: they come one after another
    let zip = crate::archive::is_zip(arc);
    let files: Vec<(String, u64)> = items.iter().enumerate().filter(|(n, it)| !it.1 && places.contains_key(it.0.as_str()) && !locked.contains(&it.0) && (!zip || newest.get(it.0.as_str()) == Some(n))).map(|(_, it)| (it.0.clone(), it.2)).collect();
    if zip {
        // each file is found by itself and checked by its sum; results come while a big archive is being read
        for f in &files {
            let mut hit = None;
            whole &= crate::archive::read_pass(arc, std::slice::from_ref(f), &sh.cancel, None, &mut |inner, b| hit = places.get(inner).copied().filter(|&i| text_fits(m, &ask[i], &b)));
            if sh.cancel.load(Ordering::Relaxed) || hit.is_some_and(|i| !push(buf, ask[i].clone(), total, sh)) {
                return true;
            }
            flush(buf, last, sh, ctx);
        }
        return whole;
    }
    // what cannot be read in one go is halved: a damaged file must not hide the others. But not for long: every try may unpack all
    // of the archive again
    let mut parts: Vec<Vec<(String, u64)>> = if files.is_empty() { Vec::new() } else { vec![files] };
    let mut until: Option<Instant> = None;
    while let Some(mut files) = parts.pop() {
        let mut fits: HashMap<usize, bool> = HashMap::new();
        let ok = crate::archive::read_pass(arc, &files, &sh.cancel, until, &mut |inner, b| {
            if let Some(&i) = places.get(inner) {
                fits.insert(i, text_fits(m, &ask[i], &b));
            }
        });
        if sh.cancel.load(Ordering::Relaxed) {
            return true;
        }
        if ok {
            let mut hits: Vec<usize> = fits.into_iter().filter(|f| f.1).map(|f| f.0).collect();
            hits.sort();
            for i in hits {
                if !push(buf, ask[i].clone(), total, sh) {
                    return true;
                }
            }
            flush(buf, last, sh, ctx);
            continue;
        }
        whole = false;
        let first_time = until.is_none();
        if Instant::now() > *until.get_or_insert_with(|| Instant::now() + RETRY_TIME) {
            return false;
        }
        if first_time {
            let locked = crate::archive::locked_after_all(arc);
            let all = files.len();
            files.retain(|f| !locked.contains(&f.0));
            // without those with a password the rest is mostly read in one go
            if files.len() < all {
                parts.extend((!files.is_empty()).then_some(files));
                continue;
            }
        }
        // (all versions of a file stay together)
        let mut seen = HashSet::new();
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).filter(|n| seen.insert(*n)).collect();
        if names.len() > 1 {
            let first: HashSet<&str> = names[..names.len() / 2].iter().copied().collect();
            let (a, b): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|f| first.contains(f.0.as_str()));
            parts.extend([b, a]);
        }
    }
    whole
}

/// Show what has been found so far.
fn flush(buf: &mut Vec<Entry>, last: &mut Instant, sh: &Shared, ctx: &egui::Context) {
    if !buf.is_empty() && (buf.len() >= 500 || last.elapsed() > Duration::from_millis(150)) {
        sh.found.lock().unwrap_or_else(|e| e.into_inner()).append(buf);
        *last = Instant::now();
        ctx.request_repaint();
    }
}

/// An item of an archive by everything that its list says; `None` — its text decides.
fn accept_virtual(spec: &SearchSpec, m: &Matcher, e: &Entry) -> Option<bool> {
    if !(kind_ok(spec, e.is_dir, &e.ext) && m.name_ok(&e.name) && size_ok(spec, e.is_dir, e.size) && m.date_ok(spec, e.modified)) {
        return Some(false);
    }
    let item = crate::filters::Item::from_entry(e, true);
    let by_filter = m.filter.as_ref().map_or(Some(true), |f| f.without_text(&item));
    let readable = !e.is_dir && e.size <= MAX_CONTENT;
    match by_filter {
        Some(false) => Some(false),
        Some(true) if m.content.is_any() => Some(true),
        _ if readable => None,
        // too big to be read, like a file on a drive
        _ => Some(m.content.is_any() && m.filter.as_ref().is_none_or(|f| f.matches(&item))),
    }
}

/// The conditions about the text for a file of an archive that has been read.
fn text_fits(m: &Matcher, e: &Entry, bytes: &[u8]) -> bool {
    if !m.content.is_any() && !any_reading(&e.path, bytes, m.utf8, |t| file_contains_text(t, m)).unwrap_or(false) {
        return false;
    }
    m.filter.as_ref().is_none_or(|f| {
        let text = both_readings(&e.path, bytes);
        f.matches(&crate::filters::Item { text: text.as_deref(), ..crate::filters::Item::from_entry(e, true) })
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
            text: None,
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
    both_readings(p, &read_bytes(p)?)
}

fn both_readings(p: &Path, bytes: &[u8]) -> Option<String> {
    let mut all = String::new();
    any_reading(p, bytes, false, |t| {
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

    /// Text inside archives: old encodings, a filter with a text in it, refining, a damaged file beside whole ones.
    #[test]
    fn text_inside_archives() {
        use crate::filters::{Cond, Field, Node, Op};
        use std::io::Write;
        let base = std::env::temp_dir().join(format!("teka-search5-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let cp1251: Vec<u8> = b"\xc4\xee\xe3\xee\xe2\xb3\xf0 \xef\xf0\xee \xee\xf0\xe5\xed\xe4\xf3 \xb3 \xf1\xef\xeb\xe0\xf2\xf3 \xe7\xe0 \xe3\xf0\xf3\xe4\xe5\xed\xfc".to_vec();
        let files: [(&str, Vec<u8>); 5] = [
            ("new.txt", "Договір про оренду".into()),
            ("d/old.txt", cp1251),
            ("d/other.txt", "Рахунок".into()),
            ("pic.jpg", [b"\xff\xd8\0\0".as_slice(), "Договір".as_bytes()].concat()),
            ("bad.txt", "Договір зіпсований".into()),
        ];
        let make = |name: &str| {
            let mut z = zip::ZipWriter::new(std::fs::File::create(base.join(name)).unwrap());
            for (n, b) in &files {
                z.start_file(*n, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap();
        };
        make("whole.zip");
        make("hurt.zip");
        let mut b = std::fs::read(base.join("hurt.zip")).unwrap();
        let at = b.windows(8).rposition(|w| w == &"зіпс".as_bytes()[..8]).unwrap();
        b[at] ^= 1;
        std::fs::write(base.join("hurt.zip"), b).unwrap();
        let ctx = egui::Context::default();
        let spec = |f: &dyn Fn(&mut SearchSpec)| {
            let mut s = SearchSpec { root: base.clone(), recursive: true, kind: Kind::Files, archives: true, ..Default::default() };
            f(&mut s);
            s
        };
        let find = |s: SearchSpec| wait(SearchJob::start(s, ctx.clone()));
        assert_eq!(find(spec(&|s| s.content = "договір".into())), ["bad.txt", "new.txt", "new.txt", "old.txt", "old.txt"]);
        assert_eq!(find(spec(&|s| (s.content, s.name) = ("договір".into(), "old".into()))), ["old.txt", "old.txt"]);
        assert!(find(spec(&|s| (s.content, s.archives) = ("договір".into(), false))).is_empty());
        // an incomplete answer says so
        let mut job = SearchJob::start(spec(&|s| s.content = "договір".into()), ctx.clone());
        while job.running() {
            std::thread::sleep(Duration::from_millis(10));
        }
        job.take_found();
        assert!(job.error().is_some_and(|e| e.ends_with('1')), "{:?}", job.error());
        let c = |field, op, a: &str| Node::Cond(Cond { field, op, a: a.into(), ..Default::default() });
        let not = Node::Group { any: false, not: false, items: vec![c(Field::Content, Op::NotMatch, "договір"), c(Field::Ext, Op::Match, "txt")] };
        assert_eq!(find(spec(&|s| (s.filter, s.name) = (Some(Box::new(not.clone())), "other;new;old".into()))), ["other.txt", "other.txt"]);
        let or = Node::Group { any: true, not: false, items: vec![c(Field::Content, Op::Match, "рахунок"), c(Field::Name, Op::Match, "pic")] };
        assert_eq!(find(spec(&|s| s.filter = Some(Box::new(or.clone())))), ["other.txt", "other.txt", "pic.jpg", "pic.jpg"]);
        // refining goes only through what was found
        let within = vec![base.join("whole.zip\\new.txt"), base.join("whole.zip\\d\\other.txt")];
        assert_eq!(find(spec(&|s| (s.within, s.content) = (within.clone(), "договір".into()))), ["new.txt"]);
        assert_eq!(find(spec(&|s| (s.within, s.name) = (within.clone(), "other".into()))), ["other.txt"]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A file whose length nobody knows beforehand is not taken into memory whole; the older version of a file in a .tar is not looked at.
    #[test]
    fn lengths_and_versions() {
        let base = std::env::temp_dir().join(format!("teka-search7-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let tar = |a: &[&str]| crate::win::quiet(crate::win::system_program("tar.exe")).current_dir(&base).args(a).status().is_ok_and(|s| s.success());
        let find = |name: &str, f: &dyn Fn(&mut SearchSpec)| {
            let one = base.join(format!("{name}-dir"));
            std::fs::create_dir_all(&one).unwrap();
            let _ = std::fs::rename(base.join(name), one.join(name));
            let mut s = SearchSpec { root: one, recursive: true, kind: Kind::Files, archives: true, content: "нове".into(), ..Default::default() };
            f(&mut s);
            let mut job = SearchJob::start(s, egui::Context::default());
            while job.running() {
                std::thread::sleep(Duration::from_millis(10));
            }
            // (the archive itself does not contain the word either)
            (job.take_found().into_iter().map(|e| e.name).filter(|n| n != name).collect::<Vec<_>>(), job.error().is_some())
        };
        // 70 MB of spaces and the word behind them
        let mut big = vec![b' '; 70 << 20];
        big.extend_from_slice("нове".as_bytes());
        std::fs::write(base.join("dump.sql"), big).unwrap();
        if crate::archive::seven_available() {
            crate::archive::create(&[base.join("dump.sql")], &base.join("dump.7z")).unwrap();
            assert_eq!(find("dump.7z", &|_| ()), (vec![], false));
        }
        // versions: tar -r adds the file again
        std::fs::write(base.join("a.txt"), "старе").unwrap();
        std::fs::write(base.join("b.txt"), "нове").unwrap();
        std::fs::write(base.join("none.txt"), "").unwrap();
        if tar(&["-cf", "v.tar", "a.txt", "b.txt", "none.txt"]) {
            std::fs::write(base.join("a.txt"), "тепер нове").unwrap();
            std::fs::write(base.join("b.txt"), "тепер інше").unwrap();
            assert!(tar(&["-rf", "v.tar", "a.txt", "b.txt"]));
            assert_eq!(find("v.tar", &|_| ()), (vec!["a.txt".to_string()], false));
            // an empty file is read too: it does not contain the word
            use crate::filters::{Cond, Field, Node, Op};
            let not = Node::Cond(Cond { field: Field::Content, op: Op::NotMatch, a: "нове".into(), ..Default::default() });
            let (mut v, e) = find("v.tar", &|s| (s.content, s.filter) = (String::new(), Some(Box::new(not.clone()))));
            v.sort();
            assert_eq!((v, e), (vec!["b.txt".to_string(), "none.txt".into()], false));
            // sizes that would take all the memory: refused, and an older version is not taken at all
            let one = base.join("v.tar-dir\\v.tar");
            let ask = |files: &[(String, u64)]| crate::archive::read_pass(&one, files, &AtomicBool::new(false), None, &mut |_, _| {});
            // (the library of Windows goes by the names and does not need the sizes)
            assert!(!ask(&[("b.txt".into(), 1), ("a.txt".into(), 1 << 50)]) || !crate::archive::seven_available());
            assert!(!ask(&[("a.txt".into(), 1 << 50), ("a.txt".into(), 1)]) || !crate::archive::seven_available());
            let mut got = Vec::new();
            let sizes = |n: &str| crate::archive::items(&one).unwrap().into_iter().filter(|x| x.0 == n).map(|x| (x.0, x.2)).collect::<Vec<_>>();
            assert!(crate::archive::read_pass(&one, &sizes("a.txt"), &AtomicBool::new(false), None, &mut |n, b| got.push((n.to_string(), String::from_utf8(b).unwrap()))));
            assert_eq!(got, [("a.txt".to_string(), "тепер нове".to_string())]);
            let files = [("a.txt".to_string(), 1), ("a.txt".into(), 1)];
            for (stop, until) in [(true, None), (false, Some(Instant::now()))] {
                assert!(!crate::archive::read_pass(&one, &files, &AtomicBool::new(stop), until, &mut |_, _| {}));
            }
            let (v, e) = find("v.tar", &|s| (s.content, s.filter, s.name) = (String::new(), Some(Box::new(not.clone())), "none".into()));
            assert_eq!((v, e), (vec!["none.txt".to_string()], false));
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// The same in archives that are read in one pass (made by the archiver of Windows).
    #[test]
    fn text_inside_a_tar() {
        let base = std::env::temp_dir().join(format!("teka-search6-{}", std::process::id()));
        std::fs::create_dir_all(base.join("in")).unwrap();
        for i in 0..60 {
            std::fs::write(base.join(format!("in\\f{i:02}.txt")), if i % 20 == 7 { format!("знайди мене {i}") } else { format!("порожньо {i}") }).unwrap();
        }
        let tar = |how: &str, name: &str| crate::win::quiet(crate::win::system_program("tar.exe")).current_dir(&base).args([how, name, "in"]).status().is_ok_and(|s| s.success());
        let mut made = vec![];
        made.extend(tar("-cf", "a.tar").then_some("a.tar"));
        made.extend(tar("-czf", "a.tgz").then_some("a.tgz"));
        if crate::archive::seven_available() {
            // a file with an empty one before it, and names that take more than a command line
            std::fs::write(base.join("in\\empty.txt"), "").unwrap();
            for i in 0..400 {
                std::fs::write(base.join(format!("in\\довга назва файлу без нічого цікавого {i}.txt")), "порожньо").unwrap();
            }
            crate::archive::create(&[base.join("in")], &base.join("a.7z")).unwrap();
            made.push("a.7z");
        }
        std::fs::remove_dir_all(base.join("in")).unwrap();
        for name in made {
            let one = base.join(name).with_extension("");
            std::fs::create_dir_all(&one).unwrap();
            std::fs::rename(base.join(name), one.join(name)).unwrap();
            let s = SearchSpec { root: one.clone(), recursive: true, kind: Kind::Files, archives: true, content: "знайди мене".into(), ..Default::default() };
            let mut job = SearchJob::start(s.clone(), egui::Context::default());
            while job.running() {
                std::thread::sleep(Duration::from_millis(10));
            }
            job.take_found();
            if name == "a.tgz" && crate::archive::seven_available() {
                assert!(job.error().is_some(), "{name}");
            } else {
                assert_eq!((wait(SearchJob::start(s, egui::Context::default())), job.error()), (vec!["f07.txt".to_string(), "f27.txt".into(), "f47.txt".into()], None), "{name}");
            }
            std::fs::remove_dir_all(&one).unwrap();
        }
        std::fs::remove_dir_all(&base).unwrap();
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
