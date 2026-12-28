# Roadmap

The problems massive has to solve, and the ADRs that should solve them. This is a running document.
A new problem goes on top, with the next id and with its source and date, when a plan, an ADR or a
design session names it. A solved problem stays and is marked as solved, with what solved it and
when.

## Problem statements

### P17: Another application can build a desktop of its own

- **Wanted:** An application builds a desktop with its own kinds of things in it from massive's
  reusable parts. It writes only what is special about them: its controls, commands, and policy.
- **Today:** Drawing and layout are reusable ([ADR 0052][adr-0052]). Key delivery, focus,
  navigation, cameras, and what the window shows know projects and launchers, so another desktop has
  to copy them.
- **Source:** 2026-12-28, design session on ADR 0055.

### P16: A user sees where Enter and Zoom In go

- **Wanted:** A project shows which of its children is the remembered one, for example with an
  indicator on the child that was focused before. A user can tell where Enter and Zoom In go before
  pressing a key.
- **Today:** Nothing on screen shows the remembered child. With
  [ADR 0055][adr-0055], Enter follows the remembered child at every depth, so it can go to a
  launcher the user no longer has in mind.
- **Source:** 2026-12-28, review of ADR 0055.

### P15: The text instances show can be searched

- **Wanted:** A user can search the text a view shows, including content scrolled out of sight,
  and step through the matches. The same search reaches every view in a project, so a user can find
  which view showed something.
- **Today:** Nothing on the desktop can be searched, and an application that wants search has to
  build a bar of its own.
- **Source:** 2026-12-18, design session.

### P14: Controls take text input, keys, and the IME

- **Wanted:** A control, such as a text box or an editable title bar, can hold the keyboard focus,
  take editing keys without outer desktop shortcuts swallowing them, and compose text through the
  IME at its caret. The same control works inline on the desktop, in an overlay, or inside an
  application view.
- **Today:** Keys travel top-down along the target tree ([ADR 0020][adr-0020]), where outer levels
  consume chords such as `Cmd+←`, `Cmd+→`, `Cmd+Shift+←`, `Cmd+Shift+→`, `Cmd+A`, `Enter`, and
  `Esc` before inner targets see them. The desktop enables the IME only for a focused application
  view, not for a control. [ADR 0052][adr-0052] leaves keyboard focus and key delivery on the target
  tree.
- **Source:** 2026-12-17, design session.

### P13: The desktop is a control

- **Wanted:** The desktop itself is a control, built like the projects it holds. It keeps its
  state, defines its arrangements and holds its child controls. Nothing at the top is special: the
  desktop holds projects the way a project holds nested projects.
- **Today:** The desktop has a control that holds the root project and defines its arrangements. A
  system of its own around that control still owns the camera, the focus and the commands.
- **Source:** 2026-12-16, design session.

### P11: A change processor is one thing (solved)

- **Wanted:** A change processor is a step between a task and the renderer that re-processes a
  stream of changes and knows only what flows through it, as the lifetime processor does
  ([ADR 0040][adr-0040]). Layout is not one, because the arrangement tree it lays out is the one
  source of spatial structure (P3).
- **Before:** [ADR 0045][adr-0045] originally called such a step a stage, and an earlier draft of
  [ADR 0046][adr-0046] used the same word for a member of a tree whose members called each other
  directly. In code, desktop effects drove layout (`Measure`, `Place`, `ApplyPlacement`).
- **Solved:** 2026-12-23, by the arrangement tree, which controls change directly
  ([ADR 0052][adr-0052], Phases 3 and 4).
- **Source:** 2026-12-16, design session, which also chose the name "change processor" over
  "stage". 2026-12-19, design session, which took layout out of the change processors, because a
  layout built as a change processor had to copy the control tree it received as changes.
  [ADR 0040][adr-0040], 2026-11-10. [ADR 0045][adr-0045], 2026-11-14.

### P12: Whether a change animates is decided once per transaction (solved)

- **Wanted:** Whether a change animates or shows at once is decided in one place for a whole
  transaction, such as startup or a window resize. No presenter and no control takes a flag for it.
- **Before:** Every presenter took a flag that said whether to animate, and every caller passed it
  on.
- **Solved:** 2026-12-15, by snap scopes ([ADR 0052][adr-0052], Phase 1).
- **Source:** 2026-12-12, [ADR 0052][adr-0052], Context.

### P10: Some things belong under no layout parent (partly solved)

- **Wanted:** Indicators fixed to the camera, tooltips, popovers, a command palette, connectors
  between branches, hover outlines and free 3D objects are placed and hit like everything else.
- **Before:** Hit testing walked the target tree. It carried exceptions for what overflowed its
  parent, such as the panels of a visor.
- **Solved so far:** 2026-12-23, a control can place an item in camera space or at another item, and
  the item is hit like any other ([ADR 0052][adr-0052], Phases 3 and 4).
- **Source:** 2026-12-12, [ADR 0052][adr-0052], Context.

### P9: Everything lives in one 3D space (partly solved)

- **Wanted:** Controls, layouters, placements and hit testing work in 3D, and 2D is the flat case.
  A 3D control or a 3D layouter needs no rewrite of what exists.
- **Before:** The scene, the camera and the layout primitives were 3D, and the visor placed its
  panels in 3D. A placement was still a rectangle, and hit testing worked on rectangles.
- **Solved so far:** 2026-12-15, boxes in 3D and the rays that hit them
  ([ADR 0052][adr-0052], Phase 1). 2026-12-23, the desktop places and hits its controls with them
  (Phase 4).
- **Source:** 2026-12-12, [ADR 0052][adr-0052], Context.

### P8: One command is one step on screen (solved)

- **Wanted:** Everything that follows from one command or event shows as one step, whatever it
  adds, moves or changes. A transaction that adds something and then acts on it needs no particular
  order of its steps, and it is not split into several transactions.
- **Before:** A transaction applied all its changes and computed the layout afterwards
  ([ADR 0043][adr-0043]). A change that acted on something the same transaction added therefore
  reached it before it had a place. This worked only because scene objects existed before layout had
  run, which was the cause of P7. Solving P7 alone would have broken it.
- **Solved:** 2026-12-23, by one layout run after all changes of a transaction, and by layout items
  that have their location from the start ([ADR 0052][adr-0052], Phase 4).
- **Source:** 2026-12-12, [ADR 0052][adr-0052], Context. [ADR 0043][adr-0043], 2026-11-13. The
  design session of 2026-12-16 rejected a split of the startup transaction and an order among
  effects as workarounds.

### P6: The interface is built from reusable controls (solved)

- **Wanted:** A title bar, a launcher's background, a badge, and later a button, a label or a 3D
  control is one self-contained unit. It keeps its state, its drawing, its own animations and its
  input handling behind one interface, and it defines its own arrangements, built from layouters and
  other controls. It can be built, tested and reused on its own.
- **Before:** Each presenter was tied to the desktop's commands. It mixed its state, its drawing
  and the arrangement of its children.
- **Solved:** 2026-12-23, by the desktop's controls, which replaced the presenters
  ([ADR 0052][adr-0052], Phase 4).
- **Source:** 2026-12-12, [ADR 0052][adr-0052], Context. A control defines its own arrangements:
  design session, 2026-12-16.

### P7: A new thing first appears at its place (solved)

- **Wanted:** Whatever is added becomes visible only where layout puts it. It arrives the way the
  change that added it asks for, such as fading in or starting at the instance that opened it. No
  control carries code of its own for its first appearance.
- **Before:** Scene objects were created before layout had run, with a position and a size that no
  layout chose. Every presenter and the renderer treated the first placement as a special case.
- **Solved:** 2026-12-23, by the layout run, which shows an item from its first placement on
  ([ADR 0052][adr-0052], Phases 3 and 4).
- **Source:** 2026-12-02, [ADR 0050][adr-0050], Known limitation. [ADR 0052][adr-0052], Context,
  2026-12-12.

### P4: An instance starts nested instances

- **Wanted:** An instance starts other instances, owns their lifetime, and says where their panels
  appear among its own. A nested instance does not know that it is nested.
- **Today:** An instance cannot start another one.
- **Source:** 2026-11-14, [ADR 0046][adr-0046].

### P3: Layout has a structure of its own

- **Wanted:** What layout places differs from what the focus follows. A visor's children are
  panels, not instances, connectors lie between views, and a nested instance's panels join its
  parent instance's visor. Layout gets the structure it needs, and every structure has one source,
  so none is a copy that a step of its own keeps up to date.
- **Before:** One tree, the target tree, did five jobs. It held the structure of projects,
  launchers, instances and views. It carried the focus and the key path. Layout measured and placed
  along it, hit testing walked it, and scene locations hung along it.
- **Source:** 2026-11-14, [ADR 0046][adr-0046], Context. One source per structure: design session,
  2026-12-16.

### P2: One way to lay out every arrangement

- **Wanted:** Every arrangement is laid out the same way, whether it holds the desktop's projects, a
  project's slots, a launcher's panels or a panel's views. What differs between them is the
  layouter, a pure function that can be exchanged. Camera framing (outside selection), focus, hit
  testing, and MCP read only the placements that result, so they do not know what a matrix or a
  visor is. Selection is a matrix concept (ADR 0025) that spans unassigned slots and reads matrix
  geometry through a shared helper.
- **Before:** The project's presenter placed the matrix, and the launcher's presenter placed the
  visor. Both read the desktop's state through one shared context.
- **Source:** 2026-11-14, [ADR 0046][adr-0046], Context.

### P1: An instance presents many views

- **Wanted:** An instance presents several views at once, in panels on its launcher's visor and
  joined by connectors. The application declares which panel a view belongs to and which views
  connect, and the desktop decides where they go.
- **Today:** Every instance presents one panel, and an application cannot say how its views relate.
- **Source:** 2026-11-07, [visor panels][visor-panels], revised 2026-11-14.

### P5: Applications run in their own processes

- **Wanted:** An application runs in its own OS process and still meets the performance of one that
  runs in the desktop's process, so that a crash or a hang does not take the desktop down. Its code
  is the same in both modes, so everything an application tells the desktop is plain data.
- **Today:** Applications are closures registered in the desktop's process, and what they submit
  cannot cross a process boundary.
- **Source:** 2026-10-11, [out-of-process applications plan][out-of-process].

## ADRs that should solve them

| ADR | Status | Should solve | What is open |
| --- | --- | --- | --- |
| [0045 A visor is an arc of panels][adr-0045] | proposed, amended by ADR 0046 | P1 | |
| [0046 Projects and launchers are arrangements in one arrangement tree][adr-0046] | proposed | P1, P2, P3, P4, P11 | Before Step 3: primary-view panel ownership, multi-panel `Instance` representation, multi-panel collapsed-visor rules, panel layouter, and where a scene root waits before its panel exists. Before Step 4: connector live-position tracking under ADR 0050. |
| [0054 The desktop finder searches what views show][adr-0054] | proposed | P15 | All of it. Phase 1 waits for the ADR that solves P14. |
| [0052 Controls][adr-0052] | accepted, implemented | P6, P7, P8, P11, P12 (solved), P9, P10 (partly solved) | Three kinds of anchors, and hit testing of shapes other than boxes. |
| None yet, see the [plan][out-of-process] | draft | P5 | |
| [0055 Controls are assembled from parts, a behavior, and a layout][adr-0055] | proposed | P13, P17 | All of it. Planning and applying commands stays in `DesktopSystem`. P17 only partly, the rest is in ADR 0056. |
| [0056 What every desktop needs is reusable][adr-0056] | proposed | P17 | All of it. It is implemented after ADR 0055. |
| None yet | | P16 | Depends on ADR 0055, whose controls keep the remembered child. |
| None yet | | P14 | Depends on P6. ADR 0055 offers every control keys and events. Only Enter, Esc, `Cmd+A`, and keys that are no shortcut reach the focused control first, so a text box ADR also has to decide about navigating and extending the selection. |

P2, P3 and P6 to P11 depend on each other, so ADR 0046 and ADR 0052 solve them with one design.
P13 and P14 build on P6, so that design keeps layout, controls and hit testing independent of the
desktop and leaves room for focusable controls that take keys and IME input. P15 builds on P14,
because the desktop finder's query field is the first control that takes text input.

[visor-panels]: docs/visor-panels/README.md
[out-of-process]: docs/out-of-process-applications-plan.md
[adr-0020]: docs/adr/archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md
[adr-0040]: docs/adr/archive/0040-a-lifetime-processor-before-the-renderer-decides-when-scene-objects-end.md
[adr-0043]: docs/adr/archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md
[adr-0045]: docs/adr/0045-a-visor-is-an-arc-of-panels-laid-out-by-a-stage.md
[adr-0046]: docs/adr/0046-projects-and-launchers-are-layout-stages.md
[adr-0050]: docs/adr/archive/0050-structural-animations-run-in-the-renderer.md
[adr-0052]: docs/adr/archive/0052-controls.md
[adr-0054]: docs/adr/0054-the-desktop-finder-searches-what-views-show.md
[adr-0055]: docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md
[adr-0056]: docs/adr/0056-what-every-desktop-needs-is-reusable.md
