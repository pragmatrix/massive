# Controls

**Solves:** What the desktop draws and arranges, from a title bar up to the desktop itself, becomes a
reusable control laid out in one 3D space by a layout processor, with no first-appearance
workarounds, no state-to-scene diffing, and no per-control animation flags.

## Status: proposed

Phase 1 (snap scopes and 3D box/ray geometry) is implemented. Designed together with
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md) (proposed), where both ADRs define one
unified architecture for controls, arrangements, pure 3D layouters, the in-task layout processor,
and non-hierarchical 3D ray hit testing. Amends
[ADR 0040](archive/0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md),
adding `ReservedId<T>`, `Change::Discard`, and end-of-batch validation of same-batch
retain-before-create in `LifetimeProcessor`. Amends
[ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md),
replacing `Measure`, `Place`, `ApplyPlacement`, and `LayoutZoomLevelIndicator` with
`DesktopEffect::Layout`, and amends
[ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md) so `resize_window` marks `Layout` and
`UpdateDesiredCamera`. Amends
[ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md), resolving its known
limitation, replacing its root snap and `SnapPresentation` effect with snap scopes, and deleting
`StructuralLocation` and `TransitionKind::AnimateFrom`.

## Problems this ADR should solve

P6 to P12 of the [roadmap](../../ROADMAP.md), together with
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md). Phase 1 has solved P12 and, partly,
P9. This design also keeps layout, controls, and hit testing independent of the desktop so it
prepares for P13 (the desktop as a control) and P14 (focusable controls that take keys and IME
input).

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
  (from `TitleBar`, `LauncherTile`, `HostedView`, and `Badge` up to `Panel`, `Launcher`, `Project`,
  and `Desktop`) bundle their state, visuals, movements, arrangements, child controls, and input
  handling behind one interface, with no `Control::Scene` split and no `animate: bool` or `snap()`
  methods.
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
**arrangement tree**, **layouter**, **layout item**, **layout change**, **layout processor**,
**target tree**, **structural change**, **structural location**, and **snap scope**. This ADR
introduces two additional types:

- A **reserved id** (`ReservedId<T>`) is a linear, non-`Clone` RAII owner of a pre-acquired scene
  object id (`Id<T>`) that has not been submitted yet. It either transfers ownership into a live
  `Handle<T>` via `submit`, or emits `Change::Discard(id)` on drop so the lifetime processor
  returns the id safely after the scene change batch.
- An **entry** (`Entry`) states how a layout item's scene location enters on its first animated
  placement: `AtOnce`, `From(Transform)`, or `Follow(Id<LayoutItem>)`. It is ignored inside a snap
  scope.

### Composite controls in a recursive owned tree and derived `DesktopTopology`

- A control is not restricted to leaves. A control owns its state, visuals, custom `Movement`s,
  arrangements, child controls, and pointer input handling directly.
- Controls form a **recursive owned Rust tree** (the **control tree**). `DesktopControl` owns its
  root arrangement, its root `ProjectControl`, and its direct overlays (`Badge`, `HoverOutline`).
  `ProjectControl` owns its `TitleBar` and its child slot controls (`LauncherControl` and nested
  `ProjectControl`s). `LauncherControl` owns its `LauncherTile`, its `PanelControl`s (each owning a
  `TitleBar` and its `HostedView`s), and its connector overlay. `StartInstance` immediately creates
  the instance's primary `PanelControl` (panel 0, with its `TitleBar`) before `CreateView` arrives,
  so camera framing and title bar metrics exist from the instance's start.
- Fixed internal controls (`TitleBar` inside `ProjectControl` and `PanelControl`, `LauncherTile`
  inside `LauncherControl`, `Badge` inside `DesktopControl`) live inline in their parent struct
  with zero boxing, zero downcasting, and static dispatch. Dropping a control automatically drops
  its subtree and releases every `LayoutItemHandle`, `Visual`, and `Movement`.
- Moving slots across projects (`MoveSlot`, `Group`, `Ungroup`) takes the child control out of the
  source `ProjectControl` and inserts it into the destination `ProjectControl`, avoiding dual-borrow
  conflicts on flat project maps.
- `DesktopTarget` and `FocusableTarget` collapse into one 5-variant enum naming addressable targets
  only: `Desktop`, `Project(ProjectId)`, `Launcher(LaunchProfileId)`, `Instance(InstanceId)`, and
  `View(InstanceId, ViewId)`. `ProjectPart`, `InstancePart`, `OrderedHierarchy<DesktopTarget>`,
  `TopologyChange`, and [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs) are
  deleted. Internal layout parts (`Header`, `Matrix`, `TitleBar`) live inside their owning controls.
- `DesktopTopology<'a>` becomes a zero-storage borrowed view over `(&'a RuntimeConfiguration,
  &'a InstanceStore)`, where `InstanceStore` holds `Map<InstanceId, InstanceSession>` and
  `Map<LaunchProfileId, Vec<InstanceId>>`. `InstanceSession` holds non-visual per-instance state
  (`KeyHandler` for `Cmd+T`/`Cmd+W`/`Cmd+Enter`, `pacing`, `parameters`, `full_screen`,
  `nested_instances`, `parent_instance`, and unplaced `InstanceRoot`s).
- Structural changes mutate domain state (`RuntimeConfiguration` or `InstanceStore`) and
  `DesktopControl` together in one handler. Commands that need a target's control (`project_mut`,
  `launcher_mut`, `panel_mut`) descend 2 to 5 hops from `DesktopControl` using
  `configuration.slot_of_content(...)` and `instance_store.launcher_of(...)`.
- Pointer routing uses `EventRouter<Id<LayoutItem>>` over `LayoutProcessor`'s non-generic 3D hit
  test. On a hit, `LayoutProcessor::item_path(item_id)` yields the ancestor chain from root to the
  hit layout item, and `DesktopControl::deliver_event(path, event)` delivers the pointer event to
  the owning control and bubbles typed actions (such as `FocusSuggestion`) back up. `LayoutProcessor`
  therefore never knows `DesktopTarget`, and child controls inside a `TitleBar` (such as buttons or
  a future editable text box for P14) receive their own hits independently.
- Spatial arrangement rules stay in pure, stateless 3D `Layouter`s
  ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). `SharedColumnCounts` and
  `DesktopEffect::RefreshColumnCount` stay because
  [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs) and
  [selection.rs](../../desktop/src/desktop_system/selection.rs) read shared column counts before
  layout runs, and `RefreshColumnCount` pushes the updated `shared_column_count` into each affected
  `ProjectControl`'s `Matrix` layouter. `selection_outline` and `selection_camera` compute selected
  slot bounds through a pure `matrix_area_box(...)` helper shared with the `Matrix` layouter.
  `LauncherControl` pushes `connector_lanes` and `center_visor_view` into its `Visor` layouter
  before layout runs.

### Single-struct controls with no `Control::Scene`, no `mount`/`update`, and no diffing

- Every control is **one plain Rust struct**. There is no `Control::Scene` associated type, no
  `ControlNode<C>` wrapper, no mounted-versus-unmounted split, and no state-to-scene diffing.
- A control creates its `LayoutItemHandle`, its `Handle<Visual>`s, any internal child
  `Handle<Location>`s (such as `TitleBar`'s `text_location` or `LauncherTile`'s `fade_location`),
  and its `Movement`s directly in `new()`. It attaches those scene objects to
  `self.item.location_id()`, the pre-acquired `Id<Location>` reserved by its `LayoutItemHandle`.
- **One size hook (`set_size`) driven by `Control::apply_layout`:** After `LayoutProcessor::process`
  returns `LayoutEvents`, the caller invokes `root.apply_layout(&events)`. Each control inspects
  `events.size_update(self.layout_item())` and descends only into child controls whose layout items
  appear in `events.changed_children_of(...)`.
  - On a control's **first placement**, `apply_layout` flips `self.item.mark_placed()` and wraps the
    `set_size(size)` call in a `SnapScope`. Inside `TitleBar::set_size`,
    `m.size.animate_with(a, RatioSize(size.xy()), ...)` snaps directly to the real first size with
    zero animation time allocated, and animates smoothly on every later resize using the exact same
    code path. `Option<Animated<RatioSizedRect>>` and `available_width: Option<u32>` go away.
  - Because `MovementRuntime::run_actions()` runs in `Frame::submission()` after `LayoutProcessor`
    and `apply_layout` finish, empty initial `Visual`s created in `new()` receive their real shapes
    before the scene change batch is submitted and never flash on screen.
- **Property setters versus explicit entry and one-shot animations:**
  - Property setters whose transitions should animate only after the control has appeared on screen
    (`TitleBar::set_background_color`, `LauncherTile::fade_out`, `LauncherTile::fade_in`,
    `LauncherTile::set_mcp_activation`) queue modifications through
    `self.item.modify_property(&self.movement, ...)`. While `!self.item.is_placed()`,
    `modify_property` queues with `AnimationMode::Snap`, so properties mutated during the creation
    transaction (such as `AddProject` plus `ConfigureMcp`, or `AddLauncher` plus `StartInstance`)
    start at their final value instead of animating out of constructor defaults. Once placed, it
    uses `task_context::animation_mode()`.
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
  On move-only frames (such as expanding or collapsing a visor), `LayoutEvents::is_empty()` is true
  and `apply_layout` does not walk the control tree, while `LayoutEvents::settled_changed()` still
  reports that settled transforms updated. On resizes, composite controls descend only into
  arrangements with changed children, avoiding linear scans over unchanged siblings even in large
  arrangements.

### Scene-driving `LayoutProcessor`, effect order, and leak-proof `ReservedId<T>`

- `LayoutProcessor` ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)) sits inside the
  task on a dedicated task-local `LayoutChange` queue separate from `SceneChange`. Every
  `LayoutChange` captures `task_context::animation_mode()` at queue time, matching
  `TaskMovement::modify`, so a snap scope covers the exact layout changes queued inside it even when
  `LayoutProcessor` drains later. Pure output and animation frames skip it in one branch without
  scanning `Visual` scene changes.
- **Effect order in ADR 0043 and ADR 0053:** In the desktop, `LayoutProcessor::process` and
  `DesktopControl::apply_layout` run inside a single subject-less `DesktopEffect::Layout` rank.
  - `Layout` declares `reads: &[RefreshColumnCount, RefreshMcpIndicators, ShowZoomLevel]`, so column
    count updates, MCP header text updates, and zoom-badge updates always finish before layout runs
    and mark `Layout` automatically. Any pending `LayoutChange` queued during a transaction's changes
    also marks `DesktopEffect::Layout` before effects run.
  - `UpdateDesiredCamera` and `UpdateHover` declare `reads: &[Layout]`, so ADR 0043's automatic
    marking re-runs both right after layout, including in the `Setup` transaction.
  - `DesktopSystem::resize_window` ([ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md))
    updates `window_size` on `DesktopControl` and marks `DesktopEffect::Layout` and
    `DesktopEffect::UpdateDesiredCamera`, replacing `Measure` and `LayoutZoomLevelIndicator`.
- Every `LayoutItemHandle` carries one of two placement modes today (open to `Anchored` later for
  popovers and tooltips):
  - **`Arranged`:** Placed by a parent arrangement's `Layouter` (either a leaf size or a nested
    arrangement). Child ordering and per-child metadata (such as sparse `SlotPosition`s in `Matrix`
    or panel metadata in `Visor`) travel inside the parent arrangement's typed `Layouter` aligned
    with its child list `Vec<Id<LayoutItem>>`.
  - **`Direct`:** Placed explicitly with `(LocationParent, TransformedBox, visible)` without an
    enclosing arrangement, covering camera-space HUD controls (`Badge`), `HoverOutline`, command
    palettes, and free 3D objects (P10).
- All structural wiring and removal paths use `Id<LayoutItem>`, not `Id<Location>`:
  - Moving a control to another parent arrangement updates its `LayoutItemHandle` parent directly
    during the structural change. If the layout item is still unplaced, `LayoutProcessor` creates its
    `Location` directly under the new parent. If it is already placed, `LayoutProcessor` emits one
    `LocationTransition::Animate` carrying both the new parent and the new presence.
  - `Entry::Follow(leader_item)` names an `Id<LayoutItem>`. `LayoutProcessor` emits `Follow`
    transitions in a tiny pass right after top-down location creation, so `Follow` works even when
    the leader was added in the same transaction.
  - **`Ungroup` fade-out ownership:** `Ungroup` consumes the removed project via
    `ProjectControl::fade_out_attached_to(self, moved_slot_item)`. That method calls
    `self.vstack.detach_attached_to(moved_slot_item)` (emitting `LayoutChange::Detach`) and calls
    `self.header.fade_out()`, which hands `TitleBar`'s `text` visual and fade movement to
    `MovementRuntime::release_when_settled`. Before overwriting settled transforms, `LayoutProcessor`
    reads the pre-pass relative offset between `vstack` and `moved_slot_item`. After top-down
    placement moves `moved_slot_item`'s `Location` out of the project's matrix (preventing any
    parent cycle), `LayoutProcessor` calls `set_parent` and `transform.update` (no transition) and
    drops its `Handle<Location>`. `LifetimeProcessor` keeps the `header` and `vstack` locations alive
    until the fading `text` visual drops at settlement. If `vstack` was never placed, `Detach` is a
    no-op.
- **`massive-scene::Location` stays unchanged (16 B) and `TransitionKind::AnimateFrom` is deleted:**
  - `LayoutProcessor` creates every laid-out `Location` top-down at its first placement at its real
    parent and real `Presence`. For an animated `Entry::From(origin)`, it creates `Location` at
    `Presence::new(origin, visible)` and immediately sends `TransitionKind::Animate` to
    `Presence::new(placement_transform, visible)`. Because the parent is already placed top-down,
    the renderer resolves `origin` under the parent cleanly without `TransitionKind::AnimateFrom` or
    `StructuralUpdate::local_starts`.
  - `Location`, `LocationParent`, `ResolvedLocation`, `Scene`, `LocationTransforms`, and
    `Renderer::render_pipeline_batches` gain zero `Option` wrappers and zero per-frame branches.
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
    `end_unreferenced` deletes any visuals dropped in the same batch, `LifetimeProcessor` asserts
    `!is_alive(id) && !is_referenced(id)` for every discarded id and returns it via
    `id_generator::release_all(&ended)` without emitting any `RenderChange::Delete`. For every id in
    `pending_creates`, it asserts `is_alive(id) || !is_referenced(id)`, catching any live visual
    pointing at an uncreated location loudly in the offending batch.
  - Because `SceneState::apply_changes`
    ([scene_state.rs](../../renderer/src/scene/scene_state.rs#L39-L64)) only writes table rows for
    plain `Visual`, `Location`, and `Transform` object creates and updates without walking parent
    chains mid-batch (only `LocationTransition` walks parents in `StructuralAnimations::apply_transition`,
    and `LayoutProcessor` emits `Create(Location)` top-down before any transition on a layout item or
    its descendants), `massive-renderer` needs no change for `Create(Visual)` preceding
    `Create(Location)` in one batch.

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
  (`LocationSpace::World` or `LocationSpace::Camera`), honoring the `AnimationMode` captured on
  each `LayoutChange`. Moving across spaces uses a snap scope or a non-transition update.
- **Client-side custom `Movement`s.** Local animations (`TitleBar`'s `RatioSize`, `fade_in`,
  `fade_out`, `LauncherTile`'s fade and MCP color, `HostedView`'s `view_alpha`, `Badge`'s timeline,
  `HoverOutline`, and future custom 3D animations) stay in `Movement`s so they ride rigidly along a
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
- **Single settled-transform source:** Hit testing and IME coordinate mapping read directly from
  `LayoutProcessor`'s dense settled-transform table (settled target values only, matching ADR 0050's
  rule that clicks during a move land on targets). Invisible layout items (or layout items under an
  invisible ancestor) are skipped immediately, preserving visibility-gated hit testing. Pure
  non-hittable arrangements (such as `VStack`, `Matrix`, and `Visor`) set `hit_testable = false`
  and are excluded from hit testing so enclosing layout wrappers never compete with nested
  hit-testable controls.
- **Deep-nesting ray precision:** As [render_geometry.rs](../../renderer/src/render_geometry.rs#L134-L136)
  documents, mapping a single world-space `screen_ray` through `resolved_transform.inverse()` loses
  about 0.1 px at fractal scale `1e-8`. Hit testing therefore unprojects each candidate directly
  through `(projection * model).inverse()` with unnormalized `dir = far_local - near_local`.
  Because `Sim(3)` is affine, the resulting hit parameter `t` in `[0, 1]` equals the exact
  fractional distance along the screen ray from near plane to far plane, so `t` stays strictly
  comparable across differently scaled layout items with zero world-space cancellation error.
- **Coarse box and optional control refinement:** `Ray::intersect_box` tests each visible
  hit-testable layout item's local `(0, 0, 0)..size` box (collapsing to `z = 0` plane intersection
  for planar layout items). Box-shaped and planar controls inherit the default `Control::hit_test`
  and need no control-tree lookup during hit testing. Only controls that opt into `custom_hit_test`
  (such as dials or 3D meshes) refine coarse box hits through `Control::hit_test(local_ray, box_hit)`.
- **Coplanar-safe hit ordering and clipping:** Camera-space hits beat world-space hits. Within a
  space, hit testing folds directly for the single best hit rather than calling `sort_by` with a
  tolerance comparator. When two candidates differ in `t` by more than `COPLANAR_T_EPSILON` (`1e-9`),
  the smaller `t` wins. When `|a.t - b.t| <= COPLANAR_T_EPSILON`, ties break by
  `(Reverse(hit_layer), Reverse(scene_depth))`, so 1-ULP rounding across distinct
  `(projection * model).inverse()` transforms never lets a coplanar backdrop beat a foreground
  control (such as a button or text box on a `TitleBar`, or a panel over a `LauncherTile`). Clipping
  is explicit via optional clip volumes on layout items checked along the ancestor chain in
  `LayoutProcessor`.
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
  `Transform::IDENTITY` will stay permanent. While unmounted, `Renderer::render_pipeline_batches`
  skips all draws at `alpha == 0.0`.
- `StartInstance` will create the instance's primary `PanelControl` (panel 0, with its `TitleBar`
  starting at `alpha = 0.0`) immediately and keep `InstanceRoot` on `InstanceSession` until
  `CreateView` gives the view its panel and stack indices. `HostedView::new` will take
  `InstanceRoot` over, call `view_parent_location.set_parent(self.item.location_id())` (plain
  update, working identically in `World` or `Camera` space), create `InstanceBackground` under
  `background_location`, and start its `view_alpha` movement (`0.0 → 1.0`) on `view_parent_location`
  (fading both `view_location` and `background_location` together) while panel 0's `TitleBar` fades
  in via its own `alpha` movement.
- **Same-transaction drop safety (`HostedView::drop`):** Dropping a `HostedView` resets
  `view_parent_location` back to `(LocationSpace::World, alpha = 0.0)` before `self.item` drops.
  If a `HostedView` is dropped in its creating transaction before `LayoutProcessor` ever submits its
  `Location`, resetting the parent releases the reference to `self.item.location_id()` in the same
  batch, so `LifetimeProcessor`'s `Discard` check sees zero live references.
- `HostedView::set_size(size)` updates `view_transform` to `Transform::from_translation(size.center())`,
  resizes `InstanceBackground` to `Rect::from_size(size.xy())`, and records a `ViewEvent::Resized`
  when `size` differs from `self.view_size`.
- Collapsed-visor placement visibility is enforced at both levels. `Visor` sets `visible = false` on
  non-center `PanelControl`s' `Location`s, and the center `PanelControl`'s arrangement sets
  `visible = false` on non-primary `HostedView`s' `Location`s when collapsed. Neither conflicts with
  `view_parent_location`'s `view_alpha`, because `Location::resolve` multiplies parent and child
  alphas.

### Startup stays one transaction

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration, the primary
  instance's `StartInstance`, and its `initial_submission` stay in one `Setup` transaction. Its
  structural changes build `DesktopControl`, `ProjectControl`s, `LauncherControl`s, `PanelControl`,
  `TitleBar`, and `HostedView`, and immediately call `launcher.fade_out()`, `present_view()`, and
  `set_view_title()`. `DesktopEffect::Layout` runs `LayoutProcessor`, creating all `Location`s at
  their real presences and calling `apply_layout` inside the `Setup` snap scope, and
  `UpdateDesiredCamera` and `UpdateHover` then run automatically from `reads: &[Layout]`, so
  everything appears at once with zero animation time allocated.

### Concrete desktop controls

- **`DesktopControl` (replaces `DesktopPresenter` and desktop layout wiring).** Owns its root
  arrangement, its root `ProjectControl`, its `Direct` camera-space `Badge`, and its `Direct`
  world-space `HoverOutline`.
- **`ProjectControl` (replaces `ProjectPresenter` and `ProjectMatrixPresenter`).** Owns a `VStack`
  arrangement over its inline `TitleBar` header and its `Matrix` arrangement, owns its child slot
  controls (`LauncherControl` and nested `ProjectControl`s), receives `shared_column_count` updates
  from `RefreshColumnCount`, holds `last_focused_slot`, and implements
  `fade_out_attached_to(self, moved_slot_item)` for `Ungroup`.
- **`LauncherControl` (replaces `LauncherPresenter`).** Owns a `Layered` arrangement (with
  `LayerSizing::PrimaryChild(0)`) over its inline `LauncherTile` control (clickable backdrop, name
  visual, `EventManager`, `LauncherMovement` for `fader` and MCP `background_color`) and its `Visor`
  arrangement, owns its `PanelControl`s (creating panel 0 on `StartInstance`) and (later) connector
  overlay, and tracks `center_visor_view` and remembered views.
- **`PanelControl` and `HostedView` (replace `InstancePresenter`'s visuals and layout).** Each
  `PanelControl` on the `Visor` arrangement owns a `VStack` arrangement over its inline `TitleBar`
  and its `HostedView`s (with no separate `content_location`). Clicking `TitleBar`'s backdrop
  bubbles `FocusSuggestion(DesktopTarget::Instance(id))` per
  [ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), while child
  controls placed on `TitleBar` handle their own clicks independently. Each `HostedView` owns its
  `InstanceRoot` and `view_alpha` movement over `view_parent_location`. `InstanceSession` in
  `InstanceStore` keeps non-visual per-instance state (`KeyHandler`, `pacing`, `parameters`,
  `full_screen`, `nested_instances`, `parent_instance`, unplaced `InstanceRoot`s) keyed by
  `InstanceId`.
- **`TitleBar` (replaces `TitleBarPresenter`).** One struct holding `item: LayoutItemHandle`,
  `style`, `content`, `size`, `measured_size`, `movement: Movement<TitleBarMovement>` (with
  `size: Animated<RatioSize>`, `background_color: Animated<Color>`, `alpha: Animated<f32>`),
  `text_transform`, and `text: Handle<Visual>`. Drops `scene_transform`, `RatioSizedRect`,
  `placement: Option<_>`, and `available_width: Option<u32>`.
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

`Layouter` and 3D layout primitives (`VStack`, `HStack`, `Layered`, `ScaleToFit`) live in
`massive-layout`. `LayoutProcessor`, `LayoutItemHandle`, `LayoutChange`, and `Control` live in a
desktop-agnostic module inside `massive-desktop` (with zero `DesktopTarget` imports, ready to
extract into a shared UI crate when a second client uses controls).

```rust
/// Stateless 3D arrangement rule (`massive-layout`).
pub trait Layouter: fmt::Debug {
    fn measure(&self, children: &[MeasuredLayout<3>]) -> MeasuredLayout<3>;
    fn place(
        &self,
        parent_size: LayoutSize<3>,
        children: &[MeasuredLayout<3>],
        placements: &mut [Placement<Transform, 3>],
    );
}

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
    /// Positioned by `parent`'s `Layouter`. Child order and per-child metadata live on the parent
    /// arrangement's child list and `Layouter` value.
    Arranged { parent: Id<LayoutItem> },
    Direct { parent: LocationParent, placement: TransformedBox, visible: bool },
}

/// Queue entry sent from `LayoutItemHandle` into the task-local layout change queue.
/// Each change captures `task_context::animation_mode()` at queue time.
pub struct QueuedLayoutChange {
    pub animation_mode: AnimationMode,
    pub change: LayoutChange,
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
    SetMeasured { id: Id<LayoutItem>, measured: MeasuredLayout<3> },
    SetLayouter {
        id: Id<LayoutItem>,
        children: Vec<Id<LayoutItem>>,
        layouter: Box<dyn Layouter>,
    },
    SetPlacementMode { id: Id<LayoutItem>, mode: PlacementMode },
    SetEntry { id: Id<LayoutItem>, entry: Entry },
    SetHitTestable { id: Id<LayoutItem>, hit_testable: bool },
    SetHitLayer { id: Id<LayoutItem>, hit_layer: i32 },
    SetCustomHitTest { id: Id<LayoutItem>, enabled: bool },
    SetClip { id: Id<LayoutItem>, clip: Option<Bounds3> },
    Detach { id: Id<LayoutItem>, attach_to: Id<LayoutItem> },
    Drop { id: Id<LayoutItem> },
}

pub enum LayoutItemContent {
    Leaf(MeasuredLayout<3>),
    Arrangement { children: Vec<Id<LayoutItem>>, layouter: Box<dyn Layouter> },
}

/// Single-owner handle to one layout item in `LayoutProcessor`, emitting `LayoutChange`s on
/// mutation and drop.
#[derive(Debug)]
pub struct LayoutItemHandle {
    id: Id<LayoutItem>,
    location_id: Id<Location>,
    placed: Cell<bool>,
}

impl LayoutItemHandle {
    pub fn new_leaf(mode: PlacementMode, measured: MeasuredLayout<3>) -> Self;
    pub fn new_arrangement(
        mode: PlacementMode,
        children: Vec<Id<LayoutItem>>,
        layouter: impl Layouter + 'static,
    ) -> Self;
    pub fn new_direct(
        parent: LocationParent,
        placement: TransformedBox,
        visible: bool,
    ) -> Self;

    pub fn id(&self) -> Id<LayoutItem>;
    /// Pre-acquired scene location id, valid for attaching visuals and child locations in `new()`.
    pub fn location_id(&self) -> Id<Location>;
    pub fn is_placed(&self) -> bool;
    /// Marks this layout item as placed when `Control::apply_layout` handles its first placement.
    pub fn mark_placed(&self);

    pub fn set_measured(&mut self, measured: MeasuredLayout<3>);
    pub fn set_layouter(&mut self, children: Vec<Id<LayoutItem>>, layouter: impl Layouter + 'static);
    pub fn set_placement_mode(&mut self, mode: PlacementMode);
    pub fn set_entry(&mut self, entry: Entry);
    pub fn set_hit_testable(&mut self, hit_testable: bool);
    pub fn set_hit_layer(&mut self, hit_layer: i32);
    pub fn set_custom_hit_test(&mut self, enabled: bool);
    pub fn set_clip(&mut self, clip: Option<Bounds3>);

    /// Queues a property animation on `movement`: snaps before first placement, and uses the
    /// task's current animation mode once placed.
    pub fn modify_property<T>(
        &self,
        movement: &Movement<T>,
        modifier: impl FnOnce(&mut T, &mut dyn AnimationAllocator) + Send + Sync + 'static,
    );
    /// Detaches this layout item's location for an exit animation attached to `attach_to` at their
    /// pre-pass relative offset, then drops the layout item.
    pub fn detach_attached_to(self, attach_to: Id<LayoutItem>);
}

/// Compact output of one `LayoutProcessor::process` pass.
pub struct LayoutEvents { /* resized/first-placed sizes, ancestor markers, settled_changed */ }

impl LayoutEvents {
    pub fn is_empty(&self) -> bool;
    /// True when any settled 3D transform or visibility changed, including move-only frames.
    pub fn settled_changed(&self) -> bool;
    /// Returns the layout item's new size if it was placed for the first time or resized, and
    /// whether this is its first placement (which `Control::apply_layout` runs in a `SnapScope`).
    pub fn size_update(&self, item: Id<LayoutItem>) -> Option<(Size3, bool)>;
    /// Exact child layout items of `arrangement` that have a size update in their subtree.
    pub fn changed_children_of(&self, arrangement: Id<LayoutItem>) -> &[Id<LayoutItem>];
}

impl LayoutProcessor {
    pub fn process(&mut self) -> LayoutEvents;
    pub fn settled_transform(&self, item: Id<LayoutItem>) -> Option<Transform>;
    pub fn settled_box(&self, item: Id<LayoutItem>) -> Option<TransformedBox>;
    /// Ancestor path from root down to `item` for `Control::deliver_event`.
    pub fn item_path(&self, item: Id<LayoutItem>, out: &mut Vec<Id<LayoutItem>>);
    /// Precision-safe, coplanar-safe 3D ray hit test over visible hit-testable layout items.
    pub fn hit_test(
        &self,
        geometry: &RenderGeometry,
        screen_point: Point,
        refine: impl FnMut(Id<LayoutItem>, &Ray, RayHit) -> Option<RayHit>,
    ) -> Option<HitResult>;
}
```

### `Control`

```rust
/// A self-contained, single-phase UI control. Controls may be leaves or composites that define
/// arrangements and own child controls directly.
pub trait Control: fmt::Debug {
    /// Typed actions emitted in response to input. `()` for display-only controls.
    type Action;

    /// The layout item anchoring this control in `LayoutProcessor`.
    fn layout_item(&self) -> Id<LayoutItem>;

    /// Applies pending size updates from `LayoutProcessor::process` along changed subtrees.
    ///
    /// Leaf controls check `events.size_update(self.layout_item())`, call `mark_placed()`, and
    /// wrap first-placement `set_size` in a `SnapScope`. Composite controls also descend into
    /// child controls whose layout items appear in `events.changed_children_of(...)`.
    fn apply_layout(&mut self, events: &LayoutEvents);

    /// Applies a new 3D size from `apply_layout`.
    fn set_size(&mut self, size: Size3);

    /// Refines a 3D ray hit inside this control's local `(0, 0, 0)..size` box.
    ///
    /// Called only for controls that opt into `custom_hit_test` after coarse box intersection.
    fn hit_test(&self, _local_ray: &Ray, box_hit: RayHit) -> Option<RayHit> {
        Some(box_hit)
    }

    /// Routes a pointer or focus `ViewEvent` along `path` (from `LayoutProcessor::item_path`)
    /// down to the target control and bubbles typed actions back up.
    ///
    /// Keyboard and IME delivery remain on the target tree (ADR 0020) until P14 introduces
    /// focusable text controls.
    fn deliver_event(
        &mut self,
        path: &[Id<LayoutItem>],
        event: ViewEvent,
    ) -> CollectingVec<Self::Action> {
        if path.len() == 1 && path[0] == self.layout_item() {
            self.handle_event(event)
        } else {
            CollectingVec::Empty
        }
    }

    /// Handles a pointer or focus `ViewEvent` addressed directly to this control.
    fn handle_event(&mut self, _event: ViewEvent) -> CollectingVec<Self::Action> {
        CollectingVec::Empty
    }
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
  in one batch, same-batch add+drop with and without visuals, dropped `ReservedId` returning its ID
  without emitting `Delete`, and panic when a live visual references a discarded or never-created
  ID.

### Phase 3: Pure 3D `Layouter`s, `LayoutProcessor`, and `Control` core (`massive-layout`, `massive-desktop`)

- Add the stateless 3D `Layouter` trait and reusable 3D layouters (`VStack`, `HStack`, `Layered`
  with `LayerSizing`, `ScaleToFit`) in `massive-layout`.
- Build `LayoutItemHandle`, `QueuedLayoutChange` / `LayoutChange` task-local queue (capturing
  `animation_mode()` at queue time), `LayoutProcessor` (dense `Vec`s, `Arranged` and `Direct` modes,
  top-down `Location` creation, `Follow` pass, `Detach`, settled 3D transform table, `LayoutEvents`
  with `changed_children_of` and `settled_changed`, `item_path`, and coplanar-safe 3D ray hit
  testing via `(projection * model).inverse()` with `COPLANAR_T_EPSILON` best-hit fold), and
  `Control` in a desktop-agnostic module inside `massive-desktop`.
- *Verification:* unit tests for incremental measure/place skipping, move-only frames emitting empty
  `LayoutEvents` with `settled_changed == true`, `Entry::From` and same-transaction `Entry::Follow`,
  `Detach` cycle freedom, queue-time snap scope capture, 3D AABB/planar ray hit testing at deep
  scale (`1e-8`), coplanar `COPLANAR_T_EPSILON` tie-breaking by `hit_layer` and `scene_depth`,
  exclusion of non-hittable arrangements, clip volumes, and camera-space hit precedence.

### Phase 4: Migrate desktop controls, 3D hit testing, and protocol cleanup (`massive-desktop`, `massive-motion`, `massive-scene`, `massive-renderer`)

Phase 4 lands as a single switch-over pull request so `DesktopLayoutState` and `LayoutProcessor`
never coexist half-migrated.

- Implement pure 3D `Matrix` (plus shared `matrix_area_box`) and `Visor` layouters (moving hidden
  depth baseline into `Visor`).
- Convert desktop presenters into recursive controls (`DesktopControl`, `ProjectControl`,
  `LauncherControl`, `PanelControl`, `TitleBar`, `LauncherTile`, `HostedView`, `Badge`,
  `HoverOutline`), shrink `InstanceRoot` (with `HostedView::drop` resetting `view_parent_location`),
  collapse `DesktopTarget` and `FocusableTarget` into one 5-variant enum, and replace
  `OrderedHierarchy<DesktopTarget>`, `TopologyChange`, `reparenting.rs`, `ProjectPart`, and
  `InstancePart` with derived `DesktopTopology<'a>` over `(&RuntimeConfiguration, &InstanceStore)`.
- Switch [hit_tester.rs](../../desktop/src/hit_tester.rs),
  [event_router.rs](../../desktop/src/event_router.rs) (`EventRouter<Id<LayoutItem>>`),
  [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs), and
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) to read
  `LayoutProcessor`'s settled 3D table. Delete `children_may_overflow()`,
  `hit_test_overflow_overlays_with_depth()`, `LayoutContext`, `TargetLayout`, `StructuralLocation`,
  and obsolete `DesktopEffect` variants (`Measure`, `Place`, `ApplyPlacement`,
  `LayoutZoomLevelIndicator`), adding `DesktopEffect::Layout` (keeping `RefreshColumnCount`) and
  updating `DesktopSystem::resize_window` ([ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md)).
- Remove `TransitionKind::AnimateFrom` from `massive-scene` and `massive-renderer` (plus
  `local_starts` in `StructuralAnimations`), and replace `RatioSizedRect` with `RatioSize` in
  `massive-motion`.
- *Verification:* full `just qa` and all behavioral desktop system tests (including
  `an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands`, `snap_scopes`, and
  `a_view_selects_itself_while_a_title_bar_selects_its_instance`), adapting internal test helpers
  that previously read `system.placement`, `DesktopTarget::title_bar`, or `DesktopTarget::matrix` to
  query `LayoutProcessor` and `DesktopControl`.

### Phases 5–7: Multi-view panels, connectors, and nested instances (ADR 0046 Steps 3–5)

- **Phase 5:** View layout metadata (`panel_index`, `stack_index`, ports, connectors) in
  `massive-applications`, replacing the single `ViewHost::view_parent`
  ([instance_context.rs](../../applications/src/instance_context.rs)) with per-view desktop-owned
  parent locations so an instance's views can live in separate `PanelControl`s, plus multiple
  `HostedView`s per `PanelControl` and multiple panels per instance on `Visor`.
- **Phase 6:** Settle the ADR 0050 live-position and arc-crossing amendment, then implement the
  connector overlay and renderer connector shapes.
- **Phase 7:** Nested instances, updating `massive/docs/security.md` and the client's
  `docs/security.md` in the same change.

## Consequences

- Controls are single-phase, reusable, and composable from leaf controls up to `DesktopControl`,
  with no `Control::Scene` split, no state-to-scene diffing, and no per-control first-placement
  workarounds or animation flags.
- `LayoutProcessor` runs on dense `u32` `Vec`s in a dedicated `LayoutChange` queue, leaving 60–120
  Hz output and animation frames untouched and emitting zero control size callbacks on move-only
  layout frames.
- `massive-scene::Location` stays 16 bytes with zero new branches in `Location::resolve`,
  `LocationTransforms`, or `Renderer::render_pipeline_batches`, while `StructuralLocation`,
  `TransitionKind::AnimateFrom`, and `StructuralUpdate::local_starts` are deleted.
- `ReservedId<T>` and `Change::Discard(Id<T>)` guarantee that pre-acquired location ids cannot leak
  or be prematurely reused across threads, even on same-transaction cancellation or stack unwinding.
- `DesktopEffect` keeps its ADR 0043 read-order graph with `RefreshColumnCount`,
  `RefreshMcpIndicators`, `ShowZoomLevel`, `Layout`, `UpdateDesiredCamera`, `SynchronizeCamera`,
  `UpdateHover`, and host system effects, eliminating per-target `Measure`/`Place`/`ApplyPlacement`
  effects and top-down effect-ordering workarounds.
- `OrderedHierarchy<DesktopTarget>`, `TopologyChange`, `ProjectPart`, and `InstancePart` go away,
  replaced by derived `DesktopTopology<'a>` and `EventRouter<Id<LayoutItem>>`.
- Coplanar-safe 3D ray hit testing and IME coordinate mapping work uniformly across arranged
  controls, camera-space HUDs, and free 3D objects while maintaining sub-pixel precision under deep
  fractal nesting, leaving a clear path for P13 (desktop as a control) and P14 (editable controls
  taking keys and IME input).
- `TitleBar`'s client-side `RatioSize` movement stays frame-locked with renderer structural
  animations because both evaluate at `RenderSubmission::animation_time`
  ([ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md)).

## Considered options

- **`Control` + `Control::Scene` with `mount`/`update` state-to-scene diffing (earlier ADR 0052 draft).**
  Rejected. Funneling all changes through one blind `update(&mut scene, size)` forced duplicating
  state in `Scene`, turned one-shot animations (`fade_in`, `Badge::show`) into sticky flags, pushed
  a mounted-versus-unmounted split onto every control, and scaled poorly to complex multi-visual
  controls.
- **`Control` + `Control::Scene` with typed dirty flags (`mount` + `sync`).** Eliminates full
  diffing, but still forces the mounted-versus-unmounted split and sticky event flags onto every
  control. Rejected in favor of single-struct controls with `ReservedId` and first-`set_size` snap
  scopes.
- **Generic `LayoutProcessor<DesktopTarget>` tagging layout items with `DesktopTarget` and keeping
  `EventRouter<DesktopTarget>`.** Would give hit testing a direct `DesktopTarget`, but couples
  `LayoutProcessor` to desktop types and prevents interactive child controls inside a `TitleBar`
  (buttons or an editable text box for P14) from receiving their own hits independently of
  `DesktopTarget`. Rejected in favor of a non-generic `LayoutProcessor` with
  `EventRouter<Id<LayoutItem>>` and `Control::deliver_event`.
- **Running `LayoutProcessor` outside ADR 0043's effect graph ("at the end of a transaction").**
  Running layout last leaves `UpdateDesiredCamera` and `UpdateHover` on the previous layout table
  (empty in `Setup`), while running layout before effects leaves `RefreshMcpIndicators` header text
  changes and `ShowZoomLevel` updates unlaid. Rejected in favor of a single subject-less
  `DesktopEffect::Layout` inside ADR 0043.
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
  for breaking hidden first placements into collapsed visors, batch coalescing, or live initial
  animations.
