//! Color Grading panel: Basic Correction, Creative, Curves (RGB + hue curves), Color Wheels,
//! HSL Secondary, Vignette — editing the selected clip's Color Grading effect through engine commands.
//!
//! In an HDR sequence (Rec. 2100 PQ / HLG working space) Basic Correction shows HDR White and
//! HDR Specular and Curves shows HDR Range (cd/m²): the sliders and curves then span 0 … that
//! many nits (see `filmcraft_color::grade`). Automation ids for those and HSL Secondary ▸ Refine:
//! `lumetri.param.<id>` (`hdr_white`, `hdr_specular`, `curves_hdr_range`, `hsl_denoise`,
//! `hsl_blur`); Color Match: `lumetri.match.comparisonView` (toggles the Program monitor's
//! Comparison View, whose reference frame Apply Match then uses).

use egui::{Color32, Rect};
use filmcraft_project::{ClipId, EffectInstance, ParamValue};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::FilmcraftApp;

pub(super) fn selected(app: &FilmcraftApp) -> Option<(ClipId, filmcraft_project::TrackItem)> {
    let seq = app.session.active_sequence()?;
    app.session.state.selection.iter().find_map(|c| {
        let (tid, it) = seq.find_item(*c)?;
        (seq.track(tid)?.kind == filmcraft_project::TrackKind::Video).then(|| (*c, it.clone()))
    })
}

/// The shown video clip when it has an enabled Color Grading effect.
pub(crate) fn graded_clip(app: &FilmcraftApp) -> Option<ClipId> {
    selected(app).filter(|(_, item)| item.effects.iter().any(|effect| effect.enabled && effect.effect == "lumetri")).map(|(clip, _)| clip)
}

/// The engine commands of the Color Grading panel's menu; the app catalog names them, as they take a file.
pub(crate) const PANEL_COMMANDS: &[&str] = &["lumetri.exportCube"];

/// The Color Grading panel's command rows.
pub(crate) fn panel_rows(app: &FilmcraftApp) -> Vec<craft::ui::menu::PanelRow> {
    use craft::keymap::CommandRef;
    use craft::ui::menu::PanelRow;

    // command_states answers lumetri.exportCube through graded_clip
    let params = graded_clip(app).map_or(Value::Null, |clip| json!({"clip": clip.0}));
    vec![PanelRow::keyed("exportCube", PanelRow::Command(CommandRef::with_params("lumetri.exportCube", params)))]
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    use craft::ui::contract::{Pad, ShowContainer as _};
    use craft::ui::layout_components::Stack;

    // The panel's content keeps the panel padding from its edges, as production's did.
    Stack::new().fill().pad(Pad::Regular).show_at(ui, rect, |ui, _| panel_body(app, ui));
}

/// The three tonal-range wheels: equal columns.
static THIRDS: &[craft::behavior::ColumnWidth] =
    &[craft::behavior::ColumnWidth::fill(1.0), craft::behavior::ColumnWidth::fill(1.0), craft::behavior::ColumnWidth::fill(1.0)];

fn panel_body(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    use craft::behavior::cursor::IconId;
    use craft::ui::buttons::{Button, ToggleButton};
    use craft::ui::contract::Gap;
    use craft::ui::contract::{Bind, Props as _, Scroll, Show as _, ShowContainer as _};
    use craft::ui::display::{Shade, Text};
    use craft::ui::layout::RowAlign;
    use craft::ui::layout_components::{Grid, Row, Stack};
    use craft::ui::primitives::IconSpec;

    let Some((clip, it)) = selected(app) else {
        crate::inspector::empty(
            ui,
            "swatch_book",
            tl!("No clip selected"),
            tl!("Select a clip in the Timeline to grade its colours."),
            None,
        );
        return;
    };
    let graded = it.effects.iter().position(|e| e.effect == "lumetri");
    crate::inspector::header(app, ui, &it, filmcraft_project::TrackKind::Video, |app, ui| {
        let Some(idx) = graded else { return };
        let on = it.effects[idx].enabled;
        let before = ToggleButton::new(tl!("Color Grading"), Bind::given(on))
            .icon(IconSpec::svg(IconId::new("eye_off")))
            .on_icon(IconSpec::svg(IconId::new("eye")))
            .icon_only()
            .tooltip(if on { tl!("Show the picture before grading") } else { tl!("Show the graded picture") })
            .automation_key("lumetri.enabled")
            .show(ui);
        if before.value().is_some() {
            command(app, "effects.toggleEnabled", json!({"clip": clip.0, "index": idx}));
        }
    });
    let Some(idx) = graded else {
        if crate::inspector::empty(
            ui,
            "swatch_book",
            tl!("Not graded yet"),
            tl!("Balance light and colour, or start from a ready-made look."),
            Some((tl!("Add Color Grading to clip"), "lumetri.add")),
        ) {
            command(app, "effects.apply", json!({"clips": [clip.0], "effect": "lumetri"}));
        }
        return;
    };
    let e = it.effects[idx].clone();
    // HDR mode: the sequence's working space is Rec. 2100 PQ or HLG
    let hdr = app.session.active_sequence().is_some_and(|q| q.settings.color.working.is_hdr());
    let mt = crate::panels::effect_controls::effect_time_now(&it, app.session.playhead());    Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Tight).show(ui, |ui, _| {
        presets(ui, app);
        grade_section(ui, app, &e, ("Basic Correction", "basic_on", "basic"), clip, |ui, app| {
            lut_select(ui, app, &e, "input_lut", tl!("Input LUT"), (true, clip));
            subheading(ui, tl!("Color"));
            param_slider(ui, app, (&e, mt), "temperature", tl!("Temperature"), Some(Ramp::Temp), (clip, idx));
            param_slider(ui, app, (&e, mt), "tint", tl!("Tint"), Some(Ramp::Tint), (clip, idx));
            param_slider(ui, app, (&e, mt), "saturation", tl!("Saturation"), None, (clip, idx));
            subheading(ui, tl!("Light"));
            for (id, label) in [
                ("exposure", tl!("Exposure")),
                ("contrast", tl!("Contrast")),
                ("highlights", tl!("Highlights")),
                ("shadows", tl!("Shadows")),
                ("whites", tl!("Whites")),
                ("blacks", tl!("Blacks")),
            ] {
                param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
            }
            if hdr {
                subheading(ui, tl!("HDR"));
                for (id, label) in [("hdr_white", tl!("HDR White")), ("hdr_specular", tl!("HDR Specular"))] {
                    param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
                }
            }
        });
        grade_section(ui, app, &e, ("Creative", "creative_on", "creative"), clip, |ui, app| {
            let look = match e.param("look").map(|p| &p.value) {
                Some(ParamValue::Choice(c)) => *c as usize,
                _ => 0,
            };
            let opts = filmcraft_project::find_effect("lumetri")
                .and_then(|d| d.param("look"))
                .and_then(|p| if let filmcraft_project::ParamKind::Choice(o) = p.kind { Some(o) } else { None })
                .unwrap_or(&[]);
            choice(ui, app, (clip, idx), "look", tl!("Look"), look, &opts.iter().map(|s| crate::i18n::t(s).to_string()).collect::<Vec<_>>());
            lut_select(ui, app, &e, "look_lut", tl!("Look LUT"), (false, clip));
            if Button::new(tl!("See LUTs on This Clip")).automation_key("lumetri.gallery").show(ui).clicked() {
                app.show_panel(crate::dock::PanelKind::Luts);
            }
            param_slider(ui, app, (&e, mt), "look_intensity", tl!("Intensity"), None, (clip, idx));
            subheading(ui, tl!("Adjustments"));
            for (id, label) in
                [("faded_film", tl!("Faded Film")), ("sharpen", tl!("Sharpen")), ("vibrance", tl!("Vibrance")), ("creative_sat", tl!("Saturation"))]
            {
                param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
            }
        });
        grade_section(ui, app, &e, ("Curves", "curves_on", "curves"), clip, |ui, app| {
            subheading(ui, tl!("RGB Curves"));
            {
                use craft::theme::Srgba;
                use craft::ui::choice::{RadioGroup, Swatch};
                use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
                // The channels are radio dots, as production's: small round wells, the picked one ringed clear of its dot.
                let channels = [
                    (tl!("Luma"), Srgba::rgb(1.0, 1.0, 1.0)),
                    (tl!("Red"), Srgba::rgb(230.0 / 255.0, 70.0 / 255.0, 70.0 / 255.0)),
                    (tl!("Green"), Srgba::rgb(80.0 / 255.0, 200.0 / 255.0, 90.0 / 255.0)),
                    (tl!("Blue"), Srgba::rgb(80.0 / 255.0, 130.0 / 255.0, 250.0 / 255.0)),
                ];
                RadioGroup::new(tl!("Channel"), Bind::bound(&mut app.ui.lumetri.curve_channel)).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        for (n, (name, color)) in channels.into_iter().enumerate() {
                            Swatch::new(name, color).dot().member(n).automation_key(format!("lumetri.curveChannel.{n}")).show(ui);
                        }
                    });
                });
            }
            let (id, label) = [("curve_luma", tl!("Luma")), ("curve_red", tl!("Red")), ("curve_green", tl!("Green")), ("curve_blue", tl!("Blue"))]
                [app.ui.lumetri.curve_channel.min(3)];
            curve_graph(ui, app, &e, (id, label, false), (clip, idx));
            if hdr {
                param_slider(ui, app, (&e, mt), "curves_hdr_range", tl!("HDR Range"), None, (clip, idx));
            }
            subheading(ui, tl!("Hue Saturation Curves"));
            for (id, label) in [
                ("hue_vs_sat", tl!("Hue vs Sat")),
                ("hue_vs_hue", tl!("Hue vs Hue")),
                ("hue_vs_luma", tl!("Hue vs Luma")),
                ("luma_vs_sat", tl!("Luma vs Sat")),
                ("sat_vs_sat", tl!("Sat vs Sat")),
            ] {
                craft::ui::display::Text::new(label).shade(craft::ui::display::Shade::Muted).show(ui);
                curve_graph(ui, app, &e, (id, label, true), (clip, idx));
            }
        });
        grade_section(ui, app, &e, ("Color Wheels & Match", "wheels_on", "wheels"), clip, |ui, app| {
            // Three equal columns, each wheel as wide as its column lets it be: a narrow panel shrinks the wheels.
            Grid::new(THIRDS).gap(Gap::Section).show(ui, |ui, _| {
                for (id, lid, label) in [
                    ("wheel_shadows", "wheel_shadows_l", tl!("Shadows")),
                    ("wheel_midtones", "wheel_midtones_l", tl!("Midtones")),
                    ("wheel_highlights", "wheel_highlights_l", tl!("Highlights")),
                ] {
                    Stack::new().fill_width().show(ui, |ui, _| {
                        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                            Text::new(label).shade(Shade::Muted).show(ui);
                        });
                        balance_wheel(ui, app, (&e, mt), (id, lid, label), (clip, idx));
                    });
                }
            });            match_controls(ui, app, clip);
        });
        grade_section(ui, app, &e, ("HSL Secondary", "hsl_on", "hsl"), clip, |ui, app| {
            subheading(ui, tl!("Key"));
            param_slider(ui, app, (&e, mt), "hsl_hue", tl!("Hue"), Some(Ramp::Hue), (clip, idx));
            for (id, label) in [
                ("hsl_hue_range", tl!("Hue Range")),
                ("hsl_sat_min", tl!("Saturation Min")),
                ("hsl_luma_min", tl!("Luma Min")),
                ("hsl_luma_max", tl!("Luma Max")),
                ("hsl_soft", tl!("Soften")),
            ] {
                param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
            }
            let mask = match e.param("hsl_show_mask").map(|p| &p.value) {
                Some(ParamValue::Choice(c)) => *c as usize,
                _ => 0,
            };
            choice(
                ui,
                app,
                (clip, idx),
                "hsl_show_mask",
                tl!("Show Mask"),
                mask,
                &[tl!("Off").into(), tl!("Color/Gray").into(), tl!("Color/Black").into(), tl!("White/Black").into()],
            );
            subheading(ui, tl!("Refine"));
            for (id, label) in [("hsl_denoise", tl!("Denoise")), ("hsl_blur", tl!("Blur"))] {
                param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
            }
            subheading(ui, tl!("Correction"));
            param_slider(ui, app, (&e, mt), "hsl_temp", tl!("Temperature"), Some(Ramp::Temp), (clip, idx));
            param_slider(ui, app, (&e, mt), "hsl_tint", tl!("Tint"), Some(Ramp::Tint), (clip, idx));
            param_slider(ui, app, (&e, mt), "hsl_sat", tl!("Saturation"), None, (clip, idx));
            param_slider(ui, app, (&e, mt), "hsl_hue_shift", tl!("Hue Shift"), Some(Ramp::Hue), (clip, idx));
        });
        grade_section(ui, app, &e, ("Vignette", "vignette_on", "vignette"), clip, |ui, app| {
            for (id, label) in [
                ("vignette_amount", tl!("Amount")),
                ("vignette_midpoint", tl!("Midpoint")),
                ("vignette_roundness", tl!("Roundness")),
                ("vignette_feather", tl!("Feather")),
            ] {
                param_slider(ui, app, (&e, mt), id, label, None, (clip, idx));
            }
        });
    });
}

fn command(app: &mut FilmcraftApp, name: &str, params: Value) {
    if let Err(err) = app.session.execute(name, params) {
        app.ui.status = err.to_string();
    }
}

/// Whether the section `key` is unfolded; the user's own choice is kept.
fn is_open(app: &FilmcraftApp, key: &str, at_first: bool) -> bool {
    !app.ui.collapsed_fx.iter().any(|k| k == key) && (at_first || app.ui.expanded_fx.iter().any(|k| k == key))
}

fn set_open(app: &mut FilmcraftApp, key: &str, open: bool) {
    let (to, from) = if open { (&mut app.ui.expanded_fx, &mut app.ui.collapsed_fx) } else { (&mut app.ui.collapsed_fx, &mut app.ui.expanded_fx) };
    from.retain(|k| k != key);
    if !to.iter().any(|k| k == key) {
        to.push(key.to_owned());
    }
}

/// The parameters of each section, for Reset.
fn params_of(section: &str) -> &'static [&'static str] {
    match section {
        "basic" => {
            &["input_lut", "temperature", "tint", "saturation", "exposure", "contrast", "highlights", "shadows", "whites", "blacks", "hdr_white", "hdr_specular"]
        }
        "creative" => &["look", "look_lut", "look_intensity", "faded_film", "sharpen", "vibrance", "creative_sat"],
        "curves" => &[
            "curve_luma", "curve_red", "curve_green", "curve_blue", "curves_hdr_range", "hue_vs_sat", "hue_vs_hue", "hue_vs_luma", "luma_vs_sat", "sat_vs_sat",
        ],
        "wheels" => &["wheel_shadows", "wheel_shadows_l", "wheel_midtones", "wheel_midtones_l", "wheel_highlights", "wheel_highlights_l"],
        "hsl" => &[
            "hsl_hue", "hsl_hue_range", "hsl_sat_min", "hsl_luma_min", "hsl_luma_max", "hsl_soft", "hsl_show_mask", "hsl_denoise", "hsl_blur", "hsl_temp",
            "hsl_tint", "hsl_sat", "hsl_hue_shift",
        ],
        _ => &["vignette_amount", "vignette_midpoint", "vignette_roundness", "vignette_feather"],
    }
}

fn changed_params(e: &EffectInstance, section: &str) -> Vec<&'static str> {
    let Some(def) = e.def() else { return Vec::new() };
    let differs = |id: &&'static str| e.param(id).zip(def.param(id)).is_some_and(|(p, d)| p.is_animated() || p.value != d.default);
    params_of(section).iter().copied().filter(differs).collect()
}

fn grade_section(
    ui: &mut egui::Ui,
    app: &mut FilmcraftApp,
    e: &EffectInstance,
    names: (&str, &str, &str),
    clip: ClipId,
    mut body: impl FnMut(&mut egui::Ui, &mut FilmcraftApp),
) {
    use craft::ui::contract::ShowContainer as _;

    let (name, param, engine_name) = names;
    let key = format!("lumetri2:{name}");
    let original = is_open(app, &key, name == "Basic Correction");
    let mut open = original;
    let original_on = e.param(param).and_then(|p| p.value.as_bool()).unwrap_or(param != "hsl_on");
    let mut on = original_on;
    let changed = changed_params(e, engine_name);
    let group = crate::inspector::Group {
        title: crate::i18n::t(name).to_string(),
        key: format!("lumetri.section.{name}"),
        open: &mut open,
        switch: Some((&mut on, format!("lumetri.switch.{name}"))),
        changed: !changed.is_empty(),
        reset: Some(format!("lumetri.reset.{engine_name}")),
    };
    let reset = crate::inspector::group(ui, group, |ui| {
        // The section's rows share one label column, so its sliders and pickers start at one edge.
        craft::ui::form::FieldGroup::new(crate::i18n::t(name).to_string()).labels(craft::ui::contract::LabelScheme::Inspector).show(ui, |ui, _| body(ui, app));
    });
    if open != original {
        set_open(app, &key, open);
    }
    if reset {
        let done = app.session.edit_group("Reset Color Grading Section", |session| {
            let at = |session: &filmcraft_engine::Session| {
                session.active_sequence().and_then(|q| q.find_item(clip)).and_then(|(_, it)| it.effects.iter().position(|e| e.effect == "lumetri"))
            };
            if let Some(idx) = at(session) {
                for param in changed {
                    session.execute("effects.resetParam", json!({"clip": clip.0, "effect": idx, "param": param}))?;
                }
            }
            Ok(())
        });
        if let Err(err) = done {
            app.ui.status = err.to_string();
        }
    }
    if on != original_on {
        command(app, "lumetri.setSection", json!({"clip": clip.0, "section": engine_name}));
    }
}

/// The ready-made looks as cards, one click each.
fn presets(ui: &mut egui::Ui, app: &mut FilmcraftApp) {
    use craft::ui::contract::{Bind, Entry};
    use filmcraft_render::lumetri_presets::FOLDERS;

    let key = "lumetri2:Presets";
    let original = is_open(app, key, false);
    let mut open = original;
    let group = crate::inspector::Group {
        title: tl!("Presets").to_string(),
        key: "lumetri.section.Presets".into(),
        open: &mut open,
        switch: None,
        changed: false,
        reset: None,
    };
    crate::inspector::group(ui, group, |ui| {
        let mut folder = app.ui.lumetri_grid_folder.clone().filter(|f| FOLDERS.contains(&f.as_str())).unwrap_or_else(|| FOLDERS[0].to_string());
        let folders: Vec<_> = FOLDERS.iter().map(|f| Entry::new(f.to_string(), crate::i18n::t(f).to_string())).collect();
        crate::inspector::segmented(ui, craft::ui::choice::Segmented::new(tl!("Presets").to_string(), Bind::bound(&mut folder), &folders));
        app.ui.lumetri_grid_folder = Some(folder);
        super::effects::preset_grid(app, ui);
    });
    if open != original {
        set_open(app, key, open);
    }
}
fn choice(ui: &mut egui::Ui, app: &mut FilmcraftApp, target: (ClipId, usize), id: &str, label: &str, current: usize, labels: &[String]) {
    use craft::ui::contract::{Bind, Entry, Show as _, ShowContainer as _};
    use craft::ui::form::Field;
    use craft::ui::pickers::Select;

    let (clip, idx) = target;
    let entries: Vec<_> = labels.iter().enumerate().map(|(i, label)| Entry::new(i, label.clone())).collect();
    let response =
        Field::new(label.to_string()).show(ui, |ui, _| Select::new(label.to_string(), Bind::given(current), &entries).placeholder(tl!("None")).show(ui));
    if let Some(value) = response.inner.and_then(|output| output.value().copied())
        && let Err(err) = app.session.execute("effects.setParam", json!({"clip": clip.0, "effect": idx, "param": id, "value": value}))
    {
        app.ui.status = err.to_string();
    }
}

/// The LUT choice for one section.
fn lut_select(ui: &mut egui::Ui, app: &mut FilmcraftApp, e: &EffectInstance, param: &str, label: &str, target: (bool, ClipId)) {
    use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
    use craft::ui::form::Field;
    use craft::ui::pickers::Select;

    let (input, clip) = target;
    let current = match e.param(param).map(|p| &p.value) {
        Some(ParamValue::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let entries = lut_entries(app, input);
    let current_label = filmcraft_render::luts::label(Some(&app.session.project), &current);
    let shown = Field::new(label.to_string()).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::given(LutPick::Lut(current.clone())), &entries)
            .placeholder(current_label.clone())
            .automation_key(format!("lumetri.{param}"))
            .show(ui)
    });
    if let Some(pick) = shown.inner.and_then(|response| response.value().cloned()) {
        let command = if input { "lumetri.setInputLut" } else { "lumetri.setLook" };
        match pick {
            LutPick::Lut(reference) => {
                if let Err(err) = app.session.execute(command, json!({"lut": reference, "clip": clip.0})) {
                    app.ui.status = err.to_string();
                }
            }
            LutPick::Browse => {
                let clip = clip.0;
                app.pick_ui(craft::host::PickRequest::open("LUT").filter("LUT", &LUT_EXTENSIONS), move |app, picked| {
                    let Some(path) = picked.first_path() else { return };
                    match app.session.execute(command, json!({"path": path.to_string_lossy(), "clip": clip})) {
                        Ok(applied) => {
                            // a Lightroom preset can have settings that Color Grading lacks: say which
                            let left_out: Vec<&str> = applied["leftOut"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                            if !left_out.is_empty() {
                                let name = applied["name"].as_str().unwrap_or_default();
                                app.ui.status = tlf!("“{name}” applied without: {settings}", name = name, settings = left_out.join(", "));
                            }
                        }
                        Err(err) => app.ui.status = err.to_string(),
                    }
                });
            }
        }
    }
}

/// The files a LUT can come from: LUTs, and Lightroom presets and profiles.
pub(crate) const LUT_EXTENSIONS: [&str; 3] = ["cube", "3dl", "xmp"];

/// A LUT reference or a request to browse for one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LutPick {
    /// A LUT reference (`builtin:<id>`, `lib:<id>`), or "" for None.
    Lut(String),
    /// Browse…: pick a .cube / .3dl file, or a Lightroom .xmp.
    Browse,
}

/// The available LUT references and the file browser action.
pub(crate) fn lut_entries(app: &FilmcraftApp, input: bool) -> Vec<craft::ui::contract::Entry<LutPick>> {
    use craft::ui::contract::Entry;

    let mut entries = vec![Entry::new(LutPick::Lut(String::new()), tl!("None").to_string()).key("lut.none")];
    let builtins: Vec<&filmcraft_render::luts::Builtin> = if input {
        filmcraft_render::luts::input_builtins().collect()
    } else {
        filmcraft_render::luts::builtins().iter().filter(|b| b.id.starts_with("look-")).collect()
    };
    entries.extend(builtins.into_iter().map(|b| {
        let reference = format!("builtin:{}", b.id);
        Entry::new(LutPick::Lut(reference.clone()), b.label.clone()).key(format!("lut.{reference}"))
    }));
    entries.extend(app.session.project.luts.iter().map(|lut| {
        let reference = format!("lib:{}", lut.id);
        Entry::new(LutPick::Lut(reference.clone()), lut.name.clone()).key(format!("lut.{reference}"))
    }));
    entries.push(Entry::separator());
    entries.push(Entry::new(LutPick::Browse, tl!("Browse…").to_string()).key("browse").stepped(false));
    entries
}

fn subheading(ui: &mut egui::Ui, name: &str) {
    use craft::ui::contract::Show as _;
    use craft::ui::display::Text;
    use craft::ui::style::TypeRole;

    // Production's sub-headings within a section ('RGB Curves', 'Color Match') are body text in the text ink, regular
    // weight under the bold section header (row 1814).
    Text::new(name.to_string()).role(TypeRole::Body).show(ui);
}

#[derive(Clone, Copy)]
pub(super) enum Ramp {
    Temp,
    Tint,
    Hue,
}

/// A parameter's soft slider range and its full typed range.
pub(super) fn param_slider(
    ui: &mut egui::Ui,
    app: &mut FilmcraftApp,
    effect: (&EffectInstance, Tick),
    id: &str,
    label: &str,
    grad: Option<Ramp>,
    target: (ClipId, usize),
) -> Rect {
    use craft::imaging::ui::ToneRamp;
    use craft::ui::style::DataColor;
    use craft::ui::value_drag::TrackFace;

    let (e, mt) = effect;
    let (clip, idx) = target;
    let Some(pd) = e.def().and_then(|d| d.param(id)) else { return Rect::NOTHING };
    let filmcraft_project::ParamKind::Float { min, max, soft_min, soft_max, decimals, .. } = pd.kind else { return Rect::NOTHING };
    let default = pd.default.as_f64().unwrap_or(0.0);
    let value = e.param(id).map(|p| p.f64_at(mt)).unwrap_or(default);
    let stops: Vec<DataColor> = match grad {
        Some(Ramp::Temp) => {
            (0..=24).map(|i| DataColor::new(lerp_col(Color32::from_rgb(70, 120, 230), Color32::from_rgb(240, 150, 50), i as f32 / 24.0))).collect()
        }
        Some(Ramp::Tint) => {
            (0..=24).map(|i| DataColor::new(lerp_col(Color32::from_rgb(60, 190, 80), Color32::from_rgb(220, 70, 200), i as f32 / 24.0))).collect()
        }
        Some(Ramp::Hue) => (0..=24)
            .map(|i| {
                let rgb = filmcraft_color::hsl_to_rgb(i as f32 / 24.0, 0.8, 0.5);
                DataColor::new(Color32::from_rgb((rgb[0] * 255.0) as u8, (rgb[1] * 255.0) as u8, (rgb[2] * 255.0) as u8))
            })
            .collect(),
        None => Vec::new(),
    };
    let mut row = crate::inspector::Slide {
        typed: (min, max),
        decimals: decimals as usize,
        shown: 1,
        ..crate::inspector::Slide::new(label, format!("lumetri.param.{id}"), value, default, (soft_min, soft_max))
    };
    if !stops.is_empty() {
        row.face = Some(TrackFace::new(ToneRamp::new(&stops)));
    }
    let (events, place) = row.show(ui);
    let factor = 10f64.powi(decimals as i32);
    for event in &events {
        let value = (event.value().copied().unwrap_or(value) * factor).round() / factor;
        let key = format!("param:{}:{idx}:{id}", clip.0);
        if let Err(err) = crate::value_edit::run(app, event, "effects.setParam", json!({"clip": clip.0, "effect": idx, "param": id, "value": value}), &key) {
            app.ui.status = err;
        }
    }
    place
}
fn lerp_col(a: Color32, b: Color32, f: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Edits the engine's normalised points in the graph's whole-level coordinates.
fn curve_graph(ui: &mut egui::Ui, app: &mut FilmcraftApp, e: &EffectInstance, curve: (&str, &str, bool), target: (ClipId, usize)) {
    use craft::imaging::ui::curve::{Curve, CurveChannel, CurveDomain, CurveGraph, CurvePlot, CurveSampler};
    use craft::imaging::ui::histogram::ChannelColor;
    use craft::ui::contract::{Bind, Props as _, Show as _};
    use craft::ui::style::DataChannel;

    const LEVELS: f32 = 1000.0;
    let (id, label, hue_family) = curve;
    let (clip, idx) = target;
    let mut points = e.param(id).and_then(|p| p.value.as_curve()).unwrap_or_default().to_vec();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // The graph works in whole levels; each stored point keeps its own coordinates while the graph leaves it alone.
    let shown: Vec<([f32; 2], [f32; 2])> = points.into_iter().map(|p| ([(p[0] * LEVELS).round(), (p[1] * LEVELS).round()], p)).collect();
    let curve = Curve::smooth(shown.iter().map(|(level, _)| *level).collect());
    let domain = if id.starts_with("hue_vs_") {
        CurveDomain::Hue
    } else if hue_family {
        CurveDomain::Free
    } else {
        CurveDomain::Tone
    };
    let color = ChannelColor::Channel(match id {
        "curve_red" => DataChannel::Red,
        "curve_green" => DataChannel::Green,
        "curve_blue" => DataChannel::Blue,
        _ => DataChannel::Luma,
    });
    let channels = [CurveChannel::new(label.to_string(), color)];
    let mut graph = CurveGraph::new(label.to_string(), Bind::given(curve.clone()))
        .channels(&channels)
        .levels(1000)
        .domain(domain)
        .plot(CurvePlot::Bare)
        .fill_width()
        .automation_key(format!("lumetri.curve.{id}"));
    if hue_family {
        let periodic = domain == CurveDomain::Hue;
        graph = graph.sampler(CurveSampler::new(move |points| {
            let points: Vec<_> = points.iter().map(|p| [p[0] / LEVELS, p[1] / LEVELS]).collect();
            let values = if periodic { filmcraft_render::effects::hue_lut(&points, 1001) } else { filmcraft_render::effects::vs_sat_lut(&points, 1001) };
            values.unwrap_or_else(|| vec![0.5; 1001]).into_iter().map(|v| v * LEVELS).collect()
        }));
    }
    // As wide as the panel, and as tall up to its size role's cap (`size.plot.grown`).
    let since = crate::retouch::Since::now(ui);
    let output = graph.show(ui);
    curve_face(ui, since, output.edit.response.rect);
    for event in &output.edit.events {
        let value = event.value().unwrap_or(&curve);
        let points: Vec<_> = value
            .points()
            .unwrap_or_default()
            .iter()
            .map(|p| shown.iter().find(|(level, _)| level == p).map_or([p[0] / LEVELS, p[1] / LEVELS], |(_, stored)| *stored))
            .collect();
        let key = format!("param:{}:{idx}:{id}", clip.0);
        if let Err(err) = crate::value_edit::run(app, event, "effects.setParam", json!({"clip": clip.0, "effect": idx, "param": id, "value": points}), &key) {
            app.ui.status = err;
        }
    }
}

/// The last touch on a curve's plot in `place`: round corners, and a light under the curve in its own colour.
fn curve_face(ui: &egui::Ui, since: crate::retouch::Since, place: Rect) {
    use egui::epaint::{ColorMode, PathShape};
    use egui::{Mesh, Shape};

    let mut plot: Option<Rect> = None;
    since.each(ui.ctx(), |_, shape| match shape {
        Shape::Rect(back) if plot.is_none() && back.fill.a() > 0 && back.rect.width() > place.width() * 0.7 => {
            back.corner_radius = egui::CornerRadius::same(8);
            plot = Some(back.rect);
        }
        Shape::Path(PathShape { points, closed: false, stroke, .. }) if points.len() > 40 => {
            let (Some(plot), ColorMode::Solid(ink)) = (plot, &stroke.color) else { return };
            let mut light = Mesh::default();
            for (at, p) in points.iter().enumerate() {
                let k = at as u32 * 2;
                light.colored_vertex(*p, ink.gamma_multiply(0.13));
                light.colored_vertex(egui::pos2(p.x, plot.bottom()), ink.gamma_multiply(0.02));
                if at > 0 {
                    light.add_triangle(k - 2, k - 1, k);
                    light.add_triangle(k - 1, k, k + 1);
                }
            }
            *shape = Shape::Vec(vec![Shape::mesh(light), shape.clone()]);
        }
        _ => {}
    });
}

/// Balance offset and lightness for one tonal range.
fn balance_wheel(ui: &mut egui::Ui, app: &mut FilmcraftApp, effect: (&EffectInstance, Tick), ids: (&str, &str, &str), target: (ClipId, usize)) {
    use craft::color_ui::ui::BalanceWheel;
    use craft::ui::contract::{Bind, Props as _, Show as _};

    let (e, mt) = effect;
    let (id, lid, label) = ids;
    let (clip, idx) = target;
    let offset = e.param(id).map(|p| p.vec2_at(mt)).unwrap_or_default();
    let offset = [offset.x, offset.y];
    let lightness = e.param(lid).map(|p| p.f64_at(mt)).unwrap_or(0.0);
    let since = crate::retouch::Since::now(ui);
    let output = BalanceWheel::new(label.to_string(), Bind::given(offset).reset([0.0, 0.0])).automation_key(format!("lumetri.wheel.{id}")).show(ui);
    let held = output.offset.events.iter().any(|e| e.value().is_some()) || (output.offset.response.is_pointer_button_down_on() && output.offset.response.dragged());
    wheel_face(ui, since, output.offset.response.rect, output.offset.events.iter().rev().find_map(|e| e.value().copied()).unwrap_or(offset), held);
    for event in &output.offset.events {
        let value = event.value().copied().unwrap_or(offset);
        let key = format!("param:{}:{idx}:{id}", clip.0);
        if let Err(err) = crate::value_edit::run(app, event, "effects.setParam", json!({"clip": clip.0, "effect": idx, "param": id, "value": value}), &key) {
            app.ui.status = err;
        }
    }
    let row = crate::inspector::Slide { decimals: 1, ..crate::inspector::Slide::new("", format!("lumetri.param.{lid}"), lightness, 0.0, (-100.0, 100.0)) };
    let (events, _) = row.named(tl!("Lightness")).show(ui);
    for event in &events {
        let value = event.value().copied().unwrap_or(lightness);
        let key = format!("param:{}:{idx}:{lid}", clip.0);
        if let Err(err) = crate::value_edit::run(app, event, "effects.setParam", json!({"clip": clip.0, "effect": idx, "param": lid, "value": value}), &key) {
            app.ui.status = err;
        }
    }
}

/// Paints the wheel anew in the place `rect` the library gave it: a soft disc of colour in a thin ring, a fine line from
/// the middle to the point, and the point in the colour it gives. While it is held the middle says how far and where.
fn wheel_face(ui: &egui::Ui, since: crate::retouch::Since, rect: Rect, value: [f64; 2], held: bool) {
    use crate::kit::{Brush, Weight, ink};
    use craft::behavior::MotionKind;
    use craft::theme::TypeRole;
    use egui::{Align2, Mesh, Shape, Stroke, Vec2, vec2};

    const STEPS: u32 = 72;
    since.each(ui.ctx(), |_, shape| *shape = Shape::Noop);
    let brush = Brush::new(ui);
    let c = brush.tokens().color.clone();
    let space = &brush.tokens().space.gap;
    let size = &brush.tokens().size;
    // the circle the library reads the point on
    let outer = (rect.width().min(rect.height()) / 2.0 - space.tight).max(1.0);
    let inner = outer - (outer * 0.09).max(size.icon.sm).min(size.control.md).min(outer * 0.5);
    let centre = rect.center();
    let hue = |k: u32, light: f32| {
        let [r, g, b] = filmcraft_color::hsl_to_rgb(k as f32 / STEPS as f32, 0.85, light);
        Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
    };
    let out = |k: u32| {
        let a = k as f32 / STEPS as f32 * std::f32::consts::TAU;
        Vec2::new(a.cos(), -a.sin())
    };
    let lit = crate::inspector::over(ui, rect) || held;
    let there = crate::kit::glide(ui, egui::Id::unique(("wheel", rect.left() as i32)), if lit { 1.0_f32 } else { 0.0 }, 140.0, MotionKind::Fade);
    brush.painter.circle_filled(centre, inner + 1.0, ink(c.surface.sunken));
    // colour gathers towards the edge, the middle stays neutral
    let mut disc = Mesh::default();
    disc.colored_vertex(centre, Color32::TRANSPARENT);
    for ring in 1..=4_u32 {
        let t = ring as f32 / 4.0;
        for k in 0..STEPS {
            disc.colored_vertex(centre + out(k) * inner * t, hue(k, 0.5).gamma_multiply(t.powf(1.6) * (0.34 + 0.16 * there)));
        }
    }
    for k in 0..STEPS {
        let next = (k + 1) % STEPS;
        disc.add_triangle(0, 1 + k, 1 + next);
        for ring in 0..3 {
            let (a, b) = (1 + ring * STEPS, 1 + (ring + 1) * STEPS);
            disc.add_triangle(a + k, b + k, b + next);
            disc.add_triangle(a + k, b + next, a + next);
        }
    }
    brush.painter.add(disc);
    // the ring, its edges softened over a pixel
    let (from, to) = (outer - 5.0, outer);
    let mut ring = Mesh::default();
    for k in 0..=STEPS {
        let color = hue(k % STEPS, 0.56);
        for (r, ink) in [(from - 0.5, Color32::TRANSPARENT), (from + 0.5, color), (to - 0.5, color), (to + 0.5, Color32::TRANSPARENT)] {
            ring.colored_vertex(centre + out(k) * r, ink);
        }
    }
    for k in 0..STEPS * 4 {
        if k % 4 != 3 {
            ring.add_triangle(k, k + 1, k + 5);
            ring.add_triangle(k, k + 5, k + 4);
        }
    }
    brush.painter.add(ring);
    let faint = ink(c.text.normal).gamma_multiply(0.14);
    for axis in [vec2(inner - 6.0, 0.0), vec2(0.0, inner - 6.0)] {
        brush.painter.line_segment([centre - axis, centre + axis], Stroke::new(1.0, faint));
    }
    let [x, y] = value;
    let far = x.hypot(y).min(1.0) as f32;
    let at = centre + vec2(x as f32, -(y as f32)) * inner;
    if far > 0.004 {
        brush.painter.line_segment([centre, at], Stroke::new(1.25, ink(c.text.normal).gamma_multiply(0.55)));
    }
    let angle = (y.atan2(x).to_degrees() + 360.0) % 360.0;
    let own = hue((angle / 360.0 * f64::from(STEPS)) as u32 % STEPS, 0.55);
    let point = 6.0 + there;
    brush.painter.circle_filled(at, point + 1.0, Color32::from_black_alpha(70));
    brush.painter.circle(at, point, if far > 0.004 { own } else { ink(c.surface.control) }, Stroke::new(1.75, Color32::WHITE));
    if held {
        let text = format!("{:.0} · {angle:.0}°", far * 100.0);
        let y = if at.y > centre.y { centre.y - inner * 0.45 } else { centre.y + inner * 0.45 };
        let font = brush.font(TypeRole::Mono, Weight::Regular);
        let wide = brush.width(&text, font.clone());
        let plate = Rect::from_center_size(egui::pos2(centre.x, y), vec2(wide + 16.0, 22.0));
        brush.fill(plate, 11.0, ink(c.surface.raised).gamma_multiply(0.92));
        brush.text(plate.center(), Align2::CENTER_CENTER, &text, font, c.text.normal, f32::INFINITY);
    }
}
/// Comparison and matching controls.
fn match_controls(ui: &mut egui::Ui, app: &mut FilmcraftApp, clip: ClipId) {
    use craft::timeline::timecode::TimeFormat;
    use craft::timeline::ui::TimecodeField;
    use craft::ui::buttons::{Button, ToggleButton};
    use craft::ui::choice::Checkbox;
    use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
    use craft::ui::form::Field;

    subheading(ui, tl!("Color Match"));
    let comparing = app.ui.program.display_mode() == Some(crate::state::DisplayMode::Comparison);
    // While comparing, the field shows and edits the Program monitor's comparison reference.
    let shown = app.ui.program.compare_ref.filter(|_| comparing).map(Tick).unwrap_or(app.ui.lumetri.match_reference);
    let mut reference = shown;
    let format = app.session.active_sequence().map(|q| TimeFormat::timecode(q.settings.frame_rate).drop_frame(q.settings.drop_frame)).unwrap_or_default();
    Field::new(tl!("Reference"))
        // A boxed field as wide as its timecode, as production's, not the row's width.
        .show(ui, |ui, _| {
            TimecodeField::new(tl!("Reference"), Bind::bound(&mut reference), format)
                .sizing(craft::ui::contract::Sizing::Content)
                .automation_key("lumetri.match.reference")
                .show(ui)
        });
    if !comparing {
        app.ui.lumetri.match_reference = reference;
    } else if reference != shown
        && let Some(Err(err)) = crate::panels::monitor_view::route(app, ui.ctx(), "compare.setReference", &json!({"time": reference.0}))
    {
        app.ui.status = err;
    }
    Checkbox::new(Bind::bound(&mut app.ui.lumetri.face_detection))
        .label(tl!("Face Detection (protect skin tones)"))
        .automation_key("lumetri.match.faceDetection")
        .show(ui);
    let (mut apply, mut compare) = (false, false);
    craft::ui::layout_components::Row::new().show(ui, |ui, _| {
        apply = Button::new(tl!("Apply Match")).automation_key("lumetri.match.apply").show(ui).clicked();
        compare = ToggleButton::new(tl!("Comparison View"), Bind::given(comparing)).automation_key("lumetri.match.comparisonView").show(ui).value().is_some();
    });
    if compare {
        // Comparison View on / off (a Program monitor display mode)
        let display = if comparing { "composite" } else { "comparison" };
        if let Some(Err(err)) = crate::panels::monitor_view::route(app, ui.ctx(), &format!("view.display.{display}"), &json!({"monitor": "program"})) {
            app.ui.status = err;
        }
    }
    if apply {
        let params = json!({"referenceTime": reference.0, "faceDetection": app.ui.lumetri.face_detection, "clip": clip.0});
        if let Err(err) = app.session.execute("lumetri.applyMatch", params) {
            app.ui.status = err.to_string();
        }
    }
}
