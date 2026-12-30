//! Library of saved filters: a filter is a tree of conditions with AND/OR groups (and negation). The conditions are
//! name, extension, path, text in the file, size, dates, attributes, type, label, Windows properties. Filters are
//! stored in `teka.json` under their names and are used in the “advanced mode” of the search panel (and further — in
//! copying, selecting and synchronization).

use std::path::Path;
use std::time::SystemTime;

use eframe::egui::{self, RichText, TextEdit, Ui};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::pane::wild_match;

/// What a condition checks.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Field {
    #[default]
    Name,
    Ext,
    Path,
    /// Text inside the file.
    Content,
    Size,
    Modified,
    Created,
    Attr,
    Kind,
    Label,
    /// A Windows property: the number in `columns::PROPS`.
    Prop(u16),
    /// Status icon (`tools::STATUSES`).
    Status,
}

/// How it checks.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Op {
    /// Patterns separated by “;” (`*.jpg;report*`); without * and ? — a part of the name.
    #[default]
    Match,
    NotMatch,
    Equals,
    Regex,
    Gt,
    Lt,
    Between,
    /// Changed within the last N days / earlier than N days ago.
    NewerDays,
    OlderDays,
    After,
    Before,
    Has,
    HasNot,
    IsFile,
    IsDir,
    LabelIs,
    NoLabel,
    AnyLabel,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Cond {
    pub field: Field,
    pub op: Op,
    pub a: String,
    pub b: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Node {
    Cond(Cond),
    /// A group: `any` — any condition is enough (OR), otherwise all of them (AND); `not` — negation of the group.
    Group { any: bool, not: bool, items: Vec<Node> },
}

impl Default for Node {
    fn default() -> Self {
        Node::Group { any: false, not: false, items: vec![Node::Cond(Cond::default())] }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Filter {
    pub name: String,
    pub root: Node,
    /// The label that matching files get (0 — do not label).
    pub label: u8,
}

/// Fields for the menu (without Windows properties).
const FIELDS: [(Field, crate::i18n::TextKey); 11] = [
    (Field::Name, k!("Назва")),
    (Field::Ext, k!("Розширення")),
    (Field::Path, k!("Шлях")),
    (Field::Content, k!("Текст у файлі")),
    (Field::Size, k!("Розмір")),
    (Field::Modified, k!("Змінено")),
    (Field::Created, k!("Створено")),
    (Field::Attr, k!("Атрибути")),
    (Field::Kind, k!("Тип (файл/тека)")),
    (Field::Label, k!("Мітка")),
    (Field::Status, k!("Значок стану")),
];

const ATTRS: [(u32, crate::i18n::TextKey); 6] = [(0x2, k!("Прихований")), (0x1, k!("Лише читання")), (0x4, k!("Системний")), (0x20, k!("Архівний")), (0x800, k!("Стиснений")), (0x4000, k!("Зашифрований"))];

fn field_name(f: Field) -> String {
    match f {
        Field::Prop(i) => crate::columns::prop_title(i as usize).to_string(),
        f => FIELDS.iter().find(|x| x.0 == f).map_or(String::new(), |x| x.1.t().to_string()),
    }
}

/// Operators allowed for a field.
fn ops_for(f: Field) -> &'static [(Op, crate::i18n::TextKey)] {
    match f {
        Field::Name | Field::Ext | Field::Path => const { &[(Op::Match, k!("відповідає")), (Op::NotMatch, k!("не відповідає")), (Op::Equals, k!("дорівнює")), (Op::Regex, k!("рег. вираз"))] },
        Field::Content => const { &[(Op::Match, k!("містить")), (Op::NotMatch, k!("не містить")), (Op::Regex, k!("рег. вираз"))] },
        Field::Size => const { &[(Op::Gt, k!("більше за")), (Op::Lt, k!("менше за")), (Op::Between, k!("між")), (Op::Equals, k!("дорівнює"))] },
        Field::Modified | Field::Created => const { &[(Op::NewerDays, k!("за останні (днів)")), (Op::OlderDays, k!("давніше ніж (днів)")), (Op::After, k!("після")), (Op::Before, k!("до")), (Op::Between, k!("між"))] },
        Field::Attr => const { &[(Op::Has, k!("має")), (Op::HasNot, k!("не має"))] },
        Field::Kind => const { &[(Op::IsFile, k!("файл")), (Op::IsDir, k!("тека"))] },
        Field::Label => const { &[(Op::LabelIs, k!("є мітка")), (Op::AnyLabel, k!("будь-яка мітка")), (Op::NoLabel, k!("без мітки"))] },
        Field::Status => const { &[(Op::LabelIs, k!("є значок")), (Op::AnyLabel, k!("будь-який значок")), (Op::NoLabel, k!("без значка"))] },
        Field::Prop(_) => const { &[(Op::Match, k!("відповідає")), (Op::NotMatch, k!("не відповідає")), (Op::Gt, k!("більше за")), (Op::Lt, k!("менше за")), (Op::Regex, k!("рег. вираз"))] },
    }
}

/// The item being checked.
pub struct Item<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub attrs: u32,
    pub label: u8,
    /// Status icon (0 — none).
    pub status: u8,
    /// An item inside an archive: text and properties are not available.
    pub virt: bool,
    /// The text of an item inside an archive, when it has been read.
    pub text: Option<&'a str>,
}

impl<'a> Item<'a> {
    /// An item from the metadata of a file on disk.
    pub fn from_md(path: &'a Path, name: &'a str, md: &std::fs::Metadata, label: u8, status: u8) -> Self {
        use std::os::windows::fs::MetadataExt;
        let attrs = md.file_attributes();
        Item {
            path,
            name,
            is_dir: attrs & 0x10 != 0,
            size: md.len(),
            modified: md.modified().ok(),
            created: md.created().ok(),
            attrs,
            label,
            status,
            virt: false,
            text: None,
        }
    }

    pub fn from_entry(e: &'a crate::model::Entry, virt: bool) -> Self {
        Item { path: &e.path, name: &e.name, is_dir: e.is_dir, size: e.size, modified: e.modified, created: e.created, attrs: e.attrs, label: e.label, status: e.status, virt, text: None }
    }
}

/// A size with units: “10”, “10 КБ”, “1,5 МБ”, “2 GB”.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase().replace(',', ".");
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (n, u) = s.split_at(split);
    let n: f64 = n.trim().parse().ok()?;
    let k: u64 = match u.trim() {
        "" | "б" | "b" => 1,
        "кб" | "k" | "kb" | "к" => 1 << 10,
        "мб" | "m" | "mb" | "м" => 1 << 20,
        "гб" | "g" | "gb" | "г" => 1 << 30,
        "тб" | "t" | "tb" => 1 << 40,
        _ => return None,
    };
    Some((n * k as f64) as u64)
}

/// A date “dd.mm.yyyy” (the end of the day if `end`).
fn parse_date(s: &str, end: bool) -> Option<SystemTime> {
    let v: Vec<u16> = s.trim().split(['.', '-', '/']).filter_map(|x| x.trim().parse().ok()).collect();
    let [d, m, y] = v[..] else { return None };
    let y = if y < 100 { 2000 + y } else { y };
    let (h, mi, sec) = if end { (23, 59, 59) } else { (0, 0, 0) };
    crate::win::local_to_system(y, m, d, h, mi, sec)
}

/// A prepared condition (parsed numbers, dates, regular expressions).
pub enum Test {
    Pats { pats: Vec<String>, neg: bool },
    Eq(String),
    Re { re: Regex, neg: bool },
    Range(Option<f64>, Option<f64>),
    Time(Option<SystemTime>, Option<SystemTime>),
    Attr { mask: u32, has: bool },
    Kind(bool),
    Label(Option<u8>, bool),
    Status(Option<u8>, bool),
}

pub enum Compiled {
    Leaf(Field, Test),
    Group { any: bool, not: bool, items: Vec<Compiled> },
}

fn compile_cond(c: &Cond) -> Result<Test, String> {
    let fname = field_name(c.field);
    let num = |s: &str| -> Result<f64, String> {
        if c.field == Field::Size {
            parse_size(s).map(|v| v as f64).ok_or_else(|| crate::tr!("{fname}: «{s}» — потрібно число з одиницею (10 МБ)", fname, s))
        } else {
            s.trim().replace(',', ".").parse().map_err(|_| crate::tr!("{fname}: «{s}» — потрібно число", fname, s))
        }
    };
    let days = |s: &str| -> Result<SystemTime, String> {
        let d: u32 = s.trim().parse().map_err(|_| crate::tr!("{fname}: кількість днів має бути числом", fname))?;
        Ok(crate::model::days_ago(d.into()))
    };
    let date = |s: &str, end: bool| parse_date(s, end).ok_or_else(|| crate::tr!("{fname}: «{s}» — потрібно дд.мм.рррр", fname, s));
    Ok(match c.op {
        Op::Match | Op::NotMatch => {
            let pats = c.a.split(';').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
            Test::Pats { pats, neg: c.op == Op::NotMatch }
        }
        Op::Equals if c.field == Field::Size => {
            let v = num(&c.a)?;
            Test::Range(Some(v), Some(v))
        }
        Op::Equals => Test::Eq(c.a.trim().to_lowercase()),
        Op::Regex => Test::Re { re: Regex::new(&format!("(?i){}", c.a)).map_err(|_| crate::tr!("{fname}: помилка в регулярному виразі", fname))?, neg: false },
        Op::Gt => Test::Range(Some(num(&c.a)? + 0.5), None),
        Op::Lt => Test::Range(None, Some(num(&c.a)? - 0.5)),
        Op::Between if matches!(c.field, Field::Modified | Field::Created) => Test::Time(Some(date(&c.a, false)?), Some(date(&c.b, true)?)),
        Op::Between => Test::Range(Some(num(&c.a)?), Some(num(&c.b)?)),
        Op::NewerDays => Test::Time(Some(days(&c.a)?), None),
        Op::OlderDays => Test::Time(None, Some(days(&c.a)?)),
        Op::After => Test::Time(Some(date(&c.a, false)?), None),
        Op::Before => Test::Time(None, Some(date(&c.a, true)?)),
        Op::Has | Op::HasNot => {
            let mask = ATTRS.iter().find(|x| x.1.id() == c.a).map(|x| x.0).ok_or_else(|| crate::tr!("{fname}: виберіть атрибут", fname))?;
            Test::Attr { mask, has: c.op == Op::Has }
        }
        Op::IsFile => Test::Kind(false),
        Op::IsDir => Test::Kind(true),
        Op::LabelIs if c.field == Field::Status => {
            let i = crate::tools::STATUSES.iter().position(|x| x.1.id() == c.a).ok_or_else(|| crate::tr!("{fname}: виберіть значок", fname))?;
            Test::Status(Some(i as u8 + 1), true)
        }
        Op::AnyLabel if c.field == Field::Status => Test::Status(None, true),
        Op::NoLabel if c.field == Field::Status => Test::Status(None, false),
        Op::LabelIs => {
            let l = crate::tools::label_by_name(&c.a).ok_or_else(|| crate::tr!("{fname}: виберіть мітку", fname))?;
            Test::Label(Some(l as u8 + 1), true)
        }
        Op::AnyLabel => Test::Label(None, true),
        Op::NoLabel => Test::Label(None, false),
    })
}

impl Node {
    pub fn compile(&self) -> Result<Compiled, String> {
        Ok(match self {
            Node::Cond(c) => Compiled::Leaf(c.field, compile_cond(c)?),
            Node::Group { any, not, items } => Compiled::Group { any: *any, not: *not, items: items.iter().map(Node::compile).collect::<Result<_, _>>()? },
        })
    }

    /// Whether a condition needs the file itself, not only what the list of the folder says.
    pub fn reads_files(&self) -> bool {
        match self {
            Node::Cond(c) => matches!(c.field, Field::Content | Field::Prop(_)),
            Node::Group { items, .. } => items.iter().any(Node::reads_files),
        }
    }

    /// Whether Windows properties are needed (then the search thread needs COM).
    pub fn uses_props(&self) -> bool {
        match self {
            Node::Cond(c) => matches!(c.field, Field::Prop(_)),
            Node::Group { items, .. } => items.iter().any(Node::uses_props),
        }
    }

    /// A short description for the title of the results tab.
    pub fn describe(&self) -> String {
        match self {
            Node::Cond(c) => {
                let op = ops_for(c.field).iter().find(|o| o.0 == c.op).map_or("", |o| o.1.t());
                let v = match c.field {
                    _ if c.op == Op::Between => format!("{}…{}", c.a, c.b),
                    // chosen from a list: kept as the Ukrainian name, shown translated
                    Field::Attr | Field::Label | Field::Status => crate::i18n::saved(&c.a).to_string(),
                    _ => c.a.clone(),
                };
                format!("{} {op} {v}", field_name(c.field)).trim().to_string()
            }
            Node::Group { any, not, items } => {
                let inner: Vec<String> = items.iter().map(Node::describe).collect();
                let s = inner.join(if *any { crate::i18n::t(" АБО ") } else { crate::i18n::t(" І ") });
                let s = if items.len() > 1 { format!("({s})") } else { s };
                if *not {
                    crate::tr!("НЕ {s}", s)
                } else {
                    s
                }
            }
        }
    }
}

impl Compiled {
    /// `matches` for an item of an archive before its text is read; `None` — the text decides.
    pub fn without_text(&self, it: &Item) -> Option<bool> {
        match self {
            Compiled::Leaf(Field::Content, _) if !it.is_dir => None,
            Compiled::Group { any, not, items } if !items.is_empty() => {
                let all: Vec<Option<bool>> = items.iter().map(|c| c.without_text(it)).collect();
                // one “yes” is enough for OR, one “no” for AND, whatever the text says
                let r = if all.contains(&Some(*any)) {
                    Some(*any)
                } else if all.contains(&None) {
                    None
                } else {
                    Some(!*any)
                };
                r.map(|r| r != *not)
            }
            _ => Some(self.matches(it)),
        }
    }

    pub fn matches(&self, it: &Item) -> bool {
        match self {
            Compiled::Group { any, not, items } => {
                let r = if items.is_empty() {
                    true
                } else if *any {
                    items.iter().any(|c| c.matches(it))
                } else {
                    items.iter().all(|c| c.matches(it))
                };
                r != *not
            }
            Compiled::Leaf(f, t) => leaf(*f, t, it),
        }
    }
}

fn leaf(f: Field, t: &Test, it: &Item) -> bool {
    // text value of the field
    let text = |f: Field| -> Option<(String, Option<f64>)> {
        match f {
            Field::Name => Some((it.name.to_lowercase(), None)),
            Field::Ext => Some((if it.is_dir { String::new() } else { Path::new(it.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() }, None)),
            Field::Path => Some((it.path.to_string_lossy().to_lowercase(), None)),
            Field::Content => {
                if let Some(t) = it.text {
                    return Some((t.to_lowercase(), None));
                }
                if it.is_dir || it.virt {
                    return None;
                }
                crate::search::read_both(it.path).map(|s| (s.to_lowercase(), None))
            }
            Field::Prop(i) => {
                if it.virt {
                    return None;
                }
                let name = crate::columns::PROPS.get(i as usize)?.0;
                crate::win::props_by_name(it.path, &[name]).into_iter().next().flatten().map(|(s, n)| (s.to_lowercase(), n))
            }
            _ => None,
        }
    };
    match t {
        Test::Pats { pats, neg } => {
            let Some((s, _)) = text(f) else { return *neg };
            let hit = pats.is_empty()
                || pats.iter().any(|p| match f {
                    Field::Content => s.contains(p.as_str()),
                    _ if p.contains(['*', '?']) => wild_match(&s, p),
                    _ => s.contains(p.as_str()),
                });
            hit != *neg
        }
        Test::Eq(v) => text(f).is_some_and(|(s, _)| s == *v),
        Test::Re { re, neg } => text(f).is_some_and(|(s, _)| re.is_match(&s)) != *neg,
        Test::Range(lo, hi) => {
            let v = match f {
                Field::Size => {
                    if it.is_dir || it.attrs & crate::model::ATTR_UNKNOWN != 0 {
                        return false;
                    }
                    Some(it.size as f64)
                }
                _ => text(f).and_then(|(s, n)| n.or_else(|| s.trim().replace(',', ".").split_whitespace().next()?.parse().ok())),
            };
            let Some(v) = v else { return false };
            lo.is_none_or(|l| v >= l) && hi.is_none_or(|h| v <= h)
        }
        Test::Time(from, to) => {
            let t = if f == Field::Created { it.created } else { it.modified };
            let Some(t) = t else { return false };
            from.is_none_or(|a| t >= a) && to.is_none_or(|b| t <= b)
        }
        Test::Attr { mask, has } => (it.attrs & mask != 0) == *has,
        Test::Kind(dir) => it.is_dir == *dir,
        Test::Label(l, has) => match l {
            Some(l) => it.label == *l,
            None => (it.label != 0) == *has,
        },
        Test::Status(l, has) => match l {
            Some(l) => it.status == *l,
            None => (it.status != 0) == *has,
        },
    }
}

// ---------------------------------------------------------------- editor

/// Editor of the tree of conditions. Returns true if something changed.
pub fn editor(ui: &mut Ui, node: &mut Node, id: &str) -> bool {
    let mut changed = false;
    group_ui(ui, node, id, 0, &mut changed);
    changed
}

fn group_ui(ui: &mut Ui, node: &mut Node, id: &str, depth: usize, changed: &mut bool) -> bool {
    let Node::Group { any, not, items } = node else { return false };
    let mut remove_me = false;
    let pal = crate::theme::pal();
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0_f32, if depth == 0 { egui::Color32::TRANSPARENT } else { pal.line }))
        .corner_radius(4.0)
        .inner_margin(if depth == 0 { 0 } else { 6 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut mode = *any as usize;
                egui::ComboBox::from_id_salt((id, "mode", depth, items.len()))
                    .selected_text(if *any { crate::i18n::t("Будь-яка умова (АБО)") } else { crate::i18n::t("Усі умови (І)") })
                    .show_ui(ui, |ui| {
                        *changed |= ui.selectable_value(&mut mode, 0, crate::i18n::t("Усі умови (І)")).changed();
                        *changed |= ui.selectable_value(&mut mode, 1, crate::i18n::t("Будь-яка умова (АБО)")).changed();
                    });
                *any = mode == 1;
                *changed |= ui.checkbox(not, crate::i18n::t("НЕ")).on_hover_text(crate::i18n::t("Заперечити всю групу")).changed();
                if depth > 0 && ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати групу")).clicked() {
                    remove_me = true;
                }
            });
            let mut del = None;
            for (k, it) in items.iter_mut().enumerate() {
                ui.push_id(k, |ui| match it {
                    Node::Cond(c) => {
                        if cond_ui(ui, c, changed) {
                            del = Some(k);
                        }
                    }
                    g => {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                if group_ui(ui, g, id, depth + 1, changed) {
                                    del = Some(k);
                                }
                            });
                        });
                    }
                });
            }
            if let Some(k) = del {
                items.remove(k);
                *changed = true;
            }
            ui.horizontal(|ui| {
                if ui.small_button(crate::i18n::t("+ умова")).clicked() {
                    items.push(Node::Cond(Cond::default()));
                    *changed = true;
                }
                if depth < 3 && ui.small_button(crate::i18n::t("+ група")).on_hover_text(crate::i18n::t("Вкладена група зі своїм І/АБО")).clicked() {
                    items.push(Node::Group { any: !*any, not: false, items: vec![Node::Cond(Cond::default())] });
                    *changed = true;
                }
            });
        });
    remove_me
}

/// A row of a condition; true — remove it.
fn cond_ui(ui: &mut Ui, c: &mut Cond, changed: &mut bool) -> bool {
    let mut del = false;
    ui.horizontal(|ui| {
        // field
        egui::ComboBox::from_id_salt("field").width(120.0).selected_text(field_name(c.field)).show_ui(ui, |ui| {
            for (f, n) in FIELDS {
                if ui.selectable_label(c.field == f, n.t()).clicked() && c.field != f {
                    c.field = f;
                    c.op = ops_for(f)[0].0;
                    c.a.clear();
                    c.b.clear();
                    *changed = true;
                }
            }
            ui.separator();
            ui.menu_button(crate::i18n::t("Властивість Windows ▸"), |ui| {
                for (ci, cat) in crate::columns::CATS.iter().enumerate().skip(5).filter(|(ci, _)| *ci != crate::columns::CAT_CUSTOM) {
                    ui.menu_button(cat.t(), |ui| {
                        for i in crate::columns::props_of(ci) {
                            if ui.button(crate::columns::prop_title(i)).clicked() {
                                c.field = Field::Prop(i as u16);
                                c.op = Op::Match;
                                *changed = true;
                                ui.close();
                            }
                        }
                    });
                }
                ui.menu_button(crate::i18n::t("Загальні"), |ui| {
                    for i in crate::columns::props_of(3) {
                        if ui.button(crate::columns::prop_title(i)).clicked() {
                            c.field = Field::Prop(i as u16);
                            c.op = Op::Match;
                            *changed = true;
                            ui.close();
                        }
                    }
                });
            });
        });
        // operator
        let ops = ops_for(c.field);
        if !ops.iter().any(|o| o.0 == c.op) {
            c.op = ops[0].0;
        }
        let cur = ops.iter().find(|o| o.0 == c.op).map_or("", |o| o.1.t());
        egui::ComboBox::from_id_salt("op").width(130.0).selected_text(cur).show_ui(ui, |ui| {
            for (o, n) in ops {
                *changed |= ui.selectable_value(&mut c.op, *o, n.t()).changed();
            }
        });
        // value
        let mut edit = |ui: &mut Ui, v: &mut String, w: f32, hint: &str| {
            *changed |= ui.add(TextEdit::singleline(v).desired_width(w).hint_text(hint)).changed();
        };
        let date_field = matches!(c.field, Field::Modified | Field::Created);
        match c.op {
            Op::IsFile | Op::IsDir | Op::AnyLabel | Op::NoLabel => {}
            Op::Has | Op::HasNot => {
                egui::ComboBox::from_id_salt("attr").selected_text(if c.a.is_empty() { crate::i18n::t("виберіть…") } else { crate::i18n::saved(c.a.as_str()) }).show_ui(ui, |ui| {
                    for (_, n) in ATTRS {
                        if ui.selectable_label(c.a == n.id(), n.t()).clicked() {
                            c.a = n.id().to_string();
                            *changed = true;
                        }
                    }
                });
            }
            Op::LabelIs if c.field == Field::Status => {
                egui::ComboBox::from_id_salt("status").selected_text(if c.a.is_empty() { crate::i18n::t("виберіть…") } else { crate::i18n::saved(c.a.as_str()) }).show_ui(ui, |ui| {
                    for (i, (g, n)) in crate::tools::STATUSES.into_iter().enumerate() {
                        let on = c.a == n.id();
                        let b = match crate::menuicons::icon(ui.ctx(), g, crate::tools::STATUS_TONES[i]) {
                            Some(t) => egui::Button::image_and_text(egui::Image::new(egui::load::SizedTexture::new(t, egui::vec2(14.0, 14.0))), n.t()),
                            None => egui::Button::new(n.t()),
                        };
                        if ui.add(b.selected(on).frame_when_inactive(on)).clicked() {
                            c.a = n.id().to_string();
                            *changed = true;
                        }
                    }
                });
            }
            Op::LabelIs => {
                egui::ComboBox::from_id_salt("label").selected_text(if c.a.is_empty() { crate::i18n::t("виберіть…") } else { crate::i18n::saved(c.a.as_str()) }).show_ui(ui, |ui| {
                    for (n, col) in crate::tools::labels() {
                        if ui.selectable_label(c.a == n, RichText::new(format!("● {}", crate::i18n::saved(n))).color(crate::theme::readable(col))).clicked() {
                            c.a = n.to_string();
                            *changed = true;
                        }
                    }
                });
            }
            Op::Between => {
                let h = if date_field { crate::i18n::t("дд.мм.рррр") } else if c.field == Field::Size { crate::i18n::t("10 МБ") } else { "" };
                edit(ui, &mut c.a, 90.0, h);
                ui.label(crate::i18n::t("і"));
                edit(ui, &mut c.b, 90.0, h);
            }
            Op::NewerDays | Op::OlderDays => edit(ui, &mut c.a, 50.0, "7"),
            Op::After | Op::Before => edit(ui, &mut c.a, 90.0, crate::i18n::t("дд.мм.рррр")),
            _ if c.field == Field::Size => edit(ui, &mut c.a, 90.0, crate::i18n::t("10 МБ")),
            _ => edit(ui, &mut c.a, 180.0, if matches!(c.op, Op::Regex) { crate::i18n::t("^звіт.*") } else { "*.jpg;*.png" }),
        }
        if ui.small_button("✕").on_hover_text(crate::i18n::t("Прибрати умову")).clicked() {
            del = true;
        }
    });
    del
}

// ---------------------------------------------------------------- library window

/// The “Filter library” window: the list of saved filters and the editor of the selected one.
pub struct FilterWin {
    pub list: Vec<Filter>,
    sel: usize,
    err: Option<String>,
}

pub enum FilterOut {
    /// Save the list (OK / Apply).
    Save(Vec<Filter>, bool),
    Close,
}

impl FilterWin {
    pub fn new(list: Vec<Filter>) -> Self {
        FilterWin { list, sel: 0, err: None }
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<FilterOut> {
        let mut out = None;
        let mut open = true;
        egui::Window::new(crate::i18n::t("Бібліотека фільтрів")).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| { crate::app::wide(ui, 760.0, |ui| {
            crate::app::dialog_style(ui);
            crate::app::dialog_modal(ui);
            // fixed height of the working part: otherwise the vertical separator stretches the window and hides the
            // buttons
            ui.allocate_ui_with_layout(egui::vec2(760.0, 380.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.set_min_size(egui::vec2(760.0, 380.0));
                ui.vertical(|ui| {
                    ui.set_width(250.0);
                    egui::ScrollArea::vertical().id_salt("flist").max_height(330.0).show(ui, |ui| {
                        for (i, f) in self.list.iter().enumerate() {
                            if ui.selectable_label(self.sel == i, if f.name.is_empty() { crate::i18n::t("(без назви)") } else { f.name.as_str() }).clicked() {
                                self.sel = i;
                            }
                        }
                        if self.list.is_empty() {
                            ui.label(RichText::new(crate::i18n::t("Фільтрів ще немає")).color(crate::theme::pal().dim));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(crate::i18n::t("+ Новий")).clicked() {
                            self.list.push(Filter { name: crate::tr!("Фільтр {}", self.list.len() + 1), root: Node::default(), label: 0 });
                            self.sel = self.list.len() - 1;
                        }
                        if ui.add_enabled(!self.list.is_empty(), egui::Button::new(crate::i18n::t("Копія"))).clicked() {
                            let mut f = self.list[self.sel].clone();
                            f.name = crate::tr!("{} (копія)", f.name);
                            self.list.push(f);
                            self.sel = self.list.len() - 1;
                        }
                        if ui.add_enabled(!self.list.is_empty(), egui::Button::new(crate::i18n::t("Видалити"))).clicked() {
                            self.list.remove(self.sel);
                            self.sel = self.sel.saturating_sub(1);
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    if let Some(f) = self.list.get_mut(self.sel) {
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("Назва:"));
                            ui.add(TextEdit::singleline(&mut f.name).desired_width(260.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::t("Мітити файли, що підходять:"));
                            let cur = if f.label == 0 { crate::i18n::t("ні").to_string() } else { crate::i18n::saved(crate::tools::label_name(f.label)).to_string() };
                            egui::ComboBox::from_id_salt("flabel").selected_text(cur).show_ui(ui, |ui| {
                                ui.selectable_value(&mut f.label, 0, crate::i18n::t("ні"));
                                for (k, (n, c)) in crate::tools::labels().iter().enumerate() {
                                    ui.selectable_value(&mut f.label, k as u8 + 1, RichText::new(format!("● {}", crate::i18n::saved(n))).color(crate::theme::readable(*c)));
                                }
                            });
                        })
                        .response
                        .on_hover_text(crate::i18n::t("Мітка показується автоматично, файл не змінюється. Умови з текстом у файлі чи властивостями Windows сповільнюють відкриття тек."));
                        egui::ScrollArea::vertical().id_salt("fedit").max_height(300.0).auto_shrink([false, false]).show(ui, |ui| {
                            editor(ui, &mut f.root, "lib");
                        });
                        ui.label(RichText::new(f.root.describe()).small().color(crate::theme::pal().dim));
                    }
                });
            });
            if let Some(e) = &self.err {
                ui.colored_label(crate::theme::pal().error, e);
            }
            ui.separator();
            let check = |list: &[Filter]| -> Result<(), String> {
                for f in list {
                    f.root.compile().map_err(|e| crate::tr!("«{}»: {}", f.name, e))?;
                }
                Ok(())
            };
            let mut apply = false;
            let row = crate::app::dialog_buttons(ui, Some(("OK", true)), crate::i18n::t("Скасувати"), |ui| apply = ui.button(crate::i18n::t("Застосувати")).clicked());
            match row {
                Some(false) => out = Some(FilterOut::Close),
                None if !apply => {}
                _ if self.list.iter().any(|f| blank(&f.root)) => {
                    let name = self.list.iter().find(|f| blank(&f.root)).map(|f| f.name.clone()).unwrap_or_default();
                    self.err = Some(crate::tr!("У фільтрі «{}» є порожня умова: вкажіть, що шукати", name));
                }
                _ => match check(&self.list) {
                    Ok(()) => {
                        self.err = None;
                        out = Some(FilterOut::Save(self.list.clone(), !apply));
                    }
                    Err(e) => self.err = Some(e),
                },
            }
}) });
        if !open || crate::app::esc_closes(ctx) {
            out = Some(FilterOut::Close);
        }
        out
    }
}

/// A condition on a text without the text: it fits everything, and “select by the filter” selected all.
fn blank(n: &Node) -> bool {
    match n {
        Node::Cond(c) => matches!(c.field, Field::Name | Field::Path | Field::Content | Field::Prop(_)) && !matches!(c.op, Op::Equals) && c.a.trim().is_empty(),
        Node::Group { items, .. } => items.iter().any(blank),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item<'a>(path: &'a Path, name: &'a str, size: u64, days_ago: u64, attrs: u32, is_dir: bool) -> Item<'a> {
        Item {
            path,
            name,
            is_dir,
            size,
            modified: Some(crate::model::days_ago(days_ago as f64)),
            created: None,
            attrs,
            label: 0,
            status: 0,
            virt: false,
            text: None,
        }
    }

    fn cond(field: Field, op: Op, a: &str) -> Node {
        Node::Cond(Cond { field, op, a: a.into(), b: String::new() })
    }

    #[test]
    fn status_condition() {
        let p = Path::new("C:\\x\\a.txt");
        let mut a = item(p, "a.txt", 1, 1, 0, false);
        let b = item(p, "b.txt", 1, 1, 0, false);
        a.status = 3; // “Done”
        let c = cond(Field::Status, Op::LabelIs, "Готово").compile().unwrap();
        assert!(c.matches(&a) && !c.matches(&b));
        let c = cond(Field::Status, Op::AnyLabel, "").compile().unwrap();
        assert!(c.matches(&a) && !c.matches(&b));
        let c = cond(Field::Status, Op::NoLabel, "").compile().unwrap();
        assert!(!c.matches(&a) && c.matches(&b));
        assert!(cond(Field::Status, Op::LabelIs, "").compile().is_err());
        // a label is not confused with an icon
        let c = cond(Field::Label, Op::AnyLabel, "").compile().unwrap();
        assert!(!c.matches(&a));
    }

    #[test]
    fn and_or_not() {
        let p = Path::new("C:\\x\\Звіт 2024.docx");
        let big_old = item(p, "Звіт 2024.docx", 5 << 20, 40, 0x20, false);
        let small_new = item(p, "фото.jpg", 10 << 10, 1, 0x2, false);
        let dir = item(p, "Тека", 0, 1, 0x10, true);
        // (name *.jpg OR size > 1 MB) AND NOT hidden
        let root = Node::Group {
            any: false,
            not: false,
            items: vec![
                Node::Group { any: true, not: false, items: vec![cond(Field::Name, Op::Match, "*.jpg"), cond(Field::Size, Op::Gt, "1 МБ")] },
                cond(Field::Attr, Op::HasNot, "Прихований"),
            ],
        };
        let c = root.compile().unwrap();
        assert!(c.matches(&big_old));
        assert!(!c.matches(&small_new)); // hidden
        assert!(!c.matches(&dir));
        // dates and type
        let c = Node::Group { any: false, not: false, items: vec![cond(Field::Modified, Op::OlderDays, "30"), cond(Field::Kind, Op::IsFile, "")] }.compile().unwrap();
        assert!(c.matches(&big_old) && !c.matches(&small_new));
        // negation of a group and a regular expression
        let c = Node::Group { any: false, not: true, items: vec![cond(Field::Name, Op::Regex, r"^звіт \d+")] }.compile().unwrap();
        assert!(!c.matches(&big_old) && c.matches(&small_new));
        // extension “equals”, size “between”
        let mut between = Cond { field: Field::Size, op: Op::Between, a: "1 КБ".into(), b: "20 КБ".into() };
        assert!(Node::Cond(between.clone()).compile().unwrap().matches(&small_new));
        between.b = "abc".into();
        assert!(Node::Cond(between).compile().is_err());
        assert!(cond(Field::Ext, Op::Equals, "DOCX").compile().unwrap().matches(&big_old));
        assert_eq!(parse_size("1,5 мб"), Some(3 << 19));
        assert!(root.describe().contains("АБО"));
    }
}
