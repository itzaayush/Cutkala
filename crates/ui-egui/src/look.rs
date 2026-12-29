//! Cutkala's own look: its theme, and the panels as rounded cards on the window's background.
//!
//! Every part takes its colours and shapes from the theme (`look/cutkala.json`) and `sizes.json`, so
//! the look changes in one place. The surfaces are free of any tint: they stand beside pictures whose
//! colours are being judged.

use std::sync::{Arc, LazyLock};

use craft::theme::{ThemeDef, ThemeId};
use craft::ui::contract::ThemeScope;
use craft::ui::runtime::env::Env;
use egui::epaint::Mesh;
use egui::{Color32, Pos2, Rect, Vec2};

fn theme_file() -> Vec<u8> {
    std::env::var("CUTKALA_LOOK").ok().and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| include_bytes!("look/cutkala.json").to_vec())
}

fn read_theme(bytes: &[u8]) -> Option<Arc<ThemeDef>> {
    match craft::theme::format::parse(bytes) {
        Ok(file) => Some(Arc::new(file.theme)),
        Err(e) => {
            log::error!("Cutkala's theme could not be read: {e}");
            None
        }
    }
}

static THEME: LazyLock<Option<Arc<ThemeDef>>> = LazyLock::new(|| read_theme(&theme_file()));

/// The theme of the parts footage is edited in (the Timeline, the tools, the viewers): the theme with the few
/// colours its `editing` section changes, as white names on the clips and one surface for a panel and its bars.
static EDITING: LazyLock<Option<Arc<ThemeDef>>> = LazyLock::new(|| {
    let mut file: serde_json::Value = serde_json::from_slice(&theme_file()).ok()?;
    let changes = file.get("editing")?.clone();
    for mode in ["dark", "light"] {
        if let (Some(colors), Some(own)) = (file[mode].as_object_mut(), changes[mode].as_object()) {
            colors.extend(own.clone());
        }
    }
    read_theme(&serde_json::to_vec(&file).ok()?)
});

/// Whether the window shows Cutkala's own theme, or one the user picked, whose parts keep the library's drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub enum Skin {
    #[default]
    Library,
    Cutkala,
}

/// Whether `ui` shows Cutkala's own theme.
pub fn is_ours(ui: &egui::Ui) -> bool {
    Env::of(ui).get::<Skin>() == Skin::Cutkala
}

/// The theme scope of the editing parts; one that changes nothing under a theme the user picked.
pub fn editing(ui: &egui::Ui) -> ThemeScope {
    match &*EDITING {
        Some(theme) if is_ours(ui) => ThemeScope::new().theme(theme.clone()),
        _ => ThemeScope::new(),
    }
}

/// A colour of the theme as egui paints it.
pub fn color(craft::theme::Rgba([r, g, b, a]): craft::theme::Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Cutkala's theme where the app's default is shown: `craft.studio` and `craft.pro` in light mode stand
/// for it in the saved choices. Any other theme was picked by the user and stays.
pub fn theme_for(theme: &ThemeId, dark: bool) -> Option<Arc<ThemeDef>> {
    let ours = if dark { "craft.studio" } else { "craft.pro" };
    (theme.is_app_default() || theme.as_str() == ours).then(|| THEME.clone()).flatten()
}

/// Gives the header over each of `bodies`, `height` high, its panel's own surface, so a panel is one card.
pub fn one_surface(ui: &egui::Ui, since: crate::retouch::Since, bodies: &[Rect], height: f32) {
    let c = &Env::of(ui).tokens.tokens().color.clone();
    let (back, panel) = (color(c.surface.background), color(c.surface.panel));
    since.each(ui.ctx(), |_, shape| {
        if let egui::Shape::Rect(strip) = shape
            && strip.fill == back
            && bodies.iter().any(|body| (strip.rect.bottom() - body.top()).abs() < 1.5 && strip.rect.height() <= height + 1.0 && body.x_range().contains(strip.rect.center().x))
        {
            strip.fill = panel;
        }
    });
}

/// Rounds the corners of a panel's card by painting the window's background over them, and draws its
/// hairline. The panels themselves paint square: lists and the timeline clip to a rectangle.
pub fn round_card(ui: &egui::Ui, card: Rect) {
    let env = Env::of(ui);
    let tokens = env.tokens.tokens();
    let back = color(tokens.color.surface.background);
    let r = tokens.shape.radius.panel.min(card.width() / 2.0).min(card.height() / 2.0);
    if r < 1.0 {
        return;
    }
    let mut mesh = Mesh::default();
    for (corner, inward) in [
        (card.left_top(), Vec2::new(1.0, 1.0)),
        (card.right_top(), Vec2::new(-1.0, 1.0)),
        (card.right_bottom(), Vec2::new(-1.0, -1.0)),
        (card.left_bottom(), Vec2::new(1.0, -1.0)),
    ] {
        corner_cover(&mut mesh, corner, inward, r, 1.0 / ui.ctx().pixels_per_point(), back);
    }
    let painter = ui.painter();
    painter.add(mesh);
    painter.rect_stroke(card, r, egui::Stroke::new(1.0, color(tokens.color.line.border)), egui::StrokeKind::Inside);
}

/// What lies between a square corner and the quarter circle of radius `r` inside it, its edge softened
/// over one pixel.
fn corner_cover(mesh: &mut Mesh, corner: Pos2, inward: Vec2, r: f32, pixel: f32, color: Color32) {
    const STEPS: u32 = 10;
    let centre = corner + inward * r;
    let base = mesh.vertices.len() as u32;
    // a little outside the card, so nothing of the square corner is left at a fractional position
    mesh.colored_vertex(corner - inward * pixel, color);
    for i in 0..=STEPS {
        let a = std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
        let out = Vec2::new(-inward.x * a.cos(), -inward.y * a.sin());
        mesh.colored_vertex(centre + out * (r + pixel * 0.5), color);
        mesh.colored_vertex(centre + out * (r - pixel * 0.5), Color32::TRANSPARENT);
    }
    for i in 0..STEPS {
        let at = base + 1 + i * 2;
        mesh.add_triangle(base, at, at + 2);
        mesh.add_triangle(at, at + 1, at + 2);
        mesh.add_triangle(at + 1, at + 3, at + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_reads_and_only_stands_in_for_the_default() {
        assert!(THEME.is_some());
        assert!(EDITING.is_some());
        let id = |s: &str| ThemeId::parse(s).unwrap();
        assert!(theme_for(&id("craft.studio"), true).is_some());
        assert!(theme_for(&id("craft.pro"), false).is_some());
        assert!(theme_for(&id("craft.pro"), true).is_none(), "the medium look stays");
        assert!(theme_for(&id("craft.nord"), true).is_none());
    }
}