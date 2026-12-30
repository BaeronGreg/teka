//! The preview pane: information about the selected file, an image/thumbnail, text.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, RichText, ScrollArea, Ui};

use crate::model::{attrs_str, fmt_size, fmt_time, Entry};
use crate::thumbs::{mtime_key, Thumbs};

const TEXT_EXT: &[&str] = &[
    "txt", "md", "log", "ini", "cfg", "conf", "json", "xml", "yaml", "yml", "toml", "csv", "tsv", "html", "htm", "css",
    "js", "ts", "jsx", "tsx", "rs", "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "lua", "rb", "php", "sh",
    "bat", "cmd", "ps1", "psm1", "sql", "srt", "ass", "nfo", "reg", "gitignore", "properties", "gradle", "vue",
];
const MAX_TEXT: u64 = 256 * 1024;

enum Text {
    /// The text, whether it is cut, its encoding, the bytes if it was only guessed, whether it was chosen by hand.
    Shown { text: String, cut: bool, page: u32, raw: Vec<u8>, by_hand: bool },
    Binary,
    Failed(String),
}

#[derive(Default)]
pub struct Viewer {
    cache: Option<(PathBuf, Option<SystemTime>, Text)>,
    /// Metadata (Windows properties) of the selected file.
    props: Option<(PathBuf, Option<SystemTime>, Vec<(String, String)>)>,
    /// Editing metadata: the file, the initial values, the changed values.
    edit: Option<(PathBuf, Vec<String>, Vec<String>)>,
    /// A Windows preview handler (PDF, Office…) and an error for the file.
    host: Option<crate::preview::PreviewHost>,
    /// A document drawn by Teka: the file, its time, when it was selected and its view (None — not opened yet).
    own: Option<(std::path::PathBuf, u64, std::time::Instant, Option<crate::docview::DocView>)>,
    host_err: Option<(PathBuf, String)>,
    still: crate::preview::Still,
    before: crate::preview::Before,
    /// Reads the window did not wait for: the drive is waking up or the file is big (0.44.19).
    text_rx: Option<Reading<Text>>,
    props_rx: Option<Reading<Vec<(String, String)>>>,
    /// A file and whether it is inside of an archive.
    arc: Option<(PathBuf, bool)>,
    /// Whether a file really is on disk (not in an archive or on a server).
    real: Option<(PathBuf, bool)>,
    /// Whether a file needs a handler (a cache of the registry lookup).
    wanted: Option<(PathBuf, bool)>,
    /// Whether Teka draws the document itself (a cache of the registry lookup too).
    ours: Option<(PathBuf, bool)>,
    /// The handler was shown in this frame.
    used: bool,
    /// The button “Enter the password…” was pressed: for this archive and file.
    pub ask_key: Option<(PathBuf, PathBuf)>,
}

type Reading<T> = (PathBuf, Option<SystemTime>, std::sync::mpsc::Receiver<T>);

/// Read in the background, waiting at most `win::DISK_WAIT`. `None` — still being read; the next frames ask the same
/// read instead of starting a new one.
fn read_bg<T: Send + 'static>(slot: &mut Option<Reading<T>>, e: &Entry, work: impl FnOnce(&Path) -> T + Send + 'static) -> Option<T> {
    use std::sync::mpsc::TryRecvError;
    if let Some((p, m, rx)) = slot {
        if *p == e.path && *m == e.modified {
            return match rx.try_recv() {
                Ok(v) => {
                    *slot = None;
                    Some(v)
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    *slot = None;
                    None
                }
            };
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let path = e.path.clone();
    std::thread::spawn(move || {
        crate::win::com_init();
        let _ = tx.send(work(&path));
        crate::win::wake();
    });
    match rx.recv_timeout(crate::win::DISK_WAIT) {
        Ok(v) => {
            *slot = None;
            Some(v)
        }
        Err(_) => {
            *slot = Some((e.path.clone(), e.modified, rx));
            None
        }
    }
}

/// A request to save metadata: the file, the new values (index of the field, value), the old values (for undo).
pub struct MetaSave {
    pub path: PathBuf,
    pub vals: Vec<(usize, String)>,
    pub old: Vec<(usize, String)>,
}

impl Viewer {
    pub fn ui(&mut self, ui: &mut Ui, e: Option<&Entry>, thumbs: &mut Thumbs, dir_size_pending: bool, text_focus: &mut bool, overlay: bool) -> Option<MetaSave> {
        let Some(e) = e else {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.weak(crate::i18n::t("Виберіть файл, щоб переглянути його")));
            return None;
        };
        let mut save = None;
        // the same width with and without the scroll bar: while the properties were being read, the bar came and went,
        // and the document changed its width each time
        let width = ui.available_width() - ui.spacing().scroll.allocated_width();
        ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.set_max_width(width);
            ui.add(egui::Label::new(RichText::new(&e.name).strong().size(16.0)).wrap());
            ui.add_space(4.0);
            let w = ui.available_width();
            let is_text = !e.is_dir && (TEXT_EXT.contains(&e.ext.as_str()) || (e.ext.is_empty() && e.size < MAX_TEXT));

            if self.real.as_ref().is_none_or(|r| r.0 != e.path) {
                // on a sleeping drive check in the next frames
                let p = e.path.clone();
                let r = if crate::win::is_net_path(&p) { Some(true) } else if crate::win::is_slow_path(&p) { crate::win::quick(&e.path, move || p.exists()) } else { Some(p.exists()) };
                self.real = r.map(|r| (e.path.clone(), r));
            }
            // a file in an archive with a password
            if let Some(arc) = crate::arckey::holder(&e.path) {
                ui.add_space(8.0);
                ui.label(crate::i18n::t("Файл зашифровано."));
                if ui.button(crate::i18n::t("Ввести пароль…")).clicked() {
                    self.ask_key = Some((arc, e.path.clone()));
                }
                return;
            }
            let real = self.real.as_ref().is_some_and(|r| r.1);
            // a document Teka draws itself (PDF, Word, Excel, Markdown)
            if self.ours.as_ref().is_none_or(|(p, _)| p != &e.path) {
                self.ours = Some((e.path.clone(), crate::docview::draws_document(&e.path)));
            }
            // in an archive too: `docview::open` reads it from there
            let packed = !real && !e.is_dir && self.packed(&e.path);
            let own = !e.is_dir && (real || packed) && self.ours.as_ref().is_some_and(|o| o.1);
            if !own {
                self.own = None;
            }
            // a document with a Windows handler (PDF, Office…) — the real preview
            let doc = !own && (!is_text || matches!(e.ext.as_str(), "md" | "markdown" | "html" | "htm")) && !e.is_dir && real && {
                if self.wanted.as_ref().is_none_or(|(p, _)| p != &e.path) {
                    self.wanted = Some((e.path.clone(), crate::preview::wanted(&e.path)));
                }
                self.wanted.as_ref().is_some_and(|w| w.1)
            };
            if own {
                let time = mtime_key(e.modified);
                if self.own.as_ref().is_none_or(|o| o.0 != e.path || o.1 != time) {
                    self.own = Some((e.path.clone(), time, std::time::Instant::now(), None));
                }
                let h = (ui.available_height() * 0.62).max(280.0);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
                if let Some((path, _, since, view)) = &mut self.own {
                    // with an arrow held down files pass by: only the one it stops at is opened
                    match std::time::Duration::from_millis(150).checked_sub(since.elapsed()) {
                        Some(left) if view.is_none() => ui.ctx().request_repaint_after(left),
                        _ => {
                            let v = view.get_or_insert_with(|| crate::docview::open(path));
                            let on = ui.visuals().panel_fill;
                            ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt("own-doc"), |ui| {
                                ui.shrink_clip_rect(rect);
                                // (the keys belong to the list of files)
                                v.ui(ui, std::ptr::null_mut(), true, on);
                            });
                        }
                    }
                }
                ui.add_space(6.0);
            } else if doc && self.host_err.as_ref().is_none_or(|(p, _)| p != &e.path) {
                let h = (ui.available_height() * 0.62).max(280.0);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
                let vis = rect.intersect(ui.clip_rect());
                let ppp = ui.ctx().pixels_per_point();
                let r = [(vis.min.x * ppp) as i32, (vis.min.y * ppp) as i32, (vis.max.x * ppp) as i32, (vis.max.y * ppp) as i32];
                let ask = self.host.as_ref().is_none_or(|hst| hst.path != e.path) && crate::preview::needs_yes(&e.path);
                if ask {
                    self.host = None;
                    crate::preview::ask_yes(ui, rect, &e.path);
                } else if self.host.as_ref().is_none_or(|hst| hst.path != e.path) {
                    self.before.take(self.host.take());
                    let main = crate::system::main_window();
                    if !main.is_null() {
                        self.host = Some(crate::preview::PreviewHost::open(main, &e.path, r));
                    }
                }
                if let Some(hst) = &mut self.host {
                    hst.place(r);
                    hst.show(!overlay && vis.height() > 20.0);
                    hst.uncover(ui.ctx(), Some(vis));
                    let state = hst.state();
                    let picture = state == crate::preview::State::Loading && self.still.draw(ui, &e.path, vis, r);
                    self.before.frame(ui.ctx(), r, overlay || vis.height() <= 20.0, picture);
                    self.used = true;
                    match state {
                        crate::preview::State::Ready => {
                            self.still.clear();
                            self.before.clear();
                            let on = ui.visuals().panel_fill;
                            hst.bar(ui, vis, on);
                        }
                        crate::preview::State::Loading if picture => {}
                        crate::preview::State::Loading if !hst.slow(ui.ctx()) => {}
                        crate::preview::State::Loading => {
                            // painted, not placed: `put` moved everything below the document
                            egui::Spinner::new().paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(28.0)));
                        }
                        crate::preview::State::Failed(er) => {
                            self.host_err = Some((e.path.clone(), er));
                            self.host = None;
                            ui.ctx().request_repaint();
                        }
                    }
                }
                ui.add_space(6.0);
            } else if !is_text && !(packed && !crate::imaging::is_image(&e.path)) {
                // (no picture for other files in an archive: the wheel turned without end)
                let px = (w * ui.ctx().pixels_per_point()).clamp(64.0, 768.0) as u32;
                let px = px.next_power_of_two().min(1024);
                match thumbs.get(&e.path, px, mtime_key(e.modified)) {
                    Some((id, size)) => {
                        let ppp = ui.ctx().pixels_per_point();
                        let mut s = size / ppp;
                        if s.x > w {
                            s *= w / s.x;
                        }
                        if s.y > 520.0 {
                            s *= 520.0 / s.y;
                        }
                        ui.vertical_centered(|ui| ui.image(egui::load::SizedTexture::new(id, s)));
                    }
                    // no picture will come: no wheel without end
                    None if thumbs.none(&e.path, px, mtime_key(e.modified)) => {}
                    None => {
                        ui.add_space(8.0);
                        ui.vertical_centered(|ui| ui.add(egui::Spinner::new()));
                    }
                }
                ui.add_space(6.0);
            }

            {
                // rows “name: value”; long values are cut so that the pane does not widen
                let row = |ui: &mut Ui, k: &str, v: String| {
                    ui.horizontal(|ui| {
                        crate::app::label_in(ui, [72.0, 18.0], egui::Label::new(RichText::new(k).color(crate::theme::pal().dim)));
                        ui.add(egui::Label::new(v.as_str()).truncate()).on_hover_text(v.as_str());
                    });
                };
                row(ui, crate::i18n::t("Тип"), e.type_name.clone());
                let size = match e.size_val() {
                    Some(s) => crate::tr!("{} ({} байт)", fmt_size(s), group_digits(s)),
                    None if dir_size_pending => crate::i18n::t("обчислюється…").into(),
                    None => "—".into(),
                };
                row(ui, crate::i18n::t("Розмір"), size);
                row(ui, crate::i18n::t("Змінено"), fmt_time(e.modified));
                row(ui, crate::i18n::t("Створено"), fmt_time(e.created));
                let a = attrs_str(e.attrs);
                if !a.is_empty() {
                    row(ui, crate::i18n::t("Атрибути"), a);
                }
                if let Some(p) = e.path.parent() {
                    row(ui, crate::i18n::t("Тека"), p.to_string_lossy().into_owned());
                }
            }

            // Windows metadata: image dimensions, camera, duration, artist, author…
            if real {
                let fresh = matches!(&self.props, Some((p, m, _)) if p == &e.path && *m == e.modified);
                if !fresh {
                    self.props = read_bg(&mut self.props_rx, e, crate::win::file_properties).map(|v| (e.path.clone(), e.modified, v));
                    if self.props.is_none() {
                        ui.add_space(4.0);
                        ui.weak(crate::pane::READING.t());
                    }
                }
                // do not repeat what is already shown above and service “noise” (Windows writes the apostrophe as ’)
                const SKIP: &[&str] = &[
                    "Ім'я", "Назва елемента", "Ім'я файлу", "Ім'я папки", "Розмір", "Тип елемента", "Тип", "Тип файлів",
                    "Розширення файлу", "Дата змінення", "Дата створення", "Дата доступу", "Дата звернення", "Дата",
                    "Вміст створено", "Атрибути", "Шлях до папки", "Папка", "Шлях", "Розташування", "Розташування папки",
                    "Комп'ютер", "Спільний ресурс", "Стан спільного доступу", "Вид", "Дата імпортування",
                ];
                let list: Vec<&(String, String)> = self.props.iter().flat_map(|p| p.2.iter())
                    .filter(|(n, v)| !SKIP.contains(&n.replace('\u{2019}', "'").as_str()) && !v.starts_with('{'))
                    .collect();
                if !list.is_empty() {
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(RichText::new(crate::tr!("Властивості ({})", list.len())).strong())
                        .id_salt("viewer-props")
                        .default_open(true)
                        .show(ui, |ui| {
                            for (k, v) in list {
                                ui.horizontal(|ui| {
                                    crate::app::label_in(ui, [120.0, 18.0], egui::Label::new(RichText::new(k).color(crate::theme::pal().dim)).truncate());
                                    ui.add(egui::Label::new(v.as_str()).truncate()).on_hover_text(v.as_str());
                                });
                            }
                        });
                }
                if !e.is_dir && self.props.is_some() {
                    save = self.meta_editor(ui, &e.path, text_focus);
                }
            }

            if is_text && !doc && !own {
                ui.separator();
                let fresh = matches!(&self.cache, Some((p, m, _)) if p == &e.path && *m == e.modified);
                if !fresh {
                    self.cache = read_bg(&mut self.text_rx, e, load_text).map(|t| (e.path.clone(), e.modified, t));
                }
                match self.cache.as_mut().map(|c| &mut c.2) {
                    None => {
                        ui.weak(crate::pane::READING.t());
                    }
                    Some(Text::Shown { text, cut, page, raw, by_hand }) => {
                        if !raw.is_empty() {
                            let clicked = crate::textenc::button(ui, *page, *by_hand);
                            if let Some(to) = crate::textenc::change(clicked, &e.path, *page, *by_hand) {
                                let auto = crate::textenc::decode(raw, crate::textenc::of_console(&e.path)).filter(|_| to.is_none());
                                (*text, *page) = match (auto, to) {
                                    (Some(d), _) => (d.text, d.page),
                                    (_, p) => (crate::textenc::read(raw, p.unwrap_or(*page)), p.unwrap_or(*page)),
                                };
                                *by_hand = to.is_some();
                            }
                        }
                        ui.add(egui::Label::new(RichText::new(text.as_str()).monospace().size(12.5)).wrap());
                        if *cut {
                            ui.weak(crate::tr!("… показано перші {}", fmt_size(MAX_TEXT)));
                        }
                    }
                    Some(Text::Binary) => {
                        ui.weak(crate::i18n::t("Двійковий файл — текст не показується"));
                    }
                    Some(Text::Failed(err)) => {
                        ui.colored_label(crate::theme::pal().error, err);
                    }
                }
            }
        });
        save
    }

    /// Whether the file is inside of an archive (asked once per file: it looks at the drive).
    /// Reads the file anew: there is a password now.
    pub fn forget(&mut self) {
        (self.cache, self.own, self.text_rx) = (None, None, None);
    }

    fn packed(&mut self, p: &Path) -> bool {
        if self.arc.as_ref().is_none_or(|a| a.0 != p) {
            self.arc = Some((p.to_path_buf(), crate::archive::virtual_parts(p).is_some()));
        }
        self.arc.as_ref().is_some_and(|a| a.1)
    }

    /// At the end of a frame: remove the handler's window if it was not shown (the pane is hidden, another file).
    pub fn end_frame(&mut self) {
        if !std::mem::take(&mut self.used) {
            self.host = None;
            self.before.clear();
        }
    }

    /// The fields “Title / Tags / Rating…” with a “Save” button.
    fn meta_editor(&mut self, ui: &mut Ui, path: &Path, text_focus: &mut bool) -> Option<MetaSave> {
        let mut out = None;
        egui::CollapsingHeader::new(RichText::new(crate::i18n::t("Змінити властивості")).strong())
            .id_salt("viewer-meta-edit")
            .default_open(false)
            .show(ui, |ui| {
                if self.edit.as_ref().is_none_or(|(p, _, _)| p != path) {
                    let v = crate::win::read_meta(path);
                    self.edit = Some((path.to_path_buf(), v.clone(), v));
                }
                let (_, orig, cur) = self.edit.as_mut().unwrap();
                for (i, (name, _, _, kind)) in crate::win::META_FIELDS.iter().enumerate() {
                    ui.horizontal(|ui| {
                        crate::app::label_in(ui, [72.0, 20.0], egui::Label::new(RichText::new(name.t()).color(crate::theme::pal().dim)));
                        if *kind == 2 {
                            let n: u32 = cur[i].parse().unwrap_or(0);
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for s in 1..=5u32 {
                                let on = s <= n;
                                let (name, c) = if on { ("star-filled", crate::theme::pal().accent) } else { ("star", crate::theme::pal().dim) };
                                let star = match crate::menuicons::icon_color(ui.ctx(), name, c) {
                                    Some(t) => egui::Button::image(egui::Image::new(egui::load::SizedTexture::new(t, egui::vec2(16.0, 16.0)))),
                                    None => egui::Button::new("*"),
                                };
                                if ui.add(star.frame(false)).on_hover_text(crate::tr!("{s} з 5 (повторний клік — прибрати)", s)).clicked() {
                                    cur[i] = if n == s { String::new() } else { s.to_string() };
                                }
                            }
                        } else {
                            let hint = if *kind == 1 { crate::i18n::t("через «;»") } else { "" };
                            let r = ui.add(egui::TextEdit::singleline(&mut cur[i]).hint_text(hint).desired_width(ui.available_width()));
                            if r.has_focus() {
                                *text_focus = true;
                            }
                        }
                    });
                }
                let changed: Vec<(usize, String)> = cur
                    .iter()
                    .zip(orig.iter())
                    .enumerate()
                    .filter(|(_, (c, o))| c.trim() != o.trim() && !(c.trim().is_empty() && *o == "0"))
                    .map(|(i, (c, _))| (i, c.trim().to_string()))
                    .collect();
                ui.horizontal(|ui| {
                    if ui.add_enabled(!changed.is_empty(), egui::Button::new(crate::i18n::t("Зберегти"))).clicked() {
                        out = Some(MetaSave { path: path.to_path_buf(), vals: changed.clone(), old: changed.iter().map(|(i, _)| (*i, orig[*i].clone())).collect() });
                    }
                    if ui.add_enabled(!changed.is_empty(), egui::Button::new(crate::i18n::t("Скасувати"))).clicked() {
                        *cur = orig.clone();
                    }
                });
            });
        if out.is_some() {
            // after saving read the values from the file again
            self.edit = None;
            self.props = None;
        }
        out
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{202F}');
        }
        out.push(c);
    }
    out
}

fn load_text(p: &Path) -> Text {
    let mut buf = Vec::new();
    // a file in an archive has no place on the drive: “path not found” until 0.58
    if let Some((arc, inner)) = crate::archive::virtual_parts(p) {
        // it is unpacked into memory as a whole
        if crate::archive::size_of(&arc, &inner).is_some_and(|n| n > 64 << 20) {
            return Text::Failed(crate::i18n::t("Файл завеликий для перегляду.").into());
        }
        match crate::archive::read_bytes(&arc, &inner) {
            Ok(b) => buf = b,
            Err(e) => return Text::Failed(e),
        }
    } else {
        let read = std::fs::File::open(p).and_then(|f| f.take(MAX_TEXT + 1).read_to_end(&mut buf));
        if let Err(e) = read {
            return Text::Failed(crate::model::io_err(&e));
        }
    }
    let cut = buf.len() as u64 > MAX_TEXT;
    buf.truncate(MAX_TEXT as usize);
    // cut in the middle of a letter it would not be UTF-8 any more
    if let Err(e) = std::str::from_utf8(&buf) {
        if cut && e.error_len().is_none() {
            buf.truncate(e.valid_up_to());
        }
    }
    match crate::textenc::decode(&buf, crate::textenc::of_console(p)) {
        Some(d) => Text::Shown { text: d.text, cut, page: d.page, raw: if d.guessed { buf } else { Vec::new() }, by_hand: false },
        None => Text::Binary,
    }
}
