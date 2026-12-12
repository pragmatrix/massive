//! Structural animations (ADR 0050).
//!
//! While a location is animating or follows an animation, it resolves to its animation presence
//! in `LocationSpace::Camera`. The scene's table of animation presences is the only place that
//! presence is kept, so the start of a later transition reads it there.

use std::collections::HashMap;
use std::time::Duration;

use massive_geometry::Transform;
use massive_motion::{Animated, Instant, Interpolation};
use massive_scene::{
    Id, Location, LocationParent, LocationSpace, LocationTransition, Presence, TransitionKind,
    TransitionTiming,
};

use crate::scene::Scene;
use crate::{CameraUpdate, Version};

/// Every location that is animating or follows an animation.
///
/// An entry exists only while its location is animating or following.
#[derive(Debug, Default)]
pub struct StructuralAnimations {
    locations: HashMap<Id<Location>, AnimatedLocation>,
    /// The camera target view of the previous [`Self::advance`]. When unchanged and the scene had
    /// no writes, existing animations keep their targets without re-walking the scene tree.
    previous_camera_target_view: Transform,
    /// Reusable buffer of locations whose entries end, collected while the entries are read,
    /// keeping the per-frame hot path allocation-free.
    ended: Vec<Id<Location>>,
}

impl StructuralAnimations {
    /// Write a location transition to the scene at `version` and start, retime, follow or end the
    /// location's animation.
    ///
    /// The renderer calls it in the order of the scene changes, with a version of its own, so a
    /// write without a transition that comes later gets a later version. `camera_view` is the
    /// camera view of the frame being built.
    pub fn apply_transition(
        &mut self,
        scene: &mut Scene,
        transition: LocationTransition,
        version: Version,
        camera_view: Transform,
    ) {
        let LocationTransition {
            id,
            location,
            transform,
            kind,
        } = transition;

        match kind {
            TransitionKind::Animate(timing) => {
                match self.locations.get_mut(&id) {
                    Some(animated) => {
                        animated.transitioned_at = version;
                        // A follower has no animation to retime. Its new target reaches its
                        // leader's animation through the values written below.
                        if let MovedBy::OwnAnimation(animation) = &mut animated.moved_by {
                            animation.retime(timing);
                        }
                    }
                    None => {
                        // The start is read before the write, because it is where the location is
                        // shown now.
                        let start = shown_presence(scene, id, camera_view);
                        let animation = MovedBy::OwnAnimation(Animation::new(start, timing));
                        self.insert(scene, id, start, animation, version);
                    }
                }
                scene.write_location_transition(id, location, transform, version);
            }
            TransitionKind::AnimateFrom { from_local, timing } => {
                scene.write_location_transition(id, location, transform, version);
                let local = Presence {
                    transform: from_local,
                    alpha: location.alpha(),
                };
                let start = shown_under(scene, location.parent, local, camera_view);
                let animation = MovedBy::OwnAnimation(Animation::new(start, timing));
                self.insert(scene, id, start, animation, version);
            }
            TransitionKind::Follow { leader } => {
                // The leader may start animating or move below the location later in the scene
                // changes. Until [`Self::advance`] derives the follower's presence from it, the
                // follower stays where it is shown now.
                let shown = shown_presence(scene, id, camera_view);
                scene.write_location_transition(id, location, transform, version);
                self.insert(scene, id, shown, MovedBy::Leader(leader), version);
            }
            TransitionKind::SnapSubtree => {
                scene.write_location_transition(id, location, transform, version);
                self.end_subtree(scene, id, &mut || version);
            }
        }
    }

    /// Start showing `id` at `presence`, moved by `moved_by` from now on.
    fn insert(
        &mut self,
        scene: &mut Scene,
        id: Id<Location>,
        presence: Presence,
        moved_by: MovedBy,
        transitioned_at: Version,
    ) {
        self.locations.insert(
            id,
            AnimatedLocation {
                moved_by,
                transitioned_at,
            },
        );
        scene.update_animated_presence(id, Some(presence), || transitioned_at);
    }

    /// End the animation of `root` and of every location below it, and stop them from following.
    fn end_subtree(
        &mut self,
        scene: &mut Scene,
        root: Id<Location>,
        version: &mut impl FnMut() -> Version,
    ) {
        self.ended
            .extend(self.locations.keys().copied().filter(|&id| {
                scene
                    .self_and_ancestors(id)
                    .any(|ancestor| ancestor == root)
            }));
        self.end_collected(scene, version);
    }

    /// Retarget, advance and end animations after the scene applied a scene change batch, and
    /// write the animation presences to the scene.
    ///
    /// `locations_changed` tells whether the scene change batch changed a location or its
    /// transform. `version` gives the version of every animation presence that changes.
    pub fn advance(
        &mut self,
        scene: &mut Scene,
        locations_changed: bool,
        animation_time: Instant,
        camera: CameraUpdate,
        version: &mut impl FnMut() -> Version,
    ) {
        if locations_changed {
            self.end_overwritten(scene, version);
        }
        self.step_animations(
            scene,
            locations_changed,
            animation_time,
            camera.target_view,
            version,
        );
        if camera.is_settled() {
            self.end_settled(scene, version);
        }
        self.step_followers(scene, version);

        self.previous_camera_target_view = camera.target_view;
    }

    /// End the animations whose location was deleted, or written without a transition after its
    /// latest transition. A follower stops following by the same rule.
    fn end_overwritten(&mut self, scene: &mut Scene, version: &mut impl FnMut() -> Version) {
        self.ended
            .extend(self.locations.iter().filter_map(|(&id, animated)| {
                let overwritten = scene
                    .location_written_at(id)
                    .is_none_or(|written_at| written_at > animated.transitioned_at);
                overwritten.then_some(id)
            }));
        self.end_collected(scene, version);
    }

    /// Retarget animations whose target inputs changed, then advance every animation to
    /// `animation_time`.
    fn step_animations(
        &mut self,
        scene: &mut Scene,
        locations_changed: bool,
        animation_time: Instant,
        camera_target_view: Transform,
        version: &mut impl FnMut() -> Version,
    ) {
        // A transition counts as a changed location, so every pending start is consumed here.
        let targets_dirty =
            locations_changed || camera_target_view != self.previous_camera_target_view;
        for (&id, animated) in &mut self.locations {
            let MovedBy::OwnAnimation(animation) = &mut animated.moved_by else {
                continue;
            };
            if targets_dirty {
                let target = settled_target_presence(scene, id, camera_target_view);
                animation.aim_at(animation_time, target);
            }
            let presence = *animation.presence.proceed_with(animation_time);
            scene.update_animated_presence(id, Some(presence), &mut *version);
        }
    }

    /// End every settled animation that has no animating ancestor.
    ///
    /// A child whose ancestor still animates stays animating so it does not jump from its
    /// camera-space target to the moving ancestor. Checking whether any ancestor still animates is
    /// independent of removal order, so no depth sort is needed.
    fn end_settled(&mut self, scene: &mut Scene, version: &mut impl FnMut() -> Version) {
        let locations = &self.locations;
        let is_animating = |id: Id<Location>| {
            locations.get(&id).is_some_and(|animated| {
                matches!(&animated.moved_by, MovedBy::OwnAnimation(animation)
                    if animation.presence.is_animating())
            })
        };
        self.ended
            .extend(locations.iter().filter_map(|(&id, animated)| {
                let MovedBy::OwnAnimation(animation) = &animated.moved_by else {
                    return None;
                };
                if animation.presence.is_animating() {
                    return None;
                }
                // A follower moves with its leader's animation, so it counts as animating while
                // that animation does. The leader itself has settled here, so it never waits for
                // its follower.
                let has_animating_ancestor = scene.self_and_ancestors(id).skip(1).any(|ancestor| {
                    match locations.get(&ancestor).map(|animated| &animated.moved_by) {
                        Some(MovedBy::Leader(leader)) => is_animating(*leader),
                        _ => is_animating(ancestor),
                    }
                });
                (!has_animating_ancestor).then_some(id)
            }));
        self.end_collected(scene, version);
    }

    /// Moves every follower along with its leader's animation, and ends following for those
    /// whose leader's animation ended or that the leader left.
    ///
    /// Runs after the animations advanced and ended, so a follower shows the same instant as its
    /// leader and ends in the same frame.
    fn step_followers(&mut self, scene: &mut Scene, version: &mut impl FnMut() -> Version) {
        for (&id, animated) in &self.locations {
            let MovedBy::Leader(leader) = animated.moved_by else {
                continue;
            };
            let leader_presence = match self.locations.get(&leader).map(|led| &led.moved_by) {
                Some(MovedBy::OwnAnimation(animation)) => Some(*animation.presence.latest()),
                _ => None,
            };
            match leader_presence
                .and_then(|presence| presence_from_leader(scene, id, leader, presence))
            {
                Some(presence) => {
                    scene.update_animated_presence(id, Some(presence), &mut *version);
                }
                None => self.ended.push(id),
            }
        }
        self.end_collected(scene, version);
    }

    /// Remove the entries collected in `ended` and show their locations under their parents
    /// again.
    fn end_collected(&mut self, scene: &mut Scene, version: &mut impl FnMut() -> Version) {
        for id in self.ended.drain(..) {
            self.locations.remove(&id);
            scene.update_animated_presence(id, None, &mut *version);
        }
    }
}

/// A location that is animating or follows an animation.
#[derive(Debug)]
struct AnimatedLocation {
    moved_by: MovedBy,
    /// The version of the latest location transition. A later write ends the entry.
    transitioned_at: Version,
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
    /// The location's presence in camera space.
    presence: Animated<Presence>,
    /// The duration of the latest location transition. A retarget that comes without a transition
    /// of its own, such as from a moving ancestor or a new camera target, animates with it.
    duration: Duration,
    /// The interpolation of the latest location transition, used like `duration`.
    interpolation: Interpolation,
    /// The start time of a transition received in the current scene change batch, consumed by the
    /// next [`Self::aim_at`]. `None` once consumed.
    pending_start: Option<Instant>,
}

impl Animation {
    fn new(start: Presence, timing: TransitionTiming) -> Self {
        Self {
            presence: Animated::new(start),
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
        if *self.presence.target() != target {
            self.presence
                .animate_at(start_time, target, self.duration, self.interpolation);
        }
    }
}

/// Where `id` is shown in camera space with the camera at `view`.
fn shown_presence(scene: &Scene, id: Id<Location>, view: Transform) -> Presence {
    if let Some(presence) = scene.animated_presence(id) {
        return presence;
    }
    let location = scene.location_unwrapped(id);
    shown_under(scene, location.parent, scene.local_presence(location), view)
}

/// Where a location at `local` under `parent` is shown in camera space with the camera at `view`.
///
/// An ancestor that is animating, or follows an animation, contributes its animation presence in
/// place of its own values and those above it.
fn shown_under(
    scene: &Scene,
    parent: LocationParent,
    local: Presence,
    view: Transform,
) -> Presence {
    composed_under(scene, parent, local, view, |ancestor| {
        scene.animated_presence(ancestor)
    })
}

/// Where `id` will be shown in camera space once every animation has ended and the camera has
/// reached `target_view`, composed strictly from the values last written to the scene objects.
fn settled_target_presence(scene: &Scene, id: Id<Location>, target_view: Transform) -> Presence {
    let location = scene.location_unwrapped(id);
    composed_under(
        scene,
        location.parent,
        scene.local_presence(location),
        target_view,
        |_| None,
    )
}

/// Composes `local` with the values of every location above it and views the result with
/// `view` if the root is in world space.
///
/// The walk ends early at the first ancestor for which `ancestor_presence` gives a presence in
/// camera space, which then stands for that ancestor and everything above it.
fn composed_under(
    scene: &Scene,
    mut parent: LocationParent,
    local: Presence,
    view: Transform,
    ancestor_presence: impl Fn(Id<Location>) -> Option<Presence>,
) -> Presence {
    // The presence relative to `parent`, as the walk moves up.
    let mut in_parent = local;
    loop {
        match parent {
            LocationParent::Root(LocationSpace::World) => return Presence::from(view) * in_parent,
            LocationParent::Root(LocationSpace::Camera) => return in_parent,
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

/// Where `id` is shown so that `leader`, a location below it, appears at `leader_presence` when
/// the scene composes the local transforms between the two. `None` when `leader` is not below `id`.
///
/// Those transforms are the values last written to the scene objects, which are the final ones, so
/// the follower shows its own presence exactly when the leader reaches its target.
///
/// The alpha is the follower's settled one, its own times those of its ancestors, because the
/// leader's animation carries the leader's alpha.
fn presence_from_leader(
    scene: &Scene,
    id: Id<Location>,
    leader: Id<Location>,
    leader_presence: Presence,
) -> Option<Presence> {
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
    Some(Presence {
        transform: leader_presence.transform * leader_in_follower.inverse(),
        alpha: scene
            .self_and_ancestors(id)
            .map(|id| scene.location_unwrapped(id).alpha())
            .product(),
    })
}

#[cfg(test)]
mod tests {
    use std::mem;
    use std::sync::OnceLock;

    use massive_geometry::Quaternion;
    use massive_motion::{Ease, interpolate};
    use massive_scene::{RenderChange, RenderSceneChange, id_generator};

    use super::*;
    use crate::scene::SceneState;

    const DURATION: Duration = Duration::from_millis(500);
    const INTERPOLATION: Interpolation = Interpolation::CubicOut;

    const PARENT: u32 = 1;
    const CHILD: u32 = 2;
    const OTHER_PARENT: u32 = 3;
    const GRANDCHILD: u32 = 4;
    const SIBLING: u32 = 5;

    /// Freezing the camera mid-move stops locations that are not animating at once, while an
    /// animation retargets smoothly toward the frozen view without snapping (ADR 0049).
    #[test]
    fn freezing_the_camera_retargets_animations_without_snapping() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        animations.insert(OTHER_PARENT, None, Transform::from_xy(500.0, 0.0));
        animations.commit(Duration::ZERO);
        let camera_target = Transform::new((-300.0, 0.0, 0.0), Quaternion::IDENTITY, 0.5);
        let child_target = Transform::from_xy(200.0, 0.0);

        animations.camera_target = camera_target;
        animations.animate(CHILD, child_target, Duration::ZERO);
        animations.commit(Duration::ZERO);
        let frozen_camera = Transform::new((-150.0, 0.0, 0.0), Quaternion::IDENTITY, 0.75);
        animations.camera_view = frozen_camera;
        animations.commit(DURATION / 2);
        let child_at_freeze = animations.shown(CHILD);

        animations.camera_target = frozen_camera;
        animations.commit(DURATION / 2);
        animations.commit(DURATION * 3 / 4);

        assert_eq!(
            animations.world(OTHER_PARENT).transform,
            Transform::from_xy(500.0, 0.0),
            "locations not animating stop dead with the frozen camera"
        );
        let child = animations.animated(CHILD);
        assert_ne!(
            child.transform,
            frozen_camera * child_target,
            "an animation keeps blending toward the frozen view instead of snapping"
        );
        assert_ne!(child, child_at_freeze);

        // Once the retargeted animation finishes, the child is shown under its parent again.
        animations.commit(DURATION + DURATION / 2);
        assert_eq!(animations.world(CHILD).transform, child_target);
    }

    /// Grouping moves a framed location `x` and a grouped location `a1` while the camera moves to
    /// keep `x` framed. `x` stays still on screen, and `a1` follows one camera-space `Sim(3)` screw
    /// before both return to world space (ADR 0049).
    #[test]
    fn simultaneous_camera_and_layout_motion_keeps_framed_content_still_and_moving_content_on_one_screw()
     {
        let x_start = Transform::from_xy(100.0, 0.0);
        let a1_start = Transform::from_xy(400.0, 0.0);
        let mut animations = Animations::default();
        animations.insert(PARENT, None, Transform::IDENTITY);
        animations.insert(CHILD, Some(PARENT), x_start);
        animations.insert(SIBLING, Some(PARENT), a1_start);
        animations.commit(Duration::ZERO);

        let x_end = Transform::new((200.0, 40.0, 0.0), Quaternion::IDENTITY, 0.5);
        let a1_end = Transform::new((350.0, 90.0, 0.0), Quaternion::IDENTITY, 0.25);
        // The camera moves so that `x` stays at the same transform on screen
        // (`V_end * x_end == x_start`).
        let camera_end = x_start * x_end.inverse();

        animations.camera_target = camera_end;
        animations.animate(CHILD, x_end, Duration::ZERO);
        animations.animate(SIBLING, a1_end, Duration::ZERO);
        animations.commit(Duration::ZERO);

        animations.camera_view = interpolate(&Transform::IDENTITY, &camera_end, 0.5);
        animations.commit(DURATION / 2);
        assert_close(animations.animated(CHILD).transform, x_start);
        let eased_t = Ease::interpolate(0.5, INTERPOLATION);
        let expected_a1 = interpolate(&a1_start, &(camera_end * a1_end), eased_t);
        assert_close(animations.animated(SIBLING).transform, expected_a1);

        animations.camera_view = camera_end;
        animations.commit(DURATION);
        assert_eq!(animations.world(CHILD).transform, x_end);
        assert_eq!(animations.world(SIBLING).transform, a1_end);
    }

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

        // The grandparent moves on while the grandchild's target in camera space stays the same,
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

    /// `SnapSubtree`, such as on a window resize, shows the location and every location below it at
    /// once. It ends the animations that run at its place in the scene changes, so one that a later
    /// location transition starts keeps running.
    #[test]
    fn snap_subtree_ends_the_animations_below_it_up_to_its_place() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.insert(GRANDCHILD, Some(CHILD), Transform::IDENTITY);
        animations.commit(Duration::ZERO);
        let parent_target = Transform::from_scale(2.0);
        let child_target = Transform::from_xy(50.0, 0.0);
        animations.animate(CHILD, child_target, Duration::ZERO);
        animations.animate(GRANDCHILD, Transform::from_xy(5.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);

        animations.snap(PARENT, parent_target.into());
        animations.animate(GRANDCHILD, Transform::from_xy(-5.0, 0.0), DURATION / 4);
        animations.commit(DURATION / 4);

        assert_eq!(animations.world(PARENT).transform, parent_target);
        assert_eq!(
            animations.world(CHILD).transform,
            parent_target * child_target
        );
        assert!(animations.is_animating(GRANDCHILD));
    }

    /// A write without a location transition that follows a location transition in the same
    /// scene change batch shows the location at once. One that comes before it does not end the
    /// animation the transition starts, which starts from the values it wrote.
    #[test]
    fn a_write_after_a_transition_ends_its_animation() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.insert(OTHER_PARENT, None, Transform::IDENTITY);
        animations.commit(Duration::ZERO);

        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.set(CHILD, Transform::from_xy(80.0, 0.0).into());
        animations.set(OTHER_PARENT, Transform::from_xy(10.0, 0.0).into());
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

    /// A write without a location transition, such as a first placement, shows its location at
    /// once. Content re-parented into it in the same scene change batch keeps animating from where
    /// it was shown.
    #[test]
    fn a_write_without_a_transition_keeps_the_animations_below() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 10.0));
        animations.insert(OTHER_PARENT, None, Transform::IDENTITY);
        animations.commit(Duration::ZERO);

        animations.set(OTHER_PARENT, Transform::from_xy(300.0, 0.0).into());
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

    /// A write without a location transition ends only its own location's animation. The animation
    /// below it retargets and keeps animating.
    #[test]
    fn a_write_without_a_transition_ends_only_its_own_animation() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        animations.animate(PARENT, Transform::from_xy(100.0, 0.0), Duration::ZERO);
        animations.animate(CHILD, Transform::from_xy(20.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 4);

        animations.set(PARENT, Transform::from_xy(200.0, 0.0).into());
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
        animations.set(CHILD, child_in_group.into());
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

    /// A location whose first placement is hidden animates from that placement once it becomes
    /// visible, instead of snapping. An instance opened into a collapsed visor fans out this way
    /// when the visor expands.
    #[test]
    fn a_hidden_first_placement_animates_when_it_becomes_visible() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let hidden = Transform::from_xy(5.0, 0.0);
        animations.insert(GRANDCHILD, Some(CHILD), Presence::new(hidden, false));
        animations.transition(
            GRANDCHILD,
            TransitionKind::AnimateFrom {
                from_local: Transform::from_xy(-100.0, 0.0),
                timing: timing(Duration::ZERO),
            },
        );
        animations.commit(Duration::ZERO);
        animations.commit(DURATION / 2);
        assert_eq!(animations.animated(GRANDCHILD).alpha, 0.0);

        animations.commit(DURATION);
        let settled = animations.world(GRANDCHILD);
        assert_eq!(settled.alpha, 0.0);
        assert_close(settled.transform, hidden);

        let shown = Presence::new(Transform::from_xy(50.0, 0.0), true);
        animations.animate(GRANDCHILD, shown, DURATION);
        animations.commit(DURATION);
        let start = animations.animated(GRANDCHILD);
        assert_eq!(start.alpha, 0.0);
        assert_close(start.transform, hidden);

        animations.commit(DURATION * 3 / 2);
        let mid = animations.animated(GRANDCHILD);
        assert!(0.0 < mid.alpha && mid.alpha < 1.0);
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

    /// A transition in the first scene change batch the renderer applies starts where the camera
    /// of that scene change batch shows the location, not under an identity camera.
    #[test]
    fn a_transition_in_the_first_batch_starts_under_its_camera() {
        let camera = Transform::new((-200.0, 50.0, 0.0), Quaternion::IDENTITY, 0.8);
        let local = Transform::from_xy(100.0, 0.0);
        let mut animations = Animations {
            camera_view: camera,
            camera_target: camera,
            ..Animations::default()
        };

        animations.insert(PARENT, None, local);
        animations.animate(PARENT, Transform::from_xy(300.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_close(animations.animated(PARENT).transform, camera * local);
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

    /// Following ends with the leader's animation, also when a write without a transition ends
    /// that animation early, and when the leader moves out from below the follower.
    #[test]
    fn following_ends_when_the_leader_stops_or_leaves() {
        let mut animations = group_following_child();
        animations.set(CHILD, Transform::from_xy(60.0, 0.0).into());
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

    /// A [`SceneState`] driven with location transitions and frames, its locations named by
    /// numbers.
    struct Animations {
        state: SceneState,
        locations: HashMap<u32, TestLocation>,
        pending: Vec<RenderSceneChange>,
        camera_view: Transform,
        camera_target: Transform,
    }

    /// A location's ids and the values last sent for it.
    struct TestLocation {
        id: Id<Location>,
        location: Location,
        transform: Transform,
    }

    impl Default for Animations {
        fn default() -> Self {
            Self {
                state: SceneState::default(),
                locations: HashMap::new(),
                pending: Vec::new(),
                camera_view: Transform::IDENTITY,
                camera_target: Transform::IDENTITY,
            }
        }
    }

    impl Animations {
        fn insert(&mut self, key: u32, parent: Option<u32>, presence: impl Into<Presence>) {
            let presence = presence.into();
            let id = id_generator::acquire::<Location>();
            let transform_id = id_generator::acquire::<Transform>();
            let parent = match parent {
                Some(parent) => LocationParent::Location(self.id(parent)),
                None => LocationSpace::World.into(),
            };
            let location = Location::new(parent, transform_id).with_alpha(presence.alpha);
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Create(
                    transform_id,
                    presence.transform,
                )));
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Create(
                    id, location,
                )));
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

        /// Write a location's presence without a location transition.
        fn set(&mut self, key: u32, presence: Presence) {
            let entry = self.set_values(key, presence);
            let (location, transform) = (entry.location, entry.transform);
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Update(
                    location.transform,
                    transform,
                )));
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Update(
                    self.id(key),
                    location,
                )));
        }

        fn animate(&mut self, key: u32, presence: impl Into<Presence>, start: Duration) {
            self.set_values(key, presence.into());
            self.transition(key, TransitionKind::Animate(timing(start)));
        }

        fn snap(&mut self, key: u32, presence: Presence) {
            self.set_values(key, presence);
            self.transition(key, TransitionKind::SnapSubtree);
        }

        fn reparent(&mut self, key: u32, parent: u32, start: Duration) {
            let parent = self.id(parent);
            let entry = self.locations.get_mut(&key).unwrap();
            entry.location = entry.location.relative_to(parent);
            self.transition(key, TransitionKind::Animate(timing(start)));
        }

        fn remove(&mut self, key: u32) {
            let entry = self.locations.remove(&key).unwrap();
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Delete(entry.id)));
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Delete(
                    entry.location.transform,
                )));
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
            let camera = CameraUpdate {
                presented_view: self.camera_view,
                target_view: self.camera_target,
            };
            self.state
                .apply_changes(mem::take(&mut self.pending), start() + offset, camera);
            let location_ids: Vec<_> = self.locations.values().map(|entry| entry.id).collect();
            self.state.resolve_locations(location_ids.into_iter());
        }

        fn is_animating(&self, key: u32) -> bool {
            self.state.scene().animated_presence(self.id(key)).is_some()
        }

        /// Where the location is shown, in camera space.
        fn shown(&self, key: u32) -> Presence {
            let resolved = self.state.locations().get_resolved(self.id(key));
            match resolved.space {
                LocationSpace::World => Presence::from(self.camera_view) * resolved.presence,
                LocationSpace::Camera => resolved.presence,
            }
        }

        /// The animation presence of an animating location.
        fn animated(&self, key: u32) -> Presence {
            assert!(self.is_animating(key), "location {key} is not animating");
            self.shown(key)
        }

        /// The resolved world presence of a location that is not animating.
        fn world(&self, key: u32) -> Presence {
            assert!(!self.is_animating(key), "location {key} is animating");
            let resolved = self.state.locations().get_resolved(self.id(key));
            assert_eq!(resolved.space, LocationSpace::World);
            resolved.presence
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
