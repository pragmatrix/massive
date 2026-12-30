//! Key delivery (ADR 0020): a key travels down the keyboard focus path, outermost level first, and
//! the first level that consumes it ends the walk.

use std::fmt;

use anyhow::Result;

use massive_applications::{InstanceId, ViewEvent, ViewId};
use massive_controls::{Control, ControlBehavior, EventTransition, KeyOutcome, OfferedKeyInput};

use super::change::{Changes, DesktopChange};
use super::topology::DesktopTopology;
use super::{DesktopCommand, DesktopSystem, DesktopTarget, InputFocus, KeyInput, Shortcut};
use crate::controls::{DesktopDomain, DesktopKeyFacts, InstanceOperations};
use crate::projects::ProjectId;

/// A level of the keyboard focus path that may consume a key.
pub trait KeyHandler: fmt::Debug {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext) -> KeyOutcome<DesktopCommand>;
}

/// Asks the behavior of an assembled control, until keys are offered to the behaviors themselves
/// (step 6 of ADR 0055).
impl<C: ControlBehavior<DesktopDomain>> KeyHandler for Control<C, DesktopDomain> {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext) -> KeyOutcome<DesktopCommand> {
        let key = OfferedKeyInput {
            input,
            is_focused: context.is_focused,
            facts: &DesktopKeyFacts {
                shortcut: Shortcut::from_input(input),
                fully_zoomed_in: context.fully_zoomed_in,
            },
        };
        C::handle_key_input(self, &key)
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
    /// Delivers a key down the keyboard focus path and plans what the receiving level asks for.
    pub(super) fn deliver_key_along_focus_path(&self, input: &KeyInput) -> Result<Changes> {
        let delivery = {
            let focused = self.keyboard_focus.focused();
            let focused_slot_project = focused.and_then(|focused| {
                self.aggregates
                    .topology()
                    .slot_of_target(focused)
                    .map(|(_, slot)| slot.project)
            });
            let context = KeyContext {
                is_focused: false,
                fully_zoomed_in: self.zoom_navigation().is_fully_zoomed_in(),
                focused_slot_project,
                focus: KeyFocus::new(focused, self.selection.is_extended()),
            };
            let levels = self.key_levels(focused);
            offer_key_to_levels(&levels, input, context)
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

/// Offers the key to `levels`, outermost first, until one consumes it.
fn offer_key_to_levels(
    levels: &[KeyLevel<'_>],
    input: &KeyInput,
    context: KeyContext,
) -> KeyDelivery {
    for (index, level) in levels.iter().enumerate() {
        // The focus ends the path and is always focusable, so it is the last level.
        let context = KeyContext {
            is_focused: index + 1 == levels.len(),
            ..context
        };
        match level.handler.handle_key(input, &context) {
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

/// What the desktop's key handlers read while deciding.
#[derive(Debug, Clone, Copy)]
pub struct KeyContext {
    /// Whether the receiving level is the keyboard focus itself; keys also pass through the levels
    /// above it.
    pub is_focused: bool,
    /// Whether the camera frames the keyboard-focused target itself (zoom level `Focus`). Cmd+Enter
    /// zooms there first and acts only when already there; controls cannot read the zoom state.
    pub fully_zoomed_in: bool,
    /// The project whose matrix holds the keyboard-focused slot. It takes Cmd+A while a launcher
    /// or a nested project has the focus (ADR 0030). `None` when nothing, the desktop, or the root
    /// project has the focus, because no slot hosts them.
    pub focused_slot_project: Option<ProjectId>,
    /// Who owns the keys the desktop shares with applications, such as Cmd+A and Esc.
    pub focus: KeyFocus,
}

/// Where the keyboard focus sits, as far as the keys the desktop shares with applications are
/// concerned. Extending from an instance hands the focus to its launcher (ADR 0025), and Cmd+A
/// starts only outside an instance (ADR 0030), so an instance never has the focus while a
/// selection is extended, and no variant stands for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFocus {
    /// An instance or one of its views has the focus, so its application keeps the shared keys.
    Instance,
    /// A launcher or a project has the focus, and the selection reaches beyond its slot.
    ExtendedSelection,
    /// Any other focus outside an instance, including no focus at all.
    Desktop,
}

impl KeyFocus {
    /// Derives the key focus from the keyboard focus and the selection, once per key. It panics
    /// when an instance has the focus while a selection is extended, because then the focus
    /// hand-over above was skipped somewhere.
    pub fn new(focused: Option<DesktopTarget>, selection_is_extended: bool) -> Self {
        match focused {
            Some(focused) if focused.is_instance_target() => {
                assert!(
                    !selection_is_extended,
                    "an instance never has the focus while a selection is extended"
                );
                Self::Instance
            }
            _ if selection_is_extended => Self::ExtendedSelection,
            _ => Self::Desktop,
        }
    }
}
