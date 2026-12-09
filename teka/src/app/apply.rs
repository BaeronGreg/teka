//! Виконання дій (`Action`): диспетчер (обробники за темами — app/act_*.rs, 0.32).
//! Частина `impl App`, винесена з app.rs (0.31).

use super::*;

impl App {
    pub(super) fn apply(&mut self, a: Action, ctx: &egui::Context) {
        // закріплена вкладка не змінює теку — перехід відкривається новою вкладкою
        let a = match a {
            Action::Navigate(i, loc) if self.panes[i].tab().locked && loc != self.panes[i].tab().loc => Action::NewTab(i, loc),
            Action::Open(i, path, true) if self.panes[i].tab().locked && matches!(self.panes[i].tab().loc, Loc::Dir(_)) => Action::NewTab(i, Loc::Dir(path)),
            Action::Up(i) if self.panes[i].tab().locked => match self.panes[i].tab().loc.parent() {
                Some(par) => Action::NewTab(i, par),
                None => return,
            },
            other => other,
        };
        // гілки — за темами в app/act_*.rs; кожен обробник повертає дію, якщо вона не його
        let Some(a) = self.act_nav(a, ctx) else { return };
        let Some(a) = self.act_view(a, ctx) else { return };
        let Some(a) = self.act_files(a, ctx) else { return };
        if self.act_tools(a, ctx).is_some() {
            debug_assert!(false, "дія без обробника");
        }
    }
}
