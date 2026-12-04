use std::mem;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result};
use log::{error, info};
use parking_lot::Mutex;
use tokio::sync::mpsc::WeakUnboundedSender;

use massive_applications::{InstanceMessage, ViewEvent};
use massive_geometry::{Color, PixelCamera, SizePx};
use massive_motion::Instant;
use massive_renderer::{AnimationFrame, RenderGeometry, RenderSubmission, RenderTarget};

use crate::platform;
use crate::window_renderer::{RenderThreadSubmission, RendererMessage, WindowRenderer};

#[derive(Debug)]
pub struct AsyncWindowRenderer {
    msg_sender: Sender<RendererMessage>,
    thread_handle: Option<JoinHandle<()>>,
    geometry: RenderGeometry,
    /// The camera the camera's animation heads for, as the latest submission that carried one
    /// said. The presented camera is in `geometry`.
    camera_target: PixelCamera,
    /// All current changes (taken out when the renderer processes Submit)
    ///
    /// This is not transferred together with Submit, so that renderer can pick it up as fast as
    /// possible. But it is meant as a "visual" transaction of one or more consistent frame changes.
    submission: Arc<Mutex<RenderThreadSubmission>>,
}

impl AsyncWindowRenderer {
    // Architecture: Camera in `geometry` does not feel to belong here. It already moved from the
    // Renderer to here.
    pub fn new(
        window_renderer: WindowRenderer,
        geometry: RenderGeometry,
        application_messages: WeakUnboundedSender<InstanceMessage>,
    ) -> Self {
        let view_projections = geometry.view_projections();
        let camera_target = *geometry.camera();
        let animation_frame =
            AnimationFrame::new(Instant::now(), geometry.camera(), &camera_target);

        let (msg_sender, msg_receiver) = mpsc::channel();

        // The RenderThreadSubmission is our connection to the renderer. The render thread empties
        // the submission as soon as it's rendering a frame. This way we can extend the
        // submission locally if the renderer is not fast enough to pick them up.
        let submission = Arc::new(Mutex::new(RenderThreadSubmission::new(
            view_projections,
            animation_frame,
        )));
        let renderer_submission = submission.clone();

        let thread_handle = thread::spawn(move || {
            platform::set_current_thread_user_interactive("render thread");
            match window_renderer.render_thread(
                msg_receiver,
                renderer_submission,
                application_messages,
            ) {
                Ok(()) => {
                    info!("Render loop ended because the sender disconnected");
                }
                Err(e) => {
                    error!("Render loop ended because of an error: {e:?}");
                }
            }
        });

        Self {
            msg_sender,
            thread_handle: Some(thread_handle),
            geometry,
            camera_target,
            submission,
        }
    }

    pub fn geometry(&self) -> &RenderGeometry {
        &self.geometry
    }

    pub fn resize_redraw(&mut self, rrr: impl Into<ResizeRedrawRequest>) -> Result<()> {
        let rrr = rrr.into();

        match rrr.mode {
            ResizeRedrawMode::Resize(wh) => self.resize_and_redraw(wh),
            ResizeRedrawMode::Redraw => {
                // Robustness: Do this only in fast pacing mode?
                //
                // Robustness: This does not seem necessary on macOS at all. The explicit redraw
                // requests seem to be sent only after a resize event, which we handle above. I've
                // tested sleep / minimizing, etc.
                self.post_msg(RendererMessage::Redraw)
            }
            ResizeRedrawMode::Occluded(occluded) => {
                self.post_msg(RendererMessage::SetSurfaceOccluded(occluded))?;
                // A window that becomes visible is drawn at once. Every frame requested before was
                // lost, including the first frame of a window that was not yet on screen, and the
                // pending submission waits for a redraw that nothing else sends.
                if !occluded {
                    self.post_msg(RendererMessage::Redraw)?;
                }
                Ok(())
            }
            ResizeRedrawMode::None => Ok(()),
        }
    }

    fn resize_and_redraw(&mut self, surface_size: SizePx) -> Result<()> {
        self.geometry.set_surface_size(surface_size);

        // Robustness: May defer the view projection update until the frame that is ensured to be
        // rendered after the Resize? This submission update could be picked up before the render
        // thread receives the Resize and the follow up redraw.
        self.submission.lock().view_projections = self.geometry.view_projections();
        self.post_msg(RendererMessage::Resize(surface_size))?;

        // We immediately issue a redraw after a resize. Usually, when a WindowEvent is used
        // to generate Resize / Redraw requests, another redraw will follow, but this takes
        // too long for resizing.
        //
        // Robustness: Do this only in fast pacing mode?
        self.post_msg(RendererMessage::Redraw)
    }

    pub fn set_background_color(&self, color: Option<Color>) -> Result<()> {
        self.post_msg(RendererMessage::SetBackgroundColor(color))
    }

    fn post_msg(&self, message: RendererMessage) -> Result<()> {
        self.msg_sender
            .send(message)
            .context("Sending renderer message")?;
        Ok(())
    }
}

impl Drop for AsyncWindowRenderer {
    fn drop(&mut self) {
        // Explicitly drop the sender first to close the channel
        // This will cause the receiving thread to exit
        mem::drop(mem::replace(&mut self.msg_sender, mpsc::channel().0));

        // Then join the thread to ensure clean shutdown
        if let Some(handle) = self.thread_handle.take()
            && let Err(e) = handle.join()
        {
            error!("Error joining AsyncWindowRenderer thread: {e:?}");
        }
    }
}

impl RenderTarget for AsyncWindowRenderer {
    fn render(&mut self, render_submission: RenderSubmission) -> Result<()> {
        // Push the changes _directly_ to the renderer which picks it up in the next redraw. This
        // may asynchronously overtake the subsequent redraw / resize requests if a previous one is
        // currently on its way.

        if let Some(camera_update) = render_submission.camera_update {
            self.geometry.set_camera(camera_update.presented);
            self.camera_target = camera_update.target;
        }

        let submission = RenderThreadSubmission {
            changes: render_submission.changes,
            pacing: render_submission.pacing,
            view_projections: self.geometry.view_projections(),
            animation_frame: AnimationFrame::new(
                render_submission.animation_time,
                self.geometry.camera(),
                &self.camera_target,
            ),
        };

        self.submission.lock().accumulate(submission);

        // Performance: We don't know exactly if shall submit also in Smooth mode here (because the
        // thread is driving). But we keep this for now, because we don't have the _effective_ frame
        // pacing available here I guess.

        self.post_msg(RendererMessage::Redraw)
    }
}

#[derive(Debug, Default)]
pub struct ResizeRedrawRequest {
    mode: ResizeRedrawMode,
}

/// Request to the renderer to resize and / or redraw.
#[derive(Debug, Default)]
pub enum ResizeRedrawMode {
    Resize(SizePx),
    Redraw,
    /// The window surface became occluded (or presentable again). macOS only.
    Occluded(bool),
    #[default]
    None,
}

impl From<&ViewEvent> for ResizeRedrawRequest {
    fn from(view_event: &ViewEvent) -> Self {
        let mode = match view_event {
            ViewEvent::Resized(size) => ResizeRedrawMode::Resize(*size),
            ViewEvent::RedrawRequested => ResizeRedrawMode::Redraw,
            ViewEvent::Occluded(occluded) => ResizeRedrawMode::Occluded(*occluded),
            _ => ResizeRedrawMode::None,
        };

        ResizeRedrawRequest { mode }
    }
}
