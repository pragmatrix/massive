use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use derive_more::Constructor;
use log::{error, info};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant as TokioInstant, sleep_until};
use uuid::Uuid;

use massive_applications::{
    CreationMode, Frame, InstanceContext, InstanceEnvironment, InstanceEvent, InstanceId,
    InstanceMessage, InstanceOutput, InstanceSubmission, ViewEvent, begin_frame,
};
use massive_input::EventManager;
use massive_protocol::desktop_socket_path;
use massive_renderer::RenderPacing;
use massive_shell::{AsyncWindowRenderer, InstanceWindows, ShellWindow};

use crate::DesktopEnvironment;
use crate::desktop_system::change::{Changes, DesktopChange, DesktopSystemEffect};
use crate::desktop_system::{
    DesktopCommand, DesktopSystem, FocusIntent, Planned, StartInstance, TransactionEffectsMode,
};
use crate::instance_manager::{InstanceEnd, InstanceManager};
use crate::instance_presenter::{
    InstanceKind, InstanceRoot, InstanceTitleBarMetrics, instance_extent,
};
use crate::policy::colors;
use crate::policy::constants::lifecycle;
use crate::projects::persistence::{self, ConfigurationPersistence};
use crate::projects::{RuntimeConfiguration, to_commands};
use crate::tools::{IssuedCommand, ToolHost, ToolRequest};
use crate::window_state::WindowPresentationState;
use crate::window_state::WindowState;

#[derive(Debug)]
pub struct Desktop {
    window: ShellWindow,
    window_presentation_state: WindowPresentationState,

    renderer: AsyncWindowRenderer,
    system: DesktopSystem,
    /// Persists configuration changes after a transaction (ADR 0013).
    /// Setup replays the parsed configuration without persisting it.
    configuration_persistence: ConfigurationPersistence,

    event_manager: EventManager<ViewEvent>,

    instance_manager: InstanceManager,
    instance_outputs: UnboundedReceiver<(InstanceId, InstanceOutput)>,
    /// The desktop's own context as the shell's instance.
    context: InstanceContext,

    /// Serves tool connections on the desktop socket (ADR 0036).
    tool_host: ToolHost,
}

#[derive(Debug)]
enum DesktopEvent {
    InstanceEvents(Vec<InstanceEvent<Infallible>>),
    InstanceOutput(InstanceId, InstanceOutput),
    InstanceEnded(InstanceEnd),
    ToolRequest(ToolRequest),
}

impl Desktop {
    pub async fn new(env: DesktopEnvironment, context: InstanceContext) -> Result<Self> {
        // Load configuration

        let (configuration_persistence, configuration) = load_configuration(&env)?;
        let boot_launcher = configuration
            .boot_launcher()
            .expect("the configuration load gives a launcher-less configuration one");
        // The primary instance runs before any command, so it gets the boot launcher's
        // parameters here, as a launcher passes them to every primary instance it starts.
        let boot_parameters = configuration[boot_launcher].params.clone();

        // The desktop task's change queue: installed by the shell's task context for an instance
        // that draws its own windows (ADR 0008). Presenters submit their handles through the
        // ambient accessors.

        let (outputs_tx, mut outputs_rx) = unbounded_channel();
        let socket_path = desktop_socket_path(&projects_dir(&env)?);
        let environment = InstanceEnvironment::new(
            outputs_tx,
            context.primary_monitor_scale_factor(),
            Some(socket_path.clone()),
        );
        let mut instance_manager = InstanceManager::new(environment);

        // We need to use ViewEvent early on, because the `EventRouter` isn't able to convert events.
        let event_manager = EventManager::<ViewEvent>::default();

        // Start one instance of the first registered application
        let primary_application = env
            .applications
            .get_named(&env.primary_application)
            .expect("No primary application");

        let (primary_root, primary_view_parent) = InstanceRoot::new();
        let primary_instance = Uuid::new_v4().into();
        instance_manager.spawn(
            primary_instance,
            primary_application,
            CreationMode::New(boot_parameters.clone()),
            primary_view_parent,
        )?;

        // First wait for the initial submission so the window can match the primary view.
        let Some((initial_instance, initial_output)) = outputs_rx.recv().await else {
            bail!("Did not receive the initial submission from the application");
        };
        let InstanceOutput::Submission(initial_submission) = initial_output else {
            unreachable!("no tool call reaches an instance before the desktop runs");
        };

        let primary_instance = initial_instance;
        let creation_info = match initial_submission.primary_view_creation_info()? {
            Some(info) => info,
            None => {
                // The instance ended before creating a primary view; surface its error.
                let InstanceEnd {
                    result,
                    final_changes,
                    ..
                } = instance_manager.join_next().await?;
                // The desktop fails to start, so nothing renders these.
                drop(final_changes.release());
                result.context("Instance failed during startup")?;
                bail!("Initial submission did not create a primary view");
            }
        };

        // Currently we can't target views directly, the focus system is targeting only instances
        // and their primary view.
        let default_size = creation_info.size();

        let title_bar_metrics =
            InstanceTitleBarMetrics::from_scale_factor(context.primary_monitor_scale_factor());
        let window = context
            .new_window(instance_extent(default_size, title_bar_metrics.height))
            .await?;
        let mut renderer = window
            .renderer()
            .with_shapes()
            .with_text()
            .with_images()
            .with_background_color(colors::desktop::BACKGROUND)
            .build()
            .await?;

        // Initial setup

        // The boot commands derive from the aggregate while it is still owned
        // here; `DesktopSystem::new` then takes it over, so the live model's
        // placements come from this same instance the commands were read from.
        let configuration_commands = to_commands(&configuration);

        let mut system = DesktopSystem::new(env, default_size, title_bar_metrics, configuration)?;

        // The session boots into the startup launcher the configuration names. The
        // load gives a launcher-less configuration one, and the fallback derived
        // here is the first launcher of the loaded aggregate before any command
        // replays.
        let primary_instance_command = StartInstance {
            launcher: boot_launcher,
            instance: primary_instance,
            root: Some(primary_root),
            parameters: boot_parameters,
            kind: InstanceKind::Primary,
            focus: FocusIntent::Follow,
        }
        .into();

        let initial_submission_changes: Changes =
            DesktopChange::IntegrateInstanceSubmission(primary_instance, initial_submission).into();

        let mut changes = Changes::Empty;
        for command in configuration_commands {
            changes += system.plan(command.into())?;
        }
        changes += system.plan(primary_instance_command)?;
        let frame = begin_frame();
        system.transact(
            changes + initial_submission_changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;
        let mut presentation_state = WindowPresentationState::default();
        finalize_desktop_frame(
            &mut system,
            frame,
            &window,
            &mut presentation_state,
            &mut renderer,
        )?;

        let tool_host = ToolHost::listen(socket_path)?;

        let desktop = Self {
            window,
            window_presentation_state: presentation_state,
            renderer,
            system,
            configuration_persistence,
            event_manager,
            instance_manager,
            instance_outputs: outputs_rx,
            context,
            tool_host,
        };
        Ok(desktop)
    }

    pub async fn run(&mut self) -> Result<()> {
        // A close request hands active rendering over to the bounded drain below.
        self.run_active().await?;
        self.run_shutdown().await
    }

    async fn run_active(&mut self) -> Result<()> {
        while !self.instance_manager.is_empty() {
            let event = tokio::select! {
                Some((instance_id, output)) = self.instance_outputs.recv() => {
                    DesktopEvent::InstanceOutput(instance_id, output)
                }

                events = self.context.wait_for_events::<Infallible>() => {
                    DesktopEvent::InstanceEvents(events?)
                }

                end = self.instance_manager.join_next() => {
                    DesktopEvent::InstanceEnded(end?)
                }

                Some(request) = self.tool_host.next_request() => {
                    DesktopEvent::ToolRequest(request)
                }
            };

            let mut frame = begin_frame();
            // Planning and the transaction decide fullscreen requests from the window's live
            // state.
            self.system
                .record_window_fullscreen(self.window.is_fullscreen());

            match event {
                DesktopEvent::InstanceEvents(events) => {
                    for event in events {
                        match event {
                            InstanceEvent::FullscreenRequested => {
                                let changes = self.system.plan(DesktopCommand::ToggleFullScreen)?;
                                self.transact_and_persist(changes)?;
                            }
                            InstanceEvent::View(_, ViewEvent::CloseRequested) => {
                                return Ok(());
                            }
                            InstanceEvent::View(_, view_event) => {
                                let mut desktop_changes = Changes::default();

                                if let ViewEvent::Resized(size_px) = &view_event {
                                    // For some reason this does not match.
                                    // `debug_assert_eq!(self.window.inner_size(), *size_px);`
                                    // The system ignores resize events that match its current state.
                                    desktop_changes <<= DesktopChange::WindowResized(
                                        WindowState::new(*size_px, self.window.is_fullscreen()),
                                    );
                                }

                                if let Some(input_event) = self
                                    .event_manager
                                    .add_event(view_event.clone(), Instant::now())
                                {
                                    desktop_changes += self.system.process_input_event(
                                        &input_event,
                                        self.renderer.geometry(),
                                    )?;
                                }

                                self.transact_and_persist(desktop_changes)?;

                                // This is completely weird here. We need a better solution for resize_redraw().
                                self.renderer.resize_redraw(&view_event)?;
                            }
                            InstanceEvent::ApplyAnimations(tick) => {
                                frame.upgrade_to_apply_animations_cycle(tick.vblank_time);
                                let animating_instances =
                                    self.system.animating_instances().collect::<Vec<_>>();
                                for instance in animating_instances {
                                    _ = self.instance_manager.send_event(
                                        instance,
                                        InstanceMessage::ApplyAnimations(tick),
                                    );
                                }
                            }
                            InstanceEvent::Shutdown(_) => {
                                // Robustness: Clarify if and when this happens.
                                info!("Desktop shutdown request received");
                                return Ok(());
                            }
                            InstanceEvent::Tool(_) => {
                                unreachable!("the shell never calls tools");
                            }
                            InstanceEvent::Custom(event) => match event {},
                        }
                    }
                }
                DesktopEvent::InstanceOutput(instance, output) => {
                    self.integrate_instance_output(instance, output)?;
                }
                DesktopEvent::InstanceEnded(end) => {
                    self.handle_instance_ended(end)?;
                }
                DesktopEvent::ToolRequest(request) => self.answer_tool_request(request)?,
            }

            finalize_desktop_frame(
                &mut self.system,
                frame,
                &self.window,
                &mut self.window_presentation_state,
                &mut self.renderer,
            )?;
        }
        Ok(())
    }

    async fn run_shutdown(&mut self) -> Result<()> {
        let instance_count = self.instance_manager.len();
        if instance_count == 0 {
            return Ok(());
        }

        self.instance_manager.request_shutdown_all()?;
        let shutdown_deadline = TokioInstant::now() + lifecycle::SHUTDOWN_TIMEOUT;
        info!("Graceful shutdown started for {instance_count} instances");

        while !self.instance_manager.is_empty() {
            let event = tokio::select! {
                _ = sleep_until(shutdown_deadline) => {
                    let unfinished = self.instance_manager.instance_ids().collect::<Vec<_>>();
                    error!("Shutdown deadline expired: unfinished instances {unfinished:?}");
                    bail!("Shutdown deadline expired");
                }
                Some((instance_id, output)) = self.instance_outputs.recv() => {
                    DesktopEvent::InstanceOutput(instance_id, output)
                }
                end = self.instance_manager.join_next() => {
                    DesktopEvent::InstanceEnded(end?)
                }
            };

            let frame = begin_frame();
            match event {
                DesktopEvent::InstanceOutput(instance, output) => {
                    self.integrate_instance_output(instance, output)?;
                }
                DesktopEvent::InstanceEnded(end) => {
                    self.handle_instance_ended(end)?;
                }
                DesktopEvent::InstanceEvents(_) | DesktopEvent::ToolRequest(_) => unreachable!(),
            }

            finalize_desktop_frame(
                &mut self.system,
                frame,
                &self.window,
                &mut self.window_presentation_state,
                &mut self.renderer,
            )?;
        }
        Ok(())
    }

    /// Integrates an instance's end: when it is still presented, the end acts
    /// as if the user stopped it; its pending submissions drain in this frame
    /// before the desktop may consider itself finished.
    fn handle_instance_ended(
        &mut self,
        InstanceEnd {
            instance: instance_id,
            result: instance_result,
            final_changes,
        }: InstanceEnd,
    ) -> Result<()> {
        info!(
            "Instance ended (outputs pending: {}): {instance_id:?}",
            self.instance_outputs.len()
        );

        if self.system.is_present(&instance_id) {
            // Did it end on its own? -> Act as if the user ended it.
            // Robustness: This should probably handled differently.
            let changes = self
                .system
                .plan(DesktopCommand::StopInstance(instance_id))?;
            self.transact_and_persist(changes)?;
        }

        // Feature: Display the error to the user?
        if let Err(e) = instance_result {
            log::warn!("Instance returned error: {e}");
        }

        // Drain final outputs into this frame before deciding that the desktop is finished.
        while let Ok((instance, output)) = self.instance_outputs.try_recv() {
            self.integrate_instance_output(instance, output)?;
        }
        // Last, what the instance's task changed after its final submission, such as the release
        // of its view parent (ADR 0040). The instance is gone, so it no longer animates.
        self.integrate_instance_output(
            instance_id,
            InstanceOutput::Submission(InstanceSubmission::new(
                final_changes,
                RenderPacing::default(),
            )),
        )?;
        self.tool_host.instance_ended(instance_id);

        Ok(())
    }

    /// Integrates a submission into the desktop, or hands a tool call's answer to the tool host.
    fn integrate_instance_output(
        &mut self,
        instance: InstanceId,
        output: InstanceOutput,
    ) -> Result<()> {
        match output {
            InstanceOutput::Submission(submission) => self.transact_and_persist(
                DesktopChange::IntegrateInstanceSubmission(instance, submission),
            ),
            InstanceOutput::ToolResult { call_id, outcome } => {
                self.tool_host.tool_result(instance, call_id, outcome);
                Ok(())
            }
        }
    }

    /// Answers a tool connection's request (ADR 0036). A command that a tool call issues is carried
    /// out like a key press, and the call is answered once it is, or with the planner's refusal.
    fn answer_tool_request(&mut self, request: ToolRequest) -> Result<()> {
        let Some(IssuedCommand { command, done }) =
            self.tool_host
                .answer(request, &self.system, &self.instance_manager)
        else {
            return Ok(());
        };
        match self.system.plan_or_refuse(command)? {
            Planned::Changes(changes) => {
                self.transact_and_persist(changes)?;
                done.answer();
            }
            Planned::Refused(refusal) => done.refuse(refusal),
        }
        Ok(())
    }

    /// Transacts the changes, and persists the aggregate when they applied a
    /// configuration change (ADR 0013).
    fn transact_and_persist(&mut self, changes: impl Into<Changes>) -> Result<()> {
        let output = self
            .system
            .transact(changes, &mut self.instance_manager, None)?;
        for effect in output.effects {
            match effect {
                DesktopSystemEffect::SetWindowFullScreen(full_screen) => {
                    if self.window.is_fullscreen() != full_screen {
                        self.window.toggle_fullscreen()?;
                    }
                }
                DesktopSystemEffect::PersistConfiguration => self
                    .configuration_persistence
                    .persist(self.system.configuration()),
                DesktopSystemEffect::McpRootsChanged(changed) => self
                    .tool_host
                    .mcp_roots_changed(&changed, &self.instance_manager),
            }
        }
        Ok(())
    }
}

/// Loads the desktop configuration from the projects directory.
///
/// A missing configuration file means "start fresh": the built-in default
/// configuration is written first, so every later change has a file to be persisted
/// to. Any other file error fails and aborts desktop startup.
fn load_configuration(
    env: &DesktopEnvironment,
) -> Result<(ConfigurationPersistence, RuntimeConfiguration)> {
    let projects_dir = projects_dir(env)?;
    let configuration_path = projects_dir.join(persistence::CONFIG_FILE_NAME);
    if !configuration_path.exists() {
        log::info!(
            "No configuration at {}, writing the default configuration",
            configuration_path.display()
        );
        persistence::write_default_config(&configuration_path)?;
    }
    let text = fs::read_to_string(&configuration_path)
        .with_context(|| format!("reading {}", configuration_path.display()))?;
    let configuration = persistence::parse_configuration(&configuration_path, &text)?;
    Ok((
        ConfigurationPersistence::new(&configuration_path),
        configuration,
    ))
}

/// Push everything out.
///
/// Update the camera, pacing, submit the frame, and update the window presentation.
fn finalize_desktop_frame(
    system: &mut DesktopSystem,
    frame: Frame,
    window: &ShellWindow,
    presentation_state: &mut WindowPresentationState,
    renderer: &mut AsyncWindowRenderer,
) -> Result<()> {
    let window_context = WindowContext::new(window, presentation_state, renderer);

    // The camera is presented at the cycle's animation time, so it is read before the submission
    // ends the cycle. The renderer evaluates the structural animations at the same time (ADR 0050).
    let camera_update = system.present_camera();
    let mut submission = frame.render_submission().with_camera_update(camera_update);
    // If any instance runs on smooth pacing, we need to, too.
    if system.effective_pacing() == RenderPacing::Smooth {
        submission = submission.with_pacing(RenderPacing::Smooth);
    }
    submission.submit_to(window_context.renderer)?;

    window_context.presentation_state.sync(
        system.window_presentation_state(window_context.renderer.geometry().surface_size())?,
        window_context.window,
    );
    Ok(())
}

#[derive(Debug, Constructor)]
struct WindowContext<'a> {
    window: &'a ShellWindow,
    presentation_state: &'a mut WindowPresentationState,
    renderer: &'a mut AsyncWindowRenderer,
}

/// The projects directory, usually `~/.massive`, which holds the configuration and the desktop
/// socket's run directory.
fn projects_dir(env: &DesktopEnvironment) -> Result<PathBuf> {
    env.projects_dir()
        .context("Could not resolve the projects directory (no home directory?)")
}
