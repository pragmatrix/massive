# Review of ADR 0052 (Controls), second review

Reviewed on 2026-12-19: the working tree of [0052-controls.md](0052-controls.md), uncommitted
on `df847446`. It was read against the code, [GLOSSARY.md](../../../GLOSSARY.md),
[ROADMAP.md](../../../ROADMAP.md), and ADRs 0046, 0050 and 0053. This review was written without reading
[0052-controls-review-1.md](0052-controls-review-1.md), so the two may overlap.

Every `L…` link points into the ADR. Items are numbered `<section>.<n>`.

**How it was checked.** All 57 relative links and line anchors of the ADR were resolved. The
design was walked through these scenarios by hand: a control created and dropped in one
transaction, an exit with a portal, an exit followed by an ancestor's move, a first size in a
composite, a reorder inside one arrangement, a slot shift, an item attached one transaction after
its creation, layout work made by an effect, and a popover coplanar with its anchor. No code was
run.

## 1. Verdict

Blocking issues found: 2.1 to 2.5 are gaps in the contract that Phase 3 builds every control and
the layout run on.

Most likely wrong: 2.2. A renderer test settles it: fade a location to alpha 0, move its parent
halfway through, and compare when the fade ends with start + duration.

## 2. Findings

### 2.1 [high] The check that every resize is taken contradicts the ADR's own `apply_layout`

- [L334](0052-controls.md#L334-L335) says a run asserts that every control took the resizes it
  made, and [L974](0052-controls.md#L974) plans a test for it.
- The example at [L915](0052-controls.md#L915-L921) never takes the resize of `PanelControl`'s
  own `VStack` item, and the default `apply_layout` at [L905](0052-controls.md#L905) takes
  none. `Matrix`, `Visor` and `Layered` items have no size-dependent state to apply either.
- "At its end" cannot hold. `apply_layout` runs after the run
  ([L368](0052-controls.md#L368)), so only a later run can check, and step 1
  ([L343](0052-controls.md#L343)) skips a run when nothing changed.
- **Scenario:** the first composite written like the example panics once its arrangement is
  resized.
- **Fix direction:** say which items produce a `Resize`, and run the check at the end of the
  `Layout` effect's loop.

### 2.2 [medium] An exited control can drop in the middle of its fade

- [L395](0052-controls.md#L395-L399) fades the location in the renderer and keeps the control
  alive through `Movement::release_when_settled`. That drops at a fixed time, set when the movement
  last animated ([movement_runtime.rs:171](../../../animation/src/movement_runtime.rs#L171-L173),
  [:209](../../../animation/src/movement_runtime.rs#L209-L213)).
- The renderer retargets every animating location whose root-space target changed. A retarget
  without a transition restarts at the current animation time with the full duration
  ([structural_animations.rs:212](../../../renderer/src/scene/structural_animations.rs#L212-L221),
  [:355](../../../renderer/src/scene/structural_animations.rs#L355-L364),
  [animated.rs:92](../../../motion/src/animated.rs#L92-L106)).
- **Scenario:** remove a launcher, which fades under its project's matrix. Inside the fade, a
  second edit moves the project, such as a second removal that changes the column count. The fade
  restarts, the timer does not, and the control with its locations drops at partial alpha.
- **Also open:** which movement the run releases. `release_when_settled` drops at once for a
  movement that is not animating
  ([movement_runtime.rs:168](../../../animation/src/movement_runtime.rs#L168-L170)), so it needs one that
  animates exactly as long as the fade.
- **Fix direction:** tie the drop to the end of the fade, or fade through a client-side movement
  whose end the control's lifetime already follows.

### 2.3 [medium] `exit` does not cover a control's portals

- [L392](0052-controls.md#L392-L396) detaches and fades the control's layout item, the
  outermost one ([L901](0052-controls.md#L901-L902)). A portal hangs elsewhere, and its
  location is a child of its anchor's location ([L303](0052-controls.md#L303-L304),
  [L318](0052-controls.md#L318-L330)).
- **Scenario:** an instance with a HUD badge or an open tooltip closes with a fade. The portal
  stays at full alpha until the control drops, then disappears at once.
- A click on the portal routes along `owned_by` to the exited item, whose hit target is still
  stored. `nearest_target` then returns a `DesktopTarget` that
  [L393](0052-controls.md#L393-L394) says is gone.
- This contradicts "with no exit code of its own" ([L389](0052-controls.md#L389)).
- **Fix direction:** `exit` follows the owner links, and `nearest_target` stops at a detached
  owner.

### 2.4 [medium] The first size snaps the whole task, not the item

- `Resize` holds a `SnapScope` while it lives ([L241](0052-controls.md#L241-L242),
  [L786](0052-controls.md#L786)). Snap scopes count per task
  ([animation_coordinator.rs:199](../../../animation/src/animation_coordinator.rs#L199-L205)), so
  everything queued while a `Resize` lives snaps.
- **Scenario:** `Group` in an animating transaction. The new `ProjectControl` takes its first
  `Resize` and, still holding it, calls `apply_layout` on the `LauncherControl` that moved in. The
  launcher's later resize snaps instead of animating.
- Nothing in [L238](0052-controls.md#L238-L242) or in the trait doc tells a control to drop the
  `Resize` before it descends.
- **Fix direction:** state the rule and show it in the example, or hand the size to a closure so
  the scope cannot span the child calls.

### 2.5 [medium] A child's input cannot be changed in place, and a reorder is undefined

- A per-child input enters only through `insert_at` ([L310](0052-controls.md#L310-L317),
  [L806](0052-controls.md#L806)), and `Arrangement::update` is for a rule's "other inputs".
- `Cmd+N` and slot moves shift the `SlotPosition` of displaced slots that keep their place in the
  child order ([GLOSSARY.md:44](../../../GLOSSARY.md#L44), [:196](../../../GLOSSARY.md#L196)).
- Not stated:
  - whether a second `insert_at` at the same position is the way to change an input;
  - whether `update`'s closure may rewrite per-child inputs;
  - whether `position` counts before or after the removal when the child is already in the same
    arrangement;
  - what `position: usize` means next to a sparse `SlotPosition`.

### 2.6 [medium] The status is stale, because Phase 2 is built

- [L9](0052-controls.md#L9) names only Phase 1, [L935](0052-controls.md#L935) carries no
  marker, and [ROADMAP.md:175](../../../ROADMAP.md#L175) lists "Phase 2 onward" as open.
- The code exists: [reserved_id.rs](../../scene/src/reserved_id.rs) and
  [lifetime_processor.rs:170](../../../scene/src/lifetime_processor.rs#L170-L193) (commit `277f06ec`).
- Phase 3's `Layouter` and `LayoutScratch` exist too
  ([layouters.rs:22](../../../layout/src/layouters.rs#L22-L41)).

### 2.7 [medium] The tie-break depth is undefined for anchored items

- `scene_depth` is the nesting depth, 0 at a root ([L537](0052-controls.md#L537-L538)), and
  anchoring "makes the item a root" ([L297](0052-controls.md#L297)).
- **Scenario:** if an item anchored to another item has depth 0, a popover coplanar with its
  anchor loses to it and to everything nested, while [L543](0052-controls.md#L543) says it
  stays hittable.
- Equal layer and equal depth have no rule, so the fold's winner depends on the walk order.
- The epsilon comparison is not transitive, so the reason [L535](0052-controls.md#L535) gives
  against `sort_by` applies to the fold too.
- **Fix direction:** count depth along anchor links, and add a last deterministic tie-break.

### 2.8 [medium] The lookup of internal parts and the reads they need are missing

- [L170](0052-controls.md#L170-L174) deletes `ProjectPart` and `InstancePart`.
  [L209](0052-controls.md#L209-L211) says `layout_item_of(&target, …)` "reaches `TitleBar` and
  `Matrix`", which a 5-variant `DesktopTarget` cannot name.
- Readers that need them:
  - [zoom_geometry.rs:146](../../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L146-L149)
    reads the title bar's scale;
  - [matrix_layout.rs:96](../../desktop/src/projects/matrix_layout.rs#L96-L104) reads the matrix's
    placement, its measured size and its children's sizes, which are the arguments of
    `matrix_area_box` at [L223](0052-controls.md#L223-L224);
  - about 70 test sites ([L1025](0052-controls.md#L1025)).
- The API offers `settled()` only ([L738](0052-controls.md#L738)). It has no read of a
  measured size or of children.
- Related: `Hit.local_pos` is local to the hit item, such as the title bar. A drag capture then
  projects onto the item that `layout_item_of` gives for `Instance`, the panel. One gesture reports
  positions in two frames.

### Low

- **2.9 Nothing checks that a transaction leaves no layout work behind.**
  [L366](0052-controls.md#L366-L367) marks `Layout` only for work the changes left. An effect
  after `Layout`, or one not ordered to it, that touches a layout item leaves it for the next
  transaction. A new item then reaches the lifetime processor with visuals on a location that was
  never created and panics there
  ([lifetime_processor.rs:186](../../../scene/src/lifetime_processor.rs#L186-L192)), far from the cause.
  Fix direction: assert `!needs_layout()` at the end of a transaction.
- **2.10 The `Layout` loop has no bound, and the count of runs is told three ways.**
  [L341](0052-controls.md#L341) and [GLOSSARY.md:560](../../../GLOSSARY.md#L560) say one run per
  transaction, while [L368](0052-controls.md#L368-L370) loops. A control whose measurement
  depends on its size can oscillate. `HostedView` sends `ViewEvent::Resized` on every take
  ([L583](0052-controls.md#L583-L587)), so an intermediate size reaches the application, where
  today the effect sends once after layout settled.
- **2.11 The reason for the per-frame rule does not separate the two paths.**
  [L306](0052-controls.md#L306-L309) forbids a rule input because it "would re-measure its
  arrangement on every frame". A leaf's measured size re-measures its parent arrangement too
  ([L345](0052-controls.md#L345-L347)). "Phase 4 decides which leaf holds the window size"
  leaves the rule's main case open.
- **2.12 `last_focused_slot` stays in `ProjectControl`** ([L614](0052-controls.md#L614)).
  [L176](0052-controls.md#L176-L178) moves `center_visor_view` to `InstanceStore` "so focus on
  re-entry reads desktop-core state". Navigation reads the slot
  ([focus_targets.rs:79](../../../desktop/src/desktop_system/navigation/focus_targets.rs#L79),
  [navigation.rs:190](../../../desktop/src/desktop_system/navigation.rs#L190)), so restoring the focus
  still needs the control tree.
- **2.13 A location has three states, and the run names two.** Step 5
  ([L354](0052-controls.md#L354-L356)) creates the location of an item that no run placed, at
  alpha 0. Step 4 ([L349](0052-controls.md#L349)) and
  [L381](0052-controls.md#L381-L382) say the first placement creates it. For an item created in
  one transaction and attached in a later one, the first placement updates an existing location,
  and `Entry::From` is unspecified for that. "Shown" means placed
  ([L255](0052-controls.md#L255), [L736](0052-controls.md#L736)), so a hidden placement
  "shows" the item.
- **2.14 The trajectory claim holds only at constant size.**
  [L502](0052-controls.md#L502-L504) claims the same trajectory for origin and center pivots.
  [interpolatable.rs:87](../../../motion/src/interpolatable.rs#L87-L89) says both ends need the same
  pivot, so a move with a resize differs.
- **2.15 `COPLANAR_T_EPSILON` has no derivation** ([L536](0052-controls.md#L536)).
  [AGENTS.md](../../../AGENTS.md) puts thresholds picked by taste into the desktop policy, and the module
  has zero desktop imports ([L724](0052-controls.md#L724-L726)). Pass it in as `install` takes
  its duration, or derive it.
- **2.16 `Layouter` and `ArrangementRule` are two traits with one consumer**
  ([L689](0052-controls.md#L689-L705), [L800](0052-controls.md#L800)). The default
  `child_inserted` drops a non-unit input without a compile error.
  [GLOSSARY.md:552](../../../GLOSSARY.md#L552) gives the per-child input to the layouter, and the ADR
  calls the same thing a "rule".
- **2.17 The boot replay exemption has no reason.** [L196](0052-controls.md#L196-L197) exempts
  boot replay from the check that the control tree matches the topology. The replay ends inside
  the `Setup` transaction ([L596](0052-controls.md#L596-L597)), so a check at its end holds
  too.

## 3. Comment Audit

The wording of the ADR, against the comment rules of the code standards, the ADR format, and the
glossary.

- **3.1** [L519](0052-controls.md#L519) links `GLOSSARY.md#L148`, which is now "Zoom level".
  The sentence it cites is in "Hover target" at [GLOSSARY.md:160](../../../GLOSSARY.md#L160). Link the
  term without a line.
- **3.2** [L336](0052-controls.md#L336-L338) uses "detached item" as a state.
  [GLOSSARY.md:577](../../../GLOSSARY.md#L577) lists it under Portal's `_Avoid_`. Define the state in
  the glossary or rename it.
- **3.3** Bare "item" throughout, such as [L204](0052-controls.md#L204),
  [L295](0052-controls.md#L295) and [L345](0052-controls.md#L345).
  [GLOSSARY.md:557](../../../GLOSSARY.md#L557) avoids "item (alone)". The glossary's own Owner,
  Anchoring and Portal entries do the same, so relax the rule or fix both.
- **3.4** New terms without a glossary entry: exit and exited control
  ([L389](0052-controls.md#L389-L403)), size walk and resize stamp
  ([L270](0052-controls.md#L270-L275)), rule ([L310](0052-controls.md#L310)), and shown
  ([L255](0052-controls.md#L255)). [GLOSSARY.md:185](../../../GLOSSARY.md#L185) also avoids "exit"
  for Escape.
- **3.5** `LauncherTile` ([L156](0052-controls.md#L156) and on) uses "tile", which
  [GLOSSARY.md:33](../../../GLOSSARY.md#L33) avoids for a slot.
- **3.6** Avoided words:
  - "every frame" ([L306](0052-controls.md#L306), [L793](0052-controls.md#L793),
    [L1084](0052-controls.md#L1084)), against [GLOSSARY.md:517](../../../GLOSSARY.md#L517);
  - "same-batch" and "end-of-batch" ([L25](0052-controls.md#L25),
    [L420](0052-controls.md#L420), [L939](0052-controls.md#L939)), against
    [GLOSSARY.md:503](../../../GLOSSARY.md#L503);
  - "Structural location animations" ([L484](0052-controls.md#L484)), against
    [GLOSSARY.md:273](../../../GLOSSARY.md#L273).
- **3.7** "desktop core" ([L20](0052-controls.md#L20), [L183](0052-controls.md#L183),
  [L1003](0052-controls.md#L1003)) is defined only in ADR 0046. Link it or define it.
- **3.8** [L1129](0052-controls.md#L1129-L1131) rejects the stored table "because reads happen
  per pointer move", which reads as a reason for it. Suggested: "Rejected, because a read happens
  only once per pointer move, while a move-only run would rewrite every row below the moved item."
- **3.9** [L883](0052-controls.md#L883-L885): the doc of `install` does not say what
  `duration` and `interpolation` are for. Suggested: "Runs `future` with an empty arrangement
  tree, whose layout runs animate with `duration` and `interpolation`."
- **3.10** [L142](0052-controls.md#L142-L145) says `Entry` "already exists" with
  `Entry::Follow`. Today's variant is `Entry::Following`
  ([structural_location.rs:54](../../desktop/src/structural_location.rs#L54)).
- **3.11** [L3](0052-controls.md#L3-L5): the Solves sentence carries mechanism
  ("transaction-wide animation decisions", "per-control first-appearance workarounds"). Suggested:
  "Everything the desktop draws, from a title bar up to the desktop itself, is a reusable 3D
  control that first becomes visible where layout puts it."
- **3.12** [L1044](0052-controls.md#L1044-L1045) names `massive/docs/security.md` from a
  client's root and prescribes an edit of the client's document. [AGENTS.md](../../../AGENTS.md) says
  massive stands on its own. Suggested: "updating `docs/security.md` in the same change".
- **3.13** Facts told twice. Keep each once and refer to it:
  - the primary `PanelControl` ([L158](0052-controls.md#L158-L161) and
    [L566](0052-controls.md#L566-L571));
  - control ownership ([L151](0052-controls.md#L151-L157) and
    [L607](0052-controls.md#L607-L620));
  - `InstanceState`'s fields ([L176](0052-controls.md#L176-L182) and
    [L626](0052-controls.md#L626-L629)).

## 4. Test Audit

The planned verification lists, against the test rules of the code standards.

- **4.1** No planned test is unrequested. Each one pins a rule, an ordering or a panic.
- **4.2** Missing, each required by a counter-intuitive rule above:
  - a first size that does not snap a child's later resize (2.4);
  - an exit with a portal (2.3);
  - an exited control that survives an ancestor's move during its fade (2.2);
  - a reorder inside one arrangement, and a changed child input (2.5);
  - a coplanar hit between an anchored item and its anchor (2.7);
  - the bound of the `Layout` loop (2.10).
- **4.3** Hit testing has no acceptance criterion. [L544](0052-controls.md#L544-L547) says it
  "stays fast at desktop scale", while the layout run gets a counting-allocator test
  ([L982](0052-controls.md#L982-L983)). It runs per pointer move with one 4×4 inverse per
  candidate, so the house standard for hot paths asks for a bound or a benchmark.

## 5. Outside scope

Noticed, not reviewed.

- **5.1** [ADR 0046](../0046-projects-and-launchers-are-layout-stages.md) still describes the
  layout processor and its queue outside the one replaced section
  ([L128](../0046-projects-and-launchers-are-layout-stages.md#L128-L131)):
  - its Terms list glossary entries that no longer exist
    ([L103](../0046-projects-and-launchers-are-layout-stages.md#L103-L106));
  - its `Layouter` signature has no scratch
    ([L304](../0046-projects-and-launchers-are-layout-stages.md#L304-L307));
  - its Steps 1 and 2 name `LayoutProcessor` and `target_at`
    ([L482](../0046-projects-and-launchers-are-layout-stages.md#L482-L493));
  - [L190](../0046-projects-and-launchers-are-layout-stages.md#L190-L192) contradicts ADR 0052
    ([L369](0052-controls.md#L369-L370)) on who sends `ViewEvent::Resized`, although the note
    says that part still holds.
- **5.2** [ROADMAP.md:173](../../../ROADMAP.md#L173) and [:178](../../../ROADMAP.md#L178) still say "layout
  processor".
- **5.3** [GLOSSARY.md:144](../../../GLOSSARY.md#L144) cites this ADR for "Effects never make structural
  changes", which the ADR never states.
- **5.4** [layouters.rs:19](../../../layout/src/layouters.rs#L19-L21) and
  [:36](../../../layout/src/layouters.rs#L36-L37) still name the layout processor and the layout change
  queue.
- **5.5** Not reviewed: [desktop/src/controls/](../../../desktop/src/controls), which Phase 3 replaces,
  and the uncommitted change in [layout/src/lib.rs](../../../layout/src/lib.rs).
