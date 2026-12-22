//! The records of the layout items, and the links between them (ADR 0052).

use std::iter;
use std::mem;
use std::ops::{Index, IndexMut};

use massive_geometry::{Size3, TransformedBox};
use massive_scene::{LocationSpace, Presence};
use slotmap::SlotMap;

use super::layout_item_lists::LayoutItemLists;
use super::{Anchor, LayoutItemKey, LayoutItemRecord, Link};
use crate::controls::TargetBox;

/// The records of all layout items.
///
/// It also finds the items that are anchored to an item, and the outposts it owns.
#[derive(Debug, Default)]
pub struct LayoutItemRecords {
    records: SlotMap<LayoutItemKey, LayoutItemRecord>,
    /// The items anchored to each item. Those anchored to a space are not listed.
    anchored: LayoutItemLists,
    /// The outposts each item owns.
    outposts: LayoutItemLists,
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
        self.outposts.take(key);
        let mut detached = self.anchored.take(key);
        detached.extend(record.kind.children());
        for &below in &detached {
            self.replace_link(below, Link::Detached);
        }
        detached
    }

    /// Changes the link of the item `key` and returns the old one.
    ///
    /// Every change of a link goes through here, which keeps `anchored` and `outposts` up to date.
    pub fn replace_link(&mut self, key: LayoutItemKey, link: Link) -> Link {
        if let Some(anchor) = link.anchor_item() {
            self.anchored.push(anchor, key);
        }
        if let Some(owner) = link.outpost_owner() {
            self.outposts.push(owner, key);
        }
        let old = mem::replace(&mut self[key].link, link);
        if let Some(anchor) = old.anchor_item() {
            self.anchored.remove(anchor, key);
        }
        if let Some(owner) = old.outpost_owner() {
            self.outposts.remove(owner, key);
        }
        old
    }

    pub fn anchored_to(&self, key: LayoutItemKey) -> &[LayoutItemKey] {
        self.anchored.of(key)
    }

    /// Returns all outposts that belong to `item`, directly or through other items it owns.
    pub fn outposts_of(&self, item: LayoutItemKey) -> Vec<LayoutItemKey> {
        let mut found = Vec::new();
        let mut owners = vec![item];
        while let Some(owner) = owners.pop() {
            let below = self[owner].kind.children().iter();
            // An outpost below `owner` belongs to the owner it names.
            owners.extend(
                below
                    .chain(self.anchored.of(owner))
                    .filter(|&&key| self[key].link.outpost_owner().is_none()),
            );
            found.extend(self.outposts.of(owner));
            owners.extend(self.outposts.of(owner));
        }
        found
    }

    /// See [`ArrangementTree::is_shown`](super::ArrangementTree::is_shown).
    pub fn is_shown(&self, key: LayoutItemKey) -> bool {
        let Some(mut record) = self.get(key) else {
            return false;
        };
        loop {
            if record.placed.is_none() || record.location.presence().alpha <= 0.0 {
                return false;
            }
            let above = match &record.link {
                Link::Detached => return false,
                Link::Contained { parent, .. } => &self[*parent],
                Link::Anchored { to, .. } => match to.0 {
                    Anchor::Space(_) => return true,
                    Anchor::LayoutItem(anchor) => &self[anchor.key()],
                },
            };
            // The item got a new parent or anchor, but it is still visible under the old one. The
            // new one may not be placed yet.
            if record.location.parent() != above.location.id().into() {
                return true;
            }
            record = above;
        }
    }

    /// See [`LayoutItemRef::target_box`](super::LayoutItemRef::target_box).
    pub fn target_box(&self, key: LayoutItemKey) -> Option<TargetBox> {
        let size = self.get(key)?.placed?;
        let (presence, space) = self.target_presence(key)?;
        let size = Size3::from(size);
        Some(TargetBox {
            bounds: TransformedBox::new(presence.transform.pivoted_at(size.center()), size),
            space,
            visible: presence.alpha > 0.0,
        })
    }

    /// Returns where the item `key` is in its space once its animations have ended, and how visible
    /// it is there.
    ///
    /// Returns `None` whenever `target_box` does.
    pub fn target_presence(&self, key: LayoutItemKey) -> Option<(Presence, LocationSpace)> {
        let mut record = self.get(key)?;
        record.placed?;
        let mut location = &record.location;
        let mut presence = location.presence();
        loop {
            // An anchor's location is the parent of the anchored item's location.
            let above = match &record.link {
                Link::Detached => return None,
                Link::Contained { parent, .. } => *parent,
                Link::Anchored { to, .. } => match to.0 {
                    Anchor::Space(space) => {
                        return (location.parent() == space.into()).then_some((presence, space));
                    }
                    Anchor::LayoutItem(anchor) => anchor.key(),
                },
            };
            record = &self[above];
            record.placed?;
            let above_location = &record.location;
            // The item got a new parent or anchor, but its location is still under the old one.
            if location.parent() != above_location.id().into() {
                return None;
            }
            presence = above_location.presence() * presence;
            location = above_location;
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
    fn leads_to(&self, from: LayoutItemKey, to: LayoutItemKey) -> bool {
        iter::successors(Some(from), |&key| self.get(key)?.link.next_owner()).any(|key| key == to)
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
