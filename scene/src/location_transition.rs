use std::time::Duration;

use massive_geometry::Transform;
use massive_motion::{Instant, Interpolation};

use crate::{Handle, Id, Location, SceneChange, current_queue};

/// How the renderer shows the change a location gets in the same scene change batch (ADR 0050).
///
/// A change without a location transition shows at once and affects only its own location, so
/// writers that know nothing about flights never disturb them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LocationTransition {
    /// The location flies from where it is shown to its new presence.
    Animate(FlightTiming),
    /// The location flies to its new presence from `from_local`, which is relative to its parent.
    /// The flight starts at the alpha of the new presence.
    AnimateFrom {
        from_local: Transform,
        timing: FlightTiming,
    },
    /// The location follows the flight of `leader`, a location below it.
    ///
    /// While the leader is in flight, the location has no flight of its own. It is shown where the
    /// leader's flight and the local transforms between the two put it, so both stay attached
    /// through every interruption. It shows its own presence once the leader has landed.
    Follow { leader: Id<Location> },
    /// The location and every location below it show their presences at once, and their flights
    /// end.
    SnapSubtree,
}

/// When a flight starts and how it moves. Each transition carries it, so the duration the sending
/// task allocated is the duration the renderer animates with (ADR 0050).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightTiming {
    /// The animation time of the cycle that sent the transition.
    pub start_time: Instant,
    pub duration: Duration,
    pub interpolation: Interpolation,
}

impl Handle<Location> {
    /// Sends how the renderer shows this location's change in the current scene change batch.
    pub fn transition(&self, transition: LocationTransition) {
        current_queue::send(SceneChange::LocationTransition(self.id(), transition));
    }
}
