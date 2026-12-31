//! Cutkala under fingers. The gestures ([`gestures`]) move the timeline and the picture directly;
//! everything else gets the finger as a mouse, so every panel works as it is. A narrow window gets
//! the phone's layout ([`phone`]).
//!
//! On by itself on Android. `CUTKALA_TOUCH=1` turns it on elsewhere, to try it on a computer.

pub mod check;
pub mod device;
pub mod gestures;
pub(crate) mod phone;

use craft::behavior::{EditEvent, GestureId, Mixed};
use egui::{Event, LayerId, MouseWheelUnit, Pos2, Rect, Vec2, vec2};
use filmcraft_project::ClipId;
use filmcraft_time::Tick;
use serde_json::json;

use crate::FilmcraftApp;
use crate::dock::PanelKind;
use gestures::{Gestures, Out, Zone, nearest_edge};

/// How far beside a selected clip's edge a finger still takes the edge: with the edge in the
/// middle, 48 points across.
const EDGE_REACH: f32 = 24.0;
/// The fastest a list runs on after a flick, in points a second.
const FASTEST: f32 = 4000.0;
/// The least height of a button a finger presses, in points (48 dp).
const ROW: f32 = 48.0;
/// How far beside a control a press still counts for it.
const REACH: f32 = 14.0;
/// A window narrower than this, or lower than [`LOW`], gets the phone's layout.
const NARROW: f32 = 720.0;
const LOW: f32 = 500.0;

pub struct Touch {
    pub on: bool,
    gestures: Gestures,
    /// The frame whose input was translated last.
    frame: Option<u64>,
    later: Vec<Event>,
    /// Where the last pass drew the clips, and the picture.
    lanes: Option<(Rect, LayerId)>,
    picture: Option<(Rect, LayerId)>,
    /// The playhead while a finger or its momentum moves it, in seconds: finer than a frame.
    at: Option<f64>,
    fling: f32,
    told: f64,
    /// The layer two fingers size and turn: the clip, its scale and turn, and the gesture's id.
    hold: Option<(ClipId, f64, f64, u64)>,
    holds: u64,
    /// Whether the last pass had the phone's layout.
    pub(crate) phone_now: bool,
    /// The panel in the phone's sheet.
    pub sheet: Option<PanelKind>,
    sheet_at: Option<Rect>,
    /// How wide the timeline's column of track headers came out.
    pub(crate) header: f32,
    /// What the device can tell and do.
    pub host: device::Host,
    /// The device's check, while it runs or shows its result.
    pub check: Option<Box<check::Check>>,
    ease: device::Ease,
    looked: f64,
    /// The screen rate asked for last.
    rate: f32,
    /// The preview's resolution before heat lowered it.
    cool_res: Option<crate::state::PlaybackRes>,
    /// The frame in which the finger came down.
    down_frame: u64,
    /// The fingers' own clock, and the time it was last set by. A frame that took long, as while a
    /// clip is opened, moves it on by a tenth of a second only: the finger that swiped meanwhile did
    /// not rest.
    clock: f64,
    clock_at: f64,
    /// A list that runs on after the finger let go: where, and how fast.
    coast: Option<(Pos2, Vec2)>,
    coast_told: f64,
    coast_frames: u16,
    /// Frames until the pointer leaves the screen as the finger did: nothing stays lit under it.
    leave: u8,
    /// Vibrate briefly.
    pub buzz: Option<Box<dyn Fn()>>,
}

impl Default for Touch {
    fn default() -> Self {
        let asked = std::env::var("CUTKALA_TOUCH").is_ok_and(|v| !matches!(v.trim(), "" | "0"));
        Self {
            on: cfg!(target_os = "android") || asked,
            gestures: Gestures::default(),
            frame: None,
            later: Vec::new(),
            lanes: None,
            picture: None,
            at: None,
            fling: 0.0,
            told: 0.0,
            hold: None,
            holds: 0,
            phone_now: false,
            sheet: None,
            sheet_at: None,
            header: 204.0,
            host: device::Host::default(),
            check: None,
            ease: device::Ease::Nothing,
            looked: 0.0,
            rate: 0.0,
            cool_res: None,
            down_frame: 0,
            clock: 0.0,
            clock_at: 0.0,
            coast: None,
            coast_told: 0.0,
            coast_frames: 0,
            leave: 0,
            buzz: None,
        }
    }
}

impl Touch {
    /// Whether a window of this size gets the phone's layout.
    pub fn phone(&self, size: Vec2) -> bool {
        self.on && (size.x < NARROW || size.y < LOW)
    }

    pub(crate) fn note_lanes(&mut self, rect: Rect, layer: LayerId) {
        self.lanes = Some((rect, layer));
    }

    pub(crate) fn note_picture(&mut self, rect: Rect, layer: LayerId) {
        self.picture = Some((rect, layer));
    }

    /// Where the picture and the phone's sheet were last drawn.
    pub fn picture_rect(&self) -> Option<Rect> {
        self.picture.map(|(rect, _)| rect)
    }

    pub fn sheet_rect(&self) -> Option<Rect> {
        self.sheet.and(self.sheet_at)
    }

    /// Whether a finger or its momentum moves the timeline.
    pub fn moving(&self) -> bool {
        self.at.is_some()
    }
}

/// What is under a finger at `at`. Something drawn over the timeline or the picture is a control.
fn zone(app: &FilmcraftApp, ctx: &egui::Context, at: Pos2) -> Zone {
    let on = |place: Option<(Rect, LayerId)>| place.is_some_and(|(rect, layer)| rect.contains(at) && ctx.layer_id_at(at).is_none_or(|top| top == layer));
    if app.ui.mode != crate::state::Mode::Edit || app.touch.sheet_rect().is_some_and(|sheet| sheet.contains(at)) {
        return Zone::Control;
    }
    if on(app.touch.lanes) {
        let selected = &app.session.state.selection;
        let painted = app.tl.painted.borrow();
        let edges = painted.iter().filter(|c| selected.iter().any(|s| s.0 == c.id.0)).flat_map(|c| {
            // just inside, where the edge's own zone is
            let inset = (c.block.width() / 4.0).min(2.0);
            [(c.block.left() + inset, c.block.top(), c.block.bottom()), (c.block.right() - inset, c.block.top(), c.block.bottom())]
        });
        return Zone::Lanes { edge: nearest_edge(at, edges, EDGE_REACH) };
    }
    if on(app.touch.picture) { Zone::Picture } else { Zone::Control }
}

/// Turn the fingers in `raw` into what the app understands. Before anything else reads the input.
pub(crate) fn translate(app: &mut FilmcraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !app.touch.on {
        return;
    }
    // A host may show the same input twice. What was made of it the first time is not the window system's.
    let frame = ctx.cumulative_frame_nr();
    if app.touch.frame == Some(frame) && !raw.events.iter().any(|e| matches!(e, Event::Touch { .. })) {
        return;
    }
    app.touch.frame = Some(frame);
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    app.touch.clock += (now - app.touch.clock_at).clamp(0.0, 0.1);
    app.touch.clock_at = now;
    let hand = app.touch.clock;
    let touched = app.touch.gestures.touching() || raw.events.iter().any(|e| matches!(e, Event::Touch { .. }));
    let mut events = std::mem::take(&mut app.touch.later);
    if app.touch.leave > 0 {
        app.touch.leave -= 1;
        if app.touch.leave > 0 {
            ctx.request_repaint();
        } else if !app.touch.gestures.touching() {
            events.push(Event::PointerGone);
        }
    }
    if touched {
        for e in std::mem::take(&mut raw.events) {
            match e {
                Event::Touch { id, phase, pos, .. } => {
                    let mut g = std::mem::take(&mut app.touch.gestures);
                    if phase == egui::TouchPhase::Start {
                        app.touch.fling = 0.0;
                        app.touch.at = None;
                        app.touch.coast = None;
                        app.touch.leave = 0;
                        app.touch.down_frame = frame;
                    }
                    let out = g.feed(hand, id.0, phase, pos, |at| zone(app, ctx, at), |_, by| grabs(app, ctx, by));
                    app.touch.gestures = g;
                    act(app, now, out, &mut events);
                    if !app.touch.gestures.touching() && app.touch.coast.is_none() {
                        app.touch.leave = 2;
                    }
                }
                // the window system's own idea of the finger as a mouse
                Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseMoved(_) => {}
                e => events.push(e),
            }
        }
    } else {
        events.append(&mut raw.events);
    }
    let out = app.touch.gestures.tick(hand);
    act(app, now, out, &mut events);
    coast(app, ctx, now, &mut events);
    raw.events = events;
    glide(app, ctx, now);
    if !app.touch.later.is_empty() {
        ctx.request_repaint();
    }
    if let Some(wait) = app.touch.gestures.wait(hand) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }
}

fn act(app: &mut FilmcraftApp, now: f64, out: Vec<Out>, events: &mut Vec<Event>) {
    for o in out {
        match o {
            Out::Pointer { event, later: false } => events.push(event),
            Out::Pointer { event, later: true } => app.touch.later.push(event),
            Out::Scrub(by) => {
                scrub(app, by.x);
                if by.y != 0.0 {
                    wheel(app, events, by * vec2(0.0, 1.0));
                }
            }
            Out::Fling(speed) => {
                app.touch.fling = speed;
                app.touch.told = now;
                if speed.abs() < 60.0 {
                    settle(app);
                }
            }
            Out::Pan { zone: Zone::Lanes { .. }, by, .. } => {
                look_along(app, -by.x);
                wheel(app, events, by * vec2(0.0, 1.0));
            }
            Out::Pan { zone: Zone::Control, at, by } => {
                events.push(Event::PointerMoved(at));
                events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: by, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: egui::Modifiers::NONE });
            }
            Out::Pan { .. } => {}
            Out::Pinch { zone: Zone::Lanes { .. }, at, factor } => zoom(app, at.x, factor),
            Out::Pinch { zone: Zone::Picture, factor, .. } => size_layer(app, factor, 0.0, events),
            Out::Pinch { at, factor, .. } => {
                events.push(Event::PointerMoved(at));
                events.push(Event::Zoom(factor));
            }
            Out::Twist { zone: Zone::Picture, by } => size_layer(app, 1.0, by, events),
            Out::Twist { .. } => {}
            Out::Scroll { at, by } => scroll(events, at, by),
            Out::ScrollEnd { at, speed } => {
                // no finger is faster, whatever the times of a slow frame say
                let speed = speed * (FASTEST / speed.length().max(FASTEST));
                if speed.length() > 80.0 {
                    (app.touch.coast, app.touch.coast_told, app.touch.coast_frames) = (Some((at, speed)), now, 0);
                }
            }
            Out::TwoEnded => {
                if let Some((_, scale, _, id)) = app.touch.hold.take() {
                    let end = EditEvent::commit(GestureId::new(id), Mixed::Same(scale), scale);
                    let _ = crate::value_edit::run(app, &end, "effects.setParam", json!({}), "touch");
                }
            }
            Out::Buzz => {
                if let Some(buzz) = &app.touch.buzz {
                    buzz();
                }
            }
        }
    }
}

/// Move the list under `at`, as a touchpad would.
fn scroll(events: &mut Vec<Event>, at: Pos2, by: Vec2) {
    events.push(Event::PointerMoved(at));
    events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: by, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: egui::Modifiers::NONE });
}

/// A list goes on by itself after a flick, slower and slower.
fn coast(app: &mut FilmcraftApp, ctx: &egui::Context, now: f64, events: &mut Vec<Event>) {
    let Some((at, speed)) = app.touch.coast else { return };
    let dt = (now - app.touch.coast_told).clamp(0.0, 0.05) as f32;
    app.touch.coast_told = now;
    app.touch.coast_frames += 1;
    if dt > 0.0 {
        scroll(events, at, speed * dt);
    }
    let speed = speed * (-dt / 0.325).exp();
    if speed.length() < 40.0 || app.touch.coast_frames > 240 {
        app.touch.coast = None;
        app.touch.leave = 2;
    } else {
        app.touch.coast = Some((at, speed));
    }
    ctx.request_repaint();
}

/// Whether what is under the resting finger takes a move by `by` itself. `None` before the
/// interface has drawn once with the finger down: only then is it known what is under it.
fn grabs(app: &FilmcraftApp, ctx: &egui::Context, by: Vec2) -> Option<bool> {
    if ctx.cumulative_frame_nr() <= app.touch.down_frame {
        return None;
    }
    let under: Vec<egui::Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
    Some(under.into_iter().filter_map(|id| ctx.read_response(id)).any(|r| handle(r.interact_rect.size(), r.sense, by)))
}

/// Whether a widget of this size is a handle (a slider, a colour wheel, a divider) that a finger
/// moving by `by` takes hold of at once. Anything else is dragged only by a finger that has rested
/// on it, and a quick move goes to the list it is in.
pub fn handle(size: Vec2, sense: egui::Sense, by: Vec2) -> bool {
    if !sense.senses_drag() {
        return false;
    }
    let (thin, long) = (size.x.min(size.y), size.x.max(size.y));
    if thin <= 20.0 || long <= 56.0 {
        // a divider, a scroll bar, a knob, a keyframe
        true
    } else if thin <= 56.0 {
        // a slider, a number, a line of text: along it
        (by.x.abs() > by.y.abs()) == (size.x >= size.y)
    } else {
        // a colour wheel, a curve: it takes no taps and is no list
        long <= 360.0 && !sense.senses_click()
    }
}

/// Scroll the tracks under the fingers.
fn wheel(app: &FilmcraftApp, events: &mut Vec<Event>, by: Vec2) {
    if let Some((lanes, _)) = app.touch.lanes.filter(|_| by != Vec2::ZERO) {
        events.push(Event::PointerMoved(lanes.center()));
        events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: by, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Trackpad, modifiers: egui::Modifiers::NONE });
    }
}

fn end_of(app: &FilmcraftApp) -> Tick {
    app.session.active_sequence().map_or(Tick::ZERO, |s| s.duration())
}

/// The clips follow the finger, and the playhead stays in the middle of the view (nearer the left
/// at the very start).
fn scrub(app: &mut FilmcraftApp, by: f32) {
    let Some((lanes, _)) = app.touch.lanes else { return };
    let pps = app.ui.timeline.time.points_per_second;
    if !(pps > 0.0 && pps.is_finite()) || app.session.active_sequence().is_none() {
        return;
    }
    if app.touch.at.is_none() {
        app.stop_for_scrub();
    }
    let from = app.touch.at.unwrap_or_else(|| app.session.playhead().seconds());
    let at = (from - f64::from(by) / pps).clamp(0.0, end_of(app).seconds().max(0.0));
    app.touch.at = Some(at);
    app.session.set_playhead(Tick::from_seconds_f64(at));
    let half = f64::from(lanes.width()) / 2.0 / pps;
    app.ui.timeline.time.start = Tick::from_seconds_f64((at - half).max(0.0));
}

/// Let go: the playhead stands on a frame.
fn settle(app: &mut FilmcraftApp) {
    app.touch.fling = 0.0;
    let Some(at) = app.touch.at.take() else { return };
    if let Some(rate) = app.session.active_sequence().map(|s| s.settings.frame_rate) {
        app.session.set_playhead(rate.snap_nearest(Tick::from_seconds_f64(at)).max(Tick::ZERO));
    }
}

/// The timeline goes on by itself after a flick, slower and slower.
fn glide(app: &mut FilmcraftApp, ctx: &egui::Context, now: f64) {
    if app.touch.fling == 0.0 {
        return;
    }
    let dt = (now - app.touch.told).clamp(0.0, 0.05) as f32;
    app.touch.told = now;
    let before = app.touch.at;
    scrub(app, app.touch.fling * dt);
    app.touch.fling *= (-dt / 0.33).exp();
    if app.touch.fling.abs() < 24.0 || dt > 0.0 && app.touch.at == before {
        settle(app);
    } else {
        ctx.request_repaint();
    }
}

fn look_along(app: &mut FilmcraftApp, by: f32) {
    if let Some((lanes, _)) = app.touch.lanes {
        let end = end_of(app);
        app.ui.timeline.time.scroll_by(by, end, lanes.width());
    }
}

fn zoom(app: &mut FilmcraftApp, x: f32, factor: f32) {
    if let Some((lanes, _)) = app.touch.lanes {
        let end = end_of(app);
        let view = &mut app.ui.timeline.time;
        let anchor = view.time_at(x, lanes.left());
        view.zoom_about_within(f64::from(factor), anchor, lanes.width(), end);
        app.ui.timeline.fit_empty = None;
    }
}

/// Two fingers on the picture: a 360 clip is seen wider or closer, any other selected clip is sized
/// and turned. The whole gesture is one undo step.
fn size_layer(app: &mut FilmcraftApp, factor: f32, turn: f32, events: &mut Vec<Event>) {
    if crate::panels::sphere_look::can_look(app) {
        if let Some((picture, _)) = app.touch.picture.filter(|_| factor != 1.0) {
            events.push(Event::PointerMoved(picture.center()));
            events.push(Event::Zoom(factor));
        }
        return;
    }
    let begin = app.touch.hold.is_none();
    if begin {
        let Some(&clip) = app.session.state.selection.first() else { return };
        let playhead = app.session.playhead();
        let Some((scale, rotation)) = app.session.active_sequence().and_then(|s| s.find_item(clip)).and_then(|(_, item)| {
            let motion = item.effect("motion")?;
            let t = item.effect_time_at(playhead);
            Some((motion.f64_at("scale", t), motion.f64_at("rotation", t)))
        }) else {
            return;
        };
        app.touch.holds += 1;
        app.touch.hold = Some((clip, scale, rotation, (0x70_75_63_68 << 32) | app.touch.holds));
    }
    let Some((clip, scale, rotation, id)) = &mut app.touch.hold else { return };
    *scale = (*scale * f64::from(factor)).clamp(1.0, 10_000.0);
    *rotation += f64::from(turn.to_degrees());
    let (clip, scale, rotation, id) = (*clip, *scale, *rotation, GestureId::new(*id));
    let mut first = begin;
    for (param, value) in [("scale", scale), ("rotation", rotation)] {
        let event = if std::mem::take(&mut first) { EditEvent::begin(id, Mixed::Same(value), "Size and turn".into(), None) } else { EditEvent::update(id, value) };
        let params = json!({"clip": clip.0, "effect": "motion", "param": param, "value": value});
        if let Err(e) = crate::value_edit::run(app, &event, "effects.setParam", params, "touch") {
            app.status(e);
            return;
        }
    }
}

/// Once a second: how warm the device is, and what gives way for it.
pub(crate) fn keep_cool(app: &mut FilmcraftApp, ctx: &egui::Context) {
    use crate::state::PlaybackRes;
    let now = ctx.input(|i| i.time);
    if app.touch.host.heat.is_none() || now - app.touch.looked < 1.0 {
        return;
    }
    app.touch.looked = now;
    let ease = device::Ease::at(app.touch.host.heat.as_ref().map_or(0, |h| h()));
    let timeline = app.session.active_sequence().map_or(0.0, |s| s.settings.frame_rate.as_f64());
    let host = &app.touch.host;
    let rate = if ease >= device::Ease::ScreenRate { device::screen_rate(timeline.max(1.0), &device::calm(&host.screen_rates)) } else { device::screen_rate(timeline, &host.screen_rates) };
    if rate != app.touch.rate {
        if let Some(ask) = &host.screen_rate {
            ask(rate);
        }
        app.touch.rate = rate;
    }
    if ease == app.touch.ease {
        return;
    }
    let before = std::mem::replace(&mut app.touch.ease, ease);
    log::info!("heat: {before:?} to {ease:?}");
    // the check measures the device as it is
    if ease >= device::Ease::Preview && app.touch.check.is_none() {
        let res = app.ui.program.res;
        if app.touch.cool_res.is_none() && !matches!(res, PlaybackRes::Quarter | PlaybackRes::Eighth | PlaybackRes::Sixteenth) {
            app.touch.cool_res = Some(res);
            app.ui.program.res = PlaybackRes::Quarter;
        }
    } else if let Some(res) = app.touch.cool_res.take() {
        app.ui.program.res = res;
    }
    if ease > before
        && let Some(words) = ease.says()
    {
        app.status(words);
    }
}

/// Larger targets for fingers, wherever egui or the framework hit-tests.
pub(crate) fn style(app: &FilmcraftApp, ctx: &egui::Context) {
    if app.touch.on && ctx.global_style().interaction.interact_radius < REACH {
        ctx.all_styles_mut(|s| {
            s.interaction.interact_radius = REACH;
            s.interaction.resize_grab_radius_side = REACH;
            s.interaction.resize_grab_radius_corner = REACH * 1.5;
        });
    }
}

/// How far the window's content slides up for a keyboard that covers all below `line`. `slid` is how
/// far it is up already, and `field` where that shows the field. The content keeps its size: made
/// lower instead, a tablet would switch to the phone's layout, and the field would be gone.
pub fn slide_for(field: Rect, line: f32, slid: f32) -> f32 {
    let over = field.bottom() + 16.0 - line;
    // the first line of a tall field stays in view
    let room = (field.top() - 8.0).max(0.0);
    if over > 0.5 { slid + over.min(room) } else { slid }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_taken_at_once_and_lists_move() {
        let (drag, both, click) = (egui::Sense::drag(), egui::Sense::click_and_drag(), egui::Sense::click());
        let (across, down) = (vec2(12.0, 2.0), vec2(1.0, 14.0));
        // a slider: along it, and the list it is in when the finger moves across it
        assert!(handle(vec2(180.0, 24.0), both, across) && !handle(vec2(180.0, 24.0), both, down));
        // a scroll bar or a divider, a knob, a colour wheel
        assert!(handle(vec2(8.0, 400.0), drag, across) && handle(vec2(8.0, 400.0), drag, down));
        assert!(handle(vec2(28.0, 28.0), both, down) && handle(vec2(200.0, 200.0), drag, down));
        // a clip's card, a panel's ground, a button
        assert!(!handle(vec2(120.0, 96.0), both, down) && !handle(vec2(400.0, 700.0), drag, down) && !handle(vec2(90.0, 32.0), click, across));
    }

    #[test]
    fn the_content_slides_up_until_the_field_shows() {
        let field = |top: f32, bottom: f32| Rect::from_min_max(egui::pos2(10.0, top), egui::pos2(200.0, bottom));
        // above the keyboard already
        assert_eq!(slide_for(field(100.0, 130.0), 470.0, 0.0), 0.0);
        let slid = slide_for(field(525.0, 553.0), 470.0, 0.0);
        assert_eq!(slid, 99.0);
        // drawn there, it stays there
        assert_eq!(slide_for(field(525.0 - slid, 553.0 - slid), 470.0, slid), slid);
        // taller than the room above the keyboard
        assert_eq!(slide_for(field(60.0, 900.0), 470.0, 0.0), 52.0);
    }
}
