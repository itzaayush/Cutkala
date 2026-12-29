//! Whisper for whole recordings.
//!
//! The recording is cut in pauses into parts of at most 29 seconds ([`crate::pieces`]), several parts
//! are written down together, and every word gets its time from where the decoder listened
//! ([`crate::align`]). A part that comes out doubtful (repeating itself, or improbable) is written
//! again with some chance in the choice of words, as OpenAI's own program does.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use candle_core::{Device, Tensor};
use craft_asr::transcribe::models::ModelInfo;
use craft_asr::transcribe::whisper::tokenizer::{Tokenizer, group_words};
use craft_asr::transcribe::{Options, ProgressFn, SAMPLE_RATE, SpeechError, Transcriber, Transcript, Word, mel, sample_tick, seconds_tick, vad};

use crate::net::{Memory, Net, trust};
use crate::weights::{Dims, Weights};
use crate::{align, catalogue, pieces};

const RATE: usize = SAMPLE_RATE as usize;
/// Samples and spectrogram frames of a window.
const WINDOW: usize = 30 * RATE;
const FRAMES: usize = WINDOW / mel::HOP;
/// The share of a window's time that hearing it takes, the rest being the writing.
const HEARING: f32 = 0.7;
/// The attention heads that follow the sound, `(layer, head)`, from OpenAI's lists.
const SMALL_HEADS: &[(usize, usize)] = &[(5, 3), (5, 9), (8, 0), (8, 4), (8, 7), (8, 8), (9, 0), (9, 7), (9, 9), (10, 5)];
const TURBO_HEADS: &[(usize, usize)] = &[(2, 4), (2, 11), (3, 3), (3, 6), (3, 11), (3, 14)];

fn model(e: candle_core::Error) -> SpeechError {
    SpeechError::Model(e.to_string())
}

pub struct Whisper {
    id: String,
    net: Net,
    tok: Tokenizer,
    heads: &'static [(usize, usize)],
    never: Vec<u32>,
}

/// One part as it was written.
#[derive(Clone, Default)]
struct Written {
    tokens: Vec<u32>,
    /// The mean log-probability of its tokens.
    sure: f32,
    /// The probability that nobody speaks.
    silent: f32,
    loops: bool,
    full: bool,
}

/// The graphics chip when it can be trusted, else the processor; and whether its fused attention
/// can. `CUTKALA_SPEECH_DEVICE=cpu` keeps to the processor.
fn device() -> (Device, bool) {
    if std::env::var("CUTKALA_SPEECH_DEVICE").is_ok_and(|v| v.eq_ignore_ascii_case("cpu")) {
        return (Device::Cpu, false);
    }
    match Device::new_metal(0) {
        Ok(metal) => trust(&metal).map_or((Device::Cpu, false), |fused| (metal, fused)),
        Err(_) => (Device::Cpu, false),
    }
}

impl Whisper {
    /// The model `info` from its folder. The files are checked against the catalogue as they are read.
    pub fn load(dir: &Path, info: &ModelInfo) -> Result<Whisper, SpeechError> {
        let (device, fused) = device();
        Self::load_on(dir, info, device, fused)
    }

    pub fn load_on(dir: &Path, info: &ModelInfo, device: Device, fused: bool) -> Result<Whisper, SpeechError> {
        let read = |i: usize| -> Result<Vec<u8>, SpeechError> {
            let file = &info.files[i];
            let data = std::fs::read(dir.join(file.name)).map_err(|_| SpeechError::NotInstalled(info.id.into()))?;
            if data.len() as u64 != file.size { Err(SpeechError::NotInstalled(info.id.into())) } else { Ok(data) }
        };
        let (weights, tokenizer) = (read(0)?, read(1)?);
        let intact = |data: &[u8], i: usize| {
            use sha2::Digest as _;
            let sum: String = sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
            sum == info.files[i].sha256
        };
        let (sound, w) = std::thread::scope(|scope| {
            let check = scope.spawn(|| intact(&weights, 0));
            let w = if info.files[0].name.ends_with(".safetensors") {
                Weights::safetensors(&weights, Dims::TURBO, &device)
            } else {
                Weights::ggml(&weights, &device)
            };
            (check.join().unwrap_or(false), w)
        });
        if !sound || !intact(&tokenizer, 1) {
            return Err(SpeechError::NotInstalled(info.id.into()));
        }
        drop(weights);
        let tok = Tokenizer::from_json(&String::from_utf8_lossy(&tokenizer))?;
        let net = Net::new(w.map_err(model)?, fused && !device.is_cpu()).map_err(model)?;
        let vocab = net.dims.vocab as u32;
        let known = [tok.eot, tok.sot, tok.transcribe, tok.no_timestamps, tok.timestamp_begin].into_iter().chain(tok.languages.iter().map(|l| l.1));
        if known.max().is_none_or(|id| id >= vocab) {
            return Err(SpeechError::Model("the vocabulary does not fit the model".into()));
        }
        let mut never = tok.non_text_specials();
        never.extend(tok.timestamp_begin..vocab);
        // notes and brackets that describe a sound instead of writing down speech
        never.extend((0..tok.eot).filter(|id| {
            let bytes = tok.token_bytes(*id);
            let text = String::from_utf8_lossy(bytes);
            let text = text.trim();
            matches!(text, "[" | "(" | "((" | "[[" | "♪" | "♪♪" | "♪♪♪" | "♫" | "*" | "**" | "#" | "<<" | ">>" | "【" | "《")
        }));
        never.sort_unstable();
        never.dedup();
        let heads = if net.dims.text_layers == 4 { TURBO_HEADS } else { SMALL_HEADS };
        if heads.iter().any(|(l, h)| *l >= net.dims.text_layers || *h >= net.dims.text_heads) {
            return Err(SpeechError::Model("not one of the models this app knows".into()));
        }
        Ok(Whisper { id: info.id.into(), net, tok, heads, never })
    }

    pub fn on_graphics_chip(&self) -> bool {
        !self.net.device.is_cpu()
    }

    fn spectrogram(&self, audio: &[f32]) -> Result<Vec<f32>, SpeechError> {
        let mut window = vec![0f32; WINDOW];
        window[..audio.len()].copy_from_slice(audio);
        let (frames, mel) = mel::log_mel(&window, self.net.dims.mels).map_err(SpeechError::Model)?;
        if frames == FRAMES { Ok(mel) } else { Err(SpeechError::Model("the spectrogram has the wrong size".into())) }
    }

    /// The likeliest language of the windows together: one of them may be the music before the speech.
    /// Urdu is Hindi here unless it is asked for: the two sound alike, and people who speak Hindi want
    /// Devanagari.
    fn language(&self, memory: &Memory, windows: usize) -> candle_core::Result<String> {
        let mut likely = vec![0f32; self.tok.languages.len()];
        for i in 0..windows {
            let mut m = memory.window(i)?;
            let hidden = self.net.write(&[self.tok.sot], 1, &mut m, &mut |_, _| Ok(()))?;
            let scores = self.net.scores(&hidden, 0)?;
            let own: Vec<f32> = self.tok.languages.iter().map(|l| scores[0][l.1 as usize]).collect();
            let sum = log_sum(&own).unwrap_or(0.0);
            likely.iter_mut().zip(own).for_each(|(all, v)| *all += (v - sum).exp());
        }
        let best = self.tok.languages.get(largest(&likely)).map_or("en", |l| if l.0 == "ur" { "hi" } else { &l.0 });
        Ok(best.to_string())
    }

    /// Write down all windows of `memory`. `heat` above 0 leaves the choice of words partly to chance.
    fn write(&self, memory: &mut Memory, windows: usize, prompt: &[u32], heat: f32, go: &mut dyn FnMut() -> bool) -> candle_core::Result<Option<Vec<Written>>> {
        let eot = self.tok.eot;
        let mut out = vec![Written::default(); windows];
        let hidden = self.net.write(&prompt.repeat(windows), windows, memory, &mut |_, _| Ok(()))?;
        if let Some(ns) = self.tok.no_speech {
            for (w, scores) in out.iter_mut().zip(self.net.scores(&hidden, 0)?) {
                w.silent = log_sum(&scores).map_or(0.0, |sum| (scores[ns as usize] - sum).exp());
            }
        }
        let mut scores = self.net.scores(&hidden, prompt.len() - 1)?;
        let mut done = vec![false; windows];
        let mut sums = vec![0f32; windows];
        let mut dice = 0x9e37_79b9_7f4a_7c15u64;
        let room = self.net.dims.text_ctx - prompt.len() - 1;
        for _ in 0..room {
            if !go() {
                return Ok(None);
            }
            let mut next = vec![eot; windows];
            for i in 0..windows {
                if done[i] {
                    continue;
                }
                let row = &mut scores[i];
                let sum = log_sum(row).unwrap_or(0.0);
                let plain: Vec<f32> = if heat > 0.0 { row.clone() } else { Vec::new() };
                self.never.iter().for_each(|id| row[*id as usize] = f32::NEG_INFINITY);
                if out[i].tokens.is_empty() {
                    row[eot as usize] = f32::NEG_INFINITY;
                    row[220] = f32::NEG_INFINITY;
                }
                let id = if heat > 0.0 { draw(row, heat, &mut dice) } else { largest(row) };
                sums[i] += if heat > 0.0 { plain[id] } else { row[id] } - sum;
                next[i] = id as u32;
                if id as u32 == eot {
                    done[i] = true;
                } else {
                    out[i].tokens.push(id as u32);
                    if let Some(keep) = repeats(&out[i].tokens) {
                        out[i].tokens.truncate(keep);
                        out[i].loops = true;
                        done[i] = true;
                    }
                }
            }
            if done.iter().all(|d| *d) {
                break;
            }
            let hidden = self.net.write(&next, windows, memory, &mut |_, _| Ok(()))?;
            scores = self.net.scores(&hidden, 0)?;
        }
        for (i, w) in out.iter_mut().enumerate() {
            w.full = !done[i];
            w.sure = sums[i] / (w.tokens.len() + 1) as f32;
        }
        Ok(Some(out))
    }

    /// [`Whisper::write`] for all windows of `memory`: together on a graphics chip; on the processor
    /// each on a thread of its own, since one window is too little work to share out token by token.
    fn write_all(&self, memory: &mut Memory, windows: usize, prompt: &[u32], go: &mut dyn FnMut() -> bool) -> candle_core::Result<Option<Vec<Written>>> {
        let pool = candle_core::utils::barrier_pool();
        if self.on_graphics_chip() || pool.n_workers() == 0 {
            return self.write(memory, windows, prompt, 0.0, go);
        }
        let (next, tokens, stop) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
        let out: Mutex<Vec<Option<candle_core::Result<Option<Written>>>>> = Mutex::new((0..windows).map(|_| None).collect());
        let main = pool.n_workers();
        let memory = &*memory;
        let work = |thread: usize| {
            // the thread that hands out the work is not of the pool, where every product runs on the
            // thread that asks for it
            while thread != main {
                let i = next.fetch_add(1, Relaxed);
                if i >= windows {
                    break;
                }
                let mut each = || {
                    tokens.fetch_add(1, Relaxed);
                    !stop.load(Relaxed)
                };
                let written = memory.window(i).and_then(|mut alone| self.write(&mut alone, 1, prompt, 0.0, &mut each));
                out.lock().unwrap_or_else(PoisonError::into_inner)[i] = Some(written.map(|w| w.and_then(|mut w| w.pop())));
            }
        };
        std::thread::scope(|scope| {
            let all = scope.spawn(|| pool.execute(work));
            let mut told = 0;
            while !all.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                let now = tokens.load(Relaxed);
                if !(told..now.max(told + 1)).all(|_| go()) {
                    stop.store(true, Relaxed);
                }
                told = now;
            }
        });
        let out = out.into_inner().unwrap_or_else(PoisonError::into_inner);
        out.into_iter().map(|w| w.unwrap_or(Ok(None))).collect()
    }

    /// The words of `tokens` with their times in samples from the window's start.
    fn words(&self, memory: &Memory, i: usize, prompt: &[u32], tokens: &[u32], samples: usize) -> candle_core::Result<Vec<(String, usize, usize)>> {
        let steps = (samples / (2 * mel::HOP)).clamp(1, self.net.dims.audio_ctx);
        let ids: Vec<u32> = prompt.iter().chain(tokens).copied().chain([self.tok.eot]).collect();
        let mut looked = Vec::new();
        self.net.write(&ids, 1, &mut memory.window(i)?, &mut |layer, qk| {
            for (_, head) in self.heads.iter().filter(|(l, _)| *l == layer) {
                let row = qk.narrow(1, *head, 1)?.narrow(3, 0, steps)?.contiguous()?.squeeze(1)?.squeeze(0)?;
                looked.push(candle_nn::ops::softmax_last_dim(&row)?.to_vec2::<f32>()?);
            }
            Ok(())
        })?;
        // the row of a token is where the decoder looked to write it: the one before its own
        let times = align::times(&looked, prompt.len() - 1, tokens.len());
        let at = |step: usize| (step * 2 * mel::HOP).min(samples);
        Ok(group_words(&self.tok, tokens).into_iter().map(|(text, r)| (text, at(times[r.start].0), at(times[r.end - 1].1))).collect())
    }

    fn run(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        let hinglish = self.id == catalogue::HINGLISH;
        let asked = opts.language.clone().filter(|l| !l.is_empty() && l != "auto");
        // this model was taught to write Hindi as if it were English
        let mut language = if hinglish { Some("en".to_string()) } else { asked };
        if let Some(l) = &language
            && self.tok.language_token(l).is_none()
        {
            return Err(SpeechError::Model(format!("the model does not know the language `{l}`")));
        }
        let mut queue: std::collections::VecDeque<_> = pieces::split(audio, 29 * RATE).into();
        let whole: usize = queue.iter().map(|(a, b)| b - a).sum::<usize>().max(1);
        let batch = if self.on_graphics_chip() { 6 } else { 4 };
        let mut heard = 0usize;
        let mut words: Vec<Word> = Vec::new();
        let say = |samples: f32, progress: ProgressFn| {
            let share = (samples / whole as f32).clamp(0.0, 1.0);
            progress(share * 0.98, &format!("Transcribing {:.0}%", share * 100.0))
        };
        if !say(0.0, progress) {
            return Err(SpeechError::Cancelled);
        }
        while !queue.is_empty() {
            let parts: Vec<(usize, usize)> = (0..batch).filter_map(|_| queue.pop_front()).collect();
            let total: usize = parts.iter().map(|(a, b)| b - a).sum();
            let mut before = 0usize;
            let mut sounds = Vec::new();
            for (a, b) in &parts {
                let mel = self.spectrogram(&audio[*a..*b])?;
                let mut go = |f: f32| say(heard as f32 + HEARING * (before as f32 + f * (b - a) as f32), progress);
                sounds.push(self.net.encode(mel, &mut go).map_err(model)?.ok_or(SpeechError::Cancelled)?);
                before += b - a;
            }
            let mut memory = self.net.listen(&Tensor::cat(&sounds, 0).map_err(model)?).map_err(model)?;
            drop(sounds);
            if language.is_none() {
                language = Some(self.language(&memory, parts.len()).map_err(model)?);
            }
            let spoken = language.as_deref().and_then(|l| self.tok.language_token(l)).unwrap_or(self.tok.sot + 1);
            let prompt = [self.tok.sot, spoken, self.tok.transcribe, self.tok.no_timestamps];
            let mut written = 0f32;
            // together the windows take a step at a time, apart each takes its own
            let steps = if self.on_graphics_chip() { parts.len() as f32 } else { 1.0 };
            let expected = total as f32 / RATE as f32 * 4.0 / steps;
            let mut go = || {
                written += 1.0;
                let share = HEARING + (1.0 - HEARING) * (written / expected).min(1.0);
                say(heard as f32 + share * total as f32, progress)
            };
            let mut texts = self.write_all(&mut memory, parts.len(), &prompt, &mut go).map_err(model)?.ok_or(SpeechError::Cancelled)?;
            let mut again = Vec::new();
            for (i, (a, b)) in parts.iter().enumerate() {
                if texts[i].silent > 0.6 && texts[i].sure < -0.8 {
                    continue;
                }
                // more words than fit: hear it in halves
                if texts[i].full && b - a > 4 * RATE {
                    again.extend(pieces::halve(audio, (*a, *b)));
                    continue;
                }
                for heat in [0.3, 0.7] {
                    if !texts[i].loops && texts[i].sure > -1.0 {
                        break;
                    }
                    let mut alone = memory.window(i).map_err(model)?;
                    let other = self.write(&mut alone, 1, &prompt, heat, &mut go).map_err(model)?.ok_or(SpeechError::Cancelled)?.remove(0);
                    let better = (texts[i].loops && !other.loops) || (texts[i].loops == other.loops && other.sure > texts[i].sure);
                    if better && !other.tokens.is_empty() {
                        texts[i] = other;
                    }
                }
                let said = self.tok.decode(&texts[i].tokens).split_whitespace().count();
                if made_up(&texts[i], said, (b - a) as f32 / RATE as f32) {
                    continue;
                }
                let found = self.words(&memory, i, &prompt, &texts[i].tokens, b - a).map_err(model)?;
                words.extend(found.into_iter().map(|(text, s, e)| Word::new(text, sample_tick((a + s) as i64), sample_tick((a + e) as i64))));
            }
            heard += total - again.iter().map(|(a, b)| b - a).sum::<usize>();
            again.into_iter().rev().for_each(|part| queue.push_front(part));
        }
        let language = if hinglish { crate::HINGLISH.to_string() } else { language.unwrap_or_else(|| "en".into()) };
        words.sort_by_key(|w| w.start);
        let mut t = Transcript { language, source: self.id.clone(), speakers: Vec::new(), words };
        t.normalize();
        shorten(audio, &mut t.words);
        vad::tighten_words(audio, &mut t.words);
        if opts.diarize && !t.words.is_empty() {
            if !progress(0.98, "Labelling speakers") {
                return Err(SpeechError::Cancelled);
            }
            let p = craft_asr::transcribe::diarize::Params { max_speakers: opts.max_speakers, ..Default::default() };
            craft_asr::transcribe::diarize::diarize(audio, &mut t, &p);
        }
        if progress(1.0, "Done") { Ok(t) } else { Err(SpeechError::Cancelled) }
    }
}

impl Transcriber for Whisper {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        self.run(audio, opts, progress)
    }
}

fn largest(row: &[f32]) -> usize {
    row.iter().enumerate().fold((0, f32::NEG_INFINITY), |best, (i, v)| if *v > best.1 { (i, *v) } else { best }).0
}

fn log_sum(row: &[f32]) -> Option<f32> {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    top.is_finite().then(|| top + row.iter().map(|v| (v - top).exp()).sum::<f32>().ln())
}

/// A token by chance, likelier ones more often. The same every time for the same sound.
fn draw(row: &[f32], heat: f32, dice: &mut u64) -> usize {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let weight = |v: f32| ((v - top) / heat).exp();
    *dice ^= *dice << 13;
    *dice ^= *dice >> 7;
    *dice ^= *dice << 17;
    let mut left = (*dice >> 40) as f32 / (1u64 << 24) as f32 * row.iter().map(|v| weight(*v)).sum::<f32>();
    for (i, v) in row.iter().enumerate() {
        left -= weight(*v);
        if left <= 0.0 && v.is_finite() {
            return i;
        }
    }
    largest(row)
}

/// Whether a part's text is what the model writes when it hears music or noise: next to nothing for a
/// long time, a loop with little before it, or words it does not believe in itself.
fn made_up(w: &Written, words: usize, seconds: f32) -> bool {
    let few = (words as f32) < seconds * 0.35;
    w.sure < -1.0 || w.sure < -0.4 && few || w.loops && (words < 4 || w.sure < -0.7)
}

/// A pause belongs to the word before it or after it when all that is known is where the next word
/// begins, and with music under it the level doesn't show it. Nobody takes that long to say a word: it
/// stands at the louder end of its time.
fn shorten(audio: &[f32], words: &mut [Word]) {
    let sample = |t: craft_time::Tick| (t.0 / craft_asr::transcribe::TICKS_PER_SAMPLE).max(0) as usize;
    // steps between samples: voices have more of them than the bass of a song
    let loud = |a: usize, b: usize| {
        let part = audio.get(a.min(audio.len())..b.min(audio.len())).unwrap_or(&[]);
        part.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / part.len().max(1) as f32
    };
    for w in words {
        let longest = seconds_tick(0.35 + 0.09 * w.text.chars().count() as f64);
        if w.end - w.start <= longest {
            continue;
        }
        let (from, to, n) = (sample(w.start), sample(w.end), sample(longest));
        if loud(to - n, to) > loud(from, from + n) * 1.5 {
            w.start = w.end - longest;
        } else {
            w.end = w.start + longest;
        }
    }
}

/// Whether the tokens end in the same few again and again; then how many to keep.
fn repeats(tokens: &[u32]) -> Option<usize> {
    (1..=24).find_map(|n| {
        let times = match n {
            1 => 10,
            2..=10 => 5,
            _ => 4,
        };
        let tail = tokens.len().checked_sub(n * times)?;
        let tail = &tokens[tail..];
        let distinct: HashSet<_> = tail.chunks_exact(n).collect();
        (distinct.len() == 1).then_some(tokens.len() - n * (times - 1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_is_cut_to_one_round() {
        assert_eq!(repeats(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), None);
        let mut tokens = vec![9, 8, 7];
        for _ in 0..5 {
            tokens.extend([1, 2, 3]);
        }
        assert_eq!(repeats(&tokens), Some(6));
        assert_eq!(repeats(&[4; 10]), Some(1));
    }

    #[test]
    fn what_music_makes_the_model_write_is_left_out() {
        let written = |sure, loops| Written { sure, loops, ..Written::default() };
        assert!(made_up(&written(-0.49, false), 2, 21.0), "Thank you.");
        assert!(made_up(&written(-0.92, false), 1, 18.0) && made_up(&written(-2.2, true), 1, 18.0));
        assert!(!made_up(&written(-0.05, false), 60, 25.0) && !made_up(&written(-0.3, false), 2, 1.5));
        assert!(!made_up(&written(-0.46, true), 80, 28.0), "a loop at the end of real speech");
    }

    #[test]
    fn a_word_beside_a_pause_is_not_drawn_out() {
        // a hum all along, a voice from 1 to 1.4 s and from 5 to 5.5 s
        let audio: Vec<f32> = (0..6 * RATE)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let voice = (1.0..1.4).contains(&t) || (5.0..5.5).contains(&t);
                (t * 600.0).sin() * 0.05 + if voice { (t * 9000.0).sin() * 0.1 } else { 0.0 }
            })
            .collect();
        let said = |text: &str, a, b| Word::new(text, seconds_tick(a), seconds_tick(b));
        let near = |t: craft_time::Tick, s: f64| (t - seconds_tick(s)).0.abs() < seconds_tick(0.3).0;
        let mut after = vec![said("friend.", 1.0, 1.4), said("This", 1.4, 5.5)];
        shorten(&audio, &mut after);
        assert!(near(after[1].start, 5.0) && after[1].end == seconds_tick(5.5));
        assert_eq!((after[0].start, after[0].end), (seconds_tick(1.0), seconds_tick(1.4)));
        let mut before = vec![said("you.", 1.0, 5.0), said("This", 5.0, 5.5)];
        shorten(&audio, &mut before);
        assert!(before[0].start == seconds_tick(1.0) && near(before[0].end, 1.5));
    }

    #[test]
    fn chance_prefers_the_likely_and_never_takes_the_impossible() {
        let row = [0.0, f32::NEG_INFINITY, 3.0, 1.0];
        let mut dice = 7;
        let drawn: Vec<usize> = (0..200).map(|_| draw(&row, 0.7, &mut dice)).collect();
        assert!(drawn.iter().filter(|i| **i == 2).count() > 150);
        assert!(!drawn.contains(&1));
    }
}
