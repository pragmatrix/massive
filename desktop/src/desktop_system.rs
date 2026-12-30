//! The Desktop as an event sourced user interface system.
//!
//! The decision to use event sourcing stems from the fact that we want to run everything as
//! incrementally as possible, because we want to add projects, etc.
//!
//! The goal here is to remove as much as possible from the specific instances into separate systems
//! and aggregates that are event driven.

mod camera_presentation;
pub mod change;
mod command_dispatch;
mod commands;
mod configuration_planning;
mod desired_camera;
mod effect_handling;
mod effects;
mod event_forwarding;
mod focus_input;
mod fullscreen;
mod grouping;
mod key_delivery;
mod keyboard_focus;
mod keyboard_shortcuts;
mod mcp_indicator;
mod navigation;
mod presentation;
mod selection;
#[cfg(test)]
mod system_tests;
mod target;
mod topology;
mod window_presentation;

use std::collections::VecDeque;

use anyhow::Result;
use derive_more::Debug;
use log::warn;

use massive_applications::InstanceId;
use massive_applications::task_context::{self, SnapScope};
use massive_controls::layouter::SlotsInput;
use massive_controls::{EventRouter, Resizes, current_layout};
use massive_geometry::{PixelCamera, SizePx};
use massive_instances::{InstanceManager, ViewPath, ViewWindowState};
use massive_renderer::RenderPacing;
use massive_util::CollectingVec;

use camera_presentation::{CameraPresentation, CameraPresentationMode};
use change::{Changes, DesktopChange, DesktopSystemEffect};
use effects::DesktopEffect;
use keyboard_focus::KeyboardFocus;
use navigation::NavigationState;
use selection::Selection;
pub use topology::DesktopTopology;

pub use commands::{
    ConfigurationCommand, DesktopCommand, FocusIntent, InstanceOrigin, RunningInstances,
    SelectionOperation, StartInstance,
};
pub use configuration_planning::{Planned, Refusal};
pub use fullscreen::view_size;
pub use key_delivery::KeyHandler;
pub use keyboard_focus::InputFocus;
pub use keyboard_shortcuts::Shortcut;
pub use massive_applications::SlotShift;
pub use massive_controls::KeyInput;
pub use massive_input::Direction;
pub use mcp_indicator::{McpActivation, project_header_text};
pub use target::DesktopTarget;

use crate::DesktopEnvironment;
use crate::controls::{
    DesktopControl, InstanceControl, InstanceOperations, InstanceTitleBarMetrics, LauncherControl,
    ProjectControl, ProjectParts, instance_extent,
};
use crate::instance_store::{InstanceKind, InstanceStore};
use crate::policy::constants::pointer_feedback;
use crate::projects::{LaunchProfileId, ProjectId, RuntimeConfiguration, SharedColumnCounts};
use crate::window_state::WindowState;

pub type Commands = CollectingVec<DesktopCommand>;

/// What the camera frames, relative to the keyboard-focused target and the project whose matrix
/// holds its slot (ADR 0018). Ordered from the outermost to the innermost frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ZoomLevel {
    /// The project whose matrix holds the focused target's slot.
    Project,
    /// The matrix row of the focused target's slot.
    Row,
    /// The focused target's slot.
    Slot,
    /// The focused target itself.
    #[default]
    Focus,
}

impl ZoomLevel {
    /// The next inner level, `None` at `Focus`.
    pub fn zoom_in(self, instance_target: bool) -> Option<Self> {
        match self.normalized(instance_target) {
            ZoomLevel::Project => Some(ZoomLevel::Row),
            ZoomLevel::Row if instance_target => Some(ZoomLevel::Slot),
            ZoomLevel::Row | ZoomLevel::Slot => Some(ZoomLevel::Focus),
            ZoomLevel::Focus => None,
        }
    }

    /// The next outer level, `None` at `Project`.
    pub fn zoom_out(self, instance_target: bool) -> Option<Self> {
        match self.normalized(instance_target) {
            ZoomLevel::Focus if instance_target => Some(ZoomLevel::Slot),
            ZoomLevel::Focus | ZoomLevel::Slot => Some(ZoomLevel::Row),
            ZoomLevel::Row => Some(ZoomLevel::Project),
            ZoomLevel::Project => None,
        }
    }

    /// On a target that is not an instance, `Slot` frames the same rect as `Focus` and reads as
    /// `Focus`.
    pub fn normalized(self, instance_target: bool) -> Self {
        match self {
            ZoomLevel::Slot if !instance_target => ZoomLevel::Focus,
            level => level,
        }
    }
}

/// What the effects of a transaction read about it, and the snap scope of a transaction that does
/// not animate. `transact` fixes it before the first change, because a movement decides when it is
/// modified whether it animates (ADR 0052).
#[derive(Debug)]
struct TransactionContext {
    effects_mode: TransactionEffectsMode,
    /// The snap scope that stays open for the whole transaction, so that its layout run and every
    /// movement it modifies show at once. `None` when the transaction animates.
    presentation_snap: Option<SnapScope>,
}

impl TransactionContext {
    /// Creates the context of a transaction and decides whether the transaction animates.
    ///
    /// It does not when its effects mode permits no animation, or when it resizes the window,
    /// because each resize step would otherwise restart an animation toward a size the next step
    /// already replaces.
    ///
    /// A transaction that does not animate snaps the locations and movements it sets, so they
    /// allocate no animation time (`a_window_resize_allocates_no_animation_time`). Animations it
    /// does not set keep running (`a_window_resize_leaves_a_fade_it_does_not_set_running`).
    fn new(effects_mode: TransactionEffectsMode, resizes_window: bool) -> Self {
        let animates = effects_mode.permit_animations() && !resizes_window;
        Self {
            effects_mode,
            presentation_snap: (!animates).then(task_context::snap_scope),
        }
    }

    /// How the camera presents a changed desired view. A resize snaps it in a normal transaction,
    /// because fullscreen transitions expose intermediate sizes, and animating toward them makes
    /// the camera visibly leave the focused content.
    fn camera_mode(&self) -> CameraPresentationMode {
        if self.presentation_snap.is_some() && self.effects_mode == TransactionEffectsMode::Normal {
            CameraPresentationMode::Snap
        } else {
            self.effects_mode.camera_presentation_mode()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardFocusReason {
    InputTransition,
    StopInstanceReplacement,
    PresentInstance,
    Navigate,
    PromotePrimaryView,
    /// Zooming moved focus across a project boundary (ADR 0018), or Esc escaped an instance or a
    /// project by one level (ADR 0031).
    Zoom,
    /// Newly added slot content takes the focus, so the user continues where it appeared.
    AddSlotContent,
    /// Ungrouping removes the focused project, so one of its ungrouped slots takes the focus.
    Ungroup,
    /// Extending the selection from an instance moves the focus to its launcher, where the
    /// selection starts (ADR 0025).
    ExtendSelection,
}

impl KeyboardFocusReason {
    pub fn resets_navigation_affinity(self) -> bool {
        match self {
            KeyboardFocusReason::Navigate => false,
            KeyboardFocusReason::InputTransition
            | KeyboardFocusReason::StopInstanceReplacement
            | KeyboardFocusReason::PresentInstance
            | KeyboardFocusReason::PromotePrimaryView
            | KeyboardFocusReason::Zoom
            | KeyboardFocusReason::AddSlotContent
            | KeyboardFocusReason::Ungroup
            | KeyboardFocusReason::ExtendSelection => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransactionEffectsMode {
    #[default]
    Normal,
    Setup,
    /// Currently, this is set when mouse buttons are pressed. I.e. the user is focusing on
    /// something specific, selecting something, etc.
    ///
    /// In this mode, the camera is prevented from moving and the launchers won't expand / collapse.
    UserGestureActive,
}

impl TransactionEffectsMode {
    pub fn permit_animations(self) -> bool {
        match self {
            TransactionEffectsMode::Normal => true,
            TransactionEffectsMode::Setup => false,
            TransactionEffectsMode::UserGestureActive => true,
        }
    }

    fn camera_presentation_mode(self) -> CameraPresentationMode {
        match self {
            TransactionEffectsMode::Normal => CameraPresentationMode::Animate,
            TransactionEffectsMode::Setup => CameraPresentationMode::Snap,
            TransactionEffectsMode::UserGestureActive => CameraPresentationMode::Freeze,
        }
    }
}

/// Host-facing effects emitted by a completed desktop transaction.
#[derive(Debug)]
pub struct TransactionOutput {
    /// Effects that require capabilities owned by the desktop host.
    pub effects: Vec<DesktopSystemEffect>,
}

#[derive(Debug)]
pub struct DesktopSystem {
    env: DesktopEnvironment,

    default_view_size: SizePx,
    /// The window state, committed by `DesktopChange::WindowResized` — the
    /// constructor seeds it from the instance extent, the default view size plus the title bar
    /// (ADR 0014: the spawn path reads the inner size to seed a fullscreen instance's application
    /// canvas).
    window_state: WindowState,

    event_router: EventRouter<DesktopTarget>,
    keyboard_focus: KeyboardFocus,
    selection: Selection,

    camera: CameraPresentation,
    zoom_level: ZoomLevel,
    navigation_state: NavigationState,
    /// The focused instance that layout reads instead of the live keyboard focus (ADR 0002). It
    /// catches up only in transactions that may move the camera, so a press never moves a visor
    /// under the pointer.
    layout_focus: Option<InstanceId>,

    /// Shows what `aggregates` holds. Each structural change updates both.
    control: DesktopControl,
    /// Empty between two layouts, and kept so that a layout does not allocate.
    resizes: Resizes,
    aggregates: Aggregates,
}

/// Aggregates are separated, so that we can control borrowing them in a more granular way.
#[derive(Debug)]
struct Aggregates {
    configuration: RuntimeConfiguration,
    /// Derived from `configuration` and refreshed in the effects of every transaction that
    /// changed it (ADR 0035).
    shared_column_counts: SharedColumnCounts,
    instances: InstanceStore,

    /// The sizes of the instance title bar (ADR 0019).
    instance_title_bar_metrics: InstanceTitleBarMetrics,
}

impl Aggregates {
    pub fn new(
        configuration: RuntimeConfiguration,
        instance_title_bar_metrics: InstanceTitleBarMetrics,
    ) -> Self {
        Self {
            shared_column_counts: SharedColumnCounts::new(&configuration),
            configuration,
            instances: InstanceStore::default(),
            instance_title_bar_metrics,
        }
    }
}

impl DesktopSystem {
    pub fn new(
        env: DesktopEnvironment,
        default_view_size: SizePx,
        instance_title_bar_metrics: InstanceTitleBarMetrics,
        configuration: RuntimeConfiguration,
    ) -> Self {
        let aggregates = Aggregates::new(configuration, instance_title_bar_metrics);
        // The window starts at the extent of an instance: its title bar and its view (ADR 0019).
        let slot_extent = instance_extent(default_view_size, instance_title_bar_metrics.height);
        let root = aggregates.new_project_control(ProjectId::ROOT, slot_extent);

        Self {
            env,

            default_view_size,
            window_state: WindowState::new(slot_extent, false),

            event_router: EventRouter::new(pointer_feedback::THRESHOLD),
            keyboard_focus: KeyboardFocus::default(),
            selection: Selection::default(),
            camera: CameraPresentation::new(PixelCamera::default()),
            zoom_level: ZoomLevel::Focus,
            navigation_state: NavigationState::default(),
            layout_focus: None,
            control: DesktopControl::new(root, slot_extent),
            resizes: Resizes::default(),
            aggregates,
        }
    }

    // Architecture: Is it really necessary to think in terms of transaction, if we update the
    // effects explicitly?
    //
    // Not a transaction yet: a change that fails partway leaves the effects
    // of the earlier changes applied, so the state may be inconsistent
    // (including the document mirror, which lands before the apply — see the
    // `DesktopChange::Project` arm in `apply_change`).
    /// Applies `changes` to completion and returns effects for the host to execute.
    /// Configuration persistence remains outside the system (ADR 0013); setup
    /// transactions emit no persistence effect because they replay parsed state.
    pub fn transact(
        &mut self,
        changes: impl Into<Changes>,
        instance_manager: &mut InstanceManager,
        effects_mode: impl Into<Option<TransactionEffectsMode>>,
    ) -> Result<TransactionOutput> {
        let changes = changes.into();
        // For live transactions the gesture mode is derived from the current pointer-button state;
        // callers only pass an explicit mode for setup.
        let effects_mode = effects_mode
            .into()
            .unwrap_or_else(|| self.live_effects_mode());
        let resizes_window = changes
            .iter()
            .any(|change| matches!(change, DesktopChange::WindowResized(_)));
        let context = TransactionContext::new(effects_mode, resizes_window);

        effects::scope(|| self.apply_changes_and_handle_effects(changes, context, instance_manager))
    }

    /// Runs the changes to completion, then the effects they marked (ADR 0043).
    fn apply_changes_and_handle_effects(
        &mut self,
        changes: Changes,
        context: TransactionContext,
        instance_manager: &mut InstanceManager,
    ) -> Result<TransactionOutput> {
        let mut changes: VecDeque<DesktopChange> = changes.into_iter().collect();
        while let Some(change) = changes.pop_front() {
            let output = self.apply_change(change, instance_manager)?;
            // A follow-up resize would come too late to stop the transaction from animating,
            // because the context decided that from the changes before the first one ran.
            assert!(
                !output
                    .changes
                    .iter()
                    .any(|change| matches!(change, DesktopChange::WindowResized(_))),
                "a change never follows up with a window resize"
            );
            // Pushing the follow-up changes to the front in reverse keeps their order and runs
            // them before the remaining changes.
            for new_change in output.changes.into_iter().rev() {
                changes.push_front(new_change);
            }
        }

        let camera_mode = context.camera_mode();
        // When the camera may not move, large visual changes such as a visor that expands or
        // re-centers are held back as well. So layout catches up with the focus only here
        // (ADR 0002).
        if camera_mode.permit_camera_moves() {
            self.sync_layout_focus();
        }
        // The desired view may stay the same while the camera lags behind it, after a gesture froze
        // it or while it animates into a snap. Resolving a changed desired view marks
        // `SynchronizeCamera` automatically (ADR 0043).
        if !self.camera.is_synchronized(camera_mode) {
            DesktopEffect::SynchronizeCamera.mark();
        }

        if current_layout::needs_layout() {
            DesktopEffect::Layout.mark();
        }

        let mut system_effects = Vec::new();
        effects::run(|effect| self.handle_effect(effect, &context, &mut system_effects))?;
        assert!(
            !current_layout::needs_layout(),
            "a transaction ends with everything laid out"
        );
        self.assert_controls_match();

        Ok(TransactionOutput {
            effects: system_effects,
        })
    }

    pub fn is_present(&self, instance: &InstanceId) -> bool {
        self.aggregates.instances.get(*instance).is_some()
    }

    /// The live configuration aggregate, for the caller's persistence (ADR 0013).
    pub fn configuration(&self) -> &RuntimeConfiguration {
        &self.aggregates.configuration
    }

    /// The project whose launcher runs `instance`, or `None` when no such instance runs.
    pub fn project_of_instance(&self, instance: InstanceId) -> Option<ProjectId> {
        let topology = self.aggregates.topology();
        let target = instance.into();
        topology
            .exists(target)
            .then(|| topology.project_of_target(target))
    }

    /// The running instances of `launcher`, in the launcher's order.
    pub fn launcher_instances(
        &self,
        launcher: LaunchProfileId,
    ) -> impl Iterator<Item = InstanceId> {
        self.aggregates
            .instances
            .of_launcher(launcher)
            .iter()
            .copied()
    }

    /// How the running `instance` was started.
    pub fn instance_kind(&self, instance: InstanceId) -> InstanceKind {
        self.aggregates.instances[instance].kind()
    }

    /// Returns the title of the primary view of the running `instance`.
    ///
    /// It is empty while the application has set none.
    pub fn instance_title(&self, instance: InstanceId) -> String {
        self.instance_control(instance)
            .view()
            .content
            .window_state()
            .map(|window_state| window_state.title.clone())
            .unwrap_or_default()
    }

    /// The environment the desktop was started with: its applications and their tools.
    pub fn environment(&self) -> &DesktopEnvironment {
        &self.env
    }

    /// The name of the application `instance` runs. Every instance runs the primary application,
    /// because instances are spawned from it.
    pub fn instance_application(&self, _instance: InstanceId) -> &str {
        &self.env.primary_application
    }

    /// The view presented at the latest [`Self::present_camera`].
    #[cfg(test)]
    pub fn camera_view(&self) -> massive_geometry::Transform {
        self.camera.presented_view()
    }

    /// Advance the camera's animation to the current cycle and return the presented camera.
    /// Requires a live frame.
    pub fn present_camera(&mut self) -> PixelCamera {
        self.camera.present()
    }

    /// Records the window's live fullscreen state. Otherwise only a resize carries it, and a resize
    /// can arrive after the window changed its state, so a request in between would be decided from
    /// the old state (ADR 0043).
    pub fn record_window_fullscreen(&mut self, is_fullscreen: bool) {
        self.window_state.is_fullscreen = is_fullscreen;
    }

    pub fn any_buttons_pressed(&self) -> bool {
        self.event_router.any_buttons_pressed()
    }

    /// The effects mode for a live (non-setup) transaction, derived from pointer-button state.
    fn live_effects_mode(&self) -> TransactionEffectsMode {
        if self.any_buttons_pressed() {
            TransactionEffectsMode::UserGestureActive
        } else {
            TransactionEffectsMode::Normal
        }
    }

    pub fn set_instance_pacing(&mut self, instance: InstanceId, pacing: RenderPacing) {
        if let Some(state) = self.aggregates.instances.get_mut(instance) {
            state.pacing = pacing;
        } else {
            warn!("Setting pacing on an unknown instance");
        }
    }

    pub fn animating_instances(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.aggregates
            .instances
            .iter()
            .filter(|(_, instance)| instance.pacing == RenderPacing::Smooth)
            .map(|(id, _)| id)
    }

    pub fn effective_pacing(&self) -> RenderPacing {
        if self
            .aggregates
            .instances
            .iter()
            .any(|(_, instance)| instance.pacing == RenderPacing::Smooth)
        {
            RenderPacing::Smooth
        } else {
            RenderPacing::Fast
        }
    }

    /// Returns the focused view and what the window shows for it, or `None` while no view has the
    /// focus.
    pub fn focused_view_window_state(&self) -> Option<(ViewPath, ViewWindowState)> {
        let instance = self.keyboard_focus.focused()?.instance()?;
        let hosted_view = &self.instance_control(instance).view().content;
        let view = hosted_view.application_view_id()?;
        Some(((instance, view).into(), hosted_view.window_state()?.clone()))
    }

    /// Checks that neither the pointer nor the keyboard focus refers to `target`, which is about to
    /// be removed.
    fn check_not_focused(&self, target: DesktopTarget) -> Result<()> {
        self.event_router.notify_removed(&target)?;
        self.keyboard_focus.assert_not_referenced(target);
        Ok(())
    }

    /// Returns the size of a slot: the extent of a regular instance (ADR 0044).
    pub fn slot_extent(&self) -> SizePx {
        instance_extent(
            self.default_view_size,
            self.aggregates.instance_title_bar_metrics.height,
        )
    }

    /// Returns the size `instance` presents its view at (ADR 0014).
    fn view_size_of(&self, instance: InstanceId) -> SizePx {
        let aggregates = &self.aggregates;
        view_size(
            aggregates.instances[instance].presented_full_screen_mode(&aggregates.configuration),
            self.default_view_size,
            self.window_state.inner_size,
            aggregates.instance_title_bar_metrics.height,
        )
    }

    /// Gives the view of `instance` the size it presents at.
    fn update_view_size(&mut self, instance: InstanceId) {
        let view_size = self.view_size_of(instance);
        self.instance_control_mut(instance)
            .view_mut()
            .content
            .set_view_size(view_size);
    }

    fn project_control_mut(&mut self, project: ProjectId) -> &mut ProjectControl {
        self.control
            .project_mut(project, &self.aggregates.configuration)
            .unwrap_or_else(|| panic!("{project:?} has no control"))
    }

    fn launcher_control_mut(&mut self, launcher: LaunchProfileId) -> &mut LauncherControl {
        self.control
            .launcher_mut(launcher, &self.aggregates.configuration)
            .unwrap_or_else(|| panic!("{launcher:?} has no control"))
    }

    fn instance_control(&self, instance: InstanceId) -> &InstanceControl {
        let Aggregates {
            configuration,
            instances,
            ..
        } = &self.aggregates;
        self.control
            .instance(instance, configuration, instances)
            .unwrap_or_else(|| panic!("{instance:?} has no control"))
    }

    fn instance_control_mut(&mut self, instance: InstanceId) -> &mut InstanceControl {
        let Aggregates {
            configuration,
            instances,
            ..
        } = &self.aggregates;
        self.control
            .instance_mut(instance, configuration, instances)
            .unwrap_or_else(|| panic!("{instance:?} has no control"))
    }

    /// Panics in tests and debug builds when something on the desktop has no control, or when a
    /// control shows something in another place than it is.
    fn assert_controls_match(&self) {
        // CI runs the tests in release mode, which has no debug assertions.
        if cfg!(any(test, debug_assertions)) {
            self.aggregates
                .topology()
                .assert_matches_controls(&self.control, self.layout_focus);
        }
    }
}

impl Aggregates {
    /// Creates the control of `project`, with no slots yet.
    fn new_project_control(&self, project: ProjectId, slot_extent: SizePx) -> ProjectControl {
        let configured = &self.configuration[project];
        ProjectParts::assemble(
            project,
            &project_header_text(configured),
            McpActivation::of(project, &self.configuration),
            SlotsInput {
                column_count: self.shared_column_counts.initial_column_count(configured),
                slot_extent,
            },
        )
    }

    pub fn topology(&self) -> DesktopTopology<'_> {
        DesktopTopology::new(&self.configuration, &self.instances)
    }
}

#[cfg(test)]
mod tests {
    use super::ZoomLevel;

    #[test]
    fn zoom_steps_on_an_instance_pass_every_level() {
        assert_eq!(ZoomLevel::Focus.zoom_out(true), Some(ZoomLevel::Slot));
        assert_eq!(ZoomLevel::Slot.zoom_out(true), Some(ZoomLevel::Row));
        assert_eq!(ZoomLevel::Row.zoom_out(true), Some(ZoomLevel::Project));
        assert_eq!(ZoomLevel::Project.zoom_out(true), None);

        assert_eq!(ZoomLevel::Project.zoom_in(true), Some(ZoomLevel::Row));
        assert_eq!(ZoomLevel::Row.zoom_in(true), Some(ZoomLevel::Slot));
        assert_eq!(ZoomLevel::Slot.zoom_in(true), Some(ZoomLevel::Focus));
        assert_eq!(ZoomLevel::Focus.zoom_in(true), None);
    }

    #[test]
    fn zoom_steps_on_other_targets_merge_slot_into_focus() {
        assert_eq!(ZoomLevel::Slot.normalized(false), ZoomLevel::Focus);
        assert_eq!(ZoomLevel::Focus.zoom_out(false), Some(ZoomLevel::Row));
        assert_eq!(ZoomLevel::Slot.zoom_out(false), Some(ZoomLevel::Row));
        assert_eq!(ZoomLevel::Row.zoom_in(false), Some(ZoomLevel::Focus));
        assert_eq!(ZoomLevel::Slot.zoom_in(false), None);
    }
}
