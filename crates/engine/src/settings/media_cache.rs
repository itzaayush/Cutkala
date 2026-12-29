use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use filmcraft_export::{format_bytes, free_space};
use filmcraft_project::MediaRef;
use web_time::Instant;

use super::prefs::MediaCachePrefs;
use super::{EngineError, Path, PathBuf, Result, Session, json};

// ------------------------------------------------------------------ media cache

/// The folder FilmCraft makes inside a custom media cache location.
pub const CUSTOM_CACHE_FOLDER: &str = "Cutkala Media Cache";

/// The media cache folder: a folder of its own inside the configured location (as Premiere keeps
/// its cache in a dedicated subfolder), else `<data dir>/Media Cache`. The cache policy and
/// "Delete…" remove every file in this folder, so it must never be a folder the user chose: a
/// location like the home folder or a footage folder would lose unrelated files (#2772).
pub fn media_cache_dir(prefs: &MediaCachePrefs, data_dir: Option<&Path>) -> Option<PathBuf> {
    if !prefs.location.trim().is_empty() {
        return Some(PathBuf::from(prefs.location.trim()).join(CUSTOM_CACHE_FOLDER));
    }
    data_dir.map(|d| d.join("Media Cache"))
}

/// Where render previews go inside the media cache.
pub fn previews_root(cache: &Path) -> PathBuf {
    cache.join("Previews")
}

/// The render previews folder of the project saved at `path` inside the media cache.
pub fn project_previews(cache: &Path, path: &str) -> PathBuf {
    let stem = Path::new(path).file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
    previews_root(cache).join(format!("{stem}-{}", crate::transcript_long::key(&[path])))
}

/// Where light copies (proxies) go when no folder was chosen for them.
pub fn light_copies(cache: &Path) -> PathBuf {
    cache.join("Light Copies")
}

/// When the light copies were last used, by file name, and the projects' render previews, by folder
/// name. A light copy's own time stays as it is: a new one would read as a changed file.
const LAST_USED: &str = "last-used.json";

fn last_used(cache: &Path) -> BTreeMap<String, u64> {
    std::fs::read(cache.join(LAST_USED)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Note that the light copies and previews folders among `used` are in use at `now`; written at most once an hour.
fn note_use(cache: &Path, used: &[PathBuf], now: SystemTime) {
    let folders = [light_copies(cache), previews_root(cache)];
    let known = |p: &&PathBuf| folders.iter().any(|f| p.parent() == Some(f)) && p.exists();
    let names: Vec<String> = used.iter().filter(known).filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    let mut times = last_used(cache);
    let now = seconds(now);
    if names.iter().all(|name| times.get(name).is_some_and(|t| t.abs_diff(now) < 3600)) {
        return;
    }
    times.extend(names.into_iter().map(|name| (name, now)));
    times.retain(|name, _| folders.iter().any(|f| f.join(name).exists()));
    let _ = filmcraft_format::atomic_write(&cache.join(LAST_USED), json!(times).to_string().as_bytes());
}

/// Files under `dir` (recursively): (path, bytes, last used). For most files that is when they were written.
fn cache_files(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let used = last_used(dir);
    let (copies, previews) = (light_copies(dir), previews_root(dir));
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(e.path());
            } else if d != dir || e.file_name() != LAST_USED {
                let written = md.modified().unwrap_or(UNIX_EPOCH);
                let name = if d == copies { Some(e.file_name()) } else { d.file_name().filter(|_| d.parent() == Some(&previews)).map(Into::into) };
                let noted = name.and_then(|name| used.get(name.to_string_lossy().as_ref()));
                out.push((e.path(), md.len(), noted.map_or(written, |t| written.max(UNIX_EPOCH + std::time::Duration::from_secs(*t)))));
            }
        }
    }
    out
}

/// Size and file count of the media cache.
pub fn cache_usage(dir: &Path) -> (u64, usize) {
    let f = cache_files(dir);
    (f.iter().map(|x| x.1).sum(), f.len())
}

/// Remove files under `dir`, skipping anything inside `keep`; returns (files, bytes) removed.
fn remove_files(files: &[(PathBuf, u64, std::time::SystemTime)], keep: &[PathBuf]) -> (usize, u64) {
    let mut n = (0usize, 0u64);
    for (p, len, _) in files {
        if keep.iter().any(|k| p.starts_with(k)) {
            continue;
        }
        if std::fs::remove_file(p).is_ok() {
            n.0 += 1;
            n.1 += len;
        }
    }
    n
}

/// Deepest folder level `prune_empty_dirs` descends to.
const MAX_PRUNE_DEPTH: usize = 64;

/// Remove empty folders under `dir`, except `keep` and its parents. A symlink or junction is never
/// followed: `DirEntry::file_type` doesn't traverse it, where `Path::is_dir` would (#2772).
fn prune_empty_dirs(dir: &Path, keep: &[PathBuf]) {
    prune_empty_dirs_at(dir, keep, 0);
}

fn prune_empty_dirs_at(dir: &Path, keep: &[PathBuf], depth: usize) {
    if depth >= MAX_PRUNE_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let p = e.path();
        prune_empty_dirs_at(&p, keep, depth + 1);
        if !keep.iter().any(|k| k.starts_with(&p)) {
            let _ = std::fs::remove_dir(&p);
        }
    }
}

/// Whether `dir` may be cleaned: a real folder, not a symlink or junction to one. The cache
/// folder's name inside a custom location is known, so someone who can write to that location
/// could put a link there to a folder of the user's, and cleaning would delete what's in it.
fn cleanable(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_dir())
}

/// Media Cache Management: apply the automatic deletion policy to `dir` at `now`, never touching
/// `keep` (the open project's files). Returns (files, bytes) removed; nothing when `dir` is a link.
pub fn enforce_policy(dir: &Path, prefs: &MediaCachePrefs, keep: &[PathBuf], now: std::time::SystemTime) -> (usize, u64) {
    make_room(dir, prefs, keep, now, 0)
}

/// [`enforce_policy`] that also leaves room for `coming` bytes within the limit.
fn make_room(dir: &Path, prefs: &MediaCachePrefs, keep: &[PathBuf], now: std::time::SystemTime, coming: u64) -> (usize, u64) {
    if !cleanable(dir) {
        return (0, 0);
    }
    let mut files = cache_files(dir);
    let removed = match prefs.management.as_str() {
        "olderThan" => {
            let max_age = std::time::Duration::from_secs(prefs.older_than_days as u64 * 86_400);
            let old: Vec<_> = files.into_iter().filter(|f| now.duration_since(f.2).is_ok_and(|a| a > max_age)).collect();
            remove_files(&old, keep)
        }
        "exceedsSize" => {
            let limit = (prefs.max_size_gb as u64 * 1_000_000_000).saturating_sub(coming);
            let mut total: u64 = files.iter().map(|f| f.1).sum();
            files.sort_by_key(|f| f.2);
            let mut doomed = Vec::new();
            for f in files {
                if total <= limit {
                    break;
                }
                if keep.iter().any(|k| f.0.starts_with(k)) {
                    continue;
                }
                total -= f.1;
                doomed.push(f);
            }
            remove_files(&doomed, keep)
        }
        _ => (0, 0),
    };
    prune_empty_dirs(dir, keep);
    removed
}

/// Delete everything in the media cache except `keep` ("Delete…" ▸ unused files); nothing when
/// `dir` is a link.
pub fn clean(dir: &Path, keep: &[PathBuf]) -> (usize, u64) {
    if !cleanable(dir) {
        return (0, 0);
    }
    let files = cache_files(dir);
    let r = remove_files(&files, keep);
    prune_empty_dirs(dir, keep);
    r
}

/// Below this much free space the user is told that the disk is nearly full.
pub const LOW_SPACE: u64 = 5_000_000_000;
/// What a job that writes a file leaves free for everything else.
const SPARE_SPACE: u64 = 1_000_000_000;
/// How often the size of the cache and the free space are looked at.
const WATCH_EVERY: Duration = Duration::from_secs(30);

/// Looks after the cache's limit and the free space of the disk, on a thread of its own.
#[derive(Default)]
pub struct CacheWatch {
    looked: Option<Instant>,
    busy: Arc<AtomicBool>,
    /// The least free space of the last look, until [`Session::watch_cache`] takes it.
    free: Arc<Mutex<Option<u64>>>,
    told: bool,
    /// The light copies being made, by job.
    making: Vec<(u64, Vec<PathBuf>)>,
}

/// What to tell when a disk has `free` bytes left, once until there is clearly more again.
pub(crate) fn low_space(told: &mut bool, free: u64) -> Option<String> {
    if free >= LOW_SPACE {
        *told &= free < LOW_SPACE + SPARE_SPACE;
        return None;
    }
    (!std::mem::replace(told, true)).then(|| {
        let free = format_bytes(free);
        format!("Your disk is nearly full: {free} free. An export or a light copy may fail. Clear the cache in Settings > Media Cache, or free some space.")
    })
}

impl Session {
    /// The media cache folder (None without a data directory, e.g. tests and the web).
    pub fn media_cache_dir(&self) -> Option<PathBuf> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        media_cache_dir(&self.prefs.media_cache, self.prefs_path.as_deref().and_then(Path::parent))
    }

    /// The cache files the open project uses, which are never removed: its render previews, its light
    /// copies and those being made.
    pub(crate) fn cache_in_use(&self) -> Vec<PathBuf> {
        let copies = self.project.items.values().filter_map(|i| match &i.as_media()?.proxy {
            Some(MediaRef::File { path }) => Some(PathBuf::from(path)),
            _ => None,
        });
        self.previews.dir().into_iter().chain(copies).chain(self.cache_watch.making.iter().flat_map(|(_, files)| files.iter().cloned())).collect()
    }

    /// Point unsaved projects' render previews into the media cache and apply the automatic
    /// deletion policy (on startup and when the Media Cache settings change).
    pub fn apply_media_cache(&mut self) {
        let Some(dir) = self.media_cache_dir() else { return };
        let root = previews_root(&dir);
        if self.previews.temp_root() != Some(root.clone()) {
            self.previews.set_temp_root(Some(root));
            if self.path.is_some() {
                self.previews_follow_path();
            } else if self.previews.count() == 0 {
                self.previews.reset_temp();
            }
        }
        enforce_policy(&dir, &self.prefs.media_cache, &self.cache_in_use(), SystemTime::now());
    }

    /// Keep the cache within its limit and warn when the disk is nearly full, twice a minute.
    pub(crate) fn watch_cache(&mut self) {
        let free = self.cache_watch.free.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(why) = free.and_then(|free| low_space(&mut self.cache_watch.told, free)) {
            self.error_toast("disk", why);
        }
        if self.cache_watch.looked.is_some_and(|t| t.elapsed() < WATCH_EVERY) || self.cache_watch.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cache_watch.looked = Some(Instant::now());
        let Some(dir) = self.media_cache_dir() else {
            self.cache_watch.busy.store(false, Ordering::Release);
            return;
        };
        let running: Vec<u64> = self.media_jobs.iter().map(|j| j.job).collect();
        self.cache_watch.making.retain(|(job, _)| running.contains(job));
        let (used, prefs) = (self.cache_in_use(), self.prefs.media_cache.clone());
        let project = self.path.as_deref().and_then(|p| Path::new(p).parent()).map(Path::to_path_buf);
        let (busy, free) = (self.cache_watch.busy.clone(), self.cache_watch.free.clone());
        let look = move || {
            let now = SystemTime::now();
            if cleanable(&dir) {
                note_use(&dir, &used, now);
                enforce_policy(&dir, &prefs, &used, now);
            }
            let disks = dir.ancestors().find(|d| d.is_dir()).into_iter().chain(project.as_deref());
            *free.lock().unwrap_or_else(PoisonError::into_inner) = disks.filter_map(free_space).min();
            busy.store(false, Ordering::Release);
        };
        if std::thread::Builder::new().name("cutkala-cache".into()).spawn(look).is_err() {
            self.cache_watch.busy.store(false, Ordering::Release);
        }
    }

    /// Room for light copies of about `bytes` in `folder`: older cache files go when that folder is in
    /// the cache. Refused when the disk or the cache's limit has no room for them.
    pub(crate) fn room_for_copies(&mut self, folder: &Path, bytes: u64) -> Result<()> {
        let size = format_bytes(bytes);
        if let Some(cache) = self.media_cache_dir().filter(|c| folder.starts_with(c)) {
            let (used, prefs) = (self.cache_in_use(), &self.prefs.media_cache);
            make_room(&cache, prefs, &used, SystemTime::now(), bytes);
            let limit = prefs.max_size_gb as u64 * 1_000_000_000;
            let kept = cache_usage(&cache).0;
            if prefs.management == "exceedsSize" && kept.saturating_add(bytes) > limit {
                let (left, limit) = (format_bytes(limit.saturating_sub(kept)), format_bytes(limit));
                return Err(EngineError::Other(format!(
                    "the light copies need about {size}, and the cache has {left} left of its {limit}: raise the limit in Settings > Media Cache, or choose fewer clips"
                )));
            }
        }
        let free = folder.ancestors().find(|d| d.is_dir()).and_then(free_space);
        match free {
            Some(free) if free < bytes.saturating_add(SPARE_SPACE) => {
                let free = format_bytes(free);
                Err(EngineError::Other(format!("not enough disk space: the light copies need about {size}, and {} has {free} free", folder.display())))
            }
            _ => Ok(()),
        }
    }

    /// The light copies `files` that `job` is making are in use until it ends.
    pub(crate) fn making_copies(&mut self, job: u64, files: Vec<PathBuf>) {
        self.cache_watch.making.push((job, files));
        // a finished job may have taken the cache past its limit
        self.cache_watch.looked = None;
    }

    /// `mediaCache.info`.
    pub(crate) fn cache_info(&self) -> serde_json::Value {
        let dir = self.media_cache_dir();
        let (bytes, files) = dir.as_deref().map(cache_usage).unwrap_or((0, 0));
        let used = self.cache_in_use();
        let in_use: u64 = dir.as_deref().map_or(0, |d| cache_files(d).iter().filter(|f| used.iter().any(|k| f.0.starts_with(k))).map(|f| f.1).sum());
        let free = dir.as_deref().and_then(|d| d.ancestors().find(|a| a.is_dir())).and_then(free_space);
        let prefs = &self.prefs.media_cache;
        let limit = (prefs.management == "exceedsSize").then_some(prefs.max_size_gb as u64 * 1_000_000_000);
        json!({
            "location": dir.map(|d| d.to_string_lossy().into_owned()), "bytes": bytes, "files": files, "inUseBytes": in_use,
            "limitBytes": limit, "freeBytes": free, "lowSpace": free.is_some_and(|f| f < LOW_SPACE), "policy": prefs.management,
        })
    }

    /// Note a project file as the most recent one (General ▸ At Startup ▸ Open Most Recent).
    pub fn note_recent_project(&mut self) {
        let Some(p) = self.path.clone() else { return };
        if self.prefs.general.recent_projects.first() == Some(&p) {
            return;
        }
        let mut next = self.prefs.clone();
        next.note_recent(&p);
        let _ = self.set_prefs(next);
    }
}
