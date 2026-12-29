//! Export mode (header "Export"), laid out like Premiere 26: Destinations and the export queue on
//! the left; the Media File settings in the middle (File Name, Location, Preset, Format, then the
//! Video, Audio, Multiplexer, Captions, Effects and Metadata sections); the preview, Range,
//! Scaling, the Summary with the estimated file size, and Send to Queue / Export on the right.
//!
//! Every setting lives in [`ExportUi`] (serde, `ui.inspect` / `ui.set {"export": {…}}`) and every
//! action runs an engine command (`file.exportMedia`, `export.queue.*`, `export.presets.*`,
//! `export.quick`).
//!
//! Automation ids: `export.fileName`, `export.location`, `export.preset`, `export.preset.more`,
//! `export.format`, `export.colour`, `export.colour.advice`, `export.section.<video|audio|multiplexer|captions|effects|metadata>`,
//! `export.video.*`, `export.audio.*`, `export.effects.*`, `export.metadata.*`, `export.range`,
//! `export.captions.warning` and `export.captions.burn` when the selected range would omit captions,
//! `export.preview.seek` (integer `frame`), `export.preview.toggle|first|last|stepBack|stepForward`,
//! `export.instagram.reel|reelMax|story` (the preset buttons), `export.instagram.trim|split` (a Story over 60 seconds),
//! `export.instagram.problem|warning`, `export.instagram.check.<job>[.<item>]` (the finished file's check),
//! `export.preview.scrub`, `export.preview.timecode`, `export.scaling`, `export.summary`, `export.estimate`, `export.sendToQueue`, `export.button`.
use filmcraft_engine::export::presets::{DEFAULT_PRESET, preset_key};
use filmcraft_engine::export::{
    AudioCodec, BitrateMode, ExportSettings, ExrCompression, FieldOrder, Format, GpuRendering, H264Profile, HardwareEncoding, Multiplexer, MxfVideoCodec,
    HdrSignal, Placement, SampleFormat, Scaling, TextOverlay, UncompressedPixelFormat, builtin_presets, format_bytes,
};
use filmcraft_engine::time::{FrameRate, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::frames::{FrameKey, Target};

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

    /// Takes over the state of `old` that is not serialized (the queue selection, the open Preset Manager, the preset
    /// picker): a `ui.set` patch replaces the state through JSON, which leaves these out.
    pub(crate) fn keep_unserialized(&mut self, old: ExportUi) {
        self.queue_selection = old.queue_selection;
        self.hdr_for = old.hdr_for;
        self.before_hdr = old.before_hdr;
        self.started = old.started;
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
            toggled_checks: Vec::new(),
            manager_dialog: None,
            picker: Default::default(),
        }
    }
}

pub const CUSTOM: &str = "Custom";

fn settings_json(s: &ExportSettings) -> Value {
    serde_json::to_value(s).unwrap_or_default()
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

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    use craft::behavior::ColumnWidth;
    use craft::ui::contract::{Gap, Pad, Props as _, Show as _, ShowContainer as _};
    use craft::ui::layout_components::{Grid, Stack};
    use craft::ui::sections::Panel;
    use craft::ui::style::SurfaceKind;

    let sequence = app.session.state.active_sequence;
    if sequence.is_some() {
        sync_sequence(app);
    }
    let before = settings_json(&app.ui.export.settings);
    let locked = are_settings_locked(app);
    // Production's shares at a desktop window: a narrow Destinations sidebar, the preview column two fifths of the page.
    // In a narrow window the sidebar stays a dock column wide, as production's fixed sidebar did, so its queue
    // buttons keep their labels.
    let sidebar = {
        let env = craft::ui::runtime::env::Env::of(ui);
        craft::ui::contract::LeastWidth::DockColumn.points(craft::ui::style::StyleCx::of_env(ui.ctx(), &env).tokens)
    };
    // In a narrow window the settings form gives way, cut at its pane's edge, and the preview keeps its column, as
    // production's did.
    let columns = vec![ColumnWidth::fill_at_least(2.0, sidebar), ColumnWidth::fill(3.8).giving_way(), ColumnWidth::fill(4.0)];
    // The three panes stand apart as the edit page's docked panels do, a pane gap of the window's background between them.
    Grid::of_columns(columns).gap(Gap::Pane).fill().show(ui, |ui, _| {
        // The sidebar holds still, as production's: only the queue's list scrolls, and its Start Queue, Stop and Clear
        // Finished stand at the sidebar's foot.
        Stack::new().label(tl!("Destinations")).surface(SurfaceKind::Panel).pad(Pad::Regular).fill().show(ui, |ui, _| queue_column(app, ui));
        // The settings and the preview stand off their panes' edges as production's did (14 px): the control pad
        // inside the panel's own.
        Panel::new(tl!("Media File")).enabled(!locked).show(ui, |ui, _| {
            if sequence.is_some() {
                Stack::new().pad(Pad::Control).fill_width().show(ui, |ui, _| settings_column(app, ui));
            } else {
                super::empty_state(tl!("Open a sequence to export")).show(ui);
            }
        });
        Panel::new(tl!("Preview")).show(ui, |ui, _| {
            if let Some(seq_id) = sequence {
                Stack::new().pad(Pad::Control).fill().show(ui, |ui, _| preview_column(app, ui, seq_id));
            }
        });
    });
    if sequence.is_some()
        && settings_json(&app.ui.export.settings) != before
        && app.ui.export.preset != CUSTOM
        && app.session.export_presets.find(&app.ui.export.preset).is_none_or(|p| settings_json(&p.settings) != settings_json(&app.ui.export.settings))
    {
        app.ui.export.preset = CUSTOM.into();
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
