//! Text that moves: letter by letter, word by word or line by line ([`TextMotion`]), or as a whole
//! through keyframes, rolls and the clip's Motion.
//!
//! Whatever doesn't change from frame to frame is prepared once ([`Prepared`]): glyph outlines as
//! edges, distance fields for strokes, blurred shadows. A frame then places these pieces and draws
//! them straight into the picture, in bands on all cores. Fills are drawn from their outlines with
//! exact coverage and strokes from distances, so edges stay equally sharp at every sub-pixel
//! position and scale. Nothing here depends on the frame before, so playback and export agree.
//!
//! At rest the pieces add up to the picture [`raster_layer`](super::raster_layer) draws: all
//! shadows lie under all boxes, these under all strokes, and these under all fills.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use filmcraft_project::graphic::{Animated, LayerSpec, StrokeStyle, TextProps};
use filmcraft_project::text_motion::{By, Place, Pose, TextMotion};
use filmcraft_text::raster::{Edges, IDENTITY, Window, Xform, apply, compose, fill_into, window_of, xform_scale};
use filmcraft_text::{Glyph, Layout, Mask, Path, StrokeKind, Units, layout_rich, mask, render};
use rayon::prelude::*;

use super::{LayerRaster, background_boxes, invert_xform, stroke_kind, text_runs, text_styles};
use crate::graphics::premul_linear;
use crate::image::Image;

const BLUR_LEVELS: usize = 8;
/// What is fainter can't be seen and isn't drawn.
const MIN_OPACITY: f32 = 1e-3;
/// Prepared texts kept, and the most memory they may take together.
const MAX_PREPARED: usize = 24;
const MAX_PREPARED_BYTES: usize = 256 << 20;
const MAX_FIELD_BYTES: usize = 96 << 20;

/// One channel sampled on a grid: coverage, or distance to an outline. The outermost samples are
/// empty, so sampling between them fades out.
#[derive(Debug, Default)]
struct Pic {
    w: usize,
    h: usize,
    a: Vec<f32>,
    /// Corner of the first sample, and the distance between samples, in pixels at rest.
    at: (f32, f32),
    step: f32,
    /// Variance of the blur in it.
    var: f32,
}

impl Pic {
    fn new(m: Mask, x: i32, y: i32) -> Pic {
        Pic { w: m.w, h: m.h, a: m.a, at: (x as f32, y as f32), step: 1.0, var: 0.0 }
    }

    fn bounds(&self) -> [f32; 4] {
        [self.at.0, self.at.1, self.at.0 + self.w as f32 * self.step, self.at.1 + self.h as f32 * self.step]
    }

    /// Add `value(sample)` for every pixel of `win`; `inv` leads from there to pixels at rest.
    fn draw(&self, inv: &Xform, win: Window, out: &mut [f32], value: impl Fn(f32) -> f32) {
        let k = 1.0 / self.step;
        let row_w = (win[2] - win[0]) as usize;
        if row_w == 0 || self.w < 2 || self.h < 2 {
            return;
        }
        let straight = inv[0] * k == 1.0 && inv[1] == 0.0;
        let mut mixed: Vec<f32> = Vec::new();
        let empty = value(0.0) == 0.0;
        for (row, y) in out.chunks_exact_mut(row_w).zip(win[1]..) {
            let (x0, y0) = apply(inv, win[0] as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = ((x0 - self.at.0) * k - 0.5, (y0 - self.at.1) * k - 0.5);
            if straight {
                let (iu, iv) = (u.floor(), v.floor());
                if iv < 0.0 || iv >= (self.h - 1) as f32 {
                    continue;
                }
                let (fu, fv) = (u - iu, v - iv);
                let (iu, iv) = (iu as i64, iv as usize);
                let from = (-iu).max(0) as usize;
                let to = ((self.w as i64 - 1 - iu).max(0) as usize).min(row_w);
                if from >= to {
                    continue;
                }
                let first = (from as i64 + iu) as usize;
                let n = to - from;
                let top = &self.a[iv * self.w + first..][..n + 1];
                let low = &self.a[(iv + 1) * self.w + first..][..n + 1];
                let (a, b, c, d) = ((1.0 - fu) * (1.0 - fv), fu * (1.0 - fv), (1.0 - fu) * fv, fu * fv);
                for (i, o) in row[from..to].iter_mut().enumerate() {
                    *o += value(top[i] * a + top[i + 1] * b + low[i] * c + low[i + 1] * d);
                }
                continue;
            }
            let (du, dv) = (inv[0] * k, inv[1] * k);
            if dv == 0.0 && du > 0.0 {
                // a coarser or resized picture: mix two rows of it, then go along them
                if !(v >= 0.0 && v < (self.h - 1) as f32) {
                    continue;
                }
                let (iv, fv) = (v as usize, v.fract());
                let from = ((-u / du).ceil().max(0.0) as usize).min(row_w);
                let to = ((((self.w - 1) as f32 - u) / du).ceil().max(0.0) as usize).min(row_w);
                let first = (u + du * from as f32).max(0.0) as usize;
                let last = ((u + du * to as f32) as usize + 2).min(self.w);
                mixed.clear();
                let (top, low) = (&self.a[iv * self.w..][first.min(last)..last], &self.a[(iv + 1) * self.w..][first.min(last)..last]);
                mixed.extend(top.iter().zip(low).map(|(a, b)| a + (b - a) * fv));
                if mixed.len() < 2 {
                    continue;
                }
                if du <= 0.5 {
                    // between two samples the values lie on a line
                    let u = u - first as f32;
                    let mut i = from;
                    for (j, pair) in mixed.windows(2).enumerate() {
                        let end = (((j as f32 + 1.0 - u) / du).ceil().max(0.0) as usize).min(to);
                        if i >= end || pair[0] == 0.0 && pair[1] == 0.0 && empty {
                            i = i.max(end);
                            continue;
                        }
                        let (rise, v) = ((pair[1] - pair[0]) * du, pair[0] + (pair[1] - pair[0]) * (u + du * i as f32 - j as f32));
                        for (n, o) in (0i32..).zip(&mut row[i..end]) {
                            *o += value(v + rise * n as f32);
                        }
                        i = end;
                    }
                    continue;
                }
                let most = (mixed.len() - 2) as i32;
                for (i, o) in (from as i32..).zip(&mut row[from..to.max(from)]) {
                    let x = u - first as f32 + du * i as f32;
                    let j = (x as i32).clamp(0, most) as usize;
                    *o += value(mixed[j] + (mixed[j + 1] - mixed[j]) * (x - j as f32));
                }
                continue;
            }
            for (i, o) in row.iter_mut().enumerate() {
                let (u, v) = (u + du * i as f32, v + dv * i as f32);
                if !(u >= 0.0 && v >= 0.0 && u < (self.w - 1) as f32 && v < (self.h - 1) as f32) {
                    continue;
                }
                let (iu, iv) = (u as usize, v as usize);
                let (fu, fv) = (u - iu as f32, v - iv as f32);
                let at = iv * self.w + iu;
                let top = self.a[at] + (self.a[at + 1] - self.a[at]) * fu;
                let low = self.a[at + self.w] + (self.a[at + self.w + 1] - self.a[at + self.w]) * fu;
                *o += value(top + (low - top) * fv);
            }
        }
    }

    /// This picture blurred on to a standard deviation of `sigma` in all, on a coarser grid when
    /// that shows no more.
    fn blurred(&self, sigma: f32) -> Pic {
        let more = (sigma * sigma - self.var).max(0.0).sqrt() / self.step;
        let r = ((more * more + 0.25).sqrt() - 0.5).round().max(1.0);
        let pad = 3 * r as usize + 2;
        let (w, h) = (self.w + 2 * pad, self.h + 2 * pad);
        let mut m = Mask::new(w, h);
        m.a.chunks_exact_mut(w).skip(pad).zip(self.a.chunks_exact(self.w)).for_each(|(to, from)| to[pad..pad + self.w].copy_from_slice(from));
        // the radius `mask::blur` takes for this deviation is `r`
        let m = mask::blur(&m, (r * r - 1.0).sqrt().max(0.31));
        let at = (self.at.0 - pad as f32 * self.step, self.at.1 - pad as f32 * self.step);
        let var = self.var + (r * r + r) * self.step * self.step;
        if var.sqrt() < 4.0 * self.step {
            return Pic { w, h, a: m.a, at, step: self.step, var };
        }
        Pic { w, h, a: m.a, at, step: self.step, var }.halved()
    }

    /// A share of the way from this picture to a softer one, on this one's grid.
    fn mixed(&self, soft: &Pic, share: f32) -> Pic {
        let (own, all) = (self.bounds(), soft.bounds());
        let more = |v: f32| (v / self.step).ceil().max(0.0) as usize;
        let (left, top) = (more(own[0] - all[0]), more(own[1] - all[1]));
        let (w, h) = (self.w + left + more(all[2] - own[2]), self.h + top + more(all[3] - own[3]));
        let at = (self.at.0 - left as f32 * self.step, self.at.1 - top as f32 * self.step);
        let mut a = vec![0.0; w * h];
        soft.draw(&[self.step, 0.0, 0.0, self.step, at.0, at.1], [0, 0, w as i32, h as i32], &mut a, |v| v * share);
        for (to, from) in a.chunks_exact_mut(w).skip(top).zip(self.a.chunks_exact(self.w)) {
            to[left..].iter_mut().zip(from).for_each(|(o, v)| *o += v * (1.0 - share));
        }
        Pic { w, h, a, at, step: self.step, var: self.var + (soft.var - self.var) * share }
    }

    /// The same on a grid twice as coarse, with an empty sample all around.
    fn halved(&self) -> Pic {
        let (w, h) = (self.w / 2 + 3, self.h / 2 + 3);
        let mut a = vec![0.0; w * h];
        for (y, row) in self.a.chunks_exact(self.w).enumerate() {
            let to = &mut a[(y / 2 + 1) * w + 1..][..w - 1];
            row.chunks(2).zip(to).for_each(|(pair, o)| *o += pair.iter().sum::<f32>() * 0.25);
        }
        let step = self.step * 2.0;
        Pic { w, h, a, at: (self.at.0 - step, self.at.1 - step), step, var: self.var + 0.25 * self.step * self.step }
    }

    fn bytes(&self) -> usize {
        self.a.len() * 4
    }
}

/// Ever softer versions of a cover, each made from the one before when first needed. Making one
/// must not split its work: a thread that waits for the rest could pick up another frame of the
/// same text and wait for the very level it is making.
#[derive(Debug, Default)]
struct Levels([OnceLock<Pic>; BLUR_LEVELS]);

impl Levels {
    fn get(&self, i: usize, sharp: &dyn Fn() -> Pic) -> &Pic {
        self.0[i].get_or_init(|| {
            let sigma = (1u32 << i) as f32;
            if i == 0 { sharp().blurred(sigma) } else { self.get(i - 1, sharp).blurred(sigma) }
        })
    }

    /// The two levels around `sigma` and the share of the softer one; None = the sharp cover.
    fn around(&self, sigma: f32, sharp: &dyn Fn() -> Pic) -> (Option<&Pic>, &Pic, f32) {
        let want = sigma * sigma;
        let mut below = None;
        let mut i = 0;
        loop {
            let level = self.get(i, sharp);
            if level.var >= want || i + 1 == BLUR_LEVELS {
                let from = below.map_or(0.0, |b: &Pic| b.var);
                return (below, level, ((want - from) / (level.var - from).max(1e-6)).clamp(0.0, 1.0));
            }
            below = Some(level);
            i += 1;
        }
    }
}

/// The glyphs of a piece that share a style run, with their stretch of the underline.
#[derive(Debug)]
struct Part {
    run: u16,
    glyphs: Vec<usize>,
    lines: Option<Edges>,
    /// `[x0, y0, x1, y1]` in pixels at rest, as all bounds here.
    bounds: [f32; 4],
    soft: Levels,
}

/// Distance to the outline of a piece, or of one style run in it.
#[derive(Debug)]
struct Field {
    run: Option<u16>,
    pic: Arc<Pic>,
    /// Picture → pixels at rest.
    place: Xform,
    soft: [Levels; 2],
}

impl Field {
    fn bounds(&self) -> [f32; 4] {
        bounds_under(self.pic.bounds(), &self.place)
    }
}

/// What moves as one: a letter, word or line.
#[derive(Debug)]
struct Piece {
    /// Index of its first letter.
    letter: usize,
    parts: Vec<Part>,
    fields: Vec<Field>,
    shadow: Option<(Pic, Levels)>,
}

#[derive(Debug)]
struct Backing {
    letters: std::ops::Range<usize>,
    edges: Edges,
    shadow: Option<(Pic, Levels)>,
}

/// What the frames of a moving text have in common.
struct Prepared {
    /// Layer → pixels at rest.
    m: Xform,
    layout: Arc<Layout>,
    units: Units,
    /// Outline of every glyph and how it leads to pixels at rest.
    glyphs: Vec<(Arc<Edges>, Xform)>,
    pieces: Vec<Piece>,
    boxes: Vec<Backing>,
    /// The shadow of everything, if no part of it moves on its own.
    shadow: Option<Pic>,
    /// Top and bottom of the ink of every line, in layer pixels.
    ink: Vec<[f32; 4]>,
    bytes: usize,
}

fn meet(a: Window, b: Window) -> Window {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// The whole pixels of `b` and `pad` more on every side.
fn grown_window(b: [f32; 4], pad: f32) -> Window {
    [(b[0] - pad).floor() as i32, (b[1] - pad).floor() as i32, (b[2] + pad).ceil() as i32, (b[3] + pad).ceil() as i32]
}

fn join(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    super::union(a, b)
}

const NOWHERE: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

fn bounds_under(b: [f32; 4], m: &Xform) -> [f32; 4] {
    super::bbox_of(m, b, 0.0)
}

impl Prepared {
    fn new(spec: &LayerSpec, t: &TextProps, m: &Xform, snap: bool, by: By, whole: bool) -> Prepared {
        let ap = &spec.appearance;
        let s = xform_scale(m).max(1e-6);
        let (st, ps) = text_styles(t);
        let layout = layout_rich(&t.text, &st, &text_runs(t, &st), &ps);
        let units = Units::of(&t.text, &layout);
        let glyphs: Vec<(Arc<Edges>, Xform)> = layout
            .glyphs
            .par_iter()
            .with_min_len(8)
            .map(|g| {
                let (size, turn, at) = render::glyph_at_rest(g, m, snap);
                let shown = size * xform_scale(&turn);
                let (edges, k) = render::glyph_edges(g, shown);
                let k = k * size / shown.max(1e-6);
                (edges, [turn[0] * k, turn[1] * k, turn[2] * k, turn[3] * k, at.0, at.1])
            })
            .collect();

        // pieces, in reading order
        let piece_of = |letter: usize| match by {
            By::Letter => letter,
            By::Word => units.letters[letter].word,
            By::Line | By::All => units.letters[letter].line,
        };
        let firsts = match by {
            By::Letter => &units.letters,
            By::Word => &units.words,
            By::Line | By::All => &units.lines,
        };
        let mut pieces: Vec<Piece> = firsts.iter().map(|u| Piece { letter: u.letters.start, parts: Vec::new(), fields: Vec::new(), shadow: None }).collect();
        let part = |piece: &mut Piece, run: u16| -> usize {
            piece.parts.iter().position(|p| p.run == run).unwrap_or_else(|| {
                piece.parts.push(Part { run, glyphs: Vec::new(), lines: None, bounds: NOWHERE, soft: Levels::default() });
                piece.parts.len() - 1
            })
        };
        for (g, letter) in units.of_glyph.iter().enumerate() {
            let Some(letter) = *letter else { continue };
            let piece = &mut pieces[piece_of(letter)];
            let i = part(piece, layout.glyphs[g].run);
            let (edges, place) = &glyphs[g];
            piece.parts[i].glyphs.push(g);
            if edges.bounds[2] > edges.bounds[0] {
                piece.parts[i].bounds = join(piece.parts[i].bounds, bounds_under(edges.bounds, place));
            }
        }
        let mut lines: BTreeMap<(usize, usize), Path> = Default::default();
        for (d, letter, r) in &units.decorations {
            let p = piece_of(*letter);
            let i = part(&mut pieces[p], layout.underline_runs.get(*d).copied().unwrap_or(0));
            lines.entry((p, i)).or_default().extend(&Path::rect(r[0], r[1], r[2], r[3]).transformed(m));
        }
        for ((p, i), path) in lines {
            let part = &mut pieces[p].parts[i];
            let edges = Edges::of(&path);
            part.bounds = join(part.bounds, edges.bounds);
            part.lines = Some(edges);
        }
        let boxes = ap.background.map_or(Vec::new(), |(_, pad, r)| {
            let units = match ap.background_fit {
                1 => &units.lines[..],
                2 => &units.words[..],
                _ => &[],
            };
            background_boxes(t, &layout, ap.background_fit)
                .into_iter()
                .enumerate()
                .map(|(i, b)| Backing {
                    letters: units.get(i).map_or(0..usize::MAX, |u| u.letters.clone()),
                    edges: Edges::of(&Path::round_rect(b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad, r).transformed(m)),
                    shadow: None,
                })
                .collect()
        });
        let mut p = Prepared { m: *m, layout, units, glyphs, pieces, boxes, shadow: None, ink: Vec::new(), bytes: 0 };
        p.add_fields(spec, s, snap, by == By::Letter && !snap);
        if whole && !snap {
            p.shadow = p.whole_shadow(spec, s);
        } else {
            p.add_shadows(spec, s, snap);
        }
        p.add_ink(spec, s);
        p.bytes = p.pieces.iter().flat_map(|p| p.fields.iter().map(|f| &*f.pic).chain(p.shadow.iter().map(|s| &s.0))).map(Pic::bytes).sum::<usize>()
            + p.boxes.iter().filter_map(|b| b.shadow.as_ref()).map(|s| s.0.bytes()).sum::<usize>();
        p
    }

    /// The cover of a piece (or of one run in it) as still text has it, `pad` pixels larger all around.
    fn still_cover(&self, piece: &Piece, run: Option<u16>, snap: bool, pad: f32) -> Option<Pic> {
        let parts = || piece.parts.iter().filter(|p| run.is_none_or(|r| p.run == r));
        let b = parts().fold(NOWHERE, |b, p| join(b, p.bounds));
        if b[0] > b[2] {
            return None;
        }
        let win = grown_window(b, pad);
        let (w, h) = ((win[2] - win[0]) as usize, (win[3] - win[1]) as usize);
        if w.saturating_mul(h) > 64 << 20 {
            return None;
        }
        let mut cover = Mask::new(w, h);
        let mut acc = Vec::new();
        for part in parts() {
            for &g in &part.glyphs {
                let glyph = &self.layout.glyphs[g];
                let (edges, place) = &self.glyphs[g];
                let (x, y) = (place[4].floor(), place[5]);
                if !snap {
                    edges.draw(place, win, &mut acc, &mut cover.a);
                } else if let Some(gm) = render::is_axis_uniform(&self.m).then(|| render::glyph_mask(glyph, glyph.size * self.m[0], place[4] - x)).flatten() {
                    cover.add(&gm.mask, x as i32 + gm.left - win[0], y as i32 + gm.top - win[1]);
                } else {
                    let own = compose(&self.m, &[1.0, 0.0, 0.0, 1.0, glyph.x, glyph.y]);
                    fill_into(&render::glyph_path(glyph, &own), &mut cover, -win[0] as f32, -win[1] as f32);
                }
            }
            if let Some(lines) = &part.lines {
                lines.draw(&IDENTITY, win, &mut acc, &mut cover.a);
            }
        }
        Some(Pic::new(cover, win[0], win[1]))
    }

    fn add_fields(&mut self, spec: &LayerSpec, s: f32, snap: bool, letters: bool) {
        let ap = &spec.appearance;
        if ap.strokes.is_empty() {
            return;
        }
        let widest = ap.strokes.iter().flat_map(|k| k.runs.iter().chain([&k.style])).filter(|k| k.active()).map(|k| k.width).fold(0.0, f32::max);
        let whole = ap.strokes.iter().any(|k| one_style(&k.style, &k.runs));
        let mixed = ap.strokes.iter().any(|k| !one_style(&k.style, &k.runs));
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.par_iter_mut().for_each(|piece| {
            let runs = piece.parts.iter().filter(|_| mixed).map(|p| Some(p.run));
            for run in whole.then_some(None).into_iter().chain(runs).collect::<Vec<_>>() {
                let known = if letters { self.letter_field(piece, run, widest * s) } else { None };
                if let Some((pic, place)) = known {
                    piece.fields.push(Field { run, pic, place, soft: Default::default() });
                } else if let Some(mut pic) = self.still_cover(piece, run, snap, widest * s + 3.0) {
                    let cover = Mask { w: pic.w, h: pic.h, a: std::mem::take(&mut pic.a) };
                    pic.a = mask::signed_distance(&cover);
                    piece.fields.push(Field { run, pic: Arc::new(pic), place: IDENTITY, soft: Default::default() });
                }
            }
        });
        self.pieces = pieces;
    }

    /// Distances for one letter drawn at a round size, and how they lead to pixels at rest. Cached, so
    /// letters that spread or grow by keyframes cost no new ones.
    fn letter_field(&self, piece: &Piece, run: Option<u16>, width: f32) -> Option<(Arc<Pic>, Xform)> {
        type Key = (Vec<(usize, u32, bool, bool, i32, i32)>, u32, u32);
        static C: Mutex<(usize, BTreeMap<Key, Arc<Pic>>)> = Mutex::new((0, BTreeMap::new()));
        let parts = || piece.parts.iter().filter(|p| run.is_none_or(|r| p.run == r));
        if parts().any(|p| p.lines.is_some()) {
            return None;
        }
        let glyphs: Vec<&Glyph> = parts().flat_map(|p| &p.glyphs).map(|&g| &self.layout.glyphs[g]).collect();
        let first = *glyphs.first()?;
        let (size, turn, at) = render::glyph_at_rest(first, &self.m, false);
        let shown = size * xform_scale(&turn);
        let even = (turn[0] - turn[3]).abs() < 1e-4 * turn[0].abs().max(1.0) && (turn[1] + turn[2]).abs() < 1e-4;
        if !even || shown < 1.0 || glyphs.iter().any(|g| g.size != first.size) {
            return None;
        }
        // half steps between the powers of two
        let drawn = ((shown.log2() * 2.0).ceil() / 2.0).exp2();
        let pad = (((width * drawn / shown) as u32) + 3).next_multiple_of(16);
        let part = |v: f32| (v / first.size * 256.0).round() as i32;
        let key: Key =
            (glyphs.iter().map(|g| (g.face, g.id, g.synth_bold, g.synth_italic, part(g.x - first.x), part(g.y - first.y))).collect(), drawn.to_bits(), pad);
        let k = size / drawn;
        let place = [turn[0] * k, turn[1] * k, turn[2] * k, turn[3] * k, at.0, at.1];
        if let Some(pic) = C.lock().unwrap_or_else(PoisonError::into_inner).1.get(&key) {
            return Some((pic.clone(), place));
        }
        let outlines: Vec<(Arc<Edges>, Xform)> = glyphs
            .iter()
            .zip(&key.0)
            .map(|(g, k)| {
                let (edges, scale) = render::glyph_edges(g, drawn);
                (edges, [scale, 0.0, 0.0, scale, k.4 as f32 / 256.0 * drawn, k.5 as f32 / 256.0 * drawn])
            })
            .collect();
        let inked = outlines.iter().filter(|(e, _)| e.bounds[2] > e.bounds[0]);
        let b = inked.fold(NOWHERE, |b, (e, m)| join(b, bounds_under(e.bounds, m)));
        if b[0] > b[2] {
            return None;
        }
        let win = grown_window(b, pad as f32);
        let mut cover = Mask::new((win[2] - win[0]) as usize, (win[3] - win[1]) as usize);
        let mut acc = Vec::new();
        outlines.iter().for_each(|(e, m)| e.draw(m, win, &mut acc, &mut cover.a));
        cover.a = mask::signed_distance(&cover);
        let pic = Arc::new(Pic::new(cover, win[0], win[1]));
        let mut c = C.lock().unwrap_or_else(PoisonError::into_inner);
        if c.0 + pic.bytes() > MAX_FIELD_BYTES {
            *c = Default::default();
        }
        c.0 += pic.bytes();
        c.1.insert(key, pic.clone());
        Some((pic, place))
    }

    /// The shadow of the whole text and its boxes, on a grid as coarse as its softness allows.
    fn whole_shadow(&self, spec: &LayerSpec, s: f32) -> Option<Pic> {
        let ap = &spec.appearance;
        let sh = ap.shadow.as_ref()?;
        let (size, sigma) = (sh.size * s, sh.blur * s / 3.0);
        // a grid on which this blur is a whole number of samples wide
        let r = if sigma < 0.3 { 0.0 } else { ((sigma * sigma + 0.25).sqrt() - 0.5).round().clamp(1.0, 3.0) };
        let step = if r > 0.0 { (sigma / (r * r + r).sqrt()).max(0.7) } else { 1.0 };
        let b = self.pieces.iter().fold(NOWHERE, |b, p| p.fields.iter().map(Field::bounds).chain(p.parts.iter().map(|p| p.bounds)).fold(b, join));
        let b = self.boxes.iter().fold(b, |b, k| join(b, k.edges.bounds));
        if b[0] > b[2] {
            return None;
        }
        let win = grown_window(b.map(|v| v / step), (size / step).ceil() + 3.0 * r + 3.0);
        let (w, h) = ((win[2] - win[0]) as usize, (win[3] - win[1]) as usize);
        if w.saturating_mul(h) > 64 << 20 {
            return None;
        }
        let (to, back) = ([1.0 / step, 0.0, 0.0, 1.0 / step, 0.0, 0.0], [step, 0.0, 0.0, step, 0.0, 0.0]);
        let mut u = Mask::new(w, h);
        const ROWS: usize = 16;
        u.a.par_chunks_mut(w * ROWS).enumerate().for_each_init(Default::default, |(acc, one): &mut (Vec<f32>, Vec<f32>), (i, out)| {
            let top = win[1] + (i * ROWS) as i32;
            let band = [win[0], top, win[2], top + (out.len() / w) as i32];
            if ap.fill.is_some() {
                self.pieces.iter().flat_map(|p| &p.parts).for_each(|p| Cover::Part(self, p).draw(&to, &back, band, acc, out));
            }
            let strokes = self.pieces.iter().flat_map(|p| stroke_fields(spec, p)).map(|(_, style, field)| Cover::field(field, style, s, ap.fill.is_some()));
            for cover in strokes.chain(self.boxes.iter().map(|b| Cover::Edges(&b.edges))) {
                let part = meet(window_of(cover.bounds(), &to), band);
                if part[0] >= part[2] || part[1] >= part[3] {
                    continue;
                }
                let n = (part[2] - part[0]) as usize;
                one.clear();
                one.resize(n * (part[3] - part[1]) as usize, 0.0);
                cover.draw(&to, &back, part, acc, one);
                for (row, y) in one.chunks_exact(n).zip(part[1]..) {
                    let at = (y - band[1]) as usize * w + (part[0] - band[0]) as usize;
                    out[at..at + n].iter_mut().zip(row).for_each(|(o, v)| *o = o.max(*v));
                }
            }
        });
        if size > 0.0 {
            u = mask::stroke(&u, size / step, StrokeKind::Outer);
        }
        if r > 0.0 {
            u = mask::blur(&u, (r * r - 1.0).sqrt().max(0.31));
        }
        Some(Pic { w, h, a: u.a, at: (win[0] as f32 * step, win[1] as f32 * step), step, var: 0.0 })
    }

    /// Shadows are shared out among the pieces, so that at rest they add up to the shadow of the
    /// whole text: where grown letters overlap, each has its share.
    fn add_shadows(&mut self, spec: &LayerSpec, s: f32, snap: bool) {
        let ap = &spec.appearance;
        let Some(sh) = &ap.shadow else { return };
        let (size, sigma) = (sh.size * s, sh.blur * s / 3.0);
        let grown = |pic: Pic| {
            let m = Mask { w: pic.w, h: pic.h, a: pic.a };
            let a = if size > 0.0 { mask::stroke(&m, size, StrokeKind::Outer).a } else { m.a };
            Pic { a, ..pic }
        };
        let strokes = !ap.strokes.is_empty();
        let own = |piece: &Piece| -> Option<Pic> {
            let b = piece.parts.iter().fold(NOWHERE, |b, p| join(b, p.bounds));
            let b = piece.fields.iter().fold(b, |b, f| join(b, f.bounds()));
            if b[0] > b[2] {
                return None;
            }
            let pad = size + 3.0;
            let win = grown_window(b, pad);
            let (w, h) = ((win[2] - win[0]) as usize, (win[3] - win[1]) as usize);
            if w.saturating_mul(h) > 64 << 20 {
                return None;
            }
            let mut u = Mask::new(w, h);
            if ap.fill.is_some() {
                piece.parts.iter().for_each(|p| Cover::Part(self, p).draw(&IDENTITY, &IDENTITY, win, &mut Vec::new(), &mut u.a));
            }
            for (_, style, field) in stroke_fields(spec, piece) {
                let mut one = Mask::new(w, h);
                Cover::field(field, style, s, ap.fill.is_some()).draw(&IDENTITY, &IDENTITY, win, &mut Vec::new(), &mut one.a);
                u.max_with(&one);
            }
            Some(grown(Pic::new(u, win[0], win[1])))
        };
        let of_text: Vec<Option<Pic>> = self.pieces.par_iter().map(own).collect();
        let of_boxes: Vec<Option<Pic>> = self
            .boxes
            .par_iter()
            .map(|b| {
                let win = window_of(b.edges.bounds, &IDENTITY);
                let pad = size.ceil() as i32 + 3;
                let win = [win[0] - pad, win[1] - pad, win[2] + pad, win[3] + pad];
                let (w, h) = ((win[2] - win[0]) as usize, (win[3] - win[1]) as usize);
                (w.saturating_mul(h) <= 64 << 20).then(|| {
                    let mut m = Mask::new(w, h);
                    b.edges.draw(&IDENTITY, win, &mut Vec::new(), &mut m.a);
                    grown(Pic::new(m, win[0], win[1]))
                })
            })
            .collect();
        let all = of_text.iter().chain(&of_boxes).flatten().fold(NOWHERE, |b, p| join(b, p.bounds()));
        if all[0] > all[2] {
            return;
        }
        let (x0, y0) = (all[0] as i32, all[1] as i32);
        let (w, h) = ((all[2] - all[0]) as usize, (all[3] - all[1]) as usize);
        if w.saturating_mul(h) > 64 << 20 {
            return;
        }
        // for every pixel: what the pieces add up to, and what they cover together
        let sums = |pics: &[Option<Pic>], most: bool| {
            let (mut sum, mut top) = (vec![0.0f32; w * h], vec![0.0f32; w * h]);
            sum.par_chunks_mut(w).zip(top.par_chunks_mut(w)).with_min_len(16).enumerate().for_each(|(y, (sum, top))| {
                for p in pics.iter().flatten() {
                    let (px, py) = ((p.at.0 as i32 - x0) as usize, (p.at.1 as i32 - y0) as usize);
                    let Some(row) = y.checked_sub(py).filter(|&r| r < p.h).map(|r| &p.a[r * p.w..(r + 1) * p.w]) else { continue };
                    for ((sum, top), v) in sum[px..].iter_mut().zip(&mut top[px..]).zip(row) {
                        *sum += v;
                        *top = if most { top.max(*v) } else { (*top + v).min(1.0) };
                    }
                }
            });
            (sum, top)
        };
        let (text_sum, text_top) = sums(&of_text, strokes || size > 0.0);
        let boxed = (!self.boxes.is_empty()).then(|| sums(&of_boxes, true));
        let finish = |pic: Option<Pic>, share: &(dyn Fn(usize) -> f32 + Sync)| -> Option<(Pic, Levels)> {
            let mut pic = pic?;
            let (px, py) = (pic.at.0 as i32 - x0, pic.at.1 as i32 - y0);
            for (y, row) in pic.a.chunks_exact_mut(pic.w).enumerate() {
                let at = (py as usize + y) * w + px as usize;
                row.iter_mut().enumerate().for_each(|(x, v)| *v *= share(at + x));
            }
            if pic.a.iter().all(|v| *v <= 0.0) {
                return None;
            }
            if sigma >= 5.0 && !snap {
                // nothing to match to the pixel, and it may be needed anew for every frame
                while pic.step * 5.0 <= sigma {
                    pic = pic.halved();
                }
                let mut soft = pic.blurred(sigma);
                soft.var = 0.0;
                return Some((soft, Levels::default()));
            }
            if sigma >= 0.3 {
                let pad = (sigma * 3.0).ceil() as usize + 4;
                let mut m = Mask::new(pic.w + 2 * pad, pic.h + 2 * pad);
                m.add(&Mask { w: pic.w, h: pic.h, a: pic.a }, pad as i32, pad as i32);
                let m = mask::blur(&m, sigma);
                pic = Pic::new(m, pic.at.0 as i32 - pad as i32, pic.at.1 as i32 - pad as i32);
                while pic.step * 10.0 <= sigma {
                    pic = pic.halved();
                }
                pic.var = 0.0;
            }
            Some((pic, Levels::default()))
        };
        let of = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
        // a box hides the shadow of the text in it
        let text_share = |i: usize| {
            let under = boxed.as_ref().map_or(0.0, |b| of(&b.1, i));
            let sum = of(&text_sum, i);
            if sum > 0.0 { (of(&text_top, i) - under).max(0.0) / sum } else { 0.0 }
        };
        let box_share = |i: usize| boxed.as_ref().map_or(0.0, |b| if of(&b.0, i) > 0.0 { of(&b.1, i) / of(&b.0, i) } else { 0.0 });
        self.pieces.par_iter_mut().zip(of_text).for_each(|(p, pic)| p.shadow = finish(pic, &text_share));
        self.boxes.par_iter_mut().zip(of_boxes).for_each(|(b, pic)| b.shadow = finish(pic, &box_share));
    }

    /// How far the ink of every line reaches, so that a masked line shows all of itself at rest.
    fn add_ink(&mut self, spec: &LayerSpec, s: f32) {
        let Some(inv) = invert_xform(&self.m) else { return };
        let reach = spec.appearance.strokes.iter().map(|k| k.runs.iter().chain([&k.style]).filter(|k| k.active()).map(|k| k.width).fold(0.0, f32::max));
        let pad = reach.fold(0.0, f32::max) + 1.0 / s;
        self.ink = self.units.lines.iter().map(|l| l.rect).collect();
        for p in &self.pieces {
            let b = p.parts.iter().fold(NOWHERE, |b, p| join(b, p.bounds));
            if b[0] <= b[2] {
                let b = bounds_under(b, &inv);
                let ink = &mut self.ink[self.units.letters[p.letter].line];
                *ink = join(*ink, [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]);
            }
        }
    }

    fn place(&self, letter: usize) -> Place {
        let u = &self.units;
        let l = &u.letters[letter];
        Place { letter: (letter, u.letters.len()), word: (l.word, u.words.len()), line: (l.line, u.lines.len()) }
    }

    /// Letters before a word, in it, and in all.
    fn word_letters(&self, word: usize) -> (usize, usize, usize) {
        let w = &self.units.words[word].letters;
        (w.start, w.len(), self.units.letters.len())
    }

    fn light(&self, motion: &TextMotion, word: usize) -> f32 {
        motion.light(self.word_letters(word), (word, self.units.words.len()))
    }

    /// Middle of the letter, word, line or text that `letter` belongs to.
    fn middle(&self, letter: usize, by: By) -> (f32, f32) {
        let l = &self.units.letters[letter];
        let r = match by {
            By::Letter => l.rect,
            By::Word => self.units.words[l.word].rect,
            By::Line => self.units.lines[l.line].rect,
            By::All => self.units.lines.iter().fold(NOWHERE, |b, l| join(b, l.rect)),
        };
        ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
    }
}

fn one_style(style: &StrokeStyle, runs: &[StrokeStyle]) -> bool {
    runs.iter().all(|r| r == style)
}

/// The strokes of a piece, the lowest first: `(stroke, style, distances)`.
fn stroke_fields<'a>(spec: &'a LayerSpec, piece: &'a Piece) -> Vec<(usize, StrokeStyle, &'a Field)> {
    let mut out = Vec::new();
    for (slot, k) in spec.appearance.strokes.iter().enumerate().rev() {
        let whole = one_style(&k.style, &k.runs);
        for f in &piece.fields {
            let style = match f.run {
                None if whole => k.style,
                Some(r) if !whole => {
                    if r == 0 {
                        k.style
                    } else {
                        k.runs.get(r as usize - 1).copied().unwrap_or(k.style)
                    }
                }
                _ => continue,
            };
            if style.active() {
                out.push((slot, style, f));
            }
        }
    }
    out
}

/// Something with coverage, at rest.
#[derive(Clone, Copy)]
enum Cover<'a> {
    Part(&'a Prepared, &'a Part),
    /// Distances, the width of the stroke in pixels at rest, where it sits, and whether it runs on
    /// under the fill.
    Field {
        field: &'a Field,
        width: f32,
        kind: StrokeKind,
        filled: bool,
    },
    Pic(&'a Pic),
    Edges(&'a Edges),
}

impl<'a> Cover<'a> {
    fn field(f: &'a Field, style: StrokeStyle, s: f32, filled: bool) -> Cover<'a> {
        Cover::Field { field: f, width: style.width * s, kind: stroke_kind(style.kind), filled }
    }

    fn bounds(&self) -> [f32; 4] {
        match self {
            Cover::Part(_, p) => p.bounds,
            Cover::Field { field, .. } => field.bounds(),
            Cover::Pic(pic) => pic.bounds(),
            Cover::Edges(e) => e.bounds,
        }
    }

    /// Add its coverage under `t` (`inv` the other way) to the pixels of `win`.
    fn draw(&self, t: &Xform, inv: &Xform, win: Window, acc: &mut Vec<f32>, out: &mut [f32]) {
        match *self {
            Cover::Part(p, part) => {
                for &g in &part.glyphs {
                    let (edges, place) = &p.glyphs[g];
                    edges.draw(&compose(t, place), win, acc, out);
                }
                if let Some(lines) = &part.lines {
                    lines.draw(t, win, acc, out);
                }
            }
            Cover::Edges(e) => e.draw(t, win, acc, out),
            Cover::Pic(pic) => pic.draw(inv, win, out, |v| v),
            Cover::Field { field, width, kind, filled } => {
                let Some(back) = invert_xform(&field.place) else { return };
                let own = xform_scale(&field.place);
                // distances grow with the letter, so the edge stays one pixel soft
                let (k, width) = (xform_scale(t) * own, width / own);
                let (pic, inv) = (&field.pic, &compose(&back, inv));
                let within = move |edge: f32, d: f32| (0.5 + (edge - d) * k).clamp(0.0, 1.0);
                let (low, high) = match kind {
                    StrokeKind::Outer if filled => return pic.draw(inv, win, out, |d| within(width, d)),
                    StrokeKind::Outer => (0.0, width),
                    StrokeKind::Center => (-width / 2.0, width / 2.0),
                    StrokeKind::Inner => (-width, 0.0),
                };
                if k < 1.0 {
                    // may be thinner than a pixel
                    pic.draw(inv, win, out, |d| within(high, d) - within(low, d));
                } else {
                    pic.draw(inv, win, out, |d| within(high, d).min(1.0 - within(low, d)));
                }
            }
        }
    }
}

/// A cover between two degrees of blur.
#[derive(Clone)]
struct Soft<'a> {
    a: Cover<'a>,
    b: Option<(Cover<'a>, f32)>,
    /// Both in one picture, where they are coarse enough to be mixed beforehand.
    mixed: Option<Arc<Pic>>,
}

impl<'a> Soft<'a> {
    fn sharp(a: Cover<'a>) -> Soft<'a> {
        Soft { a, b: None, mixed: None }
    }

    fn new(sharp: Cover<'a>, sigma: f32, levels: &'a Levels) -> Soft<'a> {
        if sigma < 0.05 {
            return Soft::sharp(sharp);
        }
        let still = || -> Pic {
            let win = window_of(sharp.bounds(), &IDENTITY);
            let win = [win[0] - 1, win[1] - 1, win[2] + 1, win[3] + 1];
            let mut m = Mask::new((win[2] - win[0]).max(2) as usize, (win[3] - win[1]).max(2) as usize);
            sharp.draw(&IDENTITY, &IDENTITY, win, &mut Vec::new(), &mut m.a);
            Pic::new(m, win[0], win[1])
        };
        let (below, above, share) = levels.around(sigma, &still);
        let mixed = below.filter(|b| b.step >= 2.0).map(|below| Arc::new(below.mixed(above, share)));
        Soft { a: below.map_or(sharp, Cover::Pic), b: Some((Cover::Pic(above), share)), mixed }
    }

    fn bounds(&self) -> [f32; 4] {
        self.b.as_ref().map_or(self.a.bounds(), |(b, _)| join(self.a.bounds(), b.bounds()))
    }

    /// Coverage of the pixels of `win`, into `out`.
    fn draw(&self, t: &Xform, inv: &Xform, win: Window, scratch: &mut Scratch, out: &mut Vec<f32>) {
        let n = (win[2] - win[0]) as usize * (win[3] - win[1]) as usize;
        out.clear();
        out.resize(n, 0.0);
        if let Some(mixed) = &self.mixed {
            return mixed.draw(inv, win, out, |v| v);
        }
        self.a.draw(t, inv, win, &mut scratch.acc, out);
        if let Some((b, share)) = &self.b {
            scratch.other.clear();
            scratch.other.resize(n, 0.0);
            b.draw(t, inv, win, &mut scratch.acc, &mut scratch.other);
            out.iter_mut().zip(&scratch.other).for_each(|(a, b)| *a += (b - *a) * share);
        }
    }
}

/// A cover in its place in the picture.
struct Item<'a> {
    cover: Soft<'a>,
    t: Xform,
    inv: Xform,
    win: Window,
    opacity: f32,
    /// Inward half-planes `ax + by + c` it is cut to.
    clip: Option<[[f32; 3]; 4]>,
    /// What lies over it in its own letter, where, and how opaque: while a letter fades, that
    /// hides as much of this as when it stands.
    over: Vec<(Soft<'a>, Xform, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Paint {
    /// Premultiplied linear.
    Solid([f32; 4]),
    /// The layer's gradient, a share of the way to a highlight colour (premultiplied linear).
    Gradient { toward: [f32; 4], share: f32 },
}

/// The order things lie in, the lowest first. Strokes have two places, for two strokes.
const SHADOWS: u32 = 0;
const BOXES: u32 = 1;
const MARKS: u32 = 2;
const OUTER: u32 = 3;
const FILLS: u32 = 5;
const INNER: u32 = 6;

/// Items of one colour at the same height. Fills and shadows add up where they meet, as they do in
/// still text; boxes and strokes cover as much as the most covering one.
struct Pass<'a> {
    height: u32,
    paint: Paint,
    items: Vec<Item<'a>>,
}

/// One of the covers of a piece.
struct Layer<'a> {
    height: u32,
    paint: Paint,
    alpha: f32,
    cover: Soft<'a>,
}

#[derive(Default)]
struct Scratch {
    acc: Vec<f32>,
    other: Vec<f32>,
    open: Vec<f32>,
    one: Vec<f32>,
}

/// How a letter, word or line stands at this moment.
#[derive(Clone, Copy)]
struct Stand {
    /// Pixels at rest → pixels.
    t: Xform,
    opacity: f32,
    /// In pixels at rest.
    blur: f32,
    /// Line it is cut to, and how much of it is out.
    masked: Option<(usize, f32)>,
}

fn turned(pose: &Pose, at: (f32, f32), offset: (f32, f32), p: &Xform) -> Xform {
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    let [sx, sy] = pose.scale;
    let l = [cos * sx, sin * sx, -sin * sy, cos * sy];
    let own = [l[0], l[1], l[2], l[3], at.0 + offset.0 - l[0] * at.0 - l[2] * at.1, at.1 + offset.1 - l[1] * at.0 - l[3] * at.1];
    compose(&own, p)
}

struct Frame<'a> {
    p: &'a Prepared,
    motion: Option<&'a TextMotion>,
    m: Xform,
    from_rest: Xform,
    em: f32,
    vertical: bool,
}

impl Frame<'_> {
    /// Layer pixels moved by `pose` → from pixels at rest to the picture.
    fn to_picture(&self, pose: &Xform) -> Xform {
        let mut t = if *pose == IDENTITY && self.m[..4] == self.p.m[..4] {
            [1.0, 0.0, 0.0, 1.0, self.m[4] - self.p.m[4], self.m[5] - self.p.m[5]]
        } else {
            compose(&compose(&self.m, pose), &self.from_rest)
        };
        // what only shifts keeps to the straight path
        for (v, want) in t.iter_mut().zip([1.0, 0.0, 0.0, 1.0]) {
            if (*v - want).abs() < 1e-5 {
                *v = want;
            }
        }
        t
    }

    /// The poses that move `letter` and everything else up to `rank` with it, one after another,
    /// each around the middle of its own unit where the earlier ones took it.
    fn stand(&self, letter: usize, rank: By) -> Stand {
        let mut stand = Stand { t: IDENTITY, opacity: 1.0, blur: 0.0, masked: None };
        let mut steps: Vec<(By, Xform)> = Vec::new();
        let (mut all, mut blur) = (IDENTITY, 0.0f32);
        let mut step = |by: By, pose: &Pose| {
            let rest = self.p.middle(letter, by);
            let carried = steps.iter().filter(|(b, _)| *b >= by).fold(IDENTITY, |a, (_, s)| compose(s, &a));
            let at = apply(&carried, rest.0, rest.1);
            let mut offset = (pose.offset[0] * self.em, pose.offset[1] * self.em);
            if pose.spacing != 0.0 {
                let line = self.p.middle(letter, By::Line);
                if self.vertical { offset.1 += (rest.1 - line.1) * pose.spacing } else { offset.0 += (rest.0 - line.0) * pose.spacing }
            }
            if pose.masked {
                let line = self.p.units.letters[letter].line;
                let ink = self.p.ink[line];
                // far enough that a full step hides even a tall script
                offset.1 *= ((ink[3] - ink[1]) / (1.25 * self.em)).max(1.0);
                let out = 1.0 - (offset.1.abs() / (ink[3] - ink[1]).max(1e-3)).min(1.0);
                stand.masked = Some((line, stand.masked.map_or(out, |(_, o)| o.min(out))));
            }
            let own = turned(pose, at, offset, &IDENTITY);
            all = compose(&own, &all);
            steps.push((by, own));
            stand.opacity *= pose.opacity;
            blur = blur.max(pose.blur);
        };
        if let Some(motion) = self.motion {
            for (by, pose) in motion.levels(&self.p.place(letter)) {
                if by >= rank {
                    step(by, &pose);
                }
            }
            if matches!(motion.highlight, 3 | 4) && rank <= By::Word {
                let light = self.p.light(motion, self.p.units.letters[letter].word);
                if light > 0.0 {
                    step(By::Word, &Pose { scale: [1.0 + 0.08 * light; 2], ..Pose::REST });
                }
            }
        }
        // the blur a pose asks for is a radius: twice the deviation
        stand.blur = blur * self.em * xform_scale(&self.p.m) / 2.0;
        stand.t = all;
        stand
    }

    /// What a box behind `letters` does: it goes with whatever moves it as a whole and fades with
    /// the letters in it.
    fn backing(&self, letters: std::ops::Range<usize>, rank: By, present: &[f32]) -> (Xform, f32) {
        let letters = letters.start.min(present.len())..letters.end.min(present.len());
        if letters.is_empty() {
            return (IDENTITY, 1.0);
        }
        let there = present[letters.clone()].iter().sum::<f32>() / letters.len() as f32;
        let there = (there * 1.5).min(1.0);
        let stand = self.stand(letters.start, rank);
        (if stand.masked.is_some() { IDENTITY } else { stand.t }, there * there * (3.0 - 2.0 * there))
    }

    /// The half-planes of a line's box made larger by `more` layer pixels.
    fn cut(&self, line: usize, more: f32) -> [[f32; 3]; 4] {
        let [x0, y0, x1, y1] = self.p.ink[line];
        let (side, y0, y1) = (self.em * 2.0 + more, y0 - more, y1 + more);
        let c = [(x0 - side, y0), (x1 + side, y0), (x1 + side, y1), (x0 - side, y1)].map(|(x, y)| apply(&self.m, x, y));
        let flip = if self.m[0] * self.m[3] - self.m[1] * self.m[2] < 0.0 { -1.0 } else { 1.0 };
        std::array::from_fn(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let k = flip / (dx * dx + dy * dy).sqrt().max(1e-6);
            [-dy * k, dx * k, (dy * a.0 - dx * a.1) * k]
        })
    }
}

impl Frame<'_> {
    /// The box behind a lit word, or the line under it: `(outline, place, opacity)`.
    fn mark(&self, motion: &TextMotion, word: usize, light: f32, present: &[f32]) -> (Edges, Xform, f32) {
        let u = &self.p.units.words[word];
        let (t, there) = self.backing(u.letters.clone(), By::Word, present);
        let (r, em) = (u.rect, self.em);
        let path = if motion.highlight == 2 {
            let ink = self.p.ink[u.line];
            let (y0, y1) = if self.vertical { (r[1], r[3]) } else { (ink[1], ink[3]) };
            // it swells a little as it lights up
            let grow = (light - 1.0) * 0.08 * em;
            let (dx, dy) = (0.17 * em + grow, 0.02 * em + grow);
            Path::round_rect(r[0] - dx, y0 - dy, r[2] + dx, y1 + dy, 0.24 * em)
        } else {
            let line = &self.p.layout.lines[self.p.layout.line_of(u.start)];
            let back = line.runs.iter().any(|(bytes, rtl)| *rtl && bytes.contains(&u.start));
            let ends = |a: f32, b: f32| {
                if motion.light_leaves(self.p.word_letters(word), (word, self.p.units.words.len())) != back {
                    (b - (b - a) * light, b)
                } else {
                    (a, a + (b - a) * light)
                }
            };
            let (near, thick) = (0.13 * em, 0.08 * em);
            if self.vertical {
                let (y0, y1) = ends(r[1], r[3]);
                Path::round_rect(r[2] + near, y0, r[2] + near + thick, y1, thick / 2.0)
            } else {
                let (x0, x1) = ends(r[0], r[2]);
                Path::round_rect(x0, line.baseline + near, x1, line.baseline + near + thick, thick / 2.0)
            }
        };
        let opacity = if motion.highlight == 2 { there * light } else { there };
        (Edges::of(&path.transformed(&self.p.m)), self.to_picture(&t), opacity)
    }
}

/// The covers of a piece from the lowest up.
fn layers_of<'a>(spec: &'a LayerSpec, t: &TextProps, p: &'a Prepared, piece: &'a Piece, blur: f32, lit: ([f32; 4], f32)) -> Vec<Layer<'a>> {
    let ap = &spec.appearance;
    let s = xform_scale(&p.m);
    let mut out = Vec::new();
    for (slot, style, field) in stroke_fields(spec, piece) {
        let place = (ap.strokes.len() - 1 - slot).min(1) as u32;
        let height = if matches!(stroke_kind(style.kind), StrokeKind::Outer) { OUTER } else { INNER } + place;
        let cover = Soft::new(Cover::field(field, style, s, ap.fill.is_some()), blur, &field.soft[slot.min(1)]);
        out.push(Layer { height, paint: Paint::Solid(premul_linear(style.color)), alpha: style.color[3], cover });
    }
    let (color, light) = lit;
    for part in piece.parts.iter().filter(|p| ap.fill.is_some() && p.bounds[0] <= p.bounds[2]) {
        let own = (part.run as usize).checked_sub(1).and_then(|r| t.runs.get(r)?.1.fill);
        let paint = match (own, &ap.gradient, ap.fill) {
            (None, Some(_), _) => Paint::Gradient { toward: color, share: light },
            (own, _, fill) => {
                let c = premul_linear(own.or(fill).unwrap_or([0.0; 4]));
                Paint::Solid(std::array::from_fn(|i| c[i] + (color[i] - c[i]) * light))
            }
        };
        let alpha = if let Paint::Solid(c) = paint { c[3] } else { 1.0 };
        out.push(Layer { height: FILLS, paint, alpha, cover: Soft::new(Cover::Part(p, part), blur, &part.soft) });
    }
    out.sort_by_key(|l| l.height);
    out
}

/// Draw a moving text layer under `m` for a `cw`×`ch` picture.
pub(super) fn raster(spec: &LayerSpec, t: &TextProps, m: &Xform, cw: usize, ch: usize) -> Option<LayerRaster> {
    if !spec.enabled || spec.transform.opacity <= 0.0 || cw == 0 || ch == 0 || !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let ap = &spec.appearance;
    let motion = spec.motion.as_ref();
    let snap = spec.animated != Animated::Place;
    // Words share the work of preparing out well. The outlines of letters can be kept from frame to
    // frame, but only those around the outside join without a seam.
    let around = ap.fill.is_some()
        && ap.strokes.iter().all(|k| k.runs.iter().chain([&k.style]).all(|k| !k.active() || matches!(stroke_kind(k.kind), StrokeKind::Outer)));
    let by = motion.map_or(if around && !snap && !ap.strokes.is_empty() { By::Letter } else { By::Word }, TextMotion::finest);
    let prepared = prepared(spec, t, m, snap, by);
    let p: &Prepared = &prepared;
    let from_rest = invert_xform(&p.m)?;
    let f = Frame { p, motion, m: *m, from_rest, em: t.size, vertical: p.layout.vertical };
    let screen = [0, 0, cw as i32, ch as i32];
    let highlight = motion.map_or(0, |m| m.highlight);
    let present: Vec<f32> = match motion {
        Some(motion) if !p.boxes.is_empty() || highlight > 0 => (0..p.units.letters.len()).into_par_iter().map(|l| motion.presence(&p.place(l))).collect(),
        _ => vec![1.0; p.units.letters.len()],
    };
    let lights: Vec<f32> = match motion {
        Some(motion) if highlight > 0 => (0..p.units.words.len()).map(|w| p.light(motion, w)).collect(),
        _ => vec![0.0; p.units.words.len()],
    };
    let lit_color = motion.map_or([0.0; 4], |m| premul_linear(m.highlight_color));
    let marks: Vec<(Edges, Xform, f32)> = match motion {
        Some(motion) if matches!(highlight, 2 | 5) => {
            lights.iter().enumerate().filter(|(_, l)| **l > 0.0).map(|(w, l)| f.mark(motion, w, *l, &present)).collect()
        }
        _ => Vec::new(),
    };
    let shadow = ap.shadow.as_ref().map(|sh| {
        let at = (m[0] * sh.offset.0 + m[2] * sh.offset.1, m[1] * sh.offset.0 + m[3] * sh.offset.1);
        (Paint::Solid(premul_linear(sh.color)), if snap { (at.0.round(), at.1.round()) } else { at }, sh.blur * xform_scale(&p.m) / 3.0)
    });
    let shifted = |t: &Xform, by: (f32, f32)| [t[0], t[1], t[2], t[3], t[4] + by.0, t[5] + by.1];
    let pieces: Vec<(Stand, Vec<Layer>, Option<Soft>)> = p
        .pieces
        .par_iter()
        .with_min_len(p.pieces.len() / 256 + 1)
        .map(|piece| {
            let stand = f.stand(piece.letter, by);
            let place = Stand { t: f.to_picture(&stand.t), ..stand };
            if stand.opacity <= MIN_OPACITY {
                return (place, Vec::new(), None);
            }
            let light = if matches!(highlight, 1 | 4) { lights[p.units.letters[piece.letter].word] } else { 0.0 };
            let shade = shadow.zip(piece.shadow.as_ref()).map(|((_, _, own), (pic, soft))| {
                let more = (stand.blur * stand.blur - own * own).max(0.0).sqrt();
                Soft::new(Cover::Pic(pic), more, soft)
            });
            (place, layers_of(spec, t, p, piece, stand.blur, (lit_color, light)), shade)
        })
        .collect();

    let mut passes = Passes { screen, list: Vec::new() };
    // the boxes and their shadows
    let fit = match ap.background_fit {
        1 => By::Line,
        2 => By::Word,
        _ => By::All,
    };
    if let Some((color, ..)) = ap.background {
        for b in &p.boxes {
            let (t, opacity) = f.backing(b.letters.clone(), fit, &present);
            let t = f.to_picture(&t);
            passes.add(BOXES, Paint::Solid(premul_linear(color)), Item::new(Soft::sharp(Cover::Edges(&b.edges)), t, opacity));
            if let (Some((paint, by, _)), Some((pic, _))) = (shadow, &b.shadow) {
                let mut item = Item::new(Soft::sharp(Cover::Pic(pic)), shifted(&t, by), opacity);
                if opacity < 1.0 {
                    item.over.push((Soft::sharp(Cover::Edges(&b.edges)), t, color[3]));
                }
                passes.add(SHADOWS, paint, item);
            }
        }
    }
    if let (Some((paint, by, _)), Some(pic)) = (shadow, &p.shadow) {
        passes.add(SHADOWS, paint, Item::new(Soft::sharp(Cover::Pic(pic)), shifted(&f.to_picture(&IDENTITY), by), 1.0));
    }
    for (edges, t, opacity) in &marks {
        passes.add(MARKS, Paint::Solid(lit_color), Item::new(Soft::sharp(Cover::Edges(edges)), *t, *opacity));
    }
    for (stand, layers, shade) in &pieces {
        // through a soft letter nobody can tell
        let sharp = stand.blur < 2.0;
        let over = |from: u32| layers.iter().filter(move |l| sharp && l.height > from).map(|l| (l.cover.clone(), stand.t, l.alpha));
        if let (Some((paint, by, _)), Some(shade)) = (shadow, shade) {
            let shown = stand.masked.map_or(1.0, |(_, out)| (out * 3.0).min(1.0));
            let mut item = Item::new(shade.clone(), shifted(&stand.t, by), stand.opacity * shown);
            // the shadow comes out from behind the edge with its letter, and past it at the end
            let reach = ap.shadow.as_ref().map_or(0.0, |sh| sh.blur + sh.size + sh.offset.0.hypot(sh.offset.1));
            item.clip = stand.masked.map(|(line, out)| f.cut(line, reach * out * out * out));
            if stand.opacity < 1.0 {
                item.over.extend(over(SHADOWS));
            }
            passes.add(SHADOWS, paint, item);
        }
        for l in layers {
            let mut item = Item::new(l.cover.clone(), stand.t, stand.opacity);
            item.clip = stand.masked.map(|(line, _)| f.cut(line, 0.0));
            if stand.opacity < 1.0 {
                item.over.extend(over(l.height));
            }
            passes.add(l.height, l.paint, item);
        }
    }
    passes.list.sort_by_key(|p| p.height);
    compose_passes(spec, p, passes)
}

struct Passes<'a> {
    screen: Window,
    list: Vec<Pass<'a>>,
}

impl<'a> Passes<'a> {
    fn add(&mut self, height: u32, paint: Paint, mut item: Item<'a>) {
        item.win = meet(window_of(item.cover.bounds(), &item.t), self.screen);
        if let Some(clip) = &item.clip {
            // the corners of the cut box
            let corner = |a: [f32; 3], b: [f32; 3]| {
                let det = a[0] * b[1] - a[1] * b[0];
                ((a[1] * b[2] - b[1] * a[2]) / det, (b[0] * a[2] - a[0] * b[2]) / det)
            };
            let c: [_; 4] = std::array::from_fn(|i| corner(clip[i], clip[(i + 1) % 4]));
            let b = c.iter().fold(NOWHERE, |b, c| join(b, [c.0, c.1, c.0, c.1]));
            if b.iter().all(|v| v.is_finite()) {
                item.win = meet(item.win, window_of(b, &IDENTITY));
            }
        }
        if item.opacity <= MIN_OPACITY || item.win[0] >= item.win[2] || item.win[1] >= item.win[3] {
            return;
        }
        match invert_xform(&item.t) {
            Some(inv) => item.inv = inv,
            None => return,
        }
        match self.list.iter_mut().find(|p| p.height == height && p.paint == paint) {
            Some(p) => p.items.push(item),
            None => self.list.push(Pass { height, paint, items: vec![item] }),
        }
    }
}

impl<'a> Item<'a> {
    fn new(cover: Soft<'a>, t: Xform, opacity: f32) -> Item<'a> {
        Item { cover, t, inv: IDENTITY, win: [0; 4], opacity, clip: None, over: Vec::new() }
    }

    /// Its coverage of the pixels of `win`, into `out`.
    fn draw(&self, win: Window, s: &mut Scratch, out: &mut Vec<f32>) {
        self.cover.draw(&self.t, &self.inv, win, s, out);
        if !self.over.is_empty() {
            let (mut open, mut one) = (std::mem::take(&mut s.open), std::mem::take(&mut s.one));
            open.clear();
            open.resize(out.len(), 1.0);
            for (cover, t, alpha) in &self.over {
                let Some(inv) = invert_xform(t) else { continue };
                cover.draw(t, &inv, win, s, &mut one);
                open.iter_mut().zip(&one).for_each(|(o, c)| *o *= 1.0 - c * alpha);
            }
            // seen through a layer above of opacity `o`, this has to show as much as through the
            // whole layer at rest, times `o`
            for (v, open) in out.iter_mut().zip(&open) {
                *v *= open / (1.0 - (1.0 - open) * self.opacity).max(1e-6);
            }
            (s.open, s.one) = (open, one);
        }
        if let Some(clip) = &self.clip {
            for (row, y) in out.chunks_exact_mut((win[2] - win[0]) as usize).zip(win[1]..) {
                let inside = |x: i32| clip.iter().map(|[a, b, c]| a * (x as f32 + 0.5) + b * (y as f32 + 0.5) + c).fold(f32::MAX, f32::min);
                // what holds at both ends of a row holds between them
                if inside(win[0]).min(inside(win[2] - 1)) >= 0.5 {
                    continue;
                }
                for (v, x) in row.iter_mut().zip(win[0]..) {
                    *v *= (inside(x) + 0.5).clamp(0.0, 1.0);
                }
            }
        }
        if self.opacity < 1.0 {
            out.iter_mut().for_each(|v| *v *= self.opacity);
        }
    }
}

/// The colour of a gradient along a row of pixels.
struct Ramp {
    start: [f32; 4],
    end: [f32; 4],
    /// Position on the ramp at the picture's origin, and its change per pixel across and down.
    t: [f32; 3],
}

impl Ramp {
    fn new(spec: &LayerSpec, p: &Prepared, inv: &Xform) -> Option<Ramp> {
        let g = spec.appearance.gradient.as_ref()?;
        let lb = p.layout.bounds;
        let (cx, cy) = ((lb[0] + lb[2]) * 0.5, (lb[1] + lb[3]) * 0.5);
        let (ay, ax) = g.angle.to_radians().sin_cos();
        let corners = [(lb[0], lb[1]), (lb[2], lb[1]), (lb[0], lb[3]), (lb[2], lb[3])];
        let half = corners.iter().map(|(x, y)| ((x - cx) * ax + (y - cy) * ay).abs()).fold(1e-3_f32, f32::max);
        let to_layer = compose(&invert_xform(&p.m)?, inv);
        let at = |x: f32, y: f32| {
            let (lx, ly) = apply(&to_layer, x, y);
            (((lx - cx) * ax + (ly - cy) * ay) / half + 1.0 - g.offset / 50.0) * 0.5
        };
        let o = at(0.0, 0.0);
        let straight = |c: [f32; 4]| [0, 1, 2, 3].map(|i| if i < 3 { filmcraft_color::srgb_to_linear(c[i]) } else { c[3].clamp(0.0, 1.0) });
        Some(Ramp { start: straight(g.start), end: straight(g.end), t: [o, at(1.0, 0.0) - o, at(0.0, 1.0) - o] })
    }

    /// Premultiplied linear colour at a pixel.
    fn at(&self, x: i32, y: i32) -> [f32; 4] {
        let t = (self.t[0] + self.t[1] * (x as f32 + 0.5) + self.t[2] * (y as f32 + 0.5)).clamp(0.0, 1.0);
        let c: [f32; 4] = std::array::from_fn(|i| self.start[i] * (1.0 - t) + self.end[i] * t);
        [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
    }
}

fn compose_passes(spec: &LayerSpec, p: &Prepared, passes: Passes) -> Option<LayerRaster> {
    let all = passes.list.iter().flat_map(|p| &p.items).map(|i| i.win).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    let (w, h) = ((all[2] - all[0]) as usize, (all[3] - all[1]) as usize);
    if w * h > 64 << 20 {
        return None;
    }
    let opacity = spec.transform.opacity;
    // a band fits a core's own cache
    let rows = (h / (rayon::current_num_threads() * 3)).clamp(4, 32).min((384 << 10) / (w * 16)).max(4);
    // zeroed by the system page by page, on the core that draws there
    let mut px = vec![0.0f32; w * h * 4];
    px.par_chunks_mut(w * 4 * rows).enumerate().for_each_init(
        || (Scratch::default(), Vec::new(), Vec::new()),
        |(s, cover, sum), (i, out)| {
            let y0 = all[1] + (i * rows) as i32;
            let band = [all[0], y0, all[2], y0 + (out.len() / (w * 4)) as i32];
            for pass in &passes.list {
                draw_pass(spec, p, pass, band, s, cover, sum, out);
            }
            if opacity < 1.0 {
                out.iter_mut().for_each(|v| *v *= opacity);
            }
        },
    );
    Some(LayerRaster { x: all[0], y: all[1], img: Image { w, h, px } })
}

/// Draw one pass into a band of the picture. The items meet in `sum` first, so the seams between
/// letters that touch close exactly.
#[allow(clippy::too_many_arguments)]
fn draw_pass(spec: &LayerSpec, p: &Prepared, pass: &Pass, band: Window, s: &mut Scratch, cover: &mut Vec<f32>, sum: &mut Vec<f32>, out: &mut [f32]) {
    let w = (band[2] - band[0]) as usize;
    let hit = |i: &&Item| i.win[1] < band[3] && i.win[3] > band[1];
    let Some((from, to)) = pass.items.iter().filter(hit).map(|i| (i.win[0], i.win[2])).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else { return };
    let channels = if matches!(pass.paint, Paint::Solid(_)) { 1 } else { 4 };
    let sw = (to - from) as usize;
    sum.clear();
    sum.resize(sw * (band[3] - band[1]) as usize * channels, 0.0);
    for item in pass.items.iter().filter(hit) {
        let win = meet(item.win, band);
        let n = (win[2] - win[0]) as usize;
        item.draw(win, s, cover);
        let ramp = if channels == 4 { Ramp::new(spec, p, &item.inv) } else { None };
        for (row, y) in cover.chunks_exact(n).zip(win[1]..) {
            let at = ((y - band[1]) as usize * sw + (win[0] - from) as usize) * channels;
            let to = &mut sum[at..at + n * channels];
            match (pass.paint, &ramp) {
                (Paint::Gradient { toward, share }, Some(ramp)) => {
                    for ((o, &a), x) in to.as_chunks_mut::<4>().0.iter_mut().zip(row).zip(win[0]..) {
                        if a > 0.0 {
                            let c = ramp.at(x, y);
                            let c: [f32; 4] = std::array::from_fn(|i| c[i] + (toward[i] - c[i]) * share);
                            let k = a * if c[3] * a > 1.0 - o[3] { (1.0 - o[3]).max(0.0) / (c[3] * a) } else { 1.0 };
                            o.iter_mut().zip(c).for_each(|(o, c)| *o += c * k);
                        }
                    }
                }
                _ if matches!(pass.height, SHADOWS | FILLS) => to.iter_mut().zip(row).for_each(|(o, a)| *o = (*o + a).min(1.0)),
                _ => to.iter_mut().zip(row).for_each(|(o, a)| *o = o.max(*a)),
            }
        }
    }
    let left = (from - band[0]) as usize * 4;
    for (row, sums) in out.chunks_exact_mut(w * 4).zip(sum.chunks_exact(sw * channels)) {
        let row = row[left..left + sw * 4].as_chunks_mut::<4>().0;
        if let Paint::Solid(c) = pass.paint {
            // four at a time, over what is seen at all
            for (px, a) in row.chunks_mut(4).zip(sums.chunks(4)) {
                if a.iter().all(|a| *a < 1e-5) {
                    continue;
                }
                for (o, &a) in px.iter_mut().zip(a) {
                    let k = 1.0 - c[3] * a;
                    for i in 0..4 {
                        o[i] = c[i] * a + o[i] * k;
                    }
                }
            }
        } else {
            for (o, c) in row.iter_mut().zip(sums.as_chunks::<4>().0) {
                let k = 1.0 - c[3];
                o.iter_mut().zip(c).for_each(|(o, c)| *o = c + *o * k);
            }
        }
    }
}

/// What a prepared text depends on: its letters and the sizes in its look, but no colours and not
/// the time.
fn shape_key(spec: &LayerSpec, t: &TextProps, snap: bool, by: By) -> u64 {
    let ap = &spec.appearance;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let (st, ps) = text_styles(t);
    (filmcraft_text::fonts::generation(), &t.text, &ps, text_runs(t, &st), st, snap, by as u8, spec.motion.is_none(), ap.fill.is_some()).hash(&mut h);
    let mut bits = |v: f32| v.to_bits().hash(&mut h);
    for k in &ap.strokes {
        for s in k.runs.iter().chain([&k.style]) {
            bits(if s.active() { s.width } else { -1.0 });
            bits(s.kind as f32);
            // which runs share a style decides how their outlines are joined
            bits(if *s == k.style { 1.0 } else { 0.0 });
        }
        bits(-2.0);
    }
    if let Some((_, pad, r)) = ap.background {
        [pad, r, ap.background_fit as f32].into_iter().for_each(&mut bits);
    }
    if let Some(sh) = &ap.shadow {
        [-3.0, sh.size, sh.blur].into_iter().for_each(&mut bits);
    }
    h.finish()
}

/// Whether a text prepared under `a` can be drawn under `b`: always when only shifted (still
/// letters by whole pixels), and gliding ones turned or a little larger or smaller too.
fn serves(a: &Xform, b: &Xform, snap: bool) -> bool {
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    if a[..4] == b[..4] {
        return !snap || whole(b[4] - a[4]) && whole(b[5] - a[5]);
    }
    let Some(inv) = invert_xform(a).filter(|_| !snap) else { return false };
    let r = compose(b, &inv);
    (r[0] - r[3]).abs() < 1e-3 && (r[1] + r[2]).abs() < 1e-3 && (0.8..1.25).contains(&xform_scale(&r))
}

struct Kept {
    key: u64,
    used: u64,
    text: Arc<Prepared>,
}

#[derive(Default)]
struct Shelf {
    clock: u64,
    kept: Vec<Kept>,
    /// Texts some thread is preparing right now: key and transform.
    making: Vec<(u64, Xform)>,
}

static SHELF: Mutex<Shelf> = Mutex::new(Shelf { clock: 0, kept: Vec::new(), making: Vec::new() });
static MADE: Condvar = Condvar::new();

/// Takes a text off the list of those in the making, also when preparing it failed.
struct Making(u64, Xform);

impl Drop for Making {
    fn drop(&mut self) {
        let mut c = SHELF.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = c.making.iter().position(|m| m.0 == self.0 && m.1 == self.1) {
            c.making.swap_remove(i);
        }
        MADE.notify_all();
    }
}

/// The text ready to be drawn under `m`: kept from an earlier frame, or prepared now. Frames that
/// need the same text at once share one preparation.
fn prepared(spec: &LayerSpec, t: &TextProps, m: &Xform, snap: bool, by: By) -> Arc<Prepared> {
    let key = shape_key(spec, t, snap, by);
    // a thread of the pool must not wait: the text may be waiting for that very thread
    let may_wait = rayon::current_thread_index().is_none();
    let mut c = SHELF.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        c.clock += 1;
        let now = c.clock;
        if let Some(k) = c.kept.iter_mut().find(|k| k.key == key && serves(&k.text.m, m, snap)) {
            k.used = now;
            return k.text.clone();
        }
        if !(may_wait && c.making.iter().any(|(k, of)| *k == key && serves(of, m, snap))) {
            break;
        }
        c = MADE.wait(c).unwrap_or_else(PoisonError::into_inner);
    }
    c.making.push((key, *m));
    drop(c);
    let making = Making(key, *m);
    let text = Arc::new(Prepared::new(spec, t, m, snap, by, spec.motion.is_none()));
    let mut c = SHELF.lock().unwrap_or_else(PoisonError::into_inner);
    let used = c.clock;
    c.kept.push(Kept { key, used, text: text.clone() });
    let mut held = c.kept.iter().map(|k| k.text.bytes).sum::<usize>();
    while c.kept.len() > 1
        && (c.kept.len() > MAX_PREPARED || held > MAX_PREPARED_BYTES)
        && let Some(i) = (0..c.kept.len() - 1).min_by_key(|&i| c.kept[i].used)
    {
        held -= c.kept.remove(i).text.bytes;
    }
    drop(c);
    drop(making);
    text
}

#[cfg(test)]
mod tests;
