//! The task-local arena of layout items that every handle of a task changes directly (ADR 0052).

mod layout_run;

use std::any::Any;
use std::cell::{RefCell, RefMut};
use std::mem;
use std::num::NonZeroU32;
use std::thread;
use std::time::Duration;

use massive_geometry::{Size3, Transform, TransformedBox, Vector3};
use massive_layout::{
    ArrangementRule, ChildIndex, Layouter, MeasuredLayout, Offset, Placement, Rect, Size,
};
use massive_motion::Interpolation;
#[cfg(test)]
use massive_scene::LocationSpace;
use massive_scene::prelude::*;
use massive_scene::{LocationParent, Presence, ReservedId, TransitionKind};
use slotmap::SlotMap;
use tokio::task_local;

use super::{Anchor, Anchoring, Entry, LayoutItemRef, Settled};
use layout_run::{RunScratch, TransitionStyle};

task_local! {
    // A `RefCell`, because the task-local hands out a shared reference. Every handle call borrows
    // it for its own change only, so a second borrow means a closure touched a layout item while
    // `Arrangement::update` or `Arrangement::read` lent out a rule.
    static TREE: RefCell<ArrangementTree>;
}

/// The only copy of a task's spatial structure: one record per layout item, with its containment,
/// anchoring, owner, measurement, and placement (ADR 0052, P3).
///
/// Records sit in a slot map that reuses the slots of removed records, so creating an item
/// allocates only while the arena grows, and a run reads each item's links, sizes, and location in
/// one place. A link between records always names a live record, because every change unlinks a
/// record before it removes it.
#[derive(Debug)]
pub struct ArrangementTree {
    records: SlotMap<ItemKey, ItemRecord>,
    next_run: NextRun,
    /// `None` before the first run.
    last_run: Option<RunNumber>,
    transition: TransitionStyle,
    /// Hit testing treats hits closer than this as coplanar.
    ///
    /// Architecture: Only hit testing reads this, so it may belong to `hit_test` as a parameter
    /// or to the desktop's hit-test policy instead of the tree. Increment 4 decides.
    coplanar_t_epsilon: f64,
    /// The working memory of a run, kept between runs so a run allocates nothing once warm.
    scratch: RunScratch,
}

/// What handle calls changed since the last run, which the next run lays out.
///
/// Handle calls come from any control, so their changes collect here instead of reaching the run
/// as a local. The run drains the lists and keeps their capacity, so it allocates nothing once
/// warm.
#[derive(Debug, Default)]
struct NextRun {
    /// The items whose measurement, rule, children, or anchoring changed.
    changed: Vec<ItemKey>,
    /// The items created. The run creates the reserved location of each one it does not place,
    /// because the item's visuals already refer to it (ADR 0040).
    created: Vec<ItemKey>,
    /// The items whose parent or anchor changed, because they were detached, inserted, or
    /// anchored. The run hides each one that ends up below an item no run places.
    relinked: Vec<ItemKey>,
}

impl NextRun {
    /// Returns whether the next run has nothing to do. It ignores the keys of records dropped
    /// since they were listed, because dropping a control's items leaves no layout work.
    fn is_empty(&self, records: &SlotMap<ItemKey, ItemRecord>) -> bool {
        self.changed
            .iter()
            .chain(&self.created)
            .chain(&self.relinked)
            .all(|&key| !records.contains_key(key))
    }
}

/// Counts layout runs. A record's resize stamp names the run that last resized the item or an
/// item it owns.
///
/// It starts at 1 and skips 0 when it wraps, so an `Option<RunNumber>` takes 4 bytes. Wrapping is
/// safe, because a stamp is only compared for equality with the current run. A stale stamp that
/// matches again after 2^32 runs makes the size walk visit one control for nothing and never skip
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunNumber(NonZeroU32);

/// An arrangement rule of any child input type, so the tree can hold rules of every type
/// and still tell one that a child left when the child's handle drops.
pub trait AnyRule: Layouter + Any {
    fn child_removed(&mut self, index: ChildIndex);
}

impl<L: ArrangementRule + Any> AnyRule for L {
    fn child_removed(&mut self, index: ChildIndex) {
        ArrangementRule::child_removed(self, index);
    }
}

/// Runs `f` with the current task's tree.
///
/// Panics when no tree is installed or when it is already borrowed, and names the cause, because
/// a closure passed to `Arrangement::update` or `Arrangement::read` that touches a layout item
/// borrows it a second time.
pub fn with_tree<R>(f: impl FnOnce(&mut ArrangementTree) -> R) -> R {
    TREE.try_with(|tree| f(&mut borrow_tree(tree)))
        .unwrap_or_else(|_| {
            panic!(
                "No arrangement tree is installed in this task; install one with \
                 `current_layout::install`"
            )
        })
}

/// Runs `f` with the current task's tree, or does nothing when the task has none or a panic
/// unwinds, because a second panic would abort the process.
///
/// Panics when the tree is borrowed, because a layout item dropped inside a closure passed to
/// `Arrangement::update` or `Arrangement::read` would otherwise stay in the tree as a child that
/// no control owns.
pub fn try_with_tree(f: impl FnOnce(&mut ArrangementTree)) {
    if thread::panicking() {
        return;
    }
    let _no_tree = TREE.try_with(|tree| f(&mut borrow_tree(tree)));
}

/// Borrows the task's tree, and panics naming the closure that holds it already.
fn borrow_tree(tree: &RefCell<ArrangementTree>) -> RefMut<'_, ArrangementTree> {
    tree.try_borrow_mut().unwrap_or_else(|_| {
        panic!(
            "The arrangement tree is borrowed already: a closure passed to \
             `Arrangement::update` or `Arrangement::read` touched, created, or dropped a layout \
             item (ADR 0052)"
        )
    })
}

/// Takes `item` and its outposts out of their arrangements and out of hit testing, and lets the
/// next run fade them out. `LayoutItem::fade_out` and `exit` share it, because `exit` holds the
/// control's item only through a shared reference.
pub fn fade_out(item: LayoutItemRef) {
    let _ = item;
    todo!()
}

/// Runs `future` with `tree` as its task's arrangement tree.
pub async fn scope<F: Future>(tree: ArrangementTree, future: F) -> F::Output {
    TREE.scope(RefCell::new(tree), future).await
}

slotmap::new_key_type! {
    /// Names one layout item in the arrangement tree. Its version tells a dropped item from a
    /// later one that reuses the slot.
    pub struct ItemKey;
}

/// A layout item's links, sizes, and scene location.
#[derive(Debug)]
struct ItemRecord {
    link: Link,
    kind: ItemKind,
    location: LocationState,
    /// How the location enters each time a run places the item while it is not placed.
    entry: Entry,
    /// `None` until a run resizes the item, and again once its control took the size.
    resize: Option<PendingResize>,
    /// The run that last resized the item or an item it owns, so a run clears no stamps. `None`
    /// until a run resizes it.
    resized_in_run: Option<RunNumber>,
    /// Whether the item waits in `changed` or in the run's measure order, so it is listed once.
    needs_measure: bool,
}

// Keeps an arena slot within four 64-byte cache lines. A slot is slotmap's private `Slot`, the
// record followed by a `u32` version and padded to the record's alignment. Every layout item has a
// record, so a large value that few items set stays boxed, and a field added inline fails here
// instead of growing every slot.
const _: () = assert!(
    (mem::size_of::<ItemRecord>() + mem::size_of::<u32>())
        .next_multiple_of(mem::align_of::<ItemRecord>())
        <= 4 * 64
);

/// Whether a layout item states its own size or arranges children, so a leaf has no rule and no
/// children.
#[derive(Debug)]
enum ItemKind {
    Leaf {
        measured: MeasuredLayout<3>,
    },
    Arrangement {
        /// `None` until the first run measures the arrangement, so no size is read before it is
        /// real.
        measured: Option<MeasuredLayout<3>>,
        rule: Box<dyn AnyRule>,
        /// The records the arrangement contains, in its child order.
        children: Vec<ItemKey>,
        /// Whether a run has to place the children again, because the rule or the children
        /// changed.
        needs_place: bool,
    },
}

/// What places a layout item.
#[derive(Debug)]
enum Link {
    /// No arrangement contains the item and nothing anchors it, so no run shows it.
    Detached,
    /// The arrangement `parent` names contains the item, and its rule places it.
    Contained { parent: ItemKey },
    /// The item follows `anchor`, and `anchoring` says where it sits relative to it. The
    /// anchoring is boxed, because few items are anchored and it would make every record larger.
    Anchored {
        anchor: Anchor,
        anchoring: Box<Anchoring>,
    },
}

/// A layout item's scene location, reserved when the item is created and created by the first
/// run that places or hides it (ADR 0040), with the size the item was placed at. One state says
/// whether a run places the item, so nothing below a hidden item is placed.
#[derive(Debug)]
enum LocationState {
    Reserved(ReservedId<Location>),
    /// No run places the item, because it was never placed, it was detached or moved below an item
    /// no run places, or an item above it was hidden. Its location waits at alpha 0 under the world
    /// root, or unchanged under the location of the hidden item above it, which hides it too.
    Hidden {
        location: CreatedLocation,
        /// The size the item was last placed at, so attaching it again at that size is no resize.
        /// `None` before its first placement.
        size: Option<Size<3>>,
    },
    Placed {
        location: CreatedLocation,
        size: Size<3>,
    },
}

/// The handles of a created scene location. Their values are where the last run placed the item,
/// which settled transforms read.
#[derive(Debug)]
struct CreatedLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

/// A size a run gave a layout item that its control has not taken yet.
#[derive(Debug, Clone, Copy)]
pub struct PendingResize {
    pub size: Size<3>,
    /// Whether the item was not placed before this size, also after it was detached, so the
    /// control applies the size at once.
    pub first_size: bool,
}

/// The invariant behind every lookup of a record through a link, because a record unlinks itself
/// before it is removed.
const LIVE_RECORD: &str = "Records link only to live records";

/// The invariant behind every read of a measured size inside a run, because each new arrangement
/// is listed for the next run and a run measures children before their parents.
const MEASURED: &str = "A run measures an arrangement before reading its size";

impl ArrangementTree {
    /// Creates an empty tree whose runs animate with `duration` and `interpolation`.
    pub fn new(duration: Duration, interpolation: Interpolation, coplanar_t_epsilon: f64) -> Self {
        Self {
            records: SlotMap::with_key(),
            next_run: NextRun::default(),
            last_run: None,
            transition: TransitionStyle {
                duration,
                interpolation,
            },
            coplanar_t_epsilon,
            scratch: RunScratch::default(),
        }
    }

    /// Returns whether a layout run has anything to do.
    pub fn needs_layout(&self) -> bool {
        !self.next_run.is_empty(&self.records)
    }

    /// Creates a detached leaf of size `measured`.
    pub fn create_leaf(&mut self, measured: MeasuredLayout<3>) -> LayoutItemRef {
        self.create_record(ItemKind::Leaf { measured })
    }

    /// Creates a detached arrangement of `rule`, which the next run measures, so a control that
    /// inserts the children in the same transaction has it measured once, with them.
    pub fn create_arrangement(&mut self, rule: Box<dyn AnyRule>) -> LayoutItemRef {
        let kind = ItemKind::Arrangement {
            measured: None,
            rule,
            children: Vec::new(),
            needs_place: false,
        };
        let arrangement = self.create_record(kind);
        self.mark_changed(arrangement.key());
        arrangement
    }

    /// Removes `item`'s record and detaches what hangs from it.
    pub fn remove(&mut self, item: LayoutItemRef) {
        let key = self.live_key(item);
        self.unlink(key);
        let record = self.records.remove(key).expect(LIVE_RECORD);
        for &child in record.kind.children() {
            self.record_mut(child).link = Link::Detached;
            self.next_run.relinked.push(child);
        }
        // Dropping the record releases its location, or discards the location's reserved id.
        drop(record);
    }

    /// Makes `child` the child of `arrangement` at `index`, counted after the child left its old
    /// place. Panics if that would close a cycle.
    pub fn insert_at<L: ArrangementRule + Any>(
        &mut self,
        arrangement: LayoutItemRef,
        index: ChildIndex,
        child: LayoutItemRef,
        input: L::ChildInput,
    ) {
        let parent = self.live_key(arrangement);
        let child = self.live_key(child);
        assert!(
            !contains(&self.records, child, parent),
            "Inserting a layout item into itself or into an item it contains would close a cycle"
        );
        self.unlink(child);
        let (children, rule) = children_and_rule(self.record_mut(parent));
        assert!(
            *index <= children.len(),
            "Index {} is past the end of an arrangement of {} children",
            *index,
            children.len()
        );
        children.insert(*index, child);
        rule_as::<L>(rule).child_inserted(index, input);
        self.record_mut(child).link = Link::Contained { parent };
        self.next_run.relinked.push(child);
        self.mark_changed(parent);
    }

    /// Takes `item` out of its arrangement or off its anchor.
    pub fn detach(&mut self, item: LayoutItemRef) {
        let key = self.live_key(item);
        if let Link::Detached = self.record(key).link {
            return;
        }
        self.unlink(key);
        self.next_run.relinked.push(key);
    }

    /// Changes the input that `arrangement`'s rule keeps for `child`.
    pub fn set_child_input<L: ArrangementRule + Any>(
        &mut self,
        arrangement: LayoutItemRef,
        child: LayoutItemRef,
        input: L::ChildInput,
    ) {
        let key = self.live_key(arrangement);
        let child = self.live_key(child);
        let (children, rule) = children_and_rule(self.record_mut(key));
        let index = index_of(children, child)
            .unwrap_or_else(|| panic!("The layout item is not a child of this arrangement"));
        // A rule only learns of children that enter and leave, so a changed input is both.
        let rule = rule_as::<L>(rule);
        rule.child_removed(index);
        rule.child_inserted(index, input);
        self.mark_changed(key);
    }

    /// Changes `arrangement`'s rule in place and marks the arrangement as changed.
    pub fn update_rule<L: Any>(&mut self, arrangement: LayoutItemRef, change: impl FnOnce(&mut L)) {
        let key = self.live_key(arrangement);
        let (_, rule) = children_and_rule(self.record_mut(key));
        change(rule_as::<L>(rule));
        self.mark_changed(key);
    }

    /// Calls `read` with `arrangement`'s rule and its children's measured sizes, or returns `None`
    /// while a child arrangement created since the last run has no measured size yet.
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
        let (_, rule) = children_and_rule(record_in_mut(records, key));
        Some(read(rule_as::<L>(rule), measurements))
    }

    /// Returns how many children `arrangement` contains.
    pub fn child_count(&self, arrangement: LayoutItemRef) -> usize {
        let key = self.live_key(arrangement);
        self.record(key).kind.children().len()
    }

    /// Sets the size `leaf` needs, and lists it for the next run when the size differs.
    pub fn set_measured(&mut self, leaf: LayoutItemRef, measured: MeasuredLayout<3>) {
        let key = self.live_key(leaf);
        let ItemKind::Leaf { measured: current } = &mut self.record_mut(key).kind else {
            unreachable!("Only a `Leaf` handle sets a measured size");
        };
        if *current == measured {
            return;
        }
        *current = measured;
        self.mark_changed(key);
    }

    /// Sets how `item`'s location enters each time a run places it while it is not placed.
    pub fn set_entry(&mut self, item: LayoutItemRef, entry: Entry) {
        let key = self.live_key(item);
        self.record_mut(key).entry = entry;
    }

    /// Returns `item`'s scene location, reserved or created.
    pub fn location_of(&self, item: LayoutItemRef) -> Id<Location> {
        self.record(self.live_key(item)).location.id()
    }

    /// Returns `item`'s measured size, `None` for an arrangement no run has measured yet. An
    /// arrangement's size is the last run's, so it lags behind children changed since.
    pub fn measured_of(&self, item: LayoutItemRef) -> Option<MeasuredLayout<3>> {
        self.record(self.live_key(item)).measured()
    }

    /// Takes the size the last run gave `item`, if its control has not taken it yet.
    pub fn take_resize(&mut self, item: LayoutItemRef) -> Option<PendingResize> {
        let key = self.live_key(item);
        self.record_mut(key).resize.take()
    }

    /// Returns whether the last run resized `item` or anything it owns.
    pub fn resized_below(&self, item: LayoutItemRef) -> bool {
        let resized_in_run = self.record(self.live_key(item)).resized_in_run;
        resized_in_run.is_some_and(|run| Some(run) == self.last_run)
    }

    /// Returns whether the last run placed `item` and everything above it visibly.
    pub fn is_shown(&self, item: LayoutItemRef) -> bool {
        let Some(mut record) = self.records.get(item.key()) else {
            return false;
        };
        loop {
            let Some((location, _)) = record.location.placed() else {
                return false;
            };
            if location.location.value().alpha() <= 0.0 {
                return false;
            }
            match record.link {
                Link::Detached => return false,
                Link::Contained { parent } => record = self.record(parent),
                Link::Anchored {
                    anchor: Anchor::Space(_),
                    ..
                } => return true,
                Link::Anchored {
                    anchor: Anchor::Item(_),
                    ..
                } => todo!("walk along an anchor that is a layout item"),
            }
        }
    }

    /// Composes where the last run placed `item`, or returns `None` for a dropped item and while
    /// no run places it or an item above it.
    pub fn settled(&self, item: LayoutItemRef) -> Option<Settled> {
        let (location, size) = self.records.get(item.key())?.location.placed()?;
        let size = Size3::from(size);
        let presence = location.presence();
        let mut origin = presence.transform;
        let mut visible = presence.alpha > 0.0;
        let mut current = item.key();
        let space = loop {
            match self.record(current).link {
                Link::Detached => return None,
                Link::Contained { parent } => {
                    let (parent_location, _) = self.record(parent).location.placed()?;
                    let parent_presence = parent_location.presence();
                    origin = parent_presence.transform * origin;
                    visible &= parent_presence.alpha > 0.0;
                    current = parent;
                }
                Link::Anchored {
                    anchor: Anchor::Space(space),
                    ..
                } => break space,
                Link::Anchored {
                    anchor: Anchor::Item(_),
                    ..
                } => todo!("compose along an anchor that is a layout item"),
            }
        };
        Some(Settled {
            bounds: TransformedBox::new(origin.pivoted_at(size.center()), size),
            space,
            visible,
        })
    }

    /// Anchors `item` to the origin of `space`, so the tests have a root to place until
    /// `LayoutItem::anchor_to` is built.
    #[cfg(test)]
    pub fn anchor_to_space(&mut self, item: LayoutItemRef, space: LocationSpace) {
        let key = self.live_key(item);
        self.unlink(key);
        self.record_mut(key).link = Link::Anchored {
            anchor: Anchor::Space(space),
            anchoring: Box::new(Anchoring {
                anchor_point: Vector3::ZERO,
                item_point: Vector3::ZERO,
                transform: Transform::IDENTITY,
                visible: true,
            }),
        };
        self.next_run.relinked.push(key);
        self.mark_changed(key);
    }

    fn create_record(&mut self, kind: ItemKind) -> LayoutItemRef {
        let record = ItemRecord {
            link: Link::Detached,
            kind,
            location: LocationState::Reserved(ReservedId::new()),
            entry: Entry::AtOnce,
            resize: None,
            resized_in_run: None,
            needs_measure: false,
        };
        let key = self.records.insert(record);
        self.next_run.created.push(key);
        LayoutItemRef::new(key)
    }

    /// Takes the item `key` names out of its arrangement or off its anchor, and tells the
    /// arrangement's rule that the child left.
    fn unlink(&mut self, key: ItemKey) {
        let Link::Contained { parent } =
            mem::replace(&mut self.record_mut(key).link, Link::Detached)
        else {
            return;
        };
        let (children, rule) = children_and_rule(self.record_mut(parent));
        let index = index_of(children, key).expect("A parent lists its children");
        children.remove(*index);
        rule.child_removed(index);
        self.mark_changed(parent);
    }

    /// Lists the item `key` names for the next run to measure.
    fn mark_changed(&mut self, key: ItemKey) {
        let record = self.record_mut(key);
        if record.needs_measure {
            return;
        }
        record.needs_measure = true;
        self.next_run.changed.push(key);
    }

    /// Returns the key of `item`, which a structural call must not name after it dropped.
    fn live_key(&self, item: LayoutItemRef) -> ItemKey {
        let key = item.key();
        assert!(
            self.records.contains_key(key),
            "The call names a dropped layout item"
        );
        key
    }

    /// Returns the record `key` names, which a link or a live reference holds.
    fn record(&self, key: ItemKey) -> &ItemRecord {
        record_in(&self.records, key)
    }

    /// Returns the record `key` names to change, which a link or a live reference holds.
    fn record_mut(&mut self, key: ItemKey) -> &mut ItemRecord {
        record_in_mut(&mut self.records, key)
    }
}

impl ItemRecord {
    /// Returns the item's measured size, `None` for an arrangement no run has measured yet.
    fn measured(&self) -> Option<MeasuredLayout<3>> {
        match &self.kind {
            ItemKind::Leaf { measured } => Some(*measured),
            ItemKind::Arrangement { measured, .. } => *measured,
        }
    }
}

impl ItemKind {
    /// Returns the records the item contains, in its child order, which a leaf has none of.
    fn children(&self) -> &[ItemKey] {
        match self {
            Self::Leaf { .. } => &[],
            Self::Arrangement { children, .. } => children,
        }
    }
}

impl LocationState {
    /// Returns the id of the location, reserved or created.
    fn id(&self) -> Id<Location> {
        match self {
            Self::Reserved(reserved) => reserved.id(),
            Self::Hidden { location, .. } | Self::Placed { location, .. } => location.id(),
        }
    }

    /// Returns the location and the size the last run placed the item at, or `None` while no run
    /// places it.
    fn placed(&self) -> Option<(&CreatedLocation, Size<3>)> {
        match self {
            Self::Reserved(_) | Self::Hidden { .. } => None,
            Self::Placed { location, size } => Some((location, *size)),
        }
    }
}

impl CreatedLocation {
    /// Creates the reserved location under `parent` at `presence`.
    fn submit(reserved: ReservedId<Location>, parent: LocationParent, presence: Presence) -> Self {
        let transform = presence.transform.submit();
        let location =
            reserved.submit(Location::new(parent, &transform).with_alpha(presence.alpha));
        Self {
            location,
            transform,
        }
    }

    /// Returns the id the location was reserved with.
    fn id(&self) -> Id<Location> {
        self.location.id()
    }

    /// Returns the parent the location was last placed under.
    fn parent(&self) -> LocationParent {
        self.location.value().parent
    }

    /// Returns where and how visibly the location was last placed.
    fn presence(&self) -> Presence {
        Presence {
            transform: *self.transform.value(),
            alpha: self.location.value().alpha(),
        }
    }

    /// Shows the location under `parent` at `presence` at once, sending only what differs.
    fn show_at_once(&mut self, parent: LocationParent, presence: Presence) {
        self.transform.update_if_changed(presence.transform);
        self.location
            .update_if_changed(Location::new(parent, &self.transform).with_alpha(presence.alpha));
    }

    /// Moves the location under `parent` to `presence` with a structural animation of `kind`.
    fn transition(&mut self, parent: LocationParent, presence: Presence, kind: TransitionKind) {
        self.location
            .transition(&mut self.transform, parent, presence, kind);
    }
}

/// Returns the children and the rule of the arrangement `record`.
fn children_and_rule(record: &mut ItemRecord) -> (&mut Vec<ItemKey>, &mut (dyn AnyRule + 'static)) {
    match &mut record.kind {
        ItemKind::Arrangement { rule, children, .. } => (children, rule.as_mut()),
        ItemKind::Leaf { .. } => {
            unreachable!("Arrangement handles and parent links name arrangements")
        }
    }
}

/// Returns `rule` as the type its arrangement's handle names.
fn rule_as<'a, L: Any>(rule: &'a mut (dyn AnyRule + 'static)) -> &'a mut L {
    let rule: &mut dyn Any = rule;
    rule.downcast_mut()
        .expect("An arrangement's rule has the type its handle names")
}

/// Returns the record `key` names, which a link or a live reference holds.
fn record_in(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> &ItemRecord {
    records.get(key).expect(LIVE_RECORD)
}

/// Returns the record `key` names to change, which a link or a live reference holds.
fn record_in_mut(records: &mut SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> &mut ItemRecord {
    records.get_mut(key).expect(LIVE_RECORD)
}

/// Returns whether the item `ancestor` names is the item `key` names or contains it.
fn contains(records: &SlotMap<ItemKey, ItemRecord>, ancestor: ItemKey, key: ItemKey) -> bool {
    let mut current = key;
    loop {
        if current == ancestor {
            return true;
        }
        match record_in(records, current).link {
            Link::Contained { parent } => current = parent,
            Link::Detached | Link::Anchored { .. } => return false,
        }
    }
}

/// Returns the index of the key `child` among `children`.
fn index_of(children: &[ItemKey], child: ItemKey) -> Option<ChildIndex> {
    children
        .iter()
        .position(|&candidate| candidate == child)
        .map(Into::into)
}

/// Returns the placement of an item of `size` that `anchoring` pins to the origin of a space.
fn placement_at_space_origin(anchoring: &Anchoring, size: Size<3>) -> Placement<Transform, 3> {
    let size3 = Size3::from(size);
    let pinned_point = anchoring.item_point * Vector3::from(size3);
    let origin = anchoring.transform * Transform::from_translation(-pinned_point);
    Placement::new(
        origin.pivoted_at(size3.center()),
        Rect::new(Offset::ZERO, size),
    )
    .with_visibility(anchoring.visible)
}
