//! The context for an instance.

use std::any::Any;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use log::{error, trace, warn};
use serde::Serialize;
use tokio::sync::mpsc::UnboundedReceiver;

use massive_animation::CycleEnd;
use massive_renderer::RenderPacing;
use massive_scene::{Handle, Location, SceneChange};
use massive_util::{ChangeSet, CoalescingReceiver};

use crate::prelude::*;
use crate::view_builder::ViewBuilder;
use crate::{
    ConfigurationRequest, FrameSubmission, InstanceChange, InstanceEnvironment, InstanceEvent,
    InstanceId, InstanceMessage, InstanceOutput, InstanceParameters, InstanceSubmission,
    ToolCallId, ToolError, ViewExtent, encode_result,
};
use crate::{pacing_for, task_context};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreationMode {
    New(InstanceParameters),
    Restore,
}

impl From<SceneChange> for InstanceChange {
    fn from(change: SceneChange) -> Self {
        Self::Scene(change)
    }
}

#[derive(Debug)]
pub struct InstanceContext {
    id: InstanceId,
    creation_mode: CreationMode,
    environment: InstanceEnvironment,
    draw_target: DrawTargetState,
    events: CoalescingReceiver<InstanceMessage>,
}

/// How the instance's content reaches the screen, following the application's
/// [`DrawTarget`](crate::DrawTarget).
#[derive(Debug)]
enum DrawTargetState {
    /// The instance creates views, and the host draws the instance changes the instance submits.
    Views(ViewHost),
    /// The instance opens its own windows through the host's window factory and renders its scene
    /// changes into them itself.
    Windows(HostWindows),
}

/// The host that draws the instance's views, as the instance sees it. It records where the views
/// hang and which pacing the instance last submitted to the host.
#[derive(Debug)]
struct ViewHost {
    /// The location the instance's views hang below. The host submitted it with its parent already
    /// set, and handed its handle over to the instance (ADR 0040).
    view_parent: Handle<Location>,
    /// This is here so that we don't submit empty instance submissions when the pacing did not
    /// change.
    last_submitted_pacing: RenderPacing,
}

impl DrawTargetState {
    /// The views' state, if the instance draws into views.
    fn views(&self) -> Option<&ViewHost> {
        match self {
            Self::Views(views) => Some(views),
            Self::Windows(_) => None,
        }
    }

    fn views_mut(&mut self) -> Option<&mut ViewHost> {
        match self {
            Self::Views(views) => Some(views),
            Self::Windows(_) => None,
        }
    }
}

/// The window factory of the host, kept opaque here because the shell that defines it depends on
/// this crate. The shell's `InstanceWindows` trait reads it back.
pub type HostWindows = Arc<dyn Any + Send + Sync>;

impl Drop for InstanceContext {
    fn drop(&mut self) {
        // An instance that draws its own windows renders its changes itself.
        if self.draw_target.views().is_none() {
            return;
        }
        warn!("Submitting final instance changes: instance={:?}", self.id);
        // If the instance ends, we _must_ submit all pending changes. What drops after this
        // submission, the view parent included, its host collects from the task's final changes
        // (ADR 0040).
        // How the cycle ends is the final pacing.
        let pacing = pacing_for(end_cycle_at_teardown());
        if let Err(e) = self.submit_with_pacing(pacing) {
            error!("Final instance submit error for {:?}: {e:?}", self.id);
        }
    }
}

/// Ends the current animation cycle without a frame.
///
/// Teardown runs after the run loop has returned, so normally no frame is live. It does not check
/// for one, because during a panic unwind a frame can still be held, and teardown runs in a `Drop`,
/// where a second panic would abort.
fn end_cycle_at_teardown() -> CycleEnd {
    task_context::with_animation_and_movement(|animation, movement| {
        movement.flush_and_end_cycle(animation)
    })
}

impl InstanceContext {
    /// The context of an instance whose views hang below `view_parent` and whose host draws them.
    pub fn new(
        id: InstanceId,
        creation_mode: CreationMode,
        environment: InstanceEnvironment,
        view_parent: Handle<Location>,
        events: UnboundedReceiver<InstanceMessage>,
    ) -> Self {
        Self {
            id,
            creation_mode,
            environment,
            draw_target: DrawTargetState::Views(ViewHost {
                view_parent,
                last_submitted_pacing: RenderPacing::Fast,
            }),
            events: events.into(),
        }
    }

    /// The context of an instance that opens its own windows through `windows`. Only the shell
    /// creates one.
    pub fn drawing_windows(
        id: InstanceId,
        creation_mode: CreationMode,
        environment: InstanceEnvironment,
        windows: HostWindows,
        events: UnboundedReceiver<InstanceMessage>,
    ) -> Self {
        Self {
            id,
            creation_mode,
            environment,
            draw_target: DrawTargetState::Windows(windows),
            events: events.into(),
        }
    }

    /// The host's window factory, if the instance draws its own windows.
    pub fn host_windows(&self) -> Option<&HostWindows> {
        match &self.draw_target {
            DrawTargetState::Views(_) => None,
            DrawTargetState::Windows(windows) => Some(windows),
        }
    }

    pub fn id(&self) -> InstanceId {
        self.id
    }

    pub fn creation_mode(&self) -> &CreationMode {
        &self.creation_mode
    }

    pub fn parameters(&self) -> Option<&InstanceParameters> {
        match &self.creation_mode {
            CreationMode::New(map) => Some(map),
            CreationMode::Restore => None,
        }
    }

    /// The environment variables an instance sets for every process it starts, so that a tool
    /// client started there connects to this desktop and names this instance as its target
    /// (ADR 0036).
    ///
    /// Under the shell, which has no desktop socket, there are none, so a tool client started
    /// there finds the desktop the way any other process does.
    pub fn process_environment(&self) -> Vec<(&'static str, String)> {
        let Some(desktop_socket) = &self.environment.desktop_socket else {
            return Vec::new();
        };
        vec![
            ("MASSIVE_SOCKET", desktop_socket.display().to_string()),
            // The instance id as a hyphenated UUID, which the desktop parses back.
            ("MASSIVE_INSTANCE", self.id.to_string()),
        ]
    }

    pub fn primary_monitor_scale_factor(&self) -> f64 {
        self.environment.primary_monitor_scale_factor
    }

    /// Waits for the next events, all that are pending, and treats custom events of type `T`.
    ///
    /// On an `ApplyAnimations` message, the task starts a refresh cycle at the message's vblank
    /// time, and the movements advance to it before the instance opens its next frame. A
    /// movement's completion event arrives as [`InstanceEvent::Custom`], and one that is not a `T`
    /// is an error.
    pub async fn wait_for_events<T: Any>(&mut self) -> Result<Vec<InstanceEvent<T>>> {
        let messages = self.events.recv_all().await?;

        let mut events = Vec::with_capacity(messages.len());
        for message in messages {
            match message {
                InstanceMessage::ApplyAnimations(tick) => {
                    let completion_events =
                        task_context::with_animation_and_movement(|animation, movement| {
                            animation.upgrade_to_refresh_cycle(tick.vblank_time);
                            movement.apply_animations(animation.animation_time())
                        });
                    events.push(InstanceEvent::ApplyAnimations(tick));
                    for event in completion_events {
                        let event = event
                            .downcast::<T>()
                            .map_err(|_| anyhow!("movement completion event has the wrong type"))?;
                        events.push(InstanceEvent::Custom(*event));
                    }
                }
                InstanceMessage::View(..)
                | InstanceMessage::FullscreenRequested
                | InstanceMessage::Shutdown(_)
                | InstanceMessage::Tool(_) => events.push(message.into()),
            }
        }

        Ok(events)
    }

    pub fn view(&self, extent: impl Into<ViewExtent>) -> ViewBuilder {
        let view_parent = self
            .draw_target
            .views()
            .expect("an instance that draws its own windows has no views")
            .view_parent
            .id();
        ViewBuilder::new(view_parent, extent.into().into())
    }

    /// Design: This may interfere with animations and requires a final submit()!
    pub fn collect_configuration_request(&mut self, request: ConfigurationRequest) {
        assert!(
            self.draw_target.views().is_some(),
            "an instance that draws its own windows has no host to configure"
        );
        submit(InstanceChange::Configuration(request));
    }

    /// Answers a tool call.
    ///
    /// The answer is sent at once, apart from the collected changes, so a waiting agent does not
    /// depend on the next frame. The answer stays ordered behind everything sent with
    /// [`Self::submit`] before, so a tool whose answer reports view changes submits them first. A
    /// call may be answered long after it arrived (ADR 0036).
    pub fn answer_tool_call(
        &self,
        call_id: ToolCallId,
        result: Result<impl Serialize, ToolError>,
    ) -> Result<()> {
        self.send(InstanceOutput::ToolResult {
            call_id,
            outcome: result.map(|output| encode_result(&output)),
        })
    }

    pub fn submit(&mut self, submission: FrameSubmission<InstanceChange>) -> Result<()> {
        let (changes, pacing) = submission.into_parts();
        self.submit_changes(changes, pacing)
    }

    fn submit_with_pacing(&mut self, pacing: RenderPacing) -> Result<()> {
        let changes = task_context::take_changes::<InstanceChange>();
        self.submit_changes(changes, pacing)
    }

    fn submit_changes(
        &mut self,
        changes: ChangeSet<InstanceChange>,
        pacing: RenderPacing,
    ) -> Result<()> {
        let last_submitted_pacing = &mut self
            .draw_target
            .views_mut()
            .expect("an instance that draws its own windows renders its changes itself")
            .last_submitted_pacing;
        let change_count = changes.len();
        // Desktop needs empty submissions to observe pacing transitions, but repeated pacing has
        // no effect.
        if change_count == 0 && pacing == *last_submitted_pacing {
            return Ok(());
        }
        // A failed send ends the instance, so recording the pacing before it leaves no stale
        // record that is read later.
        *last_submitted_pacing = pacing;

        trace!(
            "Submitting instance changes: instance={:?}, changes={change_count}, pacing={pacing:?}",
            self.id
        );

        self.send(InstanceOutput::Submission(InstanceSubmission::new(
            changes, pacing,
        )))
    }

    fn send(&self, output: InstanceOutput) -> Result<()> {
        if let Err(e) = self.environment.output_sender.send((self.id, output)) {
            bail!(
                "Failed to send instance output because the host's receiver is closed: instance={:?}, err: {e:?}",
                self.id
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use massive_animation::{AnimationCoordinator, Movement, MovementRuntime};
    use massive_motion::{Animated, Instant, Interpolation};
    use massive_renderer::{FontManager, ShapingEngineKind};
    use massive_scene::AnyCollector;
    use massive_scene::prelude::*;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    use crate::task_context::{TaskContext, with_context};
    use crate::{PresentationId, PresentationTick};

    use super::*;

    const MOVEMENT_DURATION: Duration = Duration::from_millis(100);

    #[derive(Debug, PartialEq)]
    struct MovementCompleted;

    /// A tick past a movement's end advances the movement, and its completion event follows the
    /// tick in the same batch, so the instance sees the end in the frame that the tick opens.
    #[tokio::test]
    async fn a_tick_delivers_a_finished_movements_completion_after_the_tick() {
        with_context(instance_task_context(), async {
            let (mut context, events, _movement) = instance_with_a_moving_movement();
            events.send(tick_past_the_movement()).unwrap();

            let received = context
                .wait_for_events::<MovementCompleted>()
                .await
                .unwrap();

            assert!(
                matches!(
                    received.as_slice(),
                    [
                        InstanceEvent::ApplyAnimations(_),
                        InstanceEvent::Custom(MovementCompleted)
                    ]
                ),
                "{received:?}"
            );
        })
        .await
    }

    /// A completion event of another type than the one the instance waits for is an error, not a
    /// lost event.
    #[tokio::test]
    async fn a_completion_event_of_another_type_is_an_error() {
        with_context(instance_task_context(), async {
            let (mut context, events, _movement) = instance_with_a_moving_movement();
            events.send(tick_past_the_movement()).unwrap();

            let error = context.wait_for_events::<String>().await.unwrap_err();

            assert!(error.to_string().contains("wrong type"), "{error}");
        })
        .await
    }

    /// Teardown runs in a `Drop`, usually after the last frame but during a panic with one still
    /// held, so it must panic in neither case.
    #[tokio::test]
    async fn teardown_ends_the_cycle_with_and_without_a_live_frame() {
        with_context(instance_task_context(), async {
            assert_eq!(end_cycle_at_teardown(), CycleEnd::Settled);

            let held = begin_frame();
            assert_eq!(end_cycle_at_teardown(), CycleEnd::Settled);
            drop(held);

            begin_frame().submission::<InstanceChange>();
        })
        .await
    }

    /// Teardown runs the changes that are still queued. No animation cycle is open then, so a change
    /// that starts an animation has to snap instead of asking for the animation time.
    #[tokio::test]
    async fn a_change_that_is_queued_when_the_instance_ends_snaps() {
        with_context(instance_task_context(), async {
            let (context, _events, movement) = instance_with_a_moving_movement();
            let (final_value, mut final_values) = unbounded_channel();
            movement.modify(move |value, allocator| {
                value.animate_with(allocator, 2.0, (MOVEMENT_DURATION, Interpolation::Linear));
                final_value.send(*value.latest()).unwrap();
            });

            drop(context);

            assert_eq!(final_values.try_recv(), Ok(2.0));
        })
        .await
    }

    fn instance_task_context() -> TaskContext {
        TaskContext::new(
            AnyCollector::for_type::<InstanceChange>(),
            AnimationCoordinator::new(),
            MovementRuntime::default(),
            // Any engine compiled into this build works: the tests never shape.
            FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
        )
    }

    /// An instance whose one movement animates for [`MOVEMENT_DURATION`] and then completes. The
    /// movement is returned, so it stays mounted while the test runs.
    fn instance_with_a_moving_movement() -> (
        InstanceContext,
        UnboundedSender<InstanceMessage>,
        Movement<Animated<f64>>,
    ) {
        let (events, events_receiver) = unbounded_channel();
        let (output_sender, _outputs) = unbounded_channel();
        let (_, root) = identity_location().submit();
        let mut context = InstanceContext::new(
            InstanceId::new(),
            CreationMode::Restore,
            InstanceEnvironment::new(output_sender, 1.0, None),
            root,
            events_receiver,
        );

        let frame = begin_frame();
        let movement = movement(Animated::from(0.0), |value, progress| {
            value.proceed_with(progress);
        })
        .completion_event(|| MovementCompleted)
        .mount();
        movement.modify(|value, allocator| {
            value.animate_with(allocator, 1.0, (MOVEMENT_DURATION, Interpolation::Linear));
        });
        // Ending the frame's cycle starts the queued animation.
        context.submit(frame.submission()).unwrap();

        (context, events, movement)
    }

    fn tick_past_the_movement() -> InstanceMessage {
        InstanceMessage::ApplyAnimations(PresentationTick {
            presentation_id: PresentationId::new(),
            vblank_time: Instant::now() + MOVEMENT_DURATION * 2,
        })
    }
}
