# Contributing to Teka

Bug reports, ideas, translations and pull requests are all welcome. English and Ukrainian are both fine.

## Reporting bugs and suggesting features
Open an [issue](https://github.com/BaeronGreg/teka/issues/new/choose) and pick a form. Please check first that the problem is still there in the [latest release](https://github.com/BaeronGreg/teka/releases/latest).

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
4. Interface text in the code is Ukrainian and is also the translation key. Wrap it in `t("…")` or `tr!("…")` and add a `uk:`/`en:` pair to `teka/assets/lang/en.txt`. If you do not know Ukrainian, say so in the pull request and we will help with the wording.
5. Write code comments in English. Older comments are in Ukrainian; translate them when you change the code around them.
6. Take colours from `crate::theme::pal()`, so that the dark, light, black and custom themes all work.
7. Describe what you changed and how you checked it. Add a screenshot if the look changed.
8. Leave the version number alone: pushing a new version to `main` publishes a release, so maintainers change it.

Some features touch the system: the installer, Explorer replacement, autostart. Test them carefully; the debug build has a sandbox for the installer, described in CLAUDE.md.

## Translations
Translations live in `teka/assets/lang/<code>.txt`. The “Translations” section of the [README](README.md) explains the format and how to add a language. Corrections to existing translations are welcome too.

## License
By contributing you agree that your contribution is released under the project's [MIT license](LICENSE).
