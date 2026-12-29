//! The Animate tab: how the words come in, go out, keep moving and light up.

use craft::behavior::keyed;
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::tile_grid::{CardText, Tile, TileGrid};
use filmcraft_engine::text_studio::demo;
use filmcraft_project::ParamValue;
use filmcraft_project::text_motion::{BY_OPTS, EASE_OPTS, HIGHLIGHT_OPTS, LOOP_OPTS, MOVE_OPTS, ORDER_OPTS};
use serde_json::{Value, json};

use super::colour::colour_row;
use super::previews::{Card, Picture, dusk, hash_of};
use super::{Knob, TextStudio, Title, few, more, nothing, page, part, play_once, run, styles, under};
use crate::FilmcraftApp;
use crate::panels::graphics::Ctx;

const SHAPE: f32 = 1.6;
const CUSTOM: u32 = 16;

type Props = Vec<(&'static str, ParamValue)>;

fn choice(v: u32) -> ParamValue {
    ParamValue::Choice(v)
}

/// The settings that make movement `kind` look its best: moved by, seconds, one by one, feel.
fn best(kind: u32) -> (u32, f64, f64, u32) {
    const LETTER: u32 = 0;
    const WORD: u32 = 1;
    const ALL: u32 = 3;
    match kind {
        1 => (LETTER, 0.8, 60.0, 2),
        3 => (WORD, 0.8, 60.0, 4),
        4 | 5 => (WORD, 0.7, 50.0, 1),
        6 | 7 => (LETTER, 0.9, 70.0, 0),
        8 => (WORD, 0.6, 60.0, 3),
        9 => (WORD, 0.5, 50.0, 1),
        10 => (LETTER, 1.2, 60.0, 2),
        11 => (LETTER, 1.0, 100.0, 5),
        12 => (LETTER, 0.9, 60.0, 3),
        13 => (ALL, 1.4, 0.0, 2),
        14 => (LETTER, 0.7, 60.0, 3),
        15 => (LETTER, 1.3, 30.0, 0),
        _ => (WORD, 0.7, 60.0, 0),
    }
}

/// What a click on tile `kind` of `side` sets.
fn preset(side: usize, kind: u32) -> Props {
    let (by, seconds, spread, ease) = best(kind);
    match side {
        0 if kind == 0 => vec![("in_move", choice(0))],
        0 => vec![
            ("in_move", choice(kind)),
            ("in_by", choice(by)),
            ("in_time", ParamValue::Float(seconds)),
            ("in_spread", ParamValue::Float(spread)),
            ("in_ease", choice(ease)),
            ("in_amount", ParamValue::Float(100.0)),
        ],
        1 if kind == 0 => vec![("out_move", choice(0))],
        1 => vec![
            ("out_move", choice(kind)),
            ("out_by", choice(by)),
            ("out_time", ParamValue::Float((seconds * 6.0).round() / 10.0)),
            ("out_spread", ParamValue::Float(spread)),
            // a spring or a bounce belongs to an arrival
            ("out_ease", choice(if ease == 3 || ease == 4 { 0 } else { ease })),
            ("out_amount", ParamValue::Float(100.0)),
        ],
        2 => {
            let (by, speed) = [(0, 0.5), (1, 0.4), (0, 0.8), (3, 0.9), (0, 0.5), (1, 0.6), (0, 0.4)].get(kind as usize).copied().unwrap_or((0, 0.5));
            let whole = [("loop_by", choice(by)), ("loop_speed", ParamValue::Float(speed)), ("loop_amount", ParamValue::Float(100.0))];
            [("loop_move", choice(kind))].into_iter().chain(whole.into_iter().filter(|_| kind > 0)).collect()
        }
        _ => vec![("highlight", choice(kind))],
    }
}

fn to_json(v: &ParamValue) -> Value {
    match v {
        ParamValue::Choice(c) => json!(c),
        v => json!(v.as_f64()),
    }
}

/// The words of a demo, its settings, its length and the moment of its still.
fn scene(side: usize, kind: u32) -> (&'static str, Props, f64, f64) {
    let mut props = preset(side, kind);
    let seconds = best(kind).1;
    if kind == CUSTOM && side < 2 {
        props.extend([("custom_offset", ParamValue::Vec2(filmcraft_geom::Vec2::new(-60.0, 60.0))), ("custom_rotation", ParamValue::Float(-20.0))]);
    }
    match side {
        0 => ("Hello", props, seconds + 1.0, if kind == 0 { 1.0 } else { seconds * 0.42 }),
        1 => ("Hello", props, seconds * 0.6 + 1.0, if kind == 0 { 0.5 } else { 1.0 + seconds * 0.3 }),
        2 => ("Hello", props, 3.0, 0.45),
        _ => ("One two", props, 1.8, 0.3),
    }
}

pub(super) fn show(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let Some(title) = Title::of(app) else {
        if nothing(ui, tl!("Select a title to make it move, or start with a new one.")) {
            styles::add(app, "title-reveal", true);
        }
        return;
    };
    let (mut copy, mut paste, mut preview) = (false, false, false);
    Row::new().fill_width().show(ui, |ui, _| {
        preview = Button::new(tl!("Preview"))
            .icon(craft::ui::primitives::IconSpec::svg(craft::behavior::IconId::new("play_filled")))
            .tooltip(tl!("Play this title once"))
            .automation_key("textStudio.preview")
            .show(ui)
            .clicked();
        copy = Button::new(tl!("Copy Movement")).automation_key("textStudio.copyAnimation").show(ui).clicked();
        paste = Button::new(tl!("Paste Movement")).enabled(app.session.text_animation.is_some()).automation_key("textStudio.pasteAnimation").show(ui).clicked();
    });
    let sides = [tl!("In"), tl!("Out"), tl!("Keep Moving"), tl!("Highlight")];
    let entries: Vec<_> = sides.iter().enumerate().map(|(i, name)| Entry::new(i, name.to_string()).key(i.to_string())).collect();
    crate::inspector::segmented(ui, Segmented::new(tl!("Movement"), Bind::bound(&mut state.side), &entries).sizing(Sizing::FillWidth).automation_key("textStudio.side"));

    let side = state.side.min(3);
    page(ui, "animate", |ui| {
        let Some(mut cx) = Ctx::of(app, title.clip, &title.item, title.layer) else { return };
        let param = ["in_move", "out_move", "loop_move", "highlight"][side];
        let current = match cx.value(param) {
            ParamValue::Choice(c) => c,
            _ => 0,
        };
        let picked = tiles(state, app, ui, side, current);
        if current > 0 {
            part(app, ui, ["in", "out", "keep", "lit"][side], tl!("Fine-tune"), |_, ui| match side {
                0 => tune(ui, &mut cx, &IN, current),
                1 => tune(ui, &mut cx, &OUT, current),
                2 => {
                    pick(ui, &mut cx, tl!("Move By"), "loop_by", BY_OPTS);
                    Knob::new("loop_speed", (0.05, 3.0), 0.5, "").typed(0.05, 10.0).decimals(2).show(ui, &mut cx, tl!("Speed"));
                    Knob::new("loop_amount", (0.0, 300.0), 100.0, " %").show(ui, &mut cx, tl!("Strength"));
                    Knob::new("loop_spread", (0.0, 100.0), 50.0, " %").show(ui, &mut cx, tl!("One After Another"));
                }
                _ => {
                    colour_row(ui, &mut cx, tl!("Colour"), "highlight_color");
                    Text::new(tl!("The light walks over the words while the title stands.")).shade(Shade::Muted).show(ui);
                }
            });
        }
        cx.run(app, &title.group);
        if let Some(kind) = picked {
            let props: serde_json::Map<String, Value> = preset(side, kind).iter().map(|(id, v)| (id.to_string(), to_json(v))).collect();
            title.set(app, Value::Object(props));
            if kind > 0 {
                play_once(app, Some(side));
            }
        }
    });

    if copy && run(app, "text.copyAnimation", json!({"clip": title.clip.0, "layer": title.layer})).is_some() {
        app.ui.status = tl!("Movement copied. Select another title and paste it.").to_string();
    }
    if paste {
        run(app, "text.pasteAnimation", json!({}));
    }
    if preview {
        play_once(app, None);
    }
}

/// The movements to pick from, the one under the pointer moving; the one clicked.
fn tiles(state: &mut TextStudio, app: &FilmcraftApp, ui: &mut egui::Ui, side: usize, current: u32) -> Option<u32> {
    let names: Vec<(u32, &str)> = [MOVE_OPTS, MOVE_OPTS, LOOP_OPTS, HIGHLIGHT_OPTS][side].iter().enumerate().map(|(i, n)| (i as u32, *n)).collect();
    let (columns, shown, folds) = few(ui, if names.len() > 10 { 98.0 } else { 120.0 }, names.len(), Some(current as usize), state.all[2]);
    let grid = TileGrid::new(tl!("Movements"))
        .automation_key("textStudio.moves")
        .aspect(SHAPE)
        .column_rule(columns)
        .card()
        .card_text(CardText::Library)
        .card_mark(craft::ui::tile_grid::CardMark::Card)
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(Some(current));
    let source = keyed(&names[..shown], |(i, _)| *i);
    let (over, previews) = (under(), &state.previews);
    let (cards, since) = (crate::cards::Cards::default(), crate::retouch::Since::now(ui));
    let mut visible = Vec::new();
    let out = grid.show_items(ui, &source, &mut |kind, cx| {
        visible.push(cx.at);
        let name = crate::i18n::t(names[cx.at].1).to_string();
        let tile = Tile::new(name.clone()).automation_key(format!("textStudio.move.{kind}")).tooltip(name);
        previews.face(tile, &format!("move:{side}:{kind}"), cx.at, SHAPE, &over, &cards)
    });
    cards.finish(ui, since, "moves", None);
    more(ui, "moves", names.len(), folds, &mut state.all[2]);
    if let Some(theme) = state.library.theme().cloned() {
        let (ctx, playing) = (ui.ctx().clone(), app.playback.playing);
        let look = hash_of((serde_json::to_string(&theme).unwrap_or_default(), filmcraft_text::fonts::generation()));
        let mut moving = None;
        for at in visible {
            let kind = at as u32;
            let card = || {
                let theme = theme.clone();
                let make = move || {
                    let (words, props, seconds, still) = scene(side, kind);
                    Some(Picture { sample: demo(&theme, words, &props, seconds)?, ground: Some(dusk(&theme)), still, margin: 0.14 })
                };
                Card { id: format!("move:{side}:{kind}"), key: look, size: (240, 150), make: Box::new(make) }
            };
            if over.get() == Some(at) {
                moving = Some(card());
            }
            state.previews.still(&ctx, playing, card());
        }
        state.previews.play(&ctx, playing, moving);
    }
    out.response.events.into_iter().filter_map(|event| if let CollectionEvent::Activate(kind) = event { Some(kind) } else { None }).last()
}

/// The parameters of coming in or going out: by, seconds, one by one, order, feel, strength.
type Side = [&'static str; 6];
const IN: Side = ["in_by", "in_time", "in_spread", "in_order", "in_ease", "in_amount"];
const OUT: Side = ["out_by", "out_time", "out_spread", "out_order", "out_ease", "out_amount"];

fn pick(ui: &mut egui::Ui, cx: &mut Ctx<'_>, label: &str, id: &str, names: &[&str]) {
    craft::ui::form::Field::new(label.to_string()).show(ui, |ui, _| cx.choice(ui, id, label, names));
}

fn tune(ui: &mut egui::Ui, cx: &mut Ctx<'_>, [by, time, spread, order, feel, amount]: &Side, kind: u32) {
    pick(ui, cx, tl!("Move By"), by, BY_OPTS);
    Knob::new(time, (0.1, 3.0), 0.7, " s").typed(0.05, 10.0).decimals(2).show(ui, cx, tl!("Seconds"));
    Knob::new(spread, (0.0, 100.0), 60.0, " %").show(ui, cx, tl!("One After Another"));
    pick(ui, cx, tl!("Order"), order, ORDER_OPTS);
    pick(ui, cx, tl!("Feel"), feel, EASE_OPTS);
    // these two have nothing to be strong about
    if kind != 1 && kind != 11 {
        Knob::new(amount, (0.0, 300.0), 100.0, " %").show(ui, cx, tl!("Strength"));
    }
    if kind != CUSTOM {
        return;
    }
    let at = cx.value("custom_offset").as_vec2().unwrap_or_default();
    for (axis, label, now) in [("custom_x", tl!("From the Side"), at.x), ("custom_y", tl!("From Above or Below"), at.y)] {
        for event in Knob::new(axis, (-300.0, 300.0), 0.0, " %").typed(-5000.0, 5000.0).slide(ui, label, now) {
            let point = move |v: f64| if axis == "custom_x" { json!([v, at.y]) } else { json!([at.x, v]) };
            cx.edit("custom_offset", event.map(point), json!([at.x, at.y]));
        }
    }
    Knob::new("custom_scale", (0.0, 300.0), 100.0, " %").typed(0.0, 1000.0).show(ui, cx, tl!("Start Size"));
    Knob::new("custom_rotation", (-180.0, 180.0), 0.0, "°").typed(-720.0, 720.0).show(ui, cx, tl!("Start Turn"));
    Knob::new("custom_opacity", (0.0, 100.0), 0.0, " %").show(ui, cx, tl!("Start Opacity"));
    Knob::new("custom_blur", (0.0, 100.0), 0.0, " %").show(ui, cx, tl!("Start Blur"));
    Knob::new("custom_spacing", (-100.0, 400.0), 0.0, " %").show(ui, cx, tl!("Start Letter Spacing"));
}
