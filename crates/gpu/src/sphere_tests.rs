//! 360° views on the GPU against the CPU's (`filmcraft_render::sphere::draw`), from both lenses' pictures
//! in one frame and in two, and from a stitched one.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use filmcraft_color::{ColorInfo, Range, rgb_to_ycbcr, srgb_to_linear};
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_render::gpufx::FxOp;
use filmcraft_render::plan::{LayerFx, effect_image};
use filmcraft_render::sphere::Pass;
use filmcraft_sphere::{Layout, Look, Quat, Rig, Stitch, Vec3, View, sample::lens_samples, stitch::COLUMNS};

use super::GpuCompositor;
use super::blend_tests::device;

/// The signal of the world in a direction: smooth, with fine stripes.
fn world(d: Vec3) -> [f64; 3] {
    let stripes = 0.08 * (60.0 * d.z).sin() * (47.0 * d.x).cos();
    [0.5 + 0.3 * d.x + stripes, 0.5 + 0.3 * d.y + stripes, 0.5 + 0.3 * d.z - stripes]
}

/// A 4:2:0 picture of `w` x `h` whose signal at a point (shares) is `f`.
pub(super) fn picture(w: usize, h: usize, bits: u32, f: impl Fn(f64, f64) -> [f64; 3]) -> VideoFrame {
    let scale = f64::from(1u32 << (bits - 8));
    let plane = |w: usize, h: usize, c: usize| -> Vec<u16> {
        let at = |i: usize| f(((i % w) as f64 + 0.5) / w as f64, ((i / w) as f64 + 0.5) / h as f64).map(|v| v as f32);
        let code = |[r, g, b]: [f32; 3]| {
            let v = f64::from(rgb_to_ycbcr(r, g, b, filmcraft_color::Matrix::Bt709)[c]);
            (if c == 0 { 16.0 + 219.0 * v } else { 128.0 + 224.0 * v }) * scale
        };
        (0..w * h).map(|i| code(at(i)).round() as u16).collect()
    };
    let planes = [plane(w, h, 0), plane(w / 2, h / 2, 1), plane(w / 2, h / 2, 2)];
    let data = if bits == 8 {
        PixelData::Yuv8 { planes: planes.map(|p| Arc::new(p.into_iter().map(|v| v as u8).collect())), chroma: Chroma::C420, alpha: None }
    } else {
        PixelData::Yuv16 { planes: planes.map(Arc::new), chroma: Chroma::C420, bits, alpha: None }
    };
    VideoFrame { width: w as u32, height: h as u32, data, color: ColorInfo { range: Range::Limited, ..ColorInfo::REC709 }, par: (1, 1), pts: Default::default() }
}

/// What a lens of [`Rig::nominal`] shows of the world.
fn lens(i: usize, x: f64, y: f64) -> [f64; 3] {
    let lens = Rig::nominal().lenses[i];
    let (x, y) = ((x - 0.5) / lens.focal[0], (y - 0.5) / lens.focal[1]);
    let theta = x.hypot(y);
    if theta > lens.max_theta + 0.05 {
        return [0.0; 3];
    }
    let k = if theta > 0.0 { theta.sin() / theta } else { 1.0 };
    world(lens.from_body.inverse().rotate(Vec3::new(x * k, y * k, theta.cos())))
}

fn frames(side: usize) -> Vec<(&'static str, Layout, VideoFrame)> {
    let apart = |bits| VideoFrame::side_by_side(Arc::new(picture(side, side, bits, |x, y| lens(0, x, y))), Arc::new(picture(side, side, bits, |x, y| lens(1, x, y))));
    let around = |x: f64, y: f64| {
        let (a, up) = ((x - 0.5) * TAU, (0.5 - y) * PI);
        world(Vec3::new(a.sin() * up.cos(), a.cos() * up.cos(), up.sin()))
    };
    vec![
        ("two pictures", Layout::DualFisheye, apart(10)),
        ("one picture", Layout::DualFisheye, apart(10).cpu_pixels().unwrap()),
        ("8 bits", Layout::DualFisheye, apart(8)),
        ("stitched", Layout::Equirect, picture(side * 2, side, 10, around)),
    ]
}

fn pass(layout: Layout, view: View, stitch: &Arc<Stitch>) -> Pass {
    Pass { layout, rig: Rig::nominal(), stitch: stitch.clone(), view, turn: Quat::about(Vec3::X, 0.2) * view.rotation(), softness: 0.5, distance: 0.0 }
}

#[test]
fn views_on_the_gpu_match_the_cpu() {
    let Some((dev, q)) = device() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let mut c = GpuCompositor::new(&dev, &q);
    assert!(c.sphere.is_some(), "sphere.wgsl did not build (see the log)");
    let plain = Arc::new(Stitch::default());
    let mut uneven = Stitch { align: [Quat::about(Vec3::X, 0.01), Quat::about(Vec3::Y, -0.008)], falloff: [[0.02, -0.05, -0.3], [0.0, 0.0, -0.25]], ..Stitch::default() };
    for (i, column) in uneven.columns.iter_mut().enumerate() {
        let a = (i as f64 + 0.5) / COLUMNS as f64 * TAU;
        column.shift = 0.01 + 0.01 * a.sin() as f32;
        column.seam = 0.04 * (a * 3.0).cos() as f32;
        column.gain = [[1.1, 1.0, 0.9 + 0.05 * a.cos() as f32], [0.9, 1.0, 1.1]];
    }
    let stitches = [("plain", plain), ("measured", Arc::new(uneven))];
    let base = View { pan: 63.0, tilt: -12.0, roll: 9.0, ..View::default() };
    let mut worst = 0.0f32;
    for (what, layout, frame) in frames(512) {
        for (how, stitch) in &stitches {
            for look in Look::ALL {
                for size in [(108u32, 192u32), (360, 203)] {
                    let pass = pass(layout, look.applied(base), stitch);
                    let fx = LayerFx { size, decimation: 1, turns: 0, ops: vec![FxOp::Reframe(Arc::new(pass))] };
                    let cpu = effect_image(&frame, &fx).px;
                    let (w, h, gpu) = c.effect_image(&frame, &fx).expect("a view");
                    assert_eq!((w, h), size);
                    let mut off: Vec<f32> = cpu.iter().zip(&gpu).map(|(a, b)| (a - b).abs()).collect();
                    off.sort_by(f32::total_cmp);
                    // where the number of samples changes, the two may take a different one
                    let most = off[off.len() * 999 / 1000];
                    worst = worst.max(most);
                    assert!(most < 0.004, "{what}, {how}, {look:?}, {size:?}: {most} (most {})", off[off.len() - 1]);
                }
            }
        }
    }
    eprintln!("99.9 % of values within {worst}");
}

/// The picture holds what the world has in the directions of the view, across the join too.
#[test]
fn a_view_shows_the_world_where_it_looks() {
    for (what, layout, frame) in frames(1024) {
        for look in Look::ALL {
            let p = pass(layout, look.applied(View { pan: 85.0, ..View::default() }), &Arc::new(Stitch::default()));
            let (w, h) = (135, 240);
            let img = effect_image(&frame, &LayerFx { size: (w, h), decimation: 1, turns: 0, ops: vec![FxOp::Reframe(Arc::new(p.clone()))] });
            for (x, y) in [(67, 120), (10, 20), (120, 30), (40, 200), (67, 60)] {
                let d = p.turn.rotate(p.view.ray(f64::from(x) + 0.5 - 67.5, 120.0 - f64::from(y) - 0.5, 135.0, 240.0));
                let want = world(d).map(|v| srgb_to_linear(v as f32));
                let got = img.get(x as usize, y as usize);
                let off = (0..3).map(|c| (want[c] - got[c]).abs()).fold(0.0, f32::max);
                // a pixel of a wide look covers a whole stripe
                let most = if matches!(look, Look::Flat | Look::Wide) { 0.02 } else { 0.12 };
                assert!(off < most, "{what}, {look:?} at {x}, {y}: {got:?} for {want:?} ({:?})", lens_samples(&p.rig, &p.stitch, d, 0.5, 0.0));
            }
        }
    }
}

/// 8K pictures are 44 MB of texture for each lens: only as many stay as the budget has room for.
#[test]
fn large_pictures_leave_when_the_next_ones_come() {
    let Some((dev, q)) = device() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let mut c = GpuCompositor::new(&dev, &q);
    let one = 256 * 256 * 3;
    c.upload_budget = one * 5;
    let stitch = Arc::new(Stitch::default());
    for _ in 0..6 {
        let (_, layout, frame) = frames(256).swap_remove(0);
        let ops = vec![FxOp::Reframe(Arc::new(pass(layout, View::default(), &stitch)))];
        let (_, _, px) = c.effect_image(&frame, &LayerFx { size: (54, 96), decimation: 1, turns: 0, ops }).expect("a view");
        assert!(px.as_chunks::<4>().0.iter().any(|p| p[0] > 0.1), "both lenses' pictures are there");
        assert!(c.uploads.values().map(|u| u.bytes).sum::<u64>() <= one * 5);
    }
    assert!(c.uploads.len() >= 4, "the last ones stay");
}
