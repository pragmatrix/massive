use std::iter;

use massive_scene::{
    Id, Location, LocationParent, LocationSpace, Presence, RenderChange, Transform, Visual,
};

use crate::{Version, tools::Versioned};

mod dependency_resolver;
mod id_table;
mod location_matrices;
mod scene_state;
mod structural_animations;

pub use id_table::IdTable;
pub use location_matrices::LocationTransforms;
pub use scene_state::SceneState;

#[derive(Debug, Default)]
pub struct Scene {
    // Option: Because setting the values to None deletes then.
    //
    // Optimization: Defaults could be used here.
    transforms: IdTable<Transform, Versioned<Transform>>,
    locations: IdTable<Location, Option<Versioned<Location>>>,
    visuals: IdTable<Visual, Option<Visual>>,
    /// The presence of each animating location in the space of its root, which it resolves to
    /// instead of composing its own values with its parent's (ADR 0050). `None` for a location
    /// that is not animating.
    animated_presences: IdTable<Location, Versioned<Option<Presence>>>,
}

impl Scene {
    pub fn apply_transform(&mut self, change: RenderChange<Transform>, version: Version) {
        self.transforms.apply_versioned(change, version);
    }

    pub fn apply_location(&mut self, change: RenderChange<Location>, version: Version) {
        self.locations.apply_versioned(change, version);
    }

    /// Visuals carry no version, because nothing is derived from them.
    pub fn apply_visual(&mut self, change: RenderChange<Visual>) {
        self.visuals.apply(change);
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

    /// Returns the space of the root that `id` hangs below.
    pub fn root_space(&self, id: Id<Location>) -> LocationSpace {
        self.root_space_of(self.location_unwrapped(id).parent)
    }

    /// Returns the space of the root that `parent` is or hangs below.
    pub fn root_space_of(&self, mut parent: LocationParent) -> LocationSpace {
        loop {
            match parent {
                LocationParent::Location(id) => parent = self.location_unwrapped(id).parent,
                LocationParent::Root(space) => return space,
            }
        }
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

    /// The presence the location at `id` is shown at while it is animating or follows an
    /// animation. `None` when it composes its own values with its parent's.
    pub fn animated_presence(&self, id: Id<Location>) -> Option<Presence> {
        self.animated_presences
            .get(id)
            .and_then(|presence| **presence)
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

/// The animation presences live in an `IdTable`, which fills its gaps with defaults. Version 0
/// marks a location that never animated, which is older than every resolved state.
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
