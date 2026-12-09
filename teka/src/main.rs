#![windows_subsystem = "windows"]

mod app;
mod textmenu;
mod archive;
mod background;
mod backups;
mod backupwin;
mod config;
mod shellwin;
mod copier;
mod crashlog;
mod ctxmenu;
mod docview;
mod dupes;
mod evalcol;
mod format;
mod ftp;
mod webdav;
mod cloud;
mod icons;
mod imaging;
mod imgview;
mod i18n;
mod install;
mod jobs;
mod keys;
mod list;
mod menuicons;
mod model;
mod pane;
mod panel;
mod preview;
mod propwin;
mod rename;
mod rhaiscript;
mod script;
mod columns;
mod copyfilter;
mod decoders;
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
mod thumbs;
mod tools;
mod tree;
mod update;
mod userbars;
mod viewer;
mod win;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Службовий режим для build.ps1: Teka.exe --write-ico шлях.ico
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--write-ico" {
        let _ = icons::write_ico(std::path::Path::new(&args[2]));
        return Ok(());
    }

    // Помічник Win+E (background::WinEHook): лише хук клавіатури, без вікна й без каналу
    if args.len() == 3 && args[1] == "--win-e-hook" {
        if let Ok(pid) = args[2].parse() {
            background::run_win_e_hook(pid);
        }
        return Ok(());
    }

    // Встановлення в систему й видалення (install.rs): TekaSetup.exe / --install, --uninstall
    // кроки, що потребують прав адміністратора («Тека» в Program Files), — окремим запуском
    if let Some(i) = args.iter().position(|a| a == "--install-files" || a == "--apply-update") {
        let (Some(a), Some(b)) = (args.get(i + 1), args.get(i + 2)) else { std::process::exit(2) };
        let r = if args[i] == "--install-files" { install::copy_files(a.as_ref(), b.as_ref()) } else { update::apply_elevated(a.as_ref(), b.as_ref()) };
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--uninstall") {
        install::run_uninstall();
        return Ok(());
    }
    if let Ok(exe) = std::env::current_exe() {
        if install::is_setup(&exe, &args) {
            return install::run_setup();
        }
    }

    // Перезапуск (оновлення, відновлення налаштувань): дочекатися виходу попереднього примірника,
    // інакше цей запуск знайде його канал, попросить «показатися» й сам вийде.
    if let Some(pid) = args.iter().find_map(|a| a.strip_prefix("--after=")).and_then(|p| p.parse().ok()) {
        system::wait_pid(pid, 15_000);
    }

    // Запуск з шляхом (заміна Провідника) або «--show» (Win+E): якщо «Тека» вже відкрита — передати їй і вийти.
    let startup: Vec<String> = args.iter().skip(1).filter(|a| !a.starts_with("--")).map(|a| system::shell_arg(a)).collect();
    let background = args.iter().any(|a| a == "--background");
    // тека-виняток із заміни Провідника (0.42) — одразу Провідникові, «Теку» не відкривати
    if args.iter().any(|a| a == "--from-shell") {
        if let Some(p) = startup.first() {
            let nav = config::Config::load().nav;
            if nav.explorer_except_on && system::path_excluded(&nav.explorer_except, std::path::Path::new(p)) && system::shell_passthrough(p) {
                return Ok(());
            }
        }
    }
    if background && system::send_to_running("--background") {
        return Ok(());
    }
    // запуск без шляху, коли «Тека» вже працює (зокрема схована у фоні) — показати її
    if startup.is_empty() && !background && system::send_to_running("\n") {
        return Ok(());
    }
    if !startup.is_empty() && system::send_to_running(&startup.join("\n")) {
        return Ok(());
    }

    win::init();
    crashlog::install();
    // перевірка журналу збоїв у debug-збірці: TEKA_CRASH_TEST=1 — паніка одразу після запуску
    if cfg!(debug_assertions) && std::env::var_os("TEKA_CRASH_TEST").is_some() {
        panic!("тестова паніка (TEKA_CRASH_TEST)");
    }
    let cfg = config::Config::load();
    let (w, h, max) = cfg.window.unwrap_or((1400.0, 860.0, false));
    let viewport = egui::ViewportBuilder::default()
        .with_title(crate::i18n::t("Тека"))
        .with_inner_size([w, h])
        .with_min_inner_size([720.0, 420.0])
        .with_maximized(max && !background)
        // вікно створюється схованим: eframe показує його після першого намальованого кадру —
        // без білого спалаху (автозапуск у фоні ховає його знову, лишається значок у треї)
        .with_visible(false)
        .with_icon(egui::IconData { rgba: icons::app_icon(64), width: 64, height: 64 });
    // Рушій (пробно, 0.44.4): DirectX 12 через wgpu — кадри йдуть прямо в DXGI, тож параметр NVIDIA
    // «Метод відображення Vulkan/OpenGL» (шар DXGI для OpenGL дає «тіні» під час зміни розміру)
    // «Теку» не зачіпає. Якщо DX12 не запускається (стара відеокарта, віддалений стіл) — OpenGL.
    // Поки DX12 на перевірці (0.44.4) — типово OpenGL; `TEKA_RENDERER=dx12` вмикає DirectX 12.
    let state = std::rc::Rc::new(std::cell::RefCell::new(Some((cfg, startup))));
    let run = |renderer: eframe::Renderer, viewport: egui::ViewportBuilder| {
        let st = state.clone();
        let mut options = eframe::NativeOptions { viewport, renderer, ..Default::default() };
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut options.wgpu_options.wgpu_setup {
            c.instance_descriptor.backends = wgpu::Backends::DX12;
        }
        eframe::run_native(
            crate::i18n::t("Тека"),
            options,
            Box::new(move |cc| {
                let (cfg, startup) = st.borrow_mut().take().expect("App створюється один раз");
                Ok(Box::new(app::App::new(cc, cfg, startup)))
            }),
        )
    };
    let dx12 = std::env::var("TEKA_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("dx12"));
    if dx12 {
        match run(eframe::Renderer::Wgpu, viewport.clone()) {
            // App уже створено — програма відпрацювала (або впала пізніше): не перезапускати
            r if state.borrow().is_none() => return r,
            r => eprintln!("DirectX 12 недоступний, OpenGL: {:?}", r.err()),
        }
    }
    run(eframe::Renderer::Glow, viewport)
}
