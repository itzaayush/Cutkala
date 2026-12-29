//! What a clip does to its own picture before any other effect: `steady` and `remove_background`. Where they
//! stand among the clip's effects makes no difference.

use filmcraft_time::Tick;

use super::{EffectInstance, ParamValue, TrackItem, sphere};

pub const STEADY: &str = "steady";
pub const BACKGROUND: &str = "remove_background";

/// Whether the effect `id` is one of these.
pub fn comes_first(id: &str) -> bool {
    matches!(id, STEADY | BACKGROUND)
}

fn choice(e: &EffectInstance, id: &str) -> u32 {
    match e.param(id).map(|p| &p.value) {
        Some(ParamValue::Choice(c)) => *c,
        _ => 0,
    }
}

fn on<'a>(item: &'a TrackItem, id: &str) -> Option<&'a EffectInstance> {
    // a 360° clip has a view of its own that can be held steady
    item.effects.iter().find(|e| e.enabled && e.effect == id).filter(|_| sphere::reframe_of(item).is_none())
}

/// How much `item` is steadied (Light, Normal, Strong, Locked) and how smoothly (0..=100).
pub fn steady_of(item: &TrackItem) -> Option<(u32, f64)> {
    on(item, STEADY).map(|e| (choice(e, "amount"), e.f64_at("smoothness", Tick::ZERO)))
}

/// Whether what a [`background_of`] effect keeps is whatever stands out, not only people.
pub fn keeps_objects(e: &EffectInstance) -> bool {
    choice(e, "keep") == 1
}

/// The effect that takes `item`'s background away, and what it shows instead (Transparent, Blur, Color).
pub fn background_of(item: &TrackItem) -> Option<(&EffectInstance, u32)> {
    on(item, BACKGROUND).map(|e| (e, choice(e, "show")))
}
