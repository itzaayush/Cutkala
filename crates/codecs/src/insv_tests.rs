//! Imitated recordings of Insta360 cameras, in each way they keep two pictures.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use filmcraft_frame::VideoFrame;
use filmcraft_media::{FrameRequest, MediaError, SharedSource};
use filmcraft_sphere::{BACK, FRONT, Layout, Quat, Steady, Stitch, Vec3, View};
use filmcraft_testkit::insv::{Kept, write};
use filmcraft_testkit::osv::{Recording, colour, turned};
use filmcraft_time::Tick;

fn source(path: &Path) -> Result<SharedSource, MediaError> {
    let reader = Arc::new(filmcraft_media::reader::FileReader::open(path).unwrap());
    filmcraft_media::reader::open_reader(&path.file_name().unwrap().to_string_lossy(), reader, &crate::reader_openers(), &[])
}

fn made(dir: &Path, kept: Kept, turn: f64) -> Vec<PathBuf> {
    write(dir, &Recording { side: 256, frames: 30, turn, ..Default::default() }, kept, "X5").expect("ffmpeg writes it")
}

/// The signal at a lens's point, averaged over a few pixels.
fn signal(f: &VideoFrame, lens: usize, at: [f64; 2]) -> [f64; 3] {
    let (w, h, px) = (f.width as usize, f.height as usize, f.to_rgba8());
    let (x, y) = (((at[0] + lens as f64) * 0.5 * w as f64) as usize, (at[1] * h as f64) as usize);
    let mut sum = [0.0; 3];
    for (dx, dy) in (0..16).map(|i| (i % 4, i / 4)) {
        let i = ((y + dy - 2) * w + x + dx - 2) * 4;
        (0..3).for_each(|c| sum[c] += f64::from(px[i + c]) / 255.0 / 16.0);
    }
    sum
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.025)
}

/// Every direction is where the calibration says, whichever way the file is laid out.
fn check(s: &SharedSource, what: &str) {
    let v = s.info().video.clone().unwrap();
    assert_eq!((v.width, v.height), (512, 256), "{what}");
    assert_eq!(s.info().audio_streams.len(), 1, "{what}");
    let sphere = s.sphere().unwrap();
    assert_eq!(sphere.layout, Layout::DualFisheye);
    let (frame, rig) = (s.video_frame(FrameRequest::full(Tick::ZERO)).unwrap(), sphere.rig.unwrap());
    for d in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.8, 0.0], [-0.6, -0.8, 0.0], [0.0, 0.6, 0.8], [0.0, -0.6, 0.8], [0.6, 0.6, -0.529]] {
        let lens = if d[1] < 0.0 { BACK } else { FRONT };
        let (at, _) = rig.lenses[lens].project(Vec3::new(d[0], d[1], d[2])).unwrap();
        let got = signal(&frame, lens, at);
        assert!(near(got, colour(d)), "{what}: {d:?} is {got:?} at {at:?}, not {:?}", colour(d));
    }
}

#[test]
fn both_pictures_are_found_however_they_are_kept() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    for kept in [Kept::Tracks, Kept::Files, Kept::Together] {
        let dir = tempfile::tempdir().unwrap();
        for path in made(dir.path(), kept, 0.0) {
            let s = source(&path).unwrap();
            check(&s, &path.to_string_lossy());
            assert_eq!(s.info().name, path.file_name().unwrap().to_string_lossy());
            assert!(s.sphere().unwrap().attitude.as_ref().unwrap().usable());
        }
    }
}

#[test]
fn a_missing_half_is_named() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let files = made(dir.path(), Kept::Files, 0.0);
    std::fs::remove_file(&files[1]).unwrap();
    let why = source(&files[0]).err().unwrap().to_string();
    assert!(why.contains("put VID_20260101_120000_10_001.insv in the same folder"), "{why}");
}

/// The camera turns left by 2 degrees a picture: its readings say so, and a view that is locked keeps
/// looking at the same thing.
#[test]
fn the_gyro_holds_the_view() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let s = source(&made(dir.path(), Kept::Tracks, 2.0)[0]).unwrap();
    let (sphere, rate) = (s.sphere().unwrap(), s.info().frame_rate());
    let attitude = sphere.attitude.as_ref().unwrap();
    for n in [0, 10, 25] {
        let t = rate.tick_of(n);
        let turn = attitude.at(0.0).inverse() * attitude.at(t.seconds());
        assert!(turn.angle_to(Quat::about(Vec3::Z, (2.0 * n as f64).to_radians())) < 0.01, "{n}: {turn:?}");
        let ahead = sphere.body_from_view(&View::default(), t.seconds(), Steady::Locked, 0.5).rotate(Vec3::Y);
        let was = turned([ahead.x, ahead.y, ahead.z], 2.0 * n as f64);
        assert!((was[1] + 1.0).abs() < 1e-3, "{n}: looks at {was:?}, not out of the first lens");
    }
    // the picture can only correct a model that isn't known for sure
    s.set_stitch(Arc::new(Stitch { axes: Some(5), ..Stitch::default() }));
    assert!(s.sphere().unwrap().attitude.as_ref().unwrap().at(0.5).angle_to(attitude.at(0.5)) < 1e-9);
}

/// Whatever is behind the movie, opening it doesn't fail in another way than with an error.
#[test]
fn damaged_files_are_read_as_far_as_they_go() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let path = &made(dir.path(), Kept::Tracks, 0.0)[0];
    let whole = std::fs::read(path).unwrap();
    let end = whole.len();
    let mut seed = 7u32;
    for i in 0..60 {
        let mut b = whole.clone();
        for _ in 0..8 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // mostly in the footer, the list and the numbers just before it
            let back = 33 + (seed >> 8) as usize % if i % 2 == 0 { 120 } else { 900 };
            b[end - back] = (seed >> 24) as u8;
        }
        std::fs::write(path, &b).unwrap();
        if let Ok(s) = source(path) {
            let _ = s.sphere();
        }
    }
    std::fs::write(path, &whole[..end - 50]).unwrap();
    let s = source(path).unwrap();
    assert!(!s.sphere().unwrap().attitude.as_ref().unwrap().usable(), "no trailer: usual lenses, no gyro");
}
