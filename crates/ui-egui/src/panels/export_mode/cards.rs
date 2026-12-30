//! The Export page's choices: a card for each place a video goes to, with the frame in its real shape, its size, and how
//! large the file will be and how long it will take.

use craft::behavior::MotionKind;
use craft::theme::TypeRole;
use craft::ui::contract::{Props as _, Show as _, Sizing};
use egui::{Align2, Rect, Stroke, Ui, Vec2, pos2, vec2};
use filmcraft_engine::export::{ExportSettings, Format, HdrSignal, format_bytes, instagram};
use filmcraft_engine::project::Sequence;

use super::{CUSTOM, ExportUi, FilmcraftApp, YOUTUBE};
use crate::kit::{Board, Brush, Card, Lit, Room, Weight, fit, glide, mix};

/// A card's least and most height: a tall window has room for large frames. The words take the last points of it.
const HEIGHT: (f32, f32) = (184.0, 264.0);
const WORDS: f32 = 84.0;
const GAP: f32 = 10.0;

/// The choices: the preset, its name on the page, and its automation id. The last is every other setting.
const CHOICES: [(&str, &str, &str); 5] = [
    ("Instagram Reel", "Reel", "export.instagram.reel"),
    ("Instagram Reel Max", "Reel Max", "export.instagram.reelMax"),
    ("Instagram Story", "Story", "export.instagram.story"),
    (YOUTUBE, "YouTube 4K", "export.choice.youtube"),
    (CUSTOM, "Custom", "export.choice.custom"),
];

/// The place of the choice `preset` is among the cards, in HDR or not; the last for any other preset.
fn place_of(preset: &str) -> usize {
    let preset = preset.strip_suffix(super::instagram::HDR).filter(|name| super::instagram::is_preset(name)).unwrap_or(preset);
    CHOICES.iter().position(|(of, ..)| *of == preset).unwrap_or(CHOICES.len() - 1)
}

/// The preset just chosen takes over the HDR the export had. YouTube's becomes H.265, where this computer can make it.
pub(super) fn keep_hdr(ex: &mut ExportUi, hdr: Option<HdrSignal>) {
    if hdr.is_some() && (super::instagram::is_preset(&ex.preset) || filmcraft_engine::export::hdr_available(Format::Hevc)) {
        ex.choose_hdr(hdr);
    }
}

/// The name of the choice `preset` is, for the Export button: `None` for any other preset.
pub(super) fn choice_name(preset: &str) -> Option<&'static str> {
    CHOICES[..CHOICES.len() - 1].get(place_of(preset)).map(|(_, name, _)| crate::i18n::t(name))
}

/// What an export of `seconds` with `settings` gives.
#[derive(Clone, Copy, Debug)]
pub(super) struct Forecast {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// How long it takes, by the speed of the last export, or a careful guess before the first one.
    pub takes: f64,
}

/// Pixels exported in a second before any export told: about 4K at 25 frames a second.
const FIRST_SPEED: f64 = 2.1e8;

impl Forecast {
    pub fn of(app: &FilmcraftApp, settings: &ExportSettings, q: &Sequence, length: filmcraft_time::Tick) -> Forecast {
        let s = &q.settings;
        let mut fitted = settings.clone();
        instagram::fit_bitrate(&mut fitted, s.width, s.height, s.frame_rate, length.seconds());
        let resolved = fitted.resolve(s.width, s.height, s.frame_rate, s.sample_rate);
        let bytes = fitted.summary(s.width, s.height, s.frame_rate, s.sample_rate, length).estimated_bytes;
        let pixels = f64::from(resolved.width) * f64::from(resolved.height) * resolved.rate.as_f64() * length.seconds();
        let takes = if settings.has_video() { pixels / app.ui.export.speed.unwrap_or(FIRST_SPEED) } else { length.seconds() / 60.0 };
        Forecast { width: resolved.width, height: resolved.height, bytes, takes }
    }

    /// `18 MB · about 12 s`.
    pub fn words(&self) -> String {
        format!("{}  ·  {}", format_bytes(self.bytes), about(self.takes))
    }
}

/// A length of time as one says it.
pub(super) fn about(seconds: f64) -> String {
    let s = seconds.max(1.0);
    if s < 55.0 {
        let step = if s < 10.0 { 1.0 } else { 5.0 };
        tlf!("about {n} s", n = ((s / step).ceil() * step) as u64)
    } else if s < 3300.0 {
        tlf!("about {n} min", n = (s / 60.0).round().max(1.0) as u64)
    } else {
        tlf!("about {n} h", n = format!("{:.1}", s / 3600.0))
    }
}

/// Shows the cards; returns the preset picked, or [`CUSTOM`].
pub(super) fn show(app: &FilmcraftApp, ui: &mut Ui, q: &Sequence, length: filmcraft_time::Tick, enabled: bool) -> Option<&'static str> {
    let ex = &app.ui.export;
    let current = place_of(&ex.preset);
    let hdr = ex.hdr(super::hdr_of(q));
    let forecasts: Vec<Option<Forecast>> = CHOICES
        .iter()
        .map(|(preset, ..)| match *preset {
            CUSTOM => (current == CHOICES.len() - 1).then(|| Forecast::of(app, &ex.settings, q, length)),
            name => app.session.export_presets.find(name).map(|p| {
                let mut chosen = ExportUi { preset: p.name, settings: p.settings, ..Default::default() };
                keep_hdr(&mut chosen, hdr);
                Forecast::of(app, &chosen.settings, q, length)
            }),
        })
        .collect();
    let height = (ui.clip_rect().height() * 0.3).clamp(HEIGHT.0, HEIGHT.1).round();
    // three beside each other on a phone, and the rest under them
    let across = if ui.available_width() < 480.0 { 3 } else { CHOICES.len() };
    let height = if across < CHOICES.len() { HEIGHT.0 } else { height };
    let lines = CHOICES.len().div_ceil(across) as f32;
    let room = Room::new(vec2(200.0, lines * (height + GAP) - GAP)).sizing(Sizing::FillWidth).show(ui).rect;
    let count = across as f32;
    let w = ((room.width() - GAP * (count - 1.0)) / count).floor();
    let cards: Vec<Card> = CHOICES
        .iter()
        .enumerate()
        .map(|(n, (_, name, key))| {
            let rect = Rect::from_min_size(pos2((n % across) as f32 * (w + GAP), (n / across) as f32 * (height + GAP)), vec2(w, height));
            let words = forecasts[n].map_or_else(|| tl!("Your own settings").to_owned(), |f| format!("{} × {}, {}", f.width, f.height, f.words()));
            Card::new(rect, crate::i18n::t(name), *key).description(words).selected(n == current).enabled(enabled)
        })
        .collect();
    let out = Board::new(tl!("Export for"), room.size(), &cards).choices().show_at(ui, room);
    let brush = Brush::new(ui);
    for (n, card) in cards.iter().enumerate() {
        let on = glide(ui, out.response.id.with(("chosen", n)), f32::from(u8::from(n == current)), 160.0, MotionKind::Fade);
        let brush = if enabled { brush.clone() } else { brush.faded(0.5) };
        paint(&brush, card.rect.translate(room.min.to_vec2()), &card.name, forecasts[n], out.lit[n], on, n + 1 == cards.len());
    }
    out.picked.map(|n| CHOICES[n].0)
}

fn paint(brush: &Brush, rect: Rect, name: &str, forecast: Option<Forecast>, lit: Lit, on: f32, custom: bool) {
    let c = brush.tokens().color;
    let rest = mix(c.surface.control, c.state.pressed, lit.hover * 0.5).gamma_multiply(0.62);
    brush.fill(rect, 12.0, rest.lerp_to_gamma(crate::kit::ink(c.accent.soft), on));
    brush.edge(rect, 12.0, 1.0 + on * 0.5, mix(c.line.border, c.line.control_edge, lit.hover).lerp_to_gamma(crate::kit::ink(c.accent.solid), on));
    if lit.focused {
        brush.ring(rect, 12.0);
    }
    let words = rect.bottom() - WORDS;
    let area = Rect::from_min_max(rect.min + vec2(18.0, 18.0), pos2(rect.right() - 18.0, words - 14.0));
    let line = mix(c.text.faint, c.text.normal, lit.hover).lerp_to_gamma(crate::kit::ink(c.accent.text), on);
    if custom {
        brush.icon(Rect::from_center_size(area.center(), Vec2::splat(34.0)), "adjustments", line);
    } else {
        let aspect = forecast.map_or(1.0, |f| f.width as f32 / f.height.max(1) as f32);
        let frame = fit(area, aspect);
        brush.fill(frame, 5.0, line.gamma_multiply(0.16));
        brush.edge(frame, 5.0, 1.5, line);
        // a horizon and a sun: something to see in it, the same in every shape
        let ground = frame.shrink(1.5);
        let at = |x: f32, y: f32| pos2(ground.left() + ground.width() * x, ground.top() + ground.height() * y);
        brush.painter.circle_filled(at(0.66, 0.42), (frame.width().min(frame.height()) * 0.1).max(3.0), line.gamma_multiply(0.8));
        brush.painter.line_segment([at(0.16, 0.68), at(0.84, 0.68)], Stroke::new(1.5, line.gamma_multiply(0.8)));
    }
    let room = rect.width() - 16.0;
    let x = rect.center().x;
    let small = brush.font(TypeRole::Caption, Weight::Regular);
    brush.text(pos2(x, words), Align2::CENTER_TOP, name, brush.font(TypeRole::Title, Weight::Semibold), c.text.normal, room);
    let (size, file) = match forecast {
        Some(f) => (format!("{} × {}", f.width, f.height), f.words()),
        None => (tl!("Your own settings").to_owned(), String::new()),
    };
    brush.text(pos2(x, words + 21.0), Align2::CENTER_TOP, &size, small.clone(), c.text.muted, room);
    brush.text(pos2(x, words + 42.0), Align2::CENTER_TOP, &file, small, c.text.muted, room);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_roughly() {
        assert_eq!([about(0.2), about(7.2), about(12.0), about(61.0), about(600.0)], ["about 1 s", "about 8 s", "about 15 s", "about 1 min", "about 10 min"]);
    }

    #[test]
    fn every_choice_is_a_preset_of_the_library() {
        for (preset, ..) in &CHOICES[..4] {
            assert!(filmcraft_engine::export::presets::find_builtin(preset).is_some(), "{preset}");
        }
        assert_eq!(choice_name("Instagram Story"), Some("Story"));
        assert_eq!(choice_name("Custom"), None);
    }
}
