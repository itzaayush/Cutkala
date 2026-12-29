//! Cutkala's drawing of the Timeline over the library's: rounded clips with a clear outline, quiet track
//! headers whose rare switches come forward under the pointer, slim bars, short ruler times and the playhead.
//!
//! Everything here is paint. What a press takes, and where the control channel finds an element, stay the library's.

use std::collections::HashMap;
use std::sync::Arc;

use craft::theme::Tokens;
use craft::timeline::ui::stack::{HeaderColumns, LOCK, MUTE, OUTPUT, SOLO, SOURCE_PATCH, SYNC_LOCK, TARGET};
use craft::timeline::ui::{ClipFace, TimelineRow};
use craft::timeline::{ClipInfo, TrackId, TrackInfo, TrackKind};
use craft::ui::primitives::ContentPainterCx;
use craft::ui::runtime::env::Env;
use egui::epaint::{ColorMode, PathShape, RectShape, TextShape};
use egui::{Color32, CornerRadius, FontId, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use filmcraft_project::ClipId;
use filmcraft_time::Tick;

use crate::FilmcraftApp;
use crate::look::{self, Skin};
use crate::retouch::{self, Since};

/// The corners of a clip.
const CLIP_RADIUS: f32 = 6.0;
/// How clear a header's rare switches stay while the pointer is elsewhere.
const RARE_AT_REST: f32 = 0.32;
const HOVER_SECONDS: f32 = 0.12;

/// A clip as it was painted this pass: where its shapes stand in the paint list, and its block on screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PaintedClip {
    pub id: ClipId,
    pub fill: usize,
    pub after: usize,
    pub block: Rect,
    pub corners: CornerRadius,
    pub track: TrackId,
    pub start: Tick,
}

/// How long the clips an edit moved take to slide to their new place.
const GLIDE_SECONDS: f64 = 0.17;

/// The clips that slide after an edit made with the mouse, a ripple or a closed gap. Only their picture moves: the
/// edit is done, and a press takes them where they will stand.
#[derive(Default)]
pub(crate) struct Glide {
    project: std::sync::Weak<filmcraft_project::Project>,
    /// Where the last pass showed each clip in view.
    shown: HashMap<ClipId, (TrackId, Tick)>,
    /// How far from its place each sliding clip began, in seconds of the timeline.
    from: HashMap<ClipId, f64>,
    began: f64,
    released: f64,
}

impl Glide {
    /// The share of its way a sliding clip still has to go at `now`; 0 once it stands.
    fn left(&self, now: f64) -> f64 {
        if self.from.is_empty() { 0.0 } else { (1.0 - (now - self.began) / GLIDE_SECONDS).clamp(0.0, 1.0).powi(3) }
    }

    /// Notes this pass's clips and starts the slide of those an edit moved.
    fn note(&mut self, project: &Arc<filmcraft_project::Project>, painted: &[PaintedClip], ctx: &egui::Context, allowed: bool) {
        let (now, released, pressed, typed) = ctx.input(|i| {
            (i.time, i.pointer.any_released(), i.pointer.any_pressed(), i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })))
        });
        if released {
            self.released = now;
        }
        let edited = !self.project.ptr_eq(&Arc::downgrade(project));
        if edited {
            self.project = Arc::downgrade(project);
        }
        let left = self.left(now);
        if pressed || !allowed || (edited && (typed || now - self.released > 0.3)) {
            self.from.clear();
        } else if edited {
            let from = painted.iter().filter_map(|clip| {
                let (_, was) = self.shown.get(&clip.id).filter(|(track, _)| *track == clip.track)?;
                let off = (*was - clip.start).seconds() + self.from.get(&clip.id).map_or(0.0, |off| off * left);
                (off.abs() > 1e-4).then_some((clip.id, off))
            });
            self.from = from.collect();
            self.began = now;
        } else if left <= 0.0 {
            self.from.clear();
        }
        self.shown.clear();
        self.shown.extend(painted.iter().map(|clip| (clip.id, (clip.track, clip.start))));
        if !self.from.is_empty() {
            ctx.request_repaint();
        }
    }
}

/// Moves the shapes of the sliding clips back along their way.
fn glide(app: &FilmcraftApp, ui: &Ui) {
    let ctx = ui.ctx();
    let painted = app.tl.painted.borrow();
    let mut glide = app.tl.glide.borrow_mut();
    let still = Env::of(ui).motion.mode != craft::behavior::MotionMode::Full;
    glide.note(&app.session.project, &painted, ctx, !still && !app.playback.playing && !app.tl.preview.is_running());
    let left = glide.left(ctx.input(|i| i.time));
    if left <= 0.0 {
        return;
    }
    for (at, clip) in painted.iter().enumerate() {
        let Some(off) = glide.from.get(&clip.id) else { continue };
        let dx = (off * left * app.ui.timeline.time.points_per_second) as f32;
        let end = painted.get(at + 1).map_or(clip.after + 6, |next| next.fill);
        let mut lane = None;
        retouch::change_range(ctx, ui.layer_id(), clip.fill..end, |clipped| {
            // the content is cut to the clip's place: on its way it is cut to the lane, as its fill is
            clipped.clip_rect = *lane.get_or_insert(clipped.clip_rect);
            clipped.shape.transform(egui::emath::TSTransform::from_translation(vec2(dx, 0.0)));
        });
    }
}

/// Rounds the fill the lane has just painted for a clip, and returns the clip's block with its corners: the ends that
/// lie outside the lane stay square.
pub(super) fn round_fill(cx: &ContentPainterCx<'_>, face: &ClipFace, visible: Rect) -> Option<(usize, Rect, CornerRadius)> {
    if cx.style_cx().env::<Skin>() != Skin::Cutkala {
        return None;
    }
    let whole = face.name_band.union(face.picture);
    let mut block = visible.shrink2(vec2(0.0, 1.0));
    // a hair of the lane between two clips that touch
    if whole.right() <= visible.right() + 0.5 && block.width() > 3.0 {
        block.max.x -= 1.0;
    }
    let r = CLIP_RADIUS.min(block.width() / 2.0).min(block.height() / 2.0).max(0.0) as u8;
    let (starts, ends) = (whole.left() >= visible.left() - 0.5, whole.right() <= visible.right() + 0.5);
    let (w, e) = (if starts { r } else { 0 }, if ends { r } else { 0 });
    let corners = CornerRadius { nw: w, ne: e, sw: w, se: e };
    let layer = cx.painter.layer_id();
    let fill = retouch::next(cx.painter.ctx(), layer).checked_sub(1)?;
    let mut found = false;
    retouch::change_range(cx.painter.ctx(), layer, fill..fill + 1, |clipped| {
        if let Shape::Rect(shape) = &mut clipped.shape
            && shape.rect.contains_rect(block)
        {
            (shape.rect, shape.corner_radius) = (block, corners);
            found = true;
        }
    });
    found.then_some((fill, block, corners))
}

/// The switches of one kind of track in the order its header shows them, each with its place from the header's start.
type Cells = Vec<(Cell, egui::Rangef)>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cell {
    Patch,
    Target,
    /// Mute and Solo.
    Letter,
    /// The output eye.
    Eye,
    /// Lock, sync lock, keyframes, voice-over.
    Rare,
}

/// What the headers show: the cells of each kind of track, and which switches of each track stand out.
pub(super) struct Heads {
    video: Cells,
    audio: Cells,
    tracks: Vec<Head>,
}

struct Head {
    id: TrackId,
    targeted: bool,
    patched: bool,
    /// The rare switches that are not in their usual state, by the start of their cell.
    lit: Vec<f32>,
    eye_off: bool,
}

impl Heads {
    pub(super) fn of(ui: &Ui, tracks: &[TrackInfo<'_>]) -> Heads {
        let columns = HeaderColumns::measure(ui, tracks, None, 0.0);
        let cells = |kind: TrackKind| -> (Cells, Vec<(Option<craft::behavior::columns::ColumnKey>, usize, f32)>) {
            let own: Vec<TrackInfo<'_>> = tracks.iter().filter(|t| t.kind == kind).cloned().collect();
            let columns = columns.for_tracks(&own);
            let mut x = columns.strip();
            let (mut cells, mut places) = (Vec::new(), Vec::new());
            for key in &columns.switches {
                let width = columns.switch_width(key);
                let cell = match key {
                    key if *key == SOURCE_PATCH => Cell::Patch,
                    key if *key == TARGET => Cell::Target,
                    key if *key == MUTE || *key == SOLO => Cell::Letter,
                    key if *key == OUTPUT => Cell::Eye,
                    _ => Cell::Rare,
                };
                cells.push((cell, egui::Rangef::new(x, x + width)));
                places.push((Some(key.clone()), 0, x));
                x += width;
            }
            for at in 0..columns.actions.len() {
                cells.push((Cell::Rare, egui::Rangef::new(x, x + columns.action_width())));
                places.push((None, at, x));
                x += columns.action_width();
            }
            (cells, places)
        };
        let (video, video_places) = cells(TrackKind::Video);
        let (audio, audio_places) = cells(TrackKind::Audio);
        let heads = tracks
            .iter()
            .map(|track| {
                let places = if track.kind == TrackKind::Audio { &audio_places } else { &video_places };
                let lit = places
                    .iter()
                    .filter(|(key, at, _)| match key {
                        Some(key) if *key == LOCK => track.locked == Some(true),
                        Some(key) if *key == SYNC_LOCK => track.sync_lock == Some(false),
                        Some(_) => false,
                        None => track.actions.get(*at).is_some_and(|action| action.on == Some(true)),
                    })
                    .map(|(_, _, x)| *x)
                    .collect();
                Head {
                    id: track.id,
                    targeted: track.targeted == Some(true),
                    patched: track.source_patch.is_some_and(|patch| patch.on),
                    lit,
                    eye_off: track.enabled == Some(false),
                }
            })
            .collect();
        Heads { video, audio, tracks: heads }
    }
}

/// The colours the finishing touches use.
struct Inks {
    playhead: Color32,
    tile: Color32,
    target_tile: Color32,
    target: Color32,
    faint: Color32,
    muted: Color32,
    edge: Color32,
    outline: Color32,
    /// Under a clip's volume line.
    shadow: Color32,
}

impl Inks {
    fn of(tokens: &Tokens, dark: bool) -> Inks {
        let c = &tokens.color;
        Inks {
            playhead: look::color(c.line.focus),
            tile: look::color(c.accent.strong),
            target_tile: look::color(c.surface.control),
            target: look::color(c.accent.text),
            faint: look::color(c.text.faint),
            muted: look::color(c.text.muted),
            edge: look::color(c.line.control_edge),
            shadow: look::color(c.surface.canvas),
            outline: if dark { Color32::WHITE } else { look::color(c.text.normal) },
        }
    }
}

/// One row's header while its shapes are gone through.
struct Header<'a> {
    rect: Rect,
    cells: &'a Cells,
    head: &'a Head,
    hover: f32,
}

impl Header<'_> {
    /// Quietens a shape of the header by the cell it stands in.
    fn quieten(&self, shape: &mut Shape, bounds: Rect, inks: &Inks) {
        let x = bounds.center().x - self.rect.left();
        let Some((cell, range)) = self.cells.iter().find(|(_, range)| range.contains(x)) else { return };
        if bounds.width() > range.span() + 2.0 || bounds.height() > self.rect.height().max(range.span()) + 2.0 {
            return;
        }
        match cell {
            Cell::Target => match shape {
                Shape::Rect(RectShape { rect, corner_radius, fill, stroke, .. }) => {
                    *stroke = Stroke::NONE;
                    if *fill == inks.tile {
                        *fill = inks.target_tile;
                    }
                    *corner_radius = CornerRadius::same(6);
                    *rect = rect.shrink2(vec2(1.0, 2.0));
                }
                Shape::Text(text) => text.override_text_color = Some(if self.head.targeted { inks.target } else { inks.faint }),
                _ => {}
            },
            Cell::Patch => match shape {
                Shape::Rect(RectShape { rect, corner_radius, fill, stroke, .. }) => {
                    *stroke = if self.head.patched { Stroke::new(1.0, inks.edge) } else { Stroke::NONE };
                    *fill = Color32::TRANSPARENT;
                    *corner_radius = CornerRadius::same(5);
                    *rect = Rect::from_center_size(rect.center(), vec2(rect.width() - 8.0, rect.height().min(20.0)));
                }
                Shape::Text(text) => text.override_text_color = Some(inks.muted),
                _ => {}
            },
            Cell::Letter => {}
            Cell::Eye if self.head.eye_off => {}
            Cell::Eye => retouch::fade(shape, 0.7 + 0.3 * self.hover),
            Cell::Rare if self.head.lit.contains(&range.min) => {}
            Cell::Rare => retouch::fade(shape, RARE_AT_REST + (1.0 - RARE_AT_REST) * self.hover),
        }
    }
}

/// A time of the ruler without what says nothing: `00:00:05:00` reads 0:05.
fn short_time(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split([':', ';']).collect();
    let [h, m, s, f] = parts.as_slice() else { return None };
    if !parts.iter().all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let (hours, minutes): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    let mut out = if hours > 0 { format!("{hours}:{m}:{s}") } else { format!("{minutes}:{s}") };
    if *f != "00" {
        out.push(if text.contains(';') { ';' } else { ':' });
        out.push_str(f);
    }
    Some(out)
}

/// Goes over the shapes the Timeline painted into `rect` since `since`. Runs inside the Timeline's theme scope.
pub(super) fn apply(app: &FilmcraftApp, ui: &Ui, rect: Rect, since: Since, heads: &Heads, rows: &[TimelineRow], head_bottom: f32) {
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let tokens = env.tokens.tokens();
    let inks = Inks::of(tokens, ui.visuals().dark_mode);
    let Some(lane_left) = rows.first().map(|row| row.lane_left) else { return };
    let pointer = ctx.pointer_hover_pos().filter(|_| ui.rect_contains_pointer(rect));
    let pressed = ctx.input(|i| i.pointer.any_down());
    let headers: Vec<Header<'_>> = rows
        .iter()
        .filter_map(|row| {
            let head = heads.tracks.iter().find(|head| head.id == row.track)?;
            let mut area = row.visible;
            area.max.x = area.max.x.min(lane_left);
            let over = pointer.is_some_and(|p| area.contains(p));
            let hover = ctx.animate_bool_with_time(egui::Id::unique("timeline header").with(row.track.0), over, HOVER_SECONDS);
            let cells = if row.kind == TrackKind::Audio { &heads.audio } else { &heads.video };
            Some(Header { rect: Rect::from_x_y_ranges(rect.left()..=lane_left, row.visible.y_range()), cells, head, hover })
        })
        .collect();

    let bar = (tokens.size.icon.sm + tokens.size.icon.md) / 2.0;
    let upright = Rect::from_min_max(pos2(rect.right() - bar, head_bottom), pos2(rect.right(), rect.bottom() - bar));
    let level = Rect::from_min_max(pos2(lane_left, rect.bottom() - bar), rect.max);
    let thick = |name: &str, area: Rect| {
        let near = pointer.is_some_and(|p| area.contains(p)) || (pressed && ctx.pointer_interact_pos().is_some_and(|p| area.contains(p)));
        5.0 + 3.0 * ctx.animate_bool_with_time(egui::Id::unique(("timeline bar", name)), near, HOVER_SECONDS)
    };
    let (upright_thick, level_thick) = (thick("upright", upright), thick("level", level));
    let mut times: Vec<(egui::Pos2, String, FontId, Color32)> = Vec::new();
    let mut tip = None;
    since.each(&ctx, |clip, shape| {
        if let Some((points, color)) = retouch::line_of(shape) {
            let (a, b) = (points[0], points[1]);
            if color == inks.playhead && a.x == b.x && (b.y - a.y).abs() > 20.0 {
                // the line begins at the head's point, over the ruler's foot
                let y = egui::Rangef::new(tip.unwrap_or(a.y.min(b.y)) - 1.0, a.y.max(b.y));
                *shape = Shape::Vec(vec![
                    retouch::glow(a.x, y, 5.0, inks.playhead.gamma_multiply(0.22)),
                    Shape::line_segment([pos2(a.x, y.min), pos2(a.x, y.max)], Stroke::new(1.5, inks.playhead)),
                ]);
            } else if color == Color32::WHITE && a.y == b.y && a.x >= lane_left {
                // a clip's volume line stands back behind its waveform
                *shape = Shape::line_segment([a, b - vec2(2.0, 0.0)], Stroke::new(1.0, Color32::from_white_alpha(120)));
            } else if color == inks.shadow && a.y == b.y && a.x >= lane_left {
                *shape = Shape::Noop;
            }
            return;
        }
        if let Some(at) = retouch::head_tip(shape, inks.playhead).filter(|at| at.y < head_bottom + 8.0 && at.x >= lane_left - 1.0) {
            tip = Some(at.y);
            *shape = retouch::handle(at, 13.0, 16.0, inks.playhead);
            return;
        }
        match shape {
            Shape::Path(PathShape { points, closed: false, stroke, .. }) if points.len() == 4 && stroke.width >= 2.0 => {
                let (a, b, c, d) = (points[0], points[1], points[2], points[3]);
                if let ColorMode::Solid(color) = stroke.color
                    && b.x == c.x
                    && a.x == d.x
                    && a.y == b.y
                    && b.x >= lane_left
                {
                    *shape = grip(b.x, (a.x - b.x).signum(), egui::Rangef::new(b.y, c.y), color, &inks);
                    return;
                }
            }
            Shape::Text(TextShape { pos, galley, .. }) if pos.y < head_bottom && clip.right() > lane_left => {
                let size = galley.size();
                let centre = pos2(pos.x + size.x / 2.0, pos.y + size.y / 2.0);
                if centre.x >= lane_left - 1.0
                    && let Some(text) = short_time(galley.text())
                {
                    let font = galley.job.sections.first().map_or(FontId::proportional(10.5), |s| s.format.font_id.clone());
                    times.push((centre, text, font, inks.faint));
                    *shape = Shape::Noop;
                    return;
                }
            }
            _ => {}
        }
        retouch::slim_bar(shape, upright, upright_thick);
        retouch::slim_bar(shape, level, level_thick);
        if clip.left() > lane_left {
            return;
        }
        let bounds = match &*shape {
            Shape::Rect(shape) => shape.rect,
            Shape::Text(text) => Rect::from_min_size(text.pos, text.galley.size()),
            Shape::Noop => return,
            shape => shape.visual_bounding_rect(),
        };
        if bounds.is_positive()
            && bounds.right() <= lane_left
            && let Some(header) = headers.iter().find(|h| h.rect.y_range().contains(bounds.center().y))
        {
            header.quieten(shape, bounds, &inks);
        }
    });

    let painter = ui.painter().with_clip_rect(Rect::from_min_max(pos2(lane_left, rect.top()), pos2(rect.right(), head_bottom)).intersect(ui.clip_rect()));
    for (centre, text, font, color) in times {
        let galley = painter.layout_no_wrap(text, FontId::new((font.size - 1.0).max(9.0), font.family), color);
        let left = (centre.x - galley.size().x / 2.0).max(lane_left + 4.0);
        painter.galley(pos2(left, centre.y - galley.size().y / 2.0), galley, color);
    }
    outlines(app, ui, &inks);
    glide(app, ui);
}

/// The mark of an edge a press would trim, or of a picked edit point: a rounded grip just inside the clip.
fn grip(x: f32, inward: f32, y: egui::Rangef, color: Color32, inks: &Inks) -> Shape {
    // a ripple's bracket is the red one: later clips move along, so its grip carries an arrow
    let ripple = u32::from(color.r()) > u32::from(color.g()) * 3 / 2;
    let alpha = f32::from(color.a()) / 255.0;
    let ink = if alpha < 0.95 { Color32::WHITE } else { inks.playhead };
    let half = (y.span() / 2.0 - 2.0).clamp(4.0, 13.0);
    let at = x + inward * 4.0;
    let bar = Rect::from_center_size(pos2(at, y.center()), vec2(3.0, half * 2.0));
    let mut shapes = vec![
        Shape::rect_filled(bar.expand(1.0), 2.5, Color32::from_black_alpha(110)),
        Shape::rect_filled(bar, 1.5, ink),
    ];
    if ripple {
        let tip = pos2(at + inward * 9.0, y.center());
        shapes.push(Shape::convex_polygon(vec![tip, tip - vec2(inward * 4.5, 4.0), tip - vec2(inward * 4.5, -4.0)], ink, Stroke::NONE));
    }
    Shape::Vec(shapes)
}

/// The outlines of the selected clips on their rounded blocks. The lane's line at a clip's start goes: the gap parts them.
fn outlines(app: &FilmcraftApp, ui: &Ui, inks: &Inks) {
    let painted = app.tl.painted.borrow();
    let layer = ui.layer_id();
    for (at, clip) in painted.iter().enumerate() {
        let end = painted.get(at + 1).map_or(clip.after + 6, |next| next.fill);
        retouch::change_range(ui.ctx(), layer, clip.after..end, |clipped| {
            if let Some((points, _)) = retouch::line_of(&clipped.shape) {
                let edge = |p: egui::Pos2| (p.x - clip.block.left()).abs() < 1.0;
                if edge(points[0]) && edge(points[1]) && (points[1].y - points[0].y).abs() >= clip.block.height() - 1.0 {
                    clipped.shape = Shape::Noop;
                }
                return;
            }
            if let Shape::Rect(shape) = &mut clipped.shape
                && !shape.stroke.is_empty()
                && shape.fill == Color32::TRANSPARENT
                && shape.rect.expand(1.5).contains_rect(clip.block)
            {
                shape.rect = clip.block;
                shape.corner_radius = clip.corners;
                shape.stroke = Stroke::new(2.0, inks.outline);
                shape.stroke_kind = StrokeKind::Inside;
                // a dark outline is lost on a dark clip: a light hair inside it keeps it clear
                if inks.outline != Color32::WHITE {
                    let hair = Shape::rect_stroke(clip.block.shrink(2.0), clip.corners - 2, Stroke::new(1.0, Color32::from_white_alpha(170)), StrokeKind::Inside);
                    clipped.shape = Shape::Vec(vec![shape.clone().into(), hair]);
                }
            }
        });
    }
}

/// Notes a clip's shapes once its content is painted.
pub(super) fn note(app: &FilmcraftApp, cx: &ContentPainterCx<'_>, info: &ClipInfo<'_>, (fill, block, corners): (usize, Rect, CornerRadius)) {
    let after = retouch::next(cx.painter.ctx(), cx.painter.layer_id());
    app.tl.painted.borrow_mut().push(PaintedClip { id: ClipId(info.id.0), fill, after, block, corners, track: info.track, start: info.range.start });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clip whose neighbour's gap was closed with the mouse slides from where it was shown, and stands after a while;
    /// the same edit from the keyboard moves it at once.
    #[test]
    fn clips_slide_only_after_an_edit_made_with_the_mouse() {
        let second = |s: i64| Tick(s * filmcraft_time::TICKS_PER_SECOND);
        let clip = |start| PaintedClip {
            id: ClipId(1),
            fill: 0,
            after: 1,
            block: Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0)),
            corners: CornerRadius::ZERO,
            track: TrackId(1),
            start,
        };
        let pass = |ctx: &egui::Context, glide: &mut Glide, project: &Arc<filmcraft_project::Project>, start, time, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| glide.note(project, &[clip(start)], ui.ctx(), true));
            out.textures_delta.clear();
            glide.left(time) * glide.from.get(&ClipId(1)).copied().unwrap_or(0.0)
        };
        let button = |pressed| egui::Event::PointerButton { pos: pos2(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let key = egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let (before, after, undone) = (Arc::default(), Arc::default(), Arc::default());
        let ctx = egui::Context::default();
        let mut glide = Glide::default();
        assert_eq!(pass(&ctx, &mut glide, &before, second(5), 1.0, vec![button(true)]), 0.0);
        assert_eq!(pass(&ctx, &mut glide, &before, second(5), 1.05, vec![button(false)]), 0.0);
        let begins = pass(&ctx, &mut glide, &after, second(3), 1.1, vec![]);
        assert!((begins - 2.0).abs() < 1e-6, "from two seconds later: {begins}");
        let halfway = pass(&ctx, &mut glide, &after, second(3), 1.1 + GLIDE_SECONDS / 2.0, vec![]);
        assert!(halfway > 0.0 && halfway < 1.0, "{halfway}");
        assert_eq!(pass(&ctx, &mut glide, &after, second(3), 1.101 + GLIDE_SECONDS, vec![]), 0.0);
        assert_eq!(pass(&ctx, &mut glide, &undone, second(5), 1.4, vec![key]), 0.0, "a key moves it at once");
    }

    #[test]
    fn ruler_times_drop_what_says_nothing() {
        assert_eq!(short_time("00:00:05:00").as_deref(), Some("0:05"));
        assert_eq!(short_time("00:01:05:12").as_deref(), Some("1:05:12"));
        assert_eq!(short_time("01:01:05;00").as_deref(), Some("1:01:05"));
        assert_eq!(short_time("00:00:05;02").as_deref(), Some("0:05;02"));
        assert_eq!(short_time("+00:00:01:00"), None);
        assert_eq!(short_time("Holiday"), None);
    }
}
