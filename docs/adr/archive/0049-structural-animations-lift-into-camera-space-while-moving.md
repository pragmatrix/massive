# Structural animations lift into camera space while moving

**Solves:** Layout and camera move as one motion when a transaction changes both, where two
independent animations made content swing sideways on screen.

## Status: superseded by [ADR 0050](0050-structural-animations-run-in-the-renderer.md)

ADR 0050 first kept this ADR's camera space and later dropped it as well.

Refines [ADR 0048](0048-structural-animations-run-in-absolute-space.md). Keeps ADR 0048's local
`StructuralLocation` interface, `Sim(3)` screw interpolation, `RatioSizedRect`, blended
interruptions, and single-commit transaction batching. Replaces ADR 0048's always-animating
world-space nodes and per-frame `parent_abs.inverse() * own_abs` inversions with a temporary lift
into `LocationSpace::Camera` for nodes that actually move, while the camera animates in the same
movement.

## Context

Almost every structural desktop operation moves both the layout and the camera in the same
transaction. Grouping, ungrouping, adding or removing slots, moving slots across projects, and
expanding or collapsing a visor all change placements while the camera pans or zooms to its new
view.

ADR 0048 animates managed locations in world space while `CameraPresentation` animates a separate
`Animated<PixelCamera>`
([camera_presentation.rs](../../../desktop/src/desktop_system/camera_presentation.rs)) that the
renderer applies to the whole scene. What the user sees on screen is therefore the product of two
independent animations, the camera's view and each location's world transform. A measurement on a
scratch desktop with a project holding the launchers `x`, `a1`, and `a2` showed this directly.
Launcher `x` held the keyboard focus and an instance while `a1` and `a2` were grouped through
`desktop_group`.

| Camera interpolation                                  | `x`, which the camera frames                 | `a1`, which moves into the group |
| ----------------------------------------------------- | -------------------------------------------- | -------------------------------- |
| `look_at` and `distance` linearly                     | moves 3 px, its scale dips 2% and comes back | swings 37 px sideways and back   |
| The camera's view as a `Sim(3)` screw, like locations | stays exactly in place                       | swings 80 px sideways and back   |

Two straightforward ways to bring the camera and the locations into one space each create serious
problems.

- **Making the camera a virtual root of ADR 0048's always-animating tree** bakes camera motion into
  every node's `Animated<Transform>`. During a pointer press, the camera enters `Freeze` mode to
  hold content still under the cursor without snapping unrelated layout animations. Stopping the
  camera node without snapping its descendants retargets stationary nodes while their running
  animations still move toward the old camera target.
  [`BlendedAnimation`](../../../animation/src/blended_animation.rs) then carries the entire desktop
  past the frozen point and slides it back. Snapping all descendants instead would snap concurrent
  structural animations. Retargeting every node on a pure camera pan or zoom also runs `Sim(3)`
  powers and parent inversions for the whole tree on every vblank frame, and floating-point
  inversion residuals fail exact equality in `Handle::update_if_changed`, emitting scene updates for
  every stationary location on every frame.
- **Permanently flattening the desktop under a camera `Location` in `LocationSpace::Camera`**
  conflicts with `massive` growing into a general 3D UI framework. A reusable component model needs
  a permanent nested world-space scene graph and an independent viewer camera so that local widgets,
  container visuals, clipping, group opacity, out-of-process subtrees, multi-camera viewports,
  world-space shaders, and continuous trackpad pan or orbit gestures compose cleanly.

In addition, [`InstancePresenter`](../../../desktop/src/instance_presenter.rs) still animates its
visor transform locally outside `StructuralAnimator`, so visor expand and collapse transitions
still swing when the camera moves at the same time. `CameraPresentation` also advances outside
`MovementRuntime`, ticking on irregular input and output cycles rather than only on vblank ticks.

Two existing properties of `massive-scene` and `massive-renderer` let us keep the permanent nested
world-space tree while eliminating every swing and every per-frame inversion.

1. **Camera-space projective equivalence.** In
   [`RenderGeometry`](../../../renderer/src/render_geometry.rs), `world_clip_range` scales
   `(near, far)` proportionally to `camera.distance / d0`, where
   `d0 = PixelCamera::pixel_perfect_distance(camera.fovy)`. Multiplying world coordinates by the
   similarity transform

   ```text
   V = Transform::from_scale(d0 / distance) * look_at.inverse()
   ```

   and projecting through `camera_space_projection` multiplies all four homogeneous clip
   coordinates `(x, y, z, w)` by the same positive scalar `distance / d0`. That scalar cancels in
   the perspective divide. For fixed `fovy`, a transform `V * W` in `LocationSpace::Camera` renders
   identically to `W` in `LocationSpace::World` viewed through `PixelCamera`, including 3D
   foreshortening, depth buffer values, clip planes, and decal depth bias.
2. **Space inheritance along scene locations.** In
   [`Location::resolve`](../../../scene/src/objects.rs), a child location inherits `space` from its
   parent (`space: parent.space`). When a parent temporarily switches its scene parent to
   `LocationSpace::Camera`, every unchanged child below it automatically enters
   `LocationSpace::Camera` and follows its parent rigidly without detaching, animating, or losing
   inherited `Location::alpha`.

## Decision

The scene remains a real nested `LocationSpace::World` tree viewed through the renderer's
`PixelCamera`. Components keep their local `StructuralLocation` API. Inside `StructuralAnimator`,
the camera animates as a `Sim(3)` view transform `V`, and only nodes whose own local target or
parent changes temporarily **lift** into `LocationSpace::Camera` while moving, returning under
their real parent in `LocationSpace::World` once settled.

### Local component model stays intact

- Presenters and the earlier stage draft of
  [ADR 0046](../0046-projects-and-launchers-are-layout-stages.md) (since revised to controls,
  arrangements, and `LayoutProcessor`) kept using `StructuralLocation` locally (`insert_child`,
  `set_target`, `set_parent`, `show_at`). They know nothing about the camera, world coordinates, or
  `LocationSpace::Camera`.
- `StructuralLocation` adds `insert_child_from(&self, location, transform)` so
  [`InstancePresenter`](../../../desktop/src/instance_presenter.rs) hands its
  `InstanceRoot::placement_location` to `StructuralAnimator` and keeps only its `view_alpha`
  on its existing child `content_location`. Visor transitions then join the exact same mechanism
  as projects, matrices, and launchers.
- `set_target` also takes the placement visibility. The animator is the only writer of a managed
  location's transform and alpha, so a presenter fades its own content on a child location, as
  the launcher's background and the instance's view do.
- [`TitleBarPresenter`](../../../desktop/src/projects/title_bar_presenter.rs) needs no structural
  change. A project header hangs under its project's `StructuralLocation` at a fixed local offset,
  so it stays attached to the project, inherits `LocationSpace::Camera` when the project lifts, and
  scales its `RatioSizedRect` width evenly against the project's screen-space `Sim(3)` scale.
- [`DesktopPresenter`](../../../desktop/src/desktop_presenter.rs) keeps its `hover_location` in
  `LocationSpace::World`, preserving its 250 ms target hop so the outline ends on the next target
  and follows it into view during a 500 ms camera pan.

### The camera animates inside `StructuralAnimator`

- `StructuralAnimator` holds the camera's `Animated<Transform>` for `V` alongside `Structure<K>`,
  running on `MovementRuntime`'s vblank-gated clock (`drawn_at`) in the same `Movement` and commit
  as every managed location.
- `PixelCamera` adds lossless conversions to and from `Transform` for `PixelCamera::DEFAULT_FOVY`
  (`view_transform` and `from_view_transform`).
- `CameraPresentation` keeps the desired `PixelCamera` and committed target (for IME placement in
  [`window_presentation.rs`](../../../desktop/src/desktop_system/window_presentation.rs) and
  synchronization checks), and sends camera updates (`Animate`, `Snap`, `Freeze`) into
  `StructuralAnimator`'s pending queue so layout edits and camera updates commit together in one
  pass.
- Every `apply` step updates a shared presented `PixelCamera` slot from `*camera.latest()`. In
  [`finalize_desktop_frame`](../../../desktop/src/desktop.rs), `frame.render_submission()` runs first
  to run `MovementRuntime::run_actions`, and `.with_camera(system.presented_camera())` attaches
  the freshly applied `PixelCamera` atomically to the same `RenderSubmission`. `HitTester` keeps
  reading `self.renderer.geometry()` unchanged.

### Two motion states per shown node: `Attached` and `Lifted`

```rust
struct Structure<K> {
    camera: Animated<Transform>,
    nodes: HashMap<K, Node<K>>,
}

struct Node<K> {
    /// The logical managed parent, or `None` for the top node in `LocationSpace::World`.
    parent: Option<K>,
    state: NodeState,
}

enum NodeState {
    /// Waits for its first target.
    Untargeted,
    /// Has a local target, but an ancestor has none yet.
    Targeted(Presence),
    /// Shown in the scene.
    Shown {
        local_target: Presence,
        motion: Motion,
    },
}

enum Motion {
    /// Parented to its real parent (`LocationSpace::World` for the top node) at `local_target`.
    Attached,
    /// Temporarily parented to `LocationSpace::Camera` while animating its camera-space presence.
    Lifted(Animated<Presence>),
}

/// A location's transform and visibility alpha, composed along the tree like the scene does.
struct Presence {
    transform: Transform,
    alpha: f32,
}
```

### Visibility alpha is part of the presence

The scene multiplies alpha along the location tree, as it composes transforms. A lifted location
leaves that tree, so it would lose its ancestors' alpha during animation and regain it at once when
it ends. Composing the current ancestors' alpha into a lifted location instead is wrong in two cases.
A location moved under a parent with another alpha takes that alpha at once. A parent that fades in
while its child fades out shows the child at a quarter alpha halfway, although both ends hide it.

The animator therefore animates a location's transform and visibility alpha together as its
presence, and every rule below applies to both. A visible location's local alpha is 1, and a hidden
one's is 0. A lifted location animates its absolute alpha, the product along its logical parents,
from the alpha it is shown with to its target product, and writes it directly. An attached location
writes its local alpha, and the scene multiplies in its ancestors' alphas. Alpha interpolates
linearly, and `lerp(a·l, b·l, t) == lerp(a, b, t)·l`, so a rigid child follows a lifted parent's fade
exactly, as it follows its screw. A change of alpha alone lifts the location too, because staying
attached would let a later lift of its parent multiply two running animations again.

```mermaid
flowchart LR
    subgraph Rest["At rest (Attached)"]
        W["LocationSpace::World (via PixelCamera)"] --> D["Desktop"] --> P["Project"] --> M["Matrix"] --> L["Launcher"] --> I["Instance"]
    end

    subgraph Animation["During transition (only moving nodes lift)"]
        W2["LocationSpace::World (via PixelCamera)"] --> D2["Desktop"] --> U["Unchanged Projects and Slots (0 updates)"]
        C["LocationSpace::Camera"] --> G["Project G (Lifted: S_G(t))"]
        G --> GH["Header (Attached, inherits Camera)"]
        G --> GM["Matrix (Attached, inherits Camera)"]
        C --> A1["Launcher a1 (Lifted: S_a1(t))"]
        A1 --> AI["Instance (Attached, inherits Camera)"]
    end
```

### Transition and return rules

1. **Pre-commit snapshot prevents op-order bugs.** Before `commit` mutates any node's `parent` or
   `local_target`, it evaluates camera-space presences from the untouched state (walking up to the
   nearest `Lifted` ancestor, or multiplying by `V_cur` from `LocationSpace::World`). Start
   positions for `SetParent`, `ShowAt`, and changed local targets therefore reflect what is
   actually on screen regardless of the order operations were queued in the transaction.
2. **Pure camera moves (`Animate`).** Only `camera` animates toward `V_target`. Every `Attached`
   node stays in `LocationSpace::World` under its real parent and emits zero scene updates. Only
   nodes already in `Lifted` retarget their camera-space animation to `V_target * W_target`.
3. **Camera freeze (`Freeze`).** `camera` snaps to its current drawn transform `V_cur`. Every
   `Attached` node stops immediately in `LocationSpace::World` with zero drift. Only nodes already
   in `Lifted` retarget their camera-space animation to `V_cur * W_target`, so concurrent
   structural animations continue smoothly without snapping.
4. **Snap (`Setup` or window resize).** A camera `Snap` snaps `camera` to `V_target`. A
   non-animated `SetTarget` on an already-shown node snaps that node and its descendants directly
   to `Attached` at their exact `local_target` (mirroring ADR 0048's `Snap::Subtree`). A
   non-animated first target on a new node snaps only that node to `Attached` (`Snap::Node`), so
   slots just re-parented into a new group's matrix stay `Lifted` and keep animating from where
   they are shown.
5. **Local target changes, re-parenting, and `ShowAt` (`animate: true`).**
   - A `Shown` node whose `local_target` changed or whose `parent` changed (`SetParent`) lifts into
     `Motion::Lifted` starting at its pre-commit camera-space transform `S_old` and animates toward
     `V_target * W_target`. Its scene `Location` switches to
     `LocationParent::Root(LocationSpace::Camera)` and writes `*screen.latest()` directly.
   - An unchanged child of a `Lifted` parent stays `Motion::Attached` to that parent. It inherits
     `LocationSpace::Camera` automatically and follows `S_parent(t) * local_target` rigidly along an
     exact `Sim(3)` screw by right-invariance, with zero animation work and zero inversions.
   - A new node with `ShowAt(local_start)` lifts into `Motion::Lifted` starting at
     `S_parent_old * local_start`, at its first target's alpha, and animates toward
     `V_target * W_target`. A new node with no
     `ShowAt` starts in `Motion::Attached` under its parent, so it appears in the parent's current
     frame (whether `World` or `Camera`) and follows it automatically.
   - A node that ends at the same screen position it started from
     (`V_target * W_target == S_old`, such as `x` during `desktop_group`) stays bit-for-bit still
     on screen, whether it lifts itself or stays attached to a lifting ancestor.
6. **Returning to `Attached` (top-down in `apply`).** On every `apply(progress)` call, `camera`
   advances first, then nodes are visited top-down (parents before children). A `Lifted` node
   advances its `screen` animation. Once `!camera.is_animating()`, `!screen.is_animating()`, and
   its logical parent is `Attached` (or `None`), the node switches back to `Motion::Attached`,
   setting its scene `Location` parent back to its real parent (`LocationSpace::World` for the top
   node) and its transform to `local_target`. Because `V_target * W_target == *screen.latest()` and
   the scene updates and `PixelCamera` arrive in the same `RenderSubmission`, returning produces no
   visual jump.
7. **Fading out.** Dropping a `StructuralLocation` removes its node from `Structure` and drops its
   scene handles. A fading project passes its `StructuralLocation` to `TitleBarPresenter::fade_out`
   as in ADR 0048. If the project was `Attached`, it follows `PixelCamera` in `LocationSpace::World`
   during the fade. If it was `Lifted`, it continues blending with any camera move until the fade
   drops it.

## Problems solved

| Problem | How this design solves it |
| --- | --- |
| **Opposite scales swell, re-parenting conversions, and diverging interruptions (ADR 0048)** | Moving and re-parented nodes lift to `LocationSpace::Camera`, where each runs one `BlendedAnimation` in `Sim(3)` with no coordinate conversion on re-parenting. |
| **Camera and layout swing (`desktop_group`, `Cmd+G`, `MoveSlot`)** | Framed content (`x`) stays bit-for-bit still on screen, whether it lifts itself or moves with a lifting ancestor by right-invariance. Moving content (`a1`, `a2`) follows one camera-space `Sim(3)` screw with zero swing. |
| **Visor arc and camera swing (`InstancePresenter`)** | `InstancePresenter` hands `placement_location` to `StructuralAnimator`, which animates its transform and visibility alpha, so visor transitions animate in the same camera-space mechanism. |
| **Alpha detached during animation** | A lifted location animates its absolute alpha, so it keeps its ancestors' alpha animating, and re-parenting or opposite fades of parent and child neither jump nor flash. |
| **`Freeze` drift during pointer presses** | Stationary nodes stay `Attached` in `LocationSpace::World` and stop immediately with zero drift when `PixelCamera` snaps. Only `Lifted` nodes retarget smoothly without snapping. |
| **Pure camera moves running `O(N)` `powf`, inversions, and noisy uploads** | Navigating or zooming without layout changes animates only `PixelCamera`, producing zero node animations, zero inversions, and zero scene transform updates. |
| **Per-frame `parent_abs.inverse() * own_abs` inversions** | `Attached` nodes write their exact `local_target`, and `Lifted` nodes write `*screen.latest()` directly in `LocationSpace::Camera`, eliminating all per-frame inversions. |
| **Camera stutter on non-vblank event cycles** | Camera interpolation runs inside `StructuralAnimator` on `MovementRuntime`'s vblank-gated clock (`drawn_at`) and attaches atomically after `frame.render_submission()`. |
| **Long-term 3D UI framework constraints** | At rest, and for rigid subtrees animating via `Location::resolve`'s space inheritance, the scene remains a nested `LocationSpace::World` tree with an independent `PixelCamera`, preserving local widgets, container visuals, clipping, group opacity, out-of-process subtrees, multi-camera viewports, and continuous camera gestures. |

## Consequences

- **No changes to `massive-scene` or `massive-renderer`.** Both `LocationSpace::Camera` and
  `Location::resolve`'s space inheritance already exist, and the renderer keeps its independent
  `PixelCamera` and world-space scene graph.
- **Future continuous camera gestures.** If trackpad pan, pinch, or 3D orbit is added later, the
  world-space tree moves rigidly under `PixelCamera`, and running transitions can opt to lift
  into `LocationSpace::World` instead of `LocationSpace::Camera` while a gesture is active.
- **Detached clipping for independently moving children during animation.** Rigid children stay
  `Attached` to a lifted parent and keep future clipping. Only a child moving relative to its
  parent or re-parenting across containers temporarily detaches into `LocationSpace::Camera` for
  the 500 ms animation, which matches how overlay transitions such as Flutter `Hero` work and avoids
  clipping content animating between containers. Alpha does not detach, because the animator carries
  it.
- **Hover outline edge case.** Keeping `hover_location` in `LocationSpace::World` preserves its
  250 ms target hop on navigation. If the hover outline is visible on a framed target whose world
  position changes while its screen position stays fixed (as in `desktop_group` with
  `FocusIntent::Keep`), the outline moves in world space over 250 ms while the target stays pinned.
  When an instance holds input focus, the hover outline is hidden anyway.
- **Project header width under interrupted camera zoom.** A project header's `RatioSizedRect` size
  animates in `TitleBarPresenter`, which matches its project's `Sim(3)` scale ratio on any single
  animation. Interrupting a width change mid-animation with a camera zoom can briefly mismatch blend
  depths, as in ADR 0048.
- **Fixed field of view.** Converting `PixelCamera` to and from a `Sim(3)` transform assumes `fovy`
  stays fixed at `PixelCamera::DEFAULT_FOVY`, which matches all current camera framing.

## Considered options

- **Make the camera a virtual root of ADR 0048's always-animating tree.** Breaks `Freeze` with
  `BlendedAnimation` drift on stationary nodes, runs `O(N)` `Sim(3)` powers and inversions on every
  camera pan, emits floating-point-noisy scene updates for every node on every frame, and leaves
  `InstancePresenter` outside the tree.
- **Permanently root the desktop under a camera `Location` with flat depth-1 visual roots.**
  Deletes `Structure`'s tree and solves `Freeze` and pan noise, but abandons the nested world-space
  scene graph and independent renderer `PixelCamera`. That blocks or complicates local reusable
  widgets, container visuals, subtree clipping and group opacity, multi-camera viewports,
  world-space shaders, and continuous trackpad camera gestures.
- **Interpolate only `PixelCamera` as a `Sim(3)` screw while keeping world-space animations.**
  Keeps framed content (`x`) still, but makes content moving into a group (`a1`) swing 80 px
  sideways and back because the two `Sim(3)` screws have different fixed points.
- **Keep `PixelCamera`'s linear interpolation.** Both framed content and moving content swing
  visibly whenever layout and camera move together.
