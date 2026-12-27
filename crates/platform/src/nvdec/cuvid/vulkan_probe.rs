//! Exercise the actual resident output and its lazy CPU fallback with B-frames and a seek.

use filmcraft_codecs::{
    VideoDecoder,
    hw::{NalStreamInfo, StreamInfo},
};
use filmcraft_frame::{PixelData, with_resident_nv12};
use wgpu::{Backends, DeviceDescriptor, Features, Instance, InstanceDescriptor};

use crate::nvdec::{NvDecoder, vulkan};

#[path = "../../../tests/it/common/mod.rs"]
mod fixtures;

#[test]
fn nvdec_feeds_vulkan_plane_textures_without_host_pixels() {
    if std::env::var_os("FILMCRAFT_TEST_NVDEC_VULKAN").is_none() {
        eprintln!("Set FILMCRAFT_TEST_NVDEC_VULKAN=1 on Linux or Windows with NVIDIA to require the hardware oracle");
        return;
    }
    let instance = Instance::new(InstanceDescriptor { backends: Backends::VULKAN, ..InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(Backends::VULKAN));
    let open = || {
        adapters
            .iter()
            .filter(|a| a.get_info().vendor == 0x10de)
            .find_map(|adapter| {
                // 10-bit pictures need 16-bit normalised planes, as the app's own device asks for them
                let desc = DeviceDescriptor { required_features: adapter.features() & Features::TEXTURE_FORMAT_16BIT_NORM, ..Default::default() };
                vulkan::open_device(adapter, &desc).expect("open interop device")
            })
            .expect("matching NVIDIA Vulkan device")
    };
    let (device, queue) = open();
    // first, so the process-wide bridge cannot have been set up by the matching pair
    let (_other_device, other_queue) = open();
    assert!(vulkan::install(&device, &other_queue).is_none(), "a queue of another device must be refused");
    assert!(vulkan::install(&device, &queue).is_some());

    let ffmpeg = filmcraft_testkit::ffmpeg().expect("ffmpeg required for the NVDEC oracle");
    // Generated Rec.709 test patterns with two closed GOPs and B-pictures: an 8-bit H.264 clip, and
    // the 10-bit H.265 that phones and action cameras record.
    for (name, codec, params, pixels) in [
        ("nvdec_vulkan_4k.mp4", "libx264", ["-x264-params", "bframes=2:keyint=8:min-keyint=8:scenecut=0"], "yuv420p"),
        ("nvdec_vulkan_4k_hevc10.mp4", "libx265", ["-x265-params", "bframes=2:keyint=8:min-keyint=8:scenecut=0:open-gop=0:log-level=error"], "yuv420p10le"),
    ] {
        let source = ["-f", "lavfi", "-i", "testsrc2=s=3840x2160:r=60", "-frames:v", "16", "-c:v", codec, "-preset", "veryfast"];
        let colour = ["-pix_fmt", pixels, "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"];
        let args: Vec<&str> = source.into_iter().chain(params).chain(colour).collect();
        let path = fixtures::fixture(&ffmpeg, name, &args).unwrap_or_else(|| panic!("{name}"));
        let stream = fixtures::read_stream(&path);
        let info = NalStreamInfo::from_entry(&stream.entry).unwrap().unwrap();
        let mut reference = NvDecoder::new(StreamInfo::Nal(info.clone())).expect("NVDEC reference");
        let mut candidate = NvDecoder::new(StreamInfo::Nal(info)).expect("NVDEC Vulkan candidate");
        let second_key = stream.sync.iter().enumerate().skip(1).find(|(_, sync)| **sync).expect("second GOP").0;
        for start in [0, second_key] {
            let samples = &stream.samples[start..];
            reference.reset();
            candidate.reset();
            let expected = fixtures::decode_all(&mut reference, samples);
            let mut resident = with_resident_nv12(true, || fixtures::decode_all(&mut candidate, samples));
            assert_eq!(resident.len(), samples.len());
            for frame in &mut resident {
                assert!(matches!(frame.frame.data, PixelData::Nv12(_)), "{name}: NVDEC fell back to the host");
                frame.frame = frame.frame.cpu_pixels().expect("read Vulkan planes for comparison");
            }
            fixtures::assert_same(name, &resident, &expected);
        }
    }
}
