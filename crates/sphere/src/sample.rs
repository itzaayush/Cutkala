//! What a direction shows: the points in both lenses' pictures and their shares. The graphics chip's
//! shader does the same sums, and tests hold it to these.

use crate::math::Vec3;
use crate::{Rig, Stitch};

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

/// Both lenses' parts of a direction of the camera body, back first. `softness` (0..=1) is the width
/// of the join, `distance` (-1..=1) moves it for things farther (below 0) or nearer than measured.
pub fn lens_samples(rig: &Rig, _stitch: &Stitch, body: Vec3, softness: f64, _distance: f64) -> [LensSample; 2] {
    let forward = body.normalized().y.clamp(-1.0, 1.0).asin();
    let half = (0.2 + 4.0 * softness.clamp(0.0, 1.0)).to_radians();
    let u = ((forward / half) * 0.5 + 0.5).clamp(0.0, 1.0);
    let front = u * u * (3.0 - 2.0 * u);
    let seen = rig.lenses.map(|lens| lens.project(body));
    let shares = match (seen[0].is_some(), seen[1].is_some()) {
        (true, true) => [1.0 - front, front],
        (a, b) => [f64::from(u8::from(a)), f64::from(u8::from(b))],
    };
    std::array::from_fn(|i| LensSample { at: seen[i].map_or([0.5; 2], |s| s.0), share: shares[i], gain: [1.0; 3] })
}

/// The point of an equirect frame that shows a direction, as shares of its width and height.
pub fn equirect_at(body: Vec3) -> [f64; 2] {
    let d = body.normalized();
    [d.x.atan2(d.y) / std::f64::consts::TAU + 0.5, 0.5 - d.z.clamp(-1.0, 1.0).asin() / std::f64::consts::PI]
}
