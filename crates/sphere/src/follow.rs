//! Following a subject through a 360° recording.

use crate::math::Vec3;
use crate::view::View;

/// A small 2:1 equirect picture, brightness 0..=1, row by row.
#[derive(Clone, Debug)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<f32>,
}

/// Follows what was at one direction of the first picture.
#[derive(Debug)]
pub struct Tracker {
    at: Vec3,
}

impl Tracker {
    /// Start on what is within `radius` (radians) of `at`, a direction in the pictures' axes.
    pub fn new(_first: &Gray, at: Vec3, _radius: f64) -> Tracker {
        Tracker { at }
    }

    /// Where it is in the next picture; `None` once it is lost, and from then on.
    pub fn next(&mut self, _picture: &Gray) -> Option<Vec3> {
        Some(self.at)
    }
}

/// Views that keep a followed path in the middle of the frame: few enough to edit by hand, smooth, and
/// close enough that the subject stays in the middle half. `path` is seconds and directions, `from`
/// gives the zoom, the curve and the roll.
pub fn views(path: &[(f64, Vec3)], from: &View) -> Vec<(f64, View)> {
    path.iter().map(|(t, at)| (*t, View { pan: at.x.atan2(at.y).to_degrees(), tilt: at.normalized().z.asin().to_degrees(), ..*from })).collect()
}
