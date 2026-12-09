//! Сценарії подій Rhai: запуск «Теки», вхід у теку активної панелі (0.31), зміна виділення (після
//! паузи 0,4 с) і завершення файлової операції (0.32), зміна активної вкладки й нові файли в показаній
//! теці (0.33). Тексти — `NavPrefs::ev_*`, вмикає `events_on`.

use super::*;

impl App {
    /// Перевірити події цього кадру (викликається з `window_body` після дій і перед сценаріями).
    pub(super) fn fire_events(&mut self, ctx: &egui::Context) {
        if !self.nav.events_on {
            self.ev_ops.clear();
            self.ev_new.clear();
            return;
        }
        // завершені операції — по одній за кадр, коли черга сценарію вільна
        if self.ev_started && self.script.is_empty() && !self.ev_ops.is_empty() {
            let (title, err, secs) = self.ev_ops.remove(0);
            if !self.nav.ev_op.trim().is_empty() {
                let data = vec![("title".to_string(), title.into()), ("ok".to_string(), err.is_empty().into()), ("error".to_string(), err.into()), ("secs".to_string(), (secs as f64).into())];
                let src = self.nav.ev_op.clone();
                self.run_rhai_event("op", crate::i18n::t("Подія «Операцію завершено»"), &src, data);
                return;
            }
        }
        self.select_event(ctx);
        if !self.ev_started {
            // чекаємо, поки завантажаться панелі, щоб `files()` бачив вміст
            if self.visible_panes().into_iter().any(|p| !self.tab(p).loaded) {
                return;
            }
            self.ev_started = true;
            self.remember_dirs();
            if !self.nav.ev_start.trim().is_empty() {
                let src = self.nav.ev_start.clone();
                self.run_rhai_event("start", crate::i18n::t("Подія «Запуск»"), &src, Vec::new());
            }
            return;
        }
        if self.tab_event() || self.new_files_event() {
            return;
        }
        let p = self.active;
        let key = (self.cur_win(), p);
        let Some(dir) = self.cur_dir(p) else { return };
        // поки вкладка вантажиться, теку не запам'ятовувати — інакше подія загубиться
        if !self.tab(p).loaded || !self.script.is_empty() {
            return;
        }
        let changed = self.ev_prev.get(&key).is_some_and(|d| *d != dir);
        if !self.ev_prev.contains_key(&key) || changed {
            self.ev_prev.insert(key, dir.clone());
        }
        // друга панель — лише запам'ятати
        if let Some(o) = self.cur_dir(1 - p) {
            self.ev_prev.insert((self.cur_win(), 1 - p), o);
        }
        if !changed || self.nav.ev_enter.trim().is_empty() {
            return;
        }
        if !self.ev_guard(crate::i18n::t("Вхід у теку")) {
            return;
        }
        let src = self.nav.ev_enter.clone();
        self.run_rhai_event("enter", crate::i18n::t("Подія «Вхід у теку»"), &src, Vec::new());
    }

    /// Захист від сценарію, що сам викликає свою подію щоразу: не більше 5 спрацювань за 2 с.
    fn ev_guard(&mut self, name: &str) -> bool {
        let now = std::time::Instant::now();
        self.ev_times.retain(|t| now.duration_since(*t).as_secs_f32() < 2.0);
        if self.ev_times.len() >= 5 {
            self.status(crate::tr!("Подія «{name}»: забагато спрацювань поспіль — пропущено", name));
            return false;
        }
        self.ev_times.push(now);
        true
    }

    /// Подія «вкладка» (0.33): активною стала інша вкладка (і під час перемикання панелі).
    fn tab_event(&mut self) -> bool {
        let p = self.active;
        let key = (self.cur_win(), self.tab(p).uid);
        let prev = self.ev_tab.replace(key);
        // перший кадр або інше вікно — лише запам'ятати
        if prev.is_none_or(|(w, uid)| w != key.0 || uid == key.1) || self.nav.ev_tab.trim().is_empty() {
            return false;
        }
        if !self.tab(p).loaded || !self.ev_guard(crate::i18n::t("Вкладка")) {
            // вкладка ще вантажиться — спробувати в наступному кадрі
            if !self.tab(p).loaded {
                self.ev_tab = prev;
            }
            return false;
        }
        let pane = &self.panes[p];
        let data = vec![
            ("index".to_string(), (pane.active as i64).into()),
            ("count".to_string(), (pane.tabs.len() as i64).into()),
            ("pane".to_string(), (p as i64).into()),
        ];
        let src = self.nav.ev_tab.clone();
        self.run_rhai_event("tab", crate::i18n::t("Подія «Вкладка»"), &src, data);
        true
    }

    /// Подія «нові файли» (0.33): після перечитування теки (зміни на диску) в ній є шляхи, яких не було.
    fn new_files_event(&mut self) -> bool {
        if self.ev_new.is_empty() {
            return false;
        }
        if self.nav.ev_new.trim().is_empty() {
            self.ev_new.clear();
            return false;
        }
        // шукаємо завантажену вкладку з цією текою в будь-якому вікні
        let mut found: Option<(usize, Vec<PathBuf>)> = None;
        'outer: for (i, (d, old)) in self.ev_new.iter().enumerate() {
            for pane in all_panes!(self) {
                if let Some(t) = pane.tabs.get(pane.active).filter(|t| t.loaded && t.loc.dir() == Some(d.as_path())) {
                    let new: Vec<PathBuf> = t.entries.iter().filter(|e| !old.contains(&e.path)).map(|e| e.path.clone()).collect();
                    found = Some((i, new));
                    break 'outer;
                }
            }
        }
        let Some((i, new)) = found else { return false };
        let (dir, _) = self.ev_new.remove(i);
        if new.is_empty() || !self.ev_guard(crate::i18n::t("Нові файли")) {
            return false;
        }
        let files: rhai::Array = new.iter().map(|p| rhai::Dynamic::from(p.to_string_lossy().into_owned())).collect();
        let data = vec![("dir".to_string(), dir.to_string_lossy().into_owned().into()), ("files".to_string(), files.into())];
        let src = self.nav.ev_new.clone();
        self.run_rhai_event("new", crate::i18n::t("Подія «Нові файли»"), &src, data);
        true
    }

    fn remember_dirs(&mut self) {
        for p in 0..2 {
            if let Some(d) = self.cur_dir(p) {
                self.ev_prev.insert((self.cur_win(), p), d);
            }
        }
    }

    fn run_rhai_event(&mut self, event: &str, label: &str, src: &str, data: Vec<(String, rhai::Dynamic)>) {
        let src = if src.trim_start().starts_with("#rhai") { src.to_string() } else { format!("#rhai\n{src}") };
        self.run_rhai_with(label, &src, event, data);
    }

    /// Подія «виділення змінилося»: спрацьовує, коли виділення не змінюється 0,4 с (не на кожну стрілку).
    fn select_event(&mut self, ctx: &egui::Context) {
        if self.nav.ev_select.trim().is_empty() || !self.ev_started {
            return;
        }
        use std::hash::{Hash, Hasher};
        let p = self.active;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut sel: Vec<&PathBuf> = self.tab(p).selected.iter().collect();
        sel.sort();
        sel.hash(&mut h);
        let key = (self.cur_win(), p, h.finish());
        let now = std::time::Instant::now();
        match &mut self.ev_sel {
            Some((k, _, _)) if *k == key => {}
            slot => {
                // перший кадр (або інша панель) — лише запам'ятати
                let fresh = slot.as_ref().is_some_and(|(k, _, _)| k.0 == key.0 && k.1 == key.1);
                *slot = Some((key, now, !fresh));
                ctx.request_repaint_after(std::time::Duration::from_millis(450));
                return;
            }
        }
        let Some((_, t, fired)) = &mut self.ev_sel else { return };
        if *fired || now.duration_since(*t).as_millis() < 400 || !self.script.is_empty() {
            if !*fired {
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            }
            return;
        }
        *fired = true;
        let n = self.tab(p).selected.len();
        let src = self.nav.ev_select.clone();
        self.run_rhai_event("select", crate::i18n::t("Подія «Виділення»"), &src, vec![("count".to_string(), (n as i64).into())]);
    }
}
