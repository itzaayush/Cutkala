//! Headless UI tests of the question about a camera's log footage (`panels::camera_lut`): the
//! host's open panel picks the LUT, and each answer is kept or not. Set
//! `FILMCRAFT_UI_SNAPSHOT_DIR=<dir>` to also write `camera-lut.png`.

use std::sync::Arc;
use std::sync::mpsc::channel;

use crate::support::{Drive, builder, demo_session, driver, save_snapshot, start, with_snapshots};
use craft::host::{Picked, ScriptedFiles};
use craft::window::system::NoWindows;
use filmcraft_engine::camera::Question;
use filmcraft_ui_egui::{
    FilmcraftApp,
    framework::{self, HostServices},
};
use serde_json::json;

driver! {
    Driver { files: Arc<ScriptedFiles> }
}

impl Driver {
    /// The demo project just after an import met a new camera.
    fn new() -> Self {
        let mut session = demo_session();
        session.state.camera_questions.push(Question { camera: "DJI OsmoAction6".into(), colour_mode: "D-Log M".into() });
        let (tx, rx) = channel();
        let files = Arc::new(ScriptedFiles::held());
        let host_files = files.clone();
        let app = FilmcraftApp::new(session, &egui::Context::default()).with_control(rx);
        let harness = with_snapshots(builder()).build_eframe(move |cc| {
            framework::install_headless_with(&cc.egui_ctx, Arc::new(NoWindows), HostServices { files: host_files, ..HostServices::headless() });
            app
        });
        let mut d = start(Driver { harness, tx, files });
        d.frames(3);
        assert!(d.asks(), "the question is open");
        d
    }

    fn asks(&mut self) -> bool {
        self.ok("ui.inspect", json!({}))["dialogs"].as_array().unwrap().iter().any(|dialog| dialog["key"] == "cameraLut")
    }

    fn remembered(&mut self) -> Option<String> {
        self.app().session.prefs.media.camera_luts.get("DJI OsmoAction6 D-Log M").cloned()
    }
}

#[test]
fn a_new_camera_is_asked_about_and_the_answer_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let cube = dir.path().join("dlogm.cube");
    std::fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();

    let mut d = Driver::new();
    save_snapshot(&mut d, 2, "camera-lut.png");
    d.ok("ui.click", json!({"label": "Choose LUT…"}));
    d.frames(3);
    assert!(d.files.answer(Picked::Paths(vec![cube.clone()])).is_some(), "the open panel was asked");
    d.frames(3);
    assert_eq!((d.asks(), d.remembered()), (false, Some(cube.to_string_lossy().into_owned())));

    let mut d = Driver::new();
    d.ok("ui.click", json!({"label": "Leave It Flat"}));
    d.frames(3);
    assert_eq!((d.asks(), d.remembered()), (false, Some(String::new())));

    // closing the question is no answer: the next import from the camera asks again
    let mut d = Driver::new();
    d.ok("ui.key", json!({"key": "Escape"}));
    d.frames(3);
    assert_eq!((d.asks(), d.remembered()), (false, None));
}