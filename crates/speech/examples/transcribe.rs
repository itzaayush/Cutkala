//! `cargo run --release -p filmcraft-speech --features candle --example transcribe -- <models dir> <model> <mono 16 kHz WAV> [language]`:
//! the words with their times, and how fast it was.

use craft_asr::transcribe::{Options, Transcriber as _, seconds_tick};

fn samples(path: &str) -> Vec<f32> {
    let data = std::fs::read(path).unwrap_or_default();
    let start = data.windows(4).position(|w| w == b"data").map_or(data.len(), |p| p + 8);
    data[start..].chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, model, wav, rest @ ..] = args.as_slice() else {
        eprintln!("transcribe <models dir> <model> <mono 16 kHz WAV> [language] [cpu]");
        return;
    };
    let audio = samples(wav);
    let info = filmcraft_speech::catalogue::own(model).expect("a model of the catalogue");
    let clock = std::time::Instant::now();
    let whisper = filmcraft_speech::engine::Whisper::load(&std::path::Path::new(dir).join(info.id), info).expect("load");
    let loaded = clock.elapsed().as_secs_f64();
    let opts = Options { language: rest.first().filter(|l| *l != "auto").cloned(), diarize: false, max_speakers: 1 };
    let clock = std::time::Instant::now();
    let t = whisper.transcribe(&audio, &opts, &mut |_, _| true).expect("transcribe");
    let took = clock.elapsed().as_secs_f64();
    let second = seconds_tick(1.0).0 as f64;
    for w in &t.words {
        println!("{:8.3} {:8.3}  {}", w.start.0 as f64 / second, w.end.0 as f64 / second, w.text);
    }
    let length = audio.len() as f64 / 16_000.0;
    println!("{}", t.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
    println!(
        "{} | {} | gpu {} | loaded in {loaded:.1} s | {length:.1} s of sound in {took:.1} s | {:.3}",
        t.source,
        t.language,
        whisper.on_graphics_chip(),
        took / length
    );
}
