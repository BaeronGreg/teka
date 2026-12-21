//! Неграфічні файли у вбудованому переглядачі: документи — через
//! обробники перегляду Windows (PDF, Office, Markdown з PowerToys…), текст і код — власним
//! переглядом з номерами рядків, Markdown без обробника — простим власним рендером.

use std::path::{Path, PathBuf};

use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat, Ui};

/// Розширення, що «Тека» показує як текст сама (Markdown — лише якщо немає обробника Windows).
pub const TEXT_EXT: &[&str] = &[
    "txt", "md", "markdown", "log", "ini", "cfg", "conf", "json", "xml", "yaml", "yml", "toml", "csv", "tsv", "css", "js", "ts", "jsx", "tsx",
    "rs", "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "lua", "rb", "php", "sh", "bat", "cmd", "ps1", "psm1", "sql", "srt", "ass",
    "nfo", "reg", "gitignore", "properties", "gradle", "vue", "html", "htm",
];

const MAX_TEXT: usize = 4 << 20;

pub enum DocView {
    /// Обробник Windows: файл (для архівів — тимчасова копія) і вікно-хост.
    Host { file: PathBuf, host: Option<crate::preview::PreviewHost>, error: Option<String> },
    Text { text: String, markdown: bool, lines: usize },
    /// Шістнадцятковий перегляд: читаються лише видимі рядки (шматками по 64 КБ).
    Hex { src: HexSrc, size: u64, cache_off: u64, cache: Vec<u8> },
    Error(String),
    /// Файл дістається з архіву у фоні: у великому суцільному архіві це секунди (0.46.1).
    Loading { path: PathBuf, hex: bool, rx: std::sync::mpsc::Receiver<Result<Fetched, String>> },
}

/// Файл для показу: де лежить (для архіву — тимчасова копія) і вміст, якщо вже прочитано.
type Fetched = (PathBuf, Option<Vec<u8>>);

/// Дістати файл з архіву у фоні.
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
    // великий файл, для якого немає перегляду, не діставати взагалі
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

/// Джерело для hex: файл на диску або байти з архіву.
pub enum HexSrc {
    File(PathBuf),
    Mem(Vec<u8>),
}

const HEX_CHUNK: u64 = 64 << 10;

/// Шістнадцятковий перегляд будь-якого файлу (і файлу в архіві).
pub fn hex(path: &Path) -> DocView {
    match crate::archive::virtual_parts(path) {
        Some((arc, inner)) => fetch(path, true, arc, inner),
        None => match std::fs::metadata(path) {
            Ok(m) => DocView::Hex { src: HexSrc::File(path.to_path_buf()), size: m.len(), cache_off: u64::MAX, cache: Vec::new() },
            Err(e) => DocView::Error(crate::model::io_err(&e)),
        },
    }
}

/// Рядок hex: зміщення, 16 байтів шістнадцятково (пробіл посередині) і текст (ASCII, інше — «.»).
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

/// Байти [off, off+len) з кешем шматків.
fn hex_read<'a>(src: &'a HexSrc, cache_off: &mut u64, cache: &'a mut Vec<u8>, off: u64, len: u64) -> &'a [u8] {
    match src {
        HexSrc::Mem(b) => {
            let a = (off as usize).min(b.len());
            &b[a..(a + len as usize).min(b.len())]
        }
        HexSrc::File(p) => {
            if off < *cache_off || off + len > *cache_off + cache.len() as u64 {
                use std::io::{Read, Seek, SeekFrom};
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

/// Чи може вбудований переглядач показати файл.
pub fn viewable(p: &Path) -> bool {
    crate::imaging::is_image(p) || TEXT_EXT.contains(&ext_of(p).as_str()) || crate::preview::handler_clsid(p).is_some()
}

/// Групи документів для вибору «у «Теці» чи програмою Windows» (0.44.8): (ключ, назва, розширення).
/// Розширення з `TEXT_EXT`, яких тут немає, — «Текст і код»; усе інше, що вміє переглядач, — «Інші».
/// Width of the Word document column in the viewer, points: an A4 page (794) plus margins.
const PAGE_W: f32 = 880.0;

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

/// Ключ групи документа за розширенням.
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

/// Список розширень з поля налаштувань («md; .txt, *.log») — малими, без «*.» і «.».
pub fn ext_set(s: &str) -> Vec<String> {
    s.split(|c: char| c == ';' || c == ',' || c.is_whitespace())
        .map(|x| x.trim().trim_start_matches('*').trim_start_matches('.').to_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Явний вибір для розширення: Some(true) — завжди в «Теці», Some(false) — завжди програмою Windows.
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

/// Подвійний клік по файлу (не фото й не архів) відкриває вбудований переглядач, а не програму Windows.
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

/// Файли, які Windows за подвійним кліком виконує (сценарії, .reg): подвійний клік їх запускає,
/// а не відкриває у вбудованому переглядачі (0.44.3); переглянути — Shift+Enter.
pub const RUN_EXT: &[&str] = &["bat", "cmd", "reg", "vbs", "vbe", "wsf"];

pub fn runs_on_open(p: &Path) -> bool {
    RUN_EXT.contains(&ext_of(p).as_str())
}

/// Байти → текст (UTF-8, UTF-16 з BOM, інакше кодування Windows); None — двійковий файл.
#[cfg(test)]
pub fn decode_text(b: &[u8]) -> Option<String> {
    decode_text_cp(b, 0)
}

/// Те саме з кодовою сторінкою для не-UTF-8 тексту: 0 — ANSI (1251), 1 — OEM (866, як пише консоль:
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

/// Підготувати перегляд неграфічного файлу.
pub fn open(path: &Path) -> DocView {
    // файл з архіву: текст — з пам'яті, решта — у тимчасову теку для обробника
    match crate::archive::virtual_parts(path) {
        Some((arc, inner)) => fetch(path, false, arc, inner),
        None => build(path, path.to_path_buf(), None),
    }
}

fn build(path: &Path, real: PathBuf, bytes: Option<Vec<u8>>) -> DocView {
    let ext = ext_of(path);
    let text_ext = TEXT_EXT.contains(&ext.as_str());
    let has_handler = crate::preview::handler_clsid(&real).is_some();
    // Markdown і HTML — обробником, якщо він є (PowerToys, браузер); інший текст — сами
    let prefer_handler = has_handler && (!text_ext || matches!(ext.as_str(), "md" | "markdown" | "html" | "htm"));
    if prefer_handler {
        return DocView::Host { file: real, host: None, error: None };
    }
    if text_ext || !has_handler {
        let data = match bytes {
            Some(b) => b,
            None => match std::fs::metadata(&real) {
                Ok(m) if m.len() as usize > MAX_TEXT * 4 && !text_ext => return DocView::Error(crate::i18n::t("Немає перегляду для цього типу файлів").into()),
                _ => match std::fs::read(&real) {
                    Ok(b) => b,
                    Err(e) => return DocView::Error(crate::model::io_err(&e)),
                },
            },
        };
        let cut = &data[..data.len().min(MAX_TEXT)];
        // .bat/.cmd у консольному кодуванні (OEM), а не ANSI — інакше кирилиця «кракозябрами»
        let cp = if matches!(ext.as_str(), "bat" | "cmd") { 1 } else { 0 };
        return match decode_text_cp(cut, cp) {
            Some(t) => DocView::Text { lines: t.lines().count(), markdown: is_md(path), text: t },
            // текстове розширення з двійковим вмістом — шістнадцятково: обробник Windows (Excel для .csv)
            // такого файла не малює, і вікно лишалося білим
            None => hex(path),
        };
    }
    DocView::Host { file: real, host: None, error: None }
}

impl DocView {
    /// Показати в `rect`; `hwnd` — вікно переглядача (для обробника), `hide` — сховати вікно обробника.
    pub fn ui(&mut self, ui: &mut Ui, hwnd: *mut core::ffi::c_void, hide: bool) {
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
            DocView::Host { file, host, error } => {
                if let Some(e) = error {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("⚠ {e}"), FontId::proportional(15.0), crate::theme::pal().error);
                    return;
                }
                let ppp = ui.ctx().pixels_per_point();
                // the Word previewer shows the document without pages: in a wide window the text spread
                // over the full width (headings centred in the window, a narrow table on the left) — so a
                // centred column as wide as an A4 page with margins
                let mut rect = rect;
                if doc_group(&ext_of(file)) == "word" && rect.width() > PAGE_W {
                    rect = egui::Rect::from_center_size(rect.center(), egui::vec2(PAGE_W, rect.height()));
                }
                let r = [(rect.min.x * ppp) as i32, (rect.min.y * ppp) as i32, (rect.max.x * ppp) as i32, (rect.max.y * ppp) as i32];
                if host.is_none() && !hwnd.is_null() {
                    match crate::preview::PreviewHost::open(hwnd, file, r) {
                        Ok(h) => *host = Some(h),
                        Err(e) => *error = Some(e),
                    }
                }
                match host {
                    Some(h) => {
                        h.place(r);
                        h.show(!hide);
                    }
                    None => {
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Завантаження…"), FontId::proportional(15.0), Color32::GRAY);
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
            DocView::Text { lines, .. } => crate::tr!("текст · {lines} рядків", lines),
            DocView::Hex { size, .. } => format!("hex · {}", crate::model::fmt_size(*size)),
            DocView::Error(_) | DocView::Loading { .. } => String::new(),
        }
    }

    #[cfg(test)]
    pub fn is_hex(&self) -> bool {
        matches!(self, DocView::Hex { .. } | DocView::Loading { hex: true, .. })
    }
}

/// Текст із номерами рядків.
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

/// Рядок Markdown з **жирним**, *курсивом*, `кодом` і [посиланнями](url).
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
    // трохи яскравіше для жирного
    Color32::from_rgb(c.r().saturating_add(25), c.g().saturating_add(25), c.b().saturating_add(25))
}

/// Простий рендер Markdown: заголовки, абзаци, списки, цитати, код, таблиці, лінії.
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
    fn binary_text_file_is_hex() {
        // .csv з нулями (двійковий вміст): не обробнику Windows, а шістнадцятковий перегляд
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
        // «Тест» у 866 (OEM) і 1251 (ANSI)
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
        // читання з файлу шматками
        let p = std::env::temp_dir().join("teka-hex-test.bin");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let DocView::Hex { src, size, mut cache_off, mut cache } = hex(&p) else { panic!() };
        assert_eq!(size, 200_000);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 70_000, 32), &data[70_000..70_032]);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 199_990, 32), &data[199_990..]);
        assert_eq!(hex_read(&src, &mut cache_off, &mut cache, 10, 16), &data[10..26]);
        let _ = std::fs::remove_file(&p);
        // двійковий файл без обробника відкривається в hex
        let b = std::env::temp_dir().join("teka-hex-test.zzq");
        std::fs::write(&b, [0u8, 1, 2, 3]).unwrap();
        assert!(open(&b).is_hex());
        let _ = std::fs::remove_file(&b);
    }
}
