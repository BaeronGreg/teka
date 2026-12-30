# Teka — user guide

**English** · [Українська](DOCS.md)

A two-pane file manager for Windows, written in Rust (egui). The interface is available in English, Ukrainian, Polish, German, Spanish, French and Simplified Chinese.
Portable: a single file `Teka.exe`, settings in `teka.json` next to it (or install it with `TekaSetup.exe`).

**Looking for something quickly?** [GUIDE.en.md](GUIDE.en.md) — what you want to do → where to click, and a map of the settings.

Menu, button and setting names below are given as they appear in the English interface.

## Running and building
- Run `Teka.exe` (portable) or install it with `TekaSetup.exe` — see “Installing and uninstalling” below.
- Building from source: `build.ps1` (Rust with the MSVC toolchain; Visual Studio Build Tools 2022 with C++ and the Windows SDK are required). See [README.md](README.md).
- Code map for developers — [STRUCTURE.en.md](STRUCTURE.en.md); feature plan — [ROADMAP.en.md](ROADMAP.en.md).

## Features (version 0.61)

### Window
- **Folder tree** on the left: Home, Favorites, Desktop, This PC → drives → subfolders, Network, Recycle Bin, Cloud storage, Collections, Libraries, Servers. It follows the folder of the active pane; the order and visibility of the sections are in the settings.
- **Two panes** (or one, F6), side by side or one above the other (Ctrl+F6), with a draggable splitter; the active pane has a coloured line. The panes can be linked to browse together (Ctrl+Alt+L). Several windows — Ctrl+N.
- **Tabs** at the bottom of each pane (or at the top — in the settings): new (`+`, Ctrl+T), close (middle mouse button, Ctrl+W), reopen a closed one (Ctrl+Shift+T), pin, give a name and a colour (right-click), drag to the other pane; optionally two-level stacks.
- **Path bar**: breadcrumbs, `›` next to each part opens a list of its subfolders; a click on empty space or Ctrl+L — type a path by hand (supports `%USERPROFILE%` and the like).
- **Status bar** of a pane: number of folders/files and their size, selection, active filter; in This PC — free space.
- Window size, tabs, favorites and view options are kept between launches.

### This PC
- Drives are grouped: solid-state (SSD), hard disks (HDD), removable, network, optical.
- Columns: name, size, type, free, usage bar (red from 88 %), file system; they can be sorted, moved and hidden.
- Optionally (Settings → File list → Display): drives expand right in the list, the bars show percentages, and a row of drive buttons with usage bars stands above the list.
- Network drives are mapped and disconnected in the Servers menu; saved ones that are not connected are marked.

### File list
- Columns: Name, Size, Type (Windows type names), Modified; click a header to sort (folders always on top, the same order as in File Explorer).
- System file icons (exe/lnk/ico files show their own).
- **Filter** by name with `*` and `?` — the “Search in …” field at the right of the menu bar (Ctrl+Shift+L); Enter — search the subfolders too.
- Hidden files — a toggle (Ctrl+H), shown dimmed.
- Selection with the mouse (Ctrl, Shift) and the keyboard; quick jump — start typing a name.
- Auto refresh: the pane and the tree update by themselves when files change on disk.
- **Choosable columns** (right-click a header or View ▾ → Columns): ordinary ones (name, extension, size, type, dates, attributes, label, path…), dozens of Windows properties (photos, music, video, documents, programs), checksums and custom columns with a formula.
- **Grouping** (right-click a header → Group by): folders/files, type, date modified (Today, Yesterday, This week…), size (Empty, Small…), first letter, label or any column. Click a group to collapse it.
- **View modes**: Details (Ctrl+1), Thumbnails (Ctrl+2), List (Ctrl+3), Tiles (Ctrl+4) — with thumbnails of images, videos and documents; size — menu or Ctrl+mouse wheel; the arrow keys move through the grid.
- **Folder sizes**: rest the pointer on a folder or press Space; for all of them — the ruler button “Folder sizes” (computed in the background, only in the active pane, shown in blue). The status bar includes folder sizes.
- **Folder format** (the “Folder ▾” menu): remember sorting, columns, groups and view for a folder or a folder with its subfolders; make it the default; reset. Without a saved format a tab keeps its own.
- **Select by pattern**: “+” — select (e.g. `*.jpg;*.png`), “−” — deselect; “Select all *.ext” in the context menu.
- **Type-ahead find**: start typing a name — the cursor jumps to it, and the typed text is shown at the bottom of the pane.

### File search (Ctrl+F — the search panel at the bottom of the window)
- **Ctrl+F** (or the Search button, or the Tools menu) opens and closes the panel; the cursor is in the Name field right away, Enter searches, Esc closes.
- **“Search in” follows the active pane**: switch to another pane, tab or folder and the search folder changes with it (for This PC — all local drives). As soon as you remove or add a folder yourself (✕ / “+”; an empty field + “+” adds the other pane's folder), the link is turned off; the link button turns it back on.
- Conditions on the left: **Name** (with history ▾; regular expression, any word, case, ignore diacritics (é = e), partial or whole match), **Text** inside files (regular expression, any word, case, “assume UTF-8”), **Type** (files and folders / files only / folders only + extensions), **Date** (newer than / older than / between / exactly / in the last N days), **Time** of day modified (after / before / between, including across midnight), **Size** (more than / less than / between / exactly; B–GB).
- On the right: several search folders, **In subfolders**, **In archives** (names of files and the text in them inside ZIP, RAR, 7z, TAR; rare formats — with 7-Zip), **Without access prompts** (otherwise the status bar shows how many folders were skipped for lack of access), **Hidden and system**, **Exclude** (by default `$Recycle.Bin\*`, `System Volume Information\*`; a name pattern or a path relative to the search folder), **Indexed search** with Everything (+ your own Everything query), **Show results in**: the active pane / the other pane / a new tab / a collection, **Clear previous results** (otherwise — a new tab or adding to the collection).
- **Refine** — search only among what the active tab shows now (results, a folder, a collection). **Presets ▾** — save/load/delete a set of conditions; **Reset** — clear the conditions (folders, exclusions and history stay). Conditions and presets are kept between launches.
- While searching, the panel header shows a counter, a progress indicator and “Stop”.
- When **Everything** (voidtools) is running, the “Indexed search (Everything)” checkbox is available: names come from its index, the other conditions (size, date, content) are checked as usual. Quick search uses it by itself (Settings → Startup and navigation → File index for search).
- Name — patterns separated by “;” (e.g. `*.jpg;*.png`), part of a name or a regular expression. Text in files — UTF-8, UTF-16 and old encodings that Teka finds out itself; files up to 64 MB, binary files are skipped. “Advanced mode” — AND/OR conditions from the filter library.
- Results appear right away in a search tab with an extra **Folder** column (the path relative to the search location); the status bar shows how many were found and how many folders were scanned; stop — the stop button, F5 — search again.
- Everything that works in a normal folder works with the results: open, copy/move to the other pane, delete, rename (including batch rename), preview, sort, filter, group. “Open containing folder” opens a new tab with the file selected.
- “Back” to the results runs the search again.

### Folder synchronization (Ctrl+Shift+S, the Tools menu)
- Compares the folder of the active pane (on the left of the window) with the folder of the other pane, in the background, with subfolders.
- Files are considered equal if their size and modification time match (2 s tolerance); optionally, files of the same size with different dates are compared **byte by byte**.
- The list of differences: ➕ exists on one side only, ✎ newer on one side, ⚠ conflict (same time, different content, or a folder against a file). Each row shows the size and date on both sides; the newer side is highlighted.
- Modes: **Update right** (new and newer → right), **Mirror right** (the right folder becomes a copy of the left one: differing files are overwritten, extra ones go to the Recycle Bin), **Both ways** (newer files are copied in both directions; conflicts are skipped).
- The action of any row can be changed with a click: skip / ───▶ / ◀─── / delete right / delete left. At the bottom — a summary (how many files and how much data go each way, how many to the Recycle Bin).
- “Swap sides”, “Compare again”. After synchronizing, the comparison runs again by itself; deleted files always go to the Recycle Bin. A folder that could not be read to the end is not synchronized, so that nothing is deleted by mistake.
- Also: a filter from the library, ignoring a difference of an hour or of seconds, saving the task, moving the window into the bottom panel.

### Duplicate finder (Ctrl+Shift+D, the Tools menu)
- Searches the current folder (the path can be changed), optionally with subfolders and hidden files, with a minimum file size.
- Identical **by content** (size, then MD5 of the beginning, then MD5 of the whole file; for large videos the beginning alone can be compared), **by name and size** or **by name**. Files inside archives can be included. Hashes are remembered, so the next search is faster.
- Groups are ordered by how much space can be freed; a group header shows the count, the size and the “extra” space.
- Marks by hand (checkboxes) or automatically — keep the **oldest**, the **newest** or the one **with the shortest path** in each group.
- “Marked to the Recycle Bin” — deletion only to the Recycle Bin; the button does nothing if all files of some group are marked.
- Double-click — open a file; right-click — open, “Open containing folder”, properties.

### Expanding folders and flat view
- **→ / ←** (or the triangle next to a folder) — expand/collapse a folder right in the Details list, indented; any depth. ← on a nested file goes to its folder.
- **Flat view** (Ctrl+Shift+E, Tools or the background menu): all files of a folder and its subfolders in one list with a Folder column; Ctrl+Shift+E again returns to the normal view.

### Labels and collections
- **Color labels** (context menu → Label): seven by default, their names and colours can be changed. Shown as the colour of the name or a dot and on thumbnails; there is a Label column and grouping by label. They are stored in `teka.json` and, on NTFS drives, by default in the file itself too, so they survive renaming and moving by other programs. There are also **status icons** and automatic labels by a filter.
- **Collections** — virtual “folders” with links to files from anywhere: context menu → Collection → “New collection from selection…” or “Add to …”. Collections are shown in the tree (the Collections section; right-click — rename or delete). In a collection Del removes the link, not the file (deleting the file itself is a separate menu item).

### Tools (context menu → Tools, or the main Tools menu)
- **Attributes and dates**: read-only / hidden / system / archive (☑ set, ☐ clear, ▣ leave unchanged), modification and creation time, optionally for the whole content of folders. Can be undone.
- **Create links** (in the other pane's folder): a .lnk shortcut, a hard link, a symbolic link (needs Windows developer mode), a junction for folders.
- **Split a file** into parts `.001`, `.002`… (ready-made sizes: CD, FAT32, e-mail) and **Join parts** back; when a part seems to be missing, it is said.
- **A file in use by another program**: the window names the program, and it can be closed or ended (after a question), then the action retried.
- **List**: a summary of file types (count, size, share, “Select”), export to CSV for Excel, copy the list to the clipboard (pastes into Excel), print (Ctrl+P).
- **Convert images**: another format or size for the selected photos.

### Context menu (right-click, Shift+F10)
- **One combined menu**: at the top — items of Windows and installed programs (NanaZip/7-Zip, “Open with”, “Send to”, File Locksmith, PowerRename, Defender, OneDrive and others), below — Teka's items.
- Teka's items for files: open the folder in a new tab / the other pane, calculate size, “Open containing folder” (in search results), copy/move to the other pane, batch rename, Label ▸, Collection ▸, Tools ▸ (attributes, links, splitting), copy path / names, add to favorites, delete permanently.
- **Empty space in a folder**: the Windows background menu (“New ▸” folder/shortcut/documents/ZIP, “Give access to”…) + “Paste”, “New folder”, View ▸ (mode, thumbnails, columns, sorting, grouping), selection, refresh, search, flat view, List ▸, terminal, favorites.
- **Drives** in This PC and **folders in the tree** — the same: the Windows menu (BitLocker, “Format…”, “Pin to Start”…) + “Open in new tab / other pane”, “Find duplicates on the drive…”, favorites.
- Windows submenus that are filled on the fly (“New”, “Send to”, “Open with”) work.
- Delete and Rename for files and folders in the list are done by Teka itself — with the log, Ctrl+Z and renaming right in the list.
- **Shift+right-click** — extended Windows items (as in File Explorer). **Shift+F10** — the menu from the keyboard (works on drives too).
- By default the menu is compact: a few Teka items at the top, the rest under “More Teka ▸” (the full menu can be turned on in the settings). Which items are shown and in what order is chosen there too.

### Look
- **Menu bar**: File · Edit · Servers · Tools · Settings. On the right — “View ▾”, “Folder ▾”, “Panes ▾” with toggle buttons (tree, thumbnails, preview pane, hidden files, folder sizes, one/two panes) and the **“Search in …”** field (typing filters the active pane; Enter searches the current folder and its subfolders; with Everything — instantly).
- **Toolbar**: Copy ▾, Move ▾, Rename, New folder, Delete ▾, Admin, Archive ▾, Properties, Slideshow, Search, FTP, Terminal, custom buttons; on the right — the state of running jobs and Help. Which buttons are shown — in the settings; buttons that do not fit go to the “»” menu.
- **Favorites bar**: folder buttons (drag a folder onto the bar to add it), “Other favorites ▾”, “Quick access ▾”. Turn it on: View ▾ → Favorites bar.
- **Dragging files**: the left button moves within a drive and copies to another one (Ctrl always copies, Shift always moves); the right button shows a menu with the actions. Files can be dragged out of the window, or held while you switch to another window with Alt+Tab.
- **Themes**: dark, light, as in Windows, black (OLED) and your own (Settings → Interface → Themes and accent). Your own theme can start from one colour; every colour can be changed, photos can be put under the panes, themes can be imported and exported. Ready-made themes with pictures: [themes/](themes/README.md). The right-click menu takes the colors of the theme too.
- **Network drives**: Servers → Map network drive…; saved drives that are not connected are shown in This PC as “not connected”.
- **File → Reopen closed tab** (Ctrl+Shift+T). **Tools**: PowerShell / command prompt in the current folder (also as administrator), Control Panel, Open in File Explorer.
- **Settings** (Ctrl+,): groups and search on the left, “OK / Cancel / Apply” — changes take effect after Apply or OK.

## Version history (what's new)

### What's new in 0.61

- **Printing from the viewer**: Ctrl+P (or File → Print…, or the menu of the right button on a photo) prints what is open in it. A photo as it is shown: turned, mirrored, only the selected area if there is one. PDF pages, slides, texts with the numbers of their lines, Markdown, and Word and Excel files, also without Office: they are printed as Teka draws them, so the pages of Word may break elsewhere. Of an Excel file one sheet or all of them are printed, as chosen in the window; a wide Markdown table is made smaller, and long lines of code go on in the next one; a row or column bigger than the paper is cut off at its edge. HTML and documents that only another program can show are printed from that program.
- **A print window with the pages in it**: Ctrl+P shows them as they will come out. At the right are the printer, the pages (“1-5, 8”), copies, orientation, margins, paper, both sides and colour, as far as the printer can do it; under the pages — the number of the page and the zoom. “Printer properties…” opens the settings of its driver, and the print window of Windows is one press away (Ctrl+Shift+P).
- **The list of files is printed without the browser**: Teka lays out the pages itself: the heads of the columns stand on every page, with the page number at the bottom, and long names go on in the next line.
- “Microsoft Print to PDF” saves any of this as a PDF. While something is being printed, Teka asks before it closes, and an update waits; Ctrl+P in a pane offers to cancel the printing.
- **Archives with a password**: Teka asks for it, and then pictures, documents, the panel (F3), thumbnails, extracting, copying to the other pane, printing and the search work as in any other archive. ZIPs with both kinds of encryption (the old one and AES) Teka reads itself, 7z and RAR with 7-Zip or NanaZip, also when the names of the files are locked. Until now such files could not be opened, and nothing said why.
- The password is tried at once, and a wrong one is told. Teka remembers it until it is closed and does not write it to the drive or into the command line of 7-Zip, where other programs could see it. An archive whose files have different passwords cannot be extracted as a whole yet.

### What's new in 0.60.2

- **Icons of music, programs and archives in a OneDrive folder come at once**: Windows says of their thumbnails “not ready yet” without end, and since 0.60.1 the panel (F3) showed a turning wheel for half a minute. Now the icon is there at once and gives way to the thumbnail if there is one. A photo that takes longer than about four seconds gets its icon meanwhile, too. The wheel no longer turns without end for a damaged PSD, SVG or TGA, a damaged photo in an archive and a file that is gone.

### What's new in 0.60.1

- **Photos are shown instead of the icon of the program that opens them**: in a OneDrive folder Windows makes thumbnails with a delay and gives that icon until then, and Teka kept it. Now a photo on the drive is shown at once, and for one that is only in the cloud Teka waits until its thumbnail is ready, without downloading the file. The same goes for videos and documents: in the panel (F3), the hint, the thumbnails and the properties.

### What's new in 0.60

- **The search looks inside archives**: with “In archives” ticked, Teka also finds text in files inside ZIP, 7z, RAR, TAR and others, not only their names. Conditions about the text in the advanced mode and “Refine” work there too, and so do old encodings. A found file opens like any other (F3, Enter). Files over 64 MB and archives inside archives are not looked into.
- **An archive that could not be read completely is said**: a damaged one, one with a password, and a .tgz when 7-Zip is installed (it shows only a .tar in it). Such archives used to be passed over without a word.
- **Columns of the Recycle Bin and of search results stay there**: after a click on a title the tab took “Original location” and “Date deleted” along into ordinary folders. Tabs that already have them get the ordinary columns back. A format saved for a folder is not changed there either. In return, the order chosen in a collection holds until its tab is closed or goes elsewhere.
- **Files found inside archives are shown in collections**, with their size and date: a search that puts its results into a collection used to hide them. After “Stop” the search says that it was stopped, not finished.
- **Teka does not freeze when a server or a NAS is off**: what the window asks a drive is now read beside it, and an action that has to know waits a second and a half at most and then says “… does not answer”. This concerns collections, labels given by filters, texts and hex in the viewer, properties, the batch rename, extracting, the backups, the settings and paths typed by hand. The window used to stand still for 20 s and more.
- **Collections keep files of a server that is off**: they stay in the list by name, without a size and a date, until the server is back (they used to vanish from it). The files of this PC are shown at once and do not wait for the server. “Reading…” at the bottom says that the list is not complete yet.
- **Labels, status icons and collections go along with renamed files**: with one file, a folder and all that is in it, a batch rename, and with their undoing. A file renamed in a collection used to fall out of it, and its label was gone.
- **Labels by contents or by properties of Windows** come one after another while the folder is open already, and a file that has not changed is not read again.
- **The batch rename asks the drive once**, not with every letter you type, and the renaming itself does not hold the window.
- **Undoing “Move with a filter” leaves no empty folders** where the files had been moved.
- **An encoding chosen by hand** in the viewer is known to the panel (F3) too, and the other way round, until Teka is closed.
- **Very short Ukrainian texts** (“ВІ”, “ЖІ”, “тієї”) in the old Windows encoding are read correctly.
- **The backups window in a narrow window of Teka**: its main button is in view.

### What's new in 0.59

- **Texts in old encodings are read correctly**: Chinese (GBK, Big5), Japanese (Shift-JIS, EUC-JP), Korean, Western and Central European, Greek, Turkish, and old Cyrillic ones (CP866, KOI8-U). Teka finds the encoding by the letters a language uses most. Everything that was not Unicode used to be read in the encoding of your Windows. This works in the viewer, the preview panel (F3), the search for text in files, filters and scripts.
- **You can choose the encoding yourself** when a file does not say how it was written: the button “Encoding” is in the status bar of the viewer and above the text in the F3 panel (the viewer also has View → Encoding). While the window is open, the choice is remembered for every file.
- **The libraries for ZIP and for the settings are updated**: vulnerabilities were found in the old ones. They did not affect Teka.
- **The window no longer flashes white when it opens from the tray**: this happened with “Compatible window output” on while Teka works in the background.
- **Damaged and forged files do not close Teka**: TGA, PSD and DDS pictures, Word, Excel and PowerPoint documents, archives with huge contents. It used to be enough to select such a file or to see its thumbnail.
- **A download from a server stays in the folder you have chosen**, whatever the server calls its files, and “README” and “readme” remain two files. A broken download continues only when the file on the server is the same: an unfinished one is now called “name.number.teka-part”.
- **Files from the internet are marked the way browsers do it**: those downloaded from servers and clouds, and those extracted from an archive with this mark. Windows and Office see it and warn you. Files from a server in your own network come without the mark. A marked document that another program shows opens in the preview only after “Show”.
- **A file opened from an archive or a server is read-only**: it is a temporary copy, and changes in it used to vanish with it. Now the program itself offers to save them somewhere else.
- **Undo**: a batch rename comes back also when folders were renamed together with what is in them. If something cannot be brought back, the rest still is. An undo taken out of the queue can be repeated.
- **Renaming several files does not stop at the first one that cannot be renamed**: the rest get their new names, and Teka says what did not work.
- **Synchronization refuses two folders of which one lies in the other**: “Mirror” could delete the original itself. A folder that something was moved into after the comparison is not deleted.
- **Settings do not vanish in a power cut**: the file is replaced only when the new one is written completely.
- **A settings backup of somebody else does not switch on by itself** event scripts, external decoders and access of other programs: Teka says that it has left them off.
- **An update and a restart as administrator wait** until copying or other work is finished. The file of an update is checked once more right before it is put in place.
- **Command prompt, PowerShell and Terminal** open in a folder of any name and are always those of Windows. A name with a space in `{name}` of a custom button is now one argument.
- **Archives**: the file “nul.txt” and names with a dot at the end are not lost, a ZIP gets its name only when it is ready, and links between folders do not make packing endless. Copying and moving with a filter do not go into such links and say so.
- **In the window of settings backups “Restore…” and the answer to its question are always in view**, also in a low window: they used to be below the edge.
- **Small things**: the checksum column counts a changed file anew; “Apply” in the settings does not bring back what was changed outside the window; the menu for files from different folders says why there are no Windows commands; changing and switching off the password of backups warns about those encrypted already; reading a server in another tab is not broken off.

### What's new in 0.58.1

- **The time left and the speed in the progress window no longer tremble**: the numbers are smooth, change twice a second and stay in their places. 7z archives, which tell their progress in whole per cents, have an even speed and graph too. The time is counted by the speed of the last seconds, so a slow start does not make it too long, and while Teka waits for your answer no time is shown.
- **The progress ring on the toolbar shows the percentage**, and after “Hide” Teka says how to bring the window back: click the ring next to “Help”.
- **The question “File already exists” names the files**, not only how many there are. So does the question before “Undo” when files have been changed since or are the last copies. A changed copy whose original is still there is no longer called the last one.
- **Inside an archive “Delete”, “Move”, “Rename” and “Copy with filter…” say at once that it is read-only.** “Delete” used to ask about the Recycle Bin first and refused after the answer.
- **The language is easy to find in an interface you cannot read**: “Language and scale” in the settings has a globe, and when Teka speaks another language than Windows, the word “Language” too.

### What's new in 0.58

- **The interface in Chinese** (Simplified, 简体中文): Settings → Interface → Language and scale; on a Chinese Windows it is chosen by itself. Translated by novalli1993.
- **Chinese, Japanese and Korean letters are seen everywhere**: in documents, messages and fields you type into. The font used to be loaded only for names of files, and other texts showed empty boxes. The letters now stand on one line with the Latin ones (novalli1993).
- **A double click on an empty spot of the list goes up one level** (optional: Settings → File list → Display). Added by novalli1993.
- **Names in old ZIP archives are read correctly.** When an archive does not say in what encoding its names are, Teka finds it out: Ukrainian, Polish, German, Chinese, Japanese and others.
- **Extracting has a progress window with “Cancel”**, for ZIP with a pause too. Files are put in place only when they are whole: after “Cancel”, an error or closing Teka nothing half-written stays.
- **Equal names in an archive are not lost**: README.txt and readme.txt are both extracted, the second one under a new name. A file of yours with that name is not touched.
- **Archives made by the tar of Windows** show their files at once, not a folder “.”.
- **The preview pane (F3) shows files from archives**, and when a chosen item is not found in the archive, it is said.
- **Files from Linux and macOS with a colon in the name** no longer vanish while extracting: “:” becomes “_”.
- **“Folder sizes” are counted only in the active pane**, the left or the right one: the drive used to be read for both at once. Go to the other pane, and it is the one that counts. What is already counted in the first one stays on the screen, and a folder left half-way is counted on from the same place. If Teka has noticed a change in the inactive pane, the size is counted again when you go there; after changes deep in the subfolders press F5.
- **The progress window no longer covers questions** such as the one about closing Teka.

### What's new in 0.57.1

- **“Erase for good…” erases only what you agreed to.** If the job waited in the queue and a new file came into the folder meanwhile, or an old one changed, it is left alone and named.
- **Files with holes** (disk images, unfinished downloads) can no longer fill the whole drive: only what really takes room is written over. For a compressed file Teka first checks that there is enough room.
- **“Erase free space…” goes on to the end.** Tiny deleted files lie in the table of the drive itself; they used to be written over for 90 seconds at most, and nothing was said about the rest. Now Teka works until there are no places for them left, shows the progress, and says so if something remains.
- **When the old place of a compressed file could not be written over, it is said.** It used to end with “done”.
- **The window is more honest about the limits**: earlier versions of Word documents, OneDrive, ReFS drives, restore points, thumbnails and the search index.
- On memory sticks the whole last cluster of a file is erased, not only the first 4 KB.
- **The window of erasing names the files**, not only how many there are. After “Cancel” it shows that the current file is being finished and the rest is left alone.
- **Teka asks before closing in the middle of its work.** Erasing or copying used to break off half-way without a word.

### What's new in 0.57

- **Who has the file open.** When a file cannot be copied, replaced, deleted or renamed because another program has it open, Teka shows which one. There you can **close** that program (it asks about unsaved work itself) or **end** it at once: Teka asks first, because unsaved work is lost. Services and parts of Windows itself are left alone. When the file is free, the window says so; then press “Retry”.
- **The tree does not jump between the panes.** A click on the other pane only moves the mark, if its folder is in view. The tree moves when a pane goes to another folder.
- **Joining parts warns about an incomplete file**: when the last part seems to be missing, or one is shorter than the others, it asks first. When a part in the middle is missing, the menu item no longer vanishes but says which one.
- **Columns in the colour of the names**: Settings → Interface → List font → “Type, date and the other columns in the same colour as the names”.
- Ctrl+Z no longer asks about “the last copy” when several files of one name were copied and the originals are there.

### What's new in 0.56.5

- **Files of the same name are no longer lost.** When, for example, two `DSC_0001.jpg` were moved together from different folders, one could be written over the other without a question. Now Teka asks about each, and a replaced one goes into the Recycle Bin. Where there is no bin, it says that the existing file has just been moved by this same action and is the last one.
- **The same folder by two addresses** (`Z:\docs` and `\\server\docs`): moving it “into itself” touches nothing. It used to destroy the file.
- **A folder that could not be read no longer passes for a copied one**: it is named in the window “Not everything was copied”. The same for packing and uploading to a server.
- **Synchronization**: “Mirror” does not delete an extra folder as a whole when there are hidden files in it, or files that do not pass the filter, and does not put a file in place of such a folder.
- **Ctrl+Z warns about the last copy.** If the original has been deleted or changed after copying, unpacking or packing, Teka first says that it would take away the last copy, and asks.
- **“Cancel all” stops a move within a drive too**: the rest of the files is no longer replaced.
- **Ctrl+Z notices what was changed right after the action**, even within a fraction of a second, and asks before taking the changed file away. A date in the future (a camera with a wrong clock) no longer brings up a needless question.
- **A moved file does not stay in two places without a word.** Read-only files move to a network folder and from it, and Ctrl+Z brings them back without a second copy. When a file is in use by another program, Teka asks before copying; when the original cannot be deleted, it says so.
- **Smaller things**: joining parts says which one is missing; after an error in copying with a filter the rest can be undone; Ctrl+Z notices an old file put into a folder just made, and says when it could not check everything in time; thousands of small files are copied faster; “Retry skipped” does not ask about a copy that Teka itself has just made; Enter in the question before Ctrl+Z takes nothing away; Escape closes the window “Not everything was moved”; replacing a read-only file in a network folder no longer ends with “Access denied” and leaves no extra files.

### What's new in 0.56.4

- **The search for duplicates deletes only real duplicates.** Right before the deletion every file is compared byte by byte with the copy that stays. When it has changed since the search, is in use, or the other copy is gone, Teka leaves it alone and says so. Even a changed file used to be deleted. Ctrl+Z brings back what went to the Recycle Bin.
- **Synchronization does not touch what has changed since the comparison**: such files are skipped and compared anew.
- **Where there is no Recycle Bin, Enter pressed out of habit after Delete erases nothing**: “Delete permanently” has to be clicked. Duplicates found by name only come with a warning that their contents may differ.
- **After “Delete permanently” Ctrl+Z says that it cannot be brought back**, and does not take up an older action. The question before an undo names the action.
- **Deleting a file in use** asks in a window of Teka: retry, skip or cancel. A window of Windows used to open.
- **Undo does not touch what has not been copied.** When a folder of the same name stood in the place of a file and the copy failed, Ctrl+Z moved that very folder to the Recycle Bin. Now it stays, and Teka says plainly that there is a folder here already.
- **A folder moved to another drive only in part** (one file was in use) is put together again in its old place by Ctrl+Z.
- **A link to a folder is copied** as an ordinary folder with all its contents; it used to be “Access denied”. A link that leads back into the same folder does not start an endless copy.
- **Questions no longer hide behind the window of the copy.** “File already exists” and “Could not copy” always lie on top, and every button can be reached. When a file is in use, the one that is in use is named.
- **Synchronization copies the way ordinary copying does**: with the progress, a pause and the question “Retry or skip” about files in use, without windows of Windows.
- **A link to a folder or a file can be told at once**: an arrow on the icon and the type “Link to a folder”. When it is deleted, Teka says that what it points to stays.
- **Another extension is asked about**, as in Windows: the file may no longer open after it.
- **The Recycle Bin**: “Restore” now stands in the menus “Edit” and “Delete” too, not only in the right-click menu.
- **Smaller things**: “to the other pane” is inactive with one pane; the words of several scripts are shown together, not only the last ones; buttons for what cannot be taken back are red in the viewer and in erasing free space too.
- **The old file does not vanish even when the drive has no room.** If you press “Copy anyway” and the writing breaks off, the file to be replaced stays in its place: the new one is written beside it and takes its place only when it is whole. The same goes for drives without a Recycle Bin.
- **A warning before the replacement, not after it.** When the old file does not fit into the Recycle Bin, or there is none (a memory stick, a network folder, a server), “File already exists” says plainly that it cannot be brought back. “For all” does not cover such files without a consent of its own. The same warning stands in extracting, downloading and synchronization.
- **Deleting and Ctrl+Z where there is no Recycle Bin** ask in a window of Teka, not in one of Windows, and always say that the file will be gone for good.
- **Smaller things**: in a low window “File already exists” scrolls, and “Cancel all” can always be pressed; the buttons of actions in the synchronization are of one width and no longer stick out of their column.

### What's new in 0.56.2

- **A replaced file is no longer gone for good.** Copying, moving, extracting an archive and downloading from a server put the old files into the Recycle Bin, and Ctrl+Z brings them back. When the drive has no bin or the file does not fit into it, “Undo” says plainly which old versions are missing. When a moved folder has been merged with an existing one, Ctrl+Z takes back only what came.
- **Dragging moves the files within a drive**, as in Windows, and copies them to another one. Ctrl always copies, Shift always moves; the mark by the pointer shows which. Files from other programs are copied, as before.
- **The black (OLED) theme is truly black**: the settings, the search, the log, dialogs, menus and titles of windows are no longer dark grey, and fields and buttons are well seen on the black.
- **“Delete for good” asks in a window of Teka**, in the colors of the theme and the language of the program, not in one of Windows.
- **“File already exists”**: the box “For all further conflicts” can be ticked now (only Shift worked before).
- **A stopped copy can be taken back**: Ctrl+Z removes the files that had been copied before “Cancel all”. While a copy is going on, Ctrl+Z no longer takes back the action before it.
- **A synchronization can be taken back**: it stands in the log, and Ctrl+Z brings both folders back as they were. Before it deletes, Teka asks and names the files, and replaced files go to the Recycle Bin first (they used to be gone for good).
- **Ctrl+Z brings back what was deleted to the Recycle Bin.** And when you have already changed a copied file, Teka asks before taking it away.
- **A damaged file with the settings no longer resets everything**: Teka keeps all that can be read, says what could not be, and offers the backups.
- **Scripts**: the examples “Photos → other pane” and “Large photos → other pane” copy only what is selected (all when no photo is), several copies in a row are taken back by one Ctrl+Z, and an example of an event goes behind your text, not in place of it.
- **“Restore” in the Recycle Bin** says what has been restored.
- **The quick filter takes several patterns** separated by “;” (`*.zip;*.7z`), and a filter set by a script works at once.
- **Escape closes** the synchronization, the search for duplicates and the settings (when nothing has been changed in them).
- **The button “Slide show” starts the show at once.** The column “Folder” no longer stays in a folder after a search.
- **Small windows and a scale of 125–150 %**: batch rename, keyboard shortcuts and properties fit or scroll, and the address no longer covers the “Home” button.
- **Less silence**: an empty condition of a filter cannot be saved, a button without a program says what it lacks, and after “Status icon” it is said where to see it.
- **Word and Excel documents in the viewer no longer flash white** while turning over files.
- **Messages stand at the bottom in the middle, whole**, not cut off on the toolbar, and the buttons no longer jump because of them. When an action has been undone, it is said.
- **A name that cannot be used stays in the field**: after “Lake: what?.jpg” it is enough to correct it.
- **The viewer**: the arrows lead out of a presentation to the next file; the size in the status line turns with the photo; after “Crop and save” the new file is in the counter.
- **Excel tables**: the seams between colored cells no longer tremble while scrolling.

### What's new in 0.56.1

- **Excel sparklines with all that Excel has**: marks of the highest, the lowest, the first and the last point, the axis, a scale of their own or one for the group, the thickness of the line, empty cells, the direction from right to left. Until now only points below zero and all the markers were drawn.
- **“Erase for good…” names the drive correctly.** For a letter made by the `subst` command the window said “This looks like a memory stick”. Now it looks at the real drive behind it, and has words of its own for a folder on the network and for a drive that does not say what it is.
- **A comma in numbers with a fraction**, in the languages that use it, where a point was left: the loading time of a photo, the time in the log of operations, the percentage on the bar of a drive.
- **While files are dragged from File Explorer or a browser, their picture stays under the pointer over Teka too**: there used to be an empty frame. With Shift it says that the files will be moved.
- **The window “Settings backups” fits into a low window** (a laptop with a scale of 150 %, for instance): the page scrolls, and the button at the bottom is no longer cut off.
- **A narrow window of Teka** (half of the screen at a scale of 150 %): “Find” and “Refine” are no longer hidden beyond the right edge of the find panel, and the wide windows — synchronization, batch rename, filters, properties, duplicates, backups — can be scrolled sideways.

### What's new in 0.56
- **Pictures, links and attachments straight from a browser or a mail program.** Drag them onto a pane, a folder or a tab, and Teka saves the file there. Until now it took only files that were already on a drive. A link from a page becomes a `.url` shortcut. “Paste” (Ctrl+V) works the same way for files copied in a mail program or a remote desktop. If the name is taken, Teka asks; “Undo” removes what was saved. It is always a copy, also with Shift: the letter stays in your mail. The files get the Windows mark “from the internet”, as after a download.
- **“Erase for good…”** (the “Delete” menu of the toolbar, “Tools”, and right-click → “Tools”): the contents of the files are overwritten with random data, and only then the file is deleted, not to the Recycle Bin. Checked in the raw bytes of a disk: nothing of the erased contents is left there, while after an ordinary deletion they lie untouched. Teka pushes the names of the erased files out of the logs of the drive, so erasing takes a few seconds longer. For files compressed by Windows the places where their contents lay before are overwritten too: Windows asks for administrator rights for that. The window says how many files will be erased and what an SSD or a memory stick means, and asks for a check mark of its own; Enter does nothing in it. Left alone: what a link leads to, files with several names (hard links), files whose contents are only in the cloud, folders of Windows and of programs, and whatever appeared or changed after you agreed. Copies elsewhere are not erased: earlier versions of documents in the free space, backups, restore points, thumbnails. The operation log keeps only the number, no names.
- **“Erase free space…”** (“Tools”, and right-click on a drive): fills the free space of the drive with random data and gives it back at once, so that what was deleted earlier cannot be brought back. There are progress, pause and cancel; the space comes back however it ends. On an SSD this is usually needless, and the window says so.
- **The copying window opens only when there is something to look at**: not during the question “replace or skip”, and not for a copy that is over in a moment. It used to appear at once and flashed with small files.
- **All errors are in the language of the program**, not in the words of Windows or of a library: files, archives, updating, installing, clouds, SFTP, scripts. A rare error Teka does not know has a number to look it up (“Windows error 1234”). What a server itself has answered stands in quotation marks. The message about refused administrator rights was still in Ukrainian in every language.
- **Excel tables with charts, pictures and shapes.** The viewer of Teka draws them in their places over the cells, and a sheet that is only a chart is shown whole. A chart of a rare kind (a map, a waterfall) is marked by a frame with a word.
- **Conditional formatting in tables**: colour scales, data bars, all the icon sets, rules such as “greater than”, “top 10”, “duplicates”, “contains text”, and formulas. A rule with a function Teka does not know changes nothing.
- **Turned text in tables**: upright, sloping (with the borders and the fill of the cell, as in Excel), and letters one under another.
- **Old Office files — `.doc`, `.xls`, `.ppt` — without other programs**, like the new ones: in the viewer and in the F3 panel. Documents of Word 97–2003 with styles, lists, tables, notes, pictures and text boxes; workbooks of Excel 5–2003 with formatting, charts, shapes and conditional formatting; shows of PowerPoint 97–2003 with their master, shapes, tables and numbered lists. Of documents of Word 6 and 95 only the text is seen. If you prefer the preview of Office, as before, choose it: Settings → Viewer → Photos and documents.
- **What is not shown is said.** When a sheet has something Teka does not draw (a chart of a newer kind, a 3-D chart, a rule it does not understand, buttons), “Not everything is shown” stands at the bottom; point at it or click it to see what is missing. In Word documents the same line stands at the end: shapes, charts, headers and footers.
- **Sparklines** — the small charts inside of Excel cells: lines, columns, win and loss.
- **Settings backups can be encrypted with a password.** Tick “Encrypt with a password” in the “Settings backups” window; for automatic backups the password is set once: Settings → System → Reset and backup → “Encryption of backups”. It is meant for backups kept in the cloud or on a USB stick. When backups without a password are left in the folder, Teka says so and encrypts them if you wish; before restoring an open one it warns that somebody could have changed it. A backup cannot be restored without its password, so write it down. The `teka.json` Teka itself uses on this PC is not encrypted. Off by default.
- **Installing for all users of the computer.** A new check box in the installer: the shortcuts and the entry in “Installed apps” are shared, while everybody has settings of their own. It needs a folder in Program Files and the permission of an administrator, asked once. Uninstalling is for all too and takes the traces of Teka out of every account: otherwise folders would no longer open for somebody who had replaced File Explorer with it. Without a window — `TekaSetup.exe --install --silent --all-users` as an administrator.
- **“Installed apps” shows the new version after an update**: until now the version installed first stayed there.
- The installer window fits its height to the language.
- **Row numbers and column letters no longer lie over one another** while a table without frozen rows is scrolled.
- On PowerPoint slides the legend of a chart of points shows its real mark, and the legend of bars stands in the same order as in PowerPoint.
- **The right-click menu has the colors of the theme.** Windows itself draws this menu, in grey or in white, so it did not fit the black theme or your own one. Now it, its submenus and the menu of the icon by the clock have the same colors as the menus of Teka. To switch it off: Settings → Interface → Themes and accent → “Windows menus in the colors of the theme”. It also no longer flashes white when it opens.
- **The “Duration” column is among the music too** (Columns → Music), not only among the video; the same in the conditions of filters.

### What's new in 0.55.1
- **Help → Report a problem.** Opens a short form on GitHub with the versions of Teka and Windows already filled in: you only say what happened. The same button is in the crash log, and “Report on GitHub” beside an entry adds that entry to the form. Nothing is sent until you press “Create”.
- **The translation of Teka has been checked completely.** In other languages these stayed Ukrainian: “Editing menus” and “Defaults” while customizing menu items, the names of the fields in “Change properties” of the preview pane, the sample file beside the formula of a custom column. Now Teka cannot be built when one of its texts is shown without a translation.
- **“Customize menu items” is tidier**: the keys stand in one column, the chosen item is highlighted across the row, “Up”, “Down”, “Done” and “Defaults” look like buttons, and submenus stand in line with the items.
- In the menus “Columns”, “Sort by” and “Group by” the chosen item is marked as in the other menus; in the settings the “?” no longer covers the end of a long text.
- **Shift while dragging from another program** (File Explorer, the desktop) now moves the files; Teka always copied them.
- “Paste” says so when there are no files in the clipboard.
- **Labels can be read in the light theme**: names of files with a yellow, orange or green label are darker on white.
- **Errors of copying in your language**: the file is in use, the disk is write-protected or full, the network connection was lost, the path is too long. Windows gave some of them in English.
- Check marks, the badges “larger” and “newer” and the number of dragged files are white on blue, like the main buttons.
- **The search in the settings** finds seven more pages by words about them in other languages, such as “backup” or “overlay”.
- **The shortcut of the program** in the Start menu and on the desktop, and the entry in the Windows list of programs, are named in the language of the program after an installation, also a silent one (winget).

### What's new in 0.55
- **Explanations when you ask for them.** The grey paragraphs of the settings are behind a small “?” beside an option or a title: point at it to read, or click it to keep the explanation open while you type. Only warnings and states are always seen. The same marks are in the windows for connecting to a server, batch rename, synchronization and network drives.
- **“Duplicate search” is narrower and clearer**: the conditions stand one under another, the folder can be chosen with a button, “Search” is highlighted (or Enter in the folder field), and the window keeps its width after a search.
- **Main buttons are easier to read**: white text on a darker accent instead of black on blue.
- **Moving GIFs in Markdown.** Only those in view move.
- **The photo viewer can keep the size of its window**: View → Keep the size of the window, or Settings → Viewer → Photos and documents. The photo is fitted into the window, and the size is remembered. By default, as before, the window takes the size of the photo.
- **“More thumbnails” instead of “External decoders”** (Settings → Viewer): a frame of a video, rare pictures, drawings of Illustrator and CorelDRAW are turned on by a check mark. Teka finds the free program needed (ffmpeg, ImageMagick, Inkscape) on the computer by itself. Videos are still opened by the player.
- **All lists of the settings look the same**: a check box at every row, one for all, and under the list “Add” and “Remove selected”. So are folder formats, aliases, file types, custom buttons, columns and toolbars, the exceptions for File Explorer and the folders of the index.
- **Settings for experienced users are together in the group “Advanced”**: custom buttons and scripts, events, custom columns, folder aliases, cloud storage, access for other programs.
- **Custom toolbars with icons**: every name on them has the icon of its command, and the settings show the toolbar as it will look.
- **No path has to be typed**: fields for a folder or a program in the settings have a button for choosing it.
- **Custom buttons, columns and file types** are shown as cards: the fields stand in line, the whole name is seen, and ready examples are in one menu.
- The settings window no longer changes its width from page to page.
- NanaZip is no longer listed a second time as “7-Zip”.
- The settings page “Context menu” no longer slows the whole window down, and its lists are higher.
- Shorter and clearer names of the options in batch rename.

### What's new in 0.54
- **Documents without other programs.** Teka now shows PDF, Word (`.docx`), Excel (`.xlsx`) and PowerPoint (`.pptx`) files itself, in the viewer and in the F3 panel. Until now only the preview of another program (Microsoft Office, PowerToys) showed them, and without one the file opened outside Teka. At the top: zoom, the number of the page and the dark look; in Excel, sheets and cells; in PowerPoint, going through the slides, also on the full screen.
- **Who shows a document is your choice**: Settings → Viewer → Photos and documents, for each type: Teka, the preview of another program, or a separate Windows program. At first Word and Excel files are shown by the preview of another program if there is one: it is more exact.
- Teka’s own view of Word files is made for reading and is not an exact copy of the page; in Excel files charts on a sheet, colour scales and turned text are not shown yet; files with a password are opened only by their own program; text in PDF and PowerPoint cannot be selected; the old `.doc`, `.xls` and `.ppt` still need another program.
- **The dark look of PDF files**: big letters of headings no longer have black spots.
- **No file is replaced silently any more.** Renaming (F2, the tree, the path bar, the viewer, batch rename) to a name that is taken destroyed the other file with that name; now Teka refuses and says why. Copying from an archive, from a server and to a server into a folder that already has such files asks first.
- **Buttons of the menu bar have room around their names.** The highlight under the mouse looked cut off at the letters; the parts of the path are a little wider too.
- **Drive buttons look better**: the letter in the middle, a full track under it that shows how much is used, and the open drive clearly marked.
- In a narrow window the menus on the right no longer cover *Settings* in languages with longer names.
- **The “Connect to a server” window has a new layout**: kinds of servers in an even grid of buttons, names of fields in one column, the port beside the server, room between the groups. WebDAV is now one choice with an HTTPS check box.
- **Pages of the settings are laid out better**: an explanation stands under its own check box, choices no longer run together, buttons and lists have an outline. The distances are those of Microsoft for Windows 11. Labels are set on one page instead of two.
- **All dialogs and tool windows have the same distances** as the settings: room at the edges, fields and buttons of one height, check boxes in one column.
- **Markdown in the viewer looks new**: tables with lines and of the right width (without other programs the columns were squeezed to a few letters), real bold text, pictures lying beside the file, links to headings, to files beside it and to sites. Pictures from the internet are not loaded.
- **The buttons of questions name the action**: “Delete”, “Replace”, “Copy”, “Empty Recycle Bin” instead of “Yes”.
- A taken name in the dialogs for renaming, a new folder, file or collection: the dialog stays, says why, and the new name can be typed at once.
- Shift+Enter on a PDF or an Office document for which Windows has no preview says so and offers to open the file with the usual program instead of showing bytes.
- The search field of the menu bar has room around its text.
- **The question before the Recycle Bin is asked everywhere**: also for folders in the tree, in the path bar and for marked duplicates. Deleting and renaming in the tree now go into the log.
- A pane follows a folder that was renamed instead of saying it could not be opened. What was cut is not lost if the question before moving is answered “No”.
- **Esc closes an open list first**, not the whole dialog or the search panel.
- The manual and the code map have been checked against the program and brought up to date.

### What's new in 0.53
- **A menu of the right mouse button in the photo viewer**, also in full screen: fit to the window, actual size, full screen, slide show, rotate, flip, copy the picture or its path, *Open with ▸*, show in the folder, wallpaper, rename, Recycle Bin, properties. With an area selected there is also *Crop and save*.
- While a menu of the viewer is open, the slide show waits, the wheel does not turn to another photo, and Esc closes only the menu. Before, Esc closed the whole viewer.
- *Ask before moving to the Recycle Bin* now works in the viewer too: it used to delete without a question.
- **Explorer replacement covers more programs.** Some programs, for example Steam with “Browse local files”, ask Windows for the commands “open” or “explore” by name, and such folders still opened in Explorer. Now they open in Teka too, and so do drives, This PC, the Recycle Bin, Network and computers of the network (`\\server`). If another program has its own command there, it is left alone.

### What's new in 0.52.2
- **All dialogs look and work alike.** The main button is coloured and stands at the bottom right, next to *Cancel*; every window of this kind has a cross; buttons, fields and empty check boxes have an outline and are easy to see. Enter presses the main button, Esc closes the window (also backups, the crash log, updates and the filter library).
- **Wrong input is explained in the dialog itself**, and the dialog stays open. Before, connecting without a server name or with a wrong port closed it together with everything typed; the name of an archive could contain characters Windows does not allow.
- **A tab shows new files as soon as you go to it.** Only the folders in view are watched; a file that came while another tab was open (received from a phone, downloaded) was missing until F5, also when Windows opened the folder.
- **Tabs of a drive that is not there keep their folder.** If a stick was taken out, or a drive was not ready when Teka started with Windows, such a tab turned into *This PC* for good. Now it waits and opens the folder when the drive appears.
- **Teka no longer crashes** when a negative or a huge number of days is typed in *Select by conditions*, *Copy with filter* or a filter.
- **Attributes and dates**: only what you have changed is applied. With *Also for the contents of selected folders* the other attributes of the folder (hidden, system, archive) were forced on all files inside. One click on an empty box now sets it; the names of the attributes are translated.
- In *Select by conditions* the cursor stands in the name field at once. Enter on a focused *Cancel* cancels in *Connect to server* too, instead of connecting; in *Copy with filter* Enter works in every field.
- **Tab stays inside an open dialog** and goes around it: fields, the main button, *Cancel*. Before, it went on to the menu and the panes behind, and *Cancel* came before the main button. A click beside an open dialog no longer reaches the panes behind it.
- The installer no longer flashes white when it opens.
- The installer: *Done* stands at the bottom, not in the middle of the window.
- **Uninstalling asks for the permission of an administrator first.** Before, answering *No* left the program in place but removed it from *Installed apps*.
- Splitting a file refuses to make more than 999 parts.
- *About* tells the truth: files have long been copied by Teka itself, not by the windows of Windows.
- Names in questions stand in the quotation marks of the language; the colours of synchronization can be read in the light theme.

### What's new in 0.52.1
- **If the window flickers or blinks**: the installer and the window of the first start now have a checkbox that turns on “Compatible window output”. Before, one had to find it in the settings while the window was flickering.
- **Settings → Toolbars → Keys**: click a command, and the buttons below the list act on it: *Change*, *No key*, *Default*. They are always in sight; the “✕” in every row is gone.
- **Duration of animations** now applies to the folder tree and the preview pane too, not only to folders.
- **The folder tree always stops at the open folder.** With folders holding thousands of subfolders, or on a slow disk, it could fly past, and the names could stay cut off on the right.
- **Search (Ctrl+F)** and *Save layout…* select the previous text: what you type replaces it instead of being added to it.
- The button *Two panes* no longer turns the second pane off when both are open.
- *Command Prompt here* opens in a network folder (`\\server\folder`), and the consoles started as administrator open in a folder on a network drive. Before, they stayed in `System32`.
- Screen readers find files in the thumbnail, list and tile views.
- Hints name the full path to a settings page, for example *Settings → Toolbars → Keys* in the list of keyboard shortcuts; some of them led to a page that has moved.

### What's new in 0.52
- **An assistant may change files, if you allow it** (*Settings → Advanced → Other programs and assistants → Allow assistants to change files*, off by default). An assistant connected through MCP can then open a folder and select files in the window, create a folder, rename, copy, move and put files into the Recycle Bin.
  - Before every change Teka shows what is to be done, with full paths, and waits for *Allow* or *Refuse*; without an answer the request is refused. The question can be turned off for an assistant you trust completely.
  - An assistant cannot replace an existing file or delete for good. The folders of Windows and of programs, autostart, network addresses and Teka's own files are closed to it, also when the question is turned off. If Teka runs as administrator, assistants change nothing.
  - Everything is written to the operation log. Ctrl+Z takes back everything except the Recycle Bin; from there files are restored by hand.
  - A file too big for the Recycle Bin is not touched: Windows would delete it for good.
- **Undoing a move** is done by Teka itself, without the copy window of Windows.
- **F2, Delete and other keys work beside the synchronization window.** With synchronization in the bottom panel they did nothing at all; with a separate window of synchronization or duplicate search they now work after a click on the file list (#15).
- **The bottom panel no longer covers the files**: with synchronization in it, it grew until only a strip was left of the lists.
- The windows of synchronization, duplicate search and the filter library open in the middle, not in the corner over the menu.
- **Converting images**: photos taken upright are converted in a fraction of a second; a large one could take minutes. Photos with wide colours (iPhone, Adobe RGB) no longer come out pale.
- **Photos turned and mirrored at once** (rotation 5 and 7 in EXIF) were shown upside down.
- **JPEG XL**: colours follow the profile of the picture.
- **Your own translation of Teka** (*Settings → Interface → Language and scale → Your own translation*). Choose a language and press *Create a file*: Teka makes a text file with the original, the English text and a place for the translation side by side.
  - Translate as much as you like: the rest stays in English, and the page shows how much is done.
  - A saved file is shown at once, without a restart. A line that has lost a part such as `{name}` is named with its number and shown in English.
  - A built-in language can be corrected in the same way: only the lines you fill in are changed.
  - After an update of Teka *Add new lines* puts the new texts into the file; your translation stays.
  - Files are in the folder `lang` beside the settings. To share one, give the file to another person, who puts it into the same folder.
- Languages written from right to left (Arabic, Hebrew) are not supported yet.
- **Installer window**: everything fits in German and French; before, the text was cut at the edge or lay over the buttons.

### What's new in 0.51.2
- **No more Ukrainian texts in other languages.** All texts were checked, on the screen and in the code, and those missing are now translated into English, German, Spanish, French and Polish: the list of keyboard shortcuts, “counting…” in the copy window, grouping, filter fields and attributes, precision of the duplicate search, examples and errors of custom columns, errors of scripts and of PSD/TGA files, the help on Rhai, the header of the operation log and others.
- The crash log is always written in English, so that it can be sent as it is.
- Batch rename fits into a low window, its hint is no longer cut off; the names of the settings pages are shown in full.
- Menu items that are on are marked with a neat tile around the icon instead of a dark square right at its edges.

### What's new in 0.51.1
- **All scroll bars look the same**: in the folder tree, lists, documents, settings and dialogs. They have a place of their own and no longer cover names when the pointer is over them.
- **No needless bars.** The folder tree showed a bar over its whole height when everything almost fitted, and a list showed one at the bottom for the sake of a few pixels; now the “Name” column gets a little narrower instead.
- **Less load with several windows**: with the folder tree open in two windows Teka could redraw them without end and keep the processor busy.

### What's new in 0.51
- **The viewer opens on the monitor where you closed it last**, photos and documents alike, also after Teka is restarted. If that monitor is no longer connected, Windows chooses the place as before.
- On any monitor the viewer window now stays within its edges and grows from its centre; before, this worked on the main one only.
- **More picture formats in the viewer and thumbnails**: PCX, PPM/PGM/PBM/PNM/PAM, QOI, Radiance HDR, Krita (KRA), OpenRaster (ORA), Apple icons (ICNS), cursors (CUR), JPEG XL, and more DDS textures (uncompressed, half floats, BC4 and BC5). Raw photos: CR3, CRW, NRW, RAF, PEF, SRW, SR2, SRF, RWL, 3FR, IIQ, MRW, ERF, KDC, DCR, MEF. Raw photos need the decoder that comes with Windows 11; JPEG XL — the free “JPEG XL Image Extension” from the Microsoft Store.
- **Progressive JPEGs open faster**: Windows decodes this kind, common on the web, slowly; Teka now uses another decoder for them.
- **Icons show their largest picture**, not the first one; some ICO files that did not open now do.
- **Commands for other programs** (off by default: *Settings → Advanced → Other programs and assistants*). Scripts, AutoHotkey or Stream Deck can ask Teka what is open and selected, open a folder and select files; the answer is JSON:
  - `Teka.exe --state` — the panes, their tabs and the selected files of every window;
  - `Teka.exe --open <path> [--pane=left|right|active|other] [--new-tab]` — open a folder; a file is shown in its folder, not run;
  - `Teka.exe --select <path> <path> …` — select files of one folder.
  - Exit codes: 0 — done, 1 — wrong path or option, 2 — Teka is not running, 3 — turned off in the settings, 4 — no reply. In a PowerShell script read the answer through a pipe or a variable: `$s = & Teka.exe --state | ConvertFrom-Json`.
- **MCP server for AI assistants** (`Teka.exe --mcp`, off by default, on the same page). An assistant sees what is open and selected, lists folders and searches for files. Read only: it cannot change, open or delete files, does not get their contents, and network addresses are not allowed. The page has a button that copies the settings for the assistant.

### What's new in 0.50.5
- **Folder synchronization always opens its window**: with the same folder in both panes it only showed a line at the top, which was often cut off. Now both folders can be chosen in the window itself.
- **The synchronization window can be resized**, and a wider window gives its width to the file names.
- **Synchronization deletes only what is surely extra**: a folder that could not be read (a disconnected drive, no access) is skipped with a warning; before, “Mirror to the right” took it for empty and offered to delete everything on the other side. The same goes for files that are hidden or filtered out on one side only.

### What's new in 0.50.4
- **The folder tree is no longer thrown to its beginning**: 0.50.3 broke scrolling past a folder that also stands higher in the tree, such as your user folder, which is “Home” at the top. The arrow keys in the tree go past such folders as well.
- **The favorites bar shows the folders' own icons**, also in its menus; before, every folder was yellow.
- **The title bar follows the theme at once**: after switching to the black theme it stayed grey until the next start.
- **Label and status names are translated** in all languages; they were shown in Ukrainian in some menus.

### What's new in 0.50.3
- **The folder tree scrolls to the end and stays there**: if a folder stood in the tree twice (Downloads on its drive and in Libraries) and was expanded in one place, its rows vanished as soon as they left the view, and the tree was thrown back.
- **The tree knows where Google Drive is**: when a tab with a cloud or a server is open, the tree goes to its row and highlights it. Before, the branch of the last folder could vanish, and the tree stopped anywhere.
- **Nothing moves when folders appear or vanish above**: the rows you are looking at stay in their place. A branch with thousands of folders opens at once, without a run through all of them.

### What's new in 0.50.2
- **New ▸ on servers and in clouds**: a folder or a text document, with a right click on an empty place or on a file. The menu of Windows does not work there, so Teka has its own.
- **The names in the folder tree are not cut any more**: after a visit to a deep folder the tree stayed moved sideways, and the names on the left were cut. Now it goes back by itself, and a thin bar at the bottom moves it when names do not fit (Shift + wheel too).
- Operations on servers and in clouds are no longer called “FTP”.

### What's new in 0.50.1
- **Dark documents**: Word, Excel and PDF can be shown with light text on dark — View → Dark document in the viewer or the D key; also in Settings → Viewer. Links stay blue, red stays red, photos stay as they are; in the black (OLED) theme the page is pure black, and own themes give it their background. Off by default. Needs Windows 11.
- **One scroll bar for all documents**: Word, Excel and PDF have the same bar at the right edge of the viewer. Before, each had its own, and Word's stood in the middle of the window.
- **New ▸ in the menu of files too**: a text document, a Word file, a folder — with a right click on any file, not only on an empty place, which a full folder does not have. The new file is selected, and you can type its name at once.
- **An open viewer no longer loads the processor**: with any photo or document open, Teka kept painting without a stop and took more than one processor core. Now it takes nothing while you are just looking. The same is fixed for the second windows of Teka.
- **The folder tree does not jump**: when you open a folder that is already in view, the tree stays where it is; before, it put the folder in the middle at every step.
- **The tree scrolls to the end after a click on a folder or the arrow keys**: before, it kept returning to the selected folder.
- **The window keeps its size on a monitor with another scale**: if the second monitor has, for example, 125 % and the main one 100 %, Teka grew by a quarter at every start.
- **A folder passed to a running Teka is not lost** when the second launch ends very quickly.

### What's new in 0.50
- **Archives are much faster**: extracting 2,000 selected files from a ZIP of 60,000 takes 0.5 s instead of 10; packing photos into a ZIP — 0.05 s instead of 2.4 (JPG, PNG, MP4 and other compressed files are no longer compressed a second time); packing many small files is about 3 times faster and extracting up to 4 times (several threads, on SSDs).
- **Photos in 7z turn without waiting**: the photos of a folder are read in one pass, not each from the beginning of the archive. Going through 27 photos of a 114 MB archive takes about 5 s in all; before, a single one took up to 2.7 s.
- **Word, Excel and PDF no longer stop the window**: a document opens in the background, and Teka stays responsive. Before, the window stood still for up to 1.4 s, and for another 0.4 s on every step to a document in the viewer.
- **Documents change without flashing**: before, a PDF or a Word document was painted before your eyes — a black background with a small square in the corner, a white page, then the text. Now the previous document stays until the next one is ready.
- **A document opened again is there at once**, in about 0.04 s: Teka remembers how it looked and puts the live document in its place when it is ready. The pictures are kept only in memory (up to 64 MB) and are gone when Teka closes; a changed file is read anew.
- **Documents in the preview pane do not twitch**, and menus that open over a document are visible.
- **Files in a ZIP keep their dates**: in archives made by Teka every file was dated 1 January 1980.
- **Long selections with 7z**: packing and extracting thousands of selected files no longer runs into the limit of a Windows command line.

### What's new in 0.49.5
- **The folder tree is smooth on huge folders**: with 3,000 subfolders a frame takes 1.4 ms instead of 4.0, with several expanded branches of 1,000 folders — 1.7 ms instead of 5.7.
- **The tree moves sideways to a deep folder**: before, on a very deep path the names were beyond the right edge and the tree looked empty.
- **Menu icons in every language**: many menu items (toolbar menus, View, tabs, columns, labels) had icons only in Ukrainian. 19 more items got an icon.
- **Smoother start**: about two seconds after the start the window stood still for 0.3 s; now this work goes in short parts and only while you are not using the mouse or keyboard. The first frame is ready sooner.
- **Photos turn without a hitch**: a photo is read in the size of your screen; all its pixels are read only when you zoom in, copy or crop. Before, the window stood still for 40–150 ms on every photo of 12–49 megapixels. Turning such photos takes about a third of the memory it took.
- **Big text files open at once**: a 4 MB log opens in 3 ms instead of 0.8 s and scrolls smoothly. A log of several gigabytes is no longer read into memory whole, and Cyrillic files over 4 MB no longer open in the wrong encoding.
- **Clean closing**: while Teka was closing, the title bar disappeared a moment earlier than the window, and a white band flashed at the bottom.
- **Smaller program file**.

### What's new in 0.49.4
- **If the window flickers or blinks**: a new option, Settings → Interface → Animations and layout → “Compatible window output”. The finished frame is shown as in ordinary Windows programs, bypassing graphics driver settings such as G-SYNC, forced vertical sync and overlays. Off by default; takes effect after restarting Teka. If the window flickers for you, please try it and tell us whether it helped.

### What's new in 0.49.3
- **Everything integration without extra tools**: when Everything (voidtools, 1.4 or 1.5) is running, quick search takes file names from its index, and in the search panel you can tick “Indexed search (Everything)”. `es.exe` is no longer needed. Size, date, text and exclusions are still checked by Teka; folders that Everything does not index are searched as usual. Turn it off in Settings → Startup and navigation → File index for search.
- **Search through Teka's own index is faster with many results**: files are checked folder by folder instead of one by one.
- **Dragging with the right mouse button** asks what to do with the files: Copy here, Move here, Create shortcuts here, plus the items archivers add to this menu in Explorer (such as extracting an archive). It works between panes, onto folders, tabs and the folder tree, inside one folder, and for files dragged in from other programs. Before, the right button copied the files at once (issue #12).
- **Alt+Tab while dragging files**: hold a file, switch to another window with Alt+Tab and drop it there. Before, the file was lost when the window changed (issue #11).
- **The first drag after dragging files out of Teka** no longer gets lost: Teka did not notice that the button had been released outside its window.
- **Dropping onto a window that lies on top of Teka** goes to that window. Before, Teka took the files itself.

### What's new in 0.49.2
- **Theme from one colour**: in the custom theme editor pick a colour and press “Dark” or “Light” — the colour becomes the accent, and the background, panels and text become calm shades of the same hue. Change any colour afterwards.
- **Any background colour stays readable**: if you change only the file list background, text switches to dark or light when it would lose contrast, and panels no longer run into pure white or black.
- Text on the accent colour (OK buttons, the active tab) is chosen by real contrast: light pink accents get dark text.

### What's new in 0.49.1
- **Smaller download**: Teka.exe is about 2.4 MB smaller (full link-time optimisation).
- **Network folders open faster**: Teka reads them in larger batches, with fewer round trips to the server (a folder with 20,000 files: 0.42 → 0.25 s on a local share).
- **Background photos in a custom theme**: Settings → Interface → Themes and accent → Custom → “Panel background photos”: one photo across both file panels, or a different photo for the left and the right panel. “Photo visibility” sets how much of the photo shows through the theme colour, so file names stay readable. Saved and exported themes keep their photos.
- **Word and Excel documents in the viewer no longer open blurry and shrunk** with interface scale above 100 %: the Office preview that runs inside Teka changed the window scaling mode and did not restore it, so the next viewer window was stretched (large blurry text, the document in a quarter of the window). Teka now restores it after every call to the preview and on every frame.
- **Word documents in a wide viewer window keep their page layout**: Windows shows them without pages, so in a maximised window headings spread to the middle of the screen while tables stayed narrow on the left. Teka now shows a Word document as a page-wide column in the middle of the window.

### What's new in 0.49
- **Custom theme** (Settings → Interface → Themes and accent → “Custom”): start from the dark, light or black theme and change any of 24 colours — file list, folder tree, window title bar (Windows 11), active path field, drive usage bars, panels, path bar, dialogs, buttons, selection, text, errors and more. “Save theme” keeps it in the list of saved themes (with its accent colour) — switch between them with one click. “Export to file…” writes a small JSON file with all colours, “Import from file…” loads one and adds it to the saved themes, so themes can be shared. Change only the file list background and all panels, dialogs, menus and buttons take on its tint; change the text colour and secondary text follows. The “Active pane path field” colour also sets the line above the active pane and the field border, so the active pane can be marked without the accent colour. A right-click on a colour returns it to the base theme's. Grey, error and warning text in the sync, duplicate finder and tool windows now follows the theme too, and text on accent-coloured buttons turns black on a light accent.

### What's new in 0.48.1
- **Black (OLED) theme**: Settings → Interface → Themes and accent → “Black (OLED)”. All windows and panels are pure black, parted by thin lines. The theme choices now show each theme's own colour in their circles.
- **The folder tree no longer slows down on big folders.** When a folder with thousands of subfolders is expanded (for example `AppData\Local\Temp`), the tree only processes the rows in view; before, every mouse move redrew the window slowly (6 times slower with 2000 subfolders).
- **How often to make the automatic settings backup**: Settings → System → Reset and backup → “Automatic backup”: every day, every 3 days, every week, every 2 weeks, every month or only before updates. A running Teka now checks every hour too, so a Teka that stays in the tray for weeks still makes its backups.
- **No more identical backups**: an automatic backup (also the one before an update) is skipped when the settings have not changed since the last one.

### What's new in 0.48
- **Map and disconnect network drives from Teka.** “Servers → Map network drive…”: choose the letter, type the address (`\\server\folder`, `smb://…` and `/` work too) or find it with “Browse…”, and choose whether to reconnect when signing in to Windows and whether to sign in as a different user. Windows itself asks for the password. “Disconnect network drive…” shows your network drives with check boxes; if files on a drive are open, Teka says so before disconnecting it. The first command is also in the right-click menu of This PC and Network in the folder tree. Both can be put on your own toolbar or given a key.
- **“Map as a drive…”** in the right-click menu of a shared folder of a computer in Network: the address is already filled in.
- **Drives appear and disappear in This PC by themselves** when you plug in a USB stick or a network drive is connected or disconnected elsewhere; before, the open view had to be refreshed.
- **“Remove network drive”** in the right-click menu of a drive marked “not connected” that you no longer need.

### What's new in 0.47.1
- **Network drives in the folder tree are under “This PC” again**, next to the other drives. To keep them under “Servers”, turn on Settings → Startup and navigation → Folder tree → “Network drives under ‘Servers’ instead of ‘This PC’”.
- **Saved network drives are shown even when they are not connected** (the server was asleep when you signed in to Windows, or Teka runs as administrator): they are marked “not connected”. Open the drive and Teka connects it with the sign-in saved in Windows; if that fails, it shows why.
- **Signing in to a server.** When the server does not accept the saved user name or password, or denies access to the network folder, the pane shows a “Sign in to the server…” button that opens the Windows sign-in window. Teka never sees the password; Windows offers to remember it.
- **No gray frame around a group caption** (for example “Network drives” in This PC) under the mouse: the caption itself gets brighter.

### What's new in 0.47
- **Opening several folders at once** (for example, a few selected folders or quick clicks in a row while Teka replaces File Explorer): every folder now reliably opens in the running Teka. Before, some of the launches could decide that Teka was not running and open a second one.

### What's new in 0.46.35
- **Simpler reordering in lists.** Instead of two arrows next to every row, click an item and press “Up” or “Down” below the list, or drag it by the handle on the left. This applies to the toolbar buttons, context menu items, folder tree sections and the columns in “Folder format”. Your own toolbars have “Left” and “Right” below the buttons.
- **Long context menu lists sit in a box with its own scrollbar**, so the buttons below it are always at hand.
- **Customize menu items…**: click an item and move it with “Up” and “Down” at the bottom of the menu; the first or last item still moves to the neighbouring group.
- The buttons of your own toolbar wrap to the next line in Settings instead of stretching the window.

### What's new in 0.46.34
- **Arrange the folder tree sections** (Settings → Startup and navigation → Folder tree → Tree sections). Libraries, Desktop, This PC, Network, Recycle Bin, cloud storage, Servers, Collections, Home and Favorites can be moved up and down, hidden, and set to start expanded or collapsed. “Libraries first” is a ready layout with only Libraries, This PC and Servers expanded; “Default layout” brings back the usual view. Nothing changes until you edit the list.
- **A “✕” on every tab** (optional, Settings → Interface → Animations and layout), in the second row of a tab stack too. Locked tabs and the only tab of a pane have no “✕”. Off by default.
- **“+” right after the last tab** (optional, same page); when the tabs don't fit, it stays at the edge of the pane so it is always in view. Off by default.
- When the tabs don't fit, the selected tab is fully scrolled into view right after start.

### What's new in 0.46.33
- **Expand drives in place in This PC** (optional, Settings → File list → Display → This PC). A drive gets ⏵; it or a click on the drive icon shows the drive's folders and files as rows under it, and folders expand further. Folders are read in the background, so a slow drive does not hold up the window. Hover over a folder to see its size, and the usage bar then shows its share of the drive. Click selects, double click opens, right click opens the menu. Off by default.
- **Percentages on the drive usage bars** in This PC (optional, same page), e.g. “69.3 %”. Off by default.

### What's new in 0.46.32
- **Click an icon in the folder tree to expand or collapse its branch** (optional, Settings → Startup and navigation → Folder tree). A click on the folder's name still opens it in the pane; the icon gets an outline under the pointer. Off by default.
- **Click an icon in the Details table** (optional, Settings → File list → Display): a folder expands in place, a file opens, a folder inside an archive or search results opens. A click on the name or the rest of the row only selects, as before; Ctrl/Shift+click keeps the usual selection. Off by default.

### What's new in 0.46.31
- **Ask before copying or moving** (Settings → File operations → Deleting and archives): don't ask (default), ask before moving, or ask before copying and moving. The question — “Move 3 objects → «dst»?” — comes before the job is queued, from buttons, menus, Ctrl+V and drag and drop alike; Enter is Yes, Esc is No. Unpacking from an archive and transfers to a server don't ask.
- The “Name” column header lines up with the file icons instead of touching the pane edge.

### What's new in 0.46.30
- **Two-level tab stacks** (optional, Settings → Interface → Animations and layout). Drop a tab onto the middle of another tab, or use “Add to stack ▸” in the tab's menu, and they form a stack. In the tab strip a stack takes the place of one tab, “name (N)”; when it is selected, a second row below shows the tabs of the stack. Tabs can be reordered inside the stack, dragging the stack moves all of it (to the other pane too), and the tab menu has “Remove from stack” and “Unstack all”. With the setting off you get the usual single row; stacks are remembered.

### What's new in 0.46.29
- **Teka no longer hangs when it starts with Windows.** If Teka started at sign-in at the same moment Windows was creating the taskbar, its window could hang forever: Teka did not appear, and launching it again opened a second copy. The cause was in the window library Teka uses (winit); Teka now ships a fixed copy of it.

### What's new in 0.46.28
- **The photo viewer no longer gets stuck when the wheel is spun back and forth.** When several photos finished loading at once, the current one could be dropped from memory before it was shown; the previous photo stayed on screen, and the wheel and arrow keys waited for it forever. Now the current and neighbouring photos stay in memory, and a missing current photo is loaded again.

### What's new in 0.46.27
- **Folder icons no longer disappear after a restart.** If Windows did not return the folder icon right after Teka restarted (for example, after an update), folders stayed without icons until Teka was closed and opened again. Now Teka shows the standard folder icon and tries again in 2 seconds.

### What's new in 0.46.26
- **Mouse wheel in the photo viewer no longer skips photos.** Spinning the wheel fast used to jump over photos that had not loaded yet. Now the wheel waits until the current photo is on screen (the arrow keys already worked this way).
- **Folder size under the cursor appears without moving the mouse.** After moving the cursor from one folder to another and holding it still, the “…” sign did not appear and the size was not counted; it showed only after the cursor was moved away. Now counting starts on its own.

### What's new in 0.46.25
- **“Show in folder” after Explorer restarts.** When the Explorer process (taskbar, desktop) restarted, Teka lost the registration of its windows. “Show in folder” from browsers and other apps then only opened the folder without selecting the file, and Teka came to the front several times in a row. Now it notices this within 3 seconds and registers again.

### What's new in 0.46.24
- **Favorites bar: spacing and folders that don't fit.** Favorite folders now have visible spacing between them. Folders that don't fit the window width appear in a “»” menu at the end of the bar (before, they were simply cut off).
- **Fewer false entries in the crash log.** The “continuous frames without input” entry now appears only when the window redraws at least 10 times a second. Slow redraws (for example, while another program takes screenshots of the window) are no longer logged.

### What's new in 0.46.23
- **Dragging files to a server.** Files dragged into an FTP, SFTP or WebDAV pane, or onto a folder in it, are now uploaded. Before, nothing happened; only F5 and the Copy button worked. Holding files over a server folder opens it, as with local folders.

### What's new in 0.46.22
- **Accurate colours for photos with a colour profile.** The photo viewer now applies the ICC profile stored in the file (Display P3 from iPhones, Adobe RGB from cameras, CMYK) and converts the colours to sRGB. Before, such photos were shown with inaccurate colours. Photos without a profile or with an sRGB profile look the same as before.

### What's new in 0.46.21
- **A binary file with a text extension is shown as hex.** If, for example, a `.csv` file does not actually contain text, the viewer passed it to the Windows preview handler (Excel), which drew nothing, and the window stayed white. Such a file is now shown in the hex view.
- The “Text” column header in the hex view is now translated.

### What's new in 0.46.20
- **The copy window no longer jumps.** When many small files were copied, the “copying now” list had one to four rows and the window changed its height every frame. The block now keeps the largest height it has had during the operation.

### What's new in 0.46.19
- **No pauses because of file-type icons.** A file type's icon (for example, photos opened by a Microsoft Store app) is now read in the background: right after the PC starts, Windows takes a while to load such apps' resources, and Teka stopped responding for 2–3 s. Until the icon is ready, a plain document icon is shown; icons of common types are prepared right after start.

### What's new in 0.46.18
- **The crash log no longer records pauses nobody sees.** When Teka starts in the background right after signing in to Windows, its first frames (while the window is still hidden in the tray) can take a few seconds because the computer is busy starting programs. Such pauses up to 10 s are no longer logged and no longer shown as a “crash”; a visible window that stops responding for more than 2 s is still logged.

### What's new in 0.46.17
- **The window opens where you left it.** Teka now remembers the window position as well as its size (and restores it before the window is shown, without a jump). If the monitor it was on is disconnected, Windows places it.
- **The window no longer shrinks after every restart.** With an interface scale other than 100 %, the size was stored in interface units, so after an update or restart the window got smaller (by 5 % at 105 %).

### What's new in 0.46.16
- **Copy progress window.** Copying and moving now show in a separate window by default: from and to, a progress bar, files and bytes done, current and average speed, time left, a speed graph for the last minute, the files being copied and the queued jobs; Pause, Cancel and Hide buttons. A hidden window leaves a small filling ring on the toolbar (a copy or move icon inside; while paused the ring turns yellow and pulses, and when a “file already exists” answer is needed it shows a file-with-question-mark icon and the Teka taskbar button flashes): clicking it opens the window again, hovering shows the percentage, speed and time left, right-click offers Pause, Cancel and Open the copy window (this also works when progress on the toolbar is chosen). Showing progress only on the toolbar can be chosen in Settings → File operations → Copying → Copy progress.
- **Faster copying.** Between SSDs and network folders Teka copies several files at once (4 by default) — noticeably faster for many small files, especially over a network; on HDDs and flash drives still one at a time. Large files (256 MB and more) are copied without the Windows cache: they don't push everything else out of memory and copy more evenly. Both options are in Settings → File operations → Copying → Speed.
- **Copying no longer hides errors.** If a file can't be copied (in use by another program, access denied, out of space, network drive or flash drive gone), copying stops and asks: Retry, Skip, Skip all like this (same cause), Cancel all. After Retry, files of other threads that failed for the same reason are retried automatically. Before starting, Teka checks free space and warns right away if the files may not fit (Check again / Copy anyway). If anything was skipped, a “Not everything was copied” window lists the files and causes, with Retry skipped and Copy the list.
- **Teka no longer loads the CPU while idle.** The path bar with a grey “trail” (folders from the Forward history) asked to scroll itself every frame to a place it could not reach, so the window repainted endlessly (≈ 70 % of a core, growing memory). Found thanks to the endless-frames log from 0.46.13.

### What's new in 0.46.15
- **Teka starts on a clean Windows.** The program used to need the Visual C++ library (`VCRUNTIME140.dll`): on a computer without it an error window appeared instead of Teka, and the silent install hung. Now everything needed is built into the exe.

### What's new in 0.46.14
- **Silent install never waits for UAC.** `TekaSetup.exe --install --silent` without administrator rights no longer asks for permission (nobody could confirm it, and the install hung): a new install goes to the per-user folder `%LOCALAPPDATA%\Programs\Teka`. An explicitly given protected folder (`--dir=…`) without rights exits at once with code 1. With administrator rights it still installs to `C:\Program Files\Teka`.

### What's new in 0.46.13
- **The close button in background mode always hides the window to the tray.** After a few hours of work Teka sometimes stopped reacting to the close button (and to closing from the taskbar), while the rest of the window kept working. Now the window is hidden right away at the Windows level instead of through the UI engine. Without background mode the close button still exits.
- **Less work in every frame.** The list of frequently visited folders no longer checks every folder on disk in every frame — only once every few seconds.
- **Diagnostics for endless repainting.** If the window keeps drawing frames for a minute without any user input, Teka writes to the local crash log (`teka-crash.log`) which places in the code asked for it. Nothing is sent anywhere.

### What's new in 0.46.12
- **Shortcut properties show what the shortcut points to.** For a shortcut (.lnk) the Properties window has a “Shortcut” card: the target (the full path — a click opens its folder and selects the file), arguments, the start-in folder and the comment, plus a “Show target in folder” button. A Microsoft Store app shortcut shows the app's name; a target that no longer exists is marked “(not found)”. The “Opens with” row is gone for shortcuts. Symbolic links and junctions get a similar card showing where the link leads.
- **Cards in Properties are aligned.** Cards in the left and right columns of the same row have the same height, so their borders and titles line up.

### What's new in 0.46.11
- **Installing without a window.** `TekaSetup.exe --install --silent` installs Teka with the default choices (folder `C:\Program Files\Teka`, a Start menu shortcut, background mode) and shows no window; `--dir="folder"` picks another folder, `--desktop` adds a desktop shortcut too. When updating, the folder, shortcuts and settings stay as they were. Uninstalling without questions: `Teka.exe --uninstall --silent` (settings are kept). This lets winget and admin scripts install Teka.

### What's new in 0.46.10
- **The folder tree follows the active panel.** When you open a folder, the tree expands the path to it, scrolls to it and highlights it. Before, the branch expanded only one level (subfolders are read in the background and expanding is animated), scrolling did not work at all, and a path through a hidden folder (AppData) stopped there. Now a hidden folder on the path is shown while the panel is inside it, and letter case in the path does not matter.

### What's new in 0.46.9
- **Holding an arrow key in the photo viewer flips through photos.** The number in the title used to run while the screen kept the first photo: key auto-repeat (≈ 30 times a second) outran reading the photos, so none had time to appear. Now a repeat only moves on from a photo that is already shown — photos change as fast as they can be read.

### What's new in 0.46.8
- **Photos rotated by EXIF open at once.** Phone and camera shots rotated by the EXIF tag (portrait ones) took minutes to decode: the viewer showed “Reading…”, looked frozen, and Teka stayed in the process list after closing. Such a file (5184×3456) now takes ≈ 0.15 s. This also removes the viewer “freezes” in folders full of such photos.
- **Crash log in a compact window.** Each crash is a separate card: what happened, when, the version and how long a freeze lasted; the stack is under “Details”. “Report on GitHub” on the card opens a new issue with that record (you need to be signed in to GitHub, then press “Create”); “Copy the whole log” is at the bottom.
- **Sorting by name shows no arrow.** The default order (by name, A to Z) is not marked in the header; the arrow appears only when the order is changed.
- **Batch rename**: the bottom buttons have frames, the same width and a margin from the edge; “OK” is highlighted. The preset search is at the top, under “Save preset…”; presets have checkboxes: the one whose settings are in effect is ticked, unticking it restores the defaults.
- **The horizontal scrollbar** in “Details” and “This PC” no longer flickers while the window is resized: it appears only when the columns really don't fit.
- **The “Servers” menu** has its normal width again (the “Edit connection” pencil sits at the right edge of the menu).
- **“Open with ▸”.** Right-click a file → “Open with ▸” lists the apps Windows recommends for that type, with their icons (Store apps such as Media Player and Photos included), and “Choose another app” at the bottom. It (and the “Open with…” button in “Properties”) opens the Windows window with “Always” and “Just once”: “Always” makes the chosen app the default for that type. The same window appears when you open a file that has no app yet.
- **“This PC” no longer freezes for 2–3 s**: drive and folder icons are read in the background (a plain drive icon is shown meanwhile).

### What's new in 0.46.7
- **Batch rename, redone.** Modes “Wildcards * and ?”, “Find and replace” and “Regular expression”; old and new name; capitalization and numbering (“from 0001, step 1”, the number goes where `[#]` is); options: apply actions even without a match, number clashing names, hide unchanged items, rename files in subfolders, treat the same names with different extensions as one. The preview has a checkbox per file; presets on the left (ready-made and your own, with search); “Apply” keeps the window open and “Undo” returns the names; the clipboard menu copies the old or new names and pastes a list of new names.
- **Your own format for a folder.** Right-click the column headers → “Save format for this folder” (or “for folder and subfolders”): sorting, columns and widths stay with that folder. New page “Settings → File list → Folder formats”: the list of saved folders, and what a folder without its own format uses — the previous folder's format (as before) or the default one.
- **Japanese, Chinese and Korean names** are shown instead of squares: Teka loads the Windows font only when such a name appears.
- **Links work.** “Help → Where to find what”, “Report on GitHub” and the links in cloud settings did nothing — they now open in the browser.
- **Edit a saved server.** In “Servers” there is a pencil to the right of each saved connection: it opens the filled-in connection window. Also, “davs://…” typed into the server field now connects over HTTPS, not HTTP.
- **Folder sizes** counted with “Calculate folder sizes” or “Folder sizes always” no longer stay after you leave the folder — like sizes under the pointer, they are counted afresh.
- **The address bar keeps its selection on right-click**, so “Paste” replaces the selected text.
- **No horizontal scrollbar when nothing sticks out** — in the file list (it was 8 pixels too wide since 0.46.3) and in the folder tree.
- The crash log window is larger; menu items with an icon no longer show a second star.

### What's new in 0.46.6
- **Drive properties: the panels no longer overlap.** Used, free and capacity are shown briefly (the exact byte count is in the tooltip), so the “Disk space” panel no longer pushes into the neighbouring one.
- **“Change…” next to “Opens with” opens Windows Settings → Default apps.** In Windows 11 the app picker opens a file “Just once” only — apps are not allowed to set the default app, so it is changed in Settings (type the extension, e.g. .jpg). The app name in “Properties” updates when you return to Teka.

### What's new in 0.46.5
- **Drive properties in Teka's own window.** “Properties” of a local drive now shows the name, type, file system, used and free space with a fill bar, and the Windows tools “Disk Cleanup” and “Optimize”. The old Windows window is still one click away (“Windows properties…”); network drives open it as before.
- **“Open with…” works.** The button in “Properties” (and “Change…” next to “Opens with”) used an old Windows action that Windows 10/11 often ignores. It now opens the same app picker as File Explorer.
- **“Open with…” in the right-click menu.** For a single file Teka puts its own item in place of the Windows submenu, which Windows fills on the fly and which was sometimes empty or missing (in archives and the Recycle Bin — always).

### What's new in 0.46.4
- **The image viewer no longer freezes on a slow or network drive.** On every frame the viewer checked whether the photo exists on disk (and read its date for the F10 overlay). When the photo was on a network drive or a disk that had gone to sleep, each check waited for the drive, and the window froze for seconds. This is now found out once, in the background, while the photo loads.
- **“Report on GitHub” fills in the issue.** The button opens a new issue in Teka's repository with the title and the latest report entry already filled in — just add what you were doing and submit. A very long entry is shortened; the whole report is still copied (Ctrl+V).

### What's new in 0.46.3
- **The window no longer waits for a folder or an archive.** After a click the address and headers change at once, and the list follows as soon as it is ready. Before, the window stood still for up to 0.15 s. “Reading…” now appears only if reading really takes long (over 0.3 s).
- **Folders show their list first.** Colour labels stored in NTFS streams are read afterwards in the background: in System32 they alone took 66 ms. The list appears in 0.09 s instead of 0.18 s.
- **ZIP archives open 6–10 times faster.** Teka reads the archive's table of contents itself: 21,600 items in 14 ms instead of 142 ms. A file for viewing is taken straight from its place in the archive, without parsing the whole archive again.
- **7z, TAR, CAB and other archives open faster.** The reader process (it guards Teka against damaged archives) is now started once and waits for the next request, instead of starting anew for each archive (~75 ms). It starts in advance when the folder contains archives and exits after 10 minutes without work. A 7z of 470 MB opens in 0.05 s instead of 0.12 s.
- **Long TGZ archives show their contents bit by bit,** as they are read: they have no table of contents and must be read from the start.
- **Scrollbars are thicker and always visible:** 8 px at rest, 14 px under the cursor, with a more contrasting handle that does not cover the text.

### What's new in 0.46.2
- **Rectangle selection picks exactly the rows it covers.** There is a small gap between table rows, and the rectangle ignored it: the further down the list, the more it slid onto the rows below.
- **“Show in folder” from browsers and other programs scrolls to the file.** In large folders the file was selected but stayed off-screen: the request to scroll ran before the list had been read.
- **Large folders open at once.** 27,000 items take 0.12 s, without “Reading…”. Names are in the same order as in File Explorer, but sorting now takes milliseconds instead of a tenth of a second, twice.
- **Files from archives come from memory when opened again.** Temporary copies for programs and the viewer are removed when Teka closes (and whatever could not be removed — at the next start).

### What's new in 0.46.1
- **Large RAR files open instantly.** To list a solid archive, all of it had to be unpacked: over 4 s for 1 GB. Teka now reads only the headers, which takes milliseconds at any size. Old solid RAR files that Windows cannot read open too (files are taken out by UnRAR, which comes with WinRAR).
- **Folders inside an archive open without reading it again.** The list is remembered until the archive changes.
- **A file from an archive does not hold the window.** While it is being taken out, you see “Reading…” or a line in the operation queue. Large files that cannot be previewed are no longer taken out for nothing.
- **The folder size under the pointer does not go stale.** When you switch to another window, pane, tab or folder, the calculated size disappears, and pointing at the folder again calculates it anew. Space and “Calculate size” always recalculate too.

### What's new in 0.46
- **RAR and 7z open in Teka without 7-Zip.** Before, they needed 7-Zip or NanaZip, and without it the archive opened in another program. Now Teka reads RAR, 7z, TAR, GZ and CAB with Windows' own means (older Windows 10 versions do not support all of them).
- **View files in an archive without extracting anything.** Double-clicking a text, a PDF or a document in an archive opens the built-in viewer, as it already did for photos.
- **Choice of archiver.** Settings → File operations → Deleting and archives: open in Teka (the default), in one of the installed archivers (7-Zip, NanaZip, WinRAR, PeaZip, Bandizip), in another program or in the one chosen in Windows.
- **Password-protected archives** show an “Open in an archiver” button next to the explanation. Multi-volume RAR files (`.part1.rar`) open in the archiver right away.

### What's new in 0.45.1
- **Recycle Bin and Network open faster.** A ready list is shown at once, without an extra “Reading…”. Network remembers the devices it found and refreshes the list in the background; new ones appear by themselves. A sleeping drive no longer holds up the Recycle Bin: its files are added when it wakes up.
- **Right-click on This PC, Network and Recycle Bin in the tree.** Open, in a new tab, in the other pane, in File Explorer; for the Recycle Bin also “Empty Recycle Bin”.
- **Several groups can be open at once in the settings.**
- **Windows and menus close without a “shadow”.** The highlight of the pressed button kept fading where the button no longer was.

### What's new in 0.45
- **Settings are easier to read.** Pages are in seven groups with icons, one group open at a time, so everything fits without scrolling. Options are in cards, checkboxes have a visible frame and the accent color when on, the text is a little larger.
- **Settings search finds individual options.** The field moved to the top left: it shows the pages and the matching options under them and highlights them on the page.
- **Pages moved to clearer places.** The language is on “Interface → Language and scale”; background mode, replacing File Explorer and administrator rights are in the new “System” group together with backups; “Folder tree” is in “Startup and navigation”.
- **Folder size under the pointer.** Keep the pointer on a folder and its size appears in the Size column in a moment. Works for folders on the computer's drives and USB sticks, not for network ones; can be turned off in “File list → Folder sizes”.
- **Clear sorting by name.** Digits and symbols first, then Latin, then Cyrillic. Special Windows folders (Downloads, Documents…) are placed by the name you see, not by the hidden English one.
- **A guide “Where to find things”.** [GUIDE.en.md](https://github.com/BaeronGreg/teka/blob/main/GUIDE.en.md): what you want to do → where to click, plus a map of all settings pages. It opens from the Help menu.
- **Untranslated labels fixed.** Toolbar buttons, context menu items, keyboard commands and the help on column formulas in the settings were always in Ukrainian.

### What's new in 0.44.19
- **A sleeping drive no longer freezes Teka.** A hard drive that Windows has turned off can take several seconds to spin up. Teka now waits for a drive at most 0.15 s: if it has not answered, the panel shows “Reading…” and you can keep working; the folder appears by itself. This covers folders, the tree, “This PC”, archives, icons and the preview pane.
- **Opening a file does not hold the window** while Windows starts the program.
- **Short freezes are in the crash log.** Teka now records a window that did not respond for 2 s or more (before — 10 s). Short freezes are not reported at the next start.
- **Google documents can be downloaded.** In Google Drive, Docs, Sheets and Slides are shown as .docx, .xlsx and .pptx (drawings — as .pdf) and can be opened and copied like ordinary files. Google limits such files to 10 MB. Changes are not sent back to the Google document: an uploaded file is saved next to it.
- **Language in the installer.** The setup window has a language choice; Teka starts in the same language.
- **The name of the program is no longer translated.** With a language other than Ukrainian, Windows showed Teka as “Folder” in the list of installed programs and in the tray; the window title was always Ukrainian. Now it is “Teka” everywhere.

### What's new in 0.44.18
- **File Explorer opened on purpose stays File Explorer.** When Teka replaces File Explorer and you open an Explorer window yourself, folders in it open in the same window. To go to Teka, right-click → “Open in Teka”. Folders on the desktop and from other programs open in Teka as before.
- **Right-click in the path bar.** Right-clicking a folder or an archive in the path opens the same menu as in the list: Windows items (open with, copy, delete, rename, properties) and Teka's. Parts inside an archive or on a server have “Open in new tab” and “Open in the other pane”.
- **Archives from the desktop and other programs.** Teka can be chosen as the program for ZIP, 7z, RAR and others: Settings → System → Windows and background mode → “Open archives in Teka…” opens the Windows default apps page (only you can make the choice there). The archive opens in a tab.
- **“Show in folder” with an archive open.** If Teka started with an archive or This PC in the first pane, “Show in folder” from other programs could open File Explorer. Fixed.

### What's new in 0.44.17
- **Smooth scrolling in large folders.** When something in a folder with hundreds of files changed (a download, a program writing a file), Teka re-read the whole list in the middle of scrolling, which caused a hitch. Such a list is now re-read in the background. Icons of programs and shortcuts are also read in the background: the usual icon is shown first, then the file's own.
- **Thumbnails no longer disappear in long folders.** After 1500 thumbnails Teka dropped all of them, including the visible ones, and loaded them again. Now only those not shown for a long time are dropped.
- **Properties from the right-click menu open Teka's own window**, the same as Alt+Enter. For several files, drives and network folders it is still the Windows window; from Teka's window it opens with “Windows properties…”.

### What's new in 0.44.16
- **“This PC”, Recycle Bin and Network on the desktop open in Teka.** When Teka replaces File Explorer, double-clicking these icons now opens a tab in Teka; before, only folders and drives did. Nothing to set up: if the replacement is on, the icons are added when the new version starts. Turning the replacement off restores them too.

### What's new in 0.44.15
- **The Recycle Bin opens in Teka.** Clicking “Recycle Bin” in the folder tree opens it in the panel instead of File Explorer: deleted files from all drives, “Original location” and “Date deleted” columns (newest first), preview and thumbnails as for ordinary files. Right-click — “Restore” (to the original place; if a file with that name is already there — next to it, with “(2)”), “Delete permanently” (Del) and “Empty Recycle Bin”, with a confirmation. A restore can be undone (Ctrl+Z puts it back into the Recycle Bin).
- **Network opens in Teka.** Clicking “Network” shows what Windows sees: computers and other devices (a router, media devices, printers). Double-clicking a device opens it the way File Explorer does (usually its web page); a computer shows its shared folders, which open as ordinary network folders. Typing `\\computer` in the path bar also lists its shared folders; “Up” from a shared folder goes back to them. If no computers are visible (network discovery is off, the network is “Public”), Teka says so. File Explorer is still in the right-click menu.

### What's new in 0.44.14
- **A sleeping computer no longer freezes Teka.** Folders of another computer connected as a drive (a MacBook, a NAS) are now read in the background: while it sleeps or is turned off, Teka keeps working and shows “Connecting to the server…”, then a message with a “Try again” button. When the computer is back, the folder opens by itself.
- **Such computers are under “Servers”.** In the folder tree, network drives moved from “This PC” to “Servers”; if the computer does not respond, it is marked “offline”.
- **Faster over Wi-Fi.** In network folders Teka no longer asks the server separately for the label and icon of every file. Labels set in Teka are still shown.
- **Freezes are written to the crash log.** If the window stops responding for more than 10 s, Teka records it, even when Windows or you close the frozen program. Before, the log only had crashes.

### What's new in 0.44.13
- **An unreachable network drive no longer freezes Teka.** If a computer whose folder is mapped as a drive is turned off, Windows waits about 20 s for every request to that drive, and Teka's window froze with it — at startup, in “This PC” and when closing. Network drives and frequent folders are now checked in the background. Opening a folder on such a drive yourself still has to wait for the network.
- **No second Teka.** While the window was busy, another launch got no answer and opened a second copy. Now the running Teka always answers.
- **Updating and closing work with a minimized window.** If the window was minimized or hidden during an update, the update did not finish and the old version stayed running; closing a minimized window quit Teka instead of hiding it to the tray.

### What's new in 0.44.12
- **A server that went to sleep no longer freezes Teka.** Server operations (FTP, SFTP, WebDAV, cloud) now run in their own queue: if a server stops responding (for example, you closed the lid of a laptop you were connected to over SFTP), local copies, renames and new folders run right away instead of waiting for it.
- **SFTP: a dropped connection is detected in about 15 s** (it used to take up to 80 s per operation), with a clear message: “the server is not responding — the connection was lost”. A drop during sign-in no longer clears the saved password. An interrupted download resumes where it stopped once the server is back.

### What's new in 0.44.11
- **Several drives in “This PC”.** Drag a selection rectangle from empty space (or from a drive row), Ctrl+click adds or removes a drive, Shift+click selects a range; clicking empty space clears the selection.
- **Files from the desktop and Explorer go where you drop them.** Dragging in from outside now works like dragging inside Teka: drop on a folder in the list, a tab or a tree node, hover over a folder to open it, or drop on empty space for the folder of the panel under the cursor. Before, files went to the active panel’s folder, and if that was “This PC” you only got “Drag files onto a panel with a folder”.

### What's new in 0.44.10
- **Teka starts right after signing in to Windows.** Autostart is now a scheduled task “at sign-in” (no administrator rights, normal priority) that Windows runs together with Explorer. Before, Teka was in the general startup queue, and Windows started it with a delay — up to two minutes after the desktop appeared, so double-clicking the desktop did not work for a long time. Existing autostart is moved over on the first run of the new version.
- **Updating cleans up leftovers of old versions** (“Teka.exe.old”, “.old2”…) from previous updates.

### What's new in 0.44.9
- **Many tabs, all reachable.** A tab strip that does not fit scrolls with the mouse wheel; the selected tab scrolls into view by itself. Scrolling is animated. “«” at the start and “»” at the end of the strip: click scrolls the tabs (right from the end goes back to the start), hold shows the list of all tabs.
- **Updating no longer stops on the old file.** If the previous version is still in use (a Teka process that did not exit), the old version is set aside under another name — before, updating in Program Files failed with “could not replace the program file”.

### What's new in 0.44.8
- **Admin no longer closes Teka.** Sometimes a Teka process did not finish after closing: the window was gone but the process hung on. A new Teka (after the Admin button or a shortcut) handed its request to that process and quit — so there was no Teka at all, or a second Teka appeared in the tray. Now a new Teka waits for an answer from the running one and, if there is none, opens itself.
- **Folders from outside open in the window you used.** With several Teka windows open, a folder opened from the desktop or Explorer appears as a new tab in the window you used last, and that window comes to the front.
- **“Teka.exe --quit”** closes the running Teka, even when it is hidden in the tray.
- **Rubber-band selection.** Hold the left button on empty space in the list and drag — every file under the rectangle is selected (Ctrl toggles, Shift adds). In Details you can also start it on a row, to the right of the file name; dragging the name itself still moves files. The list scrolls by itself near its edge.
- **Drag files out of Teka.** Drag files onto the desktop, into Explorer, another Teka window or another program: as soon as the pointer leaves the window, Windows takes over the drag (Shift moves).
- **You can see what you drag.** A compact file icon (a thumbnail for photos) sits above and to the left of the cursor, with the file count and an action mark (“+” copies, an arrow moves with Shift).
- **New “File already exists” window.** Two cards, New and Existing, with thumbnails, size, date and “larger”/“newer” tags; large buttons with an explanation: Replace, Skip, Keep newer, Keep both (showing the name the copy will get).
- **Which files open in Teka and which in Windows programs.** Settings → Viewer → Photos and documents: ticks for groups (Markdown, text and code, web pages, PDF, Word, Excel, PowerPoint, other) and two extension lists, “always in Teka” and “always with the Windows program” (they also apply to photos and archives). For example: .md in Teka, Office documents in Microsoft Office.

### What's new in 0.44.7
- **One Teka in the tray, even when running as administrator.** When Teka ran as administrator (the Admin button), a normal start — a shortcut, autostart, opening a folder — could not reach it and opened a second Teka, so two icons appeared in the tray. Now a normal start passes the folder to the running Teka and brings its window up.

### What's new in 0.44.6
- **Trial DirectX 12 removed.** Testing showed DirectX 12 does not remove the ghosting while resizing the window, so it is gone; Teka draws with OpenGL only, and the program file is ≈ 3 MB smaller. If you see ghosting while resizing on an NVIDIA card, a program profile in the NVIDIA control panel helps: “Vulkan/OpenGL present method” → “Auto”.

### What's new in 0.44.5
- **Cyrillic on FTP.** File and folder names on FTP servers (a phone, for example) are shown correctly instead of garbled text; opening, copying, renaming and deleting such files works too. Old servers using a Windows code page still work.
- **Full address in the Server field.** In the Connect to server window you can type the whole address — “ftp://192.168.0.2:2121”, “ftp://name@server/folder” — not only the server name: the protocol, user, port and folder are taken from it.
- **Group headers without lines.** Groups in the list and in This PC (Solid-state drives, Hard disks…) are now marked by a light full-width band; the name in the accent colour, the count next to it, dimmer. The thin line after the name is gone.
- **New icons in the folder tree header.** Collapse and Hide tree use icons in the style of the rest of the program instead of the “⊟” and “✕” symbols.

### What's new in 0.44.4
- **Updates no longer hang.** The program file is replaced in the background, so Teka does not freeze while the Windows permission prompt (UAC) is open, and the prompt appears on top of Teka. The old copy exits right away after an update or Admin restart, and the new one stops it if it still has not closed — before, the old process sometimes stayed and the new version did not start. No more ghost icons in the tray.
- **Crash log.** If Teka crashes (a program error or an abnormal termination), a record is saved in `teka-crash.log` next to the settings — only on your computer, nothing is sent. On the next start a window shows the record with “Copy report”, “Report on GitHub” (copies the report and opens the new issue page) and “Open log folder”. The whole log — Help → Crash log.
- **Collapse the whole tree.** A double-click on the “⊟” button in the folder tree header collapses everything: folders, This PC and the groups (Favourites, Servers…). A single click still collapses everything except the path to the current folder.
- **Privacy in the installer.** A new option “Check for new versions on GitHub at startup” and a short note: Teka collects no data and contacts only GitHub without your action. Full text — [PRIVACY.md](PRIVACY.md).
- **Preparing for code signing.** A “Code signing policy” section in the README, product name `Teka` in the exe properties, a SignPath signing step in the build (works once the application is approved) — then Windows will stop warning about an unknown publisher.
- **DirectX 12 (trial).** The environment variable `TEKA_RENDERER=dx12` draws the window with DirectX 12 instead of OpenGL (no resize ghosting with some NVIDIA settings); OpenGL stays the default for now.

### What's new in 0.44.3
- **The Admin button no longer closes Teka.** The new copy with administrator rights sometimes saw the old one that had not closed yet and quit, so the program disappeared altogether. Now the new copy waits for the old one to exit. While the Windows confirmation (UAC) is open, Teka no longer freezes, and the UAC window appears on top of it; declining shows “Restart cancelled” in the status bar.
- **Documents without a white flash.** Markdown, PDF and other documents in the built-in viewer no longer show a white rectangle while the Windows preview handler prepares the content: the background is in the theme colour right away.
- **.cmd/.bat scripts run.** Double-click (Enter) on .cmd, .bat, .reg, .vbs, .wsf runs the file again, as in Windows, instead of showing its text in the viewer; Shift+Enter views it. Cyrillic text in .cmd/.bat shows correctly in the viewer (console code page instead of garbled text).
- **Autostart stays with the installed Teka.** Another copy of Teka (portable, on a USB drive) with autostart on in its own settings no longer rewrites the Windows autostart entry to itself — the path is updated only when there is no entry or its program was removed or moved.
- **Double-click on a document opens the built-in viewer.** Now on by default (also for those who had it off); it can be turned off in Settings → Viewer → Photos and documents.

### What's new in 0.44.2
- **More compact path bar.** Path parts and the arrows between them take less room, and there is always free space at the right of the bar: a click there opens the path for editing and copying. A long path is no longer cut off at the left where it fits.
- **No “This PC” at the start of the path.** The path bar starts with the drive (“C: › Users › …”); the Home button leads to This PC. In This PC itself the label stays.
- **OneDrive icon.** The OneDrive folder in the tree (Cloud storage), the list and the path bar has the OneDrive icon even when its desktop.ini points to an old, deleted OneDrive.exe: the icon comes from the same registry place Explorer's navigation pane uses.
- **Garbled names.** Folders named like “Р”РѕРєСѓРјРµРЅС‚Рё” (some programs write a Cyrillic name in the wrong encoding) are shown properly — “Документи”. Only the display changes: the name on disk stays the same, and renaming shows the real one.

### What's new in 0.44.1
- **Restore and reset without a restart.** After restoring a backup or resetting to factory defaults, Teka no longer closes and starts again: the new settings (theme, language, tabs, second windows, labels, buttons, keys…) are applied at once in the same window. Open photo viewers and running operations are not interrupted, and the window no longer flickers.
- **Clipboard in text fields.** Ctrl+C, Ctrl+X, Ctrl+V and Ctrl+A now work in all fields: while renaming, in the path bar, search, dialogs and settings (before, text could not be copied out of or pasted into a field).
- **Text field context menu.** Right-click in the field that has the cursor (for example while renaming or editing the path): Undo, Cut, Copy (with no selection — the whole field), Paste, Delete, Select all and Change case ▸: ALL UPPER-CASE, all lower-case, capitalize first word, Capitalize All Words, upper- or lower-case extension. The case changes in the selection or, if nothing is selected, in the whole text; the clipboard is left untouched.

### What's new in 0.44
- **The Settings backups window** (Settings → Settings backups…, or a button on the Reset and backup page) with four sections:
  - **Save** — your own backup name, a description and what to save: tabs and windows; labels, status icons and collections; filters, search and sync tasks; buttons, toolbars, menus and keys; servers and cloud storage; other settings (theme, folder formats, behavior).
  - **Restore** — the backups in the folder with dates, descriptions and automatic backups marked; restore only the chosen parts (the rest stays as is) or replace everything; “Other file…” for a backup from anywhere. The current settings are backed up before restoring.
  - **To USB drive** — portable Teka on a USB stick, memory card or USB disk (including USB disks that Windows shows as ordinary drives) or in any folder: `Teka\Teka.exe` with its settings next to it. Take only part of the settings or none (a clean Teka). Autostart, background mode, Explorer replacement and the window size belong to this PC and are not carried over.
  - **Reset** — to factory defaults, choosing what to keep (tabs, labels, filters, buttons and servers by default). The current settings are backed up first, so a reset can be undone.
- **Your own backup folder** — e.g. on another drive or in a cloud folder, so backups survive reinstalling Windows. Automatic backups go there too.

### What's new in 0.43
- **Automatic settings backups.** Once a day at startup and every time before an update, Teka saves a copy of its settings (tabs, folder formats, labels, collections, filters, custom buttons and toolbars). It keeps the chosen number of the latest automatic backups (10 by default) and sends older ones to the Recycle Bin; manual backups are never removed. Settings → System → Reset and backup.
- **“Save as…”** saves a settings backup anywhere (a USB stick, a cloud folder — to move Teka to another PC); **“Browse…”** picks a backup file to restore instead of typing its path.
- The backup folder is now called “Backups” in every language (the old Ukrainian-named folder is renamed automatically), so backups are no longer “lost” after switching the interface language.
- If the settings file is damaged, Teka keeps it as “teka-broken-….json” instead of silently overwriting it with defaults.
- **Property column names as in File Explorer:** when Teka's language matches the Windows language, names such as “Camera model”, “Duration”, “Contributing artists” come from Windows itself. Property names in filter conditions are now translated too.
- Fixed: the Windows “Save as” and “Open” dialogs (exporting the list or the log, choosing a folder) could open **behind the Teka window** — now they always stay on top of it.
- Fixed: drop-down lists in the search panel, the folder format dialog, batch rename, file splitting and the custom toolbar editor showed Ukrainian values in other languages.
- README: animations of the two panes, search and the photo viewer.

### What's new in 0.42
- **The interface in six languages:** English, Ukrainian, Polish, German, Spanish, French. Settings → Interface → Language and scale: “Same as Windows” (the default, also after installation: the Windows display language if Teka has it, English otherwise) or any of the six. It switches right after Apply, without a restart. Menus, buttons, tooltips, dialogs, settings, status messages, columns, groups and size units are translated (English uses a decimal point, the other languages a decimal comma), with proper plural forms. Drive names, known folders and the Windows items of the context menu keep the language of Windows itself.
- Settings that remember menu items by name (hidden and reordered items, icons) are kept when the language changes.
- **Built-in menu items on custom toolbars.** The custom toolbar editor (Settings → Toolbars → Custom toolbars and menus) has a “+ Menu item ▾” button: any item of the File, Edit, Servers, Tools and Settings menus (and their submenus) can be put on your own toolbar or menu. Clicking it does the same as the menu item, even if the item is hidden in the menu.
- **Tabs survive a Windows restart.** The tabs of both panes are saved right after a change (entering a folder, a new or closed tab; at most once a second), not only when the window closes; before Windows shuts down or restarts, Teka writes the last changes.
- **Folders and files from other programs open in the running Teka.** If a folder opened from outside (Explorer replacement, a shortcut, `Teka <path>`) is already open in a tab, Teka switches to that tab instead of opening a new one, and selects the file (re-reading the folder if the file is not in the list yet). Otherwise — a new tab in the active pane of the same window.
- **“Show in folder” from browsers and other programs** (when Teka replaces File Explorer): Windows finds the Teka tab with that folder and asks it to select the file. If another file manager that also intercepts “Show in folder” runs on the PC, it may take these requests.
- **Explorer replacement — three modes and a separate Win+E** (Settings → System → Windows and background mode): “Don't replace File Explorer”, “Replace for all folders and drives”, “Replace for all but the following folders” (listed folders and their subfolders open in File Explorer). Win+E is a separate checkbox; while Teka is running, Win+E always opens it, even where Windows 11 ignores the registry setting. Special Windows folders (Recycle Bin, Control Panel, Network) always open in File Explorer.
- Fixed: with Explorer replacement on, double-clicking a **drive** opened the program's current folder instead of the drive root; “Show in folder” for a folder not open in any tab opened the folder but did not select the file.
- **The split between the panes is remembered** between launches (separately for side by side and one above the other); double-clicking the splitter still splits in half.
- **Column resizing works as expected:** a column edge changes only that column, and the columns to its right move with it (before, Name took all free space, so the Size edge shrank Name, and the Name edge resized the next column). Until you resize it, Name fills the free space; after any column is resized it keeps its width. Double-clicking the Name edge fits the longest name.
- **System folder names in the Windows language:** Downloads, Videos, Documents and other folders with desktop.ini are shown in the list, tree, path bar and tabs the way File Explorer shows them, not by their English name on disk.
- The “Edit → Undo” item is now a separate entry from the “Cancel” buttons of dialogs; if you had hidden it in menu editing mode, it shows up again.

### What's new in 0.41
- **Teka's own Properties window** (Alt+Enter, the Properties button, the menu) instead of the standard Windows dialog:
  - thumbnail, name (it can be changed right here — Enter renames), type, size and image dimensions;
  - buttons “Open”, “Open with…”, “Copy path”, “Show in folder”;
  - “General”: location (click — go to the file), size and size on disk in bytes, for a folder — the size of its content and the number of files and folders (computed in the background), the program that opens the file and “Change…”;
  - “Time”: created, modified, accessed;
  - “Attributes and security”: “Read-only”, “Hidden” (changed through the log, Ctrl+Z undoes), “Unblock” for files downloaded from the internet, computing SHA-256 (click the result to copy it);
  - “Windows properties…” opens the standard dialog (the Security, Details tabs and so on). For drives the Windows dialog opens right away, as before.
- **Yes/No prompts in Teka's style** instead of gray Windows message boxes: “Move to Recycle Bin?” (if confirmation is on), “Delete from server?” (a red button — this cannot be undone) and the `@confirm` step in scripts. Enter — Yes, Esc — No. The `confirm()` function in Rhai scripts is still a Windows message box.
- **Photo and document viewer — a new look.** One row at the top: the File, Edit and View menus (with the key next to each item) and buttons with colored icons — previous / next, zoom, actual size, fit, rotate, full screen, select, copy, crop, slideshow, rename, delete, show in folder. Rarer actions are in the menus: first / last file, flip, background color, file info, hex, always on top, slideshow interval, wallpaper. The photo fills the window, with a status bar at the bottom. The keys are the same.
- **Several viewer windows.** Each opened file is shown in its own window, the previous one is not closed; if the file is already open, its window is shown.
- **The window fits the photo.** The viewer window opens in the middle of the screen exactly the size of the photo — no bars at the top and bottom (a large photo is scaled down so the window fits on the screen). Zooming (Ctrl+wheel, “+” / “−”) resizes the window together with the photo from its center while it fits on the screen; beyond that the photo is scrolled by dragging. A maximized window keeps its size.
- **No white flash.** The main window and the viewer windows appear already drawn: for the first frames the window is “cloaked” (Windows used to show it white until the program delivered its first frame).
- **A faster context menu.** The first right-click after launch used to wait about a second, and the first click on each new file type another third of a second: Windows loads the menu extensions of other programs. Now Teka loads them in advance in the background — after launch and for the file types of a folder that was just opened.
- **The prompt before the Recycle Bin is on by default** (Settings → File operations → Deleting and archives → Ask before moving to the Recycle Bin); for a single file the prompt shows its name.

### What's new in 0.40
- **Installing and uninstalling.** There are now two variants of Teka:
  - **`TekaSetup.exe`** — an installer with a window: the **installation folder** (by default `C:\Program Files\Teka`, “Browse…” for any other), a Start menu shortcut, a desktop shortcut, “keep Teka in the background” and “start with Windows”. For Program Files Windows asks for administrator permission; for an ordinary folder (for example `D:\Programs\Teka`) no permission is needed. The program shows up in Settings → Apps → Installed apps. Running a newer `TekaSetup.exe` again updates the installed Teka, the settings are kept.
  - **Where the settings are.** If Teka is in Program Files, its settings and data (teka.json, the log, caches) are in `%APPDATA%\Teka`; in any other folder — next to the program, as in the portable version.
  - **Background mode from the installer.** With this checkbox on, Teka stays by the clock on the taskbar: closing the window only hides it, clicking the icon shows it, and right-click → “Exit Teka” closes the program for good. Change it later in Settings → System → Windows and background mode.
  - **`Teka.exe`** — the portable version, as before: one file, settings next to it.
  - **Uninstalling** — in Windows' Installed apps (or `Teka.exe --uninstall`). Teka asks whether to delete the settings too; it closes a running Teka, removes the shortcuts, the program entry, autostart and the Explorer replacement if they were on. Only Teka's own files are deleted from the installation folder — anything of yours there stays. For Program Files Windows asks for administrator permission once more.
  - An installed Teka updates itself from the program the same way as the portable one (in Program Files — with an administrator prompt to replace the file). Which version is running is shown in Help → About.
  - A portable Teka can also be installed without a separate file: `Teka.exe --install`.

### What's new in 0.39.1
- **Press feedback.** While a button is held down, the whole button is highlighted in the accent color; after release the highlight fades smoothly (≈0.45 s) — on the toolbar, in the path bar, menus, tabs and dialogs. It is turned off together with the other animations: Settings → Interface → Animations and layout.
- Toolbar buttons are the same size and have no frame at rest: the frame appears only under the cursor and while the button's menu is open.

### What's new in 0.39
- **Updates from GitHub.** At launch Teka checks whether there is a newer release. If there is, it shows a window with the version number, size and list of changes:
  - “Update and restart” — downloads the new `Teka.exe`, checks its size and SHA-256 checksum, replaces the program and starts it again; tabs and settings are kept;
  - “Later” — reminds you at the next launch;
  - “Skip this version” — will not remind you about this version again.
  - By hand: Help → Check for updates. Turn off the check at launch: Settings → Startup and navigation → Home, startup, tabs → “Check for a new version of Teka”.
- **Toolbar icons** come from the same Lucide set as the rest of the program, colored by the meaning of the action (delete — red, folders and archives — yellow, and so on).
- **Toolbar buttons show what can be done right now**: while nothing is selected, Copy, Move, Rename, Delete, Archive and Properties are dimmed; as soon as a file, folder or drive is selected, they light up. “New folder” is active only where a folder can be created (not in This PC, search results or an archive), “Slideshow” — only when the folder has images. A click on empty space in the list clears the selection completely (before, the “current” item stayed an invisible target for Del and F2).
- The icons of the Help menu match the rest.
- **Path bar**: the Back, Forward, Up, Refresh, Home buttons and the three pane buttons on the right are bigger (18 px icons) and centered in the row instead of sitting at the top.
- Restarting after restoring the settings from a backup is now reliable: the new instance waits until the old one has closed.

### What's new in 0.38.1
- **The menu bar in a narrow window.** The toggles and menus on the right no longer overlap File… Settings. What does not fit is hidden step by step: the search field gets narrower, then the toggle icons disappear (the same actions are in the View, Folder and Panes menus; “Folder sizes” was added to Folder), then the search field, and finally the three menus collapse into one “»”.
- **The left and right panes resize proportionally.** The split is remembered as a fraction, not a width: if you shrink the window a lot and stretch it back, both panes return to their proportion (before, the left one stayed squeezed). The splitter can be dragged, double-click it — split in half. The same for panes one above the other.
- **System icons of special folders.** Downloads, Videos, Documents, 3D Objects and other folders with their own icon (including one set in the folder's properties) are shown with it in the file list and the tree, not as a plain yellow folder.
- The yellow message, the job name and the copy progress on the toolbar no longer cover the buttons: while they are shown, the buttons that lack room move to the “»” menu.
- The hint of an empty favorites bar and the favorites buttons no longer overlap “Other favorites” and “Quick access” — what does not fit is cut off.

### What's new in 0.38
- **A built-in file index for instant search** (like the Everything program, but with no third-party software). Turn it on in Settings → Startup and navigation → File index for search; **off by default** — then search works as before, by walking folders, and no index file is created.
  - Once on, the index walks the chosen drives in the background once and remembers the names of all files and folders. After that, searching by name or extension (the Ctrl+F search panel and the quick search in the menu bar) takes names from the index — the result appears at once, and the status bar shows “0 folders scanned”.
  - What to index: all local drives (the default), selected drives or selected folders (including network ones).
  - The index is stored in `teka-index.dat` next to Teka.exe: after a restart, search is instant right away, while the drives are walked again in the background (this can be turned off).
  - New, renamed and deleted files get into the index immediately while Teka runs (including in background mode).
  - Teka itself checks size, date, text in files, exclusions and filters on the found files; a file that no longer exists does not get into the results. Search in archives and search without a name walk the folders. Folders that are not in the index (another drive, the index is still being built) are searched by walking.
  - The settings page shows the number of items, the walk time, the size of the index file and has a “Re-index now” button. The state of the index is shown under the search panel. Memory — about 60 MB per million files.
  - If “Indexed search (Everything)” is checked in the search panel, Everything is used, as before.
- **One search field instead of a filter in every pane.** The Filter field was removed from the path bar — its job is done by the search field on the right of the menu bar (Ctrl+Shift+L):
  - typing filters the list of the **active** pane right away (patterns like `*.txt` work);
  - Enter — search also in the subfolders of the folder open in the active pane; the result appears in the same pane. In This PC — on all local drives, in search results — in the same folders (before, search in such places went to drive C:);
  - Esc — reset.
- The bottom search panel (Ctrl+F): “Search in” follows the active pane again every time the panel is opened, and after the program starts — even if the folder list was changed by hand before.
- **Pane buttons in the path bar** (on the right, when there are two panes): “Show this folder in the other pane”, “Swap panes”, “Close this pane”.
- “Link panes” moved from the path bar to the toggles of the menu bar (next to “One pane / Two panes”) and to the Panes menu; the icon is from the same set as the rest.
- **One style of icons everywhere.** Old symbol icons were replaced by icons from the same Lucide set as in the menus: the pane navigation buttons, the pane tabs (folder, This PC, search, collection, archive, server, pinned), the tabs of the bottom panel (Search, Log, Synchronization), the “Search in” link, the Stop, Collapse/Expand, Close buttons, the favorites bar, Terminal and custom buttons on the toolbar, the operation log, the synchronization and duplicates windows, the photo viewer, buttons in the settings, collections and “Connect…” in the tree.
- **The toolbar in a narrow window.** Button labels no longer disappear. Buttons that do not fit are hidden behind the “»” button to the right of the last visible one: it opens a menu with them (buttons with their own menu — Copy, Archive… — become submenus).
- Toolbar icons are the same size: the transparent margins of Windows icons are trimmed, so they no longer look different.
- **Status icons and rating stars** are from the Lucide set too: the Status column, the “Status icon” menu (and a colored icon next to the item in the right-click menu), choosing a status in filters; rating stars in the preview pane — filled in the accent color, empty ones as outlines.

### What's new in 0.37.2
- **Icons next to menu items.** Every item of the File, Edit, Servers, Tools, Settings, View, Folder, Panes menus, the column header menu and the tab menu has its own icon in the theme color (the Lucide set, ISC open license).
- The toggles on the right of the menu bar (folder tree, thumbnails, preview pane, hidden files, folder sizes, one/two panes) have icons from the same set instead of the old emoji.
- **No checkboxes in menus.** Instead of “☑/☐”, a toggle that is on (“Search panel”, “Two panes”, “Checkbox mode”, columns…) is shown with a highlighted icon, and where there is no icon — with a “✓”.
- This PC: a margin from the left edge of the pane (drive icons no longer touch the border) and rows of the same height as in folders.

### What's new in 0.37.1
- **This PC has the same columns as folders:** click a header to sort (Size, Free, Used, FS), the header edge changes the width (double-click — fit the content), a header can be dragged to reorder columns; right-click — turn columns on/off, “Sort by”, “Default column widths”. Drive groups collapse with a click. The look of This PC is remembered separately from folders.
- Fixed: after the Up button (Backspace) the left pane no longer widens to the right.
- Scroll bars in the dark theme are gray, not white.
- Path bar: the gray “trail” of a deeper folder no longer pushes the current location (This PC, a drive) off the edge.

### What's new in 0.37
- **Cloud storage: Google Drive, OneDrive and Dropbox as folders.** Servers → Connect… → storage type → account name (for yourself, e.g. “personal”) → Connect. You sign in in the browser, on the service's own page: Teka never sees the password. You can have several accounts of one service.
- Browsing, copying both ways (large files in chunks, an interrupted download resumes), renaming, new folder, deleting (to the service's trash), the address book and the Servers tree.
- **A client ID is needed** for each service — the owner registers an application for free: Settings → Advanced → Cloud storage (step-by-step instructions and links are there).
- Google documents (Docs, Sheets, Slides) were only shown in the list; since 0.44.19 they can be downloaded as .docx, .xlsx and .pptx.

### What's new in 0.36
- **WebDAV: any sign-in method** — Basic, Digest, NTLM and Kerberos (Windows/IIS servers, NAS, Nextcloud): Teka answers the server's request itself. The user name and password may contain non-Latin letters.
- **WebDAV: large files** — uploading files over 4 GB.
- **The Servers menu** (formerly FTP) and the Servers group in the folder tree: each saved server shows its type (FTP, SFTP, WebDAV, WebDAV HTTPS); the address book has a separate type column.
- **A “Nextcloud” button** in the connection dialog (for WebDAV): turns on HTTPS and fills in the folder `/remote.php/dav/files/name`.

### What's new in 0.35
- **WebDAV folders**: Servers → Connect… (Ctrl+Q) → “WebDAV (HTTPS)” or “WebDAV (HTTP)”, or an address in the path bar `davs://user@server/folder` (`dav://` — without encryption). Suits Nextcloud/ownCloud (folder `/remote.php/dav/files/name`), NAS (Synology, QNAP), IIS and other WebDAV servers. Browsing, copying both ways, renaming, new folder, deleting, the address book; non-Latin names work; an interrupted download resumes where it stopped.
- **Custom buttons in the tree and drive menus**: a button marked “Right-click” now also appears when you right-click a folder in the tree or a drive in This PC — and acts on that folder or drive (not on the pane's selection): for a program it is `{file}`/`{dir}`, for a script — `{item}`, for Rhai — `selected()` and `dir()`.
- **Moving items into and out of submenus**: in “Customize menu items…” mode, ▼ next to the last item of a group before a submenu moves it to the beginning of the submenu (e.g. “Copy full paths” → “Copy other ▸”), ▲ next to the first item of a submenu moves it back. “Defaults” restores everything.
- For development: GitHub Actions — after every push to main, tests, a build and (for a new version) a release with `Teka.exe` run automatically.

### What's new in 0.34
- **Custom buttons in the context menu**: Settings → Advanced → Custom buttons and scripts has a new “Right-click” checkbox — the button (a program, an @script or a Rhai script) appears when you right-click files or empty space in a folder, as a separate group above “More Teka ▸”. Like other items, it can be hidden or moved in File list → Context menu.
- **Moving items between menus**: in “Customize menu items…” mode, ▲ next to the first item of a menu's first group moves it to the end of the previous menu (e.g. from Edit to File), ▼ next to the last one — to the beginning of the next menu. “Defaults” restores everything.
- Internals: `app.rs` was split into four more files — this does not affect how the program works.

### What's new in 0.33
- **Moving menu items between groups**: in Settings → Customize menu items… mode, the ▲ arrow next to the first item of a group moves it to the end of the previous group, ▼ next to the last one — to the beginning of the next one (within the same menu). “Defaults” restores everything.
- **Two more Rhai events** (Settings → Advanced → Events):
  - “when another tab becomes active” — `event_data()`: `index`, `count`, `pane`;
  - “when new files appear in the shown folder” (changes on disk: downloads, copying from another program) — `event_data()`: `dir`, `files` (paths). Example: select the new files.
- Internals: the menu bar and the settings pages were moved to separate files — this does not affect how the program works.

### What's new in 0.32
- **Your own context menu** — Settings → File list → Context menu: Teka's items for selected files, empty space, drives and the tree can be hidden (clear the checkbox) or reordered: drag by the handle on the left, or click and press “Up” or “Down” below the list (within a group between separators). Works both in the compact menu and inside “More Teka ▸”. “Show all items in the default order” restores everything.
- **New Rhai events** (Settings → Advanced → Events): “when the selection changed” (fires when the selection has not changed for 0.4 s — not on every arrow key) and “when a file operation finished” (copy, move, delete…; `event_data()` gives `title`, `ok`, `error`, `secs`). Examples: the total size of the selected files in the status bar; a message about long operations and errors.
- Internals: the execution of actions was split by topic (navigation, view, files, tools) — this does not affect how the program works.

### What's new in 0.31
- **Order of menu items**: in Settings → Customize menu items… mode, click an item — “Up” and “Down” at the bottom of the menu move it within its group (between separators), and the first or last one to the neighbouring group. “Defaults” in the menu bar shows all items and restores the default order.
- **Events (Rhai scripts)** — Settings → Advanced → Events: a script at Teka's launch and a script on entering a folder (for example, show the number of photos or turn on a filter in Downloads). `event()` tells which event fired.
- **More thumbnails** (“External decoders” before 0.55) — Settings → Viewer → More thumbnails: any program that can make a PNG from a file (ImageMagick, ffmpeg — a frame of a video, Inkscape) gives thumbnails and preview for its extensions. Ready-made samples are included.
- Internals: the large `app.rs` file was split into several files by topic — this does not affect how the program works.

### What's new in 0.30
- **Editing menus**: Settings → Customize menu items… — a checkbox appears next to each item of the File, Edit, FTP, Tools, Settings menus; clear it to hide the item and click “Done” in the menu bar. Bring it back the same way.
- **Rhai scripts** for custom buttons (Settings → Advanced → Custom buttons): a “Program” that starts with the line `#rhai` (or a path to a `.rhai` file) is a full language with variables, loops, conditions and functions. Data: `dir()`, `other()`, `selected()`, `files()`, `info`, `list`, `exists`, `read_text`, `calc("column expression", path)`; actions: `copy`, `move_to`, `rename`, `recycle`, `mkdir`, `go`, `select`, `command("id")`, `run`, `print`. Actions are performed after the script through the normal queue — they get into the log and are undone with Ctrl+Z. The “+ Example: Rhai” button and the reference are there too.
- **PSD/PSB and TGA**: thumbnails and preview of Photoshop files (the composite image with transparency) and TGA — without third-party codecs, also inside archives.

### What's new in 0.29
- **Custom toolbars and menus** (Settings → Toolbars → Custom toolbars and menus): from any Teka commands and custom buttons. Placement — top, bottom, left, floating (a small window that can be dragged and collapsed) or a separate menu in the menu bar. There are ready-made sets (“Navigation”, “Selection”, “Quick actions”, “My commands”). Show or hide — Panes ▾ → Custom toolbars (or the cross on a floating one).
- **Second windows are restored**: windows opened with Ctrl+N open again with the same tabs after a restart (turn off in Startup and navigation → Home, startup, tabs).
- **Custom button scripts**: `@foreach` … `@next` — repeat for each selected item; `@selectwhere size > 1048576` — select by an expression; `@rename {=upper(stem)}.{=ext}` — rename; `{=expression}` in any line (the custom column language), `{item}`/`{item_name}`, `@if =folder`.

### What's new in 0.28
- **Custom columns with expressions** (Settings → Advanced → Custom columns): the value of a column is computed by an expression, e.g. `round(size / 1024)`, `regex(name, "\d+")`, `days(modified)`, `if(folder, "folder", upper(ext))`. Variables: name, stem, extension, size, modified, created, accessed, folder, path, parent, type, label, status, attributes, depth, now. Functions: if, upper/lower, length, left/right/mid, contains, replace, regex/match/regex_replace, round, year/month/day, days, size_text and others (Ukrainian names work too). An expression error is shown right under the field; ready-made examples are included. Columns are added with right-click on a header → Columns ▸ Custom; they can be used for sorting and grouping.
- **Several windows**: Ctrl+N or File → New window — another Teka window with the same folders but its own panes, tabs and tree. Settings, labels, collections, the log and copying are shared. Dialogs appear in the window you are working with. Close — with the cross or File → Close this window. The preview pane exists only in the main window.

### What's new in 0.27
- **File types** (Settings → File list → File types): for extensions (`jpg; png`) — your own program on double-click (arguments `{path}` `{name}` `{dir}`) and your own lines in the hover tooltip (`{name}` `{ext}` `{size}` `{modified}` `{created}` `{type}` `{dir}` `{path}`).
- **Tab strip at the top**: Settings → Interface → Animations and layout (by default — under the list, together with the status bar).
- **Tab groups**: right-click a tab → Tab groups → “Save the pane's tabs as a group…”; later the group can be opened instead of the pane's tabs, added to them, opened in the other pane or deleted. Folders, formats, labels and colors of the tabs are saved.
- **Printing the file list**: File → Print file list… or Ctrl+P. The columns of the current tab are printed (if several files are selected — only they); the print window shows the pages beforehand (until 0.61 — a page in the browser); to save a PDF choose the printer “Microsoft Print to PDF”.
- **Resuming FTP/SFTP transfers**: files are transferred as “name.number.teka-part” and renamed after the transfer is complete. If the connection breaks, just copy again — the transfer continues where it stopped (both to and from the server) when the file has not changed since.
- File → Exit in background mode now really closes Teka (closing the window still only hides it to the tray).

### What's new in 0.26
- **First-run window**: Explorer replacement, starting with Windows, double-click on the desktop, the built-in photo viewer. Shown once; everything can be changed later in Settings → System → Windows and background mode.
- **Background mode**: Teka's icon in the tray; click — show the window, right-click — “Open Teka” / “Exit Teka”. Closing the window only hides it, so the next opening is instant (tabs in place).
- **Starting with Windows**: Teka starts hidden (only the tray icon). The entry is in the current user's autostart key; turning it off removes it.
- **Double-click on empty space of the desktop** shows Teka (when it runs in the background). If another program on your PC has the same feature, turn it off in one of them.
- Running `Teka.exe` again (from the Start menu, a shortcut) shows the running Teka instead of opening a second copy.

### What's new in 0.25
- **Status icons** (Tools → Status icon, or right-click): flag, important, done, question, in progress, rejected — separate from color labels (a file can have both a label and an icon). The Status column (header → Columns → General), sorting and grouping by it, the “Status icon” condition in filters and advanced search.
- **The bottom utility panel**: the Search, Log and (optionally) Synchronization tabs. Ctrl+F — search, Ctrl+Shift+J — log.
- **Operation log**: time, duration, result, details (from where, to where, which files — in the tooltip), the Undo button, a filter and “Errors only”, “Export to CSV…”. All operations of all time are written to `teka-journal.csv` next to the program (“Full log” opens it in Excel).
- **Synchronization in the bottom panel**: the “To bottom panel” button in the synchronization window (and “Separate window” back).
- **Photo viewer — selection and cropping**: “Select” (C) or Shift+drag; “Copy” (Ctrl+C) — the selection or the whole photo to the clipboard, with rotation and flipping; “Crop and save” (Ctrl+S) — a new file “name (cropped)” next to the original. Esc clears the selection.
- **Hex view of any file**: “Hex” or Ctrl+H in the viewer; binary files without another preview open in hex right away (Shift+Enter on any file). Large files are read in parts.

### What's new in 0.24
- **Comparing with the other pane** (Edit → Compare with other pane, Ctrl+Alt+D): selects in both panes the files that differ (size or date), that are missing in the other pane, that are newer or that are the same.
- **Select empty folders** (Edit → Select other).
- **Power mode** (Edit or Settings → File list → Display): clicks and arrow keys do not reset the selection — handy for picking files from different places of the list. **Space** toggles the selection under the cursor (on a folder it also computes its size), **Insert** — the same and moves on.
- **Linked panes** — a toggle with a chain icon in the menu bar (next to “Two panes”), the Panes menu or Ctrl+Alt+L: entering a subfolder or going up in one pane is repeated in the other (handy for comparing two copies of the same structure).
- **Folder aliases**: type `/downloads`, `/documents`, `/desktop`, `/home`, `/temp`… in the path bar (Ukrainian names work too), also with a subfolder: `/documents\Reports`. Your own — Settings → Advanced → Folder aliases. They also work in scripts (`@go /work`).
- **Drive buttons** above the list (Settings → File list → Display): C: D: E:… with a usage bar; right-click — the drive menu.

### What's new in 0.23
- **Settings → Interface → List font**: the text size in Details (70–160 %) and a monospaced font.
- **Settings → File list → Labels**: your own names and colors for each of the 7 labels (labeled files are not lost — labels are stored by number).
- **Settings → File list → Folder sizes**: compute automatically, optionally only on local drives (not network, not USB sticks).
- **Settings → File operations → Copying**: what to do when a file already exists (ask / replace / skip / rename the new one / replace older), clear “read-only” on copies.
- The **“Defaults for this page”** button at the bottom of the settings window and the **“Reset and backup”** page: save a copy of all settings (a “Backups” folder next to the settings; since 0.43 also “Save as…” anywhere and automatic backups), restore from a copy (the program restarts), reset everything to factory defaults (tabs, labels, collections, filters and custom buttons are kept). Since 0.44 saving and restoring parts, the list of backups, the portable copy on a USB drive and a reset with a choice are in the Settings backups window.
- **Photo viewer**: Ctrl+1…8 — zoom 100…800 %; **F10** or the info button — file data over the photo; **B** or Background — dark / black / white / checkerboard (shows transparency); **T** or the pin — always on top. The choice is remembered (and is also in Settings → Viewer).
- **Duplicates in archives**: the “In archives” checkbox in the duplicate finder — files inside ZIP, 7z, RAR… are compared with the rest (they can be shown, but not deleted from there). MD5 hashes are now remembered between launches.

### What's new in 0.22
- **Compact context menu**: only a few Teka items at the top (for a folder — “Open in new tab”, “Copy names”, “Copy full paths”, “Label ▸”), everything else — in the **“More Teka ▸”** submenu. The full menu — Settings → File list → Display.
- **Synchronization**: “Ignore a 1-hour difference” (daylight saving time, FAT USB sticks), “Ignore seconds”, “Delete extra files first” (in Mirror — when space is short), **saved tasks** (name → “Save task”; open — Tools → Synchronization tasks).
- **Duplicates by MD5** with a choice of precision (the whole file / the first 100, 10, 1 MB); hashes are remembered — a repeated search is faster.
- **Labels are also stored in the file itself** (an NTFS stream) — they are not lost if the file is renamed or moved in File Explorer; the file's modification time does not change. Turn off — Settings → File list → Labels.

### What's new in 0.21
- **Settings in groups**: groups on the left (Colors and fonts, File list, Folder tree, File operations, Viewer, Startup and navigation, Interface, Toolbars) with pages; the search at the bottom also finds words inside the pages.
- New options: **interface scale** (70–200 %), **how to show a label**, **slow double-click** (on/off), **the tree follows the pane** and **collapsing the tree in This PC** (on/off).
- **Labels as the color of the name** of a file or folder (the default). A dot — optionally: Settings → File list → Labels.
- In the context menu, “Label” shows **colored dots** next to the names (the text of a native Windows menu cannot be colored, so an icon shows the color).

### What's new in 0.20 — filters everywhere
- **Copy / Move with a filter**: at the top of the dialog, “Filter from library” — the conditions of a saved filter are used instead of the simple fields.
- **Edit → Select by filter / Deselect by filter** — among the visible items of the active tab.
- **Folder synchronization**: “Filter” — only files that pass a saved filter are compared (for example, “without *.tmp” or “photos only”).
- **Labels by filter**: in the filter library, “Label matching files” — files are automatically shown with a label (a manual label takes precedence, files are not changed).
- **Home / This PC** collapses all branches of the tree and scrolls it to This PC.
- **The “trail” in the path bar**: if you go up (or to This PC), the deeper path where you were stays gray — click it to go back. It disappears when you go to another branch.

### What's new in 0.19
- **The tree follows the pane**: when you open a folder (or switch to the other pane), the tree on the left expands the path This PC → drive → … → folder by itself, highlights the folder and scrolls to it.
- **Filter library** (Tools → Filter library…): named sets of conditions. A condition is a field (name, extension, path, text in the file, size, modified, created, attributes, type file/folder, label or any Windows property: photo dimensions, camera, artist, author…), an operation (matches / does not match / equals / regular expression, more / less / between, in the last N days / earlier / after / before, has / does not have an attribute) and a value (“10 MB”, “dd.mm.yyyy”, “*.jpg;*.png”). Conditions are combined into **“All (AND)” / “Any (OR)” groups**, a group can be negated (“NOT”), and groups can be nested.
- **Advanced mode of the search panel**: the “Advanced mode” checkbox in the header — the same condition editor replaces the simple fields; “Filter from library ▾” inserts a saved filter, “Save to library” saves the current conditions. Search folders, exclusions, archives and result output — as before. The condition is visible in the name of the results tab.
- Fixed: a “spring-loaded” tree node now expands, a “spring-loaded” tab switches at once; the height of the search panel is no longer reset after expanding.

### What's new in 0.18
- **Tab labels and colors**: right-click a tab → “Rename tab…” (empty or “Same as folder name” — the folder name again) and “Tab color ▸”. The color is a strip under the tab and the color of the text. They are kept after a restart and in layouts; pinning is now kept too.
- **Ctrl+wheel in Details** — bigger or smaller text and rows (70–250 %); restore — View → Normal text size. **Large icons** — in the same place, “Large icons in Details”.
- **Spring-loaded folders**: while dragging files, hold them ~1 s over a folder in the list — it opens; over a folder in the tree — it expands; over a tab — it switches to it.
- **The “File already exists” dialog**: thumbnails of both files and an “Or a new name” field — you can give the copy a name of your own.
- **The search panel** remembers its height, and the collapse button shrinks it to the header row (expand — the same button).

### What's new in 0.17
- **A new path bar**: in the active pane it is blue with white text — you see at once which pane you work with. Path parts and › arrows have no background; a highlighted frame appears only under the cursor. The › arrow opens subfolders, ▾ — the history.
- **The tree from the keyboard**: click a folder in the tree — then ↑/↓ move the cursor, → or + expands, ← or − collapses (← on a collapsed one — to the parent), * expands everything under the folder, Enter opens, F2 renames, Esc returns the keys to the file list. While the tree has focus, Del and letters do not act on the list.
- **“Collapse all but the path”** — a button in the tree header, an item in the tree menu, Ctrl+Shift+−.
- **Ctrl+← / Ctrl+→** — previous / next tab (like Ctrl+Shift+Tab / Ctrl+Tab).
- **Manual sorting**: “Sort by ▸ Manual (drag and drop)” — drag files to the place you want (a blue line shows where); the order is remembered for the folder, new files go to the end. To drop a file into a folder, hold Shift (then it is moved into it).

### What's new in 0.16
- **Column order** — drag a column header to another place (a blue line shows where it goes). Name is always first.
- **Width to fit the content** — double-click a column edge in the header.
- **Grouping by any column**: “Group by ▸ By column” — the shown columns or any from the categories (extension, attributes, photo dimensions, artist, camera…). Groups are ordered “naturally” (600 × 400 before 1076 × 226).
- Group captions now span the full width, and group rows no longer become tall when the thumbnail column or checkboxes are on.
- New columns: **Size on disk** (taking clusters and NTFS compression into account), **Folder content** (“12 files, 3 folders”), **Age** (“5 min”, “3 d”, “2 y”).

### What's new in 0.15 — columns
- **Column width is changed only in the header**: point at the border between column names (the ↔ cursor) and drag. There are no more lines across the whole table.
- **The header menu** (right-click anywhere in the header): quick checkboxes “Size, Type, Attributes, Modified, Created, Description”; **Columns ▸** by category — Name and path, Date and time, Size and count, General, Checksums, Documents, Video, Music, Image dimensions, Photo metadata, Programs; **Sort by ▸** (● — the current one, “Reverse order”); **Group by ▸** (ascending / descending / by number of items, “Expand/Collapse all groups”); **Folder format…**
- **New columns**: name without extension, full path, date accessed; Windows properties — dimensions, width, height, color depth and resolution of images, date taken, camera, aperture, exposure, ISO, focal length; duration and parameters of videos; artist, album, genre, year, bitrate of music; authors, subject, pages, words of documents; version, product and description of programs; description, owner, rating, tags. **Checksums** CRC32, MD5, SHA-1, SHA-256. Values appear in the background; any column can be sorted (empty ones at the end).
- **A tab's format is remembered**: the added columns, widths, sorting and grouping of each tab are kept after Teka is closed and in layouts. A format saved “for the folder” takes precedence.
- **Folder format…** — view, sorting, grouping, columns in the desired order, exact widths, “+ Add column ▾”, “Default widths”. To make the format apply to the folder always — Folder ▾ → Save format for this folder.

### What's new in 0.14
- **The search panel at the bottom of the window** (Ctrl+F) — see “File search” above. The filter is now **Ctrl+Shift+L**.
- **A thumbnail column** in Details: View → Thumbnail column (the row height depends on the thumbnail size).
- **Checkbox mode**: Edit → Checkbox mode — a checkbox next to each file; clicking it adds the file to or removes it from the selection without touching the rest.
- **Dragging tabs**: a tab can be dragged to another place of the strip or into the other pane's strip.
- **Copy / move with a filter** (Copy ▾ / Move ▾ → “… with filter”): only files matching a pattern, minus exclusions, by size and age; the folder structure is kept (or everything goes into one folder); in the queue, with Ctrl+Z.
- **Toolbar editor**: Settings → Toolbars → Toolbar buttons — button order (drag by the handle on the left, or “Up” and “Down” below the list), turning buttons on/off, custom buttons among the built-in ones. Custom buttons can be shown in the Tools menu and removed from the toolbar (Settings → Advanced → Custom buttons and scripts).
- In the viewer, the zoom, rotate, slideshow and wallpaper buttons are hidden for documents.

### What's new in 0.13
- **Renaming with a slow double-click**: click an already selected file or folder, pause — and the name becomes an edit field (as in File Explorer).
- **A viewer for any format**: Shift+Enter (or right-click → “View in Teka”) opens the file in the built-in viewer. PDF, Word, Excel, PowerPoint, Markdown (Teka’s own view) — with Windows preview handlers; text and code — with line numbers; Markdown without PowerToys — with its own renderer. ←/→ — neighboring files of the folder. To make a double-click on a document open the viewer too — Settings → Viewer → Photos and documents.
- **F6** — one / two panes, **Ctrl+F6** — panes one above the other or side by side.
- **Hover tooltips** on files: type, size, dates, attributes, a thumbnail for photos (can be turned off in the settings).
- **Dragging** files onto a folder in the tree or onto a tab works as onto a pane: it moves within a drive and copies to another one (Ctrl always copies, Shift always moves).
- **Global filters**: patterns that are never shown (e.g. `Thumbs.db; desktop.ini`) — Settings → File list → Display.
- **Frequently visited folders** — in the “Other favorites ▾” menu.
- **Converting images** (Tools or right-click): JPEG/PNG/BMP/TIFF, quality, scaling to a size or by percent, rotation, next to the original or to the other pane — in batches, in the queue, with Ctrl+Z.
- In a narrow window, toolbar buttons that do not fit go to the “»” menu (before 0.38 they were shown without labels).

### What's new in 0.12
- **A dark Windows context menu** (and a dark window title bar) — matching the theme; the light theme makes them light.
- **Bigger toolbar buttons**; size — Settings → Toolbars → Toolbar buttons (compact / normal / large).
- **Settings → Startup and navigation → Home, startup, tabs**: what the Home button opens (This PC — the default, the home folder, the desktop or a folder of your own), what to show at launch, what a new tab opens. Archives as folders and the question before the Recycle Bin — “File operations → Deleting and archives”, animations — “Interface → Animations and layout”.
- **Animations**: the pane content slides in when folders and drives are opened (deeper — from the right, back — from the left), drive usage bars “fill up”, the tree and the preview pane slide out.
- **View modes**: List (Ctrl+3) and Tiles (Ctrl+4) in addition to Details and Thumbnails.
- **Edit → Select by conditions** (Ctrl+Shift+A): name, size, date modified, attributes, files/folders only; you can also deselect.
- **Its own copy engine**: progress in a separate window (speed graph, files, queue) or on the right of the toolbar — a progress bar, speed, time left, pause, cancel (Settings → File operations → Copying). Several files at once between SSDs and network folders, large files without the Windows cache. If a file already exists — a dialog: the size and date of both files (differences highlighted), “Replace”, “Keep newer”, “Rename new”, “Skip”, “Cancel all”, an “apply to all” checkbox. Moving within one drive is instant.
- **The preview pane shows documents** with Windows preview handlers, like File Explorer: PDF, Word, Excel, PowerPoint, Outlook messages and so on.
- **Photo viewer**: animated GIF, SVG, rotation (R/L), flipping (H/V), slideshow (S, interval), “Wallpaper” (set as the desktop wallpaper). SVG files also get thumbnails. A path to a photo in the path bar opens the viewer.
- **Tabs**: pin (navigation opens a new tab), duplicate (also to the other pane), open the parent, close tabs to the left/right, reopen a closed one; double-click the tab strip — a new tab.
- **Scripts**: `@set x = …` and `{$x}`, `@if … @else … @endif` (conditions `selected`, `exists path`, `ext jpg,png`, `pane left`, `{$x} == …`), `@confirm Text`.

## Reference

### Viewer of photos and documents
- Double-click or Enter on a photo opens a **separate window**: ←/→ (PgUp/PgDn, Space, the wheel) — previous or next photo, Ctrl+wheel or +/− — zoom, 0 — fit, 1 — 100 %, dragging — pan, F11 / Enter / double-click — full screen, Esc — exit. There can be several windows.
- At the top — the File, Edit and View menus and buttons; **the right mouse button on a photo** — a menu with the same actions and “Open with ▸”.
- Rotate (R, L), flip (H, V), slideshow (S), set as wallpaper, rename (F2), move to the Recycle Bin (Del), show in folder. Select an area (C or Shift+dragging) to copy it (Ctrl+C) or crop and save it as a separate file (Ctrl+S).
- At the bottom: name, number, dimensions, format, zoom, file size, decoding time. Neighbouring photos are loaded in advance. Photos are rotated according to EXIF, colours follow the ICC profile.
- Formats: JPEG, PNG, GIF (animated), BMP, TIFF, ICO, SVG, PSD, TGA, HDR, DDS, KRA and others; WebP, HEIC, AVIF, JPEG XL and RAW — through the codecs of Windows.
- **Documents**: PDF, Word (`.docx`, `.doc`), Excel (`.xlsx`, `.xls`), PowerPoint (`.pptx`, `.ppt`), Markdown, text and code — by Teka itself, without other programs; light text on dark if you like (D). For each type you can choose the preview of another program if there is one. Other formats (`.rtf`, `.odt`, `.xlsb`…) — only by such a preview; the rest — in hex (Ctrl+H).
- **Files inside archives** (ZIP, 7z, RAR…) open **without extracting**. A path inside an archive can be typed in the path bar: `D:\photos.zip\Vacation`.
- What opens in Teka and what in a Windows program: Settings → Viewer → Photos and documents.
- “Slideshow” on the toolbar — all photos of the current folder.

### The Servers menu (FTP before 0.36)
- **Servers → Connect…** (Ctrl+Q): FTP, SFTP or WebDAV (HTTPS/HTTP), server, port, user, password, folder; checkboxes “Save the password in Windows Credential Manager” and “add to address book”; for WebDAV — the “Nextcloud” button.
- **Cloud storage** (0.37) — in the same window: Google Drive, OneDrive, Dropbox. Instead of a server — an account name; the address looks like `onedrive://personal/Documents` (it can also be typed in the path bar). On first opening Teka offers “Sign in with browser”; the sign-in key is stored encrypted (DPAPI) in `teka-cloud.dat` next to `teka.json`, so next time no sign-in is needed. Removing an account from the address book signs out of it.
- Cloud storage needs your own client ID (Settings → Advanced → Cloud storage). Google Drive has been checked with the real service, OneDrive and Dropbox only with a test server so far.
- **Servers → Map network drive… / Disconnect…** — Windows drives with a letter.
- **Servers → Address book…** (Ctrl+Shift+Q): saved servers (without passwords) with their type — open, rename, remove; they are also in the folder tree in the Servers group.

### Path bar
- Path parts are buttons: click — go there, middle button — in a new tab, “›” after a part — a list of its subfolders.
- If you went back (Alt+←, Backspace), **the path you came from stays shown in gray italics** — clicking it takes you back.
- A click on empty space of the bar or **Ctrl+L** — type a path by hand (the whole text is selected; Enter — go). You can type a path to an archive or an `ftp://` address.
- **▾** on the right — the folder history of the tab.
- The file list has no stripes and no vertical lines between columns (the borders are visible only in the header).

### Archives (ZIP, 7z, RAR, TAR, GZ, ISO, CAB…)
- **Enter / double-click on an archive** opens it as a folder (read-only); the path bar shows the archive and the folders inside, Up leaves the archive.
- Teka reads ZIP, RAR, 7z, TAR, GZ and CAB by itself (since 0.46); the other formats — through `7z.exe` from **7-Zip or NanaZip** (found automatically, including NanaZip from the Microsoft Store). Archives with a password open too (0.61): ZIP by Teka itself, 7z and RAR with 7-Zip or NanaZip.
- A file from an archive opens with a double-click (it is extracted temporarily).
- **Extract**: copying from an archive to the other pane (button, menu or dragging), “Extract here (to a folder named after the archive)”, “Extract the whole archive to the other pane”. Protection from malicious “../” paths in archives.
- **Compress to archive…** (right-click or the Archive button) — from the selected files and folders; a name ending in **.7z** creates a 7z archive (needs 7-Zip or NanaZip).
- Extracting and compressing go through the operation queue, with Ctrl+Z.

### Metadata
- The preview pane (F3) shows a **Properties** section — everything Windows knows about the file: image dimensions and resolution, camera and exposure (EXIF), duration and bitrate of video/audio, artist and album (ID3), author and page count of documents and so on.
- **“Change properties”** (under the list of properties): title, subject, authors, tags (separated by “;”), comment and star rating. Works for the types Windows allows (JPEG, MP3, MP4, Office documents…; not for .txt). Saving goes through the operation queue, **Ctrl+Z** restores the previous values.

### FTP, SFTP and WebDAV
- Type an address **`ftp://server/folder`** or `ftp://user@server:port/folder` in the path bar (Ctrl+L) — the server opens as a folder (the listing loads in the background).
- If a password is needed, Teka asks for it; the “Save in Windows Credential Manager” checkbox remembers it securely (passwords are never written to `teka.json`). You can also use `ftp://user:password@server` right away.
- **Copy to the other pane** from FTP — download to disk; from disk to a pane with FTP — upload (folders together with their content). Also: rename (F2), new folder (F7), delete from the server (Del, with confirmation — permanently). A file opens with a double-click (downloaded to a temporary folder).
- Saved servers are in the address book and in the tree, in the Servers section; a folder on a server can be added to favorites too.
- **SFTP**: the address `sftp://user@server/folder` (without a name — your Windows user name, port 22). The same actions as for FTP; non-Latin names work.
  - The first connection to a server shows the **key fingerprint** (SHA256) — trust it only if it matches the one your administrator gave you. The key is stored in `known_hosts` next to `teka.json`; if the server's key changes, Teka refuses to connect (protection against spoofing).
  - Sign-in: first the SSH agent (the Windows OpenSSH agent or Pageant), otherwise a password.
  - Limitation: servers with only ed25519 keys and no RSA/ECDSA are not supported (a limitation of the Windows cryptography used by libssh2).
- **WebDAV** (0.35): the address `davs://user@server/folder` (HTTPS, port 443) or `dav://…` (HTTP, port 80); without a name — no sign-in. The same actions as for FTP; non-Latin names work.
  - Nextcloud/ownCloud: `davs://name@cloud.example/remote.php/dav/files/name` (for an account with two-factor sign-in — an app password).
  - Sign-in — Basic, Digest, NTLM or Kerberos, whatever the server asks for (since 0.36). With `dav://` and Basic sign-in the password travels over the network in clear text, so use `davs://` for servers you do not control. Proxy and certificates are the system ones (as in Edge).
  - An interrupted download resumes where it stopped (if the server supports Range); uploads go as a whole file of any size (since 0.36; up to 4 GB before).
- Non-Latin names work on FTP (UTF-8); old servers without UTF-8 show names in the Windows code page.

### Settings (Ctrl+,)
What is on which page — [GUIDE.en.md](GUIDE.en.md#settings-what-is-on-which-page). The search field at the top left finds both pages and options.
- **Interface**: theme — dark, light, same as Windows, black (OLED) or your own; accent color; language and scale; animations, compatible window output.
- **Toolbar**: which buttons to show, in what order and size. What does not fit goes to the “»” menu.
- **Custom buttons**: your own commands on the toolbar — a program and arguments with the placeholders `{path}` (selected files), `{name}`, `{dir}`; examples are included (Notepad, PowerShell here, a script). Each button can get a **key**.
  - **Script**: if “Program” starts with `@`, these are Teka commands, one per line:
    `@go D:\Photos` (go to) · `@newtab [path]` · `@pane left|right|other` · `@select *.jpg; *.png` / `@deselect …` / `@selectall` / `@clear` · `@copyto {other}` / `@moveto path` · `@filter *.txt` · `@run program arguments` · `@status text` · and any command from the Keys page (`@refresh`, `@new_folder`, `@swap`…). Placeholders: `{dir}`, `{other}` (the other pane's folder), `{name}`, `{path}`. Rhai scripts start with `#rhai` (see 0.30).
- **Keys**: all main commands — click a command, then a button below the list: “Change” (and press a new combination), “No key”, “Default”; “All defaults” — for the whole list. Conflicts are highlighted in red. The arrows, Enter, Del, Tab, Esc and Shift+F10 cannot be reassigned.
- **System**:
  - the global key **Ctrl+Alt+E** — show Teka from any program;
  - **Explorer replacement** — folders and drives (double-click on the desktop, in Start and so on) and, with a separate checkbox, Win+E open in Teka, also from programs that ask for the command “open” (0.53). Chosen folders can be left to Explorer. Only the current user's HKCU is changed; turning it off restores everything;
  - **restart as administrator** — for protected folders.
- Teka runs as a single instance: running `Teka.exe <path>` (including from File Explorer with the replacement on) opens the path in the already open window: goes to the tab with that folder or opens a new one.

### Layouts
- Panes ▾ → “Save layout…” — remember the tabs of both panes, two panes, the tree and the preview pane; open them in Settings → Layouts.

### Operation queue and log (Ctrl+Shift+J)
- Copying, moving, deleting, attributes, links and splitting run **one at a time in a queue** — drives do not “fight” each other; work with servers has a queue of its own. Within one copy between SSDs several files go at once. Progress is shown in a window with a speed graph, a pause and the queue, or on the toolbar (chosen in the settings).
- **The operation log** with times. **Ctrl+Z** or Undo reverts: copying (new copies go to the Recycle Bin), moving (moves back), renaming (including batch renaming), a new folder, attributes and dates, links, splitting/joining. Files deleted to the Recycle Bin are restored from the Recycle Bin in the tree (right-click → Restore).

### Preview pane (F3)
- On the right: a large image / thumbnail for photos, videos, PDF and so on; type, size (in bytes), dates, attributes, folder; documents through Windows preview handlers.
- Text files are shown as text (up to 256 KB; UTF-8, UTF-16 and old encodings, e.g. Windows-1251, GBK, Shift-JIS).

### File operations
- Copy / move to the other pane (toolbar, menu, context menu).
- **Dragging** between panes or onto a folder (Shift — move, the right button — a menu with a choice); from other programs into Teka and out of Teka.
- **Clipboard** compatible with File Explorer (Ctrl+C / Ctrl+X / Ctrl+V).
- Delete to the Recycle Bin (Del) or permanently (Shift+Del); “Erase for good…” first overwrites the contents with random data.
- Copying and moving use Teka's own engine: progress, pause, a replace dialog with thumbnails, retrying or skipping files that could not be copied; in the background, the window does not freeze.
- **Renaming right in the list** (F2, the name without the extension is selected; Enter — save, Esc — cancel).
- **Batch rename** (F2 on several files or Shift+F2): a pattern with `*` and `?` (parts of the old name) and the macros `[#]` number, `[N]` name, `[E]` extension, `[D]` date modified, `[T]` time, `[P]` folder name; find and replace, regular expressions with `$1`; case; names from the clipboard; your own sets of rules; a “before → after” preview with a conflict check. **Ctrl+Z** undoes the last rename.
- New folder (F7), Properties (Alt+Enter), “Open with…”, a terminal in the current folder, copying the path.

### Keyboard shortcuts
Enter — open · Backspace / Alt+↑ — up · Alt+←/→ — back/forward · Tab — the other pane ·
Ctrl+T / Ctrl+W / Ctrl+Tab — tabs · Ctrl+N — new window · Ctrl+C/X/V — clipboard · F2 — rename · F5 — refresh ·
F7 / Ctrl+Shift+N — new folder · F3 — preview · Shift+F2 — batch rename · Ctrl+Z — undo ·
+ / − — select / deselect by pattern · Ctrl+1…4 — details / thumbnails / list / tiles · Ctrl+F — search panel · Ctrl+Shift+S — synchronize folders · Ctrl+Shift+D — duplicates · Ctrl+Shift+E — flat view · Ctrl+Shift+J — log · → / ← — expand / collapse a folder · Shift+F10 — context menu from the keyboard · Ctrl+, — settings · Ctrl+Alt+E — show Teka (if enabled) · Del / Shift+Del — delete · Alt+Enter — properties · Ctrl+A — select all ·
Ctrl+L — path · Ctrl+Shift+L — filter and search in the folder (the field in the menu bar) · Ctrl+H — hidden files · Esc — clear the selection / the filter.
The full list (including your changes) is in the program: Help → Keyboard shortcuts. Change them in Settings → Toolbars → Keys.

## Release history (short)
- **2026-12-10 — 0.44.11.** “This PC”: rubber-band and Ctrl/Shift selection of drives.
- **2026-12-10 — 0.44.10.** Autostart via a scheduled task at sign-in; updates clean up old `.old*` files.
- **2026-12-10 — 0.44.9.** Scrollable tab strip with a “»” button (click scrolls, hold lists all tabs).
- **2026-12-10 — 0.44.8.** Single-instance pipe with an answer (survives a hung process), folders from outside open in the last used window, `--quit` on the command line, rubber-band selection, dragging files out to the desktop and other windows, drag image, new “File already exists” window, per-type choice between the viewer and Windows programs.
- **2026-12-10 — 0.44.7.** Single-instance pipe reachable from a normal start when Teka runs as administrator.
- **2026-12-10 — 0.44.6.** Trial DirectX 12 removed — OpenGL only.
- **2026-12-10 — 0.44.5.** Group headers as a band, icons in the tree header, Cyrillic names on FTP, full address in the Server field.
- **2026-12-10 — 0.44.4.** Updates without freezing or a leftover process, privacy option in the installer, code signing preparation, trial DirectX 12, local crash log, collapse the whole tree.
- **2026-12-10 — 0.44.3.** Admin restart without disappearing or freezing; theme-coloured background under the preview handler; the built-in document viewer is on by default; another copy no longer takes over autostart.
- **2026-12-09 — 0.44.2.** More compact path bar with free space at the right and without “This PC” at the start; OneDrive icon from the registry; garbled names shown properly.
- **2026-12-09 — 0.44.1.** Restoring a backup and resetting are applied without restarting the program; clipboard and a context menu in text fields.
- **2026-12-09 — 0.44.** The Settings backups window: saving and restoring parts of the settings, a list of backups with descriptions, portable Teka on a USB drive, a reset that keeps what you choose; your own backup folder.
- **2026-12-09 — 0.43.** Automatic settings backups (daily and before updates), saving a backup elsewhere and “Browse…” for backups, a fixed “Backups” folder, keeping a damaged teka.json; property column names from Windows; Windows dialogs on top of the window; translated drop-down lists; animations in the README.
- **2026-12-09 — 0.42.** Interface languages: English, Polish, German, Spanish, French; by default the Windows language (English if there is no translation); built-in menu items on custom toolbars; the pane split is remembered; Explorer replacement modes and Win+E; “Show in folder”; column resizing that affects only one column; system folder names in the Windows language.
- **2026-12-09 — 0.41.** Teka's own Properties window, Yes/No prompts in Teka's style, a new viewer look and several viewer windows, no white flash, a faster context menu.
- **2026-12-09 — 0.40.** The `TekaSetup.exe` installer with a choice of folder (Program Files by default), shortcuts and background mode; uninstalling through Installed apps.
- **2026-12-09 — 0.39.1.** Highlight of a pressed button.
- **2026-12-09 — 0.39.** Updates from GitHub Releases (check at launch and by hand, download, replacing the exe, restart); Lucide toolbar icons.
- **2026-12-08 — 0.38.1.** No overlapping in the menu bar and favorites bar of a narrow window; proportional split of the panes; system icons of special folders.
- **2026-12-08 — 0.38.** A built-in file index for instant name search (turned on in the settings, off by default).
- **2026-12-08 — 0.37.2.** Icons next to menu items (Lucide), a highlighted icon instead of checkboxes; This PC: left margin and compact rows, as in folders.
- **2026-12-02 — 0.37.1.** This PC with the same columns as folders; the left pane no longer widens after Up.
- **2026-12-02 — 0.37.** Google Drive, OneDrive and Dropbox as folders.
- **2026-12-02 — 0.36.** WebDAV: Digest/NTLM sign-in, non-Latin credentials, files over 4 GB; the Servers menu; the Nextcloud button.
- **2026-12-02 — 0.35.** WebDAV folders, custom buttons in the tree and drive menus, moving items into submenus; automatic builds and releases (GitHub Actions).
- **2026-12-02 — 0.34.** Custom buttons in the context menu, moving items between menus.
- **2026-12-02 — 0.33.** Moving menu items between groups, Rhai events for tab changes and new files.
- **2026-12-02 — 0.32.** Hiding and reordering context menu items, Rhai events for selection and finished operations.
- **2026-12-02 — 0.31.** Order of menu items, Rhai events, external decoders.
- **2026-12-02 — 0.30.** Editing built-in menus, Rhai scripts, PSD/TGA.
- **2026-12-02 — 0.29.** Custom toolbars and menus, restoring second windows, loops and expressions in scripts.
- **2026-12-02 — 0.28.** Custom columns with expressions, several windows (Ctrl+N).
- **2026-12-02 — 0.27.** File types, tab strip at the top, tab groups, printing the list, resuming FTP/SFTP.
- **2026-12-02 — 0.26.** Windows integration: background mode with a tray icon, autostart, double-click on the desktop, first-run window.
- **2026-12-02 — 0.25.** Status icons, the operation log with CSV and synchronization in the bottom panel, selection/copy/crop in the photo viewer, hex view.
- **2026-12-02 — 0.24.** Comparative selection between panes, empty folders, Power mode, linked panes, folder aliases, drive buttons.
- **2026-12-02 — 0.23.** New settings pages, settings reset and backups; viewer improvements; duplicates in archives.
- **2026-12-01 — 0.22.** Compact context menu; synchronization options and tasks; duplicates by MD5; labels in an NTFS stream.
- **2026-12-01 — 0.21.** Settings in groups and new options; labels as the color of the name.
- **2026-12-01 — 0.20.** Filters in copying, selection, synchronization and labels; the path “trail”.
- **2026-12-01 — 0.19.** The filter library and the advanced search mode.
- **2026-12-01 — 0.18.** Tab labels and colors, text size in Details, spring-loaded folders, the replace dialog with thumbnails.
- **2026-12-01 — 0.17.** The new path bar, the tree from the keyboard, manual sorting.
- **2026-12-01 — 0.16.** Reordering columns, auto width, grouping by any column, new columns.
- **2026-12-01 — 0.15.** Column header menu, Windows properties and checksums as columns.
- **2026-12-01 — 0.14.** The search panel, the thumbnail column, checkbox mode, dragging tabs, copying with a filter.
- **2026-12-01 — 0.13.** Slow double-click rename, document viewer, hover tooltips, converting images.
- **2026-12-01 — 0.12.** Dark Windows menus, animations, List and Tiles views, own copy engine, document preview.
- **2026-12-01 — 0.11.** The photo viewer, photos inside archives, the new menu bar, toolbar and tree.
- **2026-12-01 — 0.10.** SFTP.
- **2026-12-01 — 0.9.** Archives through 7-Zip, metadata editing, key remapping, scripts, FTP, Everything search.
- **2026-11-30 — 0.8.** ZIP archives, themes, settings, custom buttons, Explorer replacement.
- **2026-11-30 — 0.7.** The Windows context menu.
- **2026-11-30 — 0.6.** Operation queue and log with undo, labels, collections, tools.
- **2026-11-30 — 0.5.** Duplicate finder.
- **2026-11-30 — 0.4.** Folder synchronization.
- **2026-11-30 — 0.3.** File search.
- **2026-11-30 — 0.2.** Folder sizes, columns, grouping, folder formats, preview pane, thumbnails, batch rename.
- **2026-11-28 — 0.1.** The first version: two panes, tabs, the tree, This PC, sorting, filtering, drag and drop, clipboard, Recycle Bin.
