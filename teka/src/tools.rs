//! Small tools: attributes and dates, links/shortcuts, splitting and joining files, a summary of types, exporting
//! the list, labels.

use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText, TextEdit, Ui};

use crate::jobs::Undo;
use crate::model::{fmt_size, fmt_time, Entry};
use crate::win;

// ---------------------------------------------------------------- labels

/// Default colour labels (index + 1 is stored in the settings; 0 — no label). The current ones (with own names and
/// colours) are `labels()`.
pub const LABELS: [(crate::i18n::TextKey, Color32); 7] = [
    (k!("Червона"), Color32::from_rgb(235, 80, 80)),
    (k!("Помаранчева"), Color32::from_rgb(245, 150, 60)),
    (k!("Жовта"), Color32::from_rgb(235, 205, 60)),
    (k!("Зелена"), Color32::from_rgb(90, 195, 100)),
    (k!("Синя"), Color32::from_rgb(70, 150, 240)),
    (k!("Фіолетова"), Color32::from_rgb(170, 110, 230)),
    (k!("Сіра"), Color32::from_rgb(150, 150, 150)),
];

/// Own names and colours of labels (“Settings → Label definitions”).
/// Status icons (in addition to the colour labels): the icon and the name; the number in the database is index + 1.
/// The first field is the name of an icon of the menu set (`menuicons`), the second one is the name of the status.
pub const STATUSES: [(&str, crate::i18n::TextKey); 6] = [("flag", k!("Прапорець")), ("star-filled", k!("Важливе")), ("check", k!("Готово")), ("circle-help", k!("Питання")), ("hourglass", k!("В роботі")), ("x", k!("Відхилено"))];
/// Colours of the status icons (in the same order).
pub const STATUS_TONES: [crate::menuicons::Tone; 6] = {
    use crate::menuicons::Tone::*;
    [Red, Yellow, Green, Blue, Purple, Red]
};

/// A status icon from the menu set and its colour (None for 0).
pub fn status_icon(s: u8) -> Option<(&'static str, crate::menuicons::Tone)> {
    let i = (s as usize).wrapping_sub(1);
    Some((STATUSES.get(i)?.0, STATUS_TONES[i]))
}

/// Name of a status (empty for 0).
pub fn status_name(s: u8) -> &'static str {
    STATUSES.get((s as usize).wrapping_sub(1)).map_or("", |x| x.1.id())
}

static CUR_LABELS: std::sync::RwLock<[(&'static str, Color32); 7]> = std::sync::RwLock::new(default_labels());

const fn default_labels() -> [(&'static str, Color32); 7] {
    let mut v = [("", Color32::BLACK); 7];
    let mut i = 0;
    while i < v.len() {
        v[i] = (LABELS[i].0.id(), LABELS[i].1);
        i += 1;
    }
    v
}

/// The current labels: name and colour (the defaults unless changed in the settings).
pub fn labels() -> [(&'static str, Color32); 7] {
    *CUR_LABELS.read().unwrap_or_else(|e| e.into_inner())
}

/// Apply own definitions (an empty name — the default). The strings are “leaked” on purpose: they change rarely, and
/// `&'static str` lets all the places that show labels stay as they are.
pub fn set_labels(defs: &[(String, [u8; 3])]) {
    let mut v = default_labels();
    for (i, (n, c)) in defs.iter().enumerate().take(v.len()) {
        let name: &'static str = if n.trim().is_empty() { LABELS[i].0.id() } else { Box::leak(n.trim().to_string().into_boxed_str()) };
        v[i] = (name, Color32::from_rgb(c[0], c[1], c[2]));
    }
    *CUR_LABELS.write().unwrap_or_else(|e| e.into_inner()) = v;
}

/// Number of a label by its name (the current or the default one — so that old filters do not break after a
/// renaming).
pub fn label_by_name(n: &str) -> Option<usize> {
    labels().iter().position(|x| x.0 == n).or_else(|| LABELS.iter().position(|x| x.0.id() == n))
}

/// A label in an alternate NTFS stream (`file:teka.label`): it travels with the file when any program renames or
/// moves it (on NTFS volumes).
fn label_stream(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(":teka.label");
    PathBuf::from(s)
}

pub fn read_label_stream(p: &Path) -> Option<u8> {
    let b = std::fs::read(label_stream(p)).ok()?;
    let l = std::str::from_utf8(&b).ok()?.trim().parse::<u8>().ok()?;
    (1..=LABELS.len() as u8).contains(&l).then_some(l)
}

pub fn write_labels(files: &[PathBuf], l: u8) {
    files.iter().filter(|f| std::fs::symlink_metadata(f).is_ok()).for_each(|f| write_label_stream(f, l));
}

/// Labels of files on a drive that may take its time: one thread, one after another, or an older label could come last.
pub fn write_labels_later(files: Vec<PathBuf>, l: u8) {
    type Todo = std::sync::mpsc::Sender<(Vec<PathBuf>, u8)>;
    static TODO: std::sync::OnceLock<std::sync::Mutex<Todo>> = std::sync::OnceLock::new();
    if files.is_empty() {
        return;
    }
    let todo = TODO.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(Vec<PathBuf>, u8)>();
        std::thread::spawn(move || rx.iter().for_each(|(v, l)| write_labels(&v, l)));
        std::sync::Mutex::new(tx)
    });
    let _ = todo.lock().unwrap_or_else(|e| e.into_inner()).send((files, l));
}

/// Write (0 — remove) the label into the stream; the modification time of the file is restored, so that
/// synchronization and backups do not take the file for changed. Errors (FAT, read-only, network) are ignored.
fn write_label_stream(p: &Path, l: u8) {
    use std::os::windows::fs::OpenOptionsExt;
    let md = std::fs::metadata(p).ok();
    let r = if l == 0 { std::fs::remove_file(label_stream(p)).map(|_| ()) } else { std::fs::write(label_stream(p), l.to_string()) };
    if r.is_err() {
        return;
    }
    // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS (for folders)
    if let (Some(md), Ok(f)) = (md, std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p)) {
        let mut t = std::fs::FileTimes::new();
        if let Ok(m) = md.modified() {
            t = t.set_modified(m);
        }
        if let Ok(a) = md.accessed() {
            t = t.set_accessed(a);
        }
        let _ = f.set_times(t);
    }
}

pub fn label_color(l: u8) -> Option<Color32> {
    (l > 0).then(|| labels().get(l as usize - 1).map(|x| x.1)).flatten()
}

pub fn label_name(l: u8) -> &'static str {
    if l == 0 {
        ""
    } else {
        labels().get(l as usize - 1).map_or("", |x| x.0)
    }
}

pub fn label_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

// ---------------------------------------------------------------- attributes and dates

#[derive(Clone, Copy, PartialEq)]
enum Tri {
    Keep,
    On,
    Off,
}

const ATTRS: [(u32, crate::i18n::TextKey); 4] = [(0x1, k!("Лише для читання")), (0x2, k!("Прихований")), (0x4, k!("Системний")), (0x20, k!("Архівний"))];

pub struct AttrDlg {
    pub files: Vec<PathBuf>,
    flags: [Tri; 4],
    /// What the files had when the window opened. Only what the user has changed is applied: with “also for the contents”
    /// everything else would be forced on all files inside.
    was: [Tri; 4],
    touched: [bool; 4],
    modified: (bool, String),
    created: (bool, String),
    recursive: bool,
    err: Option<String>,
}

pub struct AttrPlan {
    files: Vec<PathBuf>,
    set: u32,
    clear: u32,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    recursive: bool,
}

impl AttrPlan {
    /// Only the attribute bits of one file (the “Properties” window).
    pub fn bits(file: PathBuf, set: u32, clear: u32) -> Self {
        AttrPlan { files: vec![file], set, clear, modified: None, created: None, recursive: false }
    }
}

pub enum DlgOut<T> {
    Apply(T),
    Cancel,
}

fn time_text(t: Option<SystemTime>) -> String {
    fmt_time(t)
}

/// “dd.mm.yyyy hh:mm” (local time) → SystemTime.
fn parse_time(s: &str) -> Option<SystemTime> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').unwrap_or((s, "00:00"));
    let d: Vec<u16> = date.split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let t: Vec<u16> = time.trim().split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    if d.len() != 3 || t.len() < 2 {
        return None;
    }
    win::local_to_system(d[2], d[1], d[0], t[0], t[1], t.get(2).copied().unwrap_or(0))
}

impl AttrDlg {
    pub fn new(files: Vec<PathBuf>) -> Self {
        let mds: Vec<std::fs::Metadata> = files.iter().filter_map(|f| std::fs::metadata(f).ok()).collect();
        let mut flags = [Tri::Keep; 4];
        for (i, (m, _)) in ATTRS.iter().enumerate() {
            let n = mds.iter().filter(|md| md.file_attributes() & m != 0).count();
            flags[i] = if n == 0 {
                Tri::Off
            } else if n == mds.len() {
                Tri::On
            } else {
                Tri::Keep
            };
        }
        let first = mds.first();
        AttrDlg {
            files,
            flags,
            was: flags,
            touched: [false; 4],
            modified: (false, time_text(first.and_then(|m| m.modified().ok()))),
            created: (false, time_text(first.and_then(|m| m.created().ok()))),
            recursive: false,
            err: None,
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<DlgOut<AttrPlan>> {
        ui.label(crate::tr!("Вибрано: {}", crate::model::plural(self.files.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
        ui.add_space(4.0);
        let was = ui.spacing().clone();
        crate::app::close_lines(ui);
        for (i, (_, name)) in ATTRS.iter().enumerate() {
            let mut on = self.flags[i] == Tri::On;
            let b = egui::Checkbox::new(&mut on, name.t()).indeterminate(self.flags[i] == Tri::Keep);
            if ui.add(b).on_hover_text(crate::i18n::t("☑ встановити · ☐ зняти · ▬ не змінювати")).clicked() {
                self.touched[i] = true;
                self.flags[i] = match self.flags[i] {
                    Tri::Keep => Tri::On,
                    Tri::On => Tri::Off,
                    // different files: a way back to “leave as it is”
                    Tri::Off if self.was[i] == Tri::Keep => Tri::Keep,
                    Tri::Off => Tri::On,
                };
            }
        }
        *ui.spacing_mut() = was;
        ui.separator();
        egui::Grid::new("attr-dates").num_columns(2).show(ui, |ui| {
            ui.checkbox(&mut self.modified.0, crate::i18n::t("Змінено:"));
            ui.add_enabled(self.modified.0, TextEdit::singleline(&mut self.modified.1).desired_width(160.0));
            ui.end_row();
            ui.checkbox(&mut self.created.0, crate::i18n::t("Створено:"));
            ui.add_enabled(self.created.0, TextEdit::singleline(&mut self.created.1).desired_width(160.0));
            ui.end_row();
        });
        ui.label(RichText::new(crate::i18n::t("Формат: дд.мм.рррр гг:хх")).small().color(crate::theme::pal().dim));
        ui.checkbox(&mut self.recursive, crate::i18n::t("Також для вмісту вибраних тек"));
        if let Some(e) = &self.err {
            ui.colored_label(crate::theme::pal().error, e);
        }
        ui.separator();
        let mut out = None;
        let row = crate::app::dialog_buttons(ui, Some((crate::i18n::t("   Застосувати   "), true)), crate::i18n::t("Скасувати"), |_| {});
        match crate::app::dialog_enter(ui, row) {
            Some(true) => {
                let parse = |on: bool, s: &str| -> Result<Option<SystemTime>, ()> {
                    if !on {
                        return Ok(None);
                    }
                    parse_time(s).map(Some).ok_or(())
                };
                match (parse(self.modified.0, &self.modified.1), parse(self.created.0, &self.created.1)) {
                    (Ok(m), Ok(c)) => {
                        let mut set = 0;
                        let mut clear = 0;
                        for (i, (mask, _)) in ATTRS.iter().enumerate() {
                            match self.flags[i] {
                                _ if !self.touched[i] => {}
                                Tri::On => set |= mask,
                                Tri::Off => clear |= mask,
                                Tri::Keep => {}
                            }
                        }
                        out = Some(DlgOut::Apply(AttrPlan {
                            files: self.files.clone(),
                            set,
                            clear,
                            modified: m,
                            created: c,
                            recursive: self.recursive,
                        }));
                    }
                    _ => self.err = Some(crate::i18n::t("Неправильна дата — потрібно дд.мм.рррр гг:хх").into()),
                }
            }
            Some(false) => out = Some(DlgOut::Cancel),
            None => {}
        }
        out
    }
}

pub fn apply_attrs(p: AttrPlan) -> Result<Option<Undo>, String> {
    let mut targets = Vec::new();
    for f in &p.files {
        targets.push(f.clone());
        if p.recursive && f.is_dir() {
            let mut stack = vec![f.clone()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let path = e.path();
                    if e.metadata().map(|m| m.file_attributes() & 0x410 == 0x10).unwrap_or(false) {
                        stack.push(path.clone());
                    }
                    targets.push(path);
                }
            }
        }
    }
    let mut prev = Vec::new();
    for t in &targets {
        let Ok(md) = std::fs::metadata(t) else { continue };
        let a = md.file_attributes();
        prev.push((t.clone(), a, md.modified().ok(), md.created().ok()));
        let na = (a | p.set) & !p.clear;
        // “read-only” prevents changing the time — so first the time, then the attributes
        if p.modified.is_some() || p.created.is_some() {
            if a & 0x1 != 0 {
                win::set_attrs(t, a & !0x1)?;
            }
            win::set_times(t, p.modified, p.created)?;
        }
        win::set_attrs(t, na)?;
    }
    Ok(Some(Undo::Attrs(prev)))
}

// ---------------------------------------------------------------- links

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LinkKind {
    Shortcut,
    Hard,
    Symbolic,
    Junction,
}

impl LinkKind {
    pub fn title(self) -> &'static str {
        match self {
            LinkKind::Shortcut => crate::i18n::t("Ярлик (.lnk)"),
            LinkKind::Hard => crate::i18n::t("Жорстке посилання (лише файли, той самий диск)"),
            LinkKind::Symbolic => crate::i18n::t("Символьне посилання (потрібен режим розробника або адміністратор)"),
            LinkKind::Junction => crate::i18n::t("Точка з'єднання / junction (лише теки)"),
        }
    }
}

/// Make a link to every file in the folder `dest`. Returns the undo (remove what was created).
pub fn make_links(kind: LinkKind, files: Vec<PathBuf>, dest: PathBuf) -> Result<Option<Undo>, String> {
    let mut created = Vec::new();
    for f in &files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let same = f.parent() == Some(dest.as_path());
        let target = match kind {
            LinkKind::Shortcut => dest.join(if same { crate::tr!("{name} - ярлик.lnk", name) } else { format!("{name}.lnk") }),
            _ => dest.join(if same { crate::tr!("{name} (посилання)", name) } else { name.clone() }),
        };
        if target.exists() {
            return Err(crate::tr!("«{}» уже існує", target.display()));
        }
        match kind {
            LinkKind::Shortcut => win::create_shortcut(f, &target)?,
            LinkKind::Hard => {
                if f.is_dir() {
                    return Err(crate::i18n::t("Жорстке посилання можна створити лише для файлу").into());
                }
                win::hard_link(f, &target)?
            }
            LinkKind::Symbolic => win::symlink(f, &target, f.is_dir())?,
            LinkKind::Junction => {
                if !f.is_dir() {
                    return Err(crate::i18n::t("Junction можна створити лише для теки").into());
                }
                win::junction(f, &target)?
            }
        }
        created.push(target);
    }
    Ok(Some(Undo::Recycle(created)))
}

// ---------------------------------------------------------------- splitting and joining

const UNITS: [(crate::i18n::TextKey, u64); 3] = [(k!("КБ"), 1 << 10), (k!("МБ"), 1 << 20), (k!("ГБ"), 1 << 30)];

pub struct SplitDlg {
    pub file: PathBuf,
    size: String,
    unit: usize,
    dest: String,
    err: Option<String>,
}

impl SplitDlg {
    pub fn new(file: PathBuf, dest: PathBuf) -> Self {
        SplitDlg { file, size: "100".into(), unit: 1, dest: dest.to_string_lossy().into_owned(), err: None }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<DlgOut<(PathBuf, u64, PathBuf)>> {
        let total = std::fs::metadata(&self.file).map(|m| m.len()).unwrap_or(0);
        ui.label(crate::tr!("Файл: {} ({})", self.file.file_name().unwrap_or_default().to_string_lossy(), fmt_size(total)));
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Розмір частини:"));
            ui.add(TextEdit::singleline(&mut self.size).desired_width(70.0));
            egui::ComboBox::from_id_salt("split-unit").width(50.0).selected_text(UNITS[self.unit].0.t()).show_ui(ui, |ui| {
                for (i, (n, _)) in UNITS.iter().enumerate() {
                    ui.selectable_value(&mut self.unit, i, n.t());
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Готові розміри:"));
            for (n, v, u) in [(crate::i18n::t("700 МБ (CD)"), "700", 1), (crate::i18n::t("4 ГБ − 1 МБ (FAT32)"), "4095", 1), (crate::i18n::t("25 МБ (пошта)"), "25", 1)] {
                if ui.button(n).clicked() {
                    self.size = v.into();
                    self.unit = u;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Куди:"));
            ui.add(TextEdit::singleline(&mut self.dest).desired_width(f32::INFINITY));
        });
        let part = self.size.trim().replace(',', ".").parse::<f64>().ok().map(|v| (v * UNITS[self.unit].1 as f64) as u64);
        if let Some(p) = part.filter(|p| *p > 0) {
            ui.label(RichText::new(crate::tr!("Буде частин: {}  (.001, .002, …)", total.div_ceil(p))).color(crate::theme::pal().dim));
        }
        if let Some(e) = &self.err {
            ui.colored_label(crate::theme::pal().error, e);
        }
        ui.separator();
        let mut out = None;
        let row = crate::app::dialog_buttons(ui, Some((crate::i18n::t("   Розбити   "), true)), crate::i18n::t("Скасувати"), |_| {});
        match crate::app::dialog_enter(ui, row) {
            Some(true) => {
                let dest = PathBuf::from(self.dest.trim());
                match part.filter(|p| *p > 0) {
                    None => self.err = Some(crate::i18n::t("Розмір має бути додатним числом").into()),
                    Some(p) if total.div_ceil(p) > 999 => self.err = Some(crate::i18n::t("Вийде понад 999 частин — збільште розмір").into()),
                    Some(_) if !dest.is_dir() => self.err = Some(crate::i18n::t("Теку призначення не знайдено").into()),
                    Some(p) => out = Some(DlgOut::Apply((self.file.clone(), p, dest))),
                }
            }
            Some(false) => out = Some(DlgOut::Cancel),
            None => {}
        }
        out
    }
}

pub fn split_file(file: &Path, part: u64, dest: &Path) -> Result<Option<Undo>, String> {
    let io = |e: std::io::Error| crate::model::io_err(&e);
    let mut f = std::fs::File::open(file).map_err(io)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut created = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 1;
    loop {
        let path = dest.join(format!("{name}.{n:03}"));
        let mut written = 0u64;
        let mut out: Option<std::fs::File> = None;
        while written < part {
            let want = ((part - written) as usize).min(buf.len());
            let got = f.read(&mut buf[..want]).map_err(io)?;
            if got == 0 {
                break;
            }
            if out.is_none() {
                if path.exists() {
                    return Err(crate::tr!("«{}» уже існує", path.display()));
                }
                out = Some(std::fs::File::create(&path).map_err(io)?);
                created.push(path.clone());
            }
            out.as_mut().unwrap().write_all(&buf[..got]).map_err(io)?;
            written += got as u64;
        }
        if written < part {
            break;
        }
        n += 1;
    }
    Ok(Undo::made(created, &[file.to_path_buf()]))
}

/// Looks like a part of a divided file. The item of the menu is there also when a part is missing: it used to vanish, and
/// nobody was told why (until 0.57).
pub fn is_part(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((base, num)) = name.rsplit_once('.').filter(|x| !x.0.is_empty() && x.1.len() == 3 && x.1.chars().all(|c| c.is_ascii_digit())) else { return false };
    let k: usize = num.parse().unwrap_or(0);
    k == 1 || k > 1 && [1, 2, k - 1, k + 1].into_iter().any(|i| i != k && p.with_file_name(format!("{base}.{i:03}")).is_file())
}

/// The first part that is not there.
pub fn missing_part(any: &Path) -> Option<String> {
    let base = any.file_stem()?.to_string_lossy().into_owned();
    (1..1000).map(|i| format!("{base}.{i:03}")).find(|n| !any.with_file_name(n).is_file())
}

/// What speaks against these being all the parts and whole ones: usually all are of one size, only the last one is smaller.
pub fn join_doubt(parts: &[PathBuf]) -> Option<String> {
    let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let size: Vec<u64> = parts.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).collect();
    let (first, last) = (*size.first()?, *size.last()?);
    if let Some(i) = size[..size.len() - 1].iter().position(|s| *s != first) {
        return Some(crate::tr!("Частина «{}» має інший розмір, ніж «{}»: можливо, вона неповна.", name(&parts[i]), name(&parts[0])));
    }
    if last > first {
        return Some(crate::tr!("Остання частина «{}» більша за інші: можливо, інші неповні.", name(parts.last()?)));
    }
    (last == first).then(|| crate::tr!("Усі частини однакового розміру, а остання зазвичай менша: можливо, бракує «{}».", missing_part(&parts[0]).unwrap_or_default()))
}

/// Parts for joining: by any part “x.001”/“x.002”… find all of them in order.
pub fn join_parts(any: &Path) -> Option<(Vec<PathBuf>, String)> {
    let name = any.file_name()?.to_string_lossy().into_owned();
    let (base, num) = name.rsplit_once('.')?;
    if num.len() != 3 || !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let dir = any.parent()?;
    let parts: Vec<PathBuf> =
        (1..).map(|i| dir.join(format!("{base}.{i:03}"))).take_while(|p| p.is_file()).collect();
    (parts.len() > 1).then(|| (parts, base.to_string()))
}

pub fn join_files(parts: &[PathBuf], out: &Path) -> Result<Option<Undo>, String> {
    let io = |e: std::io::Error| crate::model::io_err(&e);
    if out.exists() {
        return Err(crate::tr!("«{}» уже існує", out.display()));
    }
    // “.001, .002, .004”: without the third one the result would be broken, and “done” was said (until 0.56.5)
    if let Some((dir, base)) = parts.first().and_then(|p| Some((p.parent()?, p.file_stem()?.to_string_lossy().to_lowercase()))) {
        let after = crate::model::kids(dir)?.into_iter().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.rsplit_once('.').is_some_and(|(b, x)| b == base && x.len() == 3 && x.parse::<usize>().is_ok_and(|k| k > parts.len()))
        });
        if after {
            return Err(crate::tr!("Бракує частини «{}»", format!("{}.{:03}", parts[0].file_stem().unwrap_or_default().to_string_lossy(), parts.len() + 1)));
        }
    }
    let mut o = std::fs::File::create_new(out).map_err(io)?;
    let done = parts.iter().try_for_each(|p| std::io::copy(&mut std::fs::File::open(p)?, &mut o).map(|_| ()));
    if let Err(e) = done {
        // half of a file must not stand there under the name of the whole one
        drop(o);
        let _ = std::fs::remove_file(out);
        return Err(io(e));
    }
    Ok(Undo::made(vec![out.to_path_buf()], parts))
}

// ---------------------------------------------------------------- summary of types and export

/// (type, count, size), by descending size.
pub fn type_summary(entries: &[&Entry]) -> Vec<(String, usize, u64)> {
    let mut m: std::collections::HashMap<String, (usize, u64)> = Default::default();
    for e in entries {
        let k = m.entry(e.type_name.clone()).or_default();
        k.0 += 1;
        k.1 += e.size_val().unwrap_or(0);
    }
    let mut v: Vec<_> = m.into_iter().map(|(k, (n, s))| (k, n, s)).collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)));
    v
}

pub fn summary_ui(ui: &mut Ui, rows: &[(String, usize, u64)]) -> Option<String> {
    let mut pick = None;
    let total: u64 = rows.iter().map(|r| r.2).sum();
    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        egui::Grid::new("types").num_columns(4).striped(true).spacing([16.0, 3.0]).show(ui, |ui| {
            for h in [crate::i18n::t("Тип"), crate::i18n::t("Кількість"), crate::i18n::t("Розмір"), ""] {
                ui.label(RichText::new(h).color(crate::theme::pal().dim));
            }
            ui.end_row();
            for (t, n, s) in rows {
                ui.label(t);
                ui.label(n.to_string());
                ui.label(format!("{}  ({:.0}%)", fmt_size(*s), if total > 0 { *s as f64 * 100.0 / total as f64 } else { 0.0 }));
                if ui.small_button(crate::i18n::t("Виділити")).clicked() {
                    pick = Some(t.clone());
                }
                ui.end_row();
            }
        });
    });
    pick
}

/// The table for the export: a header + rows.
pub fn export_rows(entries: &[&Entry]) -> Vec<[String; 7]> {
    let mut v = vec![[
        crate::i18n::t("Назва").to_string(),
        crate::i18n::t("Тека").into(),
        crate::i18n::t("Розмір (байт)").into(),
        crate::i18n::t("Тип").into(),
        crate::i18n::t("Змінено").into(),
        crate::i18n::t("Створено").into(),
        crate::i18n::t("Атрибути").into(),
    ]];
    for e in entries {
        v.push([
            e.name.clone(),
            e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            e.size_val().map(|s| s.to_string()).unwrap_or_default(),
            e.type_name.clone(),
            fmt_time(e.modified),
            fmt_time(e.created),
            crate::model::attrs_str(e.attrs),
        ]);
    }
    v
}

/// CSV for Excel (UTF-8 with a BOM, the separator is “;”).
pub fn write_csv(path: &Path, rows: &[[String; 7]]) -> Result<(), String> {
    let esc = |s: &str| {
        let s = &*crate::jobs::no_formula(s);
        if s.contains([';', '"', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut out = String::from("\u{FEFF}");
    for r in rows {
        out += &r.iter().map(|c| esc(c)).collect::<Vec<_>>().join(";");
        out += "\r\n";
    }
    std::fs::write(path, out).map_err(|e| crate::model::io_err(&e))
}

pub fn to_tsv(rows: &[[String; 7]]) -> String {
    rows.iter().map(|r| r.iter().map(|c| crate::jobs::no_formula(c)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_join_attrs_links() {
        let base = std::env::temp_dir().join(format!("teka-tools-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let data: Vec<u8> = (0..250_000u32).map(|i| (i % 253) as u8).collect();
        let f = base.join("великий.bin");
        std::fs::write(&f, &data).unwrap();
        split_file(&f, 100_000, &base).unwrap();
        let (parts, name) = join_parts(&base.join("великий.bin.002")).unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(name, "великий.bin");
        let out = base.join("зібраний.bin");
        join_files(&parts, &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), data);
        // the second one is missing
        std::fs::remove_file(&parts[1]).unwrap();
        std::fs::copy(&parts[0], base.join("великий.bin.002")).unwrap();
        std::fs::rename(&parts[2], base.join("великий.bin.004")).unwrap();
        let (p2, _) = join_parts(&parts[0]).unwrap();
        assert!(p2.len() == 2 && join_files(&p2, &base.join("no.bin")).is_err_and(|e| e.contains(".003")) && !base.join("no.bin").exists());

        // attributes and the date with undo
        let t = parse_time("01.02.2020 03:04").unwrap();
        let undo = apply_attrs(AttrPlan { files: vec![out.clone()], set: 0x1, clear: 0, modified: Some(t), created: None, recursive: false })
            .unwrap()
            .unwrap();
        let md = std::fs::metadata(&out).unwrap();
        assert!(md.permissions().readonly());
        assert_eq!(fmt_time(md.modified().ok()), "01.02.2020 03:04");
        undo.run().unwrap();
        assert!(!std::fs::metadata(&out).unwrap().permissions().readonly());

        // a hard link and a shortcut
        let sub = base.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        make_links(LinkKind::Hard, vec![out.clone()], sub.clone()).unwrap();
        assert_eq!(std::fs::read(sub.join("зібраний.bin")).unwrap().len(), data.len());
        win::com_init();
        make_links(LinkKind::Shortcut, vec![out.clone()], sub.clone()).unwrap();
        assert!(sub.join("зібраний.bin.lnk").exists());
        make_links(LinkKind::Junction, vec![sub.clone()], base.clone()).unwrap();
        assert!(base.join("sub (посилання)").join("зібраний.bin").exists());
        std::fs::remove_dir(base.join("sub (посилання)")).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[cfg(test)]
mod label_stream_tests {
    use super::*;

    #[test]
    fn label_in_ntfs_stream() {
        let p = std::env::temp_dir().join(format!("teka-label-{}.txt", std::process::id()));
        std::fs::write(&p, "x").unwrap();
        let before = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        write_label_stream(&p, 3);
        // %TEMP% may not be on NTFS — then there are no streams and nothing to check
        if let Some(l) = read_label_stream(&p) {
            assert_eq!(l, 3);
            assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before, "час зміни не має змінюватися");
            // the label travels with the file
            let q = p.with_extension("moved.txt");
            std::fs::rename(&p, &q).unwrap();
            assert_eq!(read_label_stream(&q), Some(3));
            write_label_stream(&q, 0);
            assert_eq!(read_label_stream(&q), None);
            std::fs::remove_file(&q).unwrap();
        } else {
            std::fs::remove_file(&p).unwrap();
        }
    }
}

#[cfg(test)]
mod label_defs_tests {
    use super::*;

    #[test]
    fn custom_label_names_and_colors() {
        // change only the last label and bring it back at once (the state is shared by all tests)
        let mut defs: Vec<(String, [u8; 3])> = LABELS.iter().map(|(_, c)| (String::new(), [c.r(), c.g(), c.b()])).collect();
        defs[6] = ("Архів".into(), [10, 20, 30]);
        set_labels(&defs);
        let (name, col) = (label_name(7), label_color(7));
        let by_new = label_by_name("Архів");
        let by_old = label_by_name("Сіра");
        set_labels(&[]);
        assert_eq!(name, "Архів");
        assert_eq!(col, Some(Color32::from_rgb(10, 20, 30)));
        assert_eq!(by_new, Some(6));
        assert_eq!(by_old, Some(6), "старі фільтри з типовою назвою працюють");
        assert_eq!(label_name(1), "Червона");
        assert_eq!(label_name(7), "Сіра");
    }
}

#[cfg(test)]
mod parts_tests {
    use super::*;

    #[test]
    fn missing_and_short_parts_are_told() {
        let d = std::env::temp_dir().join("teka-parts-told");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let put = |k: usize, n: usize| std::fs::write(d.join(format!("a.b.{k:03}")), vec![7u8; n]).unwrap();
        let p = |k: usize| d.join(format!("a.b.{k:03}"));
        put(1, 10);
        assert!(is_part(&p(1)) && join_parts(&p(1)).is_none());
        assert_eq!(missing_part(&p(1)).as_deref(), Some("a.b.002"));
        put(2, 10);
        put(3, 4);
        let doubt = |k| join_doubt(&join_parts(&p(k)).unwrap().0);
        assert_eq!(doubt(1), None);
        put(2, 9);
        assert!(doubt(3).unwrap().contains("a.b.002"));
        put(2, 10);
        std::fs::remove_file(p(3)).unwrap();
        assert!(doubt(2).unwrap().contains("a.b.003"));
        std::fs::remove_file(p(1)).unwrap();
        put(3, 4);
        assert!(is_part(&p(2)) && join_parts(&p(2)).is_none());
        assert_eq!(missing_part(&p(2)).as_deref(), Some("a.b.001"));
        // a name that only looks like it
        std::fs::write(d.join("photo.123"), "x").unwrap();
        assert!(!is_part(&d.join("photo.123")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
