//! The desktop's interface to a location that layout places (ADR 0050).
//!
//! A structural location owns its scene handles and writes its final values to them. It sends each
//! change as a location transition, whose kind tells the renderer how to show it. The renderer runs
//! the animations. The desktop keeps no model of the location tree.

use std::mem;

use massive_animation::AnimationMode;
use massive_applications::task_context;
use massive_geometry::Transform;
use massive_motion::AnimationAllocation;
use massive_scene::prelude::*;
use massive_scene::{Id, LocationParent, Presence, TransitionKind, TransitionTiming};

use crate::policy::constants::structural_animation;

/// A scene location that layout places, together with its transform. Dropping it releases both.
#[derive(Debug)]
pub struct StructuralLocation {
    location: Handle<Location>,
    transform: Handle<Transform>,
    /// Whether layout has placed this location yet. Until then, its transform is the one it was
    /// created with, which no layout chose.
    ///
    /// Both handles exist before the first placement. Other objects attach to the location's id at
    /// construction, and a location cannot exist without a transform.
    stage: PlacementStage,
}

/// Keeps the first placement from animating out of the creation transform, which no layout chose.
/// The first placement shows the location at once, or the way its `Entry` says.
#[derive(Debug)]
enum PlacementStage {
    Unplaced(Entry),
    Placed,
}

/// How an animated first placement shows a location (ADR 0050).
///
/// The presenter sets the entry, because only the presenter knows where its content comes from,
/// such as the instance that opened another one. A first placement inside a snap scope ignores the
/// entry and shows the location at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry {
    /// The location appears at its first presence.
    AtOnce,
    /// The location animates in from this transform, relative to its parent, at the alpha of its
    /// first presence.
    From(Transform),
    /// The location follows the animation of this location below it, so a new group has no start
    /// or animation of its own that could leave its slots.
    Following(Id<Location>),
}

impl StructuralLocation {
    /// Creates a root location in world space. The desktop creates its own location this way, and
    /// every other structural location hangs below it.
    pub fn new_root() -> Self {
        let (transform, location) = identity_location().submit();
        Self::new(location, transform)
    }

    pub fn id(&self) -> Id<Location> {
        self.location.id()
    }

    /// The parent the location was last written with.
    pub fn parent(&self) -> LocationParent {
        self.location.value().parent
    }

    /// Creates a location under this one, so that a presenter needs only its parent's location.
    pub fn insert_child(&self) -> Self {
        let (transform, location) = identity_location().relative_to(&self.location).submit();
        Self::new(location, transform)
    }

    /// Takes over an already submitted scene location and its transform, and moves the location
    /// under this one.
    ///
    /// Used by `InstancePresenter`, whose `InstanceRoot` submits its placement location before the
    /// presenter is attached to its launcher.
    pub fn insert_child_from(
        &self,
        mut location: Handle<Location>,
        transform: Handle<Transform>,
    ) -> Self {
        location.set_parent(&self.location);
        Self::new(location, transform)
    }

    /// Sets how an animated first placement shows the location. Requires that layout has not
    /// placed it yet.
    pub fn set_entry(&mut self, entry: Entry) {
        let PlacementStage::Unplaced(unplaced_entry) = &mut self.stage else {
            panic!("only an unplaced location gets an entry");
        };
        *unplaced_entry = entry;
    }

    /// Sets the location's presence relative to its parent.
    ///
    /// The first placement shows the location at once and leaves the animations below it alone,
    /// unless the location's `Entry` says otherwise. A later change animates the location from
    /// where it is shown. Inside a snap scope, every change shows the location at once and ends
    /// only its own animation, so the animations below it retarget and keep running (ADR 0052,
    /// `at_once_ends_only_its_own_animation`).
    pub fn set_presence(&mut self, presence: Presence) {
        let stage = mem::replace(&mut self.stage, PlacementStage::Placed);
        let transition = match stage {
            PlacementStage::Unplaced(Entry::AtOnce) => None,
            PlacementStage::Unplaced(Entry::From(start)) => {
                allocate_timing().map(|timing| TransitionKind::AnimateFrom {
                    from_local: start,
                    timing,
                })
            }
            // A follow has no timing of its own, because it moves with its leader's animation.
            PlacementStage::Unplaced(Entry::Following(leader)) => {
                match task_context::animation_mode() {
                    AnimationMode::Animate => Some(TransitionKind::Follow { leader }),
                    AnimationMode::Snap => None,
                }
            }
            PlacementStage::Placed if presence != self.presence() => {
                allocate_timing().map(TransitionKind::Animate)
            }
            PlacementStage::Placed => None,
        };
        match transition {
            Some(kind) => self.transition(presence, kind),
            None => self.show_at_once(self.parent(), presence),
        }
    }

    /// Moves the location under `new_parent` at `local` and shows it there at once.
    ///
    /// The location's own animation ends, and from then on it moves with its new parent. The ungrouped project moves with the
    /// content of one of its former slots this way.
    pub fn reparent_at_once(&mut self, new_parent: Id<Location>, local: Transform) {
        let presence = Presence {
            transform: local,
            ..self.presence()
        };
        self.show_at_once(new_parent.into(), presence);
    }

    /// The transform relative to the parent that the location was last placed at. Before the first
    /// placement, this is the transform the location was created with.
    pub fn local_transform(&self) -> Transform {
        *self.transform.value()
    }

    /// Moves the location under the structural location `new_parent`. A placed location animates
    /// from where it was shown under its old parent. An unplaced location, and any location inside
    /// a snap scope, keeps its transform relative to its parent.
    ///
    /// The parent is named by id, because the presenters of a location and of its new parent can
    /// live in the same map, which cannot lend one mutably and the other at once.
    pub fn reparent(&mut self, new_parent: Id<Location>) {
        let timing = match self.stage {
            PlacementStage::Unplaced(_) => None,
            PlacementStage::Placed => allocate_timing(),
        };
        let Some(timing) = timing else {
            self.show_at_once(new_parent.into(), self.presence());
            return;
        };
        let presence = self.presence();
        self.location.transition(
            &mut self.transform,
            new_parent,
            presence,
            TransitionKind::Animate(timing),
        );
    }

    fn new(location: Handle<Location>, transform: Handle<Transform>) -> Self {
        Self {
            location,
            transform,
            stage: PlacementStage::Unplaced(Entry::AtOnce),
        }
    }

    /// The presence the location was last placed at.
    fn presence(&self) -> Presence {
        Presence {
            transform: self.local_transform(),
            alpha: self.location.value().alpha(),
        }
    }

    /// Shows the location under `parent` at `presence` at once, unless it is placed there already.
    fn show_at_once(&mut self, parent: LocationParent, presence: Presence) {
        if self.parent() != parent || self.presence() != presence {
            self.location.transition(
                &mut self.transform,
                parent,
                presence,
                TransitionKind::AtOnce,
            );
        }
    }

    /// Sends `presence` as one location transition of `kind`.
    fn transition(&mut self, presence: Presence, kind: TransitionKind) {
        let parent = self.location.value().parent;
        self.location
            .transition(&mut self.transform, parent, presence, kind);
    }
}

/// Allocates the timing of a structural animation that starts in the current animation cycle, or
/// returns `None` inside a snap scope, where the change shows at once. Allocating it keeps the
/// desktop's animation cycles running until the animation ends.
fn allocate_timing() -> Option<TransitionTiming> {
    match task_context::allocate_animation_time(structural_animation::DURATION) {
        AnimationAllocation::Animate(start_time) => Some(TransitionTiming {
            start_time,
            duration: structural_animation::DURATION,
            interpolation: structural_animation::INTERPOLATION,
        }),
        AnimationAllocation::Snap => None,
    }
}
