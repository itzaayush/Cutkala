//! 360° recordings, whose frames are two lenses' pictures: DJI's here, Insta360's in [`crate::insv`].
//!
//! An `.OSV` file is an MP4 with one square HEVC track for each lens (the back lens first), sound, and a
//! `djmd` track with a message for every picture: the lens calibration, the gyro readings and when the
//! picture was taken. Its frames are the two pictures side by side
//! ([`Layout::DualFisheye`]), kept apart ([`VideoFrame::side_by_side`]). The `.LRF` copy beside it
//! holds both lenses in one small picture, with the same messages.
//!
//! A camera that cannot keep up leaves pictures out. The timeline stays at the nominal rate, with each
//! picture at the time it was taken and shown until the next one.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_isobmff::{Mp4File, Track, TrackKind};
use filmcraft_media::{AudioStreamInfo, FrameRequest, MediaError, MediaInfo, MediaSource, SharedReader, SharedSource};
use filmcraft_sphere::{Layout, Rig, Sphere, Stitch, osv::Reader};
use filmcraft_time::{FrameRate, Tick};

use crate::mp4::Mp4Source;
use crate::{CodecError, Src};

/// The narrowest stitched picture taken for 360° video when the file says it is.
const MIN_EQUIRECT_WIDTH: u32 = 3840;
/// Google's box for spherical video, version 1.
const SPHERICAL_UUID: [u8; 16] = [0xff, 0xcc, 0x82, 0x63, 0xf8, 0x55, 0x4a, 0x93, 0x88, 0x14, 0x58, 0x7a, 0x02, 0x52, 0x1f, 0xdd];
/// Largest `moov` searched for those boxes, and largest message read of a `djmd` track.
const MAX_INDEX: u64 = 256 << 20;
const MAX_MESSAGE: u32 = 4 << 20;
/// Messages are small and spread over the whole file: read this many at once.
const READERS: usize = 8;

/// Where a file keeps its lenses' pictures and the camera's messages.
struct Tracks {
    back: usize,
    /// None: one track holds both pictures.
    front: Option<usize>,
    messages: Option<usize>,
}

/// Where a recording tells about its lenses and the camera's movement.
enum Notes {
    /// In messages for each picture.
    Dji { bytes: Src, file: Arc<Mp4File>, messages: Option<usize> },
    Insta(Box<crate::insv::Notes>),
}

pub struct OsvSource {
    info: MediaInfo,
    /// The back lens's picture, or both, and the sound.
    back: Mp4Source,
    front: Option<Mp4Source>,
    notes: Notes,
    sphere: OnceLock<Arc<Sphere>>,
    /// `sphere` once the picture has told how the gyro sits.
    turned: OnceLock<Arc<Sphere>>,
    /// What hides the seam: the newest, and whether `sphere` has it.
    stitch: Mutex<(Option<Arc<Stitch>>, bool)>,
}

/// Open an MP4 or MOV file, as a 360° recording when it is one.
pub(crate) fn open(name: &str, reader: SharedReader) -> crate::Result<SharedSource> {
    let bytes = Src(reader);
    let file = filmcraft_isobmff::open(&bytes).map_err(|e| CodecError::Container(e.to_string()))?;
    if let Some(source) = crate::insv::open(name, &bytes, &file)? {
        return Ok(Arc::new(source));
    }
    Ok(match Tracks::find(name, &file, &bytes) {
        Some(tracks) => Arc::new(OsvSource::open(name, bytes, file, tracks)?),
        None => Arc::new(Mp4Source::from_file(name, bytes, file, None)?),
    })
}

pub(crate) fn size(t: &Track) -> (u32, u32) {
    let coded = t.decoded_entry().and_then(|e| e.video.as_ref()).map_or((0, 0), |v| (u32::from(v.width), u32::from(v.height)));
    if coded.0 > 0 && coded.1 > 0 { coded } else { (t.width, t.height) }
}

impl Tracks {
    fn find(name: &str, file: &Mp4File, bytes: &Src) -> Option<Tracks> {
        let with = |f: &dyn Fn(&Track) -> bool| -> Vec<usize> {
            file.tracks.iter().enumerate().filter(|(_, t)| !t.samples.is_empty() && !t.entries.is_empty() && t.timescale > 0 && f(t)).map(|(i, _)| i).collect()
        };
        let djmd = with(&|t| t.entries.iter().any(|e| &e.format.0 == b"djmd"));
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if djmd.is_empty() && !matches!(ext.as_str(), "osv" | "lrf") {
            return None;
        }
        let videos = with(&|t| t.kind == TrackKind::Video);
        let size = |i: &usize| file.tracks.get(*i).map_or((0, 0), size);
        // of the two metadata tracks, the one with the calibration
        let describes = |i: &usize, side: u32| message(file, bytes, *i, 0).is_some_and(|m| Reader::new(&m, side).is_ok());
        match videos.as_slice() {
            [back, front, ..] if size(back) == size(front) && size(back).0 == size(back).1 && size(back).0 > 0 => {
                let messages = djmd.iter().find(|i| describes(i, size(back).0)).or(djmd.first()).copied();
                Some(Tracks { back: *back, front: Some(*front), messages })
            }
            [both] if size(both).0 == size(both).1 * 2 && size(both).1 > 0 => {
                let messages = djmd.iter().find(|i| describes(i, size(both).1)).copied();
                (messages.is_some() || ext == "lrf").then_some(Tracks { back: *both, front: None, messages: messages.or(djmd.first().copied()) })
            }
            _ => None,
        }
    }
}

fn message(file: &Mp4File, bytes: &Src, track: usize, i: usize) -> Option<Vec<u8>> {
    file.tracks.get(track)?.samples.get(i).filter(|s| s.size <= MAX_MESSAGE)?;
    file.read_sample(bytes, track, i).ok()
}

/// `f` of every message of `track`, in order.
fn read_messages<T: Send>(file: &Mp4File, bytes: &Src, track: usize, f: impl Fn(Vec<u8>) -> T + Sync) -> Vec<Option<T>> {
    let n = file.tracks.get(track).map_or(0, |t| t.samples.len());
    let mut out: Vec<Option<T>> = std::iter::repeat_with(|| None).take(n).collect();
    let fill = |from: usize, part: &mut [Option<T>]| {
        for (k, o) in part.iter_mut().enumerate() {
            *o = message(file, bytes, track, from + k).map(&f);
        }
    };
    if cfg!(target_arch = "wasm32") || n < 64 {
        fill(0, &mut out);
        return out;
    }
    let each = n.div_ceil(READERS);
    std::thread::scope(|s| {
        for (k, part) in out.chunks_mut(each).enumerate() {
            let fill = &fill;
            s.spawn(move || fill(k * each, part));
        }
    });
    out
}

/// The place of each picture on a timeline of constant `rate`: nearest the moment it was `taken`
/// (seconds from the first), and after the one before.
fn places(taken: &[f64], rate: FrameRate) -> Vec<i64> {
    let mut last = -1;
    taken
        .iter()
        .map(|t| {
            last = ((t * rate.as_f64()).round() as i64).max(last + 1);
            last
        })
        .collect()
}

/// Put the pictures of `tracks` on a timeline of constant rate if the camera left some out. Returns the
/// frames it is long.
fn fill_gaps(file: &mut Mp4File, bytes: &Src, tracks: &Tracks) -> Option<i64> {
    let t = file.tracks.get(tracks.back)?;
    let rate = crate::mp4::nominal_rate(t.timescale, &t.samples)?;
    let frame = f64::from(t.timescale) / rate.as_f64();
    // the last one lasts as long as the file wants
    let shown = t.samples.split_last()?.1;
    if t.samples.windows(2).any(|w| w[1].pts <= w[0].pts) || shown.iter().all(|s| (f64::from(s.duration) - frame).abs() < frame * 0.25) {
        return None;
    }
    let first = t.samples.first()?.pts;
    let written: Vec<f64> = t.samples.iter().map(|s| (s.pts - first) as f64 / f64::from(t.timescale)).collect();
    // the camera's own clock: the time table can be off by more than it should
    let taken = tracks.messages.and_then(|m| {
        let at: Vec<u64> = read_messages(file, bytes, m, |m| filmcraft_sphere::osv::taken_at(&m)).into_iter().map(Option::flatten).collect::<Option<_>>()?;
        let first = *at.first()?;
        let seconds: Vec<f64> = at.iter().map(|t| t.saturating_sub(first) as f64 / 1e6).collect();
        let (span, table) = (*seconds.last()?, *written.last()?);
        (at.len() == written.len() && at.windows(2).all(|w| w[0] < w[1]) && (span - table).abs() <= table * 0.03).then_some(seconds)
    });
    let places = places(taken.as_ref().unwrap_or(&written), rate);
    let length = places.last()? + 1;
    for i in [Some(tracks.back), tracks.front].into_iter().flatten() {
        let Some(t) = file.tracks.get_mut(i).filter(|t| t.samples.len() == places.len()) else { continue };
        let Some(first) = t.samples.first().map(|s| s.pts) else { continue };
        let step = f64::from(t.timescale) / rate.as_f64();
        let at = |k: i64| first + (k as f64 * step).round() as i64;
        let ends = places.iter().skip(1).copied().chain([length]);
        for ((s, &k), end) in t.samples.iter_mut().zip(&places).zip(ends) {
            s.pts = at(k);
            s.duration = u32::try_from(at(end) - s.pts).unwrap_or(s.duration);
        }
    }
    Some(length)
}

/// Whether track `video` of `file`, a picture of `size`, is stitched 360° video and says so.
pub(crate) fn is_equirect(file: &Mp4File, video: usize, size: (u32, u32), bytes: &Src) -> bool {
    let flat = |t: &Track| t.decoded_entry().and_then(|e| e.video.as_ref()).and_then(|v| v.stereo_mode).is_none_or(|m| m == 0);
    if size.0 != size.1 * 2 || size.0 < MIN_EQUIRECT_WIDTH || !file.tracks.get(video).is_some_and(flat) {
        return false;
    }
    let mut head = [0; 8];
    if filmcraft_isobmff::ByteSource::read_at(bytes, file.moov_offset, &mut head).is_err() {
        return false;
    }
    let len = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]])).min(bytes.0.len().saturating_sub(file.moov_offset));
    if &head[4..] != b"moov" || len > MAX_INDEX {
        return false;
    }
    let Ok(moov) = filmcraft_media::reader::read_range(&*bytes.0, file.moov_offset, len as usize) else { return false };
    moov.windows(4).any(|w| w == b"sv3d" || w == b"st3d") || moov.windows(16).any(|w| w == SPHERICAL_UUID)
}

/// `a` and `b` at once.
fn both<T: Send>(a: impl FnOnce() -> T, b: impl FnOnce() -> T + Send) -> (T, Option<T>) {
    if cfg!(target_arch = "wasm32") {
        return (a(), Some(b()));
    }
    std::thread::scope(|s| {
        let other = s.spawn(b);
        (a(), other.join().ok())
    })
}

impl OsvSource {
    fn open(name: &str, bytes: Src, mut file: Mp4File, tracks: Tracks) -> crate::Result<Self> {
        let length = fill_gaps(&mut file, &bytes, &tracks);
        let mut back = Mp4Source::from_file(name, bytes.clone(), file.clone(), Some(tracks.back))?;
        let front = tracks.front.map(|i| Mp4Source::from_file(name, bytes.clone(), file.clone(), Some(i))).transpose()?;
        let info = back.info_mut();
        if let Some((n, v)) = length.zip(info.video.as_ref()) {
            info.duration = v.frame_rate.tick_of(n);
        }
        Ok(Self::new(back, front, Notes::Dji { bytes, file: Arc::new(file), messages: tracks.messages }))
    }

    /// A recording of Insta360: the first lens's picture, or both, and the second's.
    pub(crate) fn insta(first: Mp4Source, second: Option<Mp4Source>, notes: crate::insv::Notes) -> Self {
        Self::new(first, second, Notes::Insta(Box::new(notes)))
    }

    /// Call it by the file that was opened, which can be the second lens's.
    pub(crate) fn named(&mut self, name: &str) {
        self.info.name = name.to_string();
    }

    fn new(back: Mp4Source, front: Option<Mp4Source>, notes: Notes) -> Self {
        let mut info = back.info().clone();
        if let (Some(v), Some(f)) = (&mut info.video, front.as_ref().and_then(|f| f.info().video.as_ref())) {
            v.width *= 2;
            v.bitrate = v.bitrate.zip(f.bitrate).map(|(a, b)| a + b);
        }
        Self { info, back, front, notes, sphere: OnceLock::new(), turned: OnceLock::new(), stitch: Mutex::new((None, true)) }
    }

    /// What the messages say about the lenses and the camera's movement. Reads all of them.
    fn read_sphere(&self) -> Sphere {
        let side = self.info.video.as_ref().map_or(0, |v| v.height);
        let (bytes, file, messages) = match &self.notes {
            Notes::Dji { bytes, file, messages } => (bytes, file, *messages),
            Notes::Insta(notes) => return notes.sphere(&self.info.name),
        };
        let first = messages.and_then(|m| Some((m, message(file, bytes, m, 0)?)));
        let reader = first.ok_or("no camera data".to_string()).and_then(|(m, first)| Ok((m, Reader::new(&first, side).map_err(|e| e.to_string())?)));
        match reader {
            Ok((m, mut reader)) => {
                let messages = read_messages(file, bytes, m, |m| m);
                for (i, m) in messages.iter().enumerate() {
                    if let Some(m) = m {
                        reader.push(self.back.sample_time(i).seconds(), m);
                    }
                }
                Sphere::new(Layout::DualFisheye, Some(reader.rig()), reader.finish())
            }
            Err(why) => {
                log::warn!("{}: {why}; using the lenses of an ordinary 360° camera", self.info.name);
                Sphere::new(Layout::DualFisheye, Some(Rig::nominal()), None)
            }
        }
    }

    /// `frame` with the time of the picture shown at `t`, which steadying goes by.
    fn timed(&self, frame: &VideoFrame, t: Tick) -> VideoFrame {
        VideoFrame { pts: self.back.shown_since(t).unwrap_or(t), ..frame.clone() }
    }
}

impl MediaSource for OsvSource {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        let (frame, _) = self.video_frame_unturned(req)?;
        if frame.halves().is_none() { Ok(frame) } else { frame.cpu_pixels().map(Arc::new).map_err(MediaError::Decode) }
    }

    /// The two pictures of an `.OSV` stay apart ([`VideoFrame::halves`]).
    fn video_frame_unturned(&self, req: FrameRequest) -> Result<(Arc<VideoFrame>, u8), MediaError> {
        let upright = |s: &Mp4Source| {
            let (f, turns) = s.video_frame_unturned(req)?;
            Ok::<_, MediaError>(if turns == 0 { f } else { Arc::new(f.rotated(turns)) })
        };
        let Some(front) = &self.front else { return Ok((Arc::new(self.timed(&*upright(&self.back)?, req.time)), 0)) };
        let (context, resident) = (filmcraft_media::cancel::Context::current(), filmcraft_frame::wants_resident_nv12());
        let (a, b) = both(|| upright(&self.back), || filmcraft_frame::with_resident_nv12(resident, || context.run(|| upright(front))));
        let (a, b) = (a?, b.ok_or_else(|| MediaError::Decode("internal error while decoding".into()))??);
        if (a.width, a.height) != (b.width, b.height) {
            return Err(MediaError::Decode("the lenses' pictures differ in size".into()));
        }
        Ok((Arc::new(self.timed(&VideoFrame::side_by_side(a, b), req.time)), 0))
    }

    fn audio(&self, start: i64, frames: usize, sample_rate: u32) -> Result<AudioBuffer, MediaError> {
        self.back.audio(start, frames, sample_rate)
    }

    fn audio_info(&self) -> Option<&AudioStreamInfo> {
        self.back.audio_info()
    }

    fn audio_stream(&self, stream: usize, start: i64, frames: usize, sample_rate: u32) -> Result<AudioBuffer, MediaError> {
        self.back.audio_stream(stream, start, frames, sample_rate)
    }

    fn reel(&self) -> Option<String> {
        self.back.reel()
    }

    fn sphere(&self) -> Option<Arc<Sphere>> {
        let mut sphere = self.sphere.get_or_init(|| Arc::new(self.read_sphere())).clone();
        let mut stitch = self.stitch.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = stitch.0.as_ref().and_then(|s| filmcraft_sphere::axes::turns().get(usize::from(s.axes?)).copied());
        if let (Some(turn), Some(a)) = (turn, sphere.attitude.as_ref().filter(|a| a.axes != filmcraft_sphere::Axes::Known)) {
            sphere = self.turned.get_or_init(|| Arc::new(Sphere::new(sphere.layout, sphere.rig, Some(a.turned(turn))))).clone();
        }
        if let (Some(new), false) = (&stitch.0, stitch.1) {
            sphere.set_stitch(Stitch::clone(new));
            stitch.1 = true;
        }
        Some(sphere.clone())
    }

    fn sphere_layout(&self) -> Option<Layout> {
        Some(Layout::DualFisheye)
    }

    fn set_stitch(&self, new: Arc<Stitch>) {
        let mut stitch = self.stitch.lock().unwrap_or_else(PoisonError::into_inner);
        if stitch.0.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &new)) {
            *stitch = (Some(new), false);
        }
    }
}

#[cfg(test)]
#[path = "osv_tests.rs"]
mod tests;
