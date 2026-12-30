//! The device as it reports itself, and what follows from that. No model is named here: a tablet
//! nobody has tried gets its limits the same way.

/// What the host can tell of the device, and do on it. A computer leaves everything empty.
#[derive(Default)]
pub struct Host {
    /// Maker, model, system, chip and memory, in one line.
    pub about: String,
    /// How hot it is: Android's `PowerManager` thermal status, 0 (cool) to 6 (shutting down).
    pub heat: Option<Box<dyn Fn() -> i32>>,
    /// Battery charge in percent.
    pub battery: Option<Box<dyn Fn() -> i32>>,
    /// The rates the screen can show at.
    pub screen_rates: Vec<f32>,
    /// Ask the screen for this many pictures a second (0: as it likes).
    pub screen_rate: Option<Box<dyn Fn(f32)>>,
    /// Hand a file to an app the user chooses.
    pub share: Option<Box<dyn Fn(&str)>>,
}

/// What gives way as the device warms up, in this order: the interface's screen rate, then the
/// preview, then the work in the background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ease {
    #[default]
    Nothing,
    ScreenRate,
    Preview,
    Background,
}

impl Ease {
    pub fn at(heat: i32) -> Self {
        match heat {
            ..=0 => Self::Nothing,
            1 => Self::ScreenRate,
            2 => Self::Preview,
            _ => Self::Background,
        }
    }

    /// The line that tells the user, when something gave way.
    pub fn says(self) -> Option<&'static str> {
        match self {
            Self::Nothing | Self::ScreenRate => None,
            Self::Preview => Some(tl!("The device is warm: the preview is a little coarser until it cools down. Exports keep their quality.")),
            Self::Background => Some(tl!("The device is hot: the preview is coarser and background work waits. Exports keep their quality.")),
        }
    }
}

/// The rates left while the device is warm: 60 Hz and less.
pub fn calm(rates: &[f32]) -> Vec<f32> {
    rates.iter().copied().filter(|r| *r <= 61.0).collect()
}

/// The screen rate that shows every picture of a timeline equally long: the highest multiple of its
/// rate the screen has. 0 when none fits.
pub fn screen_rate(timeline: f64, rates: &[f32]) -> f32 {
    rates
        .iter()
        .copied()
        .filter(|r| {
            let times = f64::from(*r) / timeline;
            timeline > 0.0 && times > 0.9 && (times - times.round()).abs() < 0.02 * times
        })
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warmer_it_gets_the_more_gives_way() {
        assert_eq!([0, 1, 2, 3, 6].map(Ease::at), [Ease::Nothing, Ease::ScreenRate, Ease::Preview, Ease::Background, Ease::Background]);
        assert!(Ease::Preview.says().is_some() && Ease::Nothing.says().is_none());
    }

    /// The Pad's 144 Hz would show some pictures of a 30 fps timeline longer than others.
    #[test]
    fn the_screen_rate_divides_evenly() {
        assert_eq!(screen_rate(30.0, &[60.0, 90.0, 120.0, 144.0]), 120.0);
        assert_eq!(screen_rate(24.0, &[60.0, 120.0, 144.0]), 144.0);
        assert_eq!(screen_rate(30_000.0 / 1001.0, &[59.94, 60.0, 144.0]), 60.0);
        assert_eq!(screen_rate(25.0, &[60.0]), 0.0);
        assert_eq!(screen_rate(0.0, &[60.0]), 0.0);
        assert_eq!(screen_rate(30.0, &calm(&[60.0, 90.0, 120.0, 144.0])), 60.0);
    }
}