use massive_geometry::{Bounds3, Transform};
use massive_layout::{Layouter, MeasuredLayout};
use massive_scene::{Id, Location, LocationParent, ReservedId};

use super::LayoutItem;

/// A change that creates, updates, exits, or drops a layout item, as a scene change does for a
/// scene object.
#[derive(Debug)]
pub enum LayoutChange {
    /// Creates a layout item. The layout pass that takes this change places the item.
    Create {
        id: Id<LayoutItem>,
        /// The scene location that the layout processor creates at the item's first placement.
        /// Visuals refer to its id from the item's construction on.
        location: ReservedId<Location>,
        mode: PlacementMode,
        content: LayoutItemContent,
        entry: Entry,
        hit_testable: bool,
    },
    Update {
        id: Id<LayoutItem>,
        change: LayoutItemChange,
    },
    /// Takes the item and its subtree out of layout and hit testing and fades its location out.
    /// Its locations stay until the items drop.
    Exit { id: Id<LayoutItem> },
    /// Removes the item and releases its location.
    Drop { id: Id<LayoutItem> },
}

/// A change to one layout item, sent through `LayoutItemHandle::change`.
///
/// It carries no id, so a control can change only the layout item its own handle owns. The
/// lifecycle changes `Create`, `Exit`, and `Drop` stay in `LayoutChange`, because only the
/// handle's constructor, the code that parks an exiting control, and the handle's `Drop` may send
/// them.
#[derive(Debug)]
pub enum LayoutItemChange {
    Measured(MeasuredLayout<3>),
    /// Replaces the arrangement's child list, the only source of its arrangement edges.
    Children(Vec<Id<LayoutItem>>),
    /// Replaces the arrangement's layouter. It is separate from `Children`, so a change of the
    /// layouter's inputs never resends the child list.
    Inputs(Box<dyn Layouter>),
    PlacementMode(PlacementMode),
    Entry(Entry),
    HitTestable(bool),
    /// Breaks ties between coplanar hits, where the higher layer wins.
    HitLayer(i32),
    /// Restricts hits on the item's subtree to this volume. `None` restricts nothing.
    Clip(Option<Bounds3>),
}

/// What decides a layout item's size: its own measurement, or its children and their layouter.
#[derive(Debug)]
pub enum LayoutItemContent {
    Leaf(MeasuredLayout<3>),
    Arrangement {
        children: Vec<Id<LayoutItem>>,
        layouter: Box<dyn Layouter>,
    },
}

/// How a layout item is positioned by the layout processor.
#[derive(Debug)]
pub enum PlacementMode {
    /// Positioned by whichever parent arrangement lists this item's id in its children.
    Arranged,
    /// Placed explicitly, without an enclosing arrangement, such as a badge in camera space. Its
    /// content gives it its size, as for any layout item.
    Direct {
        parent: LocationParent,
        /// Places the item's box, pivoted at its center, in `parent`.
        transform: Transform,
        visible: bool,
    },
}

/// How a layout item's scene location enters on its first animated placement.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Entry {
    /// The location appears at its first placement.
    #[default]
    AtOnce,
    /// The location animates in from this transform, relative to its parent and pivoted at the
    /// box's center, at the alpha of its first placement.
    From(Transform),
    /// The location follows the structural animation of this layout item below it, so a new group
    /// has no start or animation of its own that could leave its slots.
    Follow(Id<LayoutItem>),
}
