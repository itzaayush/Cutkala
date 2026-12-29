//! HDR files as they leave the app: the compositor on the graphics chip, its 10-bit stage and NVENC. A
//! chart in HLG or PQ has to come back out of the finished file with its codes, SDR clips and titles have to
//! sit at 203 cd/m² white (ITU-R BT.2408) with the look they have on an SDR timeline, and the HDR10 light
//! level has to be the one of the pictures. Skips (SKIPPED) without a 10-bit HEVC encoder.
#![cfg(any(target_os = "windows", all(target_os = "linux", target_pointer_width = "64")))]

use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_color::{ColorInfo, ColorPipeline, ColorSpace, InputTransform, Matrix, OutputTransform, Primaries, Range, Transfer, WorkingSpace};
use filmcraft_export::instagram::check_file;
use filmcraft_export::{
    ExportSettings, Format, FrameRenderer, GpuRendering, HdrSignal, InstagramKind, Progress, export, gpu_render_stats, register_frame_renderer,
};
use filmcraft_frame::{AudioBuffer, Chroma, PixelData, VideoFrame};
use filmcraft_geom::Vec2;
use filmcraft_media::generators::GeneratorSource;
use filmcraft_media::{FrameRequest, Generator, MediaInfo, MediaSource};
use filmcraft_platform::nvenc::hevc_hdr_available;
use filmcraft_project::{ClipId, ItemId, ItemKind, Label, MediaClip, MediaRef, ParamValue, Project, SequenceSettings, TrackKind};
use filmcraft_render::{RenderOptions, SourceMap, SourceProvider, render_sequence};
use filmcraft_time::{FrameRate, Tick, TimeRange};

static SERIAL: Mutex<()> = Mutex::new(());

/// Eight patches across and four down.
const PATCH: usize = 80;
const W: usize = 8 * PATCH;
const H: usize = 4 * PATCH;
const RATE: FrameRate = FrameRate::FPS_30;
const FRAMES: i64 = 92;

struct Gpu(filmcraft_gpu::ExportRenderer);

impl FrameRenderer for Gpu {
    fn render(&mut self, p: &Project, seq: ItemId, t: Tick, opts: RenderOptions, sources: &dyn SourceProvider) -> Option<filmcraft_render::Image> {
        self.0.render(p, seq, t, opts, sources)
    }

    fn caps(&self) -> filmcraft_render::plan::DeviceCaps {
        self.0.caps()
    }

    fn render_p010(
        &mut self,
        p: &Project,
        seq: ItemId,
        t: Tick,
        opts: RenderOptions,
        sources: &dyn SourceProvider,
        encode: &filmcraft_export::GpuEncodeParams,
    ) -> Option<(usize, usize, Vec<u16>)> {
        self.0.render_p010(p, seq, t, opts, sources, encode)
    }
}

/// One still picture for as long as it is asked.
struct Chart(MediaInfo, Arc<VideoFrame>);

impl MediaSource for Chart {
    fn info(&self) -> &MediaInfo {
        &self.0
    }

    fn video_frame(&self, _: FrameRequest) -> filmcraft_media::Result<Arc<VideoFrame>> {
        Ok(self.1.clone())
    }

    fn audio(&self, _: i64, _: usize, _: u32) -> filmcraft_media::Result<AudioBuffer> {
        Err(filmcraft_media::MediaError::NoStream("audio"))
    }
}

/// Greys over the whole range, then colours up to the edges of BT.2020 (encoded R'G'B').
fn patches() -> Vec<[f32; 3]> {
    let greys = (0..16).map(|i| [i as f32 / 15.0; 3]);
    let (dark, bright) = ([[0.4, 0.1, 0.1], [0.1, 0.4, 0.1], [0.1, 0.1, 0.4]], [[0.8, 0.0, 0.0], [0.0, 0.8, 0.0], [0.0, 0.0, 0.8]]);
    let mixed = [[0.8, 0.55, 0.45], [0.55, 0.75, 0.9], [0.9, 0.9, 0.2], [0.2, 0.9, 0.9], [0.9, 0.2, 0.9], [0.35, 0.5, 0.3], [0.75, 0.7, 0.6]];
    let last = [[0.58, 0.5, 0.42], [1.0, 0.9, 0.8], [0.3, 0.2, 0.15]];
    greys.chain(dark).chain(bright).chain(mixed).chain(last).collect()
}

/// (Y, Cb, Cr) of an encoded colour, 10-bit limited range.
fn code(rgb: [f32; 3]) -> [f32; 3] {
    let y = 0.2627 * rgb[0] + 0.6780 * rgb[1] + 0.0593 * rgb[2];
    [64.0 + 876.0 * y, 512.0 + 896.0 * (rgb[2] - y) / 1.8814, 512.0 + 896.0 * (rgb[0] - y) / 1.4746]
}

fn chart(transfer: Transfer) -> Chart {
    let patches = patches();
    let at = |x: usize, y: usize| patches[y / PATCH * 8 + x / PATCH];
    let plane = |step: usize, k: usize| -> Arc<Vec<u16>> {
        Arc::new((0..H / step).flat_map(|y| (0..W / step).map(move |x| (x * step, y * step))).map(|(x, y)| code(at(x, y))[k].round() as u16).collect())
    };
    let color = ColorInfo { matrix: Matrix::Bt2020Ncl, transfer, primaries: Primaries::Bt2020, range: Range::Limited };
    let frame = VideoFrame {
        width: W as u32,
        height: H as u32,
        data: PixelData::Yuv16 { planes: [plane(1, 0), plane(2, 1), plane(2, 2)], bits: 10, chroma: Chroma::C420, alpha: None },
        color,
        par: (1, 1),
        pts: Tick::ZERO,
    };
    let mut info = GeneratorSource::new(Generator::BlackVideo, W as u32, H as u32, RATE, RATE.tick_of(FRAMES)).info().clone();
    info.audio_streams.clear();
    info.video.as_mut().unwrap().color = color;
    Chart(info, Arc::new(frame))
}

struct Timeline {
    p: Project,
    seq: ItemId,
    sources: SourceMap,
}

impl Timeline {
    fn new(tracks: usize) -> Self {
        let mut p = Project::new("hdr");
        let seq = p.new_sequence("s", SequenceSettings { width: W as u32, height: H as u32, frame_rate: RATE, ..Default::default() }, tracks, 0, None);
        Self { p, seq, sources: SourceMap::default() }
    }

    fn put(&mut self, track: usize, item: ItemId) -> ClipId {
        let clip = self.p.make_track_item(item, TrackKind::Video, Tick::ZERO, TimeRange::new(Tick::ZERO, RATE.tick_of(FRAMES)), RATE).unwrap();
        let id = clip.id;
        self.p.sequence_mut(self.seq).unwrap().video_tracks[track].items.push(clip);
        id
    }

    fn media(&mut self, track: usize, source: impl MediaSource + 'static) -> ClipId {
        let clip = MediaClip {
            media: MediaRef::Generator(Generator::BlackVideo),
            info: source.info().clone(),
            interpret: Default::default(),
            mark_in: None,
            mark_out: None,
            markers: vec![],
            offline: false,
            proxy: None,
            proxy_made_from: None,
            identity: None,
            last_read: None,
        };
        let item = self.p.add_item("clip", Label::Iris, ItemKind::Media(Box::new(clip)), None);
        self.sources.0.insert(item, Arc::new(source));
        self.put(track, item)
    }

    fn effect(&mut self, clip: ClipId, effect: &str, param: &str, value: ParamValue) {
        let mut e = filmcraft_project::find_effect(effect).unwrap().instance();
        e.params.get_mut(param).unwrap().value = value;
        self.p.sequence_mut(self.seq).unwrap().find_item_mut(clip).unwrap().1.effects.push(e);
    }

    fn export(&self, name: &str, hdr: HdrSignal, more: impl FnOnce(&mut ExportSettings)) -> (String, VideoFrame) {
        let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).to_string_lossy().into_owned();
        let mut s = ExportSettings {
            path: path.clone(),
            include_audio: false,
            bitrate_kbps: 15_000,
            max_bitrate_kbps: Some(20_000),
            gpu_rendering: GpuRendering::Auto,
            ..Default::default()
        };
        s.choose_hdr(Some(hdr));
        more(&mut s);
        let (before, gpu) = (gpu_render_stats(), s.gpu_rendering == GpuRendering::Auto);
        export(&Arc::new(self.p.clone()), self.seq, &s, &self.sources, &Progress::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let after = gpu_render_stats();
        if gpu {
            assert_eq!((after.frames - before.frames, after.fallbacks - before.fallbacks), (FRAMES as u64, 0), "{name}: rendered on the GPU");
        }
        let src = filmcraft_codecs::open_bytes(&path, std::fs::read(&path).unwrap().into()).unwrap();
        let frame = src.video_frame(FrameRequest::full(RATE.tick_of(40))).unwrap();
        (path, VideoFrame::clone(&frame))
    }
}

/// The mean code in the middle of patch `i`.
fn read(f: &VideoFrame, i: usize) -> [f32; 3] {
    let PixelData::Yuv16 { planes, bits: 10, .. } = &f.data else { panic!("10-bit planes expected, got {}", f.format_label()) };
    let (x0, y0) = (i % 8 * PATCH, i / 8 * PATCH);
    std::array::from_fn(|k| {
        let step = if k == 0 { 1 } else { 2 };
        let span = |from: usize| (from + PATCH / 4) / step..(from + PATCH * 3 / 4) / step;
        let codes: Vec<f32> = span(y0).flat_map(|y| span(x0).map(move |x| (x, y))).map(|(x, y)| f32::from(planes[k][y * (W / step) + x])).collect();
        codes.iter().sum::<f32>() / codes.len() as f32
    })
}

fn ready() -> bool {
    filmcraft_platform::register();
    let ready = hevc_hdr_available() && filmcraft_gpu::ExportRenderer::new().is_some();
    if ready {
        register_frame_renderer(|| Some(Box::new(Gpu(filmcraft_gpu::ExportRenderer::new()?))));
    } else {
        eprintln!("SKIPPED: no NVENC HEVC Main 10 or no graphics chip here");
    }
    ready
}

fn pipeline(working: WorkingSpace) -> ColorPipeline {
    ColorPipeline { working, ..ColorPipeline::REC709 }
}

#[test]
fn a_chart_keeps_its_codes_through_the_finished_file() {
    let _one = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    if !ready() {
        return;
    }
    for (from, to) in [(Transfer::Hlg, HdrSignal::Hlg), (Transfer::Pq, HdrSignal::Pq), (Transfer::Hlg, HdrSignal::Pq)] {
        let mut t = Timeline::new(1);
        t.media(0, chart(from));
        for gpu in [GpuRendering::Auto, GpuRendering::Off] {
            let name = format!("chart-{from:?}-{}-{gpu:?}.mp4", to.id());
            let (path, frame) = t.export(&name, to, |s| s.gpu_rendering = gpu);
            let transfer = if to == HdrSignal::Hlg { Transfer::Hlg } else { Transfer::Pq };
            assert_eq!(frame.color, ColorInfo { matrix: Matrix::Bt2020Ncl, transfer, primaries: Primaries::Bt2020, range: Range::Limited }, "{name}");
            // what the formulas of BT.2100 give for each patch
            let space = |t| if t == Transfer::Hlg { ColorSpace::Rec2100Hlg } else { ColorSpace::Rec2100Pq };
            let working = pipeline(if to == HdrSignal::Hlg { WorkingSpace::Rec2100Hlg } else { WorkingSpace::Rec2100Pq });
            let (input, output) = (InputTransform::new(space(from), Range::Full, &working, None), OutputTransform::new(&working, space(transfer)));
            let (mut worst, mut patch) = (0.0f32, 0);
            for (i, rgb) in patches().into_iter().enumerate() {
                let want = code(if from == transfer { rgb } else { output.encode(input.convert(rgb)) });
                let got = read(&frame, i);
                for k in 0..3 {
                    if (got[k] - want[k]).abs() > worst {
                        (worst, patch) = ((got[k] - want[k]).abs(), i);
                    }
                }
            }
            println!("{name}: worst difference {worst:.2} of 1023 codes (patch {patch})");
            assert!(worst <= 3.0, "{name}: patch {patch} is off by {worst} codes");
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn sdr_clips_and_titles_sit_at_reference_white_with_their_own_look() {
    let _one = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    if !ready() {
        return;
    }
    let matte = |color| GeneratorSource::new(Generator::ColorMatte { color }, W as u32, H as u32, RATE, RATE.tick_of(FRAMES));
    let title = |t: &mut Timeline, colour: [f32; 4]| {
        let mut shape =
            filmcraft_project::graphic::new_shape_layer(0, Vec2::new(W as f64 / 2.0, H as f64 / 2.0), Vec2::new(W as f64 * 2.0, H as f64 * 2.0), vec![]);
        shape.params.get_mut("fill_color").unwrap().value = ParamValue::Color(colour);
        let item = t.p.add_item("Title", Label::Rose, ItemKind::Graphic { width: W as u32, height: H as u32, rate: RATE }, None);
        let clip = t.put(1, item);
        t.p.sequence_mut(t.seq).unwrap().find_item_mut(clip).unwrap().1.effects.push(shape);
    };
    let white = OutputTransform::new(&pipeline(WorkingSpace::Rec2100Hlg), ColorSpace::Rec2100Hlg).encode([1.0; 3]);
    assert!((white[0] - 0.75).abs() < 0.001, "203 cd/m² is 75 % HLG: {white:?}");
    let red = [0.8f32, 0.1, 0.1, 1.0];
    for (what, colour, is_title, lut) in [
        ("white clip", [1.0; 4], false, false),
        ("white title", [1.0; 4], true, false),
        ("red clip", red, false, false),
        ("red title", red, true, false),
        ("graded clip", red, false, true),
    ] {
        let mut t = Timeline::new(2);
        let clip = t.media(0, matte(if is_title { [0.0, 0.0, 0.0, 1.0] } else { colour }));
        if is_title {
            title(&mut t, colour);
        }
        if lut {
            t.effect(clip, "lumetri", "input_lut", ParamValue::Text("builtin:slog3-sgamut3cine-to-rec709".into()));
        }
        // the look on an SDR timeline, in linear light, taken to BT.2020 at 203 cd/m² white
        let sdr = render_sequence(&t.p, t.seq, Tick::ZERO, RenderOptions::default(), &t.sources).get(W / 2, H / 2);
        let m = filmcraft_color::spaces::to_f32(&filmcraft_color::spaces::gamut_matrix(filmcraft_color::Gamut::Bt709, filmcraft_color::Gamut::Bt2020));
        let light = filmcraft_color::spaces::apply3(&m, [sdr[0], sdr[1], sdr[2]]);
        for to in HdrSignal::ALL {
            let space =
                if to == HdrSignal::Hlg { (WorkingSpace::Rec2100Hlg, ColorSpace::Rec2100Hlg) } else { (WorkingSpace::Rec2100Pq, ColorSpace::Rec2100Pq) };
            let want = code(OutputTransform::new(&pipeline(space.0), space.1).encode(light));
            let (path, frame) = t.export(&format!("sdr-{}-{}.mp4", what.replace(' ', "-"), to.id()), to, |_| {});
            let got = read(&frame, 12);
            println!("{what} in {}: {got:.1?}, expected {want:.1?}", to.id());
            assert!((0..3).all(|k| (got[k] - want[k]).abs() <= 3.0), "{what} in {}: {got:?}, expected {want:?}", to.id());
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn hdr10_files_say_how_bright_they_are_and_instagram_posts_pass_their_check() {
    let _one = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    if !ready() {
        return;
    }
    let mut t = Timeline::new(1);
    t.media(0, chart(Transfer::Pq));
    let (path, _) = t.export("light.mp4", HdrSignal::Pq, |_| {});
    // the brightest channel of each patch, all patches the same size
    let light: Vec<f32> = patches().iter().map(|p| filmcraft_color::pq_eotf(p[0].max(p[1]).max(p[2])) * 10_000.0).collect();
    let (brightest, average) = (light.iter().copied().fold(0.0, f32::max), light.iter().sum::<f32>() / light.len() as f32);
    let src = filmcraft_codecs::open_bytes(&path, std::fs::read(&path).unwrap().into()).unwrap();
    let hdr = src.info().video.as_ref().unwrap().hdr.unwrap();
    println!("{hdr:?}, the chart has {brightest} and {average}");
    assert_eq!((hdr.max_cll, hdr.mastering_max_nits.map(f32::round)), (Some(brightest), Some(10_000.0)));
    assert!((hdr.max_fall.unwrap() - average).abs() < average * 0.02, "{hdr:?} {average}");
    if let Some(ffprobe) = filmcraft_testkit::ffprobe_or_skip("HDR10 light level") {
        let args =
            ["-v", "error", "-select_streams", "v:0", "-skip_frame", "nokey", "-show_frames", "-show_entries", "frame=side_data_list", "-of", "default=nw=1"];
        let out = std::process::Command::new(ffprobe).args(args).arg(&path).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && !text.contains("max_content=0"), "{text}");
        let said: Vec<&str> = text.lines().filter(|l| l.starts_with("max_content=")).collect();
        assert!(said.len() >= 2 && said.iter().all(|l| *l == "max_content=10000"), "in every keyframe: {said:?}");
        assert!(text.contains("max_luminance=99999999/10000"), "{text}");
    }
    std::fs::remove_file(path).unwrap();

    let mut t = Timeline::new(1);
    let clip = t.media(0, chart(Transfer::Hlg));
    t.effect(clip, "lumetri", "exposure", ParamValue::Float(0.2));
    for (preset, kind) in [("Instagram Reel HDR", InstagramKind::Reel), ("Instagram Story HDR", InstagramKind::Story)] {
        let settings = filmcraft_export::presets::find_builtin(preset).unwrap().settings;
        for hdr in HdrSignal::ALL {
            let (path, frame) = t.export(&format!("{}-{}.mp4", kind.id(), hdr.id()), hdr, |s| {
                *s = ExportSettings { path: s.path.clone(), hdr: Some(hdr), include_audio: false, ..settings.clone() };
            });
            assert_eq!((frame.width, frame.height, s_format(&settings)), (1080, 1920, Format::Hevc));
            let check = check_file(std::path::Path::new(&path), kind).unwrap();
            assert!(check.passed, "{preset} {hdr:?}: {check:#?}");
            println!("{preset}: {:?}", check.items.iter().find(|i| i.id == "colour"));
            std::fs::remove_file(path).unwrap();
        }
    }
}

fn s_format(s: &ExportSettings) -> Format {
    s.format
}
