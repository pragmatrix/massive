//! What a control needs to lay itself out and to draw itself.
//!
//! Import with `use massive_controls::prelude::*;`.

pub use massive_animation::Movement;
pub use massive_context::{TaskMovement, TaskShaper, movement};
pub use massive_geometry::{Size, SizePx, Vector3};
pub use massive_layout::Size as LayoutSize;
pub use massive_motion::{Animated, AnimationProgress};
pub use massive_scene::prelude::*;
pub use massive_shapes::{self as shapes, IntoShape, Shape, Size as SizeExt};

pub use crate::arrangement_tree::{
    Anchoring, Arrangement, LayoutItem, LayoutItemEntrance, LayoutItemRef, Leaf, Resizes,
};
pub use crate::control_part::ControlPart;
