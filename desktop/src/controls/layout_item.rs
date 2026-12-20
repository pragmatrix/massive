use std::any::Any;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use massive_animation::AnimationMode;
use massive_applications::task_context::SnapScope;
use massive_geometry::{Size3, Transform, TransformedBox, Vector3};
use massive_layout::MeasuredLayout;
use massive_scene::{Id, Location, LocationSpace};

/// Names a layout item without owning it. A control hands one out so other controls can anchor
/// to its item or read its settled transform.
///
/// The generation tells a dropped item from a later one that reuses its row, so a read through a
/// reference to a dropped item returns `None`, and a structural call with one panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutItemRef {
    index: u32,
    generation: u32,
}

impl LayoutItemRef {
    /// Composes where the last layout run placed the item, or returns `None` while no run shows
    /// it.
    pub fn settled(self) -> Option<Settled> {
        todo!()
    }

    /// Finds the nearest hit target of type `T` at the item or along its owner chain.
    pub fn nearest_target<T: Any + Clone>(self) -> Option<T> {
        todo!()
    }
}

/// One layout item, held by the control it belongs to. Dropping it removes the item and detaches
/// what hangs from it.
#[derive(Debug)]
pub struct LayoutItem {
    item: LayoutItemRef,
}

impl LayoutItem {
    pub fn to_ref(&self) -> LayoutItemRef {
        self.item
    }

    /// Returns the item's scene location, reserved when the item was created (ADR 0040), so the
    /// control attaches its visuals at once.
    pub fn location(&self) -> Id<Location> {
        todo!()
    }

    /// Anchors the item, or changes how it is anchored. An item in an arrangement leaves it, and
    /// its owner returns to the default. Panics if that would close a cycle.
    pub fn anchor_to(&mut self, anchor: impl Into<Anchor>, anchoring: Anchoring) {
        let _ = (anchor.into(), anchoring);
        todo!()
    }

    /// Anchors an outpost and names its owner in one call.
    pub fn anchor_owned(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: &LayoutItem,
    ) {
        let _ = (anchor.into(), anchoring, owner);
        todo!()
    }

    /// Takes the item out of its arrangement or off its anchor, and returns its owner to the
    /// default.
    pub fn detach(&mut self) {
        todo!()
    }

    /// Takes the item and its outposts out of their arrangements and out of hit testing, and lets
    /// the next run fade them out where they were placed.
    pub fn fade_out(&mut self) {
        todo!()
    }

    /// Routes the item's resizes and hits to `owner` instead of its parent or anchor, which only
    /// an outpost needs. Panics if that would close a cycle of owners.
    pub fn owned_by(&mut self, owner: &LayoutItem) {
        let _ = owner;
        todo!()
    }

    pub fn set_entry(&mut self, entry: Entry) {
        let _ = entry;
        todo!()
    }

    /// Sets what a hit on the item means. A ray does not meet an item without one.
    pub fn set_hit_target(&mut self, target: Option<HitTarget>) {
        let _ = target;
        todo!()
    }

    /// Breaks ties between coplanar hits, where the higher layer wins.
    pub fn set_hit_layer(&mut self, layer: i16) {
        let _ = layer;
        todo!()
    }

    /// Sets whether hits on the items it contains count only inside its box.
    pub fn set_clips(&mut self, clips: bool) {
        let _ = clips;
        todo!()
    }

    /// Returns the size the item last measured, such as for a selection outline over a matrix.
    pub fn measured(&self) -> MeasuredLayout<3> {
        todo!()
    }

    /// Takes the size the last run gave the item, if its control has not taken it yet.
    pub fn take_resize(&mut self) -> Option<Resize> {
        todo!()
    }

    /// Returns whether the last run resized the item or anything it owns.
    pub fn resized_below(&self) -> bool {
        todo!()
    }

    /// Returns `Snap` until a layout run has shown the item, then the task's animation mode.
    /// Setters that should animate only on screen queue their modifications in it.
    pub fn animation_mode(&self) -> AnimationMode {
        todo!()
    }
}

/// Does nothing without a tree or while a panic unwinds, because a second panic would abort the
/// process.
impl Drop for LayoutItem {
    fn drop(&mut self) {
        todo!()
    }
}

/// A size a layout run gave a layout item, which its control applies.
#[must_use]
#[derive(Debug)]
pub struct Resize {
    size: Size3,
    first_size_snaps: Option<SnapScope>,
}

impl Resize {
    /// Applies the size, inside a snap scope when it is the item's first size, so no control has
    /// code of its own for its first appearance (P7). The scope ends with `apply`, so it neither
    /// drops before the size is applied nor reaches the child controls.
    pub fn apply<R>(self, apply: impl FnOnce(Size3) -> R) -> R {
        let Self {
            size,
            first_size_snaps,
        } = self;
        let applied = apply(size);
        drop(first_size_snaps);
        applied
    }
}

/// A layout item that states its own size. It dereferences to its `LayoutItem`, mutably too.
#[derive(Debug)]
pub struct Leaf {
    item: LayoutItem,
}

impl Leaf {
    pub fn new(measured: impl Into<MeasuredLayout<3>>) -> Self {
        let _ = measured.into();
        todo!()
    }

    /// Sets the size the leaf needs. A value that changes on every refresh cycle reaches layout
    /// this way.
    pub fn set_measured(&mut self, measured: impl Into<MeasuredLayout<3>>) {
        let _ = measured.into();
        todo!()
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
    Item(LayoutItemRef),
}

impl From<LocationSpace> for Anchor {
    fn from(space: LocationSpace) -> Self {
        Self::Space(space)
    }
}

impl From<LayoutItemRef> for Anchor {
    fn from(item: LayoutItemRef) -> Self {
        Self::Item(item)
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

/// How a layout item's scene location enters at its first placement.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates from `origin` (pivoted at origin, relative to parent) at first placement's alpha.
    From(Transform),
    /// Follows the structural animation of `leader`, a layout item placed below this one. A
    /// leader that was dropped falls back to `AtOnce`, and one that is not below makes the run
    /// panic.
    Following(LayoutItemRef),
}

/// What a hit on a layout item means to the control that set it. The tree only stores and
/// returns it, so it routes hits without knowing any control.
#[derive(Clone)]
pub struct HitTarget(Arc<dyn Any + Send + Sync>);

impl HitTarget {
    pub fn new(target: impl Any + Send + Sync) -> Self {
        Self(Arc::new(target))
    }
}

impl fmt::Debug for HitTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HitTarget").finish_non_exhaustive()
    }
}

/// A layout item's box in its coordinate space, as the last layout run placed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settled {
    pub bounds: TransformedBox,
    pub space: LocationSpace,
    /// False when the item, an item above it, or its owner chain is placed invisibly.
    pub visible: bool,
}
