# PRD: Cutkala

## 1. Product overview

### 1.1 Document title and version

- PRD: Cutkala
- Version: 0.5. Sections 1 to 10 were approved on 27 December 2026 and updated as each phase was built. The Android edition has its own document, [PRD: Cutkala for Android](PRD-android.md)
- New since 0.4: the Windows release (Phase 10), and the plan for Android
- New since 0.3: the name Cutkala, a public GitHub repository with automatic Mac builds, and playback fixes in order of measured effect

### 1.2 Product summary

Cutkala is a personal video editor for an M2 MacBook with 16 GB of memory and 256 GB of storage. It follows the conventions you know from Premiere Pro: a timeline, stacked layers, trimming, LUTs, colour and keyframes. Everything runs on the Mac, with no cloud, account or hosting.

Since 30 December 2026 it is also released for Windows PCs (Phase 10).

An Android edition for tablets and phones is in development ([its own PRD](PRD-android.md)).

Its main job is turning 4K footage from a phone and an action camera into the cleanest possible file for an Instagram Reel or Story. It also reframes 360 footage from the DJI Osmo 360.

Cutkala is built on FilmCraft, an open-source editor. We keep its timeline, replace its slow playback engine, simplify its workspace and add what it lacks. Features are built one at a time, grouped into phases. Each phase gets a quick check, and the full test comes when version 1 is complete.

## 2. Goals

### 2.1 Business goals

- Replace Premiere Pro for personal Reels and Stories, and DJI Studio once the 360 update is done.
- Own the app fully, using only code that is free to modify.
- Have a working build at the end of every phase.

### 2.2 User goals

- Play and scrub 4K60 and 4K120 footage with a LUT applied, without visible stutter.
- Import a LUT or Lightroom look once and reuse it on any clip.
- Stack video, text and audio layers freely.
- Export for Instagram in one click, with proof that the file meets its limits.
- Keep each edit in a single project file.
- Work comfortably within 256 GB of storage.
- After the 360 update: reframe 360 footage with smooth keyframed moves and a seam that is hard to see.

### 2.3 Non-goals

- Cloud features, accounts or collaboration.
- Intel Macs.
- Windows on Arm, and Windows PCs with AMD graphics until one can be tested. Windows itself became a release target on 30 December 2026 (Phase 10).
- Opening Premiere, DJI Studio or Insta360 project files.
- Exporting full 360 video for headsets or YouTube in version 1.
- Writing Dolby Vision metadata, or direct posting to Instagram, in version 1.
- Third-party plugins or 3D.
- Copying code, icons, names or artwork from Adobe, DJI or Insta360.

## 3. User personas

### 3.1 Key user types

- Solo creator who shoots, edits and posts their own videos.

### 3.2 Basic persona details

- **Solo creator**: Shoots on a vivo X200 Pro (in Dolby Vision or H.265), a DJI Osmo Action 6 and a DJI Osmo 360, edits on an M2 MacBook, grades with LUTs and posts to Instagram. Wants professional results without professional complexity.

### 3.3 Role-based access

- **Owner**: Full access. There are no accounts or other roles.

## 4. Functional requirements

- **Project file** (Priority: High)

  - One format (`.cutkala`), holding the timeline, settings and LUTs, with links to the original media.
  - Autosave, crash recovery and relinking of moved files.
  - Original footage is never changed.

- **Import and media library** (Priority: High)

  - MP4 and MOV (H.264, H.265 and ProRes, including 10-bit), WAV, MP3, AAC, PNG and JPEG. DJI `.OSV` follows in the 360 update.
  - Phone clips with uneven frame timing stay in sync.
  - Camera, colour mode and frame rate detected and shown on each clip.
  - A camera's own light copy (`.LRF`) attached automatically as the editing proxy.
  - Thumbnails, hover to scrub, sort and search.

- **Timeline and layers** (Priority: High)

  - Multiple video and audio tracks with lock, hide and mute.
  - Split, trim, ripple, roll, slip, slide, speed change, snapping and markers.

- **Viewer** (Priority: High)

  - J/K/L playback, frame stepping and full screen.
  - Preview quality of Auto, Full, Half or Quarter.
  - Move, scale and rotate directly on the picture, with a safe-zone overlay.

- **LUTs and colour** (Priority: High)

  - Import of `.cube`, `.3dl`, Lightroom profiles (`.xmp`) that contain a LUT, and a `.zip` of any of these.
  - Import of Lightroom presets (`.xmp`, `.lrtemplate`) as approximate starting points, because they hold slider positions rather than a LUT.
  - A reusable library with live previews on your own footage.
  - One camera LUT and one creative LUT per clip, with adjustable strength.
  - Exposure, contrast, highlights, shadows, temperature, tint and saturation.
  - Dolby Vision and other HDR clips converted to natural-looking standard colour automatically.

- **4K performance** (Priority: High)

  - Hardware decoding, with colour and layering done on the graphics chip (GPU).
  - While scrubbing, a picture at once, followed by the exact frame.
  - Background proxies (smaller stand-in copies) when a camera has not made its own.

- **Instagram export** (Priority: High)

  - One-click Reel and Story presets, using the settings in 4.1.
  - A check of every finished file against Instagram's limits.

- **Text, motion and transitions** (Priority: Medium)

  - Titles, keyframes with easing, blend modes, cross dissolve and dip to black.
  - The Text Studio in section 4.4: styles, colour themes, modern fonts and animated text.

- **Audio** (Priority: Medium)

  - Volume, fades, waveforms, level meters and music ducking.

- **Advanced colour** (Priority: Medium)

  - Curves, colour wheels, selective colour, scopes and adjustment layers.

- **360 editing** (Priority: Medium)

  - Everything in section 4.3, shown only when a 360 clip is selected.

- **Creator tools** (Priority: Medium, moved up by you on 29 December 2026)

  - Captions made from speech on the computer, one-click steadying of flat clips, beat markers and cuts on the beat, background removal, HDR export (HLG and HDR10) and Insta360 `.insv` files.

- **Own design** (Priority: High, added by you on 29 December 2026)

  - One modern look for the whole app, dark and light, described in the [design guide](design.md).

### 4.1 Instagram export settings

| Setting | Reel | Story |
|---|---|---|
| Frame size | 1080×1920, with 1440×2560 as a "Max" option | 1080×1920 |
| File | MP4, index at the start, no edit lists (the first 21 ms of sound fades in) | Same |
| Video codec | H.264 High (H.265 for Max) | H.264 High |
| Picture format | Progressive, closed GOP, 4:2:0, Rec.709 | Same |
| Frame rate | 30 fps default, 23 to 60 allowed, warning below 30 | Same |
| Video bitrate | 20 Mbps average, 25 Mbps peak | Same, lowered to fit the size limit |
| Audio | AAC stereo, 48 kHz, 128 kbps, −14 LUFS, peaks at most −1 dBTP | Same |
| Length | 3 seconds to 15 minutes | 3 to 60 seconds |
| File size limit | 300 MB | 100 MB |

- The limits come from [Meta's publishing specification](https://developers.facebook.com/docs/instagram-platform/instagram-graph-api/reference/ig-user/media). The 30 fps minimum comes from [Instagram Help](https://www.facebook.com/help/instagram/1038071743007909). The 20 Mbps average is a design choice.
- Bitrate rule: the lower of 20 Mbps and (0.97 × size limit in megabits ÷ seconds − audio bitrate). A 60-second Story gets about 12.8 Mbps. A Reel keeps 20 Mbps up to about 1 minute 55 seconds.
- [Meta's Reels ad guide](https://www.facebook.com/business/ads-guide/update/video/instagram-reels) recommends 1440×2560, but no official source found says it helps normal Reels. Phase 3 tests both sizes on your account.
- Instagram [re-encodes uploads](https://engineering.fb.com/2025/11/17/ios/enhancing-hdr-on-instagram-for-ios-with-dolby-vision/), so no export setting reaches viewers untouched. Turning on "Upload at highest quality" under Media quality in the Instagram app also matters.

### 4.2 Camera support

| Camera | What it records | What Cutkala does | Best choice for a Reel |
|---|---|---|---|
| vivo X200 Pro, Dolby Vision mode | 4K60 Dolby Vision | Uses the HDR picture, converts it to standard colour and keeps skin natural | 4K60, held upright |
| vivo X200 Pro, H.265 mode | 4K H.265 (also called HEVC) without Dolby Vision | Reads the colour type, 8 or 10-bit depth and frame timing from the file. Standard colour is left as it is | 4K60, held upright. The least work, because no HDR conversion is needed |
| DJI Osmo Action 6 | 4K60 and 4K120 H.265, up to 120 Mbps, with an `.LRF` copy | Detects D-Log M, offers DJI's LUT and edits on the light copy | 9:16 mode at 4K60, or 4K120 for slow motion |
| DJI Osmo 360, panoramic mode (360 update) | `.OSV` at 8K up to 50 fps, 6K up to 60 fps or 4K at 100 fps, with an `.LRF` copy | Stitches, steadies and reframes | 8K30, or 4K100 only for slow motion |
| DJI Osmo 360, single-lens mode | 5K up to 60 fps, 4K up to 120 fps | Treats it as normal flat video | Not for reframing |

- A 16:9 4K clip cropped to vertical leaves 1215×2160. That covers a 1080×1920 Reel but not the 1440×2560 option. The Action 6 also [records 9:16 directly](https://www.dji.com/osmo-action-6/specs) at 2160×3840, up to 120 fps, which keeps about three times as many pixels.
- [DJI lists 5K only in single-lens mode](https://www.dji.com/360/specs), so 5K clips have no 360 view to reframe. In 360, 100 fps exists only at 4K.
- 8K 360 gives full Reel sharpness when the vertical view is about 85 degrees or wider. 6K needs about 98 degrees and 4K about 123. Narrower views look softer. These figures are calculated from the lens data in [OpenOSV's geometry notes](https://github.com/Kemerd/OpenOSV/blob/54b326a/docs/GEOMETRY.md).
- 30, 60 and 120 fps fit a 30 fps Reel evenly. 50 and 100 fps do not, so motion at normal speed can look slightly uneven. They fit exactly when slowed to 60% and 30%.
- Dolby Vision clips are H.265 inside as well, so Cutkala looks at the colour information in the file, not only at the codec.
- FilmCraft opened two phone-style H.265 clips in Phase 0, one with even and one with uneven frame timing. Sound and picture ended together in both.
- No original clips were available for Phase 0, and no official description of vivo's H.265 mode was found. This plan uses published specifications, and your first real clip from each camera confirms the details.

### 4.3 360 editing (360 update)

You asked for the 360 update before the full test in Phase 6, so both are tested together.

| Feature | How it works |
|---|---|
| Aim | Drag the picture to look around, pinch to zoom, turn a ring to roll |
| Keyframes | One keyframe stores the whole view (direction, roll, zoom and lens curve), with a choice of easing to the next |
| Looks | Flat, Wide, Ultra-wide, Tiny planet and Crystal ball, all adjustable |
| Steady | Smooth, Horizon level or Locked, using the camera's gyro data |
| Follow | Pick a subject, and Cutkala writes the keyframes that keep it in frame |
| Stitch | Automatic, with simple controls for seam softness and near or far objects |
| Colour | The same LUTs and colour tools as every other clip |
| Reuse | Place one 360 clip several times, each with its own framing |

- A camera move always takes the short way round. Going from 170 to −170 degrees turns 20 degrees, not 340.
- Stitched 2:1 video exported from another app can be reframed too.

### 4.4 Text Studio

Text with the possibilities of After Effects and the effort of a phone app: one click gives a finished, moving title, and every part of it can be changed. One panel, four sections.

| Section | What it holds |
|---|---|
| Styles | Ready-made animated titles, grouped by use: titles, hooks, captions, lower thirds, quotes, lists, calls to action, numbers, chapters. Your own can be saved |
| Text | Font (grouped by mood: minimal, elegant, bold, playful, handwritten, tech, Hindi), weight, size, bold, italic, underline, strikethrough, capitals, alignment, and the space between letters, words, lines and paragraphs |
| Colour | Themes that set fonts and colours together, your own themes, a palette made from one or two of your colours, fill, gradient, outline, shadow, background box and opacity |
| Animate | In, out, keep moving and highlight. By letter, word, line or whole text, with time, order, feel and strength. "Custom" sets the start position, scale, turn, blur and spacing freely |

- A theme changes every title in the video at once, so a Reel looks made from one piece.
- Fonts are built into the app under the SIL Open Font License, so they work offline and in videos you earn from.
- Moving titles play without dropping frames, and the exported file shows exactly what the preview showed.

## 5. User experience

### 5.1 Entry points & first-time user flow

- The welcome screen offers New Reel, New Story, Custom and recent projects.
- Clips can be dropped anywhere in the window.
- Short hints appear once and can be dismissed.

### 5.2 Core experience

- **Import**: Drop in clips and start editing.

  - Light copies are attached or made in the background, so there is no waiting.

- **Cut**: Skim clips, mark in and out points, and build the timeline.

  - Standard shortcuts work, so Premiere habits carry over.

- **Reframe** (360 update): Select a 360 clip, drag to aim, and add keyframes as it plays.

  - The picture follows your hand, so there are no numbers to type.

- **Layer**: Add overlays, text and music on their own tracks.

  - Items are positioned on the picture itself.

- **Grade**: Pick a LUT from live previews and set its strength.

  - Each look is shown on your own footage before you choose.

- **Export**: Choose Reel or Story and press Export.

  - The app handles the technical settings and confirms the file is ready.

### 5.3 Advanced features & edge cases

- Missing media shows a placeholder and can be relinked in one step.
- If a timeline is too heavy, preview quality drops visibly and returns to full on pause.
- A timeline over 60 seconds can be trimmed or split into Story parts.
- Damaged LUTs and unsupported clips are refused with the reason.
- Low storage is reported before a proxy or export starts.
- 360 update: a 360 clip without its `.LRF` copy gets a proxy built in the background.
- 360 update: a single-lens clip from the Osmo 360 is labelled "Flat", so it is clear why the 360 tools are hidden.

### 5.4 UI/UX highlights

- Neutral dark grey interface, so colours are judged accurately.
- Trackpad pinch to zoom and two-finger scroll on the timeline.
- Layout that fits a 13-inch screen, shown here with a clip selected in Colour. The 360 update adds a 360 step, shown only for 360 clips.

```text
+------------------------------------------------------------------+
| Import   Edit   Colour   Text   Export                           |
+----------------+------------------------------+------------------+
| Media | LUTs   |                              | Colour           |
| [clip] [clip]  |         9:16 viewer          | Camera LUT   on  |
| [clip] [clip]  |                              | Look       Warm  |
| [clip]         |   drag, resize and rotate    | Strength    80%  |
|                |      safe zones on/off       | Exposure   +0.2  |
|                |   <<   play   >>     Auto    | Contrast    +10  |
+----------------+------------------------------+------------------+
| V3  |          title                                             |
| V2  |                  overlay clip                              |
| V1  | action clip      | phone clip       | action clip          |
| A1  | voice                                                      |
| A2  | music                                                      |
+------------------------------------------------------------------+
```

## 6. Narrative

You come home with phone clips, some in Dolby Vision and some in H.265, and action camera shots in D-Log M. You open Cutkala, choose New Reel and drop everything in. The clips play straight away, so you cut the story first and then stack an overlay and a title on their own layers. Each camera gets its own starting LUT, one look ties the Reel together, and playback stays smooth while you adjust it. You lay music underneath, press Export, see every Instagram check pass, and send the file to your phone to post. Later, the 360 update lets you drop in a 360 recording and aim it by dragging the picture.

## 7. Success metrics

### 7.1 User-centric metrics

- Ten Reels in a row edited from import to export without another editor.
- A first clip playing within three clicks of opening the app.
- After the 360 update: in ten side-by-side frames, the goal is that you prefer Cutkala's 360 result to DJI Studio's at least eight times.

### 7.2 Business metrics

- No subscription or paid licence needed for personal use.
- Every phase ends with a build you approve.

### 7.3 Technical metrics

The middle column shows FilmCraft on the Windows laptop with M2-like cores (8.4). The last column is the target on your M2 with 16 GB.

| Measure | FilmCraft today | Target |
|---|---|---|
| One 4K60 clip with LUT and title | 3% of frames on time (LUT only) | 0 dropped frames in 60 seconds |
| One 4K120 clip with LUT, at normal speed and at 25% | 0%, and 0 to 8% | 0 dropped frames in 60 seconds |
| Three 4K60 layers with LUTs, Half quality | 1% or less | Under 1% dropped frames |
| Scrubbing | 0.5 s typical, 95% within 1.3 s | A picture within 50 ms, and the exact frame within 250 ms for 95% of moves |
| Timeline with 500 clips | Edits take 15 to 20 ms | Edits within 50 ms, scrolls and zooms at 60 fps |
| 60-second Reel from 4K60, LUT and two layers | 13 to 17 minutes with one layer, scaled up from 5 seconds | 60 seconds or less, aiming for 30 |
| Memory for decoded frames | 1 GB at most | Up to 3 GB |
| Cache on disk | Not measured | 20 GB by default, adjustable |
| Work lost in a crash | Not measured | 5 seconds at most |
| 360 update: clip with LUT, edited on its light copy | Not measured | 0 dropped frames, and aiming stays at 60 fps |
| 360 update: 60-second Reel from 8K 360 | Not measured | 3 minutes or less |

- The scrubbing target changed after Phase 0. Phones and action cameras often store one full picture a second and only the changes in between, so an exact frame can need up to 60 frames decoded first. Showing a nearby picture straight away hides that wait.

## 8. Technical considerations

### 8.1 Integration points

- **Base**: [FilmCraft](https://github.com/storytold/filmcraft) 0.21.1 in Rust, MIT or Apache-2.0, fixed at commit `4ef95a7`. Cutkala uses its own name and icon and keeps the licence notices.
- **360 (next update)**: [OpenOSV](https://github.com/Kemerd/OpenOSV), Apache-2.0, commit `54b326a`. It reads, stitches and reframes Osmo 360 files. Its methods are rewritten in Rust and GPU code, because it was built as a plug-in for other editors.
- **Lightroom looks**: Adobe's free DNG SDK contains the code that reads LUTs stored in `.xmp` profiles, and its licence allows reuse. [Adobe Camera Raw](https://helpx.adobe.com/camera-raw/desktop/edit-and-enhance-images/tone-and-color/apply-luts-to-photos-in-camera-raw.html) itself now imports LUTs as `.cube` files or a `.zip` of them.
- **Graphics**: wgpu, which uses Metal on the Mac and DirectX 12 on Windows. The interface uses egui on the same GPU connection.
- **Video on the Mac**: Apple VideoToolbox. The [M2 has hardware support](https://support.apple.com/en-us/111867) for H.264, H.265 and ProRes.
- **Video on Windows**: NVIDIA's decoder, adapted from [an open proposal](https://github.com/storytold/filmcraft/pull/5022), so H.265 clips can be tested during development. FilmCraft otherwise needs Microsoft's extension for that.
- **Builds**: Daily work runs on Windows. Every push to the [GitHub repository](https://github.com/itzaayush/Cutkala) is tested and built on an Apple Silicon Mac by GitHub, because linking a Mac app needs [Apple's SDK](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html). The app is then a download, so the MacBook needs no developer tools. Only code is shared, never footage or projects.

### 8.2 Data storage & privacy

- Projects, media, LUTs and caches stay on the Mac or on drives you connect.
- There is no telemetry or sign-in, and the app needs no network connection.
- At the cameras' top bitrates, an hour of 8K 360 takes about 76 GB and an hour of Action 6 footage about 54 GB. Footage should live on an external SSD, and Cutkala must work well from one.
- Caches have a 20 GB limit you can change, and a clear button.

### 8.3 Scalability & performance

Phase 0 showed that the chips are fast enough and that FilmCraft wastes most of their speed. It reached at most about 95 decoded frames a second on a laptop whose chips managed 220 to 540. [FilmCraft's own timings](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/docs/performance.md) from another Windows PC explain why: 1.1 ms to decode a 4K frame, then almost 10 ms to copy and convert it. So the playback engine is replaced, and what already works stays.

| Job | Method | Why |
|---|---|---|
| Playing 4K | Each clip gets its own decoder thread, which stays 4 to 8 frames ahead in a small ring buffer that needs no locks | Drawing never waits for decoding, and one clip never blocks another |
| Moving frames | The decoder's picture goes to the GPU as it is, without a copy | Removes the 10 ms step above. [Apple's guidance](https://developer.apple.com/videos/play/wwdc2020/10090/) is the same |
| LUTs, colour and layers | One GPU pass for the camera LUT, corrections, creative LUT and layering, with tetrahedral interpolation in float precision | 0.2 to 1.6 ms a layer in the Phase 0 proof |
| Choosing what to draw | Earliest deadline first. A frame that would be late is skipped before work is spent on it, and preview quality drops before smoothness does | Today, slightly too much work cuts playback from 30 pictures a second to between 5 and 9 |
| 4K120 on a 30 fps timeline | Decode every frame, but convert and draw only the ones shown | Three of every four frames never reach the screen |
| Scrubbing | Show the nearest picture from a small strip made at import, then the exact frame. Only the newest request counts | A picture at once, instead of after half a second |
| Frame memory | Up to 3 GB, keeping the frames nearest the playhead and more of those still to come | FilmCraft's rule is already good, but its limit holds only about 16 frames of 4K 10-bit |
| Cuts | Open the next clip early | No hitch at a cut |
| Heavy timelines | Drop to Half or Quarter preview, and use light copies | A MacBook screen can't show every 4K pixel anyway |
| Background work | Proxies, strips and waveforms run on the M2's small cores | The fast cores stay free for playback |
| Timing | Sound is the master clock, and edits use whole-number ticks, 254,016,000,000 per second | Sound never breaks up, and cuts never drift, even at 29.97 fps |
| Long timelines | Keep FilmCraft's sorted list | An edit on 500 clips is as fast as on 5, so a more complex structure would add risk and no speed |
| Export | Decoding, colour and encoding run side by side on originals, with a sharp shrink in linear light and dithering | All the colour work took 0.7 to 9.3 ms a frame in the proof |

- Phase 1 first removes the two slow steps, LUTs on the processor and copied frames, and measures again. The other playback changes follow only where frames are still late, because reading FilmCraft's scheduler in full showed it is better than Phase 0 suggested.
- Colour runs in a fixed order: camera LUT, basic correction, creative LUT, layer blending, output.
- 4K120 needs 4 times the decoding of a 4K30 clip, and 8K50 360 needs about 6 times. The Osmo 360's `.LRF` copy needs about a fifth.

### 8.4 Phase 0 results and FilmCraft analysis

Phase 0 ran on the Windows laptop on 27 December 2026. To imitate your Mac, the tests were limited to four fast and four small processor cores, which are about as quick as an M2's. The laptop has two graphics chips, and an M2 [scores between them](https://browser.geekbench.com/opencl-benchmarks), so both were tested. Intel UHD has about a quarter of an M2's graphics power, and the NVIDIA RTX 1000 Ada about 2.7 times.

**FilmCraft 0.21.1 today.** "On time" is the share of frames shown when they were due.

| Test | All laptop cores | M2-like cores |
|---|---|---|
| 4K60, no LUT | 98% on time | 100% |
| 4K60 with a LUT | 77% | 3% |
| 4K60 HDR phone clip with a LUT | 51% | 3% |
| 4K120 at normal speed, no LUT | 0% | 0% |
| 4K120 slowed to 25%, with a LUT | 98% | 0 to 8% |
| Three 4K60 layers with LUTs | 0% | 1% or less |
| Jumping to another spot | 0.5 s typical, 95% within 1.0 s | 0.5 s typical, 95% within 1.3 s |
| Exporting 5 seconds, no LUT | 5.5 s | 5.5 to 7.1 s |
| Exporting 5 seconds with a LUT | 26 s | 67 s, or 84 s with hardware encoding on |
| One edit on a 500-clip timeline | Not tested | 15 to 20 ms, against 17 ms with 5 clips |

**A small proof of the replacement.** Similar clips were decoded, given DJI's LUT and drawn without leaving the graphics chip, on the same M2-like cores.

| Clip, always with a LUT | Needed | Intel UHD | NVIDIA RTX 1000 Ada |
|---|---|---|---|
| 4K60 H.265, phone style | 60 fps | 318 fps | 515 fps |
| 4K60 10-bit, Action 6 style | 60 fps | 223 fps | 509 fps |
| 4K60 Dolby Vision | 60 fps | 222 fps | 536 fps |
| 4K120 10-bit, Action 6 style | 120 fps | 262 fps | 540 fps |
| Three 4K60 layers | 180 fps | 254 fps | 518 fps |

- The proof kept 1 to 3 processor cores busy. FilmCraft used about 11 for one 4K60 clip with a LUT when it had the whole laptop.
- Its colours, checked on the Intel chip, were within 0.51 levels out of 255 of the exact maths. That is as close as an 8-bit picture can get.

**What this means**

- **Go**: FilmCraft opens the clips, plays plain 4K60 and finishes exports, and its weak part can be replaced.
- LUTs and layers are safe on your M2, because even the weaker Intel chip had time to spare.
- The M2's own video decoder can't be tested on this laptop. Even an M1 [converts three 4K24 Dolby Vision clips at once](https://jellyfin.org/docs/general/post-install/transcoding/hardware-acceleration/apple/), so 4K60 should be safe. 4K120 is likely, and three 4K60 layers are the least certain.

**Limits of these tests**

- No original camera files were available. The clips are [Jellyfin's public test videos](https://repo.jellyfin.org/test-videos/) and copies re-encoded to match your cameras' size, frame rate and bitrate.
- FilmCraft played H.264 copies, because on Windows it decodes H.265 on the processor unless Microsoft's extension is installed. The proof used H.265.
- The proof ran flat out, without sound or an interface. It shows headroom, not a finished player.

**Exported files.** Size, profile, frame rate, colour labels and index position were right. Every file broke the "no edit lists" rule and used 320 kbps sound instead of 128. The NVIDIA encoder gave 12 to 20 Mbps when asked for 20, so Cutkala will check each finished file instead of trusting the setting.

Worth keeping:

- Exact timing, undo snapshots, safe saves and a crash journal.
- A timeline that stays quick with 500 clips.
- Hardware decoding on the Mac for H.264 and H.265, including 10-bit.
- Accurate LUT maths, with `.cube` and `.3dl` import.
- Loudness metering to broadcast standards.
- Every action is a command, so features can be tested automatically without opening the window.

To replace or fix:

| Weak point | Evidence | Effect on your footage | Fix | Phase |
|---|---|---|---|---|
| LUTs, curves, colour wheels and HDR grading run on the processor, and one such effect drags its whole layer there | [gpufx.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/render/src/gpufx.rs) line 616, [plan.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/render/src/plan.rs) line 641 | A LUT takes 4K60 from 100% to 3% on time | Move them to the GPU | 1 for LUTs, 5 for the rest |
| Every decoded frame is copied by the processor before the GPU sees it | [videotoolbox.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/platform/src/videotoolbox.rs) line 203 | Caps decoding speed, with similar copying on Windows | Give the decoder's own buffer to Metal | 1 |
| Decoding shares 2 to 6 worker threads with drawing | [frames.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/ui-egui/src/frames.rs) line 861 | Playback falls to 5 to 9 pictures a second once the work is slightly too much | A decoder thread per clip, and earliest deadline first | 1 |
| Only two frames decode at once | [videotoolbox.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/platform/src/videotoolbox.rs) line 380 | Limits 4K120 | Deeper queue, sized by measurement | 1 |
| The frame cache is 384 MB per clip and 1 GB in total on every Mac | [gop.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/codecs/src/gop.rs) lines 376 and 628, [memory.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/platform/src/memory.rs) line 46 | Scrubbing back decodes the same frames again | Up to 3 GB | 1 |
| Look-ahead decodes and copies 120 fps frames that a 30 fps timeline never shows | [frames.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/ui-egui/src/frames.rs) line 1144 | Up to four times the copying for 4K120 | Skip the copy for frames that are not shown | 1 |
| Scrubbing shows nothing until the exact frame is ready | Measured in Phase 0 | Half a second of waiting per jump | Nearest picture first, exact frame second | 1 |
| Warm skin turns neon orange when Dolby Vision is converted to standard colour | [Issue 5946](https://github.com/storytold/filmcraft/issues/5946) | vivo Dolby Vision clips | Conversion that protects hue | 1 |
| D-Log M is not recognised, only the older D-Log | [log.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/color/src/log.rs) line 43 | DJI clips look flat until you find the right LUT | Recognise D-Log M and offer the LUT | 1 |
| Proxies use FilmCraft's own software encoders and ignore `.LRF` copies | [proxies.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/engine/src/proxies.rs) line 4 | Slow, and uses storage | Use `.LRF` first, then the M2's hardware encoder | 1 |
| Hardware encoding and GPU rendering are off by default for exports | [settings.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/export/src/settings.rs) line 80 onward | Slow exports. Turning them on doesn't help while a LUT runs on the processor | On by default, with a safe fallback | 1 |
| H.264 and H.265 exports are made from 8-bit pictures, and no dithering was found in the code | [architecture.md](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/docs/architecture.md) section 5.4 | Bands can appear in skies | Keep full precision to the last step, then dither | 3 |
| MP4 exports use edit lists, for the audio start delay and for the software encoder's frame order | [job.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/export/src/job.rs) line 600, [registry.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/export/src/registry.rs) line 77 | Breaks Meta's "no edit lists" rule | Write files that need none, for both sound and picture | 3 |
| Shrinking averages at most 4×4 samples | [lib.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/gpu/src/lib.rs) line 837 | Fine detail can soften or shimmer | Sharper filter on export | 3 |
| 360 effects run on the processor, with basic sampling, on stitched video only | [immersive.rs](https://github.com/storytold/filmcraft/blob/4ef95a732e822f78ff1aef9b28add26af7b1e263/crates/render/src/vfx/immersive.rs) | Too slow and soft for 8K 360 | New GPU reframing (section 8.5) | 7 |

FilmCraft had 1,795 open issues on 27 December 2026. Of these, 544 are labelled as bugs, 42 as macOS and 194 as performance. These could affect you:

| Report | What was reported | Plan |
|---|---|---|
| [1335](https://github.com/storytold/filmcraft/issues/1335) | Every export freezes on macOS Golden Gate (one user, no details) | Look for it in the MacBook check after Phase 1 |
| [1531](https://github.com/storytold/filmcraft/issues/1531) | GPU export of 4K ProRes stops at a random frame on an M3 Max | Test in Phase 6 |
| [371](https://github.com/storytold/filmcraft/issues/371) | A 40 Mbps export came out at 6.1 Mbps on an M4 Pro | The finished file's real bitrate is now shown and checked. Test on the M2 |
| [1677](https://github.com/storytold/filmcraft/issues/1677) | 4K with a LUT and green screen plays at about 2 fps on an M1 Max | The LUT slowdown appeared in Phase 0. Fix that part in Phase 1 |
| [2058](https://github.com/storytold/filmcraft/issues/2058) | DJI 4K48 footage stutters even at low preview quality, on Windows | Similar stutter appeared in Phase 0. Fix in Phase 1 |
| [2307](https://github.com/storytold/filmcraft/issues/2307) | DJI 4K60 footage plays for half a second, then stops | Similar collapse appeared in Phase 0. Fix in Phase 1 |
| [1125](https://github.com/storytold/filmcraft/issues/1125) | "Exporting" stays on screen after the export finishes | Likely cause fixed in Phase 3 |

Some fixes already exist as unmerged proposals: [LUTs on the GPU](https://github.com/storytold/filmcraft/pull/3253), [frames without copying](https://github.com/storytold/filmcraft/pull/2657), [`.LRF` proxies](https://github.com/storytold/filmcraft/pull/5456) and [360 reframing controls](https://github.com/storytold/filmcraft/pull/5195). We review and adapt them instead of starting from nothing.

### 8.5 360 design (next update)

| Step | Method | Why |
|---|---|---|
| Read | The `.OSV` file holds one 10-bit H.265 video per lens, plus lens calibration and gyro data | Everything needed is in your own file |
| Edit light | Show the `.LRF` copy (2048×1024, both lenses) while editing, and the original when paused, in slow motion and on export | Keeps an M2 smooth with 8K footage. The light copy can hold only half the frames, so slow motion needs the original |
| Line up the lenses | Measure the small rotation error between them once per clip | Filters, knocks and heat shift lenses slightly |
| Find the seam | Optical flow (Dense Inverse Search), then the least visible path, held steady through the clip | Avoids ghosting and shimmer |
| Match the halves | Even out brightness, colour and edge darkening in linear light | Removes the band in open sky |
| Reframe | One GPU pass from both lens pictures straight to the final frame | Sampling once keeps more detail than stitching first |
| Move | The whole direction turns as one rotation (quaternion) between keyframes, with easing | Smooth moves with no flips |
| Steady | Gyro data at about 1,000 readings a second, smoothed and levelled | Stays level without cropping |
| Follow | Track the subject on the light copy, then smooth the path into keyframes | Fast, and still editable by hand |

- The file format, lens model, stitching method and gyro handling follow OpenOSV. On the Mac, its fastest path (straight from both lenses) does not exist yet, so we write that part for Metal.
- OpenOSV's author studied DJI's software and [lists every value taken from it](https://github.com/Kemerd/OpenOSV/blob/54b326a/docs/LEGAL.md). Cutkala sets its own presets, seam weights, usable lens angle and colour values instead of those.
- DJI's official D-Log M LUT is a [free download from DJI](https://www.dji.com/360/downloads). You add it yourself, and it is not shipped with Cutkala. Matching the two lens halves needs true light values, so Cutkala works those out on your Mac from the LUT you added.

### 8.6 Potential challenges

- **Not tested on an M2 yet**: Every Phase 0 number comes from Windows. GitHub's Macs test that the Mac-only code works, but only the MacBook can show its real speed.
- **Late testing**: Saving the full test for the end is faster now, but problems found late take longer to fix. The quick checks and one short MacBook check keep that risk small.
- **Young base**: FilmCraft is in alpha and rates itself about 56% ready for real work. We test the parts we use and hide the rest.
- **Large codebase**: FilmCraft has about 21 MB of Rust, so we change only what we need.
- **Dolby Vision type**: FilmCraft plays the common phone type (8.4) but refuses type 5. Your first real vivo clip shows which one it records.
- **Lightroom presets**: They store slider positions for Adobe's own processing, so they can only be approximated. Profiles that contain a LUT convert properly.
- **Changing rules**: Instagram limits live in one settings file, so they are easy to update.
- **8K 360 (next update)**: 8K50 may be too heavy to play from the original in real time. Editing on `.LRF` copies avoids this, and only export speed depends on it.
- **4K 360 at 100 fps (next update)**: OpenOSV marks its lens scaling for this mode as unverified, so an early sample clip is needed.
- **Sharing Cutkala later**: OpenOSV advises a legal review before commercial distribution. Get one before sharing or selling Cutkala.

### 8.7 Approaches considered

Base editor:

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. Build on FilmCraft | Timeline, layers, LUT import and export from day one, on Windows and Mac | Large, young codebase | Chosen by you, and confirmed by Phase 0 |
| B. New Rust app from zero | Smaller and entirely ours | Everything must be rebuilt first | Not needed |
| C. Native Swift app | Best Mac feel | Can't be developed on Windows | Not chosen |

Playback engine:

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. New playback path inside FilmCraft | 1.4 to 8.9 times the speed needed in the Phase 0 proof | More new code, with a Mac-only part | Recommended |
| B. Only add the open proposals | Least new code | They speed up LUTs and copying, but were not written to stop the collapse under load | Useful parts are reused in A |
| C. Apple's ready-made player for the preview | Little code for a single clip | Can't be developed or tested on Windows | Not chosen |

360 engine (next update):

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. Build on OpenOSV's methods | Made for your camera's files, free licence, documented and tested | Its fastest path must be written for Metal, and the rest moved to Rust | Recommended |
| B. Reverse engineer Insta360 Studio | Would show how one app works | Legal risk, and its stitching relies on calibration data that only Insta360 files contain | Left out by the AI assistant |
| C. Stitch in DJI Studio, then reframe in Cutkala | Works without our own stitcher | Extra step, large files and one more round of compression | Supported as a fallback |

### 8.8 Reference projects

- **REA**: Cloned, and its README, disclaimer and main guide read. It analyses compiled software and has no video editing code. [Its disclaimer](https://github.com/morluto/rea/blob/47b7d5b/DISCLAIMER.md) excludes copying proprietary software, so it is not used on Premiere, DJI Studio or Insta360 Studio.
- **Concat and Palmier Pro**: Useful as product inspiration. Their AGPL and GPL code is not copied.

## 9. Milestones & sequencing

### 9.1 Project estimate

- Version 1: about 2 to 3.7 hours of the AI assistant's working time, estimated from the amount of code in each phase.
- 360 update: about 1.25 to 2.2 hours more.
- Compiling, test runs and your own checks are extra. A quick check takes about 3 minutes on this laptop. Compile times are known once Rust is installed.

### 9.2 Team size & composition

- 2: you (decisions, real footage, MacBook testing) and the AI assistant (design, code, tests).

### 9.3 Testing plan

- **Quick check after each phase**: About 3 minutes on the Windows laptop, run by the AI assistant and limited to what changed.
- **Short MacBook check after Phase 1**: Open, play and export one clip per camera mode. GitHub's Macs check that Phase 1 works, but not how fast it runs on an M2.
- **Full test in Phase 6**: Every version 1 story in section 10, on the MacBook, with your own footage.

### 9.4 Name

- The app is called Cutkala: "cut" plus "kala", Hindi for art. You chose it on 27 December 2026.
- On that day no app with this name was found in Apple's stores, and the .com, .app and .in addresses were free. This is not a legal trademark check.

### 9.5 Suggested phases

**Development status: complete on 30 December 2026.** All features of phases 0 to 5 and 7 to 10 are built. What remains is testing: Phase 6 on the MacBook, with real footage.

Each phase starts only when you say go. The times are the AI assistant's working time.

- **Phase 0**: Prove the base (done on 27 December 2026)

  - The results are in 8.4. The decision is to continue with FilmCraft and replace its playback engine.

- **Phase 1**: Smooth 4K with LUTs (built on 27 December 2026, M2 check to do)

  - The rename, then the new playback engine from 8.3 with LUTs on the GPU.
  - Two-step scrubbing, a larger cache, light copies, H.265 phone clips, natural HDR conversion, D-Log M detection and Lightroom looks.
  - Needs Rust and Microsoft's C++ build tools on Windows, approved on 27 December 2026. The MacBook needs no tools.

- **Phase 2**: Simple Reels workspace (built on 27 December 2026, M2 check to do)

  - Mockups you approve first, then the new layout, on-picture controls and safe zones.

- **Phase 3**: Instagram export (built on 27 December 2026, M2 check and two-size upload test to do)

  - Presets, bitrate rule, sharper shrinking, dithering, file check and the two-size upload test.

- **Phase 4**: Text, motion and audio (built on 29 December 2026, M2 check to do)

  - Titles, keyframes, transitions, fades and meters.
  - The Text Studio in 4.4, which you added on 27 December 2026.

- **Phase 5**: Advanced colour and reliability (built on 29 December 2026, M2 check to do)

  - Curves, wheels, scopes, crash recovery and final polish.

- **Phase 6**: Full test and fixes (next, needs the MacBook and your own footage)

  - Every version 1 story and the reports in 8.4, tested with real vivo clips in both modes and real Action 6 clips. Your own testing time is extra.
  - Version 1 is finished when it meets the targets in 7.3, or when you accept what is left.

- **Phase 7, 360 update**: 360 reframing (built on 29 December 2026, a real `.OSV` file to try)

  - Opening `.OSV` files, aiming on the picture, keyframes, looks, steadying and a basic stitch.

- **Phase 8, 360 update**: 360 stitch quality and Follow (built on 29 December 2026, comparison with DJI Studio to do)

  - Lens alignment, seam finding, sky matching, subject following and the comparison with DJI Studio. If the comparison falls short of the goal, you decide whether to keep improving or accept it.

- **Phase 9**: Creator tools and redesign (built on 29 and 30 December 2026, M2 check to do)

  - Captions, Steady, Remove Background, beats, HDR export and Insta360 files.
  - The redesign of every screen: start page, header, timeline, viewers, inspectors, dialogs and export.

- **Phase 10**: Windows release (built on 30 December 2026, which you asked for that day)

  - An installer (`Cutkala-Setup.exe`) and a portable folder (`Cutkala-Portable.zip`), built by GitHub on every push beside the Mac app.
  - Tested on the Windows laptop: installing, opening, playing, exporting and removing. With its NVIDIA card every measured 4K60 test played 100% on time.
  - PCs without an NVIDIA card use Windows' own decoder, which copies every picture through memory. That copy now overlaps with the decoding of the next pictures: 4K60 H.264 with a LUT went from 33% to 95% on time on the laptop's built-in Intel chip. H.265 there needs Microsoft's HEVC Video Extensions, and the app says so when they are missing.
  - Still open: a copy-free path for Intel and AMD graphics, a test of the HEVC add-on, and any PC with AMD graphics.

- **Phases 11 to 18**: Android edition (started on 30 December 2026)

  - See [PRD: Cutkala for Android](PRD-android.md).

## 10. User stories

### 10.1. Start a project

- **ID**: GH-001
- **Description**: As a creator, I want to start a Reel in one click so that the frame is right from the beginning.
- **Acceptance criteria**:

  - New Reel opens an empty 1080×1920, 30 fps timeline.
  - Saving creates one project file.

### 10.2. Save and recover work

- **ID**: GH-002
- **Description**: As a creator, I want my work saved automatically so that a crash costs me almost nothing.
- **Acceptance criteria**:

  - Autosave does not interrupt playback.
  - After a forced quit, at most the last 5 seconds are lost.
  - A failed save leaves the previous file intact.

### 10.3. Import media

- **ID**: GH-003
- **Description**: As a creator, I want to drop in clips so that I can start editing quickly.
- **Acceptance criteria**:

  - All formats listed in section 4 import by drag or file picker.
  - Each clip shows a thumbnail, length, frame size, frame rate and camera.
  - An unsupported file is refused with its codec named, and the rest still import.

### 10.4. Relink missing media

- **ID**: GH-004
- **Description**: As a creator, I want to reconnect moved files so that old projects still open.
- **Acceptance criteria**:

  - Missing clips show a clear placeholder.
  - Relinking one file also finds others in the same folder.
  - Export is blocked while a used clip is missing, and the clip is named.

### 10.5. Play 4K smoothly

- **ID**: GH-005
- **Description**: As a creator, I want smooth 4K playback so that I can judge timing properly.
- **Acceptance criteria**:

  - A 4K60 10-bit clip with a LUT and title plays for 60 seconds with 0 dropped frames on the M2.
  - Sound stays within one frame of picture after 10 minutes.
  - The viewer shows the current preview quality.

### 10.6. Scrub accurately

- **ID**: GH-006
- **Description**: As a creator, I want quick scrubbing so that I can find the right frame.
- **Acceptance criteria**:

  - A picture follows the playhead within 50 ms.
  - 95% of moves show the exact frame within 250 ms.
  - Releasing the playhead always lands on the exact frame.

### 10.7. Cut and trim

- **ID**: GH-007
- **Description**: As an editor, I want precise trimming tools so that I can control pacing.
- **Acceptance criteria**:

  - Split, trim, ripple, roll, slip and slide work by mouse and keyboard.
  - Snapping can be turned on or off.
  - Linked audio moves with its video unless unlinked.

### 10.8. Stack layers

- **ID**: GH-008
- **Description**: As an editor, I want multiple layers so that I can combine footage, text and graphics.
- **Acceptance criteria**:

  - At least 10 video and 10 audio tracks can be added.
  - Higher video tracks cover lower ones, with opacity and blend mode per clip.
  - Tracks can be hidden, muted and locked.

### 10.9. Position on the picture

- **ID**: GH-009
- **Description**: As an editor, I want to move clips in the viewer so that framing feels natural.
- **Acceptance criteria**:

  - Handles move, scale and rotate the selected clip.
  - Inspector values update at the same time, and Reset restores the default.

### 10.10. Undo and redo

- **ID**: GH-010
- **Description**: As an editor, I want deep undo so that I can experiment safely.
- **Acceptance criteria**:

  - At least 200 steps can be undone and redone in order.
  - Undo covers timeline, colour and text changes.

### 10.11. Import a LUT

- **ID**: GH-011
- **Description**: As a creator, I want to import my LUTs so that I can reuse my looks.
- **Acceptance criteria**:

  - 17, 33 and 65-point `.cube` files import and preview on the current frame.
  - A `.zip` imports every `.cube` file inside it.
  - The project still opens correctly if the original file is deleted.

### 10.12. Apply a LUT

- **ID**: GH-012
- **Description**: As a creator, I want to control LUT strength so that the look suits each clip.
- **Acceptance criteria**:

  - Camera and creative LUTs can be switched on and off separately.
  - 0% strength matches no LUT, and an identity LUT leaves the picture unchanged.
  - Preview and export frames match within 1 level out of 255 before dithering and compression.

### 10.13. Handle a damaged LUT

- **ID**: GH-013
- **Description**: As a creator, I want clear LUT errors so that I know what to fix.
- **Acceptance criteria**:

  - A damaged `.cube` file is refused with the reason and line number.
  - The project is left unchanged.

### 10.14. Adjust and copy colour

- **ID**: GH-014
- **Description**: As a creator, I want quick colour controls so that my clips match.
- **Acceptance criteria**:

  - All basic controls update during playback.
  - A grade can be pasted to several clips at once.
  - One key toggles before and after.

### 10.15. Add text

- **ID**: GH-015
- **Description**: As a creator, I want titles that Instagram's buttons don't cover.
- **Acceptance criteria**:

  - Text is typed and edited directly in the viewer.
  - The overlay marks the top 14%, bottom 35% and 6% on each side.
  - Text outside the safe zone shows a hint but is allowed.

### 10.16. Animate and transition

- **ID**: GH-016
- **Description**: As an editor, I want keyframes and transitions so that edits feel polished.
- **Acceptance criteria**:

  - Position, scale, rotation and opacity can be keyframed with easing.
  - Cross dissolve and dip to black can be added at any cut with enough footage.
  - Clip speed can be set from 10% to 1,000%.

### 10.17. Mix audio

- **ID**: GH-017
- **Description**: As a creator, I want simple audio controls so that voice and music balance.
- **Acceptance criteria**:

  - Each clip has volume, fades and a waveform.
  - The meter marks clipping.
  - Exported audio peaks no higher than −1 dBTP.

### 10.18. Use light copies

- **ID**: GH-018
- **Description**: As an editor, I want lighter copies of heavy footage so that editing stays smooth.
- **Acceptance criteria**:

  - An `.LRF` file beside a DJI clip is attached on import without asking.
  - Other heavy clips get a proxy in the background while editing continues.
  - One switch swaps light copies and originals without changing the edit.
  - Export always uses the originals.

### 10.19. Export a Reel

- **ID**: GH-019
- **Description**: As a creator, I want a one-click Reel export so that I get the best quality without settings.
- **Acceptance criteria**:

  - The file matches every Reel setting in 4.1.
  - A 60-second Reel from 4K60 exports in 60 seconds or less on the M2.
  - Sound and picture are in sync in the first and last second.
  - A test gradient exported from a 10-bit clip shows no visible bands at 100% zoom.

### 10.20. Export a Story

- **ID**: GH-020
- **Description**: As a creator, I want Story exports that always fit the limits.
- **Acceptance criteria**:

  - The file stays under 100 MB.
  - A timeline over 60 seconds offers trimming or splitting.

### 10.21. Check the finished file

- **ID**: GH-021
- **Description**: As a creator, I want proof that a file is Instagram-ready before I post it.
- **Acceptance criteria**:

  - The finished file is read back and checked against every limit in 4.1.
  - Each item shows pass or fail with the actual value.

### 10.22. Cancel or fail safely

- **ID**: GH-022
- **Description**: As a creator, I want failed exports to clean up after themselves.
- **Acceptance criteria**:

  - Cancelling stops within 2 seconds and leaves no partial file.
  - Low disk space is reported before the export starts.

### 10.23. Use Dolby Vision and H.265 phone clips

- **ID**: GH-023
- **Description**: As a creator, I want my vivo clips to look natural next to other footage, whichever mode I recorded in.
- **Acceptance criteria**:

  - Dolby Vision and HLG clips are detected and converted to Rec.709 automatically.
  - H.265 clips in standard colour are recognised and left unchanged.
  - Both kinds play together on one timeline and meet the targets in 7.3.
  - A clip with uneven frame timing stays in sync to its end.
  - A reference clip matches an approved still within a mean ΔE2000 of 3.
  - On a warm-light skin clip, highlight hue stays within 5 degrees of the approved still.

### 10.24. Keep everything private

- **ID**: GH-024
- **Description**: As the owner, I want all my footage to stay on my own devices.
- **Acceptance criteria**:

  - Every version 1 feature works with Wi-Fi off.
  - The app makes no outgoing connections.
  - No account or sign-in exists.

### 10.25. Recognise D-Log M

- **ID**: GH-025
- **Description**: As a creator, I want Cutkala to recognise my DJI colour mode so that I start from the right picture.
- **Acceptance criteria**:

  - If an Action 6 clip says which colour mode it used, Cutkala reads it from the file.
  - If it doesn't, Cutkala asks once and remembers the answer for that camera.
  - A D-Log M clip offers the matching camera LUT, applied in one click.
  - The camera LUT is never applied twice to one clip.

### 10.26. Import a Lightroom look

- **ID**: GH-026
- **Description**: As a creator, I want to use my Lightroom looks so that my videos match my photos.
- **Acceptance criteria**:

  - An `.xmp` profile that contains a LUT becomes a creative LUT in the library.
  - A test image matches Lightroom's own export with that profile within a mean ΔE2000 of 2.
  - An `.xmp` or `.lrtemplate` preset sets the basic sliders, is marked "Approximate" and lists the settings that were not carried over.

### 10.27. Slow down fast footage

- **ID**: GH-027
- **Description**: As a creator, I want clean slow motion from my 100 and 120 fps clips.
- **Acceptance criteria**:

  - On a 30 fps timeline, a 120 fps clip at 25% and a 100 fps clip at 30% show every recorded frame once, in preview and export.
  - Slowed clips play from the original when their light copy holds fewer frames.
  - The speed menu offers these exact values as "Smoothest" for each clip.

### 10.28. Work within limited storage

- **ID**: GH-034
- **Description**: As the owner of a 256 GB Mac, I want control over storage so that editing never fills my disk.
- **Acceptance criteria**:

  - Projects play and export with footage on an external SSD.
  - Unplugging the drive shows placeholders, and reconnecting it restores the clips.
  - Cached files never exceed the chosen limit, and one button clears them.

The remaining stories belong to the 360 update.

### 10.29. Open a 360 clip

- **ID**: GH-028
- **Description**: As a creator, I want to drop in 360 recordings so that I don't need DJI Studio first.
- **Acceptance criteria**:

  - An `.OSV` file imports directly at 8K, 6K and 4K, with its sound in sync.
  - A clip with frames dropped by the camera stays in sync to its end.
  - 360 tools appear for 360 clips and stay hidden for flat ones.

### 10.30. Aim the view

- **ID**: GH-029
- **Description**: As a creator, I want to drag the picture to choose the framing so that reframing feels natural.
- **Acceptance criteria**:

  - Dragging, pinching and the roll ring change the view at 60 fps on the M2.
  - Values update in the side panel and can also be typed.
  - Each of the five looks can be applied and then adjusted.

### 10.31. Animate a 360 move

- **ID**: GH-030
- **Description**: As a creator, I want keyframed camera moves so that one 360 shot can tell a story.
- **Acceptance criteria**:

  - Each keyframe stores direction, roll, zoom and curve, and has its own easing.
  - A move from 170 to −170 degrees turns 20 degrees.
  - A move that passes straight up or down shows no flip or jump.
  - Preview and export show the same framing within 1 pixel at the export size.

### 10.32. Steady a 360 clip

- **ID**: GH-031
- **Description**: As a creator, I want level, steady 360 footage so that handheld shots look professional.
- **Acceptance criteria**:

  - Smooth, Horizon level and Locked can be switched on any `.OSV` clip.
  - With Horizon level, vertical edges in a test clip stay within 2 degrees of upright.

### 10.33. Hide the seam

- **ID**: GH-032
- **Description**: As a creator, I want the join between the lenses hidden so that the shot looks like one camera.
- **Acceptance criteria**:

  - The stitch is automatic and is measured once per clip in the background.
  - On a still scene, the seam does not move between frames.
  - Ten side-by-side frames against DJI Studio are prepared for you to judge, with a goal of eight wins.

### 10.34. Follow a subject

- **ID**: GH-033
- **Description**: As a creator, I want the view to follow a person so that I don't place every keyframe by hand.
- **Acceptance criteria**:

  - On a test clip of one person walking, they stay in the middle half of the frame for 95% of frames.
  - If the subject is lost, following stops there and the point is marked.
  - The result is normal keyframes that can be edited.

### 10.35. Add a finished title in one click

- **ID**: GH-035
- **Description**: As a creator, I want ready-made moving titles so that a Reel looks designed without design work.
- **Acceptance criteria**:

  - A click on a style adds it at the playhead, ready for typing.
  - Every style stays inside Instagram's safe zone and suits vertical, square and wide video.
  - Choosing another style for an existing title keeps its words.

### 10.36. Give a video its own look

- **ID**: GH-036
- **Description**: As a creator, I want colour and font themes so that all my titles belong together.
- **Acceptance criteria**:

  - One theme can be applied to one title or to all of them, as one undo step.
  - A theme can be made from my own colours, saved, renamed, exported and imported.
  - Text is readable on its background in every built-in theme (contrast of at least 4.5 to 1).

### 10.37. Shape the letters

- **ID**: GH-037
- **Description**: As a designer, I want to change everything about the text so that it looks exactly as I imagine.
- **Acceptance criteria**:

  - Weight, size, underline, opacity and all four kinds of spacing change live while a slider moves.
  - Chosen words can look different from the rest.
  - One drag of a slider is one undo step.

### 10.38. Animate text

- **ID**: GH-038
- **Description**: As an editor, I want letters, words and lines to move smoothly without setting keyframes.
- **Acceptance criteria**:

  - In, out, continuous movement and word highlight are each chosen with one click and adjusted with sliders.
  - A moving three-line title plays on a 4K timeline with no dropped frames.
  - Hindi and other joined scripts stay correctly joined while they move.

### 10.39. Make captions from speech

- **ID**: GH-039
- **Description**: As a creator, I want captions made from what I say so that people can follow without sound.
- **Acceptance criteria**:

  - Captions appear as moving titles inside the safe zone, as one undo step.
  - Every word can be corrected without losing its timing.
  - The sound never leaves the computer, and the model is downloaded only after I agree.

### 10.40. Calm a shaky clip

- **ID**: GH-040
- **Description**: As a creator, I want shaky walking shots steadied with one click.
- **Acceptance criteria**:

  - Normal removes at least 80% of the shake of a test clip, without jumps.
  - The app says how much it had to zoom in.

### 10.41. Remove the background

- **ID**: GH-041
- **Description**: As a creator, I want to stand in front of another picture without a green screen.
- **Acceptance criteria**:

  - The person stays; the rest is transparent, blurred or one colour.
  - Playback never stutters while masks are prepared, and the export waits for all of them.

### 10.42. Cut to the beat

- **ID**: GH-042
- **Description**: As an editor, I want cuts to land on the beat without counting.
- **Acceptance criteria**:

  - On music with a steady tempo, 95% of beats are found within 30 ms.
  - The selected clips can be laid out so that every cut lands on a beat, as one undo step.

### 10.43. Export in HDR

- **ID**: GH-043
- **Description**: As a creator, I want to keep the brightness of my HDR phone clips.
- **Acceptance criteria**:

  - The file is 10-bit H.265 with correct HLG or HDR10 labels.
  - The app says when HDR makes no sense, and what Instagram documents about it.

### 10.44. Install on Windows

- **ID**: GH-044
- **Description**: As a creator with a Windows PC, I want to install Cutkala like any other app.
- **Acceptance criteria**:

  - One download installs it without an administrator password, with a Start menu entry and an uninstaller.
  - A `.cutkala` project opens with a double click.
  - Nothing else has to be installed first.
  - A portable folder runs without installing and keeps its settings beside the app.

## 11. Android edition

The Android edition for tablets and phones has its own document, [PRD: Cutkala for Android](PRD-android.md), with phases 11 to 18 and stories GH-045 to GH-071.
