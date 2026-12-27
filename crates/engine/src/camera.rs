//! The camera a clip comes from, the colour mode it was recorded in, and the LUT for that camera.
//!
//! DJI cameras write a metadata track (`djmd`) whose first sample describes the recording: the
//! product's name and the colour mode picked on the camera. It is a protocol buffer message; the
//! field numbers are those published by Gyroflow's telemetry-parser (Osmo 360) and ExifTool (Osmo
//! Action 6). Phones name themselves in the file's own metadata.
//!
//! Log footage looks flat until it gets its LUT. The one picked for a camera is kept beside the
//! preferences ([`set_lut`]), and clips that camera records in that mode then come into sequences
//! with it ([`filmcraft_project::CAMERA_LUT`]). A camera seen for the first time is put to the
//! user as a [`Question`].

use std::collections::BTreeSet;
use std::path::PathBuf;

use filmcraft_isobmff::{ByteSource, Mp4File};
use filmcraft_project::{CAMERA_LUT, ItemId, ParamValue, Project, TrackKind};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, item_p, str_p};
use crate::{Result, Session};

/// Item metadata: the camera's name and the colour mode it recorded in.
pub const CAMERA: &str = "Camera";
pub const COLOUR_MODE: &str = "Color Mode";

/// The modes that need a LUT.
const LOG_MODES: [&str; 3] = ["D-Log M", "D-Log", "D-Log2"];

/// What a file says about the camera that recorded it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CameraInfo {
    pub maker: Option<String>,
    pub model: Option<String>,
    pub colour_mode: Option<&'static str>,
}

/// A camera whose log footage was imported and that has no LUT yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub camera: String,
    pub colour_mode: String,
}

impl CameraInfo {
    /// The camera's name with its maker, once.
    pub fn name(&self) -> Option<String> {
        let model = self.model.as_deref()?;
        Some(match self.maker.as_deref() {
            Some(maker) if !model.to_lowercase().starts_with(&maker.to_lowercase()) => format!("{maker} {model}"),
            _ => model.to_string(),
        })
    }

    /// What goes into the item's metadata, where the Project panel shows and finds it.
    pub(crate) fn tags(&self) -> impl Iterator<Item = (&'static str, String)> {
        [(CAMERA, self.name()), (COLOUR_MODE, self.colour_mode.map(str::to_string))].into_iter().filter_map(|(k, v)| Some((k, v?)))
    }
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec = |id, label, menu, params, enabled, run, journal| CommandSpec { id, label, menu, shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec("media.cameraInfo", "Camera Info", &[], r#"{"item":id}"#, always, camera_info, false),
        spec(
            "media.setCameraLut",
            "Camera LUT…",
            &["Clip", "Modify"],
            r#"{"items":[id]?,"camera":str?,"colourMode":str?,"path":str|""}"#,
            always,
            set_camera_lut,
            true,
        ),
    ]
}

struct Source(filmcraft_media::SharedReader);

impl ByteSource for Source {
    fn len(&self) -> u64 {
        self.0.len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.0.read_at(offset, buf)
    }
}

/// What the movie at `path` says about its camera. None when it is no MP4 / MOV or says nothing.
pub(crate) fn read(s: &Session, path: &str) -> Option<CameraInfo> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    if !["mp4", "mov", "m4v", "osv", "lrf"].contains(&ext.as_str()) {
        return None;
    }
    read_from(&Source(s.services.reader(path)?.ok()?))
}

fn read_from<S: ByteSource>(src: &S) -> Option<CameraInfo> {
    let file = filmcraft_isobmff::open(src).ok()?;
    dji(&file, src).or_else(|| named(&file)).filter(|c| *c != CameraInfo::default())
}

/// The maker and model a phone or camera puts into the file's metadata.
fn named(file: &Mp4File) -> Option<CameraInfo> {
    let get = |keys: [&str; 3]| keys.iter().find_map(|k| file.metadata.get(k)).map(|v| v.trim_end_matches('\0').trim().to_string()).filter(|v| !v.is_empty());
    let maker = get(["com.apple.quicktime.make", "com.android.manufacturer", "\u{a9}mak"]);
    let model = get(["com.apple.quicktime.model", "com.android.model", "\u{a9}mod"]);
    (maker.is_some() || model.is_some()).then_some(CameraInfo { maker, model, colour_mode: None })
}

fn dji<S: ByteSource>(file: &Mp4File, src: &S) -> Option<CameraInfo> {
    let track = file.tracks.iter().position(|t| t.entries.first().is_some_and(|e| &e.format.0 == b"djmd"))?;
    // the first sample alone describes the clip; it is a few kilobytes
    if file.tracks[track].samples.first()?.size > 1 << 20 {
        return None;
    }
    dji_clip(&file.read_sample(src, track, 0).ok()?)
}

/// `ProductMeta { clip_meta = 1, stream_meta = 2 }`: the product's name is
/// `clip_meta.clip_meta_header.product_name` (1, 1, 10), the layout's own name (1, 1, 1).
fn dji_clip(message: &[u8]) -> Option<CameraInfo> {
    let string = |path: &[u64]| match field(message, path) {
        Some(Field::Bytes(b)) => Some(String::from_utf8_lossy(b).trim_end_matches('\0').trim().to_string()).filter(|v| !v.is_empty()),
        _ => None,
    };
    let layout = string(&[1, 1, 1]).unwrap_or_default().to_lowercase();
    // `ColorMode { color_mode = 1 }`: in the stream's description on Osmo cameras, one level deeper on the Avata 360
    let mode: &[u64] = if ["ac20", "oq10"].iter().any(|l| layout.contains(l)) {
        &[2, 4]
    } else if layout.contains("wa530") {
        &[2, 2, 4]
    } else {
        &[]
    };
    let colour_mode = match field(message, mode) {
        // a value of 0, the camera's normal colour, is left out of the message
        Some(Field::Bytes(m)) => match field(m, &[1]) {
            Some(Field::Number(2)) => Some("D-Log"),
            Some(Field::Number(19)) => Some("D-Log M"),
            Some(Field::Number(22)) => Some("D-Log2"),
            Some(Field::Number(9)) => Some("HLG"),
            _ => Some("Normal"),
        },
        _ => None,
    };
    let model = string(&[1, 1, 10]).map(|m| m.strip_prefix("DJI ").map_or(m.clone(), str::to_string));
    Some(CameraInfo { maker: Some("DJI".into()), model, colour_mode })
}

/// A field of a protocol buffer message.
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The field at `path`, a field number for each message on the way.
fn field<'a>(message: &'a [u8], path: &[u64]) -> Option<Field<'a>> {
    let (first, rest) = path.split_first()?;
    let mut left = message;
    while !left.is_empty() {
        let key = varint(&mut left)?;
        let value = match key & 7 {
            0 => Some(Field::Number(varint(&mut left)?)),
            2 => {
                let n = usize::try_from(varint(&mut left)?).ok()?;
                let (bytes, after) = left.split_at_checked(n)?;
                left = after;
                Some(Field::Bytes(bytes))
            }
            fixed @ (1 | 5) => {
                left = left.get(if fixed == 1 { 8 } else { 4 }..)?;
                None
            }
            _ => return None,
        };
        if key >> 3 == *first {
            return match value {
                Some(Field::Bytes(inner)) if !rest.is_empty() => field(inner, rest),
                found if rest.is_empty() => found,
                _ => None,
            };
        }
    }
    None
}

fn varint(left: &mut &[u8]) -> Option<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = left.split_first()?;
        *left = rest;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The key a camera's LUT is remembered under, when footage in this mode needs one.
fn profile(camera: &str, colour_mode: &str) -> Option<String> {
    LOG_MODES.contains(&colour_mode).then(|| format!("{camera} {colour_mode}"))
}

fn profile_of(project: &Project, item: ItemId) -> Option<String> {
    let m = &project.item(item)?.metadata;
    profile(m.get(CAMERA)?, m.get(COLOUR_MODE)?)
}

/// The LUT remembered for footage from `camera`, read for import: its text joins the project. A
/// log mode without an answer yet is put to the user, and so is one whose LUT is gone.
pub(crate) fn lut_for(s: &mut Session, camera: &CameraInfo) -> Option<crate::color::LutFile> {
    let (name, mode) = (camera.name()?, camera.colour_mode?);
    let key = profile(&name, mode)?;
    let known = s.prefs.media.camera_luts.get(&key).cloned();
    // an empty answer: this camera's footage stays as it is
    if known.as_deref() == Some("") {
        return None;
    }
    if let Some(path) = known {
        match crate::color::read_lut(&path, None) {
            Ok(lut) => return Some(lut),
            Err(e) => log::warn!("the LUT of {key} cannot be used: {e}"),
        }
    }
    let question = Question { camera: name, colour_mode: mode.into() };
    if !s.state.camera_questions.contains(&question) {
        s.state.camera_questions.push(question);
    }
    None
}

fn camera_info(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "media.cameraInfo";
    let item = item_p(p, "item").ok_or_else(|| bad(CMD, "need `item`"))?;
    let (root, clip, _) = s.project.resolve_media(item).ok_or_else(|| bad(CMD, "not a media item"))?;
    let camera = match &clip.media {
        filmcraft_project::MediaRef::File { path } => read(s, path).unwrap_or_default(),
        filmcraft_project::MediaRef::Generator(_) => CameraInfo::default(),
    };
    let tagged = clip.info.video.as_ref().and_then(|v| match v.color.transfer {
        filmcraft_color::Transfer::Hlg => Some("HLG"),
        filmcraft_color::Transfer::Pq => Some("PQ"),
        _ => None,
    });
    let lut = profile_of(&s.project, root).and_then(|k| s.prefs.media.camera_luts.get(&k)).filter(|p| !p.is_empty());
    Ok(json!({"maker": camera.maker, "model": camera.model, "colourMode": camera.colour_mode.or(tagged), "lut": lut}))
}

/// The cameras (and modes) of the project's log footage.
fn log_cameras(project: &Project) -> BTreeSet<String> {
    project.items.keys().filter_map(|i| profile_of(project, *i)).collect()
}

/// Whether there is a camera to pick a LUT for from the menu.
pub fn has_log_footage(s: &Session) -> std::result::Result<(), String> {
    if log_cameras(&s.project).is_empty() { Err("the project has no footage that says it was recorded in D-Log".into()) } else { Ok(()) }
}

fn set_camera_lut(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "media.setCameraLut";
    let path = str_p(p, "path").ok_or_else(|| bad(CMD, "need `path` (\"\" leaves the camera's footage as it is)"))?.to_string();
    let key = match (str_p(p, "camera"), str_p(p, "colourMode")) {
        (Some(camera), Some(mode)) => profile(camera, mode).ok_or_else(|| bad(CMD, format!("`{mode}` is not a log mode")))?,
        // the camera of the given or selected footage, or the only one there is
        _ => match crate::color::footage_targets(s, p).into_iter().find_map(|i| profile_of(&s.project, i)) {
            Some(key) => key,
            None => {
                let mut cameras = log_cameras(&s.project).into_iter();
                match (cameras.next(), cameras.next()) {
                    (Some(only), None) => only,
                    _ => return Err(bad(CMD, "select footage from the camera the LUT is for")),
                }
            }
        },
    };
    let clips = set_lut(s, &key, &path)?;
    Ok(json!({"camera": key, "lut": s.prefs.media.camera_luts.get(&key), "clips": clips}))
}

/// Remember the LUT at `path` for `key` (empty: none, and stop asking), and give it to the
/// project's footage from that camera: the clips made of it from now on, and those in sequences
/// that have no Color Grading yet or still the camera's previous LUT. Returns how many changed.
fn set_lut(s: &mut Session, key: &str, path: &str) -> Result<usize> {
    let lut = if path.is_empty() { None } else { Some(crate::color::read_lut(path, Some(key))?) };
    let kept = if lut.is_some() { keep(s, key, path)? } else { String::new() };
    let mut prefs = s.prefs.clone();
    prefs.media.camera_luts.insert(key.to_string(), kept);
    s.set_prefs(prefs).map_err(|e| bad("media.setCameraLut", format!("the preferences could not be saved: {e}")))?;
    s.state.camera_questions.retain(|q| profile(&q.camera, &q.colour_mode).as_deref() != Some(key));

    let footage: Vec<ItemId> = s.project.items.keys().copied().filter(|i| profile_of(&s.project, *i).as_deref() == Some(key)).collect();
    if footage.is_empty() {
        return Ok(0);
    }
    s.edit("Camera LUT", |project, _| {
        let new = lut.map(|l| crate::color::add_lut(project, l));
        let mut old = Vec::new();
        for i in &footage {
            let Some(it) = project.item_mut(*i) else { continue };
            old.extend(match &new {
                Some(r) => it.metadata.insert(CAMERA_LUT.into(), r.clone()),
                None => it.metadata.remove(CAMERA_LUT),
            });
        }
        let used: BTreeSet<ItemId> =
            project.items.keys().copied().filter(|i| project.resolve_media(*i).is_some_and(|(root, ..)| footage.contains(&root))).collect();
        let mut changed = 0;
        for item in project.items.values_mut() {
            let Some(seq) = item.as_sequence_mut() else { continue };
            for clip in seq.all_tracks_mut().filter(|t| t.kind == TrackKind::Video).flat_map(|t| &mut t.items).filter(|c| used.contains(&c.item)) {
                let grade = clip.effects.iter_mut().find(|e| e.effect == "lumetri");
                match (grade, &new) {
                    (None, Some(r)) => clip.effects.extend(filmcraft_project::camera_grade(r)),
                    (Some(grade), _) => {
                        let Some(slot) = grade.param_mut("input_lut") else { continue };
                        if !matches!(&slot.value, ParamValue::Text(t) if old.contains(t)) {
                            continue;
                        }
                        slot.value = ParamValue::Text(new.clone().unwrap_or_default());
                    }
                    (None, None) => continue,
                }
                changed += 1;
            }
        }
        Ok(changed)
    })
}

/// A copy of the LUT beside the preferences, so that it outlives the downloads folder. Without
/// preferences on disk the file itself is remembered.
fn keep(s: &Session, key: &str, path: &str) -> Result<String> {
    let Some(folder) = s.prefs_path.as_ref().and_then(|p| p.parent()).map(|d| d.join("Camera LUTs")) else { return Ok(path.to_string()) };
    let name: String = key.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
    let ext = path.rsplit('.').next().unwrap_or("cube").to_ascii_lowercase();
    let to: PathBuf = folder.join(format!("{name}.{ext}"));
    if to.as_path() != std::path::Path::new(path) {
        std::fs::create_dir_all(&folder).and_then(|()| std::fs::copy(path, &to)).map_err(|e| bad("media.setCameraLut", format!("{}: {e}", to.display())))?;
    }
    Ok(to.to_string_lossy().into_owned())
}

#[cfg(test)]
#[path = "camera_tests.rs"]
mod tests;
