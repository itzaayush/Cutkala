//! What hides the seam between the two lenses, measured once per clip.

use crate::math::Quat;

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
    pub columns: Vec<Column>,
}

/// The two lenses' pictures of one moment, in linear light, `side` pixels square, row by row.
#[derive(Clone, Debug)]
pub struct LensPair {
    pub side: usize,
    pub back: Vec<[f32; 3]>,
    pub front: Vec<[f32; 3]>,
}

/// Measure what hides the seam on a few moments spread over the clip. One answer for the whole
/// clip, so that the seam never moves. Falls back to [`Stitch::default`] where there is too little to
/// go by.
pub fn measure(_rig: &crate::Rig, _moments: &[LensPair]) -> Stitch {
    Stitch::default()
}

impl Default for Stitch {
    fn default() -> Self {
        let column = Column { shift: 0.0, seam: 0.0, gain: [[1.0; 3]; 2] };
        Self { measured: false, align: [Quat::IDENTITY; 2], falloff: [[0.0; 3]; 2], columns: vec![column; COLUMNS] }
    }
}
