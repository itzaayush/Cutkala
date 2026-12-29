//! What hides the seam between the two lenses, measured once per clip.
//!
//! The ring that both lenses see is unrolled into two strips, one for each lens, where a row is a
//! small circle around the lenses' axis. In them a turn between the lenses is a wave once around the
//! ring, a near object a bump, and an uneven edge a slope. What is measured follows OpenOSV
//! (<https://github.com/Kemerd/OpenOSV>, Apache-2.0); how, and every weight, is our own.

use std::f64::consts::TAU;

use crate::math::{Quat, Vec3};
use crate::sample::{DARKEST, EDGE};
use crate::{BACK, FRONT, Lens, Rig};

/// Directions around the lenses' axis that have their own seam values.
pub const COLUMNS: usize = 512;

/// The join in one direction around the axis (+Y of the body): column `i` stands for the angle
/// `atan2(z, x) = (i + 0.5) / COLUMNS * 2π`, and values between columns are mixed, around the end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// How much farther from its axis than its calibration says each lens shows what is there, in
    /// radians: things near the camera are above 0.
    pub shift: f32,
    /// Where the join runs, in radians towards the front lens from the middle.
    pub seam: f32,
    /// What evens out each lens at the join, for linear red, green and blue: back, front.
    pub gain: [[f32; 3]; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stitch {
    /// Whether it was measured on the clip, or is only the starting point.
    pub measured: bool,
    /// Turns that correct each lens's calibration, in lens axes, after `Lens::from_body`.
    pub align: [Quat; 2],
    /// Brightness lost towards each lens's edge: at `t = θ / max_theta` the picture is divided by
    /// `1 + a t² + b t⁴ + c t⁶`, for linear red, green and blue alike.
    pub falloff: [[f32; 3]; 2],
    /// Which of [`crate::axes::turns`] the picture says the gyro's axes need, where it was asked.
    pub axes: Option<u8>,
    pub columns: Vec<Column>,
}

/// The two lenses' pictures of one moment, in linear light, `side` pixels square, row by row.
#[derive(Clone, Debug)]
pub struct LensPair {
    pub side: usize,
    pub back: Vec<[f32; 3]>,
    pub front: Vec<[f32; 3]>,
}

const PLAIN: Column = Column { shift: 0.0, seam: 0.0, gain: [[1.0; 3]; 2] };

impl Default for Stitch {
    fn default() -> Self {
        Self { measured: false, align: [Quat::IDENTITY; 2], falloff: [[0.0; 3]; 2], axes: None, columns: vec![PLAIN; COLUMNS] }
    }
}

impl Stitch {
    /// The join at an angle around the axis, `atan2(z, x)` of a body direction.
    pub fn at(&self, angle: f64) -> Column {
        let count = self.columns.len();
        if count == 0 {
            return PLAIN;
        }
        let place = (angle / TAU).rem_euclid(1.0) * count as f64 + count as f64 - 0.5;
        let u = place.fract() as f32;
        let (a, b) = (&self.columns[place as usize % count], &self.columns[(place as usize + 1) % count]);
        let mix = |a: f32, b: f32| a + (b - a) * u;
        Column {
            shift: mix(a.shift, b.shift),
            seam: mix(a.seam, b.seam),
            gain: std::array::from_fn(|l| std::array::from_fn(|c| mix(a.gain[l][c], b.gain[l][c]))),
        }
    }
}

/// Columns of the strips for each of [`COLUMNS`].
const FINE: usize = 4;
const WIDE: usize = COLUMNS * FINE;
/// The height of a strip's row.
const ROW: f64 = 0.1 * std::f64::consts::PI / 180.0;
/// Rows between the two lenses' pictures of one thing: twice the shift. The least and the most looked
/// for, 1 degree beyond the calibration and 3 for something 25 cm away.
const LEAST: i32 = -20;
const MOST: i32 = 60;
/// More moments than this add time and nothing to see.
const MOMENTS: usize = 12;
/// The largest turn between the lenses that is believed.
const MOST_TURN: f64 = 2.5 * std::f64::consts::PI / 180.0;

/// Measure what hides the seam on a few moments spread over the clip. One answer for the whole
/// clip, so that the seam never moves. Falls back to [`Stitch::default`] where there is too little to
/// go by.
pub fn measure(rig: &Rig, moments: &[LensPair]) -> Stitch {
    let mut stitch = Stitch::default();
    let whole = |m: &&LensPair| m.side >= 64 && m.back.len() == m.side * m.side && m.front.len() == m.back.len();
    let pictures: Vec<_> = moments.iter().filter(whole).take(MOMENTS).collect();
    let shared = rig.lenses.iter().map(|l| l.max_theta).fold(f64::MAX, f64::min) - TAU / 4.0;
    let half = (shared / ROW).min(75.0) as usize;
    // with little seen by both there is no room to compare them
    if pictures.is_empty() || half < 25 {
        return stitch;
    }
    let unroll = |stitch: &Stitch| {
        let maps = [BACK, FRONT].map(|i| ring_map(&rig.lenses[i], stitch.align[i], half));
        in_parallel(&pictures, |p| Strips::new(p, &maps, &stitch.falloff, half))
    };
    let mut shift = vec![0.0; COLUMNS];
    let raw = unroll(&stitch);
    correct_falloff(rig, &mut stitch, &raw, &shift);
    let mut strips = unroll(&stitch);
    let before = mismatch(&strips, &shift);
    // the second time finds what the first one's larger turn hid
    for _ in 0..2 {
        let Some(turn) = turn_between(&strips) else { break };
        let align = turned(rig, &stitch, turn);
        let believed = align.iter().all(|q| q.angle_to(Quat::IDENTITY) < MOST_TURN * 0.5);
        stitch.align = if believed { align } else { [Quat::IDENTITY; 2] };
        strips = unroll(&stitch);
        if !believed {
            break;
        }
    }
    shift = shifts(&strips);
    if mismatch(&strips, &shift) > before {
        stitch.align = [Quat::IDENTITY; 2];
        shift = vec![0.0; COLUMNS];
        strips = unroll(&stitch);
    }
    correct_falloff(rig, &mut stitch, &strips, &shift);
    strips = unroll(&stitch);
    let gains = gains(&strips, &shift);
    let seam = seams(&strips, &shift, &gains);
    for (i, column) in stitch.columns.iter_mut().enumerate() {
        let gain = gains[i].map(|g| g * 0.5);
        *column = Column {
            shift: (f64::from(shift[i]) * ROW * 0.5) as f32,
            seam: (f64::from(seam[i]) * ROW) as f32,
            gain: [gain.map(|g| (-g).exp()), gain.map(f32::exp)],
        };
    }
    stitch.measured = true;
    stitch
}

fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|scope| {
        let work = &work;
        let threads: Vec<_> = items.iter().map(|item| scope.spawn(move || work(item))).collect();
        threads.into_iter().map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// Where a lens shows each cell of the strips: the point in its picture, and its angle as a share of
/// the usable one. Column by column.
fn ring_map(lens: &Lens, align: Quat, half: usize) -> Vec<[f32; 3]> {
    let turn = align * lens.from_body;
    let mut map = Vec::with_capacity(WIDE * (2 * half + 1));
    for column in 0..WIDE {
        let (sin, cos) = ((column as f64 + 0.5) / WIDE as f64 * TAU).sin_cos();
        for row in 0..=2 * half {
            let (up, flat) = ((row as f64 - half as f64) * ROW).sin_cos();
            let p = turn.rotate(Vec3::new(flat * cos, up, flat * sin));
            let across = p.x.hypot(p.y);
            let theta = across.atan2(p.z);
            let r = lens.radius(theta) / across.max(1e-9);
            let [x, y] = lens.place(r * p.x, r * p.y);
            map.push([x, y, theta / lens.max_theta].map(|v| v as f32));
        }
    }
    map
}

/// One moment's strips, back and front.
struct Strips {
    half: usize,
    color: [Vec<[f32; 3]>; 2],
    /// Brightness as a logarithm, so that a gain is only an offset.
    light: [Vec<f32>; 2],
    /// Added before taking a logarithm: dark noise shouldn't count.
    floor: f32,
    /// Above this the sensor may be full.
    full: f32,
}

fn luma(c: [f32; 3]) -> f32 {
    0.25 * c[0] + 0.6 * c[1] + 0.15 * c[2]
}

impl Strips {
    fn new(pair: &LensPair, maps: &[Vec<[f32; 3]>; 2], falloff: &[[f32; 3]; 2], half: usize) -> Strips {
        let read = |picture: &[[f32; 3]], map: &[[f32; 3]], [a, b, c]: [f32; 3]| -> Vec<[f32; 3]> {
            let last = pair.side as f32 - 1.001;
            let cell = |m: &[f32; 3]| {
                let place = |v: f32| (v * pair.side as f32 - 0.5).clamp(0.0, last);
                let (x, y) = (place(m[0]), place(m[1]));
                let (i, j, u, v) = (x as usize, y as usize, x.fract(), y.fract());
                let at = j * pair.side + i;
                let four = [picture[at], picture[at + 1], picture[at + pair.side], picture[at + pair.side + 1]];
                let t2 = m[2] * m[2];
                let lost = (1.0 + t2 * (a + t2 * (b + t2 * c))).max(DARKEST as f32);
                std::array::from_fn(|k| {
                    let (top, low) = (four[0][k] + (four[1][k] - four[0][k]) * u, four[2][k] + (four[3][k] - four[2][k]) * u);
                    let value = (top + (low - top) * v) / lost;
                    if value.is_finite() { value.max(0.0) } else { 0.0 }
                })
            };
            map.iter().map(cell).collect()
        };
        let color = [read(&pair.back, &maps[BACK], falloff[BACK]), read(&pair.front, &maps[FRONT], falloff[FRONT])];
        let all = || color.iter().flatten().map(|c| luma(*c));
        let mean = all().map(f64::from).sum::<f64>() / (2 * color[0].len()) as f64;
        let floor = (mean * 0.02) as f32 + 1e-6;
        let full = color.iter().flatten().flatten().copied().fold(0.0, f32::max) * 0.95;
        let light = [BACK, FRONT].map(|i| color[i].iter().map(|c| (luma(*c) + floor).ln()).collect());
        Strips { half, color, light, floor, full }
    }

    fn rows(&self) -> usize {
        2 * self.half + 1
    }

    /// What both lenses show `row` rows towards the front of the middle, for things `apart` rows apart.
    fn both(&self, column: usize, row: i32, apart: f32) -> [f32; 2] {
        [BACK, FRONT].map(|i| {
            let (at, u) = self.place(column, row, apart, i);
            self.light[i][at] + (self.light[i][at + 1] - self.light[i][at]) * u
        })
    }

    fn colors(&self, column: usize, row: i32, apart: f32) -> [[f32; 3]; 2] {
        [BACK, FRONT].map(|i| {
            let (at, u) = self.place(column, row, apart, i);
            let (a, b) = (self.color[i][at], self.color[i][at + 1]);
            std::array::from_fn(|c| a[c] + (b[c] - a[c]) * u)
        })
    }

    /// The cell before a place between two rows, and how far it is to the next.
    fn place(&self, column: usize, row: i32, apart: f32, lens: usize) -> (usize, f32) {
        let own = if lens == BACK { apart * 0.5 } else { -apart * 0.5 };
        let place = ((row + self.half as i32) as f32 + own).clamp(0.0, 2.0 * self.half as f32 - 0.001);
        (column * self.rows() + place as usize, place.fract())
    }
}

fn median(values: &mut [f32]) -> Option<f32> {
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f32::total_cmp).1)
}

/// How differently the lenses show the same, leaving out plain differences in brightness.
fn mismatch(strips: &[Strips], shift: &[f32]) -> f64 {
    const ROWS: i32 = 12;
    let mut sum = 0.0;
    for s in strips {
        for column in 0..WIDE {
            let off = (-ROWS..=ROWS).map(|row| s.both(column, row, shift[column / FINE])).map(|[b, f]| b - f);
            let mean = off.clone().sum::<f32>() / (2 * ROWS + 1) as f32;
            sum += off.map(|v| f64::from((v - mean).abs())).sum::<f64>();
        }
    }
    sum
}

/// Finds how the brightness falls towards the edge from the slope between the lenses: one gets darker
/// where the other gets brighter. The strips already have the stitch's falloff taken out.
///
/// Only the slope at the edge can be seen, not the whole curve. It becomes a `t⁶` curve, which hardly
/// touches what lies further in.
fn correct_falloff(rig: &Rig, stitch: &mut Stitch, strips: &[Strips], shift: &[f32]) {
    const GROUP: usize = 16;
    const ROWS: i32 = 30;
    let mut slopes = Vec::new();
    for s in strips {
        let rows = ROWS.min(s.half as i32 - 5);
        for group in 0..WIDE / GROUP {
            let (mut up, mut square) = (0.0, 0.0);
            for row in -rows..=rows {
                let off: f32 = (0..GROUP).map(|i| group * GROUP + i).map(|c| s.both(c, row, shift[c / FINE])).map(|[b, f]| b - f).sum();
                up += off / GROUP as f32 * row as f32;
                square += (row * row) as f32;
            }
            slopes.push(up / square);
        }
    }
    let Some(slope) = median(&mut slopes) else { return };
    // each lens has half of it
    let slope = f64::from(slope) / ROW * 0.5;
    for (lens, falloff) in rig.lenses.iter().zip(&mut stitch.falloff) {
        let t = TAU / 4.0 / lens.max_theta;
        let c = f64::from(falloff[2]);
        let q = slope * lens.max_theta + 6.0 * c * t.powi(5) / (1.0 + c * t.powi(6));
        falloff[2] = (q / (6.0 * t.powi(5) - q * t.powi(6))).clamp(-0.7, 0.05) as f32;
    }
}

/// How well a patch of the back strip matches the front one `along` columns on and `apart` rows away:
/// 1 is the same but for brightness and contrast.
fn likeness(s: &Strips, middle: usize, along: i32, apart: i32, every: usize) -> f32 {
    const ACROSS: usize = 32;
    let rows = s.rows();
    let window = s.half - 30.min(s.half - 12);
    // an odd distance puts the extra row on the back lens
    let (own, other) = (apart - apart.div_euclid(2), apart.div_euclid(2));
    let top = |by: i32| ((s.half - window) as i32 + by).clamp(0, (rows - 2 * window - 1) as i32) as usize;
    let (top_b, top_f) = (top(own), top(-other));
    let (mut n, mut b, mut f, mut bb, mut ff, mut bf) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for c in (0..2 * ACROSS).step_by(every) {
        let cb = (middle + WIDE + c - ACROSS) % WIDE;
        let cf = (cb as i32 + along).rem_euclid(WIDE as i32) as usize;
        let back = &s.light[BACK][cb * rows + top_b..][..2 * window + 1];
        let front = &s.light[FRONT][cf * rows + top_f..][..2 * window + 1];
        for (x, y) in back.iter().step_by(every).zip(front.iter().step_by(every)) {
            n += 1.0;
            b += x;
            f += y;
            bb += x * x;
            ff += y * y;
            bf += x * y;
        }
    }
    let (vb, vf) = (bb / n - b / n * (b / n), ff / n - f / n * (f / n));
    // under about 2 % of contrast it would match noise
    if vb.min(vf) < 4e-4 { 0.0 } else { (bf / n - b / n * (f / n)) / (vb * vf).sqrt() }
}

/// The top of a parabola through three points, as an offset from the middle one.
fn peak(left: f32, middle: f32, right: f32) -> f32 {
    let bend = left - 2.0 * middle + right;
    if bend.abs() < 1e-9 { 0.0 } else { (0.5 * (left - right) / bend).clamp(-0.5, 0.5) }
}

/// How far the lenses' pictures of one patch are from each other, in rows and in columns; only what
/// the patch has enough detail for.
fn patch(s: &Strips, middle: usize) -> [Option<f32>; 2] {
    let best = |places: &mut dyn Iterator<Item = (i32, i32)>, every| {
        places.map(|(along, apart)| (likeness(s, middle, along, apart, every), along, apart)).fold((0.0, 0, 0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (_, along, apart) = best(&mut (-12..=12).step_by(2).flat_map(|a| (LEAST - 10..=MOST).step_by(2).map(move |d| (a, d))), 2);
    let (like, along, apart) = best(&mut (0..25).map(|i| (along + i % 5 - 2, apart + i / 5 - 2)), 1);
    if like < 0.7 {
        return [None; 2];
    }
    let near = |a: i32, d: i32| likeness(s, middle, along + a, apart + d, 1);
    let clear = |low: f32, high: f32| like - low.max(high) > 0.02;
    [
        clear(near(0, -4), near(0, 4)).then(|| apart as f32 + peak(near(0, -1), like, near(0, 1))),
        clear(near(-4, 0), near(4, 0)).then(|| along as f32 + peak(near(-1, 0), like, near(1, 0))),
    ]
}

/// The turn from the back lens's idea of the body's axes to the front lens's.
///
/// About the lenses' axis it shows as the same step along the ring everywhere. About the other two it
/// is a wave once around it, on top of which near things only ever add; so the wave is laid along
/// the lower side of what was measured.
fn turn_between(strips: &[Strips]) -> Option<Vec3> {
    const PATCHES: usize = 64;
    let found = in_parallel(strips, |s| (0..PATCHES).map(|i| patch(s, i * WIDE / PATCHES)).collect::<Vec<_>>());
    // things that move are elsewhere at most moments
    let over_time = |i: usize, which: usize| median(&mut found.iter().filter_map(|f| f[i][which]).collect::<Vec<_>>());
    let apart: Vec<_> = (0..PATCHES).filter_map(|i| Some(((i as f64 / PATCHES as f64 * TAU).sin_cos(), f64::from(over_time(i, 0)?) * ROW))).collect();
    let mut along: Vec<_> = (0..PATCHES).filter_map(|i| over_time(i, 1)).collect();
    if apart.len() < 10 {
        return None;
    }
    let about_axis = if along.len() < 6 { 0.0 } else { -f64::from(median(&mut along)?) * TAU / WIDE as f64 };
    // apart = level + x sin - z cos
    let mut fit = [0.0; 3];
    for round in 0..40 {
        let scale = 1_f64.to_radians() * 0.88_f64.powi(round).max(0.05);
        let mut sums = [[0.5, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], [0.0, 0.0, 0.5, 0.0]];
        for ((sin, cos), value) in &apart {
            let row = [1.0, *sin, -cos];
            let off = value - row.iter().zip(&fit).map(|(a, b)| a * b).sum::<f64>();
            // the ground is a wave of its own: what is above the camera is more likely far away
            let weight = (1.0 + 0.7 * sin) / (1.0 + (off / if off > 0.0 { scale } else { scale * 3.0 }).powi(2));
            for i in 0..3 {
                for j in 0..3 {
                    sums[i][j] += weight * row[i] * row[j];
                }
                sums[i][3] += weight * row[i] * value;
            }
        }
        fit = solve(sums)?;
    }
    let turn = Vec3::new(fit[1], about_axis, fit[2]);
    (turn.length() < MOST_TURN).then_some(turn)
}

/// Three equations with a strong diagonal.
fn solve(mut m: [[f64; 4]; 3]) -> Option<[f64; 3]> {
    for i in 0..3 {
        if m[i][i].abs() < 1e-12 {
            return None;
        }
        let pivot = m[i].map(|v| v / m[i][i]);
        m[i] = pivot;
        for j in (0..3).filter(|j| *j != i) {
            let k = m[j][i];
            m[j] = std::array::from_fn(|c| m[j][c] - k * pivot[c]);
        }
    }
    Some(m.map(|row| row[3]))
}

/// The stitch's alignment with a turn between the lenses taken out, half of it on each.
fn turned(rig: &Rig, stitch: &Stitch, turn: Vec3) -> [Quat; 2] {
    let half = Quat::about(turn, turn.length() * 0.5);
    [(BACK, half.inverse()), (FRONT, half)].map(|(i, half)| {
        let from_body = rig.lenses[i].from_body;
        stitch.align[i] * from_body * half * from_body.inverse()
    })
}

/// The rows between the lenses' pictures at each column. Every moment votes with how well each
/// distance matches; the answer follows the votes around the ring and keeps still where there are none.
fn shifts(strips: &[Strips]) -> Vec<f32> {
    let states = (MOST - LEAST + 1) as usize;
    let costs = in_parallel(strips, shift_costs);
    // where nothing tells, things are far away
    let far = |i: usize| 0.0005 * ((i % states) as i32 + LEAST).abs() as f32;
    let cost: Vec<f32> = (0..COLUMNS * states).map(|i| costs.iter().map(|c| c[i]).sum::<f32>() / costs.len() as f32 + far(i)).collect();
    let path = cheapest_around(&cost, states, 5, |jump| 0.004 * jump as f32);
    let between = |(column, state): (usize, &usize)| {
        let own = &cost[column * states..][..states];
        let part = if (1..states - 1).contains(state) { peak(-own[state - 1], -own[*state], -own[state + 1]) } else { 0.0 };
        (*state as i32 + LEAST) as f32 + part
    };
    smoothed_around(&path.iter().enumerate().map(between).collect::<Vec<_>>(), None, 2.0)
}

/// For each column and distance how badly the lenses match, 0..=1, counted less where there is little
/// detail.
fn shift_costs(s: &Strips) -> Vec<f32> {
    const REACH: usize = 12;
    let states = (MOST - LEAST + 1) as usize;
    let window = 22.min(s.half - 12) as i32;
    let n = ((2 * REACH + 1) * (2 * window as usize + 1)) as f32;
    // means over a patch around each column: both, both squared, their product
    let patches = |apart: i32| -> Vec<[f32; 5]> {
        let add = |s: [f32; 5], [b, f]: [f32; 2]| [s[0] + b, s[1] + f, s[2] + b * b, s[3] + f * f, s[4] + b * f];
        let line = |column| (-window..=window).map(|row| s.both(column, row, apart as f32)).fold([0.0; 5], add);
        let lines: Vec<[f32; 5]> = (0..WIDE).map(line).collect();
        let around = |column: usize| {
            let first = column * FINE + FINE / 2 + WIDE - REACH;
            (first..=first + 2 * REACH).fold([0.0; 5], |t: [f32; 5], i| std::array::from_fn(|k| t[k] + lines[i % WIDE][k] / n))
        };
        (0..COLUMNS).map(around).collect()
    };
    let detail = |t: &[f32; 5]| [(t[2] - t[0] * t[0]).max(0.0), (t[3] - t[1] * t[1]).max(0.0)];
    let trust: Vec<f32> = patches(0).iter().map(detail).map(|[b, f]| b.min(f) / (b.min(f) + 1e-3)).collect();
    let mut out = vec![0.0; COLUMNS * states];
    for state in 0..states {
        for (column, t) in patches(state as i32 + LEAST).iter().enumerate() {
            let [b, f] = detail(t);
            let like = (t[4] - t[0] * t[1]) / (b * f).max(1e-12).sqrt();
            out[column * states + state] = trust[column] * (1.0 - like).clamp(0.0, 1.0);
        }
    }
    out
}

/// The way around the ring that costs least, one state for each column, `step(jump)` more for each
/// change. Goes round three times and keeps the middle one, so that the end meets the beginning.
fn cheapest_around(cost: &[f32], states: usize, reach: usize, step: impl Fn(usize) -> f32) -> Vec<usize> {
    let columns = cost.len() / states;
    let mut total = vec![0.0_f32; states];
    let mut from = Vec::with_capacity(3 * cost.len());
    for column in 0..3 * columns {
        let own = &cost[column % columns * states..][..states];
        let least = total.iter().copied().fold(f32::MAX, f32::min);
        let next = |state: usize| {
            let near = state.saturating_sub(reach)..=(state + reach).min(states - 1);
            let (best, sum) = near.map(|p| (p, total[p] + step(p.abs_diff(state)))).fold((state, f32::MAX), |a, b| if b.1 < a.1 { b } else { a });
            from.push(best);
            sum - least + own[state]
        };
        total = (0..states).map(next).collect();
    }
    let mut state = (0..states).min_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap_or(0);
    let mut path = vec![0; columns];
    for column in (columns..3 * columns).rev() {
        if column < 2 * columns {
            path[column - columns] = state;
        }
        state = from[column * states + state];
    }
    path
}

/// A bell-shaped mean around the ring, `width` columns to each side, counting each by its weight.
fn smoothed_around(values: &[f32], weights: Option<&[f32]>, width: f32) -> Vec<f32> {
    let count = values.len();
    let reach = (width * 3.0) as usize;
    let bell: Vec<f32> = (0..=2 * reach).map(|i| (-0.5 * ((i as f32 - reach as f32) / width).powi(2)).exp()).collect();
    let mean = |i: usize| {
        let (sum, all) = bell.iter().enumerate().fold((0.0, 0.0), |(sum, all), (j, b)| {
            let at = (i + count + j - reach) % count;
            let w = b * weights.map_or(1.0, |w| w[at]);
            (sum + values[at] * w, all + w)
        });
        sum / all.max(1e-9)
    };
    (0..count).map(mean).collect()
}

/// How much brighter the back lens shows each column than the front one, as logarithms for red, green
/// and blue.
fn gains(strips: &[Strips], shift: &[f32]) -> Vec<[f32; 3]> {
    const ROWS: i32 = 22;
    const MOST_GAIN: f32 = 0.6;
    let mut weights = vec![0.0; COLUMNS];
    let mut found = [vec![0.0; COLUMNS], vec![0.0; COLUMNS], vec![0.0; COLUMNS]];
    for column in 0..COLUMNS {
        let mut ratios: [Vec<f32>; 3] = Default::default();
        for s in strips {
            for row in (-ROWS..=ROWS).step_by(2) {
                let mut sums = [[0.0; 3]; 2];
                for i in 0..FINE {
                    for (sum, c) in sums.iter_mut().zip(s.colors(column * FINE + i, row, shift[column])) {
                        *sum = std::array::from_fn(|k| sum[k] + c[k] / FINE as f32);
                    }
                }
                if sums.iter().all(|c| luma(*c) > s.floor * 2.0 && c.iter().all(|v| *v < s.full)) {
                    for (k, r) in ratios.iter_mut().enumerate() {
                        r.push(((sums[0][k] + s.floor * 0.1) / (sums[1][k] + s.floor * 0.1)).ln());
                    }
                }
            }
        }
        weights[column] = ratios[0].len() as f32 / (strips.len() * (ROWS as usize + 1)) as f32;
        for (found, ratios) in found.iter_mut().zip(&mut ratios) {
            found[column] = median(ratios).unwrap_or(0.0).clamp(-MOST_GAIN, MOST_GAIN);
        }
    }
    let smooth = found.map(|own| {
        // columns that tell nothing take what the ring has in common
        let mut known: Vec<f32> = own.iter().zip(&weights).filter(|(_, w)| **w > 0.2).map(|(v, _)| *v).collect();
        let common = median(&mut known).unwrap_or(0.0);
        let filled: Vec<f32> = own.iter().zip(&weights).map(|(v, w)| (v * w + common * 0.02) / (w + 0.02)).collect();
        let sure: Vec<f32> = weights.iter().map(|w| w + 0.02).collect();
        smoothed_around(&filled, Some(&sure), 10.0)
    });
    (0..COLUMNS).map(|i| std::array::from_fn(|k| smooth[k][i])).collect()
}

/// The row of the join at each column: where the lenses differ least over all moments, away from
/// details, and without wandering for little.
fn seams(strips: &[Strips], shift: &[f32], gains: &[[f32; 3]]) -> Vec<f32> {
    /// Rows that show on both sides of the join.
    const WIDTH: usize = 6;
    let half = strips.iter().map(|s| s.half).min().unwrap_or(0);
    let states = 2 * half + 1;
    let differences = in_parallel(strips, |s| {
        let cell = |i: usize| {
            let (column, row) = (i / states, (i % states) as i32 - half as i32);
            let gain = luma(gains[column]);
            let sum: f32 = (0..FINE)
                .map(|i| {
                    let [b, f] = s.both(column * FINE + i, row, shift[column]);
                    let [nb, nf] = s.both(column * FINE + i, row + 1, shift[column]);
                    (b - f - gain).abs() + 0.15 * ((nb - b).abs() + (nf - f).abs())
                })
                .sum();
            sum / FINE as f32
        };
        (0..COLUMNS * states).map(cell).collect::<Vec<_>>()
    });
    let cost: Vec<f32> = (0..COLUMNS * states).map(|i| median(&mut differences.iter().map(|d| d[i]).collect::<Vec<_>>()).unwrap_or(0.0)).collect();
    let edge = (EDGE / ROW) as f32 + WIDTH as f32;
    let mut wide = vec![0.0; cost.len()];
    for (column, own) in cost.chunks_exact(states).enumerate() {
        // both lenses need room beyond the join
        let room = (half as f32 - edge - shift[column].max(0.0) * 0.5).max(4.0);
        for state in 0..states {
            let around = &own[state.saturating_sub(WIDTH)..(state + WIDTH + 1).min(states)];
            let off = (state as f32 - half as f32).abs();
            let beyond = if off > room { 1.0 + off - room } else { 0.0 };
            wide[column * states + state] = around.iter().sum::<f32>() / around.len() as f32 + 0.03 * (off / half as f32).powi(2) + beyond;
        }
    }
    let path = cheapest_around(&wide, states, 3, |jump| 0.003 * (jump * jump) as f32);
    smoothed_around(&path.iter().map(|s| *s as f32 - half as f32).collect::<Vec<_>>(), None, 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::lens_samples;
    use crate::testing::{self, Scene};

    /// The mean difference between the lenses along the join as they are shown, as a logarithm.
    fn seam_error(rig: &Rig, stitch: &Stitch, pairs: &[LensPair]) -> f64 {
        let (mut sum, mut count) = (0.0, 0);
        for pair in pairs {
            for i in 0..2000 {
                let a = f64::from(i) / 2000.0 * TAU;
                for up in [-0.5, 0.0, 0.5] {
                    let up = f64::from(stitch.at(a).seam) + f64::to_radians(up);
                    let body = Vec3::new(a.cos() * up.cos(), up.sin(), a.sin() * up.cos());
                    let parts = lens_samples(rig, stitch, body, 0.5, 0.0);
                    let [b, f] = [(&pair.back, parts[0]), (&pair.front, parts[1])].map(|(p, part)| {
                        let c = testing::bilinear(p, pair.side, part.at);
                        luma(std::array::from_fn(|k| c[k] * part.gain[k]))
                    });
                    sum += f64::from(((b + 0.01) / (f + 0.01)).ln().abs());
                    count += 1;
                }
            }
        }
        sum / f64::from(count)
    }

    fn relative(rig: &Rig, turns: &[Quat; 2]) -> Quat {
        let [b, f] = [0, 1].map(|i| rig.lenses[i].from_body.inverse() * turns[i] * rig.lenses[i].from_body);
        f * b.inverse()
    }

    #[test]
    fn it_finds_the_turn_the_shift_and_the_light() {
        let rig = testing::rig();
        for (name, scene) in [("open", Scene::default()), ("ground", Scene { ground: true, ..Scene::default() })] {
            let pairs = scene.pairs(&rig, 6, 960);
            let begin = std::time::Instant::now();
            let stitch = measure(&rig, &pairs);
            let took = begin.elapsed();
            let off = relative(&rig, &stitch.align).angle_to(relative(&rig, &scene.turns)).to_degrees();
            let (before, after) = (seam_error(&rig, &Stitch::default(), &pairs), seam_error(&rig, &stitch, &pairs));
            let (ball, wanted) = (f64::from(stitch.at(scene.ball_angle()).shift).to_degrees(), scene.ball_shift().to_degrees());
            let away = stitch.at(1.0).shift.to_degrees();
            let [b, f] = stitch.at(1.0).gain;
            let ratio: [f32; 3] = std::array::from_fn(|k| f[k] / b[k]);
            println!(
                "{name}: turn off by {off:.3} degrees, join {before:.4} -> {after:.4}, shift {ball:.2} for {wanted:.2} at the ball and {away:.2} in the sky"
            );
            println!("{name}: falloff {:?}, gain {ratio:.3?}, took {took:?}", stitch.falloff[0]);
            assert!(stitch.measured);
            assert!(off < 0.1, "{off}");
            assert!(after < before * 0.35, "{after}");
            assert!((ball - wanted).abs() < 0.15 && away.abs() < 0.1);
            assert!(ratio.iter().zip(&scene.back_gain).all(|(r, g)| (r / g - 1.0).abs() < 0.04));
            let steps = (0..COLUMNS).map(|i| (stitch.columns[i].seam - stitch.columns[(i + 1) % COLUMNS].seam).abs()).fold(0.0, f32::max);
            assert!(steps.to_degrees() < 0.35, "the join steps by {}", steps.to_degrees());
            assert_eq!(stitch, measure(&rig, &pairs));
        }
    }

    #[test]
    fn it_keeps_still_when_there_is_nothing_to_see() {
        let rig = testing::rig();
        assert_eq!(measure(&rig, &[]), Stitch::default());
        let flat = |v: f32| LensPair { side: 640, back: vec![[v; 3]; 640 * 640], front: vec![[v; 3]; 640 * 640] };
        for v in [0.0, 0.3, f32::NAN] {
            let stitch = measure(&rig, &[flat(v), flat(v)]);
            assert_eq!(stitch.align, [Quat::IDENTITY; 2]);
            assert!(stitch.columns.iter().all(|c| c.shift.abs() < 1e-4 && c.seam.abs() < 0.01 && c.gain.iter().flatten().all(|g| (g - 1.0).abs() < 1e-3)));
        }
        // two pictures that have nothing in common
        let noise = |mut seed: u32| {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65536.0
            };
            (0..640 * 640).map(|_| [next(); 3]).collect::<Vec<_>>()
        };
        let stitch = measure(&rig, &[LensPair { side: 640, back: noise(1), front: noise(2) }]);
        assert_eq!(stitch.align, [Quat::IDENTITY; 2]);
        assert!(stitch.columns.iter().all(|c| c.gain.iter().flatten().all(|g| (0.8..1.25).contains(g))));
    }
}
