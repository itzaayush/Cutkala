//! Beats (`beats.*`): where the music of a clip has its beats, and cutting there.
//!
//! `beats.find` listens to the media ([`filmcraft_audio_dsp::beats`]) in the background and keeps the
//! beats with the clip in media time, so they move, trim and split with it. Which of them count
//! (every one, every second, every bar, and how clearly they must be heard) is a choice made
//! afterwards without listening again. The Timeline draws them on the clip and snaps to them.
//! `beats.split` cuts clips at them, `beats.cutTo` lays clips one after another from beat to beat.

use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_audio_dsp::beats as dsp;
use filmcraft_project::beats::{Beat, ClipBeats};
use filmcraft_project::{ClipId, ItemId, Sequence, TrackItem, TrackKind};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, bad, bool_p, f64_p, has_seq, merge_key_p, target_clips_p, u64_p, with_links};
use crate::{EngineError, Result, Session};

/// Longer media is listened to only where the clip plays it.
const WHOLE_SECONDS: f64 = 1200.0;
/// The longest part listened to.
const MOST_SECONDS: f64 = 3.0 * 3600.0;

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, enabled, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec(
            "beats.find",
            "Find Beats",
            r#"{"clips":[id]? (default: the selected clips with sound, else the music),"every":1|2|4? (4: the first of every bar),"sensitivity":0..100?,"again":bool?,"merge":bool|key?,"begin":bool?,"wait":bool=true}"#,
            has_seq,
            find,
            true,
        ),
        spec("beats.clear", "Clear Beats", r#"{"clips":[id]? (default: the selected clips with beats, else all)}"#, has_beats, clear, true),
        spec("beats.split", "Cut at Beats", r#"{"clips":[id]? (default: the selection)}"#, can_cut, split, true),
        spec("beats.cutTo", "Cut to the Beat", r#"{"clips":[id]? (default: the selection),"beats":1..32=4 (per clip)}"#, can_cut, cut_to, true),
        spec("beats.inspect", "Inspect Beats", r#"{"clips":[id]?}"#, has_seq, inspect, false),
    ]
}

fn items(s: &Session) -> impl Iterator<Item = &TrackItem> {
    s.active_sequence().into_iter().flat_map(|q| q.audio_tracks.iter().chain(&q.video_tracks)).flat_map(|t| &t.items)
}

fn has_beats(s: &Session) -> std::result::Result<(), String> {
    has_seq(s)?;
    if items(s).any(|it| it.beats.is_some()) { Ok(()) } else { Err("find the beats of the music first".into()) }
}

fn can_cut(s: &Session) -> std::result::Result<(), String> {
    has_beats(s)?;
    if s.state.selection.is_empty() { Err("select the clips to cut".into()) } else { Ok(()) }
}

fn has_sound(s: &Session, it: &TrackItem) -> bool {
    s.project.resolve_media(it.item).is_some_and(|(_, m, _)| m.info.has_audio())
}

/// The clips whose beats are meant: those named, else the selected ones with sound, else the ones that
/// are marked as music, else the only clip with sound that isn't linked to a picture.
fn music(s: &Session, p: &Value, cmd: &str) -> Result<Vec<ClipId>> {
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let heard = |it: &&TrackItem| has_sound(s, it);
    let audio = || q.audio_tracks.iter().flat_map(|t| &t.items).filter(heard);
    let asked = target_clips_p(s, p, cmd)?;
    let named = asked.is_some();
    let wanted = with_links(s, &asked.unwrap_or_else(|| s.state.selection.clone()));
    let mut out: Vec<ClipId> = audio().filter(|it| wanted.contains(&it.id)).map(|it| it.id).collect();
    if out.is_empty() && !named {
        let kind = |it: &&TrackItem| it.essential.as_ref().is_some_and(|e| e.kind == filmcraft_project::essential::AudioType::Music);
        out = audio().filter(kind).map(|it| it.id).collect();
    }
    if out.is_empty() && !named {
        out = audio().filter(|it| it.link.is_none()).map(|it| it.id).collect();
        out.truncate(if out.len() == 1 { 1 } else { 0 });
    }
    if out.is_empty() { Err(bad(cmd, "select the music")) } else { Ok(out) }
}

/// Every chosen beat of the sequence, in order, on frames.
fn row(s: &Session) -> Vec<Tick> {
    let rate = s.sequence_rate();
    let mut all: Vec<Tick> = items(s).filter(|it| it.enabled).flat_map(TrackItem::beat_times).map(|(t, _)| rate.snap_nearest(t)).collect();
    all.sort_unstable();
    // two clips of the same song are one row
    let near = Tick(rate.frame_duration().0 * 2);
    all.dedup_by(|b, a| *b - *a <= near);
    all
}

/// Beats being looked for.
pub struct Pending {
    pub job: u64,
    epoch: u64,
    sequence: ItemId,
    clips: Vec<ClipId>,
    choice: Choice,
    out: Found,
}

type Found = Arc<Mutex<Option<Vec<(ItemId, Vec<Beat>, f64)>>>>;

#[derive(Clone, Copy, Debug, Default)]
struct Choice {
    every: Option<u8>,
    sensitivity: Option<f32>,
}

impl Choice {
    fn of(p: &Value, cmd: &str) -> Result<Choice> {
        let every = match u64_p(p, "every") {
            None => None,
            Some(n @ (1 | 2 | 4)) => Some(n as u8),
            Some(_) => return Err(bad(cmd, "`every` is 1, 2 or 4")),
        };
        Ok(Choice { every, sensitivity: f64_p(p, "sensitivity").map(|v| v.clamp(0.0, 100.0) as f32) })
    }

    fn apply(self, b: &mut ClipBeats) {
        b.every = self.every.unwrap_or(b.every);
        b.sensitivity = self.sensitivity.unwrap_or(b.sensitivity);
    }
}

/// The job that listens for beats now.
pub fn running(s: &Session) -> Option<u64> {
    s.beat_job.as_ref().map(|p| p.job)
}

/// What to listen to for one media item.
struct Listen {
    item: ItemId,
    source: filmcraft_media::SharedSource,
    from: f64,
    seconds: f64,
}

impl Listen {
    /// The beats, in media time, and the tempo.
    fn run(&self, go: &mut dyn FnMut(f32) -> bool) -> std::result::Result<(Vec<Beat>, f64), String> {
        const PART: i64 = 30;
        let rate = i64::from(dsp::RATE);
        let (first, count) = ((self.from * rate as f64) as i64, (self.seconds * rate as f64) as i64);
        let mut mono = Vec::with_capacity(count.max(0) as usize);
        let mut at = 0;
        while at < count {
            if !go(at as f32 / count as f32 * 0.4) {
                return Err("stopped: nothing was changed".into());
            }
            let n = (count - at).min(PART * rate);
            let part = self.source.audio(first + at, n as usize, dsp::RATE).map_err(|e| format!("the sound could not be read: {e}"))?;
            let mut mix = craft_asr::transcribe::downmix(&part.channels);
            mix.resize(n as usize, 0.0);
            mono.append(&mut mix);
            at += n;
        }
        let mut stopped = false;
        let found = dsp::find(&mono, dsp::RATE, &mut |f| {
            stopped |= !go(0.4 + 0.6 * f);
            !stopped
        });
        if stopped {
            return Err("stopped: nothing was changed".into());
        }
        let bpm = if found.len() > 1 { dsp::tempo(&found) } else { 0.0 };
        let beat = |b: &dsp::Beat| Beat { at: Tick::from_seconds_f64(self.from + b.at), place: b.place, strength: b.strength };
        Ok((found.iter().map(beat).collect(), bpm))
    }
}

fn find(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "beats.find";
    let clips = music(s, p, CMD)?;
    let choice = Choice::of(p, CMD)?;
    let again = bool_p(p, "again").unwrap_or(false);
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let picked: Vec<&TrackItem> = clips.iter().filter_map(|c| q.find_item(*c)).map(|(_, it)| it).collect();
    if !again && picked.iter().all(|it| it.beats.is_some()) {
        // only another choice of the beats that are known
        let merge = merge_key_p(p, || "beats.find".into());
        if bool_p(p, "begin").unwrap_or(false) {
            s.history.merge_key = None;
        }
        s.edit_sequence_as("Choose Beats", merge.as_deref(), |q, _, _| {
            for c in &clips {
                if let Some(b) = q.find_item_mut(*c).and_then(|(_, it)| it.beats.as_mut()) {
                    choice.apply(b);
                }
            }
            Ok(())
        })?;
        return report(s, &clips);
    }
    if running(s).is_some() {
        return Err(bad(CMD, "still looking for beats: wait, or cancel it"));
    }
    let mut listen: Vec<Listen> = Vec::new();
    for it in picked {
        let Some((media, m, _)) = s.project.resolve_media(it.item) else { continue };
        let length = m.duration().seconds();
        let (from, seconds) = if length <= WHOLE_SECONDS { (0.0, length) } else { (it.source_in.seconds(), (it.source_out() - it.source_in).seconds()) };
        let seconds = seconds.min(MOST_SECONDS);
        match listen.iter_mut().find(|l| l.item == media) {
            Some(l) => {
                let to = (l.from + l.seconds).max(from + seconds);
                l.from = l.from.min(from);
                l.seconds = (to - l.from).min(MOST_SECONDS);
            }
            None => {
                let source = s.source(media).filter(|src| !src.is_offline_slate()).ok_or_else(|| bad(CMD, format!("{}: the media is offline", it.name)))?;
                listen.push(Listen { item: media, source, from, seconds });
            }
        }
    }
    let wait = bool_p(p, "wait").unwrap_or(true);
    let job = crate::narration::new_job(s, "Find Beats".into());
    let (prog, res, out) = (job.progress.clone(), job.result.clone(), Found::default());
    use std::sync::atomic::Ordering::Relaxed;
    prog.total.store(1000 * listen.len() as u64, Relaxed);
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    s.beat_job = Some(Pending { job: job.id, epoch: s.document_epoch, sequence, clips: clips.clone(), choice, out: out.clone() });
    let started = crate::narration::spawn(s, job, wait, "cutkala-beats", move || {
        let t0 = web_time::Instant::now();
        let mut all = Vec::new();
        let done: std::result::Result<(), String> = listen.iter().enumerate().try_for_each(|(k, l)| {
            let (beats, bpm) = l.run(&mut |f| {
                prog.done.store(k as u64 * 1000 + (f.clamp(0.0, 1.0) * 1000.0) as u64, Relaxed);
                !prog.cancel.load(Relaxed)
            })?;
            all.push((l.item, beats, bpm));
            Ok(())
        });
        let r = done.and_then(|()| match all.iter().map(|a| a.1.len()).sum::<usize>() {
            0 => Err("no beat was found in this sound".to_string()),
            n => {
                *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(all);
                Ok(format!("{n} beats"))
            }
        });
        crate::narration::finish(&prog, &res, r, t0);
    });
    let job = started.inspect_err(|_| s.beat_job = None)?;
    if !wait {
        return Ok(json!({"job": job}));
    }
    let failed = s.jobs.iter().find(|j| j.id == job).and_then(|j| j.progress.error.lock().unwrap_or_else(PoisonError::into_inner).clone());
    poll(s);
    match failed {
        Some(e) => Err(EngineError::Other(e)),
        None => report(s, &clips),
    }
}

/// Keep the beats that were found with their clips.
pub(crate) fn poll(s: &mut Session) {
    use std::sync::atomic::Ordering;
    if s.trim_play.dynamic.is_some() {
        return;
    }
    let Some(p) = &s.beat_job else { return };
    let job = s.jobs.iter().find(|j| j.id == p.job);
    if job.is_some_and(|j| !j.progress.finished.load(Ordering::Acquire)) {
        return;
    }
    let cancelled = job.is_some_and(|j| j.progress.cancel.load(Ordering::Relaxed));
    let error = job.and_then(|j| j.progress.error.lock().unwrap_or_else(PoisonError::into_inner).clone());
    let Some(p) = s.beat_job.take() else { return };
    let found = p.out.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(found) = found.filter(|_| !cancelled && p.epoch == s.document_epoch) else {
        if let Some(e) = error.filter(|_| !cancelled) {
            s.error_toast("beats.find", format!("Find Beats: {e}"));
        }
        return;
    };
    let media: Vec<(ItemId, ItemId)> = s.project.items.keys().filter_map(|id| Some((*id, s.project.resolve_media(*id)?.0))).collect();
    let stored = s.edit("Find Beats", |pr, _| {
        let q = pr.sequence_mut(p.sequence).ok_or(EngineError::NoSequence)?;
        for c in &p.clips {
            let Some((_, it)) = q.find_item_mut(*c) else { continue };
            let root = media.iter().find(|(id, _)| *id == it.item).map(|(_, root)| *root);
            let Some((_, beats, bpm)) = found.iter().find(|(id, ..)| Some(*id) == root) else { continue };
            let mut b = it.beats.take().map(|b| *b).unwrap_or_default();
            p.choice.apply(&mut b);
            (b.beats, b.bpm) = (beats.clone(), *bpm);
            it.beats = Some(Box::new(b));
        }
        Ok(())
    });
    if let Err(e) = stored {
        s.error_toast("beats.find", format!("Find Beats: {e}"));
    }
}

fn report(s: &Session, clips: &[ClipId]) -> Result<Value> {
    let all: Vec<Value> = items(s)
        .filter(|it| clips.contains(&it.id))
        .filter_map(|it| {
            let b = it.beats.as_deref()?;
            let times = it.beat_times();
            Some(json!({
                "clip": it.id.0, "bpm": b.bpm, "every": b.every, "sensitivity": b.sensitivity, "known": b.beats.len(),
                "beats": times.iter().map(|(t, _)| t.0).collect::<Vec<_>>(),
                "bars": times.iter().filter(|(_, bar)| *bar).map(|(t, _)| t.0).collect::<Vec<_>>(),
            }))
        })
        .collect();
    Ok(json!({"job": null, "clips": all}))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let asked = target_clips_p(s, p, "beats.inspect")?;
    let clips: Vec<ClipId> = asked.unwrap_or_else(|| items(s).filter(|it| it.beats.is_some()).map(|it| it.id).collect());
    report(s, &clips)
}

fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    let with = |ids: &[ClipId]| items(s).filter(|it| it.beats.is_some() && ids.contains(&it.id)).map(|it| it.id).collect::<Vec<_>>();
    let clips = match target_clips_p(s, p, "beats.clear")? {
        Some(asked) => with(&asked),
        None => {
            let picked = with(&with_links(s, &s.state.selection));
            if picked.is_empty() { items(s).filter(|it| it.beats.is_some()).map(|it| it.id).collect() } else { picked }
        }
    };
    s.edit_sequence("Clear Beats", |q, _, _| {
        for c in &clips {
            if let Some((_, it)) = q.find_item_mut(*c) {
                it.beats = None;
            }
        }
        Ok(())
    })?;
    Ok(json!({"clips": clips.len()}))
}

fn split(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "beats.split";
    let clips = with_links(s, &target_clips_p(s, p, CMD)?.unwrap_or_else(|| s.state.selection.clone()));
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let rate = q.settings.frame_rate;
    let own = clips.iter().filter_map(|c| q.find_item(*c)).any(|(_, it)| it.beats.is_some());
    // music is cut at its own beats, pictures at those of the music under them
    let mut times: Vec<Tick> = if own {
        let mine = clips.iter().filter_map(|c| q.find_item(*c)).flat_map(|(_, it)| it.beat_times());
        mine.map(|(t, _)| rate.snap_nearest(t)).collect()
    } else {
        row(s)
    };
    times.sort_unstable();
    times.dedup();
    let frame = rate.frame_duration();
    let inside =
        |q: &Sequence, ids: &[ClipId], t: Tick| ids.iter().filter_map(|c| q.find_item(*c)).any(|(_, it)| it.start + frame <= t && t + frame <= it.end());
    times.retain(|t| inside(q, &clips, *t));
    if times.is_empty() {
        return Err(bad(CMD, "there is no beat inside the selected clips"));
    }
    let made = s.edit_sequence("Cut at Beats", |q, ctx, st| {
        let mut ids = clips.clone();
        for t in &times {
            let new = filmcraft_edit::razor_items(q, &ids, *t, ctx);
            ids.extend(new);
        }
        st.selection.clone_from(&ids);
        Ok(ids.len() - clips.len())
    })?;
    Ok(json!({"cuts": times.len(), "made": made}))
}

/// The beat `i` of `row`, which goes on evenly after its last one.
fn beat_at(row: &[Tick], i: usize) -> Tick {
    if let Some(t) = row.get(i) {
        return *t;
    }
    let last = row.len() - 1;
    let gap = if last > 0 {
        let back = last.min(8);
        Tick((row[last] - row[last - back]).0 / back as i64)
    } else {
        Tick::from_seconds_f64(0.5)
    };
    row[last] + Tick(gap.0 * (i - last) as i64)
}

fn cut_to(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "beats.cutTo";
    let per = u64_p(p, "beats").unwrap_or(4).clamp(1, 32) as usize;
    let asked = with_links(s, &target_clips_p(s, p, CMD)?.unwrap_or_else(|| s.state.selection.clone()));
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let rate = q.settings.frame_rate;
    // the pictures lead, their sound follows; sound alone leads itself. The music stays where it is
    let on = |kind: TrackKind| {
        let tracks = if kind == TrackKind::Video { &q.video_tracks } else { &q.audio_tracks };
        let found = tracks.iter().flat_map(|t| &t.items).filter(|it| asked.contains(&it.id) && it.beats.is_none());
        let mut found: Vec<(Tick, ClipId)> = found.map(|it| (it.start, it.id)).collect();
        found.sort();
        found
    };
    let mut leads = on(TrackKind::Video);
    if leads.is_empty() {
        leads = on(TrackKind::Audio);
    }
    let first = leads.first().ok_or_else(|| bad(CMD, "select the clips to lay on the beats"))?.0;
    let row = row(s);
    if row.is_empty() {
        return Err(bad(CMD, "find the beats of the music first"));
    }
    let mut k = (0..row.len()).min_by_key(|i| (row[*i] - first).0.abs()).unwrap_or(0);
    let (mut short, mut moved) = (0, 0);
    s.edit_sequence("Cut to the Beat", |q, ctx, st| {
        let lead_ids: Vec<ClipId> = leads.iter().map(|l| l.1).collect();
        let mut followers: Vec<(ClipId, ClipId)> = Vec::new();
        for id in &lead_ids {
            let link = q.find_item(*id).and_then(|(_, it)| it.link);
            let same = q.all_tracks().flat_map(|t| &t.items).filter(|it| link.is_some() && it.link == link && it.id != *id && !lead_ids.contains(&it.id));
            followers.extend(same.map(|it| (*id, it.id)));
        }
        for id in &lead_ids {
            let Some((_, it)) = q.find_item(*id) else { continue };
            let (was, had) = (it.start, it.duration);
            // as long as its recording goes on, not only as long as it was cut before
            let more = (ctx.media_duration)(it.item).filter(|_| !it.reverse && it.frame_hold.is_none());
            let room = match more {
                Some(media) => had.max(Tick(((media - it.source_in).0 as f64 / it.speed.abs().max(1e-9)) as i64)),
                None if it.reverse => had,
                None => Tick(i64::MAX),
            };
            let from = beat_at(&row, k);
            let mut n = per;
            while n > 0 && beat_at(&row, k + n) - from > room {
                n -= 1;
            }
            let length = if n > 0 { beat_at(&row, k + n) - from } else { rate.snap(room).max(rate.frame_duration()) };
            short += usize::from(n < per);
            k += n.max(1);
            moved += 1;
            let with: Vec<ClipId> = followers.iter().filter(|(lead, _)| lead == id).map(|(_, f)| *f).chain([*id]).collect();
            for c in with {
                if let Some((_, it)) = q.find_item_mut(c) {
                    it.start = from + (it.start - was).max(Tick::ZERO);
                    it.duration = length;
                }
            }
        }
        let set: Vec<ClipId> = lead_ids.iter().copied().chain(followers.iter().map(|f| f.1)).collect();
        for t in q.all_tracks_mut() {
            t.transitions.retain(|tr| ![tr.from, tr.to].into_iter().flatten().any(|c| set.contains(&c)));
            t.sort();
            let way = t.items.windows(2).find(|w| w[0].end() > w[1].start && (set.contains(&w[0].id) || set.contains(&w[1].id)));
            if let Some(w) = way {
                let other = if set.contains(&w[1].id) { &w[0] } else { &w[1] };
                return Err(bad(CMD, format!("“{}” on {} is in the way: select it too, or move it", other.name, t.name)));
            }
        }
        st.selection.retain(|c| q.find_item(*c).is_some());
        Ok(())
    })?;
    Ok(json!({"clips": moved, "short": short}))
}

#[cfg(test)]
#[path = "beats_tests.rs"]
mod tests;
