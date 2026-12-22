//! The layout run: measuring what changed from the bottom up and placing from the top down, in
//! the animation mode of the transaction that runs it (ADR 0052).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::num::NonZeroU32;
use std::time::Duration;

use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::{Size3, Transform};
use massive_layout::{ChildPlacement, LayoutScratch, MeasuredLayout, Placement, Rect, Size};
use massive_motion::{AnimationAllocation, Interpolation};
use massive_scene::{LocationParent, Presence, TransitionKind, TransitionTiming};
use slotmap::SlotMap;

use super::layout_item_lists::LayoutItemLists;
use super::{
    Anchor, ArrangementTree, Entry, Hit, LIVE_RECORD, LayoutItemKey, LayoutItemKind,
    LayoutItemRecord, LayoutItemRef, Link, LocationState, MEASURED, Resize, RunNumber,
    anchored_presence, is_at_or_below, record_in, record_in_mut, records_upward,
};

/// How a run's structural animations move.
#[derive(Debug, Clone, Copy)]
pub struct TransitionStyle {
    pub duration: Duration,
    pub interpolation: Interpolation,
}

/// The working memory of runs and hit tests. Each empties what it fills, and the buffers keep their
/// capacity, so neither allocates once the tree stops growing.
#[derive(Debug, Default)]
pub struct Scratch {
    /// The items to measure, those with the highest link count first.
    measure_order: BinaryHeap<(LinkCount, LayoutItemKey)>,
    /// The items placing starts from, those with the lowest link count first: every item whose
    /// measurement ended the walk upward, and every item anchored to one that entered or resized.
    /// An item listed for both reasons is placed twice, and the second time changes nothing.
    place_order: BinaryHeap<Reverse<(LinkCount, LayoutItemKey)>>,
    /// The arrangements of one root's subtree whose children still have to be placed.
    arrangements_to_place: Vec<LayoutItemKey>,
    measurements: Vec<MeasuredLayout<3>>,
    placements: Vec<Placement<Transform, 3>>,
    layout: LayoutScratch,
    /// The leaves the runs since the last `check_taken` resized. Unlike the other buffers,
    /// `check_taken` empties it, so it covers every run of a transaction.
    resized_leaves: Vec<LayoutItemKey>,
    /// The hits of one hit test, without their targets, because only the frontmost one is read.
    pub hits: Vec<Hit<()>>,
}

/// The number of parent and anchor links above an item (ADR 0052's link count).
///
/// An item counts more than everything above it, so measuring reaches every child before its
/// parent, and placing reaches every anchor before the items anchored to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkCount(usize);

/// One layout run's placing: the records and buffers it works on, and what it found so far. It lives
/// for one run, so its functions pass only what differs between their calls.
#[derive(Debug)]
struct LayoutRun<'a> {
    records: &'a mut SlotMap<LayoutItemKey, LayoutItemRecord>,
    anchored: &'a LayoutItemLists,
    scratch: &'a mut Scratch,
    number: RunNumber,
    transition: TransitionStyle,
    /// Whether any item got a new size.
    resized: bool,
}

impl ArrangementTree {
    /// Lays out what changed since the last run, in the animation mode of the transaction that
    /// calls it. Returns whether any item got a new size.
    pub fn lay_out(&mut self) -> bool {
        if !self.needs_layout() {
            return false;
        }
        let next_number = self
            .last_run
            .and_then(|RunNumber(last)| last.checked_add(1));
        let number = RunNumber(next_number.unwrap_or(NonZeroU32::MIN));
        self.last_run = Some(number);
        self.measure_changed();
        let mut run = LayoutRun {
            records: &mut self.records,
            anchored: &self.anchored,
            scratch: &mut self.scratch,
            number,
            transition: self.transition,
            resized: false,
        };
        run.place_from_roots();
        let resized = run.resized;
        self.hide_unplaced();
        resized
    }

    /// Measures the changed items, children before their parents, and from each one its parents,
    /// until an item's measured size stays the same or it is anchored. Leaves the items to place
    /// from in `place_order`.
    fn measure_changed(&mut self) {
        let Self {
            records,
            next_run,
            scratch,
            ..
        } = self;
        for key in next_run.changed.drain(..) {
            if !records.contains_key(key) {
                continue;
            }
            scratch
                .measure_order
                .push((link_count_of(records, key), key));
        }

        while let Some((link_count, key)) = scratch.measure_order.pop() {
            // An item is listed once per change and per resized child. Its entries are equal, so
            // the heap returns them in a row, and it is measured only once.
            while scratch.measure_order.peek() == Some(&(link_count, key)) {
                scratch.measure_order.pop();
            }
            let size_changed = scratch.measure(records, key);
            match record_in(records, key).link {
                Link::Detached => {}
                Link::Contained { parent, .. } if size_changed => {
                    scratch
                        .measure_order
                        .push((LinkCount(link_count.0 - 1), parent));
                }
                Link::Contained { .. } | Link::Anchored { .. } => {
                    scratch.place_order.push(Reverse((link_count, key)));
                }
            }
        }
    }

    /// Hides every created or relinked item that hangs below an item no run places, and marks the
    /// items below it unplaced, so showing one of them again, also elsewhere, enters it.
    ///
    /// Hiding follows placing, so an item moved into a placed arrangement is placed instead.
    fn hide_unplaced(&mut self) {
        let Self {
            records,
            anchored,
            next_run,
            ..
        } = self;
        // Hiding is a structural change, not a per-frame one, so the walk below allocates.
        let mut below = Vec::new();
        for listed in next_run.created_or_relinked.drain(..) {
            if !records.contains_key(listed) || ancestors_are_placed(records, listed) {
                continue;
            }
            below.push(listed);
            while let Some(key) = below.pop() {
                let location_above = record_in(records, key)
                    .link
                    .item_above()
                    .map(|above| LocationParent::from(record_in(records, above).location.id()));
                let was_placed = record_in(records, key).location.placed().is_some();
                replace_location(records, key, |location| {
                    location.into_unplaced(location_above)
                });
                // Nothing below an unplaced item is placed. Only an exiting item, which is always
                // listed, is unplaced before the items below it.
                if !was_placed && key != listed {
                    continue;
                }
                below.extend(record_in(records, key).kind.children());
                below.extend(anchored.of(key));
            }
        }
    }

    /// Panics when a leaf that a run resized since the last check still holds its size, because
    /// then the size walk never reached its control, which happens to an outpost that names no
    /// owner. A leaf that no run places is exempt, because it is resized again when it is shown.
    pub fn check_taken(&mut self) {
        let Self {
            records, scratch, ..
        } = self;
        for key in scratch.resized_leaves.drain(..) {
            let Some(record) = records.get(key) else {
                continue;
            };
            assert!(
                record.resize.is_none() || !ancestors_are_placed(records, key),
                "A layout run resized a leaf whose control did not take the size, because the \
                 size walk never reached the control, such as for an outpost that names no owner \
                 (ADR 0052)"
            );
        }
    }
}

impl Scratch {
    /// Returns the measured sizes of the children of the item `key` names, in its child order, or
    /// `None` while a child arrangement no run has measured yet is among them.
    pub fn child_measurements(
        &mut self,
        records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
        key: LayoutItemKey,
    ) -> Option<&[MeasuredLayout<3>]> {
        self.measurements.clear();
        for &child in record_in(records, key).kind.children() {
            self.measurements
                .push(record_in(records, child).measured()?);
        }
        Some(&self.measurements)
    }

    /// Measures the item `key` names again. Returns whether its measured size changed.
    fn measure(
        &mut self,
        records: &mut SlotMap<LayoutItemKey, LayoutItemRecord>,
        key: LayoutItemKey,
    ) -> bool {
        self.child_measurements(records, key).expect(MEASURED);
        let record = record_in_mut(records, key);
        match &mut record.kind {
            // A listed leaf counts as resized, so its parent measures again.
            LayoutItemKind::Leaf { .. } => true,
            LayoutItemKind::Arrangement {
                measured,
                rule,
                needs_place,
                ..
            } => {
                *needs_place = true;
                let new = rule.measure(&self.measurements, &mut self.layout);
                measured.replace(new) != Some(new)
            }
        }
    }
}

impl LayoutRun<'_> {
    /// Places from every item the measuring ended at, and every item anchored to one that enters or
    /// resizes on the way, those with the lowest link count first.
    ///
    /// In this order, an anchored item reads its anchor's final box, and a subtree is placed after
    /// everything above it, so it is placed once.
    fn place_from_roots(&mut self) {
        while let Some(Reverse((_, key))) = self.scratch.place_order.pop() {
            let record = record_in(self.records, key);
            match (&record.link, &record.kind) {
                (Link::Anchored { to, .. }, _) => match to.0 {
                    // The run that places the anchor again lists the item then.
                    Anchor::LayoutItem(anchor)
                        if !ancestors_are_placed(self.records, anchor.key()) => {}
                    Anchor::LayoutItem(_) | Anchor::Space(_) => self.place_at_anchor(key),
                },
                // A root below an item that no run places keeps its `needs_place`, so attaching
                // the item again places it.
                (
                    Link::Contained { .. },
                    LayoutItemKind::Arrangement {
                        needs_place: true, ..
                    },
                ) if ancestors_are_placed(self.records, key) => {
                    self.scratch.arrangements_to_place.push(key);
                }
                (
                    Link::Contained { .. },
                    LayoutItemKind::Leaf { .. } | LayoutItemKind::Arrangement { .. },
                ) => {}
                (Link::Detached, _) => {
                    unreachable!("Measuring lists no detached item to place from")
                }
            }
            while let Some(arrangement) = self.scratch.arrangements_to_place.pop() {
                self.place_children(arrangement);
            }
        }
    }

    /// Places the anchored item `key` names, whose anchor is placed, at its anchor.
    fn place_at_anchor(&mut self, key: LayoutItemKey) {
        let record = record_in(self.records, key);
        let Link::Anchored { to, .. } = &record.link else {
            unreachable!("Only an anchored item is placed at an anchor");
        };
        let (anchor, anchoring) = &**to;
        let (parent, anchor_size) = match *anchor {
            Anchor::Space(space) => (space.into(), Size::EMPTY),
            Anchor::LayoutItem(anchor) => {
                let (location, size) = record_in(self.records, anchor.key())
                    .location
                    .placed()
                    .expect("An item whose ancestors are placed is placed");
                (LocationParent::Location(location.id()), size)
            }
        };
        let size = record.measured().expect(MEASURED).size;
        let presence = anchored_presence(anchoring, anchor_size, size);
        self.place_item(key, parent, presence, size);
    }

    /// Places the children of the arrangement `key` names.
    fn place_children(&mut self, key: LayoutItemKey) {
        let Self {
            records, scratch, ..
        } = self;
        scratch.child_measurements(records, key).expect(MEASURED);
        let record = record_in_mut(records, key);
        let (
            LayoutItemKind::Arrangement {
                measured,
                rule,
                needs_place,
                ..
            },
            LocationState::Placed {
                location,
                size: parent_size,
            },
        ) = (&mut record.kind, &record.location)
        else {
            unreachable!("Only a placed arrangement places its children");
        };
        *needs_place = false;
        scratch.placements.clear();
        scratch.placements.resize(
            scratch.measurements.len(),
            Placement::new(Transform::IDENTITY, Rect::EMPTY),
        );
        rule.place(
            ChildPlacement::new(
                *parent_size,
                measured.expect(MEASURED).size,
                &scratch.measurements,
                &mut scratch.placements,
            ),
            &mut scratch.layout,
        );
        let parent = LocationParent::Location(location.id());

        for position in 0..self.scratch.placements.len() {
            let child = record_in(self.records, key).kind.children()[position];
            let placement = self.scratch.placements[position];
            let size = placement.rect.size;
            // A layouter's transform applies around the center of the child's box, a location's
            // around its origin.
            let transform = placement
                .transform
                .pivoted_at_origin(Size3::from(size).center());
            let presence = Presence::new(transform, placement.visible);
            self.place_item(child, parent, presence, size);
        }
    }

    /// Places the item `key` names under `parent` at `presence` and `size`, sends what changed of
    /// its location, and lists what has to be placed after it. The item enters when it is not placed,
    /// because no run placed it yet or a run hid it.
    ///
    /// Stamps the item and its owners when its size changed, and lists a resized leaf in
    /// `resized_leaves` for `check_taken`.
    fn place_item(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let record = record_in(self.records, key);
        let (last_size, entering) = match &record.location {
            LocationState::Reserved(_) => (None, true),
            LocationState::Unplaced { size, .. } => (*size, true),
            LocationState::Placed { size, .. } => (Some(*size), false),
        };
        // A size that shows the item is a first size, and a first size its control has not taken
        // yet stays one.
        let first_size = entering
            || record
                .resize
                .as_ref()
                .is_some_and(|resize| resize.first_size);
        // An item can be detached before its control took its size. Its old stamp leads no size
        // walk to the control, so entering at the same size counts as a resize again.
        let resized = last_size != Some(size) || (entering && record.resize.is_some());

        if entering {
            self.enter(key, parent, presence, size);
        } else {
            self.move_placed(key, parent, presence, size);
        }

        if resized {
            self.resized = true;
            let record = record_in_mut(self.records, key);
            record.resize = Some(Resize { size, first_size });
            match record.kind {
                LayoutItemKind::Leaf { .. } => self.scratch.resized_leaves.push(key),
                LayoutItemKind::Arrangement { .. } => {}
            }
            stamp_owners(self.records, key, self.number);
        }
        // What is in or anchored to the item's box depends only on the size of the box, so a move
        // alone takes it along.
        let box_changed = entering || resized;
        if box_changed {
            for &item in self.anchored.of(key) {
                self.scratch
                    .place_order
                    .push(Reverse((link_count_of(self.records, item), item)));
            }
        }
        match record_in(self.records, key).kind {
            LayoutItemKind::Arrangement { needs_place, .. } if box_changed || needs_place => {
                self.scratch.arrangements_to_place.push(key);
            }
            LayoutItemKind::Leaf { .. } | LayoutItemKind::Arrangement { .. } => {}
        }
    }

    /// Shows the item `key` names, which is not placed, under `parent` at `presence`, in the way its
    /// entry asks for.
    fn enter(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let record = record_in(self.records, key);
        let first_placement = match &record.location {
            LocationState::Reserved(_) | LocationState::Unplaced { size: None, .. } => true,
            LocationState::Unplaced { size: Some(_), .. } | LocationState::Placed { .. } => false,
        };
        // The location shows at `shown_at` first. A transition then animates it from there, or lets
        // it follow.
        let (shown_at, transition) = match &record.entry {
            Entry::AtOnce => (presence, None),
            Entry::From(origin) => match transition_timing(self.transition) {
                Some(timing) => {
                    let shown_at = Presence {
                        transform: **origin,
                        ..presence
                    };
                    (shown_at, Some(TransitionKind::Animate(timing)))
                }
                None => (presence, None),
            },
            Entry::Following(leader) => {
                let follow = follow_transition(self.records, key, *leader, first_placement);
                (presence, follow)
            }
        };
        replace_location(self.records, key, |location| {
            let mut location = location.into_shown_at(parent, shown_at);
            if let Some(transition) = transition {
                location.transition(parent, presence, transition);
            }
            LocationState::Placed { location, size }
        });
    }

    /// Moves the placed item `key` names under `parent` to `presence`, animated when the run
    /// animates.
    fn move_placed(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let LocationState::Placed {
            location,
            size: placed_size,
        } = &mut record_in_mut(self.records, key).location
        else {
            unreachable!("An item that is not placed enters instead");
        };
        *placed_size = size;
        if location.parent() == parent && location.presence() == presence {
            return;
        }
        match transition_timing(self.transition) {
            Some(timing) => location.transition(parent, presence, TransitionKind::Animate(timing)),
            None => location.show_at_once(parent, presence),
        }
    }
}

/// Returns the transition that lets the entering item `follower` names follow `leader`, or `None`
/// when the run snaps or the leader is wrong.
fn follow_transition(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    follower: LayoutItemKey,
    leader: LayoutItemRef,
    first_placement: bool,
) -> Option<TransitionKind> {
    if !leader_is_below(records, follower, leader) {
        // A wrong leader at a first placement is the control's mistake. The leader of an item shown
        // again may have moved since, which is no mistake.
        if first_placement {
            log::error!(
                "The leader of an `Entry::Following` was dropped or is not placed below its \
                 follower at the follower's first placement, so the follower enters at once"
            );
        }
        return None;
    }
    // The leader is checked in either mode, so a wrong one is logged even when the run snaps.
    match task_context::animation_mode() {
        AnimationMode::Snap => None,
        // The run places the leader later, but its location has an id already, and the renderer
        // looks the leader up only after it applied the whole transaction.
        AnimationMode::Animate => Some(TransitionKind::Follow {
            leader: record_in(records, leader.key()).location.id(),
        }),
    }
}

/// Returns whether `leader` is live and below the item `follower` names, because the renderer
/// derives a follower only from a leader below it.
///
/// Any other leader leaves the follower entered at once, because following only shapes an
/// animation, so a wrong leader costs that animation and not the process.
fn leader_is_below(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    follower: LayoutItemKey,
    leader: LayoutItemRef,
) -> bool {
    let leader = leader.key();
    records.contains_key(leader) && leader != follower && is_at_or_below(records, leader, follower)
}

/// Returns whether the item `key` names and every item above it, through parents and anchors, are
/// placed, so the items below it may be placed. Nothing below a detached item is placed.
fn ancestors_are_placed(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
) -> bool {
    records_upward(records, key).all(|(_, record)| {
        record.location.placed().is_some() && !matches!(record.link, Link::Detached)
    })
}

/// Stamps the item `key` names and every owner above it with `run`, so the size walk reaches
/// its control. It stops at an owner the run stamped already.
fn stamp_owners(
    records: &mut SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
    run: RunNumber,
) {
    let mut current = key;
    loop {
        let record = record_in_mut(records, current);
        record.resized_in_run = Some(run);
        assert!(
            !matches!(record.link, Link::Detached),
            "An outpost was resized while its owner, or an item above its owner, is detached, so \
             the size walk cannot reach the outpost's control: attach the owner before the \
             outpost is shown (ADR 0052)"
        );
        let Some(next_owner) = record.link.next_owner() else {
            return;
        };
        let next_record = records.get(next_owner).unwrap_or_else(|| {
            panic!(
                "An outpost's owner was dropped before the outpost: an outpost drops no later than \
                 its owner (ADR 0052)"
            )
        });
        if next_record.resized_in_run == Some(run) {
            return;
        }
        current = next_owner;
    }
}

/// Counts the parent and anchor links above the item `key` names.
pub fn link_count_of(
    records: &SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
) -> LinkCount {
    LinkCount(records_upward(records, key).count() - 1)
}

/// Moves the location of the item `key` names into the state `replace` returns for it.
///
/// The record leaves the arena while its location moves into the next state by value, because a
/// created location has no placeholder to leave behind. `SlotMap::detach` keeps the key, so the
/// links and references that hold it stay valid.
pub fn replace_location(
    records: &mut SlotMap<LayoutItemKey, LayoutItemRecord>,
    key: LayoutItemKey,
    replace: impl FnOnce(LocationState) -> LocationState,
) {
    let mut record = records.detach(key).expect(LIVE_RECORD);
    record.location = replace(record.location);
    records.reattach(key, record);
}

/// Returns the timing of a structural animation that starts in the current animation cycle, or
/// `None` when the transaction snaps. Every call in one cycle returns the same start time.
///
/// It keeps the task's animation cycles running until the animation ends, so only a caller that
/// sends an animation calls it.
pub fn transition_timing(style: TransitionStyle) -> Option<TransitionTiming> {
    match task_context::allocate_animation_time(style.duration) {
        AnimationAllocation::Snap => None,
        AnimationAllocation::Animate(start_time) => Some(TransitionTiming {
            start_time,
            duration: style.duration,
            interpolation: style.interpolation,
        }),
    }
}
