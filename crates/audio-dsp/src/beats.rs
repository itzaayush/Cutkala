//! Beats of music: where to cut (`beats.*` commands).
//!
//! ```text
//! mono ─► onset strength, 6 ms steps: rise of the log spectrum, evened out over a few seconds so a
//!          quiet intro counts like the chorus; sound close to silence counts nothing
//!      ─► tempo over time: autocorrelation of 10 s windows, the best way through all windows
//!      ─► beats: dynamic programming over onset strength and evenness at the tempo of the moment
//!      ─► each beat moved to the attack beside it, unless it would leave the row
//!      ─► place in the bar: harmony changes and low drums on the first of four, the best way
//!          through the piece
//! ```
//!
//! [`crate::remix`] has a detector of its own that wants one tempo for the whole piece and joins just
//! ahead of the attack.

use crate::fft::Fft;
use crate::remix;

/// The sample rate [`find`] is made for; other rates work, with other window lengths.
pub const RATE: u32 = 22_050;
const FRAME: usize = 1024;
const HOP: usize = 128;
/// Slowest and fastest tempo looked for.
const TEMPI: (f64, f64) = (55.0, 200.0);
/// Beats of a bar.
pub const BAR: usize = 4;

/// One beat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// Seconds.
    pub at: f64,
    /// Its place in the bar, 0 for the first.
    pub place: u8,
    /// How clearly it is heard, 0 to 1; 1 for the typical beat of the piece.
    pub strength: f32,
}

fn frames(x: &[f32]) -> usize {
    x.len().saturating_sub(FRAME) / HOP + usize::from(x.len() >= FRAME)
}

/// What happens at every step: onset strength of all bands, of those without the cymbals, and of the
/// lowest, and the level (mean square).
struct Onsets {
    all: Vec<f32>,
    body: Vec<f32>,
    bass: Vec<f32>,
    level: Vec<f32>,
}

fn onsets(x: &[f32], rate: f64) -> Onsets {
    let n = frames(x);
    let fft = Fft::new(FRAME);
    let window: Vec<f32> = (0..FRAME).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / FRAME as f64).cos() as f32).collect();
    // bands as wide as the ear's: a cymbal fills half the spectrum, but only a few of them
    let mut bands: Vec<std::ops::Range<usize>> = Vec::new();
    let mut from = 1;
    while from < FRAME / 2 {
        let to = ((from as f64 * 1.2).ceil() as usize).max(from + 1).min(FRAME / 2);
        bands.push(from..to);
        from = to;
    }
    let below = |hz: f64| bands.iter().take_while(|b| b.end as f64 * rate / (FRAME as f64) < hz).count().max(1);
    let (low, middle) = (below(200.0), below(2500.0));
    let mut out = Onsets { all: vec![0f32; n], body: vec![0f32; n], bass: vec![0f32; n], level: vec![0f32; n] };
    let mut history: Vec<Vec<f32>> = Vec::new();
    let (mut re, mut im) = (vec![0f32; FRAME], vec![0f32; FRAME]);
    for t in 0..n {
        let part = &x[t * HOP..t * HOP + FRAME];
        for (i, v) in part.iter().enumerate() {
            re[i] = v * window[i];
            im[i] = 0.0;
        }
        out.level[t] = part.iter().map(|v| v * v).sum::<f32>() / FRAME as f32;
        fft.forward(&mut re, &mut im);
        let power = |b: &std::ops::Range<usize>| b.clone().map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f32>() / b.len() as f32;
        let now: Vec<f32> = bands.iter().map(|b| (1.0 + 100.0 * power(b).sqrt()).ln()).collect();
        // against the spectrum two steps ago, so that a rise is seen whole
        if let Some(before) = history.len().checked_sub(2).and_then(|i| history.get(i)) {
            let rise = |r: std::ops::Range<usize>| now[r.clone()].iter().zip(&before[r]).map(|(a, b)| (a - b).max(0.0)).sum::<f32>();
            out.bass[t] = rise(0..low);
            out.body[t] = rise(0..middle) + out.bass[t];
            out.all[t] = rise(0..now.len()) + out.bass[t];
        }
        history.push(now);
        if history.len() > 3 {
            history.remove(0);
        }
    }
    out
}

/// `v` measured against its surroundings: the mean of `reach` steps on both sides is taken away, and
/// the rest divided by their deviation.
fn even(v: &[f32], reach: usize) -> Vec<f32> {
    let (mut sum, mut square) = (vec![0f64; v.len() + 1], vec![0f64; v.len() + 1]);
    for (i, x) in v.iter().enumerate() {
        sum[i + 1] = sum[i] + f64::from(*x);
        square[i + 1] = square[i] + f64::from(*x) * f64::from(*x);
    }
    let floor = (square[v.len()] / v.len().max(1) as f64).sqrt() * 1e-2 + 1e-9;
    (0..v.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(reach), (i + reach + 1).min(v.len()));
            let n = (b - a) as f64;
            let mean = (sum[b] - sum[a]) / n;
            let spread = ((square[b] - square[a]) / n - mean * mean).max(0.0).sqrt() + floor;
            (((f64::from(v[i]) - mean) / spread).clamp(-1.0, 4.0)) as f32
        })
        .collect()
}

/// The steps between two beats at every step, from the strongest way through the tempi of
/// overlapping windows.
fn tempo_curve(env: &[f32], fps: f64) -> Option<Vec<f64>> {
    let lags: Vec<f64> = {
        let (from, to) = (fps * 60.0 / TEMPI.1, fps * 60.0 / TEMPI.0);
        let count = 160;
        (0..count).map(|i| from * (to / from).powf(i as f64 / (count - 1) as f64)).collect()
    };
    let half = (fps * 5.0) as usize;
    let step = (fps * 1.0) as usize;
    let centres: Vec<usize> = (0..env.len()).step_by(step.max(1)).collect();
    let mut scores: Vec<Vec<f64>> = Vec::new();
    for c in &centres {
        let (a, b) = (c.saturating_sub(half), (c + half).min(env.len()));
        let part = &env[a..b];
        let raw = |lag: usize| -> f64 {
            if lag >= part.len() {
                return 0.0;
            }
            part.iter().zip(&part[lag..]).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum::<f64>() / part.len() as f64
        };
        let zero = raw(0).max(1e-9);
        let most = (fps * 60.0 / TEMPI.0) as usize * 2 + 3;
        let ac: Vec<f64> = (0..=most).map(|lag| raw(lag) / zero).collect();
        let at = |lag: f64| {
            // the best within a step: a peak is narrow
            let i = lag.round() as usize;
            (i.saturating_sub(1)..=i + 1).filter_map(|i| ac.get(i)).copied().fold(0.0, f64::max)
        };
        scores.push(
            lags.iter()
                .map(|lag| {
                    let bpm = 60.0 * fps / lag;
                    let liked = (-0.5 * ((bpm / 125.0).log2() / 0.9).powi(2)).exp();
                    // a tempo shows at its multiples too; when what lies between two beats is nearly as strong
                    // as they are, the tempo is twice as fast (every second beat can still be chosen)
                    let own = at(*lag) + 0.5 * at(2.0 * lag);
                    let between = (at(0.5 * lag) - 0.6 * at(*lag)).max(0.0);
                    (own - 3.0 * between).max(0.0) * liked
                })
                .collect(),
        );
    }
    if scores.iter().flatten().copied().fold(0.0, f64::max) < 0.12 {
        return None;
    }
    let change = |i: usize, j: usize| {
        let far = (lags[i] / lags[j]).ln().abs();
        if far < 0.03 { far * 2.0 } else { 0.35 + far.min(0.7) * 0.5 }
    };
    let mut total = scores[0].clone();
    let mut back: Vec<Vec<usize>> = Vec::new();
    for row in &scores[1..] {
        let mut from = vec![0; lags.len()];
        let next = (0..lags.len())
            .map(|j| {
                let (best, i) = (0..lags.len()).map(|i| (total[i] - change(i, j), i)).fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a });
                from[j] = i;
                best + row[j]
            })
            .collect();
        back.push(from);
        total = next;
    }
    let mut at = (0..lags.len()).max_by(|a, b| total[*a].total_cmp(&total[*b]))?;
    let mut path = vec![at];
    for from in back.iter().rev() {
        at = from[at];
        path.push(at);
    }
    path.reverse();
    Some((0..env.len()).map(|t| lags[path[(t / step.max(1)).min(path.len() - 1)]]).collect())
}

/// The steps of the beats: strong onsets in an even row.
fn track(env: &[f32], period: &[f64]) -> Vec<usize> {
    const EVEN: f64 = 120.0;
    let n = env.len();
    let mut score = vec![0f64; n];
    let mut back = vec![usize::MAX; n];
    for t in 0..n {
        let p = period[t];
        let (near, far) = ((p * 0.6) as usize, (p * 1.6).ceil() as usize);
        let mut best = (0.0, usize::MAX);
        if t >= near.max(1) {
            for before in t.saturating_sub(far)..=t - near.max(1) {
                let off = ((t - before) as f64 / p).ln();
                let v = score[before] - EVEN * off * off;
                if v > best.0 {
                    best = (v, before);
                }
            }
        }
        score[t] = f64::from(env[t]) + best.0;
        back[t] = best.1;
    }
    let last = period.last().copied().unwrap_or(1.0).ceil() as usize + 1;
    let mut t = (n.saturating_sub(last)..n).max_by(|a, b| score[*a].total_cmp(&score[*b])).unwrap_or(0);
    let mut out = vec![t];
    while back[t] != usize::MAX {
        t = back[t];
        out.push(t);
    }
    out.reverse();
    out
}

/// The attack nearest to `at` seconds: where the sound rises most within 5 ms, when it clearly does.
fn attack(x: &[f32], rate: f64, at: f64, reach: f64) -> Option<f64> {
    let step = (rate * 0.001).max(1.0) as usize;
    let side = (rate * 0.008) as usize;
    let power = |a: usize, b: usize| x[a.min(x.len())..b.min(x.len())].iter().map(|v| v * v).sum::<f32>() / (b - a).max(1) as f32;
    let around = {
        let c = (at * rate) as usize;
        power(c.saturating_sub((rate * 0.3) as usize), c + (rate * 0.3) as usize)
    };
    let from = (((at - reach) * rate).max(side as f64)) as usize;
    let to = (((at + reach) * rate).max(0.0)) as usize;
    let rise = |t: usize| {
        // the brighter part of an attack is the sharper one
        let d = |a: usize, b: usize| (a.max(1)..b.min(x.len())).map(|i| (x[i] - x[i - 1]).powi(2)).sum::<f32>() / (b - a).max(1) as f32;
        let quiet = around * 0.02 + 1e-9;
        ((power(t, t + side) + quiet) / (power(t - side, t) + quiet)).ln() + 0.5 * ((d(t, t + side) + quiet * 0.1) / (d(t - side, t) + quiet * 0.1)).ln()
    };
    let (best, t) = (from..to).step_by(step).filter(|t| t + side < x.len()).map(|t| (rise(t), t)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
    (best > 1.2).then_some(t as f64 / rate)
}

/// The place of every beat in its bar.
fn places(x: &[f32], rate: u32, beats: &[f64], bass: &[f32]) -> Vec<u8> {
    let samples: Vec<i64> = beats.iter().map(|b| (b * f64::from(rate)) as i64).collect();
    let (chroma, tone) = remix::beat_features(x, rate, &samples);
    let near = |a: &[f32; 12], b: &[f32; 12]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let z = |v: Vec<f32>| {
        let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
        let spread = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len().max(1) as f32).sqrt().max(1e-3);
        v.into_iter().map(|x| ((x - mean) / spread).clamp(-2.0, 3.0)).collect::<Vec<f32>>()
    };
    // against the two beats before: a bar brings a new chord
    let change: Vec<f32> = (0..beats.len())
        .map(|i| {
            let before = i.checked_sub(1).map_or(1.0, |j| near(&chroma[i], &chroma[j]));
            let earlier = i.checked_sub(2).map_or(1.0, |j| near(&chroma[i], &chroma[j]));
            let sound = i.checked_sub(4).map_or(0.0, |j| tone[i].iter().zip(&tone[j]).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt());
            2.0 - before - earlier + 0.02 * sound
        })
        .collect();
    let fps = f64::from(rate) / HOP as f64;
    let deep: Vec<f32> = beats
        .iter()
        .map(|b| {
            let t = (b * fps) as usize;
            bass[t.saturating_sub(10).min(bass.len())..(t + 4).min(bass.len())].iter().copied().fold(0.0, f32::max)
        })
        .collect();
    let first: Vec<f32> = z(change).iter().zip(z(deep)).map(|(a, b)| a + 0.6 * b).collect();
    // a bar may lose or win beats, but seldom
    const SLIP: f32 = 12.0;
    let mut total = [0f32; BAR];
    let mut back: Vec<[u8; BAR]> = Vec::new();
    for v in &first {
        let mut next = [0f32; BAR];
        let mut from = [0u8; BAR];
        for (p, out) in next.iter_mut().enumerate() {
            let (best, q) =
                (0..BAR).map(|q| (total[q] - if (q + 1) % BAR == p { 0.0 } else { SLIP }, q)).fold((f32::MIN, 0), |a, b| if b.0 > a.0 { b } else { a });
            *out = best + if p == 0 { *v } else { -v / 3.0 };
            from[p] = q as u8;
        }
        back.push(from);
        total = next;
    }
    let mut p = (0..BAR).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap_or(0) as u8;
    let mut out = Vec::with_capacity(beats.len());
    for from in back.iter().rev() {
        out.push(p);
        p = from[usize::from(p)];
    }
    out.reverse();
    out
}

/// The beats of `x`, mono sound at `rate`. Empty when there is no beat in it. `go` hears the share
/// done and says whether to go on.
pub fn find(x: &[f32], rate: u32, go: &mut dyn FnMut(f32) -> bool) -> Vec<Beat> {
    let (sr, fps) = (f64::from(rate), f64::from(rate) / HOP as f64);
    if x.len() < rate as usize * 2 || !go(0.0) {
        return Vec::new();
    }
    // a beat on the very first sample needs something before it to stand out from
    let before = rate as usize / 2;
    let padded: Vec<f32> = std::iter::repeat_n(0.0, before).chain(x.iter().copied()).collect();
    let x = &padded[..];
    let Onsets { all, body, bass, level } = onsets(x, sr);
    if !go(0.5) {
        return Vec::new();
    }
    let loud = {
        let mut sorted = level.clone();
        sorted.sort_by(f32::total_cmp);
        sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0)
    };
    // 50 dB under the music is silence
    let audible = |t: usize| level[t] > loud * 1e-5 && level[t] > 1e-9;
    let evened = |v: &[f32]| {
        let mut out = even(v, (fps * 3.0) as usize);
        out.iter_mut().enumerate().filter(|(t, _)| !audible(*t)).for_each(|(_, v)| *v = 0.0);
        out
    };
    let env = evened(&all);
    // cymbals between the beats would double the tempo
    let Some(period) = tempo_curve(&evened(&body), fps).or_else(|| tempo_curve(&env, fps)) else { return Vec::new() };
    if !go(0.7) {
        return Vec::new();
    }
    let steps = track(&env, &period);
    // the strength of a step peaks when an attack has come well into its window
    const LATE: f64 = 0.62;
    let time = |t: usize| (t as f64 * HOP as f64 + FRAME as f64 * LATE) / sr;
    let rough: Vec<f64> = steps.iter().map(|t| time(*t)).collect();
    let found: Vec<Option<f64>> = rough.iter().map(|b| attack(x, sr, *b, 0.035)).collect();
    // the line through the attacks of the beats around it says where a beat should be
    let mut beats: Vec<f64> = (0..rough.len())
        .map(|i| {
            let around = i.saturating_sub(3)..(i + 4).min(rough.len());
            let points: Vec<(f64, f64)> = around.map(|j| (j as f64 - i as f64, found[j].unwrap_or(rough[j]))).collect();
            let n = points.len() as f64;
            let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
            let slope = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / points.iter().map(|p| (p.0 - mx).powi(2)).sum::<f64>().max(1e-9);
            let line = my - slope * mx;
            match found[i] {
                Some(attack) if (attack - line).abs() < 0.045 => attack,
                Some(_) | None => line,
            }
        })
        .collect();
    let near = |v: &[f32], at: f64| {
        let t = ((at * sr - FRAME as f64 * LATE) / HOP as f64).max(0.0) as usize;
        v[t.saturating_sub(4).min(v.len())..(t + 5).min(v.len())].iter().copied().fold(0.0, f32::max)
    };
    let heard = |at: f64| audible((((at * sr) / HOP as f64) as usize).min(level.len() - 1));
    // before the music and after it there are no beats
    while beats.first().is_some_and(|b| *b < 0.0 || !heard(*b) || near(&env, *b) < 0.8) {
        beats.remove(0);
    }
    // the end of a loop sounds like the beat that would come next
    let end = x.len() as f64 / sr - 0.03;
    while beats.last().is_some_and(|b| *b > end || !heard(*b) || near(&env, *b) < 0.8) {
        beats.pop();
    }
    if beats.len() < 4 || !go(0.85) {
        return Vec::new();
    }
    let places = places(x, rate, &beats, &bass);
    let raw: Vec<f32> = beats.iter().map(|b| near(&all, *b)).collect();
    let typical = {
        let mut sorted = raw.clone();
        sorted.sort_by(f32::total_cmp);
        sorted[sorted.len() / 2].max(1e-6)
    };
    go(1.0);
    let strength = |v: f32| (v / typical).clamp(0.0, 1.0);
    beats.iter().zip(places).zip(raw).map(|((at, place), v)| Beat { at: (at - before as f64 / sr).max(0.0), place, strength: strength(v) }).collect()
}

/// The tempo of `beats` in beats per minute: the middle one of all distances.
pub fn tempo(beats: &[Beat]) -> f64 {
    let mut gaps: Vec<f64> = beats.windows(2).map(|b| b[1].at - b[0].at).filter(|g| *g > 0.0).collect();
    gaps.sort_by(f64::total_cmp);
    // the mean of the middle half is finer than one distance
    let middle = &gaps[gaps.len() / 4..gaps.len() - gaps.len() / 4];
    if middle.is_empty() { 0.0 } else { 60.0 * middle.len() as f64 / middle.iter().sum::<f64>() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short click at each of `at` seconds, the first of four higher, over a faint hiss.
    fn clicks(seconds: f64, at: &[f64]) -> Vec<f32> {
        let mut x: Vec<f32> = (0..(seconds * f64::from(RATE)) as usize).map(|i| (((i * 7919) % 1009) as f32 / 1009.0 - 0.5) * 0.002).collect();
        for (k, t) in at.iter().enumerate() {
            let from = (t * f64::from(RATE)) as usize;
            let tone = if k % 4 == 0 { 1500.0 } else { 1000.0 };
            for i in 0..(RATE as usize / 30) {
                if let Some(v) = x.get_mut(from + i) {
                    let s = i as f32 / RATE as f32;
                    *v += 0.5 * (-s * 120.0).exp() * (s * tone * std::f32::consts::TAU).sin();
                }
            }
        }
        x
    }

    fn row(bpm: f64, from: f64, to: f64) -> Vec<f64> {
        (0..).map(|i| from + f64::from(i) * 60.0 / bpm).take_while(|t| *t < to).collect()
    }

    /// The share of `truth` found within 30 ms, and the share of what was found that is true.
    fn agree(found: &[Beat], truth: &[f64]) -> (f64, f64) {
        let hit = truth.iter().filter(|t| found.iter().any(|b| (b.at - **t).abs() <= 0.03)).count();
        let right = found.iter().filter(|b| truth.iter().any(|t| (b.at - t).abs() <= 0.03)).count();
        (hit as f64 / truth.len() as f64, right as f64 / found.len().max(1) as f64)
    }

    fn check(name: &str, x: &[f32], truth: &[f64]) -> Vec<Beat> {
        let found = find(x, RATE, &mut |_| true);
        let (hit, right) = agree(&found, truth);
        let mut off: Vec<f64> = truth.iter().filter_map(|t| found.iter().map(|b| b.at - t).min_by(|a, b| a.abs().total_cmp(&b.abs()))).collect();
        off.sort_by(f64::total_cmp);
        println!(
            "{name}: {:.1} BPM, found {:.1}%, right {:.1}%, off by {:.1} ms",
            tempo(&found),
            hit * 100.0,
            right * 100.0,
            off.get(off.len() / 2).unwrap_or(&9.0) * 1000.0
        );
        assert!(hit >= 0.95 && right >= 0.95, "{name}: {hit} {right}");
        found
    }

    #[test]
    fn click_tracks_of_every_tempo() {
        for bpm in [70.0, 90.0, 120.0, 128.0, 150.0, 174.0] {
            let truth = row(bpm, 0.7, 40.0);
            let found = check(&format!("clicks {bpm}"), &clicks(40.5, &truth), &truth);
            assert!((tempo(&found) - bpm).abs() < 1.0);
        }
    }

    #[test]
    fn music_of_every_tempo_with_its_bars() {
        for bpm in [90.0, 100.0, 120.0, 128.0, 174.0] {
            let (m, truth) = remix::test_music(RATE, bpm, 20, 7);
            let truth: Vec<f64> = truth.iter().map(|t| *t as f64 / f64::from(RATE)).collect();
            let found = check(&format!("music {bpm}"), &m[0], &truth);
            let firsts: Vec<f64> = truth.iter().copied().step_by(4).collect();
            let bars: Vec<Beat> = found.iter().copied().filter(|b| b.place == 0).collect();
            let (hit, right) = agree(&bars, &firsts);
            println!("  bars {:.0}% {:.0}%", hit * 100.0, right * 100.0);
            assert!(hit > 0.8 && right > 0.8, "bars of {bpm}: {hit} {right}");
        }
    }

    #[test]
    fn the_tempo_may_change() {
        let mut truth = row(100.0, 0.5, 25.0);
        let from = truth.last().unwrap() + 0.6;
        truth.extend(row(140.0, from, 55.0));
        check("clicks 100 to 140", &clicks(55.5, &truth), &truth);
    }

    #[test]
    fn a_quiet_intro_has_beats_too_and_silence_has_none() {
        let (m, truth) = remix::test_music(RATE, 128.0, 20, 3);
        let mut x = vec![0f32; RATE as usize * 3];
        let quiet = m[0].len() * 3 / 10;
        x.extend(m[0].iter().enumerate().map(|(i, v)| if i < quiet { v * 0.06 } else { *v }));
        x.extend(vec![0f32; RATE as usize * 4]);
        let truth: Vec<f64> = truth.iter().map(|t| 3.0 + *t as f64 / f64::from(RATE)).collect();
        let found = check("quiet intro", &x, &truth);
        assert!(found.iter().all(|b| b.at > 2.9 && b.at < 3.1 + m[0].len() as f64 / f64::from(RATE)));
    }

    #[test]
    fn no_beat_where_there_is_none() {
        assert!(find(&vec![0.0; RATE as usize * 10], RATE, &mut |_| true).is_empty());
        assert!(find(&[], RATE, &mut |_| true).is_empty());
        let mut stopped = 0;
        let x = clicks(10.0, &row(120.0, 0.0, 10.0));
        assert!(
            find(&x, RATE, &mut |_| {
                stopped += 1;
                false
            })
            .is_empty()
                && stopped == 1
        );
    }
}
