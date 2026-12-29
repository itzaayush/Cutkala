//! The Instagram part of the Export page: the preset buttons, what a Reel or a Story of the chosen
//! length needs before it can start, and the check of the finished files.
use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::{Grid, Row};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::sections::Section;
use craft::ui::style::Variant;
use filmcraft_engine::export::instagram::{self, Check, Problem};
use filmcraft_engine::export::{ExportSettings, InstagramKind};
use filmcraft_engine::project::Sequence;
use filmcraft_engine::time::TimeRange;

use super::FilmcraftApp;

/// The Instagram presets and their button labels.
const PRESETS: [(&str, &str, &str); 3] =
    [("Instagram Reel", "Reel", "reel"), ("Instagram Reel Max", "Reel Max", "reelMax"), ("Instagram Story", "Story", "story")];

/// What the name of a preset ends with when it is the HDR one.
pub(super) const HDR: &str = " HDR";

pub(super) fn is_preset(name: &str) -> bool {
    PRESETS.iter().any(|(preset, _, _)| *preset == name)
}

/// How many finished files the page lists the checks of.
const SHOWN_CHECKS: usize = 10;

/// One button per Instagram preset; returns the one clicked, in HDR when the export is.
pub(super) fn preset_buttons(ui: &mut egui::Ui, current: &str, hdr: bool) -> Option<String> {
    let current = current.strip_suffix(HDR).unwrap_or(current);
    let mut chosen = None;
    Row::new().wrap(true).show(ui, |ui, _| {
        for (preset, label, key) in PRESETS {
            let mut button = Button::new(crate::i18n::t(label).to_owned()).automation_key(format!("export.instagram.{key}"));
            if preset == current {
                button = button.variant(Variant::PRIMARY);
            }
            if clicked(&button.show(ui)) {
                chosen = Some(if hdr { format!("{preset}{HDR}") } else { preset.to_owned() });
            }
        }
    });
    chosen
}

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

fn items(ui: &mut egui::Ui, check: &Check, key: &str) {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::fill(1.0)];
    Grid::new(COLUMNS).cells(craft::ui::layout::CellAlign::Top).gap(Gap::Item).fill_width().show(ui, |ui, _| {
        for item in &check.items {
            let (word, tone) = if item.pass { (tl!("Pass"), Tone::Good) } else { (tl!("Fail"), Tone::Bad) };
            Text::new(word).tone(tone).show(ui);
            Text::new(crate::i18n::t(item.label).to_owned()).shade(Shade::Muted).show(ui);
            let text = match (&item.note, item.pass) {
                (Some(note), true) => format!("{}. {}", item.value, crate::i18n::t(note)),
                (Some(note), false) => tlf!("{value}. Needed: {needed}", value = item.value, needed = crate::i18n::t(note)),
                (None, _) => item.value.clone(),
            };
            Text::new(text).automation_key(format!("{key}.{}", item.id)).show(ui);
        }
    });
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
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
                app.ui.status = match result {
                    Ok(report) => match report.instagram.map(|c| c.passed) {
                        Some(true) => tlf!("Exported and ready for Instagram: {path}", path = report.path),
                        Some(false) => tlf!("Exported, but not ready for Instagram: {path}", path = report.path),
                        None => tlf!("Exported {path}", path = report.path),
                    },
                    Err(e) if e == crate::jobs::CANCELLED => tl!("Export cancelled").into(),
                    Err(e) => tlf!("Export failed: {e}", e),
                };
            }
        }
    }
    if waiting {
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}
