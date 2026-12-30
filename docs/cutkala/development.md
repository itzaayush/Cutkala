# Working on Cutkala

This page is for people who want to build Cutkala, change it or measure it. To use the app, see the [README](../../README.md).

- [Build and run](#build-and-run)
- [How it is built](#how-it-is-built)
- [The working loop](#the-working-loop)
- [Measuring speed](#measuring-speed)
- [Measurements so far](#measurements-so-far)
- [Plans and guides](#plans-and-guides)

## Build and run

You need [Rust](https://rustup.rs) 1.95 or later, and Xcode's command line tools on a Mac or Microsoft's C++ Build Tools on Windows.

```bash
git clone https://github.com/itzaayush/Cutkala.git
cd Cutkala
cargo run --release -p filmcraft
```

On a Mac, `bash packaging/macos/cutkala-app.sh` builds `dist/Cutkala.dmg`.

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

## The working loop

Pull, change one thing, test it, commit it, push.

```bash
git pull
cargo test -p filmcraft-gpu -p filmcraft-render     # the crates you changed
git commit -m "feat: draw LUTs on the graphics chip"
git push
```

Commit messages use [Conventional Commits](https://www.conventionalcommits.org): `feat`, `fix`, `perf`, `docs`, `test`, `ci` or `chore`. Every push to `main` is tested and built on an Apple Silicon Mac.

## Measuring speed

Put test clips in a folder and run:

```bash
CUTKALA_SAMPLES=/path/to/clips python tools/perf/playback.py laptop
```

## Measurements so far

Measured on a Windows laptop limited to M2-like processor speed, with 4K footage on a 1080×1920, 30 fps timeline. "On time" is the share of frames shown when they were due. Speed on a real M2 has not been measured.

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

The test clips were made for this purpose, not recorded by a camera. H.265 at 4K60 with a LUT played at 100% in the last three runs on a quiet laptop, and between 62 and 100% while other heavy work ran. H.265 at 4K120 played at 100% in the last three runs, but an earlier one dropped to 19% and the cause was not found.

The method, its limits and the targets for an M2 are in the [product plan](PRD.md#84-phase-0-results-and-filmcraft-analysis).

## Plans and guides

- [Product plan](PRD.md): what Cutkala is for, every feature, the phases and their status, and the cameras it was planned around.
- [MacBook checklist](macbook-checklist.md): the test to run on a real Mac with real footage.
- [Design guide](design.md): colours, spacing and how the interface should behave.
- [Control protocol](../control-protocol.md): how tests and tools drive the app.
