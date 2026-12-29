//! The Instagram part of the Export page: what a Reel or a Story of the chosen length needs before it can start, and the
//! check of the finished files.
use craft::theme::TypeRole;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft::ui::layout_components::Row;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::sections::Section;
use craft::ui::style::Variant;
use egui::{Align2, Rect, Vec2, pos2, vec2};
use filmcraft_engine::export::instagram::{self, Check, CheckItem, Problem};
use filmcraft_engine::export::{ExportSettings, InstagramKind};
use filmcraft_engine::project::Sequence;
use filmcraft_engine::time::TimeRange;

use super::FilmcraftApp;
use crate::kit::{Brush, Room, Weight};

/// What the name of a preset ends with when it is the HDR one.
pub(super) const HDR: &str = " HDR";

pub(super) fn is_preset(name: &str) -> bool {
    ["Instagram Reel", "Instagram Reel Max", "Instagram Story"].contains(&name)
}

/// How many finished files the page lists the checks of.
const SHOWN_CHECKS: usize = 10;

/// What an Instagram export of a range needs before it starts.
pub(super) struct Need {
    kind: InstagramKind,
    problem: Option<Problem>,
    /// The files a Story that is too long splits into.
    parts: usize,
    low_frame_rate: bool,
}

impl Need {
    pub(super) fn of(settings: &ExportSettings, q: &Sequence, range: TimeRange) -> Option<Need> {
        let kind = settings.instagram_kind()?;
        let s = &q.settings;
        let rate = settings.resolve(s.width, s.height, s.frame_rate, s.sample_rate).rate;
        let problem = instagram::problem(kind, rate, range);
        let parts = if matches!(problem, Some(Problem::TooLong { .. })) { instagram::split(kind, rate, range).len() } else { 1 };
        Some(Need { kind, problem, parts, low_frame_rate: instagram::is_low_frame_rate(rate) })
    }

    fn is_long_story(&self) -> bool {
        self.kind == InstagramKind::Story && matches!(self.problem, Some(Problem::TooLong { .. }))
    }

    /// Whether the export can start with `choice` made for a Story that is too long.
    pub(super) fn is_met(&self, choice: &str) -> bool {
        self.problem.is_none() || (self.is_long_story() && !choice.is_empty())
    }

    /// Say what is missing, and offer to trim or split a long Story.
    pub(super) fn show(&self, ui: &mut egui::Ui, choice: &mut String, enabled: bool) {
        if !self.is_long_story() {
            choice.clear();
        }
        let notice = |tone, text: String, key: &str| Notice::new(tone, text).layout(NoticeLayout::Inline).automation_key(key.to_owned());
        let Some(problem) = self.problem else {
            if self.low_frame_rate {
                let text = tl!("This export has fewer than 30 frames a second. Instagram recommends at least 30.");
                notice(Tone::Warn, text.into(), "export.instagram.warning").show(ui);
            }
            return;
        };
        if !self.is_long_story() {
            notice(Tone::Bad, problem_text(problem), "export.instagram.problem").show(ui);
            return;
        }
        let (tone, text) = match choice.as_str() {
            "trim" => (Tone::Neutral, tl!("Only the first 60 seconds will be exported.").to_owned()),
            "split" => (Tone::Neutral, tlf!("{n} numbered files will be exported.", n = self.parts)),
            _ => (Tone::Warn, problem_text(problem)),
        };
        notice(tone, text, "export.instagram.problem").show(ui);
        Row::new().wrap(true).show(ui, |ui, _| {
            let options = [("trim", tl!("Trim to the First 60 Seconds").to_owned()), ("split", tlf!("Split into {n} Parts", n = self.parts))];
            for (id, label) in options {
                let mut button = Button::new(label).enabled(enabled).automation_key(format!("export.instagram.{id}"));
                if choice == id {
                    button = button.variant(Variant::PRIMARY);
                }
                if clicked(&button.show(ui)) {
                    *choice = id.to_owned();
                }
            }
        });
    }
}

fn problem_text(problem: Problem) -> String {
    match problem {
        Problem::TooShort { seconds } => {
            tlf!("Instagram needs at least 3 seconds of video. This is {seconds} s long.", seconds = format!("{seconds:.1}"))
        }
        Problem::TooLong { kind: InstagramKind::Reel, seconds } => {
            tlf!("A Reel can be 15 minutes long at most. This is {length}: choose a shorter range.", length = instagram::clock(seconds))
        }
        Problem::TooLong { kind: InstagramKind::Story, seconds } => {
            tlf!("A Story can be 60 seconds long at most. This is {length}: trim it or split it.", length = instagram::clock(seconds))
        }
        Problem::FrameRate { fps } => tlf!("Instagram takes 23 to 60 frames a second. This export has {fps}.", fps = format!("{fps:.0}")),
    }
}

/// The checks of the files exported since the app opened, newest first; the newest is open.
pub(super) fn results(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let checks: Vec<(u64, String, Check)> = app
        .session
        .jobs
        .iter()
        .rev()
        .filter_map(|job| {
            let result = job.result.lock().unwrap_or_else(|e| e.into_inner());
            let report = result.as_ref()?.as_ref().ok()?;
            Some((job.id, file_name(&report.path), report.instagram.clone()?))
        })
        .take(SHOWN_CHECKS)
        .collect();
    for (at, (job, file, check)) in checks.iter().enumerate() {
        let toggled = app.ui.export.toggled_checks.contains(job);
        let mut open = (at == 0) != toggled;
        let failed = check.items.iter().filter(|i| !i.pass).count();
        let title = match failed {
            0 => tlf!("Ready for Instagram: {file}", file),
            1 => tlf!("1 problem for Instagram: {file}", file),
            _ => tlf!("{n} problems for Instagram: {file}", n = failed, file),
        };
        let key = format!("export.instagram.check.{job}");
        Section::new(title).quiet_header().open(Bind::bound(&mut open)).automation_key(key.clone()).show(ui, |ui, _| items(ui, check, &key));
        if open != ((at == 0) != toggled) {
            if toggled {
                app.ui.export.toggled_checks.retain(|id| id != job);
            } else {
                app.ui.export.toggled_checks.push(*job);
            }
        }
    }
}

/// What was checked: what is wrong first, on lines of its own, then what is right, side by side.
fn items(ui: &mut egui::Ui, check: &Check, key: &str) {
    const LINE: f32 = 26.0;
    let (right, wrong): (Vec<_>, Vec<_>) = check.items.iter().partition(|item| item.pass);
    let across = ui.available_width();
    let columns = ((across / 280.0) as usize).clamp(1, 4);
    let rows = wrong.len() + right.len().div_ceil(columns);
    let room = Room::new(vec2(200.0, rows as f32 * LINE)).sizing(Sizing::FillWidth).show(ui).rect;
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let font = brush.font(TypeRole::Caption, Weight::Regular);
    let line = |rect: Rect, item: &CheckItem| {
        let (icon, ink) = if item.pass { ("check", c.status.good.fg) } else { ("warning", c.status.bad.fg) };
        brush.icon(Rect::from_center_size(rect.left_center() + vec2(8.0, 0.0), Vec2::splat(14.0)), icon, ink);
        let label = crate::i18n::t(item.label);
        let text = match (&item.note, item.pass) {
            (Some(note), true) => format!("{}. {}", item.value, crate::i18n::t(note)),
            (Some(note), false) => tlf!("{value}. Needed: {needed}", value = item.value, needed = crate::i18n::t(note)),
            (None, _) => item.value.clone(),
        };
        let at = rect.left_center() + vec2(24.0, 0.0);
        let name = brush.text(at, Align2::LEFT_CENTER, label, font.clone(), c.text.muted, rect.width() - 24.0);
        let left = name.right() + 8.0;
        brush.text(pos2(left, at.y), Align2::LEFT_CENTER, &text, font.clone(), c.text.normal, rect.right() - left - 8.0);
        let word = if item.pass { tl!("Pass") } else { tl!("Fail") };
        crate::automation::access_region(ui, &format!("{key}.{}", item.id), rect, &format!("{word}: {label}, {text}"));
    };
    for (n, item) in wrong.iter().enumerate() {
        line(Rect::from_min_size(room.min + vec2(0.0, n as f32 * LINE), vec2(room.width(), LINE)), item);
    }
    let wide = room.width() / columns as f32;
    let deep = right.len().div_ceil(columns).max(1);
    for (n, item) in right.iter().enumerate() {
        let at = vec2((n / deep) as f32 * wide, (wrong.len() + n % deep) as f32 * LINE);
        line(Rect::from_min_size(room.min + at, vec2(wide, LINE)), item);
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Keeps how the export ended for the page's foot, and how fast this computer exported.
fn note_end(app: &mut FilmcraftApp, result: &Result<filmcraft_export::Report, String>) {
    let ex = &mut app.ui.export;
    let measured = ex.measured.take();
    ex.finished = match result {
        Ok(report) => {
            if let Some((since, pixels)) = measured {
                ex.speed = Some(pixels / since.elapsed().as_secs_f64().max(0.05)).filter(|speed| *speed > 0.0);
            }
            let instagram = report.instagram.as_ref().map(|check| check.passed);
            Some(super::commit::Finished { path: report.path.clone(), instagram, error: None, since: None })
        }
        Err(e) if e == crate::jobs::CANCELLED => None,
        Err(e) => Some(super::commit::Finished { path: super::output_path(ex), instagram: None, error: Some(e.clone()), since: None }),
    };
}

/// Tells the end of an export away from the Export page.
fn toast_end(app: &mut FilmcraftApp) {
    use crate::toasts::{Mood, Offer, Toast};
    let Some(finished) = &app.ui.export.finished else { return };
    let name = std::path::Path::new(&finished.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let toast = match &finished.error {
        Some(error) => Toast::new(Mood::Bad, tlf!("{name} was not exported", name)).detail(error.clone()).offer(Offer::Export),
        None => Toast::new(Mood::Good, tlf!("{name} is ready", name)).offer(Offer::Reveal(finished.path.clone())),
    };
    app.toasts.push(toast);
}

/// Replace the "Exporting" status once the export started here is over. Its result comes a moment
/// after its progress ends, so passes are asked for until it has one: without them the page would say
/// "Exporting" until the mouse moved.
pub(crate) fn settle(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let mut waiting = app.session.export_queue.is_active();
    if let Some(job) = app.ui.export.started.and_then(|id| app.session.jobs.iter().find(|j| j.id == id)) {
        let result = job.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match result {
            None => waiting = true,
            Some(result) => {
                app.ui.export.started = None;
                note_end(app, &result);
                if app.ui.mode != crate::state::Mode::Export {
                    toast_end(app);
                }
                app.ui.status = match result {
                    Ok(report) => match report.instagram.map(|c| c.passed) {
                        Some(true) => tlf!("Exported and ready for Instagram: {path}", path = report.path),
                        Some(false) => tlf!("Exported, but not ready for Instagram: {path}", path = report.path),
                        None => tlf!("Exported {path}", path = report.path),
                    },
                    Err(e) if e == crate::jobs::CANCELLED => tl!("Export cancelled").into(),
                    Err(e) => tlf!("Export failed: {e}", e),
                };
                // the page or the toast has said it
                app.status_told.clone_from(&app.ui.status);
            }
        }
    }
    if waiting {
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}
