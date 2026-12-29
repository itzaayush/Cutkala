# Cutkala design guide

Cutkala should feel like one calm, finished tool made for a single person: the picture is the brightest thing on the screen, everything else steps back until it is needed.

## Principles

1. **The footage leads.** Surfaces are neutral, without any tint, so colours can be judged. No gradients or glows behind or beside the picture.
2. **Structure is felt, not seen.** Panels are rounded cards on a darker background with small gaps. Prefer space over lines, and one line over a box.
3. **One accent, used rarely.** Saffron (*kesar*) marks what is active now: the playhead, the chosen tool, the main button, a changed value. At most one filled saffron button in a view. Everything that is merely "on" uses a quiet grey fill or a saffron glyph.
4. **Attention must be earned.** Rare controls hide in a menu, or appear when the pointer comes near. Labels are plain words a creator uses.
5. **Movement explains.** Things come from where they belong, quickly and softly. Nothing moves without a reason.
6. **Every detail is finished.** Same heights, same corners, text on one baseline, icons of one family, a helpful empty state for every panel.

## Colour

All colours come from `crates/ui-egui/src/look/cutkala.json`; code asks for a token and never writes a number. There is a dark and a light version.

| Use | Token |
|---|---|
| Window behind the cards | `surface.background` |
| Panel card | `surface.panel` |
| Field, well, list | `surface.sunken` |
| Quiet button | `surface.control` |
| Menu, popup, dialog | `surface.raised` |
| Text: normal, secondary, hint | `text.normal`, `text.muted`, `text.faint` |
| Active, main action | `accent.solid` with `text.on_accent` |
| Active, quiet | `accent.text` on `accent.soft` |

Text reaches a contrast of 4.5 to 1. Colour never carries a meaning alone.

A clip's colour says what it is: blue is footage with sound, indigo footage without, green sound, cyan 360, rose titles, mauve stills and adjustment layers, bronze captions. They are the label colours (`crates/project/src/label.rs`), of one weight, dark enough for white names, and none near the playhead's saffron. A picture's shade behind its name takes the same colour.

The parts footage is edited in (Timeline, tools, viewers, meters) take a few colours of their own from the `editing` section of the theme file. What the component library has no setting for is changed right after it is painted, in `crates/ui-egui/src/retouch.rs` and the modules that use it; this touches paint only, never what a press takes.

The accent is a choice of six (Preferences, Appearance): saffron, coral, rose, violet, azure and mint. The `accents` section of the theme file holds a tone of each for the dark and for the light look; everything that says `accent` follows. The `calm` section quietens parts that hold many controls at once.

## Inspectors, cards and lists

- An inspector (`crates/ui-egui/src/inspector.rs`) starts with the clip's picture, name and kind, in the clip's colour. Its sections fold; a folded section with changes shows a small dot, and its Reset comes with the pointer.
- A row has its label left, the slider in the middle, the number right, on one grid. A slider fills from its resting value; a double click goes back there. A changed number takes the accent. Diamonds and stopwatches come with the pointer, and stay where they are in use.
- What is chosen from pictures (LUTs, styles, looks, presets, templates) is a card (`crates/ui-egui/src/cards.rs`): picture, name, a small lift under the pointer, a ring when chosen, a star for favourites.
- Two to five short choices are a strip with a sliding tile; where the strip would not fit on one line, a list.
- A panel with nothing to show says so with one icon, one line and, where it helps, one button (`inspector::empty`).
- The last touch for every window (hover fades, growing slider thumbs, chevrons, soft row corners, menus and dialogs arriving, cut words fading out) is in `crates/ui-egui/src/polish.rs`. It touches paint only and asks for a frame only while something moves.

## Shape and space

- Corners: panels 10, popups 11, dialogs 14, buttons 7, fields 6, clips 6.
- Steps of 4: 4 inside a group, 8 between controls, 16 between groups, 24 at the edge of a page.
- Controls are 28 high, list rows 30, panel headers 38. The smallest target is 24.
- Sizes live in `crates/ui-egui/src/sizes.json`.

## Type

Inter for the interface, JetBrains Mono for times and numbers that change while you watch, so that they don't jump. Three sizes do nearly all the work: 11 for hints, 12.5 for controls, 16 and 28 for titles. Emphasis comes from weight and colour before size. Sentence case; no capitals for whole words, except short badges.

## Motion

| What | Time | Feel |
|---|---|---|
| Hover, press | 90 to 120 ms | fades |
| Switch, check, tab, selected marker | 160 ms | slides, slows down at the end |
| Menu, popup, tooltip | 140 ms in, 90 ms out | fades and grows from its button, from 97% |
| Dialog, sheet | 200 ms in, 120 ms out | fades, rises 8 points |
| Panel or list change | 180 ms | content fades and shifts 6 points |
| Success, finished export | up to 500 ms, once | a small spring |

- Only position, size, opacity and colour move, never the layout of neighbouring parts.
- A movement can be interrupted at any moment and goes on from where it is.
- Nothing that is done by keyboard, and nothing on the timeline that follows the pointer, waits for an animation.
- While a video plays, no animation may take time from it. An idle window draws nothing.
- With "Reduce motion" (system or app setting) movements become plain fades.

## Words

Say what happens: "Export Reel", not "OK". Errors say what went wrong and what to do next. An empty panel says what belongs there and offers the button for it.
