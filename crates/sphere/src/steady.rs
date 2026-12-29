//! Holding the view steady with the camera's gyro data.
//!
//! A held view is worked out once for each strength on a grid of a hundred steps a second, and
//! looked up for every picture; only the camera's own attitude is read at full speed, because every
//! shake left in it would show. All smoothing runs forwards and backwards, so the view never lags.
//!
//! The levelling idea follows OpenOSV (<https://github.com/Kemerd/OpenOSV>, Apache-2.0,
//! `Stabilization.cpp`); the filters and the heading are our own.

use std::f64::consts::PI;
use std::sync::{Arc, PoisonError, RwLock};

use crate::math::{Quat, Vec3};

/// What the view holds on to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Steady {
    /// Turns with the camera.
    #[default]
    Off,
    /// Follows the camera's turns smoothly.
    Smooth,
    /// Follows them smoothly with the horizon level.
    Horizon,
    /// Looks at the same place whatever the camera does.
    Locked,
}

impl Steady {
    pub const ALL: [Steady; 4] = [Steady::Off, Steady::Smooth, Steady::Horizon, Steady::Locked];
}

/// How well it is known which way the gyro sits in the camera.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axes {
    #[default]
    Known,
    /// As published for the model; the picture may say otherwise ([`crate::axes`]).
    Likely,
    /// Only the picture can tell: nothing is held on to until it has.
    Unknown,
}

/// The camera's attitude through a recording: body to world, the world's Z up.
#[derive(Debug, Default)]
pub struct Attitude {
    /// Seconds from the first picture, in order, and the attitude then.
    pub readings: Vec<(f64, Quat)>,
    /// See [`Attitude::mounted`].
    mount: Quat,
    /// How well the readings' axes are known.
    pub axes: Axes,
    /// The paths worked out last, the newest at the end.
    paths: RwLock<Vec<Arc<Path>>>,
}

/// The seconds a held view averages over (to each side) at strength 0 and at strength 1.
const SHORTEST: f64 = 0.1;
const LONGEST: f64 = 2.0;
/// Steps of the strength that have their own path.
const STRENGTHS: f64 = 128.0;
/// Paths kept, so that dragging the strength doesn't fill the memory.
const KEPT: usize = 6;
const STEP: f64 = 0.01;
/// Longer recordings get longer steps.
const MOST_STEPS: f64 = 2_000_000.0;

/// What the view holds on to with one strength, evenly spaced in time.
#[derive(Debug)]
struct Path {
    strength: u32,
    /// How many readings it was made of.
    readings: usize,
    start: f64,
    step: f64,
    /// The camera's attitude without its shakes.
    smooth: Vec<Quat>,
    /// Its heading, counter-clockwise from the world's Y, without jumps.
    heading: Vec<f64>,
}

impl Attitude {
    /// Puts the readings in order, and leaves out those that say nothing.
    pub fn new(mut readings: Vec<(f64, Quat)>) -> Self {
        readings.retain(|(t, q)| t.is_finite() && q.dot(*q).is_finite());
        readings.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { readings, ..Self::default() }
    }

    /// For a camera that isn't carried with its front lens forward: the turn from right, forward and
    /// up as a person sees them to the camera body.
    pub fn mounted(self, mount: Quat) -> Self {
        Self { mount, ..self }
    }

    /// Whether a view can be held steady with it.
    pub fn usable(&self) -> bool {
        !self.readings.is_empty() && self.axes != Axes::Unknown
    }

    /// The same movement of a camera whose body is turned by `turn` from the axes taken so far.
    pub fn turned(&self, turn: Quat) -> Self {
        let back = turn.inverse();
        Self { readings: self.readings.iter().map(|(t, q)| (*t, *q * back)).collect(), mount: self.mount, ..Self::default() }
    }

    /// The rotation from what the view holds on to, to the camera body at `seconds`.
    pub fn body_from_held(&self, seconds: f64, steady: Steady, strength: f64) -> Quat {
        if steady == Steady::Off || !self.usable() || !seconds.is_finite() {
            return self.mount;
        }
        let held = match steady {
            Steady::Locked => Quat::about(Vec3::Z, heading(self.carried(0.0))),
            _ => self.path(strength).at(seconds, steady),
        };
        self.mount * self.carried(seconds).inverse() * held
    }

    /// The attitude at `seconds`, or the nearest one there is.
    pub fn at(&self, seconds: f64) -> Quat {
        let next = self.readings.partition_point(|r| r.0 <= seconds);
        let (Some(b), Some(a)) = (self.readings.get(next).or(self.readings.last()), self.readings.get(next.saturating_sub(1))) else {
            return Quat::IDENTITY;
        };
        let u = if b.0 > a.0 { ((seconds - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 0.0 };
        a.1.slerp(b.1, u)
    }

    /// The attitude of the axes a person expects.
    fn carried(&self, seconds: f64) -> Quat {
        self.at(seconds) * self.mount
    }

    fn path(&self, strength: f64) -> Arc<Path> {
        let strength = if strength.is_finite() { (strength.clamp(0.0, 1.0) * STRENGTHS).round() as u32 } else { 0 };
        let fits = |p: &&Arc<Path>| p.strength == strength && p.readings == self.readings.len();
        if let Some(path) = self.paths.read().unwrap_or_else(PoisonError::into_inner).iter().find(fits) {
            return path.clone();
        }
        let path = Arc::new(self.worked_out(strength));
        let mut paths = self.paths.write().unwrap_or_else(PoisonError::into_inner);
        if paths.len() >= KEPT {
            paths.remove(0);
        }
        paths.push(path.clone());
        path
    }

    fn worked_out(&self, strength: u32) -> Path {
        let start = self.readings.first().map_or(0.0, |r| r.0);
        let length = self.readings.last().map_or(0.0, |r| r.0) - start;
        let step = STEP.max(length / MOST_STEPS);
        let count = (length / step).ceil() as usize + 1;
        let mut smooth = Vec::with_capacity(count);
        let mut next = 0;
        let mut last = Quat::IDENTITY;
        for i in 0..count {
            // the mean of the readings around, so that fast shakes don't turn into slow ones
            let time = start + i as f64 * step;
            let mut sum = [0.0; 4];
            while let Some((t, q)) = self.readings.get(next).filter(|r| r.0 < time + step * 0.5) {
                let q = near(*q * self.mount, last);
                if (t - time).abs() <= step * 0.5 {
                    sum = [sum[0] + q.w, sum[1] + q.x, sum[2] + q.y, sum[3] + q.z];
                }
                next += 1;
            }
            let mean = if sum.iter().map(|v| v * v).sum::<f64>() > 0.25 { Quat::new(sum[0], sum[1], sum[2], sum[3]) } else { self.carried(time) };
            // the same rotation has two signs: keep the one that continues
            last = near(mean, last);
            smooth.push(last);
        }
        let seconds = SHORTEST * (LONGEST / SHORTEST).powf(f64::from(strength) / STRENGTHS);
        let mut parts: [Vec<f64>; 4] = [|q: &Quat| q.w, |q: &Quat| q.x, |q: &Quat| q.y, |q: &Quat| q.z].map(|part| smooth.iter().map(part).collect());
        for part in &mut parts {
            low_pass(part, seconds / step);
        }
        for (i, q) in smooth.iter_mut().enumerate() {
            *q = Quat::new(parts[0][i], parts[1][i], parts[2][i], parts[3][i]);
        }
        let heading = headings(&smooth, seconds.max(0.5) / step);
        Path { strength, readings: self.readings.len(), start, step, smooth, heading }
    }
}

impl Path {
    fn at(&self, seconds: f64, steady: Steady) -> Quat {
        let last = self.smooth.len() - 1;
        let place = ((seconds - self.start) / self.step).clamp(0.0, last as f64);
        let (i, u) = (place as usize, place.fract());
        let next = (i + 1).min(last);
        if steady == Steady::Horizon {
            Quat::about(Vec3::Z, self.heading[i] + (self.heading[next] - self.heading[i]) * u)
        } else {
            self.smooth[i].slerp(self.smooth[next], u)
        }
    }
}

/// `q` with the sign that is nearer to `to`.
fn near(q: Quat, to: Quat) -> Quat {
    if q.dot(to) < 0.0 { Quat { w: -q.w, x: -q.x, y: -q.y, z: -q.z } } else { q }
}

/// Averages over about `steps` steps to both sides, by running forwards and backwards twice.
fn low_pass(values: &mut [f64], steps: f64) {
    let a = 1.0 - (-std::f64::consts::SQRT_2 / steps.max(1e-3)).exp();
    let (Some(&first), Some(&last)) = (values.first(), values.last()) else { return };
    for _ in 0..2 {
        let mut state = first;
        for v in values.iter_mut() {
            state += (*v - state) * a;
            *v = state;
        }
        state = last;
        for v in values.iter_mut().rev() {
            state += (*v - state) * a;
            *v = state;
        }
    }
}

/// Which way a camera looks, counter-clockwise from the world's Y; looking straight up or down, which
/// way it would after coming back to level.
fn heading(attitude: Quat) -> f64 {
    let forward = attitude.rotate(Vec3::Y);
    let up = attitude.rotate(Vec3::Z);
    let f = if forward.x.hypot(forward.y) > 0.1 { forward } else { up * -forward.z };
    (-f.x).atan2(f.y)
}

/// The heading of a level view that follows a smooth path.
///
/// The camera's own heading means nothing when it points straight up or down, and flips when it tips
/// over the top. So the view turns as the camera turns about the vertical, which has no such places,
/// and the slow drift this has is taken out by the camera's heading, as far as it is level. That
/// heading counts modulo half a turn: tipped over the top, the view stays where it looked.
fn headings(path: &[Quat], steps: f64) -> Vec<f64> {
    let mut turned = Vec::with_capacity(path.len());
    let mut angle = 0.0;
    for (i, q) in path.iter().enumerate() {
        if i > 0 {
            angle += (*q * path[i - 1].inverse()).turn().z;
        }
        turned.push(angle);
    }
    let level = |q: &Quat| {
        let f = q.rotate(Vec3::Y);
        f.x * f.x + f.y * f.y
    };
    let begin = path.iter().position(|q| level(q) > 0.1).unwrap_or(0);
    let mut held = path.get(begin).map_or(0.0, |q| heading(*q)) - turned.get(begin).copied().unwrap_or(0.0);
    let (mut sum, mut weights) = (Vec::with_capacity(path.len()), Vec::with_capacity(path.len()));
    for (q, turned) in path.iter().zip(&turned) {
        let weight = level(q).powi(2);
        let off = heading(*q) - turned - held;
        let off = off - (off / PI).round() * PI;
        held += off * weight * 0.2;
        let weight = weight + 1e-4;
        sum.push((held + off * (1.0 - (weight * 0.2).min(1.0))) * weight);
        weights.push(weight);
    }
    low_pass(&mut sum, steps);
    low_pass(&mut weights, steps);
    turned.iter().zip(sum.iter().zip(&weights)).map(|(turned, (sum, weight))| turned + sum / weight).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(pan: f64, tilt: f64, roll: f64) -> Quat {
        crate::View { pan, tilt, roll, ..Default::default() }.rotation()
    }

    /// A walk: pans slowly and shakes in every direction, a thousand readings a second.
    fn walk(seconds: f64) -> Attitude {
        let at = |t: f64| turn(20.0 * t + 3.0 * (t * 37.0).sin(), -20.0 + 5.0 * (t * 12.0).sin(), 25.0 * (t * 2.0).sin() + 2.0 * (t * 50.0).cos());
        Attitude::new((0..(seconds * 1000.0) as usize).map(|i| i as f64 / 1000.0).map(|t| (t, at(t))).collect())
    }

    /// What the view looks at in the world, with the camera's own attitude taken from the readings.
    fn world(a: &Attitude, t: f64, steady: Steady, strength: f64) -> Quat {
        a.at(t) * a.body_from_held(t, steady, strength)
    }

    fn largest_step(a: &Attitude, seconds: f64, steady: Steady) -> f64 {
        let frames: Vec<_> = (0..(seconds * 30.0) as usize).map(|i| world(a, i as f64 / 30.0, steady, 0.5)).collect();
        frames.windows(2).map(|w| w[0].angle_to(w[1]).to_degrees()).fold(0.0, f64::max)
    }

    #[test]
    fn horizon_is_level_and_locked_stays() {
        let a = walk(10.0);
        let locked = world(&a, 0.0, Steady::Locked, 0.5);
        assert!((heading(locked) - heading(a.at(0.0))).abs() < 1e-9);
        for i in 0..300 {
            let t = i as f64 / 30.0;
            let up = world(&a, t, Steady::Horizon, 0.5).rotate(Vec3::Z);
            assert!(up.z.acos().to_degrees() < 0.1, "tilted at {t}: {up:?}");
            assert!(world(&a, t, Steady::Locked, 0.5).angle_to(locked) < 1e-6);
            assert_eq!(a.body_from_held(t, Steady::Off, 0.5), Quat::IDENTITY);
        }
        assert_eq!(Attitude::default().body_from_held(1.0, Steady::Horizon, 0.5), Quat::IDENTITY);
    }

    #[test]
    fn smooth_takes_shakes_out_without_lag() {
        let a = walk(12.0);
        for i in 90..270 {
            let t = i as f64 / 30.0;
            for steady in [Steady::Smooth, Steady::Horizon] {
                let pan = -heading(world(&a, t, steady, 0.6)).to_degrees();
                let off = (pan - 20.0 * t + 180.0).rem_euclid(360.0) - 180.0;
                assert!(off.abs() < 2.5, "{steady:?} is {off} degrees off at {t}");
            }
        }
        // 20 degrees a second are 0.67 a frame
        assert!(largest_step(&a, 12.0, Steady::Off) > 3.0);
        assert!(largest_step(&a, 12.0, Steady::Horizon) < 0.9);
    }

    #[test]
    fn horizon_has_no_jump_over_the_top_or_at_the_zenith() {
        // tips over the top and back, and wobbles around straight up
        let over = Attitude::new(
            (0..8000)
                .map(|i| i as f64 / 1000.0)
                .map(|t| (t, turn(30.0, 0.0, 0.0) * Quat::about(Vec3::X, 170_f64.to_radians() * (t * 0.8).sin().powi(2))))
                .collect(),
        );
        assert!(largest_step(&over, 8.0, Steady::Horizon) < 0.5, "{}", largest_step(&over, 8.0, Steady::Horizon));
        let up = |t: f64| Quat::about(Vec3::X, (t * 9.0).sin() * 0.05) * Quat::about(Vec3::Y, (t * 7.0).cos() * 0.05) * turn(0.0, 90.0, 0.0);
        let zenith = Attitude::new((0..8000).map(|i| i as f64 / 1000.0).map(|t| (t, up(t))).collect());
        assert!(largest_step(&zenith, 8.0, Steady::Horizon) < 0.5, "{}", largest_step(&zenith, 8.0, Steady::Horizon));
        // upside down on a stick, it still follows the front lens
        let hung = Attitude::new((0..4000).map(|i| i as f64 / 1000.0).map(|t| (t, turn(t * 30.0, 5.0, 178.0 + (t * 8.0).sin() * 4.0))).collect());
        let off = -heading(world(&hung, 2.0, Steady::Horizon, 0.3)).to_degrees() - 60.0;
        assert!(off.abs() < 1.0, "{off}");
    }

    #[test]
    fn a_call_is_cheap_with_many_readings() {
        let a = walk(400.0);
        let begin = std::time::Instant::now();
        a.body_from_held(0.0, Steady::Horizon, 0.5);
        let first = begin.elapsed();
        let begin = std::time::Instant::now();
        let mut sum = 0.0;
        for i in 0..100_000 {
            sum += a.body_from_held(f64::from(i) * 0.004, Steady::Horizon, 0.5).w;
        }
        let each = begin.elapsed() / 100_000;
        println!("first call {first:?}, then {each:?} each ({sum:.1})");
        assert!(each.as_micros() < 20);
    }
}
