//! Folder synchronization: comparing the left and right pane in the background, a list of differences with an action
//! for every row, carrying it out through the Windows Shell (deleting goes to the Recycle Bin).

use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use eframe::egui::{self, Align, Layout, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::jobs::Undo;
use crate::model::{fmt_size, fmt_time, plural, ATTR_DIRECTORY, ATTR_HIDDEN, ATTR_SYSTEM};

/// A time difference that counts as equal (FAT stores time with a precision of 2 s).
const TIME_TOLERANCE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// New and newer files from the left → to the right.
    Update,
    /// The right side becomes an exact copy of the left one: + overwriting different files, deleting the extra ones
    /// on the right.
    Mirror,
    /// New and newer ones — both ways.
    TwoWay,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffKind {
    OnlyLeft,
    OnlyRight,
    LeftNewer,
    RightNewer,
    /// The same time but a different size/content — or a folder on one side and a file on the other.
    Conflict,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SyncAction {
    Skip,
    ToRight,
    ToLeft,
    DeleteRight,
    DeleteLeft,
}

#[derive(Clone, Debug)]
pub struct Meta {
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub rel: PathBuf,
    pub kind: DiffKind,
    pub left: Option<Meta>,
    pub right: Option<Meta>,
    pub action: SyncAction,
    /// A folder that would be deleted as a whole holds files the comparison does not show: left alone in every mode, only the
    /// user can choose that by hand.
    pub keep: bool,
}

impl Item {
    fn by_mode(&self, mode: Mode) -> SyncAction {
        if self.keep { SyncAction::Skip } else { default_action(self.kind, mode) }
    }

    /// Files that are not shown would be deleted with it.
    fn hides(&self) -> bool {
        self.keep && (self.swaps() || matches!(self.action, SyncAction::DeleteRight | SyncAction::DeleteLeft))
    }

    /// A folder gives way to a file of the same name, or the other way round: the old one is deleted, not only written over.
    fn swaps(&self) -> bool {
        matches!(self.action, SyncAction::ToRight | SyncAction::ToLeft) && matches!((&self.left, &self.right), (Some(l), Some(r)) if l.is_dir != r.is_dir)
    }

    fn valid_actions(&self) -> Vec<SyncAction> {
        let mut v = vec![SyncAction::Skip];
        if self.left.is_some() {
            v.push(SyncAction::ToRight);
        }
        if self.right.is_some() {
            v.push(SyncAction::ToLeft);
        }
        if self.right.is_some() {
            v.push(SyncAction::DeleteRight);
        }
        if self.left.is_some() {
            v.push(SyncAction::DeleteLeft);
        }
        v
    }
}

pub fn default_action(kind: DiffKind, mode: Mode) -> SyncAction {
    use DiffKind::*;
    use SyncAction::*;
    match (mode, kind) {
        (_, OnlyLeft) | (_, LeftNewer) => ToRight,
        (Mode::Update, _) => Skip,
        (Mode::Mirror, OnlyRight) => DeleteRight,
        (Mode::Mirror, _) => ToRight,
        (Mode::TwoWay, OnlyRight) | (Mode::TwoWay, RightNewer) => ToLeft,
        (Mode::TwoWay, Conflict) => Skip,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Opts {
    pub recursive: bool,
    pub content: bool,
    pub hidden: bool,
    /// A difference of exactly 1 hour (± the tolerance) — equal files (daylight saving time, FAT).
    pub ignore_dst: bool,
    /// Compare times with a precision of a minute (FAT, FTP).
    pub ignore_secs: bool,
    /// First delete the extra files, then copy (space on the destination drive).
    pub delete_first: bool,
}

/// A saved synchronization job: a pair of folders, mode, options, filter (a name from the library).
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct SyncTask {
    pub name: String,
    pub left: PathBuf,
    pub right: PathBuf,
    /// 0 — update the right side, 1 — mirror, 2 — both ways.
    pub mode: u8,
    pub recursive: bool,
    pub content: bool,
    pub hidden: bool,
    pub ignore_dst: bool,
    pub ignore_secs: bool,
    pub delete_first: bool,
    pub filter: String,
}

// ---------------------------------------------------------------- comparing

#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    done: AtomicBool,
    dirs: AtomicU64,
    result: Mutex<Option<Compared>>,
}

/// What a comparison has found.
#[derive(Default)]
pub struct Compared {
    pub items: Vec<Item>,
    /// The number of equal files.
    pub same: usize,
    /// Folders that could not be read on one of the sides: nothing is proposed for them.
    pub unread: Vec<PathBuf>,
}

/// A folder: name in lowercase → the item, and the names left out (hidden, not passing the filter).
struct Listing {
    items: HashMap<String, (String, Meta, u32)>,
    left_out: std::collections::HashSet<String>,
}

/// `Err` — the folder has not been read to the end. It must not pass for an empty one: “Mirror” would delete everything on
/// the other side.
fn list(dir: &Path, hidden: bool, flt: Option<&crate::filters::Compiled>) -> std::io::Result<Listing> {
    let mut m = HashMap::new();
    let mut left_out = std::collections::HashSet::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let md = e.metadata()?;
        let a = md.file_attributes();
        let name = e.file_name().to_string_lossy().into_owned();
        if !hidden && a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
            left_out.insert(name.to_lowercase());
            continue;
        }
        let is_dir = a & ATTR_DIRECTORY != 0;
        // the filter applies to files; folders are always walked
        if !is_dir && flt.is_some_and(|f| !f.matches(&crate::filters::Item::from_md(&e.path(), &name, &md, 0, 0))) {
            left_out.insert(name.to_lowercase());
            continue;
        }
        m.insert(
            name.to_lowercase(),
            (name, Meta { size: if is_dir { 0 } else { md.len() }, mtime: md.modified().ok(), is_dir }, a),
        );
    }
    Ok(Listing { items: m, left_out })
}

fn newer(a: Option<SystemTime>, b: Option<SystemTime>, o: &Opts) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    match (a, b) {
        (Some(a), Some(b)) => {
            let d = a.duration_since(b).or_else(|e| Ok::<_, ()>(e.duration())).unwrap();
            let tol = if o.ignore_secs { Duration::from_secs(60) } else { TIME_TOLERANCE };
            let dst = o.ignore_dst && d.as_secs().abs_diff(3600) <= tol.as_secs();
            if d <= tol || dst {
                Equal
            } else if a > b {
                Greater
            } else {
                Less
            }
        }
        _ => Equal,
    }
}

fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let mut ba = vec![0u8; 1 << 16];
    let mut bb = vec![0u8; 1 << 16];
    loop {
        let na = fa.read(&mut ba).unwrap_or(0);
        let mut nb = 0;
        while nb < na {
            match fb.read(&mut bb[nb..na]) {
                Ok(0) | Err(_) => return false,
                Ok(n) => nb += n,
            }
        }
        if na == 0 {
            return fb.read(&mut bb[..1]).map(|n| n == 0).unwrap_or(false);
        }
        if ba[..na] != bb[..na] {
            return false;
        }
    }
}

/// Whether a folder that is on one side only holds something the comparison leaves out (hidden, not passing the filter) or cannot
/// read: then it must not go as a whole.
fn holds_more(d: &Path, hidden: bool, flt: Option<&crate::filters::Compiled>, cancel: &AtomicBool) -> bool {
    match list(d, hidden, flt) {
        Err(_) => true,
        Ok(l) => !l.left_out.is_empty() || l.items.values().any(|(n, m, a)| m.is_dir && a & 0x400 == 0 && !cancel.load(Ordering::Relaxed) && holds_more(&d.join(n), hidden, flt, cancel)),
    }
}

/// Compare two folders.
pub fn compare(left: &Path, right: &Path, o: Opts, mode: Mode, cancel: &AtomicBool, dirs: &AtomicU64, flt: Option<&crate::filters::Compiled>) -> Compared {
    const REPARSE: u32 = 0x400;
    let mut items = Vec::new();
    let mut same = 0usize;
    let mut unread = Vec::new();
    // a folder, and which side it is on alone (`true` — the left one); one that vanishes meanwhile is not that
    let mut stack: Vec<(PathBuf, Option<bool>)> = vec![(PathBuf::new(), None)];
    while let Some((rel, alone)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        dirs.fetch_add(1, Ordering::Relaxed);
        // a folder of one side only that is gone through (`holds_more`): the other side has nothing there
        let side = |root: &Path, is_left: bool| if alone.is_some_and(|a| a != is_left) && crate::win::gone(&root.join(&rel)) { Ok(Listing { items: HashMap::new(), left_out: Default::default() }) } else { list(&root.join(&rel), o.hidden, flt) };
        let (Ok(ll), Ok(rl)) = (side(left, true), side(right, false)) else {
            unread.push(rel);
            continue;
        };
        let (l, r) = (&ll.items, &rl.items);
        // a file left out on one side only is there all the same: it is neither missing nor extra
        let mut keys: Vec<&String> =
            l.keys().filter(|k| !rl.left_out.contains(*k)).chain(r.keys().filter(|k| !l.contains_key(*k) && !ll.left_out.contains(*k))).collect();
        keys.sort();
        let mut subdirs = Vec::new();
        for k in keys {
            let (lm, rm) = (l.get(k), r.get(k));
            let name = lm.or(rm).map(|x| x.0.clone()).unwrap_or_default();
            let path = rel.join(&name);
            let kind = match (lm, rm) {
                (Some(_), None) => DiffKind::OnlyLeft,
                (None, Some(_)) => DiffKind::OnlyRight,
                (Some(a), Some(b)) => {
                    if a.1.is_dir && b.1.is_dir {
                        if o.recursive && a.2 & REPARSE == 0 && b.2 & REPARSE == 0 {
                            subdirs.push((path, None));
                        }
                        continue;
                    }
                    if a.1.is_dir != b.1.is_dir {
                        DiffKind::Conflict
                    } else {
                        let ord = newer(a.1.mtime, b.1.mtime, &o);
                        if a.1.size == b.1.size
                            && (ord == std::cmp::Ordering::Equal
                                || (o.content && same_content(&left.join(&path), &right.join(&path))))
                        {
                            same += 1;
                            continue;
                        }
                        match ord {
                            std::cmp::Ordering::Greater => DiffKind::LeftNewer,
                            std::cmp::Ordering::Less => DiffKind::RightNewer,
                            std::cmp::Ordering::Equal => DiffKind::Conflict,
                        }
                    }
                }
                (None, None) => continue,
            };
            // “Mirror” deleted such a folder as a whole, with the files that the filter had to spare (until 0.56.5)
            let one = lm.or(rm).filter(|x| lm.is_none() != rm.is_none() && x.1.is_dir && x.2 & REPARSE == 0);
            let mut keep = false;
            if one.is_some() && (!o.hidden || flt.is_some()) && holds_more(&if lm.is_some() { left } else { right }.join(&path), o.hidden, flt, cancel) {
                if o.recursive {
                    subdirs.push((path, Some(lm.is_some())));
                    continue;
                }
                keep = true;
            }
            // a file on one side, a folder on the other: it would be deleted as a whole too
            let folder = [(lm, left), (rm, right)].into_iter().find(|(x, _)| kind == DiffKind::Conflict && x.is_some_and(|x| x.1.is_dir && x.2 & REPARSE == 0));
            if folder.is_some_and(|(_, root)| lm.map(|x| x.1.is_dir) != rm.map(|x| x.1.is_dir) && (!o.hidden || flt.is_some()) && holds_more(&root.join(&path), o.hidden, flt, cancel)) {
                keep = true;
            }
            items.push(Item {
                rel: path,
                kind,
                left: lm.map(|x| x.1.clone()),
                right: rm.map(|x| x.1.clone()),
                action: if keep { SyncAction::Skip } else { default_action(kind, mode) },
                keep,
            });
        }
        // in reverse order, so that the walk goes alphabetically
        stack.extend(subdirs.into_iter().rev());
    }
    Compared { items, same, unread }
}

/// The plan: copying both ways and deleting.
#[derive(Clone)]
pub struct Plan {
    /// What stood in the place of every target when the folders were compared, and when that was.
    before: Vec<(PathBuf, Option<Meta>)>,
    at: Option<SystemTime>,
    pub left: PathBuf,
    pub right: PathBuf,
    pub to_right: Vec<(PathBuf, PathBuf)>,
    pub to_left: Vec<(PathBuf, PathBuf)>,
    pub delete: Vec<PathBuf>,
    /// Delete before copying.
    pub delete_first: bool,
}

pub fn plan(left: &Path, right: &Path, items: &[Item]) -> Plan {
    let mut p = Plan { before: Vec::new(), at: None, left: left.to_path_buf(), right: right.to_path_buf(), to_right: Vec::new(), to_left: Vec::new(), delete: Vec::new(), delete_first: false };
    for it in items {
        let (l, r) = (left.join(&it.rel), right.join(&it.rel));
        match it.action {
            SyncAction::ToRight | SyncAction::DeleteRight => p.before.push((r.clone(), it.right.clone())),
            SyncAction::ToLeft | SyncAction::DeleteLeft => p.before.push((l.clone(), it.left.clone())),
            SyncAction::Skip => {}
        }
        match it.action {
            SyncAction::ToRight => p.to_right.push((l, r)),
            SyncAction::ToLeft => p.to_left.push((r, l)),
            SyncAction::DeleteRight => p.delete.push(r),
            SyncAction::DeleteLeft => p.delete.push(l),
            SyncAction::Skip => {}
        }
    }
    p
}

/// Whether `a` is `b` or lies inside of it, by the names. A mirror of a folder in the folder it lies in would delete the original.
fn nested(a: &Path, b: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (a, b) = (low(a), low(b));
    a == b || a.starts_with(&format!("{b}\\"))
}

/// The same by what the drive says: `subst`, a junction, `Z:\` and `\\server`.
fn really_nested(a: &Path, b: &Path) -> bool {
    // (on some servers the roots of two shares have the same number: there it is tried)
    crate::win::file_id(b).is_some_and(|i| a.ancestors().any(|x| crate::win::file_id(x) == Some(i) && (x.parent().is_some() && b.parent().is_some() || crate::copier::same_by_trying(x, b))))
}

/// Whether something else stands there than when the folders were compared. A folder: anything in it made or changed since.
fn changed(p: &Path, was: &Option<Meta>, at: Option<SystemTime>) -> bool {
    fn fresh(d: &Path, at: SystemTime, left: &mut usize) -> bool {
        // what cannot be looked at, or is too much to look at, may have been changed
        let Ok(list) = std::fs::read_dir(d) else { return true };
        list.into_iter().any(|e| {
            *left = left.saturating_sub(1);
            let Some(m) = e.as_ref().ok().and_then(|e| e.metadata().ok()) else { return true };
            let Ok(e) = e else { return true };
            *left == 0 || (m.modified().is_ok_and(|t| t > at) || m.created().is_ok_and(|t| t > at) || m.is_dir() && fresh(&e.path(), at, left))
        })
    }
    match (std::fs::metadata(p).ok(), was) {
        (None, _) => false, // nothing to lose
        (Some(_), None) => true,
        (Some(m), Some(w)) if m.is_dir() || w.is_dir => m.is_dir() != w.is_dir || at.is_some_and(|at| m.modified().is_ok_and(|t| t > at) || fresh(p, at, &mut 200_000)), // (a file moved in keeps its own dates)
        (Some(m), Some(w)) => m.len() != w.size || m.modified().ok() != w.mtime,
    }
}

/// `carry_out` without the targets that have changed since the comparison: they were replaced or deleted with the new contents
/// (until 0.56.4). They are named, and compared anew afterwards.
pub fn execute(p: &Plan) -> (Result<(), String>, Option<Undo>) {
    if really_nested(&p.left, &p.right) || really_nested(&p.right, &p.left) {
        return (Err(crate::i18n::t("Одна тека лежить усередині іншої: так їх не синхронізувати").into()), None);
    }
    let late: Vec<PathBuf> = p.before.iter().filter(|(d, was)| changed(d, was, p.at)).map(|b| b.0.clone()).collect();
    if late.is_empty() {
        return carry_out(p);
    }
    let mut q = p.clone();
    q.to_right.retain(|(_, d)| !late.contains(d));
    q.to_left.retain(|(_, d)| !late.contains(d));
    q.delete.retain(|d| !late.contains(d));
    let (r, undo) = carry_out(&q);
    let note = crate::tr!("Пропущено, бо змінилося після порівняння: {}", crate::app::what_of(&late));
    (Err(r.err().map_or(note.clone(), |e| format!("{note}; {e}"))), undo)
}

/// Carries the plan out; the answer is how to take it back: the new files to the Recycle Bin, the deleted and the replaced
/// ones out of it. Until 0.56.2 a replaced file was gone without a trace, and Ctrl+Z took back whatever came before.
fn carry_out(p: &Plan) -> (Result<(), String>, Option<Undo>) {
    // the time in the entries of the bin may be a little behind the clock
    let since = SystemTime::now() - Duration::from_secs(2);
    let recycle = |v: &[PathBuf]| if v.is_empty() { Ok(()) } else { crate::win::bin_or_away_quietly(v) };
    let pairs = || p.to_right.iter().chain(&p.to_left);
    // new here: these go away on “Undo”
    let fresh: Vec<PathBuf> = pairs().filter(|(_, d)| !d.exists()).map(|(_, d)| d.clone()).collect();
    // a file on one side and a folder with the same name on the other: the old target goes first
    let conflicts: Vec<PathBuf> = pairs().filter(|(s, d)| d.exists() && s.is_dir() != d.is_dir()).map(|(_, d)| d.clone()).collect();
    let _ = recycle(&conflicts);
    // files that will be replaced: into the bin where there is one; from a drive without a bin nothing is deleted for that
    let replaced: Vec<PathBuf> = pairs().filter(|(s, d)| s.is_file() && d.is_file()).map(|(_, d)| d.clone()).collect();
    if !replaced.is_empty() {
        let _ = crate::win::recycle_only(&replaced);
    }
    let had: Vec<PathBuf> = p.delete.iter().filter(|d| d.exists()).cloned().collect();
    let work = || {
        if p.delete_first {
            recycle(&p.delete)?;
        }
        // by the engine of Teka: its questions about files in use, no half-written files, the old ones into the bin
        // (until 0.56.4 by Windows, with a window of its own)
        for (pairs, to) in [(&p.to_right, &p.right), (&p.to_left, &p.left)] {
            crate::copier::run_pairs(pairs.clone(), to)?;
        }
        if !p.delete_first {
            recycle(&p.delete)?;
        }
        Ok(())
    };
    let r = work();
    // what was not copied after all keeps its old version
    let lost: Vec<PathBuf> = replaced.iter().filter(|d| !d.exists()).cloned().collect();
    if !lost.is_empty() {
        let _ = crate::recycle::restore_deleted(&lost, since);
    }
    let binned = crate::recycle::deleted_since(since);
    let back: Vec<PathBuf> = conflicts.iter().chain(&replaced).chain(&p.delete).filter(|d| binned.iter().any(|i| i.orig == **d)).cloned().collect();
    // a replaced file is taken away only when its old version can come back
    let mut away: Vec<PathBuf> = fresh.into_iter().filter(|d| d.exists()).collect();
    away.extend(conflicts.iter().chain(&replaced).filter(|d| d.exists() && back.contains(d)).cloned());
    let mut steps = Vec::new();
    if !away.is_empty() {
        let from = pairs().filter(|(_, d)| away.contains(d)).map(|(s, d)| crate::jobs::Source { made: d.clone(), src: s.clone(), same: true }).collect();
        steps.push(Undo::Copies { made: away, from });
    }
    // where there is no bin the old ones are gone: said by “Undo”, which cannot bring them back
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let over = pairs().filter(|(s, d)| replaced.contains(d) && !back.contains(d) && time(s).is_some() && time(s) == time(d)).map(|(_, d)| d.clone());
    let gone: Vec<PathBuf> = had.iter().filter(|d| !back.contains(d) && !d.exists()).cloned().chain(over).collect();
    if !back.is_empty() {
        steps.push(Undo::Restore(back, since));
    }
    if !gone.is_empty() {
        steps.push(Undo::Lost(gone));
    }
    (r, (!steps.is_empty()).then_some(Undo::Steps(steps)))
}

// ---------------------------------------------------------------- window

pub enum SyncOut {
    Close,
    /// Carry it out (`SyncWin::job`).
    Run,
    /// The same, but these files will be deleted: ask first.
    /// (what is deleted, what of all that disappears cannot be brought back, folders with files that are not shown)
    Ask(Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>),
    /// The synchronization is done: the text for the status bar.
    Done(Result<String, String>),
    /// Save the current options as a job.
    SaveTask(SyncTask),
    /// Move to the bottom panel (true) or back to the window.
    Dock(bool),
}

pub struct SyncWin {
    /// When the comparison began.
    compared_at: Option<SystemTime>,
    pub left: PathBuf,
    pub right: PathBuf,
    mode: Mode,
    opts: Opts,
    items: Vec<Item>,
    same: usize,
    unread: Vec<PathBuf>,
    compared: bool,
    job: Option<Arc<Shared>>,
    exec: Option<Arc<Mutex<Option<Result<(), String>>>>>,
    exec_summary: String,
    /// Compare only files that pass a filter from the library.
    filters: Vec<crate::filters::Filter>,
    filter: Option<usize>,
    task_name: String,
    /// Shown as a tab of the bottom panel, not a separate window.
    pub docked: bool,
}

impl SyncWin {
    /// The current options as a job.
    fn task(&self) -> SyncTask {
        SyncTask {
            name: self.task_name.trim().to_string(),
            left: self.left.clone(),
            right: self.right.clone(),
            mode: match self.mode {
                Mode::Update => 0,
                Mode::Mirror => 1,
                Mode::TwoWay => 2,
            },
            recursive: self.opts.recursive,
            content: self.opts.content,
            hidden: self.opts.hidden,
            ignore_dst: self.opts.ignore_dst,
            ignore_secs: self.opts.ignore_secs,
            delete_first: self.opts.delete_first,
            filter: self.filter.and_then(|i| self.filters.get(i)).map(|f| f.name.clone()).unwrap_or_default(),
        }
    }

    /// Open a saved job.
    pub fn from_task(t: &SyncTask, filters: Vec<crate::filters::Filter>, ctx: &egui::Context) -> Self {
        let mut w = SyncWin::new(t.left.clone(), t.right.clone(), t.hidden, filters, ctx);
        w.mode = match t.mode {
            1 => Mode::Mirror,
            2 => Mode::TwoWay,
            _ => Mode::Update,
        };
        w.opts = Opts { recursive: t.recursive, content: t.content, hidden: t.hidden, ignore_dst: t.ignore_dst, ignore_secs: t.ignore_secs, delete_first: t.delete_first };
        w.filter = w.filters.iter().position(|f| f.name == t.filter);
        w.task_name = t.name.clone();
        w.start_compare(ctx);
        w
    }

    pub fn new(left: PathBuf, right: PathBuf, hidden: bool, filters: Vec<crate::filters::Filter>, ctx: &egui::Context) -> Self {
        let mut w = SyncWin {
            left,
            right,
            mode: Mode::Update,
            compared_at: None,
            opts: Opts { recursive: true, content: false, hidden, ignore_dst: false, ignore_secs: false, delete_first: false },
            items: Vec::new(),
            same: 0,
            unread: Vec::new(),
            compared: false,
            job: None,
            exec: None,
            exec_summary: String::new(),
            filters,
            filter: None,
            task_name: String::new(),
            docked: false,
        };
        w.start_compare(ctx);
        w
    }

    /// Both folders are chosen and they are not the same one.
    fn ready(&self) -> bool {
        !self.left.as_os_str().is_empty() && !self.right.as_os_str().is_empty() && !nested(&self.left, &self.right) && !nested(&self.right, &self.left)
    }

    fn start_compare(&mut self, ctx: &egui::Context) {
        self.compared_at = Some(SystemTime::now());
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        if !self.ready() {
            self.job = None;
            self.items.clear();
            self.compared = false;
            return;
        }
        let sh = Arc::new(Shared::default());
        let (s2, l, r, o, m, c) = (sh.clone(), self.left.clone(), self.right.clone(), self.opts, self.mode, ctx.clone());
        let node = self.filter.and_then(|i| self.filters.get(i)).map(|f| f.root.clone());
        std::thread::spawn(move || {
            if node.as_ref().is_some_and(|n| n.uses_props()) {
                crate::win::com_init();
            }
            let compiled = node.and_then(|n| n.compile().ok());
            let res = compare(&l, &r, o, m, &s2.cancel, &s2.dirs, compiled.as_ref());
            *s2.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            s2.done.store(true, Ordering::Relaxed);
            c.request_repaint();
        });
        self.job = Some(sh);
        self.items.clear();
        self.compared = false;
    }

    fn poll(&mut self) -> Option<SyncOut> {
        if let Some(j) = &self.job {
            if j.done.load(Ordering::Relaxed) {
                if let Some(c) = j.result.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    if !j.cancel.load(Ordering::Relaxed) {
                        (self.items, self.same, self.unread) = (c.items, c.same, c.unread);
                        // the mode may have been changed while the folders were compared: “Update” carried out “Mirror”
                        for it in &mut self.items {
                            it.action = it.by_mode(self.mode);
                        }
                        self.compared = true;
                    }
                }
                self.job = None;
            }
        }
        let finished = self.exec.as_ref().and_then(|e| e.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some(r) = finished {
            self.exec = None;
            return Some(SyncOut::Done(r.map(|_| std::mem::take(&mut self.exec_summary))));
        }
        None
    }

    fn summary(&self) -> (usize, u64, usize, u64, usize) {
        let (mut nr, mut sr, mut nl, mut sl, mut nd) = (0, 0, 0, 0, 0);
        for it in &self.items {
            nd += it.swaps() as usize;
            match it.action {
                SyncAction::ToRight => {
                    nr += 1;
                    sr += it.left.as_ref().map_or(0, |m| m.size);
                }
                SyncAction::ToLeft => {
                    nl += 1;
                    sl += it.right.as_ref().map_or(0, |m| m.size);
                }
                SyncAction::DeleteLeft | SyncAction::DeleteRight => nd += 1,
                SyncAction::Skip => {}
            }
        }
        (nr, sr, nl, sl, nd)
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<SyncOut> {
        let mut out = self.poll();
        if matches!(out, Some(SyncOut::Done(_))) {
            // after the synchronization — show at once what is left
            self.start_compare(ctx);
        }
        let mut open = true;
        let busy = self.job.is_some() || self.exec.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        egui::Window::new(crate::i18n::t("Синхронізація тек"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(egui::vec2(980.0, 560.0).min(ctx.content_rect().size() - egui::vec2(40.0, 70.0)))
            // egui’s own choice is the corner, over the menu
            .default_pos(ctx.content_rect().center() - egui::vec2(980.0, 560.0).min(ctx.content_rect().size() - egui::vec2(40.0, 70.0)) / 2.0)
            .min_size([820.0_f32.min(ctx.content_rect().width() - 16.0), 320.0])
            .show(ctx, |ui| { crate::app::wide(ui, 780.0, |ui| {
                crate::app::dialog_style(ui);
                self.body(ui, ctx, busy, &mut out);
}) });
        if !open {
            out = Some(SyncOut::Close);
        }
        out
    }

    /// Content for the tab of the bottom panel.
    pub fn panel(&mut self, ui: &mut Ui, ctx: &egui::Context) -> Option<SyncOut> {
        let mut out = self.poll();
        if matches!(out, Some(SyncOut::Done(_))) {
            self.start_compare(ctx);
        }
        let busy = self.job.is_some() || self.exec.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
            ui.set_min_width(900.0);
            self.body(ui, ctx, busy, &mut out);
        });
        out
    }

    fn body(&mut self, ui: &mut Ui, ctx: &egui::Context, busy: bool, out: &mut Option<SyncOut>) {
        {
            {
                let mut recompare = false;
                egui::Grid::new("sync-head").num_columns(3).spacing([12.0, 8.0]).show(ui, |ui| {
                    for (side, dir) in [(k!("Ліворуч:"), &mut self.left), (k!("Праворуч:"), &mut self.right)] {
                        ui.label(side.t());
                        if ui.add_enabled(!busy, egui::Button::new(crate::i18n::t("Вибрати…"))).clicked() {
                            if let Some(d) = crate::install::pick_folder_titled(dir, side.t().trim_end_matches(':')) {
                                *dir = d;
                                recompare = true;
                            }
                        }
                        let name = if dir.as_os_str().is_empty() { "—".into() } else { dir.to_string_lossy() };
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, crate::menuicons::gbutton(ui, k!("⇄ Поміняти сторони"))).clicked() {
                        std::mem::swap(&mut self.left, &mut self.right);
                        recompare = true;
                    }
                    ui.separator();
                    let before = self.mode;
                    ui.radio_value(&mut self.mode, Mode::Update, crate::i18n::t("Оновити праворуч"))
                        .on_hover_text(crate::i18n::t("Скопіювати нові й новіші файли зліва направо"));
                    ui.radio_value(&mut self.mode, Mode::Mirror, crate::i18n::t("Дзеркало праворуч"))
                        .on_hover_text(crate::i18n::t("Праворуч стане точною копією лівої: відмінне перезаписується, зайве — у Кошик"));
                    ui.radio_value(&mut self.mode, Mode::TwoWay, crate::i18n::t("В обидва боки"))
                        .on_hover_text(crate::i18n::t("Нові й новіші файли копіюються в обидва боки"));
                    let modes = [
                        (k!("Оновити праворуч"), k!("Скопіювати нові й новіші файли зліва направо")),
                        (k!("Дзеркало праворуч"), k!("Праворуч стане точною копією лівої: відмінне перезаписується, зайве — у Кошик")),
                        (k!("В обидва боки"), k!("Нові й новіші файли копіюються в обидва боки")),
                    ];
                    let all: Vec<String> = modes.iter().map(|(a, b)| format!("{}: {}", a.t(), b.t())).collect();
                    crate::app::help_mark(ui, &all.join("\n"));
                    if before != self.mode {
                        for it in &mut self.items {
                            it.action = it.by_mode(self.mode);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let o = self.opts;
                    ui.checkbox(&mut self.opts.recursive, crate::i18n::t("У підтеках"));
                    ui.checkbox(&mut self.opts.content, crate::i18n::t("Порівнювати вміст"));
                    crate::app::help_mark(ui, crate::i18n::t("Файли однакового розміру з різною датою перевіряються побайтово"));
                    ui.checkbox(&mut self.opts.hidden, crate::i18n::t("Приховані й системні"));
                    recompare |= o != self.opts;
                    let before = self.filter;
                    let cur = self.filter.and_then(|i| self.filters.get(i)).map_or(crate::i18n::t("усі файли").to_string(), |f| f.name.clone());
                    ui.label(crate::i18n::t("Фільтр:"));
                    egui::ComboBox::from_id_salt("sync-flt").selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.filter, None, crate::i18n::t("усі файли"));
                        for (i, f) in self.filters.iter().enumerate() {
                            ui.selectable_value(&mut self.filter, Some(i), &f.name);
                        }
                    })
                    .response
                    .on_hover_text(crate::i18n::t("Порівнювати лише файли, що проходять збережений фільтр (Інструменти → Бібліотека фільтрів)"));
                    recompare |= before != self.filter;
                    if ui.add_enabled(!busy, crate::menuicons::gbutton(ui, k!("🔍 Порівняти знову"))).clicked() {
                        recompare = true;
                    }
                });
                ui.horizontal(|ui| {
                    let o = self.opts;
                    ui.checkbox(&mut self.opts.ignore_dst, crate::i18n::t("Ігнорувати різницю в 1 год"));
                    crate::app::help_mark(ui, crate::i18n::t("Літній час, флешки з FAT: файли, що відрізняються рівно на годину, вважаються однаковими"));
                    ui.checkbox(&mut self.opts.ignore_secs, crate::i18n::t("Ігнорувати секунди")).on_hover_text(crate::i18n::t("Час порівнюється з точністю до хвилини (FAT, FTP)"));
                    ui.checkbox(&mut self.opts.delete_first, crate::i18n::t("Спершу видалити зайве"));
                    crate::app::help_mark(ui, crate::i18n::t("У «Дзеркалі»: видалити зайве перед копіюванням — якщо на диску мало місця"));
                    recompare |= (o.ignore_dst, o.ignore_secs) != (self.opts.ignore_dst, self.opts.ignore_secs);
                    ui.separator();
                    ui.add(egui::TextEdit::singleline(&mut self.task_name).desired_width(170.0).hint_text(crate::i18n::t("назва завдання")));
                    if ui.add_enabled(self.ready() && !self.task_name.trim().is_empty(), egui::Button::new(crate::i18n::t("Зберегти завдання"))).on_hover_text(crate::i18n::t("Пара тек, режим, параметри й фільтр — у меню «Інструменти → Завдання синхронізації»")).clicked() {
                        *out = Some(SyncOut::SaveTask(self.task()));
                    }
                });
                if recompare {
                    self.start_compare(ctx);
                }
                ui.separator();

                if !self.ready() {
                    ui.add_space(16.0);
                    ui.vertical_centered(|ui| ui.label(RichText::new(if nested(&self.left, &self.right) != nested(&self.right, &self.left) { crate::i18n::t("Одна тека лежить усередині іншої: так їх не синхронізувати") } else { crate::i18n::t("Виберіть дві різні теки, щоб порівняти їх") }).size(16.0).color(crate::theme::pal().status)));
                    ui.add_space(16.0);
                } else if let Some(j) = &self.job {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::tr!("Порівнюю… переглянуто {}", plural(j.dirs.load(Ordering::Relaxed) as usize, crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек"))));
                        if crate::menuicons::gbtn(ui, k!("⏹ Зупинити")).clicked() {
                            j.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                } else if self.compared && self.items.is_empty() && self.unread.is_empty() {
                    ui.add_space(16.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(crate::tr!("Теки однакові ({})", plural(self.same, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")))).size(16.0))
                    });
                    ui.add_space(16.0);
                } else if self.compared {
                    if !self.unread.is_empty() {
                        let names: Vec<String> = self.unread.iter().take(20).map(|p| if p.as_os_str().is_empty() { "\\".into() } else { p.display().to_string() }).collect();
                        ui.add(egui::Label::new(RichText::new(crate::tr!("⚠ Не вдалося прочитати: {}. Там нічого не буде скопійовано чи видалено.", plural(self.unread.len(), crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек")))).color(crate::theme::pal().error)))
                            .on_hover_text(names.join("\n"));
                    }
                    self.table(ui);
                }

                ui.separator();
                let (nr, sr, nl, sl, nd) = self.summary();
                ui.horizontal(|ui| {
                    let mut parts = Vec::new();
                    if nr > 0 {
                        parts.push(format!("→ {} ({})", nr, fmt_size(sr)));
                    }
                    if nl > 0 {
                        parts.push(format!("← {} ({})", nl, fmt_size(sl)));
                    }
                    if nd > 0 {
                        parts.push(crate::tr!("у Кошик: {nd}", nd));
                    }
                    let total = self.items.iter().filter(|i| i.action != SyncAction::Skip).count();
                    if self.compared {
                        ui.label(crate::tr!("Відмінностей: {} · однакових: {}{}", self.items.len(), self.same, if parts.is_empty() { String::new() } else { format!(" · {}", parts.join(" · ")) }));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(crate::i18n::t("Закрити")).clicked() {
                            *out = Some(SyncOut::Close);
                        }
                        let (t, tip) = if self.docked { (k!("↗ Окремим вікном"), crate::i18n::t("Показати синхронізацію окремим вікном")) } else { (k!("⬇ У нижню панель"), crate::i18n::t("Показати синхронізацію вкладкою нижньої панелі поруч із пошуком і журналом")) };
                        if crate::menuicons::gbtn(ui, t).on_hover_text(tip).clicked() {
                            *out = Some(SyncOut::Dock(!self.docked));
                        }
                        if self.exec.is_some() {
                            ui.add(egui::Spinner::new());
                            ui.label(crate::i18n::t("Синхронізую…"));
                        } else if ui
                            .add_enabled(total > 0 && !busy && self.ready(), crate::app::main_button(crate::tr!("▶ Синхронізувати ({total})", total).trim_start_matches('▶')))
                            .clicked()
                        {
                            let (gone, lost) = (self.to_delete(), self.lost());
                            *out = Some(if gone.is_empty() && lost.is_empty() { SyncOut::Run } else { SyncOut::Ask(gone, lost, self.items.iter().filter(|i| i.hides()).map(|i| i.rel.clone()).collect()) });
                        }
                    });
                });
            }
        }
    }

    pub fn works(&self) -> bool {
        self.exec.is_some()
    }

    /// What will go to the Recycle Bin.
    fn to_delete(&self) -> Vec<PathBuf> {
        let mut v = plan(&self.left, &self.right, &self.items).delete;
        v.extend(self.items.iter().filter(|i| i.swaps()).map(|i| if i.action == SyncAction::ToRight { &self.right } else { &self.left }.join(&i.rel)));
        v
    }

    /// What will be deleted or replaced and could not be brought back.
    fn lost(&self) -> Vec<PathBuf> {
        let p = plan(&self.left, &self.right, &self.items);
        // (a side that does not answer: all of its files may be lost)
        let silent: Vec<&Path> = [&self.left, &self.right].into_iter().filter(|r| crate::win::stands(r).is_none()).map(|r| r.as_path()).collect();
        let dead = |d: &Path| silent.iter().any(|r| d.starts_with(r));
        let (mut lost, ask): (Vec<PathBuf>, Vec<PathBuf>) = p.delete.iter().chain(p.to_right.iter().chain(&p.to_left).map(|(_, d)| d)).cloned().partition(|d| dead(d));
        lost.extend(crate::win::lost_of(&ask.into_iter().filter(|d| d.exists()).collect::<Vec<_>>()));
        lost
    }

    /// The synchronization as a job for the queue: its title, details, and the work.
    pub fn job(&mut self) -> (String, String, impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        let mut p = plan(&self.left, &self.right, &self.items);
        p.at = self.compared_at;
        p.delete_first = self.opts.delete_first;
        let slot: Arc<Mutex<Option<Result<(), String>>>> = Arc::default();
        let s2 = slot.clone();
        self.exec = Some(slot);
        let mut parts = Vec::new();
        if !p.to_right.is_empty() {
            parts.push(format!("→ {}", p.to_right.len()));
        }
        if !p.to_left.is_empty() {
            parts.push(format!("← {}", p.to_left.len()));
        }
        if !p.delete.is_empty() {
            parts.push(crate::tr!("у Кошик {nd}", p.delete.len()));
        }
        self.exec_summary = crate::tr!("Синхронізовано: {}", parts.join(", "));
        let all: Vec<PathBuf> = p.to_right.iter().chain(&p.to_left).map(|x| x.1.clone()).chain(p.delete.iter().cloned()).collect();
        let name = |d: &Path| d.file_name().map_or_else(|| d.display().to_string(), |n| n.to_string_lossy().into_owned());
        let title = crate::tr!("Синхронізація «{}» і «{}»: {}", name(&self.left), name(&self.right), parts.join(", "));
        // taken out of the queue the work tells so too, or the window would wait for good
        struct Told(Arc<Mutex<Option<Result<(), String>>>>, bool);
        impl Drop for Told {
            fn drop(&mut self) {
                if !self.1 {
                    *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(crate::i18n::t("Скасовано").into()));
                }
            }
        }
        let told = Told(s2.clone(), false);
        (title, crate::jobs::detail(&all, None), move || {
            let (r, undo) = execute(&p);
            let mut told = told;
            told.1 = true;
            *s2.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.clone());
            match r {
                Ok(()) => Ok(undo),
                Err(e) => {
                    *crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()) = undo;
                    Err(e)
                }
            }
        })
    }

    fn table(&mut self, ui: &mut Ui) {
        // the room left without the table's header (22) and the row of buttons under it: with less taken off, the window and
        // the table would adjust to one another and grow endlessly
        // (the bottom panel did grow, up to its limit, while its header was taken for 190 px; 0.52)
        let h = (ui.available_height() - if self.docked { 96.0 } else { 80.0 }).max(60.0);
        // all the width that is left goes to the names; resizable columns shrank to their contents instead
        const SIDE: f32 = 190.0;
        // all the buttons are as wide as the widest one in the language in use: with a fixed width “🗑 праворуч” stuck out
        let font = egui::TextStyle::Button.resolve(ui.style());
        let words = [k!("пропустити"), k!("🗑 праворуч"), k!("🗑 ліворуч")].map(|t| ui.painter().layout_no_wrap(crate::menuicons::Caption::from(t).bare().to_string(), font.clone(), egui::Color32::WHITE).size().x);
        let button = (words.into_iter().fold(0.0, f32::max) + 16.0 + ui.spacing().icon_spacing + 2.0 * ui.spacing().button_padding.x).ceil().max(100.0);
        let action = button + 10.0;
        // rows of a list are lower than controls
        let was = ui.spacing().clone();
        ui.spacing_mut().interact_size.y = 18.0;
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.spacing_mut().button_padding.y = 1.0;
        let name = (ui.available_width() - 2.0 * SIDE - action - 3.0 * ui.spacing().item_spacing.x - 14.0).max(200.0);
        TableBuilder::new(ui)
            .striped(true)
            .resizable(false)
            .auto_shrink([false; 2])
            .max_scroll_height(h)
            .min_scrolled_height(h)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::exact(name).clip(true))
            .column(Column::exact(SIDE).clip(true))
            .column(Column::exact(action))
            .column(Column::exact(SIDE).clip(true))
            .header(22.0, |mut h| {
                for t in [crate::i18n::t("Шлях"), crate::i18n::t("Ліворуч"), crate::i18n::t("Дія"), crate::i18n::t("Праворуч")] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).color(crate::theme::pal().dim));
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, self.items.len(), |mut row| {
                    let it = &mut self.items[row.index()];
                    let (icon, color) = match it.kind {
                        DiffKind::OnlyLeft => ("➕", crate::menuicons::tone_color(crate::menuicons::Tone::Blue)),
                        DiffKind::OnlyRight => ("➕", crate::menuicons::tone_color(crate::menuicons::Tone::Purple)),
                        DiffKind::LeftNewer | DiffKind::RightNewer => ("✎", crate::theme::pal().status),
                        DiffKind::Conflict => ("⚠", crate::theme::pal().error),
                    };
                    let is_dir = it.left.as_ref().or(it.right.as_ref()).is_some_and(|m| m.is_dir);
                    let rel = format!("{}{}", it.rel.display(), if is_dir { "\\" } else { "" });
                    let tip = match it.kind {
                        DiffKind::OnlyLeft => crate::i18n::t("Є лише ліворуч"),
                        DiffKind::OnlyRight => crate::i18n::t("Є лише праворуч"),
                        DiffKind::LeftNewer => crate::i18n::t("Ліворуч новіший"),
                        DiffKind::RightNewer => crate::i18n::t("Праворуч новіший"),
                        DiffKind::Conflict => crate::i18n::t("Однаковий час, але різний вміст/розмір (або тека й файл)"),
                    };
                    row.col(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if let Some(im) = crate::menuicons::gimage(ui.ctx(), icon, color, 13.0) {
                            ui.add(im);
                        }
                        ui.add(egui::Label::new(RichText::new(rel).color(color)).truncate()).on_hover_text(tip);
                    });
                    let side = |m: &Option<Meta>, newer: bool| match m {
                        None => RichText::new("—").color(crate::theme::pal().hidden),
                        Some(m) => {
                            let s = if m.is_dir { fmt_time(m.mtime) } else { format!("{}  {}", fmt_size(m.size), fmt_time(m.mtime)) };
                            if newer { RichText::new(s).strong() } else { RichText::new(s).color(crate::theme::pal().dim) }
                        }
                    };
                    let (ln, rn) = (it.kind == DiffKind::LeftNewer, it.kind == DiffKind::RightNewer);
                    row.col(|ui| {
                        ui.label(side(&it.left, ln));
                    });
                    row.col(|ui| {
                        let (txt, c) = match it.action {
                            SyncAction::Skip => (k!("пропустити"), crate::theme::pal().dim),
                            SyncAction::ToRight => (k!("  ───▶  "), crate::menuicons::tone_color(crate::menuicons::Tone::Green)),
                            SyncAction::ToLeft => (k!("  ◀───  "), crate::menuicons::tone_color(crate::menuicons::Tone::Green)),
                            SyncAction::DeleteRight => (k!("🗑 праворуч"), crate::theme::pal().error),
                            SyncAction::DeleteLeft => (k!("🗑 ліворуч"), crate::theme::pal().error),
                        };
                        let r = ui.add(crate::menuicons::gbutton_c(ui, txt, Some(c)).min_size(egui::vec2(button, 18.0)));
                        if r.clicked() {
                            let v = it.valid_actions();
                            let i = v.iter().position(|a| *a == it.action).unwrap_or(0);
                            it.action = v[(i + 1) % v.len()];
                        }
                        r.on_hover_text(crate::i18n::t("Клік — змінити дію"));
                    });
                    row.col(|ui| {
                        ui.label(side(&it.right, rn));
                    });
                });
            });
        *ui.spacing_mut() = was;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window opens with any folders, but compares only two different ones (#14).
    #[test]
    fn compares_two_different_folders() {
        let d = std::env::temp_dir();
        let win = |l: &Path, r: &Path| SyncWin::new(l.to_path_buf(), r.to_path_buf(), false, Vec::new(), &egui::Context::default());
        let none = Path::new("");
        for (l, r) in [(d.as_path(), none), (none, d.as_path()), (none, none), (Path::new("C:\\No\\Such"), Path::new("c:\\no\\such\\"))] {
            let w = win(l, r);
            assert!(!w.ready() && w.job.is_none() && !w.compared, "{l:?} {r:?}");
        }
        assert!(win(Path::new("C:\\No\\Such1"), Path::new("C:\\No\\Such2")).ready());
    }

    /// “Mirror” deletes what the left side does not have. A folder that could not be read, a hidden file or one that does not
    /// pass the filter is not “does not have”.
    #[test]
    fn one_folder_in_the_other() {
        let p = |s: &str| Path::new(s).to_path_buf();
        assert!(nested(&p(r"D:\Photos\2024"), &p(r"d:\photos\")) && !nested(&p(r"D:\Photos"), &p(r"D:\Photos\2024")) && !nested(&p(r"D:\Photos2"), &p(r"D:\Photos")));
        let d = std::env::temp_dir().join(format!("teka-sync-in-{}", std::process::id()));
        let (outer, inner) = (d.join("Photos"), d.join("Photos").join("2024"));
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("a.jpg"), "a").unwrap();
        let mut plan = plan(&inner, &outer, &[]);
        plan.delete = vec![inner.clone()];
        assert!(execute(&plan).0.is_err() && inner.join("a.jpg").is_file());
        // a file moved into a folder that is to go keeps its old dates
        let (from, dir) = (d.join("old.txt"), d.join("extra"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&from, "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let at = SystemTime::now();
        let was = Some(Meta { is_dir: true, size: 0, mtime: None });
        assert!(!changed(&dir, &was, Some(at)));
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::rename(&from, dir.join("old.txt")).unwrap();
        assert!(changed(&dir, &was, Some(at)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mirror_deletes_only_what_is_surely_extra() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("teka-sync-unread-{}", std::process::id()));
        let (l, r) = (d.join("l"), d.join("r"));
        std::fs::create_dir_all(&l).unwrap();
        std::fs::create_dir_all(&r).unwrap();
        for f in ["hidden.txt", "extra.txt"] {
            std::fs::write(r.join(f), "1").unwrap();
        }
        std::fs::OpenOptions::new().write(true).create(true).attributes(ATTR_HIDDEN).open(l.join("hidden.txt")).unwrap();
        let o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let (no, n) = (AtomicBool::new(false), AtomicU64::new(0));
        let c = compare(&l, &r, o, Mode::Mirror, &no, &n, None);
        let got: Vec<_> = c.items.iter().map(|i| (i.rel.to_str().unwrap(), i.action)).collect();
        assert_eq!(got, [("extra.txt", SyncAction::DeleteRight)], "the hidden one on the left is there");
        assert!(c.unread.is_empty());
        // the left side is gone (a drive disconnected), then the right one
        let gone = d.join("no-such");
        for (a, b) in [(&gone, &r), (&r, &gone)] {
            let c = compare(a, b, o, Mode::Mirror, &no, &n, None);
            assert!(c.items.is_empty(), "{:?}", c.items);
            assert_eq!(c.unread, [PathBuf::new()]);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_with_files_left_out_stays() {
        let d = std::env::temp_dir().join(format!("teka-sync-more-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (l, r) = (d.join("l"), d.join("r"));
        std::fs::create_dir_all(&l).unwrap();
        for f in ["extra/a.jpg", "extra/deep/b.txt", "whole/c.jpg"] {
            std::fs::create_dir_all(r.join(f).parent().unwrap()).unwrap();
            std::fs::write(r.join(f), "x").unwrap();
        }
        assert!(crate::win::quiet("attrib").arg("+h").arg(r.join("extra/deep/b.txt")).status().unwrap().success());
        let mut o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let (no, n) = (AtomicBool::new(false), AtomicU64::new(0));
        let c = compare(&l, &r, o, Mode::Mirror, &no, &n, None);
        let mut v: Vec<String> = c.items.iter().map(|i| i.rel.to_string_lossy().replace('\\', "/")).collect();
        v.sort();
        assert!(c.unread.is_empty() && c.items.iter().all(|i| i.action == SyncAction::DeleteRight), "{:?}", c.unread);
        assert_eq!(v, ["extra/a.jpg", "whole"]);
        o.recursive = false;
        let c = compare(&l, &r, o, Mode::Mirror, &no, &n, None);
        assert_eq!(c.items.iter().filter(|i| i.action == SyncAction::Skip).count(), 1);
        // a file on the left, a folder on the right; compared in one mode and changed to another afterwards, as in the window
        o.recursive = true;
        std::fs::write(l.join("extra"), "a file").unwrap();
        for first in [Mode::Update, Mode::Mirror, Mode::TwoWay] {
            let mut c = compare(&l, &r, o, first, &no, &n, None);
            let i = c.items.iter_mut().find(|i| i.rel == Path::new("extra")).unwrap();
            assert!([Mode::Update, Mode::Mirror, Mode::TwoWay].iter().all(|m| i.by_mode(*m) == SyncAction::Skip) && !i.hides());
            i.action = SyncAction::ToRight;
            assert!(i.hides());
        }
        std::fs::remove_file(l.join("extra")).unwrap();
        // everything counts: the folder goes as a whole
        o = Opts { hidden: true, recursive: true, ..o };
        assert_eq!(compare(&l, &r, o, Mode::Mirror, &no, &n, None).items.len(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The mode changed while the folders were compared: the rows are of the mode that is shown.
    #[test]
    fn the_mode_shown_is_the_one_carried_out() {
        let d = std::env::temp_dir().join(format!("teka-sync-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (l, r) = (d.join("l"), d.join("r"));
        for (p, age) in [(&l, 9000), (&r, 0)] {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join("a.txt"), format!("{age}")).unwrap();
            std::fs::File::options().write(true).open(p.join("a.txt")).unwrap().set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        let ctx = egui::Context::default();
        let mut w = SyncWin::new(l, r, false, Vec::new(), &ctx);
        w.mode = Mode::Mirror;
        w.start_compare(&ctx);
        w.mode = Mode::Update;
        let t = std::time::Instant::now();
        while !w.compared && t.elapsed().as_secs() < 20 {
            w.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(w.items.len(), 1);
        assert!(w.items[0].kind == DiffKind::RightNewer && w.items[0].action == SyncAction::Skip);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn compare_and_mirror() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-sync-{}", std::process::id()));
        let (l, r) = (base.join("L"), base.join("R"));
        std::fs::create_dir_all(l.join("sub")).unwrap();
        std::fs::create_dir_all(r.join("sub")).unwrap();
        std::fs::create_dir_all(r.join("зайва")).unwrap();
        std::fs::write(l.join("same.txt"), "1").unwrap();
        std::fs::write(r.join("same.txt"), "1").unwrap();
        std::fs::write(l.join("new.txt"), "лише ліворуч").unwrap();
        std::fs::write(l.join("sub").join("deep.txt"), "новий вміст").unwrap();
        std::fs::write(r.join("sub").join("deep.txt"), "старий").unwrap();
        // the right deep.txt is an hour older
        let old = std::fs::File::options().write(true).open(r.join("sub").join("deep.txt")).unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
        drop(old);
        std::fs::write(r.join("only_r.txt"), "x").unwrap();

        let no = AtomicBool::new(false);
        let d = AtomicU64::new(0);
        let o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let Compared { items, same, unread } = compare(&l, &r, o, Mode::Mirror, &no, &d, None);
        assert!(unread.is_empty());
        assert_eq!(same, 1);
        let get = |n: &str| items.iter().find(|i| i.rel == Path::new(n)).unwrap();
        assert_eq!(get("new.txt").kind, DiffKind::OnlyLeft);
        assert_eq!(get("only_r.txt").action, SyncAction::DeleteRight);
        assert_eq!(get("зайва").kind, DiffKind::OnlyRight);
        assert_eq!(get("sub\\deep.txt").kind, DiffKind::LeftNewer);
        assert_eq!(default_action(DiffKind::OnlyRight, Mode::Update), SyncAction::Skip);
        assert_eq!(default_action(DiffKind::RightNewer, Mode::TwoWay), SyncAction::ToLeft);

        // carry it out (without deletions — so that the test does not litter the Recycle Bin)
        let mut items = items;
        for it in &mut items {
            if matches!(it.action, SyncAction::DeleteRight) {
                it.action = SyncAction::Skip;
            }
        }
        execute(&plan(&l, &r, &items)).0.unwrap();
        assert_eq!(std::fs::read_to_string(r.join("sub").join("deep.txt")).unwrap(), "новий вміст");
        assert!(r.join("new.txt").exists());
        let Compared { items: after, .. } = compare(&l, &r, o, Mode::Update, &no, &d, None);
        assert!(after.iter().all(|i| i.kind == DiffKind::OnlyRight), "{after:?}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn dst_and_seconds() {
        let t = SystemTime::now();
        let mut o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let hour = Some(t + Duration::from_secs(3600));
        assert_eq!(newer(hour, Some(t), &o), std::cmp::Ordering::Greater);
        o.ignore_dst = true;
        assert_eq!(newer(hour, Some(t), &o), std::cmp::Ordering::Equal);
        assert_eq!(newer(Some(t + Duration::from_secs(40)), Some(t), &o), std::cmp::Ordering::Greater);
        o.ignore_secs = true;
        assert_eq!(newer(Some(t + Duration::from_secs(40)), Some(t), &o), std::cmp::Ordering::Equal);
    }

    #[test]
    fn compare_with_filter() {
        use crate::filters::{Cond, Field, Node, Op};
        let base = std::env::temp_dir().join(format!("teka-syncf-{}", std::process::id()));
        let (l, r) = (base.join("l"), base.join("r"));
        std::fs::create_dir_all(&l).unwrap();
        std::fs::create_dir_all(&r).unwrap();
        std::fs::write(l.join("a.jpg"), "1").unwrap();
        std::fs::write(l.join("b.tmp"), "2").unwrap();
        let (no, d) = (AtomicBool::new(false), AtomicU64::new(0));
        let o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let Compared { items: all, .. } = compare(&l, &r, o, Mode::Update, &no, &d, None);
        assert_eq!(all.len(), 2);
        let f = Node::Cond(Cond { field: Field::Name, op: Op::NotMatch, a: "*.tmp".into(), b: String::new() }).compile().unwrap();
        let Compared { items: some, .. } = compare(&l, &r, o, Mode::Update, &no, &d, Some(&f));
        assert_eq!(some.len(), 1);
        std::fs::remove_dir_all(&base).unwrap();
    }

}
