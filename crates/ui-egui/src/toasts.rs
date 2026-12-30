//! Short messages at the window's bottom right: they slide in, stay a few seconds (as long as the pointer is on them), and
//! may offer one thing to do. The same message again is counted on the card that is there, not shown twice.

use craft::theme::TypeRole;
use craft::ui::contract::{Politeness, announce};
use craft::ui::runtime::open::{OpenRequest, request_open};
use craft::ui::runtime::toast;
use egui::{Align2, Pos2, Rect, Ui, Vec2, pos2, vec2};

use crate::FilmcraftApp;
use crate::kit::{Board, Brush, Card, Weight, mix, moves};

/// How long a message stays, how long it takes to come and to go, in seconds.
const STAYS: f64 = 6.0;
const COMES: f64 = 0.22;
const GOES: f64 = 0.14;
/// Cards on the window at a time.
const MOST: usize = 3;
const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 58.0;
const GAP: f32 = 8.0;
const EDGE: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
    Good,
    Bad,
    Plain,
}

/// What a message offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Shows this file in its folder.
    Reveal(String),
    /// Goes to the Export page.
    Export,
    /// Opens this web page.
    Link(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Toast {
    mood: Mood,
    title: String,
    detail: String,
    offer: Option<Offer>,
    /// How often it came.
    count: usize,
    /// When it came; `None` until it is first drawn.
    since: Option<f64>,
    /// When it is to go.
    until: f64,
    /// When it began to go.
    leaving: Option<f64>,
}

impl Toast {
    pub fn new(mood: Mood, title: impl Into<String>) -> Self {
        Self { mood, title: title.into(), detail: String::new(), offer: None, count: 1, since: None, until: 0.0, leaving: None }
    }

    /// A status message: a file it ends with is named on the second line.
    pub fn of_status(message: &str) -> Self {
        let start = message.char_indices().find(|(at, _)| {
            let rest = &message[*at..];
            let drive = rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && (rest[1..].starts_with(":\\") || rest[1..].starts_with(":/"));
            let begins = *at == 0 || message[..*at].ends_with(' ');
            begins && (drive || rest.starts_with('/'))
        });
        let Some((at, _)) = start.filter(|(at, _)| *at > 0) else { return Self::new(Mood::Plain, message) };
        let path = std::path::Path::new(message[at..].trim());
        match path.file_name() {
            Some(name) if !message[at..].contains(": ") => {
                let title = message[..at].trim_end_matches([' ', ':']);
                let title = title.strip_suffix(" to").unwrap_or(title);
                Self::new(Mood::Plain, title).detail(name.to_string_lossy()).offer(Offer::Reveal(path.to_string_lossy().into_owned()))
            }
            _ => Self::new(Mood::Plain, message),
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn offer(mut self, offer: Offer) -> Self {
        self.offer = Some(offer);
        self
    }
}

/// The messages on the window, the newest last.
#[derive(Default)]
pub(crate) struct Toasts(Vec<Toast>);

impl Toasts {
    pub fn push(&mut self, toast: Toast) {
        if let Some(there) = self.0.iter_mut().find(|t| t.leaving.is_none() && t.mood == toast.mood && t.title == toast.title) {
            there.count += 1;
            there.detail = toast.detail;
            there.offer = toast.offer;
            there.until = 0.0;
            return;
        }
        self.0.push(toast);
        let extra = self.0.len().saturating_sub(MOST);
        self.0.drain(..extra);
    }
}

/// Draws the messages over `ui`'s page and does what one offers.
pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut Ui) {
    if app.toasts.0.is_empty() || ui.is_sizing_pass() {
        return;
    }
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let room = ui.max_rect();
    // the notices that wait for an answer have the corner; these stand over them
    let notices = toast::cards(&ctx, &craft::ui::runtime::env::WindowKey::main()).len() as f32 * 96.0;
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let slides = moves(ui);
    // clear of the Export button, which stays in sight
    let foot = if app.ui.mode == crate::state::Mode::Export { 72.0 } else { 0.0 };
    let mut bottom = room.bottom() - EDGE - foot - notices;
    let mut taken = None;
    let mut wake = f64::INFINITY;
    for toast in app.toasts.0.iter_mut().rev() {
        if toast.since.is_none() {
            toast.since = Some(now);
            let words = [toast.title.as_str(), toast.detail.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
            announce(&ctx, words, if toast.mood == Mood::Bad { Politeness::Assertive } else { Politeness::Polite });
        }
        if toast.until == 0.0 {
            toast.until = now + STAYS;
        }
        let since = toast.since.unwrap_or(now);
        let come = (((now - since) / COMES) as f32).clamp(0.0, 1.0);
        let go = toast.leaving.map_or(0.0, |at| (((now - at) / GOES) as f32).clamp(0.0, 1.0));
        let shown = (1.0 - (1.0 - come).powi(3)) * (1.0 - go);
        let rect = Rect::from_min_size(pos2(room.right() - EDGE - WIDTH, bottom - HEIGHT), vec2(WIDTH, HEIGHT));
        // the ones over it move down as one goes
        bottom -= (HEIGHT + GAP) * (1.0 - go);
        let place = rect.translate(vec2(if slides { (1.0 - shown) * 28.0 } else { 0.0 }, 0.0));
        let offer = toast.offer.as_ref().map(|offer| match offer {
            Offer::Reveal(_) => tl!("Show in Folder"),
            Offer::Export => tl!("Open Export"),
            Offer::Link(_) => tl!("Get It"),
        });
        let medium = brush.font(TypeRole::Body, Weight::Medium);
        let offer_wide = offer.map_or(0.0, |label| brush.width(label, medium.clone()) + 20.0);
        let close = Rect::from_center_size(place.right_center() - vec2(20.0, 0.0), Vec2::splat(24.0));
        let action = Rect::from_min_size(pos2(close.left() - offer_wide - 2.0, place.center().y - 14.0), vec2(offer_wide, 28.0));
        let from = place.min.to_vec2();
        let mut cards = vec![Card::new(close.translate(-from), tl!("Close"), "toast.close")];
        if let Some(label) = offer {
            cards.push(Card::new(action.translate(-from), label, "toast.action"));
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt(("toast", since.to_bits(), &toast.title)));
        let out = Board::new(&toast.title, place.size(), &cards).show_at(&mut child, place);
        let hovered = ui.rect_contains_pointer(place);

        let brush = brush.faded(shown);
        brush.shadow(place, 11.0, 4.0);
        brush.fill(place, 11.0, c.surface.raised);
        brush.edge(place, 11.0, 1.0, c.line.control_edge);
        let (icon, ink) = match toast.mood {
            Mood::Good => ("check", c.status.good.fg),
            Mood::Bad => ("warning", c.status.bad.fg),
            Mood::Plain => ("info", c.text.muted),
        };
        brush.icon(Rect::from_center_size(place.left_center() + vec2(24.0, 0.0), Vec2::splat(18.0)), icon, ink);
        let left = place.left() + 46.0;
        let wide = if offer.is_some() { action.left() } else { close.left() } - left - 8.0;
        let title = if toast.count > 1 { format!("{}  ({})", toast.title, toast.count) } else { toast.title.clone() };
        let middle = place.center().y;
        if toast.detail.is_empty() {
            brush.text(pos2(left, middle), Align2::LEFT_CENTER, &title, medium.clone(), c.text.normal, wide);
        } else {
            brush.text(pos2(left, middle - 1.0), Align2::LEFT_BOTTOM, &title, medium.clone(), c.text.normal, wide);
            brush.text(pos2(left, middle + 3.0), Align2::LEFT_TOP, &toast.detail, brush.font(TypeRole::Caption, Weight::Regular), c.text.muted, wide);
        }
        cross(&brush, close.center(), mix(c.text.faint, c.text.normal, out.lit[0].hover));
        if let Some(label) = offer {
            if out.lit[1].hover > 0.0 {
                brush.faded(out.lit[1].hover).fill(action, 7.0, c.state.hover);
            }
            brush.text(action.center(), Align2::CENTER_CENTER, label, medium, c.accent.text, offer_wide);
        }
        for (card, lit) in cards.iter().zip(&out.lit) {
            if lit.focused {
                brush.ring(card.rect.translate(from).shrink(1.0), 7.0);
            }
        }

        if out.picked == Some(1) {
            taken = toast.offer.clone();
        }
        if hovered {
            toast.until = toast.until.max(now + 2.0);
        }
        if toast.leaving.is_none() && (out.picked.is_some() || now >= toast.until) {
            toast.leaving = Some(now);
        }
        if come < 1.0 || toast.leaving.is_some() {
            wake = 0.0;
        } else {
            wake = wake.min(toast.until - now);
        }
    }
    app.toasts.0.retain(|toast| toast.leaving.is_none_or(|at| now - at < GOES));
    if wake == 0.0 {
        ctx.request_repaint();
    } else if wake.is_finite() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wake.max(0.01)));
    }
    match taken {
        Some(Offer::Reveal(path)) => request_open(&ctx, OpenRequest::Reveal(path.into())),
        Some(Offer::Export) => app.set_mode(crate::state::Mode::Export),
        Some(Offer::Link(url)) => request_open(&ctx, OpenRequest::url(url, true)),
        None => {}
    }
}

fn cross(brush: &Brush, at: Pos2, ink: egui::Color32) {
    let line = egui::Stroke::new(1.5, ink);
    let a = 4.0;
    brush.painter.line_segment([at + vec2(-a, -a), at + vec2(a, a)], line);
    brush.painter.line_segment([at + vec2(-a, a), at + vec2(a, -a)], line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_that_ends_with_a_file_offers_its_folder() {
        let toast = Toast::of_status("Project saved to /films/Goa trip/Goa.cutkala");
        assert_eq!((toast.title.as_str(), toast.detail.as_str()), ("Project saved", "Goa.cutkala"));
        assert_eq!(toast.offer, Some(Offer::Reveal("/films/Goa trip/Goa.cutkala".into())));
        for whole in ["Added to the export queue", "Could not open /films/a.mov: unsupported codec"] {
            let toast = Toast::of_status(whole);
            assert_eq!((toast.title.as_str(), &toast.offer), (whole, &None));
        }
    }

    #[test]
    fn the_same_message_is_counted_and_only_a_few_stand_at_once() {
        let mut toasts = Toasts::default();
        toasts.push(Toast::new(Mood::Bad, "It failed").detail("first"));
        toasts.push(Toast::new(Mood::Bad, "It failed").detail("second"));
        assert_eq!((toasts.0.len(), toasts.0[0].count, toasts.0[0].detail.as_str()), (1, 2, "second"));
        for n in 0..5 {
            toasts.push(Toast::new(Mood::Good, format!("Film {n} is ready")));
        }
        assert_eq!(toasts.0.len(), MOST);
        assert_eq!(toasts.0[MOST - 1].title, "Film 4 is ready", "the newest stays");
    }
}
