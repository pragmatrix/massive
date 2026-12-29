//! The [`Layouter`] trait, and layouters for any control to use (ADR 0046, ADR 0052).

mod layered;
mod stack;

use std::any::Any;
use std::fmt;

use derive_more::{Deref, From, Into};
use massive_geometry::{Transform, Vector3};

pub use layered::*;
pub use stack::*;

use crate::{ChildPlacement, MeasuredLayout, Placement, Rect};

/// Computes the size of an arrangement and where its children go, from the sizes of the children
/// (ADR 0046).
///
/// It must not keep results between calls. A layout run skips an arrangement when neither its
/// layouter nor the size of a child changed.
pub trait Layouter: fmt::Debug + Send {
    /// Computes the size the arrangement asks for.
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3>;

    /// Places the children in a box of `parent_size`, whose origin is at `(0, 0, 0)`.
    fn place(&self, children: ChildPlacement<'_, Transform, 3>, scratch: &mut LayoutScratch);
}

/// A layouter that also knows something about each child, such as its slot in a matrix (ADR 0052).
///
/// The arrangement calls it whenever a child enters or leaves, so its list of inputs always matches
/// the children.
pub trait ArrangementLayouter: Layouter + Any {
    /// What the layouter knows about each child. `()` when it treats all children alike.
    type ChildInput
    where
        Self: Sized;

    /// A child was inserted at `index`.
    fn child_inserted(&mut self, index: ChildIndex, input: Self::ChildInput)
    where
        Self: Sized;

    /// The child at `index` was removed.
    fn child_removed(&mut self, index: ChildIndex);
}

/// The position of a child among the children of its arrangement, counted from 0. It is not a slot
/// position, which a matrix keeps as the `ChildInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, From, Into, Deref)]
pub struct ChildIndex(usize);

/// Buffers that layouters can use for intermediate results, so they do not allocate (ADR 0052).
///
/// They still hold what the last call of any layouter left in them, so clear them before use.
#[derive(Debug, Default)]
pub struct LayoutScratch {
    /// The extents of rows or columns along their axis.
    pub extents: Vec<u32>,
    /// Where each row or column starts.
    pub starts: Vec<i32>,
}

/// Returns the placement that puts a child at `rect`. Its transform moves the child's center.
fn placement_at(rect: Rect<3>) -> Placement<Transform, 3> {
    let center = Vector3::from_array(
        [0, 1, 2].map(|axis| f64::from(rect.offset[axis]) + f64::from(rect.size[axis]) * 0.5),
    );
    Placement::new(Transform::from_translation(center), rect)
}

/// Returns the offset that centers `child` in `parent`. It is negative when the child is larger.
fn centered_offset(parent: u32, child: u32) -> i32 {
    (i64::from(parent) - i64::from(child)).div_euclid(2) as i32
}

/// Measures and places `children` in an arrangement that got `parent_size`.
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
