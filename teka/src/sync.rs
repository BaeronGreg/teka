//! Синхронізація тек: порівняння лівої й правої панелі у фоні,
//! список відмінностей з дією для кожного рядка, виконання через Windows Shell (видалення — у Кошик).

use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::model::{fmt_size, fmt_time, plural, ATTR_DIRECTORY, ATTR_HIDDEN, ATTR_SYSTEM};

/// Різниця в часі, яку вважаємо однаковою (FAT зберігає час з точністю 2 с).
const TIME_TOLERANCE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Нові й новіші файли зліва → праворуч.
    Update,
    /// Праворуч стає точною копією лівої: + перезапис відмінних, видалення зайвого праворуч.
    Mirror,
    /// Нові й новіші — в обидва боки.
    TwoWay,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffKind {
    OnlyLeft,
    OnlyRight,
    LeftNewer,
    RightNewer,
    /// Однаковий час, різний розмір/вміст — або тека з одного боку, файл з іншого.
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
}

impl Item {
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
    /// Різниця рівно в 1 годину (± допуск) — однакові файли (літній час, FAT).
    pub ignore_dst: bool,
    /// Порівнювати час з точністю до хвилини (FAT, FTP).
    pub ignore_secs: bool,
    /// Спершу видалити зайве, потім копіювати (місце на диску-призначенні).
    pub delete_first: bool,
}

/// Збережене завдання синхронізації: пара тек, режим, параметри, фільтр (назва з бібліотеки).
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct SyncTask {
    pub name: String,
    pub left: PathBuf,
    pub right: PathBuf,
    /// 0 — оновити праворуч, 1 — дзеркало, 2 — в обидва боки.
    pub mode: u8,
    pub recursive: bool,
    pub content: bool,
    pub hidden: bool,
    pub ignore_dst: bool,
    pub ignore_secs: bool,
    pub delete_first: bool,
    pub filter: String,
}

// ---------------------------------------------------------------- порівняння

#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    done: AtomicBool,
    dirs: AtomicU64,
    result: Mutex<Option<(Vec<Item>, usize)>>,
}

fn list(dir: &Path, hidden: bool, flt: Option<&crate::filters::Compiled>) -> HashMap<String, (String, Meta, u32)> {
    let mut m = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return m };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let a = md.file_attributes();
        if !hidden && a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = a & ATTR_DIRECTORY != 0;
        // фільтр діє на файли; теки обходяться завжди
        if !is_dir && flt.is_some_and(|f| !f.matches(&crate::filters::Item::from_md(&e.path(), &name, &md, 0, 0))) {
            continue;
        }
        m.insert(
            name.to_lowercase(),
            (name, Meta { size: if is_dir { 0 } else { md.len() }, mtime: md.modified().ok(), is_dir }, a),
        );
    }
    m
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

/// Порівняти дві теки. Повертає відмінності й кількість однакових файлів.
pub fn compare(left: &Path, right: &Path, o: Opts, mode: Mode, cancel: &AtomicBool, dirs: &AtomicU64, flt: Option<&crate::filters::Compiled>) -> (Vec<Item>, usize) {
    const REPARSE: u32 = 0x400;
    let mut items = Vec::new();
    let mut same = 0usize;
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        dirs.fetch_add(1, Ordering::Relaxed);
        let l = list(&left.join(&rel), o.hidden, flt);
        let r = list(&right.join(&rel), o.hidden, flt);
        let mut keys: Vec<&String> = l.keys().chain(r.keys().filter(|k| !l.contains_key(*k))).collect();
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
                            subdirs.push(path);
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
            items.push(Item {
                rel: path,
                kind,
                left: lm.map(|x| x.1.clone()),
                right: rm.map(|x| x.1.clone()),
                action: default_action(kind, mode),
            });
        }
        // у зворотному порядку, щоб обхід ішов за алфавітом
        stack.extend(subdirs.into_iter().rev());
    }
    (items, same)
}

/// План виконання: копіювання в обидва боки й видалення.
pub struct Plan {
    pub to_right: Vec<(PathBuf, PathBuf)>,
    pub to_left: Vec<(PathBuf, PathBuf)>,
    pub delete: Vec<PathBuf>,
    /// Видаляти до копіювання.
    pub delete_first: bool,
}

pub fn plan(left: &Path, right: &Path, items: &[Item]) -> Plan {
    let mut p = Plan { to_right: Vec::new(), to_left: Vec::new(), delete: Vec::new(), delete_first: false };
    for it in items {
        let (l, r) = (left.join(&it.rel), right.join(&it.rel));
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

pub fn execute(p: &Plan) -> Result<(), String> {
    // якщо з одного боку файл, а з іншого тека з тією ж назвою — спершу прибираємо стару ціль
    let conflicts: Vec<PathBuf> =
        p.to_right.iter().chain(&p.to_left).filter(|(s, d)| d.exists() && s.is_dir() != d.is_dir()).map(|(_, d)| d.clone()).collect();
    crate::win::file_op(crate::win::FileOp::Recycle, &conflicts, None).ok();
    if p.delete_first && !p.delete.is_empty() {
        crate::win::file_op(crate::win::FileOp::Recycle, &p.delete, None)?;
    }
    crate::win::copy_pairs(&p.to_right)?;
    crate::win::copy_pairs(&p.to_left)?;
    if !p.delete_first && !p.delete.is_empty() {
        crate::win::file_op(crate::win::FileOp::Recycle, &p.delete, None)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- вікно

pub enum SyncOut {
    Close,
    /// Синхронізацію виконано: текст для рядка стану.
    Done(Result<String, String>),
    /// Зберегти поточні параметри як завдання.
    SaveTask(SyncTask),
    /// Перенести в нижню панель (true) або назад у вікно.
    Dock(bool),
}

pub struct SyncWin {
    pub left: PathBuf,
    pub right: PathBuf,
    mode: Mode,
    opts: Opts,
    items: Vec<Item>,
    same: usize,
    compared: bool,
    job: Option<Arc<Shared>>,
    exec: Option<Arc<Mutex<Option<Result<(), String>>>>>,
    exec_summary: String,
    /// Порівнювати лише файли, що проходять фільтр з бібліотеки.
    filters: Vec<crate::filters::Filter>,
    filter: Option<usize>,
    task_name: String,
    /// Показується вкладкою нижньої панелі, а не окремим вікном.
    pub docked: bool,
    /// Висота таблиці (у вікні — фіксована, у панелі — за місцем).
    table_h: f32,
}

impl SyncWin {
    /// Поточні параметри як завдання.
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

    /// Відкрити збережене завдання.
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
            opts: Opts { recursive: true, content: false, hidden, ignore_dst: false, ignore_secs: false, delete_first: false },
            items: Vec::new(),
            same: 0,
            compared: false,
            job: None,
            exec: None,
            exec_summary: String::new(),
            filters,
            filter: None,
            task_name: String::new(),
            docked: false,
            table_h: 380.0,
        };
        w.start_compare(ctx);
        w
    }

    fn start_compare(&mut self, ctx: &egui::Context) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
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
            *s2.result.lock().unwrap() = Some(res);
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
                if let Some((items, same)) = j.result.lock().unwrap().take() {
                    if !j.cancel.load(Ordering::Relaxed) {
                        self.items = items;
                        self.same = same;
                        self.compared = true;
                    }
                }
                self.job = None;
            }
        }
        let finished = self.exec.as_ref().and_then(|e| e.lock().unwrap().take());
        if let Some(r) = finished {
            self.exec = None;
            return Some(SyncOut::Done(r.map(|_| std::mem::take(&mut self.exec_summary))));
        }
        None
    }

    fn summary(&self) -> (usize, u64, usize, u64, usize) {
        let (mut nr, mut sr, mut nl, mut sl, mut nd) = (0, 0, 0, 0, 0);
        for it in &self.items {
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
            // після синхронізації — одразу показати, що лишилось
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
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(980.0);
                self.table_h = 380.0;
                self.body(ui, ctx, busy, &mut out);
            });
        if !open {
            out = Some(SyncOut::Close);
        }
        out
    }

    /// Вміст для вкладки нижньої панелі.
    pub fn panel(&mut self, ui: &mut Ui, ctx: &egui::Context) -> Option<SyncOut> {
        let mut out = self.poll();
        if matches!(out, Some(SyncOut::Done(_))) {
            self.start_compare(ctx);
        }
        let busy = self.job.is_some() || self.exec.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        // заголовок, параметри й підсумок займають близько 190 px
        self.table_h = (ui.available_height() - 190.0).max(60.0);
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
                egui::Grid::new("sync-head").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label(crate::i18n::t("Ліворуч:"));
                    ui.label(RichText::new(self.left.to_string_lossy()).strong());
                    ui.end_row();
                    ui.label(crate::i18n::t("Праворуч:"));
                    ui.label(RichText::new(self.right.to_string_lossy()).strong());
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, crate::menuicons::gbutton(ui, crate::i18n::t("⇄ Поміняти сторони"))).clicked() {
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
                    if before != self.mode {
                        for it in &mut self.items {
                            it.action = default_action(it.kind, self.mode);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let o = self.opts;
                    ui.checkbox(&mut self.opts.recursive, crate::i18n::t("У підтеках"));
                    ui.checkbox(&mut self.opts.content, crate::i18n::t("Порівнювати вміст"))
                        .on_hover_text(crate::i18n::t("Файли однакового розміру з різною датою перевіряються побайтово"));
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
                    if ui.add_enabled(!busy, crate::menuicons::gbutton(ui, crate::i18n::t("🔍 Порівняти знову"))).clicked() {
                        recompare = true;
                    }
                });
                ui.horizontal(|ui| {
                    let o = self.opts;
                    ui.checkbox(&mut self.opts.ignore_dst, crate::i18n::t("Ігнорувати різницю в 1 год")).on_hover_text(crate::i18n::t("Літній час, флешки з FAT: файли, що відрізняються рівно на годину, вважаються однаковими"));
                    ui.checkbox(&mut self.opts.ignore_secs, crate::i18n::t("Ігнорувати секунди")).on_hover_text(crate::i18n::t("Час порівнюється з точністю до хвилини (FAT, FTP)"));
                    ui.checkbox(&mut self.opts.delete_first, crate::i18n::t("Спершу видалити зайве")).on_hover_text(crate::i18n::t("У «Дзеркалі»: видалити зайве перед копіюванням — якщо на диску мало місця"));
                    recompare |= (o.ignore_dst, o.ignore_secs) != (self.opts.ignore_dst, self.opts.ignore_secs);
                    ui.separator();
                    ui.add(egui::TextEdit::singleline(&mut self.task_name).desired_width(140.0).hint_text(crate::i18n::t("назва завдання")));
                    if ui.add_enabled(!self.task_name.trim().is_empty(), egui::Button::new(crate::i18n::t("Зберегти завдання"))).on_hover_text(crate::i18n::t("Пара тек, режим, параметри й фільтр — у меню «Інструменти → Завдання синхронізації»")).clicked() {
                        *out = Some(SyncOut::SaveTask(self.task()));
                    }
                });
                if recompare {
                    self.start_compare(ctx);
                }
                ui.separator();

                if let Some(j) = &self.job {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(crate::tr!("Порівнюю… переглянуто {}", plural(j.dirs.load(Ordering::Relaxed) as usize, crate::i18n::t("теку"), crate::i18n::t("теки"), crate::i18n::t("тек"))));
                        if crate::menuicons::gbtn(ui, crate::i18n::t("⏹ Зупинити")).clicked() {
                            j.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                } else if self.compared && self.items.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(crate::tr!("Теки однакові ({})", plural(self.same, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")))).size(16.0))
                    });
                    ui.add_space(20.0);
                } else if self.compared {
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
                    let total = nr + nl + nd;
                    if self.compared {
                        ui.label(crate::tr!("Відмінностей: {} · однакових: {}{}", self.items.len(), self.same, if parts.is_empty() { String::new() } else { format!(" · {}", parts.join(" · ")) }));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(crate::i18n::t("Закрити")).clicked() {
                            *out = Some(SyncOut::Close);
                        }
                        let (t, tip) = if self.docked { (crate::i18n::t("↗ Окремим вікном"), crate::i18n::t("Показати синхронізацію окремим вікном")) } else { (crate::i18n::t("⬇ У нижню панель"), crate::i18n::t("Показати синхронізацію вкладкою нижньої панелі поруч із пошуком і журналом")) };
                        if crate::menuicons::gbtn(ui, t).on_hover_text(tip).clicked() {
                            *out = Some(SyncOut::Dock(!self.docked));
                        }
                        if self.exec.is_some() {
                            ui.add(egui::Spinner::new());
                            ui.label(crate::i18n::t("Синхронізую…"));
                        } else if ui
                            .add_enabled(total > 0 && !busy, crate::menuicons::gbutton(ui, &crate::tr!("▶ Синхронізувати ({total})", total)))
                            .clicked()
                        {
                            self.run(ctx, nr, nl, nd);
                        }
                    });
                });
            }
        }
    }

    fn run(&mut self, ctx: &egui::Context, nr: usize, nl: usize, nd: usize) {
        let mut p = plan(&self.left, &self.right, &self.items);
        p.delete_first = self.opts.delete_first;
        let slot: Arc<Mutex<Option<Result<(), String>>>> = Arc::default();
        let (s2, c) = (slot.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = execute(&p);
            *s2.lock().unwrap() = Some(r);
            c.request_repaint();
        });
        self.exec = Some(slot);
        let mut parts = Vec::new();
        if nr > 0 {
            parts.push(format!("→ {nr}"));
        }
        if nl > 0 {
            parts.push(format!("← {nl}"));
        }
        if nd > 0 {
            parts.push(crate::tr!("у Кошик {nd}", nd));
        }
        self.exec_summary = crate::tr!("Синхронізовано: {}", parts.join(", "));
    }

    fn table(&mut self, ui: &mut Ui) {
        // фіксована висота: інакше вікно й таблиця підганяють одне одного й ростуть без кінця
        let h = self.table_h;
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .auto_shrink([false; 2])
            .max_scroll_height(h)
            .min_scrolled_height(h)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(390.0).at_least(200.0).clip(true))
            .column(Column::initial(200.0).at_least(120.0).clip(true))
            .column(Column::initial(120.0).at_least(90.0))
            .column(Column::remainder().at_least(120.0).clip(true))
            .header(22.0, |mut h| {
                for t in [crate::i18n::t("Шлях"), crate::i18n::t("Ліворуч"), crate::i18n::t("Дія"), crate::i18n::t("Праворуч")] {
                    h.col(|ui| {
                        ui.label(RichText::new(t).color(Color32::from_gray(160)));
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, self.items.len(), |mut row| {
                    let it = &mut self.items[row.index()];
                    let (icon, color) = match it.kind {
                        DiffKind::OnlyLeft => ("➕", Color32::from_rgb(120, 190, 255)),
                        DiffKind::OnlyRight => ("➕", Color32::from_rgb(200, 150, 255)),
                        DiffKind::LeftNewer | DiffKind::RightNewer => ("✎", Color32::from_rgb(240, 200, 120)),
                        DiffKind::Conflict => ("⚠", Color32::from_rgb(240, 110, 110)),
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
                        None => RichText::new("—").color(Color32::from_gray(110)),
                        Some(m) => {
                            let s = if m.is_dir { fmt_time(m.mtime) } else { format!("{}  {}", fmt_size(m.size), fmt_time(m.mtime)) };
                            if newer { RichText::new(s).strong() } else { RichText::new(s).color(Color32::from_gray(170)) }
                        }
                    };
                    let (ln, rn) = (it.kind == DiffKind::LeftNewer, it.kind == DiffKind::RightNewer);
                    row.col(|ui| {
                        ui.label(side(&it.left, ln));
                    });
                    row.col(|ui| {
                        let (txt, c) = match it.action {
                            SyncAction::Skip => (crate::i18n::t("пропустити"), Color32::from_gray(140)),
                            SyncAction::ToRight => ("  ───▶  ", Color32::from_rgb(110, 210, 130)),
                            SyncAction::ToLeft => ("  ◀───  ", Color32::from_rgb(110, 210, 130)),
                            SyncAction::DeleteRight => (crate::i18n::t("🗑 праворуч"), Color32::from_rgb(240, 110, 110)),
                            SyncAction::DeleteLeft => (crate::i18n::t("🗑 ліворуч"), Color32::from_rgb(240, 110, 110)),
                        };
                        let r = ui.add(crate::menuicons::gbutton_c(ui, txt, Some(c)).min_size(egui::vec2(100.0, 18.0)));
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_and_mirror() {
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
        // правий deep.txt — на годину старший
        let old = std::fs::File::options().write(true).open(r.join("sub").join("deep.txt")).unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
        drop(old);
        std::fs::write(r.join("only_r.txt"), "x").unwrap();

        let no = AtomicBool::new(false);
        let d = AtomicU64::new(0);
        let o = Opts { recursive: true, content: false, hidden: false, ignore_dst: false, ignore_secs: false, delete_first: false };
        let (items, same) = compare(&l, &r, o, Mode::Mirror, &no, &d, None);
        assert_eq!(same, 1);
        let get = |n: &str| items.iter().find(|i| i.rel == Path::new(n)).unwrap();
        assert_eq!(get("new.txt").kind, DiffKind::OnlyLeft);
        assert_eq!(get("only_r.txt").action, SyncAction::DeleteRight);
        assert_eq!(get("зайва").kind, DiffKind::OnlyRight);
        assert_eq!(get("sub\\deep.txt").kind, DiffKind::LeftNewer);
        assert_eq!(default_action(DiffKind::OnlyRight, Mode::Update), SyncAction::Skip);
        assert_eq!(default_action(DiffKind::RightNewer, Mode::TwoWay), SyncAction::ToLeft);

        // виконати (без видалень — щоб тест не смітив у Кошик)
        let mut items = items;
        for it in &mut items {
            if matches!(it.action, SyncAction::DeleteRight) {
                it.action = SyncAction::Skip;
            }
        }
        execute(&plan(&l, &r, &items)).unwrap();
        assert_eq!(std::fs::read_to_string(r.join("sub").join("deep.txt")).unwrap(), "новий вміст");
        assert!(r.join("new.txt").exists());
        let (after, _) = compare(&l, &r, o, Mode::Update, &no, &d, None);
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
        let (all, _) = compare(&l, &r, o, Mode::Update, &no, &d, None);
        assert_eq!(all.len(), 2);
        let f = Node::Cond(Cond { field: Field::Name, op: Op::NotMatch, a: "*.tmp".into(), b: String::new() }).compile().unwrap();
        let (some, _) = compare(&l, &r, o, Mode::Update, &no, &d, Some(&f));
        assert_eq!(some.len(), 1);
        std::fs::remove_dir_all(&base).unwrap();
    }

}
