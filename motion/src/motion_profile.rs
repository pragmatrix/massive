use std::time::Duration;

use derive_more::{Constructor, From};

use crate::Interpolation;

/// How a motion runs: how long it takes and how it eases.
///
/// Motions that belong together share one profile, because motions that ease differently drift
/// apart.
#[derive(Constructor, Debug, Clone, Copy, From, PartialEq)]
pub struct MotionProfile {
    pub duration: Duration,
    pub interpolation: Interpolation,
}
