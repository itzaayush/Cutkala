use super::{Deserialize, Serialize};

/// Premiere-style label colours (names from the Label menu; values are our own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Label {
    Violet,
    Iris,
    Caribbean,
    Lavender,
    Cerulean,
    Forest,
    Rose,
    Mango,
    Purple,
    Blue,
    Teal,
    Magenta,
    Tan,
    Green,
    Brown,
    Yellow,
}

impl Label {
    pub const ALL: [Label; 16] = [
        Label::Violet,
        Label::Iris,
        Label::Caribbean,
        Label::Lavender,
        Label::Cerulean,
        Label::Forest,
        Label::Rose,
        Label::Mango,
        Label::Purple,
        Label::Blue,
        Label::Teal,
        Label::Magenta,
        Label::Tan,
        Label::Green,
        Label::Brown,
        Label::Yellow,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Label::Violet => "Violet",
            Label::Iris => "Iris",
            Label::Caribbean => "Caribbean",
            Label::Lavender => "Lavender",
            Label::Cerulean => "Cerulean",
            Label::Forest => "Forest",
            Label::Rose => "Rose",
            Label::Mango => "Mango",
            Label::Purple => "Purple",
            Label::Blue => "Blue",
            Label::Teal => "Teal",
            Label::Magenta => "Magenta",
            Label::Tan => "Tan",
            Label::Green => "Green",
            Label::Brown => "Brown",
            Label::Yellow => "Yellow",
        }
    }
    /// Label colours: one calm family of equal weight. White names keep a contrast of 4.5 to 1 on each, and none comes
    /// near the saffron of the playhead.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Label::Violet => [0x4d, 0x5c, 0x9b],
            Label::Iris => [0x3b, 0x62, 0x8f],
            Label::Caribbean => [0x2f, 0x72, 0x65],
            Label::Lavender => [0x75, 0x60, 0x8f],
            Label::Cerulean => [0x22, 0x74, 0x8b],
            Label::Forest => [0x4f, 0x74, 0x40],
            Label::Rose => [0x98, 0x50, 0x6f],
            Label::Mango => [0x9a, 0x5c, 0x30],
            Label::Purple => [0x73, 0x51, 0xa0],
            Label::Blue => [0x3a, 0x59, 0xab],
            Label::Teal => [0x27, 0x75, 0x77],
            Label::Magenta => [0x93, 0x49, 0x8a],
            Label::Tan => [0x77, 0x67, 0x5a],
            Label::Green => [0x3a, 0x78, 0x52],
            Label::Brown => [0x7a, 0x58, 0x3c],
            Label::Yellow => [0x7d, 0x6b, 0x2a],
        }
    }
    /// Marker and clip defaults share the same sixteen preset colors.
    pub fn marker_rgb(self) -> [u8; 3] {
        self.rgb()
    }
    /// Alternate user-facing color names resolve to presets, not additional swatches.
    pub const COLOR_ALIASES: [(&'static str, Label); 4] = [("Red", Label::Rose), ("Orange", Label::Mango), ("Cyan", Label::Teal), ("Pink", Label::Magenta)];
    pub fn from_color_name(name: &str) -> Option<Label> {
        Self::from_name(name).or_else(|| Self::COLOR_ALIASES.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name)).map(|(_, label)| *label))
    }
    pub fn from_name(s: &str) -> Option<Label> {
        Self::ALL.iter().copied().find(|l| l.name().eq_ignore_ascii_case(s))
    }
}
