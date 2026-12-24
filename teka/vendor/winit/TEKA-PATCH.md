# winit 0.30.13 — Teka patch

Copy of winit 0.30.13 from crates.io (Apache-2.0, see LICENSE) with two changes. The non-Windows
platform code, examples, tests and docs are removed (they are cfg-gated off on Windows).

Change: `src/platform_impl/windows/event_loop.rs`, the `TASKBAR_CREATED` branch — the window state
lock is released before `set_skip_taskbar` is called. ITaskbarList can deliver `TaskbarCreated` to the
same window again while the call is in progress; the nested handler then waited forever on the same
`std::sync::Mutex`. It happened at logon: Teka autostarts while Explorer creates the taskbar
(Teka 0.46.29). Drop this folder and the `[patch.crates-io]` entry when an upstream winit release fixes it.

Change 2 (Teka 0.49.3): `platform::windows::LAST_DRAG_KEY_STATE` keeps `grfKeyState` of the last `DragEnter`
(`drop_handler.rs`), so Teka knows that files are dragged in with the right button. Keep it as long as winit's
drag events do not report the button.

Change 3 (Teka 0.51.1): `platform::windows::NEVER_ACTIVATE` — windows are shown with `SW_SHOWNA` and `force_window_active`
does nothing. Set only in test copies (`src/testapi.rs`), so that a test does not take the focus from the person who works
at the computer; false in every published build.

Change 4 (Teka 0.56): `platform::windows::VIRTUAL_DROP` — a drag without `CF_HDROP` (a picture or a link from a browser,
an attachment from a mail program) is offered to Teka (`src/virtdrop.rs`), which names and receives the files; winit itself
refuses such drags. The effect is always “copy”.

Change 5 (Teka 0.56.1): `drop_handler.rs`, `DragPicture` — the drag is passed on to `IDropTargetHelper` of the shell, so the
picture of what is dragged stays under the pointer over the window of Teka too.
