//! Installing Teka into the system (for the current user, without administrator rights) and uninstalling.
//!
//! The same exe can install itself: a file named `TekaSetup*.exe` (or the parameter `--install`) shows the installer
//! window (folder, shortcuts, background mode), copies itself into the chosen folder as
//! `Teka.exe`, makes shortcuts and an entry in “Settings → Apps → Installed apps” (HKCU `…\Uninstall\Teka`).
//! Uninstalling is from there too (`Teka.exe --uninstall`). The installation folder should be writable: the settings
//! still lie next to the exe, and updating from the program works the same way as in the portable version.
//!
//! Without a window (0.46.11, for winget and scripts): `TekaSetup.exe --install --silent [--dir=FOLDER] [--desktop]`
//! and `Teka.exe --uninstall --silent` (the settings stay). Exit code: 0 — success, 1 — an error. Without a window
//! UAC is not asked: without administrator rights a new installation goes to `%LOCALAPPDATA%\Programs\Teka`.

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::system::{reg_delete_tree, reg_get, reg_set, reg_set_dword};

const UNINSTALL_KEY_REAL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Teka";

/// A sandbox for manual checks (debug build only): `TEKA_SETUP_TEST=folder` — the default folder, the shortcuts and
/// the registry entry (`Software\TekaTest\Setup`) go there instead of the system.
/// A process with administrator rights does not get the variables of this one: `--box=folder` tells it.
fn sandbox() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        std::env::args().find_map(|a| a.strip_prefix("--box=").map(PathBuf::from)).or_else(|| std::env::var_os("TEKA_SETUP_TEST").map(PathBuf::from))
    } else {
        None
    }
}

fn uninstall_key() -> &'static str {
    if sandbox().is_some() {
        r"Software\TekaTest\Setup"
    } else {
        UNINSTALL_KEY_REAL
    }
}

/// The entry about the program for all users of the PC.
fn all_key() -> String {
    format!(r"HKLM\{}", uninstall_key())
}

const EXE: &str = "Teka.exe";

/// The name of a shortcut, in the language of the program (“Тека” in every language until 0.55.1).
fn lnk() -> String {
    format!("{}.lnk", crate::i18n::app_name())
}

/// Whether one of the recorded shortcuts (`Shortcuts` in the registry) was on the desktop, whatever its name.
fn had_desktop() -> bool {
    had_in(uninstall_key(), desktop_lnk()) || had_in(&all_key(), shared_lnks().1)
}

fn had_in(key: &str, lnk: Option<PathBuf>) -> bool {
    let Some(desk) = lnk.and_then(|l| Some(l.parent()?.to_string_lossy().to_lowercase())) else { return false };
    reg_get(key, Some("Shortcuts")).unwrap_or_default().to_lowercase().split('|').any(|l| Path::new(l).parent().is_some_and(|p| p.to_string_lossy() == desk.as_str()))
}

/// Where to install: the program folder, the shortcuts, the registry key with the entry about the program.
pub struct Target {
    pub dir: PathBuf,
    pub lnks: Vec<PathBuf>,
    pub key: String,
}

impl Target {
    pub fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }
}

/// The default folder: `C:\Program Files\Teka`.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(s) = sandbox() {
        // another folder for the check, such as one in Program Files
        if let Some(d) = std::env::var_os("TEKA_SETUP_DIR") {
            return Some(d.into());
        }
        return Some(s.join("Programs").join("Teka"));
    }
    Some(PathBuf::from(std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles"))?).join("Teka"))
}

fn start_menu_lnk() -> Option<PathBuf> {
    if let Some(s) = sandbox() {
        return Some(s.join("Menu").join(lnk()));
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Start Menu\Programs").join(lnk()))
}

fn desktop_lnk() -> Option<PathBuf> {
    if let Some(s) = sandbox() {
        return Some(s.join("Desktop").join(lnk()));
    }
    crate::win::known_folder(&crate::win::folders::DESKTOP).map(|d| d.join(lnk()))
}

/// The shortcuts all users see: in the Start menu and on the desktop.
fn shared_lnks() -> (Option<PathBuf>, Option<PathBuf>) {
    if let Some(s) = sandbox() {
        return (Some(s.join("AllMenu").join(lnk())), Some(s.join("AllDesktop").join(lnk())));
    }
    let var = |n: &str, more: &str| std::env::var_os(n).map(|d| PathBuf::from(d).join(more).join(lnk()));
    (var("ProgramData", r"Microsoft\Windows\Start Menu\Programs"), var("PUBLIC", "Desktop"))
}

/// Folder of the installed Teka (from the entry about the program) if its exe is still in place, and the key of the entry.
fn installed() -> Option<(PathBuf, String)> {
    [all_key(), uninstall_key().to_owned()].into_iter().find_map(|k| {
        let d = PathBuf::from(reg_get(&k, Some("InstallLocation"))?);
        d.join(EXE).exists().then_some((d, k))
    })
}

/// The entry is about the folder of this exe.
fn is_here(key: &str) -> bool {
    let (Some(loc), Ok(exe)) = (reg_get(key, Some("InstallLocation")), std::env::current_exe()) else { return false };
    exe.parent().is_some_and(|d| d.to_string_lossy().eq_ignore_ascii_case(loc.trim_end_matches('\\')))
}

/// Whether this exe is the copy installed for all users of the PC.
pub fn is_for_all() -> bool {
    is_here(&all_key())
}

/// Whether this exe is the installed copy (started from the folder recorded in the registry).
pub fn is_installed() -> bool {
    is_here(uninstall_key()) || is_for_all()
}

/// At start-up: the entry of this user tells the version after an update from the program (until 0.56 “Installed apps” kept
/// the old one); an own entry beside the one for all users would show Teka twice.
pub fn tidy() {
    let own = uninstall_key();
    if !is_here(own) {
        return;
    }
    if is_for_all() {
        // the shortcut in the Start menu is there twice too; one on the desktop is this user's wish
        let menu = start_menu_lnk().and_then(|l| Some(l.parent()?.to_owned()));
        for l in reg_get(own, Some("Shortcuts")).unwrap_or_default().split('|').map(Path::new).filter(|l| l.parent() == menu.as_deref()) {
            let _ = std::fs::remove_file(l);
        }
        reg_delete_tree(own);
    } else {
        set_version(own, &crate::update::current());
    }
}

/// The version in the entry about the program.
fn set_version(key: &str, version: &str) {
    if reg_get(key, Some("DisplayVersion")).is_some_and(|v| v != version) {
        let _ = reg_set(key, Some("DisplayVersion"), version);
    }
}

/// After an update with administrator rights: the entry for all users.
pub fn updated(exe: &Path, version: Option<String>) {
    let key = all_key();
    let here = reg_get(&key, Some("InstallLocation")).zip(exe.parent()).is_some_and(|(l, d)| d.to_string_lossy().eq_ignore_ascii_case(l.trim_end_matches('\\')));
    if let Some(v) = version.filter(|_| here) {
        set_version(&key, &v);
    }
}

/// Whether started as the installer: a file `TekaSetup*.exe` or the parameter `--install`.
pub fn is_setup(exe: &Path, args: &[String]) -> bool {
    args.iter().any(|a| a == "--install") || exe.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().starts_with("tekasetup"))
}

/// Whether a path is suitable for installing.
pub fn check_dir(dir: &Path) -> Result<(), String> {
    let s = dir.to_string_lossy();
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err(crate::i18n::t("Вкажіть повний шлях до теки, наприклад C:\\Program Files\\Teka.").into());
    }
    if dir.parent().is_none() {
        return Err(crate::i18n::t("Не встановлюйте «Теку» просто в корінь диска — виберіть окрему теку.").into());
    }
    Ok(())
}

/// Make the folder and put the exe into it (in Program Files a separate launch with administrator rights does this
/// step — `--install-files`).
pub fn copy_files(src: &Path, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| crate::tr!("Не вдалося створити теку «{}»: {e}", dir.display(), crate::model::any_err(&e)))?;
    let exe = dir.join(EXE);
    // the same bytes: done already, by a launch with administrator rights
    if same_file(src, &exe) || std::fs::read(src).ok().is_some_and(|a| std::fs::read(&exe).is_ok_and(|b| a == b)) {
        return Ok(());
    }
    if std::fs::copy(src, &exe).is_ok() {
        return Ok(());
    }
    // the exe is busy (an old Teka is still running): move it aside and put the new one
    let old = dir.join(format!("{EXE}.old"));
    let _ = std::fs::remove_file(&old);
    let moved = std::fs::rename(&exe, &old).is_ok();
    match std::fs::copy(src, &exe) {
        Ok(_) => {
            if moved && std::fs::remove_file(&old).is_err() {
                crate::system::delete_on_reboot(&old);
            }
            Ok(())
        }
        Err(e) => {
            if moved {
                let _ = std::fs::rename(&old, &exe);
            }
            Err(crate::tr!("Не вдалося записати «{}»: {e}", exe.display(), crate::model::any_err(&e)))
        }
    }
}

/// Put the exe in place (asking for administrator rights if needed), make the shortcuts and the entry about the
/// program. The settings are not touched.
pub fn install_to(src: &Path, t: &Target, version: &str) -> Result<PathBuf, String> {
    let exe = t.exe();
    if let Err(e) = copy_files(src, &t.dir) {
        if !crate::system::protected_dir(&t.dir) {
            return Err(e);
        }
        let code = crate::system::run_elevated(&src.to_string_lossy(), &format!("--install-files \"{}\" \"{}\"", src.display(), t.dir.display()))?;
        if code != 0 || !exe.is_file() {
            return Err(e);
        }
    }
    for lnk in &t.lnks {
        if let Some(p) = lnk.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        crate::win::create_shortcut(&exe, lnk)?;
    }
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let exe_s = exe.to_string_lossy();
    let lnks = t.lnks.iter().map(|l| l.to_string_lossy().into_owned()).collect::<Vec<_>>().join("|");
    for (name, val) in [
        ("DisplayName", crate::i18n::app_name().to_string()),
        ("DisplayVersion", version.to_string()),
        ("Publisher", "BaeronGreg".to_string()),
        ("DisplayIcon", exe_s.to_string()),
        ("InstallLocation", t.dir.to_string_lossy().into_owned()),
        ("UninstallString", format!("\"{exe_s}\" --uninstall")),
        ("QuietUninstallString", format!("\"{exe_s}\" --uninstall --silent")),
        ("URLInfoAbout", format!("https://github.com/{}", crate::update::REPO)),
        ("Shortcuts", lnks),
    ] {
        reg_set(&t.key, Some(name), &val)?;
    }
    for (name, val) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", size_kb)] {
        reg_set_dword(&t.key, name, val)?;
    }
    Ok(exe)
}

fn boxed() -> String {
    // for tests only: a process with administrator rights has the variables of Windows, not of this one
    sandbox().map_or(String::new(), |s| format!(" \"--box={}\"", s.display()))
}

/// The part for all users, with administrator rights: `--install-all <folder> <language or -> <m: Start menu, d: desktop>`.
pub fn install_all(dir: &Path, lang: &str, what: &str) -> Result<(), String> {
    crate::win::com_init();
    if !crate::system::protected_dir(dir) && sandbox().is_none() {
        return Err(all_place().into());
    }
    crate::i18n::set(if lang == "-" { "" } else { lang });
    let src = std::env::current_exe().map_err(|e| crate::model::any_err(&e))?;
    unregister(&all_key());
    let (menu, desk) = shared_lnks();
    let lnks = menu.filter(|_| what.contains('m')).into_iter().chain(desk.filter(|_| what.contains('d'))).collect();
    install_to(&src, &Target { dir: dir.into(), lnks, key: all_key() }, &crate::update::current()).map(|_| ())
}

/// Forget the entry and the shortcuts for all users (with administrator rights): from now on Teka is one user's.
pub fn forget_all() {
    unregister(&all_key());
}

/// Uninstalling for all users, with administrator rights.
pub fn remove_all() -> i32 {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())).filter(|_| is_for_all()) else { return 1 };
    // what leads to this exe must go for everybody: a replaced File Explorer without its program opens no folder
    match sandbox() {
        Some(s) => {
            crate::system::clean_users(&std::fs::read_dir(s.join("users")).into_iter().flatten().flatten().map(|e| ("-".into(), e.path())).collect::<Vec<_>>());
            crate::background::delete_all_tasks("TekaTest");
        }
        None => {
            crate::system::clean_users(&crate::system::profiles());
            crate::background::delete_all_tasks("Teka");
        }
    }
    unregister(&all_key());
    // Teka may be open at another user's: a running exe can be renamed, and goes later. A new installation before the
    // restart is not touched by that
    let old = dir.join(format!("{EXE}.old"));
    let _ = std::fs::remove_file(&old);
    if std::fs::rename(dir.join(EXE), &old).is_ok() && sandbox().is_none() {
        crate::system::delete_on_reboot(&old);
        crate::system::delete_on_reboot(&dir); // only if it is empty then
    }
    start_removal(&dir);
    0
}

fn all_place() -> &'static str {
    crate::i18n::t("Для всіх користувачів виберіть теку в Program Files: там програму не змінить ніхто без прав адміністратора.")
}

/// The whole installation, asking for administrator rights where they are needed.
fn put(dir: PathBuf, menu: bool, desktop: bool, all: bool, lang: &str) -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|_| crate::i18n::t("Не вдалося визначити файл установника.").to_string())?;
    let admin = crate::system::is_admin();
    let me = src.to_string_lossy();
    if all {
        if !crate::system::protected_dir(&dir) && sandbox().is_none() {
            return Err(all_place().into());
        }
        let (lang, what) = (if lang.is_empty() { "-" } else { lang }, format!("-{}{}", if menu { "m" } else { "" }, if desktop { "d" } else { "" }));
        if admin {
            install_all(&dir, lang, &what)?;
        } else {
            let code = crate::system::run_elevated(&me, &format!("--install-all \"{}\" {lang} {what}{}", dir.display(), boxed()))?;
            if code != 0 || !is_entry(&all_key(), &dir) {
                return Err(crate::i18n::t("Не вдалося встановити «Теку» для всіх користувачів.").into());
            }
        }
        // the entry of this user alone, from an earlier installation
        unregister(uninstall_key());
        return Ok(dir.join(EXE));
    }
    if reg_get(&all_key(), Some("InstallLocation")).is_some() {
        if admin {
            forget_all();
        } else {
            // one question of Windows for both
            let files = if crate::system::protected_dir(&dir) { format!(" --install-files \"{me}\" \"{}\"", dir.display()) } else { String::new() };
            crate::system::run_elevated(&me, &format!("--forget-all{files}{}", boxed()))?;
        }
    }
    // if Teka is being moved to another folder — remove the old shortcuts and entry (the files of the old folder stay)
    unregister(uninstall_key());
    let lnks = start_menu_lnk().filter(|_| menu).into_iter().chain(desktop_lnk().filter(|_| desktop)).collect();
    install_to(&src, &Target { dir, lnks, key: uninstall_key().into() }, &crate::update::current())
}

fn is_entry(key: &str, dir: &Path) -> bool {
    reg_get(key, Some("InstallLocation")).is_some_and(|l| l.eq_ignore_ascii_case(&dir.to_string_lossy())) && dir.join(EXE).is_file()
}

/// Remove the shortcuts (recorded when installing) and the entry about the program.
pub fn unregister(key: &str) {
    for l in reg_get(key, Some("Shortcuts")).unwrap_or_default().split('|').filter(|l| l.to_lowercase().ends_with(".lnk")) {
        let _ = std::fs::remove_file(l);
    }
    reg_delete_tree(key);
}

/// Files and folders with the user's settings and data (in the folder `config::data_dir`).
pub const DATA: &[&str] = &["teka.json", "teka.json.bak", "teka-md5.cache", "teka-wipe.txt", "teka-stage.txt", "teka-journal.csv", "known_hosts", "teka-cloud.dat", "teka-backup.key", "teka-index.dat", "Teka.exe.new", "teka-crash.log", "teka-crash.new"];
const DATA_DIRS: &[&str] = &[crate::settings::BACKUP_DIR, "Резервні копії налаштувань"];

/// A command for `cmd /c` that deletes the program after a short pause (so that this process has time to end). Only
/// the files of Teka itself are deleted — the user could have chosen a folder with other things in it; the folder
/// itself is removed only if it is left empty.
pub fn removal_command(dir: &Path) -> String {
    let d = dir.to_string_lossy();
    let list = [EXE.to_string(), format!("{EXE}.old"), format!("{EXE}.new")].iter().map(|f| format!("\"{d}\\{f}\"")).collect::<Vec<_>>().join(" ");
    // again every second, for 5 minutes at most: the program may still show its last message
    format!("for /l %i in (1,1,300) do @if exist \"{d}\\{EXE}*\" (ping -n 2 127.0.0.1 >nul & del /f /q {list} 2>nul) & rmdir \"{d}\" 2>nul")
}

/// Delete the user's settings and data; the folder — only if it is a separate data folder and is now empty.
pub fn remove_data(data: &Path, exe_dir: &Path) {
    for f in DATA {
        let _ = std::fs::remove_file(data.join(f));
    }
    for d in DATA_DIRS {
        let _ = std::fs::remove_dir_all(data.join(d));
    }
    // copies of damaged settings (`config::load`)
    for e in std::fs::read_dir(data).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("teka-broken-") && n.ends_with(".json") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if data != exe_dir {
        let _ = std::fs::remove_dir(data);
    }
}

fn start_removal(dir: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // cmd parses the line itself: write the quotes by hand; the current folder is not the one being deleted
    let _ = std::process::Command::new("cmd").raw_arg(format!("/c \"{}\"", removal_command(dir))).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn();
}

/// false — the user has refused the permission of an administrator.
fn remove_files_later(dir: &Path) -> bool {
    if crate::system::protected_dir(dir) {
        // Program Files: only an administrator can delete (a Windows prompt)
        return crate::system::start_elevated("cmd.exe", &format!("/c \"{}\"", removal_command(dir)));
    }
    start_removal(dir);
    true
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn has_data(dir: &Path) -> bool {
    DATA.iter().chain(DATA_DIRS).any(|n| dir.join(n).exists())
}

/// Turn on background mode and/or autostart in the settings (the folder `dir` is `config::data_dir_for`) (leave
/// alone what is off: on an update it is already the user's choice). `gdi_output` None — leave as it is. The other
/// settings are kept.
pub fn apply_options(dir: &Path, background: bool, autostart: bool, update_check: bool, gdi_output: Option<bool>, lang: &str) {
    let _ = std::fs::create_dir_all(dir);
    let p = dir.join("teka.json");
    let mut cfg: crate::config::Config = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    cfg.nav.background |= background;
    cfg.nav.autostart |= autostart;
    // the only network request without the user's action is checking for updates on GitHub; the choice is in the
    // installer (0.44.4)
    cfg.nav.update_check = update_check;
    if let Some(g) = gdi_output {
        cfg.nav.gdi_output = g;
    }
    cfg.nav.lang = lang.to_string();
    if let Ok(s) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(p, s);
    }
}

/// The Windows “Select folder” dialog.
fn pick_folder(start: &Path) -> Option<PathBuf> {
    pick_folder_titled(start, crate::i18n::t("Тека для встановлення «Теки»"))
}

/// The Windows “Select folder” dialog with an own title.
pub(crate) fn pick_folder_titled(start: &Path, title: &str) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(p) = crate::testapi::picked() {
        return Some(p);
    }
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dlg.SetTitle(&HSTRING::from(title));
        // start from the nearest existing folder
        let mut from = Some(start);
        while let Some(p) = from {
            if p.is_dir() {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None) {
                    let _ = dlg.SetFolder(&item);
                }
                break;
            }
            from = p.parent();
        }
        // the owner is the active window: the dialog is modal and stays above it
        let owner = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        dlg.Show((!owner.is_null()).then_some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
        let item = dlg.GetResult().ok()?;
        let _ = item.cast::<IShellItem>();
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        s.map(PathBuf::from)
    }
}

// ---------------------------------------------------------------- installing without a window

/// Whether working without windows was asked for (`--silent`; `/S`, `/silent`, `/quiet` are the usual switches of
/// installers).
pub fn is_silent(args: &[String]) -> bool {
    #[cfg(debug_assertions)]
    if args.iter().any(|a| a == "--to-one") {
        return true;
    }
    args.iter().any(|a| matches!(a.to_lowercase().as_str(), "--silent" | "/s" | "/silent" | "/quiet" | "/verysilent"))
}

/// Parameters of a silent installation: the folder (`--dir=…`) and a desktop shortcut (`--desktop`).
fn silent_opts(args: &[String]) -> (Option<PathBuf>, bool) {
    let dir = args.iter().find_map(|a| a.strip_prefix("--dir=")).map(|d| PathBuf::from(d.trim_matches('"').trim_end_matches('\\')));
    (dir.filter(|d| !d.as_os_str().is_empty()), args.iter().any(|a| a == "--desktop"))
}

/// Installing without a window: like the “Install” button with the default values. On an update the folder,
/// shortcuts and settings stay as they were. Returns the exit code.
pub fn run_silent(args: &[String]) -> i32 {
    crate::win::init();
    crate::win::com_init();
    let (dir_arg, desktop_arg) = silent_opts(args);
    let old = installed();
    // `--all-users`, or an update of such an installation
    // for the check: the way back is a click in the window
    let one = sandbox().is_some() && args.iter().any(|a| a == "--to-one");
    let all = !one && (args.iter().any(|a| a.eq_ignore_ascii_case("--all-users")) || old.as_ref().is_some_and(|o| o.1 == all_key()));
    let old_dir = old.map(|o| o.0);
    let explicit = dir_arg.is_some() || old_dir.is_some();
    let Some(mut dir) = dir_arg.or_else(|| old_dir.clone()).or_else(default_dir) else { return 1 };
    // without a window nobody will confirm the UAC prompt, and the installation would hang (winget validation,
    // 0.46.14): without administrator rights a new installation goes to the user's folder, and an explicitly given
    // protected folder is an error
    if (all || crate::system::protected_dir(&dir)) && !crate::system::is_admin() && !one {
        if explicit || all {
            return 1;
        }
        let Some(user) = std::env::var_os("LOCALAPPDATA") else { return 1 };
        dir = PathBuf::from(user).join("Programs").join("Teka");
    }
    if check_dir(&dir).is_err() {
        return 1;
    }
    let had_desktop = had_desktop();
    let cfg: Option<crate::config::Config> = std::fs::read_to_string(crate::config::data_dir_for(&dir).join("teka.json")).ok().and_then(|s| serde_json::from_str(&s).ok());
    // the names in the list of programs and of the shortcuts: until 0.55.1 a silent installation wrote them in Ukrainian for all
    crate::i18n::set(cfg.as_ref().map_or("", |c| c.nav.lang.as_str()));
    match put(dir.clone(), true, desktop_arg || had_desktop, all, cfg.as_ref().map_or("", |c| c.nav.lang.as_str())) {
        Ok(_) => {
            // a new installation — as in the window (background mode yes, autostart no); an update — as it was
            let (bg, update_check, lang) = cfg.map_or((true, true, String::new()), |c| (c.nav.background, c.nav.update_check, c.nav.lang));
            apply_options(&crate::config::data_dir_for(&dir), bg, false, update_check, None, &lang);
            0
        }
        Err(_) => 1,
    }
}

// ---------------------------------------------------------------- installer window

enum Page {
    Form,
    Done(PathBuf),
}

struct Setup {
    dir: String,
    /// For all users of the PC.
    all: bool,
    desktop: bool,
    start_menu: bool,
    background: bool,
    autostart: bool,
    update_check: bool,
    /// “Compatible window output”: whoever sees flickering sees it in this window already.
    gdi_output: bool,
    launch: bool,
    /// Teka's language (a code from `i18n::LANGS`); empty — by the Windows language.
    lang: String,
    old: Option<String>,
    error: Option<String>,
    page: Page,
    /// Frames drawn, up to the one that uncovers the window.
    frames: u8,
    /// The height of the window.
    high: f32,
}

impl Setup {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::app::base_style(&cc.egui_ctx);
        crate::theme::apply(&cc.egui_ctx, &crate::theme::Theme::default());
        let found = installed();
        let old = found.as_ref().and_then(|f| reg_get(&f.1, Some("DisplayVersion")));
        let all = found.as_ref().is_some_and(|f| f.1 == all_key()) || sandbox().is_some() && std::env::var_os("TEKA_SETUP_ALL").is_some();
        let old_dir = found.map(|f| f.0);
        let dir = old_dir.clone().or_else(default_dir).unwrap_or_else(|| PathBuf::from(r"C:\Teka"));
        // on an update — show what is already turned on
        let cfg: Option<crate::config::Config> = old_dir.as_ref().and_then(|d| std::fs::read_to_string(crate::config::data_dir_for(d).join("teka.json")).ok()).and_then(|s| serde_json::from_str(&s).ok());
        let lang = cfg.as_ref().map_or_else(test_lang, |c| c.nav.lang.clone());
        crate::i18n::set(&lang);
        // the window was made before the settings were read: its title is in the language of Windows
        cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Title(crate::i18n::t("Встановлення «Теки»").into()));
        Setup {
            lang,
            all,
            dir: dir.to_string_lossy().into_owned(),
            desktop: old.is_some() && had_desktop(),
            start_menu: true,
            background: cfg.as_ref().map_or(true, |c| c.nav.background),
            autostart: cfg.as_ref().is_some_and(|c| c.nav.autostart),
            update_check: cfg.as_ref().map_or(true, |c| c.nav.update_check),
            gdi_output: cfg.as_ref().is_some_and(|c| c.nav.gdi_output),
            launch: true,
            old,
            error: None,
            page: Page::Form,
            frames: 0,
            high: 510.0,
        }
    }

    fn install(&mut self) {
        let dir = PathBuf::from(self.dir.trim().trim_end_matches('\\'));
        if let Err(e) = check_dir(&dir) {
            self.error = Some(e);
            return;
        }
        match put(dir.clone(), self.start_menu, self.desktop, self.all, &self.lang) {
            Ok(exe) => {
                apply_options(&crate::config::data_dir_for(&dir), self.background, self.autostart, self.update_check, Some(self.gdi_output), &self.lang);
                self.error = None;
                self.page = Page::Done(exe);
            }
            Err(e) => self.error = Some(e),
        }
    }
}

/// Around the contents of the window.
const MARGIN: f32 = 20.0;

impl eframe::App for Setup {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        use egui::RichText;
        let pl = crate::theme::pal();
        let ctx = root.ctx().clone();
        crate::cjk::apply(&ctx);
        let dim = pl.dim;
        // Windows shows a new window white until its first frame is on the screen: cloaked for the first ones, as the main
        // window of Teka
        const COVERED: u8 = 4;
        if self.frames <= COVERED {
            let h = crate::system::main_window();
            if self.frames == 0 {
                crate::win::set_dark_titlebar(h, crate::theme::is_dark());
                crate::win::cloak(h, true);
            } else if self.frames == COVERED {
                crate::win::cloak(h, false);
            }
            self.frames += 1;
            ctx.request_repaint();
        }
        let ver = crate::update::current();
        egui::CentralPanel::default().frame(egui::Frame::default().fill(pl.side).inner_margin(MARGIN)).show(root, |ui| {
            crate::app::dialog_style(ui);
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.spacing_mut().button_padding = egui::vec2(12.0, 5.0);
            ui.horizontal(|ui| {
                ui.heading(crate::tr!("Тека {}", ver.strip_suffix(".0").unwrap_or(&ver)));
                if matches!(self.page, Page::Form) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if language_combo(ui, &mut self.lang) {
                            crate::i18n::set(&self.lang);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(crate::i18n::t("Встановлення «Теки»").into()));
                        }
                    });
                }
            });
            match &self.page {
                Page::Form => {
                    let sub = match &self.old {
                        Some(v) if *v == ver => crate::i18n::t("Ця версія вже встановлена — можна встановити ще раз або змінити параметри.").to_string(),
                        Some(v) => crate::tr!("Встановлено версію {v} — її буде оновлено; налаштування збережуться.", v),
                        None => crate::i18n::t("Двопанельний файловий менеджер для Windows.").to_string(),
                    };
                    ui.add(egui::Label::new(RichText::new(sub).color(dim)).wrap());
                    ui.add_space(8.0);
                    ui.label(crate::i18n::t("Тека для встановлення:"));
                    ui.horizontal(|ui| {
                        // as much as the button leaves: “Durchsuchen…” is longer than “Browse…”, and everything was wider than the
                        // window (until 0.52)
                        let font = egui::TextStyle::Button.resolve(ui.style());
                        let button = ui.painter().layout_no_wrap(crate::i18n::t("Огляд…").into(), font, egui::Color32::WHITE).size().x + 2.0 * ui.spacing().button_padding.x;
                        let w = ui.available_width() - button - ui.spacing().item_spacing.x - 1.0;
                        ui.add(egui::TextEdit::singleline(&mut self.dir).desired_width(w));
                        if ui.button(crate::i18n::t("Огляд…")).clicked() {
                            if let Some(p) = pick_folder(Path::new(self.dir.trim())) {
                                // the chosen folder is the parent: the program gets its own folder “Teka”
                                let p = if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("Teka")) { p } else { p.join("Teka") };
                                self.dir = p.to_string_lossy().into_owned();
                                self.error = None;
                            }
                        }
                    });
                    crate::app::check_help(ui, &mut self.all, crate::i18n::t("Для всіх користувачів цього комп'ютера"), crate::i18n::t("Ярлики й запис у «Встановлених програмах» будуть спільні, а налаштування — у кожного свої. Мова, фоновий режим і автозапуск, вибрані тут, стосуються лише вас: інші виберуть своє.\nОновити чи видалити таку «Теку» можна лише з дозволом адміністратора."));
                    let protected = crate::system::protected_dir(Path::new(self.dir.trim())) || sandbox().is_some_and(|_| std::env::var_os("TEKA_SETUP_DIR").is_none());
                    let bad = self.all && !protected;
                    let note = if bad {
                        all_place()
                    } else if crate::system::protected_dir(Path::new(self.dir.trim())) {
                        crate::i18n::t("Для цієї теки Windows запитає дозвіл адміністратора. Ваші налаштування «Теки» зберігатимуться окремо — у %APPDATA%\\Teka.")
                    } else {
                        crate::i18n::t("Дозвіл адміністратора не потрібен. Налаштування «Теки» зберігатимуться в цій самій теці.")
                    };
                    ui.add(egui::Label::new(RichText::new(note).small().color(if bad { pl.error } else { dim })).wrap());
                    ui.add_space(8.0);
                    let was = ui.spacing().clone();
                    crate::app::close_lines(ui);
                    ui.checkbox(&mut self.start_menu, crate::i18n::t("Ярлик у меню «Пуск»"));
                    ui.checkbox(&mut self.desktop, crate::i18n::t("Ярлик на робочому столі"));
                    ui.checkbox(&mut self.background, crate::i18n::t("Тримати «Теку» у фоні: значок біля годинника, закриття вікна лише ховає її"))
                        .on_hover_text(crate::i18n::t("Значок «Теки» з'являється в області сповіщень панелі задач. Клік по ньому показує вікно, правий клік — меню з пунктом «Вийти», який закриває «Теку» остаточно.\nПотім це можна змінити: «Налаштування → Система → Windows і фоновий режим»."));
                    ui.checkbox(&mut self.autostart, crate::i18n::t("Запускати разом з Windows (згорнутою у фон)"));
                    ui.checkbox(&mut self.gdi_output, crate::i18n::t("Вікно мерехтить чи блимає? Увімкнути сумісний вивід вікна")).on_hover_text(crate::i18n::t("Обходить налаштування драйвера відеокарти, через які вікно може мерехтіти (G-SYNC, примусова вертикальна синхронізація).\nПотім це можна змінити: «Налаштування → Інтерфейс → Анімації й розташування»."));
                    ui.checkbox(&mut self.update_check, crate::i18n::t("Перевіряти нові версії на GitHub під час запуску"));
                    *ui.spacing_mut() = was;
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(crate::i18n::t("Приватність: «Тека» не збирає й не надсилає даних про вас чи ваші файли. Без вашої дії вона звертається лише до GitHub — по опис нової версії (цей пункт; потім — «Налаштування → Запуск і навігація → Додому, запуск, вкладки»). Сервери й хмарні сховища — лише ті, що ви підключаєте самі.")).small().color(dim)).wrap());
                    if let Some(e) = &self.error {
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(e).color(pl.error)).wrap());
                    }
                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(crate::i18n::t("Скасувати")).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let label = if self.old.is_some() { crate::i18n::t("Оновити") } else { crate::i18n::t("Встановити") };
                        if ui.add(crate::app::main_button(label)).clicked() {
                            self.install();
                        }
                    });
                    // as high as its contents: the texts take another number of lines in every language, and the buttons lay
                    // over them
                    let high = (ui.min_rect().height() + 2.0 * MARGIN).ceil();
                    if (high - self.high).abs() > 1.0 {
                        self.high = high;
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(600.0, high)));
                    }
                }
                Page::Done(exe) => {
                    let exe = exe.clone();
                    ui.label(RichText::new(crate::i18n::t("Встановлено.")).strong());
                    ui.add(egui::Label::new(RichText::new(exe.display().to_string()).color(dim)).wrap());
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(crate::i18n::t("Видалити «Теку» можна в «Параметри → Програми → Встановлені програми».")).wrap());
                    if self.background {
                        ui.add(egui::Label::new(crate::i18n::t("«Тека» працюватиме у фоні: шукайте її значок біля годинника. Щоб закрити її остаточно — правий клік по значку → «Вийти».")).wrap());
                    }
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.launch, crate::i18n::t("Запустити «Теку» зараз"));
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        // `horizontal` keeps the row low: without it the button hung in the middle of the empty space
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let b = crate::app::main_button(crate::i18n::t("Готово"));
                                if ui.add(b).clicked() {
                                    if self.launch {
                                        let _ = std::process::Command::new(&exe).spawn();
                                    }
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            });
                        });
                    });
                }
            }
        });
        crate::cjk::frame_end(&ctx);
    }
}

/// Choosing Teka's language: the Windows language or one of `i18n::LANGS`. true — changed.
fn language_combo(ui: &mut egui::Ui, lang: &mut String) -> bool {
    let old = lang.clone();
    let name = |code: &str| crate::i18n::LANGS.iter().find(|l| l.0 == code).map_or(code.to_string(), |l| l.1.to_string());
    let auto = format!("{} ({})", crate::i18n::t("Як у Windows"), name(crate::i18n::system_lang()));
    let shown = if lang.is_empty() { auto.clone() } else { name(lang) };
    egui::ComboBox::from_id_salt("setup-lang").selected_text(shown).width(190.0).show_ui(ui, |ui| {
        ui.selectable_value(lang, String::new(), auto);
        for l in crate::i18n::LANGS {
            crate::cjk::note(l.1);
            ui.selectable_value(lang, l.0.to_string(), l.1);
        }
    });
    *lang != old
}

/// The language the window starts with: that of Windows (empty); in a debug build `TEKA_SETUP_LANG`, to look at the others.
fn test_lang() -> String {
    if cfg!(debug_assertions) { std::env::var("TEKA_SETUP_LANG").unwrap_or_default() } else { String::new() }
}

/// The installer: a separate small window (folder, shortcuts, background mode).
pub fn run_setup() -> eframe::Result<()> {
    crate::i18n::set(&test_lang());
    crate::win::init();
    crate::win::com_init();
    let viewport = egui::ViewportBuilder::default()
        .with_title(crate::i18n::t("Встановлення «Теки»"))
        .with_inner_size([600.0, 510.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_icon(egui::IconData { rgba: crate::icons::app_icon(64), width: 64, height: 64 });
    #[cfg(debug_assertions)]
    let viewport = crate::testapi::builder(viewport);
    let options = eframe::NativeOptions { centered: viewport.position.is_none(), viewport, ..Default::default() };
    eframe::run_native(crate::i18n::t("Встановлення «Теки»"), options, Box::new(|cc| Ok(Box::new(Setup::new(cc)))))
}

// ---------------------------------------------------------------- uninstalling

enum Ask {
    YesNo,
    YesNoCancel,
    Info,
}

/// 1 — yes/OK, 0 — no, -1 — cancel.
fn ask(kind: Ask, title: &str, text: &str) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDNO, IDOK, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MB_YESNOCANCEL};
    let flags = match kind {
        Ask::YesNo => MB_YESNO | MB_ICONQUESTION,
        Ask::YesNoCancel => MB_YESNOCANCEL | MB_ICONQUESTION,
        Ask::Info => MB_OK | MB_ICONINFORMATION,
    };
    let r = unsafe { MessageBoxW(std::ptr::null_mut(), crate::win::wide(text).as_ptr(), crate::win::wide(title).as_ptr(), flags) };
    match r {
        x if x == IDYES || x == IDOK => 1,
        x if x == IDNO => 0,
        _ => -1,
    }
}

/// Uninstalling (called by Windows from “Installed apps”): a question, removing the traces in the system, deleting
/// the files after this process ends.
/// `silent` — without questions (winget): the settings stay. Returns the exit code.
pub fn run_uninstall(silent: bool) -> i32 {
    crate::i18n::set(&crate::config::Config::load().nav.lang);
    let title = crate::i18n::t("Видалення «Теки»");
    // delete only a real installed copy: this parameter does not touch a portable Teka
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let (true, Some(dir)) = (is_installed(), dir) else {
        if !silent {
            ask(Ask::Info, title, crate::i18n::t("Ця «Тека» портативна — її не встановлено в систему.\nЩоб прибрати її, просто видаліть файл Teka.exe."));
        }
        return 1;
    };
    let all = is_for_all();
    let question = if all { crate::i18n::t("Видалити «Теку» для всіх користувачів цього комп'ютера?\nНалаштування інших користувачів лишаться.") } else { crate::i18n::t("Видалити «Теку» з цього комп'ютера?") };
    if !silent && ask(Ask::YesNo, title, question) != 1 {
        return 1;
    }
    let data = crate::config::data_dir_for(&dir);
    let mut keep = silent;
    if !silent && has_data(&data) {
        match ask(Ask::YesNoCancel, title, crate::i18n::t("Видалити також ваші налаштування «Теки» (вкладки, обране, мітки, журнал)?\n\n«Так» — видалити все.\n«Ні» — лишити налаштування на випадок повторного встановлення.")) {
            1 => {}
            0 => keep = true,
            _ => return 1,
        }
    }
    // the permission first: refused at the end, it left the program without its entry in “Installed apps”. The files go
    // when this process has ended
    if all {
        // asked before the files are gone: whether autostart is this copy's is seen by its name
        let auto = crate::background::autostart_enabled();
        let me = dir.join(EXE);
        let done = if crate::system::is_admin() { remove_all() } else { crate::system::run_elevated(&me.to_string_lossy(), &format!("--remove-all{}", boxed())).map_or(1, |c| c as i32) };
        if done != 0 {
            return 1;
        }
        crate::system::send_to_running("--quit");
        if auto {
            let _ = crate::background::set_autostart(false);
        }
    } else if !remove_files_later(&dir) {
        return 1;
    }
    // a running Teka (in the background too) holds its exe — ask it to quit
    crate::system::send_to_running("--quit");
    // traces in the system that are turned on from Teka's settings
    if crate::background::autostart_enabled() {
        let _ = crate::background::set_autostart(false);
    }
    // only what leads to this copy (not to a portable Teka elsewhere)
    crate::system::clear_traces();
    unregister(uninstall_key());
    if !keep {
        remove_data(&data, &dir);
    }
    if !silent {
        ask(Ask::Info, title, crate::i18n::t("«Теку» видалено."));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_switches() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_silent(&a(&["--install", "--silent"])));
        assert!(is_silent(&a(&["/S"])));
        assert!(!is_silent(&a(&["--install"])));
        assert_eq!(silent_opts(&a(&["--dir=D:\\Apps\\Teka\\", "--desktop"])), (Some(PathBuf::from(r"D:\Apps\Teka")), true));
        assert_eq!(silent_opts(&a(&["--dir=\"C:\\Program Files\\Teka\""])), (Some(PathBuf::from(r"C:\Program Files\Teka")), false));
        assert_eq!(silent_opts(&a(&["--dir="])), (None, false));
    }

    #[test]
    fn setup_is_recognised_by_name() {
        assert!(is_setup(Path::new(r"C:\Downloads\TekaSetup.exe"), &[]));
        assert!(is_setup(Path::new(r"C:\Downloads\tekasetup (1).exe"), &[]));
        assert!(!is_setup(Path::new(r"C:\Apps\Teka.exe"), &[]));
        assert!(is_setup(Path::new(r"C:\Apps\Teka.exe"), &["--install".to_string()]));
    }

    #[test]
    fn removal_touches_only_own_files() {
        let d = Path::new(r"D:\Програми\Teka");
        let c = removal_command(d);
        assert!(c.contains(r#""D:\Програми\Teka\Teka.exe""#) && !c.contains("teka.json"));
        // the folder — only if empty (without /s): it may contain other files
        assert!(c.ends_with(r#"rmdir "D:\Програми\Teka" 2>nul"#) && !c.contains("/s"));
    }

    #[test]
    fn data_removal() {
        let base = std::env::temp_dir().join(format!("teka-data-test-{}", std::process::id()));
        let (data, prog) = (base.join("дані"), base.join("prog"));
        std::fs::create_dir_all(data.join(DATA_DIRS[0])).unwrap();
        std::fs::create_dir_all(&prog).unwrap();
        std::fs::write(data.join("teka.json"), "{}").unwrap();
        std::fs::write(prog.join("teka.json"), "{}").unwrap();
        std::fs::write(prog.join("чуже.txt"), "x").unwrap();
        assert!(has_data(&data));
        // a separate data folder disappears completely
        remove_data(&data, &prog);
        assert!(!data.exists());
        // data next to the program: other files and the folder itself stay
        remove_data(&prog, &prog);
        assert!(!prog.join("teka.json").exists() && prog.join("чуже.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn version_of_a_file() {
        let v = crate::win::file_version(Path::new(r"C:\Windows\System32\notepad.exe")).unwrap();
        assert!(v.split('.').count() == 3, "{v}");
        assert_eq!(crate::win::file_version(Path::new(r"C:\Windows\win.ini")), None);
    }

    #[test]
    fn folder_rules() {
        assert!(check_dir(Path::new(r"D:\Програми\Teka")).is_ok());
        assert!(check_dir(Path::new(r"C:\Program Files\Teka")).is_ok());
        assert!(check_dir(Path::new(r"D:\")).is_err());
        assert!(check_dir(Path::new(r"Teka")).is_err());
        assert!(check_dir(Path::new(r"\\server\share\Teka")).is_err());
        let prot = [PathBuf::from(r"C:\Program Files"), PathBuf::from(r"C:\Windows")];
        let under = |p: &str| crate::system::under_any(Path::new(p), &prot);
        assert!(under(r"C:\Program Files\Teka") && under(r"c:\program files") && under(r"C:\Windows\System32"));
        assert!(!under(r"C:\Program Files Other\Teka") && !under(r"D:\Програми\Teka"));
    }

    #[test]
    fn install_and_unregister() {
        crate::win::com_init();
        let base = std::env::temp_dir().join(format!("teka-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("TekaSetup.exe");
        std::fs::write(&src, vec![0x4D, 0x5A, 1, 2, 3]).unwrap();
        let key = format!(r"Software\TekaTest\Uninstall-{}", std::process::id());
        let t = Target { dir: base.join("Моя тека").join("Teka"), lnks: vec![base.join("Menu").join(lnk()), base.join("Desktop").join(lnk())], key: key.clone() };
        // the settings of the previous installation must survive a repeated one
        std::fs::create_dir_all(&t.dir).unwrap();
        std::fs::write(t.dir.join("teka.json"), r#"{"dual":false}"#).unwrap();

        let exe = install_to(&src, &t, "1.2.3").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap().len(), 5);
        assert!(t.lnks.iter().all(|l| l.exists()), "ярлики в меню «Пуск» і на робочому столі");
        assert_eq!(reg_get(&key, Some("DisplayVersion")).as_deref(), Some("1.2.3"));
        assert_eq!(reg_get(&key, Some("UninstallString")), Some(format!("\"{}\" --uninstall", exe.display())));
        assert!(has_data(&t.dir));
        // the installer's parameters get into the settings, the other settings stay
        apply_options(&t.dir, true, false, true, Some(true), "pl");
        let cfg: crate::config::Config = serde_json::from_str(&std::fs::read_to_string(t.dir.join("teka.json")).unwrap()).unwrap();
        assert!(cfg.nav.background && !cfg.nav.autostart && !cfg.dual && cfg.nav.gdi_output);
        // an update without the window leaves the choice alone
        apply_options(&t.dir, true, false, true, None, "pl");
        let cfg: crate::config::Config = serde_json::from_str(&std::fs::read_to_string(t.dir.join("teka.json")).unwrap()).unwrap();
        assert!(cfg.nav.gdi_output);
        // installing again from the installed copy itself breaks nothing
        install_to(&exe, &t, "1.2.4").unwrap();
        assert_eq!(reg_get(&key, Some("DisplayVersion")).as_deref(), Some("1.2.4"));

        unregister(&key);
        assert!(t.lnks.iter().all(|l| !l.exists()));
        assert_eq!(reg_get(&key, Some("DisplayVersion")), None);
        // only its own: other tests keep theirs in the same branch
        reg_delete_tree(&key);
        let _ = std::fs::remove_dir_all(&base);
    }
}
