//! Дрібні інструменти: атрибути й дати, посилання/ярлики, розбиття й об'єднання файлів,
//! зведення типів, експорт списку, мітки.

use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText, TextEdit, Ui};

use crate::jobs::Undo;
use crate::model::{fmt_size, fmt_time, Entry};
use crate::win;

// ---------------------------------------------------------------- мітки

/// Типові кольорові мітки (індекс + 1 зберігається в налаштуваннях; 0 — без мітки).
/// Поточні (з власними назвами й кольорами) — `labels()`.
pub const LABELS: [(&str, Color32); 7] = [
    ("Червона", Color32::from_rgb(235, 80, 80)),
    ("Помаранчева", Color32::from_rgb(245, 150, 60)),
    ("Жовта", Color32::from_rgb(235, 205, 60)),
    ("Зелена", Color32::from_rgb(90, 195, 100)),
    ("Синя", Color32::from_rgb(70, 150, 240)),
    ("Фіолетова", Color32::from_rgb(170, 110, 230)),
    ("Сіра", Color32::from_rgb(150, 150, 150)),
];

/// Власні назви й кольори міток («Налаштування → Визначення міток»).
/// Значки стану (на додачу до кольорових міток): значок і назва; номер у базі — індекс + 1.
/// Перше поле — назва значка з набору меню (`menuicons`), друге — назва стану.
pub const STATUSES: [(&str, &str); 6] = [("flag", "Прапорець"), ("star-filled", "Важливе"), ("check", "Готово"), ("circle-help", "Питання"), ("hourglass", "В роботі"), ("x", "Відхилено")];
/// Кольори значків стану (у тому ж порядку).
pub const STATUS_TONES: [crate::menuicons::Tone; 6] = {
    use crate::menuicons::Tone::*;
    [Red, Yellow, Green, Blue, Purple, Red]
};

/// Значок стану з набору меню і його колір (None для 0).
pub fn status_icon(s: u8) -> Option<(&'static str, crate::menuicons::Tone)> {
    let i = (s as usize).wrapping_sub(1);
    Some((STATUSES.get(i)?.0, STATUS_TONES[i]))
}

/// Назва стану (порожньо для 0).
pub fn status_name(s: u8) -> &'static str {
    STATUSES.get((s as usize).wrapping_sub(1)).map_or("", |x| x.1)
}

static CUR_LABELS: std::sync::RwLock<[(&'static str, Color32); 7]> = std::sync::RwLock::new(LABELS);

/// Поточні мітки: назва й колір (типові, якщо не змінено в налаштуваннях).
pub fn labels() -> [(&'static str, Color32); 7] {
    *CUR_LABELS.read().unwrap()
}

/// Застосувати власні визначення (порожня назва — типова). Рядки «витікають» навмисно:
/// змінюються рідко, а `&'static str` дозволяє не чіпати всі місця, де мітки показуються.
pub fn set_labels(defs: &[(String, [u8; 3])]) {
    let mut v = LABELS;
    for (i, (n, c)) in defs.iter().enumerate().take(v.len()) {
        let name: &'static str = if n.trim().is_empty() { LABELS[i].0 } else { Box::leak(n.trim().to_string().into_boxed_str()) };
        v[i] = (name, Color32::from_rgb(c[0], c[1], c[2]));
    }
    *CUR_LABELS.write().unwrap() = v;
}

/// Номер мітки за назвою (поточною або типовою — щоб старі фільтри не ламалися після перейменування).
pub fn label_by_name(n: &str) -> Option<usize> {
    labels().iter().position(|x| x.0 == n).or_else(|| LABELS.iter().position(|x| x.0 == n))
}

/// Мітка в альтернативному потоці NTFS (`файл:teka.label`): мандрує разом з файлом при
/// перейменуванні й переміщенні будь-якою програмою (на томах NTFS).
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

/// Записати (0 — прибрати) мітку в потік; час зміни файлу відновлюється, щоб синхронізація
/// й резервні копії не вважали файл зміненим. Помилки (FAT, лише читання, мережа) ігноруються.
pub fn write_label_stream(p: &Path, l: u8) {
    use std::os::windows::fs::OpenOptionsExt;
    let md = std::fs::metadata(p).ok();
    let r = if l == 0 { std::fs::remove_file(label_stream(p)).map(|_| ()) } else { std::fs::write(label_stream(p), l.to_string()) };
    if r.is_err() {
        return;
    }
    // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS (для тек)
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

// ---------------------------------------------------------------- атрибути й дати

#[derive(Clone, Copy, PartialEq)]
enum Tri {
    Keep,
    On,
    Off,
}

const ATTRS: [(u32, &str); 4] = [(0x1, "Лише для читання"), (0x2, "Прихований"), (0x4, "Системний"), (0x20, "Архівний")];

pub struct AttrDlg {
    pub files: Vec<PathBuf>,
    flags: [Tri; 4],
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
    /// Лише біти атрибутів одного файлу (вікно «Властивості»).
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

/// «дд.мм.рррр гг:хх» (локальний час) → SystemTime.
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
            modified: (false, time_text(first.and_then(|m| m.modified().ok()))),
            created: (false, time_text(first.and_then(|m| m.created().ok()))),
            recursive: false,
            err: None,
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<DlgOut<AttrPlan>> {
        ui.label(crate::tr!("Обрано: {}", crate::model::plural(self.files.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів"))));
        ui.add_space(4.0);
        for (i, (_, name)) in ATTRS.iter().enumerate() {
            let sym = match self.flags[i] {
                Tri::On => "☑",
                Tri::Off => "☐",
                Tri::Keep => "▣",
            };
            if ui.add(egui::Button::new(format!("{sym}  {name}")).frame(false)).on_hover_text(crate::i18n::t("☑ встановити · ☐ зняти · ▣ не змінювати")).clicked() {
                self.flags[i] = match self.flags[i] {
                    Tri::Keep => Tri::On,
                    Tri::On => Tri::Off,
                    Tri::Off => Tri::Keep,
                };
            }
        }
        ui.separator();
        egui::Grid::new("attr-dates").num_columns(2).show(ui, |ui| {
            ui.checkbox(&mut self.modified.0, crate::i18n::t("Змінено:"));
            ui.add_enabled(self.modified.0, TextEdit::singleline(&mut self.modified.1).desired_width(160.0));
            ui.end_row();
            ui.checkbox(&mut self.created.0, crate::i18n::t("Створено:"));
            ui.add_enabled(self.created.0, TextEdit::singleline(&mut self.created.1).desired_width(160.0));
            ui.end_row();
        });
        ui.label(RichText::new(crate::i18n::t("Формат: дд.мм.рррр гг:хх")).small().color(Color32::from_gray(140)));
        ui.checkbox(&mut self.recursive, crate::i18n::t("Також для вмісту вибраних тек"));
        if let Some(e) = &self.err {
            ui.colored_label(Color32::from_rgb(240, 110, 110), e);
        }
        ui.separator();
        let mut out = None;
        ui.horizontal(|ui| {
            if ui.button(crate::i18n::t("   Застосувати   ")).clicked() {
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
            if ui.button(crate::i18n::t("Скасувати")).clicked() {
                out = Some(DlgOut::Cancel);
            }
        });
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
        // «лише для читання» заважає змінювати час — тож спершу час, потім атрибути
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

// ---------------------------------------------------------------- посилання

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

/// Створити посилання на кожен файл у теці `dest`. Повертає відміну (прибрати створене).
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

// ---------------------------------------------------------------- розбиття й об'єднання

const UNITS: [(&str, u64); 3] = [("КБ", 1 << 10), ("МБ", 1 << 20), ("ГБ", 1 << 30)];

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
            egui::ComboBox::from_id_salt("split-unit").width(50.0).selected_text(crate::i18n::t(UNITS[self.unit].0)).show_ui(ui, |ui| {
                for (i, (n, _)) in UNITS.iter().enumerate() {
                    ui.selectable_value(&mut self.unit, i, crate::i18n::t(n));
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Готові розміри:"));
            for (n, v, u) in [(crate::i18n::t("700 МБ (CD)"), "700", 1), (crate::i18n::t("4 ГБ − 1 МБ (FAT32)"), "4095", 1), (crate::i18n::t("25 МБ (пошта)"), "25", 1)] {
                if ui.small_button(n).clicked() {
                    self.size = v.into();
                    self.unit = u;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Куди:"));
            ui.add(TextEdit::singleline(&mut self.dest).desired_width(420.0));
        });
        let part = self.size.trim().replace(',', ".").parse::<f64>().ok().map(|v| (v * UNITS[self.unit].1 as f64) as u64);
        if let Some(p) = part.filter(|p| *p > 0) {
            ui.label(RichText::new(crate::tr!("Буде частин: {}  (.001, .002, …)", total.div_ceil(p))).color(Color32::from_gray(160)));
        }
        if let Some(e) = &self.err {
            ui.colored_label(Color32::from_rgb(240, 110, 110), e);
        }
        ui.separator();
        let mut out = None;
        ui.horizontal(|ui| {
            if ui.button(crate::i18n::t("   Розбити   ")).clicked() {
                let dest = PathBuf::from(self.dest.trim());
                match part.filter(|p| *p > 0) {
                    None => self.err = Some(crate::i18n::t("Розмір має бути додатним числом").into()),
                    Some(_) if !dest.is_dir() => self.err = Some(crate::i18n::t("Теку призначення не знайдено").into()),
                    Some(p) => out = Some(DlgOut::Apply((self.file.clone(), p, dest))),
                }
            }
            if ui.button(crate::i18n::t("Скасувати")).clicked() {
                out = Some(DlgOut::Cancel);
            }
        });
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
    Ok(Some(Undo::Recycle(created)))
}

/// Частини для об'єднання: за будь-якою частиною «x.001»/«x.002»… знайти всі по порядку.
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
    let mut o = std::fs::File::create(out).map_err(io)?;
    for p in parts {
        let mut f = std::fs::File::open(p).map_err(io)?;
        std::io::copy(&mut f, &mut o).map_err(io)?;
    }
    Ok(Some(Undo::Recycle(vec![out.to_path_buf()])))
}

// ---------------------------------------------------------------- зведення типів і експорт

/// (тип, кількість, розмір), за спаданням розміру.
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
                ui.label(RichText::new(h).color(Color32::from_gray(160)));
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

/// Таблиця для експорту: заголовок + рядки.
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

/// CSV для Excel (UTF-8 з BOM, роздільник «;»).
pub fn write_csv(path: &Path, rows: &[[String; 7]]) -> Result<(), String> {
    let esc = |s: &str| {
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
    rows.iter().map(|r| r.join("\t")).collect::<Vec<_>>().join("\r\n")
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

        // атрибути й дата з відміною
        let t = parse_time("01.02.2020 03:04").unwrap();
        let undo = apply_attrs(AttrPlan { files: vec![out.clone()], set: 0x1, clear: 0, modified: Some(t), created: None, recursive: false })
            .unwrap()
            .unwrap();
        let md = std::fs::metadata(&out).unwrap();
        assert!(md.permissions().readonly());
        assert_eq!(fmt_time(md.modified().ok()), "01.02.2020 03:04");
        undo.run().unwrap();
        assert!(!std::fs::metadata(&out).unwrap().permissions().readonly());

        // жорстке посилання й ярлик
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
        // %TEMP% може бути не на NTFS — тоді потоків немає й перевіряти нічого
        if let Some(l) = read_label_stream(&p) {
            assert_eq!(l, 3);
            assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before, "час зміни не має змінюватися");
            // мітка мандрує з файлом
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
        // змінюємо лише останню мітку й одразу повертаємо (стан спільний для всіх тестів)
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
