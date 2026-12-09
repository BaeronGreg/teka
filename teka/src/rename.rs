//! Пакетне перейменування: шаблон з макросами, пошук/заміна (regex),
//! регістр, лічильник; попередній перегляд «було → стане»; безпечне виконання в два етапи.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, ScrollArea, TextEdit, Ui};
use regex::Regex;

#[derive(Clone, Copy, PartialEq)]
pub enum CaseMode {
    Keep,
    Lower,
    Upper,
    Title,
    Sentence,
}

impl CaseMode {
    const ALL: [(CaseMode, &'static str); 5] = [
        (CaseMode::Keep, "Без змін"),
        (CaseMode::Lower, "нижній регістр"),
        (CaseMode::Upper, "ВЕРХНІЙ РЕГІСТР"),
        (CaseMode::Title, "Кожне Слово З Великої"),
        (CaseMode::Sentence, "Як у реченні"),
    ];
}

pub struct BatchRename {
    pub files: Vec<PathBuf>,
    pub template: String,
    pub keep_ext: bool,
    pub find: String,
    pub replace: String,
    pub use_regex: bool,
    pub match_case: bool,
    pub case: CaseMode,
    pub start: i64,
    pub step: i64,
    pub digits: usize,
    preview: Vec<(String, Result<Option<String>, String>)>,
    dirty: bool,
    focus: bool,
}

pub enum Outcome {
    Apply(Vec<(PathBuf, PathBuf)>),
    Cancel,
}

const HELP: &str = "[N] назва без розширення · [E] розширення · [O] повна назва · [C] лічильник · [D] дата зміни · [T] час · [P] назва теки";

impl BatchRename {
    pub fn new(files: Vec<PathBuf>) -> Self {
        BatchRename {
            files,
            template: "[N]".into(),
            keep_ext: true,
            find: String::new(),
            replace: String::new(),
            use_regex: false,
            match_case: false,
            case: CaseMode::Keep,
            start: 1,
            step: 1,
            digits: 2,
            preview: Vec::new(),
            dirty: true,
            focus: true,
        }
    }

    fn compute(&mut self) {
        self.dirty = false;
        let re = if self.find.is_empty() {
            None
        } else {
            let pat = if self.use_regex { self.find.clone() } else { regex::escape(&self.find) };
            let pat = if self.match_case { pat } else { format!("(?i){pat}") };
            match Regex::new(&pat) {
                Ok(r) => Some(r),
                Err(_) => {
                    self.preview = self.files.iter().map(|f| (fname(f), Err(crate::i18n::t("Помилка у виразі пошуку").into()))).collect();
                    return;
                }
            }
        };
        let mut out = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            let full = fname(f);
            let is_dir = f.is_dir();
            let (stem, ext) = match full.rfind('.') {
                Some(p) if p > 0 && !is_dir => (full[..p].to_string(), full[p + 1..].to_string()),
                _ => (full.clone(), String::new()),
            };
            let md = std::fs::metadata(f).ok();
            let parts = md.and_then(|m| m.modified().ok()).and_then(crate::win::local_parts);
            let counter = self.start + self.step * i as i64;
            let tmpl = if self.template.trim().is_empty() { "[N]" } else { self.template.as_str() };
            let mut name = tmpl
                .replace("[N]", &stem)
                .replace("[E]", &ext)
                .replace("[O]", &full)
                .replace("[C]", &format!("{:0w$}", counter, w = self.digits))
                .replace("[P]", &f.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if let Some([y, mo, d, h, mi]) = parts {
                name = name.replace("[D]", &format!("{y}-{mo:02}-{d:02}")).replace("[T]", &format!("{h:02}-{mi:02}"));
            }
            if let Some(re) = &re {
                name = re.replace_all(&name, self.replace.as_str()).into_owned();
            }
            name = apply_case(&name, self.case);
            if self.keep_ext && !ext.is_empty() && !tmpl.contains("[E]") && !tmpl.contains("[O]") {
                let ext_c = match self.case {
                    CaseMode::Upper => ext.to_uppercase(),
                    CaseMode::Lower => ext.to_lowercase(),
                    _ => ext.clone(),
                };
                name = format!("{name}.{ext_c}");
            }
            out.push((full, name));
        }
        // перевірки
        let sources: HashSet<String> = self.files.iter().map(|f| f.to_string_lossy().to_lowercase()).collect();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (_, n) in &out {
            *seen.entry(n.to_lowercase()).or_default() += 1;
        }
        self.preview = out
            .into_iter()
            .zip(&self.files)
            .map(|((old, new), f)| {
                let r = if new == old {
                    Ok(None)
                } else if new.trim().is_empty() {
                    Err(crate::i18n::t("порожня назва").into())
                } else if new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                    Err(crate::i18n::t("недопустимі символи").into())
                } else if new.ends_with(['.', ' ']) {
                    Err(crate::i18n::t("закінчується крапкою чи пробілом").into())
                } else if seen[&new.to_lowercase()] > 1 {
                    Err(crate::i18n::t("повтор назви").into())
                } else {
                    let target = f.with_file_name(&new);
                    let t = target.to_string_lossy().to_lowercase();
                    if target.exists() && !sources.contains(&t) && !new.eq_ignore_ascii_case(&old) {
                        Err(crate::i18n::t("такий файл уже є").into())
                    } else {
                        Ok(Some(new))
                    }
                };
                (old, r)
            })
            .collect();
    }

    fn plan(&self) -> Vec<(PathBuf, PathBuf)> {
        self.files
            .iter()
            .zip(&self.preview)
            .filter_map(|(f, (_, r))| match r {
                Ok(Some(n)) => Some((f.clone(), f.with_file_name(n))),
                _ => None,
            })
            .collect()
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let mut changed = false;
        egui::Grid::new("batch-rename").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(crate::i18n::t("Шаблон назви:"));
            let r = ui.add(TextEdit::singleline(&mut self.template).desired_width(420.0));
            if std::mem::take(&mut self.focus) {
                r.request_focus();
            }
            changed |= r.changed();
            ui.end_row();
            ui.label("");
            ui.label(RichText::new(HELP).small().color(Color32::from_gray(150)));
            ui.end_row();
            ui.label("");
            changed |= ui.checkbox(&mut self.keep_ext, crate::i18n::t("Зберегти розширення")).changed();
            ui.end_row();
            ui.label(crate::i18n::t("Знайти:"));
            changed |= ui.add(TextEdit::singleline(&mut self.find).desired_width(420.0)).changed();
            ui.end_row();
            ui.label(crate::i18n::t("Замінити на:"));
            changed |= ui.add(TextEdit::singleline(&mut self.replace).desired_width(420.0).hint_text(crate::i18n::t("у regex можна $1, $2…"))).changed();
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut self.use_regex, crate::i18n::t("Регулярний вираз")).changed();
                changed |= ui.checkbox(&mut self.match_case, crate::i18n::t("Враховувати регістр")).changed();
            });
            ui.end_row();
            ui.label(crate::i18n::t("Регістр:"));
            egui::ComboBox::from_id_salt("case")
                .selected_text(CaseMode::ALL.iter().find(|c| c.0 == self.case).map_or("", |c| crate::i18n::t(c.1)))
                .show_ui(ui, |ui| {
                    for (c, n) in CaseMode::ALL {
                        changed |= ui.selectable_value(&mut self.case, c, crate::i18n::t(n)).changed();
                    }
                });
            ui.end_row();
            ui.label(crate::i18n::t("Лічильник [C]:"));
            ui.horizontal(|ui| {
                ui.label(crate::i18n::t("від"));
                changed |= ui.add(egui::DragValue::new(&mut self.start)).changed();
                ui.label(crate::i18n::t("крок"));
                changed |= ui.add(egui::DragValue::new(&mut self.step)).changed();
                ui.label(crate::i18n::t("цифр"));
                changed |= ui.add(egui::DragValue::new(&mut self.digits).range(1..=8)).changed();
            });
            ui.end_row();
        });
        if changed || self.dirty {
            self.compute();
        }
        ui.separator();
        let errors = self.preview.iter().filter(|p| p.1.is_err()).count();
        let renames = self.preview.iter().filter(|p| matches!(p.1, Ok(Some(_)))).count();
        ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("rename-preview").num_columns(3).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
                ui.label(RichText::new(crate::i18n::t("Було")).strong());
                ui.label("");
                ui.label(RichText::new(crate::i18n::t("Стане")).strong());
                ui.end_row();
                for (old, r) in &self.preview {
                    ui.label(old);
                    ui.label("→");
                    match r {
                        Ok(Some(n)) => ui.label(RichText::new(n).color(Color32::from_rgb(130, 200, 255))),
                        Ok(None) => ui.label(RichText::new(crate::i18n::t("без змін")).color(Color32::from_gray(130))),
                        Err(e) => ui.label(RichText::new(format!("⚠ {e}")).color(Color32::from_rgb(240, 110, 110))),
                    };
                    ui.end_row();
                }
            });
        });
        ui.separator();
        let mut out = None;
        ui.horizontal(|ui| {
            let ok = errors == 0 && renames > 0;
            if ui.add_enabled(ok, egui::Button::new(crate::tr!("Перейменувати ({renames})", renames))).clicked() {
                out = Some(Outcome::Apply(self.plan()));
            }
            if ui.button(crate::i18n::t("Скасувати")).clicked() {
                out = Some(Outcome::Cancel);
            }
            if errors > 0 {
                ui.colored_label(Color32::from_rgb(240, 110, 110), crate::tr!("Помилок: {errors}", errors));
            }
        });
        out
    }
}

fn fname(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn apply_case(s: &str, c: CaseMode) -> String {
    match c {
        CaseMode::Keep => s.to_string(),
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
                if !ch.is_alphanumeric() {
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

/// Виконати перейменування; якщо нові назви перетинаються зі старими — через тимчасові назви.
/// Повертає список (нова, стара) для відміни.
pub fn execute(plan: &[(PathBuf, PathBuf)]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let sources: HashSet<String> = plan.iter().map(|(f, _)| f.to_string_lossy().to_lowercase()).collect();
    let need_tmp = plan.iter().any(|(_, t)| sources.contains(&t.to_string_lossy().to_lowercase()));
    let mut done = Vec::new();
    let err = |e: std::io::Error, f: &PathBuf, n: usize| {
        crate::tr!("Не вдалося перейменувати «{}»: {} (виконано {n})", fname(f), crate::model::io_err(&e), n)
    };
    if need_tmp {
        let pid = std::process::id();
        let mut staged = Vec::new();
        for (i, (from, to)) in plan.iter().enumerate() {
            let tmp = from.with_file_name(format!("~teka{pid}_{i}.tmp"));
            std::fs::rename(from, &tmp).map_err(|e| err(e, from, done.len()))?;
            staged.push((tmp, from.clone(), to.clone()));
        }
        for (tmp, from, to) in staged {
            std::fs::rename(&tmp, &to).map_err(|e| err(e, &from, done.len()))?;
            done.push((to, from));
        }
    } else {
        for (from, to) in plan {
            std::fs::rename(from, to).map_err(|e| err(e, from, done.len()))?;
            done.push((to.clone(), from.clone()));
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_names_and_counter() {
        let base = std::env::temp_dir().join(format!("teka-rename-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let (a, b) = (base.join("a.txt"), base.join("b.txt"));
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();
        // обмін назвами — потрібні тимчасові назви
        let undo = execute(&[(a.clone(), b.clone()), (b.clone(), a.clone())]).unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "B");
        execute(&undo).unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");

        let mut br = BatchRename::new(vec![a.clone(), b.clone()]);
        br.template = "Фото_[C]".into();
        br.compute();
        let plan = br.plan();
        assert_eq!(plan[0].1.file_name().unwrap(), "Фото_01.txt");
        assert_eq!(plan[1].1.file_name().unwrap(), "Фото_02.txt");
        br.template = "[N]".into();
        br.find = "A".into();
        br.replace = "x".into();
        br.compute();
        assert_eq!(br.plan()[0].1.file_name().unwrap(), "x.txt");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
