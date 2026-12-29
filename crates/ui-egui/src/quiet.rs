//! Keeping the picture ahead of the rest of the window: while it moves (playback, a drag of the
//! playhead), the panels that don't follow the playhead are shown as they were, and drawn again only
//! as often as their contents need. Drawing them all took longer than a picture lasts.
//!
//! Only looking is slowed down. A panel the pointer is over or that holds the focus runs in every
//! pass ([`MemoView`]'s rule), and a key, a click or an edit has everything drawn at once.

use std::hash::{DefaultHasher, Hash, Hasher};

use craft::ui::contract::{MemoKey, MemoProps, MemoView};

use crate::FilmcraftApp;
use crate::dock::PanelKind;

/// How often the menus and the commands' states are worked out, a second.
const RATE: f64 = 4.0;
/// How long everything is drawn in every pass after the user did something, in seconds.
const AWAKE_S: f64 = 0.15;
/// Playhead moves closer together than this are a drag.
const DRAG_S: f64 = 0.25;

#[derive(Default)]
pub(crate) struct Quiet {
    /// The sequence shown and its playhead.
    playhead: Option<(Option<filmcraft_project::ItemId>, filmcraft_time::Tick)>,
    /// When the playhead moved last, and the time before.
    moves: [f64; 2],
    acted: f64,
    /// The pass's time while the picture moves and nobody does anything else.
    now: Option<f64>,
    /// What an edit or a new selection changes.
    state: u64,
}

impl Quiet {
    /// A number that stays the same while `what` need not be drawn or worked out again. None: it is
    /// needed in every pass.
    pub(crate) fn version(&self, what: impl Hash) -> Option<u64> {
        self.version_at(what, RATE)
    }

    /// [`Self::version`], changing `rate` times a second (0: only with an edit or a new selection).
    fn version_at(&self, what: impl Hash, rate: f64) -> Option<u64> {
        let now = self.now?;
        let mut h = DefaultHasher::new();
        what.hash(&mut h);
        // each at its own moment, so they don't all come in one pass
        let phase = (h.finish() % 64) as f64 / 64.0;
        self.state.hash(&mut h);
        ((now * rate + phase) as u64).hash(&mut h);
        Some(h.finish())
    }
}

impl FilmcraftApp {
    /// Once a frame, before anything is drawn.
    pub(crate) fn note_quiet(&mut self, ctx: &egui::Context) {
        use egui::Event;
        let (now, acted) = ctx.input(|i| {
            let acts = |e: &Event| !matches!(e, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::PointerGone | Event::WindowFocused(_));
            (i.time, i.events.iter().any(acts))
        });
        let q = &mut self.quiet;
        if acted {
            q.acted = now;
        }
        let playhead = (self.session.state.active_sequence, self.session.playhead());
        match q.playhead.replace(playhead) {
            Some(last) if last.0 == playhead.0 => {
                if last.1 != playhead.1 {
                    q.moves = [now, q.moves[0]];
                }
            }
            _ => q.moves = [f64::NEG_INFINITY; 2],
        }
        let dragged = (0.0..DRAG_S).contains(&(now - q.moves[0])) && q.moves[0] - q.moves[1] < DRAG_S;
        let moving = self.playback.playing || self.source_playback.clock.playing || dragged;
        q.now = (moving && !(0.0..AWAKE_S).contains(&(now - q.acted))).then_some(now);
        if dragged {
            // the pass that shows every panel as it is once the drag ends
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(DRAG_S));
        }
        let mut h = DefaultHasher::new();
        (
            std::sync::Arc::as_ptr(&self.session.project) as usize,
            self.session.render_revision(),
            &self.session.state.selection,
            self.session.state.source_item,
            crate::i18n::generation(),
        )
            .hash(&mut h);
        self.quiet.state = h.finish();
    }
}

/// How often `panel` is drawn while the picture moves, a second. None: in every pass.
fn rate(panel: PanelKind) -> Option<f64> {
    use PanelKind as P;
    match panel {
        // what an edit or a selection changes; one drawing of Properties outlasts a picture
        P::Properties
        | P::LumetriColor
        | P::Effects
        | P::EssentialGraphics
        | P::EssentialSound
        | P::History
        | P::Info
        | P::Markers
        | P::Metadata
        | P::ProjectNotes
        | P::Tools => Some(0.0),
        // what background work fills in
        P::Project | P::Bin(_) | P::MediaBrowser | P::Libraries | P::Luts | P::TextToSpeech | P::Script | P::Events => Some(1.0),
        // its playhead moves; a drag there has the pointer over it, which draws it in every pass
        P::Timeline => Some(30.0),
        // levels
        P::AudioTrackMixer | P::AudioClipMixer => Some(20.0),
        _ => None,
    }
}

struct Panel<'a> {
    app: &'a mut FilmcraftApp,
    panel: PanelKind,
    version: Option<u64>,
}

impl MemoProps for Panel<'_> {
    fn key(&self, key: &mut MemoKey) {
        key.feed_hash(self.panel.id().as_str());
        match &self.version {
            Some(version) => key.feed_hash(version),
            None => key.changes_every_pass(),
        }
    }
}

/// A panel's body in `ui`, which is `rect`: drawn, or while it is quiet shown as last drawn.
pub(crate) fn show_panel(app: &mut FilmcraftApp, ui: &mut egui::Ui, panel: PanelKind, rect: egui::Rect) {
    let Some(rate) = rate(panel) else {
        crate::panels::show(app, ui, panel, rect);
        return;
    };
    let version = app.quiet.version_at(panel.id(), rate);
    let _ = MemoView::new("panel body", Panel { app, panel, version }, |p: &mut Panel<'_>, ui: &mut egui::Ui| {
        let rect = ui.max_rect();
        crate::panels::show(p.app, ui, p.panel, rect);
    })
    .show(ui);
}
