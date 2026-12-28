# Structural animations run in the renderer

**Solves:** Structural animations run in the renderer, which already holds the scene, so the desktop
only says where things end up and keeps no copy of the location tree.

## Status: accepted, implemented

Supersedes [ADR 0049](0049-structural-animations-lift-into-camera-space-while-moving.md). Revises
the considered option "Run the animator in the renderer's location resolution" of
[ADR 0048](0048-structural-animations-run-in-absolute-space.md), which this ADR adopts. A moving
location travels along one `Sim(3)` path toward its target, its children move with it, and it is
shown under its parent again once everything above it has settled. The path runs in the space of
the location's root, as in ADR 0048, and not in ADR 0049's camera space (see "Animations run in
world space"). What changes beyond that is where the motion runs, and what the desktop has to know
for it.

Amended by [ADR 0052](0052-controls.md), which is implemented. Snap scopes replace the
root snap, the `SnapPresentation` effect, `TransitionKind::SnapSubtree` and the `animate`
parameter of `set_presence`, which the listings below still show. ADR 0052 also
removed `StructuralLocation` and `TransitionKind::AnimateFrom`.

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
([location_matrices.rs](../../../renderer/src/scene/location_matrices.rs)). The desktop keeps its copy
only because it cannot read the renderer's state.

Removing the copy on the desktop side does not work well. Settled locations could be read back from
their scene handles, and only lifted locations kept in the animator. The handles would then become
state instead of output, which adds rules about when they are written, and every read would have to
check the lifted entries before the handles. The desktop would also still need a registry of every
location's handles, because a location names its parent only by id.

## Decision

Animations run in the renderer, which resolves them from the scene it already holds. The desktop no
longer models the location tree. It writes each location's final values and says, per change, how
the renderer should show the change. The [glossary](../../../GLOSSARY.md) defines **structural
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
  only writes scene handles. The revised
  [ADR 0046](../0046-projects-and-launchers-are-layout-stages.md) keeps connectors in
  `LauncherControl`'s connector overlay and defers live connector position tracking under ADR 0050
  to a dedicated amendment before Step 4. Hit testing reads layout placements and the camera in
  `RenderGeometry` ([hit_tester.rs](../../../desktop/src/hit_tester.rs)), and both stay on the
  desktop side.
- **Animation concepts in the renderer and the scene.** They are limited to `massive-motion`, which
  holds only how a value moves (see below), and to one new scene change.
- **Two animation systems.** The renderer and the desktop use the same motion code from
  `massive-motion`. Only the animation cycle stays on the desktop side, where it already is.

### Animations in the renderer

The renderer keeps `StructuralAnimations`, which holds one entry per animating or following
location. An entry exists only while its location is animating or following. Either an `Animation`
of the location's own moves it, or the animation of its leader (see "Followers" below). An animation
moves the location's presence, its transform and its alpha together, as ADR 0049 does. Composing an
animating location's alpha with the current alphas of its ancestors would show ghosts. A ghost is
content that is hidden at both ends of an animation but shows halfway. A child that fades out while
its parent fades in is such a ghost, because the two alphas multiply to a quarter at the midpoint.

- **Start.** Before the renderer writes the values of a location transition, it reads where the
  location is shown. For an animating or following location, that is its animation presence. For
  any other location, it is the presence that the values written so far compose to, up to the
  location's root.
- **Target.** An animation aims at `W_target`, the location's presence in the space of its root,
  composed from the values last written to the scene objects by walking up its parents and ignoring
  any animations. Every animation recomputes its target after a scene change batch that wrote a
  location, a transform or a location transition. A batch that changes only visuals keeps the
  targets.
  When the target changed, the animation blends into a new path that starts at the frame's
  animation time, with the animation's own timing.
- **Showing.** An animating location resolves to its animation presence in the space of its root.
  Its alpha is clamped into `[0, 1]` there, because an interpolation that overshoots can carry it
  outside. Its children compose with that presence through the renderer's normal resolution.
  Nothing is re-parented in the scene.
- **Ending.** An animation ends once its motion has settled and no ancestor is animating. The
  ancestor check walks up the scene's parents and looks each one up in `StructuralAnimations`. A
  child whose animation ended while its parent still animates would otherwise jump from its target
  to its parent's current presence.

The scene's table of animation presences is the only place where an animation presence is kept.
`apply_transition` writes a location's start, or a follower's first presence, into it at the
transition's version. `StructuralAnimations::advance` writes every presence that changes while it
steps and ends the entries, at a version it opens only when the first presence changes. A step that
moves nothing therefore resolves no location again. The start of a later transition and the
renderer's resolution both read the table.

#### Animations run in world space

An animation knows nothing about the camera. The renderer shows animating and resting locations
under the same presented camera, so a camera that is retargeted, blends into a new move, or freezes
moves an animating location together with everything around it. A location that animates in place
relative to its launcher, such as a collapsing visor, therefore stays on its launcher's row while
the camera moves on (`a_visor_stays_on_its_row_while_the_camera_is_retargeted`).

The price is a bent path on screen when the layout moves a location while the camera zooms or pans
sideways. On screen, the location moves along the camera's path times its own, which is one screw
only where the two motions commute. Measured in December 2026, the grouped launchers of a grouping
leave one screw by 6 to 36 px in an 800x600 window and by 27 to 137 px at 3024x1964. Navigating
sideways between visors bends by 31 to 226 px at 800x600, and Cmd+Esc by 205 px at 3024x1964.
Vertical navigation stays clean, because a vertical pan commutes with the layout's moves. Content
that the camera keeps framed stays still, because the camera and the layout animate with the same
duration and interpolation from the same transaction.

Every animating location the desktop has today hangs below the world root. One below the camera
root animates in camera space. An animation cannot carry a location from one root's space into
the other's.

#### Followers

A location transition of kind `Follow` makes its location a follower of its leader, a location
below it. A new group follows the content of one of its slots this way, so the group and its slots
cannot drift apart.

- **Start.** A follower stays where it is shown until the next `advance`, because its leader may
  start animating, or move below it, later in the same scene change batch.
- **Presence.** From then on, the follower's presence is derived from the leader's animation
  presence and the local transforms between the two. Those are the final values, so the follower
  shows its own presence exactly when the leader reaches its target. The follower's alpha is its
  own times that of what is above it, animations included, because the leader's animation carries
  the leader's alpha.
- **Below a follower.** A follower counts as animating for the locations below it while its
  leader's animation runs, so their animations do not end early.
- **`Animate` on a follower** that keeps its alpha starts nothing and drops its timing. A follower
  has no motion of its own, and its new values reach the leader's animation through the composition.
  When the alpha changes, the following ends, and the location animates on its own from where it is
  shown. Otherwise a control that turns invisible while it follows would vanish at once.
- **The leader gets another place in the follower**, or moves out of it. The following ends, and
  the follower animates from where it is shown to its own place, with the timing of the leader's
  animation. Following on would fit the follower around the leader's new place at once. A project
  whose leading slot moves into a new group would then jump to twice its size.
- **Ending.** Following also ends when the leader's animation ends, even when an `AtOnce` ends it
  early.
- **Known problem: a leader that follows another location.** It has no animation of its own, so the
  following ends, and the follower jumps to its final place at once. This happens when Cmd+G is
  pressed twice within the animation's duration while a project is focused and the project around it
  holds nothing else. The header of the project around it then jumps by about 200 pixels. It was
  found on 2026-12-23 and left as it is, because it is rare and only grouping and ungrouping use
  followers. The fix is to derive the follower's presence from the whole chain of leaders, up to the
  one that animates.
- **Known problem: a leader that is deleted.** The following ends with it, and the follower jumps to
  its final place at once. This happens when a launcher is grouped with Cmd+G and removed with
  Cmd+Shift+W within the animation's duration. The header of the new group then jumps, by about 150
  pixels right after the grouping and by less the later the launcher is removed. When the project
  around the group holds nothing else, its header jumps, too. The fix is to let the follower animate
  from where it is shown, with the timing of the deleted leader's animation.
- **Why both stay.** A fix for both was tried on 2026-12-28 and dropped. It worked, but following a
  chain of leaders, which can also form a ring, took too much code for two rare jumps.
- **Known problem with an unknown cause.** When a launcher is removed with Cmd+Shift+W and a project
  is ungrouped with Cmd+Shift+G within about 0.3 seconds, headers can jump vertically by 16 to 150
  pixels. It was found on 2026-12-28 in 3 of 150 random command sequences. The fix above did not
  remove it.

### Location transitions in the scene protocol

`SceneChange` and `RenderSceneChange` gain `LocationTransition`. It is one change that writes a
location and its transform, and its kind says how the renderer shows the new values.
`RenderSceneChange` keeps it apart from the render changes of scene objects, which it holds as
`Object(RenderObjectChange)`.
`Handle<Location>::transition(transform_handle, parent, presence, kind)` builds the `Location` from
the parent, the transform handle's id and the presence's alpha. It stores both values in the
location's and the transform's handles and sends the change into the task's change queue. The
lifetime processor counts the location's references as it does for an update of the location. If the
location ends at the end of the batch, the renderer drops its animation.

```rust
pub struct LocationTransition {
    pub id: Id<Location>,
    pub location: Location,
    /// The value of the transform `location` refers to.
    pub transform: Transform,
    pub kind: TransitionKind,
}

pub enum TransitionKind {
    /// The location shows its new presence at once, and its own animation ends. The animations
    /// below it keep running, and what they move stays visible even when this location turns
    /// invisible.
    AtOnce,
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

The renderer applies the changes of a batch in their order. `StructuralAnimations::apply_transition`
takes one step for each location transition:

1. The renderer reads where the location is shown, which is where an `Animate` starts.
2. It writes both values.
3. It starts, retimes, follows or ends the location's animation. `AnimateFrom` starts relative to
   the new parent, composed up to the new parent's root. `AtOnce` ends only the location's own
   animation, and animations below it keep animating and retarget. A transition that comes later
   in the batch starts a new one.

A transition that moves a location to another space shows it at once, whatever its kind, and ends
the animations below it, because a presence in one space means nothing in the other. The exception
is `AnimateFrom`, which animates in the new space until ADR 0052 removes it in Phase 4.

An animated location stays visible whatever is above it. Whoever hides a location at once therefore
sends an `AtOnce` for each location below that has to disappear with it. The renderer does not
infer them, because a location that moves below the hidden one later in the same batch has to fade
out, and the scene at the end of the batch does not tell the two apart. The arrangement tree of ADR
0052 sends them. `StructuralLocation`, which the desktop uses until Phase 4 of ADR 0052, sends only
its own, so an item that animates below a hidden one stays visible until its animation ends.

A change without a location transition ends no animation. If its location is animating, the
animation runs on toward the new values. Whoever moves a location that animates therefore sends
every change of it as a transition, and writers that know nothing about animations, such as
instances, never disturb them.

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
    pub motion_profile: MotionProfile,
}
```

- `start_time` is a `massive_motion::Instant`, the one type of animation time from the animation
  coordinator to the renderer. It is `web_time::Instant` on wasm.
- The desktop takes `start_time` from `allocate_animation_time(duration)`
  ([animation_coordinator.rs](../../../animation/src/animation_coordinator.rs)). That call also keeps
  the desktop's animation cycles running until the animation ends, so the desktop submits on every
  cycle while animations run.
- `RenderSubmission` gains `animation_time`, the time of the cycle that built it. The renderer
  evaluates animations at the animation time of the latest submission it applied.
  `SceneState::apply_changes` takes that time.
- While animations run, only refresh cycles advance the animation time. Between them, the desktop
  runs event processing cycles, such as for input, which keep the animation time of the cycle before
  them. Desktop movements advance only in refresh cycles, and animations and the camera must not
  run ahead of them. The movement runtime applies a movement right after a modify at the cycle's
  time, which an event processing cycle keeps from the refresh cycle before it.
- The free `interpolate` returns `from` itself at `t <= 0` and `to` itself at `t >= 1`, so every
  animation ends exactly on its target, a `Transform` included.
- Each transition carries its own start time, because `AsyncWindowRenderer` merges several
  submissions into one scene change batch before a redraw.
- The duration that keeps the desktop's cycles running is the duration the renderer animates with.
- Each `Animation` stores its timing for retargets that come without a transition of their own, such
  as a moving ancestor. Such a retarget starts at the frame's animation time, and it finishes only
  if its cause keeps the desktop's cycles running for the animation's duration from that animation
  time.

### The camera stays in the desktop

The desktop needs the live camera in three places. A gesture freezes the camera at the presented
view ([camera_presentation.rs](../../../desktop/src/desktop_system/camera_presentation.rs)). Each
submission carries the presented camera ([desktop.rs](../../../desktop/src/desktop.rs)). Hit testing
reads it through `renderer.geometry()`.

- `CameraPresentation` holds the camera's `Animated<Transform>` for the view transform `V`
  directly, not inside a movement. A movement's runtime owns its value, so `CameraPresentation`
  would have to read the presented camera back through a shared slot. Held directly, the presented
  camera is the animated value at the cycle's animation time. `Freeze` reads it there, and the
  submission takes it from there.
- The camera starts its animation with an allocator from the task's animation coordinator, so the
  desktop's animation cycles keep running while the camera moves.

`RenderSubmission` carries the presented camera in `camera: Option<PixelCamera>`, which
`CameraPresentation::present` builds from the presented view. Without a camera, the renderer keeps
the last one it received. Structural animations do not read it. `RenderSubmission` gains one field.

- `animation_time: Instant` is the animation time of the cycle that built the submission. Every
  animated value of the desktop used it in that cycle, including the presented camera in `camera`.
  The renderer evaluates animations at this time, so a submission's camera and its
  animations show the same instant. Content that moves with the camera and animating content
  therefore never drift apart by a frame. The renderer's own clock would not do, because it applies
  a submission one frame after the tick the submission was built for. A transition's `start_time`
  comes from the same clock, so an animation starts exactly at its start in the submission that
  carries its transition. When several submissions are merged before a redraw, the renderer uses the
  newest animation time, as it uses the newest camera.

`RenderThreadSubmission` forwards the animation time to the render thread, next to the
`ViewProjections` that already include the presented camera
([window_renderer.rs](../../../shell/src/window_renderer.rs)).

A transaction whose placements do not animate, a setup transaction or one that a window resize
snaps, ends every animation with one `SnapSubtree` of the desktop's root location
([desktop_system.rs](../../../desktop/src/desktop_system.rs)). The transaction sends it after all its
effects, because the `SnapPresentation` effect decides among them whether placements animate. A
camera snap happens only in such a transaction, so it needs no snap of its own. In a resize while a
gesture freezes the camera, and in a snapping transaction without a keyboard focus, the root snap
also ends animations that no placement of the transaction touched.

### `Presence` moves to `massive-scene`

`StructuralLocation` in the desktop and `Animation` in the renderer both use `Presence`, so it
leaves the desktop. It moves to `massive-scene`, next to `Location` and `ResolvedLocation`. It keeps
its fields, `Presence::new(transform, visible)`, `From<Transform>`, its composition by `Mul`, and
its `Interpolatable` implementation. `ResolvedLocation` becomes `{ presence, space }`, and
`Location::resolve` composes through `Presence`'s `Mul`, so locations compose by one rule.
`Location` sanitizes its alpha when it is written, so equal alphas compare equal.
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
    stage: PlacementStage,
}

enum PlacementStage {
    Unplaced(Entry),
    Placed,
}

/// How an animated first placement shows a location.
pub enum Entry {
    AtOnce,
    /// Animates in from this transform, relative to the parent.
    From(Transform),
    /// Follows the animation of this location below it.
    Following(Id<Location>),
}

impl StructuralLocation {
    pub fn new_root() -> Self;
    pub fn id(&self) -> Id<Location>;
    pub fn insert_child(&self) -> Self;
    pub fn insert_child_from(
        &self,
        location: Handle<Location>,
        transform: Handle<Transform>,
    ) -> Self;
    pub fn set_entry(&mut self, entry: Entry);
    pub fn set_presence(&mut self, presence: Presence, animate: bool);
    pub fn reparent_at_once(&mut self, new_parent: Id<Location>, local: Transform);
    pub fn local_transform(&self) -> Transform;
    pub fn reparent(&mut self, new_parent: Id<Location>);
    pub fn snap_subtree(&mut self);
}
```

Each call with a kind below sends the location's values as a location transition of that kind. A
call without one writes the handles.

| Call | Location transition |
|---|---|
| `set_presence`, the first placement without `animate`, or with the entry `AtOnce` | none, so the location appears at its presence |
| `set_presence`, the first placement with `animate` and the entry `From` | `AnimateFrom` with the entry's start |
| `set_presence`, the first placement with `animate` and the entry `Following` | `Follow` with the entry's leader |
| `set_presence` with `animate` | `Animate`, if the presence changed |
| `set_presence` without `animate` | none, and the transaction's root snap ends the animations below the location |
| `set_entry` | none, because it only chooses how the first placement shows the location |
| `reparent` of a placed location | `Animate`, so the location animates from where it was shown under its old parent |
| `reparent` of an unplaced location | none, because it was never shown at a placement |
| `reparent_at_once` | none, so the location's own animation ends and it moves with its new parent |
| `snap_subtree` | `SnapSubtree`, which the desktop sends on its root in a transaction whose placements do not animate |

- Presenters build a `Presence` with `Presence::new(transform, visible)`, so `StructuralLocation`
  knows nothing about placement visibility.
- The initial parent is given at construction, through `insert_child` or `insert_child_from`.
  `reparent` only moves a live location, as grouping and ungrouping do.
- The entry replaces `show_at`. A presenter sets it once, before the first placement. An instance
  that another instance opened enters `From` the originating instance's center
  ([instance_presenter.rs](../../../desktop/src/instance_presenter.rs)). A new group enters
  `Following` the content of one of its slots
  ([project_presenter.rs](../../../desktop/src/projects/project_presenter.rs)). `set_presence` stays
  the only call that places a location, so the first placement is decided in one place. A first
  placement that does not animate shows the location at once, whatever its entry.
- A first placement sends no transition for two reasons. An animation would start at the creation
  transform, so a new project would animate in from its parent's origin. A `SnapSubtree` would end
  the animations below it. When slots are grouped, one transaction creates the group's location,
  re-parents the slots into it, and places the group for the first time. The slots' animations must
  continue into the group.
- An ungrouped project fades out attached to the content of one of its former slots.
  `reparent_at_once` moves the project's location under that content's location, at the place
  layout last gave both, so its header stays over the ungrouped slots while it fades.
- A new location is shown at its creation transform from the start. Nothing holds it back until its
  ancestors are placed, and the desktop's root needs no placement of its own.
- An animated `set_presence` that changes nothing sends no transition. The renderer would otherwise
  start an animation that goes nowhere, or retime a running one, and keep the location and the
  locations below it animating for a whole duration.
- The methods that write take `&mut self`, because handles write through `&mut`. The desktop reaches
  the location of a slot's content mutably through `Aggregates::slot_content_location_mut`.
- `reparent` names the new parent by id. Re-parenting moves a project's slot into another
  project's matrix, and both presenters live in the same map, which cannot lend one mutably while
  it lends the other.
- A call that sends `Animate` or `AnimateFrom` allocates animation time, so it needs a live frame.
  The desktop transacts inside a frame. `task_context::allocate_animation_time` becomes public for
  it. `Follow` relies on its leader's allocation, and `SnapSubtree` allocates none.

Both handles exist before the first placement, although the transform's value means nothing yet.
The location must exist, because other objects attach to its id at construction. A project attaches
its header and creates its matrix location, a launcher creates its fade location and background,
and an instance's content and view locations exist from spawn. The transform must exist, because a
`Location` names its transform by id and cannot exist without one
([objects.rs](../../../scene/src/objects.rs)). Creating the transform lazily would need a shared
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
  the `MotionProfile` in `TransitionTiming` and for `Presence`'s `Interpolatable` implementation.
  Both edges point down a layer.

## Consequences

- `Structure`, `ScenePlacement`, `StructuralAnimator` and its task-local go away. `Structure`'s
  rules and tests move into the renderer's animation module
  ([structural_animations.rs](../../../renderer/src/scene/structural_animations.rs)). The tests drive a
  `SceneState` with scene changes and frames.
- `massive-renderer` exports `SceneState`, its CPU-side scene, so the desktop's system tests can
  check where the renderer shows a location while animations run.
- The scene protocol gains a change kind, and both submission types gain `animation_time`.
- A location's handles always hold its final values. A moving location resolves in the space of its
  root, as a resting one does.

## Known limitation

Presenters and their locations exist before layout places them, because layout measures the
presenters ([layout_effects.rs](../../../desktop/src/desktop_system/layout_effects.rs)). Every new
location therefore starts with a creation transform that no layout chose. That is the only reason
for the `Unplaced` stage. Layout places a new location in the transaction that creates it, so its
creation transform is never shown, but its first placement must not animate out of it.
[ADR 0052](0052-controls.md) shows a scene object only from its first placement on, which removed
the `Unplaced` stage.

## Follow-up: one animation clock

`animation_time` often makes a round trip through the renderer. While animations run, the render
thread takes the vblank time right after it acquires the surface texture and sends it to the desktop
in an `ApplyAnimations` message ([window_renderer.rs](../../../shell/src/window_renderer.rs)). The
desktop starts its refresh cycle at that time ([desktop.rs](../../../desktop/src/desktop.rs)), and this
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

The [out-of-process plan](../../out-of-process-applications-plan.md) keeps animations driven by the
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
- **Detect the first placement elsewhere.** The renderer could detect it from the visuals drawn
  below a location or from the scene change batch that creates it, and the desktop from its layout
  state. Rejected for the reasons in the considered options of
  [ADR 0052](0052-controls.md).
- **Animate in camera space, as ADR 0049 does.** An animation would start under the presented
  camera and aim at the camera's target view, which each submission would carry next to the
  presented one. Content that the layout moves while the camera zooms or pans sideways would then
  follow one screw on screen. But each animation holds a copy of the camera's path, which is wrong
  as soon as the camera does not move as assumed. Navigating down twice in quick succession made a
  collapsing visor leave its launcher's row by 358 px, and a press that froze the camera by 200 px.
  Keeping it smooth needed a retarget at every new target view of the camera, an end only once the
  camera had settled, and extra animation time after a freeze. Rejected, because content that
  leaves its surroundings is worse than a bent path, and world space needs none of these rules.
- **Correct each camera-space animation by the camera view it expected.** It keeps a copy of the
  camera's motion in every animation and adds the correction on top. Rejected for the same reasons.
- **Reduce the bent path inside world space.** Interpolating the camera's distance by ratio, or a
  location's translation and scale apart, trades the bend between flows but removes it in none. A
  zoom around one point and a move toward another do not commute, so only a path that contains the
  camera's move stays one screw on screen.
- **Animate the camera in the renderer too.** Rejected, because the desktop needs the live camera
  for `Freeze`, hit testing and each submission.
- **A change without a location transition snaps the subtree.** It matches today's non-animated
  target. But a first placement would need a transition of its own to snap only its location, and
  any plain write above an animation would end it.
- **A change without a location transition ends the location's animation.** The renderer has to
  infer that from the versions of the values after the batch, because a change of a transform names
  no location. A later transition in the batch hides the change and starts from the old animation.
  Rejected in favor of `AtOnce`, which names its location and applies in order.
- **Send only the kind, as a change of its own after the writes.** The renderer would capture the
  start of every location that gets one before it applies a batch, and the kind would apply to
  whatever the batch writes. Rejected. The renderer would match kinds to writes over the whole
  batch, so the order of the changes would not count. A `SnapSubtree` would end
  animations that start after it, and `Follow` would wait for the whole batch.
- **One timing setting on the renderer.** Rejected, because the duration the desktop allocates and
  the duration the renderer animates with would be two copies.
