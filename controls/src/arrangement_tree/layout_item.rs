use std::any::Any;
use std::ops::{Deref, DerefMut};

use massive_animation::AnimationMode;
use massive_context as task_context;
use massive_geometry::{Transform, TransformedBox, Vector3};
use massive_layout::MeasuredLayout;
use massive_motion::MotionProfile;
use massive_scene::{Id, Location, LocationSpace};

use super::tree::{LayoutItem, LayoutItemRef, with_tree};

impl LayoutItem {
    /// Returns the scene location of the item, to attach visuals to.
    ///
    /// It exists before the first layout run.
    pub fn location(&self) -> Id<Location> {
        with_tree(|tree| tree.location_of(self.to_ref()))
    }

    /// Anchors the item, or changes its anchoring.
    ///
    /// An item inside an arrangement leaves it, and an outpost loses its owner.
    ///
    /// Panics if `anchor` is the item itself or below it.
    pub fn anchor_to(&mut self, anchor: impl Into<Anchor>, anchoring: Anchoring) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.to_ref(), anchor, anchoring, None));
    }

    /// Anchors the item as an outpost of `owner`. See [`LayoutItem::owned_by`].
    pub fn anchor_outpost(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: &LayoutItem,
    ) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.to_ref(), anchor, anchoring, Some(owner.to_ref())));
    }

    /// Takes the item out of its arrangement or off its anchor.
    ///
    /// The next run hides it. An outpost loses its owner.
    pub fn detach(&mut self) {
        with_tree(|tree| tree.detach(self.to_ref()));
    }

    /// Makes the item an outpost of `owner`, an item of the control that this item belongs to.
    ///
    /// Needed when the item is placed away from its control, such as a menu in an overlay. Without
    /// it, the control does not learn the item's new sizes.
    ///
    /// Panics if the item is not attached, or if that would close a cycle of owners.
    pub fn owned_by(&mut self, owner: &LayoutItem) {
        with_tree(|tree| tree.owned_by(self.to_ref(), owner.to_ref()));
    }

    /// Sets how the item appears.
    ///
    /// Call it before the layout run that shows the item.
    pub fn set_entry(&mut self, entry: Entry) {
        with_tree(|tree| tree.set_entry(self.to_ref(), entry));
    }

    /// Lets the item move together with `leader` while `leader` animates, from the next layout run
    /// on.
    ///
    /// The item jumps to its place around `leader`, which must be below the item. If it is not, the
    /// item does not follow it, and the run logs a warning.
    ///
    /// When `leader` gets another place in the item, the item stops following and animates to its
    /// own place.
    ///
    /// `leader` must have an animation of its own. When it follows another item, this item jumps to
    /// its final place at once (ADR 0050, Followers).
    pub fn follow(&mut self, leader: LayoutItemRef) {
        with_tree(|tree| tree.follow(self.to_ref(), leader));
    }

    /// Makes the item hittable.
    ///
    /// A hit test returns `target`, which says what the item stands for.
    pub fn set_hit_target(&mut self, target: impl Any + Send + Sync) {
        with_tree(|tree| tree.set_hit_target(self.to_ref(), target));
    }

    /// Sets the hit layer.
    ///
    /// Of several items in one plane, the one on the highest layer is hit.
    pub fn set_hit_layer(&mut self, layer: i16) {
        with_tree(|tree| tree.set_hit_layer(self.to_ref(), layer));
    }

    /// Sets whether the items inside it can be hit only where they lie inside its box.
    pub fn set_clips_contained_hits(&mut self, clips: bool) {
        with_tree(|tree| tree.set_clips_contained_hits(self.to_ref(), clips));
    }

    /// Returns the size the item asks for.
    ///
    /// For an arrangement it is the one from the last run, and `None` before its first run.
    pub fn measured(&self) -> Option<MeasuredLayout<3>> {
        with_tree(|tree| tree.measured_of(self.to_ref()))
    }

    /// Returns how the item moves when a layout run animates it.
    pub fn motion_profile(&self) -> MotionProfile {
        with_tree(|tree| tree.motion_profile())
    }

    /// Returns the animation mode for changes of the item's visuals: the one of the current
    /// transaction while the item is visible, and `Snap` while it is not.
    ///
    /// An item that got a new parent or anchor stays visible where it was until the next run.
    pub fn animation_mode(&self) -> AnimationMode {
        if with_tree(|tree| tree.is_shown(self.to_ref())) {
            task_context::animation_mode()
        } else {
            AnimationMode::Snap
        }
    }
}

/// A layout item that states its own size, such as a text.
#[derive(Debug)]
pub struct Leaf {
    item: LayoutItem,
}

impl Leaf {
    pub fn new(measured: impl Into<MeasuredLayout<3>>) -> Self {
        let measured = measured.into();
        Self {
            item: with_tree(|tree| tree.create_leaf(measured)),
        }
    }

    /// Sets the size the leaf asks for.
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

/// What a layout item is anchored to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    /// The origin of a coordinate space.
    Space(LocationSpace),
    /// The box of another layout item, such as the button that a tooltip belongs to.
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

/// Where an anchored layout item sits relative to its anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchoring {
    /// The point of the anchor's box to put the item at, as a fraction of the box's size.
    pub anchor_point: Vector3,
    /// The point of the item's box that is put there, as a fraction of the box's size.
    pub item_point: Vector3,
    /// Moves, rotates, and scales the item around that point.
    pub transform: Transform,
    pub visible: bool,
}

/// How a layout item appears when a run places it for the first time, or again after it was hidden.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Entry {
    #[default]
    AtOnce,
    /// Animates from this transform, which is relative to the parent and pivoted at the origin. The
    /// item does not fade in. Boxed, because every item stores an entry and few use this one.
    From(Box<Transform>),
}

/// Where a layout item is once its animations have ended, as of the last layout run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetBox {
    pub bounds: TransformedBox,
    pub space: LocationSpace,
    /// Whether the item and everything above it is visible.
    pub visible: bool,
}
