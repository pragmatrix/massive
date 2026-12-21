//! The layout run: measuring what changed from the bottom up and placing from the top down, in
//! the animation mode of the transaction that runs it (ADR 0052).

use std::collections::BinaryHeap;
use std::mem;
use std::num::NonZeroU32;
use std::time::Duration;

use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::{Size3, Transform};
use massive_layout::{ChildPlacement, LayoutScratch, MeasuredLayout, Placement, Rect, Size};
use massive_motion::{AnimationAllocation, Interpolation};
use massive_scene::{LocationParent, LocationSpace, Presence, TransitionKind, TransitionTiming};
use slotmap::SlotMap;

use super::{
    Anchor, ArrangementTree, CreatedLocation, Entry, ItemKey, ItemKind, ItemRecord, LIVE_RECORD,
    LayoutItemRef, Link, LocationState, MEASURED, PendingResize, RunNumber, anchored_placement,
    is_at_or_below, record_in, record_in_mut,
};

/// How a run's structural animations move.
#[derive(Debug, Clone, Copy)]
pub struct TransitionStyle {
    pub duration: Duration,
    pub interpolation: Interpolation,
}

/// The working memory of a run. Each run empties what it fills, and the buffers keep their
/// capacity, so a run allocates nothing once the tree stops growing.
#[derive(Debug, Default)]
pub struct RunScratch {
    /// The items to measure, those below the most arrangements first, as `(ancestors, key)`.
    measure_order: BinaryHeap<(AncestorCount, ItemKey)>,
    /// The items whose measurement ended the walk upward, so placing starts from them.
    place_roots: Vec<ItemKey>,
    /// The steps left of placing one root's subtree.
    steps: Vec<PlaceStep>,
    measurements: Vec<MeasuredLayout<3>>,
    placements: Vec<Placement<Transform, 3>>,
    layout: LayoutScratch,
    /// The leaves the runs since the last `check_taken` resized. Unlike the other buffers,
    /// `check_taken` empties it, so it covers every run of a transaction.
    resized_leaves: Vec<ItemKey>,
}

/// How many arrangements sit above an item, so measuring reaches every child before its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct AncestorCount(u32);

/// One step of placing a subtree.
#[derive(Debug, Clone, Copy)]
enum PlaceStep {
    /// Places the children of the arrangement in the record.
    PlaceChildren(ItemKey),
    /// Lets the location of `follower` follow its leader. It runs after the follower's subtree,
    /// so a contained leader is placed first. A leader anchored below is placed later in the run,
    /// which the renderer follows too.
    Follow {
        follower: ItemKey,
        leader: LayoutItemRef,
    },
}

/// What placing one item changed.
#[derive(Debug, Clone, Copy)]
struct PlacedItem {
    /// Whether its location or size changed, so its children may have to be placed again.
    changed: bool,
    resized: bool,
    /// The leader of an `Entry::Following` that this placement starts.
    follow: Option<LayoutItemRef>,
}

/// The animation of one run: the transaction's mode, read once, and the timing every structural
/// animation of the run shares, allocated when the first one needs it.
#[derive(Debug)]
struct RunAnimation {
    mode: AnimationMode,
    style: TransitionStyle,
    timing: Option<TransitionTiming>,
}

impl ArrangementTree {
    /// Lays out what changed since the last run, in the animation mode of the transaction that
    /// calls it. Returns whether any item got a new size.
    pub fn lay_out(&mut self) -> bool {
        if !self.needs_layout() {
            return false;
        }
        let run = self
            .last_run
            .map_or(RunNumber(NonZeroU32::MIN), |RunNumber(last)| {
                RunNumber(NonZeroU32::new(last.get().wrapping_add(1)).unwrap_or(NonZeroU32::MIN))
            });
        self.last_run = Some(run);
        let mut animation = RunAnimation {
            mode: task_context::animation_mode(),
            style: self.transition,
            timing: None,
        };
        self.measure_changed();
        let mut resized = self.place_from_roots(&mut animation, run);
        resized |= self.place_anchored(&mut animation, run);
        self.hide_unplaced();
        self.create_unplaced();
        resized
    }

    /// Measures the changed items, children before their parents, and from each one its parents,
    /// until an item's measured size stays the same. Leaves the items to place from in
    /// `place_roots`.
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
                .push((ancestor_count_of(records, key), key));
        }

        while let Some((ancestors, key)) = scratch.measure_order.pop() {
            let size_changed = scratch.measure(records, key);
            match record_in(records, key).link {
                Link::Detached => {}
                Link::Contained { parent, .. } if size_changed => {
                    let parent_record = record_in_mut(records, parent);
                    if !parent_record.needs_measure {
                        parent_record.needs_measure = true;
                        scratch
                            .measure_order
                            .push((AncestorCount(ancestors.0 - 1), parent));
                    }
                }
                Link::Contained { .. } | Link::Anchored { .. } => scratch.place_roots.push(key),
            }
        }
    }

    /// Places from every item the measuring ended at, ancestors first, so a subtree that two of
    /// them reach is placed once. Returns whether any item got a new size.
    fn place_from_roots(&mut self, animation: &mut RunAnimation, run: RunNumber) -> bool {
        let Self {
            records, scratch, ..
        } = self;
        let mut place_roots = mem::take(&mut scratch.place_roots);
        let mut resized = false;
        // The measure order pops the items below the most arrangements first, so the reverse
        // starts at the top.
        for &key in place_roots.iter().rev() {
            let record = record_in(records, key);
            match (&record.link, &record.kind) {
                (Link::Anchored { to, .. }, _) => {
                    let (anchor, anchoring) = &**to;
                    // `place_anchored` places an item anchored to an item, after its anchor.
                    let Anchor::Space(space) = *anchor else {
                        continue;
                    };
                    let size = record.measured().expect(MEASURED).size;
                    let placement = anchored_placement(anchoring, Size::EMPTY, size);
                    let placed = place_item(
                        records,
                        key,
                        space.into(),
                        placement,
                        animation,
                        run,
                        &mut scratch.resized_leaves,
                    );
                    resized |= placed.resized;
                    scratch.push_descent(records, key, placed);
                }
                // A root below an item that no run places keeps its `needs_place`, so attaching
                // the item again places it.
                (
                    Link::Contained { .. },
                    ItemKind::Arrangement {
                        needs_place: true, ..
                    },
                ) if ancestors_are_placed(records, key) => {
                    scratch.steps.push(PlaceStep::PlaceChildren(key));
                }
                (Link::Contained { .. }, ItemKind::Leaf { .. } | ItemKind::Arrangement { .. }) => {}
                (Link::Detached, _) => {
                    unreachable!("Measuring lists no detached item to place from")
                }
            }
            resized |= scratch.run_steps(records, animation, run);
        }
        place_roots.clear();
        scratch.place_roots = place_roots;
        resized
    }

    /// Places every item anchored to an item whose anchor and everything above it are placed,
    /// anchors first, after the arrangements are placed, so each one reads its anchor's final box.
    /// Returns whether any item got a new size.
    ///
    /// It places each such item in every run, because `place_item` sends only what changed, and
    /// an item's own size and anchoring then need no flag that says they changed.
    fn place_anchored(&mut self, animation: &mut RunAnimation, run: RunNumber) -> bool {
        let Self {
            records,
            anchored,
            next_run,
            scratch,
            ..
        } = self;
        let mut resized = false;
        for &key in anchored.in_link_count_order(records, !next_run.relinked.is_empty()) {
            let record = record_in(records, key);
            let Link::Anchored { to, .. } = &record.link else {
                unreachable!("`anchored` lists only anchored items");
            };
            let (anchor, anchoring) = &**to;
            // `place_from_roots` places an item anchored to a space.
            let Anchor::Item(anchor) = *anchor else {
                continue;
            };
            let anchor = anchor.key();
            if !ancestors_are_placed(records, anchor) {
                continue;
            }
            let (anchor_location, anchor_size) = record_in(records, anchor)
                .location
                .placed()
                .expect("An item whose ancestors are placed is placed");
            let parent = LocationParent::Location(anchor_location.id());
            let size = record.measured().expect(MEASURED).size;
            let placement = anchored_placement(anchoring, anchor_size, size);
            let placed = place_item(
                records,
                key,
                parent,
                placement,
                animation,
                run,
                &mut scratch.resized_leaves,
            );
            resized |= placed.resized;
            scratch.push_descent(records, key, placed);
            resized |= scratch.run_steps(records, animation, run);
        }
        resized
    }

    /// Hides every relinked item that hangs below an item no run places, and marks the items below
    /// it unplaced, so showing one of them again, also elsewhere, enters it.
    ///
    /// A location stays where it is only under the location of the item its link names, which hides
    /// it, or at a root once its item is unplaced, where it is at alpha 0 or fades there. Any other
    /// moves under the world root at alpha 0, because its old place may be shown, now or later, and
    /// the location of a dropped parent has to end.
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
        for listed in next_run.relinked.drain(..) {
            if !records.contains_key(listed) || ancestors_are_placed(records, listed) {
                continue;
            }
            below.push(listed);
            while let Some(key) = below.pop() {
                let location_above = record_in(records, key)
                    .link
                    .item_above()
                    .map(|above| LocationParent::from(record_in(records, above).location.id()));
                let was_placed = replace_location(records, key, |location_state| {
                    let (mut location, size, was_placed) = match location_state {
                        reserved @ LocationState::Reserved(_) => return (reserved, false),
                        LocationState::Unplaced { location, size } => (location, size, false),
                        LocationState::Placed { location, size } => (location, Some(size), true),
                    };
                    let parent = location.parent();
                    let waits_at_root = !was_placed && matches!(parent, LocationParent::Root(_));
                    if Some(parent) != location_above && !waits_at_root {
                        let presence = Presence {
                            transform: location.presence().transform,
                            alpha: 0.0,
                        };
                        location.show_at_once(LocationSpace::World.into(), presence);
                    }
                    (LocationState::Unplaced { location, size }, was_placed)
                });
                // Nothing below an unplaced item is placed. Only an exiting item, which is always
                // listed, is unplaced before the items below it.
                if !was_placed && key != listed {
                    continue;
                }
                below.extend(record_in(records, key).kind.children());
                below.extend(anchored.anchored_to(records, key));
            }
        }
    }

    /// Creates at alpha 0 under the world root every reserved location that no run placed,
    /// because the item's visuals refer to it from this transaction on (ADR 0040).
    fn create_unplaced(&mut self) {
        let Self {
            records, next_run, ..
        } = self;
        for key in next_run.created.drain(..) {
            if !records.contains_key(key) {
                continue;
            }
            replace_location(records, key, |location_state| {
                let created_state = match location_state {
                    LocationState::Reserved(reserved) => {
                        let hidden = Presence {
                            transform: Transform::IDENTITY,
                            alpha: 0.0,
                        };
                        LocationState::Unplaced {
                            location: CreatedLocation::submit(
                                reserved,
                                LocationSpace::World.into(),
                                hidden,
                            ),
                            size: None,
                        }
                    }
                    existing @ (LocationState::Unplaced { .. } | LocationState::Placed { .. }) => {
                        existing
                    }
                };
                (created_state, ())
            });
        }
    }

    /// Panics when a leaf that a run resized since the last check still holds its size, because
    /// then the size walk never reached its control, which happens to an outpost that names no
    /// owner. A leaf that no run places is exempt, because its control may be exiting.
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

impl RunScratch {
    /// Returns the measured sizes of the children of the item `key` names, in its child order, or
    /// `None` while a child arrangement no run has measured yet is among them.
    pub fn child_measurements(
        &mut self,
        records: &SlotMap<ItemKey, ItemRecord>,
        key: ItemKey,
    ) -> Option<&[MeasuredLayout<3>]> {
        self.measurements.clear();
        for &child in record_in(records, key).kind.children() {
            self.measurements
                .push(record_in(records, child).measured()?);
        }
        Some(&self.measurements)
    }

    /// Measures the item `key` names again. Returns whether its measured size changed.
    fn measure(&mut self, records: &mut SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> bool {
        self.child_measurements(records, key).expect(MEASURED);
        let record = record_in_mut(records, key);
        record.needs_measure = false;
        match &mut record.kind {
            // A listed leaf counts as resized, so its parent measures again.
            ItemKind::Leaf { .. } => true,
            ItemKind::Arrangement {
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

    /// Runs the steps of one subtree. Returns whether any item got a new size.
    fn run_steps(
        &mut self,
        records: &mut SlotMap<ItemKey, ItemRecord>,
        animation: &mut RunAnimation,
        run: RunNumber,
    ) -> bool {
        let mut resized = false;
        while let Some(step) = self.steps.pop() {
            match step {
                PlaceStep::PlaceChildren(arrangement) => {
                    resized |= self.place_children(records, arrangement, animation, run);
                }
                PlaceStep::Follow { follower, leader } => follow(records, follower, leader),
            }
        }
        resized
    }

    /// Places the children of the arrangement `key` names and lists the steps below them.
    /// Returns whether any child got a new size.
    fn place_children(
        &mut self,
        records: &mut SlotMap<ItemKey, ItemRecord>,
        key: ItemKey,
        animation: &mut RunAnimation,
        run: RunNumber,
    ) -> bool {
        self.child_measurements(records, key).expect(MEASURED);
        let record = record_in_mut(records, key);
        let (
            ItemKind::Arrangement {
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
        self.placements.clear();
        self.placements.resize(
            self.measurements.len(),
            Placement::new(Transform::IDENTITY, Rect::EMPTY),
        );
        rule.place(
            ChildPlacement::new(
                *parent_size,
                measured.expect(MEASURED).size,
                &self.measurements,
                &mut self.placements,
            ),
            &mut self.layout,
        );
        let parent = LocationParent::Location(location.id());

        let mut resized = false;
        for position in 0..self.placements.len() {
            let child = record_in(records, key).kind.children()[position];
            let placed = place_item(
                records,
                child,
                parent,
                self.placements[position],
                animation,
                run,
                &mut self.resized_leaves,
            );
            resized |= placed.resized;
            self.push_descent(records, child, placed);
        }
        resized
    }

    /// Lists the steps that placing the item `key` names calls for. Its follow goes on the
    /// stack below its children, so it runs once the item's subtree is placed.
    fn push_descent(
        &mut self,
        records: &SlotMap<ItemKey, ItemRecord>,
        key: ItemKey,
        placed: PlacedItem,
    ) {
        if let Some(leader) = placed.follow {
            self.steps.push(PlaceStep::Follow {
                follower: key,
                leader,
            });
        }
        // An unchanged child ends the descent, unless its own rule or children changed. An item
        // that enters counts as changed, so the unplaced items below it enter too.
        match record_in(records, key).kind {
            ItemKind::Arrangement { needs_place, .. } if placed.changed || needs_place => {
                self.steps.push(PlaceStep::PlaceChildren(key));
            }
            ItemKind::Leaf { .. } | ItemKind::Arrangement { .. } => {}
        }
    }
}

impl RunAnimation {
    /// Returns the timing of the run's structural animations, or `None` when the run snaps.
    fn timing(&mut self) -> Option<TransitionTiming> {
        match self.mode {
            AnimationMode::Snap => None,
            AnimationMode::Animate => {
                let style = self.style;
                Some(*self.timing.get_or_insert_with(|| allocate_timing(style)))
            }
        }
    }
}

/// Places the item `key` names under `parent` at `placement`, and sends what changed of its
/// location. The item enters when it is not placed, because no run placed it yet or a run hid it.
/// Stamps the item and its owners when its size changed, and lists a resized leaf in
/// `resized_leaves` for `check_taken`.
fn place_item(
    records: &mut SlotMap<ItemKey, ItemRecord>,
    key: ItemKey,
    parent: LocationParent,
    placement: Placement<Transform, 3>,
    animation: &mut RunAnimation,
    run: RunNumber,
    resized_leaves: &mut Vec<ItemKey>,
) -> PlacedItem {
    let size = placement.rect.size;
    let presence = Presence::new(
        placement
            .transform
            .pivoted_at_origin(Size3::from(size).center()),
        placement.visible,
    );
    let record = record_in(records, key);
    // The entry is read before the record leaves the arena to move its location. The leader of an
    // `Entry::Following` is read in either mode, so a wrong one is logged even when the run snaps.
    let (origin, leader) = match (&record.entry, animation.mode) {
        (Entry::From(origin), AnimationMode::Animate) => (Some(**origin), None),
        (Entry::Following(leader), _) => (None, Some(*leader)),
        (Entry::AtOnce, _) | (Entry::From(_), AnimationMode::Snap) => (None, None),
    };
    let (last_size, entering) = match &record.location {
        LocationState::Reserved(_) => (None, true),
        LocationState::Unplaced { size, .. } => (*size, true),
        LocationState::Placed { size, .. } => (Some(*size), false),
    };
    // A size that shows the item is a first size, and a first size its control has not taken yet
    // stays one.
    let first_size = entering || record.resize.is_some_and(|resize| resize.first_size);
    let (moved, follow) = replace_location(records, key, |location_state| {
        let (location, moved, follow) = match location_state {
            LocationState::Placed { mut location, .. } => {
                let moved = move_placed(&mut location, parent, presence, animation);
                (location, moved, None)
            }
            LocationState::Unplaced { mut location, .. } => {
                let location = enter(origin, parent, presence, animation, |shown_at| {
                    location.show_at_once(parent, shown_at);
                    location
                });
                (location, true, leader)
            }
            LocationState::Reserved(reserved) => {
                let location = enter(origin, parent, presence, animation, |shown_at| {
                    CreatedLocation::submit(reserved, parent, shown_at)
                });
                (location, true, leader)
            }
        };
        (LocationState::Placed { location, size }, (moved, follow))
    });
    let resized = last_size != Some(size);
    if resized {
        let record = record_in_mut(records, key);
        record.resize = Some(PendingResize { size, first_size });
        match record.kind {
            ItemKind::Leaf { .. } => resized_leaves.push(key),
            ItemKind::Arrangement { .. } => {}
        }
        stamp_owners(records, key, run);
    }
    let follow = follow.filter(|&leader| {
        let below = leader_is_below(records, key, leader);
        // A wrong leader at a first placement is the control's mistake. The leader of an item
        // shown again may have moved since, which is no mistake.
        if !below && last_size.is_none() {
            log::error!(
                "The leader of an `Entry::Following` was dropped or is not placed below its \
                 follower at the follower's first placement, so the follower enters at once"
            );
        }
        below
    });
    // The leader is checked in either mode, so a wrong one is logged even when the run snaps.
    let follow = match animation.mode {
        AnimationMode::Snap => None,
        AnimationMode::Animate => follow,
    };
    PlacedItem {
        changed: moved || resized,
        resized,
        follow,
    }
}

/// Shows a location that no run shows under `parent` at `presence`, animating in from `origin`
/// when there is one, with `show` putting it where it starts.
fn enter(
    origin: Option<Transform>,
    parent: LocationParent,
    presence: Presence,
    animation: &mut RunAnimation,
    show: impl FnOnce(Presence) -> CreatedLocation,
) -> CreatedLocation {
    // The location shows at `origin` first, so it animates in from there.
    let shown_at = origin.map_or(presence, |origin| Presence {
        transform: origin,
        alpha: presence.alpha,
    });
    let mut location = show(shown_at);
    if origin.is_some() {
        let timing = animation.timing().expect("An animating run has a timing");
        location.transition(parent, presence, TransitionKind::Animate(timing));
    }
    location
}

/// Moves a placed location under `parent` to `presence`, animated when the run animates. Returns
/// whether anything changed.
fn move_placed(
    location: &mut CreatedLocation,
    parent: LocationParent,
    presence: Presence,
    animation: &mut RunAnimation,
) -> bool {
    if location.parent() == parent && location.presence() == presence {
        return false;
    }
    match animation.timing() {
        Some(timing) => location.transition(parent, presence, TransitionKind::Animate(timing)),
        None => location.show_at_once(parent, presence),
    }
    true
}

/// Returns whether `leader` is live and below the item `follower` names, because the renderer
/// derives a follower only from a leader below it.
///
/// Any other leader leaves the follower entered at once, because following only shapes an
/// animation, so a wrong leader costs that animation and not the process.
fn leader_is_below(
    records: &SlotMap<ItemKey, ItemRecord>,
    follower: ItemKey,
    leader: LayoutItemRef,
) -> bool {
    let leader = leader.key();
    records.contains_key(leader) && leader != follower && is_at_or_below(records, leader, follower)
}

/// Lets the location of the item `follower` names follow the structural animation of `leader`,
/// a leader that `leader_is_below` accepted when the run placed the follower.
fn follow(records: &mut SlotMap<ItemKey, ItemRecord>, follower: ItemKey, leader: LayoutItemRef) {
    let leader_location = record_in(records, leader.key()).location.id();
    let LocationState::Placed { location, .. } = &mut record_in_mut(records, follower).location
    else {
        unreachable!("A run places a follower before it follows its leader");
    };
    let (parent, presence) = (location.parent(), location.presence());
    location.transition(
        parent,
        presence,
        TransitionKind::Follow {
            leader: leader_location,
        },
    );
}

/// Returns whether the item `key` names and every item above it, through parents and anchors, are
/// placed, so the items below it may be placed. Nothing below a detached item is placed.
fn ancestors_are_placed(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> bool {
    let mut current = key;
    loop {
        let record = record_in(records, current);
        match (&record.location, &record.link) {
            (LocationState::Reserved(_) | LocationState::Unplaced { .. }, _) => return false,
            (LocationState::Placed { .. }, Link::Contained { parent, .. }) => current = *parent,
            (LocationState::Placed { .. }, Link::Anchored { to, .. }) => match to.0 {
                Anchor::Space(_) => return true,
                Anchor::Item(anchor) => current = anchor.key(),
            },
            (LocationState::Placed { .. }, Link::Detached) => return false,
        }
    }
}

/// Stamps the item `key` names and every owner above it with `run`, so the size walk reaches
/// its control. It stops at an owner the run stamped already.
fn stamp_owners(records: &mut SlotMap<ItemKey, ItemRecord>, key: ItemKey, run: RunNumber) {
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

/// Counts the arrangements above the item `key` names.
fn ancestor_count_of(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> AncestorCount {
    let mut count = 0;
    let mut current = key;
    while let Link::Contained { parent, .. } = record_in(records, current).link {
        count += 1;
        current = parent;
    }
    AncestorCount(count)
}

/// Moves the location of the item `key` names into the state `replace` returns for it, and
/// returns what `replace` returns besides.
///
/// The record leaves the arena while its location moves into the next state by value, because a
/// created location has no placeholder to leave behind. `SlotMap::detach` keeps the key, so the
/// links and references that hold it stay valid.
pub fn replace_location<R>(
    records: &mut SlotMap<ItemKey, ItemRecord>,
    key: ItemKey,
    replace: impl FnOnce(LocationState) -> (LocationState, R),
) -> R {
    let mut record = records.detach(key).expect(LIVE_RECORD);
    let (location, outcome) = replace(record.location);
    record.location = location;
    records.reattach(key, record);
    outcome
}

/// Allocates the timing of structural animations that start in the current animation cycle. The
/// caller has read that the transaction animates.
///
/// Allocating keeps the task's animation cycles running until they end.
pub fn allocate_timing(style: TransitionStyle) -> TransitionTiming {
    let AnimationAllocation::Animate(start_time) =
        task_context::allocate_animation_time(style.duration)
    else {
        panic!("The transaction's animation mode changed after it was read");
    };
    TransitionTiming {
        start_time,
        duration: style.duration,
        interpolation: style.interpolation,
    }
}
