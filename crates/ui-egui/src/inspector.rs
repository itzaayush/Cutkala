//! The one pattern of every inspector: a header that says what is being changed, sections that fold, and rows on one
//! grid: the name at the start, a slider in the middle, the number at the end.
//!
//! What rests recedes. A slider fills from its resting value, a number takes the accent only once it was changed,
//! and what is needed now and then (Reset, a keyframe's diamond) comes with the pointer or the keyboard.

use craft::behavior::{EditEvent, IconId, MotionKind};
use craft::theme::TypeRole;
use craft::ui::buttons::IconButton;
use craft::ui::choice::{Segmented, Switch};
use craft::ui::contract::{Bind, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, clicked};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::{Field, FieldDecimals, SliderField, SliderFieldLayout};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::runtime::env::{Env, with_env};
use craft::ui::sections::{HeaderStrength, Section};
use craft::ui::text::{NumberField, NumberLook};
use craft::ui::value_drag::{Slider, SliderFill, TrackFace};
use egui::{Id, Rect, Shape, Ui, vec2};
use filmcraft_project::{ItemKind, TrackItem, TrackKind};

use crate::FilmcraftApp;
use crate::kit::{Brush, Room, Weight, glide, ink};
use crate::retouch::{Since, fade};

/// How long what appears under the pointer takes.
const REVEAL: f32 = 110.0;
/// The header's picture.
const PICTURE: egui::Vec2 = vec2(56.0, 34.0);

// ------------------------------------------------------------------ appearing

/// Whether the pointer is over `rect` in `ui`, and nothing lies between.
pub(crate) fn over(ui: &Ui, rect: Rect) -> bool {
    let at = ui.input(|i| i.pointer.hover_pos());
    at.is_some_and(|p| rect.intersect(ui.clip_rect()).contains(p) && ui.ctx().layer_id_at(p).is_none_or(|layer| layer == ui.layer_id()))
}

/// Shows what was painted in `part` since `since` only while `shown`, the pointer is on `near`, or the keyboard is in
/// `part`; it comes and goes softly. Its places stay taken and can be reached all the time.
pub(crate) fn reveal(ui: &Ui, since: Since, id: Id, part: Rect, near: Rect, shown: bool) {
    let focused = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| part.expand(1.0).contains_rect(r.rect));
    let shown = shown || focused || over(ui, near);
    let there = glide(ui, id, if shown { 1.0_f32 } else { 0.0 }, REVEAL, MotionKind::Fade);
    if there < 1.0 {
        since.each(ui.ctx(), |_, shape| {
            let at = shape.visual_bounding_rect();
            if at.is_positive() && part.expand(1.0).contains(at.center()) {
                fade(shape, there);
            }
        });
    }
}

/// Gives the words painted in `part` since `since` the ink of a `changed` value, or of one at rest.
pub(crate) fn mark(ui: &Ui, since: Since, part: Rect, changed: bool) {
    let c = &Env::of(ui).tokens.tokens().color.clone();
    let (mut rest, mut changed_ink) = (ink(c.text.normal), ink(c.accent.text));
    if !changed {
        std::mem::swap(&mut rest, &mut changed_ink);
    }
    since.each(ui.ctx(), |_, shape| {
        if let Shape::Text(text) = shape
            && part.contains(shape_center(text))
        {
            let own = text.galley.job.sections.first().map(|s| s.format.color);
            if text.override_text_color == Some(rest) || text.fallback_color == rest || own == Some(rest) {
                text.override_text_color = Some(changed_ink);
            }
        }
    });
}

fn shape_center(text: &egui::epaint::TextShape) -> egui::Pos2 {
    text.visual_bounding_rect().center()
}

// ------------------------------------------------------------------ the header

/// What the header says under the clip's name.
fn kind_of(app: &FilmcraftApp, item: &TrackItem, kind: TrackKind) -> String {
    let what = match app.session.project.item(item.item).map(|p| &p.kind) {
        Some(ItemKind::Graphic { .. }) => tl!("Title"),
        Some(ItemKind::Sequence(_)) => tl!("Sequence"),
        Some(ItemKind::Media(_)) if kind == TrackKind::Audio => tl!("Sound"),
        Some(ItemKind::Media(m)) if m.info.kind == filmcraft_media::MediaKind::Still => tl!("Picture"),
        Some(ItemKind::Media(_)) => tl!("Video"),
        _ => tl!("Clip"),
    };
    let seconds = item.duration.seconds();
    let long = if seconds < 60.0 { tlf!("{n} s", n = format!("{seconds:.1}")) } else { format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60) };
    format!("{what} · {long}")
}

/// The header of an inspector of `item`: its picture edged with its colour, its name, what it is and how long, and
/// `tools` at the end.
pub(crate) fn header(app: &mut FilmcraftApp, ui: &mut Ui, item: &TrackItem, kind: TrackKind, mut tools: impl FnMut(&mut FilmcraftApp, &mut Ui)) {
    let about = kind_of(app, item, kind);
    let [r, g, b] = app.session.prefs.labels.rgb(item.label);
    let color = egui::Color32::from_rgb(r, g, b);
    let at = item.source_time_at(item.start + filmcraft_time::Tick(item.duration.0 / 3));
    let texture = if kind == TrackKind::Video { app.thumbnail(ui.ctx(), item.item, at, 160) } else { None };
    Row::new().fill_width().align(craft::ui::layout::RowAlign::SpaceBetween).show(ui, |ui, _| {
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            let place = Room::new(PICTURE).show(ui).rect;
            let brush = Brush::new(ui);
            brush.fill(place, 5.0, color);
            match texture {
                Some((id, size)) => {
                    let inner = Rect::from_min_max(place.min + vec2(3.0, 0.0), place.max);
                    let scale = (inner.width() / size.x.max(1.0)).max(inner.height() / size.y.max(1.0));
                    let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), inner.size() / (size * scale));
                    let corners = egui::CornerRadius { nw: 1, sw: 1, ne: 5, se: 5 };
                    brush.painter.add(egui::epaint::RectShape::filled(inner, corners, egui::Color32::WHITE).with_texture(id, uv));
                }
                None => {
                    let icon = match kind {
                        TrackKind::Audio => "audio",
                        _ if matches!(app.session.project.item(item.item).map(|p| &p.kind), Some(ItemKind::Graphic { .. })) => "text",
                        _ => "film",
                    };
                    brush.icon(Rect::from_center_size(place.center(), vec2(16.0, 16.0)), icon, egui::Color32::from_white_alpha(220));
                }
            }
            Stack::new().fill_width().gap(craft::ui::contract::Gap::None).show(ui, |ui, _| {
                Text::new(item.name.clone()).role(TypeRole::BodyStrong).elide(Elide::Middle).show(ui);
                Text::new(about.clone()).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::End).show(ui);
            });
        });
        tools(app, ui);
    });
}

// ------------------------------------------------------------------ sections

/// A folding group of rows.
pub(crate) struct Group<'a> {
    pub title: String,
    /// The automation id of its disclosure.
    pub key: String,
    pub open: &'a mut bool,
    /// The switch of the whole group, and its automation id.
    pub switch: Option<(&'a mut bool, String)>,
    /// Whether something in it was changed: it can be reset.
    pub changed: bool,
    /// The automation id of Reset.
    pub reset: Option<String>,
}

/// Shows `group` with `body`; whether Reset was pressed.
pub(crate) fn group(ui: &mut Ui, group: Group<'_>, mut body: impl FnMut(&mut Ui)) -> bool {
    let Group { title, key, open, switch, changed, reset } = group;
    let since = Since::now(ui);
    let (mut pressed, mut place) = (false, None);
    let was_open = *open;
    let (mut switch, switch_key) = match switch {
        Some((on, key)) => (Some(on), key),
        None => (None, String::new()),
    };
    let label = title.clone();
    let shown = Section::new(title)
        .strength(HeaderStrength::Section)
        .automation_key(key.clone())
        .open(Bind::bound(open))
        .controls(|ui, _| {
            if changed && let Some(key) = &reset {
                let button = IconButton::new(IconId::new("reset")).label(tl!("Reset")).tooltip(tl!("Reset")).automation_key(key.clone()).show(ui);
                place = Some(button.rect);
                pressed |= clicked(&button);
            }
            if let Some(on) = switch.as_deref_mut() {
                Field::new(tlf!("{name} on/off", name = label.clone())).side(SideLabel::new().kind(LabelKind::Hidden)).sizing(Sizing::Content).show(ui, |ui, _| {
                    // the accent only where there is something to switch off
                    let scope = if changed { craft::ui::contract::ThemeScope::new() } else { crate::look::calm(ui) };
                    Stack::new().theme(scope).show(ui, |ui, _| Switch::new(Bind::bound(on)).automation_key(switch_key.clone()).show(ui))
                });
            }
        })
        .show(ui, |ui, _| body(ui));
    let all = shown.output.response.rect;
    if let Some(place) = place {
        let head = Rect::from_min_max(egui::pos2(all.left(), place.top() - 6.0), egui::pos2(all.right(), place.bottom() + 6.0));
        reveal(ui, since, Id::unique(("reset", &key)), place, head, false);
        if !was_open {
            // folded away, a dot says that something in it was changed
            let there = glide(ui, Id::unique(("changed", &key)), if over(ui, head) { 0.0_f32 } else { 1.0 }, REVEAL, MotionKind::Fade);
            let accent = ink(Env::of(ui).tokens.tokens().color.accent.solid);
            ui.painter().circle_filled(place.center(), 2.5, accent.gamma_multiply(there));
        }
    }
    pressed
}

// ------------------------------------------------------------------ rows

/// A number with a slider.
pub(crate) struct Slide<'a> {
    pub label: &'a str,
    pub key: String,
    pub value: f64,
    /// Where it rests: the slider fills from here, and a double click goes back to it.
    pub rest: f64,
    /// What the slider spans, and what may be typed.
    pub range: (f64, f64),
    pub typed: (f64, f64),
    /// The decimals kept, and shown.
    pub decimals: usize,
    pub shown: usize,
    pub unit: &'a str,
    /// A colour ramp in place of the groove.
    pub face: Option<TrackFace<'a>>,
    pub tooltip: Option<String>,
    /// The row has no room for its label: a screen reader gets this name instead.
    pub name: Option<&'a str>,
}

impl<'a> Slide<'a> {
    pub fn new(label: &'a str, key: String, value: f64, rest: f64, range: (f64, f64)) -> Self {
        Slide { label, key, value, rest, range, typed: range, decimals: 0, shown: 0, unit: "", face: None, tooltip: None, name: None }
    }

    /// Without a label of its own beside it, called `name`.
    pub fn named(self, name: &'a str) -> Self {
        Slide { name: Some(name), ..self }
    }

    /// Where the slider's fill starts: at the resting value, so what was not changed shows no fill.
    fn fill(&self) -> SliderFill {
        let (lo, hi) = self.range;
        if self.rest > lo { SliderFill::From(self.rest.min(hi)) } else { SliderFill::Start }
    }

    fn changed(&self) -> bool {
        (self.value - self.rest).abs() > 0.5 * 10f64.powi(-(self.shown.max(self.decimals) as i32))
    }

    /// Shows the row, with `trailing` after the number when given; the edits and the control's place.
    pub fn show(self, ui: &mut Ui) -> (Vec<EditEvent<f64>>, Rect) {
        let since = Since::now(ui);
        let (fill, changed) = (self.fill(), self.changed());
        let Slide { label, key, value, rest, range, typed, decimals, shown, unit, face, tooltip, name } = self;
        let mut face = face;
        let label = name.unwrap_or(label);
        // in a narrow column the slider gets a line of its own, under its name and number
        let layout = if name.is_some() && ui.available_width() < 170.0 { SliderFieldLayout::Stacked } else { SliderFieldLayout::Inline };
        let mut line = Field::new(label.to_owned());
        if name.is_some() {
            line = line.side(SideLabel::new().kind(LabelKind::Hidden)).sizing(Sizing::FillWidth);
        }
        let out = line.show(ui, |ui, _| {
            with_env(
                ui,
                |env| {
                    env.values.set(NumberLook::Plain);
                },
                |ui| {
                    let mut field = SliderField::new(label.to_owned(), Bind::given(value).reset(rest), range.0..=range.1)
                        .layout(layout)
                        .numeric_range(typed.0..=typed.1)
                        .typed_decimals(decimals)
                        .field_decimals(FieldDecimals::Fixed(shown))
                        .fill(fill)
                        .select_on_focus()
                        .automation_key(key.clone());
                    if !unit.is_empty() {
                        field = field.unit(unit.to_owned());
                    }
                    if let Some(face) = face.take() {
                        field = field.track_face(face);
                    }
                    if let Some(tip) = &tooltip {
                        field = field.controls_tooltip(tip.clone());
                    }
                    field.show(ui)
                },
            )
        });
        let Some(out) = out.inner else { return (Vec::new(), Rect::NOTHING) };
        let place = out.edit.response.rect;
        if changed {
            mark(ui, since, place, true);
        }
        (out.edit.events.into_iter().collect(), place)
    }
}

impl Slide<'_> {
    /// The slider and the number as controls of their own in a row that has its label, the number called `number_key`;
    /// each edit with whether the slider made it.
    pub fn pair(self, ui: &mut Ui, number_key: String) -> Vec<(EditEvent<f64>, bool)> {
        let since = Since::now(ui);
        let (fill, changed) = (self.fill(), self.changed());
        let Slide { label, key, value, rest, range, typed, shown, unit, .. } = self;
        let mut events = Vec::new();
        let mut place = Rect::NOTHING;
        with_env(
            ui,
            |env| {
                env.values.set(NumberLook::Plain);
            },
            |ui| {
                Row::new().fill_width().show(ui, |ui, _| {
                    let slider = Slider::new(Bind::given(value.clamp(range.0, range.1)).reset(rest), range.0..=range.1).label(label.to_owned()).fill(fill);
                    let out = slider.sizing(Sizing::FillWidth).automation_key(key.clone()).show(ui);
                    events.extend(out.events.into_iter().map(|e| (e, true)));
                    let field = NumberField::new(label.to_owned(), Bind::given(Some(value)).reset(Some(rest)))
                        .range(typed.0..=typed.1)
                        .fixed_decimals(shown)
                        // a drag on the number goes as far as one on the slider
                        .scrub_step((range.1 - range.0) / 250.0)
                        .unit(unit.to_owned())
                        .automation_key(number_key.clone())
                        .show(ui);
                    place = field.edit.response.rect;
                    events.extend(field.edit.events.into_iter().map(|e| (e.map(|v| v.unwrap_or(value)), false)));
                });
            },
        );
        if changed {
            mark(ui, since, place, true);
        }
        events
    }
}

/// How wide a [`segmented`] of `words` is on one line.
pub(crate) fn strip_width<'a>(ui: &Ui, words: impl Iterator<Item = &'a str>) -> f32 {
    let brush = Brush::new(ui);
    let font = brush.font(TypeRole::Body, Weight::Regular);
    words.map(|word| ui.painter().layout_no_wrap(word.to_owned(), font.clone(), egui::Color32::WHITE).size().x + 30.0).sum()
}

/// `strip` in a well of its own, its chosen part marked by a tile that slides from the last one.
pub(crate) fn segmented<T: Clone + PartialEq + std::fmt::Debug + Send + Sync + 'static>(
    ui: &mut Ui,
    strip: Segmented<'_, T>,
) -> craft::ui::contract::EditResponse<T> {
    let place = ui.painter().add(Shape::Noop);
    let since = Since::now(ui);
    let out = strip.show(ui);
    slide_marker(ui, since, place, out.response.rect, out.response.id);
    out
}

/// Paints the well at `well`, and the chosen tile among the shapes since `since` as one that glides between places.
pub(crate) fn slide_marker(ui: &Ui, since: Since, place: egui::layers::ShapeIdx, well: Rect, id: Id) {
    let env = Env::of(ui);
    let t = env.tokens.tokens();
    let chosen = [ink(t.color.state.selected), ink(t.color.state.selected_hover), ink(t.color.state.pressed), ink(t.color.surface.control)];
    let mut tile: Option<Rect> = None;
    let mut words = Rect::NOTHING;
    since.each(ui.ctx(), |_, shape| {
        if let Shape::Rect(rect) = shape
            && rect.brush.is_none()
            && well.expand(1.0).contains_rect(rect.rect)
            && rect.rect.height() > well.height() * 0.6
        {
            if tile.is_none() && chosen.contains(&rect.fill) {
                tile = Some(rect.rect);
                *shape = Shape::Noop;
            } else if tile.is_some_and(|t| t.center().distance(rect.rect.center()) < 1.0) && rect.fill.a() == 0 {
                // the edge of the chosen part
                *shape = Shape::Noop;
            }
        }
        let place = shape.visual_bounding_rect();
        if place.is_positive() {
            words = words.union(place);
        }
    });
    // as wide as what it holds, where the strip was given more room
    let end = tile.map_or(words.right(), |t| t.right().max(words.right())) + (words.left() - well.left()).clamp(0.0, 14.0);
    let well = if words.is_positive() && end < well.right() - 12.0 { Rect::from_min_max(well.min, egui::pos2(end, well.bottom())) } else { well };
    let radius = t.shape.radius.button;
    let mut shapes = vec![Shape::rect_filled(well, radius, ink(t.color.surface.sunken))];
    if let Some(tile) = tile {
        // measured from the strip, so that a scroll carries it along
        let left = glide(ui, id.with("from"), tile.left() - well.left(), 160.0, MotionKind::Travel);
        let width = glide(ui, id.with("width"), tile.width(), 160.0, MotionKind::Travel);
        let tile = Rect::from_min_size(egui::pos2(well.left() + left, tile.top()), vec2(width, tile.height())).shrink(2.0);
        shapes.push(Shape::rect_filled(tile, radius - 2.0, ink(t.color.state.pressed)));
    }
    ui.painter().set(place, Shape::Vec(shapes));
}

/// An empty panel's message with the button that fills it. Whether it was pressed.
pub(crate) fn empty(ui: &mut Ui, icon: &'static str, title: &str, message: &str, button: Option<(&str, &str)>) -> bool {
    let mut pressed = false;
    let room = ui.available_rect_before_wrap();
    let width = (room.width() - 32.0).clamp(80.0, 300.0);
    let brush = Brush::new(ui);
    let c = &brush.tokens().color.clone();
    let lay = |text: &str, role, weight, color| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), brush.font(role, weight), ink(color), width);
        job.halign = egui::Align::Center;
        ui.painter().layout_job(job)
    };
    let title_text = lay(title, TypeRole::Title, Weight::Semibold, c.text.normal);
    let words = lay(message, TypeRole::Body, Weight::Regular, c.text.muted);
    let high = 52.0 + title_text.size().y + 6.0 + words.size().y + if button.is_some() { 16.0 + 28.0 } else { 0.0 };
    let mut y = (room.center().y - high / 2.0 - 8.0).max(room.top() + 12.0);
    let x = room.center().x;
    let disc = Rect::from_center_size(egui::pos2(x, y + 20.0), vec2(40.0, 40.0));
    brush.fill(disc, 12.0, c.surface.control);
    brush.icon(Rect::from_center_size(disc.center(), vec2(18.0, 18.0)), icon, c.text.muted);
    y += 52.0;
    for (text, gap) in [(title_text, 6.0), (words, 16.0)] {
        let size = text.size();
        ui.painter().galley(egui::pos2(x, y), text, ink(c.text.normal));
        y += size.y + gap;
    }
    // for a screen reader, which cannot read what is painted
    ui.interact(room, ui.scope_id().with("empty"), egui::Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{title}. {message}")));
    if let Some((label, key)) = button {
        let room = Rect::from_min_size(egui::pos2(room.left(), y), vec2(room.width(), 32.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room));
        Row::new().fill_width().align(craft::ui::layout::RowAlign::Center).show(&mut child, |ui, _| {
            pressed = craft::ui::buttons::Button::new(label.to_owned()).automation_key(key.to_owned()).show(ui).clicked();
        });
    }
    pressed
}
/// Lets the small marks in `column` (a list's Reset arrows, stopwatches) rest: only those in the row under the pointer
/// show, and those in the accent, which say that something is on. With `words` small tags rest too.
pub(crate) fn quiet_column(ui: &Ui, since: Since, id: Id, column: Rect, row: f32, words: bool) {
    let accent = {
        let c = &Env::of(ui).tokens.tokens().color.clone();
        [ink(c.accent.text), ink(c.accent.solid), ink(c.line.focus)]
    };
    let small = |shape: &Shape| {
        let at = shape.visual_bounding_rect();
        // icons are small pictures; a disclosure is none and stays
        let icon = at.width() <= 18.0
            && match shape {
                Shape::Rect(r) => r.brush.is_some() && !accent.contains(&r.fill),
                Shape::Mesh(m) => m.texture_id != egui::TextureId::default() && !m.vertices.first().is_some_and(|v| accent.contains(&v.color)),
                _ => false,
            };
        let word = words && matches!(shape, Shape::Rect(_) | Shape::Text(_)) && at.width() <= 44.0;
        (at.is_positive() && at.height() <= 20.0 && column.contains(at.center()) && (icon || word)).then(|| at.center().y)
    };
    let mut rows: Vec<i32> = Vec::new();
    since.each(ui.ctx(), |_, shape| {
        if let Some(y) = small(shape) {
            rows.push(y.round() as i32);
        }
    });
    rows.sort_unstable();
    rows.dedup();
    let near = ui.input(|i| i.pointer.hover_pos()).filter(|p| over(ui, Rect::from_center_size(*p, vec2(1.0, 1.0)))).map(|p| p.y);
    let shown: Vec<(i32, f32)> = rows
        .into_iter()
        .map(|y| {
            let lit = near.is_some_and(|p| (p - y as f32).abs() <= row / 2.0);
            (y, glide(ui, id.with(y / 4), if lit { 1.0_f32 } else { 0.0 }, REVEAL, MotionKind::Fade))
        })
        .collect();
    since.each(ui.ctx(), |_, shape| {
        if let Some(y) = small(shape)
            && let Some((_, there)) = shown.iter().find(|(at, _)| *at == y.round() as i32)
        {
            fade(shape, *there);
        }
    });
}
