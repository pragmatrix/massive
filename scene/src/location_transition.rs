use std::time::Duration;

use massive_geometry::Transform;
use massive_motion::{Instant, Interpolation};

use crate::{Handle, Id, Location, SceneChange, current_queue};

/// How the renderer shows the new values of a location transition (ADR 0050).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionKind {
    /// The location animates from where it is shown to its new presence.
    Animate(TransitionTiming),
    /// The location animates to its new presence from `from_local`, which is relative to its
    /// parent. The animation starts at the alpha of the new presence.
    AnimateFrom {
        from_local: Transform,
        timing: TransitionTiming,
    },
    /// The location follows the animation of `leader`, a location below it.
    ///
    /// While the leader is animating, the location has no animation of its own. It is shown where
    /// the leader's animation and the local transforms between the two put it, so both stay
    /// attached through every interruption. It shows its own presence once the leader's animation
    /// has ended.
    Follow { leader: Id<Location> },
    /// The location and every location below it show their presences at once, and their animations
    /// end.
    SnapSubtree,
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
/// values and starts the animation in one step, in the order of the scene changes. A change without
/// a location transition shows at once and affects only its own location, so writers that know
/// nothing about animations never disturb them.
#[derive(Debug)]
pub struct LocationTransition {
    pub id: Id<Location>,
    pub location: Location,
    /// The value of the transform `location` refers to.
    pub transform: Transform,
    pub kind: TransitionKind,
}

impl Handle<Location> {
    /// Sets this location to `location` and its transform to `transform`, and sends both as one
    /// location transition of `kind`.
    ///
    /// `transform_handle` must be the handle of the transform that `location` refers to.
    pub fn transition(
        &mut self,
        transform_handle: &mut Handle<Transform>,
        location: Location,
        transform: Transform,
        kind: TransitionKind,
    ) {
        assert_eq!(
            location.transform,
            transform_handle.id(),
            "A location transition must refer to the transform it writes"
        );
        self.set_value(location);
        transform_handle.set_value(transform);
        current_queue::send(SceneChange::LocationTransition(LocationTransition {
            id: self.id(),
            location,
            transform,
            kind,
        }));
    }
}
