//! The left panel “Folder tree”: Home, Favorites, Desktop, This PC with drives, Network, Recycle Bin, cloud storage,
//! collections, libraries, FTP. Subfolders expand lazily.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, collapsing_header::CollapsingState, RichText, Sense, TextureId, Ui};

use crate::app::{icon, Action};
use crate::icons::Icons;
use crate::model::list_subdirs;
use crate::pane::Loc;
use crate::win::DriveInfo;

/// A top-level section of the tree in the settings (0.46.34); `id` is constant and does not depend on the language.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TreeSection {
    pub id: String,
    pub visible: bool,
    /// Expanded at start-up.
    pub open: bool,
}

impl Default for TreeSection {
    fn default() -> Self {
        TreeSection { id: String::new(), visible: true, open: true }
    }
}

/// Sections in the default order: (id, name, expanded at start-up; `None` — does not expand).
pub const SECTIONS: &[(&str, crate::i18n::TextKey, Option<bool>)] = &[
    ("home", k!("Головна"), Some(false)),
    ("fav", k!("Обране"), Some(true)),
    ("desktop", k!("Робочий стіл"), Some(true)),
    ("thispc", k!("Цей ПК"), Some(true)),
    ("network", k!("Мережа"), None),
    ("recycle", k!("Кошик"), None),
    ("clouds", k!("Хмарні сховища"), Some(true)),
    ("colls", k!("Колекції"), Some(true)),
    ("libs", k!("Бібліотеки"), Some(true)),
    ("servers", k!("Сервери"), Some(true)),
];

/// The full list of sections: unknown and repeated ids are skipped, and missing ones (old settings) go after their
/// neighbour from the default order.
pub fn layout(saved: &[TreeSection]) -> Vec<TreeSection> {
    let mut out: Vec<TreeSection> = Vec::new();
    for s in saved {
        if SECTIONS.iter().any(|d| d.0 == s.id) && !out.iter().any(|o| o.id == s.id) {
            out.push(s.clone());
        }
    }
    for (i, (id, _, open)) in SECTIONS.iter().enumerate() {
        if !out.iter().any(|o| o.id == *id) {
            let at = i.checked_sub(1).and_then(|p| out.iter().position(|o| o.id == SECTIONS[p].0)).map_or(0, |p| p + 1);
            out.insert(at, TreeSection { id: id.to_string(), visible: true, open: open.unwrap_or(false) });
        }
    }
    out
}

/// The ready look “Libraries first”: only libraries, “This PC” and servers are expanded.
pub fn layout_libs_first() -> Vec<TreeSection> {
    ["libs", "desktop", "thispc", "network", "recycle", "clouds", "servers", "home", "fav", "colls"]
        .iter()
        .map(|id| TreeSection { id: id.to_string(), visible: true, open: matches!(*id, "libs" | "thispc" | "servers") })
        .collect()
}

#[derive(Default)]
pub struct Tree {
    /// Subfolders (a shared list: a folder with thousands of subfolders is not copied every frame).
    cache: HashMap<PathBuf, std::sync::Arc<Vec<(String, PathBuf)>>>,
    /// Height of a folder row (from the last drawn collapsed node); 0 — not known yet.
    row_h: f32,
    /// Folders that have changed: the old subfolders are shown while a background thread reads the new ones.
    stale: std::collections::HashSet<PathBuf>,
    /// Folders of drives that fall asleep: still being read for the first time.
    reading: std::collections::HashSet<PathBuf>,
    fresh: std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, Vec<(String, PathBuf)>)>>>,
    /// The tree has the keyboard focus (a click on a node); a click in the file list takes it away.
    pub focus: bool,
    /// The node under the keyboard cursor.
    sel: Option<PathBuf>,
    /// Folder nodes in display order (previous frame).
    visible: Shown,
    /// Expanded folders: a node outside the view is drawn only if it is here or needed for another reason. By the node, not
    /// by the path: a folder may stand in the tree twice (“Downloads” on its drive and in “Libraries”), and the collapsed one
    /// used to cancel the expanded one — its rows vanished out of view, and the tree was thrown back (until 0.50.3).
    open: std::collections::HashMap<egui::Id, PathBuf>,
    /// How far the tree is scrolled sideways so that the name of a deep folder is in view (see `side_shift`).
    pub shift: f32,
    /// Of the rows in view in this frame: the left edge of the leftmost one; whether the current folder is among them.
    pub left_x: f32,
    pub cur_seen: bool,
    /// The left edge of the row of the open folder, when it is in view.
    pub cur_x: Option<f32>,
    /// The width the rows in view need for their whole names (the last frame).
    pub wide: f32,
    /// The user has moved the tree sideways: it stays there until the pane goes to another folder.
    pub by_hand: bool,
    /// The last folder on a drive: its branch stays while the pane is on a server or in a collection. A hidden folder on the
    /// way (AppData) used to vanish with thousands of rows, and the tree jumped (0.50.3).
    /// One for each pane, or a change of panes would take the branch of the other one away.
    last: [Option<(PathBuf, PathBuf)>; 2],
    /// The pane the tree was drawn for, and where each pane was then.
    pane_was: Option<usize>,
    seen: [Option<Loc>; 2],
    /// The server of the address book the pane is on, and until when to bring its row into view.
    site: Option<String>,
    site_until: Option<std::time::Instant>,
    site_center: Option<bool>,
    /// The topmost row in view and its place in the content: when rows appear or vanish above it (a busy Temp), the tree is
    /// scrolled by as much, and nothing moves on the screen. By the node: “Home” at the top is the same folder as the one under
    /// C:\Users, and by the path the tree was thrown to its beginning (0.50.3).
    anchor: Option<Anchor>,
    anchor_now: Option<Anchor>,
    /// Where the anchor of the last frame is in this one.
    anchor_seen: Option<f32>,
    /// Where the content begins on the screen in this frame.
    top_y: f32,
    /// How much to scroll because of the rows above.
    pub shift_y: f32,
    /// The place the tree must be scrolled to in the next frame.
    pub offset_y: Option<f32>,
    /// The sideways offset already given to the scroll area (`frame.rs`).
    pub shift_shown: f32,
    /// Expand in the next frame (for “*”: all visible descendants).
    expand_all: Option<PathBuf>,
    /// A spring node: expand in the next frame.
    expand_next: Option<(egui::Id, PathBuf)>,
    /// The active pane's folder the tree has already expanded to (the tree follows the pane).
    synced: Option<PathBuf>,
    /// Expand the branch “This PC → drive → … → folder” and scroll to it (several frames: expanding is animated, and
    /// while the height of the tree changes, scrolling in one frame missed the folder).
    reveal: Option<PathBuf>,
    /// Until when to keep `reveal`: subfolders of slow drives are read in the background (up to 4 s); when the
    /// folder has been drawn — another 0.3 s, while the expanding animation changes the height of the tree.
    reveal_until: Option<std::time::Instant>,
    reveal_drawn: bool,
    /// The keyboard cursor that has been scrolled to already.
    sel_shown: Option<PathBuf>,
    /// Which of the rows of that folder it is: one folder may have several.
    sel_id: Option<egui::Id>,
    /// The folder being revealed was out of view: put it in the middle.
    reveal_center: bool,
    /// The visible part of the tree, up and down (from `frame.rs`).
    pub view_y: (f32, f32),
    /// `reveal` and the active pane's folder in lowercase (comparing without case, as in Windows).
    reveal_lc: Option<PathBuf>,
    cur_lc: Option<PathBuf>,
    /// The branch of drives is being drawn now (only in it the tree expands by itself).
    in_drives: bool,
    /// The active pane shows “This PC” (previous frame).
    was_pc: bool,
    /// How many more frames to scroll to “This PC” (while the collapsing animation changes the height of the tree).
    scroll_pc: u8,
    /// Collapse the whole tree, including the groups and “This PC” (a double click on “⊟”, 0.44.4).
    collapse_all: bool,
    /// Collapsing everything — in this frame (for `node`).
    closing: bool,
    /// “Expanded at start-up” of the sections in the previous frame (a change in the settings is visible at once).
    layout_open: Vec<(String, bool)>,
    /// Where to scroll the tree (row and alignment). The outer vertical area in
    /// `frame.rs` scrolls: the tree is also nested in a horizontal one, and in egui 0.37 that one takes the scroll
    /// target for both axes — `scroll_to_me` from a node did not scroll the tree (0.46.10).
    pub scroll_req: Option<(egui::Rect, Option<egui::Align>)>,
}

/// What to do after a key in the tree.
pub enum TreeKey {
    Navigate(PathBuf),
    Rename(PathBuf),
}

pub struct TreeCx<'a> {
    pub icons: &'a mut Icons,
    pub drives: &'a [DriveInfo],
    pub favorites: &'a [PathBuf],
    /// Known folders: Desktop, Documents, Downloads, Pictures, Music, Videos.
    pub known: &'a [(String, PathBuf)],
    pub home: Option<&'a Path>,
    /// Cloud storage: (name, folder).
    pub clouds: &'a [(String, PathBuf)],
    pub sites: &'a [crate::config::FtpSite],
    pub current: Option<&'a Loc>,
    pub hidden: bool,
    pub pane: usize,
    pub actions: &'a mut Vec<Action>,
    pub collections: &'a [String],
    /// Expand the path to the active pane's folder.
    pub follow: bool,
    /// Collapse the tree when going to “This PC”.
    pub collapse_pc: bool,
    /// A click on a node's icon expands/collapses the branch instead of going there.
    pub icon_expand: bool,
    /// Network drives are under “Servers”, not under “This PC”.
    pub net_in_servers: bool,
    /// Sections from the settings (`NavPrefs::tree_layout`); empty — the default.
    pub layout: &'a [TreeSection],
}

// Windows stock icons (SHSTOCKICONID)
const SI_FOLDER: i32 = 3;
const SI_WORLD: i32 = 13;
const SI_NETWORK: i32 = 17;
const SI_RECYCLER: i32 = 31;
const SI_STACK: i32 = 55;
const SI_PC: i32 = 94;

/// Name of a drive; next to an unavailable network one — why it is unavailable.
fn drive_label(d: &crate::win::DriveInfo) -> String {
    match (d.kind == crate::win::DriveKind::Network).then(|| crate::win::net_drive_state(&d.root)).flatten() {
        Some(st) => format!("{}  · {st}", d.name),
        None => d.name.clone(),
    }
}

/// Folder nodes in display order. Rows outside the view are kept as ranges of their parent's list, so a folder with
/// thousands of subfolders costs nothing per row.
#[derive(Default)]
struct Shown(Vec<Rows>);

enum Rows {
    /// A drawn node: path, id of the expansion state.
    Node(PathBuf, egui::Id),
    /// Collapsed subfolders that were only given room: the parent's list, the range, the id their ids are made from.
    Range(std::sync::Arc<Vec<(String, PathBuf)>>, std::ops::Range<usize>, egui::Id),
}

/// A row the tree holds on to: the node, its folder and its place in the content.
struct Anchor {
    id: egui::Id,
    path: PathBuf,
    y: f32,
}

fn node_id(scope: egui::Id, path: &Path, fav: bool) -> egui::Id {
    scope.with(("tree", path, fav))
}

impl Shown {
    fn len(&self) -> usize {
        self.0.iter().map(|r| if let Rows::Range(_, r, _) = r { r.len() } else { 1 }).sum()
    }

    fn get(&self, mut i: usize) -> Option<(PathBuf, egui::Id)> {
        for r in &self.0 {
            match r {
                Rows::Node(p, id) if i == 0 => return Some((p.clone(), *id)),
                Rows::Range(l, r, scope) if i < r.len() => {
                    let p = &l[r.start + i].1;
                    return Some((p.clone(), node_id(*scope, p, false)));
                }
                Rows::Node(..) => i -= 1,
                Rows::Range(_, r, _) => i -= r.len(),
            }
        }
        None
    }

    /// The row of a folder; of several — the one with this id.
    fn position_of(&self, path: &Path, id: Option<egui::Id>) -> Option<usize> {
        id.and_then(|id| {
            let mut at = 0;
            for r in &self.0 {
                match r {
                    Rows::Node(p, i) if *i == id && p == path => return Some(at),
                    Rows::Range(l, r, scope) if node_id(*scope, path, false) == id => {
                        if let Some(k) = l[r.clone()].iter().position(|x| x.1 == path) {
                            return Some(at + k);
                        }
                    }
                    _ => {}
                }
                at += if let Rows::Range(_, r, _) = r { r.len() } else { 1 };
            }
            None
        })
        .or_else(|| self.position(path))
    }

    fn position(&self, path: &Path) -> Option<usize> {
        let mut at = 0;
        for r in &self.0 {
            match r {
                Rows::Node(p, _) => {
                    if p == path {
                        return Some(at);
                    }
                    at += 1;
                }
                Rows::Range(l, r, _) => {
                    if l[r.start].1.parent() == path.parent() {
                        if let Some(k) = l[r.clone()].iter().position(|x| x.1 == path) {
                            return Some(at + k);
                        }
                    }
                    at += r.len();
                }
            }
        }
        None
    }
}

/// Is `name` the same as `lower` (already lowercase), ignoring case? Without allocating: called for every subfolder.
fn same_name(name: &str, lower: &str) -> bool {
    name.chars().flat_map(char::to_lowercase).eq(lower.chars())
}

/// Offset that brings the start of a name at `x` (from the left edge of the tree's content) into a view of `width`;
/// 0 — it is visible without scrolling.
pub fn side_shift(x: f32, width: f32) -> f32 {
    const NAME: f32 = 130.0;
    (x + NAME.min(width * 0.6) - width).max(0.0)
}

impl Tree {
    #[cfg(debug_assertions)]
    pub fn going(&self) -> bool {
        self.reveal.is_some() || self.scroll_req.is_some()
    }

    pub fn clear(&mut self) {
        // read again in the background; until then the old list stays, or the branch would vanish for a moment and the tree
        // would jump
        self.stale.extend(self.cache.keys().cloned());
    }

    pub fn invalidate(&mut self, dirs: &std::collections::HashSet<PathBuf>) {
        self.stale.extend(dirs.iter().filter(|d| self.cache.contains_key(*d)).cloned());
    }

    /// Take the subfolders read again in the background (once per frame).
    fn poll_fresh(&mut self) {
        for (p, v) in std::mem::take(&mut *self.fresh.lock().unwrap_or_else(|e| e.into_inner())) {
            if self.reading.remove(&p) || self.cache.contains_key(&p) {
                self.cache.insert(p, std::sync::Arc::new(v));
            }
        }
    }

    /// `None` — the folder is still being read.
    fn subdirs(&mut self, p: &Path, hidden: bool) -> Option<std::sync::Arc<Vec<(String, PathBuf)>>> {
        if crate::win::is_net_path(p) {
            return crate::model::list_subdirs_bg(p, hidden).map(std::sync::Arc::new);
        }
        let first = !self.cache.contains_key(p) && crate::win::is_slow_path(p);
        if first && !self.reading.insert(p.to_path_buf()) {
            return None;
        }
        if first || (self.stale.remove(p) && self.cache.contains_key(p)) {
            let (dir, fresh) = (p.to_path_buf(), self.fresh.clone());
            std::thread::spawn(move || {
                crate::win::com_init();
                let v = list_subdirs(&dir, hidden);
                fresh.lock().unwrap_or_else(|e| e.into_inner()).push((dir, v));
                crate::win::wake();
            });
            if first {
                return None;
            }
        }
        Some(self.cache.entry(p.to_path_buf()).or_insert_with(|| std::sync::Arc::new(list_subdirs(p, hidden))).clone())
    }

    /// Keys when the tree has the focus: ↑/↓ — the cursor, →/+ — expand, ←/− — collapse (← on a collapsed one — to
    /// the parent),
    /// * — expand everything under the node, Enter — open, F2 — rename, Esc — give the focus back to the list.
    ///   Returns Some if the key was handled.
    pub fn key(&mut self, ctx: &egui::Context, key: egui::Key, current: Option<&Path>) -> Option<Option<TreeKey>> {
        use egui::Key as K;
        if self.visible.0.is_empty() {
            return None;
        }
        let idx = self
            .sel
            .as_ref()
            .or(current.map(|c| c.to_path_buf()).as_ref())
            .and_then(|s| self.visible.position_of(s, self.sel_id));
        let cur = idx.and_then(|i| self.visible.get(i));
        let set_open = |id: egui::Id, open: bool| {
            let mut st = CollapsingState::load_with_default_open(ctx, id, false);
            st.set_open(open);
            st.store(ctx);
        };
        let is_open = |id: egui::Id| CollapsingState::load(ctx, id).is_some_and(|s| s.is_open());
        match key {
            K::ArrowDown | K::ArrowUp => {
                let n = self.visible.len();
                let i = match (idx, key) {
                    (None, _) => 0,
                    (Some(i), K::ArrowDown) => (i + 1).min(n - 1),
                    (Some(i), _) => i.saturating_sub(1),
                };
                (self.sel, self.sel_id) = self.visible.get(i).map_or((None, None), |v| (Some(v.0), Some(v.1)));
            }
            K::ArrowRight | K::Plus | K::Equals => {
                let (p, id) = cur?;
                if key == K::ArrowRight && is_open(id) {
                    // already expanded — to the first subfolder
                    if let Some((next, nid)) = idx.and_then(|i| self.visible.get(i + 1)).filter(|n| n.0.starts_with(&p)) {
                        (self.sel, self.sel_id) = (Some(next), Some(nid));
                    }
                } else {
                    set_open(id, true);
                    (self.sel, self.sel_id) = (Some(p), Some(id));
                }
            }
            K::ArrowLeft | K::Minus => {
                let (p, id) = cur?;
                if is_open(id) {
                    set_open(id, false);
                    (self.sel, self.sel_id) = (Some(p), Some(id));
                } else if key == K::ArrowLeft {
                    // the parent of this very row: the nearest one above
                    let up = p.parent().and_then(|par| (0..idx?).rev().filter_map(|i| self.visible.get(i)).find(|v| v.0 == par));
                    if let Some((par, pid)) = up {
                        (self.sel, self.sel_id) = (Some(par), Some(pid));
                    }
                }
            }
            K::Enter => return Some(cur.map(|c| TreeKey::Navigate(c.0))),
            K::F2 => return Some(cur.map(|c| TreeKey::Rename(c.0))),
            K::Escape => self.focus = false,
            _ => return None,
        }
        ctx.request_repaint();
        Some(None)
    }

    /// “*” — expand everything under the cursor's node.
    pub fn star(&mut self, ctx: &egui::Context, current: Option<&Path>) {
        let s = self.sel.clone().or(current.map(Path::to_path_buf));
        if let Some((p, id)) = s.and_then(|s| self.visible.position_of(&s, self.sel_id)).and_then(|i| self.visible.get(i)) {
            let mut st = CollapsingState::load_with_default_open(ctx, id, false);
            st.set_open(true);
            st.store(ctx);
            self.expand_all = Some(p);
            ctx.request_repaint();
        }
    }

    /// Collapse the whole tree in the next frame: folders, groups (“Favorites”, “Servers”…), “This PC”.
    pub fn collapse_all(&mut self, ctx: &egui::Context) {
        self.collapse_except(ctx, None);
        self.collapse_all = true;
        ctx.request_repaint();
    }

    /// Collapse all nodes except the path to `keep`.
    pub fn collapse_except(&mut self, ctx: &egui::Context, keep: Option<&Path>) {
        // ranges hold only collapsed nodes
        for r in &self.visible.0 {
            let Rows::Node(p, id) = r else { continue };
            if keep.is_some_and(|k| k.starts_with(p)) {
                continue;
            }
            let mut st = CollapsingState::load_with_default_open(ctx, *id, false);
            st.set_open(false);
            st.store(ctx);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, cx: &mut TreeCx) {
        ui.spacing_mut().item_spacing.y = 1.0;
        // the pane went to another folder — show it in the tree
        let cur_dir = cx.current.and_then(|l| l.dir()).map(Path::to_path_buf);
        // Only the other pane has become active, and it is where it was: the tree stays, or it jumped between two far folders
        // at every click (until 0.57). The folder is marked if it is in view; the first time each pane is shown its folder
        let side = cx.pane.min(1);
        let quiet = self.pane_was.is_some_and(|p| p != side) && self.seen[side].as_ref() == cx.current;
        self.pane_was = Some(side);
        if self.seen[side].as_ref() != cx.current {
            self.seen[side] = cx.current.cloned();
        }
        if cur_dir != self.synced {
            self.reveal = if cx.follow && !quiet { cur_dir.clone() } else { None };
            self.reveal_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
            self.reveal_drawn = false;
            self.by_hand = quiet;
            self.synced = cur_dir.clone();
            if let Some(d) = &cur_dir {
                self.last[side] = Some((d.clone(), lc(d)));
            }
        }
        // the wheel is stronger than going to a folder that is still being read
        if self.reveal.is_some() && ui.input(|i| i.smooth_scroll_delta().y != 0.0) && ui.rect_contains_pointer(ui.clip_rect()) {
            self.reveal = None;
        }
        let site = match cx.current {
            Some(Loc::Ftp(b, p)) => site_of(cx.sites, &format!("{b}{p}")),
            _ => None,
        };
        if site != self.site {
            self.site_until = (cx.follow && !quiet && site.is_some()).then(|| std::time::Instant::now() + std::time::Duration::from_millis(300));
            self.site_center = None;
            self.site = site;
        }
        self.top_y = ui.cursor().top();
        self.anchor_now = None;
        self.reveal_lc = self.reveal.as_deref().map(lc);
        self.cur_lc = cur_dir.as_deref().map(lc);
        // going to “This PC” (the “Home” button and so on): collapse all folders and scroll to “This PC”
        let is_pc = cx.current == Some(&Loc::ThisPc);
        // (an own look of the tree at start-up stays as in the settings)
        let start = self.layout_open.is_empty() && !cx.layout.is_empty();
        if is_pc && !self.was_pc && cx.collapse_pc && !start && !quiet {
            self.collapse_except(ui.ctx(), None);
            self.last = [None, None];
            self.scroll_pc = 20;
        }
        self.was_pc = is_pc;
        // the previous frame's list of nodes is needed for the collapsing above — clear it only now
        self.visible.0.clear();
        (self.left_x, self.cur_seen, self.cur_x) = (f32::MAX, false, None);
        self.poll_fresh();
        self.closing = std::mem::take(&mut self.collapse_all);
        let closing = self.closing;
        // order, visibility and initial state of the sections come from the settings (0.46.34)
        let layout = layout(cx.layout);
        if !layout.iter().any(|s| s.visible && s.id == "thispc") {
            self.scroll_pc = 0;
        }
        let mut last = None;
        for s in &layout {
            // “expanded at start-up” was changed in the settings — show it at once
            let changed = self.layout_open.iter().any(|(id, o)| *id == s.id && *o != s.open);
            let force = if closing { Some(false) } else { changed.then_some(s.open) };
            let empty = match s.id.as_str() {
                "home" => cx.home.is_none(),
                "desktop" => cx.known.is_empty(),
                "clouds" => cx.clouds.is_empty(),
                _ => false,
            };
            if !s.visible || empty {
                continue;
            }
            // a gap between the blocks; “Home” with “Favorites” and “Desktop” … “Recycle Bin” stand together
            let block = match s.id.as_str() {
                "home" | "fav" => "home",
                "desktop" | "thispc" | "network" | "recycle" => "pc",
                x => x,
            };
            if last.is_some_and(|l| l != block) {
                ui.add_space(9.0);
            }
            last = Some(block);
            let top = ui.cursor().top();
            self.section(ui, cx, &s.id, s.open, force);
            if top + 10.0 > self.view_y.0 && top + 10.0 < self.view_y.1 {
                self.left_x = self.left_x.min(ui.min_rect().left());
            }
        }
        self.layout_open = layout.iter().map(|s| (s.id.clone(), s.open)).collect();
        if self.site_until.is_some_and(|t| std::time::Instant::now() < t) {
            ui.ctx().request_repaint();
        } else {
            self.site_until = None;
        }
        // rows have appeared or vanished above: scroll by as much — not while the tree goes somewhere itself
        self.shift_y = match (&self.anchor, &self.anchor_seen) {
            (Some(a), Some(z)) if self.scroll_req.is_none() && self.reveal.is_none() && self.scroll_pc == 0 => z - a.y,
            _ => 0.0,
        };
        self.anchor = self.anchor_now.take();
        self.anchor_seen = None;
        // the branch has been shown — do not force it open any more (the user can collapse it)
        if self.reveal.is_some() {
            if self.reveal_until.is_some_and(|t| std::time::Instant::now() < t) {
                ui.ctx().request_repaint();
            } else {
                self.reveal = None;
            }
        }
    }

    /// One section of the tree; `open` — whether it is expanded at first, `force` — change the state now.
    fn section(&mut self, ui: &mut Ui, cx: &mut TreeCx, key: &str, open: bool, force: Option<bool>) {
        let ctx = ui.ctx().clone();
        match key {
            "home" => {
                if let Some(h) = cx.home {
                    let ic = cx.icons.real(&ctx, h);
                    force_node(ui, h, force);
                    self.node(ui, cx, h, crate::i18n::t("Головна"), ic, false, open);
                }
            }
            "fav" => {
                // Favorites
                let ic = cx.icons.stock(&ctx, SI_FOLDER);
                group(ui, force, ic, crate::i18n::t("Обране"), "fav", open, |ui| {
                    if cx.favorites.is_empty() {
                        ui.label(RichText::new(crate::i18n::t("Правий клік на теці → «Додати в обране»")).small().weak());
                    }
                    for p in cx.favorites.to_vec() {
                        let label = Loc::Dir(p.clone()).title();
                        let ic = cx.icons.for_dir(&ctx, &p);
                        self.node(ui, cx, &p, &label, ic, true, false);
                    }
                });
            }
            "desktop" => {
                if let Some((n, p)) = cx.known.first().cloned() {
                    let ic = cx.icons.real(&ctx, &p);
                    force_node(ui, &p, force);
                    self.node(ui, cx, &p, &n, ic, false, open);
                }
            }
            "thispc" => {
                let id = ui.make_persistent_id("tree-thispc");
                let cur = cx.current == Some(&Loc::ThisPc);
                let scroll_pc = self.scroll_pc > 0;
                if scroll_pc {
                    self.scroll_pc -= 1;
                    ctx.request_repaint();
                }
                if self.reveal.is_some() || scroll_pc || force.is_some() {
                    let mut st = CollapsingState::load_with_default_open(&ctx, id, open);
                    st.set_open(if self.closing { false } else { self.reveal.is_some() || scroll_pc || force == Some(true) });
                    st.store(&ctx);
                }
                let ic = cx.icons.stock(&ctx, SI_PC);
                CollapsingState::load_with_default_open(&ctx, id, open)
                    .show_header(ui, |ui| {
                        let r = item(ui, ic, crate::i18n::t("Цей ПК"), cur);
                        if scroll_pc {
                            self.scroll_req = Some((r.rect, Some(egui::Align::Min)));
                        }
                        place(&r, cx, Loc::ThisPc);
                    })
                    .body(|ui| {
                        self.in_drives = true;
                        // network drives — here (0.47.1) or, if chosen so, under “Servers” below
                        for d in cx.drives.iter().filter(|d| !cx.net_in_servers || d.kind != crate::win::DriveKind::Network).cloned().collect::<Vec<_>>() {
                            let ic = cx.icons.real(&ctx, &d.root);
                            self.node(ui, cx, &d.root, &drive_label(&d), ic, false, false);
                        }
                        self.in_drives = false;
                    });
            }
            "network" => {
                let ic = cx.icons.stock(&ctx, SI_NETWORK);
                let r = leaf(ui, ic, crate::i18n::t("Мережа"), matches!(cx.current, Some(Loc::Network(_))));
                if r.hovered() {
                    crate::network::prefetch();
                }
                place(&r, cx, Loc::Network(None));
            }
            "recycle" => {
                let ic = cx.icons.stock(&ctx, SI_RECYCLER);
                let r = leaf(ui, ic, crate::i18n::t("Кошик"), cx.current == Some(&Loc::Recycle));
                place(&r, cx, Loc::Recycle);
            }
            "clouds" => {
                if !cx.clouds.is_empty() {
                        let ic = cx.clouds.first().and_then(|(_, p)| cx.icons.real(&ctx, p));
                    group(ui, force, ic, crate::i18n::t("Хмарні сховища"), "clouds", open, |ui| {
                        for (n, p) in cx.clouds.to_vec() {
                            let ic = cx.icons.real(&ctx, &p);
                            self.node(ui, cx, &p, &n, ic, false, false);
                        }
                    });
                }
            }
            "colls" => {
                let ic = cx.icons.stock(&ctx, SI_STACK);
                group(ui, force, ic, crate::i18n::t("Колекції"), "colls", open, |ui| {
                    for n in cx.collections.to_vec() {
                        let loc = Loc::Collection(n.clone());
                        let r = item(ui, crate::menuicons::icon(ui.ctx(), "library", crate::menuicons::Tone::Text), &n, cx.current == Some(&loc));
                        if r.clicked() {
                            cx.actions.push(Action::Navigate(cx.pane, loc.clone()));
                        }
                        r.context_menu(|ui| {
                            if ui.button(crate::i18n::t("Відкрити в новій вкладці")).clicked() {
                                cx.actions.push(Action::NewTab(cx.pane, loc.clone()));
                                ui.close();
                            }
                            if ui.button(crate::i18n::t("Перейменувати…")).clicked() {
                                cx.actions.push(Action::RenameCollection(n.clone()));
                                ui.close();
                            }
                            if ui.button(crate::i18n::t("Видалити колекцію (файли не чіпаються)")).clicked() {
                                cx.actions.push(Action::DeleteCollection(n.clone()));
                                ui.close();
                            }
                        });
                    }
                    if item(ui, crate::menuicons::icon(ui.ctx(), "plus", crate::menuicons::Tone::Text), crate::i18n::t("Нова колекція…"), false).clicked() {
                        cx.actions.push(Action::NewCollection(false));
                    }
                });
            }
            "libs" => {
                let ic = cx.icons.stock(&ctx, SI_FOLDER);
                group(ui, force, ic, crate::i18n::t("Бібліотеки"), "libs", open, |ui| {
                    for (n, p) in cx.known.iter().skip(1).cloned().collect::<Vec<_>>() {
                        let ic = cx.icons.real(&ctx, &p);
                        self.node(ui, cx, &p, &n, ic, false, false);
                    }
                });
            }
            "servers" => {
                let ic = cx.icons.stock(&ctx, SI_WORLD);
                // servers from the address book: FTP, SFTP, WebDAV — the type is in the tooltip and in grey after
                // the name (0.36)
                let force = if self.site_until.is_some() { Some(true) } else { force };
                group(ui, force, ic, crate::i18n::t("Сервери"), "ftp", open, |ui| {
                    // a folder of another computer mapped as a drive
                    self.in_drives = true;
                    for d in cx.drives.iter().filter(|d| cx.net_in_servers && d.kind == crate::win::DriveKind::Network).cloned().collect::<Vec<_>>() {
                        let ic = cx.icons.real(&ctx, &d.root);
                        self.node(ui, cx, &d.root, &drive_label(&d), ic, false, false);
                    }
                    self.in_drives = false;
                    for s in cx.sites.to_vec() {
                        let cur = self.site.as_deref() == Some(s.url.as_str());
                        let kind = crate::ftp::kind_label(&s.url);
                        let r = item(ui, ic, &format!("{}  · {kind}", s.name), cur);
                        if cur && self.site_until.is_some() {
                            // like a folder: only when it is out of view, decided once
                            let out = r.rect.bottom() < self.view_y.0 || r.rect.top() > self.view_y.1;
                            if *self.site_center.get_or_insert(out) {
                                self.scroll_req = Some((r.rect, Some(egui::Align::Center)));
                            }
                        }
                        if r.on_hover_text(&s.url).clicked() {
                            cx.actions.push(Action::GoPath(cx.pane, s.url.clone()));
                        }
                    }
                    if item(ui, crate::menuicons::icon(ui.ctx(), "plus", crate::menuicons::Tone::Text), crate::i18n::t("Підключитися…"), false).clicked() {
                        cx.actions.push(Action::FtpConnect);
                    }
                });
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn node(&mut self, ui: &mut Ui, cx: &mut TreeCx, path: &Path, label: &str, ic: Option<TextureId>, fav: bool, open: bool) {
        let id = node_id(ui.scope_id(), path, fav);
        let path_lc = lc(path);
        let cur = self.cur_lc.as_ref() == Some(&path_lc);
        let kbd = self.focus && self.sel.as_deref() == Some(path) && self.sel_id.is_none_or(|s| s == id);
        // automatic expanding of the path to the active pane's folder
        let reveal_here = self.in_drives && self.reveal_lc.as_ref().is_some_and(|r| r.starts_with(&path_lc));
        let reveal_end = reveal_here && self.reveal_lc.as_ref() == Some(&path_lc);
        if reveal_here && !reveal_end {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            if !st.is_open() {
                st.set_open(true);
                st.store(ui.ctx());
                // at once: a branch of thousands of rows would push the tree about while it grows
                ui.ctx().animate_bool_with_time(id, true, 0.0);
            }
        }
        let scroll_here = reveal_end;
        self.visible.0.push(Rows::Node(path.to_path_buf(), id));
        if self.closing {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.set_open(false);
            st.store(ui.ctx());
        }
        // the spring expansion from the previous frame (in the header itself the state would be overwritten)
        if self.expand_next.as_ref().is_some_and(|e| e.0 == id) {
            self.expand_next = None;
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.set_open(true);
            st.store(ui.ctx());
        }
        let mut spring = false;
        if self.expand_all.as_deref().is_some_and(|a| path.starts_with(a)) {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            if !st.is_open() {
                st.set_open(true);
                st.store(ui.ctx());
                ui.ctx().request_repaint();
            }
        }
        let mut toggle = false;
        CollapsingState::load_with_default_open(ui.ctx(), id, open)
            .show_header(ui, |ui| {
                let r = item(ui, ic, label, cur);
                let y = r.rect.top() - self.top_y;
                if self.anchor.as_ref().is_some_and(|a| a.id == id) {
                    self.anchor_seen = Some(y);
                }
                if self.anchor_now.is_none() && self.in_drives && r.rect.top() >= self.view_y.0 && r.rect.top() < self.view_y.1 {
                    self.anchor_now = Some(Anchor { id, path: path.to_path_buf(), y });
                }
                if r.rect.bottom() > self.view_y.0 && r.rect.top() < self.view_y.1 {
                    self.left_x = self.left_x.min(r.rect.left());
                    self.cur_seen |= cur || self.sel.as_deref() == Some(path);
                    if cur {
                        self.cur_x = Some(r.rect.left());
                    }
                }
                // a click on the icon — expand/collapse the branch (the state changes after the header, otherwise it
                // is overwritten)
                let on_icon = cx.icon_expand
                    && ic.is_some()
                    && r.hover_pos().or(r.interact_pointer_pos()).is_some_and(|p| icon_rect(&r).expand(2.0).contains(p));
                if on_icon && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
                    ui.painter().rect_stroke(icon_rect(&r).expand(2.0), 3.0, egui::Stroke::new(1.0_f32, crate::theme::pal().dim), egui::StrokeKind::Inside);
                }
                let icon_click = on_icon && r.clicked();
                if icon_click {
                    toggle = true;
                }
                if kbd {
                    ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, egui::Stroke::new(1.0_f32, crate::app::accent()), egui::StrokeKind::Inside);
                    // only when the cursor has moved: asked for in every frame, this did not let the wheel scroll the
                    // tree away from the selected folder (until 0.50.1)
                    if self.sel_shown != self.sel {
                        self.sel_shown = self.sel.clone();
                        self.scroll_req = Some((r.rect, None));
                    }
                }
                if scroll_here {
                    let (h, clip) = (r.rect.height() + ui.spacing().item_spacing.y, self.view_y);
                    if !self.reveal_drawn {
                        self.reveal_drawn = true;
                        // A folder that is in view stays where it is: the tree used to put it in the middle at every step,
                        // and everything jumped (0.50.1). Decided once, or the scrolling would stop half-way
                        self.reveal_center = r.rect.bottom() < clip.0 || r.rect.top() > clip.1;
                        let soon = std::time::Instant::now() + std::time::Duration::from_millis(300);
                        self.reveal_until = Some(self.reveal_until.map_or(soon, |t| t.min(soon)));
                    }
                    self.scroll_req = Some(if self.reveal_center {
                        (r.rect, Some(egui::Align::Center))
                    } else {
                        // with room for a few rows below: its subfolders
                        (egui::Rect::from_min_max(r.rect.min - egui::vec2(0.0, h), r.rect.max + egui::vec2(0.0, h * 3.0)), None)
                    });
                }
                if r.clicked() || r.secondary_clicked() {
                    self.focus = true;
                    (self.sel, self.sel_id) = (Some(path.to_path_buf()), Some(id));
                    self.sel_shown = self.sel.clone(); // it is under the mouse
                }
                // files dragged onto a folder of the tree (`DragFiles::moves`: copied or moved)
                let ctx = ui.ctx().clone();
                if egui::DragAndDrop::has_payload_of_type::<crate::app::DragFiles>(&ctx) && r.contains_pointer() {
                    ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, egui::Stroke::new(1.5_f32, crate::app::accent()), egui::StrokeKind::Inside);
                    if let Some(pl) = egui::DragAndDrop::payload::<crate::app::DragFiles>(&ctx).filter(|p| !p.paths.iter().any(|p| path.starts_with(p))) {
                        pl.over(&ctx, path);
                    }
                    // a spring node: a delay — expand
                    if crate::app::spring_hover(&ctx, crate::app::spring_key(("tree", path))) {
                        spring = true;
                    }
                    if ctx.input(|i| i.pointer.any_released()) {
                        if let Some(pl) = egui::DragAndDrop::take_payload::<crate::app::DragFiles>(&ctx) {
                            if !pl.paths.iter().any(|p| path.starts_with(p)) {
                                cx.actions.extend(pl.drop_into(path, ctx.input(|i| i.modifiers)));
                            }
                        }
                    }
                }
                if r.clicked() && !icon_click {
                    cx.actions.push(Action::Navigate(cx.pane, Loc::Dir(path.to_path_buf())));
                }
                if r.middle_clicked() {
                    cx.actions.push(Action::NewTab(cx.pane, Loc::Dir(path.to_path_buf())));
                }
                if r.secondary_clicked() {
                    cx.actions.push(Action::ContextMenu(cx.pane, crate::ctxmenu::MenuTarget::Tree(path.to_path_buf(), fav)));
                }
            })
            .body(|ui| {
                let subs = self.subdirs(path, cx.hidden);
                if subs.as_ref().is_none_or(|s| s.is_empty()) {
                    ui.weak((if subs.is_none() { crate::pane::loading(path) } else { k!("(порожньо)") }).t());
                }
                let subs = subs.unwrap_or_default();
                let mut extra: Vec<(String, PathBuf)> = Vec::new();
                // the path to the pane's folder goes through a hidden folder (AppData…) — show it while the pane is
                // there (doing it only during the expansion does not work: the folder disappeared, the branch got
                // shorter, the scrolling jumped away)
                for (dir, c) in self.last.iter().flatten() {
                    if !self.in_drives || !c.starts_with(&path_lc) || *c == path_lc {
                        continue;
                    }
                    if let Some(next) = dir.components().nth(path.components().count()) {
                        let child = path.join(next);
                        let name_lc = next.as_os_str().to_string_lossy().to_lowercase();
                        if !subs.iter().any(|(n, _)| same_name(n, &name_lc)) && !extra.iter().any(|(n, _)| same_name(n, &name_lc)) {
                            extra.push((next.as_os_str().to_string_lossy().into_owned(), child));
                        }
                    }
                }
                // on the way to the pane's folder or to the folder to be shown — always draw these subfolders
                let depth = path.components().count();
                let next_lc = |p: Option<&PathBuf>| {
                    p.filter(|r| r.starts_with(&path_lc)).and_then(|r| r.components().nth(depth)).map(|c| c.as_os_str().to_owned())
                };
                let keep: Vec<String> = std::iter::once(self.reveal_lc.as_ref()).chain(self.last.iter().map(|l| l.as_ref().map(|l| &l.1))).filter_map(next_lc).map(|k| k.to_string_lossy().into_owned()).collect();
                let spacing = ui.spacing().item_spacing.y;
                // subfolders that are drawn even outside the view: expanded, on the way to a folder to be shown, under
                // the keyboard cursor, about to be expanded
                let every = self.expand_all.as_deref().is_some_and(|a| path.starts_with(a));
                let named: Vec<String> = self
                    .open
                    .iter()
                    .filter(|(id, p)| **id == node_id(ui.scope_id(), p, false))
                    .map(|(_, p)| p)
                    .chain(&self.sel)
                    .chain(self.expand_next.as_ref().map(|e| &e.1))
                    .chain(&self.expand_all)
                    .chain(self.anchor.as_ref().filter(|a| a.id == node_id(ui.scope_id(), &a.path, false)).map(|a| &a.path))
                    .filter(|p| p.parent() == Some(path))
                    .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect();
                let drawn = |n: &str| every || named.iter().any(|x| x == n) || keep.iter().any(|k| same_name(n, k));
                let mut next = 0; // the next subfolder to be drawn in any case
                let mut i = 0;
                while i < subs.len() {
                    if next < i || i == 0 {
                        next = subs[i..].iter().position(|(n, _)| drawn(n)).map_or(subs.len(), |k| i + k);
                    }
                    // rows outside the visible part get only room of the right height, all at once (0.48.1: one by
                    // one; 3000 subfolders still took 3 ms per frame)
                    if self.row_h > 0.0 && i < next {
                        let (y, clip, pitch) = (ui.cursor().min.y, ui.clip_rect(), self.row_h + spacing);
                        let above = ((clip.min.y - y) / pitch).floor().max(0.0) as usize;
                        let n = if y >= clip.max.y { next - i } else { above.min(next - i) };
                        if n > 0 {
                            ui.allocate_exact_size(egui::vec2(1.0, n as f32 * pitch - spacing), Sense::hover());
                            self.visible.0.push(Rows::Range(subs.clone(), i..i + n, ui.scope_id()));
                            i += n;
                            continue;
                        }
                    }
                    let (n, p) = &subs[i];
                    self.child(ui, cx, n, p, spacing);
                    i += 1;
                }
                for (n, p) in &extra {
                    self.child(ui, cx, n, p, spacing);
                }
            });
        if spring {
            self.expand_next = Some((id, path.to_path_buf()));
            ui.ctx().request_repaint();
        }
        if toggle {
            let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
            st.toggle(ui);
            st.store(ui.ctx());
        }
        if is_shown_open(ui.ctx(), id) {
            self.open.entry(id).or_insert_with(|| path.to_path_buf());
        } else {
            self.open.remove(&id);
        }
    }

    /// A subfolder: its node with the icon and the name as Windows shows it.
    fn child(&mut self, ui: &mut Ui, cx: &mut TreeCx, name: &str, p: &Path, spacing: f32) {
        let id = node_id(ui.scope_id(), p, false);
        let ic = cx.icons.for_dir(ui.ctx(), p);
        let n = crate::icons::shown_name(p, None, name).into_owned();
        let y0 = ui.cursor().min.y;
        self.node(ui, cx, p, &n, ic, false, false);
        if !is_shown_open(ui.ctx(), id) {
            let h = (ui.cursor().min.y - y0 - spacing).max(1.0);
            #[cfg(debug_assertions)]
            if h != self.row_h {
                crate::trace::step(&format!("tree row {} -> {h}: {name}", self.row_h));
            }
            self.row_h = h;
        }
    }
}

/// The entry of the address book an address belongs to: the address itself or a folder inside; of several — the deepest.
fn site_of(sites: &[crate::config::FtpSite], at: &str) -> Option<String> {
    sites
        .iter()
        .filter(|s| {
            let u = s.url.trim_end_matches('/');
            at.strip_prefix(u).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .max_by_key(|s| s.url.len())
        .map(|s| s.url.clone())
}

/// Is the node expanded, or still being collapsed by the animation?
fn is_shown_open(ctx: &egui::Context, id: egui::Id) -> bool {
    CollapsingState::load(ctx, id).is_some_and(|s| s.is_open() || s.openness(ctx) > 0.0)
}

/// A 16×16 icon at the start of the row `item` (vertically in the middle).
fn icon_rect(r: &egui::Response) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(r.rect.left(), r.rect.center().y - 8.0), egui::vec2(16.0, 16.0))
}

/// A path in lowercase: Windows does not distinguish case (“E:\downloads” and “E:\Downloads” are the same folder).
fn lc(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}

/// Expand or collapse a top-level folder node (before it is drawn).
fn force_node(ui: &mut Ui, path: &Path, force: Option<bool>) {
    if let Some(on) = force {
        let id = ui.make_persistent_id(("tree", path, false));
        let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, on);
        st.set_open(on);
        st.store(ui.ctx());
    }
}

/// A group of the tree (Favorites, Collections, Libraries…): a click on the name collapses/expands it.
fn group(ui: &mut Ui, force: Option<bool>, ic: Option<TextureId>, title: &str, key: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("section", key));
    if let Some(on) = force {
        let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
        st.set_open(on);
        st.store(ui.ctx());
    }
    let mut st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let header = st.show_header(ui, |ui| item(ui, ic, title, false));
    let (_, hr, _) = header.body(add);
    if hr.inner.clicked() {
        st = CollapsingState::load_with_default_open(ui.ctx(), id, open);
        st.toggle(ui);
        st.store(ui.ctx());
    }
}

/// A click on “This PC”, “Network” or the Recycle Bin — open, a right click — the menu (0.45.1).
fn place(r: &egui::Response, cx: &mut TreeCx, loc: Loc) {
    if r.clicked() {
        cx.actions.push(Action::Navigate(cx.pane, loc));
    } else if r.secondary_clicked() {
        cx.actions.push(Action::ContextMenu(cx.pane, crate::ctxmenu::MenuTarget::Place(loc)));
    }
}

/// A row without expansion (Network, Recycle Bin) — with an indent as in nodes with a triangle.
fn leaf(ui: &mut Ui, ic: Option<TextureId>, label: &str, current: bool) -> egui::Response {
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().indent);
        item(ui, ic, label, current)
    })
    .inner
}

thread_local! {
    /// The right edge of the longest whole name among the rows in view.
    static WIDEST: std::cell::Cell<f32> = const { std::cell::Cell::new(f32::MIN) };
}

/// Take it for this frame.
pub fn widest() -> f32 {
    WIDEST.replace(f32::MIN)
}

/// A row of the tree: icon + name, highlighting of the current folder.
fn item(ui: &mut Ui, ic: Option<TextureId>, label: &str, current: bool) -> egui::Response {
    let bg = ui.painter().add(egui::Shape::Noop);
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ic.is_some() {
                icon(ui, ic);
            }
            ui.add(egui::Label::new(label).selectable(false).truncate())
        })
        .response;
    if ui.clip_rect().y_range().intersects(r.rect.y_range()) {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let name = ui.painter().layout_no_wrap(label.to_owned(), font, egui::Color32::WHITE).size().x;
        WIDEST.set(WIDEST.get().max(r.rect.left() + if ic.is_some() { 21.0 } else { 0.0 } + name));
    }
    let r = ui.interact(r.rect, r.id.with("click"), Sense::click());
    let fill = if current {
        Some(ui.visuals().selection.bg_fill)
    } else if r.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(c) = fill {
        ui.painter().set(bg, egui::Shape::rect_filled(r.rect.expand(1.0), egui::CornerRadius::same(2), c));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows kept as ranges answer exactly like a plain list of all nodes.
    #[test]
    fn shown_rows_like_a_list() {
        let subs = std::sync::Arc::new((0..50).map(|i| (format!("d{i:02}"), PathBuf::from(format!("C:\\x\\d{i:02}")))).collect::<Vec<_>>());
        let scope = egui::Id::unique("scope");
        let id = |p: &str| node_id(scope, Path::new(p), false);
        let s = Shown(vec![
            Rows::Node("C:\\x".into(), id("C:\\x")),
            Rows::Range(subs.clone(), 0..20, scope),
            Rows::Node("C:\\x\\d20".into(), id("C:\\x\\d20")),
            Rows::Node("C:\\x\\d20\\in".into(), id("C:\\x\\d20\\in")),
            Rows::Range(subs.clone(), 21..50, scope),
        ]);
        let mut plain = vec!["C:\\x".to_string()];
        plain.extend((0..50).map(|i| format!("C:\\x\\d{i:02}")));
        plain.insert(22, "C:\\x\\d20\\in".into());
        assert_eq!(s.len(), plain.len());
        for (i, p) in plain.iter().enumerate() {
            assert_eq!(s.get(i), Some((PathBuf::from(p), id(p))), "{i}");
            assert_eq!(s.position(Path::new(p)), Some(i), "{p}");
        }
        assert_eq!(s.get(plain.len()), None);
        assert_eq!(s.position(Path::new("C:\\x\\d99")), None);
    }

    /// Folders that stand in the tree twice — “Home” at the top and under its drive, “Downloads” on the drive (expanded) and in
    /// “Libraries” (collapsed) — and a slow way through the whole tree, down and up: the height stays the same and the tree
    /// never moves by itself. Both went wrong when nodes were told apart by the path (0.50.2, 0.50.3).
    #[test]
    fn scrolls_from_end_to_end() {
        let root = std::env::temp_dir().join(format!("teka-tree-{}", std::process::id()));
        let home = root.join("home");
        let loads = home.join("s20");
        for i in 0..40 {
            std::fs::create_dir_all(home.join(format!("s{i:02}"))).unwrap();
            std::fs::create_dir_all(loads.join(format!("d{i:02}"))).unwrap();
            std::fs::create_dir_all(root.join(format!("z{i:02}"))).unwrap();
        }
        let drives = [DriveInfo { root: root.clone(), name: "T".into(), kind: crate::win::DriveKind::Ssd, total: 0, free: 0, fs: String::new() }];
        let known = [("Desktop".to_string(), home.join("s01")), ("Downloads".to_string(), loads.clone())];
        let (mut tree, mut icons, ctx) = (Tree::default(), Icons::default(), egui::Context::default());
        let mut t = 0.0;
        let side = std::cell::Cell::new(0);
        // one frame: (scroll offset, height of the tree, how much it wants to move by itself)
        let mut frame = |tree: &mut Tree, at: &Loc, to: Option<f32>| {
            t += 0.05;
            let mut out = (0.0, 0.0, 0.0);
            let input = egui::RawInput { time: Some(t), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 400.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                let mut area = egui::ScrollArea::vertical().auto_shrink([false; 2]);
                if let Some(y) = to {
                    area = area.vertical_scroll_offset(y);
                }
                let o = area.show(ui, |ui| {
                    tree.view_y = (ui.clip_rect().top(), ui.clip_rect().bottom());
                    let mut cx = TreeCx {
                        icons: &mut icons,
                        drives: &drives,
                        favorites: &[],
                        known: &known,
                        home: Some(&home),
                        clouds: &[],
                        sites: &[],
                        current: Some(at),
                        hidden: false,
                        pane: side.get(),
                        actions: &mut Vec::new(),
                        collections: &[],
                        follow: true,
                        collapse_pc: false,
                        icon_expand: false,
                        net_in_servers: false,
                        layout: &[],
                    };
                    tree.ui(ui, &mut cx);
                    if let Some((r, align)) = tree.scroll_req.take() {
                        ui.scroll_to_rect_animation(r, align, egui::style::ScrollAnimation::none());
                    }
                });
                out = (o.state.unclamped_offset().y, o.content_size.y, tree.shift_y);
            })
            .textures_delta
            .clear();
            out
        };
        // expand the way to a subfolder of “Downloads” (folders may be read in the background), then go elsewhere
        let deep = Loc::Dir(loads.join("d30"));
        for _ in 0..200 {
            frame(&mut tree, &deep, None);
            if tree.reveal.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let at = Loc::Dir(root.join("z39"));
        for _ in 0..60 {
            frame(&mut tree, &at, None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (_, height, _) = frame(&mut tree, &at, Some(0.0));
        assert!(height > 120.0 * 15.0, "expanded: {height}");
        let last = height - 400.0;
        let steps: Vec<f32> = (0..).map(|i| i as f32 * 13.0).take_while(|y| *y < last).collect();
        for y in steps.iter().chain(steps.iter().rev()) {
            let (got, h, by_itself) = frame(&mut tree, &at, Some(*y));
            assert!((got - y).abs() < 1.0 && (h - height).abs() < 1.0 && by_itself.abs() < 0.5, "at {y}: {got}, height {h} of {height}, moves by {by_itself}");
        }
        // only the other pane becomes active: shown its folder the first time, after that the tree stays where it is
        let mut settle = |tree: &mut Tree, at: &Loc, pane: usize| {
            side.set(pane);
            for _ in 0..50 {
                frame(tree, at, None);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            frame(tree, at, None).0
        };
        let here = settle(&mut tree, &at, 0);
        let there = settle(&mut tree, &deep, 1);
        assert!((here - there).abs() > 100.0, "{here} {there}");
        for _ in 0..2 {
            assert!((settle(&mut tree, &at, 0) - there).abs() < 1.0);
            assert!((settle(&mut tree, &deep, 1) - there).abs() < 1.0);
        }
        // … until the pane goes to another folder
        let next = Loc::Dir(root.join("z38"));
        assert!((settle(&mut tree, &next, 0) - there).abs() > 100.0);
        settle(&mut tree, &at, 0);
        // the arrow keys: every press is one row down, past the second row of a folder too
        tree.focus = true;
        (tree.sel, tree.sel_id) = (None, None);
        for i in 0..60 {
            tree.key(&ctx, egui::Key::ArrowDown, None);
            frame(&mut tree, &at, None);
            let now = tree.visible.position_of(tree.sel.as_deref().unwrap(), tree.sel_id);
            assert_eq!(now, Some(i), "{:?}", tree.sel);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The row of a server is found in its subfolders too, and with or without a slash at the end.
    #[test]
    fn server_row() {
        let s = |u: &str| crate::config::FtpSite { name: u.into(), url: u.into() };
        let l = [s("gdrive://Мій"), s("ftp://a@h/"), s("ftp://a@h/docs")];
        assert_eq!(site_of(&l, "gdrive://Мій/").as_deref(), Some("gdrive://Мій"));
        assert_eq!(site_of(&l, "gdrive://Мій/a/b").as_deref(), Some("gdrive://Мій"));
        assert_eq!(site_of(&l, "ftp://a@h/docs/x").as_deref(), Some("ftp://a@h/docs"));
        assert_eq!(site_of(&l, "ftp://a@h/docs2").as_deref(), Some("ftp://a@h/"));
        assert_eq!(site_of(&l, "gdrive://Мійх/"), None);
    }

    #[test]
    fn names_and_side_shift() {
        assert!(same_name("AppData", "appdata") && same_name("ЇЖАК", "їжак"));
        assert!(!same_name("AppData2", "appdata") && !same_name("App", "appdata"));
        assert_eq!(side_shift(40.0, 240.0), 0.0);
        let s = side_shift(300.0, 240.0);
        assert!(s > 0.0 && s < 300.0 && 300.0 - s + 130.0 <= 240.0, "{s}");
    }

    fn ids(l: &[TreeSection]) -> Vec<&str> {
        l.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn layout_fills_gaps() {
        let def = layout(&[]);
        assert_eq!(ids(&def), SECTIONS.iter().map(|s| s.0).collect::<Vec<_>>());
        let sec = |id: &str| TreeSection { id: id.into(), visible: false, open: false };
        // an unknown and a repeated one are skipped, the rest go next to their neighbours
        let l = layout(&[sec("libs"), sec("new-one"), sec("thispc"), sec("libs")]);
        assert_eq!(ids(&l), ["home", "fav", "desktop", "libs", "servers", "thispc", "network", "recycle", "clouds", "colls"]);
        assert!(!l[3].visible && l[4].visible);
        assert_eq!(layout(&def), def);
        assert_eq!(layout(&layout_libs_first()), layout_libs_first());
        let one: TreeSection = serde_json::from_str(r#"{"id":"fav"}"#).unwrap();
        assert!(one.visible);
    }
}
