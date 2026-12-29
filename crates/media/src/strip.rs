//! A clip's strip: small copies of its key pictures, shown for a moment while the exact frame of a
//! scrub decodes.
//!
//! The pictures keep the clip's Y'CbCr values and colour description, so a strip picture goes
//! through the same colour, LUT and placement steps as the frame it stands in for. Each one is kept
//! as a greyscale JPEG with the two chroma planes under the luma: 640×360 takes about 25 KB.

use std::sync::Arc;

use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{AudioBuffer, Chroma, PixelData, VideoFrame};
use filmcraft_time::Tick;

use crate::{AudioStreamInfo, FrameRequest, MediaInfo, MediaSource, Result, SharedSource};

/// The long side of a strip picture is this many pixels, or up to twice as many.
pub const LONG_SIDE: u32 = 480;

const QUALITY: u8 = 85;
const MAGIC: &[u8; 8] = b"CKSTRIP1";
/// The most pictures read back from a file.
const MAX_PICTURES: usize = 100_000;

/// What every picture of a strip shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    width: u32,
    height: u32,
    chroma: Chroma,
    color: ColorInfo,
    par: (u32, u32),
    /// Clockwise quarter turns still to apply.
    turns: u8,
}

impl Shape {
    fn of(f: &VideoFrame, chroma: Chroma, turns: u8) -> Self {
        Self { width: f.width, height: f.height, chroma, color: f.color, par: f.par, turns: turns % 4 }
    }

    fn chroma_size(&self) -> (usize, usize) {
        let (sx, sy) = self.chroma.shifts();
        ((self.width as usize).div_ceil(1 << sx), (self.height as usize).div_ceil(1 << sy))
    }

    /// Size of the greyscale picture holding the three planes.
    fn sheet(&self) -> (usize, usize) {
        let (cw, ch) = self.chroma_size();
        ((self.width as usize).max(cw * 2), self.height as usize + ch)
    }
}

/// See the [module](self).
#[derive(Debug, Default)]
pub struct Strip {
    shape: Option<Shape>,
    pictures: Vec<(Tick, Vec<u8>)>,
}

impl Strip {
    pub fn len(&self) -> usize {
        self.pictures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// Bytes the pictures take.
    pub fn bytes(&self) -> usize {
        self.pictures.iter().map(|(_, p)| p.len()).sum()
    }

    /// Add the picture shown at `time` (times rise). False, and nothing added, when the strip can't
    /// hold it: it isn't Y'CbCr, has transparency, or differs in shape from the ones before.
    pub fn push(&mut self, time: Tick, frame: &VideoFrame, turns: u8) -> bool {
        let n = (frame.width.max(frame.height) / LONG_SIDE).max(1) as usize;
        let small = frame.box_decimated(n);
        let frame = small.as_ref().unwrap_or(frame);
        let to8 = |p: &[u16], bits: u32| -> Vec<u8> {
            let shift = bits.saturating_sub(8);
            p.iter().map(|v| ((u32::from(*v) + ((1 << shift) >> 1)) >> shift).min(255) as u8).collect()
        };
        let (planes, chroma) = match &frame.data {
            PixelData::Yuv8 { planes, chroma, alpha: None } => (planes.each_ref().map(|p| p.to_vec()), *chroma),
            PixelData::Yuv16 { planes, chroma, bits, alpha: None } => (planes.each_ref().map(|p| to8(p, *bits)), *chroma),
            _ => return false,
        };
        let shape = Shape::of(frame, chroma, turns);
        if self.shape.is_some_and(|s| s != shape) || self.pictures.last().is_some_and(|(t, _)| *t >= time) {
            return false;
        }
        let (w, h) = (shape.width as usize, shape.height as usize);
        let ((cw, _), (sw, sh)) = (shape.chroma_size(), shape.sheet());
        let mut sheet = vec![0u8; sw * sh];
        let (top, bottom) = sheet.split_at_mut(sw * h);
        for (d, s) in top.chunks_exact_mut(sw).zip(planes[0].chunks_exact(w)) {
            d[..w].copy_from_slice(s);
        }
        for (d, (u, v)) in bottom.chunks_exact_mut(sw).zip(planes[1].chunks_exact(cw).zip(planes[2].chunks_exact(cw))) {
            d[..cw].copy_from_slice(u);
            d[cw..cw * 2].copy_from_slice(v);
        }
        let mut jpeg = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY);
        if image::ImageEncoder::write_image(encoder, &sheet, sw as u32, sh as u32, image::ExtendedColorType::L8).is_err() {
            return false;
        }
        self.shape = Some(shape);
        self.pictures.push((time, jpeg));
        true
    }

    /// The picture nearest to `time`, and the clockwise quarter turns still to apply.
    pub fn nearest(&self, time: Tick) -> Option<(VideoFrame, u8)> {
        let shape = self.shape?;
        let after = self.pictures.partition_point(|(t, _)| *t < time);
        let (at, jpeg) =
            [after.checked_sub(1), Some(after)].into_iter().flatten().filter_map(|i| self.pictures.get(i)).min_by_key(|(t, _)| t.0.abs_diff(time.0))?;
        let sheet = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?.into_luma8();
        let (sw, sh) = shape.sheet();
        if sheet.dimensions() != (sw as u32, sh as u32) {
            return None;
        }
        let sheet = sheet.into_raw();
        let (w, h) = (shape.width as usize, shape.height as usize);
        let (cw, _) = shape.chroma_size();
        let (top, bottom) = sheet.split_at_checked(sw * h)?;
        let part = |rows: &[u8], from: usize, len: usize| -> Arc<Vec<u8>> {
            Arc::new(rows.chunks_exact(sw).filter_map(|r| r.get(from..from + len)).flatten().copied().collect())
        };
        let planes = [part(top, 0, w), part(bottom, 0, cw), part(bottom, cw, cw)];
        let data = PixelData::Yuv8 { planes, chroma: shape.chroma, alpha: None };
        Some((VideoFrame { width: shape.width, height: shape.height, data, color: shape.color, par: shape.par, pts: *at }, shape.turns))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let Some(s) = self.shape else { return out };
        let chroma = match s.chroma {
            Chroma::C420 => 0,
            Chroma::C422 => 1,
            Chroma::C444 => 2,
        };
        let c = s.color;
        let codes = [chroma, c.matrix.to_code(), c.transfer.to_code(), c.primaries.to_code(), u8::from(c.range == Range::Full), s.turns];
        for v in [s.width, s.height, s.par.0, s.par.1, self.pictures.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        out.extend(codes);
        for (t, p) in &self.pictures {
            out.extend(t.0.to_le_bytes());
            out.extend((p.len() as u32).to_le_bytes());
            out.extend(p);
        }
        out
    }

    /// The strip [`to_bytes`](Self::to_bytes) wrote; None for anything else.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut rest = bytes.strip_prefix(MAGIC)?;
        if rest.is_empty() {
            return Some(Self::default());
        }
        let mut take = |n: usize| -> Option<&[u8]> {
            let (a, b) = rest.split_at_checked(n)?;
            rest = b;
            Some(a)
        };
        let mut head = [0u32; 5];
        for v in &mut head {
            *v = u32::from_le_bytes(take(4)?.try_into().ok()?);
        }
        let [width, height, pn, pd, count] = head;
        let codes: [u8; 6] = take(6)?.try_into().ok()?;
        let chroma = [Chroma::C420, Chroma::C422, Chroma::C444].get(usize::from(codes[0])).copied()?;
        let color = ColorInfo {
            matrix: Matrix::from_code(codes[1])?,
            transfer: Transfer::from_code(codes[2])?,
            primaries: Primaries::from_code(codes[3])?,
            range: if codes[4] == 0 { Range::Limited } else { Range::Full },
        };
        if width == 0 || height == 0 || width.max(height) > LONG_SIDE * 2 || count as usize > MAX_PICTURES {
            return None;
        }
        let mut pictures = Vec::new();
        for _ in 0..count {
            let t = Tick(i64::from_le_bytes(take(8)?.try_into().ok()?));
            let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
            if pictures.last().is_some_and(|(last, _)| *last >= t) {
                return None;
            }
            pictures.push((t, take(len)?.to_vec()));
        }
        Some(Self { shape: Some(Shape { width, height, chroma, color, par: (pn, pd), turns: codes[5] % 4 }), pictures })
    }
}

/// A clip whose pictures come from its strip. Everything else is the clip's own.
pub struct StripSource {
    pub inner: SharedSource,
    pub strip: Arc<Strip>,
}

impl MediaSource for StripSource {
    fn info(&self) -> &MediaInfo {
        self.inner.info()
    }
    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>> {
        self.video_frame_unturned(req).map(|(f, turns)| if turns == 0 { f } else { Arc::new(f.rotated(turns)) })
    }
    fn video_frame_unturned(&self, req: FrameRequest) -> Result<(Arc<VideoFrame>, u8)> {
        self.strip.nearest(req.time).map(|(f, turns)| (Arc::new(f), turns)).ok_or(crate::MediaError::NoStream("strip"))
    }
    fn audio(&self, start: i64, frames: usize, sample_rate: u32) -> Result<AudioBuffer> {
        self.inner.audio(start, frames, sample_rate)
    }
    fn audio_info(&self) -> Option<&AudioStreamInfo> {
        self.inner.audio_info()
    }
    fn sphere(&self) -> Option<Arc<filmcraft_sphere::Sphere>> {
        self.inner.sphere()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth 10-bit picture whose brightness is `level`.
    fn picture(level: u16) -> VideoFrame {
        let (w, h) = (1920usize, 1080usize);
        let y = (0..w * h).map(|i| level + (i % w / 16) as u16).collect();
        let plane = |v: u16| Arc::new(vec![v; w / 2 * (h / 2)]);
        VideoFrame {
            width: w as u32,
            height: h as u32,
            data: PixelData::Yuv16 { planes: [Arc::new(y), plane(400), plane(640)], chroma: Chroma::C420, bits: 10, alpha: None },
            color: ColorInfo { transfer: Transfer::Hlg, primaries: Primaries::Bt2020, matrix: Matrix::Bt2020Ncl, range: Range::Limited },
            par: (1, 1),
            pts: Tick::ZERO,
        }
    }

    #[test]
    fn the_nearest_picture_comes_back_with_its_colour_and_turn() {
        let mut strip = Strip::default();
        for (s, level) in [(0.0, 200), (1.0, 400), (2.0, 600)] {
            assert!(strip.push(Tick::from_seconds_f64(s), &picture(level), 1));
        }
        assert!(!strip.push(Tick::from_seconds_f64(3.0), &picture(200), 0), "a picture turned differently is another shape");
        let strip = Strip::from_bytes(&strip.to_bytes()).expect("reads back");
        for (ask, level) in [(-5.0, 200), (0.4, 200), (0.6, 400), (1.4, 400), (99.0, 600)] {
            let (f, turns) = strip.nearest(Tick::from_seconds_f64(ask)).expect("a picture");
            let PixelData::Yuv8 { planes, .. } = &f.data else { panic!("8-bit planes") };
            assert_eq!((f.width, f.height, turns), (480, 270, 1));
            assert_eq!(f.color, picture(0).color);
            let near = |plane: usize, at: usize, want: i32| assert!((i32::from(planes[plane][at]) - want).abs() <= 2, "plane {plane} at {ask} s");
            near(0, 480 * 100, i32::from(level) / 4);
            near(0, 480 * 100 + 479, (i32::from(level) + 119) / 4);
            near(1, 240 * 50 + 100, 100);
            near(2, 240 * 50 + 100, 160);
        }
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let mut strip = Strip::default();
        strip.push(Tick::ZERO, &picture(300), 0);
        let bytes = strip.to_bytes();
        assert!(Strip::from_bytes(&bytes).is_some());
        for cut in [0, 7, 9, 30, bytes.len() - 1] {
            assert!(Strip::from_bytes(&bytes[..cut]).is_none(), "cut at {cut}");
        }
    }
}
