//! The moving pictures of the Text Studio's cards, drawn off the interface thread.
//!
//! Every card in view gets one still picture, kept until its style, theme or frame changes. Only the
//! card under the pointer moves: its frames are drawn one at a time, the newest wins, into one
//! texture. Nothing is drawn while the sequence plays.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use craft::ui::list::ThumbAspect;
use craft::ui::tile_grid::Tile;
use egui::{Rect, TextureHandle, pos2, vec2};
use filmcraft_engine::text_studio::Sample;
use filmcraft_project::HexColor;
use filmcraft_project::text_theme::{TextTheme, from_oklch, oklch};

use crate::scope_worker::{Done, ScopeWorker};

/// Frames of a moving card in a second.
const RATE: f64 = 24.0;
const KEPT: usize = 400;

/// What a card shows.
pub(super) struct Picture {
    pub sample: Sample,
    /// Colours at the top and bottom behind it; none for see-through.
    pub ground: Option<[HexColor; 2]>,
    /// The moment of the still.
    pub still: f64,
    /// Free room around the words, as a share of the card.
    pub margin: f64,
}

struct Hover {
    id: String,
    since: f64,
    texture: Option<TextureHandle>,
    /// Built once, by the first frame.
    picture: Arc<Mutex<Option<Arc<Picture>>>>,
}

struct Frame {
    id: String,
    image: egui::ColorImage,
}

#[derive(Default)]
pub(super) struct Previews {
    stills: ScopeWorker,
    moving: ScopeWorker,
    shown: HashMap<String, (u64, TextureHandle)>,
    hover: Option<Hover>,
}

/// A card in view: its id, what its picture depends on, and how to make it.
pub(super) struct Card {
    pub id: String,
    pub key: u64,
    pub size: (usize, usize),
    pub make: Box<dyn FnOnce() -> Option<Picture> + Send>,
}

pub(super) fn hash_of(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// A dusk in the theme's own hue: dark like most footage, so light words show as they will.
pub(super) fn dusk(theme: &TextTheme) -> [HexColor; 2] {
    let [_, c, h] = oklch(if oklch(theme.surface)[1] > 0.02 { theme.surface } else { theme.accent });
    let c = c.min(0.045);
    [from_oklch([0.42, c, h]), from_oklch([0.27, c, h])]
}

fn draw(picture: &Picture, at: f64, (w, h): (usize, usize)) -> egui::ColorImage {
    let mut px = picture.sample.draw(at, (w, h), picture.margin);
    if let Some([top, bottom]) = picture.ground {
        for (y, row) in px.chunks_exact_mut(w * 4).enumerate() {
            let k = y as f32 / h.max(1) as f32;
            let ground = [0, 1, 2].map(|c| f32::from(top.0[c]) * (1.0 - k) + f32::from(bottom.0[c]) * k);
            for p in row.chunks_exact_mut(4) {
                let a = f32::from(p[3]) / 255.0;
                for (v, under) in p.iter_mut().zip(ground) {
                    *v = (f32::from(*v) * a + under * (1.0 - a)).round() as u8;
                }
                p[3] = 255;
            }
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([w, h], &px)
}

impl Previews {
    /// How many cards have their picture, and whether one moves (tests).
    pub fn made(&self) -> (usize, bool) {
        (self.shown.len(), self.hover.as_ref().is_some_and(|h| h.texture.is_some()))
    }

    fn texture(&self, id: &str) -> Option<(egui::TextureId, egui::Vec2)> {
        let moving = self.hover.as_ref().filter(|h| h.id == id).and_then(|h| h.texture.as_ref());
        moving.or_else(|| self.shown.get(id).map(|(_, t)| t)).map(|t| (t.id(), t.size_vec2()))
    }

    /// `tile` with its picture, which tells `under` when the pointer is on it.
    pub fn face<'a>(&self, tile: Tile<'a>, id: &str, at: usize, aspect: f32, under: &Rc<Cell<Option<usize>>>) -> Tile<'a> {
        let (texture, under) = (self.texture(id), under.clone());
        tile.thumb(ThumbAspect::from_ratio(aspect), move |cx, rect| {
            let ctx = cx.painter.ctx();
            let over = ctx.input(|i| i.pointer.hover_pos()).filter(|p| rect.intersect(cx.painter.clip_rect()).contains(*p));
            if over.is_some_and(|p| ctx.layer_id_at(p) == Some(cx.painter.layer_id())) {
                under.set(Some(at));
            }
            if let Some((id, size)) = texture {
                let scale = (rect.width() / size.x).max(rect.height() / size.y);
                let part = vec2(rect.width() / size.x, rect.height() / size.y) / scale;
                cx.picture(id, rect, Rect::from_center_size(pos2(0.5, 0.5), part), 0.0);
            }
        })
    }

    /// Bring the still of `card` up to date.
    pub fn still(&mut self, ctx: &egui::Context, playing: bool, card: Card) {
        if self.shown.get(&card.id).is_some_and(|(key, _)| *key == card.key) {
            return;
        }
        if let Some((key, done)) = self.stills.result(&card.id)
            && key == card.key
            && let Some(image) = done.downcast_ref::<egui::ColorImage>()
        {
            if self.shown.len() >= KEPT {
                self.shown.clear();
            }
            let texture = ctx.load_texture(&card.id, image.clone(), egui::TextureOptions::LINEAR);
            self.shown.insert(card.id, (card.key, texture));
            ctx.request_repaint();
        } else if !playing {
            let (make, size) = (card.make, card.size);
            self.stills.submit(ctx, &card.id, card.key, move || {
                let picture = make()?;
                Some(Arc::new(draw(&picture, picture.still, size)) as Done)
            });
        }
    }

    /// Move the card under the pointer; none lets it rest.
    pub fn play(&mut self, ctx: &egui::Context, playing: bool, card: Option<Card>) {
        let Some(card) = card.filter(|_| !playing) else {
            self.hover = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        let id = format!("{}#{:x}", card.id, card.key);
        if self.hover.as_ref().is_none_or(|h| h.id != card.id) {
            self.hover = Some(Hover { id: card.id.clone(), since: now, texture: None, picture: Arc::default() });
        }
        let Some(hover) = &mut self.hover else { return };
        if let Some((_, done)) = self.moving.result("frame")
            && let Some(frame) = done.downcast_ref::<Frame>()
            && frame.id == id
        {
            match &mut hover.texture {
                Some(texture) => texture.set(frame.image.clone(), egui::TextureOptions::LINEAR),
                texture => *texture = Some(ctx.load_texture("text-studio-moving", frame.image.clone(), egui::TextureOptions::LINEAR)),
            }
        }
        let at = ((now - hover.since) * RATE).floor();
        let (made, make, size) = (hover.picture.clone(), card.make, card.size);
        self.moving.submit(ctx, "frame", hash_of((&id, at as u64)), move || {
            let picture = {
                let mut made = made.lock().unwrap_or_else(PoisonError::into_inner);
                if made.is_none() {
                    *made = make().map(Arc::new);
                }
                made.clone()?
            };
            let at = (at / RATE).rem_euclid(picture.sample.seconds.max(0.1));
            Some(Arc::new(Frame { id, image: draw(&picture, at, size) }) as Done)
        });
        ctx.request_repaint_after(Duration::from_secs_f64(1.0 / RATE));
    }
}
