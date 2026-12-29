//! The one kind of card for what is picked by its look: styles, themes, movements, LUTs, presets and effects. A
//! picture with round corners, the name below; under the pointer the card lifts and offers its star.

use std::cell::RefCell;
use std::rc::Rc;

use craft::behavior::MotionKind;
use craft::ui::list::ThumbAspect;
use craft::ui::runtime::env::Env;
use craft::ui::tile_grid::Tile;
use egui::epaint::RectShape;
use egui::{Color32, CornerRadius, Id, Rect, Sense, Shape, TextureId, Ui, Vec2, pos2, vec2};

use crate::inspector::over;
use crate::kit::{Brush, glide, ink};
use crate::retouch::Since;

const CARD: f32 = 9.0;
pub(crate) const PICTURE: f32 = 5.0;
/// How far a card rises under the pointer.
const LIFT: f32 = 2.0;

/// The cards of one grid as they are shown.
#[derive(Clone, Default)]
pub(crate) struct Cards(Rc<RefCell<Vec<(usize, Rect)>>>);

impl Cards {
    /// `tile`, the `at`th card, with `texture` as its picture; `plain` stands in for a picture that is not made yet.
    pub fn face<'a>(&self, tile: Tile<'a>, at: usize, aspect: f32, texture: Option<(TextureId, Vec2)>) -> Tile<'a> {
        self.watched(tile, at, aspect, texture, |_, _| {})
    }

    /// A [`Self::face`] that calls `also` with the picture's place when it is painted.
    pub fn watched<'a>(
        &self,
        tile: Tile<'a>,
        at: usize,
        aspect: f32,
        texture: Option<(TextureId, Vec2)>,
        also: impl Fn(&craft::ui::primitives::ContentPainterCx<'_>, Rect) + 'a,
    ) -> Tile<'a> {
        let places = self.0.clone();
        tile.thumb(ThumbAspect::from_ratio(aspect), move |cx, rect| {
            if rect.intersects(cx.painter.clip_rect()) {
                places.borrow_mut().push((at, rect));
            }
            also(cx, rect);
            if let Some((id, size)) = texture {
                let scale = (rect.width() / size.x.max(1.0)).max(rect.height() / size.y.max(1.0));
                let uv = Rect::from_center_size(pos2(0.5, 0.5), rect.size() / (size * scale));
                cx.painter.add(RectShape::filled(rect, CornerRadius::from(PICTURE), Color32::WHITE).with_texture(id, uv));
            }
        })
    }

    /// The pictures at least `least` wide among what was painted since `since`, for a grid of the library's own cards.
    pub fn found(ui: &Ui, since: Since, least: f32) -> Self {
        let cards = Self::default();
        since.each(ui.ctx(), |_, shape| {
            let at = cards.0.borrow().len();
            let place = match shape {
                Shape::Rect(r) if r.brush.is_some() => r.rect,
                Shape::Mesh(mesh) if mesh.vertices.len() == 4 && mesh.texture_id != TextureId::default() => {
                    let place = mesh.calc_bounds();
                    let corner = |to: egui::Pos2| mesh.vertices.iter().min_by(|a, b| a.pos.distance(to).total_cmp(&b.pos.distance(to))).map(|v| v.uv);
                    let (Some(from), Some(to)) = (corner(place.min), corner(place.max)) else { return };
                    if place.width() >= least {
                        *shape = RectShape::filled(place, CornerRadius::ZERO, mesh.vertices[0].color).with_texture(mesh.texture_id, Rect::from_min_max(from, to)).into();
                    }
                    place
                }
                _ => return,
            };
            if place.width() >= least {
                if let Shape::Rect(r) = shape {
                    r.corner_radius = CornerRadius::from(PICTURE);
                }
                cards.0.borrow_mut().push((at, place));
            }
        });
        cards
    }

    /// The last touch on the cards painted since `since`: round corners, the lift, a ring round the `current` one, and
    /// the star with `starred`. The card whose star was pressed.
    pub fn finish(&self, ui: &mut Ui, since: Since, salt: &str, current: Option<usize>, starred: Option<&dyn Fn(usize) -> bool>) -> Option<usize> {
        let mut places = self.0.borrow().clone();
        // a grid may lay its tiles out twice; the last places are the painted ones
        places.reverse();
        places.sort_by_key(|(at, _)| *at);
        places.dedup_by_key(|(at, _)| *at);
        let env = Env::of(ui);
        let shadow = ink(env.tokens.tokens().color.surface.shadow);
        // the card is the smallest surface around the picture
        let mut cards: Vec<(usize, Rect, Option<Rect>)> = places.into_iter().map(|(at, picture)| (at, picture, None)).collect();
        since.each(ui.ctx(), |_, shape| {
            let Shape::Rect(r) = shape else { return };
            for (_, picture, card) in &mut cards {
                if r.rect.contains_rect(*picture) && r.rect.width() < picture.width() + 48.0 && r.rect.height() > picture.height() + 12.0 {
                    r.corner_radius = CornerRadius::from(CARD);
                    if card.is_none_or(|c| r.rect.area() <= c.area()) {
                        *card = Some(r.rect);
                    }
                    return;
                }
                // what stands behind the picture
                if (r.rect.center() - picture.center()).length() < 1.0 && (r.rect.width() - picture.width()).abs() < 6.0 && r.brush.is_none() {
                    r.corner_radius = CornerRadius::from(PICTURE);
                    r.stroke = egui::Stroke::NONE;
                    return;
                }
            }
        });
        let mut pressed = None;
        let accent = ink(env.tokens.tokens().color.accent.solid);
        for (at, picture, card) in cards {
            let card = card.unwrap_or(picture.expand(4.0));
            let hovered = over(ui, card);
            let id = Id::unique(("card", salt, at));
            let up = glide(ui, id, if hovered { 1.0_f32 } else { 0.0 }, 130.0, MotionKind::Travel);
            if up > 0.0 {
                let by = vec2(0.0, -LIFT * up);
                let mut first = true;
                since.each(ui.ctx(), |_, shape| {
                    let place = shape.visual_bounding_rect();
                    if !place.is_positive() || !card.expand(2.0).contains_rect(place) {
                        return;
                    }
                    shape.translate(by);
                    if std::mem::take(&mut first) {
                        let shade = egui::Shadow { offset: [0, 5], blur: 16, spread: 0, color: shadow.gamma_multiply(0.75 * up) };
                        let shade: Shape = shade.as_shape(card, CornerRadius::from(CARD)).into();
                        *shape = Shape::Vec(vec![shade, std::mem::replace(shape, Shape::Noop)]);
                    }
                });
            }
            let chosen = glide(ui, id.with("ring"), if current == Some(at) { 1.0_f32 } else { 0.0 }, 160.0, MotionKind::Fade);
            if chosen > 0.0 {
                let ring = card.translate(vec2(0.0, -LIFT * up));
                ui.painter().rect_stroke(ring, CARD, egui::Stroke::new(1.75, accent.gamma_multiply(chosen)), egui::StrokeKind::Inside);
            }
            let Some(starred) = starred else { continue };
            let on = starred(at);
            let there = glide(ui, id.with("star"), if hovered { 1.0_f32 } else { 0.0 }, 130.0, MotionKind::Fade);
            if !on && !hovered && there <= 0.0 {
                continue;
            }
            let star = Rect::from_min_size(pos2(picture.right() - 28.0, picture.top() + 4.0 - LIFT * up), vec2(24.0, 24.0));
            let press = ui.interact(star, id.with("star"), Sense::click());
            press.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, tl!("Favourite")));
            if press.clicked() {
                pressed = Some(at);
            }
            let brush = Brush::new(ui);
            let shown = if on { 1.0 } else { there };
            brush.fill(star, 12.0, Color32::from_black_alpha((if press.hovered() { 190.0 } else { 120.0 } * if on { there } else { 1.0 } * shown) as u8));
            let color = if on { accent } else { Color32::WHITE };
            brush.icon(star.shrink(5.0), if on { "star_filled" } else { "star" }, color.gamma_multiply(shown));
        }
        pressed
    }
}