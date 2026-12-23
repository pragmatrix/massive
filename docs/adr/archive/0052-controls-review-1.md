# Review of ADR 0052 (Controls)

Review findings for [ADR 0052](0052-controls.md) and its companion updates in
[ADR 0046](../0046-projects-and-launchers-are-layout-stages.md),
[GLOSSARY.md](../../../GLOSSARY.md), and [ROADMAP.md](../../../ROADMAP.md).
The shift from a queued layout change processor to a task-local arrangement tree that controls
change directly removes duplicate child lists and per-pass boxing.
`ReservedId<T>`, `LifetimeProcessor`, and post-subtree `Entry::Follow` align with
`StructuralAnimations`.
The twelve issues below need decisions or fixes before Phase 3 proceeds.

## High

### 1. Task-local drop-order impossibility for `current_layout::install` and `exit()`

- **Where:** [0052-controls.md](0052-controls.md#L395-L403),
  [L991-L992](0052-controls.md#L991-L992),
  [task_context.rs](../../../applications/src/task_context.rs#L88-L123),
  [instance_host.rs](../../../shell/src/instance_host.rs#L101-L108),
  [current_queue.rs](../../../scene/src/current_queue.rs#L37-L51),
  [current_layout.rs](../../../desktop/src/arrangement_tree/current_layout.rs#L138).
- **Problem:** The design requires three task-locals to nest strictly as `CHANGES`, then
  `current_layout`, then `ANIMATION` (which owns `MovementRuntime`).
  The arrangement tree must drop inside `CHANGES` because its rows own `Handle<Location>`,
  `Handle<Transform>`, and `ReservedId<Location>`, whose `Drop` implementations send into
  `CHANGES`.
  The arrangement tree must also drop outside `ANIMATION` because `exit(control)` hands controls
  that own `LayoutItem` handles to `Movement::release_when_settled`, so `MovementRuntime::drop`
  drops `LayoutItem` handles during teardown.
  Today `task_context::with_context_and_final_changes` installs `CHANGES` and `ANIMATION` together
  in `massive-shell` before `DesktopEnvironment::run_desktop` runs, and `massive-shell` does not
  depend on `massive-desktop`.
  Installing `current_layout` inside `run_desktop`, as `with_layout_task` in `current_layout.rs`
  currently does, drops the arrangement tree before `MovementRuntime`.
  Installing `current_layout` outside `with_context_and_final_changes` drops scene handles after
  `CHANGES` is gone.
- **Related gap in `exit()`:** A placement visibility fade runs as a structural animation in the
  renderer rather than as a client-side `Movement`.
  No `Movement` handle exists to call `release_when_settled` on unless `lay_out()` mounts a
  synthetic timer movement just to hold the control.
  Routing exited controls through `MovementRuntime` also forces `Send + Sync` onto single-task
  controls and runs their `Drop` while `ANIMATION` is mutably borrowed in `apply_animations`.
- **Direction:** Either let `TaskContext` drop or drain `MovementRuntime` before inner task-locals
  exit, or keep exited controls owned by the arrangement tree (or desktop) with a timer or deadline
  so `MovementRuntime` never owns `LayoutItem` handles.

### 2. The `take_resize()` assertion contradicts both its timing and pure composite controls

- **Where:** [0052-controls.md](0052-controls.md#L334-L335),
  [L368](0052-controls.md#L368),
  [L912-L922](0052-controls.md#L912-L922),
  [L974](0052-controls.md#L974).
- **Problem (timing):** ADR 0052 states that a layout run asserts at its end that every control
  took the resizes it made.
  Controls call `take_resize()` inside `Control::apply_layout()`, which runs after `lay_out()`
  returns.
  Checking at the start of the next run would miss single-run transactions and tests unless there is
  an explicit check after `apply_layout()`.
- **Problem (scope):** The ADR's own `PanelControl::apply_layout` example never calls
  `take_resize()` on `self.item`.
  The same is true for `DesktopControl`, `ProjectControl`, `Matrix`, `LauncherControl`, `Visor`,
  `Badge`, and `HoverOutline`.
  Asserting that every resized item was taken would panic on every pure composite and fixed-size
  leaf, or force `let _ = self.item.take_resize();` boilerplate across every control.
- **Direction:** Track and assert unclaimed resizes only for layout items that opt into resize
  delivery (or distinguish size-observing items from pure arrangements and fixed-size leaves), and
  run the assertion after `apply_layout()` finishes.

### 3. `Ungroup` through plain `exit()` contradicts an existing behavioral test

- **Where:** [0052-controls.md](0052-controls.md#L386-L388),
  [L1023](0052-controls.md#L1023),
  [project_presenter.rs](../../desktop/src/projects/project_presenter.rs#L78-L100),
  [configuration.rs](../../../desktop/src/desktop_system/system_tests/configuration.rs#L388-L458).
- **Problem:** ADR 0052 specifies that `Ungroup` hands the removed project to `exit`, so its header
  fades out where it was while the ungrouped slot moves.
  Phase 4 verification claims that all behavioral desktop system tests stay intact.
  Today `ProjectPresenter::fade_out_attached_to` attaches the removed project to its moved slot so
  the header moves with its former content while fading out, and
  `an_ungrouped_project_stays_on_its_content_while_it_fades_out` pins that behavior.
- **Direction:** Decide explicitly whether ADR 0052 changes `Ungroup` to fade out in place (and
  updates that test in Phase 4) or provides a way for an exiting control to stay attached to a
  moving item while fading.

### 4. `HostedView::drop` and `view_alpha` cannot both own `view_parent_location`

- **Where:** [0052-controls.md](0052-controls.md#L560-L582),
  [instance_presenter.rs](../../desktop/src/instance_presenter.rs#L236-L239),
  [handle.rs](../../../scene/src/handle.rs#L16).
- **Problem:** `Handle<Location>` has a single owner and does not implement `Clone`.
  Starting the `view_alpha` movement on `view_parent_location` moves `view_parent_location` into
  the movement closure inside `MovementRuntime`, so `HostedView::drop` cannot call
  `view_parent_location.set_parent(LocationSpace::World)` before `self.item` drops.
  Dropping the movement alone does not release `view_parent_location` either, because the spawned
  instance's `view_location` keeps `view_parent_location` alive in `LifetimeProcessor`, which would
  cause `Change::Discard` to panic when `self.item` drops before a layout run.
- **Direction:** Put `view_alpha` on an intermediate `fade_location` between `self.item.location()`
  and `view_parent_location`, and keep `view_parent_location` directly on `HostedView` so
  `HostedView::drop` resets it to `(LocationSpace::World, alpha = 0.0)` synchronously.
  Also note that same-batch drop safety for movement-owned child locations (such as
  `TitleBar::fade_location`) depends on `MovementRuntime::run_actions()` running before the scene
  change batch drains.

### 5. Hit-testing clip pruning contradicts anchored popovers staying hittable

- **Where:** [0052-controls.md](0052-controls.md#L541-L545).
- **Problem:** ADR 0052 states that clipping follows containment and not anchoring, so a popover
  anchored to an item inside a clipped list stays hittable.
  Immediately afterward, it states that hit testing walks from each space's anchored roots and
  skips subtrees outside a clip.
  If the pointer lies over a popover that extends outside the clipped list's box, skipping the
  list's subtree on a clip miss skips the anchor item and never tests the popover.
- **Direction:** Walk `Anchor::Item` roots separately (inheriting visibility along the anchor
  chain, while applying clips only along containment links inside each anchored subtree), or track
  whether a clipped subtree has anchored descendants so a clip miss skips contained hit boxes
  without skipping descent to anchored items.

## Medium

### 6. Unspecified `exit(control)` edge cases

- **Where:** [0052-controls.md](0052-controls.md#L336-L340),
  [L354-L356](0052-controls.md#L354-L356),
  [L389-L403](0052-controls.md#L389-L403),
  [L509-L514](0052-controls.md#L509-L514).
- **Scene parent while fading:** `exit` detaches the control's layout item at once, and settled
  transforms are composed on demand from parent and anchor links rather than stored.
  Unless `exit` captures `(space, settled_transform)` before detaching and the layout run reparents
  the fading `Location` to `LocationParent::Root(space)` at that transform, leaving the location
  under its old parent drags the fading control sideways whenever the old parent moves in the same
  transaction.
- **Portals:** `exit` detaches only `control.layout_item()`.
  Any portal owned by the exiting control or by one of its child controls stays attached in its
  overlay at alpha `1.0` and stays hittable, routing hits through its owner link back to an
  already-removed target.
- **Step-5 ordering:** Never-shown exited controls drop after the tree borrow ends.
  Step 5's fallback that creates remaining reserved locations at alpha `0` must skip exiting items,
  or it will create and immediately delete scene locations for controls about to be dropped.

### 7. Layout item lifecycle blurs step-5 location creation and hidden first placements

- **Where:** [0052-controls.md](0052-controls.md#L254-L259),
  [L354-L356](0052-controls.md#L354-L356),
  [L395-L410](0052-controls.md#L395-L410).
- **Problem (previously detached items with `Entry::From`):** Step 5 creates every unsubmitted
  `ReservedId<Location>` at `(LocationSpace::World, Transform::IDENTITY, alpha = 0.0)`.
  If a detached item is later attached with `Entry::From(origin)`, its `Location` already exists,
  so the layout run cannot create it at `origin`.
  It must instead emit a plain `Update` to `(parent, origin, visible)` (which also moves the
  location into the target root space before `assert_same_root_space`) followed by
  `LocationTransition::Animate`.
- **Problem ("shown" is overloaded):** The ADR uses "shown" across `animation_mode()`, `exit()`,
  `settled()`, and re-parenting without separating never-placed items (whose location step 5 may
  still have created at alpha `0`), items placed invisibly (such as a panel in a collapsed visor),
  and items placed visibly.
  For example, it is unspecified whether exiting a panel that was placed invisibly in a collapsed
  visor drops it immediately or runs an invisible fade.
- **Direction:** Separate location submission state (`Reserved` vs. `Live`) from placement state
  (`Unplaced` vs. `Placed { visible }`) so every branch is explicit.

### 8. `Resize` complects a size value with a hidden RAII `SnapScope`

- **Where:** [0052-controls.md](0052-controls.md#L238-L246),
  [L772-L786](0052-controls.md#L772-L786).
- **Problem:** `Resize { pub size: Size3, first_size_snaps: Option<SnapScope> }` creates two silent
  failure modes:
  - Extracting `size` inline, such as `if let Some(size) = self.item.take_resize().map(|r| r.size)`,
    drops the `SnapScope` before `set_size` runs and silently animates the control's first
    appearance.
  - Holding `resize` in scope across `self.child.apply_layout()` leaks the parent's first-placement
    `SnapScope` into already-shown re-parented children (such as slots moved into a new `Group`
    project).
- **Direction:** Replace `take_resize() -> Option<Resize>` with a scoped callback such as
  `apply_resize(|size| { ... })` so the `SnapScope` wraps only the control's own resize logic.

### 9. Arrangement and anchoring API gaps

- **Where:** [0052-controls.md](0052-controls.md#L294-L317),
  [L345-L353](0052-controls.md#L345-L353),
  [L788-L845](0052-controls.md#L788-L845),
  [matrix_layout.rs](../../desktop/src/projects/matrix_layout.rs#L233-L237).
- **Updating per-child inputs:** `Arrangement<L>` provides `insert_at` and `update(|rule| ...)`,
  but has no `set_child_input(&mut self, child: &LayoutItem, input)` or `update_child`.
  For `SwapSlots`, `RelocateSlots`, in-project `MoveSlot`, or `Visor` panel metadata updates, a
  control must either track child indices itself or re-call `insert_at` on an already-present child.
  When `insert_at` moves a child within the same arrangement, it is also unspecified whether
  `position` counts before or after removing the child from its old slot.
  In addition, `Matrix`'s per-child input needs the slot kind (`Project` vs. `Launcher`) alongside
  `SlotPosition` so `Matrix` applies `project_scale` only to nested projects.
- **`Arrangement::update` dirtying:** Because `Layouter` does not require `PartialEq`, `update`
  must mark the arrangement dirty unconditionally, triggering `Layout`, `UpdateDesiredCamera`, and
  `UpdateHover` even when nothing changed, unless callers guard it or the closure returns whether
  it changed inputs.
- **Anchored root sizing, cycles, and stale `Follow`:** Steps 3 and 4 should cover an anchored root
  whose own measured size changes (it must adopt its measured size as its placed size, recompute
  its `Anchoring` transform via `item_point`, and re-place its children and dependents).
  Cycle detection is unspecified for `insert_at`, `anchor_to` (including mixed containment and
  anchoring cycles), and `owned_by`, each of which would otherwise loop forever during walks.
  Stale-ref handling should also specify `Entry::Follow(stale_ref)` and a leader dropped before the
  layout run.
- **Trait bound detail:** `Leaf` and `Arrangement<L>` list `Deref<Target = LayoutItem>`, but all
  mutating methods on `LayoutItem` require `DerefMut` as well.

## Low

### 10. Stale per-frame rule for `window_size`

- **Where:** [0052-controls.md](0052-controls.md#L306-L309),
  [0046-projects-and-launchers-are-layout-stages.md](../0046-projects-and-launchers-are-layout-stages.md#L344-L346).
- **Problem:** The rule forbidding per-frame values such as `window_size` as rule inputs because
  they would re-measure an arrangement on every frame is left over from when `LayoutChange::Inputs`
  re-boxed the layouter on every frame.
  With in-place `Arrangement::update`, there is no allocation, and `Leaf::set_measured` also
  re-measures its parent arrangement on every frame.
  Conversely, giving `DesktopControl` a camera-space viewport `Leaf` measured at `window_size`
  would make `Anchoring::anchor_point` useful for `Badge` and ADR 0054's `FinderControl`, because
  `Anchor::Space(LocationSpace::Camera)` has zero box size.

### 11. `ProjectControl` holding `last_focused_slot` complects focus state into a visual control

- **Where:** [0052-controls.md](0052-controls.md#L177-L178),
  [L614](0052-controls.md#L614),
  [navigation.rs](../../../desktop/src/desktop_system/navigation.rs#L190),
  [focus_targets.rs](../../../desktop/src/desktop_system/navigation/focus_targets.rs#L79),
  [event_forwarding.rs](../../../desktop/src/desktop_system/event_forwarding.rs#L126).
- **Problem:** `center_visor_view` moves to `InstanceStore` so focus on re-entry reads desktop-core
  state, while `last_focused_slot` (read and written solely by navigation and event forwarding)
  stays on `ProjectControl`.
- **Direction:** Move `last_focused_slot` into desktop-core state keyed by `ProjectId` so
  `ProjectControl` stays purely visual and focus navigation does not traverse the control tree.

### 12. Status and cross-document drift

- **Phase 2 is already implemented:** [0052-controls.md](0052-controls.md#L9),
  [L935](0052-controls.md#L935), and [ROADMAP.md](../../../ROADMAP.md#L175) still list Phase 2 as
  pending, though [reserved_id.rs](../../scene/src/reserved_id.rs) and
  [lifetime_processor.rs](../../../scene/src/lifetime_processor.rs) already implement and test it.
- **Removed terms remain in companion documents:** [ROADMAP.md](../../../ROADMAP.md#L173) and
  [L178](../../../ROADMAP.md#L178) still use "layout processor", which [GLOSSARY.md](../../../GLOSSARY.md#L561)
  now places on the `_Avoid_` list.
  [0046-projects-and-launchers-are-layout-stages.md](../0046-projects-and-launchers-are-layout-stages.md#L96-L106)
  still describes *"one in-task layout processor over a layout change queue"* right after the note
  saying layout is not a change processor, cites removed glossary terms (`layout change`,
  `layout events`, `layout processor`), and keeps `Direct`, `LayoutItemChange::Children`,
  `LayoutProcessor::item_path`, and `DesktopControl::target_at` in later sections.
  [0054-the-desktop-finder-searches-what-views-show.md](../0054-the-desktop-finder-searches-what-views-show.md#L30)
  and [L50](../0054-the-desktop-finder-searches-what-views-show.md#L50) still refer to `Direct`
  controls instead of anchored controls.
