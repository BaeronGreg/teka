//! Which programs have a file open: Windows itself knows (the Restart Manager, made for installers), nothing is searched for.
//! Only programs of this PC: a file that is open on another one is held by the server there.

use super::*;
use windows_sys::Win32::Foundation::{FILETIME, HWND, LPARAM};
use windows_sys::Win32::System::RestartManager as rm;
use windows_sys::Win32::System::Threading as th;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GW_OWNER, WM_CLOSE};

/// What a program is, as far as it matters for ending it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    Program,
    /// This very Teka.
    Own,
    /// The desktop and the taskbar are the same program.
    Explorer,
    Service,
    /// Without it Windows stops or the user is signed out.
    System,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Holder {
    pub pid: u32,
    /// When it was started: the number alone may belong to another program a moment later.
    started: u64,
    pub name: String,
    pub exe: String,
    pub who: Who,
    /// It has a window that can be asked to close.
    pub window: bool,
}

impl Holder {
    pub fn same(&self, o: &Holder) -> bool {
        (self.pid, self.started) == (o.pid, o.started)
    }
}

/// Ending these ends the session or parts of the desktop.
const SHELL: [&str; 14] = ["csrss.exe", "winlogon.exe", "wininit.exe", "services.exe", "lsass.exe", "smss.exe", "svchost.exe", "dwm.exe", "sihost.exe", "fontdrvhost.exe", "taskhostw.exe", "ctfmon.exe", "logonui.exe", "system"];

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

struct Handle(windows_sys::Win32::Foundation::HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// The process itself, not another one that has got its number since.
fn open(pid: u32, started: u64, rights: u32) -> std::io::Result<Handle> {
    unsafe {
        let h = th::OpenProcess(rights | th::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let mut t: [FILETIME; 4] = zeroed();
        let [a, b, c, d] = &mut t;
        if th::GetProcessTimes(h.0, a, b, c, d) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if ticks(t[0]) != started {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        Ok(h)
    }
}

fn exe_of(h: &Handle) -> String {
    let (mut buf, mut n) = ([0u16; 1024], 1024u32);
    let ok = unsafe { th::QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) } != 0;
    let full = if ok { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() };
    full.rsplit('\\').next().unwrap_or_default().to_string()
}

/// The windows of a program that a user would close: seen, and not belonging to another window.
fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        let x = &mut *(l as *mut (u32, Vec<HWND>));
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == x.0 && IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() {
            x.1.push(h);
        }
        1
    }
    let mut x = (pid, Vec::new());
    unsafe { EnumWindows(Some(each), &mut x as *mut _ as LPARAM) };
    x.1
}

/// The programs that have this file open; `None` — Windows did not answer. It may take a moment: not in the thread of a window.
pub fn holders(p: &Path) -> Option<Vec<Holder>> {
    let mut found: Vec<rm::RM_PROCESS_INFO> = Vec::new();
    unsafe {
        let (mut s, mut key) = (0u32, [0u16; 64]);
        if rm::RmStartSession(&mut s, 0, key.as_mut_ptr()) != 0 {
            return None;
        }
        let name = wide(p);
        let mut ok = rm::RmRegisterResources(s, 1, &name.as_ptr(), 0, null(), 0, null()) == 0;
        // the list may grow between the two questions
        for _ in 0..4 {
            if !ok {
                break;
            }
            let (mut need, mut have, mut why) = (0u32, found.capacity() as u32, 0u32);
            let r = rm::RmGetList(s, &mut need, &mut have, if have == 0 { null_mut() } else { found.as_mut_ptr() }, &mut why);
            match r {
                0 => {
                    found.set_len(have as usize);
                    break;
                }
                234 => found.reserve(need as usize + 4), // ERROR_MORE_DATA
                _ => ok = false,
            }
        }
        rm::RmEndSession(s);
        if !ok {
            return None;
        }
    }
    let own = std::process::id();
    // another Teka may be copying at this moment
    let our_exe = std::env::current_exe().ok().and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default();
    Some(
        found
            .iter()
            .map(|i| {
                let (pid, started) = (i.Process.dwProcessId, ticks(i.Process.ProcessStartTime));
                let h = open(pid, started, 0).ok();
                let exe = h.as_ref().map(exe_of).unwrap_or_default();
                let mut critical = 0;
                if let Some(h) = &h {
                    unsafe { th::IsProcessCritical(h.0, &mut critical) };
                }
                let low = exe.to_lowercase();
                let who = if pid == own || low == our_exe || low == "teka.exe" {
                    Who::Own
                } else if critical != 0 || pid <= 4 || i.ApplicationType == rm::RmCritical || SHELL.contains(&low.as_str()) {
                    Who::System
                } else if i.ApplicationType == rm::RmService || i.TSSessionId == 0 {
                    Who::Service
                } else if i.ApplicationType == rm::RmExplorer || low == "explorer.exe" {
                    Who::Explorer
                } else {
                    Who::Program
                };
                let name = from_wide(&i.strAppName);
                let name = if name.trim().is_empty() { exe.clone() } else { name };
                Holder { pid, started, name, exe, who, window: !windows_of(pid).is_empty() }
            })
            .collect(),
    )
}

/// Asks the program to close, as its ✕ does: it saves its work or asks about it itself.
pub fn ask_to_close(h: &Holder) -> std::io::Result<()> {
    if h.who != Who::Program {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let _same = open(h.pid, h.started, 0)?;
    let mut r = Err(std::io::ErrorKind::NotFound.into());
    for w in windows_of(h.pid) {
        // it is asking about something already: a second question would come up over the first one
        if unsafe { IsWindowEnabled(w) } == 0 {
            r = Ok(());
            continue;
        }
        if unsafe { PostMessageW(w, WM_CLOSE, 0, 0) } != 0 {
            r = Ok(());
        } else if r.is_err() {
            r = Err(std::io::Error::last_os_error());
        }
    }
    r
}

/// Ends the program at once: what it has not saved is lost, so only after a question.
pub fn end(h: &Holder) -> std::io::Result<()> {
    if h.who != Who::Program {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let p = open(h.pid, h.started, th::PROCESS_TERMINATE)?;
    let mut critical = 0;
    unsafe {
        if th::IsProcessCritical(p.0, &mut critical) == 0 || critical != 0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        if th::TerminateProcess(p.0, 1) == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_who_holds_a_file() {
        let f = std::env::temp_dir().join("teka-held-файл.txt");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(holders(&f), Some(Vec::new()));
        let open = std::fs::File::open(&f).unwrap();
        let v = holders(&f).unwrap();
        assert!(v.iter().any(|h| h.pid == std::process::id() && h.who == Who::Own), "{v:?}");
        // never this very program, whatever the window asks for
        let me = v.into_iter().find(|h| h.who == Who::Own).unwrap();
        assert!(end(&me).is_err() && ask_to_close(&me).is_err());
        // the number belongs to another program now
        assert!(end(&Holder { started: me.started + 1, who: Who::Program, ..me }).is_err());
        drop(open);
        std::fs::remove_file(&f).unwrap();
    }
}
