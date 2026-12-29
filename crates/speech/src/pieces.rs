//! Where a recording is cut for the recogniser, which hears at most 30 seconds at a time: in pauses,
//! with long silences left out.

use craft_asr::transcribe::vad;

/// Samples per level (10 ms).
const FRAME: usize = craft_asr::transcribe::SAMPLE_RATE as usize / 100;
/// What is quieter than this (dBFS) is never speech, however quiet the rest is.
const SILENCE: f32 = -58.0;
/// Shorter pauses stay inside a stretch of sound.
const PAUSE: usize = 30;
/// Sound kept around a stretch, for quiet first and last consonants.
const MARGIN: usize = 25;

/// Parts of `audio` in samples, `most` long at the longest, in order and apart from each other.
pub fn split(audio: &[f32], most: usize) -> Vec<(usize, usize)> {
    let db = vad::frame_db(audio);
    let most = (most / FRAME).max(100);
    let limit = vad::threshold(&db).min(SILENCE);
    let mut stretches: Vec<(usize, usize)> = Vec::new();
    for (i, level) in db.iter().enumerate() {
        if *level <= limit {
            continue;
        }
        match stretches.last_mut() {
            Some(last) if i - last.1 <= PAUSE => last.1 = i + 1,
            _ => stretches.push((i, i + 1)),
        }
    }
    // a click is no speech
    stretches.retain(|(a, b)| b - a >= 5);
    let mut parts: Vec<(usize, usize)> = Vec::new();
    for (a, b) in stretches {
        let (mut a, b) = (a.saturating_sub(MARGIN), (b + MARGIN).min(db.len()));
        if let Some(last) = parts.last_mut() {
            a = a.max(last.1);
            let gap = a - last.1;
            if b - last.0 <= most && (gap < 200 || gap < 800 && last.1 - last.0 < 1500) {
                last.1 = b;
                continue;
            }
        }
        while b - a > most {
            let cut = quietest(&db, a + most * 6 / 10, a + most);
            parts.push((a, cut));
            a = cut;
        }
        if b > a {
            parts.push((a, b));
        }
    }
    parts.into_iter().map(|(a, b)| (a * FRAME, (b * FRAME).min(audio.len()))).filter(|(a, b)| a < b).collect()
}

/// The middle of the quietest fifth of a second from `from` to `to`.
fn quietest(db: &[f32], from: usize, to: usize) -> usize {
    const WIDTH: usize = 20;
    let to = to.min(db.len());
    let level = |i: usize| db[i..i + WIDTH].iter().map(|v| v.max(-100.0)).sum::<f32>();
    (from..to.saturating_sub(WIDTH)).min_by(|a, b| level(*a).total_cmp(&level(*b))).map_or(to, |i| i + WIDTH / 2)
}

/// Two halves of a part, cut where it is quietest near the middle.
pub fn halve(audio: &[f32], (a, b): (usize, usize)) -> [(usize, usize); 2] {
    let db = vad::frame_db(&audio[a..b]);
    let cut = a + quietest(&db, db.len() * 3 / 10, db.len() * 7 / 10) * FRAME;
    [(a, cut), (cut, b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 16_000;

    /// Tones where `on` says so (seconds), silence with a faint hiss elsewhere.
    fn sound(seconds: usize, on: &[(f32, f32)]) -> Vec<f32> {
        (0..seconds * RATE)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let loud = on.iter().any(|(a, b)| t >= *a && t < *b);
                let hiss = ((i * 7919) % 101) as f32 / 101.0 - 0.5;
                hiss * 0.0005 + if loud { (t * 900.0).sin() * 0.3 } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn silence_is_left_out_and_every_word_is_in_one_part() {
        let on: Vec<(f32, f32)> = (0..60).filter(|i| !(20..35).contains(i)).map(|i| (i as f32 * 1.5, i as f32 * 1.5 + 1.0)).collect();
        let audio = sound(92, &on);
        let parts = split(&audio, 29 * RATE);
        assert!(parts.len() >= 3 && parts.iter().all(|(a, b)| b - a <= 29 * RATE), "{parts:?}");
        assert!(parts.windows(2).all(|p| p[0].1 <= p[1].0));
        for (a, b) in on {
            let inside = parts.iter().filter(|p| p.0 as f32 / RATE as f32 <= a && p.1 as f32 / RATE as f32 >= b).count();
            assert_eq!(inside, 1, "{a} to {b} in {parts:?}");
        }
        let kept: usize = parts.iter().map(|(a, b)| b - a).sum();
        assert!(kept < 75 * RATE, "the pause of 22 seconds is left out: {kept}");
    }

    #[test]
    fn endless_sound_is_cut_where_it_is_quietest() {
        let mut audio = sound(70, &[(0.0, 70.0)]);
        for v in &mut audio[24 * RATE..24 * RATE + RATE / 3] {
            *v *= 0.2;
        }
        let parts = split(&audio, 29 * RATE);
        assert_eq!(parts[0].0, 0);
        assert!((parts[0].1 as f32 / RATE as f32 - 24.16).abs() < 0.2, "{parts:?}");
        assert_eq!(parts.last().map(|p| p.1), Some(audio.len()));
    }

    #[test]
    fn nothing_to_hear_gives_no_parts() {
        assert!(split(&sound(10, &[]), 29 * RATE).is_empty());
        assert!(split(&[], 29 * RATE).is_empty());
    }
}
