//! Pure 3D arrangement rules: the `Layouter` trait and the reusable layouters any control can use
//! (ADR 0046, ADR 0052).

mod layered;
mod scale_to_fit;
mod stack;

use std::fmt;

use massive_geometry::{Quaternion, Transform, Vector3};

pub use layered::*;
pub use scale_to_fit::*;
pub use stack::*;

use crate::{ChildPlacement, MeasuredLayout, Placement, Rect};

/// The rule of an arrangement: it turns the children's measured sizes into the arrangement's own
/// measured size and the children's placements (ADR 0046).
///
/// A layouter holds only the arrangement's inputs and recomputes all children in every pass, so
/// the layout processor can skip an arrangement whose layouter and child measurements are unchanged.
pub trait Layouter: fmt::Debug {
    /// Computes the size the arrangement needs for children of these measurements.
    fn measure(&self, children: &[MeasuredLayout<3>]) -> MeasuredLayout<3>;

    /// Places each child in the arrangement's local `(0, 0, 0)..parent_size` box.
    fn place(&self, children: ChildPlacement<'_, Transform, 3>);
}

/// Returns the placement of a child box at `rect`, scaled by `scale` around the box's center.
///
/// Every placement's transform is pivoted at its box's center, so it moves the center to its place
/// in the parent (ADR 0052).
fn placement_at(rect: Rect<3>, scale: f64) -> Placement<Transform, 3> {
    let center = Vector3::from_array(
        [0, 1, 2].map(|axis| f64::from(rect.offset[axis]) + f64::from(rect.size[axis]) * 0.5),
    );
    Placement::new(Transform::new(center, Quaternion::IDENTITY, scale), rect)
}

/// Returns the offset that centers an extent of `child` in an extent of `parent`, rounded down so
/// a child larger than the parent overflows it evenly.
fn centered_offset(parent: u32, child: u32) -> i32 {
    (i64::from(parent) - i64::from(child)).div_euclid(2) as i32
}

/// Measures and places `children` the way the layout processor does, with the arrangement placed
/// at `parent_size`.
#[cfg(test)]
fn placements_of(
    layouter: &impl Layouter,
    parent_size: crate::Size<3>,
    children: &[MeasuredLayout<3>],
) -> Vec<Placement<Transform, 3>> {
    let measured_size = layouter.measure(children).size;
    let mut placements = vec![Placement::new(Transform::IDENTITY, Rect::EMPTY); children.len()];
    layouter.place(ChildPlacement::new(
        parent_size,
        measured_size,
        children,
        &mut placements,
    ));
    placements
}
