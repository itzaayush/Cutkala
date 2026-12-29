//! Cutkala's own look: its theme, and the panels as rounded cards on the window's background.
//!
//! Every part takes its colours and shapes from the theme (`look/cutkala.json`) and `sizes.json`, so
//! the look changes in one place. The surfaces are free of any tint: they stand beside pictures whose
//! colours are being judged.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use craft::theme::{Rgba, ThemeDef, ThemeId};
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

static FILE: LazyLock<serde_json::Value> = LazyLock::new(|| serde_json::from_slice(&theme_file()).unwrap_or_default());

/// The accents to choose from, by name and colour; the first is the theme's own.
pub fn accents() -> Vec<(String, Rgba)> {
    let of = |v: &serde_json::Value| Some((v[0].as_str()?.to_owned(), Rgba::from_hex(v[1].as_str()?)?));
    FILE["accents"].as_array().map(|list| list.iter().filter_map(of).collect()).unwrap_or_default()
}

/// The accent colour in use where it is not the theme's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub struct Accent(pub Option<[u8; 3]>);

/// A part of the file whose colours stand in for the theme's own in a part of the window.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Whole,
    /// The Timeline, the tools and the viewers: white names on the clips, one surface for a panel and its bars.
    Editing,
    /// What is on, but nothing to look at.
    Calm,
}

type Made = HashMap<(Part, Option<[u8; 3]>), Option<Arc<ThemeDef>>>;

/// The theme for `part` in the accent `accent`, made once.
fn theme(part: Part, accent: Option<[u8; 3]>) -> Option<Arc<ThemeDef>> {
    static MADE: LazyLock<Mutex<Made>> = LazyLock::new(Mutex::default);
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    // a colour being dragged in a picker passes through very many
    if made.len() > 64 {
        made.clear();
    }
    made.entry((part, accent)).or_insert_with(|| make(part, accent)).clone()
}

fn make(part: Part, accent: Option<[u8; 3]>) -> Option<Arc<ThemeDef>> {
    let mut file = FILE.clone();
    let name = match part {
        Part::Whole => "",
        Part::Editing => "editing",
        Part::Calm => "calm",
    };
    for (mode, dark) in [("dark", true), ("light", false)] {
        let changes = file.get(name).map(|part| part[mode].clone());
        let colors = file[mode].as_object_mut()?;
        let family = accent.map(|seed| family(seed, dark)).unwrap_or_default();
        colors.extend(family.iter().map(|(key, color)| ((*key).to_owned(), color.clone().into())));
        if let Some(changes) = changes.as_ref().and_then(|c| c.as_object()) {
            colors.extend(changes.clone());
            for (key, color) in &family {
                // the lines of the editing parts that are in the accent
                if part == Part::Editing && ["line.focus", "overlay.line"].contains(key) {
                    colors.insert((*key).to_owned(), color.clone().into());
                }
            }
        }
    }
    let [r, g, b] = accent.unwrap_or_default();
    if part != Part::Whole || accent.is_some() {
        file["id"] = format!("cutkala.{}{r:02x}{g:02x}{b:02x}", if name.is_empty() { "own" } else { name }).into();
    }
    read_theme(&serde_json::to_vec(&file).ok()?)
}

/// The colours that go with an accent of one's own, as the theme's saffron has them.
fn family(seed: [u8; 3], dark: bool) -> Vec<(&'static str, String)> {
    let mix = |a: [u8; 3], b: [u8; 3], t: f32| [0, 1, 2].map(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8);
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
    let (white, black) = ([255; 3], [0; 3]);
    let light = |[r, g, b]: [u8; 3]| craft::theme::relative_luminance(Rgba([r, g, b, 255]));
    if dark {
        let on = if light(seed) > 0.25 { mix(seed, black, 0.88) } else { white };
        let text = mix(seed, white, 0.25);
        vec![
            ("accent.solid", hex(seed)),
            ("accent.strong", hex(seed)),
            ("accent.soft", hex(mix(seed, [22, 22, 23], 0.82))),
            ("accent.text", hex(text)),
            ("text.on_accent", hex(on)),
            ("text.on_strong", hex(on)),
            ("line.focus", hex(text)),
            ("state.text_selection", hex(mix(seed, black, 0.48))),
            ("overlay.guide", hex(seed)),
            ("overlay.guide_drag", hex(seed)),
            ("overlay.line", hex(mix(seed, white, 0.45))),
        ]
    } else {
        // the light look has a deeper tone of each accent; of any other colour, one dark enough for white words on it
        let own = FILE["accents"].as_array().into_iter().flatten().find(|a| a[1].as_str().is_some_and(|c| c.eq_ignore_ascii_case(&hex(seed))));
        let deep = own.and_then(|a| Rgba::from_hex(a[2].as_str()?)).map(|Rgba([r, g, b, _])| [r, g, b]);
        let seed_light = seed;
        let seed = deep.unwrap_or(seed);
        let steps = (0..18).map(|step| mix(seed, black, step as f32 * 0.04));
        let solid = steps.clone().find(|c| light(*c) < 0.2).unwrap_or(seed);
        let text = steps.clone().find(|c| light(*c) < 0.14).unwrap_or(solid);
        vec![
            ("accent.solid", hex(solid)),
            ("accent.strong", hex(mix(solid, black, 0.1))),
            ("accent.soft", hex(mix(seed_light, white, 0.8))),
            ("accent.text", hex(text)),
            ("line.focus", hex(solid)),
            ("overlay.guide", hex(solid)),
            ("overlay.guide_drag", hex(solid)),
            ("overlay.line", hex(solid)),
        ]
    }
}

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
    scope(ui, Part::Editing)
}

/// The scope of a switch that is on without anything to show for it: a quiet grey instead of the accent.
pub fn calm(ui: &egui::Ui) -> ThemeScope {
    scope(ui, Part::Calm)
}

fn scope(ui: &egui::Ui, part: Part) -> ThemeScope {
    match theme(part, Env::of(ui).get::<Accent>().0) {
        Some(theme) if is_ours(ui) => ThemeScope::new().theme(theme),
        _ => ThemeScope::new(),
    }
}

/// A colour of the theme as egui paints it.
pub fn color(craft::theme::Rgba([r, g, b, a]): craft::theme::Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Cutkala's theme where the app's default is shown: `craft.studio` and `craft.pro` in light mode stand
/// for it in the saved choices. Any other theme was picked by the user and stays.
pub fn theme_for(id: &ThemeId, dark: bool, accent: Option<Rgba>) -> Option<Arc<ThemeDef>> {
    let ours = if dark { "craft.studio" } else { "craft.pro" };
    (id.is_app_default() || id.as_str() == ours).then(|| theme(Part::Whole, accent.map(|Rgba([r, g, b, _])| [r, g, b]))).flatten()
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
        for part in [Part::Whole, Part::Editing, Part::Calm] {
            assert!(theme(part, None).is_some());
            assert!(theme(part, Some([90, 169, 255])).is_some());
        }
        let id = |s: &str| ThemeId::parse(s).unwrap();
        assert!(theme_for(&id("craft.studio"), true, None).is_some());
        assert!(theme_for(&id("craft.pro"), false, None).is_some());
        assert!(theme_for(&id("craft.pro"), true, None).is_none(), "the medium look stays");
        assert!(theme_for(&id("craft.nord"), true, None).is_none());
    }

    /// Every accent reads: words on it, and words in it on a panel, in the dark and the light look.
    #[test]
    fn every_accent_can_be_read() {
        use craft::theme::{Appearance, Contrast, Mode, Size, TextSize, contrast_ratio, resolve};
        let accents = accents();
        assert_eq!(accents.len(), 6);
        for (name, color) in accents {
            for mode in [Mode::Dark, Mode::Light] {
                let theme = theme_for(&ThemeId::parse(if mode == Mode::Dark { "craft.studio" } else { "craft.pro" }).unwrap(), mode == Mode::Dark, Some(color)).unwrap();
                let look = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::default(), reduced_motion: false };
                let c = resolve(&theme, look, None).tokens.color;
                assert!(contrast_ratio(c.text.on_accent, c.accent.solid) >= 4.5, "{name}, {mode:?}: words on the accent");
                assert!(contrast_ratio(c.accent.text, c.surface.panel) >= 4.5, "{name}, {mode:?}: words in the accent");
            }
        }
    }
}