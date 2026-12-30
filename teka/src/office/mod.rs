//! Word and Excel files (.docx, .xlsx and their kin) shown without any other program: the readers (`ooxml`, `docx`, `xlsx`,
//! `numfmt`) and the views (`view`). A readable content, not a print layout.

pub mod cond;
pub mod docx;
pub mod numfmt;
pub mod old;
pub mod ooxml;
pub mod pptx;
pub mod view;
pub mod xlsx;

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, Color32, ColorImage, Key, Modifiers, Ui};

use ooxml::Fault;

/// A bigger file is not opened: it is kept in memory while it is read.
const MAX_FILE: u64 = 512 << 20;

pub enum Office {
    Loading(Receiver<Result<Shown, Why>>),
    Ready(Shown),
}

pub enum Shown {
    Doc(Box<view::DocUi>),
    Book(Box<view::BookUi>),
}

pub enum Why {
    /// Written by a program from before 2007, or something else under this extension.
    Other,
    Password,
    Damaged,
    TooBig,
    Read(String),
}

impl Office {
    /// Returns at once: the file is read and laid out in a thread of its own.
    pub fn open(path: PathBuf, bytes: Option<Vec<u8>>, book: bool) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(load(path, bytes, book));
            crate::win::wake();
        });
        Office::Loading(rx)
    }

    /// Some — it cannot be shown, and why.
    pub fn ui(&mut self, ui: &mut Ui, dark: bool, keys: bool) -> Option<Why> {
        if let Office::Loading(rx) = self {
            match rx.try_recv() {
                Ok(Ok(v)) => *self = Office::Ready(v),
                Ok(Err(e)) => return Some(e),
                Err(TryRecvError::Disconnected) => return Some(Why::Damaged),
                Err(TryRecvError::Empty) => {
                    ui.centered_and_justified(|ui| ui.spinner());
                    return None;
                }
            }
        }
        let Office::Ready(v) = self else { return None };
        let c = colors(dark);
        // the bars and the shades at the edges are of the paper, not of the program: on white they were black or not to be seen
        let mut v2 = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v2.panel_fill = c.back;
        v2.window_fill = c.back;
        v2.selection = ui.visuals().selection;
        *ui.visuals_mut() = v2;
        ui.spacing_mut().scroll.fade.strength = 0.0;
        ui.painter().rect_filled(ui.max_rect(), 0.0, c.back);
        if keys {
            v.keys(ui);
        }
        // what is painted comes out of a file of anybody: a fault there must not close Teka
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match v {
            Shown::Doc(d) => {
                d.ui(ui, &c);
                // the address comes from the file: only pages of the internet are opened
                if let Some(url) = d.take_link().filter(|u| crate::mdpics::is_web(u)) {
                    crate::win::open_url(&url);
                }
            }
            Shown::Book(b) => {
                b.keys = keys;
                b.ui(ui, &c);
            }
        }));
        painted.is_err().then_some(Why::Damaged)
    }

    pub fn zoom(&self) -> Option<f32> {
        match self {
            Office::Ready(Shown::Doc(d)) => Some(d.zoom()),
            Office::Ready(Shown::Book(b)) => Some(b.zoom()),
            Office::Loading(_) => None,
        }
    }

    pub fn set_zoom(&mut self, z: f32) {
        match self {
            Office::Ready(Shown::Doc(d)) => d.set_zoom(z),
            Office::Ready(Shown::Book(b)) => b.set_zoom(z),
            Office::Loading(_) => {}
        }
    }
}

impl Shown {
    fn keys(&mut self, ui: &Ui) {
        let hit = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        const END: i32 = i32::MAX / 4;
        match self {
            Shown::Doc(d) => {
                let page = d.page();
                for (k, by) in [
                    (Key::PageDown, page),
                    (Key::PageUp, -page),
                    (Key::ArrowDown, 60.0),
                    (Key::ArrowUp, -60.0),
                    (Key::Home, f32::NEG_INFINITY),
                    (Key::End, f32::INFINITY),
                ] {
                    if hit(k) {
                        d.scroll_by(by);
                    }
                }
            }
            Shown::Book(b) => {
                for (k, rows, cols) in [(Key::ArrowDown, 1, 0), (Key::ArrowUp, -1, 0), (Key::ArrowLeft, 0, -1), (Key::ArrowRight, 0, 1), (Key::PageDown, 20, 0), (Key::PageUp, -20, 0), (Key::Home, -END, 0), (Key::End, END, 0)] {
                    if hit(k) {
                        b.move_cell(rows, cols);
                    }
                }
            }
        }
    }
}

/// The document once more, for the printer; the error in words.
pub fn for_print(path: PathBuf, bytes: Option<Vec<u8>>, book: bool) -> Result<Shown, String> {
    load(path, bytes, book).map_err(|e| crate::docview::office_fault(e).unwrap_or_else(|| crate::i18n::t("Немає чого друкувати").into()))
}

fn load(path: PathBuf, bytes: Option<Vec<u8>>, book: bool) -> Result<Shown, Why> {
    let bytes = match bytes {
        Some(b) => b,
        None => {
            let big = std::fs::metadata(&path).map_err(|e| Why::Read(crate::model::io_err(&e)))?.len() > MAX_FILE;
            if big {
                return Err(Why::TooBig);
            }
            std::fs::read(&path).map_err(|e| Why::Read(crate::model::io_err(&e)))?
        }
    };
    let why = |f| match f {
        Fault::Password => Why::Password,
        Fault::TooBig => Why::TooBig,
        Fault::Damaged => Why::Damaged,
        Fault::OldFormat | Fault::NotThis => Why::Other,
    };
    // a page or a text of RTF under this name is not damaged, it is something else
    if matches!(bytes.trim_ascii_start().first(), Some(b'{' | b'<')) {
        return Err(Why::Other);
    }
    // a file of before 2007 is written anew, in memory, as the one of today
    let bytes = if bytes.starts_with(&old::SIGN) { old::convert(&bytes).map_err(why)? } else { bytes };
    Ok(if book {
        let book = xlsx::parse(&bytes).map_err(why)?;
        let pieces = book.sheets.iter().any(|s| !s.objects.is_empty()).then(|| pieces(bytes, &book));
        let mut b = view::BookUi::new(book);
        b.pieces = pieces;
        b.words = words();
        b.locale = locale();
        Shown::Book(Box::new(b))
    } else {
        let mut d = view::DocUi::new(docx::parse(&bytes).map_err(why)?, Arc::new(picture));
        d.words = words();
        Shown::Doc(Box::new(d))
    })
}

/// Draws the charts, pictures and shapes of the sheets in a background thread.
fn pieces(bytes: Vec<u8>, book: &xlsx::Book) -> view::Pieces {
    let parts: Vec<String> = book.sheets.iter().map(|s| s.drawing.clone()).collect();
    let theme = book.theme.clone();
    let (ask, asked) = channel::<view::Wanted>();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        crate::win::com_init();
        let all = pptx::Pieces::new(bytes, &theme);
        while let Ok(w) = asked.recv() {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| all.draw(parts.get(w.sheet)?, w.index, w.size, w.margin, w.width, w.paper))).ok().flatten();
            let image = made.map(|(a, b, px)| ColorImage::from_rgba_premultiplied([a as usize, b as usize], &px));
            if tell.send((w, image)).is_err() {
                break;
            }
            crate::win::wake();
        }
    });
    view::Pieces::new(ask, told)
}

/// A picture of a document, in a background thread.
fn picture(b: &[u8], max: u32) -> Option<ColorImage> {
    crate::win::com_init();
    let i = crate::imaging::decode_for(std::path::Path::new("picture"), b, Some(max)).ok()?;
    Some(ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba))
}

fn words() -> view::Words {
    let t = |s: &str| crate::i18n::saved(s).to_string();
    view::Words {
        notes: t("Виноски"),
        picture: t("Зображення"),
        chart: t("Діаграма"),
        diagram: t("Схема"),
        cut: t("Документ завеликий: показано лише початок"),
        empty: t("Порожній аркуш"),
        chart_sheet: t("На цьому аркуші лише діаграма"),
        partly: crate::i18n::t("Показано не все").into(),
        lacks: [
            crate::i18n::t("• Діаграми нових видів (карта, водоспад, дерево) позначено рамкою.").into(),
            crate::i18n::t("• Об'ємні діаграми намальовано плоскими.").into(),
            crate::i18n::t("• Деякі правила умовного форматування «Тека» не розуміє: їхніх кольорів тут немає.").into(),
            crate::i18n::t("• Кнопок, зрізів та інших елементів керування не показано.").into(),
        ],
        doc_lacks: [
            crate::i18n::t("• Фігур, стрілок і ліній не показано.").into(),
            crate::i18n::t("• Діаграми та схеми позначено рамкою.").into(),
            crate::i18n::t("• Верхніх і нижніх колонтитулів не показано.").into(),
        ],
    }
}

/// Paper and ink: white as in Word, or the dark look of the documents.
pub fn colors(dark: bool) -> view::Colors {
    let g = Color32::from_gray;
    let pl = crate::theme::pal();
    let bold = egui::FontFamily::Name(crate::docview::BOLD.into());
    if dark {
        view::Colors { back: g(28), desk: g(17), text: g(228), dim: g(150), line: g(64), link: Color32::from_rgb(110, 175, 255), head: g(38), accent: pl.accent, bold }
    } else {
        view::Colors { back: g(255), desk: pl.panel, text: g(0), dim: g(110), line: g(208), link: Color32::from_rgb(0, 95, 184), head: g(243), accent: pl.accent, bold }
    }
}

/// Dates and numbers of a sheet as this Windows writes them.
fn locale() -> numfmt::Locale {
    use windows_sys::Win32::Globalization::GetLocaleInfoEx;
    const GENITIVE: u32 = 0x1000_0000;
    let get = |what: u32| {
        let mut b = [0u16; 90];
        let n = unsafe { GetLocaleInfoEx(std::ptr::null(), what, b.as_mut_ptr(), b.len() as i32) };
        (n > 1).then(|| String::from_utf16_lossy(&b[..n as usize - 1]))
    };
    let mut l = if crate::i18n::is_uk() { numfmt::Locale::uk() } else { numfmt::Locale::default() };
    let one = |s: Option<String>| s.and_then(|s| s.chars().next());
    l.decimal = one(get(0x0E)).unwrap_or(l.decimal);
    l.thousands = one(get(0x0F)).unwrap_or(l.thousands);
    // Windows writes the month with M, a sheet — with m
    if let Some(d) = get(0x1F) {
        l.date = d.to_lowercase();
    }
    for i in 0..12 {
        let k = i as u32;
        let set = |to: &mut String, what| {
            if let Some(s) = get(what) {
                *to = s;
            }
        };
        set(&mut l.months[i], 0x38 + k);
        set(&mut l.months_of[i], (0x38 + k) | GENITIVE);
        set(&mut l.months_short[i], 0x44 + k);
        if i < 7 {
            // Windows counts from Monday
            set(&mut l.days[(i + 1) % 7], 0x2A + k);
            set(&mut l.days_short[(i + 1) % 7], 0x31 + k);
        }
    }
    l
}
