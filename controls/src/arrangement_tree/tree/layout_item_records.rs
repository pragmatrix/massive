//! The records of the layout items, and the links between them (ADR 0052).

use std::iter;
use std::mem;
use std::ops::{Index, IndexMut};

use massive_geometry::{Size3, Transform, TransformedBox};
use massive_scene::{Id, Location, LocationParent, LocationSpace, Presence};
use slotmap::SlotMap;

use super::layout_item_lists::LayoutItemLists;
use super::{Anchor, LayoutItemKey, LayoutItemRecord, Link};
use crate::arrangement_tree::TargetBox;

/// The records of all layout items.
///
/// It also finds the items that are anchored to an item.
#[derive(Debug, Default)]
pub struct LayoutItemRecords {
    records: SlotMap<LayoutItemKey, LayoutItemRecord>,
    /// The items anchored to each item. Those anchored to a space are not listed.
    anchored: LayoutItemLists,
}

/// The panic message for a link to a missing record.
///
/// An item's links are removed before its record is.
const LIVE_RECORD: &str = "Records link only to live records";

/// The number of parents and anchors above an item.
///
/// It is higher than that of everything above the item, so sorting by it puts parents and anchors
/// first, or last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkCount(pub usize);

impl LayoutItemRecords {
    pub fn get(&self, key: LayoutItemKey) -> Option<&LayoutItemRecord> {
        self.records.get(key)
    }

    pub fn contains(&self, key: LayoutItemKey) -> bool {
        self.records.contains_key(key)
    }

    /// Adds the record of a detached item.
    pub fn insert(&mut self, record: LayoutItemRecord) -> LayoutItemKey {
        self.records.insert(record)
    }

    /// Removes a detached item.
    ///
    /// Detaches and returns the items inside it and anchored to it.
    pub fn remove(&mut self, key: LayoutItemKey) -> Vec<LayoutItemKey> {
        let record = self.records.remove(key).expect(LIVE_RECORD);
        // Its outposts keep the key of their dropped owner.
        let mut detached = self.anchored.take(key);
        detached.extend(record.kind.children());
        for &below in &detached {
            self.replace_link(below, Link::Detached);
        }
        detached
    }

    /// Changes the link of the item `key` and returns the old one.
    ///
    /// Every change of a link goes through here, which keeps `anchored` up to date.
    pub fn replace_link(&mut self, key: LayoutItemKey, link: Link) -> Link {
        if let Some(anchor) = link.anchor_item() {
            self.anchored.push(anchor, key);
        }
        let old = mem::replace(&mut self[key].link, link);
        if let Some(anchor) = old.anchor_item() {
            self.anchored.remove(anchor, key);
        }
        old
    }

    pub fn anchored_to(&self, key: LayoutItemKey) -> &[LayoutItemKey] {
        self.anchored.of(key)
    }

    /// Returns whether the last run placed the item `key` and everything above it visibly.
    ///
    /// An item that got a new parent or anchor since then counts as shown when it was visible
    /// itself.
    pub fn is_shown(&self, key: LayoutItemKey) -> bool {
        let Some(mut record) = self.get(key) else {
            return false;
        };
        loop {
            if record.placed.is_none() || record.location.presence().alpha <= 0.0 {
                return false;
            }
            // An item that got a new parent or anchor is still visible under the old one. The new
            // one may not be placed yet.
            if !self.location_matches_link(record) {
                return !matches!(record.link, Link::Detached);
            }
            let Some(above) = record.link.item_above() else {
                return true;
            };
            record = &self[above];
        }
    }

    /// See [`LayoutItemRef::target_box`](super::LayoutItemRef::target_box).
    pub fn target_box(&self, key: LayoutItemKey) -> Option<TargetBox> {
        let size = Size3::from(self.get(key)?.placed?);
        let (PlacementRelativeTo::Space(space), presence) = self.placement_of(key)? else {
            return None;
        };
        Some(TargetBox {
            bounds: TransformedBox::new(presence.transform.pivoted_at(size.center()), size),
            space,
            visible: presence.alpha > 0.0,
        })
    }

    /// See [`LayoutItemRef::target_transform_relative_to`].
    ///
    /// [`LayoutItemRef::target_transform_relative_to`]: super::LayoutItemRef::target_transform_relative_to
    pub fn target_transform_relative_to(
        &self,
        key: LayoutItemKey,
        other: LayoutItemKey,
    ) -> Option<Transform> {
        let (relative_to, presence) = self.placement_of(key)?;
        let (other_relative_to, other_presence) = self.placement_of(other)?;
        let both_are_visible = presence.alpha > 0.0 && other_presence.alpha > 0.0;
        (relative_to == other_relative_to && both_are_visible)
            .then(|| other_presence.transform.inverse() * presence.transform)
    }

    /// Computes where the last run placed the item `key`, relative to what the returned
    /// [`PlacementRelativeTo`] names.
    ///
    /// Returns `None` when that run did not place the item or something above it.
    // A hit test calls it for every hit target. Without inlining, it takes 5 % longer (2026-12-30,
    // Apple M4).
    #[inline]
    fn placement_of(&self, key: LayoutItemKey) -> Option<(PlacementRelativeTo, Presence)> {
        let mut record = self.get(key)?;
        let mut presence = record.location.presence();
        let relative_to = loop {
            record.placed?;
            if !self.location_matches_link(record) {
                break PlacementRelativeTo::MovedItem(record.location.id());
            }
            match record.location.parent() {
                LocationParent::Root(space) => break PlacementRelativeTo::Space(space),
                LocationParent::Location(_) => record = &self[record.link.item_above()?],
            }
            presence = record.location.presence() * presence;
        };
        Some((relative_to, presence))
    }

    /// Returns `target` relative to where the last run placed the parent of the item `key`.
    ///
    /// Without it, an entrance would start in the wrong place as soon as the parent is not at the
    /// origin of its coordinate space.
    ///
    /// Returns `None` when the item is not attached, when no run has placed the parent there yet,
    /// or when `target` is in another coordinate space.
    pub fn relative_to_parent(
        &self,
        key: LayoutItemKey,
        target: &TargetBox,
    ) -> Option<TransformedBox> {
        let parent = match &self[key].link {
            Link::Detached => return None,
            Link::Contained { parent } => *parent,
            Link::Anchored { to, .. } => match to.0 {
                Anchor::Space(space) => return (space == target.space).then_some(target.bounds),
                Anchor::LayoutItem(anchor) => anchor.key(),
            },
        };
        let parent = self.target_box(parent)?;
        if parent.space != target.space {
            return None;
        }
        Some(TransformedBox::new(
            parent.bounds.pivoted_at_origin().inverse() * target.bounds.transform,
            target.bounds.size,
        ))
    }

    /// Returns whether the item's location is below the parent or anchor that its link names.
    ///
    /// It is not from the moment the item got a new link until a run places it there.
    pub fn location_matches_link(&self, record: &LayoutItemRecord) -> bool {
        let location_of = |key: LayoutItemKey| LocationParent::from(self[key].location.id());
        let linked_to = match &record.link {
            Link::Detached => return false,
            Link::Contained { parent } => location_of(*parent),
            Link::Anchored { to, .. } => match to.0 {
                Anchor::Space(space) => space.into(),
                Anchor::LayoutItem(anchor) => location_of(anchor.key()),
            },
        };
        record.location.parent() == linked_to
    }

    /// Calls `change` for every item below the item `key` whose location matches its link.
    ///
    /// It skips an item whose location does not, together with everything below that item.
    pub fn change_below(
        &mut self,
        key: LayoutItemKey,
        mut change: impl FnMut(&mut LayoutItemRecord),
    ) {
        // Not a reused buffer, because it is needed only when items disappear.
        let mut keys = Vec::new();
        let mut above = key;
        loop {
            keys.extend_from_slice(self[above].kind.children());
            keys.extend_from_slice(self.anchored_to(above));
            let next =
                iter::from_fn(|| keys.pop()).find(|&key| self.location_matches_link(&self[key]));
            let Some(key) = next else {
                return;
            };
            change(&mut self[key]);
            above = key;
        }
    }

    /// Returns whether the item `key` and everything above it is attached and placed.
    pub fn ancestors_are_placed(&self, key: LayoutItemKey) -> bool {
        self.upward(key)
            .all(|(_, record)| record.placed.is_some() && !matches!(record.link, Link::Detached))
    }

    /// Counts the parents and anchors above the item `key`.
    pub fn link_count_of(&self, key: LayoutItemKey) -> LinkCount {
        LinkCount(self.upward(key).count() - 1)
    }

    /// Returns the item `key` and everything above it, through parents and anchors.
    pub fn upward(
        &self,
        key: LayoutItemKey,
    ) -> impl Iterator<Item = (LayoutItemKey, &LayoutItemRecord)> {
        let with_record = |key| (key, &self[key]);
        iter::successors(Some(with_record(key)), move |(_, record)| {
            record.link.item_above().map(with_record)
        })
    }

    /// Returns whether the item `key` is `upper` or below it, through parents and anchors.
    pub fn is_at_or_below(&self, key: LayoutItemKey, upper: LayoutItemKey) -> bool {
        self.upward(key).any(|(key, _)| key == upper)
    }

    /// Returns whether `to` is `from` or one of its direct or indirect owners.
    pub fn leads_to(&self, from: LayoutItemKey, to: LayoutItemKey) -> bool {
        self.outward(from).any(|key| key == to)
    }

    /// Returns the item `key` and its direct and indirect owners, from the inside out.
    ///
    /// Following the parents and anchors instead would miss what an item is inside of when it is
    /// anchored elsewhere.
    ///
    /// Ends with the first that was dropped.
    pub fn outward(&self, key: LayoutItemKey) -> impl Iterator<Item = LayoutItemKey> {
        iter::successors(Some(key), |&key| self.get(key)?.link.next_owner())
    }

    /// Panics if attaching the item `key` to `above`, with `owner` as its owner, would put it below
    /// itself or make it its own owner.
    ///
    /// Walking up from it would never end.
    pub fn assert_no_cycle(
        &self,
        key: LayoutItemKey,
        above: Option<LayoutItemKey>,
        owner: Option<LayoutItemKey>,
    ) {
        if let Some(above) = above {
            assert!(
                !self.is_at_or_below(above, key),
                "Placing a layout item at or below itself would close a cycle of parents and anchors"
            );
        }
        if let Some(next_owner) = owner.or(above) {
            assert!(
                !self.leads_to(next_owner, key),
                "Giving a layout item this parent, anchor, or owner would close a cycle of owners"
            );
        }
    }
}

/// Panics when the item was dropped.
///
/// Use `get` for an item that may be dropped.
impl Index<LayoutItemKey> for LayoutItemRecords {
    type Output = LayoutItemRecord;

    fn index(&self, key: LayoutItemKey) -> &LayoutItemRecord {
        self.records.get(key).expect(LIVE_RECORD)
    }
}

impl IndexMut<LayoutItemKey> for LayoutItemRecords {
    fn index_mut(&mut self, key: LayoutItemKey) -> &mut LayoutItemRecord {
        self.records.get_mut(key).expect(LIVE_RECORD)
    }
}

/// What the place of an item, as the last layout run computed it, is relative to.
///
/// Without it, the places of two items could be compared although they are relative to different
/// things.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlacementRelativeTo {
    Space(LocationSpace),
    /// The location of an item that got a new parent or anchor since then, so its own place is
    /// unknown until the next run.
    MovedItem(Id<Location>),
}
