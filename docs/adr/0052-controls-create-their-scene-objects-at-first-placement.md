# Controls create their scene objects at first placement

## Status: proposed

Amends [ADR 0046](0046-projects-and-launchers-are-layout-stages.md), where it defines when a placed
node creates its scene objects and how a control owns its visuals. Amends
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
  ([title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs)). It starts its
  placement at `Animated::default()`, submits a zero-sized background `Rect`, and checks
  `self.available_width.is_some()` on every `set_placement` so the first placement replaces the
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

At the same time, massive is heading toward a reusable **control** system in which controls (such
as title bars, launchers, buttons, and text fields) bundle their own state, input handling, layout,
and visuals so they can be built and composed independently. Solving first placement by splitting
every presenter into central desktop model maps and parallel presenter maps would work against that
goal by scattering each control across central tables. Introducing dirty flags and a scene
synchronization pass would likewise force every control to mirror and diff its visual state on
every mutation for its entire lifetime.

## Decision

### Terms

- A **control** is a self-contained UI unit that bundles its own state, input handling, layout
  behavior, visuals, and movements behind one interface. A live control exists only once placed.
- A **control spec** (`Control::Spec`) is the plain creation data that describes an unplaced
  control before layout runs, so layout can measure it without creating scene objects and then
  consume the spec by value to construct the live control at first placement.
- An **unplaced control** (`UnplacedControl<C>`) pairs a control spec with its optional animated
  first-placement `Entry`. It exists only until the transaction's placement pass consumes it into a
  placed node.
- A **placed node** (`PlacedNode<C>`) keeps its meaning from
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md). It is the framework wrapper that
  holds one live, placed control together with its `StructuralLocation` and current size.

### Controls are constructed at first placement with no synchronization step

- Before first placement, a newly added control exists only as an `UnplacedControl<C>` holding its
  plain `Control::Spec` and optional `Entry`. No scene handles, no `StructuralLocation`, and no
  `Movement`s exist yet.
- Measuring and placing children before first placement run on `Control::Spec` through
  `C::measure_spec` and `C::place_spec_children`, sharing pure layout helpers with the live
  control.
- Scene placement runs top-down (parent before child) after all `Place` passes and
  `SnapPresentation` have finished, so every target's final placement, placement visibility, and
  `animate` flag are known before any scene object is created.
- On first placement, `UnplacedControl::place` consumes `self` by value and produces a live
  `PlacedNode<C>`:
  - It creates `StructuralLocation` directly under `parent` at the real presence, with no
    placeholder `identity_location()`.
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
  - It calls `C::new(location.id(), size, spec, animate)` to construct the live control with real
    initial geometry, moving `spec` in by value. Every `Visual` and `Movement` starts at a real
    size and transform.
- From that moment on, the control is a single live struct inside `PlacedNode<C>` that owns its
  `Handle`s and `Movement`s directly. Methods such as `set_text`, `set_background_color`,
  `fade_out`, and `present_view` write directly to those handles and movements immediately. There
  is no dirty flag, no mirrored scene struct, and no `sync_scene` pass.
- On every later placement, `PlacedNode::place` updates `StructuralLocation` (combining a parent
  change and a presence change into one `TransitionKind::Animate` transition when animating). It
  calls `control.resize(size, animate)` only when `size` changed, or `control.snap()` when `size`
  stayed the same in a non-animating transaction.
- Every control draws in local `(0, 0)..size` coordinates, because `PlacedNode` positions its
  `StructuralLocation` at `placement.pivoted_at_origin()`.
- Every `UnplacedControl` created during a transaction is consumed into a `PlacedNode` during that
  same transaction's `ApplyPlacement` pass (`debug_assert!(pending.is_empty())` at transaction
  end). No unplaced control survives between transactions, and hit testing walks only placed nodes,
  matching [ADR 0046](0046-projects-and-launchers-are-layout-stages.md).

### External scene roots (`InstanceRoot`)

- A spawned instance still requires its view parent location at spawn time
  ([ADR 0040](0040-a-lifetime-stage-before-the-renderer-decides-when-scene-objects-end.md)), before
  layout runs.
- `InstanceRoot::new` returns `(InstanceRoot, view_location)` and creates only `content_location`
  (at `Transform::IDENTITY` and alpha 0 in world space), `view_transform`, `view_location`, and
  `background_location`. It no longer creates `placement_location` or `placement_transform`, and no
  longer stores or updates `content_transform` (the lifetime stage keeps `content_location`'s
  identity transform alive).
- `InstanceSpec` owns `InstanceRoot` directly (`content_location`, `background_location`, and
  `view_transform`). When `UnplacedControl::place` consumes `InstanceSpec` by value into
  `InstanceControl::new`, it parents `content_location` under the placed node's newly created
  `Id<Location>` with a plain `set_parent` and moves `content_location` into `view_alpha` with no
  `Option<InstanceRoot>`.
- Because `Sim(3)` screw interpolation is right-invariant
  (`interpolate(A * L, B * L, t) == interpolate(A, B, t) * L`), placing the instance at
  `placement.pivoted_at_origin()` moves it along the exact same 3D trajectory as a centered
  placement with `content_transform`, removing one maintained `Handle<Transform>` per instance.

### Startup transaction ordering

- During startup in [desktop.rs](../../desktop/src/desktop.rs), the boot configuration, the primary
  instance's `StartInstance`, and the primary instance's `initial_submission` currently run in one
  `transact` call. Under this decision, they run as three sequential `Setup` transactions inside
  the same startup `begin_frame()` before the first `finalize_desktop_frame()`.
- The boot launcher is therefore already a live `PlacedNode` when `StartInstance` calls `fade_out`,
  and the primary instance is already a live `PlacedNode` when `initial_submission` calls
  `present_view` and `set_view_title`. One initial frame is still submitted to the renderer, and no
  control method ever runs on an unplaced control.

### Re-parenting and fading out

- Moving a placed node to another parent (grouping, ungrouping, `MoveSlot`) no longer needs a
  pre-layout scene reparent step. The top-down `ApplyPlacement` pass detects that the node's parent
  location changed and sends one `TransitionKind::Animate` carrying both the new parent and the new
  presence.
- In grouping, the top-down pass creates the new group's `PlacedNode` (with `Follow`) and its
  matrix's `PlacedNode` before placing the moved slots, which then reparent under the new matrix
  and start animating from their old shown presences.
- In ungrouping, the removed project's offset relative to the slot it fades out with is captured
  before the top-down pass updates that slot's local transform. Attaching the removed project via
  `reparent_at_once` runs right after the top-down pass moves the ungrouped slots out of the
  project's matrix, so no parent cycle can form in the lifetime stage.

### `StructuralLocation`, `TransitionKind`, and `RatioSize` shrink

- `StructuralLocation` holds only `Handle<Location>` and `Handle<Transform>`, created at a real
  parent and presence. `PlacementStage`, `Entry` on `StructuralLocation`, `set_entry`, and the
  unplaced branch of `reparent` are removed.
- `TransitionKind::AnimateFrom` is removed from `massive-scene` and `massive-renderer`, leaving
  `Animate`, `Follow`, and `SnapSubtree`.
- `RatioSizedRect` in `massive-motion` ([interpolatable.rs](../../motion/src/interpolatable.rs))
  becomes `RatioSize(pub Size)`. `RatioSizedRect` already interpolated `pivoted_at_origin()` and
  ratio-scaled `Size` independently, and `TitleBarPresenter` was its only user. Once the placed
  node's `StructuralLocation` animates `pivoted_at_origin()`, the title bar animates only its local
  `RatioSize`.

## Structures and API

### `Control`

A control bundles its state, input handling, layout, visuals, and movements behind one trait. Its
`Action` type keeps leaf controls independent of `DesktopCommand`, so a control such as `TitleBar`
can live outside `massive-desktop` and be reused in any application.

```rust
/// A self-contained UI control that bundles state, input handling, layout, visuals, and movements.
///
/// Before first placement a control exists only as [`Self::Spec`], which layout measures without
/// creating scene objects. Once layout places it, [`Self::new`] constructs the live control with
/// its real `location` and `size`, and later mutations update its scene handles directly.
pub trait Control: fmt::Debug + Sized {
    /// Plain creation data measured before first placement and consumed by [`Self::new`].
    type Spec: fmt::Debug;
    /// Typed commands or events emitted in response to input. `()` for display-only controls.
    type Action;

    /// Measures an unplaced control from its spec and its direct children's measurements.
    fn measure_spec(spec: &Self::Spec, children: &[MeasuredLayout<2>]) -> MeasuredLayout<2>;

    /// Places direct children of an unplaced container control from its spec.
    ///
    /// Leaf controls inherit this default.
    fn place_spec_children(spec: &Self::Spec, children: ChildPlacement<'_, Transform, 2>) {
        let _ = spec;
        assert!(children.placements.is_empty(), "a leaf control has no children");
    }

    /// Constructs the live control at its first placement, with a real `location` and `size`.
    fn new(location: Id<Location>, size: Size, spec: Self::Spec, animate: bool) -> Self;

    /// Measures the live control from its current state and its direct children's measurements.
    fn measure(&self, children: &[MeasuredLayout<2>]) -> MeasuredLayout<2>;

    /// Places direct children inside local `(0, 0)..parent_size` coordinates.
    ///
    /// Leaf controls inherit this default.
    fn place_children(&self, children: ChildPlacement<'_, Transform, 2>) {
        assert!(children.placements.is_empty(), "a leaf control has no children");
    }

    /// Handles a pointer or focus event delivered to this live control.
    fn handle_event(&mut self, _event: ViewEvent) -> CollectingVec<Self::Action> {
        CollectingVec::Empty
    }

    /// Updates local visuals and movements when layout changes this control's `size`.
    ///
    /// Position, rotation, scale, and visibility alpha are handled by the owning [`PlacedNode`]'s
    /// [`StructuralLocation`].
    fn resize(&mut self, _size: Size, _animate: bool) {}

    /// Snaps client-side movements on a non-animating transaction when `size` did not change.
    fn snap(&mut self) {}

    /// The scene location that direct children of this control hang under.
    ///
    /// Defaults to `location`, the placed node's own location. Controls that insert an internal
    /// layer above their children (such as an instance's `content_location` for `view_alpha`)
    /// override this to return that child location.
    fn child_location(&self, location: Id<Location>) -> Id<Location> {
        location
    }
}
```

### `UnplacedControl` and `PlacedNode`

Splitting the unplaced phase into `UnplacedControl<C>` lets `place(self, ...)` consume `spec` by
value and makes `PlacedNode<C>` unconditionally placed. Concrete containers hold `PlacedNode<C>`
inline without boxing. Heterogeneous containers hold either a closed enum of nodes or an
object-safe `AnyPlacedNode<Action>` trait object implemented once for every `PlacedNode<C>`.

```rust
/// How a control enters on its first animated placement.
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

/// A control waiting for its first layout placement.
///
/// Holds no scene handles. Consumed by value in [`Self::place`] to construct a live
/// [`PlacedNode<C>`].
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

    pub fn measure(&self, children: &[MeasuredLayout<2>]) -> MeasuredLayout<2> {
        C::measure_spec(&self.spec, children)
    }

    pub fn place_children(&self, children: ChildPlacement<'_, Transform, 2>) {
        C::place_spec_children(&self.spec, children)
    }

    /// Creates the [`StructuralLocation`] and constructs the live control at `placement` and
    /// `visible`.
    pub fn place(
        self,
        parent: Id<Location>,
        placement: TransformedRect,
        visible: bool,
        animate: bool,
    ) -> PlacedNode<C> {
        let presence = Presence::new(placement.pivoted_at_origin(), visible);
        let size = placement.size;
        let location = match (self.entry, animate) {
            (Entry::From(origin), true) => {
                let mut loc = StructuralLocation::new(parent, Presence::new(origin, visible));
                loc.set(parent, presence, true);
                loc
            }
            (Entry::Follow(leader), true) => {
                let mut loc = StructuralLocation::new(parent, presence);
                loc.follow(leader);
                loc
            }
            _ => StructuralLocation::new(parent, presence),
        };
        let control = C::new(location.id(), size, self.spec, animate);
        PlacedNode {
            location,
            size,
            control,
        }
    }
}

/// A live control in the layout tree, always placed at a real location and size.
#[derive(Debug)]
pub struct PlacedNode<C: Control> {
    location: StructuralLocation,
    size: Size,
    control: C,
}

impl<C: Control> PlacedNode<C> {
    pub fn location(&self) -> &StructuralLocation {
        &self.location
    }

    pub fn child_location(&self) -> Id<Location> {
        self.control.child_location(self.location.id())
    }

    pub fn control(&self) -> &C {
        &self.control
    }

    pub fn control_mut(&mut self) -> &mut C {
        &mut self.control
    }

    pub fn measure(&self, children: &[MeasuredLayout<2>]) -> MeasuredLayout<2> {
        self.control.measure(children)
    }

    pub fn place_children(&self, children: ChildPlacement<'_, Transform, 2>) {
        self.control.place_children(children)
    }

    pub fn handle_event(&mut self, event: ViewEvent) -> CollectingVec<C::Action> {
        self.control.handle_event(event)
    }

    /// Updates parent and presence on the [`StructuralLocation`] and calls [`Control::resize`]
    /// only when `size` changed (or [`Control::snap`] on a non-animating transaction).
    pub fn place(
        &mut self,
        parent: Id<Location>,
        placement: TransformedRect,
        visible: bool,
        animate: bool,
    ) -> Id<Location> {
        let presence = Presence::new(placement.pivoted_at_origin(), visible);
        self.location.set(parent, presence, animate);
        if self.size != placement.size {
            self.size = placement.size;
            self.control.resize(placement.size, animate);
        } else if !animate {
            self.control.snap();
        }
        self.child_location()
    }

    /// Consumes the placed node for an exit animation (such as an ungrouped project fading out).
    pub fn into_parts(self) -> (StructuralLocation, C) {
        (self.location, self.control)
    }
}
```

### `StructuralLocation` and `TransitionKind`

`StructuralLocation` can no longer be created without a real `Presence`, and `set` unifies
placement updates and re-parenting into one call.

```rust
#[derive(Debug)]
pub struct StructuralLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

impl StructuralLocation {
    pub fn new_root(presence: Presence) -> Self;
    pub fn new(parent: Id<Location>, presence: Presence) -> Self;
    pub fn id(&self) -> Id<Location>;
    pub fn local_transform(&self) -> Transform;
    pub fn presence(&self) -> Presence;
    /// Updates parent and presence together. Sends one `TransitionKind::Animate` when `animate` is
    /// true and either changed, otherwise writes the handles directly.
    pub fn set(&mut self, parent: Id<Location>, presence: Presence, animate: bool);
    pub fn follow(&mut self, leader: Id<Location>);
    pub fn reparent_at_once(&mut self, new_parent: Id<Location>, local: Transform);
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

### Concrete desktop controls

Each existing presenter becomes one live `Control` struct paired with a plain `Spec`:

- **`TitleBar` (replaces `TitleBarPresenter`).** `TitleBarSpec` holds `style: TitleBarStyle`,
  `text: String`, `measured_size: SizePx` (shaped once in `TitleBarSpec::new` so `measure_spec` and
  `TitleBar::new` share it), and `fade_in: bool`. `TitleBar` holds `style`, `content`,
  `available_width: u32` (not `Option`), `placement_height: f64`, `measured_size`,
  `movement: Movement<TitleBarMovement>` (with `size: Animated<RatioSize>`,
  `background_color: Animated<Color>`, `alpha: Animated<f32>`), `text_transform: Handle<Transform>`,
  and `text: Handle<Visual>`. `TitleBar::new` creates `background` directly at
  `Rect::from_size(size)` under `location` (owning no `scene_transform`), fits `text` directly, and
  starts the `0 -> 1` alpha fade if `spec.fade_in && animate`. `set_text`, `set_background_color`,
  `resize`, `snap`, and `fade_out` update `text` and `movement` directly.
- **`LauncherControl` (replaces `LauncherPresenter`).** `LauncherSpec` holds `id`, `name`,
  `params`, `mcp_activation`, `slot_extent`, and `default_panel_size`. `LauncherControl` holds
  those logical fields plus `movement: Movement<LauncherMovement>`, `_name: Handle<Visual>`,
  `presents_instance`, `focus_anchor_instance`, `visor_expanded`, and
  `event_manager: EventManager<ViewEvent>`, with `type Action = DesktopCommand`.
  `LauncherControl::new` creates `fade_location`, builds `background` directly at
  `Rect::from_size(size)` (dropping `Size::default()`), and mounts `LauncherMovement` with that
  real rectangle. `set_mcp_activation`, `fade_out`, `fade_in`, and `resize` modify `movement`
  directly. `place_children` applies the hidden depth baseline (`transform.with_z(0.0)`) to
  invisible visor children directly, replacing the special `if !visible` check in
  `InstancePresenter::set_instance_placement`.
- **`InstanceControl` (replaces `InstancePresenter`).** `InstanceRoot` holds three handles created
  at spawn: `content_location` (in `LocationSpace::World` at `Transform::IDENTITY` and alpha 0),
  `background_location`, and `view_transform` (while returning `view_location` to the spawned
  instance). `InstanceSpec` holds `id`, `root`,
  `parameters`, `full_screen`, `launcher_title`, `default_panel_size`, `window_size`, and
  `title_bar_height`. `InstanceControl` holds `id`, `state` (with `ViewPresenter`), `parameters`,
  `full_screen`, `launcher_title`, `content_location_id: Id<Location>`,
  `view_alpha: Movement<Animated<f32>>`, `view_transform: Handle<Transform>`,
  `background: InstanceBackground`, and `pacing`. `InstanceControl::new` moves `spec.root` by value,
  parents `content_location` under `location`, mounts `view_alpha`, and creates `background`.
  `present_view`, `hide_view`, and `set_view_placement` mutate `view_alpha`, `view_transform`, and
  `background` directly. `child_location` returns `self.content_location_id`, so its
  `PlacedNode<TitleBar>` and `View` children inherit `view_alpha`.
- **`ProjectControl` and `ProjectMatrixControl` (replace `ProjectPresenter` and
  `ProjectMatrixPresenter`).** `ProjectSpec` holds `id: ProjectId`, and `ProjectControl` holds `id`
  and `last_focused_slot: Option<SlotPosition>`. Neither owns scene handles beyond the
  `StructuralLocation` of its `PlacedNode`.

## Changes to the current system

Implementing this ADR changes four crates in one coherent sequence (natural to land alongside
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md)'s stage tree):

| Crate / module | Current behavior | Change |
|---|---|---|
| `massive-scene` ([location_transition.rs](../../scene/src/location_transition.rs)) | Four `TransitionKind` variants, including `AnimateFrom`. | Remove `TransitionKind::AnimateFrom`. |
| `massive-renderer` ([structural_animations.rs](../../renderer/src/scene/structural_animations.rs)) | Handles `TransitionKind::AnimateFrom` in `apply_transition`. | Remove the `AnimateFrom` arm. Update `animate_from_starts_at_the_alpha_of_the_new_presence` to create a location at `(from_local, alpha)` and send `Animate`. |
| `massive-motion` ([interpolatable.rs](../../motion/src/interpolatable.rs)) | Exports `RatioSizedRect(TransformedRect)` solely for `TitleBarPresenter`. | Replace `RatioSizedRect` with `RatioSize(pub Size)`. |
| `massive-desktop` ([structural_location.rs](../../desktop/src/structural_location.rs)) | Holds `stage: PlacementStage`, `Entry`, `set_entry`, `insert_child`, `insert_child_from`, and unplaced branch in `reparent`. | Shrink to `(Handle<Location>, Handle<Transform>)` with `new_root`, `new`, `set`, `follow`, `reparent_at_once`, and `snap_subtree`. |
| `massive-desktop` (new control module, or shared UI crate) | Presenters own `StructuralLocation` directly and implement `TargetLayout`. | Introduce `Control`, `UnplacedControl<C>`, `PlacedNode<C>`, and `Entry`. |
| `massive-desktop` ([desktop.rs](../../desktop/src/desktop.rs)) | Boot config, primary `StartInstance`, and `initial_submission` run in one `Setup` transaction. | Run those three as sequential `Setup` transactions inside the same startup `begin_frame()`, so every target is already a live `PlacedNode` before the next step acts on it. |
| `massive-desktop` ([effects.rs](../../desktop/src/desktop_system/effects.rs), [layout_effects.rs](../../desktop/src/desktop_system/layout_effects.rs), [effect_handling.rs](../../desktop/src/desktop_system/effect_handling.rs)) | `ApplyPlacement(target)` runs in mark order (child may run before parent). | Run `ApplyPlacement` top-down (depth-ordered by hierarchy) after `Place` and `SnapPresentation`, passing the parent's `child_location`. Pending `UnplacedControl`s are consumed into `PlacedNode`s there (`debug_assert!(pending.is_empty())` at transaction end). |
| `massive-desktop` ([reparenting.rs](../../desktop/src/desktop_system/reparenting.rs)) | `reparenting::apply` re-parents `StructuralLocation` immediately during `apply_change`. | Update only `hierarchy` in `reparenting::apply` and mark `ApplyPlacement(what)` (so a moved slot whose local placement happens to stay identical still re-parents its `StructuralLocation` in the top-down pass). |
| `massive-desktop` ([grouping.rs](../../desktop/src/desktop_system/grouping.rs), [command_dispatch.rs](../../desktop/src/desktop_system/command_dispatch.rs)) | `Group` calls `animate_in_with` (`set_entry(Entry::Following)`). `Ungroup` calls `fade_out_attached_to` during `apply_change`. `StartInstance` passes `initial_center_translation` into `InstancePresenter::new`. | `Group` inserts `UnplacedControl::with_entry(ProjectSpec { .. }, Entry::Follow(leader_loc))` with `fade_in: true` on `TitleBarSpec`. `Ungroup` captures `(removed_project_node, removed_header_node, moved_content_id, old_relative_tf)` on `TransactionContext` and runs `reparent_at_once` plus `header.fade_out()` right after top-down `ApplyPlacement`. `StartInstance` inserts `UnplacedControl::with_entry(InstanceSpec { .. }, origin.map(Entry::From).unwrap_or_default())` with `origin` pivoted at origin. |
| `massive-desktop` ([title_bar_presenter.rs](../../desktop/src/projects/title_bar_presenter.rs), [launcher_presenter.rs](../../desktop/src/projects/launcher_presenter.rs), [instance_presenter.rs](../../desktop/src/instance_presenter.rs), [project_presenter.rs](../../desktop/src/projects/project_presenter.rs)) | Presenters submit placeholder handles at construction (`identity_location`, `Rect::default`, `Size::default`, `Animated::default`, `has_placement`). | Convert to `TitleBar`, `LauncherControl`, `InstanceControl`, `ProjectControl`, and `ProjectMatrixControl` with their `Spec` types. Delete `has_placement`, `available_width: Option<u32>`, `Size::default()`, `InstanceRoot`'s `placement_location`/`content_transform`, and `TitleBarPresenter`'s `scene_transform`. |
| `massive-desktop` ([desktop_presenter.rs](../../desktop/src/desktop_presenter.rs)) | Creates root location via `StructuralLocation::new_root()`. | Pass `Presence::from(Transform::IDENTITY)` to `StructuralLocation::new_root`. Keep `HoverMovement` as-is (its snap when `alpha == 0.0` applies on every reappearance, not only first placement). |

## Consequences

- Every control (`TitleBar`, `LauncherControl`, `InstanceControl`, and future reusable controls) is
  one live struct that owns its handles and movements directly, with real initial geometry at
  construction. Per-control first-placement workarounds (`has_placement`, `Animated::default()`,
  zero-sized initial rectangles, and `available_width: Option<u32>`) go away.
- There is no dirty-flag machinery, no mirrored scene struct, and no `sync_scene` reconciliation
  pass. Setters and event handlers mutate scene handles and movements directly, matching today's
  retained-scene ergonomics.
- Controls remain self-contained and reusable. Input handling, measurement, layout, and visuals
  stay together on the control type rather than being split across central desktop maps.
- Hidden first placements (into a collapsed visor via MCP `FocusIntent::Keep` or during
  `TransactionEffectsMode::UserGestureActive`) work by construction. A hidden instance's location
  is created at visibility alpha 0 (staying invisible) and later animates out of the collapsed
  visor when it becomes visible.
- Non-animating first placements emit no transitions and allocate no animation time, avoiding
  spurious `RenderPacing::Smooth` refresh cycles.
- The renderer keeps its one-way dependency from locations to visuals
  ([scene.rs](../../renderer/src/scene.rs)), with no visual feedback into `StructuralAnimations`
  and no dependence on scene change batch boundaries.
- Each control defines a small `Spec` type and static measurement helpers (`measure_spec` /
  `place_spec_children`) alongside its live struct. Callers do not mutate a newly added control
  until the transaction places it.
- This decision depends on a top-down placed-node tree (as
  [ADR 0046](0046-projects-and-launchers-are-layout-stages.md) introduces). Until that tree lands,
  `StructuralLocation` keeps `PlacementStage` isolated on the desktop side as
  [ADR 0050](0050-structural-animations-run-in-the-renderer.md) describes.

## Considered options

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
  placements, and does not cover `TitleBarPresenter::has_placement`.
- **Suppress `Animate` in the renderer for locations created in the same scene change batch.**
  Rejected. Although every desktop structural location today is created and placed in the same
  transaction, keying animation behavior on scene change batch boundaries creates a race whenever a
  client separates `Create` and first `Animate` across submissions. Coalescing in
  `AsyncWindowRenderer` would snap the change, while separate batches would animate it from
  identity. It also leaves `Entry::From` as deferred state on `InstancePresenter`, still allocates
  spurious `RenderPacing::Smooth` refresh cycles on non-animating first placements, breaks
  `a_transition_in_the_first_batch_starts_under_its_camera`, and leaves
  `TitleBarPresenter::has_placement` unsolved.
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
  own state, input handling, layout, and visuals for independent reuse.
- **Hold an `Option<StructuralLocation>` inside each presenter.** Rejected, as in
  [ADR 0050](0050-structural-animations-run-in-the-renderer.md). It spreads placement checks across
  every presenter and control instead of isolating the unplaced-to-placed lifecycle once in the
  placed node.
