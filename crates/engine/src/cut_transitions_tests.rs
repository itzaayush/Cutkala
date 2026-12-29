use filmcraft_project::{ClipId, Transition};
use filmcraft_time::{FrameRate, Tick};
use serde_json::{Value, json};

use crate::Session;

const R: FrameRate = FrameRate::FPS_30;

/// V1 and A1 of a 30 fps sequence with clips of `(source in, length)` frames, one after another, of
/// 300 frames of footage; the ids of the clips on `track`.
fn cut_together(track: &str, clips: &[(i64, i64)]) -> (Session, Vec<ClipId>) {
    let mut s = Session::default();
    s.execute("file.newSequence", json!({"fps": 30, "video": 1, "audio": 1})).unwrap();
    let audio = track.starts_with('A');
    let item = s.execute("file.newOfflineFile", json!({"fps": 30, "seconds": 10, "video": !audio, "audio": audio})).unwrap()["item"].clone();
    let mut at = 0;
    let mut ids = Vec::new();
    for (source_in, length) in clips {
        let p = json!({"item": item, "track": track, "time": R.tick_of(at).0, "sourceIn": R.tick_of(*source_in).0, "duration": R.tick_of(*length).0});
        ids.push(ClipId(s.execute("timeline.place", p).unwrap()["clips"][0].as_u64().unwrap()));
        at += length;
    }
    s.execute("timeline.select", json!({"clips": []})).unwrap();
    (s, ids)
}

fn select(s: &mut Session, clips: &[ClipId]) {
    s.execute("timeline.select", json!({"clips": clips.iter().map(|c| c.0).collect::<Vec<_>>()})).unwrap();
}

fn transitions(s: &Session) -> Vec<Transition> {
    s.active_sequence().unwrap().all_tracks().flat_map(|t| t.transitions.clone()).collect()
}

/// (effect, start frame, length in frames) of each transition.
fn spans(s: &Session) -> Vec<(String, i64, i64)> {
    transitions(s).iter().map(|t| (t.effect.effect.clone(), R.frame_at(t.start), R.frame_at(t.duration))).collect()
}

#[test]
fn a_dissolve_goes_on_every_cut_between_the_selected_clips_in_one_step() {
    let (mut s, ids) = cut_together("V1", &[(60, 90), (60, 90), (60, 90), (60, 90)]);
    select(&mut s, &ids[..3]);
    let steps = s.history.undo.len();
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 75, 30), ("cross_dissolve".into(), 165, 30)], "not the cut to the clip that is not selected");
    assert_eq!(s.history.undo.len(), steps + 1);
    // the other kind takes its place
    s.execute("sequence.dipCuts", json!({"frames": 10})).unwrap();
    assert_eq!(spans(&s), [("dip_to_black".into(), 85, 10), ("dip_to_black".into(), 175, 10)]);
}

#[test]
fn one_clip_an_edit_point_or_the_playhead_names_the_cut() {
    let (mut s, ids) = cut_together("V1", &[(60, 90), (60, 90), (60, 90)]);
    select(&mut s, &ids[2..]);
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 165, 30)]);
    s.undo().unwrap();
    select(&mut s, &[]);
    s.execute("trim.selectEditPoint", json!({"clip": ids[1].0, "edge": "in", "kind": "roll"})).unwrap();
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 75, 30)]);
    s.undo().unwrap();
    s.state.edit_points.clear();
    s.execute("playhead.set", json!({"frame": 175})).unwrap();
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 165, 30)]);
    s.undo().unwrap();
    s.execute("playhead.set", json!({"frame": 45})).unwrap();
    assert!(s.execute("sequence.dissolveCuts", json!({})).unwrap_err().to_string().contains("no cut"));
}

#[test]
fn a_dissolve_uses_the_footage_there_is_and_says_when_there_is_none() {
    // the first clip ends with its footage: the dissolve is over before the cut
    let (mut s, ids) = cut_together("V1", &[(210, 90), (60, 90)]);
    select(&mut s, &ids);
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 60, 30)]);
    // 6 frames before the second clip, none after the first
    let (mut s, ids) = cut_together("V1", &[(210, 90), (6, 90)]);
    select(&mut s, &ids);
    let r = s.execute("sequence.dissolveCuts", json!({})).unwrap();
    assert_eq!((spans(&s), &r["shortened"]), (vec![("cross_dissolve".into(), 84, 6)], &json!(1)));
    // none at all: refused with the reason, and a dip needs none
    let (mut s, ids) = cut_together("V1", &[(210, 90), (0, 90)]);
    select(&mut s, &ids);
    let why = s.execute("sequence.dissolveCuts", json!({})).unwrap_err().to_string();
    assert!(why.contains("enough extra footage") && why.contains("Dip to Black"), "{why}");
    assert!(transitions(&s).is_empty());
    s.execute("sequence.dipCuts", json!({})).unwrap();
    assert_eq!(spans(&s), [("dip_to_black".into(), 75, 30)]);
    // twice the speed uses the footage up twice as fast
    let (mut s, ids) = cut_together("V1", &[(0, 90), (20, 90)]);
    s.execute("clip.speedDuration", json!({"clips": [ids[1].0], "speed": 200})).unwrap();
    s.execute("sequence.dissolveCuts", json!({"clips": [ids[0].0, ids[1].0], "frames": 200})).unwrap();
    assert_eq!(spans(&s), [("cross_dissolve".into(), 80, 32)], "10 frames before the cut and half of the 45 after it");
}

#[test]
fn transitions_at_both_ends_of_a_short_clip_do_not_meet() {
    let (mut s, ids) = cut_together("V1", &[(60, 90), (60, 10), (60, 90)]);
    select(&mut s, &ids);
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    let t = transitions(&s);
    assert!(t[0].end() <= t[1].start, "{:?}", spans(&s));
}

fn fade(s: &mut Session, clip: ClipId, edge: &str, frames: i64) -> Value {
    s.execute("clip.setFade", json!({"clip": clip.0, "edge": edge, "frames": frames, "merge": true})).unwrap()
}

#[test]
fn fades_are_dragged_in_one_step_and_belong_to_their_clip_alone() {
    for (track, effect) in [("V1", "cross_dissolve"), ("A1", "constant_power")] {
        let (mut s, ids) = cut_together(track, &[(60, 90), (60, 90)]);
        let steps = s.history.undo.len();
        let first = fade(&mut s, ids[1], "in", 5);
        assert_eq!(fade(&mut s, ids[1], "in", 20)["transition"], first["transition"], "the same fade through a drag");
        assert_eq!(s.history.undo.len(), steps + 1);
        assert_eq!(spans(&s), [(effect.into(), 90, 20)]);
        assert_eq!((transitions(&s)[0].from, transitions(&s)[0].to), (None, Some(ids[1])), "the clip before keeps its end");
        // both fades of a clip share its length
        assert_eq!(fade(&mut s, ids[1], "out", 500)["frames"], 70);
        assert_eq!(spans(&s)[1], (effect.into(), 110, 70));
        // back at the edge there is none
        assert_eq!(fade(&mut s, ids[1], "in", 0)["transition"], Value::Null);
        assert_eq!(spans(&s).len(), 1);
    }
}

#[test]
fn a_fade_takes_the_place_of_the_transition_at_its_edge() {
    let (mut s, ids) = cut_together("V1", &[(60, 90), (60, 90)]);
    select(&mut s, &ids);
    s.execute("sequence.dissolveCuts", json!({})).unwrap();
    fade(&mut s, ids[0], "out", 12);
    assert_eq!(spans(&s), [("cross_dissolve".into(), 78, 12)]);
    assert_eq!(transitions(&s)[0].to, None);
    let track = &s.active_sequence().unwrap().video_tracks[0];
    assert_eq!(super::longest_fade(track, ids[0], false), Some(R.tick_of(78)));
    assert_eq!(super::fade_of(track, ids[0], true).map(|t| t.duration), Some(R.tick_of(12)));
    assert_eq!(super::fade_of(track, ids[1], false).map(|t| t.duration), None::<Tick>);
}
