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

On Windows, `pwsh packaging/windows/package.ps1` builds `dist/Cutkala-Setup.exe` and `dist/Cutkala-Portable.zip`. It needs [Inno Setup](https://jrsoftware.org/isdl.php) 6.3 or later. The app links the C runtime statically, so the installer brings nothing else along. Every push to `main` builds all three on GitHub.

### Android

`bash packaging/android/build.sh device` builds `dist/Cutkala.apk` on Linux or a Mac. It needs the Android SDK with NDK r27 or later, JDK 17, Gradle 8.13 to 9.5, and `rustup target add aarch64-linux-android`. To check only the Rust code, also on Windows, set `ANDROID_NDK_ROOT`, run `. tools/android/env.ps1` and then:

```powershell
cargo check --target aarch64-linux-android -p cutkala-android
```

GitHub builds the `.apk` for every push to `main` or `android`, starts a second build of it in an emulator, opens a project, swipes, exports a video and reads it back (`tools/android/emulator_test.py`). Pictures of the emulator's screen go to the branch `emulator-pictures`. The emulator has no graphics chip, so it says nothing about speed.

To try the finger gestures and the phone layout on a computer, start Cutkala with `CUTKALA_TOUCH=1` and make the window narrow.

An update installs over the app only when both are signed with the same key. The workflow takes it from two repository secrets: `CUTKALA_KEYSTORE`, a `.jks` file in Base64 with a key named `cutkala`, and `CUTKALA_KEYSTORE_PASSWORD`. Without them every build has a new key.

### The download page

When the CI and Android workflows have both finished for a commit of `main`, `.github/workflows/release.yml` puts their files on a new [release](https://github.com/itzaayush/Cutkala/releases/latest).

## How it is built

```text
clip file ──► hardware decoder ──► picture stays on the graphics chip ──► one colour pass ──► screen
              VideoToolbox (Mac)   no copying through the processor        LUTs, layers        or encoder
              NVDEC (Windows)
              MediaCodec (Android), copied through memory
```

A Windows PC without an NVIDIA card decodes with Media Foundation instead (`crates/platform/src/media_foundation.rs`). Its pictures are copied from the graphics chip into memory and uploaded again, which is the slow part. `CUTKALA_DECODER=system` makes a PC with an NVIDIA card take that route too, for testing.

| Folder | What is inside |
|---|---|
| `apps/filmcraft` | The desktop app, built as `cutkala` |
| `apps/cutkala-android`, `packaging/android` | The Android app: its Rust side, and its Kotlin side with the build |
| `crates/engine` | Projects, commands, undo, import and export jobs |
| `crates/render`, `crates/gpu` | What to draw for each frame, and the shaders that draw it |
| `crates/text` | Fonts, letter shapes and layout |
| `crates/sphere` | 360 maths: lenses, steadying, joining and following |
| `crates/platform` | Apple, NVIDIA, Windows and Android decoders and encoders |
| `crates/ui-egui` | The interface, with touch and the phone layout in `src/touch` |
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

### On Windows, at the laptop's full speed

Measured on 30 December 2026 on the Windows laptop without limiting its processor, with generated 4K60 clips on a 1080×1920, 30 fps timeline. The second column renders on the laptop's built-in Intel UHD chip and leaves NVIDIA's decoder out (`python tools/perf/playback.py builtin`), which is how a PC without an NVIDIA card works.

| Test | NVIDIA RTX | Built-in Intel UHD |
|---|---|---|
| H.264 | 100% on time | 99 to 100% |
| H.264 with a LUT, preview at 1/2 | 100% | 95% (33% before the change below) |
| H.264 with a LUT, preview at Full | 100% | 59 to 60% (3% before) |
| H.265 with a LUT | 100% | 36 to 43%, decoded by the processor |
| H.265 10-bit with a LUT | 100% | Not measured again (under 1% before) |
| Jump to the exact frame, H.264 with a LUT (median) | 144 ms | 333 to 375 ms |

What is known about the second column:

- Inside the app, copying a decoded picture into memory waited 8 to 16 ms, where the same copy takes 1.5 ms in a process without a window. Display sync, the timer resolution, the rendering chip and polling were ruled out; the cause was not found. The copy is now started when a picture is decoded and read two pictures later, which brought the wait down to about 7 ms and gave the numbers above.
- Windows offered no H.265 decoder to the app on this laptop, so H.265 fell back to the processor. Microsoft's HEVC Video Extensions should provide one, and FilmCraft's own notes measured it, but it could not be tried here.
- AMD graphics have not been measured.
- The next step for these PCs is to hand the decoder's picture to the renderer without the copy, as the NVIDIA and Mac routes do.

## Plans and guides

- [Product plan](PRD.md): what Cutkala is for, every feature, the phases and their status, and the cameras it was planned around.
- [MacBook checklist](macbook-checklist.md): the test to run on a real Mac with real footage.
- [Design guide](design.md): colours, spacing and how the interface should behave.
- [Control protocol](../control-protocol.md): how tests and tools drive the app.
