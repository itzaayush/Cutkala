//! The Export page: a card for each place a video goes to ([`cards`]), the file's name and folder, the picture as it will
//! be beside them, and one Export button that is always in sight ([`commit`]). Everything else about the file is folded
//! away under More settings; the queue shows over it while there are files in it.
//!
//! Every setting lives in [`ExportUi`] (serde, `ui.inspect` / `ui.set {"export": {…}}`) and every
//! action runs an engine command (`file.exportMedia`, `export.queue.*`, `export.presets.*`,
//! `export.quick`).
//!
//! Automation ids: `export.instagram.reel|reelMax|story`, `export.choice.youtube|custom` (the cards), `export.section.more`
//! (More settings), `export.section.queue`, `export.progress`, `export.finished`, `export.failed`, `export.reveal`, `export.fileName`, `export.location`, `export.preset`, `export.preset.more`,
//! `export.format`, `export.hdr.off|on` (Standard / HDR, where there is HDR), `export.colour` (with HDR10), `export.colour.advice`,
//! `export.section.<video|audio|multiplexer|captions|effects|metadata>`,
//! `export.video.*`, `export.audio.*`, `export.effects.*`, `export.metadata.*`, `export.range`,
//! `export.captions.warning` and `export.captions.burn` when the selected range would omit captions,
//! `export.preview.seek` (integer `frame`), `export.preview.toggle|first|last|stepBack|stepForward`,
//! `export.instagram.trim|split` (a Story over 60 seconds),
//! `export.instagram.problem|warning`, `export.instagram.check.<job>[.<item>]` (the finished file's check),
//! `export.preview.scrub`, `export.preview.timecode`, `export.scaling`, `export.summary`, `export.estimate`, `export.sendToQueue`, `export.button`.
use filmcraft_engine::export::presets::{DEFAULT_PRESET, preset_key};
use filmcraft_engine::export::{
    AudioCodec, BitrateMode, ExportSettings, ExrCompression, FieldOrder, Format, GpuRendering, H264Profile, HardwareEncoding, Multiplexer, MxfVideoCodec,
    HdrSignal, Placement, SampleFormat, Scaling, TextOverlay, UncompressedPixelFormat, builtin_presets,
};
use filmcraft_engine::hdr::Advice;
use filmcraft_engine::time::{FrameRate, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::frames::{FrameKey, Target};

mod cards;
mod commit;
pub(crate) mod instagram;
pub(crate) mod presets;
mod preview;
mod queue;
mod quick;
mod settings;

#[cfg(test)]
pub(crate) use preview::RANGES;
use preview::preview_column;
pub(crate) use preview::{preview_bounds, preview_command};
use queue::queue_column;
pub use quick::quick_export;
#[cfg(test)]
pub(crate) use settings::PARS;
use settings::settings_column;

/// Export mode state.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportUi {
    /// The preset the settings came from ("Custom" once edited).
    pub preset: String,
    pub settings: ExportSettings,
    /// File name without extension, and the folder.
    pub file_name: String,
    pub location: String,
    /// Whether the displayed folder still follows the default.
    #[serde(skip)]
    pub(crate) location_uses_default: bool,
    /// `entire` | `inOut` | `workArea` | `custom`.
    pub range: String,
    pub custom_start: f64,
    pub custom_end: f64,
    /// What to do with a Story over 60 seconds: `trim`, `split` or not chosen yet.
    pub over_length: String,
    /// Expanded settings sections.
    pub open_sections: Vec<String>,
    /// The sequence the file name was taken from.
    pub for_sequence: Option<u64>,
    /// Quick Export popup.
    pub quick_open: bool,
    pub quick_path: String,
    #[serde(skip)]
    pub(crate) quick_folder_uses_default: bool,
    /// The default folder last worked out and what it came from (the preference and the project
    /// path), so the per-frame sync does not touch the filesystem again until either changes.
    #[serde(skip)]
    pub(crate) default_dir: Option<((String, Option<String>), std::path::PathBuf)>,
    pub quick_preset: String,
    /// The sequence and its In/Out marks the Range was last chosen for: when either changes, the
    /// Range follows them again (Source In/Out with marks set, else Entire Source; #2749). Part of
    /// the state, so a `ui.set` of other export fields keeps it (and a chosen Range stays).
    pub range_for: Option<(u64, Option<i64>, Option<i64>)>,
    /// The Export page's render queue selection.
    #[serde(skip)]
    pub queue_selection: craft::behavior::Selection<craft::timeline::ui::RenderItemId>,
    /// The sequence whose HDR setting the colour was last chosen for, and what it was.
    #[serde(skip)]
    pub(crate) hdr_for: Option<(u64, bool)>,
    /// The preset and settings to go back to from HDR.
    #[serde(skip)]
    pub(crate) before_hdr: Option<(String, ExportSettings)>,
    /// The export started here whose end the status line still has to tell.
    #[serde(skip)]
    pub(crate) started: Option<u64>,
    /// When that export started and the pixels it makes, to tell how fast this computer is.
    #[serde(skip)]
    pub(crate) measured: Option<(web_time::Instant, f64)>,
    /// Pixels a second of the last export, for the times on the page.
    #[serde(skip)]
    pub(crate) speed: Option<f64>,
    /// How the last export started here ended.
    #[serde(skip)]
    pub(crate) finished: Option<commit::Finished>,
    /// The Instagram checks opened or closed by hand, by job.
    #[serde(skip)]
    pub(crate) toggled_checks: Vec<u64>,
    /// The open Preset Manager's dialog id.
    #[serde(skip)]
    pub(super) manager_dialog: Option<egui::Id>,
    /// The preset picker's state.
    #[serde(skip)]
    picker: craft::ui::patterns::presets::PresetState<craft::ui::patterns::presets::PresetKey<settings::PresetCopy>>,
}
/// A text value that cannot be committed blank.
#[derive(Clone)]
pub(super) struct NonBlank;

impl craft::behavior::Codec for NonBlank {
    type Value = String;

    fn format(&self, value: &String) -> String {
        value.clone()
    }

    fn parse(&self, text: &str, _start: &String) -> Result<String, craft::behavior::NotAValue> {
        if text.trim().is_empty() { Err(craft::behavior::NotAValue) } else { Ok(text.to_owned()) }
    }

    fn applies_as_typed(&self, text: &str) -> bool {
        !text.trim().is_empty()
    }
}

impl ExportUi {
    /// Whether the export is HDR, and how, for a sequence that is `seq_hdr` by itself.
    pub(crate) fn hdr(&self, seq_hdr: Option<HdrSignal>) -> Option<HdrSignal> {
        self.settings.hdr.or(seq_hdr).filter(|_| !self.settings.sdr)
    }

    /// Choose standard colour or HDR. HDR may need another format, so standard goes back to what was
    /// there before it.
    pub(crate) fn choose_hdr(&mut self, hdr: Option<HdrSignal>) {
        if hdr.is_some() && self.settings.hdr.is_none() {
            self.before_hdr = Some((self.preset.clone(), self.settings.clone()));
        }
        let instagram = self.preset.strip_suffix(instagram::HDR).unwrap_or(&self.preset);
        let instagram = instagram::is_preset(instagram).then(|| instagram.to_owned());
        match (hdr, self.before_hdr.take(), instagram) {
            (None, Some((preset, settings)), _) => (self.preset, self.settings) = (preset, settings),
            (_, before, Some(preset)) => {
                self.before_hdr = before;
                let name = if hdr.is_some() { format!("{preset}{}", instagram::HDR) } else { preset };
                if let Some(p) = filmcraft_engine::export::presets::find_builtin(&name) {
                    (self.preset, self.settings) = (p.name, p.settings);
                }
                if hdr == Some(HdrSignal::Pq) {
                    self.settings.choose_hdr(hdr);
                }
            }
            (_, before, None) => {
                self.before_hdr = before;
                self.settings.choose_hdr(hdr);
            }
        }
    }

    /// [`Self::choose_hdr`] for a sequence that is `seq_hdr` by itself: standard has to be asked for there, also of
    /// the settings that come back from before HDR.
    pub(crate) fn choose_colour(&mut self, hdr: Option<HdrSignal>, seq_hdr: Option<HdrSignal>) {
        self.choose_hdr(hdr);
        if hdr.is_none() && seq_hdr.is_some() {
            self.settings.sdr = true;
        }
    }

    /// Takes over the state of `old` that is not serialized (the queue selection, the open Preset Manager, the preset
    /// picker): a `ui.set` patch replaces the state through JSON, which leaves these out.
    pub(crate) fn keep_unserialized(&mut self, old: ExportUi) {
        self.queue_selection = old.queue_selection;
        self.hdr_for = old.hdr_for;
        self.before_hdr = old.before_hdr;
        self.started = old.started;
        (self.measured, self.speed, self.finished) = (old.measured, old.speed, old.finished);
        self.toggled_checks = old.toggled_checks;
        self.manager_dialog = old.manager_dialog;
        self.picker = old.picker;
    }
}

impl Default for ExportUi {
    fn default() -> Self {
        let preset = filmcraft_engine::export::presets::find_builtin(DEFAULT_PRESET).map(|p| p.settings).unwrap_or_default();
        ExportUi {
            preset: DEFAULT_PRESET.into(),
            settings: preset,
            file_name: String::new(),
            location: String::new(),
            location_uses_default: false,
            range: "entire".into(),
            custom_start: 0.0,
            custom_end: 10.0,
            over_length: String::new(),
            open_sections: vec!["video".into(), "audio".into()],
            for_sequence: None,
            quick_open: false,
            quick_path: String::new(),
            quick_folder_uses_default: false,
            default_dir: None,
            quick_preset: String::new(),
            range_for: None,
            queue_selection: Default::default(),
            hdr_for: None,
            before_hdr: None,
            started: None,
            measured: None,
            speed: None,
            finished: None,
            toggled_checks: Vec::new(),
            manager_dialog: None,
            picker: Default::default(),
        }
    }
}

pub const CUSTOM: &str = "Custom";
/// The preset for long videos.
pub(crate) const YOUTUBE: &str = "YouTube 2160p 4K Ultra HD";

fn settings_json(s: &ExportSettings) -> Value {
    serde_json::to_value(s).unwrap_or_default()
}

/// The HDR the exports of `q` have by themselves: its working space's.
fn hdr_of(q: &filmcraft_engine::project::Sequence) -> Option<HdrSignal> {
    match q.settings.color.working {
        filmcraft_color::WorkingSpace::Rec2100Pq => Some(HdrSignal::Pq),
        filmcraft_color::WorkingSpace::Rec2100Hlg => Some(HdrSignal::Hlg),
        filmcraft_color::WorkingSpace::Rec709 => None,
    }
}

/// Whether `settings` are still those of the preset `name`: as they are in the library, or, for the page's choices,
/// the same in HDR.
fn is_preset(app: &FilmcraftApp, name: &str, settings: &ExportSettings) -> bool {
    let Some(mut preset) = app.session.export_presets.find(name) else { return false };
    let now = settings_json(settings);
    if settings_json(&preset.settings) == now {
        return true;
    }
    if cards::choice_name(name).is_none() {
        return false;
    }
    if settings.hdr.is_some() {
        preset.settings.choose_hdr(settings.hdr);
    } else {
        // standard colour asked for on an HDR timeline
        preset.settings.sdr = settings.sdr;
    }
    settings_json(&preset.settings) == now
}

/// Apply a preset by name (from the engine's library).
pub fn apply_preset(app: &mut FilmcraftApp, name: &str) -> bool {
    match app.session.export_presets.find(name) {
        Some(p) => {
            app.ui.export.settings = p.settings;
            app.ui.export.preset = p.name;
            app.ui.export.before_hdr = None;
            true
        }
        None => {
            app.ui.status = tlf!("No export preset named `{name}`", name);
            false
        }
    }
}

/// The name that will be used on disk, shared by the path and the settings preview.
fn output_file_name(ex: &ExportUi) -> String {
    // The user picks the folder in Location; the name must stay one component.
    let name = filmcraft_engine::export_tools::file_safe(&ex.file_name);
    format!("{name}.{}", ex.settings.extension())
}

/// Full output path of the current settings.
pub fn output_path(ex: &ExportUi) -> String {
    let dir = filmcraft_engine::export_tools::expand_home(ex.location.trim());
    let file = output_file_name(ex);
    if dir.is_empty() { file } else { std::path::Path::new(&dir).join(file).to_string_lossy().to_string() }
}

/// Engine params for the current settings (`file.exportMedia` / `export.queue.add`).
pub fn export_params(app: &FilmcraftApp) -> Value {
    let ex = &app.ui.export;
    let mut p = json!({"path": output_path(ex), "settings": settings_json(&ex.settings), "range": ex.range});
    if ex.range == "custom" {
        p["startSeconds"] = json!(ex.custom_start);
        p["endSeconds"] = json!(ex.custom_end);
    }
    if !ex.over_length.is_empty() {
        p["overLength"] = json!(ex.over_length);
    }
    p
}

/// [`filmcraft_engine::export_tools::default_export_dir`], worked out again only when the
/// preference or the project path changes (it can stat `~/Movies`, and this runs every frame).
pub(crate) fn default_dir(app: &mut FilmcraftApp) -> std::path::PathBuf {
    let key = (app.session.prefs.general.default_output_folder.clone(), app.session.path.clone());
    if let Some((cached, dir)) = &app.ui.export.default_dir
        && *cached == key
    {
        return dir.clone();
    }
    let dir = filmcraft_engine::export_tools::default_export_dir(&app.session);
    app.ui.export.default_dir = Some((key, dir.clone()));
    dir
}

fn sync_sequence(app: &mut FilmcraftApp) {
    let Some(seq) = app.session.state.active_sequence else { return };
    if app.ui.export.for_sequence != Some(seq.0) || app.ui.export.file_name.is_empty() {
        app.ui.export.file_name =
            filmcraft_engine::export_tools::file_safe(&app.session.project.item(seq).map(|i| i.name.clone()).unwrap_or_else(|| "Sequence".into()));
        app.ui.export.for_sequence = Some(seq.0);
    }
    if app.ui.export.location_uses_default || app.ui.export.location.trim().is_empty() {
        app.ui.export.location = default_dir(app).to_string_lossy().into_owned();
        app.ui.export.location_uses_default = true;
    }
    // An HDR timeline starts with an HDR export, and one switched back with a standard one.
    let hdr = app.session.project.sequence(seq).is_some_and(|q| q.settings.hdr);
    if app.ui.export.hdr_for != Some((seq.0, hdr)) {
        let was_hdr = app.ui.export.hdr_for.is_some_and(|(_, hdr)| hdr);
        app.ui.export.hdr_for = Some((seq.0, hdr));
        if hdr != was_hdr && (!hdr || filmcraft_engine::export::hdr_available(Format::Hevc)) {
            app.ui.export.choose_hdr(hdr.then_some(HdrSignal::Hlg));
        }
    }
    // As Premiere does: a sequence with In/Out marks exports that range unless another is chosen.
    // Only when the sequence or its marks change, so a Range picked by hand (or `ui.set`) stays.
    let marks = app.session.project.sequence(seq).map(|q| (q.mark_in.map(|t| t.0), q.mark_out.map(|t| t.0))).unwrap_or_default();
    let now = Some((seq.0, marks.0, marks.1));
    if app.ui.export.range_for != now {
        app.ui.export.range_for = now;
        app.ui.export.range = if marks.0.is_some() || marks.1.is_some() { "inOut" } else { "entire" }.into();
    }
}

/// Export and Quick Export wait for the queue: two encodes at once would compete for the machine.
pub(super) fn is_export_busy(app: &FilmcraftApp) -> bool {
    crate::jobs::running_export(app).is_some() || app.session.export_queue.is_active()
}

/// The settings, the range and Send to Queue lock only while an Export runs (#2670). A queued
/// item keeps its own copy of the settings and the project, so more can be queued while the queue
/// encodes (#4040).
pub(super) fn are_settings_locked(app: &FilmcraftApp) -> bool {
    crate::jobs::running_export(app).is_some()
}

/// The key of More settings among the open sections.
const MORE: &str = "more";

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    use craft::behavior::ColumnWidth;
    use craft::ui::contract::{Gap, Pad, Props as _, Scroll, Show as _, ShowContainer as _};
    use craft::ui::layout_components::{Grid, Stack};
    use craft::ui::style::SurfaceKind;

    let sequence = app.session.state.active_sequence;
    if sequence.is_some() {
        sync_sequence(app);
    }
    let before = settings_json(&app.ui.export.settings);
    let locked = are_settings_locked(app);
    let q = app.session.active_sequence().cloned();
    // the page's cards stand apart as the editor's do, and as far from the window's edges
    let gap = craft::ui::runtime::env::Env::of(ui).tokens.tokens().size.pane.gap;
    let room = ui.available_rect_before_wrap();
    let room = egui::Rect::from_min_max(room.min + egui::vec2(gap, 0.0), room.max - egui::vec2(gap, if app.status_bar_shown { 0.0 } else { gap }));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room).id_salt("export-page"));
    let Some((q, seq_id)) = q.zip(sequence) else {
        let page = Stack::new().surface(SurfaceKind::Panel).pad(Pad::Regular).fill().show(&mut child, |ui, _| {
            super::empty_state(tl!("Open a sequence to export")).show(ui);
        });
        crate::look::round_card(&child, page.output.rect);
        return;
    };
    // an upright picture needs less of the width than a wide one
    let beside = if q.settings.height > q.settings.width { 0.42 } else { 0.72 };
    let cards = std::cell::RefCell::new(Vec::new());
    let app_cell = std::cell::RefCell::new(&mut *app);
    Stack::new()
        .fill()
        .footer(|ui, _| {
            let from = ui.cursor().min;
            commit::show(&mut app_cell.borrow_mut(), ui, &q);
            cards.borrow_mut().push(egui::Rect::from_min_max(from, egui::pos2(ui.max_rect().right(), ui.min_rect().bottom())));
        })
        .footer_gap(Gap::Pane)
        .show(&mut child, |ui, _| {
            // a phone has room for the choices only: the picture is a tap away, in the editor
            if ui.available_width() < 560.0 {
                let app = &mut **app_cell.borrow_mut();
                let page = Stack::new().label(tl!("Export")).surface(SurfaceKind::Panel).pad(Pad::Regular).gap(Gap::Section).fill().scroll(Scroll::vertical()).show(
                    ui,
                    |ui, _| choices_column(app, ui, &q, locked),
                );
                cards.borrow_mut().push(page.output.rect);
                return;
            }
            Grid::of_columns(vec![ColumnWidth::fill(1.0), ColumnWidth::fill(beside)]).gap(Gap::Pane).fill().show(ui, |ui, _| {
                let app = &mut **app_cell.borrow_mut();
                let left = Stack::new().label(tl!("Export")).surface(SurfaceKind::Panel).pad(Pad::Roomy).gap(Gap::Section).fill().scroll(Scroll::vertical()).show(
                    ui,
                    |ui, _| choices_column(app, ui, &q, locked),
                );
                let right = Stack::new()
                    .label(tl!("Preview"))
                    .surface(SurfaceKind::Panel)
                    .pad(Pad::Regular)
                    .fill()
                    .show(ui, |ui, _| preview_column(app, ui, seq_id));
                cards.borrow_mut().extend([left.output.rect, right.output.rect]);
            });
        });
    for card in cards.into_inner() {
        crate::look::round_card(&child, card);
    }
    if sequence.is_some()
        && settings_json(&app.ui.export.settings) != before
        && app.ui.export.preset != CUSTOM
        && !is_preset(app, &app.ui.export.preset, &app.ui.export.settings)
    {
        app.ui.export.preset = CUSTOM.into();
    }
}

/// In plain words whether HDR is worth it here, where the choice made is not the better one.
fn advice_line(ui: &mut egui::Ui, advice: Advice, hdr: bool) {
    use craft::ui::contract::{Props as _, Show as _};
    use craft::ui::display::{Shade, Text};

    let said = match (advice, hdr) {
        (Advice::NoHdrClips | Advice::NotBright, true) | (Advice::Useful, false) => true,
        (Advice::Looking, _) => {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            false
        }
        _ => false,
    };
    if said {
        let text = crate::i18n::t(advice.text()).to_owned();
        Text::new(text).role(craft::ui::style::TypeRole::Caption).shade(Shade::Muted).automation_key("export.colour.advice").show(ui);
    }
}

/// The cards, the file, the check of what was exported, and the folded rest.
fn choices_column(app: &mut FilmcraftApp, ui: &mut egui::Ui, q: &filmcraft_engine::project::Sequence, locked: bool) {
    use craft::ui::choice::Segmented;
    use craft::ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft::ui::display::{Shade, Text};
    use craft::ui::layout_components::{Row, Stack};
    use craft::ui::sections::Section;
    use craft::ui::style::TypeRole;

    let (start, end) = preview::range_ticks(&app.ui.export, q);
    let hdr = app.ui.export.hdr(hdr_of(q));
    let advice = filmcraft_engine::hdr::advice(&app.session, q);
    // HDR is offered where there is any, and where this computer can make it; More settings has it always
    let there_is_some = filmcraft_engine::hdr::is_hdr(q) || (advice != Advice::NoHdrClips && filmcraft_engine::export::hdr_available(Format::Hevc));
    let offered = app.ui.export.settings.has_video() && (hdr.is_some() || there_is_some);
    Row::new().fill_width().show(ui, |ui, _| {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Text::new(tl!("Export")).role(TypeRole::PageTitle).show(ui);
            Text::new(tl!("Where will it be seen?")).shade(Shade::Muted).show(ui);
        });
        if offered {
            crate::kit::Room::new(egui::vec2(8.0, 20.0)).sizing(Sizing::FillWidth).show(ui);
            let on = if hdr == Some(HdrSignal::Pq) { tl!("HDR10") } else { tl!("HDR") };
            let choices = [Entry::new(false, tl!("Standard")).full_key("export.hdr.off"), Entry::new(true, on).full_key("export.hdr.on")];
            let picked = Segmented::new(tl!("Color"), Bind::given(hdr.is_some()), &choices).enabled(!locked).show(ui).value().copied();
            if let Some(on) = picked.filter(|on| *on != hdr.is_some()) {
                app.ui.export.choose_colour(on.then_some(HdrSignal::Hlg), hdr_of(q));
            }
        }
    });
    if let Some(choice) = cards::show(app, ui, q, end - start, !locked) {
        app.ui.export.finished = None;
        if choice == CUSTOM {
            // its settings are the ones there are; the rest of them opens to change them
            app.ui.export.preset = CUSTOM.into();
            if !app.ui.export.open_sections.iter().any(|s| s == MORE) {
                app.ui.export.open_sections.push(MORE.into());
            }
        } else {
            apply_preset(app, choice);
            cards::keep_hdr(&mut app.ui.export, hdr);
        }
    }
    if offered {
        advice_line(ui, advice, app.ui.export.hdr(hdr_of(q)).is_some());
    }
    instagram::results(app, ui);
    craft::ui::runtime::env::with_env(ui, |overrides| overrides.enabled = Some(!locked), |ui| settings::file_rows(app, ui, q, locked));
    // the files that wait stand before the settings: they are what the user just did
    queue_column(app, ui);
    let mut open = app.ui.export.open_sections.iter().any(|s| s == MORE);
    let was = open;
    Section::new(tl!("More settings")).quiet_header().open(Bind::bound(&mut open)).automation_key("export.section.more").show(ui, |ui, _| {
        craft::ui::runtime::env::with_env(ui, |overrides| overrides.enabled = Some(!locked), |ui| settings_column(app, ui));
        preview::summary(app, ui, q);
    });
    if open != was {
        app.ui.export.open_sections.retain(|s| s != MORE);
        if open {
            app.ui.export.open_sections.push(MORE.into());
        }
    }
}

#[cfg(test)]
mod mkv_ui_tests {
    use super::*;

    /// Picking Matroska for each video format it supports names the output `.mkv`.
    #[test]
    fn choosing_matroska_names_the_file_mkv() {
        for format in [Format::H264, Format::Av1, Format::ProRes] {
            let ex = ExportUi {
                settings: ExportSettings { format, multiplexer: Multiplexer::Mkv, ..Default::default() },
                file_name: "Sequence".into(),
                ..Default::default()
            };
            assert_eq!(ex.settings.effective_multiplexer(), Multiplexer::Mkv, "{format:?}");
            assert!(output_path(&ex).ends_with("Sequence.mkv"), "{format:?}: {}", output_path(&ex));
        }
    }

    #[test]
    fn standard_colour_goes_back_to_what_was_there_before_hdr() {
        let mut ex = ExportUi::default();
        ex.settings.bitrate_kbps = 7000;
        let before = settings_json(&ex.settings);
        ex.choose_hdr(Some(HdrSignal::Hlg));
        assert_eq!((ex.settings.format, ex.hdr(None)), (Format::Hevc, Some(HdrSignal::Hlg)));
        ex.choose_hdr(Some(HdrSignal::Pq));
        assert_eq!(ex.hdr(None), Some(HdrSignal::Pq));
        ex.choose_hdr(None);
        assert_eq!((settings_json(&ex.settings), ex.preset.as_str(), ex.hdr(None)), (before, DEFAULT_PRESET, None));

        // an Instagram preset changes to its twin, whichever was there first
        let named = |name: &str| filmcraft_engine::export::presets::find_builtin(name).unwrap();
        let reel = named("Instagram Reel HDR");
        let mut ex = ExportUi { preset: reel.name, settings: reel.settings, ..Default::default() };
        ex.choose_hdr(None);
        assert_eq!((ex.preset.as_str(), settings_json(&ex.settings)), ("Instagram Reel", settings_json(&named("Instagram Reel").settings)));
        ex.choose_hdr(Some(HdrSignal::Hlg));
        assert_eq!(ex.preset, "Instagram Reel HDR");
    }

    #[test]
    fn a_choice_card_keeps_hdr_and_goes_back_to_standard() {
        let named = |name: &str| filmcraft_engine::export::presets::find_builtin(name).unwrap();
        for (choice, in_hdr) in [("Instagram Story", "Instagram Story HDR"), (YOUTUBE, YOUTUBE)] {
            let preset = named(choice);
            let mut ex = ExportUi { preset: preset.name, settings: preset.settings, ..Default::default() };
            ex.choose_hdr(Some(HdrSignal::Hlg));
            assert_eq!((ex.preset.as_str(), ex.hdr(None), ex.settings.format), (in_hdr, Some(HdrSignal::Hlg), Format::Hevc), "{choice}");
            assert_eq!(cards::choice_name(&ex.preset), cards::choice_name(choice), "its card stays the chosen one");
            ex.choose_hdr(None);
            assert_eq!((ex.preset.as_str(), settings_json(&ex.settings)), (choice, settings_json(&named(choice).settings)));
        }
    }

    #[test]
    fn displayed_output_name_matches_the_output_path() {
        let ex = ExportUi { file_name: "My edit?".into(), location: "/exports".into(), ..Default::default() };
        let name = output_file_name(&ex);
        assert_eq!(name, format!("My edit_.{}", ex.settings.extension()));
        let path = output_path(&ex);
        assert_eq!(std::path::Path::new(&path).file_name().and_then(|name| name.to_str()), Some(name.as_str()));
    }

    #[test]
    fn output_path_keeps_a_project_supplied_name_inside_the_location() {
        for name in ["../../outside", "/etc/passwd", r"..\..\outside", "..", "", "  "] {
            let ex = ExportUi { file_name: name.into(), location: "/exports".into(), ..Default::default() };
            let out = std::path::PathBuf::from(output_path(&ex));
            assert_eq!(out.parent(), Some(std::path::Path::new("/exports")), "{name:?} became {out:?}");
        }
    }
}
