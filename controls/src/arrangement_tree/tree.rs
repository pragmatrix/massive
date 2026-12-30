//! The tree itself: all layout items of a task, how they are nested and anchored, and their sizes
//! (ADR 0052).
//!
//! A `LayoutItem` holds only a key. Its methods look up its record in the tree of the current task.

mod arrangement;
mod hit_testing;
mod layout_item;
mod layout_item_lists;
mod layout_item_records;
mod layout_run;

use std::any::Any;
use std::cell::{RefCell, RefMut};
use std::mem;

use massive_context as task_context;
use massive_geometry::{Size3, Transform, Vector3};
use massive_layout::{ArrangementLayouter, ChildIndex, MeasuredLayout, Size};
use massive_motion::MotionProfile;
use massive_scene::prelude::*;
use massive_scene::{LocationParent, LocationSpace, Presence, TransitionKind};
use slotmap::{SecondaryMap, SparseSecondaryMap};
use smallvec::SmallVec;
use tokio::task_local;

use super::Hit;
use layout_item_records::LayoutItemRecords;
use layout_run::Scratch;

pub use arrangement::Arrangement;
pub use layout_item::{Anchor, Anchoring, Leaf, TargetBox};

task_local! {
    // Every call borrows the tree only while it runs. It is borrowed already when a closure passed
    // to `Arrangement::update`, `Arrangement::read`, or `ControlChildren::update_input` touches a
    // layout item.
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
    /// How items move when a run animates.
    motion_profile: MotionProfile,
    /// The hit targets of the items that have one. They are not part of the records, and the map is
    /// sparse, so a hit test visits only these items.
    hit_targets: SparseSecondaryMap<LayoutItemKey, Box<dyn Any + Send + Sync>>,
    scratch: Scratch,
}

/// The items that changed since the last layout run.
#[derive(Debug, Default)]
struct NextRun {
    /// Items to measure again, because their size, layouter, or children changed.
    ///
    /// Those that exist have `needs_measure` set, so none is listed twice.
    changed: Vec<LayoutItemKey>,
    /// Items that got a new parent or anchor, or lost theirs.
    relinked: Vec<LayoutItemKey>,
    /// Items that start to follow another item, each with its leader.
    ///
    /// They start at the end of the run, because a new item has no place in the scene before it.
    followers: Vec<(LayoutItemKey, LayoutItemRef)>,
    /// Items that come out of a box if the run makes them appear.
    entrances: Vec<(LayoutItemKey, TargetBox)>,
}

impl NextRun {
    /// Returns whether nothing has to be laid out.
    ///
    /// Dropped items do not count, and neither do entrances, because they only change how a run
    /// makes an item appear.
    fn is_empty(&self, records: &LayoutItemRecords) -> bool {
        self.changed
            .iter()
            .chain(&self.relinked)
            .chain(self.followers.iter().map(|(follower, _)| follower))
            .all(|&key| !records.contains(key))
    }
}

/// Runs `f` with the arrangement tree of the current task.
///
/// Panics when the task has none, or inside a closure passed to `Arrangement::update`,
/// `Arrangement::read`, or `ControlChildren::update_input`.
pub fn with_tree<R>(f: impl FnOnce(&mut ArrangementTree) -> R) -> R {
    TREE.try_with(|tree| f(&mut borrow_tree(tree)))
        .unwrap_or_else(|_| {
            panic!(
                "No arrangement tree is installed in this task; install one with \
                 `current_layout::install`"
            )
        })
}

fn borrow_tree(tree: &RefCell<ArrangementTree>) -> RefMut<'_, ArrangementTree> {
    tree.try_borrow_mut().unwrap_or_else(|_| {
        panic!(
            "The arrangement tree is borrowed already: a closure passed to \
             `Arrangement::update`, `Arrangement::read`, or `ControlChildren::update_input` \
             touched, created, or dropped a layout item (ADR 0052)"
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
///
/// Panics when the task has no tree. The item would otherwise stay in the layout of its own task.
impl Drop for LayoutItem {
    fn drop(&mut self) {
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            tree.unlink(key);
            tree.hit_targets.remove(key);
            let detached = tree.records.remove(key);
            tree.next_run.relinked.extend(detached);
        });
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
        with_tree(|tree| tree.records.target_box(self.key()))
    }

    /// Returns the transform of the item relative to `other` once both have stopped animating, as of
    /// the last layout run.
    ///
    /// Unlike two target boxes, it also answers while something that contains both is taken out of
    /// the tree, such as a project that is ungrouped.
    ///
    /// Returns `None` when one of them is not visible or was dropped, and when one of them moved
    /// without the other since.
    pub(crate) fn target_transform_relative_to(self, other: LayoutItemRef) -> Option<Transform> {
        with_tree(|tree| {
            tree.records
                .target_transform_relative_to(self.key(), other.key())
        })
    }

    /// Returns the item and its owners, from the inside out, up to but without `end`.
    ///
    /// Without it, finding a control would mean searching all controls inside the one that `end`
    /// belongs to.
    ///
    /// Returns `None` when `end` is not among them, such as for an item that was dropped.
    pub(crate) fn owners_below(self, end: LayoutItemRef) -> Option<ItemChain> {
        with_tree(|tree| {
            let mut owners = SmallVec::new();
            for key in tree.records.outward(self.key()) {
                if key == end.key() {
                    return Some(ItemChain(owners));
                }
                owners.push(LayoutItemRef::new(key));
            }
            None
        })
    }

    /// Returns the scene location that the item is placed with.
    ///
    /// Place something relative to it, so that it moves with the item.
    pub fn location(self) -> Id<Location> {
        with_tree(|tree| tree.records[tree.live_key(self)].location.id())
    }

    /// Returns the size the item asks for, or `None` before the first run of an arrangement.
    pub fn measured(self) -> Option<MeasuredLayout<3>> {
        with_tree(|tree| tree.records[tree.live_key(self)].measured())
    }
}

/// The number of layout items that an [`ItemChain`] holds without allocating.
///
/// A view in the root project has 8 items below the outermost one: its own, two for each of the
/// three controls around it (instance, launcher, project), and the arrangement that holds the root
/// project. Each nested project adds two, so this is enough for four of them. An estimate, bounded
/// below by the 8 and above by the 8 bytes that each item takes on the stack.
const INLINE_CHAIN_LENGTH: usize = 16;

/// A layout item and its owners, from the inside out.
///
/// They are collected first, because owners lead outwards and a walk through the controls goes
/// inwards.
#[derive(Debug)]
pub struct ItemChain(SmallVec<[LayoutItemRef; INLINE_CHAIN_LENGTH]>);

impl ItemChain {
    /// Returns the items from the outside in.
    pub fn outside_in(&self) -> impl Iterator<Item = LayoutItemRef> {
        self.0.iter().rev().copied()
    }
}

/// A new size of a layout item, for its control to apply.
#[must_use]
#[derive(Debug)]
pub struct Resize {
    size: Size<3>,
    /// Whether the size shows at once, because the item was not placed before or is not visible.
    snaps: bool,
}

impl Resize {
    /// Calls `apply` with the size.
    ///
    /// For an item that just appeared or is not visible, the changes `apply` makes snap instead of
    /// animating.
    pub fn apply<R>(self, apply: impl FnOnce(Size3) -> R) -> R {
        let _snap_scope = self.snaps.then(task_context::snap_scope);
        apply(self.size.into())
    }
}

/// The layout items that a layout run resized.
///
/// [`current_layout::lay_out`](super::current_layout::lay_out) fills it. Pass the same one to every
/// run, so layout does not allocate.
#[derive(Debug, Default)]
pub struct Resizes {
    /// The resized items and all their owners. `None` when only an item it owns was resized, or when
    /// the control took the size already.
    ///
    /// Not a sparse map, because a new panel size resizes every panel at once, and hashing makes
    /// that about 40% slower (measured 2026-12-22 with 800 items).
    entries: SecondaryMap<LayoutItemKey, Option<Resize>>,
    /// The keys of `entries`, because iterating over that would visit every item of the tree.
    keys: Vec<LayoutItemKey>,
}

impl Resizes {
    /// Takes the new size of `item`.
    ///
    /// Returns `None` when its size did not change or was taken already.
    pub fn take(&mut self, item: &LayoutItem) -> Option<Resize> {
        self.entries.get_mut(item.to_ref().key())?.take()
    }

    /// Returns whether the run resized `item` or an item it owns.
    ///
    /// Only then does its control have to apply the layout.
    pub fn affects(&self, item: &LayoutItem) -> bool {
        self.entries.contains_key(item.to_ref().key())
    }

    /// Returns whether no item was resized.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Returns how many items were resized or own one that was.
    ///
    /// Without it, a control could not tell when visiting the resized items takes fewer steps than
    /// visiting all its children.
    pub(crate) fn item_count(&self) -> usize {
        self.keys.len()
    }

    /// Returns the item at `position` among those counted by [`Self::item_count`].
    ///
    /// Their order means nothing. It is not an iterator, because the control that walks them passes
    /// the resizes on to each.
    pub(crate) fn item_at(&self, position: usize) -> LayoutItemRef {
        LayoutItemRef::new(self.keys[position])
    }

    /// Lists the item `key` with its new size. Returns whether the item was not listed before.
    fn insert(&mut self, key: LayoutItemKey, resize: Option<Resize>) -> bool {
        let is_new = self.entries.insert(key, resize).is_none();
        if is_new {
            self.keys.push(key);
        }
        is_new
    }

    /// Lists the owner `key` of a resized item. Returns whether it was not listed before.
    fn insert_owner(&mut self, key: LayoutItemKey) -> bool {
        !self.entries.contains_key(key) && self.insert(key, None)
    }

    /// Removes all items and returns those whose size no control took.
    fn drain(&mut self) -> impl Iterator<Item = LayoutItemKey> {
        let Self { entries, keys } = self;
        keys.drain(..)
            .filter(|&key| entries.remove(key).flatten().is_some())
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
    /// Whether the item is listed to be measured, so that it is not listed again. Measuring it
    /// clears this.
    needs_measure: bool,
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
        layouter: Box<dyn ArrangementLayouter>,
        /// The items inside the arrangement, in order.
        children: Vec<LayoutItemKey>,
        /// Whether the layouter or the children changed since the children were placed.
        needs_place: bool,
    },
}

/// How a layout item is attached to the tree.
#[derive(Debug)]
enum Link {
    /// Not attached, so no run places it.
    Detached,
    /// Inside the arrangement `parent`.
    Contained { parent: LayoutItemKey },
    /// Anchored to another item or to a space. Boxed to keep the records small, because few items
    /// are anchored.
    Anchored {
        to: Box<(Anchor, Anchoring)>,
        /// Set only for an outpost.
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
    /// Creates an empty tree whose runs animate with `motion_profile`.
    pub fn new(motion_profile: MotionProfile) -> Self {
        Self {
            records: LayoutItemRecords::default(),
            next_run: NextRun::default(),
            motion_profile,
            hit_targets: SparseSecondaryMap::new(),
            scratch: Scratch::default(),
        }
    }

    /// Returns whether a layout run has anything to do.
    pub fn needs_layout(&self) -> bool {
        !self.next_run.is_empty(&self.records)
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
            // The anchor is the owner anyway.
            owner: owner.filter(|&owner| Some(owner) != anchor_key),
        };
        self.records.replace_link(key, link);
        self.next_run.relinked.push(key);
    }

    fn create_record(&mut self, kind: LayoutItemKind) -> LayoutItem {
        let record = LayoutItemRecord {
            link: Link::Detached,
            kind,
            location: ItemLocation::hidden(),
            placed: None,
            needs_measure: false,
        };
        LayoutItem {
            item: LayoutItemRef::new(self.records.insert(record)),
        }
    }

    /// Detaches the item `key` and tells the layouter of its arrangement.
    fn unlink(&mut self, key: LayoutItemKey) {
        match self.records.replace_link(key, Link::Detached) {
            Link::Detached | Link::Anchored { .. } => {}
            Link::Contained { parent } => {
                let (children, layouter) = children_and_layouter(&mut self.records[parent]);
                let index = index_of(children, key).expect("A parent lists its children");
                children.remove(*index);
                layouter.child_removed(index);
                self.mark_changed(parent);
            }
        }
    }

    /// Lets the next run measure the item `key` again.
    fn mark_changed(&mut self, key: LayoutItemKey) {
        if !mem::replace(&mut self.records[key].needs_measure, true) {
            self.next_run.changed.push(key);
        }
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
    /// See [`LayoutItemRef::measured`].
    fn measured(&self) -> Option<MeasuredLayout<3>> {
        match &self.kind {
            LayoutItemKind::Leaf { measured } => Some(*measured),
            LayoutItemKind::Arrangement { measured, .. } => *measured,
        }
    }
}

impl Link {
    /// Returns the parent or the item it is anchored to.
    fn item_above(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached => None,
            Self::Contained { parent } => Some(*parent),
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
            Self::Detached | Self::Contained { .. } => None,
            Self::Anchored { owner, .. } => *owner,
        }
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

    /// Makes it invisible at once, whatever is above it.
    fn hide(&mut self) {
        let hidden = Presence {
            alpha: 0.0,
            ..self.presence()
        };
        // Below another location, it would show again together with that.
        self.show_at_once(LocationSpace::World.into(), hidden);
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

/// Returns the children and the layouter of the arrangement `record`.
fn children_and_layouter(
    record: &mut LayoutItemRecord,
) -> (
    &mut Vec<LayoutItemKey>,
    &mut (dyn ArrangementLayouter + 'static),
) {
    match &mut record.kind {
        LayoutItemKind::Arrangement {
            layouter, children, ..
        } => (children, layouter.as_mut()),
        LayoutItemKind::Leaf { .. } => {
            unreachable!("Arrangement handles and parent links name arrangements")
        }
    }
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
