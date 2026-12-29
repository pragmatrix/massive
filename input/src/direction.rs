use serde::{Deserialize, Serialize};

/// A direction on the screen, such as the one of an arrow key.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}
