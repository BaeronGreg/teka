//! Вікно ходу копіювання й переміщення (0.46.16): звідки й куди, смуга, файли й байти, швидкість
//! зараз і в середньому, графік швидкості, файли, що копіюються, черга; пауза, скасування, «Сховати».
//! Показується, коли в налаштуваннях вибрано окреме вікно (`NavPrefs::copy_progress == 0`, типово);
//! сховане вікно лишає хід на панелі інструментів, і клік по ньому відкриває вікно знову.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

use eframe::egui::{self, vec2, Align2, Color32, RichText, Sense, Stroke};

use crate::copier::Progress;

/// Скільки секунд історії швидкості на графіку.
const SPAN: f64 = 60.0;
/// Як часто брати зразок швидкості, с.
const STEP: f64 = 0.1;

#[derive(Default)]
pub struct CopyWin {
    /// Зразки (час, скопійовано байтів) поточної операції.
    hist: Vec<(f64, u64)>,
    /// Операція, до якої належить історія (адреса `Progress`).
    key: usize,
    /// Користувач сховав вікно для цієї операції.
    pub hidden: bool,
    /// Вікно відкрито кнопкою з панелі, хоч у налаштуваннях вибрано «на панелі інструментів».
    pub forced: bool,
    /// Лише для перевірки в debug (`TEKA_COPY_HIDE`): сховати вікно наступної операції одразу.
    pub hide_next: bool,
    /// Файл останнього питання «файл уже існує», про яке вже повідомили (блимання на панелі задач).
    asked: Option<std::path::PathBuf>,
    /// Підсумок операції з пропущеними файлами (вікно «Не все скопійовано»).
    pub summary: Option<crate::copier::Summary>,
    /// Час графіка: іде лише поза паузою, тож на паузі графік стоїть, а після неї продовжується без провалу.
    vt: f64,
    /// Справжній час попереднього кадру.
    last_real: f64,
    /// Верх шкали графіка — зростає одразу, спадає плавно (щоб графік не «дихав»).
    top: f64,
    /// Показана середня швидкість — плавно наздоганяє справжню (пунктир не стрибає).
    avg_shown: f64,
    /// Низ шкали графіка: шкала охоплює лише діапазон швидкостей, а не від нуля.
    bot: f64,
    /// «Жива» голова кривої: щокадру плавно тягнеться до останньої швидкості, тож кінець графіка не стрибає.
    head: f64,
    /// Скільки рядків «що копіюється зараз» уже бувало в цій операції: блок не меншає назад, і вікно
    /// не смикається, коли потоків з файлами то 1, то 4 (дрібні файли).
    rows: usize,
}

impl CopyWin {
    /// Нова операція — нова історія, вікно знову видно.
    fn sync(&mut self, pr: &Arc<Progress>) {
        let k = Arc::as_ptr(pr) as usize;
        if k != self.key {
            self.key = k;
            self.hist.clear();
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
        }
    }

    /// Чи видно вікно для цієї операції (`window_mode` — у налаштуваннях вибрано окреме вікно).
    pub fn shown(&mut self, pr: &Arc<Progress>, window_mode: bool) -> bool {
        self.sync(pr);
        !self.hidden && (window_mode || self.forced)
    }

    /// Нове питання «файл уже існує» — привернути увагу (блимання на панелі задач), один раз на питання.
    pub fn notice_conflict(&mut self, pr: &Arc<Progress>) {
        let dst = pr.conflict.lock().unwrap().as_ref().map(|c| c.dst.clone()).or_else(|| pr.failure.lock().unwrap().as_ref().map(|f| f.src.clone()));
        if dst.is_some() && dst != self.asked {
            crate::system::flash_main();
        }
        self.asked = dst;
    }

    /// Вікно «Не все скопійовано»: список пропущених файлів з причинами. Повертає (переміщення?, [(тека, файли)])
    /// для «Повторити пропущені».
    #[allow(clippy::type_complexity)]
    pub fn summary_ui(&mut self, ctx: &egui::Context) -> Option<(bool, Vec<(std::path::PathBuf, Vec<std::path::PathBuf>)>)> {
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
                ui.set_width(540.0);
                ui.horizontal(|ui| {
                    if let Some(img) = crate::menuicons::gimage(ui.ctx(), "⚠", crate::menuicons::tone_color(crate::menuicons::Tone::Yellow), 24.0) {
                        ui.add(img);
                    }
                    ui.label(RichText::new(crate::tr!("Пропущено файлів: {}", s.failed.len())).strong().size(15.0));
                });
                ui.add_space(6.0);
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
                    if ui.add(crate::menuicons::gbutton(ui, "↺ Повторити пропущені").min_size(vec2(0.0, 28.0))).clicked() {
                        retry = true;
                    }
                    if ui.add(crate::menuicons::gbutton(ui, "📋 Копіювати список").min_size(vec2(0.0, 28.0))).clicked() {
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
            // пропущені — у ту саму теку, куди мали лягти (згруповано за текою призначення)
            let mut groups: Vec<(std::path::PathBuf, Vec<std::path::PathBuf>)> = Vec::new();
            for (src, dst, _) in s.failed {
                let d = dst.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                match groups.iter_mut().find(|g| g.0 == d) {
                    Some(g) => g.1.push(src),
                    None => groups.push((d, vec![src])),
                }
            }
            return Some((s.mv, groups));
        }
        if close {
            self.summary = None;
        }
        None
    }

    /// Відкрити вікно знову (кнопка або клік по ходу на панелі інструментів).
    pub fn reopen(&mut self) {
        self.hidden = false;
        self.forced = true;
    }

    /// Швидкість за останні ~2 с, байт/с.
    fn speed_now(&self) -> f64 {
        let Some(&(t1, d1)) = self.hist.last() else { return 0.0 };
        let Some(&(t0, d0)) = self.hist.iter().rev().find(|(t, _)| t1 - t >= 2.0).or(self.hist.first()) else { return 0.0 };
        if t1 - t0 < 0.2 {
            return 0.0;
        }
        d1.saturating_sub(d0) as f64 / (t1 - t0)
    }

    /// Намалювати вікно. `queued` — назви завдань, що чекають у черзі.
    pub fn ui(&mut self, ctx: &egui::Context, pr: &Arc<Progress>, queued: &[String]) {
        self.sync(pr);
        if self.hidden {
            return;
        }
        let real = ctx.input(|i| i.time);
        let dt = if self.last_real > 0.0 { (real - self.last_real).clamp(0.0, 1.0) } else { 0.0 };
        self.last_real = real;
        let paused = pr.paused.load(Relaxed);
        if !paused {
            self.vt += dt;
        }
        let now = self.vt;
        let done = pr.done.load(Relaxed);
        if !paused && self.hist.last().is_none_or(|(t, _)| now - t >= STEP) {
            self.hist.push((now, done));
            let cut = self.hist.iter().position(|(t, _)| now - t <= SPAN).unwrap_or(0);
            if cut > 0 {
                self.hist.drain(..cut);
            }
        }
        let pl = crate::theme::pal();
        // на паузі все, що «рухається», жовте
        let tint = if paused { crate::menuicons::tone_color(crate::menuicons::Tone::Yellow) } else { pl.accent };
        let title = if pr.mv { crate::i18n::t("Переміщення") } else { crate::i18n::t("Копіювання") };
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
                ui.set_width(W);
                ui.spacing_mut().item_spacing.y = 6.0;
                let frac = pr.fraction();
                let speed_now = if paused { 0.0 } else { self.speed_now() };
                // середня — за часом графіка (на паузі він стоїть, тож і середня не повзає)
                let avg = if self.vt > 1.0 { done as f64 / self.vt } else { pr.speed() };

                // ── відсоток і швидкість ──
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{:.0} %", frac * 100.0)).size(28.0).strong().color(pl.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                ui.label(RichText::new(crate::tr!("{}/с", crate::model::fmt_size(speed_now as u64))).size(17.0).strong().color(tint));
                                let sub = if paused {
                                    crate::i18n::t("пауза").to_string()
                                } else {
                                    pr.eta().map(|s| if s >= 60 { crate::tr!("ще {} хв {} с", s / 60, s % 60) } else { crate::tr!("ще {} с", s) }).unwrap_or_default()
                                };
                                ui.label(RichText::new(sub).color(pl.dim));
                            });
                        });
                    });
                });

                // ── смуга ──
                let (r, _) = ui.allocate_exact_size(vec2(W, 8.0), Sense::hover());
                ui.painter().rect_filled(r, 4.0, pl.bar_bg);
                if frac > 0.0 {
                    let mut f = r;
                    f.set_width((r.width() * frac).max(8.0));
                    ui.painter().rect_filled(f, 4.0, tint);
                }
                ui.add_space(2.0);

                // ── звідки → куди ──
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
                        ui.add_sized(vec2(44.0, 18.0), egui::Label::new(RichText::new(cap).small().color(pl.dim)));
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
                    place(ui, crate::i18n::t("Звідки:"), &pr.from, "📁");
                    place(ui, crate::i18n::t("Куди:"), &pr.to, "➡");
                });

                // ── плитки з числами ──
                let (fd, ft) = (pr.files_done.load(Relaxed), pr.files_total.load(Relaxed));
                let total = pr.total.load(Relaxed);
                let threads = pr.threads.load(Relaxed).max(1);
                let tiles = [
                    (crate::i18n::t("Файли"), format!("{fd} / {ft}")),
                    (crate::i18n::t("Обсяг"), format!("{} / {}", crate::model::fmt_size(done), crate::model::fmt_size(total))),
                    (crate::i18n::t("Середня"), crate::tr!("{}/с", crate::model::fmt_size(avg as u64))),
                    (crate::i18n::t("Потоки"), threads.to_string()),
                ];
                // ширини плиток: обсяг найдовший, потоки — одна цифра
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

                // ── графік швидкості за останню хвилину ──
                let (r, _) = ui.allocate_exact_size(vec2(W, 78.0), Sense::hover());
                let p = ui.painter_at(r);
                p.rect(r, 6.0, pl.list_bg, Stroke::new(1.0, pl.line), egui::StrokeKind::Inside);
                // точка — середня швидкість за 2 с (20 зразків), далі ковзне згладжування: копіювання йде ривками
                let mut pts: Vec<(f64, f64)> = self.hist.windows(21).map(|w| (w[20].0, w[20].1.saturating_sub(w[0].1) as f64 / (w[20].0 - w[0].0).max(0.01))).collect();
                let mut sm = pts.first().map(|x| x.1).unwrap_or(0.0);
                for q in pts.iter_mut() {
                    sm += (q.1 - sm) * 0.25;
                    q.1 = sm;
                }
                if let Some(&(_, v)) = pts.last() {
                    self.head = if self.head <= 0.0 { v } else if paused { self.head } else { self.head + (v - self.head) * (1.0 - (-dt / 0.3).exp()) };
                    pts.push((now, self.head));
                }
                // шкала — лише діапазон швидкостей (щонайменше 25 % від найбільшої), з запасом 15 %
                let hi = pts.iter().map(|x| x.1).fold(avg.max(1.0), f64::max);
                let lo = pts.iter().map(|x| x.1).fold(avg.max(1.0), f64::min);
                let span = (hi - lo).max(hi * 0.25);
                let mid = (hi + lo) / 2.0;
                let (t_top, t_bot) = (mid + span * 0.65, (mid - span * 0.65).max(0.0));
                // шкала: розширюється швидко (0,3 с), звужується повільно (3 с); середня — за ≈ 1 с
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
                // за часом — від початку на всю ширину, далі останні 60 с
                let shown = now.clamp(10.0, SPAN);
                let x = |t: f64| (r.right() - 6.0 - ((now - t) / shown) as f32 * (r.width() - 7.0)).max(r.left() + 1.0);
                // сітка: чверті висоти
                for k in 1..4 {
                    let yy = inner.bottom() - (inner.height() - 10.0) * k as f32 / 4.0;
                    p.hline(r.x_range().shrink(6.0), yy, Stroke::new(1.0, pl.line.gamma_multiply(0.6)));
                }
                if pts.len() > 1 {
                    let line: Vec<egui::Pos2> = pts.iter().map(|&(t, v)| egui::pos2(x(t), y(v))).collect();
                    let fill = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 45);
                    for w in line.windows(2) {
                        // заливка під кривою — смужками (крива не опукла)
                        p.add(egui::Shape::convex_polygon(vec![w[0], w[1], egui::pos2(w[1].x, inner.bottom()), egui::pos2(w[0].x, inner.bottom())], fill, Stroke::NONE));
                    }
                    p.add(egui::Shape::line(line.clone(), Stroke::new(2.0, tint)));
                    if let Some(last) = line.last() {
                        p.circle_filled(*last, 3.0, tint);
                    }
                }
                if self.avg_shown > 0.0 {
                    // середня швидкість — штрихова лінія
                    let ya = y(self.avg_shown);
                    p.extend(egui::Shape::dashed_line(&[egui::pos2(r.left() + 6.0, ya), egui::pos2(r.right() - 6.0, ya)], Stroke::new(1.0, pl.dim), 5.0, 4.0));
                }
                let small = egui::FontId::proportional(10.5);
                if top > 1.1 {
                    p.text(r.left_top() + vec2(7.0, 4.0), Align2::LEFT_TOP, crate::tr!("{}/с", crate::model::fmt_size(top as u64)), small.clone(), pl.dim);
                    p.text(r.left_bottom() + vec2(7.0, -4.0), Align2::LEFT_BOTTOM, crate::tr!("{}/с", crate::model::fmt_size(bot as u64)), small.clone(), pl.dim);
                }
                p.text(r.right_bottom() + vec2(-7.0, -4.0), Align2::RIGHT_BOTTOM, crate::tr!("{} с", shown.round() as u64), small.clone(), pl.dim);
                p.text(r.right_top() + vec2(-7.0, 4.0), Align2::RIGHT_TOP, crate::i18n::t("— — середня"), small, pl.dim);

                // ── що копіюється зараз ──
                let active = pr.active.lock().unwrap().clone();
                let cur: Vec<String> = if active.is_empty() { vec![pr.current.lock().unwrap().clone()] } else { active };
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
                        // порожні рядки до найбільшої кількості, що вже бувала (сталий розмір вікна)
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

                // ── черга ──
                if !queued.is_empty() {
                    egui::CollapsingHeader::new(RichText::new(crate::tr!("У черзі: {}", queued.len())).color(pl.dim))
                        .id_salt("copy-queue")
                        .show(ui, |ui| {
                            for q in queued.iter().take(8) {
                                ui.add(egui::Label::new(RichText::new(format!("• {q}")).small().color(pl.dim)).truncate());
                            }
                        });
                }

                // ── кнопки ──
                ui.add_space(2.0);
                ui.allocate_ui_with_layout(vec2(W, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let b = crate::menuicons::gbutton(ui, if paused { "▶ Продовжити" } else { "⏸ Пауза" });
                    if ui.add(b.min_size(vec2(118.0, 26.0))).clicked() {
                        pr.paused.store(!paused, Relaxed);
                    }
                    let red = crate::menuicons::tone_color(crate::menuicons::Tone::Red);
                    let b = crate::menuicons::gbutton_c(ui, "✕ Скасувати", Some(red));
                    if ui.add(b.min_size(vec2(110.0, 26.0))).clicked() {
                        pr.cancel.store(true, Relaxed);
                        pr.answer(crate::copier::Answer::Cancel, false);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = crate::menuicons::gbutton(ui, "⏷ Сховати");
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
        // під час копіювання — плавно (≈ 30 кадрів/с), на паузі — рідко
        ctx.request_repaint_after(std::time::Duration::from_millis(if paused { 250 } else { 33 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_now_from_history() {
        let mut w = CopyWin::default();
        assert_eq!(w.speed_now(), 0.0);
        w.hist = vec![(0.0, 0), (1.0, 100), (2.0, 300), (3.0, 600)];
        // останні 2 с: з t=1 до t=3 — 500 байтів
        assert!((w.speed_now() - 250.0).abs() < 1e-6);
    }
}
