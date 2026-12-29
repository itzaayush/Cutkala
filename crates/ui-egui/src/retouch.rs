//! Finishing touches over what the component library has just painted: rounded clips, slim scroll bars, a
//! soft playhead.
//!
//! The library offers no setting for these, and a changed copy of it would have to be kept up by hand. Its
//! shapes are still in the layer's paint list when a panel has been shown, so a panel changes the few it
//! knows by place and colour. A shape that is not recognised simply keeps the library's look.

use egui::epaint::{ClippedShape, ColorMode, PathShape, RectShape, shape_transform::adjust_colors};
use egui::layers::ShapeIdx;
use egui::{Color32, CornerRadius, LayerId, Mesh, Pos2, Rect, Shape, Stroke, Vec2, pos2};

/// The shapes painted into one layer since it was taken.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Since {
    layer: LayerId,
    from: usize,
}

/// The place of the next shape of `layer`.
pub(crate) fn next(ctx: &egui::Context, layer: LayerId) -> usize {
    ctx.graphics(|g| g.get(layer).map_or(0, |list| list.next_idx().0))
}

impl Since {
    /// From here on, in the layer `ui` paints to.
    pub(crate) fn now(ui: &egui::Ui) -> Since {
        let layer = ui.layer_id();
        Since { layer, from: next(ui.ctx(), layer) }
    }

    /// Runs `change` over each shape, groups opened. It runs with the paint lists locked: no `Context` inside.
    pub(crate) fn each(self, ctx: &egui::Context, mut change: impl FnMut(&Rect, &mut Shape)) {
        change_range(ctx, self.layer, self.from..usize::MAX, |clipped| {
            let clip = clipped.clip_rect;
            open(&mut clipped.shape, &mut |shape| change(&clip, shape));
        });
    }
}

/// Runs `change` over the shapes of `layer` at the places `range`, with the paint lists locked.
pub(crate) fn change_range(ctx: &egui::Context, layer: LayerId, range: std::ops::Range<usize>, mut change: impl FnMut(&mut ClippedShape)) {
    ctx.graphics_mut(|g| {
        let Some(list) = g.get_mut(layer) else { return };
        for at in range.start..range.end.min(list.next_idx().0) {
            list.mutate_shape(ShapeIdx(at), &mut change);
        }
    });
}

fn open(shape: &mut Shape, change: &mut dyn FnMut(&mut Shape)) {
    match shape {
        Shape::Vec(shapes) => shapes.iter_mut().for_each(|shape| open(shape, change)),
        Shape::PaintChunk(shapes) => std::sync::Arc::make_mut(shapes).iter_mut().for_each(|clipped| open(&mut clipped.shape, change)),
        shape => change(shape),
    }
}

/// Multiplies the opacity of `shape`.
pub(crate) fn fade(shape: &mut Shape, opacity: f32) {
    if opacity <= 0.0 {
        *shape = Shape::Noop;
    } else if opacity < 1.0 {
        adjust_colors(shape, move |color| {
            if *color != Color32::PLACEHOLDER {
                *color = color.gamma_multiply(opacity);
            }
        });
    }
}

/// The two ends and the colour of a straight line, however it was painted.
pub(crate) fn line_of(shape: &Shape) -> Option<([Pos2; 2], Color32)> {
    match shape {
        Shape::LineSegment { points, stroke } => Some((*points, stroke.color)),
        Shape::Path(PathShape { points, closed: false, stroke, .. }) if points.len() == 2 => match stroke.color {
            ColorMode::Solid(color) => Some(([points[0], points[1]], color)),
            ColorMode::UV(_) => None,
        },
        _ => None,
    }
}

/// The tip of a playhead's head of colour `color`: the library fills its polygons as small meshes.
pub(crate) fn head_tip(shape: &Shape, color: Color32) -> Option<Pos2> {
    let Shape::Mesh(mesh) = shape else { return None };
    if mesh.texture_id != egui::TextureId::default() || mesh.vertices.len() > 40 || !mesh.vertices.iter().any(|v| v.color == color) {
        return None;
    }
    let bounds = mesh.calc_bounds();
    (8.0..=24.0).contains(&bounds.width()).then(|| pos2(bounds.center().x, bounds.bottom() - 0.5))
}

/// Gives everything `shape` paints the one ink, each part as clear as it was.
pub(crate) fn tint(shape: &mut Shape, ink: Color32) {
    adjust_colors(shape, move |color| {
        if *color != Color32::PLACEHOLDER && color.a() > 0 {
            *color = ink.gamma_multiply(f32::from(color.a()) / 255.0);
        }
    });
}

/// How far the outline of a corner of radius `r` lies inside the square corner, `along` from it.
pub(crate) fn corner_inset(r: f32, along: f32) -> f32 {
    if along >= r { 0.0 } else { r - (r * r - (r - along.max(0.0)).powi(2)).max(0.0).sqrt() }
}

/// A shade of `top` down `rect`, whole for the height of a line and then fading, inside its rounded top corners.
pub(crate) fn shade_down(rect: Rect, corners: CornerRadius, top: Color32) -> Shape {
    let mut mesh = Mesh::default();
    let r = f32::from(corners.nw.max(corners.ne));
    let mut steps: Vec<f32> = [0.0, 0.1, 0.25, 0.5, 0.75, 1.0].map(|share| share * r).to_vec();
    let whole = (rect.height() * 0.4).max(r);
    steps.extend([whole, rect.height()]);
    steps.retain(|y| *y <= rect.height());
    for y in steps {
        let left = rect.left() + corner_inset(f32::from(corners.nw), y);
        let right = rect.right() - corner_inset(f32::from(corners.ne), y);
        let ink = top.gamma_multiply(1.0 - ((y - whole) / (rect.height() - whole).max(1.0)).clamp(0.0, 1.0));
        let at = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(left, rect.top() + y), ink);
        mesh.colored_vertex(pos2(right, rect.top() + y), ink);
        if at > 0 {
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    Shape::mesh(mesh)
}

/// A soft light `reach` wide on both sides of the upright line at `x`.
pub(crate) fn glow(x: f32, y: egui::Rangef, reach: f32, color: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for (dx, ink) in [(-reach, Color32::TRANSPARENT), (0.0, color), (reach, Color32::TRANSPARENT)] {
        mesh.colored_vertex(pos2(x + dx, y.min), ink);
        mesh.colored_vertex(pos2(x + dx, y.max), ink);
    }
    for at in [0, 2] {
        mesh.add_triangle(at, at + 1, at + 2);
        mesh.add_triangle(at + 1, at + 2, at + 3);
    }
    Shape::mesh(mesh)
}

/// The playhead's handle: a rounded tab `width` wide whose point stands on `tip`.
pub(crate) fn handle(tip: Pos2, width: f32, height: f32, color: Color32) -> Shape {
    let half = width / 2.0;
    let r = (width * 0.3).min(half);
    let (top, shoulder) = (tip.y - height, tip.y - half * 0.85);
    let mut points = Vec::with_capacity(16);
    for (centre, from) in [(pos2(tip.x - half + r, top + r), std::f32::consts::PI), (pos2(tip.x + half - r, top + r), 1.5 * std::f32::consts::PI)] {
        for step in 0..=4 {
            let angle = from + std::f32::consts::FRAC_PI_2 * step as f32 / 4.0;
            points.push(centre + r * Vec2::angled(angle));
        }
    }
    points.push(pos2(tip.x + half, shoulder));
    points.push(pos2(tip.x + 1.0, tip.y - 0.5));
    points.push(pos2(tip.x - 1.0, tip.y - 0.5));
    points.push(pos2(tip.x - half, shoulder));
    Shape::convex_polygon(points, color, Stroke::NONE)
}

/// Makes a docked scroll bar slim: its track clear, its thumb `thick` across in the middle of `track`, a strip that
/// may hold several bars one after the other. A shape with square corners is the bar's own track.
pub(crate) fn slim_bar(shape: &mut Shape, track: Rect, thick: f32) {
    let Shape::Rect(RectShape { rect, corner_radius, fill, stroke, .. }) = shape else { return };
    if !track.expand(1.0).contains_rect(*rect) || !rect.is_positive() {
        return;
    }
    let upright = track.height() > track.width();
    if *corner_radius == CornerRadius::ZERO {
        *fill = Color32::TRANSPARENT;
        return;
    }
    *stroke = Stroke::NONE;
    let (along, across) = (3.0, thick / 2.0);
    if upright {
        let x = track.center().x;
        *rect = Rect::from_x_y_ranges(x - across..=x + across, rect.top() + along..=(rect.bottom() - along).max(rect.top() + along + thick));
    } else {
        let y = track.center().y;
        *rect = Rect::from_x_y_ranges(rect.left() + along..=(rect.right() - along).max(rect.left() + along + thick), y - across..=y + across);
    }
    *corner_radius = CornerRadius::from(across);
}
