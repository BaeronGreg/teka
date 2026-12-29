//! Files that another program gives without a file on disk: a picture or a link dragged from a browser, an attachment
//! from a mail program, files copied in a remote desktop. Such a program offers their names (`FileGroupDescriptorW`)
//! and their contents (`FileContents`), or makes the files only after they have been dropped.
//!
//! The contents go to a folder of their own in `%TEMP%\teka-drop\<pid>`, and from there Teka copies them as any other
//! files: with the question about a name that is taken, the log and “Undo”. The names come from outside, so every part
//! of them is cleaned (`clean`), and the files get the mark “from the internet”, as after a download.
//!
//! winit tells about such a drag through `VIRTUAL_DROP` (a patch, see `vendor/winit/TEKA-PATCH.md`).

use std::collections::HashSet;
use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use windows::core::{Interface, HRESULT, HSTRING};
use windows::Win32::System::Com::Marshal::CoMarshalInterThreadInterfaceInStream;
use windows::Win32::System::Com::StructuredStorage::{CoGetInterfaceAndReleaseStream, IStorage, StgCreateDocfile};
use windows::Win32::System::Com::{IDataObject, IStream, DVASPECT_CONTENT, FORMATETC, STGC_DEFAULT, STGMEDIUM, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE, STREAM_SEEK_SET, TYMED_HGLOBAL, TYMED_ISTORAGE, TYMED_ISTREAM};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{OleGetClipboard, OleInitialize, OleUninitialize, ReleaseStgMedium};
use windows::Win32::UI::Shell::{DragQueryFileW, IDataObjectAsyncCapability, HDROP};

/// Folder of the received files in `%TEMP%` (also in `archive::clean_temp`).
pub const TEMP: &str = "teka-drop";
const CF_HDROP: u16 = 15;
const COPY: u32 = 1;

/// A folder with the files of one drag, and what has become of them.
struct Offer {
    dir: PathBuf,
    state: Result<Option<Vec<PathBuf>>, String>,
}

static OFFERS: Mutex<Vec<Offer>> = Mutex::new(Vec::new());
/// Folder and names of the drag that is over the window now.
static HOVER: Mutex<Option<(PathBuf, Vec<PathBuf>)>> = Mutex::new(None);

/// Accept such drags. Before the first window.
pub fn install() {
    let _ = winit::platform::windows::VIRTUAL_DROP.set(winit::platform::windows::VirtualDrop { enter, take });
}

/// Whether the file was received by Teka and lies in its temporary folder.
pub fn is_ours(p: &Path) -> bool {
    p.starts_with(crate::archive::temp_dir(TEMP))
}

/// The folder of the drag this path belongs to.
fn offer_dir(p: &Path) -> Option<PathBuf> {
    let base = crate::archive::temp_dir(TEMP);
    let first = p.strip_prefix(&base).ok()?.components().next()?;
    Some(base.join(first))
}

/// The same while its files have not been taken over yet.
pub fn waiting(p: &Path) -> Option<PathBuf> {
    offer_dir(p).filter(|d| OFFERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|o| &o.dir == d))
}

/// The files of the drag: `None` — the other program is still giving them.
pub fn poll(dir: &Path) -> Option<Result<Vec<PathBuf>, String>> {
    let mut all = OFFERS.lock().unwrap_or_else(|e| e.into_inner());
    let i = all.iter().position(|o| o.dir == dir)?;
    if matches!(all[i].state, Ok(None)) {
        return None;
    }
    all.swap_remove(i).state.transpose()
}

/// The copies are not needed any more.
pub fn forget(paths: &[PathBuf]) {
    if let Some(d) = paths.first().and_then(|p| offer_dir(p)) {
        let _ = std::fs::remove_dir_all(d);
    }
}

fn new_dir() -> PathBuf {
    static NO: AtomicU32 = AtomicU32::new(1);
    crate::archive::temp_dir(TEMP).join(NO.fetch_add(1, Ordering::Relaxed).to_string())
}

// ---------------------------------------------------------------- the drag

/// A drag without files on disk has entered the window: what it carries. Nothing — Teka does not take it (a text).
fn enter(data: *const c_void) -> Vec<PathBuf> {
    *HOVER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let raw = data as *mut c_void;
    let Some(data) = (unsafe { IDataObject::from_raw_borrowed(&raw) }) else { return Vec::new() };
    let dir = new_dir();
    let names = match items(data) {
        Some(v) => tops(&v).into_iter().map(|n| dir.join(n)).collect(),
        // the files will be made after the drop (attachments of web mail): their names are not known yet
        None if asynchronous(data).is_some() && offers(data, CF_HDROP) => vec![dir.join(crate::i18n::t("файл"))],
        None => return Vec::new(),
    };
    *HOVER.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, names));
    HOVER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|h| h.1.clone()).unwrap_or_default()
}

/// The drag was dropped. A program that can wait gives its files to a thread, from the others they are taken at once:
/// after the drop they may be gone.
fn take(data: *const c_void) -> Vec<PathBuf> {
    let Some((dir, names)) = HOVER.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Vec::new() };
    let raw = data as *mut c_void;
    let Some(data) = (unsafe { IDataObject::from_raw_borrowed(&raw) }) else { return Vec::new() };
    begin(&dir);
    if let Some(cap) = asynchronous(data) {
        if let Ok(stream) = unsafe { CoMarshalInterThreadInterfaceInStream(&IDataObject::IID, data) } {
            if unsafe { cap.StartOperation(None) }.is_ok() {
                let stream = stream.into_raw() as usize;
                let d = dir.clone();
                std::thread::spawn(move || {
                    crate::win::com_init();
                    let r = unsafe { CoGetInterfaceAndReleaseStream::<_, IDataObject>(&IStream::from_raw(stream as *mut c_void)) };
                    let r = r.map_err(|e| com_err(&e)).and_then(|data| {
                        let r = receive(&data, &d);
                        if let Ok(cap) = data.cast::<IDataObjectAsyncCapability>() {
                            let (code, effect) = if r.is_ok() { (HRESULT(0), COPY) } else { (windows::Win32::Foundation::E_FAIL, 0) };
                            let _ = unsafe { cap.EndOperation(code, None, effect) };
                        }
                        r
                    });
                    finish(&d, r);
                });
                return names;
            }
        }
    }
    finish(&dir, receive(data, &dir));
    names
}

/// Files without a place on disk in the clipboard (copied in a mail program or a remote desktop): the folder they will come to.
pub fn from_clipboard() -> Option<PathBuf> {
    use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
    if ![w_names(), a_names()].into_iter().any(|f| unsafe { IsClipboardFormatAvailable(f as u32) } != 0) {
        return None;
    }
    let dir = new_dir();
    begin(&dir);
    let d = dir.clone();
    // a remote computer may be slow: not in the window thread
    std::thread::spawn(move || unsafe {
        if let Err(e) = OleInitialize(None) {
            return finish(&d, Err(com_err(&e)));
        }
        let r = OleGetClipboard().map_err(|e| com_err(&e)).and_then(|data| receive(&data, &d));
        finish(&d, r);
        OleUninitialize();
    });
    Some(dir)
}

fn begin(dir: &Path) {
    OFFERS.lock().unwrap_or_else(|e| e.into_inner()).push(Offer { dir: dir.to_path_buf(), state: Ok(None) });
}

fn finish(dir: &Path, r: Result<Vec<PathBuf>, String>) {
    if r.is_err() {
        let _ = std::fs::remove_dir_all(dir);
    }
    if let Some(o) = OFFERS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|o| o.dir == dir) {
        o.state = r.map(Some);
    }
    crate::copier::repaint();
}

// ---------------------------------------------------------------- names

struct Item {
    /// Cleaned path inside the folder of the drag.
    path: PathBuf,
    dir: bool,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

fn format(name: &str) -> u16 {
    unsafe { windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(crate::win::wide(name).as_ptr()) as u16 }
}

fn w_names() -> u16 {
    format("FileGroupDescriptorW")
}

fn a_names() -> u16 {
    format("FileGroupDescriptor")
}

fn etc(format: u16, index: i32, tymed: u32) -> FORMATETC {
    FORMATETC { cfFormat: format, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: index, tymed }
}

fn offers(data: &IDataObject, format: u16) -> bool {
    unsafe { data.QueryGetData(&etc(format, -1, TYMED_HGLOBAL.0 as u32)) }.0 == 0
}

fn asynchronous(data: &IDataObject) -> Option<IDataObjectAsyncCapability> {
    let cap = data.cast::<IDataObjectAsyncCapability>().ok()?;
    unsafe { cap.GetAsyncMode() }.is_ok_and(|b| b.as_bool()).then_some(cap)
}

/// What the other program lent; given back at the end.
struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}

impl Medium {
    fn get(data: &IDataObject, f: &FORMATETC) -> windows::core::Result<Medium> {
        unsafe { data.GetData(f) }.map(Medium)
    }

    /// The bytes of a block of memory.
    fn bytes<T>(&self, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        if self.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        unsafe {
            let h = self.0.u.hGlobal;
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                return None;
            }
            let r = f(std::slice::from_raw_parts(p, GlobalSize(h)));
            let _ = GlobalUnlock(h);
            Some(r)
        }
    }
}

/// The names the program offers.
fn items(data: &IDataObject) -> Option<Vec<Item>> {
    [(w_names(), true), (a_names(), false)].into_iter().find_map(|(f, wide)| {
        let m = Medium::get(data, &etc(f, -1, TYMED_HGLOBAL.0 as u32)).ok()?;
        m.bytes(|b| parse(b, wide)).filter(|v| !v.is_empty())
    })
}

/// `FILEGROUPDESCRIPTORW` / `A`: a count and records of a fixed size.
fn parse(b: &[u8], wide: bool) -> Vec<Item> {
    const HEAD: usize = 72; // everything before the name
    let rec = HEAD + if wide { 520 } else { 260 };
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    if b.len() < 4 {
        return Vec::new();
    }
    let count = u32_at(b, 0) as usize;
    let mut seen: HashSet<String> = HashSet::new();
    b[4..]
        .chunks_exact(rec)
        .take(count)
        .map(|r| {
            let (flags, attrs) = (u32_at(r, 0), u32_at(r, 36));
            let name = if wide {
                let u: Vec<u16> = r[HEAD..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                String::from_utf16_lossy(&u)
            } else {
                ansi(r[HEAD..].split(|c| *c == 0).next().unwrap_or_default())
            };
            let dir = flags & 4 != 0 && attrs & 0x10 != 0;
            let time = (u32_at(r, 60) as u64) << 32 | u32_at(r, 56) as u64;
            Item {
                path: unique(clean_path(&name), dir, &mut seen),
                dir,
                size: (flags & 0x40 != 0).then(|| (u32_at(r, 64) as u64) << 32 | u32_at(r, 68) as u64),
                modified: (flags & 0x20 != 0 && time != 0).then(|| from_filetime(time)).flatten(),
            }
        })
        .collect()
}

fn from_filetime(t: u64) -> Option<SystemTime> {
    let since_1970 = t.checked_sub(116_444_736_000_000_000)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_micros(since_1970 / 10))
}

fn ansi(b: &[u8]) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    let mut out = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(0, 0, b.as_ptr(), b.len() as i32, out.as_mut_ptr(), out.len() as i32) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

/// A path from another program: it must not lead out of the folder, whatever stands in it.
fn clean_path(s: &str) -> PathBuf {
    let parts: Vec<String> = s.split('\\').map(str::trim).filter(|p| !p.is_empty() && *p != "." && *p != "..").map(|s| clean(s, 180)).collect();
    if parts.is_empty() { PathBuf::from("_") } else { parts.iter().collect() }
}

/// One part of a path: no signs Windows forbids (also `:`, which names a stream or a drive), no names of devices, not too long.
pub fn clean(s: &str, max: usize) -> String {
    let s: String = s.chars().map(|c| if c.is_control() || "<>:\"/|?*\\".contains(c) { '_' } else { c }).collect();
    let mut s = s.trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        return "_".into();
    }
    if s.chars().count() > max {
        let ext = s.rfind('.').map(|i| s[i..].to_string()).filter(|e| e.chars().count() <= 12).unwrap_or_default();
        let head: String = s.chars().take(max - ext.chars().count()).collect();
        s = format!("{}{ext}", head.trim_end());
    }
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let digit = |p: &str| stem.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && r.chars().all(|c| "0123456789¹²³".contains(c)));
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || digit("COM") || digit("LPT") {
        s.insert(0, '_');
    }
    s
}

/// Two attachments may have one name: the second one gets a number.
fn unique(p: PathBuf, dir: bool, seen: &mut HashSet<String>) -> PathBuf {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    if seen.insert(key(&p)) || dir {
        return p;
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|q| seen.insert(key(q))).unwrap_or(p)
}

/// What stands at the top: files and folders to copy.
fn tops(v: &[Item]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for i in v {
        let Some(top) = i.path.components().next().map(|c| PathBuf::from(c.as_os_str())) else { continue };
        if !out.iter().any(|o| o.to_string_lossy().to_lowercase() == top.to_string_lossy().to_lowercase()) {
            out.push(top);
        }
    }
    out
}

// ---------------------------------------------------------------- contents

/// Write everything into `dir`; returns what stands at its top.
fn receive(data: &IDataObject, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let io = |e: std::io::Error| crate::model::io_err(&e);
    std::fs::create_dir_all(dir).map_err(io)?;
    if let Some(v) = items(data) {
        let contents = format("FileContents");
        for (n, i) in v.iter().enumerate() {
            let to = dir.join(&i.path);
            if i.dir {
                std::fs::create_dir_all(&to).map_err(io)?;
                continue;
            }
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(io)?;
            }
            let kinds = (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0 | TYMED_ISTORAGE.0) as u32;
            let mut m = Medium::get(data, &etc(contents, n as i32, kinds));
            if m.is_err() && v.len() == 1 {
                // some programs know their only file under no number
                m = Medium::get(data, &etc(contents, -1, kinds));
            }
            write(&m.map_err(|e| com_err(&e))?, &to, i.size)?;
            mark(&to);
            if i.modified.is_some() {
                let _ = crate::win::set_times(&to, i.modified, None);
            }
        }
        return Ok(tops(&v).into_iter().map(|n| dir.join(n)).collect());
    }
    // the program has made ordinary files now and may delete them when this is over
    let m = Medium::get(data, &etc(CF_HDROP, -1, TYMED_HGLOBAL.0 as u32)).map_err(|e| com_err(&e))?;
    let mut out = Vec::new();
    for f in unsafe { dropped(HDROP(m.0.u.hGlobal.0)) } {
        let Some(name) = f.file_name() else { continue };
        let to = dir.join(name);
        if f.is_dir() {
            copy_dir(&f, &to).map_err(io)?;
        } else {
            std::fs::copy(&f, &to).map_err(io)?;
            mark(&to);
        }
        out.push(to);
    }
    if out.is_empty() { Err(crate::i18n::t("Програма не віддала файлів").into()) } else { Ok(out) }
}

unsafe fn dropped(h: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        (0..DragQueryFileW(h, u32::MAX, None))
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
                let n = DragQueryFileW(h, i, Some(&mut b)) as usize;
                PathBuf::from(std::ffi::OsString::from_wide(&b[..n]))
            })
            .collect()
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (kind, t) = (e.file_type()?, to.join(e.file_name()));
        if kind.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), &t)?;
            mark(&t);
        }
    }
    Ok(())
}

fn write(m: &Medium, to: &Path, size: Option<u64>) -> Result<(), String> {
    let io = |e: std::io::Error| crate::model::io_err(&e);
    let kind = m.0.tymed as i32;
    if kind == TYMED_HGLOBAL.0 {
        // a block of memory may be longer than what is in it
        let r = m.bytes(|b| std::fs::write(to, &b[..size.map_or(b.len(), |s| (s as usize).min(b.len()))]));
        return r.unwrap_or_else(|| Ok(())).map_err(io);
    }
    if kind == TYMED_ISTREAM.0 {
        let Some(s) = (unsafe { (*m.0.u.pstm).clone() }) else { return Err(crate::i18n::t("Програма не віддала файлів").into()) };
        let mut f = std::fs::File::create(to).map_err(io)?;
        let mut buf = vec![0u8; 1 << 20];
        unsafe {
            // some give a stream that already stands at its end
            let _ = s.Seek(0, STREAM_SEEK_SET, None);
            loop {
                let mut n = 0u32;
                s.Read(buf.as_mut_ptr() as *mut c_void, buf.len() as u32, Some(&mut n)).ok().map_err(|e| com_err(&e))?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..(n as usize).min(buf.len())]).map_err(io)?;
            }
        }
        return Ok(());
    }
    if kind == TYMED_ISTORAGE.0 {
        // a whole letter of Outlook (.msg)
        let Some(s) = (unsafe { (*m.0.u.pstg).clone() }) else { return Err(crate::i18n::t("Програма не віддала файлів").into()) };
        return unsafe {
            let out: windows::core::Result<IStorage> = StgCreateDocfile(&HSTRING::from(to.as_os_str()), STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, None);
            out.and_then(|o| s.CopyTo(None, None, &o).and_then(|_| o.Commit(STGC_DEFAULT.0 as u32))).map_err(|e| com_err(&e))
        };
    }
    Err(crate::i18n::t("Програма не віддала файлів").into())
}

/// “From the internet”, as browsers mark what they download: where the file really comes from is not known. A mark that
/// is there already stays; not every drive can hold it. Writing it changes the time of the file: that is put back.
pub fn mark(p: &Path) {
    if !crate::propwin::is_blocked(p) {
        let time = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let _ = crate::propwin::block(p);
        let _ = crate::win::set_times(p, time, None);
    }
}

fn com_err(e: &windows::core::Error) -> String {
    let code = e.code().0 as u32;
    // an error of Windows inside of an HRESULT has a text of Teka
    if code >> 16 == 0x8007 {
        return crate::model::io_err(&std::io::Error::from_raw_os_error((code & 0xFFFF) as i32));
    }
    crate::tr!("Інша програма не віддала файл (код {})", format!("0x{code:08X}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{implement, Ref, Result as Com, BOOL};
    use windows::Win32::Foundation::{DV_E_FORMATETC, E_NOTIMPL, S_OK};
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{IAdviseSink, IBindCtx, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGM_READ, STGM_SHARE_DENY_WRITE};
    use windows::Win32::System::Memory::{GlobalAlloc, GMEM_MOVEABLE};
    use windows::Win32::UI::Shell::IDataObjectAsyncCapability_Impl;

    #[derive(Clone)]
    enum Give {
        Block(Vec<u8>),
        Stream(Vec<u8>),
        Storage,
        Refuse,
    }

    /// Another program: names and contents, or files it makes only after the drop.
    #[implement(IDataObject, IDataObjectAsyncCapability)]
    struct Fake {
        names: Vec<u8>,
        give: Vec<Give>,
        late: Option<PathBuf>,
        started: std::sync::atomic::AtomicBool,
        ended: std::sync::Arc<AtomicU32>,
    }

    fn block(b: &[u8]) -> windows::Win32::Foundation::HGLOBAL {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1)).unwrap();
            std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(h) as *mut u8, b.len());
            let _ = GlobalUnlock(h);
            h
        }
    }

    fn medium(b: &[u8]) -> STGMEDIUM {
        let mut m = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
        m.u.hGlobal = block(b);
        m
    }

    impl IDataObject_Impl for Fake_Impl {
        fn GetData(&self, f: *const FORMATETC) -> Com<STGMEDIUM> {
            let f = unsafe { &*f };
            if f.cfFormat == w_names() && !self.names.is_empty() {
                return Ok(medium(&self.names));
            }
            if f.cfFormat == CF_HDROP && self.started.load(Ordering::SeqCst) {
                if let Some(p) = &self.late {
                    // DROPFILES: the offset of the list, a point, two flags (the last one: UTF-16)
                    let mut b: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
                    b.extend(p.to_string_lossy().encode_utf16().chain([0, 0]).flat_map(|c| c.to_le_bytes()));
                    return Ok(medium(&b));
                }
            }
            if f.cfFormat == format("FileContents") {
                let mut m = STGMEDIUM::default();
                match self.give.get(f.lindex as usize) {
                    Some(Give::Block(b)) => return Ok(medium(b)),
                    Some(Give::Stream(b)) => unsafe {
                        let s = CreateStreamOnHGlobal(block(b), true)?;
                        s.Seek(b.len() as i64, STREAM_SEEK_SET, None)?;
                        m.tymed = TYMED_ISTREAM.0 as u32;
                        m.u.pstm = std::mem::ManuallyDrop::new(Some(s));
                        return Ok(m);
                    },
                    Some(Give::Storage) => unsafe {
                        let s: IStorage = StgCreateDocfile(None, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, None)?;
                        s.CreateStream(&HSTRING::from("letter"), STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0)?.Write(b"hello".as_ptr() as _, 5, None).ok()?;
                        m.tymed = TYMED_ISTORAGE.0 as u32;
                        m.u.pstg = std::mem::ManuallyDrop::new(Some(s));
                        return Ok(m);
                    },
                    _ => {}
                }
            }
            Err(DV_E_FORMATETC.into())
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Com<()> {
            Err(E_NOTIMPL.into())
        }
        fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
            if unsafe { (*f).cfFormat } == CF_HDROP && self.late.is_some() { S_OK } else { DV_E_FORMATETC }
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Com<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> Com<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Com<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> Com<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> Com<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    impl IDataObjectAsyncCapability_Impl for Fake_Impl {
        fn SetAsyncMode(&self, _: BOOL) -> Com<()> {
            Ok(())
        }
        fn GetAsyncMode(&self) -> Com<BOOL> {
            Ok(self.late.is_some().into())
        }
        fn StartOperation(&self, _: Ref<IBindCtx>) -> Com<()> {
            self.started.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn InOperation(&self) -> Com<BOOL> {
            Ok(self.started.load(Ordering::SeqCst).into())
        }
        fn EndOperation(&self, r: HRESULT, _: Ref<IBindCtx>, effect: u32) -> Com<()> {
            self.ended.store(if r.is_ok() { effect } else { 99 }, Ordering::SeqCst);
            Ok(())
        }
    }

    /// (name, a folder, size said by the program)
    fn names(v: &[(&str, bool, Option<u32>)]) -> Vec<u8> {
        let mut out = (v.len() as u32).to_le_bytes().to_vec();
        for (n, dir, size) in v {
            let mut r = vec![0u8; 592];
            let flags = 0x20 | if *dir { 4 } else { 0 } | if size.is_some() { 0x40u32 } else { 0 };
            r[..4].copy_from_slice(&flags.to_le_bytes());
            r[36] = if *dir { 0x10 } else { 0 };
            // 2001-09-09 01:46:40 UTC
            r[56..64].copy_from_slice(&(116_444_736_000_000_000u64 + 10_000_000_000_000_000).to_le_bytes());
            r[68..72].copy_from_slice(&size.unwrap_or(0).to_le_bytes());
            for (i, c) in n.encode_utf16().take(259).enumerate() {
                r[72 + i * 2..74 + i * 2].copy_from_slice(&c.to_le_bytes());
            }
            out.extend(r);
        }
        out
    }

    fn fake(names: Vec<u8>, give: Vec<Give>, late: Option<PathBuf>) -> (IDataObject, std::sync::Arc<AtomicU32>) {
        let ended = std::sync::Arc::new(AtomicU32::new(0));
        (Fake { names, give, late, started: Default::default(), ended: ended.clone() }.into(), ended)
    }

    /// One drag at a time: `HOVER` is one for the program.
    static ONE: Mutex<()> = Mutex::new(());

    fn drag(d: &IDataObject) -> (Vec<PathBuf>, Option<Result<Vec<PathBuf>, String>>) {
        let shown = enter(d.as_raw());
        if shown.is_empty() {
            return (shown, None);
        }
        assert_eq!(take(d.as_raw()), shown);
        let dir = waiting(&shown[0]).expect("an offer");
        for _ in 0..200 {
            if let Some(r) = poll(&dir) {
                return (shown, Some(r));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("nothing came");
    }

    #[test]
    fn contents_of_every_kind() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        crate::win::com_init();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
        let n = names(&[("photo.png", false, Some(3)), ("лист.eml", false, None), ("Letter.msg", false, None), ("dir", true, None), (r"dir\sub\in.txt", false, None), ("PHOTO.png", false, None)]);
        let give = vec![Give::Block(b"abcdef".to_vec()), Give::Stream(big.clone()), Give::Storage, Give::Refuse, Give::Block(b"in".to_vec()), Give::Block(b"second".to_vec())];
        let (shown, r) = drag(&fake(n, give, None).0);
        let got = r.unwrap().unwrap();
        assert_eq!(got, shown);
        let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(got.iter().map(name).collect::<Vec<_>>(), ["photo.png", "лист.eml", "Letter.msg", "dir", "PHOTO (2).png"]);
        // no more than the program has said, the block of memory may be longer
        assert_eq!(std::fs::read(&got[0]).unwrap(), b"abc");
        assert!(std::fs::read(&got[1]).unwrap() == big);
        assert_eq!(std::fs::read(&got[4]).unwrap(), b"second");
        assert_eq!(std::fs::read(got[3].join("sub").join("in.txt")).unwrap(), b"in");
        let msg: IStorage = unsafe { windows::Win32::System::Com::StructuredStorage::StgOpenStorage(&HSTRING::from(got[2].as_os_str()), None, STGM_READ | STGM_SHARE_DENY_WRITE, None, 0) }.unwrap();
        assert!(unsafe { msg.OpenStream(&HSTRING::from("letter"), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0) }.is_ok());
        drop(msg);
        assert_eq!(std::fs::metadata(&got[0]).unwrap().modified().unwrap(), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000));
        assert!(crate::propwin::is_blocked(&got[0]), "marked as from the internet");
        // the copy keeps the mark, and the temporary folder goes
        let _t = crate::copier::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let to = std::env::temp_dir().join(format!("teka-drop-test-{}", std::process::id()));
        std::fs::create_dir_all(&to).unwrap();
        let undo = crate::jobs::copy_job(got.clone(), to.clone())().unwrap();
        assert!(matches!(undo, Some(crate::jobs::Undo::Copies { made: v, .. }) if v.len() == 5));
        assert!(crate::propwin::is_blocked(&to.join("photo.png")) && to.join("dir").join("sub").join("in.txt").is_file());
        assert!(!got[0].exists() && !offer_dir(&got[0]).unwrap().exists());
        let _ = std::fs::remove_dir_all(&to);
    }

    #[test]
    fn files_made_after_the_drop() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        crate::win::com_init();
        let src = std::env::temp_dir().join(format!("teka-late-{}.txt", std::process::id()));
        std::fs::write(&src, "late").unwrap();
        let (d, ended) = fake(Vec::new(), Vec::new(), Some(src.clone()));
        let shown = enter(d.as_raw());
        assert_eq!(shown.len(), 1);
        take(d.as_raw());
        let dir = waiting(&shown[0]).unwrap();
        // the thread asks this one for the data: messages must go on, as in the window
        let mut r = None;
        for _ in 0..500 {
            r = poll(&dir);
            if r.is_some() {
                break;
            }
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let got = r.expect("the files").unwrap();
        assert_eq!(got[0].file_name(), src.file_name());
        assert_eq!(std::fs::read(&got[0]).unwrap(), b"late");
        assert!(src.exists(), "the other program removes its own");
        assert_eq!(ended.load(Ordering::SeqCst), COPY);
        forget(&got);
        let _ = std::fs::remove_file(&src);
    }

    /// A file that is only in the clipboard, put there by another program. Run it only through `winsta.py` (teka-diag): in a
    /// window station of its own, or it would overwrite the clipboard of whoever sits at the computer.
    #[test]
    #[ignore]
    fn clipboard_live() {
        let ps = "Add-Type -AssemblyName System.Windows.Forms; $b=New-Object byte[] 596; $b[0]=1; $n=[Text.Encoding]::Unicode.GetBytes('from clipboard.txt'); [Array]::Copy($n,0,$b,76,$n.Length); $d=New-Object Windows.Forms.DataObject; $d.SetData('FileGroupDescriptorW',(New-Object IO.MemoryStream(,$b))); $d.SetData('FileContents',(New-Object IO.MemoryStream(,[Text.Encoding]::ASCII.GetBytes('in the clipboard')))); [Windows.Forms.Clipboard]::SetDataObject($d,$true)";
        assert!(std::env::var_os("TEKA_OWN_WINSTA").is_some());
        println!("{:?}", std::process::Command::new("powershell").args(["-STA", "-NoProfile", "-c", ps]).output());
        let dir = from_clipboard().expect("files in the clipboard");
        for _ in 0..250 {
            if let Some(r) = poll(&dir) {
                let r = r.unwrap();
                assert!(std::fs::read(&r[0]).unwrap().starts_with(b"in the clipboard"));
                return forget(&r);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("nothing came");
    }

    #[test]
    fn refusals() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        crate::win::com_init();
        // a text: Teka does not take it
        assert!(drag(&fake(Vec::new(), Vec::new(), None).0).0.is_empty());
        // the second file is not given: an error, nothing is left behind
        let (shown, r) = drag(&fake(names(&[("a.txt", false, None), ("b.txt", false, None)]), vec![Give::Block(b"a".to_vec()), Give::Refuse], None).0);
        assert!(r.unwrap().is_err());
        assert!(!offer_dir(&shown[0]).unwrap().exists());
        // more files promised than described, and a block that ends in the middle
        let mut n = names(&[("a.txt", false, None)]);
        n[0] = 200;
        assert_eq!(parse(&n, true).len(), 1);
        assert!(parse(&n[..300], true).is_empty() && parse(&[], true).is_empty());
    }

    #[test]
    fn names_stay_inside() {
        let c = |s: &str| clean_path(s).to_string_lossy().into_owned();
        assert_eq!(c(r"..\..\Windows\evil.exe"), r"Windows\evil.exe");
        assert_eq!(c(r"C:\Windows\a.txt"), r"C_\Windows\a.txt");
        assert_eq!(c(r"\\server\share\a"), r"server\share\a");
        assert_eq!(c("a/b?.txt:stream"), "a_b_.txt_stream");
        assert_eq!(c("nul.txt"), "_nul.txt");
        assert_eq!(c("COM1"), "_COM1");
        assert_eq!(c("Comic.txt"), "Comic.txt");
        assert_eq!(c("name. . "), "name");
        assert_eq!(c("... "), "_");
        assert_eq!(c(""), "_");
        let long = clean(&format!("{}.jpeg", "ї".repeat(400)), 180);
        assert!(long.chars().count() == 180 && long.ends_with(".jpeg"));
        for s in [r"..\x", r"a\..\..\b", r"C:x", r".. \x", "con", " \\ "] {
            assert!(clean_path(s).components().all(|p| matches!(p, std::path::Component::Normal(_))), "{s}");
        }
    }
}
