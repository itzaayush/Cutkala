//! The Colour tab: themes, a palette from the user's own colours, and the title's fill, outline,
//! shadow and box.

use craft::behavior::keyed;
use craft::color_ui::ui::{ColorPopover, PickedColor};
use craft::host::PickRequest;
use craft::theme::ControlSize;
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::form::Field;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::tile_grid::{CardText, ColumnRule, GridZoom, Tile, TileGrid};
use filmcraft_engine::text_studio::{self as studio, theme_card};
use filmcraft_project::ParamValue;
use filmcraft_project::graphic::{SHAPE_LAYER, layer_indices};
use filmcraft_project::text_theme::Ink;
use serde_json::{Value, json};

use super::previews::{Card, Picture, hash_of};
use super::{Knob, Naming, TextStudio, Title, hex, page, part, run, under};
use crate::FilmcraftApp;
use crate::panels::graphics::Ctx;

const SHAPE: f32 = 1.6;
/// The room of the theme cards: two rows and the start of a third, so it shows that it scrolls.
const ROOM: f32 = 250.0;

pub(super) fn show(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let title = Title::of(app);
    page(ui, |ui| {
        part(app, ui, "themes", tl!("Themes"), |app, ui| {
            themes(state, app, ui, title.as_ref());
        });
        part(app, ui, "mine", tl!("Make from My Colours"), |app, ui| mine(state, app, ui, title.is_some()));
        let Some(title) = &title else {
            craft::ui::display::Text::new(tl!("Select a title to change its own colours.")).shade(craft::ui::display::Shade::Muted).show(ui);
            return;
        };
        let Some(mut cx) = Ctx::of(app, title.clip, &title.item, title.layer) else { return };
        let accent =
            state.library.theme().map(|t| (t.ink(Ink::Accent).hex(), t.ink(Ink::Second).hex(), t.ink(Ink::Surface).hex(), t.ink(Ink::OnSurface).hex()));
        let (accent, second, surface, on_surface) = accent.unwrap_or_default();
        let mut set = None;
        let choice = |cx: &Ctx<'_>, id: &str| match cx.value(id) {
            ParamValue::Choice(c) => c,
            _ => 0,
        };
        let flag = |cx: &Ctx<'_>, id: &str| cx.value(id).as_bool().unwrap_or(false);
        let number = |cx: &Ctx<'_>, id: &str| cx.value(id).as_f64().unwrap_or(0.0);
        let size = number(&cx, "size").max(1.0);
        // sizes in per cent of the letters, so they suit any title
        let em = size / 100.0;

        part(app, ui, "fill", tl!("Letters"), |_, ui| {
            let kind = if flag(&cx, "fill") { choice(&cx, "fill_kind") + 1 } else { 0 };
            choose(ui, "fill", tl!("Fill"), kind, &[tl!("None"), tl!("One Colour"), tl!("Two Colours")], |k| {
                set = Some(match k {
                    // without a fill the outline has to carry the letters
                    0 => json!({"fill": false, "stroke": true}),
                    k => json!({"fill": true, "fill_kind": k - 1}),
                });
            });
            match kind {
                1 => colour_row(ui, &mut cx, tl!("Colour"), "fill_color"),
                2 => {
                    Field::new(tl!("Colours")).show(ui, |ui, _| {
                        Row::new().show(ui, |ui, _| {
                            cx.color(ui, "gradient_start");
                            cx.color(ui, "gradient_end");
                        });
                    });
                    Knob::new("gradient_angle", (-180.0, 180.0), 0.0, "°").typed(-3600.0, 3600.0).show(ui, &mut cx, tl!("Direction"));
                    Knob::new("gradient_offset", (-100.0, 100.0), 0.0, " %").show(ui, &mut cx, tl!("Balance"));
                }
                _ => {}
            }
            Knob::new("opacity", (0.0, 100.0), 100.0, " %").show(ui, &mut cx, tl!("Opacity"));
            shapes(ui, app_shapes(title), &mut cx, title);
        });
        part(app, ui, "outline", tl!("Outline"), |_, ui| {
            let on = flag(&cx, "stroke");
            choose(ui, "outline", tl!("Outline"), u32::from(on), &[tl!("Off"), tl!("On")], |k| {
                set = Some(json!({"stroke": k == 1, "stroke_width": if on { number(&cx, "stroke_width") } else { (size * 0.05).round().max(1.0) }}));
            });
            if on {
                colour_row(ui, &mut cx, tl!("Colour"), "stroke_color");
                Knob::new("stroke_width", (0.0, 20.0), 5.0, " %").typed(0.0, 100.0).decimals(1).scale(em).show(ui, &mut cx, tl!("Thickness"));
            }
        });
        part(app, ui, "shadow", tl!("Shadow and Glow"), |_, ui| {
            let kind = match (flag(&cx, "shadow"), number(&cx, "shadow_distance"), number(&cx, "shadow_blur")) {
                (false, ..) => 0,
                (true, distance, blur) if distance < size * 0.01 && blur > 0.0 => 3,
                (true, _, blur) if blur < size * 0.02 => 2,
                _ => 1,
            };
            choose(ui, "shadow", tl!("Kind"), kind, &[tl!("Off"), tl!("Soft"), tl!("Hard"), tl!("Glow")], |k| {
                set = Some(match k {
                    0 => json!({"shadow": false}),
                    1 => json!({"shadow": true, "shadow_color": "#000000", "shadow_opacity": 55, "shadow_distance": size * 0.03, "shadow_blur": size * 0.25}),
                    2 => json!({"shadow": true, "shadow_color": second, "shadow_opacity": 100, "shadow_distance": size * 0.075, "shadow_blur": 0}),
                    _ => json!({"shadow": true, "shadow_color": accent, "shadow_opacity": 100, "shadow_distance": 0, "shadow_blur": size * 0.6}),
                });
            });
            if kind > 0 {
                colour_row(ui, &mut cx, tl!("Colour"), "shadow_color");
                if kind != 3 {
                    Knob::new("shadow_distance", (0.0, 30.0), 3.0, " %").typed(0.0, 400.0).decimals(1).scale(em).show(ui, &mut cx, tl!("Distance"));
                    Knob::new("shadow_angle", (0.0, 360.0), 135.0, "°").typed(-3600.0, 3600.0).show(ui, &mut cx, tl!("Direction"));
                }
                Knob::new("shadow_blur", (0.0, 120.0), 25.0, " %").typed(0.0, 400.0).scale(em).show(ui, &mut cx, tl!("Softness"));
                Knob::new("shadow_opacity", (0.0, 100.0), 75.0, " %").show(ui, &mut cx, tl!("Opacity"));
            }
        });
        part(app, ui, "box", tl!("Box Behind"), |_, ui| {
            let on = flag(&cx, "background");
            let kind = if on { choice(&cx, "background_fit") + 1 } else { 0 };
            choose(ui, "box", tl!("Behind"), kind, &[tl!("Off"), tl!("All"), tl!("Each Line"), tl!("Each Word")], |k| {
                set = Some(match k {
                    0 => json!({"background": false}),
                    k if on => json!({"background_fit": k - 1}),
                    // a box in the theme's colours, with words that read on it
                    k => json!({"background": true, "background_fit": k - 1, "background_color": surface, "background_opacity": 100,
                        "background_size": size * 0.22, "background_radius": size * 0.12, "fill_color": on_surface}),
                });
            });
            if on {
                colour_row(ui, &mut cx, tl!("Colour"), "background_color");
                Knob::new("background_opacity", (0.0, 100.0), 100.0, " %").show(ui, &mut cx, tl!("Opacity"));
                Knob::new("background_size", (0.0, 100.0), 22.0, " %").typed(0.0, 400.0).scale(em).show(ui, &mut cx, tl!("Room Around"));
                Knob::new("background_radius", (0.0, 120.0), 12.0, " %").typed(0.0, 400.0).scale(em).show(ui, &mut cx, tl!("Round Corners"));
            }
        });
        cx.run(app, &title.group);
        if let Some(props) = set {
            title.set(app, props);
        }
    });
}

/// A row of named choices; `pick` gets a new one.
pub(super) fn choose(ui: &mut egui::Ui, key: &str, label: &str, current: u32, names: &[&str], mut pick: impl FnMut(u32)) {
    let entries: Vec<_> = names.iter().enumerate().map(|(i, name)| Entry::new(i as u32, name.to_string()).key(i.to_string())).collect();
    let mut value = current;
    Field::new(label.to_string()).show(ui, |ui, _| {
        Segmented::new(label.to_string(), Bind::bound(&mut value), &entries).size(ControlSize::Sm).automation_key(format!("textStudio.{key}")).show(ui);
    });
    if value != current {
        pick(value);
    }
}

pub(super) fn colour_row(ui: &mut egui::Ui, cx: &mut Ctx<'_>, label: &str, id: &str) {
    Field::new(label.to_string()).show(ui, |ui, _| cx.color(ui, id));
}

/// The title's shapes: layer, name and colour.
fn app_shapes(title: &Title) -> Vec<(usize, String, [f32; 4])> {
    let effects = &title.item.effects;
    let link = title.item.graphic.as_ref().and_then(|m| m.template.as_ref());
    layer_indices(effects)
        .into_iter()
        .enumerate()
        .filter(|(_, i)| effects[*i].effect == SHAPE_LAYER)
        .map(|(l, i)| {
            let uid = filmcraft_project::gtemplate::layer_uid(&effects[i]);
            let named = link.and_then(|link| link.controls.iter().find(|c| c.layer == uid)).map(|c| crate::i18n::t(&c.name).to_string());
            let colour = effects[i].param("fill_color").and_then(|p| p.value.as_color()).unwrap_or([1.0; 4]);
            (l, named.unwrap_or_else(|| tl!("Shape").to_string()), colour)
        })
        .collect()
}

fn shapes(ui: &mut egui::Ui, shapes: Vec<(usize, String, [f32; 4])>, cx: &mut Ctx<'_>, title: &Title) {
    for (layer, name, [r, g, b, a]) in shapes {
        Field::new(name.clone()).show(ui, |ui, _| {
            let now = craft::theme::Srgba::new(r, g, b, a);
            let key = format!("textStudio.shape.{layer}");
            let picker = format!("{key}.picker");
            let out = ColorPopover::new(name.clone(), Bind::given(PickedColor::rgb(now)))
                .automation_key(key)
                .picker(move |p| p.automation_key(picker.clone()))
                .show(ui);
            for event in out.events {
                let to = event.value().map_or(now, |p| p.color);
                let params = json!({"clip": title.clip.0, "layer": layer, "props": {"fill_color": hex(to).hex()}});
                cx.edits.push((event.map(|_| Value::Null), "graphics.set".into(), params));
            }
        });
    }
}

fn themes(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui, title: Option<&Title>) {
    let used = title.and_then(|t| studio::made_from(t.item.graphic.as_deref())).map(|(_, theme)| theme.to_string());
    let current = used.or_else(|| state.library.theme().map(|t| t.id.clone()));
    let all = &state.library.themes;
    let source = keyed(all, |t| t.id.clone());
    let (over, previews) = (under(), &state.previews);
    let mut visible = Vec::new();
    let mut shown = None;
    Stack::new().fill_width().room_height(ROOM).show(ui, |ui, _| {
        shown = Some(
            TileGrid::new(tl!("Themes"))
                .automation_key("textStudio.themeGrid")
                .aspect(SHAPE)
                .zoom(GridZoom::Fixed(0.8))
                .column_rule(ColumnRule::FillRow)
                .card()
                .card_text(CardText::Library)
                .select(SelectMode::None)
                .activate(ActivateOn::Click)
                .current(current.clone())
                .show_items(ui, &source, &mut |_, cx| {
                    let theme = &all[cx.at];
                    visible.push(cx.at);
                    let name = crate::i18n::t(&theme.name).to_string();
                    let tile = Tile::new(name.clone()).automation_key(format!("textStudio.theme.{}", theme.id)).tooltip(name);
                    previews.face(tile, &format!("theme:{}", theme.id), cx.at, SHAPE, &over)
                }),
        );
    });
    let ctx = ui.ctx().clone();
    for theme in visible.into_iter().filter_map(|at| all.get(at)) {
        let (id, key) = (format!("theme:{}", theme.id), hash_of(serde_json::to_string(theme).unwrap_or_default()));
        let theme = theme.clone();
        let make = move || Some(Picture { ground: Some([theme.surface; 2]), sample: theme_card(&theme)?, still: 0.5, margin: 0.0 });
        state.previews.still(&ctx, app.playback.playing, Card { id, key, size: (256, 160), make: Box::new(make) });
    }
    let (mut picked, mut chosen) = (None, None);
    if let Some(out) = shown {
        if let Some(request) = &out.response.menu {
            let id = request.key.clone();
            Menu::context(tl!("Theme menu"), &out.response.response).show(ui, |ui, _| {
                let mut entry = |ui: &mut egui::Ui, label: &str, action: &'static str| {
                    if MenuItem::new(label.to_string()).automation_key(format!("textStudio.themeMenu.{action}")).show(ui).ran {
                        chosen = Some((action, id.clone()));
                    }
                };
                entry(ui, tl!("Use for All Titles"), "all");
                entry(ui, tl!("Save to a File…"), "export");
                if studio::is_mine(&id) {
                    entry(ui, tl!("Rename…"), "rename");
                    entry(ui, tl!("Delete Theme"), "delete");
                }
            });
        }
        for event in out.response.events {
            if let CollectionEvent::Activate(id) = event {
                picked = Some(id);
            }
        }
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new(tl!("Use for All Titles"))
            .enabled(app.session.active_sequence().is_some() && current.is_some())
            .tooltip(tl!("Give every title of this sequence these colours and fonts"))
            .automation_key("textStudio.themeAll")
            .show(ui)
            .clicked()
        {
            chosen = current.clone().map(|id| ("all", id));
        }
        if Button::new(tl!("Open a File…")).tooltip(tl!("Add a theme saved to a file")).automation_key("textStudio.themeImport").show(ui).clicked() {
            app.pick_ui(PickRequest::open("text theme").filter(tl!("Text Theme"), &["json"]), |app, picked| {
                for path in picked.paths() {
                    if let Some(done) = run(app, "text.saveTheme", json!({"path": path.to_string_lossy()})) {
                        run(app, "text.applyTheme", json!({"theme": done["theme"], "scope": "none"}));
                    }
                }
            });
        }
    });
    if let Some(id) = picked {
        run(app, "text.applyTheme", json!({"theme": id, "scope": if title.is_some() { "selection" } else { "none" }}));
    }
    match chosen {
        Some(("all", id)) => {
            if let Some(done) = run(app, "text.applyTheme", json!({"theme": id, "scope": "sequence"})) {
                app.ui.status = tlf!("Titles restyled: {n}", n = done["titles"]);
            }
        }
        Some(("rename", id)) => {
            let name = state.library.themes.iter().find(|t| t.id == id).map(|t| t.name.clone()).unwrap_or_default();
            state.naming = Some((Naming::Rename(id), name));
        }
        Some(("delete", id)) => {
            run(app, "text.deleteTheme", json!({"theme": id}));
        }
        Some((_, id)) => {
            let request = PickRequest::save("text theme").filter(tl!("Text Theme"), &["json"]).file_name(format!("{id}.json")).suggested_extension("json");
            app.pick_ui(request, move |app, picked| {
                if let Some(path) = picked.paths().first() {
                    run(app, "text.exportTheme", json!({"theme": id, "path": path.to_string_lossy()}));
                }
            });
        }
        None => {}
    }
}

/// One or two colours of the user's own, and the palette made of them.
fn mine(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui, selected: bool) {
    let mut make = None;
    Field::new(tl!("My Colours")).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            for (at, name) in [tl!("Main Colour"), tl!("Second Colour")].into_iter().enumerate() {
                let key = format!("textStudio.mine.{at}");
                let picker = format!("{key}.picker");
                let out = ColorPopover::new(name, Bind::given(PickedColor::rgb(state.colours[at])))
                    .automation_key(key)
                    .picker(move |p| p.automation_key(picker.clone()))
                    .show(ui);
                if let Some(picked) = out.events.iter().filter_map(|e| e.value()).last() {
                    state.colours[at] = picked.color;
                }
            }
        });
    });
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new(tl!("Make a Theme")).tooltip(tl!("A whole palette that suits both colours")).automation_key("textStudio.make").show(ui).clicked() {
            make = Some(2);
        }
        if Button::new(tl!("From the Main Colour Only")).automation_key("textStudio.makeOne").show(ui).clicked() {
            make = Some(1);
        }
    });
    let Some(count) = make else { return };
    let colours: Vec<String> = state.colours[..count].iter().map(|c| hex(*c).hex()).collect();
    if let Some(done) = run(app, "text.saveTheme", json!({"colors": colours, "name": tl!("My Colours")})) {
        run(app, "text.applyTheme", json!({"theme": done["theme"], "scope": if selected { "selection" } else { "none" }}));
        app.ui.status = tl!("Theme made. Right-click it to rename it.").to_string();
    }
}
