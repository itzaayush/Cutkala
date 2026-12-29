//! What Insta360's 360° cameras write behind the movie in their `.insv` and `.lrv` files: the lens
//! calibration, the gyro readings and how the two lenses' pictures are kept.
//!
//! The record and field numbers, the calibration strings and the lens formulas are the findings of
//! Gyroflow's telemetry-parser (<https://github.com/AdrianEddy/telemetry-parser>, MIT or Apache-2.0),
//! insta360-rs (<https://github.com/OpenSpeleo/insta360-rs>, Apache-2.0) and VR180-Silver-Bullet
//! (<https://github.com/silverqsy/VR180-Silver-Bullet>, MIT); the code is our own. Damaged data is read
//! as far as it goes.
//!
//! **Which lens is which.** The calibration's first lens is our back one, so that its picture is the
//! left one here as it is in files that hold both in one picture. It is the lens the camera calls its
//! front, though, so views start looking its way ([`Attitude::mounted`]).

use std::f64::consts::{FRAC_PI_2, PI};

use crate::math::{Quat, Vec3};
use crate::osv::{Value, field, inner, usable_angle};
use crate::{Attitude, Axes, Lens, Rig};

/// The end of every such file: padding, the size of all this, a version, and the marker.
const FOOTER: usize = 72;
const MARKER: &[u8; 32] = b"8db42d694ccc418790edff439fe026bf";
/// Before each record's end: its format, its number and its size.
const TAG: usize = 6;
const MOST_RECORDS: usize = 256;
const MOST_METADATA: usize = 16 << 20;
/// Four hours of readings.
const MOST_MOTION: usize = 400 << 20;

const TABLE: u8 = 0;
const METADATA: u8 = 1;
const GYRO: u8 = 3;
const EXPOSURE: u8 = 4;

/// How a recording keeps its two lenses' pictures, as far as the file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Unknown,
    /// One picture: of a single lens, or of both side by side.
    Together,
    /// A file for each lens.
    Files,
    /// A track for each lens; `reversed`: the second lens first.
    Tracks {
        reversed: bool,
    },
}

/// What a file says about itself.
#[derive(Clone, Debug)]
pub struct Recording {
    pub model: String,
    pub kept: Kept,
    /// The calibrations, best first.
    calibrations: Vec<[Glass; 2]>,
    /// The part of the sensor in the picture: the sensor's size, the part's, and how far it is moved
    /// from the middle.
    window: Option<[[f64; 2]; 3]>,
    /// When the first picture was taken on the gyro's clock, and seconds to take off its times.
    first: f64,
    late: f64,
    /// Readings packed as whole numbers.
    raw: bool,
    /// Degrees a second at the end of the range.
    range: f64,
    /// Where the readings and the exposure times are.
    gyro: Option<(u64, usize)>,
    exposure: Option<(u64, usize)>,
}

fn number<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..)?.first_chunk().copied()
}

fn word(b: &[u8], at: usize) -> Option<u64> {
    number(b, at).map(|v| u64::from(u32::from_le_bytes(v)))
}

/// The records of a file `len` bytes long: number, place and size.
fn records(len: u64, read: &dyn Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Vec<(u8, u64, usize)>> {
    let end = len.checked_sub(FOOTER as u64)?;
    let footer = read(end, FOOTER)?;
    if footer.get(FOOTER - MARKER.len()..)? != MARKER {
        return None;
    }
    let start = len.checked_sub(word(&footer, 32)?)?;
    let tag = |end: u64| {
        let at = end.checked_sub(TAG as u64).filter(|at| *at >= start)?;
        let tag = read(at, TAG)?;
        let size = word(&tag, 2)?;
        let from = at.checked_sub(size).filter(|from| *from >= start)?;
        Some((*tag.get(1)?, from, size as usize))
    };
    let mut out = Vec::new();
    let last = tag(end)?;
    if last.0 == TABLE && last.2 > 0 && last.2 <= MOST_RECORDS * 10 {
        for entry in read(last.1, last.2)?.as_chunks::<10>().0 {
            let (size, from) = (word(entry, 2)?, start + word(entry, 6)?);
            if size > 0 && from + size <= last.1 {
                out.push((entry[0], from, size as usize));
            }
        }
        return Some(out);
    }
    let mut next = Some(last);
    while let Some(record) = next.filter(|_| out.len() < MOST_RECORDS) {
        out.push(record);
        next = tag(record.1);
    }
    Some(out)
}

impl Recording {
    /// Read what the file says, all but the gyro readings. `read` gives that many bytes at a place.
    pub fn read(len: u64, read: &dyn Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Recording> {
        let records = records(len, read)?;
        let of = |number| records.iter().find(|r| r.0 == number).map(|r| (r.1, r.2));
        let (at, size) = of(METADATA)?;
        let m = read(at, size.min(MOST_METADATA))?;
        let text = |number| field(&m, number).and_then(Value::bytes).map(|b| String::from_utf8_lossy(b).into_owned());
        let whole = |number| field(&m, number).and_then(Value::integer).unwrap_or(0);
        let kept = match (whole(131), whole(79), whole(80)) {
            (1, ..) => Kept::Together,
            (2, ..) | (0, 1, _) => Kept::Files,
            (_, _, 1) => Kept::Tracks { reversed: true },
            (_, _, 2) => Kept::Tracks { reversed: false },
            (4, ..) => Kept::Tracks { reversed: true },
            (3, ..) | (_, 2, _) => Kept::Tracks { reversed: false },
            _ => Kept::Unknown,
        };
        // the best described first; the newest kind has small terms that our lens model leaves out
        let calibrations = [54, 111, 53, 5].into_iter().filter_map(|n| calibration(&text(n)?)).collect();
        let window = inner(&m, &[27]).and_then(|w| {
            // a protocol buffer writes a number below 0 in 64 bits
            let n = |i| field(w, i).and_then(Value::integer).map_or(0.0, |v| v as i64 as f64);
            let size = |a: f64| (16.0..65536.0).contains(&a);
            let w = [[n(1), n(2)], [n(3), n(4)], [n(5), n(6)]];
            (w[0].into_iter().chain(w[1]).all(size) && w[2].iter().all(|v| v.abs() < 65536.0)).then_some(w)
        });
        let range = inner(&m, &[65]).and_then(|g| field(g, 2)?.number()).filter(|r| (100.0..20_000.0).contains(r)).unwrap_or(2000.0);
        let late = if whole(29) != 0 { field(&m, 28).and_then(Value::number).unwrap_or(0.0) / 1000.0 } else { 0.0 };
        Some(Recording {
            model: text(2).unwrap_or_default().trim_start_matches("Insta360 ").to_string(),
            kept,
            calibrations,
            window,
            first: whole(24) as f64,
            late: if late.abs() < 1.0 { late } else { 0.0 },
            raw: whole(62) != 0,
            range,
            gyro: of(GYRO).filter(|_| whole(24) > 0),
            exposure: of(EXPOSURE),
        })
    }

    /// Whether the file describes two lenses.
    pub fn has_two_lenses(&self) -> bool {
        !self.calibrations.is_empty()
    }

    pub fn has_motion(&self) -> bool {
        self.gyro.is_some()
    }

    /// The lenses as they are seen in the pictures of this recording.
    pub fn rig(&self) -> Option<Rig> {
        self.calibrations.iter().find_map(|c| fit(c, self.window))
    }

    /// The camera's attitude, from its gyro and what its accelerometer says is up. `read` as in
    /// [`Recording::read`].
    pub fn attitude(&self, read: &dyn Fn(u64, usize) -> Option<Vec<u8>>) -> Attitude {
        let (turn, axes) = gyro_axes(&self.model);
        let readings = self.gyro.and_then(|(at, size)| read(at, size.min(MOST_MOTION))).map(|b| self.motion(&b, turn, self.exposed(read)));
        let mut attitude = Attitude::new(readings.map(|r| fuse(&r)).unwrap_or_default()).mounted(looking_out());
        attitude.axes = axes;
        attitude
    }

    /// Half the time a picture was exposed: its time is the end of it, and it shows the middle.
    fn exposed(&self, read: &dyn Fn(u64, usize) -> Option<Vec<u8>>) -> f64 {
        let times = self.exposure.and_then(|(at, size)| read(at, size.min(16 * 1000))).unwrap_or_default();
        let mut times: Vec<f64> =
            times.as_chunks::<16>().0.iter().filter_map(|r| number(r, 8).map(f64::from_le_bytes)).filter(|t| (0.0..0.2).contains(t)).collect();
        times.sort_by(f64::total_cmp);
        times.get(times.len() / 2).map_or(0.0, |t| t * 0.5)
    }

    fn motion(&self, b: &[u8], turn: fn([f64; 3]) -> Vec3, middle: f64) -> Vec<Reading> {
        let unit = if self.raw { 1e6 } else { 1e3 };
        let size = if self.raw { 20 } else { 56 };
        let scale = self.range.to_radians() / 32768.0;
        let one = |r: &[u8]| {
            let at = u64::from_le_bytes(number(r, 0)?) as f64;
            let v: [f64; 6] = if self.raw {
                std::array::from_fn(|i| number(r, 8 + 2 * i).map_or(0.0, |v| f64::from(u16::from_le_bytes(v)) - 32768.0))
            } else {
                std::array::from_fn(|i| number(r, 8 + 8 * i).map_or(0.0, f64::from_le_bytes))
            };
            let spin = if self.raw { scale } else { 1.0 };
            let seconds = (at - self.first) / unit - self.late + middle;
            let sane = seconds.abs() < 1e6 && v.iter().all(|v| v.is_finite() && v.abs() < 1e5);
            sane.then(|| Reading { seconds, up: turn([v[0], v[1], v[2]]), spin: turn([v[3], v[4], v[5]].map(|v| v * spin)) })
        };
        let mut out: Vec<Reading> = b.chunks_exact(size).filter_map(one).collect();
        out.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
        out
    }
}

/// Views start looking out of the calibration's first lens.
fn looking_out() -> Quat {
    Quat::about(Vec3::Z, PI)
}

/// What a camera's pictures are taken to look like when its file doesn't say.
pub fn nominal() -> (Rig, Attitude) {
    (Rig::nominal(), Attitude::default().mounted(looking_out()))
}

/// The name of the file with the other lens's picture, and whether `name` is the first lens's:
/// `VID_20260903_220854_00_133.insv` goes with `VID_20260903_220854_10_133.insv`.
pub fn partner(name: &str) -> Option<(String, bool)> {
    let (before, lens, after) = lens_part(name)?;
    let first = match lens {
        "00" => true,
        "10" => false,
        _ => return None,
    };
    Some((format!("{before}{}{after}", if first { "10" } else { "00" }), first))
}

/// The names a light copy of `name` can have beside it: `LRV_…_01_133.lrv`, or `_11_`.
pub fn light_copies(name: &str) -> Vec<String> {
    renamed(name, "insv", "lrv", ["VID_", "LRV_"], ["01", "11"])
}

/// The names of the recording that the light copy `name` can be of.
pub fn originals(name: &str) -> Vec<String> {
    renamed(name, "lrv", "insv", ["LRV_", "VID_"], ["00", "10"])
}

fn renamed(name: &str, from: &str, to: &str, prefix: [&str; 2], lenses: [&str; 2]) -> Vec<String> {
    let Some((stem, ext)) = name.rsplit_once('.').filter(|n| n.1.eq_ignore_ascii_case(from)) else { return Vec::new() };
    let ext = if ext.chars().all(|c| c.is_ascii_uppercase()) { to.to_uppercase() } else { to.to_string() };
    let stem = stem.strip_prefix(prefix[0]).map_or_else(|| stem.to_string(), |rest| format!("{}{rest}", prefix[1]));
    let mut names: Vec<String> = lens_part(&stem).map(|(a, _, b)| lenses.map(|l| format!("{a}{l}{b}.{ext}")).to_vec()).unwrap_or_default();
    names.push(format!("{stem}.{ext}"));
    names
}

/// A name around its two digits for the lens, which stand before the last `_`.
fn lens_part(name: &str) -> Option<(&str, &str, &str)> {
    let last = name.rfind('_')?;
    let from = name.get(..last)?.rfind('_')? + 1;
    let lens = name.get(from..last)?;
    (lens.len() == 2 && lens.bytes().all(|b| b.is_ascii_digit())).then(|| (&name[..from], lens, &name[last..]))
}

/// The lens formulas of the four kinds of calibration, in pixels from the axis.
#[derive(Clone, Copy, Debug)]
enum Curve {
    /// The unified camera model of Mei with radial, tangential and prism terms.
    Unified { xi: f64, focal: [f64; 2], k: [f64; 5], p: [f64; 4], s: [f64; 4] },
    /// `focal * θ (1, θ, θ², θ³) · c`.
    Even { focal: f64, c: [f64; 4] },
}

/// One lens of a calibration.
#[derive(Clone, Copy, Debug)]
struct Glass {
    curve: Curve,
    /// The axis, and the size of this lens's part of the sensor.
    center: [f64; 2],
    frame: [f64; 2],
    /// Yaw, pitch and roll in degrees.
    angles: [f64; 3],
}

impl Curve {
    fn at(&self, theta: f64, [cos, sin]: [f64; 2]) -> [f64; 2] {
        match *self {
            Curve::Unified { xi, focal, k, p: [a, b, c, e], s } => {
                let m = theta.sin() / (xi + theta.cos());
                let (x, y, q) = (m * cos, m * sin, m * m);
                let d = 1.0 + k.iter().rev().fold(0.0, |sum, k| (sum + k) * q);
                let (a, b, xy) = (a + c * q, b + e * q, 2.0 * x * y);
                [
                    focal[0] * (x * d + (q + 2.0 * x * x) * a + xy * b + s[0] * q + s[1] * q * q),
                    focal[1] * (y * d + (q + 2.0 * y * y) * b + xy * a + s[2] * q + s[3] * q * q),
                ]
            }
            Curve::Even { focal, c } => {
                let r = focal * theta * c.iter().rev().fold(0.0, |sum, c| sum * theta + c);
                [r * cos, r * sin]
            }
        }
    }
}

/// Half of what a kind of lens sees, in radians: the older calibrations give the picture's radius there.
fn half_field(kind: f64) -> f64 {
    let degrees = match kind as u32 {
        19 | 33 | 38 | 40 | 41 | 44 | 70 | 71 | 85 | 113 | 131 | 142 | 149 | 150 | 193 => 100.0,
        140 | 141 | 156 => 97.5,
        _ => 95.0,
    };
    f64::to_radians(degrees)
}

/// The curve of an X5's lens, for the oldest calibrations, which give nothing but a radius.
const USUAL: [f64; 4] = [1.0, -0.187, 0.269, -0.0875];

fn even(radius: f64, c: [f64; 4], half: f64) -> Option<Curve> {
    let whole = Curve::Even { focal: 1.0, c }.at(half, [1.0, 0.0])[0];
    let focal = radius / whole;
    (focal.is_finite() && focal > 0.0).then_some(Curve::Even { focal, c })
}

/// Read a calibration of two lenses: numbers between `_`, first how many lenses, last its kind.
fn calibration(text: &str) -> Option<[Glass; 2]> {
    let n: Vec<f64> = text
        .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .split('_')
        .map(|t| t.parse().ok().filter(|v: &f64| v.is_finite()))
        .collect::<Option<_>>()?;
    if n.first() != Some(&2.0) {
        return None;
    }
    let version = (*n.last()? as u32) >> 16;
    let of = |b: &[f64], i: usize| {
        let &[wide, high, kind] = b.last_chunk()?;
        // the curve, and where the axis stands; the angles come after it
        let (curve, at) = match (version, b.len()) {
            (6, 27) => {
                let (k, p, s) = ([b[11], b[12], b[13], b[14], b[15]], [b[16], b[17], b[18], b[19]], [b[20], b[22], b[21], b[23]]);
                (Curve::Unified { xi: b[0], focal: [b[1], b[2]], k, p, s }, 3)
            }
            (3, 19) => (Curve::Unified { xi: b[0], focal: [b[1], b[2]], k: [b[11], b[12], b[13], 0.0, 0.0], p: [b[15], b[14], 0.0, 0.0], s: [0.0; 4] }, 3),
            (2, 16) => (even(b[0], [b[9], b[10], b[11], b[12]], half_field(kind))?, 1),
            (0, 9) => (even(b[0], USUAL, half_field(f64::from(kind as u32 & 0xff)))?, 1),
            _ => return None,
        };
        let frame = [wide / 2.0, high];
        let glass = Glass { curve, center: [b[at] - frame[0] * i as f64, b[at + 1]], frame, angles: [b[at + 2], b[at + 3], b[at + 4]] };
        let sane = (64.0..65536.0).contains(&frame[0]) && glass.center.iter().zip(frame).all(|(c, f)| (0.3..0.7).contains(&(c / f)));
        sane.then_some(glass)
    };
    let body = n.get(1..n.len() - 1)?;
    if version == 0 {
        // the size and the kind stand once at the end
        let (a, b, size) = (n.get(1..7)?, n.get(7..13)?, n.get(13..16).filter(|_| n.len() == 16)?);
        return Some([of(&[a, size].concat(), 0)?, of(&[b, size].concat(), 1)?]);
    }
    let (a, b) = body.split_at_checked(body.len() / 2).filter(|(a, b)| a.len() == b.len())?;
    Some([of(a, 0)?, of(b, 1)?])
}

/// The turn from the camera's axes (right, down, along the first lens) to lens `i`'s.
fn placed(angles: [f64; 3], i: usize) -> Quat {
    let written = |[yaw, pitch, roll]: [f64; 3], i: usize| {
        let turn = Quat::about(Vec3::Y, pitch.to_radians() + FRAC_PI_2) * Quat::about(Vec3::Z, yaw.to_radians()) * Quat::about(Vec3::X, roll.to_radians());
        if i == 0 { turn * Quat::about(Vec3::Z, PI) } else { turn }
    };
    written(angles, i) * written([0.0, 0.0, 90.0], 0).inverse()
}

/// The angle up to which a lens is fitted.
const FITTED: f64 = 98.0 * PI / 180.0;
/// Unknowns: the axis (2), the curve (6), askew (2).
const TERMS: usize = 10;

/// Our lens model for a calibration, seen through the `window` that the pictures show.
///
/// The model stays below half a pixel of the newer calibrations at 6K (three of the older ones, which are
/// rougher themselves), which spares the renderers a second one.
fn fit(glass: &[Glass; 2], window: Option<[[f64; 2]; 3]>) -> Option<Rig> {
    // body (right, forward along the second lens, up) to the camera's axes: half a turn about right
    // and down each
    let from_body = Quat::new(0.0, 0.0, std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2);
    let mut lenses = [None; 2];
    for (i, (g, out)) in glass.iter().zip(&mut lenses).enumerate() {
        let [sensor, part, moved] = window.unwrap_or([g.frame, g.frame, [0.0; 2]]);
        // calibration pixels to shares of the picture
        let scale: [f64; 2] = std::array::from_fn(|k| sensor[k] / g.frame[k] / part[k]);
        let center: [f64; 2] = std::array::from_fn(|k| g.center[k] * scale[k] - ((sensor[k] - part[k]) * 0.5 + moved[k]) / part[k]);
        let c = fitted(&g.curve, scale)?;
        let lens = Lens { center: [center[0] + c.center[0], center[1] + c.center[1]], from_body: placed(g.angles, i) * from_body, ..c };
        let lens = Lens { max_theta: usable_angle(&lens), ..lens };
        let sane =
            lens.focal.iter().all(|f| (0.1..1.0).contains(f)) && lens.center.iter().all(|c| (0.3..0.7).contains(c)) && lens.max_theta > 80f64.to_radians();
        *out = sane.then_some(lens);
    }
    let [Some(back), Some(front)] = lenses else { return None };
    Some(Rig { lenses: [back, front] })
}

/// Least squares over the whole picture; the center is what has to be added to the axis.
fn fitted(curve: &Curve, scale: [f64; 2]) -> Option<Lens> {
    let near = curve.at(1e-4, [1.0, 1.0]);
    let ratio = (near[1] * scale[1]) / (near[0] * scale[0]);
    let mut lens = Lens { center: [0.0; 2], focal: [0.0; 2], k: [0.0; 5], tangential: [0.0; 2], from_body: Quat::IDENTITY, max_theta: 0.0 };
    // the askew terms go by the radius of the round before
    for round in 0..4 {
        let mut sums = [[0.0; TERMS + 1]; TERMS];
        let mut add = |row: [f64; TERMS], value: f64| {
            for (sum, a) in sums.iter_mut().zip(row) {
                for (s, b) in sum.iter_mut().zip(row.into_iter().chain([value])) {
                    *s += a * b;
                }
            }
        };
        for step in 1..=60 {
            let u = f64::from(step) / 60.0;
            let theta = u * FITTED;
            for around in 0..24 {
                let (sin, cos) = (f64::from(around) * PI / 12.0).sin_cos();
                let [x, y] = curve.at(theta, [cos, sin]);
                let powers: [f64; 6] = std::array::from_fn(|j| u.powi(2 * j as i32 + 1));
                let r = if round == 0 { theta } else { lens.radius(theta) };
                let (px, py) = (r * cos, r * sin);
                let (q, xy) = (r * r, 2.0 * px * py);
                let p = powers.map(|p| p * cos);
                add([1.0, 0.0, p[0], p[1], p[2], p[3], p[4], p[5], xy, q + 2.0 * px * px], x * scale[0]);
                let p = powers.map(|p| p * sin * ratio);
                add([0.0, 1.0, p[0], p[1], p[2], p[3], p[4], p[5], ratio * (q + 2.0 * py * py), ratio * xy], y * scale[1]);
            }
        }
        let c = solve(sums)?;
        let focal = c[2] / FITTED;
        lens.center = [c[0], c[1]];
        lens.focal = [focal, focal * ratio];
        lens.k = std::array::from_fn(|j| c[3 + j] / FITTED.powi(2 * j as i32 + 3) / focal);
        lens.tangential = [c[8] / focal, c[9] / focal];
        if !focal.is_finite() || focal <= 0.0 {
            return None;
        }
    }
    Some(lens)
}

/// Gauss's elimination.
fn solve(mut m: [[f64; TERMS + 1]; TERMS]) -> Option<[f64; TERMS]> {
    for i in 0..TERMS {
        let best = (i..TERMS).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, best);
        let row = m[i];
        if !row[i].is_finite() || row[i].abs() < 1e-14 {
            return None;
        }
        for (j, other) in m.iter_mut().enumerate().filter(|(j, _)| *j != i) {
            let f = other[i] / row[i];
            let from = if j < i { i } else { 0 };
            other.iter_mut().zip(row).skip(from).for_each(|(o, r)| *o -= f * r);
        }
    }
    Some(std::array::from_fn(|i| m[i][TERMS] / m[i][i]))
}

/// The gyro's axes in the camera body's, for each model, and how far that can be trusted.
///
/// The X5's were found with a real recording, and agree with a calibration of that very camera that
/// others measured (KIWI, <https://github.com/TToTMooN/KIWI_software>, Apache-2.0) to 0.2°. The X6's
/// are VR180-Silver-Bullet's. telemetry-parser gives the X models before it the axes of the X5.
fn gyro_axes(model: &str) -> (fn([f64; 3]) -> Vec3, Axes) {
    let usual: fn([f64; 3]) -> Vec3 = |[x, y, z]| Vec3::new(z, y, -x);
    match model {
        "X5" => (usual, Axes::Known),
        "X6" => (|[x, y, z]| Vec3::new(-z, -y, -x), Axes::Likely),
        _ if model.starts_with('X') => (usual, Axes::Likely),
        _ => (usual, Axes::Unknown),
    }
}

/// One reading in body axes: where the accelerometer says up is, in any unit, and radians a second.
#[derive(Clone, Copy, Debug)]
struct Reading {
    seconds: f64,
    up: Vec3,
    spin: Vec3,
}

/// How fast the accelerometer pulls the gyro's idea of up to its own, a second, and how fast the
/// gyro's own error is learned from that.
const PULL: f64 = 0.3;
const LEARN: f64 = 0.02;
/// Readings beyond this many a second add memory and nothing to see.
const MOST_READINGS: f64 = 1200.0;

/// Body to world for every reading.
fn fuse(readings: &[Reading]) -> Vec<(f64, Quat)> {
    let (Some(first), Some(last)) = (readings.first(), readings.last()) else { return Vec::new() };
    // whatever its unit, an accelerometer mostly reads one g
    let mut pulls: Vec<f64> = readings.iter().step_by((readings.len() / 4000).max(1)).map(|r| r.up.length()).collect();
    pulls.sort_by(f64::total_cmp);
    let g = pulls.get(pulls.len() / 2).copied().unwrap_or(0.0).max(1e-9);
    let begin = readings.iter().take_while(|r| r.seconds < first.seconds + 0.5).fold(Vec3::default(), |sum, r| sum + r.up);
    let every = ((readings.len() as f64 / (last.seconds - first.seconds).max(1e-3)) / MOST_READINGS).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(readings.len() / every + 1);
    let mut error = resting(readings);
    let mut q = Quat::between(begin, Vec3::Z);
    // once to learn the gyro's own error, back to find out how the camera was held at the start, and
    // once for good
    for (back, learn) in [(false, LEARN), (true, 0.0), (false, 0.0)] {
        let mut before = if back { last.seconds } else { first.seconds };
        for n in 0..readings.len() {
            let i = if back { readings.len() - 1 - n } else { n };
            let r = &readings[i];
            let step = (r.seconds - before).abs().min(0.1);
            before = r.seconds;
            let up = r.up * (1.0 / g);
            let trust = (1.0 - (up.length() - 1.0).abs() * 4.0).max(0.0);
            let off = up.normalized().cross(q.inverse().rotate(Vec3::Z)) * trust;
            error = error - off * (learn * step);
            let spin = (r.spin - error) * if back { -1.0 } else { 1.0 } + off * PULL;
            q = q * Quat::about(spin, spin.length() * step);
            if !back && learn == 0.0 && i % every == 0 {
                out.push((r.seconds, q));
            }
        }
    }
    out
}

/// What the gyro reads while the camera stands still, if it does for a second anywhere.
fn resting(readings: &[Reading]) -> Vec3 {
    let mut found: Option<(f64, Vec3)> = None;
    let mut from = 0;
    while let Some(first) = readings.get(from) {
        let count = readings[from..].iter().take_while(|r| r.seconds < first.seconds + 1.0).count();
        let part = &readings[from..from + count];
        from += count.max(1);
        if part.last().is_none_or(|l| l.seconds - first.seconds < 0.9) {
            continue;
        }
        let mean = part.iter().fold(Vec3::default(), |sum, r| sum + r.spin) * (1.0 / count as f64);
        let spread = (part.iter().map(|r| (r.spin - mean).dot(r.spin - mean)).sum::<f64>() / count as f64).sqrt();
        if spread < 0.012 && mean.length() < 0.06 && found.is_none_or(|f| spread < f.0) {
            found = Some((spread, mean));
        }
    }
    found.map_or(Vec3::default(), |f| f.1)
}

#[cfg(test)]
#[path = "insv_tests.rs"]
mod tests;
