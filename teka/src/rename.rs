//! Batch renaming (reworked in 0.46.7): the modes “pattern with * and ?”, “find and replace”, “regular expression”;
//! the old and new name; case and numbering; options (apply without a match too, number equal names, hide unchanged
//! ones, files in subfolders, equal names with different extensions as one); a preview with checkboxes; sets (ready
//! ones and own ones); “Apply” without closing and “Undo”. The renaming is safe, in two stages (`execute`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText, ScrollArea, TextEdit, Ui};
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq)]
pub enum CaseMode {
    Upper,
    Lower,
    Title,
    Sentence,
}

const CAPS: [(CaseMode, crate::i18n::TextKey); 4] = [
    (CaseMode::Upper, k!("ВСІ ВЕЛИКІ")),
    (CaseMode::Lower, k!("усі малі")),
    (CaseMode::Title, k!("Кожне Слово З Великої")),
    (CaseMode::Sentence, k!("Як у реченні")),
];

const MODES: [crate::i18n::TextKey; 3] = [k!("Шаблон з * і ?"), k!("Знайти й замінити"), k!("Регулярний вираз")];

/// Renaming settings; a set is the same with a name. The last used ones are saved.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    /// 0 — pattern with * and ?, 1 — find and replace, 2 — regular expression.
    pub mode: u8,
    pub old: String,
    pub new: String,
    pub case_sensitive: bool,
    /// Leave the extension alone (and do not search in it).
    pub ignore_ext: bool,
    pub cap_on: bool,
    pub cap: u8,
    pub num_on: bool,
    /// “0001” — what to start with and how many digits.
    pub num_from: String,
    pub num_by: i64,
    /// Apply the case and numbering to names that do not match the “Old name” too.
    pub always: bool,
    /// Equal new names — append “ (2)”, “ (3)”…
    pub auto_number: bool,
    pub hide_same: bool,
    pub subfolders: bool,
    pub folders_too: bool,
    /// “photo.jpg” and “photo.xmp” — one number.
    pub as_one: bool,
}

impl Default for Preset {
    fn default() -> Self {
        Preset {
            name: String::new(),
            mode: 0,
            old: "*".into(),
            new: "*".into(),
            case_sensitive: false,
            ignore_ext: true,
            cap_on: false,
            cap: 2,
            num_on: false,
            num_from: "1".into(),
            num_by: 1,
            always: false,
            auto_number: false,
            hide_same: false,
            subfolders: false,
            folders_too: false,
            as_one: false,
        }
    }
}

/// Ready sets (cannot be deleted; the names are translated).
fn builtins() -> Vec<Preset> {
    let d = Preset::default();
    vec![
        Preset { name: k!("Кожне Слово З Великої").id().into(), cap_on: true, cap: 2, ..d.clone() },
        Preset { name: k!("Безпечні для інтернету").id().into(), mode: 2, old: "[^A-Za-z0-9._-]+".into(), new: "_".into(), cap_on: true, cap: 1, always: true, ..d.clone() },
        Preset { name: k!("Пронумерувати файли").id().into(), new: "*_[#]".into(), num_on: true, num_from: "001".into(), ..d.clone() },
        Preset { name: k!("Дата й час на початку").id().into(), new: "[D]_[T]_*".into(), ..d.clone() },
        Preset { name: k!("Підкреслення → пробіли").id().into(), mode: 1, old: "_".into(), new: " ".into(), ..d.clone() },
        Preset { name: k!("Унікальні назви").id().into(), auto_number: true, ..d },
    ]
}

struct Row {
    path: PathBuf,
    old: String,
    /// `Ok(None)` — unchanged.
    new: Result<Option<String>, String>,
    on: bool,
}

/// What the drive says about the files: read beside the window, not anew with every letter of a rule.
struct Facts {
    /// The file, whether it is a folder, the date of the change.
    list: Vec<(PathBuf, bool, Option<std::time::SystemTime>)>,
    /// Folder → the names in it (lower case).
    names: HashMap<String, HashSet<String>>,
}

pub struct BatchRename {
    /// The selection (folders with their content, if “files in subfolders”).
    pub files: Vec<PathBuf>,
    pub p: Preset,
    /// Own sets (saved in the settings).
    pub presets: Vec<Preset>,
    /// The sets changed — save the settings.
    pub presets_changed: bool,
    rows: Vec<Row>,
    /// Cleared checkboxes of rows (by path).
    off: HashSet<PathBuf>,
    /// New names from the clipboard (a line per file) instead of the rules.
    manual: Option<Vec<String>>,
    /// Renames applied in this window — for “Undo” (the last one is at the end).
    undo: Vec<Vec<(PathBuf, PathBuf)>>,
    filter: String,
    save_as: Option<String>,
    status: Option<String>,
    dirty: bool,
    focus: bool,
    /// (With the contents of folders, with folders inside, the facts.)
    facts: Option<(bool, bool, crate::win::Late<Facts>)>,
    /// The renaming goes on: the window waits.
    pub busy: bool,
}

pub enum Outcome {
    /// Rename; `close` — and close the window (OK), otherwise leave it open (“Apply”).
    Apply { plan: Vec<(PathBuf, PathBuf)>, close: bool },
    /// Undo the last one applied in this window (the list “new → old”).
    Undo(Vec<(PathBuf, PathBuf)>),
    Cancel,
}

/// Height of the list of names: lower in a low window, or the title and the buttons would be off the screen.
fn list_h(ui: &Ui) -> f32 {
    (ui.ctx().content_rect().height() - 700.0).clamp(90.0, 300.0)
}

const HELP: crate::i18n::TextKey = k!("* і ? — частини старої назви · [#] номер · [N] назва без розширення · [E] розширення · [D] дата зміни · [T] час · [P] назва теки");

impl BatchRename {
    pub fn new(files: Vec<PathBuf>, last: Option<Preset>, presets: Vec<Preset>) -> Self {
        BatchRename {
            files,
            p: last.unwrap_or_default(),
            presets,
            presets_changed: false,
            rows: Vec::new(),
            off: HashSet::new(),
            manual: None,
            undo: Vec::new(),
            filter: String::new(),
            save_as: None,
            status: None,
            dirty: true,
            focus: true,
            facts: None,
            busy: false,
        }
    }

    /// Applied without closing: go on with the new names.
    pub fn applied(&mut self, undo: Vec<(PathBuf, PathBuf)>) {
        let m = Moves::new(&undo);
        self.files = self.files.iter().map(|f| m.now(f).unwrap_or_else(|| f.clone())).collect();
        self.status = Some(crate::tr!("Перейменовано: {}", undo.len()));
        self.undo.push(undo);
        self.manual = None;
        (self.dirty, self.facts) = (true, None);
    }

    /// “Undo” is done: the old names again.
    pub fn undone(&mut self, redo: &[(PathBuf, PathBuf)]) {
        if self.undo.pop().is_some() {
            let m = Moves::new(redo);
            self.files = self.files.iter().map(|f| m.now(f).unwrap_or_else(|| f.clone())).collect();
            self.status = Some(crate::tr!("Відмінено: {}", redo.len()));
        }
        (self.dirty, self.facts) = (true, None);
    }

    /// Files for renaming: the selection or, with “files in subfolders”, the content of the selected folders.
    fn expand(files: &[PathBuf], subfolders: bool, folders_too: bool) -> Vec<PathBuf> {
        if !subfolders {
            return files.to_vec();
        }
        let mut out = Vec::new();
        for f in files {
            if f.is_dir() {
                walk(f, folders_too, &mut out);
                if folders_too {
                    out.push(f.clone());
                }
            } else {
                out.push(f.clone());
            }
            if out.len() > 50_000 {
                break;
            }
        }
        out
    }

    /// Asks the drive about everything the rules need.
    fn ask(files: &[PathBuf], subfolders: bool, folders_too: bool) -> Facts {
        let mut names: HashMap<String, HashSet<String>> = HashMap::new();
        let mut list = Vec::new();
        for f in Self::expand(files, subfolders, folders_too) {
            if let Some(d) = f.parent() {
                // (a folder that cannot be read: nothing is replaced anyway, `rename_new`)
                names.entry(d.to_string_lossy().to_lowercase()).or_insert_with(|| crate::model::kids(d).unwrap_or_default().iter().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect());
            }
            let md = std::fs::metadata(&f).ok();
            list.push((f, md.as_ref().is_some_and(|m| m.is_dir()), md.and_then(|m| m.modified().ok())));
        }
        Facts { list, names }
    }

    fn compute(&mut self) {
        let p = self.p.clone();
        if self.facts.as_ref().is_none_or(|f| (f.0, f.1) != (p.subfolders, p.folders_too)) {
            let (files, sub, too) = (self.files.clone(), p.subfolders, p.folders_too);
            let paths: Vec<&Path> = self.files.iter().map(|f| f.as_path()).collect();
            let work = move || Self::ask(&files, sub, too);
            let late = if sub && !cfg!(test) { crate::win::Late::read(work) } else { crate::win::Late::of(&paths, work) };
            self.facts = Some((sub, too, late));
        }
        let Some(facts) = self.facts.as_mut().and_then(|f| f.2.get()) else {
            // not read yet: no names, nothing to press
            self.rows.clear();
            return;
        };
        self.dirty = false;
        let flags = if p.case_sensitive { "" } else { "(?i)" };
        let re = match p.mode {
            0 => Regex::new(&format!("{flags}^{}$", wild_to_regex(if p.old.is_empty() { "*" } else { &p.old }))).map_err(|_| ()),
            2 if !p.old.is_empty() => Regex::new(&format!("{flags}{}", p.old)).map_err(|_| ()),
            1 if !p.old.is_empty() => Regex::new(&format!("{flags}{}", regex::escape(&p.old))).map_err(|_| ()),
            _ => Err(()),
        };
        let bad_re = p.mode == 2 && !p.old.is_empty() && re.is_err();
        let repl = if p.mode == 2 { regex_repl(&p.new) } else { p.new.replace('$', "$$") };
        let (start, width) = parse_from(&p.num_from);
        let mut numbers: HashMap<String, i64> = HashMap::new();
        let mut k = 0i64;
        let mut m_i = 0usize;
        let mut rows: Vec<Row> = Vec::new();
        for (f, is_dir, changed) in &facts.list {
            let (full, is_dir) = (fname(f), *is_dir);
            let on = !self.off.contains(f);
            let (stem, ext) = match full.rfind('.') {
                Some(d) if d > 0 && !is_dir => (full[..d].to_string(), full[d + 1..].to_string()),
                _ => (full.clone(), String::new()),
            };
            let (target, tail) = if p.ignore_ext && !ext.is_empty() { (stem.clone(), format!(".{ext}")) } else { (full.clone(), String::new()) };
            if !on {
                rows.push(Row { path: f.clone(), old: full, new: Ok(None), on });
                continue;
            }
            // new names from the clipboard — in the order of the checked rows
            if let Some(m) = &self.manual {
                let n = m.get(m_i).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                m_i += 1;
                let new = n.filter(|n| *n != full);
                rows.push(Row { path: f.clone(), old: full, new: Ok(new), on });
                continue;
            }
            if bad_re {
                rows.push(Row { path: f.clone(), old: full, new: Err(crate::i18n::t("помилка в регулярному виразі").into()), on });
                continue;
            }
            let matched: Option<String> = match (&re, p.mode) {
                (Ok(r), 0) => r.captures(&target).map(|c| fill_wild(&p.new, &c)),
                (Ok(r), _) if r.is_match(&target) => Some(r.replace_all(&target, repl.as_str()).into_owned()),
                // an empty “Find” — the name as it is (then the case and number)
                (Err(_), 1 | 2) => Some(target.clone()),
                _ => None,
            };
            let Some(mut n) = matched.or_else(|| p.always.then(|| target.clone())) else {
                rows.push(Row { path: f.clone(), old: full, new: Ok(None), on });
                continue;
            };
            // the number: equal names with different extensions have one, if “as one”
            let key = format!("{}|{}", f.parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default(), stem.to_lowercase());
            let num = if p.as_one {
                *numbers.entry(key).or_insert_with(|| {
                    k += 1;
                    k - 1
                })
            } else {
                k += 1;
                k - 1
            };
            let number = format!("{:0w$}", start + p.num_by * num, w = width);
            if p.num_on && !n.contains("[#]") && !n.contains("[C]") {
                n.push('_');
                n.push_str(&number);
            }
            n = n.replace("[#]", &number).replace("[C]", &number).replace("[N]", &stem).replace("[E]", &ext).replace("[O]", &full);
            n = n.replace("[P]", &f.parent().and_then(|d| d.file_name()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
            if n.contains("[D]") || n.contains("[T]") {
                let parts = changed.and_then(crate::win::local_parts);
                if let Some([y, mo, d, h, mi]) = parts {
                    n = n.replace("[D]", &format!("{y}-{mo:02}-{d:02}")).replace("[T]", &format!("{h:02}-{mi:02}"));
                }
            }
            // “Leave the extension alone” — the case of the extension stays too
            if p.cap_on {
                n = apply_case(&n, CAPS[(p.cap as usize).min(CAPS.len() - 1)].0);
            }
            let new = format!("{n}{tail}");
            rows.push(Row { path: f.clone(), old: full.clone(), new: Ok((new != full).then_some(new)), on });
        }
        check(&mut rows, p.auto_number, &facts.names);
        self.rows = rows;
    }

    fn plan(&self) -> Vec<(PathBuf, PathBuf)> {
        let mut v: Vec<(PathBuf, PathBuf)> = self
            .rows
            .iter()
            .filter(|r| r.on)
            .filter_map(|r| match &r.new {
                Ok(Some(n)) => Some((r.path.clone(), r.path.with_file_name(n))),
                _ => None,
            })
            .collect();
        // deeper ones first: a folder is renamed after its content; those of one folder together (`execute`)
        v.sort_by(|(a, _), (b, _)| b.components().count().cmp(&a.components().count()).then_with(|| a.parent().cmp(&b.parent())));
        v
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let t = crate::i18n::t;
        let pal = crate::theme::pal();
        let mut out = None;
        let before = self.p.clone();
        if self.busy {
            ui.disable();
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(200.0);
                self.presets_ui(ui);
            });
            ui.separator();
            ui.vertical(|ui| {
                self.rules_ui(ui);
                if self.p != before {
                    self.dirty = true;
                    self.status = None;
                }
                if self.dirty {
                    self.compute();
                }
                self.rows_ui(ui);
                let errors = self.rows.iter().filter(|r| r.on && r.new.is_err()).count();
                let renames = self.rows.iter().filter(|r| r.on && matches!(r.new, Ok(Some(_)))).count();
                ui.horizontal(|ui| {
                    if let Some(m) = &self.manual {
                        ui.label(RichText::new(crate::tr!("Нові назви — з буфера обміну ({})", m.len())).color(pal.accent));
                        if ui.small_button(t("За правилами")).clicked() {
                            self.manual = None;
                            self.dirty = true;
                        }
                    } else if self.busy {
                        ui.label(RichText::new(t("Перейменування…")).color(pal.dim));
                    } else if self.dirty {
                        ui.label(RichText::new(crate::pane::READING.t()).color(pal.dim));
                    } else if errors > 0 {
                        ui.colored_label(pal.error, crate::tr!("Помилок: {errors}", errors));
                    } else if let Some(s) = &self.status {
                        ui.label(RichText::new(s).color(pal.dim));
                    } else {
                        ui.label(RichText::new(crate::tr!("Буде перейменовано: {renames}", renames)).color(pal.dim));
                    }
                });
                ui.separator();
                // the bottom row: on the left — the clipboard and “Undo”, on the right — OK · Cancel · Apply (of a
                // constant height: right_to_left in an ordinary row takes the whole height)
                let stroke = egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
                let btn = |s: &str| egui::Button::new(s).min_size(egui::vec2(92.0, 26.0)).stroke(stroke);
                let w = ui.available_width();
                ui.allocate_ui_with_layout(egui::vec2(w, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    self.clipboard_ui(ui);
                    if ui.add_enabled(!self.undo.is_empty(), btn(t("Відмінити"))).on_hover_text(t("Повернути назви, змінені в цьому вікні")).clicked() {
                        if let Some(u) = self.undo.last() {
                            out = Some(Outcome::Undo(u.clone()));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ok = errors == 0 && renames > 0;
                        if ui.add_enabled(ok, btn(t("Застосувати"))).on_hover_text(t("Перейменувати й лишити вікно відкритим")).clicked() {
                            out = Some(Outcome::Apply { plan: self.plan(), close: false });
                        }
                        if ui.add(btn(t("Скасувати"))).clicked() {
                            out = Some(Outcome::Cancel);
                        }
                        let ok_btn = crate::app::main_button("OK").min_size(egui::vec2(90.0, 26.0));
                        if ui.add_enabled(errors == 0 && !self.dirty, ok_btn).clicked() {
                            out = Some(if renames > 0 { Outcome::Apply { plan: self.plan(), close: true } } else { Outcome::Cancel });
                        }
                    });
                });
            });
        });
        out
    }

    /// On the left: ready and own sets, saving, searching.
    fn presets_ui(&mut self, ui: &mut Ui) {
        let t = crate::i18n::t;
        if ui.button(t("Зберегти набір…")).on_hover_text(t("Зберегти поточні налаштування як набір")).clicked() {
            self.save_as = Some(self.p.name.clone());
        }
        if let Some(name) = &mut self.save_as {
            let r = ui.add(TextEdit::singleline(name).hint_text(t("Назва набору")).desired_width(190.0));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ok = !name.trim().is_empty();
            let mut done = false;
            ui.horizontal(|ui| {
                if ui.add_enabled(ok, egui::Button::new(t("Зберегти"))).clicked() || (enter && ok) {
                    let mut np = self.p.clone();
                    np.name = name.trim().to_string();
                    self.presets.retain(|x| x.name != np.name);
                    self.presets.push(np);
                    self.presets_changed = true;
                    done = true;
                } else if ui.button(t("Скасувати")).clicked() {
                    done = true;
                }
            });
            if done {
                self.save_as = None;
            }
        }
        // the search is at the top, under “Save set…”: at the bottom under the list it “hung” in the middle of the
        // panel
        ui.add(TextEdit::singleline(&mut self.filter).hint_text(t("Шукати набір")).desired_width(190.0));
        let f = self.filter.to_lowercase();
        let mut load = None;
        let mut del = None;
        let all: Vec<(Option<usize>, Preset)> = builtins().into_iter().map(|x| (None, x)).chain(self.presets.iter().cloned().enumerate().map(|(i, x)| (Some(i), x))).collect();
        ScrollArea::vertical().id_salt("rn-presets").max_height(list_h(ui) + 130.0).min_scrolled_height(list_h(ui) + 130.0).auto_shrink([false, false]).show(ui, |ui| {
            crate::app::close_lines(ui);
            for (own, pr) in all {
                let shown = if own.is_some() { pr.name.clone() } else { crate::i18n::saved(&pr.name).to_string() };
                if !f.is_empty() && !shown.to_lowercase().contains(&f) {
                    continue;
                }
                ui.horizontal(|ui| {
                    // the set whose settings are in effect now is marked (the name does not count); clearing the
                    // mark restores the default settings
                    let same = Preset { name: self.p.name.clone(), ..pr.clone() } == self.p;
                    let mut on = same;
                    if ui.checkbox(&mut on, &shown).changed() {
                        load = Some(if on { pr.clone() } else { Preset::default() });
                    }
                    if let Some(j) = own {
                        if ui.small_button("✕").on_hover_text(t("Видалити набір")).clicked() {
                            del = Some(j);
                        }
                    }
                });
            }
        });
        if let Some(pr) = load {
            self.p = pr;
            self.manual = None;
        }
        if let Some(j) = del {
            self.presets.remove(j);
            self.presets_changed = true;
        }
    }

    /// Mode, old and new name, actions and options.
    fn rules_ui(&mut self, ui: &mut Ui) {
        let t = crate::i18n::t;
        let pal = crate::theme::pal();
        let p = &mut self.p;
        egui::Grid::new("rn-main").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(t("Режим:"));
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("rn-mode").width(220.0).selected_text(MODES[(p.mode as usize).min(2)].t()).show_ui(ui, |ui| {
                    for (i, m) in MODES.iter().enumerate() {
                        ui.selectable_value(&mut p.mode, i as u8, m.t());
                    }
                });
                crate::app::help_mark(ui, t("Шаблон: * — будь-який текст, ? — один знак, напр. *.jpeg → *.jpg.\nЗнайти й замінити: міняє шматок назви, решта лишається.\nРегулярний вираз — для складних правил; \\1 — те, що знайдено в перших дужках."));
                if ui.button(t("Скинути")).on_hover_text(t("Типові налаштування")).clicked() {
                    *p = Preset::default();
                }
            });
            ui.end_row();
            ui.label((match p.mode {
                0 => k!("Стара назва:"),
                1 => k!("Знайти:"),
                _ => k!("Вираз:"),
            }).t());
            ui.add(TextEdit::singleline(&mut p.old).desired_width(600.0).hint_text(match p.mode {
                0 => "*",
                1 => t("текст"),
                _ => "(\\d+)",
            }));
            ui.end_row();
            ui.label((if p.mode == 0 { k!("Нова назва:") } else { k!("Замінити на:") }).t());
            let r = ui.add(TextEdit::singleline(&mut p.new).desired_width(600.0).hint_text(if p.mode == 2 { "\\1" } else { "" }));
            if std::mem::take(&mut self.focus) {
                r.request_focus();
            }
            ui.end_row();
            ui.label("");
            // in the width of the list below: in one line it was cut at the edge
            ui.vertical(|ui| {
                ui.set_width(600.0);
                ui.add(egui::Label::new(RichText::new(HELP.t()).small().color(pal.dim)).wrap());
            });
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                ui.checkbox(&mut p.case_sensitive, t("Враховувати регістр"));
                ui.checkbox(&mut p.ignore_ext, t("Не чіпати розширення"));
            });
            ui.end_row();
        });
        ui.label(RichText::new(t("Дії")).strong().color(pal.accent));
        egui::Grid::new("rn-actions").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.checkbox(&mut p.cap_on, t("Регістр:"));
            ui.add_enabled_ui(p.cap_on, |ui| {
                egui::ComboBox::from_id_salt("rn-cap").width(220.0).selected_text(CAPS[(p.cap as usize).min(3)].1.t()).show_ui(ui, |ui| {
                    for (i, c) in CAPS.iter().enumerate() {
                        ui.selectable_value(&mut p.cap, i as u8, c.1.t());
                    }
                });
            });
            ui.end_row();
            ui.checkbox(&mut p.num_on, t("Нумерувати від:"));
            ui.add_enabled_ui(p.num_on, |ui| {
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut p.num_from).desired_width(70.0)).on_hover_text(t("«0001» — почати з 1 і писати 4 цифри"));
                    ui.label(t("крок"));
                    ui.add(egui::DragValue::new(&mut p.num_by).range(-1000..=1000));
                    ui.label(RichText::new(t("номер — там, де [#], або в кінці")).small().color(pal.dim));
                });
            });
            ui.end_row();
        });
        ui.label(RichText::new(t("Параметри")).strong().color(pal.accent));
        ui.columns(2, |c| {
            c.iter_mut().for_each(crate::app::close_lines);
            crate::app::check_help(&mut c[0], &mut p.always, t("Дії — і для назв без збігу"), t("Регістр і номер дістають і файли, назва яких не підходить під правило вгорі."));
            crate::app::check_help(&mut c[0], &mut p.auto_number, t("Номер до однакових назв"), t("Якщо за правилом кілька файлів мали б однакову назву, до неї додається номер. Без позначки такі файли не перейменовуються."));
            crate::app::check_help(&mut c[0], &mut p.as_one, t("Спільний номер для пар (jpg + raw)"), t("Під час нумерації «фото.jpg» і «фото.raw» дістають той самий номер."));
            c[1].checkbox(&mut p.subfolders, t("Перейменувати й файли в підтеках"));
            c[1].add_enabled_ui(p.subfolders, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.checkbox(&mut p.folders_too, t("і самі теки"));
                });
            });
            c[1].checkbox(&mut p.hide_same, t("Ховати незмінні в переліку"));
        });
    }

    /// Preview: checkbox, current and new name.
    fn rows_ui(&mut self, ui: &mut Ui) {
        let t = crate::i18n::t;
        let pal = crate::theme::pal();
        let all_on = self.rows.iter().all(|r| r.on);
        let hide = self.p.hide_same;
        let mut toggle: Option<(PathBuf, bool)> = None;
        let mut toggle_all: Option<bool> = None;
        let w = ui.available_width();
        egui::Frame::new().fill(pal.list_bg).stroke(egui::Stroke::new(1.0, pal.line)).corner_radius(4).inner_margin(6).show(ui, |ui| {
            ui.set_width(w - 14.0);
            let col = ((w - 70.0) / 2.0).max(120.0);
            ui.horizontal(|ui| {
                crate::app::close_lines(ui);
                let mut a = all_on;
                if ui.checkbox(&mut a, "").changed() {
                    toggle_all = Some(a);
                }
                cell(ui, col, egui::Label::new(RichText::new(t("Поточна назва")).strong()));
                cell(ui, col, egui::Label::new(RichText::new(t("Нова назва")).strong()));
            });
            ui.separator();
            ScrollArea::vertical().id_salt("rn-rows").max_height(list_h(ui)).min_scrolled_height(list_h(ui)).auto_shrink([false, false]).show(ui, |ui| {
                crate::app::close_lines(ui);
                for r in &self.rows {
                    if hide && r.on && matches!(r.new, Ok(None)) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        let mut on = r.on;
                        if ui.checkbox(&mut on, "").changed() {
                            toggle = Some((r.path.clone(), on));
                        }
                        cell(ui, col, egui::Label::new(&r.old).truncate()).on_hover_text(r.path.to_string_lossy());
                        let (txt, c) = match &r.new {
                            _ if !r.on => ("—".to_string(), pal.dim),
                            Ok(Some(n)) => (n.clone(), pal.accent),
                            Ok(None) => (r.old.clone(), pal.dim),
                            Err(e) => (format!("⚠ {e}"), pal.error),
                        };
                        cell(ui, col, egui::Label::new(RichText::new(txt).color(c)).truncate());
                    });
                }
            });
        });
        if let Some((path, on)) = toggle {
            if on {
                self.off.remove(&path);
            } else {
                self.off.insert(path);
            }
            self.dirty = true;
        }
        if let Some(on) = toggle_all {
            if on {
                self.off.clear();
            } else {
                self.off = self.rows.iter().map(|r| r.path.clone()).collect();
            }
            self.dirty = true;
        }
    }

    /// “Clipboard ▾”: copy the old or new names, paste new ones as a list.
    fn clipboard_ui(&mut self, ui: &mut Ui) {
        let t = crate::i18n::t;
        ui.menu_button(t("Буфер обміну ▾"), |ui| {
            if ui.button(t("Копіювати поточні назви")).clicked() {
                ui.ctx().copy_text(self.rows.iter().map(|r| r.old.as_str()).collect::<Vec<_>>().join("\r\n"));
                ui.close();
            }
            if ui.button(t("Копіювати нові назви")).clicked() {
                let v: Vec<String> = self
                    .rows
                    .iter()
                    .map(|r| match &r.new {
                        Ok(Some(n)) if r.on => n.clone(),
                        _ => r.old.clone(),
                    })
                    .collect();
                ui.ctx().copy_text(v.join("\r\n"));
                ui.close();
            }
            if ui.button(t("Вставити нові назви (по рядку на файл)")).clicked() {
                if let Some(txt) = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()) {
                    self.manual = Some(txt.lines().map(str::to_string).collect());
                    self.dirty = true;
                }
                ui.close();
            }
        });
    }
}

/// A preview cell of a given width, the text goes from the left edge.
fn cell(ui: &mut Ui, w: f32, l: egui::Label) -> egui::Response {
    ui.allocate_ui_with_layout(egui::vec2(w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(w);
        ui.add(l)
    })
    .inner
}

fn walk(dir: &Path, dirs: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<_> = rd.flatten().collect();
    v.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in v {
        if out.len() > 50_000 {
            return;
        }
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
            walk(&p, dirs, out);
            if dirs {
                out.push(p);
            }
        } else {
            out.push(p);
        }
    }
}

/// “*.jpg” → “(.*)\.jpg”: every * and ? is a group that the new name takes in order.
fn wild_to_regex(w: &str) -> String {
    let mut s = String::new();
    for ch in w.chars() {
        match ch {
            '*' => s.push_str("(.*)"),
            '?' => s.push_str("(.)"),
            c => s.push_str(&regex::escape(&c.to_string())),
        }
    }
    s
}

/// The new name from a pattern: * and ? in turn are the parts found by * and ? of the old name.
fn fill_wild(new: &str, c: &regex::Captures) -> String {
    let mut out = String::new();
    let mut g = 1;
    for ch in new.chars() {
        if ch == '*' || ch == '?' {
            out.push_str(c.get(g).map_or("", |m| m.as_str()));
            g += 1;
        } else {
            out.push(ch);
        }
    }
    out
}

/// “\1” in the replacement is the same as “${1}” (many editors write it like this).
fn regex_repl(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(ch) = it.next() {
        if ch == '\\' && it.peek().is_some_and(|c| c.is_ascii_digit()) {
            let mut n = String::new();
            while let Some(d) = it.peek().copied().filter(|c| c.is_ascii_digit()) {
                n.push(d);
                it.next();
            }
            out.push_str(&format!("${{{n}}}"));
        } else {
            out.push(ch);
        }
    }
    out
}

/// “0001” → (1, 4 digits); “7” → (7, 1).
fn parse_from(s: &str) -> (i64, usize) {
    let s = s.trim();
    let n = s.parse::<i64>().unwrap_or(1);
    let w = if s.starts_with('0') && s.len() > 1 { s.len() } else { 1 };
    (n, w)
}

/// Checks of the new names; `auto` — append “ (2)”, “ (3)”… to equal ones instead of an error.
fn check(rows: &mut [Row], auto: bool, names: &HashMap<String, HashSet<String>>) {
    let sources: HashSet<String> = rows.iter().map(|r| r.path.to_string_lossy().to_lowercase()).collect();
    let mut taken: HashSet<String> = HashSet::new();
    // names that stay (unchanged or unchecked) are already taken
    for r in rows.iter() {
        if !(r.on && matches!(r.new, Ok(Some(_)))) {
            taken.insert(dir_key(&r.path, &r.old));
        }
    }
    for r in rows.iter_mut() {
        let Ok(Some(new)) = r.new.clone() else { continue };
        if !r.on {
            continue;
        }
        let err = if new.trim().is_empty() {
            Some(crate::i18n::t("порожня назва"))
        } else if new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            Some(crate::i18n::t("недопустимі символи"))
        } else if new.ends_with(['.', ' ']) {
            Some(crate::i18n::t("закінчується крапкою чи пробілом"))
        } else {
            None
        };
        if let Some(e) = err {
            r.new = Err(e.into());
            continue;
        }
        let path = r.path.clone();
        let old = r.old.clone();
        let busy = |n: &str, taken: &HashSet<String>| {
            let target = path.with_file_name(n);
            taken.contains(&dir_key(&path, n)) || (names.get(&path.parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default()).is_some_and(|v| v.contains(&n.to_lowercase())) && !sources.contains(&target.to_string_lossy().to_lowercase()) && !n.eq_ignore_ascii_case(&old))
        };
        let mut name = new.clone();
        if busy(&name, &taken) {
            if !auto {
                r.new = Err(crate::i18n::t("така назва вже є").into());
                continue;
            }
            let (stem, ext) = match new.rfind('.') {
                Some(d) if d > 0 => (&new[..d], &new[d..]),
                _ => (new.as_str(), ""),
            };
            let mut k = 2;
            while busy(&format!("{stem} ({k}){ext}"), &taken) {
                k += 1;
            }
            name = format!("{stem} ({k}){ext}");
        }
        taken.insert(dir_key(&r.path, &name));
        r.new = Ok((name != r.old).then_some(name));
    }
}

fn dir_key(p: &Path, name: &str) -> String {
    format!("{}|{}", p.parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default(), name.to_lowercase())
}

fn fname(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn apply_case(s: &str, c: CaseMode) -> String {
    match c {
        CaseMode::Lower => s.to_lowercase(),
        CaseMode::Upper => s.to_uppercase(),
        CaseMode::Title => {
            let mut out = String::new();
            let mut start = true;
            for ch in s.chars() {
                if start && ch.is_alphabetic() {
                    out.extend(ch.to_uppercase());
                    start = false;
                } else {
                    out.extend(ch.to_lowercase());
                }
                if !ch.is_alphanumeric() && ch != '\'' && ch != '’' {
                    start = true;
                }
            }
            out
        }
        CaseMode::Sentence => {
            let low = s.to_lowercase();
            let mut it = low.chars();
            match it.next() {
                Some(f) => f.to_uppercase().chain(it).collect(),
                None => String::new(),
            }
        }
    }
}

/// Do the renaming, folder by folder: what stands in one after another in `plan` goes together. Returns the list (new, old) for undo,
/// and what went wrong. The list is in the order in which it can be carried out: a folder that got its new name last gets the old
/// one back first, or the paths of what is in it would lead nowhere (until 0.59). What cannot be renamed does not keep the others.
pub fn execute(plan: &[(PathBuf, PathBuf)]) -> (Vec<(PathBuf, PathBuf)>, Option<String>) {
    let (mut done, mut errs) = (Vec::new(), Vec::new());
    for part in plan.chunk_by(|a, b| a.0.parent() == b.0.parent()) {
        match in_one_folder(part) {
            Ok(v) => done.extend(v),
            // names that change places go all or none
            Err(_) if part.len() > 1 && !changes_places(part) => {
                for one in part.chunks(1) {
                    match in_one_folder(one) {
                        Ok(v) => done.extend(v),
                        Err(e) => errs.push(e),
                    }
                }
            }
            Err(e) => errs.push(e),
        }
    }
    done.reverse();
    let n = errs.len();
    errs.truncate(3);
    (done, (n > 0).then(|| format!("{}{}", errs.join("; "), if n > 3 { format!(" … +{}", n - 3) } else { String::new() })))
}

/// Whether some new name is the old one of another file.
fn changes_places(plan: &[(PathBuf, PathBuf)]) -> bool {
    let sources: HashSet<String> = plan.iter().map(|(f, _)| f.to_string_lossy().to_lowercase()).collect();
    plan.iter().any(|(_, t)| sources.contains(&t.to_string_lossy().to_lowercase()))
}

/// Renamings that have been done, (new, old) as `execute` gives them, made ready to be asked about many paths.
pub struct Moves(Vec<(PathBuf, HashMap<PathBuf, PathBuf>)>);

impl Moves {
    pub fn new(undo: &[(PathBuf, PathBuf)]) -> Self {
        let done: Vec<&(PathBuf, PathBuf)> = undo.iter().rev().collect();
        // in one folder all at once: of “a” and “b” that change places neither may be taken for the other after its turn
        Moves(done.chunk_by(|a, b| a.1.parent() == b.1.parent()).filter_map(|part| Some((part[0].1.parent()?.to_path_buf(), part.iter().map(|x| (x.1.clone(), x.0.clone())).collect()))).collect())
    }

    /// Where a path is now: its folders may have got other names too. `None` — where it was.
    pub fn now(&self, was: &Path) -> Option<PathBuf> {
        let mut p = was.to_path_buf();
        for (dir, names) in &self.0 {
            let Some(own) = p.strip_prefix(dir).ok().and_then(|r| r.components().next()).map(|c| dir.join(c)) else { continue };
            if let Some(new) = names.get(&own) {
                let rest = p.strip_prefix(&own).unwrap_or(Path::new(""));
                p = if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) };
            }
        }
        (p != was).then_some(p)
    }
}

/// `Moves::now` for one path.
#[cfg(test)]
fn now_at(p: &Path, undo: &[(PathBuf, PathBuf)]) -> PathBuf {
    Moves::new(undo).now(p).unwrap_or_else(|| p.to_path_buf())
}

/// All or nothing. If new names overlap with old ones — through temporary names.
fn in_one_folder(plan: &[(PathBuf, PathBuf)]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let need_tmp = changes_places(plan);
    let mut done = Vec::new();
    let err = |e: std::io::Error, f: &PathBuf| crate::tr!("Не вдалося перейменувати «{}»: {}", fname(f), crate::model::io_err(&e));
    // (temporary name, old name, new name) → the old names again
    let back = |v: &[(PathBuf, PathBuf, PathBuf)]| v.iter().rev().for_each(|(tmp, from, _)| drop(crate::win::rename_new(tmp, from)));
    if need_tmp {
        let pid = std::process::id();
        let mut staged = Vec::new();
        for (i, (from, to)) in plan.iter().enumerate() {
            let tmp = from.with_file_name(format!("~teka{pid}_{i}.tmp"));
            if let Err(e) = crate::win::rename_new(from, &tmp) {
                back(&staged);
                return Err(err(e, from));
            }
            staged.push((tmp, from.clone(), to.clone()));
        }
        for (k, (tmp, from, to)) in staged.iter().enumerate() {
            if let Err(e) = crate::win::rename_new(tmp, to) {
                // all or nothing: what is renamed already may stand on the old name of another file, so first back to the
                // temporary names, then to the old ones; no file may be left with a temporary name
                staged[..k].iter().rev().for_each(|(tmp, _, to)| drop(crate::win::rename_new(to, tmp)));
                back(&staged);
                let left: Vec<String> = staged.iter().filter(|(tmp, ..)| tmp.exists()).map(|(tmp, from, _)| format!("{} = {}", fname(from), fname(tmp))).collect();
                let mut text = err(e, from);
                if !left.is_empty() {
                    text.push_str(&format!("; {}", left.join(", ")));
                }
                return Err(text);
            }
            done.push((to.clone(), from.clone()));
        }
    } else {
        for (from, to) in plan {
            if let Err(e) = crate::win::rename_new(from, to) {
                done.iter().rev().for_each(|(to, from): &(PathBuf, PathBuf)| drop(crate::win::rename_new(to, from)));
                return Err(err(e, from));
            }
            done.push((to.clone(), from.clone()));
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thousands of renamed files and as many paths remembered: the window must not wait.
    #[test]
    fn many_moves() {
        let d = Path::new("C:\\d");
        let done: Vec<(PathBuf, PathBuf)> = (0..20_000).map(|i| (d.join(format!("n{i}")), d.join(format!("o{i}")))).collect();
        let t = std::time::Instant::now();
        let m = Moves::new(&done);
        for i in 0..20_000 {
            assert_eq!(m.now(&d.join(format!("o{i}"))), Some(d.join(format!("n{i}"))));
        }
        assert!(t.elapsed().as_secs_f32() < 3.0, "{:?}", t.elapsed());
        assert_eq!(m.now(Path::new("C:\\e\\o1")), None);
    }

    /// Labels go along with renamed files: of a folder with all that is in it, of two files that change places, there and back.
    #[test]
    fn labels_go_along() {
        let d = std::env::temp_dir().join(format!("teka-labgo-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Dir")).unwrap();
        for f in ["a.txt", "b.txt", "Dir\\In.txt"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        let key = |n: &str| crate::tools::label_key(&d.join(n));
        let was: HashMap<String, u8> = [(key("a.txt"), 1), (key("b.txt"), 2), (key("Dir\\In.txt"), 3), (key("other"), 4)].into();
        let mut m = was.clone();
        let to = |a: &str, b: &str| (d.join(a), d.join(b));
        let (done, wrong) = execute(&[to("Dir\\In.txt", "Dir\\Out.txt"), to("a.txt", "b.txt"), to("b.txt", "a.txt"), to("Dir", "New")]);
        assert_eq!(wrong, None);
        assert!(crate::app::move_keys(&mut m, &done));
        assert_eq!(m, [(key("b.txt"), 1), (key("a.txt"), 2), (key("New\\Out.txt"), 3), (key("other"), 4)].into());
        crate::app::move_keys(&mut m, &execute(&done).0);
        assert_eq!(m, was);
        assert!(!crate::app::move_keys(&mut m, &[to("no", "thing")]));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A taken name never destroys the other file; a failure in the middle leaves no temporary names (0.54).
    #[test]
    fn nothing_is_replaced() {
        let d = std::env::temp_dir().join(format!("teka-norepl-{}", std::process::id()));
        std::fs::create_dir_all(d.join("dir")).unwrap();
        let p = |n: &str| d.join(n);
        for n in ["a", "b", "c", "x"] {
            std::fs::write(p(n), n).unwrap();
        }
        assert!(crate::win::rename_new(&p("a"), &p("b")).is_err() && std::fs::read_to_string(p("b")).unwrap() == "b");
        std::fs::create_dir(p("empty")).unwrap();
        assert!(crate::win::rename_new(&p("dir"), &p("empty")).is_err() && p("dir").is_dir());
        crate::win::rename_new(&p("a"), &p("A")).unwrap();
        crate::win::rename_new(&p("A"), &p("a")).unwrap();
        let fails = |plan: &[(PathBuf, PathBuf)]| {
            let (done, e) = execute(plan);
            done.is_empty() && e.is_some()
        };
        assert!(fails(&[(p("a"), p("b"))]));
        // a and b change places, c would replace x
        assert!(fails(&[(p("a"), p("b")), (p("b"), p("a")), (p("c"), p("x"))]));
        // the first is renamed to the old name of the second, and the second fails
        assert!(fails(&[(p("a"), p("b")), (p("b"), p("x"))]));
        assert_eq!(["a", "b"].map(|n| std::fs::read_to_string(p(n)).unwrap()), ["a", "b"]);
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c", "dir", "empty", "x"]);
        assert_eq!(std::fs::read_to_string(p("x")).unwrap(), "x");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Folders and what is in them get new names together, and everything comes back; what cannot be renamed does not keep the rest.
    #[test]
    fn folders_with_their_files() {
        let d = std::env::temp_dir().join(format!("teka-rendeep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old/old2")).unwrap();
        for f in ["old/1.txt", "old/2.txt", "old/old2/x.txt", "free.txt", "taken.txt"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        let p = |s: &str| d.join(s);
        let mut plan = vec![(p("old"), p("new")), (p("old/1.txt"), p("old/2.txt")), (p("old/old2"), p("old/new2")), (p("old/2.txt"), p("old/1.txt")), (p("old/old2/x.txt"), p("old/old2/y.txt"))];
        plan.sort_by(|(a, _), (b, _)| b.components().count().cmp(&a.components().count()).then_with(|| a.parent().cmp(&b.parent())));
        let read = |s: &str| std::fs::read_to_string(p(s)).unwrap_or_default();
        let (undo, e) = execute(&plan);
        assert_eq!((undo.len(), e), (5, None));
        assert_eq!((read("new/1.txt"), read("new/2.txt"), read("new/new2/y.txt")), ("old/2.txt".into(), "old/1.txt".into(), "old/old2/x.txt".into()));
        assert_eq!(now_at(&p("old/old2/x.txt"), &undo), p("new/new2/y.txt"));
        let (redo, e) = execute(&undo);
        assert_eq!((redo.len(), e), (5, None));
        assert_eq!((read("old/1.txt"), read("old/2.txt"), read("old/old2/x.txt")), ("old/1.txt".into(), "old/2.txt".into(), "old/old2/x.txt".into()));
        assert_eq!(now_at(&p("new/new2/y.txt"), &redo), p("old/old2/x.txt"));
        assert_eq!(execute(&redo).0.len(), 5);
        // one name is taken: the other is renamed, and can be undone
        let (undo, e) = execute(&[(p("free.txt"), p("ok.txt")), (p("new"), p("taken.txt"))]);
        assert!(undo.len() == 1 && e.is_some() && p("ok.txt").is_file() && p("new").is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swap_names_and_rules() {
        let base = std::env::temp_dir().join(format!("teka-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let (a, b) = (base.join("a.txt"), base.join("b.txt"));
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();
        // swapping names — temporary names are needed
        let undo = execute(&[(a.clone(), b.clone()), (b.clone(), a.clone())]).0;
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "B");
        assert_eq!((now_at(&a, &undo), now_at(&b, &undo)), (b.clone(), a.clone()));
        let row = |k: usize| base.join(format!("photo{k}.jpg"));
        let shift: Vec<(PathBuf, PathBuf)> = (1..5).map(|k| (row(k + 1), row(k))).collect();
        for k in 1..5 {
            assert_eq!(now_at(&row(k), &shift), row(k + 1));
        }
        assert_eq!(execute(&undo).1, None);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");

        let names = |br: &BatchRename| br.plan().iter().map(|(_, t)| fname(t)).collect::<Vec<_>>();
        // “*” → “Argentina_[#]”, numbering from 0001
        let mut br = BatchRename::new(vec![a.clone(), b.clone()], None, Vec::new());
        br.p.new = "Argentina_[#]".into();
        br.p.num_on = true;
        br.p.num_from = "0001".into();
        br.compute();
        assert_eq!(names(&br), ["Argentina_0001.txt", "Argentina_0002.txt"]);
        // a cleared checkbox — the file is not renamed and takes no number
        br.off.insert(a.clone());
        br.compute();
        assert_eq!(names(&br), ["Argentina_0001.txt"]);
        br.off.clear();
        // a pattern with ? and *: parts of the old name
        br.p = Preset { old: "?.txt".into(), new: "файл-*".into(), ignore_ext: false, ..Preset::default() };
        br.compute();
        assert_eq!(names(&br), ["файл-a", "файл-b"]);
        // find and replace; case-sensitive — not found
        br.p = Preset { mode: 1, old: "A".into(), new: "x".into(), ..Preset::default() };
        br.compute();
        assert_eq!(names(&br), ["x.txt"]);
        br.p.case_sensitive = true;
        br.compute();
        assert!(names(&br).is_empty());
        // a regular expression with \1 and the case
        br.p = Preset { mode: 2, old: "^(.)$".into(), new: "\\1\\1".into(), cap_on: true, cap: 0, ..Preset::default() };
        br.compute();
        assert_eq!(names(&br), ["AA.txt", "BB.txt"]);
        // equal new names: an error or “ (2)”
        br.p = Preset { new: "same".into(), ..Preset::default() };
        br.compute();
        assert!(br.rows.iter().any(|r| r.new.is_err()));
        br.p.auto_number = true;
        br.compute();
        assert_eq!(names(&br), ["same.txt", "same (2).txt"]);
        // “Apply” without closing, then “Undo”
        let undo = execute(&br.plan()).0;
        br.applied(undo.clone());
        assert!(base.join("same (2).txt").exists());
        let redo = execute(&undo).0;
        br.undone(&redo);
        assert!(a.exists() && b.exists());
        assert_eq!(br.files, vec![a.clone(), b.clone()]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn helpers() {
        assert_eq!(parse_from("0001"), (1, 4));
        assert_eq!(parse_from("7"), (7, 1));
        assert_eq!(regex_repl("a\\1b\\12"), "a${1}b${12}");
        assert_eq!(wild_to_regex("*.j?g"), "(.*)\\.j(.)g");
    }
}
