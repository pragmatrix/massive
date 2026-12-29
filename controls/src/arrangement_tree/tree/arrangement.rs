use std::any::Any;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use massive_layout::{ArrangementLayouter, ChildIndex, MeasuredLayout};

use super::{
    ArrangementTree, LayoutItem, LayoutItemKind, Link, children_and_layouter, index_of, with_tree,
};

/// A layout item that arranges other items with the layouter `L`, such as a stack or a matrix.
#[derive(Debug)]
pub struct Arrangement<L> {
    item: LayoutItem,
    /// The tree holds the layouter itself.
    layouter: PhantomData<fn(L)>,
}

impl<L: ArrangementLayouter> Arrangement<L> {
    /// Creates an arrangement that is not attached yet.
    pub fn new(layouter: L) -> Self {
        let kind = LayoutItemKind::Arrangement {
            measured: None,
            layouter: Box::new(layouter),
            children: Vec::new(),
            needs_place: false,
        };
        let item = with_tree(|tree| {
            let item = tree.create_record(kind);
            tree.mark_changed(item.item.key());
            item
        });
        Self {
            item,
            layouter: PhantomData,
        }
    }

    /// Changes the layouter and lays the arrangement out again in the next run.
    ///
    /// `change` must not touch any layout item, which panics.
    pub fn update(&mut self, change: impl FnOnce(&mut L)) {
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            let (_, layouter) = children_and_layouter(&mut tree.records[key]);
            change(layouter_as(layouter));
            tree.mark_changed(key);
        });
    }

    /// Calls `read` with the layouter and the sizes of the children, in order.
    ///
    /// Returns `None` while a child has not been measured yet, which the next run does.
    ///
    /// `read` must not touch any layout item, which panics.
    pub fn read<R>(&self, read: impl FnOnce(&L, &[MeasuredLayout<3>]) -> R) -> Option<R> {
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            let ArrangementTree {
                records, scratch, ..
            } = tree;
            let measurements = scratch.child_measurements(records, key)?;
            let (_, layouter) = children_and_layouter(&mut records[key]);
            Some(read(layouter_as(layouter), measurements))
        })
    }

    /// Calls `read` with the layouter, also before a layout run has measured the children.
    ///
    /// Without it, the neighbor of a child could not be found until a layout run has measured all
    /// children.
    ///
    /// `read` must not touch any layout item, which panics.
    pub(crate) fn read_layouter<R>(&self, read: impl FnOnce(&L) -> R) -> R {
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            let (_, layouter) = children_and_layouter(&mut tree.records[key]);
            read(layouter_as(layouter))
        })
    }

    /// Inserts `child`, or moves it here from where it was.
    ///
    /// `index` counts the children without `child`, and `input` is what the layouter needs to know
    /// about it, such as its position.
    ///
    /// Panics if the arrangement is inside `child`.
    pub fn insert_at(&mut self, index: ChildIndex, child: &mut LayoutItem, input: L::ChildInput) {
        with_tree(|tree| {
            let parent = tree.live_key(self.item.to_ref());
            let child = tree.live_key(child.to_ref());
            tree.records.assert_no_cycle(child, Some(parent), None);
            tree.unlink(child);
            let (children, layouter) = children_and_layouter(&mut tree.records[parent]);
            assert!(
                *index <= children.len(),
                "Index {} is past the end of an arrangement of {} children",
                *index,
                children.len()
            );
            children.insert(*index, child);
            layouter_as::<L>(layouter).child_inserted(index, input);
            tree.records.replace_link(child, Link::Contained { parent });
            tree.next_run.relinked.push(child);
            tree.mark_changed(parent);
        });
    }

    /// Changes what the layouter knows about `child`, such as its position after a swap.
    pub fn set_child_input(&mut self, child: &LayoutItem, input: L::ChildInput) {
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            let child = tree.live_key(child.to_ref());
            let (children, layouter) = children_and_layouter(&mut tree.records[key]);
            let index = index_of(children, child)
                .unwrap_or_else(|| panic!("The layout item is not a child of this arrangement"));
            // A layouter has no call for a changed input, so the child leaves and enters again.
            let layouter = layouter_as::<L>(layouter);
            layouter.child_removed(index);
            layouter.child_inserted(index, input);
            tree.mark_changed(key);
        });
    }

    /// Returns the layout item, which keeps the layouter and the children until it is dropped.
    ///
    /// Without it, an owner would have to name the type of the layouter in its own type.
    pub(crate) fn into_layout_item(self) -> LayoutItem {
        self.item
    }

    pub fn child_count(&self) -> usize {
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            tree.records[key].kind.children().len()
        })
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

/// Returns `layouter` as its concrete type.
fn layouter_as<'a, L: Any>(layouter: &'a mut (dyn ArrangementLayouter + 'static)) -> &'a mut L {
    let layouter: &mut dyn Any = layouter;
    layouter
        .downcast_mut()
        .expect("An arrangement's layouter has the type its handle names")
}
