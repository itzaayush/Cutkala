//! The Captions tab without captions: it offers to make them from speech, and still to bring subtitles.

use super::caption_option_drag_ui::Driver;
use crate::support::{Drive, Launch};
use serde_json::json;

#[test]
fn an_empty_captions_tab_offers_speech_and_subtitles() {
    let mut d = Driver::demo_snap_off();
    d.ok("ui.panel.show", json!({"panel": "Text"}));
    d.ok("ui.click", json!({"id": "text.tab.Captions"}));
    d.frames(5);
    let panel = d.rect("text.tab.Captions").expect("the tab");
    for id in [
        "text.maker.language",
        "text.maker.quality",
        "text.maker.style",
        "text.maker.words",
        "text.maker.make",
        "text.captions.newTrack",
        "text.captions.import",
    ] {
        let r = d.rect(id).unwrap_or_else(|| panic!("{id}"));
        assert!(r.min.y > panel.max.y && r.width() > 40.0, "{id}: {r:?}");
    }
    // a subtitle track brings its own page, and a switch between the two
    d.click("text.captions.newTrack");
    d.frames(3);
    assert!(d.has("text.captions.search") && !d.has("text.maker.make"));
    d.app().ui.caption_subtitles = Some(false);
    d.frames(2);
    assert!(d.has("text.maker.make") && !d.has("text.captions.search"));
    d.click("text.captions.showTrack");
    d.frames(2);
    assert!(d.has("text.captions.search"));
}
