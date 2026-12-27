//! 360° clips: the view a clip shows of its footage ([`filmcraft_project::sphere`]), and how footage
//! covers the sphere.

use std::collections::BTreeSet;

use filmcraft_geom::Vec2;
use filmcraft_project::{ItemId, ParamValue, Project, TrackKind, sphere};
use filmcraft_sphere::Layout;

/// A layout's name in commands.
pub(crate) fn layout_name(layout: Option<Layout>) -> &'static str {
    match layout {
        Some(Layout::Equirect) => "equirect",
        Some(Layout::DualFisheye) => "dualFisheye",
        None => "none",
    }
}

/// Take `items`' footage as covering the sphere as `layout` says, or as flat. Its clips get a view that
/// fills the frame; clips of footage that is flat again lose theirs.
pub(crate) fn interpret(p: &mut Project, items: &[ItemId], layout: Option<Layout>) {
    for i in items {
        if let Some(m) = p.item_mut(*i).and_then(|it| it.as_media_mut()) {
            m.interpret.sphere = layout;
        }
    }
    let shows: BTreeSet<ItemId> = p.items.keys().copied().filter(|i| p.resolve_media(*i).is_some_and(|(root, ..)| items.contains(&root))).collect();
    let sizes: std::collections::BTreeMap<ItemId, (u32, u32)> = shows.iter().filter_map(|i| Some((*i, p.source_size(*i)?))).collect();
    for item in p.items.values_mut() {
        let Some(seq) = item.as_sequence_mut() else { continue };
        let frame = (seq.settings.width, seq.settings.height);
        for clip in seq.all_tracks_mut().filter(|t| t.kind == TrackKind::Video).flat_map(|t| &mut t.items).filter(|c| shows.contains(&c.item)) {
            let has = clip.effects.iter().any(|e| e.effect == sphere::REFRAME);
            if has == layout.is_some() {
                continue;
            }
            let size = if layout.is_some() {
                let Some(def) = filmcraft_project::find_effect(sphere::REFRAME) else { continue };
                let first = clip.effects.iter().position(|e| e.def().is_some_and(|d| !d.intrinsic)).unwrap_or(clip.effects.len());
                clip.effects.insert(first, def.instance());
                clip.scale_to_frame = false;
                frame
            } else {
                clip.effects.retain(|e| e.effect != sphere::REFRAME);
                sizes.get(&clip.item).copied().unwrap_or(frame)
            };
            // Motion starts over: the picture it moves has another size
            if let Some(motion) = clip.effect_mut("motion") {
                let half = |s: (u32, u32)| ParamValue::Vec2(Vec2::new(f64::from(s.0) / 2.0, f64::from(s.1) / 2.0));
                for (id, v) in [("anchor", half(size)), ("position", half(frame)), ("scale", ParamValue::Float(100.0))] {
                    motion.params.insert(id.into(), filmcraft_project::Param::new(v));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "sphere_tests.rs"]
mod tests;
