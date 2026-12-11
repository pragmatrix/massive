# A request for a frame is state, not a message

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

The same need, a frame, therefore arrives in two forms. Under `Fast`, it is a message that the
thread must not miss. Under `Smooth`, it is implied, and the thread ignores `Redraw`. Whether a
`Redraw` counts depends on the mode the thread is in when it handles the message. A `Redraw` that
is judged by the wrong mode, or that leads to no frame, is gone, while the submission it announced
still waits.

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

## Decision

- **A request for a frame is a marker in `RenderThreadSubmission`.** Whoever changes what the next
  frame shows sets the marker under the lock, together with the change. That is a submission, a
  resize, and a redraw request of the window. The render thread clears the marker when it takes the
  submission for a frame, under the same lock. A request therefore stays until a frame has taken
  it, whatever the thread was doing when the request was made. Changes that the thread applies
  while the surface is occluded do not clear the marker, because no frame showed them.
- **The render thread decides on every loop iteration from the state at that moment.** It first
  applies all pending messages, none of which renders a frame. Then it reads three facts and acts
  on them.

  | Surface occluded | Pacing of the latest submission | Frame requested | The thread |
  |---|---|---|---|
  | yes | any | any | applies the changes without rendering, then waits |
  | no | `Smooth` | any | renders at the next display refresh and sends `ApplyAnimations` |
  | no | `Fast` | yes | renders now |
  | no | `Fast` | no | waits |

- **A message changes the thread's state or wakes it, and nothing else.** `Resize`,
  `SetBackgroundColor` and `SetSurfaceOccluded` keep their meaning. `Redraw` becomes a wakeup. The
  thread decides nothing from the kind of message that woke it, so no message can be judged by an
  outdated mode.
- **The present mode follows the pacing and decides nothing.** The thread sets it from the pacing
  of the submission it rendered, as it does today. The loop no longer asks the renderer whether the
  display refresh drives it.
- **The thread still takes the submission after it has acquired the surface texture.** The comments
  in `render_frame` record that this order reduces lag noticeably. They also record that switching
  the present mode takes about 200 µs toward VSync and about 2.7 ms away from it, measured with the
  logs example in a release build. An implementation of this ADR is measured the same way.

## Consequences

- One rule covers the three cases above, which is that a request stays until a frame takes it.
  Three special rules are no longer needed. They are the read of the present mode when a `Redraw`
  is handled, the `Redraw` at the end of an occlusion, and the rule that the thread must not wait
  right after the pacing became `Smooth`. The `SetSurfaceOccluded` message still wakes the thread
  when an occlusion ends, and the request made during the occlusion is still set.
- The sender no longer needs to know the pacing, which settles the questions in the comments.
- A window behaves the same whether it is fullscreen or not. A message that requests no frame,
  such as `SetBackgroundColor`, then renders none in fullscreen either.
- A `Redraw` whose submission an earlier frame already took no longer renders a second frame with
  the same content.
- The thread needs no copy of the pacing in `current_pacing`, because it reads the pacing from the
  shared submission.
- The decision is a function of three facts, and the marker is set and cleared on a plain value.
  Both can be tested without a GPU. Today, the first case above can only be shown by running a
  window, so its fix has no test.

## Open questions

- **A frame without a surface texture.** The request stays set, so the frame is not lost. The
  thread can try again at once, where acquiring the texture blocks for a while, or it can wait for
  the next message, which may not come soon.
- **The first frame after the pacing became `Smooth`.** The surface still presents without VSync
  for that frame, so its time is not the time of a display refresh. Today that frame sends no
  `ApplyAnimations`. Either it keeps sending none, or the refresh cycle it starts gets a time that
  no display refresh gave.

## Not part of this decision

- **The ending time in place of the pacing.** A submission could carry the time at which the
  task's last animation ends, which its animation coordinator already knows. The thread would
  compare that time with each display refresh, and no task would have to report that its
  animations ended. This fits the loop above, but nothing needs it yet. The
  [out-of-process plan](../out-of-process-applications-plan.md) may, because a process that died
  cannot send its last pacing.
- **How often the pacing switches.** Each switch reconfigures the surface. In a test run, an
  instance printed a line every 100 ms and scrolled each one in with an animation of 100 ms. The
  surface was reconfigured 58 times in under 20 s.
- **The surface size of a resize.** It still travels in the `Resize` message, while the view
  projections for it travel in the shared submission. A comment in `resize_and_redraw` notes that
  a frame can pick up the projections before the thread has handled the `Resize`.

## Considered options

- **Keep `Redraw` as the request and fix each case.** This is what the code does today. Rejected,
  because the three cases have one cause. The request is a message, and what a message means
  depends on the moment the thread handles it. Each fix covers one such moment.
- **Render a frame after every message.** Fullscreen behaves this way today, and it would have
  prevented the first case. Rejected, because it renders frames that show nothing new, and it does
  not cover a frame without a surface texture.
