//! The Text tab: the words, their font and their spacing.

use craft::behavior::{IconId, keyed};
use craft::font_catalog::Catalog;
use craft::font_manager::picker::FontPicker;
use craft::theme::ControlSize;
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::Segmented;
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::primitives::IconSpec;
use craft::ui::style::GlyphRole;
use craft::ui::text::TextField;
use craft::ui::tile_grid::{CardText, Tile, TileGrid};
use filmcraft_engine::text_studio::font_card;
use filmcraft_project::{HexColor, ParamValue};
use filmcraft_text::fonts::{BUNDLED, Face, MOODS, resolve, resolve_at};
use serde_json::{Value, json};

use super::previews::{Card, Picture, hash_of};
use super::{Knob, TextStudio, Title, few, more, nothing, page, part, run, styles, under};
use crate::FilmcraftApp;
use crate::panels::graphics::Ctx;

const SHAPE: f32 = 3.0;

fn text(cx: &Ctx<'_>, id: &str) -> String {
    match cx.value(id) {
        ParamValue::Text(t) => t,
        _ => String::new(),
    }
}

fn face(family: &str, style: &str) -> std::sync::Arc<Face> {
    filmcraft_text::fonts::face(resolve(family, style).face)
}

pub(super) fn show(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let Some(title) = Title::of(app) else {
        if nothing(ui, tl!("Select a title to change its words, or start with a new one.")) {
            styles::add(app, "title-reveal", true);
        }
        return;
    };
    let mut layer = title.layer;
    page(ui, "text", |ui| {
        let Some(mut cx) = Ctx::of(app, title.clip, &title.item, title.layer) else { return };
        let rows = title.rows();
        if rows.len() > 1 {
            let entries: Vec<_> = rows.iter().map(|(l, name)| Entry::new(*l, name.clone()).key(l.to_string())).collect();
            crate::inspector::segmented(ui, Segmented::new(tl!("Line"), Bind::bound(&mut layer), &entries).automation_key("textStudio.layer"));
        }
        let words = text(&cx, "text");
        let out = TextField::new(tl!("Your Words"), Bind::given(words.clone()))
            .lines(2)
            .max_lines(8)
            .placeholder(tl!("Your words"))
            .sizing(Sizing::FillWidth)
            .automation_key("textStudio.words")
            .show(ui);
        for event in out.events {
            let value = event.value().cloned().unwrap_or_else(|| words.clone());
            let params = json!({"clip": title.clip.0, "layer": title.layer, "text": value});
            cx.edits.push((event.map(Value::from), "graphics.setText".into(), params));
        }

        let family = text(&cx, "font");
        let style = text(&cx, "font_style");
        let mut picked = None;
        part(app, ui, "look", tl!("Look"), |_, ui| {
            Field::new(tl!("Font")).show(ui, |ui, _| {
                let out = FontPicker::new(tl!("Font"), Bind::given(family.clone()), Catalog::global()).automation_key("textStudio.font").show(ui);
                for event in out.edit.events {
                    cx.edit("font", event.map(Value::from), json!(family));
                }
            });
            look(ui, &mut cx, &family, &face(&family, &style));
        });
        part(app, ui, "spacing", tl!("Spacing"), |_, ui| {
            let size = cx.value("size").as_f64().unwrap_or(100.0).max(1.0);
            // stored in thousandths of the letter size
            Knob::new("tracking", (-15.0, 60.0), 0.0, " %").typed(-100.0, 1000.0).decimals(1).scale(10.0).show(ui, &mut cx, tl!("Letter Spacing"));
            Knob::new("word_spacing", (-20.0, 150.0), 0.0, " %").typed(-100.0, 1000.0).scale(10.0).show(ui, &mut cx, tl!("Word Spacing"));
            Knob::new("leading", (-40.0, 120.0), 0.0, " %").typed(-200.0, 400.0).scale(size / 100.0).show(ui, &mut cx, tl!("Line Spacing"));
            Knob::new("paragraph_spacing", (0.0, 200.0), 0.0, " %").typed(-200.0, 400.0).scale(size / 100.0).show(ui, &mut cx, tl!("Paragraph Spacing"));
            cx.check(ui, "balance", tl!("Even Lines"));
        });
        if cx.flag("underline") {
            part(app, ui, "underline", tl!("Underline"), |_, ui| {
                Knob::new("underline_size", (20.0, 500.0), 100.0, " %").typed(0.0, 2000.0).show(ui, &mut cx, tl!("Thickness"));
                Knob::new("underline_offset", (-50.0, 50.0), 0.0, " %").typed(-500.0, 500.0).show(ui, &mut cx, tl!("Distance"));
            });
        }
        part(app, ui, "font", tl!("Fonts by Mood"), |app, ui| fonts(state, app, ui, &family, &mut picked));
        let font = picked.map(|family: &str| {
            // the old font's style may be missing in this one
            let regular = filmcraft_text::families().into_iter().any(|(f, styles)| f == family && styles.iter().any(|s| s == "Regular"));
            let (command, params) = cx.set("font", json!(family));
            (command, params, if regular { json!({"font": family, "font_style": "Regular"}) } else { json!({"font": family}) })
        });
        cx.run(app, &title.group);
        match font {
            Some((command, params, _)) if command == "graphics.setCharStyle" => {
                run(app, &command, params);
            }
            Some((_, _, props)) => title.set(app, props),
            None => {}
        }
    });
    if layer != title.layer {
        run(app, "graphics.selectLayer", json!({"clip": title.clip.0, "layers": [layer]}));
    }
}

/// The bundled families of one mood, each in its own letters.
fn fonts(state: &mut TextStudio, app: &FilmcraftApp, ui: &mut egui::Ui, current: &str, picked: &mut Option<&'static str>) {
    let moods: Vec<_> = MOODS.iter().enumerate().map(|(i, m)| Entry::new(i, crate::i18n::t(m).to_string()).key(*m)).collect();
    crate::inspector::segmented(ui, Segmented::new(tl!("Mood"), Bind::bound(&mut state.mood), &moods).size(ControlSize::Sm).automation_key("textStudio.mood"));
    let mood = MOODS.get(state.mood).copied().unwrap_or(MOODS[0]);
    let fonts: Vec<_> = BUNDLED.iter().filter(|f| f.mood == mood).collect();
    let cards = fonts.len();
    let (columns, shown, folds) = few(ui, 120.0, cards, fonts.iter().position(|f| f.family == current), state.all[0]);
    let grid = TileGrid::new(tl!("Fonts"))
        .automation_key("textStudio.fonts")
        .aspect(SHAPE)
        .column_rule(columns)
        .card()
        .card_text(CardText::Library)
        .card_mark(craft::ui::tile_grid::CardMark::Card)
        .natural_height(true)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(Some(current.to_string()));
    let fonts = &fonts[..shown];
    let source = keyed(fonts, |f| f.family.to_string());
    let (over, previews) = (under(), &state.previews);
    let (faces, since) = (crate::cards::Cards::default(), crate::retouch::Since::now(ui));
    let mut visible = Vec::new();
    let out = grid.show_items(ui, &source, &mut |_, cx| {
        let font = fonts[cx.at];
        visible.push(cx.at);
        let tile = Tile::new(font.family).automation_key(format!("textStudio.font.{}", font.family));
        previews.face(tile, &format!("font:{}", font.family), cx.at, SHAPE, &over, &faces)
    });
    faces.finish(ui, since, "fonts", fonts.iter().position(|f| f.family == current), None);
    for event in out.response.events {
        if let CollectionEvent::Activate(family) = event {
            *picked = fonts.iter().map(|f| f.family).find(|f| *f == family);
        }
    }
    more(ui, "fonts", cards, folds, &mut state.all[0]);
    let ink = ui.visuals().strong_text_color();
    let ink = HexColor([ink.r(), ink.g(), ink.b()]);
    let ctx = ui.ctx().clone();
    for font in visible.into_iter().filter_map(|at| fonts.get(at).copied()) {
        let make = move || Some(Picture { sample: font_card(font.family, font.sample, ink)?, ground: None, still: 0.5, margin: 0.06 });
        let card = Card { id: format!("font:{}", font.family), key: hash_of(ink), size: (330, 110), make: Box::new(make) };
        state.previews.still(&ctx, app.playback.playing, card);
    }
}

/// The lightest and heaviest weight of a family: a variable font's range, else those of its fixed cuts.
fn weights(family: &str, face: &Face) -> Option<(u16, u16)> {
    let cut = |weight: f32| filmcraft_text::fonts::face(resolve_at(family, "Regular", weight, 100.0).face).info.weight;
    face.weight_range().or_else(|| Some((cut(100.0), cut(900.0))).filter(|(light, heavy)| light < heavy))
}

fn look(ui: &mut egui::Ui, cx: &mut Ctx<'_>, family: &str, face: &Face) {
    Knob::new("size", (20.0, 400.0), 100.0, "").typed(1.0, 2000.0).show(ui, cx, tl!("Size"));
    if let Some((light, heavy)) = weights(family, face) {
        // 0 leaves it to the font's style
        let weight = cx.value("weight").as_f64().filter(|w| *w > 0.0).unwrap_or_else(|| f64::from(face.info.weight));
        for event in Knob::new("weight", (f64::from(light), f64::from(heavy)), 400.0, "").step(10.0).slide(ui, tl!("Boldness"), weight) {
            cx.edit("weight", event.map(Value::from), json!(weight));
        }
    }
    let caps = cx.caps();
    Field::new(tl!("Style")).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            for (id, node, glyph, label, on, cap) in [
                ("faux_bold", "bold", "text_bold", tl!("Bold"), cx.flag("faux_bold"), 0),
                ("faux_italic", "italic", "text_italic", tl!("Slanted"), cx.flag("faux_italic"), 0),
                ("underline", "underline", "text_underline", tl!("Underline"), cx.flag("underline"), 0),
                ("strikethrough", "strikethrough", "text_strikethrough", tl!("Crossed Out"), cx.flag("strikethrough"), 0),
                ("caps", "caps", "text_all_caps", tl!("Capitals"), caps == 1, 1),
                ("caps", "smallCaps", "text_small_caps", tl!("Small Capitals"), caps == 2, 2),
            ] {
                let out = ToggleButton::new(label, Bind::given(on))
                    .icon(IconSpec::svg(IconId::new(glyph)))
                    .icon_only()
                    .glyphs(GlyphRole::Tool)
                    .automation_key(format!("textStudio.{node}"))
                    .show(ui);
                for event in out.edit.events {
                    match cap {
                        0 => cx.edit(id, event.map(Value::from), json!(on)),
                        _ => cx.edit(id, event.map(|v| json!(if v { cap } else { 0 })), json!(caps)),
                    }
                }
            }
        });
    });
    let align = match cx.value("align") {
        ParamValue::Choice(c) => c,
        _ => 0,
    };
    let entries =
        [(0u32, tl!("Left"), "align_left"), (1, tl!("Centre"), "align_center"), (2, tl!("Right"), "align_right"), (3, tl!("Fill the Line"), "align_justify")]
            .map(|(v, label, icon)| Entry::new(v, label).icon(IconId::new(icon)).key(v.to_string()));
    Field::new(tl!("Line Up")).show(ui, |ui, _| {
        let out = crate::inspector::segmented(ui, Segmented::new(tl!("Line Up"), Bind::given(align), &entries).size(ControlSize::Sm).automation_key("textStudio.align"));
        for event in out.events {
            cx.edit("align", event.map(Value::from), json!(align));
        }
    });
}
