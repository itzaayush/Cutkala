//! Android's hardware video decoders and encoders (MediaCodec) for H.264 and H.265, 8- and 10-bit 4:2:0.
//!
//! Pictures are read from the codec's output buffers into system memory, which every device can do;
//! [`layout`] finds them there. A stream, a buffer layout or a device this does not take falls back
//! to our own decoders ([`crate::HybridDecoder`]).

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub mod layout;

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub mod packets;

#[cfg(target_os = "android")]
mod decoder;
#[cfg(target_os = "android")]
mod encoder;
#[cfg(target_os = "android")]
pub use decoder::{McDecoder, stream_info};
#[cfg(target_os = "android")]
pub use encoder::{encoder_factory, hevc_available, hevc_hdr_available};