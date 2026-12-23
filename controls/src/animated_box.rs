//! Moves, resizes, and fades what a control draws.
//!
//! A layout run places the location of a control's layout item and writes its alpha. The
//! [`AnimatedBox`] adds a location below it, which belongs to the control. The control draws its
//! visuals there and can fade them or show them at another place while it animates.
//!
//! # Usage
//!
//! Keep the box in the value of the control's movement, and draw at the size it returns:
//!
//! ```ignore
//! struct PanelMovement {
//!     animated_box: AnimatedBox,
//!     background: Handle<Visual>,
//! }
//!
//! let item = Leaf::new(size);
//! let animated_box = AnimatedBox::new(&item, motion_profile);
//! let background = Visual::new(animated_box.location(), []).submit();
//! let movement = movement(
//!     PanelMovement { animated_box, background },
//!     |movement, progress| {
//!         let size = movement.animated_box.advance(progress);
//!         movement.background.set_shapes([background_shape(size)].into());
//!     },
//! )
//! .mount();
//! ```
//!
//! The [`MotionProfile`] says how the box moves, resizes, and fades. A box whose size follows the
//! layout, or that makes an attached move, needs the one that [`current_layout::install`] got,
//! because the layout animates with it.
//!
//! Then change the box in a modification of that movement:
//!
//! - **The layout gives the item a new size:** call [`AnimatedBox::resize`] in `apply_layout`.
//! - **The control appears or disappears:** call [`AnimatedBox::fade_in`] or
//!   [`AnimatedBox::fade_out`]. A control that is removed passes the visuals its movement does not
//!   own to `Movement::release_when_settled`, so they stay until the fade ends.
//!
//! # Attached moves
//!
//! A control that has to stay with another item while that item animates, such as a header with the
//! content below it, needs an attached move (see `GLOSSARY.md`). Next to the item, on its own, it would drift
//! away as soon as one of the two animations gets interrupted.
//!
//! 1. Before the layout run, take the control's place relative to the other item.
//! 2. Let the control's layout item, or one above it, follow the other item with
//!    `LayoutItem::follow`. The next layout run then shows it at its final place around that item
//!    at once. Whatever else is below the follower moves along, so nothing else may be there.
//! 3. In a modification of the movement, which runs after the layout run, call
//!    [`AnimatedBox::move_from`] with the old place relative to the new one, and with the new size.
//!    The control then moves on from where it was shown.
//!
//! A control that is removed has no new place. It goes below the other item's location with
//! [`AnimatedBox::set_parent`] instead, and moves there with [`AnimatedBox::move_to`] while it
//! fades out.
//!
//! [`current_layout::install`]: crate::current_layout::install

use massive_motion::{AnimationAllocator, MotionProfile, RatioSize};
use massive_scene::LocationParent;

use crate::prelude::*;

/// Where, how large, and how opaque a control is shown while it moves, resizes, and fades.
///
/// It starts at the place of its layout item, opaque, and without a size.
#[derive(Debug)]
pub struct AnimatedBox {
    motion_profile: MotionProfile,
    /// Relative to the parent of `location`, which is the layout item unless [`Self::set_parent`]
    /// changed it.
    place: Animated<Transform>,
    /// Interpolates by ratio, as the scales of the locations above do (ADR 0048).
    size: Animated<RatioSize>,
    alpha: Animated<f32>,
    transform: Handle<Transform>,
    location: Handle<Location>,
}

impl AnimatedBox {
    /// Creates the box of the control that owns `item`. All its animations run with
    /// `motion_profile`.
    pub fn new(item: &LayoutItem, motion_profile: MotionProfile) -> Self {
        let (transform, location) = identity_location().relative_to(item.location()).submit();
        Self {
            motion_profile,
            place: Transform::IDENTITY.into(),
            size: RatioSize::default().into(),
            alpha: 1.0.into(),
            transform,
            location,
        }
    }

    /// Returns the location for the control's visuals.
    pub fn location(&self) -> &Handle<Location> {
        &self.location
    }

    /// Changes the size to `size`.
    ///
    /// Use [`Self::move_from`] or [`Self::move_to`] when the place changes, too.
    pub fn resize(&mut self, context: &mut dyn AnimationAllocator, size: Size) {
        self.size
            .animate_with(context, RatioSize(size), self.motion_profile);
    }

    /// Moves the box from the old place of its layout item to the current one, while it takes
    /// `size`.
    ///
    /// `old_place` is relative to the current place. A box that is still on its way goes on from
    /// where it is shown.
    pub fn move_from(
        &mut self,
        context: &mut dyn AnimationAllocator,
        old_place: Transform,
        size: Size,
    ) {
        self.place = (old_place * *self.place.latest()).into();
        self.move_to(context, Transform::IDENTITY, size);
    }

    /// Moves the box from where it is shown to `place`, relative to its parent, while it takes
    /// `size`.
    pub fn move_to(&mut self, context: &mut dyn AnimationAllocator, place: Transform, size: Size) {
        // On screen, the box is as large as its size times its scale. Both start anew together,
        // because an interrupted animation eases differently from a new one, and the box would
        // swell or shrink on its way.
        self.place = (*self.place.latest()).into();
        self.size = (*self.size.latest()).into();
        self.place.animate_with(context, place, self.motion_profile);
        self.resize(context, size);
    }

    /// Puts the box below `parent` instead of its layout item, so that it outlives the item.
    ///
    /// Its place stays the same, but is relative to `parent` from now on.
    pub fn set_parent(&mut self, parent: impl Into<LocationParent>) {
        self.location.set_parent(parent);
    }

    /// Fades the box in from fully transparent.
    pub fn fade_in(&mut self, context: &mut dyn AnimationAllocator) {
        self.hide();
        self.fade_to(context, 1.0);
    }

    pub fn fade_out(&mut self, context: &mut dyn AnimationAllocator) {
        self.fade_to(context, 0.0);
    }

    /// Hides the box from the next [`Self::advance`] on, without a fade.
    pub fn hide(&mut self) {
        self.alpha.snap(0.0);
    }

    /// Shows the box at `progress`, and returns the size to draw it at.
    pub fn advance(&mut self, progress: AnimationProgress) -> Size {
        self.transform
            .update_if_changed(*self.place.proceed_with(progress));
        self.location.set_alpha(*self.alpha.proceed_with(progress));
        let RatioSize(size) = *self.size.proceed_with(progress);
        size
    }

    fn fade_to(&mut self, context: &mut dyn AnimationAllocator, alpha: f32) {
        self.alpha.animate_with(context, alpha, self.motion_profile);
    }
}
