# Controls

**Solves:** What the desktop draws and arranges, from a title bar up to the desktop itself, becomes a
reusable control laid out in one 3D space by a layout processor, with no first-appearance
workarounds, no state-to-scene diffing, and no per-control animation flags.

## Status: proposed

Phase 1 (snap scopes and 3D box/ray geometry) is implemented. Designed together with
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md) (proposed), where both ADRs define one
unified architecture for controls, arrangements, pure 3D layouters, the in-task layout processor,
and non-hierarchical 3D ray hit testing. Amends
[ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md), resolving its known
limitation, replacing its root snap and `SnapPresentation` effect with snap scopes, and removing
`StructuralLocation`'s placement state and `TransitionKind::AnimateFrom` from the scene protocol.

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

The [glossary](../../GLOSSARY.md) defines **control**, **arrangement**, **arrangement tree**,
**layouter**, **layout item**, **layout change**, **layout processor**, **target tree**,
**structural change**, **structural location**, and **snap scope**. This ADR introduces two
additional types:

- A **reserved id** (`ReservedId<T>`) is a linear, non-`Clone` RAII owner of a pre-acquired scene
  object id (`Id<T>`) that has not been submitted yet. It either transfers ownership into a live
  `Handle<T>` via `submit`, or emits `Change::Discard(id)` on drop so the lifetime processor
  returns the id safely after the scene change batch.
- An **entry** (`Entry`) states how a layout item's scene location enters on its first animated
  placement: `AtOnce`, `From(Transform)`, or `Follow(Id<LayoutItem>)`. It is ignored inside a snap
  scope.

### Composite controls in a recursive owned tree

- A control is not restricted to leaves. A control owns its state, visuals, custom `Movement`s,
  arrangements, child controls, and input handling directly.
- Controls form a **recursive owned Rust tree**. `DesktopControl` owns its root `ProjectControl`
  and its direct overlays (`Badge`, `HoverOutline`). `ProjectControl` owns its `TitleBar` and its
  child slot controls (`LauncherControl` and nested `ProjectControl`s). `LauncherControl` owns its
  `LauncherTile`, its `PanelControl`s (each owning a `TitleBar` and its `HostedView`s), and its
  connector overlay.
- Fixed internal controls (`TitleBar` inside `ProjectControl` and `PanelControl`, `LauncherTile`
  inside `LauncherControl`, `Badge` inside `DesktopControl`) live inline in their parent struct
  with zero boxing, zero downcasting, and static dispatch. Dropping a control automatically drops
  its subtree and releases every `LayoutItemHandle`, `Visual`, and `Movement`.
- Moving slots across projects (`MoveSlot`, `Group`, `Ungroup`) takes the child control out of the
  source `ProjectControl` and inserts it into the destination `ProjectControl`, avoiding dual-borrow
  conflicts on flat project maps.
- The **target tree** shrinks to addressable targets only: `Desktop`, `Project`, `Launcher`,
  `Instance`, and `View`. Internal layout parts (`Header`, `Matrix`, `TitleBar`) leave the target
  tree. Runtime session state of an instance (`pacing`, `parameters`, `full_screen`,
  `nested_instances`, `parent_instance`) stays in a flat map keyed by `InstanceId`.
- Spatial arrangement rules stay in pure, stateless 3D `Layouter`s
  ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). Owning composite controls compute
  pre-measure structural inputs (`shared_column_count` in `ProjectControl`, `connector_lanes` and
  `center_visor_view` in `LauncherControl`) and push them into their layouters before layout runs.

### Single-struct controls with no `Control::Scene`, no `mount`/`update`, and no diffing

- Every control is **one plain Rust struct**. There is no `Control::Scene` associated type, no
  `ControlNode<C>` wrapper, no mounted-versus-unmounted split, and no state-to-scene diffing.
- A control creates its `LayoutItemHandle`, its `Handle<Visual>`s, any internal child
  `Handle<Location>`s (such as `TitleBar`'s `text_location` or `LauncherTile`'s `fade_location`),
  and its `Movement`s directly in `new()`. It attaches those scene objects to
  `self.item.location_id()`, the pre-acquired `Id<Location>` reserved by its `LayoutItemHandle`.
- **One size hook (`set_size`):** `Control::set_size(&mut self, size: Size3)` runs on first
  placement and whenever layout changes the control's 3D size.
  - On a control's **first placement**, `LayoutProcessor` wraps the `set_size(size)` call in a
    `SnapScope`. Inside `TitleBar::set_size`, `m.size.animate_with(a, RatioSize(size.xy()), ...)`
    snaps directly to the real first size with zero animation time allocated, and animates smoothly
    on every later resize using the exact same code path. `Option<Animated<RatioSizedRect>>` and
    `available_width: Option<u32>` go away.
  - Because `MovementRuntime::run_actions()` runs in `Frame::submission()` after `LayoutProcessor`
    and `set_size()` finish, empty initial `Visual`s created in `new()` receive their real shapes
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
- **Pruned resize delivery (`O(k × depth)`):** After running layout, `LayoutProcessor` returns a
  compact `LayoutEvents` buffer listing only items that were placed for the first time or whose
  `Size3` changed, together with `changed_children_of(arrangement_id)` markers. On move-only frames
  (such as expanding or collapsing a visor), `LayoutEvents` is empty and no control traversal runs.
  On resizes, composite controls descend only into arrangements with changed children, avoiding
  linear scans over unchanged siblings even in large containers.

### Scene-driving `LayoutProcessor` and leak-proof `ReservedId<T>`

- `LayoutProcessor` ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)) sits inside the
  task on a dedicated task-local `LayoutChange` queue separate from `SceneChange`. Pure output and
  animation frames skip it in one branch without scanning `Visual` scene changes.
- Every `LayoutItemHandle` carries one of two placement modes today (open to `Anchored` later for
  popovers and tooltips):
  - **`Arranged`:** Placed by a parent arrangement's `Layouter` (either a leaf size or a nested
    arrangement).
  - **`Direct`:** Placed explicitly with `(LocationParent, TransformedBox, visible)` without an
    enclosing arrangement, covering camera-space HUD controls (`Badge`), `HoverOutline`, command
    palettes, and free 3D objects (P10).
- All structural wiring uses `Id<LayoutItem>`, not `Id<Location>`:
  - Moving a control to another parent arrangement updates its `LayoutItemHandle` parent directly
    during the structural change. If the item is still unplaced, `LayoutProcessor` creates its
    `Location` directly under the new parent. If it is already placed, `LayoutProcessor` emits one
    `LocationTransition::Animate` carrying both the new parent and the new presence.
  - `Entry::Follow(leader_item)` names an `Id<LayoutItem>`. `LayoutProcessor` emits `Follow`
    transitions in a tiny pass right after top-down location creation, so `Follow` works even when
    the leader was added in the same transaction.
  - `Ungroup` emits a single `LayoutChange::Detach { item, attach_to }` during the structural
    change. Before overwriting settled transforms, `LayoutProcessor` reads the pre-pass relative
    offset between `item` and `attach_to`. After top-down placement moves `attach_to`'s `Location`
    out of `item`'s matrix (preventing any parent cycle), `LayoutProcessor` calls `set_parent` and
    `transform.update` (no transition) and drops the location handles so the lifetime processor
    keeps them alive until `TitleBar`'s fade-out visuals finish. If `item` was never placed,
    `Detach` is a no-op.
- **`massive-scene::Location` stays unchanged (16 B) and `TransitionKind::AnimateFrom` is deleted:**
  - `LayoutProcessor` creates every laid-out `Location` top-down at its first placement at its real
    parent and real `Presence`. For an animated `Entry::From(origin)`, it creates `Location` at
    `Presence::new(origin, visible)` and immediately sends `TransitionKind::Animate` to
    `Presence::new(placement_transform, visible)`. Because the parent is already placed top-down,
    the renderer resolves `origin` under the parent cleanly without `TransitionKind::AnimateFrom` or
    `StructuralUpdate::local_starts`.
  - `Location`, `LocationParent`, `ResolvedLocation`, `Scene`, `LocationTransforms`, and
    `Renderer::render_pipeline_batches` gain zero `Option` wrappers and zero per-frame branches.
- **Leak-proof and race-free `ReservedId<T>` (`massive-scene`):**
  - `LayoutItemHandle::new` acquires `ReservedId<Location>::new()`, keeps the copyable
    `Id<Location>` for controls to attach visuals and child locations, and moves `ReservedId<Location>`
    by value inside `LayoutChange::Create` into `LayoutProcessor`.
  - `ReservedId<T>` is not `Clone`. Calling `reserved.submit(value)` transfers ownership into a live
    `Handle<T>` without running `Drop`. Dropping `ReservedId<T>` before `submit` (for example on a
    same-transaction add and drop, a transaction error, or stack unwinding) emits
    `Change::Discard(id)` into the same `SceneChange` FIFO queue as `Handle::drop`.
  - `LifetimeProcessor` ([lifetime_processor.rs](../../scene/src/lifetime_processor.rs)) relaxes
    same-batch reference ordering: `retain` increments `counts[id]` even if `Create(id)` comes later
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
    `Visual` and `Location` creates and never resolves parent chains mid-batch, `massive-renderer`
    needs no change for `Create(Visual)` preceding `Create(Location)` in one batch.

### External animation control (snap scopes — implemented in Phase 1)

Controls remain free to mount custom `Movement`s, while animation control lives outside `Control`:

- **Structural location animations in the renderer
  ([ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md)).** `LayoutProcessor`
  drives position, rotation, uniform scale, re-parenting, `Entry::From`, `Entry::Follow`, and
  placement visibility fades in each location's root space (`LocationSpace::World` or
  `LocationSpace::Camera`). Moving across spaces uses a snap scope or a non-transition update.
- **Client-side custom `Movement`s.** Local animations (`TitleBar`'s `RatioSize`, `fade_in`,
  `fade_out`, `LauncherTile`'s fade and MCP color, a panel's `view_alpha`, `Badge`'s timeline,
  `HoverOutline`, and future custom 3D animations) stay in `Movement`s so they ride rigidly along a
  moving or `Follow`ing parent location without detaching into root space.
- **`AnimationAllocation` and `SnapScope`.** `AnimationAllocator::allocate_animation_time`
  ([animated.rs](../../motion/src/animated.rs)) returns `AnimationAllocation::Animate(Instant)` or
  `AnimationAllocation::Snap`. On `Snap`, `Animated::animate_with` shows the target at once without
  extending `AnimationCoordinator`'s ending time. A target the value already heads for is skipped
  before allocating, so setting an already-headed target inside a snap scope leaves that motion
  running.
- **Task-local snap scopes.** `AnimationCoordinator`
  ([animation_coordinator.rs](../../animation/src/animation_coordinator.rs)) counts open snap
  scopes, opened by `task_context::snap_scope()` (`!Send` guard `SnapScope`).
  `Movement::queue_modification` stores the `AnimationMode` captured at queue time
  ([movement_runtime.rs](../../animation/src/movement_runtime.rs)), and `TaskMovement::modify`
  reads the current task's mode. A scope therefore covers only the modifications queued inside it,
  leaving concurrent fades untouched during a window resize or a control's first `set_size`.
- **One decision per transaction.** `TransactionContext` decides before the first change whether the
  transaction animates and opens one `SnapScope` for the whole transaction when it does not,
  replacing ADR 0050's `SnapPresentation` effect, root snap, `TransitionKind::SnapSubtree`, and
  per-presenter `animate: bool` flags.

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
  rule that clicks during a move land on targets). Invisible items (or items under an invisible
  ancestor) are skipped immediately, preserving visibility-gated hit testing.
- **Deep-nesting ray precision:** As [render_geometry.rs](../../renderer/src/render_geometry.rs#L134-L136)
  documents, mapping a single world-space `screen_ray` through `resolved_transform.inverse()` loses
  about 0.1 px at fractal scale `1e-8`. Hit testing therefore unprojects each candidate directly
  through `(projection * model).inverse()` with unnormalized `dir = far_local - near_local`.
  Because `Sim(3)` is affine, the resulting hit parameter `t` in `[0, 1]` equals the exact
  fractional distance along the screen ray from near plane to far plane, so `t` stays strictly
  comparable across differently scaled nodes with zero world-space cancellation error.
- **Coarse box and optional control refinement:** `Ray::intersect_box` tests each visible hit-testable
  item's local `(0, 0, 0)..size` box (collapsing to `z = 0` plane intersection for planar items).
  Box-shaped and planar controls inherit the default `Control::hit_test` and need no control-tree
  lookup during hit testing. Only controls that opt into `custom_hit_test` (such as dials or 3D
  meshes) refine coarse box hits through `Control::hit_test(local_ray, box_hit)`.
- **Hit ordering and clipping:** Camera-space hits beat world-space hits. Within a space, hits are
  ordered by `(ray_hit.t, Reverse(hit_layer), Reverse(scene_depth))`. Clipping is explicit via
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
- `InstanceRoot::new` returns `(InstanceRoot, view_location)` and creates `view_parent_location`
  at `(LocationSpace::World, Transform::IDENTITY, alpha = 0.0)`, `view_transform`, `view_location`
  (relative to `view_parent_location`), and `background_location` (sharing `view_transform`,
  relative to `view_parent_location`). `view_parent_location`'s `Transform::IDENTITY` is permanent.
  While unmounted, `Renderer::render_pipeline_batches` skips all draws at `alpha == 0.0`.
- `StartInstance` keeps `InstanceRoot` on the instance's session state until `CreateView` gives the
  view its panel and stack indices. `HostedView::new` takes `InstanceRoot` over, calls
  `view_parent_location.set_parent(self.item.location_id())` and `set_alpha(1.0)` (plain updates,
  working identically in `World` or `Camera` space), and creates `InstanceBackground` under
  `background_location`.
- `HostedView::set_size(size)` updates `view_transform` to `Transform::from_translation(size.center())`,
  resizes `InstanceBackground` to `Rect::from_size(size.xy())`, and records a `ViewEvent::Resized`
  when `size` differs from `self.view_size`.
- Placement visibility for a collapsed visor lives on `PanelControl`'s `Location` (`0.0` while
  collapsed, `1.0` when expanded), never conflicting with `view_parent_location`'s unmounted
  `alpha = 0.0`.

### Startup stays one transaction

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration, the primary
  instance's `StartInstance`, and its `initial_submission` stay in one `Setup` transaction. Its
  structural changes build `DesktopControl`, `ProjectControl`s, `LauncherControl`s, `PanelControl`,
  `TitleBar`, and `HostedView`, and immediately call `launcher.fade_out()`, `present_view()`, and
  `set_view_title()`. `LayoutProcessor` creates all `Location`s at their real presences and calls
  `set_size()` inside the `Setup` snap scope, so everything appears at once with zero animation time
  allocated.

### Concrete desktop controls

- **`DesktopControl` (replaces `DesktopPresenter` and desktop layout wiring).** Owns its root
  arrangement, its root `ProjectControl`, its `Direct` camera-space `Badge`, and its `Direct`
  world-space `HoverOutline`.
- **`ProjectControl` (replaces `ProjectPresenter` and `ProjectMatrixPresenter`).** Owns a `VStack`
  arrangement over its inline `TitleBar` header and its `Matrix` arrangement, owns its child slot
  controls (`LauncherControl` and nested `ProjectControl`s), computes `shared_column_count` for its
  child projects, and holds `last_focused_slot`.
- **`LauncherControl` (replaces `LauncherPresenter`).** Owns a `Layered` arrangement over its
  inline `LauncherTile` control (clickable backdrop, name visual, `EventManager`, `LauncherMovement`
  for `fader` and MCP `background_color`) and its `Visor` arrangement, owns its `PanelControl`s and
  (later) connector overlay, and tracks `center_visor_view` and remembered views.
- **`PanelControl` and `HostedView` (replace `InstancePresenter`'s visuals and layout).** Each
  `PanelControl` on the `Visor` arrangement owns a `VStack` arrangement over its inline `TitleBar`
  and its `HostedView`s, plus its `content_location` (`view_alpha` movement). `InstanceSession`
  keeps non-visual per-instance runtime state (`pacing`, `parameters`, `full_screen`,
  `nested_instances`, `parent_instance`, unplaced `InstanceRoot`s) keyed by `InstanceId`.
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

### `LayoutItemHandle`, `LayoutChange`, and `LayoutProcessor`

`Layouter` and 3D layout primitives (`VStack`, `HStack`, `Layered`, `ScaleToFit`) live in
`massive-layout`. `LayoutProcessor`, `LayoutItemHandle`, and `Control` live in a desktop-agnostic
module inside `massive-desktop` (with zero `DesktopTarget` imports, ready to extract into a shared
UI crate when a second client uses controls).

```rust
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
    Arranged { parent: Id<LayoutItem>, order: usize },
    Direct { parent: LocationParent, placement: TransformedBox, visible: bool },
}

/// Single-owner handle to one item in `LayoutProcessor`, emitting `LayoutChange`s on mutation
/// and drop.
#[derive(Debug)]
pub struct LayoutItemHandle {
    id: Id<LayoutItem>,
    location_id: Id<Location>,
    placed: Cell<bool>,
}

impl LayoutItemHandle {
    pub fn id(&self) -> Id<LayoutItem>;
    /// Pre-acquired scene location id, valid for attaching visuals and child locations in `new()`.
    pub fn location_id(&self) -> Id<Location>;
    pub fn is_placed(&self) -> bool;
    /// Queues a property animation on `movement`: snaps before first placement, and uses the
    /// task's current animation mode once placed.
    pub fn modify_property<T>(
        &self,
        movement: &Movement<T>,
        modifier: impl FnOnce(&mut T, &mut dyn AnimationAllocator) + Send + Sync + 'static,
    );
    /// Detaches this item's location for an exit animation attached to `attach_to` at their
    /// pre-pass relative offset, then drops the item.
    pub fn detach_attached_to(self, attach_to: Id<LayoutItem>);
}

/// Compact output of one `LayoutProcessor::process` pass.
pub struct LayoutEvents { /* resized/first-placed sizes + ancestor changed_children_of markers */ }

impl LayoutEvents {
    pub fn is_empty(&self) -> bool;
    /// Returns the item's new size if it was placed for the first time or resized, and whether
    /// this is its first placement (which runs inside a `SnapScope`).
    pub fn size_update(&self, item: Id<LayoutItem>) -> Option<(Size3, bool)>;
    /// Exact child items of `arrangement` that have a size update in their subtree.
    pub fn changed_children_of(&self, arrangement: Id<LayoutItem>) -> &[Id<LayoutItem>];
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

    /// Applies a new 3D size from `LayoutProcessor`.
    ///
    /// On first placement, the caller wraps this call in a `SnapScope` so size motions snap to
    /// the real first size while concurrent entry animations keep animating. Later resizes run
    /// in the transaction's normal animation mode.
    fn set_size(&mut self, size: Size3);

    /// Refines a 3D ray hit inside this control's local `(0, 0, 0)..size` box.
    ///
    /// Called only for controls that opt into `custom_hit_test` after coarse box intersection.
    fn hit_test(&self, _local_ray: &Ray, box_hit: RayHit) -> Option<RayHit> {
        Some(box_hit)
    }

    /// Handles a pointer, key, or IME event delivered to this control.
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

- Add the stateless 3D `Layouter` trait and reusable 3D layouters (`VStack`, `HStack`, `Layered`,
  `ScaleToFit`) in `massive-layout`.
- Build `LayoutItemHandle`, `LayoutChange` task-local queue, `LayoutProcessor` (dense `Vec`s,
  `Arranged` and `Direct` modes, top-down `Location` creation, `Follow` pass, `Detach`, settled 3D
  transform table, `LayoutEvents` with `changed_children_of`, and precision-safe 3D ray hit testing
  via `(projection * model).inverse()`), and `Control` in a desktop-agnostic module inside
  `massive-desktop`.
- *Verification:* unit tests for incremental measure/place skipping, move-only frames emitting zero
  `LayoutEvents`, `Entry::From` and same-transaction `Entry::Follow`, `Detach` cycle freedom,
  3D AABB/planar ray hit testing at deep scale (`1e-8`), `hit_layer` tie-breaking, clip volumes,
  and camera-space hit precedence.

### Phase 4: Migrate desktop controls, 3D hit testing, and protocol cleanup (`massive-desktop`, `massive-motion`, `massive-scene`, `massive-renderer`)

- Implement pure 3D `Matrix` and `Visor` layouters (moving hidden depth baseline into `Visor`).
- Convert desktop presenters into recursive controls (`DesktopControl`, `ProjectControl`,
  `LauncherControl`, `PanelControl`, `TitleBar`, `LauncherTile`, `HostedView`, `Badge`,
  `HoverOutline`) and slim the target tree to `Desktop`, `Project`, `Launcher`, `Instance`, `View`.
- Switch [hit_tester.rs](../../desktop/src/hit_tester.rs),
  [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs), and
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) to read
  `LayoutProcessor`'s settled 3D table. Delete `children_may_overflow()`,
  `hit_test_overflow_overlays_with_depth()`, `LayoutContext`, `TargetLayout`, `StructuralLocation`,
  and obsolete `DesktopEffect` variants (`Measure`, `Place`, `ApplyPlacement`,
  `LayoutZoomLevelIndicator`, `RefreshColumnCount`).
- Remove `TransitionKind::AnimateFrom` from `massive-scene` and `massive-renderer` (plus
  `local_starts` in `StructuralAnimations`), and replace `RatioSizedRect` with `RatioSize` in
  `massive-motion`.
- *Verification:* full `just qa` and all desktop system tests (including
  `an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands` and `snap_scopes`).

### Phases 5–7: Multi-view panels, connectors, and nested instances (ADR 0046 Steps 3–5)

- **Phase 5:** View layout metadata (`panel_index`, `stack_index`, ports, connectors) in
  `massive-applications`, multiple `HostedView`s per `PanelControl`, and multiple panels per
  instance on `Visor`.
- **Phase 6:** Settle the ADR 0050 live-position and arc-crossing amendment, then implement the
  connector overlay and renderer connector shapes.
- **Phase 7:** Nested instances, updating `massive/docs/security.md` and the client's
  `docs/security.md` in the same change.

## Consequences

- Controls are single-phase, reusable, and composable from leaf widgets up to `DesktopControl`,
  with no `Control::Scene` split, no state-to-scene diffing, and no per-control first-placement
  workarounds or animation flags.
- `LayoutProcessor` runs on dense `u32` `Vec`s in a dedicated `LayoutChange` queue, leaving 60–120
  Hz output and animation frames untouched and emitting zero control callbacks on move-only layout
  frames.
- `massive-scene::Location` stays 16 bytes with zero new branches in `Location::resolve`,
  `LocationTransforms`, or `Renderer::render_pipeline_batches`, while `TransitionKind::AnimateFrom`
  and `StructuralUpdate::local_starts` are deleted.
- `ReservedId<T>` and `Change::Discard(Id<T>)` guarantee that pre-acquired location ids cannot leak
  or be prematurely reused across threads, even on same-transaction cancellation or stack unwinding.
- `DesktopEffect` shrinks to non-layout domain effects (`RefreshMcpIndicators`, `ShowZoomLevel`,
  `UpdateDesiredCamera`, `SynchronizeCamera`, `UpdateHover`, and host system effects), with no
  effect-ordering workarounds for layout or reparenting.
- 3D ray hit testing and IME coordinate mapping work uniformly across arranged controls,
  camera-space HUDs, and free 3D objects while maintaining sub-pixel precision under deep fractal
  nesting, leaving a clear path for P13 (desktop as a control) and P14 (editable controls taking
  keys and IME input).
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
- **Leaf-only controls separated from container stages (earlier ADR 0052 draft).** Prevented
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
- **Splitting startup into multiple transactions, or ordering `ApplyPlacement` top-down.** Rejected
  for violating P8 and ADR 0043's order independence.
- **Forbidding `Movement`s inside controls, movement groups, or keeping `animate: bool` / `Control::snap()`.**
  Rejected in Phase 1. Snap scopes factor out animation control without restricting custom
  `Movement`s.
- **Detecting first placement in the renderer (from drawn visuals or scene change batch boundaries)
  or in `DesktopLayoutState`, or snapping the first `animate_with` in `massive-motion`.** Rejected
  for breaking hidden first placements into collapsed visors, batch coalescing, or live initial
  animations.
