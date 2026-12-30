//! Decoded pictures kept on the GPU (macOS): read back, they are the pictures the decoder copies
//! out when nobody asked for the GPU route, in 8 and 10 bits. Skips without ffmpeg (fixture
//! generator), a Metal device or a hardware decoder.
#![cfg(target_os = "macos")]

use crate::common::{FIXTURES, assert_same, decode_all, named, no_video_chip, read_stream};
use filmcraft_codecs::DecodedFrame;
use filmcraft_frame::PixelData;

fn metal() -> Option<wgpu::Device> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    let descriptor = wgpu::DeviceDescriptor { required_features: filmcraft_gpu::optional_features(&adapter), ..Default::default() };
    pollster::block_on(adapter.request_device(&descriptor)).ok().map(|(device, _)| device)
}

#[test]
fn a_picture_kept_on_the_gpu_reads_back_as_the_copied_picture() {
    let ff = filmcraft_testkit::require_ffmpeg!();
    let Some(device) = metal() else {
        eprintln!("SKIPPED: no Metal device");
        return;
    };
    if filmcraft_platform::metal_surface::install(&device).is_none() {
        eprintln!("SKIPPED: this Metal device cannot keep decoded pictures");
        return;
    }
    let mut depths = std::collections::BTreeSet::new();
    for (name, _) in FIXTURES {
        let Some(path) = named(&ff, name) else { continue };
        let stream = read_stream(&path);
        let Some(Ok(mut hardware)) = filmcraft_platform::videotoolbox_factory(&stream.entry) else {
            eprintln!("SKIPPED {name}: no hardware decoder");
            continue;
        };
        let copied = decode_all(hardware.as_mut(), &stream.samples);
        if no_video_chip(hardware.as_ref()) {
            eprintln!("SKIPPED {name}: GitHub's virtual Mac offers this decoder without the chip for it");
            continue;
        }
        hardware.reset();
        let kept = filmcraft_frame::with_resident_nv12(true, || decode_all(hardware.as_mut(), &stream.samples));
        // the virtual Mac's decoder may also give up on this pass only
        if no_video_chip(hardware.as_ref()) {
            eprintln!("SKIPPED {name}: GitHub's virtual Mac offers this decoder without the chip for it");
            continue;
        }
        assert!(kept.iter().all(|picture| matches!(picture.frame.data, PixelData::Nv12(_))), "{name}: every picture stays on the GPU");
        let back: Vec<DecodedFrame> =
            kept.iter().map(|picture| DecodedFrame { pts: picture.pts, frame: picture.frame.cpu_pixels().expect("the planes"), draft: picture.draft }).collect();
        assert_same(name, &back, &copied);
        depths.extend(kept.first().and_then(|picture| if let PixelData::Nv12(surface) = &picture.frame.data { Some(surface.bits()) } else { None }));
    }
    eprintln!("checked bit depths: {depths:?}");
}
