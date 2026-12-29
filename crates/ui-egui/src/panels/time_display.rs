//! The active sequence's time display format (Sequence Settings ▸ Display Format: Timecode,
//! Feet + Frames 35mm / 16mm, Frames) for the panels that show a time, and the menu on the
//! Timeline's and monitors' current times that changes it without opening the dialog.
//!
//! Automation ids: `<field>.display.<id>` in the menu of `<field>` (`timeline.timecode`,
//! `program.timecode`, `source.timecode`), e.g. `timeline.timecode.display.frames`. The menu runs
//! `sequence.settings {"videoDisplay": "<id>"}`, so it is one undo step, as in the dialog.

use craft::ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft::ui::menu::{Menu, MenuItem};
use filmcraft_time::TimeDisplay;
use serde_json::json;

use crate::FilmcraftApp;
use crate::dock::PanelKind;
use crate::i18n::t;

/// The display format of the active sequence (Timecode without one). The monitors, the Timeline
/// and the other panels all show time in it.
pub fn current(app: &FilmcraftApp) -> TimeDisplay {
    app.session.active_sequence().map(|q| q.settings.display).unwrap_or_default()
}

/// The context menu of the current-time field `field`, whose automation id is `key`: the display
/// formats. Nothing without an active sequence, whose setting this is.
pub fn menu(app: &mut FilmcraftApp, ui: &mut egui::Ui, field: &egui::Response, key: &str) {
    if app.session.active_sequence().is_none() {
        return;
    }
    let shown = Menu::context(tl!("Display Format"), field).show(ui, |ui, _| rows(app, ui, key));
    let (open, closed) = (shown.inner.is_some(), shown.output.closed.is_some());
    let typing = leave_untyped(ui, field, open, closed);
    // Space plays the panel in focus, and only a primary press moves that by itself: choosing a format
    // on the Timeline's time while the Source monitor had it would play the source
    if open || closed {
        let panel = match key.split('.').next() {
            Some("source") => PanelKind::Source,
            Some("program") => PanelKind::Program,
            _ => PanelKind::Timeline,
        };
        app.ui.focused = panel;
        if closed && !typing {
            app.dock_focus = Some(panel);
        }
    }
}

/// Passes after the menu is gone in which the framework may still hand its focus on.
const FOCUS_SETTLES: u8 = 3;

#[derive(Clone, Copy, Default)]
struct MenuFocus {
    /// The field was being typed in before the menu opened.
    typing: bool,
    /// The menu was closed: it may still be fading out.
    closed: bool,
    /// The passes left to watch.
    left: u8,
}

/// The closing menu gives the focus to its field, which then takes typing, so Space would no longer
/// play: a field that was not being typed in when its menu opened lets go of it again. It does so
/// from the pass the menu closes in, not once it has faded out (`shown` until then). Whether the field
/// was being typed in.
fn leave_untyped(ui: &egui::Ui, field: &egui::Response, shown: bool, closed: bool) -> bool {
    let ctx = ui.ctx();
    let focused = ctx.memory(|m| m.focused()).filter(|id| ctx.read_response(*id).is_some_and(|at| field.rect.contains_rect(at.rect)));
    let id = field.id.with("display format menu");
    let mut state: MenuFocus = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    state.closed = (state.closed || closed) && !field.secondary_clicked();
    if shown && !state.closed {
        state.left = FOCUS_SETTLES;
    } else if shown || state.left > 0 {
        if let Some(focused) = focused.filter(|_| !state.typing) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        state.left = if shown { FOCUS_SETTLES } else { state.left - 1 };
        ctx.request_repaint();
    } else {
        state = MenuFocus { typing: focused.is_some(), ..Default::default() };
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    state.typing
}

/// The rows of that menu: the video display formats, the sequence's own one marked.
fn rows(app: &mut FilmcraftApp, ui: &mut egui::Ui, key: &str) {
    let now = current(app);
    for format in TimeDisplay::VIDEO {
        let row = MenuItem::new(t(format.label())).radio_mark(format == now).automation_key(format!("{key}.display.{}", format.id()));
        // the format it is in already is no edit
        if row.show(ui).ran
            && format != now
            && let Err(e) = app.session.execute("sequence.settings", json!({"videoDisplay": format.id()}))
        {
            app.ui.status = e.to_string();
        }
    }
}
