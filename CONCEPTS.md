# Massive concepts

Mechanisms that combine several terms of [`GLOSSARY.md`](GLOSSARY.md) and state rules across them.
The ADRs hold the reasons. A concept whose ADR is still in `docs/adr/` describes the design, and the
code may not follow it yet.

## Assembling a control

**Solves:** A control can be reused, extended, and arranged differently without changing the desktop
or the other controls.

**Terms:** control, control part, control behavior, control layout, control assembler, control
domain, child layouter

**How it works:** A control is assembled once from its parts, its behavior, and its layout. The
behavior says how the control reacts, and the layout says where its parts and children go. The
assembled control does everything that is the same for all controls, such as finding a control,
offering keys, and passing on sizes.

**Rules:**

- A layout run never calls a control. The layout inputs exist only in the arrangement tree, and the
  control reads and changes them through its children.
- Every control is a control part. A part that has to react to events or keys becomes a control, and
  the layout around it stays the same.
- A behavior does nothing by default: keys pass through, events are ignored, the control around it
  decides the camera, and the focus stays.
- A part that the layout does not name is not shown, and nothing reports it.

**Decided in:** [ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- SwiftUI's [`Layout`](https://developer.apple.com/documentation/swiftui/layout) is a value apart
  from the views it arranges, and sees only proxies of them. **Difference:** it still measures the
  views during a run, while a layout run here never calls a control.
- WPF's [parts and states model](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/controls/creating-a-control-that-has-a-customizable-appearance)
  separates a control's logic from its parts. **Difference:** it finds parts by a string name and
  they may be missing. Here they are fields.
- React Aria's [hooks](https://react-aria.adobe.com/hooks) use "behavior" in the same sense.
  **Difference:** they include accessibility attributes, which controls here don't have.

## Identifying a control

**Solves:** Focus, hits, and events find the right control while controls move and disappear, and
without knowing the application's names.

**Terms:** control id, target, control tree, arrangement tree

**How it works:** A control is identified by its outermost layout item. The arrangement tree knows
which item is inside which, so it also knows the path from the outermost control to any other. A
target is the name of a thing in the application, which translates between the two.

**Rules:**

- A control keeps its id wherever it moves, and its new path counts at once, before the next layout
  run.
- The id of a dropped control finds nothing, and no other control gets it.
- Every control has an outermost layout item of its own, also when its layout has only one member.
- Whatever outlives a control or names something that does not exist yet, such as a command or the
  configuration, uses a target.

**Decided in:** [ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- Bevy's [`Entity`](https://docs.rs/bevy_ecs/latest/bevy_ecs/entity/index.html) is a generational
  id: a stale one finds nothing, although its place is reused. **Difference:** a control id is not
  created for the purpose. It is the key of a layout item that exists anyway.
- The DOM separates a node from its `id` attribute, and
  [`moveBefore`](https://dom.spec.whatwg.org/#dom-parentnode-movebefore) moves a node without losing
  its state. **Difference:** the name is an attribute of the node. Here a target can name something
  that does not exist yet.
- React identifies a component by its [position and key](https://react.dev/learn/preserving-and-resetting-state).
  **Difference:** there the state belongs to the place in the tree. Here a control keeps its
  identity wherever it moves.

## Offering a key

**Solves:** A shortcut of the desktop works although an application has the focus, while the
application keeps the keys that are its own.

**Terms:** key order, key facts, control tree

**How it works:** A key is offered to the controls on the path to the focused one, one after the
other. The key order says for each shortcut whether the outermost or the focused control is asked
first. The first control that consumes the key ends the delivery. A control decides separately about
a key while it has the focus itself, and about one while a control inside it does.

**Rules:**

- A key that is no shortcut is offered to the focused control first.
- Key delivery ends at a focused instance, so a key it has no use for never reaches the controls
  around it.
- An application sees a release only for a press it saw, and its held keys are released before it
  loses the focus.
- Events other than keys go to one control and do not travel along the path.

**Decided in:** [ADR 0020](docs/adr/archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md),
[ADR 0029](docs/adr/archive/0029-exceptional-desktop-behaviors-are-decided-by-the-desktop-policy.md),
[ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- Compose offers every key twice, from the outside in with
  [`onPreviewKeyEvent` and back with `onKeyEvent`](https://github.com/androidx/androidx/blob/androidx-main/compose/ui/ui/src/commonMain/kotlin/androidx/compose/ui/input/key/KeyInputModifier.kt),
  as WPF does with [tunneling and bubbling](https://learn.microsoft.com/en-us/dotnet/desktop/wpf/events/routed-events-overview).
  **Difference:** here a key goes along the path once, in the order that its shortcut sets, so the
  order is decided in one place instead of by each control.
- UIKit's [`wantsPriorityOverSystemBehavior`](https://developer.apple.com/documentation/uikit/uikeycommand/wantspriorityoversystembehavior)
  also sets the priority per shortcut. **Difference:** it only ranks a command against the
  focused text input.
- [Wayland](https://github.com/gitlab-freedesktop-mirrors/wayland/blob/main/protocol/wayland.xml)
  forbids a release without a press, too. **Difference:** when the focus leaves, a client there
  forgets its held keys itself. Here it gets their releases.

## Passing the focus on

**Solves:** The focus reaches the control the user means, although only the controls themselves know
which of their children that is.

**Terms:** focus reason, remembered child

**How it works:** A control that is about to get the focus is asked, with a focus reason, which of
its children takes it. That child is asked in turn, until one keeps the focus. Each control
remembers the child that last had it.

**Rules:**

- Zooming in goes one step only, so the controls further down are asked as if they replaced a
  focused one.
- The remembered child is recorded when the focus leaves, along the path of that moment, so a slot
  that moved is remembered where it is now.
- When the remembered child is removed, nothing is remembered.
- When the focused control is removed, the first existing candidate of the desktop policy takes the
  focus. A candidate that holds the removed control keeps it without being asked.

**Decided in:** [ADR 0018](docs/adr/archive/0018-zoom-is-a-level-relative-to-the-focused-target.md),
[ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- Compose's [`onEnter`](https://github.com/androidx/androidx/blob/androidx-main/compose/ui/ui/src/commonMain/kotlin/androidx/compose/ui/focus/FocusProperties.kt)
  and [`focusRestorer`](https://github.com/androidx/androidx/blob/androidx-main/compose/ui/ui/src/commonMain/kotlin/androidx/compose/ui/focus/FocusRestorer.kt)
  know the direction of the focus and return to the child that last had it. **Difference:** they are
  set up per group. Here every control remembers its child, and the reasons are more than
  directions.
- UIKit's [`preferredFocusEnvironments`](https://developer.apple.com/documentation/uikit/uifocusenvironment/preferredfocusenvironments)
  is asked in turn, too. **Difference:** it gets no reason, and answers with a list.
- HTML moves the focus to the viewport when the
  [focused element disappears](https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model).
  **Difference:** here the desktop policy names what takes its place.

## Navigating to a neighbor

**Solves:** Arrow keys follow what the user sees, in every arrangement and across nested ones.

**Terms:** child layouter, navigation column

**How it works:** An arrow key asks the controls on the path from the inside out. In each, the child
layouter that placed the children names the neighbor of the child on the path. The first neighbor
found takes the focus.

**Rules:**

- Without a neighbor anywhere on the path, nothing happens.
- Up and down keep to the navigation column, so that a short row does not change it. Left and right
  clear it.
- The navigation column counts only in the matrix it was set in. In another matrix, the column of
  the child on the path takes its place.

**Decided in:** [ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- Avalonia's [`INavigableContainer`](https://github.com/AvaloniaUI/Avalonia/blob/master/src/Avalonia.Base/Input/INavigableContainer.cs)
  lets the panel that placed the children name the next one. **Difference:** it does not remember a
  column.
- [CSS Spatial Navigation](https://www.w3.org/TR/css-nav-1/#nav) goes from the inside out as well.
  **Difference:** it compares the boxes on the screen. Here the layouter knows its rows and columns.
- Text editors remember a column in the same way, such as AppKit's
  [`anchorPositionOffset`](https://developer.apple.com/documentation/appkit/nstextselection/anchorpositionoffset).
  **Difference:** the navigation column belongs to one matrix.

## Answering the camera

**Solves:** The camera frames what fits the focus and the zoom level, without one place that knows
every type of control.

**Terms:** control, control domain, target box

**How it works:** The controls on the path are asked from the focused one outwards what to show at
the zoom level. The first that knows answers with a camera.

**Rules:**

- The outermost control answers at every zoom level.
- The camera of an extended selection is not asked for this way, because a selection spans several
  slots and no single control owns it.

**Decided in:** [ADR 0018](docs/adr/archive/0018-zoom-is-a-level-relative-to-the-focused-target.md),
[ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- UIKit's [`targetViewController(forAction:sender:)`](https://developer.apple.com/documentation/uikit/uiviewcontroller/targetviewcontroller%28foraction:sender:%29)
  walks outwards to the first that has an answer. **Difference:** it looks for who handles an action
  and not for what to show.
- Unreal asks its [view target](https://dev.epicgames.com/documentation/en-us/unreal-engine/cameras-in-unreal-engine)
  for the camera. **Difference:** only that one actor is asked, and there is no zoom level.
- No counterpart asks the focus path what to show at a zoom level (researched 2026-12-28).

## Hitting a control

**Solves:** A click reaches the control the user sees at that place, also in 3D and while dragging
beyond its edge.

**Terms:** hit target, link count, control id

**How it works:** The window position becomes a ray. It hits a control at its outermost layout item,
and the nearest hit wins. The answer is a control id.

**Rules:**

- Parts are not hit themselves, so a click on a title bar goes to the control that holds it.
- At the same distance, the higher link count wins, so an item wins over what it covers.
- A control decides whether a ray can hit it and those inside it, or only those inside it. The ray
  passes through a control that it cannot hit.
- While a control has captured the pointer, the ray meets the plane of that control, also outside
  its bounds.

**Decided in:** [ADR 0052](docs/adr/archive/0052-controls.md),
[ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- [Pointer capture](https://w3c.github.io/pointerevents/#setting-pointer-capture) in the DOM sends
  the pointer to one element until it is released. **Difference:** it defines no position on the
  element's plane.
- Unity's [`RectTransformUtility`](https://github.com/Unity-Technologies/UnityCsReference/blob/master/Modules/UI/ScriptBindings/RectTransformUtility.cs)
  meets the plane of a rectangle also outside its bounds, as here.
- Bevy's [`PointerHits`](https://docs.rs/bevy_picking/latest/bevy_picking/backend/struct.PointerHits.html)
  are sorted by layer first and by distance second. **Difference:** here the distance comes first,
  because controls stand in one 3D space, where the nearer one covers the other.
- React Native's [`pointerEvents`](https://reactnative.dev/docs/view#pointerevents) has the same two
  cases, `auto` and `box-none`. **Difference:** it can also exclude the views inside, with `box-only`
  and `none`. Nothing needs that here yet.

## Entering and staying invisible

**Solves:** Something new appears from where it belongs, and nothing animates that nobody saw
before.

**Terms:** entrance, target box, arrangement tree

**How it works:** An item that a layout run places, and the run before it did not, appears in its
place or out of a given box. The layout run calculates the start, because only it knows the size of
the item.

**Rules:**

- The start is the middle of the box, as large as fits into it, and counts from where the parent was
  before the run.
- When no run has placed the parent yet, or the box is in another coordinate space, the item appears
  in its place.
- The box counts only in the next layout run. An item that disappears and appears again later does
  so in its place.
- An invisible placement is a placement. An item that turns visible later moves on from its place
  and has no entrance.
- An item that is invisible after the run takes its new size without animating.
- Only a layout run takes a placement away, so an item that is detached and inserted elsewhere
  before the next run moves on from its old place.

**Decided in:** [ADR 0050](docs/adr/archive/0050-structural-animations-run-in-the-renderer.md),
[ADR 0052](docs/adr/archive/0052-controls.md),
[ADR 0055](docs/adr/0055-controls-are-assembled-from-parts-behavior-and-a-layout.md)

**Elsewhere:**

- CSS [`@starting-style`](https://drafts.csswg.org/css-transitions-2/#defining-before-change-style)
  states where a new element starts. **Difference:** it is resolved against the parent's new style.
  Here the box counts from where the parent was, because the parent is still shown there. In CSS, an
  element that was not displayed counts as new. Here an invisible item does not.
- UIKit's [`initialLayoutAttributesForAppearingItem(at:)`](https://developer.apple.com/documentation/uikit/uicollectionviewlayout/initiallayoutattributesforappearingitem%28at:%29)
  lets the layout answer where a new item starts, or that it appears at once. **Difference:** here
  the caller hands over the box, and the layout run fits the item into it.
- No counterpart was found for an invisible item that takes a new size without animating (researched
  2026-12-28).
