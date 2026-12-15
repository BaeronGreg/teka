//! Резервні копії налаштувань (0.44): групи налаштувань, збереження й відновлення частинами,
//! скидання з вибором, що лишити, і портативна копія «Теки» на флешку.
//!
//! Усе працює над JSON-деревом `teka.json` (`serde_json::Value`), а не над `Config`: так група —
//! це просто список ключів, і копія зі старішої чи новішої версії відновлюється без втрат.
//! Копія з вибраними групами містить лише їхні ключі й службовий об'єкт `"backup"`
//! (групи, опис, версія). Старі копії (повний teka.json без `"backup"`) містять усі групи.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Група налаштувань: ключі верхнього рівня teka.json і ключі всередині `nav`.
pub struct Group {
    pub key: &'static str,
    pub name: &'static str,
    top: &'static [&'static str],
    nav: &'static [&'static str],
}

/// Група «Інші налаштування» — усе, що не потрапило в інші групи (тема, формати тек, поведінка…).
pub const REST: &str = "rest";

pub const GROUPS: &[Group] = &[
    Group {
        key: "tabs",
        name: "Вкладки, вікна й розкладки",
        top: &[
            "tabs", "tab_fmts", "tab_meta", "active_tab", "active", "dual", "tree", "hidden", "window", "window_rect", "find_open", "find_height", "find_collapsed", "split_h", "split_v",
            "extra_windows", "tab_groups", "layouts", "viewer", "fav_bar",
        ],
        nav: &[],
    },
    Group { key: "labels", name: "Мітки, значки стану й колекції", top: &["labels", "status_marks", "collections", "manual_orders"], nav: &["label_defs"] },
    Group { key: "filters", name: "Фільтри, пошук і завдання синхронізації", top: &["filters", "find", "find_presets", "sync_tasks"], nav: &[] },
    Group {
        key: "buttons",
        name: "Кнопки, панелі, меню й клавіші",
        top: &["custom", "toolbar_hidden", "toolbar_order", "keys", "toolbar_size"],
        nav: &["user_bars", "menu_hidden", "menu_order", "menu_place", "ctx_hidden", "ctx_order"],
    },
    Group { key: "servers", name: "Сервери й хмарні сховища", top: &["ftp_sites"], nav: &["cloud_gdrive", "cloud_gdrive_secret", "cloud_onedrive", "cloud_dropbox"] },
    Group { key: REST, name: "Інші налаштування (тема, формати тек, поведінка)", top: &[], nav: &[] },
];

/// Службовий ключ копії.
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

/// Лише ключі вибраних груп (і `nav` лише з їхніми полями).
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

/// `cur` з вибраними групами з `from`. Ключ групи, якого в `from` немає, прибирається —
/// тоді він стане типовим (так поводиться копія, зроблена старішою версією).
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

/// Які групи є в копії.
pub fn groups_in(v: &Value) -> Vec<&'static str> {
    match v.get(META).and_then(|m| m.get("groups")).and_then(|g| g.as_array()) {
        Some(a) => GROUPS.iter().map(|g| g.key).filter(|k| a.iter().any(|x| x.as_str() == Some(*k))).collect(),
        None => all_keys(),
    }
}

/// Копія в списку вікна «Резервні копії».
pub struct Info {
    pub path: PathBuf,
    pub name: String,
    pub time: SystemTime,
    pub auto: bool,
    pub note: String,
    pub groups: Vec<&'static str>,
}

fn read_json(p: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| crate::tr!("Не вдалося прочитати «{}»: {}", p.display(), crate::model::io_err(&e)))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| crate::tr!("Це не файл налаштувань: {e}", e))?;
    let ours = v.get(META).is_some_and(|m| m.is_object()) || (v.get("tabs").is_some_and(|t| t.is_array()) && v.get("nav").is_some_and(|t| t.is_object()));
    if !ours {
        return Err(crate::i18n::t("Це не файл налаштувань «Теки»").into());
    }
    Ok(v)
}

/// Відомості про один файл копії (`None` — не налаштування «Теки»).
pub fn info(p: &Path) -> Option<Info> {
    let j = read_json(p).ok()?;
    let name = p.file_stem()?.to_string_lossy().into_owned();
    Some(Info {
        time: p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH),
        auto: name.starts_with(crate::settings::AUTO_PREFIX),
        note: j.get(META).and_then(|m| m.get("note")).and_then(|n| n.as_str()).unwrap_or("").to_string(),
        groups: groups_in(&j),
        name,
        path: p.to_path_buf(),
    })
}

/// Копії в теці, найновіші першими (файли, що не є налаштуваннями «Теки», пропускаються).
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

/// Типова назва копії: «teka-РРРР-ММ-ДД_гг-хх».
pub fn default_name() -> String {
    match crate::win::local_parts(SystemTime::now()) {
        Some([y, m, d, h, mi]) => format!("teka-{y}-{m:02}-{d:02}_{h:02}-{mi:02}"),
        None => "teka".into(),
    }
}

/// Шлях нової копії: назва без недозволених символів, «.json», без перезапису наявної.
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
    serde_json::from_str(&text).map_err(|e| crate::tr!("Файл налаштувань пошкоджено: {e}", e))
}

/// Записати копію поточних налаштувань (лише вибрані групи) у теку `dir`.
pub fn save(dir: &Path, name: &str, groups: &[&str], note: &str) -> Result<PathBuf, String> {
    if groups.is_empty() {
        return Err(crate::i18n::t("Не вибрано, що зберігати").into());
    }
    std::fs::create_dir_all(dir).map_err(|e| crate::tr!("Не вдалося створити теку копій: {}", crate::model::io_err(&e)))?;
    let mut v = extract(&current()?, groups);
    let meta = serde_json::json!({ "groups": groups, "note": note.trim(), "version": env!("CARGO_PKG_VERSION") });
    v.as_object_mut().unwrap().insert(META.into(), meta);
    let to = target(dir, name);
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(&to, text).map_err(|e| crate::tr!("Не вдалося зберегти копію: {}", crate::model::io_err(&e)))?;
    Ok(to)
}

/// Перевірити й записати нові налаштування (поточні перед цим зберігаються копією).
fn write_config(v: Value) -> Result<(), String> {
    serde_json::from_value::<crate::config::Config>(v.clone()).map_err(|e| crate::tr!("Файл налаштувань пошкоджено: {e}", e))?;
    let _ = crate::settings::export_backup();
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(crate::config::path(), text).map_err(|e| crate::tr!("Не вдалося записати teka.json: {}", crate::model::io_err(&e)))
}

/// Обчислити налаштування після відновлення (без запису): `replace_all` — узяти файл як є
/// (чого в ньому немає — типове), інакше — вибрані групи з копії поверх поточних.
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

/// Відновити з копії (далі — перезапуск програми).
pub fn restore(file: &Path, groups: &[&str], replace_all: bool) -> Result<(), String> {
    let b = read_json(file)?;
    if !replace_all && groups.is_empty() {
        return Err(crate::i18n::t("Не вибрано, що відновлювати").into());
    }
    write_config(restored(&current()?, &b, groups, replace_all))
}

/// Налаштування після скидання: типові, крім груп `keep` (їх лишаємо з поточних).
/// Вікно першого запуску після скидання не показується.
pub fn reset_value(cur: &Value, keep: &[&str]) -> Value {
    let defaults = serde_json::to_value(crate::config::Config::default()).unwrap_or(Value::Null);
    let mut v = merge(&defaults, cur, keep);
    if let Some(o) = v.as_object_mut() {
        o.insert("welcomed".into(), Value::Bool(true));
    }
    v
}

/// Скинути до заводських, лишивши вибрані групи (далі — перезапуск програми).
pub fn reset(keep: &[&str]) -> Result<(), String> {
    write_config(reset_value(&current()?, keep))
}

/// Скільки місця треба для портативної копії (exe + налаштування).
pub fn portable_size() -> u64 {
    let exe = std::env::current_exe().ok().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
    exe + crate::config::path().metadata().map_or(0, |m| m.len())
}

/// Портативна «Тека»: `dest\Teka\Teka.exe` і teka.json з вибраними групами поруч
/// (без груп — чиста «Тека»). Повертає шлях exe.
pub fn make_portable(dest: &Path, groups: &[&str]) -> Result<PathBuf, String> {
    let dir = dest.join("Teka");
    std::fs::create_dir_all(&dir).map_err(|e| crate::tr!("Не вдалося створити теку: {}", crate::model::io_err(&e)))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = dir.join("Teka.exe");
    std::fs::copy(&exe, &to).map_err(|e| crate::tr!("Не вдалося скопіювати програму: {}", crate::model::io_err(&e)))?;
    let cfg = dir.join("teka.json");
    if groups.is_empty() {
        let _ = std::fs::remove_file(&cfg);
    } else {
        let mut v = extract(&current()?, groups);
        if let Some(o) = v.as_object_mut() {
            // на іншому ПК налаштування цього вікна не підходять — розмір і місце вікна типові
            o.remove("window");
            o.remove("window_rect");
            o.remove("extra_windows");
            o.insert("welcomed".into(), Value::Bool(true));
            // автозапуск, фоновий режим і заміна Провідника стосуються цього ПК
            if let Some(n) = o.get_mut("nav").and_then(|n| n.as_object_mut()) {
                for k in ["autostart", "background", "desktop_dbl", "explorer_except_on", "explorer_except"] {
                    n.remove(k);
                }
            }
        }
        let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
        std::fs::write(&cfg, text).map_err(|e| crate::tr!("Не вдалося записати teka.json: {}", crate::model::io_err(&e)))?;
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
        // усі названі ключі справді є в Config / NavPrefs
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

        // повернути лише мітки: решта лишається поточною
        let cur = json!({"tabs": [["E:\\"], []], "labels": {}, "theme": {"dark": false}, "nav": {"lang": "uk", "label_defs": [[1]]}});
        let m = merge(&cur, &s, &["labels"]);
        assert_eq!(m["labels"], json!({"a": 1}));
        assert_eq!(m["tabs"], json!([["E:\\"], []]));
        assert_eq!(m["nav"]["lang"], "uk");
        assert_eq!(m["nav"]["label_defs"], json!([]));
        // група, якої немає в копії, стає типовою (ключ прибирається)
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
        // «замінити повністю»: службовий ключ не потрапляє в налаштування, решта — типова
        let r = restored(&s, &part, &[], true);
        assert!(r.get(META).is_none() && r.get("tabs").is_none() && r.get("filters").is_some());
        serde_json::from_value::<crate::config::Config>(r).unwrap();
        // часткове відновлення дає дійсні налаштування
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
        // без груп налаштувань немає — на іншому ПК чиста «Тека»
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
        // список пропускає чужі файли й читає опис і групи
        std::fs::write(dir.join("y.json"), r#"{"backup":{"groups":["tabs"],"note":"до змін"},"tabs":[[],[]]}"#).unwrap();
        let l = list(&dir);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].note, "до змін");
        assert_eq!(l[0].groups, vec!["tabs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
