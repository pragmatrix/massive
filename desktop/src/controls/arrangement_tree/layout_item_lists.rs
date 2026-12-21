//! Lists of the layout items that depend on each layout item of the tree (ADR 0052).

use slotmap::SecondaryMap;

use super::LayoutItemKey;

/// For each layout item, a list of other layout items that depend on it, so a change of the item
/// reaches them without a search. It is the counterpart of an arrangement's `children`, kept
/// outside the records because few items have such a list.
#[derive(Debug, Default)]
pub struct LayoutItemLists(SecondaryMap<LayoutItemKey, Vec<LayoutItemKey>>);

impl LayoutItemLists {
    /// Returns the list of the item `key` names, in no particular order.
    pub fn of(&self, key: LayoutItemKey) -> &[LayoutItemKey] {
        self.0.get(key).map_or(&[], Vec::as_slice)
    }

    /// Adds `dependent` to the list of the item `key` names.
    pub fn push(&mut self, key: LayoutItemKey, dependent: LayoutItemKey) {
        self.0
            .entry(key)
            .expect("Only a live item gets dependents")
            .or_default()
            .push(dependent);
    }

    /// Takes `dependent` off the list of the item `key` names. A dropped item has no list anymore,
    /// while a link may still name it.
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

    /// Removes the list of the item `key` names and returns it.
    pub fn take(&mut self, key: LayoutItemKey) -> Vec<LayoutItemKey> {
        self.0.remove(key).unwrap_or_default()
    }
}
