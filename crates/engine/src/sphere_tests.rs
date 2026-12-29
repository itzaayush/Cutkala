//! 360° footage in a project: what is imported, how its clips are placed, and what they show.

use std::path::{Path, PathBuf};

use filmcraft_project::{ClipId, ItemId, sphere};
use filmcraft_sphere::Layout;
use filmcraft_testkit::osv::{self, Recording, colour};
use serde_json::{Value, json};

use crate::Session;
use crate::media_test_util::tmp_dir;

fn record(dir: &Path, name: &str, r: &Recording) -> PathBuf {
    let path = dir.join(name);
    assert!(osv::write(&path, r), "{name}");
    path
}

fn import(s: &mut Session, path: &Path) -> ItemId {
    let r = s.execute("file.import", json!({"paths": [path.to_string_lossy()]})).unwrap();
    ItemId(r["items"][0].as_u64().unwrap_or_else(|| panic!("{r}")))
}

fn place(s: &mut Session, item: ItemId, seconds: f64) -> ClipId {
    let r = s.execute("timeline.place", json!({"item": item.0, "track": "V1", "seconds": seconds, "audio": false})).unwrap();
    ClipId(r["clips"][0].as_u64().unwrap())
}

/// The signal in the middle of the Program monitor.
fn middle(s: &Session, seconds: f64) -> [f64; 3] {
    let img = s.render_program_at(0.25, filmcraft_time::Tick::from_seconds_f64(seconds)).unwrap();
    let px = img.over_black_rgba8();
    let i = (img.h / 2 * img.w + img.w / 2) * 4;
    [0, 1, 2].map(|c| f64::from(px[i + c]) / 255.0)
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.03)
}

fn motion_scale(s: &Session, clip: ClipId) -> f64 {
    s.active_sequence().unwrap().find_item(clip).unwrap().1.effect("motion").unwrap().f64_at("scale", filmcraft_time::Tick::ZERO)
}

fn set(s: &mut Session, clip: ClipId, param: &str, value: Value) {
    s.execute("effects.setParam", json!({"clip": clip.0, "effect": sphere::REFRAME, "param": param, "value": value})).unwrap();
}

#[test]
fn a_recording_comes_with_its_light_copy_and_fills_the_frame() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-import");
    // the copy holds every other picture
    let path = record(&root, "CAM_0001.OSV", &Recording { side: 256, frames: 20, fps: 50, ..Default::default() });
    let copy = record(&root, "CAM_0001.LRF", &Recording { side: 128, frames: 10, fps: 25, copy: true, ..Default::default() });
    let mut s = Session::default();
    let item = import(&mut s, &path);
    let m = s.project.item(item).unwrap().as_media().unwrap();
    assert_eq!(m.interpret.sphere, Some(Layout::DualFisheye));
    assert_eq!(m.proxy, Some(filmcraft_project::MediaRef::File { path: copy.to_string_lossy().into_owned() }));
    s.execute("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30})).unwrap();
    let clip = place(&mut s, item, 0.0);
    let effects = &s.active_sequence().unwrap().find_item(clip).unwrap().1.effects;
    let first = effects.iter().find(|e| e.def().is_some_and(|d| !d.intrinsic)).unwrap();
    assert_eq!((first.effect.as_str(), motion_scale(&s, clip)), (sphere::REFRAME, 100.0));
    for proxies in [false, true] {
        s.media.set_use_proxies(proxies);
        set(&mut s, clip, "pan", json!(0.0));
        assert!(near(middle(&s, 0.1), colour([0.0, 1.0, 0.0])), "ahead: {:?}", middle(&s, 0.1));
        set(&mut s, clip, "pan", json!(90.0));
        assert!(near(middle(&s, 0.1), colour([1.0, 0.0, 0.0])), "right, on the join: {:?}", middle(&s, 0.1));
        set(&mut s, clip, "pan", json!(180.0));
        assert!(near(middle(&s, 0.1), colour([0.0, -1.0, 0.0])), "behind: {:?}", middle(&s, 0.1));
        set(&mut s, clip, "tilt", json!(90.0));
        assert!(near(middle(&s, 0.1), colour([0.0, 0.0, 1.0])), "up: {:?}", middle(&s, 0.1));
        set(&mut s, clip, "tilt", json!(0.0));
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The names of all files in a folder and those in it.
fn walk(dir: &Path) -> Vec<String> {
    let inside = std::fs::read_dir(dir).map(|d| d.flatten().collect::<Vec<_>>()).unwrap_or_default();
    inside.iter().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.file_name().to_string_lossy().into_owned()] }).collect()
}

/// Both files of an Insta360 recording are one item, seen the same in its small copy.
#[test]
fn an_insta360_recording_of_two_files_is_one_item() {
    use filmcraft_testkit::insv::{self, Kept};
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-insta");
    let files = insv::write(&root, &Recording { side: 256, frames: 40, fps: 100, ..Default::default() }, Kept::Files, "X3").unwrap();
    // the copy holds every fourth picture
    let copy = insv::write(&root, &Recording { side: 128, frames: 10, fps: 25, ..Default::default() }, Kept::Together, "X3").unwrap();
    let mut s = Session::default();
    let paths: Vec<_> = files.iter().rev().map(|f| f.to_string_lossy()).collect();
    let r = s.execute("file.import", json!({"paths": paths})).unwrap();
    assert_eq!(r["items"].as_array().map(Vec::len), Some(1), "{r}");
    let item = ItemId(r["items"][0].as_u64().unwrap());
    let m = s.project.item(item).unwrap().as_media().unwrap();
    assert_eq!(m.interpret.sphere, Some(Layout::DualFisheye));
    assert_eq!(m.proxy, Some(filmcraft_project::MediaRef::File { path: copy[0].to_string_lossy().into_owned() }));
    s.execute("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30})).unwrap();
    let clip = place(&mut s, item, 0.0);
    assert_eq!(info(&mut s, clip, 0)["steady"]["available"], true);
    for proxies in [false, true] {
        s.media.set_use_proxies(proxies);
        for (pan, d) in [(0.0, [0.0, -1.0, 0.0]), (90.0, [-1.0, 0.0, 0.0]), (180.0, [0.0, 1.0, 0.0])] {
            set(&mut s, clip, "pan", json!(pan));
            assert!(near(middle(&s, 0.1), colour(d)), "{pan}, proxies {proxies}: {:?}", middle(&s, 0.1));
        }
    }
    // copies take the other half along
    s.execute("file.save", json!({"path": root.join("a.cutkala").to_string_lossy()})).unwrap();
    let to = root.join("collected");
    s.execute("file.projectManager", json!({"destination": to.to_string_lossy(), "wait": true})).unwrap();
    let held = |dir: &Path| walk(dir).iter().filter(|n| n.ends_with(".insv")).count();
    assert_eq!(held(&to), 2, "{:?}", walk(&to));
    let to = root.join("ingested");
    s.execute("project.ingestSettings", json!({"enabled": true, "action": "copy", "destination": to.to_string_lossy()})).unwrap();
    let r = s.execute("file.import", json!({"paths": [files[0].to_string_lossy()]})).unwrap();
    assert_eq!(held(&to), 2, "{r}");
    let copied = ItemId(r["items"][0].as_u64().unwrap());
    assert!(matches!(&s.project.item(copied).unwrap().as_media().unwrap().media, filmcraft_project::MediaRef::File { path } if Path::new(path).starts_with(&to)), "{r}");
    // without its other half
    std::fs::remove_file(&files[1]).unwrap();
    let r = Session::default().execute("file.import", json!({"paths": [files[0].to_string_lossy()]}));
    let why = r.map_or_else(|e| e.to_string(), |r| r.to_string());
    assert!(why.contains("_10_001.insv in the same folder"), "{why}");
    let _ = std::fs::remove_dir_all(&root);
}

/// What was measured is kept with whether it was, and with how the gyro sits.
#[test]
fn a_kept_seam_comes_back_whole() {
    use filmcraft_sphere::Stitch;
    for (measured, axes) in [(true, None), (false, Some(0)), (true, Some(23))] {
        let s = Stitch { measured, axes, ..Stitch::default() };
        assert_eq!(super::read_seam(&super::seam_bytes(&s)), Some(s));
    }
}

#[test]
fn footage_is_taken_as_flat_or_360_by_hand() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-interpret");
    let path = record(&root, "a.osv", &Recording { side: 128, frames: 6, ..Default::default() });
    let mut s = Session::default();
    let item = import(&mut s, &path);
    s.execute("file.newSequence", json!({"name": "Wide", "width": 640, "height": 360, "fps": 30})).unwrap();
    let clip = place(&mut s, item, 0.0);
    let has_view = |s: &Session| s.active_sequence().unwrap().find_item(clip).unwrap().1.effects.iter().any(|e| e.effect == sphere::REFRAME);
    assert!(has_view(&s));
    let r = s.execute("clip.interpretFootage", json!({"items": [item.0], "sphere": "none"})).unwrap();
    assert_eq!(r["sphere"], "none");
    assert!(!has_view(&s));
    assert!(!near(middle(&s, 0.1), colour([0.0, 1.0, 0.0])), "both lenses' pictures, with their edges in the middle");
    s.execute("clip.interpretFootage", json!({"items": [item.0], "sphere": "dualFisheye"})).unwrap();
    assert!(has_view(&s));
    assert!(near(middle(&s, 0.1), colour([0.0, 1.0, 0.0])));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(!has_view(&s));
    assert!(s.execute("clip.interpretFootage", json!({"items": [item.0], "sphere": "round"})).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

/// A sequence of 1080 x 1920 with a recording in it.
fn reel(s: &mut Session, path: &Path) -> (ItemId, ClipId) {
    let item = import(s, path);
    s.execute("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30})).unwrap();
    let clip = place(s, item, 0.0);
    (item, clip)
}

fn info(s: &mut Session, clip: ClipId, time: i64) -> Value {
    s.execute("sphere.info", json!({"clip": clip.0, "time": time})).unwrap()
}

#[test]
fn a_drag_is_one_step_and_a_keyframe_holds_a_whole_view() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-view");
    let path = record(&root, "a.osv", &Recording { side: 128, frames: 60, ..Default::default() });
    let mut s = Session::default();
    let (_, clip) = reel(&mut s, &path);
    for pan in [10.0, 20.0, 30.0] {
        s.execute("sphere.setView", json!({"clip": clip.0, "pan": pan, "merge": "drag"})).unwrap();
    }
    let r = info(&mut s, clip, 0);
    assert_eq!((r["view"]["pan"].as_f64(), r["look"].as_str()), (Some(30.0), Some("wide")));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(info(&mut s, clip, 0)["view"]["pan"], 0.0);
    s.execute("sphere.setView", json!({"clip": clip.0, "look": "tinyPlanet"})).unwrap();
    let r = info(&mut s, clip, 0);
    assert_eq!((r["look"].as_str(), r["view"]["tilt"].as_f64(), r["layout"].as_str()), (Some("tinyPlanet"), Some(-90.0), Some("dualFisheye")));

    let second = filmcraft_time::TICKS_PER_SECOND;
    s.execute("sphere.addKeyframe", json!({"clip": clip.0, "time": 0, "interp": "easeOut"})).unwrap();
    s.execute("sphere.setView", json!({"clip": clip.0, "look": "flat", "time": second})).unwrap();
    let r = info(&mut s, clip, second);
    assert_eq!(r["keyframes"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!((r["atKeyframe"].as_bool(), r["keyframes"][1]["time"].as_i64(), r["keyframes"][0]["interp"].as_str()), (Some(true), Some(second), Some("easeOut")));
    s.execute("sphere.removeKeyframe", json!({"clip": clip.0, "time": second})).unwrap();
    assert_eq!(info(&mut s, clip, 0)["keyframes"].as_array().unwrap().len(), 1);

    s.execute("sphere.setSteady", json!({"clip": clip.0, "mode": "horizon", "strength": 70})).unwrap();
    assert_eq!(info(&mut s, clip, 0)["steady"], json!({"mode": "horizon", "strength": 70.0, "available": true}));
    assert!(s.execute("sphere.setSteady", json!({"clip": clip.0, "mode": "glued"})).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

/// The seam is measured once, and found again when the file is opened another time.
#[test]
fn the_seam_is_measured_once_and_kept() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-seam");
    let path = record(&root, "a.osv", &Recording { side: 480, frames: 12, noise: 6, ..Default::default() });
    let session = || {
        let mut s = Session::default();
        s.prefs_path = Some(root.join("prefs.json"));
        s
    };
    let mut s = session();
    let item = import(&mut s, &path);
    let before = s.render_revision();
    s.execute("sphere.measureSeam", json!({"item": item.0, "wait": true})).unwrap();
    assert!(s.render_revision() > before, "the monitors draw again");
    let kept = s.media.stitch(item).unwrap();
    let mut again = session();
    let item = import(&mut again, &path);
    super::poll(&mut again);
    assert!(again.jobs.is_empty(), "read, not measured");
    let read = again.media.stitch(item).unwrap();
    assert_eq!((read.measured, &read.columns, read.falloff), (kept.measured, &kept.columns, kept.falloff));
    assert!(super::read_seam(b"CUTSEAM1 and too little").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

/// A bright spot on dark ground goes round the camera; the view goes with it, over the join.
#[test]
fn the_view_follows_a_subject_with_ordinary_keyframes() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("sphere-follow");
    let path = record(&root, "a.osv", &Recording { side: 480, frames: 75, turn: 1.0, spot: true, ..Default::default() });
    let mut s = Session::default();
    let (_, clip) = reel(&mut s, &path);
    s.execute("sphere.setView", json!({"clip": clip.0, "pan": 50.0, "tilt": 5.0})).unwrap();
    s.execute("sphere.follow", json!({"clip": clip.0, "at": [0.5, 0.5], "from": 0, "wait": true})).unwrap();
    let r = info(&mut s, clip, 0);
    let keys = r["keyframes"].as_array().unwrap().len();
    assert!((2..12).contains(&keys), "{keys} keyframes");
    let rate = filmcraft_time::FrameRate::FPS_30;
    for n in [0, 30, 60, 74] {
        let want = osv::SPOT + n as f64;
        let v = info(&mut s, clip, rate.tick_of(n).0)["view"].clone();
        let off = (v["pan"].as_f64().unwrap() - want + 180.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() < 6.0 && v["tilt"].as_f64().unwrap().abs() < 12.0, "frame {n}: {v}, the spot is at {want}");
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(info(&mut s, clip, 0)["keyframes"].as_array().unwrap().len(), 0, "one step");
    let _ = std::fs::remove_dir_all(&root);
}
