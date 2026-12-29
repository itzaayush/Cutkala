//! Beats of the music a clip plays (`beats.*` commands), found by listening to it.

use filmcraft_time::Tick;
use serde::{Deserialize, Serialize};

use crate::TrackItem;

/// One beat.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    /// Media time.
    pub at: Tick,
    /// Its place in the bar, 0 for the first.
    pub place: u8,
    /// How clearly it is heard, 0 to 1.
    pub strength: f32,
}

/// The beats of a clip, and which of them are shown and cut at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClipBeats {
    pub beats: Vec<Beat>,
    pub bpm: f64,
    /// Every beat (1), every second one (2) or the first of every bar (4).
    pub every: u8,
    /// 100: every beat of the row, also where hardly anything is heard; 0: only the clearest.
    pub sensitivity: f32,
}

impl Default for ClipBeats {
    fn default() -> Self {
        Self { beats: Vec::new(), bpm: 0.0, every: 1, sensitivity: 70.0 }
    }
}

impl ClipBeats {
    /// The chosen beats.
    pub fn shown(&self) -> impl Iterator<Item = &Beat> {
        let least = ((100.0 - self.sensitivity.clamp(0.0, 100.0)) / 100.0).powf(1.5);
        let every = self.every.clamp(1, 4);
        self.beats.iter().filter(move |b| b.place.is_multiple_of(every) && b.strength >= least)
    }
}

impl TrackItem {
    /// The chosen beats the clip plays: timeline time, and whether a bar begins there.
    pub fn beat_times(&self) -> Vec<(Tick, bool)> {
        let Some(beats) = self.beats.as_deref().filter(|_| self.frame_hold.is_none() && self.speed.abs() > 1e-9) else { return Vec::new() };
        let from = self.source_in;
        let length = self.duration.0 as f64 * self.speed.abs();
        let mut out: Vec<(Tick, bool)> = beats
            .shown()
            .filter_map(|b| {
                let into = (b.at - from).0 as f64;
                let into = if self.reverse { length - into } else { into };
                (0.0..length).contains(&into).then(|| (self.start + Tick((into / self.speed.abs()).round() as i64), b.place == 0))
            })
            .collect();
        out.sort_by_key(|b| b.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_of_beats() {
        let beats = (0..8).map(|i| Beat { at: Tick(i), place: (i % 4) as u8, strength: if i < 4 { 0.2 } else { 1.0 } }).collect();
        let mut b = ClipBeats { beats, sensitivity: 100.0, ..ClipBeats::default() };
        let count = |b: &ClipBeats| b.shown().count();
        assert_eq!(count(&b), 8);
        b.every = 2;
        assert_eq!(count(&b), 4);
        b.every = 4;
        assert_eq!(count(&b), 2);
        b.sensitivity = 30.0;
        assert_eq!(count(&b), 1, "the quiet part is left out");
    }
}
