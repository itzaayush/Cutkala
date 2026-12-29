//! Taking the background away from a person: what a clip's `remove_background` does with a mask of who is in
//! front ([`Mask`], made on a small picture by whatever [`Matter`] this computer has).
//!
//! The small mask is brought to the picture's own edges by a guided filter: around each place the mask is
//! written as a straight line of the picture's brightness, on a picture some 480 pixels wide, and the line is
//! read off at full size. [`apply`] is the processor's reference; the `OP_MATTE_*` passes of the compositor's
//! `fx.wgsl` do the same sums, and tests hold them to these.

use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use filmcraft_geom::{Affine, Vec2};
use rayon::prelude::*;

use crate::Image;
use crate::gpufx::FxOp;

/// Width of the picture the mask is fitted on.
const FITTED_WIDTH: f32 = 480.0;
/// Box radius of the guided filter, and how much the brightness must vary to be an edge.
pub const FIT_RADIUS: u32 = 4;
pub const FIT_EPS: f32 = 3e-3;
/// How much the mask itself counts beside the fit: where person and background look alike, only it knows the edge.
pub const OWN: f32 = 0.5;
/// Box radii of the surroundings whose colour is taken out of the edges.
const SPILL_RADII: [u32; 2] = [5, 5];

/// Who is in front (255) of a picture that stands upright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub alpha: Vec<u8>,
}

impl Mask {
    /// The mask in runs: a count and a value where it stays the same, 0x80 + a count and the values where not.
    pub fn pack(&self, out: &mut Vec<u8>) {
        let px = &self.alpha;
        let run = |i: usize| px[i..].iter().take(127).take_while(|v| **v == px[i]).count();
        let mut i = 0;
        while i < px.len() {
            let n = run(i);
            if n > 2 {
                out.extend([n as u8, px[i]]);
                i += n;
                continue;
            }
            let start = i;
            while i < px.len() && i - start < 127 && run(i) <= 2 {
                i += 1;
            }
            out.push(0x80 | (i - start) as u8);
            out.extend(&px[start..i]);
        }
    }

    /// A `w` x `h` mask from the front of `bytes`, which moves on past it.
    pub fn unpack(w: usize, h: usize, bytes: &mut &[u8]) -> Option<Mask> {
        let n = w.checked_mul(h).filter(|n| (1..=1 << 24).contains(n))?;
        let mut alpha = Vec::with_capacity(n);
        while alpha.len() < n {
            let (head, rest) = bytes.split_first()?;
            let count = usize::from(head & 0x7f);
            if count == 0 || alpha.len() + count > n {
                return None;
            }
            if head & 0x80 == 0 {
                let (v, rest) = rest.split_first()?;
                alpha.resize(alpha.len() + count, *v);
                *bytes = rest;
            } else {
                let (values, rest) = rest.split_at_checked(count)?;
                alpha.extend(values);
                *bytes = rest;
            }
        }
        Some(Mask { w, h, alpha })
    }

    /// The most (or least) opaque within `reach` pixels of each.
    fn spread(&self, reach: usize, most: bool) -> Mask {
        let pick = |a: u8, b: u8| if most { a.max(b) } else { a.min(b) };
        let (w, h) = (self.w, self.h);
        let mut rows = vec![0u8; w * h];
        rows.par_chunks_mut(w).zip(self.alpha.par_chunks(w)).for_each(|(out, own)| {
            for (x, o) in out.iter_mut().enumerate() {
                *o = own[x.saturating_sub(reach)..(x + reach + 1).min(w)].iter().copied().reduce(pick).unwrap_or(0);
            }
        });
        let mut alpha = vec![0u8; w * h];
        alpha.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
            let near = y.saturating_sub(reach)..(y + reach + 1).min(h);
            out.copy_from_slice(&rows[near.start * w..][..w]);
            for r in near.skip(1) {
                out.iter_mut().zip(&rows[r * w..][..w]).for_each(|(o, v)| *o = pick(*o, *v));
            }
        });
        Mask { w, h, alpha }
    }

    /// The mask at a point, in shares of it.
    fn at(&self, x: f64, y: f64) -> f32 {
        let (x, y) = ((x * self.w as f64 - 0.5) as f32, (y * self.h as f64 - 0.5) as f32);
        let (x0, y0) = (x.floor(), y.floor());
        let get =
            |x: f32, y: f32| f32::from(self.alpha[y.clamp(0.0, self.h as f32 - 1.0) as usize * self.w + x.clamp(0.0, self.w as f32 - 1.0) as usize]) / 255.0;
        let (fx, fy) = (x - x0, y - y0);
        let (a, b) = (get(x0, y0) + (get(x0 + 1.0, y0) - get(x0, y0)) * fx, get(x0, y0 + 1.0) + (get(x0 + 1.0, y0 + 1.0) - get(x0, y0 + 1.0)) * fx);
        a + (b - a) * fy
    }
}

/// What is behind the person.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Transparent,
    /// The picture's own surroundings out of focus: how far, in shares of its width.
    Blur(f32),
    /// Linear light.
    Color([f32; 3]),
}

/// The settings of a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub fill: Fill,
    /// 0..=1.
    pub softness: f32,
    /// Shares of the picture's width; less than 0 makes the person smaller.
    pub grow: f32,
    /// How much of the background's colour is taken out of the edges, 0..=1.
    pub clean: f32,
}

/// What takes the background away from one frame.
#[derive(Clone, Debug)]
pub struct Pass {
    /// The mask grown or shrunk as the settings say.
    pub mask: Arc<Mask>,
    whole: Arc<Mask>,
    /// From shares of the working image to shares of the mask.
    pub map: Affine,
    pub settings: Settings,
}

impl PartialEq for Pass {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.whole, &o.whole) && self.map == o.map && self.settings == o.settings
    }
}

/// How a working image `w` x `h` is made small for the fit: by how much, and to what size.
pub fn small(w: usize, h: usize) -> (usize, usize, usize) {
    let d = ((w.max(h) as f32 / FITTED_WIDTH).round() as usize).max(1);
    (d, w.div_ceil(d), h.div_ceil(d))
}

/// Pixels looked at across one of the small picture's.
pub fn taps(d: usize) -> usize {
    d.min(4)
}

impl Pass {
    pub fn new(mask: Arc<Mask>, map: Affine, settings: Settings) -> Pass {
        let reach = (settings.grow.abs() * mask.w as f32).round() as usize;
        let own = if reach == 0 { mask.clone() } else { Arc::new(mask.spread(reach.min(64), settings.grow > 0.0)) };
        Pass { mask: own, whole: mask, map, settings }
    }

    /// Whether the edges are the last thing to do.
    pub fn plain(&self) -> bool {
        self.settings.fill == Fill::Transparent && self.settings.clean <= 0.0
    }

    /// Half the width of the edge, in what the fit gives.
    pub fn edge(&self) -> f32 {
        0.2 + 0.3 * self.settings.softness.clamp(0.0, 1.0)
    }

    /// Box radii of the background on the small picture of a working image this wide.
    pub fn radii(&self, sw: usize) -> Vec<u32> {
        match self.settings.fill {
            Fill::Blur(share) => {
                let sigma = (share.clamp(0.0, 0.2) * sw as f32).max(1.0);
                crate::effects::gaussian_boxes(sw, sw, sigma, sigma).0
            }
            _ => SPILL_RADII.to_vec(),
        }
    }

    pub fn gpu_ok(&self) -> bool {
        let m = &self.map;
        [m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|v| v.is_finite()) && self.settings.clean.is_finite()
    }
}

/// How bright a linear colour looks, 0 to about 1.
fn brightness(c: &[f32]) -> f32 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(0.0).sqrt()
}

/// `img` between its pixels, at pixel coordinates.
fn between(img: &Image, x: f32, y: f32) -> [f32; 4] {
    let (x0, y0) = (x.floor(), y.floor());
    let get = |x: f32, y: f32| img.get(x.clamp(0.0, img.w as f32 - 1.0) as usize, y.clamp(0.0, img.h as f32 - 1.0) as usize);
    let (a, b, c, d) = (get(x0, y0), get(x0 + 1.0, y0), get(x0, y0 + 1.0), get(x0 + 1.0, y0 + 1.0));
    let (fx, fy) = (x - x0, y - y0);
    std::array::from_fn(|i| {
        let (top, low) = (a[i] + (b[i] - a[i]) * fx, c[i] + (d[i] - c[i]) * fx);
        top + (low - top) * fy
    })
}

fn boxed(img: &mut Image, radii: &[u32]) {
    FxOp::Gaussian { rx: radii.to_vec(), ry: radii.to_vec(), repeat: true }.apply(img);
}

/// Take the background of `img` away.
pub fn apply(img: &mut Image, pass: &Pass) {
    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 {
        return;
    }
    let (d, sw, sh) = small(w, h);
    let t = taps(d);
    let each = |out: &mut Image, f: &(dyn Fn(usize, usize) -> [f32; 4] + Sync)| {
        let w = out.w;
        out.px.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| row.as_chunks_mut::<4>().0.iter_mut().enumerate().for_each(|(x, p)| *p = f(x, y)));
    };
    // the pixels looked at for one of the small picture's
    let seen = |x: usize, y: usize| {
        (0..t * t).map(move |k| {
            let at = |i: usize, k: usize, n: usize| (i * d + (2 * k + 1) * d / (2 * t)).min(n - 1);
            (at(x, k % t, w), at(y, k / t, h))
        })
    };
    let mut fit = Image::new(sw, sh);
    each(&mut fit, &|x, y| {
        let g = seen(x, y).map(|(x, y)| brightness(&img.get(x, y))).sum::<f32>() / (t * t) as f32;
        let at = pass.map.apply(Vec2::new((x as f64 + 0.5) * d as f64 / w as f64, (y as f64 + 0.5) * d as f64 / h as f64));
        let p = pass.mask.at(at.x, at.y);
        [g, p, g * p, g * g]
    });
    boxed(&mut fit, &[FIT_RADIUS]);
    fit.px.as_chunks_mut::<4>().0.iter_mut().for_each(|m| {
        let a = (m[2] - m[0] * m[1]) / ((m[3] - m[0] * m[0]).max(0.0) + FIT_EPS);
        *m = [a, m[1] - a * m[0], 0.0, 0.0];
    });
    boxed(&mut fit, &[FIT_RADIUS]);
    let small_at = |x: usize, y: usize| ((x as f32 + 0.5) / d as f32 - 0.5, (y as f32 + 0.5) / d as f32 - 0.5);
    let edge = pass.edge();
    let plain = pass.plain();
    let mut cut = Image::new(w, h);
    each(&mut cut, &|x, y| {
        let c = img.get(x, y);
        let (sx, sy) = small_at(x, y);
        let [a, b, ..] = between(&fit, sx, sy);
        let at = pass.map.apply(Vec2::new((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64));
        let fitted = a * brightness(&c) + b;
        let alpha = crate::vfx::smoothstep(0.5 - edge, 0.5 + edge, fitted + (pass.mask.at(at.x, at.y) - fitted) * OWN);
        if plain {
            return c.map(|v| v * alpha);
        }
        let k = 1.0 / c[3].max(1e-6);
        [c[0] * k, c[1] * k, c[2] * k, alpha * c[3]]
    });
    if plain {
        *img = cut;
        return;
    }
    let mut rest = Image::new(sw, sh);
    each(&mut rest, &|x, y| {
        let mut sum = [0.0; 4];
        for (x, y) in seen(x, y) {
            let c = cut.get(x, y);
            let k = (1.0 - c[3]) * (1.0 - c[3]);
            (0..3).for_each(|i| sum[i] += c[i] * k);
            sum[3] += k;
        }
        sum.map(|v| v / (t * t) as f32)
    });
    boxed(&mut rest, &pass.radii(sw));
    let clean = pass.settings.clean.clamp(0.0, 1.0);
    each(img, &|x, y| {
        let c = cut.get(x, y);
        let (sx, sy) = small_at(x, y);
        let r = between(&rest, sx, sy);
        let (alpha, sure) = (c[3], (r[3] * 50.0).clamp(0.0, 1.0));
        let mut out = [0.0, 0.0, 0.0, 1.0];
        for i in 0..3 {
            let behind = r[i] / r[3].max(1e-4);
            let own = ((c[i] - (1.0 - alpha) * behind) / alpha.max(0.05)).max(0.0);
            let front = c[i] + (own - c[i]) * clean * sure;
            let back = match pass.settings.fill {
                Fill::Transparent => 0.0,
                Fill::Blur(_) => behind,
                Fill::Color(c) => c[i],
            };
            out[i] = front * alpha + back * (1.0 - alpha);
        }
        if pass.settings.fill == Fill::Transparent {
            out[3] = alpha;
        }
        out
    });
}

// ---------------------------------------------------------------- who makes the masks

/// Finds the person in a file's small pictures, one after the other.
pub trait Matter: Send {
    /// About how wide the pictures should be.
    fn width(&self) -> u32;
    /// The mask of an upright picture: `rgba` (sRGB, 8 bit), `w` x `h`.
    fn mask(&mut self, w: usize, h: usize, rgba: &[u8]) -> Result<Mask, String>;
    /// The next picture doesn't follow the one before.
    fn restart(&mut self) {}
}

/// What is to stay of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Person,
    /// Whatever stands out.
    Object,
}

/// A way of finding people or objects that this computer may have.
#[derive(Clone, Copy)]
pub struct Maker {
    pub subject: Subject,
    /// Names the masks it makes, which are kept apart from those of others.
    pub id: &'static str,
    /// Whether it reads a downloaded model.
    pub model: bool,
    pub open: fn(Option<&Path>) -> Result<Box<dyn Matter>, String>,
}

fn makers() -> &'static RwLock<Vec<Maker>> {
    static M: OnceLock<RwLock<Vec<Maker>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// Add a way of finding people; the ones added first are preferred.
pub fn register(maker: Maker) {
    let mut m = makers().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if m.iter().all(|o| o.id != maker.id) {
        m.push(maker);
    }
}

pub fn registered() -> Vec<Maker> {
    makers().read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_keeps_its_runs_and_its_edges() {
        let m = Mask {
            w: 70,
            h: 9,
            alpha: (0..630)
                .map(|i| {
                    if i % 70 < 30 {
                        0
                    } else if i % 70 < 40 {
                        (i * 37 % 251) as u8
                    } else {
                        255
                    }
                })
                .collect(),
        };
        let mut bytes = Vec::new();
        m.pack(&mut bytes);
        m.pack(&mut bytes);
        assert!(bytes.len() < 700);
        let mut rest = &bytes[..];
        assert_eq!(Mask::unpack(70, 9, &mut rest).as_ref(), Some(&m));
        assert_eq!(Mask::unpack(70, 9, &mut rest).as_ref(), Some(&m));
        assert!(rest.is_empty() && Mask::unpack(70, 9, &mut rest).is_none());
        assert!(Mask::unpack(70, 9, &mut &[0u8, 1][..]).is_none());
    }

    /// A bright person with a hard edge at x = 200 of 640; the mask knows it 3 pixels off, and coarsely.
    fn person() -> (Image, Arc<Mask>) {
        let mut img = Image::new(640, 360);
        img.px.as_chunks_mut::<4>().0.iter_mut().enumerate().for_each(|(i, p)| *p = if i % 640 < 200 { [0.6, 0.45, 0.4, 1.0] } else { [0.02, 0.2, 0.05, 1.0] });
        let mask = Mask { w: 320, h: 180, alpha: (0..320 * 180).map(|i| (128 - (i as i32 % 320 - 101) * 60).clamp(0, 255) as u8).collect() };
        (img, Arc::new(mask))
    }

    #[test]
    fn the_edge_moves_to_the_pictures_own() {
        let (img, mask) = person();
        let settings = Settings { fill: Fill::Transparent, softness: 0.2, grow: 0.0, clean: 0.0 };
        let cut = |settings: Settings| {
            let mut out = img.clone();
            apply(&mut out, &Pass::new(mask.clone(), Affine::IDENTITY, settings));
            out
        };
        let out = cut(settings);
        let alpha = |out: &Image, x: usize| out.get(x, 180)[3];
        let edge = [100, 190, 197, 199, 200, 202, 205, 210, 400].map(|x| out.get(x, 180)[3]);
        assert!(alpha(&out, 100) > 0.99 && alpha(&out, 199) > 0.9 && alpha(&out, 205) < 0.1 && alpha(&out, 400) < 0.01, "{edge:?}");
        let small = cut(Settings { grow: -0.05, ..settings });
        assert!(alpha(&small, 190) < 0.1 && alpha(&small, 120) > 0.95);
        let red = cut(Settings { fill: Fill::Color([1.0, 0.0, 0.0]), clean: 1.0, ..settings });
        assert!(red.get(500, 100)[0] > 0.99 && red.get(500, 100)[1] < 0.01 && red.get(100, 100)[1] > 0.44);
        let blur = cut(Settings { fill: Fill::Blur(0.02), ..settings });
        // the person's light doesn't leak into what is behind
        assert!((blur.get(230, 180)[0] - 0.02).abs() < 0.02 && blur.get(230, 180)[3] == 1.0);
    }
}
