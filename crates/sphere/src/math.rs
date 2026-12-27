//! Vectors and rotations.

use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    pub const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    pub const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
    /// The unit vector along it; itself when it has no length.
    pub fn normalized(self) -> Vec3 {
        let l = self.length();
        if l > 1e-300 { self * (1.0 / l) } else { self }
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for Vec3 {
    type Output = Vec3;
    fn mul(self, k: f64) -> Vec3 {
        Vec3::new(self.x * k, self.y * k, self.z * k)
    }
}

/// A rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat { w: 1.0, x: 0.0, y: 0.0, z: 0.0 };

    /// The rotation with these components, made to unit length; none when they have no length.
    pub fn new(w: f64, x: f64, y: f64, z: f64) -> Self {
        let l = (w * w + x * x + y * y + z * z).sqrt();
        if l.is_finite() && l > 1e-12 { Self { w: w / l, x: x / l, y: y / l, z: z / l } } else { Self::IDENTITY }
    }

    /// `radians` about `axis`, counter-clockwise seen from its tip.
    pub fn about(axis: Vec3, radians: f64) -> Self {
        let (s, c) = (radians * 0.5).sin_cos();
        let a = axis.normalized() * s;
        Self::new(c, a.x, a.y, a.z)
    }

    pub fn inverse(self) -> Self {
        Self { w: self.w, x: -self.x, y: -self.y, z: -self.z }
    }

    pub fn rotate(self, v: Vec3) -> Vec3 {
        let q = Vec3::new(self.x, self.y, self.z);
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    /// The shortest turn that takes one direction to another.
    pub fn between(from: Vec3, to: Vec3) -> Self {
        let (a, b) = (from.normalized(), to.normalized());
        let w = 1.0 + a.dot(b);
        if w < 1e-9 {
            let side = if a.x.abs() < 0.7 { Vec3::X } else { Vec3::Y };
            return Self::about(a.cross(side), std::f64::consts::PI);
        }
        let axis = a.cross(b);
        Self::new(w, axis.x, axis.y, axis.z)
    }

    /// Its axis with its angle in radians (at most half a turn) as the length.
    pub fn turn(self) -> Vec3 {
        let v = Vec3::new(self.x, self.y, self.z) * if self.w < 0.0 { -1.0 } else { 1.0 };
        let s = v.length();
        if s < 1e-12 { v * 2.0 } else { v * (2.0 * s.atan2(self.w.abs()) / s) }
    }

    /// Its rows as a matrix: `rotate(v)` is `[row · v; 3]`.
    pub fn rows(self) -> [Vec3; 3] {
        let i = self.inverse();
        [i.rotate(Vec3::X), i.rotate(Vec3::Y), i.rotate(Vec3::Z)]
    }

    pub fn dot(self, o: Quat) -> f64 {
        self.w * o.w + self.x * o.x + self.y * o.y + self.z * o.z
    }

    /// The angle between two rotations, in radians.
    pub fn angle_to(self, o: Quat) -> f64 {
        2.0 * self.dot(o).abs().min(1.0).acos()
    }

    /// `u` (0..=1) of the way to `to`, the short way round.
    pub fn slerp(self, to: Quat, u: f64) -> Quat {
        let mut d = self.dot(to);
        let sign = if d < 0.0 { -1.0 } else { 1.0 };
        d = (d * sign).min(1.0);
        let angle = d.acos();
        let (a, b) = if angle < 1e-6 { (1.0 - u, u) } else { (((1.0 - u) * angle).sin() / angle.sin(), (u * angle).sin() / angle.sin()) };
        let b = b * sign;
        Quat::new(a * self.w + b * to.w, a * self.x + b * to.x, a * self.y + b * to.y, a * self.z + b * to.z)
    }
}

/// `a * b` turns by `b` first.
impl Mul for Quat {
    type Output = Quat;
    fn mul(self, o: Quat) -> Quat {
        Quat::new(
            self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        )
    }
}
