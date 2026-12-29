//! The Text Studio panel: ready-made animated titles, the words and their font, colours and themes,
//! and movement, in four tabs.
//!
//! One click on a card adds a title at the playhead, or restyles the selected one with its own
//! words. Everything runs `text.*` and `graphics.*` commands (`filmcraft_engine::text_studio`), a
//! drag of a slider being one undo step. With characters selected in the Program monitor's text
//! editor, the controls that can be set per character change only those, as in Properties.
//! Automation ids: `textStudio.tab.<styles|text|colour|animate>`, `textStudio.style.<id>`,
//! `textStudio.theme.<id>`, `textStudio.font.<family>`, `textStudio.move.<n>`, `textStudio.<control>`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use craft::behavior::{DisplayOrder, EditEvent, ItemSource, SelectionChange};
use craft::theme::Srgba;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, CollectionEvent, LabelScheme, Pad, Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldDecimals, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::sections::Panel;
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use craft::ui::text::{FieldLook, TextField};
use craft::ui::tile_grid::ColumnRule;
use egui::Rect;
use filmcraft_engine::text_studio as studio;
use filmcraft_project::graphic::{TEXT_LAYER, layer_indices};
use filmcraft_project::text_theme::TextTheme;
use filmcraft_project::{ClipId, HexColor, TrackItem};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::dock::PanelKind;
use crate::panels::graphics::{Ctx, property_section, section_rows, selected_graphic};

mod animate;
mod colour;
mod previews;
mod styles;
mod words;

use previews::Previews;

const TABS: [&str; 4] = ["styles", "text", "colour", "animate"];

/// What the inline name field names.
#[derive(Clone, PartialEq)]
enum Naming {
    Style,
    Rename(String),
}

/// The panel's state between frames.
pub struct TextStudio {
    tab: usize,
    search: String,
    /// "" for every section.
    section: String,
    starred: bool,
    mood: usize,
    /// In, Out, Keep Moving or Highlight.
    side: usize,
    colours: [Srgba; 2],
    /// A theme of the user's own while one of its controls is dragged.
    draft: Option<TextTheme>,
    /// The fonts, themes and movements show all of their cards, not only two rows.
    all: [bool; 3],
    naming: Option<(Naming, String)>,
    library: Library,
    previews: Previews,
    /// The selection last seen, to bring the panel forward when a title joins it.
    followed: Vec<ClipId>,
}

impl Default for TextStudio {
    fn default() -> Self {
        Self {
            tab: 0,
            search: String::new(),
            section: String::new(),
            starred: false,
            mood: 0,
            side: 0,
            colours: [Srgba::rgb(0.95, 0.42, 0.24), Srgba::rgb(0.98, 0.8, 0.35)],
            draft: None,
            all: [false; 3],
            naming: None,
            library: Library::default(),
            previews: Previews::default(),
            followed: Vec::new(),
        }
    }
}

type Stamp = Option<(PathBuf, [Option<SystemTime>; 3])>;

/// The styles and themes as last read, and the state of their files then.
#[derive(Default)]
struct Library {
    read: Option<Stamp>,
    styles: Vec<studio::Style>,
    themes: Vec<TextTheme>,
    prefs: studio::Prefs,
}

impl Library {
    fn refresh(&mut self, app: &FilmcraftApp) {
        let stamp = studio::folder(&app.session).map(|dir| {
            let changed = studio::watched(&dir).map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
            (dir, changed)
        });
        if self.read.as_ref() != Some(&stamp) {
            self.styles = studio::styles(&app.session);
            self.themes = studio::themes(&app.session);
            self.prefs = studio::prefs(&app.session);
            self.read = Some(stamp);
        }
    }

    fn theme(&self) -> Option<&TextTheme> {
        let named = |id: &str| self.themes.iter().find(|t| t.id == id);
        named(&self.prefs.theme).or_else(|| named(filmcraft_project::text_theme::DEFAULT_THEME)).or(self.themes.first())
    }
}

struct Tabs;
impl DisplayOrder<usize> for Tabs {
    fn len(&self) -> usize {
        TABS.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
}
impl ItemSource<usize> for Tabs {}

/// The title being edited: its clip and the layer of words the controls act on.
struct Title {
    clip: ClipId,
    item: TrackItem,
    layer: usize,
    /// The clips a change goes to.
    group: Vec<u64>,
}

impl Title {
    fn of(app: &FilmcraftApp) -> Option<Title> {
        let (clip, item) = selected_graphic(app)?;
        let layers = layer_indices(&item.effects);
        let words = |l: &usize| layers.get(*l).is_some_and(|i| item.effects[*i].effect == TEXT_LAYER);
        let layer = app.session.state.graphic_layers.first().copied().filter(words).or_else(|| (0..layers.len()).find(words))?;
        let group = crate::panels::graphics::property_targets(app, clip, &item, layer);
        Some(Title { clip, item, layer, group })
    }

    /// The layers that hold words, with a name for each.
    fn rows(&self) -> Vec<(usize, String)> {
        let link = self.item.graphic.as_ref().and_then(|m| m.template.as_ref());
        layer_indices(&self.item.effects)
            .iter()
            .enumerate()
            .filter(|(_, i)| self.item.effects[**i].effect == TEXT_LAYER)
            .map(|(l, i)| {
                let e = &self.item.effects[*i];
                let uid = filmcraft_project::gtemplate::layer_uid(e);
                let named = link.and_then(|link| link.controls.iter().find(|c| c.layer == uid && c.param == "text"));
                let name = named.map_or_else(|| filmcraft_project::graphic::layer_display_name(e, l), |c| crate::i18n::t(&c.name).to_string());
                (l, name.chars().take(18).collect())
            })
            .collect()
    }

    /// Set `props` on the title's layer in one step.
    fn set(&self, app: &mut FilmcraftApp, props: Value) {
        run(app, "graphics.set", json!({"clips": self.group, "layer": self.layer, "props": props}));
    }
}

/// Play the title once: all of it, or only what `side` of the Animate tab changes. The playhead then
/// rests where the words can be read.
fn play_once(app: &mut FilmcraftApp, side: Option<usize>) {
    let Some(title) = Title::of(app) else { return };
    let it = &title.item;
    let layer = layer_indices(&it.effects)[title.layer];
    let seconds = |id: &str| it.effects[layer].param(id).and_then(|p| p.value.as_f64()).unwrap_or(0.7);
    let after = |s: f64| Tick::from_seconds_f64(s);
    let rest = studio::settled(it);
    let (from, to) = match side {
        Some(0) => (it.start, it.start + after(seconds("in_time") + 0.6)),
        Some(1) => (it.end() - after(seconds("out_time") + 0.6), it.end()),
        Some(2) => (rest, rest + after(3.0)),
        _ => (it.start, it.end()),
    };
    let rate = app.session.sequence_rate();
    app.session.set_playhead(rate.snap_nearest(from.max(it.start)));
    app.play(1.0);
    app.playback.stop_at = Some(to.min(it.end()));
    app.playback.rest_at = Some(rate.snap_nearest(rest));
}

fn run(app: &mut FilmcraftApp, command: &str, params: Value) -> Option<Value> {
    match app.session.execute(command, params) {
        Ok(v) => Some(v),
        Err(e) => {
            app.ui.status = e.to_string();
            None
        }
    }
}

fn hex(c: Srgba) -> HexColor {
    let [r, g, b, _] = c.to_rgba().0;
    HexColor([r, g, b])
}

/// A slider over a number of the layer, in units people read.
struct Knob {
    id: &'static str,
    /// What the slider spans, and what may be typed.
    range: (f64, f64),
    typed: (f64, f64),
    reset: f64,
    decimals: usize,
    /// What values are rounded to; 0 for the decimals shown.
    step: f64,
    unit: &'static str,
    /// The stored value of one shown unit.
    scale: f64,
}

impl Knob {
    fn new(id: &'static str, range: (f64, f64), reset: f64, unit: &'static str) -> Knob {
        Knob { id, range, typed: range, reset, decimals: 0, step: 0.0, unit, scale: 1.0 }
    }
    fn typed(self, from: f64, to: f64) -> Knob {
        Knob { typed: (from, to), ..self }
    }
    fn decimals(self, decimals: usize) -> Knob {
        Knob { decimals, ..self }
    }
    fn step(self, step: f64) -> Knob {
        Knob { step, ..self }
    }
    fn scale(self, scale: f64) -> Knob {
        Knob { scale: if scale.is_finite() && scale != 0.0 { scale } else { 1.0 }, ..self }
    }

    fn show(&self, ui: &mut egui::Ui, cx: &mut Ctx<'_>, label: &str) {
        let (scale, value) = (self.scale, cx.value(self.id).as_f64().unwrap_or(0.0));
        for event in self.slide(ui, label, value / scale) {
            cx.edit(self.id, event.map(|v| json!(v * scale)), json!(value));
        }
    }

    /// The labelled slider with its number; its edits are rounded. The slider itself gets the value it
    /// last gave, not the rounded one: another value would end the drag, as a change by the app.
    fn slide(&self, ui: &mut egui::Ui, label: &str, value: f64) -> Vec<EditEvent<f64>> {
        let factor = if self.step > 0.0 { 1.0 / self.step } else { 10f64.powi(self.decimals as i32) };
        let round = move |v: f64| (v * factor).round() / factor;
        let key = egui::Id::unique(("text-studio-slider", self.id));
        let value = round(value);
        let given = ui.data(|d| d.get_temp::<f64>(key)).filter(|v| round(*v) == value).unwrap_or(value);
        let out = Field::new(label.to_string()).show(ui, |ui, _| {
            SliderField::new(label.to_string(), Bind::given(given).reset(self.reset), self.range.0..=self.range.1)
                .layout(SliderFieldLayout::Inline)
                .numeric_range(self.typed.0..=self.typed.1)
                .typed_decimals(self.decimals)
                .field_look(FieldLook::Inline)
                .field_decimals(FieldDecimals::Fixed(self.decimals))
                .field_sizing(Sizing::Content)
                .unit(self.unit.to_string())
                .automation_key(format!("textStudio.{}", self.id))
                .show(ui)
        });
        let events = out.inner.map(|out| out.edit.events).unwrap_or_default();
        if let Some(last) = events.iter().rev().find_map(|event| event.value().copied()) {
            ui.data_mut(|d| d.insert_temp(key, last));
        }
        events.into_iter().map(|event| event.map(round)).collect()
    }
}

/// A folding part of a tab; it stays as the user left it.
fn part(app: &mut FilmcraftApp, ui: &mut egui::Ui, key: &str, title: &str, mut body: impl FnMut(&mut FilmcraftApp, &mut egui::Ui)) {
    let stored = format!("text-studio:{key}");
    let mut open = !app.ui.collapsed_fx.contains(&stored);
    property_section(title.to_string())
        .automation_key(format!("textStudio.section.{key}"))
        .open(Bind::bound(&mut open))
        .show(ui, |ui, _| section_rows(ui, |ui| body(app, ui)));
    if open {
        app.ui.collapsed_fx.retain(|item| item != &stored);
    } else if !app.ui.collapsed_fx.contains(&stored) {
        app.ui.collapsed_fx.push(stored);
    }
}

/// The scrolling body of tab `key` with one column of labels.
fn page(ui: &mut egui::Ui, key: &str, mut body: impl FnMut(&mut egui::Ui)) {
    Stack::new().id_salt(("text-studio", key)).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        FieldGroup::new(tl!("Text Studio")).labels(LabelScheme::Inspector).show(ui, |ui, _| body(ui));
    });
}

/// What a tab shows with no title selected; whether its button was pressed.
fn nothing(ui: &mut egui::Ui, message: &str) -> bool {
    let mut add = false;
    Stack::new().fill_width().pad(Pad::Roomy).show(ui, |ui, _| {
        Text::new(message.to_string()).shade(Shade::Muted).show(ui);
        add = Button::new(tl!("Add a Title")).automation_key("textStudio.addTitle").show(ui).clicked();
    });
    add
}

/// The name field shown while something is being named.
fn name_row(state: &mut TextStudio, app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let Some((what, mut name)) = state.naming.take() else { return };
    let (mut save, mut cancel) = (false, false);
    Row::new().fill_width().show(ui, |ui, _| {
        TextField::new(tl!("Name"), Bind::bound(&mut name)).placeholder(tl!("Name")).sizing(Sizing::FillWidth).automation_key("textStudio.name").show(ui);
        save = Button::new(tl!("Save")).enabled(!name.trim().is_empty()).automation_key("textStudio.name.save").show(ui).clicked();
        cancel = Button::new(tl!("Cancel")).automation_key("textStudio.name.cancel").show(ui).clicked();
    });
    if save {
        let done = match &what {
            Naming::Style => run(app, "text.saveStyle", json!({"name": name})),
            Naming::Rename(id) => run(app, "text.renameTheme", json!({"theme": id, "name": name})),
        };
        if done.is_some() {
            app.ui.status = tlf!("Saved “{name}”", name = name.trim());
            if what == Naming::Style {
                state.section = studio::MINE.to_string();
                state.tab = 0;
            }
            return;
        }
    }
    if !cancel {
        state.naming = Some((what, name));
    }
}

/// How a gallery of cards about `card` wide is laid out: its columns, how many cards show (two rows,
/// more when the current one is further down, or all), and whether some can be folded away.
fn few(ui: &egui::Ui, card: f32, cards: usize, current: Option<usize>, all: bool) -> (ColumnRule, usize, bool) {
    const GAP: f32 = 12.0;
    let columns = ((ui.available_width() + GAP) / (card + GAP)).floor().max(1.0) as usize;
    let rows = current.map_or(2, |at| at / columns + 1).max(2);
    let folded = (rows * columns).min(cards);
    (ColumnRule::Exactly(columns), if all { cards } else { folded }, folded < cards)
}

/// The button that opens and closes such a gallery.
fn more(ui: &mut egui::Ui, key: &str, cards: usize, folds: bool, all: &mut bool) {
    if !folds {
        return;
    }
    let label = if *all { tl!("Show Fewer").to_string() } else { tlf!("Show All {n}", n = cards) };
    if Button::new(label).automation_key(format!("textStudio.more.{key}")).show(ui).clicked() {
        *all = !*all;
    }
}

/// The frame the cards are laid out for: the sequence's, or a Reel's.
fn canvas(app: &FilmcraftApp) -> (u32, u32) {
    app.session.active_sequence().map_or((1080, 1920), |q| (q.settings.width, q.settings.height))
}

/// The tile the pointer is on, told by the tiles as they are drawn.
fn under() -> Rc<Cell<Option<usize>>> {
    Rc::new(Cell::new(None))
}

/// How many cards have their picture, and whether one moves (tests).
pub fn previews(app: &FilmcraftApp) -> (usize, bool) {
    app.text_studio.previews.made()
}

/// In the Reels workspace a title that joins the selection brings the panel forward, unless another
/// editor of titles is in front.
pub(crate) fn follow_selection(app: &mut FilmcraftApp) {
    use crate::dock::LayoutExt as _;
    if app.session.state.selection == app.text_studio.followed {
        return;
    }
    app.text_studio.followed.clone_from(&app.session.state.selection);
    let dock = &app.ui.dock;
    let busy = [PanelKind::TextStudio, PanelKind::Properties, PanelKind::EffectControls, PanelKind::EssentialGraphics];
    let away = app.ui.workspace == "Reels" && dock.is_docked(PanelKind::TextStudio) && !busy.iter().any(|p| dock.is_visible(*p));
    if away && selected_graphic(app).is_some() {
        let focused = app.ui.focused;
        app.show_panel(PanelKind::TextStudio);
        app.ui.focused = focused;
        app.text_studio.tab = 1;
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let mut state = std::mem::take(&mut app.text_studio);
    state.library.refresh(app);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("text-studio"));
    Panel::new(tl!("Text Studio").to_string()).show(&mut child, |ui, _| {
        let strip = TabStrip::new(tl!("Text Studio").to_string()).kind(TabKind::Text).width(craft::ui::tabs::TabWidth::Even);
        let shown = state.tab;
        let tabs = craft::ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(craft::ui::tabs::TextTabLook::Accent);
            },
            |ui| {
                strip.shown(shown).show_items(ui, &Tabs, &mut |at, _| {
                    let label = [tl!("Styles"), tl!("Text"), tl!("Colour"), tl!("Animate")][*at];
                    Tab::new(label.to_string()).automation_key(format!("textStudio.tab.{}", TABS[*at]))
                })
            },
        );
        for event in tabs.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(at) = keys.last()
            {
                state.tab = *at;
                state.naming = None;
            }
        }
        name_row(&mut state, app, ui);
        match state.tab {
            0 => styles::show(&mut state, app, ui),
            1 => words::show(&mut state, app, ui),
            2 => colour::show(&mut state, app, ui),
            _ => animate::show(&mut state, app, ui),
        }
    });
    app.text_studio = state;
}
