//! Steady and Remove Background on the GPU against the CPU's (`filmcraft_render::{steady, matte}`).

use std::sync::Arc;

use filmcraft_frame::VideoFrame;
use filmcraft_geom::Affine;
use filmcraft_render::gpufx::FxOp;
use filmcraft_render::matte::{self, Fill, Mask, Settings};
use filmcraft_render::plan::{LayerFx, effect_image};
use filmcraft_render::steady::Pass;

use super::GpuCompositor;
use super::blend_tests::device;
use super::sphere_tests::picture;

fn scene(x: f64, y: f64) -> [f64; 3] {
    let v = 0.5 + 0.25 * (40.0 * x).sin() * (31.0 * y).cos() + 0.1 * (150.0 * x + 90.0 * y).sin();
    [v, 0.5 * v + 0.3 * x, 0.7 - 0.4 * v * y]
}

/// The share of values that are `most` or less apart, and the largest difference.
fn apart(a: &[f32], b: &[f32], most: f32) -> (f64, f32) {
    assert_eq!(a.len(), b.len());
    let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    (off.clone().filter(|o| *o <= most).count() as f64 / a.len() as f64, off.fold(0.0, f32::max))
}

#[test]
fn steadied_frames_on_the_gpu_match_the_cpu() {
    let Some((dev, q)) = device() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let mut c = GpuCompositor::new(&dev, &q);
    assert!(c.steady.is_some(), "steady.wgsl did not build (see the log)");
    let turned = filmcraft_render::plan::quarter_turns(1, 1.0, 1.0).inverse().unwrap();
    let shaken = Affine { a: 0.86, b: 0.02, c: -0.02, d: 0.87, e: 0.071, f: 0.052 };
    for bits in [8, 10] {
        let frame = picture(640, 360, bits, scene);
        for (inv, size) in [(shaken, (640, 360)), (shaken, (320, 180)), (shaken, (150, 84)), (shaken.then_apply(&turned), (360, 640))] {
            let pass = Pass { inv, upright: inv };
            let fx = LayerFx { size, decimation: 1, turns: 0, ops: vec![FxOp::Steady(Arc::new(pass)), FxOp::Gamma { g: 1.2 }] };
            let cpu = effect_image(&frame, &fx).px;
            let (w, h, gpu) = c.effect_image(&frame, &fx).expect("a frame");
            assert_eq!((w, h), size);
            let (share, worst) = apart(&cpu, &gpu, 0.003);
            assert!(share > 0.9995, "{bits} bits, {size:?}: {share}, worst {worst}");
        }
    }
}

#[test]
fn a_background_is_taken_away_on_the_gpu_as_on_the_cpu() {
    let Some((dev, q)) = device() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let mut c = GpuCompositor::new(&dev, &q);
    let (mw, mh) = (257, 145);
    let round = |i: usize| {
        let (x, y) = ((i % mw) as f32 / mw as f32 - 0.5, (i / mw) as f32 / mh as f32 - 0.6);
        ((0.3 - x.hypot(y)) * 2000.0 + 128.0).clamp(0.0, 255.0) as u8
    };
    let mask = Arc::new(Mask { w: mw, h: mh, alpha: (0..mw * mh).map(round).collect() });
    let map = Affine { a: 0.9, b: 0.01, c: -0.01, d: 0.9, e: 0.05, f: 0.04 };
    let plain = Settings { fill: Fill::Transparent, softness: 0.3, grow: 0.0, clean: 0.0 };
    let settings = [
        plain,
        Settings { grow: -0.01, clean: 1.0, ..plain },
        Settings { fill: Fill::Blur(0.03), softness: 0.8, grow: 0.01, clean: 0.5 },
        Settings { fill: Fill::Color([0.8, 0.1, 0.3]), softness: 0.0, ..plain },
    ];
    for size in [(400u32, 226u32), (1920, 1080)] {
        // (the two read chroma between its samples differently, which isn't what this is about)
        let (w, h) = (size.0 as usize, size.1 as usize);
        let px = (0..w * h).flat_map(|i| {
            let [r, g, b] = scene((i % w) as f64 / w as f64, (i / w) as f64 / h as f64).map(|v| v.clamp(0.0, 1.0) as f32);
            [r, g, b, 1.0]
        });
        let frame = VideoFrame::rgba_f32(size.0, size.1, px.collect());
        for s in settings {
            let fx = LayerFx { size, decimation: 1, turns: 0, ops: vec![FxOp::Matte(Arc::new(matte::Pass::new(mask.clone(), map, s)))] };
            let cpu = effect_image(&frame, &fx).px;
            let (_, _, gpu) = c.effect_image(&frame, &fx).expect("a frame");
            let (share, worst) = apart(&cpu, &gpu, 0.004);
            assert!(share > 0.9995 && worst < 0.05, "{size:?}, {s:?}: {share}, worst {worst}");
        }
    }
}

/// How long the passes take at 4K: `cargo test ... -- --ignored --nocapture how_long`.
#[test]
#[ignore = "a measurement"]
fn how_long_4k_takes() {
    let Some((dev, q)) = device() else { return };
    let mut c = GpuCompositor::new(&dev, &q);
    let frame: Arc<VideoFrame> = Arc::new(picture(3840, 2160, 8, scene));
    let mask = Arc::new(Mask { w: 512, h: 288, alpha: vec![200; 512 * 288] });
    let inv = Affine { a: 0.86, b: 0.02, c: -0.02, d: 0.87, e: 0.071, f: 0.052 };
    let steady = FxOp::Steady(Arc::new(Pass { inv, upright: inv }));
    let matte = |fill| FxOp::Matte(Arc::new(matte::Pass::new(mask.clone(), inv, Settings { fill, softness: 0.3, grow: 0.0, clean: 0.5 })));
    let gamma = FxOp::Gamma { g: 1.1 };
    for (what, ops) in [
        ("one colour pass", vec![gamma.clone()]),
        ("steady", vec![steady.clone()]),
        ("steady, colour", vec![steady.clone(), gamma]),
        ("transparent", vec![matte(Fill::Transparent)]),
        ("steady, blur", vec![steady, matte(Fill::Blur(0.02))]),
    ] {
        let fx = Arc::new(LayerFx { size: (3840, 2160), decimation: 1, turns: 0, ops });
        let layer = filmcraft_render::plan::PlanLayer {
            fx: Some(fx),
            ..filmcraft_render::plan::PlanLayer::new(frame.clone(), Affine::IDENTITY, 1.0, filmcraft_render::Blend::Normal)
        };
        let plan = filmcraft_render::plan::FramePlan::Layers { width: 3840, height: 2160, layers: vec![layer] };
        let run = |c: &mut GpuCompositor, n: usize| {
            let t = std::time::Instant::now();
            (0..n).for_each(|_| {
                c.composite_prepared(&plan, None);
            });
            let _ = dev.poll(wgpu::PollType::wait_indefinitely());
            t.elapsed().as_secs_f64() * 1000.0 / n as f64
        };
        run(&mut c, 5);
        println!("{what}: {:.1} ms a frame", run(&mut c, 60));
    }
}
