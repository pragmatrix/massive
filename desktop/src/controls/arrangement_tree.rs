//! The task-local arena of layout items that every handle of a task changes directly (ADR 0052).

mod hit_testing;
mod layout_item_lists;
mod layout_run;

use std::any::Any;
use std::cell::{RefCell, RefMut};
use std::iter;
use std::mem;
use std::num::NonZeroU32;
use std::thread;
use std::time::Duration;

use massive_geometry::{Size3, Transform, TransformedBox, Vector3};
use massive_layout::{ArrangementRule, ChildIndex, MeasuredLayout, Size};
use massive_motion::Interpolation;
use massive_scene::prelude::*;
use massive_scene::{LocationParent, LocationSpace, Presence, ReservedId, TransitionKind};
use slotmap::{SlotMap, SparseSecondaryMap};
use tokio::task_local;

use super::{Anchor, Anchoring, Entry, Hit, LayoutItemRef, Resize, TargetBox};
use layout_item_lists::LayoutItemLists;
use layout_run::{Scratch, TransitionStyle, replace_location, transition_timing};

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
/// one place. A parent or anchor always names a live record, because every change unlinks a record
/// before it removes it. An owner may name a dropped item, because an outpost drops with its
/// owner's control in any order of the control's fields (ADR 0052).
#[derive(Debug)]
pub struct ArrangementTree {
    records: SlotMap<LayoutItemKey, LayoutItemRecord>,
    /// The layout items anchored to each layout item. One anchored to a space is in no list,
    /// because a space never changes.
    anchored: LayoutItemLists,
    /// The outposts each layout item owns.
    outposts: LayoutItemLists,
    next_run: NextRun,
    /// `None` before the first run.
    last_run: Option<RunNumber>,
    transition: TransitionStyle,
    /// What a hit means, for each item a ray can meet. Its type is erased, because the tree must
    /// not know what is built with it and a task-local cannot be generic.
    ///
    /// Kept outside the records, because a hit test looks for the few items that have a target. The
    /// map is sparse, because going through a `SecondaryMap` visits the slot of every item.
    hit_targets: SparseSecondaryMap<LayoutItemKey, Box<dyn Any + Send + Sync>>,
    scratch: Scratch,
}

/// What handle calls changed since the last run, which the next run lays out.
///
/// Handle calls come from any control, so their changes collect here instead of reaching the run
/// as a local. The run drains the lists and keeps their capacity, so it allocates nothing once
/// warm.
#[derive(Debug, Default)]
struct NextRun {
    /// The items whose measurement, rule, children, or anchoring changed.
    changed: Vec<LayoutItemKey>,
    /// The items that were created, detached, inserted, or anchored. The run hides each one that
    /// ends up below an item no run places.
    created_or_relinked: Vec<LayoutItemKey>,
}

impl NextRun {
    /// Returns whether the next run has nothing to do. It ignores the keys of records dropped
    /// since they were listed, because dropping a control's items leaves no layout work.
    fn is_empty(&self, records: &SlotMap<LayoutItemKey, LayoutItemRecord>) -> bool {
        self.changed
            .iter()
            .chain(&self.created_or_relinked)
            .all(|&key| !records.contains_key(key))
    }
}

/// Counts layout runs. A record's resize stamp names the run that last resized the item or an
/// item it owns.
///
/// It starts at 1 and wraps back to 1, so an `Option<RunNumber>` takes 4 bytes. After wrapping, an
/// old stamp could count as the current run's and make the size walk skip a control, but at 120
/// runs per second that takes more than a year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunNumber(NonZeroU32);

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

/// Runs `future` with `tree` as its task's arrangement tree.
pub async fn scope<F: Future>(tree: ArrangementTree, future: F) -> F::Output {
    TREE.scope(RefCell::new(tree), future).await
}

slotmap::new_key_type! {
    /// Names one layout item in the arrangement tree. Its version tells a dropped item from a
    /// later one that reuses the slot.
    pub struct LayoutItemKey;
}

/// A layout item's links, sizes, and scene location.
#[derive(Debug)]
struct LayoutItemRecord {
    link: Link,
    kind: LayoutItemKind,
    location: LocationState,
    /// How the location enters each time a run places the item while it is not placed.
    entry: Entry,
    /// `None` until a run resizes the item, and again once its control took the size.
    resize: Option<Resize>,
    /// The run that last resized the item or an item it owns, so a run clears no stamps. `None`
    /// until a run resizes it.
    resized_in_run: Option<RunNumber>,
    /// Breaks ties between coplanar hits, where the higher layer wins.
    hit_layer: i16,
    /// Whether hits on the items it contains count only inside its box.
    clips_contained_hits: bool,
}

// Keeps an arena slot within four 64-byte cache lines. A slot is slotmap's private `Slot`, the
// record followed by a `u32` version and padded to the record's alignment. Every layout item has a
// record, so a large value that few items set stays boxed, and a field added inline fails here
// instead of growing every slot.
const _: () = assert!(
    (mem::size_of::<LayoutItemRecord>() + mem::size_of::<u32>())
        .next_multiple_of(mem::align_of::<LayoutItemRecord>())
        <= 4 * 64
);

/// Whether a layout item states its own size or arranges children, so a leaf has no rule and no
/// children.
#[derive(Debug)]
enum LayoutItemKind {
    Leaf {
        measured: MeasuredLayout<3>,
    },
    Arrangement {
        /// `None` until the first run measures the arrangement, so no size is read before it is
        /// real.
        measured: Option<MeasuredLayout<3>>,
        rule: Box<dyn ArrangementRule>,
        /// The records the arrangement contains, in its child order.
        children: Vec<LayoutItemKey>,
        /// Whether a run has to place the children again, because the rule or the children
        /// changed.
        needs_place: bool,
    },
}

/// What places a layout item, and the owner its resizes go to next.
///
/// The owner lives in the link, because it holds only for the place the link describes, so every
/// new link starts with the default owner. An `owner` is `Some` only for an outpost, whose owner is
/// neither its parent nor its anchor, and it may name a dropped item (see `ArrangementTree`).
#[derive(Debug)]
enum Link {
    /// No arrangement contains the item and nothing anchors it, so no run shows it and it has no
    /// owner.
    Detached,
    /// The arrangement `parent` names contains the item, and its rule places it.
    Contained {
        parent: LayoutItemKey,
        owner: Option<LayoutItemKey>,
    },
    /// The item follows the anchor, and the anchoring says where it sits relative to it. Both are
    /// boxed, because few items are anchored and they would make every record larger.
    Anchored {
        to: Box<(Anchor, Anchoring)>,
        owner: Option<LayoutItemKey>,
    },
}

/// A layout item's scene location, reserved when the item is created and created by the first
/// run that places or hides it (ADR 0040), with the size the item was placed at. One state says
/// whether a run places the item, so nothing below an unplaced item is placed.
#[derive(Debug)]
enum LocationState {
    Reserved(ReservedId<Location>),
    /// No run places the item, because it was never placed, it was detached, or it is below another
    /// unplaced item.
    ///
    /// Its location waits at alpha 0 under the world root, stays under the location of the unplaced
    /// item above it, or fades under its space's root while its control exits.
    Unplaced {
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
/// which target boxes read.
#[derive(Debug)]
struct CreatedLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
}

/// The invariant behind every lookup of a record through a link, because a record unlinks itself
/// before it is removed.
const LIVE_RECORD: &str = "Records link only to live records";

/// The invariant behind every read of a measured size inside a run, because each new arrangement
/// is listed for the next run and a run measures children before their parents.
const MEASURED: &str = "A run measures an arrangement before reading its size";

impl ArrangementTree {
    /// Creates an empty tree whose runs animate with `duration` and `interpolation`.
    pub fn new(duration: Duration, interpolation: Interpolation) -> Self {
        Self {
            records: SlotMap::with_key(),
            anchored: LayoutItemLists::default(),
            outposts: LayoutItemLists::default(),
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

    /// Creates a detached leaf of size `measured`.
    pub fn create_leaf(&mut self, measured: MeasuredLayout<3>) -> LayoutItemRef {
        self.create_record(LayoutItemKind::Leaf { measured })
    }

    /// Creates a detached arrangement of `rule`, which the next run measures, so a control that
    /// inserts the children in the same transaction has it measured once, with them.
    pub fn create_arrangement(&mut self, rule: Box<dyn ArrangementRule>) -> LayoutItemRef {
        let kind = LayoutItemKind::Arrangement {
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
        self.hit_targets.remove(key);
        // An outpost keeps naming its dropped owner.
        self.outposts.take(key);
        let anchored = self.anchored.take(key);
        for &below in record.kind.children().iter().chain(&anchored) {
            self.replace_link(below, Link::Detached);
            self.next_run.created_or_relinked.push(below);
        }
        // Dropping the record releases its location, or discards the location's reserved id.
        drop(record);
    }

    /// Makes `child` the child of `arrangement` at `index`, counted after the child left its old
    /// place, and makes `owner` its owner, the arrangement when `None`. Panics if that would close
    /// a cycle.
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
        assert_no_cycle(&self.records, child, Some(parent), owner);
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
        let link = Link::Contained {
            parent,
            owner: outpost_owner(owner, Some(parent)),
        };
        self.replace_link(child, link);
        self.next_run.created_or_relinked.push(child);
        self.mark_changed(parent);
    }

    /// Anchors `item` to `anchor`, or changes how it is anchored, and makes `owner` its owner, the
    /// anchor when `None`. Panics if that would close a cycle.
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
        assert_no_cycle(&self.records, key, anchor_key, owner);
        self.unlink(key);
        let link = Link::Anchored {
            to: Box::new((anchor, anchoring)),
            owner: outpost_owner(owner, anchor_key),
        };
        self.replace_link(key, link);
        self.next_run.created_or_relinked.push(key);
        self.mark_changed(key);
    }

    /// Routes `item`'s resizes to `owner`. Panics if the item is detached or that would close a
    /// cycle of owners.
    pub fn owned_by(&mut self, item: LayoutItemRef, owner: LayoutItemRef) {
        let key = self.live_key(item);
        let owner = self.live_key(owner);
        let link = &self.record(key).link;
        assert!(
            !matches!(link, Link::Detached),
            "A detached layout item has no owner: insert or anchor it first, or name the owner \
             with `insert_outpost` or `anchor_outpost` (ADR 0052)"
        );
        assert_no_cycle(&self.records, key, link.item_above(), Some(owner));
        let mut link = self.replace_link(key, Link::Detached);
        link.set_owner(owner);
        self.replace_link(key, link);
    }

    /// Takes `item` out of its arrangement or off its anchor.
    pub fn detach(&mut self, item: LayoutItemRef) {
        let key = self.live_key(item);
        if let Link::Detached = self.record(key).link {
            return;
        }
        self.unlink(key);
        self.next_run.created_or_relinked.push(key);
    }

    /// Changes the input that `arrangement`'s rule keeps for `child`.
    pub fn set_child_input<L: ArrangementRule>(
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
        let LayoutItemKind::Leaf { measured: current } = &mut self.record_mut(key).kind else {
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
    pub fn take_resize(&mut self, item: LayoutItemRef) -> Option<Resize> {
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
            match &record.link {
                Link::Detached => return false,
                Link::Contained { parent, .. } => record = self.record(*parent),
                Link::Anchored { to, .. } => match to.0 {
                    Anchor::Space(_) => return true,
                    Anchor::LayoutItem(anchor) => record = self.record(anchor.key()),
                },
            }
        }
    }

    /// Returns the box `item` is heading for, or `None` for a dropped item and for one without a
    /// target presence.
    pub fn target_box(&self, item: LayoutItemRef) -> Option<TargetBox> {
        let (_, size) = self.records.get(item.key())?.location.placed()?;
        let (presence, space) = self.target_presence(item)?;
        let size = Size3::from(size);
        Some(TargetBox {
            bounds: TransformedBox::new(presence.transform.pivoted_at(size.center()), size),
            space,
            visible: presence.alpha > 0.0,
        })
    }

    /// Takes `item` and its outposts out of layout and fades out those that are shown. Returns how
    /// long the fade takes, or `None` when nothing fades.
    pub fn fade_out(&mut self, item: LayoutItemRef) -> Option<Duration> {
        let item = self.live_key(item);
        // Collected first, because taking an item out resets its owner.
        let mut taken_out = self.outposts_of(item);
        taken_out.push(item);
        // An outpost below another item taken out fades with it. Taken out too, it would lose the
        // location above it, and the next run would hide it at once.
        let topmost: Vec<LayoutItemKey> = taken_out
            .iter()
            .copied()
            .filter(|&key| {
                let above = self.record(key).link.item_above();
                key == item
                    || !above.is_some_and(|above| {
                        taken_out
                            .iter()
                            .any(|&upper| is_at_or_below(&self.records, above, upper))
                    })
            })
            .collect();
        let mut fades = false;
        for key in topmost {
            fades |= self.fade_item(key);
        }
        fades.then_some(self.transition.duration)
    }

    /// Takes the item `key` names out of layout, and fades it out under the root of its space when
    /// it is shown and the transaction animates. Returns whether it fades.
    ///
    /// The fade runs under the root, because the renderer restarts a fade whenever an item above
    /// it moves, and the control would then drop before its fade has ended.
    fn fade_item(&mut self, key: LayoutItemKey) -> bool {
        let item = LayoutItemRef::new(key);
        // Read first, because a detached item has no target presence.
        let target_presence = self.target_presence(item);
        self.detach(item);
        let Some((presence, space)) = target_presence.filter(|(presence, _)| presence.alpha > 0.0)
        else {
            return false;
        };
        let Some(timing) = transition_timing(self.transition) else {
            return false;
        };
        replace_location(&mut self.records, key, |location_state| {
            let LocationState::Placed { mut location, size } = location_state else {
                unreachable!("Only a placed item has a target presence");
            };
            let faded = Presence {
                alpha: 0.0,
                ..presence
            };
            location.transition(space.into(), faded, TransitionKind::Animate(timing));
            LocationState::Unplaced {
                location,
                size: Some(size),
            }
        });
        true
    }

    /// Composes the presence `item` is heading for in its space, from where the last run placed it
    /// and the items above it. Returns `None` for a dropped item and while no run places the item
    /// or an item above it.
    ///
    /// It also returns `None` when one of them was linked to another parent or anchor since the
    /// last run, because its location still sits in the old place.
    fn target_presence(&self, item: LayoutItemRef) -> Option<(Presence, LocationSpace)> {
        let mut record = self.records.get(item.key())?;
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
            record = self.record(above);
            let (above_location, _) = record.location.placed()?;
            if location.parent() != above_location.id().into() {
                return None;
            }
            presence = above_location.presence() * presence;
            location = above_location;
        }
    }

    fn create_record(&mut self, kind: LayoutItemKind) -> LayoutItemRef {
        let record = LayoutItemRecord {
            link: Link::Detached,
            kind,
            location: LocationState::Reserved(ReservedId::new()),
            entry: Entry::AtOnce,
            resize: None,
            resized_in_run: None,
            hit_layer: 0,
            clips_contained_hits: false,
        };
        let key = self.records.insert(record);
        self.next_run.created_or_relinked.push(key);
        LayoutItemRef::new(key)
    }

    /// Takes the item `key` names out of its arrangement or off its anchor, and tells the
    /// arrangement's rule that the child left.
    fn unlink(&mut self, key: LayoutItemKey) {
        match self.replace_link(key, Link::Detached) {
            Link::Detached | Link::Anchored { .. } => {}
            Link::Contained { parent, .. } => {
                let (children, rule) = children_and_rule(self.record_mut(parent));
                let index = index_of(children, key).expect("A parent lists its children");
                children.remove(*index);
                rule.child_removed(index);
                self.mark_changed(parent);
            }
        }
    }

    /// Gives the item `key` names the link `link` and returns its old one. Every change of a link
    /// goes through here, because `anchored` and `outposts` hold the opposite direction.
    fn replace_link(&mut self, key: LayoutItemKey, link: Link) -> Link {
        if let Some(anchor) = link.anchor_item() {
            self.anchored.push(anchor, key);
        }
        if let Some(owner) = link.outpost_owner() {
            self.outposts.push(owner, key);
        }
        let old = mem::replace(&mut self.record_mut(key).link, link);
        if let Some(anchor) = old.anchor_item() {
            self.anchored.remove(anchor, key);
        }
        if let Some(owner) = old.outpost_owner() {
            self.outposts.remove(owner, key);
        }
        old
    }

    /// Returns the outposts whose owner chain leads to the item `item` names, wherever they are
    /// placed.
    fn outposts_of(&self, item: LayoutItemKey) -> Vec<LayoutItemKey> {
        let mut found = Vec::new();
        let mut owners = vec![item];
        while let Some(owner) = owners.pop() {
            let below = self.record(owner).kind.children().iter();
            // An outpost below belongs to the owner it names instead.
            owners.extend(
                below
                    .chain(self.anchored.of(owner))
                    .filter(|&&key| self.record(key).link.outpost_owner().is_none()),
            );
            found.extend(self.outposts.of(owner));
            owners.extend(self.outposts.of(owner));
        }
        found
    }

    /// Lists the item `key` names for the next run to measure.
    fn mark_changed(&mut self, key: LayoutItemKey) {
        self.next_run.changed.push(key);
    }

    /// Returns the key of `item`, which a structural call must not name after it dropped.
    fn live_key(&self, item: LayoutItemRef) -> LayoutItemKey {
        let key = item.key();
        assert!(
            self.records.contains_key(key),
            "The call names a dropped layout item"
        );
        key
    }

    /// Returns the record `key` names, which a link or a live reference holds.
    fn record(&self, key: LayoutItemKey) -> &LayoutItemRecord {
        record_in(&self.records, key)
    }

    /// Returns the record `key` names to change, which a link or a live reference holds.
    fn record_mut(&mut self, key: LayoutItemKey) -> &mut LayoutItemRecord {
        record_in_mut(&mut self.records, key)
    }
}

impl LayoutItemRecord {
    /// Returns the item's measured size, `None` for an arrangement no run has measured yet.
    fn measured(&self) -> Option<MeasuredLayout<3>> {
        match &self.kind {
            LayoutItemKind::Leaf { measured } => Some(*measured),
            LayoutItemKind::Arrangement { measured, .. } => *measured,
        }
    }
}

impl Link {
    /// Returns the parent, or the item the item is anchored to.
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

    /// Returns the item that the item's resizes go to next, its owner or else its parent or
    /// anchor. An owner may name a dropped item.
    fn next_owner(&self) -> Option<LayoutItemKey> {
        self.outpost_owner().or(self.item_above())
    }

    /// Returns the item the item is anchored to.
    fn anchor_item(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached | Self::Contained { .. } => None,
            Self::Anchored { .. } => self.item_above(),
        }
    }

    /// Returns the owner of an outpost, `None` for any other item.
    fn outpost_owner(&self) -> Option<LayoutItemKey> {
        match self {
            Self::Detached => None,
            Self::Contained { owner, .. } | Self::Anchored { owner, .. } => *owner,
        }
    }

    /// Sets the owner of a linked item.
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
    /// Returns the records the item contains, in its child order, which a leaf has none of.
    fn children(&self) -> &[LayoutItemKey] {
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
            Self::Unplaced { location, .. } | Self::Placed { location, .. } => location.id(),
        }
    }

    /// Shows the location under `parent` at `presence` at once, and creates it when it is reserved.
    fn into_shown_at(self, parent: LocationParent, presence: Presence) -> CreatedLocation {
        match self {
            Self::Reserved(reserved) => CreatedLocation::submit(reserved, parent, presence),
            Self::Unplaced { mut location, .. } | Self::Placed { mut location, .. } => {
                location.show_at_once(parent, presence);
                location
            }
        }
    }

    /// Hides the location of an item that no run places. `location_above` is the location of the
    /// item its link names.
    ///
    /// The location stays where it is while `location_above` hides it. An unplaced item's location
    /// also stays at a root, where it is at alpha 0 or fades.
    ///
    /// Any other moves under the world root at alpha 0, because its old place may be shown and a
    /// dropped parent's location has to end. A reserved one is created there, because the item's
    /// visuals already refer to it (ADR 0040).
    fn into_unplaced(self, location_above: Option<LocationParent>) -> Self {
        let world = LocationSpace::World.into();
        let (mut location, size, waits_at_root) = match self {
            Self::Reserved(reserved) => {
                let hidden = Presence::new(Transform::IDENTITY, false);
                return Self::Unplaced {
                    location: CreatedLocation::submit(reserved, world, hidden),
                    size: None,
                };
            }
            Self::Unplaced { location, size } => {
                let at_root = matches!(location.parent(), LocationParent::Root(_));
                (location, size, at_root)
            }
            Self::Placed { location, size } => (location, Some(size), false),
        };
        if Some(location.parent()) != location_above && !waits_at_root {
            let hidden = Presence {
                alpha: 0.0,
                ..location.presence()
            };
            location.show_at_once(world, hidden);
        }
        Self::Unplaced { location, size }
    }

    /// Returns the location and the size the last run placed the item at, or `None` while no run
    /// places it.
    fn placed(&self) -> Option<(&CreatedLocation, Size<3>)> {
        match self {
            Self::Reserved(_) | Self::Unplaced { .. } => None,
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

    /// Shows the location under `parent` at `presence` at once, unless it is placed there already.
    fn show_at_once(&mut self, parent: LocationParent, presence: Presence) {
        if self.parent() != parent || self.presence() != presence {
            self.transition(parent, presence, TransitionKind::AtOnce);
        }
    }

    /// Moves the location under `parent` to `presence` with a structural animation of `kind`.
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

/// Returns `rule` as the type its arrangement's handle names.
fn rule_as<'a, L: Any>(rule: &'a mut (dyn ArrangementRule + 'static)) -> &'a mut L {
    let rule: &mut dyn Any = rule;
    rule.downcast_mut()
        .expect("An arrangement's rule has the type its handle names")
}

/// Returns the record `key` names, which a link or a live reference holds.
fn record_in(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
) -> &LayoutItemRecord {
    records.get(key).expect(LIVE_RECORD)
}

/// Returns the record `key` names to change, which a link or a live reference holds.
fn record_in_mut(
    records: &mut SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
) -> &mut LayoutItemRecord {
    records.get_mut(key).expect(LIVE_RECORD)
}

/// Returns the owner that a link to the parent or anchor `above` stores. The default owner, the
/// parent or anchor, is stored as `None`, so only an outpost stores one.
fn outpost_owner(
    owner: Option<LayoutItemKey>,
    above: Option<LayoutItemKey>,
) -> Option<LayoutItemKey> {
    owner.filter(|&owner| Some(owner) != above)
}

/// Returns the item `key` names and the items above it through parents and anchors, each with its
/// record.
fn records_upward(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
) -> impl Iterator<Item = (LayoutItemKey, &LayoutItemRecord)> {
    let with_record = |key| (key, record_in(records, key));
    iter::successors(Some(with_record(key)), move |(_, record)| {
        record.link.item_above().map(with_record)
    })
}

/// Returns whether the item `key` names is the item `upper` names or sits below it through parents
/// and anchors.
fn is_at_or_below(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
    upper: LayoutItemKey,
) -> bool {
    records_upward(records, key).any(|(key, _)| key == upper)
}

/// Returns whether walking the owner chain from the item `from` names reaches the item `to` names,
/// `from` included. A dropped owner ends the chain, because no cycle passes through a dropped item.
fn leads_to(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    from: LayoutItemKey,
    to: LayoutItemKey,
) -> bool {
    iter::successors(Some(from), |&key| records.get(key)?.link.next_owner()).any(|key| key == to)
}

/// Panics when giving the item `key` names the parent or anchor `above` and the owner `owner`, the
/// parent or anchor when `None`, would close a cycle, because every later walk up a cycle would
/// hang.
fn assert_no_cycle(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
    above: Option<LayoutItemKey>,
    owner: Option<LayoutItemKey>,
) {
    if let Some(above) = above {
        assert!(
            !is_at_or_below(records, above, key),
            "Placing a layout item at or below itself would close a cycle of parents and anchors"
        );
    }
    if let Some(next_owner) = owner.or(above) {
        assert!(
            !leads_to(records, next_owner, key),
            "Giving a layout item this parent, anchor, or owner would close a cycle of owners"
        );
    }
}

/// Returns the index of the key `child` among `children`.
fn index_of(children: &[LayoutItemKey], child: LayoutItemKey) -> Option<ChildIndex> {
    children
        .iter()
        .position(|&candidate| candidate == child)
        .map(Into::into)
}

/// Returns where and how visibly an item of `size` sits when `anchoring` pins it to an anchor box
/// of `anchor_size`. A space anchors with a box of size zero, so the item is pinned to its origin.
fn anchored_presence(anchoring: &Anchoring, anchor_size: Size<3>, size: Size<3>) -> Presence {
    let anchor_point = anchoring.anchor_point * Vector3::from(Size3::from(anchor_size));
    let pinned_point = anchoring.item_point * Vector3::from(Size3::from(size));
    let transform = Transform::from_translation(anchor_point)
        * anchoring.transform
        * Transform::from_translation(-pinned_point);
    Presence::new(transform, anchoring.visible)
}
