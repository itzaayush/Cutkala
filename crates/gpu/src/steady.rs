//! Steadied frames on the GPU (`steady.wgsl`): the source draw of a layer whose first op is
//! [`FxOp::Steady`](filmcraft_render::gpufx::FxOp::Steady).

use filmcraft_render::steady::Pass;
use wgpu::util::DeviceExt;

use crate::fx::FX_FORMAT;

pub(crate) struct SteadyStage {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

impl SteadyStage {
    pub(crate) fn new(device: &wgpu::Device, layer_bgl: &wgpu::BindGroupLayout) -> Self {
        let source = [include_str!("composite.wgsl"), include_str!("planes.wgsl"), include_str!("steady.wgsl")].concat();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("steady"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("steady"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("steady"),
            bind_group_layouts: &[Some(layer_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("steady"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_steady"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FX_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, bgl }
    }

    /// What draws a frame of `frame` pixels onto a working image of `size`: the pipeline and its second group
    /// of bindings.
    pub(crate) fn draw(&self, device: &wgpu::Device, pass: &Pass, frame: (u32, u32), size: (u32, u32), sharp: bool) -> (wgpu::RenderPipeline, wgpu::BindGroup) {
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let footprint = pass.footprint((f64::from(frame.0), f64::from(frame.1)), (w, h));
        let m = &pass.inv;
        let numbers = [m.a, m.c, m.e, 0.0, m.b, m.d, m.f, 0.0, w, h, footprint, f64::from(u8::from(sharp))].map(|v| v as f32);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("steady-path"),
            contents: bytemuck::cast_slice(&numbers),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("steady"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        (self.pipeline.clone(), group)
    }
}
