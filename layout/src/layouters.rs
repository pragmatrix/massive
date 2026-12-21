//! Pure 3D arrangement rules: the `Layouter` trait and the reusable layouters any control can use
//! (ADR 0046, ADR 0052).

mod layered;
mod stack;

use std::any::Any;
use std::fmt;

use derive_more::{Deref, From, Into};
use massive_geometry::{Transform, Vector3};

pub use layered::*;
pub use stack::*;

use crate::{ChildPlacement, MeasuredLayout, Placement, Rect};

/// The rule of an arrangement: it turns the children's measured sizes into the arrangement's own
/// measured size and the children's placements (ADR 0046).
///
/// A layouter holds only the arrangement's inputs and recomputes all children in every run, so a
/// layout run can skip an arrangement whose layouter and child measurements are unchanged. It is
/// `Send`, because the arrangement tree that holds it belongs to a task that may move between
/// threads.
pub trait Layouter: fmt::Debug + Send {
    /// Computes the size the arrangement needs for children of these measurements.
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3>;

    /// Places each child in the arrangement's local `(0, 0, 0)..parent_size` box.
    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch);
}

/// A layouter as an arrangement uses it, together with the input it keeps for each child
/// (ADR 0052).
///
/// The arrangement tree calls it on every way a child enters or leaves, so the inputs stay in line
/// with the children without the control keeping the two in step.
///
/// The tree holds rules of every type as `dyn ArrangementRule`. What names the child input needs a
/// sized rule, because a trait object has no single input type, and `Any` turns the rule back into
/// the type its arrangement's handle names.
pub trait ArrangementRule: Layouter + Any {
    /// What the rule keeps for each child, such as a matrix's slot position. `()` for a rule that
    /// treats its children alike.
    type ChildInput
    where
        Self: Sized;

    /// Records the input of a child that entered at `index`.
    ///
    /// It has no default, so a rule with a real per-child input cannot drop it by accident.
    fn child_inserted(&mut self, index: ChildIndex, input: Self::ChildInput)
    where
        Self: Sized;

    /// Forgets the input of the child that left `index`.
    fn child_removed(&mut self, index: ChildIndex);
}

/// A child's place in its arrangement's child order, counted from 0. It is kept apart from a
/// rule's `ChildInput`, which for a matrix is a slot position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, From, Into, Deref)]
pub struct ChildIndex(usize);

/// Buffers a layout run lends to every layouter call, so a layouter that needs intermediate
/// arrays allocates none per run (ADR 0052).
///
/// One set serves all arrangements and keeps nothing between calls, so a layouter computes again in
/// `place` what `measure` derived. It holds no buffers yet, because no layouter needs any.
#[derive(Debug, Default)]
pub struct LayoutScratch {}

/// Returns the placement of a child box at `rect`.
///
/// Every placement's transform is pivoted at its box's center, so it moves the center to its place
/// in the parent (ADR 0052).
fn placement_at(rect: Rect<3>) -> Placement<Transform, 3> {
    let center = Vector3::from_array(
        [0, 1, 2].map(|axis| f64::from(rect.offset[axis]) + f64::from(rect.size[axis]) * 0.5),
    );
    Placement::new(Transform::from_translation(center), rect)
}

/// Returns the offset that centers an extent of `child` in an extent of `parent`, rounded down so
/// a child larger than the parent overflows it evenly.
fn centered_offset(parent: u32, child: u32) -> i32 {
    (i64::from(parent) - i64::from(child)).div_euclid(2) as i32
}

/// Measures and places `children` the way a layout run does, with the arrangement placed
/// at `parent_size`.
#[cfg(test)]
fn placements_of(
    layouter: &impl Layouter,
    parent_size: crate::Size<3>,
    children: &[MeasuredLayout<3>],
) -> Vec<Placement<Transform, 3>> {
    let mut scratch = LayoutScratch::default();
    let measured_size = layouter.measure(children, &mut scratch).size;
    let mut placements = vec![Placement::new(Transform::IDENTITY, Rect::EMPTY); children.len()];
    layouter.place(
        ChildPlacement::new(parent_size, measured_size, children, &mut placements),
        &mut scratch,
    );
    placements
}
