//! The Text Studio (`text.*`): themes and ready-made animated titles.
//!
//! [`build`] turns a described style ([`filmcraft_project::text_style`]) into the layers of an
//! ordinary graphic clip for a theme and a frame size, measured so that the words fit the part of
//! the picture that is free. The clip remembers its style and theme in its template link, and what
//! each layer took from the theme in the link's controls, so `text.applyTheme` restyles it by role.
//! When a layer of such a title changes its size (other words, another font), [`restack`] moves the
//! layers around it along, in the same undo step.
//!
//! The user's themes and styles are files beside the preferences: `Text Themes/*.json` and
//! `Text Styles/*.fcgt` (the graphics template format). The theme in use and the favourites are in
//! `text-studio.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::graphic::{self, LayerContent, SHAPE_LAYER, TEXT_LAYER, eval_layer, layer_indices, new_shape_layer, new_text_layer};
use filmcraft_project::graphic_design::{GraphicMeta, LayerExtra};
use filmcraft_project::gtemplate::{ControlKind, GraphicsTemplate, TEMPLATE_EXTENSION, TemplateControl, TemplateLink, ensure_uids, layer_uid, slug};
use filmcraft_project::text_style::{Cut, LINK, Phase, Place, Roles, RowKind, SECTIONS, Shade, TextStyle, Words, builtin_styles};
use filmcraft_project::text_theme::{DEFAULT_THEME, Ink, TextTheme, builtin_themes, rgba};
use filmcraft_project::{ClipId, EffectInstance, HexColor, Interpolation, ItemKind, Label, Param, ParamValue, Project, TrackItem, TrackKind};
use filmcraft_render::graphic_clip::{item_layer_specs, layer_bounds, text_layout};
use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick, TimeRange};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, has_seq, merge_key_p, str_p};
use crate::graphics::{graphic_source, is_graphic, place_video_clip, target_clip};
use crate::{EngineError, Result, Session};

/// The section of the user's own styles.
pub const MINE: &str = "My Styles";
const THEMES_DIR: &str = "Text Themes";
const STYLES_DIR: &str = "Text Styles";
const PREFS: &str = "text-studio.json";
/// More than any theme or style needs; a file beyond it isn't one.
const MAX_FILE_BYTES: u64 = 4 << 20;

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, enabled, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec("text.styles", "List Text Styles", "{}", always, list_styles, false),
        spec("text.themes", "List Text Themes", "{}", always, list_themes, false),
        spec(
            "text.addStyle",
            "Add Title",
            r#"{"style":id,"theme":id?,"text":str|[str]?,"at":seconds?,"clip":id? (restyle this title; default: the selected one),"new":bool? (add one even when a title is selected)}"#,
            has_seq,
            add_style,
            true,
        ),
        spec(
            "text.applyTheme",
            "Apply Text Theme",
            r#"{"theme":id|{…},"scope":"selection"|"sequence"|"none"? (none: only new titles),"merge":bool|key?,"begin":bool?}"#,
            always,
            apply_theme,
            true,
        ),
        spec("text.saveStyle", "Save as Text Style", r#"{"name":str,"clip":id?}"#, has_title, save_style, false),
        spec("text.deleteStyle", "Delete Text Style", r#"{"style":id}"#, always, delete_style, false),
        spec(
            "text.saveTheme",
            "Save Text Theme",
            r##"{"theme":{…}|id?,"name":str?,"colors":["#rrggbb","#rrggbb"?]? (a palette made from these; `theme` then gives the fonts),"path":file? (read it from a file),"replace":id? (change this one of your own instead of adding one)}"##,
            always,
            save_theme,
            false,
        ),
        spec("text.renameTheme", "Rename Text Theme", r#"{"theme":id,"name":str}"#, always, rename_theme, false),
        spec("text.deleteTheme", "Delete Text Theme", r#"{"theme":id}"#, always, delete_theme, false),
        spec("text.exportTheme", "Export Text Theme", r#"{"theme":id,"path":file}"#, always, export_theme, false),
        spec("text.setFavourite", "Favourite Text Style", r#"{"style":id,"on":bool?}"#, always, set_favourite, false),
        spec("text.copyAnimation", "Copy Text Animation", r#"{"clip":id?,"layer":n?}"#, has_title, copy_animation, false),
        spec("text.pasteAnimation", "Paste Text Animation", r#"{"clips":[id]?}"#, has_copied, paste_animation, true),
        spec(
            "text.captionsToTitles",
            "Captions to Titles",
            r#"{"style":id="caption-pop","theme":id?,"captions":[id]? (default: the selected captions, else all of the sequence)}"#,
            has_seq,
            captions_to_titles,
            true,
        ),
    ]
}

fn has_title(s: &Session) -> std::result::Result<(), String> {
    has_seq(s)?;
    target_clip(s, &Value::Null).map(|_| ()).ok_or_else(|| "select a title".into())
}

fn has_copied(s: &Session) -> std::result::Result<(), String> {
    if s.text_animation.is_none() { Err("copy an animation first".into()) } else { has_title(s) }
}

// ------------------------------------------------------------------------------------------------
// Library
// ------------------------------------------------------------------------------------------------

/// What the Text Studio remembers between launches.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub theme: String,
    pub favourites: BTreeSet<String>,
    pub captions: crate::auto_captions::Choices,
}

/// Where the user's themes, styles and choices are; `None` without preferences on disk.
pub fn folder(s: &Session) -> Option<PathBuf> {
    s.prefs_path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
}

/// The files the library is read from, for a watcher.
pub fn watched(folder: &Path) -> [PathBuf; 3] {
    [folder.join(THEMES_DIR), folder.join(STYLES_DIR), folder.join(PREFS)]
}

fn read(path: &Path) -> std::result::Result<Vec<u8>, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_FILE_BYTES {
        return Err("the file is too large".into());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// Write a file in one step, so that an interrupted write leaves no half a file.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// The files of `dir` with the extension `ext`: their stem and bytes, by name.
fn files(dir: &Path, ext: &str) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)))
        .filter_map(|path| Some((path.file_stem()?.to_str()?.to_string(), read(&path).ok()?)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

pub fn prefs(s: &Session) -> Prefs {
    folder(s).and_then(|dir| read(&dir.join(PREFS)).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(crate) fn keep_prefs(s: &Session, prefs: &Prefs) -> Result<()> {
    let Some(dir) = folder(s) else { return Ok(()) };
    write(&dir.join(PREFS), &serde_json::to_vec_pretty(prefs).unwrap_or_default()).map_err(|e| EngineError::Other(e.to_string()))
}

/// The user's themes, whose ids start with `my-`, then the built-in ones.
pub fn themes(s: &Session) -> Vec<TextTheme> {
    let mine = folder(s).map(|dir| files(&dir.join(THEMES_DIR), "json")).unwrap_or_default();
    let mut all: Vec<TextTheme> = mine
        .into_iter()
        .filter_map(|(stem, bytes)| {
            let mut theme = TextTheme::from_json(std::str::from_utf8(&bytes).ok()?).ok()?;
            theme.id = format!("my-{stem}");
            theme.mood = "Mine".into();
            Some(theme)
        })
        .collect();
    all.sort_by_key(|t| t.name.to_lowercase());
    all.extend(builtin_themes());
    all
}

pub fn is_mine(id: &str) -> bool {
    id.starts_with("my-")
}

/// The theme new titles take.
pub fn current_theme(s: &Session) -> TextTheme {
    find_theme(s, &prefs(s).theme).unwrap_or_else(|| builtin_themes().into_iter().find(|t| t.id == DEFAULT_THEME).unwrap_or_else(|| builtin_themes().remove(0)))
}

fn find_theme(s: &Session, key: &str) -> Option<TextTheme> {
    let all = themes(s);
    all.iter().find(|t| t.id == key).or_else(|| all.iter().find(|t| t.name.eq_ignore_ascii_case(key))).cloned()
}

pub(crate) fn theme_p(s: &Session, p: &Value, cmd: &str) -> Result<TextTheme> {
    if let Some(theme) = p.get("theme").filter(|t| t.is_object()) {
        return TextTheme::from_json(&theme.to_string()).map_err(|e| bad(cmd, e));
    }
    match str_p(p, "theme") {
        Some(key) => find_theme(s, key).ok_or_else(|| bad(cmd, format!("no theme `{key}`"))),
        None => Ok(current_theme(s)),
    }
}

/// A style of the gallery: described in code, or a title the user saved.
#[derive(Clone, Debug)]
pub enum Style {
    Built(TextStyle),
    Mine(Box<GraphicsTemplate>),
}

impl Style {
    pub fn id(&self) -> &str {
        match self {
            Style::Built(style) => style.id,
            Style::Mine(t) => &t.id,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Style::Built(style) => style.name,
            Style::Mine(t) => &t.name,
        }
    }
    pub fn section(&self) -> &str {
        match self {
            Style::Built(style) => style.section,
            Style::Mine(_) => MINE,
        }
    }
    pub fn about(&self) -> &str {
        match self {
            Style::Built(style) => style.about,
            Style::Mine(_) => "",
        }
    }
    pub fn seconds(&self) -> f64 {
        match self {
            Style::Built(style) => style.seconds,
            Style::Mine(t) => t.duration.seconds().clamp(0.5, 60.0),
        }
    }
    /// The words it shows until the user writes their own.
    fn samples(&self) -> Vec<String> {
        match self {
            Style::Built(style) => style.words().map(|w| w.sample.to_string()).collect(),
            Style::Mine(t) => words_of(&t.layers),
        }
    }
    /// The layers for a `canvas`-sized frame. `texts` replaces the words, row by row: rows without
    /// any are left out, and what is over goes into the last row.
    pub fn build(&self, theme: &TextTheme, canvas: (u32, u32), texts: Option<&[String]>) -> (Vec<EffectInstance>, GraphicMeta) {
        match self {
            Style::Built(style) => build(style, theme, canvas, texts),
            Style::Mine(t) => build_mine(t, theme, canvas, texts),
        }
    }
}

/// The user's styles, then the built-in ones by section.
pub fn styles(s: &Session) -> Vec<Style> {
    let mine = folder(s).map(|dir| files(&dir.join(STYLES_DIR), TEMPLATE_EXTENSION)).unwrap_or_default();
    let mut all: Vec<Style> = mine
        .into_iter()
        .filter_map(|(stem, bytes)| {
            let mut t = GraphicsTemplate::from_bytes(&bytes).ok()?;
            t.id = format!("my-{stem}");
            Some(Style::Mine(Box::new(t)))
        })
        .collect();
    all.extend(builtin_styles().into_iter().map(Style::Built));
    all
}

pub(crate) fn find_style(s: &Session, key: &str, cmd: &str) -> Result<Style> {
    let all = styles(s);
    all.iter()
        .find(|t| t.id() == key)
        .or_else(|| all.iter().find(|t| t.name().eq_ignore_ascii_case(key)))
        .cloned()
        .ok_or_else(|| bad(cmd, format!("no text style `{key}`")))
}

fn list_styles(s: &mut Session, _: &Value) -> Result<Value> {
    let favourites = prefs(s).favourites;
    let all: Vec<Value> = styles(s)
        .iter()
        .map(|t| {
            json!({"id": t.id(), "name": t.name(), "section": t.section(), "about": t.about(), "seconds": t.seconds(), "words": t.samples(),
                "mine": is_mine(t.id()), "favourite": favourites.contains(t.id())})
        })
        .collect();
    Ok(json!({"sections": SECTIONS, "styles": all}))
}

fn list_themes(s: &mut Session, _: &Value) -> Result<Value> {
    let all: Vec<Value> = themes(s)
        .iter()
        .map(|t| {
            let mut v = serde_json::to_value(t).unwrap_or_default();
            v["mine"] = json!(is_mine(&t.id));
            v
        })
        .collect();
    Ok(json!({"current": current_theme(s).id, "themes": all}))
}

// ------------------------------------------------------------------------------------------------
// Building
// ------------------------------------------------------------------------------------------------

/// The part of a frame no app covers, `[x0, y0, x1, y1]`: on an upright one what Instagram leaves
/// free of a Reel (14% top, 35% bottom, 6% sides), else a margin.
pub fn safe_area((w, h): (u32, u32)) -> [f64; 4] {
    let (w, h) = (f64::from(w), f64::from(h));
    if w / h < 0.65 { [w * 0.06, h * 0.14, w * 0.94, h * 0.65] } else { [w * 0.06, h * 0.06, w * 0.94, h * 0.94] }
}

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    e.params.insert(id.to_string(), Param::new(v));
}
fn float(e: &mut EffectInstance, id: &str, v: f64) {
    set(e, id, ParamValue::Float(v));
}
fn choice(e: &mut EffectInstance, id: &str, v: u32) {
    set(e, id, ParamValue::Choice(v));
}
fn on(e: &mut EffectInstance, id: &str, v: bool) {
    set(e, id, ParamValue::Bool(v));
}
fn colour(e: &mut EffectInstance, id: &str, c: HexColor) {
    set(e, id, ParamValue::Color(rgba(c)));
}
fn num(e: &EffectInstance, id: &str) -> f64 {
    e.param(id).and_then(|p| p.value.as_f64()).unwrap_or(0.0)
}

/// Give a layer what its roles take from `theme`.
fn paint(e: &mut EffectInstance, roles: &Roles, theme: &TextTheme) {
    if e.effect == SHAPE_LAYER {
        if let Some(ink) = roles.fill {
            colour(e, "fill_color", theme.ink(ink));
        }
        let (w, h) = e.param("size").and_then(|p| p.value.as_vec2()).map_or((0.0, 0.0), |v| (v.x, v.y));
        // lines are pills, panels are gentler
        let short = w.min(h);
        float(e, "corner_radius", theme.radius * (short / 2.0).min(w.max(h) * 0.08));
        return;
    }
    let size = num(e, "size");
    if let Some(cut) = roles.cut {
        let face = if cut == Cut::Heading { &theme.heading } else { &theme.body };
        set(e, "font", ParamValue::Text(face.family.clone()));
        set(e, "font_style", ParamValue::Text(face.style.clone()));
        float(e, "weight", face.weight);
        float(e, "tracking", face.tracking + f64::from(roles.spacing));
        if !roles.caps {
            choice(e, "caps", u32::from(face.caps));
        }
    }
    if let Some((from, to)) = roles.gradient {
        choice(e, "fill_kind", 1);
        colour(e, "gradient_start", theme.ink(from));
        colour(e, "gradient_end", theme.ink(to));
    }
    for (ink, id) in [
        (roles.fill, "fill_color"),
        (roles.plate, "background_color"),
        (roles.outline, "stroke_color"),
        (roles.shadow, "shadow_color"),
        (roles.lit, "highlight_color"),
    ] {
        if let Some(ink) = ink {
            colour(e, id, theme.ink(ink));
        }
    }
    if roles.plate.is_some() {
        let pad = num(e, "background_size");
        float(e, "background_radius", theme.radius * (size * 0.6 + pad));
    }
}

fn roles_of(w: &Words) -> Roles {
    Roles {
        cut: Some(w.cut),
        fill: Some(w.ink),
        plate: w.plate.map(|p| p.ink),
        outline: w.outline.map(|(ink, _)| ink),
        shadow: match w.shade {
            Shade::Hard => Some(Ink::Mark),
            Shade::Glow => Some(Ink::Accent),
            Shade::None | Shade::Soft => None,
        },
        lit: (w.highlight > 0).then_some(match w.plate {
            _ if w.highlight == 2 => Ink::Lit,
            Some(plate) if plate.ink == Ink::Surface => Ink::OnCard,
            _ => Ink::Mark,
        }),
        gradient: w.gradient,
        caps: w.caps.is_some(),
        spacing: w.spacing as i32,
    }
}

fn phase(e: &mut EffectInstance, side: &str, p: &Phase) {
    choice(e, &format!("{side}_move"), p.kind);
    choice(e, &format!("{side}_by"), p.by);
    float(e, &format!("{side}_time"), p.seconds);
    float(e, &format!("{side}_spread"), p.spread);
    choice(e, &format!("{side}_order"), p.order);
    choice(e, &format!("{side}_ease"), p.ease);
    float(e, &format!("{side}_amount"), p.amount);
}

/// Everything about `w` that depends on its size in pixels, `size`.
fn sized(e: &mut EffectInstance, w: &Words, size: f64) {
    float(e, "size", size);
    float(e, "leading", w.leading * size);
    if let Some(plate) = w.plate {
        float(e, "background_size", plate.pad * size);
    }
    if let Some((_, width)) = w.outline {
        float(e, "stroke_width", (width * size).max(1.0));
    }
    match w.shade {
        Shade::None => {}
        Shade::Soft => {
            float(e, "shadow_distance", size * 0.025);
            float(e, "shadow_blur", size * 0.22);
        }
        Shade::Hard => float(e, "shadow_distance", size * 0.075),
        Shade::Glow => float(e, "shadow_blur", size * 0.6),
    }
}

fn words_layer(w: &Words, text: &str, align: u32, width: f64, theme: &TextTheme, uid: u64, size: f64) -> EffectInstance {
    let mut e = new_text_layer(text, Vec2::new(0.0, 0.0), size);
    e.layer = Some(Box::new(LayerExtra { uid, ..Default::default() }));
    float(&mut e, "box_width", width);
    choice(&mut e, "align", align);
    float(&mut e, "opacity", w.opacity);
    on(&mut e, "underline", w.underline);
    on(&mut e, "balance", true);
    float(&mut e, "word_spacing", w.gaps);
    if let Some(caps) = w.caps {
        choice(&mut e, "caps", u32::from(caps));
    }
    on(&mut e, "fill", !w.hollow);
    if let Some(plate) = w.plate {
        on(&mut e, "background", true);
        float(&mut e, "background_opacity", plate.opacity);
        choice(&mut e, "background_fit", plate.fit);
    }
    if w.outline.is_some() {
        on(&mut e, "stroke", true);
        choice(&mut e, "stroke_type", u32::from(w.hollow));
    }
    if w.shade != Shade::None {
        on(&mut e, "shadow", true);
        colour(&mut e, "shadow_color", HexColor([0; 3]));
        float(&mut e, "shadow_opacity", if w.shade == Shade::Soft { 45.0 } else { 100.0 });
        float(&mut e, "shadow_distance", 0.0);
        float(&mut e, "shadow_blur", 0.0);
    }
    phase(&mut e, "in", &w.enter);
    phase(&mut e, "out", &w.leave);
    if let Some(keep) = w.keep {
        choice(&mut e, "loop_move", keep.kind);
        choice(&mut e, "loop_by", keep.by);
        float(&mut e, "loop_speed", keep.speed);
        float(&mut e, "loop_amount", keep.amount);
    }
    choice(&mut e, "highlight", w.highlight);
    sized(&mut e, w, size);
    paint(&mut e, &roles_of(w), theme);
    e
}

/// The laid-out size of a text layer: its height, the width of its widest line and that of its
/// longest word.
fn text_size(e: &EffectInstance) -> (f64, f64, f64) {
    let Some(LayerContent::Text(t)) = eval_layer(e, Tick::ZERO, (1920, 1080)).map(|spec| spec.content) else { return (0.0, 0.0, 0.0) };
    let all = text_layout(&t);
    let widest = |layout: &filmcraft_text::Layout| layout.lines.iter().map(|l| f64::from(l.width)).fold(0.0, f64::max);
    let apart =
        graphic::TextProps { text: t.text.split_whitespace().collect::<Vec<_>>().join("\n"), box_width: 0.0, box_height: 0.0, runs: Vec::new(), ..t.clone() };
    (f64::from(all.bounds[3] - all.bounds[1]), widest(&all), widest(&text_layout(&apart)))
}

/// `value` before, at and after the clip's still middle: a shape comes and goes with the words.
fn appear(e: &mut EffectInstance, id: &str, from: f64, to: f64, seconds: f64, whole: Tick, leave: Option<f64>) {
    let at = |s: f64| Tick((s * TICKS_PER_SECOND as f64) as i64);
    let mut p = Param::new(ParamValue::Float(to));
    p.put_keyframe(Tick::ZERO, ParamValue::Float(from));
    p.put_keyframe(at(seconds), ParamValue::Float(to));
    if let Some(first) = p.keyframes.first_mut() {
        first.interp = Interpolation::EaseOut;
    }
    if let Some(leave) = leave {
        p.put_keyframe(whole - at(0.35), ParamValue::Float(to));
        p.put_keyframe(whole, ParamValue::Float(leave));
    }
    e.params.insert(id.to_string(), p);
}

fn shape(uid: u64, size: Vec2, ink: Ink, theme: &TextTheme) -> EffectInstance {
    let mut e = new_shape_layer(0, Vec2::new(0.0, 0.0), size, Vec::new());
    e.layer = Some(Box::new(LayerExtra { uid, ..Default::default() }));
    paint(&mut e, &Roles { fill: Some(ink), ..Roles::default() }, theme);
    e
}

fn control(uid: u64, name: &str, param: &str, roles: &Roles) -> TemplateControl {
    TemplateControl { id: roles.id(uid), name: name.into(), kind: ControlKind::for_param(param), layer: uid, param: param.into(), min: None, max: None }
}

fn link(style: &str, name: &str, theme: &TextTheme, controls: Vec<TemplateControl>) -> TemplateLink {
    TemplateLink { id: format!("{LINK}{style}:{}", theme.id), name: name.into(), controls }
}

/// The style and theme ids of a title made here.
pub fn made_from(meta: Option<&GraphicMeta>) -> Option<(&str, &str)> {
    meta?.template.as_ref()?.id.strip_prefix(LINK)?.rsplit_once(':')
}

/// The layers and settings of `style` in `theme` on a `canvas`-sized frame ([`Style::build`]).
pub fn build(style: &TextStyle, theme: &TextTheme, canvas: (u32, u32), texts: Option<&[String]>) -> (Vec<EffectInstance>, GraphicMeta) {
    let unit = f64::from(canvas.0.min(canvas.1));
    let safe = safe_area(canvas);
    let card = style.card.map_or(0.0, |c| c.pad * unit);
    let side = if style.side.is_some() { 0.036 * unit } else { 0.0 };
    let column = (safe[2] - safe[0]).min(style.width * unit) - 2.0 * card - side;
    let room = safe[3] - safe[1] - 2.0 * card;

    let rows = style.words().count();
    let texts: Vec<Option<String>> = match texts {
        None => style.words().map(|w| Some(w.sample.to_string())).collect(),
        Some(own) if own.len() > rows && rows > 0 => own[..rows - 1].iter().cloned().map(Some).chain([Some(own[rows - 1..].join("\n"))]).collect(),
        // one line of words belongs to the largest row, not to the small one above it
        Some([only]) => {
            let largest = style.words().enumerate().max_by(|a, b| a.1.size.total_cmp(&b.1.size)).map_or(0, |(i, _)| i);
            (0..rows).map(|i| (i == largest).then(|| only.clone())).collect()
        }
        Some(own) => (0..rows).map(|i| own.get(i).cloned()).collect(),
    };

    let dropped = texts.iter().any(Option::is_none);

    struct Laid {
        layer: EffectInstance,
        gap: f64,
        height: f64,
        width: f64,
        /// How far a plate reaches past the words.
        pad: f64,
        roles: Roles,
        name: &'static str,
        param: &'static str,
        bar: bool,
    }
    let mut shrink = 1.0;
    let mut laid: Vec<Laid> = Vec::new();
    for _ in 0..40 {
        laid.clear();
        let mut texts = texts.iter();
        let mut uid = 10;
        for row in &style.rows {
            uid += 1;
            let gap = if laid.is_empty() { 0.0 } else { row.gap * unit * shrink };
            match &row.kind {
                RowKind::Words(w) => {
                    let Some(Some(text)) = texts.next() else { continue };
                    let pad_of = |size: f64| w.plate.map_or(0.0, |p| p.pad * size);
                    let mut size = w.size * unit * shrink;
                    let mut layer = words_layer(w, text, style.align, column - 2.0 * pad_of(size), theme, uid, size);
                    let (mut height, mut width, mut word) = text_size(&layer);
                    while word > column - 2.0 * pad_of(size) && size > unit * 0.012 {
                        size *= ((column - 2.0 * pad_of(size)) / word * 0.99).clamp(0.5, 0.96);
                        layer = words_layer(w, text, style.align, column - 2.0 * pad_of(size), theme, uid, size);
                        (height, width, word) = text_size(&layer);
                    }
                    let pad = pad_of(size);
                    laid.push(Laid {
                        layer,
                        gap,
                        height: height + 2.0 * pad,
                        width: width + 2.0 * pad,
                        pad,
                        roles: roles_of(w),
                        name: w.name,
                        param: "text",
                        bar: false,
                    });
                }
                RowKind::Bar { width, height, ink } => {
                    let (w, h) = (if *width > 0.0 { (width * unit).min(column) } else { column }, (height * unit).max(2.0));
                    let layer = shape(uid, Vec2::new(w, h), *ink, theme);
                    let roles = Roles { fill: Some(*ink), ..Roles::default() };
                    laid.push(Laid {
                        layer,
                        gap,
                        height: h,
                        width: if *width > 0.0 { w } else { 0.0 },
                        pad: 0.0,
                        roles,
                        name: "Line Colour",
                        param: "fill_color",
                        bar: true,
                    });
                }
            }
        }
        // a line has nothing to part once the words on one side of it are gone
        if dropped {
            while laid.last().is_some_and(|l| l.bar) {
                laid.pop();
            }
            while laid.first().is_some_and(|l| l.bar) {
                laid.remove(0);
            }
        }
        if laid.iter().map(|l| l.gap + l.height).sum::<f64>() <= room {
            break;
        }
        shrink *= 0.93;
    }

    let whole = Tick((style.seconds * TICKS_PER_SECOND as f64) as i64);
    let height: f64 = laid.iter().map(|l| l.gap + l.height).sum();
    let widest = laid.iter().map(|l| l.width).fold(0.0, f64::max);
    let top = match style.place {
        Place::Top => safe[1] + card + 0.02 * unit,
        Place::Middle => (safe[1] + safe[3] - height) / 2.0,
        Place::Captions => safe[3] - card - height - 0.04 * unit,
        Place::Bottom => safe[3] - card - height - 0.01 * unit,
    }
    .clamp(safe[1] + card, (safe[3] - card - height).max(safe[1] + card));
    let left = if style.align == 0 { safe[0] + card + side } else { (safe[0] + safe[2] - column) / 2.0 };

    let mut layers = Vec::new();
    let mut controls = Vec::new();
    if let Some(card_style) = style.card {
        let mut e = shape(1, Vec2::new(widest + 2.0 * card, height + 2.0 * card), card_style.ink, theme);
        let x = if style.align == 0 { left + widest / 2.0 } else { left + column / 2.0 };
        set(&mut e, "position", ParamValue::Vec2(Vec2::new(x, top + height / 2.0)));
        appear(&mut e, "opacity", 0.0, card_style.opacity, 0.35, whole, Some(0.0));
        appear(&mut e, "scale", 92.0, 100.0, 0.5, whole, None);
        controls.push(control(1, "Card Colour", "fill_color", &Roles { fill: Some(card_style.ink), ..Roles::default() }));
        layers.push(e);
    }
    if let Some(ink) = style.side {
        let mut e = shape(2, Vec2::new(0.008 * unit, height), ink, theme);
        set(&mut e, "position", ParamValue::Vec2(Vec2::new(left - side + 0.004 * unit, top + height / 2.0)));
        on(&mut e, "uniform_scale", false);
        float(&mut e, "scale_width", 100.0);
        appear(&mut e, "scale", 0.0, 100.0, 0.6, whole, None);
        appear(&mut e, "opacity", 0.0, 100.0, 0.1, whole, Some(0.0));
        controls.push(control(2, "Line Colour", "fill_color", &Roles { fill: Some(ink), ..Roles::default() }));
        layers.push(e);
    }
    let mut y = top;
    for mut l in laid {
        y += l.gap;
        let uid = layer_uid(&l.layer);
        if l.bar {
            let w = l.layer.param("size").and_then(|p| p.value.as_vec2()).map_or(0.0, |v| v.x);
            let x = if style.align == 0 { left } else { left + (column - w) / 2.0 };
            // it grows from where the lines begin
            let from = if style.align == 0 { -w / 2.0 } else { 0.0 };
            set(&mut l.layer, "anchor", ParamValue::Vec2(Vec2::new(from, 0.0)));
            set(&mut l.layer, "position", ParamValue::Vec2(Vec2::new(x + w / 2.0 + from, y + l.height / 2.0)));
            on(&mut l.layer, "uniform_scale", false);
            float(&mut l.layer, "scale", 100.0);
            appear(&mut l.layer, "scale_width", 0.0, 100.0, 0.7, whole, None);
            appear(&mut l.layer, "opacity", 0.0, 100.0, 0.1, whole, Some(0.0));
        } else {
            set(&mut l.layer, "position", ParamValue::Vec2(Vec2::new(left + l.pad, y + l.pad)));
        }
        y += l.height;
        controls.push(control(uid, l.name, l.param, &l.roles));
        layers.push(l.layer);
    }
    let sec = |s: f64| Tick((s * TICKS_PER_SECOND as f64) as i64);
    let meta = GraphicMeta {
        intro: sec(0.75),
        outro: sec(0.4),
        design_duration: whole,
        template: Some(link(style.id, style.name, theme, controls)),
        ..GraphicMeta::default()
    };
    (layers, meta)
}

/// A saved title on another frame: scaled like a template, in the theme's colours and fonts, and
/// moved into the free part of the picture.
fn build_mine(t: &GraphicsTemplate, theme: &TextTheme, canvas: (u32, u32), texts: Option<&[String]>) -> (Vec<EffectInstance>, GraphicMeta) {
    let (mut layers, mut meta) = t.instantiate(canvas);
    let controls = meta.template.take().map(|l| l.controls).unwrap_or_default();
    for e in &mut layers {
        if let Some(roles) = controls.iter().find(|c| c.layer == layer_uid(e)).and_then(|c| Roles::parse(&c.id)) {
            paint(e, &roles, theme);
        }
    }
    if let Some(texts) = texts {
        let mut texts = texts.iter();
        for i in 0..layers.len() {
            if layers[i].effect == TEXT_LAYER
                && let Some(text) = texts.next()
            {
                let before = boxes(&layers, canvas);
                set_words(&mut layers[i], text);
                restack(&mut layers, &before, canvas);
            }
        }
    }
    let safe = safe_area(canvas);
    let all = boxes(&layers, canvas).iter().map(|b| b.rect).reduce(union);
    if let Some(b) = all {
        // what is larger than the free part keeps to its middle
        let shift = |lo: f64, hi: f64, a: f64, z: f64| if z - a > hi - lo { (lo + hi - a - z) / 2.0 } else { (lo - a).max(0.0) + (hi - z).min(0.0) };
        let by = Vec2::new(shift(safe[0], safe[2], b[0], b[2]), shift(safe[1], safe[3], b[1], b[3]));
        layers.iter_mut().for_each(|e| shift_by(e, by));
    }
    meta.template = Some(link(&t.id, &t.name, theme, controls));
    (layers, meta)
}

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn set_words(e: &mut EffectInstance, text: &str) {
    set(e, "text", ParamValue::Text(text.into()));
    if let Some(extra) = e.layer.as_mut() {
        extra.runs.clear();
    }
}

fn words_of(layers: &[EffectInstance]) -> Vec<String> {
    layers
        .iter()
        .filter(|e| e.effect == TEXT_LAYER)
        .filter_map(|e| match e.param("text").map(|p| &p.value) {
            Some(ParamValue::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------
// Keeping a title's rows together
// ------------------------------------------------------------------------------------------------

/// Where a layer stands at rest, plates included.
#[derive(Clone, Debug)]
pub(crate) struct LayerBox {
    index: usize,
    rect: [f64; 4],
    /// Left and right end of its widest line.
    line: Option<[f64; 2]>,
}

#[cfg(test)]
impl LayerBox {
    pub(crate) fn bounds(&self) -> [f64; 4] {
        self.rect
    }
}

/// The layers' boxes in canvas pixels, by effect index.
pub(crate) fn boxes(effects: &[EffectInstance], canvas: (u32, u32)) -> Vec<LayerBox> {
    // past every shape's coming in and before its going
    let at = Tick(TICKS_PER_SECOND);
    layer_indices(effects)
        .into_iter()
        .filter_map(|index| {
            let spec = eval_layer(&effects[index], at, canvas)?;
            let mut rect = layer_bounds(&spec);
            let mut line = None;
            if let LayerContent::Text(t) = &spec.content {
                let k = spec.transform.scale.x;
                let widest = text_layout(t).lines.iter().map(|l| f64::from(l.width)).fold(0.0, f64::max) * k;
                let x = match t.align {
                    1 => (rect[0] + rect[2] - widest) / 2.0,
                    2 => rect[2] - widest,
                    _ => rect[0],
                };
                line = Some([x, x + widest]);
                if let Some((_, pad, _)) = spec.appearance.background {
                    let pad = f64::from(pad) * k;
                    rect = [rect[0] - pad, rect[1] - pad, rect[2] + pad, rect[3] + pad];
                    line = Some([x - pad, x + widest + pad]);
                }
            }
            Some(LayerBox { index, rect, line })
        })
        .collect()
}

fn shift_by(e: &mut EffectInstance, by: Vec2) {
    if let Some(p) = e.params.get_mut("position") {
        p.map_values(|v| v.as_vec2().map_or(v, |q| ParamValue::Vec2(Vec2::new(q.x + by.x, q.y + by.y))));
    }
}

/// After one row changed its size: move what stands below it, let the shapes around it grow or
/// shrink with it, and keep the stack where it stood (hanging from the top, centred, or standing on
/// the bottom, whichever it was nearest to).
pub(crate) fn restack(effects: &mut [EffectInstance], before: &[LayerBox], canvas: (u32, u32)) {
    const SLACK: f64 = 1.0;
    let after = boxes(effects, canvas);
    let text_width = |all: &[LayerBox]| all.iter().filter_map(|b| b.line).reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])]);
    let wider = text_width(&after).zip(text_width(before)).map_or([0.0; 2], |(a, b)| [a[0] - b[0], a[1] - b[1]]);
    let Some((b, a)) = before.iter().zip(&after).find(|(b, a)| {
        b.index == a.index && b.line.is_some() && ((a.rect[3] - a.rect[1] - (b.rect[3] - b.rect[1])).abs() > 0.01 || b.line != a.line || b.rect[1] != a.rect[1])
    }) else {
        return;
    };
    let grown = (a.rect[3] - a.rect[1]) - (b.rect[3] - b.rect[1]);
    shift_by(&mut effects[b.index], Vec2::new(0.0, b.rect[1] - a.rect[1]));
    for other in before.iter().filter(|o| o.index != b.index) {
        let e = &mut effects[other.index];
        if other.rect[1] >= b.rect[3] - SLACK {
            shift_by(e, Vec2::new(0.0, grown));
        } else if other.line.is_none() && other.rect[1] <= b.rect[1] + SLACK && other.rect[3] >= b.rect[3] - SLACK {
            // a panel follows the widest line too, a bar at the side only the height
            let panel = b.line.is_some_and(|l| other.rect[0] <= l[0] && other.rect[2] >= l[1]);
            let (left, right) = if panel { (wider[0], wider[1]) } else { (0.0, 0.0) };
            if let Some(p) = e.params.get_mut("size") {
                p.map_values(|v| v.as_vec2().map_or(v, |s| ParamValue::Vec2(Vec2::new((s.x + right - left).max(1.0), (s.y + grown).max(1.0)))));
            }
            shift_by(e, Vec2::new((left + right) / 2.0, grown / 2.0));
        }
    }
    let Some(stack) = before.iter().map(|b| b.rect).reduce(union) else { return };
    let safe = safe_area(canvas);
    let from_top = (stack[1] - safe[1]).abs();
    let from_bottom = (safe[3] - stack[3]).abs();
    let from_middle = ((stack[1] + stack[3] - safe[1] - safe[3]) / 2.0).abs();
    let up = if from_middle <= from_top.min(from_bottom) {
        grown / 2.0
    } else if from_bottom < from_top {
        grown
    } else {
        0.0
    };
    if up != 0.0 {
        before.iter().for_each(|b| shift_by(&mut effects[b.index], Vec2::new(0.0, -up)));
    }
}

/// Whether setting `props` can change how much room a layer of this title takes.
pub(crate) fn needs_restack(item: &TrackItem, props: &serde_json::Map<String, Value>) -> bool {
    made_from(item.graphic.as_deref()).is_some()
        && props.keys().any(|k| {
            matches!(
                k.as_str(),
                "text"
                    | "font"
                    | "font_style"
                    | "fontStyle"
                    | "size"
                    | "fontSize"
                    | "weight"
                    | "caps"
                    | "tracking"
                    | "word_spacing"
                    | "leading"
                    | "paragraph_spacing"
                    | "balance"
                    | "background"
                    | "background_size"
            )
        })
}

// ------------------------------------------------------------------------------------------------
// Previews
// ------------------------------------------------------------------------------------------------

/// One row of words in `theme`'s heading font with the settings `props`, to show a movement.
pub fn demo(theme: &TextTheme, text: &str, props: &[(&'static str, ParamValue)], seconds: f64) -> Option<Sample> {
    let mut e = new_text_layer(text, Vec2::new(200.0, 150.0), 92.0);
    choice(&mut e, "align", 1);
    paint(&mut e, &Roles { cut: Some(Cut::Heading), fill: Some(Ink::Text), lit: Some(Ink::Mark), ..Roles::default() }, theme);
    props.iter().for_each(|(id, v)| set(&mut e, id, v.clone()));
    if e.param("highlight").is_some_and(|p| p.value == ParamValue::Choice(2)) {
        colour(&mut e, "highlight_color", theme.ink(Ink::Lit));
    }
    Sample::new(vec![e], GraphicMeta::default(), (400, 250), seconds)
}

/// A family's name card: `text` in its own letters and `ink`.
pub fn font_card(family: &str, text: &str, ink: HexColor) -> Option<Sample> {
    let mut e = new_text_layer(text, Vec2::new(200.0, 60.0), 60.0);
    choice(&mut e, "align", 1);
    set(&mut e, "font", ParamValue::Text(family.into()));
    colour(&mut e, "fill_color", ink);
    Sample::new(vec![e], GraphicMeta::default(), (400, 120), 1.0)
}

/// A theme at a glance: its fonts on its surface, with its two accents.
pub fn theme_card(theme: &TextTheme) -> Option<Sample> {
    let words = |text: &str, cut: Cut, at: (f64, f64), size: f64| {
        let mut e = new_text_layer(text, Vec2::new(at.0, at.1), size);
        paint(&mut e, &Roles { cut: Some(cut), fill: Some(Ink::OnSurface), ..Roles::default() }, theme);
        e
    };
    let strip = |ink: Ink, from: f64, to: f64| {
        let mut e = new_shape_layer(0, Vec2::new((from + to) / 2.0, 182.0), Vec2::new(to - from, 36.0), Vec::new());
        colour(&mut e, "fill_color", theme.ink(ink));
        e
    };
    let layers = vec![
        words("Aa", Cut::Heading, (26.0, 100.0), 88.0),
        words("Words and more", Cut::Body, (28.0, 142.0), 27.0),
        strip(Ink::Accent, 0.0, 150.0),
        strip(Ink::Second, 150.0, 250.0),
        strip(Ink::Text, 250.0, 320.0),
    ];
    let mut sample = Sample::new(layers, GraphicMeta::default(), (320, 200), 1.0)?;
    sample.view = [0.0, 0.0, 320.0, 200.0];
    Some(sample)
}

/// A title away from any project, to draw in the gallery.
pub struct Sample {
    item: TrackItem,
    canvas: (u32, u32),
    /// The part of the canvas its words take.
    pub view: [f64; 4],
    pub seconds: f64,
}

impl Sample {
    pub fn new(layers: Vec<EffectInstance>, meta: GraphicMeta, canvas: (u32, u32), seconds: f64) -> Option<Sample> {
        let whole = Tick((seconds * TICKS_PER_SECOND as f64) as i64);
        let mut project = Project::new("sample");
        let rate = FrameRate::FPS_30;
        let source = project.add_item("sample", Label::Rose, ItemKind::Graphic { width: canvas.0, height: canvas.1, rate }, None);
        let mut item = project.make_track_item(source, TrackKind::Video, Tick::ZERO, TimeRange::new(Tick::ZERO, whole), rate)?;
        let rect = |b: &LayerBox| b.line.map_or(b.rect, |l| [l[0], b.rect[1], l[1], b.rect[3]]);
        let view = boxes(&layers, canvas).iter().map(rect).reduce(union)?;
        item.effects.extend(layers);
        item.graphic = Some(Box::new(meta));
        Some(Sample { item, canvas, view, seconds })
    }

    /// The title `at` seconds, its `view` (grown by `margin`, a share of the picture) fitted into
    /// `w`×`h` pixels of straight sRGB.
    pub fn draw(&self, at: f64, (w, h): (usize, usize), margin: f64) -> Vec<u8> {
        let (vw, vh) = ((self.view[2] - self.view[0]).max(1.0), (self.view[3] - self.view[1]).max(1.0));
        let room = 1.0 - 2.0 * margin;
        // one short word must not fill the card: titles keep some of their relative size
        let most = w as f64 / (f64::from(self.canvas.0.min(self.canvas.1)) * 0.5);
        let k = (w as f64 * room / vw).min(h as f64 * room / vh).min(most);
        let (x, y) = ((self.view[0] + self.view[2]) / 2.0, (self.view[1] + self.view[3]) / 2.0);
        let m = Affine { a: k, b: 0.0, c: 0.0, d: k, e: w as f64 / 2.0 - x * k, f: h as f64 / 2.0 - y * k };
        let mut img = filmcraft_render::image::Image::new(w, h);
        let time = Tick((at.clamp(0.0, self.seconds) * TICKS_PER_SECOND as f64) as i64);
        filmcraft_render::graphic_clip::render_graphic(&self.item, time, self.canvas, &m, &mut img);
        img.to_rgba8()
    }

    /// The layers as they stand `at` seconds (tests).
    pub fn specs(&self, at: f64) -> Vec<graphic::LayerSpec> {
        item_layer_specs(&self.item, Tick((at * TICKS_PER_SECOND as f64) as i64), self.canvas).into_iter().map(|(_, spec)| spec).collect()
    }
}

// ------------------------------------------------------------------------------------------------
// Commands
// ------------------------------------------------------------------------------------------------

pub(crate) fn frame(s: &Session) -> Result<(u32, u32)> {
    s.active_sequence().map(|q| (q.settings.width, q.settings.height)).ok_or(EngineError::NoSequence)
}

fn texts_p(p: &Value) -> Option<Vec<String>> {
    match p.get("text")? {
        Value::String(t) => Some(vec![t.clone()]),
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).map(str::to_string).collect()).filter(|v: &Vec<String>| !v.is_empty()),
        _ => None,
    }
}

/// Swap the layers of the title `it` for `layers`, where the first of them stood. A caption keeps the
/// times of its words.
pub(crate) fn relayer(it: &mut TrackItem, mut layers: Vec<EffectInstance>, meta: GraphicMeta) {
    let words = |e: &EffectInstance| words_of(std::slice::from_ref(e)).iter().flat_map(|t| t.split_whitespace()).count();
    if let Some(said) = it.effects.iter().filter_map(|e| e.layer.as_ref()).map(|x| &x.said).find(|said| !said.is_empty())
        && let Some(e) = layer_indices(&layers).get(main_layer(&layers)).copied().and_then(|i| layers.get_mut(i))
        && words(e) == said.len()
        && let Some(extra) = e.layer.as_mut()
    {
        extra.said.clone_from(said);
    }
    let first = layer_indices(&it.effects).first().copied().unwrap_or(it.effects.len());
    it.effects.retain(|e| !graphic::is_layer(e));
    let first = first.min(it.effects.len());
    it.effects.splice(first..first, layers);
    it.graphic = Some(Box::new(meta));
}

/// The first row of words among the layers, or the largest, ready to type into.
pub(crate) fn main_layer(effects: &[EffectInstance]) -> usize {
    let layers = layer_indices(effects);
    let size = |i: &usize| if effects[layers[*i]].effect == TEXT_LAYER { num(&effects[layers[*i]], "size") } else { -1.0 };
    (0..layers.len()).max_by(|a, b| size(a).total_cmp(&size(b)).then(b.cmp(a))).unwrap_or(0)
}

/// The words of a title that are the user's own: `None` while it still shows its style's samples.
fn own_words(s: &Session, it: &TrackItem) -> Option<Vec<String>> {
    let words = words_of(&it.effects);
    let sample = made_from(it.graphic.as_deref()).and_then(|(style, _)| find_style(s, style, "text").ok()).map(|style| style.samples());
    (!words.is_empty() && sample.is_none_or(|sample| words.iter().any(|w| !sample.contains(w)))).then_some(words)
}

fn add_style(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.addStyle";
    let style = find_style(s, str_p(p, "style").ok_or_else(|| bad(CMD, "need `style`"))?, CMD)?;
    let theme = theme_p(s, p, CMD)?;
    let canvas = frame(s)?;
    let texts = texts_p(p);
    let selected = {
        let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
        match p.get("clip").and_then(Value::as_u64).map(ClipId) {
            Some(c) if is_graphic(s, seq, c) => Some(c),
            Some(c) => return Err(bad(CMD, format!("clip {} is not a title", c.0))),
            None if bool_p(p, "new").unwrap_or(false) || p.get("at").is_some() => None,
            None => s.state.selection.iter().copied().find(|c| is_graphic(s, seq, *c)),
        }
    };
    if let Some(clip) = selected {
        let typed = texts.is_some();
        let words = match texts {
            Some(texts) => Some(texts),
            None => s.active_sequence().and_then(|q| q.find_item(clip)).and_then(|(_, it)| own_words(s, it)),
        };
        let (layers, meta) = style.build(&theme, canvas, words.as_deref());
        let layer = main_layer(&layers);
        s.edit_sequence("Change Title Style", |q, _, st| {
            let (_, it) = q.find_item_mut(clip).ok_or(filmcraft_edit::EditError::NoItem(clip))?;
            relayer(it, layers, meta);
            st.selection = vec![clip];
            st.graphic_layers = vec![layer];
            Ok(())
        })?;
        return Ok(json!({"clip": clip.0, "layer": layer, "style": style.id(), "theme": theme.id, "added": false, "samples": !typed && words.is_none()}));
    }
    let (layers, meta) = style.build(&theme, canvas, texts.as_deref());
    let layer = main_layer(&layers);
    let samples = texts.is_none();
    let name = words_of(&layers).get(layer_words(&layers, layer)).and_then(|t| t.lines().next().map(str::to_string)).filter(|t| !t.is_empty());
    let name = name.unwrap_or_else(|| style.name().to_string());
    let seconds = style.seconds();
    let placement = p.get("at").and_then(Value::as_f64).map_or(json!({}), |at| json!({"seconds": at}));
    let clip = s.edit_group("Add Title", |s| {
        let clip = place_video_clip(s, CMD, &name, &placement, "Add Title", layers, move |pr, (w, h, rate)| {
            (graphic_source(pr, w, h, rate), rate.snap_nearest(Tick::from_seconds_f64(seconds)))
        })?;
        s.edit_sequence("Add Title", |q, _, st| {
            let (_, it) = q.find_item_mut(clip).ok_or(filmcraft_edit::EditError::NoItem(clip))?;
            it.graphic = Some(Box::new(meta));
            st.graphic_layers = vec![layer];
            Ok(())
        })?;
        Ok(clip)
    })?;
    Ok(json!({"clip": clip.0, "layer": layer, "style": style.id(), "theme": theme.id, "added": true, "samples": samples}))
}

/// When all words of a title have come in, in the middle of it at the latest.
pub fn settled(it: &TrackItem) -> Tick {
    let enters = |e: &&EffectInstance| e.param("in_move").is_some_and(|p| matches!(p.value, ParamValue::Choice(c) if c > 0));
    let seconds = it.effects.iter().filter(|e| e.effect == TEXT_LAYER).filter(enters).map(|e| num(e, "in_time")).fold(0.0, f64::max);
    let shapes = if it.effects.iter().any(|e| e.effect == SHAPE_LAYER) { 0.7 } else { 0.0 };
    it.start + Tick::from_seconds_f64((seconds.max(shapes) + 0.05).min(it.duration.seconds() / 2.0))
}

/// Which of the words `layer` is.
fn layer_words(layers: &[EffectInstance], layer: usize) -> usize {
    layers.iter().take(layer).filter(|e| e.effect == TEXT_LAYER).count()
}

/// Roles for a title that wasn't made here: its largest words are the heading, a shape behind words
/// is a panel, any other shape the accent.
fn guess_roles(effects: &[EffectInstance], canvas: (u32, u32)) -> Vec<(u64, Roles)> {
    let all = boxes(effects, canvas);
    let largest = all.iter().filter(|b| b.line.is_some()).map(|b| num(&effects[b.index], "size")).fold(0.0, f64::max);
    let covers =
        |a: &LayerBox, b: &LayerBox| b.line.is_some_and(|l| a.rect[0] <= l[0] && a.rect[2] >= l[1] && a.rect[1] <= b.rect[1] && a.rect[3] >= b.rect[3]);
    let flag = |e: &EffectInstance, id: &str| e.param(id).and_then(|p| p.value.as_bool()).unwrap_or(false);
    all.iter()
        .map(|b| {
            let e = &effects[b.index];
            let roles = if b.line.is_some() {
                let plate = flag(e, "background");
                let boxed = plate || all.iter().any(|o| o.line.is_none() && covers(o, b));
                Roles {
                    cut: Some(if num(e, "size") >= largest * 0.8 { Cut::Heading } else { Cut::Body }),
                    fill: Some(if boxed { Ink::OnSurface } else { Ink::Text }),
                    plate: plate.then_some(Ink::Surface),
                    outline: flag(e, "stroke").then_some(Ink::Surface),
                    lit: e.param("highlight").is_some_and(|p| matches!(p.value, ParamValue::Choice(c) if c > 0)).then_some(Ink::Mark),
                    gradient: e.param("fill_kind").is_some_and(|p| p.value == ParamValue::Choice(1)).then_some((Ink::Accent, Ink::Second)),
                    caps: e.param("caps").is_some_and(|p| matches!(p.value, ParamValue::Choice(c) if c > 0)),
                    ..Roles::default()
                }
            } else {
                Roles { fill: Some(if all.iter().any(|o| covers(b, o)) { Ink::Surface } else { Ink::Accent }), ..Roles::default() }
            };
            (layer_uid(e), roles)
        })
        .collect()
}

/// Restyle one title by role. Words too wide for their box in the new font get smaller.
fn retheme(it: &mut TrackItem, theme: &TextTheme, canvas: (u32, u32)) {
    let made = made_from(it.graphic.as_deref()).map(|(style, _)| style.to_string());
    let roles: Vec<(u64, Roles)> = match (&made, it.graphic.as_ref().and_then(|m| m.template.as_ref())) {
        (Some(_), Some(link)) => link.controls.iter().filter_map(|c| Some((c.layer, Roles::parse(&c.id)?))).collect(),
        _ => {
            graphic::ensure_layer_uids(&mut it.effects);
            guess_roles(&it.effects, canvas)
        }
    };
    for index in layer_indices(&it.effects) {
        let uid = layer_uid(&it.effects[index]);
        let Some((_, roles)) = roles.iter().find(|(id, _)| *id == uid) else { continue };
        let before = made.is_some().then(|| boxes(&it.effects, canvas));
        let e = &mut it.effects[index];
        paint(e, roles, theme);
        if let Some(extra) = e.layer.as_mut() {
            // colours and fonts of single letters were chosen against the old theme
            for run in &mut extra.runs {
                run.style.fill = None;
                run.style.font = None;
                run.style.font_style = None;
            }
            extra.runs.retain(|r| !r.style.is_empty());
        }
        let width = num(e, "box_width");
        for _ in 0..12 {
            let word = if e.effect == TEXT_LAYER && width > 0.0 { text_size(e).2 } else { 0.0 };
            if word <= width {
                break;
            }
            for id in ["size", "leading", "background_size", "stroke_width", "shadow_distance", "shadow_blur"] {
                if let Some(p) = e.params.get_mut(id) {
                    p.map_values(|v| v.as_f64().map_or(v, |x| ParamValue::Float(x * (width / word * 0.99).clamp(0.5, 0.97))));
                }
            }
        }
        if let Some(before) = before {
            restack(&mut it.effects, &before, canvas);
        }
    }
    if let (Some(style), Some(link)) = (made, it.graphic.as_mut().and_then(|m| m.template.as_mut())) {
        link.id = format!("{LINK}{style}:{}", theme.id);
    }
}

fn apply_theme(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.applyTheme";
    let theme = theme_p(s, p, CMD)?;
    let clips: Vec<ClipId> = match (str_p(p, "scope").unwrap_or("selection"), s.active_sequence()) {
        ("none", _) | (_, None) => Vec::new(),
        ("sequence", Some(q)) => {
            let all = q.video_tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.items).map(|it| it.id);
            all.filter(|c| is_graphic(s, q, *c)).collect()
        }
        ("selection", Some(q)) => s.state.selection.iter().copied().filter(|c| is_graphic(s, q, *c)).collect(),
        (other, _) => return Err(bad(CMD, format!("unknown scope `{other}`"))),
    };
    if !clips.is_empty() {
        let canvas = frame(s)?;
        let merge = merge_key_p(p, || "text.applyTheme".into());
        if bool_p(p, "begin").unwrap_or(false) {
            s.history.merge_key = None;
        }
        s.edit_sequence_as("Apply Text Theme", merge.as_deref(), |q, _, _| {
            for clip in &clips {
                let (_, it) = q.find_item_mut(*clip).ok_or(filmcraft_edit::EditError::NoItem(*clip))?;
                retheme(it, &theme, canvas);
            }
            Ok(())
        })?;
    }
    let mut kept = prefs(s);
    if kept.theme != theme.id && !p["theme"].is_object() {
        kept.theme.clone_from(&theme.id);
        keep_prefs(s, &kept)?;
    }
    Ok(json!({"theme": theme.id, "titles": clips.len()}))
}

/// A name for a new file of `dir`: the slug of `name`, numbered when it is taken.
fn free_name(dir: &Path, name: &str, ext: &str) -> String {
    let base: String = slug(name).chars().take(60).collect();
    let taken = |stem: &str| dir.join(format!("{stem}.{ext}")).exists();
    if !taken(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|stem| !taken(stem)).unwrap_or(base)
}

fn library(s: &Session, cmd: &str) -> Result<PathBuf> {
    folder(s).ok_or_else(|| bad(cmd, "there is no preferences folder to keep it in"))
}

/// The file of the user's theme or style `id`.
fn mine(s: &Session, id: &str, dir: &str, ext: &str, cmd: &str) -> Result<PathBuf> {
    let stem = id.strip_prefix("my-").filter(|stem| !stem.is_empty() && !stem.contains(['/', '\\', ':']) && *stem != "..");
    let stem = stem.ok_or_else(|| bad(cmd, format!("`{id}` came with the app and stays")))?;
    let path = library(s, cmd)?.join(dir).join(format!("{stem}.{ext}"));
    if path.is_file() { Ok(path) } else { Err(bad(cmd, format!("no `{id}` of your own"))) }
}

fn name_p(p: &Value, cmd: &str) -> Result<String> {
    str_p(p, "name").map(|n| n.trim().chars().take(60).collect::<String>()).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "need `name`"))
}

fn save_style(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.saveStyle";
    let name = name_p(p, CMD)?;
    let clip = target_clip(s, p).ok_or_else(|| bad(CMD, "select a title"))?;
    let canvas = frame(s)?;
    let it = s.active_sequence().and_then(|q| q.find_item(clip)).map(|(_, it)| it.clone()).ok_or_else(|| bad(CMD, "no such clip"))?;
    let mut layers: Vec<EffectInstance> = it.effects.iter().filter(|e| graphic::is_layer(e)).cloned().collect();
    ensure_uids(&mut layers);
    let mut meta = it.graphic.as_deref().cloned().unwrap_or_default();
    let made = made_from(Some(&meta)).is_some();
    let known = meta.template.take().filter(|_| made).map(|l| l.controls).unwrap_or_default();
    let guessed = guess_roles(&layers, canvas);
    let controls = layers
        .iter()
        .map(|e| {
            let uid = layer_uid(e);
            let text = e.effect == TEXT_LAYER;
            known.iter().find(|c| c.layer == uid).cloned().unwrap_or_else(|| {
                let roles = guessed.iter().find(|(id, _)| *id == uid).map(|(_, r)| *r).unwrap_or_default();
                if text { control(uid, "Text", "text", &roles) } else { control(uid, "Colour", "fill_color", &roles) }
            })
        })
        .collect();
    let dir = library(s, CMD)?.join(STYLES_DIR);
    let stem = free_name(&dir, &name, TEMPLATE_EXTENSION);
    let t = GraphicsTemplate {
        id: format!("my-{stem}"),
        name,
        category: MINE.into(),
        canvas: [canvas.0, canvas.1],
        duration: it.duration,
        layers,
        graphic: meta,
        controls,
        ..GraphicsTemplate::default()
    };
    t.validate().map_err(|e| bad(CMD, e.to_string()))?;
    write(&dir.join(format!("{stem}.{TEMPLATE_EXTENSION}")), t.to_json().as_bytes()).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(json!({"style": t.id, "name": t.name}))
}

fn delete_style(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.deleteStyle";
    let id = str_p(p, "style").ok_or_else(|| bad(CMD, "need `style`"))?;
    let path = mine(s, id, STYLES_DIR, TEMPLATE_EXTENSION, CMD)?;
    std::fs::remove_file(&path).map_err(|e| bad(CMD, format!("{}: {e}", path.display())))?;
    let mut kept = prefs(s);
    if kept.favourites.remove(id) {
        keep_prefs(s, &kept)?;
    }
    Ok(Value::Null)
}

fn save_theme(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.saveTheme";
    let mut theme = if let Some(path) = str_p(p, "path") {
        let bytes = read(Path::new(path)).map_err(|e| bad(CMD, format!("{path}: {e}")))?;
        let text = String::from_utf8(bytes).map_err(|_| bad(CMD, format!("{path}: not a text file")))?;
        TextTheme::from_json(&text).map_err(|e| bad(CMD, format!("{path}: not a Cutkala text theme ({e})")))?
    } else if let Some(colours) = p.get("colors").and_then(Value::as_array) {
        let colours: Vec<HexColor> =
            colours.iter().map(|c| c.as_str().and_then(HexColor::parse).ok_or_else(|| bad(CMD, "`colors` are #rrggbb"))).collect::<Result<_>>()?;
        let main = *colours.first().ok_or_else(|| bad(CMD, "need a colour"))?;
        TextTheme::from_colours("My Colours", main, colours.get(1).copied(), &theme_p(s, p, CMD)?)
    } else {
        theme_p(s, p, CMD)?
    };
    if p.get("name").is_some() {
        theme.name = name_p(p, CMD)?;
    }
    if let Some(id) = str_p(p, "replace") {
        theme.id = id.to_string();
        keep_theme(&mine(s, id, THEMES_DIR, "json", CMD)?, &theme).map_err(|e| bad(CMD, e.to_string()))?;
        return Ok(json!({"theme": theme.id, "name": theme.name}));
    }
    let dir = library(s, CMD)?.join(THEMES_DIR);
    let stem = free_name(&dir, &theme.name, "json");
    theme.id = format!("my-{stem}");
    keep_theme(&dir.join(format!("{stem}.json")), &theme).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(json!({"theme": theme.id, "name": theme.name}))
}

fn keep_theme(path: &Path, theme: &TextTheme) -> std::io::Result<()> {
    write(path, &serde_json::to_vec_pretty(theme).map_err(std::io::Error::other)?)
}

fn rename_theme(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.renameTheme";
    let id = str_p(p, "theme").ok_or_else(|| bad(CMD, "need `theme`"))?;
    let path = mine(s, id, THEMES_DIR, "json", CMD)?;
    let mut theme = theme_p(s, p, CMD)?;
    theme.name = name_p(p, CMD)?;
    keep_theme(&path, &theme).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(json!({"theme": theme.id, "name": theme.name}))
}

fn delete_theme(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.deleteTheme";
    let path = mine(s, str_p(p, "theme").ok_or_else(|| bad(CMD, "need `theme`"))?, THEMES_DIR, "json", CMD)?;
    std::fs::remove_file(&path).map_err(|e| bad(CMD, format!("{}: {e}", path.display())))?;
    Ok(Value::Null)
}

fn export_theme(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.exportTheme";
    let path = str_p(p, "path").ok_or_else(|| bad(CMD, "need `path`"))?;
    keep_theme(Path::new(path), &theme_p(s, p, CMD)?).map_err(|e| bad(CMD, format!("{path}: {e}")))?;
    Ok(json!({"path": path}))
}

fn set_favourite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.setFavourite";
    let id = find_style(s, str_p(p, "style").ok_or_else(|| bad(CMD, "need `style`"))?, CMD)?.id().to_string();
    let mut kept = prefs(s);
    let on = bool_p(p, "on").unwrap_or(!kept.favourites.contains(&id));
    if on {
        kept.favourites.insert(id.clone())
    } else {
        kept.favourites.remove(&id)
    };
    keep_prefs(s, &kept)?;
    Ok(json!({"style": id, "favourite": on}))
}

/// The movement of a text layer: every setting of it but the highlight's colour, which belongs to
/// the title's own palette.
fn animation(e: &EffectInstance) -> BTreeMap<String, ParamValue> {
    filmcraft_project::text_motion::motion_params()
        .into_iter()
        .filter(|d| d.id != "highlight_color")
        .map(|d| (d.id.to_string(), e.param(d.id).map_or(d.default, |p| p.value.clone())))
        .collect()
}

fn copy_animation(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.copyAnimation";
    let clip = target_clip(s, p).ok_or_else(|| bad(CMD, "select a title"))?;
    let (_, index) = crate::graphics::layer_effect_index(s, clip, p)?;
    let e = s.active_sequence().and_then(|q| q.find_item(clip)).and_then(|(_, it)| it.effects.get(index)).filter(|e| e.effect == TEXT_LAYER);
    let copied = animation(e.ok_or_else(|| bad(CMD, "select words, not a shape"))?);
    s.text_animation = Some(copied);
    Ok(Value::Null)
}

fn paste_animation(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.pasteAnimation";
    let copied = s.text_animation.clone().ok_or_else(|| bad(CMD, "copy an animation first"))?;
    let clips = {
        let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
        let named = crate::commands::target_clips_p(s, p, CMD)?;
        let mut clips = named.unwrap_or_else(|| s.state.selection.clone());
        clips.retain(|c| is_graphic(s, q, *c));
        if clips.is_empty() {
            clips.extend(target_clip(s, &Value::Null));
        }
        clips
    };
    let mut layers = 0;
    s.edit_sequence("Paste Text Animation", |q, _, _| {
        for clip in &clips {
            let (_, it) = q.find_item_mut(*clip).ok_or(filmcraft_edit::EditError::NoItem(*clip))?;
            for e in it.effects.iter_mut().filter(|e| e.effect == TEXT_LAYER) {
                copied.iter().for_each(|(id, v)| set(e, id, v.clone()));
                layers += 1;
            }
        }
        Ok(())
    })?;
    Ok(json!({"clips": clips.len(), "layers": layers}))
}

fn captions_to_titles(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.captionsToTitles";
    let style = find_style(s, str_p(p, "style").unwrap_or("caption-pop"), CMD)?;
    let theme = theme_p(s, p, CMD)?;
    let canvas = frame(s)?;
    let captions: Vec<u64> = match p.get("captions").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_u64).collect(),
        None if !s.state.caption_selection.is_empty() => s.state.caption_selection.iter().map(|c| c.0).collect(),
        None => s.active_sequence().map(|q| q.caption_tracks.iter().flat_map(|t| &t.captions).map(|c| c.id.0).collect()).unwrap_or_default(),
    };
    if captions.is_empty() {
        return Err(bad(CMD, "there are no captions"));
    }
    s.one_undo_step_or_none("Captions to Titles", |s| {
        let made = s.execute("graphics.upgradeCaption", json!({"captions": captions}))?;
        let clips: Vec<ClipId> = made["clips"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(ClipId).collect();
        s.edit_sequence("Captions to Titles", |q, _, st| {
            for clip in &clips {
                let (_, it) = q.find_item_mut(*clip).ok_or(filmcraft_edit::EditError::NoItem(*clip))?;
                // a caption's own line breaks were for another width
                let words = words_of(&it.effects).join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
                let (layers, meta) = style.build(&theme, canvas, Some(&[words]));
                relayer(it, layers, meta);
            }
            st.selection.clone_from(&clips);
            st.graphic_layers = vec![0];
            Ok(())
        })?;
        Ok(json!({"clips": clips.iter().map(|c| c.0).collect::<Vec<_>>(), "style": style.id()}))
    })
}

#[cfg(test)]
#[path = "text_studio_tests.rs"]
mod tests;
