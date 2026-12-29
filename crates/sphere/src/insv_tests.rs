//! Real calibrations of an X4 (craft-insv's test), an X5 (KIWI's recordings), an X6
//! (VR180-Silver-Bullet's test) and a ONE R (insvtools' sample), and made-up movement.

use super::*;

const X4: &str = "2_1.948170_4623.310_4622.280_4005.910_3011.090_0.360_0.315_90.224_0.000000_0.000000_0.000000_0.39570114_1.25954950_-3.94179916_-0.00181744_0.00048328_16000_6000_71_1.948170_4615.100_4615.490_12009.110_2982.290_-0.492_0.369_89.702_0.000327_-0.000021_-0.031486_0.38433224_1.30846024_-4.00595903_0.00127593_0.00029782_16000_6000_71_197632";
const X6: &str = "2_2.455430_7216.620_7216.620_3855.460_3884.530_0.276_-0.042_89.578_0.000000_0.000000_0.000000_1.32059765_-1.38414502_4.43894196_5.25202703_0.00000000_-0.00032840_0.00113587_0.00412989_0.00653467_-0.00106616_-0.00235222_0.02084749_-0.01150168_15488_7744_193_2.455430_7227.070_7227.070_11569.100_3877.970_-0.132_0.081_89.544_-0.000064_-0.000049_-0.032576_1.31835759_-1.57224715_5.29361629_3.47188210_0.00000000_0.00016541_-0.00072159_-0.00095306_0.01344961_-0.00061933_-0.00056505_0.01970853_-0.02243911_15488_7744_193_394240";
/// One X5 in all four ways, the oldest first.
const X5: [&str; 4] = [
    "2_2644.470_2681.980_2700.630_0.942_-0.140_91.149_2647.501_8073.620_2690.060_-0.892_-0.336_90.456_10752_5376_1137",
    "2_2656.835_2681.980_2700.630_0.942_-0.140_91.149_0.000000_0.000000_0.000000_1.00000000_-0.18555011_0.26734865_-0.08692606_10752_5376_113_2659.998_8073.620_2690.060_-0.892_-0.336_90.456_-0.001758_-0.000034_-0.031871_1.00000000_-0.18857732_0.27083281_-0.08801051_10752_5376_113_132096",
    "2_2.000000_4262.710_4263.210_2681.980_2700.630_0.942_-0.140_91.149_0.000000_0.000000_0.000000_0.19051526_2.02477098_-3.03754067_0.00011347_-0.00034053_10752_5376_113_2.000000_4267.210_4266.790_8073.620_2690.060_-0.892_-0.336_90.456_-0.001758_-0.000034_-0.031871_0.18571880_2.08443260_-3.17575455_0.00119531_-0.00123605_10752_5376_113_197632",
    "2_2.000000_4256.030_4256.480_2680.580_2695.680_0.789_-0.039_91.104_0.000000_0.000000_0.000000_0.27667782_0.93610090_1.98402929_-7.66017342_0.00000000_-0.00088564_-0.00114712_0.00960985_-0.00511929_-0.00433745_0.00247884_0.00098277_0.01979555_10752_5376_113_2.000000_4260.170_4260.030_8068.780_2686.450_-1.091_-0.074_90.493_0.000249_-0.000092_-0.031642_0.28175882_0.88403279_2.32710218_-8.39218140_0.00000000_-0.00314569_-0.00029303_0.00172274_-0.00153315_0.00034250_0.00094828_0.01856879_0.01722989_10752_5376_113_394240",
];
const ONE_R: &str = "2_1480.69_1517.57_1520.13_-0.186949_0.0336344_-179.227_1479.61_4553.12_1526.43_0.82149_0.0305849_0.894074_6080_3040_3105";
const X5_WINDOW: Option<[[f64; 2]; 3]> = Some([[5376.0; 2], [5312.0; 2], [0.0; 2]]);

/// How far our model is from the calibration, in pixels of a picture `side` wide: the most, up to 97°.
fn off(text: &str, side: f64) -> [f64; 2] {
    let glass = calibration(text).unwrap();
    let rig = fit(&glass, None).unwrap();
    std::array::from_fn(|i| {
        let (g, lens) = (&glass[i], &rig.lenses[i]);
        let mut most = 0.0_f64;
        for n in 0..97 * 36 {
            let (theta, around) = (f64::from(n / 36 + 1).to_radians(), f64::from(n % 36) * PI / 18.0);
            let [x, y] = g.curve.at(theta, [around.cos(), around.sin()]);
            let want = [(g.center[0] + x) / g.frame[0], (g.center[1] + y) / g.frame[1]];
            let r = lens.radius(theta);
            let at = lens.place(r * around.cos(), r * around.sin());
            most = most.max((at[0] - want[0]).hypot(at[1] - want[1]) * side);
        }
        most
    })
}

#[test]
fn our_lens_model_fits_every_kind_of_calibration() {
    for (name, text, most) in [("X4", X4, 0.5), ("X5 V1", X5[0], 3.0), ("X5 V2", X5[1], 3.0), ("X5 V3", X5[2], 0.5), ("X5 V6", X5[3], 8.0), ("X6", X6, 8.0)] {
        let off = off(text, 6000.0);
        println!("{name}: {off:.2?} px of 6000");
        assert!(off.iter().all(|o| *o < most), "{name}: {off:?}");
    }
}

#[test]
fn lenses_stand_back_to_back_and_see_past_the_middle() {
    for (text, window) in [(X4, None), (X6, None), (X5[1], X5_WINDOW), (X5[2], X5_WINDOW), (X5[3], X5_WINDOW)] {
        let rig = fit(&calibration(text).unwrap(), window).unwrap();
        for (lens, y) in rig.lenses.iter().zip([-1.0, 1.0]) {
            let turn = lens.from_body.inverse();
            assert!((turn.rotate(Vec3::Z).y - y).abs() < 1e-3, "looks along the body");
            assert!((turn.rotate(Vec3::Y) - Vec3::Z * -1.0).length() < 0.04, "upright");
            assert!(lens.max_theta > 93f64.to_radians(), "{}", lens.max_theta.to_degrees());
        }
    }
}

/// The four ways to write one lens agree, each as well as it can: the older ones are off by some pixels.
#[test]
fn the_calibrations_of_one_camera_agree() {
    let rigs = X5.map(|t| fit(&calibration(t).unwrap(), X5_WINDOW).unwrap());
    let off = |a: &Rig| {
        let mut worst = 0.0_f64;
        for n in 0..4000 {
            let y = 1.0 - (f64::from(n) + 0.5) / 2000.0;
            let a2 = f64::from(n) * 2.399_963;
            let d = Vec3::new((1.0 - y * y).sqrt() * a2.cos(), y, (1.0 - y * y).sqrt() * a2.sin());
            let i = usize::from(y > 0.0);
            let (p, q) = (a.lenses[i].project(d).unwrap().0, rigs[2].lenses[i].project(d).unwrap().0);
            worst = worst.max((p[0] - q[0]).hypot(p[1] - q[1]) * 1920.0);
        }
        worst
    };
    let found = [off(&rigs[0]), off(&rigs[1]), off(&rigs[3])];
    println!("V1, V2 and V6 against V3: {found:.2?} px of 1920");
    assert!(found[0] < 8.0 && found[1] < 4.0 && found[2] < 3.0, "{found:?}");
}

#[test]
fn an_old_camera_and_nonsense() {
    // both pictures in one, 2880 of the sensor's 3040 lines
    let window = Some([[3040.0; 2], [2880.0; 2], [0.0; 2]]);
    assert!(calibration(ONE_R).is_some_and(|c| c[0].center[0] < 1600.0 && c[1].center[0] < 1600.0));
    assert!(fit(&calibration(ONE_R).unwrap(), window).is_some());
    for text in ["", "2", "2_x", "1_5.0_6.0", "2_nan_1", &X4[..200], "2_0_0_0_0_0_0_0_0_0_0_0_0_0_0_0", &X4.replace("4623.310", "-1")] {
        assert!(calibration(text).and_then(|c| fit(&c, None)).is_none(), "{text}");
    }
}

#[test]
fn names_of_files_that_belong_together() {
    assert_eq!(partner("VID_20260903_220854_00_133.insv"), Some(("VID_20260903_220854_10_133.insv".into(), true)));
    assert_eq!(partner("VID_20260903_220854_10_133.INSV"), Some(("VID_20260903_220854_00_133.INSV".into(), false)));
    assert_eq!(partner("holiday.insv"), None);
    assert_eq!(light_copies("VID_20260903_220854_00_133.insv")[..2], ["LRV_20260903_220854_01_133.lrv", "LRV_20260903_220854_11_133.lrv"]);
    assert_eq!(originals("LRV_20260903_220854_11_133.LRV")[..2], ["VID_20260903_220854_00_133.INSV", "VID_20260903_220854_10_133.INSV"]);
    assert_eq!(light_copies("beach.insv"), ["beach.lrv"]);
    assert!(light_copies("beach.mp4").is_empty());
}

/// A camera carried in all directions, with a gyro that is never quite at rest and an accelerometer
/// that shakes: up stays up.
#[test]
fn readings_become_an_attitude() {
    let truth =
        |t: f64| Quat::about(Vec3::Z, 0.6 * (t * 0.5).sin()) * Quat::about(Vec3::X, 0.4 + 0.3 * (t * 1.3).sin()) * Quat::about(Vec3::Y, 0.5 * (t * 0.8).sin());
    let wrong = Vec3::new(0.01, -0.012, 0.0);
    let readings: Vec<Reading> = (0..60_000)
        .map(|i| {
            let t = f64::from(i) * 0.001;
            let shake = Vec3::new((t * 90.0).sin(), (t * 70.0).cos(), (t * 110.0).sin()) * 0.15;
            let spin = (truth(t).inverse() * truth(t + 0.001)).turn() * 1000.0 + wrong;
            Reading { seconds: t, up: (truth(t).inverse().rotate(Vec3::Z) + shake) * 9.81, spin }
        })
        .collect();
    let found = Attitude::new(fuse(&readings));
    let (mut worst, mut turned) = (0.0_f64, 0.0_f64);
    for i in 0..590 {
        let t = f64::from(i) * 0.1;
        worst = worst.max((found.at(t).inverse().rotate(Vec3::Z) - truth(t).inverse().rotate(Vec3::Z)).length().to_degrees());
        // over a second it turns as the camera did
        let step = |a: Quat, b: Quat| a.inverse() * b;
        turned = turned.max(step(found.at(t), found.at(t + 0.3)).angle_to(step(truth(t), truth(t + 0.3))).to_degrees());
    }
    println!("up is off by at most {worst:.2} degrees, a turn in 0.3 s by {turned:.2}");
    assert!(worst < 1.5 && turned < 0.6, "{worst} {turned}");
}
