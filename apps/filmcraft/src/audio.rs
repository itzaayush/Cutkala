//! cpal audio output: the playback master clock. Settings ▸ Audio Hardware picks the host
//! ("Device Class"), the output device, the I/O buffer size and the sample rate.
//!
//! Playback's stream lives on a thread of its own ([`run_playback`]), which opens the device when the
//! app starts and keeps it, paused, between plays: opening it at every press of Play froze the window
//! for up to a second. The stream follows the system's default device by itself.
//!
//! A stream the device drops while playing (an ALSA xrun the backend does not recover from, which
//! cpal reports as `poll() returned POLLERR`; an unplugged device) is restarted by that thread,
//! keeping the played-frame clock and the play-ahead mixer, so sound resumes where it stopped
//! instead of playback going silent (#840).
//!
//! The scrub grain plays on [`CpalScrubOut`], a second output owned by its own thread, because
//! opening a WASAPI stream can take 0.5-1 s and a playhead drag cannot wait for it (#2633).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use std::sync::{Arc, Mutex, PoisonError, TryLockError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use filmcraft_engine::settings::AudioHardwarePrefs;
use filmcraft_ui_egui::scrub::ScrubOut;
use filmcraft_ui_egui::{AudioDevices, AudioOut};

/// The playback mixer callback handed to [`AudioOut::start`].
type Fill = Box<dyn FnMut(&mut [f32], usize) + Send>;

pub struct CpalOut {
    tx: Sender<PlayCmd>,
    shared: Arc<PlaybackShared>,
    /// The clock of the playback started last, and whether it failed; None when stopped.
    voice: Option<(Arc<AtomicU64>, Arc<AtomicBool>)>,
    hw: AudioHardwarePrefs,
    /// Sequence sample rate for "Attempt to force hardware to document sample rate".
    document_rate: Option<u32>,
    simulated_note: Mutex<Option<String>>,
}

/// What the UI thread and the playback thread share.
struct PlaybackShared {
    /// What the open stream plays. None: silence.
    voice: Mutex<Option<Voice>>,
    /// (sample rate, channels) of the device: what a mixer has to be made for.
    format: Mutex<(u32, u16)>,
    /// A play was asked for and the device is not running yet.
    opening: AtomicBool,
    /// Status-bar note: the host's default device could not be opened and a fallback device is
    /// in use, or no output device was found (playing without sound).
    note: Mutex<Option<Note>>,
    /// The fallback picked when the default device could not be opened, as (host, device) names,
    /// so later lookups (`devices`, `configure`, a play) reuse it instead of probing every PCM.
    fallback: Mutex<Option<(String, String)>>,
}

/// A running playback's mixer and clock.
struct Voice {
    fill: Fill,
    /// Frames of it the device has taken.
    played: Arc<AtomicU64>,
    /// It cannot be heard any more: playback goes on without sound.
    failed: Arc<AtomicBool>,
}

/// A hardware note for the status bar, translated when it is shown.
#[derive(Clone, Debug, PartialEq)]
enum Note {
    /// The default output device cannot be opened; this named device is used instead.
    Fallback(String),
    /// No output device at all: playback runs without sound.
    NoDevice,
}

impl Note {
    /// Localized status text for a fallback device (name interpolated through `fmt`) or for no output device.
    fn text(&self) -> String {
        use filmcraft_ui_egui::i18n::{fmt, t};
        match self {
            Note::Fallback(device) => fmt(t("Audio hardware: the default output device cannot be opened; using '{device}'"), &[("device", device)]),
            Note::NoDevice => t("No audio output device found: playing without sound (check Settings > Audio Hardware)").to_string(),
        }
    }
}

/// Whether the settings name a sample rate the device does not already run at, so its supported
/// configurations have to be listed. `0` is the settings' "device default".
fn needs_rate_search(default_rate: u32, want: u32) -> bool {
    want != 0 && want != default_rate
}

/// The stream configuration the settings ask for, falling back to the device default.
///
/// Listing a device's configurations means probing every format and rate in the driver:
/// 150-215 ms on WASAPI (measured), while opening the stream itself costs ~20 ms warm (0.5-1 s
/// from a cold audio engine). So the list is only asked for when the settings name a rate the
/// device does not already run at (#2633).
fn stream_config(hw: &AudioHardwarePrefs, document_rate: Option<u32>, dev: &cpal::Device) -> Result<cpal::SupportedStreamConfig, String> {
    let default = dev.default_output_config().map_err(|e| e.to_string())?;
    let want = if hw.force_document_rate { document_rate.unwrap_or(hw.sample_rate) } else { hw.sample_rate };
    if !needs_rate_search(default.sample_rate(), want) {
        return Ok(default);
    }
    let exact = dev.supported_output_configs().ok().and_then(|it| {
        it.filter(|c| c.channels() > 0 && (c.min_sample_rate()..=c.max_sample_rate()).contains(&want))
            .max_by_key(|c| (c.channels() == default.channels(), c.sample_format() == cpal::SampleFormat::F32, c.sample_format() == default.sample_format()))
            .and_then(|c| c.try_with_sample_rate(want))
    });
    Ok(exact.unwrap_or(default))
}

/// Build the output stream for `config`'s sample format, rendering `fill` into it.
fn stream_for(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    fill: Arc<Mutex<Fill>>,
    played: Arc<AtomicU64>,
    health: Arc<Health>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let error_health = health.clone();
            dev.build_output_stream(
                *config,
                move |buf: &mut [f32], _| render(&fill, buf, channels, &played, &health),
                move |e| stream_error(&error_health, e),
                None,
            )
        }
        cpal::SampleFormat::I8 => converted_stream::<i8>(dev, config, fill, played, health),
        cpal::SampleFormat::I16 => converted_stream::<i16>(dev, config, fill, played, health),
        cpal::SampleFormat::I24 => converted_stream::<cpal::I24>(dev, config, fill, played, health),
        cpal::SampleFormat::I32 => converted_stream::<i32>(dev, config, fill, played, health),
        cpal::SampleFormat::I64 => converted_stream::<i64>(dev, config, fill, played, health),
        cpal::SampleFormat::U8 => converted_stream::<u8>(dev, config, fill, played, health),
        cpal::SampleFormat::U16 => converted_stream::<u16>(dev, config, fill, played, health),
        cpal::SampleFormat::U32 => converted_stream::<u32>(dev, config, fill, played, health),
        cpal::SampleFormat::U64 => converted_stream::<u64>(dev, config, fill, played, health),
        cpal::SampleFormat::F64 => converted_stream::<f64>(dev, config, fill, played, health),
        other => return Err(format!("unsupported sample format {other:?}")),
    };
    stream.map_err(|e| e.to_string())
}

fn converted_stream<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    fill: Arc<Mutex<Fill>>,
    played: Arc<AtomicU64>,
    health: Arc<Health>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let error_health = health.clone();
    let mut scratch = Vec::new();
    dev.build_output_stream(
        *config,
        move |buf: &mut [T], _| {
            // Reuse the conversion buffer. A pathological driver buffer must not panic the audio thread.
            if buf.len() > 1_048_576 || scratch.try_reserve(buf.len().saturating_sub(scratch.len())).is_err() {
                buf.fill(T::EQUILIBRIUM);
                if !health.failed.swap(true, Ordering::SeqCst) {
                    eprintln!("filmcraft: unable to allocate the audio conversion buffer");
                }
                return;
            }
            scratch.resize(buf.len(), 0.0);
            render(&fill, &mut scratch, channels, &played, &health);
            convert_samples(&scratch, buf);
        },
        move |e| stream_error(&error_health, e),
        None,
    )
}

/// The host named in the settings (empty or unknown = the default host).
fn host(name: &str) -> cpal::Host {
    if !name.is_empty()
        && let Some(id) = cpal::available_hosts().into_iter().find(|h| h.name() == name)
        && let Ok(h) = cpal::host_from_id(id)
    {
        return h;
    }
    cpal::default_host()
}

/// The output device the settings ask for, with a status-bar note when a fallback is in use.
struct DeviceChoice {
    device: cpal::Device,
    /// The host's default device could not be opened: this device is the fallback.
    fallback: Option<Note>,
}

/// An enumerated device with the label Settings shows and stores for it.
pub(crate) struct Listed {
    /// Unique within its list, so each entry can be told apart and chosen.
    pub(crate) label: String,
    name: String,
    /// The backend's identifier (the ALSA PCM id, e.g. `pulse` or `hw:CARD=PCH,DEV=0`), if any.
    driver: Option<String>,
    pub(crate) device: cpal::Device,
}

impl Listed {
    /// The identifier [`fallback_rank`] ranks: the backend id, else the name.
    fn id(&self) -> &str {
        self.driver.as_deref().unwrap_or(&self.name)
    }
}

/// Unique labels for devices given as (name, backend id). A name several devices share (ALSA lists
/// a card's `hw:` and `plughw:` PCMs under one description) gets its backend id appended; labels
/// that are still equal are numbered.
fn unique_labels(entries: &[(String, Option<String>)]) -> Vec<String> {
    let labels: Vec<String> = entries
        .iter()
        .map(|(name, driver)| match driver {
            Some(driver) if entries.iter().filter(|(n, _)| n == name).count() > 1 => format!("{name} ({driver})"),
            _ => name.clone(),
        })
        .collect();
    let mut used = std::collections::HashSet::new();
    let reserved: std::collections::HashSet<_> = labels.iter().map(String::as_str).chain(entries.iter().map(|(name, _)| name.as_str())).collect();
    labels
        .iter()
        .map(|label| {
            if used.insert(label.clone()) {
                return label.clone();
            }
            let mut number = 2;
            loop {
                let candidate = format!("{label} #{number}");
                if !reserved.contains(candidate.as_str()) && used.insert(candidate.clone()) {
                    return candidate;
                }
                number += 1;
            }
        })
        .collect()
}

/// The devices of one enumeration with their unique labels.
pub(crate) fn list_devices(devs: impl Iterator<Item = cpal::Device>) -> Vec<Listed> {
    let described: Vec<(String, Option<String>, cpal::Device)> = devs
        .filter_map(|d| {
            let desc = d.description().ok()?;
            Some((desc.name().to_owned(), desc.driver().map(str::to_owned), d))
        })
        .collect();
    let keys: Vec<(String, Option<String>)> = described.iter().map(|(n, dr, _)| (n.clone(), dr.clone())).collect();
    unique_labels(&keys).into_iter().zip(described).map(|(label, (name, driver, device))| Listed { label, name, driver, device }).collect()
}

/// Where in `entries` (label, name, backend id) the saved choice `saved` is: the label Settings
/// stores, else a backend id (what CPAL 0.16 stored on ALSA: `default`, `pulse`, ...), else a name,
/// else a card name (the part of a "Card, Device" name before the comma).
fn position_of(entries: &[(&str, &str, Option<&str>)], saved: &str) -> Option<usize> {
    entries
        .iter()
        .position(|(label, ..)| *label == saved)
        .or_else(|| entries.iter().position(|(.., driver)| *driver == Some(saved)))
        // A "name (id)" label from [`unique_labels`] whose name is no longer shared. The name has to
        // match too: Windows names are "Endpoint (Adapter)" with the adapter as the id.
        .or_else(|| entries.iter().position(|(_, name, driver)| driver.is_some_and(|id| saved == format!("{name} ({id})"))))
        .or_else(|| entries.iter().position(|(_, name, _)| *name == saved))
        // CPAL 0.16 stored a card by its card name alone; CPAL 0.18 names its devices "Card, Device".
        .or_else(|| entries.iter().position(|(_, name, _)| name.split_once(", ").is_some_and(|(card, _)| card == saved)))
}

/// The listed device a saved Settings choice stands for.
pub(crate) fn device_index(devs: &[Listed], saved: &str) -> Option<usize> {
    let entries: Vec<(&str, &str, Option<&str>)> = devs.iter().map(|l| (l.label.as_str(), l.name.as_str(), l.driver.as_deref())).collect();
    position_of(&entries, saved)
}

pub(crate) fn pick_device(mut devs: Vec<Listed>, saved: &str) -> Option<Listed> {
    let index = device_index(&devs, saved)?;
    Some(devs.swap_remove(index))
}

/// Fallback order when the default device cannot be opened, keyed on the backend id (the ALSA PCM
/// id, or the device name where a backend has none): the sound-server bridges first
/// (`pipewire`, `pulse`: they share the card with every other app), then other named PCMs, and
/// raw `hw:`/`plughw:` devices last (opening one takes the card exclusively and silences the
/// rest of the desktop).
fn fallback_rank(name: &str) -> u8 {
    let n = name.to_ascii_lowercase();
    if n == "pipewire" || n.starts_with("pipewire:") {
        0
    } else if n == "pulse" || n.starts_with("pulse:") {
        1
    } else if n.starts_with("hw:") || n.starts_with("plughw:") {
        3
    } else {
        2
    }
}

/// The output device named in the settings (empty or missing = the host's default). When the
/// default cannot be opened — a broken ALSA `default` (missing `99-pipewire-default.conf`,
/// #23/#106) — a fallback that can, so the app is not silently mute. The fallback list is probed
/// only after the default fails, in [`fallback_rank`] order, and the pick is cached in `cache`.
fn output_device(h: &cpal::Host, name: &str, cache: &Mutex<Option<(String, String)>>) -> Option<DeviceChoice> {
    if !name.is_empty()
        && let Ok(devs) = h.output_devices()
        && let Some(l) = pick_device(list_devices(devs), name)
    {
        return Some(DeviceChoice { device: l.device, fallback: None });
    }
    if !name.is_empty() {
        log::warn!("the saved audio output device '{name}' was not found; using the default device");
    }
    if let Some(d) = h.default_output_device()
        && d.default_output_config().is_ok()
    {
        return Some(DeviceChoice { device: d, fallback: None });
    }
    let host_name = h.id().name().to_string();
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let mut devs = list_devices(h.output_devices().ok()?);
    // ALSA's `null` PCM opens fine and discards everything: never a fallback.
    devs.retain(|l| !l.id().eq_ignore_ascii_case("null"));
    if let Some((cached_host, cached)) = cache.as_ref()
        && *cached_host == host_name
        && let Some(i) = devs.iter().position(|l| l.label == *cached)
    {
        let l = devs.swap_remove(i);
        return Some(DeviceChoice { device: l.device, fallback: Some(Note::Fallback(l.label)) });
    }
    devs.sort_by_key(|l| fallback_rank(l.id()));
    let Listed { label: found, device: d, .. } = devs.into_iter().find(|l| l.device.default_output_config().is_ok())?;
    log::warn!("the default audio output device cannot be opened; falling back to '{found}'");
    *cache = Some((host_name, found.clone()));
    Some(DeviceChoice { device: d, fallback: Some(Note::Fallback(found)) })
}

impl CpalOut {
    pub fn new() -> Self {
        let host = cpal::default_host();
        let fallback = Mutex::new(None);
        let choice = output_device(&host, "", &fallback);
        let cfg = choice.as_ref().and_then(|c| c.device.default_output_config().ok());
        let note = match choice {
            Some(c) => c.fallback,
            None => {
                log::warn!("no audio output device found");
                Some(Note::NoDevice)
            }
        };
        Self::spawn(cfg.as_ref().map_or((48_000, 2), |c| (c.sample_rate(), c.channels())), note, fallback, open_playback)
    }

    /// The output with `open` opening its stream on the playback thread. The tests pass one that
    /// never touches a device.
    fn spawn<S: Device>(format: (u32, u16), note: Option<Note>, fallback: Mutex<Option<(String, String)>>, open: impl Open<S>) -> Self {
        let shared = Arc::new(PlaybackShared {
            voice: Mutex::new(None),
            format: Mutex::new(format),
            opening: AtomicBool::new(false),
            note: Mutex::new(note),
            fallback,
        });
        let (tx, rx) = channel();
        let on_thread = shared.clone();
        if let Err(e) = std::thread::Builder::new().name("filmcraft-audio".into()).spawn(move || run_playback(&rx, &on_thread, open)) {
            log::warn!("the audio thread could not start: {e}");
        }
        Self { tx, shared, voice: None, hw: AudioHardwarePrefs::default(), document_rate: None, simulated_note: Mutex::new(None) }
    }

    /// The stream configuration the settings ask for (see [`stream_config`]).
    fn config(&self, dev: &cpal::Device) -> Result<cpal::SupportedStreamConfig, String> {
        stream_config(&self.hw, self.document_rate, dev)
    }

    fn format(&self) -> (u32, u16) {
        *self.shared.format.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

enum PlayCmd {
    /// Play [`PlaybackShared::voice`], whose mixer was made for this (sample rate, channels).
    Play((u32, u16)),
    Stop,
    /// New settings: open the device they name, ready for the next play.
    Configure(AudioHardwarePrefs, Option<u32>),
}

/// An output stream, as the playback thread uses it.
trait Device {
    fn run(&self) -> Result<(), String>;
    fn hold(&self) -> Result<(), String>;
}

impl Device for cpal::Stream {
    fn run(&self) -> Result<(), String> {
        self.play().map_err(|e| e.to_string())
    }
    fn hold(&self) -> Result<(), String> {
        self.pause().map_err(|e| e.to_string())
    }
}

/// An open stream that plays [`PlaybackShared::voice`].
struct Opened<S> {
    stream: S,
    health: Arc<Health>,
    format: (u32, u16),
}

/// Opens the device the settings name.
trait Open<S>: FnMut(&AudioHardwarePrefs, Option<u32>, &Arc<PlaybackShared>) -> Result<Opened<S>, String> + Send + 'static {}
impl<S, F: FnMut(&AudioHardwarePrefs, Option<u32>, &Arc<PlaybackShared>) -> Result<Opened<S>, String> + Send + 'static> Open<S> for F {}

fn open_playback(hw: &AudioHardwarePrefs, document_rate: Option<u32>, shared: &Arc<PlaybackShared>) -> Result<Opened<cpal::Stream>, String> {
    let host = host(&hw.device_class);
    let DeviceChoice { device: dev, fallback } = output_device(&host, &hw.default_output, &shared.fallback).ok_or("no output device")?;
    *shared.note.lock().unwrap_or_else(PoisonError::into_inner) = fallback;
    let cfg = stream_config(hw, document_rate, &dev)?;
    let format = (cfg.sample_rate(), cfg.channels());
    if format.0 == 0 || format.1 == 0 {
        return Err("the output device returned an invalid channel count or sample rate".into());
    }
    let mut config: cpal::StreamConfig = cfg.into();
    if let cpal::SupportedBufferSize::Range { min, max } = cfg.buffer_size()
        && (*min..=*max).contains(&hw.buffer_size)
    {
        config.buffer_size = cpal::BufferSize::Fixed(hw.buffer_size);
    }
    let health = Arc::new(Health::default());
    let playing = shared.clone();
    let fill: Fill = Box::new(move |buf, channels| play_voice(&playing.voice, buf, channels));
    let stream = stream_for(&dev, &config, cfg.sample_format(), Arc::new(Mutex::new(fill)), Arc::new(AtomicU64::new(0)), health.clone())?;
    Ok(Opened { stream, health, format })
}

/// One device callback of the playback stream: run the current mixer into `buf` and advance its
/// clock, or play silence. A panicking mixer plays silence from then on.
fn play_voice(voice: &Mutex<Option<Voice>>, buf: &mut [f32], channels: usize) {
    let mut voice = match voice.try_lock() {
        Ok(voice) => voice,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        // being swapped for the next playback's
        Err(TryLockError::WouldBlock) => return buf.fill(0.0),
    };
    let Some(Voice { fill, played, failed }) = voice.as_mut() else { return buf.fill(0.0) };
    if failed.load(Ordering::SeqCst) || catch_unwind(AssertUnwindSafe(|| fill(buf, channels))).is_err() {
        buf.fill(0.0);
        if !failed.swap(true, Ordering::SeqCst) {
            eprintln!("filmcraft: the audio mixer failed; playing without sound");
        }
        return;
    }
    played.fetch_add((buf.len() / channels.max(1)) as u64, Ordering::SeqCst);
}

/// How long the device plays silence after a stop before it is paused: long enough that what a
/// paused stream still has buffered is silence, not the end of the last playback.
const QUIET: Duration = Duration::from_millis(500);
/// How often the thread looks at a running stream.
const WATCH: Duration = Duration::from_millis(50);
/// Whether a paused stream keeps the device. An ALSA device can take one stream at a time, so on
/// Linux it goes back to the desktop.
const KEEPS_DEVICE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// The playback thread: owns the stream, opens it ahead of the first play, pauses it once nothing
/// plays, and restarts it when the device drops it ([`Watchdog`]). It ends with the [`CpalOut`].
fn run_playback<S: Device>(rx: &Receiver<PlayCmd>, shared: &Arc<PlaybackShared>, mut open: impl Open<S>) {
    let (mut hw, mut document_rate) = (AudioHardwarePrefs::default(), None);
    let mut out: Option<Opened<S>> = None;
    // the stream is playing, silence or not
    let mut running = false;
    let mut quiet_since = Instant::now();
    let (epoch, mut watchdog) = (Instant::now(), Watchdog::default());
    let failed = || {
        if let Some(voice) = &*shared.voice.lock().unwrap_or_else(PoisonError::into_inner) {
            voice.failed.store(true, Ordering::SeqCst);
        }
    };
    let played = || shared.voice.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|voice| voice.played.load(Ordering::SeqCst));
    loop {
        let cmd = if running {
            match rx.recv_timeout(WATCH) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => return,
            }
        };
        // the format the voice to be played needs; None when only getting the device ready
        let mut wanted = None;
        let mut start = false;
        match cmd {
            Some(PlayCmd::Play(format)) => {
                (wanted, start) = (Some(format), true);
                watchdog.reset(epoch.elapsed());
            }
            Some(PlayCmd::Stop) => quiet_since = Instant::now(),
            Some(PlayCmd::Configure(new_hw, new_rate)) => {
                (hw, document_rate, out, running) = (new_hw, new_rate, None, false);
                // (a voice still playing goes on at the new device when its format allows)
                wanted = played().map(|_| *shared.format.lock().unwrap_or_else(PoisonError::into_inner));
                start = KEEPS_DEVICE || wanted.is_some();
                quiet_since = Instant::now();
            }
            None => {
                let Some(stream) = &out else { continue };
                let (lost, errored) = (stream.health.lost.swap(false, Ordering::SeqCst), stream.health.errored.swap(false, Ordering::SeqCst));
                match played() {
                    None if lost => (out, running) = (None, false),
                    None if quiet_since.elapsed() >= QUIET => {
                        running = false;
                        if !KEEPS_DEVICE || stream.stream.hold().is_err() {
                            out = None;
                        }
                    }
                    None => {}
                    Some(at) => match watchdog.check(epoch.elapsed(), at, errored, lost) {
                        Verdict::Healthy => {}
                        Verdict::Restart => {
                            log::warn!("the audio output stream {}; restarting it", if lost { "lost its device" } else { "stopped after an error" });
                            (wanted, start) = (Some(stream.format), true);
                            // The old stream (and its audio thread) goes first: only one stream ever runs the mixer.
                            (out, running) = (None, false);
                        }
                        Verdict::GiveUp => {
                            log::warn!("the audio output stream keeps failing ({MAX_RESTARTS} restarts within {} s)", RESTART_WINDOW.as_secs());
                            failed();
                        }
                    },
                }
            }
        }
        if !start {
            continue;
        }
        if out.as_ref().is_some_and(|stream| stream.health.lost.load(Ordering::SeqCst)) {
            (out, running) = (None, false);
        }
        let started = match &out {
            Some(stream) if running => Ok(stream.format),
            Some(stream) => stream.stream.run().map(|()| stream.format),
            None => open(&hw, document_rate, shared).and_then(|stream| {
                stream.stream.run()?;
                Ok(out.insert(stream).format)
            }),
        };
        match started {
            Ok(format) => {
                running = true;
                *shared.format.lock().unwrap_or_else(PoisonError::into_inner) = format;
                // a mixer made for another format would play at the wrong speed: the next one is right
                if wanted.is_some_and(|wanted| wanted != format) {
                    log::warn!("the output device now runs at {} Hz with {} channels", format.0, format.1);
                    failed();
                }
            }
            Err(e) => {
                log::warn!("audio output unavailable: {e}");
                (out, running) = (None, false);
                failed();
            }
        }
        shared.opening.store(false, Ordering::SeqCst);
    }
}

/// What the audio thread reports to the UI thread.
#[derive(Default)]
struct Health {
    /// The device went away (unplugged): restart the stream at once.
    lost: AtomicBool,
    /// A backend error since the last check (cpal keeps the stream alive after these): restart
    /// only if the stream also stopped consuming samples.
    errored: AtomicBool,
    /// Unrecoverable: the mixer panicked, a buffer could not be allocated, or restarts ran out.
    /// [`AudioOut::played_frames`] reports `None` and playback goes on without sound.
    failed: AtomicBool,
    /// The first error of a stream has been printed.
    reported: AtomicBool,
}

impl Health {
    fn clear_errors(&self) {
        self.lost.store(false, Ordering::SeqCst);
        self.errored.store(false, Ordering::SeqCst);
        self.reported.store(false, Ordering::SeqCst);
    }
}

/// How long a stream that reported an error may go without consuming samples before it is
/// restarted. Well under the UI's `AUDIO_STALL_S`, which gives up on the device clock.
const STALL_RESTART: Duration = Duration::from_millis(300);
/// At most this many restarts within [`RESTART_WINDOW`]; a device that keeps failing gives up.
const MAX_RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(10);

/// What [`Watchdog::check`] decides about the running stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Healthy,
    Restart,
    GiveUp,
}

/// Decides when a stream that reported errors is restarted (UI thread, every frame).
#[derive(Default)]
struct Watchdog {
    /// Played-frame count last seen, and when it last changed.
    seen: (u64, Duration),
    /// An error was reported and the stream has not consumed samples since.
    pending_error: bool,
    /// When recent restarts happened (at most [`MAX_RESTARTS`] kept).
    restarts: Vec<Duration>,
}

impl Watchdog {
    fn reset(&mut self, now: Duration) {
        *self = Self { seen: (0, now), ..Self::default() };
    }

    fn check(&mut self, now: Duration, played: u64, errored: bool, lost: bool) -> Verdict {
        if played != self.seen.0 {
            self.seen = (played, now);
            self.pending_error = false;
        }
        // An error that arrives with the stream still consuming samples is only a hiccup.
        self.pending_error |= errored;
        let stalled = now.saturating_sub(self.seen.1) >= STALL_RESTART;
        if !(lost || (self.pending_error && stalled)) {
            return Verdict::Healthy;
        }
        self.restarts.retain(|t| now.saturating_sub(*t) < RESTART_WINDOW);
        if self.restarts.len() >= MAX_RESTARTS {
            return Verdict::GiveUp;
        }
        self.restarts.push(now);
        self.seen = (played, now);
        self.pending_error = false;
        Verdict::Restart
    }
}

/// One device callback: run the shared mixer into `buf` and advance the clock. Never panics: a
/// panicking mixer plays silence and fails the stream, and a mixer held by another stream (never
/// expected: a restart drops the old stream first) plays silence without advancing the clock.
fn render(fill: &Mutex<Fill>, buf: &mut [f32], channels: usize, played: &AtomicU64, health: &Health) {
    let mut guard = match fill.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            buf.fill(0.0);
            return;
        }
    };
    if health.failed.load(Ordering::SeqCst) || catch_unwind(AssertUnwindSafe(|| (*guard)(buf, channels))).is_err() {
        buf.fill(0.0);
        if !health.failed.swap(true, Ordering::SeqCst) {
            eprintln!("filmcraft: the audio mixer failed; playing without sound");
        }
        return;
    }
    played.fetch_add((buf.len() / channels.max(1)) as u64, Ordering::SeqCst);
}

fn stream_error(health: &Health, e: cpal::Error) {
    match e.kind() {
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated => health.lost.store(true, Ordering::SeqCst),
        cpal::ErrorKind::DeviceChanged => return,
        _ => health.errored.store(true, Ordering::SeqCst),
    }
    if !health.reported.swap(true, Ordering::SeqCst) {
        eprintln!("filmcraft: audio stream error: {e}");
    }
}

fn convert_samples<T: cpal::Sample + cpal::FromSample<f32>>(input: &[f32], output: &mut [T]) {
    // Integer conversion represents [-1, 1). In particular I24 cannot represent +1 exactly.
    let upper = f32::from_bits(1.0_f32.to_bits() - 1);
    for (sample, converted) in input.iter().zip(output) {
        *converted = T::from_sample(if sample.is_finite() { sample.clamp(-1.0, upper) } else { 0.0 });
    }
}

impl AudioOut for CpalOut {
    fn start(&mut self, fill: Box<dyn FnMut(&mut [f32], usize) + Send>) -> Result<u32, String> {
        let (played, failed) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        *self.shared.voice.lock().unwrap_or_else(PoisonError::into_inner) = Some(Voice { fill, played: played.clone(), failed: failed.clone() });
        self.voice = Some((played, failed));
        self.shared.opening.store(true, Ordering::SeqCst);
        let format = self.format();
        self.tx.send(PlayCmd::Play(format)).map_err(|_| "the audio thread is gone".to_string())?;
        Ok(format.0)
    }
    fn stop(&mut self) {
        // (the mixer is dropped without the lock the device callback needs)
        let voice = self.shared.voice.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(voice);
        self.shared.opening.store(false, Ordering::SeqCst);
        if self.voice.take().is_some() {
            let _ = self.tx.send(PlayCmd::Stop);
        }
    }
    fn opening(&self) -> bool {
        self.shared.opening.load(Ordering::SeqCst)
    }
    fn sample_rate(&self) -> u32 {
        self.format().0
    }
    fn channels(&self) -> usize {
        self.format().1 as usize
    }
    fn played_frames(&self) -> Option<u64> {
        self.voice.as_ref().filter(|(_, failed)| !failed.load(Ordering::SeqCst)).map(|(played, _)| played.load(Ordering::SeqCst))
    }
    fn devices(&self) -> AudioDevices {
        let h = host(&self.hw.device_class);
        let outputs = h.output_devices().map(|d| list_devices(d).into_iter().map(|l| l.label).collect()).unwrap_or_default();
        let inputs = h.input_devices().map(|d| list_devices(d).into_iter().map(|l| l.label).collect()).unwrap_or_default();
        let output_channels = output_device(&h, &self.hw.default_output, &self.shared.fallback).map_or(0, |c| match self.config(&c.device) {
            Ok(cfg) => cfg.channels(),
            Err(e) => {
                log::debug!("output device configuration unavailable: {e}");
                0
            }
        });
        AudioDevices { hosts: cpal::available_hosts().iter().map(|h| h.name().to_string()).collect(), inputs, outputs, output_channels }
    }
    fn configure(&mut self, hw: &AudioHardwarePrefs, document_rate: Option<u32>) {
        self.hw = hw.clone();
        self.document_rate = document_rate;
        // the rate playback mixes at must be known before `start`
        let host = host(&self.hw.device_class);
        if let Some(choice) = output_device(&host, &self.hw.default_output, &self.shared.fallback)
            && let Ok(cfg) = self.config(&choice.device)
        {
            *self.shared.format.lock().unwrap_or_else(PoisonError::into_inner) = (cfg.sample_rate(), cfg.channels());
            *self.shared.note.lock().unwrap_or_else(PoisonError::into_inner) = choice.fallback;
        }
        let _ = self.tx.send(PlayCmd::Configure(self.hw.clone(), document_rate));
    }
    fn note(&self) -> Option<String> {
        let simulated = self.simulated_note.lock().unwrap_or_else(PoisonError::into_inner).clone();
        simulated.or_else(|| self.shared.note.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(Note::text))
    }
    fn simulate_note(&self, note: Option<String>) {
        *self.simulated_note.lock().unwrap_or_else(PoisonError::into_inner) = note;
    }
}

/// How long the scrub stream stays open after the last grain. A run of scrubs — the usual way of
/// scrubbing — then never pays the open again, and the device goes back to the desktop when the
/// user stops.
const SCRUB_KEEP: Duration = Duration::from_secs(filmcraft_ui_egui::scrub::KEEP_S);

/// How long [`ScrubOut::release`] waits for the scrub thread to close its stream. Dropping an open
/// stream takes a few milliseconds (2.5-22 ms measured on WASAPI); a stream that is still opening
/// is not waited for longer than this, and playback goes ahead.
const RELEASE_WAIT: Duration = Duration::from_millis(250);

/// The scrub grain's output, on its own thread (#2633).
///
/// Opening a WASAPI output stream starts the Windows audio engine: 0.5-1 s measured on Realtek,
/// against ~20 ms when another stream is already running. On the UI thread that froze the playhead
/// at the start of every click and drag. `cpal::Stream` is `!Send`, so the thread that opens it
/// keeps owning it; the UI only posts the grain's mixer and returns, and a drag never waits for
/// the device.
pub struct CpalScrubOut {
    tx: Sender<ScrubCmd>,
    /// The rate the grain is mixed at, read off the device's configuration without opening it.
    rate: u32,
}

enum ScrubCmd {
    Play(Fill),
    Stop,
    /// Close the stream now and say so: playback opens its own next.
    Release(Sender<()>),
    Configure(AudioHardwarePrefs, Option<u32>),
}

impl CpalScrubOut {
    pub fn new(hw: &AudioHardwarePrefs, document_rate: Option<u32>) -> Self {
        Self::spawn(scrub_rate(hw, document_rate), hw.clone(), document_rate, open_scrub)
    }

    /// The output at mix rate `rate`, with `open` opening its stream on the scrub thread. The
    /// tests pass one that never touches a device: cpal's WASAPI device enumerator lives in the
    /// COM apartment of the thread that first used it, and a test's thread ends with its test.
    fn spawn<S>(
        rate: u32,
        hw: AudioHardwarePrefs,
        document_rate: Option<u32>,
        open: impl FnMut(&AudioHardwarePrefs, Option<u32>, Fill) -> Result<(S, Arc<Mutex<Fill>>), String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        if let Err(e) = std::thread::Builder::new().name("filmcraft-scrub".into()).spawn(move || run_scrub(rx, hw, document_rate, open)) {
            log::warn!("the scrub audio thread could not start: {e}");
        }
        Self { tx, rate }
    }

    fn send(&self, cmd: ScrubCmd) {
        if let Err(e) = self.tx.send(cmd) {
            log::warn!("the scrub audio thread is gone: {e}");
        }
    }
}

impl ScrubOut for CpalScrubOut {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn play(&mut self, fill: Fill) {
        self.send(ScrubCmd::Play(fill));
    }
    fn stop(&mut self) {
        self.send(ScrubCmd::Stop);
    }
    fn release(&mut self) {
        let (ack, done) = channel();
        self.send(ScrubCmd::Release(ack));
        if done.recv_timeout(RELEASE_WAIT).is_err() {
            log::warn!("the scrub audio stream did not close within {RELEASE_WAIT:?}; starting playback anyway");
        }
    }
    fn configure(&mut self, hw: &AudioHardwarePrefs, document_rate: Option<u32>) {
        self.rate = scrub_rate(hw, document_rate);
        self.send(ScrubCmd::Configure(hw.clone(), document_rate));
    }
}

/// The scrub thread: owns the stream (cpal's `Stream` is `!Send`) and closes it once nothing has
/// played for [`SCRUB_KEEP`].
fn run_scrub<S>(
    rx: Receiver<ScrubCmd>,
    mut hw: AudioHardwarePrefs,
    mut document_rate: Option<u32>,
    mut open: impl FnMut(&AudioHardwarePrefs, Option<u32>, Fill) -> Result<(S, Arc<Mutex<Fill>>), String>,
) {
    let mut stream: Option<S> = None;
    // the mixer the open stream's callback runs: a new grain swaps in the current one
    let mut slot: Option<Arc<Mutex<Fill>>> = None;
    loop {
        let cmd = if stream.is_some() {
            match rx.recv_timeout(SCRUB_KEEP) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Timeout) => {
                    stream = None;
                    slot = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(cmd) => cmd,
                Err(_) => break,
            }
        };
        match cmd {
            ScrubCmd::Play(fill) => match slot.as_ref() {
                // the stream is still warm: play this grain's mixer on it
                Some(slot) => *slot.lock().unwrap_or_else(PoisonError::into_inner) = fill,
                None => match open(&hw, document_rate, fill) {
                    Ok((s, f)) => {
                        stream = Some(s);
                        slot = Some(f);
                    }
                    Err(e) => log::warn!("audio output unavailable for scrubbing: {e}"),
                },
            },
            // the grain and the UI's linger are over; the idle timeout above closes the stream
            ScrubCmd::Stop => {}
            ScrubCmd::Release(ack) => {
                stream = None;
                slot = None;
                let _ = ack.send(());
            }
            ScrubCmd::Configure(new_hw, new_rate) => {
                hw = new_hw;
                document_rate = new_rate;
                stream = None;
                slot = None;
            }
        }
    }
}

/// The rate the scrub grain is mixed at: the device's configuration, without opening a stream.
fn scrub_rate(hw: &AudioHardwarePrefs, document_rate: Option<u32>) -> u32 {
    let host = host(&hw.device_class);
    output_device(&host, &hw.default_output, &Mutex::new(None)).map_or(48_000, |c| match stream_config(hw, document_rate, &c.device) {
        Ok(cfg) => cfg.sample_rate(),
        Err(e) => {
            log::debug!("scrub stream configuration unavailable: {e}");
            48_000
        }
    })
}

fn open_scrub(hw: &AudioHardwarePrefs, document_rate: Option<u32>, fill: Fill) -> Result<(cpal::Stream, Arc<Mutex<Fill>>), String> {
    let host = host(&hw.device_class);
    let dev = output_device(&host, &hw.default_output, &Mutex::new(None)).ok_or("no output device")?.device;
    let cfg = stream_config(hw, document_rate, &dev)?;
    let mut config: cpal::StreamConfig = cfg.into();
    if let cpal::SupportedBufferSize::Range { min, max } = cfg.buffer_size()
        && (*min..=*max).contains(&hw.buffer_size)
    {
        config.buffer_size = cpal::BufferSize::Fixed(hw.buffer_size);
    }
    let fill = Arc::new(Mutex::new(fill));
    let stream = stream_for(&dev, &config, cfg.sample_format(), fill.clone(), Arc::new(AtomicU64::new(0)), Arc::new(Health::default()))?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, fill))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::Sample;

    #[test]
    fn fallback_prefers_sound_servers_over_raw_hardware() {
        let mut names = vec!["plughw:CARD=PCH,DEV=0", "hw:CARD=PCH,DEV=0", "sysdefault:CARD=PCH", "pulse", "pipewire"];
        names.sort_by_key(|n| fallback_rank(n));
        assert_eq!(names, ["pipewire", "pulse", "sysdefault:CARD=PCH", "plughw:CARD=PCH,DEV=0", "hw:CARD=PCH,DEV=0"]);
    }

    #[test]
    fn shared_names_get_their_backend_id_so_every_entry_can_be_chosen() {
        let e = |n: &str, d: &str| (n.to_string(), Some(d.to_string()));
        let entries = [e("HDA Intel PCH", "hw:CARD=PCH,DEV=0"), e("HDA Intel PCH", "plughw:CARD=PCH,DEV=0"), e("PipeWire Sound Server", "pipewire")];
        assert_eq!(unique_labels(&entries), ["HDA Intel PCH (hw:CARD=PCH,DEV=0)", "HDA Intel PCH (plughw:CARD=PCH,DEV=0)", "PipeWire Sound Server"]);
        let collision = [("Mic".into(), None), ("Mic".into(), None), ("Mic #2".into(), None)];
        assert_eq!(unique_labels(&collision), ["Mic", "Mic #3", "Mic #2"]);
        let same = [e("Card", "x"), e("Card", "x"), ("Mic".into(), None), ("Mic".into(), None)];
        assert_eq!(unique_labels(&same), ["Card (x)", "Card (x) #2", "Mic", "Mic #2"]);
    }

    #[test]
    fn saved_choices_match_label_then_backend_id_then_name() {
        let entries = [
            ("PipeWire Sound Server", "PipeWire Sound Server", Some("pipewire")),
            ("Card (hw:0)", "Card", Some("hw:0")),
            ("Card (hw:1)", "Card", Some("hw:1")),
        ];
        assert_eq!(position_of(&entries, "Card (hw:1)"), Some(2));
        assert_eq!(position_of(&entries, "pipewire"), Some(0), "a CPAL 0.16 PCM id");
        assert_eq!(position_of(&entries, "hw:1"), Some(2));
        assert_eq!(position_of(&entries, "Card"), Some(1), "a bare name takes the first");
        let cards = [("HDA Intel PCH, ALC3232 Analog", "HDA Intel PCH, ALC3232 Analog", Some("hw:CARD=PCH,DEV=0"))];
        assert_eq!(position_of(&cards, "HDA Intel PCH"), Some(0), "a CPAL 0.16 card name");
        let remaining = [("Card", "Card", Some("hw:1"))];
        assert_eq!(position_of(&remaining, "Card (hw:1)"), Some(0));
        let adapter = [("Line In (Realtek Audio)", "Line In (Realtek Audio)", Some("Realtek Audio"))];
        assert_eq!(position_of(&adapter, "Headphones (Realtek Audio)"), None, "another endpoint of the same adapter");
        assert_eq!(position_of(&entries, "missing"), None);
    }

    #[test]
    fn notes_name_the_fallback_device() {
        assert!(Note::Fallback("pipewire".into()).text().contains("'pipewire'"));
        assert!(!Note::NoDevice.text().is_empty());
    }

    /// #2633: the rate search costs ~190 ms on WASAPI, so the device default is taken as is.
    #[test]
    fn the_device_default_rate_is_used_without_listing_every_configuration() {
        assert!(!needs_rate_search(48_000, 48_000), "the settings ask for the rate the device runs at");
        assert!(!needs_rate_search(44_100, 0), "0 is the device default");
        assert!(needs_rate_search(48_000, 44_100), "another rate has to be searched for");
        assert!(needs_rate_search(48_000, 96_000));
    }

    #[test]
    fn integer_conversion_clips_and_preserves_interleaved_channels() {
        let mut signed = [0_i16; 8];
        convert_samples(&[-2.0, 2.0, -0.5, 0.5, 0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY], &mut signed);
        assert_eq!(signed, [i16::MIN, i16::MAX, -16_384, 16_384, 0, 0, 0, 0]);
        let mut unsigned = [0_u16; 3];
        convert_samples(&[-1.0, 0.0, 1.0], &mut unsigned);
        assert_eq!(unsigned, [0, 32_768, u16::MAX]);
    }

    #[test]
    fn full_scale_24_bit_samples_remain_representable() {
        let mut samples = [cpal::I24::EQUILIBRIUM; 3];
        convert_samples(&[-1.0, 0.0, 1.0], &mut samples);
        assert_eq!(samples.map(|s| s.inner()), [-8_388_608, 0, 8_388_607]);
    }

    #[test]
    fn stream_errors_ask_for_a_restart_instead_of_failing_playback() {
        let health = Health::default();
        stream_error(&health, cpal::Error::with_message(cpal::ErrorKind::BackendError, "poll error"));
        assert!(health.errored.load(Ordering::SeqCst) && !health.lost.load(Ordering::SeqCst));
        stream_error(&health, cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        assert!(health.lost.load(Ordering::SeqCst));
        assert!(!health.failed.load(Ordering::SeqCst), "a stream error alone must not silence playback");
        let output = CpalOut::new();
        assert_eq!(output.played_frames(), None, "no stream, no clock");
    }

    /// A stand-in for a device stream that reports when it is dropped. The scrub tests never touch
    /// a real device: cpal's WASAPI device enumerator lives in the COM apartment of the thread that
    /// first used it, and libtest's per-test threads end with their test, so the next test to use
    /// it on Windows read freed memory (STATUS_ACCESS_VIOLATION).
    struct FakeStream(Sender<&'static str>);

    impl Drop for FakeStream {
        fn drop(&mut self) {
            let _ = self.0.send("closed");
        }
    }

    /// A scrub output whose open waits on a gate, reporting "opened" and "closed".
    fn fake_scrub_output(gate: Receiver<()>) -> (CpalScrubOut, Receiver<&'static str>) {
        let (log, events) = channel();
        let open = move |_: &AudioHardwarePrefs, _: Option<u32>, fill: Fill| {
            let _ = gate.recv();
            let _ = log.send("opened");
            Ok((FakeStream(log.clone()), Arc::new(Mutex::new(fill))))
        };
        (CpalScrubOut::spawn(48_000, AudioHardwarePrefs::default(), None, open), events)
    }

    fn silence() -> Fill {
        Box::new(|buf: &mut [f32], _| buf.fill(0.0))
    }

    /// #2633: the frame that moves the playhead asks for the scrub output, so the ask must not
    /// wait for the device, however long the open takes on the scrub thread. A grain on the open
    /// stream opens nothing more.
    /// An output whose device, running in `format`, opens each time the returned sender allows it.
    fn fake_output(format: (u32, u16)) -> (CpalOut, Sender<()>, Arc<AtomicU64>) {
        struct Fake;
        impl Device for Fake {
            fn run(&self) -> Result<(), String> {
                Ok(())
            }
            fn hold(&self) -> Result<(), String> {
                Ok(())
            }
        }
        let (allow, allowed) = channel();
        let opens = Arc::new(AtomicU64::new(0));
        let count = opens.clone();
        let out = CpalOut::spawn((48_000, 2), None, Mutex::new(None), move |_: &AudioHardwarePrefs, _: Option<u32>, _: &Arc<PlaybackShared>| {
            allowed.recv().map_err(|e| e.to_string())?;
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Opened { stream: Fake, health: Arc::default(), format })
        });
        (out, allow, opens)
    }

    fn wait_for_the_device(out: &CpalOut) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while out.opening() {
            assert!(Instant::now() < deadline, "the device never opened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Opening the device took up to a second of every press of Play, on the UI thread.
    #[test]
    fn play_never_waits_for_the_device_and_the_next_play_finds_it_open() {
        let (mut out, allow, opens) = fake_output((48_000, 2));
        let heard = |out: &CpalOut| {
            let mut buf = [1.0; 8];
            play_voice(&out.shared.voice, &mut buf, 2);
            buf[0]
        };
        out.start(Box::new(|buf, _| buf.fill(0.5))).unwrap();
        assert!(out.opening(), "start returns while the device is opening");
        assert_eq!(out.played_frames(), Some(0), "the clock waits for it");
        allow.send(()).unwrap();
        wait_for_the_device(&out);
        assert_eq!((heard(&out), out.played_frames()), (0.5, Some(4)));
        out.stop();
        assert_eq!((heard(&out), out.played_frames()), (0.0, None), "silence between plays");
        out.start(Box::new(|buf, _| buf.fill(0.25))).unwrap();
        wait_for_the_device(&out);
        assert_eq!((heard(&out), out.played_frames()), (0.25, Some(4)), "a new mixer and a new clock");
        assert_eq!(opens.load(Ordering::SeqCst), 1, "on the device that stayed open");
    }

    /// The device changed its rate since it was last read: that mixer would play too fast or slow.
    #[test]
    fn a_mixer_made_for_another_format_fails_and_the_next_one_plays() {
        let (mut out, allow, _) = fake_output((44_100, 2));
        allow.send(()).unwrap();
        assert_eq!(out.start(Box::new(|_, _| {})), Ok(48_000));
        wait_for_the_device(&out);
        assert_eq!((out.played_frames(), out.sample_rate()), (None, 44_100));
        out.stop();
        assert_eq!(out.start(Box::new(|_, _| {})), Ok(44_100));
        wait_for_the_device(&out);
        assert_eq!(out.played_frames(), Some(0));
    }

    #[test]
    fn asking_for_the_scrub_output_hands_the_open_to_its_thread() {
        let (gate, receiver) = channel();
        let (mut out, events) = fake_scrub_output(receiver);
        assert_eq!(out.sample_rate(), 48_000, "the mix rate is known before the stream opens");
        out.play(silence());
        assert!(events.try_recv().is_err());
        gate.send(()).unwrap();
        assert_eq!(events.recv_timeout(ms(5_000)), Ok("opened"), "the scrub thread opened it");
        out.play(silence());
        out.release();
        assert_eq!(events.recv_timeout(ms(5_000)), Ok("closed"), "the second grain reused the stream");
        assert!(events.try_recv().is_err());
    }

    /// Playback gives the scrub device back first: `release` returns once an open stream is
    /// closed, at once when none is open, and after at most [`RELEASE_WAIT`] while one is still
    /// opening; that one closes as soon as its open finishes.
    #[test]
    fn releasing_the_scrub_output_closes_it_and_never_waits_long() {
        let (gate, receiver) = channel();
        let (mut out, events) = fake_scrub_output(receiver);
        out.release();
        assert!(events.try_recv().is_err());
        out.play(silence());
        gate.send(()).unwrap();
        assert_eq!(events.recv_timeout(ms(5_000)), Ok("opened"));
        out.release();
        assert_eq!(events.try_recv(), Ok("closed"), "the stream closed before release returned");

        let (gate, receiver) = channel();
        let (mut slow, slow_events) = fake_scrub_output(receiver);
        slow.play(silence());
        slow.release();
        assert!(slow_events.try_recv().is_err());
        gate.send(()).unwrap();
        assert_eq!(slow_events.recv_timeout(ms(5_000)), Ok("opened"));
        assert_eq!(slow_events.recv_timeout(ms(5_000)), Ok("closed"), "the release closes it once it is open");
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn an_error_while_samples_keep_flowing_is_only_a_hiccup() {
        let mut w = Watchdog::default();
        w.reset(ms(0));
        assert_eq!(w.check(ms(10), 480, true, false), Verdict::Healthy);
        // the stream keeps consuming samples after the error: never restarted
        for (i, t) in (20..2_000).step_by(20).enumerate() {
            assert_eq!(w.check(ms(t), 480 * (i as u64 + 2), false, false), Verdict::Healthy);
        }
    }

    #[test]
    fn a_stream_that_errors_and_stops_consuming_is_restarted() {
        let mut w = Watchdog::default();
        w.reset(ms(0));
        assert_eq!(w.check(ms(10), 480, false, false), Verdict::Healthy);
        // POLLERR: the backend reports errors and no longer calls back
        assert_eq!(w.check(ms(20), 480, true, false), Verdict::Healthy);
        assert_eq!(w.check(ms(200), 480, true, false), Verdict::Healthy);
        assert_eq!(w.check(ms(310), 480, false, false), Verdict::Restart);
        // the restarted stream gets a fresh grace period
        assert_eq!(w.check(ms(400), 480, false, false), Verdict::Healthy);
        // a stall without any reported error is left to the UI's own watchdog
        assert_eq!(w.check(ms(2_000), 480, false, false), Verdict::Healthy);
    }

    #[test]
    fn a_lost_device_restarts_at_once_and_repeated_failures_give_up() {
        let mut w = Watchdog::default();
        w.reset(ms(0));
        assert_eq!(w.check(ms(5), 0, false, true), Verdict::Restart);
        assert_eq!(w.check(ms(10), 0, false, true), Verdict::Restart);
        assert_eq!(w.check(ms(15), 0, false, true), Verdict::Restart);
        assert_eq!(w.check(ms(20), 0, false, true), Verdict::GiveUp);
        // sporadic failures far apart keep being recovered
        assert_eq!(w.check(ms(10_006), 0, false, true), Verdict::Restart);
    }

    #[test]
    fn the_device_callback_never_panics_and_counts_played_frames() {
        let (played, health) = (AtomicU64::new(0), Health::default());
        let fill: Mutex<Fill> = Mutex::new(Box::new(|buf: &mut [f32], _| buf.fill(0.25)));
        let mut buf = [1.0_f32; 8];
        render(&fill, &mut buf, 2, &played, &health);
        assert_eq!((buf, played.load(Ordering::SeqCst)), ([0.25; 8], 4));
        // a mixer still held elsewhere plays silence without moving the clock
        {
            let _held = fill.lock().unwrap();
            render(&fill, &mut buf, 2, &played, &health);
        }
        assert_eq!((buf, played.load(Ordering::SeqCst)), ([0.0; 8], 4));
        // zero channels from a broken driver must not divide by zero
        render(&fill, &mut buf, 0, &played, &health);
        assert_eq!(played.load(Ordering::SeqCst), 12);
    }

    #[test]
    fn a_panicking_mixer_plays_silence_and_fails_the_stream() {
        let (played, health) = (AtomicU64::new(0), Health::default());
        let fill: Mutex<Fill> = Mutex::new(Box::new(|buf: &mut [f32], _| {
            buf.fill(0.5);
            panic!("mixer bug");
        }));
        let mut buf = [1.0_f32; 4];
        render(&fill, &mut buf, 2, &played, &health);
        assert_eq!(buf, [0.0; 4]);
        assert_eq!(played.load(Ordering::SeqCst), 0);
        assert!(health.failed.load(Ordering::SeqCst));
        // later callbacks stay silent instead of re-entering the broken mixer
        buf = [1.0; 4];
        render(&fill, &mut buf, 2, &played, &health);
        assert_eq!(buf, [0.0; 4]);
    }
}
