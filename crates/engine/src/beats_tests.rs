use filmcraft_audio_dsp::remix::test_music;

use super::*;

const SR: u32 = 48_000;

/// 32 seconds of music at 120 BPM on A1 from 2 s, found or not; the true beats in seconds.
fn session() -> (Session, ClipId, Vec<f64>) {
    let (m, truth) = test_music(SR, 120.0, 16, 3);
    let mut s = Session::default();
    s.execute("file.newSequence", json!({"name": "beats", "audio": 2, "video": 1})).unwrap();
    let both: Vec<f32> = (0..m[0].len()).flat_map(|i| [m[0][i], m[1][i]]).collect();
    let item = crate::commands::import_bytes(&mut s, "/music.wav", crate::previews::write_wav_f32(&both, SR).into(), None).unwrap();
    let r = s.execute("timeline.place", json!({"item": item.0, "audioTrack": "A1", "seconds": 2.0})).unwrap();
    let c = ClipId(r["clips"][0].as_u64().unwrap());
    s.execute("timeline.select", json!({"clips": [c.0]})).unwrap();
    (s, c, truth.iter().map(|t| 2.0 + *t as f64 / f64::from(SR)).collect())
}

/// Three pictures of 3, 0.7 and 4 seconds on V1 from 2.1 s, one after another with gaps.
fn pictures(s: &mut Session) -> Vec<ClipId> {
    let mut out = Vec::new();
    for (at, seconds) in [(2.1, 3.0), (6.0, 0.7), (9.0, 4.0)] {
        s.execute("edit.deselectAll", json!({})).unwrap();
        let r = s.execute("graphics.newText", json!({"text": "x", "time": Tick::from_seconds_f64(at).0, "seconds": seconds})).unwrap();
        out.push(ClipId(r["clip"].as_u64().unwrap()));
    }
    out
}

fn clip(s: &Session, c: ClipId) -> TrackItem {
    s.active_sequence().unwrap().find_item(c).unwrap().1.clone()
}

fn on_a_beat(t: Tick, truth: &[f64]) -> bool {
    // a beat is known to a few milliseconds and stands on the nearest frame
    truth.iter().any(|b| (b - t.seconds()).abs() < 0.03)
}

#[test]
fn beats_are_found_kept_with_the_clip_and_chosen_without_listening_again() {
    let (mut s, c, truth) = session();
    let steps = s.history.undo.len();
    let r = s.execute("beats.find", json!({})).unwrap();
    let found = &r["clips"][0];
    assert!((found["bpm"].as_f64().unwrap() - 120.0).abs() < 1.0, "{found}");
    let times = clip(&s, c).beat_times();
    let hit = truth.iter().filter(|t| times.iter().any(|(b, _)| (b.seconds() - **t).abs() < 0.03)).count();
    assert!(hit * 100 >= truth.len() * 95, "{hit} of {}", truth.len());
    let bars = times.iter().filter(|b| b.1).count();
    assert!((14..=17).contains(&bars), "{bars} bars");
    assert_eq!(s.history.undo.len(), steps + 1);

    let jobs = s.jobs.len();
    s.execute("beats.find", json!({"every": 4})).unwrap();
    assert_eq!((clip(&s, c).beat_times().len(), s.jobs.len()), (bars, jobs), "no new listening");
    assert!(s.execute("beats.find", json!({"every": 3})).is_err());
    // the slider of the sensitivity is one step
    let steps = s.history.undo.len();
    for v in [60, 50, 40] {
        s.execute("beats.find", json!({"sensitivity": v, "merge": true})).unwrap();
    }
    assert_eq!(s.history.undo.len(), steps + 1);

    // it moves and trims with the clip
    s.execute("beats.find", json!({"every": 1, "sensitivity": 100})).unwrap();
    s.edit_sequence("Trim", |q, _, _| {
        let (_, it) = q.find_item_mut(c).unwrap();
        filmcraft_edit::move_edge(it, filmcraft_edit::Edge::In, Tick::from_seconds_f64(4.0), true);
        Ok(())
    })
    .unwrap();
    let after = clip(&s, c).beat_times();
    assert!(after.len() < times.len() && after.iter().all(|(t, _)| on_a_beat(*t, &truth) && t.seconds() > 5.9));
    s.execute("beats.clear", json!({})).unwrap();
    assert!(clip(&s, c).beats.is_none());
}

#[test]
fn a_background_search_can_be_stopped() {
    let (mut s, c, _) = session();
    let job = s.execute("beats.find", json!({"wait": false})).unwrap()["job"].as_u64().unwrap();
    s.execute("jobs.cancel", json!({"job": job})).unwrap();
    for _ in 0..500 {
        s.poll_persistence();
        if running(&s).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(running(&s).is_none() && clip(&s, c).beats.is_none());
    s.execute("beats.find", json!({"wait": false})).unwrap();
    for _ in 0..2000 {
        s.poll_persistence();
        if running(&s).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(clip(&s, c).beats.is_some());
}

#[test]
fn a_clip_is_split_at_the_beats_in_one_step() {
    let (mut s, c, truth) = session();
    assert!(s.execute("beats.split", json!({})).is_err(), "no beats yet");
    s.execute("beats.find", json!({"every": 4})).unwrap();
    let shown = pictures(&mut s);
    let steps = s.history.undo.len();
    // a picture is cut at the beats of the music under it
    let r = s.execute("beats.split", json!({"clips": [shown[2].0]})).unwrap();
    assert_eq!(r["cuts"], 2, "4 seconds hold two bars' beginnings: {r}");
    let q = s.active_sequence().unwrap();
    let cuts: Vec<Tick> = q.video_tracks.iter().flat_map(|t| &t.items).filter(|it| it.start.seconds() > 9.01).map(|it| it.start).collect();
    assert!(cuts.len() == 2 && cuts.iter().all(|t| on_a_beat(*t, &truth)), "{cuts:?}");
    assert_eq!((s.history.undo.len(), s.state.selection.len()), (steps + 1, 3));
    // the music itself, at its own; every piece keeps its beats
    let bars = clip(&s, c).beat_times().len();
    s.execute("beats.split", json!({"clips": [c.0]})).unwrap();
    let pieces: Vec<TrackItem> = s.active_sequence().unwrap().audio_tracks[0].items.clone();
    assert!(pieces.len() >= bars, "{} pieces", pieces.len());
    assert!(pieces[1..].iter().all(|it| on_a_beat(it.start, &truth) && it.beats.is_some()));
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active_sequence().unwrap().audio_tracks[0].items.len(), 1);
}

#[test]
fn clips_are_laid_from_beat_to_beat() {
    let (mut s, c, truth) = session();
    s.execute("beats.find", json!({"sensitivity": 100})).unwrap();
    let shown = pictures(&mut s);
    let all: Vec<u64> = shown.iter().map(|c| c.0).chain([c.0]).collect();
    let steps = s.history.undo.len();
    let music = clip(&s, c);
    let r = s.execute("beats.cutTo", json!({"clips": all, "beats": 4})).unwrap();
    assert_eq!((r["clips"].as_u64(), s.history.undo.len()), (Some(3), steps + 1), "{r}");
    assert_eq!(clip(&s, c), music, "the music stays");
    let laid: Vec<TrackItem> = shown.iter().map(|c| clip(&s, *c)).collect();
    assert!((laid[0].start.seconds() - 2.0).abs() < 0.05, "it begins on the nearest beat");
    for (i, it) in laid.iter().enumerate() {
        assert!(on_a_beat(it.start, &truth) && on_a_beat(it.end(), &truth), "{i}: {:?}", it.range());
        assert!((it.duration.seconds() - 2.0).abs() < 0.05, "four beats of half a second");
        assert!(i == 0 || laid[i - 1].end() == it.start, "without a gap");
    }
    // one more clip stands in the way of longer ones
    let other = s.execute("graphics.newText", json!({"text": "y", "time": Tick::from_seconds_f64(8.5).0, "seconds": 1.0, "track": 0})).unwrap();
    assert!(other["clip"].is_u64());
    let before = s.project.clone();
    let e = s.execute("beats.cutTo", json!({"clips": shown.iter().map(|c| c.0).collect::<Vec<_>>(), "beats": 8})).unwrap_err().to_string();
    assert!(e.contains("in the way") && *s.project == *before, "{e}");
}

#[test]
fn the_row_goes_on_after_the_music() {
    let row: Vec<Tick> = (0..5).map(|i| Tick(i * 100)).collect();
    assert_eq!((beat_at(&row, 3), beat_at(&row, 6)), (Tick(300), Tick(600)));
    assert!(beat_at(&row[..1], 2) > Tick::ZERO);
}
