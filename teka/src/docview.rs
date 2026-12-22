//! Files that are not images in the built-in viewer: documents — through Windows preview handlers (PDF, Office,
//! Markdown from PowerToys…), text and code — our own view with line numbers, Markdown without a handler — our own
//! simple renderer.

use std::io::Read;
use std::path::{Path, PathBuf};

use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat, Ui};

/// Extensions Teka shows as text itself (Markdown — only if there is no Windows handler).
pub const TEXT_EXT: &[&str] = &[
    "txt", "md", "markdown", "log", "ini", "cfg", "conf", "json", "xml", "yaml", "yml", "toml", "csv", "tsv", "css", "js", "ts", "jsx", "tsx",
    "rs", "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "lua", "rb", "php", "sh", "bat", "cmd", "ps1", "psm1", "sql", "srt", "ass",
    "nfo", "reg", "gitignore", "properties", "gradle", "vue", "html", "htm",
];

const MAX_TEXT: usize = 4 << 20;
/// Longer texts are drawn row by row: the layout of the whole text was built in every frame (0.49.5).
const BIG_TEXT: usize = 128 << 10;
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
    /// longer than what is shown.
    Text { text: String, markdown: bool, lines: usize, rows: Vec<Row>, cut: bool },
    /// Hex view: only the visible rows are read (in chunks of 64 KB).
    Hex { src: HexSrc, size: u64, cache_off: u64, cache: Vec<u8> },
    Error(String),
    /// The file is being extracted from an archive in the background: in a big solid archive this takes seconds
    /// (0.46.1).
    Loading { path: PathBuf, hex: bool, rx: std::sync::mpsc::Receiver<Result<Fetched, String>> },
}

/// The file to show: where it is (a temporary copy for an archive) and the content, if already read.
type Fetched = (PathBuf, Option<Vec<u8>>);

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
    let shown = hex || TEXT_EXT.contains(&ext_of(path).as_str()) || crate::preview::handler_clsid(path).is_some();
    if !shown && crate::archive::size_of(arc, inner).is_some_and(|n| n as usize > MAX_TEXT * 4) {
        return Err(crate::i18n::t("Немає перегляду для цього типу файлів").into());
    }
    let b = crate::archive::read_bytes(arc, inner)?;
    if hex {
        return Ok((path.to_path_buf(), Some(b)));
    }
    let dir = crate::archive::temp_dir("teka-view");
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join(path.file_name().unwrap_or_default());
    let _ = std::fs::write(&f, &b);
    Ok((f, Some(b)))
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
                cache.clear();
                if let Ok(mut f) = std::fs::File::open(p) {
                    if f.seek(SeekFrom::Start(start)).is_ok() {
                        let _ = f.take(want).read_to_end(cache);
                    }
                }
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

fn is_md(p: &Path) -> bool {
    matches!(ext_of(p).as_str(), "md" | "markdown")
}

/// Whether the built-in viewer can show a file.
pub fn viewable(p: &Path) -> bool {
    crate::imaging::is_image(p) || TEXT_EXT.contains(&ext_of(p).as_str()) || crate::preview::handler_clsid(p).is_some()
}

/// Width of the Word document column in the viewer, points: an A4 page (794) plus margins.
const PAGE_W: f32 = 880.0;

/// Groups of documents for the choice “in Teka or with the Windows program” (0.44.8): (key, name, extensions).
/// Extensions of `TEXT_EXT` that are not here are “Text and code”; everything else the viewer can do is “Other”.
pub const DOC_GROUPS: &[(&str, &str, &[&str])] = &[
    ("md", "Markdown", &["md", "markdown"]),
    ("text", "Текст і код", &[]),
    ("html", "Веб-сторінки", &["html", "htm", "mht", "mhtml"]),
    ("pdf", "PDF", &["pdf"]),
    ("word", "Документи Word", &["doc", "docx", "docm", "dot", "dotx", "rtf", "odt"]),
    ("excel", "Таблиці Excel", &["xls", "xlsx", "xlsm", "xlsb", "csv", "ods"]),
    ("ppt", "Презентації PowerPoint", &["ppt", "pptx", "pptm", "pps", "ppsx", "odp"]),
    ("other", "Інші (через обробники перегляду Windows)", &[]),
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

/// Bytes → text (UTF-8, UTF-16 with a BOM, otherwise the Windows encoding); None — a binary file.
#[cfg(test)]
pub fn decode_text(b: &[u8]) -> Option<String> {
    decode_text_cp(b, 0)
}

/// The same with a code page for text that is not UTF-8: 0 — ANSI (1251), 1 — OEM (866, as the console writes:
/// .bat/.cmd).
pub fn decode_text_cp(b: &[u8], cp: u32) -> Option<String> {
    if b.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    let body = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    if body.iter().take(8192).any(|&c| c == 0) {
        return None;
    }
    Some(match std::str::from_utf8(body) {
        Ok(s) => s.to_string(),
        Err(_) => crate::win::decode_cp(body, cp),
    })
}

/// Prepare the view of a file that is not an image.
pub fn open(path: &Path) -> DocView {
    // a file from an archive: text — from memory, the rest — into a temporary folder for the handler
    match crate::archive::virtual_parts(path) {
        Some((arc, inner)) => fetch(path, false, arc, inner),
        None => build(path, path.to_path_buf(), None),
    }
}

fn build(path: &Path, real: PathBuf, bytes: Option<Vec<u8>>) -> DocView {
    let ext = ext_of(path);
    let text_ext = TEXT_EXT.contains(&ext.as_str());
    let has_handler = crate::preview::handler_clsid(&real).is_some();
    // Markdown and HTML — with a handler if there is one (PowerToys, the browser); other text — ourselves
    let prefer_handler = has_handler && (!text_ext || matches!(ext.as_str(), "md" | "markdown" | "html" | "htm"));
    if prefer_handler {
        return DocView::Host { file: real, host: None, error: None, still: Default::default(), before: Default::default() };
    }
    if text_ext || !has_handler {
        let data = match bytes {
            Some(b) => b,
            None => match std::fs::metadata(&real) {
                Ok(m) if m.len() as usize > MAX_TEXT * 4 && !text_ext => return DocView::Error(crate::i18n::t("Немає перегляду для цього типу файлів").into()),
                // no more than is shown: a log of several gigabytes was read into memory whole
                _ => match std::fs::File::open(&real).and_then(|f| {
                    let mut b = Vec::new();
                    f.take(MAX_TEXT as u64 + 1).read_to_end(&mut b).map(|_| b)
                }) {
                    Ok(b) => b,
                    Err(e) => return DocView::Error(crate::model::io_err(&e)),
                },
            },
        };
        let cut = head(&data);
        // .bat/.cmd in the console encoding (OEM), not ANSI — otherwise Cyrillic turns into gibberish
        let cp = if matches!(ext.as_str(), "bat" | "cmd") { 1 } else { 0 };
        return match decode_text_cp(cut, cp) {
            Some(t) => {
                let big = t.len() > BIG_TEXT;
                let markdown = is_md(path) && t.len() < 8 * BIG_TEXT;
                DocView::Text { lines: t.lines().count(), rows: if big && !markdown { split_rows(&t) } else { Vec::new() }, markdown, cut: data.len() > MAX_TEXT, text: t }
            }
            // a text extension with binary content — in hex: the Windows handler (Excel for .csv) does not draw such
            // a file, and the window stayed white
            None => hex(path),
        };
    }
    DocView::Host { file: real, host: None, error: None, still: Default::default(), before: Default::default() }
}

impl DocView {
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
                    ui.painter().text(rect.center() + egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, crate::i18n::t(crate::pane::READING), FontId::proportional(15.0), Color32::GRAY);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err(crate::i18n::t("Архів пошкоджено — прочитати його не вдалося").into()),
            };
            *self = match res {
                Err(e) => DocView::Error(e),
                Ok((_, Some(b))) if *hex => DocView::Hex { size: b.len() as u64, src: HexSrc::Mem(b), cache_off: 0, cache: Vec::new() },
                Ok((real, bytes)) => build(path, real, bytes),
            };
        }
        match self {
            DocView::Loading { .. } => {}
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
            DocView::Text { text, markdown, .. } => {
                egui::Frame::default().fill(crate::theme::pal().list_bg).inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
                    egui::ScrollArea::both().auto_shrink([false; 2]).show(ui, |ui| {
                        if *markdown {
                            ui.set_max_width(ui.available_width().min(980.0));
                            markdown_ui(ui, text);
                        } else {
                            code_ui(ui, text);
                        }
                    });
                });
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            DocView::Host { host: Some(_), .. } => crate::i18n::t("обробник перегляду Windows").into(),
            DocView::Host { .. } => crate::i18n::t("обробник перегляду Windows (запуск…)").into(),
            DocView::Text { lines, markdown: true, .. } => crate::tr!("Markdown · {lines} рядків", lines),
            DocView::Text { lines, cut, .. } => {
                let s = crate::tr!("текст · {lines} рядків", lines);
                if *cut { format!("{s} {}", crate::tr!("… показано перші {}", crate::model::fmt_size(MAX_TEXT as u64))) } else { s }
            }
            DocView::Hex { size, .. } => format!("hex · {}", crate::model::fmt_size(*size)),
            DocView::Error(_) | DocView::Loading { .. } => String::new(),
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

/// A Markdown line with **bold**, *italic*, `code` and [links](url).
fn inline_job(s: &str, size: f32, color: Color32, strong: bool) -> LayoutJob {
    let pl = crate::theme::pal();
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let (mut bold, mut ital) = (strong, false);
    let mut buf = String::new();
    let flush = |job: &mut LayoutJob, buf: &mut String, bold: bool, ital: bool| {
        if !buf.is_empty() {
            let mut f = TextFormat::simple(FontId::proportional(size), if bold { pl.text } else { color });
            f.italics = ital;
            if bold {
                f.color = ui_strong(color);
            }
            job.append(buf, 0.0, f);
            buf.clear();
        }
    };
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == '`') {
                flush(&mut job, &mut buf, bold, ital);
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                let mut f = TextFormat::simple(FontId::monospace(size - 1.0), color);
                f.background = pl.hover;
                job.append(&code, 0.0, f);
                i += end + 2;
                continue;
            }
        }
        if (c == '*' || c == '_') && chars.get(i + 1) == Some(&c) {
            flush(&mut job, &mut buf, bold, ital);
            bold = !bold;
            i += 2;
            continue;
        }
        if (c == '*' || c == '_') && (i == 0 || chars[i - 1] == ' ' || ital) {
            flush(&mut job, &mut buf, bold, ital);
            ital = !ital;
            i += 1;
            continue;
        }
        if c == '[' {
            if let Some(close) = chars[i..].iter().position(|&x| x == ']') {
                let after = i + close + 1;
                if chars.get(after) == Some(&'(') {
                    if let Some(pc) = chars[after..].iter().position(|&x| x == ')') {
                        flush(&mut job, &mut buf, bold, ital);
                        let label: String = chars[i + 1..i + close].iter().collect();
                        let mut f = TextFormat::simple(FontId::proportional(size), pl.accent);
                        f.underline = egui::Stroke::new(1.0_f32, pl.accent);
                        job.append(&label, 0.0, f);
                        i = after + pc + 1;
                        continue;
                    }
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut job, &mut buf, bold, ital);
    job
}

fn ui_strong(c: Color32) -> Color32 {
    // a little brighter for bold
    Color32::from_rgb(c.r().saturating_add(25), c.g().saturating_add(25), c.b().saturating_add(25))
}

/// A simple Markdown renderer: headings, paragraphs, lists, quotes, code, tables, rules.
pub fn markdown_ui(ui: &mut Ui, text: &str) {
    let pl = crate::theme::pal();
    let base = ui.visuals().text_color();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start();
        if t.starts_with("```") {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            egui::Frame::default().fill(pl.hover).corner_radius(4).inner_margin(8).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(code.join("\n")).monospace().size(13.0)).extend());
            });
            ui.add_space(6.0);
            i += 1;
            continue;
        }
        if t.starts_with('|') {
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                let r = lines[i].trim().trim_matches('|');
                let cells: Vec<String> = r.split('|').map(|c| c.trim().to_string()).collect();
                if !cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')) && !c.is_empty()) {
                    rows.push(cells);
                }
                i += 1;
            }
            egui::Frame::default().stroke(egui::Stroke::new(1.0_f32, pl.line)).inner_margin(6).show(ui, |ui| {
                egui::Grid::new(("md-table", i)).striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (ri, r) in rows.iter().enumerate() {
                        for c in r {
                            ui.add(egui::Label::new(inline_job(c, 14.0, base, ri == 0)).wrap());
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            continue;
        }
        if t.is_empty() {
            ui.add_space(6.0);
        } else if let Some(h) = (1..=6).find(|&n| t.starts_with(&format!("{} ", "#".repeat(n)))) {
            let size = [26.0, 22.0, 19.0, 17.0, 15.5, 14.5][h - 1];
            ui.add_space(if h <= 2 { 10.0 } else { 6.0 });
            ui.add(egui::Label::new(inline_job(&t[h + 1..], size, base, true)).wrap());
            if h <= 2 {
                ui.separator();
            }
        } else if matches!(t, "---" | "***" | "___") {
            ui.separator();
        } else if let Some(q) = t.strip_prefix("> ").or_else(|| t.strip_prefix('>')) {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 1.0, pl.accent);
                ui.add(egui::Label::new(inline_job(q, 14.0, pl.dim, false)).wrap());
            });
        } else if let Some((bullet, rest)) = list_item(t) {
            let indent = (line.len() - t.len()) as f32 * 6.0;
            ui.horizontal_top(|ui| {
                ui.add_space(8.0 + indent);
                ui.label(RichText::new(bullet).color(pl.accent));
                ui.add(egui::Label::new(inline_job(rest, 14.0, base, false)).wrap());
            });
        } else {
            ui.add(egui::Label::new(inline_job(t, 14.0, base, false)).wrap());
        }
        i += 1;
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
        assert_eq!(decode_text(b"abc").as_deref(), Some("abc"));
        // “Тест” in 866 (OEM) and 1251 (ANSI)
        assert_eq!(crate::win::decode_cp(&[0x92, 0xA5, 0xE1, 0xE2], 866), "Тест");
        assert_eq!(crate::win::decode_cp(&[0xD2, 0xE5, 0xF1, 0xF2], 1251), "Тест");
        assert!(runs_on_open(Path::new("a.CMD")) && runs_on_open(Path::new("x.reg")) && !runs_on_open(Path::new("a.md")));
        assert!(decode_text(&[0, 1, 2, 0]).is_none());
        assert_eq!(decode_text(&[0xFF, 0xFE, b'h', 0, b'i', 0]).as_deref(), Some("hi"));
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
