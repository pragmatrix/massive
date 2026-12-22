use std::any::Any;
use std::ops::{Deref, DerefMut};

use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::{Size3, Transform, TransformedBox, Vector3};
use massive_layout::{MeasuredLayout, Size};
use massive_scene::{Id, Location, LocationSpace};
use slotmap::SecondaryMap;

use super::arrangement_tree::{LayoutItemKey, try_with_tree, with_tree};

/// One layout item, held by the control it belongs to. Dropping it removes the item and detaches
/// what hangs from it.
#[derive(Debug)]
pub struct LayoutItem {
    item: LayoutItemRef,
}

impl LayoutItem {
    /// Takes ownership of the record that `item` names. Only the constructor that created the
    /// record calls it, because a second owner would remove the record twice.
    pub fn owning(item: LayoutItemRef) -> Self {
        Self { item }
    }

    pub fn to_ref(&self) -> LayoutItemRef {
        self.item
    }

    /// Returns the item's scene location, which exists from the item's creation, so the control
    /// attaches its visuals at once.
    pub fn location(&self) -> Id<Location> {
        with_tree(|tree| tree.location_of(self.item))
    }

    /// Anchors the item, or changes how it is anchored. An item in an arrangement leaves it, and
    /// its owner returns to the default. Panics if that would close a cycle.
    pub fn anchor_to(&mut self, anchor: impl Into<Anchor>, anchoring: Anchoring) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.item, anchor, anchoring, None));
    }

    /// Anchors an outpost and names its owner in one call.
    pub fn anchor_outpost(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: &LayoutItem,
    ) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.item, anchor, anchoring, Some(owner.to_ref())));
    }

    /// Takes the item out of its arrangement or off its anchor, and returns its owner to the
    /// default.
    pub fn detach(&mut self) {
        with_tree(|tree| tree.detach(self.item));
    }

    /// Routes the item's resizes to `owner` instead of its parent or anchor, which only an
    /// outpost needs. Panics if the item is detached or that would close a cycle of owners.
    pub fn owned_by(&mut self, owner: &LayoutItem) {
        with_tree(|tree| tree.owned_by(self.item, owner.to_ref()));
    }

    pub fn set_entry(&mut self, entry: Entry) {
        with_tree(|tree| tree.set_entry(self.item, entry));
    }

    /// Sets the item's hit target, the value a hit on it returns. It names what the item stands
    /// for, such as a desktop target. Only an item with one can be hit.
    pub fn set_hit_target(&mut self, target: impl Any + Send + Sync) {
        with_tree(|tree| tree.set_hit_target(self.item, target));
    }

    /// Breaks ties between coplanar hits, where the higher layer wins.
    pub fn set_hit_layer(&mut self, layer: i16) {
        with_tree(|tree| tree.set_hit_layer(self.item, layer));
    }

    /// Sets whether hits on the items it contains count only inside its box.
    pub fn set_clips_contained_hits(&mut self, clips: bool) {
        with_tree(|tree| tree.set_clips_contained_hits(self.item, clips));
    }

    /// Returns the size the item last measured, such as for a selection outline over a matrix.
    /// `None` for an arrangement no layout run has measured yet.
    pub fn measured(&self) -> Option<MeasuredLayout<3>> {
        with_tree(|tree| tree.measured_of(self.item))
    }

    /// Returns whether the last run resized the item or anything it owns.
    pub fn resized_below(&self) -> bool {
        with_tree(|tree| tree.resized_below(self.item))
    }

    /// Returns `Snap` while no layout run shows the item, and the task's animation mode while one
    /// does. Setters that should animate only on screen queue their modifications in it.
    pub fn animation_mode(&self) -> AnimationMode {
        if with_tree(|tree| tree.is_shown(self.item)) {
            task_context::animation_mode()
        } else {
            AnimationMode::Snap
        }
    }
}

/// Removes the item and detaches what hangs from it. Does nothing without a tree or while a panic
/// unwinds, because a second panic would abort the process.
///
/// It is the one `Drop` that panics, when a closure passed to `Arrangement::update` or
/// `Arrangement::read` drops the item, because its record would otherwise stay in the tree as a
/// child that no control owns.
impl Drop for LayoutItem {
    fn drop(&mut self) {
        try_with_tree(|tree| tree.remove(self.item));
    }
}

/// Names a layout item without owning it. A control hands one out so other controls can anchor
/// to its item or read its target box.
///
/// The item key tells a dropped item from a later one that reuses its slot, so a read through a
/// reference to a dropped item returns `None`, and a structural call with one panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutItemRef(LayoutItemKey);

impl LayoutItemRef {
    /// Creates a reference to the item whose record has `key`.
    pub fn new(key: LayoutItemKey) -> Self {
        Self(key)
    }

    /// Returns the key of the named item's record, which names no record once the item dropped.
    pub fn key(self) -> LayoutItemKey {
        self.0
    }

    /// Composes where the last layout run placed the item, which a running animation still moves
    /// toward. Returns `None` while no run places the item, and after it or an item above it moved
    /// to another parent or anchor, until the next run.
    pub fn target_box(self) -> Option<TargetBox> {
        with_tree(|tree| tree.target_box(self))
    }
}

/// A size a layout run gave a layout item, which its control applies.
#[must_use]
#[derive(Debug)]
pub struct Resize {
    pub size: Size<3>,
    /// Whether the item was not placed before this size, also after it was detached, so the
    /// control applies the size at once.
    pub first_size: bool,
}

impl Resize {
    /// Applies the size, inside a snap scope when it is the item's first size, so no control has
    /// code of its own for its first appearance (P7). The scope covers only `apply`, so it neither
    /// drops before the size is applied nor reaches what the control runs outside it, such as its
    /// child controls.
    pub fn apply<R>(self, apply: impl FnOnce(Size3) -> R) -> R {
        let _first_size_snaps = self.first_size.then(task_context::snap_scope);
        apply(self.size.into())
    }
}

/// The layout items one layout run resized, whose controls take their sizes during the size walk.
///
/// It is separate from the arrangement tree, because a resize lasts only until the walk after its
/// run ends. `current_layout::lay_out` fills and empties it, and reusing one keeps layout from
/// allocating.
#[derive(Debug, Default)]
pub struct Resizes {
    /// Whether an item's new size is its first, for each item whose control has not taken the size
    /// yet. The size itself is the one the item is placed at.
    ///
    /// The map is not sparse, because a window resize fills it on every frame, and hashing the keys
    /// makes that about 40% slower (measured 2026-12-22 with 800 items).
    first_sizes: SecondaryMap<LayoutItemKey, bool>,
    /// Every item the run resized, because going through a `SecondaryMap` visits the slot of every
    /// layout item.
    resized: Vec<LayoutItemKey>,
}

impl Resizes {
    /// Takes the size the run gave `item`, or returns `None` when the run did not resize it or its
    /// control took the size already.
    pub fn take(&mut self, item: &LayoutItem) -> Option<Resize> {
        let item = item.to_ref();
        let first_size = self.first_sizes.remove(item.key())?;
        let size = with_tree(|tree| tree.placed_size(item))?;
        Some(Resize { size, first_size })
    }

    /// Returns whether the run resized no item.
    pub fn is_empty(&self) -> bool {
        self.resized.is_empty()
    }

    /// Adds the item `key` names. `first_size` says whether the run shows the item.
    pub fn insert(&mut self, key: LayoutItemKey, first_size: bool) {
        self.first_sizes.insert(key, first_size);
        self.resized.push(key);
    }

    /// Removes all items, and returns those whose control did not take the size.
    pub fn drain(&mut self) -> impl Iterator<Item = LayoutItemKey> {
        let Self {
            first_sizes,
            resized,
        } = self;
        resized
            .drain(..)
            .filter(|&key| first_sizes.remove(key).is_some())
    }
}

/// A layout item that states its own size. It dereferences to its `LayoutItem`, mutably too.
#[derive(Debug)]
pub struct Leaf {
    item: LayoutItem,
}

impl Leaf {
    pub fn new(measured: impl Into<MeasuredLayout<3>>) -> Self {
        let measured = measured.into();
        Self {
            item: LayoutItem::owning(with_tree(|tree| tree.create_leaf(measured))),
        }
    }

    /// Sets the size the leaf needs. A value that changes on every refresh cycle reaches layout
    /// this way.
    pub fn set_measured(&mut self, measured: impl Into<MeasuredLayout<3>>) {
        let measured = measured.into();
        with_tree(|tree| tree.set_measured(self.item.to_ref(), measured));
    }
}

impl Deref for Leaf {
    type Target = LayoutItem;

    fn deref(&self) -> &LayoutItem {
        &self.item
    }
}

impl DerefMut for Leaf {
    fn deref_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }
}

/// What an anchored layout item follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    /// The origin of a coordinate space. A space has no box, so an anchored item is pinned to
    /// its origin.
    Space(LocationSpace),
    /// Another layout item's box, as for a popover, a tooltip, or a HUD control on the desktop's
    /// viewport leaf.
    LayoutItem(LayoutItemRef),
}

impl From<LocationSpace> for Anchor {
    fn from(space: LocationSpace) -> Self {
        Self::Space(space)
    }
}

impl From<LayoutItemRef> for Anchor {
    fn from(item: LayoutItemRef) -> Self {
        Self::LayoutItem(item)
    }
}

/// Where an anchored layout item sits relative to its anchor. It is plain data, so a layout run
/// derives the item's placement without calling into the control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchoring {
    /// The point of the anchor's box the item is pinned to, as a fraction of the anchor's size.
    pub anchor_point: Vector3,
    /// The point of the item's own box that lands on the anchor point, as a fraction of its size.
    pub item_point: Vector3,
    /// Moves, rotates, and scales the item around the pinned point.
    pub transform: Transform,
    pub visible: bool,
}

/// How a layout item's scene location enters each time a run shows it, the first time included.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates from `origin` (pivoted at origin, relative to parent) at the alpha it is shown at.
    /// The origin is boxed, because every layout item stores its entry and most enter at once.
    From(Box<Transform>),
    /// Follows the structural animation of `leader`, a layout item placed below this one. A
    /// leader that was dropped or is not below falls back to `AtOnce`, because following only
    /// shapes an animation. One that is not below at the item's first placement, the first time
    /// any run places it, is also logged as an error.
    Following(LayoutItemRef),
}

/// A layout item's box in its coordinate space, as the last layout run placed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetBox {
    pub bounds: TransformedBox,
    pub space: LocationSpace,
    /// False when the item or an item above it is placed invisibly.
    pub visible: bool,
}
