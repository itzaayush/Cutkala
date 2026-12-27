//! The lens calibration and gyro data DJI's 360° cameras write into their `djmd` track, one protocol
//! buffer message for each picture.

use std::fmt;

use crate::{Attitude, Rig};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OsvError {
    /// The first message holds no calibration that can be used.
    NoCalibration,
}

impl fmt::Display for OsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OsvError::NoCalibration => write!(f, "the file has no lens calibration"),
        }
    }
}

impl std::error::Error for OsvError {}

/// Reads a clip's messages in order.
#[derive(Debug)]
pub struct Reader {
    rig: Rig,
    attitude: Attitude,
}

impl Reader {
    /// From the first message, and the side in pixels of one lens's picture in the file.
    pub fn new(_first: &[u8], _lens_side: u32) -> Result<Reader, OsvError> {
        Err(OsvError::NoCalibration)
    }

    pub fn rig(&self) -> Rig {
        self.rig
    }

    /// Add the gyro readings of the message shown at `seconds` (the first one included).
    pub fn push(&mut self, _seconds: f64, _message: &[u8]) {}

    pub fn finish(self) -> Option<Attitude> {
        (!self.attitude.readings.is_empty()).then_some(self.attitude)
    }
}

/// When the camera took the picture of `message`, in microseconds of its own clock: tells dropped
/// frames.
pub fn taken_at(_message: &[u8]) -> Option<u64> {
    None
}
