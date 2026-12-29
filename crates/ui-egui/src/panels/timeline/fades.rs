//! Fade handles: a small dot in each top corner of a clip under the pointer. Dragging it into the
//! clip fades the picture or the sound in or out; dragging it back to the edge takes the fade away.
//!
//! The dots stand over the framework's Timeline, which has no such part. Automation ids:
//! `timeline.clip.<id>.fadeIn` and `timeline.clip.<id>.fadeOut`.

use craft::ui::runtime::env::Env;
use craft::ui::style::StyleCx;
use egui::{Rect, Sense, Stroke, pos2, vec2};
use filmcraft_engine::cut_transitions::{fade_of, longest_fade};
use filmcraft_project::{ClipId, TrackId, TrackKind};
use serde_json::json;

use crate::FilmcraftApp;
use crate::state::Tool;

/// The least size of a clip that shows its handles, and how far from its sides and its top a handle
/// rests: clear of the zone at each edge that trims.
const LEAST: egui::Vec2 = vec2(60.0, 22.0);
const REST: egui::Vec2 = vec2(15.0, 9.0);
const RADIUS: f32 = 4.0;

/// The handle being dragged.
pub struct FadeDrag {
    clip: ClipId,
    out: bool,
    /// The fade's length in frames when the drag began, and now.
    from: i64,
    now: i64,
    begun: bool,
    /// Escape took the fade back: the rest of the drag does nothing.
    escaped: bool,
    undo: filmcraft_engine::UndoMark,
}

/// Show the handles of the clip under the pointer (or of the one being dragged) and apply a drag.
pub(super) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    if app.ui.tool != Tool::Selection {
        app.tl.fade_drag = None;
        return;
    }
    if crate::framework::escape_pressed(ui.ctx()) || crate::framework::escape_arrived(ui.ctx()) {
        cancel(app);
    }
    if app.tl.fade_drag.as_ref().is_some_and(|d| d.escaped) {
        if ui.input(|i| i.pointer.any_down()) {
            return;
        }
        app.tl.fade_drag = None;
    }
    // another drag is on its way
    if app.tl.fade_drag.is_none() && ui.input(|i| i.pointer.any_down() && !i.pointer.any_pressed()) {
        return;
    }
    let Some(axis) = app.tl.axis else { return };
    let pointer = ui.ctx().pointer_hover_pos();
    let project = app.session.project.clone();
    let Some(seq) = app.session.state.active_sequence.and_then(|id| project.sequence(id)) else { return };
    let rate = seq.settings.frame_rate.sane();
    let frame = (axis.view.points_per_second * rate.frame_duration().seconds()) as f32;
    let shown = app.tl.rows.iter().find_map(|row| {
        let track = seq.track(TrackId(row.track.0)).filter(|t| !t.locked)?;
        let lane = Rect::from_min_max(pos2(row.lane_left, row.visible.min.y), row.visible.max);
        let it = match &app.tl.fade_drag {
            Some(drag) => track.item(drag.clip)?,
            None => track.item_at(axis.tick_at(pointer.filter(|p| lane.contains(*p))?.x, row.lane_left))?,
        };
        let (x0, x1) = (axis.x_of(it.start, row.lane_left), axis.x_of(it.end(), row.lane_left));
        let body = Rect::from_min_max(pos2(x0, row.rect.min.y), pos2(x1, row.rect.max.y));
        Some((track, it.id, body, lane))
    });
    let Some((track, clip, body, lane)) = shown.filter(|(_, _, body, _)| body.width() >= LEAST.x && body.height() >= LEAST.y) else {
        app.tl.fade_drag = None;
        return;
    };
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let sx = StyleCx::of_env(&ctx, &env);
    let tokens = &sx.tokens;
    let ours = crate::look::is_ours(ui);
    let (ink, rim) = match ours {
        true => (egui::Color32::WHITE, egui::Color32::from_black_alpha(120)),
        false => (sx.color(tokens.color.text.on_strong).egui(), sx.color(tokens.color.surface.sunken).egui()),
    };
    let mut edit = None;
    for (out, name, tip) in [
        (false, "fadeIn", if track.kind == TrackKind::Audio { tl!("Drag to fade the sound in") } else { tl!("Drag to fade the picture in") }),
        (true, "fadeOut", if track.kind == TrackKind::Audio { tl!("Drag to fade the sound out") } else { tl!("Drag to fade the picture out") }),
    ] {
        let length = fade_of(track, clip, out).map_or(0, |t| rate.frame_at(t.duration));
        let inset = (length as f32 * frame).min(body.width() - REST.x).max(REST.x);
        // a handle that fades nothing yet waits under the clip's name
        let clear = if ours && length == 0 && body.height() > 50.0 { 20.0 } else { 0.0 };
        let at = pos2(if out { body.max.x - inset } else { body.min.x + inset }, body.min.y + REST.y + clear);
        let hit = Rect::from_center_size(at, egui::Vec2::splat(RADIUS * 3.0)).intersect(lane);
        if !hit.is_positive() {
            continue;
        }
        crate::automation::access_region(ui, &format!("timeline.clip.{}.{name}", clip.0), hit, tip);
        let response = ui.interact(hit, egui::Id::unique(("timeline.fade", clip.0, out)), Sense::drag());
        let dragged = app.tl.fade_drag.as_ref().is_some_and(|d| d.clip == clip && d.out == out);
        if response.drag_started() {
            app.tl.fade_drag = Some(FadeDrag { clip, out, from: length, now: length, begun: false, escaped: false, undo: app.session.undo_mark() });
        } else if dragged && response.dragged() {
            // from where the drag began: a step shorter than a frame is not lost
            let moved = response.total_drag_delta().unwrap_or_default().x * if out { -1.0 } else { 1.0 };
            let from = app.tl.fade_drag.as_ref().map_or(0, |d| d.from);
            let longest = longest_fade(track, clip, out).map_or(0, |t| rate.frame_at(t));
            edit = Some((from + (moved / frame.max(1e-6)).round() as i64).clamp(0, longest));
        } else if dragged {
            app.tl.fade_drag = None;
        }
        let response = if dragged { response } else { response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text(tip) };
        let painter = ui.painter().with_clip_rect(lane.intersect(ui.clip_rect()));
        if length > 0 {
            let (edge, full) = if out { (body.right_bottom(), pos2(at.x, body.min.y)) } else { (body.left_bottom(), pos2(at.x, body.min.y)) };
            painter.line_segment([edge, full], Stroke::new(tokens.stroke.thin, ink));
        }
        let lit = response.hovered() || dragged;
        let radius = if ours { RADIUS - 1.0 } else { RADIUS };
        painter.circle(at, if lit { radius + 1.0 } else { radius }, ink, Stroke::new(tokens.stroke.thin, rim));
        if dragged {
            let text = tlf!("{seconds} s", seconds = format!("{:.2}", rate.tick_of(length).seconds()));
            let align = if out { egui::Align2::RIGHT_TOP } else { egui::Align2::LEFT_TOP };
            let place = at + vec2(if out { -2.0 * RADIUS } else { 2.0 * RADIUS }, -RADIUS);
            painter.text(place, align, text, egui::FontId::proportional(tokens.size.icon.sm), ink);
        }
    }
    if let (Some(frames), Some(drag)) = (edit, app.tl.fade_drag.as_mut())
        && frames != drag.now
    {
        let params = json!({"clip": clip.0, "edge": if drag.out { "out" } else { "in" }, "frames": frames, "merge": true, "begin": !drag.begun});
        (drag.now, drag.begun) = (frames, true);
        if let Err(e) = app.session.execute("clip.setFade", params) {
            app.ui.status = e.to_string();
        }
    }
}

/// Give the fade being dragged its length back.
fn cancel(app: &mut FilmcraftApp) {
    let Some(drag) = app.tl.fade_drag.as_mut().filter(|d| !d.escaped) else { return };
    drag.escaped = true;
    if drag.begun {
        let undo = drag.undo;
        app.session.revert_to(undo);
    }
}
