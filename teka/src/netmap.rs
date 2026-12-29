//! The “Map network drive” and “Disconnect network drives” windows in Teka's style (0.48). Windows itself asks for
//! the password (`WNetAddConnection3W`) — Teka does not see it. Everything that waits for the network is in
//! background threads.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Key, RichText, ScrollArea, TextEdit, Ui};

use crate::i18n::t;
use crate::win;

/// What to do with the window after a frame.
pub enum Out {
    Close,
    /// Disconnect drives; `true` — even when files are open on them.
    Unmap(Vec<PathBuf>, bool),
}

/// Result of background work: `None` — still running.
type Slot<T> = Arc<Mutex<Option<T>>>;

fn run<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Slot<T> {
    let slot: Slot<T> = Arc::new(Mutex::new(None));
    let s = slot.clone();
    std::thread::spawn(move || {
        win::com_init();
        let r = f();
        *s.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        win::wake();
    });
    slot
}

/// Take the ready result (and remove the work).
fn take<T>(job: &mut Option<Slot<T>>) -> Option<T> {
    let r = job.as_ref()?.lock().unwrap_or_else(|e| e.into_inner()).take();
    if r.is_some() {
        *job = None;
    }
    r
}

/// An address as people type it → `\\server\folder`: quotes, `/`, `smb://`, without `\\` at the start. A server
/// alone is fine too (`\\server`); `None` — it is not a network address.
pub fn normalize(s: &str) -> Option<String> {
    let s = s.trim().trim_matches('"').trim().replace('/', "\\");
    let s = match s.get(..4) {
        Some(p) if p.eq_ignore_ascii_case("smb:") => &s[4..],
        _ => &s[..],
    };
    let body = s.trim_matches('\\');
    if body.is_empty() || body.contains(':') || body.starts_with(['?', '.']) || body.split('\\').any(|x| x.trim().is_empty()) {
        return None;
    }
    Some(format!(r"\\{body}"))
}

/// Whether the address has a folder, not just a server.
fn has_share(p: &str) -> bool {
    p.trim_start_matches('\\').contains('\\')
}

fn error(ui: &mut Ui, e: &str) {
    ui.add(egui::Label::new(RichText::new(e).color(crate::theme::pal().error)).wrap());
}

type Found = Result<Vec<(String, PathBuf)>, String>;

/// The connection window.
pub struct MapDlg {
    letters: Vec<char>,
    letter: char,
    path: String,
    /// Connect when signing in to Windows.
    keep: bool,
    /// Sign in with a different account.
    other: bool,
    first: bool,
    err: Option<String>,
    job: Option<Slot<std::io::Result<()>>>,
    /// “Browse…”: computers of the network or folders of a server.
    search: Option<Slot<Found>>,
    found: Option<Found>,
}

impl MapDlg {
    pub fn new(share: Option<&Path>) -> Self {
        let letters = win::free_letters();
        MapDlg {
            letter: letters.first().copied().unwrap_or('Z'),
            letters,
            path: share.map(|p| p.to_string_lossy().trim_end_matches('\\').to_string()).unwrap_or_default(),
            keep: true,
            other: false,
            first: true,
            err: None,
            job: None,
            search: None,
            found: None,
        }
    }

    /// Folders of the server from the field or, if it is empty, computers of the network.
    fn browse(&mut self) {
        let srv = normalize(&self.path).map(|p| format!(r"\\{}", p[2..].split('\\').next().unwrap_or("")));
        self.found = None;
        self.err = None;
        self.search = Some(run(move || {
            let v = crate::network::list(srv.as_deref())?;
            let v: Vec<_> = v.into_iter().filter(|e| srv.is_some() || crate::network::is_server_root(&e.path)).map(|e| (e.name, e.path)).collect();
            if v.is_empty() {
                return Err(t("Комп'ютерів у мережі не знайдено. Введіть адресу самі, напр. \\\\192.168.0.10\\Фото").to_string());
            }
            Ok(v)
        }));
    }

    fn connect(&mut self) {
        let Some(p) = normalize(&self.path).filter(|p| has_share(p)) else {
            self.err = Some(t("Вкажіть сервер і теку: \\\\сервер\\тека").into());
            return;
        };
        self.err = None;
        let (l, keep, other, owner) = (self.letter, self.keep, self.other, win::active_window());
        self.job = Some(run(move || {
            let r = win::map_drive(l, &p, keep, other, owner);
            if r.is_ok() {
                win::push_open_error(crate::tr!("Підключено мережевий диск {}:", l));
            }
            r
        }));
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<Out> {
        ui.set_width(440.0);
        match take(&mut self.job) {
            Some(Ok(())) => return Some(Out::Close),
            Some(Err(e)) if e.raw_os_error() == Some(1223) => {} // the sign-in window was closed — stay here
            Some(Err(e)) => self.err = Some(map_err(&e)),
            None => {}
        }
        if let Some(r) = take(&mut self.search) {
            self.found = Some(r);
        }
        let mut out = None;
        let (mut go, mut browse) = (false, false);
        let busy = self.job.is_some();
        if self.letters.is_empty() {
            error(ui, t("Вільних літер дисків немає."));
        }
        ui.add_enabled_ui(!busy, |ui| {
            egui::Grid::new("net-map").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                ui.label(t("Літера диска:"));
                egui::ComboBox::from_id_salt("net-letter").width(70.0).selected_text(format!("{}:", self.letter)).show_ui(ui, |ui| {
                    for l in &self.letters {
                        ui.selectable_value(&mut self.letter, *l, format!("{l}:"));
                    }
                });
                ui.end_row();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(t("Тека:"));
                    crate::app::help_mark(ui, t("Адреса спільної теки в мережі: \\\\ім'я-комп'ютера\\тека, напр. \\\\server\\photos. Кнопка «Огляд…» шукає комп'ютери й теки сама."));
                });
                ui.horizontal(|ui| {
                    let r = ui.add(TextEdit::singleline(&mut self.path).hint_text(t("\\\\сервер\\тека")).desired_width(260.0));
                    if std::mem::take(&mut self.first) {
                        r.request_focus();
                    }
                    if r.changed() {
                        self.err = None;
                    }
                    go |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    browse |= ui.add_enabled(self.search.is_none(), egui::Button::new(t("Огляд…"))).on_hover_text(t("Спільні теки сервера з поля; якщо поле порожнє — комп'ютери в мережі")).clicked();
                });
                ui.end_row();
            });
            if self.search.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(t("Пошук у мережі…"));
                });
            }
            let mut pick = None;
            match &self.found {
                Some(Ok(v)) => {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ScrollArea::vertical().id_salt("net-found").max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                            for (name, path) in v {
                                let p = path.to_string_lossy();
                                if ui.selectable_label(normalize(&self.path).is_some_and(|x| x.eq_ignore_ascii_case(&p)), name).on_hover_text(&*p).clicked() {
                                    pick = Some(p.trim_end_matches('\\').to_string());
                                }
                            }
                        });
                    });
                }
                Some(Err(e)) => error(ui, e),
                None => {}
            }
            if let Some(p) = pick {
                // a computer — show its folders at once
                browse |= !has_share(&p);
                self.path = p;
                self.err = None;
            }
            crate::app::close_lines(ui);
            ui.checkbox(&mut self.keep, t("Підключати під час входу у Windows"));
            ui.checkbox(&mut self.other, t("Увійти під іншим іменем")).on_hover_text(t("Ім'я й пароль спитає Windows"));
        });
        if let Some(e) = &self.err {
            error(ui, e);
        }
        let can = !busy && !self.letters.is_empty() && !self.path.trim().is_empty();
        match crate::app::dialog_buttons(ui, Some((t("   Підключити   "), can)), t("Скасувати"), |ui| {
            if busy {
                ui.spinner();
                ui.weak(t("Підключення…"));
            }
        }) {
            Some(true) => go = true,
            Some(false) => out = Some(Out::Close),
            None => {}
        }
        if browse {
            self.browse();
        }
        if go && !busy && !self.letters.is_empty() {
            self.connect();
        }
        out
    }
}

fn map_err(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(1219) => t("До цього сервера вже є підключення під іншим іменем. Відключіть його диски й спробуйте знову.").into(),
        Some(85) => t("Ця літера вже зайнята").into(),
        _ => crate::model::io_err(e),
    }
}

/// A drive in the disconnect window.
struct Row {
    root: PathBuf,
    name: String,
    state: Option<&'static str>,
    on: bool,
}

/// The disconnect window.
pub struct UnmapDlg {
    rows: Vec<Row>,
    err: Option<String>,
    /// Files are open on the drive — offer to disconnect anyway.
    in_use: bool,
    job: Option<Slot<Vec<(PathBuf, std::io::Result<()>)>>>,
}

impl UnmapDlg {
    pub fn new() -> Self {
        let mut d = UnmapDlg { rows: Vec::new(), err: None, in_use: false, job: None };
        d.reload();
        if let [one] = &mut d.rows[..] {
            one.on = true;
        }
        d
    }

    fn reload(&mut self) {
        let on: Vec<PathBuf> = self.rows.iter().filter(|r| r.on).map(|r| r.root.clone()).collect();
        self.rows = win::drives_known()
            .into_iter()
            .filter(|d| d.kind == win::DriveKind::Network)
            .map(|d| Row { state: win::net_drive_state(&d.root), on: on.contains(&d.root), name: d.name, root: d.root })
            .collect();
    }

    /// Start disconnecting (before this `App` takes its tabs off these drives).
    pub fn start(&mut self, roots: Vec<PathBuf>, force: bool) {
        self.err = None;
        self.in_use = false;
        self.job = Some(run(move || {
            roots
                .into_iter()
                .map(|r| {
                    let x = win::unmap_drive(&r, force);
                    (r, x)
                })
                .collect()
        }));
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Option<Out> {
        ui.set_width(400.0);
        if let Some(res) = take(&mut self.job) {
            self.reload();
            let bad: Vec<_> = res.into_iter().filter_map(|(r, x)| x.err().map(|e| (r, e))).collect();
            if bad.is_empty() {
                return Some(Out::Close);
            }
            self.in_use = bad.iter().any(|(_, e)| win::drive_in_use(e));
            let line = |(r, e): &(PathBuf, std::io::Error)| {
                let why = if win::drive_in_use(e) { t("на диску відкриті файли").to_string() } else { crate::model::io_err(e) };
                format!("{} — {why}", r.to_string_lossy().trim_end_matches('\\'))
            };
            self.err = Some(bad.iter().map(line).collect::<Vec<_>>().join("\n"));
        }
        let busy = self.job.is_some();
        let mut out = None;
        if self.rows.is_empty() {
            ui.weak(t("Мережевих дисків немає."));
        }
        ui.add_enabled_ui(!busy, |ui| {
            ScrollArea::vertical().id_salt("net-unmap").max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                for r in &mut self.rows {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut r.on, &r.name).changed() {
                            self.in_use = false;
                            self.err = None;
                        }
                        if let Some(s) = r.state {
                            ui.weak(s);
                        }
                    });
                }
            });
        });
        if let Some(e) = &self.err {
            error(ui, e);
        }
        if self.in_use {
            ui.weak(t("Закрийте файли або відключіть диск усе одно — незбережені зміни в них буде втрачено."));
        }
        let sel: Vec<PathBuf> = self.rows.iter().filter(|r| r.on).map(|r| r.root.clone()).collect();
        let go = if self.in_use { t("   Відключити все одно   ") } else { t("   Відключити   ") };
        let ok = (!self.rows.is_empty()).then_some((go, !busy && !sel.is_empty()));
        let cancel = if self.rows.is_empty() { t("Закрити") } else { t("Скасувати") };
        match crate::app::dialog_buttons(ui, ok, cancel, |ui| {
            if busy {
                ui.spinner();
            }
        }) {
            Some(true) => out = Some(Out::Unmap(sel, self.in_use)),
            Some(false) => out = Some(Out::Close),
            None => {}
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let n = |s| normalize(s);
        assert_eq!(n(r"\\nas\фото").as_deref(), Some(r"\\nas\фото"));
        assert_eq!(n(" \"//nas/фото/\" ").as_deref(), Some(r"\\nas\фото"));
        assert_eq!(n("smb://192.168.0.10/Фото/2026").as_deref(), Some(r"\\192.168.0.10\Фото\2026"));
        assert_eq!(n(r"192.168.0.10\c$").as_deref(), Some(r"\\192.168.0.10\c$"));
        assert_eq!(n(r"\\nas").as_deref(), Some(r"\\nas"));
        for bad in ["", "  ", r"\\", r"C:\Windows", "ftp://x/y", r"\\?\C:\x", r"\\nas\\x", "ф"] {
            assert!(n(bad).is_none() || bad == "ф", "{bad}");
        }
        assert!(has_share(r"\\nas\x") && !has_share(r"\\nas"));
    }
}
