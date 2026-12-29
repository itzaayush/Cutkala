//! 360° clips (`sphere.*`): the view a clip shows of its footage ([`filmcraft_project::sphere`]), what it
//! holds on to, following a subject, and hiding the seam between the lenses.
//!
//! The seam is measured once for each recording, in the background ([`poll`] starts it for whatever
//! 360° footage the project has), and kept beside the media cache.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_geom::Vec2;
use filmcraft_media::FrameRequest;
use filmcraft_project::{
    ClipId, EffectInstance, Interpolation, ItemId, Label, Marker, MarkerId, MarkerKind, MediaRef, ParamValue, Project, TrackItem, TrackKind, sphere,
};
use filmcraft_sphere::stitch::{COLUMNS, Column, measure};
use filmcraft_sphere::{Layout, Look, Quat, Rig, Sphere, Steady, Stitch, Vec3, View, follow};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, clip_p, f64_p, has_seq, item_p, parse_interpolation, str_p, time_p};
use crate::{EngineError, Result, Session};

/// Moments of a recording its seam is measured on, and the size of a lens's picture for it.
const MOMENTS: usize = 6;
const MEASURED_SIDE: usize = 960;
/// Turns of a camera its gyro's axes are found with, and the size of a lens's picture for it.
const TURNS: usize = 8;
const TURN_SIDE: usize = 480;
/// Width of the equirect pictures a subject is followed on, and about how many a second.
const FOLLOWED_WIDTH: usize = 1024;
const FOLLOWED_RATE: f64 = 30.0;
/// Width of what is followed around the given point, as a share of the frame's.
const SUBJECT: f64 = 0.2;

const LOOKS: [(&str, Look); 5] =
    [("flat", Look::Flat), ("wide", Look::Wide), ("ultraWide", Look::UltraWide), ("tinyPlanet", Look::TinyPlanet), ("crystalBall", Look::CrystalBall)];
/// In the order of the effect's choices.
const MODES: [(&str, Steady); 4] = [("off", Steady::Off), ("smooth", Steady::Smooth), ("horizon", Steady::Horizon), ("locked", Steady::Locked)];

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a job leaves for [`poll`].
type Slot<T> = Arc<Mutex<Option<T>>>;

/// Seams known and being measured, and subjects being followed.
#[derive(Default)]
pub(crate) struct State {
    /// The file whose seam each item has, or is getting.
    known: BTreeMap<ItemId, String>,
    /// The project whose footage was looked through last.
    seen: std::sync::Weak<Project>,
    seams: Vec<PendingSeam>,
    follows: Vec<PendingFollow>,
    /// Where on the timeline the subject last followed in a clip was lost.
    lost: BTreeMap<ClipId, Tick>,
    changes: u64,
}

struct PendingSeam {
    job: u64,
    item: ItemId,
    file: String,
    epoch: u64,
    cache: Option<PathBuf>,
    stitch: Slot<Stitch>,
}

/// Seconds of the clip's own time and the view then, and where the subject was lost, on the timeline.
type Followed = (Vec<(f64, View)>, Option<Tick>);

struct PendingFollow {
    job: u64,
    seq: ItemId,
    clip: ClipId,
    epoch: u64,
    /// The clip's own times that the views go between.
    range: (Tick, Tick),
    found: Slot<Followed>,
}

impl State {
    pub(crate) fn busy(&self) -> bool {
        !self.seams.is_empty() || !self.follows.is_empty()
    }
    /// How often a seam was found, or other copies of the footage were read, since the start: pictures made
    /// before are out of date.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: has_seq, run, journal, named: NamedKeys::NONE };
    vec![
        spec("sphere.info", "360 View Info", r#"{"clip":id?,"time":ticks?}"#, info, false),
        spec(
            "sphere.setView",
            "360 View",
            r#"{"clip":id?,"pan":deg?,"tilt":deg?,"roll":deg?,"fov":deg?,"curve":0..100?,"look":"flat|wide|ultraWide|tinyPlanet|crystalBall"?,"time":ticks?,"keyframe":bool=false,"interp":"linear|bezier|…"?,"merge":str?,"begin":bool?}"#,
            set_view,
            true,
        ),
        spec(
            "sphere.addKeyframe",
            "Add View Keyframe",
            r#"{"clip":id?,"time":ticks?,"interp":"linear|bezier|autoBezier|continuousBezier|hold|easeIn|easeOut"?}"#,
            add_keyframe,
            true,
        ),
        spec("sphere.removeKeyframe", "Remove View Keyframe", r#"{"clip":id?,"time":ticks?,"all":bool=false}"#, remove_keyframe, true),
        spec("sphere.setSteady", "Steady 360 View", r#"{"clip":id?,"mode":"off|smooth|horizon|locked"?,"strength":0..100?,"merge":str?}"#, set_steady, true),
        spec("sphere.follow", "Follow Subject", r#"{"clip":id?,"at":[x,y],"size":0..1=0.2,"from":ticks?,"to":ticks?,"wait":bool=false}"#, follow_subject, true),
        CommandSpec { enabled: always, ..spec("sphere.measureSeam", "Measure Seam", r#"{"item":id,"wait":bool=false}"#, measure_seam, false) },
    ]
}

// ---------------------------------------------------------------- the view

/// The clip `p` names, or the first selected one with a 360° view.
fn target(s: &Session, p: &Value, cmd: &str) -> Result<ClipId> {
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let has = |c: &ClipId| seq.find_item(*c).is_some_and(|(_, it)| sphere::reframe_of(it).is_some());
    match clip_p(p, "clip") {
        Some(c) if has(&c) => Ok(c),
        Some(_) => Err(bad(cmd, "the clip has no 360 View")),
        None => s.state.selection.iter().copied().find(has).ok_or_else(|| bad(cmd, "select a clip with a 360 View")),
    }
}

/// The clip's own time at `at`, within the clip.
fn clip_time(it: &TrackItem, at: Tick) -> Tick {
    it.effect_time_at(at.clamp(it.start, (it.end() - Tick(1)).max(it.start)))
}

/// The view `clip` has at timeline `t`. None for a clip without one.
pub fn view_at(s: &Session, clip: ClipId, t: Tick) -> Option<View> {
    let (_, it) = s.active_sequence()?.find_item(clip)?;
    Some(sphere::view_at(sphere::reframe_of(it)?, clip_time(it, t)))
}

/// Change the view effect of `clip` at timeline `at`: `f` gets it with the clip's own time.
fn edit_view<R>(s: &mut Session, clip: ClipId, at: Tick, label: &str, merge: Option<&str>, f: impl FnOnce(&mut EffectInstance, Tick) -> R) -> Result<R> {
    s.edit_sequence_as(label, merge, |q, _, _| {
        let (_, it) = q.find_item_mut(clip).ok_or(filmcraft_edit::EditError::NoItem(clip))?;
        let t = clip_time(it, at);
        let e = it.effect_mut(sphere::REFRAME).ok_or_else(|| bad("sphere", "the clip has no 360 View"))?;
        Ok(f(e, t))
    })
}

fn view_json(v: &View) -> Value {
    json!({"pan": v.pan, "tilt": v.tilt, "roll": v.roll, "fov": v.fov, "curve": v.curve * 100.0})
}

/// An interpolation's name in commands.
fn interp_name(i: Interpolation) -> &'static str {
    match i {
        Interpolation::Linear => "linear",
        Interpolation::Hold => "hold",
        Interpolation::Bezier => "bezier",
        Interpolation::AutoBezier => "autoBezier",
        Interpolation::ContinuousBezier => "continuousBezier",
        Interpolation::EaseIn => "easeIn",
        Interpolation::EaseOut => "easeOut",
    }
}

fn running(s: &Session, job: u64) -> bool {
    s.jobs.iter().any(|j| j.id == job && !j.progress.finished.load(Ordering::Relaxed))
}

fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = target(s, p, "sphere.info")?;
    describe(s, clip, time_p(s, p, "").unwrap_or(s.playhead()))
}

/// What `sphere.info` says about `clip` at timeline `at`.
pub fn describe(s: &Session, clip: ClipId, at: Tick) -> Result<Value> {
    const CMD: &str = "sphere.info";
    let (_, it) = s.active_sequence().and_then(|q| q.find_item(clip)).ok_or(EngineError::NoSequence)?;
    let e = sphere::reframe_of(it).ok_or_else(|| bad(CMD, "the clip has no 360 View"))?;
    let t = clip_time(it, at);
    let view = sphere::view_at(e, t);
    let (steady, strength) = sphere::steady_of(e);
    let (root, m, _) = s.project.resolve_media(it.item).ok_or_else(|| bad(CMD, "the clip shows no footage"))?;
    let keys = e.param("pan").map(|p| p.keyframes.as_slice()).unwrap_or_default();
    let keyframes: Vec<Value> = keys
        .iter()
        .map(|k| {
            let time = crate::sequence_tools::timeline_time_of(it, k.time).map(|t| t.0);
            json!({"time": time, "clipTime": k.time.0, "interp": interp_name(k.interp), "view": view_json(&sphere::view_at(e, k.time))})
        })
        .collect();
    let gyro = s.source(it.item).and_then(|src| src.sphere()).is_some_and(|s| s.attitude.as_ref().is_some_and(filmcraft_sphere::Attitude::usable));
    let numbers = |v: &View| [v.pan, v.tilt, v.roll, v.fov, v.curve];
    let same = |look: Look| numbers(&look.applied(view)).iter().zip(numbers(&view)).all(|(a, b)| (a - b).abs() < 1e-6);
    Ok(json!({
        "clip": clip.0,
        "item": root.0,
        "layout": layout_name(m.interpret.sphere),
        "view": view_json(&view),
        "maxFov": view.max_fov(),
        "look": LOOKS.iter().find(|(_, l)| same(*l)).map(|l| l.0),
        "keyframes": keyframes,
        "atKeyframe": has_keyframe(e, t),
        "steady": {"mode": MODES.iter().find(|m| m.1 == steady).map(|m| m.0), "strength": strength * 100.0, "available": gyro},
        "seam": {
            "softness": e.f64_at("seam_softness", t),
            "distance": e.f64_at("seam_distance", t),
            "measured": s.media.stitch(root).is_some_and(|s| s.measured),
            "job": s.sphere.seams.iter().find(|j| j.item == root && running(s, j.job)).map(|j| j.job),
        },
        "lostAt": s.sphere.lost.get(&clip).map(|t| t.0),
        "followJob": s.sphere.follows.iter().find(|j| j.clip == clip && running(s, j.job)).map(|j| j.job),
    }))
}

fn set_view(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sphere.setView";
    let clip = target(s, p, CMD)?;
    let look = match str_p(p, "look") {
        Some(name) => Some(LOOKS.iter().find(|l| l.0 == name).ok_or_else(|| bad(CMD, format!("unknown look `{name}`")))?.1),
        None => None,
    };
    let numbers = ["pan", "tilt", "roll", "fov", "curve"].map(|k| f64_p(p, k).filter(|v| v.is_finite()));
    if look.is_none() && numbers.iter().all(Option::is_none) {
        return Err(bad(CMD, "need a `look`, `pan`, `tilt`, `roll`, `fov` or `curve`"));
    }
    let at = time_p(s, p, "").unwrap_or(s.playhead());
    let key = bool_p(p, "keyframe").unwrap_or(false);
    let interp = str_p(p, "interp").map(parse_interpolation);
    if bool_p(p, "begin").unwrap_or(false) {
        s.history.merge_key = None;
    }
    let merge = str_p(p, "merge").map(|k| format!("sphere.setView:{}:{k}", clip.0));
    let view = edit_view(s, clip, at, "360 View", merge.as_deref(), |e, t| {
        let now = sphere::view_at(e, t);
        let now = look.map_or(now, |l| l.applied(now));
        let [pan, tilt, roll, fov, curve] = numbers;
        let view = View {
            pan: pan.unwrap_or(now.pan),
            tilt: tilt.unwrap_or(now.tilt),
            roll: roll.unwrap_or(now.roll),
            fov: fov.unwrap_or(now.fov),
            curve: curve.map_or(now.curve, |c| c / 100.0),
        }
        .clamped();
        let new = !has_keyframe(e, t);
        sphere::set_view(e, t, &view, key);
        if let Some(interp) = interp.filter(|_| new) {
            ease_keyframe(e, t, interp);
        }
        view
    })?;
    Ok(json!({"clip": clip.0, "view": view_json(&view)}))
}

fn has_keyframe(e: &EffectInstance, t: Tick) -> bool {
    e.param("pan").is_some_and(|p| p.keyframes.iter().any(|k| k.time == t))
}

/// Set how the view's keyframe at `t` goes on to the next one.
fn ease_keyframe(e: &mut EffectInstance, t: Tick, interp: Interpolation) {
    for id in sphere::VIEW_PARAMS {
        for k in e.param_mut(id).into_iter().flat_map(|p| &mut p.keyframes).filter(|k| k.time == t) {
            k.interp = interp;
        }
    }
}

fn add_keyframe(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = target(s, p, "sphere.addKeyframe")?;
    let at = time_p(s, p, "").unwrap_or(s.playhead());
    let interp = str_p(p, "interp").map(parse_interpolation);
    let view = edit_view(s, clip, at, "Add View Keyframe", None, |e, t| {
        let view = sphere::view_at(e, t);
        sphere::set_view(e, t, &view, true);
        if let Some(interp) = interp {
            ease_keyframe(e, t, interp);
        }
        view
    })?;
    Ok(json!({"clip": clip.0, "view": view_json(&view)}))
}

fn remove_keyframe(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = target(s, p, "sphere.removeKeyframe")?;
    let at = time_p(s, p, "").unwrap_or(s.playhead());
    let all = bool_p(p, "all").unwrap_or(false);
    let removed = edit_view(s, clip, at, "Remove View Keyframe", None, |e, t| {
        let now = sphere::view_at(e, t);
        let count = |e: &EffectInstance| e.param("pan").map_or(0, |p| p.keyframes.len());
        let before = count(e);
        for id in sphere::VIEW_PARAMS {
            let Some(p) = e.param_mut(id) else { continue };
            if all {
                p.keyframes.clear();
            } else {
                p.remove_keyframe_at(t);
            }
        }
        if all && before > 0 {
            sphere::set_view(e, t, &now, false);
        }
        before - count(e)
    })?;
    Ok(json!({"clip": clip.0, "removed": removed}))
}

fn set_steady(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sphere.setSteady";
    let clip = target(s, p, CMD)?;
    let mode = match str_p(p, "mode") {
        Some(name) => Some(MODES.iter().position(|m| m.0 == name).ok_or_else(|| bad(CMD, format!("unknown mode `{name}`")))?),
        None => None,
    };
    let strength = f64_p(p, "strength").map(|v| v.clamp(0.0, 100.0));
    if mode.is_none() && strength.is_none() {
        return Err(bad(CMD, "need a `mode` or a `strength`"));
    }
    let merge = str_p(p, "merge").map(|k| format!("sphere.setSteady:{}:{k}", clip.0));
    let at = s.playhead();
    edit_view(s, clip, at, "Steady 360 View", merge.as_deref(), |e, _| {
        let mode = mode.and_then(|i| u32::try_from(i).ok()).map(ParamValue::Choice);
        for (id, v) in [("steady", mode), ("steadiness", strength.map(ParamValue::Float))] {
            if let Some(v) = v {
                e.params.insert(id.into(), filmcraft_project::Param::new(v));
            }
        }
    })?;
    Ok(json!({"clip": clip.0}))
}

// ---------------------------------------------------------------- following

/// From what the view holds on to at `seconds`, to the camera body.
fn held(sphere: &Sphere, seconds: f64, steady: Steady, strength: f64) -> Quat {
    sphere.body_from_view(&View { pan: 0.0, tilt: 0.0, roll: 0.0, ..View::default() }, seconds, steady, strength)
}

fn follow_subject(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sphere.follow";
    let clip = target(s, p, CMD)?;
    let point = p.get("at").and_then(Value::as_array).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]));
    let at = point.filter(|a| a.iter().all(|v| (0.0..=1.0).contains(v))).ok_or_else(|| bad(CMD, "need `at`: [x, y] of the subject, in shares of the frame"))?;
    let size = f64_p(p, "size").unwrap_or(SUBJECT).clamp(0.01, 1.0);
    let seq_id = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let item = q.find_item(clip).map(|(_, it)| it.clone()).ok_or_else(|| bad(CMD, "no such clip"))?;
    let rate = q.settings.frame_rate;
    let frame = (f64::from(q.settings.width), f64::from(q.settings.height));
    let last = (item.end() - rate.frame_duration()).max(item.start);
    let ticks = |k: &str| p.get(k).and_then(Value::as_i64).map(Tick);
    let from = ticks("from").unwrap_or(s.playhead()).clamp(item.start, last);
    let to = ticks("to").unwrap_or(last).clamp(from, last);
    if s.sphere.follows.iter().any(|j| j.clip == clip && running(s, j.job)) {
        return Err(bad(CMD, "a subject is already being followed in this clip"));
    }
    let e = sphere::reframe_of(&item).cloned().ok_or_else(|| bad(CMD, "the clip has no 360 View"))?;
    let src = s.media.light_source(&s.project, item.item, &*s.services).filter(|src| !src.is_offline_slate());
    let src = src.ok_or_else(|| bad(CMD, "the clip's media is offline"))?;
    let layout = s.project.resolve_media(item.item).and_then(|(_, m, _)| m.interpret.sphere).unwrap_or(Layout::Equirect);
    let step = rate.frame_duration().0.max(1) * (rate.as_f64() / FOLLOWED_RATE).round().max(1.0) as i64;
    let times: Vec<Tick> = (0..=(to - from).0 / step).map(|k| from + Tick(k * step)).collect();
    let ends = (clip_time(&item, from), clip_time(&item, to));
    let range = (ends.0.min(ends.1), ends.0.max(ends.1));
    let id = s.next_job_id();
    let job = crate::Job::new(id, format!("Follow subject in {}", item.name), crate::JobKind::Other);
    let total = times.len() as u64;
    job.progress.total.store(total, Ordering::Relaxed);
    let found: Slot<Followed> = Arc::default();
    let (prog, res, out) = (job.progress.clone(), job.result.clone(), found.clone());
    let run = move || {
        let start = web_time::Instant::now();
        let follow = || -> std::result::Result<Followed, String> {
            let known = src.sphere().filter(|s| s.layout == layout).unwrap_or_else(|| Arc::new(Sphere::new(layout, None, None)));
            let rig = known.rig.unwrap_or_else(Rig::nominal);
            let (steady, strength) = sphere::steady_of(&e);
            let mut tracker: Option<follow::Tracker> = None;
            let (mut path, mut lost): (Vec<(f64, Vec3)>, _) = (Vec::new(), None);
            for (k, t) in times.iter().enumerate() {
                if prog.cancel.load(Ordering::Relaxed) {
                    return Err("stopped".into());
                }
                let (picture, _) = src.video_frame_unturned(FrameRequest::full(item.source_time_at(*t))).map_err(|e| e.to_string())?;
                let seconds = picture.pts.seconds();
                // these pictures hold still while the camera shakes
                let still = held(&known, seconds, Steady::Locked, 1.0);
                let gray = filmcraft_render::sphere::brightness(&picture, layout, &rig, still, FOLLOWED_WIDTH).ok_or("a picture could not be read")?;
                let to_view = held(&known, seconds, steady, strength).inverse() * still;
                let place = match &mut tracker {
                    Some(tracker) => tracker.next(&gray),
                    None => {
                        let view = sphere::view_at(&e, clip_time(&item, *t));
                        let toward = |x: f64, y: f64| view.ray((x - 0.5) * frame.0, (0.5 - y) * frame.1, frame.0, frame.1).normalized();
                        let (middle, edge) = (toward(at[0], at[1]), toward(at[0] + size * 0.5, at[1]));
                        let subject = (to_view.inverse() * view.rotation()).rotate(middle);
                        tracker = Some(follow::Tracker::new(&gray, subject, middle.dot(edge).clamp(-1.0, 1.0).acos()));
                        Some(subject)
                    }
                };
                let Some(place) = place else {
                    lost = Some(*t);
                    break;
                };
                path.push((clip_time(&item, *t).seconds(), to_view.rotate(place)));
                prog.done.store(k as u64 + 1, Ordering::Relaxed);
            }
            path.sort_by(|a, b| a.0.total_cmp(&b.0));
            Ok((follow::views(&path, &sphere::view_at(&e, clip_time(&item, from))), lost))
        };
        let r = follow().map(|f| *lock(&out) = Some(f));
        finish_job(&prog, &res, start, r);
    };
    s.sphere.lost.remove(&clip);
    s.sphere.follows.push(PendingFollow { job: id, seq: seq_id, clip, epoch: s.document_epoch, range, found });
    start_job(s, job, "cutkala-follow", bool_p(p, "wait").unwrap_or(false), run)?;
    Ok(json!({"job": id, "clip": clip.0, "frames": total}))
}

/// Read 360° footage from its light copies while `on` (it plays, or the playhead moves), and from the
/// recordings themselves otherwise.
pub fn use_light_copies(s: &mut Session, on: bool) {
    if s.media.light_sphere() == on {
        return;
    }
    s.media.set_light_sphere(on);
    let has_copy = |it: &filmcraft_project::ProjectItem| it.as_media().is_some_and(|m| m.interpret.sphere.is_some() && m.proxy.is_some() && !m.offline);
    if !s.media.use_proxies() && s.project.items.values().any(has_copy) {
        s.sphere.changes += 1;
    }
}

/// Write the views a finished follow found as the clip's keyframes, in one undo step.
fn write_follow(s: &mut Session, j: &PendingFollow, (views, lost): Followed) -> Result<()> {
    s.edit("Follow Subject", |pr, _| {
        let marker = MarkerId(pr.alloc_id());
        let q = pr.sequence_mut(j.seq).ok_or(EngineError::NoSequence)?;
        let (_, it) = q.find_item_mut(j.clip).ok_or(filmcraft_edit::EditError::NoItem(j.clip))?;
        let e = it.effect_mut(sphere::REFRAME).ok_or_else(|| bad("sphere.follow", "the clip has no 360 View any more"))?;
        for id in sphere::VIEW_PARAMS {
            if let Some(p) = e.param_mut(id) {
                p.keyframes.retain(|k| k.time < j.range.0 || k.time > j.range.1);
            }
        }
        for (t, view) in &views {
            sphere::set_view(e, Tick::from_seconds_f64(*t).clamp(j.range.0, j.range.1), view, true);
        }
        if let Some(start) = lost {
            q.markers.push(Marker {
                url: String::new(),
                author: String::new(),
                custom_color: None,
                id: marker,
                start,
                duration: Tick::ZERO,
                name: "Subject lost".into(),
                comment: String::new(),
                kind: MarkerKind::Comment,
                color: Label::Rose,
            });
            q.markers.sort_by_key(|m| m.start);
        }
        Ok(())
    })
}

// ---------------------------------------------------------------- the seam

/// Publish how a job ended.
fn finish_job(prog: &filmcraft_export::Progress, res: &crate::narration::JobResult, start: web_time::Instant, r: std::result::Result<(), String>) {
    let frames = prog.done.load(Ordering::Relaxed);
    let seconds = start.elapsed().as_secs_f64();
    *lock(&prog.status) = match &r {
        Ok(()) => format!("Done in {seconds:.1}s"),
        Err(e) => e.clone(),
    };
    *lock(res) = Some(r.map(|()| filmcraft_export::Report { frames, seconds, render_fps: frames as f64 / seconds.max(1e-6), ..Default::default() }));
    prog.finished.store(true, Ordering::Release);
}

fn start_job(s: &mut Session, job: crate::Job, name: &str, wait: bool, run: impl FnOnce() + Send + 'static) -> Result<()> {
    let (id, result) = (job.id, job.result.clone());
    let run = crate::export_tools::guard_job(job.progress.clone(), result.clone(), run);
    s.jobs.push(job);
    if !wait && !cfg!(target_arch = "wasm32") {
        return crate::export_tools::spawn_job(s, id, name, run);
    }
    run();
    poll(s);
    match &*lock(&result) {
        Some(Err(e)) => Err(EngineError::Other(e.clone())),
        _ => Ok(()),
    }
}

/// Where the seam of the file `m` names is kept.
fn seam_file(s: &Session, m: &filmcraft_project::MediaClip) -> Option<PathBuf> {
    let of = m.identity?;
    Some(s.media_cache_dir()?.join("Seams").join(format!("{:016x}-{:x}.seam", of.fingerprint, of.size)))
}

const SEAM_HEAD: &[u8] = b"CUTSEAM1";

fn seam_bytes(s: &Stitch) -> Vec<u8> {
    let turns = s.align.iter().flat_map(|q| [q.w, q.x, q.y, q.z]).map(|v| v as f32);
    let columns = s.columns.iter().flat_map(|c| [c.shift, c.seam].into_iter().chain(c.gain.into_iter().flatten()));
    // what the gyro's axes need stands above the first bit
    let state = u8::from(s.measured) | s.axes.map_or(0, |a| (a + 1) << 1);
    let numbers = [f32::from(state)].into_iter().chain(turns).chain(s.falloff.into_iter().flatten()).chain(columns);
    SEAM_HEAD.iter().copied().chain(numbers.flat_map(f32::to_le_bytes)).collect()
}

fn read_seam(bytes: &[u8]) -> Option<Stitch> {
    let v: Vec<f32> = bytes.strip_prefix(SEAM_HEAD)?.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    if v.len() != 15 + COLUMNS * 8 || v.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let turn = |i: usize| Quat::new(f64::from(v[i]), f64::from(v[i + 1]), f64::from(v[i + 2]), f64::from(v[i + 3]));
    let three = |i: usize| [v[i], v[i + 1], v[i + 2]];
    let columns = (0..COLUMNS).map(|c| 15 + c * 8).map(|i| Column { shift: v[i], seam: v[i + 1], gain: [three(i + 2), three(i + 5)] }).collect();
    let state = v[0] as u8;
    Some(Stitch { measured: state & 1 != 0, align: [turn(1), turn(5)], falloff: [three(9), three(12)], axes: (state >> 1).checked_sub(1), columns })
}

fn use_seam(s: &mut Session, item: ItemId, stitch: Stitch) {
    s.media.set_stitch(item, Arc::new(stitch));
    s.sphere.changes += 1;
}

fn measure_seam(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "sphere.measureSeam";
    let item = item_p(p, "item").ok_or_else(|| bad(CMD, "need `item`"))?;
    let (root, m, _) = s.project.resolve_media(item).ok_or_else(|| bad(CMD, "not a media item"))?;
    let MediaRef::File { path } = &m.media else { return Err(bad(CMD, "not a file")) };
    if m.interpret.sphere != Some(Layout::DualFisheye) {
        return Err(bad(CMD, "the footage doesn't have two lenses' pictures"));
    }
    if s.sphere.seams.iter().any(|j| j.item == root && running(s, j.job)) {
        return Err(bad(CMD, "the seam is already being measured"));
    }
    let file = path.clone();
    let job = start_measuring(s, root, file, bool_p(p, "wait").unwrap_or(false))?;
    Ok(json!({"job": job, "item": root.0, "measured": s.media.stitch(root).is_some_and(|s| s.measured)}))
}

fn start_measuring(s: &mut Session, item: ItemId, file: String, wait: bool) -> Result<u64> {
    let found = s.project.item(item).and_then(|it| Some((it.name.clone(), seam_file(s, it.as_media()?))));
    let (name, cache) = found.ok_or_else(|| bad("sphere.measureSeam", "not a media item"))?;
    let id = s.next_job_id();
    let job = crate::Job::new(id, format!("Hide the seam of {name}"), crate::JobKind::Other);
    job.progress.total.store(MOMENTS as u64 + 1, Ordering::Relaxed);
    let stitch: Slot<Stitch> = Arc::default();
    let (prog, res, out) = (job.progress.clone(), job.result.clone(), stitch.clone());
    let (project, media, services) = (s.project.clone(), s.media.clone(), s.services.clone());
    s.sphere.known.insert(item, file.clone());
    let run = move || {
        let start = web_time::Instant::now();
        let measured = || -> std::result::Result<Stitch, String> {
            let src = media.full_res_source(&project, item, &*services).filter(|s| !s.is_offline_slate()).ok_or("the media is offline")?;
            let sphere = src.sphere().filter(|s| s.layout == Layout::DualFisheye).ok_or("the file doesn't describe its lenses")?;
            let length = src.info().duration;
            let mut moments = Vec::new();
            for i in 0..MOMENTS {
                if prog.cancel.load(Ordering::Relaxed) {
                    return Err("stopped".into());
                }
                let at = Tick((length.0 as f64 * (i as f64 + 0.5) / MOMENTS as f64) as i64);
                let (frame, _) = src.video_frame_unturned(FrameRequest::full(at)).map_err(|e| e.to_string())?;
                moments.extend(filmcraft_render::sphere::lens_pair(&frame, MEASURED_SIDE));
                prog.done.store(i as u64 + 1, Ordering::Relaxed);
            }
            let rig = sphere.rig.unwrap_or_else(Rig::nominal);
            let axes = gyro_axes(&*src, &sphere, &rig, &prog)?;
            Ok(Stitch { axes, ..measure(&rig, &moments) })
        };
        let r = filmcraft_media::cancel::with_background(true, measured).map(|m| {
            prog.done.store(MOMENTS as u64 + 1, Ordering::Relaxed);
            *lock(&out) = Some(m);
        });
        finish_job(&prog, &res, start, r);
    };
    s.sphere.seams.push(PendingSeam { job: id, item, file, epoch: s.document_epoch, cache, stitch });
    start_job(s, job, "cutkala-seam", wait, run)?;
    Ok(id)
}

/// How the gyro sits in a camera whose model doesn't tell for sure, from moments in which it turns.
fn gyro_axes(src: &dyn filmcraft_media::MediaSource, sphere: &filmcraft_sphere::Sphere, rig: &Rig, prog: &filmcraft_export::Progress) -> std::result::Result<Option<u8>, String> {
    use filmcraft_sphere::{Axes, axes};
    let Some(a) = sphere.attitude.as_ref().filter(|a| a.axes != Axes::Known && !a.readings.is_empty()) else { return Ok(None) };
    let mut turns = Vec::new();
    for t in axes::moments(a, src.info().duration.seconds(), TURNS) {
        if prog.cancel.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let look = |t: f64| {
            let (frame, _) = src.video_frame_unturned(FrameRequest::full(Tick::from_seconds_f64(t))).ok()?;
            // the time of the picture that is shown then
            Some((frame.pts.seconds(), filmcraft_render::sphere::lens_pair(&frame, TURN_SIDE)?))
        };
        if let (Some(from), Some(to)) = (look(t), look(t + axes::APART)) {
            turns.push(axes::Turn { times: [from.0, to.0], pictures: [from.1, to.1] });
        }
    }
    let found = axes::find(rig, a, &turns);
    log::info!("{}: the gyro's axes: {found:?} from {} turns", src.info().name, turns.len());
    Ok(found)
}

/// Give the project's 360° footage the seams kept beside the media cache, and measure those it lacks, one
/// after the other.
fn look_through(s: &mut Session) {
    if std::ptr::eq(s.sphere.seen.as_ptr(), Arc::as_ptr(&s.project)) || cfg!(target_arch = "wasm32") {
        return;
    }
    let mut footage = Vec::new();
    for it in s.project.items.values() {
        let Some(m) = it.as_media().filter(|m| m.interpret.sphere == Some(Layout::DualFisheye) && !m.offline) else { continue };
        let MediaRef::File { path } = &m.media else { continue };
        if s.sphere.known.get(&it.id) != Some(path) {
            footage.push((it.id, path.clone(), seam_file(s, m)));
        }
    }
    let mut waiting = false;
    for (item, path, cache) in footage {
        if let Some(stitch) = cache.and_then(|f| std::fs::read(f).ok()).and_then(|b| read_seam(&b)) {
            s.sphere.known.insert(item, path);
            use_seam(s, item, stitch);
        } else if !s.sphere.seams.is_empty() {
            waiting = true;
        } else if let Err(e) = start_measuring(s, item, path, false) {
            log::warn!("the seam is not measured: {e}");
        }
    }
    if !waiting {
        s.sphere.seen = Arc::downgrade(&s.project);
    }
}

/// Take what finished jobs found, and start measuring seams that aren't known. Called once per UI frame.
pub(crate) fn poll(s: &mut Session) {
    let epoch = s.document_epoch;
    // finished, and stopped by the user
    let state = |s: &Session, job: u64| {
        let j = s.jobs.iter().find(|j| j.id == job);
        (j.is_none_or(|j| j.progress.finished.load(Ordering::Acquire)), j.is_some_and(|j| j.progress.cancel.load(Ordering::Relaxed)))
    };
    let mut i = 0;
    while let Some(job) = s.sphere.seams.get(i).map(|j| j.job) {
        if !state(s, job).0 {
            i += 1;
            continue;
        }
        let j = s.sphere.seams.remove(i);
        let Some(stitch) = lock(&j.stitch).take() else { continue };
        if let Some(file) = &j.cache {
            let kept = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(file, seam_bytes(&stitch)));
            if let Err(e) = kept {
                log::warn!("the seam is not kept: {}: {e}", file.display());
            }
        }
        if j.epoch == epoch && s.sphere.known.get(&j.item) == Some(&j.file) {
            use_seam(s, j.item, stitch);
        }
    }
    let mut i = 0;
    while let Some(job) = s.sphere.follows.get(i).map(|j| j.job) {
        let (done, stopped) = state(s, job);
        if !done {
            i += 1;
            continue;
        }
        let j = s.sphere.follows.remove(i);
        let Some(found) = lock(&j.found).take().filter(|_| !stopped && j.epoch == epoch) else { continue };
        if let Some(lost) = found.1 {
            s.sphere.lost.insert(j.clip, lost);
        }
        if let Err(e) = write_follow(s, &j, found) {
            s.error_toast("sphere.follow", format!("Follow Subject: {e}"));
        }
    }
    look_through(s);
}

/// A layout's name in commands.
pub(crate) fn layout_name(layout: Option<Layout>) -> &'static str {
    match layout {
        Some(Layout::Equirect) => "equirect",
        Some(Layout::DualFisheye) => "dualFisheye",
        None => "none",
    }
}

/// Take `items`' footage as covering the sphere as `layout` says, or as flat. Its clips get a view that
/// fills the frame; clips of footage that is flat again lose theirs.
pub(crate) fn interpret(p: &mut Project, items: &[ItemId], layout: Option<Layout>) {
    for i in items {
        if let Some(m) = p.item_mut(*i).and_then(|it| it.as_media_mut()) {
            m.interpret.sphere = layout;
        }
    }
    let shows: BTreeSet<ItemId> = p.items.keys().copied().filter(|i| p.resolve_media(*i).is_some_and(|(root, ..)| items.contains(&root))).collect();
    let sizes: std::collections::BTreeMap<ItemId, (u32, u32)> = shows.iter().filter_map(|i| Some((*i, p.source_size(*i)?))).collect();
    for item in p.items.values_mut() {
        let Some(seq) = item.as_sequence_mut() else { continue };
        let frame = (seq.settings.width, seq.settings.height);
        for clip in seq.all_tracks_mut().filter(|t| t.kind == TrackKind::Video).flat_map(|t| &mut t.items).filter(|c| shows.contains(&c.item)) {
            let has = clip.effects.iter().any(|e| e.effect == sphere::REFRAME);
            if has == layout.is_some() {
                continue;
            }
            let size = if layout.is_some() {
                let Some(def) = filmcraft_project::find_effect(sphere::REFRAME) else { continue };
                let first = clip.effects.iter().position(|e| e.def().is_some_and(|d| !d.intrinsic)).unwrap_or(clip.effects.len());
                clip.effects.insert(first, def.instance());
                clip.scale_to_frame = false;
                frame
            } else {
                clip.effects.retain(|e| e.effect != sphere::REFRAME);
                sizes.get(&clip.item).copied().unwrap_or(frame)
            };
            // Motion starts over: the picture it moves has another size
            if let Some(motion) = clip.effect_mut("motion") {
                let half = |s: (u32, u32)| ParamValue::Vec2(Vec2::new(f64::from(s.0) / 2.0, f64::from(s.1) / 2.0));
                for (id, v) in [("anchor", half(size)), ("position", half(frame)), ("scale", ParamValue::Float(100.0))] {
                    motion.params.insert(id.into(), filmcraft_project::Param::new(v));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "sphere_tests.rs"]
mod tests;
