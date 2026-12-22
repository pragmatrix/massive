//! The layout run, which measures and places what changed (ADR 0052).
//!
//! It starts at the items that changed and measures upward, as long as sizes change. From where
//! that ends, it places downward, as long as something changes. Items that are no longer attached
//! are hidden at the end.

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

use super::layout_item_records::{LayoutItemRecords, LinkCount};
use super::{
    Anchor, ArrangementTree, Entry, Hit, LayoutItemKey, LayoutItemKind, LayoutItemRecord,
    LayoutItemRef, Link, MEASURED, Resizes, RunNumber, anchored_presence,
};

/// How items move when a run animates.
#[derive(Debug, Clone, Copy)]
pub struct TransitionStyle {
    pub duration: Duration,
    pub interpolation: Interpolation,
}

/// Buffers that layout runs and hit tests reuse, so they do not allocate.
#[derive(Debug, Default)]
pub struct Scratch {
    /// The items to measure, those with the most parents and anchors above them first.
    measure_order: BinaryHeap<(LinkCount, LayoutItemKey)>,
    /// The items to start placing from, those with the fewest parents and anchors above them first.
    /// An item may be in it twice, and the second time changes nothing.
    place_order: BinaryHeap<Reverse<(LinkCount, LayoutItemKey)>>,
    /// The placed arrangements whose children still have to be placed.
    arrangements_to_place: Vec<LayoutItemKey>,
    measurements: Vec<MeasuredLayout<3>>,
    placements: Vec<Placement<Transform, 3>>,
    layout: LayoutScratch,
    /// The hits of one hit test, without their targets.
    pub hits: Vec<Hit<()>>,
}

/// The part of a layout run that places the items.
#[derive(Debug)]
struct LayoutRun<'a> {
    records: &'a mut LayoutItemRecords,
    scratch: &'a mut Scratch,
    resizes: &'a mut Resizes,
    number: RunNumber,
    transition: TransitionStyle,
}

impl ArrangementTree {
    /// Lays out what changed since the last run and adds the items that got a new size to
    /// `resizes`.
    pub fn lay_out(&mut self, resizes: &mut Resizes) {
        if !self.needs_layout() {
            return;
        }
        let next_number = self
            .last_run
            .and_then(|RunNumber(last)| last.checked_add(1));
        let number = RunNumber(next_number.unwrap_or(NonZeroU32::MIN));
        self.last_run = Some(number);
        self.measure_changed();
        let mut run = LayoutRun {
            records: &mut self.records,
            scratch: &mut self.scratch,
            resizes,
            number,
            transition: self.transition,
        };
        run.place_from_roots();
        self.hide_unplaced();
    }

    /// Measures the changed items, and the arrangements above them as long as sizes change.
    ///
    /// Fills `place_order` with the items to start placing from.
    fn measure_changed(&mut self) {
        let Self {
            records,
            next_run,
            scratch,
            ..
        } = self;
        for key in next_run.changed.drain(..) {
            if !records.contains(key) {
                continue;
            }
            scratch
                .measure_order
                .push((records.link_count_of(key), key));
        }
        // Where an item is anchored does not change its size, so it is placed but not measured.
        for &key in &next_run.relinked {
            let is_anchored =
                |record: &LayoutItemRecord| matches!(record.link, Link::Anchored { .. });
            if records.get(key).is_some_and(is_anchored) {
                let link_count = records.link_count_of(key);
                scratch.place_order.push(Reverse((link_count, key)));
            }
        }

        while let Some((link_count, key)) = scratch.measure_order.pop() {
            // An item may be listed several times. Its entries are equal, so they come in a row.
            while scratch.measure_order.peek() == Some(&(link_count, key)) {
                scratch.measure_order.pop();
            }
            let size_changed = scratch.measure(records, key);
            match records[key].link {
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

    /// Hides the items that were detached or moved and are not placed now, with everything below.
    fn hide_unplaced(&mut self) {
        let Self {
            records, next_run, ..
        } = self;
        // Not a reused buffer, because items are rarely hidden.
        let mut below = Vec::new();
        for listed in next_run.relinked.drain(..) {
            if !records.contains(listed) || records.ancestors_are_placed(listed) {
                continue;
            }
            let above = records[listed].link.item_above();
            if above.is_some_and(|above| records[above].placed.is_some()) {
                // The item above is hidden later in this loop, together with this one. Only then is
                // it known whether they disappear or fade out.
                continue;
            }
            below.push((listed, false));
            while let Some((key, above_disappears)) = below.pop() {
                let location_above = records[key]
                    .link
                    .item_above()
                    .map(|above| LocationParent::from(records[above].location.id()));
                let was_placed = records[key].placed.is_some();
                let disappears = records[key].hide(location_above, above_disappears);
                // Below an item that was not placed, there is nothing to hide. The exceptions are
                // an exiting item and the items below it, which do not count as placed while it
                // fades out.
                if !was_placed && !disappears && key != listed {
                    continue;
                }
                let children = records[key].kind.children().iter().copied();
                below.extend(children.map(|child| (child, disappears)));
                let anchored = records.anchored_to(key).iter().copied();
                below.extend(anchored.map(|anchored| (anchored, disappears)));
            }
        }
    }

    /// Empties `resizes`.
    ///
    /// Panics when it contains a leaf, whose control then missed the new size.
    pub fn check_taken(&self, resizes: &mut Resizes) {
        for key in resizes.drain() {
            let kind = self.records.get(key).map(|record| &record.kind);
            assert!(
                !matches!(kind, Some(LayoutItemKind::Leaf { .. })),
                "A layout run resized a leaf whose control did not take the size, because the \
                 size walk never reached the control, such as for an outpost that names no owner \
                 (ADR 0052)"
            );
        }
    }
}

impl Scratch {
    /// Returns the sizes of the children of `key`, in order, or `None` while one of them has not
    /// been measured yet.
    pub fn child_measurements(
        &mut self,
        records: &LayoutItemRecords,
        key: LayoutItemKey,
    ) -> Option<&[MeasuredLayout<3>]> {
        self.measurements.clear();
        for &child in records[key].kind.children() {
            self.measurements.push(records[child].measured()?);
        }
        Some(&self.measurements)
    }

    /// Measures the item `key`. Returns whether its size changed.
    fn measure(&mut self, records: &mut LayoutItemRecords, key: LayoutItemKey) -> bool {
        self.child_measurements(records, key).expect(MEASURED);
        let record = &mut records[key];
        match &mut record.kind {
            // A leaf is listed only when its size was changed.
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
    /// Places the items in `place_order` and what is below them.
    ///
    /// Those with the fewest parents and anchors above them come first, so every item is placed
    /// after its parent and its anchor.
    fn place_from_roots(&mut self) {
        while let Some(Reverse((_, key))) = self.scratch.place_order.pop() {
            let record = &self.records[key];
            match (&record.link, &record.kind) {
                (Link::Anchored { to, .. }, _) => match to.0 {
                    // Not now, because its anchor is not placed. It is placed when its anchor is.
                    Anchor::LayoutItem(anchor)
                        if !self.records.ancestors_are_placed(anchor.key()) => {}
                    Anchor::LayoutItem(_) | Anchor::Space(_) => self.place_at_anchor(key),
                },
                // An arrangement that cannot be placed now keeps `needs_place`, and is placed once
                // it is attached again.
                (
                    Link::Contained { .. },
                    LayoutItemKind::Arrangement {
                        needs_place: true, ..
                    },
                ) if self.records.ancestors_are_placed(key) => {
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

    /// Places the item `key` at its anchor, which is placed already.
    fn place_at_anchor(&mut self, key: LayoutItemKey) {
        let record = &self.records[key];
        let Link::Anchored { to, .. } = &record.link else {
            unreachable!("Only an anchored item is placed at an anchor");
        };
        let (anchor, anchoring) = &**to;
        let (parent, anchor_size) = match *anchor {
            Anchor::Space(space) => (space.into(), Size::EMPTY),
            Anchor::LayoutItem(anchor) => {
                let anchor = &self.records[anchor.key()];
                let size = anchor
                    .placed
                    .expect("An item whose ancestors are placed is placed");
                (LocationParent::Location(anchor.location.id()), size)
            }
        };
        let size = record.measured().expect(MEASURED).size;
        let presence = anchored_presence(anchoring, anchor_size, size);
        self.place_item(key, parent, presence, size);
    }

    /// Places the children of the arrangement `key`.
    fn place_children(&mut self, key: LayoutItemKey) {
        let Self {
            records, scratch, ..
        } = self;
        scratch.child_measurements(records, key).expect(MEASURED);
        let record = &mut records[key];
        let (
            LayoutItemKind::Arrangement {
                measured,
                rule,
                needs_place,
                ..
            },
            Some(parent_size),
        ) = (&mut record.kind, record.placed)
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
                parent_size,
                measured.expect(MEASURED).size,
                &scratch.measurements,
                &mut scratch.placements,
            ),
            &mut scratch.layout,
        );
        let parent = LocationParent::Location(record.location.id());

        for position in 0..self.scratch.placements.len() {
            let child = self.records[key].kind.children()[position];
            let placement = self.scratch.placements[position];
            let size = placement.rect.size;
            // A layouter transforms a box around its center, a location around its origin.
            let transform = placement
                .transform
                .pivoted_at_origin(Size3::from(size).center());
            let presence = Presence::new(transform, placement.visible);
            self.place_item(child, parent, presence, size);
        }
    }

    /// Places one item, and lists the items that have to be placed because of it.
    ///
    /// When its size is new, its control is notified through `resizes`.
    fn place_item(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let record = &self.records[key];
        let entering = record.placed.is_none();
        // Also true for an item that just appears, because `placed` is `None` then.
        let resized = record.placed != Some(size);

        if entering {
            self.enter(key, parent, presence, size);
        } else {
            self.move_placed(key, parent, presence, size);
        }

        if resized {
            self.resizes.insert(key, entering);
            self.stamp_owners(key);
            // Items anchored to it depend on its size. If it only moves, they move along, because
            // their locations are below its location.
            for &item in self.records.anchored_to(key) {
                self.scratch
                    .place_order
                    .push(Reverse((self.records.link_count_of(item), item)));
            }
        }
        match self.records[key].kind {
            LayoutItemKind::Arrangement { needs_place, .. } if resized || needs_place => {
                self.scratch.arrangements_to_place.push(key);
            }
            LayoutItemKind::Leaf { .. } | LayoutItemKind::Arrangement { .. } => {}
        }
    }

    /// Makes an item appear that was not placed, in the way its `Entry` says.
    fn enter(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let record = &self.records[key];
        // A placed item was resized at least once. An outpost that was placed first also marks its
        // owner, and then a wrong leader is not logged.
        let first_placement = record.resized_in_run.is_none();
        // The location appears at `shown_at`, and `transition` then moves it.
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
        let record = &mut self.records[key];
        record.placed = Some(size);
        record.location.show_at_once(parent, shown_at);
        if let Some(transition) = transition {
            record.location.transition(parent, presence, transition);
        }
    }

    /// Moves an item that is placed already.
    fn move_placed(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        let record = &mut self.records[key];
        record.placed = Some(size);
        let location = &mut record.location;
        if location.parent() == parent && location.presence() == presence {
            return;
        }
        match transition_timing(self.transition) {
            Some(timing) => location.transition(parent, presence, TransitionKind::Animate(timing)),
            None => {
                let moved = location.parent() != parent;
                let turns_invisible = location.presence().alpha > 0.0 && presence.alpha <= 0.0;
                location.show_at_once(parent, presence);
                // An item also disappears when it moves below an invisible one.
                if turns_invisible || (moved && !self.records.is_shown(key)) {
                    self.end_animations_below(key);
                }
            }
        }
    }

    /// Ends the animations of all placed items below the item `key`.
    ///
    /// An animating item stays visible, even when an item above it turns invisible.
    fn end_animations_below(&mut self, key: LayoutItemKey) {
        // Not a reused buffer, because items rarely turn invisible.
        let mut below = vec![key];
        while let Some(current) = below.pop() {
            let record = &mut self.records[current];
            if record.placed.is_none() {
                continue;
            }
            if current != key {
                record.location.end_animation();
            }
            below.extend(self.records[current].kind.children());
            below.extend(self.records.anchored_to(current));
        }
    }

    /// Marks the item `key` and its owners as resized in this run, so `resized_below` leads from
    /// the outermost control to the item's control.
    fn stamp_owners(&mut self, key: LayoutItemKey) {
        let mut current = key;
        loop {
            let record = &mut self.records[current];
            record.resized_in_run = Some(self.number);
            assert!(
                !matches!(record.link, Link::Detached),
                "An outpost was resized while its owner, or an item above its owner, is detached, \
                 so the size walk cannot reach the outpost's control: attach the owner before the \
                 outpost is shown (ADR 0052)"
            );
            let Some(next_owner) = record.link.next_owner() else {
                return;
            };
            let next_record = self.records.get(next_owner).unwrap_or_else(|| {
                panic!(
                    "An outpost's owner was dropped before the outpost: an outpost drops no later \
                     than its owner (ADR 0052)"
                )
            });
            if next_record.resized_in_run == Some(self.number) {
                return;
            }
            current = next_owner;
        }
    }
}

/// Returns the transition that lets `follower` follow `leader`, or `None` when the run snaps or
/// `leader` is not below `follower`.
fn follow_transition(
    records: &LayoutItemRecords,
    follower: LayoutItemKey,
    leader: LayoutItemRef,
    first_placement: bool,
) -> Option<TransitionKind> {
    if !leader_is_below(records, follower, leader) {
        // When the follower appears for the first time, the control named a wrong leader. Later,
        // the leader may just have moved away.
        if first_placement {
            log::error!(
                "The leader of an `Entry::Following` was dropped or is not placed below its \
                 follower at the follower's first placement, so the follower enters at once"
            );
        }
        return None;
    }
    // Decided after the check above, so a wrong leader is logged in both modes.
    match task_context::animation_mode() {
        AnimationMode::Snap => None,
        // The leader may not be placed yet. The renderer looks it up after it applied the whole
        // transaction.
        AnimationMode::Animate => Some(TransitionKind::Follow {
            leader: records[leader.key()].location.id(),
        }),
    }
}

/// Returns whether `leader` exists and is below `follower`.
///
/// The renderer supports no other leader.
fn leader_is_below(
    records: &LayoutItemRecords,
    follower: LayoutItemKey,
    leader: LayoutItemRef,
) -> bool {
    let leader = leader.key();
    records.contains(leader) && leader != follower && records.is_at_or_below(leader, follower)
}

/// Returns the timing of an animation that starts now, or `None` when the transaction snaps.
///
/// Call it only to start an animation, because it keeps the task's animation cycles running until
/// that animation would end.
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
