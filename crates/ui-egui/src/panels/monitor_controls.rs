//! The controls under a monitor's picture: the time, playback and the length on one line, and the view's quiet
//! choices beside or under them.

use craft::behavior::IconId;
use craft::theme::TypeRole;
use craft::timeline::ui::TimecodeField;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::{Divider, Shade, Text};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::pickers::Select;
use craft::ui::text::FieldLook;
use filmcraft_project::marked_end;
use serde_json::json;

use crate::FilmcraftApp;
use crate::panels::monitor::Which;
use crate::panels::monitor_time::StripCtx;
use crate::panels::monitor_view::{self, ZOOMS};
use crate::state::PlaybackRes;

#[derive(Clone, Copy, Debug, PartialEq)]
enum ZoomPick {
    Fit,
    Level(usize),
    Other,
}

fn dispatch(app: &mut FilmcraftApp, ctx: &egui::Context, which: Which, command: &str) {
    if let Some(Err(error)) = monitor_view::route(app, ctx, &format!("view.{command}"), &json!({"monitor": monitor_view::prefix(which)})) {
        app.ui.status = error;
    }
}

/// A row of the settings menu: its automation key under the monitor's `settings`, its label, its check, and whether
/// the menu stays open when it runs.
struct SettingsItem<'a> {
    key: &'a str,
    label: &'a str,
    checked: bool,
    toggle: bool,
}

fn menu_command(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, item: SettingsItem<'_>, command: &str, params: serde_json::Value) {
    let SettingsItem { key, label, checked, toggle } = item;
    let prefix = monitor_view::prefix(which);
    if MenuItem::new(label.to_string()).check(checked).keep_open(toggle).automation_key(format!("{prefix}.settings.{key}")).show(ui).ran
        && let Err(error) = crate::menus::invoke(app, ui.ctx(), command, params)
    {
        app.ui.status = error;
    }
}

fn view_row(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, key: &str, label: &str, checked: bool, toggle: bool) {
    let prefix = monitor_view::prefix(which);
    if MenuItem::new(label.to_string()).check(checked).keep_open(toggle).automation_key(format!("{prefix}.settings.{key}")).show(ui).ran {
        dispatch(app, ui.ctx(), which, key);
    }
}

fn settings(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, cell: egui::Rect) {
    let prefix = monitor_view::prefix(which);
    let view = monitor_view::view(app, which).clone();
    let use_gpu = monitor_view::uses_gpu_compositor(app, which, &view);
    let button = IconButton::new(IconId::new("wrench")).label(tl!("Settings")).glyphs(craft::ui::style::GlyphRole::Tool).automation_key(format!("{prefix}.settings")).show_at(ui, cell);
    Menu::new(tl!("Settings")).opened_by(&button.response, Trigger::Click).show(ui, |ui, _| {
        view_row(app, ui, which, "display.composite", tl!("Composite Video"), view.display_mode() == Some(crate::state::DisplayMode::Composite), false);
        Menu::submenu_row(ui, tl!("RGBA Channels"), |ui, _| {
            for (key, label, mode) in [
                ("display.alpha", tl!("Alpha"), crate::state::DisplayMode::Alpha),
                ("display.red", tl!("Red"), crate::state::DisplayMode::Red),
                ("display.green", tl!("Green"), crate::state::DisplayMode::Green),
                ("display.blue", tl!("Blue"), crate::state::DisplayMode::Blue),
            ] {
                view_row(app, ui, which, key, label, view.display_mode() == Some(mode), false);
            }
        });
        if which == Which::Program {
            view_row(app, ui, which, "display.multicam", tl!("Multi-Camera"), view.multicam, false);
            view_row(app, ui, which, "display.comparison", tl!("Comparison View"), view.display_mode() == Some(crate::state::DisplayMode::Comparison), false);
        } else {
            view_row(
                app,
                ui,
                which,
                "display.audioWaveform",
                tl!("Audio Waveform"),
                view.display_mode() == Some(crate::state::DisplayMode::AudioWaveform),
                false,
            );
            view_row(
                app,
                ui,
                which,
                "display.videoAndWaveform",
                tl!("Video and Audio Waveform Split"),
                view.display_mode() == Some(crate::state::DisplayMode::VideoAndWaveform),
                false,
            );
        }
        Divider::horizontal().show(ui);
        for (label, group, current) in [(tl!("Playback Resolution"), "playbackRes", view.res), (tl!("Paused Resolution"), "pausedRes", view.paused_res)] {
            // keyed as its rows are, so the control channel opens the submenu by its name
            let head = format!("{}.settings.{group}", monitor_view::prefix(which));
            Menu::submenu_row_keyed(ui, label, head, true, None, |ui, _| {
                for (key, resolution) in monitor_view::RES_NAMES {
                    view_row(
                        app,
                        ui,
                        which,
                        &format!("{group}.{key}"),
                        monitor_view::resolution_choice_label(resolution, use_gpu),
                        current == resolution,
                        false,
                    );
                }
            });
        }
        // keyed as the resolution submenus are, so the control channel opens it by name
        let head = format!("{}.settings.cpuPreview", monitor_view::prefix(which));
        Menu::submenu_row_keyed(ui, tl!("CPU Preview"), head, true, None, |ui, _| {
            for (key, mode) in monitor_view::CPU_PREVIEW_NAMES {
                view_row(app, ui, which, &format!("cpuPreview.{key}"), crate::i18n::t(mode.label()), view.cpu_preview == mode, false);
            }
        });
        view_row(app, ui, which, "highQualityPlayback", tl!("High Quality Playback"), view.high_quality, true);
        Divider::horizontal().show(ui);
        view_row(app, ui, which, "showRulers", tl!("Show Rulers"), view.show_rulers, true);
        Menu::submenu_row(ui, tl!("Centering Grid"), |ui, _| {
            view_row(app, ui, which, "centerGrid", tl!("Centering Grid"), view.center_grid, true);
            Divider::horizontal().show(ui);
            for (key, pattern) in crate::panels::monitor_view::CENTER_GRID_NAMES {
                view_row(
                    app,
                    ui,
                    which,
                    &format!("centerGrid.{key}"),
                    crate::i18n::t(pattern.label()),
                    view.center_grid && view.center_grid_pattern == pattern,
                    false,
                );
            }
        });
        let item = SettingsItem { key: "monitorFullScreen", label: tl!("Full Screen on Monitor"), checked: false, toggle: false };
        menu_command(app, ui, which, item, "view.monitorFullScreen", json!({"monitor": prefix}));
        if which == Which::Program {
            let item = SettingsItem { key: "restoreProgramMonitor", label: tl!("Restore Program Monitor"), checked: false, toggle: false };
            menu_command(app, ui, which, item, "view.restoreProgramMonitor", json!({"monitor": prefix}));
        }
        view_row(app, ui, which, "showGuides", tl!("Show Guides"), view.show_guides, true);
        if !view.guides.is_empty() {
            view_row(app, ui, which, "lockGuides", tl!("Lock Guides"), view.lock_guides, true);
            view_row(app, ui, which, "clearGuides", tl!("Clear Guides"), false, false);
        }
        if which == Which::Program {
            view_row(app, ui, which, "snapInProgramMonitor", tl!("Snap in Program Monitor"), view.snap, true);
        }
        view_row(app, ui, which, "transparencyGrid", tl!("Transparency Grid"), view.transparency_grid, true);
        Divider::horizontal().show(ui);
        view_row(app, ui, which, "safeMargins", tl!("Safe Margins"), view.safe_margins, true);
        if which == Which::Program {
            view_row(app, ui, which, "instagramSafeZone", tl!("Instagram Safe Zone"), view.instagram_safe_zone, true);
        }
        view_row(app, ui, which, "showTransportControls", tl!("Show Transport Controls"), view.show_transport, true);
        Divider::horizontal().show(ui);
        if which == Which::Program {
            // production's row only set a flag; here it opens and closes the Video Scopes panel
            let scopes = crate::dock::PanelKind::LumetriScopes;
            let open = app.ui.dock.contains(&scopes);
            let (command, params) =
                if open { ("window.closePanel".to_string(), json!({"panel": scopes.id()})) } else { (crate::menus::panel_command_id(scopes), json!({})) };
            let item = SettingsItem { key: "videoScopes", label: tl!("Video Scopes"), checked: open, toggle: true };
            menu_command(app, ui, which, item, &command, params);
        }
        let looping = if which == Which::Source { app.source_playback.clock.looping } else { app.playback.looping };
        let label = if which == Which::Source { tl!("Loop marked range") } else { tl!("Loop") };
        let item = SettingsItem { key: "loop", label, checked: looping, toggle: true };
        menu_command(app, ui, which, item, "playback.loop", json!({"monitor": prefix}));
        if which == Which::Program {
            Divider::horizontal().show(ui);
            let multicam = app.session.state.multicam_view.clone();
            let follows = app.session.state.multicam_audio_follows_video;
            let recording = app.ui.multicam_record;
            for (key, label, on, command) in [
                ("multicam.audioFollowsVideo", tl!("Multi-Camera Audio Follows Video"), follows, "multicam.audioFollowsVideo"),
                ("multicam.recordToggle", tl!("Multi-Camera Record"), recording, "multicam.recordToggle"),
                ("multicam.selectionTopDown", tl!("Multi-Camera Selection Top Down"), multicam.top_down, "multicam.selectionTopDown"),
                ("multicam.showPreviewMonitor", tl!("Show Multi-Camera Preview Monitor"), multicam.show_preview, "multicam.showPreviewMonitor"),
                ("multicam.autoAdjustQuality", tl!("Auto-Adjust Multi-Camera Playback Quality"), multicam.auto_quality, "multicam.autoAdjustQuality"),
                ("multicam.transmitView", tl!("Transmit Multi-Camera View"), multicam.transmit, "multicam.transmitView"),
            ] {
                menu_command(app, ui, which, SettingsItem { key, label, checked: on, toggle: true }, command, json!({"enabled": !on}));
            }
            Menu::submenu_row(ui, tl!("Multi-Camera Layout"), |ui, _| {
                for (layout, label) in [("auto", tl!("Automatic")), ("2x2", "2 × 2"), ("3x3", "3 × 3"), ("4x4", "4 × 4")] {
                    let key = format!("multicam.gridLayout.{layout}");
                    let item = SettingsItem { key: &key, label, checked: multicam.layout_name() == layout, toggle: false };
                    menu_command(app, ui, which, item, "multicam.gridLayout", json!({"layout": layout}));
                }
            });
            let item = SettingsItem { key: "multicam.editCamerasDialog", label: tl!("Edit Cameras…"), checked: false, toggle: false };
            menu_command(app, ui, which, item, "multicam.editCamerasDialog", json!({}));
        }
    });
}

/// The widths of the zoom and the quality choice: their words are short, whatever the open list holds.
const CHOICE: [f32; 2] = [64.0, 76.0];
const CHOICES: f32 = CHOICE[0] + CHOICE[1] + 4.0;

/// The zoom and the playback quality, from the left end of `room`.
fn choices(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, room: egui::Rect) {
    let prefix = monitor_view::prefix(which);
    let rt = &app.ui.monitors[which as usize].view;
    let zoom = rt.device_zoom() as f32;
    let current =
        if rt.is_fit() { ZoomPick::Fit } else { ZOOMS.iter().position(|(_, level)| (zoom - level).abs() < 0.0001).map_or(ZoomPick::Other, ZoomPick::Level) };
    let mut zooms = Vec::new();
    if current == ZoomPick::Other {
        zooms.push(Entry::new(ZoomPick::Other, format!("{:.0}%", zoom * 100.0)));
    }
    zooms.push(Entry::new(ZoomPick::Fit, tl!("Fit")).key("fit"));
    zooms.push(Entry::separator());
    zooms.extend(ZOOMS.iter().enumerate().map(|(i, (key, _))| Entry::new(ZoomPick::Level(i), format!("{key}%")).key(*key)));
    let height = 26.0;
    let mut cell = egui::Rect::from_min_size(egui::pos2(room.left(), room.center().y - height / 2.0), egui::vec2(CHOICE[0], height));
    let picked = quiet(ui, cell, |ui| {
        Select::new(tl!("Select Zoom Level"), Bind::given(current), &zooms)
            .list_width(120.0)
            .automation_key(format!("{prefix}.zoom"))
            .show_at(ui, cell)
            .value()
            .copied()
    });
    match picked {
        Some(ZoomPick::Fit) => dispatch(app, ui.ctx(), which, "magnification.fit"),
        Some(ZoomPick::Level(i)) => dispatch(app, ui.ctx(), which, &format!("magnification.{}", ZOOMS[i].0)),
        Some(ZoomPick::Other) | None => {}
    }
    let view = monitor_view::view(app, which);
    let resolution = view.res;
    let use_gpu = monitor_view::uses_gpu_compositor(app, which, view);
    let entries: Vec<_> = PlaybackRes::ALL.into_iter().map(|r| Entry::new(r, monitor_view::resolution_choice_label(r, use_gpu).to_string())).collect();
    cell = egui::Rect::from_min_size(cell.right_top() + egui::vec2(4.0, 0.0), egui::vec2(CHOICE[1], height));
    let picked = quiet(ui, cell, |ui| {
        Select::new(tl!("Select Playback Resolution"), Bind::given(resolution), &entries)
            .list_width(190.0)
            .automation_key(format!("{prefix}.resolution"))
            .show_at(ui, cell)
            .value()
            .copied()
    });
    if let Some(pick) = picked
        && let Some((key, _)) = monitor_view::RES_NAMES.iter().find(|(_, resolution)| *resolution == pick)
    {
        dispatch(app, ui.ctx(), which, &format!("playbackRes.{key}"));
    }
}

/// Shows a field in `cell` without its box while the pointer is elsewhere.
fn quiet<R>(ui: &mut egui::Ui, cell: egui::Rect, show: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let since = crate::retouch::Since::now(ui);
    let out = show(ui);
    let near = ui.rect_contains_pointer(cell);
    let near = ui.ctx().animate_bool_with_time(ui.scope_id().with(("quiet field", cell.left() as i32)), near, 0.12);
    since.each(ui.ctx(), |_, shape| {
        if let egui::Shape::Rect(field) = shape
            && cell.expand(2.0).contains_rect(field.rect)
            && field.rect.width() > cell.width() * 0.8
        {
            field.stroke = egui::Stroke::NONE;
            field.fill = field.fill.gamma_multiply(near);
        }
    });
    out
}

/// The current time from the left end of `room`; returns where it ends.
fn timecode(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, strip: &StripCtx, room: egui::Rect) -> f32 {
    let prefix = monitor_view::prefix(which);
    let minimum = if which == Which::Program { filmcraft_time::Tick::ZERO } else { strip.origin };
    let field = TimecodeField::new(tl!("Current Time"), Bind::given(strip.time), strip.format)
        .min(minimum)
        .look(FieldLook::Inline)
        .large()
        .automation_key(format!("{prefix}.timecode"));
    let pad = craft::ui::runtime::env::Env::of(ui).tokens.tokens().space.pad.control;
    let size = egui::vec2(figures_width(ui, &craft::timeline::format_time(strip.time, &strip.format)) + 2.0 * pad, 28.0);
    let field = field.show_at(ui, egui::Rect::from_min_size(egui::pos2(room.left(), room.center().y - size.y / 2.0), size));
    super::time_display::menu(app, ui, &field.response, &format!("{prefix}.timecode"));
    if let Some(time) = field.edit.events.landed() {
        // Source's clock keeps its own anchor and would put the old time back: it stops first, as Source's other
        // seeks do
        if which == Which::Source {
            app.stop_source();
        }
        let command = if which == Which::Program { "playhead.set" } else { "source.setPlayhead" };
        if let Err(error) = app.session.execute(command, json!({"time": time.0})) {
            app.ui.status = error.to_string();
        }
    }
    if let Some(error) = &field.error {
        app.ui.status = craft::ui::runtime::env::Env::of(ui).words::<craft::timeline::ui::TimecodeWords>().message(error);
    }
    field.response.rect.right()
}

/// The length, ending at the right end of `room`: in the current time's face and size, muted beside its accent.
/// Returns where it begins.
fn duration(ui: &mut egui::Ui, strip: &StripCtx, room: egui::Rect) -> f32 {
    let end = marked_end(strip.mark_out, strip.rate).unwrap_or(strip.end);
    let start = strip.mark_in.unwrap_or(strip.origin);
    let length = craft::timeline::format_time(end - start, &strip.format);
    let size = egui::vec2(figures_width(ui, &length), 22.0);
    let rect = egui::Rect::from_min_size(egui::pos2(room.right() + 2.0 - size.x, room.center().y - size.y / 2.0), size);
    Text::new(length).role(TypeRole::BodyLarge).shade(Shade::Muted).show_at(ui, rect);
    rect.left()
}

/// How wide a time stands in the large figures. Laid out here and not asked of the component: a component measured
/// outside a container's layout has the whole window laid out a second time.
fn figures_width(ui: &egui::Ui, text: &str) -> f32 {
    let env = craft::ui::runtime::env::Env::of(ui);
    // The time is drawn in figures of one width, so it is measured that way: a "1" measured narrow cut the last digit.
    let even: String = text.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    craft::ui::style::StyleCx::of_env(ui.ctx(), &env).text_width(TypeRole::BodyLarge, &even).ceil() + 1.0
}

/// The playback status: a mark that says it without words or colour alone, the words its tooltip.
fn playback_status(dropped: bool) -> craft::ui::display::Badge {
    use craft::theme::variant::Emphasis;
    use craft::ui::display::Badge;
    use craft::ui::style::Variant;

    let (label, mark, tone) = status_label(dropped);
    Badge::new(mark).tooltip(label).variant(Variant::look(Emphasis::Soft, tone))
}

/// The translated status, its compact mark and its tone.
fn status_label(dropped: bool) -> (&'static str, &'static str, craft::theme::variant::Tone) {
    use craft::theme::variant::Tone;
    if dropped { (tl!("Dropping frames"), "!", Tone::Warn) } else { (tl!("Playing in time"), "●", Tone::Good) }
}

/// The room of the status mark after the time: kept while nothing plays, so nothing moves on Play and Stop.
const STATUS: f32 = 26.0;
/// The line with the time and playback, and the quieter line under it where one is needed.
const LINE: f32 = 40.0;
const QUIET_LINE: f32 = 32.0;
/// From this width up everything stands on one line.
const ONE_LINE: f32 = 860.0;
/// Below this width the times have no room beside the playback buttons, and stand on a line of their own.
const NARROW: f32 = 400.0;
const TIME_LINE: f32 = 26.0;

/// The height the controls take in a monitor `width` wide. The strip above keeps room for its zoom bar, which rests out
/// of sight: they stand a little into it.
pub(crate) fn height(app: &FilmcraftApp, which: Which, width: f32) -> f32 {
    let narrow = monitor_view::view(app, which).show_transport && width < NARROW;
    let quiet = if width >= ONE_LINE { 0.0 } else { QUIET_LINE };
    LINE + quiet + if narrow { TIME_LINE } else { 0.0 } - RISE
}

const RISE: f32 = 6.0;

/// The controls of `which` under its time strip: the current time at the start, playback in the middle, the length at
/// the end. The zoom, the quality and the other buttons join them where there is room, else they take a line of their own.
pub(crate) fn controls(app: &mut FilmcraftApp, ui: &mut egui::Ui, which: Which, strip: &StripCtx, area: egui::Rect) {
    let source = which == Which::Source;
    let transport = monitor_view::view(app, which).show_transport;
    let one_line = area.width() >= ONE_LINE;
    let narrow = transport && area.width() < NARROW;
    let mut top = area.top() - RISE;
    let mut place = |height: f32| {
        let line = egui::Rect::from_min_size(egui::pos2(area.left() + 12.0, top), egui::vec2(area.width() - 24.0, height));
        top += height;
        line
    };
    let line = place(if narrow { TIME_LINE } else { LINE });
    let play_line = if narrow { place(LINE) } else { line };
    let quiet_line = if one_line { line } else { place(QUIET_LINE) };
    // The figures begin where the strip does: a field pads its text.
    let pad = craft::ui::runtime::env::Env::of(ui).tokens.tokens().space.pad.control;
    let time_end = timecode(app, ui, which, strip, line.translate(egui::vec2(-pad, 0.0)));
    let length_begin = duration(ui, strip, line);
    if !source && app.program_playing() {
        let dropped = app.playback.meter.counts().1 > 0;
        let size = egui::vec2(22.0, 20.0);
        let badge = playback_status(dropped).show_at(ui, egui::Rect::from_min_size(egui::pos2(time_end + 2.0, line.center().y - size.y / 2.0), size));
        // the mark is all it draws; the accessible name is the status
        ui.ctx().accesskit_node_builder(badge.id, |node| node.set_label(status_label(dropped).0.to_owned()));
    }
    if transport {
        let half = super::monitor_transport::CLUSTER / 2.0;
        // The middle of the line, or as near as the times beside it leave.
        let (least, most) = (time_end + STATUS + half, length_begin - 6.0 - half);
        let x = match least <= most && !narrow {
            true => line.center().x.clamp(least, most),
            false => line.center().x,
        };
        super::monitor_transport::playback(app, ui, which, egui::pos2(x, play_line.center().y));
    }
    let (begin, end) = if one_line { (time_end + STATUS + 6.0, length_begin - 10.0) } else { (quiet_line.left() - pad, quiet_line.right() + 6.0) };
    let room = egui::Rect::from_min_max(egui::pos2(begin, quiet_line.top()), egui::pos2(end, quiet_line.bottom()));
    choices(app, ui, which, room);
    let mut left = room.left() + CHOICES + 4.0;
    if source {
        let cells = egui::Rect::from_min_size(egui::pos2(left, room.center().y - 14.0), egui::vec2(96.0, 28.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(cells).id_salt("source drags").layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = 0.0;
        super::source_drag::buttons(app, &mut child);
        left = child.min_rect().right() + 4.0;
    }
    let wrench = egui::Rect::from_min_size(egui::pos2(room.right() - 28.0, room.center().y - 14.0), egui::vec2(28.0, 28.0));
    settings(app, ui, which, wrench);
    if transport {
        // On one line the playback buttons stand in the middle: the rest keep to their side.
        let left = if one_line { left.max(line.center().x + super::monitor_transport::CLUSTER / 2.0 + 12.0) } else { left };
        let others = egui::Rect::from_min_max(egui::pos2(left, room.top()), egui::pos2(wrench.left(), room.bottom()));
        super::monitor_transport::others(app, ui, which, others);
    }
}
