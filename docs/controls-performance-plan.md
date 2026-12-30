# Controls performance plan

Status: **draft, not approved**. Written 2026-12-24 against `05815abb` on the branch
`massive-controls`. Each change below was built as a prototype and measured. Changes 1
and 4 are implemented on that branch, the others are not.

## Goal

Make pointer moves, camera framing, and resizes cheap enough that the renderer and the applications
get almost the whole frame, also on a desktop with 800 instances. A frame at 120 Hz has 8.3 ms.

Two costs stand out:

- **Fitting titles.** A title bar shapes its text again and again until it fits. This is text work
  that runs while the controls take their new sizes. The layout run itself is fast.
- **Composing target boxes.** A target box is composed by walking up all items above it. A hit test
  does that for every hit target, on each pointer move.

Borrowing the arrangement tree is not one of them. The task-local lookup and the borrow of one
access take about 1 ns together.

## Overview

All times are for 200 instances, in release, without the renderer.

| Order | Change | Path it speeds up | Now | After |
|---|---|---|---:|---:|
| 1 | [Measure a title once](#1-measure-a-title-once) | Window resize, titles of 82 characters that fit | 1,355 µs | 126 µs |
| | | All panels resized, titles of 169 characters that are cut | 165,537 µs | 165 µs |
| 2 | [Remember target boxes](#2-remember-target-boxes-until-the-tree-changes) | Hit test, on each pointer move | 73 µs | 14.5 µs |
| | | The same, first one after a layout run | 73 µs | 45 µs |
| 3 | [Read each box once for the camera](#3-read-each-box-once-for-the-camera) | Camera on the root project, together with 2 | 93 µs | 12 µs |
| 4 | [Keep the size in `Resizes`](#4-keep-the-size-in-resizes) (a simplification) | All panels resized, layout run and size walk | 36.2 µs | 36.4 µs |
| 5 | [Skip regular instances](#5-skip-regular-instances-in-a-window-resize-optional) (optional) | Window resize, all instances regular | 32 µs | 11 µs |

No change depends on another one, so each can be a commit of its own. Changes 1 and 4 are part of
[ADR 0055](adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md): change 1 is one of
the commits that come before its first step, and change 4 comes with that step. The others are not
scheduled.

## Open decision

**Change 2 contradicts [ADR 0052](adr/archive/0052-controls.md).** The ADR says that no table of
target boxes is stored, and lists such a table as rejected. Its reason is that moving an arrangement
would rewrite the record of every item below it. Change 2 rewrites nothing on a move, so the reason
does not apply to it.

- **Recommended: accept change 2 and amend the ADR.** The amendment covers three places: "Target
  boxes and hit-testability", the cost of a pointer move in "Scaling and IME", and the rejected
  alternative.
- **Alternative: share the items above only within one hit test.** This leaves the ADR's rule as it
  is. The hit test takes 36 µs at 200 instances and 146 µs at 800, and no other reader gets faster.
  There are then two ways to compose a box. It wins only when a layout run happens before each
  pointer move, with 36 µs instead of 45 µs.

## The changes

The names of new types and functions are proposals.

### 1. Measure a title once

**Before:** the title bar dropped one character at a time from the start and shaped the whole rest
each time. The cost grew with the number of hidden characters times the length of the title. A title
that fits was shaped again for every new width.

**Change (implemented):** the title bar keeps its text as an
[`ElidedText`](../controls/src/elided_text.rs). It holds the shaped text, and the width of each way
to shorten the text once it did not fit. A new width is then looked up with a binary search. Only
when another part is shown is that part shaped.

```rust
/// A line of text that is shortened with an ellipsis until it fits.
struct ElidedText {
    text: String,
    font_size: f32,
    elided_part: ElidedPart,
    /// The shaped whole text, or `None` when it cannot be shaped.
    whole: Option<GlyphRun>,
    /// Every way to shorten the text, the widest first. `None` until the whole text does not fit.
    cuts: Option<Vec<TextCut>>,
    /// What is shown. `None` until the text is fitted to a width.
    shown: Option<ShownPart>,
}
```

| Case, 200 instances | Now | After |
|---|---:|---:|
| Window resize, 13 characters | 566 µs | 122 µs |
| Window resize, 82 characters | 1,355 µs | 126 µs |
| All panels to 1280 px, 82 characters | 12,578 µs | 164 µs |
| All panels to 1280 px, 169 characters | 165,537 µs | 165 µs |
| Window resize in steps of 40 px, 169 characters, each step shows another end | 122,591 µs | 1,983 µs |

- **First cut:** these numbers are for titles that did not fit before either. The first resize that
  cuts 200 long titles also measures them, which is estimated at 7 ms at most, once per title text.
- **Cutting can widen a text**, because joined or kerned letters change their widths. An end that
  turns out too wide is replaced by the next shorter one.
- **Visible difference:** emoji, combining marks, and ligatures are no longer split, so up to 2
  characters less can be shown. For file paths in a monospaced font there is no difference at any
  width. In a proportional font, kerning after the ellipsis hides one more character at less than
  1 % of the widths.
- **Size:** about 90 lines more. `ElidedText` is a module of its own, so that other controls can use
  it. The public API of the title bar stays the same.

### 2. Remember target boxes until the tree changes

**Today:** [`LayoutItemRef::target_box`](../controls/src/arrangement_tree/tree.rs) walks up from the
item on each call. That takes 18 ns with one item above and 109 ns with ten. A hit test takes O(h ·
d) for `h` hit targets with `d` items above each, although most of them share the items above.

**Change:** the tree remembers where an item is in its coordinate space once something asked for it.
Composing an item starts from the remembered place of the item directly above. Every write to a
record raises a revision number, which makes all remembered places invalid without visiting them.

```rust
/// Counts the changes of the records.
///
/// What was read from the records is up to date as long as they have the same revision.
pub struct Revision(u64);

/// Where an item is in its coordinate space once all animations have ended.
pub struct SpacePresence {
    /// Around the origin of the item's box.
    pub presence: Presence,
    pub size: Size<3>,
    pub space: LocationSpace,
}

/// The presences that were asked for since the last change of the records.
pub struct SpacePresences {
    entries: SecondaryMap<LayoutItemKey, (Revision, Option<SpacePresence>)>,
}
```

| Path | Instances | Now | After |
|---|---:|---:|---:|
| Hit test, nothing changed since the last one | 200 | 73 µs | 14.5 µs |
| | 800 | 292 µs | 59 µs |
| Hit test, first one after a layout run | 200 | 73 µs | 45 µs |
| | 800 | 291 µs | 176 µs |
| Hit test, five nested projects deeper | 200 | 156 µs | 18 µs |

- **Complexity:** a hit test takes O(h) while nothing changes, and O(h + items above them) after a
  change. A layout run pays one addition per write.
- **Safety:** all writes go through `index_mut` and `remove` of `LayoutItemRecords`, and both raise
  the revision. Five existing tests fail when `index_mut` does not.
- **Precision:** the places are multiplied from the root down instead of from the item up. The
  results differ by at most 0.00001 px of the item at a scale of 1e-9.
- **Memory:** about 100 bytes per layout item, so about 0.5 MB with 800 instances (estimated).
- **Cost elsewhere:** the first single read after a change takes about 0.1 µs longer, because it
  also stores the places.

### 3. Read each box once for the camera

**Today:** the camera on a project walks down the controls and reads each box once
(`ProjectParts::camera` in [`project_control.rs`](../desktop/src/controls/project_control.rs)). The
camera on a visor (`LauncherParts::camera` in
[`launcher_control.rs`](../desktop/src/controls/launcher_control.rs)) reads each box twice.

**Change:** the camera on a visor reads each box once, too.

The measurements are outdated. They were taken before the launcher and the project were assembled
from parts ([ADR 0055](adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)). With
200 instances on one launcher, the camera on the project takes 19 µs and the one on the visor 35 µs
(2026-12-30, Apple M4, release build).

| Camera on | Instances | Now | Change 3 alone | With change 2 |
|---|---:|---:|---:|---:|
| the root project | 200 | 93 µs | 40 µs | 12 µs |
| | 800 | 373 µs | 161 µs | 52 µs |
| a visor with all instances | 200 | 81 µs | 25 µs | 10.5 µs |

The camera is computed after every layout run while the user is zoomed out. The change removes 17
lines.

### 4. Keep the size in `Resizes`

Implemented with the first step of
[ADR 0055](adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md).

**Before:** the layout run marked in [`Resizes`](../controls/src/arrangement_tree/tree.rs) which
items got a new size. `Resizes::take` then asked the tree for each size, although the run had just
computed it.

**Change:** the run stores the whole `Resize`, so `take` needs no access to the tree and has no case
that can fail. `NewSize` and `ArrangementTree::placed_size` are gone.

```rust
entries: SecondaryMap<LayoutItemKey, Option<Resize>>,
```

**This is a simplification, not a speedup.** Taking the sizes gets faster, but the layout run gets
slower by as much, because it writes larger entries. The first series of measurements timed only the
taking. Measured again on 2026-12-28 with both parts, resizing 200 panels with two items each:

| | Layout run | Size walk | Together |
|---|---:|---:|---:|
| Before | 33.8 µs | 2.3 µs | 36.2 µs |
| Size in `NewSize` | 35.0 µs | 1.3 µs | 36.4 µs |
| `Option<Resize>` | 35.0 µs | 1.4 µs | 36.4 µs |

The run also decides whether a size animates.

### 5. Skip regular instances in a window resize (optional)

**Today:** a window resize visits the control of every instance, although only those in Full Screen
Mode follow the window
([`update_all_view_sizes`](../desktop/src/desktop_system/fullscreen.rs)).

**Change:** it checks the mode first. This saved 21 µs of 32 µs at 200 instances and 82 µs of 153 µs
at 800, for about 15 lines, while each instance was still looked up. Setting all view sizes now
takes 6.6 µs and 29 µs, so less is left to save. The resize still visits every instance, which the
code already names as an accepted exception to incremental work. Avoiding that needs a stored set of
these instances.

## Acceptance

Each change is merged when it meets its bound:

1. **Title:** a new width that shows the same part of the title shapes nothing. Another part shapes
   only that part, however long the title is. The first cut may shape once more, and an end that
   turns out too wide adds one shaping.
2. **Hit test:** O(h) while the tree does not change, and no allocation once warm.
3. **Camera:** O(boxes framed), with one read per box.
4. **Sizes:** `Resizes::take` does not access the tree.
5. **All together:** a resize of 200 instances takes less than 0.5 ms on an Apple M4, without the
   renderer. Exceptions are the first cut of long titles, and a step in which every bar shows
   another part of its title (2 ms).

Tests count allocations instead of time, so they do not depend on the machine. Change 1 brings two,
and both failed before it:

- `a_resize_that_shows_the_same_part_of_the_title_shapes_nothing`
- `the_cost_of_a_resize_does_not_grow_with_the_hidden_part_of_the_title`

## To check before merging

- **A possible slowdown of the window resize.** With 800 instances, 149 µs became 163 to 167 µs in
  builds with change 2 or 3. Change 3 does not touch that path, so the compiler may have arranged
  the code differently. This is not proven.
- **How often a hit test directly follows a layout run.** That decides between 14.5 and 45 µs.
- **The renderer and the applications.** They are not part of any number here. A resize of 200 views
  makes 200 applications draw again, which may cost more than everything above.

## Rejected

- **One borrow for a batch of boxes.** The camera on the root project became 13 to 21 % slower,
  because the items have to be collected first. A closure or iterator passed by the caller could
  also touch a layout item during the borrow, which panics.
- **Finding the cut of a title by bisection.** 200 cut titles still take 8.6 to 15.6 ms, and a title
  that fits gains nothing.
- **Cutting glyphs out of the shaped title** instead of shaping the shown end. The result would be
  wrong for joined scripts such as Arabic.
- **Fitting titles only after a resize ended, or only for visible bars.** Both avoid the cost in
  some cases instead of removing it, and both need more state.
- **Speeding up the layout run further.** Two changes on 2026-12-29 took it from 121 to 80 µs for
  all 600 controls of the benchmark
  ([ADR 0055](adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#performance)). A
  control with only one part could also do without a layout item of its own, which saves about 11 µs
  more. Then a control that holds only another control would share its id. Keeping the measured
  sizes in a table of their own saves 3 µs.

## How it was measured

- Apple M4, release build, one thread, with CosmicText. With Parley the slowest title case took 368
  ms before change 1 and takes 0.17 ms after it.
- The bounds of 2 ms and 7 ms for titles hold with CosmicText only. With Parley and 200 titles of
  169 characters, a step in which each bar shows another part takes 4.2 ms, and the first cut 13 ms
  (measured 2026-12-29).
- The desktop has 5 projects with 40 or 160 launchers each, and one instance per launcher. The visor
  case has one launcher with all instances.
- The panels are 2560 × 1536 px. The measurements of changes 2 to 4 use short titles, so that
  fitting them does not hide the tree.
- The tests drive the real event and transaction code of the desktop in an isolated copy. The
  numbers of changes 1 and 5 come from another series than those of 2 to 4, so they do not add up
  exactly.
