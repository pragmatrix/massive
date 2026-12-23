use anyhow::Result;

use massive_applications::ViewEvent;
use massive_input::Event;
use massive_renderer::RenderGeometry;

use super::change::{Changes, DesktopChange, set_focus};
use super::effects::DesktopEffect;
use super::keyboard_focus::WindowFocusRequest;
use super::selection::Selection;
use super::{DesktopSystem, DesktopTarget, KeyInput, KeyboardFocusReason, ZoomLevel};
use crate::event_router::RouterStep;
use crate::hit_tester::HitTester;
use crate::instance_manager::InstanceManager;
use crate::targeted_event::EventTransition;

impl DesktopSystem {
    // This processes input events and converts it to a set of commands.
    pub fn process_input_event(
        &mut self,
        event: &Event<ViewEvent>,
        render_geometry: &RenderGeometry,
    ) -> Result<Changes> {
        let hit_tester = HitTester::new(&self.control, self.aggregates.topology(), render_geometry);

        let output = self.event_router.process(event, &hit_tester)?;
        let mut changes = Changes::Empty;
        for step in output.steps {
            match step {
                RouterStep::PointerFocusChanged(change) => {
                    changes <<= DesktopChange::ForwardEvents(EventTransition::from(change).into());
                }
                RouterStep::PointerPressed(target) => {
                    changes += pointer_press_focus(target);
                }
                RouterStep::WindowFocusChanged(focused) => {
                    // Robustness: What about pointer focus?
                    if let Some(request) = self.keyboard_focus.set_window_focus(focused) {
                        let target = match request {
                            WindowFocusRequest::Clear => None,
                            WindowFocusRequest::Restore(target) => Some(target),
                        };
                        changes += set_focus(target, KeyboardFocusReason::InputTransition);
                    }
                }
                RouterStep::KeyboardInput(delivered) => {
                    changes += self.deliver_keyboard_input(delivered, event)?;
                }
                RouterStep::DeliverInput {
                    target,
                    event: delivered,
                } => {
                    changes <<= DesktopChange::ForwardEvents(
                        EventTransition::Send(target, delivered).into(),
                    );
                }
            }
        }

        Ok(changes)
    }

    /// Keys walk the keyboard focus path (ADR 0020); IME input and modifier changes go to the
    /// keyboard focus.
    fn deliver_keyboard_input(
        &self,
        delivered: ViewEvent,
        event: &Event<ViewEvent>,
    ) -> Result<Changes> {
        let Some(focused) = self.keyboard_focus.focused() else {
            return Ok(Changes::Empty);
        };
        if let Some(input) = KeyInput::from_view_event(&delivered, event.keyboard_modifiers()) {
            return self.deliver_key_along_focus_path(&input);
        }

        let mut transitions = vec![EventTransition::Send(focused, delivered.clone())];
        // Modifiers alter pointer interaction (Cmd activates hyperlinks), so a pointed-at target
        // other than the keyboard focus needs them too.
        if matches!(delivered, ViewEvent::ModifiersChanged(_))
            && let Some(pointer_focus) = self.event_router.pointer_focus()
            && *pointer_focus != focused
        {
            transitions.push(EventTransition::Send(*pointer_focus, delivered));
        }
        Ok(DesktopChange::ForwardEvents(transitions.into()).into())
    }

    pub(super) fn focus(
        &mut self,
        target: Option<DesktopTarget>,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        let focus_change = self.keyboard_focus.focus(target);

        // Layout follows this change later, when `transact` syncs the layout focus (ADR 0002). The
        // camera move follows from the effects marked here (ADR 0043). Navigation affinity resets
        // are emitted as `SetNavigationAffinity(None)` sibling changes by `set_focus`, not
        // applied here.
        if let Some(change) = focus_change {
            self.set_selection(Selection::default());
            DesktopEffect::ShowZoomLevel.mark();
            // Invariant: Forwarding focus/unfocus transitions never produces commands.
            assert!(
                self.forward_event_transitions(
                    EventTransition::from(change).into(),
                    instance_manager
                )?
                .is_empty()
            );
        }

        Ok(())
    }

    /// Moves the layout focus to the live keyboard focus (ADR 0002).
    ///
    /// The focused instance becomes the center of its launcher's visor, which expands. The visor of
    /// the previous one collapses.
    pub(super) fn sync_layout_focus(&mut self) {
        let live = self
            .keyboard_focus
            .focused()
            .and_then(|focused| focused.instance());
        let previous = self.layout_focus;
        if previous == live {
            return;
        }
        self.layout_focus = live;

        let instances = &mut self.aggregates.instances;
        if let Some(instance) = live {
            instances.set_center_visor_instance(instance);
        }
        let previous_launcher = previous.map(|instance| instances[instance].launcher());
        let live_launcher = live.map(|instance| instances[instance].launcher());

        if previous_launcher != live_launcher {
            if let Some(launcher) = previous_launcher {
                self.launcher_control_mut(launcher).set_expanded(false);
            }
            if let Some(launcher) = live_launcher {
                self.launcher_control_mut(launcher).set_expanded(true);
            }
        }
        if let (Some(launcher), Some(instance)) = (live_launcher, live) {
            self.launcher_control_mut(launcher)
                .set_center_instance(instance);
        }
    }

    /// Moves the keyboard focus from `target`, or from anything below it, to `parent`, and clears
    /// the pointer focus there. `target` is about to be removed.
    ///
    /// The same goes for the focus that the window restores when it regains its own.
    pub fn move_focus_out_of(
        &mut self,
        target: DesktopTarget,
        parent: DesktopTarget,
        instance_manager: &InstanceManager,
    ) -> Result<()> {
        let topology = self.aggregates.topology();
        let is_pointed_at = self
            .event_router
            .pointer_focus()
            .is_some_and(|&pointed| topology.is_at_or_below(pointed, target));
        if is_pointed_at && let Some(change) = self.event_router.unfocus_pointer() {
            assert!(
                self.forward_event_transitions(
                    EventTransition::from(change).into(),
                    instance_manager
                )?
                .is_empty()
            );
        }

        let topology = self.aggregates.topology();
        let is_removed = |focus: Option<DesktopTarget>| {
            focus.is_some_and(|focus| topology.is_at_or_below(focus, target))
        };
        let moves_focus = is_removed(self.keyboard_focus.focused());
        let moves_window_restore = is_removed(self.keyboard_focus.window_restore());
        if moves_focus {
            self.focus(Some(parent), instance_manager)?;
        }
        if moves_window_restore {
            self.keyboard_focus.set_window_restore(Some(parent));
        }
        Ok(())
    }
}

/// A press focuses the pressed target, and a press on nothing clears the focus.
pub(super) fn pointer_press_focus(target: Option<DesktopTarget>) -> Changes {
    let mut changes = Changes::Empty;
    // Clicking a target frames it fully in (ADR 0018).
    if target.is_some() {
        changes <<= DesktopChange::SetZoomLevel(ZoomLevel::Focus);
    }
    changes += set_focus(target, KeyboardFocusReason::InputTransition);
    changes
}
