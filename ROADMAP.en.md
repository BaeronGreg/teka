# ROADMAP — Teka feature plan

**English** · [Українська](ROADMAP.md)

State as of version **0.53** (2026-12-23). What is already done and how to use it is in [DOCS.en.md](DOCS.en.md); this file only has a short summary and what lies ahead.
Difficulty: **E** easy · **M** medium · **H** hard.

---

## 1. What is already there (in short, by area)

| Area | What is done (version) |
|---|---|
| Window and navigation | two panes, side by side and one above the other (F6, Ctrl+F6 — 0.13), the folder tree (0.11), the path bar with history and the “trail” of a deeper path (0.9), favorites and the favorites bar, frequently visited folders (0.13), layouts (0.8), Explorer replacement and Win+E (0.8, modes — 0.42), animations (0.12) |
| Tabs | close/reopen/duplicate/pin (0.12), dragging files onto tabs (0.13), dragging tabs themselves between panes (0.14) |
| File list | details / thumbnails / list / tiles, the thumbnail column and checkbox mode (0.14), grouping, expanding folders in the list, flat view, hover tooltips, renaming with F2 and a slow double-click (0.13) |
| **Columns (0.15)** | width only in the header; the header menu (quick columns, “Columns ▸” with 11 categories, “Sort by ▸” with reverse order, “Group by ▸” with group order and “expand/collapse all”); the “Folder format…” dialog; new columns: name without extension, full path, date accessed, 41 Windows properties (photo dimensions and EXIF, duration, music, documents, program versions…), CRC32/MD5/SHA-1/SHA-256 checksums — in the background, sortable |
| Search and filters | filter, global filters (0.13), the search panel (0.14): linked to the pane, several folders, exclusions, archives, diacritics, date/time/size, presets, refining, output to a tab/pane/collection; a filter library with AND/OR conditions (0.19–0.20); Everything; a built-in file index (0.38, off by default) |
| Operations | own copy engine with progress, pause and a replace dialog (0.12), queue and log, Ctrl+Z, copying with a filter (0.14), batch rename, links, attributes and dates, splitting/joining |
| Archives and network | ZIP built in, 7z/RAR/ISO… through 7-Zip/NanaZip, photos in archives without extracting; FTP and SFTP with an address book and resuming (0.27), mapping network drives (0.48), WebDAV and Nextcloud (0.35–0.36), Google Drive, OneDrive, Dropbox (0.37) |
| Viewers | a separate photo window (zoom, rotation, slideshow, wallpaper, GIF, SVG), Office/PDF/Markdown documents through Windows preview handlers, text and code; the viewer opens on the monitor used last, JPEG XL, raw photos and a dozen rarer formats (0.51) |
| Tools | folder synchronization, duplicates, labels, collections, metadata (reading and writing), image conversion, file type summary, CSV export |
| Settings | a window with categories and search, themes and accent color, keyboard shortcuts, toolbar button order (0.14), custom toolbars and menus (0.29), editing the built-in and context menus (0.30–0.35), file types (0.27), settings backups (0.23), dark Windows menus |
| Scripts and extensions | custom buttons and scripts (`@if`, `@foreach`, expressions), the Rhai language and events (0.30–0.33), custom columns with expressions (0.28), PSD/TGA decoders and external decoders (0.30–0.31); commands for other programs and an MCP server for AI assistants (0.51), which may also change files with the user's consent (0.52) |
| Window and system | several windows (0.28), background mode with a tray icon, autostart, double-click on the desktop (0.26), Lucide icons everywhere (0.37.2–0.39), updates from GitHub (0.39), an installer and uninstalling through Installed apps (0.40), six interface languages (0.42); translations made by users (0.52) |

---

## 2. What lies ahead

Everything from the original plan (columns, filters, synchronization, duplicates, labels, viewer, menu customization, scripts, several windows) is done — details in the History below. What is left:

| What | Difficulty | Note |
|---|---|---|
| ✅ 0.49.4 **“Compatible window output”** — the finished frame goes to the window through GDI instead of the OpenGL driver (a setting, off by default) | H | A user reported the window flickering while the mouse moves (RTX 4060, 165 Hz). An assumption, not confirmed yet: the driver turns on G-SYNC for the window. First a test build: measure the load (4K included) and check the flicker on that user's PC; also check the ghosting while resizing. Needs our own change in `eframe` (frame output — `glow_integration.rs`) |
| ✅ 0.48.1 **Black (OLED) theme** — issue #10 | E | ✅ 0.49 editor for custom themes (`Pal` colors, saving to a file); 0.49.1 panel background photos; 0.49.2 theme from one colour |
| ✅ 0.49.3 **Right-button dragging with a menu; Alt+Tab while dragging** — issues #12, #11 | M | `shellmenu::drop_menu`, `App::drag_out` |
| ✅ 0.49.3 **Everything without es.exe** (issue #10) — names from the index of a running Everything | M | `everything.rs`, `search::take_candidates` |
| ✅ 0.48.1 **Smooth tree on big branches** — the tree only processes the rows in view (a folder with 2000 subfolders: frame 88 → 14 ms in debug) | M | Left, if ever needed: a flat list of visible rows instead of nested nodes ✅ 0.49.5: rows out of view are one block (3000 subfolders: frame 4.0 → 1.4 ms), the tree moves sideways to a deep folder by itself. |
| **Interface languages** — English, Polish, German, Spanish, French ✅ 0.42; property column names from Windows ✅ 0.43; language choice in the installer window and the window title ✅ 0.44.19; users' own translations as files ✅ 0.52; left: proofreading by native speakers, right-to-left languages | M | A new language — see STRUCTURE.en.md “A new language” |
| **English documentation** ✅ 0.42: README, CHANGELOG, DOCS.en.md, STRUCTURE.en.md, ROADMAP.en.md; left — keeping both languages up to date after every version | E | Ukrainian is the primary language; update the English files together with it |
| **A GitHub page with Teka screenshots and GIFs**: the main screenshot in the README ✅ 0.42, animations of two panes, search and the viewer ✅ 0.43 (`docs/*.gif`); optionally left: properties and the context menu — they show programs installed on the PC, so record them only on a clean system | M | Record only in a test environment: a debug build with its own `teka.json`, a folder with made-up files; no user names in paths, no real drives, folders, network addresses, cloud accounts, mail or tabs of other programs; review every frame before publishing and strip image metadata |
| Installer: installing “for all users” (an HKLM entry, shared shortcuts) | M | Now the program entry and shortcuts are for the user who installed it |
| Cloud: testing with the real services | M | Google Drive is checked against the real service; OneDrive and Dropbox only on a mock server: they need client IDs |
| Cloud: exporting Google documents ✅ 0.44.19 (checked on a mock server); left: Google shared drives, SharePoint | M | Optional |

Limitation: of the cloud services, only Google Drive, OneDrive, Dropbox and Nextcloud are supported (the owner's decision).

### Not planned (for now)
Secure erase and wiping free space, password-encrypted backups (if needed).

---

## History of completed plans
- 0.53: a menu of the right mouse button in the photo viewer; Explorer replacement for the commands `open` and `explore`.
- 0.52: assistants may change files if the user allows it (`change.rs`, `app/asks.rs`); translations made by users (`langfiles.rs`); keys beside the synchronization window, image conversion, an MCP server in debug builds for testing.
- 0.52.1: the installer and the first start offer compatible window output; buttons below the list of keys; the tree does not fly past the open folder; consoles open in network folders.
- 0.52.2: all dialogs look and work alike; wrong input is explained in the window.
- 0.51: commands for other programs and the MCP server (`remote.rs`), more picture formats, the viewer on the monitor used last, one look for scroll bars, no Ukrainian texts left in other languages.
- 0.50: archives without other programs and much faster, documents in a thread of their own, dark documents, safer synchronization.
- 0.49: theme editor and background photos, right-button dragging, Everything without es.exe, “Compatible window output”.
- 0.48: mapping and disconnecting network drives from Teka (`win::map_drive`, `win::unmap_drive`).
- 0.47.1: network drives are under “This PC” in the tree again, unconnected drives are shown, “Sign in to the server…”.
- 0.47: several folders opened at once always reach the running Teka (the single-instance pipe).
- 0.46.35: reordering in lists with buttons below the list or by dragging the handle.
- 0.46.34: own order of the tree sections, “✕” on tabs and “+” right after the last one (optional).
- 0.46.33: drives expand in place in This PC, percentages on the usage bars (optional).
- 0.46.32: a click on an icon expands a tree branch or a folder in Details (optional).
- 0.46.31: asking before copying or moving (optional).
- 0.46.30: two-level tab stacks (optional, in Settings).
- 0.44.2: more compact path bar without “This PC” at the start, OneDrive icon, garbled names.
- 0.46.2: exact rectangle selection, “Show in folder” scrolls to the file, large folders at once, cache of files from archives.
- 0.46.9: holding an arrow key in the photo viewer flips through photos.
- 0.46.10: the folder tree expands, scrolls to and highlights the active panel's folder.
- 0.46.11: installing and uninstalling without a window (`--silent`) — for winget.
- 0.46.25: registering in IShellWindows again after Explorer restarts (`shellwin::shell_alive`).
- 0.46.24: favorites bar — spacing 10, folders that don't fit go to a “»” menu (`fav_bar`); the continuous-frames watchdog logs only from 10 frames/s (`RepaintWatch::MIN_FPS`).
- 0.46.23: dragging files into a server pane and onto its folders (`list_view(…, drop_to)`), spring-loaded server folders.
- 0.46.22: ICC colour profiles → sRGB in the photo viewer (`imaging::to_srgb`). Later, if needed: real HDR in the viewer (own DXGI FP16/scRGB surface over egui, 16-bit decoding, gain maps).
- 0.46.21: text extensions with binary content → hex, not the Windows handler (`docview::build`).
- 0.46.20: copy window keeps a steady height (`CopyWin::rows`); benchmark `copier::tests::bench_copy`, `TEKA_COPY_DELAY`.
- 0.46.19: file-type icons read in the background thread (`Icons::by_type`, `prewarm`).
- 0.46.18: crash log — a hidden window's pause is logged only beyond 10 s (`crashlog::watch_hangs`).
- 0.46.17: window position remembered (`window_rect`), size no longer shrinks with the interface scale.
- 0.46.16: copy progress window (default), several files at once between SSDs/network, large files without cache; endless frames from the path bar fixed.
- 0.46.15: the C runtime is built into the exe (`teka/.cargo/config.toml`, crt-static) — runs without the Visual C++ Redistributable.
- 0.46.14: silent install without administrator rights does not ask for UAC and installs per-user.
- 0.46.13: the close button in background mode reliably hides the window to the tray; frequent folders are not checked every frame.
- 0.46.12: shortcut properties show the target, arguments and start-in folder; symbolic links and junctions; aligned cards.
- 0.46.8: “Open with ▸” with a list of apps and “Choose another app” (also sets the default app), “This PC” no longer freezes, EXIF-rotated photos open at once, compact crash log with “Report on GitHub”, sorting by name without an arrow, the scrollbar no longer flickers, narrow “Servers” menu.
- 0.46.7: batch rename redone, own format per folder, Japanese and Chinese names, working links, editing a saved server, small fixes.
- 0.46.6: drive properties panels do not overlap, “Change…” opens Default apps.
- 0.46.5: drive properties in Teka's window, working “Open with…” in properties and in the right-click menu.
- 0.46.4: the image viewer does not freeze on a slow drive, “Report on GitHub” fills in the issue.
- 0.46.3: the window does not wait for folders and archives, labels in the background, fast ZIP and 7z, TGZ bit by bit, thicker scrollbars.
- 0.46.1: large RAR files without unpacking, files from archives in the background, the folder size under the pointer does not go stale.
- 0.46: RAR and 7z without 7-Zip, viewing documents inside archives, choice of archiver.
- 0.45.1: faster Recycle Bin and Network, their menu in the tree, several open settings groups, windows close without a “shadow”.
- 0.45: folder size under the pointer; sorting Latin first, then Cyrillic; new settings window (groups, cards, search for options), the “Where to find things” guide.
- 0.44.19: a sleeping drive and starting programs do not block the window; freezes from 2 s are logged; Google documents export; language in the installer; the program name is not translated.
- 0.44.18: an Explorer window opened by the user does not redirect to Teka; right-click menu in the path bar; Teka as the program for archives.
- 0.44.17: smooth scrolling in large folders, Teka's own Properties window from the right-click menu.
- 0.44.16: This PC, Recycle Bin and Network on the desktop open in Teka.
- 0.44.15: Recycle Bin and Network open in Teka's panel (restore, delete permanently, shared folders of computers).
- 0.44.14: network folders are read in the background, network drives are under Servers, freezes are in the crash log.
- 0.44.13: an unreachable network drive does not block the window, no second Teka, updating and closing with a minimized window.
- 0.44.12: separate queue for server operations; SFTP detects a dropped connection quickly.
- 0.44.11: multi-select of drives in “This PC” (rectangle, Ctrl/Shift); files dragged in from outside go to the folder/tab/tree node under the cursor.
- 0.44.10: autostart via a scheduled task (right after sign-in), cleanup of old `.old*`.
- 0.44.9: smooth scrollable tab strip, “«”/“»” buttons (click scrolls, hold lists all tabs); updating with a busy “.old”.
- 0.44.8: Admin no longer loses Teka (hung processes), folders from outside open in the last used window; rubber-band selection, dragging to the desktop and between windows, drag image, new “File already exists” window, per-type choice between the viewer and Windows programs.
- 0.44.7: one Teka in the tray even as administrator.
- 0.44.6: trial DirectX 12 removed.
- 0.44.5: group headers as a band, icons in the tree header, Cyrillic on FTP, full address in the Server field.
- 0.44.4: updates without freezing or tray ghosts, privacy in the installer, SignPath signing preparation, trial DirectX 12, crash log, collapse the whole tree.
- 0.44.3: Admin restart without disappearing or freezing, documents without a white flash, built-in document viewer by default, autostart not taken over by another copy.
- 0.44.1: restore and reset without a restart; clipboard and a context menu in text fields.
- 0.44: the Settings backups window — saving and restoring parts of the settings, a list of backups with descriptions, portable Teka on a USB drive, a reset with a choice of what to keep; your own backup folder.
- 0.43: automatic settings backups, “Save as…”/“Browse…”, a fixed backup folder, keeping a damaged teka.json; property column names from Windows; Windows dialogs on top of the window; animations in the README.
- 0.42: interface languages (English, Polish, German, Spanish, French; the Windows language by default); built-in menu items on custom toolbars; the pane split remembered between launches; English README and bilingual release notes; Explorer replacement modes; column resizing that changes only one column; system folder names in the Windows language; English documentation.
- 0.41: Teka's own Properties window (dimensions, dates, attributes, unblocking, SHA-256); Yes/No prompts in Teka's style; viewer: new look, several windows; windows without a white flash; warming up the Windows menu.
- 0.40: the `TekaSetup.exe` installer (choice of folder, Program Files by default; shortcuts; background mode) and uninstalling through Windows' Installed apps; settings in `%APPDATA%\Teka` when the program is in a protected folder.
- 0.39.1: highlight of a pressed button, toolbar buttons of the same size and without a frame at rest.
- 0.39: updates from GitHub Releases; Lucide toolbar icons; dimmed buttons when an action is unavailable; bigger path bar icons.
- 0.38.1: system icons of special folders; the menu bar and toolbar in a narrow window; proportional split of the panes.
- 0.38: a built-in file index for search; one search field in the menu bar; Lucide icons in buttons, tabs and status icons; the “»” menu on the toolbar.
- 0.37.2: Lucide icons in menus and toggles.
- 0.37.1: This PC with the same columns as folders, fixed widening of the left pane after Up.
- 0.37: Google Drive, OneDrive and Dropbox as folders (OAuth with PKCE in the browser, client IDs in the settings, keys — DPAPI), GitHub actions on Node 24.
- 0.36: WebDAV — Basic/Digest/NTLM sign-in through WinINet, non-Latin user name and password, files over 4 GB; the Servers menu and tree group with the server type; the Nextcloud button in the connection dialog.
- 0.35: WebDAV folders (dav://, davs://), custom buttons in the tree and drive menus, moving items into and out of submenus; GitHub Actions (tests, build, release).
- 0.34: `app.rs` split further (1360 → 350 lines), custom buttons in the context menu, moving items between different menus.
- 0.33: `chrome.rs` and `settings.rs` split, Rhai events for tab changes and new files, moving menu items between groups.
- 0.32: `apply` split into handlers by topic, Rhai events for selection and finished operations, customizing context menu items.
- 0.31: reordering menu items, Rhai events, external decoders, splitting app.rs.
- 0.30: editing built-in menus, Rhai scripts, PSD/TGA decoders.
- 0.29: custom toolbars and menus, restoring second windows, loops and expressions in scripts.
- 0.28: custom columns with expressions, several windows.
- 0.27: file types, tab strip at the top, tab groups, printing the list, resuming FTP/SFTP.
- 0.26: Windows integration — background mode with a tray icon, autostart, double-click on the desktop, the first-run window.
- 0.25: status icons, the operation log with CSV in the bottom panel, synchronization in the bottom panel, viewer: selection, copying, cropping, hex.
- 0.24: comparative selection between panes, empty folders, Power mode, linked panes, folder aliases, drive buttons.
- 0.23: new settings pages (list font, label definitions, folder sizes, copying), reset and backups; viewer Ctrl+1…8, F10, background, always on top; duplicates in archives, MD5 cache between launches.
- 0.22: compact context menu, synchronization (1 hour, seconds, delete first, tasks), duplicates by MD5 with a cache, labels in an NTFS stream.
- 0.21: settings in groups with new options; labels as the color of the name; colored dots in the Label menu.
- 0.20: filters in copying, selection, synchronization and labels; the tree collapses in This PC; the path trail.
- 0.19: the filter library (AND/OR/NOT conditions, Windows properties, text), advanced search mode.
- 0.18: tab labels and colors, Ctrl+wheel and large icons, spring-loaded folders, the replace dialog with thumbnails and a custom name, the search panel keeps its height.
- 0.17: the path bar, the tree from the keyboard, Ctrl+←/→, manual sorting.
- 0.16: dragging headers, auto width, grouping by any column, size on disk / folder content / age.
- 0.15: columns — width only in the header, the header menu with categories, “Folder format…”, Windows properties and checksums.
- 0.14: the search panel, the thumbnail column, checkboxes, dragging tabs, copying with a filter, the button editor.
- 0.9–0.13: phase 3 (archives, FTP/SFTP, metadata, scripts, look), viewers, own copy engine, view modes.
