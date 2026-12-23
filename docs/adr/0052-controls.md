# Controls

**Solves:** Everything the desktop draws, from a title bar up to the desktop itself, is a reusable
3D control that first becomes visible where layout puts it.

## Status: proposed

Phase 1 (snap scopes and 3D box/ray geometry), Phase 3 (the arrangement tree and its layouters), and
step 1 of Phase 4 (the desktop's state and its ownership) are implemented. Phase 2 (reserved ids) is
withdrawn.
Designed together with [ADR 0046](0046-projects-and-launchers-are-layout-stages.md) (proposed),
where both ADRs define one unified architecture for controls, arrangements, pure 3D layouters, the
task-local arrangement tree, and non-hierarchical 3D ray hit testing. Amends
[ADR 0011](0011-desktop-is-a-fractal-of-projects-in-slots.md), replacing `Aggregates`' flat
presenter maps with a recursive control tree and adding a content-to-slot index on
`RuntimeConfiguration`. Amends
[ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), moving the title bar
inside `PanelControl` while preserving its click selection on the instance through the hit target
`PanelControl` gives the title bar. Amends
[ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md), moving
each level's key handler from its presenter to its control. Amends
[ADR 0022](archive/0022-presenters-own-the-layout-of-their-targets.md) and
[ADR 0045](0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md), replacing presenters and visor
stages with recursive controls and the arrangement tree. Amends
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
P9. P10 is solved partly. Anchoring a layout item to a coordinate space or to another layout item
lands in Phase 3, while three kinds of anchors are deferred (see Follow-ups). P11 is solved by
keeping layout out of the change processors, because the arrangement tree is the one copy of
spatial structure and controls change it directly. This design also keeps layout, controls, and
hit testing independent of the desktop so it prepares for P13 (the desktop as a control) and P14
(focusable controls that take keys and IME input).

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
  `Place`, `ApplyPlacement`) instead of one step over one structure.

A later draft made layout a change processor over a queue of layout changes, which kept a second
copy of the arrangement tree (P3). Considered options says why it was rejected.

At the same time, massive is heading in three architectural directions that shape the unified
solution:

- **Composite reusable controls decoupled from animation control and pure layouters.** Controls
  (from `TitleBar`, `LauncherFace`, `HostedView`, and `Badge` up to `PanelControl`,
  `LauncherControl`, `ProjectControl`, and `DesktopControl`) bundle their state, visuals, movements,
  arrangements, and child controls behind one interface, with no `Control::Scene` split and no
  `animate: bool` or `snap()` methods.
- **Native 3D space (`RANK = 3`) without precision loss at deep nesting.** Massive's scene, camera
  ([pixel_camera.rs](../../geometry/src/pixel_camera.rs)), ray geometry
  ([ray.rs](../../geometry/src/ray.rs)), and layout primitives
  ([dimensional_types.rs](../../layout/src/dimensional_types.rs)) are 3D-capable. Hit testing must
  work natively in 3D while preserving precision under fractal project nesting
  ([render_geometry.rs](../../renderer/src/render_geometry.rs)).
- **Placement beyond one layout hierarchy (P10).** Today [hit_tester.rs](../../desktop/src/hit_tester.rs)
  walks `OrderedHierarchy` and carries `children_may_overflow()` and
  `hit_test_overflow_overlays_with_depth()` for visor panels. Camera-space badges, hover outlines,
  popovers, command palettes, connectors, and free 3D objects must be placed and hit-tested by the
  same mechanism as arranged controls.

## Decision

### Terms

The [glossary](../../GLOSSARY.md) defines **control**, **control tree**, **arrangement**,
**arrangement tree**, **layouter**, **arrangement rule**, **layout item**, **detached item**,
**layout run**, **anchor**, **anchoring**, **owner**, **outpost**, **hit target**, **hit
layer**, **link count**, **coordinate space**, **target box**, **target tree**,
**structural change**, **structural location**, **entry**, and **snap scope**.
`Entry` already exists on `StructuralLocation`
([structural_location.rs](../../desktop/src/structural_location.rs#L40-L55)) and moves to the
layout item here, where `Entry::Following` names a `LayoutItemRef` instead of an `Id<Location>`.
An item is **shown** while the last layout run placed it and every item above it visible. Being
shown is a current state, not a one-way step: an item that is hidden or detached is no longer
shown, and showing it again counts as a first appearance. An item that moved to another parent or
anchor is still shown where it was until the next run, if it was visible itself. A setter called in
the same transaction therefore animates.

### Composite controls in a recursive owned tree and derived `DesktopTopology`

- A control is not restricted to leaves. A control owns its state, visuals, custom `Movement`s,
  arrangements, and child controls directly.
- Controls form a **recursive owned Rust tree** (the **control tree**), from `DesktopControl` down
  to `TitleBar`, `LauncherFace`, `HostedView`, and `Badge`. "Concrete desktop controls" below
  lists what each control owns.
- Fixed internal controls (`TitleBar` inside `ProjectControl` and `PanelControl`, `LauncherFace`
  inside `LauncherControl`, `Badge` and `HoverOutline` inside `DesktopControl`) live inline in their
  parent struct with zero boxing, zero downcasting, and static dispatch. Dropping a control
  automatically drops its subtree and releases every `LayoutItem`, `Visual`, and `Movement`.
- Moving slots across projects (`MoveSlot`, `Group`, `Ungroup`) takes the child control out of the
  source `ProjectControl` and inserts it into the destination `ProjectControl`, avoiding dual-borrow
  conflicts on flat project maps. Inserting its layout item into the destination's `Matrix` takes
  it out of the source's in the same call.
- `DesktopTarget` and `FocusableTarget` collapse into one 5-variant enum naming addressable targets
  only: `Desktop`, `Project(ProjectId)`, `Launcher(LaunchProfileId)`, `Instance(InstanceId)`, and
  `View(InstanceId, ViewId)`. `ProjectPart`, `InstancePart`, `OrderedHierarchy<DesktopTarget>`,
  `TopologyChange`, and [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs) are
  deleted. Internal layout parts (`Header`, `Matrix`, `TitleBar`) live inside their owning controls.
- `DesktopTopology<'a>` becomes a zero-storage borrowed view over `(&'a RuntimeConfiguration,
  &'a InstanceStore)`, where `InstanceStore` holds `Map<InstanceId, InstanceState>`,
  `Map<LaunchProfileId, Vec<InstanceId>>`, and per-launcher `center_visor_instance` (so focus on
  re-entry reads desktop-core state). `NavigationState` keeps each project's focus slot, keyed by
  `ProjectId`, because only navigation and event forwarding use it. `InstanceState` holds
  non-visual per-instance and per-view state: `launcher: LaunchProfileId`, views and their per-view
  state (id, title, cursor, IME area, held keys), `pacing`, `parameters`, `full_screen`,
  `nested_instances`, and `parent_instance`.
- Each level of the key path keeps its own key handler
  ([ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md)). The
  `KeyHandler` impls of the desktop, project, launcher, and instance presenters move to
  `DesktopControl`, `ProjectControl`, `LauncherControl`, and `PanelControl`, and the handler that
  forwards keys to the application moves to `HostedView`. One place that handles the keys of every
  level would have to know each level's shortcuts.
- `RuntimeConfiguration` maintains an O(1) content-to-slot reverse index (`slot_of_content` in
  [runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs)), and
  `InstanceState` stores its `launcher`. Structural changes mutate domain state
  (`RuntimeConfiguration` or `InstanceStore`) and `DesktopControl` together in one handler.
  Effects never make structural changes, because one made after `Layout` would leave layout work
  behind. Startup
  keeps the command replay and `RuntimeConfiguration`'s duplicate-id tolerance
  (`assign_slot` in
  [runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs)).
  Planning's two liveness checks
  (`plan_root_creation` and `plan_assign_slot` in
  [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs)) ask
  `DesktopControl` whether a control for the target exists. A debug check at the end of every
  transaction, `Setup` included, compares the control tree with the derived topology in both
  directions: every control is where the topology has its target, and every target of the topology
  has a control. A check of the controls alone would miss a handler that forgets to create one. The
  boot replay ends inside `Setup`, so the check holds there too.
- **Pointer hits route through hit targets, keeping `EventRouter<DesktopTarget>` unchanged:**
  - The arrangement tree stays non-generic and geometry-only. A control gives the layout items it
    wants hit a **hit target**, an opaque value the tree only stores and returns, such as a
    `DesktopTarget`. `current_layout::hit_test::<DesktopTarget>` returns `Option<Hit<DesktopTarget>>`
    (`item: LayoutItemRef`, `target: DesktopTarget`, `local_pos: Vector3`, `t: f64`,
    `space: LocationSpace`). A ray does not meet an item
    without a hit target, such as `Matrix` or `Visor`, so a hit lands on the item behind it. The
    tree erases the target's type, because it must not know what is built with it and its
    task-local cannot be generic.
  - The desktop controls give each item its target, passing it into the constructor of a child
    control, so `TitleBar`, `LauncherFace`, `HostedView`, and `Badge` never know `DesktopTarget`
    exists. `PanelControl` gives its `TitleBar` the target `DesktopTarget::Instance(id)`,
    preserving ADR 0019.
    `DesktopControl::layout_item_of(&target, config, instances)` resolves a target to its
    `LayoutItemRef` for drag-capture plane hits (`current_layout::hit_test_plane`), hover outline
    bounds, camera framing, and tests. Internal parts that no target names, such as a project's
    `Matrix` or a panel's `TitleBar`, are reached through typed accessors, such as
    `DesktopControl::project(id).matrix()` and `PanelControl::title_bar()`, for the title bar's
    scale in camera framing and the reads of `matrix_area_box`. A drag reports every position,
    its first included, through `hit_test_plane` on the captured target's item, so one gesture
    keeps one frame.
  - `EventRouter<DesktopTarget>` therefore stays unchanged across drag capture, hover outlines,
    modifier forwarding, subtree removal cleanup, `HostedView` forwarding, and `LauncherFace`
    clicks. `Control` omits `deliver_event`, `handle_event`, and `Action` until a control actually
    needs pointer handling of its own.
- Spatial arrangement rules stay in pure 3D `Layouter`s
  ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)). `SharedColumnCounts` and
  `DesktopEffect::RefreshColumnCount` stay because
  [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs) and
  [selection.rs](../../desktop/src/desktop_system/selection.rs) read shared column counts before
  layout runs, and `RefreshColumnCount` pushes the updated `shared_column_count` into each affected
  `ProjectControl`'s `Matrix` rule through `Arrangement::update`. `selection_outline` and
  `selection_camera` compute selected slot bounds through a pure `matrix_area_box(matrix_inputs,
  matrix_measured_size, child_sizes, matrix_settled_box, rect)` helper shared with the `Matrix`
  layouter ([matrix_layout.rs](../../desktop/src/projects/matrix_layout.rs#L100-L104)).
  `InstanceStore` pushes `center_visor_instance` into `LauncherControl`, and `LauncherControl`
  pushes focus and (in Phase 6) `connector_lanes` into its `Visor` rule before layout runs.

### Single-struct controls with no `Control::Scene`, no `mount`/`update`, and no diffing

- Every control is **one plain Rust struct**. There is no `Control::Scene` associated type, no
  `ControlNode<C>` wrapper, no mounted-versus-unmounted split, and no state-to-scene diffing.
- A control creates its layout items (`Leaf` or `Arrangement<L>`), its `Handle<Visual>`s, any
  internal child `Handle<Location>`s (such as `TitleBar`'s `fade_location` and `text_location`, or
  `LauncherFace`'s `fade_location`), and its `Movement`s directly in `new()`. It attaches those
  scene objects to `self.item.location()`, the location its layout item created together with
  itself.
- **One size hook with zero per-control first-appearance code (P7):** After a layout run, the
  desktop calls `Control::apply_layout` on its root control and passes it the run's `Resizes`. A
  control takes the size the run gave its layout item with `resizes.take(&self.item)`, applies it
  inside `Resize::apply`, and calls `apply_layout` on its child controls. `Resize::apply` snaps an
  item's first size, so no control carries first-appearance code of its own. A leaf's resize has to
  be taken. An arrangement's resize may be taken by a control that draws at the arrangement's size,
  because the arrangement's rule already placed its children with it.
  - Inside `TitleBar::set_size`, `m.size.animate_with(a, RatioSize(size.xy()), ...)` snaps directly
    to the real first size with zero animation time allocated, and animates smoothly on every later
    resize using the exact same code path. `Option<Animated<RatioSizedRect>>` and
    `available_width: Option<u32>` go away.
  - Because `MovementRuntime::run_actions()` runs in `Frame::submission()` after the layout run
    and `apply_layout` finish, empty initial `Visual`s created in `new()` receive their real shapes
    before the scene change batch is submitted and never flash on screen.
- **Setters versus explicit entry and one-shot animations:**
  - Setters whose transitions should animate only after the control has appeared on screen
    (`TitleBar::set_background_color`, `LauncherFace::fade_out`, `LauncherFace::fade_in`,
    `LauncherFace::set_mcp_activation`) queue modifications through
    `self.movement.queue_modification(self.item.animation_mode(), ...)`. Until a layout run has
    shown the item, `LayoutItem::animation_mode` returns `AnimationMode::Snap`, so values set
    during the creation transaction (such as `AddProject` plus `ConfigureMcp`, or `AddLauncher`
    plus `StartInstance`) start at their final value instead of animating out of constructor
    defaults. While shown, it returns `task_context::animation_mode()`. It returns `Snap` again
    while the item is hidden or detached, because nothing visible could animate, and showing the
    item again applies its `Entry` again and gives its control its size again, which snaps. It does
    so also when the size stayed the same, because the tree keeps no size of a hidden item. The
    handle reads whether a run shows the item from the arrangement tree, so no copy of that fact can
    disagree.
  - Explicit entry and one-shot animations (`TitleBar::fade_in`, `Badge::show`, and future flashes,
    shakes, or ripples) call `self.movement.modify(...)` directly. Because `TaskMovement::modify`
    captures `animation_mode()` when queued, `TitleBar::fade_in()` queued during `Group` keeps
    `AnimationMode::Animate` and animates `0 → 1` even though `set_size` later runs inside the snap
    scope that `Resize::apply` opens for its first size. Inside a `Setup` transaction, the
    transaction's own `SnapScope` snaps it as expected. No sticky event flags are needed.
- **Incremental updates on complex controls:** Mutating state that does not change a control's size
  (such as editing one line in a multi-line text control, flashing a cursor, or fading a color)
  updates only the affected `Handle<Visual>` or `Movement` directly. It never touches the
  arrangement tree, never diffs unrelated state, and never triggers a control-tree walk.
- **The size walk skips what no run resized:** The **size walk** is the desktop's
  call of `apply_layout` down the control tree after a run. A layout run lists every layout item it
  resizes in `Resizes`, together with every item along its owner chain (see "Owners and outposts"
  below). `Resizes::affects` looks an item up there, so a control skips its child controls when
  neither its own item nor one it owns was resized. A move-only run, such as expanding or collapsing
  a visor, resizes nothing, and the desktop does not walk the control tree at all. A resizing run
  walks the paths to the resized items and checks every direct child of a control on them, so a
  panel's resize costs one lookup for each panel of its launcher and each slot of the projects above
  it. This is an accepted exception to incremental work. Visiting only the affected children would
  need a map from layout item to child in every control.
- **Child controls are kept in an `IndexMap` by id.** `ProjectControl` finds a slot control by its
  `SlotContent` and `LauncherControl` a panel by its `InstanceId`, without a search. The size walk
  visits them in a reproducible order, so applications get their resizes in that order too.

### The arrangement tree, the layout run, and effect order

- **One task-local arrangement tree holds all spatial structure.** It is an arena of item records (a
  `slotmap::SlotMap` keyed by `LayoutItemKey`), one per layout item, holding the item's parent or
  anchor, its ordered children, its arrangement rule, its measured size, its placed size, and its
  scene location. It is the only copy of that structure (P3). The control tree and the arrangement
  tree are independent, so a control builds whatever layout items it needs and hangs them anywhere.
  Layout is not a change processor (P11).
- **Controls change the tree directly through handles.** A `LayoutItem` owns one item record, and
  dropping it removes the record. A `Leaf` states its own size, an `Arrangement<L>` arranges
  children with a rule of type `L`, a `LayoutItemRef` names an item without owning it, and an
  `ArrangementRef<L>` lets another control insert into an arrangement. Every call reaches the tree
  through `current_layout`, the task-local the desktop installs, because a handle's `Drop` has no
  other way to reach it. Every call changes the tree at once, so a read sees every earlier write. A
  call that names a dropped item or would close a cycle panics where it is made.
- **A handle that cannot reach its tree does nothing when it drops.** That happens to a control
  the movement runtime still keeps when the task ends, because the tree drops first, and to every
  handle a panic unwinds through. A second panic there would abort the process and hide the first
  panic's message. A handle that drops inside the closure of `Arrangement::update` or
  `Arrangement::read` panics instead, unless a panic unwinds, because the tree is borrowed there
  and the item would stay in its arrangement with no control owning it.
- **Two relations place a layout item:**
  - **Containment:** `Arrangement::insert_at(index, &mut child, input)` makes the item a child,
    which its arrangement's rule places. An item has one parent, so inserting it elsewhere moves
    it.
  - **Anchoring:** `anchor_to(anchor, anchoring)` makes the item a root that follows its
    **anchor**, a coordinate space (`Anchor::Space`) or another item's box (`Anchor::LayoutItem`).
    An `Anchoring` pins a point of the item to a point of its anchor, with a transform and a
    visibility, so a run derives the placement from it and the two sizes without calling into a
    control. A space has no box, so an item anchored to a space is pinned to its origin. Anchoring
    to a space covers `DesktopControl`'s root arrangement, its viewport leaf, the fixed-root
    `HoverOutline`, command palettes, and free 3D objects. Anchoring to an item covers HUD controls
    such as `Badge` on the viewport leaf, popovers, and tooltips (P10). An anchored item's location
    is a child of its anchor's location, so it moves with its anchor, structural animations
    included.

  A new item is **detached**: no arrangement contains it and nothing anchors it. A value that
  changes on every refresh cycle, such as the window size during a live resize, reaches layout only
  as a leaf's measured size (`Leaf::set_measured`) or as an anchoring, where a run re-places only
  the items that depend on it. The window size is the measured size of `DesktopControl`'s viewport
  leaf, so a live resize re-places the items anchored to it and measures no arrangement.
- **Per-child inputs stay in line with the children.** A rule (`ArrangementRule`, in
  `massive-layout` next to `Layouter`) declares the input it keeps for each child, such as a
  `SlotPosition` and the slot kind in `Matrix`, or an `InstanceId` in `Visor`. A child enters
  only through its parent's typed handle, which demands the input, and
  `Arrangement::set_child_input` changes it later. A child's `ChildIndex` is its place in the child
  order, which a rule whose inputs place the children, such as `Matrix` with its `SlotPosition`s,
  may ignore. The tree calls `child_removed` on every way a
  child leaves: `detach`, `anchor_to`, `exit`, an insert elsewhere, or a drop. It keeps each
  rule as a `dyn ArrangementRule`, so it can call `child_removed` when a child drops without knowing
  the rule's type. The inputs and the children
  therefore never differ, and no control keeps them in step itself. `Arrangement::update(|rule|
  ..)` changes a rule's other inputs in place and always marks the arrangement as changed, so a
  caller calls it only when an input changed. The closure must only set inputs, and the closure of
  `Arrangement::read` must only read, because the tree is borrowed while they run. Touching,
  creating, or dropping a layout item inside them panics with a message that names the cause. The
  handle's `Drop` is the only one that may panic, because otherwise the item would stay in its
  arrangement with no control owning it. While a panic unwinds, the drop does nothing.
- **Owners and outposts.** An item's **owner** is the layout item that its resizes go to
  next, and the chain of owners is followed to its end. By default the owner is the item's parent
  or anchor. An **outpost** is an item whose owner is neither, because it is placed away from the
  control it belongs to. It names its owner with `owned_by(&owner)`, and the helpers
  `anchor_outpost` and `insert_outpost` take the owner as a parameter, so a caller cannot leave it
  out. `insert_at`, `anchor_to`, and `detach` return an item's owner to the default, so an item
  dragged into an arrangement belongs to it again. The owner is part of the link that places the
  item, so every new link starts with the default owner, and `owned_by` on a detached item panics.
  An item anchored to a space names its owner too, except the root control's item. Outposts the
  desktop needs:
  - a button's tooltip or menu in a camera-space overlay, above everything and unclipped, for a
    button in camera space (a button in world space needs a deferred anchor, see Follow-ups);
  - the IME candidate window, anchored to the caret of the focused control (P14);
  - a connector between two instances, an instance dragged in a drag layer, an instance's HUD
    badge, and a toast.

  A resize is listed for the owners too, so the size walk never skips an outpost's control. Hits do
  not follow owners: whoever creates an outpost that can be hit gives it its own hit target, such as
  its button's target for a tooltip. An outpost
  anchored at or below its owner hides with it through its location. `exit` also takes the
  outposts whose owner chain leads to the control's item, so an instance's HUD badge in camera space
  fades with its instance. Otherwise an outpost's visibility does not follow its owner. A
  camera-space outpost of a world-space owner needs the deferred anchor (see Follow-ups).

  An outpost belongs to its owner's control or a control above it, because the size walk reaches
  the outpost's control through its owner. It drops no later than its owner: with the owner's
  control, whatever the order of the control's fields, or by a control above that drops it together
  with the owner's control. A resize of an outpost whose owner was dropped panics with
  a message that names the cause. So does one whose owner, or an item above its owner, is detached,
  because the owner chain then ends before it reaches the root control.
- **Ownership and resizes are checked.** `insert_at` and `anchor_to` panic when they would close a
  cycle of parents, anchors, or owners, and `owned_by` panics when it would close a cycle of owners.
  Each walks one or two chains of a desktop's depth on a structural change, so the checks stay in
  release builds, where a cycle would hang every later walk. After each size walk, `lay_out`
  empties the `Resizes` and panics when they still hold a leaf. That catches an outpost that never
  named its owner, because the size walk then never reaches its control.
- **A transaction lays out once.** The size walk applies sizes and must not change the layout, so
  the result never depends on how often layout repeats. `lay_out` panics when the walk left work for
  another run. Today's effects keep the same order: in debug builds, an effect that marks an
  earlier one panics
  ([ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md)).
- **A resize lasts for one layout.** `lay_out` fills the `Resizes`, passes them to the size
  walk, and empties them after it. So a control can take a size only during the walk, no caller can
  forget the check, and neither the tree nor a record holds a size that waits for its control. The
  desktop owns the `Resizes`, so their memory is reused.
- **A dropped parent or anchor detaches what hangs from it.** The next run hides a detached item at
  alpha 0 under the world root, so the dropped parent's location can end, and marks every item
  below it hidden too. A detached item has no target box and is not hit. Nothing below it
  is placed or resized until it is attached again. Then it counts as shown again, and so does
  every item hidden with it: their `Entry` applies again. An item moved out from below a hidden
  item enters too, while an item moved in from a shown place moves on, such as a slot that joins a
  new project. A stale `LayoutItemRef`
  returns `None` from reads and panics in `anchor_to` and `insert_at`, because naming a dropped
  item there is the caller's bug. The version in its `LayoutItemKey` tells it from the item that
  reuses its slot.
- **Layout runs in the transaction that changed it.** `current_layout::lay_out()` runs in the
  desktop's `Layout` effect:
  1. It returns at once when nothing changed since the last run.
  2. It lays out in the transaction's animation mode (see "External animation control" below).
  3. It measures from the changed items upward, deepest first, and stops at the first item whose
     measured size stays the same. That item places its children again, and nothing above it is
     touched. An item whose anchoring changed is placed without being measured, so moving a popup
     costs the same whatever it contains.
  4. It places from there, those with the lowest link count first. An item that enters or gets a new
     size has the items it contains and the items anchored to it placed again. A move alone takes
     them along. An anchor therefore has its final box before the items anchored to it read it, and
     a changed subtree is placed after everything above it, so each subtree is placed once. It sends
     a scene change for a placed item only when its location's parent, transform, or alpha differ. An
     item that enters is always shown at its start at once, because an animation from before it was
     hidden may still move its location. When an item's size changed, the run lists it and its owner
     chain in `Resizes` for the size walk. An unchanged child ends the descent. For an
     `Entry::Following`, the run sends `TransitionKind::Follow` when the follower enters. The leader
     is placed later in the run, which works because the renderer looks it up only after the whole
     transaction. A leader that was dropped or is not below the follower falls back to `AtOnce`,
     and the run logs a warning. Each anchor lists the items anchored to it, as an arrangement lists
     its children, so a run touches no anchored item that nothing reached.
  5. It hides the relinked items that no run places, with everything below them. A location stays
     only where the location above hides it, under the item its own item hangs from. Any other moves
     under the world root at alpha 0, together with the locations of everything below its item, so
     an item detached below a hidden panel does not show again with the panel. The location of an
     exiting item is left alone, because `exit` has already started its fade. An animated location
     stays visible whatever is above it (ADR 0050), so the items that disappear with a hidden one
     move there at once too. Items below an exiting item stay, because they fade out with it, unless
     one above them is hidden during that fade. A run that does not animate sends an `AtOnce` for
     each item below one that turns invisible or moves below an invisible one.

  Between runs, the tree keeps only flags on its item records and the lists of changed items, which
  each run empties. Its working memory is reused, so a run allocates nothing in steady state.
- **Effect order in ADR 0043 and window resize:** In the desktop, `current_layout::lay_out` and
  `DesktopControl::apply_layout` run inside a single subject-less `DesktopEffect::Layout` rank.
  - `Layout` declares `reads: &[RefreshColumnCount, RefreshMcpIndicators]`, so column count updates
    and MCP header text updates always finish before layout runs and mark `Layout` automatically.
    `ShowZoomLevel` is not in `Layout`'s reads because `Badge::show` changes neither size nor
    position ([zoom_level_indicator.rs](../../desktop/src/desktop_system/zoom_level_indicator.rs)).
    A transaction whose changes left work for a run (`current_layout::needs_layout`) also marks
    `DesktopEffect::Layout` before effects run.
  - `Layout` calls `lay_out` once, with `DesktopControl::apply_layout` as the size walk.
    `HostedView` sends its `ViewEvent::Resized` itself when it takes its resize.
  - A transaction asserts at its end that `needs_layout` is false, which catches an item attached
    after the `Layout` effect ran.
  - `UpdateDesiredCamera` and `UpdateHover` declare `reads: &[Layout]`, so ADR 0043's automatic
    marking re-runs both right after layout, including in the `Setup` transaction.
  - On window resize, the non-animating transaction sets the window size as the measured size of
    `DesktopControl`'s viewport leaf. Phase 4 wires this on today's `DesktopChange::WindowResized`
    (handled in
    [command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs)), marking
    `DesktopEffect::Layout` and `DesktopEffect::UpdateDesiredCamera` in place of `Measure` and
    `LayoutZoomLevelIndicator`. When [ADR 0053](0053-a-window-resize-is-not-a-desktop-change.md)
    lands, `DesktopSystem::resize_window` marks the same two effects.
- **Structural wiring and removal use layout items, not locations:**
  - Moving a control to another parent arrangement inserts its layout item into the destination
    during the structural change, which takes it out of the source. If no run has shown the item
    yet, the run shows its `Location` at once under the new parent. If it is shown, the run
    emits one `LocationTransition::Animate` carrying both the new parent and the new presence.
  - `Entry::Following(leader)` names a `LayoutItemRef`, whose location has its id from the item's
    creation on, so `Following` works even when the leader was added in the same
    transaction. A leader that dropped or is not below the follower makes it enter at once, as
    view transitions, shared element transitions, and CSS anchor positioning fall back when a
    counterpart is missing. The run logs a warning each time, also when the follower is shown again
    after its leader moved away. Telling the two cases apart would need state on every item.
  - **`Ungroup`:** The moved slot leaves the removed project's matrix for the project's former
    place in the parent arrangement, and the removed project exits like any other control (see
    below). Its header fades out where it was while the slot moves, so `exit` never depends on how
    an item is placed.
- **Any removed control can fade out, with no exit code of its own:**
  - Whoever removes a control from the control tree, such as `DesktopSystem` closing an instance,
    removing a launcher or a project, or running `Ungroup`, may hand it to `exit(control)` instead
    of dropping it. `exit` takes the control's layout item and its outposts out of their
    arrangements and out of hit testing at once, so the control's target is gone for input and
    focus.
  - When the item is shown and the transaction animates, `exit` moves its location under its
    space's root at its target transform and fades it to alpha 0 there, as a placement visibility
    fade. It starts the fade itself instead of leaving it to the next run, so no record has to
    remember a fade that is still to start. No later move of an ancestor can then retarget the
    fade and restart it, so it ends when it was started to end. Because location alphas multiply,
    the whole subtree fades with it. An outpost placed below the item fades with it, and every
    other outpost fades the same way as the item. `exit` hands the control to
    `Movement::release_when_settled` on a movement that animates a value for the fade's duration,
    so its child controls, visuals, movements, and locations stay alive until the fade has ended.
    The tree never holds a control.
  - When neither the item nor an outpost of it is shown, or the transaction snaps, `exit` drops the
    control at once, because a fade would show nothing. An item fades only if it is shown and still
    where the last run placed it. One that moved to another parent or anchor since, itself or with
    an item above it, has no place there yet at which it could fade.
  - The movement runtime drops the control while the task's animation state is borrowed. A control's
    `Drop` therefore must not read the animation mode, modify a movement, or open a snap scope,
    which would panic. The drop removes item records outside a transaction. Most of them no longer
    take part in layout. The exception is an outpost of the exiting control that a control above
    placed below the exiting item, and the next transaction does the layout work its drop leaves.
    The movement runtime also requires a `Send + Sync` control.
  - An item created under a control in the transaction the control exits stays hidden, because a
    run places nothing below a detached item.
- **`massive-scene::Location` stays unchanged (16 B) and `TransitionKind::AnimateFrom` is deleted:**
  - A layout item creates its `Location` together with itself, at alpha 0 under the world root. The
    first run that places it shows it with `TransitionKind::AtOnce` at its real parent and real
    `Presence`. For an animated `Entry::From(origin)`, the run shows it at
    `Presence::new(origin, visible)` and immediately sends `TransitionKind::Animate` to
    `Presence::new(placement_transform, visible)`. Because the parent is already placed top-down,
    the renderer resolves `origin` under the parent cleanly without `TransitionKind::AnimateFrom` or
    `StructuralUpdate::local_starts`. An item shown again takes the same path.
  - `Location`, `LocationParent`, `ResolvedLocation`, `Scene`, `LocationTransforms`, and
    `Renderer::render_pipeline_batches` gain zero `Option` wrappers and zero per-cycle branches.
- **Answering ADR 0050's objections to a location that waits for its first placement:**
  [ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md) rejected creating a location
  at first placement for four reasons, and each is resolved here:
  - *`Option<StructuralLocation>` and readers handling absence:* `LayoutItem` provides a
    non-optional `Id<Location>` from construction, because its location exists from then on, so no
    control holds an `Option` location.
  - *Re-parenting objects attached at construction:* Visuals and internal child locations attach to
    `self.item.location()` once in `new()`, because the location is created before them.
  - *Instance locations existing from spawn:* `InstanceRoot` keeps its spawn-time
    `view_parent_location` at `(LocationSpace::World, Transform::IDENTITY, alpha = 0.0)` and parents
    it under `HostedView`'s `location()` when `HostedView::new` runs.
  - *Parent placement before children:* The layout run places top-down, requiring no effect-order
    sorting in ADR 0043.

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
- **Layout animates in the mode of the transaction that lays it out (fixed rule).** The animation
  mode belongs to the whole transaction, because `TransactionContext` opens at most one
  `SnapScope`, which covers all of it. Layout runs in the transaction that changed it, so it reads
  `task_context::animation_mode()` when it lays out, and nothing stores a mode with a layout
  change. Today's effect-driven layout keeps this rule, because its `Measure`, `Place`, and
  `ApplyPlacement` effects run inside the transaction. A layout item's first placement snaps
  because it has nothing to animate from, and its `Entry` can choose another first appearance. A
  later placement has no way yet to snap inside an animating transaction. Movements differ,
  because `TaskMovement::modify` runs its actions after the transaction ends and so stores the
  mode it was queued in.
- **Structural animations via the layout run (planned in Phases 3 and 4).** The layout
  run will drive position, rotation, uniform scale, re-parenting, `Entry::From`, `Entry::Following`,
  and placement visibility fades in each location's root space (`LocationSpace::World` or
  `LocationSpace::Camera`), in the `AnimationMode` of the transaction that lays them out. A move
  across spaces shows at once, because a structural animation runs within one space. The renderer
  ends the animation of a location whose space changes, also when a location above it moved.
- **Client-side custom `Movement`s.** Local animations (`TitleBar`'s `RatioSize`, `fade_in`,
  `fade_out`, `LauncherFace`'s fade and MCP color, `HostedView`'s `view_alpha`, `Badge`'s timeline,
  `HoverOutline`, and future custom 3D animations) stay in `Movement`s so they move rigidly with a
  moving or `Follow`ing parent location without detaching into root space.

### Unified 3D geometry (`RANK = 3`) and precision-safe 3D ray hit testing

- The arrangement tree, layouters, and controls speak 3D uniformly (`MeasuredLayout<3>`,
  `Placement<Transform, 3>`, `Size3`, `Bounds3`, `TransformedBox`). Planar 2D controls are the
  `depth = 0` subspace (`size.z == 0.0`, `expandable_axes[2] == false`), so 2D and 3D controls mix
  freely with no lifting adapters.
- Every control draws in local `(0, 0, 0)..size` coordinates, where `+x` points right, `+y` points
  down, and `+z` points toward the camera. The layout run places each `Location` at
  `placement.pivoted_at_origin()`. Because `Sim(3)` screw interpolation is right-invariant for any
  3D translation, placing a location at its local origin follows the exact same 3D trajectory as a
  centered placement while the size stays the same. A move with a resize follows another path,
  which stays consistent because every location uses the origin pivot at both ends.
- **Non-hierarchical 3D ray hit testing:** Hit testing no longer walks `OrderedHierarchy`.
  `DesktopTarget::children_may_overflow()` and `HitTester::hit_test_overflow_overlays_with_depth()`
  ([target.rs](../../desktop/src/desktop_system/target.rs),
  [hit_tester.rs](../../desktop/src/hit_tester.rs)) are removed.
- **Target boxes and hit-testability:** Hit testing, camera framing, and IME coordinate mapping read
  an item's box from `LayoutItemRef::target_box()`. It is composed on demand along the item's parent
  and anchor links. It uses the values the item's scene locations were last placed at, which are
  target values only, matching ADR 0050's rule that clicks during a move land on targets. No table
  of target boxes is stored, so moving an arrangement changes one location and touches no record
  below it. Invisible layout items and layout items under an invisible ancestor are skipped
  immediately, preserving visibility-gated hit testing. An outpost that is visible is hit even when
  its owner is not, because a click that passes through something visible lands where the user
  cannot expect it. A toast or a badge of an instance in a collapsed visor then leads to that
  instance, so the desktop has to reveal it. An item that moved to another parent or anchor is not
  hit until the next run has placed it there. A ray meets only items that have a hit target.
  `Matrix` and `Visor` have none, so clicking a project's empty matrix hits `ProjectControl`'s
  `VStack` and selects the project
  ([ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), the glossary's hover
  target in [GLOSSARY.md](../../GLOSSARY.md)), and a miss over empty window margins falls back to
  `hit_test_plane` on `DesktopControl`'s root layout item
  ([hit_tester.rs](../../desktop/src/hit_tester.rs#L38-L46)).
- **Deep-nesting ray precision:** Hit testing happens in camera space, where the ray keeps its
  precision at every zoom level. An item's transform still holds world coordinates, whose rounding
  grows with the zoom. Items in one plane therefore differ in `t` by up to `2e-8` at a scale of
  `1e-9` and by more than the tolerance below from about `1e-10` on (measured in December 2026). One
  `CameraRay` under the pointer, from the near to the far plane, serves all items of a hit test. A
  world-space item is moved into camera space with `PixelCamera::view_transform`, and the ray is
  mapped into the item through the inverse of that transform
  ([render_geometry.rs](../../renderer/src/render_geometry.rs)). In camera space an item has the
  size it is shown at, while a ray in world space loses about 0.1 px at fractal scale `1e-8`. The
  ray's direction is not normalized, so the hit parameter `t` in `[0, 1]` is the fraction of the way
  from the near to the far plane and is comparable between layout items of different scales.
- **Box hits only:** `Ray::intersect_box` tests each visible hit-testable layout item's local
  `(0, 0, 0)..size` box (collapsing to `z = 0` plane intersection for planar layout items). Every
  planned control is a box or a plane, so hit testing is purely geometric and needs no lookup from
  layout item to control.
- **Coplanar-safe hit ordering:** Camera-space hits beat world-space hits. Within a space, hits
  whose `t` lies within `COPLANAR_T_EPSILON` (`1e-7`) of the smallest `t` count as coplanar with the
  nearest one. Among those, the highest hit layer wins, then the highest link count, so an item
  anchored to another item wins over what it covers. The last tie goes by item key, a fixed order
  that means nothing but keeps the result from flickering. A control that overlaps its siblings on
  purpose sets a hit layer, as it sets a decal order for drawing. Measuring from the smallest `t`
  keeps the result independent of the order in which the items are tested. Comparing hits in pairs
  does not, because the first can tie with the second and the second with the third while the first
  and the third do not tie. Down to a scale of about `1e-9`, rounding across the transforms of
  different items therefore never lets a coplanar backdrop beat a foreground control (such as
  `TitleBar` over `ProjectControl`, a future button or text box on `TitleBar`, or a panel over
  `LauncherFace`). The epsilon is a constant of hit testing, because the near and the far plane lie
  at fixed distances in camera space. It is about 0.005 px of depth in a window 1000 px high, at
  every zoom level.
- **Clipping:** Clipping is explicit. An item set to clip (`set_clips_contained_hits`) limits hits on
  the items it contains to its own box: such a hit counts only if the ray also meets the box of the
  clipping item. It follows containment and not anchoring, so a popover anchored inside a clipped
  list stays hittable.
- **Scaling and IME (P14):** The tree keeps the hit targets in a table of their own, because few
  items have one. Hit testing goes through that table and composes each item's target box upward, as
  every other reader does, so it needs no walk down the tree and visits no item without a target. A
  pointer move costs O(h · depth) for `h` hit targets, plus one 4×4 inverse for each visible one,
  and allocates nothing once warm. For 1,000 targets nine levels deep, composing took about 90 µs
  and the inverses about 35 µs (measured in December 2026). A walk down the tree would compose each
  transform once, but needs its own stack of transforms and clips. A Bounding Volume Hierarchy (BVH)
  can come later without changing `Control` or `LayoutItem`. IME coordinate mapping (`to_surface`)
  reads any control's target box through its `LayoutItemRef`, so future editable controls work
  inline on the desktop, in a camera-space overlay, or inside an application view (P14).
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
  (as `new` and `measure` of `InstancePresenter` in
  [instance_presenter.rs](../../desktop/src/instance_presenter.rs) and `instance_camera` in
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) do today), and
  keep `InstanceRoot` in the panel, next to the leaf that reserves the view's space, until
  `CreateView` arrives. It returns there when the application destroys its view. So the root is
  always in exactly one place, which an `Option<InstanceRoot>` on `InstanceState` could not
  guarantee. Phase 5 has to decide where a root waits that exists before its panel.
  `HostedView::new` will take
  `InstanceRoot` over, create its own `fade_location` under `self.item.location()`, call
  `view_parent_location.set_parent(fade_location)` (plain update, working identically in `World`
  or `Camera` space), create today's `InstanceBackground` under `background_location` (replaced
  per view by [ADR 0041](0041-a-view-requests-its-background-and-the-desktop-draws-it.md) in
  Phase 5), and start its `view_alpha` movement (`0.0 → 1.0`) on `fade_location` (fading both
  `view_location` and `background_location` together). The movement owns `fade_location`, and
  `HostedView` keeps `view_parent_location`, because a `Handle<Location>` has one owner and `drop`
  must reset it.
- **Same-transaction drop safety (`HostedView::drop`):** Dropping a `HostedView` resets
  `view_parent_location` back to `(LocationSpace::World, alpha = 0.0)` before `fade_location` and
  `self.item` drop, so nothing keeps the location of the dropped view's item alive.
- `HostedView::apply_layout` takes its resize, updates `view_transform` to
  `Transform::from_translation(size.center())`, resizes `InstanceBackground` to
  `Rect::from_size(size.xy())`, and sends `ViewEvent::Resized` through a sender for its instance's
  view events when `size` differs from `self.view_size`. A transaction lays out once, so it sends
  at most one size per view. A send to an instance that has ended fails, and `HostedView` ignores
  it, because the instance no longer has a view to resize.
- In Phase 4, each instance has one `PanelControl` laid out as a `VStack` over its `TitleBar` and
  its single `HostedView`, and `Visor` drives collapsed-visor placement visibility on each
  `PanelControl`'s `Location` (never conflicting with `fade_location`'s `view_alpha` because
  `Location::resolve` multiplies parent and child alphas). Multi-panel collapsed-visor rules are
  deferred to Phase 5 ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md), Open questions).

### Startup stays one transaction

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration replay, the
  primary instance's `StartInstance`, and its `initial_submission` stay in one `Setup` transaction.
  Its structural changes build `DesktopControl`, `ProjectControl`s, `LauncherControl`s,
  `PanelControl`, `TitleBar`, and `HostedView`, and immediately call `launcher.fade_out()`,
  `present_view()`, and `set_view_title()`. `DesktopEffect::Layout` runs the layout run and
  `apply_layout` inside the `Setup` snap scope, showing all `Location`s at their real presences,
  and `UpdateDesiredCamera` and `UpdateHover` then run automatically from `reads: &[Layout]`, so
  everything appears at once with zero animation time allocated.

### Concrete desktop controls

- **`DesktopControl` (replaces `DesktopPresenter` and desktop layout wiring).** Owns its root
  arrangement (anchored to world space), a viewport leaf anchored to camera space and measured at
  the window size, its root `ProjectControl`, its `Badge` anchored to the viewport leaf, and its
  `HoverOutline`. The `HoverOutline` is anchored to world space and owned by the root arrangement,
  without a hit target, and it animates its rect and transform in its own client-side
  `HoverMovement`, because `UpdateHover` runs after `Layout`. Implements `layout_item_of(&target,
  config, instances)`, and reaches internal parts through typed accessors such as
  `project(id).matrix()`.
- **`ProjectControl` (replaces `ProjectPresenter` and `ProjectMatrixPresenter`).** Owns a `VStack`
  arrangement over its inline `TitleBar` header and its `Matrix` arrangement (without a hit
  target), owns its child slot controls (`LauncherControl` and nested `ProjectControl`s), and
  receives `shared_column_count` updates from `RefreshColumnCount`.
- **`LauncherControl` (replaces `LauncherPresenter`).** Owns a `Layered` arrangement (with
  `LayerSizing::PrimaryChild`) over its inline `LauncherFace` control, inserted as
  `LayerRole::Primary`, and its `Visor` arrangement (without a hit target), owns its `PanelControl`s
  (creating the primary one on `StartInstance`, see "External scene roots") and (in Phase 6)
  connector overlay, and receives `center_visor_instance` from `InstanceStore`.
- **`LauncherFace` (replaces the launcher's backdrop in `LauncherPresenter`).** The side of the
  launcher that its slot shows while no instance covers it: a clickable backdrop, the launcher's
  name, an `EventManager`, and a `LauncherMovement` for `fader` and MCP `background_color`.
- **`PanelControl` and `HostedView` (replace `InstancePresenter`'s visuals and layout).** In Phase
  4, `PanelControl` on the `Visor` arrangement owns a `VStack` arrangement over its inline
  `TitleBar` and its `HostedView` (with no separate `content_location`). `PanelControl` gives its
  `TitleBar` the hit target `DesktopTarget::Instance(id)` per [ADR
  0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md). It takes the finished
  text of the title bar through `set_title`. The desktop builds that text from the configuration and
  the `InstanceState`, so no panel keeps a copy of its launcher's name. Each `HostedView` owns
  its `InstanceRoot`, `view_parent_location`, and `view_alpha` movement over `fade_location`. The
  instance's non-visual state stays in `InstanceState` (see "Composite controls" above).
- **`TitleBar` (replaces `TitleBarPresenter`).** One struct holding `item: Leaf`,
  `fade_location: Handle<Location>` (owned internally because the layout run writes the alpha of
  `item`'s own location, matching
  [title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs#L43-L61)), `style`,
  `content`, `size`, `measured_size`, `movement: Movement<TitleBarMovement>` (with `size:
  Animated<RatioSize>`, `background_color: Animated<Color>`, `alpha: Animated<f32>`),
  `text_location: Handle<Location>`, `text_transform: Handle<Transform>`, and `text:
  Handle<Visual>`. Drops `scene_transform`, `RatioSizedRect`, `placement: Option<_>`, and
  `available_width: Option<u32>`.
- **`Badge` (replaces `ZoomLevelIndicatorPresenter`).** One struct holding a `Leaf` anchored to
  `DesktopControl`'s viewport leaf and `Movement<ZoomLevelIndicatorMovement>`. `show(level, depth)`
  queues the timeline directly via `self.movement.modify(...)`.

## Structures and API

### `TransitionKind` (`massive-scene`)

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionKind {
    AtOnce,
    Animate(TransitionTiming),
    Follow { leader: Id<Location> },
}
```

### `Layouter`, `ArrangementRule`, and the 3D layouters (`massive-layout`)

`Layouter`, `ArrangementRule`, and the 3D layouters (`VStack`, `HStack`, `Layered`) live in
`massive-layout`. An arrangement rule keeps its per-child inputs next to the fields they change.
The layout crate already orders children by their index in its child slices. `ChildIndex` names
that index in the rule's hooks and in `insert_at`, so it cannot be mixed up with a rule's child
input, such as a matrix's `SlotPosition`.

```rust
/// 3D arrangement rule that computes from its inputs alone. `Send`, because the arrangement tree
/// that holds rules belongs to a task that may move between threads.
pub trait Layouter: fmt::Debug + Send {
    fn measure(&self, children: &[MeasuredLayout<3>], scratch: &mut LayoutScratch)
        -> MeasuredLayout<3>;
    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch);
}

/// A layouter as an arrangement uses it, together with the input it keeps for each child.
///
/// The arrangement tree calls it on every way a child enters or leaves, so the inputs stay in line
/// with the children without the control keeping the two in step.
pub trait ArrangementRule: Layouter + Any {
    /// What the rule keeps for each child, such as a matrix's slot position. `()` for a rule that
    /// treats its children alike.
    type ChildInput
    where
        Self: Sized;
    /// Has no default, so a rule with a real per-child input cannot drop it by accident.
    fn child_inserted(&mut self, index: ChildIndex, input: Self::ChildInput)
    where
        Self: Sized;
    fn child_removed(&mut self, index: ChildIndex);
}

/// Buffers a layout run lends to every layouter call, so a layouter that needs intermediate
/// arrays allocates none per run. One set serves all arrangements, and it keeps nothing between
/// calls, so a layouter computes again in `place` what `measure` derived. Its buffers are added
/// with the first layouter that needs them (`Matrix`).
pub struct LayoutScratch { /* reused typed buffers */ }

/// How `Layered` computes its measured size from its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerSizing {
    MaxOfChildren,
    /// Uses the measured size of the child inserted as `LayerRole::Primary` (such as
    /// `LauncherFace` in `LauncherControl`). The rule keeps that child's index, so the index
    /// follows it however others enter and leave, and the children may drop in any order.
    /// Measuring without a primary child panics, because nothing else can size the layer.
    PrimaryChild,
}

/// What a child is to its `Layered` arrangement: its `ChildInput`. A layer has at most one
/// `Primary` child.
pub enum LayerRole { Primary, Other }
```

### The arrangement tree and its handles (`massive-desktop`)

The arrangement tree, its handles, and `Control` start in a desktop-agnostic module inside
`massive-desktop` (with zero desktop imports) and extract into a shared UI crate once an
application outside the desktop builds controls in its own view.

```rust
/// One layout item, held by the control it belongs to. Dropping it removes the item and detaches
/// what hangs from it.
pub struct LayoutItem { item: LayoutItemRef }

impl LayoutItem {
    pub fn to_ref(&self) -> LayoutItemRef;
    /// Returns the item's scene location, which exists from the item's creation, so the control
    /// attaches its visuals at once.
    pub fn location(&self) -> Id<Location>;
    /// Anchors the item, or changes how it is anchored. An item in an arrangement leaves it, and
    /// its owner returns to the default. Panics if that would close a cycle.
    pub fn anchor_to(&mut self, anchor: impl Into<Anchor>, anchoring: Anchoring);
    /// Anchors an outpost and names its owner in one call.
    pub fn anchor_outpost(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: &LayoutItem,
    );
    /// Takes the item out of its arrangement or off its anchor, and returns its owner to the
    /// default.
    pub fn detach(&mut self);
    /// Routes the item's resizes to `owner` instead of its parent or anchor, which only an
    /// outpost needs. Panics if the item is detached or that would close a cycle of owners.
    pub fn owned_by(&mut self, owner: &LayoutItem);
    pub fn set_entry(&mut self, entry: Entry);
    /// Sets the item's hit target, the value a hit on it returns. It names what the item stands
    /// for, such as a desktop target. Only an item with one can be hit.
    pub fn set_hit_target(&mut self, target: impl Any + Send + Sync);
    pub fn set_hit_layer(&mut self, layer: i16);
    /// Sets whether hits on the items it contains count only inside its box.
    pub fn set_clips_contained_hits(&mut self, clips: bool);
    /// Returns the size the item last measured, such as for a selection outline over a matrix.
    /// `None` for an arrangement no layout run has measured yet.
    pub fn measured(&self) -> Option<MeasuredLayout<3>>;
    /// Returns `Snap` while no layout run shows the item, and the task's animation mode while one
    /// does. Setters that should animate only on screen queue their modifications in it.
    pub fn animation_mode(&self) -> AnimationMode;
}

/// Names a layout item without owning it. A control hands one out so other controls can anchor
/// to its item or read its target box. A read through a reference to a dropped item
/// returns `None`, and a structural call with one panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutItemRef(LayoutItemKey);

impl LayoutItemRef {
    /// Composes where the last layout run placed the item, which a running animation still moves
    /// toward. Returns `None` while no run places the item, and after it or an item above it moved
    /// to another parent or anchor, until the next run.
    pub fn target_box(self) -> Option<TargetBox>;
}

/// The layout items one layout run resized, whose controls take their sizes during the size walk.
///
/// It is separate from the arrangement tree, because a resize lasts only until the walk after its
/// run ends. `current_layout::lay_out` fills and empties it, and reusing one keeps layout from
/// allocating.
pub struct Resizes { /* private fields */ }

impl Resizes {
    /// Takes the size the run gave `item`, or returns `None` when the run did not resize it or its
    /// control took the size already.
    pub fn take(&mut self, item: &LayoutItem) -> Option<Resize>;

    /// Returns whether the run resized `item` or an item it owns.
    ///
    /// Only then does its control have to apply the layout.
    pub fn affects(&self, item: &LayoutItem) -> bool;
}

/// A size a layout run gave a layout item, which its control applies.
#[must_use]
pub struct Resize { size: Size<3>, first_size: bool }

impl Resize {
    /// Applies the size, inside a snap scope when it is the item's first size, so no control has
    /// code of its own for its first appearance (P7). `apply` opens the scope and ends it, so it
    /// covers neither code between `Resizes::take` and `apply` nor the child controls.
    pub fn apply<R>(self, apply: impl FnOnce(Size3) -> R) -> R;
}

/// A layout item that states its own size. It dereferences to its `LayoutItem`, mutably too.
pub struct Leaf { item: LayoutItem }

impl Leaf {
    pub fn new(measured: impl Into<MeasuredLayout<3>>) -> Self;
    /// Sets the size the leaf needs. A value that changes on every refresh cycle reaches layout
    /// this way.
    pub fn set_measured(&mut self, measured: impl Into<MeasuredLayout<3>>);
}

/// A layout item whose rule arranges children. It dereferences to its `LayoutItem`, mutably too.
pub struct Arrangement<L> { item: LayoutItem, rule: PhantomData<fn(L)> }

impl<L: ArrangementRule> Arrangement<L> {
    pub fn new(rule: L) -> Self;
    /// Changes the rule's inputs in place and marks the arrangement as changed. `change` runs
    /// while the tree is borrowed, so it must only set inputs, and touching, creating, or dropping
    /// a layout item inside it panics.
    pub fn update(&mut self, change: impl FnOnce(&mut L));
    /// Reads the rule and its children's measured sizes, such as for `matrix_area_box`. `read`
    /// runs while the tree is borrowed, so touching, creating, or dropping a layout item inside it
    /// panics.
    pub fn read<R>(&self, read: impl FnOnce(&L, &[MeasuredLayout<3>]) -> R) -> R;
    /// Makes `child` the child at `position`, counted after the child left its old place, and
    /// returns its owner to the default. Panics if that would close a cycle.
    pub fn insert_at(&mut self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput);
    /// Inserts an outpost and names its owner in one call.
    pub fn insert_outpost(
        &mut self,
        index: ChildIndex,
        child: &mut LayoutItem,
        input: L::ChildInput,
        owner: &LayoutItem,
    );
    /// Changes the input the rule keeps for `child`, such as a slot position after a swap.
    pub fn set_child_input(&mut self, child: &LayoutItem, input: L::ChildInput);
    pub fn len(&self) -> usize;
    pub fn to_arrangement_ref(&self) -> ArrangementRef<L>;
}

/// Names another control's arrangement, so a control can insert children into it.
#[derive(Clone, Copy)]
pub struct ArrangementRef<L> { item: LayoutItemRef, rule: PhantomData<fn(L)> }

impl<L: ArrangementRule> ArrangementRef<L> {
    pub fn insert_at(self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput);
    /// Inserts an outpost and names its owner in one call.
    pub fn insert_outpost(
        self,
        index: ChildIndex,
        child: &mut LayoutItem,
        input: L::ChildInput,
        owner: &LayoutItem,
    );
}

/// What an anchored layout item follows.
pub enum Anchor {
    /// The origin of a coordinate space. A space has no box, so an anchored item is pinned to
    /// its origin.
    Space(LocationSpace),
    /// Another layout item's box, as for a popover, a tooltip, or a HUD control on the desktop's
    /// viewport leaf.
    LayoutItem(LayoutItemRef),
}

/// Where an anchored layout item sits relative to its anchor. It is plain data, so a layout run
/// derives the item's placement without calling into the control.
pub struct Anchoring {
    /// The point of the anchor's box the item is pinned to, as a fraction of the anchor's size.
    pub anchor_point: Vector3,
    /// The point of the item's own box that lands on the anchor point, as a fraction of its size.
    pub item_point: Vector3,
    /// Moves, rotates, and scales the item around the pinned point.
    pub transform: Transform,
    pub visible: bool,
}

/// How a layout item's scene location enters each time a run shows it, the first time included.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates from `origin` (pivoted at origin, relative to parent) at the alpha it is shown at.
    /// The origin is boxed, because every layout item stores its entry and most enter at once.
    From(Box<Transform>),
    /// Follows the structural animation of `leader`, a layout item placed below this one. A
    /// leader that was dropped or is not below falls back to `AtOnce`, because following only
    /// shapes an animation. Each fallback is logged as a warning.
    Following(LayoutItemRef),
}

/// A layout item's box in its coordinate space, as the last layout run placed it.
pub struct TargetBox {
    pub bounds: TransformedBox,
    pub space: LocationSpace,
    /// False when the item or an item above it is placed invisibly.
    pub visible: bool,
}

/// The layout item a ray meets first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit<T> {
    pub item: LayoutItemRef,
    /// The item's hit target.
    pub target: T,
    pub local_pos: Vector3,
    /// Where the ray meets the item between the near plane (0) and the far plane (1), which orders
    /// the hits of one space front to back.
    pub t: f64,
    pub space: LocationSpace,
}
```

### `current_layout` and `Control`

```rust
/// Runs `future` with an empty arrangement tree. A run animates its placements with `duration`
/// and `interpolation`.
pub async fn install<F: Future>(
    duration: Duration,
    interpolation: Interpolation,
    future: F,
) -> F::Output;
/// Returns whether a layout run has anything to do.
pub fn needs_layout() -> bool;
/// Lays out what changed since the last run, in the animation mode of the transaction that calls
/// it. When the run resized an item, calls `walk` once, which passes `resizes` down the control
/// tree so each control takes its size.
///
/// Panics when the walk changes the layout, because the result would then depend on how often
/// layout repeats. Also panics when the walk leaves the size of a leaf, which catches an outpost
/// without its owner.
pub fn lay_out(resizes: &mut Resizes, walk: impl FnOnce(&mut Resizes));
/// Finds the visible layout item with a hit target that the ray under `screen_point` meets first.
/// Panics when its target is not a `T`.
pub fn hit_test<T: Any + Clone>(geometry: &RenderGeometry, screen_point: Point) -> Option<Hit<T>>;
/// Projects `screen_point` onto the local `z = 0` plane of `item`'s target box, also outside the
/// box (for drag capture and the desktop-plane fallback). Returns `None` for an invisible item.
pub fn hit_test_plane(geometry: &RenderGeometry, screen_point: Point, item: LayoutItemRef)
    -> Option<Vector3>;

/// A self-contained, single-phase UI control. Controls may be leaves or composites that define
/// arrangements and own child controls directly. Layout never calls a control.
pub trait Control {
    /// Returns the outermost of the control's layout items.
    fn layout_item(&self) -> &LayoutItem;
    /// Takes the sizes of the control's layout items from `resizes` and applies them, and lets the
    /// child controls below a resized item do the same. It must not change the layout, such as by
    /// measuring, adding, or removing a layout item, because layout runs once per transaction.
    fn apply_layout(&mut self, _resizes: &mut Resizes) {}
}

/// Takes a control out of layout at once and fades it out where the last run placed it. It drops at
/// once when the transaction snaps, nothing of it is shown, or it moved to another parent or anchor
/// since the last run.
pub fn exit(control: impl Control + Any + Send + Sync);
```

A leaf control's `apply_layout`, for `TitleBar`:

```rust
fn apply_layout(&mut self, resizes: &mut Resizes) {
    if let Some(resize) = resizes.take(&self.item) {
        resize.apply(|size| self.set_size(size));
    }
}
```

A composite control's `apply_layout`, for a `PanelControl` with a title bar and a view. It does
not take its `VStack`'s resize, because the `VStack` already placed its children with it:

```rust
fn apply_layout(&mut self, resizes: &mut Resizes) {
    if !resizes.affects(&self.item) {
        return;
    }
    self.title_bar.apply_layout(resizes);
    self.view.apply_layout(resizes);
}
```

### The desktop controls (`massive-desktop`)

"Concrete desktop controls" above describes what each control does. `TitleBar`, `LauncherFace`,
`Badge`, and `HoverOutline` are leaf controls whose fields are listed there.

```rust
pub struct DesktopControl {
    /// Anchored to world space. The root project is its only child.
    item: Arrangement<VStack>,
    /// Measured at the window size, in camera space.
    viewport: Leaf,
    root: ProjectControl,
    badge: Badge,
    hover_outline: HoverOutline,
}

pub struct ProjectControl {
    id: ProjectId,
    /// The header above the matrix.
    item: Arrangement<VStack>,
    header: TitleBar,
    matrix: Arrangement<Matrix>,
    slots: IndexMap<SlotContent, SlotControl>,
}

/// What fills a slot of a project's matrix.
pub enum SlotControl {
    Project(ProjectControl),
    Launcher(LauncherControl),
}

pub struct LauncherControl {
    id: LaunchProfileId,
    /// The face behind the visor.
    item: Arrangement<Layered>,
    face: LauncherFace,
    visor: Arrangement<Visor>,
    panels: IndexMap<InstanceId, PanelControl>,
}

pub struct PanelControl {
    id: InstanceId,
    /// The title bar above the view.
    item: Arrangement<VStack>,
    title_bar: TitleBar,
    view: PanelView,
}

/// What fills a panel below its title bar.
pub enum PanelView {
    /// Keeps the space free while the application shows no view.
    Reserved { item: Leaf, root: InstanceRoot },
    Hosted(HostedView),
}

/// Shows the view of an application and tells the application its size.
pub struct HostedView {
    item: Leaf,
    events: ViewEventSender,
    /// The size last sent to the application.
    view_size: SizePx,
    root: InstanceRoot,
    background: InstanceBackground,
    /// Owns the fade location.
    view_alpha: Movement<Animated<f32>>,
}

/// Sends events to one view of one instance.
pub struct ViewEventSender {
    view: ViewId,
    instance: UnboundedSender<InstanceMessage>,
}

/// The desktop's scene locations that an application's view hangs below.
pub struct InstanceRoot {
    view_parent_location: Handle<Location>,
    view_transform: Handle<Transform>,
    background_location: Handle<Location>,
}

/// Places a project's slots in columns and rows.
pub struct Matrix {
    /// One entry per child.
    slots: Vec<(SlotPosition, SlotContent)>,
    column_count: u32,
    slot_extent: SizePx,
}

/// Places a launcher's panels on an arc.
pub struct Visor {
    /// One entry per child.
    panels: Vec<InstanceId>,
    center: Option<InstanceId>,
    expanded: bool,
}
```

## Implementation plan (joint rollout with ADR 0046)

### Phase 1: Standalone foundations (implemented)

1. **Snap scopes and `AnimationAllocation::Snap`** (`massive-motion`, `massive-animation`,
   `massive-applications`, `massive-scene`, `massive-renderer`, `massive-desktop`). Solves P12.
2. **3D box and ray geometry** (`massive-geometry`, `massive-renderer`). Partly solves P9.

*(The earlier Phase 1 step 3—top-down `ApplyPlacement` sorting and deferred reparenting—is
superseded by the layout run and skipped.)*

### Phase 2: withdrawn

It built `ReservedId<T>` and `Change::Discard`, which let visuals refer to a location before its
first placement created it. Both are removed, because a layout item creates its location together
with itself.

### Phase 3: Pure 3D `Layouter`s, the arrangement tree, and `Control` core (`massive-layout`, `massive-desktop`)

- The `Layouter` trait with `LayoutScratch` and the 3D layouters `VStack`, `HStack`, and `Layered`
  with `LayerSizing` are built in `massive-layout`. Add `ArrangementRule` next to them, with
  `ChildInput = ()` for the three layouters.
- Build the arrangement tree and its handles (`LayoutItem`, `LayoutItemRef`, `Leaf`,
  `Arrangement<L>`, `ArrangementRef<L>`, `Resizes`, `Resize`), `current_layout` (`install`,
  `needs_layout`, `lay_out`, `hit_test`, `hit_test_plane`), anchoring, owners with `owned_by` and
  the ownership and cycle checks, `exit`, `Control`, target boxes composed on demand, and
  coplanar-safe 3D ray hit testing in camera space with the `COPLANAR_T_EPSILON` tolerance, in a
  desktop-agnostic module inside `massive-desktop`.
- The arrangement tree replaces what this phase first built. That is the layout change queue in
  `current_layout.rs`, `layout_change.rs`, and `layout_item_handle.rs` in `massive-desktop`, and
  `IdGenerator` and `IdSpace` in `massive-scene`, whose only user is that queue. The doc comments
  that name the layout processor or the layout change queue change with it
  ([layouters.rs](../../layout/src/layouters.rs), [id.rs](../../scene/src/id.rs), and
  [controls.rs](../../desktop/src/controls.rs)).
- Land a target-based test query facade on today's code before Phase 4 so behavioral desktop system
  tests decouple from deleted internal fields before the switch-over.
- *Verification:* unit tests for
  - a run laying out only what its changes reach, and stopping at the first item whose size stays
    the same;
  - a move-only run changing one location and resizing nothing;
  - an anchored item placed at its anchor, and placed again when its anchor's box, its own size,
    or its anchoring changes;
  - a change below an arrangement that moves into a new popup in the same transaction reaching its
    item, and a run placing each arrangement below an anchored item once;
  - `Entry::From`, also on a location an earlier run created at alpha 0, and `Entry::Following`
    with a leader added in the same transaction, with a dropped leader, and with a leader that is
    not below the follower, also when the item is shown again;
  - an exited control leaving its arrangement and hit testing at once, fading where it was placed,
    and dropping when its fade has ended, also when an ancestor moves during the fade;
  - an exit before any run showed the control, an exit in a snapping transaction, and an exit of a
    control that moved since the last run, dropping the control at once;
  - a setter snapping before the first run, every item of a run taking the transaction's mode, and
    a first `Resize` snapping while a later one animates;
  - a rule's child inputs staying in line when a child drops itself, `set_child_input`, and a
    reorder within one arrangement;
  - a first size that snaps its own control while a child control's later resize in the same
    `apply_layout` still animates;
  - an outpost's resize reaching its owner's size walk, an outpost fading out with its exiting
    owner, a resize that follows a dropped owner
    panicking, and a resize of an outpost whose owner hangs from a detached item panicking;
  - `owned_by` panicking on a detached item;
  - `lay_out` panicking on a leaf's size that the walk left, and on a walk that changes a
    measurement;
  - `insert_at`, `anchor_to`, and `owned_by` panicking when they would close a cycle;
  - a stale `LayoutItemRef` whose record another item reuses returning `None`;
  - a dropped parent or anchor detaching and hiding what hangs from it, the items hidden with it
    entering again when it is attached again, and an item moved out from below a hidden item
    entering;
  - `Arrangement::update` panicking with a message that names the cause when its closure touches a
    layout item;
  - a handle dropped after its tree, and one dropped while a panic unwinds, doing nothing;
  - 3D AABB and planar ray hit testing at deep scale (`1e-8`), `COPLANAR_T_EPSILON` tie-breaking by
    `hit_layer` and `link_count`, the ray passing items without a hit target, a popover anchored
    inside a clipped list hit outside the list and winning coplanar ties, `hit_test_plane`, and
    camera-space hit precedence;
  - a visible outpost hit while its owner is invisible, an item not hit between its move and the
    next run, and the winner among hits that are coplanar only in pairs.

  A counting-allocator test checks that a move-only run, a resize run, and a hit test allocate
  nothing after the first one.

### Phase 4: Migrate desktop controls, 3D hit testing, and protocol cleanup (`massive-desktop`, `massive-motion`, `massive-scene`, `massive-renderer`)

Phase 4 lands in two steps.

**Step 1** moves the desktop's state and its ownership to where the controls need them, while
today's layout and hit testing keep working:

- Add the content-to-slot index to `RuntimeConfiguration`.
- Store views and per-view state plus `launcher` in `InstanceState`, `center_visor_instance` in
  `InstanceStore`, and the focus slot per project in `NavigationState`.
- Derive `DesktopTopology<'a>` from the configuration and the instances. `OrderedHierarchy` stays
  for the layout, hit testing, the event router, and the boot replay's existence checks.
- Update the state, the hierarchy, and the presenters in one handler per structural change, which
  replaces `TopologyChange`. A debug check after each one verifies that everything in the hierarchy
  is where the configuration and the instances have it, and that every presenter has a place in the
  hierarchy. It does not report a slot or a presenter that is missing.

**Step 2** is a single switch-over, so `DesktopLayoutState` (today's layout state table in
[layout_state.rs](../../desktop/src/desktop_system/layout_state.rs)) and the arrangement tree never
coexist half-migrated:

- Install the arrangement tree (`current_layout::install`) in the desktop's task, inside its scene
  change queue, so a handle that drops sends its scene releases. Its duration and interpolation
  are tuning values in [constants.rs](../../desktop/src/policy/constants.rs).
- Give `HostedView` a sender for its instance's view events, so it sends `ViewEvent::Resized` when
  it takes its resize.
- Implement pure 3D `Matrix` (plus shared `matrix_area_box` taking `matrix_measured_size`, with
  `SlotPosition` and the slot kind as its child input, so it scales only nested projects) and
  `Visor` rules (with an `InstanceId` as child input, computing instance scale at place time and
  applying the hidden depth baseline).
- Convert desktop presenters into recursive controls (`DesktopControl` with its viewport leaf,
  `ProjectControl`, `LauncherControl`, `PanelControl`, `TitleBar` with `fade_location` and
  `text_location`, `LauncherFace`, `HostedView` with `fade_location` and today's instance
  background, `Badge`, `HoverOutline`), shrink `InstanceRoot` (with `HostedView::drop` resetting
  `view_parent_location`), collapse `DesktopTarget` and `FocusableTarget` into one 5-variant enum,
  move the key handlers from the presenters to the controls of their levels, rename
  `default_panel_size` to `default_view_size` because a panel includes its title bar, and remove
  `OrderedHierarchy<DesktopTarget>`, `reparenting.rs`, `ProjectPart`, and `InstancePart`.
- Switch [hit_tester.rs](../../desktop/src/hit_tester.rs) (keeping `EventRouter<DesktopTarget>` over
  `current_layout::hit_test::<DesktopTarget>` and
  `DesktopControl::layout_item_of`), [coordinate_mapper.rs](../../desktop/src/coordinate_mapper.rs),
  and [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) to read
  target boxes through `LayoutItemRef::target_box`. Delete `children_may_overflow()`,
  `hit_test_overflow_overlays_with_depth()`, `LayoutContext`, `TargetLayout`, `StructuralLocation`,
  and obsolete `DesktopEffect` variants (`Measure`, `Place`, `ApplyPlacement`,
  `LayoutZoomLevelIndicator`). Add `DesktopEffect::Layout`, which calls `lay_out` with a
  `Resizes` the desktop keeps, keeping `RefreshColumnCount`. Wire
  `DesktopChange::WindowResized`
  (handled in
  [command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs)) to set the
  viewport leaf's measured size and mark `Layout` and `UpdateDesiredCamera`. Add the transaction-end
  checks that no layout work is left, and that the control tree and `DesktopTopology` match in both
  directions, so a missing control is found too.
- Remove `TransitionKind::AnimateFrom` from `massive-scene` and `massive-renderer` (plus
  `local_starts` in `StructuralAnimations`), and replace `RatioSizedRect` with `RatioSize` in
  `massive-motion`.
- *Verification:* full `just qa` and all behavioral desktop system tests (including
  `an_instance_placed_hidden_fans_out_and_fades_in_when_its_visor_expands` and `snap_scopes`).
  `an_ungrouped_project_stays_on_its_content_while_it_fades_out`
  ([configuration.rs](../../desktop/src/desktop_system/system_tests/configuration.rs#L394)) changes
  to a header that fades out where it was. About 70 test sites that reach into deleted internals
  (`system.placement`, `DesktopTarget::title_bar`, `DesktopTarget::matrix`, `OrderedHierarchy`)
  migrate to the target-based test query facade, and
  `a_view_selects_itself_while_a_title_bar_selects_its_instance`
  ([target.rs](../../desktop/src/desktop_system/target.rs)) becomes a test of the hit
  targets `PanelControl` sets.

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
  `docs/security.md` in the same change.

## Consequences

- Controls are single-phase, reusable, and composable from leaf controls up to `DesktopControl`,
  with no `Control::Scene` split, no state-to-scene diffing, no per-control first-appearance
  workarounds (P7), and no per-control animation flags.
- The arrangement tree holds the one copy of spatial structure in a dense arena that controls
  change directly, with no queue and no copy to keep in step. It leaves 60–120 Hz output and
  steady-state animation cycles untouched, and a move-only run walks no control.
- Spatial structure and control ownership are independent, so a control can place an item
  anywhere, such as a tooltip in a camera-space overlay, while the item's resizes still
  reach it through its owner. An outpost drops with its owner's control, so neither field order nor
  bookkeeping keeps the two in step.
- Exits stay out of layout. An exit's fade is a placement visibility fade like any other, and the
  movement runtime keeps an exited control until its fade has ended, so a control's `Drop` must not
  touch the task's animation state.
- `massive-scene::Location` stays 16 bytes with zero new branches in `Location::resolve`,
  `LocationTransforms`, or `Renderer::render_pipeline_batches`, while `StructuralLocation`,
  `TransitionKind::AnimateFrom`, and `StructuralUpdate::local_starts` are deleted.
- `DesktopEffect` keeps its ADR 0043 read-order graph with `RefreshColumnCount`,
  `RefreshMcpIndicators`, `ShowZoomLevel`, `Layout`, `UpdateDesiredCamera`, `SynchronizeCamera`,
  `UpdateHover`, and system effects, eliminating per-target `Measure`/`Place`/`ApplyPlacement`
  effects and top-down effect-ordering workarounds.
- `OrderedHierarchy<DesktopTarget>`, `TopologyChange`, `ProjectPart`, and `InstancePart` go away,
  replaced by derived `DesktopTopology<'a>`, the hit targets controls set on their items, and
  `DesktopControl::layout_item_of`, keeping `EventRouter<DesktopTarget>` unchanged.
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

- **Anchors the first version does not cover (P10):** An item in camera space that follows an item
  in world space needs the camera on every refresh cycle, which layout must not take as an input. An
  anchor that is a scene location that layout does not own would be an anchor of size zero. An item
  sized by its anchor, such as a menu as wide as its button, needs the anchor's size as a
  measurement input. Nothing needs any of the three yet.
- **Hit testing shapes other than boxes:** A control such as a dial or a 3D mesh needs to refine or
  reject a box hit. That needs a way from a layout item to its control, and a hit target names a
  target, not a control.
- **A layout item belongs to its task's tree:** A handle is valid only in the task whose tree
  created it. Nothing checks that a handle stays in its task, which matters once a second task
  installs a tree.
- **API usability, once the tree works end to end:** Sketching controls against the handles showed
  friction that waits until every increment works, because the controls of Phase 4 will show more.
  An append needs an index the control computes, so `push(child, input)` would cover the common
  case. `Anchoring` has no constructor, so every anchor spells out four fields, the space origin
  included. A composite forwards `apply_layout` to each child control by hand. `insert_outpost`
  takes five arguments, two of them layout items. Readers have to learn both `Arrangement` and
  `ArrangementRef`. That `set_entry` must come before the run that shows the item is not visible
  in the API.

## Considered options

- **Layout as a change processor over a queue of layout changes (an earlier revision of this
  ADR).** Controls queued `LayoutChange`s through `LayoutItemHandle`s, and a `LayoutProcessor`
  rebuilt the arrangement tree in dense tables. Because the controls held the child lists, the
  processor kept a copy of them. It had to link children back to their arrangements, tolerate
  stale back-references, check that every child stayed listed, assert which change applied to
  which item, and stamp facts that last one pass. A built prototype needed several times the
  concepts of today's layout for the same work, and its queue allocated on structural changes.
  Rejected in favor of an arrangement tree that controls change directly (P3, P11).
- **Layout walking the control tree.** Layout reads the controls' own tree through a trait, and a
  `Child<C>` wrapper marks a child as touched whenever its parent borrows it mutably, so a run
  descends only along touched paths. It keeps no copy of the tree. Rejected, because it ties
  spatial structure to control ownership, so a tooltip cannot leave its button's subtree, and a
  borrow that changes nothing still costs a descent.
- **Skipping the size walk by a convention instead of owner links.** A control would hang its
  items only at or below its own item, so a resize could be listed for parents alone. Rejected,
  because tooltips and menus in an overlay, the IME candidate window, connectors, and dragging all
  place an item away from its control, and the size walk then misses that control.
- **An owner given when every item is created.** It cannot be forgotten, but every control
  constructor would take its parent's item, and a control moved to another parent would need its
  owner changed by hand. Rejected in favor of an owner that defaults to the parent or anchor, which
  follows moves without code.
- **Panicking when an owner drops while it still owns outposts.** It reports a lost outpost at
  once, but a control's fields drop in declaration order, so every control with outposts would have
  to declare them before its own item. Rejected in favor of panicking where a resize
  follows a dropped owner.
- **Detaching the outposts of a dropped owner, or checking for them at the next run.** Both catch
  an outpost that outlived its owner, but an outpost drops with its owner's control, so the
  bookkeeping each needs, a set of outposts per owner or a list of dropped owners, would serve only
  a bug. Rejected in favor of panicking where a dropped owner is followed, at the cost of such an
  outpost staying visible until then.
- **Taking a rule out of its record while `Arrangement::update` runs.** The closure could then touch
  other layout items, but a record would have a state without a rule, and re-entering the same
  arrangement would need its own panic. Rejected, because a closure only needs to set inputs, and
  values it would read belong to measured sizes or anchoring.
- **An exit holder that drops exited controls on a completion event.** The desktop would keep
  exited controls and drop them inside a transaction when a movement as long as the fade completes.
  No control needs its drop inside a transaction, and the holder costs a type, an event, and a
  desktop handler. Rejected in favor of `Movement::release_when_settled`, with the rule that a
  control's `Drop` does not touch the task's animation state.
- **The arrangement tree keeping exited controls until their fade has ended.** The tree would then
  hold controls and know about exits, and a control dropped by a run would drop while the tree is
  borrowed. Rejected in favor of exits outside layout.
- **Fading an exited control under its old parent.** The control would follow its old parent's
  later moves, but the renderer restarts a fade whenever an ancestor's move changes the fading
  location's target, so the control would drop at partial alpha. A client-side fade movement or a
  report from the renderer at a fade's end would avoid that, at the cost of a location every
  control needs, or a protocol from the renderer back to the task. Rejected in favor of fading
  under the space's root.
- **Keeping an exiting control anchored, so `Ungroup`'s header fades on the moved slot.** It keeps
  the earlier behavior, but `exit` would then depend on how an item is placed. Rejected in favor of
  fading where the control was.
- **Hiding an outpost at once when its owner fades out.** It is simpler, but a HUD badge would pop
  away while its instance fades. Making each control fade its own outposts would leave every control
  a step to forget. Rejected in favor of `exit` taking the owner's outposts along.
- **Visibility that follows the owner chain.** An outpost would also hide with a hidden or detached
  owner wherever it is placed, but that needs a visibility flag apart from the location's alpha and
  an update in every run that shows or hides an item. An outpost
  anchored at or below its owner hides with it already, and the remaining case, a camera-space
  outpost of a world-space owner, waits for the deferred anchor. Rejected in favor of `exit`
  taking the outposts along.
- **A size for coordinate spaces.** `Anchor::Space(LocationSpace::Camera)` could carry the window's
  box, but that adds a special case to anchoring and a second way for the window size to enter
  layout. Rejected in favor of `DesktopControl`'s viewport leaf.
- **A `Resize` that holds its snap scope while it lives.** Reading its size alone, such as
  `resizes.take(&item).map(|r| r.size)`, would drop the scope before the size is applied, and
  holding it across the child controls would snap theirs. Rejected in favor of `Resize::apply`.
- **A size sink per layout item instead of pulling sizes.** A closure cannot borrow the control
  that owns the item, so every control would move its size-dependent state into shared cells.
  Rejected in favor of `Resizes` passed to `Control::apply_layout`.
- **Repeating the run and the size walk until nothing changes.** A control could then change its
  measurement when it applies its size, such as a height that follows from the width. How often
  layout repeats would depend on the controls, and it may never settle. Rejected in favor of one run
  and one walk. A height that depends on the width needs a rule that measures with the available
  width, which nothing needs yet.
- **A size that waits on the item's record until its control takes it.** The control then decides
  how long the record's field lasts, so every run needs special cases for a size nobody took, and
  each caller has to remember a check. Rejected in favor of `Resizes`, which last for one walk.
- **A stored table of target boxes.** A read costs a few nanoseconds instead of composing
  along the parent links, but moving an arrangement then rewrites the record of every item below it.
  Rejected, because reads happen only per pointer move or camera framing, while a move-only run
  should touch one location.
- **`Control` + `Control::Scene` with `mount`/`update` state-to-scene diffing (earlier ADR 0052 draft).**
  Rejected. Funneling all changes through one blind `update(&mut scene, size)` forced duplicating
  state in `Scene`, turned one-shot animations (`fade_in`, `Badge::show`) into sticky flags, pushed
  a mounted-versus-unmounted split onto every control, and scaled poorly to complex multi-visual
  controls.
- **`Control` + `Control::Scene` with typed dirty flags (`mount` + `sync`).** Eliminates full
  diffing, but still forces the mounted-versus-unmounted split and sticky event flags onto every
  control. Rejected in favor of single-struct controls with a provided
  `Control::apply_layout`.
- **Reserving a location's id and creating the location at its first placement.** It saves one scene
  change per new item, which makes creating and showing 800 items about 20% faster (measured
  2026-12-22). But the arrangement tree and the lifetime processor then both handle an object that
  is referred to and does not exist yet. Rejected in favor of a location that waits hidden.
- **A generic arrangement tree tagging layout items with `DesktopTarget` and maintaining a reverse
  target index.** Would answer both hit-to-target and target-to-layout-item inside the tree, but
  `tokio::task_local!` cannot be generic over `T`, and `DesktopControl` already has to resolve
  controls for commands and non-target internals (`TitleBar`, `Matrix`). Rejected in favor of
  opaque hit targets that the tree only stores and returns, and `DesktopControl::layout_item_of`.
- **Valueless mark in the arrangement tree plus an external `LayoutItemRef → DesktopTarget` table.**
  Duplicates the lookup outside the tree, and its entries have to be dropped with their items.
  Rejected.
- **`EventRouter<LayoutItemRef>` with `Control::deliver_event` and bubbled actions.** Requires
  solving six bridges upfront in Phase 4 (reporting dropped items to the router, drag-capture
  plane hits, `HostedView` to `InstanceManager` forwarding, hover target resolution, modifier-target
  comparison against keyboard `DesktopTarget`, and subtree removal cleanup) before any sub-control
  outside `DesktopTarget` exists. Rejected in favor of keeping `EventRouter<DesktopTarget>` over
  hit targets and `DesktopControl::layout_item_of`, and deferring control-local pointer dispatch
  until needed.
- **Running layout outside ADR 0043's effect graph ("at the end of a transaction").**
  Running layout last leaves `UpdateDesiredCamera` and `UpdateHover` on the previous layout table
  (empty in `Setup`), while running layout before effects leaves `RefreshMcpIndicators` header text
  changes unlaid. Rejected in favor of a single subject-less `DesktopEffect::Layout` inside
  ADR 0043.
- **Migrating desktop presenters incrementally with `DesktopLayoutState` and the arrangement tree
  coexisting.** Rejected. Coexistence would require bridging two placement tables, two hit testers,
  and two target-tree representations across half-migrated presenters. Phase 3 tests the
  arrangement tree and its layouters in isolation, and the second step of Phase 4 switches the
  desktop over at once.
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
  its own child controls. Because the arrangement tree already keeps all 60–120 Hz hot paths in a
  dense arena and the size walk skips what no run resized, recursive owned structs match hot-path
  performance with far better Rust ergonomics. Rejected.
- **Flat target-keyed `Aggregates` maps for controls.** Keeps `O(1)` hash lookup by target id, but
  prevents composite controls from owning or testing children standalone (P6, P13) and retains
  `ProjectMap` dual-borrow conflicts. Rejected.
- **Non-layout items in a separate placement and hit-test registry outside the arrangement
  tree.** Duplicates location driving, target boxes, and hit-test merging across two
  subsystems. Rejected in favor of anchoring inside the arrangement tree.
- **Transforming one world-space ray per pointer event by `resolved_transform.inverse()`.**
  Loses ~0.1 px precision at deep fractal nesting (`1e-8` scale), as
  [render_geometry.rs](../../renderer/src/render_geometry.rs) notes. Replaced by one ray in camera
  space.
- **Unprojecting each item through its own `(projection * model).inverse()`.** It was built first.
  At scale `1e-8` the `t` of two items in one plane differs by up to 1.6e-8, against 6.1e-10 in
  camera space, and a hit test of 100 items takes 3.2 µs instead of 2.3 µs (measured 2026-12-22).
  Replaced by one ray in camera space.
- **Ordering 3D ray hits by exact float `t` first.** Coplanar layout items compute `t` through
  different transforms, so rounding can let a backdrop beat a coplanar foreground control before
  `hit_layer` or `link_count` breaks the tie. Replaced by counting every hit within
  `COPLANAR_T_EPSILON` of the nearest one as coplanar.
- **Splitting startup into multiple transactions, or ordering `ApplyPlacement` top-down.** Rejected
  for violating P8 and ADR 0043's order independence.
- **Forbidding `Movement`s inside controls, movement groups, or keeping `animate: bool` / `Control::snap()`.**
  Rejected in Phase 1. Snap scopes factor out animation control without restricting custom
  `Movement`s.
- **Detecting first placement in the renderer (from drawn visuals or scene change batch boundaries)
  or in `DesktopLayoutState`, or snapping the first `animate_with` in `massive-motion`.** Rejected
  for breaking hidden first placements into collapsed visors, scene change batch coalescing, or live
  initial animations.
