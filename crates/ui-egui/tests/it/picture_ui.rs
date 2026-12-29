//! Headless UI test of Steady and Remove Background: chosen from a clip's menu, and what Effect Controls and the
//! Program monitor say about them (`panels::picture`).

use crate::support::{Drive, Launch, driver};
use filmcraft_engine::project::picture::{background_of, steady_of};
use filmcraft_testkit::require_ffmpeg;
use serde_json::json;

driver!(Driver);

impl Driver {
    fn choose(&mut self, clip: u64, menu: &str, row: &str) {
        self.ok("ui.click", json!({"id": format!("timeline.clip.{clip}"), "button": "right"}));
        self.frames(3);
        self.click(&format!("timeline.clipMenu.{menu}"));
        self.click(&format!("timeline.clipMenu.{menu}.{row}"));
        self.frames(3);
    }
}

#[test]
fn a_clip_is_steadied_and_cut_out_from_its_menu() {
    let _ = require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("walk.mp4");
    let shaken = "mandelbrot=s=400x240:rate=30:end_scale=0.3:start_scale=0.3,crop=320:180:'40+4*sin(30*t)':'30+4*cos(25*t)'";
    let made = std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", shaken, "-t", "1", "-pix_fmt", "yuv420p"]).arg(&path).status();
    assert!(made.unwrap().success());
    let mut d = Driver::demo();
    let item = d.exec("file.import", json!({"paths": [path.to_string_lossy()]}))["items"][0].clone();
    let clip = d.exec("file.newSequenceFromClip", json!({"items": [item]}))["clips"][0].as_u64().unwrap();
    d.ok("ui.panel.show", json!({"panel": "EffectControls"}));
    d.frames(3);
    let shown = |d: &mut Driver| {
        let it = d.app().session.active_sequence().unwrap().find_item(filmcraft_engine::project::ClipId(clip)).unwrap().1.clone();
        (steady_of(&it).map(|s| s.0), background_of(&it).map(|b| b.1))
    };
    d.choose(clip, "steady", "strong");
    assert_eq!(shown(&mut d), (Some(2), None));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while d.exec("picture.info", json!({"clip": clip}))["steady"]["progress"]["state"] != "ready" {
        assert!(std::time::Instant::now() < deadline, "the footage is looked through");
        std::thread::sleep(std::time::Duration::from_millis(50));
        d.frames(1);
    }
    d.frames(3);
    assert!(d.has("picture.steady"), "says how much the picture is enlarged");
    d.choose(clip, "background", "blur");
    assert_eq!(shown(&mut d), (Some(2), Some(1)));
    d.choose(clip, "steady", "off");
    d.choose(clip, "background", "off");
    assert_eq!(shown(&mut d), (None, None));
    assert!(!d.has("picture.steady"));
}
