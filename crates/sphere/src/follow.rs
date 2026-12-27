//! Following a subject through a 360° recording.
//!
//! The tracker is a correlation filter (after Bolme's MOSSE and Danelljan's DCF): it learns what turns
//! the subject's surroundings into a single peak, and looks for that peak in the next picture. It
//! works on a flat patch laid against the sphere at the subject, so that neither the poles nor the
//! picture's left and right edges matter to it.

use std::f64::consts::{PI, TAU};

use crate::math::{Quat, Vec3};
use crate::view::View;

/// A small 2:1 equirect picture, brightness 0..=1, row by row.
#[derive(Clone, Debug)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<f32>,
}

impl Gray {
    /// The brightness at a direction, between the pixels.
    fn at(&self, d: Vec3) -> f32 {
        let [x, y] = crate::sample::equirect_at(d);
        let x = (x * self.width as f64 - 0.5).rem_euclid(self.width as f64);
        let y = (y * self.height as f64 - 0.5).clamp(0.0, self.height as f64 - 1.0);
        let (i, j) = (x as usize % self.width, y as usize);
        let (u, v) = (x.fract() as f32, y.fract() as f32);
        let (right, below) = ((i + 1) % self.width, (j + 1).min(self.height - 1));
        let p = |i: usize, j: usize| self.pixels[j * self.width + i];
        (p(i, j) * (1.0 - u) + p(right, j) * u) * (1.0 - v) + (p(i, below) * (1.0 - u) + p(right, below) * u) * v
    }

    fn whole(&self) -> bool {
        self.width >= 16 && self.height >= 8 && self.pixels.len() == self.width * self.height
    }
}

/// Pixels along a patch's side.
const SIDE: usize = 64;
const AREA: usize = SIDE * SIDE;
/// The patch is this much larger than the subject: how far it may move from picture to picture.
const ROOM: f64 = 2.2;
/// How much of each new picture goes into what the tracker knows.
const LEARN: f32 = 0.03;
/// Sizes looked for in each picture.
const SIZES: [f64; 3] = [1.0, 0.96, 1.04];
/// How clear a peak must be, and how much it must look like the subject, to be believed.
const CLEAR: f32 = 6.5;
const ALIKE: f32 = 0.45;
/// Pictures without the subject until it counts as lost: a lamp post may pass in front of it.
const PATIENCE: u32 = 8;

type Complex = [f32; 2];

fn times(a: Complex, b: Complex) -> Complex {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

/// Brightness, and its rises and falls in both directions.
const CHANNELS: usize = 5;
type Spectrum = [Vec<Complex>; CHANNELS];

/// Follows what was at one direction of the first picture.
#[derive(Debug)]
pub struct Tracker {
    /// The patch's axes: Y towards the subject, X to its right, Z above it.
    axes: Quat,
    /// From the middle of the patch to its edge, as a tangent; and what it was at first.
    reach: f64,
    first_reach: f64,
    /// The filter: per channel, and what divides them all.
    over: Spectrum,
    under: Vec<f32>,
    /// What the subject looks like.
    look: Vec<f32>,
    /// The last move, as an axis with its angle.
    speed: Vec3,
    unsure: u32,
    lost: bool,
    fourier: Fourier,
}

/// Where a patch found the subject, and how sure that is.
struct Found {
    axes: Quat,
    reach: f64,
    clear: f32,
    alike: f32,
}

impl Found {
    fn sure(&self) -> bool {
        self.clear > CLEAR && self.alike > ALIKE
    }
}

impl Tracker {
    /// Start on what is within `radius` (radians) of `at`, a direction in the pictures' axes.
    pub fn new(first: &Gray, at: Vec3, radius: f64) -> Tracker {
        let radius = if radius.is_finite() { radius.clamp(2.5_f64.to_radians(), 25_f64.to_radians()) } else { 0.1 };
        let reach = (radius * ROOM).tan();
        let mut tracker = Tracker {
            axes: level(at.normalized()),
            reach,
            first_reach: reach,
            over: Default::default(),
            under: vec![0.0; AREA],
            look: vec![0.0; AREA],
            speed: Vec3::default(),
            unsure: 0,
            lost: !first.whole() || at.length().is_nan() || at.length() < 1e-9,
            fourier: Fourier::new(),
        };
        if !tracker.lost {
            tracker.over = std::array::from_fn(|_| vec![[0.0; 2]; AREA]);
            tracker.learn(first, 1.0);
        }
        tracker
    }

    /// Where it is in the next picture; `None` once it is lost, and from then on.
    ///
    /// Where the subject is hidden for a moment, it answers with the last place that was sure.
    pub fn next(&mut self, picture: &Gray) -> Option<Vec3> {
        if self.lost || !picture.whole() {
            return None;
        }
        // where its last move would take it, then where it was, then all around
        let ahead = follow_to(self.axes, Quat::about(self.speed, self.speed.length()).rotate(self.axes.rotate(Vec3::Y)), 0.1);
        let mut found = self.find(picture, ahead);
        if !found.sure() {
            let step = (self.reach * 0.6).atan();
            let around = (0..8).map(|i| f64::from(i) * PI / 4.0).map(|a| self.axes.rotate(Vec3::new(a.cos() * step.sin(), step.cos(), a.sin() * step.sin())));
            for at in std::iter::once(self.axes.rotate(Vec3::Y)).chain(around) {
                let other = self.find(picture, follow_to(self.axes, at, 0.1));
                if other.clear * other.alike > found.clear * found.alike {
                    found = other;
                }
            }
        }
        if found.sure() {
            self.unsure = 0;
            let (from, to) = (self.axes.rotate(Vec3::Y), found.axes.rotate(Vec3::Y));
            self.speed = self.speed * 0.4 + Quat::between(from, to).turn() * 0.6;
            self.axes = found.axes;
            self.reach = found.reach.clamp(self.first_reach * 0.5, (self.first_reach * 2.0).min(1.7));
            self.learn(picture, LEARN);
        } else {
            self.unsure += 1;
            self.speed = Vec3::default();
            self.lost = self.unsure >= PATIENCE;
        }
        (!self.lost).then(|| self.axes.rotate(Vec3::Y))
    }

    fn learn(&mut self, picture: &Gray, rate: f32) {
        let patch = patch(picture, self.axes, self.reach);
        let spectrum = self.fourier.spectrum(&patch);
        for i in 0..AREA {
            let mut power = 0.0;
            for (over, x) in self.over.iter_mut().zip(&spectrum) {
                let new = times(self.fourier.wanted[i], [x[i][0], -x[i][1]]);
                over[i] = [over[i][0] + (new[0] - over[i][0]) * rate, over[i][1] + (new[1] - over[i][1]) * rate];
                power += x[i][0] * x[i][0] + x[i][1] * x[i][1];
            }
            self.under[i] += (power - self.under[i]) * rate;
        }
        for (look, new) in self.look.iter_mut().zip(core(&patch)) {
            *look += (new - *look) * rate;
        }
    }

    /// The subject around the middle of a patch, at the size that fits best.
    fn find(&self, picture: &Gray, axes: Quat) -> Found {
        let mean = self.under.iter().sum::<f32>() / AREA as f32;
        let mut best: Option<(f32, f32, [f64; 2], f64)> = None;
        for size in SIZES {
            let spectrum = self.fourier.spectrum(&patch(picture, axes, self.reach * size));
            let mut answer: Vec<Complex> = (0..AREA)
                .map(|i| {
                    let sum = self.over.iter().zip(&spectrum).map(|(o, z)| times(o[i], z[i])).fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
                    sum.map(|v| v / (self.under[i] + 0.02 * mean + 1e-6))
                })
                .collect();
            self.fourier.turn(&mut answer, true);
            let (top, clear, at) = top(&answer);
            // another size has to be clearly better
            let top = if size == 1.0 { top * 1.02 } else { top };
            if best.is_none_or(|b| top > b.0) {
                best = Some((top, clear, at, size));
            }
        }
        let (_, clear, [x, y], size) = best.unwrap_or_default();
        let step = self.reach * size / (SIDE as f64 / 2.0);
        let axes = follow_to(axes, axes.rotate(Vec3::new(x * step, 1.0, -y * step)), 0.1);
        // the size follows slowly, because one picture says little about it
        let reach = self.reach * (1.0 + (size - 1.0) * 0.4);
        let seen = core(&patch(picture, axes, reach));
        let alike = seen.iter().zip(&self.look).map(|(a, b)| a * b).sum::<f32>() / self.look.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        Found { axes, reach, clear, alike }
    }
}

/// The picture around a subject as if photographed with an ordinary lens.
fn patch(picture: &Gray, axes: Quat, reach: f64) -> Vec<f32> {
    let half = SIDE as f64 / 2.0;
    let step = reach / half;
    // several points where a pixel of the patch covers several of the picture
    let points = ((step / (TAU / picture.width as f64)).round() as usize).clamp(1, 4);
    let [right, forward, up] = [Vec3::X, Vec3::Y, Vec3::Z].map(|v| axes.rotate(v));
    let place = |i: usize, part: usize| (i as f64 + (part as f64 + 0.5) / points as f64 - half) * step;
    let pixel = |at: usize| {
        let mut sum = 0.0;
        for part in 0..points * points {
            let (x, y) = (place(at % SIDE, part % points), place(at / SIDE, part / points));
            sum += picture.at(forward + right * x + up * -y);
        }
        sum / (points * points) as f32
    };
    (0..AREA).map(pixel).collect()
}

/// The subject itself out of a patch: without its surroundings, its brightness and its contrast.
fn core(patch: &[f32]) -> Vec<f32> {
    let radius = SIDE as f32 / 2.0 / ROOM as f32;
    let weight = |i: usize| {
        let [x, y] = [i % SIDE, i / SIDE].map(|v| (v as f32 + 0.5 - SIDE as f32 / 2.0) / radius);
        (-(x * x + y * y)).exp()
    };
    let (sum, all) = patch.iter().enumerate().fold((0.0, 0.0), |(s, a), (i, v)| (s + v * weight(i), a + weight(i)));
    let mut out: Vec<f32> = patch.iter().enumerate().map(|(i, v)| (v - sum / all) * weight(i).sqrt()).collect();
    let length = out.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-3);
    out.iter_mut().for_each(|v| *v /= length);
    out
}

/// The highest point of an answer, how far it stands out from the rest, and where it is from the
/// middle, in pixels to the right and down.
fn top(answer: &[Complex]) -> (f32, f32, [f64; 2]) {
    let best = (0..AREA).max_by(|a, b| answer[*a][0].total_cmp(&answer[*b][0])).unwrap_or(0);
    let (x, y) = (best % SIDE, best / SIDE);
    let at = |x: usize, y: usize| answer[y % SIDE * SIDE + x % SIDE][0];
    let (mut n, mut sum, mut squares) = (0.0, 0.0, 0.0);
    for (i, value) in answer.iter().enumerate() {
        let off = |a: usize, b: usize| a.abs_diff(b).min(SIDE - a.abs_diff(b));
        if off(i % SIDE, x) > 5 || off(i / SIDE, y) > 5 {
            n += 1.0;
            sum += value[0];
            squares += value[0] * value[0];
        }
    }
    let mean: f32 = sum / n;
    let spread = (squares / n - mean * mean).max(1e-12).sqrt();
    let part = |low: f32, high: f32| {
        let bend = low - 2.0 * answer[best][0] + high;
        if bend < -1e-9 { f64::from((0.5 * (low - high) / bend).clamp(-0.5, 0.5)) } else { 0.0 }
    };
    let signed = |v: usize| if v >= SIDE / 2 { v as f64 - SIDE as f64 } else { v as f64 };
    let place = [signed(x) + part(at(x + SIDE - 1, y), at(x + 1, y)), signed(y) + part(at(x, y + SIDE - 1), at(x, y + 1))];
    (answer[best][0], (answer[best][0] - mean) / spread, place)
}

/// Fourier transforms of patches.
#[derive(Debug)]
struct Fourier {
    turns: Vec<Complex>,
    /// Fades a patch out towards its edges, which would show as lines otherwise.
    fade: Vec<f32>,
    /// The transform of the answer that is wanted: a peak in the middle.
    wanted: Vec<Complex>,
}

impl Fourier {
    fn new() -> Self {
        let turns = (0..SIDE / 2).map(|i| (-(TAU as f32) * i as f32 / SIDE as f32).sin_cos()).map(|(s, c)| [c, s]).collect();
        let bell = |i: usize| 0.5 - 0.5 * (TAU as f32 * (i as f32 + 0.5) / SIDE as f32).cos();
        let fade = (0..AREA).map(|i| bell(i % SIDE) * bell(i / SIDE)).collect();
        let mut fourier = Self { turns, fade, wanted: Vec::new() };
        let off = |v: usize| v.min(SIDE - v) as f32;
        let mut wanted: Vec<Complex> = (0..AREA).map(|i| [(-(off(i % SIDE).powi(2) + off(i / SIDE).powi(2)) / 8.0).exp(), 0.0]).collect();
        fourier.turn(&mut wanted, false);
        fourier.wanted = wanted;
        fourier
    }

    fn spectrum(&self, patch: &[f32]) -> Spectrum {
        let mean = patch.iter().sum::<f32>() / AREA as f32;
        let spread = (patch.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / AREA as f32).sqrt().max(0.01);
        let at = |x: usize, y: usize| patch[y.min(SIDE - 1) * SIDE + x.min(SIDE - 1)];
        let mut out: Spectrum = std::array::from_fn(|_| Vec::with_capacity(AREA));
        for i in 0..AREA {
            let (x, y, fade) = (i % SIDE, i / SIDE, self.fade[i] / spread);
            let across = at(x + 1, y) - at(x.saturating_sub(1), y);
            let down = at(x, y + 1) - at(x, y.saturating_sub(1));
            let values = [(patch[i] - mean) * 0.7, across.max(0.0), (-across).max(0.0), down.max(0.0), (-down).max(0.0)];
            for (channel, value) in out.iter_mut().zip(values) {
                channel.push([value * fade, 0.0]);
            }
        }
        for channel in &mut out {
            self.turn(channel, false);
        }
        out
    }

    /// The transform of a patch in place, or back.
    fn turn(&self, values: &mut [Complex], back: bool) {
        for _ in 0..2 {
            for row in values.as_chunks_mut::<SIDE>().0 {
                self.line(row, back);
            }
            for i in 0..SIDE {
                for j in 0..i {
                    values.swap(i * SIDE + j, j * SIDE + i);
                }
            }
        }
        if back {
            values.iter_mut().for_each(|v| *v = v.map(|p| p / AREA as f32));
        }
    }

    fn line(&self, values: &mut [Complex], back: bool) {
        for i in 0..SIDE {
            let j = i.reverse_bits() >> (usize::BITS - SIDE.trailing_zeros());
            if i < j {
                values.swap(i, j);
            }
        }
        let mut half = 1;
        while half < SIDE {
            for block in values.chunks_exact_mut(half * 2) {
                let (low, high) = block.split_at_mut(half);
                for (i, (a, b)) in low.iter_mut().zip(high).enumerate() {
                    let [c, s] = self.turns[i * (SIDE / 2 / half)];
                    let t = times(*b, [c, if back { -s } else { s }]);
                    (*a, *b) = ([a[0] + t[0], a[1] + t[1]], [a[0] - t[0], a[1] - t[1]]);
                }
            }
            half *= 2;
        }
    }
}

/// The axes that look at a direction with the horizon level.
fn level(at: Vec3) -> Quat {
    View { pan: at.x.atan2(at.y).to_degrees(), tilt: at.z.clamp(-1.0, 1.0).asin().to_degrees(), roll: 0.0, ..View::default() }.rotation()
}

/// Turns axes to look at `to` by the shortest way, and then levels them by up to `most` radians. Near
/// the poles level means nothing, so there they stay as they came.
fn follow_to(axes: Quat, to: Vec3, most: f64) -> Quat {
    let to = to.normalized();
    let turned = Quat::between(axes.rotate(Vec3::Y), to) * axes;
    let rest = level(to).inverse() * turned;
    let roll = 2.0 * rest.y.atan2(rest.w);
    let roll = roll - (roll / TAU).round() * TAU;
    let flat = ((to.x.hypot(to.y) - 0.17) / 0.33).clamp(0.0, 1.0);
    turned * Quat::about(Vec3::Y, -(roll * flat).clamp(-most, most))
}

/// Seconds to each side that a followed path is smoothed over.
const CALM: f64 = 0.4;
/// How fast the picture may turn upright again after a subject went overhead, in radians a second.
const UPRIGHT: f64 = 1.2;
/// Keyframes are not put closer than this.
const CLOSEST: f64 = 0.3;

/// Views that keep a followed path in the middle of the frame: few enough to edit by hand, smooth, and
/// close enough that the subject stays in the middle half. `path` is seconds and directions, `from`
/// gives the zoom, the curve and the roll.
///
/// Between two of them the view goes as [`View::towards`] does. The frame is taken to be 9:16.
pub fn views(path: &[(f64, Vec3)], from: &View) -> Vec<(f64, View)> {
    let path: Vec<_> = path.iter().filter(|(t, d)| t.is_finite() && d.length() > 1e-9 && d.length().is_finite()).map(|(t, d)| (*t, d.normalized())).collect();
    let Some(&(start, _)) = path.first() else { return Vec::new() };
    let calm = calmed(&path);
    let mut axes = level(calm[0]);
    let mut last = View { pan: axes.rotate(Vec3::Y).x.atan2(axes.rotate(Vec3::Y).y).to_degrees(), ..*from };
    let mut before = start;
    let mut dense = Vec::with_capacity(path.len());
    for ((t, _), at) in path.iter().zip(&calm) {
        axes = follow_to(axes, *at, UPRIGHT * (t - before).max(0.0));
        before = *t;
        last = last.turned_to(axes * Quat::about(Vec3::Y, from.roll.to_radians()));
        dense.push(last);
    }
    // how far from the middle, where 1 is the edge of what is allowed
    let off = |view: &View, i: usize| {
        let far = |d: Vec3| view.point(view.rotation().inverse().rotate(d), 9.0, 16.0).map_or(f64::MAX, |[x, y]| (x / 2.25).abs().max((y / 4.0).abs()));
        (far(calm[i]) / 0.5).max(far(path[i].1) / 0.9)
    };
    // a subject that hardly moves needs a single view
    let middle = &dense[dense.len() / 2];
    if (0..path.len()).all(|i| off(middle, i) < 0.6) {
        return vec![(start, *middle)];
    }
    let mut keys = vec![0, path.len() - 1];
    let mut open = vec![(0, path.len() - 1)];
    while let Some((a, b)) = open.pop() {
        let (begin, length) = (path[a].0, path[b].0 - path[a].0);
        let worst = (a + 1..b)
            .filter(|i| path[*i].0 - begin >= CLOSEST && path[b].0 - path[*i].0 >= CLOSEST)
            .map(|i| (i, off(&dense[a].towards(&dense[b], (path[i].0 - begin) / length), i)))
            .fold((0, 1.0), |worst, one| if one.1 > worst.1 { one } else { worst });
        if worst.1 > 1.0 {
            keys.push(worst.0);
            open.extend([(a, worst.0), (worst.0, b)]);
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys.into_iter().map(|i| (path[i].0, dense[i])).collect()
}

/// A path without its small shakes: at each time the line that fits what is around it best, so that it
/// lags neither on the way nor at the ends.
fn calmed(path: &[(f64, Vec3)]) -> Vec<Vec3> {
    let mut begin = 0;
    path.iter()
        .map(|(time, at)| {
            while path[begin].0 < time - 2.5 * CALM {
                begin += 1;
            }
            let (mut n, mut t, mut tt) = (0.0, 0.0, 0.0);
            let (mut sum, mut moved) = (Vec3::default(), Vec3::default());
            for (other, d) in path[begin..].iter().take_while(|(other, _)| *other <= time + 2.5 * CALM) {
                let s = (other - time) / CALM;
                let w = (-0.5 * s * s).exp();
                n += w;
                t += w * s;
                tt += w * s * s;
                sum = sum + *d * w;
                moved = moved + *d * (w * s);
            }
            let bend = n * tt - t * t;
            let fit = if bend > 1e-6 * n * n { sum * (tt / bend) - moved * (t / bend) } else { sum };
            if fit.length() > 0.2 * n.min(1.0) { fit.normalized() } else { *at }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::noise;

    const WIDTH: usize = 960;

    fn direction(pan: f64, tilt: f64) -> Vec3 {
        View { pan, tilt, roll: 0.0, ..View::default() }.rotation().rotate(Vec3::Y)
    }

    fn background() -> Gray {
        let pixel = |i: usize| {
            let (lon, lat) = (((i % WIDTH) as f64 + 0.5) / WIDTH as f64 * TAU - PI, PI * 0.5 - ((i / WIDTH) as f64 + 0.5) / WIDTH as f64 * TAU);
            let d = Vec3::new(lon.sin() * lat.cos(), lon.cos() * lat.cos(), lat.sin());
            (0.2 + 0.4 * noise(d * 6.0) + 0.2 * noise(d * 19.0)) as f32
        };
        Gray { width: WIDTH, height: WIDTH / 2, pixels: (0..WIDTH * WIDTH / 2).map(pixel).collect() }
    }

    /// The background with a person-like blob, 7 degrees high to each side, that has its own pattern.
    fn with_blob(background: &Gray, at: Vec3, size: f64) -> Gray {
        let mut out = background.clone();
        let axes = level(at).inverse();
        for (i, p) in out.pixels.iter_mut().enumerate() {
            let lat = PI * 0.5 - ((i / WIDTH) as f64 + 0.5) / WIDTH as f64 * TAU;
            if (lat - at.z.asin()).abs() > 0.2 * size {
                continue;
            }
            let lon = ((i % WIDTH) as f64 + 0.5) / WIDTH as f64 * TAU - PI;
            let d = axes.rotate(Vec3::new(lon.sin() * lat.cos(), lon.cos() * lat.cos(), lat.sin()));
            let (x, z) = (d.x / 0.07 / size, d.z / 0.12 / size);
            if d.y > 0.0 && x * x + z * z < 1.0 {
                *p = (0.1 + 0.8 * noise(Vec3::new(x * 1.7 + 40.0, z * 2.6, 7.0))) as f32;
            }
        }
        out
    }

    /// The share of frames with the subject in the middle half of a 9:16 frame.
    fn kept(keys: &[(f64, View)], truth: &[(f64, Vec3)]) -> f64 {
        let inside = |(t, d): &&(f64, Vec3)| {
            let next = keys.partition_point(|k| k.0 <= *t).clamp(1, keys.len().max(2) - 1);
            let view = match (keys.get(next - 1), keys.get(next)) {
                (Some(a), Some(b)) => a.1.towards(&b.1, (t - a.0) / (b.0 - a.0)),
                _ => keys[0].1,
            };
            view.point(view.rotation().inverse().rotate(*d), 9.0, 16.0).is_some_and(|[x, y]| x.abs() <= 2.25 && y.abs() <= 4.0)
        };
        truth.iter().filter(inside).count() as f64 / truth.len() as f64
    }

    /// Follows a blob along a path; the largest miss in degrees and what was found.
    fn follow(path: &[(f64, Vec3)], size: impl Fn(f64) -> f64) -> (f64, Vec<(f64, Vec3)>, Tracker, Gray) {
        let background = background();
        let mut tracker = Tracker::new(&with_blob(&background, path[0].1, size(path[0].0)), path[0].1, 0.11);
        let mut found = vec![path[0]];
        let mut miss = 0.0_f64;
        let mut time = std::time::Duration::ZERO;
        for (t, at) in &path[1..] {
            let picture = with_blob(&background, *at, size(*t));
            let begin = std::time::Instant::now();
            let got = tracker.next(&picture).unwrap_or_else(|| panic!("lost at {t}"));
            time += begin.elapsed();
            miss = miss.max(Quat::between(got, *at).turn().length().to_degrees());
            found.push((*t, got));
        }
        println!("{} pictures, {:?} each, at most {miss:.2} degrees off", path.len(), time / path.len() as u32);
        (miss, found, tracker, background)
    }

    #[test]
    fn a_walk_across_the_back_stays_in_the_middle_and_its_end_is_noticed() {
        // half a turn around the camera, now faster and now slower, coming nearer
        let path: Vec<_> =
            (0..300).map(|i| f64::from(i) / 25.0).map(|t| (t, direction(100.0 + 16.0 * t + 14.0 * (t * 0.9).sin(), -8.0 + 7.0 * (t * 1.3).sin()))).collect();
        let (miss, found, mut tracker, background) = follow(&path, |t| 1.0 + t * 0.03);
        assert!(miss < 2.5, "{miss}");
        for from in [View::default(), View { fov: 90.0, curve: 0.0, ..View::default() }] {
            let keys = views(&found, &from);
            let share = kept(&keys, &path);
            println!("{} keyframes for 12 seconds keep it in the middle half for {:.1} %", keys.len(), share * 100.0);
            assert!(share >= 0.95 && keys.len() <= 13);
            assert!(keys.windows(2).all(|k| (k[0].1.pan - k[1].1.pan).abs() < 180.0 && k[1].1.roll.abs() < 1.0));
            assert_eq!(keys[0].1.fov, from.fov);
        }
        // gone: noticed within a second, for good
        let until = (0..25).position(|_| tracker.next(&background).is_none());
        println!("noticed after {until:?} pictures");
        assert!(until.is_some());
        assert_eq!(tracker.next(&with_blob(&background, path[299].1, 1.36)), None);
    }

    #[test]
    fn a_subject_may_pass_overhead() {
        let path: Vec<_> = (0..200)
            .map(|i| f64::from(i) / 25.0)
            .map(|t| (t, (Quat::about(Vec3::Z, 0.5) * Quat::about(Vec3::X, 0.3 + t * 0.32)).rotate(Vec3::new(0.03, 1.0, 0.0)).normalized()))
            .collect();
        let keys = views(&path, &View::default());
        assert!(kept(&keys, &path) >= 0.95 && keys.len() <= 9, "{} keys, {}", keys.len(), kept(&keys, &path));
        // the blob is drawn upright, so it turns quickly at the very top: stay beside it
        let beside: Vec<_> = (0..150).map(|i| f64::from(i) / 25.0).map(|t| (t, direction(170.0 + 8.0 * t, 40.0 + 25.0 * (t * 0.5).sin()))).collect();
        assert!(follow(&beside, |_| 1.0).0 < 2.5);
    }

    #[test]
    fn little_to_follow_is_no_trouble() {
        let from = View { roll: 20.0, ..View::default() };
        assert!(views(&[], &from).is_empty());
        assert!(views(&[(0.0, Vec3::default())], &from).is_empty());
        let still: Vec<_> = (0..100).map(|i| (f64::from(i) * 0.04, direction(30.0 + 0.3 * f64::from(i % 3), 5.0))).collect();
        let keys = views(&still, &from);
        assert!(keys.len() == 1 && (keys[0].1.pan - 30.3).abs() < 0.5 && (keys[0].1.roll - 20.0).abs() < 1e-6, "{keys:?}");
        let empty = Gray { width: 0, height: 0, pixels: Vec::new() };
        assert_eq!(Tracker::new(&empty, Vec3::Y, 0.1).next(&empty), None);
        let plain = Gray { width: 64, height: 32, pixels: vec![0.5; 2048] };
        let mut tracker = Tracker::new(&plain, Vec3::Z, 0.1);
        assert!((0..20).any(|_| tracker.next(&plain).is_none()));
    }
}
