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

All three fixes are in place, and each one patches a consequence of the same cause: the animations
run in local coordinates, but what the user should see move smoothly is the absolute position.

## Decision

Structural animations of scene locations run in absolute space, in one structural animator in the
desktop. The scene keeps its location tree, and presenters keep setting local transforms relative
to their parents.

- **Presenters set targets, not animations.** A presenter hands its location to the animator. It
  then sets the location's local target and parent through the animator and says whether a change
  animates. It no longer owns a movement for its placement.
- **The animator animates absolute transforms.** For each location whose transform changes with
  an animation, the animator takes the absolute transform presented at that moment as the start.
  It composes the new local transform with the parent's absolute target to get the absolute target.
  It interpolates between the two. A location without an animation of its own rides on its parent,
  as today.
- **Re-parenting keeps the presented position by itself.** Moving a location under another parent
  changes neither its presented absolute transform nor the start of its next animation. The
  animator only sees a new parent and a new local target.
- **A changed target carries over to the running animations below it.** When a location's absolute
  target changes, each descendant with a running animation blends toward its new absolute target.
  A descendant without an animation of its own rides along and needs nothing. A blend ends when its
  newest animation ends, so a child never finishes before its parent. A child that starts riding
  again therefore starts where its parent's target puts it, and does not jump.
- **A snapping change snaps the running animations below it.** When a location's change does not
  animate, every descendant with a running animation snaps to its target as well. A window resize
  then does not leave children animating while their parent jumps.
- **Each location's path is its own.** No presented transform is the product of several running
  animations, so opposite scales, interrupted levels and re-parented levels cannot swing anymore.
  An interruption blends the running animation into the new one, because blending only affects the
  one location.

The animator is one movement in the desktop's movement runtime. It owns the scene location and
transform handles of the locations it animates, so it knows each one's parent and local target. On
every frame it advances the running animations and composes the absolute transform that each
location presents. It then writes back each local transform as the inverse of the parent's
presented absolute transform times the location's own. The renderer and the scene protocol stay as
they are, because the renderer keeps seeing plain transform updates.

Because the animator is a movement, it advances with the same animation time as every other
movement, keeps frames coming while it animates, and snaps single locations inside its value.

The animator animates transforms only. A placement also has a size, but sizes do not compose along
the location tree, so a size cannot swing the way nested transforms do. A presenter that draws its
size, such as a launcher drawing its background, keeps animating the size in its own movement, on
the same duration and curve. Alpha fades, colors and other values that do not nest stay in the
presenters' movements as well.

The animator lives in `massive-desktop`, not in `massive-animation`. It writes scene transforms,
and `massive-animation` does not depend on `massive-scene`. The desktop is its only user.

## The structural animator

This section sketches the animator's types and functions. Names and signatures may change in the
implementation, but the split of state and the steps should not.

### Types

```rust
/// The entry point through which presenters create the locations it animates. Its clones share
/// one movement.
#[derive(Clone)]
pub struct StructuralAnimator {
    movement: Arc<Movement<Structure>>,
}

/// A scene location whose transform the animator owns. The presenter keeps it in place of its
/// location handle. Dropping it removes the location.
pub struct StructuralLocation {
    id: Id<Location>,
    animator: StructuralAnimator,
}

/// The movement's value. It holds every location the animator knows.
struct Structure {
    nodes: HashMap<Id<Location>, Node>,
    /// The nodes that present an absolute transform of their own, so that a frame visits only
    /// them.
    moving: HashSet<Id<Location>>,
    /// The nodes that snapped in the change being processed. It is empty between changes.
    snapped: HashSet<Id<Location>>,
}

struct Node {
    /// The scene location. Its parent is the node's parent.
    location: Handle<Location>,
    /// The local transform the scene shows.
    transform: Handle<Transform>,
    /// The local target. It is `None` until the first target arrives.
    target: Option<Transform>,
    presentation: Presentation,
    /// The node is removed as soon as it rides.
    releasing: bool,
}

enum Presentation {
    /// The node shows its local target under its parent.
    Rides,
    /// The node shows an absolute transform of its own, animated toward its absolute target.
    Moves(Animated<Transform>),
}
```

All transforms are the scene's transforms, pivoted at the origin of the location's rectangle. Those
are what the scene composes along the tree, and `Interpolatable for Transform` already zooms about
the fixed point between two of them.

Absolute means relative to a frame. A frame is a location the animator neither knows nor moves,
such as the desktop's location that the root project hangs under. A node whose parent is a frame
is a top node, and its absolute transform is its local one. `set_parent` accepts only a
`StructuralLocation`, so re-parenting never moves a node into another frame, and every absolute
transform that the animator compares is relative to the same frame.

### Entry points

```rust
impl StructuralAnimator {
    /// Mounts the animator's movement. The desktop creates one and hands clones to the presenters
    /// of slot content.
    pub fn new() -> Self;
    /// Creates a top node under `frame`.
    pub fn insert_top(&self, frame: Id<Location>) -> StructuralLocation;
    /// Creates a node under `parent`.
    pub fn insert_under(&self, parent: &StructuralLocation) -> StructuralLocation;
}

impl StructuralLocation {
    pub fn id(&self) -> Id<Location>;
    /// Sets the local target. The first target is shown at once, unless `show_at` came first.
    pub fn set_target(&self, target: Transform, animate: bool);
    /// Shows the location at `local` before its first target, so that the first target animates
    /// from there. A new group starts at the bounds of its slots this way.
    pub fn show_at(&self, local: Transform);
    /// Moves the location under `parent` and keeps it where it is shown.
    pub fn set_parent(&self, parent: &StructuralLocation);
    /// Removes the location once its animation has ended. A project that fades out uses it.
    pub fn release_when_settled(self);
}
```

`insert_top` and `insert_under` create the scene location and its transform at once, so that the
presenter knows the id and can attach its visuals and children in the same call. They then move
the two handles into the movement. Every other entry point queues a `modify` on the movement.
`Drop` queues the removal, which drops the handles, and the scene removes the location.

A presenter's `set_placement` calls `set_target` with its placement's transform pivoted at the
origin, and keeps the size for itself. Re-parenting calls `set_parent`, and nothing else.

### A change

Each modify applies its change to the node and then runs `retarget`.

- **`set_target`** stores the target. The first target, and a target that does not animate, snap.
  Any other target pins the node.
- **`show_at`** pins the node at its parent's presented absolute transform times `local`.
- **`set_parent`** pins the node while it still hangs under its previous parent, and then switches
  the scene location's parent. Pinning first keeps the presented absolute transform.

Three internal steps carry the rules:

- **Pinning** turns a riding node into a moving one, at the absolute transform it presents. What it
  shows does not change. A moving node is pinned already, and a node that was never shown has
  nothing to pin. Both stay as they are.
- **Snapping** turns a node into a riding one, adds it to `snapped`, and writes its local target to
  the scene.
- **`retarget`** visits each moving node. If one of its ancestors is in `snapped`, the node snaps
  too. Otherwise it composes its absolute target from its local target and the absolute targets of
  its parents. When that differs from the target of its animation, it animates toward it with
  `Animated::animate_with`, which blends with the running animation. A node whose parent has no
  target yet keeps its pinned transform until a later change places the parent. At the end,
  `retarget` clears `snapped`.

`retarget` runs in every modify, not once per frame. Starting an animation needs the animation
allocator, which records when the animation ends so that frames keep coming, and only a modify
receives one. The cost per change is the number of moving nodes times the nesting depth. Composed
transforms are memoized within one `retarget`, so siblings and deeper descendants reuse them. The
walk up from each moving node also finds a grandparent that changed while the parent in between
rides along, so no list of children is needed.

### A frame

The movement's apply closure runs on every frame while an animation runs, and after each modify.

1. Each moving node's animation proceeds to the frame's time.
2. A node whose animation has ended rides again and writes its local target. Any other moving node
   writes the inverse of its parent's presented absolute transform times its own. A node whose
   parent has no presented transform yet is skipped. Its parent gets placed by a later change in
   the same transaction.
3. A releasing node that rides is removed.

Riding nodes are not visited. The renderer composes them under their parents, as today. A snap of
the whole movement, which no presenter needs, ends every animation and lets every node ride.

The presented absolute transform of a moving node is its animation's current value. That of a
riding node is its parent's presented absolute transform times its local target. Both are
memoized within one frame.

## What this simplifies

Implementing this decision removes the following, which exists only because animations run in
local coordinates:

- The conversion on re-parenting: `AnimatedPlacement::rebase`, `reparent` on `LauncherPresenter` and
  `ProjectPresenter`, and `shown_placement` and `shown_matrix_transform` in
  [reparenting.rs](../../desktop/src/desktop_system/reparenting.rs). `reparenting::apply` would only
  move the hierarchy node and attach the scene location to the new matrix.
- `presented_placement` on the slot content, project, and matrix presenters, and
  `MovementRuntime::inspect`, through which they read their presented placement for the conversion.
  `grouping::slot_bounds` would read placements.
- The matrix's start at the inverse of its project's start (`matrix_start`). A new group would start
  at the bounds of its slots, and its matrix at its placement, like any other location.
- The rule that `AnimatedPlacement` replaces a running animation instead of blending it. Each
  location could blend again, and an interruption would no longer change the speed abruptly.
- The fixed-point zoom and the ratio interpolation as a correctness measure. They could stay because
  ratio steps look even when zooming, but no product of animations depends on them anymore.
- The per-presenter placement movements and `AnimatedPlacement` itself, with their mounting, their
  `set_placement` helpers, and the first-placement rule that each presenter repeats.

## Feasibility

The desktop already keeps every location's parent and local transform in the scene's handles, so
the animator can compose start and target transforms without the renderer. Because the animator
is a movement, the animation clock, requests for frames, and snapping need nothing new
([ADR 0008](archive/0008-task-local-ui-contexts.md)). What has to change:

- **Handing over locations.** Each presenter of slot content and each project matrix gets its
  location from the animator instead of creating it and mounting a movement of its own.
  Re-parenting tells the animator the new parent.
- **Sizes.** A launcher keeps animating its size for its background in its own movement.
- **Completion.** Nothing in the desktop reads the end of a placement animation today, so no
  completion event has to move along.

Hit testing and the camera read placements, not presented transforms, so they stay as they are. The
camera's zoom is not a location in the tree, so the screen still shows the camera's animation
multiplied by the placements'. Interpolating the camera's distance by ratio keeps that product even.

## Considered options

- **The animator in the renderer's location resolution.** The renderer already composes the
  presented transform of each location, and an animator there would keep animating while the
  desktop's task is stalled. But movements would still run in the desktop and need the same
  animation time, so each submission would have to carry the time of its animation cycle. The
  renderer applies a submission one frame after the tick it was built for, so animating at its own
  vblank would put structural animations a frame ahead of movements. Transform changes in the scene
  protocol would need to say whether they animate. And the renderer resolves a location only when
  it changes, so every running animation would have to invalidate its subtree on every frame. That
  makes two animation systems with a clock shared between them, while nothing asks for animations
  that survive a stalled task.
- **A flat scene for slot content.** Launchers and projects would hang directly under the desktop's
  location with absolute transforms, which solves the same problems. But every change of a project
  would have to update every slot below it, because nothing rides on its parent anymore, and the
  scene would lose the structure that hit testing and the renderer use.
- **Keep the local animations with their fixes.** This is the state today, and it works. Each new
  kind of nesting or interruption can bring another case like the three above.
