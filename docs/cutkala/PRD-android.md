# PRD: Cutkala for Android

## 1. Product overview

### 1.1 Document title and version

- PRD: Cutkala for Android
- Version: 0.2, approved on 30 December 2026. Development started the same day
- Belongs to: the [Cutkala PRD](PRD.md) for Mac and Windows, version 0.5, whose development is complete. This document continues its numbering: phases 11 to 18 and stories GH-045 to GH-071.
- You asked on 30 December 2026 for all phases to be built without a stop between them. The state of each phase is in 9.3.

### 1.2 Product summary

Cutkala for Android is the Cutkala editor on a tablet and a phone. It is planned for the Xiaomi Pad 8 and the vivo X200 Pro, and built to fit other Android devices too. It has the same project file, timeline, colour and text as the Mac and Windows versions, with controls made for fingers. Everything runs on the device, with no cloud, account or hosting.

It is built from the code that already runs on the Mac and on Windows. The editing core is reused. Three parts are new: reading and writing video with the device's own chip, working with Android's files, and screen layouts for touch.

It is not "the exact same app" in two respects. The screens are redrawn for touch, and a phone carries fewer heavy 4K layers at once than a laptop. Section 4.1 lists every difference.

## 2. Goals

### 2.1 Business goals

- Make Cutkala the only editor you need on every device you own, for Reels and Stories.
- Keep one code base for Mac, Windows and Android, so a fix or a feature reaches all three.
- Offer all three versions on one download page.
- Have a working build at the end of every phase.

### 2.2 User goals

- Edit a Reel from import to export on the tablet or the phone alone, with no computer.
- Open any Cutkala project on Android, Windows and Mac.
- Play 4K60 phone and action camera clips with a LUT without visible stutter.
- Reach every function of the computer version by touch, or be told plainly where one is missing.
- Go from export to Instagram's own app in one step.
- Install the same file on other Android tablets and phones, and have the app fit itself to each.

### 2.3 Non-goals

- Google Play, for now. The app is installed from an `.apk` file by you and by a friend. You may publish later. Publishing changes file access, signing and Google's review, and would be its own phase.
- Promised speed on devices nobody has tested. The app adapts to any device, but the targets in 7.3 are promised only for devices its check has been run on.
- Showing HDR on the screen. The preview is in standard colour, as on the computer. HDR export stays.
- Recording video or sound inside the app.
- iPhone and iPad.
- Foldables, split screen and a second screen, beyond not crashing.
- The developer tools of the computer version: the control port, the command-line tool and the link for AI agents. Only the build for GitHub's emulator keeps the control port, because the automatic tests use it.
- Working around your company's rule against USB debugging on the work laptop.

### 2.4 Anti-goals

These would make it a failure even if it works:

- A cut-down "lite" editor that cannot open laptop projects.
- A project that looks different on Android than on the laptop.
- A desktop screen merely shrunk onto a phone.

## 3. User personas

### 3.1 Key user types

- Solo creator on the move.
- A friend with an Android device of his own.

### 3.2 Basic persona details

- **Solo creator on the move**: Shoots on a vivo X200 Pro, a DJI Osmo Action 6 and a DJI Osmo 360, whose clips reach the devices through DJI's app. Edits on the sofa, on a trip or right after the shoot, on the phone or on a Xiaomi Pad 8 with its keyboard and pen, and posts to Instagram from the same device. Continues on the laptop when a project grows.
- **A friend**: Installs the same file on another Android device with a capable chip, whose exact model is not known. Uses the app the same way. Nothing connects the two of you: no accounts and no shared projects, unless a project file is sent by hand.

### 3.3 Role-based access

- **Owner of the device**: Full access. There are no accounts or other roles.

### 3.4 Devices

| | Xiaomi Pad 8 | vivo X200 Pro |
|---|---|---|
| Screen | 11.2 inch, 3200×2136 (3:2), up to 144 Hz | 6.78 inch, 2800×1260, 0.1 to 120 Hz |
| Chip | Snapdragon 8s Gen 4, Adreno 825 graphics | Dimensity 9400, Immortalis-G925 graphics |
| Memory | 12 GB | 16 GB |
| Storage | 256 GB | 512 GB |
| System | Xiaomi HyperOS 3 | Android 15 (Funtouch OS 15) |
| USB | USB 3.2 Gen 1, up to 5 Gbps | USB 3.2 Gen 1, takes USB drives |

- Sources: [Xiaomi's specification page](https://www.mi.com/global/product/xiaomi-pad-8/specs/) and [vivo's](https://www.vivo.com/in/products/param/x200-pro), with the memory and storage of your own Pad. vivo's page does not name the graphics chip. Immortalis-G925 is the one MediaTek builds into the Dimensity 9400, and Phase 11 reads it from the phone itself.
- The two devices have graphics chips from different makers, so everything that touches graphics is tested on both.

## 4. Functional requirements

- **Android app** (Priority: High)

  - One `.apk` for 64-bit Arm devices with Android 13 or later, built by GitHub on every push beside the Mac and Windows files.
  - Signed with one key that is kept outside the repository. Updates install over the old version.
  - Aligned for 16 KB memory pages, which newer Android devices use.

- **One download page** (Priority: High)

  - The repository's Releases page offers the Mac, Windows and Android files side by side, without a GitHub sign-in.
  - A phone's browser downloads and installs the `.apk` from there in one tap.
  - The README gets a third download button, for Android.

- **Fits any device** (Priority: High)

  - At the first start the app reads what the device has: memory, how many 4K decoders its chip runs at once, which formats it decodes and encodes, the graphics chip's limits and the screen's rates.
  - Every limit is set from those readings: memory for pictures, live 4K layers, preview quality, when to use light copies. No model name appears in the code.
  - A device that lacks something is told what, instead of crashing or stuttering.

- **Built-in check** (Priority: High)

  - A Check screen runs the playback, scrubbing, export and heat tests on the device itself, with clips you pick and clips the app makes.
  - It ends with a short report you can share. This is how a device is tested that cannot be connected to a computer, such as your friend's.

- **Files** (Priority: High)

  - Android's own file picker for the device's storage, USB drives and cloud drives, as in other apps.
  - Shortcuts to the camera folder and to the folder where DJI's app saves its downloads.
  - Projects, LUTs and exports in shared folders (`Documents/Cutkala`, `Movies/Cutkala`), so they survive removing the app and can be copied with any file manager.
  - Finished videos registered with Android, so the Gallery and Instagram see them.

- **Video in and out** (Priority: High)

  - Decoding of H.264 and H.265, 8-bit and 10-bit, by the device's chip, with Cutkala's own decoders as the fallback.
  - Encoding of H.264 and H.265 by the device's chip for export and for light copies.
  - Light copies made on the device for clips that have none.

- **Touch workspace** (Priority: High)

  - A tablet layout and a phone layout from one code base, chosen by the shape of the screen.
  - The gestures in 5.2, long-press menus, controls of at least 48 dp, sheets on the phone.
  - Android's keyboard for text, and the screen kept clear of the camera hole and gesture bar.
  - Keyboard, mouse and pen on the tablet.

- **Playback on a phone chip** (Priority: High)

  - Preview quality, screen rate and background work adjusted to heat, with a visible note.
  - A limit for decoded pictures that follows the device's memory.
  - Sound in step with the picture on speakers, wired and Bluetooth headphones.

- **Android behaviour** (Priority: High)

  - Saving on leaving the app, and recovery after Android closes it.
  - Export that continues in the background, with a notification.
  - A Share button after export.

- **Creator tools and 360** (Priority: Medium)

  - Captions, Steady, Remove Background, Follow, beat markers and 360 reframing, each enabled after it is measured.

### 4.1 What is the same and what is different

| Part | On Android | Note |
|---|---|---|
| Project file, autosave, recovery | Same | Opens on all three systems |
| Timeline, layers, cut tools, keyframes, transitions | Same functions | New touch controls |
| LUTs, colour, curves, wheels, scopes | Same | The same graphics code runs on all three systems |
| Text Studio | Same | The fonts that ship with Cutkala are identical. A font installed only on your computer is named and replaced by a stand-in |
| Audio: volume, fades, meters, ducking | Same | |
| Instagram presets and file check | Same | Encoded by the device's own chip |
| Heavy 4K layers at once | Fewer | Target: two 4K60 layers, against three on the M2. More through light copies |
| 4K120 and 360 clips | Edited on light copies | Exported from the originals where the chip can decode them, which Phase 11 measures |
| Captions, Steady, Remove Background, Follow, beats | Same code, slower | Each is measured in Phase 17. One that is too slow is labelled "on the computer" |
| HDR export | Where the chip's encoder allows | Found out in Phase 11 |
| HDR on the screen | No | Not in the first version |
| Captions model download | No | The model is added from a file, so the app needs no network |
| Control port, command-line tool, agent link | Not in the app you install | Only in the build for GitHub's emulator |
| ProRes, DNxHR, camera raw and other studio formats | Untested | They decode on the processor and are not a target |

## 5. User experience

### 5.1 Entry points & first-time user flow

- The `.apk` is downloaded from the download page in the device's browser and installed with one tap. Android asks once to allow installs from the browser.
- The icon opens a short loading screen with the app's mark, and then the start page: New Reel, New Story, Custom and recent projects, as on the computer.
- The first start explains file access in two sentences and opens Android's permission screen.
- The first start also reads the device and sets the app's limits, in a few seconds.
- A `.cutkala` file opened from a file manager starts the app with that project.
- Short hints for the gestures appear once and can be dismissed.

### 5.2 Core experience

- **Import**: Tap Import, see the newest camera clips, tap the ones you want.

  - The clips you just shot are on top, so there is nothing to search for.

- **Cut**: Drag the timeline under the playhead, tap Split, drag clip edges.

  - The viewer shows the frame at the edge you are dragging, so a finger cuts as exactly as a mouse.

- **Layer and place**: Add text or an overlay, then move, pinch and twist it on the picture.

  - The picture is the control, which suits a touch screen better than number fields.

- **Grade**: Open LUTs, swipe through live previews on your own frame, drag the strength.

  - The sheet covers only the lower half, so the picture stays in view while you choose.

- **Export and post**: Tap Export, choose Reel, wait or do something else, then tap Share.

  - The file goes straight to Instagram's app on the same device, with no transfer step.

Gestures:

| You do | On the timeline | On the picture |
|---|---|---|
| Tap | Select a clip, or move the playhead | Select a layer |
| Double tap | Open the clip's tools | Edit the text |
| Long press | Open the menu a right click gives on a computer. Keep holding and drag to move the clip | Open the layer's menu |
| Drag | Scrub. On a clip edge: trim | Move the layer. On a 360 clip: aim |
| Pinch | Zoom time | Resize the layer. On a 360 clip: wider or narrower |
| Twist with two fingers | | Rotate the layer |
| Drag with two fingers | Scroll the tracks | |
| Pen | An exact finger. Hovering shows tips | The same |
| Keyboard and mouse | As on Windows | As on Windows |

Everywhere else, in lists, panels and pages:

- One finger scrolls, and a flick runs on. A tap presses.
- A slider, a colour wheel or a divider moves at once.
- Holding until the device ticks picks up what can be dragged. Letting go without moving opens its menu.
- The on-screen keyboard opens only when a text field is tapped.
- On the phone, clips you import go straight to the end of the timeline, and a song to the music's track.

### 5.3 Advanced features & edge cases

- A phone call or a switch to another app pauses playback and saves. An export goes on.
- Unplugging a USB drive shows placeholders, never an error box in the middle of an edit.
- When the device is warm, one line says what was lowered and why.
- Low battery (15%) is mentioned before a long export starts.
- A clip the chip cannot decode falls back to Cutkala's own decoder, with a note that it will be slow and an offer to make a light copy.
- A clip that DJI's app keeps where other apps may not look gets a note on how to save it to the album first.
- With the keyboard open, the edited text stays visible.
- On a device below the minimum, the app says what is missing and does not start an edit it cannot carry.

### 5.4 UI/UX highlights

- The same dark look, colours and icons as the computer version, from the same [design guide](design.md).
- Mockups of both layouts come first and need your approval.
- Android's text size setting is respected.
- Tablet, held sideways: the laptop layout with larger controls and a tool row for the selection.

```text
+------------------------------------------------------------------+
| =  Import  Edit  Colour  Text  Export           undo  redo   ... |
+--------------+--------------------------------+------------------+
| Media | LUTs |                                | Colour           |
| [clip][clip] |          9:16 viewer           | Camera LUT   on  |
| [clip][clip] |    drag, pinch, twist to place | Look       Warm  |
| [clip]       |     <<     play     >>   Auto  | Strength --o---  |
+--------------+--------------------------------+------------------+
| split   delete   copy   speed   volume   (for what is selected)  |
+------------------------------------------------------------------+
| V2 |           title                                             |
| V1 | action clip    | phone clip      | action clip              |
| A1 | music                                                       |
+------------------------------------------------------------------+
```

- Phone, held upright: a tool opens as a sheet over the timeline, and the viewer stays.

```text
+--------------------------------+
| <  My Reel   undo redo  Export |
+--------------------------------+
|                                |
|          9:16 viewer           |
|                                |
|        <<    play    >>        |
+--------------------------------+
| 00:07.12                  zoom |
| V2 |      title                |
| V1 | clip   | clip   | clip    |
| A1 | music                     |
|              ^ the playhead stays in the middle
+--------------------------------+
| Split Speed Colour LUT Text  > |
+--------------------------------+
```

## 6. Narrative

You film a walk through the old town on the vivo. On the train home you open Cutkala on the same phone, and the clips you just shot are at the top. You drag the timeline under the playhead, split, trim an edge while the viewer shows the exact frame, and swipe through your looks on your own footage. At home you open the same project on the Xiaomi Pad, add a title with the pen, lay music underneath and press Export. While it runs you answer a message. A notification says the Reel is ready and passed every Instagram check. You tap Share, choose Instagram and post. Your friend installs the same file on his own tablet, and the app sets itself up for that device without being told what it is.

## 7. Success metrics

### 7.1 User-centric metrics

- Five Reels in a row made on Android alone, from import to posting.
- A project started on the phone and finished on the tablet or the laptop, with nothing to repair.
- Your own verdict after Phase 15 and Phase 16: trimming by finger feels exact.
- Your friend installs and edits without help from you.

### 7.2 Business metrics

- One download page with the Mac, Windows and Android files.
- No subscription, account or paid licence.
- Every phase ends with a build you approve.

### 7.3 Technical metrics

These are targets for your two devices. Phase 11 measures what the chips can do, and the targets are then confirmed or changed with you.

| Measure | Target |
|---|---|
| One 4K60 clip with LUT and title, 60 seconds | At least 99% of pictures on time |
| Two 4K60 layers with LUTs, Half preview | At least 97% on time |
| 4K120 clip with LUT | No dropped frames on its light copy. The original is measured in Phase 11 |
| Scrubbing | A picture within 80 ms, the exact frame within 400 ms for 95% of moves |
| Touch | The timeline follows a finger within 3 screen refreshes |
| Timeline with 500 clips | Zoom and scroll at 60 pictures a second or more |
| 60-second Reel from 4K60, LUT and two layers | 90 seconds or less, aiming for 45 |
| Start | Start page within 2 seconds, a recent project within 3 more |
| Memory for decoded pictures | 1 GB with 8 GB of memory, 2 GB with 12 GB or more |
| Cache on the device | 8 GB by default, adjustable |
| Heat | 15 minutes of editing at 25 °C without the preview falling below Half |
| Battery | Measured in Phase 11. The target is set after that |
| Work lost when Android closes the app | 5 seconds at most |
| Size of the `.apk` | 120 MB or less |
| Other devices | Installs, starts and edits on any device that meets the minimum in GH-070 |

- Every speed is measured after 10 minutes of use, not in the first minute. A phone is fastest when cold, and that number would mislead.

## 8. Technical considerations

### 8.1 Integration points

- **App shell**: Android's GameActivity with a small Kotlin part for what Android offers only there: permission screens, the share sheet, the background export service and registering videos with the Gallery. Built with Gradle and `cargo-ndk`. This is the AI assistant's call. The simpler NativeActivity route is weaker with the on-screen keyboard, which a text-heavy editor needs.
- **Decoding and encoding**: Android's [MediaCodec through the NDK](https://developer.android.com/ndk/reference/group/media). Android [lists H.265 decoding](https://developer.android.com/media/platform/supported-formats) as part of the platform. What each chip does at 4K60, 4K120 and 8K is measured, not assumed.
- **Sound**: the existing sound library's AAudio output.
- **Heat**: Android's [thermal API](https://developer.android.com/games/optimize/adpf/thermal), which reports how close the device is to slowing itself down.
- **Screen rate**: Android's [frame rate API](https://developer.android.com/media/optimize/performance/frame-rate). The Pad's 144 Hz does not divide evenly by 30 or 60, so the app asks for 120 or 60 while a timeline plays. Android may refuse, which GH-049 allows for.
- **Builds**: a third job on GitHub builds the `.apk` on a Linux machine. The signing key is a GitHub secret and never in the repository. Android's 16 KB page rule is described in [Google's guide](https://developer.android.com/guide/practices/page-sizes).
- **First gate**: before a build reaches you, GitHub starts it in an Android emulator and opens, edits and exports a small project there. Phase 11 confirms that GitHub's machines can run the emulator.
- **Download page**: GitHub Releases. Today the Mac and Windows files are on the Actions page, which needs a GitHub sign-in. Phase 11 moves all three to one page.

### 8.2 Data storage & privacy

- Projects, LUTs, caches and exports stay on the device or on a drive you plug in.
- The app you install has no network permission, so Android itself blocks every connection. This is a stronger promise than on the computer, and you can check it in App info.
- The control port, which is a local network socket, exists only in the build for GitHub's emulator, and that build is never published.
- The check's report holds numbers and the device's description. It holds no file names, pictures or sound, and it leaves the device only when you share it.
- The download page is public, like the code. Anyone can download the app. It contains the app only.
- File access uses Android's [all-files access](https://developer.android.com/training/data-storage/manage-all-files). The existing file code then works unchanged, USB drives are ordinary folders, and a project's links are plain paths. Google Play allows this permission only for a few kinds of app, which is one reason Google Play is a non-goal for now.
- The cache is limited to 8 GB by default, which is about 3% of your Pad's 256 GB.

### 8.3 Scalability & performance

| Job | Method | Why |
|---|---|---|
| Decoding, first route | The chip decodes into memory and the picture is uploaded to the graphics chip | Works on every device, which also suits other tablets. It is what Windows does without an NVIDIA card |
| Decoding, second route | The chip's picture goes to the graphics chip as it is, through an Android hardware buffer shared with Vulkan | No copy, less heat. It needs many tries on a connected device, so it is done on the MacBook, and kept only if the measurement shows a gain |
| Fitting the device | Read the device's memory, decoders, graphics limits and screen rates at the first start, and set every limit from them | One app for your devices, your friend's and others, with no list of models to keep up |
| 4K120, 360, many layers | Light copies, made by the chip's encoder in the background | Steady speed whatever the source. Originals are used for export |
| Decoders at once | Ask Android how many 4K decoders the chip runs together, and open no more | Phones limit this, and a refused decoder would stall a layer |
| Preview size | Half by default | The viewer is smaller than a 4K picture on both screens |
| Heat | Read the thermal API once a second. Step down the interface's screen rate, then the preview, then background jobs | The device slows itself if nothing is done, and that shows as stutter |
| Screen rate | Ask for a rate that the timeline's rate divides | Even spacing of pictures on a 120 or 144 Hz screen |
| Memory | Limit decoded pictures by the device's memory, and drop them first when Android asks | Android closes apps that use too much |
| Export | The chip's encoder, with our own file writer. Phase 14 compares it with Cutkala's built-in H.264 encoder on the same Reel | The chip is fast. The built-in encoder may look better at Instagram's bitrates, at a much lower speed |
| Colour | The same graphics code as on the computer, tested against the processor's reference on both devices | One look everywhere |
| Phone HDR clips | Ask the decoder for the original picture and convert it ourselves | The phone's own conversion would differ from the computer's |

### 8.4 Potential challenges

- **No cable to the work laptop**: your company does not allow USB debugging there, and the plan does not work around that. Until the MacBook is there, the app is built by GitHub, installed from the device's browser and checked by itself. A round takes about an hour instead of minutes, and a crash cannot be watched while it happens, only read afterwards from what Android recorded.
- **Copy-free decoding**: the fastest route, and the hardest. The graphics library has no ready way to read Android's video buffers, so direct Vulkan code is needed, and the two chips' drivers may behave differently. The plan aims to reach its targets without it, and Phase 11 measures whether that is enough.
- **DJI's app**: Phase 11 finds out where it saves clips, whether they are the originals (4K 10-bit, `.OSV`) or smaller copies, and whether the `.LRF` light copies come along. Android hides each app's private folder from every other app, even with all-files access, so a clip may first have to be saved to the album inside DJI's app.
- **Other devices**: the app sets its limits from what a device reports, but devices report wrongly at times, and a chip nobody tested can fail in its own way. Each new device runs the check once, and its report shows what to fix.
- **On-screen keyboard**: typing in this kind of interface is a known weak spot on Android. Phase 11 tries it on both devices before anything is built on it.
- **Our own versions of the window, interface and sound libraries**: the project uses changed copies. Nobody has run their Android parts with this code.
- **The shared library from FilmCraft's makers**: its dialogs, clipboard, fonts and updater may not build for Android. Each is switched off or replaced.
- **Heat**: a phone that is fast for one minute can be slow after ten. Hence the rule under 7.3.
- **Two graphics makers**: Adreno and Immortalis differ in limits and drivers. The graphics tests run on both.
- **Background limits**: Xiaomi's and vivo's systems close background apps eagerly. The export service is built for this, and the README says which battery setting to allow.
- **Encoder quality**: phone encoders are made for speed. If the file check or a side-by-side shows a loss, the built-in encoder becomes the "best quality" choice.
- **The touch redesign**: many screens, and details decide whether it feels exact. Mockups and your trials come before polish.
- **Tools on the MacBook**: the device work needs Rust and Android's build tools there, which take storage on a 256 GB Mac. How much is known once they are installed.

### 8.5 What the code already gives

- The editing engine runs without a window, and the screen is one client of it. A browser version (`apps/filmcraft-web`) already runs the same engine and screen code outside the desktop, which shows that the core moves between systems.
- Decoders, encoders, file access and the person finder are plug-in points (`VideoDecoder`, `VideoEncoder`, `Services`, `Matter`). Android adds one of each. The engine does not change.
- On a system without a hardware decoder the code already falls back to Cutkala's own decoders. So a first Android build plays video, slowly, before any Android decoder exists.
- Graphics use wgpu, which runs on Vulkan, the graphics system of both devices.
- The Android parts of the window and sound libraries are already in the project's lock file (`android-activity`, `ndk`, `jni`). The sound library lists [Android as supported](https://github.com/RustAudio/cpal), and the interface library has an [Android example](https://github.com/emilk/egui/blob/main/examples/hello_android/README.md).
- The screen code is written for a mouse and a trackpad. Apart from the trackpad pinch that zooms a 360 view, it has no finger gestures: no twist, no long press, no two-finger handling. Menus rely on a right click and tips on hover. This is the largest piece of new work.
- The file dialogs of the computer version have no Android form and are replaced by Android's own picker. The updater is left out: a newer `.apk` is installed by hand.

### 8.6 Approaches considered

How to build it:

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. The same core and screen code, with new touch layouts and an Android shell | One code base. Every function, the same project file and the same colour come with it | The interface library is younger on Android: keyboard and gestures need work | Recommended |
| B. A native Android interface (Kotlin) on top of the same core | The most Android-like feel, and the system keyboard for free | Every screen is built a second time and kept in step for ever | Not chosen |
| C. The existing browser version, opened in Chrome on the device | Exists today | One processor thread, a 4 GB memory limit, slow export. It cannot reach the 4K targets | A quick first look in Phase 11, not the product |
| D. A new Android editor on Google's video library | The fastest path to a simple editor | Not Cutkala: another project file, another look, features rebuilt one by one | Not chosen |

File access:

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. All-files access | The existing file code works, with plain paths and USB drives | Not allowed on Google Play for this kind of app | Recommended while the app is installed from a file |
| B. Android's file picker for every file | Allowed on Google Play | No paths: files are handles that must be granted one by one, and relinking a folder is harder | Kept for a possible Google Play phase |

Testing on the devices:

| Approach | Gain | Cost | Verdict |
|---|---|---|---|
| A. The app checks itself and you share the report | Nothing connects the work laptop and the devices. Your friend can run it too, and so can any other device | About an hour a round. No live look into a crash | Used from the start, and kept for devices that are not yours |
| B. Debugging over Wi-Fi from the work laptop | The usual fast loop | It links the company laptop to personal devices just as a cable does, so it is treated as not allowed | Not used |
| C. An Android emulator on GitHub's machines | Catches crashes at start and errors in logic before you install anything | No real video chip, graphics chip, heat or feel of touch | Used as the first gate |
| D. Your own MacBook for the device work | The usual fast loop, and copy-free decoding becomes realistic | Development sessions run on the MacBook, which needs build tools | Used as soon as you have the MacBook, as you agreed |

- The touch layouts are the same code as the computer version. They are developed on the laptop in a window of the tablet's and the phone's size, with fingers imitated through the control port. Only how they feel is judged on the devices, by you.

## 9. Milestones & sequencing

### 9.1 Project estimate

- Writing the code: about 1 to 2 hours of the AI assistant's working time, estimated from the amount of code in each phase. Version 0.1 of this document said 13 to 17 working days, which was wrong: it was sized like a team of people.
- Builds: several hours more in total. A release build takes about 30 to 60 minutes on GitHub, and several are needed.
- Rounds on your devices: each is one install, one run of the check (15 minutes or less) and one shared report. How long they take depends on when you can run them.
- Phase 11's measurements decide how many rounds are needed.
### 9.2 Team size & composition

- 2: you (the devices, real footage, decisions, mockup approval, trials by hand, the MacBook) and the AI assistant (design, code, tests).

### 9.3 Suggested phases

State on 31 December 2026. "Built" means the code is written and passes its tests. In GitHub's Android emulator the app opens a project, follows a finger, takes typed text, exports a Reel with Android's encoder and reads it back with Android's decoder. Nothing has run on the Pad or the phone yet, so speed and heat are unknown.

| Phase | State | Still open |
|---|---|---|
| 11. Prove it | Built: the `.apk`, the emulator test, the download page and the Check screen | The readings from your Pad and phone, and where DJI's app saves its files |
| 12. Foundation | Built | Trying the on-screen keyboard, a USB drive and the Pad's keyboard on the devices |
| 13. Smooth 4K | Built, through memory: decoder, heat steps, screen rate, memory limits | Measured speed. The copy-free route waits for the MacBook |
| 14. Export and share | Built: the chip's encoder, exports in the background, Gallery and Share | Speed, and the picture compared with the built-in encoder |
| 15. Tablet touch | Built: gestures, long-press menus, mouse and touchpad. The mockups were skipped at your request to go fast | Your opinion after using it. A pen works as a finger |
| 16. Phone layout | Built | Your opinion after using it |
| 17. Creator tools and 360 | In the app, with the same code as on the computer | Speed of each one on the devices |
| 18. Full test and fixes | Not started | Needs your devices |

What each phase contains:

The phases are numbered on from the desktop project, which ended with Phase 10. The tablet comes before the phone, because its screen is close to a laptop's and it is useful with its keyboard and a mouse from Phase 12 on.

- **Phase 11**: Prove it on the devices

  - The GitHub build of the `.apk`, the emulator gate, and the one download page with the Mac, Windows and Android files.
  - A first `.apk` that opens today's interface, with the Check screen and the device readings (GH-070, GH-071).
  - Measure through the check: decoding speed for each camera format, how many decoders run at once, encoding speed, 8K, 4K120, sound delay, touch delay, heat over 10 minutes, battery.
  - Try the on-screen keyboard, and find where DJI's app saves its files and in what form.
  - Run the graphics tests on both chips.
  - Result: a go or no-go, confirmed targets and a better estimate.

- **Phase 12**: Android foundation

  - App shell, permissions, Android's file picker, shared folders, sound, memory limit, saving on leaving, recovery and signing.
  - Usable on the tablet with its keyboard and a mouse.
  - Stories GH-045 to GH-048, GH-063.

- **Phase 13**: Smooth 4K on Android

  - The chip's decoder through memory, light copies, heat steps and screen rate, with every limit taken from the device readings.
  - On the MacBook: the copy-free route, kept only if it measures faster or cooler.
  - Stories GH-049, GH-050, GH-058, GH-062, GH-064, GH-065.

- **Phase 14**: Export and share

  - The chip's encoders, background export, saving to the Gallery, Share, and the comparison with the built-in encoder.
  - Stories GH-059, GH-060, GH-061.

- **Phase 15**: Touch workspace for the tablet

  - Mockups you approve first, then gestures, long-press menus, larger controls, pen and keyboard.
  - Stories GH-051 to GH-054, GH-056, GH-057.

- **Phase 16**: Phone layout

  - Mockups you approve first, then the upright layout and its sheets.
  - Story GH-055.

- **Phase 17**: Creator tools and 360 on Android

  - Captions, Steady, Remove Background, Follow, beats, 360 and HDR export, each measured and then enabled or labelled.
  - Stories GH-066, GH-067, GH-068.

- **Phase 18**: Full test and fixes (needs your devices)

  - Every story on both devices with your own footage, and projects moved between Android, Windows and Mac.
  - The check run on your friend's device, and what its report shows fixed.
  - The page of differences (GH-069), and the README with its third download button.

### 9.4 Testing plan

- GitHub builds each version and starts it in an emulator first. A build that fails there never reaches you.
- On the devices, the app's own Check screen measures against the targets in 7.3 and writes the report. The AI assistant reads the report and fixes what it shows.
- Once the MacBook is there, your two devices are connected to it, and builds are installed and measured directly.
- Touch is built and tested on the laptop with imitated fingers, then judged by you on the devices.
- A quick check ends each phase. The full test is Phase 18.
- What is needed from you for each round before the MacBook: install the new build, open Check, pick the clips, and share the report into the chat or a GitHub issue. Your clips stay on the device.

### 9.5 Your answers and the calls made by the AI assistant

Your answers of 30 December 2026:

| You said | What it decided |
|---|---|
| The Pad 8 has 12 GB of memory and 256 GB of storage | 2 GB for decoded pictures and an 8 GB cache by default |
| It would be great if the app also worked on other tablets | The app sets its limits from what each device reports, not from a model name (GH-070) |
| No Google Play for now, perhaps later. You and a friend will test | Installed from an `.apk`. File access stays behind one plug-in point, so a Google Play version remains possible |
| Your friend's exact device is not known, but its chip is capable | No device list. The friend's device runs the check in Phase 18, and its report shows what to fix |
| You have the Pad's keyboard and pen | Story GH-056 can be tried by you from Phase 12 on |
| DJI files come through DJI's app | Chosen with Android's file picker. Phase 11 finds out in what form the files arrive |
| The company does not allow USB debugging | The devices are never connected to the work laptop. The app checks itself (GH-071) |
| The `.apk` goes on the same GitHub page as the Mac and Windows files | One public download page for all three, on GitHub Releases |
| The MacBook may be used for the device work | Fast testing from the day it is there, and the copy-free decoding route returns to the plan |

Calls made for you, which you can change before Phase 11:

- The tablet first, the phone second.
- One code base with new touch layouts (approach A in 8.6).
- All-files access for files.
- No network permission in the app you install, so the browser downloads the captions model and the app takes it from Download.
- Android 13 or later, 64-bit Arm only, with at least 6 GB of memory and Vulkan.
- The preview in standard colour. HDR on the screen is left for later.
- The app's Android name is `io.github.itzaayush.cutkala`. It cannot change later without installing afresh.
- Export before the touch workspace, so that the tablet is fully usable with its keyboard and a mouse early.
- Debugging over Wi-Fi from the work laptop is not used.

## 10. User stories

### 10.1. Install on Android

- **ID**: GH-045
- **Description**: As a creator, I want to install Cutkala on my tablet and my phone from one file.
- **Acceptance criteria**:

  - One `.apk` file installs on the Xiaomi Pad 8 and on the vivo X200 Pro, without an account and without Google Play.
  - The file is on the same download page as the Mac and Windows files, and it downloads and installs from the device's own browser, with no computer in between.
  - A friend installs the same file on his own device.
  - A newer `.apk` installs over the old one and keeps projects, LUTs and settings.
  - After the first start, the start page is ready within 2 seconds of tapping the icon.

### 10.2. Allow file access and nothing else

- **ID**: GH-046
- **Description**: As the owner, I want to see exactly what the app may do on my device.
- **Acceptance criteria**:

  - On the first start the app says why it needs access to files, then opens Android's own permission screen.
  - Without that permission the app still opens, works with files in its own folder only, and says so.
  - The app has no network permission: Android's App info page lists none.
  - It asks to show notifications when the first export starts. An export works when you say no.

### 10.3. Import from the device and from a USB drive

- **ID**: GH-047
- **Description**: As a creator, I want to use clips where they already are.
- **Acceptance criteria**:

  - The file picker shows clips with thumbnails, newest first.
  - Clips that DJI's app saved to the device are one tap away, under a DJI shortcut. If DJI's app keeps a clip where other apps may not look, the browser says how to save it to the album first.
  - A USB-C drive or card reader appears as a place within 5 seconds of being plugged in.
  - Clips are linked, not copied. With the drive unplugged they show placeholders, and they come back without relinking when it is plugged in again.
  - A camera's `.LRF` light copy beside a clip is attached as on the computer.

### 10.4. Move a project between devices

- **ID**: GH-048
- **Description**: As a creator, I want to start an edit on the phone and finish it on the tablet or the laptop.
- **Acceptance criteria**:

  - A project saved on Android opens on Windows and on the Mac, and the other way round, with the same timeline, looks and text.
  - When the media are in another folder, pointing to that folder once relinks every clip found there.
  - A font the device does not have is named. The text is shown in a stand-in font, and the project keeps the name of the original.

### 10.5. Play 4K smoothly on Android

- **ID**: GH-049
- **Description**: As an editor, I want playback on the tablet and the phone to be as steady as on the laptop.
- **Acceptance criteria**:

  - On both devices, one 4K60 clip (H.264, H.265 8-bit and H.265 10-bit) with a LUT and a title plays for 60 seconds with at least 99% of pictures on time.
  - Two 4K60 layers with LUTs play at Half preview with at least 97% of pictures on time.
  - A heavier timeline lowers the preview quality visibly and returns to full on pause.
  - The app asks Android for a screen rate that fits the timeline. Where Android grants it, every picture stays on screen for the same number of screen refreshes.

### 10.6. Scrub with a finger

- **ID**: GH-050
- **Description**: As an editor, I want the picture to follow my finger along the timeline.
- **Acceptance criteria**:

  - A picture appears within 80 ms and the exact frame within 400 ms for 95% of moves.
  - The timeline follows the finger with a delay of at most 3 screen refreshes.
  - Lifting the finger leaves the playhead exactly on a frame.

### 10.7. Cut and trim by touch

- **ID**: GH-051
- **Description**: As an editor, I want to cut precisely without a mouse.
- **Acceptance criteria**:

  - Split, delete, ripple delete and duplicate are at most two taps away from a selected clip.
  - A clip's edges can be grabbed in an area at least 48 dp wide (about 7.5 mm), however far the timeline is zoomed out.
  - While an edge is dragged, the viewer shows the frame at that edge, and the edge snaps to the playhead, cuts and markers with a short vibration.
  - Two buttons move a selected edge by one frame.
  - Every edit is one undo step, and Undo and Redo are always on screen.

### 10.8. Move and zoom the timeline

- **ID**: GH-052
- **Description**: As an editor, I want to get around a long timeline with two fingers.
- **Acceptance criteria**:

  - Pinching zooms time around the fingers, a two-finger drag scrolls the tracks, and a flick scrolls on and comes to rest.
  - With 500 clips, zooming and scrolling stay at 60 pictures a second or more on both devices.
  - A long press picks a clip up, and dragging moves it in time and between tracks, with snapping.

### 10.9. Reach every action without a right click

- **ID**: GH-053
- **Description**: As an editor, I want every action of the computer version within reach of a finger.
- **Acceptance criteria**:

  - Every entry of every right-click menu on the computer is reachable on Android by a long press or a visible button. A test compares the two lists.
  - A tip that appears on hover on the computer appears on a long press of the control, and when a pen hovers over it.
  - No control is smaller than 48 dp.

### 10.10. Place and aim with fingers

- **ID**: GH-054
- **Description**: As an editor, I want to place layers and aim 360 clips on the picture itself.
- **Acceptance criteria**:

  - One finger moves the selected layer, a pinch resizes it and a twist rotates it, with snapping to the centre and the safe zones.
  - On a 360 clip, a drag aims the view and a pinch changes how wide it is, at 60 pictures a second on the light copy.
  - One gesture is one undo step.
  - A touch that starts on the viewer never changes the timeline, and the other way round.

### 10.11. Edit on the phone held upright

- **ID**: GH-055
- **Description**: As a creator, I want to edit a Reel on the phone the way I will watch it.
- **Acceptance criteria**:

  - Held upright, the phone shows the viewer, the timeline and one row of tools, as drawn in 5.4. Every tool of the tablet is reachable.
  - A tool opens as a sheet over at most the lower half of the screen. The viewer stays fully visible.
  - Nothing sits under the camera hole, the rounded corners or Android's gesture bar.
  - Turning the phone keeps the project, the selection and the playhead.

### 10.12. Use the tablet like a laptop

- **ID**: GH-056
- **Description**: As an editor, I want the tablet to feel like the laptop version when I add its keyboard, a mouse or its pen.
- **Acceptance criteria**:

  - Held sideways, the tablet shows the layout in 5.4, with side panels that fold away.
  - With a keyboard, the Windows shortcuts work. With a mouse or trackpad, right click, wheel and hover work as on Windows.
  - A pen works as an exact finger, and hovering shows tips.
  - Held upright, the tablet uses the phone layout.

### 10.13. Type with the on-screen keyboard

- **ID**: GH-057
- **Description**: As a creator, I want to write titles with the keyboard I use everywhere else.
- **Acceptance criteria**:

  - Tapping a text field opens Android's keyboard, and the field being edited stays visible above it.
  - English and Hindi can be typed, with the keyboard's suggestions and swipe typing.
  - Back closes the keyboard first, then an open sheet, and never leaves a project with unsaved changes without asking.

### 10.14. See the same colour on every device

- **ID**: GH-058
- **Description**: As a creator, I want a look to come out the same wherever I export.
- **Acceptance criteria**:

  - `.cube`, `.3dl`, Lightroom profiles and a `.zip` of them import from the device's storage as on the computer.
  - The same frame with the same LUT, rendered on Android and on Windows, differs by at most 1 level out of 255 on average, and by no more than 4 in any pixel.
  - Dolby Vision and HLG clips are converted by Cutkala's own method, not by the phone's, so they look as they do on the computer.

### 10.15. Export a Reel on the device

- **ID**: GH-059
- **Description**: As a creator, I want to export where I edit.
- **Acceptance criteria**:

  - A 60-second Reel from 4K60 footage with a LUT and two layers exports in 90 seconds or less on both devices. The aim is 45.
  - The file passes the same Instagram check as on the computer.
  - The file is saved in `Movies/Cutkala` and appears in the Gallery and in Instagram's picker without a restart.
  - Low storage is reported before the export starts.

### 10.16. Keep exporting in the background

- **ID**: GH-060
- **Description**: As a creator, I want to use the device for something else while a Reel exports.
- **Acceptance criteria**:

  - The export goes on when you switch apps or lock the screen, with its progress and a Cancel button in a notification.
  - A finished export tells you, and a tap opens the result.
  - A cancelled or failed export leaves no file in the Gallery.

### 10.17. Hand the file to Instagram

- **ID**: GH-061
- **Description**: As a creator, I want to go from export to posting in one step.
- **Acceptance criteria**:

  - After an export, a Share button opens Android's share sheet with the video.
  - The file Instagram receives is the exported file, byte for byte.
  - Cutkala itself never signs in and never uploads.

### 10.18. Stay cool

- **ID**: GH-062
- **Description**: As an editor, I want the device to stay usable through a long session.
- **Acceptance criteria**:

  - When the device warms up, the app steps down in a fixed order (the interface's screen rate, then the preview quality, then background jobs) and says so in one line.
  - In a room at 25 °C, 15 minutes of editing with playback do not push the preview below Half because of heat.
  - An export never lowers its quality because of heat. It only gets slower, and the time left shows it.

### 10.19. Survive interruptions

- **ID**: GH-063
- **Description**: As a creator, I want nothing lost when the phone rings or Android closes the app.
- **Acceptance criteria**:

  - A call, a switch to another app, a turn of the device or the screen going off loses nothing. Coming back shows the same project, playhead and selection.
  - If Android closes the app or the battery runs out, at most 5 seconds of work are lost, and the next start offers to recover it.
  - Playback pauses and the sound stops when the app leaves the screen.

### 10.20. Hear sound in step with the picture

- **ID**: GH-064
- **Description**: As an editor, I want to cut to the sound on speakers and on headphones.
- **Acceptance criteria**:

  - On the speakers and on wired headphones, sound and picture are within 40 ms of each other on a clap test clip.
  - On Bluetooth headphones the picture is delayed by the delay Android reports, and the two are within 60 ms.
  - Plugging headphones in or out during playback interrupts it for less than half a second.

### 10.21. Fit the device's memory and storage

- **ID**: GH-065
- **Description**: As a creator, I want the app to live within a phone's limits.
- **Acceptance criteria**:

  - Decoded pictures take at most 1 GB on a device with 8 GB of memory, and 2 GB on one with 12 GB or more.
  - In a 30-minute session with the loads of GH-049, Android never closes the app for using too much memory.
  - When Android asks apps to free memory, Cutkala drops cached pictures and keeps the project.
  - The cache is limited to 8 GB by default, with a setting and a clear button. Below 5 GB of free storage the app warns before it makes light copies or exports.

### 10.22. Use the creator tools on Android

- **ID**: GH-066
- **Description**: As a creator, I want captions, Steady, Remove Background, Follow and beat markers on Android too.
- **Acceptance criteria**:

  - Each tool gives the same result as on the computer on a test clip.
  - Each runs in the background with progress and Cancel, and its measured speed on both devices is written in the development notes.
  - A tool you judge too slow after Phase 17 is shown greyed out with "Do this step on the computer". It is never hidden silently.
  - The browser downloads the speech model for captions, and the app takes it from Download. The app itself has no network.

### 10.23. Reframe 360 on Android

- **ID**: GH-067
- **Description**: As a creator, I want to aim a 360 clip with my finger.
- **Acceptance criteria**:

  - An `.OSV` file with its `.LRF` light copy opens, and dragging aims it at 60 pictures a second.
  - Keyframes, looks and Steady work as on the computer.
  - The export uses the 8K original where the chip can decode it, which Phase 11 finds out. Where it cannot, the app says so before the export and offers the light copy, or finishing on the computer.

### 10.24. Edit phone clips on the phone that shot them

- **ID**: GH-068
- **Description**: As a creator, I want to shoot, edit and post from one device.
- **Acceptance criteria**:

  - A clip recorded on the vivo a minute ago is at the top of the file picker.
  - Dolby Vision and H.265 clips play on the X200 Pro as GH-049 asks.
  - HDR export (10-bit H.265, HLG) is offered where the chip's encoder supports it, with correct HLG labels in the file.

### 10.25. Know what is different on Android

- **ID**: GH-069
- **Description**: As a creator, I want to know before I start what the Android version does differently.
- **Acceptance criteria**:

  - One page, in the app and in the README, lists every difference from the computer version. It matches the table in 4.1.
  - A feature that is not on Android is greyed out with the reason. Nothing is missing silently.

### 10.26. Run on other Android devices

- **ID**: GH-070
- **Description**: As a creator, I want the app to fit whatever Android tablet or phone it is installed on.
- **Acceptance criteria**:

  - On any 64-bit Arm device with Android 13 or later, Vulkan and at least 6 GB of memory, the app installs, starts and edits.
  - At the first start, in under 5 seconds, it sets its limits from what the device reports: memory for pictures, live 4K layers, preview quality, largest picture size and when to use light copies. The code names no device model.
  - A clip the device's chip cannot decode plays through a light copy, and the app says so.
  - A device below the minimum is told at the start what is missing. The app does not crash.
  - The README lists the devices the check has been run on. The targets in 7.3 are promised for those only.

### 10.27. Check a device without a computer

- **ID**: GH-071
- **Description**: As the owner, I want to test the app on a device that is not connected to a computer.
- **Acceptance criteria**:

  - A Check screen in the settings runs the playback, scrubbing, export and heat tests on the device itself, on clips you pick and on clips the app makes, in 15 minutes or less.
  - It ends with a pass or a miss for each target in 7.3, and one report file.
  - The report holds the device's model, system, chip, memory and readings, the measurements, the end of the app's log and the reason Android gave if the app was closed last time. It holds no file names, pictures or sound.
  - Share hands the report to an app you choose. Cutkala sends nothing itself.
  - The check can be stopped at any moment and leaves no test files behind.
