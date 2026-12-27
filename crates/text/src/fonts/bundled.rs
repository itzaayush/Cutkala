//! The bundled title fonts (SIL OFL 1.1; licences in `assets/fonts/licenses`, details in the
//! `.attribution` beside each file). The web build leaves the files out: they would triple its size.

/// A family that is always there, for a font list sorted by mood.
#[derive(Clone, Copy, Debug)]
pub struct BundledFont {
    pub family: &'static str,
    /// One of [`MOODS`].
    pub mood: &'static str,
    /// A few words that show the family well, in a script it covers.
    pub sample: &'static str,
    /// Its files; empty for the interface fonts registered apart.
    pub files: &'static [&'static [u8]],
}

pub const MOODS: &[&str] = &["Minimal", "Elegant", "Bold", "Playful", "Handwritten", "Tech", "Hindi"];

#[cfg(not(target_arch = "wasm32"))]
macro_rules! files {
    ($($file:literal)*) => { &[$(include_bytes!(concat!("../../../../assets/fonts/", $file, ".ttf"))),*] };
}
#[cfg(target_arch = "wasm32")]
macro_rules! files {
    ($($file:literal)*) => {
        &[]
    };
}

const fn f(family: &'static str, mood: &'static str, sample: &'static str, files: &'static [&'static [u8]]) -> BundledFont {
    BundledFont { family, mood, sample, files }
}

/// Every bundled family, by mood.
#[rustfmt::skip]
pub static BUNDLED: &[BundledFont] = &[
    f("Inter", "Minimal", "Quiet confidence", files!()),
    f("Manrope", "Minimal", "Less, but better", files!("Manrope-Variable")),
    f("Plus Jakarta Sans", "Minimal", "Made with care", files!("PlusJakartaSans-Variable")),
    f("Outfit", "Minimal", "Simply beautiful", files!("Outfit-Variable")),
    f("Urbanist", "Minimal", "City stories", files!("Urbanist-Variable")),
    f("DM Sans", "Minimal", "Good morning", files!("DMSans-Variable")),
    f("Figtree", "Minimal", "Fresh start", files!("Figtree-Variable")),
    f("Instrument Sans", "Minimal", "New collection", files!("InstrumentSans-Variable")),
    f("Lexend", "Minimal", "Easy to read", files!("Lexend-Variable")),
    f("Montserrat", "Minimal", "Weekend plans", files!("Montserrat-Variable")),
    f("Poppins", "Minimal", "Hello, नमस्ते", files!("Poppins-Regular" "Poppins-Medium" "Poppins-SemiBold" "Poppins-Bold" "Poppins-ExtraBold" "Poppins-Black")),
    f("Playfair Display", "Elegant", "The art of living", files!("PlayfairDisplay-Variable" "PlayfairDisplay-Italic-Variable")),
    f("Fraunces", "Elegant", "Soft and warm", files!("Fraunces-Variable")),
    f("Bodoni Moda", "Elegant", "An evening out", files!("BodoniModa-Variable")),
    f("Instrument Serif", "Elegant", "A quiet moment", files!("InstrumentSerif-Regular" "InstrumentSerif-Italic")),
    f("DM Serif Display", "Elegant", "Once upon a time", files!("DMSerifDisplay-Regular")),
    f("Italiana", "Elegant", "La dolce vita", files!("Italiana-Regular")),
    f("Cormorant Garamond", "Elegant", "Timeless grace", files!("CormorantGaramond-Variable")),
    f("Noto Serif", "Elegant", "Chapter one", files!()),
    f("Bebas Neue", "Bold", "BIG NEWS", files!("BebasNeue-Regular")),
    f("Anton", "Bold", "DO NOT MISS", files!("Anton-Regular")),
    f("Archivo Black", "Bold", "Watch this", files!("ArchivoBlack-Regular")),
    f("Oswald", "Bold", "Top stories", files!("Oswald-Variable")),
    f("League Gothic", "Bold", "FULL STRENGTH", files!("LeagueGothic-Variable")),
    f("Unbounded", "Bold", "Go further", files!("Unbounded-Variable")),
    f("Syne", "Bold", "Art school", files!("Syne-Variable")),
    f("Rubik Mono One", "Playful", "GAME ON", files!("RubikMonoOne-Regular")),
    f("Bangers", "Playful", "KABOOM!", files!("Bangers-Regular")),
    f("Bricolage Grotesque", "Playful", "Mix and match", files!("BricolageGrotesque-Variable")),
    f("Caveat", "Handwritten", "Notes to self", files!("Caveat-Variable")),
    f("Dancing Script", "Handwritten", "With love", files!("DancingScript-Variable")),
    f("Pacifico", "Handwritten", "Summer days", files!("Pacifico-Regular")),
    f("Sacramento", "Handwritten", "Forever yours", files!("Sacramento-Regular")),
    f("Great Vibes", "Handwritten", "Save the date", files!("GreatVibes-Regular")),
    f("Sora", "Tech", "Next generation", files!("Sora-Variable")),
    f("Space Grotesk", "Tech", "Launch day", files!("SpaceGrotesk-Variable")),
    f("Geist", "Tech", "Ship it today", files!("Geist-Variable")),
    f("Space Mono", "Tech", "v2.0 is live", files!("SpaceMono-Regular" "SpaceMono-Bold")),
    f("JetBrains Mono", "Tech", "let it = run();", files!()),
    f("Hind", "Hindi", "आज की कहानी", files!("Hind-Regular" "Hind-Medium" "Hind-Bold")),
    f("Mukta", "Hindi", "नई शुरुआत", files!("Mukta-Regular" "Mukta-Bold")),
    f("Baloo 2", "Hindi", "मज़ेदार पल", files!("Baloo2-Variable")),
    f("Kalam", "Hindi", "दिल से", files!("Kalam-Regular" "Kalam-Bold")),
    f("Tillana", "Hindi", "मीठी यादें", files!("Tillana-Regular" "Tillana-Bold")),
    f("Yatra One", "Hindi", "यात्रा शुरू", files!("YatraOne-Regular")),
    f("Rozha One", "Hindi", "बड़ी ख़बर", files!("RozhaOne-Regular")),
];
