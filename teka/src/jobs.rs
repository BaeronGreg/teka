//! The queue of file operations (one at a time, in a background thread) and the operation log with undo. Every job
//! is a closure that returns an undo step (`Undo`) or an error.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime};

use eframe::egui::{self, RichText};

use crate::win;

/// How to undo a finished operation.
#[derive(Clone, Debug)]
pub enum Undo {
    /// Remove what was created (copies, new folders, file parts) — to the Recycle Bin.
    Recycle(Vec<PathBuf>),
    /// Out of the Recycle Bin to their places: what was deleted from these paths since then.
    Restore(Vec<PathBuf>, SystemTime),
    /// One after another.
    Steps(Vec<Undo>),
    /// Folders that a move has removed.
    Folders(Vec<PathBuf>),
    /// Deleted for good: it only says so. Without it “Undo” went on to the action before.
    Gone(Vec<PathBuf>),
    /// Replaced files whose old versions are nowhere: the last step, it only says so.
    Lost(Vec<PathBuf>),
    /// Bring back what was moved: (where it lies now, where it was taken from — a folder).
    MoveBack(Vec<(PathBuf, PathBuf)>),
    /// Renaming: (new name, old one).
    Rename(Vec<(PathBuf, PathBuf)>),
    /// Previous attributes and times: (path, attributes, modified, created).
    Attrs(Vec<(PathBuf, u32, Option<SystemTime>, Option<SystemTime>)>),
    /// Previous metadata: (file, [(index of the field in `win::META_FIELDS`, value)]).
    Meta(Vec<(PathBuf, Vec<(usize, String)>)>),
}

impl Undo {
    pub fn run(self) -> Result<(), String> {
        match self {
            Undo::Recycle(v) => {
                let v: Vec<PathBuf> = v.into_iter().filter(|p| p.exists()).collect();
                if v.is_empty() {
                    Ok(())
                } else {
                    crate::copier::delete(&v, false)
                }
            }
            Undo::Restore(v, since) => crate::recycle::restore_deleted(&v, since),
            Undo::Steps(v) => v.into_iter().try_for_each(Undo::run),
            Undo::Folders(v) => v.iter().try_for_each(|d| std::fs::create_dir_all(d)).map_err(|e| crate::model::io_err(&e)),
            Undo::Gone(v) => Err(crate::tr!("Видалено назавжди, повернути не можна: {}", crate::app::what_of(&v))),
            Undo::Lost(v) => {
                let names: Vec<String> = v.iter().take(4).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
                let more = if v.len() > names.len() { format!(" … +{}", v.len() - names.len()) } else { String::new() };
                Err(crate::tr!("Старих версій замінених файлів немає: Кошик їх не прийняв ({})", format!("{}{more}", names.join(", "))))
            }
            Undo::MoveBack(v) => {
                // group by the destination folder
                let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
                for (now, dir) in v {
                    match groups.iter_mut().find(|g| g.0 == dir) {
                        Some(g) => g.1.push(now),
                        None => groups.push((dir, vec![now])),
                    }
                }
                for (dir, files) in groups {
                    // the folder may have gone with the move
                    std::fs::create_dir_all(&dir).map_err(|e| crate::model::io_err(&e))?;
                    // by Teka itself: Windows would open its own window and its own questions
                    crate::copier::run(files, dir, true)?;
                }
                Ok(())
            }
            Undo::Rename(v) => crate::rename::execute(&v).map(|_| ()),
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
    queue: VecDeque<(u64, String, String, Work)>,
    /// Operations with servers (FTP, SFTP, WebDAV, clouds) have their own queue and thread (0.44.11): a server that
    /// has gone silent (the computer fell asleep) holds a job until the timeout, and local operations must not wait
    /// for it.
    net_queue: VecDeque<(u64, String, String, Work)>,
    list: Vec<(u64, String, JobState)>,
    /// (name, details, duration in s, result).
    finished: Vec<(String, String, f32, Result<Option<Undo>, String>, Option<Undo>)>,
}

pub struct JournalEntry {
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
        JournalEntry { date, time, title, detail, secs, ok, undo, undone: false, done: SystemTime::now() }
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

/// A CSV field: in quotes if it contains the separator, quotes or a line break.
pub fn csv_field(s: &str) -> String {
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
    *LOG.lock().unwrap() = p;
}

pub fn log_path() -> Option<PathBuf> {
    LOG.lock().unwrap().clone()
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
        Jobs { st, next: AtomicU64::new(1), journal: Vec::new(), filter: String::new(), errors_only: false }
    }
}

fn worker(s2: Arc<(Mutex<State>, Condvar)>, ctx: egui::Context, net: bool) {
    win::com_init();
    let (m, cv) = &*s2;
    loop {
        let (id, title, detail, work) = {
            let mut s = m.lock().unwrap();
            loop {
                let q = if net { &mut s.net_queue } else { &mut s.queue };
                if let Some(j) = q.pop_front() {
                    break j;
                }
                s = cv.wait(s).unwrap();
            }
        };
        set_state(&s2, id, JobState::Running);
        ctx.request_repaint();
        let t0 = Instant::now();
        crate::copier::PART.lock().unwrap().take();
        let r = work();
        // what a stopped copy has made can be taken back too
        let part = crate::copier::PART.lock().unwrap().take();
        let secs = t0.elapsed().as_secs_f32();
        set_state(&s2, id, match &r {
            Ok(_) => JobState::Done,
            Err(e) => JobState::Failed(e.clone()),
        });
        m.lock().unwrap().finished.push((title, detail, secs, r, part));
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

    fn enqueue(&self, net: bool, title: String, detail: String, work: Work) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (m, cv) = &*self.st;
        let mut s = m.lock().unwrap();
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
    }

    /// Log an operation done without the queue (e.g. a rename).
    pub fn record(&mut self, title: impl Into<String>, undo: Option<Undo>) {
        self.push(JournalEntry::new(title.into(), String::new(), 0.0, Ok(()), undo));
    }

    /// Add an entry to the session log and to the permanent CSV.
    fn push(&mut self, e: JournalEntry) {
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
        let done = std::mem::take(&mut self.st.0.lock().unwrap().finished);
        let mut fin = Vec::new();
        let mut errs = Vec::new();
        for (title, detail, secs, r, part) in done {
            fin.push((title.clone(), r.as_ref().err().cloned().unwrap_or_default(), secs));
            let (ok, undo) = match r {
                Ok(u) => (Ok(()), u),
                Err(e) => {
                    errs.push(format!("{title}: {e}"));
                    (Err(e), part)
                }
            };
            self.push(JournalEntry::new(title, detail, secs, ok, undo));
        }
        (errs, fin)
    }

    /// How many jobs are in the queue or running.
    pub fn busy(&self) -> usize {
        self.st.0.lock().unwrap().list.iter().filter(|j| matches!(j.2, JobState::Queued | JobState::Running)).count()
    }

    /// Names of the jobs waiting in the queue (for the copy progress window).
    pub fn queued_titles(&self) -> Vec<String> {
        self.st.0.lock().unwrap().list.iter().filter(|j| j.2 == JobState::Queued).map(|j| j.1.clone()).collect()
    }

    pub fn running_title(&self) -> Option<String> {
        self.st.0.lock().unwrap().list.iter().find(|j| j.2 == JobState::Running).map(|j| j.1.clone())
    }

    fn cancel(&self, id: u64) {
        let mut s = self.st.0.lock().unwrap();
        s.queue.retain(|j| j.0 != id);
        s.net_queue.retain(|j| j.0 != id);
        s.list.retain(|j| j.0 != id);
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

    /// What the undo of this entry would delete for good: there is no bin for it.
    pub fn away_by_undo(&self, i: usize) -> Vec<PathBuf> {
        fn made(u: &Undo, out: &mut Vec<PathBuf>) {
            match u {
                Undo::Recycle(v) => out.extend(v.iter().filter(|p| win::no_way_back(p).is_some()).cloned()),
                Undo::Steps(v) => v.iter().for_each(|u| made(u, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        self.journal.get(i).and_then(|e| e.undo.as_ref()).iter().for_each(|u| made(u, &mut out));
        out
    }

    pub fn changed_since(&self, i: usize) -> Vec<PathBuf> {
        fn walk(p: &std::path::Path, t: SystemTime, left: &mut usize, out: &mut Vec<PathBuf>) {
            let Ok(m) = std::fs::symlink_metadata(p) else { return };
            *left = left.saturating_sub(1);
            if m.is_dir() && !m.file_type().is_symlink() {
                for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                    if *left > 0 {
                        walk(&e.path(), t, left, out);
                    }
                }
            } else if m.modified().is_ok_and(|x| x > t) {
                out.push(p.to_path_buf());
            }
        }
        fn made(u: &Undo, out: &mut Vec<PathBuf>) {
            match u {
                Undo::Recycle(v) => out.extend(v.iter().cloned()),
                Undo::Steps(v) => v.iter().for_each(|u| made(u, out)),
                _ => {}
            }
        }
        let Some(e) = self.journal.get(i) else { return Vec::new() };
        let (mut v, mut out, mut left) = (Vec::new(), Vec::new(), 20_000);
        e.undo.iter().for_each(|u| made(u, &mut v));
        // a second for the clock of the drive
        v.iter().for_each(|p| walk(p, e.done + std::time::Duration::from_secs(1), &mut left, &mut out));
        out
    }

    /// Put undoing a log entry into the queue; the title of that job and what it takes back.
    pub fn undo(&mut self, i: usize) -> Option<(String, String)> {
        let e = self.journal.get_mut(i)?;
        let u = e.undo.take()?;
        e.undone = true;
        let what = e.title.clone();
        let title = crate::tr!("Скасування: {}", what);
        self.submit(title.clone(), move || u.run().map(|_| None));
        Some((title, what))
    }

    /// Content of the “Log” tab of the bottom panel: the queue, the log with a filter, CSV.
    pub fn body(&mut self, ui: &mut egui::Ui, text_focus: &mut bool) -> Option<JobsOut> {
        let mut out = None;
        let pal = crate::theme::pal();
        let list = self.st.0.lock().unwrap().list.clone();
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
    if let Some(j) = st.0.lock().unwrap().list.iter_mut().find(|j| j.0 == id) {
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
            Some(Undo::Recycle(v)) => assert_eq!(v, vec![b.join("1.txt")]),
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
