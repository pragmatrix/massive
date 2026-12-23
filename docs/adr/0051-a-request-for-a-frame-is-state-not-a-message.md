# A request for a frame is state, not a message

**Solves:** A request for a frame cannot get lost, where it was a message that counted only in one
of the render thread's two modes.

## Status: proposed

## Context

The render thread of a window ([window_renderer.rs](../../shell/src/window_renderer.rs)) renders
the window's frames and presents them. The application that owns the window, such as the desktop,
reaches the thread in two ways
([async_window_renderer.rs](../../shell/src/async_window_renderer.rs)). It merges each submission
into `RenderThreadSubmission`, a value that both sides share behind a lock. It also sends messages
over a channel. One of them is `Redraw`, which asks for one frame.

Each submission carries a pacing. `RenderPacing::Smooth` says that animations run. The thread then
renders a frame at every display refresh and sends an `ApplyAnimations` message for it, which starts
a refresh cycle (see the [glossary](../../GLOSSARY.md)). `RenderPacing::Fast` says that nothing
animates. The thread then waits for a message and renders when a `Redraw` arrives. The thread takes
a new pacing over when it renders a frame. Fullscreen differs. There the surface always presents
with VSync, and the thread renders a frame after every message.

### Lost requests for a frame

The same need, a frame, arrives in two forms. Under `Fast`, it is a message that the thread must not
miss. Under `Smooth`, it is implied, and the thread ignores `Redraw`. Whether a `Redraw` counts
depends on the mode the thread is in when it handles the message. A `Redraw` that is judged by the
wrong mode, or that leads to no frame, is gone, while the submission it announced still waits.

This has gone wrong three times.

- **A `Redraw` during the last frame under `Smooth`.** The thread read the present mode at the
  start of a loop iteration. The frame of that iteration took a submission with `Fast` and switched
  the mode. A `Redraw` for a newer submission was handled later in the same iteration, judged by
  the old mode, and ignored. The thread then waited, with that submission unrendered. An instance
  whose animation ended and started again within a few frames stood still, because only refresh
  cycles advance the animation time of a task that animates. Its later cycles changed nothing, so
  no further submission woke the thread, until an input event did. It showed only in a window that
  is not fullscreen. The thread now reads the present mode when it handles the `Redraw`.
- **A `Redraw` for a window that is not visible yet.** No frame can be rendered while the surface
  is occluded, so the first frame of a new window was lost. Since commit `ea6aeb9c`, the end of an
  occlusion sends one more `Redraw`.
- **A frame without a surface texture.** `render_frame` returns early when it cannot acquire a
  surface texture, before it takes the submission. Under `Fast`, the thread then waits, and the
  submission stays until the next message. This case was found by reading the code. It has not
  been observed.

Each fix adds a rule about one moment at which a `Redraw` must be sent or must count. Comments in
both files ask the question behind these rules. They ask what a `Redraw` should mean under `Smooth`,
whether the sender should send one without knowing the pacing, and whether the thread should look
into `RenderThreadSubmission` instead.

### The pacing reports the end of animations

A task's animation coordinator records the time at which the task's last running animation ends
([animation_coordinator.rs](../../animation/src/animation_coordinator.rs)). Every animation in
massive allocates its time there. At the end of each animation cycle, the coordinator compares that
ending time with the cycle's animation time and reports `Smooth` or `Fast`. Only a refresh cycle at
or past the ending time reports `Fast`, so that every animated value reaches its final value.

The pacing is therefore a comparison that is true only for the moment it was made. When the
animations of a task end, the task has to say so with one more submission, even when it has no
changes. The desktop stores the pacing of each instance, forwards `ApplyAnimations` to the
instances whose pacing is `Smooth`, and raises its own pacing to `Smooth` while any of them is
([desktop_system.rs](../../desktop/src/desktop_system.rs)). An instance that ends derives one last
pacing for its final submission ([instance_context.rs](../../applications/src/instance_context.rs)).
The latest submission's pacing replaces the one before, so the order of submissions decides what the
thread sees. A task that hangs while its pacing is `Smooth` keeps the display refreshing, and
`ApplyAnimations` keeps going out to it.

## Decision

- **A request for a frame is a marker in `RenderThreadSubmission`.** Whoever changes what the next
  frame shows sets the marker under the lock, together with the change. That is a submission, a
  resize, and a redraw request of the window. The render thread clears the marker when it takes the
  submission for a frame, under the same lock. A request therefore stays until a frame has taken
  it, whatever the thread was doing when the request was made. Changes that the thread applies
  while the surface is occluded do not clear the marker, because no frame showed them.
- **A submission carries the ending time of its animations in place of the pacing.** A task's
  submission carries its coordinator's ending time. The desktop's submission carries the latest of
  its own ending time and those of its instances. Merging two submissions keeps the later ending
  time, so their order does not matter. An ending time stays true after the animations ended, so
  no task has to report the end.
- **A refresh is needed while the previous display refresh was before the ending time.** The
  render thread keeps the time of the display refresh it rendered last. This rule sends exactly one
  `ApplyAnimations` at or past the ending time, which is the refresh cycle in which the coordinator
  lets every animated value reach its final value. The desktop forwards `ApplyAnimations` to an
  instance by the same rule, with the instance's ending time and the time of the previous refresh.
- **The render thread decides on every loop iteration from the state at that moment.** It first
  applies all pending messages, none of which renders a frame. Then it reads three facts and acts
  on them.

  | Surface occluded | Previous refresh before the ending time | Frame requested | The thread |
  |---|---|---|---|
  | yes | any | any | applies the changes without rendering, then waits |
  | no | yes | any | renders at the next display refresh and sends `ApplyAnimations` |
  | no | no | yes | renders now |
  | no | no | no | waits |

- **A message changes the thread's state or wakes it, and nothing else.** `Resize`,
  `SetBackgroundColor` and `SetSurfaceOccluded` keep their meaning. `Redraw` becomes a wakeup. The
  thread decides nothing from the kind of message that woke it, so no message can be judged by an
  outdated mode.
- **The present mode changes only around a rendered frame.** A frame for a display refresh is
  presented with VSync, and the thread switches to it before it acquires the surface texture. A
  frame without VSync is presented only when no refresh is needed. Nothing switches the mode when
  the ending time passes. The thread decides that a refresh is no longer needed before the task has
  answered the last `ApplyAnimations`, and that answer may start a new animation. The new ending
  time then arrives with a submission, and the next frame is presented with VSync again, without a
  switch in between. Fullscreen presents every frame with VSync, as today.
- **The thread still takes the submission after it has acquired the surface texture.** The comments
  in `render_frame` record that this order reduces lag noticeably. They also record that switching
  the present mode takes about 200 µs toward VSync and about 2.7 ms away from it, measured with the
  logs example in a release build. An implementation of this ADR is measured the same way.
- **Both parts are built in one change.** The loop above reads the ending time, so building it
  first on the pacing would build the loop twice.

## Consequences

- One rule covers the three lost requests, which is that a request stays until a frame takes it.
  Three special rules are no longer needed. They are the read of the present mode when a `Redraw`
  is handled, the `Redraw` at the end of an occlusion, and the rule that the thread must not wait
  right after the pacing became `Smooth`. The `SetSurfaceOccluded` message still wakes the thread
  when an occlusion ends, and the request made during the occlusion is still set.
- The sender no longer needs to know the pacing, which settles the questions in the comments.
- A window behaves the same whether it is fullscreen or not. A message that requests no frame,
  such as `SetBackgroundColor`, then renders none in fullscreen either.
- A `Redraw` whose submission an earlier frame already took no longer renders a second frame with
  the same content.
- A task no longer submits when its animations end. An empty submission is dropped when its ending
  time is not later than the one the task sent before. The pacing that an ending instance derives
  for its final submission goes away.
- The thread no longer sends one `ApplyAnimations` more than needed after the animations end. Today
  it renders one more refresh while the task's `Fast` submission is on its way, and the desktop
  forwards that refresh to no instance.
- A task that hangs or dies stops the display refresh at its ending time, and `ApplyAnimations`
  stops going out to it.
- The first frame of an animation is presented at a display refresh and sends `ApplyAnimations`.
  Today that frame still presents without VSync and sends none, so refresh cycles start one frame
  later.
- When a task starts its next animation shortly after the previous one ended, the present mode
  stays at VSync. In a test run, an instance printed a line every 100 ms and scrolled each one in
  with an animation of 100 ms, and the surface was reconfigured 58 times in under 20 s. How many of
  these switches remain is measured.
- An ending time can only grow, so an animation that is cut short keeps the display refreshing
  until its former end. The coordinator already behaves this way for its own refresh cycles.
- `RenderPacing` is no longer part of any submission. The coordinator's `CycleEnd` stays inside the
  task, where it decides how event processing cycles take their animation time. The change reaches
  `massive-animation`, `massive-applications`, `massive-renderer`, `massive-desktop` and
  `massive-shell`, including the shell's instance host and the desktop's system tests.
- The ending time and the time of a display refresh must come from the same clock. In one process
  both are an `Instant`. The [out-of-process plan](../out-of-process-applications-plan.md) has to
  carry times across processes already for `ApplyAnimations`, and the ending time takes the same
  way. The plan names the pacing in its protocol, which becomes the ending time.
- The out-of-process plan counts an application as hung when `ApplyAnimations` goes unanswered for
  about 2 s while input waits. With this decision, an application that does not animate receives
  no `ApplyAnimations`, so that rule needs another signal, such as unanswered input.
- The decision is a function of three facts, and the marker and the ending time are set and read on
  a plain value. Both can be tested without a GPU. Today, the first lost request above can only be
  shown by running a window, so its fix has no test.

## Open questions

- **A frame without a surface texture.** The request stays set, so the frame is not lost. The
  thread can try again at once, where acquiring the texture blocks for a while, or it can wait for
  the next message, which may not come soon.
- **The first frame without VSync after an animation.** The thread can switch the mode before that
  frame, which delays it by the switch, or present it with VSync and switch after it, which delays
  it until the next display refresh. The measurement above decides.

## Not part of this decision

- **The surface size of a resize.** It still travels in the `Resize` message, while the view
  projections for it travel in the shared submission. A comment in `resize_and_redraw` notes that
  a frame can pick up the projections before the thread has handled the `Resize`.

## Considered options

- **Keep `Redraw` as the request and fix each case.** This is what the code does today. Rejected,
  because the three lost requests have one cause. The request is a message, and what a message
  means depends on the moment the thread handles it. Each fix covers one such moment.
- **Render a frame after every message.** Fullscreen behaves this way today, and it would have
  prevented the first lost request. Rejected, because it renders frames that show nothing new, and
  it does not cover a frame without a surface texture.
- **Keep the pacing and only change the loop.** The marker alone ends the lost requests. Rejected,
  because the pacing still has to report the end of animations, the order of submissions still
  decides it, and a hung task still keeps the display refreshing.
- **Compare the ending time with the animation time of the latest submission.** The thread would
  stop refreshing only when a task's own refresh cycle reached the ending time, as the pacing does
  today. Rejected, because this is the pacing in another form. A task still has to report the end,
  and a hung task still keeps the display refreshing.
- **Switch the present mode when the ending time passes.** Rejected, because the answer to the last
  `ApplyAnimations` may start a new animation. Each such animation would then switch the surface
  away from VSync and back.
