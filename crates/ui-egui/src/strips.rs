//! The strips behind instant scrubbing: small copies of each clip's key pictures, made in the
//! background once the clip is in the project and kept in the media cache folder.
//!
//! While the exact frame of a jump decodes, the monitor shows the frame drawn from the strips of
//! the clips in it ([`crate::frames::FrameServer::request_strip`]). Making a strip gives way to
//! everything someone waits for.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

use filmcraft_engine::media_pool::PoolProvider;
use filmcraft_engine::{MediaPool, Services};
use filmcraft_media::strip::{Strip, StripSource};
use filmcraft_media::{MediaKind, MediaSource, SharedSource};
use filmcraft_project::{ItemId, ItemKind, MediaClip, MediaRef, Project};
use filmcraft_time::Tick;

/// Strip pictures are at least this far apart; a clip longer than [`MOST`] of them spreads them out.
const SPACING_S: f64 = 0.5;
const MOST: i64 = 900;
/// The strips kept on disk take at most this much; the least recently used go first.
const DISK_LIMIT: u64 = 1 << 30;

/// The strips of one opened file. A file opened again (changed on disk, relinked) gets new ones.
struct Entry {
    source: Weak<dyn MediaSource>,
    /// None while it is being made, and for a clip without key pictures.
    strip: Option<Arc<Strip>>,
}

struct Order {
    item: ItemId,
    path: String,
    project: Arc<Project>,
    pool: Arc<MediaPool>,
    services: Arc<dyn Services>,
}

#[derive(Default)]
struct State {
    entries: HashMap<ItemId, Entry>,
    queue: VecDeque<Order>,
    /// Asked for and not finished.
    wanted: HashSet<ItemId>,
    folder: Option<PathBuf>,
    /// The project snapshot looked through last.
    seen: Weak<Project>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Strips {
    shared: Arc<Shared>,
}

/// The file whose pictures `m` shows, for clips a strip helps with: decoding any frame of the
/// others (stills, generators) is quick.
fn movie_path(m: &MediaClip) -> Option<&str> {
    match &m.media {
        MediaRef::File { path } if !m.offline && m.info.kind == MediaKind::Movie && m.info.video.is_some() => Some(path),
        _ => None,
    }
}

impl Strips {
    /// `busy` says whether someone waits for a decoder; strips are made while nobody does.
    pub(crate) fn new(busy: impl Fn() -> bool + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let sh = shared.clone();
            std::thread::Builder::new().name("filmcraft-strips".into()).spawn(move || maker(&sh, &busy)).ok();
        }
        #[cfg(target_arch = "wasm32")]
        let _ = busy;
        Self { shared }
    }

    /// Have strips made for the project's clips that have none. Looks only when the project changed.
    pub(crate) fn want(&self, project: &Arc<Project>, pool: &Arc<MediaPool>, services: &Arc<dyn Services>, folder: impl FnOnce() -> Option<PathBuf>) {
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let mut st = self.shared.state();
        if std::ptr::eq(st.seen.as_ptr(), Arc::as_ptr(project)) {
            return;
        }
        st.seen = Arc::downgrade(project);
        st.folder = folder().map(|d| d.join("Strips"));
        for (id, item) in &project.items {
            let ItemKind::Media(m) = &item.kind else { continue };
            let Some(path) = movie_path(m) else { continue };
            let have = st.entries.get(id).is_some_and(|e| e.source.strong_count() > 0);
            if !have && st.wanted.insert(*id) {
                st.queue.push_back(Order { item: *id, path: path.to_owned(), project: project.clone(), pool: pool.clone(), services: services.clone() });
            }
        }
        drop(st);
        self.shared.cv.notify_one();
    }

    /// The strip of `item`'s file as `source` has it open.
    fn get(&self, item: ItemId, source: &SharedSource) -> Option<Arc<Strip>> {
        let mut st = self.shared.state();
        let entry = st.entries.get(&item)?;
        if entry.source.upgrade().is_some_and(|s| Arc::ptr_eq(&s, source)) {
            return entry.strip.clone();
        }
        st.entries.remove(&item);
        st.seen = Weak::new();
        None
    }

    /// (strips ready, being made or waiting, bytes they take).
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        let st = self.shared.state();
        let ready = st.entries.values().filter_map(|e| e.strip.as_ref());
        (ready.clone().count(), st.wanted.len(), ready.map(|s| s.bytes()).sum())
    }

    #[cfg(test)]
    pub(crate) fn put(&self, item: ItemId, source: &SharedSource, strip: Strip) {
        self.shared.state().entries.insert(item, Entry { source: Arc::downgrade(source), strip: Some(Arc::new(strip)) });
    }
}

impl Drop for Strips {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // under the lock, so the maker is not between its check and its wait
        drop(self.shared.state());
        self.shared.cv.notify_all();
    }
}

/// A project's sources with every movie's pictures taken from its strip.
pub(crate) struct StripProvider<'a> {
    pub(crate) inner: PoolProvider,
    pub(crate) strips: &'a Strips,
    /// Set when a movie in the frame has no strip: the frame would lack it.
    pub(crate) missing: AtomicBool,
}

impl filmcraft_render::SourceProvider for StripProvider<'_> {
    fn source(&self, item: ItemId) -> Option<SharedSource> {
        let inner = self.inner.source(item)?;
        let Some((owner, m, _)) = self.inner.project.resolve_media(item) else { return Some(inner) };
        if movie_path(m).is_none() {
            return Some(inner);
        }
        let own = self.inner.pool.full_res_source(&self.inner.project, owner, &*self.inner.services)?;
        match self.strips.get(owner, &own) {
            Some(strip) => Some(Arc::new(StripSource { inner, strip })),
            None => {
                self.missing.store(true, Ordering::Relaxed);
                None
            }
        }
    }
    fn steady(&self, item: &filmcraft_project::TrackItem, exact: bool) -> Option<Arc<filmcraft_render::steady::Plan>> {
        self.inner.steady(item, exact)
    }
    fn mask(&self, item: &filmcraft_project::TrackItem, time: filmcraft_time::Tick, exact: bool) -> Option<Arc<filmcraft_render::matte::Mask>> {
        self.inner.mask(item, time, exact)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn maker(sh: &Shared, busy: &dyn Fn() -> bool) {
    loop {
        let (order, folder) = {
            let mut st = sh.state();
            loop {
                if sh.stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(order) = st.queue.pop_front() {
                    break (order, st.folder.clone());
                }
                st = sh.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let item = order.item;
        // a decoder that panics on a damaged file must not end the strips of the others
        let entry = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wait_while(sh, busy);
            let source = order.pool.full_res_source(&order.project, item, &*order.services)?;
            let strip = strip_of(&source, &order.path, folder.as_deref(), sh, busy);
            Some(Entry { source: Arc::downgrade(&source), strip: strip.map(Arc::new) })
        }));
        // the project snapshot goes before the lock: dropping the last one can take a while
        drop(order);
        let mut st = sh.state();
        st.wanted.remove(&item);
        if let Ok(Some(entry)) = entry {
            st.entries.insert(item, entry);
        }
    }
}

/// Wait until nobody needs a decoder. False when the app is closing.
#[cfg(not(target_arch = "wasm32"))]
fn wait_while(sh: &Shared, busy: &dyn Fn() -> bool) -> bool {
    while !sh.stop.load(Ordering::Relaxed) {
        if !busy() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// The strip of the file at `path`: from the media cache, or made from `source` and kept there.
#[cfg(not(target_arch = "wasm32"))]
fn strip_of(source: &SharedSource, path: &str, folder: Option<&Path>, sh: &Shared, busy: &dyn Fn() -> bool) -> Option<Strip> {
    let kept = folder.zip(file_stamp(path)).map(|(dir, stamp)| dir.join(format!("{stamp:016x}.strip")));
    if let Some(strip) = kept.as_deref().and_then(|f| std::fs::read(f).ok()).and_then(|b| Strip::from_bytes(&b)) {
        if let Some(file) = kept.as_deref().and_then(|f| std::fs::File::options().append(true).open(f).ok()) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return (!strip.is_empty()).then_some(strip);
    }
    let spacing = Tick::from_seconds_f64(SPACING_S).max(Tick(source.info().duration.0 / MOST));
    let mut strip = Strip::default();
    let walked = filmcraft_media::cancel::with_background(true, || {
        source.key_pictures(spacing, &mut |time, frame, turns| {
            strip.push(time, frame, turns);
            wait_while(sh, busy)
        })
    });
    if sh.stop.load(Ordering::Relaxed) {
        return None;
    }
    if let Err(e) = walked {
        log::warn!("the scrubbing strip of {path} is incomplete: {e}");
    } else if let Some(file) = &kept {
        keep(file, &strip.to_bytes());
    }
    (!strip.is_empty()).then_some(strip)
}

/// A name for the file at `path` as it is now.
#[cfg(not(target_arch = "wasm32"))]
fn file_stamp(path: &str) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let md = std::fs::metadata(path).ok()?;
    let mut h = DefaultHasher::new();
    (path, md.len(), md.modified().ok()).hash(&mut h);
    Some(h.finish())
}

/// Write a strip into the cache folder and hold the folder to [`DISK_LIMIT`].
#[cfg(not(target_arch = "wasm32"))]
fn keep(file: &Path, bytes: &[u8]) {
    let Some(dir) = file.parent() else { return };
    let part = file.with_extension("part");
    let written = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&part, bytes)).and_then(|()| std::fs::rename(&part, file));
    if let Err(e) = written {
        log::warn!("could not keep a scrubbing strip: {e}");
        let _ = std::fs::remove_file(&part);
        return;
    }
    trim(dir, DISK_LIMIT);
}

#[cfg(not(target_arch = "wasm32"))]
fn trim(dir: &Path, limit: u64) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = read
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "strip"))
        .filter_map(|e| e.metadata().ok().map(|m| (m.modified().ok(), m.len(), e.path())))
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_strips_make_room_on_disk() {
        let dir = std::env::temp_dir().join(format!("cutkala-strips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let start = std::time::SystemTime::now() - Duration::from_secs(1000);
        for i in 0..4u64 {
            let path = dir.join(format!("{i}.strip"));
            std::fs::write(&path, vec![0u8; 100]).unwrap();
            std::fs::File::options().append(true).open(&path).unwrap().set_modified(start + Duration::from_secs(i)).unwrap();
        }
        trim(&dir, 250);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, ["2.strip", "3.strip"]);
    }
}
