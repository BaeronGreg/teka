//! Wrappers over the Win32 / Shell API: drives, icons, type names, file operations, clipboard.
#![allow(clippy::missing_safety_doc)]

use std::cmp::Ordering;
use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::UI::Shell::{
    DragQueryFileW, SHFileOperationW, SHGetFileInfoW, SHGetKnownFolderPath, ShellExecuteExW,
    ShellExecuteW, StrCmpLogicalW, DROPFILES, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    SHFILEINFOW, SHFILEOPSTRUCTW, SHGFI_DISPLAYNAME, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

const FO_MOVE: u32 = 1;
const FO_COPY: u32 = 2;
const FO_DELETE: u32 = 3;
const FOF_RENAMEONCOLLISION: u16 = 0x0008;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_WANTNUKEWARNING: u16 = 0x4000;
const CF_HDROP: u32 = 15;

pub fn wide<S: AsRef<OsStr> + ?Sized>(s: &S) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Call once at start-up: without the system “insert a disk” windows, COM in STA mode.
pub fn init() {
    unsafe {
        SetErrorMode(0x0001 | 0x8000); // SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX
        CoInitializeEx(null(), 2); // COINIT_APARTMENTTHREADED
    }
}

mod drives;
mod icons;
mod shell;
mod fileops;
mod misc;
mod media;
mod dialogs;
mod props;
mod openwith;
mod menuskin;
mod holders;
pub use drives::*;
pub use icons::*;
pub use shell::*;
pub use fileops::*;
pub use misc::*;
pub use media::*;
pub use dialogs::*;
pub use props::*;
pub use openwith::*;
pub use menuskin::*;
pub use holders::*;

/// A program of the console for a test. Without this flag Windows opened a terminal for each of them, and once eleven stayed on the
/// screen of the owner.
#[cfg(test)]
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(program);
    c.creation_flags(0x0800_0000);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests start programs of the console by `quiet`, or by `creation_flags` in the same expression.
    #[test]
    fn tests_open_no_terminals() {
        fn walk(d: &Path, bad: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, bad);
                } else if let Ok(s) = std::fs::read_to_string(&p) {
                    let s = s.replace('\r', "");
                    let Some((_, tests)) = s.split_once("#[cfg(test)]\nmod tests {") else { continue };
                    for part in tests.split(concat!("Command", "::new(")).skip(1) {
                        let end = [".spawn()", ".output()", ".status()"].iter().filter_map(|x| part.find(x)).min().unwrap_or(part.len());
                        if !part[..end].contains("creation_flags") {
                            bad.push(format!("{}: {}", p.display(), part.lines().next().unwrap_or_default()));
                        }
                    }
                }
            }
        }
        let mut bad = Vec::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn shortcut_round_trip() {
        com_init();
        let base = std::env::temp_dir().join(format!("teka-lnk-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let target = base.join("ціль.txt");
        std::fs::write(&target, "x").unwrap();
        let lnk = base.join("ярлик.lnk");
        create_shortcut(&target, &lnk).unwrap();
        let info = read_shortcut(&lnk).expect("ярлик читається");
        assert!(info.is_path, "{info:?}");
        // TEMP on CI is a short name (RUNNER~1), the shortcut returns the full one: compare canonical paths
        let same = |a: &str, b: &Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok();
        assert!(same(&info.target, &target), "{info:?}");
        assert!(same(&info.dir, &base), "{info:?}");
        assert!(read_shortcut(&target).is_none(), "звичайний файл — не ярлик");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn copy_and_move_via_shell() {
        let base = std::env::temp_dir().join(format!("teka-test-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let f = a.join("файл.txt");
        std::fs::write(&f, "привіт").unwrap();
        // for assistants: into the bin, or nothing at all when the bin cannot take it
        let (small, big) = (a.join("small.txt"), a.join("big.bin"));
        std::fs::write(&small, "s").unwrap();
        std::fs::write(&big, "").unwrap();
        let r = recycle_only(&[small.clone()]);
        assert_eq!(r.is_ok(), !small.exists(), "{r:?}");
        // a build server may have no bin
        assert!(r.is_ok() || std::env::var_os("CI").is_some(), "{r:?}");
        // a release test has no console of its own: without the flag a black window flashed
        use std::os::windows::process::CommandExt;
        let sparse = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&big).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success());
        if sparse && std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(8 << 40).is_ok() {
            assert!(recycle_only(&[big.clone()]).is_err());
            assert!(big.exists(), "deleted for good");
        } else {
            println!("no sparse files here");
        }
        std::fs::remove_file(&big).unwrap();
        file_op(FileOp::Copy, &[f.clone()], Some(&b)).unwrap();
        assert!(b.join("файл.txt").exists() && f.exists());
        // a copy into the same folder — Windows renames it (“file - Copy.txt”)
        file_op(FileOp::Copy, &[f.clone()], Some(&a)).unwrap();
        assert_eq!(std::fs::read_dir(&a).unwrap().count(), 2);
        file_op(FileOp::Move, &[f.clone()], Some(&b.join("sub"))).unwrap_or(());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn network_paths() {
        assert_eq!(net_root(Path::new(r"\\srv\share\a\b")), Some(PathBuf::from(r"\\srv\share\")));
        assert!(net_root(Path::new(r"C:\Windows")).is_none());
        assert!(!is_net_root(Path::new(r"C:\")));
        // a saved but not connected drive (0.47.1)
        assert_eq!(drives::remote_name('Z', r"\\nas\photos"), r"photos (\\nas) (Z:)");
        assert_eq!(drives::remote_name('Z', r"\\nas"), r"\\nas (Z:)");
        assert!(!is_net_root(Path::new(r"C:\Windows")));
        assert!(dir_available(Path::new(r"C:\Windows")));
        assert!(!dir_available(Path::new(r"C:\немає такої")));
        // an unavailable server: the answer comes at once, not after the network timeout
        let t = std::time::Instant::now();
        assert!(!dir_available(Path::new(r"\\192.0.2.1\share\тека")));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn shell_names_and_drives() {
        assert!(!type_name("txt", false).is_empty());
        assert!(!drives().is_empty());
        assert!(icon_rgba("file.txt", 0x80, true, false).is_some());
        assert!(icon_rgba("file.txt", 0x80, true, true).is_some_and(|(w, _, _)| w >= 32));
        // the Windows wallpaper may be missing (Windows Server on CI) — then skip the part with the JPEG
        let jpg = Path::new(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg");
        if jpg.is_file() {
            jpeg_meta(jpg);
        }
        assert_eq!(cmp_logical(&wide("file2"), &wide("file10")), Ordering::Less);
        let mut v = ["Фото", "apple", "Їжак", "10 фото", "Zebra", "архів", "_temp", "2 фото", "Éclair", "Єва", "Banana"];
        let mut k = v;
        k.sort_by_key(|a| sort_key(a));
        v.sort_by(|a, b| cmp_logical(&wide(a), &wide(b)));
        assert_eq!(k, v, "ключі сортують так само");
        assert_eq!(v, ["_temp", "2 фото", "10 фото", "apple", "Banana", "Éclair", "Zebra", "архів", "Єва", "Їжак", "Фото"]);
        assert_eq!(crate::model::fmt_size(1_960_000_000_000), "1,78 ТБ");
        assert_eq!(crate::model::plural(22, "тека", "теки", "тек"), "22 теки");
        assert_eq!(crate::model::plural(11, "тека", "теки", "тек"), "11 тек");
    }

    fn jpeg_meta(jpg: &Path) {
        let props = file_properties(jpg);
        // metadata: writing and reading on a copy of a JPEG
        let tmp = std::env::temp_dir().join(format!("teka-meta-{}.jpg", std::process::id()));
        std::fs::copy(jpg, &tmp).unwrap();
        com_init();
        write_meta(&tmp, &[(0, "Заголовок".into()), (3, "море; літо".into()), (5, "4".into())]).unwrap();
        let m = read_meta(&tmp);
        assert_eq!(m[0], "Заголовок");
        assert_eq!(m[3], "море; літо");
        assert_eq!(m[5], "4");
        write_meta(&tmp, &[(3, String::new()), (5, "0".into())]).unwrap();
        let m = read_meta(&tmp);
        assert!(m[3].is_empty() && (m[5].is_empty() || m[5] == "0"), "{m:?}");
        std::fs::remove_file(&tmp).unwrap();
        assert!(props.len() > 3, "{props:?}");
    }
}
