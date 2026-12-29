//! Headless UI tests of the Text Studio (`panels::text_studio`): a click on a style adds a title ready
//! for typing, a slider drag is one undo step, selected characters are styled alone, and a theme of
//! the user's own changes in place.

use std::path::Path;

use crate::support::{Drive, Launch, builder, demo_session, driver};
use filmcraft_project::graphic::layer_indices;
use filmcraft_project::{ClipId, EffectInstance, ParamValue, TrackItem};
use serde_json::json;

driver!(Driver);

impl Driver {
    /// The demo project in the Reels workspace with the Text Studio in front; the library is in `dir`.
    fn studio(dir: &Path) -> Self {
        let mut session = demo_session();
        session.prefs_path = Some(dir.join("preferences.json"));
        session.state.selection.clear();
        let mut d = Driver::open(session, builder().with_step_dt(1.0 / 60.0));
        d.ok("ui.set", json!({"workspace": "Reels"}));
        d.ok("ui.panel.show", json!({"panel": "TextStudio"}));
        d.frames(3);
        d
    }

    fn steps(&mut self) -> usize {
        self.app().session.history.undo.len()
    }

    fn title(&mut self) -> TrackItem {
        let session = &self.app().session;
        let clip: ClipId = *session.state.selection.first().expect("a selected title");
        session.active_sequence().unwrap().find_item(clip).unwrap().1.clone()
    }

    /// The layer the panel edits.
    fn layer(&mut self) -> EffectInstance {
        let (title, layer) = (self.title(), self.app().session.state.graphic_layers[0]);
        title.effects[layer_indices(&title.effects)[layer]].clone()
    }

    fn value(&mut self, id: &str) -> ParamValue {
        self.layer().param(id).unwrap().value.clone()
    }
}

#[test]
fn a_click_on_a_style_adds_a_title_ready_for_typing() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Driver::studio(dir.path());
    let undo = d.steps();
    d.wait_for("textStudio.style.title-reveal");
    d.wait_until("the pictures of the cards", |d| filmcraft_ui_egui::panels::text_studio::previews(d.app()).0 >= 4);
    d.click("textStudio.style.title-reveal");
    d.frames(4);
    assert_eq!(d.steps(), undo + 1);
    let title = d.title();
    assert!(d.app().session.playhead() > title.start, "the playhead is where the words can be seen");
    d.ok("ui.type", json!({"text": "My Trip"}));
    d.frames(2);
    assert_eq!(d.value("text"), ParamValue::Text("My Trip".into()), "typing replaces the sample");

    // a click on another style restyles it and keeps the words
    d.click("textStudio.style.title-soft-blur");
    d.frames(3);
    assert_eq!((d.title().id, d.value("text")), (title.id, ParamValue::Text("My Trip\none day in the hills".into())));

    // only the card under the pointer moves
    d.ok("ui.move", json!({"id": "textStudio.style.title-reveal"}));
    d.wait_until("the card under the pointer to move", |d| filmcraft_ui_egui::panels::text_studio::previews(d.app()).1);
    d.ok("ui.move", json!({"id": "textStudio.search"}));
    d.wait_until("it to rest", |d| !filmcraft_ui_egui::panels::text_studio::previews(d.app()).1);
}

#[test]
fn a_slider_drag_is_one_undo_step_and_a_double_click_resets_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Driver::studio(dir.path());
    d.exec("text.addStyle", json!({"style": "title-soft-blur", "text": "Letters"}));
    d.click("textStudio.tab.text");
    d.wait_for("textStudio.tracking");
    let undo = d.steps();
    let at = |fx: f64| json!({"id": "textStudio.tracking", "fx": fx, "fy": 0.5});
    d.ok("ui.drag", json!({"from": at(0.1), "to": at(0.5), "steps": 8}));
    d.frames(3);
    let spaced = d.value("tracking").as_f64().unwrap();
    assert!(spaced > 100.0, "{spaced}");
    assert_eq!(d.steps(), undo + 1);
    // long enough after the drag to be a double click of its own
    d.frames(40);
    d.ok("ui.click", json!({"id": "textStudio.tracking", "fx": 0.3, "fy": 0.5, "count": 2}));
    d.frames(3);
    assert_eq!(d.value("tracking").as_f64(), Some(0.0));

    // with characters selected in the picture, only these change
    let clip = d.title().id.0;
    d.ok("ui.set", json!({"gfxEdit": {"clip": clip, "layer": 0, "caret": 3, "anchor": 0}}));
    d.frames(2);
    d.click("textStudio.underline");
    d.frames(2);
    let layer = d.layer();
    let runs = &layer.layer.as_ref().unwrap().runs;
    assert_eq!((runs.len(), runs[0].start, runs[0].end, runs[0].style.underline), (1, 0, 3, Some(true)));
    assert_eq!(d.value("underline"), ParamValue::Bool(false));
}

#[test]
fn a_movement_and_a_theme_of_ones_own_are_a_click_each() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Driver::studio(dir.path());
    d.exec("text.addStyle", json!({"style": "title-reveal", "text": ["Up", "and away"]}));
    d.click("textStudio.tab.animate");
    d.wait_for("textStudio.move.8");
    let undo = d.steps();
    d.click("textStudio.move.8");
    d.frames(2);
    assert_eq!((d.value("in_move"), d.steps()), (ParamValue::Choice(8), undo + 1));
    assert!(d.app().playback.playing, "it plays once");
    d.app().stop();

    d.click("textStudio.tab.colour");
    d.wait_for("textStudio.themeCopy");
    d.click("textStudio.themeCopy");
    d.wait_for("textStudio.own.accent");
    let panel = d.expect_rect("panel.TextStudio");
    for _ in 0..40 {
        let row = d.expect_rect("textStudio.own.round");
        if row[1] + row[3] < panel[1] + panel[3] - 20.0 {
            break;
        }
        d.ok("ui.scroll", json!({"x": panel[0] + 60.0, "y": panel[1] + panel[3] * 0.7, "dy": -60.0}));
        d.frames(20);
    }
    let row = d.expect_rect("textStudio.own.round");
    assert!(row[1] > panel[1] && row[1] + row[3] < panel[1] + panel[3], "{row:?} in {panel:?}");
    let undo = d.steps();
    let at = |fx: f64| json!({"id": "textStudio.own.round", "fx": fx, "fy": 0.5});
    d.ok("ui.drag", json!({"from": at(0.2), "to": at(0.6), "steps": 6}));
    d.frames(3);
    assert_eq!(d.steps(), undo + 1, "{:?}", d.find_element("textStudio.own.round"));
    let themes = d.exec("text.themes", json!({}));
    let mine = &themes["themes"][0];
    assert!(mine["id"] == themes["current"] && mine["mine"] == json!(true));
    assert!(mine["radius"].as_f64().unwrap() > 0.4, "{mine}");
}
