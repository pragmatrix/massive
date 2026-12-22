//! What the desktop knows about the view an instance shows. It is dropped with the view, so nothing
//! kept about a view outlives it.

use std::collections::HashMap;

use winit::event::ElementState;
use winit::keyboard::PhysicalKey;
use winit::window::CursorIcon;

use massive_applications::{KeyEvent, ViewEvent, ViewId};
use massive_geometry::Rect;

/// The view an instance shows, as far as the desktop has to know it.
#[derive(Debug)]
pub struct ViewState {
    id: ViewId,
    /// What the window shows while the view is focused.
    pub window_state: ViewWindowState,
    held_keys: HeldKeys,
}

impl ViewState {
    pub fn new(id: ViewId) -> Self {
        Self {
            id,
            window_state: ViewWindowState::default(),
            held_keys: HeldKeys::default(),
        }
    }

    pub fn id(&self) -> ViewId {
        self.id
    }

    /// The events the view receives for `event`, with every key release matched by a press.
    ///
    /// Without pairing, a view sees the release of a shortcut whose press the desktop consumed
    /// (Cmd+T), and a key held while the focus moves comes up in another view. Applications that
    /// track held keys, such as terminals reporting releases, would see stray releases or keys
    /// stuck down; so unmatched releases are dropped, and losing the focus releases held keys.
    pub fn pair_key_events(&mut self, event: ViewEvent) -> Vec<ViewEvent> {
        match &event {
            ViewEvent::KeyboardInput { event: key, .. } => {
                let physical_key = key.physical_key;
                match key.state {
                    ElementState::Pressed => {
                        self.held_keys.pressed(physical_key, event.clone());
                        vec![event]
                    }
                    ElementState::Released => {
                        if self.held_keys.released(physical_key) {
                            vec![event]
                        } else {
                            Vec::new()
                        }
                    }
                }
            }
            ViewEvent::Focused(false) => {
                let mut events: Vec<ViewEvent> = self
                    .held_keys
                    .drain()
                    .into_iter()
                    .map(synthesized_release)
                    .collect();
                events.push(event);
                events
            }
            _ => vec![event],
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ViewWindowState {
    pub title: String,
    pub cursor: CursorIcon,
    /// View-local text input area; `Some` enables the IME while the view is focused.
    pub ime_area: Option<Rect>,
}

/// A held key's release, delivered when the view loses the focus before the key comes up.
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

/// The presses a view received and has not seen released yet.
#[derive(Debug, Default)]
struct HeldKeys(HashMap<PhysicalKey, ViewEvent>);

impl HeldKeys {
    /// A repeat replaces the press, so the release is synthesized from the latest one.
    fn pressed(&mut self, key: PhysicalKey, press: ViewEvent) {
        self.0.insert(key, press);
    }

    /// Whether the view received the press this release belongs to.
    fn released(&mut self, key: PhysicalKey) -> bool {
        self.0.remove(&key).is_some()
    }

    /// The view loses the focus, so the releases of its held keys are due now.
    fn drain(&mut self) -> Vec<ViewEvent> {
        self.0.drain().map(|(_, press)| press).collect()
    }
}

#[cfg(test)]
mod tests {
    use winit::event::DeviceId;
    use winit::keyboard::{Key, KeyCode, KeyLocation};

    use super::*;

    const A: PhysicalKey = PhysicalKey::Code(KeyCode::KeyA);
    const T: PhysicalKey = PhysicalKey::Code(KeyCode::KeyT);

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

    #[test]
    fn a_release_without_its_press_is_dropped() {
        let mut view = ViewState::new(ViewId::new());
        // The desktop consumed the press of Cmd+T.
        assert!(
            view.pair_key_events(key(T, ElementState::Released))
                .is_empty()
        );

        view.pair_key_events(key(A, ElementState::Pressed));
        assert_eq!(
            view.pair_key_events(key(A, ElementState::Released)).len(),
            1
        );
        assert!(
            view.pair_key_events(key(A, ElementState::Released))
                .is_empty()
        );
    }

    #[test]
    fn losing_the_focus_releases_the_held_keys_first() {
        let mut view = ViewState::new(ViewId::new());
        view.pair_key_events(key(A, ElementState::Pressed));

        let events = view.pair_key_events(ViewEvent::Focused(false));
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
        assert!(
            view.pair_key_events(key(A, ElementState::Released))
                .is_empty()
        );
    }
}
