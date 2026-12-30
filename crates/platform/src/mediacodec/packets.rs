//! What goes into a MediaCodec encoder and what comes out: pictures in its input layout, and Annex B
//! packets as MP4 samples. Safe code, tested on every system.

/// Parameter sets of a stream, as NAL units without start codes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParameterSets {
    pub vps: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

impl ParameterSets {
    pub fn complete(&self, hevc: bool) -> bool {
        !self.sps.is_empty() && !self.pps.is_empty() && (!hevc || !self.vps.is_empty())
    }
}

/// An Annex B packet as an MP4 sample with 4-byte lengths. Parameter sets go to `sets` and, like
/// access unit delimiters, not into the sample.
pub fn to_sample(packet: &[u8], hevc: bool, sets: &mut ParameterSets) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(packet.len() + 16);
    for nal in filmcraft_bitstream::annexb_nals(packet) {
        let Some(&first) = nal.first() else { continue };
        let kind = if hevc { (first >> 1) & 0x3f } else { first & 0x1f };
        match (hevc, kind) {
            (true, 32) => sets.vps = nal.to_vec(),
            (true, 33) | (false, 7) => sets.sps = nal.to_vec(),
            (true, 34) | (false, 8) => sets.pps = nal.to_vec(),
            (true, 35) | (false, 9) => {}
            _ => {
                out.extend_from_slice(&u32::try_from(nal.len()).map_err(|_| "a NAL unit is too large")?.to_be_bytes());
                out.extend_from_slice(nal);
            }
        }
    }
    Ok(out)
}

/// Rows and planes of an encoder's input buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputLayout {
    /// Bytes per row.
    pub stride: usize,
    /// Rows from the start of the luma plane to the colour plane.
    pub rows: usize,
}

impl InputLayout {
    /// From what the codec says of its input; absent or too small values mean no padding.
    pub fn new(width: usize, height: usize, sample: usize, stride: Option<i32>, slice_height: Option<i32>) -> Self {
        let at_least = |v: Option<i32>, least: usize| v.and_then(|v| usize::try_from(v).ok()).unwrap_or(0).max(least);
        Self { stride: at_least(stride, width * sample), rows: at_least(slice_height, height) }
    }

    pub fn size(&self, height: usize) -> usize {
        self.stride * (self.rows + height.div_ceil(2))
    }

    /// Planar 8-bit 4:2:0 as luma and Cb Cr pairs.
    pub fn nv12(&self, y: &[u8], u: &[u8], v: &[u8], width: usize, height: usize, out: &mut Vec<u8>) {
        out.clear();
        out.resize(self.size(height), 0);
        for (to, from) in out.chunks_exact_mut(self.stride).zip(y.chunks_exact(width)).take(height) {
            to[..width].copy_from_slice(from);
        }
        let half = width.div_ceil(2);
        let rows = out[self.stride * self.rows..].chunks_exact_mut(self.stride);
        for ((to, u), v) in rows.zip(u.chunks_exact(half)).zip(v.chunks_exact(half)) {
            for ((pair, u), v) in to.as_chunks_mut::<2>().0.iter_mut().zip(u).zip(v) {
                *pair = [*u, *v];
            }
        }
    }

    /// A tight P010 picture with the encoder's padding.
    pub fn p010(&self, picture: &[u16], width: usize, height: usize, out: &mut Vec<u8>) {
        out.clear();
        out.resize(self.size(height), 0);
        for (i, from) in picture.chunks_exact(width).enumerate() {
            let row = if i < height { i } else { self.rows + i - height };
            let Some(to) = out.get_mut(row * self.stride..row * self.stride + width * 2) else { return };
            for (to, s) in to.as_chunks_mut::<2>().0.iter_mut().zip(from) {
                *to = s.to_le_bytes();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_sets_leave_the_sample_and_the_rest_gets_lengths() {
        let mut sets = ParameterSets::default();
        let packet = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x65, 9, 8];
        assert_eq!(to_sample(&packet, false, &mut sets).unwrap(), [0, 0, 0, 3, 0x65, 9, 8]);
        assert_eq!((&sets.sps[..], &sets.pps[..]), (&[0x67, 1, 2][..], &[0x68, 3][..]));
        assert!(sets.complete(false) && !sets.complete(true));
        // the codec-config packet alone makes an empty sample
        assert!(to_sample(&[0, 0, 0, 1, 0x40, 1, 7, 0, 0, 0, 1, 0x42, 1, 7], true, &mut sets).unwrap().is_empty());
        assert_eq!(sets.vps, [0x40, 1, 7]);
    }

    #[test]
    fn a_padded_input_buffer_gets_each_row_in_its_place() {
        let l = InputLayout::new(4, 4, 1, Some(6), Some(5));
        let (y, u, v): (Vec<u8>, _, _) = ((1..=16).collect(), [20, 21, 22, 23], [30, 31, 32, 33]);
        let mut out = Vec::new();
        l.nv12(&y, &u, &v, 4, 4, &mut out);
        assert_eq!(out.len(), 6 * 7);
        assert_eq!((&out[6..12], &out[30..36], &out[36..42]), (&[5, 6, 7, 8, 0, 0][..], &[20, 30, 21, 31, 0, 0][..], &[22, 32, 23, 33, 0, 0][..]));
        // nothing said, or nonsense: no padding
        assert_eq!(InputLayout::new(4, 4, 2, None, Some(0)), InputLayout { stride: 8, rows: 4 });
    }

    #[test]
    fn ten_bit_pictures_keep_their_rows() {
        let l = InputLayout::new(2, 2, 2, Some(6), Some(3));
        let mut out = Vec::new();
        l.p010(&[1, 2, 3, 4, 5, 6], 2, 2, &mut out);
        assert_eq!(out, [1, 0, 2, 0, 0, 0, 3, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0, 6, 0, 0, 0]);
    }
}