//! The Colour tab: themes, a palette from the user's own colours, and the title's fill, outline,
//! shadow and box.

use craft::behavior::{EditEvent, keyed};
use craft::color_ui::ui::{ColorPopover, PickedColor};
use craft::font_catalog::Catalog;
use craft::font_manager::picker::FontPicker;
use craft::host::PickRequest;
use craft::theme::{ControlSize, Srgba};
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft::ui::display::{Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::tile_grid::{CardText, Tile, TileGrid};
use filmcraft_engine::text_studio::{self as studio, theme_card};
use filmcraft_project::graphic::{SHAPE_LAYER, layer_indices};
use filmcraft_project::text_theme::{Ink, TextTheme, contrast, rgba};
use filmcraft_project::{HexColor, ParamValue};
use serde_json::{Value, json};

use super::previews::{Card, Picture, hash_of};
use super::{Knob, Naming, TextStudio, Title, few, hex, more, page, part, run, under};
use crate::FilmcraftApp;
use crate::panels::graphics::Ctx;

const SHAPE: f32 = 1.6;

pub(super) fn show(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let title = Title::of(app);
    page(ui, "colour", |ui| {
        part(app, ui, "themes", tl!("Themes"), |app, ui| {
            themes(state, app, ui, title.as_ref());
        });
        let shown = shown_theme(state, title.as_ref()).filter(|t| studio::is_mine(&t.id)).cloned();
        if let Some(theme) = shown {
            part(app, ui, "own", tl!("Change This Theme"), |app, ui| own(state, app, ui, &theme, title.is_some()));
        }
        part(app, ui, "mine", tl!("Make from My Colours"), |app, ui| mine(state, app, ui, title.is_some()));
        let Some(title) = &title else {
            Text::new(tl!("Select a title to change its own colours.")).shade(Shade::Muted).show(ui);
            return;
        };
        let Some(mut cx) = Ctx::of(app, title.clip, &title.item, title.layer) else { return };
        let [accent, second, surface, on_surface, plain] =
            [Ink::Accent, Ink::Second, Ink::Surface, Ink::OnSurface, Ink::Text].map(|ink| state.library.theme().map_or(HexColor([255; 3]), |t| t.ink(ink)));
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
            // shown in this order: whole text, each line, each word
            const FITS: [u32; 3] = [3, 1, 2];
            let kind = if on { FITS.iter().position(|f| *f == choice(&cx, "background_fit")).unwrap_or(0) as u32 + 1 } else { 0 };
            choose(ui, "box", tl!("Behind"), kind, &[tl!("Off"), tl!("All"), tl!("Each Line"), tl!("Each Word")], |k| {
                // boxes around single words need room between them
                const APART: f64 = 330.0;
                let gaps = match number(&cx, "word_spacing") {
                    now if k == 3 && now < APART => APART,
                    now if k != 3 && now == APART => 0.0,
                    now => now,
                };
                let fit = FITS[k.max(1) as usize - 1];
                let theirs = cx.value("fill_color").as_color();
                set = Some(match k {
                    // words meant for the box may not be seen without it
                    0 if theirs == Some(rgba(on_surface)) => json!({"background": false, "word_spacing": gaps, "fill_color": plain}),
                    0 => json!({"background": false, "word_spacing": gaps}),
                    _ if on => json!({"background_fit": fit, "word_spacing": gaps}),
                    // a box in the theme's colours, with words that read on it
                    _ => json!({"background": true, "background_fit": fit, "word_spacing": gaps, "background_color": surface, "background_opacity": 100,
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
        crate::inspector::segmented(ui, Segmented::new(label.to_string(), Bind::bound(&mut value), &entries).size(ControlSize::Sm).automation_key(format!("textStudio.{key}")));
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
            let now = Srgba::new(r, g, b, a);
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

/// The theme the title was made with, else the one new titles take.
fn shown_theme<'a>(state: &'a TextStudio, title: Option<&Title>) -> Option<&'a TextTheme> {
    let used = title.and_then(|t| studio::made_from(t.item.graphic.as_deref())).map(|(_, theme)| theme);
    used.and_then(|id| state.library.themes.iter().find(|t| t.id == id)).or_else(|| state.library.theme())
}

fn themes(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui, title: Option<&Title>) {
    let current = shown_theme(state, title).map(|t| t.id.clone());
    let cards = state.library.themes.len();
    let at = state.library.themes.iter().position(|t| Some(&t.id) == current.as_ref());
    let (columns, shown, folds) = few(ui, 120.0, cards, at, state.all[1]);
    let grid = TileGrid::new(tl!("Themes"))
        .automation_key("textStudio.themeGrid")
        .aspect(SHAPE)
        .column_rule(columns)
        .card()
        .card_text(CardText::Library)
        .card_mark(craft::ui::tile_grid::CardMark::Card)
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(current.clone());
    let all = &state.library.themes[..shown];
    let source = keyed(all, |t| t.id.clone());
    let (over, previews) = (under(), &state.previews);
    let (faces, since) = (crate::cards::Cards::default(), crate::retouch::Since::now(ui));
    let mut visible = Vec::new();
    let out = grid.show_items(ui, &source, &mut |_, cx| {
        let theme = &all[cx.at];
        visible.push(cx.at);
        let name = crate::i18n::t(&theme.name).to_string();
        let tile = Tile::new(name.clone()).automation_key(format!("textStudio.theme.{}", theme.id)).tooltip(name);
        previews.face(tile, &format!("theme:{}", theme.id), cx.at, SHAPE, &over, &faces)
    });
    faces.finish(ui, since, "themes", all.iter().position(|t| Some(&t.id) == current.as_ref()), None);
    let ctx = ui.ctx().clone();
    for theme in visible.into_iter().filter_map(|at| all.get(at)) {
        let (id, key) = (format!("theme:{}", theme.id), hash_of(serde_json::to_string(theme).unwrap_or_default()));
        let theme = theme.clone();
        let make = move || Some(Picture { ground: Some([theme.surface; 2]), sample: theme_card(&theme)?, still: 0.5, margin: 0.0 });
        state.previews.still(&ctx, app.playback.playing, Card { id, key, size: (256, 160), make: Box::new(make) });
    }
    let (mut picked, mut chosen) = (None, None);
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
    Row::new().wrap(true).show(ui, |ui, _| {
        more(ui, "themes", cards, folds, &mut state.all[1]);
        if Button::new(tl!("Use for All Titles"))
            .enabled(app.session.active_sequence().is_some() && current.is_some())
            .tooltip(tl!("Give every title of this sequence these colours and fonts"))
            .automation_key("textStudio.themeAll")
            .show(ui)
            .clicked()
        {
            chosen = current.clone().map(|id| ("all", id));
        }
        if let Some(id) = current.as_ref().filter(|id| !studio::is_mine(id))
            && Button::new(tl!("Change…"))
                .tooltip(tl!("Make a copy of this theme with your own colours and fonts"))
                .automation_key("textStudio.themeCopy")
                .show(ui)
                .clicked()
        {
            chosen = Some(("copy", id.clone()));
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
        Some(("copy", id)) => {
            let name = state.library.themes.iter().find(|t| t.id == id).map(|t| crate::i18n::t(&t.name).to_string()).unwrap_or_default();
            if let Some(done) = run(app, "text.saveTheme", json!({"theme": id, "name": tlf!("My {name}", name = name)})) {
                run(app, "text.applyTheme", json!({"theme": done["theme"], "scope": if title.is_some() { "selection" } else { "none" }}));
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

/// The colours and fonts of a theme of the user's own, changed in place.
fn own(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui, theme: &TextTheme, selected: bool) {
    let scope = if selected { "selection" } else { "none" };
    let mut draft = state.draft.take().filter(|d| d.id == theme.id).unwrap_or_else(|| theme.clone());
    let mut events: Vec<EditEvent<()>> = Vec::new();
    type Pick = (&'static str, fn(&TextTheme) -> HexColor, fn(&mut TextTheme, HexColor));
    let colours: [(&str, Pick); 5] = [
        (tl!("Words"), ("words", |t| t.over_video(), |t, c| t.on_picture = Some(c))),
        (tl!("Main Colour"), ("accent", |t| t.accent, |t, c| t.accent = c)),
        (tl!("Second Colour"), ("second", |t| t.second, |t, c| t.second = c)),
        (tl!("Box"), ("box", |t| t.surface, |t, c| t.surface = c)),
        (tl!("Words in a Box"), ("boxWords", |t| t.on_surface, |t, c| t.on_surface = c)),
    ];
    for (name, (key, now, change)) in colours {
        Field::new(name.to_string()).show(ui, |ui, _| {
            let [r, g, b, _] = rgba(now(&draft));
            let key = format!("textStudio.own.{key}");
            let picker = format!("{key}.picker");
            let out = ColorPopover::new(name, Bind::given(PickedColor::rgb(Srgba::rgb(r, g, b))))
                .automation_key(key)
                .picker(move |p| p.automation_key(picker.clone()))
                .show(ui);
            for event in out.events {
                if let Some(picked) = event.value() {
                    change(&mut draft, hex(picked.color));
                }
                events.push(event.map(|_| ()));
            }
        });
    }
    if contrast(draft.on_surface, draft.surface) < 3.0 {
        Text::new(tl!("These words are hard to read on this box.")).shade(Shade::Muted).show(ui);
    }
    for (name, key, heading) in [(tl!("Title Font"), "titleFont", true), (tl!("Small Font"), "smallFont", false)] {
        Field::new(name.to_string()).show(ui, |ui, _| {
            let face = if heading { &mut draft.heading } else { &mut draft.body };
            let out = FontPicker::new(name, Bind::given(face.family.clone()), Catalog::global()).automation_key(format!("textStudio.own.{key}")).show(ui);
            for event in out.edit.events {
                if let Some(family) = event.value() {
                    face.family.clone_from(family);
                    face.style = "Regular".into();
                }
                events.push(event.map(|_| ()));
            }
        });
    }
    for event in Knob::new("own.round", (0.0, 100.0), 30.0, " %").slide(ui, tl!("Round Corners"), draft.radius * 100.0) {
        if let Some(v) = event.value() {
            draft.radius = v / 100.0;
        }
        events.push(event.map(|_| ()));
    }
    for event in &events {
        if let Err(error) = crate::value_edit::run(app, event, "text.applyTheme", json!({"theme": draft, "scope": scope}), "text-theme") {
            app.ui.status = error;
        }
        match event {
            EditEvent::Begin { .. } | EditEvent::Update { .. } => state.draft = Some(draft.clone()),
            EditEvent::Commit { .. } | EditEvent::Set { .. } => {
                run(app, "text.saveTheme", json!({"theme": draft, "replace": theme.id}));
                state.draft = None;
            }
            _ => state.draft = None,
        }
    }
    if events.is_empty() && draft != *theme {
        state.draft = Some(draft);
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
