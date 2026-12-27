//! Decoded VideoToolbox pictures drawn where the media engine left them, without a copy.
//!
//! Each plane of a decoder's IOSurface-backed pixel buffer becomes a Metal texture over the same
//! memory (CoreVideo's texture cache), wrapped as a wgpu texture: R8 / RG8 for 8-bit pictures,
//! R16 / RG16 for 10-bit ones, whose codes sit in the high bits. Copying a 4K 10-bit picture out
//! on the CPU and uploading it again would move 25 MB twice.
//!
//! A picture is held until wgpu destroys its textures, which it does only after the GPU has
//! finished every submission that reads them. So the decoder's pool cannot hand the buffer out
//! again while a frame still draws from it. When a picture cannot be wrapped, the route turns
//! itself off and pictures are copied as before.
//!
//! The import is adapted from FilmCraft proposal #6320 by prajwal-395.

use std::ffi::c_void;
use std::ptr::{NonNull, null};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use filmcraft_gpu::Nv12Textures;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFRetained, CFType};
use objc2_core_video::CVImageBuffer;
use objc2_metal::{MTLPixelFormat, MTLTexture, MTLTextureType};

type CFTypeRef = *const c_void;
type CVReturn = i32;

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVMetalTextureCacheCreate(alloc: CFTypeRef, cache_attributes: CFTypeRef, device: *const c_void, texture_attributes: CFTypeRef, out: *mut CFTypeRef) -> CVReturn;
    fn CVMetalTextureCacheCreateTextureFromImage(
        alloc: CFTypeRef,
        cache: CFTypeRef,
        image: CFTypeRef,
        texture_attributes: CFTypeRef,
        format: usize,
        width: usize,
        height: usize,
        plane: usize,
        out: *mut CFTypeRef,
    ) -> CVReturn;
    fn CVMetalTextureCacheFlush(cache: CFTypeRef, options: u64);
    fn CVMetalTextureGetTexture(texture: CFTypeRef) -> *mut c_void;
}

/// An owned CoreFoundation reference, released on drop.
struct Cf(CFRetained<CFType>);

// SAFETY: CoreFoundation reference counting is atomic, and a CVMetalTexture or its cache may be
// used and released from any thread.
unsafe impl Send for Cf {}
// SAFETY: as above.
unsafe impl Sync for Cf {}

impl Cf {
    /// Take over a "Create"-rule reference.
    fn own(raw: CFTypeRef) -> Option<Cf> {
        // SAFETY: callers pass the +1 reference of a CoreVideo "Create" call, or null.
        NonNull::new(raw as *mut CFType).map(|p| Cf(unsafe { CFRetained::from_raw(p) }))
    }

    fn raw(&self) -> CFTypeRef {
        CFRetained::as_ptr(&self.0).as_ptr() as CFTypeRef
    }
}

/// A decoded picture's pixel buffer, kept alive.
pub(crate) struct Picture(CFRetained<CVImageBuffer>);

// SAFETY: a CVPixelBuffer may be retained, released, locked for reading and imported from any
// thread; nothing writes to it once the decoder has emitted it.
unsafe impl Send for Picture {}
// SAFETY: as above.
unsafe impl Sync for Picture {}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CVPixelBuffer")
    }
}

impl Picture {
    pub(crate) fn keep(buffer: &CVImageBuffer) -> Picture {
        // SAFETY: `buffer` is a live CoreFoundation object; retaining it adds our own reference.
        Picture(unsafe { CFRetained::retain(NonNull::from(buffer)) })
    }

    pub(crate) fn buffer(&self) -> &CVImageBuffer {
        &self.0
    }
}

/// The compositor's device and CoreVideo's texture cache for it.
struct Bridge {
    device: wgpu::Device,
    cache: Cf,
    enabled: Arc<AtomicBool>,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();

/// Keep decoded pictures on `device`, the compositor's. The returned flag says whether they are
/// kept; it turns off for good when a picture cannot be wrapped. `None` when `device` cannot do it.
pub fn install(device: &wgpu::Device) -> Option<Arc<AtomicBool>> {
    let bridge = match Bridge::new(device) {
        Ok(bridge) => bridge,
        Err(why) => {
            log::info!("decoded pictures are copied to the GPU: {why}");
            return None;
        }
    };
    let enabled = bridge.enabled.clone();
    BRIDGE.set(bridge).ok()?;
    log::info!("decoded pictures stay on the GPU");
    Some(enabled)
}

pub(crate) fn active() -> bool {
    BRIDGE.get().is_some_and(|bridge| bridge.enabled.load(Ordering::Relaxed))
}

/// The luma and CbCr planes of a biplanar 4:2:0 `picture` of `size` as textures over its memory.
pub(crate) fn wrap(picture: &Arc<Picture>, size: (u32, u32), bits: u32) -> Option<Nv12Textures> {
    let bridge = BRIDGE.get()?;
    match bridge.wrap(picture, size, bits) {
        Ok(textures) => Some(textures),
        Err(why) => {
            if bridge.enabled.swap(false, Ordering::Relaxed) {
                log::warn!("decoded pictures are copied to the GPU from now on: {why}");
            }
            None
        }
    }
}

impl Bridge {
    fn new(device: &wgpu::Device) -> Result<Bridge, String> {
        if !device.features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
            return Err("the GPU device has no 16-bit normalized textures".into());
        }
        // SAFETY: the raw device is only read during this call, while `device` lives.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }.ok_or("the GPU device is not a Metal device")?;
        let raw: *const c_void = Retained::as_ptr(hal.raw_device()).cast();
        let mut cache: CFTypeRef = null();
        // SAFETY: a texture cache over a live MTLDevice, which the cache retains.
        let status = unsafe { CVMetalTextureCacheCreate(null(), null(), raw, null(), &mut cache) };
        let cache = Cf::own(cache).filter(|_| status == 0).ok_or_else(|| format!("CoreVideo made no Metal texture cache ({status})"))?;
        Ok(Bridge { device: device.clone(), cache, enabled: Arc::new(AtomicBool::new(true)) })
    }

    fn wrap(&self, picture: &Arc<Picture>, (w, h): (u32, u32), bits: u32) -> Result<Nv12Textures, String> {
        let (luma, chroma) = if bits == 8 {
            ((wgpu::TextureFormat::R8Unorm, MTLPixelFormat::R8Unorm), (wgpu::TextureFormat::Rg8Unorm, MTLPixelFormat::RG8Unorm))
        } else {
            ((wgpu::TextureFormat::R16Unorm, MTLPixelFormat::R16Unorm), (wgpu::TextureFormat::Rg16Unorm, MTLPixelFormat::RG16Unorm))
        };
        let y = self.plane(picture, 0, luma, (w, h))?;
        let uv = self.plane(picture, 1, chroma, (w / 2, h / 2))?;
        // SAFETY: a live cache; this drops what it holds for textures already released.
        unsafe { CVMetalTextureCacheFlush(self.cache.raw(), 0) };
        Ok(Nv12Textures { device: self.device.clone(), y: y.create_view(&Default::default()), uv: uv.create_view(&Default::default()), bits })
    }

    fn plane(&self, picture: &Arc<Picture>, plane: usize, (format, metal): (wgpu::TextureFormat, MTLPixelFormat), (w, h): (u32, u32)) -> Result<wgpu::Texture, String> {
        let image: CFTypeRef = std::ptr::from_ref(picture.buffer()).cast();
        let mut cv: CFTypeRef = null();
        // SAFETY: the cache and the pixel buffer are live; the out reference is +1.
        let status = unsafe {
            CVMetalTextureCacheCreateTextureFromImage(null(), self.cache.raw(), image, null(), metal.0 as usize, w as usize, h as usize, plane, &mut cv)
        };
        let cv = Cf::own(cv).filter(|_| status == 0).ok_or_else(|| format!("CoreVideo made no texture of plane {plane} ({status})"))?;
        // SAFETY: the texture the CVMetalTexture owns (+0), retained here for wgpu.
        let raw = unsafe { Retained::retain(CVMetalTextureGetTexture(cv.raw()).cast::<ProtocolObject<dyn MTLTexture>>()) }
            .ok_or_else(|| format!("plane {plane} has no Metal texture"))?;
        // Both live as long as wgpu keeps the texture, which outlasts every submission reading it.
        let held = picture.clone();
        let keep = move || {
            drop(cv);
            drop(held);
        };
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        // SAFETY: `raw` is a 2D, one-level, one-layer texture of `format` and `size` on this
        // device, readable by shaders; `keep` holds what it lives in.
        let texture = unsafe {
            let hal = wgpu::hal::metal::Device::texture_from_raw(
                raw,
                format,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu::hal::CopyExtent { width: w, height: h, depth: 1 },
                Some(Box::new(keep)),
            );
            self.device.create_texture_from_hal::<wgpu::hal::api::Metal>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("decoded plane"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::wgt::TextureUses::RESOURCE,
            )
        };
        Ok(texture)
    }
}
