//! What was found in files, part by part: finding it, keeping it beside the media cache, and handing it out.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use filmcraft_export::Progress;
use filmcraft_media::{SharedSource, cancel};
use filmcraft_project::{ItemId, Project};
use filmcraft_render::matte::{Maker, Mask, Matter};
use filmcraft_render::steady::{ANALYSED_WIDTH, Amount, Analyser, Motion, Plan, Step};
use filmcraft_time::{TICKS_PER_SECOND, Tick};

use crate::Services;
use crate::media_pool::{MediaPool, media_key};

/// What is looked for in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum What {
    /// How the camera moved.
    Motion,
    /// Who is in front, as found by the [`Maker`] of this id.
    Masks(&'static str),
}

impl What {
    fn part_length(self) -> i64 {
        TICKS_PER_SECOND * if self == What::Motion { 8 } else { 1 }
    }
    /// How many parts the job looks for before it lets others have a turn.
    fn at_once(self) -> usize {
        if self == What::Motion { usize::MAX } else { 20 }
    }
    /// How many parts are looked for at once by someone who needs only the first right away.
    fn ahead(self) -> u32 {
        if self == What::Motion { 1 } else { 6 }
    }
}

#[derive(Clone)]
pub(crate) enum Found {
    Motion(Arc<Motion>),
    Masks(Arc<Masks>),
}

/// The masks of a part, packed.
#[derive(Default)]
pub(crate) struct Masks {
    size: (usize, usize),
    /// The time each is shown from, and where it begins.
    at: Vec<(Tick, usize)>,
    packed: Vec<u8>,
}

const HEAD: &[u8] = b"CUTMASK1";

impl Masks {
    fn push(&mut self, time: Tick, mask: &Mask) {
        if self.at.is_empty() {
            self.size = (mask.w, mask.h);
        }
        if self.size == (mask.w, mask.h) {
            self.at.push((time, self.packed.len()));
            mask.pack(&mut self.packed);
        }
    }

    /// The mask of the picture shown at `t`.
    pub(crate) fn at(&self, t: Tick) -> Option<Mask> {
        // times that went through frames of the timeline may be a little early
        let i = self.at.partition_point(|a| a.0 <= t + Tick(TICKS_PER_SECOND / 1000));
        let (_, from) = self.at.get(i.saturating_sub(1))?;
        Mask::unpack(self.size.0, self.size.1, &mut self.packed.get(*from..)?)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = HEAD.to_vec();
        out.extend([self.size.0, self.size.1, self.at.len()].iter().flat_map(|v| (*v as u32).to_le_bytes()));
        out.extend(self.at.iter().flat_map(|(t, from)| t.0.to_le_bytes().into_iter().chain((*from as u32).to_le_bytes())));
        out.extend(&self.packed);
        out
    }

    fn read(bytes: &[u8]) -> Option<Masks> {
        let (numbers, rest) = bytes.strip_prefix(HEAD)?.split_first_chunk::<12>()?;
        let n = |i: usize| u32::from_le_bytes([numbers[i], numbers[i + 1], numbers[i + 2], numbers[i + 3]]) as usize;
        let (times, packed) = rest.split_at_checked(n(8).checked_mul(12)?)?;
        let at = times.as_chunks::<12>().0.iter().map(|b| {
            let [a, b2, c, d, e, f, g, h, i, j, k, l] = *b;
            (Tick(i64::from_le_bytes([a, b2, c, d, e, f, g, h])), u32::from_le_bytes([i, j, k, l]) as usize)
        });
        Some(Masks { size: (n(0), n(4)), at: at.collect(), packed: packed.to_vec() })
    }
}

impl Found {
    fn bytes(&self) -> Vec<u8> {
        match self {
            Found::Motion(m) => m.bytes(),
            Found::Masks(m) => m.bytes(),
        }
    }
    fn read(what: What, bytes: &[u8]) -> Option<Found> {
        match what {
            What::Motion => Motion::read(bytes).map(|m| Found::Motion(Arc::new(m))),
            What::Masks(_) => Masks::read(bytes).map(|m| Found::Masks(Arc::new(m))),
        }
    }
}

/// A media file of the project.
#[derive(Clone)]
pub(crate) struct File {
    pub(crate) item: ItemId,
    /// The same for the same content.
    pub(crate) key: u64,
    /// Names the content in the cache; None while it isn't known.
    name: Option<String>,
    length: Tick,
    pool: Arc<MediaPool>,
    project: Arc<Project>,
    services: Arc<dyn Services>,
}

impl File {
    pub(crate) fn of(pool: &Arc<MediaPool>, project: &Arc<Project>, item: ItemId, services: Arc<dyn Services>) -> Option<File> {
        let (item, m, _) = project.resolve_media(item)?;
        if m.offline {
            return None;
        }
        let name = m.identity.map(|i| format!("{:016x}-{:x}", i.fingerprint, i.size));
        let mut h = DefaultHasher::new();
        match &name {
            Some(n) => n.hash(&mut h),
            None => media_key(m).hash(&mut h),
        }
        Some(File { item, key: h.finish(), name, length: m.info.duration, pool: pool.clone(), project: project.clone(), services })
    }

    pub(crate) fn part(&self, what: What, t: Tick) -> u32 {
        let last = (self.length.0.max(1) - 1) / what.part_length();
        (t.0.max(0) / what.part_length()).min(last) as u32
    }

    /// The parts that hold the time from `from` to `to`.
    pub(crate) fn parts(&self, what: What, (from, to): (Tick, Tick)) -> Range<u32> {
        self.part(what, from)..self.part(what, to) + 1
    }

    fn open(&self) -> Result<SharedSource, String> {
        self.pool.full_res_source(&self.project, self.item, &*self.services).filter(|s| !s.is_offline_slate()).ok_or_else(|| "the media is offline".into())
    }

    fn cached(&self, dir: &Path, what: What, part: u32) -> Option<PathBuf> {
        let name = self.name.as_ref()?;
        Some(match what {
            What::Motion => dir.join("Steady").join(format!("{name}-{part}.move")),
            What::Masks(maker) => dir.join("Masks").join(format!("{name}-{maker}")).join(format!("{part}.mask")),
        })
    }
}

enum Part {
    /// Looked for right now.
    Busy,
    /// Not in the cache either.
    Absent,
    Cached,
    /// And whether it is in the cache too.
    There(Found, bool),
    /// It can't be found.
    Never,
}

/// More packed masks than this, in parts, are left to the disk.
const HELD: usize = 300;

type Key = (u64, What, u32);
type PlanKey = (u64, Amount, u64, (Tick, Tick));

/// What was found so far.
#[derive(Default)]
pub(crate) struct Store {
    dir: Mutex<Option<PathBuf>>,
    parts: Mutex<HashMap<Key, Part>>,
    changed: Condvar,
    known: AtomicU64,
    /// The latest last.
    plans: Mutex<Vec<(PlanKey, Arc<Plan>)>>,
    /// Held while masks are found.
    turn: Mutex<()>,
    /// How many wait for a part so that a picture can be written out: they go first.
    urgent: AtomicUsize,
    /// What made masks last, ready to go on.
    matter: Mutex<Option<(&'static str, Box<dyn Matter>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run `f` on threads kept for finding.
fn apart<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    static THREADS: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    let threads = THREADS.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(4, 8);
        rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("cutkala-find-{i}")).build().ok()
    });
    match threads {
        Some(t) => t.install(f),
        None => f(),
    }
}

/// Parts someone set out to find: those not found when it is dropped are there for others to find.
pub(super) struct Claim<'a> {
    store: &'a Store,
    file: &'a File,
    what: What,
    parts: Range<u32>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let mut parts = lock(&self.store.parts);
        for part in self.parts.clone() {
            let p = parts.entry((self.file.key, self.what, part)).or_insert(Part::Absent);
            if matches!(p, Part::Busy) {
                *p = Part::Absent;
            }
        }
        drop(parts);
        self.store.changed.notify_all();
    }
}

impl Store {
    pub(crate) fn set_dir(&self, dir: Option<PathBuf>) {
        *lock(&self.dir) = dir;
    }

    /// Grows whenever something is found.
    pub(crate) fn known(&self) -> u64 {
        self.known.load(Ordering::Relaxed)
    }

    fn path(&self, file: &File, what: What, part: u32) -> Option<PathBuf> {
        file.cached(lock(&self.dir).as_deref()?, what, part)
    }

    /// Whether all of `range` is known, without reading it.
    pub(crate) fn has(&self, file: &File, what: What, range: (Tick, Tick)) -> bool {
        file.parts(what, range).all(|part| self.is_known(file, what, part))
    }

    fn is_known(&self, file: &File, what: What, part: u32) -> bool {
        let key = (file.key, what, part);
        if let Some(p) = lock(&self.parts).get(&key) {
            return matches!(p, Part::Cached | Part::There(..));
        }
        let there = self.path(file, what, part).is_some_and(|p| p.is_file());
        lock(&self.parts).entry(key).or_insert(if there { Part::Cached } else { Part::Absent });
        there
    }

    /// A part that is known; None for one that isn't, or is still being read.
    pub(crate) fn get(&self, file: &File, what: What, part: u32) -> Option<Found> {
        if !self.is_known(file, what, part) {
            return None;
        }
        let key = (file.key, what, part);
        {
            let mut parts = lock(&self.parts);
            match parts.get_mut(&key)? {
                Part::There(f, _) => return Some(f.clone()),
                p @ Part::Cached => *p = Part::Busy,
                _ => return None,
            }
        }
        let read = self.path(file, what, part).and_then(|p| Found::read(what, &std::fs::read(p).ok()?));
        lock(&self.parts).insert(key, read.clone().map_or(Part::Absent, |f| Part::There(f, true)));
        self.changed.notify_all();
        read
    }

    /// A part, found first if it isn't known. None when that isn't possible, or the caller is cancelled.
    pub(crate) fn wait(&self, file: &File, what: What, part: u32, maker: Option<(Maker, Option<PathBuf>)>) -> Option<Found> {
        for _ in 0..3 {
            loop {
                if let Some(f) = self.get(file, what, part) {
                    return Some(f);
                }
                let parts = lock(&self.parts);
                match parts.get(&(file.key, what, part)) {
                    Some(Part::Busy) if !cancel::cancelled() => {
                        drop(self.changed.wait_timeout(parts, std::time::Duration::from_millis(50)));
                    }
                    Some(Part::Never) => return None,
                    _ => break,
                }
            }
            if cancel::cancelled() {
                return None;
            }
            let last = file.part(what, file.length);
            self.urgent.fetch_add(1, Ordering::Relaxed);
            let claim = self.claim(file, what, part..(part + what.ahead()).min(last + 1));
            let found = claim.as_ref().map_or(Ok(()), |claim| self.find(claim, maker.as_ref(), None));
            self.urgent.fetch_sub(1, Ordering::Relaxed);
            drop(claim);
            if let Err(e) = found
                && !cancel::cancelled()
            {
                log::warn!("{what:?}: {e}");
                lock(&self.parts).insert((file.key, what, part), Part::Never);
                return None;
            }
        }
        None
    }

    /// The first of `parts` and those after it that nobody knows or looks for.
    pub(super) fn claim<'a>(&'a self, file: &'a File, what: What, parts: Range<u32>) -> Option<Claim<'a>> {
        parts.clone().for_each(|p| {
            self.is_known(file, what, p);
        });
        let mut all = lock(&self.parts);
        let free = parts.clone().take_while(|p| matches!(all.get(&(file.key, what, *p)), Some(Part::Absent | Part::Never))).count() as u32;
        let parts = parts.start..parts.start + free;
        parts.clone().for_each(|p| {
            all.insert((file.key, what, p), Part::Busy);
        });
        drop(all);
        // (only made when there is something in it: dropping one takes the lock again)
        (free > 0).then(|| Claim { store: self, file, what, parts })
    }

    /// Find what isn't known of `range`, what is shown from `near` on first.
    pub(crate) fn look(
        &self,
        file: &File,
        what: What,
        range: (Tick, Tick),
        near: Option<Tick>,
        maker: Option<&(Maker, Option<PathBuf>)>,
        prog: &Progress,
    ) -> Result<(), String> {
        let all = file.parts(what, range);
        let first = near.map_or(all.start, |t| file.part(what, t)).clamp(all.start, all.end - 1);
        let missing: Vec<u32> = (first..all.end).chain(all.start..first).filter(|p| !self.is_known(file, what, *p)).collect();
        let rate = file.open()?.info().frame_rate().as_f64();
        let seconds = |p: u32| Tick(what.part_length().min(file.length.0 - i64::from(p) * what.part_length()).max(0)).seconds();
        let pictures = missing.iter().map(|p| seconds(*p)).sum::<f64>() * rate;
        prog.total.store(pictures.max(1.0) as u64, Ordering::Relaxed);
        let mut i = 0;
        while let Some(start) = missing.get(i).copied() {
            let run = missing[i..].iter().zip(start..).take_while(|(a, b)| **a == *b).count().min(what.at_once()) as u32;
            while self.urgent.load(Ordering::Relaxed) > 0 && !prog.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let Some(claim) = self.claim(file, what, start..start + run) else {
                i += 1;
                continue;
            };
            i += claim.parts.len();
            self.find(&claim, maker, Some(prog))?;
        }
        Ok(())
    }

    fn publish(&self, claim: &Claim, part: u32, found: Found) {
        let path = self.path(claim.file, claim.what, part);
        let written = path.is_some_and(|p| {
            let kept = p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&p, found.bytes()));
            kept.inspect_err(|e| log::warn!("{} is not kept: {e}", p.display())).is_ok()
        });
        let mut parts = lock(&self.parts);
        if parts.values().filter(|p| matches!(p, Part::There(Found::Masks(_), true))).count() >= HELD {
            parts.values_mut().filter(|p| matches!(p, Part::There(Found::Masks(_), true))).for_each(|p| *p = Part::Cached);
        }
        parts.insert((claim.file.key, claim.what, part), Part::There(found, written));
        drop(parts);
        self.known.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_all();
    }

    /// [`Self::find_here`] on threads of its own: those that render share a pool, and all of them may be waiting
    /// for what is found here.
    fn find(&self, claim: &Claim, maker: Option<&(Maker, Option<PathBuf>)>, prog: Option<&Progress>) -> Result<(), String> {
        let context = cancel::Context::current();
        std::thread::scope(|scope| {
            let found = scope.spawn(|| {
                // one after the other: there is one graphics chip to find people with
                let _turn = (claim.what != What::Motion).then(|| lock(&self.turn));
                apart(|| context.run(|| self.find_here(claim, maker, prog)))
            });
            found.join().unwrap_or_else(|_| Err("the footage could not be looked through".into()))
        })
    }

    fn find_here(&self, claim: &Claim, maker: Option<&(Maker, Option<PathBuf>)>, prog: Option<&Progress>) -> Result<(), String> {
        let stopped = || prog.is_some_and(|p| p.cancel.load(Ordering::Relaxed)) || cancel::cancelled();
        let step = || {
            if let Some(p) = prog {
                p.done.fetch_add(1, Ordering::Relaxed);
            }
            !stopped()
        };
        match (claim.what, maker) {
            (What::Motion, _) => self.find_motion(claim, &step)?,
            (What::Masks(_), Some(maker)) => self.find_masks(claim, maker, &step)?,
            _ => return Err("nothing here finds people".into()),
        }
        if stopped() { Err("stopped".into()) } else { Ok(()) }
    }

    fn find_motion(&self, claim: &Claim, step: &dyn Fn() -> bool) -> Result<(), String> {
        let src = claim.file.open()?;
        let length = What::Motion.part_length();
        let end = |part: u32| Tick(i64::from(part + 1) * length);
        let publish = |steps: &[Step], aspect: f64, part: u32| {
            let at = |t: Tick| steps.partition_point(|s| s.time < t);
            let steps = steps[at(end(part) - Tick(length))..at(end(part))].to_vec();
            self.publish(claim, part, Found::Motion(Arc::new(Motion { aspect, steps })));
        };
        let mut next = claim.parts.start;
        let (mut looker, mut aspect, mut whole) = (Analyser::default(), 1.0, true);
        // a few pictures before, to know how the first one was reached, and after, to know the last ones for sure
        let around = Tick(TICKS_PER_SECOND / 3);
        let from = Tick((i64::from(claim.parts.start) * length - around.0).max(0));
        filmcraft_media::walk(&*src, from, end(claim.parts.end - 1) + around, ANALYSED_WIDTH, &mut |time, frame, _| {
            aspect = f64::from(frame.height) / f64::from(frame.width.max(1));
            looker.push(time, &frame);
            while next < claim.parts.end && looker.steps().last().is_some_and(|s| s.time >= end(next)) {
                publish(looker.steps(), aspect, next);
                next += 1;
            }
            whole = step();
            whole
        })
        .map_err(|e| e.to_string())?;
        if whole {
            let steps = looker.finish().steps;
            (next..claim.parts.end).for_each(|part| publish(&steps, aspect, part));
        }
        Ok(())
    }

    fn find_masks(&self, claim: &Claim, (maker, model): &(Maker, Option<PathBuf>), step: &dyn Fn() -> bool) -> Result<(), String> {
        let src = claim.file.open()?;
        let last = lock(&self.matter).take().filter(|m| m.0 == maker.id).map(|m| m.1);
        let mut matter = match last {
            Some(m) => m,
            None => (maker.open)(model.as_deref())?,
        };
        matter.restart();
        let length = claim.what.part_length();
        let begin = |part: u32| Tick(i64::from(part) * length);
        let around = Tick(TICKS_PER_SECOND / 8);
        let (from, to) = (Tick((begin(claim.parts.start) - around).0.max(0)), begin(claim.parts.end) + around);
        let width = matter.width();
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let context = cancel::Context::current();
        let (mut calm, mut part, mut masks) = (Calm::default(), claim.parts.start, Masks::default());
        let mut take = |ready: Option<(Tick, Mask)>| {
            let Some((time, mask)) = ready else { return };
            while part < claim.parts.end && time >= begin(part + 1) {
                self.publish(claim, part, Found::Masks(Arc::new(std::mem::take(&mut masks))));
                part += 1;
            }
            if part < claim.parts.end && time >= begin(part) {
                masks.push(time, &mask);
            }
        };
        let done = std::thread::scope(|scope| {
            let walk = scope.spawn(move || {
                apart(|| {
                    context.run(|| {
                        filmcraft_media::walk(&*src, from, to, width, &mut |time, frame, turns| {
                            let frame = if turns == 0 { frame } else { frame.rotated(turns) };
                            tx.send((time, frame.width as usize, frame.height as usize, frame.to_rgba8())).is_ok()
                        })
                    })
                })
            });
            let run = || -> Result<bool, String> {
                for (time, w, h, rgba) in rx {
                    let mask = matter.mask(w, h, &rgba)?;
                    take(calm.next(time, mask, (w, h, &rgba)));
                    if !step() {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let whole = run()?;
            let walked = walk.join().map_err(|_| "a picture could not be read".to_string())?;
            if whole {
                walked.map_err(|e| e.to_string())?;
            }
            Ok::<bool, String>(whole)
        })?;
        if done {
            take(calm.last());
            // (a part of a second at the end holds what there is)
            take(Some((Tick(i64::MAX), Mask { w: 0, h: 0, alpha: Vec::new() })));
        }
        *lock(&self.matter) = Some((maker.id, matter));
        Ok(())
    }

    /// The path made of the parts `parts` gives, kept for the next time.
    pub(crate) fn plan(
        &self,
        file: &File,
        (amount, smoothness, shown): (Amount, f64, (Tick, Tick)),
        parts: impl FnOnce() -> Option<Vec<Found>>,
    ) -> Option<Arc<Plan>> {
        let key = (file.key, amount, smoothness.to_bits(), shown);
        if let Some((_, plan)) = lock(&self.plans).iter().find(|p| p.0 == key) {
            return Some(plan.clone());
        }
        let mut motion = Motion::default();
        for part in parts()? {
            let Found::Motion(m) = part else { return None };
            if !m.steps.is_empty() {
                motion.aspect = m.aspect;
            }
            motion.steps.extend(&m.steps);
        }
        let plan = Arc::new(Plan::new(&motion, shown, amount, smoothness));
        let mut plans = lock(&self.plans);
        if plans.len() >= 48 {
            plans.remove(0);
        }
        plans.push((key, plan.clone()));
        Some(plan)
    }
}

/// Takes the flicker out of masks: a place that is different in one picture only is put right by the pictures
/// before and after it, and one where the picture stands still changes slowly.
#[derive(Default)]
pub(super) struct Calm {
    waiting: VecDeque<(Tick, Mask, Vec<u8>)>,
    before: Option<(Mask, Vec<u8>)>,
}

/// How much a mask or a picture must change to mean it.
const CHANGE: u8 = 26;

impl Calm {
    /// The next mask, made from a picture; gives the one before it.
    pub(super) fn next(&mut self, time: Tick, mask: Mask, (w, h, rgba): (usize, usize, &[u8])) -> Option<(Tick, Mask)> {
        let light = (0..mask.w * mask.h).map(|i| {
            let (x, y) = ((i % mask.w) * w / mask.w, (i / mask.w) * h / mask.h);
            rgba.get((y * w + x) * 4..)
                .and_then(|p| p.first_chunk::<3>())
                .map_or(0, |[r, g, b]| ((u32::from(*r) + 2 * u32::from(*g) + u32::from(*b)) / 4) as u8)
        });
        let light = light.collect();
        self.waiting.push_back((time, mask, light));
        if self.waiting.len() < 2 { None } else { self.settle() }
    }

    pub(super) fn last(&mut self) -> Option<(Tick, Mask)> {
        self.settle()
    }

    fn settle(&mut self) -> Option<(Tick, Mask)> {
        let (time, mut mask, light) = self.waiting.pop_front()?;
        let next = self.waiting.front().filter(|n| n.1.alpha.len() == mask.alpha.len());
        if let Some((before, light_before)) = self.before.as_ref().filter(|b| b.0.alpha.len() == mask.alpha.len()) {
            for (i, m) in mask.alpha.iter_mut().enumerate() {
                let b = before.alpha[i];
                if let Some(n) = next.map(|n| n.1.alpha[i])
                    && b.abs_diff(n) < CHANGE
                    && m.abs_diff(b) > CHANGE
                    && m.abs_diff(n) > CHANGE
                {
                    *m = ((u16::from(b) + u16::from(n)) / 2) as u8;
                }
                let moved = light[i].abs_diff(light_before[i]).max(m.abs_diff(b) / 4);
                if moved < 8 {
                    let keep = 0.75 * (1.0 - f32::from(moved) / 8.0);
                    *m = (f32::from(*m) + (f32::from(b) - f32::from(*m)) * keep).round() as u8;
                }
            }
        }
        self.before = Some((mask.clone(), light));
        Some((time, mask))
    }
}
