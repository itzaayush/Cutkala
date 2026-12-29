//! The user's own LUTs, shared by every project (`lutLibrary.*`).
//!
//! They are files in a folder `LUTs` beside the preferences: a LUT's id is its file name, and the
//! folder is the only list, so a file the user puts there by hand joins it. A LUT given to a clip is
//! copied into the project (`lumetri.setLook`), which therefore opens without the library.
//!
//! An import takes `.cube` and `.3dl` files, Lightroom profiles (their colour table is kept as a
//! `.cube`) and `.zip` archives of these. What cannot be used is skipped with its reason.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use filmcraft_color::{Lut, LutFormat};
use filmcraft_project::{MAX_LUT_TEXT_BYTES, ParamValue, Project};
use serde_json::{Value, json};

use crate::color::{LutFile, lumetri_clip, parse_lut, set_lumetri_param};
use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, has_seq, str_p};
use crate::{EngineError, Result, Session};

/// The files an import takes.
pub const IMPORT_EXTENSIONS: [&str; 4] = ["cube", "3dl", "xmp", "zip"];

const FAVOURITES: &str = "favourites.json";
/// Bounds on an archive: its own size, what its LUTs may expand to together, and its entries.
const MAX_ZIP_BYTES: u64 = 256 << 20;
const MAX_ZIP_TOTAL: u64 = 1 << 30;
const MAX_ZIP_ENTRIES: u64 = 10_000;

/// A LUT of the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its file name.
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// When the file was written (ns since 1970): with `path` it identifies the table.
    pub modified: u128,
    pub favourite: bool,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// Ids of the LUTs that joined the library.
    pub added: Vec<String>,
    /// Ids of the LUTs that were in it already.
    pub known: Vec<String>,
    /// File (or archive ▸ entry) and why it was skipped.
    pub skipped: Vec<(String, String)>,
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, enabled, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec("lutLibrary.list", "List LUT Library", "{}", always, list_command, false),
        spec("lutLibrary.import", "Import LUTs…", r#"{"paths":[str]}"#, always, import_command, false),
        spec("lutLibrary.remove", "Remove from LUT Library", r#"{"id":str}"#, always, remove, false),
        spec("lutLibrary.setFavourite", "Favourite LUT", r#"{"id":str|"builtin:<id>","on":bool?}"#, always, set_favourite, false),
        spec("lutLibrary.apply", "Apply LUT", r#"{"id":str|"builtin:<id>"|"lib:<id>"|"","clip":id?,"as":"look"|"input"?}"#, has_seq, apply, true),
    ]
}

/// The library's folder; `None` without preferences on disk.
pub fn folder(s: &Session) -> Option<PathBuf> {
    s.prefs_path.as_ref().and_then(|p| p.parent()).map(|d| d.join("LUTs"))
}

/// The library's LUTs, favourites first, then by name.
pub fn list(folder: &Path) -> Vec<Entry> {
    let favourites = favourites(folder);
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let id = file.file_name().into_string().ok()?;
            let path = file.path();
            let meta = std::fs::metadata(&path).ok()?;
            if id.starts_with('.') || !meta.is_file() || LutFormat::from_path(&id).is_none() {
                return None;
            }
            let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            Some(Entry { name: path.file_stem()?.to_string_lossy().into_owned(), path, bytes: meta.len(), modified, favourite: favourites.contains(&id), id })
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.favourite, e.name.to_lowercase(), e.id.clone()));
    entries
}

/// Ids of the favourites: library LUTs, and built-in looks as `builtin:<id>`.
pub fn favourites(folder: &Path) -> BTreeSet<String> {
    std::fs::read(folder.join(FAVOURITES)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

fn keep_favourites(folder: &Path, favourites: &BTreeSet<String>) -> std::io::Result<()> {
    write(folder, FAVOURITES, &json!(favourites).to_string())
}

/// Write `name` into `folder` in one step, so that an interrupted write leaves no half a file.
fn write(folder: &Path, name: &str, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!(".{name}.part"));
    std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, folder.join(name))).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// Read a library LUT.
pub fn read(path: &Path) -> std::result::Result<Lut, String> {
    crate::color::read_lut(&path.to_string_lossy(), None).map(|file| file.lut).map_err(reason)
}

/// Why a file was refused, without the command's name.
fn reason(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    }
}

/// Import the files at `paths` into the library. It needs no session, so that a window can run it
/// on another thread.
pub fn import(folder: &Path, paths: &[String]) -> Imported {
    let mut import = Import { folder, sizes: HashMap::new(), done: Imported::default() };
    for entry in list(folder) {
        import.sizes.entry(entry.bytes).or_default().push(entry.id);
    }
    for path in paths {
        let label = Path::new(path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        let zip = Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
        let done = if zip { import.archive(path, &label) } else { file_text(path).and_then(|text| import.add(&label, text)) };
        if let Err(why) = done {
            import.done.skipped.push((label, why));
        }
    }
    import.done
}

fn file_text(path: &str) -> std::result::Result<String, String> {
    let bytes = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if bytes > MAX_LUT_TEXT_BYTES as u64 {
        return Err(format!("larger than the {} MB a LUT may have", MAX_LUT_TEXT_BYTES >> 20));
    }
    text_of(std::fs::read(path).map_err(|e| e.to_string())?)
}

fn text_of(bytes: Vec<u8>) -> std::result::Result<String, String> {
    String::from_utf8(bytes).map_err(|_| "not a text file".to_string())
}

struct Import<'a> {
    folder: &'a Path,
    /// The library's LUTs by size, to find a LUT that is there already.
    sizes: HashMap<u64, Vec<String>>,
    done: Imported,
}

impl Import<'_> {
    /// Take the LUT `text` of the file called `label`.
    fn add(&mut self, label: &str, text: String) -> std::result::Result<(), String> {
        // the message names the file, which `skipped` does too
        let LutFile { name, format, text, .. } = parse_lut(label, text, None).map_err(|e| {
            let why = reason(e);
            why.strip_prefix(&format!("{label}: ")).map_or(why.clone(), str::to_string)
        })?;
        let size = text.len() as u64;
        if size > MAX_LUT_TEXT_BYTES as u64 {
            return Err(format!("larger than the {} MB a LUT may have", MAX_LUT_TEXT_BYTES >> 20));
        }
        let same = |id: &&String| std::fs::read(self.folder.join(id)).is_ok_and(|known| known == text.as_bytes());
        if let Some(id) = self.sizes.get(&size).and_then(|ids| ids.iter().find(same)) {
            self.done.known.push(id.clone());
            return Ok(());
        }
        let name = file_name(&name);
        let named = |n: usize| if n == 1 { format!("{name}.{}", format.extension()) } else { format!("{name} ({n}).{}", format.extension()) };
        let id = (1..10_000).map(named).find(|id| !self.folder.join(id).exists()).ok_or("too many LUTs have this name")?;
        write(self.folder, &id, &text).map_err(|e| e.to_string())?;
        self.sizes.entry(size).or_default().push(id.clone());
        self.done.added.push(id);
        Ok(())
    }

    /// Take every LUT of the archive at `path`. Only an entry's own name is used, never its folders.
    fn archive(&mut self, path: &str, label: &str) -> std::result::Result<(), String> {
        if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_ZIP_BYTES {
            return Err(format!("larger than the {} MB an archive may have", MAX_ZIP_BYTES >> 20));
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let limits = craft_zip::Limits { max_entries: MAX_ZIP_ENTRIES, max_total_bytes: MAX_ZIP_TOTAL };
        let mut archive = craft_zip::Archive::open(&bytes, limits).map_err(|e| e.to_string())?;
        let mut luts = 0;
        for at in 0..archive.len() {
            let Ok(Some(entry)) = archive.raw_entry_name(at) else { continue };
            let own = entry.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
            // `._name` and `__MACOSX` are what a Mac adds to its archives
            let lut = Path::new(&own).extension().is_some_and(|ext| ["cube", "3dl", "xmp"].iter().any(|known| ext.eq_ignore_ascii_case(known)));
            if !lut || own.starts_with("._") || entry.starts_with("__MACOSX") {
                continue;
            }
            luts += 1;
            let done = match archive.read_index(at, MAX_LUT_TEXT_BYTES as u64) {
                Ok(Some(bytes)) => text_of(bytes).and_then(|text| self.add(&own, text)),
                Ok(None) => Err("its path leads out of the archive".to_string()),
                Err(e) => Err(e.to_string()),
            };
            if let Err(why) = done {
                self.done.skipped.push((format!("{label} ▸ {own}"), why));
            }
        }
        if luts == 0 { Err("holds no LUTs".to_string()) } else { Ok(()) }
    }
}

/// `name` as a file name on every system.
fn file_name(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).take(100).collect();
    let name = name.trim().trim_matches('.').trim();
    if name.is_empty() { "LUT".to_string() } else { name.to_string() }
}

fn library(s: &Session, cmd: &str) -> Result<PathBuf> {
    folder(s).ok_or_else(|| bad(cmd, "there is no preferences folder to keep LUTs in"))
}

fn list_command(s: &mut Session, _: &Value) -> Result<Value> {
    let Some(folder) = folder(s) else { return Ok(json!({"folder": null, "luts": []})) };
    let luts: Vec<Value> = list(&folder)
        .iter()
        .map(|e| json!({"id": e.id, "name": e.name, "path": e.path.to_string_lossy(), "bytes": e.bytes, "favourite": e.favourite}))
        .collect();
    Ok(json!({"folder": folder.to_string_lossy(), "luts": luts}))
}

fn import_command(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "lutLibrary.import";
    let paths: Vec<String> = p.get("paths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if paths.is_empty() {
        return Err(bad(CMD, "need `paths`"));
    }
    let done = import(&library(s, CMD)?, &paths);
    let skipped: Vec<Value> = done.skipped.iter().map(|(file, reason)| json!({"file": file, "reason": reason})).collect();
    Ok(json!({"added": done.added, "known": done.known, "skipped": skipped}))
}

fn find(folder: &Path, id: &str, cmd: &str) -> Result<Entry> {
    list(folder).into_iter().find(|e| e.id == id).ok_or_else(|| bad(cmd, format!("no LUT `{id}` in the library")))
}

/// How many clips of the project use the library LUT `entry`, as look or as camera LUT.
pub fn clips_using(project: &Project, entry: &Entry) -> usize {
    let same = |l: &&filmcraft_project::ProjectLut| {
        l.source_path.as_deref().is_some_and(|p| Path::new(p) == entry.path) || (l.name == entry.name && l.text.len() as u64 == entry.bytes)
    };
    let references: Vec<String> = project.luts.iter().filter(same).map(|l| format!("lib:{}", l.id)).collect();
    let used = |v: &filmcraft_project::Param| matches!(&v.value, ParamValue::Text(t) if references.contains(t));
    let clips = project.items.values().filter_map(|i| i.as_sequence()).flat_map(|q| q.all_tracks()).flat_map(|t| &t.items);
    // or its footage has it as the camera's
    let footage = |c: &filmcraft_project::TrackItem| project.item(c.item).is_some_and(|i| i.metadata.values().any(|v| references.contains(v)));
    clips.filter(|c| footage(c) || c.effects.iter().flat_map(|e| e.params.values()).any(used)).count()
}

/// Delete a LUT's file. Projects that use it keep their copy.
fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "lutLibrary.remove";
    let folder = library(s, CMD)?;
    let entry = find(&folder, str_p(p, "id").ok_or_else(|| bad(CMD, "need `id`"))?, CMD)?;
    std::fs::remove_file(&entry.path).map_err(|e| bad(CMD, format!("{}: {e}", entry.path.display())))?;
    let mut favourites = favourites(&folder);
    if favourites.remove(&entry.id) {
        keep_favourites(&folder, &favourites).map_err(|e| bad(CMD, e.to_string()))?;
    }
    Ok(Value::Null)
}

fn set_favourite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "lutLibrary.setFavourite";
    let folder = library(s, CMD)?;
    let id = str_p(p, "id").ok_or_else(|| bad(CMD, "need `id`"))?;
    if !id.starts_with("builtin:") {
        find(&folder, id, CMD)?;
    } else if filmcraft_render::luts::resolve(None, id).is_none() {
        return Err(bad(CMD, format!("unknown LUT `{id}`")));
    }
    let mut favourites = favourites(&folder);
    let on = bool_p(p, "on").unwrap_or(!favourites.contains(id));
    if if on { favourites.insert(id.to_string()) } else { favourites.remove(id) } {
        keep_favourites(&folder, &favourites).map_err(|e| bad(CMD, e.to_string()))?;
    }
    Ok(json!({"id": id, "favourite": on}))
}

/// Give a clip a LUT of the library (or a built-in or project LUT by reference; "" for none) as its
/// creative look or its input LUT, in one undo step. The section it belongs to is switched on, and
/// the library LUT it replaces leaves the project when nothing else uses it: trying twenty looks
/// must not leave twenty tables in the project's file.
fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "lutLibrary.apply";
    let id = str_p(p, "id").ok_or_else(|| bad(CMD, "need `id` (\"\" for none)"))?;
    let (command, param, section, label) = match str_p(p, "as") {
        None | Some("look") => ("lumetri.setLook", "look_lut", "creative_on", "Creative Look"),
        Some("input") => ("lumetri.setInputLut", "input_lut", "basic_on", "Input LUT"),
        Some(other) => return Err(bad(CMD, format!("unknown place `{other}`"))),
    };
    let kept = folder(s);
    let mut params = if id.is_empty() || id.starts_with("lib:") || id.starts_with("builtin:") {
        json!({"lut": id})
    } else {
        json!({"path": find(&library(s, CMD)?, id, CMD)?.path.to_string_lossy()})
    };
    s.edit_group(label, |s| {
        let (clip, idx) = lumetri_clip(s, p, CMD)?;
        let value = |s: &Session, id: &str| {
            let grade = s.active_sequence().and_then(|q| q.find_item(clip)).and_then(|(_, it)| it.effects.get(idx));
            grade.and_then(|e| e.param(id)).map(|v| v.value.clone())
        };
        let before = value(s, param);
        params["clip"] = json!(clip.0);
        let set = s.execute(command, params)?;
        if value(s, section) == Some(ParamValue::Bool(false)) {
            set_lumetri_param(s, clip, idx, section, ParamValue::Bool(true), label)?;
        }
        // the Look menu applies where there is no look LUT, so None clears it too
        if id.is_empty() && param == "look_lut" && value(s, "look").is_some_and(|v| v != ParamValue::Choice(0)) {
            set_lumetri_param(s, clip, idx, "look", ParamValue::Choice(0), label)?;
        }
        if let (Some(ParamValue::Text(old)), Some(folder)) = (before, kept)
            && let Some(lut) = old.strip_prefix("lib:")
            && s.project.luts.iter().any(|l| l.id == lut && l.source_path.as_deref().is_some_and(|path| Path::new(path).starts_with(&folder)))
            && !uses(&s.project, &old)
        {
            s.edit(label, |project, _| {
                project.luts.retain(|l| l.id != lut);
                Ok(())
            })?;
        }
        Ok(set)
    })
}

/// Whether a clip, a sequence or the footage of the project uses the LUT `reference`.
fn uses(project: &Project, reference: &str) -> bool {
    project.items.values().any(|item| {
        item.metadata.values().any(|v| v == reference)
            || item.as_sequence().is_some_and(|q| {
                let effects = q.all_tracks().flat_map(|t| t.items.iter().flat_map(|c| &c.effects).chain(&t.effects)).chain(&q.master_effects);
                effects.flat_map(|e| e.params.values()).any(|v| matches!(&v.value, ParamValue::Text(t) if t == reference))
            })
    })
}

#[cfg(test)]
#[path = "lut_library_tests.rs"]
mod tests;
