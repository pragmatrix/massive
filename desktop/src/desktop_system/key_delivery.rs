//! Key delivery (ADR 0020): a key is offered to the levels of the keyboard focus path one after the
//! other, until one consumes it. The key decides which end of the path is asked first (ADR 0055).

use std::{fmt, iter};

use anyhow::Result;

use massive_applications::{InstanceId, ViewEvent, ViewId};
use massive_controls::{
    Control, ControlBehavior, EventTransition, KeyOrder, KeyOutcome, OfferedKeyInput,
};

use super::change::{Changes, DesktopChange};
use super::topology::DesktopTopology;
use super::{DesktopCommand, DesktopSystem, DesktopTarget, InputFocus, KeyInput, Shortcut};
use crate::controls::{DesktopDomain, DesktopKeyFacts, InstanceOperations};
use crate::policy::when;

/// A level of the keyboard focus path that may consume a key.
pub trait KeyHandler: fmt::Debug {
    /// See [`ControlBehavior::handle_key_input`].
    fn handle_key(&self, key: &OfferedKeyInput<DesktopDomain>) -> KeyOutcome<DesktopCommand>;

    /// See [`ControlBehavior::handle_key_input_for_inner_control`].
    fn handle_key_for_inner_control(
        &self,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand>;
}

/// Asks the behavior of an assembled control, until keys are offered to the behaviors themselves
/// (step 6 of ADR 0055).
impl<C: ControlBehavior<DesktopDomain>> KeyHandler for Control<C, DesktopDomain> {
    fn handle_key(&self, key: &OfferedKeyInput<DesktopDomain>) -> KeyOutcome<DesktopCommand> {
        C::handle_key_input(self, key)
    }

    fn handle_key_for_inner_control(
        &self,
        key: &OfferedKeyInput<DesktopDomain>,
    ) -> KeyOutcome<DesktopCommand> {
        C::handle_key_input_for_inner_control(self, key)
    }
}

#[derive(Debug)]
pub struct KeyLevel<'a> {
    pub target: DesktopTarget,
    pub handler: &'a dyn KeyHandler,
}

#[derive(Debug)]
enum KeyDelivery {
    /// No level had a use for the key, or an instance that has the focus itself kept it from the
    /// desktop.
    Dropped,
    Consumed(DesktopCommand),
    /// The key reached the application behind `view`.
    Forwarded {
        instance: InstanceId,
        view: ViewId,
        event: ViewEvent,
    },
}

impl DesktopSystem {
    /// Delivers a key along the keyboard focus path and plans what the receiving level asks for.
    pub(super) fn deliver_key_along_focus_path(&self, input: &KeyInput) -> Result<Changes> {
        let delivery = {
            let focused = self.keyboard_focus.focused();
            let facts = DesktopKeyFacts {
                shortcut: Shortcut::from_input(input),
                fully_zoomed_in: self.zoom_navigation().is_fully_zoomed_in(),
                selection_is_extended: self.selection.is_extended(),
            };
            let levels = self.key_levels(focused);
            offer_key_to_levels(&levels, input, &facts)
        };

        let mut changes = Changes::Empty;
        let input_focus = match delivery {
            KeyDelivery::Dropped => InputFocus::Desktop,
            KeyDelivery::Consumed(command) => {
                changes += self.plan(command)?;
                InputFocus::Desktop
            }
            KeyDelivery::Forwarded {
                instance,
                view,
                event,
            } => {
                changes <<= DesktopChange::ForwardEvents(
                    EventTransition::Send(DesktopTarget::View(instance, view), event).into(),
                );
                InputFocus::Application(view)
            }
        };

        if input.is_typed() {
            changes <<= DesktopChange::SetInputFocus(input_focus);
        }
        Ok(changes)
    }

    /// The handlers of the path from the desktop to the `focused` target, outermost first.
    fn key_levels(&self, focused: Option<DesktopTarget>) -> Vec<KeyLevel<'_>> {
        let topology = self.aggregates.topology();
        let DesktopTopology {
            configuration,
            instances,
        } = topology;
        let mut levels: Vec<_> = focused
            .into_iter()
            .flat_map(|focused| topology.parent_chain(focused))
            .map(|target| {
                let handler: Option<&dyn KeyHandler> = match target {
                    DesktopTarget::Desktop => Some(&self.control),
                    DesktopTarget::Project(project) => self
                        .control
                        .project(project, configuration)
                        .map(|project| project as _),
                    DesktopTarget::Launcher(launcher) => self
                        .control
                        .launcher(launcher, configuration)
                        .map(|launcher| launcher as _),
                    DesktopTarget::Instance(instance) => self
                        .control
                        .instance(instance, configuration, instances)
                        .map(|instance| instance as _),
                    DesktopTarget::View(instance, _) => self
                        .control
                        .instance(instance, configuration, instances)
                        .map(|instance| instance.view() as _),
                };
                let handler = handler.expect("everything on the focus path has a control");
                KeyLevel { target, handler }
            })
            .collect();
        levels.reverse();
        levels
    }
}

/// Offers the key to `levels`, which are outermost first, until one consumes it.
fn offer_key_to_levels(
    levels: &[KeyLevel<'_>],
    input: &KeyInput,
    facts: &DesktopKeyFacts,
) -> KeyDelivery {
    let mut unasked = levels.iter().enumerate();
    let order = when::offering_key(facts.shortcut);
    let asked = iter::from_fn(|| match order {
        KeyOrder::OutermostFirst => unasked.next(),
        KeyOrder::FocusedFirst => unasked.next_back(),
    });
    let key = OfferedKeyInput { input, facts };
    for (index, level) in asked {
        // The focus ends the path and is always focusable, so it is the last level.
        let level_is_focused = index + 1 == levels.len();
        let outcome = if level_is_focused {
            level.handler.handle_key(&key)
        } else {
            level.handler.handle_key_for_inner_control(&key)
        };
        match outcome {
            KeyOutcome::Pass => {}
            KeyOutcome::Consumed(command) => return KeyDelivery::Consumed(command),
            KeyOutcome::Forward(event) => {
                return match level.target {
                    DesktopTarget::View(instance, view) => KeyDelivery::Forwarded {
                        instance,
                        view,
                        event,
                    },
                    // An instance that has the focus itself forwards a key only to keep it from the
                    // desktop.
                    DesktopTarget::Instance(_) => KeyDelivery::Dropped,
                    _ => unreachable!("only instances and views forward keys"),
                };
            }
        }
    }

    KeyDelivery::Dropped
}
