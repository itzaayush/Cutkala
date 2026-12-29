//! Small pictures of a clip with one LUT after another as its creative look (the LUT gallery).
//!
//! The clip's frame is decoded and corrected once ([`LookBase::of`]); each LUT then only maps the
//! pixels of that small picture ([`LookBase::with_look`]).

use std::sync::Arc;

use filmcraft_color::{ColorPipeline, GradeSpace, Lut, Lut3d};
use filmcraft_project::{ClipId, EffectInstance, ItemId, ItemKind, ParamValue, Project, TrackItem};
use filmcraft_time::Tick;

use crate::effects::{FxCtx, apply, grade_space};
use crate::gpufx::LumetriLut;
use crate::{Image, RenderOptions, SourceProvider, base_layer, colorman, render_sequence, source_size};

/// Tables above this size are sampled down for a preview, which keeps many of them in little memory.
const TABLE: usize = 33;

/// The clip's Color Grading up to the point where the creative look comes: the input LUT and the
/// Basic Correction, with the later sections and the look itself off.
pub fn before_look(item: &TrackItem) -> Option<EffectInstance> {
    let mut grade = item.effects.iter().find(|e| e.effect == "lumetri")?.clone();
    grade.enabled = true;
    grade.masks.clear();
    for (id, off) in [
        ("look_lut", ParamValue::Text(String::new())),
        ("look", ParamValue::Choice(0)),
        ("look_intensity", ParamValue::Float(100.0)),
        ("sharpen", ParamValue::Float(0.0)),
        ("creative_on", ParamValue::Bool(true)),
        ("curves_on", ParamValue::Bool(false)),
        ("wheels_on", ParamValue::Bool(false)),
        ("hsl_on", ParamValue::Bool(false)),
        ("vignette_on", ParamValue::Bool(false)),
    ] {
        if let Some(p) = grade.param_mut(id) {
            p.keyframes.clear();
            p.value = off;
        }
    }
    Some(grade)
}

/// `lut` as small as a preview needs it.
pub fn preview_table(lut: Lut) -> Lut {
    if lut.cube.as_ref().is_some_and(|c| c.size > TABLE) { Lut::from_cube(Lut3d::from_fn(TABLE, |c| lut.apply(c))) } else { lut }
}

/// A clip's picture as its creative look receives it ([`colorman::layer_pipe`]).
pub struct LookBase {
    image: Image,
    grade: GradeSpace,
    pipe: ColorPipeline,
}

impl LookBase {
    /// The picture `clip` shows at timeline `t`, about `side` pixels on its longer side. An
    /// adjustment layer shows what lies under it.
    pub fn of(project: &Project, seq_id: ItemId, clip: ClipId, t: Tick, side: usize, sources: &dyn SourceProvider) -> Option<LookBase> {
        let seq = project.sequence(seq_id)?;
        let (_, item) = seq.find_item(clip)?;
        let size = source_size(project, item.item).map(|_| project.clip_size(item, (seq.settings.width, seq.settings.height)))?;
        let want = (side as f32 / size.0.max(size.1).max(1) as f32).clamp(1.0 / 64.0, 1.0);
        let opts = RenderOptions { scale: want, working_output: true, ..Default::default() };
        let pipe = colorman::layer_pipe(project, item.item, &seq.settings.color).pipe;
        let mut image = if matches!(project.item(item.item)?.kind, ItemKind::AdjustmentLayer { .. }) {
            let mut without = project.clone();
            without.sequence_mut(seq_id)?.find_item_mut(clip)?.1.enabled = false;
            render_sequence(&without, seq_id, t, opts, sources)
        } else {
            base_layer(project, seq, item, t, opts, sources, want)?
        };
        while image.w.max(image.h) > side * 3 / 2 {
            image = image.downsample2();
        }
        let scale = image.w as f32 / size.0.max(1) as f32;
        let cx = FxCtx {
            t: item.effect_time_at(t),
            px_scale: scale,
            mask_scale: scale,
            seconds: 0.0,
            timecode: "",
            clip_name: "",
            project: Some(project),
            env: None,
            frame_rate: seq.settings.frame_rate.as_f64(),
            working: pipe.working,
        };
        let grade = before_look(item);
        if let Some(e) = &grade {
            apply(&mut image, e, &cx);
        }
        let grade = grade.or_else(|| Some(filmcraft_project::find_effect("lumetri")?.instance()))?;
        Some(LookBase { image, grade: grade_space(&grade, &cx, "curves_hdr_range"), pipe })
    }

    /// Width and height.
    pub fn size(&self) -> (usize, usize) {
        (self.image.w, self.image.h)
    }

    /// The picture with `lut` as its look at full strength, for the monitor: width, height, sRGB RGBA8.
    pub fn with_look(&self, lut: Option<Arc<Lut>>) -> (usize, usize, Vec<u8>) {
        let mut image = self.image.clone();
        if let Some(lut) = lut {
            let look = LumetriLut { lut, grade: self.grade, mix: Some(1.0) };
            image.map_rgb(|c, _, _| look.apply(c));
        }
        colorman::to_display(&mut image, &self.pipe);
        (image.w, image.h, image.over_black_rgba8())
    }
}
