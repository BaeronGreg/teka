//! Сценарії мовою Rhai для власних кнопок (0.30).
//! «Програма» кнопки починається рядком `#rhai` (або це шлях до файлу `.rhai`).
//! Сценарій виконується одразу (синхронно) над знімком стану: теки панелей, виділені й видимі
//! файли. Читати можна вільно (`list`, `exists`, `read_text`, `calc`), а все, що змінює файли
//! чи панелі (`copy`, `move_to`, `rename`, `recycle`, `go`, `select`…), лише записується в список
//! дій і виконується потім чергою звичайних кроків сценарію (`script::Step`) — через журнал і Ctrl+Z.

use crate::model::Entry;
use crate::script::{Side, Step};
use rhai::{Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Стан панелей на момент запуску.
pub struct Snapshot {
    pub dir: String,
    pub other: String,
    pub selected: Vec<PathBuf>,
    /// Видимі елементи активної панелі (для `files` і `calc`).
    pub entries: Vec<Entry>,
    /// Назва події (0.31): "button", "start", "enter"; з 0.32 — "select", "op"; з 0.33 — "tab", "new".
    pub event: String,
    /// Подробиці події (0.32, для "op": title, error, secs) — функція `event_data()`.
    pub data: Vec<(String, Dynamic)>,
}

/// Чи є «Програма» кнопки сценарієм Rhai.
pub fn is_rhai(program: &str) -> bool {
    let p = program.trim_start();
    p.starts_with("#rhai") || (!p.contains('\n') && p.trim().to_lowercase().ends_with(".rhai"))
}

/// Текст сценарію: сам текст або вміст файлу `.rhai`.
pub fn source(program: &str) -> Result<String, String> {
    let p = program.trim();
    if p.starts_with("#rhai") {
        return Ok(p.to_string());
    }
    let path = crate::win::expand_env(p.trim_matches('"'));
    std::fs::read_to_string(&path).map_err(|e| format!("не вдалося прочитати {path}: {e}"))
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

/// Виконати сценарій. Повертає кроки для черги сценарію й рядки `print`.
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
    eng.on_progress(move |_| (started.elapsed().as_secs() >= 10).then(|| Dynamic::from("перевищено 10 с")));
    {
        let out = out.clone();
        eng.on_print(move |t| out.borrow_mut().push(t.to_string()));
    }
    // ---- дані ----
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
        let md = std::fs::metadata(p.as_str()).map_err(|e| format!("read_text: {e}"))?;
        if md.len() > 8 << 20 {
            return Err("read_text: файл більший за 8 МБ".into());
        }
        let b = std::fs::read(p.as_str()).map_err(|e| format!("read_text: {e}"))?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    });
    eng.register_fn("file_name", |p: ImmutableString| Path::new(p.as_str()).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("stem", |p: ImmutableString| Path::new(p.as_str()).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("ext", |p: ImmutableString| Path::new(p.as_str()).extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("parent", |p: ImmutableString| Path::new(p.as_str()).parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
    eng.register_fn("join", |a: ImmutableString, b: ImmutableString| Path::new(a.as_str()).join(b.as_str()).to_string_lossy().into_owned());
    eng.register_fn("env", |k: ImmutableString| std::env::var(k.as_str()).unwrap_or_default());
    eng.register_fn("now", || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
    eng.register_fn("confirm", |t: ImmutableString| crate::win::confirm("Тека — сценарій", &t));
    // ---- дії (виконуються після сценарію) ----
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
                None => Err(format!("command: невідома команда «{id}»").into()),
            }
        });
    }
    let body = src.trim_start().strip_prefix("#rhai").unwrap_or(src);
    eng.run(body).map_err(|e| e.to_string())?;
    drop(eng);
    let ops = Rc::try_unwrap(ops).map(|c| c.into_inner()).unwrap_or_default();
    let out = Rc::try_unwrap(out).map(|c| c.into_inner()).unwrap_or_default();
    Ok((ops, out))
}

/// Короткий довідник для вікна налаштувань.
pub const HELP: &str = "Перший рядок — #rhai (або шлях до файлу .rhai).\n\
Дані: dir(), other(), event() — \"button\"/\"start\"/\"enter\"/\"select\"/\"op\"/\"tab\"/\"new\", event_data() — подробиці (\"op\": title, ok, error, secs; \"select\": count; \"tab\": index, count, pane; \"new\": dir, files), selected() — шляхи виділених, files() — мапи name/path/ext/size/is_dir/modified/created; info(шлях), list(тека), exists, is_dir, read_text, file_name, stem, ext, parent, join(a, b), env(\"ім'я\"), now(), calc(\"вираз стовпця\", шлях), confirm(\"питання?\"), print(…) — у рядок стану.\n\
Дії (виконуються після сценарію, через журнал): go, new_tab, left/right/other_pane, select(шлях або масив), select_pattern, select_all, clear_selection, filter, copy(шляхи, тека), move_to(шляхи, тека), rename(шлях, нова назва), recycle(шляхи), mkdir(шлях), run(програма, аргументи), command(\"id команди\"), status(текст).";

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
        // помилки й нескінченний цикл не вішають програму
        let snap = || Snapshot { dir: String::new(), other: String::new(), selected: Vec::new(), entries: Vec::new(), event: "start".into(), data: Vec::new() };
        assert!(run("#rhai\ncommand(\"нема\")", snap()).is_err());
        assert!(run("#rhai\nlet x = ;", snap()).is_err());
        assert!(run("#rhai\nloop {}", snap()).is_err());
        assert!(is_rhai("#rhai\nprint(1)") && is_rhai(r"E:\s\a.rhai") && !is_rhai("@go C:\\"));
    }
}
