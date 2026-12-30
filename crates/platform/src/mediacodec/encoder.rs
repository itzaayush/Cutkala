//! The device's encoder behind `filmcraft_export::VideoEncoder`: H.264 when an export asks for
//! hardware encoding (the presets do), and H.265, which has no other encoder.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use filmcraft_export::{BitrateMode, ColorSignal, EncodedPacket, EncoderFrame, ExportError, ExportSettings, FieldOrder, Format, H264Pass, H264Profile, HardwareEncoding, Result, VideoEncoder};
use filmcraft_isobmff::{AvcConfig, HevcConfig, SampleEntry};
use filmcraft_time::FrameRate;
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;

use super::layout::{YUV_P010, YUV420_SEMI_PLANAR};
use super::packets::{InputLayout, ParameterSets, to_sample};
use crate::hvcc::hevc_config;

const PATIENCE: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(4);
const KEY_FRAME: u32 = 1;
const CODEC_CONFIG: u32 = 2;
const END_OF_STREAM: u32 = 4;

#[derive(Clone)]
struct Config {
    width: u32,
    height: u32,
    rate: FrameRate,
    kbps: u32,
    max_kbps: u32,
    cbr: bool,
    key_seconds: f32,
    hevc: bool,
    signal: ColorSignal,
}

fn config(format: Format, w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> std::result::Result<Config, String> {
    let hevc = format == Format::Hevc;
    if s.format.is_mxf() {
        return Err("MXF".into());
    }
    if s.signal.is_hdr() && (!hevc || s.signal.matrix != 9) || !s.signal.is_hdr() && s.signal != ColorSignal::default() {
        return Err("this colour signal".into());
    }
    if !matches!(s.h264_pass, H264Pass::Single) || matches!(s.bitrate_mode, BitrateMode::Vbr2Pass | BitrateMode::Crf | BitrateMode::Cqp) {
        return Err("two passes or constant quality".into());
    }
    if !hevc && (s.h264_intra_only || s.h264_profile == H264Profile::High10) || s.field_order != FieldOrder::Progressive || s.pixel_aspect.is_some_and(|(n, d)| n != d) {
        return Err("intra-only, High 10, interlaced or non-square video".into());
    }
    if w == 0 || h == 0 || !w.is_multiple_of(2) || !h.is_multiple_of(2) || w > 8192 || h > 8192 || rate.num <= 0 || rate.den <= 0 {
        return Err(format!("{w}x{h} pictures at {}/{}", rate.num, rate.den));
    }
    let fps = rate.num as f32 / rate.den as f32;
    let kbps = s.bitrate_kbps.max(100);
    Ok(Config {
        width: w,
        height: h,
        rate,
        kbps,
        max_kbps: s.max_bitrate_kbps.filter(|m| *m >= kbps).unwrap_or(kbps + kbps / 2),
        // an Instagram post has a hard limit: a steady rate keeps its busiest second under it
        cbr: s.bitrate_mode == BitrateMode::Cbr || s.instagram_kind().is_some(),
        key_seconds: s.keyframe_distance.filter(|k| *k > 0).map_or(2.0, |k| k as f32 / fps),
        hevc,
        signal: s.signal,
    })
}

fn format(c: &Config, careful: bool) -> MediaFormat {
    let mut f = MediaFormat::new();
    f.set_str("mime", if c.hevc { "video/hevc" } else { "video/avc" });
    f.set_i32("width", c.width as i32);
    f.set_i32("height", c.height as i32);
    f.set_i32("color-format", if c.signal.is_hdr() { YUV_P010 } else { YUV420_SEMI_PLANAR });
    f.set_i32("bitrate", (c.kbps.min(2_000_000) * 1000) as i32);
    f.set_f32("frame-rate", c.rate.num as f32 / c.rate.den as f32);
    f.set_f32("i-frame-interval", c.key_seconds);
    // BT.709, or BT.2020 with HLG or PQ; video range
    let hdr = c.signal.is_hdr();
    f.set_i32("color-standard", if hdr { 6 } else { 1 });
    f.set_i32("color-transfer", if !hdr { 3 } else if c.signal == ColorSignal::HLG { 7 } else { 6 });
    f.set_i32("color-range", 2);
    if hdr {
        f.set_i32("profile", 2); // Main 10
    }
    if careful {
        return f;
    }
    f.set_i32("bitrate-mode", if c.cbr { 2 } else { 1 });
    f.set_i32("max-bitrate", (c.max_kbps.min(2_000_000) * 1000) as i32);
    f.set_i32("max-bframes", 0);
    f.set_i32("priority", 1); // not in real time: as good as it can
    if !c.hevc {
        f.set_i32("profile", 8); // High
    }
    f
}

/// See `decoder::Codec`.
struct Codec(MediaCodec);

// SAFETY: the NDK binds an AMediaCodec to no thread; it only must not be used by two at once, and
// this one is owned by its encoder, which is `Send` and not `Sync`.
#[allow(unsafe_code)]
unsafe impl Send for Codec {}

struct McEncoder {
    codec: Codec,
    c: Config,
    input: InputLayout,
    sets: ParameterSets,
    planes: [Vec<u8>; 3],
    buffer: Vec<u8>,
    returned: u64,
    /// The H.265 record was made from the parameter sets once, so the file can be opened.
    checked: bool,
}

fn open(c: Config) -> std::result::Result<McEncoder, String> {
    let mime = if c.hevc { "video/hevc" } else { "video/avc" };
    let mut why = String::new();
    // some encoders refuse a setting they do not know instead of leaving it out
    for careful in [false, true] {
        let codec = MediaCodec::from_encoder_type(mime).ok_or_else(|| format!("this device has no {mime} encoder"))?;
        match codec.configure(&format(&c, careful), None, MediaCodecDirection::Encoder).and_then(|()| codec.start()) {
            Ok(()) => {
                let f = codec.input_format();
                let sample = if c.signal.is_hdr() { 2 } else { 1 };
                let input = InputLayout::new(c.width as usize, c.height as usize, sample, f.i32("stride"), f.i32("slice-height"));
                log::info!("hardware encoding: {} at {} kbit/s, {input:?}", codec.name().unwrap_or_default(), c.kbps);
                return Ok(McEncoder { codec: Codec(codec), c, input, sets: ParameterSets::default(), planes: Default::default(), buffer: Vec::new(), returned: 0, checked: false });
            }
            Err(e) => why = e.to_string(),
        }
    }
    Err(format!("the {mime} encoder did not start: {why}"))
}

impl McEncoder {
    fn time_us(&self, index: u64) -> u64 {
        (u128::from(index) * 1_000_000 * self.c.rate.den as u128 / self.c.rate.num as u128) as u64
    }

    fn collect(&mut self, wait: Duration, out: &mut Vec<EncodedPacket>) -> std::result::Result<bool, String> {
        let mut wait = wait;
        loop {
            match self.codec.0.dequeue_output_buffer(wait).map_err(|e| format!("no output: {e}"))? {
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(false),
                DequeuedOutputBufferInfoResult::OutputFormatChanged | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
                DequeuedOutputBufferInfoResult::Buffer(b) => {
                    wait = Duration::ZERO;
                    let (flags, time) = (b.info().flags(), b.info().presentation_time_us());
                    let (from, len) = (b.info().offset().max(0) as usize, b.info().size().max(0) as usize);
                    let data = b.buffer();
                    // the buffer may be the packet itself or the whole room it lies in
                    let packet = data.get(from..from + len).unwrap_or(data);
                    let sample = to_sample(packet, self.c.hevc, &mut self.sets);
                    self.codec.0.release_output_buffer(b, false).map_err(|e| format!("output buffer: {e}"))?;
                    let sample = sample?;
                    if self.c.hevc && !self.checked && self.sets.complete(true) {
                        self.record()?;
                        self.checked = true;
                    }
                    if flags & CODEC_CONFIG == 0 && !sample.is_empty() {
                        // without reordering, packet n is picture n: anything else would shift the times
                        let due = self.time_us(self.returned) as i64;
                        if (time - due).abs() > 1 {
                            return Err(format!("picture {} came back at {time} µs, not {due}", self.returned));
                        }
                        self.returned += 1;
                        out.push(EncodedPacket { data: sample, key: flags & KEY_FRAME != 0, duration: self.c.rate.den as u32, composition_offset: 0 });
                    }
                    if flags & END_OF_STREAM != 0 {
                        return Ok(true);
                    }
                }
            }
        }
    }

    fn record(&self) -> std::result::Result<HevcConfig, String> {
        let bits = if self.c.signal.is_hdr() { 10 } else { 8 };
        hevc_config(&self.sets.vps, &self.sets.sps, &self.sets.pps, (self.c.width, self.c.height), bits)
    }

    fn feed(&mut self, index: u64, flags: u32, out: &mut Vec<EncodedPacket>) -> std::result::Result<(), String> {
        let since = Instant::now();
        loop {
            if let DequeuedInputBufferResult::Buffer(mut b) = self.codec.0.dequeue_input_buffer(Duration::ZERO).map_err(|e| format!("no input: {e}"))? {
                let data: &[u8] = if flags & END_OF_STREAM != 0 { &[] } else { &self.buffer };
                let room = b.buffer_mut();
                if room.len() < data.len() {
                    return Err(format!("the encoder's buffer holds {} bytes, a picture has {}", room.len(), data.len()));
                }
                for (to, from) in room.iter_mut().zip(data) {
                    to.write(*from);
                }
                let time = self.time_us(index);
                return self.codec.0.queue_input_buffer(b, 0, data.len(), time, flags).map_err(|e| format!("input buffer: {e}"));
            }
            if since.elapsed() > PATIENCE {
                return Err("the encoder does not accept input".into());
            }
            self.collect(STEP, out)?;
        }
    }

    fn submit(&mut self, index: u64) -> Result<Vec<EncodedPacket>> {
        let mut out = Vec::new();
        self.feed(index, 0, &mut out).and_then(|()| self.collect(Duration::ZERO, &mut out)).map_err(|e| ExportError::Encode(format!("MediaCodec: {e}")))?;
        filmcraft_export::note_hw_encode_frame();
        Ok(out)
    }
}

impl VideoEncoder for McEncoder {
    fn sample_entry(&self) -> SampleEntry {
        let (w, h) = (self.c.width.min(65_535) as u16, self.c.height.min(65_535) as u16);
        if !self.c.hevc {
            let one = |n: &Vec<u8>| if n.is_empty() { Vec::new() } else { vec![n.clone()] };
            return SampleEntry::avc(AvcConfig::new(one(&self.sets.sps), one(&self.sets.pps), 4), w, h);
        }
        // `collect` stopped the export if the record cannot be made
        let mut entry = SampleEntry::hevc(self.record().unwrap_or_default(), w, h);
        if self.c.signal.is_hdr() {
            self.c.signal.apply_to(&mut entry, false);
        }
        entry
    }

    fn sample_entry_ready(&self) -> bool {
        self.sets.complete(self.c.hevc)
    }

    fn timescale(&self) -> u32 {
        self.c.rate.num as u32
    }

    fn encode(&mut self, f: &EncoderFrame) -> Result<Vec<EncodedPacket>> {
        let (w, h) = (f.width as usize, f.height as usize);
        if (f.width, f.height) != (self.c.width, self.c.height) || f.rgba.len() < w * h * 4 || self.c.signal.is_hdr() {
            return Err(ExportError::Encode("MediaCodec: not the picture this encoder was made for".into()));
        }
        filmcraft_export::timed(filmcraft_export::Stage::Convert, || {
            let [y, u, v] = &mut self.planes;
            filmcraft_export::rgba_to_yuv420_8(f.rgba, w, h, y, u, v);
            self.input.nv12(y, u, v, w, h, &mut self.buffer);
        });
        self.submit(f.index)
    }

    fn accepts_p010(&self) -> bool {
        self.c.signal.is_hdr()
    }

    fn encode_p010(&mut self, picture: &[u16], index: u64) -> Result<Vec<EncodedPacket>> {
        self.input.p010(picture, self.c.width as usize, self.c.height as usize, &mut self.buffer);
        self.submit(index)
    }

    fn flush(&mut self) -> Result<Vec<EncodedPacket>> {
        let mut out = Vec::new();
        let failed = |e: String| ExportError::Encode(format!("MediaCodec: {e}"));
        self.feed(self.returned, END_OF_STREAM, &mut out).map_err(failed)?;
        let since = Instant::now();
        while !self.collect(STEP, &mut out).map_err(failed)? {
            if since.elapsed() > PATIENCE {
                return Err(failed("the encoder did not finish".into()));
            }
        }
        Ok(out)
    }

    fn hardware(&self) -> Option<&'static str> {
        Some("MediaCodec")
    }

    fn id(&self) -> &'static str {
        "mediacodec"
    }
}

pub fn encoder_factory(format: Format, w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> Option<Result<Box<dyn VideoEncoder>>> {
    match format {
        Format::H264 if s.hardware_encoding == HardwareEncoding::Auto => {}
        Format::Hevc => {}
        _ => return None,
    }
    match config(format, w, h, rate, s).and_then(open) {
        Ok(e) => {
            filmcraft_export::note_hw_encode_session();
            Some(Ok(Box::new(e)))
        }
        Err(why) => {
            log::info!("hardware encoding declined: {why}");
            filmcraft_export::note_hw_encode_declined_by("MediaCodec", &why);
            None
        }
    }
}

fn probe(signal: ColorSignal) -> bool {
    let c = Config { width: 1280, height: 720, rate: FrameRate { num: 30, den: 1 }, kbps: 4000, max_kbps: 6000, cbr: false, key_seconds: 2.0, hevc: true, signal };
    open(c).inspect_err(|why| log::info!("H.265 export: {why}")).is_ok()
}

/// The answer to a probe. A "no" may only mean that the chip is busy, so it is asked again later.
fn remembered(answer: &Mutex<Option<(bool, Instant)>>, ask: impl FnOnce() -> bool) -> bool {
    let mut answer = answer.lock().unwrap_or_else(PoisonError::into_inner);
    match *answer {
        Some((yes, at)) if yes || at.elapsed() < Duration::from_secs(30) => yes,
        _ => answer.insert((ask(), Instant::now())).0,
    }
}

/// Whether the device encodes H.265.
pub fn hevc_available() -> bool {
    static ANSWER: Mutex<Option<(bool, Instant)>> = Mutex::new(None);
    remembered(&ANSWER, || probe(ColorSignal::default()))
}

/// Whether it encodes 10-bit H.265, which an HDR export needs.
pub fn hevc_hdr_available() -> bool {
    static ANSWER: Mutex<Option<(bool, Instant)>> = Mutex::new(None);
    hevc_available() && remembered(&ANSWER, || probe(ColorSignal::HLG))
}
