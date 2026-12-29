//! One-step transitions and fades.
//!
//! | Id | Menu | Notes |
//! |---|---|---|
//! | `sequence.dissolveCuts` | Sequence ▸ Cross Dissolve on Cuts (⌥D) | needs footage beyond the cut |
//! | `sequence.dipCuts` | Sequence ▸ Dip to Black on Cuts (⌥B) | needs none |
//! | `clip.setFade` | the Timeline's fade handles | a fade of one clip's picture or sound |
//!
//! The cuts are those between the selected clips, else the selected clip's own, else the selected
//! edit points, else the one near the playhead. A dissolve plays both clips at once, so it takes as
//! much of the footage beyond the cut as the clips have: off centre or shorter when one side has
//! little, refused with the reason when neither has any.

use filmcraft_edit::{self as edit, EditCtx};
use filmcraft_project::{ClipId, EffectKind, Sequence, Track, TrackId, TrackKind, Transition, TransitionAlign, TransitionId, vtransition::find_transition};
use filmcraft_time::{FrameRate, Tick};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, bad, bool_p, clip_p, has_seq, merge_key_p, str_p};
use crate::{EngineError, Result, Session};

/// The fewest frames a dissolve is worth.
const LEAST_FRAMES: i64 = 4;

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec = |id, label, menu, shortcut, params, run| CommandSpec {
        id,
        label,
        menu,
        shortcut,
        params,
        enabled: has_seq,
        run,
        journal: true,
        named: NamedKeys::NONE,
    };
    vec![
        spec("sequence.dissolveCuts", "Cross Dissolve on Cuts", &["Sequence"], Some("Alt+D"), r#"{"clips":[id]?,"frames":n?}"#, |s, p| {
            on_cuts(s, p, "sequence.dissolveCuts", "cross_dissolve")
        }),
        spec("sequence.dipCuts", "Dip to Black on Cuts", &["Sequence"], Some("Alt+B"), r#"{"clips":[id]?,"frames":n?}"#, |s, p| {
            on_cuts(s, p, "sequence.dipCuts", "dip_to_black")
        }),
        spec("clip.setFade", "Fade", &[], None, r#"{"clip":id,"edge":"in"|"out","frames":n (0: none),"merge":bool?,"begin":bool?}"#, set_fade),
    ]
}

/// A cut between two clips that touch.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Cut {
    track: TrackId,
    from: ClipId,
    to: ClipId,
}

fn cuts_of(track: &Track) -> impl Iterator<Item = (Cut, Tick)> {
    let touching = track.items.windows(2).filter(|w| w[0].end() == w[1].start);
    touching.map(|w| (Cut { track: track.id, from: w[0].id, to: w[1].id }, w[1].start))
}

fn cuts(s: &Session, q: &Sequence, p: &Value) -> Vec<Cut> {
    let picked: Vec<ClipId> = match p.get("clips").and_then(Value::as_array) {
        Some(ids) => ids.iter().filter_map(Value::as_u64).map(ClipId).collect(),
        None => s.state.selection.clone(),
    };
    let all: Vec<(Cut, Tick)> = q.video_tracks.iter().flat_map(cuts_of).collect();
    if picked.iter().any(|c| q.find_item(*c).is_some_and(|(t, _)| q.video_tracks.iter().any(|v| v.id == t))) {
        let between: Vec<Cut> = all.iter().map(|c| c.0).filter(|c| picked.contains(&c.from) && picked.contains(&c.to)).collect();
        if !between.is_empty() {
            return between;
        }
        return all.iter().map(|c| c.0).filter(|c| picked.contains(&c.from) || picked.contains(&c.to)).collect();
    }
    let points = &s.state.edit_points;
    if !points.is_empty() {
        return all.iter().map(|c| c.0).filter(|c| points.iter().any(|e| e.clip == if e.out { c.from } else { c.to })).collect();
    }
    let (now, near) = (s.playhead(), Tick::from_seconds_f64(0.5));
    let targeted = s.targeting().targeted;
    let nearest = all.iter().filter(|(c, at)| targeted.contains(&c.track) && (*at - now).abs() <= near).min_by_key(|(_, at)| (*at - now).abs());
    nearest.map(|c| c.0).into_iter().collect()
}

/// The frames a transition of `want` frames gets before and after `cut`; `None` when a dissolve has
/// no footage for it.
fn room(ctx: &EditCtx, track: &Track, cut: Cut, want: i64, rate: FrameRate, dissolve: bool) -> Option<(i64, i64)> {
    let (from, to) = (track.item(cut.from)?, track.item(cut.to)?);
    // half of each clip at most, so transitions at both its ends never meet
    let (most_before, most_after) = ((rate.frame_at(from.duration) / 2).max(1), (rate.frame_at(to.duration) / 2).max(1));
    if !dissolve {
        let half = (want / 2).max(1).min(most_before).min(most_after);
        return Some((half, half));
    }
    let frames = |t: Tick| if t == Tick::MAX { i64::MAX } else { rate.frame_at(t) };
    let most_before = most_before.min(frames(edit::spare_footage(ctx, to).0));
    let most_after = most_after.min(frames(edit::spare_footage(ctx, from).1));
    let after = (want / 2).min(most_after);
    let before = (want - after).min(most_before);
    let after = (want - before).min(most_after);
    (before + after >= LEAST_FRAMES.min(want)).then_some((before, after))
}

fn on_cuts(s: &mut Session, p: &Value, cmd: &'static str, effect: &'static str) -> Result<Value> {
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let rate = q.settings.frame_rate.sane();
    let cuts = cuts(s, q, p);
    if cuts.is_empty() {
        return Err(EngineError::Other("there is no cut to put it on: select two clips that touch, or a cut between them".into()));
    }
    let want = match p.get("frames") {
        None | Some(Value::Null) => rate.frame_at(s.prefs.timeline.video_transition_duration(rate)),
        Some(v) => v.as_i64().filter(|n| (1..=100_000).contains(n)).ok_or_else(|| bad(cmd, "`frames` is a whole number from 1"))?,
    }
    .max(1);
    let dissolve = effect == "cross_dissolve";
    let def = find_transition(effect, EffectKind::VideoTransition).ok_or_else(|| bad(cmd, "unknown transition"))?;
    if cuts.iter().any(|c| q.track(c.track).is_some_and(|t| t.locked)) {
        return Err(edit::EditError::Locked.into());
    }
    let names = |c: &Cut| {
        let name = |id: ClipId| q.find_item(id).map(|(_, i)| i.name.clone()).unwrap_or_default();
        (name(c.from), name(c.to))
    };
    let (first_out, first_in) = names(&cuts[0]);
    let mut added = Vec::new();
    let (mut shortened, mut without) = (0, 0);
    s.edit_sequence(def.name, |q, ctx, _| {
        for cut in &cuts {
            let track = q.track(cut.track).ok_or(edit::EditError::NoTrack(cut.track))?;
            let at = track.item(cut.to).ok_or(edit::EditError::NoItem(cut.to))?.start;
            let Some((before, after)) = room(ctx, track, *cut, want, rate, dissolve) else {
                without += 1;
                continue;
            };
            shortened += usize::from(before + after < want - 1);
            let (start, end) = (rate.snap(at - rate.tick_of(before)), rate.snap(at + rate.tick_of(after)));
            let align = match (before, after) {
                (0, _) => TransitionAlign::StartAtCut,
                (_, 0) => TransitionAlign::EndAtCut,
                _ => TransitionAlign::CenterAtCut,
            };
            if let Some(track) = q.track_mut(cut.track) {
                track.transitions.retain(|x| x.from != Some(cut.from) && x.to != Some(cut.to));
            }
            let (from, to) = (Some(cut.from), Some(cut.to));
            let tr = Transition { id: TransitionId(0), effect: def.instance(), start, duration: end - start, from, to, align, reverse: false };
            added.push(edit::add_transition(q, cut.track, tr, ctx)?.0);
        }
        if added.is_empty() {
            return Err(EngineError::Other(if cuts.len() == 1 {
                format!(
                    "there isn't enough extra footage for a cross dissolve at this cut. It plays both clips at once, so shorten the end of “{first_out}” or the start of “{first_in}” first, or use Dip to Black, which needs none"
                )
            } else {
                format!("none of these {} cuts has enough extra footage for a cross dissolve. Shorten the clips a little at the cuts first, or use Dip to Black, which needs none", cuts.len())
            }));
        }
        Ok(())
    })?;
    let mut note = Vec::new();
    if without > 0 {
        note.push(format!(
            "{without} of {} cuts got no dissolve: there isn't enough extra footage there. Shorten the clips a little at those cuts, or use Dip to Black.",
            cuts.len()
        ));
    }
    if shortened > 0 {
        note.push(if cuts.len() == 1 {
            format!("The {} is shorter than usual: that is all the clips have room for.", def.name.to_lowercase())
        } else {
            format!("{shortened} transitions are shorter than usual: that is all the clips have room for.")
        });
    }
    if !note.is_empty() {
        s.toast(note.join(" "));
    }
    Ok(json!({"transitions": added, "shortened": shortened, "withoutFootage": without}))
}

/// The fade at the edge of `clip`: a transition from or to nothing.
pub fn fade_of(track: &Track, clip: ClipId, out: bool) -> Option<&Transition> {
    track.transitions.iter().find(|x| if out { x.from == Some(clip) && x.to.is_none() } else { x.to == Some(clip) && x.from.is_none() })
}

/// The longest fade `clip` can have at that edge: the clip without what is at its other end.
pub fn longest_fade(track: &Track, clip: ClipId, out: bool) -> Option<Tick> {
    let it = track.item(clip)?;
    let other = track.transitions.iter().filter(|x| if out { x.to == Some(clip) } else { x.from == Some(clip) });
    Some(other.fold(it.duration, |room, x| room.min(if out { it.end() - x.end() } else { x.start - it.start })).max(Tick::ZERO))
}

fn set_fade(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "clip.setFade";
    let clip = clip_p(p, "clip").ok_or_else(|| bad(CMD, "need `clip`"))?;
    let out = match str_p(p, "edge") {
        Some("in") => false,
        Some("out") => true,
        _ => return Err(bad(CMD, "`edge` is in or out")),
    };
    let frames = p.get("frames").and_then(Value::as_i64).filter(|n| *n >= 0).ok_or_else(|| bad(CMD, "`frames` is a whole number from 0"))?;
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let rate = q.settings.frame_rate.sane();
    let (id, _) = q.find_item(clip).ok_or_else(|| bad(CMD, "no such clip"))?;
    let track = q.track(id).ok_or(edit::EditError::NoTrack(id))?;
    if track.locked {
        return Err(edit::EditError::Locked.into());
    }
    let (kind, effect) = match track.kind {
        TrackKind::Video => (EffectKind::VideoTransition, "cross_dissolve"),
        TrackKind::Audio => (EffectKind::AudioTransition, "constant_power"),
    };
    let def = find_transition(effect, kind).ok_or_else(|| bad(CMD, "unknown transition"))?;
    let duration = rate.snap(rate.tick_of(frames.min(10_000_000)).min(longest_fade(track, clip, out).unwrap_or_default()));
    if bool_p(p, "begin").unwrap_or(false) {
        s.history.merge_key = None;
    }
    let merge = merge_key_p(p, || format!("fade:{}:{out}", clip.0));
    let made = s.edit_sequence_as(if out { "Fade Out" } else { "Fade In" }, merge.as_deref(), |q, ctx, _| {
        let track = q.track_mut(id).ok_or(edit::EditError::NoTrack(id))?;
        let it = track.item(clip).ok_or(edit::EditError::NoItem(clip))?;
        let start = if out { it.end() - duration } else { it.start };
        // a fade that is there keeps its look, and its id through a drag
        let old = fade_of(track, clip, out).cloned();
        // it takes the place of a transition to the clip beside it
        track.transitions.retain(|x| if out { x.from != Some(clip) } else { x.to != Some(clip) });
        if duration < rate.tick_of(1) {
            return Ok(None);
        }
        let (from, to, align) = if out { (Some(clip), None, TransitionAlign::EndAtCut) } else { (None, Some(clip), TransitionAlign::StartAtCut) };
        if let Some(old) = old {
            let kept = old.id;
            track.transitions.push(Transition { start, duration, align, ..old });
            track.sort();
            return Ok(Some(kept));
        }
        let tr = Transition { id: TransitionId(0), effect: def.instance(), start, duration, from, to, align, reverse: false };
        Ok(Some(edit::add_transition(q, id, tr, ctx)?))
    })?;
    Ok(json!({"transition": made.map(|t| t.0), "frames": if made.is_some() { rate.frame_at(duration) } else { 0 }}))
}

#[cfg(test)]
#[path = "cut_transitions_tests.rs"]
mod tests;
