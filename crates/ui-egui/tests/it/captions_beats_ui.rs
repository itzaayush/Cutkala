//! Headless UI tests of captions from speech (`panels::text::maker`) and of the beats of music
//! (Essential Sound ▸ Beats): one button makes the captions, a word is corrected in the list, another look
//! is one choice, and the beats' controls change what is marked in single steps.

use std::path::Path;
use std::sync::Arc;

use crate::support::{Drive, Launch, builder, demo_session, driver};
use craft_asr::transcribe::FixedTranscriber;
use filmcraft_engine::auto_captions;
use filmcraft_project::beats::{Beat, ClipBeats};
use filmcraft_project::{ClipId, Transcript, Word};
use filmcraft_time::Tick;
use serde_json::json;

driver!(Driver);

impl Driver {
    /// The demo project, whose first clip with sound says "Hello my dear friends".
    fn speaking(dir: &Path) -> Self {
        let mut session = demo_session();
        session.prefs_path = Some(dir.join("preferences.json"));
        let from = session.active_sequence().unwrap().audio_tracks[0].items[0].source_in;
        let sec = |s: f64| from + Tick::from_seconds_f64(s);
        let words = "Hello my dear friends".split(' ').enumerate().map(|(i, w)| Word::new(w, sec(0.3 + i as f64 * 0.4), sec(0.6 + i as f64 * 0.4)));
        let transcript = Transcript { language: "en".into(), words: words.collect(), ..Default::default() };
        session.transcriber = Some(Arc::new(FixedTranscriber { transcript: filmcraft_engine::transcript::to_asr(transcript), id: "fixed".into() }));
        let mut d = Driver::open(session, builder().with_step_dt(1.0 / 60.0));
        d.ok("ui.panel.show", json!({"panel": "Text"}));
        d.click("text.tab.Captions");
        d.frames(3);
        d
    }

    fn texts(&mut self) -> Vec<String> {
        auto_captions::titles(&self.app().session).map(|(_, t)| t.to_string()).collect()
    }

    fn steps(&mut self) -> usize {
        self.app().session.history.undo.len()
    }

    fn settle(&mut self) {
        for _ in 0..500 {
            self.frames(1);
            if auto_captions::running(&self.app().session).is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.frames(2);
    }
}

#[test]
fn one_button_makes_captions_that_can_be_corrected_and_restyled() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Driver::speaking(dir.path());
    let steps = d.steps();
    d.click("text.maker.make");
    d.settle();
    // the fake recogniser says the same in every clip; the first two captions are the first clip's
    assert_eq!(d.texts()[..2], ["Hello my", "dear friends"]);
    assert_eq!(d.steps(), steps + 1);

    let first = auto_captions::titles(&d.app().session).next().unwrap().0.id.0;
    d.click(&format!("text.maker.{first}.text"));
    d.key(egui::Key::A, egui::Modifiers::COMMAND);
    d.ok("ui.type", json!({"text": "Hello our"}));
    d.key(egui::Key::Enter, egui::Modifiers::NONE);
    d.frames(3);
    assert_eq!((d.texts()[0].as_str(), d.steps()), ("Hello our", steps + 2));

    d.ok("ui.set", json!({"text_tab": "Captions"}));
    let made = |d: &mut Driver| {
        let session = &d.app().session;
        let style = |it: &filmcraft_project::TrackItem| filmcraft_engine::text_studio::made_from(it.graphic.as_deref()).map(|m| m.0.to_string());
        auto_captions::titles(session).filter_map(|(it, _)| style(it)).collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(made(&mut d).into_iter().collect::<Vec<_>>(), ["caption-pop"]);
    d.app().session.execute("captions.look", json!({"style": "caption-line"})).unwrap();
    d.settle();
    assert_eq!(made(&mut d).into_iter().collect::<Vec<_>>(), ["caption-line"]);
    assert_eq!(d.texts()[0], "Hello our");
    d.click("text.maker.remove");
    d.frames(3);
    assert!(d.texts().is_empty() && d.has("text.maker.make"));
}

#[test]
fn the_beats_of_music_are_chosen_in_essential_sound() {
    let mut session = demo_session();
    let clip = session.active_sequence().unwrap().audio_tracks[0].items[0].id;
    session.execute("essentialSound.setType", json!({"clips": [clip.0], "type": "music"})).unwrap();
    session
        .edit_sequence("Beats", |q, _, _| {
            let (_, it) = q.find_item_mut(clip).unwrap();
            let at = |i: i64| it.source_in + Tick::from_seconds_f64(0.25 + i as f64 * 0.5);
            let beats = (0..8).map(|i| Beat { at: at(i), place: (i % 4) as u8, strength: 1.0 }).collect();
            it.beats = Some(Box::new(ClipBeats { beats, bpm: 120.0, ..ClipBeats::default() }));
            Ok(())
        })
        .unwrap();
    session.state.selection = vec![clip];
    let mut d = Driver::open(session, builder().with_step_dt(1.0 / 60.0));
    d.ok("ui.panel.show", json!({"panel": "EssentialSound"}));
    d.click("essentialSound.tab.Edit");
    d.frames(3);
    let shown = |d: &mut Driver, clip: ClipId| d.app().session.active_sequence().unwrap().find_item(clip).unwrap().1.beats.as_ref().map(|b| b.shown().count());
    assert_eq!(shown(&mut d, clip), Some(8));
    d.ok("ui.click", json!({"id": "beats.every.2"}));
    d.frames(2);
    assert_eq!(shown(&mut d, clip), Some(2), "every bar");
    d.ok("ui.click", json!({"id": "beats.clear"}));
    d.frames(2);
    assert_eq!(shown(&mut d, clip), None);
    assert!(d.has("beats.find"));
}
