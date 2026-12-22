//! The question “An assistant wants to change files” (0.52) and carrying the change out. What may be asked for at all is
//! checked before, in `change.rs`.

use super::*;
use crate::change::{shown, Change};

/// A request that waits for the user.
pub(crate) struct Ask {
    pub change: Change,
    /// The program that asks, as it calls itself.
    pub who: String,
    pub reply: std::sync::mpsc::Sender<serde_json::Value>,
    /// When it was first drawn (the buttons wake up a little later) and when it came.
    pub seen: Option<Instant>,
    pub came: Instant,
}

/// Without an answer the request is refused. `remote::ask_change` waits a little longer.
pub const PATIENCE: Duration = Duration::from_secs(100);
/// The buttons do not react at first: the window appears by itself, and a click meant for something else must not allow it.
const WAKE: Duration = Duration::from_millis(900);

impl App {
    pub(super) fn remote_change(&mut self, change: Change, who: String, reply: std::sync::mpsc::Sender<serde_json::Value>, ctx: &egui::Context) {
        // an assistant gone wild must not bury the user in questions
        if self.asks.len() >= 20 {
            let _ = reply.send(crate::change::answer(Err("Too many requests are waiting for the user.".into())));
            return;
        }
        if !self.nav.remote_ask {
            self.carry_out(change, reply);
            return;
        }
        self.asks.push_back(Ask { change, who, reply, seen: None, came: Instant::now() });
        // not to the front: the user may be typing in another program
        if crate::system::main_hidden() {
            crate::system::show_quietly(ctx);
        } else {
            crate::system::flash_main();
        }
        ctx.request_repaint();
    }

    /// Requests that nobody has answered, also while the window is minimised.
    pub(super) fn expire_asks(&mut self, ctx: &egui::Context) {
        self.asks.retain(|a| {
            let late = a.came.elapsed() > PATIENCE;
            if late {
                let _ = a.reply.send(crate::change::answer(Err("The user did not answer.".into())));
            }
            !late
        });
        if let Some(a) = self.asks.front() {
            ctx.request_repaint_after(PATIENCE.saturating_sub(a.came.elapsed()) + Duration::from_millis(50));
        }
    }

    pub(super) fn ask_ui(&mut self, ctx: &egui::Context) {
        let more = self.asks.len().saturating_sub(1);
        let Some(a) = self.asks.front_mut() else { return };
        let seen = *a.seen.get_or_insert_with(Instant::now);
        let awake = seen.elapsed() >= WAKE;
        if !awake {
            ctx.request_repaint_after(WAKE - seen.elapsed());
        }
        let pl = crate::theme::pal();
        let t = crate::i18n::t;
        let mut answer = None;
        let danger = matches!(a.change, Change::Recycle(_));
        egui::Window::new(t("Помічник просить дозволу")).id(egui::Id::unique("assistant-ask")).collapsible(false).resizable(false).order(egui::Order::Foreground).anchor(Align2::CENTER_CENTER, [0.0, -40.0]).show(ctx, |ui| {
            dialog_style(ui);
            ui.set_width(520.0);
            ui.spacing_mut().button_padding = vec2(14.0, 5.0);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (icon, tone) = if danger { ("triangle-alert", crate::menuicons::Tone::Red) } else { ("circle-help", crate::menuicons::Tone::Blue) };
                if let Some(t) = crate::menuicons::icon(ui.ctx(), icon, tone) {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(t, vec2(28.0, 28.0))));
                }
                ui.add_space(4.0);
                let what = match &a.change {
                    Change::MakeDir(_) => t("Створити теку").to_string(),
                    Change::Rename(..) => t("Перейменувати").to_string(),
                    Change::Copy(v, _) => crate::tr!("Копіювати: {n}", v.len()),
                    Change::Move(v, _) => crate::tr!("Перемістити: {n}", v.len()),
                    Change::Recycle(v) => crate::tr!("Перемістити в Кошик: {n}", v.len()),
                };
                ui.vertical(|ui| {
                    ui.label(RichText::new(what).strong().size(16.0));
                    ui.weak(crate::tr!("Запит від: {who}", shown(&a.who)));
                });
            });
            ui.add_space(6.0);
            let line = |ui: &mut egui::Ui, s: String| ui.add(egui::Label::new(RichText::new(shown(&s)).monospace().size(12.5)).wrap());
            let (paths, to): (&[PathBuf], Option<String>) = match &a.change {
                Change::MakeDir(p) => (std::slice::from_ref(p), None),
                Change::Rename(p, n) => (std::slice::from_ref(p), Some(n.clone())),
                Change::Copy(v, d) | Change::Move(v, d) => (v, Some(d.display().to_string())),
                Change::Recycle(v) => (v, None),
            };
            // all of them can be looked at, not only the first ones
            egui::ScrollArea::vertical().id_salt("ask-paths").max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                for p in paths {
                    line(ui, p.display().to_string());
                }
            });
            if let Some(d) = to {
                ui.add_space(4.0);
                ui.label(if matches!(a.change, Change::Rename(..)) { t("Нова назва:") } else { t("Куди:") });
                line(ui, d);
            }
            ui.add_space(8.0);
            ui.weak(t("Дозволяйте, лише якщо ви самі про це просили. Без відповіді запит буде відхилено."));
            if more > 0 {
                ui.weak(crate::tr!("Чекають ще запити: {n}", more));
            }
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(awake, egui::Button::new(t("Відхилити"))).clicked() {
                    answer = Some(false);
                }
                let yes = egui::Button::new(RichText::new(t("Дозволити")).color(if danger { Color32::WHITE } else { crate::theme::on_accent() }).strong()).fill(if danger { pl.error } else { pl.accent });
                if ui.add_enabled(awake, yes).clicked() {
                    answer = Some(true);
                }
            });
        });
        // no keys here on purpose: Enter and Space may be meant for something else
        let Some(yes) = answer else { return };
        let Some(a) = self.asks.pop_front() else { return };
        if yes {
            self.carry_out(a.change, a.reply);
        } else {
            let _ = a.reply.send(crate::change::answer(Err("The user refused.".into())));
        }
        ctx.request_repaint();
    }

    /// Through the queue and into the journal, like the user's own operations: Ctrl+Z takes back everything except the
    /// Recycle Bin.
    fn carry_out(&mut self, change: Change, reply: std::sync::mpsc::Sender<serde_json::Value>) {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
        let what = |v: &[PathBuf]| if let [p] = v { crate::tr!("«{}»", name(p)) } else { plural(v.len(), crate::i18n::t("об'єкт"), crate::i18n::t("об'єкти"), crate::i18n::t("об'єктів")) };
        type Work = Box<dyn FnOnce() -> Result<Option<Undo>, String> + Send>;
        let same = change.clone();
        let (title, detail, work): (String, String, Work) = match change {
            Change::MakeDir(p) => (crate::tr!("Помічник: нова тека «{}»", name(&p)), p.display().to_string(), Box::new(move || std::fs::create_dir(&p).map(|_| Some(Undo::Recycle(vec![p]))).map_err(|e| io_err(&e)))),
            Change::Rename(p, n) => (
                crate::tr!("Помічник: перейменування «{}» → «{n}»", name(&p), n),
                p.display().to_string(),
                Box::new(move || {
                    let new = p.with_file_name(&n);
                    std::fs::rename(&p, &new).map(|_| Some(Undo::Rename(vec![(new, p)]))).map_err(|e| io_err(&e))
                }),
            ),
            Change::Copy(v, d) => (crate::tr!("Помічник: копіювання {} → «{}»", what(&v), name(&d)), crate::jobs::detail(&v, Some(&d)), Box::new(copy_job(v, d))),
            Change::Move(v, d) => (crate::tr!("Помічник: переміщення {} → «{}»", what(&v), name(&d)), crate::jobs::detail(&v, Some(&d)), Box::new(move_job(v, d))),
            Change::Recycle(v) => (crate::tr!("Помічник: у Кошик {}", what(&v)), crate::jobs::detail(&v, None), Box::new(move || win::recycle_only(&v).map(|_| None))),
        };
        self.status(title.clone());
        let _ = reply.send(serde_json::json!({"running": true}));
        self.jobs.submit_d(title, detail, move || {
            let r = crate::change::again(&same).and_then(|_| work());
            let _ = reply.send(crate::change::answer(r.as_ref().map(|_| ()).map_err(|e| format!("It did not work: {e}"))));
            r
        });
    }
}
