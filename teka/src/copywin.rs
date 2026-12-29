//! The copy and move progress window (0.46.16): from and to, the bar, files and bytes, the current and average
//! speed, the speed graph, the files being copied, the queue; pause, cancel, “Hide”. Shown when a separate window is
//! chosen in the settings (`NavPrefs::copy_progress == 0`, the default); a hidden window leaves the progress on the
//! toolbar, and a click on it opens the window again.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

use eframe::egui::{self, vec2, Align2, Color32, RichText, Sense, Stroke};

use crate::copier::Progress;

/// How many seconds of the speed history the graph shows.
const SPAN: f64 = 60.0;
/// How often to take a speed sample, s.
const STEP: f64 = 0.1;

/// Where the progress of copying is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Nowhere,
    Window,
    Toolbar,
}

#[derive(Default)]
pub struct CopyWin {
    /// Samples (time, bytes copied) of the current operation.
    hist: Vec<(f64, u64)>,
    /// The operation the history belongs to (the address of `Progress`).
    key: usize,
    /// How long the operation has really been working, s: without pauses and questions.
    work: f64,
    /// When `work` was counted last.
    seen: Option<std::time::Instant>,
    /// The operation is long enough to be shown; stays so to its end.
    long: bool,
    /// The user hid the window for this operation.
    pub hidden: bool,
    /// The window was opened with the button on the toolbar, although “on the toolbar” is chosen in the settings.
    pub forced: bool,
    /// Only for checking in debug (`TEKA_COPY_HIDE`): hide the window of the next operation at once.
    pub hide_next: bool,
    /// The file of the last “file already exists” question that has already been announced (flashing in the
    /// taskbar).
    asked: Option<std::path::PathBuf>,
    /// Summary of an operation with skipped files (the “Not everything was copied” window).
    pub summary: Option<crate::copier::Summary>,
    /// Time of the graph: it goes only outside a pause, so the graph stands still while paused and goes on after it
    /// without a gap.
    vt: f64,
    /// The real time of the previous frame.
    last_real: f64,
    /// The top of the graph's scale — grows at once, falls smoothly (so that the graph does not “breathe”).
    top: f64,
    /// The shown average speed — smoothly catches up with the real one (the dashed line does not jump).
    avg_shown: f64,
    /// The bottom of the graph's scale: the scale covers only the range of speeds, not from zero.
    bot: f64,
    /// The “live” head of the curve: every frame it is drawn smoothly to the last speed, so the end of the graph
    /// does not jump.
    head: f64,
    /// How many rows “being copied now” there have been in this operation: the block does not shrink back, and the
    /// window does not jerk when there is now 1, now 4 threads with files (small files).
    rows: usize,
    /// The numbers beside the per cent, as they are read: they change twice a second, not with every frame.
    calm: Calm,
    /// For `estimate`: when the amount changed, to what, how long after the change before, the average speed and the time left
    /// then.
    last: (f64, u64, f64, f64, Option<u64>),
    /// Samples (time, speed) for the graph.
    speeds: Vec<(f64, f64)>,
    /// The speed of the last 5 s: the time left is counted by it. By the average of the whole work a slow start was dragged along
    /// to the end: 45 s were promised where 14 were left.
    rate: f64,
    /// Time gone while a question is open and nothing has been copied. It counts only when something comes after all.
    held: f64,
}

/// Speed and time left for a person: smoothed and changed only from time to time. Painted anew in every frame they trembled so
/// that nobody could read them (until 0.58.1).
#[derive(Default)]
struct Calm {
    /// The time of the last change; None — nothing has been shown yet.
    at: Option<f64>,
    speed: f64,
    avg: f64,
    /// Seconds left: runs down by itself like a clock and is drawn slowly to the estimate.
    left: Option<f64>,
    /// The seconds as they are written.
    said: Option<u64>,
    /// The ends of the scale of the graph, as they are written.
    ends: (u64, u64),
}

impl Calm {
    const EVERY: f64 = 0.5;

    fn update(&mut self, now: f64, speed: f64, avg: f64, left: Option<u64>) {
        let Some(at) = self.at else {
            // the first speeds are of the first moment: they are not shown yet
            if speed > 0.0 {
                *self = Calm { at: Some(now), speed, avg, left: left.map(|s| s as f64), said: None, ends: (0, 0) };
                self.say();
            }
            return;
        };
        let dt = now - at;
        if dt < Self::EVERY {
            return;
        }
        self.at = Some(now);
        self.speed += (speed - self.speed) * (1.0 - (-dt / 1.5).exp());
        self.avg = avg;
        self.left = match (self.left, left.map(|s| s as f64)) {
            (Some(was), Some(new)) => {
                let run = (was - dt).max(0.0);
                // far from the truth (the speed has really changed) — at once
                Some(if (new - run).abs() > (run * 0.3).max(10.0) { new } else { run + (new - run) * (1.0 - (-dt / 2.0).exp()) })
            }
            (_, new) => new,
        };
        self.say();
    }

    /// More than a minute goes in steps of 5 s: the estimate is no better than that. It goes down with every step, but up only when
    /// it is clearly more: back and forth by one step could not be read.
    fn say(&mut self) {
        self.said = self.left.map(|s| {
            let (new, up) = if s >= 60.0 { ((s / 5.0).round() * 5.0, 10.0) } else { (s.ceil().max(1.0), 3.0) };
            match self.said {
                Some(was) if new > was as f64 && new < was as f64 + up => was,
                _ => new as u64,
            }
        });
    }
}

impl CopyWin {
    /// A new operation — a new history, the window is visible again.
    fn sync(&mut self, pr: &Arc<Progress>) {
        let k = Arc::as_ptr(pr) as usize;
        if k != self.key {
            self.key = k;
            self.hist.clear();
            self.work = 0.0;
            self.seen = None;
            self.long = false;
            self.hidden = false;
            self.forced = false;
            if self.hide_next {
                self.hide_next = false;
                self.hidden = true;
            }
            self.vt = 0.0;
            self.last_real = 0.0;
            self.top = 0.0;
            self.avg_shown = 0.0;
            self.rows = 0;
            self.bot = 0.0;
            self.head = 0.0;
            self.calm = Calm::default();
            self.last = Default::default();
            self.speeds.clear();
            self.rate = 0.0;
            self.held = 0.0;
        }
    }

    /// Where the progress is shown now (`window_mode` — a separate window is chosen in the settings). Nowhere, while the
    /// question “file already exists” waits for its first answer (nothing has been copied yet), and for an operation that
    /// is over in a moment: the window would only flash.
    pub fn place(&mut self, pr: &Arc<Progress>, window_mode: bool) -> Place {
        // a deletion has no speed to show: only its questions
        if pr.kind == crate::copier::Kind::Delete {
            return Place::Nowhere;
        }
        self.sync(pr);
        if !self.long {
            let dt = self.seen.replace(std::time::Instant::now()).map_or(0.0, |t| t.elapsed().as_secs_f64());
            self.long = self.step(dt, pr.waiting(), pr.eta());
        }
        if !self.long {
            Place::Nowhere
        } else if !self.hidden && (window_mode || self.forced) {
            Place::Window
        } else {
            Place::Toolbar
        }
    }

    /// `dt` s have passed; `left` — an estimate of the seconds left. Whether the progress is worth showing.
    fn step(&mut self, dt: f64, waiting: bool, left: Option<u64>) -> bool {
        if waiting {
            return false;
        }
        // after a question the whole time of thinking would come at once
        self.work += dt.min(0.1);
        self.work >= 0.6 && left.is_none_or(|s| s >= 1)
    }

    /// A new “file already exists” question — draw attention (flashing in the taskbar), once per question.
    pub fn notice_conflict(&mut self, pr: &Arc<Progress>) {
        let dst = pr.conflict.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.dst.clone()).or_else(|| pr.failure.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|f| f.src.clone()));
        if dst.is_some() && dst != self.asked {
            crate::system::flash_main();
        }
        self.asked = dst;
    }

    /// The “Not everything was copied” window: the list of skipped files with the reasons. Returns (is it a move,
    /// [(folder, files)], [(original, copy)] where only the original has to go) for “Retry skipped”.
    #[allow(clippy::type_complexity)]
    pub fn summary_ui(&mut self, ctx: &egui::Context) -> Option<(bool, Vec<(std::path::PathBuf, Vec<std::path::PathBuf>)>, Vec<(std::path::PathBuf, std::path::PathBuf)>)> {
        let s = self.summary.as_ref()?;
        let pl = crate::theme::pal();
        let (mut close, mut retry) = (false, false);
        let title = if s.mv { crate::i18n::t("Не все переміщено") } else { crate::i18n::t("Не все скопійовано") };
        egui::Window::new(title)
            .id(egui::Id::unique("copy-summary-win"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                crate::app::dialog_style(ui);
                ui.set_width(540.0);
                ui.horizontal(|ui| {
                    if let Some(img) = crate::menuicons::gimage(ui.ctx(), "⚠", crate::menuicons::tone_color(crate::menuicons::Tone::Yellow), 24.0) {
                        ui.add(img);
                    }
                    ui.label(RichText::new(crate::tr!("Пропущено файлів: {}", s.failed.len())).strong().size(15.0));
                });
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(pl.list_bg)
                    .stroke(Stroke::new(1.0, pl.line))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for (src, _, why) in &s.failed {
                                let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(RichText::new(&name).strong()).truncate()).on_hover_text(src.display().to_string());
                                    ui.add(egui::Label::new(RichText::new(why).color(pl.error)).truncate()).on_hover_text(why.as_str());
                                });
                            }
                            for e in &s.other {
                                ui.add(egui::Label::new(RichText::new(e).color(pl.error)).wrap());
                            }
                        });
                    });
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if ui.add(crate::menuicons::gbutton(ui, k!("↺ Повторити пропущені")).min_size(vec2(0.0, 28.0))).clicked() {
                        retry = true;
                    }
                    if ui.add(crate::menuicons::gbutton(ui, k!("📋 Копіювати список")).min_size(vec2(0.0, 28.0))).clicked() {
                        let t: Vec<String> = s.failed.iter().map(|(p, _, w)| format!("{}\t{}", p.display(), w)).chain(s.other.iter().cloned()).collect();
                        ui.ctx().copy_text(t.join("\n"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(crate::i18n::t("Закрити")).min_size(vec2(90.0, 28.0))).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if retry {
            let s = self.summary.take()?;
            // the skipped ones — into the same folder where they were to go (grouped by the destination folder)
            let mut groups: Vec<(std::path::PathBuf, Vec<std::path::PathBuf>)> = Vec::new();
            for (src, dst, _) in s.failed {
                if s.twice.iter().any(|t| t.0 == src) {
                    continue; // copied already
                }
                let d = dst.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                match groups.iter_mut().find(|g| g.0 == d) {
                    Some(g) => g.1.push(src),
                    None => groups.push((d, vec![src])),
                }
            }
            return Some((s.mv, groups, s.twice));
        }
        if close || crate::app::esc_closes(ctx) {
            self.summary = None;
        }
        None
    }

    /// Open the window again (the button or a click on the progress on the toolbar).
    pub fn reopen(&mut self) {
        self.hidden = false;
        self.forced = true;
    }

    /// Speed over the last ~2 s, bytes/s. Counted from change to change: 7-Zip tells its progress in whole per cents, and by the
    /// clock it was nothing for two seconds and then twice too much.
    fn speed_now(&self) -> f64 {
        self.speed_over(2.0)
    }

    fn speed_over(&self, span: f64) -> f64 {
        let Some(&(now, d1)) = self.hist.last() else { return 0.0 };
        // when each amount was reached, the newest first
        let mut steps = self.hist.windows(2).rev().filter(|w| w[1].1 > w[0].1).map(|w| w[1]);
        let Some((t1, _)) = steps.next() else { return 0.0 };
        let (mut before, mut gap) = (t1, 0.0_f64);
        let mut from = self.hist[0];
        for s in steps {
            gap = gap.max(before - s.0);
            before = s.0;
            if t1 - s.0 >= span {
                from = s;
                break;
            }
        }
        let bytes = d1.saturating_sub(from.1) as f64;
        // nothing new for longer than usual: it is getting slower
        let end = if now - t1 > (gap * 1.5).max(0.5) { now } else { t1 };
        if end - from.0 < 0.2 { 0.0 } else { bytes / (end - from.0) }
    }

    /// The average speed and the seconds left, taken when the amount has changed; between the changes the clock runs down.
    fn estimate(&mut self, now: f64, done: u64, pr: &Progress) -> (f64, Option<u64>) {
        let (at, was, gap, avg, left) = self.last;
        if done != was || avg <= 0.0 || now - at > (gap * 2.0).max(10.0) {
            let left = if self.rate > 1.0 { Some((pr.total.load(Relaxed).saturating_sub(done) as f64 / self.rate) as u64) } else { pr.eta() };
            self.last = (now, done, if done != was { now - at } else { gap }, pr.speed(), left);
            return (self.last.3, self.last.4);
        }
        (avg, left.map(|s| s.saturating_sub((now - at) as u64)))
    }

    /// Take a sample. Also while the window is hidden, or all that was done meanwhile looked like one jump of the speed when it came
    /// back. Returns the time since the sample before.
    pub fn sample(&mut self, ctx: &egui::Context, pr: &Progress) -> f64 {
        let real = ctx.input(|i| i.time);
        let dt = if self.last_real > 0.0 { (real - self.last_real).max(0.0) } else { 0.0 };
        self.last_real = real;
        self.tick(dt, pr.done.load(Relaxed), pr.waiting(), pr.paused.load(Relaxed));
        dt
    }

    /// While it waits for an answer the clock stands still, but only when nothing is done: other threads may go on copying behind
    /// the question.
    fn tick(&mut self, dt: f64, done: u64, waiting: bool, paused: bool) {
        if paused {
            return;
        }
        if waiting && self.hist.last().is_some_and(|h| h.1 == done) {
            self.held += dt;
            return;
        }
        self.vt += dt + if waiting { self.held } else { 0.0 };
        self.held = 0.0;
        self.point(self.vt, done);
    }

    fn point(&mut self, now: f64, done: u64) {
        if self.hist.last().is_none_or(|(t, _)| now - t >= STEP) {
            self.hist.push((now, done));
            // the last changes stay longer: a per cent of a very big 7z archive takes more than a minute
            let mut steps = (1..self.hist.len()).rev().filter(|&k| self.hist[k].1 > self.hist[k - 1].1);
            let need = steps.nth(1).map_or(0, |k| k - 1);
            let old = |span: f64| self.hist.iter().position(|(t, _)| now - t <= span).unwrap_or(0);
            let cut = old(SPAN).min(need).max(old(SPAN * 15.0));
            self.hist.drain(..cut);
            if now - self.hist[0].0 >= 2.0 {
                let v = self.speed_now();
                self.rate = self.speed_over(5.0);
                self.speeds.push((now, v));
                self.speeds.retain(|(t, _)| now - t <= SPAN);
            }
        }
    }

    /// Draw the window. `queued` — names of the jobs waiting in the queue. `true` — the user has just hidden it.
    pub fn ui(&mut self, ctx: &egui::Context, pr: &Arc<Progress>, queued: &[String]) -> bool {
        self.sync(pr);
        if self.hidden {
            return false;
        }
        let dt = self.sample(ctx, pr);
        let paused = pr.paused.load(Relaxed);
        let now = self.vt;
        let done = pr.done.load(Relaxed);
        let pl = crate::theme::pal();
        // while paused everything that “moves” is yellow
        let tint = if paused { crate::menuicons::tone_color(crate::menuicons::Tone::Yellow) } else { pl.accent };
        let title = pr.title();
        let area = ctx.content_rect();
        const W: f32 = 460.0;
        let mut hide = false;
        egui::Window::new(title)
            .id(egui::Id::unique("copy-progress-win"))
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::RIGHT_BOTTOM)
            .default_pos(area.right_bottom() - vec2(18.0, 40.0))
            .show(ctx, |ui| {
                crate::app::dialog_style(ui);
                ui.set_width(W);
                ui.spacing_mut().item_spacing.y = 6.0;
                let frac = pr.fraction();
                let speed_now = if paused { 0.0 } else { self.speed_now() };
                let (avg, left) = self.estimate(now, done, pr);
                // nothing goes on behind a question: how long it takes depends on the answer
                let stands = paused || self.held > 0.5;
                if !paused {
                    self.calm.update(now, speed_now, avg, left);
                }

                // ── percentage and speed ──
                // painted at fixed places: in a layout the numbers moved with their own width
                let (head, _) = ui.allocate_exact_size(vec2(W, 40.0), Sense::hover());
                let p = ui.painter();
                p.text(head.left_center(), Align2::LEFT_CENTER, format!("{:.0} %", (frac * 100.0).floor()), egui::FontId::proportional(28.0), pl.text);
                let speed = crate::tr!("{}/с", crate::model::fmt_size(if stands { 0 } else { self.calm.speed as u64 }));
                p.text(head.right_top(), Align2::RIGHT_TOP, speed, egui::FontId::proportional(17.0), tint);
                let sub = if paused {
                    crate::i18n::t("пауза").to_string()
                } else if stands {
                    String::new()
                } else {
                    self.calm.said.map(|s| if s >= 60 { crate::tr!("ще {} хв {} с", s / 60, s % 60) } else { crate::tr!("ще {} с", s) }).unwrap_or_default()
                };
                p.text(head.right_bottom(), Align2::RIGHT_BOTTOM, sub, egui::TextStyle::Body.resolve(ui.style()), pl.dim);

                // ── the bar ──
                let (r, _) = ui.allocate_exact_size(vec2(W, 8.0), Sense::hover());
                ui.painter().rect_filled(r, 4.0, pl.bar_bg);
                if frac > 0.0 {
                    let mut f = r;
                    f.set_width((r.width() * frac).max(8.0));
                    ui.painter().rect_filled(f, 4.0, tint);
                }

                // ── from → to ──
                let card = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                    egui::Frame::new()
                        .fill(pl.list_bg)
                        .stroke(Stroke::new(1.0, pl.line))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(W - 22.0);
                            add(ui);
                        });
                };
                let place = |ui: &mut egui::Ui, cap: &str, path: &str, icon: &str| {
                    let p = std::path::Path::new(path);
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
                    let parent = p.parent().map(|x| x.display().to_string()).unwrap_or_default();
                    ui.horizontal(|ui| {
                        crate::app::label_in(ui, [44.0, 18.0], egui::Label::new(RichText::new(cap).small().color(pl.dim)));
                        if let Some(img) = crate::menuicons::gimage(ui.ctx(), icon, tint, 16.0) {
                            ui.add(img);
                        }
                        ui.add(egui::Label::new(RichText::new(&name).strong()).truncate()).on_hover_text(path);
                        if !parent.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&parent).small().color(pl.dim)).truncate()).on_hover_text(path);
                        }
                    });
                };
                card(ui, &mut |ui| {
                    place(ui, if pr.kind == crate::copier::Kind::Wipe { crate::i18n::t("Диск:") } else { crate::i18n::t("Звідки:") }, &pr.from, "📁");
                    if !pr.to.is_empty() {
                        place(ui, crate::i18n::t("Куди:"), &pr.to, "➡");
                    }
                });

                // ── tiles with numbers ──
                let (fd, ft) = (pr.files_done.load(Relaxed), pr.files_total.load(Relaxed));
                let total = pr.total.load(Relaxed);
                let threads = pr.threads.load(Relaxed).max(1);
                let tiles = [
                    (crate::i18n::t("Файли"), format!("{fd} / {ft}")),
                    (crate::i18n::t("Обсяг"), format!("{} / {}", crate::model::fmt_size(done), crate::model::fmt_size(total))),
                    (crate::i18n::t("Середня"), crate::tr!("{}/с", crate::model::fmt_size(self.calm.avg as u64))),
                    (crate::i18n::t("Потоки"), threads.to_string()),
                ];
                // widths of the tiles: the amount is the longest, the threads — one digit
                let share = [0.22, 0.36, 0.26, 0.16];
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for ((cap, val), k) in tiles.iter().zip(share) {
                        let tw = (W - 3.0 * 6.0) * k;
                        egui::Frame::new()
                            .fill(pl.list_bg)
                            .stroke(Stroke::new(1.0, pl.line))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(tw - 18.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.label(RichText::new(*cap).small().color(pl.dim));
                                    ui.add(egui::Label::new(RichText::new(val).strong()).truncate());
                                });
                            });
                    }
                });

                // ── speed graph for the last minute ──
                let (r, _) = ui.allocate_exact_size(vec2(W, 78.0), Sense::hover());
                let p = ui.painter_at(r);
                p.rect(r, 6.0, pl.list_bg, Stroke::new(1.0, pl.line), egui::StrokeKind::Inside);
                // a point is the speed over 2 s, then moving smoothing: copying goes in bursts
                let mut pts = self.speeds.clone();
                let mut sm = pts.first().map(|x| x.1).unwrap_or(0.0);
                for q in pts.iter_mut() {
                    sm += (q.1 - sm) * 0.25;
                    q.1 = sm;
                }
                if let Some(&(_, v)) = pts.last() {
                    self.head = if self.head <= 0.0 { v } else if paused { self.head } else { self.head + (v - self.head) * (1.0 - (-dt / 0.3).exp()) };
                    pts.push((now, self.head));
                }
                // the scale is only the range of speeds (at least 25 % of the greatest), with a margin of 15 %
                let hi = pts.iter().map(|x| x.1).fold(avg.max(1.0), f64::max);
                let lo = pts.iter().map(|x| x.1).fold(avg.max(1.0), f64::min);
                let span = (hi - lo).max(hi * 0.25);
                let mid = (hi + lo) / 2.0;
                let (t_top, t_bot) = (mid + span * 0.65, (mid - span * 0.65).max(0.0));
                // the scale widens quickly (0.3 s) and narrows slowly (3 s); the average — in ≈ 1 s
                let ease = |tc: f64| 1.0 - (-dt / tc).exp();
                if self.top <= 0.0 {
                    (self.top, self.bot) = (t_top, t_bot);
                } else if !paused {
                    self.top += (t_top - self.top) * ease(if t_top > self.top { 0.3 } else { 3.0 });
                    self.bot += (t_bot - self.bot) * ease(if t_bot < self.bot { 0.3 } else { 3.0 });
                }
                if self.avg_shown <= 0.0 {
                    self.avg_shown = avg;
                } else if !paused {
                    self.avg_shown += (avg - self.avg_shown) * ease(1.0);
                }
                let (top, bot) = (self.top.max(1.0), self.bot.min(self.top - 1.0).max(0.0));
                let inner = r.shrink2(vec2(1.0, 6.0));
                let y = |v: f64| (inner.bottom() - ((v - bot) / (top - bot)) as f32 * (inner.height() - 10.0)).clamp(inner.top(), inner.bottom());
                // by time — from the start over the whole width, then the last 60 s
                let shown = now.clamp(10.0, SPAN);
                let x = |t: f64| (r.right() - 6.0 - ((now - t) / shown) as f32 * (r.width() - 7.0)).max(r.left() + 1.0);
                // the grid: quarters of the height
                for k in 1..4 {
                    let yy = inner.bottom() - (inner.height() - 10.0) * k as f32 / 4.0;
                    p.hline(r.x_range().shrink(6.0), yy, Stroke::new(1.0, pl.line.gamma_multiply(0.6)));
                }
                if pts.len() > 1 {
                    let line: Vec<egui::Pos2> = pts.iter().map(|&(t, v)| egui::pos2(x(t), y(v))).collect();
                    let fill = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 45);
                    for w in line.windows(2) {
                        // the fill under the curve — in strips (the curve is not convex)
                        p.add(egui::Shape::convex_polygon(vec![w[0], w[1], egui::pos2(w[1].x, inner.bottom()), egui::pos2(w[0].x, inner.bottom())], fill, Stroke::NONE));
                    }
                    p.add(egui::Shape::line(line.clone(), Stroke::new(2.0, tint)));
                    if let Some(last) = line.last() {
                        p.circle_filled(*last, 3.0, tint);
                    }
                }
                if self.avg_shown > 0.0 {
                    // the average speed — a dashed line
                    let ya = y(self.avg_shown);
                    p.extend(egui::Shape::dashed_line(&[egui::pos2(r.left() + 6.0, ya), egui::pos2(r.right() - 6.0, ya)], Stroke::new(1.0, pl.dim), 5.0, 4.0));
                }
                let small = egui::FontId::proportional(10.5);
                if self.calm.at == Some(now) || self.calm.ends.0 == 0 {
                    self.calm.ends = (top as u64, bot as u64);
                }
                if top > 1.1 {
                    p.text(r.left_top() + vec2(7.0, 4.0), Align2::LEFT_TOP, crate::tr!("{}/с", crate::model::fmt_size(self.calm.ends.0)), small.clone(), pl.dim);
                    p.text(r.left_bottom() + vec2(7.0, -4.0), Align2::LEFT_BOTTOM, crate::tr!("{}/с", crate::model::fmt_size(self.calm.ends.1)), small.clone(), pl.dim);
                }
                p.text(r.right_bottom() + vec2(-7.0, -4.0), Align2::RIGHT_BOTTOM, crate::tr!("{} с", shown.round() as u64), small.clone(), pl.dim);
                p.text(r.right_top() + vec2(-7.0, 4.0), Align2::RIGHT_TOP, crate::i18n::t("— — середня"), small, pl.dim);

                // ── being copied now ──
                let active = pr.active.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let cur: Vec<String> = if active.is_empty() { vec![pr.current.lock().unwrap_or_else(|e| e.into_inner()).clone()] } else { active };
                let cur: Vec<&String> = cur.iter().filter(|n| !n.is_empty()).collect();
                self.rows = self.rows.max(cur.len().min(4) + usize::from(cur.len() > 4));
                let rows = self.rows;
                if rows > 0 {
                    card(ui, &mut |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for n in cur.iter().take(4) {
                            ui.horizontal(|ui| {
                                if let Some(img) = crate::menuicons::gimage(ui.ctx(), "📄", pl.dim, 14.0) {
                                    ui.add(img);
                                }
                                ui.add(egui::Label::new(n.as_str()).truncate()).on_hover_text(n.as_str());
                            });
                        }
                        if cur.len() > 4 {
                            ui.label(RichText::new(crate::tr!("… і ще {}", cur.len() - 4)).small().color(pl.dim));
                        }
                        // empty rows up to the greatest number there has been (a constant window size)
                        for _ in cur.len().min(4) + usize::from(cur.len() > 4)..rows {
                            ui.horizontal(|ui| {
                                if let Some(img) = crate::menuicons::gimage(ui.ctx(), "📄", egui::Color32::TRANSPARENT, 14.0) {
                                    ui.add(img);
                                }
                                ui.label(" ");
                            });
                        }
                    });
                }

                // ── the queue ──
                if !queued.is_empty() {
                    egui::CollapsingHeader::new(RichText::new(crate::tr!("У черзі: {}", queued.len())).color(pl.dim))
                        .id_salt("copy-queue")
                        .show(ui, |ui| {
                            for q in queued.iter().take(8) {
                                ui.add(egui::Label::new(RichText::new(format!("• {q}")).small().color(pl.dim)).truncate());
                            }
                        });
                }

                // ── buttons ──
                ui.allocate_ui_with_layout(vec2(W, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let b = crate::menuicons::gbutton(ui, if paused { k!("▶ Продовжити") } else { k!("⏸ Пауза") });
                    if ui.add_enabled(!pr.no_pause.load(Relaxed), b.min_size(vec2(118.0, 26.0))).clicked() {
                        pr.paused.store(!paused, Relaxed);
                    }
                    let red = crate::menuicons::tone_color(crate::menuicons::Tone::Red);
                    // a file that has been begun is erased to its end: that may take half a minute
                    let stops = pr.cancel.load(Relaxed);
                    let b = match pr.kind {
                        _ if !stops => crate::menuicons::gbutton_c(ui, k!("✕ Скасувати"), Some(red)),
                        crate::copier::Kind::Erase => egui::Button::new(crate::i18n::t("Дотираю поточний файл…")),
                        _ => egui::Button::new(crate::i18n::t("Зупиняю…")),
                    };
                    if ui.add_enabled(!stops, b.min_size(vec2(110.0, 26.0))).clicked() {
                        pr.cancel.store(true, Relaxed);
                        pr.answer(crate::copier::Answer::Cancel, false);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = crate::menuicons::gbutton(ui, k!("⏷ Сховати"));
                        if ui.add(b.min_size(vec2(96.0, 26.0))).on_hover_text(crate::i18n::t("Хід лишиться на панелі інструментів; клік по ньому відкриє вікно")).clicked() {
                            hide = true;
                        }
                    });
                });
            });
        if hide {
            self.hidden = true;
            self.forced = false;
        }
        // while copying — smoothly (≈ 30 frames/s), while paused — rarely
        ctx.request_repaint_after(std::time::Duration::from_millis(if paused { 250 } else { 33 }));
        hide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whole per cents, as 7-Zip tells them: one every 3 s, looked at ten times a second.
    #[test]
    fn whole_per_cents_give_an_even_speed() {
        let mut w = CopyWin::default();
        let mut seen = Vec::new();
        for k in 0..400 {
            let t = k as f64 / 10.0;
            w.hist.push((t, (t / 3.0) as u64 * 30_000_000));
            if t > 10.0 {
                seen.push(w.speed_now());
            }
        }
        assert!(seen.iter().all(|v| (v / 1e7 - 1.0).abs() < 0.1), "{seen:?}");
        // it stands still: the speed goes down and does not stay as it was
        for k in 400..700 {
            w.hist.push((k as f64 / 10.0, 13 * 30_000_000));
        }
        assert!(w.speed_now() < 2e6, "{}", w.speed_now());
    }

    /// 430 MB: 6 s at 2 MB/s, then 20 MB/s. The time left has to follow the speed of now, not the average.
    #[test]
    fn a_slow_start_is_forgotten() {
        let mut w = CopyWin::default();
        let (total, slow, fast) = (430e6, 2e6, 20e6);
        let end = 6.0 + (total - 6.0 * slow) / fast;
        for k in 0..((end * 30.0) as usize) {
            let t = k as f64 / 30.0;
            let done = if t < 6.0 { t * slow } else { 6.0 * slow + (t - 6.0) * fast };
            w.point(t, done as u64);
            let left = if w.rate > 1.0 { Some(((total - done) / w.rate) as u64) } else { None };
            w.calm.update(t, w.speed_now(), 1e7, left);
            if t > 14.0 {
                let (said, real) = (w.calm.said.unwrap() as f64, end - t);
                assert!((said - real).abs() <= (real * 0.4).max(3.0), "{t:.1}: {said} s promised, {real:.1} left");
            }
        }
    }

    /// A per cent takes 80 s, longer than the graph shows; and a question while another thread goes on copying.
    #[test]
    fn long_per_cents_and_questions() {
        let mut w = CopyWin::default();
        for k in 0..6000 {
            let t = k as f64 / 10.0;
            w.point(t, (t / 80.0) as u64 * 800_000_000);
            assert!(t < 170.0 || (w.speed_now() / 1e7 - 1.0).abs() < 0.35, "{t}: {}", w.speed_now());
        }
        let mut w = CopyWin::default();
        let mut done = 0;
        for k in 0..900 {
            // 10 MB/s in blocks, five a second; between the 10th and the 20th second a question is open
            if k % 6 == 0 {
                done += 2_000_000;
            }
            w.tick(1.0 / 30.0, done, (300..600).contains(&k), false);
            assert!(k < 90 || (w.speed_now() / 1e7 - 1.0).abs() < 0.2, "{k}: {}", w.speed_now());
        }
        // nothing is done while it waits: the clock stands
        let (vt, v) = (w.vt, w.speed_now());
        (0..900).for_each(|_| w.tick(1.0 / 30.0, done, true, false));
        w.tick(1.0 / 30.0, done, false, false);
        assert!(w.vt - vt < 0.3 && (w.speed_now() / v - 1.0).abs() < 0.2, "{} {}", w.vt - vt, w.speed_now());
    }

    #[test]
    fn time_left_does_not_tremble() {
        let mut c = Calm::default();
        let (mut seen, mut last) = (Vec::new(), None);
        // 30 frames a second for a minute, the estimate jumps by ±8 s around the truth, the speed by a quarter
        for k in 0..1800 {
            let t = k as f64 / 30.0;
            let noise = ((k * 7919) % 17) as f64 - 8.0;
            c.update(t, 1e7 * (1.0 + noise / 32.0), 1e7, Some((300.0 - t + noise) as u64));
            let now = c.said;
            if now != last {
                seen.push((t, now.unwrap() as i64));
                last = now;
            }
        }
        assert!(seen.len() < 25, "{seen:?}");
        assert!(seen.windows(2).filter(|w| w[1].1 > w[0].1).count() <= 2, "{seen:?}");
        assert!((seen.last().unwrap().1 - 240).abs() <= 10, "{seen:?}");
        // the speed has really fallen: it is said soon
        for k in 0..30 {
            c.update(60.0 + k as f64 / 10.0, 1e6, 1e6, Some(2000));
        }
        assert!(c.said.unwrap() > 1900);
        // the last minute goes by single seconds, never below zero
        let mut c = Calm::default();
        for k in 0..100 {
            c.update(k as f64 / 10.0, 1.0, 1.0, Some(9u64.saturating_sub(k / 10)));
            assert!(c.said.is_none_or(|s| s <= 10));
        }
    }

    /// No window during the first question and for a short operation; once open, it stays.
    #[test]
    fn shown_only_when_it_takes_time() {
        let mut w = CopyWin::default();
        assert!((0..200).all(|_| !w.step(0.05, true, None)), "a question");
        assert!(!w.step(10.0, false, Some(9)), "the time of thinking is not work");
        assert!((0..9).all(|_| !w.step(0.05, false, Some(9))));
        assert!((0..3).any(|_| w.step(0.05, false, Some(9))));
        let mut w = CopyWin::default();
        assert!((0..100).all(|_| !w.step(0.05, false, Some(0))), "almost done");
    }

    #[test]
    fn speed_now_from_history() {
        let mut w = CopyWin::default();
        assert_eq!(w.speed_now(), 0.0);
        w.hist = vec![(0.0, 0), (1.0, 100), (2.0, 300), (3.0, 600)];
        // the last 2 s: from t=1 to t=3 — 500 bytes
        assert!((w.speed_now() - 250.0).abs() < 1e-6);
    }
}
