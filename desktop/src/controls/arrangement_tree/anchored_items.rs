//! The tree's list of anchored items, read in the order a run places them in (ADR 0052).

use slotmap::SlotMap;

use super::{ItemKey, ItemRecord, record_in};

/// Every anchored item of the tree, so drops and hides find the items anchored to an item without
/// a list in every record. A run reads it sorted by link count, so it places each anchor before
/// the items anchored to it.
#[derive(Debug, Default)]
pub struct AnchoredItems(Vec<ItemKey>);

impl AnchoredItems {
    /// Lists the anchored item `key` names.
    pub fn push(&mut self, key: ItemKey) {
        self.0.push(key);
    }

    /// Takes the item `key` names off the list. The others keep their order, so the list stays
    /// sorted for a run that changes no link.
    pub fn remove(&mut self, key: ItemKey) {
        let index = self
            .0
            .iter()
            .position(|&anchored| anchored == key)
            .expect("The list holds every anchored item");
        self.0.remove(index);
    }

    /// Returns the listed items anchored to the item `anchor` names.
    pub fn anchored_to<'a>(
        &'a self,
        records: &'a SlotMap<ItemKey, ItemRecord>,
        anchor: ItemKey,
    ) -> impl Iterator<Item = ItemKey> + 'a {
        self.0
            .iter()
            .copied()
            .filter(move |&key| record_in(records, key).link.item_above() == Some(anchor))
    }

    /// Returns every listed item, sorted by link count. It sorts only when `links_changed`,
    /// because only a link change alters a link count or appends an item out of order.
    pub fn in_link_count_order(
        &mut self,
        records: &SlotMap<ItemKey, ItemRecord>,
        links_changed: bool,
    ) -> &[ItemKey] {
        if links_changed {
            self.0.sort_unstable_by_key(|&key| link_count(records, key));
        }
        &self.0
    }
}

/// Counts the parent and anchor links from the item `key` names up to its space (ADR 0052's link
/// count). A run places anchored items in the order of this count, because an item's placement
/// reads its anchor's size, and an item always counts more than its anchor.
fn link_count(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> u32 {
    let mut count = 0;
    let mut current = key;
    while let Some(above) = record_in(records, current).link.item_above() {
        count += 1;
        current = above;
    }
    count
}
