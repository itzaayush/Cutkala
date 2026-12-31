//! Fingers to gestures. Knows nothing of the app: it is told what lies under a finger ([`Zone`])
//! and answers with what the fingers mean ([`Out`]).

use egui::{Event, Modifiers, PointerButton, Pos2, TouchPhase, Vec2, vec2};

/// A finger that moved less than this still taps.
const SLOP: f32 = 9.0;
/// Seconds until a finger that rests on a clip picks it up, or asks for its menu.
const HOLD: f64 = 0.45;
/// The same on a control. It is longer than egui's longest click, so that letting go does not press it.
const HOLD_CONTROL: f64 = 0.85;

/// What lies under a finger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    /// The clips of the timeline. A finger beside the edge of a selected clip takes the edge: the
    /// distance to it.
    Lanes { edge: Option<Vec2> },
    /// The picture in the viewer.
    Picture,
    /// Everything else gets the finger as a mouse.
    Control,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// For the interface, as a mouse would do it. `later`: in the frame after this one.
    Pointer { event: Event, later: bool },
    /// The timeline follows the finger by this much.
    Scrub(Vec2),
    /// The finger let go of the timeline at this speed, in points a second.
    Fling(f32),
    /// Two fingers moved together.
    Pan { zone: Zone, at: Pos2, by: Vec2 },
    /// Two fingers moved apart (above 1) or together.
    Pinch { zone: Zone, at: Pos2, factor: f32 },
    /// Two fingers turned, in radians, clockwise positive.
    Twist { zone: Zone, by: f32 },
    /// A finger moved the list under `at` by this much.
    Scroll { at: Pos2, by: Vec2 },
    /// The finger let go of the list at this speed, in points a second.
    ScrollEnd { at: Pos2, speed: Vec2 },
    /// Two fingers let go.
    TwoEnded,
    /// A short vibration: something was picked up.
    Buzz,
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Idle,
    /// On the clips, not yet clear what for.
    Waiting { start: Pos2, since: f64, held: bool },
    /// The interface has the finger as a pressed mouse button.
    Mouse { start: Pos2, since: f64, offset: Vec2, moved: bool, menu: bool },
    /// `carry`: what the finger moved since `time`, in movements that came together.
    Scrubbing { speed: f32, time: f64, carry: f32 },
    /// On a control, not yet clear what for: a tap, a list to move, or what is under it to drag.
    Resting { start: Pos2, since: f64, held: bool },
    /// A list follows the finger along `axis`.
    Panning { start: Pos2, axis: Vec2, speed: f32, time: f64, carry: f32 },
    Two { zone: Zone, other: u64, middle: Pos2, gap: Vec2 },
    /// Until every finger is up.
    Spent,
}

pub struct Gestures {
    stage: Stage,
    /// The finger the gesture belongs to.
    first: u64,
    fingers: std::collections::BTreeMap<u64, Pos2>,
}

impl Default for Gestures {
    fn default() -> Self {
        Self { stage: Stage::Idle, first: 0, fingers: Default::default() }
    }
}

fn button(pos: Pos2, button: PointerButton, pressed: bool, later: bool) -> Out {
    Out::Pointer { event: Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }, later }
}

fn moved(pos: Pos2) -> Out {
    Out::Pointer { event: Event::PointerMoved(pos), later: false }
}

/// The speed of a finger, mostly from its last few movements, so that a pause before letting go
/// stops it. Movements that arrive together count as one: nothing says how long each took.
fn pace(speed: &mut f32, time: &mut f64, carry: &mut f32, by: f32, now: f64) {
    *carry += by;
    let dt = now - *time;
    if dt >= 0.004 {
        *speed = *speed * 0.4 + *carry / dt as f32 * 0.6;
        (*time, *carry) = (now, 0.0);
    }
}

fn click(pos: Pos2, b: PointerButton) -> [Out; 3] {
    [moved(pos), button(pos, b, true, false), button(pos, b, false, true)]
}

impl Gestures {
    /// Whether any finger is down.
    pub fn touching(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// Seconds until a resting finger means something, for the next repaint.
    pub fn wait(&self, now: f64) -> Option<f64> {
        match self.stage {
            Stage::Waiting { since, held: false, .. } | Stage::Resting { since, held: false, .. } => Some((since + HOLD - now).max(0.0)),
            Stage::Mouse { since, moved: false, menu: true, .. } => Some((since + HOLD_CONTROL - now).max(0.0)),
            _ => None,
        }
    }

    /// Time passed without a finger moving.
    pub fn tick(&mut self, now: f64) -> Vec<Out> {
        match &mut self.stage {
            Stage::Waiting { since, held, .. } | Stage::Resting { since, held, .. } if !*held && now - *since >= HOLD => {
                *held = true;
                vec![Out::Buzz]
            }
            Stage::Mouse { start, since, moved: false, menu: true, .. } if now - *since >= HOLD_CONTROL => {
                let at = *start;
                self.stage = Stage::Spent;
                let mut out = vec![Out::Buzz, button(at, PointerButton::Primary, false, false)];
                out.extend(click(at, PointerButton::Secondary).map(|o| match o {
                    Out::Pointer { event, .. } => Out::Pointer { event, later: true },
                    o => o,
                }));
                out
            }
            _ => Vec::new(),
        }
    }

    /// `grabs` says whether what is under a finger that rests at a place takes a drag by this much
    /// itself, as a slider does. `None`: not known yet.
    pub fn feed(&mut self, now: f64, id: u64, phase: TouchPhase, at: Pos2, zone: impl Fn(Pos2) -> Zone, grabs: impl Fn(Pos2, Vec2) -> Option<bool>) -> Vec<Out> {
        let mut out = self.tick(now);
        match phase {
            TouchPhase::Start => {
                self.fingers.insert(id, at);
                self.pressed(now, id, at, zone, &mut out);
            }
            TouchPhase::Move => {
                let Some(before) = self.fingers.insert(id, at) else {
                    self.fingers.remove(&id);
                    return out;
                };
                self.dragged(now, id, before, at, &grabs, &mut out);
            }
            TouchPhase::End | TouchPhase::Cancel => {
                self.fingers.remove(&id);
                self.lifted(now, id, at, phase == TouchPhase::Cancel, &mut out);
                if self.fingers.is_empty() {
                    self.stage = Stage::Idle;
                }
            }
        }
        out
    }

    fn pressed(&mut self, now: f64, id: u64, at: Pos2, zone: impl Fn(Pos2) -> Zone, out: &mut Vec<Out>) {
        match (self.stage, self.fingers.len()) {
            (Stage::Idle, 1) => {
                self.first = id;
                self.stage = match zone(at) {
                    Zone::Lanes { edge: None } => {
                        // so that the clip under it is known when the finger lifts
                        out.push(moved(at));
                        Stage::Waiting { start: at, since: now, held: false }
                    }
                    Zone::Control => {
                        // only the pointer goes there: what it is over shows what a drag would take
                        out.push(moved(at));
                        Stage::Resting { start: at, since: now, held: false }
                    }
                    z => {
                        let offset = if let Zone::Lanes { edge: Some(e) } = z { e } else { Vec2::ZERO };
                        out.extend([moved(at + offset), button(at + offset, PointerButton::Primary, true, false)]);
                        Stage::Mouse { start: at, since: now, offset, moved: false, menu: offset == Vec2::ZERO }
                    }
                };
            }
            // a second finger, while the first has not done anything yet that it would undo
            (Stage::Waiting { .. } | Stage::Scrubbing { .. } | Stage::Resting { .. } | Stage::Panning { .. } | Stage::Mouse { moved: false, .. }, 2) => {
                let Some(first) = self.fingers.get(&self.first).copied() else { return };
                if let Stage::Mouse { offset, .. } = self.stage {
                    out.push(button(first + offset, PointerButton::Primary, false, false));
                }
                let middle = first + (at - first) / 2.0;
                // both on the clips count as the clips, whether or not one is at an edge
                let zone = match zone(first) {
                    Zone::Lanes { .. } => Zone::Lanes { edge: None },
                    z => z,
                };
                self.stage = Stage::Two { zone, other: id, middle, gap: at - first };
            }
            _ => {}
        }
    }

    fn dragged(&mut self, now: f64, id: u64, before: Pos2, at: Pos2, grabs: &impl Fn(Pos2, Vec2) -> Option<bool>, out: &mut Vec<Out>) {
        match &mut self.stage {
            Stage::Resting { start, held, .. } if id == self.first && at.distance(*start) > SLOP => {
                let (start, by) = (*start, at - *start);
                // a finger that rested picks up what is under it; else a handle is taken, and a list moved
                match if *held { Some(true) } else { grabs(start, by) } {
                    Some(true) => {
                        out.extend([moved(start), button(start, PointerButton::Primary, true, false), Out::Pointer { event: Event::PointerMoved(at), later: true }]);
                        self.stage = Stage::Mouse { start, since: now, offset: Vec2::ZERO, moved: true, menu: false };
                    }
                    Some(false) => {
                        let axis = axis_of(by);
                        out.push(Out::Scroll { at: start, by: by * axis });
                        self.stage = Stage::Panning { start, axis, speed: 0.0, time: now, carry: 0.0 };
                    }
                    None => {}
                }
            }
            Stage::Panning { start, axis, speed, time, carry } if id == self.first => {
                let by = (at - before) * *axis;
                pace(speed, time, carry, by.x + by.y, now);
                out.push(Out::Scroll { at: *start, by });
            }
            Stage::Waiting { start, held, .. } if id == self.first && at.distance(*start) > SLOP => {
                if *held {
                    let start = *start;
                    out.extend([moved(start), button(start, PointerButton::Primary, true, false), Out::Pointer { event: Event::PointerMoved(at), later: true }]);
                    self.stage = Stage::Mouse { start, since: now, offset: Vec2::ZERO, moved: true, menu: false };
                } else {
                    out.push(Out::Scrub(at - *start));
                    self.stage = Stage::Scrubbing { speed: 0.0, time: now, carry: 0.0 };
                }
            }
            Stage::Mouse { start, offset, moved: has, .. } if id == self.first => {
                *has |= at.distance(*start) > SLOP;
                out.push(moved(at + *offset));
            }
            Stage::Scrubbing { speed, time, carry } if id == self.first => {
                let by = at - before;
                pace(speed, time, carry, by.x, now);
                out.push(Out::Scrub(by));
            }
            Stage::Two { zone, other, middle, gap } => {
                let (Some(a), Some(b)) = (self.fingers.get(&self.first), self.fingers.get(other)) else { return };
                let (new_gap, new_middle) = (*b - *a, *a + (*b - *a) / 2.0);
                let zone = *zone;
                if new_middle != *middle {
                    out.push(Out::Pan { zone, at: new_middle, by: new_middle - *middle });
                }
                // fingers close together give wild ratios and angles
                if gap.length() > 24.0 && new_gap.length() > 24.0 {
                    out.push(Out::Pinch { zone, at: new_middle, factor: new_gap.length() / gap.length() });
                    let turn = (gap.x * new_gap.y - gap.y * new_gap.x).atan2(gap.dot(new_gap));
                    if turn != 0.0 {
                        out.push(Out::Twist { zone, by: turn });
                    }
                }
                (*middle, *gap) = (new_middle, new_gap);
            }
            _ => {}
        }
    }

    fn lifted(&mut self, now: f64, id: u64, at: Pos2, cancelled: bool, out: &mut Vec<Out>) {
        let stage = self.stage;
        match stage {
            Stage::Two { other, .. } if id == self.first || id == other => {
                out.push(Out::TwoEnded);
                self.stage = Stage::Spent;
            }
            _ if id != self.first => {}
            Stage::Resting { start, since, held } => {
                let by = at - start;
                if cancelled {
                } else if by.length() > SLOP && !held {
                    // a flick, over before the interface could say what was under it
                    let axis = axis_of(by);
                    // it came in one piece: no flick is over in less than a twentieth of a second
                    let speed = by * axis / (now - since).max(0.05) as f32;
                    out.extend([Out::Scroll { at: start, by: by * axis }, Out::ScrollEnd { at: start, speed }]);
                } else {
                    out.extend(click(start, if held { PointerButton::Secondary } else { PointerButton::Primary }));
                }
                self.stage = Stage::Spent;
            }
            Stage::Panning { start, axis, speed, time, .. } => {
                let speed = if cancelled || now - time > 0.08 { 0.0 } else { speed };
                out.push(Out::ScrollEnd { at: start, speed: axis * speed });
                self.stage = Stage::Spent;
            }
            Stage::Waiting { start, held, .. } => {
                if !cancelled {
                    out.extend(click(start, if held { PointerButton::Secondary } else { PointerButton::Primary }));
                }
                self.stage = Stage::Spent;
            }
            Stage::Mouse { offset, .. } => {
                out.push(button(at + offset, PointerButton::Primary, false, true));
                self.stage = Stage::Spent;
            }
            Stage::Scrubbing { speed, time, .. } => {
                out.push(Out::Fling(if cancelled || now - time > 0.08 { 0.0 } else { speed }));
                self.stage = Stage::Spent;
            }
            _ => {}
        }
    }
}

/// A list moves along the direction the finger set out in.
fn axis_of(by: Vec2) -> Vec2 {
    if by.x.abs() > by.y.abs() { vec2(1.0, 0.0) } else { vec2(0.0, 1.0) }
}

/// The distance from `at` to the nearest upright line among `edges` (x, top, bottom) within `reach`.
pub fn nearest_edge(at: Pos2, edges: impl IntoIterator<Item = (f32, f32, f32)>, reach: f32) -> Option<Vec2> {
    edges
        .into_iter()
        .filter(|(_, top, bottom)| (*top..=*bottom).contains(&at.y))
        .map(|(x, ..)| x - at.x)
        .filter(|d| d.abs() <= reach)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|d| vec2(d, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchPhase::{Cancel, End, Move, Start};
    use egui::pos2;

    const LANES: Zone = Zone::Lanes { edge: None };

    fn buttons(out: &[Out]) -> Vec<(PointerButton, bool, bool)> {
        out.iter()
            .filter_map(|o| match o {
                Out::Pointer { event: Event::PointerButton { button, pressed, .. }, later } => Some((*button, *pressed, *later)),
                _ => None,
            })
            .collect()
    }

    fn run(zone: Zone, steps: &[(f64, u64, TouchPhase, (f32, f32))]) -> Vec<Out> {
        run_on(zone, Some(false), steps)
    }

    fn run_on(zone: Zone, grabs: Option<bool>, steps: &[(f64, u64, TouchPhase, (f32, f32))]) -> Vec<Out> {
        let mut g = Gestures::default();
        steps.iter().flat_map(|(t, id, phase, (x, y))| g.feed(*t, *id, *phase, pos2(*x, *y), |_| zone, |_, _| grabs)).collect()
    }

    #[test]
    fn one_finger_moves_a_list_and_lets_it_run_on() {
        let out = run(Zone::Control, &[(0.0, 1, Start, (100.0, 300.0)), (0.02, 1, Move, (102.0, 280.0)), (0.04, 1, Move, (103.0, 250.0)), (0.05, 1, End, (103.0, 250.0))]);
        assert!(buttons(&out).is_empty(), "{out:?}");
        let by: Vec<Vec2> = out.iter().filter_map(|o| if let Out::Scroll { at, by } = o { Some((*at, *by)) } else { None }).map(|(at, by)| if at == pos2(100.0, 300.0) { by } else { vec2(f32::NAN, 0.0) }).collect();
        assert_eq!(by, [vec2(0.0, -20.0), vec2(0.0, -30.0)]);
        assert!(matches!(out.last(), Some(Out::ScrollEnd { speed, .. }) if speed.y < -300.0 && speed.x == 0.0), "{out:?}");
        // a pause before letting go: it stays where it is
        let out = run(Zone::Control, &[(0.0, 1, Start, (100.0, 300.0)), (0.02, 1, Move, (100.0, 250.0)), (0.6, 1, End, (100.0, 250.0))]);
        assert!(matches!(out.last(), Some(Out::ScrollEnd { speed, .. }) if *speed == Vec2::ZERO), "{out:?}");
    }

    #[test]
    fn a_handle_is_dragged_at_once_and_a_card_once_the_finger_has_rested_on_it() {
        let pressed = [(PointerButton::Primary, true, false), (PointerButton::Primary, false, true)];
        let slider = run_on(Zone::Control, Some(true), &[(0.0, 1, Start, (50.0, 50.0)), (0.05, 1, Move, (80.0, 50.0)), (0.1, 1, End, (80.0, 50.0))]);
        assert_eq!(buttons(&slider), pressed);
        assert!(!slider.iter().any(|o| matches!(o, Out::Scroll { .. })));
        let card = run(Zone::Control, &[(0.0, 1, Start, (50.0, 50.0)), (0.6, 1, Move, (50.0, 120.0)), (0.7, 1, End, (50.0, 120.0))]);
        assert!(card.contains(&Out::Buzz));
        assert_eq!(buttons(&card), pressed);
        // before the interface has drawn with the finger down, nothing is decided
        let early = run_on(Zone::Control, None, &[(0.0, 1, Start, (50.0, 50.0)), (0.01, 1, Move, (50.0, 90.0))]);
        assert!(buttons(&early).is_empty() && !early.iter().any(|o| matches!(o, Out::Scroll { .. })), "{early:?}");
        // movements that arrive together say nothing about speed: the list moves and does not shoot off
        let together = run(Zone::Control, &[(0.0, 1, Start, (50.0, 300.0)), (0.1, 1, Move, (50.0, 280.0)), (0.1, 1, Move, (50.0, 200.0)), (0.1, 1, Move, (50.0, 100.0)), (0.1, 1, End, (50.0, 100.0))]);
        assert_eq!(together.iter().map(|o| if let Out::Scroll { by, .. } = o { by.y } else { 0.0 }).sum::<f32>(), -200.0);
        assert!(matches!(together.last(), Some(Out::ScrollEnd { speed, .. }) if *speed == Vec2::ZERO), "{together:?}");
        // and a flick that is over by then moves the list
        let flick = run_on(Zone::Control, None, &[(0.0, 1, Start, (50.0, 50.0)), (0.01, 1, Move, (50.0, 90.0)), (0.03, 1, End, (50.0, 110.0))]);
        assert!(flick.contains(&Out::Scroll { at: pos2(50.0, 50.0), by: vec2(0.0, 60.0) }), "{flick:?}");
    }

    #[test]
    fn a_tap_on_a_clip_is_a_click() {
        let out = run(LANES, &[(0.0, 1, Start, (50.0, 50.0)), (0.1, 1, Move, (53.0, 51.0)), (0.2, 1, End, (53.0, 51.0))]);
        assert_eq!(buttons(&out), [(PointerButton::Primary, true, false), (PointerButton::Primary, false, true)]);
    }

    #[test]
    fn a_drag_on_the_clips_scrubs_and_flings_without_a_press() {
        let out = run(LANES, &[(0.0, 1, Start, (100.0, 50.0)), (0.02, 1, Move, (80.0, 50.0)), (0.04, 1, Move, (60.0, 50.0)), (0.05, 1, End, (60.0, 50.0))]);
        assert!(buttons(&out).is_empty());
        let total: f32 = out.iter().map(|o| if let Out::Scrub(v) = o { v.x } else { 0.0 }).sum();
        assert_eq!(total, -40.0);
        assert!(matches!(out.last(), Some(Out::Fling(v)) if *v < -300.0), "{out:?}");
        // a pause before letting go: it stays where it is
        let out = run(LANES, &[(0.0, 1, Start, (100.0, 50.0)), (0.02, 1, Move, (60.0, 50.0)), (0.5, 1, End, (60.0, 50.0))]);
        assert_eq!(out.last(), Some(&Out::Fling(0.0)));
    }

    #[test]
    fn holding_a_clip_opens_its_menu_or_picks_it_up() {
        let menu = run(LANES, &[(0.0, 1, Start, (50.0, 50.0)), (0.6, 1, End, (50.0, 50.0))]);
        assert!(menu.contains(&Out::Buzz));
        assert_eq!(buttons(&menu), [(PointerButton::Secondary, true, false), (PointerButton::Secondary, false, true)]);
        let drag = run(LANES, &[(0.0, 1, Start, (50.0, 50.0)), (0.6, 1, Move, (90.0, 50.0)), (0.7, 1, End, (90.0, 50.0))]);
        assert_eq!(buttons(&drag), [(PointerButton::Primary, true, false), (PointerButton::Primary, false, true)]);
        assert!(!drag.iter().any(|o| matches!(o, Out::Scrub(_))));
    }

    #[test]
    fn a_finger_beside_an_edge_takes_the_edge() {
        let edge = Zone::Lanes { edge: nearest_edge(pos2(100.0, 20.0), [(80.0, 0.0, 40.0), (112.0, 0.0, 40.0), (101.0, 60.0, 90.0)], 24.0) };
        assert_eq!(edge, Zone::Lanes { edge: Some(vec2(12.0, 0.0)) });
        let out = run(edge, &[(0.0, 1, Start, (100.0, 20.0)), (0.1, 1, Move, (130.0, 20.0))]);
        assert_eq!(out[0], moved(pos2(112.0, 20.0)));
        assert_eq!(out.last(), Some(&moved(pos2(142.0, 20.0))));
        assert_eq!(nearest_edge(pos2(100.0, 20.0), [(130.0, 0.0, 40.0)], 24.0), None);
    }

    #[test]
    fn two_fingers_zoom_turn_and_pan() {
        let out = run(LANES, &[(0.0, 1, Start, (100.0, 50.0)), (0.1, 2, Start, (200.0, 50.0)), (0.2, 2, Move, (300.0, 50.0)), (0.3, 1, End, (100.0, 50.0)), (0.4, 2, End, (300.0, 50.0))]);
        assert!(out.contains(&Out::Pinch { zone: LANES, at: pos2(200.0, 50.0), factor: 2.0 }), "{out:?}");
        assert!(out.contains(&Out::Pan { zone: LANES, at: pos2(200.0, 50.0), by: vec2(50.0, 0.0) }));
        assert!(buttons(&out).is_empty() && out.last() == Some(&Out::TwoEnded), "{out:?}");
        let turn = run(Zone::Picture, &[(0.0, 1, Start, (100.0, 100.0)), (0.1, 2, Start, (200.0, 100.0)), (0.2, 2, Move, (100.0, 200.0))]);
        assert!(turn.iter().any(|o| matches!(o, Out::Twist { by, .. } if (*by - std::f32::consts::FRAC_PI_2).abs() < 1e-4)), "{turn:?}");
    }

    /// The press the first finger made on the picture is let go before the second one counts.
    #[test]
    fn a_second_finger_ends_the_first_ones_press_once() {
        let out = run(Zone::Picture, &[(0.0, 1, Start, (100.0, 100.0)), (0.05, 2, Start, (200.0, 100.0)), (0.2, 2, End, (200.0, 100.0)), (0.3, 1, End, (100.0, 100.0))]);
        assert_eq!(buttons(&out), [(PointerButton::Primary, true, false), (PointerButton::Primary, false, false)]);
    }

    #[test]
    fn a_tap_on_a_control_clicks_it_and_a_rest_asks_for_its_menu() {
        let tap = run(Zone::Control, &[(0.0, 1, Start, (10.0, 10.0)), (0.1, 1, End, (12.0, 11.0))]);
        assert_eq!(buttons(&tap), [(PointerButton::Primary, true, false), (PointerButton::Primary, false, true)]);
        let rest = run(Zone::Control, &[(0.0, 1, Start, (10.0, 10.0)), (1.0, 1, End, (10.0, 10.0))]);
        assert!(rest.contains(&Out::Buzz));
        assert_eq!(buttons(&rest), [(PointerButton::Secondary, true, false), (PointerButton::Secondary, false, true)]);
    }

    /// Android takes a gesture away for its own (the back swipe): nothing may stay pressed.
    #[test]
    fn a_cancelled_touch_leaves_nothing_pressed_and_clicks_nothing() {
        assert!(buttons(&run(LANES, &[(0.0, 1, Start, (5.0, 5.0)), (0.1, 1, Cancel, (5.0, 5.0))])).is_empty());
        let out = run_on(Zone::Control, Some(true), &[(0.0, 1, Start, (5.0, 5.0)), (0.1, 1, Move, (60.0, 5.0)), (0.2, 1, Cancel, (60.0, 5.0))]);
        assert_eq!(buttons(&out).last(), Some(&(PointerButton::Primary, false, true)));
        // and the next touch starts afresh
        let mut g = Gestures::default();
        g.feed(0.0, 1, Start, pos2(0.0, 0.0), |_| LANES, |_, _| None);
        g.feed(0.1, 1, Cancel, pos2(0.0, 0.0), |_| LANES, |_, _| None);
        assert!(!g.touching());
        assert_eq!(buttons(&g.feed(0.2, 2, Start, pos2(0.0, 0.0), |_| Zone::Picture, |_, _| None)).len(), 1);
    }
}