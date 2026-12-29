//! The end of an HDR export on the graphics chip: the composited picture (`Rgba16Float`, linear light in
//! BT.2020, 1.0 = 203 cd/m²) as 10-bit 4:2:0 in PQ or HLG, laid out as P010 (what hardware encoders
//! read), so that neither the float picture nor its conversion passes through the processor. The sums
//! are those of [`filmcraft_color::OutputTransform::encode`] and `filmcraft_export::rgbf_to_yuv420_10`.

use filmcraft_color::transform::GpuEncodeParams;

const WGSL: &str = include_str!("hdr_out.wgsl");

pub(crate) struct HdrOut {
    luma: wgpu::RenderPipeline,
    chroma: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    targets: Option<Targets>,
}

struct Targets {
    size: (u32, u32),
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    buffer: wgpu::Buffer,
    /// Bytes a row takes in `buffer`, the same for both planes.
    pitch: u32,
}

impl HdrOut {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("hdr-out"), source: wgpu::ShaderSource::Wgsl(WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hdr-out"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, ..crate::tex_entry(0) },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hdr-out"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("hdr-out"),
                layout: Some(&pipelines),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self { luma: pipeline("fs_luma", wgpu::TextureFormat::R16Uint), chroma: pipeline("fs_chroma", wgpu::TextureFormat::Rg16Uint), layout, targets: None }
    }

    fn targets(&mut self, device: &wgpu::Device, (w, h): (u32, u32)) -> Option<&Targets> {
        if self.targets.as_ref().is_none_or(|t| t.size != (w, h)) {
            let texture = |width, height, format| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("hdr-out"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let pitch = w.checked_mul(2)?.checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)?;
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hdr-out"),
                size: u64::from(pitch) * u64::from(h / 2) * 3,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.targets = Some(Targets {
                size: (w, h),
                luma: texture(w, h, wgpu::TextureFormat::R16Uint),
                chroma: texture(w / 2, h / 2, wgpu::TextureFormat::Rg16Uint),
                buffer,
                pitch,
            });
        }
        self.targets.as_ref()
    }

    /// Record the conversion of `picture` (`size`, even) and its copy to the read-back buffer.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        picture: &wgpu::TextureView,
        size: (u32, u32),
        p: &GpuEncodeParams,
    ) -> Option<()> {
        if size.0 == 0 || size.1 == 0 || !size.0.is_multiple_of(2) || !size.1.is_multiple_of(2) {
            return None;
        }
        self.targets(device, size)?;
        let t = self.targets.as_ref()?;
        let [r, g, b] = p.weights;
        let words = [p.scale, p.inverse_exponent.unwrap_or(0.0), if p.inverse_exponent.is_some() { 1.0 } else { 0.0 }, 0.0, r, g, b, 0.0];
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hdr-out"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        uniform.slice(..).get_mapped_range_mut().ok()?.copy_from_slice(bytemuck::cast_slice(&words));
        uniform.unmap();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hdr-out"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(picture) },
                wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
            ],
        });
        for (pipeline, target) in [(&self.luma, &t.luma), (&self.chroma, &t.chroma)] {
            let view = target.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hdr-out"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        for (texture, offset) in [(&t.luma, 0), (&t.chroma, u64::from(t.pitch) * u64::from(size.1))] {
            let extent = texture.size();
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: &t.buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(t.pitch), rows_per_image: Some(extent.height) },
                },
                extent,
            );
        }
        Some(())
    }

    /// The picture recorded last, once `submission` is done: luma rows, then rows of Cb, Cr pairs. A
    /// failed read-back drops the buffer, which then can't be left mapped.
    pub fn read(&mut self, device: &wgpu::Device, submission: wgpu::SubmissionIndex) -> Option<(u32, u32, Vec<u16>)> {
        let t = self.targets.take()?;
        let (w, h) = t.size;
        let slice = t.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        crate::wait_submission_mapped(device, Some(submission), &rx)?;
        let mut out = filmcraft_frame::pool::take_u16(w as usize * h as usize / 2 * 3);
        {
            let data = slice.get_mapped_range().ok()?;
            for line in data.chunks_exact(t.pitch as usize) {
                out.extend_from_slice(bytemuck::cast_slice(line.get(..w as usize * 2)?));
            }
        }
        t.buffer.unmap();
        self.targets = Some(t);
        Some((w, h, out))
    }
}