//! The layout run, which measures and places what changed (ADR 0052).
//!
//! It starts at the items that changed and measures upward, as long as sizes change. From where
//! that ends, it places downward, as long as something changes. Items that are no longer attached
//! are hidden at the end.

use std::mem;

use massive_animation::AnimationMode;
use massive_context as task_context;
use massive_geometry::{Size3, Transform, TransformedBox, Vector3};
use massive_layout::{ChildPlacement, LayoutScratch, MeasuredLayout, Placement, Rect, Size};
use massive_motion::{AnimationAllocation, MotionProfile};
use massive_scene::{LocationParent, Presence, TransitionKind, TransitionTiming};
use slotmap::SparseSecondaryMap;

use super::layout_item_records::{LayoutItemRecords, LinkCount};
use super::{
    Anchor, ArrangementTree, Hit, LayoutItemKey, LayoutItemKind, LayoutItemRecord, LayoutItemRef,
    Link, MEASURED, Resize, Resizes, anchored_presence,
};

/// Buffers that layout runs and hit tests reuse, so they do not allocate.
#[derive(Debug, Default)]
pub struct Scratch {
    /// The items to measure.
    to_measure: ItemsByLinkCount,
    /// The items to start placing from. An item may be in it twice, and the second time changes
    /// nothing.
    to_place: ItemsByLinkCount,
    /// The placed arrangements whose children still have to be placed.
    arrangements_to_place: Vec<PlacedArrangement>,
    /// The boxes that items come out of in this run, relative to their parents.
    entrance_boxes: SparseSecondaryMap<LayoutItemKey, TransformedBox>,
    measurements: Vec<MeasuredLayout<3>>,
    placements: Vec<Placement<Transform, 3>>,
    layout: LayoutScratch,
    /// The hits of one hit test, without their targets.
    pub hits: Vec<Hit<()>>,
}

/// Layout items, grouped by the number of parents and anchors above them.
///
/// A run measures an item after everything below it and places it after everything above it. The
/// groups give that order without sorting the items.
#[derive(Debug, Default)]
struct ItemsByLinkCount {
    /// The items with a link count, at the index that is the count. An empty group stays, so that
    /// later runs do not allocate.
    groups: Vec<Vec<LayoutItemKey>>,
}

impl ItemsByLinkCount {
    fn push(&mut self, link_count: LinkCount, key: LayoutItemKey) {
        let LinkCount(index) = link_count;
        if self.groups.len() <= index {
            self.groups.resize_with(index + 1, Vec::new);
        }
        self.groups[index].push(key);
    }

    /// Returns one more than the highest link count that an item was ever added with.
    fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Removes and returns an item with `link_count`.
    fn pop(&mut self, link_count: LinkCount) -> Option<LayoutItemKey> {
        self.groups[link_count.0].pop()
    }
}

/// A placed arrangement whose children have to be placed.
///
/// Without its visibility, the run would look at everything above each resized child to find out
/// whether the child is visible.
#[derive(Debug, Clone, Copy)]
struct PlacedArrangement {
    key: LayoutItemKey,
    /// Whether it is visible, with everything above it.
    is_shown: bool,
}

/// The part of a layout run that places the items.
#[derive(Debug)]
struct LayoutRun<'a> {
    records: &'a mut LayoutItemRecords,
    scratch: &'a mut Scratch,
    resizes: &'a mut Resizes,
    motion_profile: MotionProfile,
}

impl ArrangementTree {
    /// Lays out what changed since the last run and adds the items that got a new size to
    /// `resizes`.
    pub fn lay_out(&mut self, resizes: &mut Resizes) {
        if !self.needs_layout() {
            return;
        }
        self.collect_entrance_boxes();
        self.measure_changed();
        let mut run = LayoutRun {
            records: &mut self.records,
            scratch: &mut self.scratch,
            resizes,
            motion_profile: self.motion_profile,
        };
        run.place_from_roots();
        self.hide_unplaced();
        // Last, because an item that appears later in the run would stop following.
        self.start_following();
    }

    /// Fills `entrance_boxes` with the boxes that items come out of.
    ///
    /// Call it before anything is placed, because an entrance starts from where the parent was
    /// before the run.
    fn collect_entrance_boxes(&mut self) {
        let Self {
            records,
            next_run,
            scratch,
            ..
        } = self;
        scratch.entrance_boxes.clear();
        for (key, origin) in next_run.entrances.drain(..) {
            if !records.contains(key) {
                continue;
            }
            if let Some(origin) = records.relative_to_parent(key, &origin) {
                scratch.entrance_boxes.insert(key, origin);
            }
        }
    }

    /// Measures the changed items, and the arrangements above them as long as sizes change.
    ///
    /// Fills `to_place` with the items to start placing from.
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
            scratch.to_measure.push(records.link_count_of(key), key);
        }
        // Where an item is anchored does not change its size, so it is placed but not measured.
        for &key in &next_run.relinked {
            let is_anchored =
                |record: &LayoutItemRecord| matches!(record.link, Link::Anchored { .. });
            if records.get(key).is_some_and(is_anchored) {
                let link_count = records.link_count_of(key);
                scratch.to_place.push(link_count, key);
            }
        }

        // Measuring an item adds only its parent, whose link count is lower by one.
        for link_count in (0..scratch.to_measure.group_count()).rev().map(LinkCount) {
            while let Some(key) = scratch.to_measure.pop(link_count) {
                let size_changed = scratch.measure(records, key);
                let record = &mut records[key];
                record.needs_measure = false;
                match record.link {
                    Link::Detached => {}
                    Link::Contained { parent } if size_changed => {
                        if !mem::replace(&mut records[parent].needs_measure, true) {
                            let parent_link_count = LinkCount(link_count.0 - 1);
                            scratch.to_measure.push(parent_link_count, parent);
                        }
                    }
                    Link::Contained { .. } | Link::Anchored { .. } => {
                        scratch.to_place.push(link_count, key);
                    }
                }
            }
        }
    }

    /// Hides the items that were detached or moved and are not placed now, with everything below.
    fn hide_unplaced(&mut self) {
        let Self {
            records, next_run, ..
        } = self;
        for listed in next_run.relinked.drain(..) {
            if !records.contains(listed) || records.ancestors_are_placed(listed) {
                continue;
            }
            // An item whose location matches its link disappears or fades out with the item above
            // it.
            let is_left_behind = !records.location_matches_link(&records[listed]);
            let unplace = |record: &mut LayoutItemRecord| {
                record.placed = None;
                if is_left_behind {
                    record.location.hide();
                }
            };
            unplace(&mut records[listed]);
            records.change_below(listed, unplace);
        }
    }

    /// Lets the placed items follow the leaders that they got with
    /// [`LayoutItem::follow`](super::LayoutItem::follow).
    fn start_following(&mut self) {
        let Self {
            records, next_run, ..
        } = self;
        for (follower, leader) in next_run.followers.drain(..) {
            let is_placed = records
                .get(follower)
                .is_some_and(|record| record.placed.is_some());
            if !is_placed {
                continue;
            }
            if let Some(follow) = follow_transition(records, follower, leader) {
                let location = &mut records[follower].location;
                location.transition(location.parent(), location.presence(), follow);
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
                layouter,
                needs_place,
                ..
            } => {
                *needs_place = true;
                let new = layouter.measure(&self.measurements, &mut self.layout);
                measured.replace(new) != Some(new)
            }
        }
    }
}

impl LayoutRun<'_> {
    /// Places the items in `to_place` and what is below them.
    ///
    /// Those with the fewest parents and anchors above them come first, so every item is placed
    /// after its parent and its anchor.
    fn place_from_roots(&mut self) {
        let mut link_count = LinkCount(0);
        // Placing an item adds only items that are anchored below it, whose link counts are higher.
        while link_count.0 < self.scratch.to_place.group_count() {
            while let Some(key) = self.scratch.to_place.pop(link_count) {
                self.place_from(key);
            }
            link_count.0 += 1;
        }
    }

    /// Places the item `key`, unless it cannot be placed now, and what is below it.
    fn place_from(&mut self, key: LayoutItemKey) {
        let record = &self.records[key];
        match (&record.link, &record.kind) {
            (Link::Anchored { to, .. }, _) => match to.0 {
                // Not now, because its anchor is not placed. It is placed when its anchor is.
                Anchor::LayoutItem(anchor) if !self.records.ancestors_are_placed(anchor.key()) => {}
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
                let is_shown = self.records.is_shown(key);
                self.scratch
                    .arrangements_to_place
                    .push(PlacedArrangement { key, is_shown });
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

    /// Places the item `key` at its anchor, which is placed already.
    fn place_at_anchor(&mut self, key: LayoutItemKey) {
        let record = &self.records[key];
        let Link::Anchored { to, .. } = &record.link else {
            unreachable!("Only an anchored item is placed at an anchor");
        };
        let (anchor, anchoring) = &**to;
        let (parent, anchor_size, is_anchor_shown) = match *anchor {
            Anchor::Space(space) => (space.into(), Size::EMPTY, true),
            Anchor::LayoutItem(anchor) => {
                let is_shown = self.records.is_shown(anchor.key());
                let anchor = &self.records[anchor.key()];
                let size = anchor
                    .placed
                    .expect("An item whose ancestors are placed is placed");
                let parent = LocationParent::Location(anchor.location.id());
                (parent, size, is_shown)
            }
        };
        let size = record.measured().expect(MEASURED).size;
        let presence = anchored_presence(anchoring, anchor_size, size);
        self.place_item(key, parent, presence, size, is_anchor_shown);
    }

    /// Places the children of `arrangement`.
    fn place_children(&mut self, arrangement: PlacedArrangement) {
        let PlacedArrangement { key, is_shown } = arrangement;
        let Self {
            records, scratch, ..
        } = self;
        scratch.child_measurements(records, key).expect(MEASURED);
        let record = &mut records[key];
        let (
            LayoutItemKind::Arrangement {
                measured,
                layouter,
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
        layouter.place(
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
            self.place_item(child, parent, presence, size, is_shown);
        }
    }

    /// Places one item, and lists the items that have to be placed because of it.
    ///
    /// When its size is new, its control is notified through `resizes`. `is_above_shown` says
    /// whether everything above it is visible.
    fn place_item(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
        is_above_shown: bool,
    ) {
        let is_shown = is_above_shown && presence.alpha > 0.0;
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
            let snaps = entering || !is_shown;
            self.report_resize(key, Resize { size, snaps });
            // Items anchored to it depend on its size. If it only moves, they move along, because
            // their locations are below its location.
            for &item in self.records.anchored_to(key) {
                self.scratch
                    .to_place
                    .push(self.records.link_count_of(item), item);
            }
        }
        match self.records[key].kind {
            LayoutItemKind::Arrangement { needs_place, .. } if resized || needs_place => {
                self.scratch
                    .arrangements_to_place
                    .push(PlacedArrangement { key, is_shown });
            }
            LayoutItemKind::Leaf { .. } | LayoutItemKind::Arrangement { .. } => {}
        }
    }

    /// Makes an item appear that was not placed, in its place or out of its box in
    /// `entrance_boxes`.
    fn enter(
        &mut self,
        key: LayoutItemKey,
        parent: LocationParent,
        presence: Presence,
        size: Size<3>,
    ) {
        // The location appears at `shown_at`, and `transition` then moves it.
        let (shown_at, transition) = match self.scratch.entrance_boxes.get(key) {
            None => (presence, None),
            Some(origin) => match transition_timing(self.motion_profile) {
                Some(timing) => {
                    let shown_at = Presence {
                        transform: entrance_transform(origin, size),
                        ..presence
                    };
                    (shown_at, Some(TransitionKind::Animate(timing)))
                }
                None => (presence, None),
            },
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
        match transition_timing(self.motion_profile) {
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
        self.records
            .change_below(key, |record| record.location.end_animation());
    }

    /// Lists the item `key` in `resizes`, and its owners, so the size walk leads from the outermost
    /// control to the item's control.
    fn report_resize(&mut self, key: LayoutItemKey, resize: Resize) {
        let mut current = key;
        let mut is_new = self.resizes.insert(key, Some(resize));
        while is_new {
            let link = &self.records[current].link;
            assert!(
                !matches!(link, Link::Detached),
                "An outpost was resized while its owner, or an item above its owner, is detached, \
                 so the size walk cannot reach the outpost's control: attach the owner before the \
                 outpost is shown (ADR 0052)"
            );
            let Some(owner) = link.next_owner() else {
                return;
            };
            assert!(
                self.records.contains(owner),
                "An outpost's owner was dropped before the outpost: an outpost drops no later \
                 than its owner (ADR 0052)"
            );
            is_new = self.resizes.insert_owner(owner);
            current = owner;
        }
    }
}

/// Returns the transition that lets `follower` follow `leader`, or `None` when the run snaps or
/// `leader` is not below `follower`.
fn follow_transition(
    records: &LayoutItemRecords,
    follower: LayoutItemKey,
    leader: LayoutItemRef,
) -> Option<TransitionKind> {
    if !leader_is_below(records, follower, leader) {
        log::warn!(
            "The leader passed to `LayoutItem::follow` was dropped or is not below the item, so \
             the item does not follow it"
        );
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
fn transition_timing(motion_profile: MotionProfile) -> Option<TransitionTiming> {
    match task_context::allocate_animation_time(motion_profile.duration) {
        AnimationAllocation::Snap => None,
        AnimationAllocation::Animate(start_time) => Some(TransitionTiming {
            start_time,
            motion_profile,
        }),
    }
}

/// Returns where an item of `size` starts in the middle of `origin`, as large as fits into it.
///
/// Without it, an item with other proportions than `origin` would start larger than the box it
/// comes out of.
fn entrance_transform(origin: &TransformedBox, size: Size<3>) -> Transform {
    let size = Size3::from(size);
    let (available, needed) = (Vector3::from(origin.size), Vector3::from(size));
    let fit = [(available.x, needed.x), (available.y, needed.y)]
        .into_iter()
        // An item fits along an axis it has no extent along, whatever its scale is.
        .filter(|&(_, needed)| needed > 0.0)
        .map(|(available, needed)| available / needed)
        .reduce(f64::min)
        .unwrap_or(1.0);
    TransformedBox::new(origin.transform * Transform::from_scale(fit), size).pivoted_at_origin()
}
