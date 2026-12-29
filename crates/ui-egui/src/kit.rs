//! The parts of Cutkala's own pages (the start page, the header's mode switch, the export cards): a board of
//! pressable cards that the page paints itself, movement by the theme's times, and a painter that speaks in the
//! theme's colours and type.

use std::sync::Arc;

use craft::behavior::{IconId, Metrics, MotionKind, NavShape, PartKey, Playback, Roving, Sense};
use craft::theme::{Rgba, Tokens, TypeRole};
use craft::ui::contract::{
    Access, Animate as _, Common, Component, Cx, Focus as _, Interpolate, MeasureCx, NoValue, Outcome, PartsCx, Pointer as _, Props, Role, Show as _, spec,
};
use craft::ui::primitives::{IconSpec, paint_icon};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::KeyUse;
use craft::ui::runtime::keys::Intent;
use craft::ui::style::{ComponentStyle, DataColor, Flags, StyleCx, UiTokens};
use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Id, Painter, Pos2, Rect, Response, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

// ------------------------------------------------------------------ movement

/// A value on its way to a target.
#[derive(Clone, Copy)]
struct Way<T> {
    from: T,
    to: T,
    since: f64,
}

/// Fast at first, slowing down at the end.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// `to`, approached over `millis` from wherever the value under `id` is now. The first call starts at `to`. With reduced
/// motion a movement jumps to its end and a fade still runs.
pub(crate) fn glide<T: Interpolate>(ui: &Ui, id: Id, to: T, millis: f32, kind: MotionKind) -> T {
    let ctx = ui.ctx();
    if Env::of(ui).motion.mode.playback(kind) != Playback::Run {
        ctx.data_mut(|d| d.insert_temp(id, Way { from: to, to, since: f64::NEG_INFINITY }));
        return to;
    }
    let now = ctx.input(|i| i.time);
    let mut way = ctx.data(|d| d.get_temp::<Way<T>>(id)).unwrap_or(Way { from: to, to, since: f64::NEG_INFINITY });
    let at = |way: &Way<T>| T::lerp(way.from, way.to, ease_out(((now - way.since) * 1000.0 / f64::from(millis)) as f32));
    if way.to != to {
        way = Way { from: at(&way), to, since: now };
        ctx.data_mut(|d| d.insert_temp(id, way));
    }
    if (now - way.since) * 1000.0 >= f64::from(millis) {
        return to;
    }
    ctx.request_repaint();
    at(&way)
}

/// How far something that came at the first call for `id` has arrived, from 0 to 1: it waits `delay` and takes
/// `millis`. `None` with motion off or once it is there.
pub(crate) fn arrival(ui: &Ui, id: Id, delay: f32, millis: f32) -> Option<f32> {
    if Env::of(ui).motion.mode.playback(MotionKind::Fade) != Playback::Run {
        return None;
    }
    let ctx = ui.ctx();
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let t = ((now - since) * 1000.0) as f32 - delay;
    if t >= millis {
        return None;
    }
    ctx.request_repaint();
    Some(ease_out(t / millis))
}

/// Whether movement (not only fading) runs.
pub(crate) fn moves(ui: &Ui) -> bool {
    Env::of(ui).motion.mode.playback(MotionKind::Travel) == Playback::Run
}

// ------------------------------------------------------------------ the board

/// One card of a [`Board`].
pub(crate) struct Card {
    /// From the board's top left corner.
    pub rect: Rect,
    /// What a screen reader says, and what automation finds.
    pub name: String,
    /// The automation id.
    pub key: String,
    pub description: Option<String>,
    pub tip: Option<String>,
    pub enabled: bool,
    pub selected: bool,
}

impl Card {
    pub fn new(rect: Rect, name: impl Into<String>, key: impl Into<String>) -> Self {
        Self { rect, name: name.into(), key: key.into(), description: None, tip: None, enabled: true, selected: false }
    }

    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    pub fn tip(mut self, text: impl Into<String>) -> Self {
        self.tip = Some(text.into());
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }
}

/// How a card of the board is to be painted now.
#[derive(Clone, Copy, Default)]
pub(crate) struct Lit {
    /// 0 to 1.
    pub hover: f32,
    pub pressed: bool,
    /// The keyboard is at it.
    pub focused: bool,
}

const CARD: PartKey = PartKey::new("card");

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct BoardStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// Pressable cards at places of the page's choice: one Tab stop, whose arrows, Home and End go between them, and
/// Enter, Space or a click picks one. It paints nothing: the page paints each card with what [`BoardOutput`] says.
#[derive(Component, Props)]
pub(crate) struct Board<'a> {
    #[common]
    common: Common,
    size: Vec2,
    cards: &'a [Card],
    role: Role,
    card_role: Role,
    deletes: bool,
    menus: bool,
    lit: Vec<Lit>,
    picked: Option<usize>,
    menu: Option<usize>,
    deleted: Option<usize>,
}

/// What happened on a [`Board`] in this pass.
pub(crate) struct BoardOutput {
    pub response: Response,
    pub lit: Vec<Lit>,
    pub picked: Option<usize>,
    /// The card whose context menu was asked for last.
    pub menu: Option<usize>,
    /// The card Delete was pressed on.
    pub deleted: Option<usize>,
}

impl Outcome for BoardOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a> Board<'a> {
    /// A list named `label`.
    pub fn new(label: &str, size: Vec2, cards: &'a [Card]) -> Self {
        let lit = vec![Lit::default(); cards.len()];
        Board { common: Common::new(), size, cards, role: Role::LIST_BOX, card_role: Role::LIST_ITEM, deletes: false, menus: false, lit, picked: None, menu: None, deleted: None }
            .label(label.to_owned())
    }

    /// The cards are the pages of a switch.
    pub fn tabs(mut self) -> Self {
        (self.role, self.card_role) = (Role::TAB_LIST, Role::TAB);
        self
    }

    /// One of the cards is chosen.
    pub fn choices(mut self) -> Self {
        (self.role, self.card_role) = (Role::RADIO_GROUP, Role::RADIO_BUTTON);
        self
    }

    /// Delete on a card is reported.
    pub fn deletable(mut self) -> Self {
        self.deletes = true;
        self
    }

    /// The cards have a context menu: [`BoardOutput::menu`] says of which card.
    pub fn menus(mut self) -> Self {
        self.menus = true;
        self
    }

    /// Shows the board at `rect`.
    pub fn show_at(self, ui: &mut Ui, rect: Rect) -> BoardOutput {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("board", self.common.label.as_str().to_owned())));
        self.show(&mut child)
    }
}

impl Component for Board<'_> {
    const ROLE: Role = Role::LIST_BOX;
    const ALT_ROLES: &'static [Role] = &[Role::TAB_LIST, Role::RADIO_GROUP];
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(craft::behavior::Input::Pointer).with_deletes();
    type Style = BoardStyle;
    type Output = BoardOutput;

    fn style(_: &StyleCx<'_>, _: BoardStyleKey) -> BoardStyle {
        BoardStyle { metrics: Metrics::new() }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.size
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        for (at, card) in self.cards.iter().enumerate() {
            let mut part = cx.part(CARD.at(at as u64), card.rect.translate(rect.min.to_vec2()));
            if let Some(tip) = &card.tip {
                part = part.tooltip(tip.clone());
            }
            if !card.enabled {
                continue;
            }
            part = part.sense(Sense::CLICK | Sense::FOCUS | Sense::CONTEXT_CLICK).focusable();
            if self.deletes {
                part = part.deletes();
            }
            if card.selected {
                part.flags(Flags::CHECKED).selected();
            }
        }
        cx.roving(Roving::new(NavShape::Flat));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for (at, card) in self.cards.iter().enumerate() {
            if card.enabled && cx.part_activated(CARD.at(at as u64)).is_some() {
                self.picked = Some(at);
            }
            if card.enabled && self.menus && cx.part_context_menu(CARD.at(at as u64)).is_some() {
                self.menu = Some(at);
            }
        }
        if self.deletes
            && let Some(at) = cx.active_part().and_then(|part| part.index)
            && cx.intents().take_where(|intent| matches!(intent, Intent::Delete { .. })).is_some()
        {
            self.deleted = Some(at as usize);
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(self.role);
        for (at, card) in self.cards.iter().enumerate() {
            let node = access.node(CARD.at(at as u64), self.card_role);
            node.name = craft::ui::contract::Name::Text(card.name.clone());
            node.enabled = card.enabled;
            node.description = card.description.clone();
            node.full_key(card.key.clone());
        }
    }

    fn finish(mut self, cx: Cx<'_, Self>) -> BoardOutput {
        let active = cx.active_part().filter(|_| cx.focus_visible()).and_then(|part| part.index).map(|at| at as usize);
        for (at, card) in self.cards.iter().enumerate() {
            let part = cx.part(CARD.at(at as u64));
            let (hovered, pressed) = (part.hovered && card.enabled, part.press.phase.button_down());
            let hover = cx.presence_keyed("hover", &card.key, hovered, (), spec::HOVER).t;
            self.lit[at] = Lit { hover, pressed: pressed && hovered, focused: active == Some(at) };
        }
        let _ = cx.exiting::<()>("hover", spec::HOVER);
        // the open menu is about the card it was opened on, for as long as it is open
        let kept = cx.response.id.with("menu");
        let ctx = cx.response.ctx.clone();
        if let Some(at) = self.menu {
            ctx.data_mut(|d| d.insert_temp(kept, at));
        }
        let menu = self.menu.or_else(|| ctx.data(|d| d.get_temp(kept)));
        BoardOutput {
            response: cx.response.clone(),
            lit: self.lit,
            picked: self.picked,
            menu,
            deleted: self.deleted,
        }
    }
}

/// Empty room on a page, for what the page places in it.
#[derive(Component, Props)]
pub(crate) struct Room {
    #[common]
    common: Common,
    size: Vec2,
}

impl Room {
    pub fn new(size: Vec2) -> Self {
        Room { common: Common::new(), size }
    }
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct RoomStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for Room {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = RoomStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RoomStyleKey) -> RoomStyle {
        RoomStyle { metrics: Metrics::new() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.size
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

// ------------------------------------------------------------------ painting

/// The weight a line of text is set in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Weight {
    Regular,
    Medium,
    Semibold,
}

/// A painter that takes the theme's colours and type.
#[derive(Clone)]
pub(crate) struct Brush {
    pub painter: Painter,
    pub env: Env,
}

impl Brush {
    pub fn new(ui: &Ui) -> Self {
        Self { painter: ui.painter().clone(), env: Env::of(ui) }
    }

    pub fn tokens(&self) -> &Tokens {
        self.env.tokens.tokens()
    }

    /// The same brush with everything at `opacity`.
    pub fn faded(&self, opacity: f32) -> Self {
        let mut brush = self.clone();
        brush.painter.multiply_opacity(opacity);
        brush
    }

    /// The same brush, cut to `rect`.
    pub fn clipped(&self, rect: Rect) -> Self {
        Self { painter: self.painter.with_clip_rect(rect.intersect(self.painter.clip_rect())), env: self.env.clone() }
    }

    pub fn fill(&self, rect: Rect, radius: f32, color: impl Into<Ink>) {
        self.painter.rect_filled(rect, UiTokens::corner(radius), color.into().0);
    }

    pub fn edge(&self, rect: Rect, radius: f32, width: f32, color: impl Into<Ink>) {
        self.painter.rect_stroke(rect, UiTokens::corner(radius), Stroke::new(width, color.into().0), StrokeKind::Inside);
    }

    /// The ring round what the keyboard is at.
    pub fn ring(&self, rect: Rect, radius: f32) {
        let t = self.tokens();
        self.painter.rect_stroke(rect.expand(2.0), UiTokens::corner(radius + 2.0), Stroke::new(t.stroke.focus, ink(t.color.line.focus)), StrokeKind::Inside);
    }

    /// The soft shadow under something lifted by `by` points.
    pub fn shadow(&self, rect: Rect, radius: f32, by: f32) {
        if by <= 0.0 {
            return;
        }
        let shade = ink(self.tokens().color.surface.shadow).gamma_multiply(0.7);
        let shadow = egui::Shadow { offset: [0, (by * 2.0).round() as i8], blur: (by * 6.0).round() as u8, spread: 0, color: shade };
        self.painter.add(shadow.as_shape(rect, UiTokens::corner(radius)));
    }

    /// The font of `role`, in `weight`.
    pub fn font(&self, role: TypeRole, weight: Weight) -> FontId {
        let size = self.tokens().typography.get(role).size;
        let family = match (role, weight) {
            (TypeRole::Mono, _) => FontFamily::Monospace,
            (_, Weight::Regular) => FontFamily::Proportional,
            (_, Weight::Medium) => FontFamily::Name("medium".into()),
            (_, Weight::Semibold) => FontFamily::Name(craft::ui::fonts::SEMIBOLD.into()),
        };
        FontId::new(size, family)
    }

    /// One line of text, cut with an ellipsis at `width`. Returns where it stands.
    pub fn text(&self, at: Pos2, anchor: Align2, text: &str, font: FontId, color: impl Into<Ink>, width: f32) -> Rect {
        let galley = self.line(text, font, color.into().0, width);
        let rect = anchor.anchor_size(at, galley.size());
        self.painter.galley(rect.min, galley, Color32::PLACEHOLDER);
        rect
    }

    /// A line of text laid out, at most `width` wide.
    pub fn line(&self, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
        let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, color));
        job.wrap = egui::text::TextWrapping { max_width: width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        self.painter.layout_job(job)
    }

    /// The width `text` takes on one line.
    pub fn width(&self, text: &str, font: FontId) -> f32 {
        self.line(text, font, Color32::PLACEHOLDER, f32::INFINITY).size().x
    }

    pub fn icon(&self, rect: Rect, name: &'static str, color: impl Into<Ink>) {
        let glyph = IconSpec::svg(IconId::new(name)).data_color(DataColor::new(color.into().0));
        paint_icon(&self.painter, &self.env.tokens, self.env.direction, rect, &glyph);
    }

    /// `texture` filling `rect` with round corners, cut at its long sides.
    pub fn picture(&self, rect: Rect, radius: f32, texture: egui::TextureId, size: Vec2) {
        let scale = (rect.width() / size.x.max(1.0)).max(rect.height() / size.y.max(1.0));
        let part = rect.size() / (size * scale).max(Vec2::splat(1.0));
        let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
        self.painter.add(egui::epaint::RectShape::filled(rect, UiTokens::corner(radius), Color32::WHITE).with_texture(texture, uv));
    }
}

/// A colour for painting: a token of the theme, or a colour already mixed.
#[derive(Clone, Copy)]
pub(crate) struct Ink(pub Color32);

impl From<Rgba> for Ink {
    fn from(Rgba([r, g, b, a]): Rgba) -> Self {
        Ink(Color32::from_rgba_unmultiplied(r, g, b, a))
    }
}

impl From<Color32> for Ink {
    fn from(color: Color32) -> Self {
        Ink(color)
    }
}

/// The colour of a token.
pub(crate) fn ink(color: Rgba) -> Color32 {
    Ink::from(color).0
}

/// `a` going over into `b`.
pub(crate) fn mix(a: Rgba, b: Rgba, t: f32) -> Color32 {
    ink(a).lerp_to_gamma(ink(b), t)
}

/// The largest rectangle of `aspect` (width by height) in the middle of `room`.
pub(crate) fn fit(room: Rect, aspect: f32) -> Rect {
    let size = if room.width() / room.height().max(1.0) > aspect { vec2(room.height() * aspect, room.height()) } else { vec2(room.width(), room.width() / aspect) };
    Rect::from_center_size(room.center(), size)
}

/// Rounded only at the top.
pub(crate) fn top_corners(radius: f32) -> CornerRadius {
    CornerRadius { sw: 0, se: 0, ..UiTokens::corner(radius) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_their_shape_in_any_room() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(160.0, 90.0));
        let reel = fit(room, 9.0 / 16.0);
        assert!((reel.height() - 90.0).abs() < 0.01 && (reel.width() - 50.625).abs() < 0.01);
        assert_eq!(reel.center(), room.center());
        let wide = fit(Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0)), 16.0 / 9.0);
        assert!((wide.width() - 100.0).abs() < 0.01 && (wide.height() - 56.25).abs() < 0.01);
    }
}
