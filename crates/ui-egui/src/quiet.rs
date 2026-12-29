//! Keeping the picture ahead of the rest of the window: while it moves (playback, a drag of the
//! playhead), the panels that don't follow the playhead are drawn again a few times a second, and
//! shown as they were in between. Drawing them all took longer than a picture lasts.
//!
//! Only looking is slowed down. A panel the pointer is over or that holds the focus runs in every
//! pass ([`MemoView`]'s rule), and a key, a click or an edit has everything drawn at once.

use std::hash::{DefaultHasher, Hash, Hasher};

use craft::ui::contract::{MemoKey, MemoProps, MemoView};

use crate::FilmcraftApp;
use crate::dock::PanelKind;

/// How often a quiet panel is drawn, a second.
const RATE: f64 = 4.0;
/// How long everything is drawn in every pass after the user did something, in seconds.
const AWAKE_S: f64 = 0.15;
/// Playhead moves closer together than this are a drag.
const DRAG_S: f64 = 0.25;

#[derive(Default)]
pub(crate) struct Quiet {
    playhead: Option<filmcraft_time::Tick>,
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
        let now = self.now?;
        let mut h = DefaultHasher::new();
        what.hash(&mut h);
        // each at its own moment, so they don't all come in one pass
        let phase = (h.finish() % 64) as f64 / 64.0;
        self.state.hash(&mut h);
        ((now * RATE + phase) as u64).hash(&mut h);
        Some(h.finish())
    }
}

impl FilmcraftApp {
    /// Once a frame, before anything is drawn.
    pub(crate) fn note_quiet(&mut self, ctx: &egui::Context) {
        use egui::Event;
        let (now, acted) = ctx.input(|i| {
            let acts = |e: &Event| {
                !matches!(e, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::PointerGone | Event::WindowFocused(_))
            };
            (i.time, i.events.iter().any(acts))
        });
        let q = &mut self.quiet;
        if acted {
            q.acted = now;
        }
        let playhead = self.session.playhead();
        if q.playhead.replace(playhead).is_some_and(|last| last != playhead) {
            q.moves = [now, q.moves[0]];
        }
        let near = |at: f64| (0.0..DRAG_S).contains(&(now - at));
        let dragged = near(q.moves[0]) && q.moves[0] - q.moves[1] < DRAG_S;
        let moving = self.playback.playing || self.source_playback.clock.playing || dragged;
        q.now = (moving && !(0.0..AWAKE_S).contains(&(now - q.acted))).then_some(now);
        if dragged {
            // the pass that shows every panel as it is once the drag ends
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(DRAG_S));
        }
        let mut h = DefaultHasher::new();
        (std::sync::Arc::as_ptr(&self.session.project) as usize, &self.session.state.selection, self.session.state.source_item, crate::i18n::generation())
            .hash(&mut h);
        self.quiet.state = h.finish();
    }
}

/// Whether `panel` shows nothing that must keep up with the playhead.
fn follows_no_playhead(panel: PanelKind) -> bool {
    use PanelKind as P;
    matches!(
        panel,
        P::Project
            | P::Bin(_)
            | P::MediaBrowser
            | P::Libraries
            | P::Info
            | P::Effects
            | P::Markers
            | P::History
            | P::Metadata
            | P::Tools
            | P::LumetriColor
            | P::Luts
            | P::EssentialGraphics
            | P::EssentialSound
            | P::TextToSpeech
            | P::Properties
            | P::Script
            | P::Events
            | P::ProjectNotes
    )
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
    if !follows_no_playhead(panel) {
        crate::panels::show(app, ui, panel, rect);
        return;
    }
    let version = app.quiet.version(panel.id());
    let _ = MemoView::new("panel body", Panel { app, panel, version }, |p: &mut Panel<'_>, ui: &mut egui::Ui| {
        let rect = ui.max_rect();
        crate::panels::show(p.app, ui, p.panel, rect);
    })
    .show(ui);
}
