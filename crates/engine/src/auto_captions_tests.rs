use std::sync::Arc;

use super::*;
use craft_asr::transcribe::{FixedTranscriber, Transcriber};
use filmcraft_project::Word;

fn sec(t: f64) -> Tick {
    Tick::from_seconds_f64(t)
}

fn word(text: &str, start: f64, end: f64) -> SeqWord {
    SeqWord { text: text.into(), start: sec(start), end: sec(end), clip: ClipId(1), item: ItemId(1), index: 0, track: 0, speaker: None, confidence: 1.0 }
}

/// `text` spoken evenly from `start`, a word every 0.4 s.
fn speech(text: &str, start: f64) -> Vec<SeqWord> {
    text.split_whitespace().enumerate().map(|(i, w)| word(w, start + i as f64 * 0.4, start + i as f64 * 0.4 + 0.35)).collect()
}

/// The demo project with somebody speaking in its first clip with sound: "Hello my dear friends. Let us
/// go outside now", each word 0.4 s after the other.
fn session(dir: &std::path::Path) -> Session {
    let mut s = Session { prefs_path: Some(dir.join("preferences.json")), ..Session::default() };
    s.execute("file.openDemoProject", json!({})).unwrap();
    let q = s.active_sequence().unwrap();
    let from = q.audio_tracks[0].items[0].source_in;
    let mut t = Transcript { language: "en".into(), ..Default::default() };
    for (i, w) in "Hello my dear friends. Let us go outside now".split_whitespace().enumerate() {
        let at = 0.2 + i as f64 * 0.4;
        t.words.push(Word::new(w, from + sec(at), from + sec(at + 0.35)));
    }
    // only the first clip speaks
    let first = q.audio_tracks[0].items[0].id;
    s.transcriber = Some(Arc::new(FixedTranscriber { transcript: transcript::to_asr(t), id: "fixed".into() }) as Arc<dyn Transcriber>);
    s.edit_sequence("Only one", |q, _, _| {
        q.audio_tracks.iter_mut().flat_map(|t| &mut t.items).filter(|it| it.id != first).for_each(|it| it.enabled = false);
        Ok(())
    })
    .unwrap();
    s
}

fn texts(s: &Session) -> Vec<String> {
    titles(s).map(|(_, t)| t.to_string()).collect()
}

fn said(s: &Session, n: usize) -> Vec<f32> {
    let (it, _) = titles(s).nth(n).unwrap();
    it.effects[spoken_layer(it).unwrap()].layer.as_ref().unwrap().said.clone()
}

#[test]
fn sentences_are_parted_evenly_and_never_across_a_pause() {
    let mut words = speech("One two three four five six seven. Eight", 0.0);
    words.extend(speech("nine ten", 9.0));
    let sizes = |per| part(&words, per).iter().map(ExactSizeIterator::len).collect::<Vec<_>>();
    assert_eq!(sizes(3), [3, 2, 2, 1, 2]);
    assert_eq!(sizes(1), [1; 10]);
    assert_eq!(sizes(0), [7, 1, 2]);
    // long words stand in smaller groups than were asked for
    let long = speech("internationalisation considerations notwithstanding", 0.0);
    assert_eq!(part(&long, 3).len(), 3);
    assert!(part(&[], 3).is_empty());
}

#[test]
fn a_caption_stays_until_the_next_unless_there_is_a_pause() {
    let mut words = speech("Hello there. General", 1.0);
    words.extend(speech("silence", 5.0));
    let made = captions(&words, 2, FrameRate::FPS_25);
    let bounds: Vec<(f64, f64)> = made.iter().map(|c| (c.range.start.seconds(), c.range.end().seconds())).collect();
    assert_eq!(made.iter().map(|c| c.words.join(" ")).collect::<Vec<_>>(), ["Hello there", "General", "silence"]);
    assert_eq!(bounds[0], (1.0, 1.8), "up to the next caption");
    assert!((bounds[1].1 - (2.15 + LINGER)).abs() < 0.03, "a little after the last word: {bounds:?}");
    assert_eq!(made[0].said, [0.0, 0.4]);
}

#[test]
fn captions_are_one_step_on_their_own_track_in_the_free_part_of_a_reel() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    s.edit_sequence("Reel", |q, _, _| {
        (q.settings.width, q.settings.height) = (1080, 1920);
        Ok(())
    })
    .unwrap();
    let (before, steps, tracks) = (s.project.clone(), s.history.undo.len(), s.active_sequence().unwrap().video_tracks.len());
    let made = s.execute("captions.make", json!({"words": 2, "style": "caption-box"})).unwrap();
    assert_eq!(texts(&s), ["Hello my", "dear friends", "Let us", "go outside", "now"], "{made}");
    assert_eq!(s.history.undo.len(), steps + 1);
    let q = s.active_sequence().unwrap();
    assert_eq!((q.video_tracks.len(), q.video_tracks.last().unwrap().name.as_str()), (tracks + 1, TRACK));
    let start = q.audio_tracks[0].items[0].start;
    let safe = studio::safe_area((1080, 1920));
    for (it, _) in titles(&s) {
        for b in studio::boxes(&it.effects, (1080, 1920)) {
            let r = b.bounds();
            assert!(r[0] >= safe[0] - 1.0 && r[1] >= safe[1] - 1.0 && r[2] <= safe[2] + 1.0 && r[3] <= safe[3] + 1.0, "{r:?} is outside {safe:?}");
        }
    }
    let (first, _) = titles(&s).next().unwrap();
    assert!((first.start - start - sec(0.2)).seconds().abs() < 0.05);
    assert_eq!(studio::prefs(&s).captions, Choices { style: "caption-box".into(), words: 2, ..Choices::default() }, "the choice is remembered");

    // again, with other lines: the old ones go
    s.execute("captions.make", json!({"words": 0})).unwrap();
    assert_eq!(texts(&s), ["Hello my dear friends.", "Let us go outside now"]);
    assert_eq!(s.active_sequence().unwrap().video_tracks.len(), tracks + 1, "on the same track");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(*s.project == *before, "with the transcript");
}

#[test]
fn a_correction_keeps_the_time_and_reaches_transcript_and_title() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    s.execute("captions.make", json!({"words": 4})).unwrap();
    assert_eq!(texts(&s), ["Hello my dear friends", "Let us go", "outside now"]);
    let (times, steps) = (said(&s, 0), s.history.undo.len());
    let clip = |s: &Session, n: usize| titles(s).nth(n).unwrap().0.id.0;
    let heard = |s: &Session| transcript::sequence_words(s).into_iter().map(|w| w.text).collect::<Vec<_>>().join(" ");

    let c = clip(&s, 0);
    s.execute("captions.correct", json!({"clip": c, "text": "Hello my old friends"})).unwrap();
    assert_eq!((said(&s, 0), s.history.undo.len()), (times.clone(), steps + 1));
    assert_eq!(heard(&s), "Hello my old friends. Let us go outside now");
    // two words where one was: they share its time
    s.execute("captions.correct", json!({"clip": c, "text": "Hello my very old friends"})).unwrap();
    let five = said(&s, 0);
    assert_eq!((five.len(), five[0], five[1], five[4]), (5, times[0], times[1], times[3]));
    assert!(five.is_sorted(), "{five:?}");
    assert_eq!(heard(&s), "Hello my very old friends. Let us go outside now");

    // the other way round: a word of the transcript
    s.execute("transcript.setWord", json!({"word": 8, "text": "inside,"})).unwrap();
    assert_eq!(texts(&s)[2], "inside now");
    assert_eq!(heard(&s), "Hello my very old friends. Let us go inside, now");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((texts(&s)[2].as_str(), heard(&s).contains("outside")), ("outside now", true), "one step");

    // captions made anew know the corrections, without listening again
    s.transcriber = None;
    s.execute("captions.make", json!({"words": 1})).unwrap_err();
    s.transcriber = Some(Arc::new(FixedTranscriber { transcript: Default::default(), id: "fixed".into() }));
    s.execute("captions.make", json!({"words": 1})).unwrap();
    assert_eq!(texts(&s)[2..5], ["very", "old", "friends"]);
    // an empty caption goes
    let c = clip(&s, 0);
    s.execute("captions.correct", json!({"clip": c, "text": " "})).unwrap();
    assert_eq!(texts(&s)[0], "my");
}

#[test]
fn another_look_keeps_words_and_times() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    s.execute("captions.make", json!({"words": 3, "style": "caption-pop"})).unwrap();
    let (was, times, steps) = (texts(&s), said(&s, 1), s.history.undo.len());
    let r = s.execute("captions.look", json!({"style": "caption-line"})).unwrap();
    assert_eq!((texts(&s), said(&s, 1), s.history.undo.len()), (was.clone(), times.clone(), steps + 1), "{r}");
    assert!(titles(&s).all(|(it, _)| studio::made_from(it.graphic.as_deref()).is_some_and(|m| m.0 == "caption-line")));
    // a title restyled by itself in the Text Studio stays a caption
    let clip = titles(&s).nth(1).unwrap().0.id.0;
    s.execute("text.addStyle", json!({"style": "caption-box", "clip": clip})).unwrap();
    assert_eq!((texts(&s), said(&s, 1)), (was, times));
    let r = s.execute("captions.clear", json!({})).unwrap();
    assert!(r["captions"].as_u64().unwrap() > 1 && titles(&s).next().is_none());
    assert!(s.execute("captions.look", json!({"style": "caption-line"})).is_err());
}

#[test]
fn in_the_background_nothing_is_stored_before_all_is_ready() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let steps = s.history.undo.len();
    let made = s.execute("captions.make", json!({"wait": false})).unwrap();
    assert!(made["job"].is_u64(), "{made}");
    // the editor goes on meanwhile
    s.execute("timeline.setPlayhead", json!({"time": 0})).ok();
    for _ in 0..600 {
        s.poll_persistence();
        if running(&s).is_none() {
            break;
        }
        assert!(titles(&s).next().is_none() && s.project.transcripts.is_empty());
        assert!(s.execute("captions.make", json!({"wait": false})).is_err() || running(&s).is_none());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(titles(&s).count() > 2 && s.project.transcripts.len() == 1, "{:?}", texts(&s));
    assert_eq!(s.history.undo.len(), steps + 1, "transcript and titles are one step");
}

#[test]
fn music_is_not_listened_to_and_only_what_plays_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let (items, sound) = unheard(&s, &Choices::default());
    assert_eq!(items.len(), 1);
    assert!(sound > 1.0);
    let clip = s.active_sequence().unwrap().audio_tracks[0].items[0].id;
    s.edit_sequence("Music", |q, _, _| {
        let (_, it) = q.find_item_mut(clip).unwrap();
        it.essential = Some(filmcraft_project::essential::EssentialSound::new(filmcraft_project::essential::AudioType::Music));
        Ok(())
    })
    .unwrap();
    assert!(unheard(&s, &Choices::default()).0.is_empty());
    assert!(s.execute("captions.make", json!({})).is_err(), "nothing to listen to");

    let mut t = Transcript::default();
    t.hear(TimeRange::from_bounds(sec(10.0), sec(20.0)));
    t.hear(TimeRange::from_bounds(sec(19.0), sec(30.0)));
    assert!(t.has_heard(TimeRange::from_bounds(sec(12.0), sec(29.0))) && !t.has_heard(TimeRange::from_bounds(sec(5.0), sec(12.0))));
}
