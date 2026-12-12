//! The desktop's interface to a location that layout places (ADR 0050).
//!
//! A structural location owns its scene handles and writes its final values to them. It sends each
//! change that animates or snaps as a location transition, whose kind tells the renderer how to
//! show it. The renderer runs the animations. The desktop keeps no model of the location tree.

use std::mem;

use massive_applications::task_context;
use massive_geometry::Transform;
use massive_scene::prelude::*;
use massive_scene::{Id, Presence, TransitionKind, TransitionTiming};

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
/// such as the instance that opened another one. A first placement that does not animate ignores
/// the entry and shows the location at once.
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
    /// unless it animates and the location's `Entry` says otherwise. A later animated change moves
    /// the location from where it is shown. A change that does not animate shows the location at
    /// once, and the transaction's root snap ends the animations below it (ADR 0050).
    pub fn set_presence(&mut self, presence: Presence, animate: bool) {
        let stage = mem::replace(&mut self.stage, PlacementStage::Placed);
        match (stage, animate) {
            (PlacementStage::Unplaced(Entry::From(start)), true) => self.transition(
                presence,
                TransitionKind::AnimateFrom {
                    from_local: start,
                    timing: allocate_timing(),
                },
            ),
            (PlacementStage::Unplaced(Entry::Following(leader)), true) => {
                self.transition(presence, TransitionKind::Follow { leader })
            }
            (PlacementStage::Placed, true) if presence != self.presence() => {
                self.transition(presence, TransitionKind::Animate(allocate_timing()))
            }
            _ => {
                self.transform.update_if_changed(presence.transform);
                self.location.set_alpha(presence.alpha);
            }
        }
    }

    /// Moves the location under `new_parent` at `local` and shows it there at once.
    ///
    /// Unlike [`Self::reparent`], it sends no location transition. The location's own animation
    /// ends, and from then on it moves with its new parent. The ungrouped project moves with the
    /// content of one of its former slots this way.
    pub fn reparent_at_once(&mut self, new_parent: Id<Location>, local: Transform) {
        self.location.set_parent(new_parent);
        self.transform.update_if_changed(local);
    }

    /// The transform relative to the parent that the location was last placed at. Before the first
    /// placement, this is the transform the location was created with.
    pub fn local_transform(&self) -> Transform {
        *self.transform.value()
    }

    /// Moves the location under the structural location `new_parent`. A placed location animates
    /// from where it was shown under its old parent.
    ///
    /// The parent is named by id, because the presenters of a location and of its new parent can
    /// live in the same map, which cannot lend one mutably and the other at once.
    pub fn reparent(&mut self, new_parent: Id<Location>) {
        if let PlacementStage::Unplaced(_) = self.stage {
            self.location.set_parent(new_parent);
            return;
        }
        let presence = self.presence();
        self.location.transition(
            &mut self.transform,
            new_parent,
            presence,
            TransitionKind::Animate(allocate_timing()),
        );
    }

    /// Shows the location and every location below it at their presences at once. The desktop
    /// snaps its root this way in a transaction whose placements do not animate.
    pub fn snap_subtree(&mut self) {
        let presence = self.presence();
        self.transition(presence, TransitionKind::SnapSubtree);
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

    /// Sends `presence` as one location transition of `kind`.
    fn transition(&mut self, presence: Presence, kind: TransitionKind) {
        let parent = self.location.value().parent;
        self.location
            .transition(&mut self.transform, parent, presence, kind);
    }
}

/// The timing of a structural animation that starts in the current animation cycle. Allocating it
/// keeps the desktop's animation cycles running until the animation ends.
fn allocate_timing() -> TransitionTiming {
    TransitionTiming {
        start_time: task_context::allocate_animation_time(structural_animation::DURATION),
        duration: structural_animation::DURATION,
        interpolation: structural_animation::INTERPOLATION,
    }
}
