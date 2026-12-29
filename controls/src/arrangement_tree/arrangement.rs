use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use massive_layout::{ArrangementLayouter, ChildIndex, MeasuredLayout};

use super::LayoutItem;
use super::tree::with_tree;

/// A layout item that arranges other items by a rule `L`, such as a stack or a matrix.
#[derive(Debug)]
pub struct Arrangement<L> {
    item: LayoutItem,
    /// The tree holds the rule itself.
    rule: PhantomData<fn(L)>,
}

impl<L: ArrangementLayouter> Arrangement<L> {
    pub fn new(rule: L) -> Self {
        Self {
            item: with_tree(|tree| tree.create_arrangement(Box::new(rule))),
            rule: PhantomData,
        }
    }

    /// Changes the rule and lays the arrangement out again in the next run.
    ///
    /// `change` must not touch any layout item, which panics.
    pub fn update(&mut self, change: impl FnOnce(&mut L)) {
        with_tree(|tree| tree.update_rule(self.item.to_ref(), change));
    }

    /// Calls `read` with the rule and the sizes of the children, in order.
    ///
    /// Returns `None` while a child has not been measured yet, which the next run does.
    ///
    /// `read` must not touch any layout item, which panics.
    pub fn read<R>(&self, read: impl FnOnce(&L, &[MeasuredLayout<3>]) -> R) -> Option<R> {
        with_tree(|tree| tree.read_rule(self.item.to_ref(), read))
    }

    /// Inserts `child`, or moves it here from where it was.
    ///
    /// `index` counts the children without `child`, and `input` is what the rule needs to know
    /// about it, such as its position.
    ///
    /// Panics if the arrangement is inside `child`.
    pub fn insert_at(&mut self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        with_tree(|tree| {
            tree.insert_at::<L>(self.item.to_ref(), index, child.to_ref(), input);
        });
    }

    /// Changes what the rule knows about `child`, such as its position after a swap.
    pub fn set_child_input(&mut self, child: &LayoutItem, input: L::ChildInput) {
        with_tree(|tree| tree.set_child_input::<L>(self.item.to_ref(), child.to_ref(), input));
    }

    pub fn child_count(&self) -> usize {
        with_tree(|tree| tree.child_count(self.item.to_ref()))
    }
}

impl<L> Deref for Arrangement<L> {
    type Target = LayoutItem;

    fn deref(&self) -> &LayoutItem {
        &self.item
    }
}

impl<L> DerefMut for Arrangement<L> {
    fn deref_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }
}
