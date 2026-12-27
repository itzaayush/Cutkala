//! Instagram exports for every client: a Story over 60 seconds trimmed or split, the free-space check
//! before an export starts, and `export.checkInstagram`.

use std::path::Path;

use filmcraft_export::instagram::{self, Problem};
use filmcraft_export::{ExportSettings, InstagramKind, format_bytes};
use filmcraft_project::{ItemId, Project};
use filmcraft_time::TimeRange;
use serde_json::Value;

use crate::commands::{bad, str_p};
use crate::{EngineError, Result, Session};

/// The ranges an export of `settings` makes, one per file: its own, or with `overLength` what a Story
/// over 60 seconds becomes (`trim` its start, `split` numbered parts). Refuses what Instagram would.
pub(crate) fn parts(project: &Project, seq: ItemId, settings: &ExportSettings, p: &Value, cmd: &str) -> Result<Vec<Option<TimeRange>>> {
    let whole = vec![settings.range];
    let Some(kind) = settings.instagram_kind() else { return Ok(whole) };
    let q = project.sequence(seq).ok_or(EngineError::NoSequence)?;
    let s = &q.settings;
    let rate = settings.resolve(s.width, s.height, s.frame_rate, s.sample_rate).rate;
    let range = filmcraft_export::export_range(project, seq, settings).map_err(|e| bad(cmd, e.to_string()))?;
    match instagram::problem(kind, rate, range) {
        None => Ok(whole),
        Some(why @ Problem::TooLong { kind: InstagramKind::Story, .. }) => match str_p(p, "overLength") {
            Some("trim") => Ok(vec![Some(instagram::trimmed(kind, rate, range))]),
            Some("split") => Ok(instagram::split(kind, rate, range).into_iter().map(Some).collect()),
            Some(other) => Err(bad(cmd, format!("overLength `{other}`: trim | split"))),
            None => Err(bad(cmd, format!("{why} (overLength: trim | split)"))),
        },
        Some(why) => Err(bad(cmd, why.to_string())),
    }
}

/// `Reel.mp4` as part `n` (from 1): `Reel_1.mp4`.
pub(crate) fn numbered(path: &str, n: usize) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}_{n}.{ext}"),
        None => format!("{path}_{n}"),
    }
}

/// Refuse an export its disk has no room for. A file it replaces makes room.
pub(crate) fn check_free_space(project: &Project, seq: ItemId, settings: &ExportSettings) -> Result<()> {
    let Some(q) = project.sequence(seq) else { return Ok(()) };
    let path = Path::new(&settings.path);
    let folder = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Some(free) = filmcraft_export::free_space(folder) else { return Ok(()) };
    let Ok(range) = filmcraft_export::export_range(project, seq, settings) else { return Ok(()) };
    let s = &q.settings;
    let needed = settings.estimate_bytes(s.width, s.height, s.frame_rate, s.sample_rate, range.duration);
    let replaced = std::fs::metadata(path).map_or(0, |m| m.len());
    if needed > free.saturating_add(replaced) {
        let (needed, free) = (format_bytes(needed), format_bytes(free));
        return Err(EngineError::Other(format!("not enough disk space: this export needs about {needed}, and {} has {free} free", folder.display())));
    }
    Ok(())
}

/// `export.checkInstagram`.
pub(crate) fn check(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "export.checkInstagram";
    let path = str_p(p, "path").map(crate::export_tools::expand_home).ok_or_else(|| bad(cmd, "need `path`"))?;
    let kind = str_p(p, "kind").unwrap_or("reel");
    let kind = InstagramKind::from_name(kind).ok_or_else(|| bad(cmd, format!("kind `{kind}`: reel | story")))?;
    let check = instagram::check_file(Path::new(&path), kind).map_err(|e| EngineError::Other(e.to_string()))?;
    serde_json::to_value(check).map_err(|e| EngineError::Other(e.to_string()))
}
