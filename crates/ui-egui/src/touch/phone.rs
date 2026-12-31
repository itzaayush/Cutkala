//! The phone's layout of the editor: the picture, the timeline and one row of tools. A tool opens a
//! panel in a sheet over the lower part, and the picture stays in view.

use craft::theme::TypeRole;
use egui::{Align2, Rect, ScrollArea, Ui, pos2, vec2};
use filmcraft_time::TimeDisplay;
use serde_json::json;

use crate::dock::PanelKind;
use crate::kit::{Board, Brush, Card, Weight};
use crate::{FilmcraftApp, panels};

/// The least height and width of what a finger presses.
const PRESS: f32 = 48.0;
const TOOLS: f32 = 62.0;

enum Does {
    Command(&'static str),
    Sheet(PanelKind),
}

/// The tools, those used most at the start.
fn tools() -> Vec<(&'static str, &'static str, Does)> {
    use Does::{Command, Sheet};
    vec![
        ("plus", tl!("Import"), Command("file.import")),
        ("scissors", tl!("Split"), Command("sequence.addEdit")),
        ("trash", tl!("Delete"), Command("edit.rippleDelete")),
        ("gauge", tl!("Speed"), Command("clip.speedDuration")),
        ("sparkles", tl!("LUTs"), Sheet(PanelKind::Luts)),
        ("palette", tl!("Colour"), Sheet(PanelKind::LumetriColor)),
        ("text", tl!("Text"), Sheet(PanelKind::TextStudio)),
        ("adjustments", tl!("Adjust"), Sheet(PanelKind::Properties)),
        ("volume", tl!("Sound"), Sheet(PanelKind::EssentialSound)),
        ("captions", tl!("Captions"), Sheet(PanelKind::Text)),
        ("fx_large", tl!("Effects"), Sheet(PanelKind::Effects)),
        ("diamond", tl!("Keyframes"), Sheet(PanelKind::EffectControls)),
        ("camera", tl!("360"), Sheet(PanelKind::Sphere)),
        ("folder", tl!("Media"), Sheet(PanelKind::Project)),
        ("bookmark", tl!("Markers"), Sheet(PanelKind::Markers)),
        ("reset", tl!("History"), Sheet(PanelKind::History)),
    ]
}

/// Where the parts stand in `room`. A phone on its side has the picture beside the timeline.
pub(crate) struct Places {
    pub top: Rect,
    pub picture: Rect,
    pub transport: Rect,
    pub timeline: Rect,
    pub tools: Rect,
}

pub(crate) fn places(room: Rect) -> Places {
    let row = |top: f32, height: f32, x: egui::Rangef| Rect::from_x_y_ranges(x, top..=top + height);
    let top = row(room.top(), PRESS, room.x_range());
    let tools = row(room.bottom() - TOOLS, TOOLS, room.x_range());
    if room.width() > room.height() {
        let split = room.left() + (room.width() * 0.36).round();
        let (left, right) = (egui::Rangef::new(room.left(), split), egui::Rangef::new(split, room.right()));
        return Places {
            picture: Rect::from_x_y_ranges(left, top.bottom()..=tools.top()),
            transport: row(top.bottom(), PRESS, right),
            timeline: Rect::from_x_y_ranges(right, top.bottom() + PRESS..=tools.top()),
            top,
            tools,
        };
    }
    let body = tools.top() - top.bottom();
    let picture = row(top.bottom(), (body * 0.56).round(), room.x_range());
    let transport = row(picture.bottom(), PRESS, room.x_range());
    Places { timeline: Rect::from_x_y_ranges(room.x_range(), transport.bottom()..=tools.top()), top, picture, transport, tools }
}

/// A row of icon buttons at `rects`. Returns the one pressed.
fn icons(ui: &mut Ui, name: &str, rects: &[(Rect, &'static str, &str, &'static str, bool)]) -> Option<usize> {
    let bounds = rects.iter().fold(Rect::NOTHING, |a, r| a.union(r.0));
    let cards: Vec<Card> =
        rects.iter().map(|(r, _, label, key, enabled)| Card::new(r.translate(-bounds.min.to_vec2()), *label, *key).enabled(*enabled)).collect();
    let out = Board::new(name, bounds.size(), &cards).show_at(ui, bounds);
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    for ((r, icon, _, _, enabled), lit) in rects.iter().zip(&out.lit) {
        if lit.pressed {
            brush.fill(r.shrink(4.0), 10.0, c.state.hover);
        }
        brush.icon(Rect::from_center_size(r.center(), vec2(22.0, 22.0)), icon, if *enabled { c.text.normal } else { c.text.disabled });
    }
    out.picked
}

/// A phone has its clips on the timeline: these go to its end, one after the other, each filling the
/// frame. Sound alone, as a song, goes to the end of the music's track.
pub(crate) fn add_to_timeline(app: &mut FilmcraftApp, items: Vec<u64>) {
    use filmcraft_project::{ItemId, ItemKind};
    let picture = |app: &FilmcraftApp, item: u64| match app.session.project.item(ItemId(item)).map(|item| &item.kind) {
        Some(ItemKind::Media(media)) => Some(media.info.video.is_some()),
        // a bin or a sequence stays where it is
        _ => None,
    };
    let clips: Vec<u64> = items.iter().copied().filter(|i| picture(app, *i) == Some(true)).collect();
    let sounds: Vec<u64> = items.iter().copied().filter(|i| picture(app, *i) == Some(false)).collect();
    if clips.is_empty() && sounds.is_empty() {
        return;
    }
    if app.session.active_sequence().is_none()
        && let Err(e) = app.session.execute("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30, "video": 4, "audio": 2}))
    {
        app.status(e.to_string());
        return;
    }
    let mut failed = None;
    if !clips.is_empty() {
        let end = app.session.active_sequence().map_or(0, |s| s.duration().0);
        match app.session.execute("timeline.place", json!({"items": clips, "track": "V1", "time": end})) {
            Ok(placed) => {
                let _ = app.session.execute("clip.fillFrame", json!({"clips": placed["clips"]}));
                let _ = app.session.execute("playhead.set", json!({"time": end}));
            }
            Err(e) => failed = Some(e.to_string()),
        }
    }
    // the second track for sound is the music's, where there is one
    let music = app.session.active_sequence().and_then(|s| {
        let n = s.audio_tracks.len().min(2);
        let track = s.audio_tracks.get(n.checked_sub(1)?)?;
        Some((format!("A{n}"), track.items.iter().map(|item| item.end().0).max().unwrap_or(0)))
    });
    if let (false, Some((track, end))) = (sounds.is_empty(), music)
        && let Err(e) = app.session.execute("timeline.place", json!({"items": sounds, "track": track, "time": end}))
    {
        failed = Some(e.to_string());
    }
    match failed {
        Some(why) => app.status(why),
        None => {
            app.touch.sheet = None;
            let n = clips.len() + sounds.len();
            app.status(if n == 1 { tl!("Added to the timeline").to_owned() } else { tlf!("{n} clips added to the timeline", n = n) });
        }
    }
}

fn run(app: &mut FilmcraftApp, ctx: &egui::Context, command: &str) {
    if let Err(e) = crate::menus::invoke(app, ctx, command, json!({})) {
        app.status(e);
    }
}

pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut Ui, room: Rect) {
    let p = places(room);
    top(app, ui, p.top);
    panels::show(app, ui, PanelKind::Program, p.picture);
    transport(app, ui, p.transport);
    timeline(app, ui, p.timeline);
    tool_row(app, ui, p.tools);
    if let Some(panel) = app.touch.sheet {
        let over = if room.width() > room.height() { Rect::from_min_max(p.transport.min, p.tools.max) } else { Rect::from_min_max(p.transport.min, room.max) };
        sheet(app, ui, panel, over);
    }
}

/// Home, Import and Export under a bar that leads back to the editor.
pub(crate) fn page(app: &mut FilmcraftApp, ui: &mut Ui, room: Rect) {
    use crate::state::Mode;
    let bar = Rect::from_min_size(room.min, vec2(room.width(), PRESS));
    let brush = Brush::new(ui);
    let color = brush.tokens().color.text.normal;
    let title = match app.ui.mode {
        Mode::Home => "Cutkala",
        Mode::Import => tl!("Import"),
        _ => tl!("Export"),
    };
    let mut left = bar.left() + 16.0;
    if app.project_open() {
        let back = Rect::from_min_size(bar.min, vec2(PRESS, PRESS));
        left = back.right() + 4.0;
        if icons(ui, title, &[(back, "chevron_left", tl!("Back to the editor"), "phone.back.editor", true)]).is_some() {
            app.set_mode(Mode::Edit);
        }
    }
    brush.text(pos2(left, bar.center().y), Align2::LEFT_CENTER, title, brush.font(TypeRole::Title, Weight::Semibold), color, bar.right() - left - 8.0);
    let body = Rect::from_min_max(pos2(room.left(), bar.bottom()), room.max);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("phone-page"));
    inner.set_clip_rect(body.intersect(ui.clip_rect()));
    match app.ui.mode {
        Mode::Home => panels::home::show(app, &mut inner),
        Mode::Import => panels::import_mode::show(app, &mut inner),
        _ => panels::export_mode::show(app, &mut inner),
    }
}

/// The width of the strip with the tracks' names.
const NAMES: f32 = 40.0;

/// The timeline with its wide column of track headers slid out of view. A slim strip stands in for it: a press on a
/// track's name hides or mutes the track.
fn timeline(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let hidden = (app.touch.header - NAMES).max(0.0);
    let whole = Rect::from_min_max(pos2(rect.left() - hidden, rect.top()), rect.max);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(whole).id_salt("phone-timeline"));
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    panels::show(app, &mut inner, PanelKind::Timeline, whole);
    let Some(lane) = app.tl.rows.first().map(|row| row.lane_left) else { return };
    if (lane - whole.left() - app.touch.header).abs() > 0.5 {
        app.touch.header = lane - whole.left();
        ui.ctx().request_repaint();
    }
    let strip = Rect::from_min_max(rect.min, pos2(rect.left() + NAMES, rect.bottom()));
    let Some(seq) = app.session.active_sequence() else { return };
    let mut tracks = Vec::new();
    for (tracks_of, letter) in [(&seq.video_tracks, 'V'), (&seq.audio_tracks, 'A')] {
        for (n, track) in tracks_of.iter().enumerate() {
            let Some(row) = app.tl.rows.iter().find(|row| row.track.0 == track.id.0) else { continue };
            let place = Rect::from_x_y_ranges(strip.x_range(), row.visible.y_range()).intersect(strip);
            if place.height() > 12.0 {
                let on = if letter == 'V' { track.enabled } else { !track.muted };
                tracks.push((place, format!("{letter}{}", n + 1), track.id.0, letter == 'V', on));
            }
        }
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip).id_salt("phone-tracks"), |ui| {
        ui.set_clip_rect(strip);
        let brush = Brush::new(ui);
        let c = brush.tokens().color.clone();
        brush.fill(strip, 0.0, c.surface.background);
        let cards: Vec<Card> = tracks
            .iter()
            .map(|(place, name, id, video, on)| {
                let tip = if *video { tl!("Show or hide this track") } else { tl!("Mute or unmute this track") };
                Card::new(place.translate(-strip.min.to_vec2()), name.clone(), format!("phone.track.{id}")).description(tip).selected(*on)
            })
            .collect();
        let out = Board::new(tl!("Tracks"), strip.size(), &cards).show_at(ui, strip);
        for (place, name, _, _, on) in &tracks {
            let ink = if *on { c.text.normal } else { c.text.disabled };
            brush.text(place.center(), Align2::CENTER_CENTER, name, brush.font(TypeRole::Label, Weight::Medium), ink, NAMES);
        }
        if let Some((_, _, id, video, on)) = out.picked.and_then(|i| tracks.get(i)) {
            let params = if *video { json!({ "track": id, "enabled": !on }) } else { json!({ "track": id, "muted": on }) };
            if let Err(e) = app.session.execute("timeline.setTrack", params) {
                app.status(e.to_string());
            }
        }
    });
}

fn top(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let brush = Brush::new(ui);
    let at = |i: f32| Rect::from_min_size(pos2(rect.right() - i * PRESS, rect.top()), vec2(PRESS, PRESS));
    let home = Rect::from_min_size(rect.min, vec2(PRESS, PRESS));
    let (undo, redo) = (app.session.history.can_undo(), app.session.history.can_redo());
    let row = [
        (home, "home", tl!("Home"), "phone.home", true),
        (at(4.0), "undo", tl!("Undo"), "phone.undo", undo),
        (at(3.0), "redo", tl!("Redo"), "phone.redo", redo),
        (at(2.0), "maximize_2", tl!("Full screen"), "phone.fullscreen", true),
        (at(1.0), "export", tl!("Export"), "phone.export", app.project_open()),
    ];
    let ctx = ui.ctx().clone();
    match icons(ui, tl!("Project"), &row) {
        Some(0) => app.set_mode(crate::state::Mode::Home),
        Some(1) => run(app, &ctx, "edit.undo"),
        Some(2) => run(app, &ctx, "edit.redo"),
        Some(3) => app.ui.fullscreen_program = true,
        Some(4) => app.set_mode(crate::state::Mode::Export),
        _ => {}
    }
    let width = at(4.0).left() - home.right() - 8.0;
    let font = brush.font(TypeRole::Label, Weight::Medium);
    let color = brush.tokens().color.text.normal;
    brush.text(pos2(home.right() + 4.0, rect.center().y), Align2::LEFT_CENTER, &app.document_title(), font, color, width);
}

fn transport(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    let mid = rect.center();
    let at = |i: f32| Rect::from_center_size(pos2(mid.x + i * (PRESS + 6.0), mid.y), vec2(PRESS, PRESS));
    let play = if app.playback.playing { "pause_filled" } else { "play_filled" };
    let row = [
        (at(-1.0), "chevron_left", tl!("One frame back"), "phone.back", true),
        (at(0.0), play, tl!("Play"), "phone.play", true),
        (at(1.0), "chevron_right", tl!("One frame on"), "phone.forward", true),
    ];
    let step = |app: &mut FilmcraftApp, by: i64| {
        let Some(rate) = app.session.active_sequence().map(|s| s.settings.frame_rate) else { return };
        // with an edge selected the edge moves by a frame, else the playhead
        if app.session.state.edit_points.is_empty() {
            app.stop_for_scrub();
            let frame = rate.frame_at(app.session.playhead()) + by;
            app.session.set_playhead(rate.tick_of(frame.max(0)));
        } else if let Err(e) = app.session.execute(if by < 0 { "trim.backward" } else { "trim.forward" }, json!({})) {
            app.status(e.to_string());
        }
    };
    match icons(ui, tl!("Playback"), &row) {
        Some(0) => step(app, -1),
        Some(1) => app.toggle_play(1.0),
        Some(2) => step(app, 1),
        _ => {}
    }
    if let Some(s) = app.session.active_sequence() {
        let rate = s.settings.frame_rate;
        let text = |t| filmcraft_time::format_time(t, rate, false, TimeDisplay::Timecode, i64::from(s.settings.sample_rate));
        let font = brush.font(TypeRole::Mono, Weight::Regular);
        let side = rect.width() / 2.0 - 1.5 * PRESS - 24.0;
        brush.text(pos2(rect.left() + 12.0, mid.y), Align2::LEFT_CENTER, &text(app.session.playhead()), font.clone(), c.text.normal, side);
        brush.text(pos2(rect.right() - 12.0, mid.y), Align2::RIGHT_CENTER, &text(s.duration()), font, c.text.muted, side);
    }
}

fn tool_row(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    brush.fill(rect, 0.0, c.surface.background);
    let all = tools();
    let width = 66.0;
    let ctx = ui.ctx().clone();
    let mut pressed = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        use craft::ui::contract::Show as _;
        ScrollArea::horizontal().id_salt("phone-tools").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            let cards: Vec<Card> = all
                .iter()
                .enumerate()
                .map(|(i, (icon, label, _))| Card::new(Rect::from_min_size(pos2(i as f32 * width, 0.0), vec2(width, TOOLS)), *label, format!("phone.tool.{icon}")))
                .collect();
            let out = Board::new(tl!("Tools"), vec2(width * all.len() as f32, TOOLS), &cards).show(ui);
            let brush = Brush::new(ui);
            let font = brush.font(TypeRole::Caption, Weight::Medium);
            for ((card, (icon, label, does)), lit) in cards.iter().zip(&all).zip(&out.lit) {
                let r = card.rect.translate(out.response.rect.min.to_vec2());
                let open = matches!(does, Does::Sheet(p) if app.touch.sheet.as_ref() == Some(p));
                if lit.pressed || open {
                    brush.fill(r.shrink(3.0), 12.0, c.state.hover);
                }
                brush.icon(Rect::from_center_size(r.center() - vec2(0.0, 9.0), vec2(22.0, 22.0)), icon, c.text.normal);
                brush.text(pos2(r.center().x, r.bottom() - 13.0), Align2::CENTER_CENTER, label, font.clone(), c.text.muted, width - 6.0);
            }
            pressed = out.picked;
        });
    });
    match pressed.and_then(|i| all.into_iter().nth(i)) {
        Some((_, _, Does::Command(id))) => run(app, &ctx, id),
        Some((_, _, Does::Sheet(p))) => app.touch.sheet = Some(p),
        None => {}
    }
}

fn sheet(app: &mut FilmcraftApp, ui: &mut Ui, panel: PanelKind, rect: Rect) {
    app.touch.sheet_at = Some(rect);
    let mut close = ui.input(|i| i.key_pressed(egui::Key::BrowserBack));
    // drawn last, so it lies over the timeline and the tools
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt("phone-sheet"), |ui| {
        ui.set_clip_rect(rect);
        // the sheet keeps the presses that hit nothing on it
        ui.interact(rect, egui::Id::unique("phone-sheet-ground"), egui::Sense::click_and_drag());
        let brush = Brush::new(ui);
        let c = brush.tokens().color.clone();
        brush.shadow(rect, 16.0, 6.0);
        brush.fill(rect, 0.0, c.surface.background);
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), PRESS));
        let title = crate::i18n::I18N.t(crate::i18n::lang(), panel.title()).to_string();
        brush.text(pos2(head.left() + 16.0, head.center().y), Align2::LEFT_CENTER, &title, brush.font(TypeRole::Title, Weight::Semibold), c.text.normal, head.width() - PRESS - 24.0);
        let button = Rect::from_min_size(pos2(head.right() - PRESS, head.top()), vec2(PRESS, PRESS));
        close |= icons(ui, &title, &[(button, "close", tl!("Close"), "phone.sheet.close", true)]).is_some();
        // the clips of the project get a button that puts them on the timeline, which the sheet covers
        let add = panel == PanelKind::Project;
        let body = Rect::from_min_max(pos2(rect.left(), head.bottom()), pos2(rect.right(), rect.bottom() - if add { PRESS + 16.0 } else { 0.0 }));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("phone-sheet-body", panel.title())));
        inner.set_clip_rect(body);
        panels::show(app, &mut inner, panel, body);
        if add {
            let chosen: Vec<u64> = app.session.state.project_selection.iter().map(|item| item.0).collect();
            let bar = Rect::from_min_max(pos2(rect.left() + 12.0, body.bottom() + 8.0), pos2(rect.right() - 12.0, rect.bottom() - 8.0));
            let label = if chosen.is_empty() { tl!("Tap a clip, then add it to the timeline") } else { tl!("Add to timeline") };
            let mut at = ui.new_child(egui::UiBuilder::new().max_rect(bar).id_salt("phone-sheet-add"));
            if at.add_enabled(!chosen.is_empty(), egui::Button::new(egui::RichText::new(label).strong()).min_size(bar.size())).clicked() {
                add_to_timeline(app, chosen);
            }
        }
    });
    if close {
        app.touch.sheet = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone's sheet with the project's clips covers the timeline, so nothing can be dragged onto it.
    #[test]
    fn clips_go_to_the_end_of_the_timeline_and_nothing_else_does() {
        fn ids(v: &serde_json::Value, out: &mut Vec<u64>) {
            match v {
                serde_json::Value::Object(m) => {
                    out.extend(m.get("item").and_then(serde_json::Value::as_u64));
                    m.values().for_each(|v| ids(v, out));
                }
                serde_json::Value::Array(a) => a.iter().for_each(|v| ids(v, out)),
                _ => {}
            }
        }
        let mut app = FilmcraftApp::new(Default::default(), &egui::Context::default());
        app.session.execute("file.openDemoProject", json!({})).unwrap();
        let mut all = Vec::new();
        ids(&app.session.execute("project.inspect", json!({})).unwrap(), &mut all);
        assert!(all.len() > 6, "{all:?}");
        let end = app.session.active_sequence().unwrap().duration();
        app.touch.sheet = Some(PanelKind::Project);
        // bins and sequences among them stay where they are
        add_to_timeline(&mut app, all);
        let seq = app.session.active_sequence().unwrap();
        assert!(seq.duration() > end, "{:?} {}", seq.duration(), app.ui.status);
        assert_eq!((app.session.playhead(), app.touch.sheet), (end, None));
        assert!(app.ui.status.contains("added to the timeline"), "{}", app.ui.status);
    }

    /// The vivo X200 Pro is about 411 by 914 points: every part fits, none is on another, and the
    /// timeline keeps room for three tracks.
    #[test]
    fn the_parts_fill_a_phone_either_way_up_without_overlapping() {
        for size in [vec2(411.0, 880.0), vec2(880.0, 390.0), vec2(360.0, 640.0)] {
            let room = Rect::from_min_size(pos2(0.0, 24.0), size);
            let p = places(room);
            let all = [p.top, p.picture, p.transport, p.timeline, p.tools];
            for (i, a) in all.iter().enumerate() {
                assert!(room.contains_rect(*a) && a.width() > 0.0 && a.height() >= PRESS, "{size:?} part {i}: {a:?}");
                for b in &all[i + 1..] {
                    assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{size:?}: {a:?} and {b:?}");
                }
            }
            assert!(p.timeline.height() > 150.0, "{size:?}: {:?}", p.timeline);
        }
    }
}