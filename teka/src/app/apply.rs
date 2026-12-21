//! Running actions (`Action`): the dispatcher (handlers by topic — app/act_*.rs, 0.32). A part of `impl App` moved
//! out of app.rs (0.31).

use super::*;

impl App {
    pub(super) fn apply(&mut self, a: Action, ctx: &egui::Context) {
        // a locked tab does not change its folder — the move opens in a new tab
        let a = match a {
            Action::Navigate(i, loc) if self.panes[i].tab().locked && loc != self.panes[i].tab().loc => Action::NewTab(i, loc),
            Action::Open(i, path, true) if self.panes[i].tab().locked && matches!(self.panes[i].tab().loc, Loc::Dir(_)) => Action::NewTab(i, Loc::Dir(path)),
            Action::Up(i) if self.panes[i].tab().locked => match self.panes[i].tab().loc.parent() {
                Some(par) => Action::NewTab(i, par),
                None => return,
            },
            other => other,
        };
        // the branches are by topic in app/act_*.rs; each handler returns the action if it is not its own
        let Some(a) = self.act_nav(a, ctx) else { return };
        let Some(a) = self.act_view(a, ctx) else { return };
        let Some(a) = self.act_files(a, ctx) else { return };
        if self.act_tools(a, ctx).is_some() {
            debug_assert!(false, "дія без обробника");
        }
    }
}
