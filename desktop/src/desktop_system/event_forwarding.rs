use anyhow::Result;

use massive_applications::ViewEvent;
use massive_controls::{
    ControlBehavior, EventTransitions, TargetedEvent, convert_to_targeted_events,
};
use massive_instances::ViewPath;

use super::{Commands, DesktopSystem, DesktopTarget};
use crate::controls::{InstanceOperations, LauncherParts};
use crate::projects::SlotContent;

impl DesktopSystem {
    pub(super) fn forward_event_transitions(
        &mut self,
        transitions: EventTransitions<DesktopTarget>,
    ) -> Result<Commands> {
        let mut commands = Commands::Empty;

        // Architecture: Don't use the keyboard_modifiers here, let the event_router provide them
        // when creating EventTransitions for focus changes so that they are available when needed
        // (and are in sync).
        let keyboard_modifiers = self.event_router.keyboard_modifiers();

        let targeted_events = convert_to_targeted_events(
            transitions,
            keyboard_modifiers,
            &self.aggregates.topology(),
        );

        // Robustness: While we need to forward all transitions we currently process only one intent.
        for event in targeted_events {
            commands += self.forward_event(event)?;
        }

        Ok(commands)
    }

    /// Forward event transitions to the appropriate handler based on the target type.
    pub fn forward_event(
        &mut self,
        TargetedEvent(target, event): TargetedEvent<DesktopTarget>,
    ) -> Result<Commands> {
        // Design: This is the only place where we get the proper unfocus traversal for free. But I
        // don't like that.
        if matches!(&event, ViewEvent::Focused(false)) {
            self.remember_unfocused_project_slot(target);
        }

        // Route to the appropriate handler based on the last target in the path
        match target {
            DesktopTarget::Launcher(launcher_id) => {
                let configuration = &self.aggregates.configuration;
                let Some(launcher) = self.control.launcher_mut(launcher_id, configuration) else {
                    // The event router reports that the pointer left a launcher only after the
                    // launcher is gone. Keyboard focus moves away before a launcher is removed.
                    assert!(
                        !matches!(event, ViewEvent::KeyboardInput { .. }),
                        "Key event for a removed launcher: {event:?}"
                    );
                    return Ok(Commands::Empty);
                };
                let command = LauncherParts::handle_event(launcher, event);
                return Ok(command.map_or(Commands::Empty, Commands::from));
            }
            DesktopTarget::View(instance, view_id) => {
                self.forward_view_event((instance, view_id).into(), event);
            }
            DesktopTarget::Desktop | DesktopTarget::Project(_) | DesktopTarget::Instance(_) => {}
        }

        Ok(Commands::Empty)
    }

    /// Sends `event` to the view at `path`, or drops it when the instance no longer shows that view.
    ///
    /// Panics if a dropped event is a key event, because hiding a view moves the keyboard focus away
    /// first.
    fn forward_view_event(&mut self, path: ViewPath, event: ViewEvent) {
        let ViewPath { instance, view } = path;
        if !self
            .aggregates
            .topology()
            .exists(DesktopTarget::View(instance, view))
        {
            assert!(
                !matches!(event, ViewEvent::KeyboardInput { .. }),
                "Key event for a view that isn't shown: {event:?}"
            );
            return;
        }
        // Hit testing already returned view-local coordinates.
        self.instance_control_mut(instance)
            .view_mut()
            .content
            .send_event(event);
    }

    fn remember_unfocused_project_slot(&mut self, target: DesktopTarget) {
        let content = match target {
            DesktopTarget::Launcher(launcher) => SlotContent::Launcher(launcher),
            DesktopTarget::Project(project) => SlotContent::Project(project),
            DesktopTarget::Desktop | DesktopTarget::Instance(_) | DesktopTarget::View(..) => return,
        };
        // The root project sits in no slot, and neither does a project that is just being
        // ungrouped.
        if let Some(slot) = self.aggregates.configuration.slot_of_content(content) {
            self.navigation_state.remember_focus_slot(slot);
        }
    }
}
