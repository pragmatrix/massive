use std::any::Any;
use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use massive_layout::{ArrangementRule, ChildIndex, MeasuredLayout};

use super::arrangement_tree::with_tree;
use super::{LayoutItem, LayoutItemRef};

/// A layout item whose rule arranges children. It dereferences to its `LayoutItem`, mutably too.
///
/// The tree holds the rule, so a layout run reads it without calling into the control. The type
/// parameter only lets the handle hand out the rule as the type the control created it with.
#[derive(Debug)]
pub struct Arrangement<L> {
    item: LayoutItem,
    rule: PhantomData<fn(L)>,
}

impl<L: ArrangementRule + Any> Arrangement<L> {
    pub fn new(rule: L) -> Self {
        Self {
            item: LayoutItem::owning(with_tree(|tree| tree.create_arrangement(Box::new(rule)))),
            rule: PhantomData,
        }
    }

    /// Changes the rule's inputs in place and marks the arrangement as changed. `change` runs
    /// while the tree is borrowed, so it must only set inputs, and touching, creating, or dropping
    /// a layout item inside it panics.
    pub fn update(&mut self, change: impl FnOnce(&mut L)) {
        with_tree(|tree| tree.update_rule(self.item.to_ref(), change));
    }

    /// Reads the rule and its children's measured sizes, such as for a matrix's area box. `read`
    /// runs while the tree is borrowed, so it must only read, and touching, creating, or dropping
    /// a layout item inside it panics.
    ///
    /// Returns `None` while a child has no measured size yet, which is a child arrangement created
    /// since the last run, because the next run measures it.
    pub fn read<R>(&self, read: impl FnOnce(&L, &[MeasuredLayout<3>]) -> R) -> Option<R> {
        with_tree(|tree| tree.read_rule(self.item.to_ref(), read))
    }

    /// Makes `child` the child at `index`, counted after the child left its old place, and
    /// returns its owner to the default. Panics if that would close a cycle.
    pub fn insert_at(&mut self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        self.to_arrangement_ref().insert_at(index, child, input);
    }

    /// Inserts an outpost and names its owner in one call.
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

    /// Changes the input the rule keeps for `child`, such as a slot position after a swap.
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

/// Names another control's arrangement, so a control can insert children into it.
///
/// `Clone`, `Copy`, and `Debug` are implemented by hand, because derives would require them of the
/// rule.
pub struct ArrangementRef<L> {
    item: LayoutItemRef,
    rule: PhantomData<fn(L)>,
}

impl<L: ArrangementRule + Any> ArrangementRef<L> {
    pub fn insert_at(self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        with_tree(|tree| tree.insert_at::<L>(self.item, index, child.to_ref(), input, None));
    }

    /// Inserts an outpost and names its owner in one call.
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
