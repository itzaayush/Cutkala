//! How a picture lies in a MediaCodec output buffer. Chips pad rows (stride) and planes (slice
//! height) as they like and only say so in the output format, so the picture is found from that and
//! never from its size. Safe code, tested on every system.

use std::sync::Arc;

use filmcraft_frame::{Chroma, PixelData, VideoFrame};

use crate::biplanar::{self, Biplanar, Geometry};

/// `MediaCodecInfo.CodecCapabilities` colour formats.
pub const YUV420_PLANAR: i32 = 19;
pub const YUV420_SEMI_PLANAR: i32 = 21;
pub const YUV_P010: i32 = 54;
pub const YUV420_FLEXIBLE: i32 = 0x7F42_0888;

/// What the codec's output format says; absent keys are `None`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub color_format: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub stride: Option<i32>,
    pub slice_height: Option<i32>,
    /// Left, top, right, bottom of the picture, the last two included.
    pub crop: Option<(i32, i32, i32, i32)>,
    /// Luma, Cb and Cr as `image-data` has them.
    pub planes: Option<[Plane; 3]>,
}

/// Where a plane begins, and the bytes from one sample to the next in a row and in a column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plane {
    pub offset: u32,
    pub step: i32,
    pub stride: i32,
}

/// The planes of Android's `MediaImage2`: six words, then five for each plane.
pub fn image_planes(data: &[u8]) -> Option<[Plane; 3]> {
    let word = |i: usize| data.get(i * 4..i * 4 + 4).and_then(|b| b.try_into().ok()).map(u32::from_ne_bytes);
    // type 1 is YUV
    if word(0)? != 1 || word(1)? < 3 {
        return None;
    }
    let plane = |n: usize| Some(Plane { offset: word(6 + n * 5)?, step: word(7 + n * 5)? as i32, stride: word(8 + n * 5)? as i32 });
    Some([plane(0)?, plane(1)?, plane(2)?])
}

/// What a "flexible" 8-bit picture really is. The format's name alone covers several arrangements.
fn flexible([y, cb, cr]: [Plane; 3]) -> Option<Arrangement> {
    if y.offset != 0 || y.step != 1 {
        None
    } else if cb.step == 2 && cr.step == 2 && cr.offset == cb.offset + 1 && cb.stride == y.stride {
        Some(Arrangement::Nv12)
    } else if cb.step == 1 && cr.step == 1 && cr.offset > cb.offset && cb.stride == (y.stride + 1) / 2 {
        Some(Arrangement::I420)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    /// Luma, then Cb Cr pairs, 8-bit.
    Nv12,
    /// Luma, then pairs, 10-bit in the high bits of 16.
    P010,
    /// Luma, Cb, Cr, 8-bit.
    I420,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub arrangement: Arrangement,
    /// Bytes per luma row.
    pub stride: usize,
    /// Rows of the luma plane, padding included.
    pub rows: usize,
    /// x, y, width, height in luma samples.
    pub crop: (u32, u32, u32, u32),
}

fn positive(v: Option<i32>) -> Option<usize> {
    v.and_then(|v| usize::try_from(v).ok()).filter(|v| *v > 0)
}

impl Layout {
    /// The layout for a stream whose pictures are `crop` (x, y, width, height) of the coded picture
    /// with `bits` a sample. An unknown arrangement is an error: guessing shows wrong colours.
    pub fn new(facts: &Facts, crop: (u32, u32, u32, u32), bits: u32) -> Result<Self, String> {
        let arrangement = match (facts.color_format, bits) {
            (Some(YUV420_SEMI_PLANAR), 8) => Arrangement::Nv12,
            (Some(YUV420_FLEXIBLE), 8) => facts.planes.and_then(flexible).ok_or("the decoder does not say how its pictures lie")?,
            (Some(YUV420_PLANAR), 8) => Arrangement::I420,
            (Some(YUV_P010), 10) => Arrangement::P010,
            (Some(f), _) => return Err(format!("the decoder outputs colour format {f:#x} for {bits}-bit video")),
            (None, _) => return Err("the decoder does not name its colour format".into()),
        };
        let (width, height) = (positive(facts.width).ok_or("no picture width")?, positive(facts.height).ok_or("no picture height")?);
        let sample = if arrangement == Arrangement::P010 { 2 } else { 1 };
        // some decoders leave these out, or say 0, when nothing is padded
        let stride = positive(facts.stride).unwrap_or(0).max(width.checked_mul(sample).ok_or("picture size overflows")?);
        let rows = positive(facts.slice_height).unwrap_or(0).max(height);
        // the codec's own rectangle says where the picture is in its buffer, if it is the stream's size
        let own = facts.crop.and_then(|(l, t, r, b)| {
            let (x, y) = (u32::try_from(l).ok()?, u32::try_from(t).ok()?);
            let (w, h) = (u32::try_from(r.checked_sub(l)?.checked_add(1)?).ok()?, u32::try_from(b.checked_sub(t)?.checked_add(1)?).ok()?);
            Some((x, y, w, h))
        });
        let crop = match own {
            Some(c) if (c.2, c.3) == (crop.2, crop.3) => c,
            Some(c) => return Err(format!("the decoder outputs {}x{} pictures, the stream says {}x{}", c.2, c.3, crop.2, crop.3)),
            None => crop,
        };
        Ok(Self { arrangement, stride, rows, crop })
    }

    /// The picture in `data` as a planar frame.
    pub fn frame(&self, data: &[u8], color: filmcraft_color::ColorInfo, par: (u32, u32)) -> Result<VideoFrame, String> {
        let luma_size = self.stride.checked_mul(self.rows).ok_or("plane size overflows")?;
        let (luma, chroma) = data.split_at_checked(luma_size).ok_or("the output buffer is smaller than its luma plane")?;
        if self.arrangement == Arrangement::I420 {
            return self.planar(luma, chroma, color, par);
        }
        let bits = if self.arrangement == Arrangement::P010 { 10 } else { 8 };
        let src = Biplanar { luma, chroma, stride: self.stride, chroma_stride: self.stride, rows: self.rows };
        biplanar::to_frame(&src, &Geometry { crop: self.crop, bits, color, par })
    }

    fn planar(&self, luma: &[u8], chroma: &[u8], color: filmcraft_color::ColorInfo, par: (u32, u32)) -> Result<VideoFrame, String> {
        let (x, y, w, h) = (self.crop.0 as usize, self.crop.1 as usize, self.crop.2 as usize, self.crop.3 as usize);
        let half = self.stride.div_ceil(2);
        let (cb, cr) = chroma.split_at_checked(half * self.rows.div_ceil(2)).ok_or("the output buffer is smaller than its colour planes")?;
        let copy = |plane: &[u8], stride: usize, x: usize, y: usize, w: usize, h: usize| -> Result<Arc<Vec<u8>>, String> {
            if x + w > stride {
                return Err("a picture row is longer than the buffer's".into());
            }
            let mut out = Vec::with_capacity(w * h);
            for row in y..y + h {
                let at = row * stride + x;
                out.extend_from_slice(plane.get(at..at + w).ok_or("a picture row is outside the output buffer")?);
            }
            Ok(Arc::new(out))
        };
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let planes = [copy(luma, self.stride, x, y, w, h)?, copy(cb, half, x / 2, y / 2, cw, ch)?, copy(cr, half, x / 2, y / 2, cw, ch)?];
        let data = PixelData::Yuv8 { planes, chroma: Chroma::C420, alpha: None };
        Ok(VideoFrame { width: self.crop.2, height: self.crop.3, data, color, par, pts: filmcraft_time::Tick::ZERO })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_color::ColorInfo;

    fn facts(color_format: i32, stride: i32, slice_height: i32) -> Facts {
        Facts { color_format: Some(color_format), width: Some(4), height: Some(4), stride: Some(stride), slice_height: Some(slice_height), crop: Some((0, 0, 3, 3)), planes: None }
    }

    fn planes(f: &VideoFrame) -> [Vec<u8>; 3] {
        let PixelData::Yuv8 { planes, .. } = &f.data else { panic!("8-bit") };
        planes.each_ref().map(|p| p.to_vec())
    }

    /// 6 bytes a row and 5 rows of luma for a 4x4 picture: neither padding may reach the picture.
    #[test]
    fn padding_beside_and_below_the_picture_is_left_out() {
        let mut data = vec![255u8; 6 * 5 + 6 * 2];
        for y in 0..4 {
            for x in 0..4 {
                data[y * 6 + x] = (y * 4 + x) as u8;
            }
        }
        for y in 0..2 {
            data[30 + y * 6..30 + y * 6 + 4].copy_from_slice(&[100 + y as u8, 200, 110 + y as u8, 210]);
        }
        let l = Layout::new(&facts(YUV420_SEMI_PLANAR, 6, 5), (0, 0, 4, 4), 8).unwrap();
        let p = planes(&l.frame(&data, ColorInfo::REC709, (1, 1)).unwrap());
        assert_eq!(p[0], (0..16).collect::<Vec<u8>>());
        assert_eq!((&p[1][..], &p[2][..]), (&[100, 110, 101, 111][..], &[200, 210, 200, 210][..]));
        // the last row's padding may be missing from the buffer
        assert!(l.frame(&data[..data.len() - 2], ColorInfo::REC709, (1, 1)).is_ok());
        assert!(l.frame(&data[..32], ColorInfo::REC709, (1, 1)).is_err());
    }

    #[test]
    fn planar_colour_planes_have_half_the_stride() {
        let mut data: Vec<u8> = (0..16).collect();
        data.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        let p = planes(&Layout::new(&facts(YUV420_PLANAR, 4, 4), (0, 0, 4, 4), 8).unwrap().frame(&data, ColorInfo::REC709, (1, 1)).unwrap());
        assert_eq!((&p[1][..], &p[2][..]), (&[1, 2, 3, 4][..], &[5, 6, 7, 8][..]));
    }

    #[test]
    fn ten_bit_rows_count_in_bytes() {
        let f = Facts { stride: None, slice_height: Some(0), ..facts(YUV_P010, 0, 0) };
        let l = Layout::new(&f, (0, 0, 4, 4), 10).unwrap();
        assert_eq!((l.stride, l.rows), (8, 4));
        let data: Vec<u8> = (0..24u16).flat_map(|v| (v << 6).to_le_bytes()).collect();
        let PixelData::Yuv16 { planes, bits, .. } = l.frame(&data, ColorInfo::REC709, (1, 1)).unwrap().data else { panic!("16-bit") };
        assert_eq!((bits, &planes[0][..4], &planes[1][..2]), (10, &[0, 1, 2, 3][..], &[16, 18][..]));
    }

    /// 1080 rows are coded as 1088: the stream's crop stands in when the codec names none.
    #[test]
    fn the_picture_is_the_streams_when_the_codec_names_none() {
        let f = Facts { color_format: Some(YUV420_SEMI_PLANAR), width: Some(1920), height: Some(1088), ..Facts::default() };
        let l = Layout::new(&f, (0, 0, 1920, 1080), 8).unwrap();
        assert_eq!((l.stride, l.rows, l.crop), (1920, 1088, (0, 0, 1920, 1080)));
    }

    /// "Flexible" is a name for several arrangements: taking one for another swaps the colours.
    #[test]
    fn a_flexible_picture_is_what_its_planes_say() {
        let image = |cb: [u32; 3], cr: [u32; 3]| -> Vec<u8> {
            let words = [1, 3, 4, 4, 8, 8, 0, 1, 4, 1, 1, cb[0], cb[1], cb[2], 2, 2, cr[0], cr[1], cr[2], 2, 2];
            words.iter().flat_map(|w: &u32| w.to_ne_bytes()).collect()
        };
        let what = |data: &[u8]| Layout::new(&Facts { planes: image_planes(data), ..facts(YUV420_FLEXIBLE, 4, 4) }, (0, 0, 4, 4), 8).map(|l| l.arrangement).ok();
        assert_eq!(what(&image([16, 2, 4], [17, 2, 4])), Some(Arrangement::Nv12));
        assert_eq!(what(&image([16, 1, 2], [20, 1, 2])), Some(Arrangement::I420));
        // Cr before Cb, both ways, and nothing said
        assert_eq!(what(&image([17, 2, 4], [16, 2, 4])), None);
        assert_eq!(what(&image([20, 1, 2], [16, 1, 2])), None);
        assert_eq!(what(&[]), None);
    }

    #[test]
    fn what_cannot_be_read_right_is_refused() {
        // 8-bit pictures for a 10-bit stream, a vendor's own tiled format, another size, no size
        assert!(Layout::new(&facts(YUV420_SEMI_PLANAR, 4, 4), (0, 0, 4, 4), 10).is_err());
        assert!(Layout::new(&facts(0x7FA3_0C03, 4, 4), (0, 0, 4, 4), 8).is_err());
        assert!(Layout::new(&facts(YUV420_SEMI_PLANAR, 4, 4), (0, 0, 2, 4), 8).is_err());
        assert!(Layout::new(&Facts { width: None, ..facts(YUV420_SEMI_PLANAR, 4, 4) }, (0, 0, 4, 4), 8).is_err());
    }
}