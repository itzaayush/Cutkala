//! HDR timelines (`sequence.hdr`) and when HDR is worth it (`sequence.hdrAdvice`).
//!
//! An HDR timeline is edited and shown like any other; only its exports differ
//! ([`filmcraft_export::ExportSettings::hdr`]). HDR is offered for clips that need it: recorded in HDR, and
//! somewhere brighter than the white of a title. How bright a clip gets is looked up in a few of its
//! pictures, in the background.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_color::{ColorPipeline, ColorSpace, REFERENCE_WHITE_NITS, WorkingSpace};
use filmcraft_export::{ExportSettings, Format, HdrSignal};
use filmcraft_media::{FrameRequest, SharedSource};
use filmcraft_project::{ItemId, ItemKind, Project, Sequence};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bool_p, has_seq};
use crate::{EngineError, Result, Session};

/// Pictures looked at in each clip, and how much brighter than white one has to get, with all but this
/// share of its pixels left out.
const LOOKED_AT: i64 = 6;
const BRIGHTER: f32 = 1.15;
const SPECKS: f32 = 0.0005;
const DEEPEST: usize = 8;

/// The brightest light found in each HDR clip (white = 1); None while it is looked for.
#[derive(Clone, Default)]
pub struct Peaks(Arc<Mutex<HashMap<ItemId, Option<f32>>>>);

/// Whether HDR makes sense for a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    /// Some clip is brighter than standard colour can show.
    Useful,
    /// Not one clip is HDR.
    NoHdrClips,
    /// There are HDR clips, but none gets brighter than white.
    NotBright,
    /// The clips are being looked at.
    Looking,
}

impl Advice {
    pub fn id(self) -> &'static str {
        match self {
            Advice::Useful => "useful",
            Advice::NoHdrClips => "noHdrClips",
            Advice::NotBright => "notBright",
            Advice::Looking => "looking",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Advice::Useful => "This timeline has HDR clips. An HDR file keeps their bright lights on HDR screens.",
            Advice::NoHdrClips => {
                "No clip in this timeline was recorded in HDR. An HDR file would look the same as a standard one, and fewer apps show it correctly. Standard is the better choice."
            }
            Advice::NotBright => {
                "The HDR clips in this timeline are never brighter than ordinary white. An HDR file would look nearly the same as a standard one. Standard is the better choice."
            }
            Advice::Looking => "Looking at how bright the HDR clips are…",
        }
    }
}

/// Whether the exports of `q` are HDR unless told otherwise.
pub fn is_hdr(q: &Sequence) -> bool {
    q.settings.hdr || q.settings.color.working.is_hdr()
}

/// The HDR footage in the enabled video tracks of `q`, nested sequences included.
fn hdr_items(project: &Project, q: &Sequence, depth: usize, out: &mut BTreeSet<ItemId>) {
    for it in q.video_tracks.iter().filter(|t| t.enabled).flat_map(|t| &t.items).filter(|i| i.enabled) {
        match project.item(it.item).map(|p| &p.kind) {
            Some(ItemKind::Sequence(nested)) if depth < DEEPEST => hdr_items(project, nested, depth + 1, out),
            Some(ItemKind::Media(_) | ItemKind::Subclip { .. }) => {
                let Some((_, media, _)) = project.resolve_media(it.item) else { continue };
                let space = media.interpret.color_space.or_else(|| Some(ColorSpace::from_info(&media.info.video.as_ref()?.color)));
                if space.is_some_and(ColorSpace::is_hdr) {
                    out.insert(it.item);
                }
            }
            _ => {}
        }
    }
}

/// The brightest light of a few pictures of `source`, white = 1.
fn brightest(project: &Project, item: ItemId, source: &SharedSource) -> f32 {
    let pipe = ColorPipeline { working: WorkingSpace::Rec2100Hlg, ..ColorPipeline::REC709 };
    let length = source.info().duration.0;
    let light = |i: i64| {
        let time = Tick(length / LOOKED_AT * i + length / (2 * LOOKED_AT));
        let frame = source.video_frame(FrameRequest { time, scale: 0.25 }).ok()?;
        let n = (frame.width.max(frame.height) as usize / 960).max(1);
        let picture = filmcraft_render::colorman::decode(project, item, &frame, n, &pipe);
        let mut light: Vec<f32> = picture.px.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1]).max(p[2])).collect();
        let at = light.len().checked_sub(1 + (light.len() as f32 * SPECKS) as usize)?;
        Some(*light.select_nth_unstable_by(at, f32::total_cmp).1)
    };
    (0..LOOKED_AT).filter_map(light).fold(0.0, f32::max)
}

/// Whether HDR makes sense for `q`. The first call for a clip starts looking at it.
pub fn advice(s: &Session, q: &Sequence) -> Advice {
    let mut items = BTreeSet::new();
    hdr_items(&s.project, q, 0, &mut items);
    if items.is_empty() {
        return Advice::NoHdrClips;
    }
    let mut looking = false;
    let mut unknown = Vec::new();
    {
        let mut peaks = s.hdr_peaks.0.lock().unwrap_or_else(PoisonError::into_inner);
        for item in items {
            match peaks.get(&item) {
                Some(Some(light)) if *light > BRIGHTER => return Advice::Useful,
                Some(Some(_)) => {}
                Some(None) => looking = true,
                None => {
                    if let Some(source) = s.source(item) {
                        peaks.insert(item, None);
                        unknown.push((item, source));
                    }
                }
            }
        }
    }
    if unknown.is_empty() {
        return if looking { Advice::Looking } else { Advice::NotBright };
    }
    let (peaks, project) = (s.hdr_peaks.clone(), s.project.clone());
    let look = move || {
        for (item, source) in unknown {
            let light = brightest(&project, item, &source);
            log::debug!("HDR clip {}: up to {:.0} cd/m²", item.0, light * REFERENCE_WHITE_NITS as f32);
            peaks.0.lock().unwrap_or_else(PoisonError::into_inner).insert(item, Some(light));
        }
    };
    if cfg!(target_arch = "wasm32") || std::thread::Builder::new().name("cutkala-hdr".into()).spawn(look).is_err() {
        // nothing measured: HDR footage is taken at its word
        return Advice::Useful;
    }
    Advice::Looking
}

/// An export of an HDR timeline is HDR when nothing else was asked for and the format can hold it.
/// (H.264 is asked for by name or by its presets, for players that take nothing newer.)
pub(crate) fn follow_timeline(project: &Project, seq: ItemId, settings: &mut ExportSettings) {
    let holds = match settings.video_format() {
        Format::Hevc | Format::Av1 => filmcraft_export::hdr_available(settings.video_format()),
        Format::ProRes | Format::DnxHr | Format::Apv => true,
        _ => false,
    };
    if holds && settings.hdr.is_none() && !settings.sdr && project.sequence(seq).is_some_and(|q| q.settings.hdr && !q.settings.color.working.is_hdr()) {
        settings.hdr = Some(HdrSignal::Hlg);
    }
}

fn report(s: &Session) -> Result<Value> {
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let advice = advice(s, q);
    Ok(json!({"hdr": is_hdr(q), "advice": advice.id(), "message": advice.text(), "canExport": filmcraft_export::hdr_available(Format::Hevc)}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let now = s.active_sequence().is_some_and(is_hdr);
    let on = bool_p(p, "on").unwrap_or(!now);
    if on != now {
        s.edit(if on { "HDR Timeline" } else { "Standard Timeline" }, |pr, _| {
            let q = pr.sequence_mut(id).ok_or(EngineError::NoSequence)?;
            q.settings.hdr = on;
            if !on && q.settings.color.working.is_hdr() {
                q.settings.color.working = WorkingSpace::Rec709;
                q.settings.working_space = WorkingSpace::Rec709.label().into();
            }
            Ok(())
        })?;
    }
    report(s)
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "sequence.hdr",
            label: "HDR Timeline",
            menu: &["Sequence"],
            shortcut: None,
            params: r#"{"on":bool?}"#,
            enabled: has_seq,
            run: set,
            journal: true,
            named: NamedKeys::NONE,
        },
        CommandSpec {
            id: "sequence.hdrAdvice",
            label: "Is HDR Worth It",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: always,
            run: |s, _| report(s),
            journal: false,
            named: NamedKeys::NONE,
        },
    ]
}
