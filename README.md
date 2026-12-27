<p align="center">
  <img src="docs/cutkala/images/banner.svg" alt="Cutkala: smooth 4K editing with LUTs, made for Reels and Stories" width="860">
</p>

<p align="center">
  <a href="https://github.com/itzaayush/Cutkala/actions/workflows/ci.yml"><img src="https://github.com/itzaayush/Cutkala/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <img src="https://img.shields.io/badge/macOS%2011%2B-Apple%20Silicon-111?logo=apple" alt="macOS 11 or later on Apple Silicon">
  <img src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust" alt="Rust 2024">
  <img src="https://img.shields.io/badge/licence-MIT%20or%20Apache--2.0-2ea44f" alt="Licence: MIT or Apache-2.0">
  <img src="https://img.shields.io/badge/status-Phase%204%20in%20progress-f59e0b" alt="Status: Phase 4 in progress">
</p>

<p align="center">
  <b>Cutkala</b> is a private, offline video editor for Apple Silicon Macs.<br>
  It turns 4K footage from phones and action cameras into clean vertical videos, with LUTs, layers and a timeline that feels familiar.
</p>

---

> [!NOTE]
> Cutkala is in early development. You can edit and export with it today, but expect rough edges until version 1.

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
- **Private.** No account, no cloud and no telemetry. Your footage never leaves your devices.

*Kala* is Hindi for *art*. Cutkala is the art of the cut.

## What works today

| Area | Today | Coming |
|---|---|---|
| Reels and Stories | New Reel and New Story on the start page, a Reels workspace with a full-height 9:16 picture, wide clips that fill the frame, Instagram's safe zone on the picture | |
| Timeline | Up to 999 video and 999 audio tracks, split, trim, ripple, roll, slip, slide, markers, undo | |
| Colour | `.cube` and `.3dl` LUTs, a LUT library with previews on your own footage, Lightroom profiles and presets (`.xmp`), a LUT remembered for each camera, natural skin in HDR clips, curves, wheels, scopes | |
| Formats | H.264, H.265, ProRes, 10-bit, Dolby Vision 8.4, DJI `.LRF` light copies | DJI 360 `.OSV` |
| Titles and motion | Text typed on the picture, move, scale and turn a clip by dragging it, keyframes, transitions, blend modes, a hint when Instagram would cover a title | |
| Export | H.264, H.265 and ProRes, on the graphics chip and hardware encoder by default. One click for a Reel, Reel Max or Story: long Stories are trimmed or split, and every finished file is checked against Instagram's limits | |

## Performance

Measured on a Windows laptop limited to M2-like processor speed, with 4K footage on a 1080×1920, 30 fps timeline. "On time" is the share of frames shown when they were due.

| Test | FilmCraft 0.21.1 | Cutkala |
|---|---|---|
| 4K60 with a LUT | 3% on time | 100% |
| 4K60 HDR phone clip with a LUT | 3% on time | 91 to 99% |
| Three 4K layers with LUTs | 3% on time | 99 to 100% |
| 4K120 with a LUT | Not measured | 100% |
| 5-second Reel export with a LUT | 67 s | 3.3 s |
| 5-second Reel export, three layers with LUTs | Not measured | 6.3 s |

The test clips were made for this purpose, not recorded by the cameras below. H.265 at 4K120 played at 99% in most runs, but one run dropped to 19% and the cause is not known yet. Speed on a real M2 has not been measured.

The method, its limits and the targets for an M2 are in the [product plan](docs/cutkala/PRD.md#84-phase-0-results-and-filmcraft-analysis). To repeat the tests, see [Development](#development).

## Supported cameras

| Camera | Modes |
|---|---|
| vivo X200 Pro | 4K60 in Dolby Vision or H.265 |
| DJI Osmo Action 6 | 4K60 and 4K120, normal colour or D-Log M (detected from the file) |
| DJI Osmo 360 | Flat video today, 360 reframing after version 1 |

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
| 4 | Text, motion and audio | Mostly there, in progress |
| 5 | Advanced colour and reliability | Planned |
| 6 | Full test, then version 1 | Planned |
| 7 and 8 | DJI 360 reframing and stitching | After version 1 |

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
| `crates/platform` | Apple, NVIDIA and Windows decoders and encoders |
| `crates/ui-egui` | The interface |
| `tools/perf` | Repeatable playback and export measurements |
| `docs/cutkala` | Product plan and phase plans |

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

Cutkala is a modified version of [FilmCraft](https://github.com/storytold/filmcraft) 0.21.1 by the ArtCraft Team and the FilmCraft contributors. It is not affiliated with or endorsed by them. Changes adapted from open FilmCraft proposals name their authors in the commit message.

Licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option. Fonts and other third-party material are listed in [NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md).
