# Structural animations run in absolute space

## Status: proposed

## Context

Every presenter of slot content animates its own placement. A launcher, a project and a project's
matrix each own a movement whose value is an `AnimatedPlacement`
([animated_placement.rs](../../desktop/src/projects/animated_placement.rs),
[project_presenter.rs](../../desktop/src/projects/project_presenter.rs)). The value is the transform
relative to the parent's scene location, and the renderer composes these local transforms along the
location tree into what is presented
([location_matrices.rs](../../renderer/src/scene/location_matrices.rs)). So what the user sees is
the product of several independent animations, one per level of nesting.

That product misbehaves in three ways, all measured on a project with two launchers side by side
that is grouped and ungrouped. The measurements traced each launcher's presented transform as the
renderer resolved it, frame by frame.

- **Opposite scales swell.** On ungrouping, the launchers grow from scale 0.497 to 1.0 inside their
  project, while the project shrinks from 0.991 to 0.497. Interpolated linearly, both ends show the
  launchers at about 0.49, but halfway through they show at 0.56, 13% larger, and they drift
  sideways and back. Interpolating scales by ratio and transforms as a zoom about their fixed point
  ([interpolatable.rs](../../animation/src/interpolatable.rs)) removes this, but only while all
  levels animate on the same curve.
- **Interruptions diverge.** When a change interrupts a running animation, an existing level blended
  its old animation with the new one, while a re-parented or new level started fresh. The curves
  diverged, and the launchers swung between scale 0.36 and 0.68. Replacing a running animation
  instead of blending it (`AnimatedPlacement::set`) keeps the levels on the same curve, at the price
  of an abrupt change of speed on every interruption.
- **Re-parenting needs a conversion.** A launcher that moves into another project's matrix keeps its
  local transform, which the new parent then reads in its own coordinates. Re-parenting therefore
  converts the presented placement from the previous parent's coordinates into the new one's
  ([reparenting.rs](../../desktop/src/desktop_system/reparenting.rs)). The conversion has to use the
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
  separate riding-versus-moving mode and no pinning step. Once a location has been shown, its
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
  [`BlendedAnimation`](../../animation/src/blended_animation.rs), because blending affects only that
  one location.
- **Transforms interpolate in full 3D (`Sim(3)`).** `Interpolatable for Transform`
  ([interpolatable.rs](../../animation/src/interpolatable.rs)) uses screw interpolation in `Sim(3)`,
  the group of 3D similarity transforms, so rotation, translation, and ratio scaling change together
  along one screw path. Because `interpolate(A * L, B * L, t) == interpolate(A, B, t) * L`, and
  `BlendedAnimation` blends through the same interpolation, a child whose local target is unchanged
  follows a moving, scaling, or 3D rotating parent rigidly without a separate riding mode. An exact
  half-turn is the exception. Its turn direction is undefined, so parent and child may turn opposite
  ways.
- **Ends that differ in rotation move along arcs.** Before `Sim(3)`, such transforms moved their
  translation along a straight line. Now visor panels, the focus outline, title bars, and the
  camera follow the arc of the rotation. A camera move between a turned and a flat view bows
  slightly toward the viewer at its midpoint. This was watched on screen and accepted.
- **Lifetime follows `Drop`, with no separate release mode.** Dropping a `StructuralLocation`
  removes its node from the animator. A project whose header fades out passes its
  `StructuralLocation` to the header's `fade_out`, where the header's movement keeps it alive via
  `Movement::release_when_settled` until the fade completes.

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

The animator animates transforms only. A placement also has a size, and sizes do not compose along
the location tree, so a size cannot swing the way nested transforms do. A launcher's logical size is
always one slot extent ([launcher_presenter.rs](../../desktop/src/projects/launcher_presenter.rs),
[matrix_layout.rs](../../desktop/src/projects/matrix_layout.rs)), which changes only on window
resize when placements snap. A launcher therefore needs no animated size movement and updates its
background rectangle directly on `set_placement`. Any presenter whose size does animate keeps
animating that size in its own movement on the same duration and curve. Alpha fades, colors, and
other non-nesting values stay in the presenters' movements as well. Keeping the scene tree nested
preserves inherited `Location::alpha` and aligns with the uniform stage locations of
[ADR 0046](0046-projects-and-launchers-are-layout-stages.md), where the animator's per-frame
absolute transforms can also feed connector routing directly without a separate composition pass.

The animator lives in `massive-desktop`, not in `massive-animation`. It writes scene transforms,
and `massive-animation` does not depend on `massive-scene`. The desktop is its only user.

## The structural animator

This section sketches the animator's types and steps. Names and signatures may adjust during
implementation, while the state model and single-pass flow stay the same.

### Types

```rust
/// The entry point through which presenters create managed locations. Clones share one movement
/// and one pending operation queue.
#[derive(Clone)]
pub struct StructuralAnimator {
    movement: Arc<Movement<Structure>>,
    pending: Arc<Mutex<Vec<Op>>>,
}

/// A scene location whose transform the animator owns. The presenter keeps it in place of its
/// `Handle<Location>`. Dropping it enqueues removal of the node.
pub struct StructuralLocation {
    id: Id<Location>,
    animator: StructuralAnimator,
}

/// The movement's value. It holds every managed location in one flat table.
struct Structure {
    nodes: HashMap<Id<Location>, Node>,
}

struct Node {
    /// The managed parent, or `None` when this node hangs directly under a frame.
    parent: Option<Id<Location>>,
    /// The scene location handle. Its scene parent matches `parent` or the top node's frame.
    location: Handle<Location>,
    /// The local transform handle written to the scene.
    transform: Handle<Transform>,
    /// The desired transform relative to `parent`, or `None` until the first target arrives.
    local_target: Option<Transform>,
    /// The presented transform in frame (absolute) space, or `None` until shown.
    presented: Option<Animated<Transform>>,
}
```

All transforms are scene transforms pivoted at the origin of the location's rectangle. Those are
what the scene composes along the tree, and `Interpolatable for Transform` interpolates them by
screw interpolation in `Sim(3)`, the group of 3D similarity transforms.

Absolute means relative to a frame. A frame is a scene location that the animator neither knows nor
moves, such as the desktop's root location that the root project hangs under. A node created with
`insert_top` has `parent: None`, so its absolute transform equals its local transform. Storing
`parent: Option<Id<Location>>` explicitly avoids confusing a dropped parent with a frame when
sibling fields drop in declaration order. `set_parent` accepts only a `&StructuralLocation`, so
re-parenting never moves a node into another frame, and every absolute transform compared by the
animator shares the same frame.

```mermaid
flowchart TD
    Frame["Frame (desktop_location, unmanaged)"]
    P["Project Node — parent: None, presented: abs_P"]
    M["Matrix Node — parent: Some(Project), presented: abs_M"]
    L["Launcher Node — parent: Some(Matrix), presented: abs_L"]

    Frame -->|"scene transform = abs_P"| P
    P -->|"scene transform = abs_P^-1 * abs_M"| M
    M -->|"scene transform = abs_M^-1 * abs_L"| L
```

### Entry points

```rust
impl StructuralAnimator {
    /// Mounts the animator's movement. The desktop creates one and hands clones to presenters.
    pub fn new() -> Self;
    /// Creates a top node under `frame`.
    pub fn insert_top(&self, frame: Id<Location>) -> StructuralLocation;
    /// Creates a node under `parent`.
    pub fn insert_under(&self, parent: &StructuralLocation) -> StructuralLocation;
}

impl StructuralLocation {
    pub fn id(&self) -> Id<Location>;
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

`insert_top` and `insert_under` submit the scene location and its transform immediately so the
presenter knows `id` and can attach visuals or child locations in the same call. They then enqueue
an `Op::Insert` that moves both handles into `Structure`. Every other entry point and `Drop`
enqueues an `Op` onto `pending`.

Whenever `pending` transitions from empty to non-empty, the animator calls `movement.modify` once
with a flush closure. Subsequent operations in the same transaction simply append to `pending`
without scheduling extra modifies.

### Flushing a transaction

When `MovementRuntime::run_actions` runs the single flush closure, it drains `pending` and performs
two passes.

1. **Apply queued operations in order.**
   - `Insert`: inserts the `Node` into `nodes`.
   - `Remove`: removes the `Node` from `nodes`, dropping its scene handles.
   - `SetParent`: sets `node.parent = Some(parent)` and calls `node.location.set_parent(parent)`.
     `node.presented` is already in absolute space and stays untouched.
   - `ShowAt`: resolves `parent`'s current `presented` absolute transform and sets
     `node.presented = Some((parent_presented * local).into())`. Because `SetTarget` only updates
     `local_target` in this pass, `parent`'s presented transform still reflects what is on screen
     regardless of operation order.
   - `SetTarget`: stores `node.local_target = Some(target)`. When `animate` is `false`, inserts
     the node's id into a local `snapped: HashSet<Id<Location>>`.

2. **Retarget once (memoized top-down).**
   For every node whose `local_target` and ancestor targets are all present:
   - Compose `abs_target = parent_abs_target * local_target` (or `local_target` for a top node).
   - If the node or any ancestor is in `snapped`, set `node.presented = Some(abs_target.into())`.
   - Else if `node.presented` is `None` (the node's first target), initialize `node.presented` at
     `parent_presented * local_target` (or `abs_target` for a top node), then call
     `animate_if_changed_with` toward `abs_target`. When the parent is settled, both transforms are
     equal, so no animation starts. When the parent is already moving, the new child starts in the
     parent's current frame and rides smoothly with it.
   - Else (`node.presented` already exists), call `animate_if_changed_with` toward `abs_target`,
     blending smoothly with any running animation.

Because all operations from a transaction apply before `retarget` runs, a parent and child that both
update in the same transaction never create an intermediate blend toward `old_parent * new_child`.
`snapped` is a local variable of the flush closure rather than persistent state on `Structure`.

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

1. Advance every node's `presented` animation to `progress` (memoizing resolved absolute transforms
   top-down).
2. For each node with `presented: Some(abs)`:
   - If neither the node nor its direct parent is actively animating and both have a `local_target`,
     write `node.local_target` via `update_if_changed`. Settled nodes therefore hold their exact
     local target with no floating-point inversion residual and emit no scene updates when an
     unrelated subtree animates.
   - Otherwise, write `parent_abs.inverse() * abs` (or `abs` for a top node) via
     `update_if_changed`.

When `MovementAction::Snap` sends `AnimationProgress::Snap`, `proceed_with` finishes every
animation to its target, and step 2 writes every node's exact `local_target`.

When a parent moves, scales, or rotates in 3D and a child's local target does not change, the
`Sim(3)` screw interpolation ([interpolatable.rs](../../animation/src/interpolatable.rs)) and
`BlendedAnimation` commute with right-multiplication by any constant 3D local transform. The
child's independent absolute animation therefore equals `parent_abs * local_target` at every step,
keeping rigid children locked to their parent along exact 3D screw paths (circular arcs when the
scale stays constant) and fixed-point zooms without re-introducing a riding mode. A relative
half-turn of exactly 180 degrees is the exception, because its turn direction is undefined. Rounding
can then make parent and child turn opposite ways. No desktop animation turns that far today,
because visor yaws stay within 90 degrees.

## What this simplifies

Implementing this decision removes the following, which exists only because animations run in local
coordinates:

- The conversion on re-parenting: `AnimatedPlacement::rebase`, `reparent` on `LauncherPresenter` and
  `ProjectPresenter`, and `shown_placement` and `shown_matrix_transform` in
  [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs). `reparenting::apply` only moves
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
([ADR 0008](archive/0008-task-local-ui-contexts.md)). What has to change:

- **Handing over locations.** Each presenter of slot content and each project matrix gets a
  `StructuralLocation` from the animator instead of creating a raw `Handle<Location>` and mounting
  its own placement movement. Re-parenting calls `set_parent` on that handle.
- **Fading out a project.** [`TitleBarPresenter::fade_out`](../../desktop/src/projects/title_bar_presenter.rs)
  accepts a `keep: impl Any + Send + Sync` (mirroring `Movement::release_when_settled`), and
  `ProjectPresenter::fade_out` passes its `StructuralLocation` as `keep`. The project's location
  stays alive and continues any running motion for the exact duration of the header's fade, then
  drops through the normal `Drop` path. Even if the project's handle dropped earlier, the lifetime
  stage of [ADR 0040](0040-a-lifetime-stage-before-the-renderer-decides-when-scene-objects-end.md)
  would keep the scene location alive while the header referenced it, while passing `keep` also
  lets the project finish its motion smoothly during the fade.
- **Sizes.** `LauncherPresenter` updates its background rectangle directly when `set_placement` runs
  instead of animating its size, because a launcher's logical size is fixed to one slot extent and
  changes only on window resize when placements snap. Its existing movement keeps only its fade and
  background color animations.
- **Completion.** Nothing in the desktop reads the end of a placement animation today, so no
  completion event has to move.

Hit testing and the camera read layout placements, not presented transforms, so they stay as they
are. The camera's zoom is not a location in the tree, so the screen still shows the camera's
animation multiplied by the placements'. Interpolating the camera's distance by ratio keeps that
product even.

## Considered options

- **Keep a riding-versus-moving state machine inside `StructuralAnimator`.** An earlier draft of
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
  draw, clip, or fade subtrees ([ADR 0046](0046-projects-and-launchers-are-layout-stages.md)).
- **Decouple transform parentage from alpha parentage in `massive-scene` (`Location::transform_parent`).**
  Adding an optional `transform_parent` to `Location` would let a node keep its layout parent for
  inherited alpha while expressing its transform directly in `desktop_location` space. Using that
  to drop `StructuralAnimator` and pass desktop-absolute placements straight to presenters was
  rejected because it makes desktop presenters non-relative, breaking the local-only stage boundary
  of [ADR 0046](0046-projects-and-launchers-are-layout-stages.md). Using `transform_parent` inside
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
  routing in [ADR 0046](0046-projects-and-launchers-are-layout-stages.md), require `massive-renderer`
  and `massive-scene` to gain animation concepts, and create two animation systems for no current
  need.
- **Keep local animations with their fixes.** This is the state today, and it works. Interruptions
  cannot blend across nested levels without diverging, and each new kind of nesting or re-parenting
  risks another case like the three in Context.
