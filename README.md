<p align="center">
  <img src="docs/cutkala/images/banner.svg" alt="Cutkala: smooth 4K editing with LUTs, made for Reels and Stories" width="860">
</p>

<p align="center">
  <a href="https://github.com/itzaayush/Cutkala/actions/workflows/ci.yml"><img src="https://github.com/itzaayush/Cutkala/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <img src="https://img.shields.io/badge/macOS%2011%2B-Apple%20Silicon-111?logo=apple" alt="macOS 11 or later on Apple Silicon">
  <img src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust" alt="Rust 2024">
  <img src="https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-2ea44f" alt="Licence: MIT or Apache-2.0">
  <img src="https://img.shields.io/badge/development-complete-2ea44f" alt="Development complete">
</p>

<p align="center">
  <b>Cutkala</b> is a private, offline video editor for Apple Silicon Macs.<br>
  It turns 4K footage from phones and action cameras into clean vertical videos, with LUTs, layers and a timeline that feels familiar.
</p>

<p align="center">
  <img src="docs/cutkala/images/editor.png" alt="Editing a Reel in Cutkala: clips, Text Studio, timeline and the upright picture" width="860">
</p>

---

> [!NOTE]
> Development is complete: every planned feature is built. The full test on a Mac with real camera footage is still to do, so expect rough edges until then.

## Contents

- [Why Cutkala](#why-cutkala)
- [What works today](#what-works-today)
- [Performance](#performance)
- [Supported cameras](#supported-cameras)
- [Install on a Mac](#install-on-a-mac)
- [Build from source](#build-from-source)
- [Roadmap](#roadmap)
- [How it is built](#how-it-is-built)
- [Development](#development)
- [Credits and licence](#credits-and-licence)

## Why Cutkala

- **Smooth 4K.** Decoding, colour and layers run on the Mac's media and graphics chips, so the processor stays free.
- **LUTs first.** Drop in a `.cube` file, set its strength, and keep editing while it plays.
- **Made for vertical video.** Presets and checks for Instagram Reels and Stories are built in, not bolted on.
- **Titles that move.** Click a style, type your words, and fine-tune anything with sliders.
- **Captions that write themselves.** Your computer listens to the clip and makes moving captions, in English, Hindi and more. The sound never leaves it.
- **360 without another app.** Open a DJI `.OSV` or Insta360 `.insv` file, look around by dragging, and set keyframes.
- **Private.** No account, no cloud and no telemetry. Your footage never leaves your devices.

*Kala* is Hindi for *art*. Cutkala is the art of the cut.

## What works today

| Area | What you can do |
|---|---|
| Reels and Stories | New Reel, Story and YouTube on the start page (or drop clips on it), a Reels workspace with a full-height 9:16 picture, wide clips that fill the frame, Instagram's safe zone on the picture |
| Timeline | Up to 999 video and 999 audio tracks, split, trim, ripple, roll, slip, slide, markers, undo, speed from 10% to 1,000% with the sound's pitch kept |
| Colour | `.cube` and `.3dl` LUTs, a LUT library with previews on your own footage, Lightroom profiles and presets (`.xmp`), a LUT remembered for each camera, natural skin in HDR clips, curves, wheels, selective colour and scopes, all on the graphics chip |
| Formats | H.264, H.265, ProRes, 10-bit, Dolby Vision 8.4, DJI `.LRF` light copies, DJI 360 `.OSV`, Insta360 `.insv` |
| Text Studio | 54 ready-made moving titles, 28 colour themes and themes made from your own colours, 43 modern font families (minimal, elegant, bold, playful, handwritten, tech and Hindi), boldness, underline, opacity, and spacing between letters, words, lines and paragraphs. Text comes in, goes out, keeps moving or lights up word by word, by letter, word or line. Your own styles and themes can be saved |
| Captions | Made from speech on your computer, as moving titles inside the safe zone. English, Hindi, Hinglish and other languages, 1 to 4 words at a time or whole lines, every word correctable, the look of all changed in one click. The speech model (255 MB to 1.5 GB) is downloaded once, after you agree |
| Steady | One click calms a shaky clip: Light, Normal, Strong or Locked |
| Remove Background | Keeps the person over a transparent, blurred or coloured background |
| Beats | Finds the beats of the music, snaps to them, cuts at them, and lays clips so that every cut lands on one |
| 360 | Drag the picture to look around, zoom and roll, five looks from Flat to Tiny planet, view keyframes, Smooth, Horizon level and Locked steadying, following a subject, automatic joining of the two lenses |
| Motion and transitions | Move, scale and turn a clip by dragging it, keyframes with one-click easing, one-click cross dissolve and dip to black, blend modes |
| Sound | Volume, fade handles on clips, music lowered under speech in one step, level meters that remember clipping |
| Look | Dark, light or automatic, six accent colours or your own, calm movement that can be reduced |
| Safety | At most a few seconds of work lost after a crash, one size limit for all caches (20 GB unless you change it), a warning before the disk is full |
| Export | H.264, H.265 and ProRes, on the graphics chip and hardware encoder by default, in standard colour or HDR (HLG and HDR10). One click for a Reel, Reel Max, Story or YouTube 4K: long Stories are trimmed or split, and every finished file is checked against Instagram's limits |

## Performance

Measured on a Windows laptop limited to M2-like processor speed, with 4K footage on a 1080×1920, 30 fps timeline. "On time" is the share of frames shown when they were due.

| Test | FilmCraft 0.21.1 | Cutkala |
|---|---|---|
| 4K60 with a LUT | 3% on time | 100% |
| 4K60 HDR phone clip with a LUT | 3% on time | 91 to 99% |
| Three 4K layers with LUTs | 3% on time | 99 to 100% |
| 4K120 with a LUT | Not measured | 100% |
| 4K60 with a LUT, curves, wheels and selective colour | Not measured | 100% |
| 4K60 with a LUT and moving titles | Not measured | 94 to 100% |
| Jumping in a 4K60 clip: first picture, then the exact frame (95% of jumps) | Not measured | 26 ms, then 265 ms |
| 5-second Reel export with a LUT | 67 s | 3.3 s |
| 5-second Reel export, three layers with LUTs | Not measured | 6.3 s |
| 11-second Reel export with a LUT and two moving titles, all processor cores | Not measured | 6.3 s, in HDR 6.5 s |

The test clips were made for this purpose, not recorded by the cameras below. H.265 at 4K60 with a LUT played at 100% in the last three runs on a quiet laptop, and between 62 and 100% while other heavy work ran. H.265 at 4K120 played at 100% in the last three runs, but an earlier one dropped to 19% and the cause was not found. Speed on a real M2 has not been measured.

The method, its limits and the targets for an M2 are in the [product plan](docs/cutkala/PRD.md#84-phase-0-results-and-filmcraft-analysis). To repeat the tests, see [Development](#development).

## Supported cameras

| Camera | Modes |
|---|---|
| vivo X200 Pro | 4K60 in Dolby Vision or H.265 |
| DJI Osmo Action 6 | 4K60 and 4K120, normal colour or D-Log M (detected from the file) |
| DJI Osmo 360 | 360 video (`.OSV` with its `.LRF` copy) and flat video. Tested with generated files only, not yet with a real recording |
| Insta360 X series | `.insv` 360 video, with `.lrv` as its light copy. Tested with a real X5 recording; other models with generated or relabelled files only |

Other cameras that record H.264, H.265 or ProRes work too.

## Install on a Mac

1. Open the latest green run on the [Actions page](https://github.com/itzaayush/Cutkala/actions/workflows/ci.yml?query=is%3Asuccess) and download `Cutkala-macOS-Apple-Silicon`. GitHub asks you to sign in first.
2. Unzip it, open `Cutkala.dmg` and drag Cutkala to Applications.
3. Open Cutkala. macOS blocks it the first time, because the app has no Apple developer signature. Go to **System Settings → Privacy & Security** and choose **Open Anyway**.

## Build from source

You need [Rust](https://rustup.rs) 1.95 or later, and Xcode's command line tools on a Mac or Microsoft's C++ Build Tools on Windows.

```bash
git clone https://github.com/itzaayush/Cutkala.git
cd Cutkala
cargo run --release -p filmcraft
```

On a Mac, `bash packaging/macos/cutkala-app.sh` builds `dist/Cutkala.dmg`.

## Roadmap

| Phase | Goal | Status |
|---|---|---|
| 0 | Measure and choose the base | Done |
| 1 | Smooth 4K with LUTs | Built, to be tested on the MacBook |
| 2 | Simple Reels workspace | Built, to be tested on the MacBook |
| 3 | Instagram export | Built, to be tested on the MacBook |
| 4 | Text, motion and audio, with the Text Studio | Built, to be tested on the MacBook |
| 5 | Advanced colour and reliability | Built, to be tested on the MacBook |
| 6 | Full test, then version 1 | Next, on the MacBook with real footage |
| 7 and 8 | DJI 360 reframing and stitching | Built, needs a real Osmo 360 recording to confirm |
| 9 | Captions, Steady, Remove Background, beats, HDR, Insta360, and the redesign | Built, to be tested on the MacBook |

Details are in the [product plan](docs/cutkala/PRD.md), the [MacBook checklist](docs/cutkala/macbook-checklist.md) and the [Phase 1 plan](docs/cutkala/plans/2026-12-27-phase-1-smooth-4k.md).

## How it is built

```text
clip file ──► hardware decoder ──► picture stays on the graphics chip ──► one colour pass ──► screen
              VideoToolbox (Mac)   no copying through the processor        LUTs, layers        or encoder
              NVDEC (Windows)
```

| Folder | What is inside |
|---|---|
| `apps/filmcraft` | The desktop app, built as `cutkala` |
| `crates/engine` | Projects, commands, undo, import and export jobs |
| `crates/render`, `crates/gpu` | What to draw for each frame, and the shaders that draw it |
| `crates/text` | Fonts, letter shapes and layout |
| `crates/sphere` | 360 maths: lenses, steadying, joining and following |
| `crates/platform` | Apple, NVIDIA and Windows decoders and encoders |
| `crates/ui-egui` | The interface |
| `tools/perf` | Repeatable playback and export measurements |
| `docs/cutkala` | Product plan, design guide and MacBook checklist |

Crates keep FilmCraft's internal names, so improvements can move in both directions.

## Development

Work follows one small loop: pull, change one thing, test it, commit it, push.

```bash
git pull
cargo test -p filmcraft-gpu -p filmcraft-render     # the crates you changed
git commit -m "feat: draw LUTs on the graphics chip"
git push
```

Commit messages use [Conventional Commits](https://www.conventionalcommits.org): `feat`, `fix`, `perf`, `docs`, `test`, `ci` or `chore`. Every push to `main` is tested and built on an Apple Silicon Mac.

To measure playback, put test clips in a folder and run:

```bash
CUTKALA_SAMPLES=/path/to/clips python tools/perf/playback.py laptop
```

## Credits and licence

Cutkala is a modified version of [FilmCraft](https://github.com/storytold/filmcraft) 0.21.1 by the ArtCraft Team and the FilmCraft contributors. It is not affiliated with or endorsed by them. Changes adapted from open FilmCraft proposals name their authors in the commit message. The 360 file format and lens model follow [OpenOSV](https://github.com/Kemerd/OpenOSV) by Kemerd (Apache 2.0).

Licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. Fonts and other third-party material are listed in [NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md).
