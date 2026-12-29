//! The selected clip's compact Properties inspector.

use craft::behavior::{EditEvent, IconId};
use craft::timeline::ui::KeyframeNavigator;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, InspectorLabelColumn, LabelScheme, Pad, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, clicked};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::with_env;
use craft::ui::sections::Panel;
use craft::ui::text::NumberField;
use filmcraft_project::{ClipId, ParamValue, TrackItem, TrackKind};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use super::{effect_time_now, selected_clips, timeline_time_of};
use crate::FilmcraftApp;
use crate::inspector::{self, Group, Slide};

fn command(app: &mut FilmcraftApp, name: &str, params: serde_json::Value) -> bool {
    match app.session.execute(name, params) {
        Ok(_) => true,
        Err(error) => {
            app.ui.status = error.to_string();
            false
        }
    }
}

fn properties_nav(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, it: &TrackItem, mt: Tick, prop: Prop<'_>) {
    let since = crate::retouch::Since::now(ui);
    let Prop { effect, param, label, .. } = prop;
    let p = it.effect(effect).and_then(|e| e.param(param));
    let previous = p.and_then(|p| p.prev_keyframe(mt));
    let next = p.and_then(|p| p.next_keyframe(mt));
    let at_key = p.is_some_and(|p| p.keyframes.iter().any(|k| k.time == mt));
    let out = KeyframeNavigator::new(label.to_owned(), previous.is_some(), next.is_some(), at_key)
        .automation_key(format!("properties.{effect}.{param}"))
        .animated(p.is_some_and(|p| p.is_animated()))
        .show(ui);
    if let Some(place) = out.response.as_ref().map(|r| r.rect) {
        // a value that does not move shows its diamond only under the pointer
        let line = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), place.y_range().expand(3.0));
        inspector::reveal(ui, since, egui::Id::unique(("nav", effect, param)), place, line, p.is_some_and(|p| p.is_animated()));
    }
    if out.previous
        && let Some(key) = previous
    {
        command(app, "playhead.set", json!({"time": timeline_time_of(it, key).0}));
    }
    if out.next
        && let Some(key) = next
    {
        command(app, "playhead.set", json!({"time": timeline_time_of(it, key).0}));
    }
    if out.toggle {
        if it.effect(effect).is_none() && !command(app, "effects.apply", json!({"clips": [clip.0], "effect": effect})) {
            return;
        }
        command(app, "effects.addKeyframe", json!({"clip": clip.0, "effect": effect, "param": param}));
    }
}

/// One number of the inspector: parameter `param` of effect `effect`, shown as `label` with its field's range, scrub
/// step, decimals and unit.
#[derive(Clone, Copy)]
struct Prop<'a> {
    effect: &'a str,
    param: &'a str,
    label: &'a str,
    range: (f64, f64),
    step: f64,
    decimals: usize,
    unit: &'a str,
}

/// The field of `prop` showing `value`; `other` is the index and value of the other half of a two-number value.
fn number(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, it: &TrackItem, prop: Prop<'_>, value: f64, other: Option<(usize, f64)>) {
    let Prop { effect, param, label, range, step, decimals, unit } = prop;
    let mut shown = Some(value);
    let key = match other {
        Some((0, _)) => format!("properties.{effect}.{param}.value.x"),
        Some(_) => format!("properties.{effect}.{param}.value.y"),
        None => format!("properties.{effect}.{param}.value"),
    };
    let out = NumberField::new(label.to_string(), Bind::bound(&mut shown))
        .automation_key(key)
        .range(range.0..=range.1)
        .scrub_step(step)
        .fixed_decimals(decimals)
        .unit(unit.to_string())
        .show(ui);
    let mut applied = it.effect(effect).is_some();
    for event in &out.edit.events {
        let v = event.value().copied().flatten().unwrap_or(value);
        let value = match other {
            Some((0, y)) => json!([v, y]),
            Some((_, x)) => json!([x, v]),
            None => json!(v),
        };
        let params = json!({"clip": clip.0, "effect": effect, "param": param, "value": value});
        let merge = format!("param:{}:{effect}:{param}", clip.0);
        if !applied && matches!(event, EditEvent::Begin { .. } | EditEvent::Set { .. }) {
            applied = apply_with(app, event, clip, effect, params, &merge);
            if !applied {
                return;
            }
            continue;
        }
        if let Err(error) = crate::value_edit::run(app, event, "effects.setParam", params, &merge) {
            app.ui.status = error;
        }
    }
}

/// [`number`] with a slider before it, for a value that has an end on both sides; the slider spans `range`.
fn slider(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, it: &TrackItem, prop: Prop<'_>, value: f64, spans: (f64, f64)) {
    let Prop { effect, param, label, range, step, decimals, unit } = prop;
    let rest = filmcraft_project::find_effect(effect).and_then(|d| d.param(param)).and_then(|p| p.default.as_f64()).unwrap_or(0.0);
    let key = format!("properties.{effect}.{param}");
    let round = move |v: f64| (v / step).round() * step;
    let slide = Slide { typed: range, decimals: decimals.max(1), shown: decimals, unit: unit.trim(), ..Slide::new(label, format!("{key}.slider"), value, rest, spans) };
    let events = slide.pair(ui, format!("{key}.value"));
    let mut applied = it.effect(effect).is_some();
    for (event, dragged) in &events {
        let v = event.value().copied().unwrap_or(value);
        let v = if *dragged { round(v) } else { v };
        let params = json!({"clip": clip.0, "effect": effect, "param": param, "value": v});
        let merge = format!("param:{}:{effect}:{param}", clip.0);
        if !applied && matches!(event, EditEvent::Begin { .. } | EditEvent::Set { .. }) {
            applied = apply_with(app, &event.clone().map(Some), clip, effect, params, &merge);
            if !applied {
                return;
            }
            continue;
        }
        if let Err(error) = crate::value_edit::run(app, event, "effects.setParam", params, &merge) {
            app.ui.status = error;
        }
    }
}

/// Applies `effect` to the clip together with the first value of an edit (`event`, a Begin or a Set): one undo step
/// that a cancelled gesture takes back whole, so a cancelled first scrub leaves no new effect. A scrub's later values
/// fold into that step.
fn apply_with(app: &mut FilmcraftApp, event: &EditEvent<Option<f64>>, clip: ClipId, effect: &str, params: Value, merge: &str) -> bool {
    // The gesture's undo mark, taken before the effect is applied.
    crate::value_edit::track(app, event);
    let Value::Object(mut params) = params else { return false };
    let scrub = matches!(event, EditEvent::Begin { .. });
    if scrub {
        params.insert("merge".into(), Value::from(merge));
        params.insert("begin".into(), Value::from(true));
    }
    // `setParam`'s own label, so the scrub's next values fold into this step
    let result = app.session.edit_group("Change Effect Parameter", |session| {
        session.execute("effects.apply", json!({"clips": [clip.0], "effect": effect}))?;
        session.execute("effects.setParam", Value::Object(params))?;
        Ok(session.history.merge_key.clone())
    });
    match result {
        Ok(key) => {
            // the group ends a merge run; the scrub continues the one its first value began
            if scrub {
                app.session.history.merge_key = key;
            }
            true
        }
        Err(error) => {
            app.ui.status = error.to_string();
            false
        }
    }
}

/// What the slider of `prop` spans: the part of its range that is used.
fn spans(prop: Prop<'_>) -> (f64, f64) {
    match prop.param {
        "scale" => (0.0, 300.0),
        "rotation" => (-180.0, 180.0),
        "level" => (-60.0, 15.0),
        _ => prop.range,
    }
}

/// The labelled row of `prop` at media time `mt`, with its keyframe navigator when `nav`.
fn row(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, it: &TrackItem, mt: Tick, prop: Prop<'_>, nav: bool) {
    let Prop { effect, param, label, .. } = prop;
    let value = it.effect(effect).and_then(|e| e.param(param)).map(|p| p.value_at(mt)).unwrap_or(ParamValue::Float(0.0));
    // The body and the trailing navigator run one after the other, each borrowing the app in turn.
    let app = std::cell::RefCell::new(app);
    let mut field = Field::new(label.to_string());
    if nav {
        // The keyframe navigator at the row's end, so the navigators of a section stand in one column.
        field = field.trailing(|ui, _| properties_nav(&mut app.borrow_mut(), ui, clip, it, mt, prop));
    }
    field.show(ui, |ui, _| {
        let mut guard = app.borrow_mut();
        let app: &mut FilmcraftApp = &mut guard;
        match &value {
            ParamValue::Float(v) => slider(app, ui, clip, it, prop, *v, spans(prop)),
            ParamValue::Vec2(v) => {
                Row::new().fill_width().align(craft::ui::layout::RowAlign::End).show(ui, |ui, _| {
                    let (x, y) = (format!("{label} X"), format!("{label} Y"));
                    number(app, ui, clip, it, Prop { label: &x, decimals: 0, unit: " X", ..prop }, v.x, Some((0, v.y)));
                    number(app, ui, clip, it, Prop { label: &y, decimals: 0, unit: " Y", ..prop }, v.y, Some((1, v.x)));
                });
            }
            _ => {}
        }
    });
}

fn section(
    app: &mut FilmcraftApp,
    ui: &mut egui::Ui,
    name: &str,
    clip: ClipId,
    it: &TrackItem,
    reset_effect: &str,
    mut body: impl FnMut(&mut FilmcraftApp, &mut egui::Ui),
) {
    let key = format!("props:{name}");
    let mut open = !app.ui.collapsed_fx.contains(&key);
    let index = it.effects.iter().position(|e| e.effect == reset_effect);
    let changed = index.is_some_and(|at| {
        let e = &it.effects[at];
        e.def().is_some_and(|def| def.params.iter().any(|d| e.param(d.id).is_some_and(|p| p.is_animated() || p.value != d.default)))
    });
    let group = Group {
        title: crate::i18n::t(name).to_owned(),
        key: format!("properties.section.{name}"),
        open: &mut open,
        switch: None,
        changed,
        reset: Some(format!("properties.reset.{reset_effect}")),
    };
    let reset = inspector::group(ui, group, |ui| body(app, ui));
    if open {
        app.ui.collapsed_fx.retain(|k| k != &key);
    } else if !app.ui.collapsed_fx.contains(&key) {
        app.ui.collapsed_fx.push(key);
    }
    if reset && let Some(index) = index {
        command(app, "effects.reset", json!({"clip": clip.0, "index": index}));
    }
}
/// Steady and Remove Background, one press each, and what there is to say about them.
fn picture_tools(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, it: &TrackItem) {
    use craft::ui::choice::Segmented;
    use craft::ui::contract::Entry;
    use craft::ui::pickers::Select;
    use filmcraft_project::picture::{background_of, steady_of};

    if !filmcraft_engine::picture::takes(&app.session.project, it) {
        return;
    }
    let key = "props:Steady";
    let mut open = !app.ui.collapsed_fx.iter().any(|k| k == key);
    let (steady, background) = (steady_of(it).map_or(0, |s| s.0 as usize + 1), background_of(it).map_or(0, |b| b.1 as usize + 1));
    let group = Group {
        title: tl!("Steady and Background").to_owned(),
        key: "properties.section.Steady".into(),
        open: &mut open,
        switch: None,
        changed: steady + background > 0,
        reset: Some("properties.reset.steady".into()),
    };
    let mut asked: Vec<(&str, Value)> = Vec::new();
    let reset = inspector::group(ui, group, |ui| {
        let steadies = [("off", tl!("Off")), ("light", tl!("Light")), ("normal", tl!("Normal")), ("strong", tl!("Strong")), ("locked", tl!("Locked"))];
        let shows = [("off", tl!("Keep")), ("transparent", tl!("Remove")), ("blur", tl!("Blur")), ("color", tl!("Color"))];
        for (label, key, param, names, now) in
            [(tl!("Steady"), "picture.steady", "amount", &steadies[..], steady), (tl!("Background"), "picture.background", "show", &shows[..], background)]
        {
            let entries: Vec<_> = names.iter().enumerate().map(|(i, (id, name))| Entry::new(i, (*name).to_owned()).key(*id)).collect();
            Field::new(label.to_owned()).show(ui, |ui, _| {
                // both the same kind of control: as strips where both fit
                let widest = [&steadies[..], &shows[..]].map(|names| inspector::strip_width(ui, names.iter().map(|(_, name)| *name)));
                if widest[0].max(widest[1]) > ui.available_width() {
                    let list = Select::new(label.to_owned(), Bind::given(now), &entries).sizing(Sizing::FillWidth).automation_key(format!("properties.{key}"));
                    if let Some(at) = list.show(ui).value().filter(|at| **at != now) {
                        asked.push((key, json!({"clip": clip.0, (param): names[*at].0})));
                    }
                    return;
                }
                let strip = Segmented::new(label.to_owned(), Bind::given(now), &entries).automation_key(format!("properties.{key}"));
                if let Some(at) = inspector::segmented(ui, strip).value().filter(|at| **at != now) {
                    asked.push((key, json!({"clip": clip.0, (param): names[*at].0})));
                }
            });
        }
        crate::panels::picture::notices(app, ui, it);
    });
    if reset {
        asked = vec![("picture.steady", json!({"clip": clip.0, "amount": "off"})), ("picture.background", json!({"clip": clip.0, "show": "off"}))];
    }
    app.ui.collapsed_fx.retain(|k| k != key);
    if !open {
        app.ui.collapsed_fx.push(key.to_owned());
    }
    for (name, params) in asked {
        command(app, name, params);
    }
}

/// The least width of the Properties label column, so the sliders start at one place whatever sections are open.
const LABEL_COLUMN: f32 = 96.0;

/// Shows the selected clip's Properties inspector.
pub fn properties_panel(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: egui::Rect) {
    let clips = selected_clips(app);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("props-clip"));
    let Some((clip, it, kind)) = clips.first().cloned() else {
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        inspector::empty(&mut child, "adjustments", tl!("No clip selected"), tl!("Select a clip to see its properties"), None);
        return;
    };
    let ph = app.session.playhead();
    let mt = effect_time_now(&it, ph);
    // An inspector leaves its inset to its host: the docked Properties pads it by the panel padding, as production
    // kept its header and rows in from the panel's edges.
    Stack::new().pad(Pad::Regular).sizing(Sizing::Fill).show(&mut child, |ui, _| {
        inspector::header(app, ui, &it, kind, |app, ui| {
            let speed = Button::new(tlf!("{n}%", n = format!("{:.0}", it.speed * 100.0))).icon(IconSpec::svg(IconId::new("gauge")));
            if clicked(&speed.tooltip(tl!("Change the clip's speed")).automation_key("properties.speed").show(ui))
                && let Err(error) = crate::menus::invoke(app, ui.ctx(), "clip.speedDuration", json!({}))
            {
                app.ui.status = error;
            }
        });
        Panel::new(tl!("Properties")).labels(LabelScheme::Inspector).pad(Pad::None).id_salt(clip.0).show(ui, |ui, _| {
            Stack::new().scroll(Scroll::vertical()).show(ui, |ui, _| {
                // One label column for every section, so the values line up down the inspector; it keeps production's
                // width whatever sections are open, so a shut Transform leaves the values where they were.
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(InspectorLabelColumn::at_least(LABEL_COLUMN));
                    },
                    |ui| {
                        FieldGroup::new(tl!("Properties")).labels(LabelScheme::Inspector).gap(craft::ui::contract::Gap::Stack).show(ui, |ui, _| {
                            if kind == TrackKind::Video {
                                section(app, ui, "Transform", clip, &it, "motion", |app, ui| {
                                    for (label, param, unit, step, range, decimals) in [
                                        (tl!("Position"), "position", "", 1.0, (-100_000.0, 100_000.0), 0),
                                        (tl!("Anchor point"), "anchor", "", 1.0, (-100_000.0, 100_000.0), 0),
                                        (tl!("Scale"), "scale", " %", 0.5, (0.0, 10000.0), 0),
                                        (tl!("Rotation"), "rotation", " °", 0.5, (-36000.0, 36000.0), 1),
                                    ] {
                                        row(app, ui, clip, &it, mt, Prop { effect: "motion", param, label, range, step, decimals, unit }, true);
                                    }
                                    let opacity = Prop {
                                        effect: "opacity",
                                        param: "opacity",
                                        label: tl!("Opacity"),
                                        range: (0.0, 100.0),
                                        step: 0.5,
                                        decimals: 0,
                                        unit: " %",
                                    };
                                    row(app, ui, clip, &it, mt, opacity, true);
                                });
                                picture_tools(app, ui, clip, &it);
                                section(app, ui, "Crop", clip, &it, "crop", |app, ui| {
                                    for (label, param) in [(tl!("Left"), "left"), (tl!("Top"), "top"), (tl!("Right"), "right"), (tl!("Bottom"), "bottom")] {
                                        row(
                                            app,
                                            ui,
                                            clip,
                                            &it,
                                            mt,
                                            Prop { effect: "crop", param, label, range: (0.0, 100.0), step: 0.2, decimals: 1, unit: " %" },
                                            true,
                                        );
                                    }
                                });
                            }
                            if let Some((ac, audio, _)) = clips.iter().find(|c| c.2 == TrackKind::Audio) {
                                let amt = effect_time_now(audio, ph);
                                section(app, ui, "Audio", *ac, audio, "volume", |app, ui| {
                                    let level = Prop {
                                        effect: "volume",
                                        param: "level",
                                        label: crate::i18n::tr_ctx("audio.volume", "Level"),
                                        range: (-96.0, 15.0),
                                        step: 0.1,
                                        decimals: 1,
                                        unit: " dB",
                                    };
                                    row(app, ui, *ac, audio, amt, level, true);
                                    let pan = Prop {
                                        effect: "panner",
                                        param: "balance",
                                        label: tl!("Pan"),
                                        range: (-100.0, 100.0),
                                        step: 0.5,
                                        decimals: 0,
                                        unit: "",
                                    };
                                    row(app, ui, *ac, audio, amt, pan, false);
                                });
                            }
                        });
                    },
                );
            });
        });
    });
}
