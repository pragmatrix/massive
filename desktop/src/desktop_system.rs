//! The Desktop as an event sourced user interface system.
//!
//! The presenter hierarchy is treated as an aggregate built up from the events.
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
mod focus_path_ext;
mod fullscreen;
mod grouping;
mod hierarchy_focus;
mod key_delivery;
mod key_input;
mod keyboard_focus;
mod keyboard_shortcuts;
mod layout_algorithm;
mod layout_effects;
mod layout_state;
mod mcp_indicator;
mod navigation;
mod presentation;
mod reparenting;
mod selection;
#[cfg(test)]
mod system_tests;
mod target;
mod target_layout;
mod topology;
mod window_presentation;
mod zoom_level_indicator;

use std::collections::VecDeque;

use anyhow::Result;
use derive_more::Debug;
use log::warn;

use massive_applications::task_context::{self, SnapScope};
use massive_applications::{InstanceId, ViewId};
use massive_geometry::{PixelCamera, SizePx, Transform};
use massive_layout::{LayoutTopology, Placement};
use massive_renderer::RenderPacing;
use massive_util::CollectingVec;

use camera_presentation::{CameraPresentation, CameraPresentationMode};
use change::{Changes, DesktopChange, DesktopSystemEffect};
use effects::DesktopEffect;
use keyboard_focus::KeyboardFocus;
use layout_algorithm::DesktopLayoutAlgorithm;
pub use layout_state::DesktopLayoutState;
use navigation::NavigationControl;
use selection::Selection;
use zoom_level_indicator::ZoomLevelIndicatorPresenter;

pub use commands::{
    ConfigurationCommand, DesktopCommand, FocusIntent, RunningInstances, SelectionOperation,
    StartInstance,
};
pub use configuration_planning::{Planned, Refusal};
pub use fullscreen::{fullscreen_scale, view_size};
pub use key_delivery::{KeyContext, KeyFocus, KeyHandler, KeyOutcome};
pub use key_input::KeyInput;
pub use keyboard_focus::InputFocus;
pub use keyboard_shortcuts::Shortcut;
pub use layout_algorithm::{
    expand_cross_axis_child_sizes, expand_main_axis_child_size, measure_container,
    place_container_children,
};
pub use massive_applications::{Direction, SlotShift};
pub use mcp_indicator::McpActivation;
pub use target::{DesktopTarget, FocusableTarget, InstancePart, ProjectPart};
pub use target_layout::{AppliedPlacement, LayoutContext, LayoutInputs, TargetLayout};

use crate::desktop_presenter::DesktopPresenter;
use crate::focus_path::{FocusPath, PathResolver};
use crate::instance_manager::{InstanceManager, ViewPath};
use crate::instance_presenter::{
    InstanceKind, InstancePresenter, InstanceTitleBarMetrics, ViewWindowState, instance_extent,
};
use crate::projects::{
    LaunchProfileId, LauncherPresenter, ProjectId, ProjectPresenter, RuntimeConfiguration,
    SharedColumnCounts, SlotContent,
};
use crate::structural_location::StructuralLocation;
use crate::window_state::WindowState;
use crate::{DesktopEnvironment, EventRouter, Map, OrderedHierarchy};

pub type DesktopFocusPath = FocusPath<DesktopTarget>;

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
/// not animate. `transact` fixes it before the first change, because a re-parent decides at its
/// change whether it animates (ADR 0052).
#[derive(Debug)]
struct TransactionContext {
    effects_mode: TransactionEffectsMode,
    /// The snap scope that stays open for the whole transaction, so that every re-parent,
    /// placement and movement it sets shows at once. `None` when the transaction animates.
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

    default_panel_size: SizePx,
    /// The window state, committed by `DesktopChange::WindowResized` — the
    /// constructor seeds it from the instance extent, the default panel size plus the title bar
    /// (ADR 0014: the spawn path reads the inner size to seed a fullscreen instance's application
    /// canvas).
    window_state: WindowState,

    event_router: EventRouter<DesktopTarget>,
    keyboard_focus: KeyboardFocus,
    selection: Selection,

    camera: CameraPresentation,
    zoom_level: ZoomLevel,
    navigation_control: NavigationControl,
    /// The focused instance that layout reads instead of the live keyboard focus (ADR 0002). It
    /// catches up only in transactions that may move the camera, so a press never moves a visor
    /// under the pointer.
    layout_focus: Option<InstanceId>,

    #[debug(skip)]
    layout_state: DesktopLayoutState,

    zoom_level_indicator: ZoomLevelIndicatorPresenter,
    desktop_presenter: DesktopPresenter,
    aggregates: Aggregates,
}

pub type LauncherMap = Map<LaunchProfileId, LauncherPresenter>;
pub type ProjectMap = Map<ProjectId, ProjectPresenter>;
pub type InstanceMap = Map<InstanceId, InstancePresenter>;

/// Aggregates are separated, so that we can control borrowing them in a more granular way.
#[derive(Debug)]
struct Aggregates {
    hierarchy: OrderedHierarchy<DesktopTarget>,

    // presenters
    projects: ProjectMap,
    launchers: LauncherMap,
    configuration: RuntimeConfiguration,
    /// Derived from `configuration` and refreshed in the effects of every transaction that
    /// changed it (ADR 0035).
    shared_column_counts: SharedColumnCounts,
    instances: InstanceMap,

    /// The sizes of the instance title bar (ADR 0019).
    instance_title_bar_metrics: InstanceTitleBarMetrics,
}

impl Aggregates {
    pub fn new(
        hierarchy: OrderedHierarchy<DesktopTarget>,
        configuration: RuntimeConfiguration,
        instance_title_bar_metrics: InstanceTitleBarMetrics,
    ) -> Self {
        Self {
            hierarchy,
            projects: Map::default(),

            launchers: Map::default(),
            shared_column_counts: SharedColumnCounts::new(&configuration),
            configuration,
            instances: Map::default(),
            instance_title_bar_metrics,
        }
    }
}

impl DesktopSystem {
    pub fn new(
        env: DesktopEnvironment,
        default_panel_size: SizePx,
        instance_title_bar_metrics: InstanceTitleBarMetrics,
        aggregate: RuntimeConfiguration,
    ) -> Result<Self> {
        // Architecture: This is a direct requirement from the desktop presenter. But where does our
        // root location actually come from, shouldn't it be provided by the caller.
        let location = StructuralLocation::new_root();
        let desktop_presenter = DesktopPresenter::new(location);
        let zoom_level_indicator = ZoomLevelIndicatorPresenter::new();

        let event_router = EventRouter::new();

        let layout_state = DesktopLayoutState::new();

        let system = Self {
            env,

            default_panel_size,
            // The window starts at the extent of an instance: its title bar and its panel (ADR 0019).
            window_state: WindowState::new(
                instance_extent(default_panel_size, instance_title_bar_metrics.height),
                false,
            ),

            event_router,
            keyboard_focus: KeyboardFocus::default(),
            selection: Selection::default(),
            camera: CameraPresentation::new(PixelCamera::default()),
            zoom_level: ZoomLevel::Focus,
            navigation_control: NavigationControl::default(),
            layout_focus: None,
            layout_state,

            zoom_level_indicator,
            desktop_presenter,
            aggregates: Aggregates::new(
                OrderedHierarchy::default(),
                aggregate,
                instance_title_bar_metrics,
            ),
        };

        Ok(system)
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
        // A resize that turns out to change nothing still counts. It arrives in a transaction of its
        // own, which then sets nothing that could animate.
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

        // A later change in the same transaction may remove a target that an earlier change
        // marked.
        effects::retain(|effect| {
            effect
                .target()
                .is_none_or(|target| self.aggregates.hierarchy.exists(target))
        });

        let mut system_effects = Vec::new();
        effects::run(|effect| {
            self.handle_effect(effect, &context, instance_manager, &mut system_effects)
        })?;

        Ok(TransactionOutput {
            effects: system_effects,
        })
    }

    pub fn is_present(&self, instance: &InstanceId) -> bool {
        self.aggregates.instances.contains_key(instance)
    }

    /// The live configuration aggregate, for the caller's persistence (ADR 0013).
    pub fn configuration(&self) -> &RuntimeConfiguration {
        &self.aggregates.configuration
    }

    /// The project whose launcher runs `instance`, or `None` when no such instance runs.
    pub fn project_of_instance(&self, instance: InstanceId) -> Option<ProjectId> {
        let hierarchy = &self.aggregates.hierarchy;
        hierarchy
            .exists(&instance.into())
            .then(|| hierarchy.project_of_target(&instance.into()))
    }

    /// The running instances of `launcher`, in the launcher's order.
    pub fn launcher_instances(
        &self,
        launcher: LaunchProfileId,
    ) -> impl Iterator<Item = InstanceId> {
        self.aggregates.hierarchy.launcher_instances(launcher)
    }

    /// How the running `instance` was started.
    pub fn instance_kind(&self, instance: InstanceId) -> InstanceKind {
        self.instance_presenter(instance).kind()
    }

    /// The title of the running `instance`'s primary view, empty while its application has set
    /// none.
    pub fn instance_title(&self, instance: InstanceId) -> String {
        let presenter = self.instance_presenter(instance);
        presenter
            .primary_view_id()
            .and_then(|view| presenter.view_window_state(view).ok())
            .map(|state| state.title.clone())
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

    fn instance_presenter(&self, instance: InstanceId) -> &InstancePresenter {
        self.aggregates
            .instances
            .get(&instance)
            .expect("a running instance has a presenter")
    }

    /// The view presented at the latest [`Self::present_camera`].
    #[cfg(test)]
    pub fn camera_view(&self) -> Transform {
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
        if let Some(instance_presenter) = self.aggregates.instances.get_mut(&instance) {
            instance_presenter.pacing = pacing;
        } else {
            warn!("Setting pacing on an unknown instance");
        }
    }

    pub fn animating_instances(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.aggregates
            .instances
            .iter()
            .filter(|(_, instance)| instance.pacing == RenderPacing::Smooth)
            .map(|(id, _)| *id)
    }

    pub fn effective_pacing(&self) -> RenderPacing {
        if self
            .aggregates
            .instances
            .values()
            .any(|instance| instance.pacing == RenderPacing::Smooth)
        {
            RenderPacing::Smooth
        } else {
            RenderPacing::Fast
        }
    }

    pub fn focused_view_window_state(&self) -> Result<Option<(ViewPath, ViewWindowState)>> {
        let Some(instance) = self.focused_path().instance() else {
            return Ok(None);
        };
        let Some(instance_presenter) = self.aggregates.instances.get(&instance) else {
            panic!("Focused instance has no presenter");
        };

        let Some(view) = self.aggregates.view_of_instance(instance) else {
            return Ok(None);
        };

        Ok(Some((
            (instance, view).into(),
            instance_presenter.view_window_state(view)?.clone(),
        )))
    }

    /// Remove the target from the hierarchy. Specific target aggregates are left
    /// untouched (they may be needed for fading out, etc.).
    fn remove_target(&mut self, target: &DesktopTarget) -> Result<DesktopTarget> {
        // Check if all components that hold reference actually removed them.
        self.event_router.notify_removed(target)?;
        self.keyboard_focus.assert_not_referenced(target);

        let parent = self
            .aggregates
            .hierarchy
            .parent(target)
            .cloned()
            .expect("Internal error: remove_target called for root target");

        // Evict the removed subtree's cache entries. Not needed for recompute correctness (the
        // parent remeasure below reads only the surviving children); this just prevents stale
        // entries from leaking, since this is their only eviction path.
        self.layout_state
            .remove_subtree(target, &self.aggregates.hierarchy);

        // Finally remove them.
        self.aggregates.hierarchy.remove(target)?;
        // Mark the surviving parent, not the removed node:
        // - removed nodes are ignored by incremental recompute root collection,
        // - parent refresh updates cached children and recomputes sibling placement.
        Ok(parent)
    }

    fn placement(&self, target: &DesktopTarget) -> Placement<Transform, 2> {
        self.layout_state
            .absolute_placement(target, &self.aggregates.hierarchy)
    }

    pub(super) fn focused_path(&self) -> DesktopFocusPath {
        self.path_of(self.focused_target().as_ref())
    }

    /// The keyboard focus as a hierarchy target.
    pub(super) fn focused_target(&self) -> Option<DesktopTarget> {
        self.keyboard_focus.focused().map(DesktopTarget::from)
    }

    pub(super) fn path_of<'a>(
        &'a self,
        target: impl Into<Option<&'a DesktopTarget>>,
    ) -> DesktopFocusPath {
        self.aggregates.hierarchy.resolve_path(target.into())
    }
}

impl Aggregates {
    pub fn view_of_instance(&self, instance: InstanceId) -> Option<ViewId> {
        self.hierarchy
            .get_nested(&instance.into())
            .iter()
            .find_map(|target| match target {
                DesktopTarget::Instance(_, InstancePart::View(view)) => Some(*view),
                _ => None,
            })
    }

    // The parent project always has a presenter before it can host a slot, so
    // a missing one is an invariant violation.
    pub fn project_matrix_location(&self, project: ProjectId) -> &StructuralLocation {
        self.projects
            .get(&project)
            .unwrap_or_else(|| panic!("project {project:?} has no presenter"))
            .matrix
            .location()
    }

    /// The structural location of the presenter that shows `content`.
    pub fn slot_content_location(&self, content: SlotContent) -> &StructuralLocation {
        match content {
            SlotContent::Launcher(launcher) => self.launchers[&launcher].location(),
            SlotContent::Project(project) => self.projects[&project].location(),
        }
    }

    pub fn slot_content_location_mut(&mut self, content: SlotContent) -> &mut StructuralLocation {
        match content {
            SlotContent::Launcher(launcher) => self
                .launchers
                .get_mut(&launcher)
                .expect("slot content has a presenter")
                .location_mut(),
            SlotContent::Project(project) => self
                .projects
                .get_mut(&project)
                .expect("slot content has a presenter")
                .location_mut(),
        }
    }
}

impl LayoutTopology<DesktopTarget> for OrderedHierarchy<DesktopTarget> {
    fn exists(&self, id: &DesktopTarget) -> bool {
        OrderedHierarchy::exists(self, id)
    }

    /// Returns the direct children of `id`, or `[]` when the target is not present.
    fn children_of(&self, id: &DesktopTarget) -> &[DesktopTarget] {
        self.get_nested(id)
    }

    fn parent_of(&self, id: &DesktopTarget) -> Option<&DesktopTarget> {
        self.parent(id)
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
