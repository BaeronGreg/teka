//! Teka's own “Properties” window (0.41): name, type, sizes, dates, attributes, the program that opens the file,
//! removing the “from the internet” mark, SHA-256. Slow things (folder size, thumbnail, Windows properties, hash)
//! are worked out in background threads. The standard Windows window — with a button.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, vec2, Color32, RichText};

use crate::menuicons::Tone;
use crate::model::{fmt_size, fmt_time, plural};

pub enum PropOut {
    Close,
    Rename(PathBuf, String),
    Reveal(PathBuf),
    /// Set / clear attribute bits (through the operation queue — with undo).
    Attrs(PathBuf, u32, u32),
    Status(String),
}

#[derive(Default)]
struct Slow {
    on_disk: Option<u64>,
    dims: Option<String>,
    app: Option<String>,
    thumb: Option<(usize, usize, Vec<u8>, bool)>,
    /// Folder: size, files, folders, whether it is still being counted.
    total: u64,
    files: usize,
    dirs: usize,
    counting: bool,
    hash: Option<Result<String, String>>,
    hashing: bool,
    /// Drive (0.46.4): name, type, file system, space.
    drive: Option<crate::win::DriveInfo>,
    /// A shortcut, symbolic link or junction (0.46.12): what it points to.
    link: Option<(LinkKind, crate::win::ShortcutInfo)>,
}

/// What the window has to know before it can show anything.
struct Facts {
    md: Option<std::fs::Metadata>,
    blocked: bool,
    link: Option<(LinkKind, crate::win::ShortcutInfo)>,
}

impl Facts {
    fn of(path: &Path) -> Self {
        let md = std::fs::metadata(path).ok();
        let is_dir = md.as_ref().is_some_and(|m| m.is_dir());
        Facts { blocked: !is_dir && is_blocked(path), link: if path.parent().is_none() { None } else { reparse_link(path) }, md }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LinkKind {
    Shortcut,
    Symlink,
    Junction,
}

/// A symbolic link or junction: the type and target (without the prefix `\\?\`).
fn reparse_link(path: &Path) -> Option<(LinkKind, crate::win::ShortcutInfo)> {
    use std::os::windows::fs::MetadataExt;
    let md = std::fs::symlink_metadata(path).ok()?;
    if md.file_attributes() & 0x400 == 0 {
        return None;
    }
    let t = std::fs::read_link(path).ok()?;
    let t = t.to_string_lossy();
    let t = t.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).unwrap_or_else(|| t.strip_prefix(r"\\?\").unwrap_or(&t).to_string());
    // std takes junctions for symbolic links too — the type comes from the tag (dwReserved0 in FindFirstFileW)
    let kind = unsafe {
        use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
        let mut fd: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileW(crate::win::wide(path).as_ptr(), &mut fd);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            LinkKind::Symlink
        } else {
            FindClose(h);
            if fd.dwReserved0 == 0xA000_0003 { LinkKind::Junction } else { LinkKind::Symlink }
        }
    };
    Some((kind, crate::win::ShortcutInfo { target: t, is_path: true, ..Default::default() }))
}

pub struct PropWin {
    path: PathBuf,
    name: String,
    is_dir: bool,
    /// A drive root: instead of the folder size and dates — the space on the drive and Windows tools.
    drive: bool,
    type_name: String,
    size: u64,
    created: String,
    modified: String,
    accessed: String,
    attrs: u32,
    blocked: bool,
    slow: Arc<Mutex<Slow>>,
    /// The drive has said what the file is like.
    known: bool,
    /// Still being read: the file lies on a drive that takes its time.
    facts: Option<crate::win::Late<Facts>>,
    cancel: Arc<AtomicBool>,
    thumb: Option<egui::TextureHandle>,
    first: bool,
    /// “Default apps” was opened: 1 — waiting for Teka to lose the focus, 2 — to get it back; then read the program
    /// name again.
    app_changing: u8,
    /// A .lnk shortcut: the “Opens with” row is not shown.
    is_lnk: bool,
    /// Height of the cards' content in the previous frame: [left, right] of the first row, then of the second. Cards
    /// of one row stretch to the taller one — the borders and titles on the left and right are on the same level.
    card_h: [f32; 4],
}

impl Drop for PropWin {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

const RO: u32 = 0x1;
const HIDDEN: u32 = 0x2;

/// “46 864” — a number with spaces between groups of three digits.
pub fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

/// “45,8 КБ (46 864 байти)”.
pub fn size_text(b: u64) -> String {
    if b < 1024 {
        return plural(b as usize, crate::i18n::t("байт"), crate::i18n::t("байти"), crate::i18n::t("байтів"));
    }
    let (m10, m100) = (b % 10, b % 100);
    let word = if m10 == 1 && m100 != 11 {
        crate::i18n::t("байт")
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        crate::i18n::t("байти")
    } else {
        crate::i18n::t("байтів")
    };
    format!("{} ({} {word})", fmt_size(b), grouped(b))
}

fn zone_stream(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}:Zone.Identifier", p.display()))
}

/// Whether a file is marked as downloaded from the internet (the NTFS stream `Zone.Identifier`).
pub fn is_blocked(p: &Path) -> bool {
    std::fs::File::open(zone_stream(p)).is_ok()
}

/// Mark a file as downloaded from the internet.
pub fn block(p: &Path) -> std::io::Result<()> {
    std::fs::write(zone_stream(p), "[ZoneTransfer]\r\nZoneId=3\r\n")
}

pub fn unblock(p: &Path) -> Result<(), String> {
    std::fs::remove_file(zone_stream(p)).map_err(|e| crate::tr!("Не вдалося зняти позначку: {}", crate::model::io_err(&e)))
}

/// Name of the program Windows opens such files with.
fn assoc_app(path: &Path) -> Option<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_FRIENDLYAPPNAME};
    let ext = format!(".{}", path.extension()?.to_string_lossy());
    let assoc = crate::win::wide(&ext);
    let mut buf = vec![0u16; 260];
    let mut n = buf.len() as u32;
    unsafe {
        AssocQueryStringW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_FRIENDLYAPPNAME, PCWSTR(assoc.as_ptr()), PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut n).ok().ok()?;
    }
    let s = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]);
    (!s.is_empty()).then_some(s)
}

fn walk(dir: &Path, slow: &Mutex<Slow>, cancel: &AtomicBool, ctx: &egui::Context, tick: &mut u32) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if cancel.load(Relaxed) {
            return;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() && !ft.is_symlink() {
            slow.lock().unwrap_or_else(|e| e.into_inner()).dirs += 1;
            walk(&e.path(), slow, cancel, ctx, tick);
        } else {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            let mut s = slow.lock().unwrap_or_else(|e| e.into_inner());
            s.files += 1;
            s.total += len;
        }
        *tick += 1;
        if *tick % 2000 == 0 {
            ctx.request_repaint();
        }
    }
}

fn sha256(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| crate::model::io_err(&e))?;
    let mut h = crate::win::Hasher::new(3).ok_or(crate::i18n::t("SHA-256 недоступний"))?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Relaxed) {
            return Err(String::new());
        }
        let n = f.read(&mut buf).map_err(|e| crate::model::io_err(&e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]).ok_or(crate::i18n::t("помилка обчислення"))?;
    }
    let d = h.finish().ok_or(crate::i18n::t("помилка обчислення"))?;
    Ok(d.iter().map(|b| format!("{b:02x}")).collect())
}

impl PropWin {
    /// The file has got another name: until 0.59 the window showed the new one before that, and when it was taken, the buttons worked on
    /// the other file.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        if self.path == from {
            if !crate::win::gone(to) && crate::win::gone(from) {
                self.path = to.to_path_buf();
            }
            self.name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
    }

    pub fn new(path: PathBuf, ctx: &egui::Context) -> Self {
        let drive = path.parent().is_none();
        let q = path.clone();
        let facts = crate::win::Late::of(&[&path], move || Facts::of(&q));
        let slow = Arc::new(Mutex::new(Slow::default()));
        let mut w = PropWin {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned()),
            type_name: String::new(),
            size: 0,
            created: String::new(),
            modified: String::new(),
            accessed: String::new(),
            attrs: 0,
            blocked: false,
            is_dir: false,
            drive,
            path,
            slow,
            known: false,
            facts: Some(facts),
            cancel: Arc::new(AtomicBool::new(false)),
            thumb: None,
            first: true,
            app_changing: 0,
            is_lnk: false,
            card_h: [0.0; 4],
        };
        w.take_facts(ctx);
        w
    }

    /// The facts are here: fill in the window and start what takes longer.
    fn take_facts(&mut self, ctx: &egui::Context) {
        use std::os::windows::fs::MetadataExt;
        if self.facts.as_mut().is_none_or(|f| f.get().is_none()) {
            return;
        }
        let Some(crate::win::Late::Ready(Facts { md, blocked, link })) = self.facts.take() else { return };
        let md = md.as_ref();
        self.known = md.is_some();
        let (path, drive) = (self.path.clone(), self.drive);
        let is_dir = md.is_some_and(|m| m.is_dir());
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let is_lnk = !is_dir && ext == "lnk";
        self.type_name = crate::win::type_name(&ext, is_dir);
        self.size = md.map_or(0, |m| m.len());
        self.created = fmt_time(md.and_then(|m| m.created().ok()));
        self.modified = fmt_time(md.and_then(|m| m.modified().ok()));
        self.accessed = fmt_time(md.and_then(|m| m.accessed().ok()));
        self.attrs = md.map_or(0, |m| m.file_attributes());
        (self.blocked, self.is_dir, self.is_lnk) = (blocked, is_dir, is_lnk);
        {
            let mut s = self.slow.lock().unwrap_or_else(|e| e.into_inner());
            (s.counting, s.link) = (is_dir && !drive, link);
        }
        let (slow, cancel) = (self.slow.clone(), self.cancel.clone());
        {
            let (path, slow, cancel, ctx) = (path.clone(), slow.clone(), cancel.clone(), ctx.clone());
            std::thread::spawn(move || {
                crate::win::com_init();
                if drive {
                    let root = path.to_string_lossy().to_uppercase();
                    slow.lock().unwrap_or_else(|e| e.into_inner()).drive = crate::win::drives_known().into_iter().find(|d| d.root.to_string_lossy().to_uppercase() == root);
                }
                if is_lnk {
                    if let Some(info) = crate::win::read_shortcut(&path) {
                        slow.lock().unwrap_or_else(|e| e.into_inner()).link = Some((LinkKind::Shortcut, info));
                        ctx.request_repaint();
                    }
                }
                if !is_dir {
                    let on_disk = crate::win::size_on_disk(&path);
                    let app = assoc_app(&path);
                    let dims = crate::win::props_by_name(&path, &["System.Image.Dimensions"]).into_iter().next().flatten().map(|(t, _)| t.replace(['\u{202a}', '\u{202c}', '\u{200e}', '\u{200f}'], "")).filter(|t| !t.trim().is_empty());
                    let mut s = slow.lock().unwrap_or_else(|e| e.into_inner());
                    s.on_disk = on_disk;
                    s.app = app;
                    s.dims = dims;
                }
                ctx.request_repaint();
                let th = if is_dir { crate::win::thumbnail_or_icon(&path, 192) } else { {
                    let show = |t| {
                        slow.lock().unwrap_or_else(|e| e.into_inner()).thumb = t;
                        ctx.request_repaint();
                    };
                    crate::thumbs::of_file_wait(&path, 192, &cancel, show)
                } };
                slow.lock().unwrap_or_else(|e| e.into_inner()).thumb = th;
                ctx.request_repaint();
                if is_dir && !drive {
                    let mut tick = 0;
                    walk(&path, &slow, &cancel, &ctx, &mut tick);
                    slow.lock().unwrap_or_else(|e| e.into_inner()).counting = false;
                    ctx.request_repaint();
                }
            });
        }
    }

    fn start_hash(&self, ctx: &egui::Context) {
        let (path, slow, cancel, ctx) = (self.path.clone(), self.slow.clone(), self.cancel.clone(), ctx.clone());
        slow.lock().unwrap_or_else(|e| e.into_inner()).hashing = true;
        std::thread::spawn(move || {
            let r = sha256(&path, &cancel);
            let mut s = slow.lock().unwrap_or_else(|e| e.into_inner());
            s.hashing = false;
            s.hash = Some(r);
            drop(s);
            ctx.request_repaint();
        });
    }

    /// The window. `text_focus` — so that the name field does not lose the focus at the end of the frame.
    pub fn ui(&mut self, ctx: &egui::Context, text_focus: &mut bool) -> Option<PropOut> {
        let pl = crate::theme::pal();
        let mut out = None;
        let mut open = true;
        self.take_facts(ctx);
        if self.facts.is_some() {
            egui::Window::new(crate::tr!("Властивості — {}", self.name)).id(egui::Id::unique("prop-wait")).collapsible(false).resizable(false).default_pos(ctx.content_rect().center() - vec2(160.0, 60.0)).open(&mut open).show(ctx, |ui| {
                crate::app::dialog_style(ui);
                ui.set_width(320.0);
                ui.label(RichText::new(crate::pane::READING.t()).color(pl.dim));
            });
            return (!open).then_some(PropOut::Close);
        }
        if let Some((w, h, px, premul)) = self.slow.lock().unwrap_or_else(|e| e.into_inner()).thumb.take() {
            let img = if premul { egui::ColorImage::from_rgba_premultiplied([w, h], &px) } else { egui::ColorImage::from_rgba_unmultiplied([w, h], &px) };
            self.thumb = Some(ctx.load_texture("prop-thumb", img, egui::TextureOptions::LINEAR));
        }
        let focused = ctx.input(|i| i.focused);
        if self.app_changing == 1 && !focused {
            self.app_changing = 2;
        }
        if self.app_changing == 2 && focused {
            self.app_changing = 0;
            let (path, slow, ctx) = (self.path.clone(), self.slow.clone(), ctx.clone());
            std::thread::spawn(move || {
                crate::win::com_init();
                slow.lock().unwrap_or_else(|e| e.into_inner()).app = assoc_app(&path);
                ctx.request_repaint();
            });
        }
        let (on_disk, dims, app, total, files, dirs, counting, hash, hashing, drive_info, link) = {
            let s = self.slow.lock().unwrap_or_else(|e| e.into_inner());
            (s.on_disk, s.dims.clone(), s.app.clone(), s.total, s.files, s.dirs, s.counting, s.hash.clone(), s.hashing, s.drive.clone(), s.link.clone())
        };
        // the least height of the card in cell i is the height of the taller one of the pair in the previous frame
        let ch = self.card_h;
        let mins = [0, 1, 2, 3].map(|i: usize| ch[i].max(ch[i ^ 1]));
        let mut nat = [0.0f32; 4];
        let card = |ui: &mut egui::Ui, icon: &'static str, title: &str, id: &str, min_h: f32, body: &mut dyn FnMut(&mut egui::Ui)| -> f32 {
            ui.horizontal(|ui| {
                if let Some(t) = crate::menuicons::icon(ui.ctx(), icon, Tone::Text) {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(15.0, 15.0))).tint(pl.dim));
                }
                ui.label(RichText::new(title).strong());
            });
            egui::Frame::new().fill(pl.list_bg).stroke(egui::Stroke::new(1.0, pl.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let h = egui::Grid::new(id).num_columns(2).spacing(vec2(16.0, 11.0)).min_col_width(118.0).show(ui, |ui| body(ui)).response.rect.height();
                // set_min_height counts from the cursor after the content — stretch from the top of the card
                let top = ui.min_rect().top();
                ui.expand_to_include_y(top + min_h);
                h
            })
            .inner
        };
        let row = |ui: &mut egui::Ui, k: &str, v: &str| {
            ui.label(RichText::new(k).color(pl.dim));
            ui.add(egui::Label::new(v).truncate()).on_hover_text(v);
            ui.end_row();
        };
        let title = crate::tr!("Властивості — {}", self.path.file_name().map_or_else(|| self.path.to_string_lossy().trim_end_matches('\\').to_string(), |n| n.to_string_lossy().into_owned()));
        egui::Window::new(title).id(egui::Id::unique("prop-win")).collapsible(false).resizable(false).default_pos(ctx.content_rect().center() - vec2(360.0, 270.0)).open(&mut open).show(ctx, |ui| { crate::app::wide(ui, 744.0, |ui| crate::app::tall(ui, |ui| {
            ui.set_width(744.0);
            // buttons with a thin frame: on the window background Teka's ordinary buttons merge with it
            crate::app::dialog_style(ui);
            // the header: thumbnail, name, type and buttons
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(96.0, 96.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 6, pl.list_bg);
                if let Some(t) = &self.thumb {
                    let sz = t.size_vec2();
                    let k = (92.0 / sz.x).min(92.0 / sz.y).min(1.0);
                    let ir = egui::Rect::from_center_size(r.center(), sz * k);
                    ui.painter().image(t.id(), ir, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                let btn = |ui: &mut egui::Ui, icon: &'static str, text: &str| match crate::menuicons::icon(ui.ctx(), icon, Tone::Text) {
                    Some(t) => ui.add(egui::Button::image_and_text(egui::Image::new(egui::load::SizedTexture::new(t, vec2(15.0, 15.0))), text)),
                    None => ui.button(text),
                };
                ui.vertical(|ui| {
                    if self.drive {
                        let name = drive_info.as_ref().map_or_else(|| self.path.to_string_lossy().into_owned(), |d| d.name.clone());
                        ui.add(egui::Label::new(RichText::new(name).size(16.0)).truncate());
                        let mut sub = vec![drive_info.as_ref().map_or_else(|| crate::i18n::t("Диск").to_string(), |d| d.kind.type_name().to_string())];
                        if let Some(d) = drive_info.as_ref().filter(|d| d.total > 0) {
                            sub.push(crate::tr!("вільно {} з {}", fmt_size(d.free), fmt_size(d.total)));
                        }
                        ui.label(RichText::new(sub.join(" · ")).color(pl.dim));
                        ui.horizontal(|ui| {
                            if btn(ui, "folder-open", crate::i18n::t("Відкрити")).clicked() {
                                if let Err(e) = crate::win::open(&self.path) {
                                    out = Some(PropOut::Status(e));
                                }
                            }
                            if btn(ui, "copy", crate::i18n::t("Копіювати шлях")).clicked() {
                                ui.ctx().copy_text(self.path.to_string_lossy().into_owned());
                                out = Some(PropOut::Status(crate::i18n::t("Шлях скопійовано").into()));
                            }
                        });
                        return;
                    }
                    let e = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY).font(egui::FontId::proportional(16.0)).margin(vec2(8.0, 6.0)));
                    if e.has_focus() {
                        *text_focus = true;
                    }
                    let old = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if e.lost_focus() {
                        let new = self.name.trim().to_string();
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !new.is_empty() && new != old {
                            // (the window goes along when it is done: `renamed`)
                            out = Some(PropOut::Rename(self.path.clone(), new.clone()));
                        } else {
                            self.name = old;
                        }
                    }
                    let mut sub = vec![self.type_name.clone()];
                    if self.is_dir {
                        sub.push(if counting { format!("{}…", fmt_size(total)) } else { fmt_size(total) });
                    } else {
                        sub.push(if self.known { fmt_size(self.size) } else { crate::tr!("«{}» не відповідає", self.name) });
                    }
                    sub.extend(dims.clone());
                    ui.label(RichText::new(sub.join(" · ")).color(pl.dim));
                    ui.horizontal(|ui| {
                        if btn(ui, "folder-open", crate::i18n::t("Відкрити")).clicked() {
                            if let Err(e) = crate::win::open(&self.path) {
                                out = Some(PropOut::Status(e));
                            }
                        }
                        // the Windows window for choosing a program (the default program is there too, 0.46.8)
                        if !self.is_dir && btn(ui, "app-window", crate::i18n::t("Відкрити за допомогою…")).clicked() {
                            crate::win::choose_default_app(self.path.clone());
                        }
                        if btn(ui, "copy", crate::i18n::t("Копіювати шлях")).clicked() {
                            ui.ctx().copy_text(self.path.to_string_lossy().into_owned());
                            out = Some(PropOut::Status(crate::i18n::t("Шлях скопійовано").into()));
                        }
                        if btn(ui, "external-link", crate::i18n::t("Показати в теці")).clicked() {
                            out = Some(PropOut::Reveal(self.path.clone()));
                        }
                    });
                });
            });
            ui.add_space(8.0);
            if self.drive {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.columns(2, |c| {
                    let ui = &mut c[0];
                    nat[0] = card(ui, "hard-drive", crate::i18n::t("Місце на диску"), "prop-space", mins[0], &mut |ui| match &drive_info {
                        Some(d) if d.total > 0 => {
                            let used = d.total.saturating_sub(d.free);
                            let k = used as f32 / d.total as f32;
                            // short; the exact number of bytes is in the tooltip (a long line pushed the card onto
                            // its neighbour)
                            for (k, v) in [(crate::i18n::t("Зайнято"), used), (crate::i18n::t("Вільно"), d.free), (crate::i18n::t("Ємність"), d.total)] {
                                ui.label(RichText::new(k).color(pl.dim));
                                ui.label(fmt_size(v)).on_hover_text(size_text(v));
                                ui.end_row();
                            }
                            ui.label(RichText::new(format!("{:.0}%", k * 100.0)).color(pl.dim));
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().clamp(60.0, 180.0), 12.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 4, pl.line);
                            let fill = if k > 0.9 { pl.error } else { pl.accent };
                            ui.painter().rect_filled(egui::Rect::from_min_size(r.min, vec2(r.width() * k, r.height())), 4, fill);
                            ui.end_row();
                        }
                        Some(_) => {
                            ui.label(RichText::new(crate::i18n::t("Диск недоступний")).color(pl.dim));
                            ui.end_row();
                        }
                        None => {
                            ui.spinner();
                            ui.end_row();
                        }
                    });
                    let ui = &mut c[1];
                    nat[1] = card(ui, "info", crate::i18n::t("Загальне"), "prop-drive", mins[1], &mut |ui| {
                        let d = drive_info.as_ref();
                        row(ui, crate::i18n::t("Тип"), d.map_or("…", |d| d.kind.type_name()));
                        row(ui, crate::i18n::t("Файлова система"), d.map(|d| d.fs.as_str()).filter(|f| !f.is_empty()).unwrap_or("—"));
                        row(ui, crate::i18n::t("Шлях"), &self.path.to_string_lossy());
                    });
                    ui.add_space(8.0);
                    card(ui, "wrench", crate::i18n::t("Інструменти Windows"), "prop-tools", 0.0, &mut |ui| {
                        let letter = self.path.to_string_lossy().chars().next().unwrap_or('C');
                        if ui.button(crate::i18n::t("Очищення диска")).on_hover_text(crate::i18n::t("Видалити тимчасові та непотрібні файли Windows на цьому диску")).clicked() {
                            crate::win::run_verb("open", &crate::win::system_program("cleanmgr.exe").to_string_lossy(), &format!("/d {letter}"), None);
                        }
                        if ui.button(crate::i18n::t("Оптимізація")).on_hover_text(crate::i18n::t("Дефрагментація (HDD) або TRIM (SSD) — «Оптимізація дисків» Windows")).clicked() {
                            crate::win::run_verb("open", &crate::win::system_program("dfrgui.exe").to_string_lossy(), "", None);
                        }
                        ui.end_row();
                    });
                });
            } else {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.columns(2, |c| {
                let ui = &mut c[0];
                nat[0] = card(ui, "info", crate::i18n::t("Загальне"), "prop-general", mins[0], &mut |ui| {
                    let loc = self.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.label(RichText::new(crate::i18n::t("Розташування")).color(pl.dim));
                    if ui.add(egui::Label::new(RichText::new(&loc).color(pl.accent)).truncate().sense(egui::Sense::click())).on_hover_text(&loc).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        out = Some(PropOut::Reveal(self.path.clone()));
                    }
                    ui.end_row();
                    if self.is_dir {
                        let t = size_text(total);
                        row(ui, crate::i18n::t("Розмір"), &if counting { format!("{t}…") } else { t });
                        let inside = format!("{}, {}", plural(files, crate::i18n::t("файл"), crate::i18n::t("файли"), crate::i18n::t("файлів")), plural(dirs, crate::i18n::t("тека"), crate::i18n::t("теки"), crate::i18n::t("тек")));
                        row(ui, crate::i18n::t("Вміст"), &if counting { format!("{inside}…") } else { inside });
                    } else {
                        row(ui, crate::i18n::t("Розмір"), &if self.known { size_text(self.size) } else { "—".into() });
                        row(ui, crate::i18n::t("Розмір на диску"), &on_disk.map(size_text).unwrap_or_else(|| "…".into()));
                        if let Some(d) = &dims {
                            row(ui, crate::i18n::t("Розміри"), d);
                        }
                        if !self.is_lnk {
                        ui.label(RichText::new(crate::i18n::t("Відкривається в")).color(pl.dim));
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                // Windows 11 does not let programs set the default program (the choosing window has
                                // only “Just once”), hence “Settings → Default apps”
                                if ui.button(crate::i18n::t("Змінити…")).on_hover_text(crate::i18n::t("Параметри Windows → Програми за замовчуванням: уведіть розширення файлу (напр. .jpg) і виберіть програму")).clicked() {
                                    crate::win::run_verb("open", "ms-settings:defaultapps", "", None);
                                    self.app_changing = 1;
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    let a = app.clone().unwrap_or_else(|| "—".into());
                                    ui.add(egui::Label::new(&a).truncate()).on_hover_text(&a);
                                });
                            });
                        });
                        ui.end_row();
                        }
                    }
                });
                if let Some((kind, l)) = &link {
                    ui.add_space(8.0);
                    let head = match kind {
                        LinkKind::Shortcut => crate::i18n::t("Ярлик"),
                        LinkKind::Symlink => crate::i18n::t("Символьне посилання"),
                        LinkKind::Junction => crate::i18n::t("З'єднання (junction)"),
                    };
                    nat[2] = card(ui, "link", head, "prop-link", mins[2], &mut |ui| {
                        let tp = PathBuf::from(&l.target);
                        let kind = if l.is_path { crate::win::look(&tp) } else { None };
                        let found = kind.is_some_and(|k| k != crate::win::Kind::Nothing);
                        ui.label(RichText::new(crate::i18n::t("Об'єкт")).color(pl.dim));
                        if l.target.is_empty() {
                            ui.label("—");
                        } else if found {
                            if ui.add(egui::Label::new(RichText::new(&l.target).color(pl.accent)).truncate().sense(egui::Sense::click())).on_hover_text(crate::tr!("{}\n\nКлацніть, щоб показати в теці", l.target)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                out = Some(PropOut::Reveal(tp.clone()));
                            }
                        } else if kind == Some(crate::win::Kind::Nothing) {
                            let t = crate::tr!("{} (не знайдено)", l.target);
                            ui.add(egui::Label::new(RichText::new(&t).color(pl.error)).truncate()).on_hover_text(&t);
                        } else {
                            ui.add(egui::Label::new(&l.target).truncate()).on_hover_text(&l.target);
                        }
                        ui.end_row();
                        if !l.args.is_empty() {
                            row(ui, crate::i18n::t("Аргументи"), &l.args);
                        }
                        if !l.dir.is_empty() {
                            row(ui, crate::i18n::t("Робоча тека"), &l.dir);
                        }
                        if !l.comment.is_empty() {
                            row(ui, crate::i18n::t("Примітка"), &l.comment);
                        }
                        if found {
                            ui.label("");
                            if ui.button(crate::i18n::t("Показати об'єкт у теці")).clicked() {
                                out = Some(PropOut::Reveal(tp.clone()));
                            }
                            ui.end_row();
                        }
                    });
                }
                let ui = &mut c[1];
                nat[1] = card(ui, "clock", crate::i18n::t("Час"), "prop-time", mins[1], &mut |ui| {
                    row(ui, crate::i18n::t("Створено"), &self.created);
                    row(ui, crate::i18n::t("Змінено"), &self.modified);
                    row(ui, crate::i18n::t("Відкрито"), &self.accessed);
                });
                ui.add_space(8.0);
                nat[3] = card(ui, "sliders-horizontal", crate::i18n::t("Атрибути й безпека"), "prop-attrs", mins[3], &mut |ui| {
                    for (bit, label) in [(RO, crate::i18n::t("Лише читання")), (HIDDEN, crate::i18n::t("Прихований"))] {
                        let mut on = self.attrs & bit != 0;
                        if ui.checkbox(&mut on, label).changed() {
                            self.attrs ^= bit;
                            out = Some(PropOut::Attrs(self.path.clone(), if on { bit } else { 0 }, if on { 0 } else { bit }));
                        }
                        ui.label("");
                        ui.end_row();
                    }
                    if self.blocked {
                        ui.label(RichText::new(crate::i18n::t("Завантажено\nз інтернету")).color(pl.dim));
                        if ui.add_sized(vec2(ui.available_width(), 24.0), egui::Button::new(crate::i18n::t("Розблокувати"))).on_hover_text(crate::i18n::t("Зняти позначку Windows «файл з іншого комп'ютера»")).clicked() {
                            match unblock(&self.path) {
                                Ok(()) => self.blocked = false,
                                Err(e) => out = Some(PropOut::Status(e)),
                            }
                        }
                        ui.end_row();
                    }
                    if !self.is_dir {
                        ui.label(RichText::new("SHA-256").color(pl.dim));
                        match &hash {
                            Some(Ok(h)) => {
                                if ui.add(egui::Label::new(RichText::new(h).monospace().small()).truncate().sense(egui::Sense::click())).on_hover_text(crate::tr!("{h}\n\nКлацніть, щоб скопіювати", h)).clicked() {
                                    ui.ctx().copy_text(h.clone());
                                    out = Some(PropOut::Status(crate::i18n::t("SHA-256 скопійовано").into()));
                                }
                            }
                            Some(Err(e)) if !e.is_empty() => {
                                ui.label(RichText::new(e).color(pl.error));
                            }
                            _ if hashing => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(RichText::new(crate::i18n::t("обчислюється…")).color(pl.dim));
                                });
                            }
                            _ => {
                                if ui.add_sized(vec2(ui.available_width(), 24.0), egui::Button::new(crate::i18n::t("Обчислити"))).clicked() {
                                    self.start_hash(ui.ctx());
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(crate::i18n::t("Властивості Windows…")).clicked() {
                    crate::win::properties(&self.path);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::i18n::t("Закрити")).clicked() {
                        out = Some(PropOut::Close);
                    }
                });
            });
})) });
        self.first = false;
        if nat != self.card_h {
            self.card_h = nat;
            ctx.request_repaint();
        }
        if !open || (!*text_focus && crate::app::esc_closes(ctx)) {
            return Some(PropOut::Close);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_as_text() {
        assert_eq!(grouped(46864), "46\u{a0}864");
        assert_eq!(grouped(1234567), "1\u{a0}234\u{a0}567");
        assert_eq!(grouped(999), "999");
        assert_eq!(size_text(512), "512 байтів");
        assert_eq!(size_text(46864), "45,8 КБ (46\u{a0}864 байти)");
        assert_eq!(size_text(2048), "2,00 КБ (2\u{a0}048 байтів)");
    }

    #[test]
    fn unblock_and_hash() {
        let p = std::env::temp_dir().join(format!("teka-prop-test-{}.txt", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert!(!is_blocked(&p));
        // the “from the internet” mark is an NTFS stream; on another file system skip this part
        if std::fs::write(zone_stream(&p), b"[ZoneTransfer]\r\nZoneId=3\r\n").is_ok() {
            assert!(is_blocked(&p));
            unblock(&p).unwrap();
            assert!(!is_blocked(&p));
            assert_eq!(std::fs::read(&p).unwrap(), b"abc");
        }
        let h = sha256(&p, &AtomicBool::new(false)).unwrap();
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
    }
}
