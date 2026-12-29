//! Audio Meters: the Mix's channel levels and loudness.

use craft::audio::ui::meter::{ChannelLevel, LoudnessReadout, MeterBridge, MeterScale, ScaleSide};
use craft::theme::variant::{Emphasis, Tone};
use craft::theme::{ControlSize, Variant};
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft::ui::sections::Panel;

use crate::FilmcraftApp;
use crate::dock::{LayoutExt as _, PanelKind};

/// Meter key of the recording input.
pub(crate) const INPUT_METER: u64 = u64::MAX - 1;

/// Updates meter sources and ballistics once per frame.
pub(crate) fn step(app: &mut FilmcraftApp, ctx: &egui::Context, dt: f32) {
    feed_loudness(app);
    let mut fresh: Vec<_> = app.session.previews.live.take_meters().into_iter().map(|(k, v)| (k.0, v)).collect();
    filmcraft_engine::voiceover::post_input_meter(&mut app.session);
    let input = app.session.previews.live.take_input_meter();
    if !input.is_empty() {
        fresh.push((INPUT_METER, input));
    }
    let live = app.playback.playing || app.session.voiceover.recording() || app.scrub.is_open();
    let (level_fall, peak_fall) = if live { (20.0, 6.0) } else { (360.0, 360.0) };
    let dt = dt.clamp(0.0, 0.1);
    for meter in app.meters.values_mut().flatten() {
        meter.level = (meter.level - level_fall * dt).max(-90.0);
        meter.peak = (meter.peak - peak_fall * dt).max(-90.0);
    }
    if live {
        for (strip, samples) in fresh {
            let meters = app.meters.entry(strip).or_default();
            if meters.len() != samples.len() {
                *meters = vec![ChannelLevel { level: -90.0, peak: -90.0 }; samples.len()];
            }
            for (meter, sample) in meters.iter_mut().zip(samples) {
                let db = 20.0 * sample.max(1e-6).log10();
                meter.level = meter.level.max(db);
                meter.peak = meter.peak.max(db);
                if db >= CLIPPED_DB {
                    app.clipped.insert(strip);
                }
            }
        }
    }
    if let Some(hold) = &app.holds.meters {
        for (strip, channels) in &hold.levels {
            app.meters.insert(*strip, channels.iter().map(|l| ChannelLevel { level: l[0], peak: l[1] }).collect());
        }
    }
    // repaint while the meters still move: live, or a strip the hold does not pin is above the floor
    // (#1062); at METER_REFRESH, not at every pass
    let moving = |m: &ChannelLevel| (m.level.is_finite() && m.level > -90.0) || (m.peak.is_finite() && m.peak > -90.0);
    let held = app.holds.meters.as_ref();
    if live || app.meters.iter().any(|(strip, channels)| !held.is_some_and(|h| h.levels.contains_key(strip)) && channels.iter().any(moving)) {
        ctx.request_repaint_after(METER_REFRESH);
    }
}

/// How often moving meters ask for a refresh. Their ballistics are in dB per second (`step`), so
/// the rate changes only smoothness; asking at every pass redrew the whole window at the display's
/// rate (240 times a second on a 240 Hz panel) for as long as audio played.
pub(crate) const METER_REFRESH: std::time::Duration = std::time::Duration::from_micros(16_667);

/// From here up a sample counts as clipped: full scale.
const CLIPPED_DB: f32 = -0.01;

/// The clip light of a strip's meter: lit from the moment the strip clipped until a click on the
/// meter. The meter lights it from this level of its peak.
pub(crate) fn clip_light(app: &FilmcraftApp, strip: u64) -> f32 {
    if app.clipped.contains(&strip) { f32::NEG_INFINITY } else { f32::INFINITY }
}

/// Whether the meter over `rect` was clicked while its clip light is lit.
pub(crate) fn light_clicked(app: &FilmcraftApp, ui: &egui::Ui, strip: u64, rect: egui::Rect) -> bool {
    app.clipped.contains(&strip)
        && ui.interact(rect, ui.scope_id().with(("clip light", strip)), egui::Sense::click()).on_hover_text(tl!("Clipped: click to reset")).clicked()
}

/// Levels of a strip, including the voice-over input at [`INPUT_METER`].
pub(crate) fn levels(app: &FilmcraftApp, strip: u64) -> &[ChannelLevel] {
    app.meters.get(&strip).map_or(&[], Vec::as_slice)
}

/// Feed the loudness meter with exactly the programme audio played since the last frame
/// (consecutive, non-overlapping blocks, so gating and integration are correct). Seeks reset it.
pub(crate) fn feed_loudness(app: &mut FilmcraftApp) {
    if !app.playback.playing {
        return;
    }
    // Nobody reads the loudness while the Audio Meters panel is not in front: skip the re-mix on the UI
    // thread, and drop the meter so its next reading starts fresh instead of integrating across the gap (#5807).
    if !app.ui.dock.is_visible(PanelKind::AudioMeters) {
        app.loudness = None;
        return;
    }
    let Some(seq) = app.session.active_sequence() else { return };
    let sr = seq.settings.sample_rate as i64;
    let now = app.session.playhead().to_units_floor(sr);
    let fresh = match &app.loudness {
        Some((_, next)) => now < *next || now - *next > sr,
        None => true,
    };
    if fresh {
        app.loudness = Some((filmcraft_audio_dsp::LoudnessMeter::new(sr as f64, 2), now));
        return;
    }
    let next = app.loudness.as_ref().map_or(now, |l| l.1);
    if now <= next {
        return;
    }
    let provider = app.session.media.provider(app.session.project.clone(), app.session.services.clone());
    let Some(seq_id) = app.session.state.active_sequence else { return };
    let buf = app.session.previews.mix(&app.session.project, seq_id, next, (now - next) as usize, &provider);
    if let Some((m, n)) = app.loudness.as_mut() {
        let chans: Vec<&[f32]> = buf.channels.iter().take(2).map(Vec::as_slice).collect();
        if chans.len() == 2 {
            m.process(&chans);
        } else if let Some(c) = chans.first() {
            m.process(&[c, c]);
        }
        *n = now;
    }
}

/// Shows the Mix meters and loudness readout.
pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let nch = app.session.active_sequence().map(|q| filmcraft_render::mixer::width_of(q.settings.audio_master)).unwrap_or(2);
    let names: Vec<craft::ui::runtime::env::Label> =
        filmcraft_audio_dsp::channels::Layout::from_channels(nch).names().iter().map(|name| (*name).into()).collect();
    // One bar per channel of the current Mix: levels cached at another width (a stereo pass before a
    // switch to 5.1) are cut or padded with silence.
    let silent = ChannelLevel { level: -90.0, peak: -90.0 };
    let channels: Vec<ChannelLevel> = levels(app, filmcraft_render::mixer::MASTER.0).iter().copied().chain(std::iter::repeat(silent)).take(nch).collect();
    let held = app.holds.meters.as_ref().and_then(|hold| hold.loudness);
    let (momentary, short_term, integrated, true_peak) = held.map_or_else(
        || {
            app.loudness.as_ref().map_or((f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |(l, _)| {
                (l.momentary(), l.short_term(), l.integrated(), l.true_peak_dbtp())
            })
        },
        |l| (l.momentary, l.short_term, l.integrated, l.true_peak),
    );
    let readout = LoudnessReadout { momentary, short_term, integrated, true_peak, true_peak_danger: -1.0 };
    let mix = filmcraft_render::mixer::MASTER.0;
    let light = clip_light(app, mix);
    Panel::new("Audio Meters").sizing(craft::ui::contract::Sizing::Fill).show(ui, |ui, _| {
        if app.clipped.contains(&mix)
            && Button::new(tl!("Clipped"))
                .variant(Variant::look(Emphasis::Solid, Tone::Bad))
                .size(ControlSize::Sm)
                .tooltip(tl!("The sound was too loud and got distorted. Turn it down, then click to reset"))
                .automation_key("audioMeters.clipped")
                .show(ui)
                .clicked()
        {
            app.clipped.remove(&mix);
        }
        // The library's bridge says the levels to scripts and screen readers; under Cutkala's own theme its place is
        // painted over with slim bars.
        let ours = crate::look::is_ours(ui);
        let since = crate::retouch::Since::now(ui);
        let bridge = MeterBridge::new("Audio Meters", &channels)
            .clip_light(light)
            .automation_key("audioMeters")
            .names(names.clone())
            .scale(MeterScale { range: FLOOR..=0.0, steps: if ours { &[12.0] } else { &[3.0, 6.0, 12.0, 24.0] }, side: ScaleSide::End })
            .readout(readout)
            .sizing(craft::ui::contract::Sizing::Fill)
            .show(ui);
        if ours {
            since.each(ui.ctx(), |_, shape| *shape = egui::Shape::Noop);
            slim(ui, bridge.rect, &channels, light, &readout);
        }
    });
}

/// The quietest level the bars show.
const FLOOR: f32 = -57.0;
/// The numbers beside the bars.
const MARKS: [f32; 5] = [0.0, -6.0, -12.0, -24.0, -48.0];

/// Where `db` stands on the bars, from 0 to 1: the loud end, where levels are set, takes more of the height.
fn share(db: f32) -> f32 {
    if db.is_finite() { ((db - FLOOR) / -FLOOR).clamp(0.0, 1.0).powf(1.35) } else { 0.0 }
}

/// Slim bars from calm to warm with their peaks held, a few numbers, and the loudness of the whole.
fn slim(ui: &mut egui::Ui, room: egui::Rect, channels: &[ChannelLevel], light: f32, readout: &LoudnessReadout) {
    use crate::look::color;
    use egui::{Align2, Color32, CornerRadius, FontId, Rect, Shape, pos2, vec2};

    let env = craft::ui::runtime::env::Env::of(ui);
    let c = &env.tokens.tokens().color;
    let (well, faint, normal, bad) = (color(c.surface.sunken), color(c.text.faint), color(c.text.normal), color(c.status.bad.solid));
    let stops = [(0.0, color(c.data.green).gamma_multiply(0.75)), (share(-18.0), color(c.data.green)), (share(-9.0), color(c.data.yellow)), (1.0, color(c.line.focus))];
    let painter = ui.painter().with_clip_rect(room.expand(4.0).intersect(ui.clip_rect()));
    let figures = |size: f32| FontId::new(size, egui::FontFamily::Monospace);
    let words = FontId::proportional(10.5);

    // The loudness under the bars, where there is height for it.
    let foot = if room.height() > 190.0 { 62.0 } else { 0.0 };
    let bars = Rect::from_min_max(room.min + vec2(0.0, 12.0), pos2(room.max.x, room.max.y - foot - 8.0));
    if bars.height() < 24.0 || channels.is_empty() {
        return;
    }
    let numbers = 22.0;
    let n = channels.len() as f32;
    let gap = if channels.len() > 2 { 3.0 } else { 5.0 };
    let width = ((bars.width() - numbers - 8.0 - gap * (n - 1.0)) / n).clamp(3.0, 9.0);
    let whole = width * n + gap * (n - 1.0) + 8.0 + numbers;
    let left = bars.left() + ((bars.width() - whole) / 2.0).max(0.0);
    let y_of = |share: f32| egui::lerp(bars.bottom()..=bars.top(), share);
    for (at, channel) in channels.iter().enumerate() {
        let x = left + at as f32 * (width + gap);
        let bar = Rect::from_min_max(pos2(x, bars.top()), pos2(x + width, bars.bottom()));
        painter.rect_filled(bar, width / 2.0, well);
        let level = share(channel.level);
        if level > 0.0 {
            // One strip of colour, cut at the level; its foot stays inside the bar's round end.
            let mut mesh = egui::Mesh::default();
            let mut row = |y: f32, ink: Color32| {
                let inset = crate::retouch::corner_inset(width / 2.0, (bar.bottom() - y).min(y - bar.top()));
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(pos2(bar.left() + inset, y), ink);
                mesh.colored_vertex(pos2(bar.right() - inset, y), ink);
                if base > 0 {
                    mesh.add_triangle(base - 2, base - 1, base);
                    mesh.add_triangle(base - 1, base, base + 1);
                }
            };
            let ink = |share: f32| {
                let next = stops.iter().position(|(at, _)| *at >= share).unwrap_or(stops.len() - 1).max(1);
                let ((a, from), (b, to)) = (stops[next - 1], stops[next]);
                from.lerp_to_gamma(to, ((share - a) / (b - a).max(f32::EPSILON)).clamp(0.0, 1.0))
            };
            let round = (width / 2.0 / bar.height()).min(0.5);
            let mut rows: Vec<f32> = [0.0, 0.15, 0.4, 0.7, 1.0].iter().flat_map(|step| [step * round, 1.0 - step * round]).chain(stops.map(|(at, _)| at)).collect();
            rows.retain(|share| *share < level);
            rows.push(level);
            rows.sort_by(f32::total_cmp);
            rows.dedup();
            for share in rows {
                row(y_of(share), ink(share));
            }
            painter.add(Shape::mesh(mesh));
        }
        let peak = share(channel.peak);
        if peak > 0.01 {
            let y = y_of(peak).max(bar.top() + 1.0);
            painter.rect_filled(Rect::from_min_max(pos2(bar.left(), y - 1.0), pos2(bar.right(), y + 1.0)), 1.0, if channel.peak > -1.0 { bad } else { normal });
        }
        let lamp = if channel.peak >= light { bad } else { well };
        painter.rect_filled(Rect::from_min_size(pos2(bar.left(), room.top() + 2.0), vec2(width, 4.0)), CornerRadius::same(2), lamp);
    }
    let x = left + n * width + (n - 1.0) * gap + 8.0;
    for mark in MARKS {
        painter.text(pos2(x + numbers, y_of(share(mark))), Align2::RIGHT_CENTER, format!("{}", mark.abs()), figures(9.5), faint);
    }
    if foot > 0.0 {
        let value = |v: f64| if v.is_finite() { format!("{v:.1}") } else { "–".to_owned() };
        let top = room.max.y - foot;
        let loud = value(readout.integrated).replace('-', "−");
        painter.text(pos2(room.center().x, top + 14.0), Align2::CENTER_CENTER, loud, figures(17.0), if readout.integrated.is_finite() { normal } else { faint });
        painter.text(pos2(room.center().x, top + 30.0), Align2::CENTER_CENTER, "LUFS", words.clone(), faint);
        let over = readout.true_peak > readout.true_peak_danger;
        let peak = format!("{} {}", tl!("Peak"), value(readout.true_peak).replace('-', "−"));
        painter.text(pos2(room.center().x, top + 47.0), Align2::CENTER_CENTER, peak, words, if over { bad } else { faint });
        let place = Rect::from_min_max(pos2(room.left(), top), room.max);
        let more = tlf!(
            "Loudness of all the sound played, in LUFS. Instagram plays at about −14.\nNow: {now}\nLast 3 seconds: {short}\nHighest peak: {peak} dBTP",
            now = value(readout.momentary),
            short = value(readout.short_term),
            peak = value(readout.true_peak)
        );
        ui.interact(place, ui.scope_id().with("loudness"), egui::Sense::hover()).on_hover_text(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use serde_json::json;

    /// The playing demo project with the Audio Meters shown.
    fn playing() -> Harness<'static, FilmcraftApp> {
        let mut session = filmcraft_engine::Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let mut harness = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
            crate::framework::install_headless(&cc.egui_ctx);
            FilmcraftApp::new(session, &cc.egui_ctx)
        });
        harness.step();
        assert!(harness.state().ui.dock.is_visible(PanelKind::AudioMeters), "the default layout shows the meters");
        harness.state_mut().play(1.0);
        harness
    }

    fn frames(harness: &mut Harness<'static, FilmcraftApp>, n: usize) {
        for _ in 0..n {
            harness.step();
        }
    }

    /// The position the loudness meter has been fed up to, if it exists.
    fn fed_to(harness: &Harness<'static, FilmcraftApp>) -> Option<i64> {
        harness.state().loudness.as_ref().map(|l| l.1)
    }

    /// With the meters closed, playing re-mixes nothing for the loudness readout; opening them feeds it again
    /// from the playhead, with a fresh meter.
    #[test]
    fn closed_meters_are_not_fed_and_start_fresh_when_shown() {
        let mut harness = playing();
        frames(&mut harness, 12);
        let shown = fed_to(&harness).expect("the shown meters are fed while playing");
        assert!(harness.state().playback.playing);

        harness.state_mut().apply_dock(craft::behavior::dock::Action::close(PanelKind::AudioMeters)).unwrap();
        frames(&mut harness, 12);
        assert!(harness.state().playback.playing, "playback goes on");
        assert!(!harness.state().ui.dock.is_visible(PanelKind::AudioMeters));
        assert!(fed_to(&harness).is_none(), "nothing is mixed for a loudness nobody sees");

        harness.state_mut().show_panel(PanelKind::AudioMeters);
        frames(&mut harness, 12);
        let again = fed_to(&harness).expect("the reopened meters are fed again");
        assert!(again > shown, "the new reading follows the playhead: {again} after {shown}");
        let sr = i64::from(harness.state().session.active_sequence().expect("sequence").settings.sample_rate);
        assert!(again <= harness.state().session.playhead().to_units_floor(sr), "no catch-up past the playhead");
    }
}
