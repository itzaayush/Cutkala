//! Colour and font themes for titles.
//!
//! A theme names what a colour is *for* ([`Ink`]), not where it goes: a style asks for "the accent"
//! or "the words over the picture" and gets the theme's answer, so any style goes with any theme.
//! Words that stand on the picture itself are always light ([`TextTheme::over_video`]), whatever the
//! theme's paper is, since footage is mostly darker than white.

use serde::{Deserialize, Serialize};

use crate::HexColor;

/// A font as a theme sets it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Face {
    pub family: String,
    pub style: String,
    /// Weight of a variable font, 0 = as the style says.
    pub weight: f64,
    /// Letter spacing in 1/1000 em.
    pub tracking: f64,
    pub caps: bool,
}

impl Default for Face {
    fn default() -> Self {
        Face { family: "Inter".into(), style: "Regular".into(), weight: 0.0, tracking: 0.0, caps: false }
    }
}

impl Face {
    fn new(family: &str, weight: f64, tracking: f64) -> Face {
        Face { family: family.into(), style: "Regular".into(), weight, tracking, caps: false }
    }
    fn cut(family: &str, style: &str) -> Face {
        Face { family: family.into(), style: style.into(), ..Face::default() }
    }
    fn caps(self) -> Face {
        Face { caps: true, ..self }
    }
    fn spaced(self, tracking: f64) -> Face {
        Face { tracking, ..self }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextTheme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mood: String,
    /// Words on the theme's own surface.
    pub text: HexColor,
    pub accent: HexColor,
    pub second: HexColor,
    pub surface: HexColor,
    /// Words in a box of the surface colour.
    pub on_surface: HexColor,
    /// Words right on the picture; without it the lighter of the words and the paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_picture: Option<HexColor>,
    #[serde(default)]
    pub heading: Face,
    #[serde(default)]
    pub body: Face,
    /// Corner rounding, 0 square to 1 pill.
    #[serde(default)]
    pub radius: f64,
}

/// What a colour is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// Words right on the picture.
    Text,
    Accent,
    Second,
    Surface,
    OnSurface,
    /// Words in a box of the accent colour.
    OnAccent,
    /// A box behind one lit word: the accent, dark or light enough for the words over the picture.
    Lit,
    /// A lit word itself: the accent, unless the other words have nearly that colour.
    Mark,
    /// Accented words right on the picture: the accent, light enough for dark footage.
    Bright,
    /// Accented words in a box of the surface colour.
    OnCard,
    /// An outline around words right on the picture.
    Edge,
}

impl Ink {
    const ALL: [(Ink, &'static str); 11] = [
        (Ink::Text, "text"),
        (Ink::Accent, "accent"),
        (Ink::Second, "second"),
        (Ink::Surface, "surface"),
        (Ink::OnSurface, "onsurface"),
        (Ink::OnAccent, "onaccent"),
        (Ink::Lit, "lit"),
        (Ink::Mark, "mark"),
        (Ink::Bright, "bright"),
        (Ink::OnCard, "oncard"),
        (Ink::Edge, "edge"),
    ];
    pub fn name(self) -> &'static str {
        Ink::ALL.iter().find(|(ink, _)| *ink == self).map_or("text", |(_, name)| name)
    }
    pub fn from_name(name: &str) -> Option<Ink> {
        Ink::ALL.iter().find(|(_, n)| *n == name).map(|(ink, _)| *ink)
    }
}

impl TextTheme {
    pub fn ink(&self, ink: Ink) -> HexColor {
        match ink {
            Ink::Text => self.over_video(),
            Ink::Accent => self.accent,
            Ink::Second => self.second,
            Ink::Surface => self.surface,
            Ink::OnSurface => self.on_surface,
            Ink::OnAccent => self.on(self.accent),
            Ink::Lit => readable_behind(self.accent, self.over_video()),
            Ink::Mark => {
                let far = |c: HexColor| {
                    let (a, b) = (oklch(c), oklch(self.over_video()));
                    (a[0] - b[0]).hypot(a[1] - b[1])
                };
                readable_behind(if far(self.accent) >= 0.1 { self.accent } else { self.second }, DARK_FOOTAGE)
            }
            Ink::Edge => {
                let dark = if luminance(self.surface) <= luminance(self.on_surface) { self.surface } else { self.on_surface };
                if contrast(dark, self.over_video()) >= 7.0 { dark } else { HexColor([18; 3]) }
            }
            Ink::Bright => readable_behind(self.accent, DARK_FOOTAGE),
            Ink::OnCard => {
                [self.accent, self.second].into_iter().find(|c| contrast(*c, self.surface) >= 4.5).unwrap_or_else(|| readable_behind(self.accent, self.surface))
            }
        }
    }

    /// The colour of words on the picture: the theme's own, else the lighter of the words and the paper; a theme with neither light gets near-white.
    pub fn over_video(&self) -> HexColor {
        if let Some(own) = self.on_picture {
            return own;
        }
        let light = if luminance(self.text) >= luminance(self.surface) { self.text } else { self.surface };
        if luminance(light) >= 0.6 { light } else { HexColor([250, 250, 250]) }
    }

    /// The theme's own colour that reads best on `ground`, else black or white.
    fn on(&self, ground: HexColor) -> HexColor {
        let best = |colours: &[HexColor]| colours.iter().copied().max_by(|a, b| contrast(*a, ground).total_cmp(&contrast(*b, ground)));
        let own = best(&[self.text, self.surface, self.on_surface]).unwrap_or(HexColor([0; 3]));
        if contrast(own, ground) >= 4.5 { own } else { best(&[own, HexColor([0; 3]), HexColor([255; 3])]).unwrap_or(own) }
    }

    /// A whole palette from one or two colours, with the fonts of `fonts`.
    pub fn from_colours(name: &str, main: HexColor, other: Option<HexColor>, fonts: &TextTheme) -> TextTheme {
        let [l, c, h] = oklch(main);
        let second = other.unwrap_or_else(|| {
            // a neighbour rather than the opposite: two loud opposites are hard to look at
            let light = if l > 0.72 { l - 0.18 } else { l + 0.16 };
            from_oklch([light.clamp(0.35, 0.9), (c * 0.75).clamp(0.02, 0.2), h + 48.0])
        });
        // a light colour stands on dark paper, a dark one on light paper
        let dark = l >= 0.62;
        let (surface, words) = if dark { ([0.2, 0.028], [0.97, 0.012]) } else { ([0.965, 0.014], [0.22, 0.035]) };
        let tint = |[l, most]: [f64; 2]| from_oklch([l, most.min(c * 0.3), h]);
        TextTheme {
            id: String::new(),
            name: name.into(),
            mood: "Mine".into(),
            text: tint(words),
            accent: main,
            second,
            surface: tint(surface),
            on_surface: tint(words),
            on_picture: None,
            heading: fonts.heading.clone(),
            body: fonts.body.clone(),
            radius: fonts.radius,
        }
    }

    /// A theme file, checked. The id is the reader's to give.
    pub fn from_json(text: &str) -> Result<TextTheme, String> {
        let mut theme: TextTheme = serde_json::from_str(text).map_err(|e| e.to_string())?;
        theme.name = theme.name.trim().chars().take(60).collect();
        if theme.name.is_empty() {
            return Err("the theme has no name".into());
        }
        for face in [&mut theme.heading, &mut theme.body] {
            face.weight = if face.weight.is_finite() { face.weight.clamp(0.0, 1000.0) } else { 0.0 };
            face.tracking = if face.tracking.is_finite() { face.tracking.clamp(-200.0, 1000.0) } else { 0.0 };
        }
        theme.radius = if theme.radius.is_finite() { theme.radius.clamp(0.0, 1.0) } else { 0.0 };
        Ok(theme)
    }
}

/// `colour` as 0..1 floats, opaque.
pub fn rgba(colour: HexColor) -> [f32; 4] {
    let [r, g, b] = colour.0.map(|v| f32::from(v) / 255.0);
    [r, g, b, 1.0]
}

fn linear(colour: HexColor) -> [f64; 3] {
    colour.0.map(|v| f64::from(filmcraft_color::srgb_to_linear(f32::from(v) / 255.0)))
}

pub fn luminance(colour: HexColor) -> f64 {
    let [r, g, b] = linear(colour);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The WCAG contrast of two colours, 1 to 21.
pub fn contrast(a: HexColor, b: HexColor) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `ground`, made darker (or lighter, for dark words) until `words` read on it.
fn readable_behind(ground: HexColor, words: HexColor) -> HexColor {
    let [mut l, c, h] = oklch(ground);
    let step = if luminance(words) > 0.35 { -0.02 } else { 0.02 };
    let mut out = ground;
    while contrast(out, words) < 3.6 && (0.02..=1.02).contains(&l) {
        l += step;
        out = from_oklch([l, c, h]);
    }
    out
}

/// Lightness 0..1, chroma and hue in degrees, in OKLCH.
pub fn oklch(colour: HexColor) -> [f64; 3] {
    let [r, g, b] = linear(colour);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_994_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let light = 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s;
    let a = 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s;
    let b = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s;
    [light, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// The sRGB colour of an OKLCH one; outside sRGB the chroma gives way, not the hue or lightness.
pub fn from_oklch([l, c, h]: [f64; 3]) -> HexColor {
    let at = |c: f64| {
        let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
        let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        [
            4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
            -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
            -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_700_9 * s_,
        ]
    };
    let inside = |rgb: [f64; 3]| rgb.iter().all(|v| (-1e-4..=1.0001).contains(v));
    let mut chroma = c.max(0.0);
    if !inside(at(chroma)) {
        let (mut low, mut high) = (0.0, chroma);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            if inside(at(middle)) { low = middle } else { high = middle }
        }
        chroma = low;
    }
    HexColor(at(chroma).map(|v| (filmcraft_color::linear_to_srgb(v.clamp(0.0, 1.0) as f32) * 255.0).round().clamp(0.0, 255.0) as u8))
}

/// What accented words on the picture have to stand out from.
const DARK_FOOTAGE: HexColor = HexColor([0x33; 3]);

pub const DEFAULT_THEME: &str = "clean";

/// The built-in themes. Colours: words, accent, second accent, paper, words on the paper.
pub fn builtin_themes() -> Vec<TextTheme> {
    let hex = |v: u32| HexColor([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
    let t = |id: &str, name: &str, mood: &str, [text, accent, second, surface, on]: [u32; 5], heading: Face, body: Face, radius: f64| TextTheme {
        id: id.into(),
        name: name.into(),
        mood: mood.into(),
        text: hex(text),
        accent: hex(accent),
        second: hex(second),
        surface: hex(surface),
        on_surface: hex(on),
        on_picture: None,
        heading,
        body,
        radius,
    };
    let f = Face::new;
    let cut = Face::cut;
    vec![
        t("clean", "Clean", "Minimal", [0xffffff, 0x4f8cff, 0x9cc0ff, 0x14161b, 0xffffff], f("Inter", 700.0, -20.0), f("Inter", 450.0, 0.0), 0.3),
        t("paper", "Paper", "Minimal", [0x17181a, 0xff5a36, 0xffb199, 0xf7f6f3, 0x17181a], f("Manrope", 750.0, -20.0), f("Manrope", 500.0, 0.0), 0.25),
        t("mono", "Black & White", "Minimal", [0xffffff, 0xffffff, 0x9a9a9a, 0x0a0a0a, 0xffffff], f("Geist", 650.0, -25.0), f("Geist", 400.0, 0.0), 0.0),
        t("swiss", "Swiss", "Bold", [0x111111, 0xe30613, 0xf5b301, 0xf5f5f0, 0x111111], f("Inter", 800.0, -40.0), f("Inter", 500.0, -5.0), 0.0),
        t(
            "editorial",
            "Editorial",
            "Elegant",
            [0x1c1a17, 0xb4532a, 0xd9a884, 0xf4efe6, 0x1c1a17],
            cut("Instrument Serif", "Regular").spaced(-15.0),
            f("Instrument Sans", 450.0, 5.0),
            0.0,
        ),
        t(
            "luxury",
            "Quiet Luxury",
            "Elegant",
            [0xf3ece0, 0xc9a66b, 0xe8d3a8, 0x1b1916, 0xf3ece0],
            cut("Italiana", "Regular").spaced(40.0),
            f("Cormorant Garamond", 500.0, 20.0),
            0.0,
        ),
        t("vogue", "Magazine", "Elegant", [0xffffff, 0xe8c4b8, 0xc9c2bd, 0x161314, 0xffffff], f("Bodoni Moda", 600.0, -10.0), f("Figtree", 400.0, 30.0), 0.0),
        t("neutral", "Warm Neutral", "Minimal", [0x3b3029, 0xb5805a, 0xd9c3ab, 0xf1e8dc, 0x3b3029], f("DM Sans", 650.0, -20.0), f("DM Sans", 400.0, 0.0), 0.45),
        t("pastel", "Pastel", "Playful", [0x38324d, 0xf59ac0, 0x9cc9f5, 0xfbeff6, 0x38324d], f("Outfit", 650.0, -10.0), f("Outfit", 400.0, 0.0), 0.8),
        t("candy", "Candy", "Playful", [0xffffff, 0xff4f9a, 0xffd23f, 0x4a1248, 0xffffff], f("Baloo 2", 750.0, -5.0), f("Figtree", 500.0, 0.0), 1.0),
        t("y2k", "Y2K Chrome", "Playful", [0xf2f5ff, 0x9ab6ff, 0xf0a6ff, 0x1a1c3a, 0xf2f5ff], f("Unbounded", 700.0, -20.0), f("Sora", 400.0, 0.0), 1.0),
        t("neon", "Neon Night", "Tech", [0xf5f3ff, 0xff2bd6, 0x22e6ff, 0x0d0820, 0xf5f3ff], f("Syne", 800.0, -10.0), f("Space Grotesk", 450.0, 0.0), 0.2),
        t(
            "brutal",
            "Brutalist",
            "Bold",
            [0x0b0b0b, 0xffe600, 0xff4a1c, 0xffffff, 0x0b0b0b],
            cut("Archivo Black", "Regular").spaced(-25.0).caps(),
            cut("Space Mono", "Bold"),
            0.0,
        ),
        t(
            "bento",
            "Bento",
            "Tech",
            [0xf4f6fb, 0x7c5cff, 0x3ddc97, 0x1c2030, 0xf4f6fb],
            f("Plus Jakarta Sans", 750.0, -25.0),
            f("Plus Jakarta Sans", 450.0, 0.0),
            0.65,
        ),
        t(
            "terminal",
            "Terminal",
            "Tech",
            [0xd8ffe3, 0x34f07d, 0xb8ffd0, 0x07130c, 0xd8ffe3],
            cut("Space Mono", "Bold").spaced(-20.0),
            cut("Space Mono", "Regular"),
            0.1,
        ),
        t("film", "Retro Film", "Retro", [0xfff1d6, 0xff9f45, 0xe2573f, 0x2b1a12, 0xfff1d6], f("Fraunces", 700.0, -15.0), f("DM Sans", 450.0, 0.0), 0.2),
        t(
            "vhs",
            "Nineties",
            "Retro",
            [0xfffbe8, 0xffcf33, 0x33c3b8, 0x2a1b4f, 0xfffbe8],
            cut("Rubik Mono One", "Regular").spaced(-30.0).caps(),
            f("Lexend", 450.0, 0.0),
            0.4,
        ),
        t(
            "cinema",
            "Cinema",
            "Elegant",
            [0xf5f2ea, 0xd8b46a, 0xf0dfb4, 0x0e0f12, 0xf5f2ea],
            cut("Bebas Neue", "Regular").spaced(60.0).caps(),
            f("Montserrat", 400.0, 60.0),
            0.0,
        ),
        t(
            "travel",
            "Earthy Travel",
            "Nature",
            [0xfaf3e3, 0xe7a34b, 0x8fb29a, 0x23382f, 0xfaf3e3],
            cut("DM Serif Display", "Regular").spaced(-5.0),
            f("Figtree", 450.0, 0.0),
            0.35,
        ),
        t("ocean", "Ocean", "Nature", [0xf0fbff, 0x4fd1d9, 0xffb38a, 0x0c2f42, 0xf0fbff], f("Urbanist", 750.0, -15.0), f("Urbanist", 500.0, 5.0), 0.6),
        t(
            "forest",
            "Matcha",
            "Nature",
            [0x22301f, 0x6f9a4d, 0xd9a441, 0xeef2e3, 0x22301f],
            f("Bricolage Grotesque", 700.0, -20.0),
            f("Instrument Sans", 450.0, 0.0),
            0.5,
        ),
        t(
            "sport",
            "Sport",
            "Bold",
            [0xffffff, 0xd7ff1f, 0xff3d2e, 0x101214, 0xffffff],
            cut("Anton", "Regular").spaced(5.0).caps(),
            f("Oswald", 450.0, 20.0),
            0.1,
        ),
        t(
            "viral",
            "Viral",
            "Bold",
            [0xffffff, 0xffe31a, 0x2ce66b, 0x0f0f10, 0xffffff],
            f("Montserrat", 850.0, -20.0).caps(),
            f("Montserrat", 600.0, 0.0),
            0.35,
        ),
        t(
            "poster",
            "Poster",
            "Bold",
            [0xfff7ea, 0xff5b2e, 0xf7c548, 0x1e2a52, 0xfff7ea],
            cut("League Gothic", "Regular").spaced(10.0).caps(),
            f("Outfit", 450.0, 10.0),
            0.0,
        ),
        t("festive", "Festive", "Indian", [0xfff4d6, 0xffb71b, 0xff5d8f, 0x6b0f2f, 0xfff4d6], cut("Rozha One", "Regular"), cut("Mukta", "Regular"), 0.4),
        t("desi", "Desi Street", "Indian", [0xfffaf0, 0xff7a1a, 0x18b8a0, 0x17335c, 0xfffaf0], cut("Yatra One", "Regular"), cut("Hind", "Medium"), 0.55),
        t("diary", "Diary", "Handwritten", [0x2e2a3b, 0xe4694f, 0x6d8fd1, 0xfbf7ee, 0x2e2a3b], f("Caveat", 700.0, 0.0), f("Figtree", 450.0, 0.0), 0.5),
        t(
            "romance",
            "Romance",
            "Handwritten",
            [0xfff3ee, 0xf0a8a0, 0xd9c2a7, 0x4a2430, 0xfff3ee],
            cut("Great Vibes", "Regular"),
            f("Cormorant Garamond", 550.0, 25.0),
            0.6,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_theme_reads_well() {
        let themes = builtin_themes();
        assert!(themes.len() >= 24);
        let ids: std::collections::BTreeSet<_> = themes.iter().map(|t| &t.id).collect();
        assert_eq!(ids.len(), themes.len());
        for t in &themes {
            assert!(contrast(t.text, t.surface) >= 4.5, "{}: text {:.2}", t.name, contrast(t.text, t.surface));
            assert!(contrast(t.on_surface, t.surface) >= 4.5, "{}: on surface", t.name);
            assert!(contrast(t.ink(Ink::OnAccent), t.accent) >= 4.5, "{}: on accent {:.2}", t.name, contrast(t.ink(Ink::OnAccent), t.accent));
            assert!(contrast(t.ink(Ink::Lit), t.ink(Ink::Text)) >= 3.0, "{}: lit word", t.name);
            assert!(luminance(t.ink(Ink::Text)) >= 0.6, "{}: words over the picture are light", t.name);
            assert!(contrast(t.ink(Ink::Edge), t.ink(Ink::Text)) >= 7.0, "{}: outline", t.name);
            assert!(contrast(t.ink(Ink::OnCard), t.surface) >= 3.0, "{}: accent on a card", t.name);
            assert!(contrast(t.ink(Ink::Bright), DARK_FOOTAGE) >= 3.0, "{}: accent on the picture", t.name);
            assert!(contrast(t.second, DARK_FOOTAGE) >= 2.4, "{}: second accent on the picture {:.2}", t.name, contrast(t.second, DARK_FOOTAGE));
        }
    }

    #[test]
    fn a_palette_from_any_colour_reads_well() {
        let fonts = &builtin_themes()[0];
        for r in (0..=255).step_by(51) {
            for g in (0..=255).step_by(51) {
                for b in (0..=255).step_by(51) {
                    let main = HexColor([r as u8, g as u8, b as u8]);
                    let t = TextTheme::from_colours("Mine", main, None, fonts);
                    assert_eq!(t.accent, main);
                    assert!(contrast(t.text, t.surface) >= 4.5 && contrast(t.on_surface, t.surface) >= 4.5, "{main:?}");
                    assert!(contrast(t.ink(Ink::OnAccent), main) >= 4.5, "{main:?}");
                }
            }
        }
        let two = TextTheme::from_colours("Two", HexColor([200, 30, 60]), Some(HexColor([10, 200, 90])), fonts);
        assert_eq!(two.second, HexColor([10, 200, 90]));
    }

    #[test]
    fn oklch_goes_there_and_back() {
        for colour in [HexColor([255, 0, 0]), HexColor([12, 200, 99]), HexColor([128, 128, 128]), HexColor([0, 0, 255]), HexColor([250, 240, 200])] {
            let back = from_oklch(oklch(colour));
            assert!(colour.0.iter().zip(back.0).all(|(a, b)| a.abs_diff(b) <= 1), "{colour:?} {back:?}");
        }
    }

    #[test]
    fn a_theme_file_reads_back_and_a_poor_one_is_refused() {
        let theme = builtin_themes().remove(4);
        let text = serde_json::to_string(&theme).unwrap();
        assert_eq!(TextTheme::from_json(&text).unwrap(), theme);
        assert!(TextTheme::from_json("{}").is_err());
        assert!(TextTheme::from_json(&text.replace("#B4532A", "red")).is_err());
    }
}
