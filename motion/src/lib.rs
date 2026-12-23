//! How one animated value moves toward its target: interpolation along a path, easing, and
//! blending when the target changes before the value arrives (see "Motion" in the glossary).
//!
//! Motion depends on no animation cycle, so the renderer advances animations with it as well as the
//! tasks do. The animation cycle and the movement runtime live in `massive-animation`.

mod animated;
mod blended_animation;
mod interpolatable;
mod interpolation;
mod motion_profile;

pub use animated::*;
pub use blended_animation::*;
pub use interpolatable::*;
pub use interpolation::*;
pub use motion_profile::*;

/// The type of every animation time.
///
/// Use it instead of `std::time::Instant`, which panics on wasm. On wasm, it is `web_time::Instant`.
pub use time::Instant;

mod time {
    #[cfg(not(target_arch = "wasm32"))]
    pub use std::time::Instant;
    #[cfg(target_arch = "wasm32")]
    pub use web_time::Instant;
}
