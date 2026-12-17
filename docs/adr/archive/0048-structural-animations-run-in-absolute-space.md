# Structural animations run in absolute space

**Solves:** Whatever layout moves travels along one path on screen, where every level of nesting ran
its own animation and their product made it swell, swing and drift.

## Status: superseded by [ADR 0050](0050-structural-animations-run-in-the-renderer.md)

The code follows ADR 0050, which adopted and revised this ADR's considered option of running the
animator in the renderer. The structural animator in the desktop that this ADR describes is not in
the code.

> Note: [ADR 0049](0049-structural-animations-lift-into-camera-space-while-moving.md) refines the
> structural animator described here. Moving locations lift temporarily into `LocationSpace::Camera`
> alongside the camera's own animation instead of inverting `parent_abs.inverse() * own_abs` in
> world space.

## Context

Every presenter of slot content animates its own placement. A launcher, a project and a project's
matrix each own a movement whose value is an `AnimatedPlacement`
([animated_placement.rs](../../../desktop/src/projects/animated_placement.rs),
[project_presenter.rs](../../../desktop/src/projects/project_presenter.rs)). The value is the transform
relative to the parent's scene location, and the renderer composes these local transforms along the
location tree into what is presented
([location_matrices.rs](../../../renderer/src/scene/location_matrices.rs)). So what the user sees is
the product of several independent animations, one per level of nesting.

That product misbehaves in three ways, all measured on a project with two launchers side by side
that is grouped and ungrouped. The measurements traced each launcher's presented transform as the
renderer resolved it, frame by frame.

- **Opposite scales swell.** On ungrouping, the launchers grow from scale 0.497 to 1.0 inside their
  project, while the project shrinks from 0.991 to 0.497. Interpolated linearly, both ends show the
  launchers at about 0.49, but halfway through they show at 0.56, 13% larger, and they drift
  sideways and back. Interpolating scales by ratio and transforms as a zoom about their fixed point
  ([interpolatable.rs](../../../animation/src/interpolatable.rs)) removes this, but only while all
  levels animate on the same curve.
- **Interruptions diverge.** When a change interrupts a running animation, an existing level blended
  its old animation with the new one, while a re-parented or new level started fresh. The curves
  diverged, and the launchers swung between scale 0.36 and 0.68. Replacing a running animation
  instead of blending it (`AnimatedPlacement::set`) keeps the levels on the same curve, at the price
  of an abrupt change of speed on every interruption.
- **Re-parenting needs a conversion.** A launcher that moves into another project's matrix keeps its
  local transform, which the new parent then reads in its own coordinates. Re-parenting therefore
  converts the presented placement from the previous parent's coordinates into the new one's
  ([reparenting.rs](../../../desktop/src/desktop_system/reparenting.rs)). The conversion has to use the
  transforms the parents present at that moment, not their placements, because a parent may still be
  animating. Slot content, project, and matrix presenters read it from their movements for that
  purpose (`presented_placement`). Before a presenter's first placement is shown, the conversion
  uses its placement from layout, because the first placement is shown without an animation
  (`reparenting::shown_placement`). A new group starts its matrix at the inverse of its own start,
  so that its slots need no conversion when they move in (`ProjectPresenter::animate_in_from`).

All three fixes are in place, and each one patches a consequence of the same cause. The animations
run in local coordinates, while what the user should see move smoothly is the absolute position.

## Decision

Structural animations of scene locations run in absolute space, in one structural animator in the
desktop. The scene keeps its nested location tree, and presenters keep setting local targets
relative to their parents.

- **Presenters set targets, not animations.** A presenter gets its location from the structural
  animator. It sets the location's local target and parent through that handle and says whether a
  change animates. It no longer owns a movement for its placement transform.
- **Every managed location always holds its own absolute `Animated<Transform>`.** There is no
  separate following-versus-moving mode and no pinning step. Once a location has been shown, its
  current absolute transform lives directly in its `Animated<Transform>`.
- **Re-parenting needs no coordinate conversion.** Moving a location under another parent only
  updates the parent link in the animator and on the scene location. The location's animated
  absolute transform stays untouched, so the next animation starts from wherever the location is
  shown on screen.
- **Operations from one transaction flush together.** Presenters enqueue operations into a shared
  queue on the animator. Only the first operation on an empty queue schedules a `Movement::modify`.
  When the movement runtime drains actions at the end of the cycle, that single `modify` applies
  every queued operation in order and retargets all locations once. Parents and children therefore
  move directly to their final transaction targets without intermediate blends.
- **First placement follows the parent's current frame.** When a location receives its first target
  under an animating parent, it starts at the parent's presented absolute transform times its local
  target and animates to its absolute target. When the parent is settled, both transforms are equal,
  so the location appears at its target immediately without animating.
- **A non-animating change snaps its subtree.** When `set_target` is called with `animate: false`,
  such as on a window resize, that location and every descendant snap directly to their new absolute
  targets. Initial placement does not snap descendants, so placing a newly created group's matrix
  does not snap slots that were just re-parented into it.
- **Each location's path is its own.** No presented transform is the product of several running
  animations, so opposite scales, interrupted levels, and re-parented levels cannot swing anymore.
  An interruption blends the running animation into the new one through
  [`BlendedAnimation`](../../../animation/src/blended_animation.rs), because blending affects only that
  one location.
- **Transforms interpolate in full 3D (`Sim(3)`).** `Interpolatable for Transform`
  ([interpolatable.rs](../../../animation/src/interpolatable.rs)) uses screw interpolation in `Sim(3)`,
  the group of 3D similarity transforms, so rotation, translation, and ratio scaling change together
  along one screw path. Because `interpolate(A * L, B * L, t) == interpolate(A, B, t) * L`, and
  `BlendedAnimation` blends through the same interpolation, a child whose local target is unchanged
  follows a moving, scaling, or 3D rotating parent rigidly without a separate following mode. An
  exact half-turn is the exception. Its turn direction is undefined, so parent and child may turn
  opposite ways.
- **Ends that differ in rotation move along arcs.** Before `Sim(3)`, such transforms moved their
  translation along a straight line. Now visor panels, the focus outline, title bars, and the
  camera follow the arc of the rotation. A camera move between a turned and a flat view bows
  slightly toward the viewer at its midpoint. This was watched on screen and accepted.
- **Lifetime follows `Drop`, with no separate release mode.** Dropping a `StructuralLocation`
  removes its node from the animator. A project whose header fades out drops its
  `StructuralLocation` at once. The header's location refers to the project's location, so the
  lifetime processor of
  [ADR 0040](0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md) keeps
  it alive until the fade completes.

The structural animator is one movement in the desktop's movement runtime. It owns the scene
location and transform handles of every location it manages. On every animating frame, it advances
each location's absolute `Animated<Transform>` and writes back the local transform that reproduces
it under the parent (`parent_abs.inverse() * own_abs`), or writes the exact `local_target` when
neither the location nor its parent is animating. The renderer and the scene protocol stay
unchanged, because the renderer keeps seeing plain transform updates.

```mermaid
flowchart LR
    P["Presenters (set_parent, show_at, set_target)"] -->|"enqueue Op"| Q["Pending Op queue (1 modify per cycle)"]
    Q -->|"run_actions"| R["Apply ops + single retarget pass"]
    R -->|"each animating frame"| A["Advance absolute Animated Transform"]
    A -->|"parent_abs^-1 * own_abs"| S["Scene nested Transform handles"]
    S -->|"parent_abs * local = own_abs"| Ren["Renderer (unchanged)"]
```

Because the animator is a movement, it advances with the same animation time as every other
movement, keeps frames coming while any location animates, and snaps cleanly when the movement is
snapped.

The animator animates transforms only. A placement also has a size. Sizes do not compose along the
location tree, but a size drawn under a scaling parent shows on screen multiplied by the parent's
absolute scale. A project's header is such a size. On ungrouping, its project's scale shrinks by ratio
while the header widens, and a linearly interpolated width made the shown width swell by about 2%
between two equal ends. The title bar therefore animates a `RatioSizedRect`, whose size interpolates
by ratio on the same duration and curve, so that the product of both moves evenly
([interpolatable.rs](../../../animation/src/interpolatable.rs)). Animating sizes in
absolute space in the animator would hold for any curve, but sizes reach the screen through the
presenters' visuals, not through scene transforms. It is the path to take when a second size needs
it. A launcher's logical size is
always one slot extent ([launcher_presenter.rs](../../../desktop/src/projects/launcher_presenter.rs),
[matrix_layout.rs](../../../desktop/src/projects/matrix_layout.rs)), which changes only on window
resize when placements snap. A launcher therefore needs no animated size movement and updates its
background rectangle directly on `set_placement`. Any other presenter whose size does animate
keeps animating that size in its own movement on the same duration and curve. Alpha fades, colors, and
other non-nesting values stay in the presenters' movements as well. Keeping the scene tree nested
preserves inherited `Location::alpha` and aligned with the stage locations of the earlier draft of
[ADR 0046](../0046-projects-and-launchers-are-layout-stages.md) (since revised to arrangements and
`LayoutProcessor`), where the animator's per-frame absolute transforms could also feed connector
routing directly without a separate composition pass.

The animator lives in `massive-desktop`, not in `massive-animation`. It writes scene transforms,
and `massive-animation` does not depend on `massive-scene`. The desktop is its only user.

## The structural animator

This section describes the animator's types and steps as implemented in
`desktop/src/structural_animator.rs`. [ADR 0050](0050-structural-animations-run-in-the-renderer.md)
removed that file and replaced the animator with `StructuralLocation`.

### Types

The rules live in a model without scene handles, so that they can be tested as plain values. A
thin `SceneStructure` around it is the movement's value. It keeps the scene handles of every
location and writes the local transforms the model produces.

```rust
task_local! {
    /// The desktop task's animator, installed by `scope` around the desktop's run, like the task
    /// context installs the movement runtime (ADR 0008).
    static ANIMATOR: RefCell<StructuralAnimator>;
}

/// A scene location whose transform the animator owns. The presenter keeps it in place of its
/// `Handle<Location>`. Dropping it enqueues removal of the node.
pub struct StructuralLocation {
    id: Id<Location>,
}

/// The animator's movement, and the operations of the current transaction.
struct StructuralAnimator {
    movement: Movement<SceneStructure>,
    pending: Vec<PendingOp>,
}

/// The movement's value: the model and the scene handles of every managed location.
struct SceneStructure {
    structure: Structure<Id<Location>>,
    handles: HashMap<Id<Location>, SceneHandles>,
}

/// The model. It holds every managed location in one flat table, keyed by `K`.
struct Structure<K> {
    nodes: HashMap<K, Node<K>>,
}

struct Node<K> {
    /// The managed parent, or `None` for the root node.
    parent: Option<K>,
    state: NodeState,
}

enum NodeState {
    /// Waits for its first target.
    Untargeted,
    /// Has a target relative to its parent, but an ancestor has none yet, so it is not shown.
    Targeted(Transform),
    /// Shown, with its presented transform in world (absolute) space.
    Shown { local_target: Transform, presented: Animated<Transform> },
}
```

All transforms are scene transforms pivoted at the origin of the location's rectangle. Those are
what the scene composes along the tree, and `Interpolatable for Transform` interpolates them by
screw interpolation in `Sim(3)`, the group of 3D similarity transforms.

Absolute means relative to world space. The desktop's own location is the one root node, as the
desktop is the hierarchy's root target. The desktop creates it with `StructuralLocation::new_root`
when it starts and gives it a fixed identity target. Every other location hangs below it, the root
project included. A root node has `parent: None`, so its absolute transform equals its local
transform. `set_parent` accepts only a `&StructuralLocation`, so
re-parenting never moves a node out of the tree, and every absolute transform compared by the
animator is relative to world space.

```mermaid
flowchart TD
    D["Desktop Node — parent: None, presented: identity"]
    P["Project Node — parent: Some(Desktop), presented: abs_P"]
    M["Matrix Node — parent: Some(Project), presented: abs_M"]
    L["Launcher Node — parent: Some(Matrix), presented: abs_L"]

    D -->|"scene transform = abs_P"| P
    P -->|"scene transform = abs_P^-1 * abs_M"| M
    M -->|"scene transform = abs_M^-1 * abs_L"| L
```

### Entry points

```rust
/// Runs `future` with the desktop task's animator installed.
pub async fn scope<F: Future>(future: F) -> F::Output;

impl StructuralLocation {
    /// Creates a root node in world space. The desktop creates its own location this way.
    pub fn new_root() -> Self;
    pub fn id(&self) -> Id<Location>;
    /// Creates a node under this one, so that a presenter needs only its parent's location.
    pub fn insert_child(&self) -> StructuralLocation;
    /// Sets the local target relative to the current parent.
    pub fn set_target(&self, target: Transform, animate: bool);
    /// Places the location at `local` relative to its parent before its first target arrives,
    /// so that the first target animates from there. A new group starts at its slots' bounds
    /// this way.
    pub fn show_at(&self, local: Transform);
    /// Moves the location under `parent` while keeping its presented absolute position.
    pub fn set_parent(&self, parent: &StructuralLocation);
}
```

`new_root` and `insert_child` submit the scene location and its transform immediately so the
presenter knows `id` and can attach visuals or child locations in the same call. They then enqueue
an insert that moves both handles into the scene structure. Every other entry point and `Drop`
enqueues an `Op` onto `pending`. The animator is task-local, so locations and the flush reach it
without shared ownership or locks. A location that a movement keeps for a fade can drop after the
animator ended with its task. Its node ended with the animator then, so its removal is skipped.

Whenever `pending` transitions from empty to non-empty, the animator calls `movement.modify` once
with a flush closure. Subsequent operations in the same transaction simply append to `pending`
without scheduling extra modifies.

### Flushing a transaction

When `MovementRuntime::run_actions` runs the single flush closure, it drains `pending` and performs
two passes.

1. **Apply queued operations in order.**
   - `Insert`: inserts the `Node` into `nodes`, and the scene structure keeps its scene handles.
   - `Remove`: removes the `Node` and every node still below it from `nodes`. A node below can
     outlive its parent, such as a project that its header keeps for the fade-out while its parent
     matrix is cleared. Its own removal arrives later and finds nothing. The scene structure drops
     a node's scene handles on the node's own removal.
   - `SetParent`: sets `node.parent = Some(parent)`, and the scene structure calls `set_parent` on
     the scene location. A shown node's presented transform is already in absolute space and stays
     untouched.
   - `ShowAt`: records the start `parent_presented * local` for the node's first animation. The
     start is local to the flush, so a node is never shown without a target. Because `SetTarget`
     does not touch presented transforms in this pass, `parent`'s presented transform still
     reflects what is on screen regardless of operation order.
   - `SetTarget`: stores the local target, which makes an untargeted node `Targeted`. When
     `animate` is `false`, it records a snap for the node. The snap reaches the node's subtree when
     the node is already shown, and only the node itself on its first target.

2. **Retarget once (memoized top-down).**
   For every node whose local target and ancestor targets are all present:
   - Compose `abs_target = parent_abs_target * local_target` (or `local_target` for a root node).
   - A `Targeted` node becomes `Shown`. It starts at its recorded start, or else at
     `parent_presented * local_target` (or `abs_target` for a root node). When the parent is
     settled, both transforms are equal, so no animation starts. When the parent is already moving,
     the new child starts in the parent's current frame and moves smoothly with it.
   - If the node snaps, or an ancestor's snap reaches its subtree, its presented transform snaps to
     `abs_target`.
   - Otherwise, call `animate_if_changed_with` toward `abs_target`, blending smoothly with any
     running animation.

Because all operations from a transaction apply before `retarget` runs, a parent and child that both
update in the same transaction never create an intermediate blend toward `old_parent * new_child`.
The snaps and starts are local to the flush rather than persistent state on `Structure`. After a
flush, every shown node has an absolute target, and every start was used, which the flush asserts.

```mermaid
sequenceDiagram
    participant T as Desktop Transaction
    participant Q as Pending Op Queue
    participant S as Structure (1 modify)

    Note over T: User groups L1 under new Project P1 / Matrix M1
    T->>Q: Insert(P1 under M0), Insert(M1 under P1)
    Note over Q: Empty to non-empty schedules 1 modify
    T->>Q: SetParent(L1 under M1)
    T->>Q: ShowAt(P1, group_start)
    T->>Q: SetTarget(P1, P1_local, true)
    T->>Q: SetTarget(M1, M1_local, true)
    T->>Q: SetTarget(L1, L1_local, true)

    Note over S: Cycle end: MovementRuntime::run_actions
    Q->>S: Drain all 7 ops in order
    Note over S: L1 keeps its old abs transform, P1 starts at M0_abs * group_start
    Note over S: Single retarget pass starts 1 clean animation per node
    Note over S: Single apply pass writes initial local transforms (no jump)
```

### Applying a frame

The movement's apply closure runs right after the flush closure (at the movement's last drawn time,
keeping new animations at `t = 0`) and on every subsequent animation frame until all animations
settle.

1. Advance every node's `presented` animation to `progress`.
2. For each node with `presented: Some(abs)`:
   - If neither the node nor its direct parent is actively animating, write `node.local_target`
     via `update_if_changed`. Settled nodes therefore hold their exact
     local target with no floating-point inversion residual and emit no scene updates when an
     unrelated subtree animates.
   - Otherwise, write `parent_abs.inverse() * abs` (or `abs` for a root node) via
     `update_if_changed`.

When `MovementAction::Snap` sends `AnimationProgress::Snap`, `proceed_with` finishes every
animation to its target, and step 2 writes every node's exact `local_target`.

When a parent moves, scales, or rotates in 3D and a child's local target does not change, the
`Sim(3)` screw interpolation ([interpolatable.rs](../../../animation/src/interpolatable.rs)) and
`BlendedAnimation` commute with right-multiplication by any constant 3D local transform. The
child's independent absolute animation therefore equals `parent_abs * local_target` at every step,
keeping rigid children locked to their parent along exact 3D screw paths (circular arcs when the
scale stays constant) and fixed-point zooms without re-introducing a following mode. A relative
half-turn of exactly 180 degrees is the exception, because its turn direction is undefined. Rounding
can then make parent and child turn opposite ways. No desktop animation turns that far today,
because visor yaws stay within 90 degrees.

## What this simplifies

Implementing this decision removes the following, which exists only because animations run in local
coordinates:

- The conversion on re-parenting: `AnimatedPlacement::rebase`, `reparent` on `LauncherPresenter` and
  `ProjectPresenter`, and `shown_placement` and `shown_matrix_transform` in
  [reparenting.rs](../../../desktop/src/desktop_system/reparenting.rs). `reparenting::apply` only moves
  the hierarchy node and calls `set_parent` on the presenter's `StructuralLocation`.
- `presented_placement` on the slot content, project, and matrix presenters, and
  `MovementRuntime::inspect`, through which they read their presented placement for the conversion.
  `grouping::slot_bounds` reads placements from layout state.
- The matrix's start at the inverse of its project's start (`matrix_start`). A new group calls
  `show_at` at the bounds of its slots, and its matrix starts in the group's current frame
  automatically through the first-placement rule.
- The rule that `AnimatedPlacement` replaces a running animation instead of blending it. Each
  location blends again, and an interruption no longer changes speed abruptly.
- Fixed-point zoom and ratio interpolation as a correctness requirement against nested scale
  swelling. They stay because ratio steps look even when zooming and keep rigid parent-child motion
  aligned, while no product of independent animations depends on them anymore.
- Per-presenter placement movements and `AnimatedPlacement` itself, with their mounting, their
  `set_placement` helpers, and the repeated first-placement logic.

## Feasibility

The desktop already keeps every location's parent and local transform in scene handles, so the
animator can compose start and target transforms without involving the renderer. Because the
animator is a movement, the animation clock, frame requests, and snapping need nothing new
([ADR 0008](0008-task-local-ui-contexts.md)). What has to change:

- **Handing over locations.** Each presenter of slot content and each project matrix gets a
  `StructuralLocation` from the animator instead of creating a raw `Handle<Location>` and mounting
  its own placement movement. Re-parenting calls `set_parent` on that handle.
- **Fading out a project.** [`TitleBarPresenter::fade_out`](../../../desktop/src/projects/title_bar_presenter.rs)
  keeps only the header's text alive until the fade ends, because nothing else refers to a visual.
  The header's location refers to the project's location, so the lifetime processor of
  [ADR 0040](0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md) keeps
  the project's location alive for the fade without a handle.
- **Sizes.** `LauncherPresenter` updates its background rectangle directly when `set_placement` runs
  instead of animating its size, because a launcher's logical size is fixed to one slot extent and
  changes only on window resize when placements snap. Its existing movement keeps only its fade and
  background color animations.
- **Completion.** Nothing in the desktop reads the end of a placement animation today, so no
  completion event has to move.

Hit testing and the camera read layout placements, not presented transforms, so they stay as they
are. The camera is not a location in the tree, so the screen still shows the camera's animation
multiplied by the placements'. Content that moves while the camera moves therefore still swings on
screen. [ADR 0049](0049-structural-animations-lift-into-camera-space-while-moving.md) animates the
camera in the same movement and lifts moving locations into camera space.

## Considered options

- **Keep a following-versus-moving state machine inside `StructuralAnimator`.** An earlier draft of
  this ADR split nodes into `Rides` (skip on frame) and `Moves` (animate in absolute space), with
  separate `moving` and `snapped` sets, explicit pinning on `set_parent`, `retarget` on every
  `modify`, and a `releasing` flag. That optimization introduced several interacting invariants. A
  child had to stay in `Moves` while its parent still moved even when the child's absolute target
  did not change. Per-change modifies risked spurious intermediate blends. First placement could not
  snap newly re-parented descendants. Dropping the `Rides`/`Moves` split and flushing queued
  operations once per cycle eliminates all of those states, while desktop node counts (tens to low
  hundreds) make visiting `nodes` on animating frames negligible.
- **Flatten 2D structural containers out of the scene.** Projects and matrices draw nothing on their
  own. Project headers and launchers could therefore hang directly under `desktop_location` and
  animate desktop-relative `TransformedRect` values in their own movements. That would delete
  `ProjectMatrixPresenter` and avoid any central animator or `Size`/`Transform` split. This option
  was rejected because it splits the tree into two coordinate conventions: desktop-space down to
  launchers and headers, and local space inside launchers and instances where 3D visor rotation and
  subtree alpha live. It also gives up uniform nested `Location` parenting for future stages that
  draw, clip, or fade subtrees ([ADR 0046](../0046-projects-and-launchers-are-layout-stages.md)).
- **Decouple transform parentage from alpha parentage in `massive-scene` (`Location::transform_parent`).**
  Adding an optional `transform_parent` to `Location` would let a node keep its layout parent for
  inherited alpha while expressing its transform directly in `desktop_location` space. Using that
  to drop `StructuralAnimator` and pass desktop-absolute placements straight to presenters was
  rejected because it makes desktop presenters non-relative, breaking the local-only stage boundary
  of [ADR 0046](../0046-projects-and-launchers-are-layout-stages.md). Using `transform_parent` inside
  `StructuralAnimator` keeps presenters relative, yet only saves the `parent_abs.inverse() * own_abs`
  multiplication in the apply loop, which does not justify widening `Location` and the scene
  protocol.
- **Run the animator in the renderer's location resolution.** The renderer already composes each
  location's presented transform, and animating there would keep running while the desktop's task is
  stalled. Movements would still run in the desktop and need the same animation time, so every
  submission would have to carry its cycle time. The renderer applies a submission one frame after
  the tick it was built for, so animating at its own vblank would put structural animations one
  frame ahead of movements such as camera zoom, title bar width, and fades. Moving structural
  animations into the renderer would also hide live animated positions from the desktop's connector
  routing in [ADR 0046](../0046-projects-and-launchers-are-layout-stages.md), require `massive-renderer`
  and `massive-scene` to gain animation concepts, and create two animation systems for no current
  need.
- **Keep local animations with their fixes.** This is the state today, and it works. Interruptions
  cannot blend across nested levels without diverging, and each new kind of nesting or re-parenting
  risks another case like the three in Context.
