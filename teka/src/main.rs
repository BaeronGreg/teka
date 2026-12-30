#![windows_subsystem = "windows"]

#[macro_use]
mod i18n;
mod app;
mod backdrop;
#[cfg(debug_assertions)]
mod testapi;
mod textmenu;
mod dragout;
mod archive;
mod arckey;
mod background;
mod backups;
mod backupwin;
mod config;
mod shellwin;
mod copier;
mod copywin;
mod crashlog;
mod darkdoc;
mod ctxmenu;
mod docview;
mod dupes;
mod erase;
mod errtext;
mod evalcol;
mod everything;
mod format;
mod ftp;
mod netmap;
mod network;
mod rarlist;
mod ziplist;
mod zipnames;
mod change;
mod cjk;
mod recycle;
mod webdav;
mod cloud;
mod icons;
mod imaging;
mod imgview;
mod install;
mod jobs;
mod keys;
mod langfiles;
mod libarc;
mod list;
mod mdpics;
mod menuicons;
mod model;
mod pane;
mod office;
mod panel;
mod pdfview;
mod present;
mod preview;
mod print;
mod printdoc;
mod printwin;
mod paper;
mod propwin;
mod remote;
mod rename;
mod rhaiscript;
mod script;
mod seal;
mod columns;
mod copyfilter;
mod decoders;
mod formats;
mod filters;
mod filetypes;
mod findex;
mod findpanel;
mod search;
mod settings;
mod sftp;
mod shellmenu;
mod sync;
mod system;
mod sizes;
mod theme;
mod textenc;
mod thumbs;
mod tools;
mod trace;
mod tree;
mod update;
mod userbars;
mod viewer;
mod virtdrop;
mod win;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Service mode for build.ps1: Teka.exe --write-ico path.ico
    let args: Vec<String> = std::env::args().collect();
    // a separate process for reading archives (libarc.rs)
    if args.len() > 2 && args[1] == "--arc" {
        std::process::exit(libarc::serve(&args[2..]));
    }
    if args.len() == 3 && args[1] == "--write-ico" {
        let _ = icons::write_ico(std::path::Path::new(&args[2]));
        return Ok(());
    }

    // Commands for other programs and the MCP server (remote.rs): they answer and exit, no window
    if args.iter().any(|a| a == "--mcp") {
        remote::run_mcp();
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if args.get(1).is_some_and(|a| a == "--do") {
        std::process::exit(remote::run_steps(&args[2..]));
    }
    if let Some(code) = remote::run_command(&args) {
        std::process::exit(code);
    }

    // The Win+E helper (background::WinEHook): only the keyboard hook, without a window and a pipe
    if args.len() == 3 && args[1] == "--win-e-hook" {
        if let Ok(pid) = args[2].parse() {
            background::run_win_e_hook(pid);
        }
        return Ok(());
    }

    // Installing into the system and uninstalling (install.rs): TekaSetup.exe / --install, --uninstall; steps that
    // need administrator rights (Teka in Program Files) are a separate launch
    // one Teka for all users of the PC: what is shared is written with administrator rights
    if let Some(i) = args.iter().position(|a| a == "--install-all") {
        let (Some(dir), Some(lang), Some(what)) = (args.get(i + 1), args.get(i + 2), args.get(i + 3)) else { std::process::exit(2) };
        std::process::exit(if install::install_all(dir.as_ref(), lang, what).is_ok() { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--remove-all") {
        std::process::exit(install::remove_all());
    }
    if args.iter().any(|a| a == "--forget-all") {
        install::forget_all();
        if !args.iter().any(|a| a == "--install-files") {
            std::process::exit(0);
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--install-files" || a == "--apply-update") {
        let (Some(a), Some(b)) = (args.get(i + 1), args.get(i + 2)) else { std::process::exit(2) };
        // (only this very program is ever put into a protected folder)
        let mine = || std::env::current_exe().is_ok_and(|e| install::same_file(&e, a.as_ref()));
        let r = if args[i] == "--install-files" { if mine() { install::copy_files(a.as_ref(), b.as_ref()) } else { std::process::exit(2) } } else { update::apply_elevated(a.as_ref(), b.as_ref()) };
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    // the old places of compressed files (erase.rs): moving clusters needs administrator rights
    if let Some(i) = args.iter().position(|a| a == "--cover-clusters") {
        let (Some(volume), Some(list)) = (args.get(i + 1), args.get(i + 2)) else { std::process::exit(2) };
        std::process::exit(match erase::cover_from(volume, list.as_ref()) {
            Ok(true) => 0,
            Ok(false) => 2,
            Err(_) => 1,
        });
    }
    if args.iter().any(|a| a == "--uninstall") {
        let code = install::run_uninstall(install::is_silent(&args));
        if install::is_silent(&args) {
            std::process::exit(code);
        }
        return Ok(());
    }
    if let Ok(exe) = std::env::current_exe() {
        if install::is_setup(&exe, &args) {
            if install::is_silent(&args) {
                std::process::exit(install::run_silent(&args));
            }
            return install::run_setup();
        }
    }

    // A restart (update, restoring the settings): wait for the previous instance to exit, otherwise this launch
    // finds its pipe, asks it to show itself and exits.
    if let Some(pid) = args.iter().find_map(|a| a.strip_prefix("--after=")).and_then(|p| p.parse().ok()) {
        system::wait_pid(pid, 15_000);
    }

    // A launch with a path (Explorer replacement) or “--show” (Win+E): if Teka is already open — pass it on and
    // exit.
    let mut startup: Vec<String> = args.iter().skip(1).filter(|a| !a.starts_with("--")).map(|a| system::shell_arg(a)).collect();
    let background = args.iter().any(|a| a == "--background");
    // an archive for which Teka was chosen as the program: open its content instead of selecting the file in the
    // folder
    if args.iter().any(|a| a == "--archive") {
        startup.iter_mut().for_each(|p| *p = format!("{}{p}", pane::ARCHIVE_MSG));
    }
    // a folder excluded from the Explorer replacement (0.42) — straight to Explorer, do not open Teka
    if args.iter().any(|a| a == "--from-shell") {
        if let Some(p) = startup.first() {
            // a double click in an Explorer window — stay in it; “Open in Teka” comes without --here
            if args.iter().any(|a| a == "--here") && system::explorer_here(p) {
                return Ok(());
            }
            let nav = config::Config::load().nav;
            if nav.explorer_except_on && system::path_excluded(&nav.explorer_except, std::path::Path::new(p)) && system::shell_passthrough(p) {
                return Ok(());
            }
        }
    }
    // “Teka.exe --quit” — close the running Teka (tests, scripts)
    if args.iter().any(|a| a == "--quit") {
        system::send_to_running("--quit");
        return Ok(());
    }
    if background && system::send_to_running("--background") {
        return Ok(());
    }
    // a launch without a path when Teka is already running (hidden in the background too) — show it
    if startup.is_empty() && !background && system::send_to_running("\n") {
        return Ok(());
    }
    if !startup.is_empty() && system::send_to_running(&startup.join("\n")) {
        return Ok(());
    }

    win::init();
    crashlog::install();
    // check of the crash log in a debug build: TEKA_CRASH_TEST=1 — a panic right after the start
    if cfg!(debug_assertions) && std::env::var_os("TEKA_CRASH_TEST").is_some() {
        panic!("тестова паніка (TEKA_CRASH_TEST)");
    }
    trace::step("main: before the settings");
    let cfg = config::Config::load();
    i18n::set(&cfg.nav.lang); // before the window is created: its title is in the interface language too
    if cfg.nav.gdi_output || cfg!(debug_assertions) && std::env::var_os("TEKA_GDI").is_some() {
        present::enable();
    }
    let (w, h, max) = cfg.window.unwrap_or((1400.0, 860.0, false));
    let viewport = egui::ViewportBuilder::default()
        .with_title(i18n::app_name())
        .with_inner_size([w, h])
        .with_min_inner_size([720.0, 420.0])
        .with_maximized(max && !background)
        // the window is created hidden: eframe shows it after the first drawn frame — without a white flash
        // (autostart in the background hides it again, the tray icon stays)
        .with_visible(false)
        .with_icon(egui::IconData { rgba: icons::app_icon(64), width: 64, height: 64 });
    #[cfg(debug_assertions)]
    let viewport = testapi::builder(viewport);
    // OpenGL (glow). The trial DirectX 12 (0.44.4) was removed in 0.44.6: the ghosting while resizing was there with
    // it too — a program profile in the NVIDIA panel removes it (see CLAUDE.md).
    trace::step("main: settings loaded, creating the window");
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(i18n::app_name(), options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, cfg, startup)))))
}
