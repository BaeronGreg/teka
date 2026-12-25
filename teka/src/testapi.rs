//! Driving a test copy from inside: `Teka.exe --do <step> <step> …` clicks, types and reads the window without the real
//! mouse and keyboard, so a check runs while the owner works. `teka-diag/runtest.py` starts the copy on the monitor for
//! tests, or with `--hide` on a Windows desktop of its own, where nobody sees it. The windows never take the focus:
//! `builder`, winit's `NEVER_ACTIVATE`, `system::raise_window`. (Refusing activation in a WH_CBT hook does not do: the
//! other program loses the focus all the same.)
//!
//! Only in builds with debug assertions, and there only in a copy started with `TEKA_TEST_API=1`: the published Teka
//! has none of this. Steps — see `step`. Not possible here: native menus and dialogs (they stop the frames) and
//! dragging (it reads the real cursor and could drop files into another program).

use eframe::egui::{self, accesskit, Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What a window of Windows for choosing a file or folder would give: a test copy cannot use those windows.
pub fn picked() -> Option<std::path::PathBuf> {
    std::env::var_os("TEKA_TEST_PICK").filter(|_| enabled()).map(Into::into)
}

pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TEKA_TEST_API").is_some_and(|v| v == "1"))
}

/// Every window of Teka is built through this: shown without the focus, and not on the main screen
/// (`TEKA_TEST_AT=x,y`; the main window has its place from the settings).
pub fn builder(b: egui::ViewportBuilder) -> egui::ViewportBuilder {
    if !enabled() {
        return b;
    }
    winit::platform::windows::NEVER_ACTIVATE.store(true, std::sync::atomic::Ordering::Relaxed);
    let b = b.with_active(false);
    match std::env::var("TEKA_TEST_AT").ok().and_then(|s| s.split_once(',').and_then(|(x, y)| Some(Pos2::new(x.parse().ok()?, y.parse().ok()?)))) {
        Some(p) if b.position.is_none() => b.with_position(p),
        _ => b,
    }
}

/// One element of a window, in points.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    role: String,
    name: String,
    value: String,
    state: Option<bool>,
    enabled: bool,
    act: bool,
    rect: Rect,
}

/// A line of text or a small picture as it was painted, for a look at the layout (`drawn`).
struct Drawn {
    /// Empty — a picture.
    text: String,
    rect: Rect,
    clip: Rect,
    /// Shortened with “…”.
    short: bool,
    ink: egui::Color32,
    /// The background under its middle.
    paper: egui::Color32,
}

#[derive(Default)]
struct Win {
    title: String,
    items: Vec<Item>,
    /// The element that has the keyboard.
    focus: Option<Item>,
    /// What the last pass has painted and nothing covers (`drawn`).
    drawn: Vec<Drawn>,
    /// Events for the next passes, a batch for each.
    events: VecDeque<Vec<Event>>,
    /// Passes drawn.
    passes: u64,
    seen: Option<Instant>,
}

#[derive(Default)]
struct Shared {
    /// A script is running: the real mouse and keyboard are ignored.
    running: bool,
    wins: HashMap<ViewportId, Win>,
    /// Every painted text, for finding what is not translated (`texts`).
    texts: std::collections::BTreeSet<String>,
    /// Those of them that did not fit: shortened with “…” or cut by the edge of their place (`cut`).
    cut: std::collections::BTreeSet<String>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g: MutexGuard<Option<Shared>> = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Shared::default))
}

/// The hook into egui: gives our events instead of the real ones and remembers what is in the windows.
#[derive(Default)]
struct Hook(Vec<ViewportId>);

pub fn install(ctx: &egui::Context) {
    if enabled() {
        ctx.enable_accesskit();
        ctx.add_plugin(Hook::default());
    }
}

impl egui::Plugin for Hook {
    fn debug_name(&self) -> &'static str {
        "testapi"
    }

    fn input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let id = raw.viewport_id;
        self.0.push(id); // immediate windows are drawn inside the pass of the main one
        ctx.enable_accesskit(); // the system turns it off when no reader is connected
        let more = with(|s| {
            let running = s.running;
            let w = s.wins.entry(id).or_default();
            w.title = raw.viewports.get(&id).and_then(|v| v.title.clone()).unwrap_or_default();
            w.seen = Some(Instant::now());
            if !running {
                return false;
            }
            raw.events.retain(|e| {
                !matches!(e, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseWheel { .. } | Event::Key { .. } | Event::Text(_) | Event::ModifiersChanged(_) | Event::Copy | Event::Cut | Event::Paste(_))
            });
            raw.focused = true;
            if let Some(v) = raw.viewports.get_mut(&id) {
                v.focused = Some(true);
            }
            raw.events.extend(w.events.pop_front().unwrap_or_default());
            !w.events.is_empty()
        });
        if more {
            ctx.request_repaint_of(id);
        }
    }

    fn output_hook(&mut self, _ctx: &egui::Context, out: &mut egui::FullOutput) {
        let Some(id) = self.0.pop() else { return };
        let items = out.platform_output.accesskit_update.as_ref().map(|u| {
            // from left to right, from top to bottom: egui gives them in any order, and `#N` meant another thing each time
            let mut v: Vec<Item> = u.nodes.iter().filter_map(|(_, n)| item(n)).collect();
            v.sort_by(|a, b| (a.rect.left(), a.rect.top()).partial_cmp(&(b.rect.left(), b.rect.top())).unwrap_or(std::cmp::Ordering::Equal));
            (v, u.nodes.iter().find(|(id, _)| *id == u.focus).and_then(|(_, n)| item(n)).filter(|i| i.role != "Window"))
        });
        with(|s| {
            out.shapes.iter().for_each(|c| painted(&c.shape, c.clip_rect, s));
            let mut sheet = Sheet::default();
            out.shapes.iter().for_each(|c| sheet.add(&c.shape, c.clip_rect));
            let w = s.wins.entry(id).or_default();
            w.passes += 1;
            w.drawn = sheet.drawn;
            if let Some((i, f)) = items {
                w.items = i;
                w.focus = f;
            }
        });
    }
}

/// The shapes of a pass in the order in which they are painted.
#[derive(Default)]
struct Sheet {
    drawn: Vec<Drawn>,
    /// Filled areas, for the background of a text.
    areas: Vec<(Rect, egui::Color32)>,
}

impl Sheet {
    fn add(&mut self, s: &egui::Shape, clip: Rect) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| self.add(s, clip)),
            egui::Shape::Rect(r) if r.brush.is_some() => self.picture(r.rect, clip),
            egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => self.picture(m.calc_bounds(), clip),
            egui::Shape::Rect(r) if r.fill.a() == 255 => {
                let area = r.rect.intersect(clip);
                // a window or a menu over what was painted before
                if area.width() > 60.0 && area.height() > 34.0 {
                    self.drawn.retain(|d| !area.contains(d.rect.center()) && area.intersect(d.rect).width() < 2.0 || !area.intersects(d.rect));
                }
                self.areas.push((area, r.fill));
            }
            egui::Shape::Text(t) if t.angle == 0.0 => {
                let ink = t.override_text_color.or(t.galley.job.sections.first().map(|s| s.format.color)).filter(|c| *c != egui::Color32::PLACEHOLDER).unwrap_or(t.fallback_color);
                let ink = if t.opacity_factor < 1.0 { ink.gamma_multiply(t.opacity_factor) } else { ink };
                for row in &t.galley.rows {
                    let rect = row.rect().translate(t.pos.to_vec2());
                    let text = row.text();
                    if !text.trim().is_empty() && rect.intersects(clip) {
                        self.keep(Drawn { text, rect, clip, short: t.galley.elided, ink, paper: egui::Color32::TRANSPARENT });
                    }
                }
            }
            _ => {}
        }
    }

    fn picture(&mut self, rect: Rect, clip: Rect) {
        if rect.intersects(clip) && rect.width() < 40.0 {
            self.keep(Drawn { text: String::new(), rect, clip, short: false, ink: egui::Color32::TRANSPARENT, paper: egui::Color32::TRANSPARENT });
        }
    }

    fn keep(&mut self, mut d: Drawn) {
        d.paper = self.areas.iter().rev().find(|a| a.0.contains(d.rect.center())).map_or(egui::Color32::TRANSPARENT, |a| a.1);
        self.drawn.push(d);
    }
}

fn painted(s: &egui::Shape, clip: Rect, out: &mut Shared) {
    match s {
        egui::Shape::Vec(v) => v.iter().for_each(|s| painted(s, clip, out)),
        egui::Shape::Text(t) => {
            let (text, r) = (&t.galley.job.text, t.visual_bounding_rect());
            if !out.texts.contains(text) {
                out.texts.insert(text.clone());
            }
            let seen = r.bottom() > clip.top() && r.top() < clip.bottom() && r.left() < clip.right();
            if seen && (t.galley.elided || r.right() > clip.right() + 1.5) && !out.cut.contains(text) {
                out.cut.insert(text.clone());
            }
        }
        _ => {}
    }
}

fn item(n: &accesskit::Node) -> Option<Item> {
    let b = n.bounds()?;
    let rect = Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32));
    let text = |s: Option<&str>| s.unwrap_or("").lines().next().unwrap_or("").trim_matches([' ', '\u{a0}']).to_string();
    // a label keeps its text in the value
    let (mut name, mut value) = (text(n.label()), text(n.value()));
    if name.is_empty() && n.role() == accesskit::Role::Label {
        name = std::mem::take(&mut value);
    }
    let state = n.toggled().map(|t| t == accesskit::Toggled::True).or(n.is_selected());
    let act = n.supports_action(accesskit::Action::Click) || state.is_some();
    (rect.width() >= 1.0).then(|| Item { role: format!("{:?}", n.role()), name, value, state, enabled: !n.is_disabled(), act, rect })
}

// ---- Finding an element: name[#N][@neighbour[#N]] ----

fn split_index(q: &str) -> (&str, usize) {
    match q.rsplit_once('#') {
        Some((a, n)) if !a.is_empty() => n.parse().map_or((q, 0), |n| (a, n)),
        _ => (q, 0),
    }
}

/// The exact name first, then the beginning, then a part; `*Role` — by the kind of the element. `@neighbour`: inside
/// it, otherwise in one row with it, from left to right.
fn find(all: &[Item], q: &str) -> Vec<Item> {
    let (q, near) = q.split_once('@').map_or((q, None), |(a, b)| (a, Some(b)));
    let (name, k) = split_index(q);
    let low = name.to_lowercase();
    let pick = |pool: &[Item]| -> Vec<Item> {
        let by = |f: &dyn Fn(&Item) -> bool| pool.iter().filter(|i| f(i)).cloned().collect::<Vec<_>>();
        let mut m = match name.strip_prefix('*') {
            Some(role) => by(&|i| i.role.eq_ignore_ascii_case(role)),
            None => by(&|i| i.name == name),
        };
        if !name.starts_with('*') && !low.is_empty() {
            if m.is_empty() {
                m = by(&|i| i.name.to_lowercase().starts_with(&low));
            }
            if m.is_empty() {
                m = by(&|i| i.name.to_lowercase().contains(&low));
            }
        }
        m
    };
    let mut m = match near {
        None => pick(all),
        Some(n) => {
            let Some(n) = find(all, n).into_iter().next() else { return Vec::new() };
            let inside: Vec<Item> = all.iter().filter(|i| **i != n && n.rect.contains(i.rect.center())).cloned().collect();
            let hit = pick(&inside);
            if hit.is_empty() {
                let mut row: Vec<Item> = all.iter().filter(|i| **i != n && (i.rect.center().y - n.rect.center().y).abs() <= 8.0).cloned().collect();
                row.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
                pick(&row)
            } else {
                hit
            }
        }
    };
    if k > 0 {
        m = m.into_iter().skip(k - 1).take(1).collect();
    }
    m
}

/// What an element belongs to: the element itself, or the smallest one around it that can be pressed (a caption in a row).
fn target(all: &[Item], i: &Item) -> Item {
    if i.act {
        return i.clone();
    }
    let area = |r: &Rect| r.width() * r.height();
    all.iter().filter(|a| a.act && a.rect.contains(i.rect.center()) && a.rect.width() >= i.rect.width()).min_by(|a, b| area(&a.rect).total_cmp(&area(&b.rect))).unwrap_or(i).clone()
}

fn show(i: &Item) -> String {
    let mut s = if i.enabled { String::new() } else { "-".into() };
    s += if i.name.is_empty() { &i.role } else { &i.name };
    if let Some(on) = i.state {
        s += if on { "[on]" } else { "[off]" };
    }
    if !i.value.is_empty() {
        s += &format!("={}", i.value);
    }
    s
}

/// A line of text for each row of the window.
fn rows(items: &[Item]) -> String {
    let mut v: Vec<&Item> = items.iter().filter(|i| !i.name.is_empty() || i.state.is_some()).collect();
    v.sort_by_key(|i| ((i.rect.center().y / 10.0).floor() as i64, i.rect.left() as i64));
    let mut out = String::new();
    let mut last = None;
    for i in v {
        let y = (i.rect.center().y / 10.0).floor() as i64;
        out += match last {
            None => "",
            Some(l) if l == y => " | ",
            _ => "\n",
        };
        out += &show(i);
        last = Some(y);
    }
    out
}

/// The left button pressed or released.
fn left(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

/// “Ctrl+Shift+F” → the key and the modifiers.
fn keys(s: &str) -> Option<(Key, Modifiers)> {
    let mut m = Modifiers::NONE;
    let mut key = None;
    for p in s.split('+').map(str::trim) {
        match p.to_lowercase().as_str() {
            "ctrl" => (m.ctrl, m.command) = (true, true),
            "alt" => m.alt = true,
            "shift" => m.shift = true,
            _ => key = Some(Key::from_name(p).or_else(|| Key::from_name(&p.to_uppercase()))?),
        }
    }
    Some((key?, m))
}

fn click(p: Pos2, times: usize, m: Modifiers) -> Vec<Vec<Event>> {
    let b = |pressed| vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: m }];
    // two passes over the place first: hover makes some buttons appear
    let mut v = vec![vec![Event::ModifiersChanged(m), Event::PointerMoved(p)], vec![Event::PointerMoved(p)]];
    (0..times).for_each(|_| v.extend([b(true), b(false)]));
    if m != Modifiers::NONE {
        v.push(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }
    v
}

fn press(k: Key, m: Modifiers) -> Vec<Vec<Event>> {
    let e = |pressed| Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: m };
    vec![vec![Event::ModifiersChanged(m), e(true)], vec![e(false), Event::ModifiersChanged(Modifiers::NONE)]]
}

// ---- Running a script (in the thread of the pipe client) ----

struct Run<'a> {
    ctx: &'a egui::Context,
    win: ViewportId,
    ask: &'a dyn Fn(Value) -> Value,
}

impl Run<'_> {
    fn items(&self) -> Vec<Item> {
        with(|s| s.wins.get(&self.win).map(|w| w.items.clone()).unwrap_or_default())
    }

    /// Second windows are drawn inside the frame of the main one.
    fn repaint(&self) {
        self.ctx.request_repaint_of(self.win);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Give the events and wait until the window has taken them and come to rest.
    fn send(&self, ev: Vec<Vec<Event>>) -> Result<(), String> {
        with(|s| s.wins.entry(self.win).or_default().events.extend(ev));
        self.settle()
    }

    /// Until the events are taken, one more pass is drawn and no animation runs (2 s at most: a progress bar never
    /// rests).
    fn settle(&self) -> Result<(), String> {
        let from = Instant::now();
        let (mut start, mut last) = (None, (0, Instant::now()));
        self.repaint();
        loop {
            std::thread::sleep(Duration::from_millis(3));
            let Some((left, passes)) = with(|s| s.wins.get(&self.win).map(|w| (w.events.len(), w.passes))) else { return Ok(()) };
            if passes != last.0 {
                last = (passes, Instant::now());
            }
            // the window has closed: the main one goes on without it
            if self.win != ViewportId::ROOT && last.1.elapsed() > Duration::from_millis(700) {
                return Ok(());
            }
            if left == 0 {
                // at rest: a pass after the last events, and then no frames for a while (not asked for by us)
                let p = *start.get_or_insert(passes);
                if passes > p && (last.1.elapsed() > Duration::from_millis(40) || from.elapsed() > Duration::from_secs(2)) {
                    return Ok(());
                }
            }
            if last.1.elapsed() > Duration::from_millis(300) {
                self.repaint();
                // a request that came during a frame is sometimes lost, and egui does not repeat it: ask Windows
                unsafe { windows_sys::Win32::Graphics::Gdi::InvalidateRect(crate::system::main_window() as _, std::ptr::null(), 0) };
            }
            if from.elapsed() > Duration::from_secs(5) {
                return Err("the window draws no frames (minimized, hidden, or a native menu or dialog is open)".into());
            }
        }
    }

    fn one(&self, q: &str) -> Result<Item, String> {
        let all = self.items();
        let m = find(&all, q);
        // a caption and the button around it are one thing; the press goes to the place of the caption, because
        // around a row of the list there may be only the whole pane
        let (mut t, mut seen): (Vec<Item>, Vec<Item>) = Default::default();
        for i in &m {
            let b = target(&all, i);
            if !seen.contains(&b) || b.rect.height() > 2.0 * i.rect.height() {
                t.push(Item { enabled: b.enabled, ..i.clone() });
                seen.push(b);
            }
        }
        match t.len() {
            0 => Err(format!("no “{q}”")),
            1 if !t[0].enabled => Err(format!("“{q}” is disabled")),
            1 => Ok(t.remove(0)),
            n => Err(format!("“{q}”: {n} of them, add #N or @neighbour: {}", t.iter().take(8).map(|i| format!("{} {:.0},{:.0}", show(i), i.rect.left(), i.rect.top())).collect::<Vec<_>>().join("; "))),
        }
    }

    /// A click on an element that may be still appearing: tries for 3 s.
    fn click(&self, q: &str, times: usize, m: Modifiers) -> Result<(), String> {
        let t0 = Instant::now();
        loop {
            match self.one(q) {
                Ok(i) => return self.send(click(i.rect.center(), times, m)),
                Err(e) if t0.elapsed() > Duration::from_secs(3) => return Err(e),
                Err(_) => self.settle()?,
            }
        }
    }

    /// One step; the text is what it prints.
    fn step(&mut self, s: &str) -> Result<String, String> {
        let (cmd, a) = s.split_once(':').unwrap_or((s, ""));
        let ok = Ok(String::new());
        match cmd {
            "click" => self.click(a, 1, Modifiers::NONE).and(ok),
            "dclick" => self.click(a, 2, Modifiers::NONE).and(ok),
            // xy:<x>,<y> — a click at a place of the window, in points: icons and arrows drawn by hand have no names
            // rxy: — the same with the right button
            "xy" | "rxy" => {
                let (x, y) = a.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))).ok_or("xy:<x>,<y>")?;
                let mut v = click(Pos2::new(x, y), 1, Modifiers::NONE);
                if cmd == "rxy" {
                    for e in v.iter_mut().flatten() {
                        if let Event::PointerButton { button, .. } = e {
                            *button = PointerButton::Secondary;
                        }
                    }
                }
                self.send(v).and(ok)
            }
            // drag:<x>,<y>,<x2>,<y2> — press, move and release with the left button, in points; shiftdrag:, ctrldrag: — the key is
            // pressed on the way, as people do it (pressed before, it would change the selection). hold:, shifthold:, ctrlhold: —
            // the same without the release: look at it (shot:), then drop: within the same call
            "drag" | "shiftdrag" | "ctrldrag" | "hold" | "shifthold" | "ctrlhold" => {
                let v: Vec<f32> = a.split(',').map(|s| s.trim().parse().map_err(|_| format!("{cmd}: “{s}” is not a number"))).collect::<Result<_, _>>()?;
                let &[x, y, x2, y2] = v.as_slice() else { return Err(format!("{cmd}:<x>,<y>,<x2>,<y2>")) };
                let m = match cmd {
                    "shiftdrag" | "shifthold" => Modifiers::SHIFT,
                    "ctrldrag" | "ctrlhold" => Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
                    _ => Modifiers::NONE,
                };
                let (p, q) = (Pos2::new(x, y), Pos2::new(x2, y2));
                let mut ev = vec![vec![Event::PointerMoved(p)], vec![left(p, true, Modifiers::NONE)], vec![Event::PointerMoved(p.lerp(q, 0.5))], vec![Event::ModifiersChanged(m)], vec![Event::PointerMoved(q)], vec![Event::PointerMoved(q)]];
                if cmd.ends_with("drag") {
                    ev.extend([vec![left(q, false, m)], vec![Event::ModifiersChanged(Modifiers::NONE)]]);
                }
                self.send(ev).and(ok)
            }
            // drop:<x>,<y> — release what hold: has taken; the key stays pressed until then
            "drop" => {
                let (x, y) = a.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))).ok_or("drop:<x>,<y>")?;
                let q = Pos2::new(x, y);
                self.send(vec![vec![Event::PointerMoved(q)], vec![left(q, false, Modifiers::NONE)], vec![Event::ModifiersChanged(Modifiers::NONE)]]).and(ok)
            }
            "ctrlclick" => self.click(a, 1, Modifiers { ctrl: true, command: true, ..Modifiers::NONE }).and(ok),
            "shiftclick" => self.click(a, 1, Modifiers::SHIFT).and(ok),
            "hover" => {
                let p = self.one(a)?.rect.center();
                self.send(vec![vec![Event::PointerMoved(p)]]).and(ok)
            }
            // scroll:<element>=<lines>, down is positive
            "scroll" => {
                let (q, n) = a.rsplit_once('=').ok_or("scroll:<element>=<lines>")?;
                let (p, n) = (self.one(q)?.rect.center(), n.parse::<f32>().map_err(|e| e.to_string())?);
                let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -n), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE };
                self.send(vec![vec![Event::PointerMoved(p)], vec![wheel]]).and(ok)
            }
            "key" => {
                let (k, m) = keys(a).ok_or_else(|| format!("no key “{a}”"))?;
                self.send(press(k, m)).and(ok)
            }
            "type" => self.send(vec![vec![Event::Text(a.into())]]).and(ok),
            // set:<field>=<text>
            "set" => {
                let (q, t) = a.split_once('=').ok_or("set:<field>=<text>")?;
                self.click(q, 1, Modifiers::NONE)?;
                let mut ev = press(Key::A, Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
                ev.push(vec![if t.is_empty() { press(Key::Delete, Modifiers::NONE).remove(0).remove(1) } else { Event::Text(t.into()) }]);
                self.send(ev).and(ok)
            }
            // a command from keys::COMMANDS, by its id
            "cmd" | "dlg" => {
                // dlg:<name> — a window that needs a server, a crash or a native menu to appear (`App::test_dialog`)
                let a = if cmd == "dlg" { &format!("dlg:{a}") } else { a };
                let r = (self.ask)(json!({"cmd": "test-command", "id": a}));
                r["error"].as_str().map_or(Ok(()), |e| Err(e.to_string()))?;
                self.settle().and(ok)
            }
            "wait" => {
                std::thread::sleep(Duration::from_millis(a.parse().map_err(|_| "wait:<ms>")?));
                self.settle().and(ok)
            }
            "has" | "no" | "on" | "off" => {
                let t0 = Instant::now();
                loop {
                    let m = find(&self.items(), a);
                    let good = match cmd {
                        "has" => !m.is_empty(),
                        "no" => m.is_empty(),
                        _ => m.first().is_some_and(|i| i.state == Some(cmd == "on")),
                    };
                    if good {
                        return ok;
                    }
                    if t0.elapsed() > Duration::from_secs(3) {
                        return Err(format!("{cmd} “{a}”: {}", m.iter().take(5).map(show).collect::<Vec<_>>().join("; ")));
                    }
                    self.settle()?;
                }
            }
            // tree — the whole window as text; tree:<text> — matches only; tree:@<element> — what is inside it
            "tree" => {
                let all = self.items();
                Ok(rows(&match a.strip_prefix('@') {
                    Some(q) => {
                        let n = find(&all, q).into_iter().next().ok_or_else(|| format!("no “{q}”"))?;
                        all.iter().filter(|i| n.rect.contains(i.rect.center())).cloned().collect::<Vec<_>>()
                    }
                    None => all.into_iter().filter(|i| i.name.to_lowercase().contains(&a.to_lowercase())).collect(),
                }))
            }
            // focus — what has the keyboard
            "focus" => Ok(with(|s| s.wins.get(&self.win).and_then(|w| w.focus.clone())).map_or("focus: -".into(), |i| format!("focus: {} “{}” {:.0},{:.0}", i.role, if i.name.is_empty() { &i.value } else { &i.name }, i.rect.left(), i.rect.top()))),
            // bars — places of all scroll bars, in points: left,top width×height
            "bars" => Ok(find(&self.items(), "*ScrollBar").iter().map(|i| format!("{:.0},{:.0} {:.0}x{:.0}", i.rect.left(), i.rect.top(), i.rect.width(), i.rect.height())).collect::<Vec<_>>().join("; ")),
            // idle:<ms> — frames drawn in that time without anything to do (all windows), and who asked for them
            "idle" => {
                let passes = || with(|s| s.wins.values().map(|w| w.passes).sum::<u64>());
                let (n, ms) = (passes(), a.parse().map_err(|_| "idle:<ms>")?);
                let t0 = Instant::now();
                let mut who = std::collections::BTreeSet::new();
                while t0.elapsed() < Duration::from_millis(ms) {
                    std::thread::sleep(Duration::from_millis(10));
                    who.extend(self.ctx.repaint_causes().iter().map(|c| c.to_string()));
                }
                let n = passes() - n;
                Ok(format!("{n} frames{}", if n > 5 { format!(": {}", who.into_iter().collect::<Vec<_>>().join("; ")) } else { String::new() }))
            }
            // places — everything on the screen with its place: left, right, middle by height, name
            "places" => Ok(self.items().iter().map(|i| json!([i.rect.left(), i.rect.right(), i.rect.center().y, i.name]).to_string()).collect::<Vec<_>>().join("\n")),
            // drawn — every line of text and small picture of the last pass that nothing covers: text ("" — a picture), place, the place it
            // is cut by, whether it is shortened, colours of the ink and of the paper. The rules are in `layscan.py` (teka-diag).
            "drawn" => {
                let r = |r: Rect| [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * 10.0).round() / 10.0);
                let win = self.win;
                Ok(with(|s| s.wins.get(&win).map(|w| w.drawn.iter().map(|d| json!([d.text, r(d.rect), r(d.clip), d.short, d.ink.to_array(), d.paper.to_array()]).to_string()).collect::<Vec<_>>().join("\n"))).unwrap_or_default())
            }
            // texts — everything painted since the last time, a JSON line for each
            "texts" => Ok(with(|s| std::mem::take(&mut s.texts)).into_iter().map(|t| json!(t).to_string()).collect::<Vec<_>>().join("\n")),
            "cut" => Ok(with(|s| std::mem::take(&mut s.cut)).into_iter().map(|t| json!(t).to_string()).collect::<Vec<_>>().join("\n")),
            // at:<element> — its middle in pixels of the window's content, for checks with the real mouse
            "at" => {
                let c = self.one(a)?.rect.center() * self.ctx.input_for(self.win, |i| i.pixels_per_point());
                Ok(format!("{:.0} {:.0}", c.x, c.y))
            }
            "state" => Ok((self.ask)(json!({"cmd": "state"})).to_string()),
            // win:<part of the title> — another window; win: — the main one
            "win" => {
                let t0 = Instant::now();
                loop {
                    let found = with(|s| {
                        let live = |w: &Win| w.seen.is_some_and(|t| t.elapsed() < Duration::from_millis(500));
                        s.wins.iter().find(|(id, w)| **id != ViewportId::ROOT && live(w) && w.title.contains(a)).map(|(id, _)| *id)
                    });
                    if a.is_empty() || found.is_some() {
                        self.win = found.filter(|_| !a.is_empty()).unwrap_or(ViewportId::ROOT);
                        return self.settle().and(ok);
                    }
                    if t0.elapsed() > Duration::from_secs(3) {
                        let all = with(|s| s.wins.values().map(|w| format!("“{}”", w.title)).collect::<Vec<_>>().join(", "));
                        return Err(format!("no window “{a}”, there are {all}"));
                    }
                    self.ctx.request_repaint();
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            // shot:<file.png>[=<element>] — what egui has drawn (no title bar, no documents of preview handlers)
            "shot" => self.shot(a).and(ok),
            _ => Err(format!("unknown step “{cmd}”")),
        }
    }

    /// A second window as Windows sees it, with the document of a preview handler.
    fn shot_window(&self, file: &str) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};
        let title = crate::win::wide(&with(|s| s.wins.get(&self.win).map(|w| w.title.clone()).unwrap_or_default()));
        unsafe {
            let h = FindWindowW(None, PCWSTR(title.as_ptr())).map_err(|e| e.message())?;
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).map_err(|e| e.message())?;
            let (w, t) = (r.right - r.left, r.bottom - r.top);
            let screen = GetDC(None);
            let (dc, bmp) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w, t));
            let old = SelectObject(dc, bmp.into());
            let _ = windows::Win32::Storage::Xps::PrintWindow(h, dc, windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(2));
            SelectObject(dc, old);
            let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -t, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut px = vec![0u8; (w * t * 4) as usize];
            GetDIBits(dc, bmp, 0, t as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            px.chunks_exact_mut(4).for_each(|c| {
                c.swap(0, 2);
                c[3] = 255;
            });
            crate::win::com_init();
            crate::imaging::save_rgba(w as u32, t as u32, &px, std::path::Path::new(file))
        }
    }

    fn shot(&self, a: &str) -> Result<(), String> {
        let (file, q) = a.split_once('=').map_or((a, None), |(f, q)| (f, Some(q)));
        let part = q.map(|q| find(&self.items(), q).into_iter().next().ok_or_else(|| format!("no “{q}”"))).transpose()?;
        if self.win != ViewportId::ROOT {
            return self.shot_window(file); // eframe gives pictures of the main window only
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.ctx.send_viewport_cmd_to(self.win, egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |i| drop(tx.send(i)))));
        self.repaint();
        let img = rx.recv_timeout(Duration::from_secs(4)).map_err(|_| "no picture")?;
        let [w, h] = img.size;
        let k = self.ctx.input_for(self.win, |i| i.pixels_per_point());
        let all = Rect::from_min_size(Pos2::ZERO, egui::vec2(w as f32, h as f32));
        let r = part.map_or(all, |i| (i.rect.expand(12.0) * k).intersect(all));
        let (x0, y0, x1, y1) = (r.left() as usize, r.top() as usize, (r.right() as usize).min(w), (r.bottom() as usize).min(h));
        let px: Vec<u8> = (y0..y1).flat_map(|y| img.pixels[y * w + x0..y * w + x1].iter().flat_map(|c| [c.r(), c.g(), c.b(), 255])).collect();
        crate::win::com_init();
        crate::imaging::save_rgba((x1 - x0) as u32, (y1 - y0) as u32, &px, std::path::Path::new(file))
    }
}

/// Run the steps one after another; the first failed one ends the script.
pub fn run(steps: &[String], ctx: &egui::Context, ask: &dyn Fn(Value) -> Value) -> Value {
    if with(|s| std::mem::replace(&mut s.running, true)) {
        return json!({"error": "another script is running"});
    }
    let mut r = Run { ctx, win: ViewportId::ROOT, ask };
    let (mut out, mut failed) = (Vec::new(), None);
    for s in std::iter::once("win:").chain(steps.iter().map(String::as_str)) {
        match r.step(s) {
            Ok(t) if t.is_empty() => {}
            Ok(t) => out.push(t),
            Err(e) => {
                failed = Some(format!("FAIL {s}: {e}"));
                break;
            }
        }
    }
    with(|s| {
        s.running = false;
        for w in s.wins.values_mut() {
            w.events.clear();
        }
    });
    json!({"out": out, "failed": failed})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(name: &str, x: f32, y: f32, w: f32, act: bool) -> Item {
        Item { role: "Button".into(), name: name.into(), value: String::new(), state: None, enabled: true, act, rect: Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, 20.0)) }
    }

    #[test]
    fn finds_elements() {
        let all = [it("Copy", 0.0, 0.0, 50.0, true), it("Copy as path", 60.0, 0.0, 80.0, true), it("row", 0.0, 40.0, 200.0, true), it("a.txt", 10.0, 40.0, 30.0, false), it("✕", 150.0, 40.0, 10.0, true), it("✕", 150.0, 80.0, 10.0, true)];
        let names = |q: &str| find(&all, q).iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("Copy"), ["Copy"]);
        assert_eq!(names("copy a"), ["Copy as path"]);
        assert_eq!(names("path"), ["Copy as path"]);
        assert_eq!((names("✕").len(), names("✕#2").len(), names("✕@row").len(), names("no such").len()), (2, 1, 1, 0));
        assert_eq!(target(&all, &all[3]).name, "row");
        assert_eq!(rows(&all[..4]), "Copy | Copy as path\nrow | a.txt");
    }

    #[test]
    fn reads_keys() {
        assert_eq!(keys("Ctrl+Shift+f"), Some((Key::F, Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE })));
        assert_eq!(keys("Enter"), Some((Key::Enter, Modifiers::NONE)));
        assert!(keys("Ctrl+").is_none() && keys("Nokey").is_none());
    }
}
