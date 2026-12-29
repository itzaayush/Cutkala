//! One-click editing for creators: fade handles on clips, transitions on cuts, easing buttons,
//! quick speeds and the clip light that stays on, driven headless through the control channel.

use egui::{Pos2, vec2};
use filmcraft_project::{ClipId, Interpolation, TrackKind, Transition};
use serde_json::json;

use super::timeline_transition_move_ui::{Driver, zoomed};
use crate::support::{Drive, demo_session};

/// Two clips of 48 frames that touch, on V1 and A1 at 24 fps, with footage beyond the cut.
fn two_clips() -> Driver {
    let mut s = demo_session();
    s.execute("file.newSequence", json!({"name": "Two clips", "fps": 24})).unwrap();
    let rate = s.sequence_rate();
    for at in [0, 48] {
        let p = json!({"item": 5, "time": rate.tick_of(at).0, "sourceIn": rate.tick_of(24).0, "duration": rate.tick_of(48).0});
        s.execute("timeline.place", p).unwrap();
    }
    s.execute("timeline.select", json!({"clips": []})).unwrap();
    zoomed(s)
}

fn clip(d: &mut Driver, kind: TrackKind, at: usize) -> ClipId {
    d.sequence().tracks(kind)[0].items[at].id
}

fn transitions(d: &mut Driver, kind: TrackKind) -> Vec<Transition> {
    d.sequence().tracks(kind)[0].transitions.clone()
}

/// The middle of a clip's fade handle, which shows once the pointer is over the clip.
fn handle(d: &mut Driver, clip: ClipId, edge: &str) -> Pos2 {
    let over = d.rect(&format!("timeline.clip.{}", clip.0)).center();
    d.pointer(over, None);
    d.pointer(over, None);
    d.rect(&format!("timeline.clip.{}.{edge}", clip.0)).center()
}

fn drag(d: &mut Driver, from: Pos2, dx: f32) {
    d.pointer(from, None);
    d.pointer(from, Some(true));
    for step in 1..=6 {
        d.pointer(from + vec2(dx * step as f32 / 6.0, 0.0), None);
    }
    d.pointer(from + vec2(dx, 0.0), Some(false));
    d.frames(2);
}

/// Dragging a corner's dot fades that clip's picture or sound in one undo step; Escape and a drag
/// back to the corner take the fade away. 60 points are a second.
#[test]
fn a_fade_is_dragged_out_of_a_clip_s_corner() {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let mut d = two_clips();
        let second = clip(&mut d, kind, 1);
        let range = d.sequence().tracks(kind)[0].items[1].range();
        let steps = d.app().session.history.undo.len();
        let from = handle(&mut d, second, "fadeIn");
        drag(&mut d, from, 30.0);
        let fades = transitions(&mut d, kind);
        assert_eq!((fades.len(), fades[0].from, fades[0].to), (1, None, Some(second)), "{kind:?}");
        assert!((fades[0].duration.seconds() - 0.5).abs() < 0.05, "{} s", fades[0].duration.seconds());
        assert_eq!(d.app().session.history.undo.len(), steps + 1, "one step for the drag");
        assert_eq!(d.sequence().tracks(kind)[0].items[1].range(), range, "the clip is neither moved nor trimmed");

        let from = handle(&mut d, second, "fadeOut");
        drag(&mut d, from, -15.0);
        assert_eq!(transitions(&mut d, kind)[1].from, Some(second));

        // Escape while dragging gives the fade its length back
        let kept = transitions(&mut d, kind);
        let from = handle(&mut d, second, "fadeIn");
        d.pointer(from, None);
        d.pointer(from, Some(true));
        d.pointer(from + vec2(10.0, 0.0), None);
        d.pointer(from + vec2(20.0, 0.0), None);
        assert_ne!(transitions(&mut d, kind), kept);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        d.harness.input_mut().events.push(escape);
        d.frames(1);
        d.pointer(from + vec2(20.0, 0.0), Some(false));
        d.frames(2);
        assert_eq!(transitions(&mut d, kind), kept);

        let from = handle(&mut d, second, "fadeIn");
        drag(&mut d, from, -60.0);
        assert_eq!(transitions(&mut d, kind).len(), 1, "back in the corner there is no fade");
    }
}

/// A clicked clip, track button or fade handle has the keyboard: Space plays all the same, and only a
/// control the keyboard went to takes it.
#[test]
fn space_plays_after_a_click_on_the_timeline() {
    let mut d = two_clips();
    let first = clip(&mut d, TrackKind::Video, 0);
    let space = |d: &mut Driver, raw: bool| {
        for want in [true, false] {
            if raw {
                let key = |pressed| egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
                d.harness.input_mut().events.push(key(true));
                d.frames(1);
                d.harness.input_mut().events.push(key(false));
            } else {
                d.ok("ui.key", json!({"key": "Space"}));
            }
            d.frames(1);
            assert_eq!(d.app().playback.playing, want, "raw: {raw}");
        }
    };
    let at = d.rect(&format!("timeline.clip.{}", first.0)).center();
    d.pointer(at, None);
    d.pointer(at, Some(true));
    d.pointer(at, Some(false));
    d.frames(2);
    assert_eq!(d.app().session.state.selection.first(), Some(&first));
    space(&mut d, true);
    d.click(&format!("timeline.clip.{}", first.0));
    space(&mut d, false);
    assert_eq!(d.app().session.state.selection.first(), Some(&first), "the clip stays selected");
    d.ok("ui.focus", json!({"id": "timeline.crossDissolve"}));
    d.frames(2);
    d.ok("ui.key", json!({"key": "Space"}));
    d.frames(2);
    assert!(!d.app().playback.playing, "Space presses the button the keyboard is on");
}

#[test]
fn the_toolbar_and_the_cut_s_menu_put_a_transition_on_the_cut() {
    let mut d = two_clips();
    let clips = [0, 1].map(|at| clip(&mut d, TrackKind::Video, at).0);
    d.exec("timeline.select", json!({"clips": clips}));
    d.click("timeline.crossDissolve");
    let on = |d: &mut Driver| transitions(d, TrackKind::Video).iter().map(|t| t.effect.effect.clone()).collect::<Vec<_>>();
    assert_eq!(on(&mut d), ["cross_dissolve"]);
    d.click("timeline.dipToBlack");
    assert_eq!(on(&mut d), ["dip_to_black"]);
    d.exec("edit.undo", json!({}));
    d.exec("edit.undo", json!({}));
    d.exec("timeline.select", json!({"clips": []}));
    // no cut in reach: the status line says what to do
    d.exec("playhead.set", json!({"frame": 10}));
    d.click("timeline.crossDissolve");
    assert!(d.app().ui.status.contains("select two clips"), "{}", d.app().ui.status);
}

#[test]
fn one_click_eases_the_selected_keyframes_or_all_of_them() {
    let mut d = two_clips();
    let first = clip(&mut d, TrackKind::Video, 0);
    for (frame, value) in [(0, 100.0), (24, 120.0), (40, 100.0)] {
        let time = d.app().session.sequence_rate().tick_of(frame).0;
        d.exec("effects.setParam", json!({"clip": first.0, "effect": "motion", "param": "scale", "value": value, "keyframe": true, "time": time}));
    }
    d.exec("timeline.select", json!({"clips": [first.0]}));
    d.ok("ui.panel.show", json!({"panel": "EffectControls"}));
    d.frames(3);
    let eases = |d: &mut Driver| {
        let q = d.sequence();
        q.find_item(first).unwrap().1.effect("motion").unwrap().param("scale").unwrap().keyframes.iter().map(|k| k.interp).collect::<Vec<_>>()
    };
    d.click("effectControls.easing.bezier");
    assert_eq!(eases(&mut d), [Interpolation::Bezier; 3]);
    let at = d.sequence().find_item(first).unwrap().1.effects.iter().position(|e| e.effect == "motion").unwrap();
    let time = d.sequence().find_item(first).unwrap().1.effects[at].params["scale"].keyframes[1].time;
    let key = filmcraft_ui_egui::state::KeyframeRef { clip: first.0, effect: at, param: "scale".into(), mask: None, time };
    d.app().ui.keyframe_selection = vec![key];
    d.frames(2);
    d.click("effectControls.easing.linear");
    assert_eq!(eases(&mut d), [Interpolation::Bezier, Interpolation::Linear, Interpolation::Bezier]);
}

#[test]
fn a_quick_speed_keeps_the_sound_s_pitch() {
    let mut d = two_clips();
    let second = clip(&mut d, TrackKind::Video, 1);
    d.exec("timeline.select", json!({"clips": [second.0]}));
    d.menu("clip.speedDuration");
    d.click("speedDuration.quick.50");
    let shown = d.ok("ui.inspect", json!({}))["dialogs"].to_string();
    assert!(shown.contains("50.0") && shown.contains("00:00:04:00"), "the duration follows: {shown}");
    d.click("speedDuration.ok");
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let it = d.sequence().tracks(kind)[0].items[1].clone();
        assert_eq!((it.speed, it.maintain_pitch), (0.5, true), "{kind:?}");
    }
}

#[test]
fn the_clipped_light_stays_until_it_is_clicked() {
    let mut d = two_clips();
    d.ok("ui.panel.show", json!({"panel": "AudioMeters"}));
    d.frames(2);
    assert!(!d.has("audioMeters.clipped"));
    let mix = filmcraft_render::mixer::MASTER.0;
    d.app().clipped.insert(mix);
    d.frames(30);
    assert!(d.has("audioMeters.clipped"), "it does not go out by itself");
    d.click("audioMeters.clipped");
    assert!(!d.has("audioMeters.clipped") && d.app().clipped.is_empty());
}
