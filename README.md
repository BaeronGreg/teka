<div align="center">

<img src="docs/teka-icon.png" width="112" alt="Teka icon">

# Teka File Manager

**A fast two-pane file manager for Windows.**

An alternative to File Explorer with tabs, folder sizes, archives that open as folders and a built-in photo viewer.<br>
A native app written in Rust. One file, free and open source, no account.

[![Release](https://img.shields.io/github/v/release/BaeronGreg/teka?label=release&color=ffb900)](https://github.com/BaeronGreg/teka/releases/latest)
[![CI](https://github.com/BaeronGreg/teka/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/BaeronGreg/teka/actions/workflows/ci.yml)
[![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4)](#download)
[![Rust + egui](https://img.shields.io/badge/Rust-egui-b7410e?logo=rust)](#building-from-source)
[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f)](LICENSE)

### [⬇ Download the installer](https://github.com/BaeronGreg/teka/releases/latest/download/TekaSetup.exe) · [Portable version](https://github.com/BaeronGreg/teka/releases/latest/download/Teka.exe)

<sub><b>The window flickers or blinks?</b> Turn on Settings → Interface → Animations and layout → Compatible window output and restart Teka.</sub>

[Website](https://baerongreg.github.io/teka/) · [Features](#features-at-a-glance) · [What's new](CHANGELOG.md) · [User guide](DOCS.en.md) · [Plans](ROADMAP.en.md) · [Contributing](CONTRIBUTING.md) · [Українська](README.uk.md)

[![Teka video tour](docs/teka-demo.webp)](docs/teka-demo.mp4)

<sub>36-second tour: two panes and folder sizes, the photo viewer, archives, copying, a theme from one colour, ready-made themes. [Full-quality MP4](docs/teka-demo.mp4)</sub>

</div>

The interface is available in **English, Ukrainian, Polish, German, Spanish, French and Simplified Chinese**. By default it follows the Windows display language (any other language falls back to English); it can be changed in Settings → Interface → Language and scale.

The portable `Teka.exe` keeps its settings in `teka.json` next to it; the installer is `TekaSetup.exe`. The interface is built with [egui](https://github.com/emilk/egui).

![Teka: thumbnails in the left pane, details in the right one](docs/teka-en.png)

## Features at a glance
- Two panes with tabs, a folder tree, This PC with drive groups and usage bars.
- Columns: Windows properties, checksums, custom columns with expressions; grouping by any column and manual sorting; thumbnails, tiles, list.
- Search in the bottom panel (AND/OR conditions, a filter library, instant name search through a running Everything or an optional built-in index), folder synchronization, duplicate finder (MD5, including inside archives).
- Color labels, status icons, collections, batch rename, attributes and dates, links, splitting and joining files.
- An operation queue with its own copy engine (pause, replace dialog with thumbnails), a log with Ctrl+Z undo and CSV export.
- Archives as folders (ZIP, RAR, 7z, TAR — no other programs needed), FTP, SFTP and WebDAV (Nextcloud, NAS; Basic/Digest/NTLM sign-in, files over 4 GB), Google Drive, OneDrive and Dropbox (sign-in in the browser; needs your own client ID; OneDrive and Dropbox have only been tried on a test server so far).
- A viewer for photos (zoom, rotate, crop, slideshow, right-click menu, several windows), documents (PDF, Word, Excel, PowerPoint, Markdown — no other programs needed, optionally dark), text and hex; PSD and TGA thumbnails, external decoders (ImageMagick, ffmpeg…).
- Its own Properties window, the full Windows context menu plus Teka items, remappable keys.
- Dark, light and black (OLED) themes and a theme editor: start from one colour, add background photos, share themes as files.
- Dragging with the right mouse button asks what to do; network drives can be mapped and disconnected; optional two-level tab stacks.
- Scripts: simple `@commands` and the Rhai language, event scripts (startup, entering a folder, selection, tab, new files, finished operation).
- For AI assistants (optional, off by default): an MCP server that lists and finds files and, if you allow it, changes them, asking you before each change; commands for scripts, AutoHotkey and Stream Deck.
- Your own translation: a text file made by Teka, shown as soon as you save it.
- Customizable menus and toolbars: hide, reorder and move built-in menu items, custom buttons, toolbars and menus; several windows (Ctrl+N).
- Windows integration (all optional): replace File Explorer for folders and Win+E, background mode with a tray icon, start with Windows, double-click on the desktop.
- Updates from GitHub Releases.

Menu icons come from [Lucide](https://lucide.dev) (ISC license, see `teka/assets/menuicons/LICENSE`).

**Where to find things: [GUIDE.en.md](GUIDE.en.md).** Full user guide: [DOCS.en.md](DOCS.en.md); plans: [ROADMAP.en.md](ROADMAP.en.md); code map: [STRUCTURE.en.md](STRUCTURE.en.md). Ukrainian originals: [DOCS.md](DOCS.md), [ROADMAP.md](ROADMAP.md), [STRUCTURE.md](STRUCTURE.md).

## In action

**Copying** — 10,000 small files (39 MB) from one SSD to another, Teka and Windows Explorer side by side (measured on one PC; the Explorer dialog is in the Windows display language):

![Copying 10,000 small files: Teka done in 2.4 s, Windows Explorer in 16.2 s](docs/teka-copy-race-en.webp)

**Two panes** — select photos and drag them into the other pane to copy:

![Selecting three photos and dragging them into the other pane](docs/teka-panes.webp)

**Folder tree** — it follows the folder you open, takes files dropped onto a folder, and stays smooth with thousands of subfolders:

[![Dropping a file onto a folder in the tree, the tree following the open folder, a folder with 3,000 subfolders](docs/teka-tree.webp)](docs/teka-tree.mp4)

**Search** — the search panel looks in the active pane's folder, also inside archives:

![Searching for “png” in a folder and inside a ZIP archive](docs/teka-search.webp)

**Photo viewer** — opens with a double-click, arrows go to the next photo:

![The photo viewer window going through photos](docs/teka-viewer.webp)

**Custom themes** — start from one colour (it becomes the accent, the rest follows in the same hue), change any colour, put your own photo under the file panels (one across both or a different one for each), save and share themes. Ready-made themes with pictures: [themes/](themes/) or `teka-themes.zip` in the [release](https://github.com/BaeronGreg/teka/releases/latest). Click for the video:

[![Speed-up: a theme from one colour, a few colours tuned by hand, a background photo, then ready-made themes](docs/teka-themes.webp)](docs/teka-themes.mp4)

## Download
Ready-made files are in **Releases** (built automatically by GitHub Actions for every new version in `main`):
- **`TekaSetup.exe`** — the installer: choose a folder (by default `C:\Program Files\Teka`), Start menu and desktop shortcuts, background mode with an icon by the clock; uninstall via Settings → Apps → Installed apps. Without a window: `TekaSetup.exe --install --silent` (`--dir="folder"`, `--desktop`), `Teka.exe --uninstall --silent`.
- **`Teka.exe`** — the portable version: put the file in any folder and run it.

Requires Windows 10 1903 or later (x64). Release files are built by GitHub Actions from this repository.

**The window flickers or blinks?** Turn on Settings → Interface → Animations and layout → “Compatible window output” and restart Teka. It bypasses graphics driver settings such as G-SYNC and forced vertical sync.

## Building from source
1. [Rust](https://rustup.rs) (the **MSVC** toolchain; the version is set by `teka/rust-toolchain.toml`).
2. Visual Studio Build Tools 2022 with the “C++” and “Windows SDK” components.
3. In PowerShell, in the repository root:
   ```powershell
   .\build.ps1
   ```
   The script builds the release, puts `Teka.exe` next to it and embeds the icon and version.
   Tests: `cargo test` in the `teka` folder.

## Translations
**For everybody:** *Settings → Interface → Language and scale → Your own translation* makes a text file that you can translate in Notepad; Teka shows it at once. If you would like your language to be built in, attach the file to an [issue](https://github.com/BaeronGreg/teka/issues).

**For developers:**

The source text in the code is Ukrainian and doubles as the translation key. Translations live in `teka/assets/lang/<code>.txt` as line pairs:
```text
uk: Копіювати
en: Copy
```
Available: `en`, `pl`, `de`, `es`, `fr`, `zh-CN` (Ukrainian is the source). To add a language, copy `en.txt`, replace `en:` with the language code, translate those lines, add the language to `LANGS` and its Windows language ID to `system_lang` in `teka/src/i18n.rs`. The test `languages_match_english` checks that every language has all lines and the same `{}` placeholders. Corrections of the translations are welcome.

## Code signing policy
Once approved: free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Release files are not signed yet. We plan to apply to SignPath Foundation again as the project grows.

- Signed files: `Teka.exe` and `TekaSetup.exe` from [Releases](https://github.com/BaeronGreg/teka/releases). They are built from this repository by [GitHub Actions](.github/workflows/ci.yml); every signing request is approved manually.
- Committers and reviewers: [BaeronGreg](https://github.com/BaeronGreg), [RainbowPlayer](https://github.com/RainbowPlayer)
- Approvers: [BaeronGreg](https://github.com/BaeronGreg)

## Privacy policy
See [PRIVACY.md](PRIVACY.md). In short: Teka collects no data about you or your files and has no telemetry. This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it; the only request made without an explicit action is the check for a new version on GitHub, which can be turned off in the installer and in the settings.

## Support
Teka is free. If it is useful to you, you can support its development:

[![Buy Me a Coffee](https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png)](https://buymeacoffee.com/baeronsogif)

## License
MIT — see [LICENSE](LICENSE).
