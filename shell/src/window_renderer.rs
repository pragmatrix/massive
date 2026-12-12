use std::mem;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
#[cfg(feature = "metrics")]
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use parking_lot::Mutex;
use tokio::sync::mpsc::WeakUnboundedSender;

use wgpu::{PresentMode, TextureFormat};
use winit::window::WindowId;

use massive_applications::{InstanceMessage, PresentationTick};
use massive_geometry::{Color, SizePx};
use massive_renderer::{CameraUpdate, PresentationMode, RenderPacing, Renderer, ViewProjections};
use massive_scene::{LifetimeStage, SceneChangeSet};
use massive_util::message_filter;

use crate::shell_window::ShellWindowShared;

const DEFAULT_MAXIMUM_FRAME_LATENCY: u32 = 1;
const FULLSCREEN_VSYNC_MAXIMUM_FRAME_LATENCY: u32 = 2;

pub struct WindowRenderer {
    window: Arc<ShellWindowShared>,
    /// Decides when the objects this window renders end. Every change of an object reaches the
    /// same window, so the stage sees all of its references (ADR 0040).
    lifetimes: LifetimeStage,
    renderer: Renderer,
    is_fullscreen: bool,
    current_pacing: RenderPacing,
    surface_occluded: bool,
    #[cfg(feature = "metrics")]
    oldest_change: Option<Instant>,
}

impl WindowRenderer {
    pub fn new(window: Arc<ShellWindowShared>, renderer: Renderer) -> Self {
        let is_fullscreen = window.is_fullscreen();
        Self {
            window,
            lifetimes: LifetimeStage::default(),
            renderer,
            is_fullscreen,
            current_pacing: RenderPacing::Fast,
            surface_occluded: false,
            #[cfg(feature = "metrics")]
            oldest_change: None,
        }
    }

    pub fn window_id(&self) -> WindowId {
        self.window.window_id()
    }

    /// The format chosen for the swapchain.
    pub fn surface_format(&self) -> TextureFormat {
        self.renderer.surface_config.format
    }

    // Surface size may not match the Window's size, for example if the window's size is 0,0.
    pub fn surface_size(&self) -> SizePx {
        self.renderer.surface_size()
    }

    /// Sets the background color for the next redraw.
    ///
    /// Does not request a redraw.
    pub fn set_background_color(&mut self, color: Option<Color>) {
        self.renderer.set_background_color(color);
    }
}

impl WindowRenderer {
    // Detail: The render loop will only end regularly if the channel that sends renderer messages
    // is closed.
    pub(crate) fn render_thread(
        mut self,
        msg_receiver: mpsc::Receiver<RendererMessage>,
        submission: Arc<Mutex<RenderThreadSubmission>>,
        application_messages: WeakUnboundedSender<InstanceMessage>,
    ) -> Result<()> {
        let mut messages = Vec::new();

        loop {
            // Detail: Because the previous event may take some time to process, there might be some
            // additional messages pending, but we don't pull them to avoid getting into a situation
            // in smooth rendering that we are never rendering.
            if messages.is_empty() {
                // Detail: In all states we block until there is something to do before processing
                // any message; the match below decides the work and whether to block on events.
                // Matched on the two flags:
                // - occluded: rendering is impossible (acquire fails with Occluded), but pending
                //   scene changes are applied so the submission buffer drains continuously.
                //   Applying touches CPU state only. The GPU preparation of the changes waits for
                //   the next rendered frame (see `Renderer::apply_changes`). Cheap: only runs when
                //   the application produced changes; otherwise park. Any new submission message
                //   wakes us.
                // - vblank-driven (Smooth pacing or fullscreen): render a frame. It must not
                //   additionally block on events when the pacing just flipped to Smooth (the
                //   `ApplyAnimations` handshake is only sent by the next frame, which sees the
                //   updated pacing); the re-entered render_frame blocks at the next VSync.
                //   Otherwise park on events.
                // - fast pacing: nothing to render, park on events.
                let wait = match (self.surface_occluded, self.renderer.is_vblank_driven()) {
                    (true, _) => {
                        self.apply_submission_while_occluded(&submission)?;
                        true
                    }
                    (false, true) => {
                        let _ = self.render_frame(&application_messages, &submission)?;
                        self.current_pacing != RenderPacing::Smooth
                    }
                    (false, false) => true,
                };
                if wait && wait_for_events(&msg_receiver, &mut messages) != FlowControl::Continue {
                    return Ok(());
                }
            }

            // Pull _all_ events so that we can coalesce them.
            if retrieve_pending_events(&msg_receiver, &mut messages) != FlowControl::Continue {
                return Ok(());
            };
            messages = message_filter::keep_last_per_variant(messages, |_| true);

            if messages.is_empty() {
                continue;
            }
            // Detail: There should be at most 4 events in there because of keep_last_per_variant?
            match messages.remove(0) {
                RendererMessage::Resize(new_size) => {
                    // Optimization: If we resize and change present mode the same time, we would only need to reconfigure
                    // the surface once. Renderer might even reconfigure lazily.
                    self.resize(new_size);
                }
                RendererMessage::Redraw => {
                    // In smooth mode, we ignore explicit redraw requests.
                    //
                    // The present mode is read at this point, because the frame rendered above may
                    // have switched the pacing from Smooth to Fast. A `Redraw` judged by the mode
                    // from before that frame is dropped, and the submission it announced then
                    // waits for a frame that nothing else requests.
                    if !self.renderer.is_vblank_driven() {
                        let _ = self.render_frame(&application_messages, &submission)?;
                    } else {
                        // Architecture: Well, what to do with all the Redraw requests in smooth
                        // rendering mode? Currently the problem is that we don't even know when to send
                        // them from the AsyncWindowRenderer. We could look into RenderThreadSubmission
                        // for that, but is this really the right way?

                        // Currently, it does feel better to have every Redraw handled, because we don't
                        // want to end up in a rare situation where the last frame of animation isn't
                        // rendered.
                    }
                }
                RendererMessage::SetBackgroundColor(color) => {
                    self.set_background_color(color);
                }
                RendererMessage::SetSurfaceOccluded(occluded) => {
                    self.surface_occluded = occluded;
                }
            }
        }
    }

    // Detail: This always produces a new frame. Even if there are no changes.
    // Detail: When the surface is occluded, no texture can be acquired and no frame is produced
    // (`NoSurface`).
    fn render_frame(
        &mut self,
        apply_animations_to: &WeakUnboundedSender<InstanceMessage>,
        submission: &Arc<Mutex<RenderThreadSubmission>>,
    ) -> Result<FrameOutcome> {
        // Detail: In VSync presentation mode, this blocks until the next VSync beginning
        // with the second frame after that. Therefore we apply scene changes afterwards.
        // This improves time of first change to render time considerably.
        let Some(texture) = self
            .renderer
            .get_current_texture()
            .context("get_current_texture")?
        else {
            return Ok(FrameOutcome::NoSurface);
        };

        // Detail: The vblank time is taken right after the surface texture was acquired (which
        // blocks until the vblank in VSync mode), so animation time does not depend on how long the
        // application needs to receive the tick.
        let vblank_time = massive_motion::Instant::now();

        // Detail: Presentation timestamps are only sent when the presentation is currently in
        // animation mode (smooth pacing).
        //
        // Note that PresentationMode is _not_ a decider for this. We don't want to send out
        // ApplyAnimations when we are in full screen and nothing is animating, but we are rendering
        // in VBlank mode.
        if self.current_pacing == RenderPacing::Smooth {
            let sender = apply_animations_to
                .upgrade()
                .ok_or(anyhow!("Failed to dispatch apply animations (no receiver for application events anymore, application vanished)"))?;

            sender.send(InstanceMessage::ApplyAnimations(PresentationTick {
                presentation_id: self.window.presentation_id(),
                vblank_time,
            }))?;
        }

        let submission = submission.lock().take();

        // Apply scene changes after we retrieved the texture (because retrieving the texture may
        // take time, we want to wait until the last moment before pulling changes), even though the
        // time between retrieving the texture and final rendering takes longer. This reduces lag
        // noticeably (for example in the logs example while smooth rendering).
        self.apply_scene_changes(
            submission.changes,
            submission.animation_time,
            submission.camera,
        )?;

        self.render_and_present(&submission.view_projections, texture)?;

        // Update pacing now

        // Detail: Switching from NoVSync to VSync takes ~200 microseconds,
        // from VSync to NoVSync around ~2.7 milliseconds (measured in the logs example --release).

        // Robustness: Does this wait for the frame to be rendered, or is it lost? If so, should do this
        // before acquiring the surface texture?
        self.apply_submission_presentation_mode(submission.pacing);

        Ok(FrameOutcome::Rendered)
    }

    fn resize(&mut self, new_size: SizePx) {
        // Detail: Resize is not sent while transitioning into fullscreen or out of it, only one
        // time at the end on macOS.
        self.is_fullscreen = self.window.is_fullscreen();
        let presentation_mode =
            Self::presentation_mode_for(self.current_pacing, self.is_fullscreen);
        self.renderer
            .apply_surface_configuration(new_size, presentation_mode)
    }

    fn apply_submission_presentation_mode(&mut self, pacing: RenderPacing) {
        let effective_presentation = Self::presentation_mode_for(pacing, self.is_fullscreen);
        self.renderer.set_presentation_mode(effective_presentation);
        self.current_pacing = pacing;
    }

    fn presentation_mode_for(pacing: RenderPacing, is_fullscreen: bool) -> PresentationMode {
        let present_mode = if is_fullscreen {
            PresentMode::AutoVsync
        } else {
            match pacing {
                RenderPacing::Fast => PresentMode::AutoNoVsync,
                RenderPacing::Smooth => PresentMode::AutoVsync,
            }
        };
        let maximum_frame_latency = if is_fullscreen && present_mode == PresentMode::AutoVsync {
            FULLSCREEN_VSYNC_MAXIMUM_FRAME_LATENCY
        } else {
            DEFAULT_MAXIMUM_FRAME_LATENCY
        };

        PresentationMode::new(present_mode, maximum_frame_latency)
    }

    /// Drain and apply the pending submission while occluded (no frame is produced).
    /// Does nothing when the application produced no changes since the last take.
    fn apply_submission_while_occluded(
        &mut self,
        submission: &Arc<Mutex<RenderThreadSubmission>>,
    ) -> Result<()> {
        let submission = submission.lock().take();
        if submission.changes.is_empty() {
            return Ok(());
        }
        self.apply_scene_changes(
            submission.changes,
            submission.animation_time,
            submission.camera,
        )?;
        // Detail: Keep the pacing state current even though no frame is rendered; otherwise the
        // first frame after un-occlusion would still run with the stale pacing and send the
        // `ApplyAnimations` handshake one frame late.
        self.apply_submission_presentation_mode(submission.pacing);
        Ok(())
    }

    /// Apply the scene changes and advance the structural animations to `animation_time` under
    /// `camera`.
    ///
    /// Runs even without changes, so that animations keep moving on every frame (ADR 0050).
    fn apply_scene_changes(
        &mut self,
        changes: SceneChangeSet,
        animation_time: massive_motion::Instant,
        camera: CameraUpdate,
    ) -> Result<()> {
        #[cfg(feature = "metrics")]
        let time_of_oldest_change = changes.time_of_oldest_change();

        let changes = if changes.is_empty() {
            Vec::new()
        } else {
            #[cfg(feature = "metrics")]
            {
                self.oldest_change = time_of_oldest_change;
            }
            self.lifetimes.resolve(changes.release())
        };
        self.renderer.apply_changes(changes, animation_time, camera)
    }

    fn render_and_present(
        &mut self,
        view_projections: &ViewProjections,
        texture: wgpu::SurfaceTexture,
    ) -> Result<()> {
        self.renderer
            .render_and_present(view_projections, texture)?;

        #[cfg(feature = "metrics")]
        if let Some(oldest_change) = self.oldest_change {
            {
                let max_time_to_render = Instant::now() - oldest_change;

                metrics::histogram!("massive_window_max_time_to_render")
                    .record(max_time_to_render.as_secs_f64());
            }
            self.oldest_change = None;
        }
        Ok(())
    }
}

/// Wait until events are available. Blocks if none available.
fn wait_for_events(
    msg_receiver: &mpsc::Receiver<RendererMessage>,
    events: &mut Vec<RendererMessage>,
) -> FlowControl {
    if !events.is_empty() {
        return FlowControl::Continue;
    }

    let msg = match msg_receiver.recv() {
        Ok(msg) => msg,
        Err(_) => return FlowControl::Disconnected,
    };

    events.push(msg);
    FlowControl::Continue
}

/// Retrieve all pending events. Non blocking. Ignores when the channel gets closed.
fn retrieve_pending_events(
    msg_receiver: &mpsc::Receiver<RendererMessage>,
    events: &mut Vec<RendererMessage>,
) -> FlowControl {
    loop {
        match msg_receiver.try_recv() {
            Ok(event) => {
                events.push(event);
            }
            Err(TryRecvError::Disconnected) => return FlowControl::Disconnected,
            Err(TryRecvError::Empty) => return FlowControl::Continue,
        }
    }
}

#[derive(Debug)]
pub enum RendererMessage {
    Resize(SizePx),
    Redraw,
    SetBackgroundColor(Option<Color>),
    /// macOS only: The window's occlusion state changed (`WindowEvent::Occluded`). While the
    /// surface is occluded, frames cannot be presented and texture acquisition does not block.
    SetSurfaceOccluded(bool),
    // Protocol: When adding a new RenderMessage, consider message_filter::keep_last_per_variant().
}

/// An extended accumulable submission structure that contains everything the renderer needs to know.
#[derive(Debug)]
pub struct RenderThreadSubmission {
    pub changes: SceneChangeSet,
    pub pacing: RenderPacing,
    pub view_projections: ViewProjections,
    /// The animation time the structural animations are evaluated at.
    pub animation_time: massive_motion::Instant,
    /// The camera views the structural animations are evaluated under. The perspective in
    /// `view_projections` hides the camera's view transform, so it travels separately (ADR 0050).
    pub camera: CameraUpdate,
}

impl RenderThreadSubmission {
    pub fn new(
        view_projections: ViewProjections,
        animation_time: massive_motion::Instant,
        camera: CameraUpdate,
    ) -> Self {
        Self {
            changes: SceneChangeSet::default(),
            view_projections,
            pacing: RenderPacing::Fast,
            animation_time,
            camera,
        }
    }

    pub fn take(&mut self) -> Self {
        Self {
            changes: mem::take(&mut self.changes),
            pacing: self.pacing,
            view_projections: self.view_projections,
            animation_time: self.animation_time,
            camera: self.camera,
        }
    }

    /// Merge the next submission into this one. Its changes add to the pending ones, and it
    /// replaces everything else, so the newest camera and animation time win.
    pub fn accumulate(&mut self, next_submission: Self) {
        self.changes.accumulate(next_submission.changes);
        self.pacing = next_submission.pacing;
        self.view_projections = next_submission.view_projections;
        self.animation_time = next_submission.animation_time;
        self.camera = next_submission.camera;
    }
}

#[must_use]
#[derive(Debug, PartialEq, Eq)]
enum FlowControl {
    Continue,
    Disconnected,
}

/// Whether a frame was rendered, or skipped because no surface texture could be acquired.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
enum FrameOutcome {
    /// A frame was acquired and presented.
    Rendered,
    /// Surface texture could not be acquired (occluded/timeout); no work was done.
    NoSurface,
}
