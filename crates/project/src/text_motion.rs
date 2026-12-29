//! Moving text: how the letters, words or lines of a title come in, go out, keep moving, and light
//! up one after another.
//!
//! The settings are ordinary parameters of the text layer ([`motion_params`]), so they save, undo,
//! copy and go into templates like the rest. [`TextMotion::of`] reads them, [`TextMotion::levels`]
//! says where one character is right now. Distances are in em (shares of the font size), so a
//! title moves the same at every size, and preview and export agree at every resolution.

use std::sync::Arc;

use filmcraft_time::Tick;

use crate::effect::{EffectInstance, ParamDef, ParamKind};
use crate::keyframe::ParamValue;

pub const BY_OPTS: &[&str] = &["Letter", "Word", "Line", "Whole Text"];
pub const ORDER_OPTS: &[&str] = &["First to Last", "Last to First", "From the Middle", "To the Middle", "Random"];
pub const EASE_OPTS: &[&str] = &["Smooth", "Snappy", "Gentle", "Spring", "Bounce", "Linear"];
/// Ways to come in and go out. The order is part of the project format: only append.
pub const MOVE_OPTS: &[&str] = &[
    "None",
    "Fade",
    "Rise",
    "Drop",
    "Slide from Left",
    "Slide from Right",
    "Reveal Up",
    "Reveal Down",
    "Pop",
    "Zoom Out",
    "Blur",
    "Type",
    "Twist",
    "Spread",
    "Stretch",
    "Scatter",
    "Custom",
];
pub const LOOP_OPTS: &[&str] = &["None", "Float", "Wave", "Pulse", "Wiggle", "Swing", "Flicker"];
pub const HIGHLIGHT_OPTS: &[&str] = &["Off", "Colour", "Box", "Grow", "Colour and Grow", "Underline"];

const CUSTOM: u32 = 16;

fn p(id: &'static str, label: &'static str, kind: ParamKind, default: ParamValue, animatable: bool, group: &'static str) -> ParamDef {
    ParamDef { id, label, kind, default, animatable, group: Some(group) }
}

fn float(id: &'static str, label: &'static str, default: f64, range: (f64, f64), unit: &'static str, decimals: u8, group: &'static str) -> ParamDef {
    let kind = ParamKind::Float { min: range.0, max: range.1, soft_min: range.0, soft_max: range.1, unit, decimals };
    p(id, label, kind, ParamValue::Float(default), false, group)
}

fn choice(id: &'static str, label: &'static str, options: &'static [&'static str], default: u32, group: &'static str) -> ParamDef {
    p(id, label, ParamKind::Choice(options), ParamValue::Choice(default), false, group)
}

/// The animation parameters of a text layer.
pub fn motion_params() -> Vec<ParamDef> {
    const I: &str = "Animate In";
    const O: &str = "Animate Out";
    const L: &str = "Keep Moving";
    const H: &str = "Highlight Words";
    const C: &str = "Custom Move";
    vec![
        choice("in_move", "In", MOVE_OPTS, 0, I),
        choice("in_by", "In By", BY_OPTS, 1, I),
        float("in_time", "In Time", 0.7, (0.05, 10.0), "s", 2, I),
        float("in_spread", "In One by One", 60.0, (0.0, 100.0), "%", 0, I),
        choice("in_order", "In Order", ORDER_OPTS, 0, I),
        choice("in_ease", "In Feel", EASE_OPTS, 0, I),
        float("in_amount", "In Strength", 100.0, (0.0, 300.0), "%", 0, I),
        choice("out_move", "Out", MOVE_OPTS, 0, O),
        choice("out_by", "Out By", BY_OPTS, 1, O),
        float("out_time", "Out Time", 0.5, (0.05, 10.0), "s", 2, O),
        float("out_spread", "Out One by One", 40.0, (0.0, 100.0), "%", 0, O),
        choice("out_order", "Out Order", ORDER_OPTS, 0, O),
        choice("out_ease", "Out Feel", EASE_OPTS, 0, O),
        float("out_amount", "Out Strength", 100.0, (0.0, 300.0), "%", 0, O),
        choice("loop_move", "Movement", LOOP_OPTS, 0, L),
        choice("loop_by", "Movement By", BY_OPTS, 0, L),
        float("loop_speed", "Movement Speed", 0.5, (0.05, 10.0), "/s", 2, L),
        float("loop_amount", "Movement Strength", 100.0, (0.0, 300.0), "%", 0, L),
        float("loop_spread", "Movement Ripple", 50.0, (0.0, 100.0), "%", 0, L),
        choice("highlight", "Highlight", HIGHLIGHT_OPTS, 0, H),
        p("highlight_color", "Highlight Color", ParamKind::Color, ParamValue::Color([1.0, 0.84, 0.04, 1.0]), true, H),
        p("custom_offset", "From Position", ParamKind::Point, ParamValue::Vec2(filmcraft_geom::Vec2::new(0.0, 60.0)), false, C),
        float("custom_scale", "From Scale", 100.0, (0.0, 1000.0), "%", 0, C),
        float("custom_rotation", "From Rotation", 0.0, (-720.0, 720.0), "°", 0, C),
        float("custom_opacity", "From Opacity", 0.0, (0.0, 100.0), "%", 0, C),
        float("custom_blur", "From Blur", 0.0, (0.0, 100.0), "%", 0, C),
        float("custom_spacing", "From Letter Spacing", 0.0, (-100.0, 400.0), "%", 0, C),
    ]
}

/// What moves together, from the finest to the coarsest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum By {
    Letter,
    Word,
    Line,
    All,
}

impl By {
    fn from_index(i: u32) -> By {
        [By::Letter, By::Word, By::Line, By::All].get(i as usize).copied().unwrap_or(By::All)
    }
}

/// Where a character stands in its text: `(index, count)` of its letter, word and line. Spaces
/// aren't counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub letter: (usize, usize),
    pub word: (usize, usize),
    pub line: (usize, usize),
}

impl Place {
    fn of(&self, by: By) -> (usize, usize) {
        match by {
            By::Letter => self.letter,
            By::Word => self.word,
            By::Line => self.line,
            By::All => (0, 1),
        }
    }
}

/// How a letter, word or line differs from its place at rest. Scale and rotation turn around the
/// middle of the unit's own box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// In em, y down.
    pub offset: [f32; 2],
    pub scale: [f32; 2],
    /// Degrees clockwise.
    pub rotation: f32,
    pub opacity: f32,
    /// Blur radius in em.
    pub blur: f32,
    /// Extra distance from the middle of the line, as a share of the distance at rest.
    pub spacing: f32,
    /// Show the unit only inside its own line's box, so it comes out from behind an edge.
    pub masked: bool,
}

impl Pose {
    pub const REST: Pose = Pose { offset: [0.0; 2], scale: [1.0; 2], rotation: 0.0, opacity: 1.0, blur: 0.0, spacing: 0.0, masked: false };

    pub fn at_rest(&self) -> bool {
        *self == Pose::REST
    }

    /// The pose a share `k` of the way from rest to `self`. `k` may leave 0..1: a spring overshoots.
    fn share(&self, k: f32) -> Pose {
        if k == 0.0 {
            return Pose::REST;
        }
        let toward = |rest: f32, v: f32| rest + (v - rest) * k;
        Pose {
            offset: self.offset.map(|v| v * k),
            scale: self.scale.map(|v| toward(1.0, v).max(0.0)),
            rotation: self.rotation * k,
            opacity: toward(1.0, self.opacity).clamp(0.0, 1.0),
            blur: (self.blur * k).max(0.0),
            spacing: self.spacing * k,
            masked: self.masked,
        }
    }
}

/// One way in or out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Phase {
    by: By,
    seconds: f64,
    spread: f64,
    order: u32,
    ease: u32,
    away: Pose,
    /// Characters appear at once, as when typing.
    steps: bool,
    /// Which way every unit flies when scattered.
    scatter: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Loop {
    kind: u32,
    by: By,
    speed: f64,
    amount: f32,
    spread: f64,
}

/// The movement of a text layer at one moment of its clip.
#[derive(Clone, Debug, PartialEq)]
pub struct TextMotion {
    enter: Option<Phase>,
    leave: Option<Phase>,
    keep: Option<Loop>,
    /// Index into [`HIGHLIGHT_OPTS`]; 0 = off.
    pub highlight: u32,
    pub highlight_color: [f32; 4],
    /// Seconds since the clip began, and the clip's length.
    at: f64,
    length: f64,
    /// When each word is said, in seconds of the source, and where the clip begins there.
    said: Option<Arc<[f32]>>,
    begins: f64,
}

impl TextMotion {
    /// The layer's movement `at` seconds into a clip of `length` seconds. None when the text stands
    /// still now, so it is drawn (and cached) like any other text.
    pub fn of(e: &EffectInstance, t: Tick, at: f64, length: f64) -> Option<TextMotion> {
        let m = Self::read(e, t, at, length)?;
        m.moving().then_some(m)
    }

    fn read(e: &EffectInstance, t: Tick, at: f64, length: f64) -> Option<TextMotion> {
        let on = |id: &str| e.params.get(id).is_some_and(|p| matches!(p.value, ParamValue::Choice(c) if c > 0));
        if !["in_move", "out_move", "loop_move", "highlight"].iter().any(|id| on(id)) {
            return None;
        }
        let def = crate::effect::find_effect(&e.effect);
        let value = |id: &str| match e.params.get(id) {
            Some(p) => p.value_at(t),
            None => def.and_then(|d| d.param(id)).map_or(ParamValue::Float(0.0), |d| d.default.clone()),
        };
        let num = |id: &str| value(id).as_f64().filter(|v| v.is_finite()).unwrap_or(0.0);
        let pick = |id: &str| match value(id) {
            ParamValue::Choice(c) => c,
            _ => 0,
        };
        let custom = || {
            let at = value("custom_offset").as_vec2().unwrap_or_default();
            Pose {
                offset: [at.x as f32 / 100.0, at.y as f32 / 100.0],
                scale: [num("custom_scale") as f32 / 100.0; 2],
                rotation: num("custom_rotation") as f32,
                opacity: num("custom_opacity") as f32 / 100.0,
                blur: num("custom_blur") as f32 / 100.0,
                spacing: num("custom_spacing") as f32 / 100.0,
                masked: false,
            }
        };
        let length = length.max(0.0);
        // A clip too short for both gives each its share.
        let (enter_time, leave_time) = (num("in_time").max(0.01), num("out_time").max(0.01));
        let (entering, leaving) = (on("in_move"), on("out_move"));
        let wanted = if entering { enter_time } else { 0.0 } + if leaving { leave_time } else { 0.0 };
        let fit = if wanted > length && wanted > 0.0 { length / wanted } else { 1.0 };
        let phase = |id: [&str; 6], seconds: f64| {
            let kind = pick(id[0]);
            Phase {
                by: By::from_index(pick(id[1])),
                seconds: seconds * fit,
                spread: (num(id[2]) / 100.0).clamp(0.0, 1.0),
                order: pick(id[3]),
                ease: pick(id[4]),
                away: if kind == CUSTOM { custom() } else { away(kind) }.share_amount((num(id[5]) / 100.0) as f32),
                steps: kind == 11,
                scatter: if kind == 15 { (num(id[5]) / 100.0) as f32 } else { 0.0 },
            }
        };
        Some(TextMotion {
            enter: entering.then(|| phase(["in_move", "in_by", "in_spread", "in_order", "in_ease", "in_amount"], enter_time)),
            leave: leaving.then(|| phase(["out_move", "out_by", "out_spread", "out_order", "out_ease", "out_amount"], leave_time)),
            keep: on("loop_move").then(|| Loop {
                kind: pick("loop_move"),
                by: By::from_index(pick("loop_by")),
                speed: num("loop_speed"),
                amount: (num("loop_amount") / 100.0) as f32,
                spread: num("loop_spread") / 100.0,
            }),
            highlight: pick("highlight").min(HIGHLIGHT_OPTS.len() as u32 - 1),
            highlight_color: value("highlight_color").as_color().unwrap_or([1.0; 4]),
            at,
            length,
            said: e.layer.as_ref().filter(|x| !x.said.is_empty()).map(|x| x.said.as_slice().into()),
            begins: 0.0,
        })
    }

    /// For a clip that begins `seconds` into its source.
    pub fn beginning(self, seconds: f64) -> TextMotion {
        TextMotion { begins: seconds, ..self }
    }

    fn moving(&self) -> bool {
        self.keep.is_some()
            || self.highlight > 0
            || self.enter.is_some_and(|p| self.at < p.seconds)
            || self.leave.is_some_and(|p| self.at > self.length - p.seconds)
    }

    /// The smallest pieces that anything moves or lights up on their own at any time of the clip.
    pub fn finest(&self) -> By {
        let moved = [self.enter.map(|p| p.by), self.leave.map(|p| p.by), self.keep.map(|l| l.by)];
        let lit = (self.highlight > 0).then_some(By::Word);
        moved.into_iter().chain([lit]).flatten().min().unwrap_or(By::All)
    }

    /// How far a character has arrived, or has yet to leave, 0 to 1: what stands behind the text
    /// fades with it, whichever way the text itself comes in.
    pub fn presence(&self, place: &Place) -> f32 {
        let part =
            |p: &Option<Phase>, since: f64| p.as_ref().map_or(1.0, |p| if p.steps { p.done(since, place).ceil() } else { smooth(p.done(since, place) * 1.8) });
        part(&self.enter, self.at).min(part(&self.leave, self.length - self.at)) as f32
    }

    /// Where a character is now: a pose for each thing that moves it, to be applied in this order.
    /// Those at rest are left out.
    pub fn levels(&self, place: &Place) -> impl Iterator<Item = (By, Pose)> + use<> {
        let mut out = [None; 3];
        if let Some(p) = &self.enter {
            out[0] = Some((p.by, p.pose(self.at, place)));
        }
        if let Some(p) = &self.leave {
            out[1] = Some((p.by, p.pose(self.length - self.at, place)));
        }
        if let Some(l) = &self.keep {
            out[2] = Some((l.by, l.pose(self.at, place)));
        }
        out.into_iter().flatten().filter(|(_, pose)| !pose.at_rest())
    }

    /// How brightly the word is lit, 0 to 1. The light goes to each word when it is said; without such
    /// times it walks over the words while the text stands, for as long on each as it has letters:
    /// `letters` are those before the word, in it, and in all, `word` is its place and their number.
    pub fn light(&self, letters: (usize, usize, usize), word: (usize, usize)) -> f32 {
        let (before, own, all) = letters;
        if self.highlight == 0 || own == 0 || all == 0 {
            return 0.0;
        }
        const TURN: f64 = 0.09;
        if let Some((from, to)) = self.said(word) {
            // it is there when the word begins, and gone when the next one is lit
            let near = |t: Option<f64>| t.map_or(1.0, |t| smooth((self.at + self.begins - t) / TURN + 1.0));
            return (near(from).min(1.0 - to.map_or(0.0, |t| near(Some(t))))) as f32;
        }
        let (from, to, place) = self.light_place(all);
        let turn = (TURN / (to - from) * all as f64).max(1e-6);
        let rise = if before == 0 { 1.0 } else { smooth((place - before as f64) / turn + 0.5) };
        let fall = if before + own >= all { 1.0 } else { 1.0 - smooth((place - (before + own) as f64) / turn + 0.5) };
        rise.min(fall) as f32
    }

    /// Whether the light is on its way out of the word rather than into it.
    pub fn light_leaves(&self, (before, own, all): (usize, usize, usize), word: (usize, usize)) -> bool {
        if let Some((from, to)) = self.said(word) {
            let now = self.at + self.begins;
            return to.is_some_and(|to| now > (from.unwrap_or(to - 0.2) + to) / 2.0);
        }
        self.light_place(all).2 > before as f64 + own as f64 / 2.0
    }

    /// When a word is said and when the next one is; the first and the last word have no such edge.
    fn said(&self, (word, words): (usize, usize)) -> Option<(Option<f64>, Option<f64>)> {
        let said = self.said.as_ref().filter(|said| said.len() == words)?;
        let at = |i: usize| said.get(i).map(|t| f64::from(*t));
        Some((at(word).filter(|_| word > 0), at(word + 1)))
    }

    /// When the light starts and ends, and how many letters it has passed.
    fn light_place(&self, all: usize) -> (f64, f64, f64) {
        let from = self.enter.map_or(0.0, |p| p.seconds * 0.5);
        let to = (self.length - self.leave.map_or(0.0, |p| p.seconds * 0.5)).max(from + 1e-3);
        (from, to, (self.at - from) / (to - from) * all as f64)
    }
}

impl Pose {
    fn share_amount(self, k: f32) -> Pose {
        Pose {
            offset: self.offset.map(|v| v * k),
            scale: self.scale.map(|v| (1.0 + (v - 1.0) * k).max(0.0)),
            rotation: self.rotation * k,
            blur: self.blur * k,
            spacing: self.spacing * k,
            ..self
        }
    }
}

/// Where the text comes from for each of [`MOVE_OPTS`].
fn away(kind: u32) -> Pose {
    let hidden = Pose { opacity: 0.0, ..Pose::REST };
    match kind {
        0 => Pose::REST,
        2 => Pose { offset: [0.0, 0.6], ..hidden },
        3 => Pose { offset: [0.0, -0.6], ..hidden },
        4 => Pose { offset: [-0.8, 0.0], ..hidden },
        5 => Pose { offset: [0.8, 0.0], ..hidden },
        6 => Pose { offset: [0.0, 1.25], masked: true, ..Pose::REST },
        7 => Pose { offset: [0.0, -1.25], masked: true, ..Pose::REST },
        8 => Pose { scale: [0.3; 2], ..hidden },
        9 => Pose { scale: [1.8; 2], ..hidden },
        10 => Pose { blur: 0.35, ..hidden },
        12 => Pose { offset: [0.0, 0.45], rotation: -35.0, scale: [0.7; 2], ..hidden },
        13 => Pose { spacing: 0.6, ..hidden },
        14 => Pose { scale: [1.0, 0.0], ..Pose::REST },
        _ => hidden,
    }
}

impl Phase {
    /// How much of its own time a character has had, 0 to 1. `since` is the time since the text
    /// began to come in, or that is left until it has gone.
    fn done(&self, since: f64, place: &Place) -> f64 {
        let (i, n) = place.of(self.by);
        let n = n.max(1);
        let own = self.seconds * (1.0 - self.spread * (n - 1) as f64 / n as f64);
        if since >= self.seconds {
            return 1.0;
        }
        let wait = if n > 1 { (self.seconds - own) * rank(i, n, self.order) } else { 0.0 };
        ((since - wait) / own.max(1e-6)).clamp(0.0, 1.0)
    }

    fn pose(&self, since: f64, place: &Place) -> Pose {
        let i = place.of(self.by).0;
        let done = self.done(since, place);
        if self.steps {
            return if done > 0.0 { Pose::REST } else { Pose { opacity: 0.0, ..Pose::REST } };
        }
        let k = 1.0 - ease(self.ease, done) as f32;
        let mut pose = self.away.share(k);
        if self.scatter != 0.0 {
            let (a, r) = (noise(i, 1), noise(i, 2));
            pose.offset = [a * 2.2 * self.scatter * k, r * 1.6 * self.scatter * k];
            pose.rotation = noise(i, 3) * 90.0 * self.scatter * k;
        }
        // Fading takes the first part of the way, so a spring's swing is seen.
        if self.away.opacity < 1.0 {
            pose.opacity = (self.away.opacity + (1.0 - self.away.opacity) * smooth(done * 1.8) as f32).clamp(0.0, 1.0);
        }
        if done >= 1.0 { Pose::REST } else { pose }
    }
}

impl Loop {
    fn pose(&self, at: f64, place: &Place) -> Pose {
        let (i, n) = place.of(self.by);
        let turn = at * self.speed - self.spread * i as f64 / if self.by == By::Letter { 8.0 } else { 3.0 };
        let wave = (turn * std::f64::consts::TAU).sin() as f32;
        let a = self.amount;
        let rest = Pose::REST;
        match self.kind {
            1 => Pose { offset: [0.0, wave * 0.05 * a], ..rest },
            2 => Pose { offset: [0.0, wave * 0.16 * a], ..rest },
            3 => Pose { scale: [(1.0 + wave * 0.06 * a).max(0.0); 2], ..rest },
            4 => {
                let step = (at * self.speed * 16.0).floor() as usize;
                let salt = step.wrapping_mul(31).wrapping_add(i.wrapping_mul(n.max(1) + 7));
                Pose { offset: [noise(salt, 4) * 0.025 * a, noise(salt, 5) * 0.025 * a], rotation: noise(salt, 6) * 2.5 * a, ..rest }
            }
            5 => Pose { rotation: wave * 7.0 * a, ..rest },
            6 => {
                let step = (at * self.speed * 24.0).floor() as usize;
                Pose { opacity: if noise(step.wrapping_mul(17).wrapping_add(i), 7) > 0.55 { (1.0 - 0.65 * a).clamp(0.0, 1.0) } else { 1.0 }, ..rest }
            }
            _ => rest,
        }
    }
}

/// When unit `i` of `n` has its turn, 0 (first) to 1 (last).
fn rank(i: usize, n: usize, order: u32) -> f64 {
    let last = (n - 1) as f64;
    let x = i.min(n - 1) as f64 / last;
    match order {
        1 => 1.0 - x,
        2 => (x - 0.5).abs() * 2.0,
        3 => 1.0 - (x - 0.5).abs() * 2.0,
        4 => {
            let key = |j: usize| (noise(j, 0), j);
            let mine = key(i);
            (0..n).filter(|&j| key(j) < mine).count() as f64 / last
        }
        _ => x,
    }
}

/// -1..1, the same for the same numbers on every computer.
fn noise(i: usize, salt: u64) -> f32 {
    let mut x = (i as u64).wrapping_add(salt << 40).wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u32 << 23) as f32 - 1.0
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The way from 0 to 1 for each of [`EASE_OPTS`].
pub fn ease(kind: u32, x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x == 0.0 || x == 1.0 {
        return x;
    }
    let left = 1.0 - x;
    match kind {
        0 => 1.0 - left.powi(3),
        1 => 1.0 - 2f64.powf(-10.0 * x) * left,
        2 => 0.5 - 0.5 * (std::f64::consts::PI * x).cos(),
        3 => 1.0 - (-6.0 * x).exp() * (x * 11.0).cos() * left.sqrt(),
        4 => {
            const N: f64 = 7.5625;
            const D: f64 = 2.75;
            let hop = |from: f64, up: f64| N * (x - from / D).powi(2) + up;
            if x < 1.0 / D {
                N * x * x
            } else if x < 2.0 / D {
                hop(1.5, 0.75)
            } else if x < 2.5 / D {
                hop(2.25, 0.9375)
            } else {
                hop(2.625, 0.984_375)
            }
        }
        _ => x,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphic::new_text_layer;
    use crate::keyframe::Param;

    fn layer(set: &[(&str, ParamValue)]) -> EffectInstance {
        let mut e = new_text_layer("one two", filmcraft_geom::Vec2::new(0.0, 0.0), 100.0);
        for (id, v) in set {
            e.params.insert((*id).to_string(), Param::new(v.clone()));
        }
        e
    }

    fn place(i: usize, n: usize) -> Place {
        Place { letter: (i, n), word: (i, n), line: (0, 1) }
    }

    fn pose(e: &EffectInstance, at: f64, length: f64, place: &Place) -> Option<Pose> {
        TextMotion::of(e, Tick::ZERO, at, length)?.levels(place).next().map(|(_, p)| p)
    }

    #[test]
    fn every_way_in_starts_hidden_and_ends_at_rest_and_out_mirrors_it() {
        for kind in 1..MOVE_OPTS.len() as u32 {
            for order in 0..ORDER_OPTS.len() as u32 {
                for ease in 0..EASE_OPTS.len() as u32 {
                    let e = layer(&[
                        ("in_move", ParamValue::Choice(kind)),
                        ("out_move", ParamValue::Choice(kind)),
                        ("in_order", ParamValue::Choice(order)),
                        ("in_ease", ParamValue::Choice(ease)),
                    ]);
                    for i in 0..5 {
                        let start = pose(&e, 0.0, 5.0, &place(i, 5)).unwrap_or(Pose::REST);
                        let hidden = start.opacity == 0.0 || start.masked || start.scale[1] == 0.0;
                        assert!(hidden, "{} is seen at the start: {start:?}", MOVE_OPTS[kind as usize]);
                        assert_eq!(pose(&e, 2.5, 5.0, &place(i, 5)), None);
                        let end = pose(&e, 5.0, 5.0, &place(i, 5)).unwrap_or(Pose::REST);
                        assert!(end.opacity == 0.0 || end.masked || end.scale[1] == 0.0);
                    }
                }
            }
        }
    }

    #[test]
    fn one_by_one_waits_and_a_short_clip_still_shows_everything() {
        let e = layer(&[("in_move", ParamValue::Choice(1)), ("in_spread", ParamValue::Float(100.0)), ("in_time", ParamValue::Float(1.0))]);
        let half = |i| pose(&e, 0.5, 5.0, &place(i, 4)).map_or(1.0, |p| p.opacity);
        assert_eq!((half(0), half(1)), (1.0, 1.0));
        assert_eq!((half(2), half(3)), (0.0, 0.0));
        let short = layer(&[("in_move", ParamValue::Choice(1)), ("out_move", ParamValue::Choice(1))]);
        let middle = 0.4 * 0.7 / 1.2;
        assert_eq!(pose(&short, middle, 0.4, &place(3, 4)), None);
    }

    #[test]
    fn still_text_has_no_motion() {
        assert!(TextMotion::of(&layer(&[]), Tick::ZERO, 0.0, 5.0).is_none());
        assert!(TextMotion::of(&layer(&[("in_move", ParamValue::Choice(2))]), Tick::ZERO, 2.0, 5.0).is_none());
    }

    #[test]
    fn one_word_is_lit_at_a_time_from_the_first_to_the_last() {
        let e = layer(&[("highlight", ParamValue::Choice(1))]);
        let words = [((0, 3, 10), (0, 3)), ((3, 4, 10), (1, 3)), ((7, 3, 10), (2, 3))];
        let lit = |at: f64| words.map(|(w, n)| TextMotion::of(&e, Tick::ZERO, at, 10.0).unwrap().light(w, n));
        assert_eq!(lit(0.0), [1.0, 0.0, 0.0]);
        assert_eq!(lit(5.0), [0.0, 1.0, 0.0]);
        assert_eq!(lit(10.0), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_caption_lights_every_word_when_it_is_said() {
        let mut e = layer(&[("highlight", ParamValue::Choice(1))]);
        e.layer = Some(Box::new(crate::graphic_design::LayerExtra { said: vec![0.1, 2.0, 2.4], ..Default::default() }));
        let words = [((0, 3, 10), (0, 3)), ((3, 4, 10), (1, 3)), ((7, 3, 10), (2, 3))];
        let lit = |at: f64, begins: f64| words.map(|(w, n)| TextMotion::of(&e, Tick::ZERO, at, 3.0).unwrap().beginning(begins).light(w, n).round());
        assert_eq!(lit(0.0, 0.0), [1.0, 0.0, 0.0]);
        assert_eq!(lit(1.8, 0.0), [1.0, 0.0, 0.0]);
        assert_eq!(lit(2.0, 0.0), [0.0, 1.0, 0.0]);
        assert_eq!(lit(2.4, 0.0), [0.0, 0.0, 1.0]);
        // the clip was cut at two seconds: the second half starts with the second word
        assert_eq!(lit(0.1, 2.0), [0.0, 1.0, 0.0]);
    }
}
