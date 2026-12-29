//! A made-up world seen through both lenses, for tests.

use crate::math::{Quat, Vec3};
use crate::stitch::LensPair;
use crate::{Lens, Rig};

/// Close to an Osmo 360.
pub fn rig() -> Rig {
    let lens = |front: bool| {
        let from_body = Quat::about(Vec3::Y, if front { 0.0 } else { std::f64::consts::PI }) * Quat::about(Vec3::X, std::f64::consts::FRAC_PI_2);
        let lens = Lens { center: [0.5013, 0.4992], focal: [0.2719, 0.2719], k: [0.05, -0.01, 0.002, -0.0003, 0.00001], tangential: [0.0; 2], from_body, max_theta: 0.0 };
        Lens { max_theta: crate::osv::usable_angle(&lens), ..lens }
    };
    Rig { lenses: [lens(false), lens(true)] }
}

pub struct Scene {
    /// What the lenses are turned by, in their own axes, that their calibration doesn't say.
    pub turns: [Quat; 2],
    pub back_gain: [f32; 3],
    /// Flat ground 1.5 m below the camera.
    pub ground: bool,
    /// A ball near the join: its middle and radius in metres.
    pub ball: (Vec3, f64),
}

/// Half the distance between the lenses in metres.
const BASE: f64 = 0.0125;

impl Default for Scene {
    fn default() -> Self {
        Self {
            turns: [Quat::about(Vec3::new(0.3, 1.0, -0.2), 0.6_f64.to_radians()), Quat::about(Vec3::new(1.0, -0.4, 0.5), 0.7_f64.to_radians())],
            back_gain: [1.12, 1.05, 0.95],
            ground: false,
            ball: (Vec3::new(-0.65, 0.0, 0.25), 0.22),
        }
    }
}

fn hash(x: i32, y: i32, z: i32) -> f64 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
    f64::from((h ^ (h >> 15)) & 0xffff) / 65535.0
}

/// Smooth random values, 0..=1.
pub fn noise(p: Vec3) -> f64 {
    let cell = [p.x.floor(), p.y.floor(), p.z.floor()];
    let u = [p.x - cell[0], p.y - cell[1], p.z - cell[2]].map(|v| v * v * (3.0 - 2.0 * v));
    let [x, y, z] = cell.map(|v| v as i32);
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let line = |y, z| mix(hash(x, y, z), hash(x + 1, y, z), u[0]);
    mix(mix(line(y, z), line(y + 1, z), u[1]), mix(line(y, z + 1), line(y + 1, z + 1), u[1]), u[2])
}

fn texture(p: Vec3, scale: f64) -> [f32; 3] {
    let v = 0.5 * noise(p * scale) + 0.3 * noise(p * (scale * 2.3)) + 0.2 * noise(p * (scale * 5.1));
    let tint = noise(p * (scale * 0.3) + Vec3::new(9.0, 9.0, 9.0));
    let light = 0.05 + 0.6 * v * v;
    [light * (0.8 + 0.4 * tint), light, light * (1.2 - 0.4 * tint)].map(|c| c as f32)
}

impl Scene {
    pub fn ball_angle(&self) -> f64 {
        self.ball.0.z.atan2(self.ball.0.x)
    }

    /// How far off each lens sees the ball's near side.
    pub fn ball_shift(&self) -> f64 {
        (BASE / (self.ball.0.length() - self.ball.1)).atan()
    }

    fn look(&self, from: Vec3, d: Vec3, moment: f64) -> [f32; 3] {
        let (middle, radius) = self.ball;
        let to = middle - from;
        let along = to.dot(d);
        let miss = to.dot(to) - along * along;
        if along > 0.0 && miss < radius * radius {
            return texture(from + d * (along - (radius * radius - miss).sqrt()), 25.0);
        }
        if self.ground && d.z < -0.02 {
            let away = (-1.5 - from.z) / d.z;
            return texture(from + d * away, 3.0 / (1.0 + away * 0.2));
        }
        // the world turns from moment to moment, the ball stays on the camera
        let turned = Quat::about(Vec3::new(0.2, 0.1, 1.0), moment * 0.7).rotate(d);
        texture(turned, 7.0)
    }

    fn picture(&self, lens: &Lens, i: usize, moment: f64, side: usize) -> Vec<[f32; 3]> {
        let to_body = (self.turns[i] * lens.from_body).inverse();
        let from = Vec3::Y * if i == 0 { -BASE } else { BASE };
        let gain = if i == 0 { self.back_gain } else { [1.0; 3] };
        let pixel = |at: usize| {
            let [x, y] = [at % side, at / side].map(|v| (v as f64 + 0.5) / side as f64);
            let (x, y) = ((x - lens.center[0]) / lens.focal[0], (y - lens.center[1]) / lens.focal[1]);
            let r = x.hypot(y);
            let mut theta = r;
            for _ in 0..6 {
                theta -= (lens.radius(theta) - r) / ((lens.radius(theta + 1e-4) - lens.radius(theta)) / 1e-4);
            }
            if theta > 1.8 {
                return [0.0; 3];
            }
            let d = to_body.rotate(Vec3::new(theta.sin() * x / r, theta.sin() * y / r, theta.cos()));
            let t2 = (theta / lens.max_theta).powi(2);
            let lost = (1.0 - 0.1 * t2 * t2 - 0.25 * t2 * t2 * t2) as f32;
            let grain = 1.0 + 0.02 * (hash(at as i32, moment as i32, i as i32) as f32 - 0.5);
            let c = self.look(from, d, moment);
            std::array::from_fn(|k| c[k] * lost * gain[k] * grain)
        };
        (0..side * side).map(pixel).collect()
    }

    pub fn pairs(&self, rig: &Rig, count: usize, side: usize) -> Vec<LensPair> {
        self.pairs_at(rig, &(0..count).map(|m| m as f64).collect::<Vec<_>>(), side)
    }

    pub fn pairs_at(&self, rig: &Rig, moments: &[f64], side: usize) -> Vec<LensPair> {
        let pair = |m| LensPair { side, back: self.picture(&rig.lenses[0], 0, m, side), front: self.picture(&rig.lenses[1], 1, m, side) };
        std::thread::scope(|scope| {
            let threads: Vec<_> = moments.iter().map(|&m| scope.spawn(move || pair(m))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        })
    }
}

pub fn bilinear(picture: &[[f32; 3]], side: usize, at: [f64; 2]) -> [f32; 3] {
    let [x, y] = at.map(|v| (v * side as f64 - 0.5).clamp(0.0, side as f64 - 1.001));
    let (i, j, u, v) = (x as usize, y as usize, x.fract() as f32, y.fract() as f32);
    let p = |i: usize, j: usize| picture[j * side + i];
    std::array::from_fn(|k| (p(i, j)[k] * (1.0 - u) + p(i + 1, j)[k] * u) * (1.0 - v) + (p(i, j + 1)[k] * (1.0 - u) + p(i + 1, j + 1)[k] * u) * v)
}
