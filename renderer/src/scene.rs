use std::iter;

use massive_scene::{
    Id, Location, LocationParent, Presence, RenderChange, RenderSceneChange, Transform, Visual,
};

use crate::{Transaction, Version, tools::Versioned};

mod dependency_resolver;
mod id_table;
mod location_matrices;
mod scene_state;
mod structural_animations;

pub use id_table::IdTable;
pub use location_matrices::LocationTransforms;
pub use scene_state::SceneState;
pub use structural_animations::AnimationFrame;

#[derive(Debug, Default)]
pub struct Scene {
    // Option: Because setting the values to None deletes then.
    //
    // Optimization: Defaults could be used here.
    transforms: IdTable<Transform, Versioned<Transform>>,
    locations: IdTable<Location, Option<Versioned<Location>>>,
    visuals: IdTable<Visual, Option<Visual>>,
    /// The presence of each animating location, which it resolves to in `LocationSpace::Camera`
    /// instead of composing its own values with its parent's (ADR 0050). `None` for a location
    /// that is not animating.
    animated_presences: IdTable<Location, Versioned<Option<Presence>>>,
}

impl Scene {
    /// Integrate one scene change into the scene.
    ///
    /// The transaction is given a new version number, which is then treated as the most recent
    /// version and the current version of the whole scene.
    pub fn apply(&mut self, change: RenderSceneChange, transaction: &Transaction) {
        let current_version = transaction.current_version();
        match change {
            RenderSceneChange::Transform(change) => {
                self.transforms.apply_versioned(change, current_version)
            }
            RenderSceneChange::Location(change) => {
                self.locations.apply_versioned(change, current_version)
            }
            RenderSceneChange::Visual(change) => self.visuals.apply(change),
            RenderSceneChange::LocationTransition(transition) => panic!(
                "the location transition of {:?} belongs to the structural animations",
                transition.id
            ),
        }
    }

    /// Write the values of a location transition at `version`.
    pub fn write_location_transition(
        &mut self,
        id: Id<Location>,
        location: Location,
        transform: Transform,
        version: Version,
    ) {
        self.transforms
            .apply_versioned(RenderChange::Update(location.transform, transform), version);
        self.locations
            .apply_versioned(RenderChange::Update(id, location), version);
    }

    pub fn visuals(&self) -> &IdTable<Visual, Option<Visual>> {
        &self.visuals
    }

    /// The location at `id`, or `None` if it does not exist.
    pub fn location(&self, id: Id<Location>) -> Option<&Location> {
        self.locations.get(id)?.as_deref()
    }

    /// The location at `id`. Panics if it does not exist.
    pub fn location_unwrapped(&self, id: Id<Location>) -> &Location {
        self.locations.get_unwrapped(id)
    }

    pub fn transform(&self, id: Id<Transform>) -> Transform {
        *self.transforms[id]
    }

    /// The local transform and sanitized alpha of `location`.
    pub fn local_presence(&self, location: &Location) -> Presence {
        Presence {
            transform: self.transform(location.transform),
            alpha: location.alpha(),
        }
    }

    /// `id` followed by its ancestors, up to its root.
    pub fn self_and_ancestors(&self, id: Id<Location>) -> impl Iterator<Item = Id<Location>> + '_ {
        iter::successors(Some(id), |&id| match self.location_unwrapped(id).parent {
            LocationParent::Location(parent) => Some(parent),
            LocationParent::Root(_) => None,
        })
    }

    /// The version at which the location at `id` or its local transform was last written, or
    /// `None` if the location does not exist.
    pub fn location_written_at(&self, id: Id<Location>) -> Option<Version> {
        let location = self.locations.get(id)?.as_ref()?;
        Some(
            location
                .updated_at
                .max(self.transforms[location.transform].updated_at),
        )
    }

    /// The animation presence of the location at `id`, versioned by when it last changed.
    pub fn animated_presence(&self, id: Id<Location>) -> Option<&Versioned<Option<Presence>>> {
        self.animated_presences.get(id)
    }

    /// Update the animation presence of `id` when it changed, calling `version` only on an actual
    /// change so callers allocate a version lazily and unchanged entries keep their version.
    pub fn update_animated_presence(
        &mut self,
        id: Id<Location>,
        presence: Option<Presence>,
        version: impl FnOnce() -> Version,
    ) {
        if presence.is_none() && self.animated_presences.get(id).is_none() {
            return;
        }
        let current = self.animated_presences.mut_or_default(id);
        if **current != presence {
            *current = Versioned::new(presence, version());
        }
    }
}

impl Default for Versioned<Option<Presence>> {
    fn default() -> Self {
        Versioned::new(None, 0)
    }
}

impl<T> IdTable<T, Option<Versioned<T>>> {
    pub fn apply_versioned(&mut self, change: RenderChange<T>, version: Version) {
        match change {
            RenderChange::Create(id, value) => {
                self.insert(id, Some(Versioned::new(value, version)))
            }
            RenderChange::Delete(id) => self[id] = None,
            RenderChange::Update(id, value) => self[id] = Some(Versioned::new(value, version)),
        }
    }
}

impl<T> IdTable<T, Versioned<T>>
where
    Versioned<T>: Default,
{
    pub fn apply_versioned(&mut self, change: RenderChange<T>, version: Version) {
        match change {
            RenderChange::Create(id, value) => self.insert(id, Versioned::new(value, version)),
            RenderChange::Delete(id) => self[id] = Versioned::default(),
            RenderChange::Update(id, value) => self[id] = Versioned::new(value, version),
        }
    }
}

impl<T> IdTable<T, Option<T>> {
    pub fn apply(&mut self, change: RenderChange<T>) {
        match change {
            RenderChange::Create(id, value) => self.insert(id, Some(value)),
            RenderChange::Delete(id) => self[id] = None,
            RenderChange::Update(id, value) => self[id] = Some(value),
        }
    }
}

impl<K, V> IdTable<K, Option<V>> {
    /// Returns a reference to the object at `id`.
    ///
    /// Panics if it does not exist.
    pub fn get_unwrapped(&self, id: Id<K>) -> &V {
        self[id].as_ref().unwrap()
    }
}
