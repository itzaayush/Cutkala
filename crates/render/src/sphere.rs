//! Pictures of 360° footage: the view of it that a clip shows ([`filmcraft_project::sphere`]), drawn
//! straight from the source's frame. This is the processor's reference; the compositor's
//! `sphere.wgsl` does the same sums, and tests hold it to these.

use std::sync::Arc;

use filmcraft_color::{InputTransform, normalize_c, normalize_y, to_linear, ycbcr_to_rgb};
use filmcraft_frame::{PixelData, Region, VideoFrame};
use filmcraft_media::SharedSource;
use filmcraft_project::{Project, TrackItem, sphere};
use filmcraft_sphere::{BACK, FRONT, Layout, Quat, Rig, Sphere, Stitch, Vec3, View, follow::Gray, sample, stitch::LensPair};
use filmcraft_time::Tick;
use rayon::prelude::*;

use crate::Image;

/// A picture that is shown this much smaller, in pixels of the source for each one drawn, is still
/// sampled once.
pub const ONE_SAMPLE: f64 = 1.25;
/// The most samples across a drawn pixel.
pub const MAX_TAPS: u32 = 4;

/// What draws one frame of a clip's 360° view.
#[derive(Clone, Debug)]
pub struct Pass {
    pub layout: Layout,
    pub rig: Rig,
    pub stitch: Arc<Stitch>,
    pub view: View,
    /// View axes to the camera body's.
    pub turn: Quat,
    /// 0..=1 and -1..=1, see [`sample::lens_samples`].
    pub softness: f64,
    pub distance: f64,
}

impl PartialEq for Pass {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.stitch, &o.stitch)
            && (self.layout, self.rig, self.view, self.turn, self.softness, self.distance) == (o.layout, o.rig, o.view, o.turn, o.softness, o.distance)
    }
}

impl Pass {
    /// The view `item` has at clip time `t` of `frame`, a picture of `src`. None without a view, and for
    /// media that is offline.
    pub fn of(project: &Project, item: &TrackItem, src: &SharedSource, frame: &VideoFrame, t: Tick) -> Option<Pass> {
        let reframe = sphere::reframe_of(item).filter(|_| !src.is_offline_slate())?;
        let layout = project.resolve_media(item.item).and_then(|(_, m, _)| m.interpret.sphere).unwrap_or(Layout::Equirect);
        let known = src.sphere().filter(|s| s.layout == layout).unwrap_or_else(|| Arc::new(Sphere::new(layout, None, None)));
        let view = sphere::view_at(reframe, t);
        let (steady, strength) = sphere::steady_of(reframe);
        Some(Pass {
            layout,
            rig: known.rig.unwrap_or_else(Rig::nominal),
            stitch: known.stitch(),
            view,
            turn: known.body_from_view(&view, frame.pts.seconds(), steady, strength),
            softness: reframe.f64_at("seam_softness", t) / 100.0,
            distance: reframe.f64_at("seam_distance", t) / 100.0,
        })
    }

    /// The direction of the camera body that the middle of pixel (`x`, `y`) of a `w` x `h` picture
    /// shows; between pixels for fractions.
    fn direction(&self, x: f64, y: f64, w: f64, h: f64) -> Vec3 {
        self.turn.rotate(self.view.ray(x + 0.5 - w * 0.5, h * 0.5 - y - 0.5, w, h))
    }

    /// Pixels of the source, whose picture (of one lens, or the whole sphere) is `side` wide, for each
    /// pixel drawn at a direction, `step` radians from the next.
    fn footprint(&self, body: Vec3, step: f64, side: f64) -> f64 {
        match self.layout {
            Layout::Equirect => step * side / std::f64::consts::TAU,
            Layout::DualFisheye => {
                // a lens stretches what is far from its axis
                let theta = body.y.abs().min(1.0).acos();
                step * side * self.rig.lenses[0].focal[0] * if theta > 1e-3 { theta / theta.sin() } else { 1.0 }
            }
        }
    }
}

/// Samples across a drawn pixel for a [`Pass::footprint`].
pub(crate) fn taps(footprint: f64) -> u32 {
    if footprint > ONE_SAMPLE { (footprint.ceil() as u32).clamp(1, MAX_TAPS) } else { 1 }
}

/// Decoded samples of a picture.
pub(crate) enum Texels {
    /// Luma, and chroma at `chroma` pixels: signals before the matrix.
    Yuv { luma: Vec<f32>, cb: Vec<f32>, cr: Vec<f32>, chroma: (usize, usize) },
    /// Linear light.
    Rgba(Vec<[f32; 4]>),
}

/// A picture to sample: a whole one, or a part of columns of it.
pub(crate) struct Picture<'a> {
    pub(crate) texels: Arc<Texels>,
    pub(crate) size: (usize, usize),
    /// First column and how many.
    pub(crate) part: (usize, usize),
    /// Goes on at the other side, as an equirect picture does.
    pub(crate) wraps: bool,
    pub(crate) frame: &'a VideoFrame,
    pub(crate) input: Option<&'a InputTransform>,
}

impl Texels {
    pub(crate) fn of(frame: &VideoFrame) -> Texels {
        let owned;
        let frame = match &frame.data {
            PixelData::Nv12(_) => match frame.cpu_pixels() {
                Ok(f) => {
                    owned = f;
                    &owned
                }
                Err(e) => {
                    log::warn!("a 360° picture could not be read back: {e}");
                    return Texels::Rgba(Vec::new());
                }
            },
            _ => frame,
        };
        let (w, h) = (frame.width as usize, frame.height as usize);
        let range = frame.color.range;
        fn plane<T: Copy + Into<u32> + Sync>(p: &[T], f: impl Fn(u32) -> f32 + Sync) -> Vec<f32> {
            p.par_iter().map(|v| f((*v).into())).collect()
        }
        let yuv = |[luma, cb, cr]: [Vec<f32>; 3], (sx, sy): (u32, u32)| {
            let chroma = (w.div_ceil(1 << sx), h.div_ceil(1 << sy));
            let whole = luma.len() >= w * h && cb.len().min(cr.len()) >= chroma.0 * chroma.1;
            if whole { Texels::Yuv { luma, cb, cr, chroma } } else { Texels::Rgba(Vec::new()) }
        };
        match &frame.data {
            PixelData::Yuv8 { planes: [y, u, v], chroma, .. } => {
                let c = |v| normalize_c(v, 8, range);
                yuv([plane(y, |v| normalize_y(v, 8, range)), plane(u, c), plane(v, c)], chroma.shifts())
            }
            PixelData::Yuv16 { planes: [y, u, v], chroma, bits, .. } => {
                let c = |v| normalize_c(v, *bits, range);
                yuv([plane(y, |v| normalize_y(v, *bits, range)), plane(u, c), plane(v, c)], chroma.shifts())
            }
            _ => Texels::Rgba(frame.to_linear_f32().as_chunks::<4>().0.to_vec()),
        }
    }
}

/// The Catmull-Rom weights of the four samples around a point `f` (0..1) past the second.
fn cubic(f: f32) -> [f32; 4] {
    let (f2, f3) = (f * f, f * f * f);
    [-0.5 * f3 + f2 - 0.5 * f, 1.5 * f3 - 2.5 * f2 + 1.0, -1.5 * f3 + 2.0 * f2 + 0.5 * f, 0.5 * f3 - 0.5 * f2]
}

impl Picture<'_> {
    /// The mix of samples around a point (shares of the part): of four by four with `sharp`, of two by
    /// two without. `size` and `part` are the plane's.
    fn mix<const N: usize>(&self, at: [f64; 2], (w, h): (usize, usize), (first, n): (usize, usize), sharp: bool, get: impl Fn(usize) -> [f32; N]) -> [f32; N] {
        let (x, y) = (at[0] * n as f64 - 0.5, at[1] * h as f64 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let weights = |f: f32| if sharp { cubic(f) } else { [0.0, 1.0 - f, f, 0.0] };
        let (wx, wy) = (weights((x - x0) as f32), weights((y - y0) as f32));
        let mut sum = [0.0; N];
        for (j, wy) in wy.into_iter().enumerate().filter(|w| w.1 != 0.0) {
            let row = (y0 as i64 + j as i64 - 1).clamp(0, h as i64 - 1) as usize;
            for (i, wx) in wx.into_iter().enumerate().filter(|w| w.1 != 0.0) {
                let column = x0 as i64 + i as i64 - 1;
                let column = if self.wraps { column.rem_euclid(n as i64) } else { column.clamp(0, n as i64 - 1) } as usize;
                let v = get(row * w + first + column);
                (0..N).for_each(|c| sum[c] += v[c] * wx * wy);
            }
        }
        sum
    }

    /// Linear light at a point, in shares of the part.
    pub(crate) fn at(&self, at: [f64; 2], sharp: bool) -> [f32; 3] {
        match &*self.texels {
            Texels::Rgba(px) => {
                let [r, g, b, _] = self.mix(at, self.size, self.part, sharp, |i| px.get(i).copied().unwrap_or([0.0; 4]));
                [r.max(0.0), g.max(0.0), b.max(0.0)]
            }
            Texels::Yuv { luma, cb, cr, chroma } => {
                let get = |p: &[f32], i: usize| p.get(i).copied().unwrap_or(0.0);
                let [y] = self.mix(at, self.size, self.part, sharp, |i| [get(luma, i)]);
                let part = (self.part.0 * chroma.0 / self.size.0, self.part.1 * chroma.0 / self.size.0);
                let [u, v] = self.mix(at, *chroma, part, false, |i| [get(cb, i), get(cr, i)]);
                let rgb = ycbcr_to_rgb(y, u, v, self.frame.color.matrix).map(|v| v.clamp(0.0, 1.0));
                match self.input {
                    Some(t) => t.apply(rgb.map(|v| t.table.lookup(v))),
                    None => rgb.map(|v| to_linear(v, self.frame.color.transfer)),
                }
            }
        }
    }
}

/// Both lenses' pictures of a dual fisheye `frame` in linear light, at most `side` pixels square: what
/// [`filmcraft_sphere::stitch::measure`] compares.
pub fn lens_pair(frame: &VideoFrame, side: usize) -> Option<LensPair> {
    let own = |i: usize| match frame.halves() {
        Some(h) => (*h[i]).clone(),
        None => {
            let w = frame.width as usize / 2;
            frame.cropped(Region { x: i * w, y: 0, w, h: frame.height as usize })
        }
    };
    let light = |f: VideoFrame| {
        let n = (f.width as usize).div_ceil(side.max(1)).max(1);
        let (w, h, px) = f.to_linear_f32_decimated(n);
        (w == h).then(|| (w, px.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>()))
    };
    let ((side, back), (other, front)) = (light(own(BACK))?, light(own(FRONT))?);
    (side == other).then_some(LensPair { side, back, front })
}

/// The brightness of everything around the camera as a small equirect picture, `width` pixels wide.
/// `turn`: the picture's axes to the camera body's.
pub fn brightness(frame: &VideoFrame, layout: Layout, rig: &Rig, turn: Quat, width: usize) -> Option<Gray> {
    let height = width / 2;
    // a large picture is thinned first, which is faster and keeps it from flickering
    let small = |f: &VideoFrame, across: usize| {
        let f = f.cpu_pixels().ok()?;
        let f = f.box_decimated((f.width as usize / across.max(1)).max(1)).unwrap_or(f);
        Some((f.luma8(), f.width as usize, f.height as usize))
    };
    let pictures = match (layout, frame.halves()) {
        (Layout::DualFisheye, Some(h)) => vec![small(&h[BACK], width)?, small(&h[FRONT], width)?],
        _ => vec![small(frame, width * 2)?],
    };
    let rows = turn.rows();
    let pick = |p: &(Vec<u8>, usize, usize), x: f64, y: f64| {
        let at = |v: f64, n: usize| ((v.max(0.0) * n as f64) as usize).min(n.saturating_sub(1));
        p.0.get(at(y, p.2) * p.1 + at(x, p.1)).map_or(0.0, |v| f32::from(*v) / 255.0)
    };
    let columns: Vec<(f64, f64)> = (0..width).map(|x| (((x as f64 + 0.5) / width as f64 - 0.5) * std::f64::consts::TAU).sin_cos()).collect();
    let mut pixels = vec![0.0; width * height];
    pixels.par_chunks_mut(width.max(1)).enumerate().for_each(|(y, row)| {
        let (up, level) = ((0.5 - (y as f64 + 0.5) / height as f64) * std::f64::consts::PI).sin_cos();
        for (px, (s, c)) in row.iter_mut().zip(&columns) {
            let d = Vec3::new(s * level, c * level, up);
            let body = Vec3::new(rows[0].dot(d), rows[1].dot(d), rows[2].dot(d));
            if layout == Layout::Equirect {
                let [x, y] = sample::equirect_at(body);
                *px = pictures.first().map_or(0.0, |p| pick(p, x, y));
                continue;
            }
            let lens = if body.y < 0.0 { BACK } else { FRONT };
            let Some(([x, y], _)) = rig.lenses[lens].project(body) else { continue };
            *px = match pictures.as_slice() {
                [both] => pick(both, (x.clamp(0.0, 1.0) + lens as f64) * 0.5, y),
                apart => apart.get(lens).map_or(0.0, |p| pick(p, x, y)),
            };
        }
    });
    Some(Gray { width, height, pixels })
}

/// The view `pass` of `frame` as a `w` x `h` working image. `input`: the colour management of a frame
/// that needs more than the default decode.
pub fn draw(frame: &VideoFrame, pass: &Pass, w: usize, h: usize, input: Option<&InputTransform>) -> Image {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let picture = |f: &'_ VideoFrame, texels: Arc<Texels>, part: (usize, usize)| -> (Arc<Texels>, (usize, usize), (usize, usize)) {
        (texels, (f.width as usize, f.height as usize), part)
    };
    let parts = match (pass.layout, frame.halves()) {
        (Layout::Equirect, _) => vec![picture(frame, Arc::new(Texels::of(frame)), (0, fw))],
        (Layout::DualFisheye, Some(halves)) => halves.iter().map(|f| picture(f, Arc::new(Texels::of(f)), (0, f.width as usize))).collect(),
        (Layout::DualFisheye, None) => {
            let texels = Arc::new(Texels::of(frame));
            vec![picture(frame, texels.clone(), (0, fw / 2)), picture(frame, texels, (fw / 2, fw / 2))]
        }
    };
    let wraps = pass.layout == Layout::Equirect;
    let pictures: Vec<Picture> = parts.into_iter().map(|(texels, size, part)| Picture { texels, size, part, wraps, frame, input }).collect();
    let mut out = Image::new(w, h);
    if fw == 0 || fh == 0 || w == 0 || h == 0 {
        return out;
    }
    let (ow, oh) = (w as f64, h as f64);
    let side = if wraps { fw as f64 } else { fh as f64 };
    out.px.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (x as f64, y as f64);
            let middle = pass.direction(x, y, ow, oh);
            let step = (pass.direction(x + 1.0, y, ow, oh) - middle).length().max((pass.direction(x, y + 1.0, ow, oh) - middle).length());
            let n = taps(pass.footprint(middle, step, side));
            let mut sum = [0.0f32; 3];
            for (i, j) in (0..n * n).map(|k| (k % n, k / n)) {
                let off = |k: u32| (f64::from(k) + 0.5) / f64::from(n) - 0.5;
                let d = if n == 1 { middle } else { pass.direction(x + off(i), y + off(j), ow, oh) };
                match pictures.as_slice() {
                    [whole] => {
                        let c = whole.at(sample::equirect_at(d), n < 3);
                        (0..3).for_each(|k| sum[k] += c[k]);
                    }
                    lenses => {
                        let parts = sample::lens_samples(&pass.rig, &pass.stitch, d, pass.softness, pass.distance);
                        for (lens, part) in lenses.iter().zip(parts).filter(|(_, p)| p.share > 0.0) {
                            let c = lens.at(part.at, n < 3);
                            (0..3).for_each(|k| sum[k] += c[k] * part.gain[k] * part.share as f32);
                        }
                    }
                }
            }
            let [r, g, b] = sum.map(|v| v / (n * n) as f32);
            *px = [r, g, b, 1.0];
        }
    });
    out
}
