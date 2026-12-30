# Controls are assembled from parts, a behavior, and a layout

**Solves:** Another application can build a desktop of its own only by copying code, because one
system has to know every kind of target to deliver a key, move the focus, or point the camera.

## Status: proposed

Builds on [ADR 0052](archive/0052-controls.md). Its arrangement tree, layout run, and owners stay as
they are. A hit test can now be limited to what is inside one control.

Amends:

- [ADR 0052](archive/0052-controls.md): a control is a struct with its parts, wrapped by one generic
  `Control` that holds its child controls, where ADR 0052 has one plain struct per control. Child
  controls are boxed. A control is identified by its outermost layout item, so the event router
  works with ids of controls, which ADR 0052 rejected until it is needed. The control assembler
  creates the arrangements. The trait `Control` becomes `ControlPart`. `LayoutItem::enter_from`
  replaces `Entry` and counts for one run, where an `Entry` applies again each time the item
  appears. On ungrouping, the parent's header moves to its new place when the parent holds nothing
  else, where ADR 0052 fades it out and creates another one. What is known about a view is in its
  hosted view, where ADR 0052 keeps it in `InstanceState`.
- [ADR 0018](archive/0018-zoom-is-a-level-relative-to-the-focused-target.md): each control answers
  what the camera frames and which child takes the focus. A project remembers the child that last
  had the focus, where ADR 0018 has it remember a slot.
- [ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md): a key
  is offered to the outermost control first or to the focused one first, depending on the key, where
  ADR 0020 always starts at the outermost.
- [ADR 0046](0046-projects-and-launchers-are-layout-stages.md): the matrix and the visor become
  child layouters, which also decide where an arrow key goes. The title, cursor, IME area, and held
  keys of a view are in its hosted view instead of `InstanceState`, so every view gets a hosted view
  as soon as it exists, also while it has no place yet.

## Problems this ADR should solve

- [P13](../../ROADMAP.md#p13-the-desktop-is-a-control): mostly. The desktop becomes a control like
  the projects it holds, and focus, arrow keys, and cameras are answered by controls. Planning and
  applying commands stays in `DesktopSystem`.
- [P17](../../ROADMAP.md#p17-another-application-can-build-a-desktop-of-its-own): partly. The
  controls, the walks, and camera framing become reusable. The keyboard focus, the animated camera,
  and what the window shows follow in [ADR 0056](0056-what-every-desktop-needs-is-reusable.md).
- [P14](../../ROADMAP.md#p14-controls-take-text-input-keys-and-the-ime): prepared, not solved. Every
  control can take keys and events, and a part such as a title bar can become a control later. Text
  editing and the IME need an ADR of their own.

## Context

After ADR 0052, everything the desktop draws is a control, but a control only covers drawing and
layout. Everything else about a control is decided outside of it, by code that matches on
`DesktopTarget`:

| Question | Decided today in `desktop/src/desktop_system/` |
| --- | --- |
| Which controls does a key pass through? | `key_delivery.rs`, `key_levels` |
| What does an arrow key focus? | `navigation.rs`, `navigation/matrix_navigation.rs` |
| Which child takes the focus? | `navigation/focus_targets.rs` |
| What does the camera frame? | `navigation/zoom_geometry.rs` |
| Which controls show the MCP activation? | `mcp_indicator.rs`, `refresh_project_indicators` |
| Which control does an event go to? | `event_forwarding.rs` |

This has three consequences:

- **A new kind of control changes the system.** Each of these places needs another case for it.
- **Nothing of it can be reused.** An application that wants its own desktop, with other things in
  it than projects and launchers, would have to copy these modules.
- **The desktop describes itself twice.** `matrix_navigation.rs` searches neighbors in the
  configuration, while the `Matrix` layouter places the same slots by the same positions.

Controls also repeat themselves. `ProjectControl`, `LauncherControl`, and `InstanceControl` each
create an outer arrangement and an inner one, keep both in step with their list of children, and
forward `apply_layout`.

## Decision

A control is put together from three things: its **parts**, its **behavior**, and its **layout**.
`assemble_control` combines them. The result owns the child controls and does everything that is the
same for all controls.

| Crate | Holds |
| --- | --- |
| `massive-controls` | The assembler, the walks through the control tree, hit testing, camera framing, and the child layouters `Matrix` and `Visor`. It names no project, launcher, instance, or desktop command. |
| `massive-instances` (new) | What runs applications and shows their views: the instance manager and the hosted view. |
| `massive-input` | `Direction` and `HeldKeys`, which several of the other crates need. |
| `massive-desktop` | The parts and behaviors of the desktop, projects, launchers, and instances, their commands, and the desktop policy. |

### Behavior is how a control reacts, layout is where its contents go

Where a control puts its contents could be called behavior, too. Here, **behavior** only means how a
control reacts. The **layout** is kept apart from it, because the two are used at different times
and see different things:

| | Behavior | Layout |
| --- | --- | --- |
| What it is | functions of the control (`ControlBehavior`) | a description that is handed over once, when the control is assembled (`ControlLayout`) |
| Used when | a key, an event, or the focus arrives, or the camera asks what to show | a layout run places what changed |
| Sees | the whole control, with its parts and children | sizes and layout inputs, never the control |
| Lives in | the control | the arrangement tree |

- A layout run never calls a control (ADR 0052). If a behavior placed the children, every run would
  have to go through the controls.
- The same parts and the same behavior can be assembled with another layout, so another application
  can arrange a control differently.
- They meet in two places. The behavior names the types of the layout inputs, because it changes
  these inputs, such as the position of a slot. The child layouter answers which neighbor an arrow
  key reaches, because only it knows where the children are.

### Some behavior is standard, the rest is stated

Everything mechanical is the same for every assembled control, and nothing has to be set up for it:
passing on sizes, finding a control, offering keys along the path, remembering the focused child,
and hit testing. How a control reacts is stated by its type, with the functions of
`ControlBehavior`. Their defaults do nothing: keys pass through, events are ignored, the control
around it decides the camera, and the focus stays. The focus is not passed on by default, because
projects, launchers, and instances each choose another child, and the author of a new control should
decide it.

### A control is a part, too

- **Control part**: anything a layout can place. It has one outermost layout item and takes its new
  size after a layout run. A title bar, a launcher's face, and a badge are control parts, and so is
  every control.
- A part that only shows something stays a plain part, held in a field of its control. A part that
  has to react to events or keys becomes a control. Its struct stays the same and gains a
  `ControlBehavior`, and the field that holds it becomes a `Control<TitleBar, _>`. The layout of the
  control around it does not change, because both are parts.
- Such a control in a field has an id like any other, but no walk finds it and no ray hits it,
  because it is not one of the `children`. A function that makes the walks find it is built together
  with the first title bar that needs it, not before.
- A part is never replaced by another one, because the new one would not be in the layout. On
  ungrouping, for example, the header of the outer project moves to its new place instead of being
  created again there (`ProjectOperations::move_header_on`). It does so only when the outer project
  holds nothing else, because everything in it would be dragged along. The headers of the projects
  around it move under the same condition, from the inside out, up to the first that holds something
  else.
- The size walk panics when it finds another part where the layout named one, or another child than
  the one that was inserted.
- An operation that touches only the parts is a method of the parts struct. One that also needs the
  children or the control's own layout item is a method of a trait, such as
  `project.move_header_on(slot)` of `ProjectOperations`. Rust allows only `massive-controls` to add
  methods to `Control` directly (error E0116). The bodies are the defaults of the trait, which
  requires `BorrowMut` of the control, so that each signature is written once and the
  implementation is empty.

### A control tree has one control domain

The **control domain** names the types that all controls of one tree share: command, key facts, and
zoom level. The application defines them.

- A behavior is implemented for a domain. A desktop control implements it for `DesktopDomain`. A
  reusable control implements it for every domain that understands its commands, such as
  `impl<D: ControlDomain> ControlBehavior<D> for TabStrip where D::Command: From<TabCommand>`, and
  then fits into any tree without an adapter.
- `TargetControl` or any other second hierarchy does not exist.

### A control is identified by its layout item

A **control id** identifies a control for as long as the control lives, wherever it moves. It is the
control's outermost layout item, which every control has anyway. The keyboard focus, the pointer
focus, hits, and the walks use control ids, so `massive-controls` needs no names from the
application.

- **The arrangement tree knows what a control is inside of**, because every layout item has an
  owner. The controls store no links to their parents, and the application does not have to say
  which control holds another one. An answer cannot contradict the controls, also while a change is
  only half applied.
- After a control moved, its id is found at the new place at once, before the next layout run. While
  it is taken out of the tree, a walk from the outermost control does not find it. After it was
  dropped, nothing finds its id, and no other control gets it.
- Every control creates an outermost layout item of its own, also when its layout has only one
  member. Otherwise, a control whose only member is another control would share its id.
- An id is valid only in the task whose arrangement tree holds the layout item, as every
  `LayoutItemRef` (ADR 0052).

**`DesktopTarget` stays in `massive-desktop`, as the name of a thing.** Commands, planned changes,
the selection, and the configuration use names, because they outlive a control and can name an
instance that does not exist yet. `DesktopSystem` translates between the two:

- `control_of` finds the control of a name. It follows the configuration from the outside in, and
  searches the children of each control for the id that their parts hold. It keeps no map that would
  have to be updated.
- `target_of` returns the name of a control. It asks for the type of the parts. A view does not know
  its instance, so its name takes it from the path.
- `focused_target` returns the name of the control that has the keyboard focus.
- A planned change of the focus holds a name. It is translated when the change is applied, and the
  changes before it have created the control by then.
- A function that visits all views, such as after a window resize, walks the control tree instead of
  finding each view by its name, which would be quadratic in the number of slots.

### The layout is attached when the control is assembled

- A `ControlLayout` says how the parts and the children are arranged: `only` one member, `stacked`
  members, members `arranged` by any arrangement layouter, and `anchored` parts. A control's parts
  do not know how they are arranged, and `Badge` no longer anchors itself. A layout reads a part
  through a function on the parts struct, such as `ProjectParts::header`.
- A part is anchored to a coordinate space or to another layout item, such as the desktop's badge to
  its viewport. It cannot be anchored to the control it belongs to, which does not exist yet.
  `BadgeStyle::anchoring` returns where the layout anchors a badge of that style.
- The children are arranged by a **child layouter**, such as `Matrix` or `Visor`. It is a pure
  computation that holds nothing but its style. What it needs to know is the **layout input** of the
  control, such as the column count, and of each child, such as a slot position. Whoever assembles
  the control chooses the child layouter, and any with the same inputs fits.
- One arrangement layouter, the same for all controls and private to `massive-controls`, keeps the
  layout inputs in the arrangement tree and calls the child layouter. The inputs exist only there.
  The control reads and changes them through its `children`, so the child list and the inputs cannot
  diverge. Reading returns a copy, because nothing inside the arrangement tree can be borrowed from
  outside. It needs no sizes, so it also works before the first layout run.
- The arrangement tree does not know controls, and a layout run does not call them (ADR 0052).
- A part that the layout does not name stays detached and is therefore not shown. No message reports
  it. Inserting a child panics when the layout does not name the children.
- The layout of a living control cannot be exchanged. Nothing needs it yet.

### Children are boxed, and addressed by their index

- A control keeps its children as `AnyControl` in one list, in the order in which its child layouter
  gets them. A control can therefore hold children of any kind, and the enum `SlotControl`, which
  only tells a nested project from a launcher, goes away. Its name becomes the alias of the desktop
  for the `AnyControl` of a slot.
- A child is addressed by its `ChildIndex`, which holds until the next child is inserted or taken.
  `index_of` finds the index of a control id in a map that the list keeps in step. A map with a fast
  hasher takes about 3 ns at every size, while a search takes 10 ns for 40 children and 39 ns for
  200 (2026-12-28).
- Inserting or taking a child in the middle renumbers the children behind it in the same control.
- A caller that needs the concrete control asks for it by the type of its parts, such as
  `child.get_mut::<LauncherParts>()`, or takes it out of its box with `downcast`.
- A ray hits a control at its outermost layout item, and parts are not hit themselves. A click on a
  title bar or a header therefore still selects the instance or the project.
- The behavior function `hittability` answers whether a ray can hit a control and those inside
  it, or only those inside it. The ray passes through a control that it cannot hit to what is behind
  it. A view cannot be hit until its application shows it, so a click there selects its instance.
  The hit test asks the control, because a stored answer would have to be changed with every fact
  that it depends on.

### Every control can walk what is inside it

The walks through the control tree are methods of `Control`, and they start at any control. The
desktop control is therefore a control like any other, a project's keys can be tested without a
desktop, and a whole desktop could be put inside another control. A behavior sees its own control
and never a path.

- `find_control_mut` returns the control of an id for changing it. Events, commands, and changes
  use it.
- `offer_key_input`, `find_focus_after_arrow`, and `compute_camera_for` ask the controls on the way
  to the focused one, which `path_to` returns.
- `hit_test` returns what a ray hits inside the control, and the control itself when the ray hits
  nothing inside. While a control has captured the pointer, it returns where the ray meets the plane
  of that control. The application only turns the window position into a ray. The desktop's pointer
  focus is therefore not lost over empty space.
- A walk finds the control it starts at, too, so the outermost control needs no special case.
- A control that was dropped is not found, so an event for it is dropped.
- While nothing has the focus, the application starts no walk for it.

### Controls are asked for a key one after the other

A key is offered to the controls on the path to the focused one, one after the other.
The first that does not answer `Pass` is the consumer, and key delivery ends there. The consumer
decides the input focus, as in ADR 0020.

Two controls can want the same key. Cmd+T starts an instance although an application is focused,
while Esc belongs to that application before the desktop may use it. The **key order** therefore
says who is asked first, and `when::offering_key` decides it for each shortcut (ADR 0029):

| Key order | Keys |
| --- | --- |
| `OutermostFirst` | Cmd+Enter, Cmd+Esc, starting and closing an instance, adding a launcher, grouping, ungrouping, navigating, extending and moving the selection, zooming |
| `FocusedFirst` | Enter, Esc, Cmd+A, removing a slot, and every key that is no shortcut |

| Control | Consumes |
| --- | --- |
| Desktop | Cmd+Enter while it has the focus itself. Esc, Cmd+Esc, navigating, extending and moving the selection, zooming, adding a launcher, grouping, and ungrouping. |
| Project | Enter, Cmd+Enter, and removing its slot while it has the focus itself. Cmd+A while something in its matrix has the focus. |
| Launcher | Enter, Cmd+Enter, starting an instance, and removing its slot, all while it has the focus itself. |
| Instance | Cmd+Enter until it is fully zoomed in, starting an instance, and closing it. Every other key while it has the focus itself. |
| View | Every key, which it forwards to its application. |

- **A control states separately what a key does while it has the focus itself, and while a control
  inside it does.** Key delivery calls `handle_key_input` for the focused control, and
  `handle_key_input_for_inner_control` for those around it. With one function and a flag, a control
  that forgets to read the flag would take keys that are meant for something inside it.
- **Key delivery ends at a focused instance.** An instance has the focus itself after a click on its
  title bar, or while its application shows no view yet. It forwards the keys it has no use for to
  itself, where they are dropped, and the input focus stays at the desktop. Otherwise plain Esc
  would escape the instance, and Cmd+A would select all slots.
- An application keeps plain Esc and Cmd+A because its view is asked first.
  `when::pressing_escape` no longer has to be told that an instance has the focus.
- `OfferedKeyInput` carries **key facts**, which are what a control cannot see from its place: which
  shortcut the key is, whether the focused control is fully zoomed in, and whether the selection is
  extended.
- A control does not look up parameters. `StartInstance` names an `InstanceOrigin`, the launcher or
  the instance to start from, and the desktop system reads the parameters when it plans the command.

**Presses and releases are matched where events reach an application.** An application must see a
release for every press it saw, and no other release, although a control may have consumed one of
the two and the focus may move while a key is held. `HeldKeys` drops a release without its press,
and releases the held keys before the focus is lost. A hosted view uses it for its application. The
shell uses it in `InstanceHost::forward`, for an instance that draws a view. An instance that draws
its own windows, such as the desktop, gets the events of the window as they are.

### Events go to one control

`EventRouter` stays as it is and decides which control an event goes to, now with `ControlId` as its
target type. It gets the path to a control from the outermost control, which implements
`PathResolver`. `Control::find_control_mut` finds the control, and `handle_event` may change it
and return a command, which is planned like a command from a key. There is no bubbling of events.
Nothing needs it, and a hit already returns the control that should answer.

### Controls answer where the focus goes

`find_child_to_focus` asks a control which of its children the focus goes to, with a **focus
reason**. A control that answers `None` keeps the focus. Otherwise the child it named is asked in
turn, until one answers `None`. After `ZoomingIn`, the children are asked with `Replacing`, because
Zoom In goes one step only. Every other reason stays the same on the way down.

| Control | `Moving` | `ZoomingIn` | `Entering` | `Replacing` |
| --- | --- | --- | --- | --- |
| Project | its remembered child, else none | its remembered child, else its first child | its remembered child, else its first launcher | none |
| Launcher | its center instance, else the one at the edge the focus comes from | none | its center instance, else its first | like `Entering` |
| Instance | its shown view | none | its shown view | its shown view |

- A project's "first" child is the first in matrix order, by the position of its slot and not by its
  place in the list of children, which it keeps when it moves.
- "Its first launcher" is the first child that is a launcher or a project with a launcher somewhere
  inside. An empty project is passed over, as today. A project on the way there is asked in turn, so
  its own remembered child counts.
- `DesktopSystem` asks the focused control with `ZoomingIn` when it cannot zoom in any further, and
  a focused project with `Entering` on Enter and Cmd+Enter. While the desktop has the focus, it asks
  the root project, because the desktop stands for it. Cmd+Enter on a launcher or an instance
  changes only the zoom level.
- **The remembered child** is the one that last had the focus. `remember_focus` records it along the
  path to the focused control when the focus leaves that control. It takes the path of that moment,
  so a slot that was grouped or moved to another project while it had the focus is remembered by its
  new project. A slot that moves keeps being remembered, and nothing has to be corrected when slots
  are inserted before it. When the child is removed, nothing is remembered. A focused control that
  is no longer in the tree, such as a project that was ungrouped, changes nothing.
- When the focused control is removed, the desktop policy still names the candidates. The first that
  exists takes the focus with `Replacing`. A candidate that holds the removed control takes the
  focus without being asked, because it could name that control. So the focus goes to the launcher
  whose last instance stops, and to the instance whose view is hidden.
- The launcher's function that removes an instance also clears the visor's center when it was that
  instance.

### Arrow keys ask the layouter that placed the children

An arrow key asks the controls on the path from the inside out. In each, the child layouter answers
`neighbor` for the child on the path. The first neighbor found takes the focus with
`Moving(direction)`. Without one, nothing happens. Removing a slot asks a single control in the same
way, to find the slot beside the removed one.

The **navigation column** is the column that up and down keep to. It belongs to the matrix it was
set in. In another matrix, the column of the child on the path counts instead and becomes the new
navigation column, which the child layouter returns as `column_of`. Left and right clear it.

### Cameras are answered from the inside out

The controls on the path are asked from the focused one outwards. The first that knows what to show
at the zoom level answers with a camera. `CameraContext` holds what is the same for all of them: the
zoom level, and the window size that the content has to fit into.

| Control | Focused itself | With a focused child |
| --- | --- | --- |
| View | none | |
| Instance | `Focus`: itself | `Focus`: itself |
| Launcher | `Focus`, `Slot`: itself | `Slot`: itself |
| Project | `Focus`, `Slot`: itself | `Row`: the row of the child, `Project`: itself |
| Desktop | everything | everything |

What Zoom In and Zoom Out do to the zoom level and across projects stays in `DesktopSystem` (ADR
0018). So does the camera of an extended selection, in `desired_camera.rs`, because a selection
spans several slots and no single control owns it.

The calculations behind these cameras move to `massive-controls` as `OverviewBounds`,
`turned_camera`, and `pixel_perfect_camera`, because every control that answers `camera` needs them.

### The desktop tells its controls the slot extent and the MCP activation

- A control gets both through its constructor, so it is never shown without them.
- When one of them changes, a function of the project sets it, here and in everything below. There
  is one function for each, and one for the sizes of the views. The MCP activation is derived from
  the configuration on the way down.
- The walk ends at the launchers. A launcher passes the MCP activation on to its instances itself,
  because they always show the same one.
- `known_slot` finds out whether a slot holds a project or a launcher, and panics on another kind.
  It is private to the project control, so a new kind of slot changes only that file. Its functions
  match on the result, `KnownSlotControl`, so the compiler finds each of them when that gets a new
  variant. The launcher panics on a child that is no instance. A new kind of control can therefore
  not miss the MCP activation indicator, which shows the user where agents can act (ADR 0036).

### Where an entrance starts is calculated by the layout run

`LayoutItem::enter_from` takes the target box that a new item comes out of. The caller reads it
before the layout run, because the run may move the item it belongs to. The run knows the size of
the new item, and starts it in the middle of the box, as large as fits into it. `LauncherControl` no
longer calculates this from sizes that no run has confirmed.

The box counts from where the parent was before the run, because the parent is still shown there
when the animation starts. The run calculates this before it places anything, so it does not matter
whether the item was inserted before the call or moves to another parent after it. When no run has
placed the parent yet, or the box is in another coordinate space, the item appears in its place.

The box counts only in the next run. An item that disappears and appears again later does so in its
place, unless it gets a box again. The box belongs to that run and not to the item, so items without
one store nothing for it.

An entrance runs when a layout run places an item that the run before it left unplaced, or
that no run has placed yet. The item then also gets its size, even if the size is the same as
before, and its control shows it without animating.

- **An invisible placement is a placement.** The instances of a collapsed visor are placed at its
  front, and only the one at the center is visible. When the visor expands, the others fan out from
  there. They have no entrance again and get no size again. An item that is placed invisibly
  at first has its entrance then, unseen.
- **Only a layout run takes a placement away.** An item that is detached and inserted elsewhere
  before the next run moves on from its old place. A run that finds the item detached leaves it and
  everything inside it unplaced.

### An invisible item takes its new size without animating

A control animates a new size only when its layout item is visible after the layout run that gives
the size. `LayoutItem::animation_mode` already decides so for setters such as the one of a color.
Without the same rule for sizes, the title bars in a collapsed visor would animate when all panels
are resized, although nobody sees them, and one that turns visible meanwhile would appear at a width
in between.

- The layout run decides it when it places the item, because it knows the size, whether the item was
  placed before, and whether the item and those around it are visible now. It stores the whole
  `Resize`, so `Resizes::take` does not read the arrangement tree.
- An item that gets a new size in the run that makes it visible animates it.
- An item that gets a new size in the run that makes it invisible takes it at once, while it fades
  out.
- Whether an item was visible before the run does not count. The run places from the outside in, so
  when it reaches an item, it has already overwritten whether those around it were visible.

## Structures and API

### Parts and behaviors (`massive-controls`)

```rust
/// Something that a layout can place.
///
/// A layout only needs this much, so it arranges a title bar and a whole project in the same way.
pub trait ControlPart {
    /// Returns the outermost layout item.
    fn layout_item(&self) -> LayoutItemRef;

    /// Returns the outermost layout item, for a layout to place it.
    fn layout_item_mut(&mut self) -> &mut LayoutItem;

    /// Applies the new sizes in `resizes`, and passes `resizes` on to what is inside.
    ///
    /// Called after a layout run that resized items. It must not change the layout, such as by
    /// adding or removing an item or by setting its size.
    fn apply_layout(&mut self, _resizes: &mut Resizes) {}
}

/// The types that all controls of one control tree share.
///
/// They let controls that do not know each other work in the same tree.
pub trait ControlDomain: Debug + Sized + 'static {
    /// What a control asks the application to do.
    type Command;
    /// What a control has to know for a key and cannot see from its place in the tree.
    type KeyFacts;
    /// How much a camera shows around the focused control.
    type ZoomLevel: Copy;
}

/// Decides how a control reacts, such as to a key or to the focus.
///
/// Where its parts and children go is not decided here but by its [`ControlLayout`], because a
/// layout run never calls a control.
///
/// Every function has a default that changes nothing, so a control states only what it does. A
/// control is `Send`, because the task that owns the control tree may move between threads.
pub trait ControlBehavior<D: ControlDomain>: Debug + Send + Sized + 'static {
    /// Names the layout inputs that this control sets.
    ///
    /// Any child layouter with the same inputs can arrange the children.
    type ChildLayouter: ChildLayouter + ?Sized;

    /// Decides what a key does while this control has the focus itself.
    fn handle_key_input(
        _control: &Control<Self, D>,
        _key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Decides what a key does while a control inside this one has the focus.
    ///
    /// Without it, a shortcut such as the one that starts an instance would not work while an
    /// application has the focus.
    fn handle_key_input_for_inner_control(
        _control: &Control<Self, D>,
        _key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Handles an event that was sent to this control, such as a click on it.
    ///
    /// Returns the command that the event stands for, or `None` when it stands for none.
    fn handle_event(_control: &mut Control<Self, D>, _event: ViewEvent) -> Option<D::Command> {
        None
    }

    /// Computes the camera that shows this control or a part of it.
    ///
    /// `focused_child` is `None` when this control itself has the focus. Returns `None` to leave
    /// the camera to the control around this one.
    fn camera(
        _control: &Control<Self, D>,
        _focused_child: Option<ChildIndex>,
        _context: &CameraContext<D>,
    ) -> Option<PixelCamera> {
        None
    }

    /// Finds the child that the focus goes on to, or returns `None` to keep it in this control.
    fn find_child_to_focus(
        _control: &Control<Self, D>,
        _reason: FocusReason,
    ) -> Option<ChildIndex> {
        None
    }

    /// Returns which controls a ray can hit, of this one and those inside it.
    ///
    /// Each control inside still decides for itself.
    fn hittability(_control: &Control<Self, D>) -> Hittability {
        Hittability::All
    }
}
```

### Hits, keys, focus, and cameras (`massive-controls`)

```rust
/// Which controls a ray can hit, of a control and those inside it.
///
/// The ray passes through a control that it cannot hit to what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hittability {
    All,
    AllButItself,
}

/// A key that a control may consume, together with the key facts.
pub struct OfferedKeyInput<'a, D: ControlDomain> {
    pub input: &'a KeyInput,
    pub facts: &'a D::KeyFacts,
}

/// What a control did with a key.
pub enum KeyOutcome<C> {
    /// The control has no use for the key, so the next one is asked.
    Pass,
    Consumed(C),
    /// Send the event to the control that returned it, once it can be changed.
    Forward(ViewEvent),
}

/// Which of the controls on the path to the focused one is asked for a key first.
///
/// Without it, either no shortcut could win over the focused application, or no application could
/// keep a key that the desktop uses, too.
pub enum KeyOrder {
    OutermostFirst,
    FocusedFirst,
}

/// Where the delivery of a key ended.
///
/// The caller derives the input focus from it.
pub enum KeyDelivery<C> {
    /// No control had a use for the key.
    Dropped,
    Consumed(C),
    Forwarded { to: ControlId, event: ViewEvent },
}

/// Why the focus goes to a control, or on to one of its children.
///
/// A control picks another child for an arrow key than for Enter.
pub enum FocusReason {
    /// An arrow key moved the focus in this direction.
    Moving(Direction),
    /// Zoom In goes one step down.
    ZoomingIn,
    /// Enter goes down as far as possible.
    Entering,
    /// The control takes the place of one that had the focus, such as one that was removed.
    Replacing,
}

/// The column that the arrow keys up and down keep to.
///
/// Without it, passing a short row would move the focus to another column.
pub struct NavigationColumn {
    /// The control whose children have these columns.
    pub parent: ControlId,
    pub column: u32,
}

/// What a control needs to know to compute a camera, besides what it holds itself.
pub struct CameraContext<D: ControlDomain> {
    pub zoom_level: D::ZoomLevel,
    /// The size of the window that the camera has to fill.
    pub window_size: SizePx,
}
```

### The assembled control (`massive-controls`)

```rust
/// Identifies a control for as long as it lives, wherever it moves.
///
/// The focus and the pointer keep it instead of a reference, which would borrow the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ControlId(LayoutItemRef);

impl ControlId {
    /// Returns the outermost layout item of the control, such as to read where it is shown.
    pub fn layout_item(self) -> LayoutItemRef;
}

/// A control: its parts, its child controls, and its layout.
///
/// It does what is the same for all controls, so that their parts do not have to.
pub struct Control<C: ControlBehavior<D>, D: ControlDomain> {
    /// The parts, which are only reached through this field.
    pub content: C,
    pub children: ControlChildren<C, D>,
    // Private: the outer arrangement, a reference to its layout item, and how the members of the
    // layout are found in `content`.
}

/// A control whose type is not known, so that controls of different kinds can be kept in one list.
///
/// Only [`Control`] implements it. A walk reaches the controls inside a control through it.
pub trait AnyControl<D: ControlDomain>: ControlPart + Any + Debug + Send {
    fn id(&self) -> ControlId;

    /// See [`ControlBehavior::handle_event`].
    fn handle_event(&mut self, event: ViewEvent) -> Option<D::Command>;

    /// See [`Control::find_control_to_focus`].
    fn find_control_to_focus(&self, reason: FocusReason) -> Option<ControlId>;

    /// See [`ControlBehavior::handle_key_input`].
    fn handle_key_input(&self, key: &OfferedKeyInput<D>) -> KeyOutcome<D::Command>;

    /// See [`ControlBehavior::handle_key_input_for_inner_control`].
    fn handle_key_input_for_inner_control(
        &self,
        key: &OfferedKeyInput<D>,
    ) -> KeyOutcome<D::Command>;

    /// See [`ControlBehavior::camera`].
    fn camera(
        &self,
        focused_child: Option<ChildIndex>,
        context: &CameraContext<D>,
    ) -> Option<PixelCamera>;

    /// See [`ControlBehavior::hittability`].
    fn hittability(&self) -> Hittability;

    /// See [`ControlChildren::index_of`](super::ControlChildren::index_of).
    fn index_of_child(&self, control: ControlId) -> Option<ChildIndex>;

    fn child(&self, index: ChildIndex) -> &dyn AnyControl<D>;

    fn child_mut(&mut self, index: ChildIndex) -> &mut dyn AnyControl<D>;

    /// See [`ChildLayouter::neighbor`](crate::ChildLayouter::neighbor).
    fn neighbor_of_child(
        &self,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex>;

    /// See [`ChildLayouter::column_of`](crate::ChildLayouter::column_of).
    fn column_of_child(&self, child: ChildIndex) -> Option<u32>;

    /// Remembers `child` as the one that last had the focus.
    fn remember_focused_child(&mut self, child: ChildIndex);
}

impl<D: ControlDomain> dyn AnyControl<D> {
    /// Returns the control if its parts are a `C`.
    pub fn get<C: ControlBehavior<D>>(&self) -> Option<&Control<C, D>>;

    /// Returns the control for changing it if its parts are a `C`.
    pub fn get_mut<C: ControlBehavior<D>>(&mut self) -> Option<&mut Control<C, D>>;

    /// Takes the control out of its box if its parts are a `C`, or returns it unchanged.
    pub fn downcast<C: ControlBehavior<D>>(self: Box<Self>) -> Result<Control<C, D>, Box<Self>>;
}

/// The child controls of a control, in the order in which its child layouter gets them.
///
/// It keeps the controls, their indices, and their layout inputs in step. A [`ChildIndex`] holds
/// until the next child is inserted or taken.
pub struct ControlChildren<C: ControlBehavior<D>, D: ControlDomain> {
    children: Vec<Box<dyn AnyControl<D>>>,
    indices: FxHashMap<ControlId, ChildIndex>,
    // Private: the arrangement of the children, and the id of the child that last had the focus.
}

pub type ControlLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ControlLayoutInput;
pub type ChildLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ChildLayoutInput;

// A child is also reached with `children[index]`, by `Index` and `IndexMut`. Assigning another
// control to a child is a bug, and the next size walk that reaches the child panics. Detaching or
// anchoring the layout item of a child is a bug, too, because the child stays in the list and loses
// its layout input.
impl<C: ControlBehavior<D>, D: ControlDomain> ControlChildren<C, D> {
    /// Returns the index of a child, or `None` when the control is not one of the children.
    pub fn index_of(&self, control: ControlId) -> Option<ChildIndex>;

    pub fn len(&self) -> usize;
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &dyn AnyControl<D>>;
    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = &mut dyn AnyControl<D>>;

    /// Inserts a child before the one at `index`, or behind all others when `index` is `len()`.
    ///
    /// Returns the id of the child. Panics if `index` is larger, or if the layout does not name the
    /// children.
    pub fn insert_at(
        &mut self,
        index: ChildIndex,
        input: ChildLayoutInput<C, D>,
        control: impl Into<Box<dyn AnyControl<D>>>,
    ) -> ControlId;

    /// Removes a child without dropping it, so it can move to another control.
    pub fn take(&mut self, index: ChildIndex) -> Box<dyn AnyControl<D>>;

    /// Finds the child next to `child`, or returns `None` when there is none in that direction.
    ///
    /// Up and down keep to the column of `child`.
    pub fn neighbor(&self, child: ChildIndex, direction: Direction) -> Option<ChildIndex>;

    /// Returns the child that last had the focus, itself or through something inside it.
    ///
    /// Returns `None` when no child had it, or when that child was taken.
    pub fn last_focused(&self) -> Option<ChildIndex>;

    /// Returns what the child layouter knows about the control, such as its column count.
    pub fn control_input(&self) -> ControlLayoutInput<C, D>;

    /// Changes what the child layouter knows about the control.
    pub fn update_input(&mut self, change: impl FnOnce(&mut ControlLayoutInput<C, D>));

    /// Returns what the child layouter knows about a child, such as its slot position.
    pub fn child_input(&self, child: ChildIndex) -> ChildLayoutInput<C, D>;

    /// Changes what the child layouter knows about a child.
    pub fn set_input(&mut self, child: ChildIndex, input: ChildLayoutInput<C, D>);

    /// Returns the size that all children together ask for, or `None` before the first layout run.
    pub fn measured(&self) -> Option<MeasuredLayout<3>>;

    /// Returns the layout item that holds all children.
    pub fn layout_item(&self) -> LayoutItemRef;
}

impl<C: ControlBehavior<D>, D: ControlDomain> Control<C, D> {
    pub fn id(&self) -> ControlId;
}

/// The walks through this control and everything inside it.
impl<C: ControlBehavior<D>, D: ControlDomain> Control<C, D> {
    /// Finds the control with the id `control`: this one, a child, or one further inside.
    ///
    /// Returns `None` when it was dropped, is in another control tree, or is not reached through
    /// children.
    pub fn find_control(&self, control: ControlId) -> Option<&dyn AnyControl<D>>;

    /// Finds a control for changing it. See [`Self::find_control`].
    pub fn find_control_mut(&mut self, control: ControlId) -> Option<&mut dyn AnyControl<D>>;

    /// Returns the controls from this one to `control`.
    ///
    /// Returns `None` when [`Self::find_control`] does not find `control`.
    pub fn path_to(&self, control: ControlId) -> Option<ControlPath<'_, D>>;

    /// Offers a key to the controls from this one to the focused one, in the given order.
    ///
    /// Ends at the first control that does not pass it on.
    pub fn offer_key_input(
        &self,
        focused: ControlId,
        input: &KeyInput,
        order: KeyOrder,
        facts: &D::KeyFacts,
    ) -> KeyDelivery<D::Command>;

    /// Finds the control inside this one that the focus goes on to.
    ///
    /// Returns `None` when this control keeps the focus.
    pub fn find_control_to_focus(&self, reason: FocusReason) -> Option<ControlId>;

    /// Finds the control that an arrow key focuses, and the navigation column from then on.
    ///
    /// Returns `None` when there is nothing in that direction.
    pub fn find_focus_after_arrow(
        &self,
        focused: ControlId,
        direction: Direction,
        column: Option<NavigationColumn>,
    ) -> Option<(ControlId, Option<NavigationColumn>)>;

    /// Lets every control on the way to `focused` remember the child that leads there.
    ///
    /// Call it when the focus is about to leave `focused`. Changes nothing when `focused` is no
    /// longer inside this control.
    pub fn remember_focus(&mut self, focused: ControlId);

    /// Computes the camera for the focused control, or returns `None` when no control knows one.
    pub fn compute_camera_for(
        &self,
        focused: ControlId,
        context: &CameraContext<D>,
    ) -> Option<PixelCamera>;

    /// Finds what `ray` hits in this control, and where it hits it.
    ///
    /// Returns this control when the ray hits nothing inside, and `None` when it also misses the
    /// plane of this control. While a control has `captured` the pointer, only the plane of that
    /// control is tested.
    pub fn hit_test(
        &self,
        ray: &CameraRay,
        captured: Option<ControlId>,
    ) -> Option<(ControlId, Vector3)>;
}

/// The controls from the one where a walk starts to one inside it, from the outside in.
///
/// A key and a camera ask these controls one after the other.
pub struct ControlPath<'a, D: ControlDomain>(/* private: the controls */);

impl<'a, D: ControlDomain> ControlPath<'a, D> {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &'a dyn AnyControl<D>>;
}

/// Tells the event router which controls the pointer and the focus enter and leave.
impl<C: ControlBehavior<D>, D: ControlDomain> PathResolver<ControlId> for Control<C, D> {
    // …
}
```

A walk reads the owners of the layout item once, from the inside out, and then goes from child to
child from the outside in. Items between two controls, such as the arrangement of the children, are
skipped. Neither the owners nor a `ControlPath` allocate at the usual depth.

### The layout of a control (`massive-controls`)

```rust
/// Arranges the children of a control, and finds the neighbor of a child.
///
/// Both follow from the same positions, so one type answers both.
pub trait ChildLayouter: Any + Debug + Send {
    /// What it needs to know about the control, such as the number of columns.
    type ControlLayoutInput: Copy + Send + 'static;
    /// What it needs to know about each child, such as its slot position.
    type ChildLayoutInput: Copy + Send + 'static;

    /// Computes the size of all children together.
    fn measure(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3>;

    /// Places the children.
    fn place(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        children: ChildPlacement<'_, Transform, 3>,
        scratch: &mut LayoutScratch,
    );

    /// Finds the child that an arrow key in `direction` reaches from `child`.
    ///
    /// `column` is the navigation column, or `None` when it was not set among these children.
    /// Returns `None` when there is no child in that direction.
    fn neighbor(
        &self,
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex>;

    /// Returns the column of a child, or `None` when the children are not arranged in columns.
    fn column_of(
        &self,
        _inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        _child: ChildIndex,
    ) -> Option<u32> {
        None
    }
}

/// Everything that a child layouter needs to know besides the sizes of the children.
pub struct ControlLayoutInputs<I, C> {
    pub control: I,
    /// One for each child, in their order.
    pub children: Vec<C>,
}

/// How the parts and the children of a control are arranged.
///
/// It is stated apart from the parts, so the same parts can be arranged differently.
pub struct ControlLayout<C: ControlBehavior<D>, D: ControlDomain>(/* private */);

impl<C: ControlBehavior<D>, D: ControlDomain> ControlLayout<C, D> {
    /// Creates the layout of a control that consists of one member.
    ///
    /// The control still has an outermost layout item of its own.
    pub fn only(member: ControlLayoutMember<C, D>) -> Self;

    /// Creates a layout with the members above each other, from top to bottom.
    pub fn stacked(
        stack: VStack,
        members: impl IntoIterator<Item = ControlLayoutMember<C, D>>,
    ) -> Self;

    /// Creates a layout with the members arranged by `layouter`.
    ///
    /// Each member comes with what the layouter needs to know about it.
    pub fn arranged<L: ArrangementLayouter>(
        layouter: L,
        members: impl IntoIterator<Item = (ControlLayoutMember<C, D>, L::ChildInput)>,
    ) -> Self;

    /// Adds a part that is anchored and takes no space, such as a badge in a corner.
    ///
    /// The anchor is a coordinate space or the layout item of another part. The control becomes the
    /// owner of the part (ADR 0052).
    pub fn anchored(
        self,
        part: fn(&mut C) -> &mut dyn ControlPart,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
    ) -> Self;
}

/// One member of a control's layout: a part, or all children together.
pub struct ControlLayoutMember<C: ControlBehavior<D>, D: ControlDomain>(/* private */);

impl<C: ControlBehavior<D>, D: ControlDomain> ControlLayoutMember<C, D> {
    /// Creates a member from the part that `part` returns.
    pub fn part(part: fn(&mut C) -> &mut dyn ControlPart) -> Self;

    /// Creates the member that holds all children, arranged by `layouter`.
    pub fn children<L>(layouter: L) -> Self
    where
        L: ChildLayouter<
                ControlLayoutInput = ControlLayoutInput<C, D>,
                ChildLayoutInput = ChildLayoutInput<C, D>,
            >;
}

/// Creates a control from its parts.
///
/// `input` is what the child layouter needs to know about the control. Panics if `layout` names the
/// children more than once.
pub fn assemble_control<C: ControlBehavior<D>, D: ControlDomain>(
    content: C,
    input: ControlLayoutInput<C, D>,
    layout: ControlLayout<C, D>,
) -> Control<C, D>;
```

### The child layouters (`massive-controls`)

They are exported in the module `layouter`, because names such as `Matrix` and `SlotInput` do not
tell on their own what they belong to. The arrangement layouters, such as `VStack`, stay in
`massive-layout`.

```rust
/// Arranges no children, for a control that has none, such as a hosted view.
#[derive(Debug)]
pub struct NoChildren;

impl ChildLayouter for NoChildren {
    type ControlLayoutInput = ();
    /// No child can be inserted, because this type has no value.
    type ChildLayoutInput = Infallible;
    // …
}

/// Arranges the one child of a control that wraps another one, such as a desktop's root project.
#[derive(Debug)]
pub struct SingleChild;

impl ChildLayouter for SingleChild {
    type ControlLayoutInput = ();
    type ChildLayoutInput = ();
    // …
}

/// Arranges children in the columns and rows of a grid (ADR 0023).
#[derive(Debug)]
pub struct Matrix {
    pub style: MatrixStyle,
}

impl ChildLayouter for Matrix {
    type ControlLayoutInput = SlotsInput;
    type ChildLayoutInput = SlotInput;
    // …
}

impl Matrix {
    /// Computes the box that the columns and rows of `rect` cover, such as for a selection.
    ///
    /// Returns `None` before the first layout run, when `rect` reaches beyond the matrix, or when
    /// another child layouter arranges the children.
    pub fn area_box<C, D>(
        children: &ControlChildren<C, D>,
        rect: MatrixRect,
    ) -> Option<TransformedBox>
    where
        C: ControlBehavior<D, ChildLayouter = Matrix>,
        D: ControlDomain;
}

/// What the matrix needs to know about its control.
#[derive(Clone, Copy)]
pub struct SlotsInput {
    /// The number of columns to lay out, also those without a slot.
    pub column_count: NonZeroU32,
    /// The width of every slot, and the height of those whose content is not higher.
    pub slot_extent: SizePx,
}

/// What the matrix needs to know about each slot.
#[derive(Clone, Copy)]
pub struct SlotInput {
    pub position: SlotPosition,
    pub scale: SlotScale,
}

/// How large the content of a slot is shown.
#[derive(Clone, Copy)]
pub enum SlotScale {
    /// The content keeps its size, such as a launcher.
    Unscaled,
    /// The content shares one scale with all others of this kind, so that their sizes stay
    /// comparable, such as nested projects.
    Shared,
}

/// Arranges children on an arc that turns one of them to the front (ADR 0044).
///
/// `T` names a child, such as the id of an instance.
#[derive(Debug)]
pub struct Visor<T> {
    pub style: VisorStyle,
    // Private: a marker for `T`.
}
```

The visor's inputs are a `VisorInput<T>`, which holds the child at the center and whether the visor
is expanded, and the `T` of each child. The center must be one of the children, so whoever takes
that child also clears it. `SlotPosition` and `MatrixRect` move to `massive-controls` together with
the matrix.

### Camera framing (`massive-controls`)

```rust
/// The rectangle around one or more boxes that a camera shows together.
#[derive(Clone, Copy)]
pub struct OverviewBounds {
    /// Leaves out the depth of the boxes.
    rect: Rect,
}

impl OverviewBounds {
    /// Computes the bounds of `target`.
    pub fn of(target: &TransformedBox) -> Self;

    /// Joins two bounds, so that one camera shows both.
    pub fn joined(self, other: Self) -> Self;

    /// Computes the camera that fits the rectangle around all boxes into the window.
    ///
    /// Returns `None` when the rectangle is empty.
    pub fn camera(&self, window_size: SizePx) -> Option<PixelCamera>;
}

/// Computes the four corners of `target`, grown by `margin` on every side.
///
/// A camera that shows turned boxes has to fit their corners, because [`OverviewBounds`] leaves out
/// their depth. `margin` is in the coordinates of the box, so it scales with the box.
pub fn box_corners(target: &TransformedBox, margin: Size) -> [Vector3; 4];

/// Computes the camera that is turned by `yaw` and fits `corners`, those of all boxes it shows.
///
/// Returns `None` when there are no corners.
pub fn turned_camera(corners: &[Vector3], yaw: f64, window_size: SizePx) -> Option<PixelCamera>;

/// Computes the camera that shows what `transform` places pixel by pixel.
pub fn pixel_perfect_camera(transform: Transform) -> PixelCamera;
```

### Changes to the arrangement tree and the title bar (`massive-controls`)

```rust
/// A new size of a layout item, for its control to apply.
pub struct Resize {
    size: Size<3>,
    /// Whether the size shows at once, because the item was not placed before or is not visible.
    snaps: bool,
}

/// The layout items that a layout run resized.
pub struct Resizes {
    /// The resized items and all their owners. `None` when only an item it owns was resized, or
    /// when the control took the size already.
    entries: SecondaryMap<LayoutItemKey, Option<Resize>>,
    /// The keys of `entries`, because iterating over that would visit every item of the tree.
    keys: Vec<LayoutItemKey>,
}

impl LayoutItem {
    /// Lets the item come out of `origin` if the next layout run makes it appear.
    ///
    /// The item starts in the middle of `origin`, as large as fits into it. It appears in its place
    /// when no run has placed its parent yet, or when `origin` is in another coordinate space.
    pub fn enter_from(&mut self, origin: TargetBox);

    /// Makes a hit test pass through the item again.
    pub fn clear_hit_target(&mut self);

    /// Anchors an outpost and names its owner in one call (ADR 0052).
    pub fn anchor_outpost(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: LayoutItemRef,
    );
}

impl<L: ArrangementLayouter> Arrangement<L> {
    /// Calls `read` with the layouter, also before a layout run has measured the children.
    ///
    /// `read` must not touch any layout item, which panics.
    pub(crate) fn read_layouter<R>(&self, read: impl FnOnce(&L) -> R) -> R;
}

/// Finds the frontmost item under `ray` that is visible, has a hit target, and is `item` or inside
/// it. What an item owns counts as inside. The ray passes through the items that `is_hittable`
/// refuses.
///
/// Panics when the hit target is not a `T`.
pub fn hit_test_inside<T: Any + Clone>(
    ray: &CameraRay,
    item: LayoutItemRef,
    is_hittable: impl Fn(LayoutItemRef) -> bool,
) -> Option<Hit<T>>;

impl LayoutItemRef {
    /// Returns the item and its owners, from the inside out, up to but without `end`.
    ///
    /// Returns `None` when `end` is not among them, such as for an item that was dropped.
    pub(crate) fn owners_below(self, end: LayoutItemRef) -> Option<ItemChain>;

    /// Returns the scene location that the item is placed with.
    pub fn location(self) -> Id<Location>;

    /// Returns the size the item asks for, or `None` before the first run of an arrangement.
    pub fn measured(self) -> Option<MeasuredLayout<3>>;

    /// Returns the transform of the item relative to `other` once both have stopped animating, as
    /// of the last layout run.
    ///
    /// It also answers while something that contains both is taken out of the tree, such as a
    /// project whose header fades out on one of its slots.
    pub(crate) fn target_transform_relative_to(self, other: LayoutItemRef) -> Option<Transform>;
}

/// A layout item and its owners, from the inside out.
pub(crate) struct ItemChain(/* private: the items */);

impl TitleBar {
    /// Fades the bar out on `parent`, and drops it when it is gone.
    ///
    /// A bar covers those with a lower `nesting_depth` while they fade out, too.
    pub fn fade_out_on(self, parent: LayoutItemRef, nesting_depth: usize);
}
```

`TitleBar::fade_out_toward` and `TitleBar::style` go away with `take_over_header`. `NewSize` and
`ArrangementTree::placed_size` go away, because `Resizes` holds the sizes.

### Held keys (`massive-input`)

```rust
/// The keys that an application saw pressed and not released yet.
#[derive(Debug, Default)]
pub struct HeldKeys(HashMap<PhysicalKey, ViewEvent>);

impl HeldKeys {
    /// Hands `event` to `deliver` so that every release there matches a press.
    ///
    /// Drops the release of a key that is not held, and releases all held keys before the event
    /// that says that the focus is lost.
    pub fn match_releases(&mut self, event: ViewEvent, deliver: impl FnMut(ViewEvent));
}
```

### Hosted views (`massive-instances`)

```rust
/// Shows the view of an instance and sends the view's events to the instance.
///
/// It is itself the parts of a view's control, in any control domain.
#[derive(Debug)]
pub struct HostedView {
    // Private: the shown view, its background, its fade, and the held keys.
}

pub struct HostedViewStyle {
    pub background_color: Color,
}

impl HostedView {
    /// Creates the control of a hosted view.
    ///
    /// It shows nothing, keeps its space, and lets a ray pass through, until the first
    /// [`Self::show`].
    pub fn assemble<D: ControlDomain>(
        view_size: SizePx,
        root: InstanceRoot,
        style: HostedViewStyle,
    ) -> Control<Self, D>;

    /// Shows `view` and sends its events to `event_sender` from now on.
    ///
    /// Fails when a view is shown already.
    pub fn show(
        &mut self,
        view: &ViewCreationInfo,
        event_sender: UnboundedSender<InstanceMessage>,
    ) -> Result<()>;

    /// Shows nothing again, keeps the space, and lets a ray pass through.
    ///
    /// Fails when `view` is not the shown one.
    pub fn hide(&mut self, view: ViewId) -> Result<()>;

    /// Applies what the application changed about its view, such as its title.
    ///
    /// Fails when `view` is not the shown one.
    pub fn apply_change(&mut self, view: ViewId, change: ViewChange) -> Result<()>;

    /// Sends an event to the application, or drops it while no view is shown.
    pub fn send_event(&mut self, event: ViewEvent);

    /// Returns what the application asks of the window, or `None` while no view is shown.
    pub fn window_state(&self) -> Option<&ViewWindowState>;

    /// Returns the id of the shown view, or `None` while no view is shown.
    pub fn application_view_id(&self) -> Option<ViewId>;

    pub fn view_size(&self) -> SizePx;
    pub fn set_view_size(&mut self, view_size: SizePx);
}

impl<D: ControlDomain> ControlBehavior<D> for HostedView {
    type ChildLayouter = NoChildren;
    // Forwards every key to itself, sends every event to the application, and is `AllButItself`
    // hittable while no view is shown.
}
```

`InstanceManager`, `InstanceEnd`, `InstanceRoot`, and `ViewWindowState` move there as they are,
except that `InstanceManager` returns `anyhow::Result` instead of its alias in `massive-shell`.

An instance shows one view until [P1](../../ROADMAP.md#p1-an-instance-presents-many-views) is
solved. When an application asks for another one, or names one that is not shown, the desktop stops
that instance and logs why. The other instances keep running. An event from the desktop for a view
that is no longer shown is only late, and is dropped. So is a view that an application creates after
its instance was stopped.

The hosted view is the only place that knows which view is shown, and the visor's layout input the
only one that knows the center instance. `InstanceState::view` and the center instance of the
instance store go away, the former in step 6. `control_of` finds a view by its name only while the
hosted view shows that view.

### The desktop's controls (`massive-desktop`)

```rust
/// The types that the desktop's controls share.
#[derive(Debug)]
pub struct DesktopDomain;

impl ControlDomain for DesktopDomain {
    type Command = DesktopCommand;
    type KeyFacts = DesktopKeyFacts;
    type ZoomLevel = ZoomLevel;
}

/// What the desktop's controls have to know for a key.
pub struct DesktopKeyFacts {
    /// `None` when the key is no shortcut of the desktop.
    pub shortcut: Option<Shortcut>,
    /// Whether the camera shows the focused control itself. Cmd+Enter acts only then.
    pub fully_zoomed_in: bool,
    pub selection_is_extended: bool,
}

/// Where a new instance takes its launcher and its parameters from.
pub enum InstanceOrigin {
    Launcher(LaunchProfileId),
    /// The new instance starts with the parameters that this one was started with.
    Instance(InstanceId),
}

/// The payload of `DesktopCommand::StartInstance`.
pub struct StartInstance {
    pub origin: InstanceOrigin,
    // The instance, its root, its kind, and whether it takes the focus, as today.
}

/// What a project shows besides its slots.
#[derive(Debug)]
pub struct ProjectParts {
    id: ProjectId,
    header: TitleBar,
}

impl ProjectParts {
    /// Returns the header for the layout to place.
    fn header(&mut self) -> &mut dyn ControlPart {
        &mut self.header
    }
}

impl ControlBehavior<DesktopDomain> for ProjectParts {
    type ChildLayouter = Matrix;
    // Enter, Cmd+A, removing its slot, the cameras, and the children that take the focus.
}

pub type ProjectControl = Control<ProjectParts, DesktopDomain>;
```

`DesktopSystem` translates between names and controls:

```rust
impl DesktopSystem {
    /// Finds the control of `target`, or returns `None` when it has none.
    fn control_of(&self, target: DesktopTarget) -> Option<ControlId>;

    /// Returns the name of a control in the desktop's control tree.
    fn target_of(&self, control: ControlId) -> DesktopTarget;

    /// Returns the name of the control that has the keyboard focus.
    fn focused_target(&self) -> Option<DesktopTarget>;
}
```

`DesktopParts`, `LauncherParts`, and `InstanceParts` follow the same pattern as `ProjectParts`.
Functions that need the children, such as inserting an instance, belong to a trait of their own, such
as `LauncherOperations` or `ProjectOperations`, because only `massive-controls` can add methods to
`Control`. `ProjectOperations` finds a slot with a search for its content. A function that visits
every slot or instance walks the controls instead, because a search for each would be quadratic.
`DesktopParts` has a `Viewport`, a part as large as the window, to which the badge is anchored.

A project is assembled like this:

```rust
impl ProjectParts {
    pub fn assemble(
        id: ProjectId,
        header_text: &str,
        mcp_activation: McpActivation,
        slots: SlotsInput,
    ) -> ProjectControl {
        let style = /* the header's colors and measures */;
        let parts = Self { id, header: TitleBar::new(style, header_text) };
        let padding = [project::PADDING, project::PADDING, 0];
        let layout = ControlLayout::stacked(
            VStack::new(project::HEADER_SPACING, (padding, padding)),
            [
                ControlLayoutMember::part(Self::header),
                ControlLayoutMember::children(Matrix::new(/* the spacing of the slots */)),
            ],
        );
        assemble_control(parts, slots, layout)
    }
}
```

Two rules of the desktop policy (`policy/when.rs`, ADR 0029) decide about keys:

```rust
pub enum PressingEscape {
    /// An extended selection collapses before anything is escaped (ADR 0030).
    CollapseSelection,
    Escape,
}

/// Decides what Esc and Cmd+Esc do once the desktop is asked for them.
#[must_use]
pub fn pressing_escape(selection_is_extended: bool) -> PressingEscape;

/// Decides who is asked for a key first. `shortcut` is `None` for a key that is no shortcut.
#[must_use]
pub fn offering_key(shortcut: Option<Shortcut>) -> KeyOrder;
```

### What moves where

| Today | Then |
| --- | --- |
| `key_delivery.rs`: `KeyHandler`, `KeyLevel`, `KeyContext`, `KeyFocus` | `ControlBehavior`, `Control::offer_key_input`, `DesktopKeyFacts` |
| `matrix_navigation.rs`, `NavigationState` | `Control::find_focus_after_arrow`, `ChildLayouter::neighbor`, `NavigationColumn`, `ControlChildren::last_focused` |
| `focus_targets.rs` | `find_child_to_focus` |
| `zoom_geometry.rs` | `camera`, `OverviewBounds`, and `desired_camera.rs` for selections |
| `hit_tester.rs` | `Control::hit_test`, and an adapter that calculates the ray |
| `Matrix`, `Visor` as arrangement layouters | child layouters in `massive-controls` |
| `instance_manager.rs`, `hosted_view.rs`, `view_state.rs` | `massive-instances`, with `HeldKeys` in `massive-input` |
| `LauncherControl::entry_from`, `InstanceControl::size` | `LayoutItem::enter_from` |
| The enum `SlotControl` | `AnyControl` |
| The finders of `DesktopControl` | `control_of`, `Control::find_control` |
| `DesktopTopology` as `PathResolver` | the outermost `Control` as `PathResolver` |

`DesktopSystem` keeps the keyboard focus, the zoom level, the navigation column, the selection, the
animated camera, and planning and applying commands. It also keeps `sync_layout_focus`, which
expands the visor with the focused instance. The functions that go through all projects,
`refresh_mcp_indicators`, `set_slot_extent`, and `set_view_sizes`, are operations of the project.

These dependencies are new. An application that builds massive's crates in a workspace of its own
adds the new entries of `[workspace.dependencies]` there, too.

- `massive-controls` uses `rustc-hash` for the map of the children, because the default hasher takes
  four times as long, `smallvec` for the paths, and `euclid` for `MatrixRect`.
- `massive-input` uses `serde`, because `Direction` moves there from `massive-applications`, on
  which `massive-controls` must not depend, and configuration requests carry a direction.
- `massive-shell` uses `massive-input` for `HeldKeys`.

## Performance

The benchmark [`control_tree`](../../controls/benches/control_tree.rs) measures the walks on the real
types (2026-12-29, Apple M4, release build). Its root project holds 200 launchers with one instance
and one view each, and one launcher inside five nested projects. The second figure is the one for
the nested view. All 609 controls are hittable.

| Operation | Time |
| --- | --- |
| Finding the control of a view | 34 / 130 ns |
| A key to a view | 39 / 141 ns |
| A hit test | 57.8 / 57.7 µs |
| A hit test while a view has captured the pointer | 178 / 401 ns |

A prototype compared control ids with targets that each control stores (2026-12-28, same machine).
With stored targets, a walk to a view took 7 to 108 % longer, and a key 79 to 174 %, while the hit
test took the same time. Finding a launcher by its name took 136 ns with control ids and 22 ns with
stored targets, and finding the name of a view's control 133 ns. The benchmark does not measure
names, because only the desktop has them.

- **No walk or translation is a hot path.** The walks run once for each key or event. The window's
  title and IME area need the name of the focused control in every frame, which is 0.003 % of the
  8.3 ms of a frame at 120 Hz. `focused_target` is therefore called once per frame, and not for each
  use.
- **The hit test is the expensive one.** It runs on every pointer move and takes the same time
  either way. The [performance
  plan](../controls-performance-plan.md#2-remember-target-boxes-until-the-tree-changes) makes it
  faster.
- Asking the controls that a ray meets whether they are hittable costs about 50 ns for each. That is
  less than the noise of the benchmark when a ray meets a few controls, and 30 µs when it meets all
  609.
- Finding all launchers one by one by their names would take 28.5 µs, and a walk through the tree
  takes 1.6 µs (prototype, 2026-12-28).
- Offering a key allocates nothing for up to eight controls on the path. A control takes 104 bytes
  besides its parts.

The next table compares the same controls with ones that are written by hand as today's desktop
controls are, on the arrangement tree before the first step (2026-12-29, same conditions). In both,
the parts are plain boxes that draw nothing. The view of an instance is a part today, and a control
of its own in this design.

| Operation | Today | This design |
| --- | --- | --- |
| New sizes for all 600 controls, size walk only | 3.4 µs | 4.5 µs |
| New sizes for all 600 controls, with the layout run | 77 µs | 80 µs |
| A new size for one view, size walk only | 175 ns | 46 ns |
| A new size for one view, with the layout run | 0.42 µs | 0.40 µs |
| Creating an instance | 5 allocations | 20 allocations, two more layout items |

- An event or a key costs one step for each layout item around the control, and one lookup in each
  control on its path. It does not depend on the rest of the tree.
- New sizes for all controls take about as long as before, although each instance has two more
  layout items. They cost 33 µs, and the layout run saves that elsewhere (2026-12-29). It keeps the
  items to measure and to place in one list for each link count instead of in a heap, which saves 30
  µs. An item hands on to those below it whether it is visible, instead of each looking at
  everything above it, which saves 10 µs. A layout run that only moves items still does not walk the
  controls (ADR 0052). Each child is visited once, also when all views are resized.
- A new size for one view passes only the controls around it. Today, the size walk visits every slot
  of the project.
- The outline of an extended selection reads the input and the size of each slot with a lookup of
  its own, where today one lookup reads all. A lookup takes about 1 ns, so 200 slots take about
  0.4 µs (estimated). It runs only while a selection is extended.
- Storing the whole `Resize` changes the time of run and size walk together by less than 1 %
  (prototype, 2026-12-28).
- A new slot extent or MCP activation is a walk of the desktop. It took 0.13 µs in a throwaway model
  of today's controls with 200 launchers (2026-12-28). It is estimated to take about the same, and
  no benchmark measures it yet.
- Cameras and view sizes walk the controls from step 5 on. With 200 instances on one launcher, the
  camera on the project takes 19 µs instead of 45 µs, and new view sizes 6.6 µs instead of 28 µs.
  Grouping 200 slots takes about 160 µs instead of 140 µs, because it searches each of them
  (2026-12-30, Apple M4, release build).
- Each migration step runs the benchmark again.

## Implementation plan

Each step is one commit that keeps the desktop working. Until the desktop itself is migrated, the
controls that are not migrated yet hold the migrated ones as fields.

Four commits come first, because they do not need the assembler:

- **The moving header.** On ungrouping, a parent that holds nothing else calls `move_header_on` with
  the first moved slot, and so do the projects around it, as far out as each holds nothing else.
  `ProjectControl::take_over_header`, `TitleBar::fade_out_toward`, and `TitleBar::style` are
  deleted.
- **`HeldKeys`** moves to `massive-input`, and the shell uses it for an instance that draws a view.
- **`massive-instances`** takes the instance manager and the hosted view out of the desktop. The
  instance control sets the hit target of its view until step 6.
- **Titles are measured once.** A title bar keeps its shaped text and, once that did not fit, the
  width of each end of the text. Today, it shapes the text again for every new width, and once more
  for every character it cuts. Resizing 200 panels with titles of 169 characters takes 166 ms today
  and 0.2 ms then (measured with a prototype). The first resize that cuts these titles also measures
  their ends, which takes at most 7 ms (estimated). The text is an `ElidedText` in a
  module of its own, so that other controls can use it, and no later step touches that code. The
  design, the measurements, and the bound to meet are change 1 of the
  [performance plan](../controls-performance-plan.md#1-measure-a-title-once).

Then:

1. **`massive-controls`.** Rename `Control` to `ControlPart`. Replace `Entry` with
   `LayoutItem::enter_from`, and make the other changes to the arrangement tree. Add the control
   assembler, the walks, the child layouters, camera framing, and the benchmark, with test controls
   that are not the desktop's.
2. **View**, 3. **instance**, 4. **launcher**, 5. **project**, each from the inside out.
   `DesktopDomain` comes with the view, whose control needs a domain, and has no key facts yet.
   `DesktopKeyFacts` and `InstanceOrigin` come with the instance. The key order and
   `selection_is_extended` come with the project, because only the key order lets the innermost
   project take Cmd+A, and the desktop then no longer has to be told who has the focus. Until step
   6, one `KeyHandler` serves all assembled controls. It only asks the behavior, so that the key
   rules exist once, and key delivery drops a key that an instance forwards to itself.
   `FocusTargets` asks the behavior of the launcher and `ZoomGeometry` those of the project, the
   launcher, and the instance, so the center instance leaves the instance store in step 4. A project
   names its child to focus from step 6 on, because `NavigationState` remembers slots until then.
   Until step 6, `InstanceState::view` stays as the bare id of the shown view, because
   `DesktopTopology` needs it for the focus path and does not see the controls. A check in tests and
   debug builds compares it with the hosted view. The desktop also keeps setting a `DesktopTarget`
   as the hit target of each migrated control's layout item until then. `assemble_control` sets the
   control's id there, and the old hit test panics when it reads anything but a `DesktopTarget`. The
   hit target of a view is cleared while it shows nothing, so that a ray passes through it to the
   instance. A slot that moves within its project gets another layout input with `set_input`,
   because `take` forgets that the child had the focus.
6. **Desktop.** `DesktopSystem` holds the assembled `DesktopControl`. Keys, focus, arrow keys, hits,
   and cameras switch to it and to control ids. `control_of`, `target_of`, and `focused_target` are
   added, and the modules under "What moves where" are deleted. `ControlPart::layout_item` is
   removed, because `layout_item_mut` and `ControlId` serve every caller then. `InstanceState::view`
   goes away with its last readers, `DesktopTopology` and `forward_view_event`.

### Tests

In `massive-controls`, with test controls:

- A key is offered in both key orders, and ends at the first control that does not pass it on.
- A control that was dropped is not found, also not as the one that captured the pointer. One that
  was taken out is not found from the outermost control, but still finds what is inside it.
- A control that moved to another parent is found there before the next layout run.
- For each `Hittability`, a ray hits exactly the controls that it names, and otherwise
  the one behind.
- Zoom In goes one step only, also when the control it arrives at would follow it further.
- A control whose only member is another control has an id of its own.
- A walk that starts at an inner control finds what is inside it and nothing else. A hit test does
  so, too, when an item outside covers the one inside.
- A ray that hits nothing inside a control hits the control itself.
- A child inserted between two others is placed between them, and all three are still found by their
  ids.
- A child whose index changed is still the remembered one, and a removed child is not.
- A child inserted, taken, and inserted again keeps its layout input in step with the child list.
- An item that got a box with `enter_from` starts inside the box, whether it is larger or smaller.
- An item that moves to another parent after `enter_from` still starts at the box.
- An item that is placed invisibly and then turns visible has no entrance again and gets no
  size again.
- A title bar in a collapsed visor gets a new width and turns visible before an animation of that
  width would have ended. It is drawn at the new width at once, and its instance still fans out from
  the front. This test fails today.
- A resize that shows the same part of a title shapes nothing, and the cost of a resize does not
  grow with the hidden part of the title. Both tests count allocations, and both fail today.
- `Matrix::neighbor` takes over the six unit tests of `matrix_navigation.rs` that stay in one
  matrix. The four that cover several matrices become tests of `find_focus_after_arrow`.

In `massive-input`:

- The two tests of `view_state.rs` move along with `HeldKeys`.

In `massive-desktop`:

- The existing system tests of keys, focus, navigation, and zoom keep what they expect, except for
  the changed behaviors under Consequences. Those that build a `KeyContext`, such as in `focus.rs`,
  build `DesktopKeyFacts` instead. The 7 unit tests of `navigation.rs` and `zoom_geometry.rs` become
  system tests or tests of the control that answers now. Those that build a `StartInstance` name an
  `InstanceOrigin` instead of parameters. Those that read the focused target from the keyboard focus
  call `focused_target`. Any other test that has to change shows a gap in this ADR.
- `the_header_of_the_outer_project_takes_the_place_of_the_ungrouped_one` describes a header that
  moves and starts enlarged, and checks what is drawn.
- The camera on a project moves back for the instances of an expanded visor that reach beyond it.
- The pointer over empty space hits the desktop, also while a button that was pressed there is held.
- After two slots were swapped, Zoom In on a project without a remembered child goes to the one that
  is first now.
- Hiding a focused view moves the focus to its instance.
- A second view stops only the instance that asked for it, and a view that is created after its
  instance was stopped is ignored.
- The pointer over the place of a view hits the instance, before the view is created and after it is
  destroyed.
- An instance started from another one gets the parameters of that one, and an assistant gets none.
- An instance that is started takes the focus, although the change of the focus was planned before
  the instance had a control.
- After a click on an instance's title bar, plain Esc and Cmd+A do nothing.
- A slot that is grouped while it has the focus is the remembered child of its new project.
- An instance started from another one comes out of the place where that one was before the layout
  run.
- Zoom In goes from the desktop to a slot of the root project.
- When the last instance of a launcher stops, the launcher takes the focus.
- Enabling MCP on a project changes the colors of everything that is already inside it, and an
  instance started later has them from its first frame on.
- The navigation column of a matrix is not used in a nested one, and still counts when the focus
  leaves the nested one without a step inside it.

## Consequences

- Another application can use the assembler, the walks, the matrix, the visor, hosted views, and
  controls such as `TitleBar` for its own desktop. It brings its domain, its controls, and its
  commands. It needs no type that names its controls. It also has to check what its instances ask
  for, because those checks stay in `massive-desktop` ([security](../security.md)).
- `massive-desktop` has names and control ids, and translates between them at 12 to 15 places
  (estimated). This does not make the code smaller. It makes the walks independent of the
  configuration, and `massive-controls` independent of the application's names.
- The keyboard focus, the focus events and their order, the animated camera, and what the window
  shows of the focused view stay in `massive-desktop` and work as before. Another desktop cannot
  reuse them yet (see Follow-ups).
- A new kind of control is added in one place. The desktop system changes for new commands, and for
  a control that shows the MCP activation or depends on the slot extent.
- What a control does is found in one file, next to what it shows.
- A control inside a box is no longer checked at compile time. A kind of slot that `known_slot` does
  not know is found only when the desktop runs.
- Each control with operations that need more than its parts has a trait for them, which every
  caller has to import.
- An index of a child must not be kept, because the next insert or take can make it name another
  child.
- Eight behaviors change:
  - The remembered child follows a slot that moves. Today, the focus returns to whatever is at the
    old position.
  - When the remembered child is removed, Zoom In goes to the first child. Today, it goes to
    whatever took the old position.
  - The navigation column counts only in the matrix it was set in. Today, a nested matrix uses the
    column of the one around it, and leaving the nested one sets the column anew.
  - On ungrouping, the parent's header moves to its new place. Today, it fades out on the way there
    while another one appears. After several ungroupings in quick succession, the moving header
    starts at about twice its size (measured 2026-12-28), and it stays opaque. The project owner
    tried it and accepted it.
  - Enter follows the remembered child of a nested project also when the project around it remembers
    none. Today, it goes to the first launcher of the nested project then.
  - An invisible item takes a new size at once. Today, it animates the size.
  - A title that is cut never starts inside an emoji, a combined character, or a ligature. It can
    show up to two characters less than today.
  - When an application replaces its focused view, the hover outline stays hidden until the next
    key, because the control of the view stays the same. Today, it shows again.

## Considered options

- **A specification with function pointers instead of a trait.** Everything a control does would be
  listed when it is assembled. Rejected, because each function would have to be named twice, and
  nothing would say which functions belong together.
- **Macros that generate the forwarding.** Rejected, because the generic `Control` does it without
  them, and generated code cannot be read or stepped through.
- **Operations as functions on the parts struct that take the control.** A call such as
  `InstanceParts::view(instance).layout_item()` needs no trait, but it reads from the inside out.
  Rejected.
- **The parts own the children.** Every operation would be a plain method of the parts. Rejected,
  because one that also needs the control's own layout item, such as moving a header, would have to
  be split in two. A prototype of the instance also needed `.content` twice to send its view an
  event.
- **`Deref` from a control to its parts.** Rejected, because it only saves `.content`, and
  `Control::id` would hide a function of the same name on the parts.
- **An enum of all child controls instead of boxes.** It keeps static dispatch as in ADR 0052, but
  the enum has to name every kind of control, so a control from a library could not be a child.
  Rejected.
- **Finding a child by a search.** It is faster for up to ten children and needs no map to keep in
  step. Rejected, because a key to a view would get slower with every slot of a project.
- **Finding a child by its id only.** No index could go stale, but a new instance could not be
  inserted between two others. Rejected.
- **Identifying a control by a target that the application defines.** The desktop would use one
  vocabulary, and finding a launcher by its name would take 22 ns instead of 136 ns. Rejected,
  because every application would have to define such a type and tell the walks which target holds
  another one. A walk would then give a wrong answer while the configuration and the controls
  differ, such as during a removal. It would not matter whether a control stores its own target or
  only its parent knows it.
- **A map from names to control ids in the desktop.** It would save about 90 ns for each name.
  Rejected, because it has to be kept in step with every control that is created or dropped.
- **Showing the hover outline again when a view is replaced.** Hiding a view would have to reset the
  input focus. Rejected, because the user still works in the same instance.
- **Keeping a path: the last one in the system, or one in each control.** Rejected, because the last
  path has to be invalidated, and a path in each control has to be rewritten whenever a control
  moves. Stored paths can still be added later without changing a control.
- **A type of its own for the control tree, which holds the outermost control and the walks.**
  Rejected, because the outermost control would be the only one that has to be wrapped, and a walk
  could not start at any other.
- **A separate tree for navigation, or a `TargetControl`.** Rejected, because it would be a second
  copy of the control tree that has to be kept in step (P3).
- **A dense arena of controls.** Rejected again, as in ADR 0052, because the owned tree drops a
  control together with everything inside it.
- **The layout as a type parameter of the control.** It saves one dynamic call per arrangement in a
  layout run, but the type of a control would then name its layout, and every function that takes a
  control would have to repeat it. Rejected.
- **The layout as part of the parts, or as a function of the behavior that returns it.** Layout runs
  would still not call controls, and everything about a control would be in one place. Rejected,
  because a control could then not be reused with another arrangement.
- **A stateful child layouter that keeps its inputs, as `Matrix` does today.** Rejected, because
  every layouter would repeat how inputs are inserted and removed, and exchanging a layouter would
  lose them.
- **Separate concepts for parts and controls, with a wrapper to place a control.** Rejected, because
  a title bar that starts to react would then have to change every layout it is in.
- **An adapter that translates the commands of a library control.** Rejected in favor of the domain
  as a parameter of the trait, because the adapter would have to forward every function.
- **Remembering the slot position, as today.** Rejected, because a position names another child
  after slots were inserted or moved.
- **Offering every key twice, on the way in and on the way out.** Each control would have two key
  functions, and its author would have to know in which of them a shortcut belongs. Rejected,
  because the key order of all shortcuts is easier to see in one place.
- **Always asking the focused control first.** Rejected, because the desktop's shortcuts have to win
  over the application (ADR 0020).
- **Values that every control hands on to the controls inside it.** The slot extent and the MCP
  activation would reach a new kind of control without a change to the desktop. Rejected, because
  every control would store and pass on values that the desktop knows, and a change would take 2.1
  to 2.3 µs instead of 0.13 µs.
- **A question of its own for Zoom In and Enter.** Rejected, because it names the same children as
  `find_child_to_focus`, and a focus reason tells the two apart.
- **Reading layout inputs and sizes through a closure.** It borrows them all at once from the
  arrangement tree. Rejected, because the inputs are small enough to copy, and a closure is harder
  to use and must not touch any layout item.
- **An entrance that names the other layout item.** Rejected, because the run would read
  where that item goes instead of where it is.
- **Replacing a part inside a living control.** It would let the outer project take over a header on
  ungrouping. Rejected, because the layout would need a way to exchange a part for this case alone,
  while a header that moves needs none.
- **An ADR for each of building, keys, focus, and cameras.** Rejected, because all of them follow
  from the same decision that a control answers for itself, and none can be implemented without the
  others' types.

## Follow-ups

- Operations as methods of the parts struct with `self: &mut Control<Self, D>`, instead of a trait
  for each control. Stable Rust does not allow it, because a control does not dereference to its
  parts (E0307, Rust 1.101.0, 2026-12-30). It needs the unstable feature `arbitrary_self_types`,
  with which `Control` can implement `Receiver` instead of `Deref`. The calls would stay the same.
- Walks that find a control that is held in a field, with the first title bar that reacts.
- Hit targets without a value, because after step 6 no control uses the value any more.
- The rest of what every desktop needs, in [ADR 0056](0056-what-every-desktop-needs-is-reusable.md).
- Text input and the IME for controls
  ([P14](../../ROADMAP.md#p14-controls-take-text-input-keys-and-the-ime)).
- Sizes that depend on the available width (ADR 0052).
- Fading out children that were removed.
- Pacing the frames of instances, and the order of their last outputs.
