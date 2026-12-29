//! The 360 panel: where the selected 360° clip looks, its keyframes, what keeps it steady, who it
//! follows and how its lenses are joined.
//!
//! Everything runs `sphere.*` commands (`filmcraft_engine::sphere`); a drag of a slider is one undo step.
//! The look buttons show the clip itself, drawn from its light copy on a thread of the panel's own while
//! nothing plays. Automation ids: `sphere.look.<id>`, `sphere.<pan|tilt|roll|zoom|curve>`,
//! `sphere.key.<add|previous|next|delete|easing|every>`, `sphere.steady`, `sphere.strength`,
//! `sphere.follow`, `sphere.follow.cancel`, `sphere.follow.lost`, `sphere.seam.<softness|distance|measure>`,
//! `sphere.is360`.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use craft::behavior::{EditEvent, IconId, keyed};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::{Segmented, Switch};
use craft::ui::contract::{
    ActivateOn, Bind, CollectionEvent, Entry, LabelScheme, Pad, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft::ui::display::{Progress, Shade, Text};
use craft::ui::form::{Field, FieldDecimals, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::ThumbAspect;
use craft::ui::pickers::Select;
use craft::ui::sections::Panel;
use craft::ui::text::FieldLook;
use craft::ui::tile_grid::{CardText, ColumnRule, GridZoom, Tile, TileGrid};
use egui::{Rect, pos2};
use filmcraft_engine::sphere as engine;
use filmcraft_project::{ClipId, TrackItem, sphere};
use filmcraft_render::look_preview::{LookBase, before_look};
use filmcraft_sphere::{Look, View, view::MIN_FOV};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::dock::{LayoutExt as _, PanelKind};
use crate::panels::graphics::{property_section, section_rows};
use crate::scope_worker::{Done, ScopeWorker};

const LOOKS: [(&str, Look); 5] =
    [("flat", Look::Flat), ("wide", Look::Wide), ("ultraWide", Look::UltraWide), ("tinyPlanet", Look::TinyPlanet), ("crystalBall", Look::CrystalBall)];
/// The longer side of the look buttons' pictures.
const SIDE: usize = 200;
/// How long the playhead and the view rest before the pictures follow them.
const SETTLE: f64 = 0.35;
/// How long the playhead rests before the recording itself is shown instead of its light copy.
const SHARPEN: f64 = 0.3;
/// The widest field of view the zoom slider goes to.
const WIDEST: f64 = 340.0;

/// The panel's state between frames.
#[derive(Default)]
pub struct SpherePanel {
    worker: Option<ScopeWorker>,
    pictures: Vec<egui::TextureHandle>,
    /// The key of `pictures`, and the one waited for since when.
    shown: u64,
    asked: Option<(u64, f64)>,
    /// The workspace and selection last seen, to bring the panel forward when a 360° clip joins it.
    followed: (String, Vec<ClipId>),
    /// Where the playhead was last, and when it last moved.
    playhead: Option<(Tick, f64)>,
}

/// The first selected clip, with whether it has a 360° view; one with a view before others.
fn target(app: &FilmcraftApp) -> Option<(ClipId, TrackItem, bool)> {
    let seq = app.session.active_sequence()?;
    let clips = || app.session.state.selection.iter().filter_map(|c| Some((*c, seq.find_item(*c)?.1)));
    let view = clips().find(|(_, it)| sphere::reframe_of(it).is_some());
    let (id, it, has) = view.map(|(c, it)| (c, it, true)).or_else(|| clips().next().map(|(c, it)| (c, it, false)))?;
    Some((id, it.clone(), has))
}

/// What is done for 360° clips in every frame: the panel comes and goes with the selection in the Reels
/// workspace, and the footage is read from its light copies while the picture moves.
pub(crate) fn each_frame(app: &mut FilmcraftApp, ctx: &egui::Context) {
    follow_selection(app);
    let (now, time, playing) = (app.session.playhead(), ctx.input(|i| i.time), app.playback.playing);
    let state = &mut app.sphere_panel;
    let moved = match state.playhead {
        Some((at, moved)) if at == now => moved,
        Some(_) => time,
        None => f64::NEG_INFINITY,
    };
    state.playhead = Some((now, moved));
    let moving = playing || time - moved < SHARPEN;
    if moving && !playing {
        ctx.request_repaint_after(Duration::from_secs_f64(SHARPEN));
    }
    engine::use_light_copies(&mut app.session, moving);
}

fn follow_selection(app: &mut FilmcraftApp) {
    let (workspace, selection) = &app.sphere_panel.followed;
    if app.session.state.selection == *selection && app.ui.workspace == *workspace {
        return;
    }
    app.sphere_panel.followed = (app.ui.workspace.to_string(), app.session.state.selection.clone());
    app.look.picking = false;
    if app.ui.workspace != "Reels" {
        return;
    }
    let open = app.ui.dock.contains(&PanelKind::Sphere);
    match target(app) {
        Some((.., true)) if !app.ui.dock.is_visible(PanelKind::Sphere) => {
            let focused = app.ui.focused;
            app.show_panel(PanelKind::Sphere);
            app.ui.focused = focused;
        }
        Some((.., false)) if open && app.ui.dock.is_docked(PanelKind::Sphere) => {
            if let Err(e) = app.apply_dock(craft::behavior::dock::Action::close(PanelKind::Sphere)) {
                log::debug!("the 360 panel stays: {e}");
            }
        }
        _ => {}
    }
}

fn run(app: &mut FilmcraftApp, command: &str, params: Value) -> bool {
    let done = app.session.execute(command, params);
    if let Err(e) = &done {
        app.ui.status = e.to_string();
    }
    done.is_ok()
}

/// How close a field of view is, 0 (the widest) to 100, evenly to the eye.
fn closeness(fov: f64) -> f64 {
    let near = |fov: f64| (fov * 0.25).to_radians().tan().ln();
    (near(WIDEST) - near(fov)) / (near(WIDEST) - near(MIN_FOV)) * 100.0
}

fn fov_of(closeness: f64) -> f64 {
    let near = |fov: f64| (fov * 0.25).to_radians().tan().ln();
    (near(WIDEST) - (near(WIDEST) - near(MIN_FOV)) * closeness / 100.0).exp().atan().to_degrees() * 4.0
}

/// A labelled slider with its number, rounded to what it shows.
struct Knob {
    id: &'static str,
    range: (f64, f64),
    reset: f64,
    unit: &'static str,
}

impl Knob {
    fn show(&self, ui: &mut egui::Ui, label: &str, value: f64) -> Vec<EditEvent<f64>> {
        let out = Field::new(label.to_string()).show(ui, |ui, _| {
            SliderField::new(label.to_string(), Bind::given(value.round()).reset(self.reset), self.range.0..=self.range.1)
                .layout(SliderFieldLayout::Inline)
                .numeric_range(self.range.0..=self.range.1)
                .typed_decimals(0)
                .field_look(FieldLook::Inline)
                .field_decimals(FieldDecimals::Fixed(0))
                .field_sizing(Sizing::Content)
                .unit(self.unit.to_string())
                .automation_key(format!("sphere.{}", self.id))
                .show(ui)
        });
        out.inner.map(|out| out.edit.events.iter().map(|event| event.clone().map(f64::round)).collect()).unwrap_or_default()
    }
}

/// Runs the edits of a slider as `command`, one undo step for each drag.
fn edit(app: &mut FilmcraftApp, events: Vec<EditEvent<f64>>, now: f64, command: &str, id: &str, params: impl Fn(f64) -> Value) {
    for event in events {
        let value = event.value().copied().unwrap_or(now);
        if let Err(e) = crate::value_edit::run(app, &event, command, params(value), &format!("sphere:{id}")) {
            app.ui.status = e;
        }
    }
}

/// The parts that start folded, being right by themselves most of the time.
const FOLDED: [&str; 2] = ["seam", "footage"];

/// A folding part of the panel; it stays as the user left it.
fn part(app: &mut FilmcraftApp, ui: &mut egui::Ui, key: &str, title: &str, mut body: impl FnMut(&mut FilmcraftApp, &mut egui::Ui)) {
    let stored = format!("sphere:{key}");
    let folded = FOLDED.contains(&key);
    let was = if folded { app.ui.expanded_fx.contains(&stored) } else { !app.ui.collapsed_fx.contains(&stored) };
    let mut open = was;
    property_section(title.to_string())
        .automation_key(format!("sphere.section.{key}"))
        .open(Bind::bound(&mut open))
        // a group for each part, as in Color Grading: one around them all would lay everything out twice
        .show(ui, |ui, _| {
            FieldGroup::new(title.to_string()).labels(LabelScheme::Inspector).show(ui, |ui, _| section_rows(ui, |ui| body(app, ui)));
        });
    if open != was {
        let list = if folded { &mut app.ui.expanded_fx } else { &mut app.ui.collapsed_fx };
        list.retain(|item| item != &stored);
        if open == folded {
            list.push(stored);
        }
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    Text::new(text.to_string()).shade(Shade::Muted).show(ui);
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let mut state = std::mem::take(&mut app.sphere_panel);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("sphere"));
    Panel::new(tl!("360").to_string()).show(&mut child, |ui, _| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| match target(app) {
            Some((clip, item, true)) => body(&mut state, app, ui, clip, &item),
            Some((_, item, false)) => {
                Stack::new().fill_width().pad(Pad::Roomy).show(ui, |ui, _| {
                    note(ui, tl!("This clip is flat video. If it was filmed with a 360 camera, say so here."));
                    is_360(app, ui, &item, false);
                });
            }
            None => {
                Stack::new().fill_width().pad(Pad::Roomy).show(ui, |ui, _| note(ui, tl!("Select a 360 clip to look around in it.")));
            }
        });
    });
    app.sphere_panel = state;
}

fn body(state: &mut SpherePanel, app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, item: &TrackItem) {
    let now = app.session.playhead().clamp(item.start, (item.end() - Tick(1)).max(item.start));
    let info = match engine::describe(&app.session, clip, now) {
        Ok(info) => info,
        Err(e) => return note(ui, &e.to_string()),
    };
    let Some(view) = engine::view_at(&app.session, clip, now) else { return };

    let look = LOOKS.iter().position(|(id, _)| info["look"] == *id);
    if let Some(at) = looks(state, app, ui, (clip, item), view, look) {
        run(app, "sphere.setView", json!({"clip": clip.0, "look": LOOKS[at].0, "time": now.0, "keyframe": app.look.every_change, "interp": "bezier"}));
    }
    part(app, ui, "view", tl!("Look Around"), |app, ui| {
        let default = View::default();
        // the slider shows one turn; a view that went round further keeps its turns
        let pan = view.pan - (view.pan / 360.0).round() * 360.0;
        let turns = view.pan - pan;
        let set = |app: &mut FilmcraftApp, events, value, id, param: &str, to: &dyn Fn(f64) -> f64| {
            let every = app.look.every_change;
            edit(app, events, value, "sphere.setView", id, |v| json!({"clip": clip.0, "time": now.0, "keyframe": every, "interp": "bezier", param: to(v)}));
        };
        let knob = |id, range, reset, unit| Knob { id, range, reset, unit };
        let events = knob("pan", (-180.0, 180.0), 0.0, "°").show(ui, tl!("Left / Right"), pan);
        set(app, events, pan, "pan", "pan", &|v| v + turns);
        let events = knob("tilt", (-90.0, 90.0), 0.0, "°").show(ui, tl!("Down / Up"), view.tilt);
        set(app, events, view.tilt, "tilt", "tilt", &|v| v);
        let events = knob("roll", (-180.0, 180.0), 0.0, "°").show(ui, tl!("Turn"), view.roll);
        set(app, events, view.roll, "roll", "roll", &|v| v);
        let events = knob("zoom", (0.0, 100.0), closeness(default.fov).round(), "").show(ui, tl!("Zoom"), closeness(view.fov));
        set(app, events, closeness(view.fov), "zoom", "fov", &fov_of);
        let events = knob("curve", (0.0, 100.0), default.curve * 100.0, " %").show(ui, tl!("Curve"), view.curve * 100.0);
        set(app, events, view.curve * 100.0, "curve", "curve", &|v| v);
        note(ui, tl!("Or drag the picture. The wheel zooms, Shift with the wheel turns."));
    });
    part(app, ui, "keys", tl!("Camera Moves"), |app, ui| keyframes(app, ui, clip, now, &info));
    part(app, ui, "steady", tl!("Steady"), |app, ui| steady(app, ui, clip, &info["steady"]));
    part(app, ui, "follow", tl!("Follow Someone"), |app, ui| follow(app, ui, &info));
    if info["layout"] == "dualFisheye" {
        part(app, ui, "seam", tl!("Join Between Lenses"), |app, ui| seam(app, ui, clip, &info));
    }
    part(app, ui, "footage", tl!("Footage"), |app, ui| is_360(app, ui, item, true));
}

/// The look buttons, each with the clip's own picture; the one clicked.
fn looks(state: &mut SpherePanel, app: &FilmcraftApp, ui: &mut egui::Ui, clip: (ClipId, &TrackItem), view: View, current: Option<usize>) -> Option<usize> {
    let ctx = ui.ctx().clone();
    state.draw_looks(app, &ctx, clip, view);
    let frame = app.session.active_sequence().map_or((9.0, 16.0), |q| (q.settings.width as f32, q.settings.height as f32));
    let shape = (frame.0 / frame.1.max(1.0)).clamp(0.75, 1.6);
    // all five in one row, also beside a 13-inch screen's timeline
    let columns = if ui.available_width() < 620.0 { ColumnRule::Exactly(LOOKS.len()) } else { ColumnRule::FillRow };
    let source = keyed(&LOOKS, |(id, _)| *id);
    let pictures = &state.pictures;
    let out = TileGrid::new(tl!("Looks"))
        .automation_key("sphere.looks")
        .aspect(shape)
        .zoom(GridZoom::Fixed(0.72))
        .column_rule(columns)
        .card()
        .card_text(CardText::Library)
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(current.map(|at| LOOKS[at].0))
        .show_items(ui, &source, &mut |id, cx| {
            let name = crate::i18n::t(LOOKS[cx.at].1.label()).to_string();
            let tile = Tile::new(name.clone()).automation_key(format!("sphere.look.{id}")).tooltip(name);
            let Some(texture) = pictures.get(cx.at) else { return tile };
            let (id, size) = (texture.id(), texture.size_vec2());
            tile.thumb(ThumbAspect::from_ratio(shape), move |cx, rect| {
                let scale = (rect.width() / size.x).max(rect.height() / size.y);
                cx.picture(id, rect, Rect::from_center_size(pos2(0.5, 0.5), rect.size() / size / scale), 0.0);
            })
        });
    let picked = out.response.events.into_iter().filter_map(|event| if let CollectionEvent::Activate(id) = event { Some(id) } else { None }).last()?;
    LOOKS.iter().position(|(id, _)| *id == picked)
}

struct Shown(Vec<egui::ColorImage>);

impl SpherePanel {
    /// Bring the look buttons' pictures up to the clip's frame, once it rests.
    fn draw_looks(&mut self, app: &FilmcraftApp, ctx: &egui::Context, (clip, item): (ClipId, &TrackItem), view: View) {
        let (Some(seq_id), Some(seq)) = (app.session.state.active_sequence, app.session.active_sequence()) else { return };
        let t = app.session.playhead().clamp(item.start, (item.end() - Tick(1)).max(item.start));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // zoom and curve are the looks' own
        let turned = [view.pan, view.tilt, view.roll].map(|v| v.round() as i64);
        let steady = sphere::reframe_of(item).map(|e| format!("{:?}", sphere::steady_of(e)));
        let frame = (seq.settings.width, seq.settings.height);
        (app.session.document_epoch, item.item.0, item.source_time_at(t), turned, steady, frame, format!("{:?}", before_look(item))).hash(&mut h);
        let key = h.finish();
        if self.shown == key && !self.pictures.is_empty() {
            return;
        }
        let worker = self.worker.get_or_insert_with(ScopeWorker::new);
        if let Some((k, done)) = worker.result("looks")
            && k == key
            && let Some(Shown(images)) = done.downcast_ref()
        {
            self.pictures =
                images.iter().enumerate().map(|(i, image)| ctx.load_texture(format!("sphere-look-{i}"), image.clone(), egui::TextureOptions::LINEAR)).collect();
            self.shown = key;
            return;
        }
        if app.playback.playing {
            return;
        }
        let time = ctx.input(|i| i.time);
        let since = match self.asked {
            Some((k, since)) if k == key => since,
            _ => self.asked.insert((key, time)).1,
        };
        if time - since < SETTLE && !self.pictures.is_empty() {
            ctx.request_repaint_after(Duration::from_secs_f64(SETTLE));
            return;
        }
        let (project, pool, services) = (app.session.project.clone(), app.session.media.clone(), app.session.services.clone());
        worker.submit(ctx, "looks", key, move || {
            let provider = pool.light_provider(project.clone(), services);
            let mut project = filmcraft_project::Project::clone(&project);
            let draw = |(_, look): &(&str, Look)| {
                let (_, item) = project.sequence_mut(seq_id)?.find_item_mut(clip)?;
                let e = item.effect_mut(sphere::REFRAME)?;
                for id in sphere::VIEW_PARAMS {
                    e.param_mut(id)?.keyframes.clear();
                }
                sphere::set_view(e, Tick::ZERO, &look.applied(view), false);
                let (w, h, px) = LookBase::of(&project, seq_id, clip, t, SIDE, &provider)?.with_look(None);
                Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &px))
            };
            let images = filmcraft_media::cancel::with_background(true, || LOOKS.iter().map(draw).collect::<Option<Vec<_>>>());
            Some(Arc::new(Shown(images?)) as Done)
        });
    }
}

const EASINGS: [&str; 4] = ["bezier", "linear", "easeOut", "hold"];

fn keyframes(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, now: Tick, info: &Value) {
    let keys = info["keyframes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let times: Vec<i64> = keys.iter().filter_map(|k| k["time"].as_i64()).collect();
    let here = info["atKeyframe"] == true;
    let (previous, next) = (times.iter().copied().filter(|t| *t < now.0).max(), times.iter().copied().filter(|t| *t > now.0).min());
    Row::new().fill_width().show(ui, |ui, _| {
        let add = Button::new(tl!("Add Keyframe"))
            .icon(craft::ui::primitives::IconSpec::svg(IconId::new("diamond")))
            .tooltip(tl!("Hold this view at the playhead"))
            .enabled(!here)
            .automation_key("sphere.key.add");
        if add.show(ui).clicked() {
            run(app, "sphere.addKeyframe", json!({"clip": clip.0, "time": now.0, "interp": "bezier"}));
        }
        for (id, icon, label, to) in [("previous", "chevron_left", tl!("Previous keyframe"), previous), ("next", "chevron_right", tl!("Next keyframe"), next)] {
            let button = IconButton::new(IconId::new(icon)).label(label).tooltip(label).enabled(to.is_some()).automation_key(format!("sphere.key.{id}"));
            if button.show(ui).response.clicked()
                && let Some(to) = to
            {
                app.stop();
                app.session.set_playhead(Tick(to));
            }
        }
        let delete = IconButton::new(IconId::new("trash"))
            .label(tl!("Delete keyframe"))
            .tooltip(tl!("Delete this keyframe"))
            .enabled(here)
            .automation_key("sphere.key.delete");
        if delete.show(ui).response.clicked() {
            run(app, "sphere.removeKeyframe", json!({"clip": clip.0, "time": now.0}));
        }
    });
    if keys.is_empty() {
        note(ui, tl!("Add a keyframe, move the playhead, then look somewhere else: the camera moves between them."));
    } else {
        // the keyframe the picture is at, or on the way from
        let from = keys.iter().rposition(|k| k["time"].as_i64().is_some_and(|t| t <= now.0));
        note(
            ui,
            &match from {
                Some(at) if here => tlf!("Keyframe {n} of {all}", n = at + 1, all = keys.len()),
                Some(at) if at + 1 < keys.len() => tlf!("Between keyframes {a} and {b} of {all}", a = at + 1, b = at + 2, all = keys.len()),
                Some(_) => tlf!("After the last of {all} keyframes", all = keys.len()),
                None => tlf!("Before the first of {all} keyframes", all = keys.len()),
            },
        );
        if let Some(key) = from.map(|at| &keys[at]) {
            let names = [tl!("Smooth"), tl!("Even speed"), tl!("Slow start"), tl!("Jump")];
            let entries: Vec<_> = names.iter().enumerate().map(|(i, name)| Entry::new(i, name.to_string())).collect();
            let current = EASINGS.iter().position(|e| key["interp"] == *e).unwrap_or(0);
            let label = tl!("Move to Next");
            let picked = Field::new(label.to_string())
                .show(ui, |ui, _| Select::new(label.to_string(), Bind::given(current), &entries).automation_key("sphere.key.easing").show(ui))
                .inner
                .and_then(|out| out.value().copied());
            if let (Some(at), Some(time)) = (picked, key["time"].as_i64()) {
                run(app, "sphere.addKeyframe", json!({"clip": clip.0, "time": time, "interp": EASINGS[at]}));
            }
        }
    }
    Field::new(tl!("Keyframe Every Change").to_string()).show(ui, |ui, _| {
        Switch::new(Bind::bound(&mut app.look.every_change))
            .tooltip(tl!("Each time you look somewhere else, a keyframe holds it at the playhead"))
            .automation_key("sphere.key.every")
            .show(ui);
    });
}

const MODES: [&str; 4] = ["off", "smooth", "horizon", "locked"];

fn steady(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, info: &Value) {
    if info["available"] != true {
        note(ui, tl!("This file has no motion data from the camera, so it can't be steadied here."));
        return;
    }
    let names = [tl!("Off"), tl!("Smooth"), tl!("Horizon level"), tl!("Locked")];
    let entries: Vec<_> = names.iter().enumerate().map(|(i, name)| Entry::new(i, name.to_string()).key(MODES[i])).collect();
    let mode = MODES.iter().position(|m| info["mode"] == *m).unwrap_or(0);
    let picked = Segmented::new(tl!("Steady"), Bind::given(mode), &entries).sizing(Sizing::FillWidth).automation_key("sphere.steady").show(ui).value().copied();
    if let Some(at) = picked.filter(|at| *at != mode) {
        run(app, "sphere.setSteady", json!({"clip": clip.0, "mode": MODES[at]}));
    }
    match mode {
        1 => {
            let strength = info["strength"].as_f64().unwrap_or(50.0);
            let events = Knob { id: "strength", range: (0.0, 100.0), reset: 50.0, unit: " %" }.show(ui, tl!("Strength"), strength);
            edit(app, events, strength, "sphere.setSteady", "strength", |v| json!({"clip": clip.0, "strength": v}));
        }
        2 => note(ui, tl!("The horizon stays level, and the view turns with the camera.")),
        3 => note(ui, tl!("The view keeps its direction, however the camera turns.")),
        _ => {}
    }
}

fn follow(app: &mut FilmcraftApp, ui: &mut egui::Ui, info: &Value) {
    if let Some(job) = info["followJob"].as_u64() {
        let done = app.session.jobs.iter().find(|j| j.id == job).map_or(0.0, |j| j.progress.fraction());
        note(ui, &tlf!("Following… {percent} %", percent = (done * 100.0).round()));
        let mut cancel = false;
        Row::new().fill_width().show(ui, |ui, _| {
            Progress::new(done as f32).automation_key("sphere.follow.progress").show(ui);
            cancel = Button::new(tl!("Cancel")).automation_key("sphere.follow.cancel").show(ui).clicked();
        });
        if cancel {
            run(app, "jobs.cancel", json!({"job": job}));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        return;
    }
    if app.look.picking {
        note(ui, tl!("Now click them on the picture, or draw a box around them."));
        if Button::new(tl!("Cancel")).automation_key("sphere.follow.cancel").show(ui).clicked() {
            app.look.picking = false;
        }
        return;
    }
    note(ui, tl!("The view keeps someone in the middle from the playhead on. It makes ordinary keyframes, which you can change."));
    let shown = crate::panels::sphere_look::can_look(app);
    let choose = Button::new(tl!("Choose on the Picture")).enabled(shown).tooltip(tl!("Put the playhead on the clip first")).automation_key("sphere.follow");
    if choose.show(ui).clicked() {
        app.stop();
        app.look.picking = true;
    }
    if let Some(lost) = info["lostAt"].as_i64().map(Tick) {
        let rate = app.session.sequence_rate();
        let drop = app.session.active_sequence().is_some_and(|q| q.settings.drop_frame);
        let at = filmcraft_time::format_time(lost, rate, drop, filmcraft_time::TimeDisplay::Timecode, 48_000);
        note(ui, &tlf!("They were lost at {time}. Go there, look at them again and follow on from there.", time = at));
        if Button::new(tl!("Go There")).automation_key("sphere.follow.lost").show(ui).clicked() {
            app.session.set_playhead(lost);
        }
    }
}

fn seam(app: &mut FilmcraftApp, ui: &mut egui::Ui, clip: ClipId, info: &Value) {
    let seam = &info["seam"];
    let measuring = !seam["job"].is_null();
    note(
        ui,
        match (measuring, seam["measured"] == true) {
            (true, _) => tl!("Measuring how the two lenses fit together…"),
            (_, true) => tl!("Fitted automatically to this recording."),
            _ => tl!("Not measured yet."),
        },
    );
    for (id, param, label, range, reset) in
        [("seam.softness", "seam_softness", tl!("Softness"), (0.0, 100.0), 50.0), ("seam.distance", "seam_distance", tl!("Far / Near"), (-100.0, 100.0), 0.0)]
    {
        let value = seam[if param == "seam_softness" { "softness" } else { "distance" }].as_f64().unwrap_or(reset);
        let events = Knob { id, range, reset, unit: "" }.show(ui, label, value);
        edit(app, events, value, "effects.setParam", id, |v| json!({"clip": clip.0, "effect": sphere::REFRAME, "param": param, "value": v}));
    }
    note(ui, tl!("If something close is doubled or cut at the join, move Far / Near until it fits."));
    if Button::new(tl!("Measure Again")).enabled(!measuring).automation_key("sphere.seam.measure").show(ui).clicked() {
        run(app, "sphere.measureSeam", json!({"item": info["item"]}));
    }
}

/// The switch for footage that was taken for the wrong kind.
fn is_360(app: &mut FilmcraftApp, ui: &mut egui::Ui, item: &TrackItem, is: bool) {
    let mut on = is;
    Field::new(tl!("This Is 360 Video").to_string()).show(ui, |ui, _| Switch::new(Bind::bound(&mut on)).automation_key("sphere.is360").show(ui));
    if on == is {
        return;
    }
    let Some((root, ..)) = app.session.project.resolve_media(item.item) else { return };
    let two_lenses = app.session.source(item.item).and_then(|s| s.sphere_layout()) == Some(filmcraft_sphere::Layout::DualFisheye);
    let kind = if !on {
        "none"
    } else if two_lenses {
        "dualFisheye"
    } else {
        "equirect"
    };
    run(app, "clip.interpretFootage", json!({"items": [root.0], "sphere": kind}));
}

/// How many look buttons have their picture (tests).
pub fn pictures(app: &FilmcraftApp) -> usize {
    app.sphere_panel.pictures.len()
}
