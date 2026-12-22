//! Structural animations (ADR 0050).
//!
//! While a location is animating or follows an animation, it resolves to its animation presence
//! in the space of its root. The scene's table of animation presences is the only place that
//! presence is kept, so the start of a later transition reads it there.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use massive_motion::{Animated, Instant, Interpolation};
use massive_scene::{
    Id, Location, LocationParent, LocationSpace, LocationTransition, Presence, RenderChange,
    Transform, TransitionKind, TransitionTiming, Visual,
};

use crate::Version;
use crate::scene::Scene;

/// Every location that is animating or follows an animation.
///
/// An entry exists only while its location is animating or following.
#[derive(Debug, Default)]
pub struct StructuralAnimations {
    locations: HashMap<Id<Location>, MovedBy>,
    /// Reusable buffer of locations whose entries end, collected while the entries are read,
    /// keeping the per-frame hot path allocation-free.
    ended: Vec<Id<Location>>,
}

impl StructuralAnimations {
    /// Starts applying one scene change batch to `scene` and these animations.
    pub fn update<'a>(&'a mut self, scene: &'a mut Scene) -> StructuralUpdate<'a> {
        StructuralUpdate {
            animations: self,
            scene,
            locations_changed: false,
            local_starts: Vec::new(),
            hidden_at_once: HashSet::new(),
        }
    }
}

/// Applies one scene change batch to the scene and the structural animations, and advances the
/// animations once the whole batch has arrived.
///
/// It is the batch's single writer to the scene. Every write goes through it, visuals included, so
/// it knows whether the batch changed a location.
#[derive(Debug)]
pub struct StructuralUpdate<'a> {
    animations: &'a mut StructuralAnimations,
    scene: &'a mut Scene,
    /// Whether the scene change batch wrote a location or its transform, which can change the target of an
    /// animation.
    locations_changed: bool,
    /// The start of each `AnimateFrom` transition, given relative to the location's parent.
    ///
    /// `advance` places it under the parent where the parent is shown, so that the order of
    /// changes within the scene change batch does not matter. If a parent is moved later in the
    /// same batch and the start were placed right away, the location would animate in from the
    /// parent's old position.
    local_starts: Vec<(Id<Location>, Presence)>,
    /// The locations this scene change batch hides at once. `advance` ends the animations below
    /// them, because an animated location stays visible whatever is above it.
    ///
    /// Alpha 0 alone does not tell them apart: a location moved under one that was hidden before
    /// still fades out.
    hidden_at_once: HashSet<Id<Location>>,
}

impl StructuralUpdate<'_> {
    pub fn apply_transform(&mut self, change: RenderChange<Transform>, version: Version) {
        self.locations_changed = true;
        self.scene.apply_transform(change, version);
    }

    pub fn apply_location(&mut self, change: RenderChange<Location>, version: Version) {
        self.locations_changed = true;
        if let RenderChange::Delete(id) = change {
            self.end_animation(id, version);
        }
        self.scene.apply_location(change, version);
    }

    pub fn apply_visual(&mut self, change: RenderChange<Visual>) {
        self.scene.apply_visual(change);
    }

    /// Write a location transition to the scene at `version` and start, retime, follow or end the
    /// location's animation.
    pub fn apply_transition(&mut self, transition: LocationTransition, version: Version) {
        self.locations_changed = true;
        let LocationTransition {
            id,
            location,
            transform,
            kind,
        } = transition;

        match kind {
            // An animation runs in the space of its root, so it cannot reach another space.
            TransitionKind::Animate(_) | TransitionKind::Follow { .. }
                if self.scene.root_space(id) != self.scene.root_space_of(location.parent) =>
            {
                self.end_animation(id, version);
                self.scene
                    .write_location_transition(id, location, transform, version);
            }
            TransitionKind::AtOnce => {
                if location.alpha() <= 0.0 {
                    self.hidden_at_once.insert(id);
                }
                self.end_animation(id, version);
                self.scene
                    .write_location_transition(id, location, transform, version);
            }
            TransitionKind::Animate(timing) => {
                let alpha_changes = self.scene.location_unwrapped(id).alpha() != location.alpha();
                match self.animations.locations.get_mut(&id) {
                    Some(MovedBy::OwnAnimation(animation)) => animation.retime(timing),
                    // Its new target reaches its leader's animation through the values written
                    // below.
                    Some(MovedBy::Leader(_)) if !alpha_changes => {}
                    // The leader's animation has no alpha for its follower, so a follower that
                    // fades needs an animation of its own.
                    Some(MovedBy::Leader(_)) | None => {
                        // The start is read before the write, because it is where the location is
                        // shown now.
                        let start = shown_presence(self.scene, id);
                        let animation = MovedBy::OwnAnimation(Animation::new(
                            start,
                            self.scene.root_space(id),
                            timing,
                        ));
                        self.insert(id, start, animation, version);
                    }
                }
                self.scene
                    .write_location_transition(id, location, transform, version);
            }
            TransitionKind::AnimateFrom { from_local, timing } => {
                // The parent may be written later in the scene changes. Until [`Self::advance`]
                // composes the start with the parent's values, the location stays where it is
                // shown now.
                let shown = shown_presence(self.scene, id);
                self.scene
                    .write_location_transition(id, location, transform, version);
                let local_start = Presence {
                    transform: from_local,
                    alpha: location.alpha(),
                };
                self.local_starts.push((id, local_start));
                let animation =
                    MovedBy::OwnAnimation(Animation::new(shown, self.scene.root_space(id), timing));
                self.insert(id, shown, animation, version);
            }
            TransitionKind::Follow { leader } => {
                // The leader may start animating or move below the location later in the scene
                // changes. Until [`Self::advance`] derives the follower's presence from it, the
                // follower stays where it is shown now.
                let shown = shown_presence(self.scene, id);
                self.scene
                    .write_location_transition(id, location, transform, version);
                self.insert(id, shown, MovedBy::Leader(leader), version);
            }
        }
    }

    /// Retarget, advance and end animations after the whole batch has arrived, and write the
    /// animation presences to the scene.
    ///
    /// `version` gives the version of every animation presence that changes.
    pub fn advance(mut self, animation_time: Instant, version: &mut impl FnMut() -> Version) {
        if self.locations_changed {
            self.start_at_local_starts();
        }
        self.step_animations(animation_time, version);
        self.end_settled(version);
        self.step_followers(version);
    }

    /// Start showing `id` at `presence`, moved by `moved_by` from now on.
    fn insert(
        &mut self,
        id: Id<Location>,
        presence: Presence,
        moved_by: MovedBy,
        version: Version,
    ) {
        self.animations.locations.insert(id, moved_by);
        self.scene
            .update_animated_presence(id, Some(presence), || version);
    }

    /// Ends the animation of `id`, if it has one, and shows the location at its own values.
    fn end_animation(&mut self, id: Id<Location>, version: Version) {
        if self.animations.locations.remove(&id).is_none() {
            return;
        }
        // The start of an ended `AnimateFrom` must not reach an animation that starts later in the
        // batch.
        self.local_starts.retain(|&(started, _)| started != id);
        self.scene.update_animated_presence(id, None, || version);
    }

    /// Moves the animation of each location in `local_starts` to its start, composed with the
    /// values the scene change batch left above the location.
    ///
    /// It reads only the scene, so an ancestor whose own start waits here contributes where it was
    /// shown at its own transition.
    fn start_at_local_starts(&mut self) {
        for (id, local_start) in self.local_starts.drain(..) {
            let Some(MovedBy::OwnAnimation(animation)) = self.animations.locations.get_mut(&id)
            else {
                continue;
            };
            let parent = self.scene.location_unwrapped(id).parent;
            animation.presence = Animated::new(shown_under(self.scene, parent, local_start));
        }
    }

    /// Retarget animations whose target inputs changed, then advance every animation to
    /// `animation_time`. End those below a location that was hidden at once, and those whose
    /// location moved to another space.
    fn step_animations(&mut self, animation_time: Instant, version: &mut impl FnMut() -> Version) {
        let StructuralAnimations { locations, ended } = &mut *self.animations;
        for (&id, moved_by) in locations {
            let MovedBy::OwnAnimation(animation) = moved_by else {
                continue;
            };
            // A transition counts as a changed location, so every pending start is consumed here.
            if self.locations_changed {
                match settled_target(self.scene, id, &self.hidden_at_once) {
                    Some((target, space)) if space == animation.space => {
                        animation.aim_at(animation_time, target);
                    }
                    Some(_) | None => {
                        ended.push(id);
                        continue;
                    }
                }
            }
            let presence = *animation.presence.proceed_with(animation_time);
            self.scene
                .update_animated_presence(id, Some(presence), &mut *version);
        }
        self.end_collected(version);
    }

    /// End every settled animation that has no animating ancestor.
    ///
    /// A child whose ancestor still animates stays animating so it does not jump from its target
    /// to the moving ancestor. Checking whether any ancestor still animates is independent of
    /// removal order, so no depth sort is needed.
    fn end_settled(&mut self, version: &mut impl FnMut() -> Version) {
        let StructuralAnimations { locations, ended } = &mut *self.animations;
        let scene = &*self.scene;
        let is_animating = |id: Id<Location>| {
            locations.get(&id).is_some_and(|moved_by| {
                matches!(moved_by, MovedBy::OwnAnimation(animation)
                    if animation.presence.is_animating())
            })
        };
        ended.extend(locations.iter().filter_map(|(&id, moved_by)| {
            let MovedBy::OwnAnimation(animation) = moved_by else {
                return None;
            };
            if animation.presence.is_animating() {
                return None;
            }
            // A follower moves with its leader's animation, so it counts as animating while that
            // animation does. The leader itself has settled here, so it never waits for its
            // follower.
            let has_animating_ancestor = scene.self_and_ancestors(id).skip(1).any(|ancestor| {
                match locations.get(&ancestor) {
                    Some(MovedBy::Leader(leader)) => is_animating(*leader),
                    _ => is_animating(ancestor),
                }
            });
            (!has_animating_ancestor).then_some(id)
        }));
        self.end_collected(version);
    }

    /// Moves every follower along with its leader's animation, and ends following for those
    /// whose leader's animation ended or that the leader left.
    ///
    /// Runs after the animations advanced and ended, so a follower shows the same instant as its
    /// leader and ends in the same frame.
    fn step_followers(&mut self, version: &mut impl FnMut() -> Version) {
        let StructuralAnimations { locations, ended } = &mut *self.animations;
        for (&id, moved_by) in locations.iter() {
            let MovedBy::Leader(leader) = *moved_by else {
                continue;
            };
            let leader_presence = match locations.get(&leader) {
                Some(MovedBy::OwnAnimation(animation)) => Some(*animation.presence.latest()),
                _ => None,
            };
            let presence =
                leader_presence.and_then(|leader_presence| {
                    let transform =
                        transform_from_leader(self.scene, id, leader, leader_presence.transform)?;
                    // The leader's animation carries the leader's alpha, so the follower composes
                    // its own with the animations above it.
                    let location = self.scene.location_unwrapped(id);
                    let local = self.scene.local_presence(location);
                    let alpha = composed_under(self.scene, location.parent, local, |ancestor| {
                        match locations.get(&ancestor)? {
                            MovedBy::OwnAnimation(animation) => Some(*animation.presence.latest()),
                            MovedBy::Leader(_) => None,
                        }
                    })
                    .alpha;
                    Some(Presence { transform, alpha })
                });
            match presence {
                Some(presence) => {
                    self.scene
                        .update_animated_presence(id, Some(presence), &mut *version);
                }
                None => ended.push(id),
            }
        }
        self.end_collected(version);
    }

    /// Remove the entries collected in `ended` and show their locations under their parents
    /// again.
    fn end_collected(&mut self, version: &mut impl FnMut() -> Version) {
        let StructuralAnimations { locations, ended } = &mut *self.animations;
        for id in ended.drain(..) {
            locations.remove(&id);
            self.scene.update_animated_presence(id, None, &mut *version);
        }
    }
}

/// What moves an animated location's presence.
#[derive(Debug)]
enum MovedBy {
    OwnAnimation(Animation),
    /// The animation of `leader`, a location below it. A follower has no motion of its own, so it
    /// cannot leave its leader through a different start, timing or interruption history.
    Leader(Id<Location>),
}

/// One location's animation.
#[derive(Debug)]
struct Animation {
    /// The location's presence in the space of its root.
    presence: Animated<Presence>,
    /// The space `presence` is in.
    space: LocationSpace,
    /// The duration of the latest location transition. A retarget that comes without a transition
    /// of its own, such as from a moving ancestor, animates with it.
    duration: Duration,
    /// The interpolation of the latest location transition, used like `duration`.
    interpolation: Interpolation,
    /// The start time of a transition received in the current scene change batch, consumed by the
    /// next [`Self::aim_at`]. `None` once consumed.
    pending_start: Option<Instant>,
}

impl Animation {
    fn new(start: Presence, space: LocationSpace, timing: TransitionTiming) -> Self {
        Self {
            presence: Animated::new(start),
            space,
            duration: timing.duration,
            interpolation: timing.interpolation,
            pending_start: Some(timing.start_time),
        }
    }

    /// Take the timing of a new transition for the animation's next retarget.
    ///
    /// The running animation keeps its path if the target stays unchanged. The start time is
    /// consumed on the next [`Self::aim_at`].
    fn retime(&mut self, timing: TransitionTiming) {
        self.duration = timing.duration;
        self.interpolation = timing.interpolation;
        self.pending_start = Some(timing.start_time);
    }

    /// Head for `target`, unless the animation already does.
    ///
    /// A new path starts at the start time of a transition received since the last call. A
    /// retarget without a transition of its own starts at `animation_time`, and it finishes only
    /// if its cause keeps the sending task's refresh cycles running for the animation's duration
    /// from then (ADR 0050).
    fn aim_at(&mut self, animation_time: Instant, target: Presence) {
        let start_time = self.pending_start.take().unwrap_or(animation_time);
        self.presence
            .animate_at(start_time, target, self.duration, self.interpolation);
    }
}

/// Returns where `id` is shown in the space of its root.
fn shown_presence(scene: &Scene, id: Id<Location>) -> Presence {
    if let Some(presence) = scene.animated_presence(id) {
        return presence;
    }
    let location = scene.location_unwrapped(id);
    shown_under(scene, location.parent, scene.local_presence(location))
}

/// Returns where a location at `local` under `parent` is shown in the space of its root.
///
/// An ancestor that is animating, or follows an animation, contributes its animation presence in
/// place of its own values and those above it.
fn shown_under(scene: &Scene, parent: LocationParent, local: Presence) -> Presence {
    composed_under(scene, parent, local, |ancestor| {
        scene.animated_presence(ancestor)
    })
}

/// Returns where `id` will be shown in the space of its root once every animation has ended, with
/// that space. Returns `None` when a location above it is in `hidden_at_once` and still hidden.
///
/// It is composed strictly from the values last written to the scene objects.
fn settled_target(
    scene: &Scene,
    id: Id<Location>,
    hidden_at_once: &HashSet<Id<Location>>,
) -> Option<(Presence, LocationSpace)> {
    let location = scene.location_unwrapped(id);
    let mut parent = location.parent;
    // The presence relative to `parent`, as the walk moves up.
    let mut in_parent = scene.local_presence(location);
    loop {
        match parent {
            LocationParent::Root(space) => return Some((in_parent, space)),
            LocationParent::Location(ancestor) => {
                let location = scene.location_unwrapped(ancestor);
                let local = scene.local_presence(location);
                if local.alpha <= 0.0 && hidden_at_once.contains(&ancestor) {
                    return None;
                }
                in_parent = local * in_parent;
                parent = location.parent;
            }
        }
    }
}

/// Composes `local` with the values of every location above it, up to its root.
///
/// The walk ends early at the first ancestor for which `ancestor_presence` gives a presence in
/// the space of the root, which then stands for that ancestor and everything above it.
fn composed_under(
    scene: &Scene,
    mut parent: LocationParent,
    local: Presence,
    ancestor_presence: impl Fn(Id<Location>) -> Option<Presence>,
) -> Presence {
    // The presence relative to `parent`, as the walk moves up.
    let mut in_parent = local;
    loop {
        match parent {
            LocationParent::Root(_) => return in_parent,
            LocationParent::Location(ancestor) => {
                if let Some(presence) = ancestor_presence(ancestor) {
                    return presence * in_parent;
                }
                let location = scene.location_unwrapped(ancestor);
                in_parent = scene.local_presence(location) * in_parent;
                parent = location.parent;
            }
        }
    }
}

/// Returns the transform at which `id` is shown so that `leader`, a location below it, appears at
/// `leader_transform` when the scene composes the local transforms between the two. `None` when
/// `leader` is not below `id`.
///
/// Those transforms are the values last written to the scene objects, which are the final ones, so
/// the follower is at its own place exactly when the leader reaches its target.
fn transform_from_leader(
    scene: &Scene,
    id: Id<Location>,
    leader: Id<Location>,
    leader_transform: Transform,
) -> Option<Transform> {
    let mut location = scene.location_unwrapped(leader);
    let mut leader_in_follower = scene.transform(location.transform);
    loop {
        match location.parent {
            LocationParent::Location(parent) if parent == id => break,
            LocationParent::Location(parent) => {
                location = scene.location_unwrapped(parent);
                leader_in_follower = scene.transform(location.transform) * leader_in_follower;
            }
            LocationParent::Root(_) => return None,
        }
    }
    Some(leader_transform * leader_in_follower.inverse())
}

#[cfg(test)]
mod tests {
    use std::mem;
    use std::sync::OnceLock;

    use massive_geometry::{Quaternion, Transform};
    use massive_motion::Ease;
    use massive_scene::{RenderChange, RenderObjectChange, RenderSceneChange, id_generator};

    use super::*;
    use crate::scene::SceneState;

    const DURATION: Duration = Duration::from_millis(500);
    const INTERPOLATION: Interpolation = Interpolation::CubicOut;

    const PARENT: u32 = 1;
    const CHILD: u32 = 2;
    const OTHER_PARENT: u32 = 3;
    const GRANDCHILD: u32 = 4;
    const SIBLING: u32 = 5;

    /// A child whose values stay the same does not animate with an animating parent. It composes
    /// with the parent's animation presence and follows it rigidly.
    #[test]
    fn a_child_moves_with_an_animating_parent() {
        let local = Transform::new((40.0, 30.0, 0.0), Quaternion::IDENTITY, 0.5);
        let mut animations = settled_pair(Transform::IDENTITY, local);
        let moved = Transform::new((500.0, -200.0, 80.0), Quaternion::from_rotation_y(1.2), 2.0);

        animations.animate(PARENT, moved, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 3);

        let parent = animations.animated(PARENT);
        assert!(!animations.is_animating(CHILD));
        assert_eq!(animations.shown(CHILD), parent * Presence::from(local));

        animations.commit(DURATION);
        assert_eq!(animations.world(PARENT).transform, moved);
        assert_eq!(animations.world(CHILD).transform, moved * local);
    }

    /// Changing a parent before re-parenting its child in the same scene change batch still starts
    /// the child from where it was shown before the scene change batch (ADR 0049).
    #[test]
    fn changing_the_parent_before_reparenting_keeps_the_childs_start() {
        let old_parent = Transform::from_xy(100.0, 0.0);
        let old_local = Transform::from_xy(10.0, 20.0);
        let mut animations = settled_pair(old_parent, old_local);
        let other_parent = Transform::new((300.0, 50.0, 0.0), Quaternion::IDENTITY, 0.5);
        animations.insert(OTHER_PARENT, None, other_parent);
        animations.commit(Duration::ZERO);

        animations.animate(PARENT, Transform::from_xy(999.0, 0.0), Duration::ZERO);
        animations.reparent(CHILD, OTHER_PARENT, Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_close(animations.animated(CHILD).transform, old_parent * old_local);
    }

    /// A grandchild whose animation finishes early stays animating until the animation of its
    /// grandparent above its resting parent ends, so it does not jump into the moving parent
    /// (ADR 0049).
    #[test]
    fn an_animation_waits_for_an_animating_grandparent_before_it_ends() {
        let child_local = Transform::from_xy(10.0, 0.0);
        let mut animations = settled_pair(Transform::IDENTITY, child_local);
        animations.insert(GRANDCHILD, Some(CHILD), Transform::from_xy(5.0, 0.0));
        animations.commit(Duration::ZERO);

        let gp_target = Transform::from_xy(100.0, 0.0);
        let gc_target = Transform::from_xy(50.0, 0.0);
        animations.animate(PARENT, gp_target, Duration::ZERO);
        animations.animate(GRANDCHILD, gc_target, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 2);

        // The grandparent moves on while the grandchild's target in world space stays the same,
        // so the grandchild's animation keeps its end time and the grandparent's ends later.
        let gp_target_2 = Transform::from_xy(200.0, 0.0);
        let gc_target_2 = Transform::from_xy(-50.0, 0.0);
        assert_eq!(
            gp_target * child_local * gc_target,
            gp_target_2 * child_local * gc_target_2
        );
        animations.animate(PARENT, gp_target_2, DURATION / 2);
        animations.animate(GRANDCHILD, gc_target_2, DURATION / 2);
        animations.commit(DURATION / 2);

        animations.commit(DURATION);
        assert!(animations.is_animating(PARENT));
        assert!(!animations.is_animating(CHILD));
        assert!(
            animations.is_animating(GRANDCHILD),
            "the grandchild must not return under a parent whose own parent still animates"
        );

        animations.commit(DURATION + DURATION / 2);
        assert_eq!(animations.world(PARENT).transform, gp_target_2);
        assert_eq!(
            animations.world(GRANDCHILD).transform,
            gp_target_2 * child_local * gc_target_2
        );
    }

    /// The transitions of one scene change batch apply in their order. `AtOnce` ends an animation
    /// that starts before it, and an animation that starts after it starts from its values.
    #[test]
    fn at_once_applies_in_the_order_of_the_batch() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.insert(OTHER_PARENT, None, Transform::IDENTITY);
        animations.commit(Duration::ZERO);

        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.show_at_once(CHILD, Transform::from_xy(80.0, 0.0).into());
        animations.show_at_once(OTHER_PARENT, Transform::from_xy(10.0, 0.0).into());
        animations.animate(OTHER_PARENT, Transform::from_xy(20.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_eq!(
            animations.world(CHILD).transform,
            Transform::from_xy(80.0, 0.0)
        );
        assert_close(
            animations.animated(OTHER_PARENT).transform,
            Transform::from_xy(10.0, 0.0),
        );
    }

    /// A location shown at once while it animates starts its next transition from there. An item
    /// shown again while it still fades out then animates in from where its entry says.
    #[test]
    fn a_transition_after_at_once_starts_where_the_location_was_shown_at_once() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let start = DURATION / 2;
        let hidden = Presence::new(Transform::IDENTITY, false);
        animations.animate(CHILD, hidden, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(start);

        let written = Presence::from(Transform::from_xy(-500.0, 0.0));
        let target = Transform::from_xy(20.0, 0.0);
        animations.show_at_once(CHILD, written);
        animations.animate(CHILD, target, start);
        animations.commit(start);
        assert_eq!(animations.animated(CHILD), written);

        animations.commit(start + DURATION);
        assert_eq!(animations.world(CHILD), Presence::from(target));
    }

    /// A transition also starts from there when a location above was shown at once.
    #[test]
    fn a_transition_below_a_location_shown_at_once_starts_under_its_new_place() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.animate(PARENT, Transform::from_xy(100.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        let start = DURATION / 2;
        animations.commit(start);

        animations.show_at_once(PARENT, Transform::from_xy(-500.0, 0.0).into());
        animations.animate(CHILD, Transform::from_xy(20.0, 0.0), start);
        animations.commit(start);

        assert_eq!(
            animations.animated(CHILD),
            Presence::from(Transform::from_xy(-500.0, 0.0))
        );
    }

    /// A write without a location transition leaves an animation running, toward the new value.
    #[test]
    fn a_write_without_a_transition_retargets_a_running_animation() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);

        animations.write_transform(CHILD, Transform::from_xy(80.0, 0.0));
        animations.commit(DURATION / 2);
        assert!(animations.is_animating(CHILD));

        animations.commit(DURATION / 2 + DURATION);
        assert_eq!(
            animations.world(CHILD).transform,
            Transform::from_xy(80.0, 0.0)
        );
    }

    /// Content re-parented into a location shown at once in the same scene change batch keeps
    /// animating from where it was shown.
    #[test]
    fn at_once_keeps_the_animations_below() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 10.0));
        animations.insert(OTHER_PARENT, None, Transform::IDENTITY);
        animations.commit(Duration::ZERO);

        animations.show_at_once(OTHER_PARENT, Transform::from_xy(300.0, 0.0).into());
        animations.reparent(CHILD, OTHER_PARENT, Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_eq!(
            animations.world(OTHER_PARENT).transform,
            Transform::from_xy(300.0, 0.0)
        );
        assert_close(
            animations.animated(CHILD).transform,
            Transform::from_xy(10.0, 10.0),
        );
    }

    /// `AtOnce` ends only its own location's animation. The animation
    /// below it retargets and keeps animating.
    #[test]
    fn at_once_ends_only_its_own_animation() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        animations.animate(PARENT, Transform::from_xy(100.0, 0.0), Duration::ZERO);
        animations.animate(CHILD, Transform::from_xy(20.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);

        animations.show_at_once(PARENT, Transform::from_xy(200.0, 0.0).into());
        animations.commit(DURATION / 4);

        assert_eq!(
            animations.world(PARENT).transform,
            Transform::from_xy(200.0, 0.0)
        );
        assert!(animations.is_animating(CHILD));
        animations.commit(DURATION + DURATION / 4);
        assert_eq!(
            animations.world(CHILD).transform,
            Transform::from_xy(220.0, 0.0)
        );
    }

    /// A parent that fades in while its child fades out starts and ends with the child invisible,
    /// and the child stays invisible in between. Composing the two fades instead would show the
    /// child at a quarter halfway.
    #[test]
    fn opposite_fades_of_parent_and_child_show_no_ghost() {
        let child_local = Transform::from_xy(10.0, 0.0);
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Presence::new(Transform::IDENTITY, false));
        animations.insert(CHILD, Some(PARENT), child_local);
        animations.commit(Duration::ZERO);

        animations.animate(
            PARENT,
            Presence::new(Transform::IDENTITY, true),
            Duration::ZERO,
        );
        animations.animate(CHILD, Presence::new(child_local, false), Duration::ZERO);
        animations.commit(Duration::ZERO);

        animations.commit(DURATION / 2);
        let parent_alpha = animations.animated(PARENT).alpha;
        assert!(0.0 < parent_alpha && parent_alpha < 1.0);
        assert_eq!(animations.shown(CHILD).alpha, 0.0);

        animations.commit(DURATION);
        assert_eq!(animations.world(PARENT).alpha, 1.0);
        assert_eq!(animations.world(CHILD).alpha, 0.0);
    }

    /// A child moved under a hidden parent fades out from the alpha it was shown with, instead of
    /// taking its new ancestors' alpha at once.
    #[test]
    fn a_reparented_child_fades_from_its_shown_alpha() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        animations.insert(
            OTHER_PARENT,
            None,
            Presence::new(Transform::from_xy(300.0, 0.0), false),
        );
        animations.commit(Duration::ZERO);

        animations.reparent(CHILD, OTHER_PARENT, Duration::ZERO);
        animations.commit(Duration::ZERO);
        assert_eq!(animations.animated(CHILD).alpha, 1.0);

        animations.commit(DURATION / 2);
        let mid = animations.animated(CHILD).alpha;
        assert!(0.0 < mid && mid < 1.0);

        animations.commit(DURATION);
        assert_eq!(
            animations.world(CHILD).alpha,
            0.0,
            "a child whose animation ended composes with its hidden parent"
        );
    }

    /// A location that follows a leader below it keeps its place relative to the leader
    /// at every step, also when the leader's animation is interrupted and blends, and it ends with
    /// the leader. A new group and the slot it wraps then cannot drift apart, whatever the slot did
    /// before.
    #[test]
    fn a_follower_moves_with_its_leader_through_interruptions() {
        const GROUP: u32 = 6;
        let group_local = Transform::new((40.0, 20.0, 0.0), Quaternion::IDENTITY, 0.5);
        let child_in_group = Transform::from_xy(10.0, 30.0);
        let moved_child_in_group = Transform::from_xy(60.0, 30.0);

        // The child is already animating when the group that holds it forms.
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(100.0, 0.0));
        animations.animate(CHILD, Transform::from_xy(300.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);

        animations.insert(GROUP, Some(PARENT), group_local);
        animations.transition(
            GROUP,
            TransitionKind::Follow {
                leader: animations.id(CHILD),
            },
        );
        animations.show_at_once(CHILD, child_in_group.into());
        animations.reparent(CHILD, GROUP, DURATION / 4);
        animations.commit(DURATION / 4);
        assert_close(
            animations.animated(GROUP).transform * child_in_group,
            animations.animated(CHILD).transform,
        );

        // A second interruption gives the child's animation three blended paths.
        animations.animate(CHILD, moved_child_in_group, DURATION / 2);
        animations.commit(DURATION / 2);
        animations.commit(DURATION * 3 / 4);
        assert_close(
            animations.animated(GROUP).transform * moved_child_in_group,
            animations.animated(CHILD).transform,
        );

        animations.commit(DURATION * 2);
        assert_eq!(animations.world(GROUP).transform, group_local);
        assert_eq!(
            animations.world(CHILD).transform,
            group_local * moved_child_in_group
        );
    }

    /// `AnimateFrom` starts at the alpha of the location's new presence, so an instance opened into
    /// a collapsed visor does not fade out from opaque.
    #[test]
    fn animate_from_starts_at_the_alpha_of_the_new_presence() {
        let child_local = Transform::from_xy(10.0, 0.0);
        let mut animations = settled_pair(Transform::IDENTITY, child_local);
        let from_local = Transform::from_xy(-100.0, 0.0);

        animations.insert(
            GRANDCHILD,
            Some(CHILD),
            Presence::new(Transform::from_xy(5.0, 0.0), false),
        );
        animations.transition(
            GRANDCHILD,
            TransitionKind::AnimateFrom {
                from_local,
                timing: timing(Duration::ZERO),
            },
        );
        animations.commit(Duration::ZERO);

        let grandchild = animations.animated(GRANDCHILD);
        assert_eq!(grandchild.alpha, 0.0);
        assert_close(grandchild.transform, child_local * from_local);
    }

    /// `AnimateFrom` starts at `from_local` under the parent's values of the whole scene change
    /// batch, so a parent written after its child's transition, such as a parent placed later in
    /// the same transaction, does not leave the child starting from the parent's old place.
    #[test]
    fn animate_from_starts_under_a_parent_written_later_in_the_batch() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        animations.insert(GRANDCHILD, Some(CHILD), Transform::from_xy(5.0, 0.0));
        animations.commit(Duration::ZERO);
        let from_local = Transform::from_xy(-100.0, 0.0);
        let moved_child = Transform::from_xy(300.0, 50.0);

        animations.transition(
            GRANDCHILD,
            TransitionKind::AnimateFrom {
                from_local,
                timing: timing(Duration::ZERO),
            },
        );
        animations.show_at_once(CHILD, moved_child.into());
        animations.commit(Duration::ZERO);

        assert_close(
            animations.animated(GRANDCHILD).transform,
            moved_child * from_local,
        );
    }

    /// The start of an `AnimateFrom` is computed after the scene change batch, so a location that
    /// the same batch deletes after its transition must leave no animation behind.
    #[test]
    fn animate_from_of_a_location_deleted_in_the_batch_leaves_no_animation() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let child = animations.id(CHILD);

        animations.transition(
            CHILD,
            TransitionKind::AnimateFrom {
                from_local: Transform::from_xy(-100.0, 0.0),
                timing: timing(Duration::ZERO),
            },
        );
        animations.remove(CHILD);
        animations.commit(Duration::ZERO);

        assert!(animations.state.scene().animated_presence(child).is_none());
    }

    /// A location that ends while animating takes its animation along, so the id's next location
    /// does not show the old animation's presence.
    #[test]
    fn an_animation_ends_with_its_location() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        let child = animations.id(CHILD);

        animations.remove(CHILD);
        animations.commit(DURATION / 2);

        assert!(animations.state.scene().animated_presence(child).is_none());
    }

    /// An interpolation that overshoots does not carry the resolved alpha out of `[0, 1]`.
    #[test]
    fn an_overshooting_fade_resolves_to_a_valid_alpha() {
        const OVERSHOOTING: Interpolation = Interpolation::BackOut;
        let t = 0.7;
        assert!(Ease::interpolate(t, OVERSHOOTING) > 1.0);
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Presence::new(Transform::IDENTITY, false));
        animations.commit(Duration::ZERO);

        animations.set_values(PARENT, Presence::new(Transform::IDENTITY, true));
        animations.transition(
            PARENT,
            TransitionKind::Animate(TransitionTiming {
                interpolation: OVERSHOOTING,
                ..timing(Duration::ZERO)
            }),
        );
        animations.commit(Duration::ZERO);
        animations.commit(DURATION.mul_f64(t));

        assert_eq!(animations.animated(PARENT).alpha, 1.0);
    }

    /// A location below a follower keeps animating after its own animation settled while the
    /// follower's leader still animates, because the follower moves with its leader.
    #[test]
    fn an_animation_waits_for_the_leader_of_a_following_ancestor() {
        const GROUP: u32 = 6;
        let sibling_target = Transform::from_xy(70.0, 0.0);
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Transform::IDENTITY);
        animations.insert(GROUP, Some(PARENT), Transform::from_xy(40.0, 0.0));
        animations.insert(CHILD, Some(GROUP), Transform::from_xy(10.0, 0.0));
        animations.insert(SIBLING, Some(GROUP), Transform::from_xy(20.0, 0.0));
        animations.commit(Duration::ZERO);

        animations.animate(SIBLING, sibling_target, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), DURATION / 2);
        animations.transition(
            GROUP,
            TransitionKind::Follow {
                leader: animations.id(CHILD),
            },
        );
        animations.commit(DURATION / 2);

        animations.commit(DURATION);
        assert!(animations.is_animating(CHILD));
        assert!(
            animations.is_animating(SIBLING),
            "the sibling must not return under a group that moves with its leader"
        );

        animations.commit(DURATION * 2);
        assert_eq!(
            animations.world(SIBLING).transform,
            Transform::from_xy(40.0, 0.0) * sibling_target
        );
    }

    /// Following ends with the leader's animation, also when `AtOnce` ends
    /// that animation early, and when the leader moves out from below the follower.
    #[test]
    fn following_ends_when_the_leader_stops_or_leaves() {
        let mut animations = group_following_child();
        animations.show_at_once(CHILD, Transform::from_xy(60.0, 0.0).into());
        animations.commit(DURATION / 2);
        assert_eq!(
            animations.world(FOLLOWING_GROUP).transform,
            Transform::from_xy(40.0, 0.0)
        );

        let mut animations = group_following_child();
        animations.reparent(CHILD, OTHER_PARENT, DURATION / 2);
        animations.commit(DURATION / 2);
        assert!(animations.is_animating(CHILD));
        assert_eq!(
            animations.world(FOLLOWING_GROUP).transform,
            Transform::from_xy(40.0, 0.0)
        );
    }

    /// A follower that turns invisible, such as an exiting control, fades from where it is shown.
    /// Its leader's animation has no alpha for it, so staying a follower would hide it at once.
    #[test]
    fn a_follower_that_turns_invisible_fades_from_where_it_is_shown() {
        let mut animations = group_following_child();
        let shown = animations.animated(FOLLOWING_GROUP);
        let start = DURATION / 4;

        let hidden = Presence::new(Transform::from_xy(40.0, 0.0), false);
        animations.animate(FOLLOWING_GROUP, hidden, start);
        animations.commit(start);
        assert_eq!(animations.animated(FOLLOWING_GROUP), shown);

        animations.commit(start + DURATION / 2);
        let alpha = animations.animated(FOLLOWING_GROUP).alpha;
        assert!(0.0 < alpha && alpha < 1.0);

        animations.commit(start + DURATION);
        assert_eq!(animations.world(FOLLOWING_GROUP), hidden);
    }

    /// A follower fades with a location above it, although its place comes from its leader.
    #[test]
    fn a_follower_fades_with_an_ancestor() {
        let mut animations = group_following_child();
        let start = DURATION / 4;

        animations.animate(PARENT, Presence::new(Transform::IDENTITY, false), start);
        animations.commit(start);
        assert_eq!(animations.animated(FOLLOWING_GROUP).alpha, 1.0);

        animations.commit(start + DURATION / 4);
        let parent_alpha = animations.animated(PARENT).alpha;
        assert!(0.0 < parent_alpha && parent_alpha < 1.0);
        assert_eq!(animations.animated(FOLLOWING_GROUP).alpha, parent_alpha);
    }

    /// A layout run lets a location follow its leader before it creates the leader.
    #[test]
    fn a_follower_moves_with_a_leader_created_later_in_the_batch() {
        const GROUP: u32 = 6;
        let child_in_group = Transform::from_xy(10.0, 30.0);
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Transform::from_xy(5.0, 0.0));
        animations.insert(GROUP, Some(PARENT), Transform::from_xy(40.0, 20.0));
        let mut changes = mem::take(&mut animations.pending);
        animations.insert(CHILD, Some(GROUP), Transform::from_xy(-500.0, 0.0));
        let child_created = mem::take(&mut animations.pending);
        animations.transition(
            GROUP,
            TransitionKind::Follow {
                leader: animations.id(CHILD),
            },
        );
        changes.append(&mut animations.pending);
        changes.extend(child_created);
        animations.pending = changes;
        animations.animate(CHILD, child_in_group, Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_close(
            animations.animated(CHILD).transform,
            Transform::from_xy(-455.0, 20.0),
        );
        animations.commit(DURATION / 4);
        assert_close(
            animations.animated(GROUP).transform * child_in_group,
            animations.animated(CHILD).transform,
        );
    }

    /// An animated location is shown at its own presence, so it would stay on screen and fade out
    /// on its own while everything around it is gone.
    #[test]
    fn hiding_a_location_at_once_hides_what_animates_below_it() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.insert(GRANDCHILD, Some(CHILD), Transform::IDENTITY);
        animations.commit(Duration::ZERO);
        let target = Transform::from_xy(100.0, 0.0);
        animations.animate(GRANDCHILD, target, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);

        animations.show_at_once(PARENT, Presence::new(Transform::IDENTITY, false));
        animations.commit(DURATION / 4);

        assert_eq!(animations.world(GRANDCHILD).alpha, 0.0);

        animations.show_at_once(PARENT, Presence::new(Transform::IDENTITY, true));
        animations.commit(DURATION / 2);
        assert_eq!(animations.world(GRANDCHILD), target.into());
    }

    /// A presence in one space means nothing in another, so neither the moved location nor what is
    /// below it can animate across.
    #[test]
    fn a_move_to_another_space_ends_the_animations_of_the_location_and_below_it() {
        let child_target = Transform::from_xy(100.0, 0.0);
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.animate(PARENT, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.animate(CHILD, child_target, Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);

        let moved = Transform::from_xy(7.0, 0.0);
        animations.move_to_space(PARENT, LocationSpace::Camera);
        animations.animate(PARENT, moved, DURATION / 4);
        animations.commit(DURATION / 4);

        assert_eq!(animations.world(PARENT).transform, moved);
        assert_eq!(animations.world(CHILD).transform, moved * child_target);
    }

    /// A [`SceneState`] driven with location transitions and frames, its locations named by
    /// numbers.
    #[derive(Default)]
    struct Animations {
        state: SceneState,
        locations: HashMap<u32, TestLocation>,
        pending: Vec<RenderSceneChange>,
    }

    /// A location's ids and the values last sent for it.
    struct TestLocation {
        id: Id<Location>,
        location: Location,
        transform: Transform,
    }

    impl Animations {
        /// Insert a location below the location `parent`, or below the world root without one.
        fn insert(&mut self, key: u32, parent: Option<u32>, presence: impl Into<Presence>) {
            let parent = match parent {
                Some(parent) => LocationParent::Location(self.id(parent)),
                None => LocationSpace::World.into(),
            };
            let presence = presence.into();
            let id = id_generator::acquire::<Location>();
            let transform_id = id_generator::acquire::<Transform>();
            let location = Location::new(parent, transform_id).with_alpha(presence.alpha);
            self.pending.push(object(RenderChange::Create(
                transform_id,
                presence.transform,
            )));
            self.pending
                .push(object(RenderChange::Create(id, location)));
            self.locations.insert(
                key,
                TestLocation {
                    id,
                    location,
                    transform: presence.transform,
                },
            );
        }

        fn id(&self, key: u32) -> Id<Location> {
            self.locations[&key].id
        }

        /// Shows a location at `presence` at once.
        fn show_at_once(&mut self, key: u32, presence: Presence) {
            self.set_values(key, presence);
            self.transition(key, TransitionKind::AtOnce);
        }

        /// Writes a location's transform without a location transition.
        fn write_transform(&mut self, key: u32, transform: Transform) {
            let entry = self.locations.get_mut(&key).unwrap();
            entry.transform = transform;
            self.pending.push(object(RenderChange::Update(
                entry.location.transform,
                transform,
            )));
        }

        fn animate(&mut self, key: u32, presence: impl Into<Presence>, start: Duration) {
            self.set_values(key, presence.into());
            self.transition(key, TransitionKind::Animate(timing(start)));
        }

        fn reparent(&mut self, key: u32, parent: u32, start: Duration) {
            let parent = self.id(parent);
            let entry = self.locations.get_mut(&key).unwrap();
            entry.location = entry.location.relative_to(parent);
            self.transition(key, TransitionKind::Animate(timing(start)));
        }

        /// Places a location under the root of `space` with its next transition.
        fn move_to_space(&mut self, key: u32, space: LocationSpace) {
            let entry = self.locations.get_mut(&key).unwrap();
            entry.location = entry.location.relative_to(space);
        }

        fn remove(&mut self, key: u32) {
            let entry = self.locations.remove(&key).unwrap();
            self.pending.push(object(RenderChange::Delete(entry.id)));
            self.pending
                .push(object(RenderChange::Delete(entry.location.transform)));
        }

        /// Send the location's latest values with `transition`.
        fn transition(&mut self, key: u32, kind: TransitionKind) {
            let entry = &self.locations[&key];
            self.pending
                .push(RenderSceneChange::LocationTransition(LocationTransition {
                    id: entry.id,
                    location: entry.location,
                    transform: entry.transform,
                    kind,
                }));
        }

        fn set_values(&mut self, key: u32, presence: Presence) -> &TestLocation {
            let entry = self.locations.get_mut(&key).unwrap();
            entry.location = entry.location.with_alpha(presence.alpha);
            entry.transform = presence.transform;
            entry
        }

        /// Apply the pending changes in a frame at `offset` from the start.
        fn commit(&mut self, offset: Duration) {
            self.state
                .apply_changes(mem::take(&mut self.pending), start() + offset);
            let location_ids: Vec<_> = self.locations.values().map(|entry| entry.id).collect();
            self.state.resolve_locations(location_ids.into_iter());
        }

        fn is_animating(&self, key: u32) -> bool {
            self.state.scene().animated_presence(self.id(key)).is_some()
        }

        /// Where the location is shown, in the space of its root.
        fn shown(&self, key: u32) -> Presence {
            self.state.locations().get_resolved(self.id(key)).presence
        }

        /// The animation presence of an animating location.
        fn animated(&self, key: u32) -> Presence {
            assert!(self.is_animating(key), "location {key} is not animating");
            self.shown(key)
        }

        /// The resolved world presence of a location that is not animating.
        fn world(&self, key: u32) -> Presence {
            assert!(!self.is_animating(key), "location {key} is animating");
            self.shown(key)
        }
    }

    /// A parent and its child, both shown at their values and not animating.
    fn settled_pair(parent: Transform, child: Transform) -> Animations {
        let mut animations = Animations::default();
        animations.insert(PARENT, None, parent);
        animations.insert(CHILD, Some(PARENT), child);
        animations.commit(Duration::ZERO);
        animations
    }

    const FOLLOWING_GROUP: u32 = 6;

    /// A group that follows its animating child, a quarter into the child's animation.
    fn group_following_child() -> Animations {
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Transform::IDENTITY);
        animations.insert(OTHER_PARENT, None, Transform::from_xy(500.0, 0.0));
        animations.insert(FOLLOWING_GROUP, Some(PARENT), Transform::from_xy(40.0, 0.0));
        animations.insert(CHILD, Some(FOLLOWING_GROUP), Transform::from_xy(10.0, 0.0));
        animations.commit(Duration::ZERO);
        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.transition(
            FOLLOWING_GROUP,
            TransitionKind::Follow {
                leader: animations.id(CHILD),
            },
        );
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);
        assert!(animations.is_animating(FOLLOWING_GROUP));
        animations
    }

    fn object(change: impl Into<RenderObjectChange>) -> RenderSceneChange {
        RenderSceneChange::Object(change.into())
    }

    fn timing(start: Duration) -> TransitionTiming {
        TransitionTiming {
            start_time: self::start() + start,
            duration: DURATION,
            interpolation: INTERPOLATION,
        }
    }

    fn assert_close(actual: Transform, expected: Transform) {
        assert!(
            actual.to_matrix4().abs_diff_eq(expected.to_matrix4(), 1e-9),
            "{actual:?} is not close to {expected:?}"
        );
    }

    /// One start instant shared by all tests, so that offsets from it compare.
    fn start() -> Instant {
        static START: OnceLock<Instant> = OnceLock::new();
        *START.get_or_init(Instant::now)
    }
}
