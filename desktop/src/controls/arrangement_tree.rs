//! The arrangement tree: all layout items of a task, how they are nested and anchored, and their
//! sizes (ADR 0052).
//!
//! A `LayoutItem` holds only a key. Its methods look up its record in the tree of the current task.

mod hit_testing;
mod layout_item_lists;
mod layout_item_records;
mod layout_run;

use std::any::Any;
use std::cell::{RefCell, RefMut};
use std::collections::HashSet;
use std::mem;
use std::num::NonZeroU32;
use std::thread;
use std::time::Duration;

use massive_applications::task_context;
use massive_geometry::{Size3, Transform, Vector3};
use massive_layout::{ArrangementRule, ChildIndex, MeasuredLayout, Size};
use massive_motion::Interpolation;
use massive_scene::prelude::*;
use massive_scene::{LocationParent, LocationSpace, Presence, TransitionKind};
use slotmap::{SecondaryMap, SparseSecondaryMap};
use tokio::task_local;

use super::{Anchor, Anchoring, Entry, Hit, TargetBox};
use layout_item_records::LayoutItemRecords;
use layout_run::{Scratch, TransitionStyle, transition_timing};

task_local! {
    // Every call borrows the tree only while it runs. It is borrowed already when a closure passed
    // to `Arrangement::update` or `Arrangement::read` touches a layout item.
    static TREE: RefCell<ArrangementTree>;
}

/// All layout items of a task, and what changed since the last layout run.
///
/// The parent and the anchor that an item names always exist. Its owner may be dropped already,
/// because a control drops its layout items in any order.
#[derive(Debug)]
pub struct ArrangementTree {
    records: LayoutItemRecords,
    next_run: NextRun,
    /// `None` before the first run.
    last_run: Option<RunNumber>,
    transition: TransitionStyle,
    /// The hit targets of the items that have one. They are not part of the records, and the map is
    /// sparse, so a hit test visits only these items.
    hit_targets: SparseSecondaryMap<LayoutItemKey, Box<dyn Any + Send + Sync>>,
    scratch: Scratch,
}

/// The items that changed since the last layout run.
#[derive(Debug, Default)]
struct NextRun {
    /// Items to measure again, because their size, rule, or children changed.
    changed: Vec<LayoutItemKey>,
    /// Items that got a new parent or anchor, or lost theirs.
    relinked: Vec<LayoutItemKey>,
}

impl NextRun {
    /// Returns whether nothing has to be laid out.
    ///
    /// Dropped items do not count.
    fn is_empty(&self, records: &LayoutItemRecords) -> bool {
        self.changed
            .iter()
            .chain(&self.relinked)
            .all(|&key| !records.contains(key))
    }
}

/// Identifies a layout run, to tell which items the last one resized.
///
/// It wraps, but at 120 runs per second only after more than a year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunNumber(NonZeroU32);

/// Runs `f` with the arrangement tree of the current task.
///
/// Panics when the task has none, or inside a closure passed to `Arrangement::update` or
/// `Arrangement::read`.
pub fn with_tree<R>(f: impl FnOnce(&mut ArrangementTree) -> R) -> R {
    TREE.try_with(|tree| f(&mut borrow_tree(tree)))
        .unwrap_or_else(|_| {
            panic!(
                "No arrangement tree is installed in this task; install one with \
                 `current_layout::install`"
            )
        })
}

/// Runs `f` like [`with_tree`], but does nothing when the task has no tree or is panicking.
///
/// It is meant for `Drop`.
pub fn try_with_tree(f: impl FnOnce(&mut ArrangementTree)) {
    // A second panic would abort the process.
    if thread::panicking() {
        return;
    }
    let _no_tree = TREE.try_with(|tree| f(&mut borrow_tree(tree)));
}

fn borrow_tree(tree: &RefCell<ArrangementTree>) -> RefMut<'_, ArrangementTree> {
    tree.try_borrow_mut().unwrap_or_else(|_| {
        panic!(
            "The arrangement tree is borrowed already: a closure passed to \
             `Arrangement::update` or `Arrangement::read` touched, created, or dropped a layout \
             item (ADR 0052)"
        )
    })
}

/// Runs `future` with `tree` as its task's arrangement tree.
pub async fn scope<F: Future>(tree: ArrangementTree, future: F) -> F::Output {
    TREE.scope(RefCell::new(tree), future).await
}

slotmap::new_key_type! {
    /// Identifies a layout item.
    ///
    /// The key of a dropped item is not used again.
    pub struct LayoutItemKey;
}

/// A box that a control shows on screen, inside an arrangement or anchored to another item.
///
/// It stays in the layout until the control drops it.
#[derive(Debug)]
pub struct LayoutItem {
    item: LayoutItemRef,
}

impl LayoutItem {
    pub fn to_ref(&self) -> LayoutItemRef {
        self.item
    }
}

/// Removes the item from the tree, and detaches the items inside it and anchored to it.
impl Drop for LayoutItem {
    fn drop(&mut self) {
        try_with_tree(|tree| tree.remove(self.item));
    }
}

/// A reference to a layout item that another control may hold, to anchor to it or to read its box.
///
/// Once the item was dropped, its box is `None`, and anchoring to it panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutItemRef(LayoutItemKey);

impl LayoutItemRef {
    fn new(key: LayoutItemKey) -> Self {
        Self(key)
    }

    /// Returns the item's key, also when the item was dropped.
    fn key(self) -> LayoutItemKey {
        self.0
    }

    /// Returns where the item is once its animations have ended, as of the last layout run.
    ///
    /// Returns `None` when that run did not place the item, and when the item or one above it got a
    /// new parent or anchor since.
    pub fn target_box(self) -> Option<TargetBox> {
        with_tree(|tree| tree.target_box(self))
    }
}

/// A new size of a layout item, for its control to apply.
#[must_use]
#[derive(Debug)]
pub struct Resize {
    size: Size<3>,
    /// Whether the item just appeared, so there is no earlier size to animate from.
    first_size: bool,
}

impl Resize {
    /// Calls `apply` with the size.
    ///
    /// For an item that just appeared, the changes `apply` makes snap instead of animating.
    pub fn apply<R>(self, apply: impl FnOnce(Size3) -> R) -> R {
        let _first_size_snaps = self.first_size.then(task_context::snap_scope);
        apply(self.size.into())
    }
}

/// The layout items that a layout run resized.
///
/// [`current_layout::lay_out`](super::current_layout::lay_out) fills it. Pass the same one to every
/// run, so layout does not allocate.
#[derive(Debug, Default)]
pub struct Resizes {
    /// The items whose control has not taken the new size yet, with whether they just appeared.
    ///
    /// Not a sparse map, because a new panel size resizes every panel at once, and hashing makes
    /// that about 40% slower (measured 2026-12-22 with 800 items).
    first_sizes: SecondaryMap<LayoutItemKey, bool>,
    /// All resized items, because iterating over `first_sizes` would visit every item of the tree.
    resized: Vec<LayoutItemKey>,
}

impl Resizes {
    /// Takes the new size of `item`.
    ///
    /// Returns `None` when its size did not change or was taken already.
    pub fn take(&mut self, item: &LayoutItem) -> Option<Resize> {
        let item = item.to_ref();
        let first_size = self.first_sizes.remove(item.key())?;
        let size = with_tree(|tree| tree.placed_size(item))
            .expect("An item the run resized stays placed until the size walk ends");
        Some(Resize { size, first_size })
    }

    /// Returns whether no item was resized.
    pub fn is_empty(&self) -> bool {
        self.resized.is_empty()
    }

    /// Adds a resized item.
    ///
    /// `first_size` says whether it just appeared.
    fn insert(&mut self, key: LayoutItemKey, first_size: bool) {
        self.first_sizes.insert(key, first_size);
        self.resized.push(key);
    }

    /// Removes all items and returns those whose size no control took.
    fn drain(&mut self) -> impl Iterator<Item = LayoutItemKey> {
        let Self {
            first_sizes,
            resized,
        } = self;
        resized
            .drain(..)
            .filter(|&key| first_sizes.remove(key).is_some())
    }
}

/// What the tree stores for one layout item.
#[derive(Debug)]
pub struct LayoutItemRecord {
    link: Link,
    kind: LayoutItemKind,
    location: ItemLocation,
    /// The size the last run gave the item. `None` while the item is not placed, and then nothing
    /// below it is placed either.
    placed: Option<Size<3>>,
    /// How the item appears when a run places it after it was not placed.
    entry: Entry,
    /// The last run that resized the item or an item it owns.
    resized_in_run: Option<RunNumber>,
    /// Of several items in one plane, the one on the highest layer is hit.
    hit_layer: i16,
    /// Whether the items inside it can be hit only where they lie inside its box.
    clips_contained_hits: bool,
}

// Every layout item has a record, so records stay within four cache lines of 64 bytes. Box a large
// field that few items use. The slot map adds a `u32` to each record.
const _: () = assert!(
    (mem::size_of::<LayoutItemRecord>() + mem::size_of::<u32>())
        .next_multiple_of(mem::align_of::<LayoutItemRecord>())
        <= 4 * 64
);

/// What a layout item gets its size from.
#[derive(Debug)]
enum LayoutItemKind {
    Leaf {
        measured: MeasuredLayout<3>,
    },
    Arrangement {
        /// `None` until the first run.
        measured: Option<MeasuredLayout<3>>,
        rule: Box<dyn ArrangementRule>,
        /// The items inside the arrangement, in order.
        children: Vec<LayoutItemKey>,
        /// Whether the rule or the children changed since the children were placed.
        needs_place: bool,
    },
}

/// How a layout item is attached to the tree.
///
/// `owner` is set only for an outpost, and every new link starts without one.
#[derive(Debug)]
enum Link {
    /// Not attached, so no run places it.
    Detached,
    /// Inside the arrangement `parent`.
    Contained {
        parent: LayoutItemKey,
        owner: Option<LayoutItemKey>,
    },
    /// Anchored to another item or to a space. Boxed to keep the records small, because few items
    /// are anchored.
    Anchored {
        to: Box<(Anchor, Anchoring)>,
        owner: Option<LayoutItemKey>,
    },
}

/// The scene location that shows a layout item.
///
/// It holds where the item ends up, while the renderer may still animate it there.
#[derive(Debug)]
struct ItemLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

/// The panic message for a size that is read too early.
///
/// A run measures all new arrangements before it reads their size.
const MEASURED: &str = "A run measures an arrangement before reading its size";

impl ArrangementTree {
    /// Creates an empty tree whose runs animate with `duration` and `interpolation`.
    pub fn new(duration: Duration, interpolation: Interpolation) -> Self {
        Self {
            records: LayoutItemRecords::default(),
            next_run: NextRun::default(),
            last_run: None,
            transition: TransitionStyle {
                duration,
                interpolation,
            },
            hit_targets: SparseSecondaryMap::new(),
            scratch: Scratch::default(),
        }
    }

    /// Returns whether a layout run has anything to do.
    pub fn needs_layout(&self) -> bool {
        !self.next_run.is_empty(&self.records)
    }

    /// Creates a leaf that is not attached yet.
    pub fn create_leaf(&mut self, measured: MeasuredLayout<3>) -> LayoutItem {
        self.create_record(LayoutItemKind::Leaf { measured })
    }

    /// Creates an arrangement that is not attached yet.
    pub fn create_arrangement(&mut self, rule: Box<dyn ArrangementRule>) -> LayoutItem {
        let kind = LayoutItemKind::Arrangement {
            measured: None,
            rule,
            children: Vec::new(),
            needs_place: false,
        };
        let arrangement = self.create_record(kind);
        self.mark_changed(arrangement.item.key());
        arrangement
    }

    /// Removes `item` and detaches the items inside it and anchored to it.
    pub fn remove(&mut self, item: LayoutItemRef) {
        let key = self.live_key(item);
        self.unlink(key);
        self.hit_targets.remove(key);
        let detached = self.records.remove(key);
        self.next_run.relinked.extend(detached);
    }

    /// Moves `child` into `arrangement`.
    ///
    /// `index` counts the children without `child`, and `owner` is given only for an outpost.
    ///
    /// Panics if that would close a cycle.
    pub fn insert_at<L: ArrangementRule>(
        &mut self,
        arrangement: LayoutItemRef,
        index: ChildIndex,
        child: LayoutItemRef,
        input: L::ChildInput,
        owner: Option<LayoutItemRef>,
    ) {
        let parent = self.live_key(arrangement);
        let child = self.live_key(child);
        let owner = owner.map(|owner| self.live_key(owner));
        self.records.assert_no_cycle(child, Some(parent), owner);
        self.unlink(child);
        let (children, rule) = children_and_rule(&mut self.records[parent]);
        assert!(
            *index <= children.len(),
            "Index {} is past the end of an arrangement of {} children",
            *index,
            children.len()
        );
        children.insert(*index, child);
        rule_as::<L>(rule).child_inserted(index, input);
        let link = Link::Contained {
            parent,
            owner: outpost_owner(owner, Some(parent)),
        };
        self.records.replace_link(child, link);
        self.next_run.relinked.push(child);
        self.mark_changed(parent);
    }

    /// Anchors `item`, or changes its anchoring.
    ///
    /// `owner` is given only for an outpost.
    ///
    /// Panics if that would close a cycle.
    pub fn anchor_to(
        &mut self,
        item: LayoutItemRef,
        anchor: Anchor,
        anchoring: Anchoring,
        owner: Option<LayoutItemRef>,
    ) {
        let key = self.live_key(item);
        let anchor_key = match anchor {
            Anchor::Space(_) => None,
            Anchor::LayoutItem(anchor_item) => Some(self.live_key(anchor_item)),
        };
        let owner = owner.map(|owner| self.live_key(owner));
        self.records.assert_no_cycle(key, anchor_key, owner);
        self.unlink(key);
        let link = Link::Anchored {
            to: Box::new((anchor, anchoring)),
            owner: outpost_owner(owner, anchor_key),
        };
        self.records.replace_link(key, link);
        self.next_run.relinked.push(key);
    }

    /// Makes `item` an outpost of `owner`.
    ///
    /// Panics if `item` is not attached or if that would close a cycle.
    pub fn owned_by(&mut self, item: LayoutItemRef, owner: LayoutItemRef) {
        let key = self.live_key(item);
        let owner = self.live_key(owner);
        let link = &self.records[key].link;
        assert!(
            !matches!(link, Link::Detached),
            "A detached layout item has no owner: insert or anchor it first, or name the owner \
             with `insert_outpost` or `anchor_outpost` (ADR 0052)"
        );
        self.records
            .assert_no_cycle(key, link.item_above(), Some(owner));
        let mut link = self.records.replace_link(key, Link::Detached);
        link.set_owner(owner);
        self.records.replace_link(key, link);
    }

    /// Takes `item` out of its arrangement or off its anchor.
    pub fn detach(&mut self, item: LayoutItemRef) {
        let key = self.live_key(item);
        if let Link::Detached = self.records[key].link {
            return;
        }
        self.unlink(key);
        self.next_run.relinked.push(key);
    }

    /// Replaces the input that the rule of `arrangement` keeps for `child`.
    pub fn set_child_input<L: ArrangementRule>(
        &mut self,
        arrangement: LayoutItemRef,
        child: LayoutItemRef,
        input: L::ChildInput,
    ) {
        let key = self.live_key(arrangement);
        let child = self.live_key(child);
        let (children, rule) = children_and_rule(&mut self.records[key]);
        let index = index_of(children, child)
            .unwrap_or_else(|| panic!("The layout item is not a child of this arrangement"));
        // A rule has no call for a changed input, so the child leaves and enters again.
        let rule = rule_as::<L>(rule);
        rule.child_removed(index);
        rule.child_inserted(index, input);
        self.mark_changed(key);
    }

    /// Changes the rule of `arrangement`, which the next run then lays out again.
    pub fn update_rule<L: Any>(&mut self, arrangement: LayoutItemRef, change: impl FnOnce(&mut L)) {
        let key = self.live_key(arrangement);
        let (_, rule) = children_and_rule(&mut self.records[key]);
        change(rule_as::<L>(rule));
        self.mark_changed(key);
    }

    /// Calls `read` with the rule of `arrangement` and the sizes of its children.
    ///
    /// Returns `None` while a child has not been measured yet.
    pub fn read_rule<L: Any, R>(
        &mut self,
        arrangement: LayoutItemRef,
        read: impl FnOnce(&L, &[MeasuredLayout<3>]) -> R,
    ) -> Option<R> {
        let key = self.live_key(arrangement);
        let Self {
            records, scratch, ..
        } = self;
        let measurements = scratch.child_measurements(records, key)?;
        let (_, rule) = children_and_rule(&mut records[key]);
        Some(read(rule_as::<L>(rule), measurements))
    }

    pub fn child_count(&self, arrangement: LayoutItemRef) -> usize {
        let key = self.live_key(arrangement);
        self.records[key].kind.children().len()
    }

    /// Sets the size of `leaf`, which the next run then lays out again if the size changed.
    pub fn set_measured(&mut self, leaf: LayoutItemRef, measured: MeasuredLayout<3>) {
        let key = self.live_key(leaf);
        let LayoutItemKind::Leaf { measured: current } = &mut self.records[key].kind else {
            unreachable!("Only a `Leaf` handle sets a measured size");
        };
        if *current == measured {
            return;
        }
        *current = measured;
        self.mark_changed(key);
    }

    /// Sets how `item` appears when a run places it after it was not placed.
    pub fn set_entry(&mut self, item: LayoutItemRef, entry: Entry) {
        let key = self.live_key(item);
        self.records[key].entry = entry;
    }

    pub fn location_of(&self, item: LayoutItemRef) -> Id<Location> {
        self.records[self.live_key(item)].location.id()
    }

    /// Returns the size `item` asks for.
    ///
    /// For an arrangement it is the one from the last run, and `None` before its first run.
    pub fn measured_of(&self, item: LayoutItemRef) -> Option<MeasuredLayout<3>> {
        self.records[self.live_key(item)].measured()
    }

    /// Returns the size the last run gave `item`, or `None` while `item` is not placed.
    pub fn placed_size(&self, item: LayoutItemRef) -> Option<Size<3>> {
        self.records[self.live_key(item)].placed
    }

    /// Returns whether the last run resized `item` or anything it owns.
    pub fn resized_below(&self, item: LayoutItemRef) -> bool {
        let resized_in_run = self.records[self.live_key(item)].resized_in_run;
        resized_in_run.is_some_and(|run| Some(run) == self.last_run)
    }

    /// Returns whether the last run placed `item` and everything above it visibly.
    ///
    /// An item that got a new parent or anchor since then counts as shown when it was visible
    /// itself.
    pub fn is_shown(&self, item: LayoutItemRef) -> bool {
        self.records.is_shown(item.key())
    }

    /// See [`LayoutItemRef::target_box`].
    pub fn target_box(&self, item: LayoutItemRef) -> Option<TargetBox> {
        self.records.target_box(item.key())
    }

    /// Detaches `item` and its outposts and fades out those that are visible.
    ///
    /// Returns how long the fade takes, or `None` when nothing fades.
    pub fn fade_out(&mut self, item: LayoutItemRef) -> Option<Duration> {
        let item = self.live_key(item);
        // Collected first, because detaching an item clears its owner. `item` comes first, because
        // it may be anchored to one of its outposts and fades only while that is attached.
        let mut taken_out = vec![item];
        taken_out.extend(self.records.outposts_of(item));
        let is_taken_out: HashSet<LayoutItemKey> = taken_out.iter().copied().collect();
        // An outpost below another item of the list fades with that item.
        taken_out.retain(|&key| {
            let mut above = self.records.upward(key).skip(1);
            key == item || !above.any(|(key, _)| is_taken_out.contains(&key))
        });
        let mut fades = false;
        for key in taken_out {
            fades |= self.fade_item(key);
        }
        fades.then_some(self.transition.duration)
    }

    /// Detaches the item `key` and fades it out if it is visible. Returns whether it fades.
    fn fade_item(&mut self, key: LayoutItemKey) -> bool {
        let item = LayoutItemRef::new(key);
        // Read before detaching, because a detached item has no presence.
        let target_presence = self.records.target_presence(key);
        self.detach(item);
        let Some((presence, space)) = target_presence.filter(|(presence, _)| presence.alpha > 0.0)
        else {
            return false;
        };
        let Some(timing) = transition_timing(self.transition) else {
            return false;
        };
        let record = &mut self.records[key];
        record.placed = None;
        let faded = Presence {
            alpha: 0.0,
            ..presence
        };
        // The fade runs at the root of the space. The renderer restarts a fade when something above
        // it moves, and the control would then be dropped before the fade ends.
        record
            .location
            .transition(space.into(), faded, TransitionKind::Animate(timing));
        true
    }

    fn create_record(&mut self, kind: LayoutItemKind) -> LayoutItem {
        let record = LayoutItemRecord {
            link: Link::Detached,
            kind,
            location: ItemLocation::hidden(),
            placed: None,
            entry: Entry::AtOnce,
            resized_in_run: None,
            hit_layer: 0,
            clips_contained_hits: false,
        };
        LayoutItem {
            item: LayoutItemRef::new(self.records.insert(record)),
        }
    }

    /// Detaches the item `key` and tells the rule of its arrangement.
    fn unlink(&mut self, key: LayoutItemKey) {
        match self.records.replace_link(key, Link::Detached) {
            Link::Detached | Link::Anchored { .. } => {}
            Link::Contained { parent, .. } => {
                let (children, rule) = children_and_rule(&mut self.records[parent]);
                let index = index_of(children, key).expect("A parent lists its children");
                children.remove(*index);
                rule.child_removed(index);
                self.mark_changed(parent);
            }
        }
    }

    /// Lets the next run measure the item `key` again.
    fn mark_changed(&mut self, key: LayoutItemKey) {
        self.next_run.changed.push(key);
    }

    /// Returns the key of `item`.
    ///
    /// Panics when the item was dropped.
    fn live_key(&self, item: LayoutItemRef) -> LayoutItemKey {
        let key = item.key();
        assert!(
            self.records.contains(key),
            "The call names a dropped layout item"
        );
        key
    }
}

impl LayoutItemRecord {
    /// See [`ArrangementTree::measured_of`].
    fn measured(&self) -> Option<MeasuredLayout<3>> {
        match &self.kind {
            LayoutItemKind::Leaf { measured } => Some(*measured),
            LayoutItemKind::Arrangement { measured, .. } => *measured,
        }
    }

    /// Marks the item as not placed and hides it.
    ///
    /// `location_above` is the location of its parent or anchor, and `above_disappears` says
    /// whether that disappears in this run. Returns whether the item does, which is not the case
    /// when it fades out or was hidden before.
    fn hide(&mut self, location_above: Option<LocationParent>, above_disappears: bool) -> bool {
        let was_placed = self.placed.take().is_some();
        let waits_at_root =
            !was_placed && matches!(self.location.parent(), LocationParent::Root(_));
        // Under `location_above`, the item is hidden together with what is above it. If it waits at
        // a root, it is invisible or fading out already.
        if Some(self.location.parent()) != location_above && !waits_at_root {
            let hidden = Presence {
                alpha: 0.0,
                ..self.location.presence()
            };
            self.location
                .show_at_once(LocationSpace::World.into(), hidden);
            return true;
        }
        let disappears = was_placed && above_disappears;
        if disappears {
            // An animating location stays visible, whatever is above it.
            self.location.end_animation();
        }
        disappears
    }
}

impl Link {
    /// Returns the parent or the item it is anchored to.
    fn item_above(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached => None,
            Self::Contained { parent, .. } => Some(*parent),
            Self::Anchored { to, .. } => match to.0 {
                Anchor::Space(_) => None,
                Anchor::LayoutItem(anchor) => Some(anchor.key()),
            },
        }
    }

    /// Returns the owner that an outpost names, or else the parent or anchor.
    ///
    /// An outpost's owner may be dropped already.
    fn next_owner(&self) -> Option<LayoutItemKey> {
        self.outpost_owner().or(self.item_above())
    }

    /// Returns the item it is anchored to.
    fn anchor_item(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached | Self::Contained { .. } => None,
            Self::Anchored { .. } => self.item_above(),
        }
    }

    /// Returns the owner that an outpost names.
    fn outpost_owner(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached => None,
            Self::Contained { owner, .. } | Self::Anchored { owner, .. } => *owner,
        }
    }

    /// Sets the owner of an attached item.
    fn set_owner(&mut self, owner: LayoutItemKey) {
        let above = self.item_above();
        let (Self::Contained { owner: slot, .. } | Self::Anchored { owner: slot, .. }) = self
        else {
            unreachable!("Only a linked item has an owner");
        };
        *slot = outpost_owner(Some(owner), above);
    }
}

impl LayoutItemKind {
    /// Returns the items inside it, in order.
    fn children(&self) -> &[LayoutItemKey] {
        match self {
            Self::Leaf { .. } => &[],
            Self::Arrangement { children, .. } => children,
        }
    }
}

impl ItemLocation {
    /// Creates an invisible location.
    fn hidden() -> Self {
        let transform = Transform::IDENTITY.submit();
        let location = Location::new(LocationSpace::World, &transform)
            .with_alpha(0.0)
            .submit();
        Self {
            location,
            transform,
        }
    }

    fn id(&self) -> Id<Location> {
        self.location.id()
    }

    fn parent(&self) -> LocationParent {
        self.location.value().parent
    }

    fn presence(&self) -> Presence {
        Presence {
            transform: *self.transform.value(),
            alpha: self.location.value().alpha(),
        }
    }

    /// Ends its animation and shows it where it was heading.
    fn end_animation(&mut self) {
        self.show_at_once(self.parent(), self.presence());
    }

    /// Shows the location at once.
    ///
    /// That ends a running animation, even when the values stay the same.
    fn show_at_once(&mut self, parent: LocationParent, presence: Presence) {
        self.transition(parent, presence, TransitionKind::AtOnce);
    }

    /// Moves the location in the way `kind` says.
    fn transition(&mut self, parent: LocationParent, presence: Presence, kind: TransitionKind) {
        self.location
            .transition(&mut self.transform, parent, presence, kind);
    }
}

/// Returns the children and the rule of the arrangement `record`.
fn children_and_rule(
    record: &mut LayoutItemRecord,
) -> (
    &mut Vec<LayoutItemKey>,
    &mut (dyn ArrangementRule + 'static),
) {
    match &mut record.kind {
        LayoutItemKind::Arrangement { rule, children, .. } => (children, rule.as_mut()),
        LayoutItemKind::Leaf { .. } => {
            unreachable!("Arrangement handles and parent links name arrangements")
        }
    }
}

/// Returns `rule` as its concrete type.
fn rule_as<'a, L: Any>(rule: &'a mut (dyn ArrangementRule + 'static)) -> &'a mut L {
    let rule: &mut dyn Any = rule;
    rule.downcast_mut()
        .expect("An arrangement's rule has the type its handle names")
}

/// Returns the owner to store in a link, which is `None` when it is the parent or anchor `above`
/// anyway.
fn outpost_owner(
    owner: Option<LayoutItemKey>,
    above: Option<LayoutItemKey>,
) -> Option<LayoutItemKey> {
    owner.filter(|&owner| Some(owner) != above)
}

fn index_of(children: &[LayoutItemKey], child: LayoutItemKey) -> Option<ChildIndex> {
    children
        .iter()
        .position(|&candidate| candidate == child)
        .map(Into::into)
}

/// Returns where and how visibly an item of `size` sits when `anchoring` pins it to an anchor box
/// of `anchor_size`.
///
/// A space anchors with a box of size zero, so the item is pinned to its origin.
fn anchored_presence(anchoring: &Anchoring, anchor_size: Size<3>, size: Size<3>) -> Presence {
    let anchor_point = anchoring.anchor_point * Vector3::from(Size3::from(anchor_size));
    let pinned_point = anchoring.item_point * Vector3::from(Size3::from(size));
    let transform = Transform::from_translation(anchor_point)
        * anchoring.transform
        * Transform::from_translation(-pinned_point);
    Presence::new(transform, anchoring.visible)
}
