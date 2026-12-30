//! Printing the list of files: the print window of Windows, then the pages are painted by GDI (until 0.60 a page for the browser).
//! The window of Windows and the work go on in a thread of their own, so Teka's window does not stand still: a printer that writes
//! a file (PDF) asks for its name in `StartDocW` and waits there. How the pages look — `Layout`; it needs only a DC and the
//! measures of the paper, so the tests paint into a picture.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};

use crate::i18n::t;
use crate::win::wide;

/// What is printed.
pub struct Table {
    pub title: String,
    pub note: String,
    /// The title of a column, whether its texts stand at the right.
    pub heads: Vec<(String, bool)>,
    /// Whether it is a folder, the texts of the columns.
    pub rows: Vec<(bool, Vec<String>)>,
    /// A text: letters of one width, no heads and no lines between the rows.
    pub plain: bool,
}

/// What goes to the printer.
pub enum What {
    List(Table),
    Doc(crate::printdoc::What),
}

/// Why the printing has ended before its end.
pub enum Stop {
    Cancelled,
    Wrong(String),
}

impl From<String> for Stop {
    fn from(s: String) -> Stop {
        Stop::Wrong(s)
    }
}

/// The paper in the dots of the printer; the origin is the corner of what the printer can reach.
#[derive(Clone, Copy)]
pub struct Paper {
    pub dpi: (i32, i32),
    /// Left, top, right, bottom of what is painted.
    pub room: (i32, i32, i32, i32),
}

impl Paper {
    /// `edge` — the margin in millimetres.
    fn of(dc: HDC, edge_mm: i32) -> Paper {
        let g = |i: u32| unsafe { GetDeviceCaps(dc, i as i32) };
        let dpi = (g(LOGPIXELSX).max(36), g(LOGPIXELSY).max(36));
        let edge = |whole: i32, off: i32, reach: i32, dpi: i32| {
            // never where the printer does not reach
            let m = dpi * edge_mm * 10 / 254;
            let (a, b) = ((m - off).max(0), (whole - m - off).min(reach));
            if b - a > dpi { (a, b) } else { (0, reach.max(1)) }
        };
        let x = edge(g(PHYSICALWIDTH), g(PHYSICALOFFSETX), g(HORZRES), dpi.0);
        let y = edge(g(PHYSICALHEIGHT), g(PHYSICALOFFSETY), g(VERTRES), dpi.1);
        Paper { dpi, room: (x.0, y.0, x.1, y.1) }
    }

    /// All that the printer can reach.
    fn whole(dc: HDC) -> Paper {
        let g = |i: u32| unsafe { GetDeviceCaps(dc, i as i32) };
        Paper { room: (0, 0, g(HORZRES).max(1), g(VERTRES).max(1)), ..Paper::of(dc, 0) }
    }

    /// Points (1/72 of an inch) across and down.
    fn x(&self, pt: f32) -> i32 {
        (pt * self.dpi.0 as f32 / 72.0).round() as i32
    }

    fn y(&self, pt: f32) -> i32 {
        (pt * self.dpi.1 as f32 / 72.0).round() as i32
    }
}

struct Font(HFONT);

impl Font {
    fn new(p: &Paper, pt: f32, bold: bool, plain: bool) -> Font {
        let name = wide(if plain { "Consolas" } else { "Segoe UI" });
        Font(unsafe { CreateFontW(-p.y(pt).max(1), 0, 0, 0, if bold { 600 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, name.as_ptr()) })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0 as _) };
    }
}

/// Where everything stands: measured once for all pages.
struct Layout {
    /// Only to let go of the letters at the end.
    dc: HDC,
    paper: Paper,
    text: Font,
    bold: Font,
    title: Font,
    small: Font,
    /// Widths of the columns with their room.
    cols: Vec<i32>,
    /// Heights: of the title, of the line under it, of the heads, of the foot.
    top: (i32, i32),
    head: i32,
    foot: i32,
    /// The rows of every page (from, to) and their heights.
    pages: Vec<(usize, usize)>,
    rows: Vec<i32>,
    /// Room at the sides of a cell and above and under its text; the width of the mark of a folder.
    pad: (i32, i32),
    mark: i32,
}

impl Drop for Layout {
    fn drop(&mut self) {
        // letters that are chosen in a DC are not deleted
        unsafe { SelectObject(self.dc, GetStockObject(SYSTEM_FONT)) };
    }
}

const WRAP: u32 = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
/// Longer texts are cut: no page has room for them, and measuring them takes its time.
const LONGEST: usize = 2000;

/// The text for Windows and its length. It ends with a zero that is not counted: `DrawTextW` looks at the first letter also when
/// there is none, and an empty cell (the size of a folder) ended the program.
fn units(s: &str) -> (Vec<u16>, i32) {
    let more = s.chars().nth(LONGEST).map(|_| '…');
    let mut w: Vec<u16> = s.chars().take(LONGEST).chain(more).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().encode_utf16().collect();
    let n = w.len() as i32;
    w.push(0);
    (w, n)
}

unsafe fn width(dc: HDC, s: &str) -> i32 {
    let (w, n) = units(s);
    let mut z = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(dc, w.as_ptr(), n, &mut z);
    z.cx
}

/// The height of a text in a place so wide.
unsafe fn height(dc: HDC, s: &str, wide: i32) -> i32 {
    let (mut w, n) = units(if s.is_empty() { " " } else { s });
    let mut r = RECT { left: 0, top: 0, right: wide.max(1), bottom: 0 };
    DrawTextW(dc, w.as_mut_ptr(), n, &mut r, WRAP | DT_CALCRECT);
    r.bottom
}

unsafe fn text(dc: HDC, s: &str, (l, t, r, b): (i32, i32, i32, i32), how: u32) {
    let (mut w, n) = units(s);
    if n == 0 {
        return;
    }
    // Windows leaves out a last line that is a hair too high, and in the window the letters are not exactly those of the printer
    let more = if how & DT_EDITCONTROL != 0 { (b - t) / 10 + 3 } else { 0 };
    let mut r = RECT { left: l, top: t, right: r, bottom: b + more };
    DrawTextW(dc, w.as_mut_ptr(), n, &mut r, how);
}

unsafe fn fill(dc: HDC, (l, t, r, b): (i32, i32, i32, i32), grey: u32) {
    let brush = CreateSolidBrush(grey * 0x01_0101);
    FillRect(dc, &RECT { left: l, top: t, right: r, bottom: b }, brush);
    DeleteObject(brush as _);
}

/// Widths for columns that want `want` in a room of `room`: the narrow ones have what they need, the wide ones share the rest.
fn share(want: &[i32], room: i32) -> Vec<i32> {
    if want.iter().map(|w| *w as i64).sum::<i64>() <= room as i64 {
        return want.to_vec();
    }
    let (mut left, mut many) = (room, want.len() as i32);
    let mut order: Vec<usize> = (0..want.len()).collect();
    order.sort_by_key(|i| want[*i]);
    let mut out = vec![0; want.len()];
    for i in order {
        out[i] = want[i].min(left / many.max(1)).max(1);
        left -= out[i];
        many -= 1;
    }
    out
}

impl Layout {
    /// `None` — there are too many columns for this paper.
    unsafe fn new(dc: HDC, paper: Paper, tab: &Table) -> Option<Layout> {
        let (l, t, r, b) = paper.room;
        let room = r - l;
        // the biggest letters with which every column has its room; a single long name is no reason for small ones
        let enough = paper.x(70.0);
        const FULL: f32 = 9.0;
        let pad = (paper.x(4.0), if tab.plain { 0 } else { paper.y(2.0) });
        let folders = tab.rows.iter().any(|r| r.0);
        // the texts are measured once, in the biggest letters: a hundred thousand rows take their time
        let (text, bold) = (Font::new(&paper, FULL, false, tab.plain), Font::new(&paper, FULL, true, false));
        SelectObject(dc, bold.0 as _);
        let mut wide: Vec<i32> = tab.heads.iter().map(|h| width(dc, &h.0)).collect();
        SelectObject(dc, text.0 as _);
        for (_, row) in &tab.rows {
            for (w, s) in wide.iter_mut().zip(row) {
                *w = (*w).max(width(dc, s));
            }
        }
        let mut pt = FULL;
        let (cols, mark) = loop {
            let mark = if folders { paper.x(pt * 1.7) } else { 0 };
            // (small letters are not exactly in proportion)
            let spare = if pt < FULL { 1.04 } else { 1.0 };
            let want: Vec<i32> = wide.iter().enumerate().map(|(i, w)| (*w as f32 * pt / FULL * spare).ceil() as i32 + if i == 0 { mark } else { 0 } + pad.0 * 2 + 1).collect();
            let cols = share(&want, room);
            if cols.iter().zip(&want).all(|(c, w)| c >= w || *c >= enough) {
                break (cols, mark);
            }
            if pt <= 6.0 {
                // a letter in every line is no list, and a row would be a page high
                if cols.iter().zip(&want).any(|(c, w)| c < w && *c < paper.x(28.0)) {
                    SelectObject(dc, GetStockObject(SYSTEM_FONT));
                    return None;
                }
                break (cols, mark);
            }
            pt -= 1.0;
        };
        SelectObject(dc, GetStockObject(SYSTEM_FONT));
        let (text, bold) = if pt < FULL { (Font::new(&paper, pt, false, tab.plain), Font::new(&paper, pt, true, false)) } else { (text, bold) };
        let (title, small) = (Font::new(&paper, 13.0, true, false), Font::new(&paper, 8.0, false, false));
        SelectObject(dc, title.0 as _);
        let h1 = height(dc, &tab.title, room).min((b - t) / 3);
        SelectObject(dc, small.0 as _);
        let line = height(dc, "Ag", room);
        let foot = line + paper.y(6.0);
        let h2 = line + paper.y(8.0);
        SelectObject(dc, bold.0 as _);
        // the heads and a row have at most a part of the page, or nothing else would fit on it
        let body = b - t - foot;
        let head = if tab.plain { 0 } else { tab.heads.iter().zip(&cols).enumerate().map(|(i, (h, w))| height(dc, &h.0, w - pad.0 * 2 - if i == 0 { mark } else { 0 })).max().unwrap_or(0).min(body / 3) + pad.1 * 2 };
        SelectObject(dc, text.0 as _);
        let mut rows = Vec::with_capacity(tab.rows.len());
        let one = height(dc, "Ag", room);
        let (mut pages, mut from, mut y) = (Vec::new(), 0, h1 + h2 + head);
        for (n, (_, row)) in tab.rows.iter().enumerate() {
            let mut h = one;
            for (i, s) in row.iter().enumerate().take(cols.len()) {
                let w = cols[i] - pad.0 * 2 - if i == 0 { mark } else { 0 };
                if width(dc, s) > w {
                    h = h.max(height(dc, s, w));
                }
            }
            let h = h.min(body - head - h1 - h2 - pad.1 * 2).max(1) + pad.1 * 2;
            rows.push(h);
            if y + h > body && n > from {
                pages.push((from, n));
                from = n;
                y = head;
            }
            y += h;
        }
        pages.push((from, tab.rows.len()));
        Some(Layout { dc, paper, text, bold, title, small, cols, top: (h1, h2), head, foot, pages, rows, pad, mark })
    }

    unsafe fn paint(&self, dc: HDC, tab: &Table, page: usize) {
        let (l, t, r, b) = self.paper.room;
        let hair = self.paper.y(0.5).max(1);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0);
        let mut y = t;
        if page == 0 {
            SelectObject(dc, self.title.0 as _);
            text(dc, &tab.title, (l, y, r, y + self.top.0), WRAP);
            y += self.top.0;
            SelectObject(dc, self.small.0 as _);
            SetTextColor(dc, 0x60_6060);
            text(dc, &tab.note, (l, y, r, y + self.top.1), DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS);
            y += self.top.1;
        }
        let wide: i32 = self.cols.iter().sum();
        SetTextColor(dc, 0);
        SelectObject(dc, self.bold.0 as _);
        if !tab.plain {
            fill(dc, (l, y, l + wide, y + self.head), 0xEE);
        }
        let mut x = l;
        for (i, ((name, right), w)) in tab.heads.iter().zip(&self.cols).enumerate() {
            let mark = if i == 0 { self.mark } else { 0 };
            text(dc, name, (x + self.pad.0 + mark, y + self.pad.1, x + w - self.pad.0, y + self.head - self.pad.1), WRAP | if *right { DT_RIGHT } else { 0 });
            x += w;
        }
        y += self.head;
        if !tab.plain {
            fill(dc, (l, y - hair * 2, l + wide, y), 0x80);
        }
        SelectObject(dc, self.text.0 as _);
        let (from, to) = self.pages[page];
        for n in from..to {
            let (folder, row) = &tab.rows[n];
            let bottom = y + self.rows[n];
            let mut x = l;
            for (i, (s, w)) in row.iter().zip(&self.cols).enumerate() {
                let mut a = x + self.pad.0;
                if i == 0 {
                    if *folder {
                        self.folder(dc, a, y + self.pad.1);
                    }
                    a += self.mark;
                }
                let right = tab.heads[i].1;
                // the numbers of the lines are pale
                SetTextColor(dc, if tab.plain && i == 0 { 0x80_8080 } else { 0 });
                text(dc, s, (a, y + self.pad.1, x + w - self.pad.0, bottom - self.pad.1), WRAP | if right { DT_RIGHT } else { 0 });
                x += w;
            }
            y = bottom;
            if !tab.plain {
                fill(dc, (l, y - hair, l + wide, y), 0xD0);
            }
        }
        // the foot: what it is, which page
        SelectObject(dc, self.small.0 as _);
        SetTextColor(dc, 0x60_6060);
        let num = format!("{} / {}", page + 1, self.pages.len());
        let nw = width(dc, &num) + self.pad.0 * 4;
        let y = b - self.foot + self.paper.y(6.0);
        text(dc, &tab.title, (l, y, r - nw, b), DT_NOPREFIX | DT_SINGLELINE | DT_PATH_ELLIPSIS);
        text(dc, &num, (r - nw, y, r, b), DT_NOPREFIX | DT_SINGLELINE | DT_RIGHT);
    }

    /// A small folder before the name.
    unsafe fn folder(&self, dc: HDC, x: i32, y: i32) {
        // (as wide as the letters are high; the mark has a little room behind it)
        let w = self.mark * 7 / 10;
        let h = w * 3 / 4;
        let y = y + w / 5;
        fill(dc, (x, y, x + w / 2, y + h / 3), 0x80);
        fill(dc, (x, y + h / 5, x + w, y + h), 0x80);
    }
}

/// How the printing goes.
#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// The window of Windows is open.
    Asking,
    /// The printer is chosen: the list is being measured, or the printer has not answered yet.
    Ready,
    /// Page, of how many (0 — not known).
    Page(usize, usize),
    /// So many pages went to the printer; nothing — the user has cancelled.
    Done(Result<Option<usize>, String>),
}

#[derive(Clone)]
pub struct Job {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl Job {
    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Print no further; a printer that does not answer is not waited for.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn new(s: State) -> Job {
        Job { state: Arc::new(Mutex::new(s)), stop: Arc::default() }
    }

    pub fn end(&self, r: Result<usize, Stop>, ctx: &egui::Context) {
        self.set(State::Done(match r {
            Ok(n) => Ok(Some(n)),
            Err(Stop::Cancelled) => Ok(None),
            Err(Stop::Wrong(e)) => Err(e),
        }), ctx);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn set(&self, s: State, ctx: &egui::Context) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
        ctx.request_repaint();
    }
}

/// The job in the hands of the thread that prints: if it ends without a word (a panic, a thread that has gone), the job ends too, or
/// every next printing would hear “already under way”, and an update would wait for ever.
pub struct Running {
    pub job: Job,
    ctx: egui::Context,
}

impl Running {
    pub fn new(job: Job, ctx: egui::Context) -> Running {
        Running { job, ctx }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !matches!(self.job.state(), State::Done(_)) {
            self.job.set(State::Done(Err(crate::errtext::os(31))), &self.ctx);
        }
    }
}

impl What {
    /// The name for the queue of the printer and the title of the window.
    pub fn name(&self) -> String {
        match self {
            What::List(t) => t.title.clone(),
            What::Doc(d) => d.name(),
        }
    }
}

/// The printer the user has chosen.
pub struct Chosen {
    dc: HDC,
    /// A document is begun and not ended: it is given up when this goes away, also after a panic.
    begun: bool,
    /// From page to page; empty — all.
    ranges: Vec<(u32, u32)>,
    /// Where the printer writes its file (only in tests).
    file: Option<Vec<u16>>,
}

impl Chosen {
    /// None — there is no such printer. The DC belongs to this from now on.
    pub fn new(dc: HDC, ranges: Vec<(u32, u32)>) -> Option<Chosen> {
        #[allow(unused_mut)]
        let mut c = (!dc.is_null()).then_some(Chosen { dc, begun: false, ranges, file: None })?;
        // a test copy asks for no names of files
        #[cfg(debug_assertions)]
        if crate::testapi::enabled() {
            c.file = Some(wide(&std::env::var_os("TEKA_TEST_PRINT")?));
        }
        Some(c)
    }
}

impl Drop for Chosen {
    fn drop(&mut self) {
        unsafe {
            if self.begun {
                AbortDoc(self.dc);
            }
            DeleteDC(self.dc);
        }
    }
}

/// The DC goes into another thread, one at a time uses it.
struct Hand(Result<Option<Chosen>, String>);
unsafe impl Send for Hand {}

/// Ask by the window of Windows and print; `owner` — the window that it belongs to.
pub fn by_windows(mut work: Work, owner: isize, st: &Job, ctx: &egui::Context) {
    // that window needs a thread of its own kind (STA), the pages of a PDF another one
    let asked = std::thread::scope(|s| {
        s.spawn(|| {
            crate::win::com_init();
            // (a viewer may have been closed meanwhile)
            let there = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(owner as *mut c_void) } != 0;
            Hand(ask(if there { owner } else { crate::system::main_window() as isize }))
        })
        .join()
    });
    // (Windows turns no pages by itself there: a photo that lies is stood up)
    work.turn = true;
    let r = match asked {
        Ok(Hand(Ok(Some(to)))) => {
            st.set(State::Ready, ctx);
            send(work, to, 1, st, ctx)
        }
        Ok(Hand(Ok(None))) => Err(Stop::Cancelled),
        Ok(Hand(Err(e))) => Err(Stop::Wrong(e)),
        Err(_) => Err(Stop::Wrong(crate::errtext::os(31))),
    };
    st.end(r, ctx);
}

enum Body {
    List(Table, Option<Layout>),
    Doc(crate::printdoc::Source),
}

/// What is printed, laid out for one printer: for the pages in the window and for those on paper.
pub struct Work {
    name: String,
    body: Body,
    paper: Paper,
    whole: Paper,
    /// Turn what lies on a sheet that stands.
    pub turn: bool,
    /// The margin in millimetres.
    pub edge: i32,
}

/// The usual margin.
pub const EDGE: i32 = 12;

impl Work {
    pub fn open(what: What) -> Result<Work, Stop> {
        let name = what.name();
        let body = match what {
            What::List(t) => Body::List(t, None),
            What::Doc(d) => Body::Doc(crate::printdoc::Source::open(d)?),
        };
        let none = Paper { dpi: (1, 1), room: (0, 0, 1, 1) };
        Ok(Work { name, body, paper: none, whole: none, turn: false, edge: EDGE })
    }

    /// Better on a sheet that lies: a wide photo, slides.
    pub fn lies(&self) -> bool {
        matches!(&self.body, Body::Doc(d) if d.lies())
    }

    pub fn sheets(&self) -> (Vec<(usize, String)>, Option<usize>) {
        if let Body::Doc(d) = &self.body { (d.sheets(), d.chosen()) } else { (Vec::new(), None) }
    }

    pub fn choose(&mut self, n: Option<usize>) {
        if let Body::Doc(d) = &mut self.body {
            d.choose(n);
        }
    }

    /// Lays it out for the printer of this DC.
    /// # Safety
    /// The DC lives until `clear` or the next `lay`.
    pub unsafe fn lay(&mut self, dc: HDC) -> Result<(), Stop> {
        self.clear();
        (self.paper, self.whole) = (Paper::of(dc, self.edge), Paper::whole(dc));
        match &mut self.body {
            Body::List(tab, lay) => {
                *lay = Layout::new(dc, self.paper, tab);
                if lay.is_none() {
                    return Err(Stop::Wrong(t("забагато стовпців для цього аркуша; приберіть зайві або виберіть альбомний").into()));
                }
                Ok(())
            }
            Body::Doc(d) => d.lay(&self.paper),
        }
    }

    /// Lets go of the letters: before the DC goes away.
    pub fn clear(&mut self) {
        if let Body::List(_, lay) = &mut self.body {
            *lay = None;
        }
    }

    pub fn count(&self) -> Option<usize> {
        match &self.body {
            Body::List(_, lay) => Some(lay.as_ref().map_or(0, |l| l.pages.len())),
            Body::Doc(d) => d.count(),
        }
    }

    /// The page `n`; `wanted` — paint it, after `begin`. False — there is no such page.
    /// # Safety
    /// `lay` has been called; `dc` is a DC in the dots of that printer.
    pub unsafe fn page(&mut self, dc: HDC, n: usize, wanted: bool, begin: &mut dyn FnMut() -> Result<(), Stop>) -> Result<bool, Stop> {
        match &mut self.body {
            Body::List(tab, Some(lay)) if n < lay.pages.len() => {
                if wanted {
                    begin()?;
                    lay.paint(dc, tab, n);
                }
                Ok(true)
            }
            Body::List(..) => Ok(false),
            Body::Doc(d) => d.page(dc, &self.paper, &self.whole, self.turn, n, wanted, begin),
        }
    }
}

/// All of it to the printer, `times` times. How many pages have gone.
pub fn send(mut work: Work, mut to: Chosen, times: u16, st: &Job, ctx: &egui::Context) -> Result<usize, Stop> {
    let dc = to.dc;
    let r = unsafe { work.lay(dc) }.and_then(|_| {
        let mut done = 0;
        for _ in 0..times.max(1) {
            done += once(&mut work, &mut to, done, times.max(1) as usize, st, ctx)?;
        }
        to.begun = false;
        if unsafe { EndDoc(dc) } <= 0 { Err(failed()) } else { Ok(done) }
    });
    // the letters go before the DC
    work.clear();
    r
}

fn once(work: &mut Work, to: &mut Chosen, before: usize, times: usize, st: &Job, ctx: &egui::Context) -> Result<usize, Stop> {
    let dc = to.dc;
    let name = wide(&work.name);
    let last = to.ranges.iter().map(|(a, b)| *a.max(b)).max();
    let (mut n, mut done) = (0, 0);
    loop {
        if last.is_some_and(|l| n >= l as usize) {
            break;
        }
        let wanted = in_ranges(&to.ranges, n);
        let count = work.count();
        let mut begin = || {
            if st.stopped() {
                return Err(Stop::Cancelled);
            }
            if !to.begun {
                let d = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: name.as_ptr(), lpszOutput: to.file.as_ref().map_or(null(), |f| f.as_ptr()), lpszDatatype: null(), fwType: 0 };
                // (here a printer that writes a file asks for its name)
                if unsafe { StartDocW(dc, &d) } <= 0 {
                    return Err(failed());
                }
                to.begun = true;
            }
            let of = count.map_or(0, |c| chosen(&to.ranges, c) * times);
            st.set(State::Page(before + done + 1, of), ctx);
            if unsafe { StartPage(dc) } <= 0 { Err(failed()) } else { Ok(()) }
        };
        // SAFETY: laid out for this very DC
        if !unsafe { work.page(dc, n, wanted, &mut begin) }? {
            break;
        }
        if wanted {
            if unsafe { EndPage(dc) } <= 0 {
                return Err(failed());
            }
            done += 1;
        }
        if st.stopped() {
            return Err(Stop::Cancelled);
        }
        n += 1;
    }
    if done == 0 {
        return Err(Stop::Wrong(crate::tr!("такої сторінки немає, усього сторінок: {}", n)));
    }
    Ok(done)
}

/// What a function of printing says when it fails: the user has cancelled, or an error.
fn failed() -> Stop {
    match unsafe { GetLastError() } {
        // ERROR_PRINT_CANCELLED, ERROR_CANCELLED
        63 | 1223 => Stop::Cancelled,
        // (some drivers say nothing: “general failure”)
        0 => Stop::Wrong(crate::errtext::os(31)),
        e => Stop::Wrong(crate::errtext::os(e)),
    }
}

/// Whether the page `n` (from nothing) is among the chosen ones.
pub fn in_ranges(ranges: &[(u32, u32)], n: usize) -> bool {
    ranges.is_empty() || ranges.iter().any(|(a, b)| (*a.min(b)..=*a.max(b)).contains(&(n as u32 + 1)))
}

/// How many of all the pages are chosen.
pub fn chosen(ranges: &[(u32, u32)], all: usize) -> usize {
    (0..all).filter(|n| in_ranges(ranges, *n)).count()
}

/// The buttons and lists of today for the windows that this thread opens: Teka has no manifest, and without one Windows gives the old
/// grey ones. The description is the one inside of shell32.
pub struct Look(usize);

impl Look {
    pub fn new() -> Look {
        use windows_sys::Win32::System::ApplicationInstallationAndServicing::*;
        // made once: every printing would leave one behind
        static MADE: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
        let h = *MADE.get_or_init(|| unsafe {
            let from = wide(&crate::win::system_program("shell32.dll"));
            let mut c: ACTCTXW = std::mem::zeroed();
            c.cbSize = size_of::<ACTCTXW>() as u32;
            c.dwFlags = 8; // ACTCTX_FLAG_RESOURCE_NAME_VALID
            c.lpSource = from.as_ptr();
            c.lpResourceName = 124 as *const u16;
            CreateActCtxW(&c) as isize
        });
        let mut cookie = 0;
        // (without it the window only looks older)
        if h == -1 || unsafe { ActivateActCtx(h as *mut c_void, &mut cookie) } == 0 { Look(0) } else { Look(cookie) }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { windows_sys::Win32::System::ApplicationInstallationAndServicing::DeactivateActCtx(0, self.0) };
        }
    }
}

/// `None` — cancelled.
fn ask(owner: isize) -> Result<Option<Chosen>, String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    // a test copy has no windows of Windows (`window` — the real one, to look at it)
    #[cfg(debug_assertions)]
    if crate::testapi::enabled() && std::env::var_os("TEKA_TEST_PRINT").is_none_or(|v| v != "window") {
        return Ok(None);
    }
    unsafe {
        let mut ranges = [PRINTPAGERANGE { nFromPage: 1, nToPage: 1 }; 16];
        let mut d: PRINTDLGEXW = std::mem::zeroed();
        d.lStructSize = size_of::<PRINTDLGEXW>() as u32;
        d.hwndOwner = owner as *mut c_void;
        d.Flags = PD_ALLPAGES | PD_RETURNDC | PD_NOSELECTION | PD_NOCURRENTPAGE | PD_HIDEPRINTTOFILE | PD_USEDEVMODECOPIESANDCOLLATE;
        d.nMaxPageRanges = ranges.len() as u32;
        d.lpPageRanges = ranges.as_mut_ptr();
        // (how many pages there are is known only when the printer and its paper are)
        d.nMinPage = 1;
        d.nMaxPage = 9999;
        d.nCopies = 1;
        d.nStartPage = START_PAGE_GENERAL;
        let look = Look::new();
        let r = PrintDlgExW(&mut d);
        drop(look);
        for h in [d.hDevMode, d.hDevNames] {
            if !h.is_null() {
                GlobalFree(h);
            }
        }
        let to = (!d.hDC.is_null()).then(|| Chosen { dc: d.hDC, begun: false, ranges: Vec::new(), file: None });
        if r < 0 {
            return Err(crate::errtext::com(&windows::core::Error::from_hresult(windows::core::HRESULT(r))));
        }
        if d.dwResultAction != PD_RESULT_PRINT {
            return Ok(None);
        }
        let Some(mut to) = to else { return Err(crate::errtext::os(1801)) };
        if d.Flags & PD_PAGENUMS != 0 {
            to.ranges = ranges.iter().take(d.nPageRanges as usize).map(|r| (r.nFromPage, r.nToPage)).collect();
        }
        Ok(Some(to))
    }
}

/// The window that a window of Windows belongs to; `PrintDlgExW` does not open without one.
pub fn owner() -> isize {
    let h = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
    if h.is_null() { crate::system::main_window() as isize } else { h as isize }
}

/// The words for the end of it.
pub fn told(r: &Result<Option<usize>, String>) -> String {
    match r {
        Ok(Some(n)) => crate::tr!("Надіслано на друк, сторінок: {}", n),
        Ok(None) => t("Друк скасовано").into(),
        Err(e) => crate::tr!("Не вдалося надрукувати: {}", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    /// A page as a picture; `f` gets the DC.
    fn with_dc<T>(w: i32, h: i32, f: impl FnOnce(HDC) -> T) -> (T, Vec<u8>) {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bmp.is_null());
            let old = SelectObject(dc, bmp as _);
            std::ptr::write_bytes(bits as *mut u8, 255, (w * h * 4) as usize);
            let r = f(dc);
            GdiFlush();
            let px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            SelectObject(dc, old);
            DeleteObject(bmp as _);
            DeleteDC(dc);
            (r, px)
        }
    }

    fn table(n: usize) -> Table {
        let long = "дуже довга назва файлу з багатьма словами ".repeat(12);
        let solid = "безпробілів".repeat(40);
        Table {
            title: r"E:\Фото & відео\Літо 2026".into(),
            note: "елементів".into(),
            heads: [("Назва", false), ("Розмір", true), ("Тип", false), ("Змінено", false)].map(|(a, b)| (a.to_string(), b)).to_vec(),
            plain: false,
            rows: (0..n)
                .map(|i| {
                    let name = match i {
                        3 => long.clone(),
                        5 => solid.clone(),
                        7 => "漢字とかな.txt".into(),
                        _ => format!("Файл {i}.txt"),
                    };
                    (i < 3, vec![name, if i < 3 { String::new() } else { format!("{i} КБ") }, "Текстовий документ".into(), "30.12.2026 13:16".into()])
                })
                .collect(),
        }
    }

    const A4: Paper = Paper { dpi: (150, 150), room: (70, 70, 1170, 1684) };

    /// Every row stands on one page, whole, inside of the paper; nothing is painted outside of the room.
    #[test]
    fn pages_hold_every_row() {
        for n in [0, 1, 40, 41, 700] {
            let tab = table(n);
          for last in [false, true] {
            let ((), px) = with_dc(1240, 1754, |dc| unsafe {
                let lay = Layout::new(dc, A4, &tab).unwrap();
                let (l, t, r, b) = A4.room;
                assert!(lay.cols.iter().sum::<i32>() <= r - l && lay.cols.iter().all(|c| *c > 0));
                let mut next = 0;
                for (i, (from, to)) in lay.pages.iter().enumerate() {
                    assert_eq!(*from, next);
                    assert!(to > from || n == 0);
                    next = *to;
                    let top = if i == 0 { lay.top.0 + lay.top.1 } else { 0 };
                    let h: i32 = top + lay.head + lay.rows[*from..*to].iter().sum::<i32>();
                    assert!(h <= b - t - lay.foot, "{n}: page {i} is {h} high");
                }
                assert_eq!(next, n);
                lay.paint(dc, &tab, if last { lay.pages.len() - 1 } else { 0 });
            });
            let (l, t, r, b) = A4.room;
            for y in 0..1754 {
                for x in 0..1240 {
                    if x < l - 3 || x > r + 3 || y < t - 3 || y > b + 3 {
                        let p = ((y * 1240 + x) * 4) as usize;
                        assert!(px[p] == 255, "{n}: painted at {x},{y}");
                    }
                }
            }
            if let (40, false, Some(f)) = (n, last, std::env::var_os("TEKA_PRINT_SHOT")) {
                crate::win::com_init();
                let rgba: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
                crate::imaging::save_rgba(1240, 1754, &rgba, std::path::Path::new(&f)).unwrap();
            }
          }
        }
    }

    /// Many columns and a tiny paper: refused or printed whole, never a column without a width or a loop without end.
    #[test]
    fn odd_papers() {
        for (cols, room, fits) in [(8, (70, 70, 1170, 1684), true), (60, (70, 70, 1170, 1684), false), (4, (0, 0, 200, 150), false), (1, (0, 0, 1, 1), false)] {
            let mut tab = table(30);
            tab.heads = (0..cols).map(|i| (format!("Стовпець {i}"), i % 2 == 0)).collect();
            tab.rows.iter_mut().for_each(|r| r.1 = (0..cols).map(|i| format!("досить довге значення {i}")).collect());
            with_dc(1240, 1754, |dc| unsafe {
                let lay = Layout::new(dc, Paper { dpi: (150, 150), room }, &tab);
                assert_eq!(lay.is_some(), fits, "{cols} columns on {room:?}");
                let Some(lay) = lay else { return };
                assert_eq!(lay.pages.last().unwrap().1, 30);
                assert!(lay.cols.iter().all(|c| *c > 0));
                lay.paint(dc, &tab, 0);
            });
        }
    }

    /// How long the measuring takes: `cargo test print_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_time() {
        let tab = table(100_000);
        with_dc(1240, 1754, |dc| unsafe {
            let t0 = std::time::Instant::now();
            let lay = Layout::new(dc, A4, &tab).unwrap();
            println!("{} pages in {:.2} s", lay.pages.len(), t0.elapsed().as_secs_f32());
        });
    }

    #[test]
    fn a_job_always_ends() {
        let ctx = egui::Context::default();
        let j = Job::new(State::Ready);
        let r = Running::new(j.clone(), ctx.clone());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _r = r;
            std::panic::resume_unwind(Box::new(()));
        }));
        assert!(matches!(j.state(), State::Done(Err(_))));
        let j = Job::new(State::Ready);
        let r = Running::new(j.clone(), ctx.clone());
        r.job.end(Ok(3), &ctx);
        drop(r);
        assert_eq!(j.state(), State::Done(Ok(Some(3))), "what has been said stays");
    }

    #[test]
    fn widths_and_ranges() {
        assert_eq!(share(&[10, 20, 30], 100), [10, 20, 30]);
        assert_eq!(share(&[10, 200, 300], 110), [10, 50, 50]);
        assert_eq!(share(&[300, 10, 60], 130), [60, 10, 60]);
        assert_eq!(chosen(&[], 3), 3);
        assert_eq!((0..9).filter(|n| in_ranges(&[(2, 2), (5, 4), (2, 3)], *n)).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(chosen(&[(7, 9)], 3), 0);
    }
}
