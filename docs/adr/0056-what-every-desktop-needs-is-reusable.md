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

- The path to the focused control is remembered before the focus leaves it (ADR 0055).
- The pointer focus and the keyboard focus leave a control before it is removed. So does the focus
  that the window restores later.
- A press on a control focuses it before the event reaches it.
- An input focus is only recorded for a typed key.

## Decided

### The keyboard focus knows no views

`KeyboardFocus` moves to `massive-controls`, next to `EventRouter`, and takes its target as a type
parameter, as the event router does. Both are used with `ControlId`. The input focus names the
control that got the key instead of a view id. The hover outline is then hidden by comparing two
ids, and the keyboard focus needs not know what a view is.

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
    /// The outermost control. The pointer is on it over empty space.
    control: Control<C, D>,
    event_router: EventRouter<ControlId>,
    keyboard_focus: KeyboardFocus<ControlId>,
    navigation_column: Option<NavigationColumn>,
}

/// What removing a control changed.
#[must_use]
pub struct RemovedControl<D: ControlDomain> {
    pub control: Box<dyn AnyControl<D>>,
    pub focus_change: Option<KeyboardFocusChange<ControlId>>,
}

impl<C: ControlBehavior<D>, D: ControlDomain> ControlInteraction<C, D> {
    /// Finds out what an input event asks for, without changing a control.
    ///
    /// `ray_at` returns the ray through a position in the window. The caller applies the steps in
    /// their order.
    pub fn route_input(
        &mut self,
        event: &Event<ViewEvent>,
        ray_at: &impl Fn(Point) -> Option<CameraRay>,
    ) -> Vec<RouterStep<ControlId>>;

    /// Offers a key to the controls from the outermost to the focused one, in the given order.
    ///
    /// Returns `Dropped` when nothing has the focus.
    pub fn offer_key_input(
        &self,
        input: &KeyInput,
        order: KeyOrder,
        facts: &D::KeyFacts,
    ) -> KeyDelivery<D::Command>;

    /// Sends an event to a control, and returns the command it stands for.
    ///
    /// Drops the event when the control is no longer in the tree.
    pub fn send_event(&mut self, control: ControlId, event: ViewEvent) -> Option<D::Command>;

    /// Tells the controls that the pointer leaves and enters about it.
    pub fn change_pointer_focus(&mut self, change: PointerFocusChange<ControlId>);

    /// Moves the keyboard focus, and tells the controls that lose and get it.
    ///
    /// `column` is the navigation column from then on. Returns `None` when `control` had the focus
    /// already.
    #[must_use]
    pub fn focus(
        &mut self,
        control: Option<ControlId>,
        column: Option<NavigationColumn>,
    ) -> Option<KeyboardFocusChange<ControlId>>;

    /// Clears the keyboard focus when the window loses its own, and restores it afterwards.
    #[must_use]
    pub fn set_window_focus(&mut self, focused: bool) -> Option<KeyboardFocusChange<ControlId>>;

    /// Takes a control out of the tree.
    ///
    /// When it or something inside it has the keyboard focus, `replacement_focus` gets it. The same
    /// goes for the focus that the window restores later. Returns `None` when the control is not in
    /// the tree.
    pub fn remove(
        &mut self,
        control: ControlId,
        replacement_focus: ControlId,
    ) -> Option<RemovedControl<D>>;

    pub fn control(&self) -> &Control<C, D>;
    pub fn control_mut(&mut self) -> &mut Control<C, D>;
    pub fn keyboard_focus(&self) -> &KeyboardFocus<ControlId>;
    pub fn pointer_focus(&self) -> Option<ControlId>;
}
```

- **A function returns what it changed, and the application reacts.** The desktop resets its
  selection, shows the zoom level, and marks its effects where it called the function.
- **Finding out and applying stay apart.** `route_input` and `offer_key_input` change no control.
  The desktop plans changes from their results, and applies them in one transaction ([ADR
  0002](archive/0002-keyboard-focus-changes-are-command-mediated.md)).
- **`remove` is the only way to remove a control.** It moves both focuses first. A control that
  moves to another parent keeps the focus, so `children.take` is still used for it. Using it to
  remove a control is a bug that nothing reports.
- **Ungrouping** first moves the slots to the outer project, and then removes the empty one.
- **The configuration may change before or after a removal.** The layout items say what is inside
  the removed control, so `remove` does not depend on the configuration.
- `hit_tester.rs` goes away, because `ControlInteraction` holds the outermost control.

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

- A second desktop writes its controls, commands, policy, and the text of its title.
- `massive-desktop` keeps no copy of what moves, and behaves as before.

## Verification

- The tests of `keyboard_focus.rs`, `camera_presentation.rs`, and `effect_scheduler.rs` move along
  and keep what they expect.
- All system tests of `massive-desktop` pass unchanged.
- A small desktop with controls of its own, which knows no project and no launcher, moves the focus
  with a click and an arrow key, removes a focused control, and gets the focus back with the window.
