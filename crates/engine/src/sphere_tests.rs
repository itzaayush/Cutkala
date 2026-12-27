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
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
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
    // both lenses' pictures, 256 x 128 in the middle of the frame: the join is black
    assert!(near(middle(&s, 0.1), [0.0; 3]), "{:?}", middle(&s, 0.1));
    s.execute("clip.interpretFootage", json!({"items": [item.0], "sphere": "dualFisheye"})).unwrap();
    assert!(has_view(&s));
    assert!(near(middle(&s, 0.1), colour([0.0, 1.0, 0.0])));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(!has_view(&s));
    assert!(s.execute("clip.interpretFootage", json!({"items": [item.0], "sphere": "round"})).is_err());
    let _ = std::fs::remove_dir_all(&root);
}
