# Controls

**Solves:** What the desktop draws and arranges, from a title bar up to the desktop itself, becomes
a reusable 3D control that first appears at its laid-out place and follows transaction-wide
animation decisions without per-control first-appearance workarounds.

## Status: proposed

Phase 1 (snap scopes and 3D box/ray geometry) is implemented. Designed together with
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md) (proposed), where both ADRs define one
unified architecture for controls, arrangements, pure 3D layouters, the in-task layout processor,
and non-hierarchical 3D ray hit testing. Amends
[ADR 0011](0011-desktop-is-a-fractal-of-projects-in-slots.md), replacing `Aggregates`' flat
presenter maps with a recursive control tree and adding a content-to-slot index on
`RuntimeConfiguration`. Amends
[ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), moving the title bar
inside `PanelControl` while preserving its click selection on the instance via
`PanelControl::target_at`. Amends
[ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md), moving
desktop, project, and launcher key handlers into the desktop core keyed by target. Amends
[ADR 0022](archive/0022-presenters-own-the-layout-of-their-targets.md) and
[ADR 0045](0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md), replacing presenters and visor
stages with recursive controls and `LayoutProcessor`. Amends
[ADR 0040](archive/0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md),
adding `ReservedId<T>`, `Change::Discard`, and end-of-batch validation of same-batch
retain-before-create in `LifetimeProcessor`. Amends
[ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md),
replacing `Measure`, `Place`, `ApplyPlacement`, and `LayoutZoomLevelIndicator` with
`DesktopEffect::Layout`. Amends
[ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md), where `resize_window` will mark
`Layout` and `UpdateDesiredCamera` once ADR 0053 lands (until then Phase 4 uses today's
`DesktopChange::WindowResized`). Amends
[ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md), resolving its known
limitation, replacing its root snap and `SnapPresentation` effect with snap scopes, and deleting
`StructuralLocation` and `TransitionKind::AnimateFrom`.

## Problems this ADR should solve

P6 to P12 of the [roadmap](../../ROADMAP.md), together with
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md). Phase 1 has solved P12 and, partly,
P9. P10 is solved partly (`Direct` placement lands in Phase 3, while `Anchored` placement for
popovers and tooltips is deferred). This design also keeps layout, controls, and hit testing
independent of the desktop so it prepares for P13 (the desktop as a control) and P14 (focusable
controls that take keys and IME input).

## Context

In [ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md), presenters are created
when a transaction applies its changes, before layout runs. Each presenter submits its scene handles
at construction with placeholder values that no layout chose.

- Every structural location starts at `Transform::IDENTITY` and alpha 1
  ([structural_location.rs](../../desktop/src/structural_location.rs)). `StructuralLocation`
  therefore keeps `stage: PlacementStage { Unplaced(Entry), Placed }` so its first placement does
  not animate out of that creation value, and `reparent` skips transitions while unplaced.
- `TitleBarPresenter` animates a `RatioSizedRect` in a client-side `Movement`
  ([title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs)). It starts with
  `placement: None`, submits an identity `scene_transform`, and guards `set_placement` on
  `movement.placement` being `None` so the first placement replaces the placeholder without snapping
  a concurrent `fade_in`.
- `LauncherPresenter` starts with `Size::default()` and submits a zero-sized background `Rect`
  before layout sets its real rectangle
  ([command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs),
  [launcher_presenter.rs](../../desktop/src/projects/launcher_presenter.rs)).
- `massive-scene` and `massive-renderer` carry `TransitionKind::AnimateFrom` solely so an instance
  opened from another instance can start at the originating instance's center while taking its
  starting alpha from the first placement
  ([location_transition.rs](../../scene/src/location_transition.rs),
  [structural_animations.rs](../../renderer/src/scene/structural_animations.rs)). That alpha rule
  is required for hidden first placements into a collapsed visor (see the
  [glossary](../../GLOSSARY.md)).

Presenters must also exist before layout runs because change handlers and effects call them while a
transaction applies its changes, before layout runs
([ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md)):

- Starting an instance fades its launcher out, and hiding its last one fades the launcher in
  (`fade_out` and `fade_in` in [presentation.rs](../../desktop/src/desktop_system/presentation.rs)).
- Grouping creates a project and immediately fades its header in and follows one of its slots
  ([command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs)).
- Integrating an instance's submission presents and hides views and sets their titles in the same
  submission (`present_view`, `hide_view`, and `set_view_title` on `InstancePresenter`).
- Refreshing the MCP indicators sets colors on launchers and instances and texts on project headers
  (`set_mcp_activation` and `set_header` in
  [mcp_indicator.rs](../../desktop/src/desktop_system/mcp_indicator.rs)).

An earlier draft of this ADR tried to solve these problems by restricting controls to leaves,
splitting every control into state and a mounted `Control::Scene` updated by diffing, and deferring
`StructuralLocation` creation to `ApplyPlacement`. That draft failed four roadmap requirements:

- **P6 and P13 (composite controls and desktop as a control):** Leaf-only controls could not define
  arrangements or own child controls, so `Project`, `Launcher`, `Panel`, and `Desktop` could not be
  reusable controls.
- **P8 (one command is one step, no effect-ordering workarounds):** Deferring `StructuralLocation`
  creation to `ApplyPlacement` required depth-sorting `ApplyPlacement` top-down (breaking ADR 0043's
  order independence), deferring `Reparent`, and splitting `Ungroup` before and after
  `ApplyPlacement`.
- **Scaling to complex controls and one-shot animations:** Splitting every control into state and
  `Control::Scene` and diffing all fields inside one `update(&mut scene, size)` method duplicated
  state, turned one-shot animations (`fade_in`, `Badge::show`) into sticky flags, and did not scale
  to controls with many visuals (such as a multi-line text control).
- **P11 (a change processor is one thing):** Layout remained three desktop effects (`Measure`,
  `Place`, `ApplyPlacement`) instead of one change processor over layout changes.

At the same time, massive is heading in three architectural directions that shape the unified
solution:

- **Composite reusable controls decoupled from animation control and pure layouters.** Controls
  (from `TitleBar`, `LauncherTile`, `HostedView`, and `Badge` up to `PanelControl`,
  `LauncherControl`, `ProjectControl`, and `DesktopControl`) bundle their state, visuals, movements,
  arrangements, and child controls behind one interface, with no `Control::Scene` split and no
  `animate: bool` or `snap()` methods.
- **Native 3D space (`RANK = 3`) without precision loss at deep nesting.** Massive's scene, camera
  ([pixel_camera.rs](../../geometry/src/pixel_camera.rs)), ray geometry
  ([ray.rs](../../geometry/src/ray.rs)), and layout primitives
  ([dimensional_types.rs](../../layout/src/dimensional_types.rs)) are 3D-capable. Hit testing must
  work natively in 3D while preserving precision under fractal project nesting
  ([render_geometry.rs](../../renderer/src/render_geometry.rs#L134-L136)).
- **Placement beyond one layout hierarchy (P10).** Today [hit_tester.rs](../../desktop/src/hit_tester.rs)
  walks `OrderedHierarchy` and carries `children_may_overflow()` and
  `hit_test_overflow_overlays_with_depth()` for visor panels. Camera-space badges, hover outlines,
  popovers, command palettes, connectors, and free 3D objects must be placed and hit-tested by the
  same mechanism as arranged controls.

## Decision

### Terms

The [glossary](../../GLOSSARY.md) defines **control**, **control tree**, **arrangement**,
**arrangement tree**, **layouter**, **layout item**, **layout change**, **layout events**,
**placement mode**, **settled transform**, **layout processor**, **target tree**, **structural
change**, **structural location**, **reserved id**, **entry**, and **snap scope**.
`Entry` already exists on `StructuralLocation`
([structural_location.rs](../../desktop/src/structural_location.rs#L40-L55)) and moves to
`LayoutItemHandle` here, referencing `Id<LayoutItem>` instead of `Id<Location>`.

### Composite controls in a recursive owned tree and derived `DesktopTopology`

- A control is not restricted to leaves. A control owns its state, visuals, custom `Movement`s,
  arrangements, and child controls directly.
- Controls form a **recursive owned Rust tree** (the **control tree**). `DesktopControl` owns its
  root arrangement, its root `ProjectControl`, its camera-space `Badge` (`Direct`), and its
  `HoverOutline` (a non-hittable `Direct` layout item at a fixed root placement whose rect and
  transform move in its own client-side movement because `UpdateHover` runs after `Layout`).
  `ProjectControl` owns its `TitleBar` and its child slot controls (`LauncherControl` and nested
  `ProjectControl`s). `LauncherControl` owns its `LauncherTile`, its `PanelControl`s (each owning a
  `TitleBar` and, in Phase 4, one `HostedView`), and its connector overlay in Phase 6.
  `StartInstance` immediately creates the instance's primary `PanelControl`, reserving the default
  panel size with its `TitleBar` visible showing the launcher's title before `CreateView` arrives
  ([instance_presenter.rs](../../desktop/src/instance_presenter.rs#L160-L162),
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L133-L151)).
- Fixed internal controls (`TitleBar` inside `ProjectControl` and `PanelControl`, `LauncherTile`
  inside `LauncherControl`, `Badge` and `HoverOutline` inside `DesktopControl`) live inline in their
  parent struct with zero boxing, zero downcasting, and static dispatch. Dropping a control
  automatically drops its subtree and releases every `LayoutItemHandle`, `Visual`, and `Movement`.
- Moving slots across projects (`MoveSlot`, `Group`, `Ungroup`) takes the child control out of the
  source `ProjectControl` and inserts it into the destination `ProjectControl`, avoiding dual-borrow
  conflicts on flat project maps.
- `DesktopTarget` and `FocusableTarget` collapse into one 5-variant enum naming addressable targets
  only: `Desktop`, `Project(ProjectId)`, `Launcher(LaunchProfileId)`, `Instance(InstanceId)`, and
  `View(InstanceId, ViewId)`. `ProjectPart`, `InstancePart`, `OrderedHierarchy<DesktopTarget>`,
  `TopologyChange`, and [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs) are
  deleted. Internal layout parts (`Header`, `Matrix`, `TitleBar`) live inside their owning controls.
- `DesktopTopology<'a>` becomes a zero-storage borrowed view over `(&'a RuntimeConfiguration,
  &'a InstanceStore)`, where `InstanceStore` holds `Map<InstanceId, InstanceState>`,
  `Map<LaunchProfileId, Vec<InstanceId>>`, and per-launcher `center_visor_view` (so focus on
  re-entry reads desktop-core state). `InstanceState` holds non-visual per-instance and per-view
  state: `launcher: LaunchProfileId`, views and their per-view state (creation info, title, cursor,
  IME area, view size, held keys), `KeyHandler` for instance shortcuts (`Cmd+T`, `Cmd+W`,
  `Cmd+Enter`), `pacing`, `parameters`, `full_screen`, `nested_instances`, `parent_instance`, and
  unattached `InstanceRoot`s.
- Key handling for the desktop, project, and launcher levels lives in the desktop core keyed by
  target (amending
  [ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md)), since
  those handlers read only their target id and `KeyContext`.
- `RuntimeConfiguration` maintains an O(1) content-to-slot reverse index (replacing the linear scan
  in [runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs#L868-L875)), and
  `InstanceState` stores its `launcher`. Structural changes mutate domain state
  (`RuntimeConfiguration` or `InstanceStore`) and `DesktopControl` together in one handler. Startup
  keeps the command replay and `RuntimeConfiguration`'s duplicate-id tolerance
  ([runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs#L171-L177)).
  Planning's two liveness checks
  ([configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs#L223) and
  [line 425](../../desktop/src/desktop_system/configuration_planning.rs#L425)) ask `DesktopControl`
  whether a control for the target exists. Outside boot replay, a debug check at transaction end
  verifies that the control tree matches the derived topology.
- **Pointer hits and target mapping stay in `DesktopControl`, keeping `EventRouter<DesktopTarget>`
  unchanged:**
  - `LayoutProcessor` stays non-generic and geometry-only (no `DesktopTarget`, no marks, no reverse
    target map). On a hit, `LayoutProcessor::hit_test` returns `Option<HitResult>` (`item:
    Id<LayoutItem>`, `local_pos: Vector3`, `t: f64`, `space: LocationSpace`), and
    `LayoutProcessor::item_path(item, &mut path)` fills the ancestor layout item path from root to
    hit.
  - `DesktopControl` owns both desktop-target mappings (outside the generic `Control` trait, so
    `TitleBar`, `LauncherTile`, `HostedView`, and `Badge` never know `DesktopTarget` exists).
    `DesktopControl::target_at(&path)` maps the hit layout item path to its `DesktopTarget` (with
    `PanelControl::target_at` mapping `TitleBar` hits to `DesktopTarget::Instance(id)`, preserving
    ADR 0019). `DesktopControl::layout_item_of(&target, config, instances)` resolves a target to its
    `Id<LayoutItem>` for drag-capture plane hits (`LayoutProcessor::hit_test_plane`), hover outline
    bounds, camera framing, and tests, and the same lookup reaches `TitleBar` and `Matrix`.
  - `EventRouter<DesktopTarget>` therefore stays unchanged across drag capture, hover outlines,
    modifier forwarding, subtree removal cleanup, `HostedView` forwarding, and `LauncherTile`
    clicks. `Control` omits `deliver_event`, `handle_event`, and `Action` until a control actually
    needs pointer handling of its own.
- Spatial arrangement rules stay in pure, stateless 3D `Layouter`s
  ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). `SharedColumnCounts` and
  `DesktopEffect::RefreshColumnCount` stay because
  [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs) and
  [selection.rs](../../desktop/src/desktop_system/selection.rs) read shared column counts before
  layout runs, and `RefreshColumnCount` pushes the updated `shared_column_count` into each affected
  `ProjectControl`'s `Matrix` layouter. `selection_outline` and `selection_camera` compute selected
  slot bounds through a pure `matrix_area_box(matrix_inputs, matrix_measured_size, child_sizes,
  matrix_settled_box, rect)` helper shared with the `Matrix` layouter
  ([matrix_layout.rs](../../desktop/src/projects/matrix_layout.rs#L100-L104)). `InstanceStore`
  pushes `center_visor_view` into `LauncherControl`, and `LauncherControl` pushes focus and (in
  Phase 6) `connector_lanes` into its `Visor` layouter before layout runs.

### Single-struct controls with no `Control::Scene`, no `mount`/`update`, and no diffing

- Every control is **one plain Rust struct**. There is no `Control::Scene` associated type, no
  `ControlNode<C>` wrapper, no mounted-versus-unmounted split, and no state-to-scene diffing.
- A control creates its `LayoutItemHandle`, its `Handle<Visual>`s, any internal child
  `Handle<Location>`s (such as `TitleBar`'s `fade_location` and `text_location`, or
  `LauncherTile`'s `fade_location`), and its `Movement`s directly in `new()`. It attaches those
  scene objects to `self.item.location_id()`, the pre-acquired `Id<Location>` reserved by its
  `LayoutItemHandle`.
- **One size hook (`set_size`) with zero per-control first-appearance code (P7):**
  `Control::apply_layout(&mut self, events)` has a provided default body. It looks up
  `events.size_update(self.layout_item())`, opens a `SnapScope` around `self.set_size(size)` on
  the first placement, and then calls `self.apply_children_layout(events)`. A control names only
  its layout item id and what it does with a size, so no control carries first-appearance code of
  its own, and the trait needs no access to the control's `LayoutItemHandle`.
  - Inside `TitleBar::set_size`, `m.size.animate_with(a, RatioSize(size.xy()), ...)` snaps directly
    to the real first size with zero animation time allocated, and animates smoothly on every later
    resize using the exact same code path. `Option<Animated<RatioSizedRect>>` and
    `available_width: Option<u32>` go away.
  - Because `MovementRuntime::run_actions()` runs in `Frame::submission()` after `LayoutProcessor`
    and `apply_layout` finish, empty initial `Visual`s created in `new()` receive their real shapes
    before the scene change batch is submitted and never flash on screen.
- **Setters versus explicit entry and one-shot animations:**
  - Setters whose transitions should animate only after the control has appeared on screen
    (`TitleBar::set_background_color`, `LauncherTile::fade_out`, `LauncherTile::fade_in`,
    `LauncherTile::set_mcp_activation`) queue modifications through
    `self.movement.queue_modification(self.item.animation_mode(), ...)`. While the item is not
    placed yet, `LayoutItemHandle::animation_mode` returns `AnimationMode::Snap`, so values set
    during the creation transaction (such as `AddProject` plus `ConfigureMcp`, or `AddLauncher`
    plus `StartInstance`) start at their final value instead of animating out of constructor
    defaults. Once placed, it returns `task_context::animation_mode()`.
  - An item is not placed yet exactly while its `LayoutChange::Create` waits in the task's layout
    change queue, because the layout pass that takes a `Create` places the item. The queue counts
    the passes that take its changes, and the handle stores that count when it queues the
    `Create`. The item is placed once the queue's count has grown past it. Nothing writes the
    stored count after construction, so it cannot disagree with the queue, and queuing a `Create`
    costs no bookkeeping.
  - Explicit entry and one-shot animations (`TitleBar::fade_in`, `Badge::show`, and future flashes,
    shakes, or ripples) call `self.movement.modify(...)` directly. Because `TaskMovement::modify`
    captures `animation_mode()` when queued, `TitleBar::fade_in()` queued during `Group` keeps
    `AnimationMode::Animate` and animates `0 → 1` even though `set_size` later runs inside its
    first-placement `SnapScope`. Inside a `Setup` transaction, the transaction's own `SnapScope`
    snaps it as expected. No sticky event flags are needed.
- **Incremental updates on complex controls:** Mutating state that does not change a control's size
  (such as editing one line in a multi-line text control, flashing a cursor, or fading a color)
  updates only the affected `Handle<Visual>` or `Movement` directly. It never touches
  `LayoutProcessor`, never diffs unrelated state, and never triggers a control-tree walk.
- **Pruned resize delivery (`O(k × depth)`):** `LayoutEvents` lists only layout items that were
  placed for the first time or whose `Size3` changed, together with `changed_children_of` markers.
  On move-only layout passes (such as expanding or collapsing a visor), `LayoutEvents::is_empty()`
  is true and `apply_layout` does not walk the control tree. On resizes, composite controls descend
  only into arrangements with changed children, avoiding linear scans over unchanged siblings even
  in large arrangements.

### Scene-driving `LayoutProcessor`, effect order, and leak-proof `ReservedId<T>`

- `LayoutProcessor` ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)) sits inside the
  desktop's task on a dedicated task-local `LayoutChange` queue separate from `SceneChange`. Every
  `LayoutChange` captures `task_context::animation_mode()` at queue time, matching
  `TaskMovement::modify`. A layout item with a queued change uses that captured mode, while a layout
  item that moves only as a consequence of another layout item's change uses the task's
  `AnimationMode` when `process` runs. Pure output and steady-state animation cycles skip
  `LayoutProcessor` in one branch without scanning `Visual` scene changes.
- **The pass that takes a layout item's `Create` places it.** "Not placed yet" follows from the
  queue's count of taken passes (see the setters above), and every control that attaches scene
  objects to its location needs that location created in the same scene change batch. An
  `Arranged` item that no arrangement lists by the end of the pass is therefore a bug, and
  `process()` asserts against it.
  `process()` applies `Exit`s after top-down placement, so an item created under a control that is
  parked in the same transaction is placed first and fades out with it. An item whose `Create` and
  `Exit` reach the same pass never showed, so its location is created at alpha 0 and no fade runs.
- **Facts that last one pass are stamps in the processor's dense per-item tables,** such as an
  item's size update, its captured animation mode, or child membership while a `Children` update
  is compared. A hash map or set built per pass would allocate on every pass.
- **Effect order in ADR 0043 and window resize:** In the desktop, `LayoutProcessor::process` and
  `DesktopControl::apply_layout` run inside a single subject-less `DesktopEffect::Layout` rank.
  - `Layout` declares `reads: &[RefreshColumnCount, RefreshMcpIndicators]`, so column count updates
    and MCP header text updates always finish before layout runs and mark `Layout` automatically.
    `ShowZoomLevel` is not in `Layout`'s reads because `Badge::show` changes neither size nor
    position ([zoom_level_indicator.rs](../../desktop/src/desktop_system/zoom_level_indicator.rs)).
    Any pending `LayoutChange` queued during a transaction's changes also marks
    `DesktopEffect::Layout` before effects run.
  - `Layout` loops (`process` + `apply_layout`) until the layout change queue is empty, so any
    layout changes queued by `Control::set_size` land in the same transaction. After the drain loop
    finishes, the `Layout` effect sends any `ViewEvent::Resized` events recorded by `HostedView`
    through `InstanceManager`
    ([layout_effects.rs](../../desktop/src/desktop_system/layout_effects.rs#L166-L179)).
  - `UpdateDesiredCamera` and `UpdateHover` declare `reads: &[Layout]`, so ADR 0043's automatic
    marking re-runs both right after layout, including in the `Setup` transaction.
  - On window resize, `window_size` is pushed to `DesktopControl` inside the non-animating
    transaction. Phase 4 wires this on today's `DesktopChange::WindowResized`
    ([command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs#L476-L499)), marking
    `DesktopEffect::Layout` and `DesktopEffect::UpdateDesiredCamera` in place of `Measure` and
    `LayoutZoomLevelIndicator`. When [ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md)
    lands, `DesktopSystem::resize_window` marks the same two effects.
- Every `LayoutItemHandle` carries one of two placement modes today (`Anchored` placement for
  popovers and tooltips is deferred as a follow-up):
  - **`Arranged`:** Positioned by whichever parent arrangement includes its `Id<LayoutItem>` via
    `LayoutItemChange::Children`. `PlacementMode::Arranged` carries no parent field, so the
    parent's child list is the sole source of arrangement edges. `LayoutItemChange::Children` and
    `LayoutItemChange::Inputs` stay separate changes, and per-child metadata (such as sparse
    `SlotPosition`s in `Matrix` or panel descriptors in `Visor`) travels inside the parent
    arrangement's typed `Layouter` aligned with its child list.
    A value that changes every frame, such as the window size during a live resize, reaches layout
    only as `Measured` or as a placement, which are stored inline. As a layouter input it would
    box the layouter again and re-measure its arrangement on every frame. Phase 4 decides which
    arrangement holds the window size.
  - **`Direct`:** Placed explicitly with `(LocationParent, Transform, visible)` without an
    enclosing arrangement. Its content gives it its size, as for any layout item, so a direct item
    may be a leaf or an arrangement. It covers camera-space HUD controls (`Badge`), fixed-root
    `HoverOutline`, command palettes, and free 3D objects (P10).
- **Each `LayoutItemChange` applies to the items it can describe, and `process()` asserts on any
  other.** One `LayoutItemHandle::change` takes every variant, so the processor catches a mismatch
  instead of the type system, and a silent no-op would leave a control that never resizes:

  | Change | Applies to |
  |---|---|
  | `Measured` | leaves |
  | `Children`, `Inputs` | arrangements |
  | `PlacementMode` | direct items, as a new `Direct` placement |
  | `Entry`, `HitTestable`, `HitLayer`, `Clip` | every item |

  An item never switches between `Arranged` and `Direct`, because no control needs to and the
  processor would have to take it out of, or put it into, a parent arrangement.
- All structural wiring and removal paths use `Id<LayoutItem>`, not `Id<Location>`:
  - Moving a control to another parent arrangement updates the source and destination arrangements'
    child lists via `LayoutItemChange::Children` during the structural change. If the layout item
    is still unplaced, `LayoutProcessor` creates its `Location` directly under the new parent. If
    it is already placed, `LayoutProcessor` emits one `LocationTransition::Animate` carrying both
    the new parent and the new presence.
  - `Entry::Follow(leader_item)` names an `Id<LayoutItem>`. `LayoutProcessor` emits `Follow`
    transitions in a tiny pass right after top-down location creation, so `Follow` works even when
    the leader was added in the same transaction.
  - **`Ungroup`:** The moved slot leaves the removed project's matrix for the project's former
    place in the parent arrangement, and the removed project exits like any other control (see
    below). Its header fades out where it was while the slot moves.
- **Any removed control can fade out, with no exit code of its own (exiting controls):**
  - Whoever removes a control from the control tree, such as `DesktopSystem` closing an instance,
    removing a launcher or a project, or running `Ungroup`, may hand it to
    `ExitingControls::park(control)` instead of dropping it. The control stays alive unchanged
    while it fades, so its child controls, visuals, movements, and their locations stay alive
    with it.
  - `park` drops the control at once only while the task snaps (`animation_mode()` is
    `AnimationMode::Snap`). The fade would end at once, and a movement whose motions all start
    inside a snap scope emits no completion event, so a parked control would never be dropped.
  - A control created and parked in the same transaction is parked like any other, so every parked
    control lives until its fade ends. Its location is created invisible (see the placement rule
    above), and it is dropped when the completion movement ends.
  - Otherwise `park` queues `LayoutChange::Exit` for the control's layout item. `LayoutProcessor`
    removes the item and its subtree from arrangements, `LayoutEvents`, and hit testing in the
    same pass, so the target is gone for input and focus in the same transaction. It keeps the
    item's location at its settled transform and fades its alpha to 0 as a placement visibility
    fade. Because location alphas multiply, the whole subtree fades with it.
  - `park` also mounts a completion movement with the exit fade's duration. Its completion event
    reaches the desktop task like any movement's, and `ExitingControls::complete` then drops the
    control. Dropping it sends `LayoutChange::Drop` for its layout items, and `LayoutProcessor`
    releases their locations. The drop happens on the desktop task in ordinary event handling, so
    the control's handles reach the task-local queues as on any other drop.
- **`massive-scene::Location` stays unchanged (16 B) and `TransitionKind::AnimateFrom` is deleted:**
  - `LayoutProcessor` creates every laid-out `Location` top-down at its first placement at its real
    parent and real `Presence`. For an animated `Entry::From(origin)`, it creates `Location` at
    `Presence::new(origin, visible)` and immediately sends `TransitionKind::Animate` to
    `Presence::new(placement_transform, visible)`. Because the parent is already placed top-down,
    the renderer resolves `origin` under the parent cleanly without `TransitionKind::AnimateFrom` or
    `StructuralUpdate::local_starts`.
  - `Location`, `LocationParent`, `ResolvedLocation`, `Scene`, `LocationTransforms`, and
    `Renderer::render_pipeline_batches` gain zero `Option` wrappers and zero per-cycle branches.
- **Answering ADR 0050's rejected objections to first-placement location creation:**
  [ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md) rejected creating a location
  at first placement for four reasons, and each is resolved here:
  - *`Option<StructuralLocation>` and readers handling absence:* `LayoutItemHandle` provides a
    non-optional `Id<Location>` from construction via `ReservedId<Location>`, so no control holds an
    `Option` location.
  - *Re-parenting objects attached at construction:* Visuals and internal child locations attach to
    `self.item.location_id()` once in `new()`, because `LifetimeProcessor` accepts same-batch
    `retain` before `Create`.
  - *Instance locations existing from spawn:* `InstanceRoot` keeps its spawn-time
    `view_parent_location` at `(LocationSpace::World, Transform::IDENTITY, alpha = 0.0)` and parents
    it under `HostedView`'s `location_id()` when `HostedView::new` runs.
  - *Parent placement before children:* `LayoutProcessor` runs the top-down placement pass itself and
    creates parent `Location`s before child `Location`s inside that pass, requiring no effect-order
    sorting in ADR 0043.
- **Leak-proof and race-free `ReservedId<T>` (`massive-scene`, amending ADR 0040):**
  - `LayoutItemHandle::new_*` acquires `ReservedId<Location>::new()`, keeps the copyable
    `Id<Location>` for controls to attach visuals and child locations, and moves `ReservedId<Location>`
    by value inside `LayoutChange::Create` into `LayoutProcessor`.
  - `ReservedId<T>` is not `Clone`. Calling `reserved.submit(value)` transfers ownership into a live
    `Handle<T>` without running `Drop`. Dropping `ReservedId<T>` before `submit` (for example on a
    same-transaction add and drop, a transaction error, or stack unwinding) emits
    `Change::Discard(id)` into the same `SceneChange` FIFO queue as `Handle::drop`.
  - `LifetimeProcessor` ([lifetime_processor.rs](../../scene/src/lifetime_processor.rs)) relaxes
    same-batch reference ordering. `retain` increments `counts[id]` even if `Create(id)` comes later
    in the same scene change batch (recording `id` in `pending_creates` only when `!is_alive`), and
    `Create(id)` adds `+1` rather than assuming `0` while still asserting `!is_alive`.
  - `Change::Discard(id)` does not decrement `counts[id]` (since `Create` never ran). After
    `end_unreferenced` deletes any visuals dropped in the same scene change batch,
    `LifetimeProcessor` asserts `!is_alive(id) && !is_referenced(id)` for every discarded id and
    returns it via `id_generator::release_all(&ended)` without emitting any `RenderChange::Delete`.
    For every id in `pending_creates`, it asserts `is_alive(id) || !is_referenced(id)`, catching any
    live visual pointing at an uncreated location loudly in the offending scene change batch.
  - Because `SceneState::apply_changes`
    ([scene_state.rs](../../renderer/src/scene/scene_state.rs#L39-L64)) only writes table rows for
    plain `Visual`, `Location`, and `Transform` object creates and updates without walking parent
    chains mid-batch (only `LocationTransition` walks parents in
    `StructuralAnimations::apply_transition`, and `LayoutProcessor` emits `Create(Location)`
    top-down before any transition on a layout item or its descendants), `massive-renderer` needs no
    change for `Create(Visual)` preceding `Create(Location)` in one scene change batch.

### External animation control (snap scopes)

Phase 1 implemented snap scopes and `AnimationAllocation::Snap`. Controls remain free to mount
custom `Movement`s while animation control lives outside `Control`:

- **`AnimationAllocation` and `SnapScope` (implemented in Phase 1).**
  `AnimationAllocator::allocate_animation_time` ([animated.rs](../../motion/src/animated.rs))
  returns `AnimationAllocation::Animate(Instant)` or `AnimationAllocation::Snap`. On `Snap`,
  `Animated::animate_with` shows the target at once without extending `AnimationCoordinator`'s
  ending time. A target the value already heads for is skipped before allocating, so setting an
  already-headed target inside a snap scope leaves that motion running.
- **Task-local snap scopes (implemented in Phase 1).** `AnimationCoordinator`
  ([animation_coordinator.rs](../../animation/src/animation_coordinator.rs)) counts open snap
  scopes, opened by `task_context::snap_scope()` (`!Send` guard `SnapScope`).
  `Movement::queue_modification` stores the `AnimationMode` captured at queue time
  ([movement_runtime.rs](../../animation/src/movement_runtime.rs)), and `TaskMovement::modify`
  reads the current task's mode. A scope therefore covers only the modifications queued inside it,
  leaving concurrent fades untouched during a window resize or a control's first `set_size`.
- **One decision per transaction (implemented in Phase 1).** `TransactionContext` decides before
  the first change whether the transaction animates and opens one `SnapScope` for the whole
  transaction when it does not, replacing ADR 0050's `SnapPresentation` effect, root snap,
  `TransitionKind::SnapSubtree`, and per-presenter `animate: bool` flags.
- **Structural location animations via `LayoutProcessor` (planned in Phases 3 and 4).**
  `LayoutProcessor` will drive position, rotation, uniform scale, re-parenting, `Entry::From`,
  `Entry::Follow`, and placement visibility fades in each location's root space
  (`LocationSpace::World` or `LocationSpace::Camera`), honoring each layout item's resolved
  `AnimationMode`. Moving across spaces uses a snap scope or a non-transition update.
- **Client-side custom `Movement`s.** Local animations (`TitleBar`'s `RatioSize`, `fade_in`,
  `fade_out`, `LauncherTile`'s fade and MCP color, `HostedView`'s `view_alpha`, `Badge`'s timeline,
  `HoverOutline`, and future custom 3D animations) stay in `Movement`s so they move rigidly with a
  moving or `Follow`ing parent location without detaching into root space.

### Unified 3D geometry (`RANK = 3`) and precision-safe 3D ray hit testing

- The layout processor, layouters, and controls speak 3D uniformly (`MeasuredLayout<3>`,
  `Placement<Transform, 3>`, `Size3`, `Bounds3`, `TransformedBox`). Planar 2D controls are the
  `depth = 0` subspace (`size.z == 0.0`, `expandable_axes[2] == false`), so 2D and 3D controls mix
  freely with no lifting adapters.
- Every control draws in local `(0, 0, 0)..size` coordinates, where `+x` points right, `+y` points
  down, and `+z` points toward the camera. `LayoutProcessor` places each `Location` at
  `placement.pivoted_at_origin()`. Because `Sim(3)` screw interpolation is right-invariant for any
  3D translation, placing a location at its local origin follows the exact same 3D trajectory as a
  centered placement.
- **Non-hierarchical 3D ray hit testing:** Hit testing no longer walks `OrderedHierarchy`.
  `DesktopTarget::children_may_overflow()` and `HitTester::hit_test_overflow_overlays_with_depth()`
  ([target.rs](../../desktop/src/desktop_system/target.rs),
  [hit_tester.rs](../../desktop/src/hit_tester.rs)) are removed.
- **Single settled-transform source and hit-testability:** Hit testing and IME coordinate mapping
  read directly from `LayoutProcessor`'s dense settled-transform table (settled target values only,
  matching ADR 0050's rule that clicks during a move land on targets). Invisible layout items (or
  layout items under an invisible ancestor) are skipped immediately, preserving visibility-gated hit
  testing. Every control's anchoring layout item is hit-testable by default. Only internal
  arrangements `Matrix` and `Visor` set `hit_testable = false`, so clicking a project's empty matrix
  hits `ProjectControl`'s `VStack` and selects the project
  ([ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md),
  [GLOSSARY.md](../../GLOSSARY.md#L148)), and a miss over empty window margins falls back to
  `hit_test_plane` on `DesktopControl`'s root layout item
  ([hit_tester.rs](../../desktop/src/hit_tester.rs#L38-L46)).
- **Deep-nesting ray precision:** As [render_geometry.rs](../../renderer/src/render_geometry.rs#L134-L136)
  documents, mapping a single world-space `screen_ray` through `resolved_transform.inverse()` loses
  about 0.1 px at fractal scale `1e-8`. Hit testing therefore unprojects each candidate directly
  through `(projection * model).inverse()` with unnormalized `dir = far_local - near_local`.
  Because `Sim(3)` is affine, the resulting hit parameter `t` in `[0, 1]` equals the exact
  fractional distance along the screen ray from near plane to far plane, so `t` stays strictly
  comparable across differently scaled layout items with zero world-space cancellation error.
- **Box hits only:** `Ray::intersect_box` tests each visible hit-testable layout item's local
  `(0, 0, 0)..size` box (collapsing to `z = 0` plane intersection for planar layout items). Every
  planned control is a box or a plane, so hit testing is purely geometric and needs no lookup from
  layout item to control.
- **Coplanar-safe hit ordering and clipping:** Camera-space hits beat world-space hits. Within a
  space, hit testing folds directly for the single best hit (`HitResult { item, local_pos, t,
  space }`) rather than calling `sort_by` with a tolerance comparator. When two candidates differ in
  `t` by more than `COPLANAR_T_EPSILON` (`1e-9`), the smaller `t` wins. When `|a.t - b.t| <=
  COPLANAR_T_EPSILON`, ties break by `(Reverse(hit_layer), Reverse(scene_depth))`, where
  `scene_depth` is the layout item's nesting depth in the arrangement tree (`0` at root). This
  ensures 1-ULP rounding across distinct `(projection * model).inverse()` transforms never lets a
  coplanar backdrop beat a foreground control (such as `TitleBar` over `ProjectControl`, a future
  button or text box on `TitleBar`, or a panel over `LauncherTile`). Clipping is explicit via
  optional clip volumes on layout items checked along the ancestor chain in `LayoutProcessor`.
- **Scaling and IME (P14):** Linear scanning over `LayoutProcessor`'s dense `Vec` stays fast at
  desktop scale and can drop in a Bounding Volume Hierarchy (BVH) later without changing `Control`
  or `LayoutItemHandle`. IME coordinate mapping (`to_surface`) looks up any control's settled 3D
  transform by `Id<LayoutItem>`, so future editable controls work inline on the desktop, in a
  camera-space overlay, or inside an application view (P14).
- **Camera framing:** `PixelCamera::fit_distance_for_points` uses the 8 corners of `(0, 0, 0)..size`
  (4 corners when `size.z == 0.0`).

### External scene roots (`InstanceRoot` and `HostedView`)

- A spawned instance still requires its `view_location` at spawn time
  ([ADR 0040](archive/0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md)),
  before `CreateView` or layout runs (at startup, even before `DesktopSystem::new` in
  [desktop.rs](../../desktop/src/desktop.rs#L103)).
- Today `InstanceRoot` creates `placement_location`, `content_location`, and `background_location`.
  In Phase 4, `InstanceRoot::new` will shrink to return `(InstanceRoot, view_location)` holding
  `view_parent_location` created at `(LocationSpace::World, Transform::IDENTITY, alpha = 0.0)`,
  `view_transform`, `view_location` (relative to `view_parent_location`), and `background_location`
  (sharing `view_transform`, relative to `view_parent_location`). `view_parent_location`'s
  `Transform::IDENTITY` will stay permanent. While `InstanceRoot` is not yet attached to a
  `HostedView`, `Renderer::render_pipeline_batches` skips all draws at `alpha == 0.0`.
- `StartInstance` will immediately create the instance's primary `PanelControl`, reserving the
  default panel size with its `TitleBar` visible showing the launcher's title
  ([instance_presenter.rs](../../desktop/src/instance_presenter.rs#L160-L162),
  [line 495](../../desktop/src/instance_presenter.rs#L495-L498),
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L133-L151)), and
  keep `InstanceRoot` on `InstanceState` until `CreateView` arrives. `HostedView::new` will take
  `InstanceRoot` over, call `view_parent_location.set_parent(self.item.location_id())` (plain
  update, working identically in `World` or `Camera` space), create today's `InstanceBackground`
  under `background_location` (replaced per view by
  [ADR 0041](0041-a-view-requests-its-background-and-the-desktop-draws-it.md) in Phase 5),
  and start its `view_alpha` movement (`0.0 → 1.0`) on `view_parent_location` (fading both
  `view_location` and `background_location` together).
- **Same-transaction drop safety (`HostedView::drop`):** Dropping a `HostedView` resets
  `view_parent_location` back to `(LocationSpace::World, alpha = 0.0)` before `self.item` drops.
  If a `HostedView` is dropped in its creating transaction before `LayoutProcessor` ever submits its
  `Location`, resetting the parent releases the reference to `self.item.location_id()` in the same
  scene change batch, so `LifetimeProcessor`'s `Discard` check sees zero live references.
- `HostedView::set_size(size)` updates `view_transform` to `Transform::from_translation(size.center())`,
  resizes `InstanceBackground` to `Rect::from_size(size.xy())`, and records a `ViewEvent::Resized`
  when `size` differs from `self.view_size`. After `DesktopControl::apply_layout` finishes, the
  `Layout` effect drains recorded `ViewEvent::Resized` events and sends them through
  `InstanceManager`.
- In Phase 4, each instance has one `PanelControl` laid out as a `VStack` over its `TitleBar` and
  its single `HostedView`, and `Visor` drives collapsed-visor placement visibility on each
  `PanelControl`'s `Location` (never conflicting with `view_parent_location`'s `view_alpha` because
  `Location::resolve` multiplies parent and child alphas). Multi-panel collapsed-visor rules are
  deferred to Phase 5 ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md), Open questions).

### Startup stays one transaction

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration replay, the
  primary instance's `StartInstance`, and its `initial_submission` stay in one `Setup` transaction.
  Its structural changes build `DesktopControl`, `ProjectControl`s, `LauncherControl`s,
  `PanelControl`, `TitleBar`, and `HostedView`, and immediately call `launcher.fade_out()`,
  `present_view()`, and `set_view_title()`. `DesktopEffect::Layout` drains `LayoutProcessor` and
  `apply_layout` inside the `Setup` snap scope, creating all `Location`s at their real presences,
  and `UpdateDesiredCamera` and `UpdateHover` then run automatically from `reads: &[Layout]`, so
  everything appears at once with zero animation time allocated.

### Concrete desktop controls

- **`DesktopControl` (replaces `DesktopPresenter` and desktop layout wiring).** Owns its root
  arrangement, its root `ProjectControl`, its `Direct` camera-space `Badge`, and its non-hittable
  `Direct` `HoverOutline` (at a fixed root placement, animating its rect and transform in its own
  client-side `HoverMovement`). Implements `target_at(&path)` and `layout_item_of(&target, config,
  instances)`.
- **`ProjectControl` (replaces `ProjectPresenter` and `ProjectMatrixPresenter`).** Owns a `VStack`
  arrangement over its inline `TitleBar` header and its `Matrix` arrangement (`hit_testable =
  false`), owns its child slot controls (`LauncherControl` and nested `ProjectControl`s), receives
  `shared_column_count` updates from `RefreshColumnCount`, and holds `last_focused_slot`.
- **`LauncherControl` (replaces `LauncherPresenter`).** Owns a `Layered` arrangement (with
  `LayerSizing::PrimaryChild(0)`) over its inline `LauncherTile` control (clickable backdrop, name
  visual, `EventManager`, `LauncherMovement` for `fader` and MCP `background_color`) and its `Visor`
  arrangement (`hit_testable = false`), owns its `PanelControl`s (creating panel 0 on
  `StartInstance`) and (in Phase 6) connector overlay, and receives `center_visor_view` from
  `InstanceStore`.
- **`PanelControl` and `HostedView` (replace `InstancePresenter`'s visuals and layout).** In
  Phase 4, `PanelControl` on the `Visor` arrangement owns a `VStack` arrangement over its inline
  `TitleBar` and its `HostedView` (with no separate `content_location`). `PanelControl::target_at`
  maps hits on `TitleBar` to `DesktopTarget::Instance(id)` per
  [ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md). Each `HostedView`
  owns its `InstanceRoot` and `view_alpha` movement over `view_parent_location`. `InstanceState` in
  `InstanceStore` keeps non-visual per-instance and per-view state (`launcher`, views and per-view
  state, `KeyHandler`, `pacing`, `parameters`, `full_screen`, `nested_instances`, `parent_instance`,
  unattached `InstanceRoot`s) keyed by `InstanceId`.
- **`TitleBar` (replaces `TitleBarPresenter`).** One struct holding `item: LayoutItemHandle`,
  `fade_location: Handle<Location>` (owned internally because `LayoutProcessor` writes the alpha of
  `item`'s own location, matching
  [title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs#L43-L61)), `style`,
  `content`, `size`, `measured_size`, `movement: Movement<TitleBarMovement>` (with `size:
  Animated<RatioSize>`, `background_color: Animated<Color>`, `alpha: Animated<f32>`),
  `text_location: Handle<Location>`, `text_transform: Handle<Transform>`, and `text:
  Handle<Visual>`. Drops `scene_transform`, `RatioSizedRect`, `placement: Option<_>`, and
  `available_width: Option<u32>`.
- **`Badge` (replaces `ZoomLevelIndicatorPresenter`).** One struct holding a `Direct` camera-space
  `LayoutItemHandle` and `Movement<ZoomLevelIndicatorMovement>`. `show(level, depth)` queues the
  timeline directly via `self.movement.modify(...)`.

## Structures and API

### `ReservedId<T>` and `Change::Discard` (`massive-scene`)

```rust
/// Linear owner of an acquired scene object id that has not been submitted yet.
#[derive(Debug)]
pub struct ReservedId<T: Object> {
    id: Id<T>,
}

impl<T: Object> ReservedId<T> {
    pub fn new() -> Self;
    pub fn id(&self) -> Id<T>;
    /// Submits `Change::Create(id, value)` and transfers ownership into `Handle<T>`.
    pub fn submit(self, value: T) -> Handle<T>;
}

// `Drop` emits `Change::Discard(self.id)` into the task's scene change queue.

#[derive(Debug)]
pub enum Change<T> {
    Create(Id<T>, T),
    Update(Id<T>, T),
    Release(Id<T>),
    /// Releases a `ReservedId` dropped without ever being submitted. Handled by
    /// `LifetimeProcessor` and never sent to the renderer.
    Discard(Id<T>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionKind {
    Animate(TransitionTiming),
    Follow { leader: Id<Location> },
}
```

### `Layouter`, `LayoutItemHandle`, `LayoutChange`, and `LayoutProcessor`

`Layouter` and 3D layout primitives (`VStack`, `HStack`, `Layered`) live in
`massive-layout`. `LayoutProcessor`, `LayoutItemHandle`, `LayoutChange`, and `Control` start in a
desktop-agnostic module inside `massive-desktop` (with zero desktop imports) and extract into a
shared UI crate once an application outside the desktop builds controls in its own view.

```rust
/// Stateless 3D arrangement rule (`massive-layout`). `Send`, because layouters travel in the
/// layout change queue of a task that may move between threads.
pub trait Layouter: fmt::Debug + Send {
    fn measure(&self, children: &[MeasuredLayout<3>], scratch: &mut LayoutScratch)
        -> MeasuredLayout<3>;
    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch);
}

/// Buffers the layout processor lends to every layouter call, so a layouter that needs
/// intermediate arrays allocates none per pass. One set serves all arrangements, and it keeps
/// nothing between calls, so a layouter computes again in `place` what `measure` derived. Its
/// buffers are added with the first layouter that needs them (`Matrix`).
pub struct LayoutScratch { /* reused typed buffers */ }

/// How `Layered` computes its measured size from its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSizing {
    MaxOfChildren,
    /// Uses one designated child's measured size (such as `LauncherTile` in `LauncherControl`).
    PrimaryChild(usize),
}

/// How a layout item's scene location enters on its first animated placement.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates from `origin` (pivoted at origin, relative to parent) at first placement's alpha.
    From(Transform),
    /// Follows the structural animation of `leader` (another layout item below this one).
    Follow(Id<LayoutItem>),
}

/// How a layout item is positioned by `LayoutProcessor`.
pub enum PlacementMode {
    /// Positioned by whichever parent arrangement includes this item's id via
    /// `LayoutItemChange::Children`.
    Arranged,
    /// Sized by its content like any layout item. `transform` places its box, pivoted at the
    /// center, in `parent`.
    Direct { parent: LocationParent, transform: Transform, visible: bool },
}

/// Queue entry sent from `LayoutItemHandle` into the task-local layout change queue.
/// Each change captures `task_context::animation_mode()` at queue time.
pub struct QueuedLayoutChange {
    pub animation_mode: AnimationMode,
    pub change: LayoutChange,
}

/// The layout changes a task has queued since its last layout pass (module-private, task-local).
struct LayoutChangeQueue {
    changes: Vec<QueuedLayoutChange>,
    /// How many times a layout pass has taken `changes`. An item is placed once this exceeds the
    /// count its handle stored when it queued the item's `Create`.
    passes_taken: u64,
    /// Hands out the task's dense layout item ids, which index the layout processor's tables. The
    /// processor releases an id when it takes the item's `Drop`.
    item_ids: IdGenerator<LayoutItem>,
}

pub enum LayoutChange {
    Create {
        id: Id<LayoutItem>,
        location: ReservedId<Location>,
        mode: PlacementMode,
        content: LayoutItemContent,
        entry: Entry,
        hit_testable: bool,
    },
    Update { id: Id<LayoutItem>, change: LayoutItemChange },
    /// Takes the item and its subtree out of layout and hit testing and fades its location out.
    /// Its locations stay until the items drop.
    Exit { id: Id<LayoutItem> },
    Drop { id: Id<LayoutItem> },
}

/// A change to one layout item, sent through `LayoutItemHandle::change`.
///
/// It carries no id, so a control can change only the layout item its own handle owns. The
/// lifecycle changes `Create`, `Exit`, and `Drop` stay in `LayoutChange`, because only the
/// handle's constructor, `ExitingControls::park`, and the handle's `Drop` may send them.
pub enum LayoutItemChange {
    Measured(MeasuredLayout<3>),
    Children(Vec<Id<LayoutItem>>),
    Inputs(Box<dyn Layouter>),
    PlacementMode(PlacementMode),
    Entry(Entry),
    HitTestable(bool),
    HitLayer(i32),
    Clip(Option<Bounds3>),
}

pub enum LayoutItemContent {
    Leaf(MeasuredLayout<3>),
    Arrangement { children: Vec<Id<LayoutItem>>, layouter: Box<dyn Layouter> },
}

/// Winning 3D ray hit returned by `LayoutProcessor::hit_test`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitResult {
    pub item: Id<LayoutItem>,
    pub local_pos: Vector3,
    pub t: f64,
    pub space: LocationSpace,
}

/// Single-owner handle to one layout item in `LayoutProcessor`, emitting `LayoutChange`s on
/// mutation and drop.
#[derive(Debug)]
pub struct LayoutItemHandle {
    id: Id<LayoutItem>,
    location_id: Id<Location>,
    /// The queue's count of taken passes when the item's `Create` was queued.
    created_in_pass: u64,
}

impl LayoutItemHandle {
    pub fn new_leaf(measured: MeasuredLayout<3>) -> Self;
    pub fn new_arrangement(
        children: Vec<Id<LayoutItem>>,
        layouter: impl Layouter + 'static,
    ) -> Self;
    pub fn new_direct(
        parent: LocationParent,
        transform: Transform,
        visible: bool,
        content: LayoutItemContent,
    ) -> Self;

    pub fn id(&self) -> Id<LayoutItem>;
    /// Pre-acquired scene location id, valid for attaching visuals and child locations in `new()`.
    pub fn location_id(&self) -> Id<Location>;

    /// Queues `change` for this layout item as a `LayoutChange::Update`.
    pub fn change(&mut self, change: LayoutItemChange);

    /// Returns `AnimationMode::Snap` until a layout pass has placed this item, then the task's
    /// animation mode. Setters that should animate only on screen queue their modifications in it.
    pub fn animation_mode(&self) -> AnimationMode;
}

/// Compact output of one `LayoutProcessor::process` pass. The processor keeps it and lends it, so a
/// pass allocates nothing: a size update is a stamp of the pass in a dense per-item table, and
/// the changed children of all arrangements are ranges into one reused buffer.
pub struct LayoutEvents { /* per-item pass stamps and sizes, changed child positions by range */ }

impl LayoutEvents {
    pub fn is_empty(&self) -> bool;
    /// Returns the layout item's new integer size if it was placed for the first time or resized,
    /// and whether this is its first placement.
    pub fn size_update(&self, item: Id<LayoutItem>) -> Option<(LayoutSize<3>, bool)>;
    /// Returns the positions in `arrangement`'s child list of the children that have a size update
    /// in their subtree, so a composite control indexes its child controls without a lookup.
    pub fn changed_children_of(&self, arrangement: Id<LayoutItem>) -> &[usize];
}

impl LayoutProcessor {
    pub fn process(&mut self) -> &LayoutEvents;
    /// Returns where the last pass placed `item`, composed into the item's root space
    /// (`LocationSpace::World` or `LocationSpace::Camera`), with the transform pivoted at the box's
    /// center. Running structural animations do not change it.
    pub fn settled_box(&self, item: Id<LayoutItem>) -> Option<TransformedBox>;
    /// Fills `out` with the ancestor path from root down to `item`. The hit tester owns `out` and
    /// reuses it on every pointer move.
    pub fn item_path(&self, item: Id<LayoutItem>, out: &mut Vec<Id<LayoutItem>>);
    /// Precision-safe, coplanar-safe 3D ray hit test over visible hit-testable layout items.
    pub fn hit_test(&self, geometry: &RenderGeometry, screen_point: Point) -> Option<HitResult>;
    /// Projects `screen_point` onto `item`'s settled local `z = 0` plane (for drag capture and the
    /// desktop-plane fallback).
    pub fn hit_test_plane(
        &self,
        geometry: &RenderGeometry,
        screen_point: Point,
        item: Id<LayoutItem>,
    ) -> Option<Vector3>;
}
```

### `Control`

```rust
/// A self-contained, single-phase UI control. Controls may be leaves or composites that define
/// arrangements and own child controls directly.
pub trait Control: fmt::Debug {
    /// Returns the layout item that anchors this control in `LayoutProcessor`.
    fn layout_item(&self) -> Id<LayoutItem>;

    /// Applies a new 3D size from layout.
    fn set_size(&mut self, size: Size3);

    /// Overridden by composite controls to descend into child controls listed in
    /// `events.changed_children_of(...)`.
    fn apply_children_layout(&mut self, _events: &LayoutEvents) {}

    /// Delivers the sizes of one layout pass to this control and its changed subtrees.
    fn apply_layout(&mut self, events: &LayoutEvents) {
        if let Some((size, first_placement)) = events.size_update(self.layout_item()) {
            // The first size snaps, so nothing animates out of what the constructor set (P7).
            let _first_placement_snap = first_placement.then(task_context::snap_scope);
            self.set_size(size.into());
        }
        self.apply_children_layout(events);
    }
}
```

### `ExitingControls`

```rust
/// Keeps controls that were removed from the control tree alive while they fade out, so no
/// control needs exit code of its own.
pub struct ExitingControls { /* parked controls by layout item, completion event constructor */ }

impl ExitingControls {
    /// `completed` makes the completion event the owner's task receives when an exit fade ends.
    pub fn new<E: Any + Send>(completed: impl Fn(Id<LayoutItem>) -> E + Send + Sync + 'static)
        -> Self;
    /// Takes `control` out of layout and hit testing and keeps it alive until its fade-out
    /// completes. Drops it at once while the task snaps.
    pub fn park(&mut self, control: Box<dyn Control>);
    /// Drops the control whose exit fade completed.
    pub fn complete(&mut self, item: Id<LayoutItem>);
}
```

## Implementation plan (joint rollout with ADR 0046)

### Phase 1: Standalone foundations (implemented)

1. **Snap scopes and `AnimationAllocation::Snap`** (`massive-motion`, `massive-animation`,
   `massive-applications`, `massive-scene`, `massive-renderer`, `massive-desktop`). Solves P12.
2. **3D box and ray geometry** (`massive-geometry`, `massive-renderer`). Partly solves P9.

*(The earlier Phase 1 step 3—top-down `ApplyPlacement` sorting and deferred reparenting—is
superseded by `LayoutProcessor` and skipped.)*

### Phase 2: `ReservedId<T>` and `Change::Discard` (`massive-scene`)

- Add `ReservedId<T>` and `Change::Discard(Id<T>)` in `massive-scene`.
- Update `LifetimeProcessor` ([lifetime_processor.rs](../../scene/src/lifetime_processor.rs)) to
  allow same-batch `retain` before `create`, verify `pending_creates` at end-of-batch, and free
  `Discard`ed IDs through `id_generator::release_all`.
- *Verification:* unit tests in `massive-scene` covering `Create(Visual)` before `Create(Location)`
  in one scene change batch, same-batch add and drop with and without visuals, dropped `ReservedId`
  returning its ID without emitting `Delete`, and panic when a live visual references a discarded or
  never-created ID.

### Phase 3: Pure 3D `Layouter`s, `LayoutProcessor`, and `Control` core (`massive-layout`, `massive-desktop`)

- Add the stateless 3D `Layouter` trait and reusable 3D layouters (`VStack`, `HStack`, and `Layered`
  with `LayerSizing`) in `massive-layout`.
- Build `LayoutItemHandle`, `QueuedLayoutChange` / `LayoutChange` task-local queue (counting the
  passes that take it for the handles' creation stamps, capturing `animation_mode()` at queue time,
  splitting `LayoutItemChange::Children` and `LayoutItemChange::Inputs`), `LayoutProcessor` (dense
  `Vec`s, `Arranged` and `Direct` modes, top-down `Location` creation, `Follow` pass, `Exit`,
  settled 3D transform table, `LayoutEvents` with `changed_children_of`, `item_path`,
  `hit_test_plane`, and coplanar-safe 3D ray hit testing via `(projection * model).inverse()` with
  `COPLANAR_T_EPSILON` best-hit fold), `Control`, and `ExitingControls` in a desktop-agnostic module
  inside `massive-desktop`.
- Land a target-based test query facade on today's code before Phase 4 so behavioral desktop system
  tests decouple from deleted internal fields before the switch-over.
- *Verification:* unit tests for incremental measure/place skipping, move-only layout passes
  emitting empty `LayoutEvents`, `Entry::From` and same-transaction `Entry::Follow`, an exiting item
  leaving hit testing in the same pass while its location stays until it drops, a control created
  and parked in one transaction placing its location invisibly, `park` dropping at once a control
  parked while the task snaps, a setter snapping before the first pass, queue-time vs consequential
  snap mode rules, 3D AABB/planar ray hit testing at deep scale (`1e-8`), coplanar
  `COPLANAR_T_EPSILON` tie-breaking by `hit_layer` and `scene_depth`, exclusion of non-hittable
  arrangements, clip volumes, `hit_test_plane`, and camera-space hit precedence. A
  counting-allocator test checks that a move-only pass and a resize pass allocate nothing after the
  first pass.

### Phase 4: Migrate desktop controls, 3D hit testing, and protocol cleanup (`massive-desktop`, `massive-motion`, `massive-scene`, `massive-renderer`)

Phase 4 lands as a single switch-over pull request so `DesktopLayoutState` (today's layout state
table in [layout_state.rs](../../desktop/src/desktop_system/layout_state.rs)) and `LayoutProcessor`
never coexist half-migrated.

- Install the layout change queue (`current_layout::install`) around everything in the desktop's
  task context that can own a layout item handle, such as movement closures, so no handle drops
  after its queue.
- Decide how `HostedView` records its `ViewEvent::Resized` events, since `set_size` receives only
  a size, and which buffer holds them between passes.
- Implement pure 3D `Matrix` (plus shared `matrix_area_box` taking `matrix_measured_size`) and
  `Visor` layouters (computing instance scale at place time and applying the hidden depth baseline).
- Convert desktop presenters into recursive controls (`DesktopControl`, `ProjectControl`,
  `LauncherControl`, `PanelControl`, `TitleBar` with `fade_location` and `text_location`,
  `LauncherTile`, `HostedView` keeping today's instance background, `Badge`, `HoverOutline`), shrink
  `InstanceRoot` (with `HostedView::drop` resetting `view_parent_location`), collapse
  `DesktopTarget` and `FocusableTarget` into one 5-variant enum, add the content-to-slot index to
  `RuntimeConfiguration`, move desktop/project/launcher key handling to the desktop core keyed by
  target, store views and per-view state plus `launcher` in `InstanceState` and `center_visor_view`
  in `InstanceStore`, and replace `OrderedHierarchy<DesktopTarget>`, `TopologyChange`,
  `reparenting.rs`, `ProjectPart`, and `InstancePart` with derived `DesktopTopology<'a>`.
- Switch [hit_tester.rs](../../desktop/src/hit_tester.rs) (keeping `EventRouter<DesktopTarget>` over
  `LayoutProcessor` and `DesktopControl::target_at` / `layout_item_of`),
  [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs), and
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) to read
  `LayoutProcessor`'s settled 3D table. Delete `children_may_overflow()`,
  `hit_test_overflow_overlays_with_depth()`, `LayoutContext`, `TargetLayout`, `StructuralLocation`,
  and obsolete `DesktopEffect` variants (`Measure`, `Place`, `ApplyPlacement`,
  `LayoutZoomLevelIndicator`), adding `DesktopEffect::Layout` (draining until empty, sending
  `ViewEvent::Resized` via `InstanceManager`, keeping `RefreshColumnCount`) and wiring
  `DesktopChange::WindowResized`
  ([command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs#L476-L499)) to push
  `window_size` and mark `Layout` and `UpdateDesiredCamera`. Add the transaction-end debug check
  that the control tree matches `DesktopTopology` (outside boot replay).
- Remove `TransitionKind::AnimateFrom` from `massive-scene` and `massive-renderer` (plus
  `local_starts` in `StructuralAnimations`), and replace `RatioSizedRect` with `RatioSize` in
  `massive-motion`.
- *Verification:* full `just qa` and all behavioral desktop system tests (including
  `an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands` and `snap_scopes`).
  About 70 test sites that reach into deleted internals (`system.placement`,
  `DesktopTarget::title_bar`, `DesktopTarget::matrix`, `OrderedHierarchy`) migrate to the
  target-based test query facade, and
  `a_view_selects_itself_while_a_title_bar_selects_its_instance`
  ([target.rs](../../desktop/src/desktop_system/target.rs#L157-L178)) becomes a
  `PanelControl::target_at` test.

### Phases 5–7: Multi-view panels, connectors, and nested instances (ADR 0046 Steps 3–5)

- **Phase 5:** View layout metadata (`panel_index`, `stack_index`, ports, connectors) in
  `massive-applications`, replacing the single `ViewHost::view_parent`
  ([instance_context.rs](../../applications/src/instance_context.rs)) with per-view desktop-owned
  parent locations so an instance's views can live in separate `PanelControl`s, replacing the
  instance background per view per
  [ADR 0041](0041-a-view-requests-its-background-and-the-desktop-draws-it.md), settling
  ADR 0046's deferred multi-panel questions, plus multiple `HostedView`s per `PanelControl` and
  multiple panels per instance on `Visor`.
- **Phase 6:** Settle the Step 4 connector live-position and arc-crossing amendment, then implement
  the connector overlay and renderer connector shapes.
- **Phase 7:** Nested instances, adding the `application` field to `StartInstance` and updating
  `massive/docs/security.md` and the client's `docs/security.md` in the same change.

## Consequences

- Controls are single-phase, reusable, and composable from leaf controls up to `DesktopControl`,
  with no `Control::Scene` split, no state-to-scene diffing, no per-control first-appearance
  workarounds (P7), and no per-control animation flags.
- `LayoutProcessor` runs on dense `u32` `Vec`s in a dedicated `LayoutChange` queue, leaving 60–120
  Hz output and steady-state animation cycles untouched and emitting zero control size callbacks on
  move-only layout passes.
- `massive-scene::Location` stays 16 bytes with zero new branches in `Location::resolve`,
  `LocationTransforms`, or `Renderer::render_pipeline_batches`, while `StructuralLocation`,
  `TransitionKind::AnimateFrom`, and `StructuralUpdate::local_starts` are deleted.
- `ReservedId<T>` and `Change::Discard(Id<T>)` guarantee that pre-acquired location ids cannot leak
  or be prematurely reused across threads, even on same-transaction cancellation or stack unwinding.
- `DesktopEffect` keeps its ADR 0043 read-order graph with `RefreshColumnCount`,
  `RefreshMcpIndicators`, `ShowZoomLevel`, `Layout`, `UpdateDesiredCamera`, `SynchronizeCamera`,
  `UpdateHover`, and system effects, eliminating per-target `Measure`/`Place`/`ApplyPlacement`
  effects and top-down effect-ordering workarounds.
- `OrderedHierarchy<DesktopTarget>`, `TopologyChange`, `ProjectPart`, and `InstancePart` go away,
  replaced by derived `DesktopTopology<'a>` and `DesktopControl::target_at` / `layout_item_of`
  keeping `EventRouter<DesktopTarget>` unchanged.
- Coplanar-safe 3D ray hit testing and IME coordinate mapping work uniformly across arranged
  controls, camera-space HUDs, and free 3D objects while maintaining sub-pixel precision under deep
  fractal nesting, leaving a clear path for P13 (desktop as a control) and P14 (editable controls
  taking keys and IME input).
- `TitleBar`'s client-side `RatioSize` movement stays in step with renderer structural animations
  because both evaluate at `RenderSubmission::animation_time`
  ([ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md)). If ADR 0050's
  independent renderer clock follow-up is ever adopted, `RatioSize` will need to move to the
  renderer as well to stay in step.

## Follow-ups

- **`Anchored` placement mode (P10):** Positioning popovers and tooltips relative to an anchor
  layout item.
- **Hit testing shapes other than boxes:** A control such as a dial or a 3D mesh needs to refine or
  reject a box hit. That needs a lookup from layout item to control, which nothing provides yet.
- **A layout item handle belongs to its task's queue:** Layout item ids and the creation count a
  handle stores are valid only in the layout change queue that issued them. Nothing checks that a
  handle stays in its task, which matters once a second task installs a queue.
- **Releasing an id twice:** `IdGenerator::release` checks that it issued the id, but not that the
  id is still in use. A second release hands the id to two items. A check needs a lookup per
  release, so it waits until a release path other than the layout processor's `Drop` exists.

## Considered options

- **`Control` + `Control::Scene` with `mount`/`update` state-to-scene diffing (earlier ADR 0052 draft).**
  Rejected. Funneling all changes through one blind `update(&mut scene, size)` forced duplicating
  state in `Scene`, turned one-shot animations (`fade_in`, `Badge::show`) into sticky flags, pushed
  a mounted-versus-unmounted split onto every control, and scaled poorly to complex multi-visual
  controls.
- **`Control` + `Control::Scene` with typed dirty flags (`mount` + `sync`).** Eliminates full
  diffing, but still forces the mounted-versus-unmounted split and sticky event flags onto every
  control. Rejected in favor of single-struct controls with `ReservedId` and a provided
  `Control::apply_layout`.
- **Generic `LayoutProcessor<T>` tagging layout items with `DesktopTarget` and maintaining a reverse
  target index.** Would answer both hit-to-target and target-to-layout-item inside the processor,
  but `tokio::task_local!` cannot be generic over `T` (breaking the concrete task-local
  `LayoutChange` queue or forcing type erasure), and `DesktopControl` already has to resolve
  controls by id for commands and non-target internals (`TitleBar`, `Matrix`). Rejected in favor of
  a pure non-generic `LayoutProcessor` with `DesktopControl::target_at` and
  `DesktopControl::layout_item_of`.
- **Valueless mark in `LayoutProcessor` plus an external `Id<LayoutItem> → DesktopTarget` table.**
  Duplicates both lookup directions outside the processor and requires dropped-id reporting so dense
  `Id<LayoutItem>` reuse cannot alias stale target entries. Rejected.
- **`EventRouter<Id<LayoutItem>>` with `Control::deliver_event` and bubbled actions.** Requires
  solving six bridges upfront in Phase 4 (dropped-id reporting for dense ID reuse, drag-capture
  plane hits, `HostedView` to `InstanceManager` forwarding, hover target resolution, modifier-target
  comparison against keyboard `DesktopTarget`, and subtree removal cleanup) before any sub-control
  outside `DesktopTarget` exists. Rejected in favor of keeping `EventRouter<DesktopTarget>` over
  `DesktopControl::target_at` / `layout_item_of` and deferring control-local pointer dispatch until
  needed.
- **Running `LayoutProcessor` outside ADR 0043's effect graph ("at the end of a transaction").**
  Running layout last leaves `UpdateDesiredCamera` and `UpdateHover` on the previous layout table
  (empty in `Setup`), while running layout before effects leaves `RefreshMcpIndicators` header text
  changes unlaid. Rejected in favor of a single subject-less `DesktopEffect::Layout` inside
  ADR 0043.
- **Migrating desktop presenters incrementally with `DesktopLayoutState` and `LayoutProcessor`
  coexisting.** Rejected. Coexistence would require bridging two placement tables, two hit testers,
  and two target-tree representations across half-migrated presenters. Phase 3 tests `LayoutProcessor`
  and its layouters in isolation, and Phase 4 switches the desktop over in one pull request.
- **`Location` with `presence: Option<LocationPresence>` in `massive-scene`.** Would let structural
  changes create `Location` upfront without a transform, matching the earlier glossary sketch.
  Rejected. It grows every `Location` (including non-layout locations in applications) from 16 B to
  24 B (+50%), adds `Option` branches per hop in `resolve_dependencies`, `Location::resolve`,
  `Scene`, `StructuralAnimations`, and `render_pipeline_batches`, and emits `Create(None)` plus
  `Update(Some)` (+50% scene changes and lifetime work) on every new layout item.
- **`LocationParent::Detached` in `massive-scene` for `InstanceRoot` and unindexed views.** Cleaner
  in raw scene inspection than `(Root(World), alpha = 0.0)`, but spreads `Option<ResolvedLocation>`
  and `Option<LocationSpace>` across five files in `massive-scene` and `massive-renderer` plus
  detached-ancestor checks in `StructuralAnimations` for one external-subtree caller whose
  `alpha = 0.0` root already causes zero GPU draws. Rejected.
- **Leaf-only controls separated from layout stages (earlier ADR 0052 draft).** Prevented
  `Project`, `Launcher`, `Panel`, and `Desktop` from being reusable controls (violating P6 and P13).
  Rejected.
- **Dense `u32`-indexed control arena (`Vec<Option<Box<dyn AnyControl>>>` or closed enum).** Offers
  `O(1)` random-id and resize dispatch, but a closed enum breaks open reusable controls (P6) while a
  type-erased arena boxes every leaf control, requires `Any` downcasting and manual subtree drops,
  and creates Rust `&mut self` versus `&mut arena` borrow conflicts when a composite control mutates
  its own child controls. Because `LayoutProcessor` already keeps all 60–120 Hz hot paths in dense
  `Vec`s and `changed_children_of` gives `O(k × depth)` pruned resize walks, recursive owned structs
  match hot-path performance with far better Rust ergonomics. Rejected.
- **Flat target-keyed `Aggregates` maps for controls.** Keeps `O(1)` hash lookup by target id, but
  prevents composite controls from owning or testing children standalone (P6, P13) and retains
  `ProjectMap` dual-borrow conflicts. Rejected.
- **Non-layout items in a separate placement and hit-test registry outside `LayoutProcessor`.**
  Duplicates location driving, settled-transform storage, and hit-test merging across two
  subsystems. Rejected in favor of `PlacementMode::Direct` inside `LayoutProcessor`.
- **Transforming one world-space `screen_ray` per pointer event by `resolved_transform.inverse()`.**
  Loses ~0.1 px precision at deep fractal nesting (`1e-8` scale), as
  [render_geometry.rs](../../renderer/src/render_geometry.rs#L134-L136) already notes. Replaced by
  per-candidate `(projection * model).inverse()` with unnormalized `far_local - near_local` rays,
  which stay scale-invariant and full-precision.
- **Ordering 3D ray hits by exact float `t` first.** Coplanar layout items compute `t` through
  different `(projection * model).inverse()` transforms, so 1-ULP rounding can let a backdrop beat
  a coplanar foreground control before `hit_layer` or `scene_depth` breaks the tie. Replaced by a
  best-hit fold with `COPLANAR_T_EPSILON` (`1e-9`).
- **Splitting startup into multiple transactions, or ordering `ApplyPlacement` top-down.** Rejected
  for violating P8 and ADR 0043's order independence.
- **Forbidding `Movement`s inside controls, movement groups, or keeping `animate: bool` / `Control::snap()`.**
  Rejected in Phase 1. Snap scopes factor out animation control without restricting custom
  `Movement`s.
- **Detecting first placement in the renderer (from drawn visuals or scene change batch boundaries)
  or in `DesktopLayoutState`, or snapping the first `animate_with` in `massive-motion`.** Rejected
  for breaking hidden first placements into collapsed visors, scene change batch coalescing, or live
  initial animations.
- **A `placed` flag in `LayoutItemHandle`, marked during the size walk.** The provided
  `Control::apply_layout` can reach a field of the implementing control only through accessors on
  the trait, through code in every control, or through a second owner of the flag that must be kept
  in step. It also stays false for handles no walk reaches, such as a `Matrix` arrangement. Rejected
  in favor of a count that the handle stores when it queues its `Create` and compares with the
  queue's count of taken passes. Nothing writes that count after construction, so no walk has to
  reach the handle.
