use std::time::Duration;

use crate::time::Instant;
use crate::{BlendedAnimation, Interpolatable, Interpolation};

/// How far the motions of a movement advance when the movement is applied.
#[derive(Debug, Copy, Clone)]
pub enum AnimationProgress {
    Proceed(Instant),
}

impl From<Instant> for AnimationProgress {
    fn from(instant: Instant) -> Self {
        Self::Proceed(instant)
    }
}

/// What an [`AnimationAllocator`] grants a motion that asks it for animation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationAllocation {
    /// The motion runs, starting at the instant.
    Animate(Instant),
    /// The motion does not run, and its value shows the target at once. The allocator reserves
    /// no animation time for it.
    Snap,
}

pub trait AnimationAllocator {
    fn allocate_animation_time(&mut self, duration: Duration) -> AnimationAllocation;
}

#[derive(Debug, Default)]
pub struct Animated<T>
where
    T: Send,
{
    /// The current value.
    value: T,
    /// The currently running animations.
    animation: BlendedAnimation<T>,
}

impl<T: Send + Interpolatable> From<T> for Animated<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: Send + Interpolatable> Animated<T> {
    pub fn new(value: T) -> Self {
        Self {
            value,
            animation: Default::default(),
        }
    }

    /// Animate toward `target_value`, timestamps allocated through the given `context`. When the
    /// context snaps the motion, `target_value` shows at once and a running motion ends.
    ///
    /// A target the value already heads for is skipped, also when the context would snap, because
    /// a new animation toward it would move the arrival later, and repeating it every frame would
    /// keep the value from arriving.
    pub fn animate_with(
        &mut self,
        context: &mut dyn AnimationAllocator,
        target_value: T,
        duration: Duration,
        interpolation: Interpolation,
    ) where
        T: 'static + PartialEq,
    {
        // The skip comes before the allocation, so a skipped motion reserves no animation time.
        if *self.target() == target_value {
            return;
        }
        match context.allocate_animation_time(duration) {
            AnimationAllocation::Animate(instant) => self.animation.animate_to(
                self.value.clone(),
                instant,
                target_value,
                duration,
                interpolation,
            ),
            AnimationAllocation::Snap => self.snap(target_value),
        }
    }

    /// Animate toward `target_value` starting at `instant`, unless the value already heads for it,
    /// for the reason [`Self::animate_with`] gives.
    ///
    /// For callers that already resolved the start time and hold no allocator.
    pub fn animate_at(
        &mut self,
        instant: Instant,
        target_value: T,
        duration: Duration,
        interpolation: Interpolation,
    ) where
        T: 'static + PartialEq,
    {
        if *self.target() == target_value {
            return;
        }
        self.animation.animate_to(
            self.value.clone(),
            instant,
            target_value,
            duration,
            interpolation,
        );
    }

    pub fn snap(&mut self, value: T) {
        self.animation.end();
        self.value = value;
    }

    pub fn finish(&mut self) {
        if let Some(final_value) = self.animation.end() {
            self.value = final_value;
        }
    }

    pub fn latest(&self) -> &T {
        &self.value
    }

    pub fn target(&self) -> &T {
        self.animation.target().unwrap_or(&self.value)
    }

    /// Advance the animation to `progress`, reading the value after the update.
    pub fn proceed_with(&mut self, progress: impl Into<AnimationProgress>) -> &T {
        let AnimationProgress::Proceed(instant) = progress.into();
        self.proceed_animation(instant);
        self.latest()
    }

    fn proceed_animation(&mut self, instant: Instant) {
        if self.animation.is_active()
            && let Some(new_value) = self.animation.proceed(instant)
        {
            self.value = new_value;
        }
    }

    pub fn is_animating(&self) -> bool {
        self.animation.is_active()
    }

    pub fn animation_count(&self) -> usize {
        self.animation.count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snapped motion shows its own target at once. It also ends a motion that is still running,
    /// which a motion that runs would blend into instead.
    #[test]
    fn a_snapped_motion_ends_a_running_one_at_its_own_target() {
        let duration = Duration::from_secs(1);
        let mut value = Animated::new(0.0);
        value.animate_at(Instant::now(), 1.0, duration, Interpolation::Linear);

        value.animate_with(&mut SnappingAllocator, 2.0, duration, Interpolation::Linear);

        assert_eq!(*value.latest(), 2.0);
        assert!(!value.is_animating());
    }

    /// A snap toward the target a running motion already heads for leaves that motion running, so
    /// a snap scope does not cut off an animation the scope merely repeats.
    #[test]
    fn a_snap_to_the_target_already_headed_for_keeps_the_motion_running() {
        let duration = Duration::from_secs(1);
        let mut value = Animated::new(0.0);
        value.animate_at(Instant::now(), 1.0, duration, Interpolation::Linear);

        value.animate_with(&mut SnappingAllocator, 1.0, duration, Interpolation::Linear);

        assert!(value.is_animating());
    }

    /// A caller that re-issues the target its value heads for on every frame still arrives on
    /// time, because each new animation toward that target would move the arrival later.
    #[test]
    fn re_issuing_the_target_every_frame_arrives_on_time() {
        let start = Instant::now();
        let duration = Duration::from_secs(1);
        let mut value = Animated::new(0.0);
        let mut clock = FrameClock(start);

        for frame in 0..=10 {
            clock.0 = start + duration * frame / 10;
            value.proceed_with(clock.0);
            value.animate_with(&mut clock, 1.0, duration, Interpolation::Linear);
        }

        assert_eq!(*value.latest(), 1.0);
        assert!(!value.is_animating());
    }

    #[derive(Debug)]
    struct SnappingAllocator;

    impl AnimationAllocator for SnappingAllocator {
        fn allocate_animation_time(&mut self, _duration: Duration) -> AnimationAllocation {
            AnimationAllocation::Snap
        }
    }

    /// Grants every motion animation time from the instant of the current frame.
    #[derive(Debug)]
    struct FrameClock(Instant);

    impl AnimationAllocator for FrameClock {
        fn allocate_animation_time(&mut self, _duration: Duration) -> AnimationAllocation {
            AnimationAllocation::Animate(self.0)
        }
    }
}
