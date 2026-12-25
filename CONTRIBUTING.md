# Contributing to Teka

Bug reports, ideas, translations and pull requests are all welcome. English and Ukrainian are both fine.

## Reporting bugs and suggesting features
Open an [issue](https://github.com/BaeronGreg/teka/issues/new/choose) and pick a form, or press *Help → Report a problem* in Teka: the versions are filled in for you. Please check first that the problem is still there in the [latest release](https://github.com/BaeronGreg/teka/releases/latest).

Report security problems privately, as described in [SECURITY.md](SECURITY.md).

## Building
You need Windows, [Rust](https://rustup.rs) and Visual Studio Build Tools 2022 with the C++ and Windows SDK components. Then run in the repository folder:

```powershell
.\build.ps1
```

For everyday work a debug build is faster:

```powershell
cd teka
cargo build
```

## Tests
Close Teka before running the tests: one of them uses the same pipe as the running program.

```powershell
cd teka
cargo test -- --test-threads=1
```

CI runs the same tests for pull requests that change more than documentation.

## Finding your way around
- [STRUCTURE.en.md](STRUCTURE.en.md) — the code map and “where to change what” recipes. Start here.
- [CLAUDE.md](CLAUDE.md) — working rules and known traps of egui, Win32 and the shell. Useful for people too.
- [ROADMAP.en.md](ROADMAP.en.md) — plans.

## Pull requests
1. For a large change, open an issue first so we can agree on the approach.
2. Keep one topic per pull request.
3. New behaviour should normally be a setting that is off by default, so that Teka does not change for people who are used to it.
4. Interface text in the code is Ukrainian and is also the translation key. Wrap it in `t("…")` or `tr!("…")` where it is shown, or in `k!("…")` when it is stored in a table or given to a menu or button helper (the compiler will ask for it), and add a `uk:`/`en:` pair to `teka/assets/lang/en.txt`. If you do not know Ukrainian, say so in the pull request and we will help with the wording.
5. Write code comments in English.
6. Take colours from `crate::theme::pal()`, so that the dark, light, black and custom themes all work.
7. Describe what you changed and how you checked it. Add a screenshot if the look changed.
8. Leave the version number alone: pushing a new version to `main` publishes a release, so maintainers change it.

Some features touch the system: the installer, Explorer replacement, autostart. Test them carefully; the debug build has a sandbox for the installer, described in CLAUDE.md.

## Testing with an assistant (debug build)
A debug build has an MCP server that drives a test copy of Teka: it starts the copy, clicks, types, runs commands, reads the window as text and takes pictures, without the real mouse and without taking the focus. A published build never has these tools: it reads and, if the user has allowed it, asks for changes of files one by one.

1. Build: `cargo build` in `teka` (the exe is in the `debug` folder of the target directory).
2. Connect it, for example to Claude Code (replace the path):
   ```powershell
   claude mcp add teka-test --scope user -e TEKA_TEST_API=1 -- "C:\path\to\target\debug\Teka.exe" --mcp
   ```
3. In a new chat ask it to start the test copy. The tools are `test_start`, `test_do` (a list of steps) and `test_quit`; the steps are described in the tool itself and in `teka/src/testapi.rs`.

The same steps work from the command line: start the exe with the variable `TEKA_TEST_API=1`, then `Teka.exe --do "click:Settings" tree "shot:C:\t.png"`. `TEKA_TEST_AT=x,y` is the place on the screen for second windows.

More steps for windows: `dlg:<name>` opens a dialog that otherwise needs a server, a crash or an update (`App::test_dialog`), `focus` tells what has the keyboard, `shiftdrag:`/`ctrldrag:<x>,<y>,<x2>,<y2>` drag with a key, `hold:`/`shifthold:`/`ctrlhold:` keep the button down until `drop:<x>,<y>`, `xy:<x>,<y>` clicks at a place, `rxy:<x>,<y>` with the right button, `drag:<x>,<y>,<x2>,<y2>` drags. Type into a field in the same `--do` call that opened it: the next call takes the focus away. A test copy cannot use the windows of Windows, so variables answer for them: `TEKA_TEST_PICK=<path>` (what “Browse…” gives), `TEKA_TEST_FREE=<file with a number>` (free space in bytes), `TEKA_TEST_REFUSE=1` (“No” to the question about administrator rights), `TEKA_TEST_LAUNCH=<file>` (programs are written down instead of started).

The installer can be tried without touching the system: `TEKA_SETUP_TEST=<folder>` keeps its shortcuts there and its registry entry under `Software\TekaTest`.

The copy keeps its settings in `teka.json` beside the exe and does not touch an installed Teka, but **it works on real files**: let it work in a folder made for tests. Right-click menus drawn by Windows, dialogs of Windows and dragging files out of the window cannot be driven this way.

## Translations
Translations live in `teka/assets/lang/<code>.txt`. The “Translations” section of the [README](README.md) explains the format and how to add a language. Corrections to existing translations are welcome too.

## License
By contributing you agree that your contribution is released under the project's [MIT license](LICENSE).
