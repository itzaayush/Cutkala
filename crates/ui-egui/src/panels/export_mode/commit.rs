//! The foot of the Export page: the file about to be made with the one Export button, the running export as a bar with
//! the time left, and the finished file with what can be done with it.

use std::sync::atomic::Ordering::Relaxed;

use craft::behavior::MotionKind;
use craft::theme::TypeRole;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{LeastWidth, Pad, Politeness, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, clicked};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::runtime::open::{OpenRequest, request_open};
use craft::ui::style::{SurfaceKind, Variant};
use egui::{Align2, Pos2, Rect, Stroke, Ui, Vec2, pos2, vec2};
use filmcraft_engine::export::{HdrSignal, format_bytes};
use filmcraft_engine::project::Sequence;
use serde_json::json;

use super::cards::{Forecast, about, choice_name};
use super::preview::{burns_captions, omits_captions, range_ticks};
use super::{CUSTOM, FilmcraftApp, are_settings_locked, export_params, instagram, output_file_name};
use crate::kit::{Brush, Room, Weight, glide, mix, moves};

/// How the last export started here ended.
#[derive(Clone, Debug)]
pub(crate) struct Finished {
    pub path: String,
    /// Whether Instagram takes the file, for an Instagram export.
    pub instagram: Option<bool>,
    /// The error of an export that failed.
    pub error: Option<String>,
    /// When the page first showed it, for the mark's one movement.
    pub since: Option<f64>,
}

/// The foot of the page.
pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, q: &Sequence) {
    let resolved = app.ui.export.settings.resolve(q.settings.width, q.settings.height, q.settings.frame_rate, q.settings.sample_rate);
    let captions_omitted = omits_captions(&app.ui.export, q, resolved.rate);
    // One live region says what the export does with the captions: the omission warning, or that burning is on.
    let caption_notice = if captions_omitted {
        Some(tl!("Captions in this range will be omitted."))
    } else if burns_captions(&app.ui.export, q, resolved.rate) {
        Some(tl!("Caption burning is enabled."))
    } else {
        None
    };
    let locked = are_settings_locked(app);
    let queue_active = app.session.export_queue.is_active();
    // The export the button cancels: the click acts on the job its label was drawn for, not one looked up again.
    let running = crate::jobs::running_export(app).map(|job| std::sync::Arc::clone(&job.progress));
    let active = running.is_some();
    let label = if queue_active {
        tl!("Exporting").to_owned()
    } else if active {
        tl!("Cancel").to_owned()
    } else {
        choice_name(&app.ui.export.preset).map_or_else(|| tl!("Export").to_owned(), |name| tlf!("Export {name}", name))
    };
    let (start, end) = range_ticks(&app.ui.export, q);
    let need = instagram::Need::of(&app.ui.export.settings, q, filmcraft_time::TimeRange::from_bounds(start, end));
    let (mut send, mut go, mut burn, mut reveal) = (false, false, false, false);
    let mut ready = true;
    if active {
        app.ui.export.finished = None;
    }
    let done = app.ui.export.finished.as_ref().is_some_and(|f| f.error.is_none());
    let line_of = |app: &mut FilmcraftApp, ui: &mut Ui| match &running {
        Some(progress) => running_line(app, ui, progress),
        None if app.ui.export.finished.is_some() => finished_line(app, ui),
        None => file_line(app, ui, q, end - start),
    };
    Stack::new().surface(SurfaceKind::Panel).pad(Pad::Regular).fill_width().show(ui, |ui, _| {
        // The caption notice stands over the buttons, so it never covers the preview however short the column is.
        if let Some(message) = caption_notice {
            let mut notice =
                Notice::new(if captions_omitted { Tone::Warn } else { Tone::Neutral }, message).layout(NoticeLayout::Inline).announce(Politeness::Polite);
            if captions_omitted {
                notice = notice.automation_key("export.captions.warning");
            }
            notice.show(ui);
            if captions_omitted {
                burn = clicked(&Button::new(tl!("Burn Captions Into Video")).enabled(!locked).automation_key("export.captions.burn").show(ui));
            }
        }
        if let Some(need) = &need {
            let choice = &mut app.ui.export.over_length;
            need.show(ui, choice, !locked);
            ready = need.is_met(choice);
        }
        Row::new().fill_width().align(RowAlign::Start).show(ui, |ui, _| {
            line_of(app, ui);
            if done {
                reveal = clicked(&Button::new(tl!("Show in Folder")).automation_key("export.reveal").show(ui));
            }
            let queue = Button::new(tl!("Send to Queue")).variant(Variant::GHOST).enabled(!locked && ready).automation_key("export.sendToQueue");
            // Choosing to burn the captions in leaves the keyboard at the export controls.
            let queue = if burn { queue.request_focus(FocusRequest::Take) } else { queue };
            send = clicked(&queue.show(ui));
            go = clicked(
                &Button::new(label.clone())
                    .variant(if active { Variant::SECONDARY } else { Variant::PRIMARY })
                    .least_width(LeastWidth::Points(132))
                    .enabled(!queue_active && (active || ready))
                    .automation_key("export.button")
                    .show(ui),
            );
        });
    });
    if burn {
        // The same choice as Burn in the Captions section: the modes are exclusive, so the sidecar goes.
        app.ui.export.settings.burn_captions = true;
        app.ui.export.settings.caption_sidecar = None;
        ui.ctx().request_repaint();
    }
    if reveal && let Some(finished) = &app.ui.export.finished {
        request_open(ui.ctx(), OpenRequest::Reveal(finished.path.clone().into()));
    }
    if go {
        if let Some(progress) = running {
            // Cancel of an export that has finished meanwhile does nothing; it never starts another one.
            if !progress.finished.load(Relaxed) {
                progress.cancel.store(true, Relaxed);
            }
        } else {
            match app.session.execute("file.exportMedia", export_params(app)) {
                Ok(v) => {
                    app.ui.status = tlf!("Exporting {path}", path = v["path"].as_str().unwrap_or(""));
                    app.status_told.clone_from(&app.ui.status);
                    app.ui.export.started = v["job"].as_u64();
                    app.ui.export.finished = None;
                    let pixels = f64::from(resolved.width) * f64::from(resolved.height) * resolved.rate.as_f64() * (end - start).seconds();
                    app.ui.export.measured = app.ui.export.settings.has_video().then(|| (web_time::Instant::now(), pixels));
                }
                Err(e) => app.ui.status = e.to_string(),
            }
        }
    }
    if send && !locked {
        let mut p = export_params(app);
        if app.ui.export.preset != CUSTOM {
            p["preset"] = json!(app.ui.export.preset);
        }
        match app.session.execute("export.queue.add", p) {
            Ok(_) => {
                app.ui.status = tl!("Added to the export queue").into();
                // the queue shows it
                app.status_told.clone_from(&app.ui.status);
            }
            Err(e) => app.ui.status = e.to_string(),
        }
    }
}

/// The room at the start of the foot, for one of its three lines.
fn room(ui: &mut Ui) -> Rect {
    Room::new(vec2(160.0, 40.0)).sizing(Sizing::FillWidth).show(ui).rect
}

/// Two lines of text after a mark of 28 points.
fn words(brush: &Brush, rect: Rect, title: &str, detail: &str) {
    let c = brush.tokens().color;
    let x = rect.left() + 44.0;
    let wide = rect.right() - x - 12.0;
    brush.text(pos2(x, rect.center().y - 1.0), Align2::LEFT_BOTTOM, title, brush.font(TypeRole::Title, Weight::Medium), c.text.normal, wide);
    brush.text(pos2(x, rect.center().y + 3.0), Align2::LEFT_TOP, detail, brush.font(TypeRole::Caption, Weight::Regular), c.text.muted, wide);
}

/// The file the Export button makes.
fn file_line(app: &FilmcraftApp, ui: &mut Ui, q: &Sequence, length: filmcraft_time::Tick) {
    let rect = room(ui);
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let forecast = Forecast::of(app, &app.ui.export.settings, q, length);
    let mark = Rect::from_center_size(rect.left_center() + vec2(18.0, 0.0), Vec2::splat(36.0));
    brush.fill(mark, 8.0, c.surface.control);
    brush.icon(Rect::from_center_size(mark.center(), Vec2::splat(17.0)), if app.ui.export.settings.has_video() { "film" } else { "volume" }, c.text.muted);
    let size = if app.ui.export.settings.has_video() { format!("{} × {}  ·  ", forecast.width, forecast.height) } else { String::new() };
    let hdr = match app.ui.export.hdr(super::hdr_of(q)).filter(|_| app.ui.export.settings.has_video()) {
        Some(HdrSignal::Pq) => "HDR10  ·  ",
        Some(HdrSignal::Hlg) => "HDR  ·  ",
        None => "",
    };
    words(&brush, rect, &output_file_name(&app.ui.export), &format!("{size}{hdr}{}", forecast.words()));
    let estimate = tlf!("Estimated file size: {size}", size = format_bytes(forecast.bytes));
    crate::automation::access_region(ui, "export.estimate", rect, &estimate);
}

/// The running export: how far it is, and the time left.
fn running_line(app: &mut FilmcraftApp, ui: &mut Ui, progress: &filmcraft_export::Progress) {
    let rect = room(ui);
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let fraction = progress.fraction().clamp(0.0, 1.0);
    let eta = progress.eta();
    let now = app.now();
    let left = app.steady_texts.sample::<String>("export.foot", now, || eta.map(|left| tlf!("{time} left", time = about(left.as_secs_f64()))).unwrap_or_default());
    let font = brush.font(TypeRole::Title, Weight::Medium);
    let small = brush.font(TypeRole::Caption, Weight::Regular);
    let top = rect.center().y - 7.0;
    let right = rect.right() - 16.0;
    let percent = format!("{:.0} %", fraction * 100.0);
    let share = brush.text(pos2(right, top), Align2::RIGHT_CENTER, &percent, brush.font(TypeRole::Mono, Weight::Regular), c.text.normal, 60.0);
    let time = brush.text(pos2(share.left() - 14.0, top), Align2::RIGHT_CENTER, &left, small, c.text.muted, 160.0);
    let title = tlf!("Exporting {name}", name = output_file_name(&app.ui.export));
    brush.text(pos2(rect.left(), top), Align2::LEFT_CENTER, &title, font, c.text.normal, time.left() - rect.left() - 14.0);
    let track = Rect::from_min_max(pos2(rect.left(), rect.center().y + 7.0), pos2(right, rect.center().y + 12.0));
    brush.fill(track, 2.5, c.surface.control);
    let shown = glide(ui, egui::Id::unique("cutkala.export.bar"), fraction, 220.0, MotionKind::Travel);
    if shown > 0.0 {
        let fill = Rect::from_min_size(track.min, vec2((track.width() * shown).max(track.height()), track.height()));
        brush.fill(fill, 2.5, c.accent.solid);
    }
    crate::automation::access_region(ui, "export.progress", rect, &format!("{title}, {percent} {left}"));
}

/// The finished export: a mark that draws itself once, and where the file is.
fn finished_line(app: &mut FilmcraftApp, ui: &mut Ui) {
    let rect = room(ui);
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let now = ui.input(|i| i.time);
    let Some(finished) = app.ui.export.finished.as_mut() else { return };
    let since = *finished.since.get_or_insert(now);
    // half a second, once: a small spring for the disc, then the stroke
    let t = if moves(ui) { (((now - since) / 0.5) as f32).clamp(0.0, 1.0) } else { 1.0 };
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    let centre = rect.left_center() + vec2(18.0, 0.0);
    let name = std::path::Path::new(&finished.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(error) = &finished.error {
        brush.painter.circle_filled(centre, 16.0, mix(c.status.bad.bg, c.status.bad.bg, 0.0));
        brush.icon(Rect::from_center_size(centre, Vec2::splat(17.0)), "warning", c.status.bad.fg);
        words(&brush, rect, &tlf!("{name} was not exported", name), error);
        crate::automation::access_region(ui, "export.failed", rect, error);
        return;
    }
    let spring = 1.0 - (-6.0 * t).exp() * (9.0 * t).cos();
    let radius = 16.0 * if t < 1.0 { spring } else { 1.0 };
    brush.painter.circle_filled(centre, radius.max(0.0), mix(c.status.good.solid, c.status.good.solid, 0.0));
    tick(&brush, centre, ((t - 0.3) / 0.5).clamp(0.0, 1.0));
    let detail = match finished.instagram {
        Some(true) => tl!("Instagram takes it as it is"),
        Some(false) => tl!("Instagram may refuse it. See the list above."),
        None => tl!("Finished"),
    };
    let title = tlf!("{name} is ready", name);
    words(&brush, rect, &title, detail);
    crate::automation::access_region(ui, "export.finished", rect, &format!("{title}. {detail}"));
}

/// A tick round `centre`, drawn as far as `t`.
fn tick(brush: &Brush, centre: Pos2, t: f32) {
    let line = Stroke::new(2.25, crate::kit::ink(brush.tokens().color.surface.panel));
    let [a, b, d] = [vec2(-6.0, 0.5), vec2(-1.8, 4.6), vec2(6.4, -4.4)].map(|by| centre + by);
    let first = (b - a).length() / ((b - a).length() + (d - b).length());
    if t <= 0.0 {
        return;
    }
    brush.painter.line_segment([a, a + (b - a) * (t / first).min(1.0)], line);
    if t > first {
        brush.painter.line_segment([b, b + (d - b) * ((t - first) / (1.0 - first))], line);
    }
}
