use std::mem;

use crate::id_generator;
use crate::object_kinds::{OBJECT_KINDS, RENDER_DELETES, References, TaggedId};
use crate::{Change, Id, Object, RenderChange, RenderSceneChange, SceneChange};

/// Decides when scene objects end (ADR 0040).
///
/// It makes sure no object ends while another object still refers to it, even after its handle
/// dropped. Because it counts those references in one place, handles need no lock and no shared
/// count.
///
/// The processor sits between the queues that collect scene changes and the renderer. It keeps
/// a count for each object: one for its handle, and one for every live object whose value
/// refers to it.
///
/// The processor resolves one scene change batch at a time. A scene change batch is the set of
/// scene changes a window renderer takes at once. An object whose count reaches zero ends at the
/// end of the scene change batch, and only if its count is still zero then. A later change in the
/// same scene change batch may refer to it again, so a value can take an id from a handle that is
/// dropped before the value is submitted, as long as both happen before the task's next submission.
/// When an object ends, the processor emits its delete, returns its id to the id generator, and
/// releases what the object referred to, which may end those objects in turn.
///
/// Each scene change batch stays whole, its deletes included. The renderer relies on that, because
/// it resolves references only between scene change batches.
#[derive(Debug, Default)]
pub struct LifetimeProcessor {
    /// One table per object kind, indexed by [`Object::INDEX`].
    tables: [Table; OBJECT_KINDS],
}

impl LifetimeProcessor {
    /// Resolve one scene change batch into the changes the renderer applies.
    pub fn resolve(&mut self, changes: Vec<SceneChange>) -> Vec<RenderSceneChange> {
        // Most changes resolve into one render change, so the scene change batch's length is a good
        // first capacity.
        let mut resolution = Resolution {
            render_changes: Vec::with_capacity(changes.len()),
            unreferenced: Vec::new(),
        };

        for change in changes {
            match change {
                SceneChange::Transform(change) => self.resolve_change(change, &mut resolution),
                SceneChange::Location(change) => self.resolve_change(change, &mut resolution),
                SceneChange::Visual(change) => self.resolve_change(change, &mut resolution),
                SceneChange::LocationTransition(transition) => {
                    self.update_references(transition.id, &transition.location, &mut resolution);
                    resolution.emit(RenderSceneChange::LocationTransition(transition));
                }
            }
        }

        self.end_unreferenced(&mut resolution);
        resolution.render_changes
    }

    fn resolve_change<T: Object>(&mut self, change: Change<T>, resolution: &mut Resolution) {
        match change {
            Change::Create(id, value) => {
                let references = value.references();
                self.retain_all(references);
                let table = &mut self.tables[T::INDEX];
                table.counts.create(id.index());
                table.references.set(id.index(), references);
                resolution.emit(T::render_change(RenderChange::Create(id, value)));
            }
            Change::Update(id, value) => {
                self.update_references(id, &value, resolution);
                resolution.emit(T::render_change(RenderChange::Update(id, value)));
            }
            Change::Release(id) => self.release_all([id.into()], resolution),
        }
    }

    /// Count the references of the live object `id`'s new value in place of those of its previous
    /// value.
    fn update_references<T: Object>(&mut self, id: Id<T>, value: &T, resolution: &mut Resolution) {
        let references = value.references();
        let table = &mut self.tables[T::INDEX];
        debug_assert!(
            table.is_alive(id.index()),
            "Updated object {id:?} is not alive"
        );
        let previous = table.references.replace(id.index(), references);
        if references != previous {
            self.retain_all(references);
            self.release_all(previous.iter(), resolution);
        }
    }

    fn retain_all(&mut self, references: References) {
        for reference in references.iter() {
            self.tables[reference.kind].retain(reference.index);
        }
    }

    /// Release references, and note every object whose count reaches zero, so the end of the scene
    /// change batch can decide whether it ends.
    fn release_all(
        &mut self,
        references: impl IntoIterator<Item = TaggedId>,
        resolution: &mut Resolution,
    ) {
        for reference in references {
            if self.tables[reference.kind].counts.release(reference.index) {
                resolution.unreferenced.push(reference);
            }
        }
    }

    /// End every object whose count is still zero at the end of the scene change batch, together
    /// with what only it kept alive.
    ///
    /// Nothing can refer to an object again once the scene change batch has been read, so what an
    /// ended object referred to ends right away when its count reaches zero. A worklist instead of
    /// recursion, because a chain of locations can be arbitrarily long.
    ///
    /// The ended ids return to the id generator in one call, so the batch takes the generator's
    /// lock, which every task that creates objects shares, only once.
    fn end_unreferenced(&mut self, resolution: &mut Resolution) {
        let mut pending = mem::take(&mut resolution.unreferenced);
        let mut ended = Vec::new();
        while let Some(id) = pending.pop() {
            let TaggedId { kind, index } = id;
            let table = &mut self.tables[kind];
            // An object noted twice, or referred to again later in the scene change batch, does not
            // end here.
            if !table.is_alive(index) || table.counts.is_referenced(index) {
                continue;
            }
            for reference in table.references.take(index).iter() {
                if self.tables[reference.kind].counts.release(reference.index) {
                    pending.push(reference);
                }
            }
            resolution.emit(RENDER_DELETES[kind](index));
            ended.push(id);
        }
        id_generator::release_all(&ended);
    }
}

/// The counts and the references of every object of one kind.
#[derive(Debug, Default)]
struct Table {
    counts: ReferenceCounts,
    /// What each live object refers to, from its latest create or update. An object is live from
    /// its create until it ends, even while its count is zero within a scene change batch.
    references: Slots<References>,
}

impl Table {
    /// Add one reference to a live object.
    fn retain(&mut self, index: u32) {
        debug_assert!(self.is_alive(index), "Retained object {index} is not alive");
        self.counts.retain(index);
    }

    fn is_alive(&self, index: u32) -> bool {
        self.references.is_set(index)
    }
}

/// The state of resolving one scene change batch: the render changes it produces, and the objects
/// to check at its end.
#[derive(Debug)]
struct Resolution {
    render_changes: Vec<RenderSceneChange>,
    /// Objects whose count reached zero during the scene change batch, which end at its end unless
    /// something referred to them again.
    unreferenced: Vec<TaggedId>,
}

impl Resolution {
    fn emit(&mut self, change: impl Into<RenderSceneChange>) {
        self.render_changes.push(change.into());
    }
}

/// The reference count of each object of one kind, indexed by the index of the object's id.
#[derive(Debug, Default)]
struct ReferenceCounts(Vec<u32>);

impl ReferenceCounts {
    /// Start a new object's count at one, for its handle.
    fn create(&mut self, index: u32) {
        let index = index as usize;
        if index >= self.0.len() {
            self.0.resize(index + 1, 0);
        }
        assert_eq!(self.0[index], 0, "Created object {index} is already alive");
        self.0[index] = 1;
    }

    fn retain(&mut self, index: u32) {
        self.0[index as usize] += 1;
    }

    /// Remove one reference, and return whether it was the last one.
    fn release(&mut self, index: u32) -> bool {
        assert!(
            self.is_referenced(index),
            "Released object {index} has no references"
        );
        let count = &mut self.0[index as usize];
        *count -= 1;
        *count == 0
    }

    fn is_referenced(&self, index: u32) -> bool {
        self.0.get(index as usize).is_some_and(|count| *count > 0)
    }
}

/// One value for each live object of one kind, indexed by the index of the object's id.
#[derive(Debug)]
struct Slots<T>(Vec<Option<T>>);

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Slots<T> {
    fn set(&mut self, index: u32, value: T) {
        let index = index as usize;
        if index >= self.0.len() {
            self.0.resize_with(index + 1, || None);
        }
        assert!(
            self.0[index].is_none(),
            "Object {index} already has a value"
        );
        self.0[index] = Some(value);
    }

    fn is_set(&self, index: u32) -> bool {
        self.0.get(index as usize).is_some_and(Option::is_some)
    }

    fn replace(&mut self, index: u32, value: T) -> T {
        self.0[index as usize]
            .replace(value)
            .unwrap_or_else(|| panic!("Object {index} has no value to replace"))
    }

    fn take(&mut self, index: u32) -> T {
        self.0[index as usize]
            .take()
            .unwrap_or_else(|| panic!("Object {index} has no value to take"))
    }
}

#[cfg(test)]
mod tests {
    use super::LifetimeProcessor;
    use crate::current_queue::test_queue::{take_changes, with_test_queue};
    use crate::prelude::{Submit, identity_location};
    use crate::{RenderChange, RenderObjectChange, RenderSceneChange, Visual};

    /// A location kept alive only by a visual that refers to it still needs its transform, so
    /// dropping both handles must not end the transform. The location and the transform end
    /// together with the visual, in the scene change batch that releases the visual.
    #[test]
    fn a_live_object_keeps_what_it_refers_to_until_it_ends() {
        with_test_queue(|| {
            let mut processor = LifetimeProcessor::default();
            let (transform, location) = identity_location().submit();
            let visual = Visual::new(&location, Vec::new()).submit();
            drop((transform, location));

            let deleted = deletes(processor.resolve(take_changes()));
            assert!(deleted.is_empty(), "a live location lost: {deleted:?}");

            drop(visual);
            let mut deleted = deletes(processor.resolve(take_changes()));
            deleted.sort();
            assert_eq!(deleted, ["location", "transform", "visual"]);
        });
    }

    /// A value may take an id from a handle that is dropped before the value is submitted. The
    /// object stays alive, because an object ends only if its count is still zero at the end of the
    /// scene change batch.
    #[test]
    fn a_handle_dropped_before_its_referrer_is_submitted_keeps_the_object() {
        with_test_queue(|| {
            let mut processor = LifetimeProcessor::default();
            let (_parent_transform, parent) = identity_location().submit();
            processor.resolve(take_changes());

            let child = identity_location().relative_to(&parent);
            drop(parent);
            let (_transform, _location) = child.submit();
            let deleted = deletes(processor.resolve(take_changes()));
            assert!(deleted.is_empty(), "the parent ended: {deleted:?}");
        });
    }

    /// Submitting a location also references its transform. The transform's create must reach the
    /// queue before the location's, because the processor counts the reference when it sees the
    /// location's create. The test fails through the alive check in `Table::retain`, a
    /// `debug_assert!`, so it cannot fail in release builds.
    #[test]
    fn a_submitted_location_creates_its_transform_before_referencing_it() {
        with_test_queue(|| {
            let (_transform, _location) = identity_location().submit();
            LifetimeProcessor::default().resolve(take_changes());
        });
    }

    /// The kinds of the objects the render changes delete.
    fn deletes(changes: Vec<RenderSceneChange>) -> Vec<&'static str> {
        changes
            .into_iter()
            .filter_map(|change| match change {
                RenderSceneChange::Object(RenderObjectChange::Transform(RenderChange::Delete(
                    _,
                ))) => Some("transform"),
                RenderSceneChange::Object(RenderObjectChange::Location(RenderChange::Delete(
                    _,
                ))) => Some("location"),
                RenderSceneChange::Object(RenderObjectChange::Visual(RenderChange::Delete(_))) => {
                    Some("visual")
                }
                _ => None,
            })
            .collect()
    }
}
