//! The Styles tab: the gallery of ready-made titles.

use std::collections::HashMap;

use craft::behavior::{IconId, keyed};
use craft::theme::Srgba;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::text::TextField;
use craft::ui::tile_grid::{CardText, ColumnRule, GridZoom, Tile, TileGrid, TileGroup};
use filmcraft_engine::text_studio::{self as studio, MINE, Sample};
use filmcraft_project::text_style::SECTIONS;
use filmcraft_project::text_theme::rgba;
use serde_json::json;

use super::previews::{Card, Picture, Previews, dusk, hash_of};
use super::{Library, Naming, TextStudio, Title, canvas, run, under};
use crate::FilmcraftApp;

/// A card's picture is 8 wide by 5 high.
const SHAPE: f32 = 1.6;
const PIXELS: (usize, usize) = (336, 210);

pub(super) fn show(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let selected = Title::of(app);
    let made = selected.as_ref().and_then(|t| studio::made_from(t.item.graphic.as_deref())).map(|(style, _)| style.to_string());
    let sections: Vec<Entry<String>> = [("", tl!("All Styles")), (MINE, tl!("My Styles"))]
        .into_iter()
        .chain(SECTIONS.iter().map(|s| (*s, crate::i18n::t(s))))
        .map(|(id, label)| Entry::new(id.to_string(), label.to_string()))
        .collect();
    Row::new().fill_width().show(ui, |ui, _| {
        TextField::search(tl!("Search styles"), Bind::bound(&mut state.search))
            .placeholder(tl!("Search styles"))
            .sizing(Sizing::FillWidth)
            .automation_key("textStudio.search")
            .show(ui);
        Select::new(tl!("Section"), Bind::bound(&mut state.section), &sections).automation_key("textStudio.sections").show(ui);
        ToggleButton::new(tl!("Favourites Only"), Bind::bound(&mut state.starred))
            .icon(IconSpec::svg(IconId::new("star")))
            .icon_only()
            .automation_key("textStudio.starred")
            .show(ui);
    });
    if theme_row(state, app, ui, selected.is_some()) {
        app.ui.text_tab = "Captions".into();
        app.ui.caption_subtitles = Some(false);
        app.show_panel(crate::dock::PanelKind::Text);
    }
    let hint = match &selected {
        Some(t) => tlf!("Click a style to give it to “{name}”", name = t.item.name),
        None => tl!("Click a style to add it at the playhead").to_string(),
    };
    Text::new(hint).shade(Shade::Muted).elide(Elide::End).show(ui);

    let filter = state.search.trim().to_string();
    let favourites = &state.library.prefs.favourites;
    let items: Vec<(String, &studio::Style)> = state
        .library
        .styles
        .iter()
        .filter(|s| state.section.is_empty() || s.section() == state.section)
        .filter(|s| !state.starred || favourites.contains(s.id()))
        .filter(|s| {
            let words = format!("{} {} {}", crate::i18n::t(s.name()), crate::i18n::t(s.section()), s.about());
            filter.is_empty() || crate::i18n::matches_query(&words, &filter)
        })
        .map(|s| (crate::i18n::t(s.name()).to_string(), s))
        .collect();
    if items.is_empty() {
        let none = if !filter.is_empty() {
            tl!("No style matches.")
        } else if state.starred {
            tl!("No favourites here yet. Right-click a style to add it.")
        } else {
            tl!("No styles of your own yet. Select a title you like and press Save as Style.")
        };
        Text::new(none).shade(Shade::Muted).show(ui);
        return;
    }
    let mut groups: Vec<TileGroup<String>> = Vec::new();
    for (at, (_, style)) in items.iter().enumerate() {
        let key = format!("section:{}", style.section());
        match groups.last_mut().filter(|g| g.key == key) {
            Some(group) => group.count += 1,
            None => groups.push(TileGroup::new(key, at, 1, crate::i18n::t(style.section()))),
        }
    }
    let source = keyed(&items, |(_, s): &(String, &studio::Style)| s.id().to_string());
    let places: HashMap<&str, usize> = items.iter().enumerate().map(|(at, (_, s))| (s.id(), at)).collect();
    let (over, previews) = (under(), &state.previews);
    let (cards, since) = (crate::cards::Cards::default(), crate::retouch::Since::now(ui));
    let mut visible = Vec::new();
    let out = TileGrid::new(tl!("Text Styles"))
        .automation_key("textStudio.grid")
        .aspect(SHAPE)
        .zoom(GridZoom::Fixed(1.0))
        .column_rule(ColumnRule::FillRow)
        .card()
        .card_text(CardText::Library)
        .card_mark(craft::ui::tile_grid::CardMark::Card)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .groups(&groups)
        .current(made.clone())
        .show_items(ui, &source, &mut |id, _| {
            // the place the grid gives counts the headings too
            let at = places.get(id.as_str()).copied().unwrap_or_default();
            let (name, style) = &items[at];
            visible.push(at);
            let tile = Tile::new(name.clone()).automation_key(format!("textStudio.style.{}", style.id())).tooltip(name.clone());
            previews.face(tile, style.id(), at, SHAPE, &over, &cards)
        });
    let starred = |at: usize| items.get(at).is_some_and(|(_, s)| favourites.contains(s.id()));
    let starred = cards.finish(ui, since, "styles", made.and_then(|id| places.get(id.as_str()).copied()), Some(&starred)).and_then(|at| items.get(at)).map(|(_, s)| s.id().to_string());

    let mut picked = None;
    for event in out.response.events {
        if let CollectionEvent::Activate(id) = event {
            picked = Some((id, false));
        }
    }
    let mut chosen = starred.map(|id| ("favourite", id));
    if let Some(request) = &out.response.menu
        && let Some((_, style)) = items.iter().find(|(_, s)| s.id() == request.key)
    {
        let id = style.id().to_string();
        let starred = favourites.contains(&id);
        Menu::context(tl!("Style menu"), &out.response.response).show(ui, |ui, _| {
            let mut entry = |ui: &mut egui::Ui, label: &str, action: &'static str| {
                if MenuItem::new(label.to_string()).automation_key(format!("textStudio.menu.{action}")).show(ui).ran {
                    chosen = Some((action, id.clone()));
                }
            };
            entry(ui, tl!("Add as a New Title"), "new");
            if style.section() == "Captions" && filmcraft_engine::auto_captions::titles(&app.session).next().is_some() {
                entry(ui, tl!("Use for All Captions"), "captions");
            }
            entry(ui, if starred { tl!("Remove from Favourites") } else { tl!("Add to Favourites") }, "favourite");
            if studio::is_mine(&id) {
                entry(ui, tl!("Delete Style"), "delete");
            }
        });
    }

    let ctx = ui.ctx().clone();
    let moving = over.get().and_then(|at| items.get(at)).map(|(_, s)| s.id().to_string());
    let shown: Vec<studio::Style> = visible.into_iter().filter_map(|at| items.get(at)).map(|(_, s)| (*s).clone()).collect();
    pictures(&mut state.previews, &state.library, app, &ctx, &shown, moving);

    match chosen {
        Some(("new", id)) => picked = Some((id, true)),
        Some(("captions", id)) => {
            run(app, "captions.look", json!({"style": id, "wait": false}));
            app.ui.caption_choices = None;
        }
        Some(("favourite", id)) => {
            run(app, "text.setFavourite", json!({"style": id}));
        }
        Some((_, id)) => {
            run(app, "text.deleteStyle", json!({"style": id}));
        }
        None => {}
    }
    if let Some((id, new)) = picked {
        add(app, &id, new);
    }
}

/// Brings the pictures of `shown` up to date; `moving` is the one under the pointer.
fn pictures(previews: &mut Previews, library: &Library, app: &FilmcraftApp, ctx: &egui::Context, shown: &[studio::Style], moving: Option<String>) {
    let (canvas, playing) = (canvas(app), app.playback.playing);
    let Some(theme) = library.theme().cloned() else { return };
    let look = hash_of((serde_json::to_string(&theme).unwrap_or_default(), canvas, filmcraft_text::fonts::generation()));
    let mut mover = None;
    for style in shown {
        let card = || {
            let (style, theme) = (style.clone(), theme.clone());
            Card {
                id: style.id().to_string(),
                key: look,
                size: PIXELS,
                make: Box::new(move || {
                    let (layers, meta) = style.build(&theme, canvas, None);
                    // long enough to read, short enough to see it leave again
                    let seconds = style.seconds().min(3.6);
                    Some(Picture { sample: Sample::new(layers, meta, canvas, seconds)?, ground: Some(dusk(&theme)), still: seconds * 0.55, margin: 0.09 })
                }),
            }
        };
        if moving.as_deref() == Some(style.id()) {
            mover = Some(card());
        }
        previews.still(ctx, playing, card());
    }
    previews.play(ctx, playing, mover);
}

/// The looks captions can have, as cards with their pictures; the one that was picked.
pub(super) fn caption_looks(state: &mut TextStudio, app: &FilmcraftApp, ui: &mut egui::Ui, current: &str) -> Option<String> {
    let looks: Vec<&studio::Style> = state.library.styles.iter().filter(|s| s.section() == "Captions").collect();
    let source = keyed(&looks, |s: &&studio::Style| s.id().to_string());
    let (over, previews) = (under(), &state.previews);
    let (cards, since) = (crate::cards::Cards::default(), crate::retouch::Since::now(ui));
    let mut visible = Vec::new();
    let (columns, ..) = super::few(ui, 104.0, looks.len(), None, true);
    let out = TileGrid::new(tl!("Look"))
        .automation_key("text.maker.style")
        .aspect(SHAPE)
        .column_rule(columns)
        .card()
        .card_text(CardText::Library)
        .card_mark(craft::ui::tile_grid::CardMark::Card)
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(Some(current.to_string()))
        .show_items(ui, &source, &mut |_, cx| {
            let style = looks[cx.at];
            visible.push(cx.at);
            let name = crate::i18n::t(style.name()).to_string();
            let tile = Tile::new(name.clone()).automation_key(format!("text.maker.style.{}", style.id())).tooltip(name);
            previews.face(tile, style.id(), cx.at, SHAPE, &over, &cards)
        });
    cards.finish(ui, since, "caption-looks", looks.iter().position(|s| s.id() == current), None);
    let picked = out.response.events.into_iter().filter_map(|event| if let CollectionEvent::Activate(id) = event { Some(id) } else { None }).last();
    let moving = over.get().and_then(|at| looks.get(at)).map(|s| s.id().to_string());
    let looks: Vec<studio::Style> = visible.into_iter().filter_map(|at| looks.get(at).map(|s| (*s).clone())).collect();
    pictures(&mut state.previews, &state.library, app, ui.ctx(), &looks, moving);
    picked
}

/// The theme new titles take, Save as Style, and the way to captions; whether that was pressed.
fn theme_row(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui, selected: bool) -> bool {
    let before = state.library.theme().map(|t| t.id.clone()).unwrap_or_default();
    let themes: Vec<Entry<String>> = state
        .library
        .themes
        .iter()
        .map(|t| {
            let [r, g, b, _] = rgba(t.accent);
            Entry::new(t.id.clone(), crate::i18n::t(&t.name).to_string()).swatch(Srgba::rgb(r, g, b))
        })
        .collect();
    let mut theme = before.clone();
    let (mut save, mut captions) = (false, false);
    Row::new().fill_width().show(ui, |ui, _| {
        Select::new(tl!("Theme"), Bind::bound(&mut theme), &themes)
            .sizing(Sizing::FillWidth)
            .tooltip(tl!("Colours and fonts of new titles"))
            .automation_key("textStudio.themes")
            .show(ui);
        captions = Button::new(tl!("Captions…"))
            .icon(IconSpec::svg(IconId::new("captions")))
            .tooltip(tl!("Write down what is said and show it word by word"))
            .automation_key("textStudio.captions")
            .show(ui)
            .clicked();
        save = IconButton::new(IconId::new("bookmark"))
            .label(tl!("Save as Style…"))
            .enabled(selected)
            .tooltip(tl!("Keep the selected title as a style of your own"))
            .automation_key("textStudio.saveStyle")
            .show(ui)
            .response
            .clicked();
    });
    if save {
        state.naming = Some((Naming::Style, String::new()));
    }
    if theme != before {
        run(app, "text.applyTheme", json!({"theme": theme, "scope": "none"}));
    }
    captions
}

/// Add the style at the playhead, or give it to the selected title. Words that are only a sample are
/// left selected in the picture, so that typing replaces them.
pub(super) fn add(app: &mut FilmcraftApp, id: &str, new: bool) {
    if app.session.active_sequence().is_none() {
        app.ui.status = tl!("Open a sequence to add a title").to_string();
        return;
    }
    let Some(done) = run(app, "text.addStyle", json!({"style": id, "new": new})) else { return };
    crate::panels::graphics::session::end(app);
    // at the first frame of its movement there would be nothing to see
    if let Some(title) = Title::of(app) {
        let (now, rest) = (app.session.playhead(), app.session.sequence_rate().snap_nearest(studio::settled(&title.item)));
        if now < rest || now >= title.item.end() {
            app.session.set_playhead(rest);
        }
    }
    if done["samples"] == json!(true) && crate::panels::keyboard::begin_text_editing(app).is_ok() {
        app.ui.status = tl!("Type your words now, in the picture").to_string();
    }
}
