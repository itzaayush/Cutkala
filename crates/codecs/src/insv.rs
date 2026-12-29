//! 360° recordings of Insta360 cameras.
//!
//! An `.insv` file is an MP4 with what the camera knows behind it ([`filmcraft_sphere::insv`]). It holds
//! a track for each lens, or both lenses in one picture, or one of them, the other being in the file
//! beside it (`…_00_…` and `…_10_…`): opening either of the two opens both. An `.lrv` is a small copy with
//! both in one picture, `LRV_…_01_….lrv` or `LRV_…_11_….lrv`.
//!
//! The calibration's first lens is on the left, whatever the order in the file.

use filmcraft_isobmff::{Mp4File, Track, TrackKind};
use filmcraft_media::SharedReader;
use filmcraft_sphere::insv::{self, Kept, Recording};
use filmcraft_sphere::{Layout, Sphere};

use crate::mp4::Mp4Source;
use crate::osv::{OsvSource, size};
use crate::{CodecError, Src};

/// What the camera wrote behind a movie, with the file it is in.
pub(crate) struct Notes {
    /// The best first.
    found: Vec<(Recording, SharedReader)>,
}

fn read_from(reader: &SharedReader) -> impl Fn(u64, usize) -> Option<Vec<u8>> + '_ {
    |at, len| filmcraft_media::reader::read_range(&**reader, at, len).ok().filter(|b| b.len() == len)
}

fn notes(reader: &SharedReader) -> Option<(Recording, SharedReader)> {
    Some((Recording::read(reader.len(), &read_from(reader))?, reader.clone()))
}

impl Notes {
    /// The lenses and the camera's movement. Reads all gyro readings.
    pub(crate) fn sphere(&self, name: &str) -> Sphere {
        let (usual, plain) = insv::nominal();
        let rig = self.found.iter().find_map(|(r, _)| r.rig());
        if rig.is_none() {
            log::warn!("{name}: the file has no lens calibration; using the lenses of an ordinary 360° camera");
        }
        let moved = self.found.iter().find(|(r, _)| r.has_motion()).map(|(r, from)| r.attitude(&read_from(from)));
        Sphere::new(Layout::DualFisheye, Some(rig.unwrap_or(usual)), Some(moved.unwrap_or(plain)))
    }
}

fn videos(file: &Mp4File) -> Vec<usize> {
    let shows = |t: &Track| t.kind == TrackKind::Video && !t.samples.is_empty() && !t.entries.is_empty() && t.timescale > 0;
    file.tracks.iter().enumerate().filter(|(_, t)| shows(t)).map(|(i, _)| i).collect()
}

/// `file` as a 360° recording; None when it is another camera's, or shows one lens as an ordinary picture.
pub(crate) fn open(name: &str, bytes: &Src, file: &Mp4File) -> crate::Result<Option<OsvSource>> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "insv" | "lrv") {
        return Ok(None);
    }
    let own = notes(&bytes.0);
    let source = |i: usize| Mp4Source::from_file(name, bytes.clone(), file.clone(), Some(i));
    let tracks = videos(file);
    let sizes: Vec<_> = tracks.iter().map(|i| file.tracks.get(*i).map_or((0, 0), size)).collect();
    let square = |s: &(u32, u32)| s.0 == s.1 && s.0 > 0;
    let kept = own.as_ref().map_or(Kept::Unknown, |o| o.0.kept);
    match (tracks.as_slice(), sizes.as_slice()) {
        ([a, b, ..], [one, other, ..]) if one == other && square(one) => {
            let (first, second) = if kept == (Kept::Tracks { reversed: true }) { (b, a) } else { (a, b) };
            Ok(Some(OsvSource::insta(source(*first)?, Some(source(*second)?), Notes { found: own.into_iter().collect() })))
        }
        ([both], [s]) if s.0 == s.1 * 2 && s.1 > 0 => {
            // a small copy that doesn't say it all is seen as its original is
            let whole = own.as_ref().is_some_and(|(r, _)| r.has_two_lenses() && r.has_motion());
            let original = insv::originals(name).iter().filter(|_| !whole).find_map(|n| notes(&bytes.0.beside(n).ok()?));
            Ok(Some(OsvSource::insta(source(*both)?, None, Notes { found: own.into_iter().chain(original).collect() })))
        }
        ([only], [s]) if square(s) && kept != Kept::Together && ext == "insv" => {
            let Some((other, first)) = insv::partner(name) else { return missing(name, own.as_ref(), None) };
            let theirs = match bytes.0.beside(&other) {
                Ok(r) => r,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Err(CodecError::Container(e.to_string())),
                Err(_) => return missing(name, own.as_ref(), Some(&other)),
            };
            let their_bytes = Src(theirs.clone());
            let their_file = filmcraft_isobmff::open(&their_bytes).map_err(|e| CodecError::Container(format!("{other}: {e}")))?;
            let [track] = videos(&their_file)[..] else { return Err(CodecError::Container(format!("{other} doesn't hold the other lens's picture"))) };
            if their_file.tracks.get(track).map(size) != Some(*s) {
                return Err(CodecError::Container(format!("{name} and {other} differ in size, so they are not one recording")));
            }
            let mine = source(*only)?;
            let partner = Mp4Source::from_file(&other, their_bytes, their_file, Some(track))?;
            let (a, b) = if first { (mine, partner) } else { (partner, mine) };
            // the first lens's file knows it all, the other one often not
            let mut found: Vec<_> = if first { [own, notes(&theirs)] } else { [notes(&theirs), own] }.into_iter().flatten().collect();
            found.sort_by_key(|(r, _)| !r.has_two_lenses());
            let mut source = OsvSource::insta(a, Some(b), Notes { found });
            source.named(name);
            Ok(Some(source))
        }
        _ => Ok(None),
    }
}

/// The other half isn't there. A square picture whose file knows of no second lens is an ordinary one.
fn missing(name: &str, own: Option<&(Recording, SharedReader)>, other: Option<&str>) -> crate::Result<Option<OsvSource>> {
    if !own.is_some_and(|(r, _)| r.has_two_lenses()) {
        return Ok(None);
    }
    let wanted = other.map_or_else(|| "the file with the other lens's picture".to_string(), str::to_string);
    Err(CodecError::Container(format!("{name} is half of a 360° recording; put {wanted} in the same folder, then import again")))
}

#[cfg(test)]
#[path = "insv_tests.rs"]
mod tests;
