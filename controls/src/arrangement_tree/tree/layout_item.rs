use std::ops::{Deref, DerefMut};

use massive_animation::AnimationMode;
use massive_context as task_context;
use massive_geometry::{Transform, TransformedBox, Vector3};
use massive_layout::MeasuredLayout;
use massive_motion::MotionProfile;
use massive_scene::{Id, Location, LocationSpace};

use super::{LayoutItem, LayoutItemKind, LayoutItemRef, Link, with_tree};

impl LayoutItem {
    /// Returns the scene location of the item, to attach visuals to.
    ///
    /// It exists before the first layout run.
    pub fn location(&self) -> Id<Location> {
        self.item.location()
    }

    /// Anchors the item, or changes its anchoring.
    ///
    /// An item inside an arrangement leaves it, and an outpost loses its owner.
    ///
    /// Panics if `anchor` is the item itself or below it.
    pub fn anchor_to(&mut self, anchor: impl Into<Anchor>, anchoring: Anchoring) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.item, anchor, anchoring, None));
    }

    /// Anchors the item as an outpost of `owner`, an item of the control that this item belongs to.
    ///
    /// Needed when the item is placed away from its control, such as a menu in an overlay. Without
    /// the owner, the control does not learn the item's new sizes.
    ///
    /// Panics if `anchor` is the item itself or below it, or if `owner` would close a cycle of
    /// owners.
    pub fn anchor_outpost(
        &mut self,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
        owner: LayoutItemRef,
    ) {
        let anchor = anchor.into();
        with_tree(|tree| tree.anchor_to(self.item, anchor, anchoring, Some(owner)));
    }

    /// Takes the item out of its arrangement or off its anchor.
    ///
    /// The next run hides it. An outpost loses its owner.
    pub fn detach(&mut self) {
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            if let Link::Detached = tree.records[key].link {
                return;
            }
            tree.unlink(key);
            tree.next_run.relinked.push(key);
        });
    }

    /// Sets how the item appears.
    ///
    /// Call it after the item was inserted and before the layout run that places it.
    ///
    /// Panics if the item comes out of a box and is not attached.
    pub fn set_entrance(&mut self, entrance: LayoutItemEntrance) {
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            tree.records[key].entrance_box = match entrance {
                LayoutItemEntrance::AtOnce => None,
                LayoutItemEntrance::FromBox(origin) => {
                    let relative = tree.records.relative_to_parent(key, &origin);
                    relative.map(Box::new)
                }
            };
        });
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
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            tree.next_run.followers.push((key, leader));
        });
    }

    /// Returns the size the item asks for.
    ///
    /// For an arrangement it is the one from the last run, and `None` before its first run.
    pub fn measured(&self) -> Option<MeasuredLayout<3>> {
        self.item.measured()
    }

    /// Returns how the item moves when a layout run animates it.
    pub fn motion_profile(&self) -> MotionProfile {
        with_tree(|tree| tree.motion_profile)
    }

    /// Returns the animation mode for changes of the item's visuals: the one of the current
    /// transaction while the item is visible, and `Snap` while it is not.
    ///
    /// An item that got a new parent or anchor stays visible where it was until the next run.
    pub fn animation_mode(&self) -> AnimationMode {
        if with_tree(|tree| tree.records.is_shown(self.item.key())) {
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
    /// Creates a leaf that is not attached yet.
    pub fn new(measured: impl Into<MeasuredLayout<3>>) -> Self {
        let kind = LayoutItemKind::Leaf {
            measured: measured.into(),
        };
        Self {
            item: with_tree(|tree| tree.create_record(kind)),
        }
    }

    /// Sets the size the leaf asks for, which the next run lays out if it changed.
    pub fn set_measured(&mut self, measured: impl Into<MeasuredLayout<3>>) {
        let measured = measured.into();
        with_tree(|tree| {
            let key = tree.live_key(self.item.to_ref());
            let LayoutItemKind::Leaf { measured: current } = &mut tree.records[key].kind else {
                unreachable!("Only a `Leaf` handle sets a measured size");
            };
            if *current == measured {
                return;
            }
            *current = measured;
            tree.mark_changed(key);
        });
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

/// Shows the item with its origin at the origin of the anchor.
impl Default for Anchoring {
    fn default() -> Self {
        Self {
            anchor_point: Vector3::ZERO,
            item_point: Vector3::ZERO,
            transform: Transform::IDENTITY,
            visible: true,
        }
    }
}

/// Where a layout item's animation starts when a run places it and the run before did not.
///
/// It lets a new item show where it comes from, such as the item that it was started from.
///
/// An item that only turns visible again was placed all along, so it moves on from its place.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum LayoutItemEntrance {
    /// The item appears in its place.
    #[default]
    AtOnce,
    /// The item starts in the middle of this box, as large as fits into it.
    // Boxed, because every item stores an entrance and few use this one.
    FromBox(Box<TargetBox>),
}

/// Where a layout item is once its animations have ended, as of the last layout run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetBox {
    pub bounds: TransformedBox,
    pub space: LocationSpace,
    /// Whether the item and everything above it is visible.
    pub visible: bool,
}
