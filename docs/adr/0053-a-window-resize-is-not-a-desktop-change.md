# A window resize is not a desktop change

**Solves:** A window resize is handled on its own and never animates, where a transaction had to
search its changes for a resize before it ran them.

## Status: proposed

Amended by [ADR 0052](archive/0052-controls.md) (implemented). Once this ADR is implemented,
`resize_window` pushes `window_size` to `DesktopControl` and marks `DesktopEffect::Layout` and
`UpdateDesiredCamera` instead of `Measure` and `LayoutZoomLevelIndicator` (until ADR 0053 lands,
ADR 0052 Phase 4 wires the same behavior on `DesktopChange::WindowResized`).

## Context

A desktop transaction applies a list of `DesktopChange`s and then handles the effects they mark
([ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md)).
Every change but one leaves the transaction's presentation alone. The window resize,
`DesktopChange::WindowResized`, decides it for the whole transaction. A transaction that resizes the
window does not animate. Fullscreen transitions expose intermediate sizes, and animating toward them
makes the camera visibly leave the focused content
([desktop_system.rs](../../desktop/src/desktop_system.rs), `TransactionContext::camera_mode`).

A transaction decides whether it animates before its first change runs, because the snap scope that
makes it not animate has to cover every value the transaction sets
([ADR 0052](archive/0052-controls.md)). As long as the resize is one change among others, the transaction
can learn about it only by looking for it:

- `DesktopSystem::transact` scans the changes for a `WindowResized` before the first one runs.
- An `assert!` checks that no change produces a resize as a follow-up change, because a follow-up
  resize would come after that decision.

The window itself causes a resize. No desktop command produces one. `Desktop` turns each
`ViewEvent::Resized` into a `WindowResized` and adds the event's input changes to the same
transaction ([desktop.rs](../../desktop/src/desktop.rs)). Today those input changes are always
empty, because the event router ignores `Resized`
([event_router.rs](../../controls/src/event_router.rs)). Nothing keeps it that way.

## Decision

A window resize is its own entry point, `DesktopSystem::resize_window(window_state,
instance_manager)`, and `DesktopChange` has no `WindowResized` variant.

`resize_window`:

1. Returns early when the window state is unchanged, or when the window has no area and keeps the
   layout of its last size (`when::resizing_window`,
   [ADR 0029](archive/0029-exceptional-desktop-behaviors-are-decided-by-the-desktop-policy.md)).
2. Sets the desktop's window state.
3. Marks the effects the resize needs. These are `Measure` for the view targets of each instance in
   Full Screen Mode, `UpdateDesiredCamera` and `LayoutZoomLevelIndicator`.
4. Runs those effects in a transaction that has no changes and does not animate, in the live effects
   mode.

`Desktop` calls `resize_window` for `ViewEvent::Resized`, and passes the event's input changes to
`transact` separately.

## Consequences

- **No scan, no assert.** `transact` no longer looks for a resize, and the assert about follow-up
  resizes goes away. The type rules out a resize among other changes.
- **One caller decides.** Only `resize_window` creates a transaction context that does not animate
  for a reason other than its effects mode.
- **`DesktopChange` is no longer the complete list.** A transaction can now also run without a
  change, starting from effects that `resize_window` marked.
- **Two transactions per event, at most.** A `ViewEvent::Resized` that also produces input changes
  runs two transactions. Today none does.
- **Tests change too.** The system tests that send `WindowResized` call `resize_window` instead.

## Considered Options

- **Keep the scan and the assert, and only correct the comment that claims a resize arrives
  alone.** Rejected, because a transaction would still learn about its most important property by
  searching its changes, and the assert would still guard a case that the type could rule out.
- **A `WindowResize` effects mode and an entry point that sends `WindowResized` in a transaction of
  its own.** The variant would stay, so a test could still send it through a plain `transact`. A
  `debug_assert!` in its handler would have to catch that, and the rule would live in two places.
  Rejected for that reason.
- **Reuse the `Setup` effects mode for the resize transaction.** Rejected, because `Setup` means a
  replay of configuration already on disk. Under it, the configuration is not persisted, and the
  zoom level indicator does not show
  ([effect_handling.rs](../../desktop/src/desktop_system/effect_handling.rs)).
