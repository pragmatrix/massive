# Structural animations run in the renderer

## Status: accepted, implemented

Supersedes [ADR 0049](0049-structural-animations-lift-into-camera-space-while-moving.md). Revises
the considered option "Run the animator in the renderer's location resolution" of
[ADR 0048](0048-structural-animations-run-in-absolute-space.md), which this ADR adopts. Keeps
ADR 0049's motion model. A moving location travels along one `Sim(3)` path in camera space toward
`V_target * W_target`, its children move with it, and it is shown under its parent again once
everything above it has settled. What changes is where that motion runs, and what the desktop has
to know for it.

## Context

The structural animator of
[ADR 0049](0049-structural-animations-lift-into-camera-space-while-moving.md) keeps `Structure`, a
model of every managed location in one flat table. Each entry holds the location's parent, its
local target, and whether it is attached or lifted. The table mirrors the parent tree that the scene
already holds in each `Location`.

The copy is not only needed while something moves. A location that starts moving takes off from
where it is shown, which is the camera's view times the presences of all its ancestors. Its target
is the camera's target view times the targets of all its ancestors. Both depend on ancestors that
are settled, so the model must hold the whole tree at every commit.

The renderer already holds all of this. Its `Scene` keeps every location with its parent, and
`LocationTransforms` resolves each location's transform, alpha and space
([location_matrices.rs](../../renderer/src/scene/location_matrices.rs)). The desktop keeps its copy
only because it cannot read the renderer's state.

Removing the copy on the desktop side does not work well. Settled locations could be read back from
their scene handles, and only lifted locations kept in the animator. The handles would then become
state instead of output, which adds rules about when they are written, and every read would have to
check the lifted entries before the handles. The desktop would also still need a registry of every
location's handles, because a location names its parent only by id.

## Decision

Animations run in the renderer, which resolves them from the scene it already holds. The desktop no
longer models the location tree. It writes each location's final values and says, per change, how
the renderer should show the change. The [glossary](../../GLOSSARY.md) defines **structural
animation**, **location transition**, **motion** and the terms of the animation cycle.

### Why the renderer

The renderer is the only place that knows every location's parent, value and presented presence
without a copy. ADR 0048 rejected animating in the renderer for five reasons. None of them holds for
this design.

- **One frame ahead of desktop movements.** That happens only when the renderer animates at its own
  vblank. Here, each submission carries the animation time of its cycle, and the renderer evaluates
  animations at that time. Animations and desktop movements therefore stay in step.
- **Animating while the desktop task is stalled.** This was offered as a benefit, not a requirement.
  Animations advance only when the desktop submits, as structural animations do today.
- **Live positions hidden from the desktop's connector routing (ADR 0046).** The desktop reads no
  live structural positions. `Structure` exposes only whether the camera animates, and the animator
  only writes scene handles. ADR 0046 also states that the desktop knows nothing about connectors.
  Hit testing reads layout placements and the camera in `RenderGeometry`
  ([hit_tester.rs](../../desktop/src/hit_tester.rs)), and both stay on the desktop side.
- **Animation concepts in the renderer and the scene.** They are limited to `massive-motion`, which
  holds only how a value moves (see below), and to one new scene change.
- **Two animation systems.** The renderer and the desktop use the same motion code from
  `massive-motion`. Only the animation cycle stays on the desktop side, where it already is.

### Animations in the renderer

The renderer keeps `StructuralAnimations`, which holds one `Animation` per animating location. An
entry exists only while its location is animating. An animation moves the location's presence, its
transform and its alpha together, as ADR 0049 does. Composing an animating location's alpha with
the current alphas of its ancestors would show ghosts. A ghost is content that is hidden at both
ends of an animation but shows halfway. A child that fades out while its parent fades in is such a
ghost, because the two alphas multiply to a quarter at the midpoint.

- **Start.** Before the renderer writes the values of a location transition, it reads where the
  location is shown. For an animating location, that is the animation's current value. For any
  other location, it is the last presented camera view times the presence that the values written
  so far resolve to.
- **Target.** An animation aims at `V_target * W_target`. `V_target` is the camera's target view.
  `W_target` is the location's world presence, composed from the values last written to the scene
  objects by walking up its parents and ignoring any animations. After each batch, every animation
  recomputes its target. When the target changed, the animation blends into a new path that starts
  at the batch's animation time, with the animation's own timing.
- **Showing.** An animating location resolves to its animation's current value in
  `LocationSpace::Camera`. Its children compose with that value through the renderer's normal
  resolution and inherit the camera space, as ADR 0049's attached children of a lifted node do.
  Nothing is re-parented in the scene.
- **Ending.** An animation ends once its motion has settled, the camera has settled, and no ancestor
  is animating. The ancestor check walks up the scene's parents and looks each one up in
  `StructuralAnimations`. A child whose animation ended while its parent still animates would
  otherwise jump from its camera-space target to its parent's current presence.

### Location transitions in the scene protocol

`SceneChange` and `RenderSceneChange` gain `LocationTransition`. It is one change that writes a
location and its transform, and its kind says how the renderer shows the new values.
`Handle<Location>::transition` stores both values in the location's and the transform's handles and
sends the change into the task's change queue. The lifetime stage counts the location's references
as it does for an update of the location. If the location ends at the end of the batch, the renderer
drops its animation.

```rust
pub struct LocationTransition {
    pub id: Id<Location>,
    pub location: Location,
    /// The value of the transform `location` refers to.
    pub transform: Transform,
    pub kind: TransitionKind,
}

pub enum TransitionKind {
    /// The location animates from where it is shown to its new presence.
    Animate(TransitionTiming),
    /// The location animates to its new presence from `from_local`, relative to its parent, at the
    /// alpha of its new presence.
    AnimateFrom {
        from_local: Transform,
        timing: TransitionTiming,
    },
    /// The location follows the animation of `leader`, a location below it.
    Follow { leader: Id<Location> },
    /// The location and every location below it show their presences at once, and their animations
    /// end.
    SnapSubtree,
}
```

The renderer applies the changes of a batch in their order. A location transition takes one step:

1. The renderer reads where the location is shown, which is where an `Animate` starts.
2. It writes both values.
3. It starts, retimes, follows or ends the location's animation. `AnimateFrom` starts relative to
   the new parent. `SnapSubtree` ends the animations of the location and of every location below
   it. A transition that comes later in the batch starts a new one.

A change without a location transition takes effect at once for that location only. If it writes an
animating location after the location's latest transition, the animation ends. Each location
transition and the plain changes after it get versions of their own, so the renderer tells this from
the versions of the location's values. Animations below it keep animating and retarget. Writers that
know nothing about animations, such as instances, therefore never disturb them.

The values and the kind travel in one change for three reasons:

- The renderer reads the start, writes the values and starts the animation in one step, in the
  order of the scene changes. A kind sent apart from the values would make it capture every start
  before it applies a batch and match the kinds to the writes after.
- A move often changes only the location's transform, which is a separate `Transform` object. The
  change carries both values, so the move still belongs to the location.
- A kind applies to one change. Stored in the `Location` value, it would stay there and apply to
  every later change until a second write removed it.

### Timing travels with each transition

```rust
pub struct TransitionTiming {
    pub start_time: Instant,
    pub duration: Duration,
    pub interpolation: Interpolation,
}
```

- The desktop takes `start_time` from `allocate_animation_time(duration)`
  ([animation_coordinator.rs](../../animation/src/animation_coordinator.rs)). That call also keeps
  the desktop's animation cycles running until the animation ends, so the desktop submits on every
  cycle while animations run.
- `RenderSubmission` gains `animation_time`, the time of the cycle that built it. The renderer
  evaluates animations at the animation time of the latest submission it applied.
- While animations run, only refresh cycles advance the animation time. Between them, the desktop
  runs event processing cycles, such as for input, which keep the animation time of the cycle before
  them. Desktop movements advance only in refresh cycles, and animations and the camera must not
  run ahead of them.
- Each transition carries its own start time, because `AsyncWindowRenderer` merges several
  submissions into one scene change batch before a redraw.
- The duration that keeps the desktop's cycles running is the duration the renderer animates with.
- Each `Animation` stores its timing for retargets that come without a transition of their own, such
  as a moving ancestor or a new camera target. Whatever caused such a retarget allocated its own
  animation time, so the desktop keeps submitting long enough.

### The camera stays in the desktop

The desktop needs the live camera in three places. A gesture freezes the camera at the presented
view ([camera_presentation.rs](../../desktop/src/desktop_system/camera_presentation.rs)). Each
submission carries the presented camera ([desktop.rs](../../desktop/src/desktop.rs)). Hit testing
reads it through `renderer.geometry()`.

- `CameraPresentation` holds the camera's `Animated<Transform>` for the view transform `V`
  directly, not inside a movement. A movement's runtime owns its value, so `CameraPresentation`
  would have to read the presented camera back through a shared slot. Held directly, the presented
  camera is the animated value at the cycle's animation time. `Freeze` reads it there, and the
  submission takes it from there.
- The camera starts its animation with an allocator from the task's animation coordinator, so the
  desktop's animation cycles keep running while the camera moves.
- The camera has settled when the presented view equals the target view.

`RenderSubmission` changes in two fields.

- `camera_update: Option<CameraUpdate>` carries the presented camera together with its target, the
  view the camera animation heads for, which is the `CameraPresentation`'s target. One value holds
  both, because the desktop reads them from the same cycle and the renderer reads them together. The
  renderer needs the target for three things. An animation aims at `V_target * W_target`, the place
  the location will be shown once the camera and the layout have settled. Aiming at the presented
  view instead would chase a target that moves every frame, and the animation would leave its single
  `Sim(3)` path, which is what ADR 0049 measured as an 80 px swing. An animation ends only once the
  camera has settled, which the renderer reads from the presented view equaling the target view. A
  `Freeze` sets the target to the presented view, and the changed target retargets every animation
  toward the frozen view. Without a camera update, the renderer keeps the last one it received.
- `animation_time: Instant` is the animation time of the cycle that built the submission. Every
  animated value of the desktop used it in that cycle, including the presented camera in
  `camera_update`. The renderer evaluates animations at this time, so a submission's camera and its
  animations show the same instant. Content that moves with the camera and animating content
  therefore never drift apart by a frame. The renderer's own clock would not do, because it applies
  a submission one frame after the tick the submission was built for. A transition's `start_time`
  comes from the same clock, so an animation starts exactly at its start in the submission that
  carries its transition. When several submissions are merged before a redraw, the renderer uses the
  newest animation time, as it uses the newest camera.

Today the render thread receives only `ViewProjections`, which already include the perspective and
cannot give back `V` without loss ([window_renderer.rs](../../shell/src/window_renderer.rs)).
`RenderThreadSubmission` therefore also forwards both cameras' view transforms and the animation
time. `AsyncWindowRenderer` keeps the last target camera beside its `RenderGeometry`, so both views
are always forwarded.
- A camera snap sends `SnapSubtree` for the desktop's root location. It ends every animation, as a
  camera snap does today. The desktop synchronizes the camera after it applies the placements, so
  the snap also ends the animations that the placements of the same transaction start.

### `Presence` moves to `massive-scene`

`StructuralLocation` in the desktop and `Animation` in the renderer both use `Presence`, so it
leaves the desktop. It moves to `massive-scene`, next to `Location` and `ResolvedLocation`, which
already pairs a resolved transform with an alpha. It keeps its fields,
`Presence::new(transform, visible)`, `From<Transform>`, its composition by `Mul`, and its
`Interpolatable` implementation.
`massive-scene` depends on `massive-motion` for `Interpolatable` as well.

### `StructuralLocation`

`StructuralLocation` stays the desktop's interface to a location that layout places. It owns its
scene handles and keeps no other model.

```rust
pub struct StructuralLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
    /// Whether layout has placed this location yet. Until then, its transform is the one it was
    /// created with, which no layout chose.
    placed_by_layout: bool,
}

impl StructuralLocation {
    pub fn new_root() -> Self;
    pub fn id(&self) -> Id<Location>;
    pub fn insert_child(&self) -> Self;
    pub fn insert_child_from(&self, location: Handle<Location>, transform: Handle<Transform>) -> Self;
    pub fn set_presence(&mut self, presence: Presence, animate: bool);
    pub fn animate_in_from(&mut self, start: Transform, presence: Presence);
    pub fn reparent(&mut self, new_parent: Id<Location>);
    pub fn snap_subtree(&mut self);
}
```

Each call with a kind below sends the location's values as a location transition of that kind. A
call without one writes the handles.

| Call | Location transition |
|---|---|
| `set_presence`, the first placement | none, so the location appears at its presence |
| `set_presence` with `animate` | `Animate`, if the presence changed |
| `set_presence` without `animate` | `SnapSubtree` |
| `animate_in_from` | `AnimateFrom` with `start`, as the first placement |
| `follow` | `Follow` with the leader, as the first placement |
| `reparent` of a placed location | `Animate`, so the location animates from where it was shown under its old parent |
| `reparent` of an unplaced location | none, because it was never shown at a placement |
| `snap_subtree` | `SnapSubtree`, which the desktop sends on its root when the camera snaps |

- Presenters build a `Presence` with `Presence::new(transform, visible)`, so `StructuralLocation`
  knows nothing about placement visibility.
- The initial parent is given at construction, through `insert_child` or `insert_child_from`.
  `reparent` only moves a live location, as grouping and ungrouping do.
- `animate_in_from` replaces `show_at`. Presenters already hold the start in `entering_from` and
  call `show_at` right before the first target
  ([project_presenter.rs](../../desktop/src/projects/project_presenter.rs),
  [instance_presenter.rs](../../desktop/src/instance_presenter.rs)), so the start becomes an
  argument of the same call.
- A first placement sends no transition for two reasons. An animation would start at the creation
  transform, so a new project would animate in from its parent's origin. A `SnapSubtree` would end
  the animations below it. When slots are grouped, one transaction creates the group's location,
  re-parents the slots into it, and places the group for the first time. The slots' animations must
  continue into the group.
- A new location is shown at its creation transform from the start. Nothing holds it back until its
  ancestors are placed, and the desktop's root needs no placement of its own.
- An animated `set_presence` that changes nothing sends no transition. The renderer would otherwise
  start an animation from `V * W` toward `V_target * W` while the camera moves, and the location
  would leave the camera's motion although it did not move.
- The methods that write take `&mut self`, because handles write through `&mut`. So the presenters'
  `reparent(&self)` becomes `reparent(&mut self)`.
- `reparent` names the new parent by id. Re-parenting moves a project's slot into another
  project's matrix, and both presenters live in the same map, which cannot lend one mutably while
  it lends the other.
- Every call that sends a transition allocates animation time, so it needs a live frame. The
  desktop transacts inside a frame. `task_context::allocate_animation_time` becomes public for it.

Both handles exist before the first placement, although the transform's value means nothing yet.
The location must exist, because other objects attach to its id at construction. A project attaches
its header and creates its matrix location, a launcher creates its fade location and background,
and an instance's content and view locations exist from spawn. The transform must exist, because a
`Location` names its transform by id and cannot exist without one
([objects.rs](../../scene/src/objects.rs)). Creating the transform lazily would need a shared
identity transform and a switch at the first placement. That would save one handle per unplaced
location and add a second state to every location.

The desktop module `structural_animator` goes away. `StructuralLocation` moves to
`desktop/src/structural_location.rs`, and the camera's animation moves into `CameraPresentation`.

### `massive-motion` is split off `massive-animation`

The renderer needs how a value moves, but not the animation cycle. `massive-animation` is therefore
split along its module dependencies.

- `massive-motion` holds `interpolatable`, `interpolation`, `blended_animation` and `animated`,
  including `AnimationProgress` and the `AnimationAllocator` trait. It depends only on
  `massive-geometry`, and on `web-time` for wasm. The renderer starts an animation with
  `Animated::animate_at`, which takes an explicit start time and no allocator.
- `massive-animation` keeps `animation_coordinator`, `movement_runtime` and `TimeScale`. It depends
  on `massive-motion` and does not re-export its types.
- `massive-renderer` depends on `massive-motion` for animations. `massive-scene` depends on it for
  the `Interpolation` in `TransitionTiming` and for `Presence`'s `Interpolatable` implementation.
  Both edges point down a layer.

## Consequences

- `Structure`, `ScenePlacement`, `StructuralAnimator` and its task-local go away. `Structure`'s
  rules and tests move into the renderer's animation module
  ([structural_animations.rs](../../renderer/src/scene/structural_animations.rs)). The tests drive a
  `SceneState` with scene changes and frames.
- `massive-renderer` exports `SceneState`, its CPU-side scene, so the desktop's system tests can
  check where the renderer shows a location while animations run.
- The scene protocol gains a change kind, and both submission types gain fields.
- A location's handles always hold its final values. The scene no longer shows a moving location
  under `LocationSpace::Camera`.

## Known limitation

Presenters and their locations exist before layout places them, because layout measures the
presenters ([layout_effects.rs](../../desktop/src/desktop_system/layout_effects.rs)). Every new
location therefore starts with a creation transform that no layout chose. That is the only reason
for `placed_by_layout`. A location created in one transaction and placed in a later one is shown at
its creation transform in between. An instance's locations are created at spawn and placed only
after the instance's first submission, but its content stays at alpha 0 until it fades in. Removing
this state belongs to the layouter, which would have to place locations as they are created.

## Follow-up: one animation clock

`animation_time` often makes a round trip through the renderer. While animations run, the render
thread takes the vblank time right after it acquires the surface texture and sends it to the desktop
in an `ApplyAnimations` message ([window_renderer.rs](../../shell/src/window_renderer.rs)). The
desktop starts its refresh cycle at that time ([desktop.rs](../../desktop/src/desktop.rs)), and this
ADR sends the same time back to the renderer in the submission. Animation time therefore
originates in the renderer, passes through the desktop, and returns. This may be an opportunity to
keep the animation clock in the renderer, or to unify how the renderer and the tasks get animation
time. This ADR does not change the clock. It only carries the time the cycle already uses.

## Follow-up: motions that need no refresh cycle

The renderer could run more motions than the structural animations, and advance them at each
display refresh without the task that started them. Nothing here is decided.

Today, every motion depends on the refresh cycles of its task, including the motions the renderer
runs. The desktop's `allocate_animation_time` keeps the desktop's cycles running, and the renderer
evaluates at the animation time of the latest submission (see "Timing travels with each
transition"). While a task animates, only refresh cycles advance its animation time. The report
that a task animates travels from its animation coordinator through the desktop to the render
thread, and the `ApplyAnimations` messages travel back. If one of them fails to arrive, the task's
motions stop.

With the animation clock in the renderer (see "Follow-up: one animation clock"), a task could hand
over a value's target and timing, as a location transition does, and the renderer would advance the
motion by itself. The renderer then knows from its own state that something moves, and until when.
A task whose motions all run this way needs no refresh cycles, and nothing has to report that it
animates.

Two limits are known.

- A task that needs the animated value itself still needs refresh cycles. A movement reports its
  completion, the camera stays in the desktop (see "The camera stays in the desktop"), and an
  application may decide from an animated value what it draws.
- A motion that the renderer advances at its own display refresh runs one refresh ahead of the
  values a task animates. This ADR evaluates at the submission's animation time to avoid that (see
  "Why the renderer"). The two kinds of motion therefore cannot be mixed where they have to stay in
  step.

The [out-of-process plan](../out-of-process-applications-plan.md) keeps animations driven by the
application and names interpolation on the desktop's side as a fallback. This follow-up goes one
step further, to the renderer.

## Considered options

- **Keep the animator in the desktop, with entries only for lifted locations.** Settled locations
  would be read from their scene handles. Rejected for the reasons in Context. The handles become
  state, writes must be timed, and reads must check lifted entries first.
- **Track in the renderer whether a location has been placed.** `StructuralLocation` would keep no
  state, and the renderer would gain the rule that a creation value is never a start. Rejected,
  because the problem belongs to the layouter, not the renderer. The renderer's Create alone does
  not settle it, because an instance's location is created frames before its first placement.
- **Create a `StructuralLocation` only at its first placement.** Presenters would hold an
  `Option<StructuralLocation>`. Rejected. Everything attached at construction would move to the
  first placement or be re-parented, the instance's locations exist from spawn, a parent would have
  to be placed before its children, and every reader of a presenter's location would handle its
  absence.
- **Animate the camera in the renderer too.** Rejected, because the desktop needs the live camera
  for `Freeze`, hit testing and each submission.
- **A change without a location transition snaps the subtree.** It matches today's non-animated
  target. But a first placement would need a transition of its own to snap only its location, and
  any plain write above an animation would end it.
- **A change without a location transition retargets a running animation.** Behavior would then
  depend on whether an animation happens to run, and nothing could snap without a transition.
- **Send only the kind, as a change of its own after the writes.** The renderer would capture the
  start of every location that gets one before it applies a batch, and the kind would apply to
  whatever the batch writes. Rejected. The renderer would match kinds to writes over the whole
  batch, so the order of the changes would not count. A `SnapSubtree` would end
  animations that start after it, and `Follow` would wait for the whole batch.
- **One timing setting on the renderer.** Rejected, because the duration the desktop allocates and
  the duration the renderer animates with would be two copies.
