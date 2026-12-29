# Projects and launchers are arrangements in one arrangement tree, and instances may start nested instances

**Solves:** Every arrangement on the desktop is laid out the same way with exchangeable layout
rules, so camera framing (outside selection), focus, hit testing, and MCP no longer depend on how a
matrix or a visor arranges its children, and an instance can start nested instances.

## Status: proposed

Steps 1 and 2 are implemented ([ADR 0052](archive/0052-controls.md), Phases 3 and 4). Steps 3 to 5
are open.

[ADR 0052](archive/0052-controls.md) replaces this ADR's layout mechanism. Where this ADR names a
layout processor, layout changes, layout events, `LayoutItemHandle`, `Direct` placement,
`HitResult`, `item_path`, `target_at`, or `hit_testable`, ADR 0052's arrangement tree, anchoring,
and hit targets apply instead. Its arrangement layouters keep their per-child inputs themselves,
where this ADR hands stateless layouters per-child metadata, and its `Layouter` signature with
`LayoutScratch` holds. `HostedView` sends `ViewEvent::Resized` itself, where this ADR has the
`Layout` effect send recorded resizes. The shared UI crate that this ADR plans is
`massive-controls`. It holds the arrangement tree. The arrangements, layouters, controls, and steps
of this ADR still hold.

Amended by [ADR 0055](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)
(proposed). The matrix and the visor become child layouters without state, which also decide where an
arrow key goes. What is known about a view is in its `HostedView`, which exists as long as the view.

Amends [ADR 0011](0011-desktop-is-a-fractal-of-projects-in-slots.md), replacing `Aggregates`' flat
presenter maps with a recursive control tree and adding a content-to-slot index on
`RuntimeConfiguration`. Amends
[ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), moving the title bar
inside `InstanceControl` while keeping its click selection on the instance. Amends
[ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md), moving
the key handlers of the desktop, project, and launcher levels to their controls. Amends
[ADR 0022](archive/0022-presenters-own-the-layout-of-their-targets.md), where it describes how the
desktop lays out projects and launchers. Amends
[ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md),
replacing `Measure`, `Place`, `ApplyPlacement`, and `LayoutZoomLevelIndicator` with a single
subject-less `DesktopEffect::Layout`. Amends
[ADR 0045](0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md) in its sections on application
kinds, size and scale, navigation and focus, the layout step, and its consequences. Amends
[ADR 0014](archive/0014-fullscreen-mode-is-per-launcher-content-scaling.md), because Full Screen
Mode now changes the visor layout.

Designed together with [ADR 0052](archive/0052-controls.md) (implemented) and built on
[ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md) (accepted, implemented).
Because ADR 0050 moved structural animations into the renderer, structural locations no longer run
client-side structural-animation movements or report per-cycle animated positions to the desktop
core. How moving connectors obtain live panel and view positions therefore has to be settled in the
Step 4 connector live-position and arc-crossing amendment before Step 4 is built.

## Problems this ADR should solve

P1 to P4 and P11 of the [roadmap](../../ROADMAP.md), together with [ADR 0052](archive/0052-controls.md).

## Context

[ADR 0045](0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md) proposed putting a layout step
between a multi-panel application and the desktop, running in the instance's task. That step would
stack the instance's views into panels, slide the panels, and route and draw connectors between the
views. The desktop would place the panels on the visor's arc and know nothing about connectors.

Today, the desktop lays out its projects and launchers itself. Each presenter implements
`TargetLayout` ([ADR 0022](archive/0022-presenters-own-the-layout-of-their-targets.md)). The
launcher's presenter places the visor's arc
(`launcher_presenter.rs`), and the project's presenter places the matrix (`project_presenter.rs`).
Both read what they need from the desktop through a shared `LayoutContext` (`target_layout.rs`).
`LayoutContext` holds the hierarchy, the configuration, the shared column counts, the default panel
size, the window size, the focused instance, and the title bar metrics.

One tree, `OrderedHierarchy<DesktopTarget>`, serves five jobs at once. It holds the structure of
projects, launchers, instances, and views. It carries the focus, the key path of
[ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md), the
zoom chain, and Esc. Layout measures and places along it. Hit testing and coordinate mapping walk
it. Each presenter's scene location hangs under its parent's location along it.

The idea came up to treat every level of the desktop as an instance with a layout processor between
it and its host. Each project or launcher could then run as its own instance. Three facts weigh
against making every level an instance.

- Several parts of the desktop span every level. The camera zooms relative to the focused target
  ([ADR 0018](archive/0018-zoom-is-a-level-relative-to-the-focused-target.md)). Keys are delivered
  from the top down along the focus path, and outer levels get the first refusal (ADR 0020). The
  selection spans slots
  ([ADR 0025](archive/0025-slots-can-be-selected-beside-the-keyboard-focus.md)), and hit testing
  spans the whole window.
- `MoveSlot` moves a slot into another project's matrix, and `Group` and `Ungroup` move slots into a
  new project or back into its parent
  ([ADR 0011](0011-desktop-is-a-fractal-of-projects-in-slots.md),
  [ADR 0026](archive/0026-grouping-wraps-the-selected-slots-into-a-project-in-place.md)).
- The desktop draws into its own window, and the shell hosts it as its one instance.
  [ADR 0039](archive/0039-the-shell-hosts-one-instance-and-the-desktop-is-that-instance.md) rejected
  letting the desktop draw through a view, because a view has no camera, no native full screen, and
  no background, and the resize-synchronous renderer would be lost.

A gap in ADR 0045 also shaped this decision. A connector between two panels crosses a panel edge on
the arc, and only the desktop knows the arc.

An earlier draft of this ADR replaced `TargetLayout` with a separate "stage tree" of `LayoutStage`
entries kept in sync with the target tree by a `SyncChildren` effect. Two problems in the
[roadmap](../../ROADMAP.md) ruled that draft out.

- **P3 (one source per structure):** Keeping a second tree synchronized by `SyncChildren` copied the
  target tree instead of giving layout one direct source.
- **P11 (a change processor is one thing):** Calling both a tree member and a stream step a "stage"
  overloaded one word. A change processor re-processes a stream of changes on its way to the
  renderer and knows only what flows through it, as the lifetime processor does
  ([ADR 0040](archive/0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md)).
  Layout is not one (P11), so it changes the arrangement tree directly
  ([ADR 0052](archive/0052-controls.md)).

This revision replaces the stage tree with controls defining their own **arrangements**
([ADR 0052](archive/0052-controls.md)) in one task-local **arrangement tree** that controls change
directly.

## Decision

### Terms

The [glossary](../../GLOSSARY.md) defines **target**, **target tree**, **control tree**,
**arrangement**, **arrangement tree**, **layouter**, **arrangement layouter**, **layout item**,
**layout run**, **settled transform**, **change processor**, **control**, **structural change**,
and **structural location**. This ADR also uses the terms below.

- The **desktop core** is the part of the desktop outside the controls and layouters. It holds the
  camera, the focus, the selection, the configuration aggregate with its persistence, and MCP.
- An instance may **start nested instances**. It is their **parent instance**, and they are its
  **nested instances**. The parent instance does not host them. It owns their lifetime and decides
  where they appear.
- A **panel** is one unit of a visor. It holds a title bar and a vertical stack of one or more views
  of one instance.
- A view's **layout metadata** is what the view declares about its place. It consists of a panel
  index, a stack index, the view's ports, and its outgoing connectors.
- A **stack gap** is the space between two views stacked in a panel. A **panel margin** is the space
  beside a panel's views, on its left or its right. A **connector lane** is the room that one
  connector takes up where it passes through a stack gap or a panel margin.
- A **connector route** is the path drawn for one connector, from its source end to its target end
  ([visor panels 07](../visor-panels/07-connector-routing.md)). Its **route topology** says which
  stack gap or which way around a stack it takes in every panel it passes, and which connector lane
  it uses. The route topology needs no positions. Its **route geometry** is the exact lines and
  arcs, computed from the route topology and the current positions of ports, views, and panels.

### Layout is an in-task change processor over layout changes

[ADR 0052](archive/0052-controls.md) replaces this section. Controls change the task-local arrangement tree
directly through layout item handles, and a layout run lays it out in the transaction that
changed it, so there
is no layout processor, no layout change queue, and no captured animation mode. What this section
says about where layout runs, its effect rank, and its reads still holds.

- One **layout processor** (`LayoutProcessor`) runs inside the desktop's UI task. It starts in a
  desktop-agnostic module inside `massive-desktop` (with zero desktop imports) and extracts into a
  shared UI crate once an application outside the desktop builds controls inside its own view. It
  cannot sit downstream in the shell or renderer, because the desktop's camera
  ([ADR 0050](archive/0050-structural-animations-run-in-the-renderer.md)), 3D ray hit testing, IME
  coordinate mapping, `TitleBar` text fitting, and `HostedView`'s `ViewEvent::Resized` all need
  settled placements synchronously before an animation cycle submits.
- Controls communicate with the layout processor exclusively through **layout changes**
  (`LayoutChange`), collected in a dedicated task-local queue separate from `SceneChange`. Each
  `LayoutChange` captures `task_context::animation_mode()` at queue time, matching
  `TaskMovement::modify`. A layout item with a queued change uses that captured mode, while a layout
  item that moves only as a consequence of another layout item's change uses the task's current
  `AnimationMode` when `process` runs. On animation cycles with no layout changes, such as pure
  application output or steady-state animations, the layout processor checks an empty queue and
  never scans or copies `Visual` scene changes.
- Every arranged or directly placed entity ([ADR 0052](archive/0052-controls.md)) is a **layout item**
  owned by a non-`Clone` `LayoutItemHandle` whose dense `u32` `Id<LayoutItem>` is its structural
  identity. Creating, updating, exiting, or dropping the handle emits a `LayoutChange`.
- The parent arrangement's child list (`LayoutItemChange::Children`) is the sole source of
  arrangement edges. `PlacementMode::Arranged` carries no parent field, and
  `LayoutItemChange::Children` stays separate from `LayoutItemChange::Inputs` so input-only updates
  never re-send child lists.
- The layout processor is non-generic and knows only what flows through its `LayoutChange` queue. It
  never reads `Aggregates`, `DesktopTarget`, `RuntimeConfiguration`, or `LayoutContext`.
- Internally, the layout processor stores layout items, parent links, child lists, measurements,
  placements, settled 3D transforms, and scene handles in dense `Vec`s indexed by `Id<LayoutItem>`,
  matching the data layout of the lifetime processor and the renderer's scene tables.
- Inside the desktop, the layout processor runs at a single subject-less `DesktopEffect::Layout`
  rank in [ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md)'s
  effect graph, replacing `Measure`, `Place`, `ApplyPlacement`, and `LayoutZoomLevelIndicator`
  ([effects.rs](../../desktop/src/desktop_system/effects.rs)).
  - `Layout` declares `reads: &[RefreshColumnCount, RefreshMcpIndicators]`, so column count updates
    and MCP header text changes always finish before layout runs and mark `Layout` automatically.
    `ShowZoomLevel` is not in `Layout`'s reads because `Badge::show` changes neither size nor
    position (`zoom_level_indicator.rs`). Any pending `LayoutChange` emitted during a transaction's
    changes also marks `DesktopEffect::Layout` before effects run.
  - `UpdateDesiredCamera` and `UpdateHover` declare `reads: &[Layout]`, preserving ADR 0043's
    automatic marking so both re-run right after layout, including in the `Setup` transaction.
    `RefreshColumnCount` remains in `DesktopEffect` because configuration planning and selection
    read `SharedColumnCounts` before layout runs.
  - When `DesktopEffect::Layout` runs, it lays out once per transaction
    ([ADR 0052](archive/0052-controls.md)). It calls `LayoutProcessor::process`, which drains the pending
    `LayoutChange` queue into its dense arrangement tree, runs incremental 3D (`RANK = 3`) bottom-up
    `measure` and top-down `place` passes on affected arrangements, and in that same top-down pass:
    - Updates the settled 3D transform, size, visibility, clip volume, and coordinate space of every
      changed layout item in its dense table. Camera framing, hover, hit testing, and IME coordinate
      mapping read directly from this table.
    - Emits `Transform`, `Location`, and `LocationTransition` `SceneChange`s directly into the
      task's scene change queue, honoring each layout item's resolved `AnimationMode`. Showing each
      layout item's `Location` top-down at its first placement removes
      `TransitionKind::AnimateFrom` ([ADR 0052](archive/0052-controls.md)).
    - Records only newly placed or resized layout items into a compact `LayoutEvents` buffer
      together with ancestor `changed_children_of` markers. When `!events.is_empty()`,
      `DesktopControl::apply_layout(&events)` walks only affected subtrees, converts integer
      `MeasuredLayout<3>` sizes to `Size3`, and invokes `Control::set_size`. On move-only layout
      passes where no size changed, such as expanding or collapsing a visor, `LayoutEvents` is empty
      and no size callbacks run. Pure arrangements never receive size callbacks.
  - After the run, the `Layout` effect sends any `ViewEvent::Resized` events recorded
    by `HostedView` through `InstanceManager`
    (`layout_effects.rs`).

### Projects and launchers are composite controls defining arrangements, not instances

- Every visual level of the desktop is a **control** ([ADR 0052](archive/0052-controls.md)) that defines
  its own arrangements and owns its child controls recursively.
  - `DesktopControl` owns its root arrangement, its root `ProjectControl`, its camera-space `Badge`
    (`Direct`), and its `HoverOutline` (no layout item, because it moves from target to target in
    its own client-side movement).
  - `ProjectControl` owns a `VStack` arrangement over its `TitleBar` control and its `Matrix`
    arrangement, and owns its child slot controls (`LauncherControl` and nested `ProjectControl`s).
  - `LauncherControl` owns a `Layered` arrangement (configured with `LayerSizing::PrimaryChild(0)`
    so the launcher always measures one slot extent from `LauncherFace`) over its clickable
    `LauncherFace` control and its `Visor` arrangement, owns its `InstanceControl`s, and owns its
    connector overlay in Step 4. In Step 2, an `InstanceControl` is a `VStack` arrangement over a
    `TitleBar` control and one `HostedView` control. `StartInstance` creates it immediately,
    reserving the space of the view with its `TitleBar` visible showing the launcher's title before
    `CreateView` arrives.
  - From Step 3 on, `InstanceControl` owns one `PanelControl` per panel, each with a title bar and
    its views. An instance then has several outermost layout items, so `InstanceControl` can no
    longer implement `Control`, which names one. It forwards `apply_layout` to its panels.
- Neither projects nor launchers are instances. Everything runs in the desktop's task, and one
  layout processor pass measures and places every arrangement in one animation cycle.
- `MoveSlot`, `Group`, and `Ungroup` move slot controls between `ProjectControl`s and update the
  source and destination matrices' child lists via `LayoutItemChange::Children`. No running
  instance changes its task or parent.
- The shell still hosts the desktop as its one instance, and no layout processor sits between them.
  [ADR 0039](archive/0039-the-shell-hosts-one-instance-and-the-desktop-is-that-instance.md) is
  unchanged. The desktop owns the only camera, and everything below it is framed by that camera.

### One source per structure, no `SyncChildren`, and derived `DesktopTopology`

- `DesktopTarget` and `FocusableTarget` collapse into one 5-variant enum naming addressable targets
  only: `Desktop`, `Project(ProjectId)`, `Launcher(LaunchProfileId)`, `Instance(InstanceId)`, and
  `View(InstanceId, ViewId)`. `ProjectPart`, `InstancePart`, `OrderedHierarchy<DesktopTarget>`,
  `TopologyChange`, and `reparenting.rs` are deleted. Internal layout parts (`Header`, `Matrix`,
  `TitleBar`) live inside their owning controls and leave the target tree.
- `DesktopTopology<'a>` becomes a zero-storage borrowed view over `(&'a RuntimeConfiguration,
  &'a InstanceStore)`, where `InstanceStore` holds `Map<InstanceId, InstanceState>`,
  `Map<LaunchProfileId, Vec<InstanceId>>`, and per-launcher `center_visor_instance` (so focus on
  re-entry reads desktop-core state,
  [ADR 0045](0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md#L96-L98)). `DesktopTopology`
  answers every parent, child, ancestor, and depth query needed by focus, navigation, the key path
  (ADR 0020), the zoom chain, Esc, and MCP without keeping a duplicate hierarchy copy.
- `RuntimeConfiguration` maintains an O(1) content-to-slot reverse index (`slot_of_content` in
  [runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs)), and
  `InstanceState` stores its `launcher: LaunchProfileId`. Startup keeps the command replay and
  `RuntimeConfiguration`'s duplicate-id tolerance
  (`assign_slot` in
  [runtime_configuration.rs](../../desktop/src/projects/runtime_configuration.rs)).
  Planning's two liveness checks
  (`plan_root_creation` and `plan_assign_slot` in
  [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs)) ask
  `DesktopControl` whether a control for the target exists. A debug check at the end of every
  transaction verifies that the control tree and the derived topology match in both directions (ADR
  0052).
- The **arrangement tree** lives inside `LayoutProcessor` and is built directly from the
  `LayoutItemHandle`s owned by the recursive **control tree** (`DesktopControl`).
- Every structural change mutates domain state (`RuntimeConfiguration` or `InstanceStore`) and
  `DesktopControl` together in one handler, emitting the matching `LayoutChange`s directly. There is
  no `SyncChildren` effect and no step that copies one tree into the other.
- **Pointer hits and target mapping stay in `DesktopControl`, keeping `EventRouter<DesktopTarget>`
  unchanged:**
  - `LayoutProcessor` stays non-generic and geometry-only. It exposes `hit_test(geometry,
    screen_pos)` returning `Option<HitResult>` (`item: Id<LayoutItem>`, `local_pos: Vector3`),
    `hit_test_plane(geometry, screen_pos, item)` for drag capture and the desktop-plane fallback,
    `item_path(item, &mut path)` filling the ancestor path from root to hit layout item from its
    dense parent links, and `settled_box(item)`.
  - `DesktopControl` owns both desktop-target mappings (not on the generic `Control` trait, so
    `TitleBar`, `LauncherFace`, `HostedView`, and `Badge` never know `DesktopTarget` exists).
    `DesktopControl::target_at(&path)` walks the 3 to 6 layout item ids from root to hit control to
    produce the `DesktopTarget`. `DesktopControl::layout_item_of(&target, config, instances)` uses
    the content-to-slot index and `InstanceState::launcher` to resolve a target to its
    `Id<LayoutItem>` (and the same path resolves non-target internals such as `TitleBar` for camera
    framing and `Matrix` for selection bounds).
  - `EventRouter<DesktopTarget>` therefore stays unchanged across drag-capture plane hits, hover
    outlines, modifier forwarding, subtree removal cleanup, `HostedView` forwarding, and
    `LauncherFace` clicks. `Control` needs no `deliver_event`, `handle_event`, or `Action` until a
    control handles its own pointer input.
  - Every control's anchoring layout item is hit-testable by default. Only internal arrangements
    `Matrix` and `Visor` set `hit_testable = false`, preserving empty-matrix clicks selecting the
    project ([ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md)) and the
    desktop-plane fallback ([hit_tester.rs](../../desktop/src/hit_tester.rs)).
- **Key handling:** Each level keeps its own key handler
  ([ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md)). The
  handlers of the desktop, project, launcher, and instance levels move from the presenters to
  `DesktopControl`, `ProjectControl`, `LauncherControl`, and `InstanceControl`.
- **Per-instance state lives in `InstanceState`:** `launcher`, `pacing`, `parameters`,
  `full_screen`, `nested_instances`, and `parent_instance` live in `InstanceState` inside
  `InstanceStore`, keyed by `InstanceId`.
- **What is known about a view lives in its `HostedView`:** its title, cursor, IME area, and held
  keys ([ADR 0055](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)). Every view
  gets a `HostedView` as soon as it exists, so its application can change or destroy it before it
  has panel and stack indices.
- Where layout structure differs from the logical target hierarchy, the owning control maps it
  directly:
  - `LauncherControl`'s `Visor` arrangement holds panels rather than instances from Step 3 on.
  - A nested instance's panels are placed into its parent instance's launcher visor by
    `LauncherControl`.
  - The `HostedView` of a non-primary view that has not yet been given panel and stack indices is
    held by its `InstanceControl` and is not in the layout, so it cannot be hit and focus navigation
    skips it.

### Pure, stateless, single-pass `Layouter`s with pre-measure structural inputs

- Every arrangement uses a pure, stateless 3D `Layouter` trait (`RANK = 3`, `MeasuredLayout<3>`,
  `Placement<Transform, 3>`). A layouter turns its inputs and its children's measured sizes into its
  own measured size and its children's placements in a single bottom-up measure and top-down place
  pass. Each layouter value carries its own typed structural inputs and per-child metadata aligned
  with the arrangement's child list `Vec<Id<LayoutItem>>` (for example, sparse `SlotPosition`s in
  `Matrix` and per-panel focus and lane data in `Visor`).

```rust
pub trait Layouter: fmt::Debug + Send {
    fn measure(&self, children: &[MeasuredLayout<3>]) -> MeasuredLayout<3>;
    fn place(&self, children: ChildPlacement<'_, Transform, 3>);
}
```

- A layouter is not incremental inside one arrangement. It recomputes its arrangement's children in
  full, and the layout processor skips any arrangement whose layouter inputs and child measurements
  did not change. Between arrangements, the layout processor stays incremental. Measuring an
  arrangement marks its parent only when its measured size changed.
- Cross-arrangement values that depend on structure rather than measured sizes are derived outside
  the layouters and pushed as plain inputs before layout runs:
  - **Shared column count ([ADR 0035](archive/0035-sibling-projects-share-a-column-count.md)):**
    `SharedColumnCounts` and `DesktopEffect::RefreshColumnCount(ProjectId)` stay because
    [configuration_planning.rs](../../desktop/src/desktop_system/configuration_planning.rs) and
    [selection.rs](../../desktop/src/desktop_system/selection.rs) read shared column counts before
    layout runs. `RefreshColumnCount` updates `SharedColumnCounts` and pushes the updated
    `shared_column_count` input into each affected `ProjectControl`'s `Matrix` layouter.
  - **Selection grid geometry:** Selection is a matrix concept spanning unassigned slots
    ([ADR 0025](archive/0025-slots-can-be-selected-beside-the-keyboard-focus.md)). The selection
    outline and selection camera
    ([presentation.rs](../../desktop/src/desktop_system/presentation.rs)) compute the 3D bounds of
    a selected slot rectangle using a pure helper `matrix_area_box(matrix_inputs,
    matrix_measured_size, child_sizes, matrix_settled_box, rect) -> TransformedBox` shared with the
    `Matrix` layouter
    (`matrix_layout.rs`), replacing `LayoutContext` and `DesktopTarget::matrix` reads.
  - **Shared project scale
    ([ADR 0015](archive/0015-nested-projects-share-a-width-derived-presentation-scale.md),
    [ADR 0023](archive/0023-matrix-slots-share-one-slot-extent-and-center-their-content.md)):**
    `Matrix` computes the shared scale in one pass directly from its direct children's measured
    sizes and the slot extent.
  - **Connector lanes, center visor view, and remembered views:** `InstanceStore` holds each
    launcher's `center_visor_instance` and pushes it into `LauncherControl` when `layout_focus`
    changes. `LauncherControl` updates each panel's `remembered_view` and title bar, and pushes the
    focus state into its `Visor` layouter input. When panels, views, ports, or connectors change in
    Step 4, `LauncherControl` calls the connector overlay's pure route-topology function and pushes
    the resulting connector lane counts into its `Visor` layouter input.
  - **Environment inputs (`window_size`, `default_view_size`):** Controls push them directly into
    the arrangements that read them (`Matrix`, `Visor`, full-screen `InstanceControl`, and `Badge`
    inside the non-animating resize transaction). `LayoutContext` goes away. ADR 0052 narrows this
    for values that change every frame, such as `window_size` during a live resize. They reach
    layout only as a measured size or a placement, never as a layouter input.
- The `Layouter` trait and reusable 3D layout primitives (`VStack`, `HStack`, and `Layered` with
  `LayerSizing::{ MaxOfChildren, PrimaryChild(usize) }`) live in `massive-layout`.
  Desktop-specific layouters (`Matrix`, `Visor`) live in `massive-desktop`.
- Layout metadata types live in `massive-applications`, because applications declare them. They are
  plain data, so they cross the process boundary when an instance runs out of process (P5).
  `massive-applications` gains no dependency on `massive-layout`. Applications send only plain
  layout metadata to the desktop visor and never bring a visor layouter to the desktop. Once
  `LayoutProcessor` extracts from `massive-desktop` into a shared UI crate, an application that
  builds controls inside its own view can run one inside its own UI task.

### Every instance contributes panels to its launcher's visor

- An application is no longer either multi-instance or multi-panel. That fixed property of ADR 0045
  is removed. A launcher runs any number of instances of any application, and Cmd+T and Shift+Cmd+T
  always start another one.
- The indices of the layout metadata count within the view's instance, so panel 0 of one instance
  and panel 0 of another are different panels.
- `StartInstance` immediately creates the `InstanceControl` on the launcher's visor before
  `CreateView` arrives, reserving the space of its view with its `TitleBar` visible showing the
  launcher's title, and coming out of the instance it was started from (`LayoutItem::enter_from`).
  `StartInstance` passes no instance scale, because the `Visor` layouter computes each instance's
  scale at place time. Focus camera framing and title bar metrics (`instance_camera` in
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs)) therefore exist
  as soon as the instance starts. An instance with one view declares nothing. Its primary view
  attaches to its panel when `CreateView` arrives, so the applications that run today do not change.
  Any other view stays unplaced until its instance gives it indices.
- In Step 2, each instance has one `InstanceControl` laid out as a `VStack` over its `TitleBar` and
  its single `HostedView`, keeping today's instance background (ADR 0041 replaces it per view in
  Step 3). Which panel holds an instance's primary view, what stands for an `Instance` target with
  several panels, how a collapsed visor behaves across multiple panels, and whether Step 3 adds a
  dedicated panel layouter are deferred to Step 3 (see Open questions).
- From Step 3 on, panels are the `Visor` arrangement's direct children. Each `PanelControl` is
  identified by its instance and its panel index. If the application changes a view's panel index in
  Step 3, `LauncherControl` moves the `HostedView` to the destination panel and removes any emptied
  panel.
- One `Visor` layouter lays out the whole arc. It joins the panels of all instances of the launcher,
  one group of panels per instance, in the order of the instances and without gaps.
- The `Visor` layouter takes over what ADR 0045 gave to the layout step in the instance, apart from
  the connectors. It places each panel on the 3D arc, slides each panel so its remembered view sits
  on the center line, computes and applies each instance's scale, and applies the hidden depth
  baseline (`transform.with_z(0.0)`) to invisible visor children directly. All of this runs in the
  desktop's task in one animation cycle, so sliding starts together with centering the arc by
  construction.
- The layout focus names a view rather than an instance in Step 3. Today's layout focus names an
  instance (`LayoutInputs::focused_instance`), which cannot carry the remembered views or the center
  visor view.
- Each `PanelControl` has its own `TitleBar` showing the title of the panel's remembered view (or
  the launcher's title before a view arrives). Clicking the `TitleBar` selects the instance,
  preserving [ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md), because
  `PanelControl::target_at` maps hits on `TitleBar` to `DesktopTarget::Instance(id)`. Future
  interactive child controls placed on a `TitleBar` (such as buttons or an editable title control
  for P14) have their own layout items reachable through the same `item_path`.
- The camera frames a launcher and its instances by the settled 3D placements of their panels and
  title bars in `LayoutProcessor`.
  [zoom_geometry.rs](../../desktop/src/desktop_system/navigation/zoom_geometry.rs) reads settled
  placements through `DesktopControl` and `LayoutProcessor` and stops reading
  `DesktopTarget::title_bar` or `DesktopTarget::matrix`.

### One scale per instance

- All panels of an instance share its **instance scale**, computed by the `Visor` layouter at place
  time. The instance scale is the largest scale, at most 1, at which the panel of the instance's
  primary view, with its title bar, fits the slot. This generalizes today's `fullscreen_scale` rule
  ([fullscreen.rs](../../desktop/src/desktop_system/fullscreen.rs),
  `instance_presenter.rs`) and adds the `at most 1` cap so smaller primary views are never enlarged.
- At the Focus zoom level, the camera comes close enough to cancel the instance scale, so the
  focused instance's panels are shown 1:1 on screen.
- Full Screen Mode enlarges the primary view
  ([ADR 0014](archive/0014-fullscreen-mode-is-per-launcher-content-scaling.md)), so it shrinks all
  panels of that instance. Full Screen Mode therefore changes the visor layout, which ADR 0014
  excluded. Title bars keep their regular size, as
  [ADR 0019](archive/0019-instance-title-bar-is-part-of-the-instance-extent.md) requires.
- Every current application has one view, so its one panel keeps today's scaling whenever the window
  is at least as large as a default panel, while windows smaller than a default panel are no longer
  enlarged above 1.

### Connectors between views

- A connector joins two views of the same instance. Connectors into other instances are a follow-up.
- A connector is declared on its source view. Its source end names an optional port of that view.
  Its target end names the target view by its `ViewId`, and optionally one of that view's ports.
- A port belongs to a view. Its name is unique within that view, and its rect is in the view's own
  coordinates.
- A connector stays hidden until both of its ends resolve. An end does not resolve while its view
  does not exist or has no placement, or while the named port is not declared yet.
- Each `LauncherControl` owns a connector overlay drawn above its `Visor` arrangement. It sees every
  panel of the visor, so a route also avoids the views of other instances on the same arc.
- When panels, views, ports, or connectors change, `LauncherControl` calls the connector overlay's
  pure route-topology function and pushes the resulting connector lane counts for each stack gap and
  panel margin into its `Visor` layouter input before layout runs.
- The route topology changes when connectors, views, or panels are added or removed, when a panel
  index changes, and when a nested instance's group moves. It does not change while panels slide, so
  the connector lanes stay the same then.
- Connectors that leave a remembered view are emphasized. A route fades with the views it connects.
- **Prerequisite before Step 4 (Connectors):** Because ADR 0050 runs structural animations in the
  renderer, settled placements in the layout processor do not track live per-cycle animated panel
  positions. Before Step 4 is implemented, record the Step 4 connector live-position and
  arc-crossing amendment deciding how moving connectors obtain live panel and view positions—either
  evaluating route geometry in the renderer bound to live `Location`s, mirroring a `SceneState` for
  connector subtrees, or fading connectors during structural moves—together with how a connector
  crosses a panel edge on the arc.

### An instance may start nested instances

- An application declares as a fixed property whether it starts nested instances. The property sits
  next to its draw target. The desktop refuses a start request from an application that does not
  declare it. This check lives in [security.rs](../../desktop/src/security.rs), because it limits
  what an instance may make the desktop do, and an instance may later run out of process.
- The parent instance asks for a nested instance through its `InstanceContext`. This API and the
  property live in `massive-applications`. The registry of applications, the start of the instance,
  and the checks stay with the desktop.
- A nested instance must be an application that the desktop's registry knows. It inherits its parent
  instance's MCP root
  ([ADR 0036](archive/0036-an-mcp-root-exposes-a-project-subtree-to-agents.md)), so it can reach no
  more than its parent can.
- In the target tree, a nested instance hangs under the launcher of its parent instance. Its parent
  instance is an attribute, not an edge. The parent instance is therefore not on the nested
  instance's key path, and Cmd+W, Cmd+T, and Cmd+Esc act on the nested instance itself. Its own role
  as a primary or an assistant instance decides which Full Screen Mode applies to it.
- The desktop knows every nested instance. Its views are ordinary targets for focus, hit testing,
  and MCP. `desktop_describe` lists a nested instance under its parent instance.
- A nested instance does not know that it is nested. It creates its views, declares their layout
  metadata, and draws straight to the renderer, like every other instance.
- A nested instance's panels join its parent instance's visor as one group. The parent instance
  names after which of its own panels that group goes. It names the place in the start request and
  may change it later. Without a place, the group follows the parent's group.
- The parent instance owns the lifetime of its nested instances. It can stop one. When the parent
  instance ends, the desktop ends its nested instances. When a nested instance ends, its parent
  instance receives an event.
- The shell runs an application that starts nested instances. It answers every start request with an
  error, so such an application still runs on its own and decides how to do without its nested
  instances.

### The work proceeds in steps (joint rollout with ADR 0052)

1. Build `Layouter`, the arrangement tree, and the `Control` core in 3D (`RANK = 3`) with unit tests
   ([ADR 0052](archive/0052-controls.md), Phase 3). Land a target-based test query facade on today's
   code ahead of Step 2 so behavioral system tests decouple from internal fields before the switch.
2. Switch the desktop over in the two steps of [ADR 0052](archive/0052-controls.md), Phase 4: first its
   state and ownership, then its layout and hit testing. Convert desktop presenters into recursive
   controls (`DesktopControl`, `ProjectControl`, `LauncherControl`, `InstanceControl`, `TitleBar`,
   `LauncherFace`, `HostedView`, `Badge`, `HoverOutline`) with pure `Matrix` and `Visor` layouters,
   replace `OrderedHierarchy<DesktopTarget>` and `TopologyChange` with derived
   `DesktopTopology<'a>`, keep `EventRouter<DesktopTarget>` over the hit targets of the arrangement
   tree and `DesktopControl::layout_item_of`, replace `Measure`/`Place`/
   `ApplyPlacement`/`LayoutZoomLevelIndicator` with `DesktopEffect::Layout` (keeping
   `RefreshColumnCount`), push `window_size` from today's `DesktopChange::WindowResized` (handled in
   [command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs)), keep today's
   instance background, remove `LayoutContext`, `TargetLayout`, and `StructuralLocation`, and delete
   `TransitionKind::AnimateFrom`. Today's behavioral desktop system tests guard this step (about 70
   test sites that currently reach into deleted internals migrate to the query facade, and the
   pinned test `a_view_selects_itself_while_a_title_bar_selects_its_instance` in
   [target.rs](../../desktop/src/desktop_system/target.rs) becomes a test of the hit targets
   `InstanceControl` sets).
3. Add view layout metadata (`panel_index`, `stack_index`, ports, connectors) in
   `massive-applications`, replace the single `ViewHost::view_parent`
   ([instance_context.rs](../../applications/src/instance_context.rs)) with per-view desktop-owned
   parent locations so an instance's views can live in different `PanelControl`s, replace the
   instance background per view per
   [ADR 0041](0041-a-view-requests-its-background-and-the-desktop-draws-it.md), settle the
   deferred multi-panel questions below, and support multiple `HostedView`s per `PanelControl` and
   multiple panels per instance on the `Visor` layouter.
4. Settle the Step 4 connector live-position and arc-crossing amendment, then implement the
   connector overlay and renderer connector shapes.
5. Implement nested instances last, adding the `application` field to `StartInstance`
   ([commands.rs](../../desktop/src/desktop_system/commands.rs)) and
   updating both security documents (`massive/docs/security.md` and the client's `docs/security.md`)
   in the same change.

## Considered options

- **A stage tree copied from the target tree by `SyncChildren`.** This was the first version of this
  ADR. It kept a duplicate layout tree synchronized by an effect (violating P3), overloaded "stage"
  between tree entries and change processors (violating P11), and separated enclosing stages from
  leaf controls (violating P6 and P13). Rejected.
- **Keeping `OrderedHierarchy<DesktopTarget>` updated alongside `DesktopControl`.** Every query of
  `DesktopTopology` derives directly from `RuntimeConfiguration` and `InstanceStore`, so maintaining
  a second hierarchy copy duplicates structural state and violates P3's one source per structure.
  Rejected.
- **Migrating presenters incrementally with `DesktopLayoutState` (today's layout state table in
  `layout_state.rs`) and the arrangement tree coexisting.** An earlier version of this ADR rejected
  switching over at once. Coexistence would require bridging placements, hit testing, and two
  target-tree representations across half-migrated presenters. Because the arrangement tree and all
  reusable layouters are verified by unit tests in Step 1, Step 2 switches layout and hit testing
  over at once, guarded by the full behavioral system test suite. Rejected.
- **A layout processor downstream of the desktop task (in the shell or renderer, beside the lifetime
  processor).** Rejected. The desktop task must read settled placements synchronously for camera
  framing (ADR 0050), 3D ray hit testing, IME coordinate mapping, `TitleBar` text fitting, and
  `HostedView`'s `ViewEvent::Resized`.
- **A pure `LayoutChange → PlacementChange` processor that leaves `StructuralLocation` on controls.**
  Rejected. It requires dispatching placement callbacks into scattered control structs and pure
  arrangements on every move-only layout pass (such as visor expand/collapse) and keeping a second
  settled-transform index for hit testing, whereas a scene-driving layout processor updates settled
  transforms and emits `SceneChange`s in one dense L1-hot pass with zero callbacks on moves.
- **Multi-pass bidirectional `Layouter` protocol inside the layout processor ("two sides").**
  Arrangements would emit typed upward outputs (`own_columns`, `panel_structure`,
  `center_visor_instance`) and receive downward settled inputs (`shared_column_count`,
  `connector_lanes`), iterating until convergence. Rejected. Every cross-level value in P1–P4
  depends on structure rather than measured sizes, and the owning composite controls
  (`ProjectControl`, `LauncherControl`), `InstanceStore`, and `RefreshColumnCount` can push those
  plain inputs before layout runs, keeping every `Layouter` stateless and single-pass.
- **The instance scale depends on the panel count.** An instance with one panel would scale to fit,
  and an instance with several panels would show at 1:1 while expanded. That would make an instance
  change scale the moment it opens a second panel. Rejected.
- **Every expanded panel at 1:1.** A full-screen instance would cover its neighboring slots at the
  Slot, Row, and Project zoom levels, which ADR 0045 rejected. Rejected.
- **An instance per project or per launcher.** Every level would be isolated and could later run out
  of process, but every animation cycle and top-down key delivery would cross extra message hops,
  placements could lag a cycle, and `MoveSlot`, `Group`, and `Ungroup` would move running instances
  across parents. Rejected.
- **A window layer in the shell, with the desktop drawing into views.** This is the option ADR 0039
  rejected, and a camera inside another camera would need a design of its own. Rejected.
- **One tree with exceptions for each role.** Panels, connectors, and nested instances would become
  special cases in focus, layout, and hit testing, growing with every new arrangement. Rejected.
- **An arrangement per instance placing its panels on its part of the arc.** A nested instance's
  group placed between its parent's panels would split the parent's part of the arc, and scaling an
  instance location would distort the arc's radius in its coordinates. Rejected.
- **One generic box-layout solver for the whole tree.** An arc, vertical sliding along the center
  line, and connector lanes do not fit one generic box solver, and ADR 0022 moved away from one
  central algorithm. Rejected.
- **Generic area-query interface on arrangements for selection (P2).** Selection is inherently a
  matrix rectangle of slots including unassigned ones (ADR 0025), so a generic area query would add
  an abstraction for a single caller that still passes a matrix `SlotRect`. Rejected in favor of
  narrowing P2 and sharing pure `matrix_area_box`.
- **Connectors into other instances now.** Nothing uses them before nested instances exist, and
  trust rules across launchers are not settled. Deferred to a follow-up.
- **Any instance may start nested instances without declaring it.** That would widen the trust model
  beyond what [security.md](../security.md) covers. Rejected.
- **A nested instance hidden behind its parent, or placed under its parent in the target tree.**
  Hiding it adds hops to every key and animation cycle and breaks MCP enforcement. Placing it under
  its parent in the target tree lets the parent intercept Cmd+W and Cmd+T (ADR 0020). Rejected.
- **The parent instance forwards the nested instance's scene content.** Every nesting level would
  add a hop to every animation cycle, endangering the performance bar of the
  [out-of-process plan](../out-of-process-applications-plan.md). Rejected.
- **The shell refuses an application that starts nested instances, or runs nested instances in extra
  windows.** Answering start requests with an error lets the application still run standalone under
  the shell without duplicating instance hosting, security checks, or MCP root rules. Rejected.
- **A separate channel for layout metadata and requests to the parent.** Layout metadata must take
  effect in the same animation cycle as the scene changes it positions, so a second channel would
  need sequence numbers or fences to restore the order of the one channel. Rejected.

## Consequences

- The presenters' `TargetLayout` of ADR 0022, `LayoutContext`, `OrderedHierarchy<DesktopTarget>`,
  `TopologyChange`, `ProjectPart`, and `InstancePart` go away, replaced by pure 3D `Layouter`s, the
  in-task `LayoutProcessor`, derived `DesktopTopology<'a>`, and recursive desktop controls.
- `DesktopEffect` drops `Measure`, `Place`, `ApplyPlacement`, and `LayoutZoomLevelIndicator`, adds
  `Layout`, and keeps `RefreshColumnCount` (amending ADR 0043).
- ADR 0045 changes in several sections. Its two kinds of applications are gone. Its two ways of
  scaling become the one instance scale. Its layout step in the instance moves into the desktop's
  `LauncherControl`, `Visor` layouter, and connector overlay, and connector and port metadata cross
  into the desktop.
- ADR 0045's open questions get answers. Full Screen Mode shrinks every panel of its instance. A
  view without indices stays unplaced, except the primary view, which attaches to the primary panel
  by default. The shape of connector arc crossings stays open until Step 4.
- ADR 0014 no longer holds where it says that Full Screen Mode never changes the visor layout.
- Connector routing runs in the desktop's task, so a large connector graph could slow the desktop
  and not only one instance. Route topology runs only when panel structure changes, and route
  geometry runs while panels move. Both costs are measured before they are optimized.
- The visor panels documents [03](../visor-panels/03-panels-on-the-visor.md),
  [05](../visor-panels/05-layout-stage.md), [06](../visor-panels/06-visor-layouter.md),
  [07](../visor-panels/07-connector-routing.md), and
  [08](../visor-panels/08-animation-and-drawing.md) hold the detailed visor and connector design
  notes, though their stage-tree and client-side placement-movement decisions as well as their
  "stage" terminology are superseded by this ADR, ADR 0050, and ADR 0052.
- The renderer needs the connector shapes of visor panels document
  [02](../visor-panels/02-connector-shapes.md).
- Both security documents change when nested instances land. They gain the declared property, the
  check that only a declaring application may start nested instances, and the rule that a nested
  instance inherits its parent's MCP root.
- `desktop_describe` lists nested instances under their parent instance.
- The glossary defines **control tree**, **arrangement**, **arrangement tree**, **layouter**,
  **arrangement layouter**, **layout item**, **layout run**, **settled transform**, and **control**,
  and gains the panel, connector, and nested-instance terms as those
  steps land. Layout focus is redefined to name a view in Step 3.

## Follow-ups

- Connectors into other instances. `ViewId` is a random UUID
  ([lib.rs](../../applications/src/lib.rs)), so a view id is unique across the whole desktop. Which
  view ids an instance may name and how it learns them remain open.
- Moving the desktop's camera and top-level command orchestration into controls to complete P13.

## Open questions

- **Before Step 3:** Which panel holds an instance's primary view when an instance has several
  panels.
- **Before Step 3:** What stands for an `Instance` target (bounds, hover outline, and camera
  framing) when an instance has several panels.
- **Before Step 3:** How a collapsed visor behaves when an instance's center visor view and primary
  view sit in different panels, and whether Step 3 introduces a dedicated panel layouter for
  multi-view panels.
- **Before Step 4:** How a connector obtains live animated panel and view positions under ADR 0050,
  and how a connector crosses from one panel to the next on the arc.
- How a visor gets rows so a parent instance can place nested instances below its own panels when
  panels have arbitrary heights.
- Whether connectors may later join views of different launchers, and which views an instance may
  then connect to.
- Whether a nested instance may itself start nested instances.
- How a connector to a view that has closed is handled (likely dropped silently).
- Whether an application outside massive can register a custom layouter.
- Whether `desktop_describe` lists an instance's panels and views.
