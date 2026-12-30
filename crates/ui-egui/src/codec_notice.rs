//! Says once when Windows has no H.265 decoder for the graphics chip. Such a clip is then decoded by
//! the processor, which 4K is too much for, and nothing else tells why it plays in jumps. A PC with
//! an NVIDIA card never gets here: its driver decodes H.265 itself.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use crate::FilmcraftApp;
use crate::toasts::{Mood, Offer, Toast};

/// Microsoft's decoder for H.265, in its Store.
const ADD_ON: &str = "https://apps.microsoft.com/detail/9nmzlz57r3t7";

/// Whether one of the reasons a clip went to the processor is the missing add-on.
fn missing(causes: &[filmcraft_codecs::hw::HwDecline]) -> bool {
    causes.iter().any(|cause| cause.reason.contains("HEVC Video Extensions"))
}

/// Looks once a second, and tells the first time only.
pub(crate) fn tell(app: &mut FilmcraftApp, now: f64) {
    static TOLD: AtomicBool = AtomicBool::new(false);
    static LOOKED: AtomicU64 = AtomicU64::new(u64::MAX);
    let second = now.max(0.0) as u64;
    if TOLD.load(Relaxed) || LOOKED.swap(second, Relaxed) == second {
        return;
    }
    if missing(&filmcraft_codecs::hw::hw_declines().causes) && !TOLD.swap(true, Relaxed) {
        let toast = Toast::new(Mood::Plain, tl!("H.265 clips may stutter"))
            .detail(tl!("Install HEVC Video Extensions"))
            .offer(Offer::Link(ADD_ON.into()));
        app.toasts.push(toast);
    }
}

#[cfg(test)]
mod tests {
    use filmcraft_codecs::hw::HwDecline;

    fn cause(reason: &str) -> HwDecline {
        HwDecline { backend: "Media Foundation".into(), codec: "hevc".into(), width: 3840, height: 2160, reason: reason.into(), mid_stream: false, count: 1 }
    }

    #[test]
    fn only_the_missing_add_on_is_told() {
        assert!(super::missing(&[cause("profile not supported"), cause("no HEVC decoder MFT (the HEVC Video Extensions are not installed)")]));
        assert!(!super::missing(&[cause("profile not supported"), cause("no H.264 decoder MFT")]));
        assert!(!super::missing(&[]));
    }
}
