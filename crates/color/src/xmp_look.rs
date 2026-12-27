//! Lightroom and Camera Raw looks (`.xmp`).
//!
//! A profile carries a colour table (`crs:RGBTable`), which becomes a LUT. A preset carries slider
//! values, which become Color Grading settings. The two programs' sliders are not the same tools,
//! so a preset arrives close to its look, not equal to it. A file can hold both.
//!
//! The table follows Adobe's DNG specification 1.7: base-85 digits (five to four bytes, least
//! significant first), then a length and a zlib stream, then the table as 16-bit differences from
//! an unchanged picture, with blue changing fastest. Everything is little-endian.

use std::fmt;
use std::io::Read as _;

use roxmltree::Node;

use crate::lut::{Lut, Lut1d, Lut3d};
use crate::spaces::{D65, Gamut, IDENTITY, Mat3, inverse, mul, mul_vec, npm};
use crate::{linear_to_srgb, srgb_to_linear};

const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The digits of a table's text, in order of their value.
const DIGITS: &[u8; 85] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.-:+=^!/*?`'|()[]{}@%$#";

/// The largest table (a cube of 64) with room for its header.
const MAX_TABLE_BYTES: usize = 64 * 64 * 64 * 6 + 1024;

/// What a `.xmp` file holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XmpLook {
    pub name: Option<String>,
    /// The colour table, for sRGB-encoded pictures like any other LUT.
    pub lut: Option<Lut>,
    /// Color Grading parameters (their ids in the `lumetri` effect) and their values.
    pub settings: Vec<(&'static str, Setting)>,
    /// Settings that change the picture in Lightroom and have no counterpart here.
    pub left_out: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Number(f64),
    Curve(Vec<[f32; 2]>),
    /// A colour wheel moved towards `hue` (degrees, 0 is red) by `amount` of its radius.
    Wheel {
        hue: f64,
        amount: f64,
    },
}

/// Why a `.xmp` file gives no look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmpError {
    NotXmp(String),
    Table(String),
    /// Every setting the file has is one Color Grading lacks.
    OnlyLeftOut(Vec<String>),
    Empty,
}

impl fmt::Display for XmpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XmpError::NotXmp(why) => write!(f, "not a Lightroom preset or profile: {why}"),
            XmpError::Table(why) => write!(f, "the profile's colour table cannot be read: {why}"),
            XmpError::OnlyLeftOut(names) => write!(f, "this preset only has settings without a counterpart here: {}", names.join(", ")),
            XmpError::Empty => write!(f, "the file has no colour settings"),
        }
    }
}

impl std::error::Error for XmpError {}

/// Lightroom's sliders with one of the same meaning here: theirs, ours, and the scale and offset
/// from their number to ours.
const SLIDERS: [(&str, &str, f64, f64); 14] = [
    ("Exposure2012", "exposure", 1.0, 0.0),
    ("Contrast2012", "contrast", 1.0, 0.0),
    ("Highlights2012", "highlights", 1.0, 0.0),
    ("Shadows2012", "shadows", 1.0, 0.0),
    ("Whites2012", "whites", 1.0, 0.0),
    ("Blacks2012", "blacks", 1.0, 0.0),
    ("IncrementalTemperature", "temperature", 1.0, 0.0),
    ("IncrementalTint", "tint", 1.0, 0.0),
    ("Saturation", "saturation", 1.0, 100.0),
    ("Vibrance", "vibrance", 1.0, 0.0),
    ("PostCropVignetteAmount", "vignette_amount", 0.05, 0.0),
    ("PostCropVignetteMidpoint", "vignette_midpoint", 1.0, 0.0),
    ("PostCropVignetteRoundness", "vignette_roundness", 1.0, 0.0),
    ("PostCropVignetteFeather", "vignette_feather", 1.0, 0.0),
];

const CURVES: [(&str, &str); 4] =
    [("ToneCurvePV2012", "curve_luma"), ("ToneCurvePV2012Red", "curve_red"), ("ToneCurvePV2012Green", "curve_green"), ("ToneCurvePV2012Blue", "curve_blue")];

/// Lightroom's eight colours and where they sit on the colour wheel, in degrees.
const COLOURS: [(&str, f32); 8] =
    [("Red", 0.0), ("Orange", 30.0), ("Yellow", 60.0), ("Green", 120.0), ("Aqua", 180.0), ("Blue", 240.0), ("Purple", 270.0), ("Magenta", 300.0)];

/// The sliders for each of [`COLOURS`], the hue curve that does the same, and how far 1 moves it:
/// 100 turns a hue by 30 degrees, or doubles its saturation.
const BY_COLOUR: [(&str, &str, f32); 2] = [("HueAdjustment", "hue_vs_hue", 30.0 / 360.0 / 100.0), ("SaturationAdjustment", "hue_vs_sat", 0.5 / 100.0)];

/// Colour grading: their hue, saturation and luminance; our wheel and its lightness.
const WHEELS: [[&str; 5]; 3] = [
    ["SplitToningShadowHue", "SplitToningShadowSaturation", "ColorGradeShadowLum", "wheel_shadows", "wheel_shadows_l"],
    ["ColorGradeMidtoneHue", "ColorGradeMidtoneSat", "ColorGradeMidtoneLum", "wheel_midtones", "wheel_midtones_l"],
    ["SplitToningHighlightHue", "SplitToningHighlightSaturation", "ColorGradeHighlightLum", "wheel_highlights", "wheel_highlights_l"],
];

/// A full Lightroom wheel tints about half as much as a full one here.
const WHEEL_STRENGTH: f64 = 0.5;

/// Settings without a counterpart. Sharpening and noise reduction are not among them: nearly every
/// preset carries their defaults for raw photos, which are no part of its look.
const WITHOUT_COUNTERPART: [(&str, &[&str]); 9] = [
    ("Clarity", &["Clarity2012"]),
    ("Texture", &["Texture"]),
    ("Dehaze", &["Dehaze"]),
    ("Grain", &["GrainAmount"]),
    ("White balance in kelvins", &["Temperature"]),
    ("Parametric curve", &["ParametricShadows", "ParametricDarks", "ParametricLights", "ParametricHighlights"]),
    (
        "Luminance by colour",
        &[
            "LuminanceAdjustmentRed",
            "LuminanceAdjustmentOrange",
            "LuminanceAdjustmentYellow",
            "LuminanceAdjustmentGreen",
            "LuminanceAdjustmentAqua",
            "LuminanceAdjustmentBlue",
            "LuminanceAdjustmentPurple",
            "LuminanceAdjustmentMagenta",
        ],
    ),
    ("Calibration", &["ShadowTint", "RedHue", "RedSaturation", "GreenHue", "GreenSaturation", "BlueHue", "BlueSaturation"]),
    ("Global colour grading", &["ColorGradeGlobalSat", "ColorGradeGlobalLum"]),
];

/// Profiles that leave the picture as it is, as far as a video is concerned.
const PLAIN_PROFILES: [&str; 3] = ["Adobe Color", "Adobe Standard", "Color"];

/// Read a Lightroom preset or profile.
pub fn parse(xmp: &str) -> Result<XmpLook, XmpError> {
    let doc = roxmltree::Document::parse(xmp.trim_start_matches('\u{feff}').trim()).map_err(|e| XmpError::NotXmp(e.to_string()))?;
    let root: Vec<Node> =
        doc.descendants().filter(|n| n.has_tag_name((RDF, "Description")) && n.parent().is_some_and(|p| p.has_tag_name((RDF, "RDF")))).collect();
    if root.is_empty() {
        return Err(XmpError::NotXmp("it has no XMP description".into()));
    }
    let mut look = XmpLook { name: text(&root, "Name").filter(|n| !n.is_empty()), ..XmpLook::default() };
    let title = look.name.clone().unwrap_or_default();

    for (theirs, ours, scale, offset) in SLIDERS {
        if let Some(v) = number(&root, theirs) {
            look.settings.push((ours, Setting::Number(offset + v * scale)));
        }
    }
    if text(&root, "ConvertToGrayscale").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        look.settings.retain(|(id, _)| *id != "saturation");
        look.settings.push(("saturation", Setting::Number(0.0)));
    }
    for (theirs, ours) in CURVES {
        if let Some(points) = tone_curve(&root, theirs) {
            look.settings.push((ours, Setting::Curve(points)));
        }
    }
    for (theirs, ours, scale) in BY_COLOUR {
        let amounts = COLOURS.map(|(colour, at)| (at, number(&root, &format!("{theirs}{colour}"))));
        if amounts.iter().any(|(_, v)| v.is_some()) {
            let points: Vec<[f32; 2]> = amounts.iter().map(|(at, v)| [at / 360.0, (0.5 + v.unwrap_or(0.0) as f32 * scale).clamp(0.0, 1.0)]).collect();
            let flat = points.iter().all(|p| p[1] == 0.5);
            look.settings.push((ours, Setting::Curve(if flat { Vec::new() } else { points })));
        }
    }
    for [hue, saturation, luminance, wheel, lightness] in WHEELS {
        if let Some(s) = number(&root, saturation) {
            let hue = number(&root, hue).unwrap_or(0.0);
            look.settings.push((wheel, Setting::Wheel { hue, amount: s / 100.0 * WHEEL_STRENGTH }));
        }
        if let Some(l) = number(&root, luminance) {
            look.settings.push((lightness, Setting::Number(l * WHEEL_STRENGTH)));
        }
    }
    for (name, theirs) in WITHOUT_COUNTERPART {
        if theirs.iter().any(|t| number(&root, t).is_some_and(|v| v != 0.0)) {
            look.left_out.push(name.into());
        }
    }

    // the file's own table, or that of the profile a preset was saved with
    look.lut = table(&[&root], &title)?;
    if let Some(profile) = structure(&root, "Look") {
        let name = text(&profile, "Name").unwrap_or_default();
        let parameters = structure(&profile, "Parameters").unwrap_or_default();
        let of_profile = if look.lut.is_none() { table(&[&parameters, &profile, &root], &name)? } else { None };
        if of_profile.is_some() {
            look.lut = of_profile;
            if let Some(amount) = number(&profile, "Amount") {
                look.settings.push(("look_intensity", Setting::Number(amount * 100.0)));
            }
        } else if !name.is_empty() && !PLAIN_PROFILES.contains(&name.as_str()) {
            look.left_out.push(format!("Profile “{name}”"));
        }
    }
    if look.lut.is_none() && text(&root, "LookTable").is_some() {
        look.left_out.push("Look table".into());
    }

    match (look.lut.is_none() && look.settings.is_empty(), look.left_out.is_empty()) {
        (false, _) => Ok(look),
        (true, true) => Err(XmpError::Empty),
        (true, false) => Err(XmpError::OnlyLeftOut(look.left_out)),
    }
}

/// A `crs:` property of a description: an attribute or an element, the first item of a list.
fn text(of: &[Node], name: &str) -> Option<String> {
    of.iter().find_map(|n| {
        n.attribute((CRS, name)).map(str::to_string).or_else(|| {
            let child = element(n, name)?;
            items(child).into_iter().next().or_else(|| child.text().map(|t| t.trim().to_string()))
        })
    })
}

fn number(of: &[Node], name: &str) -> Option<f64> {
    text(of, name)?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn element<'a, 'i>(n: &Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name((CRS, name)))
}

fn items(list: Node) -> Vec<String> {
    list.descendants().filter(|n| n.has_tag_name((RDF, "li"))).filter_map(|n| n.text()).map(|t| t.trim().to_string()).collect()
}

/// The descriptions inside a property that has properties of its own.
fn structure<'a, 'i>(of: &[Node<'a, 'i>], name: &str) -> Option<Vec<Node<'a, 'i>>> {
    let holder = of.iter().find_map(|n| element(n, name))?;
    let inner: Vec<Node> = holder.children().filter(|n| n.has_tag_name((RDF, "Description"))).collect();
    Some(if inner.is_empty() { vec![holder] } else { inner })
}

/// Points as "x, y" in 0..=255.
fn tone_curve(of: &[Node], name: &str) -> Option<Vec<[f32; 2]>> {
    let list = of.iter().find_map(|n| element(n, name))?;
    let points: Vec<[f32; 2]> = items(list)
        .iter()
        .filter_map(|p| {
            let (x, y) = p.split_once(',')?;
            let of_255 = |v: &str| v.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| (v / 255.0).clamp(0.0, 1.0));
            Some([of_255(x)?, of_255(y)?])
        })
        .collect();
    (points.len() >= 2).then_some(points)
}

/// The colour table the first of `places` names, its text in any of them.
fn table(places: &[&Vec<Node>], title: &str) -> Result<Option<Lut>, XmpError> {
    let Some(fingerprint) = places.iter().find_map(|of| text(of, "RGBTable")).filter(|f| !f.is_empty()) else { return Ok(None) };
    let key = format!("Table_{fingerprint}");
    match places.iter().find_map(|of| text(of, &key)) {
        Some(t) => Ok(Some(RgbTable::decode(&t)?.to_lut(title))),
        None => Ok(None),
    }
}

/// A colour table as the file stores it.
#[derive(Clone, Debug, PartialEq)]
struct RgbTable {
    /// One curve per channel instead of a cube.
    curves: bool,
    divisions: usize,
    /// 0..=65535; in a cube blue changes fastest.
    samples: Vec<[u16; 3]>,
    primaries: Primaries,
    gamma: Gamma,
}

/// The primaries of the table's RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Primaries {
    Srgb,
    Adobe,
    ProPhoto,
    P3,
    Rec2020,
}

/// How the table's RGB encodes light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gamma {
    Linear,
    Srgb,
    G18,
    G22,
    Rec2020,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], XmpError> {
        let (head, rest) = self.0.split_first_chunk::<N>().ok_or_else(|| XmpError::Table("it ends too early".into()))?;
        self.0 = rest;
        Ok(*head)
    }
    fn u16(&mut self) -> Result<u16, XmpError> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn u32(&mut self) -> Result<u32, XmpError> {
        Ok(u32::from_le_bytes(self.take()?))
    }
}

/// Bytes from a table's text. Anything that is not a digit (line breaks, spaces) is skipped.
fn decode_text(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 5 * 4 + 4);
    let (mut value, mut place, mut count) = (0u32, 1u32, 0usize);
    for digit in text.bytes().filter_map(|c| DIGITS.iter().position(|d| *d == c)) {
        value = value.wrapping_add((digit as u32).wrapping_mul(place));
        place = place.wrapping_mul(85);
        count += 1;
        if count == 5 {
            out.extend(value.to_le_bytes());
            (value, place, count) = (0, 1, 0);
        }
    }
    // what is left stands for one byte less than it has digits
    out.extend(value.to_le_bytes().iter().take(count.saturating_sub(1)));
    out
}

impl RgbTable {
    fn decode(text: &str) -> Result<RgbTable, XmpError> {
        let bad = |why: &str| XmpError::Table(why.into());
        let packed = decode_text(text);
        let (size, stream) = packed.split_first_chunk::<4>().ok_or_else(|| bad("it is empty"))?;
        let size = u32::from_le_bytes(*size) as usize;
        if size > MAX_TABLE_BYTES {
            return Err(bad("it is larger than a profile's table can be"));
        }
        let mut bytes = Vec::with_capacity(size);
        flate2::read::ZlibDecoder::new(stream).take(size as u64 + 1).read_to_end(&mut bytes).map_err(|_| bad("it is damaged"))?;
        if bytes.len() != size {
            return Err(bad("it is damaged"));
        }
        let mut r = Reader(&bytes);
        if (r.u32()?, r.u32()?) != (1, 1) {
            return Err(bad("this kind of table is not known"));
        }
        let (dimensions, divisions) = (r.u32()?, r.u32()? as usize);
        let count = match dimensions {
            1 if (2..=4096).contains(&divisions) => divisions,
            3 if (2..=64).contains(&divisions) => divisions.pow(3),
            _ => return Err(bad("its size is not one a profile can have")),
        };
        let unchanged = |i: usize| ((i * 65_535 + (divisions >> 1)) / (divisions - 1)) as u16;
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let at = if dimensions == 1 { [i; 3] } else { [i / (divisions * divisions), i / divisions % divisions, i % divisions] };
            let mut rgb = [0u16; 3];
            for (v, at) in rgb.iter_mut().zip(at) {
                *v = r.u16()?.wrapping_add(unchanged(at));
            }
            samples.push(rgb);
        }
        let primaries = match r.u32()? {
            0 => Primaries::Srgb,
            1 => Primaries::Adobe,
            2 => Primaries::ProPhoto,
            3 => Primaries::P3,
            4 => Primaries::Rec2020,
            _ => return Err(bad("its colour space is not known")),
        };
        let gamma = match r.u32()? {
            0 => Gamma::Linear,
            1 => Gamma::Srgb,
            2 => Gamma::G18,
            3 => Gamma::G22,
            4 => Gamma::Rec2020,
            _ => return Err(bad("its tone encoding is not known")),
        };
        // What follows, colours beyond the table and the range of its amount slider, is no part of a LUT.
        Ok(RgbTable { curves: dimensions == 1, divisions, samples, primaries, gamma })
    }

    /// The table for sRGB-encoded pictures.
    fn to_lut(&self, title: &str) -> Lut {
        let n = self.divisions;
        let value = |s: [u16; 3]| s.map(|v| f32::from(v) / 65_535.0);
        let (domain_min, domain_max) = ([0.0; 3], [1.0; 3]);
        let own = if self.curves {
            let data = self.samples.iter().map(|s| value(*s)).collect();
            Lut { title: title.into(), shaper: Some(Lut1d { domain_min, domain_max, data }), cube: None }
        } else {
            // a LUT's cube has red changing fastest
            let data = (0..n.pow(3)).map(|i| value(self.samples[(i % n * n + i / n % n) * n + i / (n * n)])).collect();
            Lut::from_cube(Lut3d { title: title.into(), size: n, domain_min, domain_max, data })
        };
        if (self.primaries, self.gamma) == (Primaries::Srgb, Gamma::Srgb) {
            return own;
        }
        let (into, back) = self.primaries.matrices();
        let mut cube = Lut3d::from_fn(n.clamp(33, 64), |c| {
            let theirs = mul_vec(&into, c.map(|v| f64::from(srgb_to_linear(v)))).map(|v| self.gamma.encode(v.clamp(0.0, 1.0)) as f32);
            let light = own.apply(theirs).map(|v| self.gamma.decode(f64::from(v)));
            mul_vec(&back, light).map(|v| linear_to_srgb(v.clamp(0.0, 1.0) as f32))
        });
        cube.title = title.into();
        Lut::from_cube(cube)
    }
}

impl Primaries {
    /// Linear sRGB into the table's RGB, and back.
    fn matrices(self) -> (Mat3, Mat3) {
        const D50: [f64; 2] = [0.3457, 0.3585];
        let (corners, white) = match self {
            Primaries::Srgb => return (IDENTITY, IDENTITY),
            Primaries::Adobe => ([[0.64, 0.33], [0.21, 0.71], [0.15, 0.06]], D65),
            Primaries::ProPhoto => ([[0.7347, 0.2653], [0.1596, 0.8404], [0.0366, 0.0001]], D50),
            Primaries::P3 => (Gamut::P3D65.primaries(), D65),
            Primaries::Rec2020 => (Gamut::Bt2020.primaries(), D65),
        };
        let into = mul(&inverse(&npm(corners, white)), &mul(&adapt(D65, white), &Gamut::Bt709.to_xyz()));
        (into, inverse(&into))
    }
}

/// XYZ seen under one white to XYZ under another (Bradford).
fn adapt(from: [f64; 2], to: [f64; 2]) -> Mat3 {
    const CONES: Mat3 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    let cones = |w: [f64; 2]| mul_vec(&CONES, [w[0] / w[1], 1.0, (1.0 - w[0] - w[1]) / w[1]]);
    let (a, b) = (cones(from), cones(to));
    let scale = [[b[0] / a[0], 0.0, 0.0], [0.0, b[1] / a[1], 0.0], [0.0, 0.0, b[2] / a[2]]];
    mul(&inverse(&CONES), &mul(&scale, &CONES))
}

impl Gamma {
    /// Light (0..=1) to the table's code.
    fn encode(self, v: f64) -> f64 {
        match self {
            Gamma::Linear => v,
            Gamma::Srgb => f64::from(linear_to_srgb(v as f32)),
            Gamma::G18 => v.powf(1.0 / 1.8),
            Gamma::G22 => v.powf(1.0 / 2.2),
            Gamma::Rec2020 => {
                if v < 0.0181 {
                    v * 4.5
                } else {
                    1.0993 * v.powf(0.45) - 0.0993
                }
            }
        }
    }

    fn decode(self, v: f64) -> f64 {
        match self {
            Gamma::Linear => v,
            Gamma::Srgb => f64::from(srgb_to_linear(v as f32)),
            Gamma::G18 => v.powf(1.8),
            Gamma::G22 => v.powf(2.2),
            Gamma::Rec2020 => {
                if v < 0.0181 * 4.5 {
                    v / 4.5
                } else {
                    ((v + 0.0993) / 1.0993).powf(1.0 / 0.45)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// A table's text, written the way Lightroom does.
    fn encode_text(bytes: &[u8]) -> String {
        let mut out = String::new();
        for chunk in bytes.chunks(4) {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            let mut v = u32::from_le_bytes(word);
            for _ in 0..=chunk.len() {
                out.push(char::from(DIGITS[(v % 85) as usize]));
                v /= 85;
            }
        }
        out
    }

    fn pack(table: &[u8]) -> String {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(table).unwrap();
        let mut bytes = u32::try_from(table.len()).unwrap().to_le_bytes().to_vec();
        bytes.extend(z.finish().unwrap());
        encode_text(&bytes)
    }

    /// The table that `f` makes of 0..=1 colours, with `space` as its primaries and gamma codes.
    fn table_bytes(dimensions: u32, n: usize, space: [u32; 2], f: impl Fn([f64; 3]) -> [f64; 3]) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [1, 1, dimensions, u32::try_from(n).unwrap()] {
            b.extend(v.to_le_bytes());
        }
        let unchanged = |i: usize| ((i * 65_535 + (n >> 1)) / (n - 1)) as u16;
        let count = if dimensions == 1 { n } else { n * n * n };
        for i in 0..count {
            let at = if dimensions == 1 { [i; 3] } else { [i / (n * n), i / n % n, i % n] };
            let out = f(at.map(|k| k as f64 / (n - 1) as f64));
            for (v, k) in out.iter().zip(at) {
                b.extend(((v * 65_535.0).round() as u16).wrapping_sub(unchanged(k)).to_le_bytes());
            }
        }
        for v in [space[0], space[1], 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0f64.to_le_bytes());
        b.extend(2f64.to_le_bytes());
        b
    }

    fn file(attributes: &str, elements: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000 1.000000, 0000/00/00-00:00:00        ">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" {attributes}>
   <crs:Name><rdf:Alt><rdf:li xml:lang="x-default">Evening</rdf:li></rdf:Alt></crs:Name>
   {elements}
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#
        )
    }

    fn profile(table: &str) -> String {
        file(&format!("crs:PresetType=\"Look\" crs:RGBTable=\"0123ABCD\" crs:Table_0123ABCD=\"{table}\""), "")
    }

    fn setting<'a>(look: &'a XmpLook, id: &str) -> &'a Setting {
        &look.settings.iter().find(|(k, _)| *k == id).unwrap_or_else(|| panic!("no {id}")).1
    }

    #[test]
    fn a_profile_comes_back_as_the_table_it_was_made_from() {
        let f = |[r, g, b]: [f64; 3]| [(r * r * 0.9 + 0.1 * g).min(1.0), g * (1.0 - 0.3 * b), 1.0 - (1.0 - b) * (1.0 - 0.2 * r)];
        let mut text = pack(&table_bytes(3, 9, [0, 1], f));
        // line breaks inside the text are no part of it
        text.insert_str(40, "\n   ");
        let look = parse(&profile(&text)).unwrap();
        assert_eq!(look.name.as_deref(), Some("Evening"));
        let cube = look.lut.unwrap().cube.unwrap();
        assert_eq!(cube.size, 9);
        for (r, g, b) in [(0, 0, 0), (8, 8, 8), (8, 0, 3), (2, 5, 7), (1, 8, 0)] {
            let want = f([r, g, b].map(|k| k as f64 / 8.0));
            for (got, want) in cube.at(r, g, b).iter().zip(want) {
                assert!((f64::from(*got) - want).abs() <= 1.0 / 65_535.0, "at {r},{g},{b}: {got} for {want}");
            }
        }
        // a curve per channel
        let look = parse(&profile(&pack(&table_bytes(1, 257, [0, 1], |c| c.map(|v| v * v))))).unwrap();
        assert!((look.lut.unwrap().apply([0.5; 3])[1] - 0.25).abs() < 1e-3);
    }

    #[test]
    fn a_table_in_another_colour_space_is_converted() {
        for primaries in 0..5 {
            for gamma in 0..5 {
                // half the light is half the light in every space
                let half = |v: f64| match gamma {
                    0 => v * 0.5,
                    1 => f64::from(linear_to_srgb(srgb_to_linear(v as f32) * 0.5)),
                    2 => v * 0.5f64.powf(1.0 / 1.8),
                    3 => v * 0.5f64.powf(1.0 / 2.2),
                    _ => Gamma::Rec2020.encode(Gamma::Rec2020.decode(v) * 0.5),
                };
                let lut = parse(&profile(&pack(&table_bytes(3, 33, [primaries, gamma], |c| c.map(half))))).unwrap().lut.unwrap();
                for c in [[1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.9, 0.3, 0.2], [0.2, 0.6, 0.9], [0.0, 0.0, 0.0]] {
                    let want = c.map(|v| linear_to_srgb(srgb_to_linear(v) * 0.5));
                    let got = lut.apply(c);
                    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.012), "primaries {primaries}, gamma {gamma}, {c:?}: {got:?} for {want:?}");
                }
            }
        }
    }

    #[test]
    fn a_preset_gives_its_sliders_and_names_the_rest() {
        let look = parse(&file(
            r#"crs:Exposure2012="+0.35" crs:Contrast2012="-12" crs:Saturation="+8" crs:Clarity2012="+20" crs:Dehaze="0" crs:Sharpness="40"
               crs:SplitToningShadowHue="220" crs:SplitToningShadowSaturation="30" crs:ColorGradeShadowLum="-10"
               crs:SaturationAdjustmentOrange="-40" crs:SaturationAdjustmentBlue="+20" crs:HueAdjustmentRed="0" crs:BlueHue="-50"
               crs:PostCropVignetteAmount="-20""#,
            r#"<crs:Vibrance>15</crs:Vibrance>
               <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 20</rdf:li><rdf:li>128, 140</rdf:li><rdf:li>255, 240</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
               <crs:Look><rdf:Description crs:Name="Adobe Vivid" crs:Amount="1"/></crs:Look>"#,
        ))
        .unwrap();
        assert!(look.lut.is_none());
        for (id, want) in [("exposure", 0.35), ("contrast", -12.0), ("saturation", 108.0), ("vibrance", 15.0), ("vignette_amount", -1.0), ("wheel_shadows_l", -5.0)] {
            let Setting::Number(got) = setting(&look, id) else { panic!("{id}") };
            assert!((got - want).abs() < 1e-9, "{id}: {got} for {want}");
        }
        assert_eq!(setting(&look, "wheel_shadows"), &Setting::Wheel { hue: 220.0, amount: 0.15 });
        let Setting::Curve(points) = setting(&look, "curve_luma") else { panic!() };
        assert_eq!((points.len(), points[0]), (3, [0.0, 20.0 / 255.0]));
        let Setting::Curve(points) = setting(&look, "hue_vs_sat") else { panic!() };
        assert!((points[1][1] - 0.3).abs() < 1e-6 && (points[5][1] - 0.6).abs() < 1e-6 && points[3][1] == 0.5, "{points:?}");
        assert_eq!(setting(&look, "hue_vs_hue"), &Setting::Curve(Vec::new()), "all at zero is a flat curve");
        assert_eq!(look.left_out, ["Clarity", "Calibration", "Profile “Adobe Vivid”"]);

        let grey = parse(&file(r#"crs:ConvertToGrayscale="True" crs:Saturation="+30""#, "")).unwrap();
        assert_eq!(grey.settings, [("saturation", Setting::Number(0.0))]);
    }

    #[test]
    fn a_preset_brings_the_table_of_the_profile_it_was_saved_with() {
        let table = pack(&table_bytes(3, 5, [0, 1], |c| c.map(|v| v * 0.5)));
        let look = parse(&file(
            r#"crs:Contrast2012="+10""#,
            &format!(
                r#"<crs:Look rdf:parseType="Resource"><crs:Name>Teal</crs:Name><crs:Amount>0.8</crs:Amount>
                   <crs:Parameters><rdf:Description crs:RGBTable="FF" crs:Table_FF="{table}"/></crs:Parameters></crs:Look>"#
            ),
        ))
        .unwrap();
        assert_eq!(look.lut.as_ref().unwrap().title, "Teal");
        assert!((look.lut.as_ref().unwrap().apply([1.0; 3])[0] - 0.5).abs() < 1e-4);
        assert_eq!(setting(&look, "look_intensity"), &Setting::Number(80.0));
        assert!(look.left_out.is_empty());
    }

    #[test]
    fn a_file_that_gives_no_look_says_why() {
        let good = pack(&table_bytes(3, 5, [0, 1], |c| c));
        let table = |bytes: &[u8]| parse(&profile(&pack(bytes))).unwrap_err().to_string();
        assert!(parse("hello").unwrap_err().to_string().starts_with("not a Lightroom preset or profile"));
        assert!(matches!(parse("<a/>"), Err(XmpError::NotXmp(_))));
        assert!(parse(&profile(&good[..good.len() / 2])).unwrap_err().to_string().contains("damaged"));
        assert!(parse(&profile("")).unwrap_err().to_string().contains("empty"));
        assert!(table(&table_bytes(3, 5, [9, 1], |c| c)).contains("colour space"));
        assert!(table(&table_bytes(3, 5, [0, 1], |c| c)[..60]).contains("ends too early"));
        assert!(table(&[2, 0, 0, 0, 1, 0, 0, 0]).contains("kind of table"));
        // a length that would take all memory is refused before anything is unpacked
        assert!(parse(&profile(&encode_text(&[255, 255, 255, 255, 0]))).unwrap_err().to_string().contains("larger"));
        assert_eq!(parse(&file("", "")), Err(XmpError::Empty));
        assert_eq!(parse(&file(r#"crs:Dehaze="+10""#, "")), Err(XmpError::OnlyLeftOut(vec!["Dehaze".into()])));
    }
}
