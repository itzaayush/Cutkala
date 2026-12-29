//! Steady and Remove Background in a project: what is looked for, kept and shown.

use std::path::{Path, PathBuf};
use std::process::Command;

use filmcraft_project::ItemId;
use filmcraft_render::matte::{Mask, Matter};

use super::*;
use crate::media_test_util::tmp_dir;

/// Finds a bright bar: enough to follow the masks from the file to the picture.
struct Bright;

impl Matter for Bright {
    fn width(&self) -> u32 {
        160
    }
    fn mask(&mut self, w: usize, h: usize, rgba: &[u8]) -> std::result::Result<Mask, String> {
        Ok(Mask { w, h, alpha: rgba.chunks_exact(4).map(|p| if p[0] > 200 && p[2] > 200 { 255 } else { 0 }).collect() })
    }
}

fn clip(dir: &Path, name: &str, filter: &str, seconds: u32) -> PathBuf {
    let path = dir.join(name);
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", filter, "-t", &seconds.to_string(), "-c:v", "libx264", "-g", "30", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(ok.success());
    path
}

fn session(dir: &Path, path: &Path) -> (Session, ClipId) {
    let mut s = Session { prefs_path: Some(dir.join("data").join("prefs.json")), ..Session::default() };
    let r = s.execute("file.import", json!({"paths": [path.to_string_lossy()]})).unwrap();
    let item = ItemId(r["items"][0].as_u64().unwrap());
    let r = s.execute("file.newSequenceFromClip", json!({"items": [item.0]})).unwrap();
    (s, ClipId(r["clips"][0].as_u64().unwrap()))
}

fn picture(s: &Session, seconds: f64) -> (usize, Vec<u8>) {
    let img = s.render_program_at(1.0, Tick::from_seconds_f64(seconds)).unwrap();
    (img.w, img.over_black_rgba8())
}

#[test]
fn a_shaken_clip_is_steadied_with_one_command_and_known_the_next_time() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("picture-steady");
    // a still scene, shaken by 6 pixels up and down five times a second
    let shaken = "mandelbrot=s=800x480:rate=30:end_scale=0.3:start_scale=0.3,crop=640:360:'80+6*sin(2*PI*5*t)':'60+6*cos(2*PI*4*t)'";
    let path = clip(&root, "shaken.mp4", shaken, 3);
    let (mut s, clip) = session(&root, &path);
    let info = s.execute("picture.steady", json!({"clip": clip.0, "amount": "locked", "wait": true})).unwrap();
    assert_eq!(info["steady"]["progress"]["state"], "ready", "{info}");
    let larger = info["steady"]["enlargedPercent"].as_f64().unwrap();
    assert!((1.0..12.0).contains(&larger), "{larger}");
    // pictures of a shaken clip differ, those of a steadied one hardly do
    let apart = |s: &Session| {
        let (a, b) = (picture(s, 1.0).1, picture(s, 1.1).1);
        a.iter().zip(&b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
    };
    let steadied = apart(&s);
    s.execute("picture.steady", json!({"clip": clip.0, "amount": "off"})).unwrap();
    let shaken = apart(&s);
    assert!(steadied < shaken * 0.35, "{steadied} {shaken}");
    // the same file in another session: nothing to look for
    let (mut s, clip) = session(&root, &path);
    let info = s.execute("picture.steady", json!({"clip": clip.0, "amount": "strong", "smoothness": 80})).unwrap();
    assert_eq!(info["steady"]["progress"]["state"], "ready", "{info}");
    assert!(s.jobs.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_background_is_taken_away_and_an_export_waits_for_the_masks() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    matte::register(Maker { id: "bright", subject: matte::Subject::Person, model: false, open: |_| Ok(Box::new(Bright)) });
    let root = tmp_dir("picture-background");
    let bar = "color=c=0x107010:s=640x360:r=30,drawbox=x=0:y=0:w=200:h=360:c=white:t=fill,drawbox=x=0:y=300:w=640:h=60:c=0x104010:t=fill";
    let path = clip(&root, "bar.mp4", bar, 3);
    let (mut s, clip) = session(&root, &path);
    // a monitor shows the picture as it is until the masks are there; what is written out has them
    s.execute("picture.background", json!({"clip": clip.0, "show": "color", "color": "#ff0000", "clean": 0})).unwrap();
    let provider = s.media.provider(s.project.clone(), s.services.clone());
    let exact = filmcraft_render::ExactSources(&provider);
    let seq = s.state.active_sequence.unwrap();
    let img = filmcraft_render::render_sequence(&s.project, seq, Tick::from_seconds_f64(2.5), Default::default(), &exact).over_black_rgba8();
    let at = |img: &[u8], x: usize| [0, 1, 2].map(|c| img[(150 * 640 + x) * 4 + c]);
    assert!(at(&img, 100).iter().all(|v| *v > 230), "{:?}", at(&img, 100));
    assert!(at(&img, 400)[0] > 240 && at(&img, 400)[1] < 12, "{:?}", at(&img, 400));
    let info = s.execute("picture.background", json!({"clip": clip.0, "show": "transparent", "wait": true})).unwrap();
    assert_eq!(info["background"]["progress"]["state"], "ready", "{info}");
    assert_eq!(at(&picture(&s, 0.5).1, 400), [0, 0, 0]);
    // undone, the picture is whole again
    s.execute("picture.background", json!({"clip": clip.0, "show": "off"})).unwrap();
    assert!(at(&picture(&s, 0.5).1, 400)[1] > 90);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_part_someone_else_looks_for_is_left_to_them() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let root = tmp_dir("picture-claim");
    let path = clip(&root, "grey.mp4", "color=c=gray:s=160x90:r=30", 1);
    let (s, clip) = session(&root, &path);
    let item = s.active_sequence().unwrap().find_item(clip).unwrap().1.item;
    let file = store::File::of(&s.media, &s.project, item, s.services.clone()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let store = store::Store::default();
        let first = store.claim(&file, store::What::Motion, 0..1);
        let second = store.claim(&file, store::What::Motion, 0..1).is_some();
        tx.send((first.is_some(), second)).unwrap();
    });
    // (it once stood still here, and with it an export)
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok((true, false)));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_flickers_for_one_picture_is_put_right() {
    let mut calm = store::Calm::default();
    let grey = vec![90u8; 16 * 4];
    let mask = |v: u8| Mask { w: 4, h: 4, alpha: vec![v; 16] };
    let mut out = Vec::new();
    for (i, v) in [255, 255, 0, 255, 255, 0, 0, 0].into_iter().enumerate() {
        out.extend(calm.next(Tick(i as i64), mask(v), (4, 4, &grey)));
    }
    out.extend(calm.last());
    let seen: Vec<u8> = out.iter().map(|m| m.1.alpha[0]).collect();
    assert_eq!(seen, [255, 255, 255, 255, 255, 0, 0, 0]);
}
