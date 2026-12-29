//! The assembled control, which does what is the same for all controls (ADR 0055).

mod any_control;
mod control_children_layouter;
mod control_layout;
#[cfg(test)]
mod tests;
mod walks;

pub use any_control::AnyControl;
pub use control_layout::{ControlLayout, ControlLayoutMember, assemble_control};
pub use walks::ControlPath;

use std::ops::{Index, IndexMut};

use rustc_hash::FxHashMap;

use massive_input::Direction;
use massive_layout::{ChildIndex, MeasuredLayout};

use control_children_layouter::ControlChildrenLayouter;

use crate::arrangement_tree::{Arrangement, LayoutItem, LayoutItemRef, Resizes};
use crate::child_layouter::{ChildLayouter, ControlLayoutInputs};
use crate::control_behavior::{ControlBehavior, ControlDomain};
use crate::control_part::ControlPart;

/// Identifies a control for as long as it lives, wherever it moves.
///
/// The focus and the pointer keep it instead of a reference, which would borrow the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ControlId(LayoutItemRef);

impl ControlId {
    /// Returns the outermost layout item of the control, such as to read where it is shown.
    pub fn layout_item(self) -> LayoutItemRef {
        self.0
    }
}

/// A control: its parts, its child controls, and its layout.
///
/// It does what is the same for all controls, so that their parts do not have to.
#[derive(Debug)]
pub struct Control<C: ControlBehavior<D>, D: ControlDomain> {
    /// The parts, which are only reached through this field.
    pub content: C,
    pub children: ControlChildren<C, D>,
    /// Holds the members of the layout. The control is identified by it.
    outer_item: LayoutItem,
    /// The parts that the layout named, for the size walk to find them in `content`.
    placed_parts: Vec<PlacedPart<C>>,
}

/// Returns a part of a control's parts struct.
///
/// A layout names a part by this function, because it cannot keep a reference to it.
type PartAccess<C> = fn(&mut C) -> &mut dyn ControlPart;

/// A part that the layout of a control named, for the size walk to find it again.
#[derive(Debug)]
struct PlacedPart<C> {
    part: PartAccess<C>,
    /// The part's layout item, so the size walk notices when another part took its place.
    item: LayoutItemRef,
}

impl<C: ControlBehavior<D>, D: ControlDomain> Control<C, D> {
    pub fn id(&self) -> ControlId {
        ControlId(self.outer_item.to_ref())
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> ControlPart for Control<C, D> {
    fn layout_item(&self) -> LayoutItemRef {
        self.outer_item.to_ref()
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.outer_item
    }

    /// Passes the new sizes on to the parts and the children.
    ///
    /// Panics when it finds another part or child than the one that was placed.
    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if !resizes.affects(&self.outer_item) {
            return;
        }
        for PlacedPart { part, item } in &self.placed_parts {
            let part = part(&mut self.content);
            assert_eq!(
                part.layout_item(),
                *item,
                "A part of a control was replaced by another one, which is not in the layout: move \
                 the part or change it instead (ADR 0055)"
            );
            part.apply_layout(resizes);
        }
        self.children.apply_layout(resizes);
    }
}

/// The child controls of a control, in the order in which its child layouter gets them.
///
/// It keeps the controls, their indices, and their layout inputs in step. A [`ChildIndex`] holds
/// until the next child is inserted or taken.
///
/// A child is also reached with `children[index]`. Assigning another control to it is a bug, and
/// the next size walk that reaches the child panics.
///
/// Detaching or anchoring the layout item of a child is a bug, too: the child stays in the list and
/// loses its layout input. Use [`Self::take`] instead.
#[derive(Debug)]
pub struct ControlChildren<C: ControlBehavior<D>, D: ControlDomain> {
    children: Vec<Box<dyn AnyControl<D>>>,
    indices: FxHashMap<ControlId, ChildIndex>,
    /// `None` when the layout does not name the children.
    arrangement: Option<ChildArrangement<C, D>>,
    /// The child that last had the focus.
    last_focused: Option<ControlId>,
}

type ChildArrangement<C, D> =
    Arrangement<ControlChildrenLayouter<ControlLayoutInput<C, D>, ChildLayoutInput<C, D>>>;

/// The panic message when the children are used and have no arrangement.
const NAMED_BY_LAYOUT: &str = "The layout of this control does not name its children: add \
    `ControlLayoutMember::children` to its `ControlLayout` (ADR 0055)";

/// Every function but the ones about the list itself panics if the layout does not name the
/// children.
impl<C: ControlBehavior<D>, D: ControlDomain> ControlChildren<C, D> {
    fn new() -> Self {
        Self {
            children: Vec::new(),
            indices: FxHashMap::default(),
            arrangement: None,
            last_focused: None,
        }
    }

    /// Creates the arrangement that keeps `child_layouter` for all layout runs of the children.
    ///
    /// Returns it for the layout to place. Panics if there is one already.
    fn create_arrangement(
        &mut self,
        child_layouter: Box<AnyChildLayouter<C, D>>,
        input: ControlLayoutInput<C, D>,
    ) -> &mut ChildArrangement<C, D> {
        assert!(
            self.arrangement.is_none(),
            "The layout of a control names its children more than once (ADR 0055)"
        );
        let inputs = ControlLayoutInputs {
            control: input,
            children: Vec::new(),
        };
        self.arrangement
            .insert(Arrangement::new(ControlChildrenLayouter {
                child_layouter,
                inputs,
            }))
    }

    /// Returns the index of a child, or `None` when the control is not one of the children.
    pub fn index_of(&self, control: ControlId) -> Option<ChildIndex> {
        self.indices.get(&control).copied()
    }

    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &dyn AnyControl<D>> {
        self.children.iter().map(|child| &**child)
    }

    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = &mut dyn AnyControl<D>> {
        self.children.iter_mut().map(|child| &mut **child)
    }

    /// Inserts a child before the one at `index`, or behind all others when `index` is `len()`.
    ///
    /// Returns the id of the child. Panics if `index` is larger, or if the layout does not name the
    /// children.
    pub fn insert_at(
        &mut self,
        index: ChildIndex,
        input: ChildLayoutInput<C, D>,
        control: impl Into<Box<dyn AnyControl<D>>>,
    ) -> ControlId {
        let mut control = control.into();
        let id = control.id();
        self.arrangement.as_mut().expect(NAMED_BY_LAYOUT).insert_at(
            index,
            control.layout_item_mut(),
            input,
        );
        self.children.insert(*index, control);
        self.number_children_from(index);
        id
    }

    /// Removes a child without dropping it, so it can move to another control.
    pub fn take(&mut self, index: ChildIndex) -> Box<dyn AnyControl<D>> {
        let mut control = self.children.remove(*index);
        control.layout_item_mut().detach();
        self.indices.remove(&control.id());
        // Otherwise, the child would be remembered again once it comes back.
        self.last_focused
            .take_if(|focused| *focused == control.id());
        self.number_children_from(index);
        control
    }

    /// Finds the child next to `child`, or returns `None` when there is none in that direction.
    ///
    /// Up and down keep to the column of `child`.
    pub fn neighbor(&self, child: ChildIndex, direction: Direction) -> Option<ChildIndex> {
        self.neighbor_in_column(child, direction, None)
    }

    /// Returns the child that last had the focus, itself or through something inside it.
    ///
    /// Returns `None` when no child had it, or when that child was taken.
    pub fn last_focused(&self) -> Option<ChildIndex> {
        self.index_of(self.last_focused?)
    }

    /// Returns what the child layouter knows about the control, such as its column count.
    pub fn control_input(&self) -> ControlLayoutInput<C, D> {
        self.arrangement()
            .read_layouter(|layouter| layouter.inputs.control)
    }

    /// Changes what the child layouter knows about the control.
    ///
    /// `change` must not touch any layout item, which panics.
    pub fn update_input(&mut self, change: impl FnOnce(&mut ControlLayoutInput<C, D>)) {
        self.arrangement
            .as_mut()
            .expect(NAMED_BY_LAYOUT)
            .update(|layouter| change(&mut layouter.inputs.control));
    }

    /// Returns what the child layouter knows about a child, such as its slot position.
    pub fn child_input(&self, child: ChildIndex) -> ChildLayoutInput<C, D> {
        self.arrangement()
            .read_layouter(|layouter| layouter.inputs.children[*child])
    }

    /// Changes what the child layouter knows about a child.
    pub fn set_input(&mut self, child: ChildIndex, input: ChildLayoutInput<C, D>) {
        self.arrangement
            .as_mut()
            .expect(NAMED_BY_LAYOUT)
            .update(|layouter| layouter.inputs.children[*child] = input);
    }

    /// Returns the size that all children together ask for, or `None` before the first layout run.
    pub fn measured(&self) -> Option<MeasuredLayout<3>> {
        self.arrangement().measured()
    }

    /// Returns the layout item that holds all children.
    ///
    /// Without it, nothing could be placed relative to the children as a whole, such as a
    /// selection.
    pub fn layout_item(&self) -> LayoutItemRef {
        self.arrangement().to_ref()
    }

    /// Finds the child next to `child`, where up and down keep to `column` if there is one.
    ///
    /// Without `column`, passing a shorter row would move the focus to another column.
    fn neighbor_in_column(
        &self,
        child: ChildIndex,
        direction: Direction,
        column: Option<u32>,
    ) -> Option<ChildIndex> {
        self.arrangement().read_layouter(|layouter| {
            layouter
                .child_layouter
                .neighbor(&layouter.inputs, child, direction, column)
        })
    }

    /// See [`ChildLayouter::column_of`].
    fn column_of(&self, child: ChildIndex) -> Option<u32> {
        self.arrangement()
            .read_layouter(|layouter| layouter.child_layouter.column_of(&layouter.inputs, child))
    }

    fn remember_focused(&mut self, child: ChildIndex) {
        self.last_focused = Some(self.children[*child].id());
    }

    /// Passes `resizes` on to the children that it affects.
    ///
    /// Panics when it finds another child than the one that was inserted.
    fn apply_layout(&mut self, resizes: &mut Resizes) {
        let is_affected = |arrangement: &ChildArrangement<C, D>| resizes.affects(arrangement);
        if !self.arrangement.as_ref().is_some_and(is_affected) {
            return;
        }
        // Whichever is shorter, so that a new size for one of many children does not visit them all.
        if resizes.item_count() < self.children.len() {
            for position in 0..resizes.item_count() {
                if let Some(index) = self.index_of(ControlId(resizes.item_at(position))) {
                    self.apply_layout_to_child(index, resizes);
                }
            }
        } else {
            for index in 0..self.children.len() {
                self.apply_layout_to_child(index.into(), resizes);
            }
        }
    }

    fn apply_layout_to_child(&mut self, index: ChildIndex, resizes: &mut Resizes) {
        let child = &mut self.children[*index];
        assert_eq!(
            self.indices.get(&child.id()),
            Some(&index),
            "A child of a control was replaced by another one, which is not in the layout: take \
             and insert it instead (ADR 0055)"
        );
        child.apply_layout(resizes);
    }

    /// Corrects the index of the child at `index` and of all behind it.
    fn number_children_from(&mut self, index: ChildIndex) {
        for (position, child) in self.children.iter().enumerate().skip(*index) {
            self.indices.insert(child.id(), position.into());
        }
    }

    fn arrangement(&self) -> &ChildArrangement<C, D> {
        self.arrangement.as_ref().expect(NAMED_BY_LAYOUT)
    }

    /// Calls `read` with the arrangement of the children, for a child layouter that answers more
    /// than [`ChildLayouter`] asks for.
    ///
    /// Returns `None` while a child has not been measured yet. `read` must not touch any layout
    /// item, which panics.
    pub(crate) fn read_arrangement<R>(
        &self,
        read: impl FnOnce(
            &AnyChildLayouter<C, D>,
            &ControlLayoutInputs<ControlLayoutInput<C, D>, ChildLayoutInput<C, D>>,
            &[MeasuredLayout<3>],
        ) -> R,
    ) -> Option<R> {
        self.arrangement()
            .read(|layouter, sizes| read(&*layouter.child_layouter, &layouter.inputs, sizes))
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> Index<ChildIndex> for ControlChildren<C, D> {
    type Output = dyn AnyControl<D>;

    fn index(&self, index: ChildIndex) -> &Self::Output {
        &*self.children[*index]
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> IndexMut<ChildIndex> for ControlChildren<C, D> {
    fn index_mut(&mut self, index: ChildIndex) -> &mut Self::Output {
        &mut *self.children[*index]
    }
}

/// What the child layouter of `C` needs to know about the control.
pub type ControlLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ControlLayoutInput;
/// What the child layouter of `C` needs to know about each child.
pub type ChildLayoutInput<C, D> =
    <<C as ControlBehavior<D>>::ChildLayouter as ChildLayouter>::ChildLayoutInput;

/// Any child layouter that takes the inputs of the control `C`.
///
/// Without it, the type of a control would fix its child layouter, and a layout could not choose
/// another one.
type AnyChildLayouter<C, D> = dyn ChildLayouter<
        ControlLayoutInput = ControlLayoutInput<C, D>,
        ChildLayoutInput = ChildLayoutInput<C, D>,
    >;
