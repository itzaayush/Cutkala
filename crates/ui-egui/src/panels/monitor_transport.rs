//! The playback buttons under a monitor: the five everyone needs in the middle, the rest at the end of the bar, and
//! what has no room or was put away in a More menu.

use craft::behavior::IconId;
use craft::theme::Variant;
use craft::timeline::ui::{TransportButton as B, TransportLook, TransportWords};
use craft::ui::buttons::{ActiveLook, IconButton, ToggleButton};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::Divider;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Env;
use craft::ui::style::GlyphRole;
use egui::{Rect, Shape, pos2, vec2};
use filmcraft_time::Tick;
use serde_json::json;

use crate::{
    FilmcraftApp,
    look::color,
    panels::{monitor::Which, monitor_view},
    retouch::Since,
};

/// The side of the Play button, and of the four beside it.
const PLAY: f32 = 40.0;
const STEP: f32 = 30.0;
const GAP: f32 = 4.0;
/// The width of the playback buttons.
pub(crate) const CLUSTER: f32 = PLAY + 4.0 * (STEP + GAP);
/// A button at the end of the bar.
const SMALL: f32 = 28.0;
/// More of them than this read as clutter.
const MOST_SHOWN: usize = 6;

/// A button outside the playback five: its command, icon and name.
struct Extra {
    id: &'static str,
    icon: IconId,
    label: String,
    toggle: bool,
}

/// The buttons beside the playback five, in the order they are shown.
fn extras(ui: &egui::Ui, which: Which) -> Vec<Extra> {
    let words = Env::of(ui).words::<TransportWords>();
    let extra = |button: B, label: &str, id| Extra { id, icon: button.icon_in(TransportLook::Media, false), label: label.to_owned(), toggle: false };
    let source = which == Which::Source;
    let mut items = vec![
        extra(B::AddMarker, words.add_marker.as_str(), "markers.add"),
        extra(B::MarkIn, words.mark_in.as_str(), if source { "src.markIn" } else { "markers.markIn" }),
        extra(B::MarkOut, words.mark_out.as_str(), if source { "src.markOut" } else { "markers.markOut" }),
    ];
    if source {
        items.push(extra(B::Insert, words.insert.as_str(), "source.insert"));
        items.push(extra(B::Overwrite, words.overwrite.as_str(), "source.overwrite"));
    }
    items.push(extra(B::ExportFrame, words.export_frame.as_str(), "exportFrame"));
    items.push(extra(B::GoToIn, words.go_to_in.as_str(), if source { "src.goIn" } else { "markers.goToIn" }));
    items.push(extra(B::GoToOut, words.go_to_out.as_str(), if source { "src.goOut" } else { "markers.goToOut" }));
    let own = |id, icon, label: &str, toggle| Extra { id, icon: IconId::new(icon), label: label.to_owned(), toggle };
    if !source {
        items.push(own("playhead.prevEdit", "previous_edit", tl!("Go to Previous Edit Point"), false));
        items.push(own("playhead.nextEdit", "next_edit", tl!("Go to Next Edit Point"), false));
        items.push(extra(B::Lift, words.lift.as_str(), "sequence.lift"));
        items.push(extra(B::Extract, words.extract.as_str(), "sequence.extract"));
    }
    items.push(own("media.toggleProxies", "proxy", tl!("Toggle Proxies"), true));
    if !source {
        items.push(Extra { toggle: true, ..extra(B::Loop, words.loop_playback.as_str(), "playback.loop") });
    }
    items
}

/// Whether looping is on for `which`.
pub(crate) fn loop_on(app: &FilmcraftApp, which: Which) -> bool {
    if which == Which::Source { app.source_playback.clock.looping } else { app.playback.looping }
}

fn is_on(app: &FilmcraftApp, which: Which, id: &str) -> bool {
    match id {
        "playback.loop" => loop_on(app, which),
        "media.toggleProxies" => app.session.media.use_proxies(),
        _ => false,
    }
}

/// `hidden` with the button `id` put into the More menu, or taken out of it. Ids this version does not know stay.
fn put_away(hidden: &mut Vec<String>, id: &str, away: bool) {
    hidden.retain(|h| h != id);
    if away {
        hidden.push(id.to_owned());
    }
}

/// To the start, a frame back, Play, a frame on, to the end: around `centre`.
pub(crate) fn playback(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, centre: egui::Pos2) {
    let source = which == Which::Source;
    let prefix = monitor_view::prefix(which);
    let playing = if source { app.source_playback.clock.playing } else { app.program_playing() };
    let words = Env::of(ui).words::<TransportWords>();
    let tokens = Env::of(ui).tokens.clone();
    let mut pressed = None;
    let mut x = centre.x - CLUSTER / 2.0;
    let mut place = |side: f32| {
        let rect = Rect::from_center_size(pos2(x + side / 2.0, centre.y), vec2(side, side));
        x += side + GAP;
        rect
    };
    let (start, back) = (place(STEP), place(STEP));
    let play = place(PLAY);
    let (on, end) = (place(STEP), place(STEP));
    let steps = [
        (start, if source { "src.start" } else { "playhead.start" }, "step_back_filled", tl!("Go to Start (Home)")),
        (back, if source { "src.stepBack" } else { "playhead.stepBack" }, "chevron_left", words.step_back.as_str()),
        (on, if source { "src.stepFwd" } else { "playhead.stepForward" }, "chevron_right", words.step_forward.as_str()),
        (end, if source { "src.end" } else { "playhead.end" }, "step_forward_filled", tl!("Go to End (End)")),
    ];
    for (at, (rect, id, icon, label)) in steps.into_iter().enumerate() {
        let button = IconButton::new(IconId::new(icon)).label(label.to_owned()).glyphs(GlyphRole::Tool).automation_key(format!("{prefix}.transport.{id}"));
        if button.show_at(ui, rect).response.clicked() {
            pressed = Some(id);
        }
        // Play stands between the steps for the keyboard as it does for the eye.
        if at == 1 && play_button(ui, &tokens, play, playing, words.play_stop.as_str(), prefix, source) {
            pressed = Some(if source { "source.playback.toggle" } else { "playback.toggle" });
        }
    }
    if let Some(id) = pressed {
        invoke(app, ui.ctx(), which, id);
    }
}

fn play_button(ui: &mut egui::Ui, tokens: &craft::ui::style::UiTokens, rect: Rect, playing: bool, label: &str, prefix: &str, source: bool) -> bool {
    let c = &tokens.tokens().color;
    let hovered = ui.rect_contains_pointer(rect);
    let down = hovered && ui.input(|i| i.pointer.primary_down());
    let hover = ui.ctx().animate_bool_with_time(ui.scope_id().with((prefix, "play hover")), hovered, 0.1);
    let press = ui.ctx().animate_bool_with_time(ui.scope_id().with((prefix, "play press")), down, 0.08);
    let fill = color(c.surface.control).lerp_to_gamma(color(c.state.pressed), hover);
    ui.painter().circle_filled(rect.center(), rect.width() / 2.0 - 1.0 - 1.5 * press, fill);
    // The button's own plate is a square; the circle stands for it.
    let since = Since::now(ui);
    let id = if source { "source.playback.toggle" } else { "playback.toggle" };
    let clicked = ToggleButton::new(label.to_owned(), Bind::given(playing))
        .icon(IconSpec::svg(IconId::new("play_filled")))
        .on_icon(IconSpec::svg(IconId::new("pause_filled")))
        .icon_only()
        .active_look(ActiveLook::Bare)
        .glyphs(GlyphRole::Transport)
        .variant(Variant::GHOST)
        .automation_key(format!("{prefix}.transport.{id}"))
        .show_at(ui, rect)
        .edit
        .response
        .clicked();
    since.each(ui.ctx(), |_, shape| {
        if matches!(shape, Shape::Rect(plate) if plate.stroke.is_empty() && plate.brush.is_none() && plate.rect.width() > 24.0) {
            *shape = Shape::Noop;
        } else if !matches!(shape, Shape::Noop) {
            crate::retouch::tint(shape, color(c.text.normal));
        }
    });
    clicked
}

/// The other buttons, ending at the right edge of `room`: those chosen for the bar while they have room, then More.
/// Returns where they begin.
pub(crate) fn others(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, room: Rect) -> f32 {
    let prefix = monitor_view::prefix(which);
    let hidden = monitor_view::view(app, which).transport_hidden.clone();
    let extras = extras(ui, which);
    let fits = ((room.width() / SMALL).floor() as usize).saturating_sub(1).min(MOST_SHOWN);
    let shown: Vec<bool> = extras
        .iter()
        .scan(0, |count, extra| {
            let show = !hidden.iter().any(|h| h == extra.id) && *count < fits;
            *count += usize::from(show);
            Some(show)
        })
        .collect();
    let count = shown.iter().filter(|shown| **shown).count();
    let begin = room.right() - SMALL * (count + 1) as f32;
    let mut cell = Rect::from_min_size(pos2(begin, room.center().y - SMALL / 2.0), vec2(SMALL, SMALL));
    let mut pressed = None;
    for (extra, _) in extras.iter().zip(&shown).filter(|(_, shown)| **shown) {
        let key = format!("{prefix}.transport.{}", extra.id);
        let clicked = if extra.toggle {
            ToggleButton::new(extra.label.clone(), Bind::given(is_on(app, which, extra.id)))
                .icon(IconSpec::svg(extra.icon.clone()))
                .icon_only()
                .active_look(ActiveLook::Ink)
                .glyphs(GlyphRole::Tool)
                .variant(Variant::GHOST)
                .automation_key(key)
                .show_at(ui, cell)
                .edit
                .response
                .clicked()
        } else {
            IconButton::new(extra.icon.clone()).label(extra.label.clone()).glyphs(GlyphRole::Tool).automation_key(key).show_at(ui, cell).response.clicked()
        };
        if clicked {
            pressed = Some(extra.id);
        }
        cell = cell.translate(vec2(SMALL, 0.0));
    }
    let more = IconButton::new(IconId::new("more"))
        .label(tl!("More"))
        .glyphs(GlyphRole::Tool)
        .automation_key(format!("{prefix}.transport.more"))
        .show_at(ui, cell);
    let mut hidden_now = hidden.clone();
    Menu::new(tl!("More")).opened_by(&more.response, Trigger::Click).show(ui, |ui, _| {
        for (extra, _) in extras.iter().zip(&shown).filter(|(_, shown)| !**shown) {
            let mut row = MenuItem::new(extra.label.clone()).automation_key(format!("{prefix}.transport.{}", extra.id));
            if extra.toggle {
                row = row.check(is_on(app, which, extra.id));
            }
            if row.show(ui).ran {
                pressed = Some(extra.id);
            }
        }
        Divider::horizontal().show(ui);
        Menu::submenu_row_keyed(ui, tl!("Buttons in the bar"), format!("{prefix}.transport.editor"), true, None, |ui, _| {
            for extra in &extras {
                let away = hidden.iter().any(|h| h == extra.id);
                let row = MenuItem::new(extra.label.clone()).check(!away).keep_open(true);
                if row.automation_key(format!("{prefix}.transport.editor.{}", extra.id)).show(ui).ran {
                    put_away(&mut hidden_now, extra.id, !away);
                }
            }
            Divider::horizontal().show(ui);
            if MenuItem::new(tl!("Reset")).automation_key(format!("{prefix}.transport.editor.reset")).show(ui).ran {
                hidden_now = crate::state::MonitorView::default().transport_hidden;
            }
        });
    });
    if hidden_now != hidden {
        monitor_view::view_mut(app, which).transport_hidden = hidden_now;
    }
    if let Some(id) = pressed {
        invoke(app, ui.ctx(), which, id);
    }
    begin
}

fn invoke(app: &mut FilmcraftApp, ctx: &egui::Context, which: Which, command: &str) {
    let monitor = if which == Which::Source { "source" } else { "program" };
    let result = match command {
        "src.markIn" => app.session.execute("markers.markIn", json!({"target":"source"})).map_err(|e| e.to_string()),
        "src.markOut" => app.session.execute("markers.markOut", json!({"target":"source"})).map_err(|e| e.to_string()),
        "src.goIn" | "src.goOut" | "src.stepBack" | "src.stepFwd" | "src.start" | "src.end" => source_nav(app, command).map_err(|e| e.to_string()),
        "exportFrame" => crate::menus::invoke(app, ctx, "file.exportFrame", json!({"monitor":monitor})),
        _ => crate::menus::invoke(app, ctx, command, json!({"monitor":monitor})),
    };
    if let Err(error) = result {
        app.ui.status = error;
    }
}

fn source_nav(app: &mut FilmcraftApp, command: &str) -> Result<serde_json::Value, impl std::fmt::Display> {
    let Some(item) = app.session.state.source_item else { return Ok(serde_json::Value::Null) };
    let Some(view) = filmcraft_engine::clip_ops::source_view(&app.session, item) else { return Ok(serde_json::Value::Null) };
    let rate = view.rate;
    let current = app.session.state.source_playhead;
    let time = match command {
        "src.goIn" => view.mark_in.unwrap_or(view.start),
        "src.goOut" => view.mark_out.unwrap_or(view.end - rate.frame_duration()),
        "src.start" => view.start,
        "src.end" => (view.end - rate.frame_duration()).max(view.start),
        _ if rate.frame_duration() == Tick::ZERO => current,
        "src.stepBack" => rate.tick_of(rate.frame_at(current).saturating_sub(1)),
        _ => rate.tick_of(rate.frame_at(current).saturating_add(1)),
    };
    app.session.execute("source.setPlayhead", json!({"time":time.0}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_command_turns_the_monitor_loop_state_on_and_off() {
        let ctx = egui::Context::default();
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default(), &ctx);
        for (which, other, name) in [(Which::Program, Which::Source, "program"), (Which::Source, Which::Program, "source")] {
            assert!(!loop_on(&app, which));
            crate::menus::invoke(&mut app, &ctx, "playback.loop", json!({"monitor":name})).unwrap();
            assert!(loop_on(&app, which));
            assert!(!loop_on(&app, other));
            crate::menus::invoke(&mut app, &ctx, "playback.loop", json!({"monitor":name})).unwrap();
            assert!(!loop_on(&app, which));
        }
    }

    #[test]
    fn putting_a_button_away_keeps_the_others_and_unknown_ids() {
        let mut hidden = vec!["src.markIn".to_owned(), "future.x".into(), "src.goIn".into()];
        put_away(&mut hidden, "src.markIn", false);
        assert_eq!(hidden, ["future.x", "src.goIn"]);
        put_away(&mut hidden, "exportFrame", true);
        put_away(&mut hidden, "exportFrame", true);
        assert_eq!(hidden, ["future.x", "src.goIn", "exportFrame"]);
    }
}
