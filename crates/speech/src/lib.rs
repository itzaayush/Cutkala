//! Cutkala's speech recognition.
//!
//! [`catalogue`] lists the models the app offers for captions beside craft-asr's own; they are
//! downloaded once, after the user agrees, and work offline afterwards. [`load`] gives a
//! [`Transcriber`](craft_asr::transcribe::Transcriber) for any of them: quantised Whisper
//! ([`engine`], feature `candle`) on Metal where there is a graphics chip that passes a short test,
//! else on the processor. craft-asr supplies the tokenizer, the spectrogram, the word tightening
//! and the download.

#[cfg(feature = "candle")]
mod align;
pub mod catalogue;
#[cfg(feature = "candle")]
pub mod engine;
#[cfg(feature = "candle")]
mod net;
pub mod pieces;
#[cfg(feature = "candle")]
mod weights;

use craft_asr::transcribe::{self as asr, SpeechError, Transcriber};

/// The language code for Hindi written in Latin letters.
pub const HINGLISH: &str = "hi-Latn";

/// The recogniser for model `id`, from its folder in `models_dir`. Every file is checked against the
/// catalogue's SHA-256 as it is read.
pub fn load(models_dir: &std::path::Path, id: &str) -> Result<std::sync::Arc<dyn Transcriber>, SpeechError> {
    let Some(m) = catalogue::own(id) else { return asr::load(models_dir, id) };
    #[cfg(feature = "candle")]
    {
        Ok(std::sync::Arc::new(engine::Whisper::load(&asr::models::model_dir(models_dir, m), m)?))
    }
    #[cfg(not(feature = "candle"))]
    {
        let _ = m;
        Err(SpeechError::Unavailable("built without the `candle` feature".into()))
    }
}
