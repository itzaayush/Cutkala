//! Imitations of DJI's 360° recordings: a sphere of known colours seen through two known lenses, encoded by
//! ffmpeg as an `.OSV` file (a track for each lens, sound, a `djmd` track) or its `.LRF` copy.
//!
//! The lenses are evenly spaced (`r = FOCAL θ`) and stand back to back. The body has X right, Y forward
//! and Z up; the front lens looks along Y.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Focal length as a share of a lens picture's side, and half of what a lens sees, in radians.
pub const FOCAL: f64 = 0.2765;
pub const REACH: f64 = 1.71;

pub struct Recording<'a> {
    /// Of one lens's picture, in pixels.
    pub side: usize,
    pub frames: usize,
    pub fps: u32,
    /// Both pictures in one 8-bit H.264 track, as the `.LRF` copy has them.
    pub copy: bool,
    /// How far the world turns to the right each frame, in degrees.
    pub turn: f64,
    /// Pictures the camera left out.
    pub dropped: &'a [usize],
    /// ffmpeg's video encoder and its options, in place of the usual ones.
    pub encoder: &'a [&'a str],
    /// Strength of ffmpeg's noise, which gives a still picture the weight of a real one.
    pub noise: u32,
    /// Dark ground with a bright chequered spot at eye level, [`SPOT`] degrees to the right, in place of
    /// [`colour`].
    pub spot: bool,
    /// Only the first picture is drawn and all others repeat it.
    pub still: bool,
}

impl Default for Recording<'_> {
    fn default() -> Self {
        Self { side: 480, frames: 30, fps: 30, copy: false, turn: 0.0, dropped: &[], encoder: &[], noise: 0, spot: false, still: false }
    }
}

/// The signal (0..=1, BT.709) of the world in a direction.
pub fn colour(d: [f64; 3]) -> [f64; 3] {
    d.map(|v| 0.5 + 0.35 * v)
}

/// Where the spot of [`Recording::spot`] is in the first picture, in degrees to the right.
pub const SPOT: f64 = 50.0;

fn spotted(d: [f64; 3]) -> [f64; 3] {
    let a = d[0].atan2(d[1]).to_degrees() - SPOT;
    let up = d[2].asin().to_degrees();
    let ground = 0.2 + 0.03 * (d[0] * 9.0).sin() * (d[2] * 7.0 + d[1] * 5.0).cos();
    if a.hypot(up) > 7.0 {
        return [ground; 3];
    }
    if ((a / 3.5).floor() + (up / 3.5).floor()).rem_euclid(2.0) < 1.0 { [0.9; 3] } else { [0.5; 3] }
}

/// The direction of the body that a lens (0 back, 1 front) shows at a point of its picture, in shares of
/// its side.
pub fn direction(lens: usize, x: f64, y: f64) -> Option<[f64; 3]> {
    let (x, y) = (x - 0.5, y - 0.5);
    let r = x.hypot(y);
    let theta = r / FOCAL;
    if theta > REACH {
        return None;
    }
    let (s, c) = theta.sin_cos();
    let (x, y) = if r > 0.0 { (x / r * s, y / r * s) } else { (0.0, 0.0) };
    Some(if lens == 0 { [-x, -c, -y] } else { [x, c, -y] })
}

/// `d` after the world turned `degrees` to the right: what is there was at the returned direction.
pub fn turned(d: [f64; 3], degrees: f64) -> [f64; 3] {
    let (s, c) = degrees.to_radians().sin_cos();
    [d[0] * c - d[1] * s, d[0] * s + d[1] * c, d[2]]
}

/// Both lenses' pictures side by side, 16-bit RGB.
fn picture(side: usize, degrees: f64, world: fn([f64; 3]) -> [f64; 3]) -> Vec<u8> {
    let mut out = vec![0u8; side * side * 2 * 6];
    let rows = side.div_ceil(std::thread::available_parallelism().map_or(1, usize::from));
    std::thread::scope(|s| {
        for (k, part) in out.chunks_mut(rows * side * 2 * 6).enumerate() {
            s.spawn(move || {
                for (i, px) in part.chunks_mut(6).enumerate() {
                    let (x, y) = (i % (side * 2), k * rows + i / (side * 2));
                    let (lens, x) = (x / side, x % side);
                    let at = |v: usize| (v as f64 + 0.5) / side as f64;
                    let Some(d) = direction(lens, at(x), at(y)) else { continue };
                    for (o, v) in px.chunks_mut(2).zip(world(turned(d, degrees))) {
                        o.copy_from_slice(&((v * 65535.0).round() as u16).to_le_bytes());
                    }
                }
            });
        }
    });
    out
}

/// Write the recording. False when ffmpeg is missing or fails.
pub fn write(out: &Path, r: &Recording) -> bool {
    let Some(ffmpeg) = crate::ffmpeg() else { return false };
    let size = format!("{}x{}", r.side * 2, r.side);
    let (rate, seconds) = (r.fps.to_string(), format!("sine=frequency=440:sample_rate=48000:duration={}", r.frames as f64 / f64::from(r.fps)));
    let left_out: String = r.dropped.iter().map(|n| format!("+eq(n\\,{n})")).collect();
    let mut chain = format!("[0:v]select=not(0{left_out}),scale=out_color_matrix=bt709:out_range=tv,format={}", if r.copy { "yuv420p" } else { "yuv420p10le" });
    if r.noise > 0 {
        chain += &format!(",noise=alls={}:allf=t", r.noise);
    }
    let lens = |k: usize| format!("crop={0}:{0}:{1}:0", r.side, r.side * k);
    let chain = if r.copy { chain + "[l]" } else { format!("{chain},split[a][b];[a]{}[l];[b]{}[r]", lens(0), lens(1)) };
    let usual: &[&str] = if r.copy { &["libx264", "-preset", "veryfast", "-crf", "16"] } else { &["libx265", "-preset", "ultrafast", "-crf", "12", "-x265-params", "log-level=none"] };
    let encoder = if r.encoder.is_empty() { usual } else { r.encoder };
    let gop = r.fps.min(60).to_string();
    let mut c = Command::new(ffmpeg);
    c.args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb48le", "-s", &size, "-r", &rate, "-i", "-", "-f", "lavfi", "-i", &seconds]);
    c.args(["-filter_complex", &chain, "-map", "[l]"]);
    if !r.copy {
        c.args(["-map", "[r]", "-tag:v", "hvc1"]);
    }
    c.args(["-map", "1:a", "-c:v"]).args(encoder).args(["-g", &gop, "-bf", "0", "-fps_mode", "vfr", "-video_track_timescale", "60000"]);
    c.args(["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-c:a", "aac", "-f", "mp4"]).arg(out);
    let Ok(mut child) = c.stdin(Stdio::piped()).spawn() else { return false };
    if let Some(mut to) = child.stdin.take() {
        let mut px = Vec::new();
        for i in 0..r.frames {
            if i == 0 || !r.still {
                px = picture(r.side, r.turn * i as f64, if r.spot { spotted } else { colour });
            }
            if to.write_all(&px).is_err() {
                break;
            }
        }
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return false;
    }
    let shown: Vec<usize> = (0..r.frames).filter(|i| !r.dropped.contains(i)).collect();
    let messages: Vec<Vec<u8>> = shown.iter().enumerate().map(|(i, n)| message(i, *n as f64 / f64::from(r.fps))).collect();
    std::fs::read(out).is_ok_and(|movie| std::fs::write(out, with_messages(movie, &messages)).is_ok())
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

fn float(field: u64, value: f64) -> Vec<u8> {
    [varint(field << 3 | 5), (value as f32).to_le_bytes().to_vec()].concat()
}

/// The camera's message for picture `i`, taken at `seconds`. The first describes the lenses. The camera is
/// upright and still.
fn message(i: usize, seconds: f64) -> Vec<u8> {
    let taken = 5_000_000 + (seconds * 1e6).round() as u64;
    let quat = |q: [f64; 4]| (1u64..).zip(q).flat_map(|(f, v)| float(f, v)).collect::<Vec<u8>>();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let mut out = Vec::new();
    if i == 0 {
        const SIDE: f64 = 3840.0;
        let header = [bytes(1, b"dvtm_oq101.proto"), bytes(2, b"02.01.15"), number(9, taken), bytes(10, b"Osmo 360")].concat();
        let clip = [bytes(1, &header), bytes(10, &number(1, 1000)), bytes(14, &[number(1, 3840), number(2, 3840)].concat())].concat();
        let lens = |turn: [f64; 4]| {
            let numbers = [(1, FOCAL * SIDE), (2, FOCAL * SIDE), (3, SIDE / 2.0), (4, SIDE / 2.0), (10, SIDE), (11, SIDE)];
            [numbers.into_iter().flat_map(|(f, v)| float(f, v)).collect(), bytes(28, &quat(turn))].concat()
        };
        let lenses = [bytes(1, &lens([0.0, 0.0, -half, half])), bytes(2, &lens([half, half, 0.0, 0.0]))].concat();
        let stream = [bytes(1, &bytes(3, b"video")), bytes(4, &[]), bytes(6, &lenses)].concat();
        out.extend([bytes(1, &clip), bytes(2, &stream)].concat());
    }
    let attitude: Vec<u8> = (0..16).flat_map(|_| bytes(3, &quat([1.0, 0.0, 0.0, 0.0]))).collect();
    let batch = [number(1, taken * 1006 / 1000), number(2, i as u64), attitude].concat();
    let header = [number(1, 2 * i as u64), number(2, taken)].concat();
    out.extend(bytes(3, &[bytes(1, &header), bytes(3, &bytes(2, &bytes(1, &batch)))].concat()));
    out
}

fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    [&(payload.len() as u32 + 8).to_be_bytes()[..], kind, payload].concat()
}

/// `movie` with `messages` as the samples of a `djmd` track. The old `moov` stays as free space, so that
/// the other samples stay where they are.
fn with_messages(mut movie: Vec<u8>, messages: &[Vec<u8>]) -> Vec<u8> {
    let (mut at, mut moov) = (0, Vec::new());
    while at + 8 <= movie.len() {
        let word = |i: usize| u32::from_be_bytes([movie[i], movie[i + 1], movie[i + 2], movie[i + 3]]);
        let size = if word(at) == 1 { (word(at + 8) as usize) << 32 | word(at + 12) as usize } else { word(at) as usize };
        if &movie[at + 4..at + 8] == b"moov" {
            moov = movie[at + 8..at + size].to_vec();
            movie[at + 4..at + 8].copy_from_slice(b"free");
        }
        at += size.max(8);
    }
    let offset = movie.len() as u32 + 8;
    movie.extend(mp4_box(b"mdat", &messages.concat()));
    let be = |v: &[u32]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    let n = messages.len() as u32;
    let mut tkhd = be(&[3, 0, 0, 90, 0, n]);
    tkhd.resize(84, 0);
    let sizes: Vec<u32> = [0, 0, n].into_iter().chain(messages.iter().map(|m| m.len() as u32)).collect();
    let table = [
        mp4_box(b"stsd", &[be(&[0, 1]), mp4_box(b"djmd", &[0, 0, 0, 0, 0, 0, 0, 1])].concat()),
        mp4_box(b"stts", &be(&[0, 1, n, 1])),
        mp4_box(b"stsc", &be(&[0, 1, 1, n, 1])),
        mp4_box(b"stsz", &be(&sizes)),
        mp4_box(b"stco", &be(&[0, 1, offset])),
    ]
    .concat();
    let handler = [&be(&[0, 0])[..], b"meta", &[0; 12], b"CAM meta\0"].concat();
    let media = [
        mp4_box(b"mdhd", &be(&[0, 0, 0, 30, n, 0x55c4_0000])),
        mp4_box(b"hdlr", &handler),
        mp4_box(b"minf", &[mp4_box(b"nmhd", &[0; 4]), mp4_box(b"stbl", &table)].concat()),
    ]
    .concat();
    moov.extend(mp4_box(b"trak", &[mp4_box(b"tkhd", &tkhd), mp4_box(b"mdia", &media)].concat()));
    movie.extend(mp4_box(b"moov", &moov));
    movie
}
