use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use massive_layout::{ArrangementRule, ChildIndex, MeasuredLayout};

use super::arrangement_tree::with_tree;
use super::{LayoutItem, LayoutItemRef};

/// A layout item that arranges other items by a rule `L`, such as a stack or a matrix.
#[derive(Debug)]
pub struct Arrangement<L> {
    item: LayoutItem,
    /// The tree holds the rule itself.
    rule: PhantomData<fn(L)>,
}

impl<L: ArrangementRule> Arrangement<L> {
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
    /// about it, such as its slot.
    ///
    /// Panics if the arrangement is inside `child`.
    pub fn insert_at(&mut self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        self.to_arrangement_ref().insert_at(index, child, input);
    }

    /// Inserts `child` as an outpost of `owner`. See [`LayoutItem::owned_by`].
    pub fn insert_outpost(
        &mut self,
        index: ChildIndex,
        child: &mut LayoutItem,
        input: L::ChildInput,
        owner: &LayoutItem,
    ) {
        self.to_arrangement_ref()
            .insert_outpost(index, child, input, owner);
    }

    /// Changes what the rule knows about `child`, such as its slot after a swap.
    pub fn set_child_input(&mut self, child: &LayoutItem, input: L::ChildInput) {
        with_tree(|tree| tree.set_child_input::<L>(self.item.to_ref(), child.to_ref(), input));
    }

    pub fn len(&self) -> usize {
        with_tree(|tree| tree.child_count(self.item.to_ref()))
    }

    pub fn to_arrangement_ref(&self) -> ArrangementRef<L> {
        ArrangementRef {
            item: self.item.to_ref(),
            rule: PhantomData,
        }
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

/// A reference to an arrangement that another control may hold, to insert items into it.
pub struct ArrangementRef<L> {
    item: LayoutItemRef,
    rule: PhantomData<fn(L)>,
}

impl<L: ArrangementRule> ArrangementRef<L> {
    pub fn insert_at(self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        with_tree(|tree| tree.insert_at::<L>(self.item, index, child.to_ref(), input, None));
    }

    /// Inserts `child` as an outpost of `owner`. See [`LayoutItem::owned_by`].
    pub fn insert_outpost(
        self,
        index: ChildIndex,
        child: &mut LayoutItem,
        input: L::ChildInput,
        owner: &LayoutItem,
    ) {
        let (child, owner) = (child.to_ref(), Some(owner.to_ref()));
        with_tree(|tree| tree.insert_at::<L>(self.item, index, child, input, owner));
    }
}

// Implemented by hand, because a derive would demand the traits of `L` too.
impl<L> Clone for ArrangementRef<L> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<L> Copy for ArrangementRef<L> {}

impl<L> fmt::Debug for ArrangementRef<L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArrangementRef")
            .field("item", &self.item)
            .finish()
    }
}
