use super::super::{layer_matrix, raster_layer, raster_layer_cached, xform};
use super::*;
use filmcraft_geom::Vec2;
use filmcraft_project::graphic::{LayerContent, eval_layer, new_text_layer};
use filmcraft_project::graphic_design::{CharStyle, LayerExtra, StyleRun};
use filmcraft_project::text_motion::{HIGHLIGHT_OPTS, LOOP_OPTS, MOVE_OPTS};
use filmcraft_project::{EffectInstance, Param, ParamValue};
use filmcraft_time::Tick;

const LENGTH: f64 = 4.0;

fn on(b: bool) -> ParamValue {
    ParamValue::Bool(b)
}
fn num(v: f64) -> ParamValue {
    ParamValue::Float(v)
}
fn pick(i: u32) -> ParamValue {
    ParamValue::Choice(i)
}

fn layer(text: &str, w: usize, h: usize, size: f64, set: &[(&str, ParamValue)]) -> EffectInstance {
    let mut e = new_text_layer(text, Vec2::new(w as f64 / 2.0, h as f64 * 0.4), size);
    for (k, v) in [("align", pick(1)), ("in_time", num(0.8))].iter().chain(set) {
        assert!(e.params.insert((*k).to_string(), Param::new(v.clone())).is_some(), "{k}");
    }
    e
}

/// The layer at `at` seconds as shown and as it would stand still.
fn frames(e: &EffectInstance, at: f64, w: usize, h: usize) -> (Image, Image) {
    let mut spec = eval_layer(e, Tick::ZERO, (w as u32, h as u32)).unwrap();
    let m = xform(&layer_matrix(&spec));
    let draw = |r: Option<Arc<LayerRaster>>| {
        let mut img = Image::new(w, h);
        if let Some(r) = r {
            super::super::composite_raster(&mut img, &r, 0, 0);
        }
        img
    };
    let still = draw(raster_layer(&spec, &m, w, h).map(Arc::new));
    spec.motion = TextMotion::of(e, Tick::ZERO, at, LENGTH);
    assert!(spec.motion.is_some(), "moves at {at}");
    (draw(raster_layer_cached(&spec, &m, w, h)), still)
}

/// Largest and mean difference.
fn apart(a: &Image, b: &Image) -> (f32, f32) {
    let d = a.px.iter().zip(&b.px).map(|(a, b)| (a - b).abs());
    (d.clone().fold(0.0, f32::max), d.sum::<f32>() / a.px.len() as f32)
}

fn looks() -> Vec<(&'static str, Vec<(&'static str, ParamValue)>)> {
    vec![
        ("plain", vec![]),
        ("stroke and shadow", vec![("stroke", on(true)), ("shadow", on(true)), ("shadow_blur", num(12.0))]),
        ("grown shadow of a box", vec![("shadow", on(true)), ("shadow_size", num(6.0)), ("background", on(true)), ("background_opacity", num(50.0))]),
        ("grown shadow", vec![("shadow", on(true)), ("shadow_size", num(9.0)), ("shadow_blur", num(20.0))]),
        ("words in boxes", vec![("background", on(true)), ("background_fit", pick(2)), ("background_radius", num(10.0)), ("underline", on(true))]),
        ("lines in boxes", vec![("background", on(true)), ("background_fit", pick(1)), ("background_size", num(30.0))]),
        ("gradient", vec![("fill_kind", pick(1)), ("gradient_angle", num(30.0))]),
        ("outline only", vec![("fill", on(false)), ("stroke", on(true)), ("stroke2", on(true)), ("stroke2_type", pick(2))]),
        ("turned", vec![("rotation", num(17.0)), ("stroke", on(true)), ("shadow", on(true))]),
    ]
}

#[test]
fn text_that_has_arrived_is_the_still_text() {
    for text in ["Hello fine\nWorld", "नमस्ते क्षत्रिय\nदुनिया", "سلام عليكم"] {
        for (name, look) in looks() {
            for by in 0..4 {
                let mut e = layer(text, 700, 420, 90.0, &look);
                e.params.insert("in_move".into(), Param::new(pick(2)));
                e.params.insert("in_by".into(), Param::new(pick(by)));
                let mut red = CharStyle { fill: Some([1.0, 0.1, 0.0, 1.0]), ..Default::default() };
                red.stroke_width = Some(7.0);
                e.layer = Some(Box::new(LayerExtra { runs: vec![StyleRun { start: 1, end: 3, style: red }], ..Default::default() }));
                let (moving, still) = frames(&e, 0.7999, 700, 420);
                let (most, mean) = apart(&moving, &still);
                // still text is sampled at five heights in a pixel, moving text exactly; and turned still
                // text is one outline, where the edges of letters that touch don't add up
                assert!((most < 0.26 || name == "turned") && mean < 0.0012, "{text:?} {name} by {by}: {most} {mean}");
            }
        }
    }
}

/// Keyframed text is put together from letters kept at a round size, with one coarse shadow; it looks
/// like the same text drawn word by word at its own size.
#[test]
fn letters_kept_for_keyframes_look_like_those_drawn_afresh() {
    for (name, look) in looks() {
        let e = layer("Hello fine\nनमस्ते", 700, 420, 83.0, &[&look[..], &[("in_move", pick(2))]].concat());
        let mut spec = eval_layer(&e, Tick::ZERO, (700, 420)).unwrap();
        let m = xform(&layer_matrix(&spec));
        spec.animated = Animated::Place;
        let mut draw = |motion| {
            spec.motion = motion;
            let mut img = Image::new(700, 420);
            super::super::composite_raster(&mut img, &raster_layer_cached(&spec, &m, 700, 420).unwrap(), 0, 0);
            img
        };
        let afresh = draw(TextMotion::of(&e, Tick::ZERO, 0.799_999, LENGTH));
        let (most, mean) = apart(&draw(None), &afresh);
        // distances measured on the pixels of a small letter are up to half a pixel off
        let stroked = spec.appearance.strokes.iter().any(|k| k.style.active());
        assert!((most < 0.1 || stroked) && mean < 0.0015, "{name}: {most} {mean}");
    }
}

#[test]
fn every_movement_draws_and_ends_where_it_should() {
    for text in ["One two 👍🏽", "नमस्ते दोस्त"] {
        for kind in 1..MOVE_OPTS.len() as u32 {
            let e = layer(text, 600, 300, 80.0, &[("in_move", pick(kind)), ("in_by", pick(kind % 4)), ("in_ease", pick(3)), ("shadow", on(true))]);
            let sum = |at: f64| frames(&e, at, 600, 300).0.px.iter().skip(3).step_by(4).sum::<f32>();
            assert!(sum(0.0) < 1.0, "{} is hidden at first: {}", MOVE_OPTS[kind as usize], sum(0.0));
            assert!(sum(0.5) > 100.0, "{}", MOVE_OPTS[kind as usize]);
        }
        for (id, n) in [("loop_move", LOOP_OPTS.len()), ("highlight", HIGHLIGHT_OPTS.len())] {
            for kind in 1..n as u32 {
                for vertical in [false, true] {
                    let e = layer(
                        text,
                        600,
                        700,
                        60.0,
                        &[(id, pick(kind)), ("vertical", on(vertical)), ("highlight_color", ParamValue::Color([1.0, 0.0, 0.0, 1.0]))],
                    );
                    let (moving, still) = frames(&e, 1.1, 600, 700);
                    assert!(apart(&moving, &still).0 > 0.05, "{id} {kind} shows");
                }
            }
        }
    }
}

#[test]
fn a_masked_line_never_leaves_its_own_box() {
    for (kind, text) in [(6, "Åpgqy flying\nsecond"), (7, "नमस्ते\nदुनिया")] {
        let e = layer(text, 700, 500, 100.0, &[("in_move", pick(kind)), ("in_by", pick(2)), ("font", ParamValue::Text("Hind".into())), ("leading", num(80.0))]);
        let LayerContent::Text(t) = eval_layer(&e, Tick::ZERO, (700, 500)).unwrap().content else { unreachable!() };
        let l = super::super::text_layout(&t);
        let inside = |y: f32| l.lines.iter().any(|l| y > l.baseline - l.ascent - 2.0 && y < l.baseline + l.descent + 2.0);
        for i in 0..40 {
            let (img, _) = frames(&e, i as f64 * 0.02, 700, 500);
            for y in (0..500).filter(|y| !inside(*y as f32 + 0.5 - 200.0)) {
                assert!((0..700).all(|x| img.get(x, y)[3] < 1e-3), "row {y} in frame {i}");
            }
        }
        assert!(frames(&e, 0.0, 700, 500).0.px.iter().all(|v| *v < 1e-3), "hidden at first");
    }
}

/// Text that creeps down by a fiftieth of a pixel changes evenly: no pixel jumps, and its middle moves
/// just as far every time.
#[test]
fn slow_moves_are_smooth_in_both_directions() {
    let e = layer("Smooth", 420, 200, 72.0, &[("stroke", on(true)), ("stroke_width", num(3.0))]);
    let mut spec = eval_layer(&e, Tick::ZERO, (420, 200)).unwrap();
    spec.animated = Animated::Place;
    for (dx, dy) in [(0.0, 0.02), (0.02, 0.0)] {
        let shot = |i: usize| {
            let mut m = xform(&layer_matrix(&spec));
            (m[4], m[5]) = (m[4] + dx * i as f32, m[5] + dy * i as f32);
            let r = raster_layer_cached(&spec, &m, 420, 200).unwrap();
            let mut img = Image::new(420, 200);
            super::super::composite_raster(&mut img, &r, 0, 0);
            let (mut sum, mut at) = (0.0f64, 0.0f64);
            for y in 0..200 {
                for x in 0..420 {
                    let a = f64::from(img.get(x, y)[3]);
                    sum += a;
                    at += a * if dx > 0.0 { x as f64 } else { y as f64 };
                }
            }
            (img, at / sum)
        };
        let mut last = shot(0);
        for i in 1..100 {
            let next = shot(i);
            assert!(apart(&next.0, &last.0).0 < 0.09, "step {i}: {}", apart(&next.0, &last.0).0);
            assert!((next.1 - last.1 - 0.02).abs() < 0.004, "step {i}: {}", next.1 - last.1);
            last = next;
        }
    }
}

/// Halfway through a fade the fill hides its stroke and shadow as when the text stands.
#[test]
fn a_letter_fades_as_one_picture() {
    let e = layer("H", 200, 200, 150.0, &[("in_move", pick(1)), ("stroke", on(true)), ("shadow", on(true)), ("shadow_distance", num(0.0))]);
    let (img, still) = frames(&e, 0.2, 200, 200);
    let part = img.px.iter().skip(3).step_by(4).fold(0.0f32, |a, v| a.max(*v));
    assert!((0.2..0.8).contains(&part), "{part}");
    for (a, b) in img.px.iter().zip(&still.px) {
        assert!((a - b * part).abs() < 0.03 + 0.2 * part * f32::from(b.fract() != 0.0), "{a} {b} {part}");
    }
}

/// Playback draws several frames of a title at once, all of which need what no frame has made yet.
#[test]
fn frames_drawn_at_once_share_their_work_and_never_wait_for_themselves() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for round in 0..12 {
            let e = layer(&format!("Many letters\nin round {round}"), 900, 600, 90.0, &[("in_move", pick(10)), ("in_by", pick(0)), ("shadow", on(true))]);
            let shots: Vec<Image> = std::thread::scope(|s| {
                let draw = |i: usize| frames(&e, 0.1 + 0.05 * (i % 4) as f64, 900, 600).0;
                let all: Vec<_> = (0..8).map(|i| s.spawn(move || draw(i))).collect();
                all.into_iter().map(|t| t.join().unwrap()).collect()
            });
            assert!((0..4).all(|i| apart(&shots[i], &shots[i + 4]).0 == 0.0));
            let LayerContent::Text(t) = eval_layer(&e, Tick::ZERO, (900, 600)).unwrap().content else { unreachable!() };
            let mut spec = eval_layer(&e, Tick::ZERO, (900, 600)).unwrap();
            spec.motion = TextMotion::of(&e, Tick::ZERO, 0.1, LENGTH);
            let key = shape_key(&spec, &t, true, By::Letter);
            assert!(SHELF.lock().unwrap().kept.iter().filter(|k| k.key == key).count() <= 1, "prepared once");
        }
        done.send(()).unwrap();
    });
    finished.recv_timeout(std::time::Duration::from_secs(120)).expect("every frame is drawn");
}

/// Milliseconds per frame of a three-line title as playback asks for it (`--ignored --nocapture`).
#[test]
#[ignore = "a measurement"]
fn how_long_a_moving_title_takes() {
    let text = "Make every frame\ncount in twenty\ntwenty seven";
    for (w, h, size) in [(1080usize, 1920usize, 130.0), (2160, 3840, 260.0)] {
        let scale = size / 130.0;
        let shadow = vec![("shadow", on(true)), ("shadow_blur", num(30.0 * scale))];
        let full =
            [shadow.clone(), vec![("stroke", on(true)), ("stroke_width", num(6.0 * scale)), ("background", on(true)), ("background_fit", pick(2))]].concat();
        for (name, look) in [("plain", vec![]), ("shadow", shadow), ("stroke, shadow, boxes", full)] {
            for (kind, by) in [(2u32, 0u32), (6, 1), (10, 0), (10, 1), (8, 0)] {
                let e = layer(
                    text,
                    w,
                    h,
                    size,
                    &[&look[..], &[("in_move", pick(kind)), ("in_by", pick(by)), ("font_style", ParamValue::Text("Bold".into()))]].concat(),
                );
                let mut spec = eval_layer(&e, Tick::ZERO, (w as u32, h as u32)).unwrap();
                let m = xform(&layer_matrix(&spec));
                // the best of a few rounds for every frame, so other programs count less
                let mut took = vec![f64::MAX; 48];
                let mut first = 0.0f64;
                for round in 0..8 {
                    for (i, best) in took.iter_mut().enumerate() {
                        spec.motion = TextMotion::of(&e, Tick::ZERO, i as f64 / 60.0, LENGTH);
                        let t = std::time::Instant::now();
                        let r = raster_layer_cached(&spec, &m, w, h);
                        let ms = t.elapsed().as_secs_f64() * 1e3;
                        *best = best.min(ms);
                        if round == 0 {
                            first = first.max(ms);
                        }
                        drop(r);
                    }
                }
                let most = took.iter().fold(0.0f64, |a, v| a.max(*v));
                let mean = took.iter().sum::<f64>() / took.len() as f64;
                eprintln!("{w}x{h} {name}, {} by {by}: {mean:.2} ms, at most {most:.2}; preparing {first:.1}", MOVE_OPTS[kind as usize]);
            }
            // keyframes on the letters themselves: a new layout every frame
            for id in ["tracking", "size", "weight", "color"] {
                let mut spec = eval_layer(
                    &layer(text, w, h, size, &[&look[..], &[("font", ParamValue::Text("Outfit".into()))]].concat()),
                    Tick::ZERO,
                    (w as u32, h as u32),
                )
                .unwrap();
                let m = xform(&layer_matrix(&spec));
                spec.animated = if id == "color" { Animated::Look } else { Animated::Place };
                let mut took: Vec<f64> = (0..48)
                    .map(|i| {
                        let LayerContent::Text(t) = &mut spec.content else { unreachable!() };
                        match id {
                            "tracking" => t.tracking = i as f32 * 0.7,
                            "size" => t.size = (size * (0.7 + 0.01 * i as f64)) as f32,
                            "weight" => t.weight = 300.0 + 10.0 * i as f32,
                            _ => spec.appearance.fill = Some([i as f32 / 48.0, 1.0, 1.0, 1.0]),
                        }
                        let t = std::time::Instant::now();
                        raster_layer_cached(&spec, &m, w, h);
                        t.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                took.sort_by(f64::total_cmp);
                eprintln!("{w}x{h} {name}, {id} keyframes: {:.2} ms, at most {:.2}", took[24], took[47]);
            }
        }
    }
}
