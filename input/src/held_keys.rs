use std::collections::HashMap;

use winit::event::ElementState;
use winit::keyboard::PhysicalKey;

use crate::{KeyEvent, ViewEvent};

/// The keys that an application saw pressed and not released yet.
#[derive(Debug, Default)]
pub struct HeldKeys(HashMap<PhysicalKey, ViewEvent>);

impl HeldKeys {
    /// Hands `event` to `deliver` so that every release there matches a press.
    ///
    /// Drops the release of a key that is not held, and releases all held keys before the event
    /// that says that the focus is lost.
    pub fn match_releases(&mut self, event: ViewEvent, mut deliver: impl FnMut(ViewEvent)) {
        match &event {
            ViewEvent::KeyboardInput { event: key, .. } => match key.state {
                ElementState::Pressed => {
                    // A repeat replaces the press, so the release is synthesized from the latest.
                    self.0.insert(key.physical_key, event.clone());
                }
                ElementState::Released => {
                    // Without a press, the application would see a stray release, such as that of
                    // a shortcut whose press was consumed before it.
                    if self.0.remove(&key.physical_key).is_none() {
                        return;
                    }
                }
            },
            ViewEvent::Focused(false) => {
                // The keys come up after the focus moved on, and would stay held here.
                for (_, press) in self.0.drain() {
                    deliver(synthesized_release(press));
                }
            }
            ViewEvent::Resized(_)
            | ViewEvent::RedrawRequested
            | ViewEvent::CloseRequested
            | ViewEvent::DroppedFile(_)
            | ViewEvent::HoveredFile(_)
            | ViewEvent::HoveredFileCancelled
            | ViewEvent::Focused(true)
            | ViewEvent::Occluded(_)
            | ViewEvent::ModifiersChanged(_)
            | ViewEvent::Ime(_)
            | ViewEvent::CursorMoved { .. }
            | ViewEvent::CursorEntered { .. }
            | ViewEvent::CursorLeft { .. }
            | ViewEvent::MouseWheel { .. }
            | ViewEvent::MouseInput { .. } => {}
        }
        deliver(event);
    }
}

/// Returns the release of the key that `press` pressed, for when its own release will not arrive.
fn synthesized_release(press: ViewEvent) -> ViewEvent {
    let ViewEvent::KeyboardInput {
        device_id, event, ..
    } = press
    else {
        panic!("A held key is not a key event: {press:?}");
    };
    ViewEvent::KeyboardInput {
        device_id,
        event: KeyEvent {
            state: ElementState::Released,
            repeat: false,
            text: None,
            ..event
        },
        is_synthetic: true,
    }
}

#[cfg(test)]
mod tests {
    use winit::event::DeviceId;
    use winit::keyboard::{Key, KeyCode, KeyLocation};

    use super::*;

    const A: PhysicalKey = PhysicalKey::Code(KeyCode::KeyA);
    const T: PhysicalKey = PhysicalKey::Code(KeyCode::KeyT);

    #[test]
    fn a_release_without_its_press_is_dropped() {
        let mut held_keys = HeldKeys::default();
        // The press of Cmd+T was consumed as a shortcut.
        assert!(delivered(&mut held_keys, key(T, ElementState::Released)).is_empty());

        delivered(&mut held_keys, key(A, ElementState::Pressed));
        assert_eq!(
            delivered(&mut held_keys, key(A, ElementState::Released)).len(),
            1
        );
        assert!(delivered(&mut held_keys, key(A, ElementState::Released)).is_empty());
    }

    #[test]
    fn losing_the_focus_releases_the_held_keys_first() {
        let mut held_keys = HeldKeys::default();
        delivered(&mut held_keys, key(A, ElementState::Pressed));

        let events = delivered(&mut held_keys, ViewEvent::Focused(false));
        let [
            ViewEvent::KeyboardInput {
                event: release,
                is_synthetic: true,
                ..
            },
            ViewEvent::Focused(false),
        ] = events.as_slice()
        else {
            panic!("Expected the release before the focus loss: {events:?}");
        };
        assert_eq!(release.physical_key, A);
        assert_eq!(release.state, ElementState::Released);
        // The physical release arrives after the focus moved on.
        assert!(delivered(&mut held_keys, key(A, ElementState::Released)).is_empty());
    }

    fn key(physical_key: PhysicalKey, state: ElementState) -> ViewEvent {
        ViewEvent::KeyboardInput {
            device_id: DeviceId::dummy(),
            event: KeyEvent {
                physical_key,
                logical_key: Key::Character("a".into()),
                text: None,
                location: KeyLocation::Standard,
                state,
                repeat: false,
                key_without_modifiers: None,
            },
            is_synthetic: false,
        }
    }

    fn delivered(held_keys: &mut HeldKeys, event: ViewEvent) -> Vec<ViewEvent> {
        let mut events = Vec::new();
        held_keys.match_releases(event, |event| events.push(event));
        events
    }
}
