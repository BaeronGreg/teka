//! Settings in `teka.json` next to the exe (portable, without AppData).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Paths of the tabs of the left/right pane ("" = “This PC”).
    pub tabs: [Vec<String>; 2],
    /// Own format of every tab (columns, widths, sorting, grouping) — in the order of `tabs`; empty (old settings) —
    /// the default format.
    pub tab_fmts: [Vec<crate::format::FolderFormat>; 2],
    /// Labels, colours and locks of the tabs — in the order of `tabs`.
    pub tab_meta: [Vec<TabMeta>; 2],
    pub active_tab: [usize; 2],
    pub active: usize,
    pub dual: bool,
    pub tree: bool,
    pub hidden: bool,
    pub favorites: Vec<String>,
    /// Width, height (logical Windows pixels, without the interface scale), maximised.
    pub window: Option<(f32, f32, bool)>,
    /// The normal (not maximised) place and size of the main window in screen pixels: left, top, right, bottom
    /// (`GetWindowPlacement`; 0.46.17 — before, the place was not saved at all).
    pub window_rect: Option<[i32; 4]>,
    /// The monitor on which the viewer was closed last: its middle in screen pixels.
    pub viewer_monitor: Option<[i32; 2]>,
    /// Folder formats (the default one + saved ones).
    pub formats: crate::format::Formats,
    /// Count folder sizes automatically.
    pub folder_sizes: bool,
    /// Preview pane.
    pub viewer: bool,
    /// Colour labels: path (lowercase) → label number.
    pub labels: std::collections::HashMap<String, u8>,
    /// Status icons: path (lowercase) → icon number (`tools::STATUSES`).
    pub status_marks: std::collections::HashMap<String, u8>,
    /// File collections.
    pub collections: Vec<Collection>,
    pub theme: crate::theme::Theme,
    /// Hidden built-in toolbar buttons (ids from settings::TOOLBAR).
    pub toolbar_hidden: Vec<String>,
    /// Order of the toolbar buttons: ids of the built-in ones and “c:label” of the custom ones (see
    /// settings::toolbar_items).
    pub toolbar_order: Vec<String>,
    /// Custom command buttons.
    pub custom: Vec<crate::system::CustomCmd>,
    /// The global shortcut Ctrl+Alt+E.
    pub hotkey: bool,
    /// Saved layouts.
    pub layouts: Vec<LayoutSave>,
    /// Reassigned shortcuts: command id (keys::COMMANDS) → key combination.
    pub keys: std::collections::BTreeMap<String, String>,
    /// Open images in the built-in viewer.
    pub image_viewer: bool,
    /// FTP/SFTP address book (without passwords).
    pub ftp_sites: Vec<FtpSite>,
    /// The favorites bar under the toolbar.
    pub fav_bar: bool,
    /// Size of the toolbar buttons: 0 — compact, 1 — normal, 2 — large.
    pub toolbar_size: u8,
    /// Behaviour and start-up (“Settings → Startup and navigation”).
    pub nav: NavPrefs,
    /// The search panel: the last conditions, presets, whether it is open.
    pub find: crate::findpanel::FindState,
    pub find_presets: Vec<(String, crate::findpanel::FindState)>,
    pub find_open: bool,
    /// Height of the search panel and whether it is collapsed.
    pub find_height: f32,
    pub find_collapsed: bool,
    /// The split of the two panes — the share of the first one (side by side / one above the other).
    pub split_h: f32,
    pub split_v: f32,
    /// Manual sorting: folder (lowercase) → order of names.
    pub manual_orders: std::collections::HashMap<String, Vec<String>>,
    /// Format of “This PC” (drive columns, widths, sorting).
    pub drives_fmt: crate::format::FolderFormat,
    /// Library of saved filters.
    pub filters: Vec<crate::filters::Filter>,
    /// Saved synchronization jobs.
    pub sync_tasks: Vec<crate::sync::SyncTask>,
    /// Batch renaming (0.46.7): own sets and the last settings.
    pub rename_presets: Vec<crate::rename::Preset>,
    pub rename_last: Option<crate::rename::Preset>,
    /// The first-run window has already been shown.
    pub welcomed: bool,
    /// Tab groups: saved sets of one pane's tabs.
    pub tab_groups: Vec<TabGroup>,
    /// Second windows (0.29): their tabs and layout — to restore at start-up.
    pub extra_windows: Vec<LayoutSave>,
}

/// A tab group: the tabs of one pane with formats and labels.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct TabGroup {
    pub name: String,
    pub tabs: Vec<String>,
    pub active: usize,
    pub tab_fmts: Vec<crate::format::FolderFormat>,
    pub tab_meta: Vec<TabMeta>,
}

/// Where the place leads: 0 — “This PC”, 1 — the home folder, 2 — the desktop, 3 — an own folder.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct NavPrefs {
    /// The “Home” button (🏠).
    pub home: u8,
    pub home_path: String,
    /// At start-up: 0 — as it was last time, 1 — “This PC”, 2 — the Home button.
    pub startup: u8,
    /// A new tab (Ctrl+T, “+”): 0 — a copy of the current one, 1 — “This PC”, 2 — like “Home”.
    pub new_tab: u8,
    /// Open archives as folders (otherwise — with a Windows program).
    pub archives_as_folders: bool,
    /// The program for archives when they are not opened as folders; empty — the Windows program (0.46).
    pub archive_app: String,
    /// Ask before deleting to the Recycle Bin.
    pub confirm_recycle: bool,
    /// Ask before copying/moving (0.46.31): 0 — no, 1 — only moving, 2 — copying and moving.
    pub confirm_ops: u8,
    /// Animations of opening folders, drives and panes.
    pub animations: bool,
    /// Duration of an animation, ms.
    pub anim_ms: u32,
    /// A double click on a document or text opens the built-in viewer (otherwise — the Windows program). On by
    /// default since 0.44.3; the key in teka.json is new (`view_docs2`), so the old “off” has no effect.
    #[serde(rename = "view_docs2")]
    pub view_docs: bool,
    /// Groups of documents (`docview::DOC_GROUPS`, keys) that are opened with the Windows program, not in Teka
    /// (0.44.8).
    pub doc_windows: Vec<String>,
    /// Groups drawn in the viewer by the preview of another program (Office, PowerToys) when there is one; the rest Teka
    /// draws itself (0.54).
    pub doc_handler: Vec<String>,
    /// Extensions always opened in Teka / always with the Windows program (“md; txt”) — they take precedence over
    /// the groups.
    pub ext_teka: String,
    pub ext_windows: String,
    /// Panes one above the other (otherwise — side by side).
    pub vertical: bool,
    /// Tooltips when hovering over a file.
    pub info_tips: bool,
    /// Count the size of the folder the pointer rests on (0.45).
    pub hover_size: bool,
    /// Checkbox mode: a tick next to every file, a click on it adds to/removes from the selection.
    pub checkboxes: bool,
    /// How to show a label: 0 — colour of the name, 1 — a dot, 2 — colour of the name and a dot.
    pub label_style: u8,
    /// Interface scale (1 — 100 %).
    pub ui_scale: f32,
    /// Interface language (a code from `i18n::LANGS`); empty — by the Windows language.
    pub lang: String,
    /// A slow double click renames.
    pub slow_rename: bool,
    /// A double click on an empty spot of the file list goes up one level.
    #[serde(default)]
    pub empty_dbl_up: bool,
    /// The tree expands the path to the active pane's folder.
    pub tree_follow: bool,
    /// Going to “This PC” collapses the tree.
    pub tree_collapse_pc: bool,
    /// A click on a folder's icon in the tree expands/collapses the branch (instead of moving there).
    #[serde(default)]
    pub tree_icon_expand: bool,
    /// Network drives in the tree are under “Servers”, not under “This PC” (0.47.1).
    #[serde(default)]
    pub tree_net_servers: bool,
    /// Sections of the tree: order, visibility, expanded at start-up (0.46.34); empty — the default.
    #[serde(default)]
    pub tree_layout: Vec<crate::tree::TreeSection>,
    /// A click on an icon in the list (table): expand a folder in place, open a file.
    #[serde(default)]
    pub list_icon_click: bool,
    /// “This PC”: drives expand in place (folders and files as rows under the drive).
    #[serde(default)]
    pub pc_expand: bool,
    /// “This PC”: percentages on the usage bars.
    #[serde(default)]
    pub bar_percent: bool,
    /// Teka's full context menu (otherwise compact: the rest is in “More Teka”).
    pub menu_full: bool,
    /// Keep labels in an NTFS stream of the file itself too (they are not lost when renaming outside Teka).
    pub label_ads: bool,
    /// Copying: what to do when the file already exists (0 — ask, 1 — replace, 2 — skip, 3 — rename the new one, 4 —
    /// replace if newer).
    pub copy_conflict: u8,
    /// Remove the read-only attribute from copies (e.g. from CDs/DVDs).
    pub copy_clear_ro: bool,
    /// Copy big files (from 256 MB) without the Windows cache.
    pub copy_unbuffered: bool,
    /// How many files to copy at once: 0 — depending on the drives, 1 — one by one, 2…8.
    pub copy_threads: u8,
    /// Where to show the copy progress: 0 — a separate window, 1 — the toolbar.
    pub copy_progress: u8,
    /// Show frames through GDI (`present.rs`); takes effect after a restart.
    pub gdi_output: bool,
    /// Commands from other programs: `Teka.exe --state`, `--open`, `--select` (remote.rs).
    pub remote_api: bool,
    /// The read-only MCP server for assistants: `Teka.exe --mcp` (remote.rs).
    pub remote_mcp: bool,
    /// An assistant may also change files (`change.rs`), and whether each change is asked about first.
    pub remote_write: bool,
    pub remote_ask: bool,
    /// Take names from Everything when it is running (quick search).
    pub use_everything: bool,
    /// Our own file index for searching (`findex.rs`): on, the folders (empty — all local drives), refresh at
    /// start-up.
    pub index_on: bool,
    pub index_roots: Vec<String>,
    pub index_refresh: bool,
    /// Check at start-up whether GitHub has a newer version; the version not to remind about.
    pub update_check: bool,
    pub update_skip: String,
    /// A folder without a saved format takes the format of the tab's previous folder (as before), otherwise — the
    /// default one (0.46.7).
    pub fmt_carry: bool,
    /// Automatic settings backup (once a day at start-up and before an update); how many such backups to keep (older
    /// ones go to the Recycle Bin).
    pub backup_auto: bool,
    pub backup_keep: u32,
    /// How often to make the automatic backup, days (0.48.1); 0 — only before an update.
    pub backup_days: u32,
    /// The backup folder (0.44); empty — “Backups” next to the settings.
    pub backup_dir: String,
    /// Count folder sizes only on local drives (not the network, not USB sticks).
    pub sizes_local: bool,
    /// Font size of the file list, % of the normal one.
    pub list_font: u32,
    /// A monospaced font in the file list.
    pub list_mono: bool,
    /// The other columns in the colour of the names, not dimmed.
    pub list_bright: bool,
    /// Own names and colours of labels (empty — the defaults).
    pub label_defs: Vec<(String, [u8; 3])>,
    /// Viewer: background (0 — dark, 1 — black, 2 — white, 3 — checkerboard), on top of all windows, an overlay with
    /// information (F10).
    pub viewer_bg: u8,
    pub viewer_top: bool,
    pub viewer_info: bool,
    /// The window of the viewer keeps its size (in points, as it was left; zeros — never yet) and does not follow the photos.
    pub viewer_fixed: bool,
    pub viewer_size: [f32; 2],
    /// The dark look of documents (Word, Excel, PDF), 0.50.1.
    pub doc_dark: bool,
    /// Power mode: clicks and arrows do not clear the selection (Ctrl+click, Space, Insert select).
    pub power_select: bool,
    /// Drive buttons above the file list.
    pub drive_buttons: bool,
    /// Own folder aliases: “work” → “D:\Work” (in the path bar — “/work”).
    pub aliases: Vec<(String, String)>,
    /// Global filters: patterns separated by “;” that are never shown (e.g. “Thumbs.db; desktop.ini”).
    pub hide_patterns: String,
    /// Background mode: a tray icon, closing the window only hides it.
    pub background: bool,
    /// Start with Windows (in the background).
    pub autostart: bool,
    /// A double click on an empty spot of the desktop shows Teka.
    pub desktop_dbl: bool,
    /// Explorer replacement “except selected folders” (0.42): these folders (with subfolders) open in Explorer.
    pub explorer_except_on: bool,
    pub explorer_except: Vec<String>,
    /// File types: an own program for the double click and own tooltip lines (0.27).
    pub file_types: Vec<crate::filetypes::FileType>,
    /// The tab strip above the list (otherwise — below it, as by default).
    pub tabs_top: bool,
    /// Two-level tab stacks (0.46.30): a stack is one tab in the strip, its tabs are a second row.
    pub tab_stacks: bool,
    /// “✕” on every tab (0.46.34).
    pub tab_close_btn: bool,
    /// “+” right after the last tab (otherwise — at the right edge of the pane; 0.46.34).
    pub tab_plus_near: bool,
    /// Custom columns with expressions (0.28).
    pub custom_cols: Vec<crate::evalcol::CustomCol>,
    /// Custom toolbars and menus (0.29).
    pub user_bars: Vec<crate::userbars::UserBar>,
    /// Open the second windows that were open on exit (0.29).
    pub restore_windows: bool,
    /// Hidden items of the built-in menus (by label, 0.30).
    pub menu_hidden: Vec<String>,
    /// Order of the items in the groups of the built-in menus: group key (the first item by default) → labels
    /// (0.31).
    pub menu_order: std::collections::BTreeMap<String, Vec<String>>,
    /// Items moved to another group of the same menu (0.33): item → group key.
    pub menu_place: std::collections::BTreeMap<String, String>,
    /// Rhai event scripts (0.31): on, at start-up, when entering a folder.
    pub events_on: bool,
    pub ev_start: String,
    pub ev_enter: String,
    /// 0.32 events: a change of the selection (after a pause), the end of a file operation.
    pub ev_select: String,
    pub ev_op: String,
    /// 0.33 events: another tab became active; new files appeared in the shown folder.
    pub ev_tab: String,
    pub ev_new: String,
    /// Teka's items in the context menu (0.32): hidden ones (“kind/name”) and the order by kind (`ctxmenu::KINDS`).
    pub ctx_hidden: Vec<String>,
    pub ctx_order: std::collections::BTreeMap<String, Vec<String>>,
    /// External image decoders (0.31).
    pub ext_decoders: Vec<crate::decoders::ExtDecoder>,
    /// Going through “Add to favorites” or “Frequently visited”: how many times a folder was opened.
    pub visits: std::collections::HashMap<String, u32>,
    /// Cloud storage (0.37): OAuth client IDs (the secret is only for Google).
    pub cloud_gdrive: String,
    pub cloud_gdrive_secret: String,
    pub cloud_onedrive: String,
    pub cloud_dropbox: String,
}

impl Default for NavPrefs {
    fn default() -> Self {
        NavPrefs { home: 0, home_path: String::new(), startup: 0, new_tab: 0, archives_as_folders: true, archive_app: String::new(), confirm_recycle: true, confirm_ops: 0, animations: true, anim_ms: 180, view_docs: true, doc_windows: Vec::new(), doc_handler: ["html", "word", "excel"].map(String::from).to_vec(), ext_teka: String::new(), ext_windows: String::new(), vertical: false, info_tips: true, hover_size: true, checkboxes: false, label_style: 0, ui_scale: 1.0, lang: String::new(), slow_rename: true, empty_dbl_up: false, tree_follow: true, tree_collapse_pc: true, tree_icon_expand: false, tree_net_servers: false, tree_layout: Vec::new(), list_icon_click: false, pc_expand: false, bar_percent: false, menu_full: false, label_ads: true, copy_conflict: 0, copy_clear_ro: false, copy_unbuffered: true, copy_threads: 0, copy_progress: 0, sizes_local: false, list_font: 100, list_mono: false, list_bright: false, label_defs: Vec::new(), viewer_bg: 0, viewer_top: false, viewer_info: false, viewer_fixed: false, viewer_size: [0.0; 2], doc_dark: false, power_select: false, drive_buttons: false, aliases: Vec::new(), hide_patterns: String::new(), background: false, autostart: false, desktop_dbl: false, explorer_except_on: false, explorer_except: Vec::new(), file_types: Vec::new(), tabs_top: false, tab_stacks: false, tab_close_btn: false, tab_plus_near: false, custom_cols: Vec::new(), user_bars: Vec::new(), restore_windows: true, menu_hidden: Vec::new(), menu_order: Default::default(), menu_place: Default::default(), events_on: false, ev_start: String::new(), ev_enter: String::new(), ev_select: String::new(), ev_op: String::new(), ev_tab: String::new(), ev_new: String::new(), ctx_hidden: Vec::new(), ctx_order: Default::default(), ext_decoders: Vec::new(), visits: Default::default(), cloud_gdrive: String::new(), cloud_gdrive_secret: String::new(), cloud_onedrive: String::new(), cloud_dropbox: String::new(), gdi_output: false, remote_api: false, remote_mcp: false, remote_write: false, remote_ask: true, use_everything: true, index_on: false, index_roots: Vec::new(), index_refresh: true, update_check: true, backup_auto: true, backup_keep: 10, backup_days: 1, backup_dir: String::new(), update_skip: String::new(), fmt_carry: true }
    }
}

/// An entry of the FTP/SFTP address book.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct FtpSite {
    pub name: String,
    pub url: String,
}

/// Own label, colour and lock of a tab.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct TabMeta {
    pub label: String,
    /// 0 — no colour, otherwise the number in `tools::LABELS` + 1.
    pub color: u8,
    pub locked: bool,
    /// Number of the tab stack (0.46.30): 0 — not in a stack; tabs with the same number stand together.
    pub stack: u32,
}

/// A layout: the set of tabs of both panes and the visible parts of the window.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct LayoutSave {
    pub name: String,
    pub tabs: [Vec<String>; 2],
    pub active_tab: [usize; 2],
    pub active: usize,
    pub dual: bool,
    pub tree: bool,
    pub viewer: bool,
    /// Own format of every tab (columns, widths, sorting) — in the same order as `tabs`.
    pub tab_fmts: [Vec<crate::format::FolderFormat>; 2],
    pub tab_meta: [Vec<TabMeta>; 2],
}

/// A virtual “folder” with references to files from different places.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Collection {
    pub name: String,
    pub paths: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            tabs: [vec![String::new()], vec![]],
            tab_fmts: Default::default(),
            tab_meta: Default::default(),
            active_tab: [0, 0],
            active: 0,
            dual: true,
            tree: true,
            hidden: false,
            favorites: Vec::new(),
            window: None,
            window_rect: None,
            viewer_monitor: None,
            formats: Default::default(),
            folder_sizes: false,
            viewer: false,
            labels: Default::default(),
            status_marks: Default::default(),
            collections: Vec::new(),
            theme: Default::default(),
            toolbar_hidden: Vec::new(),
            toolbar_order: Vec::new(),
            custom: Vec::new(),
            hotkey: false,
            layouts: Vec::new(),
            keys: Default::default(),
            image_viewer: true,
            ftp_sites: Vec::new(),
            fav_bar: true,
            toolbar_size: 1,
            nav: NavPrefs::default(),
            find: Default::default(),
            find_presets: Vec::new(),
            find_open: false,
            find_height: 290.0,
            split_h: 0.5,
            split_v: 0.5,
            find_collapsed: false,
            manual_orders: Default::default(),
            drives_fmt: crate::format::FolderFormat::drives(),
            filters: Vec::new(),
            sync_tasks: Vec::new(),
            rename_presets: Vec::new(),
            rename_last: None,
            welcomed: false,
            tab_groups: Vec::new(),
            extra_windows: Vec::new(),
        }
    }
}

/// The folder of Teka's settings and data: next to the exe (the portable version and installation into an ordinary
/// folder). If the exe is in a protected folder (Program Files) where the program cannot write —
/// `%APPDATA%\Teka`.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let d = data_dir_for(&exe_dir);
        if d != exe_dir {
            let _ = std::fs::create_dir_all(&d);
        }
        d
    })
    .clone()
}

/// Where the settings of Teka installed in the folder `exe_dir` will be.
pub fn data_dir_for(exe_dir: &std::path::Path) -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(a) if crate::system::protected_dir(exe_dir) => PathBuf::from(a).join("Teka"),
        _ => exe_dir.to_path_buf(),
    }
}

pub fn path() -> PathBuf {
    data_dir().join("teka.json")
}

/// What could not be read from the settings at the start (names of the values; empty — the whole file); the window tells it.
pub static LOST: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

/// Everything that can be read from settings with a fault. One unknown value (a newer Teka, a hand) used to throw away all: tabs,
/// favorites, collections, buttons (until 0.56.2).
fn salvage(s: &str) -> (Config, Vec<String>) {
    use serde_json::Value;
    let whole = |v: &Value| serde_json::from_value::<Config>(v.clone()).is_ok();
    let Ok(Value::Object(from)) = serde_json::from_str::<Value>(s) else { return (Config::default(), Vec::new()) };
    let Ok(mut base) = serde_json::to_value(Config::default()) else { return (Config::default(), Vec::new()) };
    let mut lost = Vec::new();
    for (k, v) in from {
        let was = base.get(&k).cloned();
        base[&k] = v.clone();
        if whole(&base) {
            continue;
        }
        match (v, was) {
            // a group of settings: each of them by itself
            (Value::Object(m), Some(was @ Value::Object(_))) => {
                base[&k] = was;
                for (n, x) in m {
                    let old = base[&k].get(&n).cloned();
                    base[&k][&n] = x;
                    if !whole(&base) {
                        lost.push(format!("{k}.{n}"));
                        match old {
                            Some(o) => base[&k][&n] = o,
                            None => drop(base[&k].as_object_mut().and_then(|o| o.remove(&n))),
                        }
                    }
                }
            }
            // a list: without the items that cannot be read
            (Value::Array(a), _) => {
                let mut good = Vec::new();
                for x in a {
                    good.push(x);
                    base[&k] = Value::Array(good.clone());
                    if !whole(&base) {
                        good.pop();
                    }
                }
                base[&k] = Value::Array(good);
                lost.push(k);
            }
            (_, was) => {
                lost.push(k.clone());
                match was {
                    Some(o) => base[&k] = o,
                    None => drop(base.as_object_mut().and_then(|o| o.remove(&k))),
                }
            }
        }
    }
    match serde_json::from_value(base) {
        Ok(c) => (c, lost),
        Err(_) => (Config::default(), Vec::new()),
    }
}

impl Config {
    pub fn load() -> Self {
        let Ok(s) = std::fs::read_to_string(path()) else { return Self::default() };
        match serde_json::from_str(&s) {
            Ok(c) => c,
            Err(_) => {
                let (mut c, lost) = salvage(&s);
                // somebody has worked with Teka here: no greeting as at the first start
                c.welcomed = true;
                *LOST.lock().unwrap_or_else(|e| e.into_inner()) = Some(lost);
                // do not lose a damaged file: on exit the default settings would be written in its place
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let _ = std::fs::copy(path(), path().with_file_name(format!("teka-broken-{secs}.json")));
                c
            }
        }
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            write_now(s);
        }
    }
    /// Prepare for writing (0.42): `flush_due` writes no more than once a second, and `flush` — at once (the end of
    /// the Windows session). This way tabs survive a reboot without a write on every click.
    pub fn save_later(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        }
    }
}

static PENDING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static LAST_WRITE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Write a file of settings: beside it first, and in its place only when it is whole on the drive. `std::fs::write` empties the old one
/// before it begins, and a power cut in that moment left nothing of the settings (until 0.59).
pub fn write_whole(p: &std::path::Path, s: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // (a link of the user stays a link)
    let p = &std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = p.with_file_name(name);
    let made = std::fs::File::create(&tmp);
    // nothing may be made in the folder, but the file itself may be written
    if made.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
        return std::fs::write(p, s);
    }
    // no room for the new one: the old one stays
    if let Err(e) = made.and_then(|mut f| f.write_all(s).and_then(|_| f.sync_all())) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if std::fs::rename(&tmp, p).is_err() {
        // somebody holds the file without letting it be replaced
        let r = std::fs::write(p, s);
        if r.is_ok() {
            let _ = std::fs::remove_file(&tmp);
        }
        return r;
    }
    Ok(())
}

/// Writes of `teka.json` in their order: the number of the last one that is on the drive.
static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn put(s: &str, number: u64) {
    let mut last = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    if number > *last {
        let _ = write_whole(&path(), s.as_bytes());
        *last = number;
    }
}

fn number() -> u64 {
    ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

fn write_now(s: String) {
    // a fresher state replaces the postponed one
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
    put(&s, number());
    *LAST_WRITE.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
}

/// Write what was postponed if a second has passed since the previous write.
pub fn flush_due() {
    let due = LAST_WRITE.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1));
    if !due {
        return;
    }
    let Some(s) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    *LAST_WRITE.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
    // beside the window: a busy hard disk may take long to say that it is written
    let n = number();
    let copy = std::sync::Arc::new(s);
    let mine = copy.clone();
    if std::thread::Builder::new().name("settings".into()).spawn(move || put(&mine, n)).is_err() {
        put(&copy, n);
    }
}

/// Write what was postponed immediately.
pub fn flush() {
    let s = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(s) = s {
        write_now(s);
    }
    // what is being written now has to be whole before Teka ends
    let last = ASKED.load(std::sync::atomic::Ordering::SeqCst);
    for _ in 0..300 {
        if *WRITTEN.lock().unwrap_or_else(|e| e.into_inner()) >= last {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_whole_or_old() {
        let d = std::env::temp_dir().join(format!("teka-whole-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("teka.json");
        write_whole(&p, b"one").unwrap();
        write_whole(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        // a program that reads it and does not let it be replaced
        let held = std::fs::File::open(&p).unwrap();
        write_whole(&p, b"three").unwrap();
        drop(held);
        assert_eq!((std::fs::read(&p).unwrap(), std::fs::read_dir(&d).unwrap().count()), (b"three".to_vec(), 1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// One value that cannot be read costs only itself; the rest of the settings stays.
    #[test]
    fn faulty_settings_are_saved() {
        let mut c = Config::default();
        c.welcomed = true;
        let mut v = serde_json::to_value(&c).unwrap();
        v["theme"]["kind"] = "Pink".into();
        v["theme"]["accent"] = serde_json::json!([1, 2, 3]);
        v["nav"]["lang"] = "pl".into();
        v["nav"]["ui_scale"] = "large".into();
        v["favorites"] = serde_json::json!(["C:\\A", 5, "C:\\B"]);
        let s = v.to_string();
        assert!(serde_json::from_str::<Config>(&s).is_err());
        let (c, mut lost) = salvage(&s);
        lost.sort();
        assert_eq!(lost, ["favorites", "nav.ui_scale", "theme.kind"]);
        assert_eq!((c.nav.lang.as_str(), c.theme.accent, c.favorites.len()), ("pl", [1, 2, 3], 2));
        // not JSON at all
        assert!(salvage("{\"nav\": {").1.is_empty());
    }
}
