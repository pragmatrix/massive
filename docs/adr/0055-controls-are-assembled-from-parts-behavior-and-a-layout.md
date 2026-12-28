# Controls are assembled from parts, a behavior, and a layout

**Solves:** The desktop is built from controls that know nothing about each other, so another
application can build a desktop of its own from the same controls, where one system today has to
know every kind of target to deliver a key, move the focus, or point the camera.

## Status: proposed

Builds on [ADR 0052](archive/0052-controls.md). Its arrangement tree, layout run, owners, and hit
testing stay as they are.

Amends:

- [ADR 0052](archive/0052-controls.md): a control is a struct with its parts, wrapped by one generic
  `Control` that holds its child controls, where ADR 0052 has one plain struct per control. Child
  controls are boxed and found by their target. The control assembler creates the arrangements. The
  trait `Control` becomes `ControlPart`, and `Entry` becomes `EntryAnimation`.
- [ADR 0018](archive/0018-zoom-is-a-level-relative-to-the-focused-target.md): each control answers
  what the camera frames and which child takes the focus. A project remembers the child that last
  had the focus, where ADR 0018 has it remember a slot.
- [ADR 0020](archive/0020-keys-are-delivered-top-down-and-the-consumer-is-the-input-focus.md): a key
  that nobody took on the way in is offered again on the way out, where ADR 0020 has no bubbling.
- [ADR 0036](archive/0036-an-mcp-root-exposes-a-project-subtree-to-agents.md): the MCP activation
  indicator reaches the controls as an inherited value.
- [ADR 0046](0046-projects-and-launchers-are-layout-stages.md): the matrix and the visor become
  child layouters, which also decide where an arrow key goes.

## Problems this ADR should solve

- [P13](../../ROADMAP.md#p13-the-desktop-is-a-control): mostly. The desktop becomes a control like
  the projects it holds, and focus, arrow keys, and cameras are answered by controls. Planning and
  applying commands stays in `DesktopSystem`.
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
  configuration, while the `Matrix` rule places the same slots by the same positions.

Controls also repeat themselves. `ProjectControl`, `LauncherControl`, and `InstanceControl` each
create an outer arrangement and an inner one, keep both in step with their list of children, and
forward `apply_layout`.

## Decision

A control is put together from three things: its **parts**, its **behavior**, and its **layout**.
`assemble_control` combines them. The result owns the child controls and does everything that is the
same for all controls.

- `massive-controls` holds the assembler, the walks through the control tree, and the inheriting of
  values. It names no project, launcher, instance, or desktop command.
- `massive-desktop` holds the parts and behaviors of its five kinds of controls (desktop, project,
  launcher, instance, view), its child layouters, and its commands.

### Behavior is how a control reacts, layout is where its contents go

Where a control puts its contents could be called behavior, too. Here, **behavior** only means how a
control reacts. The **layout** is kept apart from it, because the two are used at different times
and see different things:

| | Behavior | Layout |
| --- | --- | --- |
| What it is | functions of the control (`ControlBehavior`) | a description that is handed over once, when the control is assembled (`ControlLayout`) |
| Used when | a key, an event, the focus, or an inherited value arrives, or the camera asks what to show | a layout run places what changed |
| Sees | the whole control, with its parts and children | sizes and layout inputs, never the control |
| Lives in | the control | the arrangement tree |

- A layout run never calls a control (ADR 0052). If a behavior placed the children, every run would
  have to go through the controls.
- The same parts and the same behavior can be assembled with another layout, so another application
  can arrange a control differently.
- They meet in two places. The behavior names the types of the layout inputs, because it changes
  these inputs, such as the position of a slot. The child layouter answers which neighbor an arrow
  key reaches, because only it knows where the children are.

### A control is a part, too

- **Control part**: anything a layout can place. It has one outermost layout item and takes its new
  size after a layout run. A title bar, a launcher's face, and a badge are control parts, and so is
  every control.
- A part that only shows something stays a plain part, held in a field of its control. A part that
  has to react to events or keys becomes a control. Its struct stays the same and gains a
  `ControlBehavior`, and the field that holds it becomes a `Control<TitleBar, _>`. The layout of the
  control around it does not change, because both are parts.
- Such a control in a field can be reached by events, keys, and the focus after the layout names its
  target: `ControlLayoutPiece::part(…).reachable_as(…)`. It is built together with the first title
  bar that needs it, not before.
- The operations of a control are functions on its parts struct that take the control, such as
  `ProjectParts::move_header_on(project, slot)`. Rust does not allow `massive-desktop` to add
  methods to `Control`, because `massive-controls` defines that type (error E0116).

### A control tree has one control domain

The **control domain** names the types that all controls of one tree share: target, command,
inherited values, key facts, and zoom level. The application defines them.

- A behavior is implemented for a domain. A desktop control implements it for `DesktopDomain`. A
  reusable control implements it for every domain that understands its commands, such as
  `impl<D: ControlDomain> ControlBehavior<D> for TabStrip where D::Command: From<TabCommand>`, and
  then fits into any tree without an adapter.
- `TargetControl` or any other second hierarchy does not exist. The target only names a control.

### The layout is attached when the control is assembled

- A `ControlLayout` says how the parts and the children are arranged: `only` one piece, `stacked`
  pieces, pieces `arranged` by any arrangement rule, and parts `anchored` to the control. A
  control's parts do not know how they are arranged, and `Badge` no longer anchors itself. A layout
  reads a part through a function on the parts struct, such as `ProjectParts::header`.
- The children are arranged by a **child layouter**, such as `Matrix` or `Visor`. It is a pure
  computation without state. What it needs to know is the **layout input** of the control, such as
  the column count, and of each child, such as a slot position. Whoever assembles the control
  chooses the child layouter, and any with the same inputs fits.
- One arrangement rule, the same for all controls and private to `massive-controls`, keeps the
  layout inputs in the arrangement tree and calls the child layouter. The inputs exist only there.
  The control changes them through its `children`, so the child list and the inputs cannot diverge.
- The arrangement tree does not know controls, and a layout run does not call them (ADR 0052).
- A part that the layout does not name stays detached and is therefore not shown. No message reports
  it.
- The layout of a living control cannot be exchanged. Nothing needs it yet.

### Children are boxed and found by their target

- A control keeps its children as `AnyControl` in one list. A control can therefore hold children of
  any kind, and `SlotControl`, which only tells a nested project from a launcher, goes away.
- A child is found by searching the list for its target. In the models, a key to a view took 44 ns
  with a search and 113 ns with a map, with 200 launchers and 40 slots in each project.
- A caller that needs the concrete control asks for it by the type of its parts, such as
  `child.get_mut::<LauncherParts>()`.
- A child without a target is not reached by events, keys, or the focus. A view is such a child
  until its application shows it.
- The hit target of a control sits on its outermost layout item. `insert` and `set_target` set it. A
  click on a title bar or a header still selects the instance or the project, because the ray meets
  the control's item there.

### Every control can walk what is inside it

The walks through the control tree are methods of `Control`, and they start at any control. The
desktop control is therefore a control like any other, a project's keys can be tested without a
desktop, and a whole desktop could be put inside another control. A behavior sees its own control
and never a path.

- `control_inside_mut` returns the control of a target for changing it. Events, commands, and
  changes use it.
- `offer_key`, `focus_after_arrow`, and `camera_for` ask the controls on the way to the
  keyboard-focused target. They share one private function that finds the way.
- The application says which target holds another one, which the desktop derives from its
  configuration and instances (`DesktopTopology`). The controls store no parent links.
- A target that no longer exists has no control, so an event for it is dropped.
- A control does not know its own target, so it does not find itself. The application sends an event
  for its outermost control directly to it. Where a walk takes the focused target, `None` stands for
  the control the walk starts at.

### Keys are offered on the way in and on the way out

A key passes the controls on the path to the keyboard-focused target twice:

1. From the outermost control inwards, `handle_key_before_child`. Shortcuts that must win over what
   is inside belong here.
2. From the focused control outwards, `handle_key`. Everything else belongs here.

The first control that does not answer `Pass` ends the walk. It is the consumer, which decides the
input focus as in ADR 0020.

| Control | On the way in | On the way out |
| --- | --- | --- |
| Desktop | all its shortcuts except plain Esc | plain Esc |
| Project | | Enter and removing its slot while focused, Cmd+A while something in its matrix is focused |
| Launcher | | Enter, starting an instance, and removing its slot while focused |
| Instance | Cmd+Enter until it is fully zoomed in, starting and closing an instance | |
| View | | forwards every key to its application |

- A view takes every key first on the way out, so an application keeps plain Esc and Cmd+A while its
  instance has the focus. The rules in `policy/when.rs` that say so stay, and the controls that call
  them no longer have to be told that an instance has the focus.
- An instance whose view is not shown yet forwards the key to itself, where it is dropped. Otherwise
  a key typed too early would reach the project, such as Cmd+A.
- `ControlKeyEvent` carries **key facts**, which are what a control cannot see from its place:
  whether the focused target is fully zoomed in, and whether the selection is extended.
- A key handler does not look up parameters. `StartInstance` names an `InstanceOrigin`, the launcher
  or the instance to start from, and the desktop system reads the parameters when it plans the
  command.

### Events go to their target

`EventRouter` stays as it is and decides the target. `Control::control_inside_mut` finds the
control, and `handle_event` may change it and return a command, which is planned like a command from
a key. There is no bubbling of events. Nothing needs it, and the target of a hit is already the
control that should answer.

### Controls answer where the focus goes

Two questions decide the focus, and they are asked with a **focus reason**:

- `child_taking_focus`: the focus arrives at this control from outside. Which child takes it?
- `child_to_open`: this control has the focus, and the user presses Zoom In or Enter. Which child is
  opened?

A control that answers `None` keeps the focus, or is not opened. Otherwise the child that was named
is asked `child_taking_focus`, until a control answers `None`. The child of `ZoomingIn` is asked
with `Replacing`, because Zoom In goes one step only. Every other reason stays the same on the way
down.

| Control | Question | `Moving` | `ZoomingIn` | `Entering` | `Replacing` |
| --- | --- | --- | --- | --- | --- |
| Project | takes focus | its remembered child, else none | | its remembered child, else its first launcher | none |
| Project | is opened | | its remembered child, else its first child | like taking focus | |
| Launcher | takes focus | its center instance, else the one at the edge the focus comes from | | its center instance, else its first | like `Entering` |
| Launcher | is opened | | none | none | |
| Instance | takes focus | its shown view | | its shown view | its shown view |

- "Its first launcher" is the first child that is a launcher or a project with a launcher somewhere
  inside. An empty project is passed over, as today.
- **The remembered child** is the one that last had the focus. `remember_focus` records it along the
  path whenever the focus changes. A slot that moves keeps being remembered, and nothing has to be
  corrected when slots are inserted before it. When the child is removed, nothing is remembered.
- When the focused target is removed, the policy in `policy/when.rs` still names the candidates. The
  first that exists takes the focus with `Replacing`.

### Arrow keys ask the layouter that placed the children

An arrow key asks the controls on the path from the inside out. In each, the child layouter answers
`neighbor` for the child on the path. The first neighbor found takes the focus with
`Moving(direction)`. Without one, nothing happens.

The **navigation column** is the column that up and down keep to. It belongs to the matrix it was
set in. In another matrix, the column of the child on the path counts instead and becomes the new
navigation column, which the child layouter returns as `column_of`. Left and right clear it.

### Cameras are answered from the inside out

The controls on the path are asked from the focused one outwards. The first that knows what to show
at the zoom level answers with a camera.

| Control | Focused itself | With a focused child |
| --- | --- | --- |
| View | none | |
| Instance | `Focus`: itself | `Focus`: itself |
| Launcher | `Focus`, `Slot`: itself | `Slot`: itself |
| Project | `Focus`, `Slot`: itself | `Row`: the row of the child, `Project`: itself |
| Desktop | everything | everything |

What Zoom In and Zoom Out do to the zoom level and across projects stays in `DesktopSystem` (ADR
0018).

### Values that children inherit

An **inherited value** is handed from a control to everything inside it, such as the slot extent and
the MCP activation.

- `inherit_values` receives the values for a control and returns those for its children. A project
  that is an MCP root returns other values than it received.
- A control keeps the values its children inherit. An inserted child gets them at once, so it is
  never shown without them. When they did not change, the walk goes no deeper.

### Where an entry animation starts is calculated by the layout run

`EntryAnimation::FromItem` names the layout item that a new item comes out of. The run knows both
boxes when it places the new item, and starts it as large as fits into the other item.
`LauncherControl` no longer calculates this from sizes that no run has confirmed. When the other
item is gone or hidden, the new item appears at once.

## Structures and API

### Parts and controls (`massive-controls`)

```rust
/// Something that a layout can place.
///
/// A layout only needs this much, so it arranges a title bar and a whole project in the same way.
pub trait ControlPart {
    /// Returns the outermost layout item.
    fn layout_item(&self) -> &LayoutItem;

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
pub trait ControlDomain: Sized + 'static {
    /// Names a control, such as "the launcher with this id".
    type Target: Copy + PartialEq + Debug + Send + Sync;
    /// What a control asks the application to do.
    type Command;
    /// What a control hands to everything inside it.
    type InheritedValues: Clone + PartialEq;
    /// What a control has to know for a key and cannot see from its place in the tree.
    type KeyFacts;
    /// How much a camera shows around the focused target.
    type ZoomLevel: Copy;
}

/// Decides how a control reacts, such as to a key or to the focus.
///
/// Where its parts and children go is not decided here but by its [`ControlLayout`], because a
/// layout run never calls a control.
///
/// Every function has a default that changes nothing, so a control states only what it does.
pub trait ControlBehavior<D: ControlDomain>: Sized + 'static {
    /// Names the layout inputs that this control sets.
    ///
    /// Any child layouter with the same inputs can arrange the children.
    type ChildLayouter: ChildLayouter + ?Sized;

    /// Handles a key before the focused control inside this one sees it.
    fn handle_key_before_child(
        _control: &Control<Self, D>,
        _key: &ControlKeyEvent<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Handles a key that nothing inside this control took.
    fn handle_key(
        _control: &Control<Self, D>,
        _key: &ControlKeyEvent<D>,
    ) -> KeyOutcome<D::Command> {
        KeyOutcome::Pass
    }

    /// Handles an event that was sent to this control, such as a click on it.
    fn handle_event(_control: &mut Control<Self, D>, _event: ViewEvent) -> Option<D::Command> {
        None
    }

    /// Returns the camera for `zoom_level`, or `None` to leave it to the control around this one.
    ///
    /// `focused_child` is `None` when this control itself has the focus.
    fn camera(
        _control: &Control<Self, D>,
        _zoom_level: D::ZoomLevel,
        _focused_child: Option<ChildIndex>,
    ) -> Option<PixelCamera> {
        None
    }

    /// Returns the child that takes a focus arriving from outside, or `None` to keep it.
    fn child_taking_focus(
        _control: &Control<Self, D>,
        _reason: FocusReason,
    ) -> Option<ChildIndex> {
        None
    }

    /// Returns the child that Zoom In or Enter opens while this control has the focus.
    fn child_to_open(_control: &Control<Self, D>, _reason: FocusReason) -> Option<ChildIndex> {
        None
    }

    /// Applies the values this control inherits, and returns those that its children inherit.
    fn inherit_values(
        _control: &mut Control<Self, D>,
        values: D::InheritedValues,
    ) -> D::InheritedValues {
        values
    }
}

/// A key on its way through the controls.
pub struct ControlKeyEvent<'a, D: ControlDomain> {
    pub input: &'a KeyInput,
    /// Whether the control that receives the key has the keyboard focus itself.
    pub is_focused: bool,
    pub facts: &'a D::KeyFacts,
}

/// What a control did with a key.
pub enum KeyOutcome<C> {
    Pass,
    Consumed(C),
    /// Send the event to the control that returned it, once it can be changed.
    Forward(ViewEvent),
}

/// Why the focus arrives at a control, or goes on to one of its children.
///
/// A control picks another child for an arrow key than for Enter.
pub enum FocusReason {
    /// An arrow key moved the focus in this direction.
    Moving(Direction),
    ZoomingIn,
    /// Enter goes down as far as possible.
    Entering,
    /// The target takes the place of one that had the focus, such as one that was removed.
    Replacing,
}

/// The column that the arrow keys up and down keep to.
///
/// Without it, passing a short row would move the focus to another column.
pub struct NavigationColumn<T> {
    /// The target whose children have these columns.
    pub container: T,
    pub column: u32,
}
```

### The assembled control (`massive-controls`)

```rust
/// A control: its parts, its child controls, and its layout.
///
/// It does what is the same for all controls, so that their parts do not have to. It dereferences
/// to its parts.
pub struct Control<C: ControlBehavior<D>, D: ControlDomain> {
    pub content: C,
    pub children: ControlChildren<C, D>,
    // Private: the outer arrangement, how the pieces of the layout are found in `content`, and the
    // values that the children inherit.
}

/// A control whose type is not known, so that controls of different kinds can be kept in one list.
pub struct AnyControl<D: ControlDomain>(/* private: the boxed control */);

impl<D: ControlDomain> AnyControl<D> {
    /// Returns the control if its parts are a `C`.
    pub fn get<C: ControlBehavior<D>>(&self) -> Option<&Control<C, D>>;
    pub fn get_mut<C: ControlBehavior<D>>(&mut self) -> Option<&mut Control<C, D>>;

    pub fn handle_event(&mut self, event: ViewEvent) -> Option<D::Command>;

    /// Returns the target inside this control that takes a focus arriving from outside, or `None`
    /// when this control takes it itself.
    pub fn target_taking_focus(&self, reason: FocusReason) -> Option<D::Target>;

    /// Returns the target that takes the focus when the user opens this control with Zoom In or
    /// Enter, or `None` when it cannot be opened.
    pub fn target_to_open(&self, reason: FocusReason) -> Option<D::Target>;
}

/// The child controls of a control, in the order in which its child layouter gets them.
pub struct ControlChildren<C: ControlBehavior<D>, D: ControlDomain> {
    // Private: the controls with their optional targets, their arrangement, and the target of the
    // child that last had the focus.
}

pub type ControlLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ControlLayoutInput;
pub type ChildLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ChildLayoutInput;

impl<C: ControlBehavior<D>, D: ControlDomain> ControlChildren<C, D> {
    /// Adds a child behind the others and hands it the inherited values.
    pub fn insert<P: ControlBehavior<D>>(
        &mut self,
        target: impl Into<Option<D::Target>>,
        input: ChildLayoutInput<C, D>,
        control: Control<P, D>,
    );

    /// Adds a child of unknown type, such as one that `take` returned.
    pub fn insert_any(
        &mut self,
        target: impl Into<Option<D::Target>>,
        input: ChildLayoutInput<C, D>,
        control: AnyControl<D>,
    );

    /// Removes a child without dropping it, so it can move to another control.
    pub fn take(&mut self, target: D::Target) -> Option<AnyControl<D>>;

    pub fn contains(&self, target: D::Target) -> bool;
    pub fn get(&self, target: D::Target) -> Option<&AnyControl<D>>;
    pub fn get_mut(&mut self, target: D::Target) -> Option<&mut AnyControl<D>>;
    pub fn index_of(&self, target: D::Target) -> Option<ChildIndex>;

    /// Returns the child that last had the focus, itself or through something inside it.
    pub fn last_focused(&self) -> Option<ChildIndex>;

    /// Names a child, or takes its name away. A child without a target cannot be hit or focused.
    pub fn set_target(&mut self, child: ChildIndex, target: Option<D::Target>);

    /// Changes what the child layouter knows about a child, such as its slot position.
    pub fn set_input(&mut self, child: ChildIndex, input: ChildLayoutInput<C, D>);

    /// Changes what the child layouter knows about the control, such as its column count.
    pub fn update_input(&mut self, change: impl FnOnce(&mut ControlLayoutInput<C, D>));
}

/// The walks through everything inside this control.
///
/// `parent` returns the target that holds another one, or `None` for one that does not exist. A
/// focused target of `None` stands for this control itself.
impl<C: ControlBehavior<D>, D: ControlDomain> Control<C, D> {
    /// Returns the control of `target` if it is somewhere inside this one.
    pub fn control_inside(
        &self,
        target: D::Target,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<&AnyControl<D>>;

    pub fn control_inside_mut(
        &mut self,
        target: D::Target,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<&mut AnyControl<D>>;

    /// Offers a key to the controls from this one to the focused one, inwards and then outwards.
    ///
    /// Returns what the first control that took it answered, and the target of that control.
    pub fn offer_key(
        &self,
        focused: Option<D::Target>,
        input: &KeyInput,
        facts: &D::KeyFacts,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> (Option<D::Target>, KeyOutcome<D::Command>);

    /// Returns the target that an arrow key focuses, and the navigation column from then on.
    ///
    /// Returns `None` when there is nothing in that direction.
    pub fn focus_after_arrow(
        &self,
        focused: D::Target,
        direction: Direction,
        column: Option<NavigationColumn<D::Target>>,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<(D::Target, Option<NavigationColumn<D::Target>>)>;

    /// Returns what the camera shows at `zoom_level`, or `None` when no control knows.
    pub fn camera_for(
        &self,
        focused: Option<D::Target>,
        zoom_level: D::ZoomLevel,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<PixelCamera>;

    /// Lets every control on the way to `focused` remember the child that leads there.
    ///
    /// Call it whenever the focus changes.
    pub fn remember_focus(
        &mut self,
        focused: D::Target,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    );

    /// Hands `values` to this control, and on to everything inside it.
    pub fn inherit_values(&mut self, values: D::InheritedValues);
}
```

The control of a target is found by a recursion that needs no stored path, because a path of mutable
references would borrow a control and its child at the same time:

```rust,ignore
if self.children.contains(target) {
    return self.children.get_mut(target);
}
self.control_inside_mut(parent(target)?, parent)?.child_mut(target)
```

### The layout of a control (`massive-controls`)

```rust
/// Arranges the children of a control, and finds the neighbor of a child.
///
/// Both follow from the same positions, so one type answers both.
pub trait ChildLayouter: Debug + Send + 'static {
    /// What it needs to know about the control, such as the number of columns.
    type ControlLayoutInput: Send + 'static;
    /// What it needs to know about each child, such as its slot position.
    type ChildLayoutInput: Send + 'static;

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

    /// Returns the child that an arrow key in `direction` reaches from `child`.
    ///
    /// `column` is the navigation column, if it was set among these children.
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
        inputs: &ControlLayoutInputs<Self::ControlLayoutInput, Self::ChildLayoutInput>,
        child: ChildIndex,
    ) -> Option<u32>;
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
    /// The control consists of one piece.
    pub fn only(piece: ControlLayoutPiece<C, D>) -> Self;

    /// The pieces are above each other, from top to bottom.
    pub fn stacked(
        stack: VStack,
        pieces: impl IntoIterator<Item = ControlLayoutPiece<C, D>>,
    ) -> Self;

    /// The pieces are arranged by `rule`, each with what the rule needs to know about it.
    pub fn arranged<R: ArrangementRule>(
        rule: R,
        pieces: impl IntoIterator<Item = (ControlLayoutPiece<C, D>, R::ChildInput)>,
    ) -> Self;

    /// Adds a part that is anchored and takes no space, such as a badge in a corner.
    pub fn anchored(
        self,
        part: fn(&mut C) -> &mut dyn ControlPart,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
    ) -> Self;
}

/// One piece of a control's layout: a part, or all children together.
pub struct ControlLayoutPiece<C: ControlBehavior<D>, D: ControlDomain>(/* private */);

impl<C: ControlBehavior<D>, D: ControlDomain> ControlLayoutPiece<C, D> {
    /// `part` returns the part from the parts of the control.
    pub fn part(part: fn(&mut C) -> &mut dyn ControlPart) -> Self;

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

### Changes to the arrangement tree (`massive-controls`)

```rust
/// Where a layout item's animation starts when a run shows it, the first time or again.
pub enum EntryAnimation {
    /// The item appears in its place.
    None,
    /// The item starts at this transform, which is relative to its parent.
    FromTransform(Box<Transform>),
    /// The item starts in the middle of another one, as large as fits into it.
    ///
    /// It appears in its place when the other one is gone or hidden.
    FromItem(LayoutItemRef),
}

impl LayoutItem {
    /// Sets how the item appears. Call it before the layout run that shows the item.
    pub fn set_entry_animation(&mut self, entry_animation: EntryAnimation);

    /// Makes a hit test pass through the item again.
    pub fn clear_hit_target(&mut self);

    /// Makes `owner` the owner of the item (ADR 0052).
    pub fn owned_by(&mut self, owner: LayoutItemRef);
}

impl<L: ArrangementRule> Arrangement<L> {
    /// Calls `read` with the rule, also before the first layout run.
    ///
    /// `read` must not touch any layout item, which panics.
    pub fn with_rule<R>(&self, read: impl FnOnce(&L) -> R) -> R;
}
```

### The desktop's controls (`massive-desktop`)

```rust
/// The types that the desktop's controls share.
pub struct DesktopDomain;

impl ControlDomain for DesktopDomain {
    type Target = DesktopTarget;
    type Command = DesktopCommand;
    type InheritedValues = DesktopInherited;
    type KeyFacts = DesktopKeyFacts;
    type ZoomLevel = ZoomLevel;
}

/// What everything inside a project inherits.
#[derive(Clone, PartialEq)]
pub struct DesktopInherited {
    pub slot_extent: SizePx,
    pub mcp_activation: McpActivation,
}

/// What the desktop's controls have to know for a key.
pub struct DesktopKeyFacts {
    /// Whether the camera shows the focused target itself. Cmd+Enter acts only then.
    pub fully_zoomed_in: bool,
    pub selection_is_extended: bool,
}

/// What a new instance is started from, which gives it its parameters.
pub enum InstanceOrigin {
    Launcher(LaunchProfileId),
    Instance(InstanceId),
}

/// What a project shows besides its slots.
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
    // Enter, Cmd+A, the cameras, and the children that take the focus.
}

pub type ProjectControl = Control<ProjectParts, DesktopDomain>;

/// What the matrix needs to know about its project.
pub struct SlotsInput {
    pub column_count: u32,
    pub slot_extent: SizePx,
}

/// What the matrix needs to know about each slot.
pub struct SlotInput {
    pub position: SlotPosition,
    pub content: SlotContent,
}
```

`DesktopParts`, `LauncherParts`, and `InstanceParts` follow the same pattern. `HostedView` is itself
the parts of a view's control, and has no children. A control without children, or whose children
need no input, uses `()` for both inputs. The visor needs the center and whether it is expanded, and
the id of each instance.

A project is assembled like this:

```rust
fn project_control(id: ProjectId, header: TitleBar, input: SlotsInput) -> ProjectControl {
    let layout = ControlLayout::stacked(
        VStack::default(),
        [
            ControlLayoutPiece::part(ProjectParts::header),
            ControlLayoutPiece::children(Matrix),
        ],
    );
    assemble_control(ProjectParts { id, header }, input, layout)
}
```

### What moves where

| Today | Then |
| --- | --- |
| `key_delivery.rs`: `KeyHandler`, `KeyLevel`, `KeyContext`, `KeyFocus` | `ControlBehavior`, `Control::offer_key`, `DesktopKeyFacts` |
| `matrix_navigation.rs`, `NavigationState` | `Control::focus_after_arrow`, `ChildLayouter::neighbor`, `NavigationColumn`, `ControlChildren::last_focused` |
| `focus_targets.rs` | `child_taking_focus`, `child_to_open` |
| `zoom_geometry.rs` | `camera` |
| `refresh_project_indicators`, `set_slot_extent` | `inherit_values` |
| `LauncherControl::entry_from`, `InstanceControl::size` | `EntryAnimation::FromItem` |
| `SlotControl` | `AnyControl` |

`DesktopSystem` keeps the keyboard focus, the zoom level, the navigation column, the selection, the
animated camera, and planning and applying commands. `Direction` moves from `massive-applications`
to `massive-input`, because `massive-controls` needs it and must not depend on
`massive-applications`.

## Performance

The figures are from throwaway models of the control tree with 200 launchers (2026-12-28). They
compare designs and do not predict the time of the real desktop. The models found the outermost
control by its target. The walks here search its child list instead, which on the desktop holds only
the root project.

| Operation | Today | This design |
| --- | --- | --- |
| Finding a launcher for an event | about 55 ns | 61 ns |
| A key to a view | about 395 ns, 2 allocations | 112 ns, 1 allocation |
| New sizes for all 600 controls | 0.6 to 1.0 µs | 2.8 to 3.2 µs |
| A new size for one view | 25 ns | 62 ns |
| A new inherited value for everything | 0.13 µs | 2.1 to 2.3 µs |
| Creating an instance | 31 allocations | 43 allocations, one more layout item |

Each control takes 144 bytes besides its parts.

- An event or a key costs one search in the child list of each control on its path. It does not
  depend on the rest of the tree.
- The operations that visit every control got slower. They run when the window or the font size
  changes, or when an MCP root is activated, and not in each frame. A layout run that only moves
  items still does not walk the controls (ADR 0052).
- Before the first control is migrated, a benchmark of `massive-controls` measures these operations
  on the real types, and its results replace the third column. Each migration step runs it again.

## Implementation plan

Each step is one commit that keeps the desktop working. Until the desktop itself is migrated, the
controls that are not migrated yet hold the migrated ones as fields.

1. **`massive-controls`.** Rename `Control` to `ControlPart` and `Entry` to `EntryAnimation`. Add
   `EntryAnimation::FromItem` and the other changes to the arrangement tree. Add the control
   assembler, the walks, and the benchmark, with test controls that are not the desktop's.
2. **View**, 3. **instance**, 4. **launcher**, 5. **project**, each from the inside out.
6. **Desktop.** `DesktopSystem` holds the assembled `DesktopControl`. Keys, focus, arrow keys, and
   cameras switch to it, and the modules under "What moves where" are deleted.

### Tests

In `massive-controls`, with test controls:

- A key is offered inwards and then outwards, and ends at the first control that takes it.
- A target that no longer exists has no control, also when its parent still exists.
- A walk that starts at an inner control finds what is inside it and nothing else.
- An inserted child has the inherited values, and a value that did not change goes no deeper.
- A child that moved in the list is still the remembered one, and a removed child is not.
- A child inserted, taken, and inserted again keeps its layout input in step with the child list.
- `EntryAnimation::FromItem` starts inside the other item for both a larger and a smaller one, and
  appears at once when the other one is gone.
- A library control works in two domains with different commands.

In `massive-desktop`:

- The existing system tests of keys, focus, navigation, and zoom pass unchanged, except for the two
  changed behaviors under Consequences. Any other test that has to change shows a gap in this ADR.
- A key typed before an instance shows its view reaches neither the project nor the desktop's plain
  Esc.
- The navigation column of a matrix is not used in a nested one, and still counts when the focus
  leaves the nested one without a step inside it.
- A project inside an MCP root shows the activation from its first frame on.

## Consequences

- Another application can use the assembler, the walks, and controls such as `TitleBar` for its own
  desktop. It brings its domain, its controls, and its commands.
- A new kind of control is added in one place. The desktop system changes only for new commands.
- What a control does is found in one file, next to what it shows.
- A control inside a box is no longer checked at compile time. Asking for the wrong type of a child
  returns `None`, where the enum `SlotControl` made the compiler find every case.
- A control's operations are written `ProjectParts::move_header_on(project, slot)` instead of
  `project.move_header_on(slot)`.
- A part that replaces another one in a field has to be put in its place in the layout as well.
  Assigning it to the field alone leaves it detached, and it is not shown. No message reports it.
- The MCP activation indicator tells the user what an agent can reach (ADR 0036), and now depends on
  `inherit_values` of every control in between. A test covers it.
- Two behaviors change:
  - The remembered child follows a slot that moves. Today, the focus returns to whatever is at the
    old position.
  - The navigation column counts only in the matrix it was set in. Today, a nested matrix uses the
    column of the one around it, and leaving the nested one sets the column anew.

## Considered options

- **A specification with function pointers instead of a trait.** Everything a control does would be
  listed when it is assembled. Rejected, because each function would have to be named twice, and
  nothing would say which functions belong together.
- **Macros that generate the forwarding.** Rejected, because the generic `Control` does it without
  them, and generated code cannot be read or stepped through.
- **An enum of all child controls instead of boxes.** It keeps static dispatch as in ADR 0052, but
  the enum has to name every kind of control, so a control from a library could not be a child.
  Rejected.
- **A map from target to child.** Rejected, because a search is faster at the sizes a desktop has.
  See Performance.
- **The path as a value: the last path kept in the system, a path stored in each control, or a
  linked path on the stack.** A kept path has to be invalidated. A path in each control would bring
  a key to a view down to about 50 ns, but has to be rewritten whenever a control moves. A linked
  path is as fast as the recursion (66 ns), but harder to read. Rejected in favor of the recursion.
  Stored paths can still be added later without changing a control.
- **A type of its own for the control tree, which holds the outermost control and the walks.** It
  would know the target of the outermost control, so no event needs a special case. Rejected,
  because the outermost control would be the only one that has to be wrapped, and a walk could not
  start at any other.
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
- **Bubbling only, without the way in.** Rejected, because the desktop's shortcuts have to win over
  the application (ADR 0020).
- **An ADR for each of building, keys, focus, and cameras.** Rejected, because all of them follow
  from the same decision that a control answers for itself, and none can be implemented without the
  others' types.

## Follow-ups

- `reachable_as` for a control that is held in a field, with the first title bar that reacts.
- Text input and the IME for controls
  ([P14](../../ROADMAP.md#p14-controls-take-text-input-keys-and-the-ime)).
- Sizes that depend on the available width (ADR 0052).
