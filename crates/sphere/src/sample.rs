//! What a direction shows: the points in both lenses' pictures and their shares. The graphics chip's
//! shader does the same sums, and tests hold it to these.
//!
//! [`lens_samples`] is the reference. [`gpu_params`] packs a rig and its stitch for the graphics
//! chip, [`lens_samples_packed`] does the sums from that alone in 32 bits, and [`LENS_WGSL`] is the
//! same line by line as a shader function.

use std::f64::consts::{PI, TAU};

use crate::math::Vec3;
use crate::stitch::COLUMNS;
use crate::{BACK, FRONT, Rig, Stitch};

/// One lens's part of a direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LensSample {
    /// In the lens's square picture, as shares of its side.
    pub at: [f64; 2],
    /// 0..=1; the two lenses' shares add up to 1 wherever one of them sees the direction.
    pub share: f64,
    /// What the linear colour is multiplied by.
    pub gain: [f32; 3],
}

/// Half the width of the join at softness 0, and what softness 1 adds.
const SHARP: f64 = 0.2 * PI / 180.0;
const SOFT: f64 = 4.0 * PI / 180.0;
/// How much `distance` 1 adds to the shift: with the lenses 2.5 cm apart, from far away to 70 cm.
const NEARER: f64 = PI / 180.0;
/// How far into a lens's own half the shift and the gains fade out.
const SHIFT_REACH: f64 = 25.0 * PI / 180.0;
const GAIN_REACH: f64 = 75.0 * PI / 180.0;
/// A lens fades out this far before the end of its usable angle.
pub(crate) const EDGE: f64 = 1.5 * PI / 180.0;
/// The darkest edge that is still brightened fully.
pub(crate) const DARKEST: f64 = 0.2;

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Both lenses' parts of a direction of the camera body, back first. `softness` (0..=1) is the width
/// of the join, `distance` (-1..=1) moves it for things farther (below 0) or nearer than measured.
///
/// The shift and the gains of the join fade out towards the middle of each lens, so that nothing
/// steps there.
pub fn lens_samples(rig: &Rig, stitch: &Stitch, body: Vec3, softness: f64, distance: f64) -> [LensSample; 2] {
    let d = body.normalized();
    let column = stitch.at(d.z.atan2(d.x));
    // how far into the front half
    let ahead = d.y.clamp(-1.0, 1.0).asin() - f64::from(column.seam);
    let half = SHARP + SOFT * softness.clamp(0.0, 1.0);
    let front = smooth(ahead / half * 0.5 + 0.5);
    let shift = f64::from(column.shift) + distance.clamp(-1.0, 1.0) * NEARER;
    let joined = [1.0 - front, front];
    let mut edges = [0.0_f64; 2];
    let mut out: [LensSample; 2] = std::array::from_fn(|i| {
        let lens = &rig.lenses[i];
        let inside = if i == FRONT { ahead } else { -ahead };
        let p = stitch.align[i].rotate(lens.from_body.rotate(d));
        let across = p.x.hypot(p.y);
        let theta = (across.atan2(p.z) + shift * (1.0 - smooth(inside / SHIFT_REACH))).max(0.0);
        edges[i] = smooth((lens.max_theta - theta) / EDGE);
        let r = lens.radius(theta) / across.max(1e-9);
        let t2 = (theta / lens.max_theta).powi(2);
        let [a, b, c] = stitch.falloff[i].map(f64::from);
        let lost: f64 = (1.0 + t2 * (a + t2 * (b + t2 * c))).max(DARKEST);
        let near = 1.0 - smooth(inside / GAIN_REACH);
        LensSample {
            at: lens.place(r * p.x, r * p.y),
            share: joined[i] * edges[i],
            gain: column.gain[i].map(|g| ((1.0 + (f64::from(g) - 1.0) * near) / lost) as f32),
        }
    });
    // where the join leaves only a lens that ends there, the other one takes over
    if out[BACK].share + out[FRONT].share < 1e-4 {
        out[BACK].share = edges[BACK];
        out[FRONT].share = edges[FRONT];
    }
    let sum = (out[BACK].share + out[FRONT].share).max(1e-9);
    out[BACK].share /= sum;
    out[FRONT].share /= sum;
    out
}

/// Entries of [`gpu_params`] for each lens, the back one first.
pub const LENS_ENTRIES: usize = 6;
/// Entries of [`gpu_params`] for each column, after the lenses.
pub const COLUMN_ENTRIES: usize = 2;
/// How many entries [`gpu_params`] makes.
pub const GPU_ENTRIES: usize = 2 * LENS_ENTRIES + COLUMN_ENTRIES * COLUMNS;

/// A rig and its stitch for the graphics chip, as `array<vec4<f32>>` (16.6 KB, so that it also fits a
/// uniform buffer). It changes only with the clip and its measurement; softness and distance go with
/// each picture.
///
/// | Entries | x | y | z | w |
/// |---|---|---|---|---|
/// | `6 * lens + 0` | body to lens axes, row X | | | middle x |
/// | `6 * lens + 1` | row Y | | | middle y |
/// | `6 * lens + 2` | row Z (the axis) | | | usable angle |
/// | `6 * lens + 3` | focal x | focal y | k0 | k1 |
/// | `6 * lens + 4` | k2 | k3 | k4 | tangential a |
/// | `6 * lens + 5` | falloff a | b | c | tangential b |
/// | `12 + 2 * column + 0` | shift | seam | back gain red | green |
/// | `12 + 2 * column + 1` | back gain blue | front gain red | green | blue |
///
/// Lens 0 is the back one, whose picture is the left half of a dual fisheye frame. The turn that
/// aligns the lenses is already in the rows.
pub fn gpu_params(rig: &Rig, stitch: &Stitch) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(GPU_ENTRIES);
    for (i, lens) in rig.lenses.iter().enumerate() {
        let rows = (stitch.align[i] * lens.from_body).rows();
        let k = lens.k.map(|k| k as f32);
        let ends = [lens.center[0], lens.center[1], lens.max_theta];
        out.extend(rows.iter().zip(ends).map(|(row, end)| [row.x as f32, row.y as f32, row.z as f32, end as f32]));
        out.push([lens.focal[0] as f32, lens.focal[1] as f32, k[0], k[1]]);
        out.push([k[2], k[3], k[4], lens.tangential[0] as f32]);
        let [a, b, c] = stitch.falloff[i];
        out.push([a, b, c, lens.tangential[1] as f32]);
    }
    for i in 0..COLUMNS {
        let c = stitch.at((i as f64 + 0.5) / COLUMNS as f64 * TAU);
        let [back, front] = c.gain;
        out.push([c.shift, c.seam, back[0], back[1]]);
        out.push([back[2], front[0], front[1], front[2]]);
    }
    out
}

/// [`LensSample`] in 32 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PackedSample {
    pub at: [f32; 2],
    pub share: f32,
    pub gain: [f32; 3],
}

/// The shader function `lens_parts`: [`lens_samples_packed`] line by line. The shader that includes it
/// declares `var<storage, read> sphere: array<vec4<f32>>` (or a uniform array of [`GPU_ENTRIES`])
/// holding [`gpu_params`].
pub const LENS_WGSL: &str = include_str!("lens.wgsl");

fn smooth32(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// What [`lens_samples`] does, from [`gpu_params`] alone and in 32 bits, as the shader does it. `d` has
/// unit length.
pub fn lens_samples_packed(sphere: &[[f32; 4]], d: [f32; 3], softness: f32, distance: f32) -> [PackedSample; 2] {
    const COUNT: f32 = COLUMNS as f32;
    // atan2 of nothing is undefined in a shader
    let around = if d[0].abs() + d[2].abs() > 1e-7 { d[2].atan2(d[0]) } else { 0.0 };
    let place = around / std::f32::consts::TAU * COUNT + COUNT - 0.5;
    let left = place.floor();
    let u = place - left;
    let i0 = 12 + 2 * (left as usize % COLUMNS);
    let i1 = 12 + 2 * ((left as usize + 1) % COLUMNS);
    let c0: [f32; 4] = std::array::from_fn(|j| sphere[i0][j] + (sphere[i1][j] - sphere[i0][j]) * u);
    let c1: [f32; 4] = std::array::from_fn(|j| sphere[i0 + 1][j] + (sphere[i1 + 1][j] - sphere[i0 + 1][j]) * u);
    let gains = [[c0[2], c0[3], c1[0]], [c1[1], c1[2], c1[3]]];
    let ahead = d[1].clamp(-1.0, 1.0).asin() - c0[1];
    let half = SHARP as f32 + SOFT as f32 * softness.clamp(0.0, 1.0);
    let front = smooth32(ahead / half * 0.5 + 0.5);
    let joined = [1.0 - front, front];
    let shift = c0[0] + distance.clamp(-1.0, 1.0) * NEARER as f32;
    let mut edges = [0.0_f32; 2];
    let mut out = [PackedSample::default(); 2];
    for i in 0..2 {
        let l = 6 * i;
        let [x, y, z] = [0, 1, 2].map(|j| sphere[l + j][0] * d[0] + sphere[l + j][1] * d[1] + sphere[l + j][2] * d[2]);
        let (middle, limit) = ([sphere[l][3], sphere[l + 1][3]], sphere[l + 2][3]);
        let inside = if i == 1 { ahead } else { -ahead };
        let across = (x * x + y * y).sqrt().max(1e-7);
        let theta = (across.atan2(z) + shift * (1.0 - smooth32(inside / SHIFT_REACH as f32))).max(0.0);
        edges[i] = smooth32((limit - theta) / EDGE as f32);
        let t2 = theta * theta;
        let (k, m) = (sphere[l + 3], sphere[l + 4]);
        let r = theta * (1.0 + t2 * (k[2] + t2 * (k[3] + t2 * (m[0] + t2 * (m[1] + t2 * m[2]))))) / across;
        let f = sphere[l + 5];
        let (x, y) = (r * x, r * y);
        let q = x * x + y * y;
        let across = 2.0 * m[3] * x * y + f[3] * (q + 2.0 * x * x);
        let down = m[3] * (q + 2.0 * y * y) + 2.0 * f[3] * x * y;
        out[i].at = [middle[0] + k[0] * (x + across), middle[1] + k[1] * (y + down)];
        out[i].share = joined[i] * edges[i];
        let s2 = t2 / (limit * limit);
        let lost = (1.0 + s2 * (f[0] + s2 * (f[1] + s2 * f[2]))).max(DARKEST as f32);
        let near = 1.0 - smooth32(inside / GAIN_REACH as f32);
        out[i].gain = gains[i].map(|g| (1.0 + (g - 1.0) * near) / lost);
    }
    if out[0].share + out[1].share < 1e-4 {
        out[0].share = edges[0];
        out[1].share = edges[1];
    }
    let sum = (out[0].share + out[1].share).max(1e-9);
    out[0].share /= sum;
    out[1].share /= sum;
    out
}

/// The point of an equirect frame that shows a direction, as shares of its width and height.
pub fn equirect_at(body: Vec3) -> [f64; 2] {
    let d = body.normalized();
    [d.x.atan2(d.y) / TAU + 0.5, 0.5 - d.z.clamp(-1.0, 1.0).asin() / PI]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Quat;
    use crate::stitch::Column;
    use crate::testing;

    fn stitch() -> Stitch {
        let columns = (0..COLUMNS).map(|i| (i as f64 + 0.5) / COLUMNS as f64 * TAU);
        Stitch {
            measured: true,
            align: [Quat::about(Vec3::X, 0.01), Quat::about(Vec3::Y, -0.008)],
            falloff: [[0.02, -0.05, -0.3], [0.0, 0.0, -0.25]],
            axes: None,
            columns: columns
                .map(|a| Column {
                    shift: 0.01 + 0.01 * a.sin() as f32,
                    seam: 0.04 * (a * 3.0).cos() as f32,
                    gain: [[1.1, 1.0, 0.9 + 0.05 * a.cos() as f32], [0.9, 1.0, 1.1]],
                })
                .collect(),
        }
    }

    fn directions() -> impl Iterator<Item = Vec3> {
        // evenly over the sphere, then densely around the join, then the axes
        let sphere = (0..20_000).map(|i| {
            let y = 1.0 - (f64::from(i) + 0.5) / 10_000.0;
            let a = f64::from(i) * 2.399_963;
            Vec3::new((1.0 - y * y).sqrt() * a.cos(), y, (1.0 - y * y).sqrt() * a.sin())
        });
        let join = (0..20_000).map(|i| {
            let (a, up) = (f64::from(i) * 0.013, (f64::from(i) * 0.618).fract() * 0.3 - 0.15);
            Vec3::new(a.cos() * f64::cos(up), f64::sin(up), a.sin() * f64::cos(up))
        });
        sphere.chain(join).chain([Vec3::Y, Vec3::Y * -1.0, Vec3::X, Vec3::Z])
    }

    #[test]
    fn the_packed_sums_agree() {
        let mut rig = testing::rig();
        rig.lenses[0].tangential = [-0.0006, 0.0011];
        let stitch = stitch();
        let packed = gpu_params(&rig, &stitch);
        assert_eq!(packed.len(), GPU_ENTRIES);
        let mut worst = [0.0_f64; 3];
        for (softness, distance) in [(0.0, 0.0), (0.5, 0.7), (1.0, -1.0)] {
            for d in directions() {
                let a = lens_samples(&rig, &stitch, d, softness, distance);
                let b = lens_samples_packed(&packed, [d.x as f32, d.y as f32, d.z as f32], softness as f32, distance as f32);
                for (a, b) in a.iter().zip(&b) {
                    worst[1] = worst[1].max((a.share - f64::from(b.share)).abs());
                    if a.share > 0.0 {
                        worst[0] = worst[0].max((a.at[0] - f64::from(b.at[0])).hypot(a.at[1] - f64::from(b.at[1])));
                        worst[2] = worst[2].max(f64::from((a.gain[2] - b.gain[2]).abs()));
                    }
                }
            }
        }
        println!("32-bit sums are off by {:.4} px at 3840, share {:.5}, gain {:.6}", worst[0] * 3840.0, worst[1], worst[2]);
        assert!(worst[0] * 3840.0 < 0.02 && worst[1] < 1e-3 && worst[2] < 1e-4, "{worst:?}");
    }

    #[test]
    fn every_direction_is_shown_without_steps() {
        let rig = testing::rig();
        let stitch = stitch();
        for softness in [0.0, 1.0] {
            for d in directions() {
                let parts = lens_samples(&rig, &stitch, d, softness, 0.0);
                assert!((parts[0].share + parts[1].share - 1.0).abs() < 1e-9, "{d:?}: {parts:?}");
                for (part, lens) in parts.iter().zip(&rig.lenses) {
                    let r = (part.at[0] - lens.center[0]).hypot(part.at[1] - lens.center[1]);
                    assert!(part.share == 0.0 || r <= lens.radius(lens.max_theta) * lens.focal[0] + 1e-9);
                }
            }
        }
        // along a line from one axis to the other
        let along = |i: i32| {
            let a = f64::from(i) * PI / 100_000.0;
            lens_samples(&rig, &stitch, Vec3::new(a.sin() * 0.6, a.cos(), a.sin() * 0.8), 0.3, 0.5)
        };
        for i in 1..100_000 {
            for (a, b) in along(i - 1).iter().zip(&along(i)) {
                let hidden = a.share == 0.0 && b.share == 0.0;
                assert!(
                    hidden || (a.share - b.share).abs() < 2e-3 && (a.gain[0] - b.gain[0]).abs() < 1e-3 && (a.at[0] - b.at[0]).abs() < 1e-4,
                    "at {i}: {a:?} {b:?}"
                );
            }
        }
    }
}
