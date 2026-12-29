use super::{ExportUi, FilmcraftApp, FrameKey, Scaling, Target, Tick, Value, json, output_path};
use egui::{Rect, vec2};
use filmcraft_project::marked_end;

// ---------------------------------------------------------------------------------------------
// right: preview, range, summary, buttons
// ---------------------------------------------------------------------------------------------

pub(crate) const RANGES: [(&str, &str); 4] = [("entire", "Entire Source"), ("inOut", "Source In/Out"), ("workArea", "Work Area"), ("custom", "Custom")];

/// First and last visible frames in the export range; invalid ranges still clamp safely.
pub(crate) fn preview_bounds(app: &FilmcraftApp) -> Option<(i64, i64)> {
    let q = app.session.active_sequence()?;
    let rate = q.settings.frame_rate;
    let (start, end) = range_ticks(&app.ui.export, q);
    let maximum = rate.frame_at(Tick::MAX).max(0);
    let first = rate.frame_at(start).clamp(0, maximum);
    let last = rate.frame_at(Tick(end.0.saturating_sub(1))).clamp(first, maximum);
    Some((first, last))
}

/// Navigate the sequence playhead without editing project content or export settings.
pub(crate) fn preview_command(app: &mut FilmcraftApp, command: &str, params: &Value) -> Result<Value, String> {
    if app.ui.mode != crate::state::Mode::Export {
        return Err("Open Export mode to use its preview controls".into());
    }
    let (first, last) = preview_bounds(app).ok_or("Open a sequence to export")?;
    let rate = app.session.sequence_rate();
    let current = rate.frame_at(app.session.playhead());
    if command == "export.preview.toggle" {
        if app.playback.playing {
            app.stop();
        } else {
            let frame = if current < first || current >= last { first } else { current };
            app.session.execute("playhead.set", json!({"frame": frame})).map_err(|e| e.to_string())?;
            app.play(1.0);
            // Program's restart-at-end preference must not move a one-frame export to zero.
            app.session.execute("playhead.set", json!({"frame": frame})).map_err(|e| e.to_string())?;
            app.playback.anchor_tick = app.session.playhead();
        }
        return Ok(json!({"playing": app.playback.playing}));
    }
    let frame = match command {
        "export.preview.seek" => params.get("frame").and_then(Value::as_i64).ok_or("Export preview seek needs an integer frame")?,
        "export.preview.first" => first,
        "export.preview.last" => last,
        "export.preview.stepBack" => current.saturating_sub(1),
        "export.preview.stepForward" => current.saturating_add(1),
        _ => return Err("Unknown export preview command".into()),
    }
    .clamp(first, last);
    app.stop();
    app.stop_source();
    app.session.execute("playhead.set", json!({"frame": frame})).map_err(|e| e.to_string())
}

/// The export transport: the timecode, the scrubber over the export range and the transport buttons. Each runs an
/// `export.preview.*` command, so automation does what the controls do.
fn preview_transport(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    use craft::timeline::ui::{TransportButton, TransportLook};
    use craft::ui::buttons::IconButton;
    use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft::ui::display::{Shade, Text};
    use craft::ui::layout_components::Row;
    use craft::ui::style::TypeRole;
    use craft::ui::value_drag::Slider;

    let Some((first, last)) = preview_bounds(app) else { return };
    let rate = app.session.sequence_rate();
    let frame = rate.frame_at(app.session.playhead());
    let drop = app.session.active_sequence().is_some_and(|q| q.settings.drop_frame);
    let tc = |f| filmcraft_time::format_timecode_frames(f, rate, drop);
    let scrub = Slider::new(Bind::given(frame.clamp(first, last) as f64), first as f64..=last as f64)
        .step(1.0)
        .label(tl!("Preview"))
        .sizing(Sizing::FillWidth)
        .automation_key("export.preview.scrub")
        .show(ui);
    if let Some(at) = scrub.value().copied()
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), "export.preview.seek", json!({"frame": at.round() as i64}))
    {
        app.ui.status = e;
    }
    // Production's ids, so the buttons keep `export.preview.first|stepBack|toggle|stepForward|last`.
    let playing = app.playback.playing;
    let buttons = [
        (TransportButton::GoToIn, "first", tl!("Go to In")),
        (TransportButton::StepBack, "stepBack", tl!("Step Back 1 Frame")),
        (TransportButton::PlayStop, "toggle", tl!("Play-Stop Toggle")),
        (TransportButton::StepForward, "stepForward", tl!("Step Forward 1 Frame")),
        (TransportButton::GoToOut, "last", tl!("Go to Out")),
    ];
    let mut pressed = None;
    Row::new().fill_width().show(ui, |ui, _| {
        let space = |ui: &mut egui::Ui| crate::kit::Room::new(vec2(4.0, 20.0)).sizing(Sizing::FillWidth).show(ui);
        Text::new(tc(frame)).role(TypeRole::Mono).automation_key("export.preview.timecode").show(ui);
        space(ui);
        for (button, id, name) in &buttons {
            let shown = IconButton::new(button.icon_in(TransportLook::Media, playing)).glyphs(craft::ui::style::GlyphRole::Tool).label(*name).tooltip(*name).automation_key(format!("export.preview.{id}"));
            if shown.show(ui).clicked() {
                pressed = Some(*id);
            }
        }
        space(ui);
        Text::new(tc(last)).role(TypeRole::Mono).shade(Shade::Muted).show(ui);
    });
    if let Some(id) = pressed
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), &format!("export.preview.{id}"), json!({}))
    {
        app.ui.status = e;
    }
}

/// The frame where the picture does not reach: video black, the same in every theme.
const VIDEO_BLACK: egui::Color32 = egui::Color32::BLACK;
/// Video has square corners.
const SQUARE: f32 = 0.0;

/// The picture at the playhead, as the export frames it, and its transport.
pub(super) fn preview_column(app: &mut FilmcraftApp, ui: &mut egui::Ui, seq_id: filmcraft_engine::project::ItemId) {
    let Some(q) = app.session.active_sequence().cloned() else { return };
    let rate = q.settings.frame_rate;
    let video = app.ui.export.settings.has_video();
    let texture = if video {
        let frame = rate.frame_at(app.session.playhead());
        let key = FrameKey { target: Target::Sequence(seq_id), frame, size: 500, revision: app.session.render_revision(), draft: false };
        let project = app.session.project.clone();
        if app.playback.playing {
            app.frames.schedule_playback(key, rate, 0.5, &project, app.playback.speed, app.playback.preroll.is_some());
            if app.playback.preroll.is_some() {
                app.playback.preroll_ready = app.frames.preroll_ready(key, app.playback.speed, preview_bounds(app).map(|(_, last)| last).unwrap_or(frame));
            }
        } else {
            app.frames.request(key, rate.tick_of(frame), 0.5, &project, 0);
        }
        let asked = crate::panels::monitor::asked_before(app, "export-preview", key, app.playback.playing);
        if app.texture_key("export-preview").is_some_and(|old| old.target != key.target) {
            app.textures.remove("export-preview");
        }
        let (mut texture, mut shown) =
            crate::panels::monitor::cpu_texture(app, ui.ctx(), "export-preview", key, &asked, None, crate::state::DisplayMode::Composite);
        if shown.is_some_and(|old| {
            preview_bounds(app)
                .is_some_and(|(first, last)| (app.playback.playing || (first..=last).contains(&key.frame)) && !(first..=last).contains(&old.frame))
        }) {
            app.textures.remove("export-preview");
            texture = None;
            shown = None;
        }
        if shown != Some(key) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        texture
    } else {
        app.playback.preroll_ready = true;
        None
    };
    picture(app, ui, &q, texture, video);
    preview_transport(app, ui);
}

/// Would this video export lose visible caption text? Burn-in keeps every enabled track; a sidecar
/// keeps only the first track, so text on any other enabled track is still lost.
pub(super) fn omits_captions(ex: &ExportUi, seq: &filmcraft_engine::project::Sequence, rate: filmcraft_time::FrameRate) -> bool {
    if !ex.settings.has_video() || ex.settings.burn_captions {
        return false;
    }
    let skipped = usize::from(ex.settings.caption_sidecar.is_some());
    has_caption_text(ex, seq, rate, skipped)
}

/// Does burn-in have visible caption text to draw in this video export?
pub(super) fn burns_captions(ex: &ExportUi, seq: &filmcraft_engine::project::Sequence, rate: filmcraft_time::FrameRate) -> bool {
    ex.settings.has_video() && ex.settings.burn_captions && has_caption_text(ex, seq, rate, 0)
}

/// Do enabled caption tracks, after the first `skipped` tracks, have text on an actual frame in the export range?
fn has_caption_text(ex: &ExportUi, seq: &filmcraft_engine::project::Sequence, rate: filmcraft_time::FrameRate, skipped: usize) -> bool {
    if seq.caption_tracks.len() <= skipped {
        return false;
    }
    let (start, end) = match ex.range.as_str() {
        // Unlike the preview, the export uses the exact custom endpoints and rejects an empty range.
        "custom" => (Tick::from_seconds_f64(ex.custom_start), Tick::from_seconds_f64(ex.custom_end)),
        "workArea" if seq.work_area.is_none() => return false,
        _ => range_ticks(ex, seq),
    };
    let Some(duration) = end.checked_sub(start) else { return false };
    let range = filmcraft_time::TimeRange::new(start, duration);
    if filmcraft_engine::export::validate_range(range).is_err() {
        return false;
    }
    let (first, end) = filmcraft_engine::export::frame_span(rate, range);
    let first_time = rate.tick_of(first);
    let last_time = rate.tick_of(end - 1);
    seq.caption_tracks.iter().skip(skipped).filter(|track| track.enabled).any(|track| {
        let first_cue = track.captions.partition_point(|cue| cue.end() <= first_time);
        track.captions[first_cue..].iter().take_while(|cue| cue.start <= last_time).any(|cue| {
            let frame = rate.frame_at(cue.start);
            let frame = frame + i64::from(rate.tick_of(frame) < cue.start);
            rate.tick_of(frame.max(first)) < cue.end() && !filmcraft_engine::project::plain_text(&cue.text).trim().is_empty()
        })
    })
}

/// The height of the time, the scrubber and the transport under the picture.
const TRANSPORT: f32 = 72.0;

/// The frame as it will be in the file, in the middle of the room the column has for it.
fn picture(app: &FilmcraftApp, ui: &mut egui::Ui, q: &filmcraft_engine::project::Sequence, texture: Option<egui::TextureId>, video: bool) {
    use craft::ui::contract::{Props as _, Show as _};
    use craft::ui::display::{Picture, PictureSize};
    use craft::ui::list::ThumbAspect;

    let rate = q.settings.frame_rate;
    let resolved = app.ui.export.settings.resolve(q.settings.width, q.settings.height, rate, q.settings.sample_rate);
    let scaling = app.ui.export.settings.scaling;
    let source_size = vec2(q.settings.width as f32, q.settings.height as f32);
    let width = u16::try_from(resolved.width).unwrap_or(u16::MAX).max(1);
    let height = u16::try_from(resolved.height).unwrap_or(u16::MAX).max(1);
    // the picture takes the room the column has over its transport
    let room = ui.available_size();
    let aspect = ThumbAspect::new((room.x.max(80.0)) as u16, ((room.y - TRANSPORT).max(120.0)) as u16);
    let shown = Picture::painter(tl!("Preview"), aspect, move |paint, room| {
        let pic = crate::panels::monitor::fit(room, f32::from(width), f32::from(height));
        paint.data_shapes([egui::Shape::rect_filled(pic, SQUARE, VIDEO_BLACK)]);
        if let Some(tex) = texture {
            let inner = match scaling {
                Scaling::StretchToFill => pic,
                Scaling::ScaleToFit => crate::panels::monitor::fit(pic, source_size.x, source_size.y),
                Scaling::ScaleToFill => {
                    let scale = (pic.width() / source_size.x).max(pic.height() / source_size.y);
                    Rect::from_center_size(pic.center(), source_size * scale)
                }
            };
            paint.clipped(pic, |paint| paint.picture(tex, inner, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), SQUARE));
        }
    })
    .extent(PictureSize::Fill)
    .automation_key("export.preview");
    // An audio-only export names itself in the middle of the black picture.
    let shown = if video { shown } else { shown.placeholder(tl!("Audio only")) };
    shown.show(ui);
}

/// What part of the sequence is exported, and how long that is.
pub(super) fn range_row(app: &mut FilmcraftApp, ui: &mut egui::Ui, q: &filmcraft_engine::project::Sequence, locked: bool) {
    use craft::theme::variant::Tone;
    use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
    use craft::ui::display::{Shade, Text};
    use craft::ui::layout_components::Row;
    use craft::ui::pickers::Select;
    use craft::ui::text::NumberField;

    let rate = q.settings.frame_rate;
    let ex = &mut app.ui.export;
    let entries: Vec<_> = RANGES
        .iter()
        .enumerate()
        .map(|(i, (key, label))| Entry::new(i, crate::i18n::t(label)).key(format!("option.{i}")).enabled(*key != "workArea" || q.work_area.is_some()))
        .collect();
    let current = RANGES.iter().position(|(key, _)| *key == ex.range).unwrap_or(0);
    // The range's length follows its select on the same row, as production's.
    Row::new().wrap(true).show(ui, |ui, _| {
        if let Some(i) = Select::new(tl!("Range"), Bind::given(current), &entries).enabled(!locked).automation_key("export.range").show(ui).value().copied() {
            ex.range = RANGES[i].0.into();
        }
        if ex.range == "custom" {
            let (mut start, mut end) = (Some(ex.custom_start), Some(ex.custom_end));
            NumberField::new(tl!("Start"), Bind::bound(&mut start))
                .range(0.0..=86_400.0)
                .unit("s")
                .fixed_decimals(2)
                .enabled(!locked)
                .automation_key("export.range.start")
                .show(ui);
            NumberField::new(tl!("End"), Bind::bound(&mut end))
                .range(0.0..=86_400.0)
                .unit("s")
                .fixed_decimals(2)
                .enabled(!locked)
                .automation_key("export.range.end")
                .show(ui);
            // An emptied field keeps the last time.
            ex.custom_start = start.unwrap_or(ex.custom_start);
            ex.custom_end = end.unwrap_or(ex.custom_end);
        }
        let (start, end) = range_ticks(ex, q);
        let span = filmcraft_time::TimeRange::from_bounds(start, end);
        let frames = rate.frame_at(end - Tick(1)).saturating_add(1).saturating_sub(rate.frame_at(start)).max(0);
        let seconds = format!("{:.3}", span.duration.seconds());
        let duration = if frames == 1 {
            tlf!("1 frame ({seconds} s)", seconds = seconds)
        } else {
            tlf!("{frames} frames ({seconds} s)", frames = frames, seconds = seconds)
        };
        Text::new(duration).shade(Shade::Muted).automation_key("export.range.duration").show(ui);
    });
    let (start, end) = range_ticks(ex, q);
    if ex.range == "inOut" && filmcraft_engine::export_tools::single_frame_in_out(q, filmcraft_time::TimeRange::from_bounds(start, end)) {
        Text::new(tl!("Source In/Out is only 1 frame. Choose Entire Source to export the whole sequence."))
            .tone(Tone::Bad)
            .automation_key("export.range.warning")
            .show(ui);
    }
}

/// How a picture of another shape is put into the frame.
pub(super) fn scaling_row(ex: &mut ExportUi, ui: &mut egui::Ui, locked: bool) {
    use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
    use craft::ui::form::Field;
    use craft::ui::pickers::Select;

    let options =
        [(Scaling::ScaleToFit, tl!("Scale To Fit")), (Scaling::ScaleToFill, tl!("Scale To Fill")), (Scaling::StretchToFill, tl!("Stretch To Fill"))];
    let entries: Vec<_> = options.iter().enumerate().map(|(i, (_, label))| Entry::new(i, *label).key(format!("option.{i}"))).collect();
    let current = options.iter().position(|(value, _)| *value == ex.settings.scaling).unwrap_or(0);
    Field::new(tl!("Scaling")).show(ui, |ui, _| {
        if let Some(i) = Select::new(tl!("Scaling"), Bind::given(current), &entries).enabled(!locked).automation_key("export.scaling").show(ui).value().copied() {
            ex.settings.scaling = options[i].0;
        }
    });
}

/// Every setting of the file in words.
pub(super) fn summary(app: &FilmcraftApp, ui: &mut egui::Ui, q: &filmcraft_engine::project::Sequence) {
    use craft::behavior::ColumnWidth;
    use craft::ui::contract::{Pad, Props as _, Show as _, ShowContainer as _};
    use craft::ui::display::{Shade, Text};
    use craft::ui::layout_components::{Grid, Stack};
    use craft::ui::style::SurfaceKind;

    let ex = &app.ui.export;
    let rate = q.settings.frame_rate;
    let (start, end) = range_ticks(ex, q);
    let mut fitted = ex.settings.clone();
    filmcraft_engine::export::instagram::fit_bitrate(&mut fitted, q.settings.width, q.settings.height, rate, (end - start).seconds());
    let sum = fitted.summary(q.settings.width, q.settings.height, rate, q.settings.sample_rate, end - start);
    let source =
        tlf!("Sequence, {w}x{h}, {fps} fps, {rate} Hz", w = q.settings.width, h = q.settings.height, fps = rate.label(), rate = q.settings.sample_rate);
    let range = format!("{} ({:.2} s)", crate::i18n::t(RANGES.iter().find(|(k, _)| *k == ex.range).map(|x| x.1).unwrap_or("")), (end - start).seconds());
    // A dark well with its title inside, as production's summary was (the field fill, no outline).
    Stack::new().label(tl!("Summary")).surface(SurfaceKind::Well).pad(Pad::Regular).fill_width().automation_key("export.summary").show(ui, |ui, _| {
        Text::new(tl!("Summary")).show(ui);
        const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];
        // A label stands level with its value's first line, as production's summary did; its lines stood a control row
        // apart, the label an item's gap from its value.
        Grid::new(COLUMNS).cells(craft::ui::layout::CellAlign::Top).gap(craft::ui::contract::Gap::Item).fill_width().show(ui, |ui, _| {
            for (label, value, key) in [
                (tl!("Output"), output_path(ex), "output"),
                ("", sum.format.clone(), "format"),
                ("", sum.video.clone(), "video"),
                ("", sum.audio.clone(), "audio"),
                (tl!("Source"), source.clone(), "source"),
                (tl!("Range"), range.clone(), "range"),
            ] {
                Text::new(label).shade(Shade::Muted).show(ui);
                Text::new(value).automation_key(format!("export.summary.{key}")).show(ui);
            }
        });
    });
}

/// The export range in sequence ticks (for the summary).
pub(super) fn range_ticks(ex: &ExportUi, q: &filmcraft_engine::project::Sequence) -> (Tick, Tick) {
    let fd = q.settings.frame_rate.frame_duration();
    // the same ends as `filmcraft_export::export_range` and the engine's `range: "entire"`
    let end = q.export_end(Tick::ZERO).max(fd);
    match ex.range.as_str() {
        "inOut" => {
            let a = q.mark_in.unwrap_or(Tick::ZERO);
            (a, marked_end(q.mark_out, q.settings.frame_rate).unwrap_or_else(|| q.export_end(a)).max(a + fd))
        }
        "workArea" => q.work_area.map(|w| (w.start, w.end())).unwrap_or((Tick::ZERO, end)),
        "custom" => (Tick::from_seconds_f64(ex.custom_start.max(0.0)), Tick::from_seconds_f64(ex.custom_end.max(ex.custom_start + 0.001))),
        _ => (Tick::ZERO, end),
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use crate::{dock::PanelKind, state::Mode};

    fn app() -> FilmcraftApp {
        let mut s = filmcraft_engine::Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let mut app = FilmcraftApp::new(s, &egui::Context::default());
        app.ui.mode = Mode::Export;
        app.ui.export.range = "custom".into();
        app.ui.export.custom_start = 2.0;
        app.ui.export.custom_end = 4.0;
        app
    }

    /// The summary shows the range the export renders: a caption past the last clip doesn't
    /// lengthen it (#1543), for Entire Sequence and for In/Out without an Out point.
    #[test]
    fn the_summary_range_ends_where_the_export_does() {
        let mut app = app();
        let seq = app.session.state.active_sequence.unwrap();
        let media_end = app.session.active_sequence().unwrap().duration();
        app.session.execute("captions.add", json!({"seconds": media_end.seconds() - 0.5, "durationSeconds": 2.0, "text": "Past the end"})).unwrap();
        assert!(app.session.active_sequence().unwrap().duration() > media_end);
        for (range, params) in [("entire", json!({"range": "entire"})), ("inOut", json!({}))] {
            app.ui.export.range = range.into();
            let q = app.session.project.sequence(seq).unwrap().clone();
            let resolved = app.session.execute("export.resolve", json!({"preset": "PNG Sequence", "range": params.get("range")})).unwrap();
            let end = resolved["range"]["start"].as_i64().unwrap() + resolved["range"]["duration"].as_i64().unwrap();
            assert_eq!(range_ticks(&app.ui.export, &q).1, Tick(end), "{range}");
        }
    }

    #[test]
    fn export_preview_commands_are_rejected_outside_export_mode() {
        for mode in [Mode::Edit, Mode::Import, Mode::Home] {
            let mut app = app();
            app.ui.mode = mode;
            let ctx = egui::Context::default();
            let before = serde_json::to_value(&app.session.project).unwrap();
            let playhead = app.session.playhead();
            let revision = app.session.revision;
            let dirty = app.session.is_dirty();
            let undo = app.session.undo_mark();
            for command in [
                "export.preview.seek",
                "export.preview.toggle",
                "export.preview.first",
                "export.preview.last",
                "export.preview.stepBack",
                "export.preview.stepForward",
            ] {
                assert!(crate::menus::invoke(&mut app, &ctx, command, json!({"frame": 51})).is_err(), "{command} in {mode:?}");
                assert!(!app.playback.playing);
                assert_eq!(app.session.playhead(), playhead);
                assert_eq!(serde_json::to_value(&app.session.project).unwrap(), before);
                assert_eq!(app.session.revision, revision);
                assert_eq!(app.session.is_dirty(), dirty);
                assert_eq!(app.session.undo_mark(), undo);
            }
        }
    }

    #[test]
    fn preview_navigation_is_bounded_and_does_not_edit_the_project() {
        let mut app = app();
        let before = serde_json::to_value(&app.session.project).unwrap();
        let revision = app.session.revision;
        let dirty = app.session.is_dirty();
        let undo = app.session.undo_mark();
        let (first, last) = preview_bounds(&app).unwrap();
        for (input, expected) in [(i64::MIN, first), (i64::MAX, last), (first + 1, first + 1)] {
            preview_command(&mut app, "export.preview.seek", &json!({"frame": input})).unwrap();
            assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), expected);
        }
        for input in [json!({}), json!({"frame": 1.5}), json!({"frame": "bad"}), json!({"frame": u64::MAX})] {
            assert!(preview_command(&mut app, "export.preview.seek", &input).is_err());
        }
        preview_command(&mut app, "export.preview.first", &json!({})).unwrap();
        preview_command(&mut app, "export.preview.stepBack", &json!({})).unwrap();
        assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), first);
        preview_command(&mut app, "export.preview.last", &json!({})).unwrap();
        preview_command(&mut app, "export.preview.stepForward", &json!({})).unwrap();
        assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), last);
        assert_eq!(serde_json::to_value(&app.session.project).unwrap(), before);
        assert_eq!(app.session.revision, revision);
        assert_eq!(app.session.is_dirty(), dirty);
        assert_eq!(app.session.undo_mark(), undo);
    }

    #[test]
    fn export_transport_treats_null_monitor_as_omitted() {
        let mut app = app();
        app.ui.focused = PanelKind::Source;
        let ctx = egui::Context::default();
        let (first, last) = preview_bounds(&app).unwrap();
        for params in [json!({}), json!({"monitor": null})] {
            for (command, expected) in [("markers.goToIn", first), ("playhead.stepBack", first), ("markers.goToOut", last), ("playhead.stepForward", last)] {
                crate::menus::invoke(&mut app, &ctx, command, params.clone()).unwrap();
                assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), expected);
            }
            crate::menus::invoke(&mut app, &ctx, "playback.toggle", params.clone()).unwrap();
            assert!(app.playback.playing);
            assert!(!app.source_playback.clock.playing);
            assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), first);
            crate::menus::invoke(&mut app, &ctx, "playback.toggle", params).unwrap();
            assert!(!app.playback.playing);
        }
        // An explicit Program target retains the unrestricted transport behavior.
        crate::menus::invoke(&mut app, &ctx, "playhead.stepBack", json!({"monitor": "program"})).unwrap();
        assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), first - 1);
    }

    #[test]
    fn export_keyboard_targets_sequence_and_playback_stops_at_range_end_even_with_loop_on() {
        let mut app = app();
        app.ui.focused = PanelKind::Source;
        app.playback.looping = true;
        let ctx = egui::Context::default();
        crate::menus::invoke(&mut app, &ctx, "playback.toggle", json!({})).unwrap();
        assert!(app.playback.playing);
        assert!(!app.source_playback.clock.playing);
        assert_eq!(app.session.playhead(), app.session.sequence_rate().snap(Tick::from_seconds_f64(2.0)));
        app.playback.preroll = None;
        app.playback.anchor_time = 1.0;
        app.set_now_for_test(4.0);
        let mut out = ctx.run_ui(egui::RawInput { time: Some(4.0), ..Default::default() }, |ui| app.advance_playback(ui.ctx()));
        out.textures_delta.clear();
        assert!(!app.playback.playing);
        assert!(app.playback.looping, "the Program loop preference is preserved");
        let (_, last) = preview_bounds(&app).unwrap();
        assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), last);
        crate::menus::invoke(&mut app, &ctx, "playback.toggle", json!({})).unwrap();
        assert_eq!(app.session.playhead(), app.session.sequence_rate().snap(Tick::from_seconds_f64(2.0)));
        crate::menus::invoke(&mut app, &ctx, "playhead.stepForward", json!({})).unwrap();
        assert!(!app.playback.playing);
        assert_eq!(app.session.sequence_rate().frame_at(app.session.playhead()), preview_bounds(&app).unwrap().0 + 1);
    }

    #[test]
    fn export_range_change_stops_and_clamps_both_directions_and_preroll() {
        for speed in [1.0, -1.0] {
            for preroll in [false, true] {
                let mut app = app();
                app.audio = None;
                let rate = app.session.sequence_rate();
                app.session.set_playhead(rate.snap(Tick::from_seconds_f64(3.0)));
                app.play(speed);
                app.playback.preroll = preroll.then_some(1.0);
                app.playback.preroll_ready = false;
                app.playback.anchor_time = 1.0;
                app.set_now_for_test(1.0);
                let before = serde_json::to_value(&app.session.project).unwrap();
                let revision = app.session.revision;
                let undo = app.session.undo_mark();
                let dirty = app.session.is_dirty();
                if speed > 0.0 {
                    app.ui.export.custom_start = 4.0;
                    app.ui.export.custom_end = 5.0;
                } else {
                    app.ui.export.custom_start = 0.0;
                    app.ui.export.custom_end = 1.0;
                }
                let (first, last) = preview_bounds(&app).unwrap();
                let ctx = egui::Context::default();
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.advance_playback(ui.ctx()));
                out.textures_delta.clear();
                assert!(!app.playback.playing, "speed={speed}, preroll={preroll}");
                assert_eq!(rate.frame_at(app.session.playhead()), if speed > 0.0 { first } else { last });
                assert!(app.playback.preroll.is_none());
                assert!(app.playback.smooth_playhead.is_none());
                assert_eq!(serde_json::to_value(&app.session.project).unwrap(), before);
                assert_eq!(app.session.revision, revision);
                assert_eq!(app.session.undo_mark(), undo);
                assert_eq!(app.session.is_dirty(), dirty);
            }
        }
    }

    #[test]
    fn export_range_change_drops_an_out_of_range_preview_texture() {
        for playing in [false, true] {
            let mut app = app();
            app.session.set_playhead(Tick::ZERO);
            app.playback.playing = playing;
            let seq = app.session.state.active_sequence.unwrap();
            let key = FrameKey { target: Target::Sequence(seq), frame: 0, size: 500, revision: app.session.revision, draft: false };
            let ctx = egui::Context::default();
            app.texture_for(&ctx, "export-preview", key, &crate::frames::Rgba { w: 1, h: 1, px: vec![255, 0, 0, 255] });
            assert_eq!(app.texture_key("export-preview"), Some(key));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                preview_column(&mut app, ui, seq);
            });
            out.textures_delta.clear();
            assert_eq!(app.texture_key("export-preview").is_none(), playing, "paused inspection is preserved");
        }
    }

    #[test]
    fn preview_ranges_cover_in_out_work_area_empty_and_hostile_custom_values() {
        let mut app = app();
        let id = app.session.state.active_sequence.unwrap();
        let rate = app.session.sequence_rate();
        let q = std::sync::Arc::make_mut(&mut app.session.project).sequence_mut(id).unwrap();
        q.mark_in = Some(rate.tick_of(10));
        q.mark_out = Some(rate.tick_of(20));
        q.work_area = Some(filmcraft_time::TimeRange::new(rate.tick_of(30), rate.tick_of(10)));
        app.ui.export.range = "inOut".into();
        assert_eq!(preview_bounds(&app), Some((10, 20)));
        app.ui.export.range = "workArea".into();
        assert_eq!(preview_bounds(&app), Some((30, 39)));
        app.ui.export.range = "custom".into();
        for (start, end) in [(f64::NAN, f64::INFINITY), (5.0, 2.0), (-10.0, -20.0), (f64::MAX, f64::MAX)] {
            app.ui.export.custom_start = start;
            app.ui.export.custom_end = end;
            let (first, last) = preview_bounds(&app).unwrap();
            assert!(first >= 0 && last >= first);
        }
        let mut empty = FilmcraftApp::new(filmcraft_engine::Session::default(), &egui::Context::default());
        assert!(preview_command(&mut empty, "export.preview.toggle", &json!({})).is_err());
    }
}
