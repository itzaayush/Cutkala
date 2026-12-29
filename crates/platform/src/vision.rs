//! Finding people and objects with Apple's Vision framework, for Remove Background
//! ([`filmcraft_render::matte`]): `VNGeneratePersonSegmentationRequest` (macOS 12), which goes from picture to
//! picture of a clip and so holds its edges still, and `VNGenerateForegroundInstanceMaskRequest` (macOS 14) for
//! whatever stands out.
//!
//! Vision's classes are looked up by name as they are used, so a system without them simply doesn't offer this.

use std::ptr::NonNull;

use filmcraft_render::matte::{Maker, Mask, Matter, Subject};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
/// `kCVPixelFormatType_OneComponent8` and `kCVPixelFormatType_OneComponent32Float`.
const GREY: u32 = u32::from_be_bytes(*b"L008");
const GREY_FLOAT: u32 = u32::from_be_bytes(*b"L00f");
/// `VNGeneratePersonSegmentationRequestQualityLevelBalanced`.
const BALANCED: usize = 1;
/// `kCGImagePropertyOrientationUp`.
const UP: u32 = 1;
/// Masks are kept no wider than this.
const WIDEST: usize = 640;

/// A picture for Vision to look at.
fn pixel_buffer(w: usize, h: usize, rgba: &[u8]) -> Result<CFRetained<CVPixelBuffer>, String> {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Err("an empty picture".into());
    }
    let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
    // SAFETY: `out` is a valid place for the new buffer; no attributes are passed.
    let status = unsafe { CVPixelBufferCreate(None, w, h, BGRA, None, NonNull::from(&mut out)) };
    let buffer = NonNull::new(out).filter(|_| status == 0).ok_or_else(|| format!("CVPixelBufferCreate failed ({status})"))?;
    // SAFETY: a created buffer is returned retained; `CFRetained` takes that reference over.
    let buffer = unsafe { CFRetained::from_raw(buffer) };
    // SAFETY: the buffer is valid, and unlocked below with the same flags.
    if unsafe { CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags(0)) } != 0 {
        return Err("a picture could not be written".into());
    }
    let (base, stride) = (CVPixelBufferGetBaseAddress(&buffer).cast::<u8>(), CVPixelBufferGetBytesPerRow(&buffer));
    let fits = !base.is_null() && stride >= w * 4;
    if fits {
        // SAFETY: while the buffer is locked, CoreVideo maps `stride * h` bytes from its base address, and nothing
        // else reads or writes them.
        let to = unsafe { std::slice::from_raw_parts_mut(base, stride * h) };
        for (to, from) in to.chunks_exact_mut(stride).zip(rgba.chunks_exact(w * 4)) {
            for (t, [r, g, b, a]) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                *t = [*b, *g, *r, *a];
            }
        }
    }
    // SAFETY: locked above with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags(0)) };
    if fits { Ok(buffer) } else { Err("a picture could not be written".into()) }
}

/// The mask in `buffer`, thinned out to [`WIDEST`].
fn read_mask(buffer: &CVPixelBuffer) -> Result<Mask, String> {
    let (w, h, format) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), CVPixelBufferGetPixelFormatType(buffer));
    let bytes = match format {
        GREY => 1,
        GREY_FLOAT => 4,
        _ => return Err(format!("a mask of the unknown format {format:#x}")),
    };
    // SAFETY: the buffer is valid, and unlocked below with the same flags.
    if w == 0 || h == 0 || unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return Err("a mask could not be read".into());
    }
    let (base, stride) = (CVPixelBufferGetBaseAddress(buffer).cast::<u8>(), CVPixelBufferGetBytesPerRow(buffer));
    let mask = (!base.is_null() && stride >= w * bytes).then(|| {
        // SAFETY: while the buffer is locked, CoreVideo maps `stride * h` bytes from its base address.
        let from = unsafe { std::slice::from_raw_parts(base, stride * h) };
        let at = |x: usize, y: usize| {
            let p = &from[y * stride + x * bytes..][..bytes];
            match *p {
                [v] => u32::from(v),
                [a, b, c, d] => (f32::from_ne_bytes([a, b, c, d]).clamp(0.0, 1.0) * 255.0).round() as u32,
                _ => 0,
            }
        };
        let n = w.div_ceil(WIDEST);
        let (mw, mh) = ((w / n).max(1), (h / n).max(1));
        let mean = |i: usize| {
            let (x, y) = (i % mw * n, i / mw * n);
            let sum: u32 = (0..n * n).map(|k| at((x + k % n).min(w - 1), (y + k / n).min(h - 1))).sum();
            (sum / (n * n) as u32) as u8
        };
        Mask { w: mw, h: mh, alpha: (0..mw * mh).map(mean).collect() }
    });
    // SAFETY: locked above with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    mask.ok_or_else(|| "a mask could not be read".into())
}

fn class(name: &std::ffi::CStr) -> Result<&'static AnyClass, String> {
    AnyClass::get(name).ok_or_else(|| "this version of macOS can't find people in pictures".into())
}

fn made(class: &AnyClass) -> Result<Retained<AnyObject>, String> {
    // SAFETY: `new` of these classes takes nothing and returns a new object.
    let object: Option<Retained<AnyObject>> = unsafe { msg_send![class, new] };
    object.ok_or_else(|| "Vision could not be started".into())
}

fn list_of(request: &AnyObject) -> Result<Retained<AnyObject>, String> {
    let array = class(c"NSArray")?;
    // SAFETY: `+[NSArray arrayWithObject:]` with a valid object.
    Ok(unsafe { msg_send![array, arrayWithObject: request] })
}

/// The first of a request's results.
fn first_result(request: &AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: `results` of a request is an array or nil, `firstObject` of an array an object or nil.
    unsafe {
        let results: Option<Retained<AnyObject>> = msg_send![request, results];
        msg_send![&*results?, firstObject]
    }
}

/// Finds people. One request and one handler for all pictures of a clip, which Vision goes by to keep the mask
/// from flickering.
struct People {
    request: Retained<AnyObject>,
    handler: Retained<AnyObject>,
}

// SAFETY: requests and handlers may be used from any thread, by one at a time; `Matter` takes `&mut self`.
unsafe impl Send for People {}

impl People {
    fn new() -> Result<Self, String> {
        let request = made(class(c"VNGeneratePersonSegmentationRequest")?)?;
        // SAFETY: both are properties of the request, of these types.
        unsafe {
            let () = msg_send![&*request, setQualityLevel: BALANCED];
            let () = msg_send![&*request, setOutputPixelFormat: GREY];
        }
        Ok(Self { request, handler: made(class(c"VNSequenceRequestHandler")?)? })
    }
}

impl Matter for People {
    fn width(&self) -> u32 {
        1024
    }

    fn mask(&mut self, w: usize, h: usize, rgba: &[u8]) -> Result<Mask, String> {
        objc2::rc::autoreleasepool(|_| {
            let picture = pixel_buffer(w, h, rgba)?;
            let requests = list_of(&self.request)?;
            let no_error = std::ptr::null_mut::<*mut AnyObject>();
            // SAFETY: `-[VNSequenceRequestHandler performRequests:onCVPixelBuffer:orientation:error:]` with valid
            // objects; NULL for the error is allowed.
            let done: bool = unsafe { msg_send![&*self.handler, performRequests: &*requests, onCVPixelBuffer: &*picture, orientation: UP, error: no_error] };
            if !done {
                return Err("Vision could not look at a picture".into());
            }
            // a picture without anyone in it may have no result
            let Some(result) = first_result(&self.request) else { return Ok(Mask { w: 1, h: 1, alpha: vec![0] }) };
            // SAFETY: the result is a `VNPixelBufferObservation`, whose `pixelBuffer` lives as long as it does.
            let mask: *const CVPixelBuffer = unsafe { msg_send![&*result, pixelBuffer] };
            // SAFETY: as above, or nil.
            read_mask(unsafe { mask.as_ref() }.ok_or("Vision gave no mask")?)
        })
    }

    fn restart(&mut self) {
        if let Ok(new) = Self::new() {
            *self = new;
        }
    }
}

/// Finds whatever stands out from the background, in each picture by itself.
struct Objects;

impl Matter for Objects {
    fn width(&self) -> u32 {
        1024
    }

    fn mask(&mut self, w: usize, h: usize, rgba: &[u8]) -> Result<Mask, String> {
        objc2::rc::autoreleasepool(|_| {
            let nothing = || Ok(Mask { w: 1, h: 1, alpha: vec![0] });
            let picture = pixel_buffer(w, h, rgba)?;
            let request = made(class(c"VNGenerateForegroundInstanceMaskRequest")?)?;
            let requests = list_of(&request)?;
            let options = made(class(c"NSDictionary")?)?;
            // SAFETY: `+alloc` and `-[VNImageRequestHandler initWithCVPixelBuffer:options:]` with a valid picture and
            // an empty dictionary.
            let handler: Option<Retained<AnyObject>> = unsafe {
                let new: objc2::rc::Allocated<AnyObject> = msg_send![class(c"VNImageRequestHandler")?, alloc];
                msg_send![new, initWithCVPixelBuffer: &*picture, options: &*options]
            };
            let handler = handler.ok_or("Vision could not be started")?;
            let no_error = std::ptr::null_mut::<*mut AnyObject>();
            // SAFETY: `-[VNImageRequestHandler performRequests:error:]`; NULL for the error is allowed.
            let done: bool = unsafe { msg_send![&*handler, performRequests: &*requests, error: no_error] };
            if !done {
                return Err("Vision could not look at a picture".into());
            }
            let Some(result) = first_result(&request) else { return nothing() };
            // SAFETY: the result is a `VNInstanceMaskObservation`: `allInstances` is an index set, and
            // `generateScaledMaskForImageForInstances:fromRequestHandler:error:` gives a new buffer the size of the
            // picture, or NULL. Its name begins with neither `new`, `copy` nor `create`, but the header marks it
            // `CF_RETURNS_RETAINED`.
            let mask: *mut CVPixelBuffer = unsafe {
                let all: Option<Retained<AnyObject>> = msg_send![&*result, allInstances];
                let Some(all) = all else { return nothing() };
                msg_send![&*result, generateScaledMaskForImageForInstances: &*all, fromRequestHandler: &*handler, error: no_error]
            };
            let Some(mask) = NonNull::new(mask) else { return Err("Vision gave no mask".into()) };
            // SAFETY: returned retained, see above.
            let mask = unsafe { CFRetained::from_raw(mask) };
            read_mask(&mask)
        })
    }
}

fn boxed<M: Matter + 'static>(m: Result<M, String>) -> Result<Box<dyn Matter>, String> {
    m.map(|m| Box::new(m) as Box<dyn Matter>)
}

/// Offer what this version of macOS has.
pub fn register() {
    if AnyClass::get(c"VNGeneratePersonSegmentationRequest").is_some() {
        filmcraft_render::matte::register(Maker { id: "vision-people", subject: Subject::Person, model: false, open: |_| boxed(People::new()) });
    }
    if AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest").is_some() {
        filmcraft_render::matte::register(Maker { id: "vision-objects", subject: Subject::Object, model: false, open: |_| boxed(Ok(Objects)) });
    }
}
