//! The Windows Recycle Bin in Teka's pane (0.44.13): listing deleted files from all local drives, restoring,
//! deleting for good, emptying.
//!
//! The Recycle Bin of each drive is `X:\$Recycle.Bin\<user SID>`: every deleted item has two entries there —
//! `$Rxxxxxx.ext` (the file or folder itself) and `$Ixxxxxx.ext` (where it was deleted from, when, and the size).
//! Format of `$I`: the version (8 bytes: 1 — Windows Vista…8, 2 — Windows 10+), the size (8), the time of deletion
//! (FILETIME, 8), then the path in UTF-16: in version 2 — the length in characters (4 bytes) and the string, in
//! version 1 — a string of a fixed length of 260 characters.

use std::path::{Path, PathBuf};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::model::{ColVal, Entry, SortKey};

/// One deleted item.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The content itself (`$R…`).
    pub r: PathBuf,
    /// The entry about it (`$I…`).
    pub i: PathBuf,
    /// Where it was deleted from (the full path with the name).
    pub orig: PathBuf,
    pub size: u64,
    pub deleted: Option<SystemTime>,
}

/// Parse the content of a `$I…` file.
pub fn parse_info(b: &[u8]) -> Option<(u64, Option<SystemTime>, PathBuf)> {
    let ver = u64::from_le_bytes(b.get(0..8)?.try_into().ok()?);
    let size = u64::from_le_bytes(b.get(8..16)?.try_into().ok()?);
    let ft = u64::from_le_bytes(b.get(16..24)?.try_into().ok()?);
    let text: &[u8] = match ver {
        2 => {
            let n = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
            b.get(28..28 + n * 2)?
        }
        1 => b.get(24..24 + 520)?,
        _ => return None,
    };
    let w: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    if w.is_empty() {
        return None;
    }
    // FILETIME — hundreds of nanoseconds since 1601
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let deleted = ft.checked_sub(EPOCH_DIFF).map(|t| UNIX_EPOCH + Duration::from_nanos(t.saturating_mul(100)));
    Some((size, deleted, PathBuf::from(String::from_utf16_lossy(&w))))
}

/// Recycle Bin folders of the current user on local drives (only existing ones).
fn bins() -> Vec<PathBuf> {
    let Some(sid) = crate::system::user_sid() else { return Vec::new() };
    crate::win::drives_known()
        .into_iter()
        .filter(|d| !matches!(d.kind, crate::win::DriveKind::Network | crate::win::DriveKind::Optical))
        .map(|d| d.root.join("$Recycle.Bin").join(&sid))
        .collect()
}

/// All deleted items of one Recycle Bin folder.
pub fn list_bin(bin: &Path) -> Vec<Item> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(bin) else { return v };
    for en in rd.flatten() {
        let name = en.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("$I") else { continue };
        let r = bin.join(format!("$R{rest}"));
        if std::fs::symlink_metadata(&r).is_err() {
            continue; // an entry without content (the content has already been removed)
        }
        let Ok(b) = std::fs::read(en.path()) else { continue };
        if let Some((size, deleted, orig)) = parse_info(&b) {
            v.push(Item { r, i: en.path(), orig, size, deleted });
        }
    }
    v
}

/// Whether a path is the content of the Recycle Bin (`…\$Recycle.Bin\…\$R…`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_bin_path(p: &Path) -> bool {
    p.to_string_lossy().to_lowercase().contains("\\$recycle.bin\\")
}

/// List items for the “Recycle Bin” pane: the path is the real `$R…` (opening, viewing and thumbnails work as for
/// ordinary files), the name is the original one.
pub fn list() -> Result<Vec<Entry>, String> {
    // each drive is read by its own thread: a sleeping one does not hold up the rest, its files are added when it
    // wakes up
    let (tx, rx) = std::sync::mpsc::channel();
    let mut left = 0;
    let mut v = Vec::new();
    for b in bins() {
        if let Some(ready) = LATE.lock().unwrap_or_else(|e| e.into_inner()).remove(&b).filter(|x| x.1.elapsed() < Duration::from_secs(5)) {
            v.extend(ready.0);
            continue;
        }
        left += 1;
        let tx = tx.clone();
        std::thread::spawn(move || {
            let part = entries(list_bin(&b));
            if let Err(std::sync::mpsc::SendError(part)) = tx.send(part) {
                LATE.lock().unwrap_or_else(|e| e.into_inner()).insert(b, (part, Instant::now()));
                LATE_READY.store(true, Ordering::Relaxed);
                crate::win::wake();
            }
        });
    }
    drop(tx);
    let until = Instant::now() + Duration::from_millis(120);
    while left > 0 {
        // while there is nothing to show, keep waiting: an empty list would mean “the Recycle Bin is empty”
        let wait = if v.is_empty() { Duration::from_secs(3600) } else { until.saturating_duration_since(Instant::now()) };
        let Ok(part) = rx.recv_timeout(wait) else { break };
        v.extend(part);
        left -= 1;
    }
    // the answer could have come between the last wait and closing the channel
    while let Ok(part) = rx.try_recv() {
        v.extend(part);
    }
    Ok(v)
}

/// Listing of a drive that was late for showing the list: the next read will take it.
static LATE: Mutex<BTreeMap<PathBuf, (Vec<Entry>, Instant)>> = Mutex::new(BTreeMap::new());
static LATE_READY: AtomicBool = AtomicBool::new(false);

/// Whether a drive the list did not wait for has answered (then read the Recycle Bin tabs again).
pub fn take_late() -> bool {
    LATE_READY.swap(false, Ordering::Relaxed)
}

fn entries(items: Vec<Item>) -> Vec<Entry> {
    let mut v = Vec::new();
    for it in items {
        let md = std::fs::symlink_metadata(&it.r).ok();
        let is_dir = md.as_ref().is_some_and(|m| m.is_dir());
        let name = it.orig.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| it.orig.to_string_lossy().into_owned());
        let mut e = Entry::blank();
        e.skey = crate::win::sort_key(&name);
        e.ext = if is_dir { String::new() } else { Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
        e.name = name;
        e.path = it.r.clone();
        e.is_dir = is_dir;
        e.size = it.size;
        if is_dir {
            e.dir_size = Some(it.size);
        }
        e.modified = md.as_ref().and_then(|m| m.modified().ok());
        e.created = md.as_ref().and_then(|m| m.created().ok());
        {
            use std::os::windows::fs::MetadataExt;
            e.attrs = md.as_ref().map(|m| m.file_attributes()).unwrap_or(0);
        }
        let from = it.orig.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        e.extra.push((SortKey::DeletedFrom, ColVal { text: from, num: None }));
        let secs = it.deleted.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
        e.extra.push((SortKey::Deleted, ColVal { text: crate::model::fmt_time(it.deleted), num: secs }));
        v.push(e);
    }
    v
}

/// A Recycle Bin item by its path `$R…`.
fn find(r: &Path) -> Option<Item> {
    let bin = r.parent()?;
    list_bin(bin).into_iter().find(|i| i.r == r)
}

/// A free name next to it: “name (2).ext”, “name (3).ext”…
fn free_name(p: &Path) -> PathBuf {
    if std::fs::symlink_metadata(p).is_err() {
        return p.to_path_buf();
    }
    let dir = p.parent().unwrap_or(Path::new(""));
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let is_dir = p.is_dir();
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && !is_dir => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.clone(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| std::fs::symlink_metadata(c).is_err()).unwrap()
}

/// Restore to its place (if there is already an item with this name — next to it under a free name). Returns the
/// paths of the restored items.
pub fn restore(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut done = Vec::new();
    for r in paths {
        let it = find(r).ok_or_else(|| crate::tr!("«{}» уже немає в Кошику", r.display()))?;
        if let Some(parent) = it.orig.parent() {
            std::fs::create_dir_all(parent).map_err(|e| crate::tr!("«{}»: {}", parent.display(), crate::model::io_err(&e)))?;
        }
        let to = free_name(&it.orig);
        crate::win::rename_new(&it.r, &to).map_err(|e| crate::tr!("«{}»: {}", to.display(), crate::model::io_err(&e)))?;
        let _ = std::fs::remove_file(&it.i);
        done.push(to);
    }
    Ok(done)
}

/// What has got into the bins since then, the newest first.
pub fn deleted_since(t: SystemTime) -> Vec<Item> {
    let mut v: Vec<Item> = bins().iter().flat_map(|b| list_bin(b)).filter(|i| i.deleted.is_some_and(|d| d >= t)).collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.deleted));
    v
}

/// Bring back what was deleted from these places since then. An item that is no longer in the bin is an error at the end,
/// after all the others have come back.
pub fn restore_deleted(orig: &[PathBuf], since: SystemTime) -> Result<(), String> {
    let v = deleted_since(since);
    let mut gone = None;
    for o in orig {
        match v.iter().rev().find(|i| i.orig == *o) {
            Some(i) => {
                restore(std::slice::from_ref(&i.r))?;
            }
            None => gone = gone.or(Some(o)),
        }
    }
    gone.map_or(Ok(()), |o| Err(crate::tr!("«{}» уже немає в Кошику", o.display())))
}

/// Delete permanently (the content and the entry).
pub fn purge(paths: &[PathBuf]) -> Result<(), String> {
    for r in paths {
        let it = find(r).ok_or_else(|| crate::tr!("«{}» уже немає в Кошику", r.display()))?;
        let res = if it.r.is_dir() { std::fs::remove_dir_all(&it.r) } else { std::fs::remove_file(&it.r) };
        res.map_err(|e| crate::tr!("«{}»: {}", it.orig.display(), crate::model::io_err(&e)))?;
        let _ = std::fs::remove_file(&it.i);
    }
    Ok(())
}

/// Empty the whole Recycle Bin (all drives) — by means of Windows, without its question (Teka shows the question).
pub fn empty() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW;
    // SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND
    let hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0x1 | 0x2 | 0x4) };
    // E_UNEXPECTED (0x8000FFFF) — the Recycle Bin is already empty
    if hr >= 0 || hr as u32 == 0x8000_FFFF {
        Ok(())
    } else {
        Err(crate::tr!("Не вдалося очистити Кошик (0x{:08X})", format!("{:08X}", hr as u32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_v2(path: &str, size: u64, ft: u64) -> Vec<u8> {
        let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut b = Vec::new();
        b.extend(2u64.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend(ft.to_le_bytes());
        b.extend((w.len() as u32).to_le_bytes());
        for c in w {
            b.extend(c.to_le_bytes());
        }
        b
    }

    #[test]
    fn parse_versions() {
        // 2026-01-01 00:00:00 UTC as a FILETIME
        let ft = 116_444_736_000_000_000u64 + 1_767_225_600u64 * 10_000_000;
        let (size, t, p) = parse_info(&info_v2(r"C:\Тека\фото.jpg", 1234, ft)).unwrap();
        assert_eq!((size, p), (1234, PathBuf::from(r"C:\Тека\фото.jpg")));
        assert_eq!(t.unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs(), 1_767_225_600);
        // version 1: a fixed 260 characters
        let mut b = Vec::new();
        b.extend(1u64.to_le_bytes());
        b.extend(7u64.to_le_bytes());
        b.extend(ft.to_le_bytes());
        let mut w: Vec<u16> = r"D:\a.txt".encode_utf16().collect();
        w.resize(260, 0);
        for c in w {
            b.extend(c.to_le_bytes());
        }
        assert_eq!(parse_info(&b).map(|x| x.2), Some(PathBuf::from(r"D:\a.txt")));
        assert!(parse_info(&b[..20]).is_none());
        assert!(parse_info(&[0u8; 40]).is_none());
    }

    /// Restoring and deleting for good in an artificial Recycle Bin folder (the real one is left alone).
    #[test]
    fn restore_and_purge() {
        let base = std::env::temp_dir().join(format!("teka-recycle-{}", std::process::id()));
        let bin = base.join("$Recycle.Bin").join("S-1-5-test");
        let home = base.join("Документи");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let orig = home.join("звіт.txt");
        std::fs::write(bin.join("$RABC123.txt"), "вміст").unwrap();
        std::fs::write(bin.join("$IABC123.txt"), info_v2(&orig.to_string_lossy(), 10, 0)).unwrap();
        std::fs::create_dir_all(bin.join("$RDEF456").join("в")).unwrap();
        std::fs::write(bin.join("$IDEF456"), info_v2(&home.join("стара тека").to_string_lossy(), 0, 0)).unwrap();
        // there is already a file with this name in the place — it is restored next to it
        std::fs::write(&orig, "новий").unwrap();
        let v = list_bin(&bin);
        assert_eq!(v.len(), 2);
        assert!(is_bin_path(&v[0].r));
        let got = restore(&[bin.join("$RABC123.txt")]).unwrap();
        assert_eq!(got, vec![home.join("звіт (2).txt")]);
        assert_eq!(std::fs::read_to_string(&got[0]).unwrap(), "вміст");
        assert!(!bin.join("$IABC123.txt").exists());
        purge(&[bin.join("$RDEF456")]).unwrap();
        assert!(!bin.join("$RDEF456").exists() && !bin.join("$IDEF456").exists());
        assert!(list_bin(&bin).is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
