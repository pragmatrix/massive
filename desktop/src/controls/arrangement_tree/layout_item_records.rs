//! The records of a tree's layout items and the links between them (ADR 0052).

use std::iter;
use std::mem;
use std::ops::{Index, IndexMut};

use massive_geometry::{Size3, TransformedBox};
use massive_scene::{LocationSpace, Presence};
use slotmap::SlotMap;

use super::layout_item_lists::LayoutItemLists;
use super::{Anchor, LayoutItemKey, LayoutItemRecord, Link, LocationState};
use crate::controls::TargetBox;

/// The records of a tree's layout items, with the lists that hold their links in the opposite
/// direction.
///
/// It is a type of its own, so what only reads the items leaves the tree's other parts, such as its
/// working memory, free to change.
#[derive(Debug, Default)]
pub struct LayoutItemRecords {
    records: SlotMap<LayoutItemKey, LayoutItemRecord>,
    /// The layout items anchored to each layout item. One anchored to a space is in no list,
    /// because a space never changes.
    anchored: LayoutItemLists,
    /// The outposts each layout item owns.
    outposts: LayoutItemLists,
}

/// The invariant behind every lookup of a record through a link, because a record unlinks itself
/// before it is removed.
const LIVE_RECORD: &str = "Records link only to live records";

/// The number of parent and anchor links above an item (ADR 0052's link count).
///
/// An item counts more than everything above it, so measuring reaches every child before its
/// parent, and placing reaches every anchor before the items anchored to it.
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

    /// Removes the record of the detached item `key` names, and detaches the items it contains and
    /// the ones anchored to it. Returns those items.
    pub fn remove(&mut self, key: LayoutItemKey) -> Vec<LayoutItemKey> {
        let record = self.records.remove(key).expect(LIVE_RECORD);
        // An outpost keeps naming its dropped owner.
        self.outposts.take(key);
        let mut detached = self.anchored.take(key);
        detached.extend(record.kind.children());
        for &below in &detached {
            self.replace_link(below, Link::Detached);
        }
        // Dropping the record releases its location, or discards the location's reserved id.
        drop(record);
        detached
    }

    /// Gives the item `key` names the link `link` and returns its old one. Every change of a link
    /// goes through here, because `anchored` and `outposts` hold the opposite direction.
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

    /// Moves the location of the item `key` names into the state `replace` returns for it.
    ///
    /// The record leaves the arena while its location moves into the next state by value, because a
    /// created location has no placeholder to leave behind. `SlotMap::detach` keeps the key, so the
    /// links and references that hold it stay valid.
    pub fn replace_location(
        &mut self,
        key: LayoutItemKey,
        replace: impl FnOnce(LocationState) -> LocationState,
    ) {
        let mut record = self.records.detach(key).expect(LIVE_RECORD);
        record.location = replace(record.location);
        self.records.reattach(key, record);
    }

    /// Returns the items anchored to the item `key` names.
    pub fn anchored_to(&self, key: LayoutItemKey) -> &[LayoutItemKey] {
        self.anchored.of(key)
    }

    /// Returns the outposts whose owner chain leads to the item `item` names, wherever they are
    /// placed.
    pub fn outposts_of(&self, item: LayoutItemKey) -> Vec<LayoutItemKey> {
        let mut found = Vec::new();
        let mut owners = vec![item];
        while let Some(owner) = owners.pop() {
            let below = self[owner].kind.children().iter();
            // An outpost below belongs to the owner it names instead.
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

    /// Returns whether the last run placed the item `key` names and everything above it visibly.
    pub fn is_shown(&self, key: LayoutItemKey) -> bool {
        let Some(mut record) = self.get(key) else {
            return false;
        };
        loop {
            let Some((location, _)) = record.location.placed() else {
                return false;
            };
            if location.location.value().alpha() <= 0.0 {
                return false;
            }
            match &record.link {
                Link::Detached => return false,
                Link::Contained { parent, .. } => record = &self[*parent],
                Link::Anchored { to, .. } => match to.0 {
                    Anchor::Space(_) => return true,
                    Anchor::LayoutItem(anchor) => record = &self[anchor.key()],
                },
            }
        }
    }

    /// Returns the box the item `key` names is heading for, or `None` for a dropped item and for
    /// one without a target presence.
    pub fn target_box(&self, key: LayoutItemKey) -> Option<TargetBox> {
        let (_, size) = self.get(key)?.location.placed()?;
        let (presence, space) = self.target_presence(key)?;
        let size = Size3::from(size);
        Some(TargetBox {
            bounds: TransformedBox::new(presence.transform.pivoted_at(size.center()), size),
            space,
            visible: presence.alpha > 0.0,
        })
    }

    /// Composes the presence the item `key` names is heading for in its space, from where the last
    /// run placed it and the items above it. Returns `None` for a dropped item and while no run
    /// places the item or an item above it.
    ///
    /// It also returns `None` when one of them was linked to another parent or anchor since the
    /// last run, because its location still sits in the old place.
    pub fn target_presence(&self, key: LayoutItemKey) -> Option<(Presence, LocationSpace)> {
        let mut record = self.get(key)?;
        let (mut location, _) = record.location.placed()?;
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
            let (above_location, _) = record.location.placed()?;
            if location.parent() != above_location.id().into() {
                return None;
            }
            presence = above_location.presence() * presence;
            location = above_location;
        }
    }

    /// Returns whether the item `key` names and every item above it, through parents and anchors,
    /// are placed, so the items below it may be placed. Nothing below a detached item is placed.
    pub fn ancestors_are_placed(&self, key: LayoutItemKey) -> bool {
        self.upward(key).all(|(_, record)| {
            record.location.placed().is_some() && !matches!(record.link, Link::Detached)
        })
    }

    /// Counts the parent and anchor links above the item `key` names.
    pub fn link_count_of(&self, key: LayoutItemKey) -> LinkCount {
        LinkCount(self.upward(key).count() - 1)
    }

    /// Returns the item `key` names and the items above it through parents and anchors, each with
    /// its record.
    pub fn upward(
        &self,
        key: LayoutItemKey,
    ) -> impl Iterator<Item = (LayoutItemKey, &LayoutItemRecord)> {
        let with_record = |key| (key, &self[key]);
        iter::successors(Some(with_record(key)), move |(_, record)| {
            record.link.item_above().map(with_record)
        })
    }

    /// Returns whether the item `key` names is the item `upper` names or sits below it through
    /// parents and anchors.
    pub fn is_at_or_below(&self, key: LayoutItemKey, upper: LayoutItemKey) -> bool {
        self.upward(key).any(|(key, _)| key == upper)
    }

    /// Returns whether walking the owner chain from the item `from` names reaches the item `to`
    /// names, `from` included. A dropped owner ends the chain, because no cycle passes through a
    /// dropped item.
    fn leads_to(&self, from: LayoutItemKey, to: LayoutItemKey) -> bool {
        iter::successors(Some(from), |&key| self.get(key)?.link.next_owner()).any(|key| key == to)
    }

    /// Panics when giving the item `key` names the parent or anchor `above` and the owner `owner`,
    /// the parent or anchor when `None`, would close a cycle, because every later walk up a cycle
    /// would hang.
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

/// Returns the record a key names that a link or a live reference holds.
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
