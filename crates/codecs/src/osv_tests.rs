//! Imitated 360° recordings: which file is one, what its frames show, and pictures the camera left out.

use std::path::PathBuf;

use filmcraft_frame::VideoFrame;
use filmcraft_media::{FrameRequest, SharedSource};
use filmcraft_testkit::osv::{Recording, colour, turned, write};
use filmcraft_time::{FrameRate, Tick};

use super::*;

fn make(dir: &tempfile::TempDir, name: &str, r: &Recording) -> Option<PathBuf> {
    let path = dir.path().join(name);
    write(&path, r).then_some(path)
}

fn source(path: &std::path::Path) -> SharedSource {
    crate::open_bytes(&path.file_name().unwrap().to_string_lossy(), std::fs::read(path).unwrap().into()).unwrap()
}

/// The signal at a point (shares of the frame), averaged over a few pixels.
fn signal(f: &VideoFrame, x: f64, y: f64) -> [f64; 3] {
    let (w, h) = (f.width as usize, f.height as usize);
    let px = f.to_rgba8();
    let (x, y) = ((x * w as f64) as usize, (y * h as f64) as usize);
    let mut sum = [0.0; 3];
    for (dx, dy) in (0..16).map(|i| (i % 4, i / 4)) {
        let i = ((y + dy - 2) * w + x + dx - 2) * 4;
        (0..3).for_each(|c| sum[c] += f64::from(px[i + c]) / 255.0 / 16.0);
    }
    sum
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

#[test]
fn both_lenses_make_one_frame_that_stays_in_two_pictures() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    for (name, copy) in [("a.OSV", false), ("a.LRF", true)] {
        let s = source(&make(&dir, name, &Recording { side: 256, frames: 12, copy, ..Default::default() }).unwrap());
        let v = s.info().video.clone().unwrap();
        assert_eq!((v.width, v.height, v.frame_rate), (512, 256, FrameRate::FPS_30), "{name}");
        assert_eq!(s.info().audio_streams.len(), 1);
        let whole = s.video_frame(FrameRequest::full(Tick::ZERO)).unwrap();
        assert!(whole.halves().is_none() && (whole.width, whole.height) == (512, 256));
        let (back, front) = (signal(&whole, 0.25, 0.5), signal(&whole, 0.75, 0.5));
        assert!(near(back, colour([0.0, -1.0, 0.0])) && near(front, colour([0.0, 1.0, 0.0])), "{name}: {back:?} {front:?}");
        let (two, _) = s.video_frame_unturned(FrameRequest::full(Tick::ZERO)).unwrap();
        assert_eq!(two.halves().is_some(), !copy);
        assert_eq!(two.to_rgba8(), whole.to_rgba8());
        let sphere = s.sphere().expect("a 360° recording");
        assert_eq!(sphere.layout, Layout::DualFisheye);
        let front = &sphere.rig.unwrap().lenses[filmcraft_sphere::FRONT];
        let (at, theta) = front.project(filmcraft_sphere::Vec3::Y).unwrap();
        assert!((at[0] - 0.5).abs() < 0.001 && (at[1] - 0.5).abs() < 0.001 && theta < 0.001, "{at:?}");
    }
}

#[test]
fn a_picture_the_camera_left_out_is_covered_by_the_one_before() {
    let _ = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let r = Recording { side: 128, frames: 40, fps: 50, turn: 4.0, dropped: &[10, 11, 25], ..Default::default() };
    let s = source(&make(&dir, "b.osv", &r).unwrap());
    let rate = s.info().frame_rate();
    assert_eq!((rate, s.info().duration), (FrameRate::FPS_50, rate.tick_of(40)));
    for (n, shown) in [(0, 0), (9, 9), (10, 9), (11, 9), (12, 12), (24, 24), (25, 24), (26, 26), (39, 39)] {
        let (f, _) = s.video_frame_unturned(FrameRequest::full(rate.tick_of(n))).unwrap();
        assert_eq!(f.pts, rate.tick_of(shown), "frame {n}");
        let want = colour(turned([0.0, 1.0, 0.0], 4.0 * shown as f64));
        let got = signal(&f, 0.75, 0.5);
        assert!(near(got, want), "frame {n}: {got:?} for {want:?}");
    }
}

#[test]
fn pictures_go_where_they_were_taken() {
    let at = |ms: &[u32]| ms.iter().map(|m| f64::from(*m) / 1000.0).collect::<Vec<_>>();
    assert_eq!(places(&at(&[0, 20, 40, 100, 121]), FrameRate::FPS_50), [0, 1, 2, 5, 6]);
    assert_eq!(places(&at(&[0, 9, 20]), FrameRate::FPS_50), [0, 1, 2], "never two in one place");
}

/// A flat clip stays flat, and stitched video is known by what the file says.
#[test]
fn only_what_says_so_is_360() {
    let ffmpeg = filmcraft_testkit::require_ffmpeg!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flat.mp4");
    let ok = std::process::Command::new(ffmpeg)
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=gray:s=3840x1920:r=30:d=0.1", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(ok.success());
    assert!(source(&path).sphere().is_none());
    // Google's box at the end of the `moov`, which ffmpeg writes last
    let mut movie = std::fs::read(&path).unwrap();
    let at = movie.windows(4).rposition(|w| w == b"moov").unwrap() - 4;
    let len = u32::from_be_bytes(movie[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(at + len, movie.len());
    movie[at..at + 4].copy_from_slice(&(len as u32 + 24).to_be_bytes());
    movie.extend([&24u32.to_be_bytes()[..], b"uuid", &SPHERICAL_UUID].concat());
    let s = crate::open_bytes("stitched.mp4", movie.into()).unwrap();
    assert_eq!(s.sphere().map(|s| s.layout), Some(Layout::Equirect));
}
