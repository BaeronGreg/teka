//! Черга файлових операцій (по одній за раз, у фоновому потоці) і журнал операцій з відміною.
//! Кожне завдання — замикання, що повертає крок відміни (`Undo`) або помилку.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime};

use eframe::egui::{self, Color32, RichText};

use crate::win::{self, FileOp};

/// Як скасувати виконану операцію.
#[derive(Clone, Debug)]
pub enum Undo {
    /// Прибрати створене (копії, нові теки, частини файлів) — у Кошик.
    Recycle(Vec<PathBuf>),
    /// Повернути переміщене: (де лежить зараз, звідки взяли — тека).
    MoveBack(Vec<(PathBuf, PathBuf)>),
    /// Перейменування: (нова назва, стара).
    Rename(Vec<(PathBuf, PathBuf)>),
    /// Попередні атрибути й час: (шлях, атрибути, змінено, створено).
    Attrs(Vec<(PathBuf, u32, Option<SystemTime>, Option<SystemTime>)>),
    /// Попередні метадані: (файл, [(індекс поля `win::META_FIELDS`, значення)]).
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
                    win::file_op(FileOp::Recycle, &v, None)
                }
            }
            Undo::MoveBack(v) => {
                // згрупувати за текою призначення
                let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
                for (now, dir) in v {
                    match groups.iter_mut().find(|g| g.0 == dir) {
                        Some(g) => g.1.push(now),
                        None => groups.push((dir, vec![now])),
                    }
                }
                for (dir, files) in groups {
                    win::file_op(FileOp::Move, &files, Some(&dir))?;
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
    /// Операції з серверами (FTP, SFTP, WebDAV, хмари) — своя черга й свій потік (0.44.11): сервер, що
    /// замовк (комп'ютер заснув), тримає завдання до тайм-ауту, і локальні операції не мають на нього чекати.
    net_queue: VecDeque<(u64, String, String, Work)>,
    list: Vec<(u64, String, JobState)>,
    /// (назва, подробиці, тривалість у с, результат).
    finished: Vec<(String, String, f32, Result<Option<Undo>, String>)>,
}

pub struct JournalEntry {
    /// Дата «рррр-мм-дд».
    pub date: String,
    /// Час завершення «гг:хх:сс».
    pub time: String,
    pub title: String,
    /// Подробиці: звідки, куди, що саме (для підказки й CSV).
    pub detail: String,
    /// Тривалість, с.
    pub secs: f32,
    pub ok: Result<(), String>,
    pub undo: Option<Undo>,
    pub undone: bool,
}

impl JournalEntry {
    fn new(title: String, detail: String, secs: f32, ok: Result<(), String>, undo: Option<Undo>) -> Self {
        let (date, time) = now();
        JournalEntry { date, time, title, detail, secs, ok, undo, undone: false }
    }

    /// Рядок CSV (роздільник «;», як очікує Excel з українськими налаштуваннями).
    pub fn csv(&self) -> String {
        let res = match &self.ok {
            Ok(()) if self.undone => crate::i18n::t("скасовано").to_string(),
            Ok(()) => crate::i18n::t("успішно").to_string(),
            Err(e) => crate::tr!("помилка: {e}", e),
        };
        [self.date.as_str(), &self.time, &format!("{:.1}", self.secs).replace('.', ","), &self.title, &self.detail.replace('\n', " | "), &res].iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(";")
    }
}

/// Поле CSV: у лапках, якщо містить роздільник, лапки чи переведення рядка.
pub fn csv_field(s: &str) -> String {
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub const CSV_HEADER: &str = "Дата;Час;Тривалість, с;Операція;Подробиці;Результат";

/// Файл постійного журналу (`teka-journal.csv` поруч з exe); None — не писати (тести).
static LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_log(p: Option<PathBuf>) {
    *LOG.lock().unwrap() = p;
}

pub fn log_path() -> Option<PathBuf> {
    LOG.lock().unwrap().clone()
}

/// Дописати рядки в CSV (з BOM і заголовком, якщо файл новий).
pub fn append_csv(path: &std::path::Path, lines: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    let new = !path.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    if new {
        f.write_all("\u{feff}".as_bytes())?;
        writeln!(f, "{CSV_HEADER}")?;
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
    /// Фільтр журналу (текст у назві чи подробицях).
    pub filter: String,
    /// Показувати лише помилки.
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
        let r = work();
        let secs = t0.elapsed().as_secs_f32();
        set_state(&s2, id, match &r {
            Ok(_) => JobState::Done,
            Err(e) => JobState::Failed(e.clone()),
        });
        m.lock().unwrap().finished.push((title, detail, secs, r));
        ctx.request_repaint();
    }
}

impl Jobs {

    /// Поставити завдання в чергу.
    pub fn submit(&self, title: impl Into<String>, work: impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        self.submit_d(title, String::new(), work);
    }

    /// Поставити завдання в чергу з подробицями для журналу (звідки, куди).
    pub fn submit_d(&self, title: impl Into<String>, detail: String, work: impl FnOnce() -> Result<Option<Undo>, String> + Send + 'static) {
        self.enqueue(false, title.into(), detail, Box::new(work));
    }

    /// Завдання з сервером (FTP, SFTP, WebDAV, хмари) — в окрему чергу, щоб сервер, який не відповідає,
    /// не тримав локальних операцій.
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
        // два потоки чекають на ту саму змінну — будити обидва, інакше може прокинутися не той
        cv.notify_all();
    }

    /// Записати в журнал операцію, виконану без черги (напр. перейменування).
    pub fn record(&mut self, title: impl Into<String>, undo: Option<Undo>) {
        self.push(JournalEntry::new(title.into(), String::new(), 0.0, Ok(()), undo));
    }

    /// Додати запис у журнал сеансу й у постійний CSV.
    fn push(&mut self, e: JournalEntry) {
        if let Some(p) = log_path() {
            let _ = append_csv(&p, &[e.csv()]);
        }
        self.journal.push(e);
        if self.journal.len() > 500 {
            self.journal.drain(..self.journal.len() - 500);
        }
    }

    /// Готові завдання → у журнал. Повертає помилки (для рядка стану) і чи було щось завершено.
    /// Завершені завдання: помилки для рядка стану й (назва, помилка або порожньо, секунди) для подій.
    pub fn poll(&mut self) -> (Vec<String>, Vec<(String, String, f32)>) {
        let done = std::mem::take(&mut self.st.0.lock().unwrap().finished);
        let mut fin = Vec::new();
        let mut errs = Vec::new();
        for (title, detail, secs, r) in done {
            fin.push((title.clone(), r.as_ref().err().cloned().unwrap_or_default(), secs));
            let (ok, undo) = match r {
                Ok(u) => (Ok(()), u),
                Err(e) => {
                    errs.push(format!("{title}: {e}"));
                    (Err(e), None)
                }
            };
            self.push(JournalEntry::new(title, detail, secs, ok, undo));
        }
        (errs, fin)
    }

    /// Скільки завдань у черзі або виконується.
    pub fn busy(&self) -> usize {
        self.st.0.lock().unwrap().list.iter().filter(|j| matches!(j.2, JobState::Queued | JobState::Running)).count()
    }

    /// Назви завдань, що чекають у черзі (для вікна ходу копіювання).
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

    /// Остання операція, яку можна скасувати.
    pub fn last_undoable(&self) -> Option<usize> {
        self.journal.iter().rposition(|j| j.undo.is_some() && !j.undone)
    }

    /// Поставити відміну запису журналу в чергу.
    pub fn undo(&mut self, i: usize) {
        let Some(e) = self.journal.get_mut(i) else { return };
        let Some(u) = e.undo.take() else { return };
        e.undone = true;
        let title = crate::tr!("Скасування: {}", e.title);
        self.submit(title, move || u.run().map(|_| None));
    }

    /// Вміст вкладки «Журнал» нижньої панелі: черга, журнал з фільтром, CSV.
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
            if crate::menuicons::gbtn(ui, crate::i18n::t("💾 Експорт у CSV…")).on_hover_text(crate::i18n::t("Зберегти записи цього сеансу (з урахуванням фільтра)")).clicked() {
                let name = crate::tr!("Журнал Теки {}.csv", now().0);
                if let Some(p) = win::save_file_dialog(crate::i18n::t("Експорт журналу"), &name, None, &[("CSV (*.csv)", "*.csv")], "csv") {
                    let lines: Vec<String> = self.visible().map(|(_, e)| e.csv()).collect();
                    let _ = std::fs::remove_file(&p);
                    out = Some(JobsOut::Status(match append_csv(&p, &lines) {
                        Ok(()) => crate::tr!("Журнал збережено: {} ({} записів)", p.display(), lines.len()),
                        Err(e) => crate::tr!("Не вдалося зберегти журнал: {e}", e),
                    }));
                }
            }
            if let Some(p) = log_path().filter(|p| p.exists()) {
                if crate::menuicons::gbtn(ui, crate::i18n::t("📄 Повний журнал")).on_hover_text(crate::tr!("Усі операції за весь час: {}", p.display())).clicked() {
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
                    ui.add_sized([56.0, 18.0], egui::Label::new(RichText::new(dur).color(pal.dim).monospace()));
                    if e.undo.is_some() && !e.undone && ui.add(crate::menuicons::gbutton(ui, crate::i18n::t("↶ Скасувати")).small()).clicked() {
                        out = Some(JobsOut::Undo(i));
                    }
                    let red = Color32::from_rgb(230, 100, 100);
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

    /// Записи сеансу, що проходять фільтр: (індекс, запис).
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

/// Поточні (дата «рррр-мм-дд», час «гг:хх:сс»).
fn now() -> (String, String) {
    let t = SystemTime::now();
    let sec = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() % 60);
    crate::win::local_parts(t).map(|[y, mo, d, h, m]| (format!("{y}-{mo:02}-{d:02}"), format!("{h:02}:{m:02}:{sec:02}"))).unwrap_or_default()
}

/// Подробиці операції для журналу: звідки й куди, перелік об'єктів (до 20).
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

/// Копіювання власним рушієм (`copier.rs`): прогрес, пауза, питання про заміну; відміна прибирає нові копії.
pub fn copy_job(paths: Vec<PathBuf>, dest: PathBuf) -> impl FnOnce() -> Result<Option<Undo>, String> + Send {
    move || crate::copier::run(paths, dest, false)
}

/// Переміщення: у межах тома — перейменуванням, інакше копіюванням з видаленням оригіналу.
pub fn move_job(paths: Vec<PathBuf>, dest: PathBuf) -> impl FnOnce() -> Result<Option<Undo>, String> + Send {
    move || crate::copier::run(paths, dest, true)
}

#[cfg(test)]
mod tests {
    /// Сервер, що не відповідає, не тримає локальних операцій: у серверної черги свій потік.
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
        // переміщення й повернення
        let undo = move_job(vec![a.join("1.txt")], b.clone())().unwrap().unwrap();
        assert!(b.join("1.txt").exists() && !a.join("1.txt").exists());
        undo.run().unwrap();
        assert!(a.join("1.txt").exists() && !b.join("1.txt").exists());
        // копіювання: відміна прибирає лише нову копію (через Кошик — тут перевіряємо сам план)
        match copy_job(vec![a.join("1.txt")], b.clone())().unwrap() {
            Some(Undo::Recycle(v)) => assert_eq!(v, vec![b.join("1.txt")]),
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
