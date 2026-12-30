//! What a clip does to its own picture first (`picture.*`): Steady and Remove Background
//! ([`filmcraft_project::picture`]).
//!
//! Both go by something found once for a file and good for every clip of it: how the camera moved
//! ([`filmcraft_render::steady::Motion`]), and who is in front ([`Mask`]s). A file's time is cut into parts;
//! a part is found by the job [`poll`] starts, or by whoever writes a picture out and can't go on without it,
//! and kept beside the media cache. A picture on a monitor doesn't wait: it shows the clip as it is until the
//! part is there.

mod store;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use craft_asr::transcribe::models::{ModelFile, ModelInfo};
use filmcraft_project::picture::{BACKGROUND, STEADY, background_of, steady_of};
use filmcraft_project::{ClipId, EffectInstance, ItemKind, Param, ParamValue, Project, Sequence, TrackItem};
use filmcraft_render::matte::{self, Maker, Subject};
use filmcraft_render::steady::{Amount, Plan};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, clip_p, f64_p, has_seq, str_p};
use crate::media_pool::MediaPool;
use crate::{EngineError, Result, Session};

pub(crate) use store::{File, Store};
use store::{Found, What};

const AMOUNTS: [(&str, Amount); 4] = [("light", Amount::Light), ("normal", Amount::Normal), ("strong", Amount::Strong), ("locked", Amount::Locked)];
/// In the order of the effect's choices.
const SHOWN: [&str; 3] = ["transparent", "blur", "color"];
/// How far around a clip the camera's motion counts for its path.
const AROUND: Tick = Tick(2 * filmcraft_time::TICKS_PER_SECOND);

/// MODNet (Ke et al., AAAI 2022): code, models and demos are Apache-2.0, as is this copy with half precision
/// numbers.
pub static PERSON_MODEL: ModelInfo = ModelInfo {
    id: "modnet",
    name: "MODNet (finds people)",
    multilingual: false,
    description: "Finds the person in a picture, for Remove Background",
    license: "Apache-2.0",
    license_url: "https://github.com/ZHKKKe/MODNet#license",
    author: "ZHKKKe",
    source: "https://huggingface.co/Xenova/modnet",
    repo: "Xenova/modnet",
    revision: "fa2fa546052fba4c08921230a26cc69a333fca12",
    files: &[ModelFile {
        name: "model_fp16.onnx",
        url: "https://huggingface.co/Xenova/modnet/resolve/fa2fa546052fba4c08921230a26cc69a333fca12/onnx/model_fp16.onnx",
        sha256: "25f165da9bfd30830a575f1f0490f1acd995975cb349bc02f3d79332e1fe5cf6",
        size: 12_984_781,
    }],
};

/// Where the model is or would be.
fn models_dir() -> Option<PathBuf> {
    crate::transcript::models_dir()
}

pub fn model_installed() -> bool {
    models_dir().is_some_and(|d| crate::speech_models::present(&d, &PERSON_MODEL).1)
}

/// What finds on this computer what `item` keeps, and the model it reads. `Err`: what is missing.
fn maker(item: &TrackItem) -> std::result::Result<(Maker, Option<PathBuf>), Missing> {
    let objects = background_of(item).is_some_and(|(e, _)| filmcraft_project::picture::keeps_objects(e));
    let mut makers = matte::registered();
    makers.retain(|m| (m.subject == Subject::Object) == objects);
    if let Some(m) = makers.iter().find(|m| !m.model) {
        return Ok((*m, None));
    }
    let m = makers.into_iter().next().ok_or(Missing::Maker)?;
    let dir = models_dir().filter(|_| model_installed()).ok_or(Missing::Model)?;
    let file = craft_asr::transcribe::models::model_dir(&dir, &PERSON_MODEL).join(PERSON_MODEL.files[0].name);
    Ok((m, Some(file)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Nothing on this computer finds people.
    Maker,
    /// The model isn't downloaded.
    Model,
}

/// The media time of what `item` shows.
fn shown_range(item: &TrackItem) -> (Tick, Tick) {
    let last = (item.duration.0 - 1).max(0);
    // (a clip whose speed changes can turn around on the way)
    let times = (0..=16).map(|i| item.source_time_at(item.start + Tick((i128::from(last) * i / 16) as i64)));
    times.fold((Tick(i64::MAX), Tick(i64::MIN)), |(lo, hi), t| (lo.min(t.max(Tick::ZERO)), hi.max(t.max(Tick::ZERO))))
}

/// What `item`'s Steady goes by: the settings and the stretch of the file its path looks at.
fn steady_wants(item: &TrackItem) -> Option<(Amount, f64, (Tick, Tick), (Tick, Tick))> {
    let (amount, smoothness) = steady_of(item)?;
    let (from, to) = shown_range(item);
    let amount = AMOUNTS.get(amount as usize).map_or(Amount::Normal, |a| a.1);
    Some((amount, smoothness, (from, to), (Tick((from - AROUND).0.max(0)), to + AROUND)))
}

/// The path of `item`, None until it is known or, with `wait`, found.
pub(crate) fn plan(pool: &MediaPool, file: &store::File, item: &TrackItem, wait: bool) -> Option<Arc<Plan>> {
    let (amount, smoothness, shown, around) = steady_wants(item)?;
    pool.finds.plan(file, (amount, smoothness, shown), || {
        let parts = file.parts(What::Motion, around);
        parts.map(|part| if wait { pool.finds.wait(file, What::Motion, part, None) } else { pool.finds.get(file, What::Motion, part) }).collect()
    })
}

/// Who is in front of `item`'s picture at media time `time`.
pub(crate) fn mask(pool: &MediaPool, file: &store::File, item: &TrackItem, time: Tick, wait: bool) -> Option<Arc<matte::Mask>> {
    let (maker, model) = maker(item).ok()?;
    let what = What::Masks(maker.id);
    let part = file.part(what, time);
    let found = if wait { pool.finds.wait(file, what, part, Some((maker, model))) } else { pool.finds.get(file, what, part) };
    match found? {
        Found::Masks(m) => m.at(time).map(Arc::new),
        Found::Motion(_) => None,
    }
}

// ---------------------------------------------------------------- the job

/// What is being looked for, and what the user stopped.
#[derive(Default)]
pub(crate) struct State {
    /// The project whose clips were looked through last.
    seen: std::sync::Weak<Project>,
    looks: Vec<Look>,
    /// Files not to look through again on our own: stopped by the user, or it went wrong.
    left: BTreeSet<(u64, What)>,
    /// How many parts were there when pictures were last made anew.
    told: u64,
}

struct Look {
    job: u64,
    file: u64,
    what: What,
}

impl State {
    /// How many parts are known, for pictures made before to be made anew.
    pub(crate) fn changes(&self) -> u64 {
        self.told
    }
    pub(crate) fn busy(&self) -> bool {
        !self.looks.is_empty()
    }
}

fn unfinished(s: &Session, job: u64) -> bool {
    s.jobs.iter().any(|j| j.id == job && !j.progress.finished.load(Ordering::Relaxed))
}

/// The clips of `seq` and of the sequences in it.
fn clips<'a>(p: &'a Project, seq: &'a Sequence, depth: u32, out: &mut Vec<&'a TrackItem>) {
    for it in seq.video_tracks.iter().filter(|t| t.enabled).flat_map(|t| &t.items).filter(|i| i.enabled) {
        match p.item(it.item).map(|i| &i.kind) {
            Some(ItemKind::Sequence(nested)) if depth < 8 => clips(p, nested, depth + 1, out),
            _ => out.push(it),
        }
    }
}

/// What `item` needs that isn't there: of which file, what, and the stretch of its time.
fn wants(s: &Session, item: &TrackItem) -> Vec<(store::File, What, (Tick, Tick))> {
    s.media.finds.set_dir(s.media_cache_dir());
    let steady = steady_wants(item).map(|w| (What::Motion, w.3));
    let masks = background_of(item).and_then(|_| Some((What::Masks(maker(item).ok()?.0.id), shown_range(item))));
    let mut out = Vec::new();
    for (what, range) in steady.into_iter().chain(masks) {
        let Some(file) = store::File::of(&s.media, &s.project, item.item, s.services.clone()) else { continue };
        out.push((file, what, range));
    }
    out
}

/// Start looking through the footage of clips that need it, and take what was found. Called once per UI frame.
pub(crate) fn poll(s: &mut Session) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let known = s.media.finds.known();
    let mut ended = false;
    let looks = std::mem::take(&mut s.picture.looks);
    for look in looks {
        if unfinished(s, look.job) {
            s.picture.looks.push(look);
            continue;
        }
        ended = true;
        let fine = s.jobs.iter().find(|j| j.id == look.job).is_some_and(|j| matches!(&*j.result.lock().unwrap_or_else(|e| e.into_inner()), Some(Ok(_))));
        if !fine {
            s.picture.left.insert((look.file, look.what));
        }
    }
    // pictures made before a part was there are made anew, but not under a playing monitor
    if s.picture.told != known && (ended || !s.media.light_sphere()) {
        s.picture.told = known;
    }
    if !ended && std::ptr::eq(s.picture.seen.as_ptr(), Arc::as_ptr(&s.project)) {
        return;
    }
    s.picture.seen = Arc::downgrade(&s.project);
    let Some(seq) = s.active_sequence() else { return };
    let mut found = Vec::new();
    clips(&s.project, seq, 0, &mut found);
    let all: Vec<_> = found.into_iter().flat_map(|it| wants(s, it).into_iter().map(|w| (it.clone(), w))).collect();
    // a job nobody needs any more
    for look in &s.picture.looks {
        if !all.iter().any(|(_, (f, what, _))| (f.key, *what) == (look.file, look.what))
            && let Some(j) = s.jobs.iter().find(|j| j.id == look.job)
        {
            j.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
    for (item, (file, what, range)) in all {
        let busy = s.picture.looks.iter().any(|l| (l.file, l.what) == (file.key, what)) || s.picture.looks.len() >= 2;
        if busy || s.picture.left.contains(&(file.key, what)) || s.media.finds.has(&file, what, range) {
            continue;
        }
        if let Err(e) = look(s, &item, file, what, range, false) {
            log::warn!("the footage is not looked through: {e}");
        }
    }
}

/// Look `range` of `file` through in a job, for `item`.
fn look(s: &mut Session, item: &TrackItem, file: store::File, what: What, range: (Tick, Tick), wait: bool) -> Result<u64> {
    let maker = match what {
        What::Motion => None,
        What::Masks(_) => Some(maker(item).map_err(|_| bad("picture.background", "nothing here finds people"))?),
    };
    let name = s.project.item(file.item).map(|i| i.name.clone()).unwrap_or_default();
    let label = match what {
        What::Motion => format!("Steady: looking through {name}"),
        What::Masks(_) => format!("Remove Background: finding the person in {name}"),
    };
    let job = crate::narration::new_job(s, label);
    let (id, prog, res, finds) = (job.id, job.progress.clone(), job.result.clone(), s.media.clone());
    s.picture.looks.push(Look { job: id, file: file.key, what });
    // what lies ahead of the playhead first
    let near = s.active_sequence().and_then(|q| {
        let at = s.playhead();
        q.video_tracks
            .iter()
            .filter_map(|t| t.item_at(at))
            .find(|i| s.project.resolve_media(i.item).is_some_and(|m| m.0 == file.item))
            .map(|i| i.source_time_at(at))
    });
    let run = move || {
        let start = web_time::Instant::now();
        let r = filmcraft_media::cancel::with_background(true, || finds.finds.look(&file, what, range, near, maker.as_ref(), &prog));
        let (frames, seconds) = (prog.done.load(Ordering::Relaxed), start.elapsed().as_secs_f64());
        *prog.status.lock().unwrap_or_else(|e| e.into_inner()) = match &r {
            Ok(()) => format!("{frames} pictures in {seconds:.1}s"),
            Err(e) => e.clone(),
        };
        let report = filmcraft_export::Report { frames, seconds, render_fps: frames as f64 / seconds.max(1e-6), ..Default::default() };
        *res.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.map(|()| report));
        prog.finished.store(true, Ordering::Release);
    };
    crate::narration::spawn(s, job, wait, "cutkala-look", run)?;
    let failed = s.jobs.iter().find(|j| j.id == id && wait).and_then(|j| j.result.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.as_ref().err().cloned());
    failed.map_or(Ok(id), |e| Err(EngineError::Other(e)))
}

// ---------------------------------------------------------------- commands

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: has_seq, run, journal, named: NamedKeys::NONE };
    vec![
        spec("picture.info", "Steady and Background Info", r#"{"clip":id?}"#, info, false),
        spec(
            "picture.steady",
            "Steady",
            r#"{"clip":id?,"amount":"off|light|normal|strong|locked"?,"smoothness":0..100?,"merge":str?,"wait":bool=false}"#,
            steady,
            true,
        ),
        spec(
            "picture.background",
            "Remove Background",
            r##"{"clip":id?,"show":"off|transparent|blur|color"?,"keep":"person|object"?,"color":"#rrggbb"?,"blur":0..100?,"softness":0..100?,"grow":-100..100?,"clean":0..100?,"merge":str?,"wait":bool=false}"##,
            background,
            true,
        ),
        CommandSpec { enabled: always, ..spec("picture.downloadModel", "Download Person Model", r#"{"wait":bool=true}"#, download_model, false) },
        CommandSpec { enabled: always, ..spec("picture.removeModel", "Remove Person Model", "{}", remove_model, false) },
    ]
}

/// Whether `item` is a video that isn't seen through a 360° view.
pub fn takes(p: &Project, item: &TrackItem) -> bool {
    filmcraft_project::sphere::reframe_of(item).is_none()
        && p.resolve_media(item.item)
            .is_some_and(|(_, m, _)| m.info.kind == filmcraft_media::MediaKind::Movie && !matches!(m.media, filmcraft_project::MediaRef::Generator(_)))
}

fn targets(s: &Session, p: &Value, cmd: &str) -> Result<Vec<ClipId>> {
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let fits = |c: &ClipId| seq.find_item(*c).is_some_and(|(_, it)| takes(&s.project, it));
    match clip_p(p, "clip") {
        Some(c) if fits(&c) => Ok(vec![c]),
        Some(_) => Err(bad(cmd, "this works on video clips that aren't 360°")),
        None => {
            Some(s.state.selection.iter().copied().filter(fits).collect::<Vec<_>>()).filter(|c| !c.is_empty()).ok_or_else(|| bad(cmd, "select a video clip"))
        }
    }
}

/// Set `values` on the effect `id` of `clips`, adding it where it isn't; None takes it off.
fn set(s: &mut Session, clips: &[ClipId], id: &'static str, label: &str, merge: Option<&str>, values: Option<&[(&str, ParamValue)]>) -> Result<()> {
    s.edit_sequence_as(label, merge, |q, _, _| {
        for clip in clips {
            let (_, it) = q.find_item_mut(*clip).ok_or(filmcraft_edit::EditError::NoItem(*clip))?;
            let Some(values) = values else {
                it.effects.retain(|e| e.effect != id);
                continue;
            };
            if !it.effects.iter().any(|e| e.effect == id) {
                let def = filmcraft_project::find_effect(id).ok_or_else(|| bad("picture", "no such effect"))?;
                let first = it.effects.iter().position(|e| e.def().is_some_and(|d| !d.intrinsic)).unwrap_or(it.effects.len());
                it.effects.insert(first, def.instance());
            }
            let Some(e) = it.effect_mut(id) else { continue };
            e.enabled = true;
            for (k, v) in values {
                e.params.insert((*k).into(), Param::new(v.clone()));
            }
        }
        Ok(())
    })
}

/// What a command of these does once the effect is as asked: look the footage through, and say how it stands.
fn after(s: &mut Session, clips: &[ClipId], wait: bool, wanted: fn(What) -> bool) -> Result<Value> {
    for clip in clips {
        let Some(item) = s.active_sequence().and_then(|q| q.find_item(*clip)).map(|(_, it)| it.clone()) else { continue };
        for (file, what, range) in wants(s, &item).into_iter().filter(|w| wanted(w.1)) {
            s.picture.left.remove(&(file.key, what));
            if wait && !s.media.finds.has(&file, what, range) {
                look(s, &item, file, what, range, true)?;
            }
        }
    }
    s.picture.seen = std::sync::Weak::new();
    poll(s);
    clips.first().map_or(Ok(Value::Null), |c| describe(s, *c))
}

fn steady(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "picture.steady";
    let clips = targets(s, p, CMD)?;
    let smoothness = f64_p(p, "smoothness").filter(|v| v.is_finite()).map(|v| ("smoothness", ParamValue::Float(v.clamp(0.0, 100.0))));
    let amount = match str_p(p, "amount") {
        Some("off") => {
            set(s, &clips, STEADY, "Steady", None, None)?;
            return after(s, &clips, false, |_| false);
        }
        Some(name) => {
            let i = AMOUNTS.iter().position(|a| a.0 == name).ok_or_else(|| bad(CMD, format!("unknown amount `{name}`")))?;
            Some(("amount", ParamValue::Choice(i as u32)))
        }
        None => None,
    };
    let values: Vec<_> = amount.into_iter().chain(smoothness).collect();
    let merge = str_p(p, "merge").map(|k| format!("picture.steady:{k}"));
    set(s, &clips, STEADY, "Steady", merge.as_deref(), Some(&values))?;
    after(s, &clips, bool_p(p, "wait").unwrap_or(false), |w| w == What::Motion)
}

fn background(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "picture.background";
    let clips = targets(s, p, CMD)?;
    let mut values = Vec::new();
    match str_p(p, "show") {
        Some("off") => {
            set(s, &clips, BACKGROUND, "Remove Background", None, None)?;
            return after(s, &clips, false, |_| false);
        }
        Some(name) => {
            let i = SHOWN.iter().position(|a| *a == name).ok_or_else(|| bad(CMD, format!("unknown `show`: `{name}`")))?;
            values.push(("show", ParamValue::Choice(i as u32)));
        }
        None => {}
    }
    if let Some(keep) = str_p(p, "keep") {
        let i = ["person", "object"].iter().position(|k| *k == keep).ok_or_else(|| bad(CMD, format!("unknown `keep`: `{keep}`")))?;
        values.push(("keep", ParamValue::Choice(i as u32)));
    }
    if let Some(c) = str_p(p, "color") {
        let c = c.strip_prefix('#').filter(|c| c.len() == 6).and_then(|c| u32::from_str_radix(c, 16).ok()).ok_or_else(|| bad(CMD, "`color` is #rrggbb"))?;
        let part = |shift: u32| (c >> shift & 0xff) as f32 / 255.0;
        values.push(("color", ParamValue::Color([part(16), part(8), part(0), 1.0])));
    }
    for (k, lo) in [("blur", 0.0), ("softness", 0.0), ("grow", -100.0), ("clean", 0.0)] {
        if let Some(v) = f64_p(p, k).filter(|v| v.is_finite()) {
            values.push((k, ParamValue::Float(v.clamp(lo, 100.0))));
        }
    }
    let merge = str_p(p, "merge").map(|k| format!("picture.background:{k}"));
    set(s, &clips, BACKGROUND, "Remove Background", merge.as_deref(), Some(&values))?;
    after(s, &clips, bool_p(p, "wait").unwrap_or(false), |w| w != What::Motion)
}

fn info(s: &mut Session, p: &Value) -> Result<Value> {
    let clips = targets(s, p, "picture.info")?;
    clips.first().map_or(Ok(Value::Null), |c| describe(s, *c))
}

/// How far along a clip's Steady or Remove Background is.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Ready,
    /// Its footage is looked through: how much of it, 0..=1, and the job.
    Looking(f64, u64),
    /// Stopped by the user, or it went wrong; or about to begin.
    Waiting,
    Missing(Missing),
}

fn progress(s: &Session, item: &TrackItem, wanted: fn(What) -> bool) -> Progress {
    let Some((file, what, range)) = wants(s, item).into_iter().find(|w| wanted(w.1)) else {
        return maker(item).map_or_else(Progress::Missing, |_| Progress::Waiting);
    };
    if s.media.finds.has(&file, what, range) {
        return Progress::Ready;
    }
    match s.picture.looks.iter().find(|l| (l.file, l.what) == (file.key, what) && unfinished(s, l.job)) {
        Some(l) => {
            let j = s.jobs.iter().find(|j| j.id == l.job);
            let part = j.map_or(0.0, |j| j.progress.done.load(Ordering::Relaxed) as f64 / j.progress.total.load(Ordering::Relaxed).max(1) as f64);
            Progress::Looking(part.min(1.0), l.job)
        }
        None => Progress::Waiting,
    }
}

/// How a clip's Steady stands, and how much its picture is enlarged once that is known. None without one.
pub fn steady_state(s: &Session, item: &TrackItem) -> Option<(Progress, Option<f64>)> {
    steady_of(item)?;
    let state = progress(s, item, |w| w == What::Motion);
    let plan = || plan(&s.media, &store::File::of(&s.media, &s.project, item.item, s.services.clone())?, item, false);
    let zoom = (state == Progress::Ready).then(plan).flatten().map(|p| p.zoom);
    Some((state, zoom))
}

/// How a clip's Remove Background stands. None without one.
pub fn background_state(s: &Session, item: &TrackItem) -> Option<Progress> {
    background_of(item).map(|_| progress(s, item, |w| w != What::Motion))
}

/// Why pictures of `seq` can't be written out as its clips ask.
pub(crate) fn export_problem(s: &Session, seq: filmcraft_project::ItemId) -> Option<&'static str> {
    let mut found = Vec::new();
    clips(&s.project, s.project.sequence(seq)?, 0, &mut found);
    found.into_iter().filter(|it| background_of(it).is_some()).find_map(|it| match maker(it) {
        Ok(_) => None,
        Err(Missing::Model) => Some("Remove Background needs a small download first: select the clip and see Effect Controls, or turn Remove Background off"),
        Err(Missing::Maker) => Some("Remove Background can't find the main object on this computer: choose Person, or turn it off"),
    })
}

/// Look a clip's footage through again after it was stopped or a model was downloaded.
pub fn look_again(s: &mut Session) {
    s.picture.left.clear();
    s.picture.seen = std::sync::Weak::new();
}

fn progress_json(p: &Progress) -> Value {
    match p {
        Progress::Ready => json!({"state": "ready"}),
        Progress::Looking(share, job) => json!({"state": "looking", "share": share, "job": job}),
        Progress::Waiting => json!({"state": "waiting"}),
        Progress::Missing(Missing::Model) => json!({"state": "needsModel", "model": PERSON_MODEL.id, "bytes": PERSON_MODEL.files[0].size}),
        Progress::Missing(Missing::Maker) => json!({"state": "notHere"}),
    }
}

/// What `picture.info` says about `clip`.
pub fn describe(s: &Session, clip: ClipId) -> Result<Value> {
    let (_, it) = s.active_sequence().and_then(|q| q.find_item(clip)).ok_or(EngineError::NoSequence)?;
    let steady = steady_of(it).zip(steady_state(s, it)).map(|((amount, smoothness), (state, zoom))| {
        json!({
            "amount": AMOUNTS.get(amount as usize).map(|a| a.0),
            "smoothness": smoothness,
            "progress": progress_json(&state),
            "enlargedPercent": zoom.map(|z| (z - 1.0) * 100.0),
        })
    });
    let background = background_of(it).zip(background_state(s, it)).map(|((e, show), state)| {
        let v = |id: &str| EffectInstance::f64_at(e, id, Tick::ZERO);
        json!({
            "show": SHOWN.get(show as usize),
            "keep": if filmcraft_project::picture::keeps_objects(e) { "object" } else { "person" },
            "blur": v("blur"),
            "softness": v("softness"),
            "grow": v("grow"),
            "clean": v("clean"),
            "progress": progress_json(&state),
        })
    });
    Ok(json!({"clip": clip.0, "steady": steady, "background": background}))
}

// ---------------------------------------------------------------- the model

fn download_model(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "picture.downloadModel";
    let dir = models_dir().ok_or_else(|| EngineError::Other("no data directory for models".into()))?;
    if model_installed() {
        return Ok(json!({"model": PERSON_MODEL.id, "installed": true, "job": null}));
    }
    if !crate::speech_models::CAN_FETCH {
        return Err(bad(CMD, "model downloads are not available in this build"));
    }
    let Some(in_flight) = crate::transcript::InFlight::start(PERSON_MODEL.id) else { return Err(bad(CMD, "the model is already being downloaded")) };
    let job = crate::narration::new_job(s, format!("Downloading {}", PERSON_MODEL.name));
    let (id, prog, res) = (job.id, job.progress.clone(), job.result.clone());
    let run = move || {
        let _in_flight = in_flight;
        #[cfg(any(feature = "speech-download", target_os = "android"))]
        let r = crate::speech_models::fetch(&dir, &PERSON_MODEL, &prog);
        #[cfg(not(any(feature = "speech-download", target_os = "android")))]
        let r: std::result::Result<(), String> = Err(format!("can't download into {}", dir.display()));
        *prog.status.lock().unwrap_or_else(|e| e.into_inner()) = r.as_ref().map_or_else(Clone::clone, |()| "Downloaded".to_string());
        *res.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.map(|()| Default::default()));
        prog.finished.store(true, Ordering::Release);
    };
    let wait = bool_p(p, "wait").unwrap_or(true);
    crate::narration::spawn(s, job, wait, "cutkala-model", run)?;
    look_again(s);
    if let Some(e) = download_error(s).filter(|_| wait) {
        return Err(EngineError::Other(e));
    }
    Ok(json!({"model": PERSON_MODEL.id, "installed": model_installed(), "job": id}))
}

/// Why the last download of the model failed; None when it didn't, or was stopped.
pub fn download_error(s: &Session) -> Option<String> {
    let j = s.jobs.iter().rev().find(|j| j.label.ends_with(PERSON_MODEL.name)).filter(|j| !j.progress.cancel.load(Ordering::Relaxed))?;
    j.result.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.as_ref().err().cloned()
}

fn remove_model(_: &mut Session, _: &Value) -> Result<Value> {
    let dir = models_dir().ok_or_else(|| EngineError::Other("no data directory for models".into()))?;
    let freed = crate::speech_models::remove(&dir, &PERSON_MODEL).map_err(|e| EngineError::Other(e.to_string()))?;
    Ok(json!({"model": PERSON_MODEL.id, "freed": freed}))
}
