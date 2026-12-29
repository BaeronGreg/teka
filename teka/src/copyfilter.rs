//! Copying/moving with a filter: of the selected files and folders only the files matching the pattern, size and
//! date are transferred; the folder structure is kept.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, RichText, TextEdit, Ui};

use crate::jobs::Undo;
use crate::pane::wild_match;

#[derive(Clone)]
pub struct CopyFilter {
    /// Patterns separated by “;” (`*.jpg;*.png`); empty — all files.
    pub pattern: String,
    /// Exclude by a pattern.
    pub exclude: String,
    pub min_kb: String,
    pub max_kb: String,
    /// Changed within the last N days (empty — any time).
    pub days: String,
    pub mv: bool,
    /// Keep the folder structure (otherwise — everything into one folder).
    pub structure: bool,
    pub first: bool,
    pub err: Option<String>,
    /// A filter from the library (instead of the simple fields): (name, conditions).
    pub lib: Option<(String, crate::filters::Node)>,
}

impl CopyFilter {
    pub fn new(mv: bool) -> Self {
        CopyFilter {
            pattern: String::new(),
            exclude: String::new(),
            min_kb: String::new(),
            max_kb: String::new(),
            days: String::new(),
            mv,
            structure: true,
            first: true,
            err: None,
            lib: None,
        }
    }

    /// The numbers of the form: size from, size to (bytes), changed since.
    #[allow(clippy::type_complexity)]
    fn limits(&self) -> Result<(Option<u64>, Option<u64>, Option<SystemTime>), String> {
        let num = |s: &str| -> Result<Option<u64>, String> {
            let s = s.trim().replace(',', ".");
            if s.is_empty() {
                return Ok(None);
            }
            s.parse::<f64>().ok().filter(|v| *v >= 0.0).map(|v| Some((v * 1024.0) as u64)).ok_or_else(|| crate::i18n::t("Розмір має бути числом (КБ)").to_string())
        };
        let (min, max) = (num(&self.min_kb)?, num(&self.max_kb)?);
        let since = match self.days.trim() {
            "" => None,
            d => Some(crate::model::days_ago(d.parse::<u32>().map_err(|_| crate::i18n::t("Кількість днів має бути числом").to_string())?.into())),
        };
        Ok((min, max, since))
    }

    /// Pairs (file, destination folder) for `sel` → `dest`.
    /// The files that pass the filter with the folders for them, and what could not be read.
    #[allow(clippy::type_complexity)]
    pub fn collect(&self, sel: &[PathBuf], dest: &Path) -> Result<(Vec<(PathBuf, PathBuf)>, Vec<String>), String> {
        let pats = split(&self.pattern);
        let excl = split(&self.exclude);
        let (min, max, since) = self.limits()?;
        let excluded = |n: &str| {
            let n = n.to_lowercase();
            excl.iter().any(|x| if x.contains(['*', '?']) { wild_match(&n, x) } else { n.contains(x.as_str()) })
        };
        if self.lib.as_ref().is_some_and(|(_, n)| n.uses_props()) {
            crate::win::com_init();
        }
        let compiled = self.lib.as_ref().map(|(_, n)| n.compile()).transpose()?;
        let ok = |p: &Path, md: &std::fs::Metadata| -> bool {
            if let Some(c) = &compiled {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                return c.matches(&crate::filters::Item::from_md(p, &name, md, 0, 0));
            }
            let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let hit = |ps: &[String]| ps.iter().any(|x| if x.contains(['*', '?']) { wild_match(&n, x) } else { n.contains(x.as_str()) });
            (pats.is_empty() || hit(&pats))
                && !hit(&excl)
                && !min.is_some_and(|m| md.len() < m)
                && !max.is_some_and(|m| md.len() > m)
                && !since.is_some_and(|s| md.modified().map_or(true, |t| t < s))
        };
        let (mut out, mut unread, mut links) = (Vec::new(), Vec::new(), Vec::new());
        let mut bad = |p: &Path, e: std::io::Error| unread.push(crate::tr!("«{}»: {}", p.display(), crate::model::io_err(&e)));
        for s in sel {
            // (chosen itself it is copied from, but nothing is taken out of the folder it leads to)
            if self.mv && s.is_dir() && std::fs::symlink_metadata(s).is_ok_and(|m| m.file_type().is_symlink()) {
                links.push(crate::tr!("«{}»: посилання на теку пропущено", s.display()));
                continue;
            }
            let md = match std::fs::metadata(s) {
                Ok(m) => m,
                Err(e) => {
                    bad(s, e);
                    continue;
                }
            };
            if md.is_file() {
                if ok(s, &md) {
                    out.push((s.clone(), dest.to_path_buf()));
                }
                continue;
            }
            if s.file_name().is_some_and(|n| excluded(&n.to_string_lossy())) {
                continue;
            }
            // a folder: walk it, keeping the path relative to the parent of the selected folder
            let base = s.parent().unwrap_or(s);
            let mut stack = vec![s.clone()];
            while let Some(d) = stack.pop() {
                let rd = match std::fs::read_dir(&d) {
                    Ok(r) => r,
                    Err(e) => {
                        bad(&d, e);
                        continue;
                    }
                };
                for e in rd {
                    let (e, md) = match e.and_then(|e| e.metadata().map(|m| (e, m))) {
                        Ok(x) => x,
                        Err(e) => {
                            bad(&d, e);
                            continue;
                        }
                    };
                    let p = e.path();
                    // not into a link to a folder: a move would take the files out of the folder it leads to, and taken for a file it
                    // brought all of that folder past the filter
                    if md.file_type().is_symlink() && p.is_dir() {
                        links.push(crate::tr!("«{}»: посилання на теку пропущено", p.display()));
                        continue;
                    }
                    if md.is_dir() {
                        if !excluded(&e.file_name().to_string_lossy()) {
                            stack.push(p);
                        }
                    } else if ok(&p, &md) {
                        let to = if self.structure { dest.join(d.strip_prefix(base).unwrap_or(Path::new(""))) } else { dest.to_path_buf() };
                        out.push((p, to));
                    }
                }
            }
        }
        unread.extend(links);
        if out.is_empty() && !unread.is_empty() {
            return Err(unread.join("; "));
        }
        if out.is_empty() {
            return Err(crate::i18n::t("Жоден файл не підходить під фільтр").into());
        }
        Ok((out, unread))
    }

    /// Content of the dialog: Some(true) — run, Some(false) — cancel.
    pub fn ui(&mut self, ui: &mut Ui, count: usize, dest: &Path, filters: &[crate::filters::Filter]) -> Option<bool> {
        let mut out = None;
        let mut enter = false;
        ui.label(crate::tr!("Вибрано: {count} · куди: {}", count, dest.display()));
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Фільтр з бібліотеки:"));
            let cur = self.lib.as_ref().map_or(crate::i18n::t("— прості умови нижче —").to_string(), |(n, _)| n.clone());
            egui::ComboBox::from_id_salt("cf-lib").selected_text(cur).show_ui(ui, |ui| {
                if ui.selectable_label(self.lib.is_none(), crate::i18n::t("— прості умови нижче —")).clicked() {
                    self.lib = None;
                }
                for f in filters {
                    if ui.selectable_label(self.lib.as_ref().is_some_and(|l| l.0 == f.name), &f.name).clicked() {
                        self.lib = Some((f.name.clone(), f.root.clone()));
                    }
                }
            });
        });
        if let Some((_, n)) = &self.lib {
            ui.label(RichText::new(n.describe()).small().color(crate::theme::pal().dim));
        }
        egui::Grid::new("copyfilter").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(crate::i18n::t("Лише файли:"));
            let r = ui.add(TextEdit::singleline(&mut self.pattern).desired_width(260.0).hint_text(crate::i18n::t("*.jpg;*.png (порожньо — усі)")));
            if std::mem::take(&mut self.first) {
                r.request_focus();
            }
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.end_row();
            ui.label(crate::i18n::t("Крім:"));
            ui.add(TextEdit::singleline(&mut self.exclude).desired_width(260.0).hint_text("*.tmp;Thumbs.db;node_modules"));
            ui.end_row();
            ui.label(crate::i18n::t("Розмір, КБ:"));
            ui.horizontal(|ui| {
                ui.label(crate::i18n::t("від"));
                ui.add(TextEdit::singleline(&mut self.min_kb).desired_width(70.0));
                ui.label(crate::i18n::t("до"));
                ui.add(TextEdit::singleline(&mut self.max_kb).desired_width(70.0));
            });
            ui.end_row();
            ui.label(crate::i18n::t("Змінені за:"));
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.days).desired_width(50.0));
                ui.label(crate::i18n::t("днів (порожньо — будь-коли)"));
            });
            ui.end_row();
            ui.label("");
            ui.vertical(|ui| {
                crate::app::close_lines(ui);
                ui.checkbox(&mut self.structure, crate::i18n::t("Зберегти структуру тек"));
                ui.checkbox(&mut self.mv, crate::i18n::t("Перемістити (а не копіювати)"));
            });
            ui.end_row();
        });
        if let Some(e) = &self.err {
            ui.colored_label(crate::theme::pal().error, e);
        }
        ui.label(RichText::new(crate::i18n::t("Шаблони без * і ? шукаються як частина назви; у «Крім» — і назви тек.")).small().color(crate::theme::pal().dim));
        let go = if self.mv { crate::i18n::t("   Перемістити   ") } else { crate::i18n::t("   Копіювати   ") };
        let row = crate::app::dialog_buttons(ui, Some((go, true)), crate::i18n::t("Скасувати"), |_| {});
        out = crate::app::dialog_enter(ui, row).or(out);
        if enter {
            out = Some(true);
        }
        if out == Some(true) {
            self.err = self.limits().err();
            if self.err.is_some() {
                out = None;
            }
        }
        out
    }
}

fn split(s: &str) -> Vec<String> {
    s.split(';').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect()
}

/// Transfer pairs (file, folder) through `copier` by destination folders; the Undo is shared. `errs` — what could not be read.
pub fn run(items: Vec<(PathBuf, PathBuf)>, mv: bool, mut errs: Vec<String>) -> Result<Option<Undo>, String> {
    let mut groups: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for (s, d) in items {
        groups.entry(d).or_default().push(s);
    }
    let mut made_dirs: Vec<PathBuf> = Vec::new();
    let mut undos: Vec<Undo> = Vec::new();
    for (dest, files) in groups {
        if !dest.exists() {
            // the topmost folder that did not exist yet — for Ctrl+Z
            let top = dest.ancestors().take_while(|a| !a.exists()).last().map(Path::to_path_buf);
            std::fs::create_dir_all(&dest).map_err(|e| crate::model::io_err(&e))?;
            if let Some(t) = top {
                if !made_dirs.iter().any(|m| t.starts_with(m)) {
                    made_dirs.push(t);
                }
            }
        }
        match crate::copier::run(files, dest.clone(), mv) {
            Ok(u) => undos.extend(u),
            Err(e) => {
                // what has been carried over until then can be taken back
                undos.extend(crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()).take());
                errs.push(e);
                if crate::copier::stopped() {
                    break;
                }
            }
        }
    }
    let mut undo = Undo::chain(undos);
    if !mv && !made_dirs.is_empty() {
        // the new folders go as a whole, at the end: what came out of the bin into them goes too
        let mut from = Vec::new();
        let mut v = match undo {
            Some(Undo::Steps(v)) => v,
            u => u.into_iter().collect(),
        };
        for u in &mut v {
            if let Undo::Copies { made, from: f } = u {
                made.retain(|p| !made_dirs.iter().any(|m| p.starts_with(m)));
                from.append(f);
            }
        }
        v.retain(|u| !matches!(u, Undo::Copies { made, .. } if made.is_empty()));
        v.push(Undo::Copies { made: made_dirs, from });
        v.reverse();
        undo = Undo::chain(v);
    }
    if !errs.is_empty() {
        *crate::copier::PART.lock().unwrap_or_else(|e| e.into_inner()) = undo;
        return Err(errs.join("; "));
    }
    Ok(undo)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not into a link: a move would empty the folder it leads to.
    #[test]
    fn links_are_left_out() {
        let d = std::env::temp_dir().join(format!("teka-cflink-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sel")).unwrap();
        std::fs::create_dir_all(d.join("far")).unwrap();
        std::fs::write(d.join("sel\\a.txt"), "a").unwrap();
        std::fs::write(d.join("far\\b.txt"), "b").unwrap();
        crate::win::junction(&d.join("far"), &d.join("sel\\link")).unwrap();
        let (v, said) = CopyFilter::new(true).collect(&[d.join("sel")], &d.join("to")).unwrap();
        assert_eq!((v.len(), said.len()), (1, 1), "{v:?} {said:?}");
        std::fs::remove_dir(d.join("sel\\link")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn filtered_copy_keeps_structure() {
        let _g = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("teka-cf-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("фото").join("2024")).unwrap();
        std::fs::create_dir_all(src.join("tmp")).unwrap();
        std::fs::write(src.join("фото").join("a.jpg"), "1").unwrap();
        std::fs::write(src.join("фото").join("2024").join("b.JPG"), "22").unwrap();
        std::fs::write(src.join("фото").join("c.txt"), "3").unwrap();
        std::fs::write(src.join("tmp").join("d.jpg"), "4").unwrap();
        std::fs::write(src.join("e.jpg"), "5").unwrap();
        let dest = base.join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let mut f = CopyFilter::new(false);
        f.pattern = "*.jpg".into();
        f.exclude = "tmp".into();
        let items = f.collect(&[src.join("фото"), src.join("tmp"), src.join("e.jpg")], &dest).unwrap();
        assert_eq!(items.0.len(), 3);
        let undo = run(items.0, false, items.1).unwrap();
        assert!(dest.join("фото").join("a.jpg").exists());
        assert!(dest.join("фото").join("2024").join("b.JPG").exists());
        assert!(!dest.join("фото").join("c.txt").exists());
        assert!(!dest.join("tmp").exists());
        assert!(dest.join("e.jpg").exists());
        // Ctrl+Z will remove the whole folder “фото” and e.jpg
        match undo {
            Some(Undo::Copies { made: v, .. }) => {
                assert!(v.contains(&dest.join("фото")) && v.contains(&dest.join("e.jpg")) && v.len() == 2, "{v:?}");
            }
            _ => panic!("undo"),
        }
        f.structure = false;
        f.pattern = "b.jpg".into();
        let items = f.collect(&[src.join("фото")], &dest.join("flat")).unwrap();
        assert_eq!(items.0, vec![(src.join("фото").join("2024").join("b.JPG"), dest.join("flat"))]);
        f.pattern = "*.png".into();
        assert!(f.collect(&[src.clone()], &dest).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
