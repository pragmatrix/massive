//! Structural animations (ADR 0050).
//!
//! An animation moves one location's presence, its transform and its alpha, along one path in
//! camera space. It starts where the location is shown and heads for `V_target * W_target`.
//! `V_target` is the camera's target view, and `W_target` is the location's world presence,
//! composed from the values last written to the scene objects. While a location is animating, it
//! resolves to its animation's presence in `LocationSpace::Camera`, and its children compose with
//! that presence. An animation ends once its motion and the camera have settled and no location
//! above it is animating.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use massive_geometry::{PixelCamera, Transform};
use massive_motion::{Animated, Instant, Interpolation};
use massive_scene::{
    Id, Location, LocationParent, LocationSpace, LocationTransition, Presence, TransitionTiming,
};

use crate::Version;
use crate::scene::Scene;

/// The animations of all animating locations.
///
/// An entry exists only while its location is animating.
#[derive(Debug, Default)]
pub struct StructuralAnimations {
    animations: HashMap<Id<Location>, Animation>,
    /// The locations that follow the animation of a location below them, such as a new group that
    /// follows the content of one of its slots. An entry exists only while its leader is animating,
    /// so every leader has an entry in `animations`.
    followers: HashMap<Id<Location>, Follower>,
    /// The camera view of the previous [`Self::advance`]. A location that is not animating starts
    /// from where that view showed it. Before the first advance the scene is empty, so the
    /// identity default is never used for a start.
    previous_camera_view: Transform,
    /// The camera target view of the previous [`Self::advance`]. When unchanged and the scene had
    /// no writes, existing animations keep their targets without re-walking the scene tree.
    previous_camera_target_view: Transform,
    /// Reusable buffer of locations whose animations ended during the latest [`Self::advance`],
    /// keeping the per-frame hot path allocation-free.
    ended: Vec<Id<Location>>,
}

impl StructuralAnimations {
    /// Parse a batch's location transitions once and capture pre-batch starts inline.
    ///
    /// Must be called before the scene applies the batch, because a start is where the location
    /// was shown before it.
    pub fn parse_batch(
        &self,
        scene: &Scene,
        transitions: impl Iterator<Item = (Id<Location>, LocationTransition)>,
    ) -> TransitionBatch {
        let mut batch = TransitionBatch::default();
        for (id, transition) in transitions {
            match transition {
                LocationTransition::Animate(timing) => {
                    // A follower has no animation to retime. Its new target reaches its leader's
                    // animation through the values last written to the scene objects.
                    if self.animations.contains_key(&id) || self.followers.contains_key(&id) {
                        batch.animates.push(AnimateRequest::Retime { id, timing });
                    } else if scene.location(id).is_some() {
                        let start = shown_presence(scene, id, self.previous_camera_view, self);
                        batch
                            .animates
                            .push(AnimateRequest::Launch { id, start, timing });
                    }
                    // A location created in this batch was not shown before, so it appears at once.
                }
                LocationTransition::AnimateFrom { from_local, timing } => {
                    batch.animate_froms.push(AnimateFromRequest {
                        id,
                        from_local,
                        timing,
                    });
                }
                LocationTransition::Follow { leader } => batch.follows.push((id, leader)),
                LocationTransition::SnapSubtree => {
                    batch.snapped.insert(id);
                }
            }
        }
        batch
    }

    /// The presence that `id` is shown at in camera space while it is animating or follows one.
    /// `None` when it composes its own values with its parent's.
    fn animated_presence(&self, id: Id<Location>) -> Option<Presence> {
        match self.animations.get(&id) {
            Some(animation) => Some(*animation.presence.latest()),
            None => self.followers.get(&id).map(|follower| follower.presence),
        }
    }

    /// Start, retarget, advance and end animations after the scene applied a batch.
    ///
    /// `batch` is what [`Self::parse_batch`] parsed before the scene applied its changes.
    /// `applied_at` is the version the scene applied those changes at, `None` when it had none.
    /// Yields the animation presence of every location whose animation runs or just ended, `None`
    /// for an ended one.
    pub fn advance(
        &mut self,
        scene: &Scene,
        batch: TransitionBatch,
        applied_at: Option<Version>,
        frame: AnimationFrame,
    ) -> impl Iterator<Item = (Id<Location>, Option<Presence>)> + '_ {
        self.ended.clear();

        self.prune_animations(scene, &batch, applied_at);
        self.start_animations(scene, &batch, frame.camera_view);
        self.start_following(scene, &batch);
        self.step_animations(scene, applied_at, &frame);
        if frame.camera_settled() {
            self.end_settled(scene);
        }
        self.step_followers(scene);

        self.previous_camera_view = frame.camera_view;
        self.previous_camera_target_view = frame.camera_target_view;

        // An ended entry comes first, so a location that stopped one motion and started another
        // in the same batch keeps the presence of the new one.
        self.ended
            .iter()
            .map(|&id| (id, None))
            .chain(
                self.animations
                    .iter()
                    .map(|(&id, animation)| (id, Some(*animation.presence.latest()))),
            )
            .chain(
                self.followers
                    .iter()
                    .map(|(&id, follower)| (id, Some(follower.presence))),
            )
    }

    /// End animations whose location was deleted, written without a transition, or inside a snapped
    /// subtree. A follower stops following by the same rule.
    fn prune_animations(
        &mut self,
        scene: &Scene,
        batch: &TransitionBatch,
        applied_at: Option<Version>,
    ) {
        if self.animations.is_empty() {
            return;
        }
        let transitioned = if applied_at.is_some() && batch.has_starts() {
            Some(batch.started_ids())
        } else {
            None
        };
        let ended = &mut self.ended;
        let mut ends = |id: Id<Location>| {
            let ends = match scene.location_written_at(id) {
                // The animation ends with its deleted location.
                None => true,
                Some(written_at) => {
                    let written_without_transition = applied_at == Some(written_at)
                        && !transitioned.as_ref().is_some_and(|ids| ids.contains(&id));
                    written_without_transition || is_in_snapped_subtree(scene, id, &batch.snapped)
                }
            };
            if ends {
                ended.push(id);
            }
            ends
        };
        self.animations.retain(|&id, _| !ends(id));
        self.followers.retain(|&id, _| !ends(id));
    }

    /// Start or retime the animations requested by `batch`, skipping any location inside a snapped
    /// subtree.
    ///
    /// All `Animate` requests run before any `AnimateFrom`, so an `AnimateFrom` starts relative to
    /// where its parent is shown regardless of transition order.
    fn start_animations(&mut self, scene: &Scene, batch: &TransitionBatch, camera_view: Transform) {
        for &request in &batch.animates {
            let id = request.id();
            if scene.location(id).is_none() || is_in_snapped_subtree(scene, id, &batch.snapped) {
                continue;
            }
            match request {
                AnimateRequest::Retime { timing, .. } => {
                    if let Some(animation) = self.animations.get_mut(&id) {
                        animation.retime(timing);
                    }
                }
                AnimateRequest::Launch { start, timing, .. } => {
                    if let Some(animation) = self.animations.get_mut(&id) {
                        animation.retime(timing);
                    } else {
                        self.animations.insert(id, Animation::new(start, timing));
                    }
                }
            }
        }

        for &request in &batch.animate_froms {
            let Some(location) = scene.location(request.id) else {
                continue;
            };
            if is_in_snapped_subtree(scene, request.id, &batch.snapped) {
                continue;
            }
            let local = Presence {
                transform: request.from_local,
                alpha: location.alpha(),
            };
            let start = project_from_parent(scene, local, location.parent, camera_view, self);
            self.followers.remove(&request.id);
            self.animations
                .insert(request.id, Animation::new(start, request.timing));
        }
    }

    /// Lets the locations that `batch` asks to follow a leader do so, as long as the leader is
    /// animating. Without an animation to follow, a location shows its own presence at once.
    ///
    /// Runs after [`Self::start_animations`], so a leader that starts in the same batch counts.
    fn start_following(&mut self, scene: &Scene, batch: &TransitionBatch) {
        for &(id, leader) in &batch.follows {
            if scene.location(id).is_none() || is_in_snapped_subtree(scene, id, &batch.snapped) {
                continue;
            }
            let Some(presence) = self.animations.get(&leader).and_then(|animation| {
                presence_from_leader(scene, id, leader, *animation.presence.latest())
            }) else {
                continue;
            };
            self.animations.remove(&id);
            self.followers.insert(id, Follower { leader, presence });
        }
    }

    /// Retarget animations whose target inputs changed, then advance every animation to
    /// `frame.animation_time`.
    fn step_animations(
        &mut self,
        scene: &Scene,
        applied_at: Option<Version>,
        frame: &AnimationFrame,
    ) {
        let targets_dirty =
            applied_at.is_some() || frame.camera_target_view != self.previous_camera_target_view;
        for (&id, animation) in &mut self.animations {
            if targets_dirty || animation.has_pending_start() {
                let target = settled_target_presence(scene, id, frame.camera_target_view);
                animation.aim_at(frame.animation_time, target);
            }
            animation.presence.proceed_with(frame.animation_time);
        }
    }

    /// End every settled animation that has no animating ancestor.
    ///
    /// A child whose ancestor still animates stays animating so it does not jump from its
    /// camera-space target to the moving ancestor. Checking whether any ancestor still animates is
    /// independent of removal order, so no depth sort is needed.
    fn end_settled(&mut self, scene: &Scene) {
        let first_ended = self.ended.len();
        for (&id, animation) in &self.animations {
            if animation.presence.is_animating() {
                continue;
            }
            // A follower moves with its leader's animation, so it counts as animating while that
            // animation does. The leader itself has settled here, so it never waits for its
            // follower.
            let has_animating_ancestor = scene.self_and_ancestors(id).skip(1).any(|ancestor| {
                let moved_by = self
                    .followers
                    .get(&ancestor)
                    .map_or(ancestor, |follower| follower.leader);
                self.animations
                    .get(&moved_by)
                    .is_some_and(|animation| animation.presence.is_animating())
            });
            if !has_animating_ancestor {
                self.ended.push(id);
            }
        }
        for &id in &self.ended[first_ended..] {
            self.animations.remove(&id);
        }
    }

    /// Moves every follower along with its leader's animation, and ends following for those
    /// whose leader's animation ended or that the leader left.
    ///
    /// Runs after the animations advanced and ended, so a follower shows the same instant as its
    /// leader and ends in the same frame.
    fn step_followers(&mut self, scene: &Scene) {
        let animations = &self.animations;
        let ended = &mut self.ended;
        self.followers.retain(|&id, follower| {
            let presence = animations.get(&follower.leader).and_then(|animation| {
                presence_from_leader(scene, id, follower.leader, *animation.presence.latest())
            });
            match presence {
                Some(presence) => follower.presence = presence,
                None => ended.push(id),
            }
            presence.is_some()
        });
    }
}

/// Parsed location transitions for one scene change batch, created by
/// [`StructuralAnimations::parse_batch`] before the scene applies the batch.
#[derive(Debug, Default)]
pub struct TransitionBatch {
    animates: Vec<AnimateRequest>,
    animate_froms: Vec<AnimateFromRequest>,
    /// Each location that asks to follow a leader, with that leader.
    follows: Vec<(Id<Location>, Id<Location>)>,
    snapped: HashSet<Id<Location>>,
}

impl TransitionBatch {
    fn has_starts(&self) -> bool {
        !self.animates.is_empty() || !self.animate_froms.is_empty() || !self.follows.is_empty()
    }

    fn started_ids(&self) -> HashSet<Id<Location>> {
        self.animates
            .iter()
            .map(|request| request.id())
            .chain(self.animate_froms.iter().map(|request| request.id))
            .chain(self.follows.iter().map(|&(id, _)| id))
            .collect()
    }
}

#[derive(Debug, Clone, Copy)]
enum AnimateRequest {
    Retime {
        id: Id<Location>,
        timing: TransitionTiming,
    },
    Launch {
        id: Id<Location>,
        start: Presence,
        timing: TransitionTiming,
    },
}

impl AnimateRequest {
    fn id(self) -> Id<Location> {
        match self {
            Self::Retime { id, .. } | Self::Launch { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AnimateFromRequest {
    id: Id<Location>,
    from_local: Transform,
    timing: TransitionTiming,
}

/// The animation time and the camera views of the latest submission the renderer applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationFrame {
    /// The animation time of the cycle that built the submission. Animations are evaluated at it.
    pub animation_time: Instant,
    /// The view transform of the presented camera.
    pub camera_view: Transform,
    /// The view transform the camera's animation heads for.
    pub camera_target_view: Transform,
}

impl AnimationFrame {
    /// The frame at `animation_time` with the presented `camera` heading for `camera_target`.
    pub fn new(animation_time: Instant, camera: &PixelCamera, camera_target: &PixelCamera) -> Self {
        Self {
            animation_time,
            camera_view: camera.view_transform(),
            camera_target_view: camera_target.view_transform(),
        }
    }

    fn camera_settled(&self) -> bool {
        self.camera_view == self.camera_target_view
    }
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
    /// The start time of a transition received in the current batch, consumed by the next
    /// [`Self::aim_at`]. `None` once consumed.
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
    /// The running animation keeps its path if the target stays unchanged; `start_time` is
    /// consumed on the next [`Self::aim_at`].
    fn retime(&mut self, timing: TransitionTiming) {
        self.duration = timing.duration;
        self.interpolation = timing.interpolation;
        self.pending_start = Some(timing.start_time);
    }

    fn has_pending_start(&self) -> bool {
        self.pending_start.is_some()
    }

    /// Head for `target` from where the animation is at the pending transition's start time (or
    /// `fallback_time` on an implicit retarget), unless it already does.
    fn aim_at(&mut self, fallback_time: Instant, target: Presence) {
        let start_time = self.pending_start.take().unwrap_or(fallback_time);
        if *self.presence.target() != target {
            self.presence
                .animate_at(start_time, target, self.duration, self.interpolation);
        }
    }
}

/// A location that follows the animation of a location below it.
///
/// It has no motion of its own, so it cannot leave its leader through a different start, timing or
/// interruption history.
#[derive(Debug)]
struct Follower {
    leader: Id<Location>,
    /// Where the follower is shown in camera space, derived from the leader's animation in the
    /// latest [`StructuralAnimations::advance`].
    presence: Presence,
}

fn is_in_snapped_subtree(scene: &Scene, id: Id<Location>, snapped: &HashSet<Id<Location>>) -> bool {
    !snapped.is_empty()
        && scene
            .self_and_ancestors(id)
            .any(|ancestor| snapped.contains(&ancestor))
}

/// Where `id` is shown in camera space with the camera at `view`.
///
/// An animating location, or one that follows an animation, contributes that presence in place of
/// the values last written to its own scene objects and those of its ancestors.
fn shown_presence(
    scene: &Scene,
    id: Id<Location>,
    view: Transform,
    animations: &StructuralAnimations,
) -> Presence {
    if let Some(presence) = animations.animated_presence(id) {
        return presence;
    }
    let location = scene.location_unwrapped(id);
    project_from_parent(
        scene,
        scene.local_presence(location),
        location.parent,
        view,
        animations,
    )
}

/// Project `below` under `parent` into camera space with the camera at `view`, stopping at the
/// first ancestor that is animating or follows one.
fn project_from_parent(
    scene: &Scene,
    mut below: Presence,
    mut parent: LocationParent,
    view: Transform,
    animations: &StructuralAnimations,
) -> Presence {
    loop {
        match parent {
            LocationParent::Root(LocationSpace::World) => return Presence::from(view) * below,
            LocationParent::Root(LocationSpace::Camera) => return below,
            LocationParent::Location(ancestor) => {
                if let Some(presence) = animations.animated_presence(ancestor) {
                    return presence * below;
                }
                let location = scene.location_unwrapped(ancestor);
                below = scene.local_presence(location) * below;
                parent = location.parent;
            }
        }
    }
}

/// Where `id` is shown so that `leader`, a location below it, appears at
/// `leader_presence` when the scene composes the local transforms between the two.
///
/// Those transforms are the values last written to the scene objects, which are the final ones, so
/// the follower shows its own presence exactly when the leader reaches its target. The alpha is the
/// follower's settled one, its own times those of its ancestors, because the leader's animation
/// carries the leader's alpha. `None` when `leader` is not below `id`.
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

/// Where `id` will be shown in camera space once every animation has ended and the camera has
/// reached `target_view`, composed strictly from the values last written to the scene objects.
fn settled_target_presence(scene: &Scene, id: Id<Location>, target_view: Transform) -> Presence {
    let first = scene.location_unwrapped(id);
    let mut below = scene.local_presence(first);
    let mut parent = first.parent;
    loop {
        match parent {
            LocationParent::Root(LocationSpace::World) => {
                return Presence::from(target_view) * below;
            }
            LocationParent::Root(LocationSpace::Camera) => return below,
            LocationParent::Location(ancestor) => {
                let location = scene.location_unwrapped(ancestor);
                below = scene.local_presence(location) * below;
                parent = location.parent;
            }
        }
    }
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

    /// A pure camera move starts no animation. Every location stays in world space at its own
    /// values (ADR 0049).
    #[test]
    fn a_pure_camera_move_starts_no_animation() {
        let local = Transform::new((40.0, 30.0, 0.0), Quaternion::IDENTITY, 0.5);
        let mut animations = settled_pair(Transform::from_xy(100.0, 0.0), local);
        let camera_target = Transform::new((-200.0, 50.0, 0.0), Quaternion::IDENTITY, 0.8);

        animations.camera_target = camera_target;
        animations.camera_view = Transform::from_xy(-100.0, 25.0);
        animations.commit(DURATION / 2);

        assert_eq!(
            animations.world(PARENT).transform,
            Transform::from_xy(100.0, 0.0)
        );
        assert_eq!(
            animations.world(CHILD).transform,
            Transform::from_xy(100.0, 0.0) * local
        );
    }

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

    /// Changing a parent before re-parenting its child in the same batch still starts the child
    /// from where it was shown before the batch (ADR 0049).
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
    /// once, even when a child asks to animate.
    #[test]
    fn snap_subtree_ends_the_animations_below() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let parent_target = Transform::from_scale(2.0);
        let child_target = Transform::from_xy(50.0, 0.0);

        animations.set(PARENT, parent_target.into());
        animations.transition(PARENT, LocationTransition::SnapSubtree);
        animations.animate(CHILD, child_target, Duration::ZERO);
        animations.commit(Duration::ZERO);

        assert_eq!(animations.world(PARENT).transform, parent_target);
        assert_eq!(
            animations.world(CHILD).transform,
            parent_target * child_target
        );
    }

    /// A write without a location transition, such as a first placement, shows its location at
    /// once. Content re-parented into it in the same batch keeps animating from where it was shown.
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
            LocationTransition::Follow {
                leader: animations.ids[&CHILD].0,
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
            LocationTransition::AnimateFrom {
                from_local,
                timing: timing(Duration::ZERO),
            },
        );
        animations.commit(Duration::ZERO);

        let grandchild = animations.animated(GRANDCHILD);
        assert_eq!(grandchild.alpha, 0.0);
        assert_close(grandchild.transform, child_local * from_local);
    }

    /// A location that ends while animating takes its animation along, so the id's next location
    /// does not show the old animation's presence.
    #[test]
    fn an_animation_ends_with_its_location() {
        let mut animations = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        animations.animate(CHILD, Transform::from_xy(50.0, 0.0), Duration::ZERO);
        animations.commit(Duration::ZERO);
        let child = animations.ids[&CHILD].0;

        animations.remove(CHILD);
        animations.commit(DURATION / 2);

        assert!(
            !animations
                .state
                .scene()
                .animated_presence(child)
                .is_some_and(|presence| presence.is_some())
        );
    }

    /// A [`SceneState`] driven with location transitions and frames, its locations named by
    /// numbers.
    struct Animations {
        state: SceneState,
        ids: HashMap<u32, (Id<Location>, Id<Transform>)>,
        pending: Vec<RenderSceneChange>,
        camera_view: Transform,
        camera_target: Transform,
    }

    impl Default for Animations {
        fn default() -> Self {
            Self {
                state: SceneState::default(),
                ids: HashMap::new(),
                pending: Vec::new(),
                camera_view: Transform::IDENTITY,
                camera_target: Transform::IDENTITY,
            }
        }
    }

    impl Animations {
        fn insert(&mut self, key: u32, parent: Option<u32>, presence: impl Into<Presence>) {
            let presence = presence.into();
            let location_id = id_generator::acquire::<Location>();
            let transform_id = id_generator::acquire::<Transform>();
            let parent = match parent {
                Some(parent) => LocationParent::Location(self.ids[&parent].0),
                None => LocationSpace::World.into(),
            };
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Create(
                    transform_id,
                    presence.transform,
                )));
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Create(
                    location_id,
                    Location::new(parent, transform_id).with_alpha(presence.alpha),
                )));
            self.ids.insert(key, (location_id, transform_id));
        }

        /// Write a location's presence without a location transition.
        fn set(&mut self, key: u32, presence: Presence) {
            let (location_id, transform_id) = self.ids[&key];
            let location = *self.state.scene().location(location_id).unwrap();
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Update(
                    transform_id,
                    presence.transform,
                )));
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Update(
                    location_id,
                    location.with_alpha(presence.alpha),
                )));
        }

        fn animate(&mut self, key: u32, presence: impl Into<Presence>, start: Duration) {
            self.set(key, presence.into());
            self.transition(key, LocationTransition::Animate(timing(start)));
        }

        fn reparent(&mut self, key: u32, parent: u32, start: Duration) {
            let location_id = self.ids[&key].0;
            let location = *self.state.scene().location(location_id).unwrap();
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Update(
                    location_id,
                    location.relative_to(self.ids[&parent].0),
                )));
            self.transition(key, LocationTransition::Animate(timing(start)));
        }

        fn remove(&mut self, key: u32) {
            let (location_id, transform_id) = self.ids.remove(&key).unwrap();
            self.pending
                .push(RenderSceneChange::Location(RenderChange::Delete(
                    location_id,
                )));
            self.pending
                .push(RenderSceneChange::Transform(RenderChange::Delete(
                    transform_id,
                )));
        }

        fn transition(&mut self, key: u32, transition: LocationTransition) {
            self.pending.push(RenderSceneChange::LocationTransition(
                self.ids[&key].0,
                transition,
            ));
        }

        /// Apply the pending changes in a frame at `offset` from the start.
        fn commit(&mut self, offset: Duration) {
            let frame = AnimationFrame {
                animation_time: start() + offset,
                camera_view: self.camera_view,
                camera_target_view: self.camera_target,
            };
            self.state
                .apply_changes(mem::take(&mut self.pending), frame);
            let location_ids: Vec<_> = self.ids.values().map(|(location, _)| *location).collect();
            self.state.resolve_locations(location_ids.into_iter());
        }

        fn is_animating(&self, key: u32) -> bool {
            self.state
                .scene()
                .animated_presence(self.ids[&key].0)
                .is_some_and(|presence| presence.is_some())
        }

        /// Where the location is shown, in camera space.
        fn shown(&self, key: u32) -> Presence {
            let resolved = self.state.locations().get_resolved(self.ids[&key].0);
            let presence = Presence {
                transform: resolved.transform,
                alpha: resolved.alpha,
            };
            match resolved.space {
                LocationSpace::World => Presence::from(self.camera_view) * presence,
                LocationSpace::Camera => presence,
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
            let resolved = self.state.locations().get_resolved(self.ids[&key].0);
            assert_eq!(resolved.space, LocationSpace::World);
            Presence {
                transform: resolved.transform,
                alpha: resolved.alpha,
            }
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
