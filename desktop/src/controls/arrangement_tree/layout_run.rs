//! The layout run: measuring what changed from the bottom up and placing from the top down, in
//! the animation mode of the transaction that runs it (ADR 0052).

use std::collections::BinaryHeap;
use std::mem;
use std::time::Duration;

use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::{Size3, Transform};
use massive_layout::{ChildPlacement, LayoutScratch, MeasuredLayout, Placement, Rect};
use massive_motion::{AnimationAllocation, Interpolation};
use massive_scene::{LocationParent, LocationSpace, Presence, TransitionKind, TransitionTiming};
use slotmap::SlotMap;

use super::{
    Anchor, ArrangementTree, CreatedLocation, Entry, ItemKey, ItemKind, ItemRecord, LIVE_RECORD,
    LayoutItemRef, Link, LocationState, MEASURED, PendingResize, RunNumber, contains,
    placement_at_space_origin, record_in, record_in_mut,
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
    /// The items to measure, deepest first, as `(depth, record)`.
    measure_order: BinaryHeap<(NestingDepth, ItemKey)>,
    /// The items whose measurement ended the walk upward, so placing starts from them.
    place_roots: Vec<ItemKey>,
    /// The steps left of placing one root's subtree.
    steps: Vec<PlaceStep>,
    measurements: Vec<MeasuredLayout<3>>,
    placements: Vec<Placement<Transform, 3>>,
    layout: LayoutScratch,
}

/// How many arrangements sit above an item, so measuring goes deepest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct NestingDepth(u32);

/// One step of placing a subtree.
#[derive(Debug, Clone, Copy)]
enum PlaceStep {
    /// Places the children of the arrangement in the record.
    PlaceChildren(ItemKey),
    /// Lets the location of `follower` follow its leader. It runs after the follower's subtree,
    /// so a leader placed in the same run is created first.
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
            .map_or(RunNumber(0), |RunNumber(last)| RunNumber(last + 1));
        self.last_run = Some(run);
        let mut animation = RunAnimation {
            mode: task_context::animation_mode(),
            style: self.transition,
            timing: None,
        };
        self.hide_detached();
        self.measure_changed();
        let resized = self.place_from_roots(&mut animation, run);
        self.create_unplaced();
        resized
    }

    /// Moves every detached item that a run placed under the world root at alpha 0, so the
    /// location of a dropped parent can end.
    fn hide_detached(&mut self) {
        let mut detached = mem::take(&mut self.next_run.detached);
        for &key in &detached {
            let Some(record) = self.records.get(key) else {
                continue;
            };
            let Link::Detached = record.link else {
                continue;
            };
            // The record leaves the arena while its location moves into the next state by value.
            // `SlotMap::detach` keeps its key, so the links and references that hold it stay valid.
            let mut record = self.records.detach(key).expect(LIVE_RECORD);
            record.location = match record.location {
                LocationState::Placed { mut location, size } => {
                    let hidden = Presence {
                        transform: location.presence().transform,
                        alpha: 0.0,
                    };
                    location.show_at_once(LocationSpace::World.into(), hidden);
                    LocationState::Hidden {
                        location,
                        size: Some(size),
                    }
                }
                unplaced @ (LocationState::Reserved(_) | LocationState::Hidden { .. }) => unplaced,
            };
            self.records.reattach(key, record);
        }
        detached.clear();
        self.next_run.detached = detached;
    }

    /// Measures the changed items deepest first, and from each one its parents, until an item's
    /// measured size stays the same. Leaves the items to place from in `place_roots`.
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
            scratch.measure_order.push((depth_of(records, key), key));
        }

        while let Some((depth, key)) = scratch.measure_order.pop() {
            let size_changed = scratch.measure(records, key);
            match record_in(records, key).link {
                Link::Detached => {}
                Link::Contained { parent } if size_changed => {
                    let parent_record = record_in_mut(records, parent);
                    if !parent_record.needs_measure {
                        parent_record.needs_measure = true;
                        scratch
                            .measure_order
                            .push((NestingDepth(depth.0 - 1), parent));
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
        // The measure order pops the deepest items first, so the reverse starts at the top.
        for &key in place_roots.iter().rev() {
            let record = record_in(records, key);
            match (record.link, &record.kind) {
                (Link::Anchored { anchor, anchoring }, _) => {
                    let Anchor::Space(space) = anchor else {
                        todo!("place an item anchored to a layout item");
                    };
                    let size = record.measured().expect(MEASURED).size;
                    let placement = placement_at_space_origin(&anchoring, size);
                    let placed = place_item(records, key, space.into(), placement, animation, run);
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

    /// Creates at alpha 0 under the world root every reserved location that no run placed,
    /// because the item's visuals refer to it from this transaction on (ADR 0040).
    fn create_unplaced(&mut self) {
        let Self {
            records, next_run, ..
        } = self;
        for key in next_run.created.drain(..) {
            // The record leaves the arena while its location moves into the next state by value.
            // `SlotMap::detach` keeps its key, so the links and references that hold it stay valid.
            let Some(mut record) = records.detach(key) else {
                continue;
            };
            record.location = match record.location {
                LocationState::Reserved(reserved) => {
                    let hidden = Presence {
                        transform: Transform::IDENTITY,
                        alpha: 0.0,
                    };
                    LocationState::Hidden {
                        location: CreatedLocation::submit(
                            reserved,
                            LocationSpace::World.into(),
                            hidden,
                        ),
                        size: None,
                    }
                }
                existing @ (LocationState::Hidden { .. } | LocationState::Placed { .. }) => {
                    existing
                }
            };
            records.reattach(key, record);
        }
    }
}

impl RunScratch {
    /// Returns the measured sizes of the children of the item `key` names, in its child
    /// order.
    pub fn child_measurements(
        &mut self,
        records: &SlotMap<ItemKey, ItemRecord>,
        key: ItemKey,
    ) -> &[MeasuredLayout<3>] {
        self.measurements.clear();
        self.measurements.extend(
            record_in(records, key)
                .kind
                .children()
                .iter()
                .map(|&child| record_in(records, child).measured().expect(MEASURED)),
        );
        &self.measurements
    }

    /// Measures the item `key` names again. Returns whether its measured size changed.
    fn measure(&mut self, records: &mut SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> bool {
        self.child_measurements(records, key);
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
                PlaceStep::PlaceChildren(key) => {
                    resized |= self.place_children(records, key, animation, run);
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
        self.child_measurements(records, key);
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
        // An unchanged child ends the descent, unless its own rule or children changed.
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
/// location. Stamps the item and its owners when its size changed.
fn place_item(
    records: &mut SlotMap<ItemKey, ItemRecord>,
    key: ItemKey,
    parent: LocationParent,
    placement: Placement<Transform, 3>,
    animation: &mut RunAnimation,
    run: RunNumber,
) -> PlacedItem {
    let size = placement.rect.size;
    let presence = Presence::new(
        placement
            .transform
            .pivoted_at_origin(Size3::from(size).center()),
        placement.visible,
    );
    // The record leaves the arena while its location moves into the next state by value.
    // `SlotMap::detach` keeps its key, so the links and references that hold it stay valid.
    let mut record = records.detach(key).expect(LIVE_RECORD);
    // A size that shows the item is a first size, and a first size its control has not taken yet
    // stays one.
    let (last_size, first_size) = match &record.location {
        LocationState::Reserved(_) => (None, true),
        LocationState::Hidden { size, .. } => (*size, true),
        LocationState::Placed { size, .. } => (
            Some(*size),
            record.resize.is_some_and(|resize| resize.first_size),
        ),
    };
    let entry = record.entry;
    let (location, moved, follow) = match record.location {
        LocationState::Placed { mut location, .. } => {
            let moved = move_placed(&mut location, parent, presence, animation);
            (location, moved, None)
        }
        LocationState::Reserved(reserved) => {
            let (location, follow) = enter(entry, parent, presence, animation, |shown_at| {
                CreatedLocation::submit(reserved, parent, shown_at)
            });
            (location, true, follow)
        }
        LocationState::Hidden { mut location, .. } => {
            let (location, follow) = enter(entry, parent, presence, animation, |shown_at| {
                location.show_at_once(parent, shown_at);
                location
            });
            (location, true, follow)
        }
    };
    record.location = LocationState::Placed { location, size };
    let resized = last_size != Some(size);
    if resized {
        record.resize = Some(PendingResize { size, first_size });
    }
    records.reattach(key, record);

    if resized {
        stamp_owners(records, key, run);
    }
    let follow = follow.filter(|&leader| {
        let below = leader_is_below(records, key, leader);
        // A wrong leader at a first placement is the control's mistake. The leader of an item
        // shown again may have moved since, which is no mistake.
        if !below && last_size.is_none() {
            log::error!(
                "The leader of an `Entry::Following` is not placed below its follower at the \
                 follower's first placement, so the follower enters at once"
            );
        }
        below
    });
    PlacedItem {
        changed: moved || resized,
        resized,
        follow,
    }
}

/// Shows a location that no run places under `parent` at `presence`, the way `entry` says, with
/// `show` putting it where it starts. Returns the location and the leader to follow once the
/// item's subtree is placed.
fn enter(
    entry: Entry,
    parent: LocationParent,
    presence: Presence,
    animation: &mut RunAnimation,
    show: impl FnOnce(Presence) -> CreatedLocation,
) -> (CreatedLocation, Option<LayoutItemRef>) {
    let (origin, follow) = match (entry, animation.mode) {
        (Entry::From(origin), AnimationMode::Animate) => (Some(origin), None),
        (Entry::Following(leader), AnimationMode::Animate) => (None, Some(leader)),
        (Entry::AtOnce, _) | (_, AnimationMode::Snap) => (None, None),
    };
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
    (location, follow)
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
    records.contains_key(leader) && leader != follower && contains(records, follower, leader)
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

/// Returns whether the item `key` names and every arrangement above it are placed, so the
/// item's children may be placed. Nothing below a detached item is placed.
fn ancestors_are_placed(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> bool {
    let mut current = key;
    loop {
        let record = record_in(records, current);
        match (&record.location, record.link) {
            (LocationState::Reserved(_) | LocationState::Hidden { .. }, _) => return false,
            (LocationState::Placed { .. }, Link::Contained { parent }) => current = parent,
            (LocationState::Placed { .. }, Link::Anchored { .. }) => return true,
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
        let Link::Contained { parent } = record.link else {
            return;
        };
        if record_in(records, parent).resized_in_run == Some(run) {
            return;
        }
        current = parent;
    }
}

/// Counts the arrangements above the item `key` names.
fn depth_of(records: &SlotMap<ItemKey, ItemRecord>, key: ItemKey) -> NestingDepth {
    let mut depth = 0;
    let mut current = key;
    while let Link::Contained { parent } = record_in(records, current).link {
        depth += 1;
        current = parent;
    }
    NestingDepth(depth)
}

/// Allocates the timing of structural animations that start in the current animation cycle.
/// Allocating keeps the task's animation cycles running until they end.
fn allocate_timing(style: TransitionStyle) -> TransitionTiming {
    let AnimationAllocation::Animate(start_time) =
        task_context::allocate_animation_time(style.duration)
    else {
        panic!("The transaction's animation mode changed during a layout run");
    };
    TransitionTiming {
        start_time,
        duration: style.duration,
        interpolation: style.interpolation,
    }
}
