//! Finds the items that depend on a layout item, such as those anchored to it.

use slotmap::SecondaryMap;

use super::LayoutItemKey;

/// For each layout item, the items that depend on it in one way, such as those anchored to it.
#[derive(Debug, Default)]
pub struct LayoutItemLists(SecondaryMap<LayoutItemKey, Vec<LayoutItemKey>>);

impl LayoutItemLists {
    /// Returns the items that depend on `key`, in no particular order.
    pub fn of(&self, key: LayoutItemKey) -> &[LayoutItemKey] {
        self.0.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn push(&mut self, key: LayoutItemKey, dependent: LayoutItemKey) {
        self.0
            .entry(key)
            .expect("Only a live item gets dependents")
            .or_default()
            .push(dependent);
    }

    /// Removes `dependent`.
    ///
    /// Does nothing when `key` was dropped.
    pub fn remove(&mut self, key: LayoutItemKey, dependent: LayoutItemKey) {
        let Some(list) = self.0.get_mut(key) else {
            return;
        };
        let index = list
            .iter()
            .position(|&listed| listed == dependent)
            .expect("The list of a live item holds every dependent");
        list.swap_remove(index);
    }

    /// Removes and returns all items that depend on `key`.
    pub fn take(&mut self, key: LayoutItemKey) -> Vec<LayoutItemKey> {
        self.0.remove(key).unwrap_or_default()
    }
}
