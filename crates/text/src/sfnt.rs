//! SFNT face metadata discovery for FilmCraft fonts.
use std::io::{Read, Seek, SeekFrom};

pub use craft::font_catalog::sfnt::{FaceNames, read_faces, read_faces_bytes};

/// A design axis of a variable font, in its own units (`wght` 100 to 900).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// The axes of a variable font and its named styles, each with its place on the axes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variations {
    pub axes: Vec<Axis>,
    pub instances: Vec<(String, Vec<f32>)>,
}

fn u16_at(b: &[u8], o: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?])))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}
fn fixed_at(b: &[u8], o: usize) -> Option<f32> {
    Some(u32_at(b, o)?.cast_signed() as f32 / 65536.0)
}
fn read_at(r: &mut (impl Read + Seek), at: u64, len: usize) -> Option<Vec<u8>> {
    if len > 4 << 20 {
        return None;
    }
    r.seek(SeekFrom::Start(at)).ok()?;
    let mut v = vec![0u8; len];
    r.read_exact(&mut v).ok()?;
    Some(v)
}

/// The variations of face `index` of a font file, reading only its `fvar` and `name` tables. None
/// for a font that isn't variable.
pub fn read_variations(r: &mut (impl Read + Seek), index: u32) -> Option<Variations> {
    let head = read_at(r, 0, 12)?;
    let start = if head.starts_with(b"ttcf") { u32_at(&read_at(r, 12 + u64::from(index) * 4, 4)?, 0)?.into() } else { 0 };
    let tables = u16_at(&read_at(r, start, 12)?, 4)?;
    let dir = read_at(r, start + 12, tables * 16)?;
    let table = |tag: &[u8; 4]| {
        let rec = dir.as_chunks::<16>().0.iter().find(|rec| rec.starts_with(tag))?;
        Some((u64::from(u32_at(rec, 8)?), u32_at(rec, 12)? as usize))
    };
    let (at, len) = table(b"fvar")?;
    let fvar = read_at(r, at, len)?;
    let (first, axes, axis_size) = (u16_at(&fvar, 4)?, u16_at(&fvar, 8)?, u16_at(&fvar, 10)?);
    let (instances, instance_size) = (u16_at(&fvar, 12)?, u16_at(&fvar, 14)?);
    let axes: Vec<Axis> = (0..axes)
        .map(|i| {
            let o = first + i * axis_size;
            let (min, default, max) = (fixed_at(&fvar, o + 4)?, fixed_at(&fvar, o + 8)?, fixed_at(&fvar, o + 12)?);
            Some(Axis { tag: fvar.get(o..o + 4)?.try_into().ok()?, min, default: default.max(min), max: max.max(default).max(min) })
        })
        .collect::<Option<_>>()?;
    if axes.is_empty() {
        return None;
    }
    let (at, len) = table(b"name")?;
    let names = read_at(r, at, len)?;
    let list = first + axes.len() * axis_size;
    let instances = (0..instances)
        .filter_map(|i| {
            let o = list + i * instance_size;
            let place = (0..axes.len()).map(|a| fixed_at(&fvar, o + 4 + a * 4)).collect::<Option<_>>()?;
            Some((name(&names, u16_at(&fvar, o)?)?, place))
        })
        .collect();
    Some(Variations { axes, instances })
}

/// Name `id` of a `name` table: Windows English first, else any other Unicode or plain ASCII one.
fn name(b: &[u8], id: usize) -> Option<String> {
    let (count, strings) = (u16_at(b, 2)?, u16_at(b, 4)?);
    let mut best: Option<(u8, usize)> = None;
    for r in (0..count).map(|i| 6 + i * 12) {
        if u16_at(b, r + 6)? != id {
            continue;
        }
        let rank = match (u16_at(b, r)?, u16_at(b, r + 4)?) {
            (3, 0x409) => 0,
            (3 | 0, _) => 1,
            _ => 2,
        };
        if best.is_none_or(|(had, _)| rank < had) {
            best = Some((rank, r));
        }
    }
    let (rank, r) = best?;
    let raw = b.get(strings + u16_at(b, r + 10)?..)?.get(..u16_at(b, r + 8)?)?;
    let s = if rank == 2 {
        raw.iter().filter(|c| c.is_ascii()).map(|&c| c as char).collect()
    } else {
        String::from_utf16_lossy(&raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>())
    };
    Some(s).filter(|s: &String| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn be16(b: &[u8], o: usize) -> Option<u16> {
        Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
    }
    fn be32(b: &[u8], o: usize) -> Option<u32> {
        Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
    }
    #[test]
    fn reads_bundled_names() {
        let f = read_faces_bytes(crate::fonts::INTER_BOLD);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].family, "Inter");
        assert_eq!(f[0].style, "Bold");
        assert_eq!(f[0].weight, 700);
        assert!(!f[0].italic);
        let i = read_faces_bytes(crate::fonts::INTER_ITALIC);
        assert!(i[0].italic, "{:?}", i[0]);
        let n = read_faces_bytes(crate::fonts::NOTO_SERIF_REGULAR);
        assert_eq!(n[0].family, "Noto Serif");
        assert!(read_faces_bytes(b"not a font").is_empty());
    }

    #[test]
    fn faces_without_outline_tables_are_left_out() {
        use skrifa::MetadataProvider;
        // Renaming the `glyf` record of a copy of Inter Regular gives a face with no outline
        // tables, like a face whose glyphs are bitmaps only or are kept in Apple's `hvgl` table.
        // The new tag keeps the table directory sorted.
        let font = crate::fonts::INTER_REGULAR;
        let n = usize::from(be16(font, 4).unwrap());
        let glyf = (0..n).map(|i| 12 + 16 * i).find(|&r| &font[r..r + 4] == b"glyf").unwrap();
        let mut renamed = font.to_vec();
        renamed[glyf..glyf + 4].copy_from_slice(b"gxyz");
        // skrifa maps 'A' to a glyph of the copy and reads no outline for it.
        let copy = skrifa::FontRef::new(&renamed).unwrap();
        assert!(copy.outline_glyphs().get(copy.charmap().map('A').unwrap()).is_none());
        assert!(read_faces_bytes(&renamed).is_empty());
        assert_eq!(read_faces_bytes(font).len(), 1);
        // A collection holds both faces, which share one copy of the tables. Table offsets count
        // from the start of the collection. Only the face with outlines is listed, with its index 1.
        let dir = 12 + 16 * n;
        let tables_at = 20 + 2 * dir;
        let shifted = |face: &[u8]| {
            let mut d = face[..dir].to_vec();
            for r in (12..dir).step_by(16) {
                let o = be32(&d, r + 8).unwrap() + tables_at as u32;
                d[r + 8..r + 12].copy_from_slice(&o.to_be_bytes());
            }
            d
        };
        // The header holds the tag, version 1.0, the number of faces and where each face's table
        // directory starts.
        let mut ttc = [*b"ttcf", [0, 1, 0, 0], 2u32.to_be_bytes(), 20u32.to_be_bytes(), (20 + dir as u32).to_be_bytes()].concat();
        ttc.extend(shifted(&renamed));
        ttc.extend(shifted(font));
        ttc.extend_from_slice(font);
        let faces = read_faces_bytes(&ttc);
        assert_eq!(faces.len(), 1);
        assert_eq!((faces[0].index, faces[0].family.as_str(), faces[0].style.as_str()), (1, "Inter", "Regular"));
    }
}
