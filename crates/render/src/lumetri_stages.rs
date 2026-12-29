//! Color Grading's later sections, evaluated to plain numbers for a frame: Creative ▸ Look, Color
//! Wheels and Curves ([`Advanced`]), then HSL Secondary ([`Secondary`]).
//!
//! `apply` is the CPU's arithmetic, used by the effect itself and by [`crate::gpufx::FxOp`]; the
//! GPU's passes (`fx.wgsl`) reproduce it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_color::{GradeSpace, Lut, hsl_to_rgb, rgb_to_hsl};
use filmcraft_project::EffectInstance;
use rayon::prelude::*;

use crate::effects::{
    FxCtx, apply_look, b, boxes_for_gauss, choice, curve_lut, curve_param, f, grade_space, hue_lut, is_identity_curve, on, text, vs_sat_lut, wheel_rgb,
    within_unit,
};
use crate::image::Image;

/// Entries of a curve's table.
pub const CURVE_N: usize = 1024;

/// The curves, by their place in [`CurveTables`]. The first four grade tones, the rest hue,
/// saturation and lightness.
const CURVES: [&str; 9] = ["curve_luma", "curve_red", "curve_green", "curve_blue", "hue_vs_sat", "hue_vs_hue", "hue_vs_luma", "luma_vs_sat", "sat_vs_sat"];
const HVS: usize = 4;
const HVH: usize = 5;
const HVL: usize = 6;
const LVS: usize = 7;
const SVS: usize = 8;
const TONE: u32 = 0b1111;

/// The section's curves as tables: entry `i` of curve `c` is channel `c % 4` of
/// `data[c / 4 * CURVE_N + i]`, as the GPU reads it. A neutral curve is not `present`.
#[derive(Debug)]
pub struct CurveTables {
    /// Bit `c` set: curve `c` has a table.
    pub present: u32,
    pub data: Vec<[f32; 4]>,
    finite: bool,
}

type Points = [Option<Vec<[f32; 2]>>; 9];

impl CurveTables {
    /// The tables of `points`, kept for the next frame: they cost more than the rest of the
    /// evaluation, and the GPU uploads them once.
    fn of(points: Points) -> Option<Arc<Self>> {
        static KEPT: Mutex<VecDeque<(Points, Arc<CurveTables>)>> = Mutex::new(VecDeque::new());
        if points.iter().all(Option::is_none) {
            return None;
        }
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, tables)) = kept.iter().find(|(p, _)| *p == points) {
            return Some(tables.clone());
        }
        let mut out = CurveTables { present: 0, data: vec![[0.0; 4]; CURVE_N * CURVES.len().div_ceil(4)], finite: true };
        for (c, points) in points.iter().enumerate() {
            let table = match (points, c) {
                (None, _) => None,
                (Some(p), 0..HVS) => Some(curve_lut(p, CURVE_N)),
                (Some(p), HVS..=HVL) => hue_lut(p, CURVE_N),
                (Some(p), _) => vs_sat_lut(p, CURVE_N),
            };
            let Some(table) = table else { continue };
            out.present |= 1 << c;
            out.finite &= table.iter().all(|v| v.is_finite());
            for (d, v) in out.data.iter_mut().skip(c / 4 * CURVE_N).zip(table) {
                d[c % 4] = v;
            }
        }
        let out = Arc::new(out);
        kept.push_front((points, out.clone()));
        kept.truncate(16);
        Some(out)
    }

    fn has(&self, c: usize) -> bool {
        self.present >> c & 1 != 0
    }

    #[inline]
    fn sample(&self, c: usize, hdr: bool, x: f32) -> f32 {
        let l = |i: usize| self.data[c / 4 * CURVE_N + i][c % 4];
        // above HDR White a curve continues with slope 1 from its end point
        if hdr && x > 1.0 {
            return l(CURVE_N - 1) + (x - 1.0);
        }
        let p = x.clamp(0.0, 1.0) * (CURVE_N - 1) as f32;
        let i = p as usize;
        let j = (i + 1).min(CURVE_N - 1);
        l(i) + (l(j) - l(i)) * (p - i as f32)
    }
}

fn grade_ok(grade: GradeSpace) -> bool {
    match grade {
        GradeSpace::Sdr => true,
        GradeSpace::Pq { white, norm } => white.is_finite() && norm.is_finite() && norm > 0.0,
        GradeSpace::Hlg { white, ootf } => white.is_finite() && ootf.exponent().is_finite() && ootf.exponent() > -1.0,
    }
}

/// Look, wheels and curves, on one grading signal.
#[derive(Clone, Debug)]
pub struct Advanced {
    pub grade: GradeSpace,
    /// Creative ▸ Look as a LUT ("Browse…" / built-in), which takes precedence over the menu.
    pub look_lut: Option<Arc<Lut>>,
    /// The menu's own look (0: none).
    pub look: u32,
    /// Intensity / 100.
    pub look_k: f32,
    /// What each wheel adds (shadows, midtones) or multiplies by, less one (highlights).
    pub wheels: Option<[[f32; 3]; 3]>,
    pub curves: Option<Arc<CurveTables>>,
}

impl PartialEq for Advanced {
    fn eq(&self, o: &Self) -> bool {
        let same_lut = match (&self.look_lut, &o.look_lut) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let same_curves = match (&self.curves, &o.curves) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_lut && same_curves && (self.grade, self.look, self.look_k, self.wheels) == (o.grade, o.look, o.look_k, o.wheels)
    }
}

impl Advanced {
    /// None when every one of these sections leaves the picture alone.
    pub fn eval(e: &EffectInstance, cx: &FxCtx) -> Option<Self> {
        let (creative_on, curves_on, wheels_on) = (on(e, "creative_on"), on(e, "curves_on"), on(e, "wheels_on"));
        let mut points: Points = Default::default();
        if curves_on {
            for (c, (slot, id)) in points.iter_mut().zip(CURVES).enumerate() {
                *slot = curve_param(e, id, cx).filter(|p| if c < HVS { !is_identity_curve(p) } else { !p.is_empty() });
            }
        }
        let curves = CurveTables::of(points);
        let look_lut = if creative_on { crate::luts::resolve(cx.project, text(e, "look_lut")) } else { None };
        let look = if creative_on && look_lut.is_none() { choice(e, "look") } else { 0 };
        let v2 = |id: &str| e.param(id).map(|p| p.vec2_at(cx.t)).unwrap_or_default();
        let wheel = |id: &str| (wheel_rgb(v2(id)), f(e, &format!("{id}_l"), cx) / 100.0);
        let all = [wheel("wheel_shadows"), wheel("wheel_midtones"), wheel("wheel_highlights")];
        let turned = wheels_on && (all.iter().any(|(rgb, _)| rgb.iter().any(|v| v.abs() > 1e-5)) || all.iter().map(|(_, l)| l.abs()).sum::<f32>() > 1e-5);
        let wheels = turned.then(|| {
            let [(sh, ls), (md, lm), (hi, lh)] = all;
            // lift (shadows), gamma-ish (midtones), gain (highlights)
            [sh.map(|v| v * 0.3 + ls * 0.3), md.map(|v| v * 0.3 + lm * 0.3), hi.map(|v| v * 0.5 + lh * 0.5)]
        });
        if curves.is_none() && look_lut.is_none() && look == 0 && wheels.is_none() {
            return None;
        }
        // HDR: curves, wheels and looks span 0 … the curves' HDR Range (cd/m²)
        let grade = grade_space(e, cx, "curves_hdr_range");
        Some(Self { grade, look_lut, look, look_k: f(e, "look_intensity", cx) / 100.0, wheels, curves })
    }

    /// Whether there is nothing here but the look's LUT.
    pub fn only_a_lut(&self) -> bool {
        self.look_lut.is_some() && self.wheels.is_none() && self.curves.is_none()
    }

    pub fn gpu_ok(&self) -> bool {
        grade_ok(self.grade)
            && self.look_k.is_finite()
            && self.wheels.iter().flatten().flatten().all(|v| v.is_finite())
            && self.curves.as_ref().is_none_or(|c| c.finite)
    }

    pub fn apply(&self, img: &mut Image) {
        let (gs, hdr, look_k) = (self.grade, self.grade.is_hdr(), self.look_k);
        let mix = |v: [f32; 3], lk: [f32; 3]| [v[0] + (lk[0] - v[0]) * look_k, v[1] + (lk[1] - v[1]) * look_k, v[2] + (lk[2] - v[2]) * look_k];
        img.map_rgb(|c, _, _| {
            let mut v = gs.encode(c);
            if let Some(l) = &self.look_lut {
                v = mix(v, within_unit(v, hdr, |u| l.apply(u)));
            } else if self.look > 0 {
                v = mix(v, if hdr { within_unit(v, true, |u| apply_look(self.look, u)) } else { apply_look(self.look, v) });
            }
            if let Some([sh, md, hi]) = &self.wheels {
                let l = (0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]).clamp(0.0, 1.0);
                let wsh = (1.0 - l).powi(2);
                let whi = l * l;
                let wmid = (1.0 - wsh - whi).max(0.0);
                for k in 0..3 {
                    v[k] += sh[k] * wsh;
                    v[k] += md[k] * wmid;
                    v[k] *= 1.0 + hi[k] * whi;
                }
            }
            if let Some(t) = &self.curves {
                if t.has(0) {
                    v = v.map(|q| t.sample(0, hdr, q));
                }
                for k in 0..3 {
                    if t.has(k + 1) {
                        v[k] = t.sample(k + 1, hdr, v[k]);
                    }
                }
                if t.present & !TONE != 0 {
                    v = within_unit(v, hdr, |u| {
                        let mut h = rgb_to_hsl(u[0], u[1], u[2]);
                        let (h0, s0, l0) = (h[0], h[1], h[2]);
                        if t.has(HVH) {
                            h[0] = (h[0] + (t.sample(HVH, hdr, h0) - 0.5)).rem_euclid(1.0);
                        }
                        let mut sm = 1.0;
                        for (curve, x) in [(HVS, h0), (LVS, l0), (SVS, s0)] {
                            if t.has(curve) {
                                sm *= t.sample(curve, hdr, x) * 2.0;
                            }
                        }
                        h[1] = (h[1] * sm).clamp(0.0, 1.0);
                        if t.has(HVL) {
                            h[2] = (h[2] + (t.sample(HVL, hdr, h0) - 0.5) * 0.5).clamp(0.0, 1.0);
                        }
                        hsl_to_rgb(h[0], h[1], h[2])
                    });
                }
            }
            gs.decode(v)
        });
    }
}

/// HSL Secondary: key on hue / saturation / lightness, Refine (Denoise, Blur) the key, then correct
/// inside it (or show the mask).
///
/// - **Denoise** removes speckle from the key: a median filter (radius 1–3 px at full
///   resolution, scaled with the playback resolution) mixed in by the amount.
/// - **Blur** softens the key's edges: a Gaussian (σ up to 20 px at full resolution, three box
///   passes) on the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Secondary {
    pub grade: GradeSpace,
    /// The key's middle hue and its width.
    pub hue: f32,
    pub hue_range: f32,
    pub sat_min: f32,
    pub luma_min: f32,
    pub luma_max: f32,
    pub soft: f32,
    /// 0: the corrected picture; 1 colour / grey, 2 colour / black, 3 white / black mask views.
    pub show_mask: u32,
    pub temp: f32,
    pub tint: f32,
    pub sat: f32,
    pub hue_shift: f32,
    /// How much of the median is mixed in (0: none), and its radius.
    pub denoise: f32,
    pub median: u32,
    /// Box radii of the blur (empty: none).
    pub blur: Vec<u32>,
}

/// The largest median the GPU runs; Denoise at full resolution takes 3.
const GPU_MEDIAN_MAX: u32 = 8;

impl Secondary {
    /// None with the section off.
    pub fn eval(e: &EffectInstance, cx: &FxCtx) -> Option<Self> {
        if !b(e, "hsl_on") {
            return None;
        }
        let pct = |id: &str| f(e, id, cx) / 100.0;
        let (denoise, blur) = (f(e, "hsl_denoise", cx).clamp(0.0, 100.0) / 100.0, f(e, "hsl_blur", cx).clamp(0.0, 100.0) / 100.0);
        let sigma = blur * 20.0 * cx.px_scale;
        Some(Self {
            grade: grade_space(e, cx, "curves_hdr_range"),
            hue: f(e, "hsl_hue", cx) / 360.0,
            hue_range: (f(e, "hsl_hue_range", cx) / 360.0).max(1e-3),
            sat_min: pct("hsl_sat_min"),
            luma_min: pct("hsl_luma_min"),
            luma_max: pct("hsl_luma_max"),
            soft: (pct("hsl_soft") * 0.3).max(0.01),
            show_mask: choice(e, "hsl_show_mask"),
            temp: pct("hsl_temp"),
            tint: pct("hsl_tint"),
            sat: pct("hsl_sat"),
            hue_shift: f(e, "hsl_hue_shift", cx) / 360.0,
            denoise: denoise.max(0.0),
            median: ((1.0 + 2.0 * denoise) * cx.px_scale).round().max(1.0) as u32,
            blur: if blur > 0.0 && sigma >= 0.3 { boxes_for_gauss(sigma, 3).into_iter().map(|r| r as u32).collect() } else { Vec::new() },
        })
    }

    pub fn gpu_ok(&self) -> bool {
        let numbers = [self.hue, self.hue_range, self.sat_min, self.luma_min, self.luma_max, self.soft, self.temp, self.tint, self.sat, self.hue_shift];
        grade_ok(self.grade) && numbers.iter().all(|v| v.is_finite()) && (self.denoise <= 0.0 || self.median <= GPU_MEDIAN_MAX)
    }

    /// The key of one pixel's grading signal (0…1 per channel).
    ///
    /// Soften ramps the key up inside each limit. A limit at the end of its range (Saturation Min or
    /// Luma Min at 0, Luma Max at 1) has nothing to soften towards, so it has no ramp: greys, black
    /// and white are fully keyed (#5204).
    #[inline]
    fn key(&self, v: [f32; 3]) -> f32 {
        let h = rgb_to_hsl(v[0], v[1], v[2]);
        let soft = self.soft;
        let dh = (h[0] - self.hue).abs().min(1.0 - (h[0] - self.hue).abs());
        let mh = 1.0 - ((dh - self.hue_range / 2.0) / soft).clamp(0.0, 1.0);
        let ms = if self.sat_min <= 0.0 { 1.0 } else { ((h[1] - self.sat_min) / soft).clamp(0.0, 1.0) };
        let above_min = if self.luma_min <= 0.0 { 1.0 } else { ((h[2] - self.luma_min) / soft).clamp(0.0, 1.0) };
        let below_max = if self.luma_max >= 1.0 { 1.0 } else { ((self.luma_max - h[2]) / soft).clamp(0.0, 1.0) };
        mh * ms * above_min.min(below_max)
    }

    pub fn apply(&self, img: &mut Image) {
        let gs = self.grade;
        let hdr = gs.is_hdr();
        let (w, h) = (img.w, img.h);
        let unit = |c: [f32; 3]| {
            let v = gs.encode(c);
            if hdr {
                let m = v[0].max(v[1]).max(v[2]).max(1.0);
                v.map(|q| (q / m).max(0.0))
            } else {
                v.map(|q| q.clamp(0.0, 1.0))
            }
        };
        let mut mask: Vec<f32> =
            img.px.par_chunks(4).map(|p| if p[3] <= 1e-6 { 0.0 } else { self.key(unit(Image::unpremul([p[0], p[1], p[2], p[3]]))) }).collect();
        if self.denoise > 0.0 {
            let med = median_filter(&mask, w, h, self.median as usize);
            mask.iter_mut().zip(med).for_each(|(m, d)| *m += (d - *m) * self.denoise.min(1.0));
        }
        if !self.blur.is_empty() {
            blur_plane(&mut mask, w, h, &self.blur);
        }
        let mask = &mask;
        img.map_rgb(|c, x, y| {
            let m = mask[y * w + x];
            let v = gs.encode(c);
            let u = unit(c);
            let scale = if hdr { v[0].max(v[1]).max(v[2]).max(1.0) } else { 1.0 };
            let out = match self.show_mask {
                1 => {
                    let g = rgb_to_hsl(u[0], u[1], u[2])[2];
                    [g + (u[0] - g) * m, g + (u[1] - g) * m, g + (u[2] - g) * m]
                }
                2 => u.map(|q| q * m),
                3 => [m, m, m],
                _ => {
                    let mut hh = rgb_to_hsl(u[0], u[1], u[2]);
                    hh[0] = (hh[0] + self.hue_shift).rem_euclid(1.0);
                    hh[1] = (hh[1] * self.sat).clamp(0.0, 1.0);
                    let mut c2 = hsl_to_rgb(hh[0], hh[1], hh[2]);
                    c2[0] *= 1.0 + 0.25 * self.temp;
                    c2[2] *= 1.0 - 0.25 * self.temp;
                    c2[1] *= 1.0 - 0.2 * self.tint;
                    [u[0] + (c2[0] - u[0]) * m, u[1] + (c2[1] - u[1]) * m, u[2] + (c2[2] - u[2]) * m]
                }
            };
            // the mask views are display images (no HDR scaling)
            let out = if self.show_mask == 0 { out.map(|q| q * scale) } else { out };
            gs.decode(out)
        });
    }
}

/// Median of the `(2r+1)²` neighbourhood of every sample of a single-channel plane (edges
/// clamped).
fn median_filter(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut out = vec![0f32; src.len()];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut win: Vec<f32> = Vec::with_capacity((2 * r + 1) * (2 * r + 1));
        for (x, o) in row.iter_mut().enumerate() {
            win.clear();
            for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                let line = &src[yy * w..yy * w + w];
                win.extend_from_slice(&line[x.saturating_sub(r)..(x + r + 1).min(w)]);
            }
            let k = win.len() / 2;
            *o = *win.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
        }
    });
    out
}

/// Box passes of `radii` along each axis of a single-channel plane, edges clamped.
fn blur_plane(p: &mut [f32], w: usize, h: usize, radii: &[u32]) {
    let pass = |p: &mut [f32], w: usize, r: usize| {
        if r == 0 {
            return;
        }
        p.par_chunks_mut(w).for_each(|row| {
            let src = row.to_vec();
            let n = (2 * r + 1) as f32;
            let at = |i: isize| src[i.clamp(0, w as isize - 1) as usize];
            let mut acc: f32 = (-(r as isize)..=r as isize).map(at).sum();
            for (x, o) in row.iter_mut().enumerate() {
                *o = acc / n;
                acc += at(x as isize + r as isize + 1) - at(x as isize - r as isize);
            }
        });
    };
    let transpose = |p: &[f32], w: usize, h: usize| {
        let mut t = vec![0f32; p.len()];
        for y in 0..h {
            for x in 0..w {
                t[x * h + y] = p[y * w + x];
            }
        }
        t
    };
    for r in radii {
        pass(p, w, *r as usize);
    }
    let mut t = transpose(p, w, h);
    for r in radii {
        pass(&mut t, h, *r as usize);
    }
    p.copy_from_slice(&transpose(&t, h, w));
}
