//! Holding the view steady with the camera's gyro data.

use crate::math::Quat;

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

/// The camera's attitude through a recording: body to world, the world's Z up.
#[derive(Debug, Default)]
pub struct Attitude {
    /// Seconds from the first picture, in order, and the attitude then.
    pub readings: Vec<(f64, Quat)>,
}

impl Attitude {
    pub fn new(readings: Vec<(f64, Quat)>) -> Self {
        Self { readings }
    }

    /// The rotation from what the view holds on to, to the camera body at `seconds`.
    pub fn body_from_held(&self, _seconds: f64, _steady: Steady, _strength: f64) -> Quat {
        Quat::IDENTITY
    }
}
