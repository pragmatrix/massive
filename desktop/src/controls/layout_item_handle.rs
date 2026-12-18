use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::Transform;
use massive_layout::{Layouter, MeasuredLayout};
use massive_scene::{Id, Location, LocationParent, ReservedId};

use super::current_layout;
use super::{Entry, LayoutChange, LayoutItem, LayoutItemChange, LayoutItemContent, PlacementMode};

/// The single owner of one layout item, which queues a layout change for each mutation of the item
/// and for its drop.
///
/// Its construction reserves the item's scene location, so a control attaches visuals and child
/// locations to `location_id()` in its constructor, before the layout processor creates the
/// location at the item's first placement (ADR 0052).
#[derive(Debug)]
pub struct LayoutItemHandle {
    id: Id<LayoutItem>,
    location_id: Id<Location>,
    /// The number of layout passes taken when the item's `Create` was queued. It never changes, so
    /// it cannot disagree with the queue about whether the item is placed.
    created_in_pass: u64,
}

impl LayoutItemHandle {
    /// Creates a leaf that its parent arrangement places at least as large as `measured`.
    pub fn new_leaf(measured: MeasuredLayout<3>) -> Self {
        Self::new(PlacementMode::Arranged, LayoutItemContent::Leaf(measured))
    }

    /// Creates an arrangement whose `layouter` places `children`.
    pub fn new_arrangement(
        children: Vec<Id<LayoutItem>>,
        layouter: impl Layouter + 'static,
    ) -> Self {
        Self::new(
            PlacementMode::Arranged,
            LayoutItemContent::Arrangement {
                children,
                layouter: Box::new(layouter),
            },
        )
    }

    /// Creates a layout item placed by `transform` under `parent`, outside any arrangement.
    pub fn new_direct(
        parent: LocationParent,
        transform: Transform,
        visible: bool,
        content: LayoutItemContent,
    ) -> Self {
        Self::new(
            PlacementMode::Direct {
                parent,
                transform,
                visible,
            },
            content,
        )
    }

    pub fn id(&self) -> Id<LayoutItem> {
        self.id
    }

    /// Returns the id of the item's scene location, which visuals and child locations may refer to
    /// from the item's construction on.
    pub fn location_id(&self) -> Id<Location> {
        self.location_id
    }

    /// Queues `change` for this layout item.
    pub fn change(&mut self, change: LayoutItemChange) {
        current_layout::queue_change(LayoutChange::Update {
            id: self.id,
            change,
        });
    }

    /// Returns `Snap` until a layout pass has placed this item, and the task's animation mode after
    /// that.
    ///
    /// A setter that should animate only on screen queues its movement modification in this mode, so
    /// a value set in the transaction that creates the item starts at its final value instead of
    /// animating out of the constructor's default.
    pub fn animation_mode(&self) -> AnimationMode {
        if !self.is_placed() {
            return AnimationMode::Snap;
        }
        task_context::animation_mode()
    }

    /// Checks whether a layout pass has placed this item, which the pass that takes its `Create`
    /// does.
    fn is_placed(&self) -> bool {
        current_layout::passes_taken() > self.created_in_pass
    }

    /// Creates a layout item and queues its `Create`, which hands its reserved location to the
    /// layout processor.
    ///
    /// The item is hit-testable, because every control's anchoring layout item is. Only internal
    /// arrangements turn it off.
    fn new(mode: PlacementMode, content: LayoutItemContent) -> Self {
        let id = current_layout::acquire_item_id();
        let location = ReservedId::new();
        let location_id = location.id();
        current_layout::queue_change(LayoutChange::Create {
            id,
            location,
            mode,
            content,
            entry: Entry::AtOnce,
            hit_testable: true,
        });
        Self {
            id,
            location_id,
            created_in_pass: current_layout::passes_taken(),
        }
    }
}

impl Drop for LayoutItemHandle {
    fn drop(&mut self) {
        current_layout::queue_change(LayoutChange::Drop { id: self.id });
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};

    use massive_layout::Size;

    use super::*;
    use crate::controls::current_layout::test_task::with_layout_task;

    /// Values set in the transaction that creates an item must not animate out of the
    /// constructor's defaults, so the item's setters snap until the pass that takes its `Create`.
    #[tokio::test]
    async fn setters_snap_until_a_layout_pass_takes_the_create() {
        with_layout_task(async {
            let item = LayoutItemHandle::new_leaf(Size::default().into());
            assert_eq!(item.animation_mode(), AnimationMode::Snap);

            current_layout::take_changes_into(&mut Vec::new());
            assert_eq!(item.animation_mode(), AnimationMode::Animate);
        })
        .await;
    }

    /// A change belongs to the snap scope it was queued in, even when the layout pass takes it
    /// after the scope has ended.
    #[tokio::test]
    async fn a_change_keeps_the_animation_mode_it_was_queued_in() {
        with_layout_task(async {
            let mut item = LayoutItemHandle::new_leaf(Size::default().into());
            current_layout::take_changes_into(&mut Vec::new());

            let scope = task_context::snap_scope();
            item.change(LayoutItemChange::HitTestable(false));
            drop(scope);
            item.change(LayoutItemChange::HitTestable(true));

            let mut changes = Vec::new();
            current_layout::take_changes_into(&mut changes);
            let modes: Vec<_> = changes.iter().map(|queued| queued.animation_mode).collect();
            assert_eq!(modes, [AnimationMode::Snap, AnimationMode::Animate]);
        })
        .await;
    }

    /// A drop that cannot reach a queue would leave the item and its location behind, so it
    /// panics instead of losing the change.
    #[tokio::test]
    #[should_panic(expected = "could not reach its task's layout change queue")]
    async fn a_handle_dropped_outside_its_queue_panics() {
        let item =
            with_layout_task(async { LayoutItemHandle::new_leaf(Size::default().into()) }).await;
        drop(item);
    }

    /// While a panic unwinds, a second panic would abort the process, so a drop that cannot reach
    /// a queue then loses its change.
    #[tokio::test]
    async fn a_handle_dropped_outside_its_queue_while_unwinding_does_not_panic_again() {
        let item =
            with_layout_task(async { LayoutItemHandle::new_leaf(Size::default().into()) }).await;
        let unwound = panic::catch_unwind(AssertUnwindSafe(move || {
            let _item = item;
            panic!("the panic that unwinds");
        }));
        assert!(unwound.is_err());
    }
}
