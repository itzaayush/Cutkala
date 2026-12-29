//! Steadying judged on pictures whose camera moves as it is told to: a hand's shake over a slow pan, with
//! something large that crosses the scene, a flash, a dark stretch and a cut.

use super::*;

const W: usize = 480;
const H: usize = 270;
const FPS: f64 = 60.0;

/// Smooth noise with detail of all sizes.
struct Scene(Vec<f32>);
const SIDE: usize = 1024;

impl Scene {
    fn new(seed: u32) -> Scene {
        let hash = |x: usize, y: usize, s: u32| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ s.wrapping_mul(0xC2B2_AE3D) ^ seed;
            v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
            v = (v ^ (v >> 12)).wrapping_mul(0x297A_2D39);
            ((v ^ (v >> 15)) & 0xffff) as f32 / 65535.0
        };
        let mut px = vec![0.0; SIDE * SIDE];
        for (o, amp) in [(128, 60.0f32), (32, 60.0), (8, 45.0), (4, 25.0)] {
            for (i, p) in px.iter_mut().enumerate() {
                let (x, y) = (i % SIDE, i / SIDE);
                let (cx, cy, fx, fy) = (x / o, y / o, (x % o) as f32 / o as f32, (y % o) as f32 / o as f32);
                let n = SIDE / o;
                let at = |x: usize, y: usize| hash(x % n, y % n, o as u32);
                let (a, b) = (at(cx, cy) + (at(cx + 1, cy) - at(cx, cy)) * fx, at(cx, cy + 1) + (at(cx + 1, cy + 1) - at(cx, cy + 1)) * fx);
                *p += (a + (b - a) * fy) * amp;
            }
        }
        Scene(px)
    }
    fn at(&self, x: f64, y: f64) -> f32 {
        let (x, y) = ((x * W as f64).rem_euclid(SIDE as f64), (y * W as f64).rem_euclid(SIDE as f64));
        let (x0, y0) = (x as usize % SIDE, y as usize % SIDE);
        let (x1, y1) = ((x0 + 1) % SIDE, (y0 + 1) % SIDE);
        let (fx, fy) = (x.fract() as f32, y.fract() as f32);
        let p = |x: usize, y: usize| self.0[y * SIDE + x];
        let (a, b) = (p(x0, y0) + (p(x1, y0) - p(x0, y0)) * fx, p(x0, y1) + (p(x1, y1) - p(x0, y1)) * fx);
        a + (b - a) * fy
    }
}

/// Scene to picture at `t` seconds: a slow pan and zoom, shaken by a hand.
fn camera(t: f64, shake: f64) -> Sim {
    let s = |f: f64, p: f64| (std::f64::consts::TAU * f * t + p).sin();
    let x = 0.03 * t + shake * (0.012 * s(1.3, 0.3) + 0.007 * s(2.9, 1.0) + 0.004 * s(5.3, 2.0) + 0.002 * s(9.7, 0.1));
    let y = 0.004 * t + shake * (0.010 * s(1.1, 2.0) + 0.006 * s(3.3, 0.7) + 0.004 * s(6.1, 1.2) + 0.002 * s(8.9, 2.2));
    let turn = shake * (0.010 * s(1.7, 0.4) + 0.005 * s(4.1, 1.9));
    let zoom = (0.01 * t + shake * 0.004 * s(2.1, 0.9)).exp();
    Sim { a: zoom * turn.cos(), b: zoom * turn.sin(), x, y }
}

/// A picture of `scene` through `camera`; `front` crosses it, `light` is what every pixel is multiplied by.
fn picture(scene: &Scene, camera: &Sim, front: Option<(&Scene, f64)>, light: f32) -> Vec<u8> {
    let back = camera.inverse();
    let mut out = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let p = [(x as f64 + 0.5) / W as f64 - 0.5, (y as f64 + 0.5 - H as f64 / 2.0) / W as f64];
            let front = front.filter(|(_, at)| (p[0] - at).abs() < 0.2 && p[1] > -0.2);
            let v = match front {
                Some((s, at)) => s.at(p[0] - at, p[1] * 0.98),
                None => {
                    let q = back.apply(p);
                    scene.at(q[0], q[1])
                }
            };
            out.push((v * light).clamp(0.0, 255.0) as u8);
        }
    }
    out
}

fn time(k: usize) -> Tick {
    Tick::from_seconds_f64(k as f64 / FPS)
}

fn analysed(n: usize, picture: impl Fn(usize) -> Vec<u8> + Sync + Send) -> Motion {
    let pictures: Vec<Vec<u8>> = (0..n).into_par_iter().map(picture).collect();
    let mut a = Analyser::default();
    for (k, p) in pictures.into_iter().enumerate() {
        a.push_luma(time(k), W, H, p);
    }
    let m = a.finish();
    assert_eq!(m.steps.len(), n);
    m
}

/// How much points of the scene tremble: what is left of their way after a slow path is taken off, in widths.
fn trembling(way: &[[f64; 2]]) -> f64 {
    let sigma = 0.5 * FPS;
    let reach = (3.0 * sigma) as usize;
    let mut sum = (0.0, 0.0);
    for k in reach..way.len() - reach {
        let mut mean = [0.0, 0.0, 0.0];
        for (j, p) in way[k - reach..=k + reach].iter().enumerate() {
            let w = (-((j as f64 - reach as f64) / sigma).powi(2) / 2.0).exp();
            mean = [mean[0] + p[0] * w, mean[1] + p[1] * w, mean[2] + w];
        }
        sum = (sum.0 + (way[k][0] - mean[0] / mean[2]).powi(2) + (way[k][1] - mean[1] / mean[2]).powi(2), sum.1 + 1.0);
    }
    (sum.0 / sum.1).sqrt()
}

/// The way of what shows near the corners and in the middle, shaken and steadied: how much it trembles and its
/// largest jerk.
fn left_over(plan: &Plan, shake: f64, n: usize) -> [(f64, f64); 2] {
    let mut out = [(0.0, 0.0f64); 2];
    for p in [[0.0, 0.0], [-0.3, -0.15], [0.3, 0.15], [0.3, -0.15]] {
        let shaken: Vec<[f64; 2]> = (0..n).map(|k| camera(k as f64 / FPS, shake).apply(p)).collect();
        let steadied: Vec<[f64; 2]> = shaken.iter().enumerate().map(|(k, q)| plan.back(time(k)).unwrap().inverse().apply(*q)).collect();
        for (o, way) in out.iter_mut().zip([shaken, steadied]) {
            let jerk = |w: &[[f64; 2]]| (w[0][0] - 2.0 * w[1][0] + w[2][0]).hypot(w[0][1] - 2.0 * w[1][1] + w[2][1]);
            // (in the dark nothing can be seen to jerk)
            let seen = way.windows(3).enumerate().filter(|(k, _)| !(298..=304).contains(k));
            *o = (o.0 + trembling(&way), seen.map(|(_, w)| jerk(w)).fold(o.1, f64::max));
        }
    }
    out
}

#[test]
fn a_hands_shake_is_taken_out_whatever_crosses_the_picture() {
    let (scene, front) = (Scene::new(1), Scene::new(99));
    let n = 480;
    // a flash at 3 s, nothing to see from 5 s for 4 pictures
    let light = |k: usize| match k {
        180..=181 => 2.6,
        300..=303 => 0.0,
        _ => 1.0,
    };
    let motion = analysed(n, |k| {
        let t = k as f64 / FPS;
        picture(&scene, &camera(t, 1.0), Some((&front, -0.5 + 0.13 * t)), light(k))
    });
    assert!(motion.steps.iter().all(|s| !s.cut));
    for (amount, most) in [(Amount::Light, 0.6), (Amount::Normal, 0.2), (Amount::Strong, 0.2)] {
        let plan = Plan::new(&motion, (time(0), time(n - 1)), amount, 50.0);
        let [before, after] = left_over(&plan, 1.0, n);
        let (left, jerk) = (after.0 / before.0, after.1 / before.1);
        println!(
            "{amount:?}: {:.1}% of the shake is left, {:.0}% larger, jerks of {:.1} px of 3840 where there were {:.1}",
            left * 100.0,
            (plan.zoom - 1.0) * 100.0,
            after.1 * 3840.0,
            before.1 * 3840.0
        );
        assert!(left < most && jerk < 0.35, "{amount:?} {left} {jerk}");
        assert!(plan.zoom < amount.limits().1 * 1.03, "{amount:?} {}", plan.zoom);
        // no border shows
        for k in 0..n {
            assert!(shown(&plan.back(time(k)).unwrap(), plan.aspect) > 0.9999);
        }
    }
    let read = Motion::read(&motion.bytes()).unwrap();
    assert_eq!(read, motion);
    assert!(Motion::read(b"CUTMOVE1 nonsense").is_none());
}

#[test]
fn locked_stands_still_and_a_cut_starts_anew() {
    let scenes = [Scene::new(5), Scene::new(6)];
    let n = 300;
    // the hand alone, no pan
    let shake = |t: f64| {
        let (c, still) = (camera(t, 1.0), camera(t, 0.0));
        Sim { a: c.a, b: c.b, x: c.x - still.x, y: c.y - still.y }
    };
    let motion = analysed(n, |k| picture(&scenes[usize::from(k >= 170)], &shake(k as f64 / FPS), None, 1.0));
    let cuts: Vec<usize> = motion.steps.iter().enumerate().filter(|(_, s)| s.cut).map(|(i, _)| i).collect();
    assert_eq!(cuts, [170]);
    let plan = Plan::new(&motion, (time(0), time(n - 1)), Amount::Locked, 50.0);
    let at = |k: usize| plan.back(time(k)).unwrap().inverse().apply(shake(k as f64 / FPS).apply([0.1, 0.05]));
    for (from, to) in [(0, 170), (170, n)] {
        let (a, b) = (at(from), at(to - 1));
        let far = (from..to).map(|k| (at(k)[0] - a[0]).hypot(at(k)[1] - a[1])).fold(0.0, f64::max);
        println!(
            "moves {:.1} px of 3840 at most, {:.1} from first to last; {:.1}% larger",
            far * 3840.0,
            (a[0] - b[0]).hypot(a[1] - b[1]) * 3840.0,
            (plan.zoom - 1.0) * 100.0
        );
        assert!(far * 3840.0 < 40.0, "{far}");
    }
}

#[test]
fn a_picture_without_detail_stays_as_it_is() {
    let motion = analysed(100, |_| vec![90; W * H]);
    assert!(motion.steps.iter().all(|s| s.sim() == Sim::IDENTITY && !s.cut));
    let plan = Plan::new(&motion, (time(0), time(99)), Amount::Strong, 100.0);
    assert_eq!(plan.zoom, 1.0);
    let pass = plan.pass(time(50), 0).unwrap();
    assert!((pass.inv.a - 1.0).abs() < 1e-9 && pass.inv.e.abs() < 1e-9);
}

#[test]
fn a_turned_file_is_steadied_upright() {
    // stored on its side; a step to the right there is a step down once upright
    let step = |i: i64, x: f32| Step { time: Tick(i), motion: [1.0, 0.0, x, 0.0], cut: false };
    let motion = Motion { aspect: 0.5625, steps: vec![step(0, 0.0), step(1_000_000_000_000, 0.02)] };
    let plan = Plan { path: vec![(Tick(0), Sim { x: 0.02, ..Sim::IDENTITY })], aspect: motion.aspect, zoom: 1.0 };
    let pass = plan.pass(Tick(0), 1).unwrap();
    let up = pass.upright.apply(Vec2::new(0.5, 0.5));
    assert!((up.x - 0.5).abs() < 1e-9 && (up.y - 0.52).abs() < 1e-9, "{up:?}");
    let stored = pass.inv.apply(Vec2::new(0.5, 0.5));
    assert!((stored.x - 0.52).abs() < 1e-9 && (stored.y - 0.5).abs() < 1e-9, "{stored:?}");
}
