//! The search panel at the bottom of the window: on the left — the conditions (name, text, type, date, time, size),
//! on the right — where to search (linked to the active pane), exclusions, the index, where to send the results. The
//! state `FindState` is stored in `teka.json` (the last search and presets). The search itself is in `search.rs`.

use std::path::PathBuf;

use eframe::egui::{self, RichText, TextEdit, Ui};
use serde::{Deserialize, Serialize};

use crate::search::{Kind, SearchSpec, DEFAULT_EXCLUDE};

/// Where to send the results.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Output {
    /// The active pane (a tab with the results instead of the current one).
    #[default]
    Source,
    /// The other pane.
    Dest,
    /// A new tab of the active pane.
    NewTab,
    /// A collection with a name.
    Collection,
}

const OUTPUTS: [(Output, crate::i18n::TextKey); 4] =
    [(Output::Source, k!("Активна панель")), (Output::Dest, k!("Інша панель")), (Output::NewTab, k!("Нова вкладка")), (Output::Collection, k!("Колекція"))];
const KINDS: [crate::i18n::TextKey; 3] = [k!("Файли й теки"), k!("Лише файли"), k!("Лише теки")];
const DATE_MODES: [crate::i18n::TextKey; 6] = [k!("Ігнорувати"), k!("Новіші за"), k!("Старіші за"), k!("Між"), k!("Рівно"), k!("За останні (днів)")];
const TIME_MODES: [crate::i18n::TextKey; 4] = [k!("Ігнорувати"), k!("Після"), k!("До"), k!("Між")];
const SIZE_MODES: [crate::i18n::TextKey; 5] = [k!("Ігнорувати"), k!("Більше за"), k!("Менше за"), k!("Між"), k!("Рівно")];
const UNITS: [(crate::i18n::TextKey, u64); 4] = [(k!("Б"), 1), (k!("КБ"), 1 << 10), (k!("МБ"), 1 << 20), (k!("ГБ"), 1 << 30)];

/// Conditions and parameters of a search (saved; without the temporary view state).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct FindState {
    pub name: String,
    pub name_regex: bool,
    pub name_any: bool,
    pub name_case: bool,
    pub no_diacritics: bool,
    pub partial: bool,
    pub text: String,
    pub text_regex: bool,
    pub text_any: bool,
    pub text_case: bool,
    pub text_utf8: bool,
    /// 0 — files and folders, 1 — files, 2 — folders.
    pub kind: u8,
    pub exts: String,
    pub date_mode: u8,
    pub date_a: String,
    pub date_b: String,
    pub days: String,
    pub time_mode: u8,
    pub time_a: String,
    pub time_b: String,
    pub size_mode: u8,
    pub size_a: String,
    pub size_b: String,
    pub unit: u8,
    pub locs: Vec<PathBuf>,
    /// “Search in” follows the active pane until the user changes the folders themselves.
    pub linked: bool,
    pub subfolders: bool,
    pub archives: bool,
    pub quiet_denied: bool,
    pub hidden: bool,
    pub exclude: Vec<String>,
    pub indexed: bool,
    pub index_query: String,
    pub output: Output,
    pub coll_name: String,
    pub clear_prev: bool,
    pub history: Vec<String>,
    /// Advanced mode: the conditions are a tree with AND/OR (as in the filter library).
    pub advanced: bool,
    pub adv: crate::filters::Node,
}

impl Default for FindState {
    fn default() -> Self {
        let today = today();
        FindState {
            name: String::new(),
            name_regex: false,
            name_any: false,
            name_case: false,
            no_diacritics: false,
            partial: true,
            text: String::new(),
            text_regex: false,
            text_any: false,
            text_case: false,
            text_utf8: false,
            kind: 0,
            exts: String::new(),
            date_mode: 0,
            date_a: today.clone(),
            date_b: today,
            days: "7".into(),
            time_mode: 0,
            time_a: "09:00".into(),
            time_b: "18:00".into(),
            size_mode: 0,
            size_a: String::new(),
            size_b: String::new(),
            unit: 2,
            locs: Vec::new(),
            linked: true,
            subfolders: true,
            archives: false,
            quiet_denied: true,
            hidden: false,
            exclude: DEFAULT_EXCLUDE.iter().map(|s| s.to_string()).collect(),
            indexed: false,
            index_query: String::new(),
            output: Output::Source,
            coll_name: crate::i18n::t("Результати пошуку").into(),
            clear_prev: true,
            history: Vec::new(),
            advanced: false,
            adv: crate::filters::Node::default(),
        }
    }
}

impl FindState {
    /// Reset the conditions (folders, exclusions, output and history stay).
    fn reset_conditions(&mut self) {
        let keep = (
            std::mem::take(&mut self.locs),
            self.linked,
            std::mem::take(&mut self.exclude),
            self.output,
            std::mem::take(&mut self.coll_name),
            std::mem::take(&mut self.history),
            self.hidden,
        );
        *self = FindState::default();
        (self.locs, self.linked, self.exclude, self.output, self.coll_name, self.history, self.hidden) = keep;
    }

    /// Search conditions from the fields of the form.
    pub fn spec(&self) -> Result<SearchSpec, String> {
        let mut roots = Vec::new();
        for l in &self.locs {
            let p = PathBuf::from(crate::win::expand_env(l.to_string_lossy().trim().trim_matches('"')));
            // (a server that does not answer yet is asked by the search itself)
            if crate::win::look(&p).is_some_and(|k| k != crate::win::Kind::Dir) {
                return Err(crate::tr!("Теку «{}» не знайдено", l.display()));
            }
            roots.push(p);
        }
        if roots.is_empty() {
            return Err(crate::i18n::t("Додайте теку в «Шукати в»").into());
        }
        let root = roots.remove(0);
        let date = |s: &str, end: bool| -> Result<std::time::SystemTime, String> {
            let v: Vec<u16> = s.trim().split(['.', '-', '/']).filter_map(|x| x.trim().parse().ok()).collect();
            let (d, m, y) = match v[..] {
                [d, m, y] => (d, m, y),
                _ => return Err(crate::tr!("Дата «{s}»: потрібно дд.мм.рррр", s)),
            };
            let y = if y < 100 { 2000 + y } else { y };
            let (h, mi, sec) = if end { (23, 59, 59) } else { (0, 0, 0) };
            crate::win::local_to_system(y, m, d, h, mi, sec).ok_or_else(|| crate::tr!("Неправильна дата «{s}»", s))
        };
        let time = |s: &str| -> Result<u16, String> {
            let (h, m) = s.trim().split_once([':', '.']).unwrap_or((s.trim(), "0"));
            match (h.trim().parse::<u16>(), m.trim().parse::<u16>()) {
                (Ok(h), Ok(m)) if h < 24 && m < 60 => Ok(h * 60 + m),
                _ => Err(crate::tr!("Час «{s}»: потрібно гг:хх", s)),
            }
        };
        let num = |s: &str| -> Result<u64, String> {
            let k = UNITS[self.unit as usize % UNITS.len()].1 as f64;
            s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| *v >= 0.0).map(|v| (v * k) as u64).ok_or_else(|| crate::i18n::t("Розмір має бути числом").to_string())
        };
        if self.advanced {
            self.adv.compile()?;
            return Ok(SearchSpec {
                root,
                more_roots: roots,
                recursive: self.subfolders,
                hidden: self.hidden,
                exclude: self.exclude.clone(),
                archives: self.archives,
                quiet_denied: self.quiet_denied,
                everything: self.indexed && crate::everything::running(),
                own_index: crate::findex::enabled(),
                index_query: if self.indexed { self.index_query.clone() } else { String::new() },
                filter: Some(Box::new(self.adv.clone())),
                ..Default::default()
            });
        }
        let mut spec = SearchSpec {
            root,
            more_roots: roots,
            recursive: self.subfolders,
            name: self.name.trim().to_string(),
            regex: self.name_regex,
            any_word: self.name_any,
            exact: !self.partial,
            match_case: self.name_case,
            no_diacritics: self.no_diacritics,
            content: self.text.clone(),
            content_regex: self.text_regex,
            content_case: self.text_case,
            content_any_word: self.text_any,
            content_utf8: self.text_utf8,
            exts: self.exts.split([';', ',', ' ']).map(|x| x.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase()).filter(|x| !x.is_empty()).collect(),
            kind: match self.kind {
                1 => Kind::Files,
                2 => Kind::Dirs,
                _ => Kind::Any,
            },
            hidden: self.hidden,
            exclude: self.exclude.clone(),
            archives: self.archives,
            quiet_denied: self.quiet_denied,
            everything: self.indexed && crate::everything::running(),
                own_index: crate::findex::enabled(),
            index_query: if self.indexed { self.index_query.clone() } else { String::new() },
            ..Default::default()
        };
        match self.date_mode {
            1 => spec.after = Some(date(&self.date_a, false)?),
            2 => spec.before = Some(date(&self.date_a, false)?),
            3 => {
                spec.after = Some(date(&self.date_a, false)?);
                spec.before = Some(date(&self.date_b, true)?);
            }
            4 => {
                spec.after = Some(date(&self.date_a, false)?);
                spec.before = Some(date(&self.date_a, true)?);
            }
            5 => spec.days = Some(self.days.trim().parse().map_err(|_| crate::i18n::t("Кількість днів має бути числом").to_string())?),
            _ => {}
        }
        match self.time_mode {
            1 => spec.time_from = Some(time(&self.time_a)?),
            2 => spec.time_to = Some(time(&self.time_a)?),
            3 => {
                spec.time_from = Some(time(&self.time_a)?);
                spec.time_to = Some(time(&self.time_b)?);
            }
            _ => {}
        }
        match self.size_mode {
            1 => spec.min_size = Some(num(&self.size_a)? + 1),
            2 => spec.max_size = Some(num(&self.size_a)?.saturating_sub(1)),
            3 => {
                spec.min_size = Some(num(&self.size_a)?);
                spec.max_size = Some(num(&self.size_b)?);
            }
            4 => {
                let v = num(&self.size_a)?;
                spec.min_size = Some(v);
                spec.max_size = Some(v);
            }
            _ => {}
        }
        if spec.regex && !spec.name.is_empty() && regex::Regex::new(&spec.name).is_err() {
            return Err(crate::i18n::t("Помилка в регулярному виразі (назва)").into());
        }
        if spec.content_regex && !spec.content.is_empty() && regex::Regex::new(&spec.content).is_err() {
            return Err(crate::i18n::t("Помилка в регулярному виразі (текст)").into());
        }
        Ok(spec)
    }

    fn remember(&mut self) {
        let n = self.name.trim().to_string();
        if !n.is_empty() {
            self.history.retain(|h| h != &n);
            self.history.insert(0, n);
            self.history.truncate(20);
        }
    }
}

fn today() -> String {
    crate::win::local_parts(std::time::SystemTime::now()).map(|[y, m, d, _, _]| format!("{d:02}.{m:02}.{y}")).unwrap_or_default()
}

/// What Teka tells the panel every frame.
pub struct FindCx {
    /// Folders of the active pane for linking “Search in” (for “This PC” — all local drives).
    pub cur: Vec<PathBuf>,
    /// The other pane's folder (for “+”).
    pub other: Option<PathBuf>,
    /// The search in the active tab: (running, state text).
    pub status: Option<(bool, String)>,
    /// The active tab has results that can be refined.
    pub can_refine: bool,
    /// Saved filters (for the advanced mode).
    pub filters: Vec<crate::filters::Filter>,
    /// Tabs of the bottom utility panel (the first one is the search).
    pub tabs: Vec<String>,
}

pub enum FindOut {
    Find(SearchSpec, Output, String, bool),
    Refine(SearchSpec, Output, String, bool),
    Stop,
    Close,
    /// The presets or the state worth saving have changed.
    Save,
    /// Add a filter to the library.
    SaveFilter(crate::filters::Filter),
    /// Open the filter library.
    OpenLibrary,
}

pub struct FindPanel {
    pub st: FindState,
    pub presets: Vec<(String, FindState)>,
    pub focus: bool,
    /// Collapsed to the header row.
    pub collapsed: bool,
    /// Tab of the bottom panel: 0 — search, 1 — log, 2 — synchronization.
    pub tab: u8,
    new_loc: String,
    new_excl: String,
    preset_name: String,
    filter_name: String,
    err: Option<String>,
}

impl FindPanel {
    pub fn new(mut st: FindState, presets: Vec<(String, FindState)>) -> Self {
        // after start-up “Search in” always follows the active pane
        st.linked = true;
        FindPanel { st, presets, focus: true, collapsed: false, tab: 0, new_loc: String::new(), new_excl: String::new(), preset_name: String::new(), filter_name: String::new(), err: None }
    }

    /// Link “Search in” to the active pane's folder again (after the list of folders was changed by hand).
    pub fn relink(&mut self) {
        self.st.linked = true;
    }

    /// Linking to the active pane: the search folder changes together with it.
    pub fn follow(&mut self, cur: &[PathBuf]) {
        if self.st.linked && !cur.is_empty() && self.st.locs != cur {
            self.st.locs = cur.to_vec();
        }
    }

    /// Draws the content of the panel; `text_focus` — whether some field has the focus (so that the keys do not go
    /// to the list).
    pub fn ui(&mut self, ui: &mut Ui, cx: &FindCx, text_focus: &mut bool) -> Option<FindOut> {
        self.follow(&cx.cur);
        let mut out = None;
        let mut enter = false;
        let pal = crate::theme::pal();
        if self.tab as usize >= cx.tabs.len().max(1) {
            self.tab = 0;
        }
        let w = ui.max_rect().width();
        // the header: tabs of the utility panel
        ui.horizontal(|ui| {
            for (i, t) in cx.tabs.iter().enumerate() {
                let on = self.tab as usize == i;
                if crate::menuicons::gtab(ui, crate::menuicons::raw(t.clone()), on, |s| RichText::new(s).strong()).clicked() && !on {
                    self.tab = i as u8;
                    self.focus = i == 0;
                    self.collapsed = false;
                }
            }
            if self.tab != 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::menuicons::gbtn(ui, k!("✕")).on_hover_text(crate::i18n::t("Закрити нижню панель")).clicked() {
                        out = Some(FindOut::Close);
                    }
                    let (ic, tip) = if self.collapsed { (k!("⌃"), crate::i18n::t("Розгорнути панель")) } else { (k!("⌄"), crate::i18n::t("Згорнути до рядка заголовка")) };
                    if crate::menuicons::gbtn(ui, ic).on_hover_text(tip).clicked() {
                        self.collapsed = !self.collapsed;
                        out = Some(FindOut::Save);
                    }
                });
                return;
            }
            ui.add_space(8.0);
            ui.menu_button(crate::i18n::t("Пресети ▾"), |ui| {
                if self.presets.is_empty() {
                    ui.label(RichText::new(crate::i18n::t("Збережених пресетів немає")).color(pal.dim));
                }
                let mut del = None;
                for (i, (n, s)) in self.presets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button(n).clicked() {
                            let (locs, linked) = (self.st.locs.clone(), self.st.linked);
                            self.st = s.clone();
                            if self.st.locs.is_empty() {
                                (self.st.locs, self.st.linked) = (locs, linked);
                            }
                            ui.close();
                        }
                        if ui.add(crate::menuicons::gbutton(ui, k!("🗑")).small()).on_hover_text(crate::i18n::t("Видалити пресет")).clicked() {
                            del = Some(i);
                        }
                    });
                }
                if let Some(i) = del {
                    self.presets.remove(i);
                    out = Some(FindOut::Save);
                }
                if w < 560.0 && ui.button(crate::i18n::t("Очистити умови пошуку")).clicked() {
                    self.st.reset_conditions();
                    self.err = None;
                    ui.close();
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let r = ui.add(TextEdit::singleline(&mut self.preset_name).desired_width(140.0).hint_text(crate::i18n::t("назва пресета")));
                    *text_focus |= r.has_focus();
                    let ok = !self.preset_name.trim().is_empty();
                    if ui.add_enabled(ok, egui::Button::new(crate::i18n::t("Зберегти"))).clicked() {
                        let n = self.preset_name.trim().to_string();
                        let mut s = self.st.clone();
                        s.history.clear();
                        self.presets.retain(|(p, _)| p != &n);
                        self.presets.push((n, s));
                        self.preset_name.clear();
                        out = Some(FindOut::Save);
                        ui.close();
                    }
                });
            });
            ui.checkbox(&mut self.st.advanced, crate::i18n::t("Розширений режим")).on_hover_text(crate::i18n::t("Довільні умови з групами І/АБО — як у бібліотеці фільтрів"));
            // in a very narrow window — in the menu of presets
            if w >= 560.0 && ui.button(crate::i18n::t("Скинути")).on_hover_text(crate::i18n::t("Очистити умови пошуку")).clicked() {
                self.st.reset_conditions();
                self.err = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::menuicons::gbtn(ui, k!("✕")).on_hover_text(crate::i18n::t("Закрити панель пошуку (Ctrl+F)")).clicked() {
                    out = Some(FindOut::Close);
                }
                let (ic, tip) = if self.collapsed { (k!("⌃"), crate::i18n::t("Розгорнути панель пошуку")) } else { (k!("⌄"), crate::i18n::t("Згорнути до рядка заголовка")) };
                if crate::menuicons::gbtn(ui, ic).on_hover_text(tip).clicked() {
                    self.collapsed = !self.collapsed;
                    out = Some(FindOut::Save);
                }
                if let Some((running, text)) = &cx.status {
                    if *running && crate::menuicons::gbtn(ui, k!("⏹ Зупинити")).clicked() {
                        out = Some(FindOut::Stop);
                    }
                    if *running {
                        ui.spinner();
                    }
                    ui.add(egui::Label::new(RichText::new(text).color(pal.dim)).truncate());
                }
            });
        });
        if self.collapsed || self.tab != 0 {
            return out;
        }
        ui.separator();
        // the row with the buttons stays in sight, whatever is above it; under the conditions there may be no room beside
        // them (a narrow window), then the places to search in come after them
        if w < 700.0 {
            let h = ui.available_height() - 40.0;
            egui::ScrollArea::both().id_salt("find-narrow").max_height(h.max(40.0)).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(w - 14.0);
                self.left(ui, cx, &mut enter, text_focus, &mut out);
                ui.separator();
                self.where_ui(ui, cx, &mut enter, text_focus);
            });
            self.send_row(ui, cx, w, enter, &mut out);
            return out;
        }
        let left_w = (w * 0.55).max(420.0).min(w - 300.0);
        ui.horizontal_top(|ui| {
            // ------------------------------------------------ left: conditions
            // a place of its own: conditions wider than the column scroll sideways and do not push the right one out
            let place = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(left_w, ui.available_height()));
            ui.allocate_rect(place, egui::Sense::hover());
            let mut col = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(egui::Layout::top_down(egui::Align::LEFT)));
            egui::ScrollArea::both().id_salt("find-left").auto_shrink([false, false]).show(&mut col, |ui| {
                ui.set_max_width(left_w - 14.0);
                self.left(ui, cx, &mut enter, text_focus, &mut out);
            });
            ui.separator();
            // ------------------------------------------------ right: where to search and where to send
            ui.vertical(|ui| {
                let (w, h) = (w - left_w - 2.0 * ui.spacing().item_spacing.x - 6.0, ui.available_height() - 34.0);
                egui::ScrollArea::vertical().id_salt("find-right").max_height(h.max(40.0)).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_max_width(w - 14.0);
                    self.where_ui(ui, cx, &mut enter, text_focus);
                });
                self.send_row(ui, cx, w, enter, &mut out);
            });
        });
        out
    }

    fn left(&mut self, ui: &mut Ui, cx: &FindCx, enter: &mut bool, tf: &mut bool, out: &mut Option<FindOut>) {
        if self.st.advanced {
            if let Some(o) = self.advanced_ui(ui, cx, tf) {
                *out = Some(o);
            }
        } else {
            self.conditions(ui, enter, tf);
        }
    }

    /// “Refine” and “Find” at the right edge of a column `w` points wide: the place is counted, not taken from the content
    /// above, which may be wider (the buttons went out of a narrow window until 0.56.1).
    fn send_row(&mut self, ui: &mut Ui, cx: &FindCx, w: f32, enter: bool, out: &mut Option<FindOut>) {
        let at = ui.cursor().min;
        ui.painter().hline(at.x..=at.x + w, at.y + 1.0, ui.visuals().widgets.noninteractive.bg_stroke);
        let r = egui::Rect::from_min_size(at + egui::vec2(0.0, 5.0), egui::vec2(w, 26.0));
        ui.allocate_rect(egui::Rect::from_min_max(at, r.max), egui::Sense::hover());
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let ui = &mut row;
        let find = ui.add(crate::app::main_button(crate::i18n::t("   Знайти   "))).on_hover_text("Enter");
        let refine = ui.add_enabled(cx.can_refine, egui::Button::new(crate::i18n::t("Уточнити"))).on_hover_text(crate::i18n::t("Шукати серед результатів в активній вкладці"));
        if let Some(e) = &self.err {
            ui.add(egui::Label::new(RichText::new(e).color(crate::theme::pal().error)).truncate());
        }
        if !(find.clicked() || enter || refine.clicked()) {
            return;
        }
        match self.st.spec() {
            Ok(s) => {
                self.err = None;
                self.st.remember();
                let (o, name, clear) = (self.st.output, self.st.coll_name.trim().to_string(), self.st.clear_prev);
                *out = Some(if find.clicked() || enter { FindOut::Find(s, o, name, clear) } else { FindOut::Refine(s, o, name, clear) });
            }
            Err(e) => self.err = Some(e),
        }
    }

    /// Advanced mode: the editor of the tree of conditions + the filter library.
    fn advanced_ui(&mut self, ui: &mut Ui, cx: &FindCx, tf: &mut bool) -> Option<FindOut> {
        let mut out = None;
        ui.horizontal(|ui| {
            ui.menu_button(crate::i18n::t("Фільтр з бібліотеки ▾"), |ui| {
                if cx.filters.is_empty() {
                    ui.label(RichText::new(crate::i18n::t("Бібліотека порожня")).color(crate::theme::pal().dim));
                }
                for f in &cx.filters {
                    if ui.button(&f.name).clicked() {
                        self.st.adv = f.root.clone();
                        self.filter_name = f.name.clone();
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(crate::i18n::t("Бібліотека фільтрів…")).clicked() {
                    out = Some(FindOut::OpenLibrary);
                    ui.close();
                }
            });
            let r = ui.add(TextEdit::singleline(&mut self.filter_name).desired_width(140.0).hint_text(crate::i18n::t("назва фільтра")));
            *tf |= r.has_focus();
            if ui.add_enabled(!self.filter_name.trim().is_empty(), egui::Button::new(crate::i18n::t("Зберегти в бібліотеку"))).clicked() {
                match self.st.adv.compile() {
                    Ok(_) => {
                        out = Some(FindOut::SaveFilter(crate::filters::Filter { name: self.filter_name.trim().to_string(), root: self.st.adv.clone(), label: 0 }));
                        self.err = None;
                    }
                    Err(e) => self.err = Some(e),
                }
            }
        });
        ui.add_space(4.0);
        crate::filters::editor(ui, &mut self.st.adv, "find");
        // the editor's fields are text fields: the keys must not go to the list
        if ui.ctx().memory(|m| m.focused()).is_some() {
            *tf = true;
        }
        out
    }

    fn conditions(&mut self, ui: &mut Ui, enter: &mut bool, tf: &mut bool) {
        let s = &mut self.st;
        let field = |ui: &mut Ui, v: &mut String, w: f32, hint: &str, enter: &mut bool, tf: &mut bool| -> egui::Response {
            let r = ui.add(TextEdit::singleline(v).desired_width(w).hint_text(hint));
            *tf |= r.has_focus();
            *enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            r
        };
        egui::Grid::new("find-cond").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
            ui.label(crate::i18n::t("Назва:"));
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let r = field(ui, &mut s.name, 260.0, crate::i18n::t("*.jpg;звіт або частина назви"), enter, tf);
                    if std::mem::take(&mut self.focus) {
                        // the previous text is selected: what is typed replaces it
                        crate::app::select_all(ui, &r, &s.name);
                        *tf = true;
                    }
                    if !s.history.is_empty() {
                        ui.menu_button("▾", |ui| {
                            for h in s.history.clone() {
                                if ui.button(&h).clicked() {
                                    s.name = h;
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button(crate::i18n::t("Очистити історію")).clicked() {
                                s.history.clear();
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text(crate::i18n::t("Попередні пошуки"));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut s.name_regex, crate::i18n::t("Рег. вираз")).on_hover_text(crate::i18n::t("Інакше — шаблони: * і ?, кілька через «;»"));
                    ui.checkbox(&mut s.name_any, crate::i18n::t("Будь-яке слово"));
                    ui.checkbox(&mut s.name_case, crate::i18n::t("Регістр"));
                    ui.checkbox(&mut s.no_diacritics, crate::i18n::t("Без діакритики")).on_hover_text(crate::i18n::t("é = e, ї = і, й = и"));
                    ui.checkbox(&mut s.partial, crate::i18n::t("Частковий збіг")).on_hover_text(crate::i18n::t("Назва містить текст (інакше — збігається повністю)"));
                });
            });
            ui.end_row();

            ui.label(crate::i18n::t("Текст:"));
            ui.vertical(|ui| {
                field(ui, &mut s.text, 260.0, crate::i18n::t("шукати всередині файлів"), enter, tf);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut s.text_regex, crate::i18n::t("Рег. вираз"));
                    ui.checkbox(&mut s.text_any, crate::i18n::t("Будь-яке слово"));
                    ui.checkbox(&mut s.text_case, crate::i18n::t("Регістр"));
                    ui.checkbox(&mut s.text_utf8, crate::i18n::t("Вважати UTF-8")).on_hover_text(crate::i18n::t("Файли без BOM читати як UTF-8, а не в кодуванні Windows"));
                });
            });
            ui.end_row();

            ui.label(crate::i18n::t("Тип:"));
            ui.horizontal(|ui| {
                combo(ui, "find-kind", &mut s.kind, &KINDS, 120.0);
                ui.label(crate::i18n::t("розширення:"));
                field(ui, &mut s.exts, 120.0, "jpg; png", enter, tf);
            });
            ui.end_row();

            ui.label(crate::i18n::t("Дата:"));
            ui.horizontal(|ui| {
                combo(ui, "find-date", &mut s.date_mode, &DATE_MODES, 120.0);
                match s.date_mode {
                    1 | 2 | 4 => {
                        field(ui, &mut s.date_a, 90.0, crate::i18n::t("дд.мм.рррр"), enter, tf);
                    }
                    3 => {
                        field(ui, &mut s.date_a, 90.0, crate::i18n::t("дд.мм.рррр"), enter, tf);
                        ui.label(crate::i18n::t("і"));
                        field(ui, &mut s.date_b, 90.0, crate::i18n::t("дд.мм.рррр"), enter, tf);
                    }
                    5 => {
                        field(ui, &mut s.days, 50.0, "7", enter, tf);
                    }
                    _ => {}
                }
            });
            ui.end_row();

            ui.label(crate::i18n::t("Час:"));
            ui.horizontal(|ui| {
                combo(ui, "find-time", &mut s.time_mode, &TIME_MODES, 120.0);
                match s.time_mode {
                    1 | 2 => {
                        field(ui, &mut s.time_a, 60.0, crate::i18n::t("гг:хх"), enter, tf);
                    }
                    3 => {
                        field(ui, &mut s.time_a, 60.0, crate::i18n::t("гг:хх"), enter, tf);
                        ui.label(crate::i18n::t("і"));
                        field(ui, &mut s.time_b, 60.0, crate::i18n::t("гг:хх"), enter, tf);
                    }
                    _ => {}
                }
            });
            ui.end_row();

            ui.label(crate::i18n::t("Розмір:"));
            ui.horizontal(|ui| {
                combo(ui, "find-size", &mut s.size_mode, &SIZE_MODES, 120.0);
                if s.size_mode > 0 {
                    field(ui, &mut s.size_a, 70.0, "", enter, tf);
                    if s.size_mode == 3 {
                        ui.label(crate::i18n::t("і"));
                        field(ui, &mut s.size_b, 70.0, "", enter, tf);
                    }
                    let names: Vec<crate::i18n::TextKey> = UNITS.iter().map(|u| u.0).collect();
                    combo(ui, "find-unit", &mut s.unit, &names, 50.0);
                }
            });
            ui.end_row();
        });
    }

    fn where_ui(&mut self, ui: &mut Ui, cx: &FindCx, enter: &mut bool, tf: &mut bool) {
        let s = &mut self.st;
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Шукати в:"));
            let link = crate::menuicons::gtab(ui, k!("🔗"), s.linked, |t| RichText::new(t)).on_hover_text(crate::i18n::t("Прив'язати до активної панелі: тека пошуку змінюється разом із нею"));
            if link.clicked() {
                s.linked = !s.linked;
                if s.linked {
                    if !cx.cur.is_empty() {
                        s.locs = cx.cur.clone();
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut del = None;
            for (i, l) in s.locs.iter().enumerate() {
                let name = l.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| l.display().to_string());
                if chip(ui, &name, &l.display().to_string()) {
                    del = Some(i);
                }
            }
            if let Some(i) = del {
                s.locs.remove(i);
                s.linked = false;
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.new_loc).desired_width(180.0).hint_text(crate::i18n::t("шлях до теки")));
            *tf |= r.has_focus();
            let typed = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.new_loc.trim().is_empty();
            if ui.button("+").on_hover_text(crate::i18n::t("Додати введену теку (порожнє поле — теку іншої панелі)")).clicked() || typed {
                let p = if self.new_loc.trim().is_empty() { cx.other.clone() } else { Some(PathBuf::from(self.new_loc.trim().trim_matches('"'))) };
                if let Some(p) = p {
                    if !s.locs.contains(&p) {
                        s.locs.push(p);
                    }
                    s.linked = false;
                }
                self.new_loc.clear();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut s.subfolders, crate::i18n::t("У підтеках"));
            ui.checkbox(&mut s.archives, crate::i18n::t("В архівах")).on_hover_text(crate::i18n::t("Шукати й усередині архівів: за назвами файлів і за текстом у них. Великі архіви 7z і RAR читаються довше."));
            ui.checkbox(&mut s.quiet_denied, crate::i18n::t("Без запитів доступу")).on_hover_text(crate::i18n::t("Мовчки пропускати теки, до яких немає доступу"));
            ui.checkbox(&mut s.hidden, crate::i18n::t("Приховані й системні"));
        });
        ui.add_space(2.0);
        ui.label(crate::i18n::t("Виключити:"));
        ui.horizontal_wrapped(|ui| {
            let mut del = None;
            for (i, x) in s.exclude.iter().enumerate() {
                if chip(ui, x, x) {
                    del = Some(i);
                }
            }
            if let Some(i) = del {
                s.exclude.remove(i);
            }
            let r = ui.add(TextEdit::singleline(&mut self.new_excl).desired_width(130.0).hint_text("node_modules\\*"));
            *tf |= r.has_focus();
            let typed = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("+").on_hover_text(crate::i18n::t("Шаблон назви або шляху відносно теки пошуку")).clicked() || typed) && !self.new_excl.trim().is_empty() {
                s.exclude.push(self.new_excl.trim().to_string());
                self.new_excl.clear();
            }
        });
        ui.add_space(2.0);
        let es = crate::everything::running();
        ui.horizontal(|ui| {
            ui.add_enabled(es, egui::Checkbox::new(&mut s.indexed, crate::i18n::t("Індексований пошук (Everything)"))).on_disabled_hover_text(
                crate::i18n::t("Запустіть програму Everything (voidtools) — «Тека» братиме назви файлів з її індексу"),
            );
            if s.indexed && es {
                let r = ui.add(TextEdit::singleline(&mut s.index_query).desired_width(140.0).hint_text(crate::i18n::t("запит Everything")));
                *tf |= r.has_focus();
                *enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
        });
        let ix = crate::findex::status();
        if ix.on {
            let n: usize = ix.vols.iter().map(|v| v.1).sum();
            let t = match &ix.scanning {
                Some((root, c)) if n == 0 => crate::tr!("Індекс «Теки» будується: {root} — {c} елементів (поки що пошук іде обходом тек)", root, c),
                Some((root, c)) => crate::tr!("Індекс «Теки»: {n} елементів; оновлюється {root} — {c}", n, root, c),
                None => crate::tr!("Індекс «Теки»: {n} елементів — пошук за назвою миттєвий", n),
            };
            ui.label(egui::RichText::new(t).small().color(crate::theme::pal().dim));
            if ix.scanning.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Показати результати в:"));
            egui::ComboBox::from_id_salt("find-out").selected_text(OUTPUTS.iter().find(|o| o.0 == s.output).map(|o| o.1.t()).unwrap_or("")).show_ui(ui, |ui| {
                for (o, n) in OUTPUTS {
                    ui.selectable_value(&mut s.output, o, n.t());
                }
            });
            if s.output == Output::Collection {
                let r = ui.add(TextEdit::singleline(&mut s.coll_name).desired_width(140.0));
                *tf |= r.has_focus();
            }
        });
        ui.checkbox(&mut s.clear_prev, crate::i18n::t("Очистити попередні результати")).on_hover_text(crate::i18n::t("Інакше результати відкриваються в новій вкладці (або додаються до колекції)"));
    }
}

/// A name with “✕” in a row that wraps: it goes to the next line when there is no room left, and a name longer than the
/// whole line is shortened. True — take it away.
fn chip(ui: &mut Ui, name: &str, hint: &str) -> bool {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let need = ui.painter().layout_no_wrap(name.to_owned(), font, egui::Color32::WHITE).size().x + 44.0;
    let line = ui.max_rect().width();
    if need > ui.available_size_before_wrap().x && ui.cursor().left() > ui.max_rect().left() + 1.0 {
        ui.end_row();
    }
    let frame = egui::Frame::new().fill(crate::theme::pal().hover).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 2));
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.scope(|ui| {
                ui.set_max_width((need.min(line) - 40.0).max(30.0));
                ui.add(egui::Label::new(name).truncate()).on_hover_text(hint);
            });
            ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати")).clicked()
        })
        .inner
    })
    .inner
}

fn combo(ui: &mut Ui, id: &str, v: &mut u8, names: &[crate::i18n::TextKey], w: f32) {
    let i = (*v as usize).min(names.len() - 1);
    egui::ComboBox::from_id_salt(id).width(w).selected_text(names[i].t()).show_ui(ui, |ui| {
        for (k, n) in names.iter().enumerate() {
            ui.selectable_value(v, k as u8, n.t());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_to_spec() {
        let dir = std::env::temp_dir();
        let mut s = FindState { locs: vec![dir.clone()], name: " *.jpg ".into(), exts: "*.JPG; .png".into(), ..Default::default() };
        s.date_mode = 3;
        s.date_a = "01.02.2025".into();
        s.date_b = "03.02.2025".into();
        s.time_mode = 3;
        s.time_a = "22:30".into();
        s.time_b = "6:00".into();
        s.size_mode = 3;
        s.size_a = "1".into();
        s.size_b = "1,5".into();
        let spec = s.spec().unwrap();
        assert_eq!(spec.root, dir);
        assert_eq!(spec.name, "*.jpg");
        assert_eq!(spec.exts, vec!["jpg", "png"]);
        assert_eq!((spec.time_from, spec.time_to), (Some(22 * 60 + 30), Some(360)));
        assert_eq!((spec.min_size, spec.max_size), (Some(1 << 20), Some(3 << 19)));
        let d = spec.before.unwrap().duration_since(spec.after.unwrap()).unwrap().as_secs();
        assert_eq!(d, 3 * 86_400 - 1);
        assert_eq!(spec.exclude.len(), 2);
        s.date_a = "32.13.2025".into();
        assert!(s.spec().is_err());
        s.date_mode = 0;
        s.locs.clear();
        assert!(s.spec().is_err());
        // resetting the conditions does not touch the folders and history
        s.locs = vec![dir.clone()];
        s.remember();
        s.reset_conditions();
        assert_eq!(s.locs, vec![dir]);
        assert_eq!(s.history, vec!["*.jpg"]);
        assert!(s.name.is_empty());
    }

    #[test]
    fn follows_active_pane_until_edited() {
        let mut p = FindPanel::new(FindState::default(), Vec::new());
        p.follow(&[PathBuf::from("C:\\")]);
        assert_eq!(p.st.locs, vec![PathBuf::from("C:\\")]);
        p.follow(&[PathBuf::from("D:\\")]);
        assert_eq!(p.st.locs, vec![PathBuf::from("D:\\")]);
        p.st.linked = false;
        p.follow(&[PathBuf::from("E:\\")]);
        assert_eq!(p.st.locs, vec![PathBuf::from("D:\\")]);
    }
}
