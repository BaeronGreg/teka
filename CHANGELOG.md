# Changelog

English release notes. The release description on GitHub is taken from the “What's new in X.Y” section below, followed by the Ukrainian notes from [DOCS.md](DOCS.md).

### What's new in 0.43
- **Automatic settings backups.** Once a day at startup and every time before an update, Teka saves a copy of its settings (tabs, folder formats, labels, collections, filters, custom buttons and toolbars). It keeps the chosen number of the latest automatic backups (10 by default) and sends older ones to the Recycle Bin; manual backups are never removed. Settings → Interface → Reset and backup.
- **“Save as…”** saves a settings backup anywhere (a USB stick, a cloud folder — to move Teka to another PC); **“Browse…”** picks a backup file to restore instead of typing its path.
- The backup folder is now called “Backups” in every language (the old Ukrainian-named folder is renamed automatically), so backups are no longer “lost” after switching the interface language.
- If the settings file is damaged, Teka keeps it as “teka-broken-….json” instead of silently overwriting it with defaults.
- **Property column names as in File Explorer:** when Teka's language matches the Windows language, names such as “Camera model”, “Duration”, “Contributing artists” come from Windows itself. Property names in filter conditions are now translated too.
- Fixed: the Windows “Save as” and “Open” dialogs (exporting the list or the log, choosing a folder) could open **behind the Teka window** — now they always stay on top of it.
- Fixed: drop-down lists in the search panel, the folder format dialog, batch rename, file splitting and the custom toolbar editor showed Ukrainian values in other languages.
- README: animations of the two panes, search and the photo viewer.

### What's new in 0.42
- **The interface in six languages:** English, Ukrainian, Polish, German, Spanish and French. Settings → Colors and fonts → Interface scale → Interface language: “Same as Windows” (the default, also after installation: the Windows display language if Teka has it, English otherwise) or any of the six. It switches right after “Apply”, without a restart. Menus, buttons, tooltips, dialogs, settings, status messages, columns, groups and size units are translated, with proper plural forms; English uses a decimal point, the other languages a decimal comma. Drive names, known folders and the Windows items of the context menu keep the language of Windows itself.
- Settings that remember menu items by name (hidden and reordered items, icons) are kept when the language changes.
- **Built-in menu items on custom toolbars.** The custom toolbar editor (Settings → Toolbars → Custom toolbars and menus) has a “+ Menu item ▾” button: any item of the File, Edit, Servers, Tools and Settings menus (including submenus) can be put on your own toolbar or menu. Clicking it does the same as the menu item, even if the item is hidden in the menu.
- **Tabs survive a Windows restart.** Tabs of both panes are saved right after a change (at most once a second), not only when the window closes, and pending changes are written when Windows shuts down or restarts.
- **Folders and files from other programs open in the running Teka.** If the folder is already open in a tab, Teka switches to that tab instead of opening a new one and selects the file (re-reading the folder if the file is new). Otherwise a new tab opens in the active pane of the same window.
- **“Show in folder” from browsers and other programs** (when Teka replaces Explorer): Windows finds the Teka tab with that folder and asks it to select the file. Another file manager that also intercepts “Show in folder” may take these requests instead.
- **Explorer replacement modes and a separate Win+E option** (Settings → Launching and navigation → System): “Don't replace File Explorer”, “Replace for all folders and drives”, “Replace for all but the following folders” (listed folders and their subfolders open in File Explorer). Win+E is a separate checkbox; while Teka is running, Win+E always opens it, even where Windows 11 ignores the registry setting. Special Windows folders (Recycle Bin, Control Panel, Network) always open in File Explorer.
- Fixed: with Explorer replacement on, double-clicking a **drive** opened the program's current folder instead of the drive root; “Show in folder” for a folder not open in any tab opened the folder but did not select the file.
- The split between the two panes is remembered between launches (separately for side-by-side and one-above-the-other).
- **Column resizing works as expected:** a column edge changes only that column, and the columns to its right move with it (before, Name took all free space, so the Size edge shrank Name and the Name edge resized the next column). Until you resize it, Name fills the free space; after any column is resized it keeps its width. Double-clicking the Name edge fits the longest name.
- **System folder names in the Windows language:** Downloads, Videos, Documents and other folders with desktop.ini are shown as File Explorer shows them, in the list, tree, path bar and tabs.
- The “Edit → Undo” item is now a separate entry from the “Cancel” buttons; if you had hidden it in menu editing mode, it shows up again.
