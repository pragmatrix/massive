use massive_input::ViewEvent;
use massive_util::CollectingVec;
use winit::event::{DeviceId, Modifiers};

use crate::event_router::PointerFocusChange;
use crate::focus_path::{FocusTransition, PathResolver};

/// An event for one target, or a focus change that concerns every target it leaves or enters.
#[derive(Debug)]
pub enum EventTransition<T> {
    Send(T, ViewEvent),
    ChangePointerFocus {
        from: Option<(T, DeviceId)>,
        to: Option<(T, DeviceId)>,
    },
    ChangeKeyboardFocus {
        from: Option<T>,
        to: Option<T>,
    },
}

pub type EventTransitions<T> = CollectingVec<EventTransition<T>>;

impl<T> From<PointerFocusChange<T>> for EventTransition<T> {
    fn from(change: PointerFocusChange<T>) -> Self {
        Self::ChangePointerFocus {
            from: change.from.map(|focus| (focus.target, focus.device_id)),
            to: change.to.map(|focus| (focus.target, focus.device_id)),
        }
    }
}

/// A `TargetedEvent` contains a final target and an event that the target needs to receive.
///
/// It got introduced so that `EventTransition`s (that contain keyboard and focus changes) can be
/// lowered to a list of events that are targeted.
#[derive(Debug)]
pub struct TargetedEvent<T>(pub T, pub ViewEvent);

/// Returns the events that `transitions` send to each target, in order.
///
/// A focus change sends one to every target that the focus leaves, from the inside out, and to
/// every target that it enters, from the outside in. The target with the new focus also gets the
/// `keyboard_modifiers`, because it missed their changes before.
pub fn convert_to_targeted_events<T>(
    transitions: impl IntoIterator<Item = EventTransition<T>>,
    keyboard_modifiers: Modifiers,
    path_resolver: &impl PathResolver<T>,
) -> Vec<TargetedEvent<T>>
where
    T: Clone + PartialEq,
{
    let mut send_transitions = Vec::new();

    for transition in transitions {
        match transition {
            EventTransition::Send(target, event) => {
                send_transitions.push(TargetedEvent(target, event));
            }
            EventTransition::ChangeKeyboardFocus { from, to } => {
                send_transitions.extend(focus_change_to_targeted_events(
                    from.as_ref(),
                    to.as_ref(),
                    keyboard_modifiers,
                    || ViewEvent::Focused(false),
                    || ViewEvent::Focused(true),
                    path_resolver,
                ));
            }
            EventTransition::ChangePointerFocus { from, to } => {
                let (from_target, from_device) = from
                    .as_ref()
                    .map(|(target, device_id)| (target, *device_id))
                    .unzip();
                let (to_target, to_device) = to
                    .as_ref()
                    .map(|(target, device_id)| (target, *device_id))
                    .unzip();

                if from_target != to_target {
                    send_transitions.extend(focus_change_to_targeted_events(
                        from_target,
                        to_target,
                        keyboard_modifiers,
                        || ViewEvent::CursorLeft {
                            device_id: from_device
                                .expect("Internal error: Pointer exit must have a device"),
                        },
                        || ViewEvent::CursorEntered {
                            device_id: to_device
                                .expect("Internal error: Pointer enter must have a device"),
                        },
                        path_resolver,
                    ));
                }
            }
        }
    }

    send_transitions
}

fn focus_change_to_targeted_events<T>(
    from: Option<&T>,
    to: Option<&T>,
    modifiers: Modifiers,
    on_exit: impl Fn() -> ViewEvent,
    on_enter: impl Fn() -> ViewEvent,
    path_resolver: &impl PathResolver<T>,
) -> Vec<TargetedEvent<T>>
where
    T: Clone + PartialEq,
{
    let from_path = path_resolver.resolve_path(from);
    let to_path = path_resolver.resolve_path(to);

    let mut send_transitions = Vec::new();
    for transition in from_path.transitions(to_path) {
        match transition {
            FocusTransition::Exit(target) => {
                let event = on_exit();
                send_transitions.push(TargetedEvent(target, event));
            }
            FocusTransition::Enter(target) => {
                let event = on_enter();
                send_transitions.push(TargetedEvent(target, event));
            }
        }
    }

    if let Some(to) = to {
        send_transitions.push(TargetedEvent(
            to.clone(),
            ViewEvent::ModifiersChanged(modifiers),
        ));
    }

    send_transitions
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use winit::event::DeviceId;

    use super::*;

    /// The parent of each id.
    struct Tree(HashMap<i32, i32>);

    impl PathResolver<i32> for Tree {
        fn parent(&self, id: &i32) -> Option<i32> {
            self.0.get(id).copied()
        }
    }

    fn transition_signature(transitions: Vec<TargetedEvent<i32>>) -> Vec<(i32, &'static str)> {
        transitions
            .into_iter()
            .map(|TargetedEvent(target, event)| {
                let kind = match event {
                    ViewEvent::Focused(true) => "FocusIn",
                    ViewEvent::Focused(false) => "FocusOut",
                    ViewEvent::CursorEntered { .. } => "CursorEntered",
                    ViewEvent::CursorLeft { .. } => "CursorLeft",
                    ViewEvent::ModifiersChanged(_) => "ModifiersChanged",
                    _ => "Other",
                };
                (target, kind)
            })
            .collect()
    }

    fn tree_with_shared_root() -> Tree {
        Tree(HashMap::from([(2, 1), (3, 2), (4, 1), (5, 4)]))
    }

    #[test]
    fn keyboard_focus_change_adds_enter_exit_and_modifiers_tail() {
        let tree = tree_with_shared_root();
        let transitions = convert_to_targeted_events(
            [EventTransition::ChangeKeyboardFocus {
                from: Some(3),
                to: Some(5),
            }],
            Modifiers::default(),
            &tree,
        );

        assert_eq!(
            transition_signature(transitions),
            vec![
                (3, "FocusOut"),
                (2, "FocusOut"),
                (4, "FocusIn"),
                (5, "FocusIn"),
                (5, "ModifiersChanged"),
            ]
        );
    }

    #[test]
    fn pointer_focus_change_also_includes_modifiers_tail() {
        let tree = tree_with_shared_root();
        let transitions = convert_to_targeted_events(
            [EventTransition::ChangePointerFocus {
                from: Some((3, DeviceId::dummy())),
                to: Some((5, DeviceId::dummy())),
            }],
            Modifiers::default(),
            &tree,
        );

        assert_eq!(
            transition_signature(transitions),
            vec![
                (3, "CursorLeft"),
                (2, "CursorLeft"),
                (4, "CursorEntered"),
                (5, "CursorEntered"),
                (5, "ModifiersChanged"),
            ]
        );
    }

    #[test]
    fn none_to_none_focus_change_produces_no_transitions() {
        let tree = tree_with_shared_root();
        let transitions = convert_to_targeted_events(
            [EventTransition::ChangeKeyboardFocus {
                from: None,
                to: None,
            }],
            Modifiers::default(),
            &tree,
        );

        assert!(transitions.is_empty());
    }
}
