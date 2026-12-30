//! Exports composited on the graphics chip. Also part of the Android app (pps/cutkala-android).

/// The GPU export frame renderer (filmcraft-gpu's off-screen compositor behind filmcraft-export's
/// frame-renderer hook): exports with GPU rendering Auto composite on the GPU and fall back to the
/// CPU reference renderer wherever it cannot.
struct GpuFrameRenderer(filmcraft_gpu::ExportRenderer);

impl filmcraft_export::FrameRenderer for GpuFrameRenderer {
    fn render(
        &mut self,
        project: &filmcraft_project::Project,
        seq: filmcraft_project::ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
    ) -> Option<filmcraft_render::Image> {
        self.0.render(project, seq, t, opts, sources)
    }

    fn caps(&self) -> filmcraft_render::plan::DeviceCaps {
        self.0.caps()
    }

    fn render_rgba8(
        &mut self,
        project: &filmcraft_project::Project,
        seq: filmcraft_project::ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
    ) -> Option<(usize, usize, Vec<u8>)> {
        self.0.render_rgba8(project, seq, t, opts, sources)
    }

    fn render_p010(
        &mut self,
        project: &filmcraft_project::Project,
        seq: filmcraft_project::ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
        encode: &filmcraft_export::GpuEncodeParams,
    ) -> Option<(usize, usize, Vec<u16>)> {
        self.0.render_p010(project, seq, t, opts, sources, encode)
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn render_gpu_rgba8(
        &mut self,
        project: &filmcraft_project::Project,
        seq: filmcraft_project::ItemId,
        t: filmcraft_time::Tick,
        opts: filmcraft_render::RenderOptions,
        sources: &dyn filmcraft_render::SourceProvider,
    ) -> Option<filmcraft_export::GpuRgba8Render> {
        Some(match self.0.render_gpu_rgba8(project, seq, t, opts, sources)? {
            filmcraft_gpu::ExportPicture::Resident { device, queue, texture } => {
                filmcraft_export::GpuRgba8Render::Resident(Box::new(NvencFrame(filmcraft_platform::nvenc::gpu::Frame { device, queue, texture })))
            }
            filmcraft_gpu::ExportPicture::Host(w, h, rgba) => filmcraft_export::GpuRgba8Render::Host(w, h, rgba),
        })
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
struct NvencFrame(filmcraft_platform::nvenc::gpu::Frame);

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
impl filmcraft_export::GpuRgba8Frame for NvencFrame {
    fn dimensions(&self) -> (u32, u32) {
        (self.0.texture.width(), self.0.texture.height())
    }

    fn encoder_input(&self) -> &dyn std::any::Any {
        &self.0
    }

    fn read_rgba8(&self) -> Option<Vec<u8>> {
        filmcraft_gpu::ExportRenderer::read_rgba8_texture(&self.0.device, &self.0.queue, &self.0.texture)
    }
}

/// Put the GPU renderer behind the export's frame-renderer hook.
pub fn register_gpu_frame_renderer() {
    filmcraft_export::register_frame_renderer(|| {
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        let renderer = filmcraft_gpu::ExportRenderer::new_with_shared_device(filmcraft_platform::nvenc::gpu::open_device)?;
        #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
        let renderer = filmcraft_gpu::ExportRenderer::new()?;
        Some(Box::new(GpuFrameRenderer(renderer)))
    });
}
