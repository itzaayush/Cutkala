//! Automatic captions (`captions.make`): what is said in the sequence as animated titles.
//!
//! The parts of the media that the sequence plays and nobody has listened to yet are transcribed
//! ([`crate::transcript`]), the words are parted into captions of a few words each, and every
//! caption becomes a title of a Text Studio style on a track of its own. A title knows when each of
//! its words is said (`LayerExtra::said`), so the light of the style goes with the voice. All of it is
//! one undo step, and both the listening and the building of the titles run in the background.
//!
//! Such titles are ordinary graphic clips. [`titles`] finds them by their word times;
//! `captions.look` gives all of them another style, `captions.correct` and `transcript.setWord`
//! change words in the title and the transcript together.

use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_edit::transcript::{self as tx, SeqWord};
use filmcraft_project::graphic::{TEXT_LAYER, layer_indices};
use filmcraft_project::graphic_design::GraphicMeta;
use filmcraft_project::text_theme::TextTheme;
use filmcraft_project::{ClipId, EffectInstance, ItemId, ParamValue, Project, Sequence, Track, TrackId, TrackItem, TrackKind, Transcript};
use filmcraft_speech::catalogue::{self, BEST, FAST};
use filmcraft_time::{FrameRate, Tick, TimeRange};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, bad, bool_p, has_seq, str_p, u64_p};
use crate::text_studio::{self as studio, Style};
use crate::transcript::{self, Recognised};
use crate::{EngineError, Result, Session};

/// The track that captions get.
pub const TRACK: &str = "Captions";
/// The style of new captions until another one is chosen.
pub const STYLE: &str = "caption-pop";
/// A longer silence ends a caption.
const PAUSE: f64 = 0.7;
/// How long a caption stays after its last word when nothing follows.
const LINGER: f64 = 0.4;

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, enabled, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec(
            "captions.make",
            "Make Captions",
            r#"{"language":"auto|en|hi|hi-Latn|…"?,"quality":"best|fast"?,"style":id?,"theme":id?,"words":0..6? (words per caption, 0: whole lines),"wait":bool=true}"#,
            can_make,
            make,
            true,
        ),
        spec("captions.plan", "Plan Captions", r#"{"language":str?,"quality":str?}"#, has_seq, plan, false),
        spec(
            "captions.look",
            "Change Caption Style",
            r#"{"style":id?,"theme":id?,"clips":[id]? (default: every caption made from speech),"wait":bool=true}"#,
            has_titles,
            look,
            true,
        ),
        spec("captions.correct", "Correct Caption", r#"{"clip":id,"text":str}"#, has_titles, correct, true),
        spec("captions.clear", "Remove Captions", "{}", has_titles, clear, true),
        spec("transcript.setWord", "Correct Word", r#"{"word":n (as in transcript.inspect),"text":str}"#, has_seq, set_word, true),
    ]
}

fn can_make(s: &Session) -> std::result::Result<(), String> {
    has_seq(s)?;
    transcript::can_transcribe(s)
}

fn has_titles(s: &Session) -> std::result::Result<(), String> {
    has_seq(s)?;
    if titles(s).next().is_some() { Ok(()) } else { Err("there are no captions made from speech yet".into()) }
}

/// What was chosen last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choices {
    pub language: String,
    pub quality: String,
    pub style: String,
    pub words: usize,
}

impl Default for Choices {
    fn default() -> Self {
        Self { language: "auto".into(), quality: "best".into(), style: STYLE.into(), words: 3 }
    }
}

impl Choices {
    fn with(mut self, p: &Value) -> Choices {
        for (key, field) in [("language", &mut self.language), ("quality", &mut self.quality), ("style", &mut self.style)] {
            if let Some(v) = str_p(p, key).filter(|v| !v.is_empty()) {
                *field = v.to_string();
            }
        }
        if let Some(n) = u64_p(p, "words") {
            self.words = n.min(6) as usize;
        }
        self
    }

    /// The model that writes it down.
    pub fn model(&self) -> &'static str {
        match (self.language.as_str(), self.quality.as_str()) {
            (filmcraft_speech::HINGLISH, _) => catalogue::HINGLISH,
            (_, "fast") => FAST,
            _ => BEST,
        }
    }
}

// ------------------------------------------------------------------------------------------------
// The words
// ------------------------------------------------------------------------------------------------

/// The media of the sequence that people may speak in: heard clips that are not marked as music or
/// sound effects.
fn spoken(s: &Session, q: &Sequence) -> Vec<ItemId> {
    use filmcraft_project::essential::AudioType;
    let mut items = Vec::new();
    for it in q.audio_tracks.iter().filter(|t| t.enabled && !t.muted).flat_map(|t| &t.items).filter(|it| it.enabled) {
        let kind = it.essential.as_ref().map(|e| e.kind);
        let Some((media, m, _)) = s.project.resolve_media(it.item) else { continue };
        if m.info.has_audio() && !matches!(kind, Some(AudioType::Music | AudioType::Sfx)) && !items.contains(&media) {
            items.push(media);
        }
    }
    items
}

/// Whether `t` can stand for what `model` would hear in `language`.
fn fits(t: &Transcript, model: &str, language: &str) -> bool {
    let by_hand = matches!(t.source.as_str(), "" | "imported" | "manual");
    by_hand || t.source == model && (language == "auto" || t.language == language)
}

/// The spoken media that still has to be listened to, and how many seconds of it.
fn unheard(s: &Session, choices: &Choices) -> (Vec<ItemId>, f64) {
    let Some(q) = s.active_sequence() else { return Default::default() };
    // a recogniser the host installed names its own work
    let model = s.transcriber.as_ref().map_or_else(|| choices.model().to_string(), |t| t.id());
    let mut seconds = 0.0;
    let items = spoken(s, q).into_iter().filter(|item| {
        let known = s.project.transcripts.get(item).filter(|t| fits(t, &model, &choices.language));
        let missing: Vec<TimeRange> = transcript::used_ranges(s, *item).into_iter().filter(|r| known.is_none_or(|t| !t.has_heard(*r))).collect();
        seconds += missing.iter().map(|r| r.duration.seconds()).sum::<f64>();
        !missing.is_empty()
    });
    (items.collect(), seconds)
}

/// The captions of `words`: ranges of a few words each. `per` is how many words one may have, 0 for
/// lines as long as they fit. A caption never runs over a pause or the end of a sentence, and a
/// sentence is parted evenly.
pub fn part(words: &[SeqWord], per: usize) -> Vec<std::ops::Range<usize>> {
    let (per, most) = if per == 0 { (8, 36) } else { (per, 24) };
    let letters = |r: &std::ops::Range<usize>| words[r.clone()].iter().map(|w| w.text.chars().count() + 1).sum::<usize>().saturating_sub(1);
    let mut out = Vec::new();
    let mut from = 0;
    for i in 0..words.len() {
        let ends = words.get(i + 1).is_none_or(|next| {
            (next.start - words[i].end).seconds() > PAUSE
                || words[i].text.trim_end_matches(['"', '\'', '”', '’', ')']).ends_with(['.', '?', '!', '।', '…', '。'])
        });
        if !ends {
            continue;
        }
        let n = i + 1 - from;
        let edge = move |k: usize, parts: usize| from + (n * k).div_ceil(parts);
        let even = |parts: usize| (0..parts).map(move |k| edge(k, parts)..edge(k + 1, parts));
        let parts = (n.div_ceil(per)..=n).find(|parts| even(*parts).all(|r| r.len() == 1 || letters(&r) <= most)).unwrap_or(n);
        out.extend(even(parts));
        from = i + 1;
    }
    out
}

/// A caption to be made, or one to be made anew.
#[derive(Clone, Debug, PartialEq)]
struct Caption {
    replaces: Option<ClipId>,
    range: TimeRange,
    words: Vec<String>,
    said: Vec<f32>,
}

/// The captions of the sequence's words at the times they are shown.
fn captions(words: &[SeqWord], per: usize, rate: FrameRate) -> Vec<Caption> {
    let parts = part(words, per);
    let mut out: Vec<Caption> = Vec::new();
    for (k, r) in parts.iter().enumerate() {
        let start = rate.snap(words[r.start].start);
        let end = words[r.end - 1].end;
        let next = parts.get(k + 1).map(|n| rate.snap(words[n.start].start));
        let end = match next {
            Some(next) if (next - end).seconds() <= PAUSE => next,
            next => rate.snap_nearest(end + Tick::from_seconds_f64(LINGER)).min(next.unwrap_or(Tick(i64::MAX))),
        };
        let said = |t: Tick| (t - start).seconds().max(0.0) as f32;
        let texts = words[r.clone()].iter().map(|w| bare(&w.text, per));
        if end - start < rate.frame_duration() {
            // said within one picture: it belongs to the caption before
            if let Some(last) = out.last_mut() {
                let from = last.range.start;
                last.said.extend(words[r.clone()].iter().map(|w| (w.start - from).seconds().max(0.0) as f32));
                last.words.extend(texts);
            }
            continue;
        }
        out.push(Caption {
            replaces: None,
            range: TimeRange::from_bounds(start, end),
            words: texts.collect(),
            said: words[r.clone()].iter().map(|w| said(w.start)).collect(),
        });
    }
    out
}

/// A word as captions of a few words show it: without the full stops and commas of written text.
fn bare(word: &str, per: usize) -> String {
    if per == 0 {
        return word.to_string();
    }
    let cut = word.trim_end_matches(['.', ',', ';', ':', '।', '…']);
    if cut.is_empty() { word } else { cut }.to_string()
}

// ------------------------------------------------------------------------------------------------
// The titles
// ------------------------------------------------------------------------------------------------

/// The layer of a title that knows when its words are said, by effect index.
fn spoken_layer(it: &TrackItem) -> Option<usize> {
    layer_indices(&it.effects).into_iter().find(|i| it.effects[*i].layer.as_ref().is_some_and(|x| !x.said.is_empty()))
}

/// The captions made from speech in the active sequence, in order of time, with their words.
pub fn titles(s: &Session) -> impl Iterator<Item = (&TrackItem, &str)> {
    let tracks = s.active_sequence().into_iter().flat_map(|q| &q.video_tracks);
    tracks.flat_map(|t| &t.items).filter_map(|it| Some((it, text_of(&it.effects[spoken_layer(it)?]))))
}

fn text_of(e: &EffectInstance) -> &str {
    match e.param("text").map(|p| &p.value) {
        Some(ParamValue::Text(t)) => t,
        _ => "",
    }
}

/// A caption's layers, ready to be put in the sequence.
struct Made {
    caption: Caption,
    layers: Vec<EffectInstance>,
    meta: GraphicMeta,
}

/// What captions look like.
#[derive(Clone)]
struct Look {
    style: Style,
    theme: TextTheme,
    canvas: (u32, u32),
}

impl Look {
    fn build(&self, caption: Caption) -> Made {
        let (mut layers, meta) = self.style.build(&self.theme, self.canvas, Some(&[caption.words.join(" ")]));
        let at = layer_indices(&layers).get(studio::main_layer(&layers)).copied();
        if let Some(extra) = at.and_then(|i| layers.get_mut(i)).filter(|e| e.effect == TEXT_LAYER).and_then(|e| e.layer.as_mut()) {
            extra.said.clone_from(&caption.said);
        }
        Made { caption, layers, meta }
    }
}

/// Captions being made in the background. Which transcripts go with them is decided when the
/// listening ends, and all of it is stored at once when the titles are ready.
pub struct Pending {
    pub job: u64,
    epoch: u64,
    sequence: ItemId,
    label: &'static str,
    out: Arc<Mutex<Option<Vec<Made>>>>,
    heard: Vec<Recognised>,
    bases: Vec<(ItemId, transcript::Basis)>,
}

/// The job that makes captions now, listening included.
pub fn running(s: &Session) -> Option<u64> {
    s.caption_job.as_ref().map(|p| p.job).or_else(|| s.transcribe_jobs.iter().find(|j| j.then.is_some()).map(|j| j.job))
}

fn free(s: &Session, cmd: &str) -> Result<()> {
    if running(s).is_some() { Err(bad(cmd, "captions are being made already: wait for them, or cancel it in the Text panel")) } else { Ok(()) }
}

fn look_p(s: &Session, p: &Value, style: &str, cmd: &str) -> Result<Look> {
    Ok(Look { style: studio::find_style(s, style, cmd)?, theme: studio::theme_p(s, p, cmd)?, canvas: studio::frame(s)? })
}

fn make(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "captions.make";
    free(s, CMD)?;
    let choices = studio::prefs(s).captions.with(p);
    let look = look_p(s, p, &choices.style, CMD)?;
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    if spoken(s, q).is_empty() && transcript::sequence_words(s).is_empty() {
        return Err(bad(CMD, "there is no sound to listen to in this sequence"));
    }
    if ["language", "quality", "style", "words"].iter().any(|k| p.get(*k).is_some()) {
        let mut kept = studio::prefs(s);
        if kept.captions != choices {
            kept.captions = choices.clone();
            studio::keep_prefs(s, &kept)?;
        }
    }
    let (items, _) = unheard(s, &choices);
    let wait = bool_p(p, "wait").unwrap_or(true);
    let listen = json!({
        "items": items.iter().map(|i| i.0).collect::<Vec<_>>(), "used": true, "diarize": false,
        "model": choices.model(), "language": choices.language, "wait": wait
    });
    let then = Then { sequence, per: choices.words, look };
    if wait {
        return s.one_undo_step_or_none("Make Captions", |s| {
            if !items.is_empty() {
                s.execute("transcript.generate", listen)?;
            }
            let made: Vec<Made> = then.captions(s, &[])?.into_iter().map(|c| then.look.build(c)).collect();
            let n = made.len();
            store(s, sequence, made)?;
            Ok(json!({"job": null, "captions": n}))
        });
    }
    if items.is_empty() {
        let job = compose(s, then, Vec::new(), Vec::new())?;
        return Ok(json!({"job": job}));
    }
    let r = transcript::generate_then(s, &listen, then)?;
    Ok(json!({"job": r["job"]}))
}

/// What follows a transcription that was started for captions.
pub(crate) struct Then {
    sequence: ItemId,
    per: usize,
    look: Look,
}

impl Then {
    /// The captions, with the transcripts `heard` in place of those of the project.
    fn captions(&self, s: &Session, heard: &[Recognised]) -> Result<Vec<Caption>> {
        let q = s.project.sequence(self.sequence).ok_or(EngineError::NoSequence)?;
        let mut all = s.project.transcripts.clone();
        all.extend(heard.iter().map(|d| (d.item, Arc::new(d.transcript.clone()))));
        let words = tx::sequence_words(q, &all, |item| s.project.resolve_media(item).map(|(root, _, _)| root));
        if words.is_empty() {
            return Err(EngineError::Other("no speech was found in this sequence".into()));
        }
        Ok(captions(&words, self.per, q.settings.frame_rate))
    }
}

/// Build the titles in the background; `heard` is stored with them.
pub(crate) fn compose(s: &mut Session, then: Then, heard: Vec<Recognised>, bases: Vec<(ItemId, transcript::Basis)>) -> Result<u64> {
    let captions = then.captions(s, &heard)?;
    build(s, "Make Captions", then.sequence, then.look, captions, heard, bases)
}

fn build(
    s: &mut Session,
    label: &'static str,
    sequence: ItemId,
    look: Look,
    captions: Vec<Caption>,
    heard: Vec<Recognised>,
    bases: Vec<(ItemId, transcript::Basis)>,
) -> Result<u64> {
    use std::sync::atomic::Ordering::Relaxed;
    let job = crate::narration::new_job(s, label.into());
    let (prog, res, out) = (job.progress.clone(), job.result.clone(), Arc::<Mutex<Option<Vec<Made>>>>::default());
    prog.total.store(captions.len() as u64, Relaxed);
    s.caption_job = Some(Pending { job: job.id, epoch: s.document_epoch, sequence, label, out: out.clone(), heard, bases });
    let started = crate::narration::spawn(s, job, false, "cutkala-captions", move || {
        let t0 = web_time::Instant::now();
        let n = captions.len();
        let mut made = Vec::with_capacity(n);
        for caption in captions {
            if prog.cancel.load(Relaxed) {
                break;
            }
            made.push(look.build(caption));
            prog.done.fetch_add(1, Relaxed);
        }
        let done = made.len() == n;
        if done {
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
        }
        crate::narration::finish(&prog, &res, if done { Ok(format!("{n} captions")) } else { Err("stopped: nothing was changed".into()) }, t0);
    });
    if started.is_err() {
        s.caption_job = None;
    }
    started
}

/// Store finished captions. Called where finished transcriptions are.
pub(crate) fn poll(s: &mut Session) {
    use std::sync::atomic::Ordering;
    if s.trim_play.dynamic.is_some() {
        return;
    }
    let Some(p) = &s.caption_job else { return };
    let job = s.jobs.iter().find(|j| j.id == p.job);
    if job.is_some_and(|j| !j.progress.finished.load(Ordering::Acquire)) {
        return;
    }
    let cancelled = job.is_some_and(|j| j.progress.cancel.load(Ordering::Relaxed));
    let Some(p) = s.caption_job.take() else { return };
    let made = p.out.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(made) = made.filter(|_| !cancelled && p.epoch == s.document_epoch) else { return };
    let n = made.len();
    let stored = s.one_undo_step_or_none(p.label, |s| {
        if !p.heard.is_empty() {
            transcript::apply_transcripts(s, p.heard, &p.bases)?;
        }
        store(s, p.sequence, made)
    });
    match stored {
        Ok(()) => s.toast(if n == 1 { "1 caption is ready".to_string() } else { format!("{n} captions are ready") }),
        Err(e) => s.error_toast("captions.make", format!("Captions: {e}")),
    }
}

/// Put `made` into the sequence. New captions take the place of all that were made from speech
/// before; those that replace a clip keep its place.
fn store(s: &mut Session, sequence: ItemId, made: Vec<Made>) -> Result<()> {
    let label = "Make Captions";
    if made.iter().any(|m| m.caption.replaces.is_some()) {
        return s.edit(label, |pr, _| {
            let q = pr.sequence_mut(sequence).ok_or(EngineError::NoSequence)?;
            for m in made {
                // one that was deleted meanwhile stays away
                if let Some((_, it)) = m.caption.replaces.and_then(|clip| q.find_item_mut(clip)) {
                    studio::relayer(it, m.layers, m.meta);
                }
            }
            Ok(())
        });
    }
    s.edit(label, |pr, st| {
        remove(pr, sequence)?;
        let settings = pr.sequence(sequence).ok_or(EngineError::NoSequence)?.settings.clone();
        let (w, h, rate) = (settings.width, settings.height, settings.frame_rate);
        let source = crate::graphics::graphic_source(pr, w, h, rate);
        let mut items = Vec::new();
        for m in made {
            let r = m.caption.range;
            let mut it = pr
                .make_track_item(source, TrackKind::Video, r.start, TimeRange::new(Tick::ZERO, r.duration), rate)
                .ok_or_else(|| EngineError::Other("a caption could not be placed".into()))?;
            it.name = m.caption.words.join(" ").chars().take(40).collect();
            it.effects.extend(m.layers);
            it.graphic = Some(Box::new(m.meta));
            filmcraft_project::graphic::ensure_layer_uids(&mut it.effects);
            it.effects.iter_mut().for_each(|e| filmcraft_project::resolve_auto_points(e, (w, h), (w, h)));
            items.push(it);
        }
        let id = TrackId(pr.alloc_id());
        let q = pr.sequence_mut(sequence).ok_or(EngineError::NoSequence)?;
        let clear = |t: &Track| items.iter().all(|n| !t.items.iter().any(|it| it.range().overlaps(&n.range())));
        let at = q.video_tracks.iter().rposition(|t| t.name == TRACK && !t.locked && clear(t)).unwrap_or_else(|| {
            q.video_tracks.push(Track::new(id, TrackKind::Video, TRACK.into()));
            q.video_tracks.len() - 1
        });
        q.video_tracks[at].items.extend(items);
        q.video_tracks[at].sort();
        q.check().map_err(EngineError::Other)?;
        st.selection.clear();
        st.graphic_layers.clear();
        Ok(())
    })
}

/// Take away every caption made from speech, but those on locked tracks. How many there were.
fn remove(pr: &mut Project, sequence: ItemId) -> Result<usize> {
    let q = pr.sequence_mut(sequence).ok_or(EngineError::NoSequence)?;
    let mut n = 0;
    for t in q.video_tracks.iter_mut().filter(|t| !t.locked) {
        let before = t.items.len();
        t.items.retain(|it| spoken_layer(it).is_none());
        n += before - t.items.len();
    }
    Ok(n)
}

fn clear(s: &mut Session, _: &Value) -> Result<Value> {
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let n = s.edit("Remove Captions", |pr, st| {
        let n = remove(pr, sequence)?;
        let q = pr.sequence_mut(sequence).ok_or(EngineError::NoSequence)?;
        // the track goes too when it was only for them
        if q.video_tracks.len() > 1 {
            q.video_tracks.retain(|t| t.name != TRACK || !t.items.is_empty() || t.locked);
        }
        st.selection.retain(|c| q.find_item(*c).is_some());
        Ok(n)
    })?;
    Ok(json!({"captions": n}))
}

fn look(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "captions.look";
    free(s, CMD)?;
    let mut kept = studio::prefs(s);
    let choices = kept.captions.clone().with(&json!({"style": p.get("style")}));
    let look = look_p(s, p, &choices.style, CMD)?;
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let only: Option<Vec<u64>> = p.get("clips").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect());
    let captions: Vec<Caption> = titles(s)
        .filter(|(it, _)| only.as_ref().is_none_or(|only| only.contains(&it.id.0)))
        .filter_map(|(it, text)| {
            let said = it.effects[spoken_layer(it)?].layer.as_ref()?.said.clone();
            Some(Caption { replaces: Some(it.id), range: it.range(), words: text.split_whitespace().map(str::to_string).collect(), said })
        })
        .collect();
    if captions.is_empty() {
        return Err(bad(CMD, "no such captions"));
    }
    if only.is_none() && kept.captions != choices {
        kept.captions = choices;
        studio::keep_prefs(s, &kept)?;
    }
    let n = captions.len();
    if bool_p(p, "wait").unwrap_or(true) {
        let made = captions.into_iter().map(|c| look.build(c)).collect();
        s.one_undo_step_or_none("Change Caption Style", |s| store(s, sequence, made))?;
        return Ok(json!({"job": null, "captions": n}));
    }
    let job = build(s, "Change Caption Style", sequence, look, captions, Vec::new(), Vec::new())?;
    Ok(json!({"job": job, "captions": n}))
}

/// What `captions.make` would have to do: the model and whether it is here, and how much there is to
/// listen to.
pub struct Plan {
    pub model: &'static craft_asr::transcribe::models::ModelInfo,
    pub ready: bool,
    /// Seconds of sound still to be heard, and about how long that takes here.
    pub sound: f64,
    pub takes: f64,
}

pub fn plan_for(s: &Session, choices: &Choices) -> Option<Plan> {
    let model = catalogue::find(choices.model())?;
    let ready = s.transcriber.is_some() || transcript::model_ready(s, Some(model.id)).is_some_and(|(_, ready)| ready);
    let (_, sound) = unheard(s, choices);
    Some(Plan { model, ready, sound, takes: sound * crate::speech_models::pace(model.id) })
}

fn plan(s: &mut Session, p: &Value) -> Result<Value> {
    let choices = studio::prefs(s).captions.with(p);
    let plan = plan_for(s, &choices).ok_or_else(|| bad("captions.plan", "unknown model"))?;
    Ok(json!({
        "model": plan.model.id, "name": plan.model.name, "size": plan.model.size(), "ready": plan.ready,
        "soundSeconds": plan.sound, "takesSeconds": plan.takes, "choices": choices, "captions": titles(s).count()
    }))
}

// ------------------------------------------------------------------------------------------------
// Correcting
// ------------------------------------------------------------------------------------------------

/// Change the words of the caption `clip` to `text`, in its layer.
fn retext(s: &mut Session, clip: ClipId, text: &str, label: &str) -> Result<()> {
    let layer = s.active_sequence().and_then(|q| q.find_item(clip)).and_then(|(_, it)| spoken_layer(it));
    let layer = layer.ok_or_else(|| bad("captions.correct", format!("clip {} is not a caption made from speech", clip.0)))?;
    let props = serde_json::Map::from_iter([("text".to_string(), json!(text))]);
    let at = s.playhead();
    crate::graphics::set_props(s, clip, layer, &props, at, label, None)?;
    s.edit_sequence(label, |q, _, _| {
        let (_, it) = q.find_item_mut(clip).ok_or(filmcraft_edit::EditError::NoItem(clip))?;
        it.name = text.chars().take(40).collect();
        Ok(())
    })
}

/// Put `new` in place of the words `r` of `t`. As many as before keep their times one by one; else
/// they share the time by length.
fn replace_words(t: &mut Transcript, mut r: std::ops::Range<usize>, new: &[String]) {
    let mut new = new.to_vec();
    if r.is_empty() && !new.is_empty() {
        // put in between: they share the time of a neighbour
        if r.start > 0 {
            r.start -= 1;
            new.insert(0, t.words[r.start].text.clone());
        } else if let Some(first) = t.words.first() {
            r.end = 1;
            new.push(first.text.clone());
        }
    }
    let Some(first) = t.words.get(r.start).cloned() else { return };
    if new.len() == r.len() {
        for (w, text) in t.words[r].iter_mut().zip(new) {
            w.confidence = if w.text == text { w.confidence } else { 1.0 };
            w.text = text;
        }
        return;
    }
    let (from, to) = (first.start, t.words[r.end - 1].end);
    let letters: usize = new.iter().map(|w| w.chars().count()).sum::<usize>().max(1);
    let mut before = 0;
    let at = |letters_before: usize| from + Tick((i128::from((to - from).0) * letters_before as i128 / letters as i128) as i64);
    let words: Vec<_> = new
        .into_iter()
        .map(|text| {
            let start = at(before);
            before += text.chars().count();
            filmcraft_project::Word { text, start, end: at(before), confidence: 1.0, ..first.clone() }
        })
        .collect();
    t.words.splice(r, words);
}

/// Change the words `r` of `heard` (all of one recording, one after another) in its transcript.
fn retranscribe(s: &mut Session, heard: &[SeqWord], r: std::ops::Range<usize>, new: &[String], label: &str) -> Result<bool> {
    let Some(first) = heard.get(r.start.min(heard.len().saturating_sub(1))) else { return Ok(false) };
    let (item, base) = (first.item, first.index - r.start.min(heard.len() - 1));
    if !heard.iter().enumerate().all(|(i, w)| w.item == item && w.index == base + i) {
        return Ok(false);
    }
    s.edit(label, |pr, _| {
        let Some(t) = pr.transcripts.get_mut(&item) else { return Ok(false) };
        replace_words(Arc::make_mut(t), base + r.start..base + r.end, new);
        Ok(true)
    })
}

fn correct(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "captions.correct";
    let clip = ClipId(u64_p(p, "clip").ok_or_else(|| bad(CMD, "need `clip`"))?);
    let text = str_p(p, "text").ok_or_else(|| bad(CMD, "need `text`"))?.split_whitespace().collect::<Vec<_>>().join(" ");
    let found = titles(s).find(|(it, _)| it.id == clip).map(|(it, old)| (it.range(), old.to_string()));
    let (range, old) = found.ok_or_else(|| bad(CMD, format!("clip {} is not a caption made from speech", clip.0)))?;
    if text == old {
        return Ok(json!({"changed": false}));
    }
    if text.is_empty() {
        s.edit_sequence("Remove Caption", |q, _, st| {
            q.video_tracks.iter_mut().for_each(|t| t.items.retain(|it| it.id != clip));
            st.selection.retain(|c| *c != clip);
            Ok(())
        })?;
        return Ok(json!({"changed": true, "removed": true}));
    }
    let heard: Vec<SeqWord> = transcript::sequence_words(s).into_iter().filter(|w| range.contains(Tick(w.start.0 + (w.end - w.start).0 / 2))).collect();
    let words = |t: &str| t.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let (was, new) = (words(&old), words(&text));
    s.one_undo_step_or_none("Correct Caption", |s| {
        retext(s, clip, &text, "Correct Caption")?;
        let mut known = false;
        if heard.len() == was.len() {
            let most = was.len().min(new.len());
            let head = was.iter().zip(&new).take(most).take_while(|(a, b)| a == b).count();
            let tail = was.iter().rev().zip(new.iter().rev()).take(most - head).take_while(|(a, b)| a == b).count();
            known = retranscribe(s, &heard, head..was.len() - tail, &new[head..new.len() - tail], "Correct Caption")?;
        }
        Ok(json!({"changed": true, "transcript": known}))
    })
}

fn set_word(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "transcript.setWord";
    let all = transcript::sequence_words(s);
    let i = u64_p(p, "word").ok_or_else(|| bad(CMD, "need `word`"))? as usize;
    let word = all.get(i).cloned().ok_or_else(|| bad(CMD, format!("there is no word {i}")))?;
    let new: Vec<String> = str_p(p, "text").ok_or_else(|| bad(CMD, "need `text`"))?.split_whitespace().map(str::to_string).collect();
    // the caption that shows it, and which of its words it is
    let middle = Tick(word.start.0 + (word.end - word.start).0 / 2);
    let shown = titles(s).find(|(it, _)| it.range().contains(middle)).and_then(|(it, text)| {
        let said = &it.effects[spoken_layer(it)?].layer.as_ref()?.said;
        let at = (word.start - it.start + it.source_in).seconds() as f32;
        let (j, far) = said.iter().map(|t| (t - at).abs()).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
        (far < 0.25).then(|| (it.id, text.split_whitespace().map(str::to_string).collect::<Vec<_>>(), j))
    });
    let spoken = word.text.clone();
    s.one_undo_step_or_none("Correct Word", |s| {
        retranscribe(s, &[word], 0..1, &new, "Correct Word")?;
        let mut caption = None;
        if let Some((clip, mut words, j)) = shown.filter(|(_, words, j)| *j < words.len()) {
            // it may show words without their full stops
            let written = words[j] == spoken && bare(&spoken, 1) != spoken;
            let per = usize::from(!written);
            words.splice(j..=j, new.iter().map(|w| bare(w, per)));
            if words.is_empty() {
                s.edit_sequence("Correct Word", |q, _, _| {
                    q.video_tracks.iter_mut().for_each(|t| t.items.retain(|it| it.id != clip));
                    Ok(())
                })?;
            } else {
                retext(s, clip, &words.join(" "), "Correct Word")?;
                caption = Some(clip.0);
            }
        }
        Ok(json!({"caption": caption}))
    })
}

#[cfg(test)]
#[path = "auto_captions_tests.rs"]
mod tests;
