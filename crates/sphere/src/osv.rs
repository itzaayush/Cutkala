//! The lens calibration and gyro data DJI's 360° cameras write into their `djmd` track, one protocol
//! buffer message for each picture.
//!
//! The field numbers, the axes of the gyro data and the rules that scale a calibration to a
//! recording mode are OpenOSV's findings (<https://github.com/Kemerd/OpenOSV>, Apache-2.0:
//! `docs/FORMAT.md`, `docs/GEOMETRY.md`); the code is our own. Damaged data is read as far as it goes.
//!
//! The first video track (and the left half of an `.LRF`) is the "slave" lens, our back one; the
//! second is the "master", our front one.

use std::fmt;

use crate::math::{Quat, Vec3};
use crate::{Attitude, Lens, Rig};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsvError {
    /// The first message holds no calibration that can be used.
    NoCalibration,
}

impl fmt::Display for OsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OsvError::NoCalibration => write!(f, "the file has no lens calibration"),
        }
    }
}

impl std::error::Error for OsvError {}

/// The value of one field, as it is on the wire.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Value<'a> {
    Varint(u64),
    Fixed32([u8; 4]),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    pub(crate) fn bytes(self) -> Option<&'a [u8]> {
        if let Value::Bytes(b) = self { Some(b) } else { None }
    }

    /// Any number; DJI writes some pixel counts as floats.
    pub(crate) fn number(self) -> Option<f64> {
        let v = match self {
            Value::Varint(v) => v as f64,
            Value::Fixed32(b) => f64::from(f32::from_le_bytes(b)),
            Value::Fixed64(b) => f64::from_le_bytes(b),
            Value::Bytes(_) => return None,
        };
        v.is_finite().then_some(v)
    }

    pub(crate) fn integer(self) -> Option<u64> {
        if let Value::Varint(v) = self { Some(v) } else { None }
    }
}

/// The fields of a message in order; ends early where the data is damaged.
pub(crate) struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for i in 0..10 {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << (7 * i);
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let mut read = || {
            let key = self.varint()?;
            let value = match key & 7 {
                0 => Value::Varint(self.varint()?),
                1 => {
                    let (v, rest) = self.0.split_first_chunk()?;
                    self.0 = rest;
                    Value::Fixed64(*v)
                }
                2 => {
                    let length = usize::try_from(self.varint()?).ok()?;
                    let (v, rest) = self.0.split_at_checked(length)?;
                    self.0 = rest;
                    Value::Bytes(v)
                }
                5 => {
                    let (v, rest) = self.0.split_first_chunk()?;
                    self.0 = rest;
                    Value::Fixed32(*v)
                }
                _ => return None,
            };
            Some((key >> 3, value))
        };
        let field = read();
        if field.is_none() {
            self.0 = &[];
        }
        field
    }
}

/// The last value of a field, as protocol buffers ask.
pub(crate) fn field(message: &[u8], number: u64) -> Option<Value<'_>> {
    Fields(message).filter(|f| f.0 == number).last().map(|f| f.1)
}

/// The message at the end of a path of fields.
pub(crate) fn inner<'a>(message: &'a [u8], path: &[u64]) -> Option<&'a [u8]> {
    path.iter().try_fold(message, |m, number| field(m, *number)?.bytes())
}

/// A number DJI wraps in a message of its own.
fn wrapped(message: &[u8], number: u64) -> Option<f64> {
    field(field(message, number)?.bytes()?, 1)?.number()
}

/// The floats of a repeated field, packed or not.
fn floats(message: &[u8], number: u64) -> Vec<f64> {
    let mut out = Vec::new();
    for (_, value) in Fields(message).filter(|f| f.0 == number) {
        match value {
            Value::Bytes(b) => out.extend(b.as_chunks::<4>().0.iter().map(|c| f64::from(f32::from_le_bytes(*c)))),
            v => out.extend(v.number()),
        }
    }
    out
}

/// Four stored numbers in order; `None` when they are no rotation, as in slots the camera leaves empty.
fn quaternion(message: &[u8]) -> Option<[f64; 4]> {
    let mut q = [0.0; 4];
    for (number, value) in Fields(message) {
        if let (1..=4, Some(v)) = (number, value.number()) {
            q[number as usize - 1] = v;
        }
    }
    usable(q)
}

fn usable(q: [f64; 4]) -> Option<[f64; 4]> {
    let length: f64 = q.iter().map(|v| v * v).sum();
    (length.is_finite() && (0.5..2.0).contains(&length)).then_some(q)
}

/// The cameras build their messages of the same parts and number them differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Camera {
    Osmo360,
    Avata360,
}

impl Camera {
    /// In the clip's part of the first message: focal length, gyro rate, sensor size.
    fn clip_fields(self) -> [u64; 3] {
        if self == Camera::Osmo360 { [8, 10, 14] } else { [6, 8, 12] }
    }

    /// In the stream's part: calibrations, lens accessory.
    fn stream_fields(self) -> [u64; 2] {
        if self == Camera::Osmo360 { [6, 7] } else { [5, 6] }
    }

    /// The attitude in the camera's part of a picture's message.
    fn attitude_field(self) -> u64 {
        if self == Camera::Osmo360 { 9 } else { 22 }
    }

    /// The axes a person expects (right, forward, up) in those of the camera body. The Avata flies
    /// with its front lens looking down and its nose along the body's -Z.
    fn mount(self) -> Quat {
        if self == Camera::Osmo360 { Quat::IDENTITY } else { Quat::new(0.0, 0.0, -std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2) }
    }
}

/// One stored calibration, in pixels of a picture `side` wide.
struct Slot {
    side: f64,
    lens: Lens,
}

/// Where the lenses' pictures stop being useful whatever the calibration says, in degrees.
const WIDEST: f64 = 97.0;

fn slot(message: &[u8]) -> Option<Slot> {
    let mut n = [0.0; 20];
    for (number, value) in Fields(message) {
        if let (1..=19, Some(v)) = (number, value.number()) {
            n[number as usize] = v;
        }
    }
    let written = field(message, 28).and_then(Value::bytes).and_then(quaternion);
    let from_body = match written.or_else(|| usable(floats(message, 21).try_into().ok()?)) {
        Some([w, x, y, z]) => Quat::new(w, x, y, z),
        // the Avata writes angles alone; none at all means nothing was written
        None if n[12..15].iter().any(|a| *a != 0.0) => {
            Quat::about(Vec3::Y, n[12].to_radians()) * Quat::about(Vec3::Z, n[14].to_radians()) * Quat::about(Vec3::X, n[13].to_radians())
        }
        None => return None,
    };
    let lens = Lens { center: [n[3], n[4]], focal: [n[1], n[2]], k: [n[5], n[6], n[7], n[8], n[15]], tangential: [0.0; 2], from_body, max_theta: 0.0 };
    let side = n[10];
    let sane = (16.0..65536.0).contains(&side)
        && lens.focal.iter().all(|f| (0.1..1.0).contains(&(f / side)))
        && lens.center.iter().all(|c| (0.3..0.7).contains(&(c / side)));
    sane.then_some(Slot { side, lens })
}

/// The focal length DJI notes for a stream is this share of its width in every clip known. An `.LRF`
/// repeats the one of its original, which tells the mode it was made from.
const FOCAL_SHARE: f64 = 829.361_2 / 3000.0;
/// What the modes below 8K show of the sensor's 3840 pixels, and the scale measured for it at 6K.
const CROP: f64 = 3776.0;
const SCALE_6K: f64 = 0.794_492;

/// Calibration pixels to pixels of a stream `side` wide.
fn stream_scale(side: f64, calibration: f64, noted: Option<f64>, focal: f64) -> f64 {
    let prior = side / CROP.min(calibration);
    if side == calibration {
        return 1.0;
    }
    if side == 3000.0 && calibration == 3840.0 {
        return SCALE_6K;
    }
    let Some(noted) = noted.filter(|f| *f > 0.0) else { return prior };
    let original = (noted / FOCAL_SHARE).round();
    let scale = if original < side * 1.4 {
        noted / focal
    } else if original <= calibration * 2.0 {
        // a light copy shows what its original does
        let of_original = if original == calibration {
            1.0
        } else if original == 3000.0 && calibration == 3840.0 {
            SCALE_6K
        } else {
            noted / focal
        };
        of_original * side / original
    } else {
        prior
    };
    if (0.75..1.3).contains(&(scale / prior)) { scale } else { prior }
}

/// The angle up to which a lens (in shares of its picture) can be used: as long as the calibration
/// keeps growing with the angle and stays inside the picture, up to [`WIDEST`].
pub(crate) fn usable_angle(lens: &Lens) -> f64 {
    let step = 0.1_f64.to_radians();
    let focal = lens.focal[0].max(lens.focal[1]);
    let room = 0.5 - lens.center.iter().map(|c| (c - 0.5).abs()).fold(0.0, f64::max);
    let mut theta = 0.0;
    while theta < WIDEST.to_radians() {
        let next = theta + step;
        // a slope this small is about to turn back
        let slope = (lens.radius(next) - lens.radius(theta)) / step;
        if slope < 0.15 || (next > 93_f64.to_radians() && lens.radius(next) * focal > room) {
            break;
        }
        theta = next;
    }
    theta.min(WIDEST.to_radians())
}

/// The calibrations to try, best first, each as its back and front slot.
fn slot_order(accessory: u64) -> Vec<[u64; 2]> {
    let mut order = match accessory {
        1 => vec![[5, 6]],
        2 => vec![[9, 10], [7, 8]],
        _ => vec![],
    };
    order.extend([[1, 2], [11, 12], [3, 4], [17, 18], [19, 20], [21, 22], [23, 24], [15, 16], [13, 14]]);
    order
}

/// The lenses as `camera` numbers its message.
fn read_rig(message: &[u8], camera: Camera, side: f64) -> Option<Rig> {
    let [calibrations, accessory] = camera.stream_fields();
    let stream = inner(message, &[2])?;
    let slots = field(stream, calibrations)?.bytes()?;
    let accessory = field(stream, accessory).and_then(Value::bytes).and_then(|m| field(m, 1)?.integer()).unwrap_or(0);
    let noted = inner(message, &[1]).and_then(|clip| wrapped(clip, camera.clip_fields()[0]));
    slot_order(accessory).into_iter().find_map(|pair| {
        let read = |number| slot(field(slots, number)?.bytes()?);
        let pair = [read(pair[0])?, read(pair[1])?];
        let focal = pair.iter().map(|s| s.lens.focal[0]).sum::<f64>() / 2.0;
        let lenses = pair.map(|Slot { side: from, lens }| {
            let to = if side > 0.0 { side } else { from };
            let scale = stream_scale(to, from, noted, focal);
            let lens = Lens { center: lens.center.map(|c| 0.5 + (c - from * 0.5) * scale / to), focal: lens.focal.map(|f| f * scale / to), ..lens };
            Lens { max_theta: usable_angle(&lens), ..lens }
        });
        let looks = |lens: &Lens, sign: f64| lens.from_body.inverse().rotate(Vec3::Z).y * sign > 0.7 && lens.max_theta > 80_f64.to_radians();
        (looks(&lenses[0], -1.0) && looks(&lenses[1], 1.0)).then_some(Rig { lenses })
    })
}

/// Readings beyond this many a second add memory and nothing to see.
const MOST_READINGS: f64 = 1200.0;
/// The reading of a batch that belongs to the picture's own time.
const ANCHOR: f64 = 4.0;

/// Reads a clip's messages in order.
#[derive(Debug)]
pub struct Reader {
    rig: Rig,
    readings: Vec<(f64, Quat)>,
    camera: Camera,
    /// Gyro readings a second.
    rate: f64,
    /// Seconds the sensor takes to read a picture; 0 when the file doesn't tell.
    readout: f64,
}

impl Reader {
    /// From the first message, and the side in pixels of one lens's picture in the file.
    pub fn new(first: &[u8], lens_side: u32) -> Result<Reader, OsvError> {
        let clip = inner(first, &[1]).unwrap_or(&[]);
        let name = inner(clip, &[1, 1]).map(|n| String::from_utf8_lossy(n).to_lowercase()).unwrap_or_default();
        let order = if name.contains("avata") { [Camera::Avata360, Camera::Osmo360] } else { [Camera::Osmo360, Camera::Avata360] };
        // the name can be new while the numbers are known: the calibration tells which ones fit
        let (camera, rig) = order.into_iter().find_map(|c| Some((c, read_rig(first, c, f64::from(lens_side))?))).ok_or(OsvError::NoCalibration)?;
        let [_, rate, sensor] = camera.clip_fields();
        let rate = wrapped(clip, rate).filter(|r| (10.0..100_000.0).contains(r)).unwrap_or(1000.0);
        // one line's time in nanoseconds, and the lines
        let line = wrapped(clip, if camera == Camera::Osmo360 { 13 } else { 11 }).unwrap_or(0.0);
        let lines = field(clip, sensor).and_then(Value::bytes).and_then(|m| field(m, 2)?.number()).unwrap_or(0.0);
        let readout = Some(line * lines * 1e-9).filter(|r| (0.0..0.05).contains(r)).unwrap_or(0.0);
        Ok(Reader { rig, readings: Vec::new(), camera, rate, readout })
    }

    pub fn rig(&self) -> Rig {
        self.rig
    }

    /// Add the gyro readings of the message shown at `seconds` (the first one included).
    pub fn push(&mut self, seconds: f64, message: &[u8]) {
        let Some(frame) = inner(message, &[3]) else { return };
        let gyro = inner(frame, &[3]).unwrap_or(&[]);
        let batch = [&[2, 1][..], &[4]].into_iter().filter_map(|path| inner(gyro, path)).find(|b| field(b, 3).is_some());
        let shot = inner(frame, &[2]).unwrap_or(&[]);
        let Some(batch) = batch else {
            let own = field(shot, self.camera.attitude_field()).and_then(Value::bytes).and_then(quaternion);
            self.readings.extend(own.map(|q| (seconds, body_to_world(q, self.camera))));
            return;
        };
        let count = Fields(batch).filter(|f| f.0 == 3).count();
        let start = if count == 1 { 0.0 } else { self.batch_start(message, batch, shot) };
        let every = (self.rate / MOST_READINGS).ceil().max(1.0) as usize;
        for (i, (_, value)) in Fields(batch).filter(|f| f.0 == 3).enumerate().step_by(every) {
            if let Some(q) = value.bytes().and_then(quaternion) {
                self.readings.push((seconds + start + i as f64 / self.rate, body_to_world(q, self.camera)));
            }
        }
    }

    /// When a batch's first reading was taken, in seconds after the time its picture stands for: the
    /// middle of the exposure of its middle line.
    fn batch_start(&self, message: &[u8], batch: &[u8], shot: &[u8]) -> f64 {
        let stamps = taken_at(message).zip(field(batch, 1).and_then(Value::integer));
        // the batch has the low 32 bits of the same clock; one far off is another clock
        let after = stamps.map(|(picture, batch)| (batch as u32).wrapping_sub(picture as u32) as i32).filter(|d| d.abs() <= 5000);
        match after {
            Some(after) if self.readout > 0.0 => {
                let exposure = field(shot, 4).and_then(Value::bytes).and_then(exposure).unwrap_or(0.0);
                f64::from(after) * 1e-6 - (self.readout - exposure) * 0.5
            }
            _ => -ANCHOR / self.rate,
        }
    }

    pub fn finish(self) -> Option<Attitude> {
        (!self.readings.is_empty()).then(|| Attitude::new(self.readings).mounted(self.camera.mount()))
    }
}

/// Exposure time in seconds, from a numerator and denominator, packed or not.
fn exposure(message: &[u8]) -> Option<f64> {
    let mut parts = Vec::new();
    for (_, value) in Fields(message).filter(|f| f.0 == 1) {
        match value {
            Value::Bytes(b) => {
                let mut rest = Fields(b);
                while let Some(v) = rest.varint() {
                    parts.push(v);
                }
            }
            v => parts.extend(v.integer()),
        }
    }
    let [over, under] = parts[..] else { return None };
    Some(over as f64 / under as f64).filter(|s| *s > 0.0 && *s <= 0.1)
}

/// A stored attitude to body to world with Z up. The file has x, y, z, w of world to sensor, whose
/// axes are the body's Y, -Z and -X.
fn body_to_world([x, y, z, w]: [f64; 4], camera: Camera) -> Quat {
    Quat::new(w, -y, z, x) * camera.mount().inverse()
}

/// When the camera took the picture of `message`, in microseconds of its own clock: tells dropped
/// frames.
pub fn taken_at(message: &[u8]) -> Option<u64> {
    field(inner(message, &[3, 1])?, 2)?.integer()
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A small protocol buffer writer.
    #[derive(Clone, Default)]
    struct Out(Vec<u8>);

    impl Out {
        fn varint(mut self, mut v: u64) -> Self {
            while v >= 0x80 {
                self.0.push(v as u8 | 0x80);
                v >>= 7;
            }
            self.0.push(v as u8);
            self
        }
        fn int(self, number: u64, v: u64) -> Self {
            self.varint(number << 3).varint(v)
        }
        fn float(self, number: u64, v: f64) -> Self {
            let mut out = self.varint(number << 3 | 5);
            out.0.extend((v as f32).to_le_bytes());
            out
        }
        fn bytes(self, number: u64, v: &[u8]) -> Self {
            let mut out = self.varint(number << 3 | 2).varint(v.len() as u64);
            out.0.extend(v);
            out
        }
        fn message(self, number: u64, v: Out) -> Self {
            self.bytes(number, &v.0)
        }
        fn floats(self, first: u64, v: &[f64]) -> Self {
            v.iter().zip(first..).fold(self, |out, (v, number)| out.float(number, *v))
        }
    }

    const K: [f64; 5] = [0.05, -0.01, 0.002, -0.0003, 0.00001];

    fn lens(front: bool, quaternion: bool) -> Out {
        let out = Out::default().floats(1, &[1043.0, 1044.0, 1925.0, 1917.0, K[0], K[1], K[2], K[3], 0.0, 3840.0, 3840.0]);
        let q = from_body(front);
        if quaternion {
            out.float(15, K[4]).message(28, Out::default().floats(1, &[q.w, q.x, q.y, q.z]))
        } else {
            // yaw, pitch, roll as the Avata writes them
            out.floats(12, &[if front { 0.0 } else { 180.0 }, 90.0, 0.0]).float(15, K[4]).floats(21, &[])
        }
    }

    fn from_body(front: bool) -> Quat {
        Quat::about(Vec3::Y, if front { 0.0 } else { std::f64::consts::PI }) * Quat::about(Vec3::X, std::f64::consts::FRAC_PI_2)
    }

    /// The camera's stored attitude for a body to world rotation.
    fn stored(q: Quat) -> Out {
        Out::default().floats(1, &[q.z, -q.x, q.y, q.w])
    }

    fn frame(stamp: u64, attitude: impl Fn(f64) -> Quat) -> Out {
        let batch =
            (0..17).fold(Out::default().int(1, stamp & 0xffff_ffff), |out, i| out.message(3, stored(attitude(stamp as f64 * 1e-6 + f64::from(i) * 1e-3))));
        let shot = Out::default().message(4, Out::default().bytes(1, &Out::default().varint(1).varint(500).0));
        Out::default()
            .message(1, Out::default().int(1, 2).int(2, stamp))
            .message(2, shot)
            .message(3, Out::default().message(2, Out::default().message(1, batch)))
    }

    fn first(camera: Camera, frame: Out) -> Vec<u8> {
        let osmo = camera == Camera::Osmo360;
        let [focal, rate, sensor] = camera.clip_fields();
        let mut clip = Out::default().message(1, Out::default().bytes(1, if osmo { b"dvtm_oq101.proto" } else { b"dvtm_AVATA360.proto" }));
        clip = clip.message(rate, Out::default().int(1, 1000)).message(sensor, Out::default().int(1, 3840).int(2, 3840));
        if osmo {
            clip = clip.message(focal, Out::default().float(1, 829.3612)).message(13, Out::default().int(1, 3429));
        }
        let (a, b) = if osmo { (1, 2) } else { (3, 4) };
        // an empty slot comes first, as the lens guards' do
        let slots = Out::default().message(5, Out::default().floats(1, &[0.0; 11])).message(a, lens(false, osmo)).message(b, lens(true, osmo));
        let [calibrations, accessory] = camera.stream_fields();
        let stream = Out::default().message(calibrations, slots).message(accessory, Out::default().int(1, 1));
        Out::default().message(1, clip).message(2, stream).message(3, frame).0
    }

    #[test]
    fn a_calibration_is_scaled_to_the_stream() {
        let message = first(Camera::Osmo360, frame(1_000_000, |_| Quat::IDENTITY));
        for (side, scale) in [(3840, 1.0), (3000, SCALE_6K), (1024, SCALE_6K * 1024.0 / 3000.0)] {
            let rig = Reader::new(&message, side).unwrap().rig();
            for (lens, front) in rig.lenses.iter().zip([false, true]) {
                let side = f64::from(side);
                assert!((lens.focal[1] * side - 1044.0 * scale).abs() < 1e-3, "{lens:?}");
                assert!((lens.center[0] * side - side / 2.0 - 5.0 * scale).abs() < 1e-3);
                assert!(lens.from_body.angle_to(from_body(front)) < 1e-6);
                assert!((lens.k[4] - K[4]).abs() < 1e-9);
                assert!((92.0..=97.0).contains(&lens.max_theta.to_degrees()), "{}", lens.max_theta.to_degrees());
            }
        }
        assert_eq!(taken_at(&message), Some(1_000_000));
        assert_eq!(Reader::new(&[], 3000).unwrap_err(), OsvError::NoCalibration);
    }

    #[test]
    fn readings_come_out_at_their_time_in_body_axes() {
        let at = |t: f64| crate::View { pan: 40.0 * (t - 5.0), tilt: 10.0, roll: 5.0, ..Default::default() }.rotation();
        let message = |i: u64| frame(5_000_000 + i * 16_683, at);
        let mut reader = Reader::new(&first(Camera::Osmo360, message(0)), 3000).unwrap();
        for i in 0..60 {
            reader.push(i as f64 * 0.016_683, &Out::default().message(3, message(i)).0);
        }
        let attitude = reader.finish().unwrap();
        assert!(attitude.readings.len() > 1000);
        // the picture stands for the middle of its readout, less half its exposure
        let late = (0.003_429 * 3.840 - 0.002) / 2.0;
        for t in [0.1, 0.5, 0.9] {
            let off = attitude.at(t).angle_to(at(5.0 + t + late)).to_degrees();
            assert!(off < 0.02, "{off} degrees off at {t}");
        }
    }

    #[test]
    fn the_avata_flies_forward_with_the_sky_up() {
        let nose = Quat::about(Vec3::Z, 0.4);
        let message = first(Camera::Avata360, frame(1_000_000, |_| nose));
        let mut reader = Reader::new(&message, 3840).unwrap();
        assert!(reader.rig().lenses[1].from_body.angle_to(from_body(true)) < 1e-6);
        reader.push(0.0, &message);
        let attitude = reader.finish().unwrap();
        // the front lens looks down
        assert!((attitude.at(0.0).rotate(Vec3::Y) - Vec3::Z * -1.0).length() < 1e-6);
        let view = attitude.at(0.0) * attitude.body_from_held(0.0, crate::Steady::Off, 0.0);
        assert!(view.angle_to(nose) < 1e-6);
    }

    #[test]
    fn damaged_messages_never_panic() {
        let good = first(Camera::Osmo360, frame(1_000_000, |_| Quat::IDENTITY));
        let mut seed = 1_u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        let read = |bytes: &[u8]| {
            taken_at(bytes);
            let mut reader = Reader::new(bytes, 3000).or_else(|_| Reader::new(&good, 3000)).unwrap();
            reader.push(0.0, bytes);
            assert!(reader.rig().lenses.iter().all(|l| l.max_theta.is_finite() && l.focal.iter().all(|f| f.is_finite())));
            if let Some(a) = reader.finish() {
                assert!(a.body_from_held(0.0, crate::Steady::Horizon, 0.5).w.is_finite());
            }
        };
        for length in 0..good.len() {
            read(&good[..length]);
        }
        for _ in 0..20_000 {
            let mut bad = good.clone();
            for _ in 0..1 + random() % 6 {
                let at = random() % bad.len();
                bad[at] = random() as u8;
            }
            read(&bad);
        }
        for _ in 0..5_000 {
            let noise: Vec<u8> = (0..random() % 200).map(|_| random() as u8).collect();
            read(&noise);
        }
    }
}
