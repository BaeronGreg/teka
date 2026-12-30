//! The main window: menus, toolbar, folder tree, two panes with tabs, dialogs, shortcuts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Button, Color32, DragAndDrop, Frame, Id, Key, Label, Layout, Margin, Modifiers,
    Rect, RichText, ScrollArea, Sense, TextEdit, TextureId, Ui,
};

mod chrome;
mod menubar;
mod update;
mod wins;
mod events;
mod asks;
mod busy;
pub use asks::PATIENCE;
mod load;
mod find;
mod input;
mod scripting;
mod apply;
mod act_nav;
mod act_view;
mod act_files;
mod act_tools;
mod ops;
mod frame;
mod dialogs;
mod action;
mod init;
mod helpers;
mod util;
pub use action::*;
pub use util::*;
use wins::{all_panes, WinState};
pub(crate) use menubar::menu_catalog;

use crate::config::Config;
use crate::format::{FmtSource, FolderFormat, Formats, GroupKey, ViewMode};
use crate::i18n::TextKey;
use crate::icons::Icons;
use crate::model::{io_err, plural, SortKey, TypeNames};
use crate::pane::{search_format, wild_match, InlineRename, Loc, Pane, SearchInfo, Tab};
use crate::panel::{pane_ui, Cx};
use crate::rename::{BatchRename, Outcome};
use crate::findpanel::{FindCx, FindOut, FindPanel, Output};
use crate::search::{SearchJob, SearchSpec};
use crate::sync::{SyncOut, SyncWin};
use crate::dupes::{DupOut, DupWin};
use crate::jobs::{copy_job, move_job, Jobs, JobsOut, Undo};
use crate::tools::{AttrDlg, DlgOut, LinkKind, SplitDlg};
use crate::sizes::DirSizes;
use crate::thumbs::Thumbs;
use crate::tree::{Tree, TreeCx};
use crate::viewer::Viewer;
use crate::win::{self, folders, DriveInfo, FileOp};

pub fn accent() -> Color32 {
    crate::theme::pal().accent
}
pub const BAR_RED: Color32 = Color32::from_rgb(235, 85, 85);
/// Teka's fonts and base style for separate windows outside `App` (the installer).
pub fn base_style(ctx: &egui::Context) {
    setup_style(ctx);
}

pub fn dim() -> Color32 {
    crate::theme::pal().dim
}
pub fn hidden() -> Color32 {
    crate::theme::pal().hidden
}

pub struct App {
    panes: [Pane; 2],
    active: usize,
    dual: bool,
    show_tree: bool,
    show_hidden: bool,
    favorites: Vec<PathBuf>,
    known: Vec<(String, PathBuf)>,
    icons: Icons,
    types: TypeNames,
    drives: Vec<DriveInfo>,
    tree: Tree,
    actions: Vec<Action>,
    dialog: Option<Dialog>,
    /// What is wrong with the input of the open dialog.
    dialog_err: Option<String>,
    /// Who holds the file a copy is asking about.
    holders: Option<busy::Busy>,
    /// “Extract to the other pane”: the names in the archive are being read; the archive, where to.
    /// Files another program is still giving (`virtdrop`): (their folder, where to).
    receiving: Vec<(PathBuf, PathBuf)>,
    /// A batch rename (or its undo) goes on beside the window: the result, whether to close the dialog then, whether it is an undo.
    #[allow(clippy::type_complexity)]
    /// The backup before an update is being made, since when.
    update_backup: Option<(win::Late<()>, Instant)>,
    #[allow(clippy::type_complexity)]
    renaming: Option<(win::Late<(Vec<(PathBuf, PathBuf)>, Option<String>)>, bool, bool)>,
    /// The list goes to the printer (`print.rs`), and what has been said of it last.
    printing: Option<Printing>,
    print_win: Option<crate::printwin::PrintWin>,
    /// The list of an archive is being read to know whether what waits needs a password.
    #[allow(clippy::type_complexity)]
    arc_look: Vec<(win::Late<()>, PathBuf, Vec<String>, AfterKey)>,
    /// Items to open in other windows when their password is there: the window, the pane, the archive, the item.
    arc_open: Vec<(u32, usize, PathBuf, PathBuf)>,
    /// A password is being tried.
    #[allow(clippy::type_complexity)]
    arc_try: Option<(win::Late<Result<(), String>>, PathBuf, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    extract_wait: Option<(std::sync::mpsc::Receiver<Option<Option<Vec<PathBuf>>>>, PathBuf, PathBuf)>,
    status: Option<(String, Instant)>,
    /// What scripts of events have said lately: (event, words, when).
    said: Vec<(String, String, Instant)>,
    jobs: Jobs,
    labels: std::collections::HashMap<String, u8>,
    status_marks: std::collections::HashMap<String, u8>,
    collections: Vec<crate::config::Collection>,
    /// Watching local folders — also in a thread of its own: the drive may be asleep (0.44.19).
    disk_watch: std::sync::mpsc::Sender<HashSet<PathBuf>>,
    watched: HashSet<PathBuf>,
    changed: Arc<Mutex<HashSet<PathBuf>>>,
    last_reload: Instant,
    typeahead: (String, Instant),
    /// Linked panes (browsed together) and the panes' folders in the previous frame.
    linked: bool,
    link_prev: [Option<PathBuf>; 2],
    hover_pane: Option<usize>,
    /// Put the focus into the search field of the menu bar (Ctrl+Shift+L).
    focus_quick: bool,
    /// the update window is open (`app/update.rs`)
    update_win: bool,
    /// Crash log window: (text, whether it is a crash of the previous run) — 0.44.4
    crash_report: Option<(String, bool)>,
    text_focus: bool,
    /// The last click was on the panes, not on a tool window lying over them: then the keys are for the files.
    panes_clicked: bool,
    paste_was_down: bool,
    window: Option<(f32, f32, bool)>,
    formats: Formats,
    sizes: DirSizes,
    folder_sizes: bool,
    manual_sizes: HashSet<PathBuf>,
    /// The folder the pointer rests on (`Action::HoverSize`).
    hover_size: Option<PathBuf>,
    /// Sizes counted under the pointer: they go away when the user moves elsewhere (0.46.1).
    hover_done: HashSet<PathBuf>,
    /// Where the user is now: whether a window is active, which one, the pane and the place in it.
    place: Option<(bool, u32, usize, Loc)>,
    sizes_dirty: bool,
    thumbs: Thumbs,
    viewer: Viewer,
    show_viewer: bool,
    rects: [Rect; 2],
    searches: std::collections::HashMap<u64, SearchJob>,
    next_search: u64,
    /// The search panel at the bottom of the window (Ctrl+F).
    find: FindPanel,
    find_open: bool,
    find_height: f32,
    /// The split of the panes (share of the first one): side by side and one above the other; saved in teka.json.
    split_h: f32,
    split_v: f32,
    find_resize: Option<f32>,
    /// Searches that send their results to a collection: id → (search, collection name).
    coll_jobs: std::collections::HashMap<u64, (SearchJob, String)>,
    /// Values of the additional columns (Windows properties, checksums).
    cols: crate::columns::ColLoader,
    col_req: Vec<(PathBuf, SortKey, (u64, Option<std::time::SystemTime>))>,
    /// The library of saved filters and its window.
    filters: Vec<crate::filters::Filter>,
    filter_win: Option<crate::filters::FilterWin>,
    sync_tasks: Vec<crate::sync::SyncTask>,
    rename_presets: Vec<crate::rename::Preset>,
    rename_last: Option<crate::rename::Preset>,
    /// The “File already exists” dialog: (which file it is for, own name).
    replace_name: Option<(PathBuf, String)>,
    manual_orders: std::collections::HashMap<String, Vec<String>>,
    /// The format of “This PC” (separate from folder formats).
    drives_fmt: FolderFormat,
    /// The context menu was called from the keyboard (Shift+F10) — then Shift does not mean “extended”.
    menu_from_key: bool,
    /// Editing mode of the built-in menus (0.30).
    menu_edit: bool,
    /// Rhai events (0.31): start-up already handled; the last folders of the panes (window, pane); times of the
    /// runs.
    ev_started: bool,
    ev_prev: std::collections::HashMap<(u32, usize), PathBuf>,
    ev_times: Vec<std::time::Instant>,
    /// The selection event: (window, pane, fingerprint of the selection), when it changed, whether it has already
    /// run.
    ev_sel: Option<((u32, usize, u64), std::time::Instant, bool)>,
    /// Finished operations waiting for the “op” event.
    ev_ops: Vec<(String, String, f32)>,
    /// The “tab” event: (window, uid of the active tab) in the previous frame.
    ev_tab: Option<(u32, u64)>,
    /// The “new files” event: the folder and the paths it had before the change on disk.
    ev_new: Vec<(PathBuf, std::collections::HashSet<PathBuf>)>,
    theme: crate::theme::Theme,
    toolbar_hidden: Vec<String>,
    toolbar_order: Vec<String>,
    custom: Vec<crate::system::CustomCmd>,
    hotkey_on: bool,
    /// Reassigned shortcuts (id → key combination).
    keymap: std::collections::BTreeMap<String, String>,
    /// Image viewer window. Viewer windows (photos, documents): every open file has a window of its own.
    imgviews: Vec<crate::imgview::ImgView>,
    image_viewer: bool,
    /// The “Search in …” field of the menu bar.
    quick_search: String,
    ftp_sites: Vec<crate::config::FtpSite>,
    fav_bar: bool,
    toolbar_size: u8,
    nav: crate::config::NavPrefs,
    /// Animation of the panes' content: (moment of the move, direction: 1 — deeper, -1 — back/up).
    pub(crate) anim: [(Instant, f32); 2],
    /// The previous place of each pane (to notice a move).
    anim_loc: [Loc; 2],
    /// Closed tabs (for “Reopen closed tab”): (pane, place).
    closed_tabs: Vec<(usize, Loc)>,
    title_themed: bool,
    cloak_frames: u8,
    /// Place of the main window (`Config::window_rect`): set on the first frame while the window is cloaked.
    window_rect: Option<[i32; 4]>,
    /// `Config::viewer_monitor`.
    viewer_monitor: Option<[i32; 2]>,
    home: Option<PathBuf>,
    /// Cloud storage folders (OneDrive and others).
    clouds: Vec<(String, PathBuf)>,
    /// Steps of a custom button's script that are still running.
    script: std::collections::VecDeque<crate::script::Step>,
    /// Script variables (@set) and the stack of conditions (@if): (the parent branch runs, the condition, in @else).
    script_vars: std::collections::HashMap<String, String>,
    script_if: Vec<(bool, bool, bool)>,
    /// The current item of @foreach (0.29).
    script_item: Option<PathBuf>,
    /// The path for the next Rhai script instead of the selection (a button from the tree/drive menu, 0.35).
    rhai_target: Option<PathBuf>,
    /// FTP folder listings loading in the background: (pane, folder, result). Network folders being read in the
    /// background: (place, read once more when finished, result).
    net_lists: Vec<(Loc, bool, std::sync::mpsc::Receiver<Result<Vec<crate::model::Entry>, String>>)>,
    /// Labels from NTFS streams still being read in the background (0.46.3).
    /// Rules that read files: what they are, what they have said, and the readings that go on.
    rule_src: Vec<crate::filters::Filter>,
    rule_known: load::RuleKnown,
    #[allow(clippy::type_complexity)]
    rule_reads: Vec<(Loc, std::sync::mpsc::Receiver<(PathBuf, (u64, Option<std::time::SystemTime>, u8))>, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    label_reads: Vec<(Loc, std::sync::mpsc::Receiver<std::collections::HashMap<PathBuf, u8>>)>,
    /// Watching network folders — in a thread of its own (`net_watch`).
    net_watch: std::sync::mpsc::Sender<HashSet<PathBuf>>,
    /// Collections that were read lately: when, and how to stop it.
    coll_reads: Vec<(Loc, Instant, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    ftp_lists: Vec<(usize, Loc, std::sync::mpsc::Receiver<Result<Vec<crate::model::Entry>, String>>, bool)>,
    hotkey: Option<crate::system::Hotkey>,
    /// Background mode (0.26): the tray icon, the hook for double clicks on the desktop, the first-run window.
    tray: Option<crate::background::Tray>,
    /// Diagnostics of continuous frames (`crashlog::RepaintWatch`).
    repaint_watch: crate::crashlog::RepaintWatch,
    /// The copy progress window (`copywin.rs`).
    copy_win: crate::copywin::CopyWin,
    desk: Option<crate::background::DesktopHook>,
    /// The Win+E hook (when “Win+E opens Teka” is on).
    wine: Option<crate::background::WinEHook>,
    /// Started with “--background” (autostart) — the tray icon is needed even if background mode is off.
    started_bg: bool,
    /// How many of the first frames still have to hide the window (eframe shows it by itself after the first frame).
    hide_frames: u8,
    welcome: Option<crate::background::Welcome>,
    inbox: Arc<Mutex<Vec<String>>>,
    /// Paths from outside for the second window that was used last (`ui_win`) — opened in its own frame (0.44.8).
    ext_paths: Vec<PathBuf>,
    /// Changes that an assistant asks for, waiting for the user (`asks.rs`).
    asks: std::collections::VecDeque<asks::Ask>,
    /// Fingerprint of the main window's tabs for `autosave_tabs`.
    tabs_sig: u64,
    settings: Option<crate::settings::SettingsWin>,
    layouts: Vec<crate::config::LayoutSave>,
    tab_groups: Vec<crate::config::TabGroup>,
    sync: Option<SyncWin>,
    dupes: Option<DupWin>,
    /// Teka's own “Properties” window (`propwin.rs`).
    props: Option<crate::propwin::PropWin>,
    /// The “Settings backups” window (`backupwin.rs`, 0.44).
    backup_win: Option<crate::backupwin::BackupWin>,
    /// Settings restored from a backup: applied at the start of the next frame (`apply_config`).
    pending_cfg: Option<Config>,
    /// Several windows (0.28, `app/wins.rs`): the other windows, the state of the main one while a second one is
    /// drawn, the number of the window being drawn, the number counter, “close this window”, the window for dialogs.
    wins: Vec<WinState>,
    parked: Option<WinState>,
    cur_win: u32,
    next_win: u32,
    close_cur: bool,
    ui_win: u32,
    /// The undo that is running (its title in the queue, what it takes back): a message says when it is over.
    undoing: Option<(String, String)>,
    /// A job that is told about when it has finished: its title and the message.
    tell: Option<(String, String)>,
}

impl App {
    fn status(&mut self, s: impl Into<String>) {
        self.status = Some((s.into(), Instant::now()));
    }

    fn visible_panes(&self) -> Vec<usize> {
        if self.dual {
            vec![0, 1]
        } else {
            vec![self.active]
        }
    }

    fn tab(&self, p: usize) -> &Tab {
        self.panes[p].tab()
    }

    fn tab_mut(&mut self, p: usize) -> &mut Tab {
        self.panes[p].tab_mut()
    }

    fn cur_dir(&self, p: usize) -> Option<PathBuf> {
        self.tab(p).loc.dir().map(Path::to_path_buf)
    }

    fn sel(&self) -> Vec<PathBuf> {
        self.tab(self.active).selection()
    }

    /// Items of the active tab in display order: (path, is it a folder, name).
    fn items(&self, p: usize) -> Vec<(PathBuf, bool, String)> {
        let t = self.tab(p);
        match t.loc {
            Loc::ThisPc => self.drives.iter().map(|d| (d.root.clone(), true, d.name.clone())).collect(),
            _ => t.view_paths().map(|e| (e.path.clone(), e.is_dir, e.name.clone())).collect(),
        }
    }

    // ------------------------------------------------------------ background events
}

/// Debug: trace of the first frames and of every long one (`trace::step`).
#[cfg(debug_assertions)]
struct FrameSteps(u32, Instant);

#[cfg(debug_assertions)]
impl FrameSteps {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 40 {
            crate::trace::step(&format!("frame {n} begins"));
        }
        FrameSteps(n, Instant::now())
    }
}

#[cfg(debug_assertions)]
impl Drop for FrameSteps {
    fn drop(&mut self) {
        let ms = self.1.elapsed().as_millis();
        if self.0 < 40 || ms > 10 {
            crate::trace::step(&format!("frame {} ends, {ms} ms", self.0));
        }
    }
}

impl eframe::App for App {
    /// Events of the text fields' context menu (`textmenu`) — go into the input of the next frame.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::textmenu::inject(raw_input);
        App::external_hover(_ctx, raw_input);
    }

    /// Colour of the window before the first drawn frame — matches the theme (not white).
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        crate::theme::pal().list_bg.to_normalized_gamma_f32()
    }

    /// Before every `ui`, and for a minimised, hidden or covered window — instead of it (eframe then does not
    /// call `ui`). Everything that must work in any state of the window is here: quitting, closing, updating.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::remote::sync(&self.nav, ctx);
        self.poll_remote(ctx);
        // check of the hang log in a debug build: TEKA_HANG_TEST=<ms> — the window thread “falls asleep” once, 3 s
        // after the start (a hidden window does not get into the log if the pause is shorter than 10 s)
        if cfg!(debug_assertions) {
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let t = *START.get_or_init(std::time::Instant::now);
            if let Some(ms) = std::env::var("TEKA_HANG_TEST").ok().and_then(|v| v.parse::<u64>().ok()) {
                if t.elapsed().as_secs() >= 3 && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if crate::system::take_admin_started() {
            self.save_config();
            crate::config::flush();
            crate::system::quit_now();
        }
        self.update_steps();
        self.repaint_watch.frame(ctx);
        if cfg!(debug_assertions) && std::env::var_os("TEKA_REPAINT_TEST").is_some() {
            ctx.request_repaint(); // check of `RepaintWatch`: artificial continuous frames
        }
        // check of the copy progress window: TEKA_COPY_TEST="from|to" — copying at start-up, a pause after 15 s
        if cfg!(debug_assertions) {
            static ONCE: std::sync::Once = std::sync::Once::new();
            // TEKA_COPY_DELAY=<ms> — start not on the first frame but later (screenshots for the README)
            static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let t0 = *T0.get_or_init(std::time::Instant::now);
            let delay = std::env::var("TEKA_COPY_DELAY").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            if delay > 0 && t0.elapsed().as_millis() < delay as u128 {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            } else if let Some(v) = std::env::var_os("TEKA_COPY_TEST") {
                ONCE.call_once(|| {
                    let v = v.to_string_lossy().into_owned();
                    if let Some((a, b)) = v.split_once('|') {
                        let paths: Vec<PathBuf> = std::fs::read_dir(a).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                        self.jobs.submit(crate::i18n::t("Копіювання"), crate::jobs::copy_job(paths, PathBuf::from(b)));
                        if std::env::var_os("TEKA_COPY_HIDE").is_some() {
                            self.copy_win.hide_next = true;
                        }
                        if std::env::var_os("TEKA_COPY_SKIP").is_some() {
                            // check of the error dialog and the summary: answer “Skip” after 4 s
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_millis(4000));
                                if let Some(p) = crate::copier::current() {
                                    p.answer_error(crate::copier::OnError::Skip);
                                }
                            });
                        }
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(15000));
                            if let Some(p) = crate::copier::current() {
                                p.paused.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        });
                    }
                });
            }
        }
        if crate::system::take_closed_to_tray() {
            // the window is already hidden in the subclass (WM_CLOSE) — write the settings and bring winit's state
            // in line
            self.save_config();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.save_config();
            if self.tray.is_some() && !crate::background::quitting() {
                // background mode: the window only hides, Teka stays in the tray
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else if !crate::background::quitting() && self.asks_before_quit() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else {
                self.tray = None; // remove the icon before the process exits
                self.desk = None;
                crate::shellwin::revoke_all();
                // the normal exit of the process (after run_native) sometimes hangs: a process without a window
                // stays with one thread and holds the pipe — finish at once, the settings are already written
                // (0.44.8)
                crate::config::flush();
                crate::system::quit_now();
            }
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        note_popups(ctx);
        // an in-process preview handler may have changed the thread's DPI mode — restore it
        win::keep_dpi();
        // panels open by egui's own time: the same as the one of folders (until 0.52.1 the setting did not reach them)
        let time = if self.nav.animations { self.nav.anim_ms as f32 / 1000.0 } else { egui::Style::default().animation_time };
        if (ctx.global_style().animation_time - time).abs() > 0.001 {
            ctx.all_styles_mut(|s| s.animation_time = time);
        }
        // at the end of the frame (and on an early return) — open the links of this frame ourselves
        let _links = OpenLinks(ctx.clone());
        #[cfg(debug_assertions)]
        let _frame_log = FrameLog::new(ctx);
        #[cfg(debug_assertions)]
        let _steps = FrameSteps::new();
        if win::take_drives_changed() {
            // tabs that could not be read because their drive was missing
            for t in crate::app::wins::all_panes!(self).flat_map(|p| p.tabs.iter_mut()) {
                if t.error.is_some() && matches!(&t.loc, Loc::Dir(d) if !win::is_net_path(d) && !win::drive_absent(d)) {
                    t.loaded = false;
                }
            }
            self.drives = win::drives_known();
            // the computer is on the network again — open the folders that could not be read
            for t in crate::app::wins::all_panes!(self).flat_map(|p| p.tabs.iter_mut()) {
                let dead = t.error.as_deref().is_some_and(|e| e != crate::ftp::LOADING.t());
                if dead && matches!(&t.loc, Loc::Dir(d) if win::is_net_path(d) && win::net_drive_state(d).is_none() && !win::net_login_needed(d)) {
                    t.loaded = false;
                }
            }
        }
        if self.drives.iter().any(|d| d.kind == win::DriveKind::Network) {
            win::poll_net_drives(&self.drives);
            ctx.request_repaint_after(Duration::from_secs(31));
        }
        for e in win::take_open_errors() {
            self.status(e);
        }
        if crate::system::take_admin_cancelled() {
            self.status(crate::i18n::t("Перезапуск скасовано"));
        }
        // title bar in the theme's colour (the window appears only after App::new)
        if !self.title_themed {
            let h = crate::system::main_window();
            if !h.is_null() {
                win::set_dark_titlebar(h, crate::theme::is_dark());
                win::cloak(h, true);
                // the saved place and size — while the window is still cloaked (no visible jump)
                if let Some(r) = self.window_rect {
                    crate::system::restore_placement(r);
                }
                self.title_themed = true;
                self.cloak_frames = 4;
            }
        }
        // the window is cloaked for the first frames: eframe shows it before the first frame is on the screen
        if self.cloak_frames > 0 {
            self.cloak_frames -= 1;
            if self.cloak_frames == 0 {
                win::cloak(crate::system::main_window(), false);
            }
            ctx.request_repaint();
        }
        // interface scale from the settings
        let z = self.nav.ui_scale.clamp(0.7, 2.0);
        if (ctx.zoom_factor() - z).abs() > 0.001 {
            ctx.set_zoom_factor(z);
        }
        if let Some(cfg) = self.pending_cfg.take() {
            self.apply_config(ctx, cfg);
        }
        self.poll_ops();
        self.poll_inbox();
        self.poll_searches(ctx);
        self.poll_columns();
        self.poll_extract();
        self.poll_renaming();
        self.poll_printing();
        self.poll_arckey();
        self.poll_received();
        self.poll_ftp(ctx);
        self.poll_net();
        self.poll_label_reads();
        self.drop_hover_sizes(ctx);
        crate::cjk::apply(ctx);
        self.poll_changes(ctx);
        // tabs of a stack stay together (after opening, closing and moving tabs)
        for pn in all_panes!(self) {
            pn.normalize_stacks();
        }
        self.request_sizes();
        self.apply_sizes();
        self.thumbs.poll(ctx);
        self.icons.poll(ctx);
        self.sync_watches();
        if !self.wins.iter().any(|w| w.id == self.ui_win) {
            self.ui_win = 0;
        }

        self.window_body(root, ctx, true);
        crate::crashlog::doing(String::new());
        crate::textmenu::frame(ctx);
        self.show_print_win(ctx);
        let mut vi = 0;
        while vi < self.imgviews.len() {
            self.imgviews[vi].confirm = self.nav.confirm_recycle;
            let outs = self.imgviews[vi].show(ctx);
            for o in outs {
                match o {
                    crate::imgview::ViewOut::Delete(p) => {
                        self.run_op(FileOp::Recycle, vec![p], None);
                        self.imgviews[vi].remove_current();
                    }
                    crate::imgview::ViewOut::Rename(p, name) => {
                        let new = p.with_file_name(&name);
                        if self.rename_one(p.clone(), name) {
                            for v in &mut self.imgviews {
                                v.renamed(&p, new.clone());
                            }
                        }
                    }
                    crate::imgview::ViewOut::Reveal(p) => {
                        self.actions.push(Action::Reveal(self.active, p));
                        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                    }
                    crate::imgview::ViewOut::Prefs(bg, top, info) => {
                        self.nav.viewer_bg = bg;
                        self.nav.viewer_top = top;
                        self.nav.viewer_info = info;
                        self.nav.doc_dark = crate::preview::is_dark();
                        self.save_config();
                    }
                    crate::imgview::ViewOut::Fixed(on) => {
                        self.nav.viewer_fixed = on;
                        self.imgviews.iter_mut().for_each(|v| v.set_fixed(on));
                        self.save_config();
                    }
                    crate::imgview::ViewOut::Wallpaper(p) => match set_wallpaper(&p) {
                        Ok(()) => self.status(crate::i18n::t("Шпалери змінено")),
                        Err(e) => self.status(e),
                    },
                    crate::imgview::ViewOut::Print(what, from) => self.start_printing(*what, from, true, ctx),
                    crate::imgview::ViewOut::OpenExternal(p) => {
                        win::open_bg(move || Ok(p));
                    }
                }
            }
            if self.imgviews[vi].open {
                vi += 1;
            } else {
                let v = self.imgviews.remove(vi);
                if v.monitor.is_some() && v.monitor != self.viewer_monitor {
                    self.viewer_monitor = v.monitor;
                    self.save_config();
                }
                if v.is_fixed() && v.size[0] > 0.0 && v.size != self.nav.viewer_size {
                    self.nav.viewer_size = v.size;
                    self.save_config();
                }
            }
        }
        self.secondary_windows(ctx);
        // the sizes of the pane just entered are asked for at the start of a frame: do not wait for the mouse
        if self.folder_sizes && self.has_moved() {
            ctx.request_repaint();
        }
        self.track_window(ctx);
        crate::shellmenu::warm_ui(ctx);
        let shown = crate::system::take_shown();
        if shown {
            self.hide_frames = 0; // already shown from the tray
            self.cloak_frames = 4; // covered until it has a picture (`system::show_hidden`)
            ctx.request_repaint();
        } else if self.hide_frames > 0 {
            self.hide_frames -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if shown {
            // the window was shown from outside (tray, desktop) — tell winit so that its state matches
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(w) = &mut self.welcome {
            if w.ui(ctx) {
                let w = self.welcome.take().unwrap();
                self.finish_welcome(ctx, w);
            }
        }
        self.autosave_tabs();
        // “Show in folder” from other programs (if Teka replaces Explorer)
        let folders = {
            let (panes, active, dual, ..) = self.main_state();
            let mut v: [Option<PathBuf>; 2] = std::array::from_fn(|i| match &panes[i].tab().loc {
                // an open archive — its folder: without a registered window “Show in folder” went to Explorer
                // (0.44.18)
                Loc::Archive(z, _) if (dual || i == active) && !win::is_net_path(z) => z.parent().map(Path::to_path_buf),
                // not a network one: Windows would look for it on the network in this thread
                Loc::Dir(d) if (dual || i == active) && !win::is_net_path(d) => Some(d.clone()),
                _ => None,
            });
            // the main window is registered first — its place must not stay empty
            if v[0].is_none() {
                v.swap(0, 1);
            }
            v
        };
        crate::shellwin::sync(ctx, &self.inbox, folders);
        crate::cjk::frame_end(ctx);
    }
}

/// Without opening them, eframe only queues links (`Hyperlink`, `open_url`) in the frame — Teka opens them itself
/// (0.46.7). Debug only: `TEKA_FRAMES=<file>` — draw frames continuously and every 2 s append to the file the number
/// of frames and the average and longest time of `App::ui` (measuring smoothness, e.g. of the tree on big folders).
#[cfg(debug_assertions)]
struct FrameLog(std::time::Instant, egui::Context);

#[cfg(debug_assertions)]
impl FrameLog {
    fn new(ctx: &egui::Context) -> Self {
        FrameLog(std::time::Instant::now(), ctx.clone())
    }
}

#[cfg(debug_assertions)]
impl Drop for FrameLog {
    fn drop(&mut self) {
        use std::sync::Mutex;
        static ACC: Mutex<(u32, f64, f64, Option<std::time::Instant>)> = Mutex::new((0, 0.0, 0.0, None));
        let Some(file) = std::env::var_os("TEKA_FRAMES") else { return };
        let ms = self.0.elapsed().as_secs_f64() * 1000.0;
        self.1.request_repaint();
        let mut a = ACC.lock().unwrap_or_else(|e| e.into_inner());
        a.0 += 1;
        a.1 += ms;
        a.2 = a.2.max(ms);
        let start = *a.3.get_or_insert(self.0);
        if start.elapsed().as_secs_f64() >= 2.0 {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
                let _ = writeln!(f, "frames {} avg {:.2} ms max {:.2} ms", a.0, a.1 / a.0 as f64, a.2);
            }
            *a = (0, 0.0, 0.0, Some(std::time::Instant::now()));
        }
    }
}

struct OpenLinks(egui::Context);

impl Drop for OpenLinks {
    fn drop(&mut self) {
        self.0.output_mut(|o| {
            o.commands.retain(|c| match c {
                egui::OutputCommand::OpenUrl(u) => {
                    crate::win::open_url(&u.url);
                    false
                }
                _ => true,
            })
        });
    }
}
