//! Files that are not images in the built-in viewer: documents — through Windows preview handlers (PDF, Office,
//! HTML…), text and code — our own view with line numbers, Markdown — our own simple renderer with pictures (`mdpics`).

use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat, Ui};

/// Extensions Teka shows itself.
pub const TEXT_EXT: &[&str] = &[
    "txt", "md", "markdown", "log", "ini", "cfg", "conf", "json", "xml", "yaml", "yml", "toml", "csv", "tsv", "css", "js", "ts", "jsx", "tsx",
    "rs", "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "lua", "rb", "php", "sh", "bat", "cmd", "ps1", "psm1", "sql", "srt", "ass",
    "nfo", "reg", "gitignore", "properties", "gradle", "vue", "html", "htm",
];

const MAX_TEXT: usize = 4 << 20;
/// Longer texts are drawn row by row: the layout of the whole text was built in every frame (0.49.5).
const BIG_TEXT: usize = 128 << 10;
/// The font family of bold text (`setup_style`); in tests without it bold is drawn as usual text.
pub const BOLD: &str = "bold";
pub static HAS_BOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// Sizes of Markdown: those of GitHub, which other viewers follow too.
const MD_TEXT: f32 = 16.0;
/// Between paragraphs, tables, lists and pictures.
const MD_GAP: f32 = 16.0;
/// In longer Markdown the blocks out of view are not laid out.
const LONG_MD: usize = 32 << 10;
/// A longer line is shown in several rows.
const MAX_ROW: usize = 1000;

/// A row of a big text: where it is in the text (bytes) and the number of the line (0 — the line goes on).
pub struct Row {
    start: u32,
    end: u32,
    line: u32,
}

fn split_rows(text: &str) -> Vec<Row> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let from = line.as_ptr() as usize - text.as_ptr() as usize;
        let (mut a, mut no) = (0, i as u32 + 1);
        loop {
            // the length in characters is never more than in bytes: short lines are not counted
            let b = if line.len() - a <= MAX_ROW { line.len() } else { line[a..].char_indices().nth(MAX_ROW).map_or(line.len(), |c| a + c.0) };
            out.push(Row { start: (from + a) as u32, end: (from + b) as u32, line: no });
            (a, no) = (b, 0);
            if a >= line.len() {
                break;
            }
        }
    }
    out
}

/// The first `MAX_TEXT` bytes, without half of a letter at the end: otherwise the whole text stopped being UTF-8 and
/// was shown in the wrong encoding.
fn head(data: &[u8]) -> &[u8] {
    if data.len() <= MAX_TEXT {
        return data;
    }
    let b = &data[..MAX_TEXT];
    match std::str::from_utf8(b) {
        Err(e) if e.error_len().is_none() => &b[..e.valid_up_to()],
        _ => b,
    }
}

pub enum DocView {
    /// A Windows handler: the file (a temporary copy for archives) and the host window.
    Host { file: PathBuf, host: Option<crate::preview::PreviewHost>, error: Option<String>, still: crate::preview::Still, before: crate::preview::Before },
    /// `rows` — the pieces of a big text (only the visible ones are drawn), empty for a small one; `cut` — the file is
    /// longer than what is shown. `page` — the encoding; `raw` — the bytes when it was only guessed: another one may be chosen.
    Text { page: u32, raw: Vec<u8>, by_hand: bool, text: String, markdown: bool, lines: usize, rows: Vec<Row>, cut: bool, pics: crate::mdpics::Pics },
    /// Hex view: only the visible rows are read (in chunks of 64 KB).
    Hex { src: HexSrc, size: u64, cache_off: u64, cache: Vec<u8> },
    Error(String),
    /// A document that needs a preview of another program, and there is none here; what was pressed.
    NoViewer { why: Option<String>, pressed: Option<Instead> },
    /// A PDF drawn by Teka; it is opened in the first frame.
    Pdf { src: Option<crate::pdfview::Source>, pdf: Option<crate::pdfview::Pdf>, dark: bool, slides: bool },
    /// Word and Excel files read and drawn by Teka.
    Office { file: PathBuf, doc: crate::office::Office, dark: bool },
    /// The file is being extracted from an archive in the background: in a big solid archive this takes seconds
    /// (0.46.1).
    Loading { path: PathBuf, hex: bool, rx: std::sync::mpsc::Receiver<Result<Fetched, String>> },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Instead {
    /// Open with the usual program of Windows.
    Program,
    Hex,
}

/// The file to show: where it is (a temporary copy for an archive) and the content, if already read.
pub enum Fetched {
    /// A file of an archive: its copy for other programs and its bytes.
    Packed(PathBuf, Vec<u8>),
    /// The beginning of a text on a drive that takes its time.
    Head(Vec<u8>),
    /// The length of a file for the hex view.
    Long(u64),
}

/// Get a file out of an archive in the background.
fn fetch(path: &Path, hex: bool, arc: PathBuf, inner: String) -> DocView {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(fetch_now(&p, hex, &arc, &inner));
        crate::win::wake();
    });
    DocView::Loading { path: path.to_path_buf(), hex, rx }
}

fn fetch_now(path: &Path, hex: bool, arc: &Path, inner: &str) -> Result<Fetched, String> {
    // do not extract a big file for which there is no view at all
    let shown = hex || TEXT_EXT.contains(&ext_of(path).as_str()) || draws(&ext_of(path)) || crate::preview::handler_clsid(path).is_some();
    if !shown && crate::archive::size_of(arc, inner).is_some_and(|n| n as usize > MAX_TEXT * 4) {
        return Err(crate::i18n::t("Немає перегляду для цього типу файлів").into());
    }
    let b = crate::archive::read_bytes(arc, inner)?;
    if hex {
        return Ok(Fetched::Packed(path.to_path_buf(), b));
    }
    let dir = crate::archive::temp_dir("teka-view");
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join(path.file_name().unwrap_or_default());
    let _ = std::fs::write(&f, &b);
    if crate::propwin::is_blocked(arc) {
        crate::virtdrop::mark(&f);
    }
    Ok(Fetched::Packed(f, b))
}

/// The source for hex: a file on disk or bytes from an archive.
pub enum HexSrc {
    File(PathBuf),
    Mem(Vec<u8>),
}

const HEX_CHUNK: u64 = 64 << 10;

/// Hex view of any file (and of a file in an archive).
pub fn hex(path: &Path) -> DocView {
    match crate::archive::virtual_parts(path) {
        Some((arc, inner)) => fetch(path, true, arc, inner),
        None if crate::win::is_slow_path(path) => {
            let p = path.to_path_buf();
            later(path, true, move || std::fs::metadata(&p).map(|m| Fetched::Long(m.len())).map_err(|e| crate::model::io_err(&e)))
        }
        None => match std::fs::metadata(path) {
            Ok(m) => DocView::Hex { src: HexSrc::File(path.to_path_buf()), size: m.len(), cache_off: u64::MAX, cache: Vec::new() },
            Err(e) => DocView::Error(crate::model::io_err(&e)),
        },
    }
}

/// A hex row: the offset, 16 bytes in hexadecimal (a space in the middle) and the text (ASCII, others — “.”).
pub fn hex_line(off: u64, b: &[u8]) -> (String, String, String) {
    let mut h = String::with_capacity(50);
    for i in 0..16 {
        if i == 8 {
            h.push(' ');
        }
        match b.get(i) {
            Some(x) => h.push_str(&format!("{x:02X} ")),
            None => h.push_str("   "),
        }
    }
    let t: String = b.iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '.' }).collect();
    (format!("{off:08X}"), h, t)
}

/// Bytes [off, off+len) with a cache of chunks.
fn hex_read<'a>(src: &'a HexSrc, cache_off: &mut u64, cache: &'a mut Vec<u8>, off: u64, len: u64) -> &'a [u8] {
    match src {
        HexSrc::Mem(b) => {
            let a = (off as usize).min(b.len());
            &b[a..(a + len as usize).min(b.len())]
        }
        HexSrc::File(p) => {
            if off < *cache_off || off + len > *cache_off + cache.len() as u64 {
                use std::io::{Seek, SeekFrom};
                let start = off / HEX_CHUNK * HEX_CHUNK;
                let want = (off + len - start).div_ceil(HEX_CHUNK) * HEX_CHUNK;
                let q = p.clone();
                let read = move || {
                    let mut b = Vec::new();
                    if let Ok(mut f) = std::fs::File::open(&q) {
                        if f.seek(SeekFrom::Start(start)).is_ok() {
                            let _ = f.take(want).read_to_end(&mut b);
                        }
                    }
                    b
                };
                // a server that is silent: empty rows, and they are asked for again when it speaks
                let got = if crate::win::is_slow_path(p) { crate::win::quick(p, read) } else { Some(read()) };
                let Some(got) = got else { return &[] };
                *cache = got;
                *cache_off = start;
            }
            let a = ((off - *cache_off) as usize).min(cache.len());
            &cache[a..(a + len as usize).min(cache.len())]
        }
    }
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_md(p: &Path) -> bool {
    matches!(ext_of(p).as_str(), "md" | "markdown")
}

/// Whether the built-in viewer can show a file.
pub fn viewable(p: &Path) -> bool {
    crate::imaging::is_image(p) || draws(&ext_of(p)) || crate::preview::handler_clsid(p).is_some()
}

/// Width of the Word document column in the viewer, points: an A4 page (794) plus margins.
const PAGE_W: f32 = 880.0;

/// Groups of documents for the choice “in Teka or with the Windows program” (0.44.8): (key, name, extensions).
/// Extensions of `TEXT_EXT` that are not here are “Text and code”; everything else the viewer can do is “Other”.
pub const DOC_GROUPS: &[(&str, crate::i18n::TextKey, &[&str])] = &[
    ("md", k!("Markdown"), &["md", "markdown"]),
    ("text", k!("Текст і код"), &[]),
    ("html", k!("Веб-сторінки"), &["html", "htm", "mht", "mhtml"]),
    ("pdf", k!("PDF"), &["pdf"]),
    ("word", k!("Документи Word"), &["doc", "docx", "docm", "dot", "dotx", "rtf", "odt"]),
    ("excel", k!("Таблиці Excel"), &["xls", "xlt", "xlsx", "xlsm", "xlsb", "csv", "ods"]),
    ("ppt", k!("Презентації PowerPoint"), &["ppt", "pptx", "pptm", "pps", "ppsx", "ppsm", "pot", "potx", "odp"]),
    ("other", k!("Інші"), &[]),
];

/// Key of the document group by the extension.
pub fn doc_group(ext: &str) -> &'static str {
    if let Some(g) = DOC_GROUPS.iter().find(|g| g.2.contains(&ext)) {
        return g.0;
    }
    if TEXT_EXT.contains(&ext) {
        "text"
    } else {
        "other"
    }
}

/// The list of extensions from a settings field (“md; .txt, *.log”) — lowercase, without “*.” and “.”.
pub fn ext_set(s: &str) -> Vec<String> {
    s.split(|c: char| c == ';' || c == ',' || c.is_whitespace())
        .map(|x| x.trim().trim_start_matches('*').trim_start_matches('.').to_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

/// An explicit choice for an extension: Some(true) — always in Teka, Some(false) — always with the Windows program.
pub fn forced(nav: &crate::config::NavPrefs, p: &Path) -> Option<bool> {
    let e = ext_of(p);
    if e.is_empty() {
        return None;
    }
    if ext_set(&nav.ext_windows).contains(&e) {
        Some(false)
    } else if ext_set(&nav.ext_teka).contains(&e) {
        Some(true)
    } else {
        None
    }
}

/// A double click on a file (not a photo or an archive) opens the built-in viewer, not the Windows program.
pub fn open_in_teka(nav: &crate::config::NavPrefs, p: &Path) -> bool {
    if let Some(b) = forced(nav, p) {
        return b;
    }
    nav.view_docs
        && !crate::imaging::is_image(p)
        && !crate::archive::is_archive(p)
        && !runs_on_open(p)
        && !nav.doc_windows.iter().any(|g| g == doc_group(&ext_of(p)))
        && viewable(p)
}

/// Files that Windows runs on a double click (scripts, .reg): a double click runs them instead of opening them in
/// the built-in viewer (0.44.3); to view — Shift+Enter.
pub const RUN_EXT: &[&str] = &["bat", "cmd", "reg", "vbs", "vbe", "wsf"];

pub fn runs_on_open(p: &Path) -> bool {
    RUN_EXT.contains(&ext_of(p).as_str())
}

/// `NavPrefs::doc_handler`: a document is opened from many places, also in the background.
static BY_OTHERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn set_by_others(groups: &[String]) {
    *BY_OTHERS.lock().unwrap_or_else(|e| e.into_inner()) = groups.to_vec();
}

/// Whether Teka can draw the file itself.
pub fn draws(ext: &str) -> bool {
    TEXT_EXT.contains(&ext) || matches!(ext, "pdf" | "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" | "doc" | "dot" | "xls" | "xlt" | "ppt" | "pps" | "pot")
}

/// A document (not usual text) that will be drawn by Teka: by the choice in the settings, or as there is nothing else for it.
pub fn draws_document(path: &Path) -> bool {
    let ext = ext_of(path);
    let group = doc_group(&ext);
    draws(&ext) && ext != "csv" && matches!(group, "md" | "pdf" | "word" | "excel" | "ppt") && !(BY_OTHERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|g| g == group) && crate::preview::handler_clsid(path).is_some())
}

/// Groups with a choice between Teka and the preview of another program.
pub fn has_choice(group: &str) -> bool {
    matches!(group, "md" | "html" | "pdf" | "word" | "excel" | "ppt")
}

/// Prepare the view of a file that is not an image.
pub fn open(path: &Path) -> DocView {
    // a file from an archive: text — from memory, the rest — into a temporary folder for the handler
    match crate::archive::virtual_parts(path) {
        Some((arc, inner)) => fetch(path, false, arc, inner),
        None if crate::win::is_slow_path(path) && reads_text(path) => {
            let p = path.to_path_buf();
            later(path, false, move || head_of(&p).map(Fetched::Head))
        }
        None => build(path, path.to_path_buf(), None),
    }
}

/// Read beside the window; an ordinary answer comes in this very frame.
fn later(path: &Path, hex: bool, work: impl FnOnce() -> Result<Fetched, String> + Send + 'static) -> DocView {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        crate::win::wake();
    });
    match rx.recv_timeout(crate::win::DISK_WAIT) {
        Ok(r) => got(path, hex, r),
        Err(_) => DocView::Loading { path: path.to_path_buf(), hex, rx },
    }
}

fn got(path: &Path, hex: bool, r: Result<Fetched, String>) -> DocView {
    match r {
        Err(e) => DocView::Error(e),
        Ok(Fetched::Packed(_, b)) if hex => DocView::Hex { size: b.len() as u64, src: HexSrc::Mem(b), cache_off: 0, cache: Vec::new() },
        Ok(Fetched::Packed(real, b)) => build(path, real, Some((b, false))),
        Ok(Fetched::Head(b)) => build(path, path.to_path_buf(), Some((b, true))),
        Ok(Fetched::Long(size)) => DocView::Hex { src: HexSrc::File(path.to_path_buf()), size, cache_off: u64::MAX, cache: Vec::new() },
    }
}

/// Whether `build` would read this file as a text.
fn reads_text(path: &Path) -> bool {
    let ext = ext_of(path);
    let handler = crate::preview::handler_clsid(path).is_some();
    let group = doc_group(&ext);
    let others = handler && (!draws(&ext) || has_choice(group) && ext != "csv" && BY_OTHERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|g| g == group));
    !others && (ext == "csv" || !matches!(group, "pdf" | "ppt" | "word" | "excel")) && (TEXT_EXT.contains(&ext.as_str()) || !handler)
}

/// No more than is shown: a log of several gigabytes was read into memory whole.
fn head_of(real: &Path) -> Result<Vec<u8>, String> {
    let text_ext = TEXT_EXT.contains(&ext_of(real).as_str());
    match std::fs::metadata(real) {
        Ok(m) if m.len() as usize > MAX_TEXT * 4 && !text_ext => Err(crate::i18n::t("Немає перегляду для цього типу файлів").into()),
        _ => std::fs::File::open(real)
            .and_then(|f| {
                let mut b = Vec::new();
                f.take(MAX_TEXT as u64 + 1).read_to_end(&mut b).map(|_| b)
            })
            .map_err(|e| crate::model::io_err(&e)),
    }
}

/// `bytes` — the contents, and whether they are only the beginning of a file that lies on a drive.
fn build(path: &Path, real: PathBuf, bytes: Option<(Vec<u8>, bool)>) -> DocView {
    let ext = ext_of(path);
    let text_ext = TEXT_EXT.contains(&ext.as_str());
    let has_handler = crate::preview::handler_clsid(&real).is_some();
    // what cannot be drawn here goes to the preview of another program; the rest — by the choice in the settings. Usual text
    // is always ours: with a handler a .csv would open in Excel's
    let group = doc_group(&ext);
    let prefer_handler = has_handler && (!draws(&ext) || has_choice(group) && ext != "csv" && BY_OTHERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|g| g == group));
    if prefer_handler {
        return DocView::Host { file: real, host: None, error: None, still: Default::default(), before: Default::default() };
    }
    let slides = group == "ppt" && draws(&ext);
    if ext == "pdf" || slides {
        let src = bytes.map_or_else(|| real.clone().into(), |b| b.0.into());
        return DocView::Pdf { src: Some(src), pdf: None, dark: crate::preview::darkens(path), slides };
    }
    if draws(&ext) && matches!(group, "word" | "excel") && ext != "csv" {
        return DocView::Office { file: real.clone(), doc: crate::office::Office::open(real, bytes.map(|b| b.0), group == "excel"), dark: crate::preview::darkens(path) };
    }
    // PDF and Office without a preview: their bytes say nothing to anybody
    if !has_handler && matches!(doc_group(&ext), "pdf" | "word" | "excel" | "ppt") && ext != "csv" {
        return DocView::NoViewer { why: None, pressed: None };
    }
    if text_ext || !has_handler {
        let from_disk = bytes.as_ref().is_none_or(|b| b.1);
        let data = match bytes {
            Some(b) => b.0,
            None => match head_of(&real) {
                Ok(b) => b,
                Err(e) => return DocView::Error(e),
            },
        };
        let cut = head(&data);
        // .bat/.cmd in the console encoding (OEM), not ANSI — otherwise Cyrillic turns into gibberish
        return match crate::textenc::decode(cut, crate::textenc::of_console(path)) {
            Some(d) => {
                let (t, page, raw) = (d.text, d.page, if d.guessed { cut.to_vec() } else { Vec::new() });
                let big = t.len() > BIG_TEXT;
                let markdown = is_md(path) && t.len() < 8 * BIG_TEXT;
                DocView::Text { page, raw, by_hand: false, lines: t.lines().count(), rows: if big && !markdown { split_rows(&t) } else { Vec::new() }, markdown, cut: data.len() > MAX_TEXT, text: t, pics: if from_disk { crate::mdpics::Pics::beside(path) } else { Default::default() } }
            }
            // a text extension with binary content — in hex: the Windows handler (Excel for .csv) does not draw such
            // a file, and the window stayed white
            None => hex(path),
        };
    }
    DocView::Host { file: real, host: None, error: None, still: Default::default(), before: Default::default() }
}

/// Why a PDF or slides cannot be shown.
pub fn pdf_fault(e: &crate::pdfview::Reason) -> String {
    use crate::pdfview::Reason;
    match e {
        Reason::Read(e) => e.clone(),
        Reason::Password => crate::i18n::t("Файл захищено паролем.").into(),
        Reason::TooBig => crate::i18n::t("Файл завеликий для перегляду.").into(),
        Reason::Empty | Reason::Damaged(_) => crate::i18n::t("Файл пошкоджено — показати його не вдалося.").into(),
        Reason::NoRenderer(_) => crate::i18n::t("У Windows немає переглядача для цього типу файлів.").into(),
    }
}

/// The same for Word and Excel; None — it is something else.
pub fn office_fault(e: crate::office::Why) -> Option<String> {
    use crate::office::Why;
    match e {
        Why::Other => None,
        Why::Password => Some(crate::i18n::t("Файл захищено паролем.").to_string()),
        Why::TooBig => Some(crate::i18n::t("Файл завеликий для перегляду.").to_string()),
        Why::Damaged => Some(crate::i18n::t("Файл пошкоджено — показати його не вдалося.").to_string()),
        Why::Read(e) => Some(e),
    }
}

fn rows_of(n: usize) -> String {
    crate::model::plural(n, crate::i18n::t("рядок"), crate::i18n::t("рядки"), crate::i18n::t("рядків"))
}

impl DocView {
    /// The viewer leaves this document for another file.
    pub fn leave(&mut self) {
        if let DocView::Host { host: Some(h), .. } = self {
            h.no_wait();
        }
    }

    /// The next document in the same window: the one before stays on the screen until this one is ready.
    pub fn after(&mut self, old: Option<DocView>) {
        if let (DocView::Host { before, .. }, Some(DocView::Host { host, before: b, .. })) = (self, old) {
            *before = b;
            before.take(host);
        }
    }

    /// Show in `rect`; `hwnd` — the viewer window (for the handler), `hide` — hide the handler's window, `on` — the background.
    pub fn ui(&mut self, ui: &mut Ui, hwnd: *mut core::ffi::c_void, hide: bool, on: egui::Color32) {
        let rect = ui.max_rect();
        if let DocView::Loading { path, hex, rx } = self {
            use std::sync::mpsc::TryRecvError;
            let res = match rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => {
                    ui.put(egui::Rect::from_center_size(rect.center() - egui::vec2(0.0, 26.0), egui::Vec2::splat(28.0)), egui::Spinner::new());
                    ui.painter().text(rect.center() + egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, crate::pane::READING.t(), FontId::proportional(15.0), Color32::GRAY);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into()),
            };
            *self = got(path, *hex, res);
        }
        match self {
            DocView::Loading { .. } => {}
            DocView::Pdf { src, pdf, dark, slides } => {
                use crate::pdfview::{Pdf, State};
                if let Some(s) = src.take() {
                    let ctx = ui.ctx().clone();
                    *pdf = Some(if *slides { Pdf::open_slides(s, ctx) } else { Pdf::open(s, ctx) });
                }
                let Some(p) = pdf else { return };
                let why = match p.state() {
                    State::Failed(e) => pdf_fault(e),
                    _ => {
                        let dark = *dark && crate::preview::is_dark();
                        ui.painter().rect_filled(rect, 0.0, if dark { Color32::from_rgb(18, 18, 18) } else { on });
                        // no black shade over the white pages at the edges
                        ui.spacing_mut().scroll.fade.strength = 0.0;
                        p.keys = !hide && !ui.ctx().text_edit_focused();
                        p.ui(ui, dark);
                        return;
                    }
                };
                *self = DocView::NoViewer { why: Some(why), pressed: None };
                ui.ctx().request_repaint();
            }
            DocView::Office { file, doc, dark } => {
                use crate::office::Why;
                let dark = *dark && crate::preview::is_dark();
                let Some(e) = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| doc.ui(ui, dark, !hide && !ui.ctx().text_edit_focused())).inner else { return };
                // something else under this extension (a page or a text of RTF named .doc): another program may know it
                if matches!(e, Why::Other) && crate::preview::handler_clsid(file).is_some() {
                    *self = DocView::Host { file: file.clone(), host: None, error: None, still: Default::default(), before: Default::default() };
                    ui.ctx().request_repaint();
                    return;
                }
                let why = office_fault(e);
                *self = DocView::NoViewer { why, pressed: None };
                ui.ctx().request_repaint();
            }
            DocView::NoViewer { why, pressed } => {
                let area = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width().min(460.0), 130.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
                    crate::app::dialog_style(ui);
                    let text = why.as_deref().unwrap_or(crate::i18n::t("У Windows немає переглядача для цього типу файлів."));
                    ui.add(egui::Label::new(RichText::new(text).size(15.0)).wrap());
                    if why.is_none() {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::t("Він з'являється разом із програмою, що відкриває такі файли, напр. Microsoft Office.")).color(crate::theme::pal().dim)).wrap());
                    }
                    ui.add_space(8.0);
                    if ui.button(crate::i18n::t("Відкрити звичайною програмою")).clicked() {
                        *pressed = Some(Instead::Program);
                    }
                    if ui.button(crate::i18n::t("Показати байти файлу")).clicked() {
                        *pressed = Some(Instead::Hex);
                    }
                });
            }
            DocView::Error(e) => {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("⚠ {e}"), FontId::proportional(15.0), crate::theme::pal().error);
            }
            DocView::Host { file, host, error, still, before } => {
                if let Some(e) = error {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("⚠ {e}"), FontId::proportional(15.0), crate::theme::pal().error);
                    return;
                }
                let ppp = ui.ctx().pixels_per_point();
                // the Word previewer shows the document without pages: in a wide window the text spread
                // over the full width (headings centred in the window, a narrow table on the left) — so a
                // centred column as wide as an A4 page with margins
                let area = rect;
                let mut rect = rect;
                if doc_group(&ext_of(file)) == "word" && rect.width() > PAGE_W {
                    rect = egui::Rect::from_center_size(rect.center(), egui::vec2(PAGE_W, rect.height()));
                }
                let r = [(rect.min.x * ppp) as i32, (rect.min.y * ppp) as i32, (rect.max.x * ppp) as i32, (rect.max.y * ppp) as i32];
                if host.is_none() && crate::preview::needs_yes(file) {
                    crate::preview::ask_yes(ui, area, file);
                    return;
                }
                if host.is_none() && !hwnd.is_null() {
                    *host = Some(crate::preview::PreviewHost::open(hwnd, file, r));
                }
                let state = host.as_ref().map_or(crate::preview::State::Loading, |h| h.state());
                if let Some(h) = host {
                    h.place(r);
                    h.show(!hide);
                    h.uncover(ui.ctx(), Some(rect));
                }
                let picture = state == crate::preview::State::Loading && still.draw(ui, file, rect, r);
                before.frame(ui.ctx(), r, hide, picture);
                match state {
                    crate::preview::State::Ready => {
                        still.clear();
                        before.clear();
                        if let Some(h) = host {
                            h.bar(ui, area, on);
                        }
                    }
                    crate::preview::State::Failed(e) => {
                        *host = None;
                        before.clear();
                        *error = Some(e);
                        ui.ctx().request_repaint();
                    }
                    crate::preview::State::Loading if picture => {}
                    // (no host yet — the window has not got its new title)
                    crate::preview::State::Loading if host.as_ref().is_none_or(|h| !h.slow(ui.ctx())) => {}
                    crate::preview::State::Loading => {
                        ui.put(egui::Rect::from_center_size(rect.center() - egui::vec2(0.0, 26.0), egui::Vec2::splat(28.0)), egui::Spinner::new());
                        ui.painter().text(rect.center(), egui::Align2::CENTER_TOP, crate::i18n::t("Завантаження…"), FontId::proportional(15.0), Color32::GRAY);
                    }
                }
            }
            DocView::Hex { src, size, cache_off, cache } => {
                let pl = crate::theme::pal();
                let font = egui::TextStyle::Monospace.resolve(ui.style());
                egui::Frame::default().fill(pl.list_bg).inner_margin(egui::Margin::symmetric(24, 12)).show(ui, |ui| {
                    let mut head = LayoutJob::default();
                    let (o, h, _) = hex_line(0, &[]);
                    let cols: String = (0..16).map(|i| if i == 8 { format!(" {i:02X} ") } else { format!("{i:02X} ") }).collect();
                    head.append(&format!("{:<w$}  {cols} {}", crate::i18n::t("Зміщення"), crate::i18n::t("Текст"), w = o.len()), 0.0, TextFormat::simple(font.clone(), pl.accent));
                    let _ = h;
                    ui.add(egui::Label::new(head).selectable(false).extend());
                    ui.separator();
                    let rows = size.div_ceil(16) as usize;
                    let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::both().auto_shrink([false; 2]).show_rows(ui, row_h, rows, |ui, range| {
                        let off = range.start as u64 * 16;
                        let len = range.len() as u64 * 16;
                        let data = hex_read(src, cache_off, cache, off, len).to_vec();
                        for (k, chunk) in data.chunks(16).enumerate() {
                            let (o, h, t) = hex_line(off + k as u64 * 16, chunk);
                            let mut job = LayoutJob::default();
                            job.append(&o, 0.0, TextFormat::simple(font.clone(), pl.dim));
                            job.append(&format!("  {h} "), 0.0, TextFormat::simple(font.clone(), ui.visuals().text_color()));
                            job.append(&t, 0.0, TextFormat::simple(font.clone(), pl.dim));
                            ui.add(egui::Label::new(job).selectable(true).extend());
                        }
                    });
                });
            }
            DocView::Text { text, rows, .. } if !rows.is_empty() => {
                egui::Frame::default().fill(crate::theme::pal().list_bg).inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| rows_ui(ui, text, rows));
            }
            DocView::Text { text, markdown, pics, .. } => {
                let side = if *markdown { (ui.available_width() * 0.05) as i8 } else { 24 };
                egui::Frame::default().fill(crate::theme::pal().list_bg).inner_margin(egui::Margin { left: side.max(16), right: 4, top: 0, bottom: 0 }).show(ui, |ui| {
                    egui::ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
                        ui.add_space(if *markdown { 24.0 } else { 16.0 });
                        if *markdown {
                            ui.set_max_width(ui.available_width() - side.max(16) as f32);
                            markdown_ui(ui, text, pics);
                        } else {
                            code_ui(ui, text);
                        }
                    });
                });
            }
        }
    }

    /// The page in view (from 0) and their number, for documents Teka shows page by page.
    pub fn page(&self) -> Option<(usize, usize)> {
        match self {
            DocView::Pdf { pdf, .. } => pdf.as_ref()?.page(),
            _ => None,
        }
    }

    pub fn go_to(&mut self, page: usize) {
        if let DocView::Pdf { pdf: Some(p), .. } = self {
            p.go_to(page);
        }
    }

    /// 1.0 — as wide as the window; None — the size of this document cannot be changed here.
    pub fn zoom(&self) -> Option<f32> {
        match self {
            DocView::Pdf { pdf, .. } => pdf.as_ref().map(|p| p.zoom()),
            DocView::Office { doc, .. } => doc.zoom(),
            _ => None,
        }
    }

    pub fn set_zoom(&mut self, z: f32) {
        match self {
            DocView::Pdf { pdf: Some(p), .. } => p.set_zoom(z),
            DocView::Office { doc, .. } => doc.set_zoom(z),
            _ => {}
        }
    }

    pub fn is_slides(&self) -> bool {
        matches!(self, DocView::Pdf { slides: true, .. })
    }

    /// Slides, and there is no further one in this direction.
    pub fn slides_end(&self, forward: bool) -> bool {
        matches!(self, DocView::Pdf { slides: true, pdf, .. } if pdf.as_ref().is_none_or(|p| p.at_end(forward)))
    }

    /// In a table the arrows go through the cells, not through the files.
    pub fn is_table(&self) -> bool {
        matches!(self, DocView::Office { doc: crate::office::Office::Ready(crate::office::Shown::Book(_)), .. })
    }

    /// What to do instead of showing a document without a preview.
    pub fn take_instead(&mut self) -> Option<Instead> {
        match self {
            DocView::NoViewer { pressed, .. } => pressed.take(),
            _ => None,
        }
    }

    /// The document whose link was clicked in this one.
    pub fn take_link(&mut self) -> Option<PathBuf> {
        match self {
            DocView::Text { pics, .. } => pics.open.take(),
            _ => None,
        }
    }

    /// The encoding of a text that does not say it itself: which one, and whether it was chosen by hand.
    pub fn encoding(&self) -> Option<(u32, bool)> {
        match self {
            DocView::Text { page, raw, by_hand, .. } if !raw.is_empty() => Some((*page, *by_hand)),
            _ => None,
        }
    }

    /// Read the text in another encoding; None — in the one that seems right.
    pub fn read_as(&mut self, to: Option<u32>, path: &Path) {
        let DocView::Text { page, raw, by_hand, text, markdown, lines, rows, .. } = self else { return };
        let read = match to {
            Some(p) => (crate::textenc::read(raw, p), p),
            None => match crate::textenc::decode(raw, crate::textenc::of_console(path)) {
                Some(d) => (d.text, d.page),
                None => return,
            },
        };
        (*text, *page) = read;
        *by_hand = to.is_some();
        *lines = text.lines().count();
        *rows = if text.len() > BIG_TEXT && !*markdown { split_rows(text) } else { Vec::new() };
    }

    /// For the printer; the error says why there is nothing.
    pub fn to_print(&self, path: &Path) -> Result<crate::print::What, String> {
        use crate::office::{Office, Shown};
        use crate::print::What;
        use crate::printdoc::What as Doc;
        let p = path.to_path_buf();
        Ok(What::Doc(match self {
            DocView::Pdf { slides, .. } => Doc::Pdf { path: p, slides: *slides },
            DocView::Office { doc: Office::Ready(Shown::Doc(_)), .. } => Doc::Word(p),
            DocView::Office { doc: Office::Ready(Shown::Book(b)), .. } => Doc::Excel(p, Some(b.sheet())),
            DocView::Text { markdown: true, text, .. } => Doc::Markdown(p, text.clone()),
            DocView::Text { text, .. } => return Ok(What::List(crate::printdoc::plain(path.display().to_string(), self.describe(), text))),
            DocView::Loading { .. } | DocView::Office { .. } => return Err(crate::i18n::t("Зачекайте, доки файл відкриється").into()),
            // shown by the preview of another program, but Teka can read it too
            DocView::Host { .. } if draws(&ext_of(path)) && matches!(doc_group(&ext_of(path)), "pdf" | "ppt" | "word" | "excel") => match doc_group(&ext_of(path)) {
                "pdf" => Doc::Pdf { path: p, slides: false },
                "ppt" => Doc::Pdf { path: p, slides: true },
                "word" => Doc::Word(p),
                _ => Doc::Excel(p, None),
            },
            DocView::Host { .. } => return Err(crate::i18n::t("Цей документ показує інша програма: відкрийте його в ній і друкуйте звідти").into()),
            DocView::Hex { .. } | DocView::Error(_) | DocView::NoViewer { .. } => return Err(crate::i18n::t("Немає чого друкувати").into()),
        }))
    }

    pub fn describe(&self) -> String {
        match self {
            DocView::Host { host: Some(_), .. } => crate::i18n::t("обробник перегляду Windows").into(),
            DocView::Host { .. } => crate::i18n::t("обробник перегляду Windows (запуск…)").into(),
            DocView::Text { lines, markdown: true, .. } => format!("Markdown · {}", rows_of(*lines)),
            DocView::Text { lines, cut, page, raw, .. } => {
                let mut s = crate::tr!("текст · {}", rows_of(*lines));
                // (a guessed one stands beside as a button)
                if raw.is_empty() && *page != crate::textenc::UTF8 {
                    s += &format!(" · {}", crate::textenc::name(*page));
                }
                if *cut { format!("{s} {}", crate::tr!("… показано перші {}", crate::model::fmt_size(MAX_TEXT as u64))) } else { s }
            }
            DocView::Hex { size, .. } => format!("hex · {}", crate::model::fmt_size(*size)),
            DocView::Pdf { pdf, slides, .. } => format!("{} · {}", if *slides { "PowerPoint" } else { "PDF" }, pdf.as_ref().map(|p| p.page_text()).unwrap_or_default()),
            DocView::Office { doc: crate::office::Office::Ready(crate::office::Shown::Doc(_)), .. } => "Word".into(),
            DocView::Office { doc: crate::office::Office::Ready(crate::office::Shown::Book(_)), .. } => "Excel".into(),
            DocView::Office { .. } | DocView::Error(_) | DocView::NoViewer { .. } | DocView::Loading { .. } => String::new(),
        }
    }

    #[cfg(test)]
    pub fn is_hex(&self) -> bool {
        matches!(self, DocView::Hex { .. } | DocView::Loading { hex: true, .. })
    }
}

/// A big text: only the visible rows are drawn.
fn rows_ui(ui: &mut Ui, text: &str, rows: &[Row]) {
    let (dim, color) = (crate::theme::pal().dim, ui.visuals().text_color());
    let font = FontId::monospace(13.0);
    let h = ui.fonts_mut(|f| f.row_height(&font));
    let w = rows.iter().rev().find(|r| r.line > 0).map_or(1, |r| r.line).to_string().len();
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::both().auto_shrink([false; 2]).show_rows(ui, h, rows.len(), |ui, range| {
        for r in &rows[range] {
            let mut job = LayoutJob::default();
            let no = if r.line > 0 { r.line.to_string() } else { String::new() };
            job.append(&format!("{no:>w$}  "), 0.0, TextFormat::simple(font.clone(), dim));
            job.append(&text[r.start as usize..r.end as usize], 0.0, TextFormat::simple(font.clone(), color));
            ui.add(egui::Label::new(job).selectable(true).extend());
        }
    });
}

/// Text with line numbers.
fn code_ui(ui: &mut Ui, text: &str) {
    let dim = crate::theme::pal().dim;
    let font = FontId::monospace(13.0);
    let n = text.lines().count().max(1);
    let w = n.to_string().len();
    let mut job = LayoutJob::default();
    for (i, line) in text.lines().enumerate() {
        job.append(&format!("{:>w$}  ", i + 1), 0.0, TextFormat::simple(font.clone(), dim));
        job.append(line, 0.0, TextFormat::simple(font.clone(), ui.visuals().text_color()));
        job.append("\n", 0.0, TextFormat::simple(font.clone(), dim));
    }
    ui.add(egui::Label::new(job).selectable(true).extend());
}

/// How far the end of a link or of code is looked for: without a limit a line of nothing but beginnings takes minutes.
const FAR: usize = 4096;

/// A Markdown line with **bold**, *italic*, `code` and [links](url); also where its links are (letters) and lead.
fn inline_job(s: &str, full: f32, color: Color32, strong: bool) -> (LayoutJob, Vec<(usize, usize, String)>) {
    let pl = crate::theme::pal();
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let (mut bold, mut ital, mut size) = (strong, false, full);
    let mut links = Vec::new();
    let mut buf = String::new();
    let flush = |job: &mut LayoutJob, buf: &mut String, bold: bool, ital: bool, size: f32| {
        if !buf.is_empty() {
            let mut f = TextFormat::simple(font(size, bold), color);
            f.italics = ital;
            f.line_height = Some(line_h(full));
            job.append(buf, 0.0, f);
            buf.clear();
        }
    };
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == crate::mdpics::SMALL || c == crate::mdpics::USUAL {
            flush(&mut job, &mut buf, bold, ital, size);
            size = if c == crate::mdpics::SMALL { (full * 0.8).round() } else { full };
            i += 1;
            continue;
        }
        if c == '\\' && chars.get(i + 1).is_some_and(|n| n.is_ascii_punctuation()) {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`' {
            if let Some(end) = chars[i + 1..].iter().take(FAR).position(|&x| x == '`') {
                flush(&mut job, &mut buf, bold, ital, size);
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                let mut f = TextFormat::simple(FontId::monospace((size * 0.85).round()), color);
                f.valign = egui::Align::Center;
                f.background = pl.hover;
                job.append(&code, 0.0, f);
                i += end + 2;
                continue;
            }
        }
        if (c == '*' || c == '_') && chars.get(i + 1) == Some(&c) {
            flush(&mut job, &mut buf, bold, ital, size);
            bold = !bold;
            i += 2;
            continue;
        }
        if (c == '*' || c == '_') && (i == 0 || chars[i - 1] == ' ' || ital) {
            flush(&mut job, &mut buf, bold, ital, size);
            ital = !ital;
            i += 1;
            continue;
        }
        if c == '[' {
            if let Some(close) = chars[i..].iter().take(FAR).position(|&x| x == ']') {
                let after = i + close + 1;
                if chars.get(after) == Some(&'(') {
                    if let Some(pc) = chars[after..].iter().take(FAR).position(|&x| x == ')') {
                        flush(&mut job, &mut buf, bold, ital, size);
                        let label: String = chars[i + 1..i + close].iter().collect();
                        let mut f = TextFormat::simple(font(size, bold), pl.accent);
                        f.line_height = Some(line_h(full));
                        let from = job.text.chars().count();
                        job.append(&label, 0.0, f);
                        links.push((from, from + close - 1, crate::mdpics::address(&chars[after + 1..after + pc].iter().collect::<String>())));
                        i = after + pc + 1;
                        continue;
                    }
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut job, &mut buf, bold, ital, size);
    (job, links)
}

fn line_ui(ui: &mut Ui, s: &str, size: f32, color: Color32, strong: bool, pics: &mut crate::mdpics::Pics) {
    let (job, links) = inline_job(s, size, color, strong);
    pics.linked(ui, job, &links);
}

/// Widths of the columns of a table: as much as the texts need; when that is more than there is room for, the widest
/// columns give way first.
fn columns(ui: &Ui, rows: &[Vec<String>], color: Color32) -> Vec<f32> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    let need = |c: usize| {
        rows.iter().enumerate().filter_map(|(ri, r)| r.get(c).map(|s| ui.fonts_mut(|f| f.layout_job(inline_job(s, MD_TEXT, color, ri == 0).0).size().x))).fold(0.0, f32::max) + 1.0
    };
    share((0..n).map(need).collect(), ui.available_width() - 2.0 * CELL.x * n as f32)
}

/// Around the text in a cell.
const CELL: egui::Vec2 = egui::vec2(13.0, 6.0);

fn share(need: Vec<f32>, room: f32) -> Vec<f32> {
    if need.iter().sum::<f32>() <= room {
        return need;
    }
    // the limit for a column: the narrow ones keep their width, the rest share what is left
    let mut sorted = need.clone();
    sorted.sort_by(f32::total_cmp);
    let (mut left, mut limit) = (room, 0.0);
    for (i, w) in sorted.iter().enumerate() {
        limit = left / (sorted.len() - i) as f32;
        if *w > limit {
            break;
        }
        left -= w;
    }
    // on paper everything has to fit, however narrow
    let least = if crate::theme::paper() { 8.0 } else { 40.0 };
    need.iter().map(|w| w.min(limit.max(least))).collect()
}

/// How wide a page has to be for the tables of a Markdown text to be read: a column has at least the room of a short word.
pub fn table_room(text: &str) -> f32 {
    let mut most = 0;
    let mut code = false;
    for l in text.lines().map(str::trim_start) {
        code ^= l.starts_with("```");
        if !code && l.starts_with('|') {
            most = most.max(cells(l).len());
        }
    }
    most as f32 * (64.0 + 2.0 * CELL.x)
}

fn font(size: f32, bold: bool) -> FontId {
    if bold && HAS_BOLD.load(std::sync::atomic::Ordering::Relaxed) {
        FontId::new(size, egui::FontFamily::Name(BOLD.into()))
    } else {
        FontId::proportional(size)
    }
}

fn line_h(size: f32) -> f32 {
    (size * if size > MD_TEXT { 1.25 } else { 1.5 }).round()
}

/// A simple Markdown renderer: headings, paragraphs, lists, quotes, code, tables, rules, pictures. Of a long text only
/// the blocks near the view are laid out.
pub fn markdown_ui(ui: &mut Ui, text: &str, pics: &mut crate::mdpics::Pics) {
    let base = ui.visuals().text_color();
    let lines: Vec<&str> = text.lines().collect();
    let long = text.len() > LONG_MD;
    if pics.width != ui.available_width() {
        pics.width = ui.available_width();
        pics.blocks.clear();
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let view = ui.clip_rect().expand2(egui::vec2(0.0, 600.0));
    let mut i = 0;
    while i < lines.len() {
        let (first, top) = (i, ui.cursor().top());
        if let Some(&(h, next)) = pics.blocks.get(&i).filter(|b| long && !pics.going() && (top > view.bottom() || top + b.0 < view.top())) {
            ui.add_space(h);
            i = next;
            continue;
        }
        i = if pics.centered(&lines, i) {
            ui.vertical_centered(|ui| block_ui(ui, &lines, i, pics, base)).inner
        } else {
            block_ui(ui, &lines, i, pics, base)
        };
        if long {
            pics.blocks.insert(first, (ui.cursor().top() - top, i));
        }
    }
    pics.arrived();
}

/// One block that begins at the line `i`; returns the line after it.
fn block_ui(ui: &mut Ui, lines: &[&str], mut i: usize, pics: &mut crate::mdpics::Pics, base: Color32) -> usize {
    let pl = crate::theme::pal();
    let line = lines[i];
    let t = line.trim_start();
    if t.is_empty() {
        return i + 1;
    }
    if t.starts_with("```") {
        let mut code = Vec::new();
        i += 1;
        while i < lines.len() && !lines[i].trim_start().starts_with("```") {
            code.push(lines[i]);
            i += 1;
        }
        egui::Frame::default().fill(pl.hover).corner_radius(6).inner_margin(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let l = egui::Label::new(RichText::new(code.join("\n")).monospace().size(14.0).line_height(Some(20.0)));
            // (long lines go on in the next one: paper cannot be moved sideways)
            ui.add(if crate::theme::paper() { l.wrap() } else { l.extend() });
        });
        ui.add_space(MD_GAP);
        return i + 1;
    }
    if t.starts_with('|') {
        let mut rows: Vec<Vec<String>> = Vec::new();
        while i < lines.len() && lines[i].trim_start().starts_with('|') {
            let r = cells(lines[i]);
            if !r.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')) && !c.is_empty()) {
                rows.push(r.iter().map(|c| crate::mdpics::split(c).0).collect());
            }
            i += 1;
        }
        table_ui(ui, &rows, pics, base);
        ui.add_space(MD_GAP);
        return i;
    }
    if let Some(h) = (1..=6).find(|&n| t.starts_with(&format!("{} ", "#".repeat(n)))) {
        let text = crate::mdpics::split(t[h + 1..].trim_end_matches('#')).0;
        ui.add_space(8.0);
        pics.heading(ui, &text);
        line_ui(ui, text.trim(), [32.0, 24.0, 20.0, 16.0, 14.0, 14.0][h - 1], base, true, pics);
        if h <= 2 {
            ui.add_space(8.0);
            rule(ui, 1.0);
        }
        ui.add_space(MD_GAP);
        return i + 1;
    }
    if is_rule(t) {
        ui.add_space(8.0);
        rule(ui, 2.0);
        ui.add_space(24.0);
        return i + 1;
    }
    // the lines of a paragraph, of a quote or of an item of a list: they go on until something else begins
    let quote = t.starts_with('>');
    let item = list_item(t);
    let mut text = match &item {
        Some((_, rest)) => rest.to_string(),
        None if quote => t[1..].trim_start().to_string(),
        None => t.to_string(),
    };
    i += 1;
    while i < lines.len() {
        let next = lines[i].trim_start();
        let more = if quote { next.starts_with('>') } else { !next.is_empty() && !begins_block(next) };
        if !more {
            break;
        }
        // two spaces at the end of a line, and an empty line of a quote, begin a new line
        text.push(if lines[i - 1].ends_with("  ") || quote && next == ">" { '\n' } else { ' ' });
        text.push_str(if quote { next[1..].trim_start() } else { next });
        i += 1;
    }
    let (clean, found) = crate::mdpics::split(&text);
    let clean = clean.trim();
    // nothing but tags
    if clean.is_empty() && found.is_empty() {
        return i;
    }
    let mut body = |ui: &mut Ui, color: Color32| {
        if !clean.is_empty() {
            line_ui(ui, clean, MD_TEXT, color, false, pics);
        }
        if !found.is_empty() {
            if ui.layout().horizontal_placement() == egui::Align::Center {
                found.iter().for_each(|p| pics.draw(ui, p));
            } else {
                ui.horizontal_wrapped(|ui| found.iter().for_each(|p| pics.draw(ui, p)));
            }
        }
    };
    if quote {
        let r = egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 0, top: 0, bottom: 0 }).show(ui, |ui| body(ui, pl.dim)).response.rect;
        ui.painter().rect_filled(egui::Rect::from_min_max(r.min, egui::pos2(r.left() + 4.0, r.bottom())), 0.0, pl.line);
    } else if let Some((bullet, _)) = item {
        let indent = 32.0 + (line.len() - line.trim_start().len()) as f32 * 10.0;
        let top = ui.cursor().min;
        let r = egui::Frame::NONE.inner_margin(egui::Margin { left: indent.min(120.0) as i8, right: 0, top: 0, bottom: 0 }).show(ui, |ui| body(ui, base)).response.rect;
        ui.painter().text(egui::pos2(r.left() + indent.min(120.0) - 10.0, top.y + line_h(MD_TEXT) / 2.0), egui::Align2::RIGHT_CENTER, bullet, FontId::proportional(MD_TEXT), base);
        // items are closer to one another than paragraphs
        if lines[i..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| list_item(l.trim_start()).is_some()) {
            ui.add_space(4.0);
            return i;
        }
    } else {
        body(ui, base);
    }
    ui.add_space(MD_GAP);
    i
}

fn is_rule(t: &str) -> bool {
    let t = t.trim_end();
    t.len() >= 3 && ['-', '*', '_'].iter().any(|c| t.chars().all(|x| x == *c))
}

fn begins_block(t: &str) -> bool {
    t.starts_with("```") || t.starts_with(['|', '>']) || is_rule(t) || list_item(t).is_some() || (1..=6).any(|n| t.starts_with(&format!("{} ", "#".repeat(n))))
}

fn rule(ui: &mut Ui, h: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0, crate::theme::pal().line);
}

/// The cells of a row; `|` inside code or after a backslash belongs to the text.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').filter(|l| !l.ends_with('\\')).unwrap_or(line);
    let (mut out, mut cell, mut code, mut esc) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '|' if esc => {
                cell.pop();
                cell.push('|');
            }
            '|' if !code => out.push(std::mem::take(&mut cell).trim().to_string()),
            _ => cell.push(c),
        }
        code ^= c == '`';
        esc = c == '\\' && !esc;
    }
    out.push(cell.trim().to_string());
    // more could only be made to hang the program
    out.truncate(200);
    out
}

fn table_ui(ui: &mut Ui, rows: &[Vec<String>], pics: &mut crate::mdpics::Pics, base: Color32) {
    let widths = columns(ui, rows, base);
    let line = egui::Stroke::new(1.0_f32, crate::theme::pal().line);
    let full: f32 = widths.iter().map(|w| w + 2.0 * CELL.x).sum();
    // rows of our own and not a `Grid`: it takes the height of a row from the frame before
    for (ri, r) in rows.iter().enumerate() {
        let back = ui.painter().add(egui::Shape::Noop);
        let row = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (k, w) in widths.iter().enumerate() {
                ui.add_space(CELL.x);
                ui.vertical(|ui| {
                    ui.set_width(*w);
                    ui.add_space(CELL.y);
                    line_ui(ui, r.get(k).map_or("", String::as_str), MD_TEXT, base, ri == 0, pics);
                    ui.add_space(CELL.y);
                });
                ui.add_space(CELL.x);
            }
        });
        let rect = egui::Rect::from_min_size(row.response.rect.min, egui::vec2(full, row.response.rect.height()));
        let mut shapes = vec![egui::Shape::rect_stroke(rect, 0.0, line, egui::StrokeKind::Middle)];
        if ri > 0 && ri % 2 == 0 {
            shapes.insert(0, egui::Shape::rect_filled(rect, 0.0, ui.visuals().faint_bg_color));
        }
        let mut at = rect.left();
        for w in &widths[..widths.len().saturating_sub(1)] {
            at += w + 2.0 * CELL.x;
            shapes.push(egui::Shape::vline(at, rect.y_range(), line));
        }
        ui.painter().set(back, egui::Shape::Vec(shapes));
    }
}

fn list_item(t: &str) -> Option<(String, &str)> {
    for m in ["- [ ] ", "- [x] ", "* [ ] ", "* [x] "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some((if m.contains('x') { "☑".into() } else { "☐".into() }, r));
        }
    }
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some(("•".into(), r));
        }
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        if let Some(r) = t[digits.len()..].strip_prefix(". ") {
            return Some((format!("{digits}."), r));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_cells() {
        assert_eq!(cells("| a | `b|c` | d\\|e |"), ["a", "`b|c`", "d|e"]);
        assert_eq!(cells("| | x |"), ["", "x"]);
    }

    #[test]
    fn table_columns() {
        assert_eq!(share(vec![50.0, 60.0], 200.0), [50.0, 60.0]);
        assert_eq!(share(vec![50.0, 900.0, 300.0], 450.0), [50.0, 200.0, 200.0]);
        assert_eq!(share(vec![50.0, 900.0, 100.0], 450.0), [50.0, 300.0, 100.0]);
    }

    #[test]
    fn open_choice() {
        let mut nav = crate::config::NavPrefs::default();
        let md = Path::new("README.md");
        assert!(open_in_teka(&nav, md));
        assert_eq!(doc_group("docx"), "word");
        assert_eq!(doc_group("rs"), "text");
        assert_eq!(doc_group("csv"), "excel");
        nav.doc_windows = vec!["md".into()];
        assert!(!open_in_teka(&nav, md), "група «Markdown» — програмою Windows");
        nav.ext_teka = "*.MD; .log".into();
        assert!(open_in_teka(&nav, md), "список «завжди в «Теці»» важливіший за групу");
        nav.ext_windows = "md".into();
        assert!(!open_in_teka(&nav, md), "«завжди програмою Windows» — найважливіший");
        assert_eq!(forced(&nav, Path::new("x.jpg")), None);
        nav.ext_windows = "jpg".into();
        assert_eq!(forced(&nav, Path::new("x.JPG")), Some(false));
        assert!(!open_in_teka(&nav, Path::new("run.cmd")));
    }

    #[test]
    fn big_text_in_rows() {
        let t = format!("раз\r\n{}\n\nкінець", "ї".repeat(2500));
        let rows = split_rows(&t);
        let got: Vec<(u32, usize)> = rows.iter().map(|r| (r.line, t[r.start as usize..r.end as usize].chars().count())).collect();
        assert_eq!(got, [(1, 3), (2, 1000), (0, 1000), (0, 500), (3, 0), (4, 6)]);
        // a letter cut in half at the limit does not spoil the encoding
        let p = std::env::temp_dir().join("teka-big-test.log");
        std::fs::write(&p, format!("a{}", "ї".repeat(MAX_TEXT / 2 + 50))).unwrap();
        let DocView::Text { text, cut, rows, .. } = open(&p) else { panic!() };
        assert!(cut && !rows.is_empty() && text.starts_with("aїї") && text.ends_with('ї') && text.len() <= MAX_TEXT);
        let _ = std::fs::remove_file(&p);
    }

    /// Time of a frame with a 4 MB log, whole and by rows: `cargo test --release text_frame -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn text_frame() {
        let t: String = (0..45_000).map(|i| format!("2026-12-22 10:00:00 INFO  рядок номер {i} з текстом для перевірки\n")).collect();
        let rows = split_rows(&t);
        for whole in [true, false] {
            let ctx = egui::Context::default();
            for k in 0..3 {
                let t0 = std::time::Instant::now();
                let mut n = 0;
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() }, |ui| {
                    n += 1;
                    if whole {
                        egui::ScrollArea::both().show(ui, |ui| code_ui(ui, &t));
                    } else {
                        rows_ui(ui, &t, &rows);
                    }
                });
                out.textures_delta.clear();
                println!("whole={whole} frame {k} ({n} passes): {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }

    #[test]
    fn binary_text_file_is_hex() {
        // a .csv with zeros (binary content): hex view instead of the Windows handler
        let p = std::env::temp_dir().join("teka-binary-test.csv");
        std::fs::write(&p, [0u8; 2048]).unwrap();
        assert!(matches!(open(&p), DocView::Hex { .. }));
        std::fs::write(&p, b"a;b\n1;2\n").unwrap();
        assert!(matches!(open(&p), DocView::Text { .. }));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn text_and_lists() {
        // “Тест” in 866 (OEM) and 1251 (ANSI)
        assert_eq!(crate::win::decode_cp(&[0x92, 0xA5, 0xE1, 0xE2], 866), "Тест");
        assert_eq!(crate::win::decode_cp(&[0xD2, 0xE5, 0xF1, 0xF2], 1251), "Тест");
        assert!(runs_on_open(Path::new("a.CMD")) && runs_on_open(Path::new("x.reg")) && !runs_on_open(Path::new("a.md")));
        assert_eq!(list_item("- пункт").map(|x| x.1), Some("пункт"));
        assert_eq!(list_item("12. пункт").map(|x| x.0), Some("12.".to_string()));
        assert!(list_item("звичайний текст").is_none());
        assert!(viewable(Path::new("a.rs")) && viewable(Path::new("a.jpg")));
    }

    #[test]
    fn hex_view() {
        let (o, h, t) = hex_line(0x20, b"AB\x00\xffz");
        assert_eq!(o, "00000020");
        assert!(h.starts_with("41 42 00 FF 7A "), "{h}");
        assert_eq!(h.len(), 16 * 3 + 1);
        assert_eq!(t, "AB..z");
        // reading from a file in chunks
        let p = std::env::temp_dir().join("teka-hex-test.bin");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let DocView::Hex { src, size, mut cache_off, mut cache } = hex(&p) else { panic!() };
        assert_eq!(size, 200_000);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 70_000, 32), &data[70_000..70_032]);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 199_990, 32), &data[199_990..]);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 10, 16), &data[10..26]);
        let _ = std::fs::remove_file(&p);
        // a binary file without a handler opens in hex
        let b = std::env::temp_dir().join("teka-hex-test.zzq");
        std::fs::write(&b, [0u8, 1, 2, 3]).unwrap();
        assert!(open(&b).is_hex());
        let _ = std::fs::remove_file(&b);
    }
}
