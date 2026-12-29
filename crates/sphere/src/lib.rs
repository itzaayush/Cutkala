//! 360° pictures: how a frame covers the sphere, the camera that looks around in it, and what keeps
//! it steady and seamless. Pure maths, shared by the processor's and the graphics chip's renderers.
//!
//! **Pictures.** A 360° frame is either [`Layout::Equirect`] (2:1, the middle column looks forward)
//! or [`Layout::DualFisheye`]: the two lenses' square pictures side by side, the back lens (DJI's
//! first video track) on the left and the front lens on the right, as DJI's `.LRF` copies hold them.
//! Points in a picture are shares of its width and height, so a light copy and its original use the
//! same numbers.
//!
//! **Axes.** Camera body, view and world are right-handed with X right, Y forward and Z up. The
//! front lens looks along +Y of the body. A lens has X right, Y down and Z along its axis.
//!
//! The lens model, file format and stabilisation follow OpenOSV (<https://github.com/Kemerd/OpenOSV>,
//! Apache-2.0), rewritten in Rust; the presets and stitching weights are our own.

pub mod axes;
pub mod follow;
pub mod insv;
pub mod math;
pub mod osv;
pub mod sample;
pub mod steady;
pub mod stitch;
#[cfg(test)]
mod testing;
pub mod view;

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

pub use math::{Quat, Vec3};
pub use steady::{Attitude, Axes, Steady};
pub use stitch::Stitch;
pub use view::{Look, View};

/// How a frame covers the sphere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Layout {
    Equirect,
    DualFisheye,
}

/// The place of each lens in [`Rig::lenses`], and of its picture in a dual fisheye frame.
pub const BACK: usize = 0;
pub const FRONT: usize = 1;

/// One lens (Kannala-Brandt with five terms, and two for a lens that sits askew).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    /// The axis in the lens's square picture, as shares of its side.
    pub center: [f64; 2],
    /// Focal lengths as shares of the side: `r = focal * theta * (1 + k0 θ² + k1 θ⁴ + …)`.
    pub focal: [f64; 2],
    pub k: [f64; 5],
    /// What a lens that sits slightly askew adds to a point `(x, y)` of the plane, before the focal
    /// lengths: `2 a x y + b (r² + 2 x²)` and `a (r² + 2 y²) + 2 b x y`.
    pub tangential: [f64; 2],
    /// Body to lens axes.
    pub from_body: Quat,
    /// The angle from the axis up to which the picture is usable, in radians.
    pub max_theta: f64,
}

/// A 360° camera: its two lenses, back first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rig {
    pub lenses: [Lens; 2],
}

impl Rig {
    /// Two evenly spaced lenses back to back, as wide as DJI's: for pictures whose file doesn't
    /// describe the camera's own.
    pub fn nominal() -> Rig {
        let upright = Quat::about(Vec3::X, std::f64::consts::FRAC_PI_2);
        let lens = |from_body| Lens { center: [0.5; 2], focal: [0.2765; 2], k: [0.0; 5], tangential: [0.0; 2], from_body, max_theta: 97f64.to_radians() };
        Rig { lenses: [lens(upright * Quat::about(Vec3::Z, std::f64::consts::PI)), lens(upright)] }
    }
}

impl Lens {
    /// Where the lens sees a direction of the body: the point in its picture (shares of the side)
    /// and the angle from its axis. `None` beyond [`Lens::max_theta`].
    pub fn project(&self, body: Vec3) -> Option<([f64; 2], f64)> {
        let d = self.from_body.rotate(body);
        let across = d.x.hypot(d.y);
        let theta = across.atan2(d.z);
        if theta > self.max_theta {
            return None;
        }
        let r = self.radius(theta);
        let (cos, sin) = if across > 1e-12 { (d.x / across, d.y / across) } else { (0.0, 0.0) };
        Some((self.place(r * cos, r * sin), theta))
    }

    /// Where a point of the plane, in focal lengths from the axis, is in the picture.
    pub fn place(&self, x: f64, y: f64) -> [f64; 2] {
        let ([a, b], q) = (self.tangential, x * x + y * y);
        let (across, down) = (2.0 * a * x * y + b * (q + 2.0 * x * x), a * (q + 2.0 * y * y) + 2.0 * b * x * y);
        [self.center[0] + self.focal[0] * (x + across), self.center[1] + self.focal[1] * (y + down)]
    }

    /// The distance from the axis at `theta`, before the focal length.
    pub fn radius(&self, theta: f64) -> f64 {
        let t2 = theta * theta;
        theta * self.k.iter().rev().fold(0.0, |sum, k| (sum + k) * t2).mul_add(1.0, 1.0)
    }
}

/// What a 360° source knows besides its pictures. Shared by every clip made of it.
#[derive(Debug)]
pub struct Sphere {
    pub layout: Layout,
    /// The lenses of a dual fisheye source.
    pub rig: Option<Rig>,
    /// The camera's own attitude through the recording, when the file has it.
    pub attitude: Option<Attitude>,
    /// What was measured on the clip to hide the seam: starts as [`Stitch::default`], and is
    /// replaced once the measurement is done.
    stitch: RwLock<Arc<Stitch>>,
}

impl Sphere {
    pub fn new(layout: Layout, rig: Option<Rig>, attitude: Option<Attitude>) -> Self {
        Self { layout, rig, attitude, stitch: RwLock::default() }
    }

    pub fn stitch(&self) -> Arc<Stitch> {
        self.stitch.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_stitch(&self, stitch: Stitch) {
        *self.stitch.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(stitch);
    }

    /// The rotation from the view's axes to the camera body's at `seconds` of the recording: `view`,
    /// held steady as `steady` asks (`strength` 0..=1 for [`Steady::Smooth`]).
    pub fn body_from_view(&self, view: &View, seconds: f64, steady: Steady, strength: f64) -> Quat {
        let held = self.attitude.as_ref().map_or(Quat::IDENTITY, |a| a.body_from_held(seconds, steady, strength));
        held * view.rotation()
    }
}
