//! The two choices at the top of Preferences, Appearance: dark, light or automatic, as small windows, and the accent, as
//! round swatches.

use craft::theme::{Rgba, TypeRole};
use craft::ui::contract::Show as _;
use egui::{Color32, Rect, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::kit::{Board, Brush, Card, Room, Weight, glide, ink};
use craft::behavior::MotionKind;

const WINDOW: egui::Vec2 = vec2(132.0, 84.0);
const DOT: f32 = 26.0;

/// Three small windows; the one that was clicked. Each is its name, its key and whether it is the one in use.
pub(super) fn modes(ui: &mut Ui, modes: &[(&str, &str, bool)]) -> Option<usize> {
    let step = WINDOW.x + 14.0;
    let room = Room::new(vec2(step * modes.len() as f32 - 6.0, WINDOW.y + 34.0)).show(ui).rect;
    // room for the ring round the chosen one
    let place = Rect::from_min_max(room.min + vec2(4.0, 4.0), room.max);
    let cards: Vec<Card> = modes
        .iter()
        .enumerate()
        .map(|(at, (name, key, on))| {
            let rect = Rect::from_min_size(pos2(step * at as f32, 0.0), vec2(WINDOW.x, WINDOW.y + 24.0));
            Card::new(rect, (*name).to_owned(), format!("settings.appearance.mode.{key}")).selected(*on)
        })
        .collect();
    let out = Board::new(tl!("Appearance Mode"), place.size(), &cards).choices().show_at(ui, place);
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    for (at, (card, lit)) in cards.iter().zip(&out.lit).enumerate() {
        let (_, key, on) = modes[at];
        let window = Rect::from_min_size(place.min + card.rect.min.to_vec2(), WINDOW);
        match key {
            "auto" => {
                let half = window.width() / 2.0;
                let clip = |x: f32| brush.painter.with_clip_rect(Rect::from_min_size(pos2(x, window.top()), vec2(half, window.height())).intersect(brush.painter.clip_rect()));
                small_window(&clip(window.left()), window, true, ink(c.accent.solid));
                small_window(&clip(window.center().x), window, false, ink(c.accent.solid));
            }
            key => small_window(&brush.painter, window, key == "dark", ink(c.accent.solid)),
        }
        let chosen = glide(ui, out.response.id.with(("chosen", at)), if on { 1.0_f32 } else { 0.0 }, 160.0, MotionKind::Fade);
        brush.edge(window, 10.0, 1.0, ink(c.text.normal).gamma_multiply(0.14 + 0.22 * lit.hover));
        if chosen > 0.0 {
            brush.painter.rect_stroke(window.expand(3.0), 13.0, Stroke::new(2.0, ink(c.accent.solid).gamma_multiply(chosen)), StrokeKind::Inside);
        }
        if lit.focused {
            brush.ring(window.expand(3.0), 13.0);
        }
        let color = if on { c.text.normal } else { c.text.muted };
        brush.text(pos2(window.center().x, window.bottom() + 9.0), egui::Align2::CENTER_TOP, &card.name, brush.font(TypeRole::Label, Weight::Medium), color, WINDOW.x);
    }
    out.picked
}

/// The app in small, in its dark or light look: these are pictures of the two looks, not parts in the look now shown.
fn small_window(painter: &egui::Painter, rect: Rect, dark: bool, accent: Color32) {
    let grey = |dark_value: u8, light_value: u8| Color32::from_gray(if dark { dark_value } else { light_value });
    painter.rect_filled(rect, 10.0, grey(11, 226));
    let inner = rect.shrink(7.0);
    let (card, line) = (grey(28, 251), grey(74, 196));
    let picture = Rect::from_min_size(inner.min, vec2(inner.width() * 0.62, inner.height() * 0.56));
    let side = Rect::from_min_max(pos2(picture.right() + 4.0, inner.top()), pos2(inner.right(), picture.bottom()));
    let below = Rect::from_min_max(pos2(inner.left(), picture.bottom() + 4.0), inner.max);
    for part in [picture, side, below] {
        painter.rect_filled(part, 4.0, card);
    }
    for at in 0..3 {
        let y = side.top() + 7.0 + 8.0 * at as f32;
        painter.rect_filled(Rect::from_min_size(pos2(side.left() + 6.0, y), vec2(side.width() * [0.6, 0.42, 0.52][at], 3.0)), 1.5, line);
    }
    painter.rect_filled(Rect::from_min_size(below.min + vec2(6.0, 7.0), vec2(below.width() * 0.5, 7.0)), 2.5, line);
    painter.rect_filled(Rect::from_min_size(below.min + vec2(below.width() * 0.5 + 9.0, 7.0), vec2(below.width() * 0.24, 7.0)), 2.5, line);
    painter.rect_filled(Rect::from_min_size(pos2(below.left() + below.width() * 0.4, below.top() + 3.0), vec2(1.5, below.height() - 6.0)), 0.5, accent);
}

/// The accents as round swatches; the one that was clicked.
pub(super) fn accents(ui: &mut Ui, accents: &[(String, Rgba)], current: Option<usize>) -> Option<usize> {
    let step = 64.0;
    let place = Room::new(vec2(step * accents.len() as f32, DOT + 34.0)).show(ui).rect;
    let cards: Vec<Card> = accents
        .iter()
        .enumerate()
        .map(|(at, (name, _))| {
            let rect = Rect::from_min_size(pos2(step * at as f32, 4.0), vec2(step, DOT + 28.0));
            Card::new(rect, crate::i18n::t(name).to_string(), format!("settings.appearance.accent.{}", name.to_lowercase())).selected(current == Some(at))
        })
        .collect();
    let out = Board::new(tl!("Accent Colour"), place.size(), &cards).choices().show_at(ui, place);
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    for (at, (card, lit)) in cards.iter().zip(&out.lit).enumerate() {
        let on = current == Some(at);
        let rect = card.rect.translate(place.min.to_vec2());
        let centre = pos2(rect.center().x, rect.top() + DOT / 2.0 + 3.0);
        let color = ink(accents[at].1);
        let chosen = glide(ui, out.response.id.with(("dot", at)), if on { 1.0_f32 } else { 0.0 }, 160.0, MotionKind::Travel);
        brush.painter.circle_filled(centre, DOT / 2.0 - 3.0 * chosen + 1.0 * lit.hover * (1.0 - chosen), color);
        if chosen > 0.0 {
            brush.painter.circle_stroke(centre, DOT / 2.0 + 1.0, Stroke::new(2.0, color.gamma_multiply(chosen)));
        }
        if lit.focused {
            brush.ring(Rect::from_center_size(centre, vec2(DOT + 6.0, DOT + 6.0)), DOT / 2.0 + 3.0);
        }
        let word = if on { c.text.normal } else { c.text.muted };
        brush.text(pos2(rect.center().x, centre.y + DOT / 2.0 + 7.0), egui::Align2::CENTER_TOP, &card.name, brush.font(TypeRole::Caption, Weight::Regular), word, step);
    }
    out.picked
}
