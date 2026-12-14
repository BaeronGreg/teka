# STRUCTURE.en.md — Teka code map

**English** · [Українська](STRUCTURE.md)

> **Read this first before any change.** Find the file/function you need here → open only that fragment
> (search for the function name or read with an offset). Do not read whole large files (`settings.rs` ≈850 lines, `app/menubar.rs` ≈680, `ctxmenu.rs` ≈500).
> After a change — update this file (new functions, moves, recipes). The Ukrainian [STRUCTURE.md](STRUCTURE.md) is the primary version.
> Line counts are approximate — search by name.
> Ukrainian text in the code is the user-visible text and also the translation key (see “Languages” below).

## Frame flow (`app.rs`, `impl eframe::App for App` → `fn ui(root)`)
```
poll_ops (finished queue jobs → log, reload) → poll_inbox → poll_searches (search result tabs) → poll_ftp (finished server listings) → poll_changes → ensure_loaded (folder format + sizes from cache) → request_sizes → apply_sizes
→ thumbs.poll → sync_watches → handle_keys
→ menu_bar → toolbar → tree_panel → viewer_panel → central(pane_ui ×2) → typeahead_hint
→ dialogs → synchronization, duplicates and log windows → external_drop → drag_tooltip
→ apply(each queued Action) → run_script (steps of a custom button script) → unfocus buttons → track_window → (on close) save_config
```
**Rule:** UI functions change nothing directly — they push an `Action` into `cx.actions` / `self.actions`;
everything is executed by `App::apply`. A new action = an `Action` variant + a branch in a handler + a button/menu item/key.
Background work — separate threads (`sizes.rs`, `thumbs.rs`, search, synchronization, duplicates).
**All file operations** (copy, move, delete, attributes, links, splitting) go through **the `jobs.rs` queue**: `App::run_op` or `self.jobs.submit(name, closure)`; the closure returns `Option<Undo>` for the log. Synchronous actions (rename, new folder) are recorded with `self.jobs.record`.

## Files

| File | Lines | What is inside |
|---|---|---|
| `teka/src/main.rs` | ~150 | `main`: window, icon, command-line modes (`--write-ico`, `--background`, `--install`, `--uninstall`, `--win-e-hook`…); module list |
| `teka/src/app/chrome.rs` | ~445 | Window chrome: `toolbar` (buttons, drop-down menus), `fav_bar`, `user_bars`; helpers `img/timg/tbtn/toggle/lbl/fit_count` (`pub(super)`) |
| `teka/src/app/menubar.rs` | ~680 | The menu bar `menu_bar` (menus + “View/Folder/Panes” on the right with toggles and the “Search in …” field) and the built-in menu machinery (`mii/miie/msep/msub/mflush`, hiding, order, moving between groups) |
| `teka/src/copier.rs` | ~400 | Own copy/move engine: `run`, `Progress` (bytes, files, speed, ETA, pause, cancel), `Conflict`/`Answer` (the “File already exists” dialog in `App::replace_dialog`), `unique_name`, `set_prefs` (default conflict answer, clearing read-only) + tests |
| `teka/src/preview.rs` | ~170 | IPreviewHandler: `handler_clsid`, `wanted`, `PreviewHost` (child window, `open/place/show`) + test |
| `teka/src/docview.rs` | ~330 | Non-image files in the viewer: `open` → `DocView` (Host — a Windows handler, Text — text with line numbers / Markdown, Hex), `markdown_ui`, `decode_text`, `viewable` + test |
| `teka/src/imaging.rs` | ~150 | WIC: `decode_file`, `decode_bytes` (from memory), EXIF rotation, downscaling (`max`), `IMAGE_EXT`/`is_image` + test |
| `teka/src/imgview.rs` | ~460 | Photo viewer: a separate window (`show_viewport_immediate`), navigation, zoom, full screen, preloaded neighbors (cache of 5), `ViewOut` (delete, rename, show in folder, open with a program, `Prefs` — background/on top/overlay), Ctrl+1…8, `overlay` (F10), checkerboard in `canvas`, `set_prefs` |
| `teka/src/app.rs` | ~350 | `App`: state, the frame `ui`; the rest of `impl App` is in `app/*.rs` (see “app.rs and app/ — sections”) |
| `teka/src/panel.rs` | ~950 | `Cx` (UI context of a pane), the pane frame: navigation, path, tabs, status bar, This PC (`drives_view`) |
| `teka/src/list.rs` | ~980 | Folder content: the Details table, the Thumbnails grid, the view menu, context menus, click/drag |
| `teka/src/pane.rs` | ~760 | `Loc`, `Row`, `InlineRename`, `Tab`, `Pane`; filter, groups, `wild_match`, folder aliases + tests |
| `teka/src/format.rs` | ~200 | `FolderFormat`, `GroupKey`, `ViewMode`, `Formats` (saved folder formats), `FmtSource` |
| `teka/src/model.rs` | ~600 | `Entry`, reading folders, `SortKey` (columns), sorting, groups (`group_of`), formatting |
| `teka/src/sizes.rs` | ~130 | `DirSizes` — background folder size computation with a cache and cancellation |
| `teka/src/thumbs.rs` | ~105 | `Thumbs` — background thumbnails (LIFO queue, texture cache) |
| `teka/src/viewer.rs` | ~270 | `Viewer` — the preview pane: image, info, properties, **metadata editing** (`meta_editor` → `MetaSave`), text |
| `teka/src/search.rs` | ~740 | File search: `SearchSpec` (several folders, exclusions, diacritics, archives, date/time, refining `within`), `SearchJob` (background thread, result batches, cancellation) + tests |
| `teka/src/findex.rs` | ~700 | The built-in file index (0.38) — see “Added in 0.38” |
| `teka/src/filters.rs` | ~560 | The filter library: `Field`, `Op`, `Cond`, `Node` (AND/OR/NOT groups, `compile`, `describe`, `uses_props`), `Compiled::matches(&Item)`, `parse_size`; editor `editor`/`group_ui`/`cond_ui`; window `FilterWin` → `FilterOut` + test |
| `teka/src/findpanel.rs` | ~710 | The search panel at the bottom: `FindState` (conditions, saved in teka.json, `spec()`), `FindPanel::ui/follow` (linking “Search in” to the active pane), `FindCx`, `FindOut`, `Output`; presets and history + tests |
| `teka/src/columns.rs` | ~300 | Extra columns: `CATS` (menu categories), `PROPS` (Windows properties), `HASHES`, `cat_keys`, `all_keys`, `is_lazy`; `ColLoader` (two background threads: properties in batches and hashes one by one, cache); `hash_file`, CRC32 + tests | Since 0.43: `prop_title(i)` — the property name in the Windows language (`win::prop_display_name`, cached) when Teka's language matches Windows (`i18n::matches_windows`), otherwise `t(…)`.
| `teka/src/copyfilter.rs` | ~240 | Copy/move with a filter: `CopyFilter::collect/ui`, `run` (groups by destination folder → `copier::run`, a shared Undo) + test |
| `teka/src/archive.rs` | ~470 | Archives as folders: ZIP built in; 7z/RAR/TAR/GZ/ISO/CAB… through `7z.exe` (`mod seven`). `is_archive`, `list`, `extract`, `extract_temp`, `create` (.zip or .7z), `inner_of` + tests |
| `teka/src/cloud.rs` | ~1400 | Cloud storage (0.37): `Kind` (GDrive/OneDrive/Dropbox ← `Site.cloud`), HTTP through WinINet (`send` — any address, `api` — with an access token, refresh on 401 and retries on 429/5xx), sign-in `login`/`login_with` (OAuth + PKCE, a listener on `localhost:53682`, `answer`), tokens (`TOKENS` in memory, `store_read/store_write` — the DPAPI file `teka-cloud.dat`), `Ids`/`set_ids`/`ids_of` (client IDs from `NavPrefs`), `fetch_file` (Range into “.part”), `chunks` (uploads in 10 MB pieces); `od_*` (Graph: paths `/root:/path:`), `db_*` (Dropbox: `Dropbox-API-Arg` — `ascii_json`), `g_*` (Drive: path → ID, cache `GIDS`); common `list/download/upload/delete/mkdir/rename`; `TEKA_CLOUD_MOCK` — addresses of a mock server + tests (`mock`) |
| `teka/src/webdav.rs` | ~530 | WebDAV through WinINet (HTTP/HTTPS): `connect` (user/password in `InternetConnectW` — WinINet does Basic/Digest/NTLM sign-in; `utf8_auth` — Basic in UTF-8 for non-ASCII credentials), `Conn::list` (PROPFIND, `parse_multistatus` — tags with any prefixes), `get_file` (Range into “.part”), `put_tree` (MKCOL/PUT, `send_file` — own Content-Length and a retry on ERROR_INTERNET_FORCE_RETRY), `delete`, `mkdir`, `rename` (MOVE), `parse_http_date`, `encode_path` + tests (`live` — with `TEKA_DAV_LOCAL`) |
| `teka/src/sftp.rs` | ~350 | SFTP (crate `ssh2`): `handshake`, `check_host`/`trust` (known_hosts in the data folder), `connect` (agent → password), `list`, `download`, `upload`, `delete`, `mkdir`, `rename` + tests |
| `teka/src/ftp.rs` | ~470 | FTP through WinINet and the dispatcher for the other server types (`Site.sftp/dav/cloud`): `parse` addresses, `list`, `download`, `upload`, `delete`, `mkdir`, `rename`, passwords (memory + Credential Manager) + tests (`live` — by hand with `--ignored`) |
| `teka/src/keys.rs` | ~150 | Remappable keys: `COMMANDS` (id, label, default), `combo`, `normalize`, `table`, `binding`, `display` + test |
| `teka/src/script.rs` | ~150 | Custom button scripts (“@go”, “@copyto”…): `Step`, `parse`, `is_script` + test |
| `teka/src/theme.rs` | ~167 | Themes: `Theme`, `ThemeKind`, `ACCENTS`, the palette `Pal` (**`pal()` — all interface colors**), `apply` |
| `teka/src/settings.rs` | ~850 | The Settings window: `TOOLBAR` (button ids), `Settings`, `SettingsWin` (`ui` — pages 0–5), `SettingsOut` (+ `Export`, `Import`), `CATS` (group, page, words, number); pages 6–16 — `more_pages`; `reset_page`, `Settings::defaults`, `export_backup/import_backup/backup_dir` + tests | Backups (0.43): `BACKUP_DIR` = “Backups” (a fixed name; `backup_dir` renames the old folder), `export_named`, `export_to` (+ `SettingsOut::ExportAs`), `auto_backup(keep, force)` — at startup (`init.rs`, once per 20 h) and before an update (`app/update.rs`); extra automatic copies go to `win::recycle_quiet`.
| `teka/src/settings/basic.rs` | ~170 | `keys_page` (**Keys**, capturing a combination), `nav_page` (Launching and navigation), `backup_page` (17 — reset and backup) |
| `teka/src/libarc.rs` | ~430 | RAR/7z/TAR/CAB via `archiveint.dll` (Windows' libarchive): `supports`, `items`, `read`, `extract` — in a separate process, `--arc` (`serve`) |
| `teka/src/rarlist.rs` | ~340 | Lists RAR 4/5 from headers only (no unpacking of solid archives); other formats — `libarc.rs` |
| `teka/src/settings/look.rs` | ~210 | Look of the settings pages: cards (`head`/`begin`/`end`), `check`, `radio`, `note`, `nav_row`; `record` collects labels for the search. Add new options through them so that the search finds them; a new page goes to `CATS` and `GUIDE*.md` |
| `teka/src/settings/extra.rs` | ~375 | `extra_pages` — pages 18–26: aliases, file types, custom columns, custom toolbars, **events**, context menu, external decoders, cloud storage, file index |
| `teka/src/evalcol.rs` | ~840 | Custom columns (0.28): `CustomCol`, lexer/parser (`lex`, `P` — operator precedence), `Val`, `VARS`, `FUNCS`, `ev/bin/call`; the column set `set_cols/ids/title/right/value/col_val`, `sample`, `EXAMPLES`, `help` + tests |
| `teka/src/app/wins.rs` | ~250 | Several windows (0.28): `WinState`, `swap_win`, the `all_panes!` macro, `main_state`, `new_window`, `close_window`, `secondary_windows` (`show_viewport_immediate`) |
| `teka/src/rhaiscript.rs` | ~220 | Rhai scripts (0.30): `is_rhai`, `source`, `Snapshot`, `run` → (`script::Step` steps, print lines), `HELP` + test |
| `teka/src/decoders.rs` | ~440 | Own decoders (0.30): `handles`, `decode`, `psd`, `tga`, `downscale`; external decoders + tests |
| `teka/src/userbars.rs` | ~100 | Custom toolbars and menus (0.29): `UserBar` (name, place, visibility, items “cmd:”/“c:”/“m:”/“sep”), `PLACES`, `label`, `tip`, `presets` + test |
| `teka/src/filetypes.rs` | ~130 | File types (0.27): `FileType` (name, extensions, program, arguments, tooltip), `ext_list/matches`, `for_open`, `tip_for`, `expand_tip`, `open_with` + test |
| `teka/src/background.rs` | ~500 | Background mode (0.26): `Tray` (tray icon, menu, `TaskbarCreated`), `quitting`/`show_main`, autostart (`set_autostart`, `autostart_enabled`, the Run key), `DesktopHook` (WH_MOUSE_LL, `is_double`, `desktop_hit`/`DesktopHit`, `check_desktop` — LVM_GETSELECTEDCOUNT), `Welcome` (first-run window), `WinEHook` (0.42) + tests |
| `teka/src/system.rs` | ~600 | Single instance (named pipe), `main_window`, `bring_to_front`, `Hotkey` (Ctrl+Alt+E), Explorer replacement (HKCU), administrator, `restart`, `CustomCmd` + `expand_args`/`run_custom` + tests |
| `teka/src/ctxmenu.rs` | ~500 | Teka's right-click items: `MI` (item/separator/submenu/icon), `MenuTarget`, builders for the selection, background, drive, tree, View; item customization (0.32): `KINDS`, `customize`, `catalog` |
| `teka/src/shellmenu.rs` | ~350 | The real Windows menu (IContextMenu/2/3 through crate `windows`): for files and the folder background; intercepting Delete/Rename; warming up (`warm_up/warm_ui/warm_types`) |
| `teka/src/shellwin.rs` | ~600 | “Show in folder” (0.42): Teka's folders registered in IShellWindows — see “Added in 0.38” (0.42 notes) |
| `teka/src/i18n.rs` | ~250 | Interface languages (0.42): `LANGS`, `t`, `tr!`, `fmt`, `plural_word`, `system_lang`, `decimal_comma` + tests |
| `teka/src/propwin.rs` | ~600 | Teka's Properties window (0.41) |
| `teka/src/backups.rs` | ~400 | Settings backups by groups, restore, reset, portable copy (0.44) + tests |
| `teka/src/backupwin.rs` | ~450 | The Settings backups window (0.44) |
| `teka/src/textmenu.rs` | ~280 | Text field context menu (0.44.1) |
| `teka/src/install.rs` | ~600 | Installer and uninstaller (0.40) |
| `teka/src/update.rs` | ~300 | Updates from GitHub Releases (0.39) |
| `teka/src/menuicons.rs` | ~500 | Lucide icons for menus, buttons, tabs (0.37.2–0.38) |
| `teka/src/jobs.rs` | ~330 | The operation queue (one background thread), the log, `Undo` (Recycle, MoveBack, Rename, Attrs, Meta), the Log tab of the bottom panel (`body`), CSV (`teka-journal.csv`), `copy_job`/`move_job` + test |
| `teka/src/tools.rs` | ~537 | Labels (`LABELS`), status icons, the attributes and dates dialog, links (shortcut/hard/symbolic/junction), splitting/joining, type summary, CSV/TSV export + test |
| `teka/src/sync.rs` | ~640 | Folder synchronization: `compare` (background), modes, per-row actions, `plan`/`execute`, the `SyncWin` window + test |
| `teka/src/dupes.rs` | ~536 | Duplicate finder: `scan` (size → hash of the first 64 KB → hash of the whole file, or name), the `DupWin` window with auto-marking and deleting to the Recycle Bin; `Opts.archives` (files in archives, `md5_any`), the MD5 cache between launches (`with_cache/save_cache`, `teka-md5.cache`) + tests |
| `teka/src/rename.rs` | ~355 | `BatchRename` — batch rename (UI + computation + `execute`) + test |
| `teka/src/tree.rs` | ~450 | The folder tree on the left |
| `teka/src/icons.rs` | ~260 | Cache of small system icons, the program icon, ICO; `special_dir`, `shown_name` |
| `teka/src/win/` | ~2300 | All Win32/Shell calls, by topic (since 2026-12-14, after 0.46.11): `mod.rs` (shared: `wide`, `init`, tests), `drives.rs` (drives, network drives, slow paths), `icons.rs` (shell names/types/icons, cloud folders, mojibake), `shell.rs` (name sorting, environment, known folders, launching/opening, terminal), `fileops.rs` (Recycle Bin, copying, clipboard), `misc.rs` (keys and time, attributes and links, credentials, dark menus, `cloak`, size on disk, `Hasher`), `media.rs` (COM, thumbnails, code pages), `dialogs.rs` (Save/Open), `props.rs` (IPropertyStore), `openwith.rs` (Open with ▸). Everything is re-exported (`pub use`), so calls stay `win::name` |
| `teka/src/config.rs` | ~400 | `Config` ↔ `teka.json` (`data_dir`: next to the exe or `%APPDATA%\Teka`), `NavPrefs` (behavior options), deferred saving |
| `teka/rust-toolchain.toml` | — | the MSVC toolchain for Teka (needs VS Build Tools) |
| `build.ps1` | — | release build, ICO, embedding resources, a copy of `Teka.exe` |

## app.rs and app/ — sections (since 0.31 `impl App` is spread over files)

All `app/*.rs` files are `use super::*; impl App { … }`: the fields of `App` and private methods are accessible everywhere, methods called from other files are `pub(super)`. Put a new method into the file of its topic.

| File | What is there |
|---|---|
| `app.rs` (~350) | The `app/` module list, colors (`accent()`, `dim()`, `hidden()`, `BAR_BLUE/RED`), **`struct App` and its fields** (the state map); `status`, `visible_panes`, `tab`, `tab_mut`, `cur_dir`, `sel`, `items`; `impl eframe::App` → `ui` (per-frame polling → `window_body`) |
| `app/action.rs` (~265) | `enum Action` (**all actions**), `enum Dialog`, `ConvForm`, `SelCond`, `DragFiles` (re-exported with `pub use action::*`) |
| `app/init.rs` (~300) | `App::new` (**startup: settings → fields**), `apply_background`, `finish_welcome`, `save_config` (**fields → teka.json**), `autosave_tabs` |
| `app/helpers.rs` (~180) | `request_sizes`, `apply_sizes`, `change_fmt` (**any change of sorting/columns/groups/view**), `rename_one`, `select_pattern`, `sync_watches`, `sync_linked` |
| `app/util.rs` (~280) | Small things (pub, re-exported): `uv`, `icon`, `nav_btn`, `mi`, `check`, `frequent`, `home_loc`, `spring_hover/spring_key`; `pub(super)`: `HOTKEYS` (**help text**), `set_wallpaper`, `setup_style`, `format_ui`, `tab_fmts`, `tab_meta` |
| `app/apply.rs` (~30) | `apply` — the dispatcher: passes the action to the topic handlers in turn (each returns `Some(action)` if it is not its own) |
| `app/act_nav.rs` (~420) | `act_nav` — navigation and tabs: going places, opening, history, tabs and tab groups, favorites, linked panes |
| `app/act_view.rs` (~210) | `act_view` — view: sorting, columns, groups, folder formats, display modes, panes, menus, layouts, windows |
| `app/act_files.rs` (~435) | `act_files` — files and selection: clipboard, copying, deleting, renaming, labels, archives, **`ContextMenu`** |
| `app/act_tools.rs` (~320) | `act_tools` — tools and system: search, synchronization, duplicates, collections, settings, custom buttons, servers, terminal, exit |
| `app/load.rs` (~400) | `poll_inbox` (paths from other launches), `open_external`, `poll_ops` (queue → log), `apply_labels`, `label_rules`, `coll_names`, `collection_entries`, `target_dir`, `poll_changes`, `ensure_loaded` (**choosing the folder format**), `poll_ftp`, `poll_searches` (**starting/cancelling searches, results into tabs**), `poll_columns` |
| `app/find.rs` (~200) | `find_panel` (the bottom panel: search, log, synchronization), `find_results`, `search_roots` |
| `app/input.rs` (~320) | `handle_keys`, `key` (first custom buttons and `keys::table` → `command(id)`; then arrows, Enter, Del, Tab, Esc, Shift+F10), `other_dir_quoted`, `command` (**command id → Action**, shared by keys, toolbars and scripts), `is_grid`, `grid_step`, `move_cursor`, `toggle_cursor`, `open_cursor`, `typeahead` |
| `app/scripting.rs` (~305) | `run_script` (`script::Step` steps, expanding `@foreach`), `script_subst`, `run_rhai`, `run_rhai_with` (a snapshot for Rhai), `script_entry`, `script_cond` |
| `app/events.rs` (~185) | Rhai events: `fire_events` (startup, entering a folder — 0.31; finished operations from `ev_ops` — 0.32), `select_event` (selection, 0.4 s pause), `tab_event`, `new_files_event` (0.33), `ev_guard` (5 firings / 2 s), `run_rhai_event` |
| `app/ops.rs` (~380) | `sync_out`, `run_op` (servers, archives, the `jobs` queue), `submit_dialog` (confirming all `Dialog`s), `reload_all`, `select_new` |
| `app/dialogs.rs` (~650) | `replace_dialog` (“file exists”), `dialogs` (rename, new folder, batch rename, selection pattern, server connection, help…), `confirm_dialog` |
| `app/frame.rs` (~460) | `tree_panel`, `pane_anim`, `central`, `panes` (the split), `viewer_panel`, `typeahead_hint`, `external_drop`, `drag_tooltip`, `window_body` (**the window body per frame**), `tool_windows`, `track_window`, `press_fx` |
| `app/update.rs` | The update window `update_ui` |
| `app/wins.rs` (~250) | Several windows (`WinState`, `swap_win`, `all_panes!`) |

## panel.rs
`Cx` (UI context: icons, thumbs, sizes, drives, actions, active, dual, hover, text_focus, rects…) · `pane_ui` · `nav_bar` (←→↑⟳, home, pane buttons) ·
`path_bar` (breadcrumbs / path input with everything selected) · `crumbs` · `crumb_menu` · `tabs_bar` · `status_line` · `drives_view` (This PC).

## list.rs
`Ev` (frame events) · `row_view_index` · `cursor_row` · `list_view(…, dir, search)` (choosing Details/Thumbnails; `search` — a results tab: no dropping of files, its own background menu) ·
`details` (TableBuilder, groups, inline rename, column widths) · `select_stem` · `header_cell` (click — sort, right-click — the header menu, edge — width) ·
`cell` (**the content of a column by SortKey**) · `header_menu` / `columns_menus` ·
`thumbs_grid` (a manual grid, Ctrl+wheel) · `item_events` · `finish` (selection/opening/dragging, background menu) ·
`click_select` · `file_tools_menu` (egui submenu for the main Tools menu). Right-click only pushes `Action::ContextMenu`.

## Other modules
- **pane.rs**: `Loc{ThisPc, Dir, Search(Box<SearchSpec>, id), Collection(name), Archive(file, inner), Ftp(server, path)}` + `is_search/is_virtual/full/title`; `Tab.expanded` + `load_expanded`, `toggle_expand` (tree-like order in `refilter`); `SearchInfo` (search state for the status bar); `search_format` (columns for results); `Row{Group, Item}`; `InlineRename`; `Tab` (fields: `entries`, `view` — visible indices, `rows` — for drawing, `collapsed`, `selected`, `cursor`, `anchor`, `filter`, `fmt`/`fmt_src`/`sticky`/`fmt_pending`, `rename`, `grid_cols`) + `navigate/go_back/go_fwd/go_up/load/resort/refilter/toggle_group/view_paths/selection/cursor_entry`; `wild_match`.
- **format.rs**: `FolderFormat{sort, asc, cols, group, view, thumb, widths…}` + `toggle_col`, `move_col`, `width_of/set_width`, `name_width`; `Formats{default, saved}` + `lookup/save/update/remove`; `FmtSource{Tab, Folder, Inherited}`; `key_of`.
- **model.rs**: `Entry` (+`created`, `dir_size`, `size_val()`, `extra`, `status`); `TypeNames`; `list_dir`; `list_subdirs`; `SortKey` (`ALL`, `title`, `width`, `default_asc`); `sort_entries`; `attrs_str`; `group_of`; `civil`; `fmt_size`; `fmt_time`; `plural`; `io_err`.
- **sizes.rs**: `DirSizes::new/get/take_changed/set_wanted/is_wanted/invalidate/clear_under`; `worker`; `dir_size` (does not follow junctions).
- **thumbs.rs**: `Thumbs::new/poll/get(path, px, mtime)`; `mtime_key`; `worker` (COM STA).
- **viewer.rs**: `Viewer::ui`; `TEXT_EXT`; `load_text` (BOM UTF-16/UTF-8, otherwise ANSI through `win::decode_ansi`); `group_digits`.
- **search.rs**: `Kind`; `SearchSpec` (+`title`, `roots`, `Default`); `strip_diacritics`; `TextRule`/`Fold` (patterns, words, whole match, regex); `Matcher` (`name_ok`, `date_ok` with date/time of day, `excluded`); `run` (breadth-first walk of several folders, exclusions, archives through `search_archive`, a counter of folders without access); `run_within` (refining); `run_index` (the built-in index); `accept`/`accept_virtual`/`kind_ok`/`size_ok`; `es_exe`, `es_query_in`, `run_everything` (one folder at a time); `file_contains` (UTF-8/UTF-16/ANSI or “treat as UTF-8”, regex); tests.
- **findpanel.rs**: `FindState` (all panel fields, `Default` with the `DEFAULT_EXCLUDE` exclusions, `reset_conditions`, `spec`, `remember`); `FindPanel::new/follow/relink/ui` (header: presets, reset, state, ✕; `conditions` — the left part; `where_ui` — the right part); in `App`: the fields `find`, `find_open`, `coll_jobs`; `find_panel`, `find_results` (where to output: replace the tab / the other pane / a new tab / a collection through `coll_jobs` in `poll_searches`).
- **copyfilter.rs**: `CopyFilter` (pattern, except, size in KB, days, move, structure); `collect` (walking the selection → file/folder pairs); `run`; in `App`: `Action::StartCopyFilter`, `Dialog::CopyFilter` (executed in the `jobs` queue).
- **archive.rs**: virtual paths of archive items — `<archive>\<inner path>`; `App::run_op` recognizes them (an ancestor is an archive file) and does `extract` instead of copying. `mod seven`: `exe()` (PATH, including the NanaZip alias, or Program Files), `items` (`7z l -slt -sccUTF-8`, `parse_list`), `extract` (into a temporary `.teka-7z-*` inside the destination, then `move_merge`), `create` (`7z a`). Password — an empty `-p`, so that 7z does not wait for input. `virtual_parts` — paths inside archives for thumbnails and the viewer.
- **ftp.rs**: virtual paths of items — `ftp://user@host:port/path/name` (a PathBuf with “/”, use only `ftp::join`/`ftp::split`); `Loc::Ftp(base, path)`; listing — in a thread from `App::ensure_loaded` (`tab.error = ftp::LOADING` while it runs), the result — `poll_ftp`. The password is never written to `teka.json`: `remember_password` (memory, optionally `win::cred_write` “Teka:<base>”), `password` (memory → anonymous → `win::cred_read`). A sign-in error → `NEED_PASSWORD`. Resuming — “.part” files (`part_path`, `resume_offset`, `finish_part`).
- **keys.rs / script.rs**: command ids from `keys::COMMANDS` are shared by keys and scripts; the action comes from `App::command`. A script is the “Program” text of a custom button that starts with “@”, one command per line; `App::run_script` waits after a navigation step until the folder has loaded.
- **theme.rs / settings.rs / system.rs**: see the file table. Take colors from `crate::theme::pal()` (and `app::accent()/dim()/hidden()`), do not hard-code `Color32::from_rgb`.
- **ctxmenu.rs**: `MI{Item, Sep, Sub, Color, Icon}` + `item`; `MenuTarget{Selection, Background, VirtualBg, Drive, Tree}`; `view_items`, `selection_items`, `background_items`, `drive_items`, `tree_items` (**all of Teka's right-click items**), `compact` (the “More Teka ▸” submenu).
- **shellmenu.rs**: `Picked{Nothing, Invoked, Delete, Rename, Teka(Action)}`; `show(files, background, extended, intercept, extra)` — **one combined native menu**: Windows items (IDs 1..0x7FFF) + a separator + Teka's items (`append`, IDs from `TEKA_ID` 0x8000); the modal Windows loop; `context_menu` (SHParseDisplayName → SHBindToParent → IShellFolder::GetUIObjectOf, or SHBindToObject → CreateViewObject for the background); `subclass_proc` (for the time of the menu forwards WM_INITMENUPOPUP/DRAWITEM/MEASUREITEM/MENUCHAR to HandleMenuMsg2 — without it “Send to” and “New” are empty); `InvokeEx` (own copy of CMINVOKECOMMANDINFOEX).
- **jobs.rs**: `Undo` (+`run`); `JobState`; `Jobs::new/submit/submit_d/record/poll/busy/running_title/last_undoable/undo/body`; `JournalEntry`; `JobsOut`; `copy_job`, `move_job` (they compute the undo); test.
- **tools.rs**: `LABELS`, `labels()`, `label_color/name/key`; `STATUSES`, `status_icon`; `AttrDlg` → `AttrPlan` → `apply_attrs` (returns `Undo::Attrs`); `parse_time`; `LinkKind` + `make_links`; `SplitDlg`, `split_file`, `join_parts`, `join_files`; `type_summary`, `summary_ui`; `export_rows`, `write_csv`, `to_tsv`; label streams `write_label_stream/read_label_stream`; `DlgOut`; test.
- **sync.rs**: `Mode{Update, Mirror, TwoWay}`; `DiffKind`; `SyncAction`; `Meta`; `Item` (+`valid_actions`); `default_action(kind, mode)` (**mode rules**); `Opts`; `list`, `newer` (2 s tolerance), `same_content` (byte by byte); `compare`; `Plan` + `plan` + `execute`; `SyncWin::new/ui/table/run/poll/summary/panel`; `SyncOut{Close, Done, Dock}`; test.
- **dupes.rs**: `Method{Content, Name, NameSize}`; `Opts`; `DupFile`; `Group` (+`wasted`); `hash_file`; `md5_cached`; `regroup`; `scan`; `DupWin::new/start/poll/ui/table/auto_mark/marked`; `Keep`; `DupOut{Close, Reveal, Deleted}`; test.
- **rename.rs**: `BatchRename::new/compute/plan/ui`; `CaseMode`; `Outcome`; `apply_case`; `execute` (two stages through temporary names; returns a list for undo).
- **tree.rs**: `Tree{cache, synced, reveal, expand_next…}` + `clear/invalidate/ui/node/focus`; `TreeCx`; `section`; `item`. Following the panel: `reveal` is kept up to 4 s (`reveal_until`), a hidden folder on the panel path is added to `subs` (`on_path`), paths are compared lowercased (`lc`); scrolling goes through `scroll_req`, done by the vertical `ScrollArea` in `app/frame.rs` (`scroll_to_me` from a node does nothing — the inner horizontal area takes the target).
- **icons.rs**: `Icons::for_entry/for_entry_sized/for_dir/folder/real/stock/clear_per_file`; `special_dir`, `shown_name`; `PER_FILE`; `app_icon`, `write_ico`.
- **win/** (see the table above — one file per topic): `init`; drives (`DriveKind`, `DriveInfo`, `drives`, `seek_penalty`); shell (`display_name`, `type_name`, `icon_rgba`); `cmp_logical`, `expand_env`, `folders::*`, `known_folder`, `open`, `open_with`, `properties`, `open_terminal`, `open_recycle_bin`; `FileOp` + `file_op`; clipboard (`clipboard_*`); `key_down`; time (`local_parts`, `local_time_string`, `local_day`); `copy_pairs`, `set_attrs`, `set_times` (also for folders), `local_to_system`, `create_shortcut` (IShellLinkW/IPersistFile), `hard_link`, `symlink`, `junction` (`mklink /J`), `save_file_dialog` (GetSaveFileNameW), `file_properties` (IPropertyStore → localized names and values), `META_FIELDS`, `read_meta`, `write_meta` (GPS_READWRITE, SetValue/Commit), `stars_of`, `cred_read`/`cred_write` (Credential Manager), `confirm` (Yes/No MessageBox), `run_verb`, `com_init`, `thumbnail` (IShellItemImageFactory), `hbitmap_rgba`, `decode_ansi`, `set_dark_menus`, `set_dark_titlebar`, `cloak`; `mod tests`. Since 0.43: `prop_display_name`, `open_file_dialog`, `recycle_quiet`; file dialogs are owned by `GetActiveWindow()`.
- **config.rs**: `Config{tabs, tab_fmts, tab_meta, active_tab, active, dual, tree, hidden, favorites, window, formats, folder_sizes, viewer, labels, collections, theme, toolbar_hidden, custom, hotkey, layouts, keys, nav…}`; `NavPrefs`; `LayoutSave`; `Collection{name, paths}`; `data_dir`, `save_later/flush_due/flush`.

## Recipes: “where to change”

| I want… | Where |
|---|---|
| New interface text | In Ukrainian in the code: as is in the helpers, elsewhere — `crate::i18n::t("…")` or `crate::tr!("… {}", x)` instead of `format!`; the translation — a `uk:`/`en:` pair in `teka/assets/lang/en.txt` and the same in the other language files (the tests `english_is_complete` and `languages_match_english` will remind you) |
| Column widths in Details / This PC | All columns are `Column::exact`; Name — `FolderFormat::name_width` (saved, or the remaining space); dragging an edge (`resize` in `list.rs`/`panel.rs`) first stores the current width of Name, then changes only its own column |
| A folder name on screen (localized) | `icons::shown_name(path, attributes, name)` — for folders with desktop.ini `win::display_name`, cached; `Entry.name` stays the real name (renaming, sorting, filters) |
| A new language | `teka/assets/lang/<code>.txt` (a copy of `en.txt` with the language code) + a line in `i18n::LANGS` + the Windows language ID in `system_lang`; plural forms — a branch in `plural_form`; comma or point — `decimal_comma`. The `languages_match_english` test compares lines and placeholders |
| A new command | `Action` → a branch in the topic handler (`app/act_*.rs`; an action without a branch is caught by a `debug_assert` in `apply`) → `menu_bar` / `toolbar` / `ctxmenu.rs`; a key — a line in `keys::COMMANDS` + a branch in `App::command` (then it is also available in scripts as “@id”) |
| A new archive format | an extension in `archive::SEVEN_EXT` (anything 7z can do) |
| A new script command | a `script::Step` variant + `parse` + a branch in `App::run_script` |
| A new metadata field | a line in `win::META_FIELDS` (format GUID, pid, type) — the editor in viewer.rs picks it up by itself |
| A new filter condition | `filters.rs`: a field in `Field`/`FIELDS`, operations in `ops_for`, parsing in `compile_cond`, the check in `leaf`, the input field in `cond_ui` |
| A new column | simple — a `SortKey` variant (model.rs: `title`, `width`, `sort_entries`) + `cell` (list.rs) + `columns::cat_keys`; a Windows property — only a line in `columns::PROPS` (at the end!); a field in `Entry` if needed (fill it in `list_dir`) |
| A new grouping | `GroupKey` (+ `ALL`) → `model::group_of` |
| A new view mode | `format::ViewMode` + drawing in `list::thumbs_grid` (the `mode` branch) + a menu item + `keys::COMMANDS` |
| Something in the folder format | a `FolderFormat` field (`#[serde(default)]`) → change it only through `App::change_fmt` |
| A new pane type | a `Loc` variant (`pane.rs`: `title/parent/full/to_config`) → branches in `panel::pane_ui`, `path_bar`, `crumb_menu`, `tabs_bar`, `status_line` → `Tab::load`; example — `Loc::Search` |
| A new virtual pane type | like `Loc::Collection`: a `Loc` variant + `is_virtual` + branches (the compiler shows every `match`) + filling in `App::ensure_loaded` |
| A new tool window (like synchronization/duplicates) | a module with `XxxWin::ui(ctx) -> Option<XxxOut>` + an `Option<XxxWin>` field in `App` + handling in `tool_windows` + a block in `handle_keys` and unfocusing |
| A right-click item | `ctxmenu.rs` (the matching `*_items`); right-click in list.rs/panel.rs/tree.rs only pushes `Action::ContextMenu(pane, MenuTarget)`; handling — the `ContextMenu` branch in `app/act_files.rs` (after building — `ctxmenu::customize`). A new item appears on the settings page by itself (`catalog`) if it exists in at least one sample selection |
| A color / a new theme | `theme.rs` (`Pal` + `palette`), use — `crate::theme::pal().field` |
| A main menu item / toolbar button | menu — `app/menubar.rs` (`mii` — an item with an icon), buttons — `app/chrome.rs` (`tbtn`); a button id — in `settings::TOOLBAR`, a branch in `match id.as_str()` in `toolbar`; order — `settings::toolbar_items`; an icon — a line in `menuicons::MAP` |
| A new setting in the Settings window | a `config::NavPrefs` field (+ `Default`) → a page in `settings.rs`/`settings/*.rs` → use through `self.nav`; save — `App::new` and `save_config` (`app/init.rs`) |
| A command-line argument | `main.rs` (before `win::init`), paths → `App::new(…, startup)` → `poll_inbox` |
| A new file operation | a function `… -> Result<Option<Undo>, String>` (tools.rs) → `self.jobs.submit(name, move || …)`; a new kind of undo — an `Undo` variant + a branch in `Undo::run` |
| An animation | `App::pane_anim` (progress per pane) → `Cx.anim` → `panel::pane_ui` (shift/opacity), `drives_view` (bars) |
| An image format for the viewer | `imaging::IMAGE_EXT` (WIC decodes — needs a Windows codec) or `decoders.rs` |
| An item in the main Tools menu | `list::file_tools_menu` (egui) — and the same item in `ctxmenu::selection_items` |
| A new synchronization rule | `sync::default_action` (modes), `compare` (how a difference is detected) |
| A new search condition | a `SearchSpec` field → `Matcher`/`accept` (search.rs) → a field in `FindState` + `spec()` + `conditions`/`where_ui` (findpanel.rs) |
| A column header menu item | `header_menu` / `columns_menus` (list.rs); the same for the native menu — `ctxmenu::view_items` |
| The content of the preview pane | `viewer.rs` (`Viewer::ui`) |
| A new Win32 call | a function in the matching `win/` file (private helpers — `pub(super)`, so other `win/` files see them); the `windows-sys` feature → `teka/Cargo.toml` |
| A COM interface | crate `windows` (the module feature in `teka/Cargo.toml`), examples — `win::thumbnail`, `win::file_properties`, `shellmenu.rs`, `shellwin.rs` |
| A long operation | a background thread as in `sizes.rs` / `thumbs.rs` / `run_op` |
| A setting that is saved | `config.rs` + `App::new` + `save_config` |
| A color/font | `theme.rs`, `setup_style` |

## Building and checking
- `build.ps1` — a release build into `Teka.exe` (restarts a running copy).
- Tests: in `teka\` — `cargo test` (with the same environment as `build.ps1`). Network checks of FTP/SFTP/WebDAV/cloud — ignored tests with local test servers: `TEKA_FTP_LOCAL=…`, `TEKA_SFTP_LOCAL=…`, `TEKA_DAV_LOCAL=…`, `TEKA_CLOUD_MOCK=…` and `cargo test <module> -- --include-ignored`.
- Tests that depend on Windows files must skip that part if the file is missing (CI runs on Windows Server); new tests must not depend on the drives or settings of a particular PC.
- Manual checks with screenshots: **capture only the Teka window rectangle**, never the whole screen. The main window has the class `Window Class` (when a Windows menu is open, `MainWindowHandle` points to the menu window `#32768`).
- Simulated keys: with a non-Latin keyboard layout SendKeys sends Latin letters without a physical key — use `keybd_event` with VK codes for Ctrl+letter.

### Added in 0.24
- `pane.rs`: `CmpSel`, `compare_select` (comparing panes), `builtin_aliases`, `resolve_alias` + tests `cmp_tests`.
- `Action::CompareSelect/SelectEmptyDirs/TogglePower/ToggleDriveButtons/ToggleLink`; `App::toggle_cursor` (Space/Insert), `App::sync_linked` (fields `linked`, `link_prev`); aliases — at the beginning of `Action::GoPath`.
- `panel.rs`: `drive_bar` (drive buttons), `Cx.power/drive_buttons`.
- Settings: page 18 “Folder aliases” (`NavPrefs::aliases`); `power_select`, `drive_buttons` — on the Display page.

### Added in 0.25
- `tools.rs`: `STATUSES`; `model.rs`: `Entry.status`, `SortKey::Status`; `config.rs`: `Config.status_marks`; `Action::SetStatus`, `apply_labels(…, marks, …)`; menus — `list::file_tools_menu`, `ctxmenu::status_items`; filters — `Field::Status`, `Test::Status`, `Item.status`; search — `SearchSpec.statuses`.
- `jobs.rs`: `JournalEntry` (date, time, duration, details, `csv()`), `submit_d`, `detail`, `set_log/log_path/append_csv`, `Jobs::body` (the log tab) instead of a window; `JobsOut::Status`.
- `findpanel.rs`: `FindPanel.tab`, `FindCx.tabs` — the tabs of the bottom panel; `find_panel` draws the log (`jobs.body`) and synchronization (`SyncWin::panel`); `App::sync_out`.
- `sync.rs`: `SyncWin.docked/table_h`, `body`, `panel`, `SyncOut::Dock`.
- `imaging.rs`: `transform_crop`, `save_fmt`, `save_rgba`; `win.rs`: `clipboard_set_image` (CF_DIB).
- `imgview.rs`: selection (`sel`, `sel_drag`, `sel_mode`, `sel_px`), `rendered`, `copy`, `crop_save`, `note`; hex — `hex`, `load_doc`, `toggle_hex`.
- `docview.rs`: `DocView::Hex`, `HexSrc`, `hex`, `hex_line`, `hex_read` (64 KB pieces); binary files without a handler → hex.

### Added in 0.26
- `background.rs` — see the file table. `App` fields `tray`, `desk`, `started_bg`, `hide_frames`, `welcome`; `apply_background` (tray/hook/autostart by `NavPrefs`), `finish_welcome`; at the end of `ui` — `take_shown` → `Visible(true)`, closing with `tray` → `CancelClose` + `Visible(false)`.
- `config.rs`: `NavPrefs.background/autostart/desktop_dbl`, `Config.welcomed`. Settings page 5 “System” — the “Background mode” block.
- `system.rs`: `remember_main`, `take_shown`, `bring_to_front` shows a hidden window (AttachThreadInput), `pipe_name` with a hash of the exe path, the `--background` message is ignored; `reg_get/reg_delete_value`. `main.rs`: `--background`, a repeated launch without a path → show the running instance.
- Recipe: a new tray action — an item in `tray_menu` (command number) and handling in `match cmd`.

### Added in 0.27
- `filetypes.rs` — see the table; `NavPrefs.file_types`, settings page 19 “File types”; the `Action::Open` branch with `filetypes::for_open`; the tooltip — `list::info_tip` (`Cx.file_types`).
- Tabs: `NavPrefs.tabs_top` → `Cx.tabs_top` → `panel::pane_ui`. Groups: `config::TabGroup`, `Config.tab_groups`, `App.tab_groups`; `Action::SaveTabGroup/OpenTabGroup/DeleteTabGroup`, `Dialog::TabGroupName`; menu — `panel::tab_groups_menu`.
- Printing: `list::print_html` (HTML with the tab's columns through `cell_text`), `Action::PrintList` (file `%TEMP%\teka-print.html` → `win::open`), the `print` command (Ctrl+P).
- Resuming: `ftp::part_name/part_path/resume_offset/finish_part/remote_size/get_file/put_file` (REST/APPE), `sftp::get_tree/put_tree` (seek in “.part”).
- `background::request_quit` — for `Action::Exit`.

### Added in 0.28
- Custom columns: `evalcol.rs`; `SortKey::Custom(id)` — `model.rs` (`title/width/right`, `sort_entries` puts values into `extra`, `group_of`), `list.rs` (`cell_text`, `cell`); the category `columns::CAT_CUSTOM`; `NavPrefs.custom_cols`; settings page 20, `Action::SettingsPage(u8)`.
- Several windows: `app/wins.rs`; fields `App.wins/parked/cur_win/next_win/close_cur/ui_win`; `App::ui` = global polling → `window_body(root, ctx, main)` (keys, menus, panes, `tool_windows`, actions) → photo viewer → `secondary_windows`. `Action::NewWindow/CloseWindow`, commands `new_window` (Ctrl+N) and `close_window`.

### Added in 0.29
- Custom toolbars: `userbars.rs`; `NavPrefs.user_bars`; `App::user_bars` (chrome.rs — Panel top/bottom/left or `egui::Window`), custom menus and “Panes ▾ → Custom toolbars” — in `menu_bar`; `Action::ToggleUserBar/UserItem`; settings page 21.
- Restoring windows: `Config.extra_windows`, `App::extra_windows` and `wins::restore`, `WinState::new`; `NavPrefs.restore_windows`.
- Scripts: `script::Step::{ForEach, Next, Item, SelectWhere, Rename}`, `script::expand_exprs`; `run_script` (expanding the loop), `script_subst` ({item}, {item_name}, {=…}), `script_entry`, `script_cond` (“=expression”), the field `App.script_item`.

### Added in 0.30
- Menus: `mii` honors `MENU_SCOPE/MENU_EDIT/MENU_HIDDEN` (thread_local), `take_menu_toggle`, `MENU_EDIT_LABEL`; `App.menu_edit`, `Action::ToggleMenuEdit`; `NavPrefs.menu_hidden`.
- Rhai: `rhaiscript.rs`; `App::run_rhai`, a branch in `Action::RunCustom`; new `script::Step::{SelectPaths, TransferPaths, RenamePath, Recycle, MkDir}` and `script::command_id`.
- Decoders: `decoders.rs`; `imaging::IMAGE_EXT` (+psd, psb, tga…), `decode_file/decode_for`, `thumbs::worker`.

### Added in 0.31
- `app.rs` split into `app/{apply,load,find,input,scripting,events,ops,dialogs,frame}.rs` — the code was moved unchanged, methods are `pub(super)`.
- Order of menu items: `MenuItem`, `MENU_STACK` (groups), `mflush` (draws a group in `MENU_ORDER` order, ▲▼ in edit mode), `msep`, `msub`, `miie` (an item with `enabled`), `order_items` (+ test), `take_menu_reorder`, `take_menu_clicks`; `NavPrefs.menu_order`; `Action::ResetMenus`.
- Events: `app/events.rs`; `NavPrefs.events_on/ev_start/ev_enter`; fields `App.ev_started/ev_prev/ev_times`; `rhaiscript::Snapshot.event` and the `event()` function; settings page 22.
- External decoders: `decoders::ExtDecoder`, `set_ext`, `ext_for`, `run_ext`, `run_ext_bytes`, `presets`; `NavPrefs.ext_decoders`; settings page 23.

### Added in 0.32
- `apply` split into `app/act_{nav,view,files,tools}.rs` (branches moved unchanged, `return;` → `return None;`).
- Events: `NavPrefs.ev_select/ev_op`; `App.ev_sel`, `App.ev_ops`; `Jobs::poll` returns `(errors, [(name, error, seconds)])`; `rhaiscript::Snapshot.data` and `event_data()`; `run_rhai_with(…, event, data)`.
- Context menu: `ctxmenu::{KINDS, MORE, MenuTarget::kind, label_of, hide_key, customize, catalog}` (+ test `customize_menu`); `NavPrefs.ctx_hidden`, `NavPrefs.ctx_order`; settings page 24.
- `model::Entry::blank()`.

### Added in 0.33
- `app/chrome.rs` → `chrome.rs` (toolbars) + `menubar.rs` (the menu bar and menu machinery); `settings.rs` → `settings.rs` + `settings/basic.rs` + `settings/extra.rs` (code unchanged).
- Moving between groups: `menubar.rs` — `Grp` (a group: items and a stable key), `MenuItem.home`, `MENU_PLACE`, pools `MENU_POOL/MENU_POOL_PREV`, frame groups `MENU_SEQ/MENU_SEQ_PREV` (kept per window in `MENU_FRAMES`), `neighbour` (+ test `menu_neighbours`), `MenuMove`, `take_menu_move` (applied in `window_body`); `NavPrefs.menu_place`.
- Events: `NavPrefs.ev_tab/ev_new`; `App.ev_tab`, `App.ev_new` (a snapshot of the folder content from `poll_changes`); `tab_event`, `new_files_event`, `ev_guard`.

### Added in 0.34
- `app.rs` → `app.rs` + `app/{action,init,helpers,util}.rs` (code unchanged; `pub use action::*`, `pub use util::*`).
- Custom buttons in the context menu: `CustomCmd.in_ctx` (system.rs); `ctxmenu::with_custom` (a group before “More Teka”) — called in the `ContextMenu` branch (act_files.rs) for `Selection`/`Background`; `ctxmenu::catalog(kind, customs)`.
- Moving between menus: `MENU_DRY`, `msub` builds a closed top-level menu in an invisible `Ui` (`UiBuilder::invisible`), `sub_body`; `neighbour` crosses top-level borders for level-2 groups.

### Added in 0.35
- WebDAV: `webdav.rs`; `ftp::Site.dav` (0/1 — http/2 — https), `ftp::SCHEMES` (ftp/sftp/dav/davs with default ports), `scheme_of`, `strip_scheme`; the dispatcher in `ftp::list/download/upload/delete/mkdir/rename`. The connection dialog: `Dialog::FtpConnect.proto` (0 FTP, 1 SFTP, 2 dav, 3 davs).
- Custom buttons in the tree/drive menus: `Action::RunCustomOn(i, path)`, `ctxmenu::with_custom(…, on)`, `App.rhai_target`; an @script is wrapped in `Step::Item(path)` … `Step::Item("")`.
- Submenus: `menubar::msub` builds any closed menu/submenu “dry” (`MENU_DRY.replace`), `neighbour` — the next group in menu order at any level.
- CI: `.github/workflows/ci.yml` (windows-latest: `cargo test --release --locked`, `build.ps1`, an artifact; a release `vX.Y.Z` if there is none yet, notes from CHANGELOG.md and DOCS.md). `build.ps1` takes the version from `teka/Cargo.toml` and honors a set `CARGO_TARGET_DIR`.

### Added in 0.36
- WebDAV: without `INTERNET_FLAG_NO_AUTH` — WinINet answers 401 (Basic/Digest/NTLM/Negotiate) by itself with the credentials from `InternetConnectW`; `Conn.utf8_auth` — a preemptive UTF-8 Basic header if the name or password is not ASCII; `send_file` — `Content-Length` as a header (files > 4 GB) and resending the body on `ERROR_INTERNET_FORCE_RETRY`; `upload` first does a `stat` of the folder (sign-in on a light request).
- `ftp::kind_label(url)` — the server type (the Servers tree, the address book column). The FTP menu was renamed to Servers (group keys are items, so saved menu settings are kept). The Nextcloud button — `dialogs.rs`, `Dialog::FtpConnect`.

### Added in 0.37
- Cloud: `cloud.rs`; `ftp::Site.cloud` (1 gdrive, 2 onedrive, 3 dropbox), `ftp::SCHEMES` got `gdrive/onedrive/dropbox` (port 0; the “host” is the account name), `kind_label` — service names; the dispatcher in `ftp::*`.
- The connection dialog: `Dialog::FtpConnect.proto` 4–6 — cloud (an Account field, no password; the `proto >= 4` branch in `ops.rs`). `Dialog::CloudLogin { base }` — opened from `poll_ftp` when a cloud listing returns `NEED_PASSWORD`; “Sign in with the browser” → `jobs.submit(cloud::login)`; after sign-in `cloud::take_logged_in()` in `poll_ftp` re-reads the tabs (repaint — `cloud::set_waker`).
- Settings: page 25 “Launching and navigation → Cloud storage” (`settings/extra.rs`), fields `NavPrefs.cloud_gdrive/cloud_gdrive_secret/cloud_onedrive/cloud_dropbox`; `cloud::set_ids` in `App::new` and after Apply. Removing a cloud from the address book → `cloud::logout`.

### Added in 0.37.1
- This PC: `panel::drives_view` — `TableBuilder` + the shared `list::header_cell` (`pub(crate)`, the last argument is the header menu: `header_menu` for folders, `drives_menu` for drives). Columns — `SortKey::DriveFree/DriveUsed/FileSys` (+ `Size`, `Type`), text — `drive_text`. Format — `App::drives_fmt` / `Config.drives_fmt` (`FolderFormat::drives()`): `ensure_loaded` gives it to the This PC tab, `change_fmt` for This PC writes there, not to `sticky`/the folder format.
- `panel::pane_ui`: the transition animation shrinks `max_rect` inside the pane (no `translate`). Path bar with a “trail” — `scroll_to_rect` from the current part instead of `stick_to_right`.

### Added in 0.37.2
- Menu icons: `teka/src/menuicons.rs` — the `MAP` table (item label → Lucide icon and `Tone` color), `icon()` (SVG → texture through resvg, a per-thread cache, theme color), `item()` — the shared look of a menu item (icon, label without “☑/☐”, highlight when on, “✓” if there is no icon), `submenu()` — a submenu with an icon. SVGs — `teka/assets/menuicons/*.svg` (+ `LICENSE`), embedded through the generated `menuicons_data.rs`.
- All egui menu items go through `menuicons::item`: `app::mi` (util.rs) and `mii`/`miie`/`mflush` (menubar.rs); submenus — `msub` and `menuicons::submenu` instead of `ui.menu_button`.
- Recipe “a new menu item”: add a line to `menuicons::MAP` (label without “…” and checkbox); if the picture is missing — put a Lucide SVG into `assets/menuicons` and regenerate `menuicons_data.rs`.
- This PC: a `Frame` with a 6 px left margin around the drive table, 22 px rows (groups 26).

### Added in 0.38 and later
- `teka/src/findex.rs` — the built-in file index. `Vol` (root, `recs: Vec<Rec>` — parent/name/flags, `names`, a `map` hash (parent, lowercase name) → record; the parent always has a lower number), `add/add_path/del_path/resolve/path_of`, `scan_into/build` (walking), `candidates_in` (one pass), `apply_ops` + `ops_of/ops_for_new` (notify events → `Op::Add/Del`), `encode/decode` (the file `teka-index.dat`). Shared state — `STATE: RwLock<State>`, the background thread `worker`. Outside: `apply_prefs/configure`, `enabled`, `status`, `candidates`, `rebuild`, `roots_of`, `fixed_drives`.
- `search.rs`: `SearchSpec.own_index`, `run_index` (index candidates → `metadata` → `accept`), `Matcher::excluded_deep`.
- Settings: `NavPrefs.index_on/index_roots/index_refresh`, page 26 in `settings/extra.rs`; `findex::apply_prefs` — `app/init.rs` (startup) and `app/frame.rs` (Apply). The index state under the search panel — `findpanel.rs`.
- The menu bar search field (`menubar.rs`, id `quick-search`, `App.quick_search/focus_quick`) replaced the pane filter: without focus it shows `Tab::filter` of the active tab, a change → `Action::QuickFilter`, Enter → `Action::QuickSearch` (folders — `App::search_roots` in `app/find.rs`), `Action::FocusFilter` focuses it.
- `panel.rs` `nav_bar`: to the right of the path bar — `pane_btn`: `Action::ClosePane(pi)`, `SwapPanes`, `Navigate(1 - pi, loc)`. “Link panes” — `toggle(…, "link", …)` in `menubar.rs` and an item in the Panes menu.
- Icons instead of emoji (`menuicons.rs`): the `GLYPHS` table (a symbol at the beginning of a label → a Lucide icon), `split`, `gbutton/gbutton_c/gbtn`, `gtab`, `gmenu`, `glabel`, `gimage`, `icon_color`.
- The right side of the menu bar: `right_fit(width)` → `RightFit { toggles, search, collapsed }`; the View, Folder, Panes menus — closures `m_view/m_folder/m_panes(ui, a)`.
- The pane split (`frame.rs` `panes`): not an `egui::Panel` but its own — a fraction, `split_len(fraction, length, minimum)`; the splitter — `ui.interact` (drag, double-click — half); panes are drawn in `scope_builder(max_rect)` with their own clip. Since 0.42 the fraction is saved: `App::split_h/split_v`, `Config.split_h/split_v`.
- Folder icons (`icons.rs`): `special_dir(path, attributes)` — a folder with its own icon (read-only or system attribute, a path “X:\…”); `for_entry_sized` takes the icon of the path itself, the tree — `Icons::for_dir` (attributes read once and cached in `special`).
- Press feedback (0.39.1): `app/frame.rs` `press_fx` — the pressed widget from egui's interaction snapshot, the highlight on the `Order::Tooltip` layer; shape — `press_curve`.
- Toolbar (`chrome.rs` `toolbar`): buttons are drawn by the closure `draw(ui, a, id)` — both on the toolbar and in the “»” menu. Button widths come from the previous frame, `fit_count` counts how many fit. Icons — Lucide (`menuicons::icon(name, Tone)`), since 0.39.
- Status icons and stars: `tools::STATUSES` (Lucide icon name, status name) + `STATUS_TONES`, `tools::status_icon`; drawn by `list.rs`, `filters.rs`, `ctxmenu::MI::Icon` → `shellmenu::icon_bitmap` (native menu), `viewer.rs` (rating stars). `menuicons::pixels(name, color, size)` — raw pixels for Windows bitmaps.
- Updates (0.39): `teka/src/update.rs` — `check()` (GitHub `/releases/latest` in the background), `parse_release`, `newer`, `download` → `Teka.exe.new`, `verify` (size, “MZ”, SHA-256), `apply_at` (exe → `.old`, `.new` → exe), `cleanup` at startup. The window — `app/update.rs` `App::update_ui`, `Action::CheckUpdate`, `NavPrefs.update_check/update_skip`. HTTP — `cloud::http_get/http_download`. Restart — `system::restart()` (`--after=pid`, `system::wait_pid` in `main`).
- Installing and uninstalling (0.40): `teka/src/install.rs` — `is_setup` (the name `TekaSetup*.exe` or `--install`), the installer window `Setup` (`run_setup`), `install_to` → `copy_files` (in Program Files — a separate elevated run `--install-files`), `apply_options`, `run_uninstall` (`--uninstall`: `unregister`, `remove_data`, `removal_command`), `is_installed`, `default_dir`, `check_dir`. Without a window (0.46.11): `is_silent` (`--silent`, `/S`…), `run_silent` (`--dir=`, `--desktop`; on update the folder, shortcuts and settings stay), `run_uninstall(silent)` — no questions, settings kept; `QuietUninstallString` in the registry. The data folder — `config::data_dir()`: next to the exe or `%APPDATA%\Teka` for protected folders (`system::protected_dir`). Elevation — `system::run_elevated/start_elevated`; updates in Program Files — `update::apply_elevated` (`--apply-update`). The pipe: “--quit” ends a running Teka. CI copies `Teka.exe` to `TekaSetup.exe` and adds both to the release.
- Backups (0.44): `teka/src/backups.rs` — `GROUPS` (a group = top-level teka.json keys + `nav` keys; everything else is `REST`), `extract`/`merge` (on `serde_json::Value`, so backups from older and newer versions load without losses), the service object `"backup"` in a backup (groups, description, version; old backups without it = all groups), `save`, `list`/`info`, `restore`, `reset`/`reset_value`, `make_portable`. Window — `teka/src/backupwin.rs` (`BackupWin::ui` → `BackupOut`), handling — `App::backup_window` (`app/frame.rs`): `save_config` before writing a backup, after restore/reset — `after_restore`: `Config::load()` → `App::pending_cfg`, applied at the start of the next frame (main window state) by `App::apply_config` (`app/init.rs`; tabs — `panes_from`), without a restart (0.44.1). Backup folder — `settings::backup_dir()` (`NavPrefs.backup_dir` via `set_backup_dir`, empty — `default_backup_dir`). A new settings field — add its key to the right group in `GROUPS` (otherwise it lands in “Other settings”). USB disks — `win::is_usb` (BusType 7/12/13).
- Text field context menu (0.44.1): `teka/src/textmenu.rs` — one for the whole program, no changes in the fields themselves. `frame` (after `window_body`) opens it on a right-click in the focused field (`TextEdit::load_state` + `ctx.read_response`); actions are egui events that `inject` adds to the next frame's input (`App::raw_input_hook`); case — `Event::Cut`, the `CopyText` command is taken out of the frame output, `change_case`, `Event::Paste`, reselect. While the menu is open — `SurrenderFocusOn::Never`. Field clipboard — the eframe `clipboard` feature.
- Scripts and code pages (0.44.3): `docview::RUN_EXT`/`runs_on_open` — such files run on double-click (the `Action::Open` branch in `act_nav.rs`), `docview::decode_text_cp` + `win::decode_cp` — .bat/.cmd are read in OEM (866).
- Autostart (0.44.3): at startup and on Apply without a change of the setting — only `background::refresh_autostart` (writes the path when there is no value or its exe is gone); `set_autostart` — only when the setting was actually toggled (`apply_background(…, prev_autostart)`).
- Job queues (0.44.12, `jobs.rs`): two threads — `jobs` (local) and `jobs-net` (`submit_net`: FTP, SFTP, WebDAV, cloud, cloud sign-in). Put new server operations on `submit_net`, or an unresponsive server holds the whole queue. SFTP (`sftp.rs`): `connect` also returns a `Cut`; on error `cut.on(r)` shuts the socket so closing doesn’t wait for more timeouts.
- Drag in from outside (0.44.11, `app/frame.rs`): `external_hover` (from `raw_input_hook`, main window only) injects `PointerMoved` from `GetCursorPos`, sets `DragFiles { from: EXTERNAL }` and a released `PointerButton` on drop, so list/tab/tree targets accept it; `external_drop` is the fallback (panel under the cursor).
- Drive selection (0.44.11, `panel.rs` `drives_view`): background `drv-bg` registered before the table (rows only sense clicks, so drags reach it — rubber band via `list::lasso_track` + row `hit_rects`); Ctrl/Shift-click use the visible `order`.
- Autostart (0.44.10, `background.rs`): scheduled task `Teka` (`task_create` via `schtasks /Create /XML`, UTF-16 XML, sign-in of this user, priority 4, no time limit; `task_exe`, `task_delete`); `Run` value is the fallback; `refresh_autostart` migrates our own Run value. Tests use `TekaTest*` names only.
- Tab strip (0.44.9, `panel.rs` `tabs_bar`): tabs in `ScrollArea::horizontal`; offset/active/count/overflow in egui temp data, wheel changes the offset, the stored value is the target, the shown offset follows it via `animate_value_with_time`; the changed active tab is brought into view by its position. “«”/“»” (`tab_scroll_btn`) only when the tabs are wider than the strip: click scrolls by 0.7 of the width, hold ≥ 0.45 s opens `Popup::menu` via `open_memory`.
- Rubber-band selection (0.44.8, `list.rs`): `Lasso` in egui temp data (`lasso_id(pi)`), start in content coordinates (`lasso_track`), selection `lasso_apply`, drawing `lasso_paint`, edge scrolling `lasso_scroll`. Starts from `bg` (empty space, `click_and_drag`) or a Details row right of the name text (`text_right`) → `Ev.lasso_press`.
- Dragging out (0.44.8): `App::drag_out` (frame.rs) — `DragFiles` with the cursor outside the window → `PENDING`, next frame `dragout::start` (shell item array → `BHID_DataObject` → `SHDoDragDrop`, then `WM_LBUTTONUP`). Another Teka window receives the files as an external drop. Drag image — `drag_tooltip`.
- Viewer or Windows program (0.44.8): `docview::open_in_teka` / `forced` (`DOC_GROUPS`, `NavPrefs.ext_teka/ext_windows`), settings page 11.
- Single-instance pipe (0.44.8): name `teka2-…` (`pipe_name`), a message starts with `ACK` (0x06), the server answers `ACK` + `FlushFileBuffers`; `send_to_running` tries `send_once` up to 8 times (no answer in 3 s — another pipe instance; error 5/231 — retry), because a process hung on exit keeps the pipe. `--quit` for old versions — `legacy_quit`. Paths from outside: `poll_inbox` → main window or `ext_paths` for `ui_win`, opened by `take_ext_paths` in `window_body`.
- Single-instance pipe (0.44.7): `system::start_server` creates the pipe with `pipe_security()` (SDDL `pipe_sddl`: SYSTEM, administrators, the user SID from `user_sid`; `ME` label), so an elevated Teka accepts normal starts; `send_to_running` calls `AllowSetForegroundWindow`.
- FTP names (0.44.5): all WinINet FTP calls use A functions with bytes from `ftp::to_srv` (UTF-8; path parts read from an old non-UTF-8 server — their raw bytes from `RAW_NAMES`), listed names via `from_srv` (UTF-8, else ANSI); `OPTS UTF8 ON` after login. Upload — `FtpOpenFileA` + `InternetWriteFile` (not `FtpPutFileW`). The dialog's Server field — `ftp::host_field` (scheme, user, port, folder from a full address; `app/ops.rs`).
- Group header (0.44.5): `list::paint_group` (band `accent × 0.12`, name, count) — Details, tiles and This PC (`panel.rs`). Tree header buttons — Lucide icons (`app/frame.rs`, `copy-minus`, `x`).
- Crash log (0.44.4): `teka/src/crashlog.rs` — `install` (panics: hook with message, location and `teka::` frames; Windows exceptions: `SetUnhandledExceptionFilter` — code, address, module + offset), `record` → `teka-crash.log` (up to 256 KB) and `teka-crash.new`, `take_new` (window at startup, `App::crash_report`), `read_all` (Help → Crash log, `Action::ShowCrashLog`). Window — `App::crash_ui` (`app/update.rs`). Debug: `TEKA_CRASH_TEST=1` panics after start. Tree: double-click on “⊟” → `Action::TreeCollapseAll` → `Tree::collapse_all` (one-frame `closing` flag: nodes, `group(…, closing, …)`, This PC). Since 0.46.8 the window shows cards (`crashlog::entries`, `Card::from`), “Report on GitHub” per card (`issue_url` with that record). EXIF rotation in `imaging::read` goes after `CreateBitmapFromSource(…, CacheOnLoad)`: a 90° FlipRotator straight over the JPEG decoder takes minutes. Manual decode check: `TEKA_IMG=path cargo test decode_env -- --ignored --nocapture`. “Open with ▸” (0.46.8): `ctxmenu::open_with_group` → `win::open_with_apps` (SHAssocEnumHandlers, recommended), item `MI::App` (`shellmenu::rgba_bitmap`), action `Action::OpenWithApp` → `win::open_with_app` (IAssocHandler::Invoke in the background); the last submenu item “Choose another app” (and the button in Properties) — `Action::ChooseDefault` → `win::choose_default_app` → `shellmenu::run_openas` (the `openas` verb through the file's IContextMenu, as Explorer does: only then does the Windows window have “Always”; fallback SHOpenWithDialog, which shows only “Just once”), also opened by `win::open` for a file with no app. The group takes the place of the Windows submenu via `shellmenu::insert`. `Icons::real_sized` reads icons of any absolute path only in the background thread (`from_file`).
- Recycle Bin and Network (0.44.15): `Loc::Recycle` / `Loc::Network(None | Some("\\server"))`, read in the background in `ensure_loaded` via `ftp_lists` (waiting text — `pane::READING`). Recycle Bin — `recycle.rs`: an item's path is the real `$R…`, its name and “Original location”/“Date deleted” come from `$I…` (`Entry::extra`, `SortKey::DeletedFrom/Deleted`, format — `pane::recycle_format`); actions — `RecycleRestore`, `Delete` in the bin = permanent (`ConfirmThen::RecyclePurge`), `EmptyRecycleBin`. Network — `network.rs` (devices that are not computers have a `::{…}\…` path, `network::is_device`/`open_device`; `win::file_info` resolves such names through a PIDL); `Tab::navigate` turns `\\server` into `Loc::Network(Some)`, `Loc::parent` of a share root returns it too. The right-click menu there has only Teka's items (`ctxmenu::selection_items`).
- Network folders (0.44.14): test paths with `win::is_net_path` and do not read them on the window thread. A tab — `App::defer_net` → `model::list_dir_bg` → `App::poll_net` (`Tab::net_ready`, taken by `Tab::load`), subfolders — `model::list_subdirs_bg`, watching — the `net_watcher` thread. Freezes — `crashlog::watch_hangs` (window thread stack and `crashlog::doing`).
- Never block the window thread on the network: an unreachable network drive answers after ≈ 20 s. `win::drives` returns network drives from a cache (`net_drive_data`, refreshed in the background; `take_drives_changed`), per-frame checks for a folder use `win::dir_available`, the icon of a network drive is a stock one (`Icons::real_sized`). Anything that must work while the window is minimized or hidden (closing, finishing an update, Admin restart) belongs in `App::logic`: eframe does not call `App::ui` then. The pipe thread shows the window through `system::show_async`, so it keeps answering while the window is busy.
- Update and exit (0.44.4): `update::apply_async` (state `Applying` → `Applied` → `system::restart`), `system::quit_now` (tray icon `background::remove_tray`, `shellwin::revoke_all`, TerminateProcess — UI thread only), `wait_pid` stops the previous instance after 15 s. Admin restart exits via `take_admin_started` in `App::ui`. Renderer — `main.rs` (`TEKA_RENDERER=dx12` → wgpu DX12, OpenGL fallback). Signing — the SignPath step in `.github/workflows/ci.yml` (enabled by the `SIGNPATH_*` repository variables).
- Restart as administrator (0.44.3): `system::restart_as_admin` — `runas` on a separate thread (`win::run_verb_owned` with an owner window), argument `--after=<pid>` (the new instance waits for the old one, `main.rs`), declining — `take_admin_cancelled` (checked in `App::ui`). The preview handler host is its own class `preview::host_class` with the theme background (`host_colors`); the handler gets `IPreviewHandlerVisuals::SetBackgroundColor/SetTextColor`.
- Cloud folder icons and garbled names (0.44.2): `win::cloud_icon_resource` (HKCU `Explorer\Desktop\NameSpace` → CLSID → `Instance\InitPropertyBag` `TargetFolderPath`/`TargetKnownFolder` → `DefaultIcon`), `win::icon_from_resource` (ExtractIconExW), used by `Icons::real_sized`. `win::fix_mojibake` (name → 1251 → UTF-8) — in `icons::shown_name`, display only.
- Properties window (0.41): `teka/src/propwin.rs` — `PropWin::new(path, ctx)` (fast parts at once; size on disk, program, image dimensions, thumbnail, folder walk — in the background thread `Slow`), `PropWin::ui` → `PropOut` (Close/Rename/Reveal/Attrs/Status), `size_text`, `grouped`, `is_blocked`/`unblock` (the `Zone.Identifier` stream), `sha256`. Opening — `Action::Properties` (drives — `win::properties`), drawing — `tool_windows`, state — `App::props`.
- Yes/No prompt (0.41): `Dialog::Confirm { title, text, danger, then: ConfirmThen }`, drawing and answer — `App::confirm_dialog` (`app/dialogs.rs`); a new prompt — a `ConfirmThen` variant + a branch there. `win::confirm` (a Windows message box) is left only for `confirm()` in Rhai.
- Viewer (0.41): `App::imgviews: Vec<ImgView>` — each file in its own window (`ImgView::id` → `vid()`, `shows`, `focus`; opening — `Action::ViewImage`). Look: `toolbar` — the File / Edit / View menus and `tb` buttons in one row; all actions — the `Cmd` enum → `ImgView::run`; then `canvas`, `status`. Window size — `ImgView::size_window`; cloaking the first frames — `win::cloak` (main window — `App::cloak_frames`, viewer — `ImgView::cloaked`).
- Warming up the Windows menu (0.41): `shellmenu::warm_up(ctx)` (a thread, from `App::new`) → `warm_ui(ctx)`; file types of an opened folder — `shellmenu::warm_types` (from `ensure_loaded`).
- Built-in menu items on custom toolbars (0.42): the item `m:key` (`userbars.rs`); `Action::UserItem` → `menubar::request_item(key)`; on the next menu build `miie` puts the action of the item with this key into `MENU_CLICKS`. Not found during a whole build — `missed_item` (a status bar message). The item list for the editor — `app::menu_catalog()`.
- Saving tabs (0.42): `App::autosave_tabs` computes a fingerprint of the main window's tabs every frame; a change → `config_now().save_later()`, writing — `config::flush_due` (once a second), at the end of the Windows session — `system::watch_end_session` (`config::flush`).
- Paths from outside (0.42): `App::open_external` (app/load.rs) — a tab with that folder (the active pane first) or a new one; the file is selected. “Show in folder” — `shellwin.rs`: the COM object `ShellWin` (IWebBrowser2, IServiceProvider, IShellBrowser, IShellView) is registered in IShellWindows for the folders of both panes (location — a PIDL in a VARIANT; `register`: `RegisterPending` + `Register` + `OnNavigate`; when a pane's folder changes — `Revoke` and a new registration; `Navigate/Navigate2/BrowseObject` → `ShellWin::go`; `sync` every frame, `revoke_all` on exit). The Windows 11 chain: `HWND` → `Document` → `FolderView` → `QueryService(SID_SFolderView, IShellView)` → `SelectItem` → a path into `inbox`.
- Explorer replacement (0.42): `system::set_explorer_replacement` (folders and drives, the command `"exe" --from-shell "%1"`), the `--from-shell` argument goes through `system::shell_arg` (“E:\"” → “E:\”); `set_win_e` (separately; while Teka runs, also `background::WinEHook`: a helper process `Teka.exe --win-e-hook <pid>` with a keyboard hook, `run_win_e_hook` in main.rs), `refresh_explorer_commands` in `App::new` (only when the registry has this exe or a missing one). Exceptions — `NavPrefs.explorer_except_on/explorer_except`, checked in `main.rs` before the pipe: `path_excluded` → `shell_passthrough` (explorer.exe, loop protection — 5 s).
- Languages (0.42): `teka/src/i18n.rs` — the Ukrainian text in the code is the key; `t("…")` (translation or the text itself), `tr!("Template {} {name}", a, name)` (translation + placeholders; arguments in the order of the placeholders in the Ukrainian template; `i18n::fmt`), `plural_word`, `is_uk`, `set(code)` (from `NavPrefs.lang`, empty — `system_lang`). Translations — `teka/assets/lang/{en,pl,de,es,fr}.txt` (`uk:`/`<code>:` pairs, embedded with `include_str!`, listed in `LANGS`). An empty `NavPrefs.lang` — the Windows language (`system_lang`: `GetUserDefaultUILanguage`, no translation — `en`); the installer sets it empty too. Plurals — `plural_word(n, one, few, many)` → `plural_form` (uk/pl — three forms, fr — 0 and 1 singular, the rest — only 1). Decimal comma — `decimal_comma()` (all but en; `model::fmt_size`). The shared helpers (`mi/mii/msub`, `menuicons::gbutton/gtab/gmenu/glabel/item/submenu`, `tbtn/tmenu/sel_menu/toggle`, `shellmenu` append, `App::status`) translate by themselves — pass them the Ukrainian text. **Do not translate keys**: names by which something is looked up or saved (`menuicons::MAP`, `ctxmenu` items, `keys::COMMANDS`, `menu_hidden`) are translated only when shown. Static tables (`const [&str]` in drop-down lists) are translated where shown: `selected_text(t(NAMES[i]))`, `selectable_value(…, t(n))` (0.43).
- Column widths and folder names (0.42): see the recipes “Column widths” and “A folder name on screen”.
- Recipe “change when the search uses the index”: the `indexed` condition in `SearchJob::start` (search.rs).
