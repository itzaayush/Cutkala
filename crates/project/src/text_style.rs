//! Ready-made animated titles, described rather than drawn.
//!
//! A [`TextStyle`] is a stack of rows (words, bars) with a place in the picture, a movement and the
//! *roles* of its colours and fonts ([`Ink`], [`Cut`]). The engine turns it into the layers of a
//! graphic clip for a theme and a frame size, so one description serves 9:16 and 16:9 and every
//! theme. Sizes are shares of the picture's shorter side; paddings and outlines are in em.
//!
//! What a layer took from the theme is kept in the clip's template controls as [`Roles`], so a
//! placed title can change its theme later without losing what the user changed by hand.

use crate::text_theme::Ink;

pub const SECTIONS: &[&str] =
    &["Titles", "Hooks", "Captions", "Lower Thirds", "Quotes", "Lists & Steps", "Calls to Action", "Numbers & Dates", "Chapters", "Minimal"];

/// Marks a clip's template link as one of these titles: `text:<style>:<theme>`.
pub const LINK: &str = "text:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    Heading,
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Top,
    Middle,
    /// Low in the picture, where captions sit.
    Captions,
    /// At the bottom of the part Instagram leaves free.
    Bottom,
}

/// How words come in, leave and keep moving: indices of the lists in [`crate::text_motion`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phase {
    pub kind: u32,
    pub by: u32,
    pub seconds: f64,
    pub spread: f64,
    pub order: u32,
    pub ease: u32,
    pub amount: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keep {
    pub kind: u32,
    pub by: u32,
    pub speed: f64,
    pub amount: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    None,
    Soft,
    /// A hard offset shadow in an accent.
    Hard,
    /// A glow in the accent colour.
    Glow,
}

/// A box behind the words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plate {
    pub ink: Ink,
    /// In em.
    pub pad: f64,
    pub opacity: f64,
    /// Index into [`crate::graphic::BACKGROUND_FIT_OPTS`].
    pub fit: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub name: &'static str,
    pub sample: &'static str,
    pub cut: Cut,
    pub size: f64,
    pub ink: Ink,
    pub gradient: Option<(Ink, Ink)>,
    pub plate: Option<Plate>,
    /// Outline colour and width in em. Without a fill only the outline shows.
    pub outline: Option<(Ink, f64)>,
    pub hollow: bool,
    pub shade: Shade,
    pub caps: Option<bool>,
    /// Added to the theme's letter spacing.
    pub spacing: f64,
    /// Extra width of spaces in 1/1000 em.
    pub gaps: f64,
    /// Extra line distance in em.
    pub leading: f64,
    pub opacity: f64,
    pub underline: bool,
    pub enter: Phase,
    pub leave: Phase,
    pub keep: Option<Keep>,
    /// Index into [`crate::text_motion::HIGHLIGHT_OPTS`].
    pub highlight: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Words(Box<Words>),
    /// A line or block: width and height as shares of the shorter side. Width 0 = the whole column.
    Bar {
        width: f64,
        height: f64,
        ink: Ink,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Distance from the row above, as a share of the shorter side.
    pub gap: f64,
    pub kind: RowKind,
}

/// A panel behind the whole stack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub ink: Ink,
    /// As a share of the shorter side.
    pub pad: f64,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub id: &'static str,
    pub name: &'static str,
    pub section: &'static str,
    /// Other words to find it by.
    pub about: &'static str,
    pub seconds: f64,
    pub place: Place,
    /// Index into [`crate::graphic::ALIGN_OPTS`].
    pub align: u32,
    /// Widest line as a share of the shorter side.
    pub width: f64,
    pub rows: Vec<Row>,
    pub card: Option<Card>,
    /// A bar down the left of the stack.
    pub side: Option<Ink>,
}

impl TextStyle {
    pub fn words(&self) -> impl Iterator<Item = &Words> {
        self.rows.iter().filter_map(|row| match &row.kind {
            RowKind::Words(words) => Some(&**words),
            RowKind::Bar { .. } => None,
        })
    }
}

/// What a placed layer takes from its theme, written into the id of its template control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Roles {
    pub cut: Option<Cut>,
    pub fill: Option<Ink>,
    pub plate: Option<Ink>,
    pub outline: Option<Ink>,
    pub shadow: Option<Ink>,
    pub lit: Option<Ink>,
    pub gradient: Option<(Ink, Ink)>,
    /// The layer sets its own capitals.
    pub caps: bool,
    /// Letter spacing on top of the theme's.
    pub spacing: i32,
}

impl Roles {
    /// `<uid>-heading-fill_text-plate_accent…`.
    pub fn id(&self, uid: u64) -> String {
        let mut id = uid.to_string();
        match self.cut {
            Some(Cut::Heading) => id += "-heading",
            Some(Cut::Body) => id += "-body",
            None => {}
        }
        for (name, ink) in [("fill", self.fill), ("plate", self.plate), ("outline", self.outline), ("shadow", self.shadow), ("lit", self.lit)] {
            if let Some(ink) = ink {
                id += &format!("-{name}_{}", ink.name());
            }
        }
        if let Some((a, b)) = self.gradient {
            id += &format!("-from_{}-to_{}", a.name(), b.name());
        }
        if self.caps {
            id += "-caps";
        }
        if self.spacing != 0 {
            id += &format!("-space_{}", if self.spacing < 0 { format!("m{}", -self.spacing) } else { self.spacing.to_string() });
        }
        id
    }

    pub fn parse(id: &str) -> Option<Roles> {
        let mut parts = id.split('-');
        parts.next()?.parse::<u64>().ok()?;
        let mut roles = Roles::default();
        let (mut from, mut to) = (None, None);
        for part in parts {
            match part.split_once('_') {
                None => match part {
                    "heading" => roles.cut = Some(Cut::Heading),
                    "body" => roles.cut = Some(Cut::Body),
                    "caps" => roles.caps = true,
                    _ => return None,
                },
                Some(("space", n)) => roles.spacing = n.strip_prefix('m').map_or_else(|| n.parse().ok(), |n| n.parse::<i32>().ok().map(|n| -n))?,
                Some((name, ink)) => {
                    let ink = Some(Ink::from_name(ink)?);
                    match name {
                        "fill" => roles.fill = ink,
                        "plate" => roles.plate = ink,
                        "outline" => roles.outline = ink,
                        "shadow" => roles.shadow = ink,
                        "lit" => roles.lit = ink,
                        "from" => from = ink,
                        "to" => to = ink,
                        _ => return None,
                    }
                }
            }
        }
        roles.gradient = from.zip(to);
        Some(roles)
    }
}

const FADE: u32 = 1;
const RISE: u32 = 2;
const DROP: u32 = 3;
const FROM_LEFT: u32 = 4;
const FROM_RIGHT: u32 = 5;
const REVEAL_UP: u32 = 6;
const REVEAL_DOWN: u32 = 7;
const POP: u32 = 8;
const ZOOM_OUT: u32 = 9;
const BLUR: u32 = 10;
const TYPE: u32 = 11;
const TWIST: u32 = 12;
const SPREAD: u32 = 13;
const STRETCH: u32 = 14;
const SCATTER: u32 = 15;

const LETTER: u32 = 0;
const WORD: u32 = 1;
const LINE: u32 = 2;
const ALL: u32 = 3;

const SMOOTH: u32 = 0;
const SNAPPY: u32 = 1;
const GENTLE: u32 = 2;
const SPRING: u32 = 3;
const BOUNCE: u32 = 4;
const LINEAR: u32 = 5;

const FROM_MIDDLE: u32 = 2;
const RANDOM: u32 = 4;

const FLOAT: u32 = 1;
const WAVE: u32 = 2;
const PULSE: u32 = 3;
const WIGGLE: u32 = 4;
const FLICKER: u32 = 6;

const LIT_COLOUR: u32 = 1;
const LIT_BOX: u32 = 2;
const LIT_GROW: u32 = 3;
const LIT_COLOUR_GROW: u32 = 4;
const LIT_LINE: u32 = 5;

const LEFT: u32 = 0;
const CENTRE: u32 = 1;

const EACH_LINE: u32 = 1;
const EACH_WORD: u32 = 2;
const SNUG: u32 = 3;

fn words(name: &'static str, sample: &'static str, cut: Cut, size: f64) -> Words {
    Words {
        name,
        sample,
        cut,
        size,
        ink: Ink::Text,
        gradient: None,
        plate: None,
        outline: None,
        hollow: false,
        shade: Shade::Soft,
        caps: None,
        spacing: 0.0,
        gaps: 0.0,
        leading: 0.0,
        opacity: 100.0,
        underline: false,
        enter: Phase { kind: RISE, by: WORD, seconds: 0.7, spread: 60.0, order: 0, ease: SMOOTH, amount: 100.0 },
        leave: Phase { kind: FADE, by: ALL, seconds: 0.35, spread: 0.0, order: 0, ease: SMOOTH, amount: 100.0 },
        keep: None,
        highlight: 0,
    }
}

fn title(sample: &'static str, size: f64) -> Words {
    words("Title", sample, Cut::Heading, size)
}

fn small(name: &'static str, sample: &'static str, size: f64) -> Words {
    words(name, sample, Cut::Body, size).enter(FADE, ALL, 0.9, 0.0, GENTLE)
}

impl Words {
    fn ink(self, ink: Ink) -> Words {
        Words { ink, ..self }
    }
    fn enter(mut self, kind: u32, by: u32, seconds: f64, spread: f64, ease: u32) -> Words {
        self.enter = Phase { kind, by, seconds, spread, ease, ..self.enter };
        self
    }
    fn leave(mut self, kind: u32, by: u32, seconds: f64) -> Words {
        self.leave = Phase { kind, by, seconds, spread: if by == ALL { 0.0 } else { 40.0 }, ..self.leave };
        self
    }
    fn strength(mut self, amount: f64) -> Words {
        self.enter.amount = amount;
        self
    }
    fn order(mut self, order: u32) -> Words {
        self.enter.order = order;
        self
    }
    fn keep(self, kind: u32, by: u32, speed: f64, amount: f64) -> Words {
        Words { keep: Some(Keep { kind, by, speed, amount }), ..self }
    }
    fn lit(self, highlight: u32) -> Words {
        Words { highlight, ..self }
    }
    fn plate(self, ink: Ink, words: Ink, pad: f64, fit: u32) -> Words {
        Words { ink: words, plate: Some(Plate { ink, pad, opacity: 100.0, fit }), shade: Shade::None, ..self }
    }
    fn glass(mut self, opacity: f64) -> Words {
        if let Some(plate) = &mut self.plate {
            plate.opacity = opacity;
        }
        self
    }
    fn outline(self, ink: Ink, width: f64) -> Words {
        Words { outline: Some((ink, width)), ..self }
    }
    fn hollow(self, ink: Ink, width: f64) -> Words {
        Words { outline: Some((ink, width)), hollow: true, shade: Shade::None, ..self }
    }
    fn gradient(self, from: Ink, to: Ink) -> Words {
        Words { gradient: Some((from, to)), ..self }
    }
    fn shade(self, shade: Shade) -> Words {
        Words { shade, ..self }
    }
    fn caps(self, on: bool) -> Words {
        Words { caps: Some(on), ..self }
    }
    fn spacing(self, spacing: f64) -> Words {
        Words { spacing, ..self }
    }
    fn gaps(self, gaps: f64) -> Words {
        Words { gaps, ..self }
    }
    fn leading(self, leading: f64) -> Words {
        Words { leading, ..self }
    }
    fn faint(self, opacity: f64) -> Words {
        Words { opacity, ..self }
    }
    fn underlined(self) -> Words {
        Words { underline: true, ..self }
    }
    fn row(self, gap: f64) -> Row {
        Row { gap, kind: RowKind::Words(Box::new(self)) }
    }
}

fn bar(gap: f64, width: f64, height: f64, ink: Ink) -> Row {
    Row { gap, kind: RowKind::Bar { width, height, ink } }
}

/// The built-in styles, by section.
pub fn builtin_styles() -> Vec<TextStyle> {
    use Ink::{Accent, Bright, OnAccent, OnCard, OnSurface, Second, Surface, Text};
    let mut all = Vec::new();
    let mut add = |section: &'static str,
                   id: &'static str,
                   name: &'static str,
                   about: &'static str,
                   place: Place,
                   align: u32,
                   width: f64,
                   seconds: f64,
                   rows: Vec<Row>| {
        all.push(TextStyle { id, name, section, about, seconds, place, align, width, rows, card: None, side: None });
    };
    let s = "Titles";
    add(
        s,
        "title-reveal",
        "Reveal",
        "clean opening title",
        Place::Middle,
        CENTRE,
        1.4,
        4.0,
        vec![
            title("A Slow Morning", 0.115).enter(REVEAL_UP, LETTER, 0.9, 70.0, SMOOTH).leave(REVEAL_DOWN, LETTER, 0.5).row(0.0),
            small("Subtitle", "one day in the hills", 0.042).row(0.03),
        ],
    );
    add(
        s,
        "title-soft-blur",
        "Soft Blur",
        "cinematic dreamy focus",
        Place::Middle,
        CENTRE,
        1.4,
        5.0,
        vec![title("Where the Road Ends", 0.11).enter(BLUR, LETTER, 1.4, 60.0, GENTLE).leave(BLUR, ALL, 0.6).row(0.0)],
    );
    add(
        s,
        "title-big-stack",
        "Big Stack",
        "poster huge bold two lines",
        Place::Middle,
        LEFT,
        1.2,
        4.0,
        vec![
            title("Big City", 0.19).enter(REVEAL_UP, WORD, 0.8, 50.0, SNAPPY).leading(-0.12).row(0.0),
            title("Small Budget", 0.10).ink(Bright).enter(FROM_LEFT, WORD, 0.9, 40.0, SNAPPY).row(0.015),
        ],
    );
    add(
        s,
        "title-two-tone",
        "Two Tone",
        "gradient colour bright",
        Place::Middle,
        CENTRE,
        1.3,
        4.0,
        vec![title("Make It Glow", 0.13).gradient(Bright, Second).enter(RISE, LETTER, 0.9, 65.0, SPRING).row(0.0)],
    );
    add(
        s,
        "title-outline",
        "Outline",
        "hollow stroke travel poster",
        Place::Middle,
        CENTRE,
        1.4,
        4.0,
        vec![
            title("Himachal", 0.17).hollow(Text, 0.024).enter(FADE, LETTER, 1.0, 70.0, GENTLE).order(RANDOM).row(0.0),
            title("in Five Days", 0.075).ink(Bright).enter(REVEAL_UP, WORD, 0.8, 40.0, SMOOTH).row(0.012),
        ],
    );
    add(
        s,
        "title-card",
        "On a Card",
        "panel box surface",
        Place::Middle,
        CENTRE,
        0.95,
        4.0,
        vec![
            small("Small Line", "Episode one", 0.036).ink(OnCard).spacing(60.0).caps(true).shade(Shade::None).row(0.0),
            title("The First Cut", 0.09).ink(OnSurface).shade(Shade::None).enter(RISE, WORD, 0.7, 50.0, SMOOTH).row(0.02),
        ],
    );
    add(
        s,
        "title-wide",
        "Wide Letters",
        "cinema film spaced",
        Place::Middle,
        CENTRE,
        1.5,
        5.0,
        vec![
            title("The Journey", 0.075).caps(true).spacing(260.0).enter(SPREAD, LETTER, 1.8, 0.0, GENTLE).strength(45.0).leave(FADE, ALL, 0.7).row(0.0),
            bar(0.035, 0.14, 0.003, Accent),
            small("Subtitle", "a film by you", 0.034).spacing(80.0).row(0.035),
        ],
    );

    add(
        s,
        "title-lockup",
        "Small over Big",
        "two sizes lockup trendy",
        Place::Middle,
        CENTRE,
        1.3,
        4.5,
        vec![
            small("Small Line", "the art of", 0.05).enter(FADE, LETTER, 0.8, 50.0, GENTLE).row(0.0),
            title("Slow Living", 0.145).enter(BLUR, LETTER, 1.2, 55.0, SMOOTH).leave(BLUR, ALL, 0.5).row(0.0),
        ],
    );

    let s = "Hooks";
    add(
        s,
        "hook-stop",
        "Stop Scrolling",
        "loud viral start",
        Place::Top,
        CENTRE,
        1.0,
        3.0,
        vec![title("Stop doing this", 0.125).caps(true).enter(POP, WORD, 0.5, 60.0, SPRING).outline(Surface, 0.05).lit(LIT_COLOUR).row(0.0)],
    );
    add(
        s,
        "hook-highlight",
        "Marker",
        "highlighter boxes each line",
        Place::Top,
        CENTRE,
        1.0,
        3.0,
        vec![title("3 things I wish I knew", 0.088).plate(Accent, OnAccent, 0.16, EACH_LINE).enter(FROM_LEFT, LINE, 0.5, 50.0, SNAPPY).leading(0.18).row(0.0)],
    );
    add(
        s,
        "hook-question",
        "Question",
        "ask curious",
        Place::Top,
        CENTRE,
        1.0,
        3.0,
        vec![
            small("Small Line", "Be honest", 0.046).ink(Bright).enter(DROP, ALL, 0.4, 0.0, SMOOTH).row(0.0),
            title("Would you try this?", 0.105).enter(RISE, WORD, 0.55, 65.0, SPRING).keep(FLOAT, WORD, 0.4, 70.0).row(0.012),
        ],
    );
    add(
        s,
        "hook-slam",
        "Slam",
        "zoom impact heavy",
        Place::Middle,
        CENTRE,
        1.05,
        2.5,
        vec![title("Wait for it", 0.16).caps(true).enter(ZOOM_OUT, WORD, 0.45, 60.0, SNAPPY).leave(ZOOM_OUT, ALL, 0.25).leading(-0.1).row(0.0)],
    );
    add(
        s,
        "hook-comic",
        "Offset Shadow",
        "comic fun hard shadow",
        Place::Top,
        CENTRE,
        1.0,
        3.0,
        vec![title("This changed everything", 0.105).shade(Shade::Hard).enter(TWIST, WORD, 0.6, 60.0, SPRING).row(0.0)],
    );
    add(
        s,
        "hook-pov",
        "POV Note",
        "casual instagram native box",
        Place::Top,
        CENTRE,
        0.9,
        3.5,
        vec![
            small("Text", "POV: you finally booked the trip", 0.052)
                .plate(Surface, OnSurface, 0.32, EACH_LINE)
                .enter(POP, ALL, 0.35, 0.0, SPRING)
                .leading(0.2)
                .row(0.0),
        ],
    );

    add(
        s,
        "hook-one-word",
        "One Big Word",
        "secret nobody tells huge accent",
        Place::Top,
        CENTRE,
        1.0,
        3.0,
        vec![
            small("Small Line", "Nobody tells you", 0.056).enter(RISE, WORD, 0.5, 50.0, SMOOTH).row(0.0),
            title("this", 0.23).ink(Bright).caps(true).enter(STRETCH, LETTER, 0.8, 45.0, SPRING).leading(-0.1).row(0.004),
        ],
    );

    let s = "Captions";
    add(
        s,
        "caption-pop",
        "Pop",
        "words colour grow viral",
        Place::Captions,
        CENTRE,
        0.88,
        3.0,
        vec![
            title("say it one word at a time", 0.078)
                .caps(true)
                .outline(Surface, 0.055)
                .enter(POP, WORD, 0.25, 40.0, SPRING)
                .leave(0, ALL, 0.1)
                .lit(LIT_COLOUR_GROW)
                .row(0.0),
        ],
    );
    add(
        s,
        "caption-box",
        "Word Box",
        "words box behind",
        Place::Captions,
        CENTRE,
        0.88,
        3.0,
        vec![title("the box follows your voice", 0.068).enter(FADE, ALL, 0.15, 0.0, SMOOTH).leave(0, ALL, 0.1).lit(LIT_BOX).leading(0.12).row(0.0)],
    );
    add(
        s,
        "caption-clean",
        "Clean",
        "simple subtitle colour",
        Place::Captions,
        CENTRE,
        0.88,
        3.0,
        vec![small("Text", "clear captions that stay out of the way", 0.052).enter(FADE, ALL, 0.15, 0.0, SMOOTH).leave(0, ALL, 0.1).lit(LIT_COLOUR).row(0.0)],
    );
    add(
        s,
        "caption-panel",
        "Dark Panel",
        "subtitle box readable",
        Place::Captions,
        CENTRE,
        0.84,
        3.0,
        vec![
            small("Text", "easy to read on any footage", 0.05)
                .plate(Surface, OnSurface, 0.3, EACH_LINE)
                .glass(88.0)
                .leading(0.22)
                .enter(FADE, ALL, 0.15, 0.0, SMOOTH)
                .leave(0, ALL, 0.1)
                .lit(LIT_COLOUR)
                .row(0.0),
        ],
    );
    add(
        s,
        "caption-line",
        "Underline",
        "words underline elegant",
        Place::Captions,
        CENTRE,
        0.88,
        3.0,
        vec![title("quiet words with a line", 0.064).enter(FADE, WORD, 0.3, 40.0, SMOOTH).leave(0, ALL, 0.1).lit(LIT_LINE).row(0.0)],
    );
    add(
        s,
        "caption-bounce",
        "Bounce",
        "words grow playful",
        Place::Captions,
        CENTRE,
        0.88,
        3.0,
        vec![
            title("every word gets a bounce", 0.075)
                .ink(Bright)
                .outline(Surface, 0.05)
                .enter(RISE, WORD, 0.35, 40.0, BOUNCE)
                .leave(0, ALL, 0.1)
                .lit(LIT_GROW)
                .row(0.0),
        ],
    );

    let s = "Lower Thirds";
    add(
        s,
        "lower-clean",
        "Name & Role",
        "person introduction interview",
        Place::Bottom,
        LEFT,
        0.9,
        5.0,
        vec![
            title("Aarav Mehta", 0.062).enter(REVEAL_UP, WORD, 0.6, 40.0, SMOOTH).row(0.0),
            small("Role", "Travel filmmaker", 0.036).ink(Bright).enter(FROM_LEFT, ALL, 0.7, 0.0, SMOOTH).row(0.008),
        ],
    );
    add(
        s,
        "lower-slab",
        "Colour Block",
        "person box label news",
        Place::Bottom,
        LEFT,
        0.9,
        5.0,
        vec![
            title("Priya Sharma", 0.056)
                .plate(Accent, OnAccent, 0.26, EACH_LINE)
                .enter(FROM_LEFT, LINE, 0.5, 0.0, SNAPPY)
                .leave(FROM_LEFT, LINE, 0.35)
                .row(0.0),
            small("Role", "Chef and founder", 0.034)
                .plate(Surface, OnSurface, 0.3, EACH_LINE)
                .enter(FROM_LEFT, LINE, 0.75, 0.0, SNAPPY)
                .leave(FROM_LEFT, LINE, 0.3)
                .row(0.034),
        ],
    );
    add(
        s,
        "lower-place",
        "Location",
        "place pin travel city",
        Place::Bottom,
        LEFT,
        0.9,
        4.0,
        vec![
            small("Small Line", "Filmed in", 0.03).ink(Bright).caps(true).spacing(120.0).row(0.0),
            title("Spiti Valley, India", 0.06).enter(TYPE, LETTER, 0.9, 100.0, LINEAR).row(0.008),
        ],
    );

    add(
        s,
        "lower-line",
        "Name & Line",
        "person simple rule elegant",
        Place::Bottom,
        LEFT,
        0.9,
        5.0,
        vec![
            title("Meera Joshi", 0.062).enter(FADE, LETTER, 0.9, 60.0, GENTLE).row(0.0),
            bar(0.016, 0.16, 0.003, Accent),
            small("Role", "Potter, Jaipur", 0.034).row(0.018),
        ],
    );
    add(
        s,
        "lower-handle",
        "Handle",
        "instagram username social tag pill",
        Place::Bottom,
        LEFT,
        0.9,
        4.0,
        vec![
            small("Handle", "@yourname", 0.044)
                .plate(Surface, OnSurface, 0.42, EACH_LINE)
                .glass(86.0)
                .enter(FROM_LEFT, ALL, 0.6, 0.0, SPRING)
                .leave(FROM_LEFT, ALL, 0.35)
                .row(0.0),
        ],
    );

    let s = "Quotes";
    add(
        s,
        "quote-serif",
        "Quiet Quote",
        "saying thought elegant",
        Place::Middle,
        CENTRE,
        1.1,
        5.0,
        vec![
            title("Go slowly, and you will see more", 0.08).enter(BLUR, WORD, 1.6, 75.0, GENTLE).leave(BLUR, ALL, 0.6).leading(0.06).row(0.0),
            bar(0.04, 0.08, 0.004, Accent),
            small("Name", "an old friend", 0.036).row(0.03),
        ],
    );
    add(
        s,
        "quote-lines",
        "Line by Line",
        "poem thought lines",
        Place::Middle,
        LEFT,
        1.0,
        5.0,
        vec![title("Start small.\nStart scared.\nJust start.", 0.095).enter(REVEAL_UP, LINE, 1.8, 65.0, SMOOTH).row(0.0)],
    );

    add(
        s,
        "quote-card",
        "Quote Card",
        "saying panel box testimonial review",
        Place::Middle,
        LEFT,
        0.88,
        5.0,
        vec![
            title("“Make the thing you would miss.”", 0.074).ink(OnSurface).shade(Shade::None).enter(RISE, LINE, 1.0, 55.0, SMOOTH).leading(0.06).row(0.0),
            small("Name", "someone wise", 0.034).ink(OnCard).shade(Shade::None).row(0.03),
        ],
    );
    add(
        s,
        "quote-lit",
        "Word by Word",
        "saying light walks karaoke",
        Place::Middle,
        LEFT,
        1.0,
        5.0,
        vec![title("You become what you practise", 0.1).enter(FADE, WORD, 0.8, 50.0, SMOOTH).lit(LIT_COLOUR).leading(0.02).row(0.0)],
    );

    let s = "Lists & Steps";
    add(
        s,
        "list-build",
        "Building List",
        "points bullets appear",
        Place::Middle,
        LEFT,
        0.95,
        5.0,
        vec![
            title("What to pack", 0.078).enter(REVEAL_UP, WORD, 0.6, 40.0, SMOOTH).row(0.0),
            bar(0.024, 0.1, 0.006, Accent),
            words("List", "One warm layer\nA spare battery\nLess than you think", Cut::Body, 0.05)
                .leading(0.35)
                .enter(RISE, LINE, 2.0, 70.0, SMOOTH)
                .row(0.032),
        ],
    );
    add(
        s,
        "step-number",
        "Step",
        "number tutorial how to",
        Place::Top,
        LEFT,
        0.95,
        4.0,
        vec![
            small("Step", "Step 1", 0.042).plate(Accent, OnAccent, 0.32, EACH_LINE).enter(POP, ALL, 0.4, 0.0, SPRING).row(0.0),
            title("Fold it once", 0.095).enter(RISE, WORD, 0.7, 50.0, SMOOTH).row(0.035),
        ],
    );
    add(
        s,
        "list-boxes",
        "Boxed List",
        "points boxes labels",
        Place::Middle,
        LEFT,
        0.95,
        5.0,
        vec![
            small("List", "1.  Shoot wide\n2.  Move slowly\n3.  Hold the ending", 0.054)
                .plate(Surface, OnSurface, 0.3, EACH_LINE)
                .leading(0.75)
                .enter(FROM_LEFT, LINE, 1.6, 65.0, SNAPPY)
                .row(0.0),
        ],
    );
    add(
        s,
        "list-versus",
        "Before / After",
        "compare versus two",
        Place::Top,
        CENTRE,
        1.0,
        4.0,
        vec![
            title("Before", 0.08).faint(70.0).enter(FROM_LEFT, ALL, 0.5, 0.0, SNAPPY).row(0.0),
            bar(0.02, 0.16, 0.005, Second),
            title("After", 0.115).ink(Bright).enter(FROM_RIGHT, ALL, 0.8, 0.0, SNAPPY).row(0.02),
        ],
    );

    let s = "Calls to Action";
    add(
        s,
        "cta-follow",
        "Follow",
        "subscribe button pill",
        Place::Bottom,
        CENTRE,
        0.95,
        3.5,
        vec![
            small("Text", "Follow for part 2", 0.052)
                .plate(Accent, OnAccent, 0.5, EACH_LINE)
                .enter(POP, ALL, 0.45, 0.0, SPRING)
                .keep(PULSE, ALL, 1.0, 70.0)
                .row(0.0),
        ],
    );
    add(
        s,
        "cta-save",
        "Save This",
        "bookmark share later",
        Place::Bottom,
        CENTRE,
        0.95,
        3.5,
        vec![
            title("Save this for later", 0.075).enter(RISE, WORD, 0.6, 50.0, SPRING).lit(LIT_LINE).row(0.0),
            small("Small Line", "you will need it", 0.038).row(0.014),
        ],
    );
    add(
        s,
        "cta-link",
        "Link in Bio",
        "website shop url",
        Place::Bottom,
        CENTRE,
        0.95,
        4.0,
        vec![
            small("Small Line", "Full guide", 0.038).row(0.0),
            title("Link in bio", 0.085).ink(Bright).underlined().enter(REVEAL_UP, LETTER, 0.7, 60.0, SMOOTH).keep(FLOAT, ALL, 0.5, 80.0).row(0.008),
        ],
    );
    add(
        s,
        "cta-swipe",
        "Swipe",
        "next arrow left",
        Place::Bottom,
        CENTRE,
        0.95,
        3.5,
        vec![small("Text", "Swipe to see how →", 0.052).enter(FROM_RIGHT, WORD, 0.6, 50.0, SNAPPY).keep(WAVE, WORD, 0.6, 50.0).row(0.0)],
    );
    add(
        s,
        "cta-comment",
        "Comment",
        "reply word tell me",
        Place::Bottom,
        CENTRE,
        0.95,
        4.0,
        vec![
            small("Small Line", "Want the recipe? Comment", 0.04).row(0.0),
            title("PASTA", 0.11).plate(Surface, OnSurface, 0.24, EACH_LINE).enter(TWIST, ALL, 0.6, 0.0, SPRING).keep(WIGGLE, ALL, 0.5, 50.0).row(0.045),
        ],
    );

    let s = "Numbers & Dates";
    add(
        s,
        "number-big",
        "Big Number",
        "statistic fact percent",
        Place::Middle,
        CENTRE,
        1.1,
        4.0,
        vec![title("87%", 0.26).ink(Bright).enter(STRETCH, LETTER, 0.7, 50.0, SPRING).row(0.0), small("Text", "of people never go back", 0.046).row(0.0)],
    );
    add(
        s,
        "number-price",
        "Price Tag",
        "money cost sale rupees",
        Place::Middle,
        CENTRE,
        1.0,
        3.5,
        vec![
            small("Small Line", "The whole trip", 0.042).row(0.0),
            title("₹12,500", 0.13).plate(Accent, OnAccent, 0.2, EACH_LINE).enter(DROP, ALL, 0.6, 0.0, BOUNCE).row(0.04),
        ],
    );
    add(
        s,
        "date-stamp",
        "Date",
        "day month calendar diary",
        Place::Top,
        LEFT,
        1.0,
        4.0,
        vec![
            title("14", 0.2).enter(REVEAL_UP, LETTER, 0.7, 40.0, SMOOTH).leading(-0.2).row(0.0),
            small("Month", "October 2026", 0.044).ink(Bright).caps(true).spacing(100.0).enter(REVEAL_UP, WORD, 0.9, 40.0, SMOOTH).row(0.0),
        ],
    );
    add(
        s,
        "date-day",
        "Day Counter",
        "vlog series challenge day",
        Place::Top,
        CENTRE,
        1.0,
        3.5,
        vec![title("Day 1", 0.13).enter(REVEAL_DOWN, LETTER, 0.6, 50.0, SNAPPY).lit(LIT_COLOUR).row(0.0), small("Text", "of cooking at home", 0.044).row(0.01)],
    );

    add(
        s,
        "number-clock",
        "Clock",
        "time hour morning vlog place",
        Place::Middle,
        CENTRE,
        1.1,
        4.0,
        vec![
            title("06:12", 0.19).enter(TYPE, LETTER, 0.8, 100.0, LINEAR).row(0.0),
            small("Place", "Varanasi, India", 0.04).ink(Bright).spacing(60.0).row(0.012),
        ],
    );

    let s = "Chapters";
    add(
        s,
        "chapter-line",
        "Chapter",
        "long video part section",
        Place::Middle,
        LEFT,
        1.3,
        4.0,
        vec![
            small("Number", "Chapter 1", 0.038).ink(Bright).caps(true).spacing(140.0).row(0.0),
            bar(0.026, 0.0, 0.003, Text),
            title("Leaving Home", 0.11).enter(REVEAL_UP, WORD, 0.9, 45.0, SMOOTH).leave(REVEAL_DOWN, WORD, 0.5).row(0.026),
        ],
    );
    add(
        s,
        "chapter-number",
        "Large Numeral",
        "long video part number",
        Place::Middle,
        CENTRE,
        1.3,
        4.0,
        vec![
            title("02", 0.24).hollow(Bright, 0.02).enter(FADE, LETTER, 1.0, 40.0, GENTLE).leading(-0.1).row(0.0),
            title("The Climb", 0.085).enter(BLUR, LETTER, 1.1, 60.0, SMOOTH).row(0.0),
        ],
    );
    add(
        s,
        "chapter-next",
        "Up Next",
        "long video coming preview",
        Place::Bottom,
        LEFT,
        1.0,
        4.0,
        vec![
            small("Small Line", "Up next", 0.036).plate(Accent, OnAccent, 0.3, EACH_LINE).enter(FROM_LEFT, ALL, 0.5, 0.0, SNAPPY).row(0.0),
            title("Finding the camp", 0.066).enter(FADE, WORD, 0.9, 50.0, SMOOTH).row(0.03),
        ],
    );

    add(
        s,
        "chapter-plate",
        "Name Plate",
        "long video part box panel",
        Place::Middle,
        CENTRE,
        1.2,
        4.0,
        vec![
            title("Day Three", 0.1).plate(Surface, OnSurface, 0.34, SNUG).enter(REVEAL_UP, LETTER, 0.8, 55.0, SMOOTH).leave(FADE, ALL, 0.4).row(0.0),
            small("Small Line", "the long way home", 0.04).row(0.034),
        ],
    );

    let s = "Minimal";
    add(
        s,
        "minimal-small",
        "Small & Calm",
        "tiny aesthetic simple",
        Place::Middle,
        CENTRE,
        0.9,
        4.0,
        vec![small("Text", "sunday, nowhere to be", 0.04).enter(FADE, LETTER, 1.6, 70.0, GENTLE).leave(FADE, ALL, 0.6).row(0.0)],
    );
    add(
        s,
        "minimal-corner",
        "Corner Note",
        "tiny label place",
        Place::Top,
        LEFT,
        0.8,
        4.0,
        vec![small("Text", "Goa, 6:12 am", 0.036).spacing(20.0).enter(TYPE, LETTER, 0.9, 100.0, LINEAR).row(0.0)],
    );
    add(
        s,
        "minimal-line",
        "Title & Line",
        "simple rule elegant",
        Place::Middle,
        CENTRE,
        1.2,
        4.5,
        vec![title("Notes on Light", 0.07).enter(FADE, WORD, 1.2, 50.0, GENTLE).row(0.0), bar(0.03, 0.22, 0.0025, Accent)],
    );
    add(
        s,
        "minimal-words",
        "Separate Words",
        "labels tags word boxes",
        Place::Middle,
        CENTRE,
        0.95,
        4.0,
        vec![
            small("Text", "less but better", 0.056)
                .plate(Surface, OnSurface, 0.2, EACH_WORD)
                .enter(RISE, WORD, 0.9, 65.0, SMOOTH)
                .leading(0.5)
                .gaps(290.0)
                .row(0.0),
        ],
    );
    add(
        s,
        "minimal-scatter",
        "Gathering",
        "letters fly random dreamy",
        Place::Middle,
        CENTRE,
        1.2,
        4.5,
        vec![title("All at once", 0.095).enter(SCATTER, LETTER, 1.5, 30.0, SMOOTH).order(FROM_MIDDLE).row(0.0)],
    );
    add(
        "Titles",
        "title-neon",
        "Neon Sign",
        "glow night light",
        Place::Middle,
        CENTRE,
        1.2,
        4.0,
        vec![title("Open Late", 0.13).shade(Shade::Glow).enter(FADE, LETTER, 0.8, 60.0, LINEAR).order(RANDOM).keep(FLICKER, ALL, 0.5, 35.0).row(0.0)],
    );

    for style in &mut all {
        match style.id {
            "lower-clean" | "quote-lines" => style.side = Some(Accent),
            "title-card" | "quote-card" => style.card = Some(Card { ink: Surface, pad: 0.065, opacity: 94.0 }),
            _ => {}
        }
    }
    all.sort_by_key(|style| SECTIONS.iter().position(|s| *s == style.section));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_motion::{BY_OPTS, EASE_OPTS, HIGHLIGHT_OPTS, LOOP_OPTS, MOVE_OPTS, ORDER_OPTS};

    #[test]
    fn the_styles_are_many_and_name_existing_movements() {
        let all = builtin_styles();
        assert!(all.len() >= 40, "{}", all.len());
        let ids: std::collections::BTreeSet<_> = all.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), all.len());
        for section in SECTIONS {
            assert!(all.iter().any(|s| s.section == *section), "{section}");
        }
        for style in &all {
            assert!(style.words().count() > 0 && (2.0..=6.0).contains(&style.seconds), "{}", style.id);
            for w in style.words() {
                for p in [w.enter, w.leave] {
                    assert!((p.kind as usize) < MOVE_OPTS.len() && (p.by as usize) < BY_OPTS.len());
                    assert!((p.order as usize) < ORDER_OPTS.len() && (p.ease as usize) < EASE_OPTS.len());
                }
                assert!(w.enter.seconds + w.leave.seconds < style.seconds * 0.7, "{}: no time to read", style.id);
                assert!(w.keep.is_none_or(|k| (k.kind as usize) < LOOP_OPTS.len()) && (w.highlight as usize) < HIGHLIGHT_OPTS.len());
            }
        }
    }

    #[test]
    fn roles_are_kept_in_an_id() {
        let roles = Roles {
            cut: Some(Cut::Heading),
            fill: Some(Ink::OnAccent),
            plate: Some(Ink::Accent),
            lit: Some(Ink::Lit),
            gradient: Some((Ink::Accent, Ink::Second)),
            caps: true,
            spacing: -30,
            ..Roles::default()
        };
        assert_eq!(Roles::parse(&roles.id(7)), Some(roles));
        assert_eq!(Roles::parse(&Roles::default().id(1)), Some(Roles::default()));
        assert_eq!(Roles::parse("slab_color"), None);
    }
}
