//! Imitations of Insta360's 360° recordings: the world of [`crate::osv`] through the same lenses, with
//! what the camera writes behind the movie: calibration, gyro readings, how the pictures are kept.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::osv::{FOCAL, Recording};

/// How the two lenses' pictures are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// A track for each, the second lens first.
    Tracks,
    /// A file for each: `…_00_…` and `…_10_…`.
    Files,
    /// Both in one small picture, as `.lrv` files have them.
    Together,
}

/// Write a recording called `VID_20260101_120000_00_001.insv` (or `LRV_…_01_001.lrv`) into `dir`; the files
/// made, or None without ffmpeg. The camera turns left by [`Recording::turn`] each frame; its gyro sits
/// as an X5's.
pub fn write(dir: &Path, r: &Recording, kept: Kept, model: &str) -> Option<Vec<PathBuf>> {
    let together = kept == Kept::Together;
    let plain = dir.join("plain.mp4");
    if !crate::osv::write(&plain, &Recording { copy: together, turn: r.turn, dropped: &[], encoder: r.encoder, ..*r }) {
        return None;
    }
    let files: &[(&str, &[&str])] = match kept {
        Kept::Tracks => &[("VID_20260101_120000_00_001.insv", &["0:v:1", "0:v:0", "0:a"])],
        Kept::Files => &[("VID_20260101_120000_00_001.insv", &["0:v:0", "0:a"]), ("VID_20260101_120000_10_001.insv", &["0:v:1"])],
        Kept::Together => &[("LRV_20260101_120000_01_001.lrv", &["0:v:0", "0:a"])],
    };
    let mut out = Vec::new();
    for (i, (name, maps)) in files.iter().enumerate() {
        let path = dir.join(name);
        let mut c = Command::new(crate::ffmpeg()?);
        c.args(["-y", "-v", "error", "-i"]).arg(&plain).args(maps.iter().flat_map(|m| ["-map", m])).args(["-c", "copy", "-f", "mp4"]).arg(&path);
        if !c.status().is_ok_and(|s| s.success()) {
            return None;
        }
        let mut movie = std::fs::read(&path).ok()?;
        // the second lens's file says little
        movie.extend(if i == 0 { trailer(r, kept, model) } else { records(&[(1, 1, bytes(2, format!("Insta360 {model}").as_bytes()))], false) });
        std::fs::write(&path, movie).ok()?;
        out.push(path);
    }
    let _ = std::fs::remove_file(plain);
    Some(out)
}

fn varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
    out
}

fn bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [varint(field << 3 | 2), varint(value.len() as u64), value.to_vec()].concat()
}

fn number(field: u64, value: u64) -> Vec<u8> {
    [varint(field << 3), varint(value)].concat()
}

/// The gyro's clock when the first picture was taken, in microseconds.
const FIRST: u64 = 7_000_000;

fn trailer(r: &Recording, kept: Kept, model: &str) -> Vec<u8> {
    // the sensor is a little larger than the picture, and each lens has its half of it
    let (sensor, shown) = (4000.0, 3900.0);
    let radius = FOCAL * shown * 100f64.to_radians();
    let lens = |i: f64| format!("{radius:.3}_{:.3}_{:.3}_0.000_0.000_90.000_0_0_0_1.0_0.0_0.0_0.0_8000_4000_113", sensor * (i + 0.5), sensor * 0.5);
    let calibration = format!("2_{}_{}_131072", lens(0.0), lens(1.0));
    let window = [number(1, 4000), number(2, 4000), number(3, 3900), number(4, 3900), number(5, 0), number(6, 0)].concat();
    let layout = match kept {
        Kept::Tracks => [number(79, 2), number(80, 1), number(131, 4)].concat(),
        Kept::Files => [number(79, 1), number(131, 2)].concat(),
        Kept::Together => number(131, 1),
    };
    let metadata = [
        bytes(2, format!("Insta360 {model}").as_bytes()),
        number(24, FIRST),
        bytes(27, &window),
        bytes(53, calibration.as_bytes()),
        number(62, 1),
        bytes(65, &[number(1, 32), number(2, 2000)].concat()),
        layout,
    ]
    .concat();
    let seconds = r.frames as f64 / f64::from(r.fps);
    let spin = r.turn * f64::from(r.fps);
    let gyro = (0..=(seconds * 1000.0) as u64 + 100).flat_map(|ms| {
        let packed = |v: f64, range: f64| (32768.0 + v / range * 32768.0).round() as u16;
        let v = [packed(-1.0, 32.0), packed(0.0, 32.0), packed(0.0, 32.0), packed(-spin, 2000.0), packed(0.0, 2000.0), packed(0.0, 2000.0)];
        let mut b = (FIRST - 50_000 + ms * 1000).to_le_bytes().to_vec();
        b.extend(v.iter().flat_map(|v| v.to_le_bytes()));
        b
    });
    records(&[(1, 1, metadata), (3, 0, gyro.collect())], kept == Kept::Tracks)
}

/// Records (number, format, content) and the end of the file. `table`: newer cameras list them all in a
/// last record.
fn records(all: &[(u8, u8, Vec<u8>)], table: bool) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (id, format, content) in all.iter().rev() {
        let size = (content.len() as u32).to_le_bytes();
        list.extend([*id, *format].into_iter().chain(size).chain((out.len() as u32).to_le_bytes()));
        out.extend_from_slice(content);
        out.extend([*format, *id].into_iter().chain(size));
    }
    if table {
        out.extend_from_slice(&list);
        out.extend([0, 0].into_iter().chain((list.len() as u32).to_le_bytes()));
    }
    out.extend([0; 32]);
    out.extend((out.len() as u32 + 40).to_le_bytes());
    out.extend(3u32.to_le_bytes());
    out.extend_from_slice(b"8db42d694ccc418790edff439fe026bf");
    out
}
