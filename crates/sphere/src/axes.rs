//! Which way a camera's gyro sits in it, found from the picture.
//!
//! When the camera turns, what is far away moves through both pictures as the gyro says it should, if
//! its axes are taken the right way. Of the 24 ways to put them along the camera's own, the right one
//! brings two moments' pictures together best.

use crate::math::{Quat, Vec3};
use crate::stitch::LensPair;
use crate::{Attitude, BACK, FRONT, Rig};

/// The turns that take the camera's axes to each other, the one that changes nothing first.
pub fn turns() -> [Quat; 24] {
    let tops = [Vec3::Z, Vec3::Z * -1.0, Vec3::X, Vec3::X * -1.0, Vec3::Y, Vec3::Y * -1.0];
    std::array::from_fn(|i| {
        let quarter = Quat::about(Vec3::Z, (i % 4) as f64 * std::f64::consts::FRAC_PI_2);
        Quat::between(Vec3::Z, tops[i / 4]) * quarter
    })
}

/// Two moments, in seconds, with their pictures.
pub struct Turn {
    pub times: [f64; 2],
    pub pictures: [LensPair; 2],
}

/// The seconds between the two moments of a [`Turn`].
pub const APART: f64 = 0.2;
/// The turns between them that are worth looking at, in degrees.
const LEAST: f64 = 2.0;
const MOST: f64 = 14.0;
/// How much better than any other way, and than no turn at all, the right one has to fit.
const CLEARLY: f64 = 0.03;

fn between(attitude: &Attitude, times: [f64; 2]) -> Quat {
    attitude.at(times[0]).inverse() * attitude.at(times[1])
}

/// The start of up to `count` moments spread over `length` seconds in which the camera turns most.
pub fn moments(attitude: &Attitude, length: f64, count: usize) -> Vec<f64> {
    let part = length / count.max(1) as f64;
    let tried = |i: usize| {
        let steps = ((part - APART) / 0.1).clamp(0.0, 200.0) as usize;
        (0..=steps).map(move |k| i as f64 * part + (part - APART).max(0.0) * k as f64 / steps.max(1) as f64)
    };
    let turned = |t: f64| between(attitude, [t, t + APART]).turn().length().to_degrees();
    (0..count)
        .filter_map(|i| {
            tried(i).filter(|t| t + APART < length).map(|t| (t, turned(t))).filter(|(_, a)| (LEAST..MOST).contains(a)).max_by(|a, b| a.1.total_cmp(&b.1))
        })
        .map(|(t, _)| t)
        .collect()
}

/// Which of [`turns`] takes the axes `attitude` was made with to the camera's own. None where the
/// pictures don't clearly say.
pub fn find(rig: &Rig, attitude: &Attitude, moments: &[Turn]) -> Option<u8> {
    let directions: Vec<Vec3> = (0..6000)
        .map(|i| {
            let z = 1.0 - (f64::from(i) + 0.5) / 3000.0;
            let a = f64::from(i) * 2.399_963;
            Vec3::new((1.0 - z * z).sqrt() * a.cos(), (1.0 - z * z).sqrt() * a.sin(), z)
        })
        // below is what holds the camera, and turns with it
        .filter(|d| d.z > -0.2)
        .collect();
    let turns = turns();
    let mut sums = [0.0; 25];
    for m in moments {
        let Some(after) = look(rig, &m.pictures[1], directions.iter().copied()) else { continue };
        let turn = between(attitude, m.times);
        for (i, sum) in sums.iter_mut().enumerate() {
            let turn = turns.get(i).map_or(Quat::IDENTITY, |t| *t * turn * t.inverse());
            if let Some(before) = look(rig, &m.pictures[0], directions.iter().map(|d| turn.rotate(*d))) {
                *sum += alike(&before, &after) / moments.len() as f64;
            }
        }
    }
    let (best, most) = sums[..24].iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let next = sums.iter().enumerate().filter(|(i, _)| *i != best).map(|(_, s)| *s).fold(f64::MIN, f64::max);
    (most - next > CLEARLY).then_some(best as u8)
}

/// How bright it is in each direction, for the eye. None when the picture isn't whole.
fn look(rig: &Rig, pair: &LensPair, directions: impl Iterator<Item = Vec3>) -> Option<Vec<f64>> {
    let side = pair.side;
    if side < 16 || [&pair.back, &pair.front].iter().any(|p| p.len() != side * side) {
        return None;
    }
    let light = |c: [f32; 3]| f64::from(0.25 * c[0] + 0.6 * c[1] + 0.15 * c[2]).max(0.0).sqrt();
    Some(
        directions
            .map(|d| {
                let i = if d.y < 0.0 { BACK } else { FRONT };
                let picture = if i == BACK { &pair.back } else { &pair.front };
                let Some((at, _)) = rig.lenses[i].project(d) else { return 0.0 };
                let [x, y] = at.map(|v| (v * side as f64 - 0.5).clamp(0.0, side as f64 - 1.001));
                let (i, j, u, v) = (x as usize, y as usize, x.fract(), y.fract());
                let p = |i: usize, j: usize| light(picture[j * side + i]);
                (p(i, j) * (1.0 - u) + p(i + 1, j) * u) * (1.0 - v) + (p(i, j + 1) * (1.0 - u) + p(i + 1, j + 1) * u) * v
            })
            .collect(),
    )
}

/// The correlation of two lists.
fn alike(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().max(1) as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let mut sums = [1e-12, 1e-12, 0.0];
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (a - ma, b - mb);
        sums = [sums[0] + a * a, sums[1] + b * b, sums[2] + a * b];
    }
    sums[2] / (sums[0] * sums[1]).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, Scene};

    #[test]
    fn there_are_24_different_ways() {
        let all = turns();
        assert!(all[0].angle_to(Quat::IDENTITY) < 1e-9);
        for (i, a) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|b| a.angle_to(*b) > 1.0), "{i}");
            assert!([Vec3::X, Vec3::Y, Vec3::Z].iter().all(|v| [a.rotate(*v)].iter().all(|r| r.x.abs().max(r.y.abs()).max(r.z.abs()) > 1.0 - 1e-9)));
        }
    }

    /// The made-up world turns by 0.7 radians a moment about a fixed axis; a camera that sees this
    /// turns the other way.
    #[test]
    fn the_picture_tells_how_the_gyro_sits() {
        let rig = testing::rig();
        let scene = Scene { turns: [Quat::IDENTITY; 2], ball: (Vec3::new(0.0, 0.0, -50.0), 0.1), ..Default::default() };
        // moments a tenth as far apart, so that the turn is small
        let axis = Vec3::new(0.2, 0.1, 1.0);
        let pairs = scene.pairs_at(&rig, &[0.0, 0.1, 0.2], 200);
        let truth = |t: f64| Quat::about(axis, t * 0.7);
        for wrong in [0usize, 2, 9, 17] {
            // the readings as they come out with the axes taken `wrong` ways
            let turn = turns()[wrong];
            let readings = (0..=40).map(|i| f64::from(i) * 0.01).map(|t| (t, truth(t) * turn)).collect();
            let attitude = Attitude::new(readings);
            let moments: Vec<Turn> = pairs
                .windows(2)
                .enumerate()
                .map(|(i, p)| Turn { times: [i as f64 * 0.1, (i + 1) as f64 * 0.1], pictures: [p[0].clone(), p[1].clone()] })
                .collect();
            assert_eq!(find(&rig, &attitude, &moments), Some(wrong as u8));
            let right = attitude.turned(turn);
            assert!(right.at(0.2).angle_to(truth(0.2)) < 1e-6);
        }
        let still = Attitude::new(vec![(0.0, Quat::IDENTITY), (1.0, Quat::IDENTITY)]);
        assert!(super::moments(&still, 1.0, 4).is_empty());
        let same = Turn { times: [0.0, 0.1], pictures: [pairs[0].clone(), pairs[0].clone()] };
        assert_eq!(find(&rig, &still, &[same]), None, "a camera at rest tells nothing");
    }
}
