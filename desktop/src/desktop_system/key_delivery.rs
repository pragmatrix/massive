//! Key delivery (ADR 0020): a key travels down the keyboard focus path, outermost level first, and
//! the first level that consumes it ends the walk.

use std::fmt;

use anyhow::Result;

use massive_applications::{InstanceId, ViewEvent, ViewId};

use super::change::{Changes, DesktopChange};
use super::topology::DesktopTopology;
use super::{Commands, DesktopSystem, DesktopTarget, FocusableTarget, InputFocus, KeyInput};
use crate::projects::ProjectId;
use crate::targeted_event::EventTransition;

/// A level of the keyboard focus path that may consume a key.
pub trait KeyHandler: fmt::Debug {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome;
}

#[derive(Debug)]
pub enum KeyOutcome {
    /// The level has no use for the key; it continues to the next level.
    Pass,
    /// The level took the key and asks for these commands.
    Consumed(Commands),
    /// The key reached the application; the level hands it the event.
    Forward(ViewEvent),
}

#[derive(Debug)]
pub struct KeyLevel<'a> {
    pub target: FocusableTarget,
    pub handler: &'a dyn KeyHandler,
}

#[derive(Debug)]
enum KeyDelivery {
    /// The key fell off the end of the path.
    Dropped,
    Consumed(Commands),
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
                topology: self.aggregates.topology(),
            };
            let levels = self.key_levels(focused);
            offer_key_to_levels(&levels, input, context)
        };

        let mut changes = Changes::Empty;
        let input_focus = match delivery {
            KeyDelivery::Dropped => InputFocus::Desktop,
            KeyDelivery::Consumed(commands) => {
                for command in commands {
                    changes += self.plan(command)?;
                }
                InputFocus::Desktop
            }
            KeyDelivery::Forwarded {
                instance,
                view,
                event,
            } => {
                changes <<= DesktopChange::ForwardEvents(
                    EventTransition::Send(DesktopTarget::view(instance, view), event).into(),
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
    fn key_levels(&self, focused: Option<FocusableTarget>) -> Vec<KeyLevel<'_>> {
        let aggregates = &self.aggregates;
        let mut levels: Vec<_> = focused
            .into_iter()
            .flat_map(|focused| aggregates.topology().parent_chain(focused))
            .map(|target| {
                let handler: &dyn KeyHandler = match target {
                    FocusableTarget::Desktop => &self.desktop_presenter,
                    FocusableTarget::Project(project) => aggregates
                        .projects
                        .get(&project)
                        .expect("A project on the focus path has a presenter"),
                    FocusableTarget::Launcher(launcher) => aggregates
                        .launchers
                        .get(&launcher)
                        .expect("A launcher on the focus path has a presenter"),
                    FocusableTarget::Instance(instance) => aggregates
                        .instance_presenters
                        .get(&instance)
                        .expect("An instance on the focus path has a presenter"),
                    FocusableTarget::View(..) => &ApplicationKeys,
                };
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
    context: KeyContext<'_>,
) -> KeyDelivery {
    for (index, level) in levels.iter().enumerate() {
        // The focus ends the path and is always focusable, so it is the last level.
        let context = KeyContext {
            is_focused: index + 1 == levels.len(),
            ..context
        };
        match level.handler.handle_key(input, &context) {
            KeyOutcome::Pass => {}
            KeyOutcome::Consumed(commands) => return KeyDelivery::Consumed(commands),
            KeyOutcome::Forward(event) => {
                let FocusableTarget::View(instance, view) = level.target else {
                    unreachable!("Only the application's view level forwards a key");
                };
                return KeyDelivery::Forwarded {
                    instance,
                    view,
                    event,
                };
            }
        }
    }

    KeyDelivery::Dropped
}

/// The last level of the path: the application behind a view receives every key that reaches it.
#[derive(Debug)]
struct ApplicationKeys;

impl KeyHandler for ApplicationKeys {
    fn handle_key(&self, input: &KeyInput, _context: &KeyContext<'_>) -> KeyOutcome {
        KeyOutcome::Forward(input.view_event().clone())
    }
}

/// What the desktop's key handlers read while deciding.
#[derive(Debug, Clone, Copy)]
pub struct KeyContext<'a> {
    /// Whether the receiving level is the keyboard focus itself; keys also pass through the levels
    /// above it.
    pub is_focused: bool,
    /// Whether the camera frames the keyboard-focused target itself (zoom level `Focus`). Cmd+Enter
    /// zooms there first and acts only when already there; presenters cannot read the zoom state.
    pub fully_zoomed_in: bool,
    /// The project whose matrix holds the keyboard-focused slot. It takes Cmd+A while a launcher
    /// or a nested project has the focus (ADR 0030). `None` when nothing, the desktop, or the root
    /// project has the focus, because no slot hosts them.
    pub focused_slot_project: Option<ProjectId>,
    /// Who owns the keys the desktop shares with applications, such as Cmd+A and Esc.
    pub focus: KeyFocus,
    /// The launchers and the running instances. A new instance is started with the parameters of
    /// the one it is started from.
    pub topology: DesktopTopology<'a>,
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
    pub fn new(focused: Option<FocusableTarget>, selection_is_extended: bool) -> Self {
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
