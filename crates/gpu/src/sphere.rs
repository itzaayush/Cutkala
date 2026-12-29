//! 360° views on the GPU (`sphere.wgsl`): the source draw of a layer whose first op is
//! [`FxOp::Reframe`](filmcraft_render::gpufx::FxOp::Reframe), from the frame's picture, or from its two
//! lenses' pictures as the decoder left them, straight to the working image.

use std::sync::Arc;

use filmcraft_render::sphere::Pass;
use filmcraft_sphere::sample::{GPU_ENTRIES, LENS_WGSL, gpu_params};
use filmcraft_sphere::{Layout, Rig, Stitch};
use wgpu::util::DeviceExt;

use crate::fx::FX_FORMAT;

pub(crate) struct SphereStage {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    /// The lenses of the clips drawn lately, newest last.
    lenses: Vec<(Rig, Arc<Stitch>, wgpu::Buffer)>,
}

impl SphereStage {
    pub(crate) fn new(device: &wgpu::Device, layer_bgl: &wgpu::BindGroupLayout) -> Self {
        let lenses = format!("@group(1) @binding(1) var<uniform> sphere: array<vec4<f32>, {GPU_ENTRIES}>;\n");
        let source = [include_str!("composite.wgsl"), include_str!("planes.wgsl"), &lenses, LENS_WGSL, include_str!("sphere.wgsl")].concat();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sphere"), source: wgpu::ShaderSource::Wgsl(source.into()) });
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
                let contents = gpu_params(&pass.rig, &pass.stitch);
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
