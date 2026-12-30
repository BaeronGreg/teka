//! The queue of file operations (one at a time, in a background thread) and the operation log with undo. Every job
//! is a closure that returns an undo step (`Undo`) or an error.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime};

use eframe::egui::{self, RichText};

use crate::win;

/// What a file or folder has been made from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub made: PathBuf,
    pub src: PathBuf,
    /// A copy: the contents are the same. (Not so for an archive and what came out of it.)
    pub same: bool,
}

/// How to undo a finished operation.
#[derive(Clone, Debug)]
pub enum Undo {
    /// Remove what was created (copies, new folders, file parts) — to the Recycle Bin.
    Recycle(Vec<PathBuf>),
    /// Remove files made out of others (copies, unpacked files, archives). The user may have deleted the originals since then,
    /// and these are the last ones: that is asked about (`Jobs::check`).
    Copies { made: Vec<PathBuf>, from: Vec<Source> },
    /// Out of the Recycle Bin to their places: what was deleted from these paths since then.
    Restore(Vec<PathBuf>, SystemTime),
    /// One after another.
    Steps(Vec<Undo>),
    /// Folders that a move has removed.
    Folders(Vec<PathBuf>),
    /// Folders made for files that have gone back: they go too if nothing is in them, deeper ones first.
    Empty(Vec<PathBuf>),
    /// Deleted for good: it only says so. Without it “Undo” went on to the action before.
    Gone(Vec<PathBuf>),
    /// Replaced files whose old versions are nowhere: the last step, it only says so.
    Lost(Vec<PathBuf>),
    /// Moved files whose original has stayed too: (the copy, the original).
    Twice(Vec<(PathBuf, PathBuf)>),
    /// Bring back what was moved: (where it lies now, where it was taken from — a folder).
    MoveBack(Vec<(PathBuf, PathBuf)>),
    /// The same with the name it had: (where it lies now, what it was).
    MoveTo(Vec<(PathBuf, PathBuf)>),
    /// Renaming: (new name, old one).
    Rename(Vec<(PathBuf, PathBuf)>),
    /// Previous attributes and times: (path, attributes, modified, created).
    Attrs(Vec<(PathBuf, u32, Option<SystemTime>, Option<SystemTime>)>),
    /// Previous metadata: (file, [(index of the field in `win::META_FIELDS`, value)]).
    Meta(Vec<(PathBuf, Vec<(usize, String)>)>),
}

/// Renamings carried out in the queue (an undo, an assistant), (new, old) as `rename::execute` gives them: labels and collections go along (`App::follow_names`).
static RENAMED: Mutex<Vec<Vec<(PathBuf, PathBuf)>>> = Mutex::new(Vec::new());

/// Renamed in the queue: the window hears of it (`App::poll_ops`).
pub fn renamed(done: Vec<(PathBuf, PathBuf)>) {
    RENAMED.lock().unwrap_or_else(|e| e.into_inner()).push(done);
}

pub fn take_renamed() -> Vec<Vec<(PathBuf, PathBuf)>> {
    std::mem::take(&mut *RENAMED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Of a file that is in two places after a move only the original stays. The copy goes only when both are the same at this
/// moment, byte by byte: the user may have deleted the original by himself, and then the copy is all there is (it goes back to
/// the place of the original), or changed it. `false` — the copy has been left where it is.
pub fn one_of_two(copy: &std::path::Path, orig: &std::path::Path) -> bool {
    use crate::dupes::{hold, same_bytes};
    let gone = win::gone;
    if gone(copy) {
        return true;
    }
    if gone(orig) {
        return orig.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && crate::copier::back(copy, orig).is_ok() && gone(copy);
    }
    // held until the copy is away: nobody can delete or change the original meanwhile
    let (Some(mut o), Some(mut c)) = (hold(orig), hold(copy)) else { return false };
    if !same_bytes(&mut o, &mut c) {
        return false;
    }
    drop(c);
    crate::copier::delete(&[copy.to_path_buf()], false).is_ok() && gone(copy)
}

/// The files under `s.made` whose original is gone or has become another one: (path). A folder is compared by its lists, so a
/// server is asked once for a folder and not for every file.
fn last_ones_in(s: &Source, done: SystemTime, own: &HashSet<&PathBuf>, exact: bool, stop: &AtomicBool, out: &mut Vec<PathBuf>) {
    let (Ok(m), src) = (std::fs::symlink_metadata(&s.made), std::fs::symlink_metadata(&s.src)) else { return };
    match src {
        Err(_) => out.push(s.made.clone()),
        Ok(o) if s.same => differ(&s.made, &m, &s.src, &o, done, (own, exact), stop, out),
        Ok(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn differ(made: &std::path::Path, m: &std::fs::Metadata, src: &std::path::Path, o: &std::fs::Metadata, done: SystemTime, own: (&HashSet<&PathBuf>, bool), stop: &AtomicBool, out: &mut Vec<PathBuf>) {
    // of a link the contents have been copied
    let real = if o.file_type().is_symlink() { std::fs::metadata(src).ok() } else { None };
    let o = real.as_ref().unwrap_or(o);
    if m.is_dir() && o.is_dir() {
        let list = |d: &std::path::Path| std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| Some((e.file_name(), e.metadata().ok()?)));
        let there: std::collections::HashMap<_, _> = list(src).map(|(n, m)| (n.to_string_lossy().to_lowercase(), m)).collect();
        for (n, m) in list(made) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if own.0.contains(&made.join(&n)) {
                continue;
            }
            match there.get(&n.to_string_lossy().to_lowercase()) {
                None => out.push(made.join(n)),
                Some(o) => differ(&made.join(&n), &m, &src.join(&n), o, done, own, stop, out),
            }
        }
        return;
    }
    // written since then, and the date is another one now (a stick counts by two seconds)
    let (a, b) = (m.modified().unwrap_or(done), o.modified().unwrap_or(done));
    let apart = a.duration_since(b).or_else(|_| b.duration_since(a)).unwrap_or_default().as_secs() > 2;
    if m.is_dir() != o.is_dir() || m.is_file() && (m.len() != o.len() || b > done && apart) {
        out.push(made.to_path_buf());
        return;
    }
    // changed with the same length and date (an encrypted container, a tag of a photo): NTFS knows that something was done to
    // it, and the contents say whether it matters
    if m.is_file() && own.1 && win::touched(src).is_some_and(|x| x > done + std::time::Duration::from_secs(2)) {
        let same = m.len() <= 32 << 20 && std::fs::File::open(made).and_then(|mut a| Ok(crate::dupes::same_bytes(&mut a, &mut std::fs::File::open(src)?))).unwrap_or(false);
        if !same {
            out.push(made.to_path_buf());
        }
    }
}

/// What stands against an undo (`Jobs::check`).
#[derive(Default, Clone, Debug)]
pub struct Checked {
    /// There is no bin for these: they would be deleted for good.
    pub away: Vec<PathBuf>,
    /// Somebody has worked on these since.
    pub changed: Vec<PathBuf>,
    /// The original is gone or has been changed: the last ones there are.
    pub last: Vec<PathBuf>,
    /// It is known what `away` says.
    pub bin: bool,
    /// Everything has been looked at.
    pub all: bool,
}

/// Everything an undo takes away: (path, its contents are not known: another file may have been put into it).
fn taken(u: &Undo, out: &mut Vec<(PathBuf, bool)>) {
    match u {
        Undo::Recycle(v) => out.extend(v.iter().map(|p| (p.clone(), true))),
        // a copy is compared with its original, name by name
        Undo::Copies { made, from } => {
            let same: HashSet<&PathBuf> = from.iter().filter(|s| s.same).map(|s| &s.made).collect();
            out.extend(made.iter().map(|p| (p.clone(), !same.contains(p))));
        }
        Undo::Steps(v) => v.iter().for_each(|u| taken(u, out)),
        _ => {}
    }
}

fn look(u: &Undo, done: SystemTime, stop: &AtomicBool, out: &Mutex<Checked>) {
    fn walk(p: &std::path::Path, t: SystemTime, exact: bool, strange: bool, top: bool, stop: &AtomicBool, out: &mut Vec<PathBuf>) {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(m) = std::fs::symlink_metadata(p) else { return };
        // put there afterwards: moved from the same drive, a file keeps all its dates, but NTFS knows
        let late = || exact && strange && !top && win::touched(p).is_some_and(|x| x > t + std::time::Duration::from_secs(2));
        if m.is_dir() && !m.file_type().is_symlink() {
            if late() {
                out.push(p.to_path_buf());
                return;
            }
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                walk(&e.path(), t, exact, strange, false, stop, out);
            }
        // a file moved or copied into a folder of ours keeps its old time of change, but is new there
        } else if m.modified().is_ok_and(|x| x > t) || m.created().is_ok_and(|x| x > t) {
            // a date in the future (a camera with a wrong clock) came with the file and says nothing
            if !exact || win::touched(p).is_none_or(|x| x > t) {
                out.push(p.to_path_buf());
            }
        } else if late() {
            out.push(p.to_path_buf());
        }
    }
    fn all<'a>(u: &'a Undo, out: &mut Vec<&'a Source>) {
        match u {
            Undo::Copies { from, .. } => out.extend(from),
            Undo::Steps(v) => v.iter().for_each(|u| all(u, out)),
            _ => {}
        }
    }
    let (mut v, mut from) = (Vec::new(), Vec::new());
    taken(u, &mut v);
    all(u, &mut from);
    let mut rooms = Default::default();
    let away = v.iter().take_while(|_| !stop.load(Ordering::Relaxed)).filter(|p| win::no_way_back_by(&p.0, &mut rooms).is_some()).map(|p| p.0.clone()).collect();
    if stop.load(Ordering::Relaxed) {
        return;
    }
    {
        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
        (o.away, o.bin) = (away, true);
    }
    // what came into a copied folder by this same entry has an original of its own
    let own: HashSet<&PathBuf> = from.iter().map(|s| &s.made).collect();
    let mut last = Vec::new();
    let mut exacts: std::collections::HashMap<PathBuf, bool> = Default::default();
    // files of one name, one in place of another: the undo has the newest first, and that one stands there now. The originals of
    // the earlier ones are other files (until 0.57 “the last copy” was said of a file whose original is there)
    let mut stands = HashSet::new();
    for s in &from {
        // (an archive has many originals at once, and each of them counts)
        if s.same && !stands.insert(s.made.to_string_lossy().to_lowercase()) {
            continue;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // the drive of the originals is asked once for a folder: NTFS of this PC, or not
        let dir = s.src.parent().unwrap_or(&s.src).to_path_buf();
        let exact = *exacts.entry(dir).or_insert_with(|| win::exact_times(&s.src));
        last_ones_in(s, done, &own, exact, stop, &mut last);
    }
    last.dedup();
    out.lock().unwrap_or_else(|e| e.into_inner()).last = last;
    let mut changed = Vec::new();
    for (p, strange) in &v {
        // the clock of a memory stick counts by two seconds, that of a server may be another one
        let exact = win::exact_times(p);
        let slack = if exact { 0 } else { 2 };
        walk(p, done + std::time::Duration::from_secs(slack), exact, *strange, true, stop, &mut changed);
    }
    // the copy has been worked on and the original stands there as it was: it is “changed since”, and “the original is gone or
    // another one now” would not be true (until 0.58.1 the same names stood there twice)
    let edited: HashSet<&PathBuf> = changed.iter().collect();
    let kept = |p: &PathBuf| {
        // not “by the end of the work”: the original may have been changed while the rest was still being copied. And only by the
        // clock of this PC, that of a server may be slow
        let Some(when) = std::fs::metadata(p).and_then(|m| m.created()).ok().map(|t| t.min(done)) else { return false };
        edited.contains(p)
            && win::exact_times(p)
            && from.iter().filter(|s| s.same).find_map(|s| p.strip_prefix(&s.made).ok().map(|r| if r.as_os_str().is_empty() { s.src.clone() } else { s.src.join(r) })).is_some_and(|src| {
                win::exact_times(&src) && std::fs::metadata(&src).is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t <= when)) && win::touched(&src).is_some_and(|t| t <= when)
            })
    };
    // (a copy of the list: the window may read it at any moment)
    let last = out.lock().unwrap_or_else(|e| e.into_inner()).last.clone();
    let last = last.into_iter().filter(|p| stop.load(Ordering::Relaxed) || !kept(p)).collect();
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    o.last = last;
    o.changed = changed;
    o.all = !stop.load(Ordering::Relaxed);
}

impl Undo {
    /// The undo of several things done one after another (`v` — in that order): the last one first, neighbours of a kind
    /// together, what is only said at the end.
    pub fn chain(v: Vec<Undo>) -> Option<Undo> {
        let (mut steps, mut lost): (Vec<Undo>, Vec<PathBuf>) = (Vec::new(), Vec::new());
        for u in v.into_iter().rev().flat_map(|u| if let Undo::Steps(v) = u { v } else { vec![u] }) {
            match (steps.last_mut(), u) {
                (_, Undo::Lost(l)) => lost.extend(l),
                (Some(Undo::Copies { made, from }), Undo::Copies { made: m, from: f }) => {
                    made.extend(m);
                    from.extend(f);
                }
                // the same place twice: what stood there before has no way back (`Lost`), there is nothing more to move
                (Some(Undo::MoveBack(a)), Undo::MoveBack(b)) => {
                    let had: HashSet<PathBuf> = a.iter().map(|x| x.0.clone()).collect();
                    a.extend(b.into_iter().filter(|x| !had.contains(&x.0)));
                }
                (_, u) => steps.push(u),
            }
        }
        if !lost.is_empty() {
            steps.push(Undo::Lost(lost));
        }
        if steps.len() > 1 { Some(Undo::Steps(steps)) } else { steps.pop() }
    }

    /// The files made, each from all of `src` (`same` — see `Source`).
    pub fn made(made: Vec<PathBuf>, src: &[PathBuf]) -> Option<Undo> {
        let from = made.iter().flat_map(|m| src.iter().map(|s| Source { made: m.clone(), src: s.clone(), same: false })).collect();
        (!made.is_empty()).then_some(Undo::Copies { made, from })
    }

    /// The same undo, but what is taken away has come out of `src`.
    pub fn out_of(self, src: &std::path::Path) -> Undo {
        match self {
            Undo::Recycle(v) | Undo::Copies { made: v, .. } => {
                let from = v.iter().map(|m| Source { made: m.clone(), src: src.to_path_buf(), same: false }).collect();
                Undo::Copies { made: v, from }
            }
            Undo::Steps(v) => Undo::Steps(v.into_iter().map(|u| u.out_of(src)).collect()),
            u => u,
        }
    }

    pub fn run(self) -> Result<(), String> {
        match self {
            Undo::Recycle(v) | Undo::Copies { made: v, .. } => {
                let v: Vec<PathBuf> = v.into_iter().filter(|p| p.exists()).collect();
                if v.is_empty() {
                    Ok(())
                } else {
                    crate::copier::delete(&v, false)
                }
            }
            Undo::Restore(v, since) => crate::recycle::restore_deleted(&v, since),
            Undo::Steps(v) => {
                // what only says something says it at the end; the rest goes back all the same
                let mut said: Vec<String> = Vec::new();
                for u in v {
                    crate::copier::go_on();
                    // (until 0.59 a step that failed kept the files after it in the Recycle Bin, and the undo could not be repeated)
                    if let Err(e) = u.run() {
                        said.push(e);
                        if crate::copier::stopped() {
                            break;
                        }
                    }
                }
                if said.is_empty() { Ok(()) } else { Err(said.join("; ")) }
            }
            Undo::Twice(v) => {
                let left: Vec<PathBuf> = v.into_iter().filter(|(copy, orig)| !one_of_two(copy, orig)).map(|(copy, _)| copy).collect();
                if left.is_empty() {
                    return Ok(());
                }
                Err(crate::tr!("Другу копію залишено, бо вона вже не така, як оригінал, або зайнята: {}", crate::app::what_of(&left)))
            }
            Undo::Folders(v) => v.iter().try_for_each(|d| std::fs::create_dir_all(d)).map_err(|e| crate::model::io_err(&e)),
            Undo::Empty(mut v) => {
                v.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
                // (one that somebody has put something into stays, and that is right)
                v.iter().for_each(|d| drop(std::fs::remove_dir(d)));
                Ok(())
            }
            Undo::Gone(v) => Err(crate::tr!("Видалено назавжди, повернути не можна: {}", crate::app::what_of(&v))),
            Undo::Lost(v) => {
                let names: Vec<String> = v.iter().take(4).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
                let more = if v.len() > names.len() { format!(" … +{}", v.len() - names.len()) } else { String::new() };
                Err(crate::tr!("Старих версій замінених файлів немає: Кошик їх не прийняв ({})", format!("{}{more}", names.join(", "))))
            }
            Undo::MoveBack(v) => {
                // neighbours by the destination folder; the order stays: a file goes out of a folder before the folder goes
                let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
                for (now, dir) in v {
                    match groups.last_mut().filter(|g| g.0 == dir) {
                        Some(g) => g.1.push(now),
                        None => groups.push((dir, vec![now])),
                    }
                }
                let mut errs: Vec<String> = Vec::new();
                for (dir, files) in groups {
                    crate::copier::go_on();
                    // the folder may have gone with the move
                    let r = std::fs::create_dir_all(&dir).map_err(|e| crate::model::io_err(&e));
                    // by Teka itself: Windows would open its own window and its own questions
                    if let Err(e) = r.and_then(|_| crate::copier::run(files, dir, true)) {
                        errs.push(e);
                        // one that does not go back must not keep the others
                        if crate::copier::stopped() {
                            break;
                        }
                    }
                }
                if errs.is_empty() { Ok(()) } else { Err(errs.join("; ")) }
            }
            Undo::MoveTo(v) => {
                let mut errs: Vec<String> = Vec::new();
                for (now, was) in v {
                    crate::copier::go_on();
                    let r = std::fs::create_dir_all(was.parent().unwrap_or(&was)).map_err(|e| crate::model::io_err(&e));
                    if let Err(e) = r.and_then(|_| crate::copier::back(&now, &was)) {
                        errs.push(e);
                        if crate::copier::stopped() {
                            break;
                        }
                    }
                }
                if errs.is_empty() { Ok(()) } else { Err(errs.join("; ")) }
            }
            Undo::Rename(v) => {
                let (done, wrong) = crate::rename::execute(&v);
                renamed(done);
                wrong.map_or(Ok(()), Err)
            }
            Undo::Attrs(v) => {
                for (p, a, m, c) in v {
                    win::set_attrs(&p, a)?;
                    win::set_times(&p, m, c)?;
                }
                Ok(())
            }
            Undo::Meta(v) => {
                for (p, old) in v {
                    win::write_meta(&p, &old)?;
                }
                Ok(())
            }
        }
    }
}

/// Number, title, details, work.
type Job = (u64, String, String, Work);
type Work = Box<dyn FnOnce() -> Result<Option<Undo>, String> + Send>;

#[derive(Clone, PartialEq)]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed(String),
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    /// Operations with servers (FTP, SFTP, WebDAV, clouds) have their own queue and thread (0.44.11): a server that
    /// has gone silent (the computer fell asleep) holds a job until the timeout, and local operations must not wait
    /// for it.
    net_queue: VecDeque<Job>,
    list: Vec<(u64, String, JobState)>,
    /// (name, details, duration in s, result).
    finished: Vec<(String, String, f32, Result<Option<Undo>, String>, Option<Undo>, SystemTime)>,
}

pub struct JournalEntry {
    /// The places in the log move when old entries go: a question on the screen keeps this number.
    id: u64,
    /// Date “yyyy-mm-dd”.
    pub date: String,
    /// Finish time “hh:mm:ss”.
    pub time: String,
    pub title: String,
    /// Details: from where, to where, what exactly (for the tooltip and CSV).
    pub detail: String,
    /// Duration, s.
    pub secs: f32,
    pub ok: Result<(), String>,
    pub undo: Option<Undo>,
    pub undone: bool,
    /// When it was finished: what has been changed after that is not thrown away without a question.
    done: SystemTime,
}

impl JournalEntry {
    fn new(title: String, detail: String, secs: f32, ok: Result<(), String>, undo: Option<Undo>) -> Self {
        let (date, time) = now();
        JournalEntry { id: 0, date, time, title, detail, secs, ok, undo, undone: false, done: SystemTime::now() }
    }

    /// A CSV line (the separator is “;”, as Excel with Ukrainian settings expects).
    pub fn csv(&self) -> String {
        let res = match &self.ok {
            Ok(()) if self.undone => crate::i18n::t("скасовано").to_string(),
            Ok(()) => crate::i18n::t("успішно").to_string(),
            Err(e) => crate::tr!("помилка: {e}", e),
        };
        [self.date.as_str(), &self.time, &format!("{:.1}", self.secs).replace('.', ","), &self.title, &self.detail.replace('\n', " | "), &res].iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(";")
    }
}

/// Excel takes a cell that begins with “=” for a formula, and a file may be called so by anybody: with an apostrophe it stays a text.
pub fn no_formula(s: &str) -> std::borrow::Cow<'_, str> {
    let odd = s.starts_with(['=', '@']) || s.starts_with(['+', '-']) && s.contains(['(', '|', '!']);
    if odd { format!("'{s}").into() } else { s.into() }
}

/// A CSV field: in quotes if it contains the separator, quotes or a line break.
pub fn csv_field(s: &str) -> String {
    let s = &*no_formula(s);
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub const CSV_HEADER: crate::i18n::TextKey = k!("Дата;Час;Тривалість, с;Операція;Подробиці;Результат");

/// File of the permanent log (`teka-journal.csv` next to the exe); None — do not write (tests).
static LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_log(p: Option<PathBuf>) {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

pub fn log_path() -> Option<PathBuf> {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Append lines to the CSV (with a BOM and a header if the file is new).
pub fn append_csv(path: &std::path::Path, lines: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    let new = !path.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    if new {
        f.write_all("\u{feff}".as_bytes())?;
        writeln!(f, "{}", CSV_HEADER.t())?;
    }
    for l in lines {
        writeln!(f, "{l}")?;
    }
    Ok(())
}

pub struct Jobs {
    st: Arc<(Mutex<State>, Condvar)>,
    /// Undos that wait in the queue: the job, the entry, what it will do. Taken out of the queue they are possible again.
    undoing: Vec<(u64, u64, Arc<Mutex<Option<Undo>>>)>,
    next: AtomicU64,
    pub journal: Vec<JournalEntry>,
    /// Filter of the log (text in the name or details).
    pub filter: String,
    /// Show only errors.
    pub errors_only: bool,
}

pub enum JobsOut {
    Undo(usize),
    Status(String),
}

impl Jobs {
    pub fn new(ctx: egui::Context) -> Self {
        let st: Arc<(Mutex<State>, Condvar)> = Arc::default();
        for net in [false, true] {
            let (s2, ctx) = (st.clone(), ctx.clone());
            std::thread::Builder::new().name(if net { "jobs-net" } else { "jobs" }.into()).spawn(move || worker(s2, ctx, net)).expect("thread");
        }
        Jobs { st, undoing: Vec::new(), next: AtomicU64::new(1), journal: Vec::new(), filter: String::new(), errors_only: false }
    }
}

fn worker(s2: Arc<(Mutex<State>, Condvar)>, ctx: egui::Context, net: bool) {
    win::com_init();
    let (m, cv) = &*s2;
    loop {
        let (id, title, detail, work) = {
            let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let q = if net { &mut s.net_queue } else { &mut s.queue };
                if let Some(j) = q.pop_front() {
                    break j;
                }
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        set_state(&s2, id, JobState::Running);
        ctx.request_repaint();
        let t0 = Instant::now();
        crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()).take();
        // a fault in one job must not stop all that come after it
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(crate::i18n::t("Збій під час роботи: подробиці — у журналі збоїв").into()));
        // what a stopped copy has made can be taken back too
        let part = crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()).take();
        let secs = t0.elapsed().as_secs_f32();
        set_state(&s2, id, match &r {
            Ok(_) => JobState::Done,
            Err(e) => JobState::Failed(e.clone()),
        });
        m.lock().unwrap_or_else(|e| e.into_inner()).finished.push((title, detail, secs, r, part, SystemTime::now()));
        ctx.request_repaint();
    }
}

impl Jobs {

    /// Put a job into the queue.
    pub fn submit(&self, title: impl Into<String>, work: impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        self.submit_d(title, String::new(), work);
    }

    /// Put a job into the queue with details for the log (from where, to where).
    pub fn submit_d(&self, title: impl Into<String>, detail: String, work: impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        self.enqueue(false, title.into(), detail, Box::new(work));
    }

    /// A job with a server (FTP, SFTP, WebDAV, clouds) — into a separate queue, so that a server that does not
    /// respond does not hold up local operations.
    pub fn submit_net(&self, title: impl Into<String>, work: impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        self.enqueue(true, title.into(), String::new(), Box::new(work));
    }

    fn enqueue(&self, net: bool, title: String, detail: String, work: Work) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (m, cv) = &*self.st;
        let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
        s.list.push((id, title.clone(), JobState::Queued));
        if s.list.len() > 30 {
            let done = s.list.iter().position(|j| matches!(j.2, JobState::Done | JobState::Failed(_)));
            if let Some(i) = done {
                s.list.remove(i);
            }
        }
        if net { &mut s.net_queue } else { &mut s.queue }.push_back((id, title, detail, work));
        // two threads wait for the same variable — wake both, otherwise the wrong one may wake up
        cv.notify_all();
        id
    }

    /// Log an operation done without the queue (e.g. a rename).
    pub fn record(&mut self, title: impl Into<String>, undo: Option<Undo>) {
        self.push(JournalEntry::new(title.into(), String::new(), 0.0, Ok(()), undo));
    }

    /// Add an entry to the session log and to the permanent CSV.
    fn push(&mut self, mut e: JournalEntry) {
        e.id = self.next.fetch_add(1, Ordering::Relaxed);
        if let Some(p) = log_path() {
            let _ = append_csv(&p, &[e.csv()]);
        }
        self.journal.push(e);
        if self.journal.len() > 500 {
            self.journal.drain(..self.journal.len() - 500);
        }
    }

    /// Finished jobs → into the log. Returns errors (for the status bar) and whether anything has finished. Finished
    /// jobs: errors for the status bar and (name, error or empty, seconds) for events.
    pub fn poll(&mut self) -> (Vec<String>, Vec<(String, String, f32)>) {
        let done = std::mem::take(&mut self.st.0.lock().unwrap_or_else(|e| e.into_inner()).finished);
        let mut fin = Vec::new();
        let mut errs = Vec::new();
        for (title, detail, secs, r, part, at) in done {
            fin.push((title.clone(), r.as_ref().err().cloned().unwrap_or_default(), secs));
            let (ok, undo) = match r {
                Ok(u) => (Ok(()), u),
                Err(e) => {
                    errs.push(format!("{title}: {e}"));
                    (Err(e), part)
                }
            };
            // the moment of the work, not of this frame: what was changed in between is changed too
            self.push(JournalEntry { done: at, ..JournalEntry::new(title, detail, secs, ok, undo) });
        }
        (errs, fin)
    }

    /// How many jobs are in the queue or running.
    pub fn busy(&self) -> usize {
        self.st.0.lock().unwrap_or_else(|e| e.into_inner()).list.iter().filter(|j| matches!(j.2, JobState::Queued | JobState::Running)).count()
    }

    /// Names of the jobs waiting in the queue (for the copy progress window).
    pub fn queued_titles(&self) -> Vec<String> {
        self.st.0.lock().unwrap_or_else(|e| e.into_inner()).list.iter().filter(|j| j.2 == JobState::Queued).map(|j| j.1.clone()).collect()
    }

    pub fn running_title(&self) -> Option<String> {
        self.st.0.lock().unwrap_or_else(|e| e.into_inner()).list.iter().find(|j| j.2 == JobState::Running).map(|j| j.1.clone())
    }

    fn cancel(&mut self, id: u64) {
        let gone: Vec<Job> = {
            let mut s = self.st.0.lock().unwrap_or_else(|e| e.into_inner());
            let mut gone = Vec::new();
            let s = &mut *s;
            for q in [&mut s.queue, &mut s.net_queue] {
                while let Some(i) = q.iter().position(|j| j.0 == id) {
                    gone.extend(q.remove(i));
                }
            }
            if gone.is_empty() {
                return; // it has just begun
            }
            s.list.retain(|j| j.0 != id);
            gone
        };
        // (what a job tells when it is thrown away is told without the lock)
        drop(gone);
        if let Some(i) = self.undoing.iter().position(|u| u.0 == id) {
            let (_, entry, undo) = self.undoing.remove(i);
            let undo = undo.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let (Some(e), Some(u)) = (self.journal.iter_mut().find(|e| e.id == entry), undo) {
                (e.undo, e.undone) = (Some(u), false);
            }
        }
    }

    /// The number of an entry of the log, and where the entry with a number stands now.
    pub fn id(&self, i: usize) -> u64 {
        self.journal.get(i).map_or(0, |e| e.id)
    }

    pub fn place(&self, id: u64) -> Option<usize> {
        self.journal.iter().position(|e| e.id == id)
    }

    /// The last operation that can be undone.
    pub fn last_undoable(&self) -> Option<usize> {
        self.journal.iter().rposition(|j| j.undo.is_some() && !j.undone)
    }

    /// Files that this undo would throw away although somebody has worked on them since.
    /// The name of an entry, for the question before its undo.
    pub fn title(&self, i: usize) -> String {
        self.journal.get(i).map(|e| e.title.clone()).unwrap_or_default()
    }

    /// What stands against the undo of this entry. Looked at beside the window: a server that does not answer, or very many
    /// files, must not stop it. What has not been looked at in time is said, not passed over (until 0.56.5 it was).
    pub fn check(&self, i: usize) -> Checked {
        let Some((u, done)) = self.journal.get(i).and_then(|e| Some((e.undo.clone()?, e.done))) else { return Checked { bin: true, all: true, ..Default::default() } };
        let (stop, out) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Checked::default())));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut v = Vec::new();
        taken(&u, &mut v);
        let (s, o) = (stop.clone(), out.clone());
        let work = std::thread::Builder::new().name("undo-check".into()).spawn(move || {
            win::com_init();
            look(&u, done, &s, &o);
            let _ = tx.send(());
        });
        #[cfg(not(debug_assertions))]
        let limit = 1500;
        #[cfg(debug_assertions)]
        let limit = std::env::var("TEKA_TEST_SLOW").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
        let ready = work.is_ok() && rx.recv_timeout(std::time::Duration::from_millis(limit)).is_ok();
        stop.store(true, Ordering::Relaxed);
        let mut c = out.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if !ready {
            c.all = false;
        }
        c
    }

    /// Put undoing a log entry into the queue; the title of that job and what it takes back.
    pub fn undo(&mut self, i: usize) -> Option<(String, String)> {
        let e = self.journal.get_mut(i)?;
        let u = Arc::new(Mutex::new(Some(e.undo.take()?)));
        e.undone = true;
        let (what, entry) = (e.title.clone(), e.id);
        let title = crate::tr!("Скасування: {}", what);
        self.undoing.retain(|u| u.2.lock().unwrap_or_else(|e| e.into_inner()).is_some());
        let mine = u.clone();
        let job = self.enqueue(false, title.clone(), String::new(), Box::new(move || {
            let u = mine.lock().unwrap_or_else(|e| e.into_inner()).take();
            u.map_or(Ok(()), Undo::run).map(|_| None)
        }));
        self.undoing.push((job, entry, u));
        Some((title, what))
    }

    /// Content of the “Log” tab of the bottom panel: the queue, the log with a filter, CSV.
    pub fn body(&mut self, ui: &mut egui::Ui, text_focus: &mut bool) -> Option<JobsOut> {
        let mut out = None;
        let pal = crate::theme::pal();
        let list = self.st.0.lock().unwrap_or_else(|e| e.into_inner()).list.clone();
        let active: Vec<_> = list.iter().filter(|j| matches!(j.2, JobState::Queued | JobState::Running)).collect();
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(200.0).hint_text(crate::i18n::t("фільтр журналу")));
            *text_focus |= r.has_focus();
            ui.checkbox(&mut self.errors_only, crate::i18n::t("Лише помилки"));
            ui.separator();
            if crate::menuicons::gbtn(ui, k!("💾 Експорт у CSV…")).on_hover_text(crate::i18n::t("Зберегти записи цього сеансу (з урахуванням фільтра)")).clicked() {
                let name = crate::tr!("Журнал Теки {}.csv", now().0);
                if let Some(p) = win::save_file_dialog(crate::i18n::t("Експорт журналу"), &name, None, &[("CSV (*.csv)", "*.csv")], "csv") {
                    let lines: Vec<String> = self.visible().map(|(_, e)| e.csv()).collect();
                    let _ = std::fs::remove_file(&p);
                    out = Some(JobsOut::Status(match append_csv(&p, &lines) {
                        Ok(()) => crate::tr!("Журнал збережено: {} ({} записів)", p.display(), lines.len()),
                        Err(e) => crate::tr!("Не вдалося зберегти журнал: {e}", crate::model::any_err(&e)),
                    }));
                }
            }
            if let Some(p) = log_path().filter(|p| p.exists()) {
                if crate::menuicons::gbtn(ui, k!("📄 Повний журнал")).on_hover_text(crate::tr!("Усі операції за весь час: {}", p.display())).clicked() {
                    if let Err(e) = win::open(&p) {
                        out = Some(JobsOut::Status(e));
                    }
                }
            }
            if ui.button(crate::i18n::t("Очистити")).on_hover_text(crate::i18n::t("Очистити список цього сеансу (повний журнал лишається)")).clicked() {
                self.journal.clear();
            }
        });
        if !active.is_empty() {
            for (id, title, st) in active {
                ui.horizontal(|ui| {
                    if *st == JobState::Running {
                        ui.add(egui::Spinner::new());
                        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                    } else {
                        if let Some(im) = crate::menuicons::gimage(ui.ctx(), "⏳", pal.dim, 14.0) {
                            ui.add(im);
                        }
                        ui.add(egui::Label::new(RichText::new(title.to_string()).color(pal.dim)).truncate());
                        if ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати з черги")).clicked() {
                            self.cancel(*id);
                        }
                    }
                });
            }
            ui.separator();
        }
        let rows: Vec<usize> = self.visible().map(|(i, _)| i).collect();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if rows.is_empty() {
                ui.weak(if self.journal.is_empty() { crate::i18n::t("Операцій у цьому сеансі ще не було") } else { crate::i18n::t("Нічого не підходить під фільтр") });
            }
            for &i in rows.iter().rev() {
                let e = &self.journal[i];
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&e.time).color(pal.dim).monospace());
                    let dur = if e.secs >= 0.05 { crate::tr!("{:.1} с", e.secs) } else { String::new() };
                    crate::app::label_in(ui, [56.0, 18.0], egui::Label::new(RichText::new(dur).color(pal.dim).monospace()));
                    if e.undo.is_some() && !e.undone && ui.add(crate::menuicons::gbutton(ui, k!("↶ Скасувати")).small()).clicked() {
                        out = Some(JobsOut::Undo(i));
                    }
                    let red = crate::theme::pal().error;
                    let (g, gc, t) = match &e.ok {
                        Ok(()) if e.undone => ("↶", pal.dim, RichText::new(e.title.clone()).color(pal.dim)),
                        Ok(()) => ("✔", ui.visuals().text_color(), RichText::new(e.title.clone())),
                        Err(err) => ("⚠", red, RichText::new(format!("{} — {err}", e.title)).color(red)),
                    };
                    if let Some(im) = crate::menuicons::gimage(ui.ctx(), g, gc, 14.0) {
                        ui.add(im);
                    }
                    let tip = if e.detail.is_empty() { format!("{} {}", e.date, e.time) } else { format!("{} {}
{}", e.date, e.time, e.detail) };
                    ui.add(egui::Label::new(t).truncate()).on_hover_text(tip);
                });
            }
        });
        out
    }

    /// Session entries that pass the filter: (index, entry).
    fn visible(&self) -> impl Iterator<Item = (usize, &JournalEntry)> {
        let f = self.filter.trim().to_lowercase();
        let errs = self.errors_only;
        self.journal.iter().enumerate().filter(move |(_, e)| {
            (!errs || e.ok.is_err()) && (f.is_empty() || e.title.to_lowercase().contains(&f) || e.detail.to_lowercase().contains(&f))
        })
    }
}

fn set_state(st: &Arc<(Mutex<State>, Condvar)>, id: u64, s: JobState) {
    if let Some(j) = st.0.lock().unwrap_or_else(|e| e.into_inner()).list.iter_mut().find(|j| j.0 == id) {
        j.2 = s;
    }
}

/// The current (date “yyyy-mm-dd”, time “hh:mm:ss”).
fn now() -> (String, String) {
    let t = SystemTime::now();
    let sec = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() % 60);
    crate::win::local_parts(t).map(|[y, mo, d, h, m]| (format!("{y}-{mo:02}-{d:02}"), format!("{h:02}:{m:02}:{sec:02}"))).unwrap_or_default()
}

/// Details of an operation for the log: from where and to where, the list of objects (up to 20).
pub fn detail(paths: &[PathBuf], dest: Option<&std::path::Path>) -> String {
    let mut s = String::new();
    if let Some(src) = paths.first().and_then(|p| p.parent()) {
        s.push_str(&crate::tr!("Звідки: {}\n", src.display()));
    }
    if let Some(d) = dest {
        s.push_str(&crate::tr!("Куди: {}\n", d.display()));
    }
    let names: Vec<String> = paths.iter().take(20).map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())).collect();
    s.push_str(&names.join(", "));
    if paths.len() > 20 {
        s.push_str(&crate::tr!(" … (усього {})", paths.len()));
    }
    s
}

/// Copying with our own engine (`copier.rs`): progress, pause, questions about replacing; undo removes the new
/// copies.
pub fn copy_job(paths: Vec<PathBuf>, dest: PathBuf) -> impl FnOnce() -> Result<Option<Undo>, String> + Send {
    move || {
        // received files are copied, not moved: a file moved from the temporary folder would keep its access rights
        let received = paths.first().is_some_and(|p| crate::virtdrop::is_ours(p)).then(|| paths.clone());
        let r = crate::copier::run(paths, dest, false);
        if let Some(p) = received {
            crate::virtdrop::forget(&p);
        }
        r
    }
}

/// Moving: within a volume — by renaming, otherwise by copying and deleting the original.
pub fn move_job(paths: Vec<PathBuf>, dest: PathBuf) -> impl FnOnce() -> Result<Option<Undo>, String> + Send {
    move || crate::copier::run(paths, dest, true)
}

#[cfg(test)]
mod tests {

    /// Folders made for files go when they are empty; one with something of the user in it stays.
    #[test]
    fn empty_folders_go() {
        let d = std::env::temp_dir().join(format!("teka-emptyf-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a\\b")).unwrap();
        std::fs::create_dir_all(d.join("c\\d")).unwrap();
        std::fs::write(d.join("c\\own.txt"), "x").unwrap();
        Undo::Empty(vec![d.join("a"), d.join("a\\b"), d.join("c"), d.join("c\\d")]).run().unwrap();
        assert!(!d.join("a").exists() && !d.join("c\\d").exists() && d.join("c\\own.txt").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A fault in a job does not stop the queue; an undo taken out of the queue can be asked for again.
    #[test]
    fn the_queue_goes_on() {
        let mut j = super::Jobs::new(eframe::egui::Context::default());
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        j.submit("bad", || panic!("on purpose"));
        j.submit("waits", move || {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(20));
            Ok(None)
        });
        j.record("first", Some(super::Undo::Rename(Vec::new())));
        let id = j.id(0);
        j.undo(0).unwrap();
        assert!(j.last_undoable().is_none());
        let queued = j.undoing[0].0;
        j.cancel(queued);
        assert_eq!((j.last_undoable(), j.place(id)), (Some(0), Some(0)));
        tx.send(()).unwrap();
        let t = std::time::Instant::now();
        while j.busy() > 0 && t.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (errs, fin) = j.poll();
        assert_eq!((errs.len(), fin.len()), (1, 2));
        for k in 0..600 {
            j.record(k.to_string(), None);
        }
        assert_eq!(j.place(id), None, "a question about an entry that is gone does nothing");
    }

    /// Moved into a folder that Teka has made: the undo would take it along.
    #[test]
    fn an_old_file_put_into_a_new_folder() {
        use super::*;
        let d = std::env::temp_dir().join("teka-old-in-new");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("new/in")).unwrap();
        std::fs::create_dir_all(d.join("album")).unwrap();
        for f in ["mine.txt", "new/a.txt", "album/b.txt"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let mut j = Jobs::new(egui::Context::default());
        j.push(JournalEntry::new("x".into(), String::new(), 0.0, Ok(()), Some(Undo::Recycle(vec![d.join("new")]))));
        let c = j.check(0);
        assert!(c.all && c.changed.is_empty() && c.last.is_empty(), "{c:?}");
        std::thread::sleep(std::time::Duration::from_millis(2300));
        // a move within the drive leaves all the dates as they were
        std::fs::rename(d.join("mine.txt"), d.join("new/in/mine.txt")).unwrap();
        std::fs::rename(d.join("album"), d.join("new/album")).unwrap();
        let c = j.check(0);
        assert!(c.all && c.changed.len() == 2, "{c:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Packed, split, joined, copied: the original is there — nothing to say; it is gone or another one — these are the last.
    #[test]
    fn the_last_ones_are_named() {
        use super::*;
        let d = std::env::temp_dir().join("teka-last-ones");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("p")).unwrap();
        let f = d.join("f.txt");
        let mut j = Jobs::new(egui::Context::default());
        let all = |u: &Undo, j: &mut Jobs| {
            j.push(JournalEntry::new("x".into(), String::new(), 0.0, Ok(()), Some(u.clone())));
            let c = j.check(j.journal.len() - 1);
            assert!(c.all);
            c.last.len()
        };
        std::fs::write(&f, "0123456789").unwrap();
        let zip = crate::archive::create(std::slice::from_ref(&f), &d.join("a.zip")).unwrap().unwrap();
        let parts = crate::tools::split_file(&f, 4, &d.join("p")).unwrap().unwrap();
        let Undo::Copies { made, .. } = &parts else { panic!("not copies") };
        let made = made.clone();
        assert_eq!(made.len(), 3);
        let joined = crate::tools::join_files(&made, &d.join("j.txt")).unwrap().unwrap();
        let copy = Undo::Copies { made: vec![d.join("j.txt")], from: vec![Source { made: d.join("j.txt"), src: f.clone(), same: true }] };
        for u in [&zip, &parts, &joined, &copy] {
            assert_eq!(all(u, &mut j), 0, "{u:?}");
        }
        std::fs::write(&f, "another").unwrap();
        assert_eq!((all(&copy, &mut j), all(&zip, &mut j)), (1, 0));
        std::fs::remove_file(&f).unwrap();
        assert_eq!((all(&copy, &mut j), all(&zip, &mut j), all(&parts, &mut j)), (1, 1, 3));
        std::fs::remove_file(&made[1]).unwrap();
        assert_eq!(all(&joined, &mut j), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
    /// The copy is changed, the original is as it was: only “changed since”. When the original goes too, it is the last one.
    #[test]
    fn a_changed_copy_is_not_the_last_one() {
        let d = std::env::temp_dir().join(format!("teka-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("in")).unwrap();
        std::fs::create_dir_all(d.join("out")).unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(d.join("in").join(n), "one").unwrap();
            std::fs::write(d.join("out").join(n), "one").unwrap();
        }
        // changed after it had been copied, but before the end of the whole work: the first version is only in the copy
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(d.join("in/b.txt"), "two and more").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let done = SystemTime::now();
        // the drives here count time finely, but an original counts as untouched for 2 s more
        std::thread::sleep(std::time::Duration::from_millis(2300));
        let u = Undo::Copies { made: vec![d.join("out")], from: vec![Source { made: d.join("out"), src: d.join("in"), same: true }] };
        let see = || {
            let out = Mutex::new(Checked::default());
            look(&u, done, &AtomicBool::new(false), &out);
            let c = out.into_inner().unwrap();
            (c.changed.len(), c.last.len())
        };
        std::fs::write(d.join("out/b.txt"), "worked on").unwrap();
        assert_eq!(see(), (1, 1));
        std::fs::write(d.join("in/b.txt"), "one").unwrap();
        std::fs::remove_file(d.join("out/b.txt")).unwrap();
        std::fs::write(d.join("out/a.txt"), "one and more").unwrap();
        assert_eq!(see(), (1, 0));
        std::fs::write(d.join("in/a.txt"), "another").unwrap();
        assert_eq!(see(), (1, 1));
        std::fs::remove_file(d.join("in/a.txt")).unwrap();
        assert_eq!(see(), (1, 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A server that does not respond does not hold up local operations: the server queue has its own thread.
    #[test]
    fn net_queue_does_not_block_local() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        use std::sync::Arc;
        let jobs = Jobs::new(egui::Context::default());
        let (stuck, done) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let s2 = stuck.clone();
        jobs.submit_net("сервер", move || {
            while s2.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None)
        });
        let d2 = done.clone();
        jobs.submit("локальна", move || {
            d2.store(true, Ordering::Relaxed);
            Ok(None)
        });
        let t = Instant::now();
        while !done.load(Ordering::Relaxed) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ok = done.load(Ordering::Relaxed);
        stuck.store(false, Ordering::Relaxed);
        assert!(ok, "локальна операція чекала на серверну");
    }

    use super::*;

    #[test]
    fn csv_lines() {
        let mut e = JournalEntry::new("Копіювання «a;b»".into(), "Звідки: C:\\x\nКуди: D:\\".into(), 1.25, Ok(()), None);
        let l = e.csv();
        assert!(l.ends_with(";успішно"), "{l}");
        assert!(l.contains(";\"Копіювання «a;b»\";"), "{l}");
        assert!(l.contains(";1,2;") || l.contains(";1,3;"), "{l}");
        e.ok = Err("немає \"доступу\"".into());
        assert!(e.csv().ends_with(";\"помилка: немає \"\"доступу\"\"\""), "{}", e.csv());
        let dir = std::env::temp_dir().join("teka-journal-test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("j.csv");
        let _ = std::fs::remove_file(&p);
        append_csv(&p, &[e.csv()]).unwrap();
        append_csv(&p, &[e.csv()]).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.starts_with("\u{feff}Дата;"));
        assert_eq!(t.lines().count(), 3);
        let d = detail(&[PathBuf::from(r"C:\a\1.txt"), PathBuf::from(r"C:\a\2.txt")], Some(std::path::Path::new(r"D:\b")));
        assert_eq!(d, "Звідки: C:\\a\nКуди: D:\\b\n1.txt, 2.txt");
    }

    #[test]
    fn copy_move_and_undo() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-jobs-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("1.txt"), "1").unwrap();
        std::fs::write(b.join("old.txt"), "o").unwrap();
        // moving and bringing back
        let undo = move_job(vec![a.join("1.txt")], b.clone())().unwrap().unwrap();
        assert!(b.join("1.txt").exists() && !a.join("1.txt").exists());
        undo.run().unwrap();
        assert!(a.join("1.txt").exists() && !b.join("1.txt").exists());
        // copying: undo removes only the new copy (through the Recycle Bin — only the plan itself is checked here)
        match copy_job(vec![a.join("1.txt")], b.clone())().unwrap() {
            Some(Undo::Copies { made: v, .. }) => assert_eq!(v, vec![b.join("1.txt")]),
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
