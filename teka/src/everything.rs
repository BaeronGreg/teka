//! Client of a running Everything (voidtools): names come from its index, over window messages.
//!
//! The protocol is Everything's public IPC (`WM_COPYDATA`, “query 2”): the same one its SDK and `es.exe` use,
//! so neither is needed. Everything only narrows the candidates; `search.rs` checks every condition itself.
//! Nothing is started or installed: without a running Everything the search walks folders as usual.

use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::search::{Kind, SearchSpec};
use crate::win::wide;

/// Everything 1.4 and the 1.5 alpha (it runs as a named instance).
const CLASSES: [&str; 2] = ["EVERYTHING_TASKBAR_NOTIFICATION", "EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"];
const WM_IPC: u32 = WM_USER;
const IPC_IS_DB_LOADED: usize = 401;
const COPYDATA_QUERY2W: usize = 18;
const REQUEST_FULL_PATH: u32 = 0x4;
const SORT_NAME: u32 = 1;
const ITEM_FOLDER: u32 = 1;
/// `dwData` of the replies sent to our window.
const REPLY: u32 = 0x54EB;
/// Results asked for at once.
const PAGE: u32 = 50_000;
const TIMEOUT: Duration = Duration::from_secs(20);

fn window() -> Option<HWND> {
    // debug builds can talk to a separate test instance
    #[cfg(debug_assertions)]
    if let Ok(c) = std::env::var("TEKA_EVERYTHING_CLASS") {
        let h = unsafe { FindWindowW(wide(&c).as_ptr(), std::ptr::null()) };
        return (!h.is_null()).then_some(h);
    }
    CLASSES.iter().map(|c| unsafe { FindWindowW(wide(c).as_ptr(), std::ptr::null()) }).find(|h| !h.is_null())
}

/// Is Everything running? Cheap enough for every frame.
pub fn running() -> bool {
    window().is_some()
}

/// Has it finished loading its index?
fn ready(h: HWND) -> bool {
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(h, WM_IPC, IPC_IS_DB_LOADED, 0, SMTO_ABORTIFHUNG, 2000, &mut r) != 0 && r != 0 }
}

/// Everything's search text for these conditions inside `root`. It must never be stricter than Teka's own
/// check, or files would be missing from the results.
pub fn query(spec: &SearchSpec, root: &Path) -> String {
    let mut a = vec![scope(root, spec.recursive)];
    let name = spec.name.trim();
    if spec.regex && !name.is_empty() {
        a.push(format!("regex:\"{name}\""));
    } else if !name.is_empty() {
        let pats: Vec<String> = name.split(|c: char| c == ';' || spec.any_word && c.is_whitespace()).map(str::trim).filter(|p| !p.is_empty()).map(|p| format!("\"{p}\"")).collect();
        if !pats.is_empty() {
            a.push(format!("<{}>", pats.join("|")));
        }
    }
    if !spec.exts.is_empty() {
        a.push(format!("ext:{}", spec.exts.join(";")));
    }
    match spec.kind {
        Kind::Files => a.push("file:".into()),
        Kind::Dirs => a.push("folder:".into()),
        Kind::Any => {}
    }
    if !spec.index_query.trim().is_empty() {
        a.push(format!("<{}>", spec.index_query.trim()));
    }
    a.join(" ")
}

fn scope(root: &Path, recursive: bool) -> String {
    let r = root.to_string_lossy();
    let r = r.trim_end_matches('\\');
    if recursive {
        format!("\"{r}\\\"")
    } else {
        format!("parent:\"{r}\\\"")
    }
}

/// Can Everything narrow this search? It does not fold diacritics the way Teka does, does not look into
/// archives, and a quote would break its syntax.
fn suits(spec: &SearchSpec) -> bool {
    !spec.archives && !(spec.no_diacritics && !spec.name.trim().is_empty()) && !spec.name.contains('"')
}

/// Paths (and whether each is a folder) from Everything, page by page; `each` returns false to stop. `Ok(false)` — it cannot answer for this
/// folder (not running, still loading, the drive is not in its index): search in another way.
pub fn search(spec: &SearchSpec, root: &Path, cancel: &AtomicBool, each: &mut dyn FnMut(Vec<(PathBuf, bool)>) -> bool) -> Result<bool, String> {
    let Some(h) = window().filter(|_| suits(spec)) else { return Ok(false) };
    if !ready(h) {
        return Ok(false);
    }
    let reply = ReplyWindow::new()?;
    // no records under the folder: it is empty or not indexed — a walk settles both
    if reply.ask(h, &scope(root, true), 0, 1, cancel)?.total == 0 {
        return Ok(false);
    }
    let text = query(spec, root);
    let mut offset = 0;
    loop {
        let page = reply.ask(h, &text, offset, PAGE, cancel)?;
        let n = page.items.len() as u32;
        let more = each(page.items);
        offset += n;
        if !more || n == 0 || offset >= page.total || cancel.load(Ordering::Relaxed) {
            return Ok(true);
        }
    }
}

struct Page {
    total: u32,
    items: Vec<(PathBuf, bool)>,
}

/// `EVERYTHING_IPC_QUERY2` followed by the text.
fn encode(reply: HWND, text: &str, offset: u32, max: u32) -> Vec<u8> {
    let mut b = Vec::new();
    // reply_hwnd, reply_copydata_message, search_flags, offset, max_results, request_flags, sort_type
    for v in [reply as usize as u32, REPLY, 0, offset, max, REQUEST_FULL_PATH, SORT_NAME] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for u in text.encode_utf16().chain([0]) {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// `EVERYTHING_IPC_LIST2`: totals, then (flags, data offset) of every item, then the texts.
fn decode(b: &[u8]) -> Option<Page> {
    let u = |at: usize| b.get(at..at.checked_add(4)?).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let (total, num) = (u(0)?, u(4)? as usize);
    let mut items = Vec::with_capacity(num.min(b.len() / 8));
    for i in 0..num {
        let at = 20 + i * 8;
        let (flags, data) = (u(at)?, u(at + 4)? as usize);
        let len = (u(data)? as usize).checked_mul(2)?;
        let raw = b.get(data + 4..(data + 4).checked_add(len)?)?;
        let w: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        use std::os::windows::ffi::OsStringExt;
        items.push((PathBuf::from(std::ffi::OsString::from_wide(&w)), flags & ITEM_FOLDER != 0));
    }
    Some(Page { total, items })
}

thread_local! {
    static ANSWER: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn reply_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lp != 0 {
        let c = &*(lp as *const COPYDATASTRUCT);
        if c.dwData == REPLY as usize && !c.lpData.is_null() {
            let b = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize).to_vec();
            ANSWER.with(|a| *a.borrow_mut() = Some(b));
            return 1;
        }
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Invisible message-only window of the search thread that receives the answers.
struct ReplyWindow(HWND);

impl ReplyWindow {
    fn new() -> Result<Self, String> {
        static CLASS: std::sync::Once = std::sync::Once::new();
        let class = wide("TekaEverythingReply");
        CLASS.call_once(|| unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(reply_proc);
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
        });
        let h = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), std::ptr::null()) };
        if h.is_null() {
            return Err("Everything: CreateWindow".into());
        }
        // an elevated Teka must still hear an Everything that is not elevated
        unsafe { ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, null_mut()) };
        Ok(ReplyWindow(h))
    }

    fn ask(&self, to: HWND, text: &str, offset: u32, max: u32, cancel: &AtomicBool) -> Result<Page, String> {
        let no_answer = || crate::i18n::t("Everything не відповідає").to_string();
        let data = encode(self.0, text, offset, max);
        let cds = COPYDATASTRUCT { dwData: COPYDATA_QUERY2W, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
        ANSWER.with(|a| *a.borrow_mut() = None);
        let mut ok = 0usize;
        let sent = unsafe { SendMessageTimeoutW(to, WM_COPYDATA, self.0 as usize, &cds as *const _ as isize, SMTO_ABORTIFHUNG, 5000, &mut ok) };
        if sent == 0 || ok == 0 {
            return Err(no_answer());
        }
        let until = Instant::now() + TIMEOUT;
        loop {
            // sent messages (the answer) are delivered inside PeekMessage
            let mut m: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&m) };
            }
            if let Some(b) = ANSWER.with(|a| a.borrow_mut().take()) {
                return decode(&b).ok_or_else(no_answer);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(Page { total: 0, items: Vec::new() });
            }
            if Instant::now() > until {
                return Err(no_answer());
            }
            unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 50, QS_ALLINPUT) };
        }
    }
}

impl Drop for ReplyWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_text() {
        let s = SearchSpec { name: "*.jpg; звіт за рік".into(), recursive: true, kind: Kind::Files, exts: vec!["jpg".into(), "txt".into()], ..Default::default() };
        assert_eq!(query(&s, Path::new(r"E:\Фото\")), r#""E:\Фото\" <"*.jpg"|"звіт за рік"> ext:jpg;txt file:"#);
        // a drive root
        assert_eq!(query(&SearchSpec { recursive: true, ..Default::default() }, Path::new(r"C:\")), r#""C:\""#);
        let s = SearchSpec { name: "a b".into(), any_word: true, index_query: "size:>1mb".into(), ..Default::default() };
        assert_eq!(query(&s, Path::new(r"D:\x")), r#"parent:"D:\x\" <"a"|"b"> <size:>1mb>"#);
        assert!(!suits(&SearchSpec { name: "е".into(), no_diacritics: true, ..Default::default() }));
    }

    #[test]
    fn list_layout() {
        // two results: a file and a folder
        let texts = [("C:\\ї.txt", 0u32), ("C:\\тека", 1)];
        let mut b: Vec<u8> = [7u32, 2, 0, REQUEST_FULL_PATH, SORT_NAME].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut data = Vec::new();
        for (t, flags) in texts {
            let at = 20 + 16 + data.len() as u32;
            b.extend(flags.to_le_bytes());
            b.extend(at.to_le_bytes());
            let w: Vec<u16> = t.encode_utf16().collect();
            data.extend((w.len() as u32).to_le_bytes());
            data.extend(w.iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
        }
        b.extend(data);
        let p = decode(&b).unwrap();
        assert_eq!(p.total, 7);
        assert_eq!(p.items, vec![(PathBuf::from("C:\\ї.txt"), false), (PathBuf::from("C:\\тека"), true)]);
        // a cut answer is an error, not a panic
        assert!(decode(&b[..b.len() - 6]).is_none());
        assert!(decode(&b[..10]).is_none());
    }

    /// Against a real Everything: `TEKA_EVERYTHING_DIR` — an indexed folder. Every search must find exactly
    /// what a walk finds.
    #[test]
    #[ignore]
    fn same_as_walk() {
        let Ok(dir) = std::env::var("TEKA_EVERYTHING_DIR") else { return };
        assert!(running(), "Everything is not running");
        let root = PathBuf::from(dir);
        let run = |s: &SearchSpec| {
            let t = Instant::now();
            let mut job = crate::search::SearchJob::start(s.clone(), eframe::egui::Context::default());
            while job.running() {
                std::thread::sleep(Duration::from_millis(2));
            }
            let ms = t.elapsed().as_millis();
            assert_eq!(job.error(), None);
            let mut v: Vec<PathBuf> = job.take_found().into_iter().map(|e| e.path).collect();
            v.sort();
            (v, ms)
        };
        let base = SearchSpec { root: root.clone(), recursive: true, hidden: true, quiet_denied: true, ..Default::default() };
        let cases = [
            ("substring", SearchSpec { name: "а".into(), ..base.clone() }),
            ("case", SearchSpec { name: "README".into(), match_case: true, ..base.clone() }),
            ("pattern", SearchSpec { name: "*.jpg;*.txt".into(), ..base.clone() }),
            ("pattern ?", SearchSpec { name: "?e*".into(), ..base.clone() }),
            ("spaces", SearchSpec { name: "Budget 2026".into(), ..base.clone() }),
            ("words", SearchSpec { name: "budget notes".into(), any_word: true, ..base.clone() }),
            ("exact", SearchSpec { name: "Notes.txt".into(), exact: true, ..base.clone() }),
            ("regex", SearchSpec { name: "^[A-C].*\\.(jpg|csv)$".into(), regex: true, ..base.clone() }),
            ("ext", SearchSpec { exts: vec!["md".into(), "png".into()], ..base.clone() }),
            ("dirs", SearchSpec { kind: Kind::Dirs, name: "o".into(), ..base.clone() }),
            ("size", SearchSpec { name: "a".into(), min_size: Some(1000), ..base.clone() }),
            ("this folder only", SearchSpec { recursive: false, name: "p".into(), ..base.clone() }),
            ("diacritics", SearchSpec { name: "e".into(), no_diacritics: true, ..base.clone() }),
            ("exclude", SearchSpec { name: "jpg".into(), exclude: vec!["Photos\\*".into()], ..base.clone() }),
        ];
        let mut found = 0;
        for (what, s) in cases {
            let (walk, t1) = run(&s);
            let (ev, t2) = run(&SearchSpec { everything: true, ..s.clone() });
            println!("{what}: {} files, walk {t1} ms, Everything {t2} ms", walk.len());
            assert_eq!(ev, walk, "{what}: {}", query(&s, &root));
            found += walk.len();
        }
        assert!(found > 0);
        // a folder outside the index: a walk instead of an empty answer
        let out = std::env::temp_dir().join(format!("teka-ev-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("поза.txt"), "x").unwrap();
        let (v, _) = run(&SearchSpec { root: out.clone(), name: "поза".into(), everything: true, ..base });
        assert_eq!(v, vec![out.join("поза.txt")]);
        let _ = std::fs::remove_dir_all(&out);
    }
}
