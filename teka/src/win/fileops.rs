//! File operations of the shell (Recycle Bin, copying) and the clipboard (CF_HDROP, images).

use super::*;

// ---------------------------------------------------------------- file operations

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileOp {
    Copy,
    Move,
    Recycle,
    Delete,
}

pub(super) fn multi(paths: &[PathBuf]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().encode_wide());
        v.push(0);
    }
    v.push(0);
    v
}

/// Move files to the Recycle Bin silently: without questions, progress and error windows (for background clean-ups).
pub fn recycle_quiet(from: &[PathBuf]) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_DELETE;
        s.pFrom = f.as_ptr();
        s.fFlags = (FOF_ALLOWUNDO | 0x0010 | 0x0004 | 0x0400) as _; // + FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 { Ok(()) } else { Err(format!("0x{r:X}")) }
    }
}

/// Refuses what Windows would delete for good instead of putting it into the Recycle Bin.
#[windows::core::implement(windows::Win32::UI::Shell::IFileOperationProgressSink)]
struct OnlyRecycle;

mod only_recycle {
    use windows::core::{Ref, Result, HRESULT, PCWSTR};
    use windows::Win32::UI::Shell::{IFileOperationProgressSink_Impl, IShellItem, TSF_DELETE_RECYCLE_IF_POSSIBLE};
    type Item<'a> = Ref<'a, IShellItem>;

    impl IFileOperationProgressSink_Impl for super::OnlyRecycle_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Item) -> Result<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                return Err(HRESULT(0x8000_4004_u32 as i32).into()); // E_ABORT
            }
            Ok(())
        }
        fn StartOperations(&self) -> Result<()> { Ok(()) }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> { Ok(()) }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> { Ok(()) }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Result<()> { Ok(()) }
        fn PostDeleteItem(&self, _: u32, _: Item, _: HRESULT, _: Item) -> Result<()> { Ok(()) }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostNewItem(&self, _: u32, _: Item, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Item) -> Result<()> { Ok(()) }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
        fn ResetTimer(&self) -> Result<()> { Ok(()) }
        fn PauseTimer(&self) -> Result<()> { Ok(()) }
        fn ResumeTimer(&self) -> Result<()> { Ok(()) }
    }
}

/// How many bytes the Recycle Bin of this drive takes; None — there is none, it is turned off, or it cannot be told.
fn bin_room(p: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut root = [0u16; 300];
    let mut vol = [0u16; 64];
    let mut size = 0u64;
    unsafe {
        if GetVolumePathNameW(wide(p).as_ptr(), root.as_mut_ptr(), 300) == 0 || GetDriveTypeW(root.as_ptr()) != 3 || GetVolumeNameForVolumeMountPointW(root.as_ptr(), vol.as_mut_ptr(), 64) == 0 || GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut size, null_mut()) == 0 {
            return None;
        }
    }
    let vol = String::from_utf16_lossy(&vol);
    let id = &vol[vol.find('{')?..=vol.find('}')?];
    let key = wide(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}"));
    let read = |name: &str| {
        let (mut v, mut n) = (0u32, 4u32);
        (unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide(name).as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut v as *mut u32 as _, &mut n) } == 0).then_some(v)
    };
    if read("NukeOnDelete") == Some(1) {
        return None;
    }
    // no record until the bin of the drive is first used; Windows then takes about 5 %
    Some(read("MaxCapacity").map_or(size / 25, |mb| (mb as u64) << 20))
}

/// Whether everything fits into the bin at once. What does not, Windows deletes for good, without a word when questions are
/// off and in spite of `TSF_DELETE_RECYCLE_IF_POSSIBLE` (checked with a sparse file). Paths that are too long too.
fn fits_bin(from: &[PathBuf]) -> bool {
    fn add(p: &Path, sum: &mut u64) -> Option<()> {
        let m = std::fs::symlink_metadata(p).ok()?;
        if wide(p).len() > 240 {
            return None;
        }
        if m.is_dir() && !m.file_type().is_symlink() {
            for e in std::fs::read_dir(p).ok()? {
                add(&e.ok()?.path(), sum)?;
            }
        } else {
            *sum = sum.saturating_add(m.len());
        }
        Some(())
    }
    let mut sum = 0;
    from.iter().all(|p| add(p, &mut sum).is_some() && p.parent().and_then(bin_room).is_some_and(|room| sum < room))
}

/// To the Recycle Bin or not at all, without windows of Windows (for assistants). `file_op` lets Windows ask “delete for
/// good?” when a file does not fit into the bin; here that is an error.
pub fn recycle_only(from: &[PathBuf]) -> Result<(), String> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem, SHCreateItemFromParsingName, FILEOPERATION_FLAGS, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE};
    let refused = |n: usize| Err(crate::tr!("Кошик не прийняв: {n}. Назавжди нічого не видалено.", n));
    if !fits_bin(from) {
        return refused(from.len());
    }
    let run = || -> windows::core::Result<bool> {
        unsafe {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            // FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
            op.SetOperationFlags(FILEOPERATION_FLAGS(0x0040 | 0x0010 | 0x0004 | 0x0400) | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
            let sink: IFileOperationProgressSink = OnlyRecycle.into();
            for p in from {
                let w = wide(p);
                let item: IShellItem = SHCreateItemFromParsingName(windows::core::PCWSTR(w.as_ptr()), None)?;
                op.DeleteItem(&item, &sink)?;
            }
            op.PerformOperations()?;
            Ok(op.GetAnyOperationsAborted()?.as_bool())
        }
    };
    unsafe { CoInitializeEx(null(), 2) };
    let r = run();
    unsafe { CoUninitialize() };
    let left = from.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).count();
    match r {
        Ok(false) if left == 0 => Ok(()),
        Err(e) if left == from.len() && e.code().0 as u32 != 0x8000_4004 => Err(crate::errtext::com(&e)),
        _ => refused(left),
    }
}

/// A blocking call of SHFileOperationW (shows the standard Windows progress and questions). Call from a separate
/// thread.
pub fn file_op(op: FileOp, from: &[PathBuf], to: Option<&Path>) -> Result<(), String> {
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(from);
        let t = to.map(|p| multi(&[p.to_path_buf()]));
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = match op {
            FileOp::Copy => FO_COPY,
            FileOp::Move => FO_MOVE,
            _ => FO_DELETE,
        };
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ref().map_or(null(), |v| v.as_ptr());
        let same_dir = to.is_some_and(|d| from.iter().all(|p| p.parent() == Some(d)));
        s.fFlags = match op {
            FileOp::Copy => FOF_ALLOWUNDO | if same_dir { FOF_RENAMEONCOLLISION } else { 0 },
            FileOp::Move => FOF_ALLOWUNDO,
            FileOp::Recycle => FOF_ALLOWUNDO | FOF_WANTNUKEWARNING,
            // FOF_NOCONFIRMATION: Teka has asked already
            FileOp::Delete => 0x10,
        } as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(crate::tr!("Операцію не виконано (код 0x{r:X})", format!("{:X}", r)))
        }
    }
}

/// Copy every source to its own destination path (FOF_MULTIDESTFILES), without questions about replacing (for
/// synchronization — the user has already chosen the actions). Windows makes the intermediate folders itself.
pub fn copy_pairs(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    if pairs.is_empty() {
        return Ok(());
    }
    const FOF_MULTIDESTFILES: u16 = 0x0001;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_NOCONFIRMMKDIR: u16 = 0x0200;
    let from: Vec<PathBuf> = pairs.iter().map(|p| p.0.clone()).collect();
    let to: Vec<PathBuf> = pairs.iter().map(|p| p.1.clone()).collect();
    unsafe {
        CoInitializeEx(null(), 2);
        let f = multi(&from);
        let t = multi(&to);
        let mut s: SHFILEOPSTRUCTW = zeroed();
        s.wFunc = FO_COPY;
        s.pFrom = f.as_ptr();
        s.pTo = t.as_ptr();
        s.fFlags = (FOF_MULTIDESTFILES | FOF_NOCONFIRMATION | FOF_NOCONFIRMMKDIR | FOF_ALLOWUNDO) as _;
        let r = SHFileOperationW(&mut s);
        CoUninitialize();
        if r == 0 || s.fAnyOperationsAborted != 0 {
            Ok(())
        } else {
            Err(crate::tr!("Копіювання не виконано (код 0x{r:X})", format!("{:X}", r)))
        }
    }
}

// ---------------------------------------------------------------- clipboard (CF_HDROP)

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let list = multi(paths);
        let hdr = size_of::<DROPFILES>();
        let bytes = hdr + list.len() * 2;
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = hdr as u32;
            (*df).fWide = 1;
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(hdr), list.len() * 2);
            GlobalUnlock(h);
            SetClipboardData(CF_HDROP, h as _);
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GlobalAlloc(GMEM_MOVEABLE, 4);
        if !h2.is_null() {
            *(GlobalLock(h2) as *mut u32) = if cut { 2 } else { 5 };
            GlobalUnlock(h2);
            SetClipboardData(fmt, h2 as _);
        }
        CloseClipboard();
        true
    }
}

/// An image to the clipboard (CF_DIB, 32 bits, rows from bottom to top).
pub fn clipboard_set_image(w: u32, h: u32, rgba: &[u8]) -> bool {
    const CF_DIB: u32 = 8;
    let mut data: Vec<u8> = Vec::with_capacity(40 + rgba.len());
    data.extend(40u32.to_le_bytes());
    data.extend((w as i32).to_le_bytes());
    data.extend((h as i32).to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(32u16.to_le_bytes());
    data.extend(0u32.to_le_bytes()); // BI_RGB
    data.extend(((w * h * 4) as u32).to_le_bytes());
    data.extend([0u8; 16]);
    for y in (0..h as usize).rev() {
        for px in rgba[y * w as usize * 4..(y + 1) * w as usize * 4].chunks_exact(4) {
            data.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let hm = GlobalAlloc(GMEM_MOVEABLE, data.len());
        let ok = !hm.is_null();
        if ok {
            let p = GlobalLock(hm) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(hm);
            SetClipboardData(CF_DIB, hm as _);
        }
        CloseClipboard();
        ok
    }
}

/// Files from the clipboard and whether it is a “cut”.
pub fn clipboard_get_files() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_HDROP);
        if h.is_null() {
            CloseClipboard();
            return None;
        }
        let n = DragQueryFileW(h as _, 0xFFFF_FFFF, null_mut(), 0);
        let mut files = Vec::new();
        for i in 0..n {
            let len = DragQueryFileW(h as _, i, null_mut(), 0);
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(h as _, i, buf.as_mut_ptr(), len + 1);
            files.push(PathBuf::from(from_wide(&buf)));
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GetClipboardData(fmt);
        let mut cut = false;
        if !h2.is_null() {
            let p = GlobalLock(h2 as _) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0 && *p & 1 == 0;
                GlobalUnlock(h2 as _);
            }
        }
        CloseClipboard();
        Some((files, cut))
    }
}

pub fn clipboard_clear() {
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}
