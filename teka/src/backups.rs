//! Settings backups (0.44): groups of settings, saving and restoring in parts, a reset with a choice of what to
//! keep, and a portable copy of Teka on a USB stick.
//!
//! Everything works on the JSON tree of `teka.json` (`serde_json::Value`), not on `Config`: this way a group is just
//! a list of keys, and a backup from an older or newer version is restored without losses. A backup with selected
//! groups holds only their keys and the service object `"backup"` (groups, description, version). Old backups (a
//! full teka.json without `"backup"`) hold all groups.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A group of settings: top-level keys of teka.json and keys inside `nav`.
pub struct Group {
    pub key: &'static str,
    pub name: crate::i18n::TextKey,
    top: &'static [&'static str],
    nav: &'static [&'static str],
}

/// The “Other settings” group — everything that did not get into other groups (theme, folder formats, behaviour…).
pub const REST: &str = "rest";

pub const GROUPS: &[Group] = &[
    Group {
        key: "tabs",
        name: k!("Вкладки, вікна й розкладки"),
        top: &[
            "tabs", "tab_fmts", "tab_meta", "active_tab", "active", "dual", "tree", "hidden", "window", "window_rect", "viewer_monitor", "find_open", "find_height", "find_collapsed", "split_h", "split_v",
            "extra_windows", "tab_groups", "layouts", "viewer", "fav_bar",
        ],
        nav: &[],
    },
    Group { key: "labels", name: k!("Мітки, значки стану й колекції"), top: &["labels", "status_marks", "collections", "manual_orders"], nav: &["label_defs"] },
    Group { key: "filters", name: k!("Фільтри, пошук і завдання синхронізації"), top: &["filters", "find", "find_presets", "sync_tasks"], nav: &[] },
    Group {
        key: "buttons",
        name: k!("Кнопки, панелі, меню й клавіші"),
        top: &["custom", "toolbar_hidden", "toolbar_order", "keys", "toolbar_size"],
        nav: &["user_bars", "menu_hidden", "menu_order", "menu_place", "ctx_hidden", "ctx_order"],
    },
    Group { key: "servers", name: k!("Сервери й хмарні сховища"), top: &["ftp_sites"], nav: &["cloud_gdrive", "cloud_gdrive_secret", "cloud_onedrive", "cloud_dropbox"] },
    Group { key: REST, name: k!("Інші налаштування (тема, формати тек, поведінка)"), top: &[], nav: &[] },
];

/// The service key of a backup.
const META: &str = "backup";

pub fn all_keys() -> Vec<&'static str> {
    GROUPS.iter().map(|g| g.key).collect()
}

fn group_of_top(k: &str) -> &'static str {
    GROUPS.iter().find(|g| g.top.contains(&k)).map_or(REST, |g| g.key)
}

fn group_of_nav(k: &str) -> &'static str {
    GROUPS.iter().find(|g| g.nav.contains(&k)).map_or(REST, |g| g.key)
}

/// Only the keys of the selected groups (and `nav` only with their fields).
pub fn extract(full: &Value, groups: &[&str]) -> Value {
    let mut out = Map::new();
    let Some(obj) = full.as_object() else { return Value::Object(out) };
    for (k, v) in obj {
        if k == META {
            continue;
        }
        if k == "nav" {
            let nav: Map<String, Value> = v.as_object().into_iter().flatten().filter(|(nk, _)| groups.contains(&group_of_nav(nk))).map(|(a, b)| (a.clone(), b.clone())).collect();
            if !nav.is_empty() {
                out.insert("nav".into(), Value::Object(nav));
            }
        } else if groups.contains(&group_of_top(k)) {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// `cur` with the selected groups from `from`. A key of the group that is missing in `from` is removed — then it
/// becomes the default (this is how a backup made by an older version behaves).
pub fn merge(cur: &Value, from: &Value, groups: &[&str]) -> Value {
    let mut out = cur.as_object().cloned().unwrap_or_default();
    out.remove(META);
    let src = from.as_object().cloned().unwrap_or_default();
    let keys: Vec<String> = out.keys().chain(src.keys()).filter(|k| *k != "nav" && *k != META).cloned().collect();
    for k in keys {
        if groups.contains(&group_of_top(&k)) {
            match src.get(&k) {
                Some(v) => out.insert(k, v.clone()),
                None => out.remove(&k),
            };
        }
    }
    let mut nav = out.get("nav").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let snav = src.get("nav").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let nkeys: Vec<String> = nav.keys().chain(snav.keys()).cloned().collect();
    for k in nkeys {
        if groups.contains(&group_of_nav(&k)) {
            match snav.get(&k) {
                Some(v) => nav.insert(k, v.clone()),
                None => nav.remove(&k),
            };
        }
    }
    out.insert("nav".into(), Value::Object(nav));
    Value::Object(out)
}

/// The present settings as the text of an automatic or quick backup: with the password kept on this PC, if there is one.
pub fn whole() -> Result<String, String> {
    let path = crate::config::path();
    let text = std::fs::read_to_string(&path).map_err(|e| crate::tr!("Не вдалося прочитати «{}»: {}", path.display(), crate::model::io_err(&e)))?;
    let Some(pass) = crate::seal::kept()? else { return Ok(text) };
    let v: Value = serde_json::from_str(&text).map_err(|e| crate::tr!("Файл налаштувань пошкоджено: {e}", crate::model::any_err(&e)))?;
    crate::seal::lock(&v, &serde_json::json!({ "groups": all_keys(), "note": "", "version": env!("CARGO_PKG_VERSION") }), &pass)
}

/// Whether the backup holds just the present settings, and is locked as new ones would be.
pub fn same_as_now(file: &Path) -> bool {
    let (Ok(old), Ok(now)) = (std::fs::read_to_string(file), std::fs::read_to_string(crate::config::path())) else { return false };
    match crate::seal::kept() {
        Ok(None) => old == now,
        Ok(Some(p)) => {
            let Ok(old) = serde_json::from_str::<Value>(&old) else { return false };
            crate::seal::unlock(&old, &p).is_ok_and(|o| serde_json::from_str::<Value>(&now).is_ok_and(|n| n == o))
        }
        Err(_) => false,
    }
}

/// Which groups a backup has.
pub fn groups_in(v: &Value) -> Vec<&'static str> {
    match v.get(META).and_then(|m| m.get("groups")).and_then(|g| g.as_array()) {
        Some(a) => GROUPS.iter().map(|g| g.key).filter(|k| a.iter().any(|x| x.as_str() == Some(*k))).collect(),
        None => all_keys(),
    }
}

/// A backup in the list of the “Backups” window.
#[derive(Clone)]
pub struct Info {
    pub path: PathBuf,
    pub name: String,
    pub time: SystemTime,
    pub auto: bool,
    pub note: String,
    pub groups: Vec<&'static str>,
    /// A password is needed.
    pub locked: bool,
}

/// The settings in a file; `pass` — for a backup with a password.
fn read_json(p: &Path, pass: Option<&str>) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| crate::tr!("Не вдалося прочитати «{}»: {}", p.display(), crate::model::io_err(&e)))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| crate::tr!("Це не файл налаштувань: {e}", crate::model::any_err(&e)))?;
    let v = match (crate::seal::head(&v), pass) {
        (None, _) => v,
        (Some(_), Some(p)) => crate::seal::unlock(&v, p)?,
        (Some(h), None) => return Ok(serde_json::json!({ META: h, "locked": true })),
    };
    let ours = v.get(META).is_some_and(|m| m.is_object()) || (v.get("tabs").is_some_and(|t| t.is_array()) && v.get("nav").is_some_and(|t| t.is_object()));
    if !ours {
        return Err(crate::i18n::t("Це не файл налаштувань «Теки»").into());
    }
    Ok(v)
}

/// Information about one backup file (`None` — not Teka's settings).
pub fn info(p: &Path) -> Option<Info> {
    let j = read_json(p, None).ok()?;
    let name = p.file_stem()?.to_string_lossy().into_owned();
    Some(Info {
        time: p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH),
        auto: name.starts_with(crate::settings::AUTO_PREFIX),
        note: j.get(META).and_then(|m| m.get("note")).and_then(|n| n.as_str()).unwrap_or("").to_string(),
        groups: groups_in(&j),
        locked: j.get("locked").is_some(),
        name,
        path: p.to_path_buf(),
    })
}

/// Backups in a folder, the newest first (files that are not Teka's settings are skipped).
pub fn list(dir: &Path) -> Vec<Info> {
    let mut v: Vec<Info> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
        .filter_map(|p| info(&p))
        .collect();
    v.sort_by(|a, b| b.time.cmp(&a.time));
    v
}

/// Backups in the folder that anybody can read: with a password set, they give away what the new ones hide.
pub fn open_ones(dir: &Path) -> Vec<PathBuf> {
    list(dir).into_iter().filter(|i| !i.locked).map(|i| i.path).collect()
}

/// Give a password to a backup without one. The new file is written and read back before the old one goes; its bytes are
/// overwritten, or they could be brought back.
pub fn lock_file(file: &Path, pass: &str) -> Result<(), String> {
    use std::io::Write;
    let io = |e: std::io::Error| crate::model::io_err(&e);
    let v = read_json(file, None)?;
    if v.get("locked").is_some() {
        return Ok(());
    }
    let note = v.get(META).and_then(|m| m.get("note")).and_then(|n| n.as_str()).unwrap_or("");
    let version = v.get(META).and_then(|m| m.get("version")).cloned().unwrap_or(Value::Null);
    let text = crate::seal::lock(&v, &serde_json::json!({ "groups": groups_in(&v), "note": note, "version": version }), pass)?;
    let time = file.metadata().and_then(|m| m.modified()).ok();
    let new = file.with_extension("json.new");
    std::fs::write(&new, &text).map_err(io)?;
    if read_json(&new, Some(pass)).ok().as_ref() != Some(&v) {
        let _ = std::fs::remove_file(&new);
        return Err(crate::i18n::t("Не вдалося перевірити зашифровану копію — стару лишено як є.").into());
    }
    let mut f = std::fs::OpenOptions::new().write(true).open(file).map_err(io)?;
    let mut left = f.metadata().map_err(io)?.len();
    while left > 0 {
        let b = crate::seal::random::<4096>().unwrap_or([0; 4096]);
        let n = left.min(4096) as usize;
        f.write_all(&b[..n]).map_err(io)?;
        left -= n as u64;
    }
    f.sync_all().map_err(io)?;
    drop(f);
    // the same name, now taken by the new file
    std::fs::rename(&new, file).map_err(io)?;
    if let (Some(t), Ok(f)) = (time, std::fs::OpenOptions::new().write(true).open(file)) {
        // the list and the age of automatic backups go by this time
        let _ = f.set_modified(t);
    }
    Ok(())
}

/// Default name of a backup: “teka-YYYY-MM-DD_hh-mm”.
pub fn default_name() -> String {
    match crate::win::local_parts(SystemTime::now()) {
        Some([y, m, d, h, mi]) => format!("teka-{y}-{m:02}-{d:02}_{h:02}-{mi:02}"),
        None => "teka".into(),
    }
}

/// Path of a new backup: the name without forbidden characters, “.json”, without overwriting an existing one.
pub fn target(dir: &Path, name: &str) -> PathBuf {
    let clean: String = name.trim().trim_end_matches(".json").chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    let clean = if clean.trim().is_empty() { default_name() } else { clean.trim().to_string() };
    let mut p = dir.join(format!("{clean}.json"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{clean} ({n}).json"));
        n += 1;
    }
    p
}

fn current() -> Result<Value, String> {
    let text = std::fs::read_to_string(crate::config::path()).map_err(|e| crate::tr!("Не вдалося прочитати «{}»: {}", "teka.json", crate::model::io_err(&e)))?;
    serde_json::from_str(&text).map_err(|e| crate::tr!("Файл налаштувань пошкоджено: {e}", crate::model::any_err(&e)))
}

/// Write a backup of the current settings (only the selected groups) into the folder `dir`; with `pass` it is encrypted.
pub fn save(dir: &Path, name: &str, groups: &[&str], note: &str, pass: Option<&str>) -> Result<PathBuf, String> {
    if groups.is_empty() {
        return Err(crate::i18n::t("Не вибрано, що зберігати").into());
    }
    std::fs::create_dir_all(dir).map_err(|e| crate::tr!("Не вдалося створити теку копій: {}", crate::model::io_err(&e)))?;
    let mut v = extract(&current()?, groups);
    let meta = serde_json::json!({ "groups": groups, "note": note.trim(), "version": env!("CARGO_PKG_VERSION") });
    v.as_object_mut().unwrap().insert(META.into(), meta.clone());
    let to = target(dir, name);
    let text = match pass {
        Some(p) => crate::seal::lock(&v, &meta, p)?,
        None => serde_json::to_string_pretty(&v).map_err(|e| crate::model::any_err(&e))?,
    };
    crate::config::write_whole(&to, text.as_bytes()).map_err(|e| crate::tr!("Не вдалося зберегти копію: {}", crate::model::io_err(&e)))?;
    Ok(to)
}

/// Check and write new settings (the current ones are saved as a backup before that).
fn write_config(v: Value) -> Result<(), String> {
    serde_json::from_value::<crate::config::Config>(v.clone()).map_err(|e| crate::tr!("Файл налаштувань пошкоджено: {e}", crate::model::any_err(&e)))?;
    // without the password no copy of the present settings can be made: said, not passed over
    if let Err(e) = crate::settings::export_backup() {
        if crate::seal::is_on() {
            return Err(e);
        }
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| crate::model::any_err(&e))?;
    crate::config::write_whole(&crate::config::path(), text.as_bytes()).map_err(|e| crate::tr!("Не вдалося записати teka.json: {}", crate::model::io_err(&e)))
}

/// Work out the settings after restoring (without writing): `replace_all` — take the file as it is (what it lacks is
/// the default), otherwise the selected groups from the backup over the current ones.
pub fn restored(cur: &Value, backup: &Value, groups: &[&str], replace_all: bool) -> Value {
    if replace_all {
        let mut v = backup.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove(META);
        }
        v
    } else {
        merge(cur, backup, groups)
    }
}

/// What a backup must not switch on by itself: scripts that run at events, programs that open pictures, access of other programs.
/// The file may be of another person, and until 0.59 its programs ran at the next start without a word. Returns whether something was
/// left switched off.
fn calm(v: &mut Value, cur: &Value) -> bool {
    let mut held = false;
    let Some(nav) = v.get_mut("nav").and_then(|n| n.as_object_mut()) else { return false };
    let was = &cur["nav"];
    let same = |nav: &serde_json::Map<String, Value>, k: &str| nav.get(k).unwrap_or(&Value::Null) == &was[k];
    // the scripts themselves stay to be read, only they do not run
    if nav.get("events_on") == Some(&Value::Bool(true)) && !(was["events_on"] == true && ["ev_start", "ev_enter", "ev_select", "ev_op", "ev_tab", "ev_new"].iter().all(|k| same(nav, k))) {
        nav.insert("events_on".into(), Value::Bool(false));
        held = true;
    }
    for k in ["remote_api", "remote_mcp", "remote_write"] {
        if nav.get(k) == Some(&Value::Bool(true)) && was[k] != true {
            nav.insert(k.into(), Value::Bool(false));
            held = true;
        }
    }
    let known = was["ext_decoders"].as_array().cloned().unwrap_or_default();
    for d in nav.get_mut("ext_decoders").and_then(|d| d.as_array_mut()).into_iter().flatten() {
        if d["on"] == true && !known.contains(d) {
            d["on"] = Value::Bool(false);
            held = true;
        }
    }
    held
}

/// Restore from a backup (then the program restarts). `true` — something of it was left switched off (`calm`).
pub fn restore(file: &Path, groups: &[&str], replace_all: bool, pass: &str) -> Result<bool, String> {
    let b = read_json(file, Some(pass))?;
    if !replace_all && groups.is_empty() {
        return Err(crate::i18n::t("Не вибрано, що відновлювати").into());
    }
    let cur = current()?;
    let mut v = restored(&cur, &b, groups, replace_all);
    let held = calm(&mut v, &cur);
    write_config(v).map(|_| held)
}

/// Settings after a reset: the defaults, except for the groups `keep` (kept from the current ones). The first-run
/// window is not shown after a reset.
pub fn reset_value(cur: &Value, keep: &[&str]) -> Value {
    let defaults = serde_json::to_value(crate::config::Config::default()).unwrap_or(Value::Null);
    let mut v = merge(&defaults, cur, keep);
    if let Some(o) = v.as_object_mut() {
        o.insert("welcomed".into(), Value::Bool(true));
    }
    v
}

/// Reset to factory settings, keeping the selected groups (then the program restarts).
pub fn reset(keep: &[&str]) -> Result<(), String> {
    write_config(reset_value(&current()?, keep))
}

/// How much space a portable copy needs (exe + settings).
pub fn portable_size() -> u64 {
    let exe = std::env::current_exe().ok().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
    exe + crate::config::path().metadata().map_or(0, |m| m.len())
}

/// A portable Teka: `dest\Teka\Teka.exe` and next to it teka.json with the selected groups (without groups — a clean
/// Teka). Returns the path of the exe.
pub fn make_portable(dest: &Path, groups: &[&str]) -> Result<PathBuf, String> {
    let dir = dest.join("Teka");
    std::fs::create_dir_all(&dir).map_err(|e| crate::tr!("Не вдалося створити теку: {}", crate::model::io_err(&e)))?;
    let exe = std::env::current_exe().map_err(|e| crate::model::any_err(&e))?;
    let to = dir.join("Teka.exe");
    std::fs::copy(&exe, &to).map_err(|e| crate::tr!("Не вдалося скопіювати програму: {}", crate::model::io_err(&e)))?;
    let cfg = dir.join("teka.json");
    if groups.is_empty() {
        let _ = std::fs::remove_file(&cfg);
    } else {
        let mut v = extract(&current()?, groups);
        if let Some(o) = v.as_object_mut() {
            // on another PC the settings of this window do not fit — the size and place of the window are the
            // defaults
            o.remove("window");
            o.remove("window_rect");
            o.remove("viewer_monitor");
            o.remove("extra_windows");
            o.insert("welcomed".into(), Value::Bool(true));
            // autostart, background mode, access for other programs and the Explorer replacement concern this PC
            if let Some(n) = o.get_mut("nav").and_then(|n| n.as_object_mut()) {
                for k in ["autostart", "background", "desktop_dbl", "remote_api", "remote_mcp", "remote_write", "explorer_except_on", "explorer_except"] {
                    n.remove(k);
                }
            }
        }
        let text = serde_json::to_string_pretty(&v).map_err(|e| crate::model::any_err(&e))?;
        std::fs::write(&cfg, text).map_err(|e| crate::tr!("Не вдалося записати teka.json: {}", crate::model::io_err(&e)))?;
    }
    // the user's translations go along
    if !groups.is_empty() {
        let _ = std::fs::create_dir_all(dir.join("lang"));
        for f in std::fs::read_dir(crate::langfiles::dir()).into_iter().flatten().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "txt")) {
            let _ = std::fs::copy(f.path(), dir.join("lang").join(f.file_name()));
        }
        let _ = std::fs::remove_dir(dir.join("lang")); // only if it is empty
    }
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "tabs": [["C:\\"], []], "dual": true, "labels": {"a": 1}, "filters": [], "custom": [{"x": 1}],
            "ftp_sites": [], "theme": {"dark": true}, "favorites": ["D:\\"],
            "nav": {"label_defs": [], "user_bars": [1], "cloud_dropbox": "id", "lang": "en", "backup_keep": 5}
        })
    }

    #[test]
    fn every_known_key_has_one_group() {
        let mut seen = std::collections::HashSet::new();
        for g in GROUPS {
            for k in g.top.iter().chain(g.nav.iter()) {
                assert!(seen.insert(*k), "ключ {k} у двох групах");
            }
        }
        // all the named keys really exist in Config / NavPrefs
        let d = serde_json::to_value(crate::config::Config::default()).unwrap();
        for g in GROUPS {
            for k in g.top {
                assert!(d.get(k).is_some(), "немає поля Config.{k}");
            }
            for k in g.nav {
                assert!(d["nav"].get(k).is_some(), "немає поля NavPrefs.{k}");
            }
        }
    }

    /// The settings of somebody else do not start programs here.
    #[test]
    fn a_backup_switches_nothing_on() {
        let dec = json!({"exts": "xcf", "program": "x.exe", "args": "", "on": true, "id": ""});
        let from = json!({"nav": {"events_on": true, "ev_start": "run('x')", "remote_api": true, "remote_mcp": true, "remote_write": true, "ext_decoders": [dec]}});
        let mut v = from.clone();
        assert!(calm(&mut v, &json!({"nav": {}})));
        let n = &v["nav"];
        assert!(n["events_on"] == false && n["remote_api"] == false && n["remote_mcp"] == false && n["remote_write"] == false && n["ext_decoders"][0]["on"] == false);
        assert_eq!(n["ev_start"], "run('x')", "the script stays to be read");
        // the same as here already: as it was
        let mut v = from.clone();
        assert!(!calm(&mut v, &from) && v == from);
        assert!(!calm(&mut json!({"tabs": []}), &from));
    }

    #[test]
    fn extract_and_merge() {
        let s = sample();
        let e = extract(&s, &["labels", "servers"]);
        assert_eq!(e["labels"], json!({"a": 1}));
        assert!(e.get("tabs").is_none() && e.get("theme").is_none());
        assert_eq!(e["nav"], json!({"label_defs": [], "cloud_dropbox": "id"}));

        let r = extract(&s, &[REST]);
        assert_eq!(r["theme"], json!({"dark": true}));
        assert_eq!(r["nav"], json!({"lang": "en", "backup_keep": 5}));

        // bring back only the labels: the rest stays current
        let cur = json!({"tabs": [["E:\\"], []], "labels": {}, "theme": {"dark": false}, "nav": {"lang": "uk", "label_defs": [[1]]}});
        let m = merge(&cur, &s, &["labels"]);
        assert_eq!(m["labels"], json!({"a": 1}));
        assert_eq!(m["tabs"], json!([["E:\\"], []]));
        assert_eq!(m["nav"]["lang"], "uk");
        assert_eq!(m["nav"]["label_defs"], json!([]));
        // a group that is missing in the backup becomes the default (the key is removed)
        let m2 = merge(&cur, &json!({"nav": {}}), &["labels"]);
        assert!(m2.get("labels").is_none() && m2["nav"].get("label_defs").is_none());
        assert_eq!(m2["tabs"], cur["tabs"]);
    }

    #[test]
    fn groups_and_restore() {
        let s = sample();
        assert_eq!(groups_in(&s), all_keys());
        let mut part = extract(&s, &["filters"]);
        part.as_object_mut().unwrap().insert(META.into(), json!({"groups": ["filters"], "note": "x"}));
        assert_eq!(groups_in(&part), vec!["filters"]);
        // “replace completely”: the service key does not get into the settings, the rest is the default
        let r = restored(&s, &part, &[], true);
        assert!(r.get(META).is_none() && r.get("tabs").is_none() && r.get("filters").is_some());
        serde_json::from_value::<crate::config::Config>(r).unwrap();
        // a partial restore gives valid settings
        let cur = serde_json::to_value(crate::config::Config::default()).unwrap();
        serde_json::from_value::<crate::config::Config>(restored(&cur, &part, &["filters"], false)).unwrap();
    }

    #[test]
    fn reset_keeps_chosen() {
        let mut cur = serde_json::to_value(crate::config::Config::default()).unwrap();
        cur["favorites"] = json!(["Z:\\"]);
        cur["labels"] = json!({"z": 2});
        cur["nav"]["lang"] = json!("de");
        let v = reset_value(&cur, &["labels"]);
        assert_eq!(v["labels"], json!({"z": 2}));
        assert_eq!(v["favorites"], json!([]));
        assert_eq!(v["nav"]["lang"], json!(""));
        assert_eq!(v["welcomed"], json!(true));
        serde_json::from_value::<crate::config::Config>(v).unwrap();
    }

    #[test]
    fn portable_copy_without_settings() {
        let dir = std::env::temp_dir().join(format!("teka-portable-{}", std::process::id()));
        let exe = make_portable(&dir, &[]).unwrap();
        assert_eq!(exe, dir.join("Teka").join("Teka.exe"));
        let len = std::env::current_exe().unwrap().metadata().unwrap().len();
        assert_eq!(exe.metadata().unwrap().len(), len);
        // without groups there are no settings — a clean Teka on another PC
        assert!(!dir.join("Teka").join("teka.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_drive_is_not_usb() {
        assert!(!crate::win::is_usb('C'));
    }

    #[test]
    fn target_names() {
        let dir = std::env::temp_dir().join(format!("teka-bk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(target(&dir, "a/b:c").file_name().unwrap(), "a_b_c.json");
        std::fs::write(dir.join("x.json"), "{}").unwrap();
        assert_eq!(target(&dir, "x.json").file_name().unwrap(), "x (2).json");
        // the list skips foreign files and reads the description and groups
        std::fs::write(dir.join("y.json"), r#"{"backup":{"groups":["tabs"],"note":"до змін"},"tabs":[[],[]]}"#).unwrap();
        let l = list(&dir);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].note, "до змін");
        assert_eq!(l[0].groups, vec!["tabs"]);
        // a backup with a password is seen in the list with its groups, but not opened without it
        let v = json!({"tabs": [[], []], "nav": {}, "backup": {"groups": ["tabs"]}});
        std::fs::write(dir.join("z.json"), crate::seal::lock(&v, &json!({"groups": ["tabs"], "note": "з паролем"}), "abc").unwrap()).unwrap();
        let l = list(&dir);
        let z = l.iter().find(|i| i.name == "z").unwrap();
        assert!(z.locked && z.note == "з паролем" && z.groups == vec!["tabs"]);
        assert!(l.iter().any(|i| i.name == "y" && !i.locked));
        assert_eq!(read_json(&dir.join("z.json"), Some("abc")).unwrap(), v);
        assert!(read_json(&dir.join("z.json"), Some("abd")).is_err());
        // an open one gets the password: the same contents, groups, description and time
        let y = dir.join("y.json");
        let (was, time) = (read_json(&y, None).unwrap(), y.metadata().unwrap().modified().unwrap());
        assert_eq!(open_ones(&dir), vec![y.clone()]);
        lock_file(&y, "abc").unwrap();
        assert!(open_ones(&dir).is_empty() && !std::fs::read_to_string(&y).unwrap().contains("\"tabs\": [["));
        assert_eq!((read_json(&y, Some("abc")).unwrap(), y.metadata().unwrap().modified().unwrap()), (was, time));
        assert_eq!(info(&y).unwrap().note, "до змін");
        // once more: nothing happens, also with another password
        lock_file(&y, "other").unwrap();
        assert!(read_json(&y, Some("abc")).is_ok() && !dir.join("y.json.new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
