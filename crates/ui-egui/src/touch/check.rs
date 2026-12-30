//! The Check screen: Cutkala plays, scrubs and exports on the device itself and writes a short
//! report. It is how a device is tested that is not connected to a computer. The recipe is that of
//! `tools/perf/playback.py`, so the numbers compare with a computer's.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::file_browser::ROW;

const SETTLE: f64 = 3.0;
const PLAY: f64 = 20.0;
const JUMPS: usize = 14;
/// How long the last part keeps the device working before it measures again.
const WARM: f64 = 240.0;
/// The most clips a check takes.
const CLIPS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Miss,
    /// Measured, with no target to hold it against.
    Noted,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub what: String,
    pub got: String,
    pub want: &'static str,
    pub verdict: Verdict,
}

fn line(what: impl Into<String>, got: String, want: &'static str, ok: bool) -> Line {
    Line { what: what.into(), got, want, verdict: if ok { Verdict::Pass } else { Verdict::Miss } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Play { clip: usize, layers: usize },
    Scrub { clip: usize },
    Export,
    Warm,
    Again,
}

enum Phase {
    Start,
    Settling(f64),
    Playing { since: f64, before: (u64, u64) },
    Jumping { at: usize, asked: f64, frame: i64, seen: Option<f64>, first: Vec<f64>, exact: Vec<f64>, wait: f64 },
    Exporting { since: f64, job: u64, path: std::path::PathBuf },
    Warming(f64),
}

pub struct Check {
    clips: Vec<String>,
    /// What each clip is, without its name: codec, size, rate.
    kinds: Vec<String>,
    steps: std::collections::VecDeque<Step>,
    all: usize,
    step: Option<Step>,
    phase: Phase,
    pub lines: Vec<Line>,
    lut: Option<std::path::PathBuf>,
    battery: Option<i32>,
    pub done: bool,
    folder: std::path::PathBuf,
}

/// A warm look with real curvature, so that the lookup costs what a bought LUT costs.
fn sample_lut() -> String {
    let n = 33;
    let mut s = format!("TITLE \"Cutkala check\"\nLUT_3D_SIZE {n}\n");
    let at = |i: usize| i as f32 / (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let _ = writeln!(s, "{:.6} {:.6} {:.6}", at(r).powf(0.92), at(g).powf(0.98) * 0.98 + 0.01, at(b).powf(1.08) * 0.94);
            }
        }
    }
    s
}

fn middle(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 * q) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(f64::NAN)
}

impl Check {
    pub fn new(clips: Vec<String>, folder: std::path::PathBuf) -> Self {
        let clips: Vec<String> = clips.into_iter().take(CLIPS).collect();
        let mut steps: std::collections::VecDeque<Step> = (0..clips.len()).flat_map(|clip| [Step::Play { clip, layers: 1 }, Step::Scrub { clip }]).collect();
        if !clips.is_empty() {
            steps.extend([Step::Play { clip: 0, layers: 2 }, Step::Export, Step::Warm, Step::Again]);
        }
        Self { kinds: vec![String::new(); clips.len()], all: steps.len(), clips, steps, step: None, phase: Phase::Start, lines: Vec::new(), lut: None, battery: None, done: false, folder }
    }

    fn progress(&self) -> f32 {
        if self.done { 1.0 } else { (self.all - self.steps.len()) as f32 / (self.all + 1).max(1) as f32 }
    }

    fn doing(&self) -> String {
        match self.step {
            Some(Step::Play { clip, layers: 1 }) => tlf!("Playing clip {n}", n = clip + 1),
            Some(Step::Play { .. }) => tl!("Playing two layers").into(),
            Some(Step::Scrub { clip }) => tlf!("Jumping about in clip {n}", n = clip + 1),
            Some(Step::Export) => tl!("Exporting a Reel").into(),
            Some(Step::Warm) => tl!("Working for four minutes, to see what heat does").into(),
            Some(Step::Again) => tl!("Playing again, warm").into(),
            None => tl!("Getting ready").into(),
        }
    }

    /// Delete what the check made.
    pub fn clean(&self) {
        for f in ["check.cube", "check.mp4"] {
            let _ = std::fs::remove_file(self.folder.join(f));
        }
    }

    /// Set the Reel up for a step: the clip `layers` times over each other, with a LUT, and a title.
    fn reel(&mut self, app: &mut FilmcraftApp, clip: usize, layers: usize) -> Result<(), String> {
        if self.lut.is_none() {
            std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
            let path = self.folder.join("check.cube");
            std::fs::write(&path, sample_lut()).map_err(|e| e.to_string())?;
            self.lut = Some(path);
        }
        let mut run = |id: &str, p: Value| app.session.execute(id, p).map_err(|e| e.to_string());
        run("file.newProject", json!({"name": "Check", "force": true}))?;
        run("file.newSequence", json!({"name": "Reel", "width": 1080, "height": 1920, "fps": 30, "video": 4, "audio": 2}))?;
        let item = run("file.import", json!({"paths": [self.clips[clip]]}))?["items"][0].clone();
        for layer in 0..layers {
            let placed = run("timeline.place", json!({"item": item, "track": format!("V{}", layer + 1), "seconds": 0, "audio": layer == 0}))?;
            let c = placed["clips"][0].clone();
            run("clip.fillFrame", json!({"clips": [c]}))?;
            if layer > 0 {
                run("effects.setParam", json!({"clip": c, "effect": "motion", "param": "scale", "value": 30.0}))?;
            }
            run("lumetri.setInputLut", json!({"clip": c, "path": self.lut}))?;
        }
        let _ = run("graphics.newText", json!({"text": "Cutkala"}));
        run("playhead.set", json!({"seconds": 0}))?;
        if self.kinds[clip].is_empty()
            && let Some(v) = item.as_u64().and_then(|i| app.session.project.item(filmcraft_project::ItemId(i))).and_then(|i| match &i.kind {
                filmcraft_project::ItemKind::Media(m) => m.info.video.as_ref(),
                _ => None,
            })
        {
            self.kinds[clip] = format!("{} {}x{} {:.0} fps", v.codec, v.width, v.height, v.frame_rate.as_f64());
        }
        app.ui.program.res = crate::state::PlaybackRes::Half;
        app.ui.mode = crate::state::Mode::Edit;
        Ok(())
    }

    fn name(&self, clip: usize) -> String {
        format!("Clip {} ({})", clip + 1, self.kinds[clip])
    }

    /// Go on. Called once a frame.
    pub fn tick(&mut self, app: &mut FilmcraftApp, now: f64) {
        if self.done {
            return;
        }
        let Some(step) = self.step else {
            self.step = self.steps.pop_front();
            self.phase = Phase::Start;
            if self.step.is_none() {
                self.finish(app);
            }
            return;
        };
        if let Err(why) = self.go(app, step, now) {
            app.stop();
            self.lines.push(line(self.doing(), why, "to run", false));
            self.step = None;
        }
    }

    fn go(&mut self, app: &mut FilmcraftApp, step: Step, now: f64) -> Result<(), String> {
        match (&mut self.phase, step) {
            (Phase::Start, _) => {
                match step {
                    Step::Play { clip, layers } => self.reel(app, clip, layers)?,
                    Step::Scrub { clip } => self.reel(app, clip, 1)?,
                    Step::Export => self.reel(app, 0, 2)?,
                    Step::Warm | Step::Again => self.reel(app, 0, 1)?,
                }
                if self.battery.is_none() {
                    self.battery = app.touch.host.battery.as_ref().map(|b| b());
                }
                self.phase = Phase::Settling(now);
            }
            (Phase::Settling(since), _) if now - *since < SETTLE => {}
            (Phase::Settling(_), Step::Play { .. } | Step::Again) => {
                app.play(1.0);
                self.phase = Phase::Playing { since: now, before: app.playback.meter.counts() };
            }
            (Phase::Settling(_), Step::Warm) => self.phase = Phase::Warming(now),
            (Phase::Settling(_), Step::Scrub { .. }) => {
                self.phase = Phase::Jumping { at: 0, asked: now, frame: -1, seen: None, first: Vec::new(), exact: Vec::new(), wait: now };
            }
            (Phase::Settling(_), Step::Export) => {
                let path = self.folder.join("check.mp4");
                let length = app.session.active_sequence().map_or(0.0, |s| s.duration().seconds()).min(10.0);
                let reply = app
                    .session
                    .execute("file.exportMedia", json!({"path": path, "preset": "Instagram Reel", "range": "custom", "startSeconds": 0, "endSeconds": length}))
                    .map_err(|e| e.to_string())?;
                let job = reply["job"].as_u64().or_else(|| app.session.jobs.last().map(|j| j.id)).ok_or("the export did not start")?;
                self.phase = Phase::Exporting { since: now, job, path };
            }
            (Phase::Playing { since, before }, _) => {
                // a clip shorter than the test plays over and over
                if !app.playback.playing && now - *since < PLAY {
                    app.session.set_playhead(filmcraft_time::Tick::ZERO);
                    app.play(1.0);
                    *before = (0, 0);
                } else if now - *since >= PLAY {
                    let (shown, dropped) = app.playback.meter.counts();
                    let (shown, dropped) = (shown.saturating_sub(before.0), dropped.saturating_sub(before.1));
                    app.stop();
                    let smooth = 100.0 * shown as f64 / (shown + dropped).max(1) as f64;
                    let (what, want, least) = match step {
                        Step::Play { layers: 2, .. } => ("Two layers with LUTs, 1/2 preview".to_owned(), "97% on time", 97.0),
                        Step::Again => ("The first clip again, after four minutes of work".to_owned(), "99% on time", 99.0),
                        Step::Play { clip, .. } => (format!("{} with LUT and title", self.name(clip)), "99% on time", 99.0),
                        _ => return Ok(()),
                    };
                    self.lines.push(line(what, format!("{smooth:.1}% ({shown} shown, {dropped} late)"), want, smooth >= least));
                    self.step = None;
                }
            }
            (Phase::Jumping { at, asked, frame, seen, first, exact, wait }, _) => {
                let m = crate::perf::stats(app)["monitor"].clone();
                let (shown, strip) = (m["frame"].as_i64(), m["stripFrame"].as_i64());
                if *frame >= 0 {
                    if seen.is_none() && (strip == Some(*frame) || shown.is_some_and(|s| (s - *frame).abs() <= 7)) {
                        *seen = Some(now - *asked);
                    }
                    if shown == Some(*frame) || now - *asked > 6.0 {
                        exact.push((now - *asked) * 1000.0);
                        first.push(seen.take().unwrap_or(6.0) * 1000.0);
                        (*frame, *wait) = (-1, now + 0.25);
                    }
                    return Ok(());
                }
                if now < *wait {
                    return Ok(());
                }
                if *at < JUMPS {
                    let total = app.session.active_sequence().map_or(1, |s| s.settings.frame_rate.frame_at(s.duration())).clamp(1, 360);
                    // the same scattered places on every device
                    *frame = (*at as i64 * 157 + 41) % total;
                    *at += 1;
                    *asked = now;
                    app.session.execute("playhead.set", json!({ "frame": *frame })).map_err(|e| e.to_string())?;
                    return Ok(());
                }
                let (p, e) = (middle(first, 0.95), middle(exact, 0.95));
                let half = middle(exact, 0.5);
                let Step::Scrub { clip } = step else { return Ok(()) };
                let name = self.name(clip);
                self.lines.push(line(format!("{name}: a picture after a jump"), format!("{p:.0} ms for 95%"), "80 ms", p <= 80.0));
                self.lines.push(line(format!("{name}: the exact frame"), format!("{half:.0} ms typical, {e:.0} ms for 95%"), "400 ms", e <= 400.0));
                self.step = None;
            }
            (Phase::Exporting { since, job, path }, _) => {
                let Some(result) = app.session.jobs.iter().find(|j| j.id == *job).map(|j| j.result.lock().unwrap_or_else(|e| e.into_inner()).clone()) else {
                    return Err("the export went away".into());
                };
                let Some(result) = result else { return Ok(()) };
                let took = now - *since;
                let report = result?;
                let seconds = report.frames as f64 / 30.0;
                let minute = took * 60.0 / seconds.max(0.1);
                let by = report.encoder.clone().unwrap_or_default();
                let size = std::fs::metadata(&*path).map_or(0, |m| m.len());
                self.lines.push(line(
                    "Reel from two layers with LUTs",
                    format!("{took:.1} s for {seconds:.0} s, so {minute:.0} s a minute ({by}, {:.1} MB)", size as f64 / 1e6),
                    "90 s for a minute",
                    minute <= 90.0,
                ));
                self.step = None;
            }
            (Phase::Warming(since), _) => {
                if now - *since > WARM {
                    app.stop();
                    let heat = app.touch.host.heat.as_ref().map(|h| h());
                    if let Some(h) = heat {
                        self.lines.push(line("Heat after four minutes of work", format!("Android's step {h} of 6"), "below 2", h < 2));
                    }
                    self.step = None;
                } else if !app.playback.playing {
                    app.session.set_playhead(filmcraft_time::Tick::ZERO);
                    app.play(1.0);
                }
            }
        }
        Ok(())
    }

    fn finish(&mut self, app: &mut FilmcraftApp) {
        self.done = true;
        app.stop();
        if let (Some(before), Some(now)) = (self.battery, app.touch.host.battery.as_ref().map(|b| b())) {
            self.lines.push(Line { what: "Battery used by this check".into(), got: format!("{} points", before - now), want: "", verdict: Verdict::Noted });
        }
        self.clean();
    }

    /// The report: numbers and the device, no file names.
    pub fn report(&self, app: &FilmcraftApp) -> String {
        let mut s = format!("Cutkala {} check\nDevice: {}\n", env!("CARGO_PKG_VERSION"), app.touch.host.about);
        if let Some(g) = &app.gpu {
            let i = g.render_state.adapter.get_info();
            let _ = writeln!(s, "Graphics: {} ({:?}, {} {}), textures to {}", i.name, i.backend, i.driver, i.driver_info, g.max_texture);
        }
        let hw = &crate::perf::stats(app)["decode"]["hardware"];
        let _ = writeln!(s, "Decoder: {hw}");
        s.push('\n');
        for l in &self.lines {
            let mark = match l.verdict {
                Verdict::Pass => "PASS",
                Verdict::Miss => "MISS",
                Verdict::Noted => "note",
            };
            let want = if l.want.is_empty() { String::new() } else { format!("   (goal: {})", l.want) };
            let _ = writeln!(s, "{mark}  {}: {}{want}", l.what, l.got);
        }
        // a message may name the file it is about
        for clip in &self.clips {
            s = s.replace(clip.as_str(), "(clip)");
            if let Some(name) = std::path::Path::new(clip).file_name().and_then(|n| n.to_str()) {
                s = s.replace(name, "(clip)");
            }
        }
        s
    }
}

/// Ask for clips and start. The check opens projects of its own, so unsaved work comes first.
pub(crate) fn start(app: &mut FilmcraftApp) {
    use craft::host::PickRequest;
    if app.session.is_dirty() {
        app.status(tl!("Save your project first: the check opens one of its own."));
        return;
    }
    let kinds: Vec<&str> = filmcraft_media::VIDEO_EXTENSIONS.to_vec();
    let request = PickRequest::open_many("check").title(tl!("Choose up to three clips, one from each camera")).filter(tl!("Video"), &kinds);
    app.pick_ui(request, |app, picked| {
        let paths = crate::native_dialogs::path_strings(&picked);
        if !paths.is_empty() {
            let folder = filmcraft_engine::autosave::default_data_dir().unwrap_or_else(filmcraft_engine::temp_dir).join("Check");
            app.touch.check = Some(Box::new(Check::new(paths, folder)));
        }
    });
}

/// Run the check a frame further and show how far it is.
pub(crate) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let Some(mut check) = app.touch.check.take() else { return };
    check.tick(app, ctx.input(|i| i.time));
    ctx.request_repaint();
    let mut close = false;
    let place = egui::Window::new(tl!("Check this device")).id(egui::Id::unique("cutkala-check")).collapsible(false).resizable(false);
    place.anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -12.0)).default_width((ctx.content_rect().width() - 32.0).min(560.0)).show(ctx, |ui| {
        if !check.done {
            ui.label(check.doing());
            ui.add(egui::ProgressBar::new(check.progress()));
            ui.label(egui::RichText::new(tl!("Leave the device alone until it is done: about ten minutes.")).weak());
        }
        egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.45).show(ui, |ui| {
            for l in &check.lines {
                let (mark, color) = match l.verdict {
                    Verdict::Pass => ("✔", egui::Color32::from_rgb(110, 200, 130)),
                    Verdict::Miss => ("✖", ui.visuals().warn_fg_color),
                    Verdict::Noted => ("•", ui.visuals().weak_text_color()),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(color, mark);
                    ui.label(format!("{}: {}", l.what, l.got));
                });
            }
        });
        ui.horizontal(|ui| {
            let button = |t: &str| egui::Button::new(t.to_owned()).min_size(egui::vec2(120.0, ROW));
            if check.done && ui.add(button(tl!("Share report"))).clicked() {
                let path = check.folder.join("Cutkala check.txt");
                match std::fs::create_dir_all(&check.folder).and_then(|()| std::fs::write(&path, check.report(app))) {
                    Ok(()) => match &app.touch.host.share {
                        Some(share) => share(&path.to_string_lossy()),
                        None => app.status(path.to_string_lossy()),
                    },
                    Err(e) => app.status(e.to_string()),
                }
            }
            close = ui.add(button(if check.done { tl!("Close") } else { tl!("Stop") })).clicked();
        });
    });
    if close {
        app.stop();
        for job in &app.session.jobs {
            job.progress.cancel.store(!check.done, std::sync::atomic::Ordering::Relaxed);
        }
        check.clean();
        let _ = app.session.execute("file.newProject", json!({"force": true}));
        app.show_home_without_project();
    } else {
        app.touch.check = Some(check);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_plays_scrubs_and_exports_every_clip_it_can() {
        let c = Check::new((0..5).map(|i| format!("/x/{i}.mp4")).collect(), "/tmp".into());
        assert_eq!(c.clips.len(), CLIPS);
        assert_eq!(c.steps.iter().filter(|s| matches!(s, Step::Play { layers: 1, .. })).count(), CLIPS);
        assert_eq!(c.steps.back(), Some(&Step::Again));
        assert!(Check::new(Vec::new(), "/tmp".into()).steps.is_empty());
    }

    #[test]
    fn the_middle_and_the_slowest() {
        assert_eq!((middle(&mut [3.0, 1.0, 2.0], 0.5), middle(&mut [3.0, 1.0, 2.0], 0.95)), (2.0, 3.0));
        assert!(middle(&mut [], 0.5).is_nan());
        assert!(sample_lut().lines().count() == 33 * 33 * 33 + 2);
    }

    /// The report leaves the device: the names and folders of clips must not.
    #[test]
    fn the_report_names_no_file() {
        let mut c = Check::new(vec!["/storage/emulated/0/DCIM/Camera/Mumbai trip.mp4".into()], "/tmp".into());
        c.lines.push(line("Playing", "Mumbai trip.mp4: /storage/emulated/0/DCIM/Camera/Mumbai trip.mp4 can't be read".into(), "to run", false));
        c.lines.push(line("Export", "12 s".into(), "90 s for a minute", true));
        let app = FilmcraftApp::new(Default::default(), &egui::Context::default());
        let r = c.report(&app);
        assert!(!r.contains("Mumbai") && r.contains("MISS") && r.contains("PASS  Export: 12 s"), "{r}");
    }
}