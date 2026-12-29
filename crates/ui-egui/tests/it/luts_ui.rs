//! Headless UI tests of the LUTs panel (`panels::luts`): LUTs imported from files show on the clip,
//! one click grades it, and playback stops the pictures. Set `FILMCRAFT_UI_SNAPSHOT_DIR=<dir>` to
//! also write `luts.png`.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::channel;

use crate::support::{Drive, builder, demo_session, driver, save_snapshot, start, with_snapshots};
use craft::host::{Picked, ScriptedFiles};
use craft::window::system::NoWindows;
use egui_kittest::kittest::Queryable;
use filmcraft_color::{Lut, Lut3d};
use filmcraft_ui_egui::{
    FilmcraftApp,
    framework::{self, HostServices},
};
use serde_json::json;

driver! {
    Driver { files: Arc<ScriptedFiles> }
}

impl Driver {
    /// The demo project in the Color workspace with the LUTs panel in front; the library is in `dir`.
    fn new(dir: &Path) -> Self {
        let mut session = demo_session();
        session.prefs_path = Some(dir.join("preferences.json"));
        let (tx, rx) = channel();
        let files = Arc::new(ScriptedFiles::held());
        let host_files = files.clone();
        let app = FilmcraftApp::new(session, &egui::Context::default()).with_control(rx);
        let harness = with_snapshots(builder()).build_eframe(move |cc| {
            framework::install_headless_with(&cc.egui_ctx, Arc::new(NoWindows), HostServices { files: host_files, ..HostServices::headless() });
            app
        });
        let mut d = start(Driver { harness, tx, files });
        d.ok("ui.set", json!({"workspace": "Color"}));
        d.ok("ui.panel.show", json!({"panel": "Luts"}));
        d.frames(3);
        d
    }

    /// The name of the clip's look.
    fn look(&mut self, clip: u64) -> String {
        let project = self.app().session.project.clone();
        let seq = self.app().session.active_sequence().unwrap();
        let grade = seq.find_item(filmcraft_project::ClipId(clip)).unwrap().1.effects.iter().find(|e| e.effect == "lumetri");
        match grade.and_then(|e| e.param("look_lut")).map(|p| p.value.clone()) {
            Some(filmcraft_project::ParamValue::Text(t)) => filmcraft_render::luts::label(Some(&project), &t),
            _ => "no Color Grading".into(),
        }
    }
}

#[test]
fn imported_luts_show_on_the_clip_and_one_click_applies_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut picked = Vec::new();
    for (name, k) in [("Amber Evening", [1.2, 0.95, 0.6]), ("Blue Hour", [0.6, 0.85, 1.25]), ("Forest", [0.7, 1.1, 0.7])] {
        let path = dir.path().join(format!("{name}.cube"));
        std::fs::write(&path, Lut::from_cube(Lut3d::from_fn(9, |c| [0, 1, 2].map(|i| (c[i] * k[i]).min(1.0)))).to_cube()).unwrap();
        picked.push(path);
    }
    let bad = dir.path().join("Damaged.cube");
    std::fs::write(&bad, "LUT_3D_SIZE 2\n0 0 0\nnot a colour\n").unwrap();
    picked.push(bad);

    let mut d = Driver::new(dir.path());
    // no clip selected: the one under the playhead
    let clip = {
        let session = &d.app().session;
        let seq = session.active_sequence().unwrap();
        let t = session.playhead();
        seq.video_tracks.iter().rev().find_map(|track| track.item_at(t)).unwrap().id.0
    };
    d.click("luts.import");
    d.frames(2);
    assert!(d.files.answer(Picked::Paths(picked)).is_some(), "the open panel was asked");
    d.wait_for("luts.item.Forest.cube");
    let status = d.app().ui.status.clone();
    assert!(status.contains("3 LUTs imported") && status.contains("Damaged.cube: line 3"), "{status}");
    let shown = d.ids("luts.item.").len();
    d.wait_until("the pictures", |d| d.app().lut_gallery.pictures() >= 6);

    let undo = d.app().session.history.undo.len();
    d.click("luts.item.Blue Hour.cube");
    d.frames(3);
    assert_eq!((d.look(clip).as_str(), d.app().session.history.undo.len()), ("Blue Hour", undo + 1));
    assert!(d.has("lumetri.param.look_intensity"), "the strength slider shows");
    d.exec("lutLibrary.setFavourite", json!({"id": "Forest.cube"}));
    d.frames(4);
    let [amber, forest] = ["luts.item.Amber Evening.cube", "luts.item.Forest.cube"].map(|id| d.expect_rect(id));
    assert!((forest[1], forest[0]) < (amber[1], amber[0]), "the favourite comes first: {forest:?} {amber:?}");
    save_snapshot(&mut d, 6, "luts.png");

    // while the sequence plays, no picture follows it; they catch up once it stops
    // (the pictures of the change above come first: they follow once it has rested)
    let mut jobs = d.app().lut_gallery.jobs();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(400));
        d.frames(3);
        let now = d.app().lut_gallery.jobs();
        if std::mem::replace(&mut jobs, now) == now {
            break;
        }
    }
    d.app().session.execute("playhead.set", json!({"seconds": 2.0})).unwrap();
    d.app().play(1.0);
    for _ in 0..10 {
        d.frames(3);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(d.app().playback.playing);
    assert_eq!(d.app().lut_gallery.jobs(), jobs);
    d.app().stop();
    d.app().session.execute("playhead.set", json!({"seconds": 1.0})).unwrap();
    d.wait_until("the pictures of the new frame", |d| d.app().lut_gallery.jobs() > jobs + 6);

    d.click("luts.item.none");
    d.frames(3);
    assert_eq!(d.look(clip), "None");
    let count = |d: &mut Driver| d.exec("lutLibrary.list", json!({}))["luts"].as_array().unwrap().len();
    assert_eq!((count(&mut d), shown > 4), (3, true), "{shown} tiles");

    // deleting asks first, with how many clips use the LUT; the clip keeps its look
    d.click("luts.item.Forest.cube");
    let ask = |d: &mut Driver| {
        d.ok("ui.click", json!({"id": "luts.item.Forest.cube", "button": "right"}));
        d.frames(2);
        d.click("luts.menu.remove");
        d.frames(2);
    };
    ask(&mut d);
    let said = d.ok("ui.inspect", json!({}))["dialogs"].to_string();
    assert!(d.has("deleteLut.ok") && count(&mut d) == 3, "{said}");
    d.harness.get_by_label_contains("1 clip in this project uses it");
    d.click("deleteLut.cancel");
    assert_eq!(count(&mut d), 3);
    ask(&mut d);
    d.click("deleteLut.ok");
    d.frames(3);
    assert_eq!((count(&mut d), d.look(clip).as_str()), (2, "Forest"));
}
