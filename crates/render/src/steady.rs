//! Steadying flat footage: how the camera moved from picture to picture ([`Analyser`] looks small pictures
//! through, [`Motion`] keeps what it finds), the calmer path a clip follows instead ([`Plan`]), and drawing
//! a frame along it ([`Pass`], [`draw`]). [`draw`] is the processor's reference; the compositor's
//! `steady.wgsl` does the same sums, and tests hold it to these.
//!
//! The camera's motion between two pictures is a turn, a zoom and a shift (a similarity). It is fitted to
//! some 200 corners spread evenly over the picture, each followed by pyramidal Lucas-Kanade, with RANSAC:
//! since every part of the picture has one say, something that moves in front of the scene is outvoted. A
//! picture that can't be compared (a flash, a blur) is bridged with the ones around it, and a cut ends the
//! path: the next one starts anew.
//!
//! Points are measured from the picture's middle, in widths of the picture as it is stored.

use std::collections::VecDeque;

use filmcraft_frame::VideoFrame;
use filmcraft_geom::{Affine, Vec2};
use filmcraft_time::Tick;
use rayon::prelude::*;

use crate::Image;
use crate::sphere::{Picture, Texels, taps};

/// Width of the pictures the motion is measured on.
pub const ANALYSED_WIDTH: u32 = 480;

// ---------------------------------------------------------------- similarities

/// x -> a x - b y + x0, y -> b x + a y + y0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sim {
    pub a: f64,
    pub b: f64,
    pub x: f64,
    pub y: f64,
}

impl Sim {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, x: 0.0, y: 0.0 };

    fn apply(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [self.a * x - self.b * y + self.x, self.b * x + self.a * y + self.y]
    }
    /// `self` after `first`.
    fn after(&self, first: &Self) -> Self {
        let [x, y] = self.apply([first.x, first.y]);
        Self { a: self.a * first.a - self.b * first.b, b: self.b * first.a + self.a * first.b, x, y }
    }
    fn inverse(&self) -> Self {
        let d = (self.a * self.a + self.b * self.b).max(1e-18);
        let (a, b) = (self.a / d, -self.b / d);
        Self { a, b, x: -(a * self.x - b * self.y), y: -(b * self.x + a * self.y) }
    }
    fn mix(&self, o: &Self, k: f64) -> Self {
        let m = |a: f64, b: f64| a + (b - a) * k;
        Self { a: m(self.a, o.a), b: m(self.b, o.b), x: m(self.x, o.x), y: m(self.y, o.y) }
    }
    fn scale(&self) -> f64 {
        self.a.hypot(self.b)
    }
    /// The `n`-th part of this (small) motion.
    fn part(&self, n: usize) -> Self {
        let n = n.max(1) as f64;
        let (s, turn) = (self.scale().max(1e-9).powf(1.0 / n), self.b.atan2(self.a) / n);
        Self { a: s * turn.cos(), b: s * turn.sin(), x: self.x / n, y: self.y / n }
    }
    fn affine(&self) -> Affine {
        Affine { a: self.a, b: self.b, c: -self.b, d: self.a, e: self.x, f: self.y }
    }
    /// A motion a camera makes from one picture to the next.
    fn plausible(&self) -> bool {
        self.x.hypot(self.y) < 0.3 && self.b.atan2(self.a).abs() < 0.4 && (0.75..1.33).contains(&self.scale())
    }
}

// ---------------------------------------------------------------- motion

/// How the camera moved to one picture from the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The time the picture is shown from.
    pub time: Tick,
    /// Where what was at a point of the picture before is now.
    pub motion: [f32; 4],
    /// Another shot starts here.
    pub cut: bool,
}

/// The camera's motion through (a part of) a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    /// Height of the picture as it is stored, for a width of 1.
    pub aspect: f64,
    pub steps: Vec<Step>,
}

const HEAD: &[u8] = b"CUTMOVE1";
const STEP_BYTES: usize = 25;

impl Motion {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = HEAD.to_vec();
        out.extend(self.aspect.to_le_bytes());
        for s in &self.steps {
            out.extend(s.time.0.to_le_bytes());
            out.extend(s.motion.iter().flat_map(|v| v.to_le_bytes()));
            out.push(u8::from(s.cut));
        }
        out
    }

    /// What [`Self::bytes`] wrote; None for anything else.
    pub fn read(bytes: &[u8]) -> Option<Motion> {
        let (aspect, rest) = bytes.strip_prefix(HEAD)?.split_first_chunk::<8>()?;
        let aspect = f64::from_le_bytes(*aspect);
        if !(0.01..100.0).contains(&aspect) || rest.len() % STEP_BYTES != 0 {
            return None;
        }
        let mut steps = Vec::with_capacity(rest.len() / STEP_BYTES);
        for s in rest.chunks_exact(STEP_BYTES) {
            let (time, s) = s.split_first_chunk::<8>()?;
            let mut motion = [0.0; 4];
            for (v, b) in motion.iter_mut().zip(s.chunks_exact(4)) {
                *v = f32::from_le_bytes(b.try_into().ok()?);
            }
            let step = Step { time: Tick(i64::from_le_bytes(*time)), motion, cut: s.get(16) == Some(&1) };
            if !step.sim().plausible() || steps.last().is_some_and(|p: &Step| p.time >= step.time) {
                return None;
            }
            steps.push(step);
        }
        Some(Motion { aspect, steps })
    }
}

impl Step {
    fn sim(&self) -> Sim {
        let [a, b, x, y] = self.motion.map(f64::from);
        Sim { a, b, x, y }
    }
}

// ---------------------------------------------------------------- measuring it

/// Half the side of the square of pixels that is followed around a corner.
const REACH: i32 = 5;
const SAMPLES: usize = ((2 * REACH + 1) * (2 * REACH + 1)) as usize;
/// Columns of the raster with one corner to a cell.
const CELLS: usize = 20;
/// How far a corner may be, in pixels, from where the camera's motion puts it.
const TOLERANCE: f64 = 0.7;
/// The most pictures bridged between two that can be compared.
const BRIDGE: usize = 6;
/// Pictures looked at together.
const BLOCK: usize = 48;

struct Level {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Level {
    fn halved(&self) -> Level {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[2 * y * self.w..][..2 * w], &self.px[(2 * y + 1) * self.w..][..2 * w]);
            px.extend(a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0).map(|(a, b)| (a[0] + a[1] + b[0] + b[1]) * 0.25));
        }
        Level { w, h, px }
    }

    /// The square around (`x`, `y`), between pixels; None when it leaves the picture.
    #[inline]
    fn square(&self, x: f32, y: f32, reach: i32, out: &mut [f32]) -> Option<()> {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32 - reach, y0 as i32 - reach);
        let n = (2 * reach + 1) as usize;
        if x0 < 0 || y0 < 0 || x0 as usize + n + 1 > self.w || y0 as usize + n + 1 > self.h {
            return None;
        }
        let (x0, y0) = (x0 as usize, y0 as usize);
        let (wa, wb, wc, wd) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
        for (r, line) in out.chunks_exact_mut(n).take(n).enumerate() {
            let (a, b) = (&self.px[(y0 + r) * self.w + x0..][..n + 1], &self.px[(y0 + r + 1) * self.w + x0..][..n + 1]);
            for (i, o) in line.iter_mut().enumerate() {
                *o = a[i] * wa + a[i + 1] * wb + b[i] * wc + b[i + 1] * wd;
            }
        }
        Some(())
    }
}

/// A small picture made ready for following.
struct Ready {
    time: Tick,
    levels: Vec<Level>,
    corners: Vec<[f32; 2]>,
}

impl Ready {
    fn new(time: Tick, w: usize, h: usize, luma: &[u8]) -> Ready {
        let mut levels = vec![Level { w, h, px: luma.iter().map(|v| f32::from(*v)).collect() }];
        while levels.len() < 5
            && let Some(l) = levels.last().filter(|l| l.w.min(l.h) >= 48)
        {
            levels.push(l.halved());
        }
        let corners = corners(&levels);
        Ready { time, levels, corners }
    }
    fn size(&self) -> (usize, usize) {
        self.levels.first().map_or((1, 1), |l| (l.w, l.h))
    }
}

/// The best corner (Shi-Tomasi) of each cell of a raster, found on the second level.
fn corners(levels: &[Level]) -> Vec<[f32; 2]> {
    let Some((l, up)) = levels.get(1).map(|l| (l, 2.0)).or_else(|| levels.first().map(|l| (l, 1.0))) else { return Vec::new() };
    let (w, h) = (l.w, l.h);
    const R: usize = 2;
    let margin = R + 3;
    if w <= 2 * margin + 4 || h <= 2 * margin + 4 {
        return Vec::new();
    }
    // products of the gradient, then their sums over 5 x 5
    let mut t = vec![[0.0f32; 3]; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let (gx, gy) = ((l.px[i + 1] - l.px[i - 1]) * 0.5, (l.px[i + w] - l.px[i - w]) * 0.5);
            t[i] = [gx * gx, gx * gy, gy * gy];
        }
    }
    let mut rows = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in R..w - R {
            let i = y * w + x;
            rows[i] = t[i - R..=i + R].iter().fold([0.0; 3], |s, v| [s[0] + v[0], s[1] + v[1], s[2] + v[2]]);
        }
    }
    let score = |x: usize, y: usize| {
        let s = (y - R..=y + R).map(|y| rows[y * w + x]).fold([0.0f32; 3], |s, v| [s[0] + v[0], s[1] + v[1], s[2] + v[2]]);
        (s[0] + s[2]) * 0.5 - ((s[0] - s[2]).powi(2) * 0.25 + s[1] * s[1]).sqrt()
    };
    let cell = (w as f32 / CELLS as f32).max(4.0);
    let (nx, ny) = ((w as f32 / cell) as usize, ((h as f32 / cell).round() as usize).max(1));
    let edge = |i: usize, n: usize, len: usize| (i * len / n).clamp(margin, len - margin);
    let mut found = Vec::new();
    for cy in 0..ny {
        for cx in 0..nx {
            let mut best = (0.0f32, 0, 0);
            for y in edge(cy, ny, h)..edge(cy + 1, ny, h) {
                for x in edge(cx, nx, w)..edge(cx + 1, nx, w) {
                    let s = score(x, y);
                    if s > best.0 {
                        best = (s, x, y);
                    }
                }
            }
            // grain gives a few units in a dim, empty cell
            if best.0 > 25.0 {
                found.push([(best.1 as f32 + 0.5) * up - 0.5, (best.2 as f32 + 0.5) * up - 0.5]);
            }
        }
    }
    found
}

/// Where the corner `p` of `a` is in `b`. A change of the light alone does not mislead it.
fn follow(a: &Ready, b: &Ready, p: [f32; 2]) -> Option<[f32; 2]> {
    const WIDE: usize = ((2 * REACH + 3) * (2 * REACH + 3)) as usize;
    let side = (2 * REACH + 1) as usize;
    let mut d = [0.0f32; 2];
    let mut sure = false;
    for (n, (la, lb)) in a.levels.iter().zip(&b.levels).enumerate().rev() {
        let k = (1u32 << n) as f32;
        let q = [(p[0] + 0.5) / k - 0.5, (p[1] + 0.5) / k - 0.5];
        if n + 1 < a.levels.len() {
            d = [d[0] * 2.0, d[1] * 2.0];
        }
        let mut wide = [0.0f32; WIDE];
        if la.square(q[0], q[1], REACH + 1, &mut wide).is_none() {
            if n == 0 {
                return None;
            }
            continue;
        }
        let (mut own, mut gx, mut gy) = ([0.0f32; SAMPLES], [0.0f32; SAMPLES], [0.0f32; SAMPLES]);
        let row = side + 2;
        for y in 0..side {
            for x in 0..side {
                let (i, o) = ((y + 1) * row + x + 1, y * side + x);
                own[o] = wide[i];
                gx[o] = (wide[i + 1] - wide[i - 1]) * 0.5;
                gy[o] = (wide[i + row] - wide[i - row]) * 0.5;
            }
        }
        let mean = |v: &[f32; SAMPLES]| v.iter().sum::<f32>() / SAMPLES as f32;
        let (mo, mx, my) = (mean(&own), mean(&gx), mean(&gy));
        let (mut xx, mut xy, mut yy) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..SAMPLES {
            own[i] -= mo;
            gx[i] -= mx;
            gy[i] -= my;
            xx += gx[i] * gx[i];
            xy += gx[i] * gy[i];
            yy += gy[i] * gy[i];
        }
        let det = xx * yy - xy * xy;
        if det < 1.0 {
            if n == 0 {
                return None;
            }
            continue;
        }
        let mut other = [0.0f32; SAMPLES];
        sure = false;
        let start = d;
        for _ in 0..12 {
            if lb.square(q[0] + d[0], q[1] + d[1], REACH, &mut other).is_none() {
                break;
            }
            let (mut bx, mut by) = (0.0f32, 0.0f32);
            for i in 0..SAMPLES {
                let e = own[i] - other[i];
                bx += e * gx[i];
                by += e * gy[i];
            }
            let v = [(yy * bx - xy * by) / det, (xx * by - xy * bx) / det];
            d = [d[0] + v[0], d[1] + v[1]];
            if v[0] * v[0] + v[1] * v[1] < if n == 0 { 1e-5 } else { 1e-3 } {
                sure = true;
                break;
            }
        }
        if n > 0 && (!sure || (d[0] - start[0]).hypot(d[1] - start[1]) > 2.0 * REACH as f32) {
            // a level that got lost must not mislead the finer ones
            d = start;
        }
        if n == 0 && sure {
            let mo = mean(&other);
            let (mut off, mut own_sum) = (0.0f32, 0.0f32);
            for i in 0..SAMPLES {
                off += (own[i] - (other[i] - mo)).powi(2);
                own_sum += own[i] * own[i];
            }
            sure = off < own_sum * 0.35 + SAMPLES as f32 * 9.0;
        }
    }
    let q = [p[0] + d[0], p[1] + d[1]];
    (sure && q.iter().all(|v| v.is_finite())).then_some(q)
}

/// The best similarity from `from` to `to`, weighing each pair.
fn fitted<'a>(pairs: impl Iterator<Item = (&'a ([f64; 2], [f64; 2]), f64)> + Clone) -> Option<Sim> {
    let (mut n, mut c) = (0.0, [0.0; 4]);
    for ((p, q), w) in pairs.clone() {
        n += w;
        for (c, v) in c.iter_mut().zip([p[0], p[1], q[0], q[1]]) {
            *c += v * w;
        }
    }
    if n <= 0.0 {
        return None;
    }
    let c = c.map(|v| v / n);
    let (mut a, mut b, mut s) = (0.0, 0.0, 0.0);
    for ((p, q), w) in pairs {
        let (x, y, u, v) = (p[0] - c[0], p[1] - c[1], q[0] - c[2], q[1] - c[3]);
        a += w * (x * u + y * v);
        b += w * (x * v - y * u);
        s += w * (x * x + y * y);
    }
    if s < 1e-9 {
        return None;
    }
    let (a, b) = (a / s, b / s);
    Some(Sim { a, b, x: c[2] - (a * c[0] - b * c[1]), y: c[3] - (b * c[0] + a * c[1]) })
}

/// A corner's place in two pictures, in pixels from the middle.
type Pair = ([f64; 2], [f64; 2]);

fn off(m: &Sim, (p, q): &Pair) -> f64 {
    let r = m.apply(*p);
    (r[0] - q[0]).hypot(r[1] - q[1])
}

/// Where the corners of `a` went in `b`, None for those that got lost.
fn places(a: &Ready, b: &Ready) -> Vec<Option<Pair>> {
    let (w, h) = a.size();
    if (w, h) != b.size() {
        return Vec::new();
    }
    let from_middle = |p: [f32; 2]| [f64::from(p[0]) - (w as f64 - 1.0) * 0.5, f64::from(p[1]) - (h as f64 - 1.0) * 0.5];
    a.corners.iter().map(|p| Some((from_middle(*p), from_middle(follow(a, b, *p)?)))).collect()
}

/// What most of the picture agrees on, with the greatest part of its corners.
fn agreed((w, h): (usize, usize), pairs: &[Pair], tolerance: f64) -> Option<Sim> {
    if pairs.len() < 10 {
        return None;
    }
    // the edges of a picture show the surroundings more often than its middle does
    let say = |p: &[f64; 2]| 1.0 + (p[0].abs() * 2.0 / w as f64).max(p[1].abs() * 2.0 / h as f64).min(1.0) * 0.6;
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % pairs.len() as u64) as usize
    };
    let mut best: Option<(f64, Sim)> = None;
    for _ in 0..200 {
        let (p, q) = (&pairs[next()], &pairs[next()]);
        if (p.0[0] - q.0[0]).hypot(p.0[1] - q.0[1]) < w as f64 * 0.12 {
            continue;
        }
        let Some(m) = fitted([(p, 1.0), (q, 1.0)].into_iter()) else { continue };
        let votes: f64 = pairs.iter().map(|p| say(&p.0) * (1.0 - (off(&m, p) / tolerance).powi(2)).max(0.0)).sum();
        if best.as_ref().is_none_or(|b| votes > b.0) {
            best = Some((votes, m));
        }
    }
    let (_, mut m) = best?;
    for _ in 0..6 {
        // the ones that agree say how exact the others have to be
        let mut offs: Vec<f64> = pairs.iter().map(|p| off(&m, p)).filter(|o| *o < tolerance).collect();
        if offs.len() < 8 {
            return None;
        }
        let half = offs.len() / 2;
        let near = (*offs.select_nth_unstable_by(half, f64::total_cmp).1 * 4.0).clamp(0.12, 1.5 * tolerance);
        // (far ones count less and less)
        let weights: Vec<f64> = pairs.iter().map(|p| (1.0 - (off(&m, p) / near).powi(2)).max(0.0).powi(2)).collect();
        m = fitted(pairs.iter().zip(weights))?;
    }
    let agree = pairs.iter().filter(|p| off(&m, p) < tolerance).count();
    (agree >= 8 && agree * 5 >= pairs.len()).then_some(m)
}

/// The corners of `a` that belong to the scene, going by a picture a little later. From one picture to the
/// next something that moves slowly in front of it is hardly off, and would pull.
fn surroundings(a: &Ready, later: &Ready) -> Option<Vec<bool>> {
    let places = places(a, later);
    let pairs: Vec<Pair> = places.iter().flatten().copied().collect();
    let tolerance = TOLERANCE * 1.5;
    let m = agreed(a.size(), &pairs, tolerance)?;
    let of_scene: Vec<bool> = places.iter().map(|p| p.as_ref().is_some_and(|p| off(&m, p) < tolerance)).collect();
    let n = of_scene.iter().filter(|s| **s).count();
    (n >= 16 && n * 2 >= pairs.len()).then_some(of_scene)
}

/// The camera's motion from `a` to `b`, with a `later` picture to tell what is in front of the scene. None
/// when they can't be compared.
fn compare(a: &Ready, b: &Ready, later: Option<&Ready>) -> Option<Sim> {
    let places = places(a, b);
    let pairs: Vec<Pair> = places.iter().flatten().copied().collect();
    let all = agreed(a.size(), &pairs, TOLERANCE)?;
    let of_scene = later.and_then(|later| surroundings(a, later)).and_then(|of_scene| {
        let own: Vec<Pair> = places.iter().zip(of_scene).filter(|p| p.1).filter_map(|p| *p.0).collect();
        agreed(a.size(), &own, TOLERANCE)
    });
    let agree = |m: &Sim| pairs.iter().filter(|p| off(m, p) < TOLERANCE).count();
    // (one that far fewer corners agree on is that of what is in front)
    let m = of_scene.filter(|m| agree(m) * 5 >= agree(&all) * 3).unwrap_or(all);
    let w = a.size().0 as f64;
    let m = Sim { x: m.x / w, y: m.y / w, ..m };
    (pairs.len() * 5 >= a.corners.len() * 2 && m.plausible()).then_some(m)
}

/// The steps of `n` pictures that move by `whole` together, between steps like `before` and `after`.
fn bridged(whole: &Sim, n: usize, before: &Sim, after: &Sim) -> Vec<Sim> {
    let even = whole.part(n);
    let last = (n + 1) as f64;
    // speeding up or slowing down evenly
    let middle = before.mix(after, 0.5);
    let way = |k: usize| before.mix(after, k as f64 / last);
    let add = |v: f64, way: f64, middle: f64| v + way - middle;
    (1..=n)
        .map(|k| {
            let w = way(k);
            Sim { a: add(even.a, w.a, middle.a), b: add(even.b, w.b, middle.b), x: add(even.x, w.x, middle.x), y: add(even.y, w.y, middle.y) }
        })
        .collect()
}

/// Looks a file's small pictures through, one after the other.
#[derive(Default)]
pub struct Analyser {
    /// Pictures not looked at yet.
    waiting: Vec<(Tick, usize, usize, Vec<u8>)>,
    /// Pictures looked at last, and those whose step isn't known yet: the first `known` of them have one.
    ready: VecDeque<Ready>,
    known: usize,
    motion: Motion,
}

impl Analyser {
    /// The next picture, as it is stored.
    pub fn push(&mut self, time: Tick, frame: &VideoFrame) {
        self.push_luma(time, frame.width as usize, frame.height as usize, frame.luma8());
    }

    pub fn push_luma(&mut self, time: Tick, w: usize, h: usize, luma: Vec<u8>) {
        if self.motion.steps.is_empty() && self.waiting.is_empty() {
            self.motion.aspect = h as f64 / w.max(1) as f64;
        }
        self.waiting.push((time, w, h, luma));
        if self.waiting.len() >= BLOCK {
            self.look(false);
        }
    }

    /// The steps found so far, except for the last few pictures', which may still change.
    pub fn steps(&self) -> &[Step] {
        &self.motion.steps
    }

    pub fn finish(mut self) -> Motion {
        self.look(true);
        self.motion
    }

    fn look(&mut self, last: bool) {
        let fresh: Vec<Ready> = std::mem::take(&mut self.waiting).into_par_iter().map(|(t, w, h, l)| Ready::new(t, w, h, &l)).collect();
        self.ready.extend(fresh);
        if self.known == 0
            && let Some(first) = self.ready.front()
        {
            self.motion.steps.push(Step { time: first.time, motion: [1.0, 0.0, 0.0, 0.0], cut: false });
            self.known = 1;
        }
        let ready = self.ready.make_contiguous();
        let n = ready.len();
        let pairs: Vec<Option<Sim>> = (self.known..n).into_par_iter().map(|i| compare(&ready[i - 1], &ready[i], ready.get(i + BRIDGE - 2))).collect();
        let pair = |i: usize| i.checked_sub(self.known).and_then(|i| pairs.get(i)).copied().flatten();
        let mut i = self.known;
        // the last ones wait for the pictures after them
        while i < n && (last || i + BRIDGE < n) {
            let steps = &mut self.motion.steps;
            let before = steps.last().map_or(Sim::IDENTITY, Step::sim);
            let mut put = |i: usize, m: Sim, cut: bool| {
                steps.push(Step { time: ready[i].time, motion: [m.a, m.b, m.x, m.y].map(|v| v as f32), cut });
            };
            if let Some(m) = pair(i) {
                put(i, m, false);
                i += 1;
                continue;
            }
            // past what can't be compared, to the first picture that can
            let over = (2..=BRIDGE).find_map(|g| Some((g, compare(&ready[i - 1], ready.get(i + g - 1)?, None)?)));
            if let Some((g, m)) = over {
                let after = pair(i + g).unwrap_or(m.part(g));
                bridged(&m, g, &before, &after).into_iter().enumerate().for_each(|(k, m)| put(i + k, m, false));
                i += g;
                continue;
            }
            // two shots, each fine in itself? what is shown without detail holds still
            let enough = |r: &Ready| r.corners.len() >= 10;
            let cut = enough(&ready[i - 1]) && enough(&ready[i]) && (i + 1 >= n || pair(i + 1).is_some());
            put(i, Sim::IDENTITY, cut);
            i += 1;
        }
        self.known = i;
        // one picture to go on from
        while self.known > 1 {
            self.ready.pop_front();
            self.known -= 1;
        }
    }
}

// ---------------------------------------------------------------- the calmer path

/// How much of the camera's motion is taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Amount {
    Light,
    #[default]
    Normal,
    Strong,
    /// As if on a tripod.
    Locked,
}

impl Amount {
    pub const ALL: [Self; 4] = [Self::Light, Self::Normal, Self::Strong, Self::Locked];

    /// Seconds over which the path is evened out, and how far the picture may be enlarged for it.
    fn limits(self) -> (f64, f64) {
        match self {
            Self::Light => (0.25, 1.10),
            Self::Normal => (0.55, 1.22),
            Self::Strong => (1.4, 1.38),
            Self::Locked => (4.0, 1.6),
        }
    }
}

/// The calmer path of a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// For each picture: the time it is shown from, and from the steadied picture to the stored one.
    path: Vec<(Tick, Sim)>,
    pub aspect: f64,
    /// How much the picture is enlarged so that no border shows, the same for the whole clip.
    pub zoom: f64,
}

/// How often the evening out is halved for a stretch that would leave the picture.
const EASINGS: usize = 6;

/// The largest share of the frame that shows no border through `back` (steadied to stored).
fn shown(back: &Sim, aspect: f64) -> f64 {
    let half = [0.5, aspect * 0.5];
    let mut q = 1.0f64;
    for (cx, cy) in [(-0.5, -half[1]), (0.5, -half[1]), (-0.5, half[1]), (0.5, half[1])] {
        let v = [back.a * cx - back.b * cy, back.b * cx + back.a * cy];
        for (v, (t, half)) in v.into_iter().zip([back.x, back.y].into_iter().zip(half)) {
            if v.abs() > 1e-12 {
                q = q.min((half - t * v.signum()) / v.abs());
            }
        }
    }
    q.max(0.2)
}

/// The weighted mean of `path` around each place; past the ends it goes on as it came.
fn evened(path: &[Sim], sigma: f64) -> Vec<Sim> {
    let n = path.len() as i64;
    let reach = (sigma * 3.0).ceil() as i64;
    let weights: Vec<f64> = (0..=reach).map(|i| (-(i as f64).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let total = weights.iter().sum::<f64>() * 2.0 - 1.0;
    let at = |i: i64| -> [f64; 5] {
        let own = |i: i64| {
            let s = &path[i.clamp(0, n - 1) as usize];
            [s.a, s.b, s.x, s.y, s.scale().ln()]
        };
        let mirrored = |end: i64, i: i64| {
            let (e, m) = (own(end), own(2 * end - i));
            std::array::from_fn(|c| 2.0 * e[c] - m[c])
        };
        if i < 0 {
            mirrored(0, i)
        } else if i >= n {
            mirrored(n - 1, i)
        } else {
            own(i)
        }
    };
    (0..n)
        .into_par_iter()
        .map(|k| {
            let mut sum = [0.0; 5];
            for j in -reach..=reach {
                let w = weights[j.unsigned_abs() as usize];
                sum.iter_mut().zip(at(k + j)).for_each(|(s, v)| *s += v * w);
            }
            let [a, b, x, y, scale] = sum.map(|v| v / total);
            // the mean of turned pictures is a smaller one
            let s = scale.exp() / a.hypot(b).max(1e-9);
            Sim { a: a * s, b: b * s, x, y }
        })
        .collect()
}

impl Plan {
    /// The path for the part of `motion` between `from` and `to`. `smoothness`: 0..=100, 50 as `amount` has it.
    pub fn new(motion: &Motion, (from, to): (Tick, Tick), amount: Amount, smoothness: f64) -> Plan {
        let steps = &motion.steps;
        let aspect = motion.aspect.max(0.01);
        let first = steps.partition_point(|s| s.time <= from).saturating_sub(1);
        let end = steps.partition_point(|s| s.time <= to).max(first + 1).min(steps.len());
        if first >= end {
            return Plan { path: Vec::new(), aspect, zoom: 1.0 };
        }
        let seconds = (steps[steps.len() - 1].time - steps[0].time).seconds();
        let rate = if seconds > 0.0 { (steps.len() - 1) as f64 / seconds } else { 30.0 };
        let (sigma, most) = amount.limits();
        let sigma = (sigma * 4f64.powf((smoothness.clamp(0.0, 100.0) - 50.0) / 50.0) * rate).clamp(0.5, 3000.0);
        let around = (sigma * 3.0).ceil() as usize;
        let mut path = Vec::with_capacity(end - first);
        let mut at = first;
        while at < end {
            // one shot, with what lies around the clip
            let mut lo = at;
            while lo > 0 && at - lo < around && !steps[lo].cut {
                lo -= 1;
            }
            let stop = (at + 1..end).find(|i| steps[*i].cut).unwrap_or(end);
            let mut hi = stop;
            while hi < steps.len() && hi - stop < around && !steps[hi].cut {
                hi += 1;
            }
            let mut raw = vec![Sim::IDENTITY];
            for s in &steps[lo + 1..hi] {
                let last = raw[raw.len() - 1];
                raw.push(s.sim().after(&last));
            }
            let calm = calmed(&raw, (at - lo, stop - lo), sigma, rate, (aspect, most, amount == Amount::Locked));
            path.extend((at..stop).map(|i| steps[i].time).zip(calm));
            at = stop;
        }
        let zoom = path.iter().map(|p| 1.0 / shown(&p.1, aspect)).fold(1.0, f64::max);
        // (a hair more, for the rounding between here and the pixels)
        Plan { path, aspect, zoom: if zoom > 1.0 { zoom * 1.001 } else { 1.0 } }
    }

    pub fn is_empty(&self) -> bool {
        self.path.is_empty()
    }

    /// From the steadied picture to the stored one for the picture shown at `t`.
    fn back(&self, t: Tick) -> Option<Sim> {
        // times that went through frames of the timeline may be a little early
        let i = self.path.partition_point(|p| p.0 <= t + Tick(Tick::from_seconds_f64(0.001).0));
        let back = self.path.get(i.saturating_sub(1))?.1;
        Some(Sim { a: back.a / self.zoom, b: back.b / self.zoom, ..back })
    }

    /// What draws the frame shown at `t`, `turns` quarter turns before it stands upright.
    pub fn pass(&self, t: Tick, turns: u8) -> Option<Pass> {
        let back = self.back(t)?;
        // shares of the picture from its corner, to widths from its middle, and back
        let to_middle = Affine { a: 1.0, b: 0.0, c: 0.0, d: self.aspect, e: -0.5, f: -0.5 * self.aspect };
        let to_corner = to_middle.inverse()?;
        let turned = crate::plan::quarter_turns(turns, 1.0, 1.0);
        let inv = to_corner.then_apply(&back.affine()).then_apply(&to_middle).then_apply(&turned.inverse()?);
        Some(Pass { inv, upright: turned.then_apply(&inv) })
    }
}

/// The way back from the calm path for `raw[from..to]`.
fn calmed(raw: &[Sim], (from, to): (usize, usize), sigma: f64, rate: f64, (aspect, most, locked): (f64, f64, bool)) -> Vec<Sim> {
    // each half as calm as the one before; the last leaves the picture as it is
    let mut levels: Vec<Vec<Sim>> = Vec::with_capacity(EASINGS + 2);
    let back = |calm: &dyn Fn(usize) -> Sim| -> Vec<Sim> { (from..to).map(|k| raw[k].after(&calm(k).inverse())).collect() };
    if locked {
        let n = (to - from).max(1) as f64;
        let sum = raw[from..to].iter().fold([0.0; 4], |s, m| [s[0] + m.a, s[1] + m.b, s[2] + m.x, s[3] + m.y]);
        let [a, b, x, y] = sum.map(|v| v / n);
        levels.push(back(&|_| Sim { a, b, x, y }));
    }
    for i in 0..EASINGS {
        let calm = evened(raw, (sigma * 0.5f64.powi(i as i32)).max(0.3));
        levels.push(back(&|k| calm[k]));
    }
    levels.push(vec![Sim::IDENTITY; to - from]);
    let n = to - from;
    let fine = 1.0 / most;
    let need: Vec<usize> = (0..n).map(|k| levels.iter().position(|l| shown(&l[k], aspect) >= fine).unwrap_or(levels.len() - 1)).collect();
    // no stretch calmer than its neighbours allow, changing slowly
    let reach = ((rate * 0.6).round() as usize).max(1);
    let around = |i: usize| i.saturating_sub(reach)..(i + reach + 1).min(n);
    let widest: Vec<f64> = (0..n).map(|k| need[around(k)].iter().copied().max().unwrap_or(0) as f64).collect();
    (0..n)
        .map(|k| {
            let near = &widest[around(k)];
            let level = near.iter().sum::<f64>() / near.len() as f64;
            let (i, f) = (level.floor() as usize, level.fract());
            let next = (i + 1).min(levels.len() - 1);
            levels[i][k].mix(&levels[next][k], f)
        })
        .collect()
}

// ---------------------------------------------------------------- drawing

/// What draws one frame along the calmer path.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    /// From shares of the working image (upright) to shares of the stored picture.
    pub inv: Affine,
    /// The same to shares of the picture stood upright.
    pub upright: Affine,
}

impl Pass {
    /// Pixels of a stored picture `fw` x `fh` for each one drawn on a `w` x `h` working image.
    pub fn footprint(&self, (fw, fh): (f64, f64), (w, h): (f64, f64)) -> f64 {
        let across = (self.inv.a * fw / w).hypot(self.inv.b * fh / w);
        let down = (self.inv.c * fw / h).hypot(self.inv.d * fh / h);
        across.max(down)
    }
}

/// `frame` along the path as a `w` x `h` working image. `input`: the colour management of a frame that needs
/// more than the default decode.
pub fn draw(frame: &VideoFrame, pass: &Pass, w: usize, h: usize, input: Option<&filmcraft_color::InputTransform>) -> Image {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let mut out = Image::new(w, h);
    if fw == 0 || fh == 0 || w == 0 || h == 0 {
        return out;
    }
    let picture = Picture { texels: std::sync::Arc::new(Texels::of(frame)), size: (fw, fh), part: (0, fw), wraps: false, frame, input };
    let (ow, oh) = (w as f64, h as f64);
    let n = taps(pass.footprint((fw as f64, fh as f64), (ow, oh)));
    out.px.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0.0f32; 3];
            for (i, j) in (0..n * n).map(|k| (k % n, k / n)) {
                let off = |k: u32| (f64::from(k) + 0.5) / f64::from(n);
                let at = pass.inv.apply(Vec2::new((x as f64 + off(i)) / ow, (y as f64 + off(j)) / oh));
                let c = picture.at([at.x, at.y], n < 3);
                (0..3).for_each(|k| sum[k] += c[k]);
            }
            let [r, g, b] = sum.map(|v| v / (n * n) as f32);
            *px = [r, g, b, 1.0];
        }
    });
    out
}

#[cfg(test)]
#[path = "steady_tests.rs"]
mod tests;
