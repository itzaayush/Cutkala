//! Instagram Reel and Story exports: Meta's limits in one place, what an export of a given length
//! starts with, and the check of the finished file.

use std::path::Path;

use filmcraft_codecs::hw::{NalCodec, NalStreamInfo};
use filmcraft_isobmff::{CodecConfig, Mp4File, Track, TrackKind};
use filmcraft_project::{ItemId, Project};
use filmcraft_time::{FrameRate, Tick, TimeRange};
use serde::{Deserialize, Serialize};

use crate::{ExportError, ExportSettings, Result, export_range, frame_span};

/// What an export is for ([`ExportSettings::instagram`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstagramKind {
    Reel,
    Story,
}

/// Video bitrate the presets ask for: average and peak (kbit/s).
pub const TARGET_KBPS: u32 = 20_000;
pub const PEAK_KBPS: u32 = 25_000;
pub const AUDIO_KBPS: u32 = 128;
const SAMPLE_RATE: u32 = 48_000;
pub const MIN_SECONDS: f64 = 3.0;
pub const FRAME_RATES: std::ops::RangeInclusive<f64> = 23.0..=60.0;
/// Below this Instagram may lower the picture quality.
pub const GOOD_FRAME_RATE: f64 = 30.0;
pub const FRAME_SIZE: (u32, u32) = (1080, 1920);
pub const MAX_FRAME_SIZE: (u32, u32) = (1440, 2560);
/// Part of the size limit the streams may fill; the rest is for the container and the encoder's drift.
const FILL: f64 = 0.97;
/// Slack of a frame rate compared with a limit, so 29.97 passes for 30.
const RATE_SLACK: f64 = 0.05;
/// Slack of a finished file's length: the last AAC frame may end after the last picture.
const LENGTH_SLACK: f64 = 0.03;
/// Slack of the measured bitrates: rate control holds an average, not every second.
const BITRATE_SLACK: f64 = 1.05;

impl InstagramKind {
    pub const ALL: [InstagramKind; 2] = [InstagramKind::Reel, InstagramKind::Story];

    pub fn id(self) -> &'static str {
        match self {
            InstagramKind::Reel => "reel",
            InstagramKind::Story => "story",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            InstagramKind::Reel => "Reel",
            InstagramKind::Story => "Story",
        }
    }

    pub fn from_name(name: &str) -> Option<InstagramKind> {
        Self::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(name.trim()))
    }

    /// Largest file (decimal megabytes, as Meta counts them).
    pub fn max_bytes(self) -> u64 {
        match self {
            InstagramKind::Reel => 300_000_000,
            InstagramKind::Story => 100_000_000,
        }
    }

    pub fn max_seconds(self) -> f64 {
        match self {
            InstagramKind::Reel => 15.0 * 60.0,
            InstagramKind::Story => 60.0,
        }
    }

    /// The highest video bitrate that keeps `seconds` of video under the size limit (kbit/s), at
    /// most [`TARGET_KBPS`].
    pub fn video_kbps(self, seconds: f64, audio_kbps: u32) -> u32 {
        let fits = FILL * self.max_bytes() as f64 * 8.0 / 1000.0 / seconds.max(0.001) - f64::from(audio_kbps);
        fits.clamp(100.0, f64::from(TARGET_KBPS)) as u32
    }
}

/// Why an export can't be a Reel or a Story as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    TooShort { seconds: f64 },
    TooLong { kind: InstagramKind, seconds: f64 },
    FrameRate { fps: f64 },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::TooShort { seconds } => write!(f, "Instagram needs at least 3 seconds of video, and this is {seconds:.1} s long"),
            Problem::TooLong { kind: InstagramKind::Reel, seconds } => {
                write!(f, "a Reel can be 15 minutes long at most, and this is {}. Export a shorter range", clock(*seconds))
            }
            Problem::TooLong { kind: InstagramKind::Story, seconds } => {
                write!(f, "a Story can be 60 seconds long at most, and this is {}. Trim it to the first 60 seconds or split it into parts", clock(*seconds))
            }
            Problem::FrameRate { fps } => write!(f, "Instagram takes 23 to 60 frames a second, and this export has {}", fps_text(*fps)),
        }
    }
}

/// `1:35`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn fps_text(fps: f64) -> String {
    let s = format!("{fps:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Whether a frame rate deserves the warning about rates below 30.
pub fn is_low_frame_rate(rate: FrameRate) -> bool {
    rate.as_f64() < GOOD_FRAME_RATE - RATE_SLACK
}

/// The output frames of `range`, and how many a file of `kind` can have.
fn frames(kind: InstagramKind, rate: FrameRate, range: TimeRange) -> (i64, i64, i64) {
    let (first, end) = frame_span(rate, range);
    let most = (kind.max_seconds() * rate.as_f64() + 1e-6).floor() as i64;
    (first, end - first, most.max(1))
}

/// What keeps `range` from being exported as `kind` at `rate`.
pub fn problem(kind: InstagramKind, rate: FrameRate, range: TimeRange) -> Option<Problem> {
    let fps = rate.as_f64();
    if !(*FRAME_RATES.start() - RATE_SLACK..=*FRAME_RATES.end() + RATE_SLACK).contains(&fps) {
        return Some(Problem::FrameRate { fps });
    }
    let (_, count, most) = frames(kind, rate, range);
    let seconds = count as f64 / fps;
    if seconds < MIN_SECONDS - 1e-6 {
        return Some(Problem::TooShort { seconds });
    }
    // a range on another frame grid can cover one frame more than the limit holds: `prepare` drops it
    (count > most + 1).then_some(Problem::TooLong { kind, seconds })
}

/// The part of `range` from its output frame `from`, `count` frames long.
fn cut(rate: FrameRate, range: TimeRange, first: i64, from: i64, count: i64) -> TimeRange {
    let start = if from == 0 { range.start } else { rate.tick_of(first + from) };
    let end = rate.tick_of(first + from + count);
    TimeRange::from_bounds(start, if from == 0 { end.max(range.start + Tick(1)) } else { end })
}

/// The first part of `range` that fits `kind`.
pub fn trimmed(kind: InstagramKind, rate: FrameRate, range: TimeRange) -> TimeRange {
    let (first, count, most) = frames(kind, rate, range);
    if count <= most { range } else { cut(rate, range, first, 0, most) }
}

/// `range` in as few parts as fit `kind`, none shorter than Instagram accepts.
pub fn split(kind: InstagramKind, rate: FrameRate, range: TimeRange) -> Vec<TimeRange> {
    let (first, count, most) = frames(kind, rate, range);
    if count <= most {
        return vec![range];
    }
    // 60 s hold 1798.2 frames at 29.97 fps: the fractions of three minutes must not become a fourth part
    let full = count / most;
    let count = if count % most <= full { full * most } else { count };
    let least = (MIN_SECONDS * rate.as_f64()).ceil() as i64;
    let mut parts = Vec::new();
    let mut from = 0;
    while from < count {
        let left = count - from;
        let take = if left > most && left - most < least { left - least } else { left.min(most) };
        parts.push(cut(rate, range, first, from, take));
        from += take;
    }
    parts
}

/// Lower `settings`' video bitrate to what `seconds` of video may have. A lower one asked for stays.
pub fn fit_bitrate(settings: &mut ExportSettings, width: u32, height: u32, rate: FrameRate, seconds: f64) {
    let Some(kind) = settings.instagram_kind() else { return };
    let r = settings.resolve(width, height, rate, SAMPLE_RATE);
    let audio = if settings.has_audio() { settings.audio.bitrate_kbps } else { 0 };
    let target = r.target_kbps.min(kind.video_kbps(seconds, audio));
    settings.adaptive_bitrate = None;
    settings.bitrate_kbps = target;
    settings.max_bitrate_kbps = Some(r.max_kbps.min(PEAK_KBPS).min(target / 4 * 5).max(target));
}

/// Set up an Instagram export of `seq` for its length: refuse one that breaks a limit, and lower the
/// bitrate to fit the size limit. Other exports are left as they are.
pub fn prepare(project: &Project, seq: ItemId, settings: &mut ExportSettings) -> Result<()> {
    let Some(kind) = settings.instagram_kind() else { return Ok(()) };
    let q = project.sequence(seq).ok_or(ExportError::NoSequence)?;
    let s = &q.settings;
    let rate = settings.resolve(s.width, s.height, s.frame_rate, s.sample_rate).rate;
    let range = export_range(project, seq, settings)?;
    if let Some(p) = problem(kind, rate, range) {
        return Err(ExportError::Unsupported(p.to_string()));
    }
    let range = trimmed(kind, rate, range);
    settings.range = Some(range);
    let (_, count, _) = frames(kind, rate, range);
    fit_bitrate(settings, s.width, s.height, s.frame_rate, count as f64 / rate.as_f64());
    Ok(())
}

/// One requirement of a finished file.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    pub id: &'static str,
    pub label: &'static str,
    /// What the file has.
    pub value: String,
    pub pass: bool,
    /// What is needed when it fails, or something worth knowing when it passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A finished file against every limit of its kind.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub kind: InstagramKind,
    pub passed: bool,
    pub items: Vec<CheckItem>,
}

#[derive(Default)]
struct Items(Vec<CheckItem>);

impl Items {
    fn add(&mut self, id: &'static str, label: &'static str, value: impl Into<String>, pass: bool, needed: &str) {
        self.0.push(CheckItem { id, label, value: value.into(), pass, note: (!pass).then(|| needed.to_string()) });
    }

    /// A remark on the item added last, unless it failed.
    fn remark(&mut self, note: impl Into<String>) {
        if let Some(item) = self.0.last_mut().filter(|i| i.pass) {
            item.note = Some(note.into());
        }
    }
}

/// Read the finished file at `path` back and check it against every limit of `kind`.
pub fn check_file(path: &Path, kind: InstagramKind) -> Result<Check> {
    let io = |e: &dyn std::fmt::Display| ExportError::Io(format!("{}: {e}", path.display()));
    let file = std::fs::File::open(path).map_err(|e| io(&e))?;
    let bytes = file.metadata().map_err(|e| io(&e))?.len();
    let mp4 = filmcraft_isobmff::open(&file).map_err(|e| io(&e))?;
    let mut items = Items::default();
    let brand = String::from_utf8_lossy(&mp4.major_brand.0).trim().to_string();
    let container = if mp4.is_quicktime { "QuickTime".to_string() } else { format!("MP4 ({brand})") };
    items.add("container", "File type", container, !mp4.is_quicktime && !mp4.fragmented, "An ordinary MP4 file");
    let media = mp4.tracks.iter().flat_map(|t| t.samples.iter().map(|s| s.offset)).min().unwrap_or(0);
    let front = mp4.moov_offset < media;
    items.add("index", "Index", if front { "At the start" } else { "At the end" }, front, "At the start");
    check_edits(&mp4, &mut items);
    let video = mp4.tracks.iter().enumerate().find(|(_, t)| t.kind == TrackKind::Video);
    match video {
        Some((i, track)) => check_video(&mp4, &file, i, track, kind, &mut items),
        None => items.add("videoCodec", "Video codec", "No video", false, "H.264 High"),
    }
    check_audio(mp4.tracks.iter().find(|t| t.kind == TrackKind::Audio), &mut items);
    let seconds = mp4.duration as f64 / f64::from(mp4.timescale.max(1));
    let long = format!("3 to {} seconds", kind.max_seconds());
    items.add("length", "Length", format!("{seconds:.2} s"), (MIN_SECONDS - LENGTH_SLACK..=kind.max_seconds() + LENGTH_SLACK).contains(&seconds), &long);
    let most = format!("{} MB at most", kind.max_bytes() / 1_000_000);
    items.add("fileSize", "File size", format!("{:.1} MB", bytes as f64 / 1e6), bytes <= kind.max_bytes(), &most);
    Ok(Check { kind, passed: items.0.iter().all(|i| i.pass), items: items.0 })
}

/// One edit that shows the track at normal speed and only skips the encoder's start delay changes
/// nothing Instagram would lose by ignoring it.
fn is_harmless(t: &Track) -> bool {
    let [e] = t.edits.as_slice() else { return t.edits.is_empty() };
    let delay = match t.kind {
        TrackKind::Audio => 0.05,
        _ => 0.2,
    };
    e.media_rate == 0x1_0000 && e.media_time >= 0 && e.media_time as f64 <= delay * f64::from(t.timescale)
}

fn check_edits(mp4: &Mp4File, items: &mut Items) {
    let names: Vec<&str> = mp4.tracks.iter().filter(|t| !t.edits.is_empty()).map(|t| if t.kind == TrackKind::Audio { "sound" } else { "picture" }).collect();
    let value = if names.is_empty() { "None".to_string() } else { format!("On {}", names.join(" and ")) };
    items.add("editLists", "Edit lists", value, mp4.tracks.iter().all(is_harmless), "None");
    if !names.is_empty() {
        items.remark("Harmless: they only skip the encoder's start delay");
    }
}

/// What a stream that is tagged as HDR completely is called.
fn hdr_name(info: &NalStreamInfo) -> Option<&'static str> {
    use filmcraft_color::{Matrix, Primaries, Range, Transfer};
    let c = info.hint_color.map_or(info.color, |h| h.0);
    let wide = c.primaries == Primaries::Bt2020 && c.matrix == Matrix::Bt2020Ncl && c.range == Range::Limited;
    match c.transfer {
        Transfer::Hlg if wide => Some("HDR (HLG, BT.2020)"),
        Transfer::Pq if wide => Some("HDR10 (PQ, BT.2020)"),
        _ => None,
    }
}

fn check_video(mp4: &Mp4File, file: &std::fs::File, index: usize, track: &Track, kind: InstagramKind, items: &mut Items) {
    let entry = track.decoded_entry();
    let name = entry.map_or("Unknown", |e| e.codec.name());
    let needed = "H.264 High, or H.265 Main (Main 10 for HDR)";
    let hdr = entry.and_then(|e| NalStreamInfo::from_entry(e)?.ok()).and_then(|i| hdr_name(&i));
    let Some(Ok(info)) = entry.and_then(NalStreamInfo::from_entry) else {
        items.add("videoCodec", "Video codec", name, false, needed);
        return;
    };
    let (codec, good) = match (info.codec, info.profile_idc) {
        (NalCodec::H264, 100) => ("H.264 High".to_string(), true),
        (NalCodec::H264, 66) => ("H.264 Baseline".into(), false),
        (NalCodec::H264, 77) => ("H.264 Main".into(), false),
        (NalCodec::H264, 110) => ("H.264 High 10".into(), false),
        (NalCodec::H264, p) => (format!("H.264, profile {p}"), false),
        (NalCodec::Hevc, 1) => ("H.265 Main".into(), hdr.is_none()),
        (NalCodec::Hevc, 2) => ("H.265 Main 10".into(), hdr.is_some()),
        (NalCodec::Hevc, p) => (format!("H.265, profile {p}"), false),
    };
    items.add("videoCodec", "Video codec", codec, good, needed);

    let size = (info.crop.2, info.crop.3);
    let square = info.par.0 == info.par.1 && track.display_rotation() == Some(0);
    let fits = size == FRAME_SIZE || (kind == InstagramKind::Reel && size == MAX_FRAME_SIZE);
    let sizes = if kind == InstagramKind::Reel { "1080×1920 or 1440×2560" } else { "1080×1920" };
    items.add("frameSize", "Frame size", format!("{}×{}", size.0, size.1), fits && square, sizes);

    let ticks: u64 = track.samples.iter().map(|s| u64::from(s.duration)).sum();
    let seconds = ticks as f64 / f64::from(track.timescale.max(1));
    let fps = if seconds > 0.0 { track.samples.len() as f64 / seconds } else { 0.0 };
    // (the last picture may be held longer)
    let steady = track.samples.windows(3).all(|w| w[0].duration == w[1].duration);
    let rate = if steady { fps_text(fps) } else { format!("{} on average, uneven", fps_text(fps)) };
    let allowed = (*FRAME_RATES.start() - RATE_SLACK..=*FRAME_RATES.end() + RATE_SLACK).contains(&fps);
    items.add("frameRate", "Frame rate", format!("{rate} fps"), steady && allowed, "Steady, 23 to 60 fps");
    if fps < GOOD_FRAME_RATE - RATE_SLACK {
        items.remark("Instagram recommends at least 30 fps");
    }

    let chroma = ["4:0:0", "4:2:0", "4:2:2", "4:4:4"].get(info.chroma_format_idc as usize).copied().unwrap_or("?");
    let scan = if info.interlaced { "interlaced" } else { "progressive" };
    let depth = if hdr.is_some() { 10 } else { 8 };
    let plain = info.chroma_format_idc == 1 && info.bit_depth_luma == depth && info.bit_depth_chroma == depth && !info.interlaced;
    let needed = if hdr.is_some() { "4:2:0, 10-bit, progressive" } else { "4:2:0, 8-bit, progressive" };
    items.add("pixelFormat", "Picture format", format!("{chroma}, {}-bit, {scan}", info.bit_depth_luma), plain, needed);

    let (color, assumed) = info.hint_color.unwrap_or((info.color, info.color_assumed));
    let tagged = !(assumed.matrix || assumed.transfer || assumed.primaries);
    let rec709 = color == filmcraft_color::ColorInfo::REC709;
    let light = entry.and_then(|e| e.video.as_ref()?.content_light).filter(|l| l.0 > 0);
    let value = match (tagged, rec709) {
        (false, _) => "No tags".to_string(),
        _ if hdr.is_some() => match light {
            Some((max, _)) => format!("{}, up to {max} cd/m²", hdr.unwrap_or_default()),
            None => hdr.unwrap_or_default().to_string(),
        },
        (true, true) => "Rec.709".into(),
        (true, false) => format!("{:?} / {:?} / {:?}, {:?} range", color.primaries, color.transfer, color.matrix, color.range),
    };
    items.add("colour", "Colour tags", value, tagged && (rec709 || hdr.is_some()), "Rec.709, or BT.2020 with HLG or PQ for HDR");
    if hdr.is_some() {
        // Meta, "Bringing HDR video to Reels" (2023) and "Enhancing HDR on Instagram for iOS" (2025). The
        // requirements of the API name H.265 for both kinds and say nothing about HDR.
        items.remark(match kind {
            InstagramKind::Reel => "Instagram shows HDR Reels in HDR where the screen can, and makes its own standard version for other screens",
            InstagramKind::Story => "Instagram takes H.265 for Stories, but doesn't say whether Stories are shown in HDR",
        });
    }

    check_gop(mp4, file, index, track, &info, fps, items);
    check_bitrate(track, seconds, items);
}

/// Every group of pictures starts with an IDR picture, and no later picture is shown before it.
fn check_gop(mp4: &Mp4File, file: &std::fs::File, index: usize, track: &Track, info: &NalStreamInfo, fps: f64, items: &mut Items) {
    let keys = track.sync_samples();
    let idr = |n: &u8| if info.codec == NalCodec::H264 { *n == 5 } else { matches!(n, 19 | 20) };
    let clean = keys.iter().all(|&k| mp4.read_sample(file, index, k as usize).is_ok_and(|s| info.nal_types(&s).iter().any(idr)));
    let mut shown_from = i64::MIN;
    let ordered = track.samples.iter().all(|s| {
        if s.is_sync {
            shown_from = s.pts;
        }
        s.pts >= shown_from
    });
    let closed = clean && ordered && keys.first() == Some(&0);
    let ends = keys.iter().skip(1).copied().chain([track.samples.len() as u32]);
    let longest = keys.iter().zip(ends).map(|(a, b)| b - a).max().unwrap_or(0);
    let value = format!("{}, a keyframe every {:.1} s", if closed { "Closed" } else { "Open" }, f64::from(longest) / fps.max(1.0));
    items.add("gop", "Picture groups", value, closed, "Closed groups that start with a full picture");
}

fn check_bitrate(track: &Track, seconds: f64, items: &mut Items) {
    let bits: u64 = track.samples.iter().map(|s| u64::from(s.size) * 8).sum();
    let average = bits as f64 / seconds.max(0.001) / 1e6;
    let mut per_second = vec![0u64; seconds.ceil().max(1.0) as usize];
    for s in &track.samples {
        let at = (s.dts.max(0) / i64::from(track.timescale.max(1))) as usize;
        if let Some(b) = per_second.get_mut(at) {
            *b += u64::from(s.size) * 8;
        }
    }
    let peak = per_second.iter().max().map_or(0.0, |b| *b as f64 / 1e6);
    let limit = f64::from(PEAK_KBPS) / 1000.0;
    let pass = average <= limit && peak <= limit * BITRATE_SLACK;
    items.add("videoBitrate", "Video bitrate", format!("{average:.1} Mbps, {peak:.1} in the busiest second"), pass, "25 Mbps at most");
    if average < f64::from(TARGET_KBPS) / 2000.0 {
        items.remark("Well under the 20 Mbps the presets ask for: normal for a long video or a simple picture");
    }
}

fn check_audio(track: Option<&Track>, items: &mut Items) {
    let Some(track) = track else {
        items.add("audioCodec", "Sound codec", "No sound", true, "");
        items.remark("The file has no sound");
        return;
    };
    let entry = track.decoded_entry();
    let aac = match entry.map(|e| &e.codec) {
        Some(CodecConfig::Aac(a)) => Some(a),
        _ => None,
    };
    let lc = aac.is_some_and(|a| a.object_type == 2);
    let name = if lc { "AAC-LC" } else { entry.map_or("Unknown", |e| e.codec.name()) };
    items.add("audioCodec", "Sound codec", name, lc, "AAC-LC");
    let params = entry.and_then(|e| e.audio.as_ref());
    let rate = aac.map(|a| a.sample_rate).filter(|r| *r > 0).unwrap_or_else(|| params.map_or(0, |p| p.sample_rate as u32));
    items.add("audioRate", "Sample rate", format!("{rate} Hz"), rate == SAMPLE_RATE, "48000 Hz");
    let channels = aac.map(|a| a.channels()).filter(|c| *c > 0).unwrap_or_else(|| params.map_or(0, |p| p.channels));
    let value = match channels {
        1 => "Mono".to_string(),
        2 => "Stereo".into(),
        n => format!("{n} channels"),
    };
    items.add("audioChannels", "Channels", value, matches!(channels, 1 | 2), "Stereo");
    let ticks: u64 = track.samples.iter().map(|s| u64::from(s.duration)).sum();
    let bits: u64 = track.samples.iter().map(|s| u64::from(s.size) * 8).sum();
    let kbps = bits as f64 * f64::from(track.timescale) / ticks.max(1) as f64 / 1000.0;
    items.add("audioBitrate", "Sound bitrate", format!("{kbps:.0} kbps"), kbps <= f64::from(AUDIO_KBPS) * BITRATE_SLACK, "128 kbps at most");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(from: f64, to: f64) -> TimeRange {
        TimeRange::from_bounds(Tick::from_seconds_f64(from), Tick::from_seconds_f64(to))
    }

    #[test]
    fn the_bitrate_follows_the_length_and_the_size_limit() {
        use InstagramKind::{Reel, Story};
        assert_eq!(Story.video_kbps(60.0, 128), 12_805);
        assert_eq!((Story.video_kbps(30.0, 128), Reel.video_kbps(115.0, 128)), (20_000, 20_000));
        assert_eq!(Reel.video_kbps(900.0, 128), 2_458);
        for (kind, length) in [(Story, 60.0), (Reel, 116.0), (Reel, 900.0)] {
            let bits = f64::from(kind.video_kbps(length, 128) + 128) * 1000.0 * length;
            assert!(bits / 8.0 <= kind.max_bytes() as f64 * 0.9701, "{kind:?} {length}");
        }
        let mut s = ExportSettings { instagram: Some(Story), ..Default::default() };
        s.audio.bitrate_kbps = 128;
        s.max_bitrate_kbps = Some(PEAK_KBPS);
        fit_bitrate(&mut s, 1080, 1920, FrameRate::FPS_30, 60.0);
        assert_eq!((s.bitrate_kbps, s.max_bitrate_kbps), (12_805, Some(16_005)), "the peak comes down with the average");
        s.bitrate_kbps = 5_000;
        fit_bitrate(&mut s, 1080, 1920, FrameRate::FPS_30, 60.0);
        assert_eq!(s.bitrate_kbps, 5_000, "a lower bitrate asked for stays");
    }

    #[test]
    fn lengths_and_frame_rates_outside_the_limits_are_refused() {
        use InstagramKind::{Reel, Story};
        let at = |kind, to| problem(kind, FrameRate::FPS_30, seconds(0.0, to));
        assert!(matches!(at(Reel, 2.9), Some(Problem::TooShort { .. })));
        assert_eq!((at(Reel, 3.0), at(Reel, 900.0), at(Story, 60.0)), (None, None, None));
        assert!(matches!(at(Reel, 901.0), Some(Problem::TooLong { .. })));
        assert!(matches!(at(Story, 60.5), Some(Problem::TooLong { .. })));
        assert!(matches!(problem(Reel, FrameRate::FPS_120, seconds(0.0, 10.0)), Some(Problem::FrameRate { .. })));
        assert_eq!(problem(Reel, FrameRate::FPS_23_976, seconds(0.0, 10.0)), None);
        assert!(is_low_frame_rate(FrameRate::FPS_25) && !is_low_frame_rate(FrameRate::FPS_29_97));
    }

    #[test]
    fn a_long_story_is_trimmed_or_split_into_parts_that_join_up() {
        let kind = InstagramKind::Story;
        for rate in [FrameRate::FPS_30, FrameRate::FPS_29_97, FrameRate::FPS_60] {
            let length = |r: TimeRange| {
                let (a, b) = frame_span(rate, r);
                (b - a) as f64 / rate.as_f64()
            };
            let whole = seconds(1.01, 1.01 + 151.0);
            assert!((59.9..=60.0).contains(&length(trimmed(kind, rate, whole))));
            // 121 s: the last part would be 1 s, too short for Instagram
            for (to, count) in [(95.0, 2), (121.0, 3), (151.0, 3), (180.0, 3)] {
                let range = seconds(0.0, to);
                let parts = split(kind, rate, range);
                assert_eq!(parts.len(), count, "{to} s at {rate:?}");
                assert!(parts.iter().all(|p| (3.0..=60.0).contains(&length(*p))), "{parts:?}");
                let spans: Vec<_> = parts.iter().map(|p| frame_span(rate, *p)).collect();
                assert!(spans.windows(2).all(|w| w[0].1 == w[1].0), "{spans:?}");
                let (first, end) = frame_span(rate, range);
                assert!(spans[0].0 == first && (0..=count as i64).contains(&(end - spans[count - 1].1)), "{spans:?} of {first}..{end}");
            }
        }
    }
}
