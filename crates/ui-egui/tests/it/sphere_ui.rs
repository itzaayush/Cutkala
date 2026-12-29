//! Headless UI tests of looking around in a 360° clip on the Program monitor (`panels::sphere_look`) and
//! of the 360 panel (`panels::sphere`), on a small imitation of a DJI recording. Set
//! `FILMCRAFT_UI_SNAPSHOT_DIR=<dir>` to also write `sphere.png`.

use std::sync::mpsc::channel;

use crate::support::{Drive, builder, driver, save_snapshot, start, with_snapshots};
use filmcraft_engine::Session;
use filmcraft_sphere::View;
use filmcraft_testkit::osv::{self, Recording};
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::{Value, json};

driver!(Driver);

const FRAME: (f64, f64) = (1080.0, 1920.0);

impl Driver {
    /// A Reel with a 360° clip, selected, and a flat one after it; their ids.
    fn reel(dir: &std::path::Path) -> (Self, u64, u64) {
        let path = dir.join("CAM_0001.OSV");
        assert!(osv::write(&path, &Recording { side: 256, frames: 90, ..Default::default() }));
        let (tx, rx) = channel();
        let app = FilmcraftApp::new(Session::default(), &egui::Context::default()).with_control(rx);
        let harness = with_snapshots(builder()).build_eframe(move |cc| {
            filmcraft_ui_egui::framework::install_headless(&cc.egui_ctx);
            app
        });
        let mut d = start(Driver { harness, tx });
        d.exec("file.newProject", json!({"name": "Reel"}));
        d.exec("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30}));
        let item = d.exec("file.import", json!({"paths": [path.to_string_lossy()]}))["items"][0].clone();
        let mut place =
            |seconds: f64| d.exec("timeline.place", json!({"item": item, "track": "V1", "seconds": seconds, "audio": false}))["clips"][0].as_u64().unwrap();
        let (clip, flat) = (place(0.0), place(5.0));
        let seq = d.app().session.state.active_sequence.unwrap();
        // the second one shows as a flat clip does
        let project = std::sync::Arc::make_mut(&mut d.app().session.project);
        project
            .sequence_mut(seq)
            .unwrap()
            .find_item_mut(filmcraft_project::ClipId(flat))
            .unwrap()
            .1
            .effects
            .retain(|e| e.effect != filmcraft_project::sphere::REFRAME);
        d.ok("ui.set", json!({"workspace": "Reels"}));
        d.exec("playhead.set", json!({"seconds": 1.0}));
        d.exec("timeline.select", json!({"clips": [clip]}));
        d.frames(6);
        (d, clip, flat)
    }

    fn info(&mut self, clip: u64) -> Value {
        self.exec("sphere.info", json!({"clip": clip}))
    }

    fn view(&mut self, clip: u64) -> View {
        let v = self.info(clip)["view"].clone();
        let n = |k: &str| v[k].as_f64().unwrap();
        View { pan: n("pan"), tilt: n("tilt"), roll: n("roll"), fov: n("fov"), curve: n("curve") / 100.0 }
    }

    fn steps(&mut self) -> usize {
        self.app().session.history.undo.len()
    }

    /// Clicks the middle of the picture.
    fn press(&mut self) {
        let r = self.expect_rect("program.picture");
        self.ok("ui.click", json!({"x": r[0] + r[2] / 2.0, "y": r[1] + r[3] / 2.0}));
    }

    /// Drags between two points of the picture, in shares of it.
    fn drag(&mut self, from: [f64; 2], to: [f64; 2]) {
        let r = self.expect_rect("program.picture");
        // the picture fills the canvas's height, in its middle
        let w = r[3] * FRAME.0 / FRAME.1;
        let at = |p: [f64; 2]| json!({"x": r[0] + (r[2] - w) / 2.0 + w * p[0], "y": r[1] + r[3] * p[1]});
        self.ok("ui.drag", json!({"from": at(from), "to": at(to), "steps": 5}));
        self.frames(3);
    }
}

#[test]
fn the_picture_is_dragged_zoomed_and_rolled() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut d, clip, _) = Driver::reel(dir.path());
    let (before, steps) = (d.view(clip), d.steps());
    let (from, to) = ([0.4, 0.45], [0.7, 0.6]);
    d.drag(from, to);
    let after = d.view(clip);
    let px = |p: [f64; 2]| ((p[0] - 0.5) * FRAME.0, (0.5 - p[1]) * FRAME.1);
    let held = before.rotation().rotate(before.ray(px(from).0, px(from).1, FRAME.0, FRAME.1));
    let shows = after.point(after.rotation().inverse().rotate(held), FRAME.0, FRAME.1).unwrap();
    assert!((shows[0] - px(to).0).abs() < 12.0 && (shows[1] - px(to).1).abs() < 12.0, "{shows:?} for {:?}", px(to));
    assert_eq!((d.steps(), after.roll), (steps + 1, 0.0), "one step");

    let zoom = d.app().ui.program.zoom;
    d.ok("ui.scroll", json!({"id": "program.picture", "dy": 80.0}));
    d.frames(3);
    let near = d.view(clip);
    assert!(near.fov < after.fov - 5.0, "{near:?}");
    d.ok("ui.scroll", json!({"id": "program.picture", "dy": 40.0, "shift": true}));
    d.frames(3);
    let turned = d.view(clip);
    assert!(turned.roll.abs() > 0.5 && turned.fov == near.fov, "{turned:?}");
    assert_eq!(d.app().ui.program.zoom, zoom, "the monitor's own zoom stays");

    // a view with keyframes gets one where the playhead is
    d.exec("sphere.addKeyframe", json!({"clip": clip}));
    d.exec("playhead.set", json!({"seconds": 2.0}));
    d.frames(3);
    d.drag([0.5, 0.5], [0.3, 0.5]);
    let info = d.info(clip);
    assert_eq!((info["keyframes"].as_array().unwrap().len(), &info["atKeyframe"], &info["keyframes"][1]["interp"]), (2, &json!(true), &json!("bezier")));
    let steps = d.steps();
    d.exec("edit.undo", json!({}));
    assert_eq!((d.info(clip)["keyframes"].as_array().unwrap().len(), d.steps()), (1, steps - 1));
}

#[test]
fn the_panel_comes_with_a_360_clip_and_leaves_flat_ones_alone() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let (mut d, clip, flat) = Driver::reel(dir.path());
    d.wait_for("sphere.look.tinyPlanet");
    d.wait_until("the pictures of the looks", |d| filmcraft_ui_egui::panels::sphere::pictures(d.app()) == 5);
    save_snapshot(&mut d, 6, "sphere.png");
    d.click("sphere.look.tinyPlanet");
    d.frames(3);
    assert_eq!(d.info(clip)["look"], "tinyPlanet");
    let steps = d.steps();
    let r = d.expect_rect("sphere.pan");
    d.ok("ui.drag", json!({"from": {"x": r[0] + r[2] * 0.3, "y": r[1] + r[3] / 2.0}, "to": {"x": r[0] + r[2] * 0.5, "y": r[1] + r[3] / 2.0}, "steps": 5}));
    d.frames(3);
    assert_ne!(d.view(clip).pan, 0.0);
    assert_eq!(d.steps(), steps + 1);

    // a click on the picture keeps it ready to look around, and a flat clip has its box
    d.press();
    d.frames(4);
    assert!(!d.has("program.transform"));
    d.exec("playhead.set", json!({"seconds": 6.0}));
    d.exec("timeline.select", json!({"clips": [flat]}));
    d.frames(4);
    assert!(!d.has("sphere.pan"), "the panel left");
    let before = d.steps();
    d.drag([0.5, 0.5], [0.6, 0.5]);
    assert_eq!(d.steps(), before, "there is nothing to look around in");
    d.exec("effects.select", json!({"clip": flat, "effect": "motion"}));
    d.frames(4);
    assert!(d.has("program.transform"));

    // it also comes when the workspace is opened with the clip selected already
    d.ok("ui.set", json!({"workspace": "Editing"}));
    d.exec("timeline.select", json!({"clips": [clip]}));
    d.frames(4);
    d.ok("ui.set", json!({"workspace": "Reels"}));
    d.wait_for("sphere.pan");
}
