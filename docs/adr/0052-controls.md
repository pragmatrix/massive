# Controls

## Status: proposed

Amends [ADR 0046](0046-projects-and-launchers-are-layout-stages.md), where it defines when a placed
node creates its scene objects, how leaf controls separate from layout stages and animation
control, and how both expand into 3D with non-hierarchical ray hit testing. Amends
[ADR 0050](0050-structural-animations-run-in-the-renderer.md), resolving its known limitation and
removing placement state from `StructuralLocation` and `TransitionKind::AnimateFrom` from the scene
protocol.

## Context

In [ADR 0050](0050-structural-animations-run-in-the-renderer.md), presenters are created when a
transaction applies its changes, before layout runs. Each presenter submits its scene handles at
construction with placeholder values that no layout chose.

- Every structural location starts at `Transform::IDENTITY` and alpha 1
  ([structural_location.rs](../../desktop/src/structural_location.rs)). `StructuralLocation`
  therefore keeps `stage: PlacementStage { Unplaced(Entry), Placed }` so its first placement does
  not animate out of that creation value, and `reparent` skips transitions while unplaced.
- `TitleBarPresenter` animates a `RatioSizedRect` in a client-side `Movement`
  ([title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs)). It starts with
  `placement: None`, submits an empty background `Visual` and an identity `scene_transform`, and
  guards `set_placement` on `movement.placement` being `None` so the first placement replaces the
  placeholder without snapping a concurrent `fade_in`.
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

We investigated removing `PlacementStage` by detecting first placements in the renderer (from
whether a visible visual was ever drawn below a location, or from creation within the same scene
change batch) or in `DesktopLayoutState`. Each of those alternatives fails on a real flow or shifts
state rather than removing it (see "Considered options"). The root cause stays in presenter
construction. Creating scene objects before their first placement exists forces every owner of an
animated scene value to invent placeholder defaults and handle its first placement separately.

At the same time, massive is heading in three architectural directions that shape the solution:

- **Reusable controls separated from layout and animation control.** Controls (such as title bars,
  launcher tiles, hosted views, badges, buttons, and custom 3D widgets) should bundle their own
  state, visuals, custom `Movement`s, and local input handling behind one interface so they can be
  built and reused independently. Spatial arrangement of children belongs in pure layouters and
  layout stages ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). Controlling whether
  animations run or snap belongs in the animation runtime (`MovementGroup`), not in per-control
  `animate: bool` flags or `Control::snap()`.
- **Native 3D space.** Massive's scene (`Transform` in `Sim(3)`, `Presence`, `StructuralLocation`),
  camera ([pixel_camera.rs](../../geometry/src/pixel_camera.rs)), ray geometry
  ([ray.rs](../../geometry/src/ray.rs)), and layout primitives (`RANK` and `LayoutAxis::DEPTH` in
  [dimensional_types.rs](../../layout/src/dimensional_types.rs)) are already 3D-capable, and the
  visor already places panels in 3D space. Hardcoding 2D `TransformedRect` and `z = 0` plane hit
  testing into the new control boundary would create an artificial 2D/3D wall as soon as 3D
  controls or 3D layouters arrive.
- **Placement beyond one layout hierarchy.** Today [hit_tester.rs](../../desktop/src/hit_tester.rs)
  walks `OrderedHierarchy` and needs `children_may_overflow()` and
  `hit_test_overflow_overlays_with_depth()` because visor panels overflow their launcher's layout
  box. Camera-space indicators (`ZoomLevelIndicator`), floating overlays (tooltips, popovers,
  command palettes), cross-branch connectors
  ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)), hover outlines, and free 3D
  spatial objects do not belong inside a single parent-clipped layout tree.

## Decision

### Terms

- A **control** is a self-contained leaf UI unit that bundles its own state, intrinsic 3D size,
  visuals, optional custom `Movement`s, ray hit refinement, and local input handling behind one
  interface. A control never arranges external children and never implements `snap()` or branches
  on `animate: bool`. A live control exists only once placed.
- A **control spec** (`Control::Spec`) is the plain creation data that describes an unplaced
  control before its first placement exists, so layout can measure its intrinsic 3D size without
  creating scene objects and then consume the spec by value to construct the live control.
- An **unplaced control** (`UnplacedControl<C>`) pairs a control spec with its optional animated
  first-placement `Entry`. It exists only until a placement pass consumes it into a placed node.
- A **placed node** keeps its meaning from
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md) as the umbrella term for any live,
  placed member of the scene: either a **placed control** (`PlacedControl<C>`, a leaf) or a
  **placed stage** (`PlacedStage<L>`, an interior layout stage). Both share `PlacedLocation`
  (`StructuralLocation`, current 3D size, and placement visibility).
- A **layout stage** (`LayoutStage<L>`) keeps its meaning from
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md). It arranges child stages and placed
  controls in 3D via a pure `Layouter`, and owns no visuals or pointer handling of its own.
- A **placement source** is any mechanism that supplies `(LocationParent, TransformedBox, visible,
  animate)` for one or more placed nodes. A layout stage tree is one placement source. Direct 3D
  or camera-space positioning and cross-branch attachments are others.
- A **movement group** (`MovementGroup`) is an external control handle in `massive-animation` that
  governs whether animations assigned to that group animate or snap (and, later, pause or scale in
  speed) without threading control flags through `Control`.

### Layout and animation control stay separate from leaf controls

- Spatial arrangement of children (`Stack`, `Matrix`, `Visor`, `Layered`, `ScaleToFit`, `Overlay`)
  lives exclusively in `Layouter`s and `LayoutStage`s. A `Control` never implements
  `place_children` and never receives a slice of child measurements.
- Controls may still mount any custom `Movement`s they need (such as `TitleBar`'s `RatioSize`,
  color fades, alpha fades, or future custom 3D springs, ripples, and spinners), while **animation
  control** (snapping, suppressing animations during `Setup` or window resize, and separating
  structural from style animations) lives exclusively in `MovementGroup` and `StructuralLocation`.
  `Control` takes no `animate: bool` and has no `snap()` method.
- Controls are strictly leaf nodes. A `Control` reports only its own intrinsic 3D size
  (`measure_spec` / `measure`), writes visuals into its local 3D box under `location`, refines ray
  hits inside that box, and handles local events to emit typed `Action`s.
- Both layout stages (`UnplacedStage<L>` -> `PlacedStage<L>`) and controls (`UnplacedControl<C>` ->
  `PlacedControl<C>`) follow the same first-placement rule through a shared `PlacedLocation`. A
  newly added stage or control holds no `StructuralLocation` until the top-down `ApplyPlacement`
  pass creates it at its real parent and presence.
- Where a single presenter today mixes arrangement with visuals or input, it decomposes into a
  layout stage and one or more leaf controls aligned with
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md):
  - A project is a `VStack` stage over a `TitleBar` leaf control and a `Matrix` stage.
  - A launcher is a `Layered` stage placing a clickable `LauncherTile` leaf control (backdrop,
    label, MCP color, click-to-start) behind a `Visor` stage. This replaces ADR 0046's assumption
    that a visor background is un-hittable plain decoration.
  - Each visor child is a **Panel** (`VStack` stage over a `TitleBar` leaf control and one or more
    `HostedView` leaf controls), matching ADR 0046's decision against a per-instance stage. The
    `Visor` layouter applies each instance's scale, and the panel owns `content_location` for
    `view_alpha` (before multi-view panels arrive, each instance has one panel holding its primary
    view).
  - A camera-space indicator (`ZoomLevelIndicator`) is a `Badge` / `Toast` leaf control placed in
    `LocationSpace::Camera`.

### Controls are constructed at first placement with no synchronization step

- Before first placement, a layout-placed control exists only as an `UnplacedControl<C>` holding
  its plain `Control::Spec` and optional `Entry`, and a layout stage exists only as an
  `UnplacedStage<L>` holding its `LayoutStage<L>` and optional `Entry`. No scene handles, no
  `StructuralLocation`, and no `Movement`s exist yet.
- Layout measures an unplaced control through `C::measure_spec(&spec)` without constructing any
  scene objects.
- Scene placement runs top-down (parent before child) after all `Place` passes and
  `SnapPresentation` have finished, so every node's final 3D placement, visibility, and `animate`
  flag are known before any scene object is created.
- On first placement, `UnplacedControl::place` consumes `self` by value and produces a live
  `PlacedControl<C>` (and `UnplacedStage::place` produces a live `PlacedStage<L>` via the same
  `Entry::place_location`):
  - It creates `StructuralLocation` directly under `parent: LocationParent` at the real presence,
    with no placeholder `identity_location()`.
  - For an animated `From(origin)` entry, it creates `StructuralLocation` at
    `Presence::new(origin, visible)` and immediately transitions it with `TransitionKind::Animate`
    to `Presence::new(placement_transform, visible)`. Because the created location already carries
    the first placement's visibility alpha, `Animate` starts at `(origin, visibility_alpha)`,
    matching what `AnimateFrom` did before.
  - For an animated `Follow(leader)` entry, it creates `StructuralLocation` at
    `Presence::new(placement_transform, visible)` and immediately sends
    `TransitionKind::Follow { leader }`.
  - For a plain or non-animating first placement, it submits only `Create`, sending no location
    transition and allocating no animation time.
  - For controls, it calls `C::new(location.id(), size, spec)` to construct the live control with
    real initial geometry, moving `spec` in by value. Every `Visual` and custom `Movement` starts
    at a real size and transform.
- When a control's placement is already known at creation (such as a camera-space indicator or a
  directly placed overlay), callers can construct `PlacedControl::new` directly without passing
  through `UnplacedControl`.
- Once constructed, the control is a single live struct inside `PlacedControl<C>` that owns its
  `Handle`s and optional custom `Movement`s directly. Methods such as `set_text`,
  `set_background_color`, `fade_out`, and `resize` write directly to those handles and movements
  immediately. There is no dirty flag, no mirrored scene struct, and no `sync_scene` pass.
- On every later placement, `PlacedControl::place` updates `PlacedLocation` (combining a parent
  change and a presence change into one `TransitionKind::Animate` transition when animating within
  the same root space) and calls `control.resize(size)` only when `size` changed. There is no
  `control.snap()`.
- Every `UnplacedControl` and `UnplacedStage` created during a transaction is consumed into a live
  placed node during that same transaction's `ApplyPlacement` pass (`debug_assert!(pending.is_empty())`
  at transaction end). No unplaced node survives between transactions, and hit testing sees only
  placed controls, matching [ADR 0046](0046-projects-and-launchers-are-layout-stages.md).

### External animation control (`StructuralLocation` and `MovementGroup`)

Controls remain free to mount custom `Movement`s, while the **control** over whether animations run
or snap lives outside `Control`:

- **Structural location animations in the renderer
  ([ADR 0050](0050-structural-animations-run-in-the-renderer.md)).** `StructuralLocation` drives
  position, rotation, uniform scale, re-parenting, `Entry::From`, `Entry::Follow`, and placement
  visibility fades in the space of its location's root (`LocationSpace::World` for desktop content,
  `LocationSpace::Camera` for camera-space content). As ADR 0050 enforces
  (`assert_same_root_space` in
  [structural_animations.rs](../../renderer/src/scene/structural_animations.rs)), a transition
  cannot animate a location across `LocationSpace::World` and `LocationSpace::Camera`. Moving a
  node between spaces uses `reparent_at_once` (or `animate = false`). On a non-animating
  transaction, `root.snap_subtree()` ends every running structural location animation in one call.
- **Client-side custom `Movement`s controlled via `MovementGroup`.** Local animations (such as
  `TitleBar`'s `RatioSize`, `fade_in`, `fade_out`, `LauncherTile`'s fade and MCP color, a panel's
  `view_alpha`, `Badge`'s timeline, and any future custom 3D control animations) stay in `Movement`s
  so they can animate custom state and ride rigidly along a moving or `Follow`ing parent location
  without detaching into the root's space.
- **`AnimationAllocation` suppresses time allocation on snap.**
  `AnimationAllocator::allocate_animation_time` ([animated.rs](../../motion/src/animated.rs))
  returns `AnimationAllocation::Animate(Instant)` or `AnimationAllocation::Snap`. When a group is
  snapped, `Animated::animate_with` receives `Snap` and calls `self.snap(target)` directly without
  extending `AnimationCoordinator`'s ending time (eliminating spurious `RenderPacing::Smooth`
  refresh cycles during window resize and `Setup`).
- **Per-group channels inside `MovementRuntime`
  ([movement_runtime.rs](../../animation/src/movement_runtime.rs)).** Each `Animated<T>` call inside
  a `Movement` can target a `MovementGroup` via `context.in_group(group)` and
  `progress.in_group(group)` (defaulting to `MovementGroup::DEFAULT`, with
  `MovementGroup::STRUCTURAL` for layout-driven animations such as `TitleBar`'s `RatioSize`, plus
  host-created custom groups). `MountedMovement` tracks active ending times per group so snapping
  one group finishes only that group's animations without disturbing other fields on the same
  `Movement` (for example, snapping `TitleBar`'s `RatioSize` leaves its `fade_in` and MCP
  `background_color` fade running). If snapping finishes the last active group on a `Settling`
  movement (`release_when_settled`), the runtime drops it and its kept handles immediately.
- **Scoped snapping replaces `Control::snap()`.** `MovementGroup::snap_scope()` returns a guard
  that queues `BeginSnap(group)` on creation (snapping active animations in `group` and switching
  `group` to `Snap` mode for subsequent `Modify` actions in the FIFO inbox) and queues
  `EndSnap(group)` on drop. `MovementGroup::snap_all_scope()` applies the same guard across every
  group. On a window resize (`SnapPresentation`), the desktop wraps `ApplyPlacement` in
  `MovementGroup::STRUCTURAL.snap_scope()` alongside `root.snap_subtree()`. On `Setup` startup
  transactions, the desktop wraps placement and boot mutations in `MovementGroup::snap_all_scope()`
  so startup fades (such as `LauncherTile::fader`) settle immediately with zero time allocated.
  Because scopes govern `MovementRuntime` directly, every control—built-in or custom—snaps without
  `animate: bool` or `Control::snap()`.

### Unified 3D geometry (`RANK = 3`) with 2D as the `depth = 0` subspace

- The stage and control boundary speaks 3D uniformly (`MeasuredLayout<3>`,
  `Placement<Transform, 3>`, `Size3`, `Bounds3`, and `TransformedBox`). Planar 2D controls and 2D
  layouters are not a separate tree type. They are the `depth = 0` subspace (`size.z == 0.0`,
  `expandable_axes[2] == false`), so 2D controls and 3D controls mix freely inside 2D, 2.5D visor,
  and 3D layouters with no lifting adapters.
- Every control draws in local `(0, 0, 0)..size` coordinates:
  - `+x` points right, `+y` points down, and `+z` points toward the camera
    ([pixel_camera.rs](../../geometry/src/pixel_camera.rs)).
  - `z = 0` is the base plane, and positive depth `0..+d` protrudes forward toward the camera.
  - Planar controls (`d = 0`) draw on `z = 0` in `(0, 0, 0)..(w, h, 0)`, matching existing 2D
    `Rect::from_size`, `GlyphRun`, and view coordinates unchanged.
- `TransformedBox` replaces `TransformedRect` at the placement boundary, and
  `Transform::pivoted_at_origin` generalizes from `Point` to `Vector3`. `PlacedLocation` positions
  its `StructuralLocation` at `placement.pivoted_at_origin()`, shifting from the box center
  `(w/2, h/2, d/2)` to `(0, 0, 0)`. Because `Sim(3)` screw interpolation is right-invariant for any
  3D translation (`interpolate(A * L, B * L, t) == interpolate(A, B, t) * L`), placing a node at
  its local origin follows the exact same 3D trajectory as a centered placement.
- A thin `PlanarControl` convenience adapter wraps 2D controls that only know `Size` and
  `MeasuredLayout<2>` into `Control`, converting `(w, h)` to `(w, h, 0)` and `[ex, ey]` to
  `[ex, ey, false]` so planar controls never touch depth.

### Multiple placement sources and three orthogonal graphs

- `Control` and `PlacedControl<C>` are agnostic to what places them. A layout hierarchy is one
  placement source among several, not a global constraint on every control in the scene:
  - **Layout stages** (`Stack`, `Matrix`, `Visor`, `Layered`, `ScaleToFit`, `DepthStack`) measure
    controls and drive them through `UnplacedControl::place` and `PlacedControl::place`.
  - **Direct 3D or camera-space placement** (camera-space HUD indicators, command palettes, dragged
    items, free 3D spatial canvases, gizmos) constructs controls directly with `PlacedControl::new`
    and updates them via `PlacedControl::place` without running a layout pass.
  - **Cross-branch attachments and constraints** (popovers attached next to a target without
    reflowing its parent, floating hover handles, and hover/selection outlines) derive their
    placement from one or more target transforms rather than sitting inside a single parent's
    layout box. (ADR 0046's animated connectors need live renderer positions rather than settled
    targets—see Phase 4 of the implementation plan.)
- Three independent graphs replace one overloaded hierarchy:
  - The **scene transform forest** (`Location` parenting in `massive-scene`, rooted in
    `LocationSpace::World` or `LocationSpace::Camera`).
  - The **focus and ownership tree** (keyboard delivery per
    [ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md),
    `Esc`, MCP, and configuration — the target tree of
    [ADR 0046](0046-projects-and-launchers-are-layout-stages.md)).
  - **Placement sources** driving placed nodes (`PlacedStage` and `PlacedControl`) wherever
    structured layout, direct placement, or attachments fit best.

### Non-hierarchical 3D ray hit testing

- Hit testing no longer walks the layout hierarchy. `DesktopTarget::children_may_overflow()` and
  `HitTester::hit_test_overflow_overlays_with_depth()`
  ([target.rs](../../desktop/src/desktop_system/target.rs),
  [hit_tester.rs](../../desktop/src/hit_tester.rs)) are removed.
- `RenderGeometry` ([render_geometry.rs](../../renderer/src/render_geometry.rs)) exposes
  `screen_ray(pos_px: Point, space: LocationSpace) -> Option<Ray>`, extracting the unprojection
  already performed inside `unproject_to_model_z0` so one normalized ray is computed per active
  coordinate space per pointer event instead of inverting `projection * model` per target.
- Because `StructuralLocation::parent()` yields `LocationParent::Location(Id<Location>)` rather
  than a direct reference to the parent struct, the desktop maintains a lightweight settled
  target-transform index (`Id<Location> -> LocationTarget { parent, local_transform, visible, clip }`)
  updated whenever a `PlacedLocation` is created, placed, or dropped. This table holds settled
  target values only—never animated renderer presences, matching both ADR 0046 and ADR 0050's rule
  that clicks during a move land on target placements, and never re-introducing ADR 0049's
  `Structure` animator. Each hit-testable `PlacedControl` resolves its coordinate space (`World` or
  `Camera`), composed target transform, effective visibility, clip ancestors, and scene depth from
  that index, and carries its owner target (such as `DesktopTarget`) so winning hits route focus
  and pointer events back to the target tree. Invisible nodes (or nodes under an invisible scene
  ancestor) are skipped immediately, preserving visibility-gated hit testing (see the
  [glossary](../../GLOSSARY.md)).
- `Transform::transform_ray` transforms the space's `screen_ray` by `resolved_transform.inverse()`
  without re-normalizing `ray.dir` (`origin_l = T^-1(origin_w)`,
  `dir_l = (1 / scale) * (rotate^-1 * dir_w)`). Because
  `T(origin_l + t * dir_l) == origin_w + t * dir_w`, the hit parameter `t` returned in local space
  is exact world (or camera) distance along the screen ray, directly comparable across nodes with
  different scales.
- `Ray::intersect_box(bounds: Bounds3) -> Option<RayHit>` performs a 3D slab test in local space.
  When a box is planar (`bounds.min.z == bounds.max.z`), it collapses to plane intersection at
  `z = bounds.min.z` clipped to `x` and `y`.
- `PlacedControl::hit_test(&self, local_ray: &Ray) -> Option<RayHit>` tests the control's coarse
  local box `(0, 0, 0)..self.size()` first and only on a hit calls
  `self.control.hit_test(local_ray, box_hit)`. Controls whose hit shape matches their box or
  rectangle inherit the default implementation (`Some(box_hit)`). Non-box 3D controls (such as
  dials, rounded surfaces, or meshes) override `hit_test` to narrow or reject the hit.
- Clipping is explicit rather than an implicit assumption that every layout parent clips its
  children. A clipping container (such as a future scroll view) attaches an explicit clip volume
  that hit testing checks along the node's scene ancestor chain.
- **Hit ordering and coplanar tie-breaking:** Camera-space hits take precedence over world-space
  hits. Within a space, hits are ordered by `(ray_hit.t, Reverse(hit_layer), Reverse(scene_depth))`
  so the nearest hit along the ray wins, and coplanar controls with equal `t` break ties
  deterministically by an explicit `hit_layer` (matching the renderer's `decal_order`) and then by
  deeper scene nesting.
- At current desktop scale (dozens to hundreds of placed nodes), hit testing scans visible placed
  nodes linearly. Because hit testing queries nodes solely by their resolved 3D boxes and scene
  transforms, a spatial index such as a Bounding Volume Hierarchy (BVH) can replace the linear scan
  later with no change to `Control`, `PlacedControl`, or any placement source.
- Camera framing via `PixelCamera::fit_distance_for_points` uses the 8 corners of `(0, 0, 0)..size`
  (4 corners when `size.z == 0.0`).

### External scene roots (`InstanceRoot` and `HostedView`)

- A spawned instance still requires its `view_location` at spawn time
  ([ADR 0040](0040-a-lifetime-stage-before-the-renderer-decides-when-scene-objects-end.md)), before
  layout runs, and the spawned instance owns that `Handle<Location>`.
- `InstanceRoot::new` returns `(InstanceRoot, view_location)` and creates `view_parent_location`
  (in `LocationSpace::World` at `Transform::IDENTITY` and alpha 0, owned by the desktop),
  `view_transform`, `view_location` (relative to `view_parent_location`), and `background_location`
  (using `view_transform`, relative to `view_parent_location`). It no longer creates
  `placement_location`, `placement_transform`, or `content_transform`.
- `HostedViewSpec` owns `InstanceRoot` by value. When `UnplacedControl::place` consumes
  `HostedViewSpec` into `HostedView::new(location, size, spec)`, it re-parents
  `view_parent_location` under `location`, sets `view_parent_location`'s alpha to 1 (its enclosing
  panel stage owns `content_location` for `view_alpha`), sets `view_transform` to
  `Transform::from_translation(size.center())` so the application's centered view coordinates sit
  inside `(0, 0, 0)..size`, and submits `InstanceBackground` at `Rect::from_size(size.xy())`.
- `HostedView` is therefore an ordinary leaf `Control` with no custom placement hooks, and scales
  naturally to multi-view panels in
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md).

### Startup transaction ordering

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration, the primary
  instance's `StartInstance`, and the primary instance's `initial_submission` currently run in one
  `transact` call. Under this decision, they run as three sequential `Setup` transactions inside
  the same startup `begin_frame()` before the first `finalize_desktop_frame()`.
- The boot launcher's `LauncherTile` is therefore already a live `PlacedControl` when
  `StartInstance` calls `fade_out`, and the primary instance's panel, `TitleBar`, and `HostedView`
  are already live when `initial_submission` calls `present_view` and `set_text`. Wrapping startup
  in `MovementGroup::snap_all_scope()` ensures startup movements across every group (including
  `LauncherTile`'s `fader` in `MovementGroup::DEFAULT`) settle immediately with zero animation time
  allocated. One initial frame is still submitted to the renderer, and no control method ever runs
  on an unplaced control.

### Re-parenting and fading out

- Moving a placed stage or control to another parent (grouping, ungrouping, `MoveSlot`) no longer
  needs a pre-layout scene reparent step. The top-down `ApplyPlacement` pass detects that the node's
  `LocationParent` changed and sends one `TransitionKind::Animate` carrying both the new parent and
  the new presence.
- In grouping, the top-down pass creates the new group stage's `StructuralLocation` (with
  `Entry::Follow`) and its matrix stage's `StructuralLocation` before placing the moved slots,
  which then re-parent under the new matrix and animate from their old shown presences.
- In ungrouping, the removed project's offset relative to the slot it fades out with is captured
  before the top-down pass updates that slot's local transform. Attaching the removed project via
  `reparent_at_once` runs right after the top-down pass moves the ungrouped slots out of the
  project's matrix, so no parent cycle can form in the lifetime stage.

### `StructuralLocation`, `TransitionKind`, and `RatioSize` shrink

- `StructuralLocation` holds only `Handle<Location>` and `Handle<Transform>`, created at a real
  `LocationParent` and `Presence`. `PlacementStage`, `Entry` on `StructuralLocation`, `set_entry`,
  and the unplaced branch of `reparent` are removed.
- `TransitionKind::AnimateFrom` is removed from `massive-scene` and `massive-renderer`, leaving
  `Animate`, `Follow`, and `SnapSubtree`.
- `RatioSizedRect` in `massive-motion` ([interpolatable.rs](../../motion/src/interpolatable.rs))
  becomes `RatioSize(pub Size)`. `RatioSizedRect` already interpolated `pivoted_at_origin()` and
  ratio-scaled `Size` independently, and `TitleBarPresenter` was its only user. Once the placed
  node's `StructuralLocation` animates `pivoted_at_origin()`, `TitleBar`'s movement animates only
  its local `RatioSize` in `MovementGroup::STRUCTURAL`.

## Structures and API

### 3D placement and ray hit primitives (`massive-geometry`)

```rust
/// A 3D box of `size` in local `(0, 0, 0)..size` coordinates and the transform that places it.
///
/// `transform` is pivoted at the box's center (`size.center()`). Planar 2D boxes have
/// `size.z == 0.0`, placing their center at `(width / 2, height / 2, 0)`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransformedBox {
    pub transform: Transform,
    pub size: Size3,
}

impl TransformedBox {
    pub fn new(transform: Transform, size: impl Into<Size3>) -> Self {
        Self {
            transform,
            size: size.into(),
        }
    }

    pub fn bounds(self) -> Bounds3 {
        Bounds3::new(Vector3::ZERO, self.size)
    }

    /// The transform pivoted at the box's local origin `(0, 0, 0)` instead of its center.
    pub fn pivoted_at_origin(self) -> Transform {
        self.transform.pivoted_at_origin(self.size.center())
    }
}

/// The intersection of a [`Ray`] with a control's local box or refined 3D surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance parameter along the ray (`ray.origin + ray.dir * t == local_pos`).
    /// When the ray was transformed from world or camera space without re-normalizing `dir`,
    /// `t` is directly comparable across nodes of different scales.
    pub t: f64,
    /// Hit position in the control's local `(0, 0, 0)..size` coordinates.
    pub local_pos: Vector3,
}
```

### Animation control (`MovementGroup` in `massive-motion` and `massive-animation`)

```rust
/// Result of requesting animation time from an [`AnimationAllocator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationAllocation {
    /// Animations are active; start interpolating at `Instant`.
    Animate(Instant),
    /// The target group is currently snapped; jump straight to the target without allocating time.
    Snap,
}

/// Identifies a controllable group of movement animations (such as structural vs style/custom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MovementGroup(u64);

impl MovementGroup {
    /// Default group for control-local style, fade, or custom animations.
    pub const DEFAULT: Self = Self(0);
    /// Group for layout-driven animations (such as `TitleBar`'s `RatioSize`) snapped with
    /// non-animating placements.
    pub const STRUCTURAL: Self = Self(1);

    /// Snaps active animations in this group and suppresses new allocations in it until dropped.
    pub fn snap_scope(self) -> SnapScope { /* queues BeginSnap(self) / EndSnap(self) */ }

    /// Snaps active animations across all groups and suppresses new allocations until dropped.
    /// Used by `Setup` startup transactions so initial fades settle without allocating time.
    pub fn snap_all_scope() -> SnapScope { /* queues BeginSnapAll / EndSnapAll */ }
}
```

Inside a `Movement` modify or apply closure, `context.in_group(group)` and
`progress.in_group(group)` route individual `Animated<T>` fields to their group (defaulting to
`MovementGroup::DEFAULT`), so a single `Movement` can own both structural and custom/style
animations while snapping only the requested group.

### `Control` and `PlanarControl`

A control is strictly a leaf. Its `Action` type keeps controls independent of `DesktopCommand`, and
factoring animation control into `MovementGroup` removes `animate: bool` and `snap()` from the
trait while letting any control define its own custom `Movement`s.

```rust
/// A self-contained leaf UI control that bundles state, intrinsic 3D sizing, visuals, optional
/// custom `Movement`s, ray hit refinement, and local input handling.
///
/// Spatial arrangement of children belongs in `Layouter` / `LayoutStage`, and animation control
/// (snapping, suppressing animations) belongs in `MovementGroup` and `StructuralLocation`. Before
/// first placement a layout-placed control exists only as [`Self::Spec`]. Once placed,
/// [`Self::new`] constructs the live control with its real `location` and 3D `size`, and later
/// mutations update its handles and movements directly.
pub trait Control: fmt::Debug + Sized {
    /// Plain creation data measured before first placement and consumed by [`Self::new`].
    type Spec: fmt::Debug;
    /// Typed actions emitted in response to input. `()` for display-only controls.
    type Action;

    /// Intrinsic 3D measurement of an unplaced control from its spec.
    fn measure_spec(spec: &Self::Spec) -> MeasuredLayout<3>;

    /// Constructs the live control at its first placement, with a real `location` and 3D `size`.
    ///
    /// The control draws in local `(0, 0, 0)..size` coordinates, where `z = 0` is the base plane
    /// and `+z` extends toward the camera. Planar controls receive `size.z == 0.0`.
    fn new(location: Id<Location>, size: Size3, spec: Self::Spec) -> Self;

    /// Intrinsic 3D measurement of the live control from its current state.
    fn measure(&self) -> MeasuredLayout<3>;

    /// Updates local visuals and movements when placement changes this control's 3D `size`.
    ///
    /// Position, rotation, uniform scale, and visibility alpha are handled by the owning
    /// [`PlacedControl`]'s [`StructuralLocation`]. Whether size movements animate or snap is governed
    /// externally by [`MovementGroup::STRUCTURAL`].
    fn resize(&mut self, _size: Size3) {}

    /// Refines a 3D ray hit inside this control's local `(0, 0, 0)..size` box.
    ///
    /// Called only after the owning [`PlacedControl`]'s coarse box (or `z = 0` plane for planar
    /// controls) intersects `local_ray`. Rectangular and box-shaped controls inherit this default.
    fn hit_test(&self, _local_ray: &Ray, box_hit: RayHit) -> Option<RayHit> {
        Some(box_hit)
    }

    /// Handles a pointer or focus event delivered to this live control.
    fn handle_event(&mut self, _event: ViewEvent) -> CollectingVec<Self::Action> {
        CollectingVec::Empty
    }
}
```

Planar 2D controls (such as `TitleBar`, `LauncherTile`, `Badge`, or future `Label`, `Button`, and
`TextInput`) can implement a thin `PlanarControl` trait whose methods take `Size` and return
`MeasuredLayout<2>`, with one blanket `Planar<C>` wrapper implementing `Control` by mapping
`(w, h) <-> (w, h, 0)` and `[ex, ey] <-> [ex, ey, false]`.

### `PlacedLocation`, `UnplacedControl` / `PlacedControl`, and `UnplacedStage` / `PlacedStage`

Splitting the unplaced phase into `UnplacedControl<C>` and `UnplacedStage<L>` lets `place(self, ...)`
consume creation state by value and makes every live placed node unconditionally placed. Both share
`PlacedLocation`, realizing [ADR 0046](0046-projects-and-launchers-are-layout-stages.md)'s placed
node cleanly for interior layout stages and leaf controls alike. Concrete owners hold
`PlacedControl<C>` or `PlacedStage<L>` inline without boxing. Heterogeneous collections hold either
a closed enum of nodes or an object-safe `AnyPlacedControl<Action>` trait object implemented once
for every `PlacedControl<C>`.

```rust
/// How a placed node (stage or control) enters on its first animated placement.
///
/// Ignored when the first placement does not animate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates into its first placement from `origin` (pivoted at origin, relative to its parent),
    /// starting at the first placement's visibility alpha.
    From(Transform),
    /// Follows the structural animation of `leader`, a location below this node.
    Follow(Id<Location>),
}

impl Entry {
    /// Creates the [`PlacedLocation`] for a stage or control at its first placement.
    pub fn place_location(
        self,
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        animate: bool,
    ) -> PlacedLocation {
        let parent = parent.into();
        let presence = Presence::new(placement.pivoted_at_origin(), visible);
        let location = match (self, animate) {
            (Self::From(origin), true) => {
                let mut loc = StructuralLocation::new(parent, Presence::new(origin, visible));
                loc.set(parent, presence, true);
                loc
            }
            (Self::Follow(leader), true) => {
                let mut loc = StructuralLocation::new(parent, presence);
                loc.follow(leader);
                loc
            }
            _ => StructuralLocation::new(parent, presence),
        };
        PlacedLocation {
            location,
            size: placement.size,
            visible,
        }
    }
}

/// Shared placed-node state owned by both [`PlacedStage<L>`] and [`PlacedControl<C>`].
#[derive(Debug)]
pub struct PlacedLocation {
    location: StructuralLocation,
    size: Size3,
    visible: bool,
}

impl PlacedLocation {
    pub fn location(&self) -> &StructuralLocation {
        &self.location
    }

    pub fn size(&self) -> Size3 {
        self.size
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Updates parent, visibility, and presence, returning whether `size` changed.
    ///
    /// Moving across `LocationSpace::World` and `LocationSpace::Camera` requires `animate == false`
    /// (ADR 0050).
    pub fn place(
        &mut self,
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        animate: bool,
    ) -> bool {
        self.visible = visible;
        let presence = Presence::new(placement.pivoted_at_origin(), visible);
        self.location.set(parent.into(), presence, animate);
        let size_changed = self.size != placement.size;
        self.size = placement.size;
        size_changed
    }
}

/// Settled target state of one [`StructuralLocation`], indexed by `Id<Location>` on the desktop
/// side for non-hierarchical ray hit testing and coordinate mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocationTarget {
    pub parent: LocationParent,
    pub local_transform: Transform,
    pub visible: bool,
    pub clip: Option<Bounds3>,
}

/// A layout stage waiting for its first placement. Holds no scene handles.
#[derive(Debug)]
pub struct UnplacedStage<L> {
    stage: LayoutStage<L>,
    entry: Entry,
}

impl<L> UnplacedStage<L> {
    pub fn new(stage: LayoutStage<L>) -> Self {
        Self::with_entry(stage, Entry::AtOnce)
    }

    pub fn with_entry(stage: LayoutStage<L>, entry: Entry) -> Self {
        Self { stage, entry }
    }

    pub fn place(
        self,
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        animate: bool,
    ) -> PlacedStage<L> {
        PlacedStage {
            placed: self.entry.place_location(parent, placement, visible, animate),
            stage: self.stage,
        }
    }
}

/// A live interior layout stage, always placed at a real 3D location and box size.
#[derive(Debug)]
pub struct PlacedStage<L> {
    placed: PlacedLocation,
    stage: LayoutStage<L>,
}

/// A leaf control waiting for its first placement.
///
/// Holds no scene handles. Consumed by value in [`Self::place`] to construct a live
/// [`PlacedControl<C>`].
#[derive(Debug)]
pub struct UnplacedControl<C: Control> {
    spec: C::Spec,
    entry: Entry,
}

impl<C: Control> UnplacedControl<C> {
    pub fn new(spec: C::Spec) -> Self {
        Self::with_entry(spec, Entry::AtOnce)
    }

    pub fn with_entry(spec: C::Spec, entry: Entry) -> Self {
        Self { spec, entry }
    }

    pub fn measure(&self) -> MeasuredLayout<3> {
        C::measure_spec(&self.spec)
    }

    /// Creates the [`PlacedLocation`] and constructs the live control at `placement` and
    /// `visible`.
    pub fn place(
        self,
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        animate: bool,
    ) -> PlacedControl<C> {
        let placed = self.entry.place_location(parent, placement, visible, animate);
        let control = C::new(placed.location().id(), placed.size(), self.spec);
        PlacedControl {
            placed,
            hit_layer: 0,
            control,
        }
    }
}

/// A live leaf control, always placed at a real 3D location and box size.
#[derive(Debug)]
pub struct PlacedControl<C: Control> {
    placed: PlacedLocation,
    hit_layer: usize,
    control: C,
}

impl<C: Control> PlacedControl<C> {
    /// Constructs a live placed control directly when its initial placement is already known.
    pub fn new(
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        spec: C::Spec,
    ) -> Self {
        UnplacedControl::new(spec).place(parent, placement, visible, false)
    }

    pub fn with_hit_layer(mut self, hit_layer: usize) -> Self {
        self.hit_layer = hit_layer;
        self
    }

    pub fn location(&self) -> &StructuralLocation {
        self.placed.location()
    }

    pub fn size(&self) -> Size3 {
        self.placed.size()
    }

    pub fn is_visible(&self) -> bool {
        self.placed.is_visible()
    }

    pub fn hit_layer(&self) -> usize {
        self.hit_layer
    }

    pub fn control(&self) -> &C {
        &self.control
    }

    pub fn control_mut(&mut self) -> &mut C {
        &mut self.control
    }

    pub fn measure(&self) -> MeasuredLayout<3> {
        self.control.measure()
    }

    /// Tests a ray in this node's local `(0, 0, 0)..size` space against the coarse 3D box (or
    /// `z = 0` plane when `size.z == 0.0`) and delegates to [`Control::hit_test`] on a hit.
    pub fn hit_test(&self, local_ray: &Ray) -> Option<RayHit> {
        let box_hit = local_ray.intersect_box(Bounds3::new(Vector3::ZERO, self.size()))?;
        self.control.hit_test(local_ray, box_hit)
    }

    pub fn handle_event(&mut self, event: ViewEvent) -> CollectingVec<C::Action> {
        self.control.handle_event(event)
    }

    /// Updates parent, visibility, and presence on [`PlacedLocation`] and calls
    /// [`Control::resize`] only when `size` changed.
    ///
    /// On a non-animating transaction, the host wraps placement in
    /// `MovementGroup::STRUCTURAL.snap_scope()` and calls `root.snap_subtree()`, so
    /// `PlacedControl` never calls a `snap()` method on `Control`.
    pub fn place(
        &mut self,
        parent: impl Into<LocationParent>,
        placement: TransformedBox,
        visible: bool,
        animate: bool,
    ) {
        if self.placed.place(parent, placement, visible, animate) {
            self.control.resize(placement.size);
        }
    }

    /// Consumes the placed control for an exit animation (such as a fading project header).
    pub fn into_parts(self) -> (StructuralLocation, C) {
        (self.placed.location, self.control)
    }
}
```

### `StructuralLocation` and `TransitionKind`

`StructuralLocation` accepts any `LocationParent` (`LocationSpace::World`, `LocationSpace::Camera`,
or `Id<Location>`), exposes `parent()` so hit testing and coordinate mapping can resolve world or
camera transforms without walking a layout tree, can no longer be created without a real
`Presence`, and unifies placement updates and re-parenting in `set`.

```rust
#[derive(Debug)]
pub struct StructuralLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

impl StructuralLocation {
    pub fn new(parent: impl Into<LocationParent>, presence: Presence) -> Self;
    pub fn id(&self) -> Id<Location>;
    pub fn parent(&self) -> LocationParent;
    pub fn local_transform(&self) -> Transform;
    pub fn presence(&self) -> Presence;
    /// Updates parent and presence together. Sends one `TransitionKind::Animate` when `animate` is
    /// true and either changed, otherwise writes the handles directly.
    pub fn set(&mut self, parent: LocationParent, presence: Presence, animate: bool);
    pub fn follow(&mut self, leader: Id<Location>);
    pub fn reparent_at_once(&mut self, new_parent: LocationParent, local: Transform);
    pub fn snap_subtree(&mut self);
}
```

In `massive-scene`, `TransitionKind` drops `AnimateFrom`:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionKind {
    Animate(TransitionTiming),
    Follow { leader: Id<Location> },
    SnapSubtree,
}
```

### Concrete desktop controls and stages

Each existing presenter separates into layout stages and leaf controls (keeping custom `Movement`s
where needed, with animation control governed externally by `MovementGroup`):

- **`TitleBar` (leaf control, replaces `TitleBarPresenter`).** `TitleBarSpec` holds
  `style: TitleBarStyle`, `text: String`, `measured_size: SizePx` (shaped once in
  `TitleBarSpec::new` so `measure_spec` and `TitleBar::new` share it), and `fade_in: bool`.
  `TitleBar` holds `style`, `content`, `available_width: u32` (not `Option`),
  `placement_height: f64`, `measured_size`, `movement: Movement<TitleBarMovement>` (with
  `size: Animated<RatioSize>` in `MovementGroup::STRUCTURAL`, and
  `background_color: Animated<Color>` plus `alpha: Animated<f32>` in `MovementGroup::DEFAULT`),
  `text_transform: Handle<Transform>`, and `text: Handle<Visual>`. `TitleBar::new` creates
  `background` directly at `Rect::from_size(size.xy())` under `location` (owning no
  `scene_transform`), fits `text` directly, and queues the `0 -> 1` alpha fade if `spec.fade_in`.
  `resize`, `set_text`, `set_background_color`, and `fade_out` update `text` and `movement` directly
  with no `animate` flag and no `snap()` method.
- **`LauncherTile` (leaf control) + `Visor` (layout stage) replace `LauncherPresenter`.**
  `LauncherTileSpec` holds `id`, `name`, `params`, `mcp_activation`, and `slot_extent`.
  `LauncherTile` holds those fields plus `movement: Movement<LauncherMovement>` (`fader` and
  `background_color`), `_name: Handle<Visual>`, `presents_instance`, and
  `event_manager: EventManager<ViewEvent>`, with `type Action = LauncherAction`.
  `LauncherTile::new` creates `fade_location`, builds `background` directly at
  `Rect::from_size(size.xy())` (dropping `Size::default()`), and mounts `LauncherMovement` with that
  real rectangle. A `Layered` stage places `LauncherTile` behind the `Visor` layout stage
  (`visor_layout`), which applies the hidden depth baseline (`transform.with_z(0.0)`) to invisible
  visor children directly.
- **`HostedView` (leaf control) + `Panel` (`VStack` stage) replace `InstancePresenter`.**
  `InstanceRoot` holds `view_parent_location`, `background_location`, and `view_transform` (while
  returning `view_location` to the spawned instance). `HostedViewSpec` holds `view_id`, `root`,
  `view_size`, and `ViewPresenter` state. `HostedView::new` re-parents `view_parent_location` under
  `location`, sets `view_transform` to `Transform::from_translation(size.center())`, and creates
  `InstanceBackground` at `Rect::from_size(size.xy())`. Each **Panel** on the `Visor` stage stacks
  its `TitleBar` above its `HostedView`(s) under a panel `content_location` (`view_alpha`
  movement), matching [ADR 0046](0046-projects-and-launchers-are-layout-stages.md)'s decision that
  visor children are panels (with the `Visor` layouter applying instance scale) rather than a
  per-instance stage.
- **`Project` (`VStack` + `Matrix` stages) replaces `ProjectPresenter` and
  `ProjectMatrixPresenter`.** Neither is a control: the project stage stacks its `TitleBar` header
  control above its `Matrix` layout stage.
- **`Badge` / `Toast` (leaf control, replaces `ZoomLevelIndicatorPresenter`).** Placed directly in
  `LocationSpace::Camera` via `PlacedControl::new`, keeping its fade-in/hold/fade-out `Movement`
  while dropping its custom camera-space transform plumbing and `presentation: Option<SizePx>`.

## Implementation plan (joint rollout with ADR 0046)

Implementing all of [ADR 0046](0046-projects-and-launchers-are-layout-stages.md) before this ADR
would build `LayoutStage` and placed nodes in 2D (`RANK = 2`, `TransformedRect`), with
`PlacementStage::Unplaced`, and with layout-tree hit testing—only to rewrite all three immediately.
Implementing all of this ADR first would have to invent a throwaway stage tree before ADR 0046. The
work therefore proceeds in four ordered, independently verifiable phases:

### Phase 1: Standalone foundations (no stage-tree dependency)

Each step lands on the existing desktop codebase and delivers immediate value while keeping all
existing system tests green.

1. **`MovementGroup` and `AnimationAllocation::Snap` (`massive-motion`, `massive-animation`,
   `massive-desktop`).**
   - Change `AnimationAllocator::allocate_animation_time` ([animated.rs](../../motion/src/animated.rs))
     to return `AnimationAllocation` (`Animate(Instant)` or `Snap`) so `Animated::animate_with`
     snaps without extending `AnimationCoordinator::ending_time`.
   - Add `MovementGroup` (`DEFAULT`, `STRUCTURAL`, plus host-created groups), `context.in_group` /
     `progress.in_group`, per-group `Activity` tracking in
     [movement_runtime.rs](../../animation/src/movement_runtime.rs) (dropping `Settling` movements
     immediately when their last active group snaps), `snap_scope()`, and `snap_all_scope()`.
   - Replace `RatioSizedRect` with `RatioSize` in [interpolatable.rs](../../motion/src/interpolatable.rs)
     (or keep `RatioSizedRect` until Phase 2 switches `TitleBarPresenter` over).
   - Route `TitleBarPresenter`'s placement animation to `MovementGroup::STRUCTURAL`, wrap
     non-animating transactions in `MovementGroup::STRUCTURAL.snap_scope()` and `Setup` in
     `MovementGroup::snap_all_scope()`, and delete `self.movement.snap()`.
   - *Verification:* unit tests in `massive-motion` and `massive-animation` (snapping one group
     leaves sibling fields on the same movement running, `Snap` allocates zero coordinator time,
     settling movements drop when snapped) plus a desktop test confirming window resize triggers no
     500 ms `RenderPacing::Smooth` cycle.
2. **3D box and ray geometry (`massive-geometry`, `massive-renderer`).**
   - Add `Size3::planar` / `.xy()` / `.center()` / `.is_planar()`, `TransformedBox`,
     `Transform::pivoted_at_origin(Vector3)`, `Transform::transform_ray`, `RayHit`, and
     `Ray::intersect_box` (3D slab test collapsing to `z = 0` quad intersection for planar boxes).
   - Expose `RenderGeometry::screen_ray(pos_px, space)` in
     [render_geometry.rs](../../renderer/src/render_geometry.rs) and build `unproject_to_model_z0`
     on top of it.
   - *Verification:* unit tests covering 3D and planar `Ray::intersect_box`, scale-invariant
     `RayHit::t` comparisons via `Transform::transform_ray`, and `screen_ray` parity with
     `unproject_to_model_z0`.
3. **Transaction ordering preparation (`massive-desktop`).**
   - Split startup in [desktop.rs](../../desktop/src/desktop.rs) into three sequential `Setup`
     transactions inside the single startup `begin_frame()` (boot configuration, primary
     `StartInstance`, `initial_submission`), still submitting one initial frame.
   - Depth-order `ApplyPlacement` top-down (parent before child) in
     [effects.rs](../../desktop/src/desktop_system/effects.rs) and
     [effect_handling.rs](../../desktop/src/desktop_system/effect_handling.rs).
   - Update `reparenting::apply` ([reparenting.rs](../../desktop/src/desktop_system/reparenting.rs))
     to update only `hierarchy` and mark `ApplyPlacement`, and capture `Ungroup`'s relative offset
     before `ApplyPlacement` so `reparent_at_once` runs right after it.
   - *Verification:* `just qa` and all desktop system tests pass with zero visible change.

### Phase 2: Unified 3D stage tree, leaf controls, and non-hierarchical ray hit testing (ADR 0046 Steps 1–2 + ADR 0052)

Build the stage tree once—already in 3D, already creating scene objects at first placement, and
already using `Panel` rather than a throwaway `Instance` stage.

1. **Stage tree and placement core (`massive-desktop`, or shared UI crate).**
   - Introduce `SyncChildren` and `LayoutStage<L>` ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md))
     at `RANK = 3` (`MeasuredLayout<3>`, `Placement<Transform, 3>`, `TransformedBox`) with a
     temporary `LayoutContext` shim.
   - Introduce `PlacedLocation`, `Entry`, `UnplacedStage<L>` / `PlacedStage<L>`, `Control`,
     `PlanarControl`, `UnplacedControl<C>` / `PlacedControl<C>`, and the desktop's
     `Id<Location> -> LocationTarget` index.
2. **Convert presenters into stages and leaf controls (`massive-desktop`, `massive-motion`,
   `massive-scene`, `massive-renderer`).**
   - Convert projects to `VStack` + `Matrix` stages + `TitleBar` leaf control.
   - Convert launchers to `Layered` stage over clickable `LauncherTile` leaf control and `Visor`
     stage (moving hidden depth baseline `transform.with_z(0.0)` into the visor layouter).
   - Convert instances to single-view `Panel` stages (`VStack` over `TitleBar` + `HostedView` leaf
     controls, shrinking `InstanceRoot` to `view_parent_location`, `background_location`, and
     `view_transform`).
   - Convert `ZoomLevelIndicatorPresenter` to a camera-space `Badge` via `PlacedControl::new`.
   - Shrink `StructuralLocation` (remove `PlacementStage`, `Entry`, `set_entry`, unplaced
     `reparent` branch), remove `TransitionKind::AnimateFrom` from `massive-scene` and
     `massive-renderer` (updating `animate_from_starts_at_the_alpha_of_the_new_presence`), and
     switch `TitleBar` to `RatioSize`.
   - Enforce `debug_assert!(pending.is_empty())` at the end of `transact()`.
3. **Switch hit testing and coordinate mapping to 3D ray casting (`massive-desktop`).**
   - Replace layout-tree hit testing in [hit_tester.rs](../../desktop/src/hit_tester.rs) and
     [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs) with one `screen_ray` per
     space, `LocationTarget` transform/visibility/clip resolution, `PlacedControl::hit_test`, and
     `(space, t, Reverse(hit_layer), Reverse(scene_depth))` ordering.
   - Remove `DesktopTarget::children_may_overflow()` and
     `HitTester::hit_test_overflow_overlays_with_depth()`.
   - *Verification:* full `just qa` and all desktop system tests (including
     `an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands`), plus new unit tests
     for 3D AABB ray hit testing, coplanar `hit_layer` tie-breaking, explicit clip volumes, and
     interactive camera-space controls.

### Phase 3: Multi-view panels and removing `LayoutContext` (ADR 0046 Steps 3–4)

- Add view layout metadata (`panel_index`, `stack_index`, ports, connectors) in
  `massive-applications`.
- Support multiple `HostedView` leaf controls per `Panel` and multiple `Panel`s per instance on the
  3D `Visor` stage, applying instance scale in the visor layouter.
- Remove the `LayoutContext` shim once every stage input travels through its two sides.

### Phase 4: Connectors and nested instances (ADR 0046 Steps 5–6)

- **Prerequisite before Step 5 (Connectors):** [ADR 0050](0050-structural-animations-run-in-the-renderer.md)
  moved structural animations into the renderer, so placed nodes no longer report live per-frame
  animated positions to the desktop core as ADR 0046 originally assumed. Record a short amendment
  settling how moving connectors obtain live panel and view positions—either evaluating route
  geometry in the renderer bound to live `Location`s, mirroring a `SceneState` on the desktop side
  for connector subtrees, or fading connectors during structural moves—before implementing the
  connector stage.
- Implement nested instances (ADR 0046 Step 6) last, updating both security documents
  (`massive/docs/security.md` and `docs/security.md`) in the same change.

## Changes to the current system

Summary of the six crates touched across Phases 1 and 2:

| Crate / module | Current behavior | Change |
|---|---|---|
| `massive-geometry` ([size3.rs](../../geometry/src/size3.rs), [transformed_rect.rs](../../geometry/src/transformed_rect.rs), [transform.rs](../../geometry/src/transform.rs), [ray.rs](../../geometry/src/ray.rs)) | `TransformedRect` is 2D, `Transform::pivoted_at_origin` takes `Point` and hardcodes `z = 0`, and `Ray` supports only `intersect_plane`. | Add `Size3::planar` / `.xy()` / `.center()`, `TransformedBox`, `Transform::pivoted_at_origin(Vector3)`, `Transform::transform_ray`, `RayHit`, and `Ray::intersect_box` (handling both 3D AABBs and planar `z = 0` boxes). |
| `massive-motion` ([animated.rs](../../motion/src/animated.rs), [interpolatable.rs](../../motion/src/interpolatable.rs)) | `AnimationAllocator::allocate_animation_time` always returns `Instant`. Exports `RatioSizedRect(TransformedRect)` solely for `TitleBarPresenter`. | Return `AnimationAllocation` (`Animate(Instant)` or `Snap`) so `Animated::animate_with` snaps without allocating time when suppressed. Replace `RatioSizedRect` with `RatioSize(pub Size)`. |
| `massive-animation` ([movement_runtime.rs](../../animation/src/movement_runtime.rs)) | Movements have no group concept and `Movement::snap()` snaps an entire movement after `Modify` already allocated time. | Add `MovementGroup` (`DEFAULT`, `STRUCTURAL`, plus custom groups), `context.in_group` / `progress.in_group`, per-group `Activity` tracking on `MountedMovement`, `snap_scope()`, and `snap_all_scope()`. |
| `massive-scene` ([location_transition.rs](../../scene/src/location_transition.rs)) | Four `TransitionKind` variants, including `AnimateFrom`. | Remove `TransitionKind::AnimateFrom`. |
| `massive-renderer` ([structural_animations.rs](../../renderer/src/scene/structural_animations.rs), [render_geometry.rs](../../renderer/src/render_geometry.rs)) | Handles `TransitionKind::AnimateFrom` in `apply_transition`. `unproject_to_model_z0` builds a ray internally and discards it. | Remove the `AnimateFrom` arm (update `animate_from_starts_at_the_alpha_of_the_new_presence` to create at `(from_local, alpha)` and send `Animate`). Expose `RenderGeometry::screen_ray(pos_px, space)`. |
| `massive-desktop` ([structural_location.rs](../../desktop/src/structural_location.rs)) | Holds `stage: PlacementStage`, `Entry`, `set_entry`, `insert_child`, `insert_child_from`, and unplaced branch in `reparent`. | Shrink to `(Handle<Location>, Handle<Transform>)` taking `LocationParent` with `new`, `parent`, `set`, `follow`, `reparent_at_once`, and `snap_subtree`. |
| `massive-desktop` (new control module, or shared UI crate) | Presenters mix `TargetLayout` with visuals, take `animate: bool`, call `self.movement.snap()`, and own `StructuralLocation` directly. | Introduce `PlacedLocation`, `Entry`, `UnplacedStage<L>` / `PlacedStage<L>`, leaf `Control`, `PlanarControl`, `UnplacedControl<C>` / `PlacedControl<C>`, and `LocationTarget` (3D `RANK = 3`, placement-source-agnostic, no `animate` or `snap()`). Keep child arrangement in `LayoutStage` / `Layouter` ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). |
| `massive-desktop` ([hit_tester.rs](../../desktop/src/hit_tester.rs), [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs), [target.rs](../../desktop/src/desktop_system/target.rs)) | Walks `OrderedHierarchy`, unprojects per target onto `z = 0`, tests 2D `Rect` containment, and relies on `children_may_overflow()` and `hit_test_overflow_overlays_with_depth()`. | Remove `children_may_overflow()` and `hit_test_overflow_overlays_with_depth()`. Resolve settled transforms, visibility, and clip volumes from the `Id<Location> -> LocationTarget` index, cast one `screen_ray` per space across visible `PlacedControl`s, call `PlacedControl::hit_test`, and pick the best hit by `(space, t, Reverse(hit_layer), Reverse(scene_depth))`. |
| `massive-desktop` ([desktop.rs](../../desktop/src/desktop.rs)) | Boot config, primary `StartInstance`, and `initial_submission` run in one `Setup` transaction. | Run those three as sequential `Setup` transactions inside the same startup `begin_frame()` under `MovementGroup::snap_all_scope()`, so every target is already a live placed node before the next step acts on it and startup movements snap with zero time allocated. |
| `massive-desktop` ([effects.rs](../../desktop/src/desktop_system/effects.rs), [layout_effects.rs](../../desktop/src/desktop_system/layout_effects.rs), [effect_handling.rs](../../desktop/src/desktop_system/effect_handling.rs), [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs)) | `ApplyPlacement` runs in mark order, layout uses `RANK = 2`, and `reparenting::apply` re-parents scene handles before layout. | Move layout stages to `RANK = 3`, update only `hierarchy` in `reparenting::apply`, and run `ApplyPlacement` top-down after `Place` and `SnapPresentation`, consuming pending `UnplacedControl`s and `UnplacedStage`s (`debug_assert!(pending.is_empty())` at transaction end). On `!animate`, wrap placement in `MovementGroup::STRUCTURAL.snap_scope()` and call `root.snap_subtree()`. |
| `massive-desktop` ([grouping.rs](../../desktop/src/desktop_system/grouping.rs), [command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs), [title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs), [launcher_presenter.rs](../../desktop/src/projects/launcher_presenter.rs), [instance_presenter.rs](../../desktop/src/instance_presenter.rs), [project_presenter.rs](../../desktop/src/projects/project_presenter.rs), [zoom_level_indicator.rs](../../desktop/src/desktop_system/zoom_level_indicator.rs)) | Presenters submit placeholder handles at construction (`identity_location`, empty `Visual`, `Size::default`, `placement: Option<Animated<RatioSizedRect>>`), mix layout with visuals, and call `self.movement.snap()`. | Convert to leaf controls (`TitleBar`, `LauncherTile`, `HostedView`, `Badge`) plus layout stages (`VStack`, `Matrix`, `Layered`, `Visor`, `Panel`). Route `TitleBar`'s `RatioSize` to `MovementGroup::STRUCTURAL` and delete `placement: Option<Animated<_>>`, `available_width: Option<u32>`, `Size::default()`, `InstanceRoot`'s `placement_location` and `content_transform`, `TitleBarPresenter`'s `scene_transform`, and per-control `snap()` calls. |
| `massive-desktop` ([desktop_presenter.rs](../../desktop/src/desktop_presenter.rs)) | Creates root location via `StructuralLocation::new_root()`. | Construct root via `StructuralLocation::new(LocationSpace::World, Presence::from(Transform::IDENTITY))`. Keep `HoverMovement` separate (its snap when `alpha == 0.0` applies on every reappearance, not only first placement). |

## Consequences

- Every control (`TitleBar`, `LauncherTile`, `HostedView`, `Badge`, and future custom controls) is
  a single live leaf struct owning its handles and optional custom `Movement`s directly, with real
  initial geometry at construction. Per-control first-placement workarounds
  (`placement: Option<Animated<_>>`, zero-sized initial rectangles, and
  `available_width: Option<u32>`) go away.
- Layout, controls, and animation control stay cleanly separated. Layouters remain pure 3D geometry
  without visuals or input, controls keep full freedom to define custom `Movement`s while shedding
  `animate: bool` and `Control::snap()`, and `MovementGroup` / `StructuralLocation` govern snapping
  and suppression externally.
- Snapping a `MovementGroup` via `snap_scope()` snaps only that group's animations (so window
  resize no longer snaps `TitleBar`'s `fade_in` or MCP `background_color` fade) and suppresses time
  allocation on `AnimationCoordinator`, avoiding 500 ms of spurious `RenderPacing::Smooth` frames on
  window resize. `Setup` uses `snap_all_scope()` so boot fades settle immediately too. The same
  `MovementGroup` abstraction leaves room for pausing, time-scaling, or reduced-motion policies
  later with no changes to `Control`.
- `TitleBar`'s client-side `RatioSize` movement stays frame-locked with renderer structural
  animations because both evaluate at `RenderSubmission::animation_time`
  ([ADR 0050](0050-structural-animations-run-in-the-renderer.md)). If ADR 0050's independent
  renderer clock follow-up is ever adopted, `RatioSize` will need to move to the renderer as well
  to stay in step.
- There is no dirty-flag machinery, no mirrored scene struct, and no `sync_scene` reconciliation
  pass. Setters and event handlers mutate scene handles and movements directly.
- Planar 2D controls and volumetric 3D controls share one 3D model (`RANK = 3`) and one
  non-hierarchical 3D ray hit testing pipeline from the start, with no lifting adapters and no
  later breaking rewrite when 3D controls or 3D layouters arrive.
- Layout-placed controls, camera-space HUD controls, floating popovers, cross-branch attachments,
  and free-positioned 3D controls all use the same `PlacedControl` lifecycle and ray hit testing,
  removing `children_may_overflow()` and `hit_test_overflow_overlays_with_depth()`. The desktop
  keeps a small settled `Id<Location> -> LocationTarget` index for target-space hit testing, never
  duplicating animated renderer state.
- Moving a placed node between `LocationSpace::World` and `LocationSpace::Camera` cannot animate
  across spaces (`assert_same_root_space` in ADR 0050) and must use `reparent_at_once` or
  `animate = false`.
- Coplanar hit ordering (`hit_layer`) and clipping (optional clip volumes on scene ancestors) are
  explicit instead of accidental side effects of layout-tree traversal order. Keyboard focus and
  top-down key delivery remain explicitly on the target tree
  ([ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md),
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md)).
- Linear scanning over visible placed nodes stays simple at desktop scale while allowing a spatial
  Bounding Volume Hierarchy (BVH) to drop in later if node counts grow into the thousands.
- Hidden first placements (into a collapsed visor via MCP `FocusIntent::Keep` or during
  `TransactionEffectsMode::UserGestureActive`) work by construction. A hidden instance's location
  is created at visibility alpha 0 (staying invisible) and later animates out of the collapsed
  visor when it becomes visible.
- Non-animating first placements emit no transitions and allocate no animation time, avoiding
  spurious `RenderPacing::Smooth` refresh cycles.
- The renderer keeps its one-way dependency from locations to visuals
  ([scene.rs](../../renderer/src/scene.rs)), with no visual feedback into `StructuralAnimations`
  and no dependence on scene change batch boundaries.
- Each control defines a small `Spec` type and static `measure_spec` helper alongside its live
  struct. Callers do not mutate a newly added layout-placed control until placement runs.
- Existing `massive-desktop` layout code migrates from `RANK = 2` (`TransformedRect`) to `RANK = 3`
  (`TransformedBox`) as part of adopting the stage tree. Until that tree lands,
  `StructuralLocation` keeps `PlacementStage` isolated on the desktop side as
  [ADR 0050](0050-structural-animations-run-in-the-renderer.md) describes.

## Considered options

- **Forbid `Movement`s inside controls and drive all property animations from a central host
  `Animator`.** Rejected. Keeping controls strictly animation-free prevented reusable custom
  controls from encapsulating bespoke animations (such as 3D springs, ripples, progress spinners,
  or blinking cursors) and forced decomposing self-contained controls like `TitleBar` into separate
  `ColorRect` and `Label` nodes solely to isolate size interpolation. Factoring out only animation
  *control* (`MovementGroup` + `snap_scope()`) removes `animate: bool` and `Control::snap()` while
  keeping custom `Movement`s first-class.
- **Keep `animate: bool` and `Control::snap()` on `Control` without `MovementGroup`.** Rejected.
  Threading `animate: bool` and `snap()` through `Control` leaked transaction-level snap policy into
  every control, caused `Movement::snap()` on window resize to snap unrelated `fade_in` and MCP
  color fades on the same movement, and still allocated 500 ms of spurious `RenderPacing::Smooth`
  time on `AnimationCoordinator` before `snap()` ran.
- **Run local fades through `TransitionKind::Animate` on `StructuralLocation` in the renderer.**
  Rejected. `StructuralAnimations` detaches any `TransitionKind::Animate` location into its root's
  space to animate independently of its parent. Using it for a grouped header's fade-in (under a
  `Follow`ing project), an ungrouped header's fade-out (attached to a moving slot), a launcher
  tile's fade, or a panel's `view_alpha` (under an animating `Entry::From` panel) would detach the
  fading child from its moving parent. Keeping local fades in client `Movement`s keeps them glued
  to their parent's structural animation.
- **Constrain all controls and hit testing to the layout hierarchy.** Rejected. Treating the layout
  tree as the sole home for controls and hit testing required `children_may_overflow()` and
  `hit_test_overflow_overlays_with_depth()` for visor panels, forced camera-space indicators and
  floating overlays outside the control model, and prevented free-positioned 3D objects and
  cross-branch attachments from sharing `PlacedControl` and ray hit testing.
- **Mix layout (`place_children`) into `Control`.** Rejected. Giving `Control` child-placement
  methods complected spatial arrangement with visuals and input, created empty container "controls"
  (`ProjectControl`, `ProjectMatrixControl`) with no visuals or events, forced dummy
  `place_children` stubs onto every leaf control, and duplicated
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md)'s pure `Layouter` split.
- **Keep `PlacedControl<RANK>` / `Control<RANK>` generic over `RANK` (staying `RANK = 2` today).**
  Rejected. Splitting the tree into `RANK = 2` and `RANK = 3` types prevents mixing flat 2D
  controls (`TitleBar`, `HostedView`) with 3D layouters or 3D controls without explicit lifting
  adapters at every boundary. Using `RANK = 3` with `depth = 0` for planar controls and a thin
  `PlanarControl` adapter avoids that wall upfront.
- **Split every control into logical state plus `Control::Scene` with dirty flags and a `sync_scene`
  pass.** Rejected. That design let setters mutate a control before first placement by recording
  shadow state and marking `dirty.scene = true`, then diffing logical state against `Control::Scene`
  in `sync_scene`. That paid a permanent two-struct, dirty-flag, and diff-pass cost on every
  mutation for the control's entire life solely to cover the brief window before first placement,
  even though massive's retained `Handle`s and `Movement`s are designed for direct writes.
- **Track in the renderer whether a visible visual was ever drawn below a location.** Rejected.
  This predicate conflates an unplaced location with a location that layout placed hidden at
  visibility alpha 0. An instance opened into a collapsed visor (via MCP `StartInstance` with
  `FocusIntent::Keep`, or during `TransactionEffectsMode::UserGestureActive` held past
  `structural_animation::DURATION`) never has a visible visual drawn below it, so when the visor
  later expands the renderer would snap it instead of fanning it out and fading it in. It also
  fails to remove deferred state for `Entry::From(origin)` (which must wait for the first
  placement's visibility alpha and would merely relocate into `StructuralAnimations` with a new
  protocol variant), breaks `Scene`'s one-way dependency from locations to visuals (forcing dummy
  visuals into `SceneState` unit tests and a parallel CPU visibility check in `RenderedScene`),
  allocates 500 ms of spurious `RenderPacing::Smooth` refresh cycles on non-animating first
  placements, and does not cover `TitleBarMovement::placement: Option<_>`.
- **Suppress `Animate` in the renderer for locations created in the same scene change batch.**
  Rejected. Although every desktop structural location today is created and placed in the same
  transaction, keying animation behavior on scene change batch boundaries creates a race whenever a
  client separates `Create` and first `Animate` across submissions. Coalescing in
  `AsyncWindowRenderer` would snap the change, while separate batches would animate it from
  identity. It also leaves `Entry::From` as deferred state on `InstancePresenter`, still allocates
  spurious `RenderPacing::Smooth` refresh cycles on non-animating first placements, breaks
  `a_transition_in_the_first_batch_starts_under_its_camera`, and leaves
  `TitleBarMovement::placement: Option<_>` unsolved.
- **Track "placed" and `Entry` in `DesktopLayoutState`.** Rejected. `LayoutEntry::placement`
  ([layout_state.rs](../../desktop/src/desktop_system/layout_state.rs)) records whether `Place`
  computed a placement, not whether `ApplyPlacement` pushed it to a presenter, and `Place` can run
  twice on a newly created target before `ApplyPlacement` runs once (when a parent stretches a
  nested project). `DesktopLayoutState` would therefore need a new `applied` flag rather than
  reusing `placement.is_none()`. In addition, `LayoutEntry` does not exist until `Measure` runs,
  `DesktopLayoutState` currently imports no scene types, `ResizeAll` calls `layout_state.clear()`,
  and threading `Entry` through `TargetLayout::set_placement` pushes one presenter's concern onto
  every layout target.
- **Snap the first `animate_with` in `massive-motion::Animated` or `MovementRuntime`.** Rejected.
  Presenters routinely construct `Animated::new` with a real starting value and start animating it
  in the same animation cycle before `proceed_with` ever runs (`LauncherPresenter::fade_out`,
  `TitleBarPresenter::fade_in`, `InstancePresenter::view_alpha`, `HoverMovement`, and
  `ZoomLevelIndicatorMovement`). Moreover, `MovementRuntime::run_actions`
  ([movement_runtime.rs](../../animation/src/movement_runtime.rs)) calls `apply_animations`
  immediately after each queued `Modify`, so an earlier `fade_in` already advances `placement`
  before `set_placement` executes.
- **Split `DesktopSystem` into central model maps and central presenter maps.** Rejected. Storing
  each aggregate's logical state in `Aggregates` and its scene objects in a parallel `Presenters`
  map works for a closed set of three desktop aggregates, but prevents controls from bundling their
  own state, visuals, and input handling for independent reuse.
- **Hold an `Option<StructuralLocation>` inside each presenter.** Rejected, as in
  [ADR 0050](0050-structural-animations-run-in-the-renderer.md). It spreads placement checks across
  every presenter and control instead of isolating the unplaced-to-placed lifecycle once in the
  placed node.
