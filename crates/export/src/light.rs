//! The brightness figures of an HDR10 (PQ) file: MaxCLL, the light of its brightest pixel, and MaxFALL, the
//! average light of its brightest picture (CTA-861.3), both of max(R, G, B) in cd/m².
//!
//! They are known only when every picture is encoded, but stand before the first one. So the encoder
//! writes [`PLACEHOLDER`] into the stream and the exporter puts the measured figures in its place in the
//! finished file, together with a mastering display bright enough for them.

use std::io::{Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicU32, Ordering};

use filmcraft_isobmff::{ByteSource, TrackKind};
use rayon::prelude::*;

/// Figures no real file has; without a zero byte, which a video stream may have to escape.
pub(crate) const PLACEHOLDER: (u16, u16) = (0x7a69, 0x6b73);

/// Largest index read, and how much of a picture is searched for its messages, which come first.
const MAX_INDEX: u64 = 256 << 20;
const MESSAGES: usize = 4096;

/// The light of the pictures measured so far.
#[derive(Debug, Default)]
pub(crate) struct LightLevel {
    /// In thousandths of a cd/m².
    brightest: AtomicU32,
    average: AtomicU32,
}

fn nits(signal: f32) -> f32 {
    filmcraft_color::pq_eotf(signal) * 10_000.0
}

/// Pixels of each signal level, in steps of a 10-bit full-range code.
type Levels = [u32; 1024];

impl LightLevel {
    fn add(&self, levels: &Levels) {
        let count: u64 = levels.iter().map(|n| u64::from(*n)).sum();
        let light = |code: usize| f64::from(nits(code as f32 / 1023.0));
        let brightest = levels.iter().rposition(|n| *n > 0).map_or(0.0, light);
        let sum: f64 = levels.iter().enumerate().filter(|(_, n)| **n > 0).map(|(code, n)| light(code) * f64::from(*n)).sum();
        self.brightest.fetch_max((brightest * 1000.0) as u32, Ordering::Relaxed);
        self.average.fetch_max((sum / count.max(1) as f64 * 1000.0) as u32, Ordering::Relaxed);
    }

    /// A picture as encoded R'G'B'.
    pub fn add_rgb(&self, rgb: &[f32]) {
        let levels = rgb.par_chunks(3 * 16_384).map(|part| {
            let mut n = [0; 1024];
            for [r, g, b] in part.as_chunks::<3>().0 {
                n[(r.max(*g).max(*b).clamp(0.0, 1.0) * 1023.0 + 0.5) as usize & 1023] += 1;
            }
            n
        });
        self.add(&levels.reduce(|| [0; 1024], sum));
    }

    /// A picture as P010 in BT.2020, limited range.
    pub fn add_p010(&self, picture: &[u16], w: usize, h: usize) {
        let (luma, chroma) = picture.split_at((w * h).min(picture.len()));
        let levels = luma.par_chunks(w.max(1) * 2).zip(chroma.par_chunks(w.max(1))).map(|(rows, pairs)| {
            let mut n = [0; 1024];
            // R' or B' above Y', in sixteenths of a full-range code
            let over: Vec<i32> = pairs
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[u, v]| {
                    let c = |code: &u16| f32::from(code >> 6) - 512.0;
                    let (b, r) = (1.8814 * c(u), 1.4746 * c(v));
                    // G' = Y' - (Kr (R' - Y') + Kb (B' - Y')) / Kg
                    (b.max(r).max((-0.2627 * r - 0.0593 * b) / 0.6780) * (1023.0 / 896.0 * 16.0)) as i32
                })
                .collect();
            for row in rows.chunks_exact(w) {
                for (pair, over) in row.as_chunks::<2>().0.iter().zip(&over) {
                    for y in pair {
                        // 1023 / 876 in 1/65536
                        let level = ((i32::from(y >> 6) - 64) * 76_533 / 4096 + over + 8) / 16;
                        n[level.clamp(0, 1023) as usize] += 1;
                    }
                }
            }
            n
        });
        self.add(&levels.reduce(|| [0; 1024], sum));
    }

    /// MaxCLL and MaxFALL, without a zero byte (see [`PLACEHOLDER`]): at most 1 cd/m² too high.
    pub fn figures(&self) -> (u16, u16) {
        let whole = |thousandths: &AtomicU32| {
            let n = thousandths.load(Ordering::Relaxed).div_ceil(1000).clamp(1, 10_000) as u16;
            if n & 0xff == 0 { n + 1 } else { n }
        };
        (whole(&self.brightest), whole(&self.average))
    }
}

fn sum(mut a: Levels, b: Levels) -> Levels {
    a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
    a
}

/// The peak of the mastering display, in its unit of 0.0001 cd/m²: what every export starts with, or the next
/// usual one that shows `max_cll`. A last byte of 0 would need escaping, like the placeholder's.
fn mastering_peak(max_cll: u16) -> u32 {
    let peak = [1000, 2000, 4000].into_iter().find(|p| u32::from(max_cll) <= p + 1).unwrap_or(10_000) * 10_000;
    if peak & 0xff == 0 { peak - 1 } else { peak }
}

/// Put `figures` in the place of the placeholders of a finished MP4 or QuickTime file.
pub(crate) fn write(file: &std::fs::File, (max_cll, max_fall): (u16, u16)) -> Result<(), String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let mp4 = filmcraft_isobmff::open(file).map_err(|e| text(&e))?;
    let swap = |from: (u16, u16)| [from.0.to_be_bytes(), from.1.to_be_bytes()].concat();
    let (old, new) = (swap(PLACEHOLDER), swap((max_cll, max_fall)));
    let peak = |p: u32| p.to_be_bytes();
    let (old_peak, new_peak) = (peak(10_000_000), peak(mastering_peak(max_cll)));
    let mut patches: Vec<(u64, Vec<u8>)> = Vec::new();
    // `at` its first byte, what stands before the figures, and what they are
    let mut find = |data: &[u8], at: u64, before: &[u8], skip: usize, from: &[u8], to: &[u8]| {
        for (i, w) in data.windows(before.len() + skip + from.len()).enumerate() {
            if w.starts_with(before) && w.ends_with(from) {
                patches.push((at + (i + before.len() + skip) as u64, to.to_vec()));
            }
        }
    };
    let mut head = [0; 8];
    file.read_at(mp4.moov_offset, &mut head).map_err(|e| text(&e))?;
    let len = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]])).min(MAX_INDEX);
    let mut moov = vec![0; len as usize];
    file.read_at(mp4.moov_offset, &mut moov).map_err(|e| text(&e))?;
    find(&moov, mp4.moov_offset, b"clli", 0, &old, &new);
    find(&moov, mp4.moov_offset, b"mdcv", 16, &old_peak, &new_peak);
    let samples = mp4.tracks.iter().filter(|t| t.kind == TrackKind::Video).flat_map(|t| t.sync_samples().iter().filter_map(|i| t.samples.get(*i as usize)));
    for s in samples {
        let mut start = vec![0; (s.size as usize).min(MESSAGES)];
        file.read_at(s.offset, &mut start).map_err(|e| text(&e))?;
        // H.264 / H.265 messages 144 and 137, AV1 metadata 1 and 2
        find(&start, s.offset, &[144, 4], 0, &old, &new);
        find(&start, s.offset, &[137, 24], 16, &old_peak, &new_peak);
        find(&start, s.offset, &[1], 0, &old, &new);
    }
    let mut out = file;
    for (at, bytes) in patches {
        out.seek(SeekFrom::Start(at)).and_then(|_| out.write_all(&bytes)).map_err(|e| text(&e))?;
    }
    out.flush().map_err(|e| text(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brightest_pixel_and_the_average_of_the_brightest_picture() {
        let signal = |n: f32| filmcraft_color::pq_inverse_eotf(n / 10_000.0);
        let (w, h) = (64, 64);
        // a tenth of the picture is a red of 600 cd/m², the rest a grey of 20
        let picture = |bright: f32| -> Vec<f32> {
            (0..w * h).flat_map(|i| if i % 64 < 8 { [signal(bright), signal(5.0), signal(1.0)] } else { [signal(20.0); 3] }).collect()
        };
        let (floats, planes) = (LightLevel::default(), LightLevel::default());
        for bright in [600.0, 100.0] {
            let rgb = picture(bright);
            floats.add_rgb(&rgb);
            planes.add_p010(&crate::convert::rgbf_to_p010(&rgb, w, h).unwrap(), w, h);
        }
        for light in [floats, planes] {
            let (cll, fall) = light.figures();
            assert!((595..=606).contains(&cll) && (91..=95).contains(&fall), "{cll} {fall}");
        }
        assert_eq!([500, 1000, 1001, 1500, 3000, 9000].map(|n| mastering_peak(n).div_ceil(10_000)), [1000, 1000, 1000, 2000, 4000, 10_000]);
    }
}
