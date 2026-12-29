//! Rhai scripts for custom buttons (0.30). The button's “Program” starts with the line `#rhai` (or it is the path to
//! a `.rhai` file). A script runs at once (synchronously) over a snapshot of the state: the panes' folders, the
//! selected and visible files. Reading is free (`list`, `exists`, `read_text`, `calc`), while everything that
//! changes files or panes (`copy`, `move_to`, `rename`, `recycle`, `go`, `select`…) is only written into a list of
//! actions and carried out later through the queue of ordinary script steps (`script::Step`) — with the log and
//! Ctrl+Z.

use crate::model::Entry;
use crate::script::{Side, Step};
use rhai::{Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// State of the panes at the moment of the start.
pub struct Snapshot {
    pub dir: String,
    pub other: String,
    pub selected: Vec<PathBuf>,
    /// Visible items of the active pane (for `files` and `calc`).
    pub entries: Vec<Entry>,
    /// Name of the event (0.31): "button", "start", "enter"; since 0.32 — "select", "op"; since 0.33 — "tab", "new".
    pub event: String,
    /// Details of the event (0.32, for "op": title, error, secs) — the function `event_data()`.
    pub data: Vec<(String, Dynamic)>,
}

/// Whether the button's “Program” is a Rhai script.
pub fn is_rhai(program: &str) -> bool {
    let p = program.trim_start();
    p.starts_with("#rhai") || (!p.contains('\n') && p.trim().to_lowercase().ends_with(".rhai"))
}

/// Text of the script: the text itself or the content of a `.rhai` file.
pub fn source(program: &str) -> Result<String, String> {
    let p = program.trim();
    if p.starts_with("#rhai") {
        return Ok(p.to_string());
    }
    let path = crate::win::expand_env(p.trim_matches('"'));
    std::fs::read_to_string(&path).map_err(|e| crate::tr!("не вдалося прочитати {path}: {e}", path, crate::model::any_err(&e)))
}

fn s(x: &ImmutableString) -> String {
    x.to_string()
}

fn paths_of(v: &Dynamic) -> Vec<PathBuf> {
    if let Some(a) = v.clone().try_cast::<Array>() {
        a.iter().filter_map(|x| x.clone().into_string().ok()).filter(|x| !x.is_empty()).map(PathBuf::from).collect()
    } else if let Ok(x) = v.clone().into_string() {
        if x.is_empty() {
            Vec::new()
        } else {
            vec![PathBuf::from(x)]
        }
    } else {
        Vec::new()
    }
}

fn entry_map(e: &Entry) -> Map {
    let mut m = Map::new();
    let secs = |t: Option<std::time::SystemTime>| t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    m.insert("name".into(), e.name.clone().into());
    m.insert("path".into(), e.path.to_string_lossy().into_owned().into());
    m.insert("ext".into(), e.ext.clone().into());
    m.insert("size".into(), Dynamic::from(e.size as i64));
    m.insert("is_dir".into(), e.is_dir.into());
    m.insert("modified".into(), Dynamic::from(secs(e.modified)));
    m.insert("created".into(), Dynamic::from(secs(e.created)));
    m
}

fn disk_entry(path: &Path) -> Option<Entry> {
    let md = std::fs::metadata(path).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(crate::model::make_entry(path.to_path_buf(), name, &md))
}

/// Run a script. Returns the steps for the script queue and the `print` lines.
pub fn run(src: &str, snap: Snapshot) -> Result<(Vec<Step>, Vec<String>), String> {
    let ops: Rc<RefCell<Vec<Step>>> = Rc::default();
    let out: Rc<RefCell<Vec<String>>> = Rc::default();
    let snap = Rc::new(snap);
    let mut eng = Engine::new();
    eng.set_max_operations(20_000_000);
    eng.set_max_call_levels(64);
    eng.set_max_string_size(16 << 20);
    eng.set_max_array_size(1_000_000);
    let started = std::time::Instant::now();
    eng.on_progress(move |_| (started.elapsed().as_secs() >= 10).then(|| Dynamic::from(crate::i18n::t("перевищено 10 с"))));
    {
        let out = out.clone();
        eng.on_print(move |t| out.borrow_mut().push(t.to_string()));
    }
    // ---- data ----
    {
        let sn = snap.clone();
        eng.register_fn("dir", move || sn.dir.clone());
        let sn = snap.clone();
        eng.register_fn("event", move || sn.event.clone());
        let sn = snap.clone();
        eng.register_fn("event_data", move || sn.data.iter().map(|(k, v)| (k.as_str().into(), v.clone())).collect::<Map>());
        let sn = snap.clone();
        eng.register_fn("other", move || sn.other.clone());
        let sn = snap.clone();
        eng.register_fn("selected", move || sn.selected.iter().map(|p| Dynamic::from(p.to_string_lossy().into_owned())).collect::<Array>());
        let sn = snap.clone();
        eng.register_fn("files", move || sn.entries.iter().map(|e| Dynamic::from_map(entry_map(e))).collect::<Array>());
        let sn = snap.clone();
        eng.register_fn("calc", move |expr: ImmutableString, path: ImmutableString| -> Result<Dynamic, Box<EvalAltResult>> {
            let c = crate::evalcol::compile(&expr).map_err(|e| format!("calc: {e}"))?;
            let p = PathBuf::from(path.as_str());
            let e = sn.entries.iter().find(|e| e.path == p).cloned().or_else(|| disk_entry(&p));
            let v = match e {
                Some(e) => c.eval(&e),
                None => c.eval_blank(),
            };
            Ok(match v {
                crate::evalcol::Val::Null => Dynamic::UNIT,
                crate::evalcol::Val::Num(n) if n.fract() == 0.0 && n.abs() < 9e15 => Dynamic::from(n as i64),
                crate::evalcol::Val::Num(n) => Dynamic::from(n),
                crate::evalcol::Val::Bool(b) => b.into(),
                other => other.text().into(),
            })
        });
    }
    eng.register_fn("info", |path: ImmutableString| -> Dynamic { disk_entry(Path::new(path.as_str())).map_or(Dynamic::UNIT, |e| Dynamic::from_map(entry_map(&e))) });
    eng.register_fn("list", |path: ImmutableString| -> Array {
        let mut v: Vec<String> = std::fs::read_dir(path.as_str()).map(|rd| rd.flatten().map(|d| d.path().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort_by_key(|x| x.to_lowercase());
        v.into_iter().map(Dynamic::from).collect()
    });
    eng.register_fn("exists", |p: ImmutableString| Path::new(p.as_str()).exists());
    eng.register_fn("is_dir", |p: ImmutableString| Path::new(p.as_str()).is_dir());
    eng.register_fn("read_text", |p: ImmutableString| -> Result<String, Box<EvalAltResult>> {
        let md = std::fs::metadata(p.as_str()).map_err(|e| format!("read_text: {}", crate::errtext::io(&e)))?;
        if md.len() > 8 << 20 {
            return Err(crate::i18n::t("read_text: файл більший за 8 МБ").into());
        }
        let b = std::fs::read(p.as_str()).map_err(|e| format!("read_text: {}", crate::errtext::io(&e)))?;
        Ok(crate::textenc::decode(&b, crate::textenc::of_console(Path::new(p.as_str()))).map_or_else(|| String::from_utf8_lossy(&b).into_owned(), |d| d.text))
    });
    eng.register_fn("file_name", |p: ImmutableString| Path::new(p.as_str()).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("stem", |p: ImmutableString| Path::new(p.as_str()).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("ext", |p: ImmutableString| Path::new(p.as_str()).extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("parent", |p: ImmutableString| Path::new(p.as_str()).parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("join", |a: ImmutableString, b: ImmutableString| Path::new(a.as_str()).join(b.as_str()).to_string_lossy().into_owned());
    eng.register_fn("env", |k: ImmutableString| std::env::var(k.as_str()).unwrap_or_default());
    eng.register_fn("now", || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
    eng.register_fn("confirm", |t: ImmutableString| crate::win::confirm(crate::i18n::t("Тека — сценарій"), &t));
    // ---- actions (carried out after the script) ----
    macro_rules! op {
        ($name:literal, |$($a:ident : $t:ty),*| $body:expr) => {{
            let ops = ops.clone();
            eng.register_fn($name, move |$($a: $t),*| ops.borrow_mut().push($body));
        }};
    }
    op!("go", |p: ImmutableString| Step::Go(s(&p)));
    op!("new_tab", |p: ImmutableString| Step::NewTab(s(&p)));
    op!("left", | | Step::Pane(Side::Left));
    op!("right", | | Step::Pane(Side::Right));
    op!("other_pane", | | Step::Pane(Side::Other));
    op!("select", |p: Dynamic| Step::SelectPaths(paths_of(&p)));
    op!("select_pattern", |p: ImmutableString| Step::Select(s(&p), false));
    op!("select_all", | | Step::SelectAll);
    op!("clear_selection", | | Step::Clear);
    op!("filter", |p: ImmutableString| Step::Filter(s(&p)));
    op!("copy", |p: Dynamic, d: ImmutableString| Step::TransferPaths(paths_of(&p), PathBuf::from(d.as_str()), false));
    op!("move_to", |p: Dynamic, d: ImmutableString| Step::TransferPaths(paths_of(&p), PathBuf::from(d.as_str()), true));
    op!("rename", |p: ImmutableString, n: ImmutableString| Step::RenamePath(PathBuf::from(p.as_str()), s(&n)));
    op!("recycle", |p: Dynamic| Step::Recycle(paths_of(&p)));
    op!("mkdir", |p: ImmutableString| Step::MkDir(PathBuf::from(p.as_str())));
    op!("status", |t: ImmutableString| Step::Status(s(&t)));
    op!("run", |p: ImmutableString, a: ImmutableString| Step::Run(s(&p), s(&a)));
    op!("run", |p: ImmutableString| Step::Run(s(&p), String::new()));
    {
        let ops = ops.clone();
        eng.register_fn("command", move |id: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            match crate::script::command_id(&id) {
                Some(c) => {
                    ops.borrow_mut().push(Step::Cmd(c));
                    Ok(())
                }
                None => Err(crate::tr!("command: невідома команда «{id}»", id).into()),
            }
        });
    }
    let body = src.trim_start().strip_prefix("#rhai").unwrap_or(src);
    eng.run(body).map_err(|e| crate::model::any_err(&e))?;
    drop(eng);
    let ops = joined(Rc::try_unwrap(ops).map(|c| c.into_inner()).unwrap_or_default());
    let out = Rc::try_unwrap(out).map(|c| c.into_inner()).unwrap_or_default();
    Ok((ops, out))
}

/// A loop that copies one file after another is one action for the user: one question, one entry of the log, one “Undo”.
/// Files with the same name stay apart, or they would meet in the target within one copy.
fn joined(ops: Vec<Step>) -> Vec<Step> {
    let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let mut names = std::collections::HashSet::new();
    let mut out: Vec<Step> = Vec::new();
    for op in ops {
        match (out.last_mut(), op) {
            (Some(Step::TransferPaths(a, d, m)), Step::TransferPaths(b, d2, m2)) if *d == d2 && *m == m2 && !b.iter().any(|p| names.contains(&name(p))) => {
                names.extend(b.iter().map(name));
                a.extend(b);
            }
            (Some(Step::Recycle(a)), Step::Recycle(b)) => a.extend(b),
            (_, op) => {
                names.clear();
                if let Step::TransferPaths(b, ..) = &op {
                    names.extend(b.iter().map(name));
                }
                out.push(op);
            }
        }
    }
    out
}

/// A short reference for the settings window.
pub const HELP: crate::i18n::TextKey = k!("Перший рядок — #rhai (або шлях до файлу .rhai).\n\
Дані: dir(), other(), event() — \"button\"/\"start\"/\"enter\"/\"select\"/\"op\"/\"tab\"/\"new\", event_data() — подробиці (\"op\": title, ok, error, secs; \"select\": count; \"tab\": index, count, pane; \"new\": dir, files), selected() — шляхи виділених, files() — мапи name/path/ext/size/is_dir/modified/created; info(шлях), list(тека), exists, is_dir, read_text, file_name, stem, ext, parent, join(a, b), env(\"ім'я\"), now(), calc(\"вираз стовпця\", шлях), confirm(\"питання?\"), print(…) — у рядок стану.\n\
Дії (виконуються після сценарію, через журнал): go, new_tab, left/right/other_pane, select(шлях або масив), select_pattern, select_all, clear_selection, filter, copy(шляхи, тека), move_to(шляхи, тека), rename(шлях, нова назва), recycle(шляхи), mkdir(шлях), run(програма, аргументи), command(\"id команди\"), status(текст).");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rhai_ops() {
        let snap = Snapshot { dir: r"C:\a".into(), other: r"D:\b".into(), selected: vec![PathBuf::from(r"C:\a\x.txt"), PathBuf::from(r"C:\a\y.jpg")], entries: Vec::new(), event: "button".into(), data: Vec::new() };
        let src = r#"#rhai
let n = 0;
for f in selected() {
    if ext(f) == "jpg" { copy(f, other()); n += 1; }
    else { rename(f, stem(f).to_upper() + "." + ext(f)); }
}
print(`скопійовано ${n}, ${calc("2 * 3", "")}`);
mkdir(join(dir(), "нова"));
command("refresh");
"#;
        let (ops, out) = run(src, snap).unwrap();
        assert_eq!(out, vec!["скопійовано 1, 6".to_string()]);
        assert_eq!(ops[0], Step::RenamePath(PathBuf::from(r"C:\a\x.txt"), "X.txt".into()));
        assert_eq!(ops[1], Step::TransferPaths(vec![PathBuf::from(r"C:\a\y.jpg")], PathBuf::from(r"D:\b"), false));
        assert_eq!(ops[2], Step::MkDir(PathBuf::from(r"C:\a\нова")));
        assert_eq!(ops[3], Step::Cmd("refresh"));
        // copies one by one are one action; a second file of the same name is another one
        let (p, d) = (|x: &str| PathBuf::from(x), PathBuf::from(r"D:\b"));
        let one = |x: &str| Step::TransferPaths(vec![p(x)], d.clone(), false);
        assert_eq!(joined(vec![one(r"C:\a\1"), one(r"C:\a\2"), one(r"C:\c\1")]), vec![Step::TransferPaths(vec![p(r"C:\a\1"), p(r"C:\a\2")], d.clone(), false), one(r"C:\c\1")]);
        // errors and an endless loop do not hang the program
        let snap = || Snapshot { dir: String::new(), other: String::new(), selected: Vec::new(), entries: Vec::new(), event: "start".into(), data: Vec::new() };
        assert!(run("#rhai\ncommand(\"нема\")", snap()).is_err());
        assert!(run("#rhai\nlet x = ;", snap()).is_err());
        assert!(run("#rhai\nloop {}", snap()).is_err());
        assert!(is_rhai("#rhai\nprint(1)") && is_rhai(r"E:\s\a.rhai") && !is_rhai("@go C:\\"));
    }
}
