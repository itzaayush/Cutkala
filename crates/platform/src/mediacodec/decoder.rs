//! The decoder itself, over the `ndk` crate's safe bindings.

use std::time::{Duration, Instant};

use filmcraft_codecs::hw::{NalCodec, NalStreamInfo, StreamInfo};
use filmcraft_codecs::{CodecError, DecodedFrame, Result, VideoDecoder};
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;

use super::layout::{Facts, Layout, YUV_P010, YUV420_SEMI_PLANAR, image_planes};
use crate::annexb;

/// How long a sample may wait for a free input buffer, and a drain for its next picture.
const PATIENCE: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(4);
const END_OF_STREAM: u32 = 4;
/// Added to every time stamp: some codecs mishandle negative ones.
const TIME_BIAS: i64 = 1 << 32;

/// The stream of a sample entry this decoder could take.
pub fn stream_info(entry: &filmcraft_isobmff::SampleEntry) -> Option<NalStreamInfo> {
    NalStreamInfo::from_entry(entry)?.ok()
}

fn check(info: &NalStreamInfo) -> std::result::Result<(), String> {
    if info.interlaced {
        return Err("field-coded H.264".into());
    }
    if info.chroma_format_idc != 1 {
        return Err(format!("chroma_format_idc {}", info.chroma_format_idc));
    }
    match (info.codec, info.bit_depth_luma, info.bit_depth_chroma) {
        (_, 8, 8) | (NalCodec::Hevc, 10, 10) => Ok(()),
        (_, l, c) => Err(format!("{l}-bit luma / {c}-bit chroma")),
    }
}

fn format(info: &NalStreamInfo, mime: &str, fast: bool) -> MediaFormat {
    let (w, h) = info.coded;
    let mut f = MediaFormat::new();
    f.set_str("mime", mime);
    f.set_i32("width", w as i32);
    f.set_i32("height", h as i32);
    f.set_i32("color-format", if info.bit_depth_luma == 10 { YUV_P010 } else { YUV420_SEMI_PLANAR });
    // a key frame at an action camera's bitrate is larger than many codecs' default
    f.set_i32("max-input-size", (w.saturating_mul(h) / 2).clamp(1 << 20, 32 << 20) as i32);
    if fast {
        // faster than the clip's own rate: scrubbing and export wait for it. Not as a real-time
        // stream: that books the chip for this one, and the next decoder or the encoder gets none.
        f.set_i32("priority", 1);
        let pixels = u64::from(w) * u64::from(h);
        f.set_i32("operating-rate", if pixels > 9_500_000 { 60 } else if pixels > 4_000_000 { 120 } else { 240 });
    }
    f
}

fn open(info: &NalStreamInfo) -> std::result::Result<Codec, String> {
    let mime = if info.codec == NalCodec::H264 { "video/avc" } else { "video/hevc" };
    let mut why = String::new();
    for fast in [true, false] {
        let codec = MediaCodec::from_decoder_type(mime).ok_or_else(|| format!("this device has no {mime} decoder"))?;
        match codec.configure(&format(info, mime, fast), None, MediaCodecDirection::Decoder).and_then(|()| codec.start()) {
            Ok(()) => return Ok(Codec(codec)),
            Err(e) => why = e.to_string(),
        }
    }
    Err(format!("the {mime} decoder did not start: {why}"))
}

/// A codec that may move to another thread.
struct Codec(MediaCodec);

// SAFETY: the NDK binds an AMediaCodec to no thread; it only must not be used by two at once, and
// this one is owned by its decoder, which is `Send` and not `Sync`.
#[allow(unsafe_code)]
unsafe impl Send for Codec {}

impl std::ops::Deref for Codec {
    type Target = MediaCodec;
    fn deref(&self) -> &MediaCodec {
        &self.0
    }
}

pub struct McDecoder {
    info: NalStreamInfo,
    hybrid_view: StreamInfo,
    /// `None` only after a failure: made again at the next run.
    codec: Option<Codec>,
    layout: Option<Layout>,
    need_headers: bool,
    first: bool,
    /// The run started at a CRA / BLA picture, whose RASL pictures cannot be decoded.
    skip_rasl: bool,
    /// The codec saw the end of the stream and takes nothing more until it is flushed.
    drained: bool,
}

impl McDecoder {
    pub fn new(info: NalStreamInfo) -> std::result::Result<Self, String> {
        check(&info)?;
        let codec = open(&info)?;
        log::info!("hardware decoding: {} ({}x{}, {}-bit)", codec.name().unwrap_or_default(), info.crop.2, info.crop.3, info.bit_depth_luma);
        Ok(Self {
            hybrid_view: info.clone().into(),
            info,
            codec: Some(codec),
            layout: None,
            need_headers: true,
            first: true,
            skip_rasl: false,
            drained: false,
        })
    }

    /// Take the pictures that are ready, waiting up to `wait` for the first. True at the end of the stream.
    fn collect(&mut self, wait: Duration, out: &mut Vec<DecodedFrame>) -> std::result::Result<bool, String> {
        let Some(codec) = self.codec.as_ref() else { return Err("no decoder".into()) };
        let mut wait = wait;
        loop {
            match codec.dequeue_output_buffer(wait).map_err(|e| format!("no output: {e}"))? {
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(false),
                DequeuedOutputBufferInfoResult::OutputFormatChanged => self.layout = None,
                DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
                DequeuedOutputBufferInfoResult::Buffer(buffer) => {
                    wait = Duration::ZERO;
                    let end = buffer.info().flags() & END_OF_STREAM != 0;
                    let picture = if buffer.info().size() > 0 {
                        let layout = match self.layout {
                            Some(l) => l,
                            None => {
                                let l = Layout::new(&facts(&codec.output_format()), self.info.crop, self.info.bit_depth_luma)?;
                                log::debug!("decoder output: {l:?}");
                                *self.layout.insert(l)
                            }
                        };
                        let pts = buffer.info().presentation_time_us() - TIME_BIAS;
                        // the buffer goes back to the codec whether or not the picture could be read
                        Some(layout.frame(buffer.buffer(), self.info.color, self.info.par).map(|frame| DecodedFrame { pts, frame, draft: false }))
                    } else {
                        None
                    };
                    codec.release_output_buffer(buffer, false).map_err(|e| format!("output buffer: {e}"))?;
                    if let Some(p) = picture {
                        out.push(p?);
                    }
                    if end {
                        return Ok(true);
                    }
                }
            }
        }
    }

    /// Offer `data`, taking pictures while no input buffer is free.
    fn feed(&mut self, data: &[u8], time: i64, flags: u32, out: &mut Vec<DecodedFrame>) -> std::result::Result<(), String> {
        let since = Instant::now();
        loop {
            {
                let Some(codec) = self.codec.as_ref() else { return Err("no decoder".into()) };
                if let DequeuedInputBufferResult::Buffer(mut buffer) = codec.dequeue_input_buffer(Duration::ZERO).map_err(|e| format!("no input: {e}"))? {
                    let room = buffer.buffer_mut();
                    let fits = room.len() >= data.len();
                    let size = if fits { data.len() } else { 0 };
                    for (to, from) in room.iter_mut().zip(&data[..size]) {
                        to.write(*from);
                    }
                    codec.queue_input_buffer(buffer, 0, size, time as u64, flags).map_err(|e| format!("input buffer: {e}"))?;
                    return if fits { Ok(()) } else { Err(format!("a sample of {} bytes is larger than the input buffer", data.len())) };
                }
            }
            if since.elapsed() > PATIENCE {
                return Err("the decoder does not accept input".into());
            }
            self.collect(STEP, out)?;
        }
    }

    fn run(&mut self, annex_b: &[u8], pts: i64) -> std::result::Result<Vec<DecodedFrame>, String> {
        let mut out = Vec::new();
        self.feed(annex_b, pts.saturating_add(TIME_BIAS), 0, &mut out)?;
        self.need_headers = false;
        self.collect(Duration::ZERO, &mut out)?;
        Ok(out)
    }

    fn restart(&mut self) -> std::result::Result<(), String> {
        if self.codec.as_ref().is_none_or(|c| c.flush().is_err()) {
            // the old one goes first: a phone runs only a few at once
            self.codec = None;
            self.layout = None;
            self.codec = Some(open(&self.info)?);
        }
        self.drained = false;
        self.need_headers = true;
        self.first = true;
        self.skip_rasl = false;
        Ok(())
    }

    fn is_idr(&self, types: &[u8]) -> bool {
        types.iter().any(|t| match self.info.codec {
            NalCodec::H264 => *t == 5,
            NalCodec::Hevc => matches!(t, 19 | 20),
        })
    }
}

fn facts(f: &MediaFormat) -> Facts {
    let sides = (f.i32("crop-left"), f.i32("crop-top"), f.i32("crop-right"), f.i32("crop-bottom"));
    Facts {
        color_format: f.i32("color-format"),
        width: f.i32("width"),
        height: f.i32("height"),
        stride: f.i32("stride"),
        slice_height: f.i32("slice-height"),
        crop: f.rect("crop").or(match sides {
            (Some(l), Some(t), Some(r), Some(b)) => Some((l, t, r, b)),
            _ => None,
        }),
        planes: f.buffer("image-data").and_then(image_planes),
    }
}

impl VideoDecoder for McDecoder {
    fn decode(&mut self, sample: &[u8], pts: i64) -> Result<Vec<DecodedFrame>> {
        let types = self.info.nal_types(sample);
        if self.drained || self.codec.is_none() {
            // its references are gone: only an IDR picture can follow (the hybrid decoder replays otherwise)
            if !self.is_idr(&types) {
                return Err(CodecError::Decode("the hardware decoder was drained and restarts only at an IDR picture".into()));
            }
            self.restart().map_err(CodecError::Decode)?;
        }
        if self.info.codec == NalCodec::Hevc {
            if types.iter().any(|t| (16..=23).contains(t)) {
                self.skip_rasl = self.first && types.iter().any(|t| (16..=21).contains(t)) && !self.is_idr(&types);
            } else if self.skip_rasl && types.iter().any(|t| matches!(t, 8 | 9)) {
                return Ok(Vec::new());
            }
        }
        self.first = false;
        let annex_b = annexb::to_annex_b(&self.info, sample, self.need_headers).map_err(CodecError::Decode)?;
        self.run(&annex_b, pts).map_err(CodecError::Decode)
    }

    fn flush(&mut self) -> Vec<DecodedFrame> {
        let mut out = Vec::new();
        if self.drained || self.codec.is_none() || self.first {
            return out;
        }
        let since = Instant::now();
        let mut end = self.feed(&[], 0, END_OF_STREAM, &mut out).map(|()| false);
        while matches!(end, Ok(false)) && since.elapsed() < PATIENCE {
            end = self.collect(STEP, &mut out);
        }
        match end {
            Ok(true) => {}
            Ok(false) => log::warn!("the hardware decoder did not finish within {PATIENCE:?}"),
            Err(e) => log::warn!("the hardware decoder failed while finishing: {e}"),
        }
        self.drained = true;
        out
    }

    fn reset(&mut self) {
        if let Err(e) = self.restart() {
            log::warn!("the hardware decoder did not restart: {e}");
        }
    }

    fn name(&self) -> &str {
        match self.info.codec {
            NalCodec::H264 => "MediaCodec H.264",
            NalCodec::Hevc => "MediaCodec HEVC",
        }
    }

    fn is_random_access(&self, sample: &[u8]) -> Option<bool> {
        self.hybrid_view.is_random_access(sample)
    }

    fn is_disposable(&self, sample: &[u8]) -> bool {
        self.hybrid_view.is_disposable(sample)
    }
}