//! The camera that looks around in a 360° picture.
//!
//! It projects the sphere from a point `curve` radii behind its middle: 0 is an ordinary lens with
//! straight lines, 1 the stereographic view of a tiny planet, and everything between is a wider lens
//! that bends lines gently. With `θ` the angle from the view's axis,
//! `r = f (1 + curve) sin θ / (curve + cos θ)`.

use crate::math::{Quat, Vec3};

/// Where the camera looks and how much it sees. Angles are in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// To the right.
    pub pan: f64,
    /// Up.
    pub tilt: f64,
    /// Clockwise turn of the camera, so the picture turns counter-clockwise.
    pub roll: f64,
    /// Seen across the longer side of the frame.
    pub fov: f64,
    /// 0..=1, see the module.
    pub curve: f64,
}

/// Ready-made views; panning stays as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Flat,
    Wide,
    UltraWide,
    TinyPlanet,
    CrystalBall,
}

impl Default for View {
    fn default() -> Self {
        Look::Wide.applied(View { pan: 0.0, tilt: 0.0, roll: 0.0, fov: 0.0, curve: 0.0 })
    }
}

impl Look {
    pub const ALL: [Look; 5] = [Look::Flat, Look::Wide, Look::UltraWide, Look::TinyPlanet, Look::CrystalBall];

    pub fn label(self) -> &'static str {
        match self {
            Look::Flat => "Flat",
            Look::Wide => "Wide",
            Look::UltraWide => "Ultra-wide",
            Look::TinyPlanet => "Tiny planet",
            Look::CrystalBall => "Crystal ball",
        }
    }

    pub fn applied(self, view: View) -> View {
        let level = View { tilt: if view.tilt.abs() > 80.0 { 0.0 } else { view.tilt }, ..view };
        match self {
            Look::Flat => View { fov: 90.0, curve: 0.0, ..level },
            Look::Wide => View { fov: 115.0, curve: 0.2, ..level },
            Look::UltraWide => View { fov: 150.0, curve: 0.5, ..level },
            Look::TinyPlanet => View { tilt: -90.0, fov: 290.0, curve: 1.0, ..view },
            Look::CrystalBall => View { fov: 235.0, curve: 1.0, ..level },
        }
    }
}

pub const MIN_FOV: f64 = 20.0;

impl View {
    /// View axes to the axes it looks around in.
    pub fn rotation(&self) -> Quat {
        Quat::about(Vec3::Z, -self.pan.to_radians()) * Quat::about(Vec3::X, self.tilt.to_radians()) * Quat::about(Vec3::Y, self.roll.to_radians())
    }

    /// The view with this rotation, and this one's field of view and curve. Pan stays within half a
    /// turn of this view's, so that numbers don't jump.
    pub fn turned_to(&self, rotation: Quat) -> View {
        let forward = rotation.rotate(Vec3::Y);
        let tilt = forward.z.clamp(-1.0, 1.0).asin();
        // looking straight up or down, pan and roll turn the same way: keep the roll
        let (pan, roll) = if forward.x.hypot(forward.y) < 1e-6 {
            let level = Quat::about(Vec3::X, tilt) * Quat::about(Vec3::Y, self.roll.to_radians());
            let right = (rotation * level.inverse()).rotate(Vec3::X);
            (-right.y.atan2(right.x), self.roll.to_radians())
        } else {
            let pan = forward.x.atan2(forward.y);
            let level = Quat::about(Vec3::Z, -pan) * Quat::about(Vec3::X, tilt);
            let right = level.inverse().rotate(rotation.rotate(Vec3::X));
            (pan, -right.z.atan2(right.x))
        };
        let pan = pan.to_degrees();
        View { pan: pan + ((self.pan - pan) / 360.0).round() * 360.0, tilt: tilt.to_degrees(), roll: roll.to_degrees(), ..*self }
    }

    /// The widest field of view its curve can show.
    pub fn max_fov(&self) -> f64 {
        (2.0 * (-self.curve.clamp(0.0, 1.0)).acos().to_degrees() - 10.0).min(340.0)
    }

    pub fn clamped(&self) -> View {
        let v = View { curve: self.curve.clamp(0.0, 1.0), tilt: self.tilt.clamp(-90.0, 90.0), ..*self };
        View { fov: v.fov.clamp(MIN_FOV, v.max_fov()), ..v }
    }

    /// The focal length for a frame, in the frame's own unit.
    pub fn focal(&self, width: f64, height: f64) -> f64 {
        let v = self.clamped();
        let (half, d) = ((v.fov * 0.5).to_radians(), v.curve);
        width.max(height) * 0.5 * (d + half.cos()) / ((1.0 + d) * half.sin())
    }

    /// The direction, in view axes, that shows `x` right of and `y` above the middle of a
    /// `width` x `height` frame.
    pub fn ray(&self, x: f64, y: f64, width: f64, height: f64) -> Vec3 {
        let d = self.curve.clamp(0.0, 1.0);
        let r = x.hypot(y);
        if r < 1e-12 {
            return Vec3::Y;
        }
        let k = r / (self.focal(width, height) * (1.0 + d));
        let theta = k.atan() + (k * d / (1.0 + k * k).sqrt()).asin();
        let (s, c) = theta.sin_cos();
        Vec3::new(s * x / r, c, s * y / r)
    }

    /// Where a direction in view axes shows: right of and above the middle. `None` behind the view.
    pub fn point(&self, ray: Vec3, width: f64, height: f64) -> Option<[f64; 2]> {
        let d = self.curve.clamp(0.0, 1.0);
        let ray = ray.normalized();
        let depth = d + ray.y;
        if depth < 1e-3 {
            return None;
        }
        let k = self.focal(width, height) * (1.0 + d) / depth;
        Some([ray.x * k, ray.z * k])
    }

    /// The view after a hand on a `width` x `height` frame pulled the point `from` to `to` (right of and
    /// above the middle): what was at `from` shows at `to`. The horizon stays as it leans, unless the view
    /// is a planet's, which turns like a ball.
    pub fn dragged(&self, from: [f64; 2], to: [f64; 2], width: f64, height: f64) -> View {
        let v = self.clamped();
        let ray = |p: [f64; 2]| v.ray(p[0], p[1], width, height).normalized();
        let turn = v.rotation();
        let held = turn.rotate(ray(from));
        if v.curve > 0.8 && v.tilt.abs() > 60.0 {
            return v.turned_to(Quat::between(turn.rotate(ray(to)), held) * turn);
        }
        // tilt first, so that the point has the right height, then pan
        let at = Quat::about(Vec3::Y, v.roll.to_radians()).rotate(ray(to));
        let (reach, lean) = (at.y.hypot(at.z), at.z.atan2(at.y));
        let up = (held.z / reach.max(1e-9)).clamp(-1.0, 1.0).asin();
        let half = std::f64::consts::PI;
        let near = |a: f64| a - ((a - v.tilt.to_radians()) / (2.0 * half)).round() * 2.0 * half;
        let (a, b) = (near(up - lean), near(half - up - lean));
        let off = |a: f64| (a - v.tilt.to_radians()).abs();
        let tilt = if off(a) <= off(b) { a } else { b }.clamp(-half / 2.0, half / 2.0);
        let level = Quat::about(Vec3::X, tilt).rotate(at);
        let pan = (held.x.atan2(held.y) - level.x.atan2(level.y)).to_degrees();
        View { pan: pan + ((v.pan - pan) / 360.0).round() * 360.0, tilt: tilt.to_degrees(), ..v }
    }

    /// The view `factor` times as close, evenly to the eye.
    pub fn zoomed(&self, factor: f64) -> View {
        let v = self.clamped();
        let fov = ((v.fov * 0.25).to_radians().tan() / factor.max(1e-6)).atan().to_degrees() * 4.0;
        View { fov, ..v }.clamped()
    }

    /// `u` (0..=1) of the way to `to`: the whole direction turns as one, the short way round, and the
    /// zoom changes evenly to the eye.
    pub fn towards(&self, to: &View, u: f64) -> View {
        let (a, b) = (self.clamped(), to.clamped());
        let zoom = |v: &View| (v.fov * 0.25).to_radians().tan().ln();
        let z = zoom(&a) + (zoom(&b) - zoom(&a)) * u;
        let mixed = View { fov: z.exp().atan().to_degrees() * 4.0, curve: a.curve + (b.curve - a.curve) * u, pan: a.pan + (b.pan - a.pan) * u, ..a };
        mixed.turned_to(a.rotation().slerp(b.rotation(), u))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f64, f64) = (1080.0, 1920.0);

    #[test]
    fn a_point_and_its_direction_agree() {
        for look in Look::ALL {
            let v = look.applied(View::default());
            for (x, y) in [(0.0, 0.0), (500.0, 900.0), (-300.0, 20.0), (1.0, -959.0)] {
                let p = v.point(v.ray(x, y, SIZE.0, SIZE.1), SIZE.0, SIZE.1).unwrap();
                assert!((p[0] - x).abs() < 1e-6 && (p[1] - y).abs() < 1e-6, "{look:?}: {p:?} for {x}, {y}");
            }
            // the longer side shows the field of view
            let edge = v.ray(0.0, SIZE.1 / 2.0, SIZE.0, SIZE.1);
            assert!((2.0 * edge.z.atan2(edge.y).to_degrees() - v.fov).abs() < 1e-6, "{look:?}");
        }
    }

    #[test]
    fn a_view_is_what_its_numbers_say() {
        let look = |pan, tilt, roll| View { pan, tilt, roll, ..View::default() }.rotation();
        let near = |a: Vec3, b: Vec3| assert!((a - b).length() < 1e-9, "{a:?} for {b:?}");
        near(look(90.0, 0.0, 0.0).rotate(Vec3::Y), Vec3::X);
        near(look(0.0, 90.0, 0.0).rotate(Vec3::Y), Vec3::Z);
        near(look(0.0, 0.0, 90.0).rotate(Vec3::X), Vec3::Z * -1.0);
        for (pan, tilt, roll) in [(30.0, 40.0, -20.0), (-170.0, -89.0, 100.0), (400.0, 10.0, 0.0), (20.0, 90.0, 15.0), (75.0, -90.0, 0.0)] {
            let v = View { pan, tilt, roll, ..View::default() };
            let back = v.turned_to(v.rotation());
            assert!((back.pan - pan).abs() < 1e-5 && (back.tilt - tilt).abs() < 1e-5 && (back.roll - roll).abs() < 1e-5, "{v:?}: {back:?}");
        }
    }

    #[test]
    fn a_pulled_point_stays_under_the_hand() {
        let off = |v: &View, from: [f64; 2], to: [f64; 2]| {
            let after = v.dragged(from, to, SIZE.0, SIZE.1);
            let ray = v.rotation().rotate(v.ray(from[0], from[1], SIZE.0, SIZE.1));
            let p = after.point(after.rotation().inverse().rotate(ray), SIZE.0, SIZE.1).unwrap();
            ((p[0] - to[0]).hypot(p[1] - to[1]), after)
        };
        for look in Look::ALL {
            for (pan, tilt, roll) in [(0.0, 0.0, 0.0), (170.0, 20.0, 0.0), (-40.0, -35.0, 25.0)] {
                let v = look.applied(View { pan, tilt, roll, ..View::default() });
                for (from, to) in [([0.0, 0.0], [200.0, 100.0]), ([-300.0, 200.0], [-100.0, -150.0]), ([100.0, -300.0], [90.0, -310.0])] {
                    let (px, after) = off(&v, from, to);
                    // a level horizon leaves some points near the edge of a crystal ball out of reach
                    let near = if look == Look::CrystalBall { 20.0 } else { 1e-3 };
                    assert!(px < near, "{look:?} {v:?}: {px} pixels off");
                    assert!((after.pan - v.pan).abs() < 180.0 && (look == Look::TinyPlanet || after.roll == v.roll), "{after:?}");
                }
            }
        }
        // straight up is as far as it goes
        let v = Look::Flat.applied(View { tilt: 75.0, ..View::default() });
        let up = v.dragged([0.0, 800.0], [0.0, -800.0], SIZE.0, SIZE.1);
        assert!(up.tilt == 90.0 && up.pan.is_finite(), "{up:?}");
        let near = v.zoomed(2.0);
        assert!(near.fov < v.fov && (near.zoomed(0.5).fov - v.fov).abs() < 1e-9);
        assert_eq!(v.zoomed(1e9).fov, MIN_FOV);
    }

    #[test]
    fn a_move_goes_the_short_way_and_over_the_top_without_a_jump() {
        let at = |pan, tilt| View { pan, tilt, ..View::default() };
        assert!((at(170.0, 0.0).towards(&at(-170.0, 0.0), 0.5).rotation().angle_to(at(180.0, 0.0).rotation())).abs() < 1e-9);
        let (a, b) = (at(0.0, 60.0), at(180.0, 60.0));
        let mut last = a.rotation();
        for i in 1..=200 {
            let v = a.towards(&b, f64::from(i) / 200.0);
            assert!(v.rotation().angle_to(last) < 0.03, "a jump at {i}: {v:?}");
            last = v.rotation();
        }
        assert!(last.angle_to(b.rotation()) < 1e-6);
    }
}
