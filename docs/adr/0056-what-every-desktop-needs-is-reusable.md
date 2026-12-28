# What every desktop needs is reusable

**Solves:** An application that builds a desktop of its own still has to write how the keyboard
focus follows the window, how the camera moves, and what the window shows of the focused view.

## Status: proposed

Builds on [ADR 0055](0055-controls-are-assembled-from-parts-behavior-and-a-layout.md), and is
implemented after it.

## Problems this ADR should solve

- [P17](../../ROADMAP.md#p17-another-application-can-build-a-desktop-of-its-own), together with
  ADR 0055, which makes the controls, the walks, and camera framing reusable.

## Context

After ADR 0055, another application can assemble its own controls. The code below then still stays
in `massive-desktop` and works as before. It would have to be written again for another desktop,
although most of it does not depend on projects and launchers.

| Module in `massive-desktop` | What it does for every desktop | What ties it to this one |
| --- | --- | --- |
| `keyboard_focus.rs` | Keeps the focused target, restores it when the window regains its focus, and says where the last typed key went | The type `DesktopTarget` |
| `camera_presentation.rs` | Animates, snaps, or freezes the camera on its way to the desired view | The motion profile from the desktop policy |
| `effect_scheduler.rs` | Runs the work that changes make necessary, in the order of what it reads ([ADR 0043](archive/0043-effects-are-ordered-by-what-they-read-and-marked-through-the-transaction.md)) | Nothing |
| `focus_input.rs`, `event_forwarding.rs` | Turn the steps of the event router into focus changes and events, and move the focus away from what is removed | `DesktopSystem`, whose commands, selection, and effects they change on the way |
| `window_presentation.rs`, `window_state.rs` | Decide the cursor and where the IME composes, and pass both and the title to the window | How the title is put together from launcher and project |

The order of the focus steps is easy to get wrong, and the compiler does not check it:

- The path to the focused target is remembered before the focus leaves it (ADR 0055).
- The pointer focus and the keyboard focus leave a target before it is removed. So does the focus
  that the window restores later.
- A press on a target focuses it before the event reaches it.
- An input focus is only recorded for a typed key.

## Decided

### The keyboard focus knows only targets

`KeyboardFocus` moves to `massive-controls`, next to `EventRouter`, and takes the target as a type
parameter. The input focus names the target that got the key instead of a view id. The hover outline
is then hidden by comparing two targets, and the keyboard focus needs not know what a view is.

```rust
/// Knows which target has the keyboard focus, and which one gets it back with the window's focus.
pub struct KeyboardFocus<T> {
    focused: Option<T>,
    window: WindowFocus<T>,
    input_focus: InputFocus<T>,
}

/// Where the last typed key went (ADR 0020).
pub enum InputFocus<T> {
    /// A control consumed the key, or it was dropped.
    Desktop,
    /// The key was forwarded to the application behind this target.
    Application(T),
}
```

`KeyboardFocusChange` and `WindowFocusRequest` take the same type parameter.

### The camera presentation gets its motion profile when it is created

`CameraPresentation` and `CameraPresentationMode` move to `massive-controls`, next to camera
framing.

```rust
impl CameraPresentation {
    pub fn new(initial: PixelCamera, motion_profile: MotionProfile) -> Self;
}
```

### One type applies the focus steps

`ControlInteraction` in `massive-controls` owns the outermost control and everything that says what
the user interacts with. It applies the focus steps, so every desktop gets their order right without
knowing it.

```rust
/// Lets the user interact with a control tree.
///
/// It keeps the order in which a focus change reaches the controls, which no compiler checks.
pub struct ControlInteraction<C: ControlBehavior<D>, D: ControlDomain> {
    control: Control<C, D>,
    /// The target of `control`, which does not know its own. The pointer has it over empty space.
    outermost_target: D::Target,
    event_router: EventRouter<D::Target>,
    keyboard_focus: KeyboardFocus<D::Target>,
    navigation_column: Option<NavigationColumn<D::Target>>,
}

/// What removing a control changed.
#[must_use]
pub struct RemovedControl<D: ControlDomain> {
    pub control: AnyControl<D>,
    pub focus_change: Option<KeyboardFocusChange<D::Target>>,
}

/// `parent` returns the target that holds another one, as for the walks of [`Control`].
impl<C: ControlBehavior<D>, D: ControlDomain> ControlInteraction<C, D> {
    /// Finds out what an input event asks for, without changing a control.
    ///
    /// `ray_at` returns the ray through a position in the window. The caller applies the steps in
    /// their order.
    pub fn route_input(
        &mut self,
        event: &Event<ViewEvent>,
        ray_at: &impl Fn(Point) -> Option<CameraRay>,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Vec<RouterStep<D::Target>>;

    /// Offers a key to the controls from the outermost to the focused one, in the given order.
    ///
    /// Returns `Dropped` when nothing has the focus.
    pub fn offer_key(
        &self,
        input: &KeyInput,
        order: KeyOrder,
        facts: &D::KeyFacts,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> KeyDelivery<D::Target, D::Command>;

    /// Sends an event to the control of `target`, and returns the command it stands for.
    ///
    /// Drops the event when `target` has no control.
    pub fn send_event(
        &mut self,
        target: D::Target,
        event: ViewEvent,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<D::Command>;

    /// Tells the controls that the pointer leaves and enters about it.
    pub fn change_pointer_focus(
        &mut self,
        change: PointerFocusChange<D::Target>,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    );

    /// Moves the keyboard focus, and tells the controls that lose and get it.
    ///
    /// `column` is the navigation column from then on. Returns `None` when `target` had the focus
    /// already.
    #[must_use]
    pub fn focus(
        &mut self,
        target: Option<D::Target>,
        column: Option<NavigationColumn<D::Target>>,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<KeyboardFocusChange<D::Target>>;

    /// Clears the keyboard focus when the window loses its own, and restores it afterwards.
    #[must_use]
    pub fn set_window_focus(
        &mut self,
        focused: bool,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<KeyboardFocusChange<D::Target>>;

    /// Takes the control of `target` out of the tree.
    ///
    /// When it or something inside it has the keyboard focus, `replacement_focus` gets it. The same
    /// goes for the focus that the window restores later. Call it while `parent` still knows what
    /// is inside `target`. Returns `None` when `target` has no control.
    pub fn remove(
        &mut self,
        target: D::Target,
        replacement_focus: D::Target,
        parent: &impl Fn(D::Target) -> Option<D::Target>,
    ) -> Option<RemovedControl<D>>;

    pub fn control(&self) -> &Control<C, D>;
    pub fn control_mut(&mut self) -> &mut Control<C, D>;
    pub fn keyboard_focus(&self) -> &KeyboardFocus<D::Target>;
    pub fn pointer_focus(&self) -> Option<D::Target>;
}
```

- **A function returns what it changed, and the application reacts.** The desktop resets its
  selection, shows the zoom level, and marks its effects where it called the function.
- **Finding out and applying stay apart.** `route_input` and `offer_key` change no control. The
  desktop plans changes from their results, and applies them in one transaction
  ([ADR 0002](archive/0002-keyboard-focus-changes-are-command-mediated.md)).
- **`remove` is the only way to remove a control.** It moves both focuses first. A control that
  moves to another parent keeps the focus, so `children.take` is still used for it. Using it to
  remove a control is a bug that nothing reports.
- **Ungrouping** first moves the slots to the outer project, and then removes the empty one.
- `hit_tester.rs` goes away, because `ControlInteraction` knows the outermost target.

ADR 0055 rejected a type that only wraps the control tree. This one has a state and rules of its
own, and a walk can still start at any control.

### Code that needs the renderer or the window goes next to them

`massive-controls` depends on neither, and no new crate is needed.

- `massive-renderer` calculates the pixels that a placed box covers, such as for the IME:

  ```rust
  impl RenderGeometry {
      /// Computes the pixels that `area` of a placed box covers.
      ///
      /// Returns `None` when the area does not lie in front of the camera.
      pub fn surface_area(
          &self,
          area: Rect,
          placed: &TransformedBox,
          space: LocationSpace,
      ) -> Option<BoxPx>;
  }
  ```

- `WindowPresentationState` and its `sync` move to `massive-shell`, next to `ShellWindow`.

### The effect scheduler moves to `massive-util`

It depends on no other crate of massive, and `massive-util` already has the two dependencies it
needs, `anyhow` and `tokio`.

### Every focus change says which navigation column counts from then on

Only an arrow key keeps a navigation column, and every other focus change clears it. The function
that moves the focus therefore takes the column. `KeyboardFocusReason` goes away, because it is only
used to decide whether the column is cleared.

### What stays in the desktop

- Planning and applying commands, and the configuration.
- The selection, because it consists of slots.
- The keyboard shortcuts and the desktop policy, such as when a gesture holds the camera back.
- The effects of the desktop and what they read. Only the scheduler that runs them is general.
- The text of the window title.
- The MCP tools and the [security](../security.md) checks.

## Considered options

- **Each application applies the focus steps.** Only the separate parts would be reusable. Rejected,
  because every desktop would have to get the order right again.
- **The application implements a trait that is called on a focus change.** No caller could ignore a
  change. Rejected, because the call would come in the middle of the change, while the controls are
  still borrowed.
- **The caller moves the focus away before it removes a control, as today.** Rejected, because the
  step can be forgotten.
- **A new crate above `massive-controls`, the renderer, and the shell.** It would hold everything
  for a desktop's window. Rejected, because each piece fits next to what it needs.

## Consequences

- A second desktop writes its targets, controls, commands, policy, and the text of its title.
- `massive-desktop` keeps no copy of what moves, and behaves as before.

## Verification

- The tests of `keyboard_focus.rs`, `camera_presentation.rs`, and `effect_scheduler.rs` move along
  and keep what they expect.
- All system tests of `massive-desktop` pass unchanged.
- A small desktop with targets of its own, which knows no project and no launcher, moves the focus
  with a click and an arrow key, removes a focused control, and gets the focus back with the window.
