//! The font database: bundled fonts (always available, also on the web), the optional
//! [`CRAFT_FONTS`] (present when built with `CRAFT_FONTS_DIR`, also on the web) plus fonts
//! discovered by [`FontSource`]s (system font folders on native platforms).
//!
//! Faces are addressed by [`FaceId`] (an index that never changes for the life of the process).
//! [`resolve`] maps a family + style name (as stored in projects) to a face and the synthetic
//! bold/italic needed when the family lacks that style. Unknown families fall back to Inter.
//!
//! The named styles of a **variable font** are faces of their own that share the file. [`resolve_at`]
//! also takes a weight between them and the text size, and answers with a derived face for that
//! place on the axes, so everything keyed by [`FaceId`] tells the weights apart.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use skrifa::instance::{Location, LocationRef, Size};
use skrifa::{FontRef, MetadataProvider, Tag};

use crate::sfnt::{Axis, FaceNames, read_faces, read_faces_bytes, read_variations};

mod bundled;
pub use bundled::{BUNDLED, BundledFont, MOODS};

/// Bundled fonts (SIL OFL 1.1; see `assets/fonts/*.attribution` and ATTRIBUTION.md).
pub static INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
pub static INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
pub static INTER_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-Bold.ttf");
pub static INTER_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/Inter-Italic.ttf");
pub static JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
pub static NOTO_SERIF_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Regular.ttf");

/// A font from the optional craft-fonts build input (empty unless built with `CRAFT_FONTS_DIR`; see
/// `build.rs` and storytold/craft-fonts `docs/integration.md`).
pub struct CraftFont {
    pub family: &'static str,
    pub style: &'static str,
    /// ISO 15924 scripts the font is for, e.g. `"Jpan"`.
    pub scripts: &'static [&'static str],
    pub bytes: &'static [u8],
}

pub use craft_fonts_build::ServedFace;

include!(concat!(env!("OUT_DIR"), "/craft_fonts.rs"));

/// The craft-fonts faces the web build's interface font stack fetches on demand from `fonts/ui/`
/// when text needs them (empty unless built with `CRAFT_FONTS_DIR`).
#[cfg(target_arch = "wasm32")]
pub static SERVED_FONTS: &[ServedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts_served.rs"));

#[cfg(test)]
#[path = "../build/served_faces.rs"]
mod served_faces_rules;

#[cfg(test)]
mod craft_wasm_tests {
    use super::*;

    /// The web build embeds BIZ UDPGothic Regular and serves Devanagari, any other Indic faces,
    /// and the other small script fallbacks on demand under `fonts/ui/`.
    /// Skipped without craft-fonts.
    #[test]
    fn web_build_embeds_the_ui_font_and_serves_script_fallbacks() {
        if CRAFT_FONTS.is_empty() {
            eprintln!("skipped: built without craft-fonts");
            return;
        }
        assert!(CRAFT_WASM_FACES.contains(&("BIZ UDPGothic", "Regular")), "{CRAFT_WASM_FACES:?}");
        for (family, style) in CRAFT_WASM_FACES {
            assert!(CRAFT_FONTS.iter().any(|f| f.family == *family && f.style == *style), "{family} {style}");
        }
        assert!(CRAFT_WASM_SERVED_FACES.contains(&("Noto Sans Devanagari", "Regular")), "{CRAFT_WASM_SERVED_FACES:?}");
        #[cfg(not(target_arch = "wasm32"))]
        {
            for (family, style) in CRAFT_WASM_SERVED_FACES {
                assert!(CRAFT_FONTS.iter().any(|f| f.family == *family && f.style == *style), "{family} {style}");
            }
            assert!(CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Devanagari" && f.scripts.contains(&"Deva")));
        }
        #[cfg(target_arch = "wasm32")]
        {
            for (family, style) in CRAFT_WASM_SERVED_FACES {
                assert!(SERVED_FONTS.iter().any(|f| f.family == *family && f.style == *style), "{family} {style}");
            }
            assert!(SERVED_FONTS.iter().any(|f| f.family == "Noto Sans Devanagari" && f.scripts.contains(&"Deva")));
        }
        for font in CRAFT_FONTS {
            let expected = served_faces_rules::is_served_face(font.family, font.style, font.scripts);
            let actual = CRAFT_WASM_SERVED_FACES.contains(&(font.family, font.style));
            assert_eq!(actual, expected, "{} {}", font.family, font.style);
        }
    }
}

/// The craft-fonts entries for Japanese (`Jpan`), in [`CRAFT_FONTS`] order. Empty when the app was
/// built without craft-fonts.
pub fn craft_japanese() -> impl Iterator<Item = &'static CraftFont> {
    CRAFT_FONTS.iter().filter(|f| f.scripts.contains(&"Jpan"))
}

/// Origin of faces registered from [`CRAFT_FONTS`].
pub const CRAFT_ORIGIN: &str = "craft-fonts";

/// The default family for new text.
pub const DEFAULT_FAMILY: &str = "Inter";

/// Index of a face in the database.
pub type FaceId = usize;

/// Where a face's bytes come from.
#[derive(Clone, Debug)]
pub enum FaceData {
    Static(&'static [u8]),
    Shared(Arc<Vec<u8>>),
    /// A file read on first use.
    File(PathBuf),
}

/// Description of a face offered by a [`FontSource`].
#[derive(Clone, Debug)]
pub struct FaceInfo {
    pub family: String,
    pub style: String,
    pub weight: u16,
    pub italic: bool,
    pub index: u32,
    pub data: FaceData,
    /// "bundled", "system", …
    pub origin: &'static str,
    /// Where a face of a variable font stands on its axes.
    pub variation: Option<Variation>,
}

/// A place on the axes of a variable font, one value per axis in the font's own units.
#[derive(Clone, Debug, PartialEq)]
pub struct Variation {
    pub axes: Arc<[Axis]>,
    pub at: Vec<f32>,
}

impl Variation {
    fn axis(&self, tag: &[u8; 4]) -> Option<(usize, &Axis)> {
        self.axes.iter().enumerate().find(|(_, a)| a.tag == *tag)
    }
}

/// Something that can list fonts (system folders, a web font picker, a project's font folder…).
pub trait FontSource: Send + Sync {
    fn faces(&self) -> Vec<FaceInfo>;
}

/// Scans font folders on disk (reading only name tables). Native only; on the web there are no
/// folders and the scan finds nothing.
pub struct DirectorySource {
    pub dirs: Vec<PathBuf>,
}

impl DirectorySource {
    /// The platform's standard font folders.
    pub fn system() -> Self {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // Fonts activated through Adobe Fonts (Creative Cloud) live in a CoreSync folder that the
        // OS font manager lists but the standard folders don't hold (#1878); on Windows the files
        // there have no extension.
        if cfg!(target_os = "macos") {
            dirs.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
            if let Some(h) = &home {
                dirs.push(h.join("Library/Fonts"));
                dirs.push(h.join("Library/Application Support/Adobe/CoreSync/plugins/livetype"));
            }
        } else if cfg!(windows) {
            let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
            dirs.push(win.join("Fonts"));
            if let Some(l) = std::env::var_os("LOCALAPPDATA") {
                dirs.push(PathBuf::from(l).join("Microsoft\\Windows\\Fonts"));
            }
            if let Some(a) = std::env::var_os("APPDATA") {
                dirs.push(PathBuf::from(a).join("Adobe\\CoreSync\\plugins\\livetype"));
            }
        } else if cfg!(unix) && !cfg!(target_arch = "wasm32") {
            dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
            if let Some(h) = &home {
                dirs.push(h.join(".local/share/fonts"));
                dirs.push(h.join(".fonts"));
            }
        }
        Self { dirs }
    }
}

fn walk(dir: &std::path::Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(file_type) = e.file_type() else { continue };
        // Font discovery is bounded to the configured folders: never follow a symlinked folder
        // into a loop or an unrelated tree. Symlinked font files (NixOS, home-manager, Debian
        // alternatives) still count.
        let is_file = if file_type.is_symlink() { std::fs::metadata(&p).is_ok_and(|m| m.is_file()) } else { file_type.is_file() };
        if file_type.is_dir() {
            if depth < 4 {
                walk(&p, depth + 1, out);
            }
        } else if is_file && is_font_file(&p) {
            out.push(p);
        }
    }
}

/// A font file by extension, or an extensionless file that starts with an OpenType / TrueType /
/// collection tag (Adobe Fonts stores its files without an extension on Windows).
fn is_font_file(p: &std::path::Path) -> bool {
    match p.extension().and_then(OsStr::to_str) {
        Some(x) => matches!(x.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"),
        None => {
            let mut tag = [0u8; 4];
            std::fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut tag)).is_ok()
                && matches!(&tag, [0, 1, 0, 0] | b"OTTO" | b"ttcf" | b"true")
        }
    }
}

#[cfg(all(test, unix))]
mod directory_tests {
    use super::walk;

    #[test]
    fn directory_source_does_not_follow_symlinked_font_trees() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let configured = root.path().join("configured");
        let foreign = root.path().join("foreign");
        std::fs::create_dir_all(&configured).unwrap();
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(configured.join("inside.ttf"), b"").unwrap();
        std::fs::write(foreign.join("outside.ttf"), b"").unwrap();
        symlink(&foreign, configured.join("loop")).unwrap();
        symlink(foreign.join("outside.ttf"), configured.join("linked.ttf")).unwrap();

        let mut found = Vec::new();
        walk(&configured, 0, &mut found);
        found.sort();
        assert_eq!(found, vec![configured.join("inside.ttf"), configured.join("linked.ttf")]);
    }
}

impl FontSource for DirectorySource {
    fn faces(&self) -> Vec<FaceInfo> {
        let mut files = Vec::new();
        for d in &self.dirs {
            walk(d, 0, &mut files);
        }
        files.sort();
        let mut out = Vec::new();
        for f in files {
            let Ok(mut file) = std::fs::File::open(&f) else { continue };
            for n in read_faces(&mut file) {
                out.extend(infos_from(n, &mut file, &FaceData::File(f.clone()), "system"));
            }
        }
        out
    }
}

/// The faces of one face of a font file: itself, or every named style of a variable font.
fn infos_from(n: FaceNames, file: &mut (impl std::io::Read + std::io::Seek), data: &FaceData, origin: &'static str) -> Vec<FaceInfo> {
    let info = |style: String, weight: u16, italic: bool, variation: Option<Variation>| FaceInfo {
        family: n.family.clone(),
        style,
        weight,
        italic,
        index: n.index,
        data: data.clone(),
        origin,
        variation,
    };
    let Some(v) = read_variations(file, n.index) else { return vec![info(n.style.clone(), n.weight, n.italic, None)] };
    let axes: Arc<[Axis]> = v.axes.into();
    let weight = |at: &[f32]| axes.iter().position(|a| &a.tag == b"wght").map_or(n.weight, |i| at[i].round().clamp(1.0, 1000.0) as u16);
    let mut out: Vec<FaceInfo> = Vec::new();
    let own = axes.iter().map(|a| a.default).collect();
    let named = v.instances.iter().any(|(style, _)| style.eq_ignore_ascii_case(&n.style));
    for (style, at) in (!named).then(|| (n.style.clone(), own)).into_iter().chain(v.instances) {
        if out.iter().any(|f| f.style.eq_ignore_ascii_case(&style)) {
            continue;
        }
        let italic = n.italic || style_wants(&style).1;
        out.push(info(style, weight(&at), italic, Some(Variation { axes: axes.clone(), at })));
    }
    out
}

fn infos_in(bytes: &[u8], data: &FaceData, origin: &'static str) -> Vec<FaceInfo> {
    read_faces_bytes(bytes).into_iter().flat_map(|n| infos_from(n, &mut std::io::Cursor::new(bytes), data, origin)).collect()
}

/// A loaded (or loadable) face.
pub struct Face {
    pub id: FaceId,
    pub info: FaceInfo,
    /// Shared by all faces of a variable font.
    file: Arc<FontFile>,
    place: OnceLock<(Location, harfrust::ShaperInstance)>,
}

#[derive(Default)]
struct FontFile {
    bytes: OnceLock<Option<FaceBytes>>,
    shaper: OnceLock<harfrust::ShaperData>,
}

#[derive(Clone)]
enum FaceBytes {
    Static(&'static [u8]),
    Shared(Arc<Vec<u8>>),
}

impl FaceBytes {
    fn get(&self) -> &[u8] {
        match self {
            FaceBytes::Static(b) => b,
            FaceBytes::Shared(b) => b,
        }
    }
}

/// Vertical metrics at a pixel size (all positive distances, y down from the baseline for the
/// underline and strikethrough positions, which are the top edges of their strokes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub cap_height: f32,
    pub x_height: f32,
    pub underline_pos: f32,
    pub underline_thickness: f32,
    pub strikethrough_pos: f32,
    pub strikethrough_thickness: f32,
}

impl Face {
    fn new(id: FaceId, info: FaceInfo, file: Arc<FontFile>) -> Face {
        Face { id, info, file, place: OnceLock::new() }
    }
    fn bytes(&self) -> Option<&[u8]> {
        self.file
            .bytes
            .get_or_init(|| match &self.info.data {
                FaceData::Static(b) => Some(FaceBytes::Static(b)),
                FaceData::Shared(b) => Some(FaceBytes::Shared(b.clone())),
                FaceData::File(p) => std::fs::read(p).ok().map(|v| FaceBytes::Shared(Arc::new(v))),
            })
            .as_ref()
            .map(FaceBytes::get)
    }
    /// A copy of the font file's bytes (None if it is missing or unreadable).
    pub fn data(&self) -> Option<Vec<u8>> {
        self.bytes().map(<[u8]>::to_vec)
    }
    /// The parsed font (None if the file is missing or unreadable).
    pub fn font(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(self.bytes()?, self.info.index).ok()
    }
    pub(crate) fn shaper_data(&self) -> Option<&harfrust::ShaperData> {
        let f = self.font()?;
        Some(self.file.shaper.get_or_init(|| harfrust::ShaperData::new(&f)))
    }
    fn place(&self) -> Option<&(Location, harfrust::ShaperInstance)> {
        let v = self.info.variation.as_ref()?;
        let font = self.font()?;
        Some(self.place.get_or_init(|| {
            let at = font.axes().location(v.axes.iter().zip(&v.at).map(|(a, x)| (Tag::new(&a.tag), *x)));
            let shaping = harfrust::ShaperInstance::from_coords(&font, at.coords().iter().copied());
            (at, shaping)
        }))
    }
    /// Where the face stands on the axes of its font, for metrics and outlines.
    pub(crate) fn location(&self) -> LocationRef<'_> {
        self.place().map_or(LocationRef::default(), |p| LocationRef::from(&p.0))
    }
    pub(crate) fn shaper_instance(&self) -> Option<&harfrust::ShaperInstance> {
        self.place().map(|p| &p.1)
    }
    /// The lightest and heaviest weight of a variable font; None if its weight is fixed.
    pub fn weight_range(&self) -> Option<(u16, u16)> {
        let (_, a) = self.info.variation.as_ref()?.axis(b"wght")?;
        Some((a.min.max(1.0) as u16, a.max.min(1000.0) as u16))
    }
    pub fn units_per_em(&self) -> f32 {
        self.font().map(|f| f.metrics(Size::unscaled(), LocationRef::default()).units_per_em as f32).filter(|u| *u > 0.0).unwrap_or(1000.0)
    }
    /// Glyph for a character (None when the face does not cover it).
    pub fn glyph(&self, c: char) -> Option<u32> {
        self.font()?.charmap().map(c).map(|g| g.to_u32()).filter(|g| *g != 0)
    }
    pub fn has_char(&self, c: char) -> bool {
        self.glyph(c).is_some()
    }
    /// Whether the face covers every character of `text`. Unlike [`Face::has_char`], a face whose
    /// file is not loaded yet is read into a temporary buffer that is dropped afterwards, so
    /// probing many system faces does not keep every font file in memory.
    pub fn covers_text(&self, text: &str) -> bool {
        if let (FaceData::File(p), None) = (&self.info.data, self.file.bytes.get()) {
            let Ok(data) = std::fs::read(p) else { return false };
            let Ok(font) = FontRef::from_index(&data, self.info.index) else { return false };
            let charmap = font.charmap();
            return text.chars().all(|c| charmap.map(c).is_some_and(|g| g.to_u32() != 0));
        }
        text.chars().all(|c| self.has_char(c))
    }
    /// Height of the glyph's vertical origin above its baseline, in pixels.
    /// OpenType VORG takes precedence; TrueType uses the ink top plus vmtx's top bearing.
    pub(crate) fn vertical_origin(&self, gid: u32, px: f32) -> Option<f32> {
        use skrifa::raw::TableProvider;
        let font = self.font()?;
        let glyph = skrifa::GlyphId::new(gid);
        let units = match font.vorg() {
            Ok(table) => f32::from(table.vertical_origin_y(glyph)),
            Err(_) => {
                let bounds = font.glyph_metrics(Size::unscaled(), self.location()).bounds(glyph)?;
                bounds.y_max + f32::from(font.vmtx().ok()?.side_bearing(glyph)?)
            }
        };
        let origin = units * px / self.units_per_em();
        (origin.is_finite() && origin.abs() < px * 4.0).then_some(origin)
    }

    pub fn metrics(&self, px: f32) -> VMetrics {
        let Some(f) = self.font() else {
            return VMetrics {
                ascent: px * 0.8,
                descent: px * 0.2,
                cap_height: px * 0.7,
                x_height: px * 0.5,
                underline_pos: px * 0.1,
                underline_thickness: px * 0.06,
                strikethrough_pos: -px * 0.28,
                strikethrough_thickness: px * 0.06,
                ..Default::default()
            };
        };
        let m = f.metrics(Size::new(px), self.location());
        let x_height = m.x_height.unwrap_or(m.ascent * 0.5);
        // OS/2 strikeout: offset of the stroke's top above the baseline. Fonts that leave it zero
        // (or put it below the baseline) get a stroke centred on half the x-height.
        let strike_t = m.strikeout.map_or(px * 0.06, |d| d.thickness).max(px * 0.03);
        let strike_top = m.strikeout.map(|d| d.offset).filter(|o| *o > 0.0 && o.is_finite()).unwrap_or(x_height * 0.5 + strike_t * 0.5);
        VMetrics {
            ascent: m.ascent,
            descent: -m.descent,
            line_gap: m.leading,
            cap_height: m.cap_height.unwrap_or(m.ascent * 0.7),
            x_height,
            underline_pos: m.underline.map_or(px * 0.1, |u| -u.offset),
            underline_thickness: m.underline.map_or(px * 0.06, |u| u.thickness.max(px * 0.03)),
            strikethrough_pos: -strike_top,
            strikethrough_thickness: strike_t,
        }
    }
    /// Whether the face's GSUB offers an OpenType feature (e.g. `smcp`).
    pub fn has_feature(&self, tag: &[u8; 4]) -> bool {
        use skrifa::raw::TableProvider;
        let Some(f) = self.font() else { return false };
        let Ok(gsub) = f.gsub() else { return false };
        let Ok(list) = gsub.feature_list() else { return false };
        list.feature_records().iter().any(|r| r.feature_tag().to_be_bytes() == *tag)
    }
}

struct Db {
    faces: Vec<Arc<Face>>,
    /// Faces at other places on the axes than the named ones; their ids start at [`DERIVED`].
    derived: Vec<Arc<Face>>,
    derived_at: HashMap<(FaceId, Vec<i32>), FaceId>,
    /// Served by [`face`] if no face is registered (the bundled faces always are).
    fallback: Arc<Face>,
    scanned: bool,
}

const DERIVED: FaceId = 1 << 30;
/// Most derived faces kept: every one is a few hundred bytes, but ids are never reused.
const MAX_DERIVED: usize = 4096;
/// Animated weights go in steps of this: too small to see, and few enough to cache.
const WEIGHT_STEP: f32 = 10.0;

fn db() -> &'static RwLock<Db> {
    static DB: OnceLock<RwLock<Db>> = OnceLock::new();
    DB.get_or_init(|| {
        let info = FaceInfo {
            family: "Inter".into(),
            style: "Regular".into(),
            weight: 400,
            italic: false,
            index: 0,
            data: FaceData::Static(INTER_REGULAR),
            origin: "bundled",
            variation: None,
        };
        let fallback = Arc::new(Face::new(0, info, Default::default()));
        let mut db = Db { faces: Vec::new(), derived: Vec::new(), derived_at: HashMap::new(), fallback, scanned: false };
        for b in [INTER_REGULAR, INTER_MEDIUM, INTER_SEMIBOLD, INTER_BOLD, INTER_ITALIC, JETBRAINS_MONO_REGULAR, NOTO_SERIF_REGULAR]
            .into_iter()
            .chain(BUNDLED.iter().flat_map(|f| f.files.iter().copied()))
        {
            infos_in(b, &FaceData::Static(b), "bundled").into_iter().for_each(|f| {
                push(&mut db, f);
            });
        }
        // after the bundled faces, before anything a FontSource finds (a system copy of the same
        // family + style is then skipped as a duplicate)
        for f in CRAFT_FONTS {
            infos_in(f.bytes, &FaceData::Static(f.bytes), CRAFT_ORIGIN).into_iter().for_each(|f| {
                push(&mut db, f);
            });
        }
        RwLock::new(db)
    })
}

fn push(db: &mut Db, info: FaceInfo) -> FaceId {
    let id = db.faces.len();
    // the styles of a variable font come one after the other
    let same = db.faces.last().filter(|f| info.variation.is_some() && f.info.index == info.index && same_data(&f.info.data, &info.data));
    let file = same.map_or_else(Default::default, |f| f.file.clone());
    db.faces.push(Arc::new(Face::new(id, info, file)));
    id
}

fn same_data(a: &FaceData, b: &FaceData) -> bool {
    match (a, b) {
        (FaceData::Static(a), FaceData::Static(b)) => std::ptr::eq(*a, *b),
        (FaceData::Shared(a), FaceData::Shared(b)) => Arc::ptr_eq(a, b),
        (FaceData::File(a), FaceData::File(b)) => a == b,
        _ => false,
    }
}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Monotonic counter incremented whenever new font faces are added to the database.
/// Layout and raster caches include this in their keys so newly registered fonts take effect.
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// Callback invoked when [`fallback_for`] finds no registered face covering a character.
type MissingCharHook = Box<dyn Fn(char) + Send + Sync>;

fn missing_char_hook() -> &'static OnceLock<MissingCharHook> {
    static HOOK: OnceLock<MissingCharHook> = OnceLock::new();
    &HOOK
}

/// Register a callback invoked when [`fallback_for`] finds no registered face covering a character
/// (used by the web build to trigger on-demand downloads of served fallback fonts).
pub fn set_missing_char_hook(hook: impl Fn(char) + Send + Sync + 'static) {
    let _ = missing_char_hook().set(Box::new(hook));
}

/// Per-face retry state with exponential backoff for on-demand font fetches.
/// Keeps requests deduplicated while in flight, suppresses re-fetching once loaded,
/// and retries failed faces after `2s, 4s, 8s, ...` capped at `600s`.
#[derive(Debug)]
pub struct FetchRetry<K> {
    states: std::collections::HashMap<K, FetchState>,
}

#[derive(Debug, Clone, Copy)]
enum FetchState {
    InFlight { attempts: u32 },
    Loaded,
    Failed { attempts: u32, retry_at: f64 },
}

impl<K> Default for FetchRetry<K> {
    fn default() -> Self {
        Self { states: std::collections::HashMap::new() }
    }
}

impl<K: Eq + std::hash::Hash> FetchRetry<K> {
    /// Initial retry delay after a failed fetch (seconds).
    pub const RETRY_FIRST_SECS: f64 = 2.0;
    /// Maximum retry delay after repeated failures (seconds).
    pub const RETRY_MAX_SECS: f64 = 600.0;
    const MAX_DOUBLINGS: u32 = 16;

    /// Returns `true` and marks `key` as in flight if it should be fetched at time `now` (seconds).
    /// Returns `false` if already in flight, already loaded, or waiting for its retry backoff.
    pub fn begin(&mut self, key: K, now: f64) -> bool {
        let attempts = match self.states.get(&key) {
            Some(FetchState::InFlight { .. } | FetchState::Loaded) => return false,
            Some(FetchState::Failed { retry_at, .. }) if now < *retry_at => return false,
            Some(FetchState::Failed { attempts, .. }) => *attempts,
            None => 0,
        };
        self.states.insert(key, FetchState::InFlight { attempts });
        true
    }

    /// Mark `key` as successfully loaded so it is not requested again.
    pub fn finish_ok(&mut self, key: K) {
        self.states.insert(key, FetchState::Loaded);
    }

    /// Record a failed fetch for `key` at time `now` (seconds) and return the backoff delay before
    /// the next retry is allowed.
    pub fn finish_err(&mut self, key: K, now: f64) -> f64 {
        let prev = match self.states.get(&key) {
            Some(FetchState::InFlight { attempts } | FetchState::Failed { attempts, .. }) => *attempts,
            _ => 0,
        };
        let attempts = prev.saturating_add(1);
        let exp = i32::try_from(attempts.saturating_sub(1).min(Self::MAX_DOUBLINGS)).unwrap_or(0);
        let delay = (Self::RETRY_FIRST_SECS * 2f64.powi(exp)).min(Self::RETRY_MAX_SECS);
        self.states.insert(key, FetchState::Failed { attempts, retry_at: now + delay });
        delay
    }
}

/// Whether any face in the font file bytes covers every character of `text`.
pub fn bytes_cover_text(bytes: &[u8], text: &str) -> bool {
    for index in 0..64u32 {
        let Ok(font) = FontRef::from_index(bytes, index) else { break };
        let charmap = font.charmap();
        if text.chars().all(|c| charmap.map(c).is_some_and(|g| g.to_u32() != 0)) {
            return true;
        }
    }
    false
}

/// Add faces from a source (skipping family+style pairs already present). Returns how many were
/// added.
pub fn add_source(src: &dyn FontSource) -> usize {
    let faces = src.faces();
    let mut d = db().write().unwrap_or_else(PoisonError::into_inner);
    let mut n = 0;
    for f in faces {
        let dup = d.faces.iter().any(|g| g.info.family.eq_ignore_ascii_case(&f.family) && g.info.style.eq_ignore_ascii_case(&f.style));
        if !dup {
            push(&mut d, f);
            n += 1;
        }
    }
    if n > 0 {
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    n
}

/// Register a font from memory (e.g. a font file the user picked on the web). Returns its faces.
pub fn add_font_data(data: Vec<u8>) -> Vec<FaceId> {
    let data = Arc::new(data);
    let infos = infos_in(&data, &FaceData::Shared(data.clone()), "user");
    let mut d = db().write().unwrap_or_else(PoisonError::into_inner);
    let ids: Vec<FaceId> = infos.into_iter().map(|f| push(&mut d, f)).collect();
    if !ids.is_empty() {
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    ids
}

/// Scan the system font folders once (native only; a no-op on wasm). Returns the number of faces
/// added by this call.
pub fn scan_system() -> usize {
    // Held for the whole scan: a concurrent caller waits for the complete list instead of
    // returning early and resolving against a half-filled database.
    static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _scan = SCAN.lock().unwrap_or_else(PoisonError::into_inner);
    if system_scanned() {
        return 0;
    }
    let n = if cfg!(target_arch = "wasm32") { 0 } else { add_source(&DirectorySource::system()) };
    db().write().unwrap_or_else(PoisonError::into_inner).scanned = true;
    n
}

pub fn system_scanned() -> bool {
    db().read().unwrap_or_else(PoisonError::into_inner).scanned
}

/// A face by id (unknown ids give the default face).
// The bundled faces are compiled in (`include_bytes!`) and registered when the database is
// created, so `faces` is never empty; the fallback only covers a corrupt bundle.
pub fn face(id: FaceId) -> Arc<Face> {
    let d = db().read().unwrap_or_else(PoisonError::into_inner);
    if id >= DERIVED
        && let Some(f) = d.derived.get(id - DERIVED)
    {
        return f.clone();
    }
    d.faces.get(id).or_else(|| d.faces.first()).unwrap_or(&d.fallback).clone()
}

/// All faces (bundled first).
pub fn all_faces() -> Vec<Arc<Face>> {
    db().read().unwrap_or_else(PoisonError::into_inner).faces.clone()
}

/// Families with their style names, sorted by family; styles in weight order.
pub fn families() -> Vec<(String, Vec<String>)> {
    let mut m: std::collections::BTreeMap<String, Vec<(bool, u16, String)>> = Default::default();
    for f in all_faces() {
        let v = m.entry(f.info.family.clone()).or_default();
        if !v.iter().any(|(_, _, s)| s == &f.info.style) {
            v.push((f.info.italic, f.info.weight, f.info.style.clone()));
        }
    }
    m.into_iter()
        .map(|(k, mut v)| {
            v.sort();
            (k, v.into_iter().map(|(_, _, s)| s).collect())
        })
        .collect()
}

/// `families()` for a picker: scans the system fonts first (once), so the list taken on the first
/// opening already holds the installed families.
pub fn picker_families() -> Vec<(String, Vec<String>)> {
    scan_system();
    families()
}

/// The face chosen for a family/style request, plus synthetic emboldening / slant when the family
/// lacks a real bold / italic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Resolved {
    pub face: FaceId,
    pub synth_bold: bool,
    pub synth_italic: bool,
    /// The requested family was not found (Premiere shows such fonts as missing).
    pub missing: bool,
}

fn style_wants(style: &str) -> (u16, bool) {
    let s = style.to_ascii_lowercase().replace([' ', '-'], "");
    let italic = s.contains("italic") || s.contains("oblique");
    let w = if s.contains("thin") || s.contains("hairline") {
        100
    } else if s.contains("extralight") || s.contains("ultralight") {
        200
    } else if s.contains("light") {
        300
    } else if s.contains("medium") {
        500
    } else if s.contains("semibold") || s.contains("demibold") {
        600
    } else if s.contains("extrabold") || s.contains("ultrabold") {
        800
    } else if s.contains("black") || s.contains("heavy") {
        900
    } else if s.contains("bold") {
        700
    } else {
        400
    };
    (w, italic)
}

/// Resolve a family + style name. Family matching is case-insensitive; a style that the family
/// lacks picks the nearest weight and synthesises bold (≥ 600 requested, ≤ 500 found) or italic.
pub fn resolve(family: &str, style: &str) -> Resolved {
    resolve_with(family, style, system_scanned(), || {
        scan_system();
    })
}

fn resolve_with(family: &str, style: &str, scanned: bool, scan: impl FnOnce()) -> Resolved {
    if let Some((r, exact)) = resolve_in(family, style) {
        if exact || scanned || family.is_empty() {
            return r;
        }
        // A bundled family may ship only a subset of weights while the system has more installed.
        scan();
        return resolve_in(family, style).map_or(r, |(r2, _)| r2);
    }
    if !scanned && !family.is_empty() && !family.eq_ignore_ascii_case(DEFAULT_FAMILY) {
        scan();
        if let Some((r, _)) = resolve_in(family, style) {
            return r;
        }
    }
    let mut r = resolve_in(DEFAULT_FAMILY, style).map_or(Resolved { face: 0, synth_bold: false, synth_italic: false, missing: true }, |(r, _)| r);
    r.missing = !family.is_empty() && !family.eq_ignore_ascii_case(DEFAULT_FAMILY);
    r
}

fn resolve_in(family: &str, style: &str) -> Option<(Resolved, bool)> {
    let faces = all_faces();
    let fam: Vec<&Arc<Face>> = faces.iter().filter(|f| f.info.family.eq_ignore_ascii_case(family)).collect();
    if fam.is_empty() {
        return None;
    }
    if let Some(f) = fam.iter().find(|f| f.info.style.eq_ignore_ascii_case(style)) {
        return Some((Resolved { face: f.id, synth_bold: false, synth_italic: false, missing: false }, true));
    }
    let (w, it) = style_wants(style);
    let best = fam.iter().min_by_key(|f| {
        let italic_pen = if f.info.italic == it { 0 } else { 1000 };
        italic_pen + (f.info.weight as i32 - w as i32).unsigned_abs()
    })?;
    let exact = best.info.italic == it && best.info.weight == w;
    Some((Resolved { face: best.id, synth_bold: w >= 600 && best.info.weight <= 500, synth_italic: it && !best.info.italic, missing: false }, exact))
}

/// [`resolve`] for text of `size` pixels in `weight` (1 to 1000; 0 = as the style says). A variable
/// font is set to that weight and to the optical size for `size`; in other families the nearest
/// weight there is stands in.
pub fn resolve_at(family: &str, style: &str, weight: f32, size: f32) -> Resolved {
    type Key = (String, String, bool);
    static C: OnceLock<RwLock<(u64, HashMap<Key, Resolved>)>> = OnceLock::new();
    let cache = C.get_or_init(Default::default);
    let key = (family.to_owned(), style.to_owned(), weight > 0.0);
    let now = generation();
    let known = {
        let c = cache.read().unwrap_or_else(PoisonError::into_inner);
        c.1.get(&key).filter(|_| c.0 == now).copied()
    };
    let mut r = known.unwrap_or_else(|| {
        let mut r = resolve(family, style);
        // a variable font of the family can take any weight, whichever file has the style
        if weight > 0.0 && face(r.face).weight_range().is_none() {
            let own = face(r.face);
            let wanted = own.info.italic || r.synth_italic;
            let mut same = all_faces().into_iter().filter(|f| f.weight_range().is_some() && f.info.family == own.info.family);
            if let Some(f) = same.find(|f| f.info.italic == wanted) {
                r = Resolved { face: f.id, synth_italic: false, ..r };
            }
        }
        let mut c = cache.write().unwrap_or_else(PoisonError::into_inner);
        let made = generation();
        if c.0 != made || c.1.len() >= 1024 {
            *c = (made, HashMap::new());
        }
        c.1.insert(key, r);
        r
    });
    let f = face(r.face);
    if weight > 0.0 {
        r.synth_bold = false;
        if f.weight_range().is_none() {
            let gap = |g: &Face| (f32::from(g.info.weight) - weight).abs();
            let same = all_faces().into_iter().filter(|g| g.info.italic == f.info.italic && g.info.family == f.info.family);
            r.face = same.min_by(|a, b| gap(a).total_cmp(&gap(b))).map_or(r.face, |g| g.id);
            return r;
        }
    }
    r.face = derive(&f, weight, size);
    r
}

/// The face of `f`'s font at `weight` (0 = as `f` has it) for text of `size` pixels.
fn derive(f: &Arc<Face>, weight: f32, size: f32) -> FaceId {
    let Some(v) = &f.info.variation else { return f.id };
    let mut at = v.at.clone();
    if weight > 0.0
        && let Some((i, a)) = v.axis(b"wght")
    {
        at[i] = ((weight / WEIGHT_STEP).round() * WEIGHT_STEP).clamp(a.min, a.max);
    }
    if size > 0.0
        && let Some((i, a)) = v.axis(b"opsz")
    {
        // eight steps per doubling
        at[i] = ((size.log2() * 8.0).round() / 8.0).exp2().clamp(a.min, a.max);
    }
    if at == v.at {
        return f.id;
    }
    let key = (f.id, at.iter().map(|x| (x * 64.0) as i32).collect::<Vec<_>>());
    if let Some(&id) = db().read().unwrap_or_else(PoisonError::into_inner).derived_at.get(&key) {
        return id;
    }
    let mut d = db().write().unwrap_or_else(PoisonError::into_inner);
    if let Some(&id) = d.derived_at.get(&key) {
        return id;
    }
    if d.derived.len() >= MAX_DERIVED {
        let far = |k: &[i32]| k.iter().zip(&key.1).map(|(a, b)| i64::from((a - b).abs())).sum::<i64>();
        return d.derived_at.iter().filter(|(k, _)| k.0 == f.id).min_by_key(|(k, id)| (far(&k.1), **id)).map_or(f.id, |(_, id)| *id);
    }
    let id = DERIVED + d.derived.len();
    let mut info = f.info.clone();
    if weight > 0.0 {
        info.weight = weight.round() as u16;
    }
    info.variation = Some(Variation { axes: v.axes.clone(), at });
    d.derived.push(Arc::new(Face::new(id, info, f.file.clone())));
    d.derived_at.insert(key, id);
    id
}

/// Whether a family name reads as a serif face (Noto Serif, Shippori Mincho, …), to pick a Mincho
/// fallback for serif text and a Gothic one otherwise.
fn is_serif(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    (f.contains("serif") && !f.contains("sans")) || f.contains("mincho")
}

/// A face that covers `c`, preferring `prefer`; bundled, craft-fonts and already-registered faces
/// are searched, in that order.
pub fn fallback_for(c: char, prefer: FaceId) -> FaceId {
    let p = face(prefer);
    if p.has_char(c) || c.is_control() {
        return prefer;
    }
    let faces = all_faces();
    // prefer a face of the same italic-ness that is bundled (cheap), then anything loaded already
    let title = |f: &Face| BUNDLED.iter().any(|b| !b.files.is_empty() && b.family == f.info.family);
    for f in faces.iter().filter(|f| f.info.origin == "bundled" && !title(f)) {
        if f.has_char(c) {
            return f.id;
        }
    }
    // then the craft-fonts faces (Japanese): Mincho for serif text, Gothic otherwise, nearest weight
    let serif = is_serif(&p.info.family);
    let mut craft: Vec<&Arc<Face>> = faces.iter().filter(|f| f.info.origin == CRAFT_ORIGIN).collect();
    craft.sort_by_key(|f| (is_serif(&f.info.family) != serif, f.info.italic != p.info.italic, f.info.weight.abs_diff(p.info.weight)));
    for f in craft {
        if f.has_char(c) {
            return f.id;
        }
    }
    // then the bundled title fonts: Hindi in the family made for it, in the weight of the text
    let hindi_first = BUNDLED.iter().filter(|b| b.family == "Hind").chain(BUNDLED);
    for b in hindi_first.filter(|b| !b.files.is_empty()) {
        let family = || faces.iter().filter(|f| f.info.origin == "bundled" && f.info.family == b.family);
        if family().next().is_some_and(|f| f.has_char(c)) {
            let near = |f: &&Arc<Face>| (f.info.italic != p.info.italic, f.info.weight.abs_diff(p.info.weight));
            return family().min_by_key(near).map_or(prefer, |f| f.id);
        }
    }
    for f in faces.iter().filter(|f| f.info.origin != "bundled" && f.file.bytes.get().is_some()) {
        if f.has_char(c) {
            return f.id;
        }
    }
    if let Some(hook) = missing_char_hook().get() {
        hook(c);
    }
    prefer
}

/// Whether `bytes` is a font file that maps every character of `sample` to a glyph. The web build
/// checks a language font it fetched before installing it.
pub fn font_bytes_cover(bytes: &[u8], sample: &str) -> bool {
    let Ok(font) = FontRef::from_index(bytes, 0) else { return false };
    let charmap = font.charmap();
    sample.chars().all(|ch| charmap.map(ch).is_some_and(|glyph| glyph.to_u32() != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetched_font_must_parse_and_cover_its_sample() {
        assert!(!font_bytes_cover(b"not a font", "中文"));
        assert!(!font_bytes_cover(INTER_REGULAR, "中文"));
        assert!(font_bytes_cover(INTER_REGULAR, "Cutkala"));
    }

    #[test]
    fn bundled_families_and_resolution() {
        let fams = families();
        let inter = fams.iter().find(|(f, _)| f == "Inter").expect("Inter");
        for s in ["Regular", "Medium", "SemiBold", "Bold", "Italic"] {
            assert!(inter.1.iter().any(|x| x == s), "{s} in {:?}", inter.1);
        }
        assert!(fams.iter().any(|(f, _)| f == "Noto Serif"));
        assert!(fams.iter().any(|(f, _)| f == "JetBrains Mono"));
        let b = resolve("inter", "bold");
        assert_eq!(face(b.face).info.style, "Bold");
        assert!(!b.synth_bold);
        // Noto Serif has only Regular: Bold Italic is synthesised
        let s = resolve("Noto Serif", "Bold Italic");
        assert_eq!(face(s.face).info.family, "Noto Serif");
        assert!(s.synth_bold && s.synth_italic);
        // Inter Bold Italic: nearest is Italic (400) → synth bold
        let bi = resolve("Inter", "Bold Italic");
        assert!(face(bi.face).info.italic && bi.synth_bold && !bi.synth_italic);
    }

    #[test]
    fn bundled_family_scans_system_before_synthesising() {
        // Exact bundled match must stay lazy and not scan.
        let mut scanned = false;
        let exact = resolve_with("Inter", "Bold", false, || scanned = true);
        assert!(!scanned);
        assert!(!exact.synth_bold);
        // A missing style on a bundled family scans before falling back to synthetic weights.
        let mut scanned = false;
        let _ = resolve_with("Noto Serif", "Black Italic", false, || scanned = true);
        assert!(scanned);
    }

    /// Every bundled family is found by its name, says it is under the Open Font License, and shows
    /// its own sample.
    #[test]
    fn bundled_fonts_resolve_cover_their_sample_and_are_ofl() {
        let mut bytes = 0;
        for b in BUNDLED {
            assert!(MOODS.contains(&b.mood), "{}", b.mood);
            for style in ["Regular", "Bold"] {
                let r = resolve(b.family, style);
                assert!(!r.missing, "{}", b.family);
                assert_eq!(face(r.face).info.family, b.family);
            }
            let f = face(resolve_in(b.family, "Regular").unwrap().0.face);
            assert!(f.covers_text(b.sample), "{} lacks a letter of {:?}", b.family, b.sample);
            for file in b.files {
                bytes += file.len();
                let font = FontRef::from_index(file, 0).unwrap();
                let licence: String = [skrifa::string::StringId::LICENSE_DESCRIPTION, skrifa::string::StringId::LICENSE_URL]
                    .into_iter()
                    .flat_map(|id| font.localized_strings(id))
                    .map(|s| s.to_string())
                    .collect();
                // Yatra One names no licence; the OFL.txt it is published with is in assets/fonts/licenses
                assert!(licence.contains("Open Font License") || licence.contains("/OFL") || b.family == "Yatra One", "{}: {licence}", b.family);
            }
        }
        assert!(bytes < 14_500_000, "{bytes}");
    }

    #[test]
    fn variable_fonts_offer_their_styles_and_any_weight_between() {
        let styles = families().into_iter().find(|(f, _)| f == "Montserrat").unwrap().1;
        assert_eq!(styles, ["Thin", "ExtraLight", "Light", "Regular", "Medium", "SemiBold", "Bold", "ExtraBold", "Black"]);
        let ink = |family: &str, style: &str, weight: f32| {
            let st = crate::TextStyle { family: family.into(), style: style.into(), weight, size: 80.0, ..Default::default() };
            let l = crate::layout("Hamburg", &st, &Default::default());
            crate::render::rasterize(&l, &crate::raster::IDENTITY).0.a.iter().sum::<f32>()
        };
        let row = [100.0, 300.0, 450.0, 460.0, 700.0, 900.0].map(|w| ink("Montserrat", "Regular", w));
        assert!(row.windows(2).all(|w| w[1] > w[0]), "heavier has more ink: {row:?}");
        assert_eq!(ink("Montserrat", "Bold", 0.0), row[4], "the named style is the same weight");
        assert_eq!(ink("Montserrat", "Black", 700.0), row[4], "a weight counts more than the style");
        assert_eq!(ink("Poppins", "Regular", 690.0), ink("Poppins", "Bold", 0.0), "the nearest there is");
        let italic = face(resolve_at("Playfair Display", "Italic", 640.0, 80.0).face);
        assert!(italic.info.italic && italic.info.weight == 640);
        // an animated weight makes a bounded number of faces
        let made = || db().read().unwrap().derived.len();
        for w in 0..20_000 {
            resolve_at("Outfit", "Regular", 100.0 + w as f32 * 0.04, 80.0);
        }
        assert!(made() < 1000, "{}", made());
    }

    #[test]
    fn hindi_in_a_latin_font_is_set_in_a_bundled_one_of_that_weight() {
        let f = face(fallback_for('क', resolve("Inter", "Bold").face));
        if craft_japanese().next().is_none() {
            assert_eq!((f.info.family.as_str(), f.info.style.as_str()), ("Hind", "Bold"));
        }
    }

    #[test]
    fn missing_family_falls_back_to_inter() {
        let r = resolve("No Such Font Family 123", "Regular");
        assert_eq!(face(r.face).info.family, "Inter");
        assert!(r.missing);
    }

    /// Native: the system scan reads name tables only and resolves families installed there.
    #[test]
    fn system_scan_finds_fonts() {
        let t = std::time::Instant::now();
        scan_system(); // (another test may have triggered the scan already)
        let n = all_faces().iter().filter(|f| f.info.origin == "system").count();
        eprintln!("system fonts: {n} faces in {:?}", t.elapsed());
        assert_eq!(scan_system(), 0, "scans once");
        if cfg!(target_os = "macos") {
            assert!(n > 20, "{n}");
            let r = resolve("Helvetica", "Bold");
            assert_eq!(face(r.face).info.family, "Helvetica");
            let l = crate::layout("Helvetica", &crate::TextStyle { family: "Helvetica".into(), size: 30.0, ..Default::default() }, &Default::default());
            assert!(!l.missing_font && l.glyphs.iter().all(|g| g.id != 0));
        }
    }

    /// craft-fonts faces are registered after the bundled ones and serve Japanese characters the
    /// requested face lacks: Gothic for sans text, Mincho for serif text.
    #[test]
    fn japanese_falls_back_to_craft_fonts() {
        let craft: Vec<_> = all_faces().into_iter().filter(|f| f.info.origin == CRAFT_ORIGIN).collect();
        if craft_japanese().next().is_none() {
            eprintln!("SKIPPED: built without craft-fonts (set CRAFT_FONTS_DIR to run)");
            assert!(craft.is_empty());
            return;
        }
        assert!(craft.len() >= craft_japanese().count(), "{} faces", craft.len());
        let bundled = all_faces().iter().take_while(|f| f.info.origin == "bundled").count();
        assert!(craft.iter().all(|f| f.id >= bundled), "craft-fonts faces come after the bundled faces");
        let sans = resolve("Inter", "Regular").face;
        let serif = resolve("Noto Serif", "Regular").face;
        for c in "日本語の文字".chars() {
            let g = face(fallback_for(c, sans));
            assert_eq!(g.info.origin, CRAFT_ORIGIN, "{c}");
            assert!(g.has_char(c) && !is_serif(&g.info.family), "{c}: {}", g.info.family);
            let m = face(fallback_for(c, serif));
            assert!(m.has_char(c) && is_serif(&m.info.family), "{c}: {}", m.info.family);
        }
        // the bold UI face for bold text
        let bold = face(fallback_for('日', resolve("Inter", "Bold").face));
        assert!(bold.info.weight >= 600, "{} {}", bold.info.family, bold.info.style);
        // and laid out with real glyphs (no tofu)
        let l = crate::layout("日本語の文字", &crate::TextStyle { size: 40.0, ..Default::default() }, &Default::default());
        assert_eq!(l.glyphs.len(), 6);
        assert!(l.glyphs.iter().all(|g| g.id != 0), "{:?}", l.glyphs);
    }

    #[test]
    fn metrics_and_coverage() {
        let f = face(resolve("Inter", "Regular").face);
        let m = f.metrics(100.0);
        assert!(m.ascent > 80.0 && m.ascent < 110.0, "{m:?}");
        assert!(m.descent > 10.0 && m.descent < 40.0);
        assert!(m.cap_height > 60.0 && m.cap_height < 80.0);
        assert!(f.has_char('A') && f.has_char('Ж'));
        assert!(!f.has_char('\u{5d0}'), "Inter has no Hebrew");
        assert!(f.has_feature(b"liga") || f.has_feature(b"calt"));
    }

    #[test]
    fn adobe_fonts_folders_are_scanned() {
        // #1878: macOS keeps activated fonts as hidden `.r/.<id>.otf`, Windows as `r/<id>` without an extension
        let root = std::env::temp_dir().join(format!("filmcraft-livetype-{}", std::process::id()));
        for d in [".r", "r"] {
            std::fs::create_dir_all(root.join(d)).expect("temp dir");
        }
        std::fs::write(root.join(".r/.12345.otf"), INTER_REGULAR).expect("write");
        std::fs::write(root.join("r/12346"), INTER_REGULAR).expect("write");
        std::fs::write(root.join("r/12347"), b"not a font").expect("write");
        let faces = DirectorySource { dirs: vec![root.clone()] }.faces();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(faces.iter().filter(|f| f.family == "Inter").count(), 2, "{:?}", faces.iter().map(|f| &f.data).collect::<Vec<_>>());
        // and the system scan includes the whole CoreSync path
        let expected = if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Library/Application Support/Adobe/CoreSync/plugins/livetype"))
        } else if cfg!(windows) {
            std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Adobe\\CoreSync\\plugins\\livetype"))
        } else {
            None
        };
        if let Some(expected) = expected {
            assert!(DirectorySource::system().dirs.contains(&expected), "{expected:?}");
        }
    }

    #[test]
    fn covers_text_does_not_keep_file_bytes() {
        let path = std::env::temp_dir().join(format!("filmcraft-covers-text-{}.ttf", std::process::id()));
        std::fs::write(&path, INTER_REGULAR).expect("write temp font");
        let info = FaceInfo {
            family: "Inter".into(),
            style: "Regular".into(),
            weight: 400,
            italic: false,
            index: 0,
            data: FaceData::File(path.clone()),
            origin: "system",
            variation: None,
        };
        let f = Face::new(0, info, Default::default());
        assert!(f.covers_text("A\u{416}"));
        assert!(!f.covers_text("A\u{5d0}"));
        assert!(f.file.bytes.get().is_none(), "probing coverage must not cache the file");
        assert!(f.data().is_some());
        assert!(f.file.bytes.get().is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fetch_retry_deduplicates_in_flight_and_backs_off_after_failure() {
        let mut retry = FetchRetry::default();
        let hindi = "fonts/ui/noto-sans-devanagari/NotoSansDevanagari-Regular.ttf";
        let thai = "fonts/ui/noto-sans-thai/NotoSansThai.ttf";

        // Deduplicated while in flight.
        assert!(retry.begin(hindi, 0.0));
        assert!(!retry.begin(hindi, 0.5));
        assert!(retry.begin(thai, 0.5));
        assert!(!retry.begin(thai, 0.6));

        // First failure waits 2s before retry.
        assert_eq!(retry.finish_err(hindi, 1.0), 2.0);
        assert!(!retry.begin(hindi, 2.9));
        assert!(retry.begin(hindi, 3.0));
        assert!(!retry.begin(hindi, 3.1));

        // Recovery succeeds and prevents further fetches.
        retry.finish_ok(hindi);
        assert!(!retry.begin(hindi, 100.0));

        // Thai backs off cleanly (2s, 4s, ... capped at 600s) then recovers.
        assert_eq!(retry.finish_err(thai, 1.0), 2.0);
        assert!(!retry.begin(thai, 2.5));
        assert!(retry.begin(thai, 3.0));
        assert_eq!(retry.finish_err(thai, 3.0), 4.0);
        assert!(!retry.begin(thai, 6.9));
        assert!(retry.begin(thai, 7.0));
        retry.finish_ok(thai);
        assert!(!retry.begin(thai, 1000.0));
    }

    #[test]
    fn adding_a_font_source_bumps_generation_and_invalidates_layout_cache() {
        let before = generation();
        let style = crate::TextStyle { family: "Inter".into(), size: 24.0, ..Default::default() };
        let para = crate::ParagraphStyle::default();
        let first = crate::layout("नमस्ते दुनिया", &style, &para);

        // Register a unique face name so `add_source` adds an entry and bumps `generation()`.
        let unique = format!("TestGenBump-{}", std::process::id());
        struct OneFace(String);
        impl FontSource for OneFace {
            fn faces(&self) -> Vec<FaceInfo> {
                vec![FaceInfo {
                    family: self.0.clone(),
                    style: "Regular".into(),
                    weight: 400,
                    italic: false,
                    index: 0,
                    data: FaceData::Static(INTER_REGULAR),
                    origin: "test",
                    variation: None,
                }]
            }
        }
        assert_eq!(add_source(&OneFace(unique)), 1);
        assert!(generation() > before, "expected generation to bump after add_source");

        // The unchanged text produces a fresh Arc<Layout> instead of reusing the pre-registration entry.
        let second = crate::layout("नमस्ते दुनिया", &style, &para);
        assert!(!Arc::ptr_eq(&first, &second), "expected layout cache miss after font registration");
    }
}
