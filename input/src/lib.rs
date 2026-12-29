//! Most of the code here was taken from the BS2 project.
mod direction;
mod event;
mod event_aggregator;
mod event_history;
mod event_history_detect;
mod event_manager;
mod held_keys;
mod input_event;
mod key_event;
mod mouse_gesture;
mod sensor;
mod tracker;
mod view_event;

pub use direction::Direction;
pub use event::*;
pub use event_aggregator::*;
pub use event_manager::*;
pub use held_keys::HeldKeys;
pub use input_event::*;
pub use key_event::*;
pub use mouse_gesture::*;
pub use sensor::*;
pub use tracker::*;
pub use view_event::*;

use winit::event::{DeviceId, MouseButton, WindowEvent};

pub trait DeviceIdExtensions {
    fn sensor(self, button: MouseButton) -> ButtonSensor;
}

impl DeviceIdExtensions for DeviceId {
    fn sensor(self, button: MouseButton) -> ButtonSensor {
        ButtonSensor::new(self, button)
    }
}
