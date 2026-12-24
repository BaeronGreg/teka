# Where to find things in Teka

**English** · [Українська](GUIDE.md)

A short guide: what you want to do → where to click. Detailed descriptions are in [DOCS.en.md](DOCS.en.md), changes by version in [CHANGELOG.md](CHANGELOG.md).

**Contents:** [The window](#the-window-in-a-minute) · [Folders and tabs](#folders-tabs-panes) · [List view](#list-view) · [Search and selection](#search-and-selection) · [Files](#working-with-files) · [Archives](#archives) · [Photos and documents](#photos-and-documents) · [Servers and clouds](#servers-clouds-other-computers) · [Labels](#labels-and-collections) · [Settings](#settings-what-is-on-which-page) · [Customizing](#buttons-menus-scripts) · [Shortcuts](#most-useful-shortcuts) · [Troubleshooting](#if-something-is-wrong)

## The window in a minute

| Where | What is there |
|---|---|
| Menu bar, left | **File · Edit · Servers · Tools · Settings** |
| Menu bar, right | **View ▾ · Folder ▾ · Panes ▾**, buttons for the tree, thumbnails, preview pane and hidden files, and the **“Search in …”** field |
| Toolbar | Copy, Move, Delete, Archive… Buttons that do not fit are under “»”. **Help** is on the right |
| Left | Folder tree: favorites, drives, Network, Recycle Bin, clouds, collections, servers |
| Middle | One or two panes with tabs. The active one has a colored line |
| Bottom | Search panel (Ctrl+F) and operations log (Ctrl+Shift+J) |

Not sure where something is? **Right-click** a file, a folder, a tab or a column header: most actions are there.

## Folders, tabs, panes

| I want to | How |
|---|---|
| Type a path | **Ctrl+L** or click an empty spot in the path bar |
| See subfolders without opening the folder | “›” after a part of the path |
| Go back, forward, up | **Alt+←**, **Alt+→**, **Backspace** |
| Open, close, reopen a tab | **Ctrl+T**, **Ctrl+W**, **Ctrl+Shift+T** |
| Pin a tab, give it a name or a color | Right-click the tab |
| Stack tabs in two levels, a “✕” on every tab, “+” after the last one | Settings… → Interface → Animations and layout |
| One pane or two | **F6** |
| Panes one above the other | **Ctrl+F6** |
| Browse both panes together | **Ctrl+Alt+L** or Panes ▾ → Link panes |
| Open a second window | **Ctrl+N** |
| Drive buttons above the list | Settings… → File list → Display → Drive buttons |
| Add a folder to favorites | Right-click → “Add to favorites”, or drag it to the favorites bar |
| Save a set of tabs and return to it | Panes ▾ → Save layout…; open it from Settings → Layouts |
| Choose what opens at startup | Settings… → Startup and navigation → Home, startup, tabs |

## List view

| I want to | How |
|---|---|
| Table, thumbnails, list, tiles | **Ctrl+1**, **Ctrl+2**, **Ctrl+3**, **Ctrl+4** |
| Larger or smaller thumbnails and text | **Ctrl+wheel** |
| Add or remove a column | Right-click the table header |
| Group by type, date, size | Right-click the header → Group by |
| Remember the view of a folder | Folder ▾ → Remember the format for this folder |
| Use this view for all folders | Folder ▾ → Make default for all folders |
| Show hidden files | **Ctrl+H** |
| See the size of a folder | Keep the pointer on it or press **Space**; for all — the ruler button or Folder ▾ → Folder sizes |
| See all files of the subfolders in one list | **Ctrl+Shift+E** |
| Expand a folder inside the list | **→**, collapse — **←** |
| Expand folders by clicking their icon; expand drives in This PC; percentages on the bars | Settings… → File list → Display |
| Change the look: dark, light, black (OLED) | Settings… → Interface → Themes and accent |
| Make my own theme | The same page → Custom: start from one colour, change any colour, put a photo under the panes |
| Get a ready-made theme | Pictures and files are in [themes/](themes/README.md); then Custom → Import from file… |

## Search and selection

| I want to | How |
|---|---|
| Quickly find a file in this folder | Start typing its name — the cursor jumps to it |
| Keep only what I need in the list | **Ctrl+Shift+L** and some text or `*.pdf`; **Enter** also searches subfolders |
| Search by text, date, size, in several folders or in archives | **Ctrl+F** |
| Search by name instantly | Start Everything (voidtools) — Teka uses its index by itself; or turn on Teka's own index: Settings… → Startup and navigation → File index for search |
| Save search conditions | Search panel → Presets ▾ |
| Select or deselect by pattern | **+**, **−** |
| Select by size, date, attributes | **Ctrl+Shift+A** |
| Select what differs from the other pane | **Ctrl+Alt+D** |

## Working with files

| I want to | How |
|---|---|
| Copy, cut, paste | **Ctrl+C**, **Ctrl+X**, **Ctrl+V** — works together with File Explorer |
| Copy to the other pane | The Copy button, or drag; with **Shift** — move |
| Choose what to do when dropping files | Drag with the **right** mouse button: copy, move, create shortcuts, archiver items |
| Drag files to another program | Drag them out of the window, or hold them and press **Alt+Tab** |
| Rename | **F2** |
| Rename many files | Select them and press **Shift+F2** |
| Delete to the Recycle Bin, permanently | **Del**, **Shift+Del** |
| Erase a file so that it cannot be brought back | “Delete ▾ → Erase for good…” |
| Save a picture, a link or an attachment from a browser or a mail program | drag it onto a pane of Teka |
| Get a deleted file back | Recycle Bin in the folder tree → right-click → Restore |
| Undo the last action | **Ctrl+Z** |
| See what is running and what was done | **Ctrl+Shift+J** |
| Choose what happens when a file already exists | Settings… → File operations → Copying |
| Be asked before copying or moving | Settings… → File operations → Deleting and archives |
| Make two folders the same | **Ctrl+Shift+S** |
| Find duplicate files | **Ctrl+Shift+D** |
| Change dates and attributes, create a link, split a file | Right-click → Tools |
| Copy the full path | **Ctrl+Shift+C** |
| Open a terminal in this folder | Tools → Terminal here |
| Get a list of files in Excel | Edit → Copy other → List for Excel |

## Archives

| I want to | How |
|---|---|
| Look inside an archive | Double-click — it opens like a folder |
| Extract | Right-click → “Extract here”, or copy files to the other pane |
| Compress | Select → right-click → “Compress to archive…” (`.zip` or `.7z`) |
| Open archives from the desktop in Teka | Settings… → System → Windows and background mode → “Open archives in Teka…” |
| View a file from an archive | Double-click it: photos, texts and PDFs open without extracting |
| Open archives in 7-Zip, WinRAR or another program | Settings… → File operations → Deleting and archives |

Teka reads ZIP, RAR, 7z and TAR itself. ISO and rare formats need the free 7-Zip or NanaZip.

## Photos and documents

| I want to | How |
|---|---|
| View a photo, a PDF, a text | Double-click |
| View any file in Teka | **Shift+Enter** |
| Menu of actions on a photo: rotate, copy, open in another program | **Right mouse button** on the photo in the viewer |
| Cut out a part of a photo | In the viewer press **C**, select the area; **Ctrl+S** saves it as a separate file |
| Preview next to the list | **F3** |
| Slideshow | Tools → Slideshow |
| Change the format or size of photos | Tools → Convert images… |
| Choose who shows a document: Teka or another program | Settings… → Viewer → Photos and documents |
| Change the author, tags, rating | **F3** → Change properties |

## Servers, clouds, other computers

| I want to | How |
|---|---|
| Connect to FTP, SFTP, WebDAV, Nextcloud | **Ctrl+Q** |
| Google Drive, OneDrive, Dropbox | First the client ID: Settings… → Advanced → Cloud storage. Then **Ctrl+Q** |
| Saved servers | **Ctrl+Shift+Q** or Servers in the tree |
| Computers of the home network | Network in the tree, or `\\computer` in the path bar |
| Network drives | This PC, in the tree and in the pane |
| Map or disconnect a network drive | Servers → Map network drive… ; right-click a shared folder → “Map as a drive…” |

If a network drive is marked “not connected”, open it: Teka connects it with the sign-in saved in Windows, or shows why it cannot. If the server wants a password, press “Sign in to the server…”.

## Labels and collections

| I want to | How |
|---|---|
| Mark a file with a color | Right-click → Label |
| Label files automatically | Tools → Filter library… |
| Gather files from different folders without copying | Right-click → Collection |
| Use my own label names and colors | Settings… → File list → Labels |

## Settings: what is on which page

Open with **Ctrl+,**. The fastest way is the **“Search settings”** field at the top left: it searches both pages and individual options and highlights what it finds. Changes take effect after “Apply” or “OK”. “Page defaults” restores the factory values of the open page only.

![The settings window: groups on the left, options in cards on the right](docs/settings-en.png)

| Group | Page | What is there |
|---|---|---|
| **Interface** | Themes and accent | Dark, light, black (OLED) or your own theme, colors, background photos, import and export |
| | Language and scale | Language, size of the whole interface; your own translation |
| | List font | Text size, monospaced font |
| | Animations and layout | Animations, compatible window output, panes one above the other, tabs at the top, tab stacks |
| **File list** | Display | Checkboxes, tooltips, drive buttons, clicks on icons, This PC, compact menu, hiding files by pattern |
| | Folder sizes | Calculate sizes automatically or under the pointer |
| | Folder formats | Own sorting, columns and widths for particular folders; what a folder without its own format uses |
| | File types | Your own program and tooltip for extensions |
| | Context menu | Which items to show and in what order |
| | Labels | How labels look, their names and colors |
| **Startup and navigation** | Home, startup, tabs | What opens at startup and in a new tab, update check |
| | Folder tree | Whether the tree follows the active pane; order, visibility and state of its sections |
| | File index for search | Instant search by name: Everything or Teka's own index |
| **File operations** | Copying | What to do when a file already exists, the progress window, several files at once |
| | Deleting and archives | Ask before deleting, copying or moving; what opens archives |
| **Viewer** | Photos and documents | What opens in Teka and what in a Windows program |
| | More thumbnails | A frame of a video, GIMP, Illustrator and others: a check mark is enough if the needed program is there |
| **Toolbars** | Toolbar buttons | Size, order, which buttons to show |
| | Custom toolbars and menus | Your own toolbars at the top, bottom, left |
| | Keys | All keyboard shortcuts |
| **System** | Windows and background mode | Replacing File Explorer, Win+E, starting with Windows, tray icon, administrator rights |
| | Reset and backup | Save, move, restore or reset the settings; how often to back them up |
| **Advanced** | Custom buttons and scripts | Your own buttons for programs and commands |
| | Events (Rhai scripts) | Actions that run by themselves |
| | Custom columns | Columns calculated by a formula |
| | Folder aliases | Short names: `/work` instead of a long path |
| | Cloud storage | Client IDs of Google Drive, OneDrive, Dropbox |
| | Other programs and assistants | Commands for scripts, access for AI assistants (MCP) and permission to change files; all off by default |

## Buttons, menus, scripts

| I want to | How |
|---|---|
| My own button for a program | Settings… → Advanced → Custom buttons and scripts |
| Hide or reorder items of File, Edit and other menus | Settings → Customize menu items… |
| Hide items of the right-click menu | Settings… → File list → Context menu |
| Change a shortcut | Settings… → Toolbars → Keys |

## Most useful shortcuts

| Key | Action | Key | Action |
|---|---|---|---|
| **Tab** | Other pane | **Ctrl+F** | Search panel |
| **Enter** | Open | **Ctrl+Shift+L** | Filter in the folder |
| **Backspace** | Folder up | **Ctrl+L** | Type a path |
| **F2** | Rename | **Ctrl+Z** | Undo |
| **F3** | Preview pane | **Ctrl+H** | Hidden files |
| **F5** | Refresh | **Ctrl+T** | New tab |
| **F7** | New folder | **Ctrl+,** | Settings |
| **Alt+Enter** | Properties | **Shift+F10** | Context menu |

The full list with your changes: **Help → Keyboard shortcuts**.

## If something is wrong

| What happened | What to do |
|---|---|
| A pane shows “Reading…” for a long time | The drive is spinning up or answers slowly. You can keep using Teka |
| Something works wrongly | **Help → Report a problem**: a short form on GitHub, the versions are already filled in |
| The window froze or the program closed | **Help → Crash log** shows what happened. The log is not sent anywhere |
| The window flickers or blinks | Settings… → Interface → Animations and layout → “Compatible window output”, then restart Teka; also a checkbox in the installer |
| The window closed but Teka is running | Background mode is on: the icon near the clock, right-click → “Exit Teka” |
| No access to a folder | The **Admin** button on the toolbar |
| Folders open in File Explorer | Settings… → System → Windows and background mode → Replace File Explorer |
| A button, a menu item or files disappeared | “Page defaults” in the settings; for files — **Ctrl+H** and “Global filters” on the Display page |
| I want everything back as it was | Settings → Settings backups… |
| New version | **Help → Check for updates** |

Settings are stored in `teka.json`: next to `Teka.exe` in the portable version, or in `%APPDATA%\Teka` if Teka is installed in Program Files.
