//! 360° views on the GPU (`sphere.wgsl`): the source draw of a layer whose first op is
//! [`FxOp::Reframe`](filmcraft_render::gpufx::FxOp::Reframe), from the frame's picture, or from its two
//! lenses' pictures as the decoder left them, straight to the working image.

use std::sync::Arc;

use filmcraft_render::sphere::Pass;
use filmcraft_sphere::{Layout, Rig, Stitch, stitch::COLUMNS};
use wgpu::util::DeviceExt;

use crate::fx::FX_FORMAT;

const SOURCE: &str = concat!(include_str!("composite.wgsl"), include_str!("lens.wgsl"), include_str!("sphere.wgsl"));
/// Entries of `lens.wgsl`'s `sphere`.
const ENTRIES: usize = 12 + 2 * COLUMNS;

/// A rig and its stitch as `lens.wgsl` reads them: six entries for each lens (the rows of body to lens
/// axes, each with the middle's x, y or the usable angle; focal lengths and k0, k1; k2 to k4; falloff),
/// then two for each column (shift, seam, the back's red and green gain; its blue, the front's three).
fn pack(rig: &Rig, stitch: &Stitch) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(ENTRIES);
    for (i, lens) in rig.lenses.iter().enumerate() {
        let rows = (stitch.align[i] * lens.from_body).rows();
        let k = lens.k.map(|k| k as f32);
        let ends = [lens.center[0], lens.center[1], lens.max_theta];
        out.extend(rows.iter().zip(ends).map(|(row, end)| [row.x as f32, row.y as f32, row.z as f32, end as f32]));
        out.push([lens.focal[0] as f32, lens.focal[1] as f32, k[0], k[1]]);
        out.push([k[2], k[3], k[4], 0.0]);
        let [a, b, c] = stitch.falloff[i];
        out.push([a, b, c, 0.0]);
    }
    for c in stitch.columns.iter().take(COLUMNS) {
        let [back, front] = c.gain;
        out.push([c.shift, c.seam, back[0], back[1]]);
        out.push([back[2], front[0], front[1], front[2]]);
    }
    out.resize(ENTRIES, [0.0, 0.0, 1.0, 1.0]);
    out
}

pub(crate) struct SphereStage {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    /// The lenses of the clips drawn lately, newest last.
    lenses: Vec<(Rig, Arc<Stitch>, wgpu::Buffer)>,
}

impl SphereStage {
    pub(crate) fn new(device: &wgpu::Device, layer_bgl: &wgpu::BindGroupLayout) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sphere"), source: wgpu::ShaderSource::Wgsl(SOURCE.into()) });
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sphere"),
            entries: &[uniform(0), uniform(1), crate::tex_entry(2), crate::tex_entry(3), crate::tex_entry(4)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sphere"),
            bind_group_layouts: &[Some(layer_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sphere"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_view"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FX_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, bgl, lenses: Vec::new() }
    }

    fn lens_buffer(&mut self, device: &wgpu::Device, pass: &Pass) -> wgpu::Buffer {
        let at = self.lenses.iter().position(|(rig, stitch, _)| *rig == pass.rig && Arc::ptr_eq(stitch, &pass.stitch));
        let entry = match at {
            Some(i) => self.lenses.remove(i),
            None => {
                let contents = pack(&pass.rig, &pass.stitch);
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("lenses"),
                    contents: bytemuck::cast_slice(&contents),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                if self.lenses.len() >= 8 {
                    self.lenses.remove(0);
                }
                (pass.rig, pass.stitch.clone(), buffer)
            }
        };
        let buffer = entry.2.clone();
        self.lenses.push(entry);
        buffer
    }

    /// What draws `pass` onto a working image of `size`: the pipeline and its second group of bindings.
    /// `side`: the width in pixels of one lens's picture, or of the whole sphere's. `front`: the front
    /// lens's planes when it has a picture of its own.
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        pass: &Pass,
        size: (u32, u32),
        side: f64,
        front: Option<&[wgpu::TextureView; 4]>,
        (sharp, dummy): (bool, &wgpu::TextureView),
    ) -> (wgpu::RenderPipeline, wgpu::BindGroup) {
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let view = pass.view.clamped();
        let layout = match (pass.layout, front) {
            (Layout::Equirect, _) => 2.0,
            (Layout::DualFisheye, Some(_)) => 1.0,
            (Layout::DualFisheye, None) => 0.0,
        };
        let radian = if pass.layout == Layout::Equirect { side / std::f64::consts::TAU } else { side * pass.rig.lenses[0].focal[0] };
        let ends = [1.0 / (view.focal(w, h) * (1.0 + view.curve)), view.curve, pass.softness];
        let mut numbers: Vec<f32> = pass.turn.rows().iter().zip(ends).flat_map(|(r, end)| [r.x, r.y, r.z, end]).map(|v| v as f32).collect();
        numbers.extend([w as f32, h as f32, pass.distance as f32, layout, radian as f32, if sharp { 1.0 } else { 0.0 }, 0.0, 0.0]);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sphere-view"),
            contents: bytemuck::cast_slice(&numbers),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let lenses = self.lens_buffer(device, pass);
        let plane = |i: usize| wgpu::BindingResource::TextureView(front.map_or(dummy, |f| &f[i]));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sphere"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: lenses.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: plane(0) },
                wgpu::BindGroupEntry { binding: 3, resource: plane(1) },
                wgpu::BindGroupEntry { binding: 4, resource: plane(2) },
            ],
        });
        (self.pipeline.clone(), group)
    }
}
