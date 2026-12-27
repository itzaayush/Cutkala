# Phase 1: Smooth 4K with LUTs. Implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cutkala plays 4K60 and 4K120 phone and DJI clips with LUTs smoothly on an M2, and exports them fast.

**Architecture:** Keep FilmCraft's timeline, engine and scheduler. Remove its two slow steps, LUTs on the processor and copying every decoded frame, then measure again before touching the scheduler. Open FilmCraft proposals are adapted where they fit, with credit in the commit message.

**Tech stack:** Rust 2024, wgpu, WGSL, egui, Apple VideoToolbox, NVIDIA NVDEC on Windows, GitHub Actions.

**Spec:** [PRD](../PRD.md), sections 4, 7.3, 8.3, 8.4 and 9.5, stories GH-003, 005, 006, 011 to 014, 018, 019, 023 and 025 to 027.

## Global constraints

- Crate names stay `filmcraft-*`, so upstream fixes still apply. Everything a person can see says Cutkala.
- FilmCraft's licences, `NOTICE` and `ATTRIBUTION.md` stay. The ArtCraft name and logos appear only in legal notices.
- The app makes no outgoing connections on its own.
- Preview and export match within 1 level out of 255 before dithering and compression.
- `unsafe` code only in `crates/platform`, each block with a `// SAFETY:` comment.
- Quick checks only: the tests of the crates a task changed, plus the scenarios it names.
- One commit per finished change (Conventional Commits). Pull before starting, push after each task, keep `main` building.

## Review focus

1. A LUT combined with other colour controls, or a very large LUT: the picture matches the processor version and never skips the LUT silently.
2. A graphics device lost while frames live on it: playback continues from the processor path.
3. H.265 with cropped sizes (2176-line pictures) or 10-bit colour: no green edge, no shifted colour.
4. A phone clip with uneven frame timing: sound and picture end together.
5. A project saved by FilmCraft (`.fcproj`): it opens, and saving offers Cutkala's own format.

## Tasks

### Task 1: Repository foundation

- [x] Commit the unmodified FilmCraft 0.21.1 source (`4ef95a7`) without its trademarked brand files and automation.
- [x] Add the README, the PRD, this plan, and the Phase 0 test scripts as `tools/perf`.
- [x] Add CI: every push to `main` tests the platform, gpu, frame and color crates on an Apple Silicon Mac, then builds `Cutkala.app` as a download.
- [ ] Check: `cargo check -p filmcraft` passes on Windows, and the push shows the right author.

### Task 2: Rename to Cutkala

**Interfaces:** Produces `os_window::APP_ID = "io.github.itzaayush.cutkala"`, `os_window::name() == "Cutkala"`, the binary `cutkala` and the project extension `cutkala`.

- [x] Test `the_app_never_calls_itself_filmcraft` (`crates/ui-egui/src/i18n/tests.rs`): no interface text, in any language, contains "FilmCraft", "ArtCraft" or ".fcproj", except the credits line "Based on FilmCraft". Expect failure.
- [x] Test `a_filmcraft_project_opens_and_saves_as_cutkala` (`crates/engine`). Expect failure.
- [x] Rename visible text (English keys and translations together), ids, data folders, binary and macOS bundle. Remove the ArtCraft links and logo, and never start the updater. Add our own icon.
- [ ] Check: both tests pass, and a screenshot of the running app shows the new name.

### Task 3: LUTs on the graphics chip

**Source:** FilmCraft proposal #3253 by zsoli69.

- [x] Apply it, resolve the conflict in `crates/ui-egui/src/app/gpu.rs`, and run its tests `lumetri_luts_match_cpu`, `lumetri_lut_op_matches_fn_lumetri` and `lumetri_luts_plan_as_gpu_effects`. Expect pass.
- [ ] Check on M2-like cores: "4K60 LUT" and "HDR phone LUT" at 99% on time or better, and a 5-second export with a LUT in under 10 seconds.

### Task 4: H.265 in hardware on Windows

**Source:** FilmCraft proposal #5022 by ArchersIntel.

- [x] Apply it, resolve the three conflicts, and run `cargo test -p filmcraft-platform nvdec`. Expect pass.
- [ ] Check: both H.265 test clips use hardware frames only, and 4K60 plays at 99% on time or better.

### Task 5: Frames without copying on the Mac

**Source:** the Metal import of FilmCraft proposal #6320 by prajwal-395, fitted to the existing resident-picture route.

**Interfaces:** `Nv12Surface` gains `bits() -> u32` (default 8) and `planes() -> Result<PixelData, String>` (default: the 8-bit `download`). `Nv12Textures` gains `bits: u32`. `metal_surface::install(&wgpu::Device) -> Option<Arc<AtomicBool>>` is called where `nvdec::vulkan::install` is called today.

- [ ] Test `ten_bit_resident_planes_match_planar_yuv` (`crates/gpu`): R16 and RG16 textures with high-bit codes draw the same pixels as the planar 10-bit picture. Expect failure, then implement.
- [ ] Test (macOS) `a_picture_kept_on_the_gpu_reads_back_as_the_copied_picture`, 8-bit and 10-bit H.265. Expect failure, then implement `metal_surface.rs` and the VideoToolbox branch, with `MAX_IN_FLIGHT` raised from 2 to 4.
- [ ] Check: macOS CI passes. A test that skips for lack of a hardware decoder goes on the MacBook checklist.

### Task 6: Frame memory for 16 GB Macs

**Interfaces:** `default_frame_budget_for_ram(total_bytes: u64) -> usize` returns 3 GiB from 14 GiB of memory, 1.5 GiB from 7 GiB, else 1 GiB. `clamp_frame_budgets` lets one clip use up to half of the total.

- [ ] Update the unit tests to those values. Expect failure, then read total memory on macOS (`hw.memsize`) and Windows (`GlobalMemoryStatusEx`).
- [ ] Check: memory during "3 layers LUT" stays under 6 GB.

### Task 7: Measure, then fix pacing and scrubbing

- [ ] Measure "4K60 LUT", "4K120 LUT", "3 layers LUT" and scrubbing on M2-like cores.
- [ ] If the decoder has no time to spare, keep the scheduler and record the limit, because Task 5 removes the copy on the Mac. If it has time to spare and frames are still late, fix that stage, with a test that reproduces it.
- [ ] If the first picture after a jump takes more than 50 ms, show the nearest cached timeline thumbnail until the exact frame arrives.

### Task 8: Natural skin in HDR clips

**Interfaces:** `soften_highlight_chroma(rgb: [f32; 3]) -> [f32; 3]` in `crates/color/src/transform.rs`, used when HDR becomes standard colour, with the same maths in `composite.wgsl`.

- [ ] Test `warm_skin_keeps_its_hue_as_it_gets_brighter`: HLG skin patches one to three stops over reference change hue by at most 5 degrees and lose colour smoothly. Expect failure, then implement.
- [ ] Check: the GPU-against-processor tests pass, and stills of the Dolby Vision sample look right.

### Task 9: Light copies from DJI cameras

- [ ] Apply FilmCraft proposal #5456 by Yeetjof, resolve the three conflicts, and run its tests. Expect pass.

### Task 10: DJI colour help

**Interfaces:** engine command `media.cameraInfo` returns `{maker, model, colourMode}`, with `null` for what the file does not say.

- [ ] Test with a generated MP4 that carries DJI tags. Expect failure, then implement.
- [ ] For a DJI clip without a known colour mode, offer "D-Log M" or "Normal" once per camera and remember the answer. D-Log M applies the LUT picked for that camera. Reading the mode from the file waits for a real Action 6 clip.

### Task 11: Lightroom looks

**Interfaces:** `filmcraft_color::xmp_look::parse(xmp: &str) -> Result<XmpLook, XmpError>`: a 3D LUT with its colour space, or slider values.

- [ ] Tests: a profile written by the test's own encoder comes back within 1 of 65,535, a preset gives its sliders and the names it could not map, and a damaged file gives the reason. Expect failure.
- [ ] Implement from Adobe's published DNG specification, and add `.xmp` to the LUT import dialog.

### Task 12: Fast exports by default

- [ ] Test: a new export starts with hardware encoding and GPU rendering on, and saved settings with them off stay off. Expect failure, then change the defaults in `crates/export`.
- [ ] Check: a 5-second Reel with a LUT exports in under 10 seconds with default settings.

### Task 13: Finish Phase 1

- [ ] Run all `tools/perf` scenarios once and put the results in the README.
- [ ] Confirm that CI offers a `Cutkala.app` download, and write the short MacBook checklist.
