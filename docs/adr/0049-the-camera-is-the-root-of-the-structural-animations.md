# The camera is the root of the structural animations

## Status: proposed

Extends [ADR 0048](0048-structural-animations-run-in-absolute-space.md), which makes structural
animations run in absolute space. This ADR moves that space from the world to the screen.

## Context

ADR 0048 animates every managed location in absolute space, which is world space: the desktop's
location is the root node and has the identity transform. The camera is not part of that tree.
`CameraPresentation` animates it on its own as an `Animated<PixelCamera>`
([camera_presentation.rs](../../desktop/src/desktop_system/camera_presentation.rs)), and the
renderer applies it to the whole scene. What the user sees of a location is therefore the camera's
view, inverted, times the location's absolute transform. These are two independent animations,
and their product is the same kind of swing that ADR 0048 removed inside the tree.

It shows when grouping slots. The desktop moves the grouped content into the new group while the
camera moves to its new desired view. A scratch desktop with a project that holds the launchers
`x`, `a1`, and `a2` was measured. `x` had the keyboard focus and an instance, `a1` and `a2` were
grouped through the desktop's MCP tool `desktop_group`, and every frame's camera and absolute
transforms were logged and combined into screen positions.

| Camera interpolation                                  | `x`, which the camera frames                 | `a1`, which moves into the group |
| ----------------------------------------------------- | -------------------------------------------- | -------------------------------- |
| `look_at` and `distance` linearly                     | moves 3 px, its scale dips 2% and comes back | swings 37 px sideways and back   |
| The camera's view as a `Sim(3)` screw, like locations | stays exactly in place                       | swings 80 px sideways and back   |

`a1` was retargeted once, so no blend of two animations causes its swing. Interpolating the
camera's view the way locations interpolate, which the second row tried as an experiment, keeps
content in place that ends where it started on screen. Content that moves on screen still takes the
bent product of two paths. When the keyboard focus moves to the new group, as Cmd+G does,
the camera zooms in while the grouped content moves, and the content does not stay steady.

## Decision

The camera's view becomes the root of the structural animator's tree. Every absolute transform the
animator interpolates is relative to the screen, not the world.

- **The camera is a node.** Its absolute transform is the inverse of the camera's view: it maps the
  world to the screen. The desktop's location hangs below it with a fixed identity target, as it
  does now below nothing. The camera node writes no scene transform. The camera the renderer gets
  is derived from the node's presented transform each frame.
- **The desired camera is the camera node's target.** The camera's desired view, framed after
  layout ([desired_camera.rs](../../desktop/src/desktop_system/desired_camera.rs)), sets the node's
  target. A location's target on screen is the camera's target times the location's world target,
  so every location moves on screen directly from where it is shown to where it will be shown.
- **The camera presentation modes map to the node.** `Animate` animates the node's target. `Snap`,
  in setup and on resize, snaps it, and with it the whole tree, as a non-animated target does today.
  `Freeze`, while a user gesture is active, stops the node where it is shown, without snapping the
  locations below it.
- **Nothing else changes for presenters.** They still set local targets relative to their parents,
  and the renderer still sees plain transform updates.

The two properties that follow come from the same rule ADR 0048 relies on. Screw interpolation in
`Sim(3)` commutes with multiplying by a constant transform. A location that does not move in the
world therefore follows the camera exactly, as if it were drawn without an animation. A location
that ends where it started on screen stays there. Every other location moves on screen along one
screw path.

## Consequences

- The camera's animation runs as part of the structural animator's movement, on the same clock and
  frame as every location. `CameraPresentation` keeps the desired view and the presentation mode,
  and reads the presented camera from the animator.
- A change of the camera's target retargets every location, because every target on screen depends
  on it. Each location blends into its new target as on any other interruption.
- Visuals that are placed in world space outside the tree, such as the hover outline of the desktop
  presenter ([desktop_presenter.rs](../../desktop/src/desktop_presenter.rs)), would no longer move
  together with the locations they outline while the camera moves. They have to become managed
  locations, too.
- Hit testing and the camera framing read layout placements and the camera's target, so they stay
  as they are.

## Considered options

- **Interpolate only the camera's view as a `Sim(3)` screw.** This is a small change, and it keeps
  the framed content still. Content that moves into a group swings more than before, as measured
  above.
- **Keep the camera's linear interpolation.** Both the framed content and the moving content swing,
  less than with the screw for moving content, but visibly.
