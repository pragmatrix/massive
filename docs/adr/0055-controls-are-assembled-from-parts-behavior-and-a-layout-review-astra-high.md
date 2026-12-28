# Review of ADR 0055 (Controls), astra-high

Reviewed on 2026-12-28 against [ADR 0055](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md) and the Rust implementation
at `69322aff`. The ADR line links follow the working copy, which includes the added section
on behavior and layout.

## 1. Verdict

**1.1 Request changes before acceptance.** The proposed API cannot yet support several
existing desktop operations.

**1.2** Finding 2.8 is the least certain. Keeping the existing key-pairing step in the event
delivery path would resolve it.

## 2. Findings

### 2.1 [high] Boxed controls must be `Send`

[L325](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L325), [L439](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L439) and [L470–475](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L470-L475) allow a control whose parts are not `Send` to enter
the tree. The [desktop](../../desktop/src/desktop_environment.rs#L70-L87) holds the tree across
`.await`, and [`Application::new`](../../applications/src/application.rs#L62-L65) requires
a `Send` future.

Require the erased control to be `Send` and constrain insertion so that every control it boxes
satisfies that bound. Include the inherited values the control stores.

### 2.2 [high] Appending every child breaks visor order

[L469–483](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L469-L483) only allows appending. Starting C from A in `[A, B]` must produce `[A, C, B]`.
The [command planner](../../desktop/src/desktop_system/command_dispatch.rs#L96-L104) chooses
the position, and [presentation](../../desktop/src/desktop_system/presentation.rs#L27-L54)
passes it to both the instance store and the launcher. Appending C changes horizontal navigation
and breaks the [order check](../../desktop/src/desktop_system/topology.rs#L236-L238).

Add indexed insertion for both typed and boxed children. Update the child list, layout inputs
and arrangement together.

### 2.3 [high] An instance cannot access its view before the application shows it

[L149–150](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L149-L150) leaves the hosted view without a target. Every lookup at [L488–491](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L488-L491)
requires one. The window can resize before a view arrives, and the instance must be able to
[resize and show the hosted view](../../desktop/src/controls/instance_control.rs#L94-L105).

Provide immutable and mutable access by child index independently of target assignment.

### 2.4 [high] Camera queries lack the window size

Neither [L355–359](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L355-L359) nor [L547–552](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L547-L552) supplies the viewport dimensions. Both
[visor framing](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L175) and
[project framing](../../desktop/src/desktop_system/navigation/zoom_geometry.rs#L221-L231)
depend on the current window size. A window resize can leave the
[slot extent](../../desktop/src/desktop_system.rs#L551-L557) unchanged.

Pass the viewport size through the camera query to the control that answers it.

### 2.5 [high] The private child arrangement hides information the desktop needs

[L133–135](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L133-L135) and [L458–504](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L458-L504) leave the layout inputs in a private rule. The desktop has
no query for those inputs, the measured children or the matrix's placed box.
[Selection outlines](../../desktop/src/controls/project_control.rs#L231-L235) need all three.
A selection can even cover [columns with no child](../../desktop/src/desktop_system/system_tests/selection.rs#L605-L646).
The [focus fallback](../../desktop/src/desktop_system/navigation/focus_targets.rs#L77-L87)
also needs matrix order after a slot moves.

Expose scoped reads of inputs and measurements, and provide access to the child arrangement's
geometry. Read layout items outside the rule borrow, as [L714–719](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L714-L719) requires.

### 2.6 [high] Ungrouping cannot replace a header through the proposed API

[L898–899](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L898-L899) requires reattaching a replacement part, but the outer arrangement is private
at [L431–436](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L431-L436). When the only nested project is ungrouped,
[`take_over_header`](../../desktop/src/controls/project_control.rs#L209-L226) replaces the
outer header and inserts the new one at index zero.

[Ungrouping](../../desktop/src/desktop_system/command_dispatch.rs#L628-L655) also consumes the
removed project to [fade its header and redistribute its slots](../../desktop/src/controls/project_control.rs#L146-L153).
[L441–455](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L441-L455) only provides borrowed downcasts. Add an operation to replace an attached part
and an owning downcast or equivalent consuming operation.

### 2.7 [high] Remembered focus becomes stale after reparenting

[L233–235](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L233-L235) and [L554–561](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L554-L561) record the path when focus changes.
[Grouping](../../desktop/src/desktop_system/grouping.rs#L42-L62) and
[moving a slot between projects](../../desktop/src/desktop_system/command_dispatch.rs#L561-L575)
can change the path while keeping the same focused target. The new project never records its
focused child. Navigating away and back can then stop at the project.

Refresh the affected focus path after reparenting even when the keyboard focus stays put.

### 2.8 [medium] Key pairing has no assigned owner

[L190–196](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L190-L196) and [L205–208](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L205-L208) move delivery into controls. Today
[event forwarding](../../desktop/src/desktop_system/event_forwarding.rs#L87-L106) calls
[`ViewState::pair_key_events`](../../desktop/src/view_state.rs#L35-L70). It suppresses
releases for shortcuts whose presses the desktop consumed and releases held keys before the
view loses focus. Sending directly from the hosted view would bypass both protections.

Keep this step in the dispatch path or move pairing to the shown view and reset it on hide.

### 2.9 [medium] The layout run may place the entry origin later

[L277–280](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L277-L280) assumes that both boxes are known when the new item is placed.
The [layout run](../../controls/src/arrangement_tree/tree/layout_run.rs#L308-L318) places children
sequentially. If the originator comes later, it can still have its previous box or no box at all.

Specify when `FromItem` reads the origin and defer resolution until both placements are known.
Keep the immediate appearance for a missing or hidden originator.

## 3. Comment audit

**3.1** [L3–5](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L3-L5) describes the solution. [AGENTS.md](../../AGENTS.md#L18-L21) asks the opening
sentence to state the problem. Suggested wording follows.

> **Solves:** Building another desktop requires reimplementing key delivery, focus navigation,
> and camera framing.

**3.2** [L844–845](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L844-L845) claims one search per level. The recursion at [L572–575](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L572-L575) searches
twice on a direct match and searches the starting control repeatedly while resolving ancestors.
Revise the cost claim or use a single lookup and benchmark the actual walk.

## 4. Test audit

**4.1** [L880–881](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L880-L881) requires existing tests to pass unchanged. The
[launcher Cmd+Enter test](../../desktop/src/desktop_system/system_tests/focus.rs#L38-L50)
constructs `KeyContext` and calls the old handler directly. Preserve its behavioral assertions
and allow the setup to migrate to `offer_key`.

**4.2** Extend the [verification plan](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md#L864-L886)
with three ordering cases.

- Start an instance between existing siblings and check visor and arrow-key order.
- Group the focused child without moving focus, navigate away, and return to it.
- Place the originator after the entering item in the same layout run and check the starting box.

## 5. Verification

**5.1** All 50 targeted tests passed on the existing implementation. They covered desktop
navigation, focus, selection, configuration, camera framing, key pairing, grouping and arrangement
behavior.

**5.2** A separate Rust compiler probe reproduced the missing `Send` bound with error E0277.
The probe compiled after adding the bound.

**5.3** Commit `69322aff` changes documentation only. The proposed implementation remains
unverified. The sandbox blocked architecture graph extraction because the Git metadata directory
was read-only.
