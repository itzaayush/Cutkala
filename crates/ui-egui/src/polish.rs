//! The last touch over every window, right before it is painted: what the component library draws in one step fades
//! and glides here, whichever panel it is in.
//!
//! - A surface under the pointer fades to its hover, pressed and resting colour.
//! - A slider's thumb grows a little, inside a soft halo, as the pointer comes to it.
//! - Menus and popups grow out of where they were opened, dialogs rise into place.
//! - A line that does not fit fades away before the edge instead of being cut through a letter.
//! - Check boxes are rounded squares, and what opens has a fine chevron in place of a filled triangle.
//!
//! Only paint changes: what a press takes was settled when the parts were shown. A window at rest asks for no frame.

use std::collections::HashMap;

use craft::behavior::{MotionKind, Playback};
use craft::ui::runtime::env::Env;
use craft::ui::style::StyleCx;
use egui::epaint::RectShape;
use egui::layers::ShapeIdx;
use egui::{Color32, CornerRadius, LayerId, Order, Pos2, Rect, Shape, Stroke, StrokeKind, ViewportId, emath::TSTransform, vec2};

const HOVER_IN: f32 = 90.0;
const HOVER_OUT: f32 = 130.0;
const THUMB: f32 = 120.0;
const POPUP: f32 = 140.0;
const DIALOG: f32 = 200.0;
/// A layer at least this wide is a dialog, a narrower one a menu or popup.
const DIALOG_WIDTH: f32 = 400.0;

/// What the pass needs to know the library's parts by.
#[derive(Clone, Copy)]
struct Marks {
    hover: [Color32; 2],
    rows: [Color32; 4],
    knob: Color32,
    knob_side: f32,
    box_side: f32,
    box_radius: CornerRadius,
    /// The colours of the keys in the Keyboard Shortcuts, the surface they go over into, and their words.
    keys: Option<([Color32; 5], Color32, Color32)>,
    /// The ring round the row that holds the keyboard, or that is the current one.
    focus: Color32,
    ink: [Color32; 3],
    moves: bool,
    fades: bool,
}

fn marks_id() -> egui::Id {
    egui::Id::unique("cutkala.polish")
}

fn keys_id() -> egui::Id {
    egui::Id::unique("cutkala.polish.keys")
}

/// Whether the keyboard of the Keyboard Shortcuts shows: a hundred keys in full colour would shout.
pub(crate) fn keyboard_shown(ctx: &egui::Context, shown: bool) {
    ctx.data_mut(|d| d.insert_temp(keys_id(), shown));
}

/// Notes the looks of the window `ui` belongs to and makes sure the pass runs in it.
pub(crate) fn begin(ui: &egui::Ui) {
    let ctx = ui.ctx();
    let marks = crate::look::is_ours(ui).then(|| {
        let env = Env::of(ui);
        let c = &env.tokens.tokens().color;
        let cx = StyleCx::of_env(ctx, &env);
        let color = crate::look::color;
        Marks {
            hover: [color(c.state.hover), color(c.state.selected_hover)],
            rows: [color(c.state.hover), color(c.state.selected_hover), color(c.state.selected), color(c.state.pressed)],
            knob: color(c.surface.knob),
            knob_side: cx.glyph(),
            box_side: cx.control().icon,
            box_radius: CornerRadius::from(env.tokens.tokens().shape.radius.control),
            keys: ctx.data(|d| d.get_temp::<bool>(keys_id())).unwrap_or(false).then(|| {
                let s = &c.status;
                ([c.accent.solid, c.accent.strong, s.warn.solid, s.bad.solid, s.info.solid].map(color), color(c.surface.raised), color(c.text.normal))
            }),
            focus: color(c.accent.solid),
            ink: [color(c.text.normal), color(c.text.muted), color(c.text.faint)],
            moves: env.motion.mode.playback(MotionKind::Travel) == Playback::Run,
            fades: env.motion.mode.playback(MotionKind::Fade) == Playback::Run,
        }
    });
    ctx.data_mut(|d| d.insert_temp(marks_id(), marks));
    if ctx.plugin_opt::<Polish>().is_none() {
        ctx.add_plugin(Polish::default());
    }
}

/// A surface that is under the pointer, was a moment ago, or is near it.
struct Patch {
    layer: LayerId,
    rect: Rect,
    radius: CornerRadius,
    clip: Rect,
    from: Color32,
    to: Color32,
    since: f64,
    millis: f32,
    /// The pass it was last painted in by the library.
    seen: u64,
    /// The library stopped painting it: it fades away over its place.
    leaving: bool,
}

impl Patch {
    fn progress(&self, now: f64) -> f32 {
        let t = ((now - self.since) * 1000.0) as f32 / self.millis;
        1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(2)
    }
    fn color(&self, now: f64) -> Color32 {
        let t = self.progress(now);
        if t >= 1.0 { self.to } else { self.from.lerp_to_gamma(self.to, t) }
    }
}

/// The thumb the pointer is at, or was.
struct Thumb {
    layer: LayerId,
    at: Pos2,
    size: f32,
    near: bool,
    seen: u64,
}

#[derive(Default)]
struct Kept {
    patches: Vec<Patch>,
    thumbs: Vec<Thumb>,
    /// When each layer above the panels appeared.
    layers: HashMap<LayerId, f64>,
    pointer: Option<Pos2>,
    last: f64,
    pass: u64,
}

#[derive(Default)]
struct Polish {
    windows: HashMap<ViewportId, Kept>,
}

impl egui::Plugin for Polish {
    fn debug_name(&self) -> &'static str {
        "cutkala.polish"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(marks) = ctx.data(|d| d.get_temp::<Option<Marks>>(marks_id())).flatten() else { return };
        self.windows.entry(ctx.viewport_id()).or_default().run(&ctx, &marks);
    }
}

/// What `shape`, or a shape inside it, becomes; `None` leaves it.
fn visit(clip: Rect, shape: &mut Shape, change: &mut dyn FnMut(Rect, &Shape) -> Option<Shape>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|shape| visit(clip, shape, change)),
        // shared between passes: copied only when something in it changes
        Shape::PaintChunk(shapes) => {
            let mut changed = Vec::new();
            for (at, clipped) in shapes.iter().enumerate() {
                if matches!(clipped.shape, Shape::Vec(_) | Shape::PaintChunk(_)) {
                    let mut copy = clipped.shape.clone();
                    let mut touched = false;
                    visit(clipped.clip_rect, &mut copy, &mut |clip, shape| change(clip, shape).inspect(|_| touched = true));
                    if touched {
                        changed.push((at, copy));
                    }
                } else if let Some(new) = change(clipped.clip_rect, &clipped.shape) {
                    changed.push((at, new));
                }
            }
            if !changed.is_empty() {
                let shapes = std::sync::Arc::make_mut(shapes);
                for (at, new) in changed {
                    shapes[at].shape = new;
                }
            }
        }
        shape => {
            if let Some(new) = change(clip, shape) {
                *shape = new;
            }
        }
    }
}

fn close(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < 0.6 && (a.max - b.max).abs().max_elem() < 0.6
}

/// The chevron in the place of a small filled triangle.
fn chevron(mesh: &egui::Mesh, inks: &[Color32]) -> Option<Shape> {
    if mesh.vertices.len() != 6 || mesh.indices.len() != 21 || mesh.texture_id != egui::TextureId::default() {
        return None;
    }
    let corner = |at: usize| mesh.vertices[at * 2].pos.lerp(mesh.vertices[at * 2 + 1].pos, 0.5);
    fine([corner(0), corner(1), corner(2)], mesh.vertices[0].color, inks)
}

/// The chevron in the place of the triangle of `corners`.
fn fine(corners: [Pos2; 3], ink: Color32, inks: &[Color32]) -> Option<Shape> {
    let corner = |at: usize| corners[at];
    // the tip is where the two equal sides meet, whichever corner comes first
    let uneven = |at: usize| (corner(at).distance(corner((at + 1) % 3)) - corner(at).distance(corner((at + 2) % 3))).abs();
    let at = [1, 0, 2].into_iter().find(|at| uneven(*at) <= 0.8)?;
    let [a, tip, b] = [corner((at + 2) % 3), corner(at), corner((at + 1) % 3)];
    let base = a.distance(b);
    if !(4.0..=11.0).contains(&base) || !inks.iter().any(|i| i.to_opaque() == ink.to_opaque()) {
        return None;
    }
    // the points of a fine line, a little flatter than the triangle and centred in its place
    let (foot, reach) = (a.lerp(b, 0.5), tip - a.lerp(b, 0.5));
    let half = (b - a) * 0.5;
    let depth = reach * (half.length() / reach.length().max(0.1)).min(1.0) * 0.95;
    let back = foot + (reach - depth) * 0.5;
    Some(Shape::line(vec![back - half, back + depth, back + half], Stroke::new(1.5, ink)))
}

/// How far before its edge a cut word fades away.
const CUT: f32 = 20.0;

/// `text`, a line that runs on past `clip`, fading away before the edge instead of being cut through a letter.
fn faded_end(text: &egui::epaint::TextShape, clip: Rect) -> Option<Shape> {
    let mut place = Rect::from_min_size(text.pos, text.galley.size());
    // letters left out without a sign: a crowded panel tab
    let mut clip = clip;
    if text.galley.elided && text.galley.job.wrap.overflow_character.is_none() {
        clip.max.x = clip.right().min(place.right());
        place.max.x = clip.right() + 2.0;
    }
    if place.right() < clip.right() + 1.0 || place.left() + CUT * 1.5 > clip.right() || clip.height() > 64.0 || text.galley.rows.len() != 1 || text.angle != 0.0 {
        return None;
    }
    let mut text = text.clone();
    let own = text.override_text_color.take();
    let edge = clip.right() - text.pos.x;
    let galley = std::sync::Arc::make_mut(&mut text.galley);
    for placed in &mut galley.rows {
        let left = placed.pos.x;
        for vertex in &mut std::sync::Arc::make_mut(&mut placed.row).visuals.mesh.vertices {
            let ink = own.unwrap_or(if vertex.color == Color32::PLACEHOLDER { text.fallback_color } else { vertex.color });
            vertex.color = ink.gamma_multiply(((edge - left - vertex.pos.x) / CUT).clamp(0.0, 1.0));
        }
    }
    Some(Shape::Text(text))
}

impl Kept {
    fn run(&mut self, ctx: &egui::Context, marks: &Marks) {
        let (now, pointer, pressed) = ctx.input(|i| (i.time, i.pointer.hover_pos(), i.pointer.any_down()));
        let step = ((now - self.last).max(0.0) * 1000.0) as f32;
        self.last = now;
        self.pass += 1;
        let pass = self.pass;
        let moved = pointer != self.pointer;
        self.pointer = pointer;
        let mut busy = false;

        let mut layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
        if !layers.contains(&LayerId::background()) {
            layers.insert(0, LayerId::background());
        }
        let rects: HashMap<LayerId, Rect> = ctx.memory(|m| layers.iter().filter_map(|l| Some((*l, m.area_rect(l.id)?))).collect());
        let under = pointer.and_then(|p| ctx.layer_id_at(p));
        let mut present = Vec::new();

        let mut keys: Vec<Rect> = Vec::new();
        let (patches, thumbs) = (&mut self.patches, &mut self.thumbs);
        ctx.graphics_mut(|g| {
            for &layer in &layers {
                let Some(list) = g.get_mut(layer).filter(|list| !list.is_empty()) else { continue };
                present.push(layer);
                let here = pointer.filter(|_| under == Some(layer) || (under.is_none() && layer == LayerId::background()));
                let mut change = |clip: Rect, shape: &Shape| -> Option<Shape> {
                    match shape {
                        Shape::Mesh(mesh) => chevron(mesh, &marks.ink),
                        Shape::Path(path) if path.closed && path.stroke.is_empty() => {
                            let corners = <[Pos2; 3]>::try_from(path.points.as_slice()).ok()?;
                            fine(corners, path.fill, &marks.ink)
                        }
                        Shape::Text(text) if !keys.is_empty() && layer.order != Order::Background => {
                            let at = text.visual_bounding_rect().center();
                            let (_, _, words) = marks.keys.filter(|_| keys.iter().any(|key| key.contains(at)))?;
                            let mut text = text.clone();
                            text.override_text_color = Some(words);
                            Some(Shape::Text(text))
                        }
                        Shape::Text(text) => faded_end(text, clip),
                        Shape::Rect(key)
                            if marks.keys.is_some_and(|(colors, ..)| colors.contains(&key.fill))
                                && layer.order != Order::Background
                                && ((40.0..=70.0).contains(&key.rect.height()) || (16.0..=26.0).contains(&key.rect.height())) =>
                        {
                            let (_, plain, _) = marks.keys?;
                            keys.push(key.rect);
                            let mut quiet = key.clone();
                            quiet.fill = plain.lerp_to_gamma(key.fill, 0.24);
                            quiet.corner_radius = CornerRadius::same(5);
                            Some(Shape::Rect(quiet))
                        }
                        Shape::Rect(RectShape { rect, corner_radius, fill, stroke, brush: None, blur_width, .. }) if *blur_width == 0.0 && rect.is_positive() => {
                            let size = rect.size();
                            let square = (size.x - size.y).abs() < 0.6;
                            if square && *fill == marks.knob && (size.x - marks.knob_side).abs() < 1.0 {
                                let pos = rect.center();
                                let at = thumbs.iter().position(|t| t.layer == layer && (t.at.y - pos.y).abs() < 2.0 && (t.near && pressed || t.at.distance(pos) < 2.0));
                                let near = marks.fades && here.is_some_and(|p| clip.contains(p) && (p - pos).abs().max_elem() <= 13.0) || at.is_some_and(|at| thumbs[at].near && pressed);
                                let at = match at {
                                    Some(at) => at,
                                    None if near => {
                                        thumbs.push(Thumb { layer, at: pos, size: 0.0, near, seen: pass });
                                        thumbs.len() - 1
                                    }
                                    None => return None,
                                };
                                let t = &mut thumbs[at];
                                (t.at, t.near, t.seen) = (pos, near, pass);
                                let target = if near { 1.0 } else { 0.0 };
                                let by = step.min(32.0) / THUMB;
                                t.size = if t.size < target { (t.size + by).min(target) } else { (t.size - by).max(target) };
                                busy |= t.size != target;
                                let grown = 1.0 - (1.0 - t.size).powi(2);
                                let mut knob = shape.clone();
                                let scale = 1.0 + 0.18 * grown;
                                knob.transform(TSTransform::new(pos.to_vec2() * (1.0 - scale), scale));
                                let halo = Shape::circle_filled(pos, size.x * (0.5 + 0.42 * grown), marks.ink[0].gamma_multiply(0.14 * grown));
                                return Some(Shape::Vec(vec![halo, knob]));
                            }
                            let mut new = None;
                            if square && (12.0..=marks.box_side + 0.6).contains(&size.x) && *corner_radius == marks.box_radius && (fill.a() > 0 || stroke.width > 0.0) {
                                let mut rounded = shape.clone();
                                if let Shape::Rect(r) = &mut rounded {
                                    r.corner_radius = CornerRadius::from(size.x * 0.28);
                                    // an open box is a quiet well, its edge as fine as a field's
                                    r.stroke.width = stroke.width.min(1.0);
                                    r.stroke_kind = StrokeKind::Inside;
                                }
                                new = Some(rounded);
                            }
                            // a chosen or lit row of a list or menu has the soft corners of a button
                            if *corner_radius == CornerRadius::ZERO && (20.0..=96.0).contains(&size.y) && size.x > 56.0 && (marks.rows.contains(fill) || fill.a() == 0 && stroke.width > 0.0 && stroke.color == marks.focus) {
                                let mut soft = shape.clone();
                                if let Shape::Rect(r) = &mut soft {
                                    r.corner_radius = CornerRadius::same(6);
                                }
                                new = Some(soft);
                            }
                            if !marks.fades || fill.a() == 0 || size.y > 170.0 || size.x > 1000.0 {
                                return new;
                            }
                            let known = patches.iter().position(|p| p.layer == layer && close(p.rect, *rect) && !p.leaving && p.seen != pass);
                            let at = match known {
                                Some(at) => at,
                                None => {
                                    // near the pointer only: what it may come to next
                                    if !here.is_some_and(|p| rect.expand(48.0).contains(p)) {
                                        return new;
                                    }
                                    let fresh = moved && !pressed && marks.hover.contains(fill) && here.is_some_and(|p| rect.contains(p));
                                    let from = if fresh { Color32::TRANSPARENT } else { *fill };
                                    // back before it was gone
                                    let from = patches.iter().position(|p| p.layer == layer && p.leaving && close(p.rect, *rect)).map_or(from, |at| {
                                        let gone = patches.swap_remove(at);
                                        fill.gamma_multiply(1.0 - gone.progress(now))
                                    });
                                    patches.push(Patch { layer, rect: *rect, radius: *corner_radius, clip, from, to: *fill, since: now, millis: HOVER_IN, seen: pass, leaving: false });
                                    patches.len() - 1
                                }
                            };
                            let patch = &mut patches[at];
                            if patch.to != *fill {
                                let shown = patch.color(now);
                                let lit = marks.hover.contains(fill);
                                (patch.from, patch.to, patch.since, patch.millis) = (shown, *fill, now, if lit || pressed { HOVER_IN } else { HOVER_OUT });
                            }
                            (patch.seen, patch.clip) = (pass, clip);
                            if patch.progress(now) >= 1.0 {
                                return new;
                            }
                            busy = true;
                            let mut faded = new.unwrap_or_else(|| shape.clone());
                            if let Shape::Rect(r) = &mut faded {
                                r.fill = patch.color(now);
                            }
                            Some(faded)
                        }
                        _ => None,
                    }
                };
                for at in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(at), |clipped| {
                        let clip = clipped.clip_rect;
                        visit(clip, &mut clipped.shape, &mut change);
                    });
                }
                // what the library no longer paints leaves over its place; a veil this light does not dim the words
                for patch in patches.iter_mut().filter(|p| p.layer == layer && p.seen != pass) {
                    if !patch.leaving {
                        if !marks.hover.contains(&patch.to) || !moved || pressed || patch.clip.is_negative() {
                            patch.since = f64::NEG_INFINITY;
                        } else {
                            (patch.leaving, patch.since, patch.millis) = (true, now - f64::from((1.0 - patch.progress(now)) * HOVER_OUT) / 1000.0, HOVER_OUT);
                        }
                    }
                    let left = 1.0 - patch.progress(now);
                    if patch.leaving && left > 0.0 {
                        busy = true;
                        let light = f32::from(patch.to.r()) / 255.0;
                        let veil = if light < 0.5 { Color32::from_white_alpha((18.0 * left) as u8) } else { Color32::from_black_alpha((15.0 * left) as u8) };
                        list.add(patch.clip, Shape::rect_filled(patch.rect, patch.radius, veil));
                    }
                }
            }
        });
        self.patches.retain(|p| p.seen == pass && (p.progress(now) < 1.0 || pointer.is_some_and(|at| p.rect.expand(48.0).contains(at))) || p.leaving && p.progress(now) < 1.0);
        self.thumbs.retain(|t| t.seen == pass && (t.near || t.size > 0.0));

        self.layers.retain(|layer, _| present.contains(layer));
        for layer in present {
            if !matches!(layer.order, Order::Middle | Order::Foreground | Order::Tooltip) {
                continue;
            }
            let Some(rect) = rects.get(&layer).filter(|r| r.is_positive()) else { continue };
            let since = *self.layers.entry(layer).or_insert(now);
            let dialog = rect.width() >= DIALOG_WIDTH;
            let t = ((now - since) * 1000.0) as f32 / if dialog { DIALOG } else { POPUP };
            if t >= 1.0 || !marks.moves {
                continue;
            }
            busy = true;
            let left = (1.0 - t.clamp(0.0, 1.0)).powi(3);
            let by = if dialog {
                TSTransform::from_translation(vec2(0.0, 8.0 * left))
            } else {
                let scale = 1.0 - 0.03 * left;
                let from = pointer.map_or(rect.center_top(), |p| p.clamp(rect.min, rect.max));
                TSTransform::new(from.to_vec2() * (1.0 - scale), scale)
            };
            ctx.graphics_mut(|g| {
                let Some(list) = g.get_mut(layer) else { return };
                for at in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(at), |clipped| {
                        // a scrim over the whole window stays where it is
                        if clipped.shape.visual_bounding_rect().width() <= rect.width() + 120.0 {
                            clipped.clip_rect = by * clipped.clip_rect;
                            clipped.shape.transform(by);
                        }
                    });
                }
            });
        }
        if busy {
            ctx.request_repaint();
        }
    }
}
