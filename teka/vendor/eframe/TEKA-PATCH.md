# eframe 0.37.0 — Teka patch

Copy of eframe 0.37.0 from crates.io (MIT OR Apache-2.0, https://github.com/emilk/egui) with one change.

Change: `PRESENT_HOOK` in `src/lib.rs`, called in the two places of `src/native/glow_integration.rs` that
swap the buffers (the main/deferred windows and immediate viewports). When the hook is set and returns true,
`swap_buffers` is skipped: `teka/src/present.rs` shows the frame through GDI instead ("Compatible window
output" setting). Without the hook eframe behaves as upstream. On an eframe upgrade re-apply the change.
