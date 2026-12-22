use std::time::Duration;

use massive_geometry::Transform;
use massive_motion::{Instant, Interpolation};

use crate::{Handle, Id, Location, LocationParent, Presence, SceneChange, current_queue};

/// How the renderer shows the new values of a location transition (ADR 0050).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionKind {
    /// The location shows its new presence at once, and its own animation ends. The animations
    /// below it keep running, and what they move stays visible even when this location turns
    /// invisible.
    AtOnce,
    /// The location animates from where it is shown to its new presence. A location that moves to
    /// another space shows it at once instead.
    Animate(TransitionTiming),
    /// The location animates to its new presence from `from_local`, which is relative to where its
    /// parent is shown once the whole scene change batch is applied. The animation starts at the
    /// alpha of the new presence.
    AnimateFrom {
        from_local: Transform,
        timing: TransitionTiming,
    },
    /// The location follows the animation of `leader`, a location below it.
    ///
    /// While the leader is animating, the location has no animation of its own. It is shown where
    /// the leader's animation and the local transforms between the two put it, so both stay
    /// attached through every interruption.
    ///
    /// The leader's animation has no alpha for the location. An `Animate` that changes the
    /// location's alpha therefore ends the following and starts an animation of its own.
    ///
    /// It shows its own presence once the leader's animation has ended. A location that moves to
    /// another space shows it at once instead.
    Follow { leader: Id<Location> },
}

/// When an animation starts and how it moves. Each transition carries it, so the duration the
/// sending task allocated is the duration the renderer animates with (ADR 0050).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionTiming {
    /// The animation time of the cycle that sent the transition.
    pub start_time: Instant,
    pub duration: Duration,
    pub interpolation: Interpolation,
}

/// One change that writes a location and its transform and says how the renderer shows the new
/// values (ADR 0050).
///
/// Values and kind travel together, so the renderer reads where the location is shown, writes the
/// values and starts the animation in one step, in the order of the scene changes.
///
/// Whoever moves a location that animates sends every change of it as a location transition. Any
/// other change of its values leaves its animation running, now toward the new values.
#[derive(Debug)]
pub struct LocationTransition {
    pub id: Id<Location>,
    pub location: Location,
    /// The value of the transform `location` refers to.
    pub transform: Transform,
    pub kind: TransitionKind,
}

impl Handle<Location> {
    /// Places this location under `parent` at `presence`, with its transform in `transform_handle`,
    /// and sends both values as one location transition of `kind`.
    pub fn transition(
        &mut self,
        transform_handle: &mut Handle<Transform>,
        parent: impl Into<LocationParent>,
        presence: Presence,
        kind: TransitionKind,
    ) {
        let location = Location::new(parent, transform_handle.id()).with_alpha(presence.alpha);
        self.set_value(location);
        transform_handle.set_value(presence.transform);
        current_queue::send(SceneChange::LocationTransition(LocationTransition {
            id: self.id(),
            location,
            transform: presence.transform,
            kind,
        }));
    }
}
