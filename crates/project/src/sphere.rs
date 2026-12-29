//! The 360° view of a clip: the effect `reframe_360`, whose keyframes each hold a whole [`View`].

use filmcraft_sphere::{Steady, View};
use filmcraft_time::Tick;

use super::{EffectInstance, Param, ParamValue, TrackItem};

pub const REFRAME: &str = "reframe_360";

/// The parameters that make up a view. A keyframe always sets all of them, at one time and with one
/// interpolation ([`set_view`]).
pub const VIEW_PARAMS: [&str; 5] = ["pan", "tilt", "roll", "fov", "curve"];

/// The effect that gives `item` its 360° view, when it is on. Such a clip's picture is the view, as
/// large as the sequence's frame, whatever the footage measures.
pub fn reframe_of(item: &TrackItem) -> Option<&EffectInstance> {
    item.effects.iter().find(|e| e.enabled && e.effect == REFRAME)
}

fn numbers(v: &View) -> [f64; 5] {
    [v.pan, v.tilt, v.roll, v.fov, v.curve * 100.0]
}

fn view_of(n: [f64; 5]) -> View {
    View { pan: n[0], tilt: n[1], roll: n[2], fov: n[3], curve: n[4] / 100.0 }
}

/// The view of `reframe` (a [`REFRAME`] instance) at clip time `t`. Between two keyframes the whole
/// direction turns as one, the short way round, eased as the first of them says.
pub fn view_at(reframe: &EffectInstance, t: Tick) -> View {
    let at = |t: Tick| view_of(VIEW_PARAMS.map(|id| reframe.f64_at(id, t)));
    let Some(pan) = reframe.param("pan").filter(|p| p.keyframes.len() > 1) else { return at(t).clamped() };
    let after = pan.keyframes.partition_point(|k| k.time <= t);
    let (Some(a), Some(b)) = (after.checked_sub(1).and_then(|i| pan.keyframes.get(i)), pan.keyframes.get(after)) else { return at(t).clamped() };
    // how far along the move is: the same keyframes with 0 and 1 for values
    let mut progress = Param::new(ParamValue::Float(0.0));
    for (k, v) in [(a, 0.0), (b, 1.0)] {
        let mut k = k.clone();
        k.value = ParamValue::Float(v);
        progress.keyframes.push(k);
    }
    at(a.time).towards(&at(b.time), progress.f64_at(t))
}

/// Set the view at clip time `t`: a keyframe there when `key` is set or the view already has
/// keyframes, the view of the whole clip otherwise.
pub fn set_view(reframe: &mut EffectInstance, t: Tick, view: &View, key: bool) {
    for (id, n) in VIEW_PARAMS.into_iter().zip(numbers(&view.clamped())) {
        let Some(p) = reframe.param_mut(id) else { continue };
        if key || p.is_animated() {
            p.put_keyframe(t, ParamValue::Float(n));
        } else {
            p.value = ParamValue::Float(n);
        }
    }
}

/// What the view holds on to, and how firmly (0..=1).
pub fn steady_of(reframe: &EffectInstance) -> (Steady, f64) {
    let choice = match reframe.param("steady").map(|p| &p.value) {
        Some(ParamValue::Choice(c)) => *c as usize,
        _ => 0,
    };
    (Steady::ALL.get(choice).copied().unwrap_or_default(), reframe.f64_at("steadiness", Tick::ZERO) / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interpolation, find_effect};

    #[test]
    fn a_keyframe_holds_a_whole_view_and_a_move_turns_the_short_way() {
        let mut e = find_effect(REFRAME).unwrap().instance();
        assert_eq!(view_at(&e, Tick(5)), View::default());
        let v = |pan| View { pan, ..View::default() };
        set_view(&mut e, Tick(0), &v(170.0), true);
        set_view(&mut e, Tick(1000), &v(-170.0), false);
        assert!(VIEW_PARAMS.iter().all(|id| e.param(id).unwrap().keyframes.len() == 2));
        let turned = |e: &EffectInstance, t| view_at(e, Tick(t)).rotation().angle_to(v(170.0).rotation()).to_degrees();
        assert!((turned(&e, 500) - 10.0).abs() < 1e-6 && (turned(&e, 1000) - 20.0).abs() < 1e-6);
        for id in VIEW_PARAMS {
            e.param_mut(id).unwrap().keyframes[0].interp = Interpolation::EaseOut;
        }
        assert!((turned(&e, 250) - 5.0).abs() > 0.5, "eased");
    }
}
